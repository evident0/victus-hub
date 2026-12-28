use super::*;
use serde_json::{json, Value};
use victus_core::{config_to_value, fan_mode_steps, FanConfig, FanMode};

#[test]
fn installing_writes_the_extension_and_updates_an_old_one() {
    let root = victus_core::offline_scratch("gnome-extension");
    let directory = root.join("extensions").join(UUID);
    assert!(!is_installed(&directory));
    install(&directory).unwrap();
    assert!(is_installed(&directory));
    let metadata: Value = serde_json::from_str(&fs::read_to_string(directory.join("metadata.json")).unwrap()).unwrap();
    assert_eq!(metadata["uuid"], UUID, "GNOME ignores an extension whose folder has another name");
    fs::write(directory.join("extension.js"), "old").unwrap();
    install(&directory).unwrap();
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

/// The extension changes the daemon's fan settings by itself, so it has to
/// agree with victus-core. Needs gjs.
#[test]
fn the_extension_agrees_with_the_fan_modes() {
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
        print('passed');
    ", cases = Value::Array(cases));
    fs::write(root.join("test.js"), script).unwrap();
    match std::process::Command::new("gjs").arg("-m").arg(root.join("test.js")).output() {
        Ok(output) => assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "passed", "{}", String::from_utf8_lossy(&output.stderr)),
        Err(error) => eprintln!("skipped: gjs: {error}"),
    }
    let _ = fs::remove_dir_all(root);
}
