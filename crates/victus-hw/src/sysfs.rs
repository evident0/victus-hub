use std::fs;
use std::path::{Path, PathBuf};

use victus_core::{HubError, HubResult, GPU_POWER_LEVELS};

pub fn read_text(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
}

pub fn read_int(path: &Path) -> Option<i64> {
    read_text(path)?.parse().ok()
}

pub fn write_sysfs(path: &Path, value: &str) -> HubResult<String> {
    fs::write(path, value).map_err(|error| HubError::new(format!("{}: {error}", path.display())))?;
    Ok(path.display().to_string())
}

pub fn find_hwmon(class_dir: &Path, names: &[&str]) -> Option<PathBuf> {
    let entries = fs::read_dir(class_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = read_text(&path.join("name")) else { continue };
        if names.iter().any(|wanted| name.eq_ignore_ascii_case(wanted)) {
            return Some(path);
        }
    }
    None
}

pub fn hwmon_dirs(class_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let Ok(entries) = fs::read_dir(class_dir) else { return dirs };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.join("name").is_file() {
            dirs.push(path);
        }
    }
    dirs.sort();
    dirs
}

pub fn manual_fan_supported(hwmon: Option<&Path>) -> bool {
    hwmon.is_some_and(|path| path.join("pwm1_enable").exists() && path.join("pwm1").exists())
}

pub fn write_pwm_enable(hwmon: Option<&Path>, mode: i32) -> HubResult<String> {
    let hwmon = hwmon.ok_or_else(|| HubError::new("hp hwmon not found"))?;
    write_sysfs(&hwmon.join("pwm1_enable"), &mode.to_string())
}

/// Whether the GPU has a fan of its own that can be set.
pub fn has_separate_fans(hwmon: Option<&Path>) -> bool {
    hwmon.is_some_and(|hwmon| hwmon.join("pwm2").exists() && hwmon.join("fan2_input").exists())
}

pub fn write_pwm(hwmon: Option<&Path>, pwm: i32) -> HubResult<String> {
    write_pwms(hwmon, pwm, pwm)
}

pub fn write_pwms(hwmon: Option<&Path>, cpu: i32, gpu: i32) -> HubResult<String> {
    let hwmon = hwmon.ok_or_else(|| HubError::new("hp hwmon not found"))?;
    write_sysfs(&hwmon.join("pwm1_enable"), "1")?;
    let label = write_sysfs(&hwmon.join("pwm1"), &cpu.to_string())?;
    if hwmon.join("pwm2").exists() {
        write_sysfs(&hwmon.join("pwm2"), &gpu.to_string())?;
    }
    Ok(label)
}

pub fn keyboard_zone_count(platform: &Path, emulate: Option<i32>) -> i32 {
    if let Some(count) = emulate.filter(|count| *count >= 1) {
        return count;
    }
    read_int(&platform.join("zone_count")).map(|value| value.max(1) as i32).unwrap_or(1)
}

pub fn keyboard_led_names(zone_count: i32) -> Vec<&'static str> {
    if zone_count <= 1 {
        vec!["hp::kbd_backlight"]
    } else {
        ["hp::kbd_backlight_zoned_backlight-right",
         "hp::kbd_backlight_zoned_backlight-center",
         "hp::kbd_backlight_zoned_backlight-left",
         "hp::kbd_backlight_zoned_backlight-wasd"]
            .into_iter()
            .take(zone_count.max(1) as usize)
            .collect()
    }
}

/// Writing a colour already repaints the LED at its current brightness, so the
/// brightness file is only touched when it holds another value. A white
/// backlight has no colour file and a smaller range.
pub fn write_led_color(led: &Path, red: u8, green: u8, blue: u8, brightness: i32) -> HubResult<String> {
    let color = led.join("multi_intensity");
    let mut level = i64::from(brightness.clamp(0, 255));
    if color.exists() {
        write_sysfs(&color, &format!("{red} {green} {blue}"))?;
    } else {
        level = level.min(read_int(&led.join("max_brightness")).unwrap_or(255));
    }
    let file = led.join("brightness");
    if read_int(&file) != Some(level) {
        write_sysfs(&file, &level.to_string())?;
    }
    Ok(led.display().to_string())
}

pub fn keyboard_lighting_supported(leds: &Path) -> bool {
    let Ok(entries) = fs::read_dir(leds) else { return false };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let matches = name == "hp::kbd_backlight" || name.starts_with("hp::kbd_backlight_zoned_backlight-");
        matches && entry.path().join("multi_intensity").exists() && entry.path().join("brightness").exists()
    })
}

/// A backlight that can only be switched: the LED exists but takes no colour.
pub fn keyboard_white_only(leds: &Path) -> bool {
    let led = leds.join("hp::kbd_backlight");
    led.join("brightness").exists() && !led.join("multi_intensity").exists()
}

/// Whether any connected display is lit, from `/sys/class/drm`. `None` when no
/// connector is connected, which says nothing. The files hold the kernel's last
/// known state, so reading them wakes neither a display nor a GPU.
pub fn display_lit(drm: &Path) -> Option<bool> {
    let mut lit = None;
    for entry in fs::read_dir(drm).ok()?.flatten() {
        let connector = entry.path();
        if read_text(&connector.join("status")).as_deref() != Some("connected") { continue; }
        match read_text(&connector.join("dpms")).as_deref() {
            Some("On") => return Some(true),
            Some(_) => lit = Some(false),
            None => {}
        }
    }
    lit
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuMuxMode {
    pub name: String,
    pub index: i32,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuMuxState {
    pub modes: Vec<GpuMuxMode>,
    pub current_index: i32,
}

pub fn read_gpu_mux(platform: &Path) -> Option<GpuMuxState> {
    if !platform.is_dir() {
        return None;
    }
    let names = read_text(&platform.join("gpu_mux_supported_names"))?;
    let known = [("hybrid", 0), ("discrete", 1), ("optimus", 2), ("uma", 3)];
    let modes = names
        .split_whitespace()
        .filter_map(|name| {
            known.iter().find(|(known, _)| *known == name).map(|(name, index)| GpuMuxMode {
                name: (*name).to_owned(),
                index: *index,
                label: {
                    let mut chars = name.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                        None => String::new(),
                    }
                },
            })
        })
        .collect::<Vec<_>>();
    if modes.is_empty() {
        return None;
    }
    let current = read_int(&platform.join("gpu_mux_mode"))? as i32;
    if !known.iter().any(|(_, index)| *index == current) {
        return None;
    }
    Some(GpuMuxState { modes, current_index: current })
}

pub fn write_gpu_mux(platform: &Path, mode: i32) -> HubResult<String> {
    let path = platform.join("gpu_mux_mode");
    if !path.exists() {
        return Err(HubError::new("hp-wmi GPU MUX control not found"));
    }
    write_sysfs(&path, &mode.to_string())
}

/// The chosen GPU power level, as an index into `GPU_POWER_LEVELS`. `None` where
/// the driver or the firmware does not offer it.
pub fn read_gpu_power(platform: &Path) -> Option<i32> {
    let name = read_text(&platform.join("gpu_power"))?;
    GPU_POWER_LEVELS.iter().position(|level| *level == name).map(|index| index as i32)
}

/// Watts added to the budget the CPU and GPU share, or `None` where there is none.
pub fn read_power_gain(platform: &Path) -> Option<i32> {
    read_int(&platform.join("power_gain")).map(|watts| watts as i32)
}

pub fn write_power_gain(platform: &Path, watts: i32) -> HubResult<String> {
    write_sysfs(&platform.join("power_gain"), &watts.to_string())
}

/// Whether the firmware keeps the battery from charging, or `None` where that
/// cannot be controlled.
pub fn read_battery_inhibited(platform: &Path) -> Option<bool> {
    match read_text(&platform.join("battery_charge_mode"))?.as_str() {
        "auto" => Some(false),
        "inhibit" => Some(true),
        _ => None,
    }
}

pub fn write_battery_inhibited(platform: &Path, inhibited: bool) -> HubResult<String> {
    write_sysfs(&platform.join("battery_charge_mode"), if inhibited { "inhibit" } else { "auto" })
}

/// What powers the laptop itself. Mice and headsets are power supplies with the
/// scope "Device".
fn power_supplies(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(root) else { return Vec::new() };
    let mut supplies: Vec<_> = entries.flatten().map(|entry| entry.path())
        .filter(|path| read_text(&path.join("scope")).as_deref() != Some("Device"))
        .filter_map(|path| Some((read_text(&path.join("type"))?, path)))
        .collect();
    supplies.sort();
    supplies
}

/// The laptop's own batteries.
fn batteries(root: &Path) -> impl Iterator<Item = PathBuf> {
    power_supplies(root).into_iter()
        .filter(|(kind, path)| kind == "Battery" && read_text(&path.join("present")).as_deref() != Some("0"))
        .map(|(_, path)| path)
}

/// Charge of the laptop's battery in percent.
pub fn read_battery_percent(root: &Path) -> Option<i32> {
    batteries(root).find_map(|path| read_int(&path.join("capacity"))).map(|percent| percent as i32)
}

/// Whether the laptop is plugged in. A laptop without a charger entry says so
/// through its battery.
pub fn ac_online(root: &Path) -> Option<bool> {
    let chargers: Vec<bool> = power_supplies(root).into_iter()
        .filter(|(kind, _)| matches!(kind.as_str(), "Mains" | "ADP" | "USB"))
        .map(|(_, path)| read_text(&path.join("online")).as_deref() == Some("1"))
        .collect();
    if !chargers.is_empty() { return Some(chargers.contains(&true)); }
    match read_text(&batteries(root).next()?.join("status"))?.to_ascii_lowercase().as_str() {
        "discharging" => Some(false),
        "charging" | "full" | "not charging" => Some(true),
        _ => None,
    }
}

pub fn write_gpu_power(platform: &Path, level: i32) -> HubResult<String> {
    let name = usize::try_from(level).ok().and_then(|level| GPU_POWER_LEVELS.get(level))
        .ok_or_else(|| HubError::new("GPU power level out of range"))?;
    write_sysfs(&platform.join("gpu_power"), name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareCapabilities {
    pub fan_modes: Vec<String>,
    pub keyboard_lighting: bool,
    /// The keyboard backlight is white: on and off, with no colours.
    pub keyboard_white: bool,
    pub gpu_mux: Option<GpuMuxState>,
    pub gpu_power: bool,
    pub power_gain: bool,
    pub battery_limit: bool,
    pub separate_fans: bool,
}

impl HardwareCapabilities {
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "fan_modes": self.fan_modes,
            "keyboard_lighting": self.keyboard_lighting,
            "keyboard_white": self.keyboard_white,
            "gpu_mux": self.gpu_mux.as_ref().map(|mux| serde_json::json!({
                "modes": mux.modes.iter().map(|mode| serde_json::json!({
                    "name": mode.name,
                    "index": mode.index,
                    "label": mode.label,
                })).collect::<Vec<_>>(),
                "current_index": mux.current_index,
            })),
            "gpu_power": self.gpu_power,
            "power_gain": self.power_gain,
            "battery_limit": self.battery_limit,
            "separate_fans": self.separate_fans,
        })
    }
}

pub fn detect_capabilities(hwmon_class: &Path, leds: &Path, mux_platform: &Path) -> HardwareCapabilities {
    let hwmon = find_hwmon(hwmon_class, &["hp", "hp_wmi", "hp-wmi"]);
    let mut modes = vec!["auto".to_owned()];
    if let Some(hwmon) = &hwmon {
        if hwmon.join("pwm1_enable").exists() {
            let manual = hwmon.join("pwm1").exists();
            if manual {
                modes.push("smart".to_owned());
            }
            modes.push("max".to_owned());
            if manual {
                modes.push("custom".to_owned());
            }
        }
    }
    let white = keyboard_white_only(leds);
    HardwareCapabilities {
        fan_modes: modes,
        keyboard_lighting: keyboard_lighting_supported(leds) || white,
        keyboard_white: white,
        gpu_mux: read_gpu_mux(mux_platform),
        gpu_power: read_gpu_power(mux_platform).is_some(),
        power_gain: read_power_gain(mux_platform).is_some(),
        battery_limit: read_battery_inhibited(mux_platform).is_some(),
        separate_fans: has_separate_fans(hwmon.as_deref()),
    }
}

pub fn read_pwm_percent(hwmon: Option<&Path>) -> Option<f64> {
    let value = read_int(&hwmon?.join("pwm1"))?;
    Some(value as f64 / 255.0 * 100.0)
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hw/sysfs.rs"]
mod tests;
