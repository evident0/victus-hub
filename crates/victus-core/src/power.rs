pub const POWER_MIN_MW: i32 = 15_000;
pub const POWER_MAX_MW: i32 = 120_000;
pub const POWER_STEP_MW: i32 = 1_000;
pub const DEFAULT_POWER_LIMIT_MW: i32 = 25_000;
pub const DEFAULT_REAPPLY_SECONDS: i32 = 5;
pub const REAPPLY_MIN_S: i32 = 1;
pub const REAPPLY_MAX_S: i32 = 120;
pub const TCTL_TEMP_MIN_C: i32 = 75;
pub const TCTL_TEMP_MAX_C: i32 = 100;
pub const DEFAULT_TCTL_TEMP_C: i32 = 95;

/// ryzenadj's own acceptance window. The UI clamps more tightly before this.
pub const RYZENADJ_MIN_MW: i32 = 1_000;
pub const RYZENADJ_MAX_MW: i32 = 100_000;
pub const RYZENADJ_TCTL_MAX_C: i32 = 95;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerPolicy {
    pub enabled: bool,
    pub stapm_limit: i32,
    pub fast_limit: i32,
    pub slow_limit: i32,
    pub tctl_temp: i32,
    pub reapply_seconds: i32,
}

impl Default for PowerPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            stapm_limit: DEFAULT_POWER_LIMIT_MW,
            fast_limit: DEFAULT_POWER_LIMIT_MW,
            slow_limit: DEFAULT_POWER_LIMIT_MW,
            tctl_temp: DEFAULT_TCTL_TEMP_C,
            reapply_seconds: DEFAULT_REAPPLY_SECONDS,
        }
    }
}

/// Python 3 bankers rounding for halfway cases.
pub fn python_round(value: f64) -> i64 {
    let floor = value.floor();
    let diff = value - floor;
    if diff > 0.5 {
        (floor + 1.0) as i64
    } else if diff < 0.5 {
        floor as i64
    } else if (floor as i64).rem_euclid(2) == 0 {
        floor as i64
    } else {
        (floor + 1.0) as i64
    }
}

pub fn clamp_power_limit(value: i32) -> i32 {
    let rounded = python_round(f64::from(value) / f64::from(POWER_STEP_MW)) as i32 * POWER_STEP_MW;
    rounded.clamp(POWER_MIN_MW, POWER_MAX_MW)
}

pub fn clamp_tctl_temp(value: i32) -> i32 {
    value.clamp(TCTL_TEMP_MIN_C, TCTL_TEMP_MAX_C)
}

pub fn clamp_reapply_seconds(value: i32) -> i32 {
    value.clamp(REAPPLY_MIN_S, REAPPLY_MAX_S)
}

pub fn validate_ryzenadj(stapm: i32, fast: i32, slow: i32, tctl: i32) -> Result<(), super::HubError> {
    for (name, value) in [("stapm-limit", stapm), ("fast-limit", fast), ("slow-limit", slow)] {
        if !(RYZENADJ_MIN_MW..=RYZENADJ_MAX_MW).contains(&value) {
            return Err(super::HubError::new(format!(
                "{name} must be between {RYZENADJ_MIN_MW} and {RYZENADJ_MAX_MW} mW"
            )));
        }
    }
    if !(TCTL_TEMP_MIN_C..=RYZENADJ_TCTL_MAX_C).contains(&tctl) {
        return Err(super::HubError::new(format!(
            "tctl-temp must be between {TCTL_TEMP_MIN_C} and {RYZENADJ_TCTL_MAX_C} °C"
        )));
    }
    Ok(())
}

pub fn ryzenadj_args(stapm: i32, fast: i32, slow: i32, tctl: i32) -> Vec<String> {
    vec![
        format!("--stapm-limit={stapm}"),
        format!("--fast-limit={fast}"),
        format!("--slow-limit={slow}"),
        format!("--tctl-temp={tctl}"),
    ]
}

pub fn validate_intel_power(pl1_mw: i32, pl2_mw: i32) -> Result<(), super::HubError> {
    if !(POWER_MIN_MW..=pl2_mw).contains(&pl1_mw) || pl2_mw > POWER_MAX_MW {
        return Err(super::HubError::new(
            "Intel power limits must satisfy 15 W <= PL1 <= PL2 <= 120 W",
        ));
    }
    Ok(())
}

pub fn validate_undervolt(core_mv: i32, cache_mv: i32) -> Result<(), super::HubError> {
    if !((-250..=0).contains(&core_mv) && (-250..=0).contains(&cache_mv)) {
        return Err(super::HubError::new(
            "Intel undervolt offsets must be between -250 and 0 mV",
        ));
    }
    Ok(())
}

/// What the discrete GPU may draw, as the driver names it: with the profile, the
/// plain limit, with Dynamic Boost, or with a raised limit as well.
pub const GPU_POWER_LEVELS: [&str; 4] = ["auto", "base", "boost", "max"];

/// Most watts that can be added to the budget the CPU and the GPU share.
pub const POWER_GAIN_MAX_W: i32 = 15;

/// Whether a battery limit is one this program accepts: off, or 50 to 95 %.
pub fn valid_battery_limit(limit: i32) -> bool {
    limit == 0 || (50..=95).contains(&limit)
}

/// Whether charging should be off. It stops at the limit and starts again 5 %
/// below it. In between it stays as the firmware has it.
pub fn battery_should_hold(limit: i32, percent: i32, held: bool) -> bool {
    limit != 0 && (percent >= limit || (held && percent > limit - 5))
}

/// How the CPU's voltage can be lowered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndervoltKind {
    /// Core and cache offsets in millivolts.
    Intel,
    /// One Curve Optimizer offset for all cores.
    Amd,
}

pub const CURVE_OFFSET_MIN: i32 = -30;

/// What `/proc/cpuinfo` says about undervolting, or `None` where the maker has
/// locked it. The laptop's firmware can still refuse it.
pub fn undervolt_kind(cpuinfo: &str) -> Option<UndervoltKind> {
    let field = |name: &str| cpuinfo.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == name).then(|| value.trim())
    });
    let name = field("model name")?.to_ascii_uppercase();
    let words: Vec<&str> = name.split(|ch: char| !ch.is_ascii_alphanumeric()).collect();
    if field("vendor_id")? == "GenuineIntel" {
        if words.contains(&"ULTRA") { return None; }
        // From the 12th generation on, Intel leaves this open on HX, HK and K only.
        let model = words.iter().find(|word| word.len() >= 5 && word.starts_with(|ch: char| ch.is_ascii_digit()));
        let locked = model.is_some_and(|model| {
            let digits = model.find(|ch: char| !ch.is_ascii_digit()).unwrap_or(model.len());
            let suffix = &model[digits..];
            digits == 5 && matches!(&model[..2], "12" | "13" | "14") && !matches!(suffix, "HX" | "HK" | "K" | "KF" | "KS")
        });
        return (!locked).then_some(UndervoltKind::Intel);
    }
    // The Zen 3 and newer laptop processors ryzenadj has the command for.
    let known = matches!((field("cpu family")?, field("model")?),
        ("25", "64" | "68" | "80" | "97" | "116" | "117" | "120") | ("26", "32" | "36" | "68" | "96" | "112"));
    // AMD opens it on the top models only: a 7940HS has it, a 7840HS does not.
    let open = name.contains("RYZEN 9") || name.contains("RYZEN AI 9") || name.contains("RYZEN AI MAX")
        || words.iter().any(|word| word.ends_with("HX"));
    (known && open).then_some(UndervoltKind::Amd)
}

pub fn validate_curve_offset(offset: i32) -> Result<(), super::HubError> {
    if !(CURVE_OFFSET_MIN..=0).contains(&offset) {
        return Err(super::HubError::new("The curve offset must be between -30 and 0"));
    }
    Ok(())
}

/// ryzenadj hands the number to the processor as it is, which expects negative
/// offsets counted down from 0x100000.
pub fn curve_offset_arg(offset: i32) -> String {
    format!("--set-coall={}", if offset < 0 { 0x10_0000 + offset } else { 0 })
}

/// Offsets beyond this are first tried for a while, in millivolts.
pub const UNDERVOLT_TRIAL_BELOW_MV: i32 = -50;
pub const UNDERVOLT_TRIAL_SECONDS: u64 = 60;
/// Starts the daemon's reply when offsets are only being tried.
pub const UNDERVOLT_TRIAL: &str = "Trial: ";

/// Whether going from `kept` to `new` could make the CPU unstable: one offset
/// is large and lower than the user has kept before.
/// Curve offsets have no known safe size, so every lower one counts as large.
pub fn undervolt_needs_trial(kind: UndervoltKind, kept: (i32, i32), new: (i32, i32)) -> bool {
    let large = if kind == UndervoltKind::Intel { UNDERVOLT_TRIAL_BELOW_MV } else { 0 };
    [(kept.0, new.0), (kept.1, new.1)].iter().any(|(kept, new)| *new < large && new < kept)
}

pub fn undervolt_text(kind: UndervoltKind, core: i32, cache: i32) -> String {
    match kind {
        UndervoltKind::Intel => format!("core {core} mV, cache {cache} mV"),
        UndervoltKind::Amd => format!("curve offset {core}"),
    }
}

pub fn validate_frequency(minimum: i32, maximum: i32) -> Result<(), super::HubError> {
    if !(0 < minimum && minimum <= maximum) {
        return Err(super::HubError::new(
            "CPU minimum frequency must be positive and no greater than maximum",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-core/power.rs"]
mod tests;
