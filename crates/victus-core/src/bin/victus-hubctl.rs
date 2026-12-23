//! Command line control of the running daemon, for scripts and key bindings.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use serde_json::Value;
use victus_core::{
    config_to_value, fan_mode_steps, lighting_to_value, parse_sensors_response, state_from_value, transact, valid_battery_limit,
    FanMode, DEFAULT_SOCKET, GPU_POWER_LEVELS, POWER_GAIN_MAX_W,
};

const HELP: &str = "\
Usage: victus-hubctl COMMAND

  status [--json]                      show modes and temperatures
  profile eco|balanced|performance     choose the power mode
  fan auto|smart|max|custom            choose the fan mode
  gpu-power auto|base|boost|max        choose how much the GPU may draw
  power-gain 0-15                      watts to add for the CPU and GPU together
  battery-limit off|50-95              stop charging at this percentage
  mux MODE                             graphics mode, used after a restart
  light on|off|#rrggbb                 keyboard lighting

VICTUS_HUB_SOCKET names another daemon socket.";

const SENSORS: &str = "sensors\tcpu-temp,gpu-temp,cpu-fan,gpu-fan";
const PROFILES: [&str; 3] = ["eco", "balanced", "performance"];
const FAN_MODES: [(&str, FanMode); 4] = [("auto", FanMode::Auto), ("smart", FanMode::Smart), ("max", FanMode::Max), ("custom", FanMode::Custom)];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(args.as_slice(), ["help" | "--help" | "-h"]) {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    match run(&args) {
        Ok(text) => {
            if !text.is_empty() { println!("{text}"); }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[&str]) -> Result<String, String> {
    if args.is_empty() { return Err(HELP.to_owned()); }
    let state: Value = serde_json::from_str(&ask("get-state")?).map_err(|error| format!("daemon state: {error}"))?;
    match args {
        ["status"] => {
            let sensors = parse_sensors_response(&format!("OK\t{}", ask(SENSORS)?)).map_err(|error| error.to_string())?;
            let readings = [("CPU", sensors.cpu_temp), ("GPU", sensors.gpu_temp), ("CPU fan", sensors.cpu_fan), ("GPU fan", sensors.gpu_fan)];
            Ok(readings.iter().fold(summary(&state), |text, (name, reading)| format!("{text}\n{name}: {}", reading.value)))
        }
        ["status", "--json"] => serde_json::to_string_pretty(&state).map_err(|error| error.to_string()),
        _ => {
            let mut message = String::new();
            for request in requests(args, &state)? { message = ask(&request)?; }
            // Only a warning is news. Success is silent.
            Ok(if message.starts_with(victus_core::PROFILE_WARNING) { message } else { String::new() })
        }
    }
}

fn ask(request: &str) -> Result<String, String> {
    let socket = std::env::var_os("VICTUS_HUB_SOCKET").map_or_else(|| PathBuf::from(DEFAULT_SOCKET), PathBuf::from);
    let reply = transact(&socket, request, Duration::from_secs(10)).map_err(|error| error.to_string())?;
    let (tag, body) = reply.trim_end().split_once('\t').unwrap_or((reply.trim_end(), ""));
    match tag {
        "ERR" => Err(body.to_owned()),
        _ => Ok(body.to_owned()),
    }
}

fn summary(state: &Value) -> String {
    let settings = state_from_value(state);
    let profile = state["profile"].as_u64().and_then(|index| PROFILES.get(index as usize)).unwrap_or(&"unknown");
    let mut lines = vec![format!("Profile: {profile}"), format!("Fans: {}", FanMode::from_config(&settings.fan).label().to_lowercase())];
    if offered(state, "gpu_power") { lines.push(format!("GPU power: {}", GPU_POWER_LEVELS[settings.gpu_power.clamp(0, 3) as usize])); }
    if offered(state, "power_gain") { lines.push(format!("Power gain: {} W", settings.power_gain)); }
    if offered(state, "battery_limit") {
        lines.push(if settings.battery_limit == 0 { "Battery limit: off".to_owned() } else { format!("Battery limit: {} %", settings.battery_limit) });
    }
    lines.join("\n")
}

fn offered(state: &Value, name: &str) -> bool {
    state["capabilities"][name].as_bool() == Some(true)
}

/// The daemon requests for one command.
fn requests(args: &[&str], state: &Value) -> Result<Vec<String>, String> {
    let index = |names: &[&str], name: &str| names.iter().position(|item| *item == name).ok_or_else(|| format!("{name:?} is not one of: {}", names.join(", ")));
    let need = |name: &str| if offered(state, name) { Ok(()) } else { Err("This laptop does not offer that.".to_owned()) };
    match args {
        ["profile", name] => Ok(vec![format!("set-profile\t{}", index(&PROFILES, name)?)]),
        ["fan", name] => {
            let mode = FAN_MODES[index(&FAN_MODES.map(|(name, _)| name), name)?].1;
            if !state["capabilities"]["fan_modes"].as_array().is_some_and(|modes| modes.iter().any(|mode| mode == name)) {
                return Err("This laptop does not offer that fan mode.".to_owned());
            }
            let last = fan_mode_steps(&state_from_value(state).fan, mode).pop().ok_or("no fan mode")?;
            Ok(vec![format!("fan-config\t{}", config_to_value(&last))])
        }
        ["gpu-power", name] => {
            let level = index(&GPU_POWER_LEVELS, name)?;
            need("gpu_power")?;
            Ok(vec![format!("gpu-power\t{level}")])
        }
        ["power-gain", watts] => {
            let watts = watts.parse().ok().filter(|watts| (0..=POWER_GAIN_MAX_W).contains(watts)).ok_or("The power gain is a number of watts from 0 to 15.")?;
            need("power_gain")?;
            Ok(vec![format!("power-gain\t{watts}")])
        }
        ["battery-limit", limit] => {
            let limit = if *limit == "off" { Some(0) } else { limit.trim_end_matches('%').parse().ok().filter(|limit| *limit != 0 && valid_battery_limit(*limit)) };
            let limit = limit.ok_or("The battery limit is off or a percentage from 50 to 95.")?;
            need("battery_limit")?;
            Ok(vec![format!("battery-limit\t{limit}")])
        }
        ["mux", name] => {
            let modes = state["capabilities"]["gpu_mux"]["modes"].as_array().ok_or("This laptop does not offer that.")?;
            let names: Vec<&str> = modes.iter().filter_map(|mode| mode["name"].as_str()).collect();
            Ok(vec![format!("gpu-mux-mode\t{}", modes[index(&names, name)?]["index"])])
        }
        ["light", choice] => {
            let mut lighting = state_from_value(state).lighting;
            lighting.enabled = *choice != "off";
            if !matches!(*choice, "on" | "off") {
                let hex = choice.trim_start_matches('#');
                if hex.len() != 6 || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) { return Err("Light is on, off or a color like #ff0000.".to_owned()); }
                lighting.effect = "static".to_owned();
                lighting.color = format!("#{hex}");
                lighting.zone_colors.clear();
            }
            Ok(vec![format!("lighting-config\t{}", lighting_to_value(&lighting))])
        }
        _ => Err(HELP.to_owned()),
    }
}

#[cfg(test)]
#[path = "../../../../tests/rust/victus-core/hubctl.rs"]
mod tests;
