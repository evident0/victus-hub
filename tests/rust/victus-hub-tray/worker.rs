use super::*;
use crate::tray::fan_mode_key;

#[test]
fn streamed_state_preserves_capabilities() {
    let previous = State {
        profile: Some(2),
        fan_mode: FanMode::Auto,
        fan_modes: vec!["auto".into(), "max".into()],
    };
    let value = serde_json::json!({
        "profile": null,
        "fan": {"custom_curve_enabled": true, "smart_curve_enabled": true}
    });
    let config = config_from_value(value.get("fan").unwrap());
    let state = merge_state(&value, &previous, &config);
    assert_eq!(state.profile, Some(2));
    assert_eq!(state.fan_mode, FanMode::Smart);
    assert_eq!(state.fan_modes, previous.fan_modes);
}

#[test]
fn initial_state_reads_profile_and_capabilities() {
    let previous = State::default();
    let value = serde_json::json!({
        "profile": 0,
        "capabilities": {"fan_modes": ["auto", "max"]},
        "fan": {"manual_preset": "max"}
    });
    let config = config_from_value(value.get("fan").unwrap());
    let state = merge_state(&value, &previous, &config);
    assert_eq!(state.profile, Some(0));
    assert_eq!(state.fan_mode, FanMode::Max);
    assert_eq!(state.fan_modes, ["auto", "max"]);
    assert_eq!(fan_mode_key(state.fan_mode), "max");
}

#[test]
fn fan_requests_keep_daemon_transition_order() {
    let requests = fan_requests(&FanConfig::default(), FanMode::Max);
    assert_eq!(requests.len(), 3);
    assert!(
        requests
            .iter()
            .all(|(request, _)| request.starts_with("fan-config\t"))
    );
    assert!(requests[1].0.contains("\"manual_preset\":\"max\""));
    assert!(requests[2].0.contains("\"custom_curve_enabled\":false"));
}

#[test]
fn ui_dbus_parameters_have_the_expected_signatures() {
    assert_eq!((UI_BUS_NAME,).to_variant().type_().as_str(), "(s)");
    let activate = (VariantDict::new(None),).to_variant();
    assert_eq!(activate.type_().as_str(), "(a{sv})");
    let arguments: [glib::Variant; 0] = [];
    let action = ("tray-toggle", arguments.as_slice(), VariantDict::new(None)).to_variant();
    assert_eq!(action.type_().as_str(), "(sava{sv})");
}
