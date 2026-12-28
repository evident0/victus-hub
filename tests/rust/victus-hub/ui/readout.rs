use super::*;

#[test]
fn settings_survive_saving_and_ignore_what_is_unknown() {
    let root = victus_core::offline_scratch("readout");
    let path = root.join("victus-hub/overlay.conf");
    let default = Settings { pinned: false, corner: Corner::TopLeft, background: 75 };
    assert_eq!(Settings::load(&path), default);
    for corner in Corner::ALL {
        let settings = Settings { pinned: true, corner, background: 25 };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
    }
    std::fs::write(&path, "[readout]\npinned=perhaps\ncorner=middle\nbackground=33\n").unwrap();
    assert_eq!(Settings::load(&path), default);
    std::fs::write(&path, "not a settings file").unwrap();
    assert_eq!(Settings::load(&path), default);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn missing_readings_are_dashes_or_left_out() {
    assert_eq!(texts(None), [["—", "—", ""], ["—", "—", ""], ["", "—", ""]]);
    let mut sensors = SensorSnapshot {
        cpu_temp_c: Some(71.6), cpu_usage_pct: Some(43.2), ram_usage_pct: Some(61.0), ram_used_gb: Some(9.12), ..Default::default()
    };
    sensors.cpu_power.value = "38.4 W".into();
    sensors.gpu_power.value = "Unavailable".into();
    assert_eq!(texts(Some(&sensors)), [["72°", "43%", "38 W"], ["—", "—", ""], ["", "61%", "9.1 GB"]]);
}
