use super::*;

#[test]
fn settings_survive_saving_and_ignore_what_is_unknown() {
    let root = victus_core::offline_scratch("readout");
    let path = root.join("victus-hub/overlay.conf");
    assert_eq!(Settings::load(&path), Settings::default());
    for spot in Spot::EDGES.into_iter().map(|(spot, _)| spot).chain([Spot::At(0, 0), Spot::At(1200, 37)]) {
        for (layout, size) in Layout::ALL.into_iter().zip([TextSize::Small, TextSize::Large]) {
            let settings = Settings { pinned: true, spot, background: 25, layout, size, show: Items::of(&[Item::Low, Item::Vram]) };
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path), settings);
        }
    }
    Settings { show: Items::of(&[]), ..Settings::default() }.save(&path).unwrap();
    assert_eq!(Settings::load(&path).show, Items::of(&[]), "nothing is not the same as not chosen yet");
    std::fs::write(&path, "[readout]\npinned=perhaps\ncorner=middle\nbackground=33\nlayout=round\nsize=7\n").unwrap();
    assert_eq!(Settings::load(&path), Settings::default());
    std::fs::write(&path, "[readout]\npinned=true\ncorner=top-right\nbackground=50\n").unwrap();
    assert_eq!(Settings::load(&path), Settings { pinned: true, spot: Spot::TopRight, background: 50, ..Settings::default() }, "settings of version 2.2.1");
    std::fs::write(&path, "[readout]\ncorner=free\nx=12\n").unwrap();
    assert_eq!(Settings::load(&path), Settings::default(), "half a place");
    std::fs::write(&path, "not a settings file").unwrap();
    assert_eq!(Settings::load(&path), Settings::default());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn only_what_is_shown_is_read() {
    assert!(Items::of(&[Item::Fps, Item::Time, Item::Clocks]).sensor_keys().is_empty());
    assert_eq!(Items::of(&[Item::Cpu, Item::Clocks]).sensor_keys(), ["cpu-temp", "cpu-usage", "cpu-power", "cpu-clock"]);
    assert_eq!(Items::of(&[Item::Vram, Item::Battery]).sensor_keys(), ["gpu-temp", "gpu-memory", "battery"]);
    let all = Items::of(&Item::ALL).sensor_keys().into_iter().map(str::to_owned).collect::<Vec<_>>();
    assert!(victus_core::unknown_sensor_keys(&all).is_empty(), "the daemon refuses a request with a key it does not know");
}

#[test]
fn a_sleeping_gpu_and_a_low_battery_are_told() {
    let show = Items::of(&[Item::Gpu, Item::Vram, Item::Battery]);
    let mut sensors = SensorSnapshot { battery_pct: Some(18.0), plugged_in: Some(false), ..Default::default() };
    sensors.gpu_temp.value = "Suspended".into();
    let found = rows(show, Some(&sensors), "");
    assert_eq!(found.iter().map(|row| (row.name, row.value.as_str(), row.level)).collect::<Vec<_>>(),
        [("GPU", "asleep", Level::Usual), ("VRAM", "asleep", Level::Usual), ("BAT", "18%", Level::Warm)]);
    sensors.plugged_in = Some(true);
    assert_eq!(rows(show, Some(&sensors), "")[2].level, Level::Usual);
}
