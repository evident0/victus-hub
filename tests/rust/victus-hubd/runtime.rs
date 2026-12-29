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

fn run_lighting(runtime: &mut Runtime<FakePlatform>, from: f64, seconds: f64) -> Vec<String> {
    let mut now = from;
    while now < from + seconds {
        runtime.lighting_tick(now);
        now += 0.05;
    }
    std::mem::take(&mut runtime.platform.log)
}

#[test]
fn the_backlight_key_wins_over_a_running_effect() {
    let dir = offline_scratch("backlight-key");
    let mut runtime = runtime(&dir);
    runtime.platform.backlight = Some(true);
    runtime.set_lighting(LightingSettings { effect: "wave".into(), ..LightingSettings::default() });
    assert!(!run_lighting(&mut runtime, 10.0, 5.0).is_empty());
    assert!(runtime.snapshot().lighting.enabled);

    // One odd reading is not a key press.
    runtime.platform.backlight = Some(false);
    let mut now = 15.0;
    while runtime.light_key_readings == 0 { runtime.lighting_tick(now); now += 0.05; }
    runtime.platform.backlight = Some(true);
    run_lighting(&mut runtime, now, 5.0);
    assert!(runtime.snapshot().lighting.enabled);

    // Key off: the effect stops and nothing lights the keyboard again.
    runtime.platform.backlight = Some(false);
    run_lighting(&mut runtime, 30.0, 4.0);
    assert!(!runtime.snapshot().lighting.enabled);
    assert!(!victus_core::load_state(&dir.join("state.json")).lighting.enabled);
    assert!(!runtime.published.last().expect("published").enabled);
    assert!(run_lighting(&mut runtime, 40.0, 10.0).is_empty());

    // Key on: the saved effect comes back.
    runtime.platform.backlight = Some(true);
    let log = run_lighting(&mut runtime, 60.0, 5.0);
    assert!(runtime.snapshot().lighting.enabled && log.iter().any(|line| line.starts_with("color")));
    assert_eq!(runtime.snapshot().lighting.effect, "wave");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_backlight_switched_off_by_key_stays_off_after_sleep() {
    let dir = offline_scratch("backlight-sleep");
    let mut runtime = runtime(&dir);
    runtime.platform.backlight = Some(true);
    run_lighting(&mut runtime, 10.0, 1.0);
    runtime.platform.backlight = Some(false);
    runtime.prepare_sleep();
    runtime.resume();
    run_lighting(&mut runtime, 20.0, 5.0);
    assert!(!runtime.snapshot().lighting.enabled);
    assert_eq!(runtime.platform.backlight, Some(false));

    // Our own switch-off for sleep is not mistaken for the key.
    runtime.set_lighting(LightingSettings::default());
    run_lighting(&mut runtime, 30.0, 5.0);
    runtime.prepare_sleep();
    runtime.prepare_sleep();
    runtime.resume();
    run_lighting(&mut runtime, 40.0, 5.0);
    assert!(runtime.snapshot().lighting.enabled);
    assert_eq!(runtime.platform.backlight, Some(true));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_desktop_may_switch_the_keyboard_off_for_a_while() {
    for white in [false, true] {
        let dir = offline_scratch("desktop-off");
        let mut runtime = runtime(&dir);
        (runtime.platform.backlight, runtime.platform.led, runtime.platform.white) = (Some(true), Some(255), white);
        if white { runtime.platform.zones = 1; }
        runtime.set_lighting(LightingSettings { effect: "wave".into(), ..LightingSettings::default() });
        run_lighting(&mut runtime, 10.0, 5.0);

        // UPower writes the LED. A white LED takes the firmware's switch along.
        runtime.platform.led = Some(0);
        if white { runtime.platform.backlight = Some(false); }
        assert_eq!(run_lighting(&mut runtime, 20.0, 60.0), ["brightness 0"]);
        assert!(runtime.snapshot().lighting.enabled, "the desktop's choice was saved");

        // Brought back by the desktop, whatever level it writes.
        runtime.platform.led = Some(100);
        assert!(run_lighting(&mut runtime, 90.0, 2.0).iter().any(|line| line.starts_with("color")));
        assert_eq!(runtime.platform.led, Some(255));

        // Brought back by the laptop's own key.
        runtime.platform.led = Some(0);
        run_lighting(&mut runtime, 100.0, 5.0);
        runtime.platform.backlight = Some(true);
        assert!(run_lighting(&mut runtime, 110.0, 5.0).iter().any(|line| line.starts_with("color")));

        // Going to sleep in the dark does not save "off" either.
        runtime.platform.led = Some(0);
        runtime.platform.backlight = Some(false);
        runtime.prepare_sleep();
        runtime.resume();
        run_lighting(&mut runtime, 120.0, 5.0);
        assert!(runtime.snapshot().lighting.enabled);
        assert_eq!(runtime.platform.led, Some(255));
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn a_backlight_that_is_off_in_the_settings_is_not_the_desktops_doing() {
    let dir = offline_scratch("desktop-off-settings");
    let mut runtime = runtime(&dir);
    runtime.platform.led = Some(255);
    runtime.set_lighting(LightingSettings { idle_timeout: 5, ..LightingSettings::default() });
    runtime.platform.idle = 0.0;
    run_lighting(&mut runtime, 10.0, 2.0);
    runtime.platform.idle = 10.0;
    run_lighting(&mut runtime, 20.0, 2.0);
    assert!(runtime.light_dimmed && !runtime.light_desktop_off);
    runtime.set_lighting(LightingSettings { enabled: false, ..LightingSettings::default() });
    run_lighting(&mut runtime, 30.0, 2.0);
    assert!(!runtime.light_desktop_off);
    let _ = std::fs::remove_dir_all(dir);
}

/// What KDE and GNOME do: off while nobody is there, then back to the level
/// they knew before.
fn desktop_idles(runtime: &mut Runtime<FakePlatform>, from: f64, sleep: bool) {
    let known = runtime.platform.desktop_level;
    let set = |runtime: &mut Runtime<FakePlatform>, level: i32| {
        (runtime.platform.desktop_level, runtime.platform.led) = (level, Some(level));
        if level > 0 { runtime.platform.backlight = Some(true); }
    };
    if known > 0 { set(runtime, 0); }
    run_lighting(runtime, from, 10.0);
    if sleep { runtime.prepare_sleep(); runtime.resume(); }
    if known > 0 { set(runtime, known); }
    run_lighting(runtime, from + 20.0, 10.0);
}

#[test]
fn the_desktop_does_not_light_a_keyboard_that_is_off() {
    let dir = offline_scratch("desktop-restore");
    let mut runtime = runtime(&dir);
    (runtime.platform.backlight, runtime.platform.led) = (Some(true), Some(255));
    runtime.set_lighting(LightingSettings { enabled: false, ..LightingSettings::default() });
    run_lighting(&mut runtime, 10.0, 5.0);
    for (from, sleep) in [(20.0, false), (60.0, true), (100.0, true)] {
        desktop_idles(&mut runtime, from, sleep);
        assert_eq!((runtime.platform.backlight, runtime.platform.led), (Some(false), Some(0)));
        assert!(!runtime.snapshot().lighting.enabled);
    }

    // One that is on comes back at its own level.
    runtime.set_lighting(LightingSettings { brightness: 128, ..LightingSettings::default() });
    run_lighting(&mut runtime, 140.0, 5.0);
    assert_eq!(runtime.platform.desktop_level, 128);
    for (from, sleep) in [(150.0, false), (190.0, true)] {
        desktop_idles(&mut runtime, from, sleep);
        assert_eq!((runtime.platform.backlight, runtime.platform.desktop_level), (Some(true), 128));
        assert!(runtime.snapshot().lighting.enabled);
    }

    // The desktop's own slider still switches it on.
    runtime.set_lighting(LightingSettings { enabled: false, ..LightingSettings::default() });
    run_lighting(&mut runtime, 230.0, 5.0);
    (runtime.platform.desktop_level, runtime.platform.led, runtime.platform.backlight) = (255, Some(255), Some(true));
    run_lighting(&mut runtime, 240.0, 5.0);
    assert!(runtime.snapshot().lighting.enabled);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn idle_dimming_is_not_mistaken_for_the_backlight_key() {
    let dir = offline_scratch("backlight-idle");
    let mut runtime = runtime(&dir);
    runtime.platform.backlight = Some(true);
    runtime.set_lighting(LightingSettings { idle_timeout: 5, ..LightingSettings::default() });
    runtime.platform.idle = 0.0;
    run_lighting(&mut runtime, 10.0, 3.0);
    runtime.platform.idle = 60.0;
    run_lighting(&mut runtime, 13.0, 10.0);
    assert_eq!(runtime.platform.backlight, Some(false));
    assert!(runtime.snapshot().lighting.enabled);
    runtime.platform.idle = 0.0;
    run_lighting(&mut runtime, 23.0, 10.0);
    assert_eq!(runtime.platform.backlight, Some(true));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn effects_hold_still_while_every_display_is_off() {
    let dir = offline_scratch("display-off");
    let mut runtime = runtime(&dir);
    runtime.set_lighting(LightingSettings { effect: "cycle".into(), ..LightingSettings::default() });
    runtime.platform.idle = 100.0;

    // A driver that has only ever said "off" is not believed.
    runtime.platform.display = Some(false);
    run_lighting(&mut runtime, 10.0, 2.0);
    assert!(!run_lighting(&mut runtime, 12.0, 2.0).is_empty());

    runtime.platform.display = Some(true);
    run_lighting(&mut runtime, 14.0, 2.0);
    runtime.platform.display = Some(false);
    run_lighting(&mut runtime, 16.0, 1.2);
    let step = runtime.light_anim_step;
    assert!(run_lighting(&mut runtime, 18.0, 20.0).is_empty());
    assert_eq!(runtime.lighting_interval(), STATIC_INTERVAL_MS / 1000.0);
    assert!(runtime.snapshot().lighting.enabled);

    // Typing means somebody is there, whatever the driver says.
    runtime.platform.idle = 0.5;
    assert!(!run_lighting(&mut runtime, 40.0, 2.0).is_empty());
    runtime.platform.idle = 100.0;
    run_lighting(&mut runtime, 42.0, 2.0);
    assert!(run_lighting(&mut runtime, 44.0, 5.0).is_empty());

    // Lit again: the effect goes on from where it stopped, without a jump.
    runtime.platform.display = Some(true);
    assert!(!run_lighting(&mut runtime, 50.0, 2.0).is_empty());
    assert!(runtime.light_anim_step - step < step_increment(50, 8.0));

    // A static colour set while the display is off is still written.
    runtime.platform.display = Some(false);
    run_lighting(&mut runtime, 52.0, 3.0);
    runtime.set_lighting(LightingSettings { color: "#010203".into(), ..LightingSettings::default() });
    let log = run_lighting(&mut runtime, 55.0, 1.0);
    assert!(log.contains(&"color Some(0) 1 2 3".to_owned()), "{log:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_per_key_keyboard_gets_whole_frames_and_is_dark_before_sleep() {
    let dir = offline_scratch("per-key");
    let mut runtime = runtime(&dir);
    run_lighting(&mut runtime, 10.0, 1.0);
    // It turns up after the daemon started.
    runtime.platform.keys = victus_hw::sample_keys();
    let count = runtime.platform.keys.len();
    runtime.platform.zones = count as i32;
    let mut colors = vec!["#000000".to_owned(); count];
    colors[count - 1] = "#010203".into();
    runtime.set_lighting(LightingSettings { zone_colors: colors, ..LightingSettings::default() });
    let log = run_lighting(&mut runtime, 20.0, 2.0);
    assert_eq!(log.iter().filter(|line| line.starts_with("color")).count(), count);
    assert_eq!(log.last().map(String::as_str), Some("frame"));
    assert_eq!(log.iter().filter(|line| *line == "frame").count(), 1);
    assert!(log.contains(&format!("color Some({}) 1 2 3", count - 1)));
    runtime.prepare_sleep();
    let log = std::mem::take(&mut runtime.platform.log);
    assert_eq!(log[log.len() - 2..], ["brightness 0", "flush"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_undervolt_comes_back_after_sleep_but_not_after_a_restart() {
    let dir = offline_scratch("undervolt-resume");
    let mut runtime = runtime(&dir);
    let undervolts = |runtime: &Runtime<FakePlatform>| runtime.platform.log.iter().filter(|line| line.starts_with("undervolt")).count();
    runtime.prepare_sleep();
    runtime.resume();
    assert_eq!(undervolts(&runtime), 0);
    let peer = crate::auth::Peer { uid: 0, pid: 1, authorized: true };
    assert!(crate::dispatch::dispatch(&mut runtime, &peer, "intel-undervolt\t-40\t-30").starts_with("OK"));
    runtime.prepare_sleep();
    runtime.resume();
    assert_eq!(undervolts(&runtime), 2);
    assert!(runtime.platform.log.contains(&"undervolt -40 -30".to_owned()));
    assert!(!victus_core::state_to_value(&runtime.snapshot()).to_string().contains("undervolt"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_large_undervolt_is_taken_back_unless_it_is_kept() {
    let dir = offline_scratch("undervolt-trial");
    let mut runtime = runtime(&dir);
    let mut worker = FakePlatform::default();
    let start = Instant::now();
    let late = start + Duration::from_secs(61);
    // Small steps need no trial, and neither does going back up.
    assert_eq!(runtime.note_undervolt(-50, -50, "applied", start), "applied");
    assert_eq!(runtime.undervolt_overdue(late), None);

    assert!(runtime.note_undervolt(-90, -50, "applied", start).starts_with(UNDERVOLT_TRIAL));
    assert_eq!(runtime.undervolt_overdue(start + Duration::from_secs(59)), None);
    assert_eq!(runtime.undervolt_overdue(late), Some((-50, -50)));
    runtime.revert_undervolt(&mut worker, late).unwrap();
    assert_eq!(worker.log, ["undervolt -50 -50"]);
    assert_eq!(runtime.undervolt_overdue(late), None);
    assert!(runtime.keep_undervolt().is_err(), "kept after it was taken back");

    // A second try does not make the first one count as kept.
    runtime.note_undervolt(-90, -50, "applied", start);
    assert!(runtime.note_undervolt(-100, -50, "applied", start).starts_with(UNDERVOLT_TRIAL));
    runtime.keep_undervolt().unwrap();
    assert_eq!(runtime.undervolt_overdue(late), None);
    assert_eq!(runtime.note_undervolt(-95, 0, "applied", start), "applied");

    // Neither sleep nor stopping the daemon lets a trial through.
    runtime.note_undervolt(-120, 0, "applied", start);
    runtime.prepare_sleep();
    runtime.resume();
    runtime.note_undervolt(-120, 0, "applied", start);
    runtime.finish_undervolt();
    runtime.finish_undervolt();
    let written: Vec<_> = runtime.platform.log.iter().filter(|line| line.starts_with("undervolt")).collect();
    assert_eq!(written, ["undervolt -95 0", "undervolt -95 0"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_chosen_gpu_power_is_sent_again_when_the_firmware_may_have_dropped_it() {
    let dir = offline_scratch("gpu-power");
    let mut runtime = runtime(&dir);
    let sent = |runtime: &mut Runtime<FakePlatform>| std::mem::take(&mut runtime.platform.log).iter().filter(|line| line.starts_with("gpu-power") || line.starts_with("power-gain")).count();
    let peer = crate::auth::Peer { uid: 0, pid: 1, authorized: true };
    // Left on Auto, the driver follows the profile without any help.
    runtime.refresh_host(true);
    runtime.prepare_sleep();
    runtime.resume();
    assert_eq!(sent(&mut runtime), 0);
    assert!(crate::dispatch::dispatch(&mut runtime, &peer, "gpu-power\t4").starts_with("ERR"));
    assert!(crate::dispatch::dispatch(&mut runtime, &peer, "gpu-power\t3").starts_with("OK"));
    assert_eq!(victus_core::load_state(&dir.join("state.json")).gpu_power, 3);
    assert_eq!(sent(&mut runtime), 1);
    runtime.prepare_sleep();
    runtime.resume();
    assert_eq!(sent(&mut runtime), 1);
    runtime.platform.ac = Some(false);
    runtime.refresh_host(false);
    runtime.refresh_host(false);
    assert_eq!(sent(&mut runtime), 1);
    // The same goes for a power gain.
    assert!(crate::dispatch::dispatch(&mut runtime, &peer, "power-gain\t16").starts_with("ERR"));
    assert!(crate::dispatch::dispatch(&mut runtime, &peer, "power-gain\t10").starts_with("OK"));
    assert_eq!(victus_core::load_state(&dir.join("state.json")).power_gain, 10);
    assert_eq!(sent(&mut runtime), 1);
    runtime.platform.ac = Some(true);
    runtime.refresh_host(false);
    assert_eq!(sent(&mut runtime), 2);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_battery_stops_at_its_limit_and_is_released_with_the_daemon() {
    let dir = offline_scratch("battery");
    let mut runtime = runtime(&dir);
    let peer = crate::auth::Peer { uid: 0, pid: 1, authorized: true };
    let ask = |runtime: &mut Runtime<FakePlatform>, limit: i32| crate::dispatch::dispatch(runtime, &peer, &format!("battery-limit\t{limit}"));
    // Nothing is stored where the firmware cannot do it.
    assert!(ask(&mut runtime, 80).starts_with("ERR"));
    assert_eq!(runtime.snapshot().battery_limit, 0);
    runtime.platform.battery = Some((60, false));
    assert!(ask(&mut runtime, 30).starts_with("ERR") && ask(&mut runtime, 100).starts_with("ERR"));
    assert!(ask(&mut runtime, 80).starts_with("OK"));
    let mut now = 0.0;
    let mut at = |runtime: &mut Runtime<FakePlatform>, percent: i32| {
        now += 30.0;
        runtime.platform.battery.as_mut().unwrap().0 = percent;
        runtime.battery_poll(now);
        runtime.platform.battery.unwrap().1
    };
    for (percent, held) in [(79, false), (80, true), (81, true), (76, true), (75, false), (79, false), (80, true)] {
        assert_eq!(at(&mut runtime, percent), held, "{percent}");
    }
    assert_eq!(runtime.platform.log.iter().filter(|line| line.starts_with("hold-battery")).count(), 3, "written only on change");
    // The firmware forgot it.
    runtime.platform.battery = Some((82, false));
    assert!(at(&mut runtime, 82));
    runtime.release_battery();
    assert_eq!(runtime.platform.battery, Some((82, false)));
    assert_eq!(victus_core::load_state(&dir.join("state.json")).battery_limit, 80);
    assert!(at(&mut runtime, 82));
    assert!(ask(&mut runtime, 0).starts_with("OK"));
    assert!(!at(&mut runtime, 100));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn full_speed_ends_after_a_time_or_once_cool() {
    let dir = offline_scratch("max-return");
    let mut runtime = runtime(&dir);
    let max = |choice: &str| FanConfig { manual_preset: Some("max".into()), max_return: choice.into(), ..FanConfig::default() };
    let mode = |runtime: &Runtime<FakePlatform>| FanMode::from_config(&runtime.snapshot().fan);
    runtime.set_fan_config(max("never"));
    runtime.fan_poll(0.0);
    runtime.fan_poll(1e6);
    assert_eq!(mode(&runtime), FanMode::Max);
    assert!(!runtime.fan_needs_gpu_temp());

    runtime.set_fan_config(FanConfig::default());
    runtime.fan_poll(1e6);
    runtime.set_fan_config(max("15"));
    runtime.fan_poll(1e6 + 1.0);
    runtime.fan_poll(1e6 + 900.0);
    assert_eq!(mode(&runtime), FanMode::Max);
    runtime.fan_poll(1e6 + 901.0);
    assert_eq!(mode(&runtime), FanMode::Auto);
    assert_eq!(runtime.snapshot().fan.max_return, "15", "the choice stays for next time");

    runtime.set_fan_config(max("cool"));
    assert!(runtime.fan_needs_gpu_temp());
    for (now, cpu, gpu, expected) in [
        (0.0, Some(55.0), Some(70.0), FanMode::Max),
        (200.0, Some(55.0), Some(50.0), FanMode::Max),
        // One hot reading starts the two minutes again, and so does a failed one.
        (250.0, Some(61.0), Some(50.0), FanMode::Max),
        (260.0, Some(50.0), None, FanMode::Max),
        (330.0, None, None, FanMode::Max),
        (340.0, Some(50.0), None, FanMode::Max),
        (459.0, Some(50.0), None, FanMode::Max),
        (460.0, Some(50.0), None, FanMode::Auto),
    ] {
        runtime.platform.temps = (cpu, gpu);
        runtime.fan_poll(now);
        assert_eq!(mode(&runtime), expected, "{now}");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn separate_curves_drive_their_own_fans() {
    let dir = offline_scratch("separate-fans");
    let mut runtime = runtime(&dir);
    runtime.platform.manual = true;
    let config = FanConfig { custom_enabled: true, separate_fans: true, min_fan_change_pct: 2.0, ..FanConfig::default() };
    let gpu_idle = config.profiles[1].gpu_points[0].speed;
    let mut now = 0.0;
    let mut poll = |runtime: &mut Runtime<FakePlatform>, cpu: Option<f64>, gpu: Option<f64>| {
        runtime.platform.temps = (cpu, gpu);
        runtime.platform.log.clear();
        // Long enough for the smoothing to settle.
        for _ in 0..200 { now += 1.0; runtime.fan_poll(now); }
        runtime.platform.log.iter().rfind(|line| line.starts_with("pwm")).cloned().unwrap_or_default()
    };
    let speeds = |line: &str| line.strip_prefix("pwms ").map(|rest| rest.split(' ').map(|value| value.parse::<i32>().unwrap()).collect::<Vec<_>>()).unwrap_or_else(|| panic!("{line:?}"));
    runtime.set_fan_config(config.clone());
    let hot_cpu = speeds(&poll(&mut runtime, Some(80.0), Some(40.0)));
    assert!(hot_cpu[0] > 150 && hot_cpu[1] < 60, "{hot_cpu:?}");
    // Too much heat anywhere raises both.
    let overheated = speeds(&poll(&mut runtime, Some(95.0), Some(40.0)));
    assert_eq!(overheated[1], 127);
    // A sleeping GPU's fan does not follow the CPU.
    runtime.platform.gpu_asleep = true;
    let asleep = speeds(&poll(&mut runtime, Some(75.0), None));
    assert!(asleep[0] > 140);
    assert_eq!(asleep[1], gpu_idle);
    // Both together again.
    runtime.set_fan_config(FanConfig { separate_fans: false, ..config });
    assert!(poll(&mut runtime, Some(75.0), None).starts_with("pwm "));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn each_power_mode_can_remember_its_fan_mode() {
    let dir = offline_scratch("fan-modes");
    let mut runtime = runtime(&dir);
    let choose = |runtime: &mut Runtime<FakePlatform>, mode: FanMode| {
        runtime.set_fan_config(runtime.snapshot().fan.with_mode(mode));
    };
    let mode = |runtime: &Runtime<FakePlatform>| FanMode::from_config(&runtime.snapshot().fan);
    // Off, the fan mode stays the same everywhere.
    runtime.complete_profile(1);
    choose(&mut runtime, FanMode::Smart);
    runtime.complete_profile(2);
    assert_eq!(mode(&runtime), FanMode::Smart);

    runtime.set_fan_config(FanConfig { mode_per_profile: true, ..runtime.snapshot().fan });
    choose(&mut runtime, FanMode::Max);
    runtime.complete_profile(0);
    assert_eq!(mode(&runtime), FanMode::Smart);
    choose(&mut runtime, FanMode::Auto);
    runtime.complete_profile(2);
    assert_eq!(mode(&runtime), FanMode::Max);
    // An outdated panel cannot change what the other modes remember.
    runtime.set_fan_config(FanConfig { profile_modes: [FanMode::Custom; 3], ..runtime.snapshot().fan });
    runtime.complete_profile(0);
    assert_eq!(mode(&runtime), FanMode::Auto);
    let saved = victus_core::load_state(&dir.join("state.json")).fan;
    assert_eq!(saved.profile_modes, [FanMode::Auto, FanMode::Smart, FanMode::Max]);

    // Max that ended by itself comes back with its power mode.
    runtime.complete_profile(2);
    runtime.set_fan_config(FanConfig { max_return: "15".into(), ..runtime.snapshot().fan });
    runtime.fan_poll(0.0);
    runtime.fan_poll(900.0);
    assert_eq!(mode(&runtime), FanMode::Auto);
    runtime.complete_profile(1);
    runtime.complete_profile(2);
    assert_eq!(mode(&runtime), FanMode::Max);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_curve_offset_is_tried_first_and_only_on_the_right_processor() {
    let dir = offline_scratch("curve-offset");
    let mut runtime = runtime(&dir);
    let peer = crate::auth::Peer { uid: 0, pid: 1, authorized: true };
    let ask = |runtime: &mut Runtime<FakePlatform>, request: &str| crate::dispatch::dispatch(runtime, &peer, request);
    assert!(ask(&mut runtime, "amd-undervolt\t-10").starts_with("ERR"), "an Intel processor");
    runtime.platform.undervolt_kind = None;
    assert!(ask(&mut runtime, "amd-undervolt\t-10").starts_with("ERR"));
    assert!(ask(&mut runtime, "intel-undervolt\t-10\t0").starts_with("ERR"));
    runtime.platform.undervolt_kind = Some(UndervoltKind::Amd);
    assert!(ask(&mut runtime, "intel-undervolt\t-10\t0").starts_with("ERR"));
    assert!(ask(&mut runtime, "amd-undervolt\t-31").starts_with("ERR"));
    assert!(runtime.platform.log.iter().all(|line| !line.starts_with("undervolt")));
    assert!(ask(&mut runtime, "amd-undervolt\t-10").starts_with(&format!("OK\t{UNDERVOLT_TRIAL}")));
    assert!(ask(&mut runtime, "intel-undervolt-revert").starts_with("OK"));
    let written: Vec<_> = runtime.platform.log.iter().filter(|line| line.starts_with("undervolt")).collect();
    assert_eq!(written, ["undervolt -10 0", "undervolt 0 0"]);
    let _ = std::fs::remove_dir_all(dir);
}
