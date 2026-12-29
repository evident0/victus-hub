//! Unprivileged Victus Hub UI model.
//!
//! Window, socket, and D-Bus setup live in the binary. These functions only
//! plan requests and render text.

#![allow(clippy::missing_errors_doc, clippy::missing_panics_doc, clippy::must_use_candidate)]
#![allow(clippy::module_name_repetitions, clippy::doc_markdown, clippy::too_many_lines)]

use std::path::{Path, PathBuf};

use serde_json::Value;
use victus_core::{
    config_to_value, keys_from_value, lighting_to_value, release_is_newer, state_from_value, DaemonState,
    FanConfig, KeySpot, LightingSettings, SensorSnapshot,
};

mod gnome;
pub mod legacy;
mod persist;
pub mod ui;

pub const PAGES: [&str; 6] = ["Home", "Power", "Fans", "Keyboard", "Sensors", "Settings"];
pub const GITHUB_INSTALL_COMMAND: &str =
    "curl -sL https://raw.githubusercontent.com/evident0/victus-hub/master/install.sh | sudo bash";
pub const RELEASE_URL: &str = "https://api.github.com/repos/evident0/victus-hub/releases/latest";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateChoice {
    Current,
    Available,
    Invalid,
}

pub fn update_choice(tag: &str, installed: &str) -> UpdateChoice {
    match (release_is_newer(tag, installed), release_is_newer(installed, tag)) {
        (Ok(true), _) => UpdateChoice::Available,
        (Ok(false), Ok(false)) | (_, Ok(true)) => UpdateChoice::Current,
        _ => UpdateChoice::Invalid,
    }
}

pub fn parse_release_tag(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    let tag = value.get("tag_name")?.as_str()?.trim().to_owned();
    matches!(update_choice(&tag, "0.0.0"), UpdateChoice::Available).then_some(tag)
}

pub fn fan_request(config: &FanConfig) -> String {
    format!("fan-config\t{}", config_to_value(config))
}

pub fn lighting_request(settings: &LightingSettings) -> String {
    format!("lighting-config\t{}", lighting_to_value(settings))
}

pub fn update_shell() -> String {
    format!(
        "set -o pipefail; {GITHUB_INSTALL_COMMAND}; status=$?; if [ -x /opt/victus-hub-app/current/bin/victus-hub-tray ]; then setsid /opt/victus-hub-app/current/bin/victus-hub-tray </dev/null >/dev/null 2>&1 & fi; if [ -x /usr/local/bin/victus-hub ]; then setsid env VICTUS_HUB_DEBUG_LEVEL=0 /usr/local/bin/victus-hub </dev/null >/dev/null 2>&1 & fi; printf '\\nUpdate finished (exit %s). You can close this window.\\n' \"$status\"; sleep infinity"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrequencyWindow {
    pub lower: i32,
    pub upper: i32,
    pub minimum: i32,
    pub maximum: i32,
    pub policies: usize,
    pub mixed: bool,
}

#[derive(Debug, Clone)]
pub struct MuxChoice {
    pub label: String,
    pub index: i32,
}

/// Read-only facts gathered by the binary. Library code only uses the paths stored here.
#[derive(Debug, Clone)]
pub struct HostView {
    pub intel: bool,
    pub keyboard: bool,
    /// White backlight: on and off only.
    pub keyboard_white: bool,
    /// The keys of a per-key keyboard, one zone each. Empty for any other.
    pub keys: Vec<KeySpot>,
    pub fan_modes: Vec<String>,
    pub frequency: Option<FrequencyWindow>,
    pub frequency_error: String,
    pub power_supply: PathBuf,
    pub conf_path: PathBuf,
    pub shortcut_mods: Vec<i32>,
    pub shortcut_key: i32,
    pub mux: Vec<MuxChoice>,
    pub mux_index: i32,
    pub product: String,
    pub gpu_name: String,
    /// The firmware lets the GPU's power be chosen.
    pub gpu_power: bool,
    /// The firmware reports a budget shared by the CPU and the GPU.
    pub power_gain: bool,
    /// The firmware can stop charging.
    pub battery_limit: bool,
    /// The GPU has a fan of its own.
    pub separate_fans: bool,
    pub undervolt: (i32, i32),
    pub undervolt_kind: Option<victus_core::UndervoltKind>,
}

impl Default for HostView {
    fn default() -> Self {
        Self {
            intel: false,
            keyboard: true,
            keyboard_white: false,
            keys: Vec::new(),
            fan_modes: ["auto", "smart", "max", "custom"].into_iter().map(str::to_owned).collect(),
            frequency: None,
            frequency_error: String::new(),
            power_supply: PathBuf::new(),
            conf_path: PathBuf::new(),
            shortcut_mods: Vec::new(),
            shortcut_key: victus_core::default_shortcut().1,
            mux: Vec::new(),
            mux_index: -1,
            product: String::new(),
            gpu_name: String::new(),
            gpu_power: false,
            power_gain: false,
            battery_limit: false,
            separate_fans: false,
            undervolt: (0, 0),
            undervolt_kind: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Model {
    pub page: usize,
    pub profile: i32,
    pub offline: bool,
    pub socket: PathBuf,
    pub state: DaemonState,
    pub zones: i32,
    pub status: String,
    pub snapshot: SensorSnapshot,
    pub host: HostView,
}

impl Model {
    pub fn offline(zones: i32) -> Self {
        Self {
            page: 0,
            profile: 1,
            offline: true,
            socket: PathBuf::new(),
            state: DaemonState::default(),
            zones: zones.max(1),
            status: "Offline preview".into(),
            snapshot: SensorSnapshot::default(),
            host: HostView::default(),
        }
    }

    pub fn live(socket: PathBuf, zones: i32) -> Self {
        let mut model = Self::offline(zones);
        model.offline = false;
        model.socket = socket;
        model.status.clear();
        model
    }

    /// Take daemon state as authoritative. Local defaults are not pushed back.
    pub fn hydrate(&mut self, value: &Value) {
        self.state = state_from_value(value);
        if let Some(profile) = value.get("profile").and_then(Value::as_i64).filter(|index| (0..=2).contains(index)) {
            self.profile = profile as i32;
        }
    }

    /// Take over the daemon's per-key keyboard, which has no zone LEDs to find
    /// here. Only before the pages are built, because they depend on it.
    pub fn adopt_keys(&mut self, value: &Value) {
        let keys = value.pointer("/capabilities/keyboard_keys").map(keys_from_value).unwrap_or_default();
        if !keys.is_empty() { self.set_keys(keys); }
    }

    pub fn set_keys(&mut self, keys: Vec<KeySpot>) {
        self.zones = keys.len() as i32;
        self.host.keyboard = true;
        self.host.keyboard_white = false;
        self.host.keys = keys;
    }
}

/// Footer text from the power supplies in `root`, or a dash if they say nothing.
pub fn power_status_line(root: &Path) -> String {
    let Some(plugged_in) = victus_hw::ac_online(root) else { return "—".into() };
    let source = if plugged_in { "AC" } else { "Battery" };
    match victus_hw::read_battery_percent(root) {
        Some(percent @ 0..=100) => format!("{source} · {percent}%"),
        _ => source.into(),
    }
}

/// Read a legacy Qt QVariant shortcut or the `[programShortcut]` section. With
/// neither, the user has not chosen and gets the default.
pub fn program_shortcut_from_conf(text: &str) -> (Vec<i32>, i32) {
    let values = legacy::settings(text);
    if !values.contains_key("programShortcut/key") {
        if let Some(binding) = values.get("programShortcut").and_then(Value::as_object) {
            if binding.get("enabled").and_then(Value::as_bool) == Some(false) { return (Vec::new(), 0); }
            let mods = binding.get("mods").and_then(Value::as_array).map(|items| {
                items.iter().filter_map(Value::as_i64).filter_map(|value| i32::try_from(value).ok()).collect::<Vec<_>>()
            }).unwrap_or_default();
            let key = binding.get("key").and_then(Value::as_i64).and_then(|value| i32::try_from(value).ok()).unwrap_or(0);
            return victus_core::validate_shortcut(&mods, key).unwrap_or_default();
        }
    }
    let mut section = false;
    let mut chosen = false;
    let mut key = 0;
    let mut mods = Vec::new();
    let mut enabled = true;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('[') {
            section = rest.trim_end_matches(']').eq_ignore_ascii_case("programShortcut");
            chosen |= section;
            continue;
        }
        if !section {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else { continue };
        match name.trim() {
            "enabled" => enabled = !matches!(value.trim(), "false" | "0"),
            "key" => key = value.trim().parse().unwrap_or(0),
            "mods" => {
                mods = value.split([',', ' ']).filter(|part| !part.is_empty()).filter_map(|part| part.parse().ok()).collect();
            }
            _ => {}
        }
    }
    if !chosen { return victus_core::default_shortcut(); }
    if enabled { victus_core::validate_shortcut(&mods, key).unwrap_or_default() } else { (Vec::new(), 0) }
}

pub fn undervolt_from_conf(text: &str) -> (i32, i32) {
    let mut section = false;
    let mut offsets = (0, 0);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') { section = line.eq_ignore_ascii_case("[intelUndervolt]"); continue; }
        if !section { continue; }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim().parse::<i32>().unwrap_or(0).clamp(-250, 0);
        match key.trim() { "core" => offsets.0 = value, "cache" => offsets.1 = value, _ => {} }
    }
    offsets
}

pub fn connects_to_socket(model: &Model) -> Option<&Path> {
    if model.offline || model.socket.as_os_str().is_empty() {
        None
    } else {
        Some(model.socket.as_path())
    }
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hub/lib.rs"]
mod tests;
