use super::*;

#[test]
fn power_step_uses_bankers_rounding() {
    assert_eq!(clamp_power_limit(14_500), 15_000);
    assert_eq!(clamp_power_limit(25_400), 25_000);
    assert_eq!(clamp_power_limit(25_500), 26_000);
    assert_eq!(clamp_power_limit(200_000), 120_000);
}

#[test]
fn ryzenadj_rejects_values_outside_its_window() {
    assert!(validate_ryzenadj(25_000, 25_000, 25_000, 95).is_ok());
    assert!(validate_ryzenadj(500, 25_000, 25_000, 95).is_err());
    assert!(validate_ryzenadj(25_000, 25_000, 25_000, 96).is_err());
    assert_eq!(
        ryzenadj_args(1, 2, 3, 95),
        vec![
            "--stapm-limit=1",
            "--fast-limit=2",
            "--slow-limit=3",
            "--tctl-temp=95",
        ]
    );
}

#[test]
fn intel_limits_and_offsets_are_bounded() {
    assert!(validate_intel_power(15_000, 120_000).is_ok());
    assert!(validate_intel_power(20_000, 15_000).is_err());
    assert!(validate_undervolt(-250, 0).is_ok());
    assert!(validate_undervolt(1, 0).is_err());
    assert!(validate_frequency(400_000, 5_000_000).is_ok());
    assert!(validate_frequency(0, 1).is_err());
}

fn cpuinfo(vendor: &str, family: i32, model: i32, name: &str) -> String {
    format!("processor\t: 0\nvendor_id\t: {vendor}\ncpu family\t: {family}\nmodel\t\t: {model}\nmodel name\t: {name}\n")
}

#[test]
fn undervolting_is_offered_only_where_the_maker_left_it_open() {
    for (family, model, name, open) in [
        (25, 116, "AMD Ryzen 7 7840HS w/ Radeon 780M Graphics", false),
        (25, 116, "AMD Ryzen 9 7940HS w/ Radeon 780M Graphics", true),
        (25, 117, "AMD Ryzen 9 8945HS w/ Radeon 780M Graphics", true),
        (25, 80, "AMD Ryzen 7 5800H with Radeon Graphics", false),
        (25, 80, "AMD Ryzen 9 5900HX with Radeon Graphics", true),
        (25, 97, "AMD Ryzen 7 7745HX with Radeon Graphics", true),
        (26, 36, "AMD Ryzen AI 9 365 w/ Radeon 880M", true),
        (26, 96, "AMD Ryzen AI 7 350 w/ Radeon 860M", false),
        // Zen 2, and a model ryzenadj does not know.
        (23, 96, "AMD Ryzen 9 4900H with Radeon Graphics", false),
        (25, 33, "AMD Ryzen 9 5950X 16-Core Processor", false),
    ] {
        assert_eq!(undervolt_kind(&cpuinfo("AuthenticAMD", family, model, name)), open.then_some(UndervoltKind::Amd), "{name}");
    }
    for (name, open) in [
        ("Intel(R) Core(TM) i7-9750H CPU @ 2.60GHz", true),
        ("Intel(R) Core(TM) i5-10300H CPU @ 2.50GHz", true),
        ("11th Gen Intel(R) Core(TM) i7-11800H @ 2.30GHz", true),
        ("12th Gen Intel(R) Core(TM) i7-12700H", false),
        ("13th Gen Intel(R) Core(TM) i5-13500HX", true),
        ("13th Gen Intel(R) Core(TM) i7-13700H", false),
        ("12th Gen Intel(R) Core(TM) i9-12900HK", true),
        ("Intel(R) Core(TM) i9-14900HX", true),
        ("Intel(R) Core(TM) Ultra 9 185H", false),
        ("Intel(R) Core(TM) Ultra 9 275HX", false),
    ] {
        assert_eq!(undervolt_kind(&cpuinfo("GenuineIntel", 6, 154, name)), open.then_some(UndervoltKind::Intel), "{name}");
    }
    assert_eq!(undervolt_kind(""), None);
}

#[test]
fn curve_offsets_are_encoded_and_bounded() {
    assert_eq!(curve_offset_arg(0), "--set-coall=0");
    assert_eq!(curve_offset_arg(-21), format!("--set-coall={}", 0xF_FFEB));
    assert!(validate_curve_offset(-30).is_ok() && validate_curve_offset(-31).is_err() && validate_curve_offset(1).is_err());
    assert!(undervolt_needs_trial(UndervoltKind::Amd, (0, 0), (-1, 0)));
    assert!(!undervolt_needs_trial(UndervoltKind::Amd, (-10, 0), (-5, 0)));
    assert!(!undervolt_needs_trial(UndervoltKind::Intel, (0, 0), (-50, -50)));
}
