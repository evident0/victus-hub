//! Blocking socket and D-Bus work stays off the StatusNotifier main loop.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use serde_json::Value;
use victus_core::{
    FanConfig, FanMode, config_from_value, config_to_value, fan_mode_steps, parse_status_response,
    transact,
};
use zbus::blocking::{Connection, Proxy};
use zbus::proxy::MethodFlags;
use zbus::zvariant::OwnedValue;

use crate::tray::{Event, State};

const UI_BUS_NAME: &str = "io.github.evident0.VictusHub";
const UI_OBJECT_PATH: &str = "/io/github/evident0/VictusHub";
const UI_INTERFACE: &str = "org.freedesktop.Application";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiCommand {
    Show,
    Toggle,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareCommand {
    Profile(i32),
    Fan(FanMode),
    Shutdown,
}

#[derive(Clone)]
pub struct EventSender(mpsc::Sender<Event>);

impl EventSender {
    pub fn new(tx: mpsc::Sender<Event>) -> Self {
        Self(tx)
    }

    fn send(&self, event: Event) -> bool {
        self.0.send(event).is_ok()
    }
}

pub fn spawn_state_worker(
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    fan: Arc<Mutex<FanConfig>>,
    latest: Arc<Mutex<State>>,
    events: EventSender,
) {
    let _ = std::thread::Builder::new()
        .name("victus-tray-state".into())
        .spawn(move || {
            let mut retry = 1_u64;
            while !stop.load(Ordering::Relaxed) {
                if let Ok(value) = fetched_state(&socket) {
                    update_state(&value, &latest, &fan, &events);
                    retry = 1;
                } else {
                    wait_before_retry(&stop, retry);
                    retry = (retry * 2).min(30);
                    continue;
                }
                if let Ok(mut stream) = UnixStream::connect(&socket) {
                    stream.set_read_timeout(Some(Duration::from_secs(1))).ok();
                    stream.set_write_timeout(Some(Duration::from_secs(1))).ok();
                    if stream.write_all(b"shortcut-events\n").is_ok() {
                        let mut reader = BufReader::new(stream);
                        let mut line = String::new();
                        while !stop.load(Ordering::Relaxed) {
                            match reader.read_line(&mut line) {
                                Ok(0) => break,
                                Ok(_) => {
                                    if line.len() > 65_536 {
                                        break;
                                    }
                                    if let Some(body) = line.strip_prefix("STATE\t") {
                                        if let Ok(value) =
                                            serde_json::from_str::<Value>(body.trim())
                                        {
                                            update_state(&value, &latest, &fan, &events);
                                        }
                                    } else if line.starts_with("ERR\t") {
                                        break;
                                    }
                                    line.clear();
                                }
                                Err(error)
                                    if matches!(
                                        error.kind(),
                                        std::io::ErrorKind::WouldBlock
                                            | std::io::ErrorKind::TimedOut
                                    ) => {}
                                Err(_) => break,
                            }
                        }
                    }
                }
                wait_before_retry(&stop, retry);
                retry = (retry * 2).min(30);
            }
        });
}

fn wait_before_retry(stop: &AtomicBool, seconds: u64) {
    let deadline = std::time::Instant::now() + Duration::from_secs(seconds);
    while !stop.load(Ordering::Relaxed) {
        let now = std::time::Instant::now();
        if now >= deadline {
            break;
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(200)));
    }
}

fn fetched_state(socket: &Path) -> Result<Value, String> {
    let body = transact(socket, "get-state", Duration::from_secs(2))
        .and_then(|line| parse_status_response(&line))
        .map_err(|error| error.to_string())?;
    serde_json::from_str(&body).map_err(|_| "Daemon state was not valid".to_owned())
}

fn update_state(
    value: &Value,
    latest: &Mutex<State>,
    fan: &Mutex<FanConfig>,
    events: &EventSender,
) {
    let config = config_from_value(value.get("fan").unwrap_or(&Value::Null));
    *fan.lock().expect("tray fan state") = config.clone();
    let previous = latest.lock().expect("tray latest state").clone();
    let state = merge_state(value, &previous, &config);
    *latest.lock().expect("tray latest state") = state.clone();
    events.send(Event::State(state));
}

fn merge_state(value: &Value, previous: &State, config: &FanConfig) -> State {
    let profile = value
        .get("profile")
        .and_then(Value::as_i64)
        .filter(|index| (0..=2).contains(index))
        .map(|index| index as i32)
        .or(previous.profile);
    let fan_modes = value
        .get("capabilities")
        .and_then(|caps| caps.get("fan_modes"))
        .and_then(Value::as_array)
        .map(|modes| {
            modes
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|modes| !modes.is_empty())
        .unwrap_or_else(|| previous.fan_modes.clone());
    State {
        profile,
        fan_mode: FanMode::from_config(config),
        fan_modes,
    }
}

/// UI lifecycle commands run on their own thread so tray Quit and window
/// activation are never queued behind long-running hardware writes.
pub fn spawn_ui_worker(commands: mpsc::Receiver<UiCommand>, bus: Connection, events: EventSender) {
    let _ = std::thread::Builder::new()
        .name("victus-tray-ui".into())
        .spawn(move || {
            while let Ok(command) = commands.recv() {
                let quit = command == UiCommand::Quit;
                if let Err(error) = control_ui(&bus, command) {
                    eprintln!("tray UI command: {error}");
                }
                if quit {
                    events.send(Event::Quit);
                    break;
                }
            }
        });
}

pub fn spawn_hardware_worker(
    socket: PathBuf,
    commands: mpsc::Receiver<HardwareCommand>,
    fan: Arc<Mutex<FanConfig>>,
    latest: Arc<Mutex<State>>,
    events: EventSender,
) {
    let _ = std::thread::Builder::new()
        .name("victus-tray-hardware".into())
        .spawn(move || {
            while let Ok(command) = commands.recv() {
                match command {
                    HardwareCommand::Profile(index) => {
                        if let Err(error) = transact(
                            &socket,
                            &format!("set-profile\t{index}"),
                            Duration::from_secs(60),
                        )
                        .and_then(|line| parse_status_response(&line))
                        {
                            eprintln!("tray profile: {error}");
                            restore_known_state(&latest, &fan, &events);
                        }
                    }
                    HardwareCommand::Fan(mode) => {
                        let current = fan.lock().expect("tray fan state").clone();
                        let mut failed = false;
                        for (request, config) in fan_requests(&current, mode) {
                            if let Err(error) = transact(&socket, &request, Duration::from_secs(10))
                                .and_then(|line| parse_status_response(&line))
                            {
                                eprintln!("tray fan mode: {error}");
                                failed = true;
                                break;
                            }
                            *fan.lock().expect("tray fan state") = config;
                        }
                        if failed {
                            restore_known_state(&latest, &fan, &events);
                        }
                    }
                    HardwareCommand::Shutdown => break,
                }
            }
        });
}

/// Re-checks the menu after a failed command: the KSNI backend toggles check
/// items on activation, so a rejected selection has to be undone with the
/// last known daemon state or the tray keeps showing it as active.
fn restore_known_state(latest: &Mutex<State>, fan: &Mutex<FanConfig>, events: &EventSender) {
    let mut state = latest.lock().expect("tray latest state").clone();
    // The fan mirror tracks every successful write, so it is at least as
    // fresh as the last streamed snapshot.
    state.fan_mode = FanMode::from_config(&fan.lock().expect("tray fan state").clone());
    events.send(Event::State(state));
}

fn fan_requests(start: &FanConfig, mode: FanMode) -> Vec<(String, FanConfig)> {
    fan_mode_steps(start, mode)
        .into_iter()
        .map(|config| (format!("fan-config\t{}", config_to_value(&config)), config))
        .collect()
}

fn control_ui(bus: &Connection, command: UiCommand) -> Result<(), String> {
    match command {
        UiCommand::Show => activate(bus),
        UiCommand::Toggle => {
            if name_has_owner(bus)? {
                activate_action(bus, "tray-toggle")
            } else {
                activate(bus)
            }
        }
        UiCommand::Quit => {
            if name_has_owner(bus)? {
                activate_action(bus, "tray-quit")
            } else {
                Ok(())
            }
        }
    }
}

fn name_has_owner(bus: &Connection) -> Result<bool, String> {
    Proxy::new(
        bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .and_then(|proxy| proxy.call("NameHasOwner", &(UI_BUS_NAME,)))
    .map_err(|error| error.to_string())
}

type Options = HashMap<String, OwnedValue>;

fn activate(bus: &Connection) -> Result<(), String> {
    call_ui(bus, "Activate", &(Options::new(),), false)
}

fn activate_action(bus: &Connection, action: &str) -> Result<(), String> {
    let parameters = (action, Vec::<OwnedValue>::new(), Options::new());
    call_ui(bus, "ActivateAction", &parameters, true)
}

fn call_ui<B>(
    bus: &Connection,
    method: &str,
    parameters: &B,
    no_auto_start: bool,
) -> Result<(), String>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let proxy = Proxy::new(bus, UI_BUS_NAME, UI_OBJECT_PATH, UI_INTERFACE)
        .map_err(|error| error.to_string())?;
    if no_auto_start {
        proxy
            .call_with_flags::<_, _, ()>(method, MethodFlags::NoAutoStart.into(), parameters)
            .map(|_| ())
    } else {
        proxy.call::<_, _, ()>(method, parameters)
    }
    .map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hub-tray/worker.rs"]
mod tests;
