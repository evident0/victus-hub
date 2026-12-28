use super::*;
use crate::ui::graphs::GraphSettings;
use crate::ui::frames::FrameTimes;
use crate::ui::readout_place::{beside, drag, place, Area};
use crate::ui::readout::{rows, Item, Items, Layout, Level, Settings, Spot, TextSize};
use serde_json::{json, Value};
use victus_core::{snapshot_to_value, config_to_value, FanConfig, FanMode, SensorSnapshot};

#[test]
fn installing_writes_the_extension_and_updates_an_old_one() {
    let root = victus_core::offline_scratch("gnome-extension");
    let directory = root.join("extensions").join(UUID);
    assert!(!is_installed(&directory));
    assert!(install(&directory).unwrap());
    assert!(is_installed(&directory));
    assert!(!install(&directory).unwrap(), "an up to date extension was reported as updated");
    let metadata: Value = serde_json::from_str(&fs::read_to_string(directory.join("metadata.json")).unwrap()).unwrap();
    assert_eq!(metadata["uuid"], UUID, "GNOME ignores an extension whose folder has another name");
    fs::write(directory.join("extension.js"), "old").unwrap();
    assert!(install(&directory).unwrap());
    assert_eq!(fs::read_to_string(directory.join("extension.js")).unwrap(), FILES[1].1);
    fs::remove_dir_all(&directory).unwrap();
    fs::write(&directory, "").unwrap();
    assert!(install(&directory).is_err());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn enabling_keeps_the_other_extensions() {
    let others = vec!["a@b".to_owned(), "c@d".to_owned()];
    let enabled = with_uuid(others.clone(), true);
    assert_eq!(enabled, ["a@b", "c@d", UUID]);
    assert_eq!(with_uuid(enabled.clone(), true), enabled);
    assert_eq!(with_uuid(enabled, false), others);
}

#[test]
fn the_note_says_what_is_left_to_do() {
    assert!(note(None, false).contains("Log out"));
    assert!(note(Some(1.0), true).contains("turned off"));
    assert!(note(Some(4.0), false).contains("version"));
    assert_eq!(note(Some(1.0), false), "");
}

fn sensor_list() -> Value {
    crate::ui::pages::graphable_sensors().map(|meta| json!([meta.key, meta.name, meta.unit, meta.max as i64])).collect()
}

/// What both readouts have to say about the same sensors.
fn readout_cases() -> Value {
    let mut full = SensorSnapshot {
        cpu_temp_c: Some(71.6), cpu_usage_pct: Some(43.2), cpu_clock_mhz: Some(4213.0), gpu_temp_c: Some(96.0), gpu_usage_pct: Some(99.0),
        gpu_clock_mhz: Some(2310.0), gpu_memory_used_gb: Some(5.32), gpu_memory_total_gb: Some(7.99), ram_used_gb: Some(9.12),
        ram_total_gb: Some(14.9), battery_pct: Some(15.0), plugged_in: Some(false), ..Default::default()
    };
    for (reading, text) in [(&mut full.cpu_power, "38.4 W"), (&mut full.gpu_power, "92.1 W"), (&mut full.cpu_fan, "3400 RPM"), (&mut full.gpu_fan, "3600 RPM")] {
        reading.value = text.into();
    }
    let mut poor = SensorSnapshot { cpu_temp_c: Some(90.0), battery_pct: Some(87.0), plugged_in: Some(true), ..Default::default() };
    for reading in [&mut poor.cpu_power, &mut poor.gpu_fan] { reading.value = "Unavailable".into(); }
    poor.gpu_temp.value = "Suspended".into();
    let mut off = poor.clone();
    off.gpu_temp.value = "Disabled".into();
    let mut cases = Vec::new();
    for show in [Item::ALL.to_vec(), vec![Item::Cpu, Item::Gpu, Item::Fans], vec![Item::Vram, Item::Time], vec![Item::Fps, Item::Clocks], vec![]] {
        let items = Items::of(&show);
        let keys = show.iter().map(|item| item.key()).collect::<Vec<_>>();
        for sensors in [None, Some(&full), Some(&poor), Some(&off)] {
            let expected = rows(items, sensors, "17:05").into_iter().map(|row| {
                let level = match row.level { Level::Usual => "usual", Level::Warm => "warm", Level::Hot => "hot" };
                json!([row.name, row.value, level, row.details])
            }).collect::<Vec<_>>();
            cases.push(json!({"show": keys, "sensors": sensors.map(snapshot_to_value), "rows": expected, "keys": items.sensor_keys()}));
        }
    }
    Value::Array(cases)
}

/// The rates of some games.
fn frame_cases() -> Value {
    [(1200, 6.9, 40, 33.0), (700, 16.7, 1000, 0.0), (300, 10.0, 7, 25.0), (1, 5.0, 2, 5.0), (5000, 4.0, 90, 1200.0)].into_iter().map(|(count, length, every, slow)| {
        let (mut frames, mut times, mut time) = (FrameTimes::default(), Vec::new(), 5000.0);
        for index in 1..=count {
            time += if index % every == 0 { slow } else { length };
            frames.add(time);
            times.push(time);
        }
        let rates = frames.read(time + 3.0);
        json!({"times": times, "now": time + 3.0, "fps": rates.fps, "low": rates.low, "graph": rates.graph})
    }).collect()
}

/// Readouts of some sizes that are placed and dragged.
fn place_cases() -> Value {
    let corner = |spot: Spot, (x, y): (i32, i32)| {
        let name = Spot::EDGES.into_iter().find(|(edge, _)| *edge == spot).map_or("free", |(_, name)| name);
        json!({"corner": name, "x": x, "y": y})
    };
    let monitor = (1919, 1080);
    let mut cases = Vec::new();
    for area in [Area { x: 0, y: 32, width: 1919, height: 1048 }, Area { x: 67, y: 0, width: 1852, height: 1035 }] {
        for size in [(259, 281), (904, 58), (2100, 60)] {
            let panel = Area { x: 1515, y: 24, width: 380, height: 541 };
            let free = [Spot::At(0, 0), Spot::At(1700, 400), Spot::At(9000, 9000)];
            for spot in Spot::EDGES.into_iter().map(|(spot, _)| spot).chain(free) {
                let at = place(spot, size, monitor, area);
                let own = if let Spot::At(x, y) = spot { (x, y) } else { (0, 0) };
                let moves = [(3.0, -5.4), (-28.0, 9.0), (-60.0, 70.0), (300.0, 10.0), (-820.0, -380.0), (4000.0, 4000.0)].map(|by| {
                    let moved = drag(at, by, size, monitor, area);
                    let after = corner(moved.spot, moved.at);
                    json!({"by": by, "corner": after["corner"], "at": moved.at, "outline": moved.outline})
                });
                cases.push(json!({"spot": corner(spot, own), "size": size, "monitor": monitor, "area": [area.x, area.y, area.width, area.height],
                    "at": at, "panel": [panel.x, panel.y, panel.width, panel.height], "beside": beside(at, size, &[panel]), "moves": moves}));
            }
        }
    }
    Value::Array(cases)
}

/// The extension has its own copy of the fan modes, the sensors and the
/// settings of the readout and graphs, which have to agree with ours. Needs gjs.
#[test]
fn the_extension_agrees_with_this_program() {
    let root = victus_core::offline_scratch("gnome-fans");
    install(&root).unwrap();
    let modes = [("auto", FanMode::Auto), ("smart", FanMode::Smart), ("max", FanMode::Max), ("custom", FanMode::Custom)];
    let start = FanConfig { min_fan_change_pct: 4.0, ..FanConfig::default() };
    let mut cases = Vec::new();
    for (_, from) in modes {
        let from = start.with_mode(from);
        for (name, to) in modes {
            let expected = config_to_value(&from.with_mode(to));
            cases.push(json!({"start": config_to_value(&from), "mode": name, "expected": expected}));
        }
    }
    let script = format!("
        import {{fanMode, withFanMode, parseAnswer, vitalDetail}} from './daemon.js';
        import * as Settings from './settings.js';
        import {{SENSORS}} from './sensors.js';
        import {{FrameTimes}} from './fps.js';
        import {{beside, drag, place}} from './place.js';
        const same = (a, b) => {{ if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${{JSON.stringify(a)}} is not ${{JSON.stringify(b)}}`); }};
        for (const {{start, mode, expected}} of {cases}) {{
            const result = withFanMode(start, mode);
            for (const key of Object.keys(expected)) same(result[key], expected[key]);
            same(fanMode(result), mode);
        }}
        same(parseAnswer('OK\\ta\\tb\\n'), 'a\\tb');
        same(parseAnswer('OK'), '');
        let message = '';
        try {{ parseAnswer('ERR\\taccess denied\\n'); }} catch (error) {{ message = error.message; }}
        same(message, 'access denied');
        same(vitalDetail('45.4 W', '2100 RPM'), '45 W · 2100 RPM');
        same(vitalDetail('Unavailable', 'Unavailable'), '');
        for (const {{show, sensors, rows, keys}} of {readouts}) {{
            same(Settings.readoutRows(show, sensors, '17:05').map(({{name, value, level, details}}) => [name, value, level, details]), rows);
            same([...Settings.sensorKeys(show)].sort(), keys.sort());
        }}
        for (const {{spot, size, monitor, area, at, panel, beside: moved, moves}} of {places}) {{
            same(place(spot, size, monitor, area), at);
            same(beside(at, size, [panel]), moved);
            for (const {{by, corner, at: end, outline}} of moves) {{
                const result = drag(at, by, size, monitor, area);
                same([result.corner, result.at, result.outline], [corner, end, outline]);
            }}
        }}
        const close = (a, b) => {{ if (a !== b && !(Math.abs(a - b) < 1e-6)) throw new Error(`${{a}} is not ${{b}}`); }};
        for (const {{times, now, fps, low, graph}} of {games}) {{
            const frames = new FrameTimes();
            times.forEach(time => frames.add(time));
            const rates = frames.read(now);
            close(rates.fps, fps);
            close(rates.low, low);
            same(rates.graph.length, graph.length);
            graph.forEach((length, index) => close(rates.graph[index], length));
        }}
        const sensors = {{cpu_temp_c: 71.6, cpu_usage_pct: 43.2, cpu_power: ['38.4 W', ''], gpu_temp_c: null, gpu_usage_pct: null,
            gpu_power: ['Unavailable', ''], ram_usage_pct: 61, ram_used_gb: 9.12}};
        same(Settings.load(), {{pinned: true, corner: 'bottom', x: 0, y: 0, background: 50, layout: 'line', size: 'large', show: ['cpu', 'time']}});
        await Settings.save({{pinned: false, corner: 'free', x: 640, y: 12, background: 0, layout: 'card', size: 'small', show: ['fps', 'vram']}});
        same(SENSORS.map(({{key, name, unit, max}}) => [key, name, unit, max]), {sensors});
        const reading = {{...sensors, cpu_temp: ['71.6 C', ''], pwm_value: ['120 / 255', '']}};
        const find = key => SENSORS.find(sensor => sensor.key === key);
        same(['cpu-temp', 'cpu-power', 'gpu-temp', 'gpu-power', 'pwm-value', 'ram-usage', 'cpu-fan'].map(key => find(key).value(reading)),
            [71.6, 38.4, null, null, 120, 9.12, null]);
        same([find('cpu-temp').text(reading), find('cpu-fan').text(reading)], ['71.6 °C', '—']);
        same(Settings.loadGraphs(), {{sensors: ['cpu-temp', 'gpu-fan'], shown: true, pinned: true, x: 1, y: 2, width: 300, height: 50}});
        // Each of these has to wait for the one before.
        Settings.saveGraphs({{sensors: [], shown: false, pinned: true, x: 9, y: 9, width: 300, height: 50}});
        await Settings.saveGraphs({{sensors: ['ram-usage'], shown: true, pinned: false, x: 3.4, y: 4, width: 500, height: 90}});
        print('passed');
    ", cases = Value::Array(cases), sensors = sensor_list(), readouts = readout_cases(), games = frame_cases(), places = place_cases());
    fs::write(root.join("test.js"), script).unwrap();
    // Both programs have to understand each other's file.
    let conf = root.join("victus-hub/overlay.conf");
    let ours = Settings {
        pinned: true, spot: Spot::Bottom, background: 50, layout: Layout::Line, size: TextSize::Large, show: Items::of(&[Item::Cpu, Item::Time]),
    };
    ours.save(&conf).unwrap();
    GraphSettings { sensors: vec!["cpu-temp", "gpu-fan"], shown: true, pinned: true, x: 1, y: 2, width: 300, height: 50 }.save(&conf).unwrap();
    match std::process::Command::new("gjs").arg("-m").arg(root.join("test.js")).env("XDG_CONFIG_HOME", &root).output() {
        Ok(output) => {
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "passed", "{}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(Settings::load(&conf), Settings {
                pinned: false, spot: Spot::At(640, 12), background: 0, layout: Layout::Card, size: TextSize::Small, show: Items::of(&[Item::Fps, Item::Vram]),
            });
            assert_eq!(GraphSettings::load(&conf), GraphSettings { sensors: vec!["ram-usage"], shown: true, pinned: false, x: 3, y: 4, width: 500, height: 90 });
        }
        Err(error) => eprintln!("skipped: gjs: {error}"),
    }
    let _ = fs::remove_dir_all(root);
}
