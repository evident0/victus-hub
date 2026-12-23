use super::*;
use victus_core::{match_request, state_to_value, DaemonState};

fn state() -> Value {
    let mut state = state_to_value(&DaemonState::default());
    state["profile"] = 2.into();
    state["capabilities"] = serde_json::json!({
        "fan_modes": ["auto", "max"], "gpu_power": true, "power_gain": true, "battery_limit": true,
        "gpu_mux": {"modes": [{"name": "hybrid", "index": 0}, {"name": "uma", "index": 3}], "current_index": 0},
    });
    state
}

#[test]
fn commands_become_requests_the_daemon_knows() {
    let state = state();
    for (args, expected) in [
        (["profile", "eco"], "set-profile\t0"),
        (["gpu-power", "max"], "gpu-power\t3"),
        (["power-gain", "15"], "power-gain\t15"),
        (["battery-limit", "80"], "battery-limit\t80"),
        (["battery-limit", "80%"], "battery-limit\t80"),
        (["battery-limit", "off"], "battery-limit\t0"),
        (["mux", "uma"], "gpu-mux-mode\t3"),
    ] {
        assert_eq!(requests(&args, &state).unwrap(), [expected]);
        assert!(match_request(expected).is_some());
    }
    let fan = requests(&["fan", "max"], &state).unwrap().remove(0);
    let config = victus_core::config_from_value(&serde_json::from_str(fan.strip_prefix("fan-config\t").unwrap()).unwrap());
    assert_eq!(FanMode::from_config(&config), FanMode::Max);
    let light = requests(&["light", "#00ff7f"], &state).unwrap().remove(0);
    let light: Value = serde_json::from_str(light.strip_prefix("lighting-config\t").unwrap()).unwrap();
    assert_eq!((light["color"].as_str(), light["enabled"].as_bool()), (Some("#00ff7f"), Some(true)));
}

#[test]
fn wrong_or_unavailable_choices_are_refused_before_anything_is_sent() {
    let mut state = state();
    for args in [
        ["profile", "fast"], ["fan", "custom"], ["fan", "50"], ["power-gain", "16"], ["power-gain", "-1"],
        ["battery-limit", "0"], ["battery-limit", "20"], ["mux", "discrete"], ["light", "red"], ["light", "#ééé"], ["reboot", "now"],
    ] {
        assert!(requests(&args, &state).is_err(), "{args:?}");
    }
    assert!(summary(&state).starts_with("Profile: performance\nFans: auto\nGPU power: auto"));
    state["capabilities"] = Value::Null;
    for args in [["gpu-power", "max"], ["power-gain", "5"], ["battery-limit", "80"], ["mux", "uma"], ["fan", "auto"]] {
        assert!(requests(&args, &state).is_err(), "{args:?}");
    }
    assert!(!summary(&state).contains("GPU"));
}

#[test]
fn status_asks_for_sensors_the_daemon_knows() {
    let (_, keys) = match_request(SENSORS).unwrap();
    let keys: Vec<String> = keys.trim().split(',').map(str::to_owned).collect();
    assert_eq!(keys.len(), 4);
    assert!(victus_core::unknown_sensor_keys(&keys).is_empty());
}
