use super::*;
use crate::ui::graphs::GraphSettings;
use crate::ui::readout::{Corner, Settings};
use serde_json::{json, Value};
use victus_core::{config_to_value, fan_mode_steps, FanConfig, FanMode};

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
        let from = fan_mode_steps(&start, from).pop().unwrap();
        for (name, to) in modes {
            let expected = config_to_value(&fan_mode_steps(&from, to).pop().unwrap());
            cases.push(json!({"start": config_to_value(&from), "mode": name, "expected": expected}));
        }
    }
    let script = format!("
        import {{fanMode, withFanMode, parseAnswer, vitalDetail}} from './daemon.js';
        import * as Settings from './settings.js';
        import {{SENSORS}} from './sensors.js';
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
        same(Settings.readoutTexts(null), [['—', '—', ''], ['—', '—', ''], ['', '—', '']]);
        const sensors = {{cpu_temp_c: 71.6, cpu_usage_pct: 43.2, cpu_power: ['38.4 W', ''], gpu_temp_c: null, gpu_usage_pct: null,
            gpu_power: ['Unavailable', ''], ram_usage_pct: 61, ram_used_gb: 9.12}};
        same(Settings.readoutTexts(sensors), [['72°', '43%', '38 W'], ['—', '—', ''], ['', '61%', '9.1 GB']]);
        same(Settings.load(), {{pinned: true, corner: 'bottom-left', background: 50}});
        Settings.save({{pinned: false, corner: 'top-right', background: 0}});
        same(SENSORS.map(({{key, name, unit, max}}) => [key, name, unit, max]), {sensors});
        const reading = {{...sensors, cpu_temp: ['71.6 C', ''], pwm_value: ['120 / 255', '']}};
        const find = key => SENSORS.find(sensor => sensor.key === key);
        same(['cpu-temp', 'cpu-power', 'gpu-temp', 'gpu-power', 'pwm-value', 'ram-usage', 'cpu-fan'].map(key => find(key).value(reading)),
            [71.6, 38.4, null, null, 120, 9.12, null]);
        same([find('cpu-temp').text(reading), find('cpu-fan').text(reading)], ['71.6 °C', '—']);
        same(Settings.loadGraphs(), {{sensors: ['cpu-temp', 'gpu-fan'], shown: true, pinned: true, x: 1, y: 2, width: 300, height: 50}});
        Settings.saveGraphs({{sensors: ['ram-usage'], shown: true, pinned: false, x: 3.4, y: 4, width: 500, height: 90}});
        print('passed');
    ", cases = Value::Array(cases), sensors = sensor_list());
    fs::write(root.join("test.js"), script).unwrap();
    // Both programs have to understand each other's file.
    let conf = root.join("victus-hub/overlay.conf");
    let ours = Settings { pinned: true, corner: Corner::BottomLeft, background: 50 };
    ours.save(&conf).unwrap();
    GraphSettings { sensors: vec!["cpu-temp", "gpu-fan"], shown: true, pinned: true, x: 1, y: 2, width: 300, height: 50 }.save(&conf).unwrap();
    match std::process::Command::new("gjs").arg("-m").arg(root.join("test.js")).env("XDG_CONFIG_HOME", &root).output() {
        Ok(output) => {
            assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "passed", "{}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(Settings::load(&conf), Settings { pinned: false, corner: Corner::TopRight, background: 0 });
            assert_eq!(GraphSettings::load(&conf), GraphSettings { sensors: vec!["ram-usage"], shown: true, pinned: false, x: 3, y: 4, width: 500, height: 90 });
        }
        Err(error) => eprintln!("skipped: gjs: {error}"),
    }
    let _ = fs::remove_dir_all(root);
}
