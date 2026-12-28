use super::*;
use serde_json::json;
use victus_core::{FanMode, DEFAULT_SOCKET};

#[test]
fn offline_model_has_no_socket_and_fan_requests_carry_the_mode() {
    let model = Model::offline(4);
    assert!(connects_to_socket(&model).is_none());
    assert_ne!(model.socket, PathBuf::from(DEFAULT_SOCKET));
    let request = fan_request(&model.state.fan.with_mode(FanMode::Smart));
    let value: Value = serde_json::from_str(request.strip_prefix("fan-config\t").unwrap()).unwrap();
    assert_eq!((&value["smart_curve_enabled"], &value["custom_curve_enabled"], &value["manual_preset"]), (&json!(true), &json!(true), &Value::Null));
}

#[test]
fn hydrate_keeps_daemon_policy_and_release_tags_parse_offline() {
    let mut model = Model::offline(1);
    model.hydrate(&json!({"fan": {"manual_preset": "max", "custom_curve_enabled": true}, "initialized": true}));
    assert_eq!(model.state.fan.manual_preset.as_deref(), Some("max"));
    assert!(model.state.initialized);
    assert_eq!(parse_release_tag(r#"{"tag_name":"v1.2.3"}"#).as_deref(), Some("v1.2.3"));
    assert!(parse_release_tag(r#"{"tag_name":"main"}"#).is_none());
    assert_eq!(update_choice("v2.0.0", "2.0.0"), UpdateChoice::Current);
    assert_eq!(update_choice("v2.0.1", "2.0.0"), UpdateChoice::Available);
    assert!(update_shell().contains(GITHUB_INSTALL_COMMAND));
    assert!(update_shell().contains("victus-hub-tray"));
    assert!(!update_shell().contains("QT_QPA_PLATFORM"));
}

#[test]
fn power_status_and_shortcut_conf_stay_on_the_given_text() {
    let root = victus_core::offline_scratch("power-status");
    assert!(root.starts_with(std::env::temp_dir()));
    assert_eq!(power_status_line(&root), "—");
    assert_eq!(power_status_line(Path::new("")), "—");
    let battery = root.join("BAT0");
    std::fs::create_dir_all(&battery).unwrap();
    std::fs::write(battery.join("type"), "Battery\n").unwrap();
    std::fs::write(battery.join("status"), "Discharging\n").unwrap();
    std::fs::write(battery.join("capacity"), "42\n").unwrap();
    assert_eq!(power_status_line(&root), "Battery · 42%");
    std::fs::write(battery.join("status"), "Full\n").unwrap();
    assert_eq!(power_status_line(&root), "AC · 42%");
    let ac = root.join("AC");
    std::fs::create_dir_all(&ac).unwrap();
    std::fs::write(ac.join("type"), "Mains\n").unwrap();
    std::fs::write(ac.join("online"), "1\n").unwrap();
    std::fs::write(battery.join("capacity"), "83\n").unwrap();
    std::fs::write(battery.join("status"), "Charging\n").unwrap();
    assert_eq!(power_status_line(&root), "AC · 83%");
    std::fs::write(ac.join("online"), "0\n").unwrap();
    assert_eq!(power_status_line(&root), "Battery · 83%");
    std::fs::write(battery.join("capacity"), "unknown\n").unwrap();
    assert_eq!(power_status_line(&root), "Battery");
    std::fs::write(ac.join("online"), "1\n").unwrap();
    assert_eq!(power_status_line(&root), "AC");
    // A wireless mouse is not what powers the laptop.
    std::fs::remove_dir_all(&ac).unwrap();
    let mouse = root.join("A-mouse");
    std::fs::create_dir_all(&mouse).unwrap();
    for (name, value) in [("type", "Battery"), ("scope", "Device"), ("status", "Discharging"), ("capacity", "12")] {
        std::fs::write(mouse.join(name), value).unwrap();
    }
    std::fs::write(battery.join("capacity"), "83\n").unwrap();
    assert_eq!(power_status_line(&root), "AC · 83%");

    let text = "[General]\nheight=680\n\n[programShortcut]\nenabled=true\nkey=149\nmods=\n\n[window]\nwidth=460\n";
    assert_eq!(program_shortcut_from_conf(text), (Vec::<i32>::new(), 149));

    // A new user gets the OMEN key; one who cleared the shortcut keeps none.
    assert_eq!(program_shortcut_from_conf(""), (Vec::new(), 149));
    assert_eq!(program_shortcut_from_conf("[General]\nheight=680\n"), (Vec::new(), 149));
    assert_eq!(program_shortcut_from_conf("[programShortcut]\nenabled=false\nkey=0\nmods=\n"), (Vec::new(), 0));
    assert_eq!(Model::offline(1).host.shortcut_key, 149);
}

#[test]
fn undervolt_offsets_are_read_from_their_section() {
    let text = "[General]\nheight=680\n\n[intelUndervolt]\ncore=-100\ncache=-50\n\n[programShortcut]\nkey=149\nmods=\n";
    assert_eq!(undervolt_from_conf(text), (-100, -50));
    let mut model = Model::offline(1);
    model.hydrate(&serde_json::json!({"profile": 2}));
    assert_eq!(model.profile, 2);
}

#[test]
fn the_daemons_keys_make_a_per_key_keyboard() {
    let mut model = Model::offline(1);
    model.host.keyboard = false;
    model.adopt_keys(&serde_json::json!({"capabilities": {"keyboard_lighting": false}}));
    assert!(!model.host.keyboard && model.zones == 1);
    let keys = victus_hw::sample_keys();
    model.adopt_keys(&serde_json::json!({"capabilities": {"keyboard_keys": victus_core::keys_to_value(&keys)}}));
    assert!(model.host.keyboard && model.zones == 90 && model.host.keys.len() == 90);
}
