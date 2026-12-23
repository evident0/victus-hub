use super::*;
use crate::platform::FakePlatform;
use victus_core::offline_scratch;

fn runtime(dir: &std::path::Path) -> Runtime<FakePlatform> {
    Runtime::new(
        dir.join("state.json"),
        &dir.join("shortcuts.json"),
        FakePlatform::default(),
    )
}

#[test]
fn uninitialized_daemon_imports_desktop_config_and_applies_it() {
    let dir = offline_scratch("import");
    let config = dir.join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.json"),
        r#"{"custom_curve_enabled":true,"manual_preset":null}"#,
    )
    .unwrap();
    std::fs::write(
        config.join("victus-hub.conf"),
        "[powerLimits]\nenabled=true\nstapm=40000\nfast=40000\nslow=40000\ntctlTemp=95\nreapplySeconds=5\n[cpuFrequency]\nlimits=1658352, 4600000\n",
    )
    .unwrap();
    let mut runtime = runtime(&dir);
    assert!(!runtime.snapshot().initialized);
    assert!(runtime.import_desktop_config(&config));
    let state = runtime.snapshot();
    assert!(state.initialized);
    assert!(state.fan.custom_enabled);
    assert!(state.fan.manual_preset.is_none());
    assert!(state.power.enabled);
    assert_eq!(state.power.stapm_limit, 40_000);
    assert_eq!(state.power.reapply_seconds, 5);
    assert_eq!(state.cpu_frequency, Some((1_658_352, 4_600_000)));
    assert!(
        runtime
            .platform
            .log
            .iter()
            .any(|line| line == "pwm-enable 1"),
        "{:?}",
        runtime.platform.log
    );
    assert!(
        runtime
            .platform
            .log
            .iter()
            .any(|line| line == "cpufreq 1658352 4600000"),
        "{:?}",
        runtime.platform.log
    );
    let (policy, frequency) = runtime.power_plan(1.0).expect("saved power policy is due");
    assert_eq!(policy.stapm_limit, 40_000);
    assert_eq!(frequency, Some((1_658_352, 4_600_000)));
    let saved = victus_core::load_state(&dir.join("state.json"));
    assert!(saved.initialized);
    assert!(saved.fan.custom_enabled);
    std::fs::write(
        config.join("config.json"),
        r#"{"custom_curve_enabled":false}"#,
    )
    .unwrap();
    assert!(!runtime.import_desktop_config(&config));
    assert!(runtime.snapshot().fan.custom_enabled);
}

#[test]
fn missing_desktop_config_stays_uninitialized() {
    let dir = offline_scratch("import-missing");
    let config = dir.join("config");
    std::fs::create_dir_all(&config).unwrap();
    let mut runtime = runtime(&dir);
    assert!(!runtime.import_desktop_config(&config));
    assert!(!runtime.snapshot().initialized);
    assert!(runtime.platform.log.is_empty());
    assert!(!dir.join("state.json").exists());
}

#[test]
fn initialized_daemon_does_not_reread_desktop_config() {
    let dir = offline_scratch("import-ready");
    let mut state = victus_core::DaemonState::default();
    state.initialized = true;
    victus_core::save_state(&state, &dir.join("state.json")).unwrap();
    let config = dir.join("config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("config.json"),
        r#"{"custom_curve_enabled":true,"manual_preset":null}"#,
    )
    .unwrap();
    let mut runtime = runtime(&dir);
    assert!(runtime.snapshot().initialized);
    assert!(!runtime.import_desktop_config(&config));
    assert!(!runtime.snapshot().fan.custom_enabled);
    assert!(runtime.platform.log.is_empty());
}

#[test]
fn a_sleeping_gpu_stops_holding_the_fan_curve() {
    let dir = offline_scratch("gpu-asleep");
    let mut runtime = runtime(&dir);
    runtime.set_fan_config(FanConfig { custom_enabled: true, ..FanConfig::default() });
    runtime.platform.temps = (Some(45.0), Some(97.0));
    for tick in 0..30 {
        runtime.fan_poll(f64::from(tick));
    }
    let hot = runtime.fan.state.last_written_pct.expect("curve wrote a speed");
    assert!(runtime.fan.state.gpu_overheating);

    // The sensor only failed to answer: keep cooling for the last reading.
    runtime.platform.temps = (Some(45.0), None);
    runtime.fan_poll(30.0);
    assert_eq!(runtime.fan.state.last_written_pct, Some(hot));

    // The card is in D3: only the CPU drives the fans once the overheat cooldown ends.
    runtime.platform.gpu_asleep = true;
    runtime.fan_poll(31.0);
    assert_eq!((runtime.fan.state.ema_gpu, runtime.fan.state.gpu_demand), (None, None));
    runtime.fan_poll(31.0 + 11.0);
    let cpu_only = runtime.fan.state.cpu_demand.expect("CPU demand");
    assert_eq!(runtime.fan.state.last_written_pct, Some(cpu_only));
    assert!(cpu_only < hot, "{cpu_only} < {hot}");

    // Awake again: the next reading counts at once, with no stale history.
    runtime.platform.gpu_asleep = false;
    runtime.platform.temps = (Some(45.0), Some(70.0));
    runtime.fan_poll(200.0);
    assert_eq!(runtime.fan.state.ema_gpu, Some(70.0));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_white_backlight_is_only_switched_on_and_off() {
    let dir = offline_scratch("white");
    let mut runtime = runtime(&dir);
    runtime.platform.white = true;
    runtime.platform.zones = 1;
    runtime.set_lighting(LightingSettings { effect: "breathing".into(), brightness: 60, ..LightingSettings::default() });
    assert_eq!(runtime.lighting_interval(), STATIC_INTERVAL_MS / 1000.0);
    for tick in 1..50 {
        runtime.lighting_tick(f64::from(tick) * 0.2);
    }
    let log = std::mem::take(&mut runtime.platform.log);
    assert_eq!(log.iter().filter(|line| line.starts_with("color")).count(), 1, "{log:?}");
    assert!(log.contains(&"user-brightness 255".to_owned()), "{log:?}");
    runtime.step_brightness(-1);
    assert!(!runtime.snapshot().lighting.enabled);
    runtime.step_effect(1);
    assert!(runtime.snapshot().lighting.enabled);
    let _ = std::fs::remove_dir_all(dir);
}
