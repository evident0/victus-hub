use serde_json::{json, Value};
use victus_core::{UndervoltKind, CpuPowerSample, HubError, HubResult, KeySpot, SensorSnapshot};

/// Hardware side effects. The daemon passes this in; tests use [`FakePlatform`].
pub trait Platform: Send {
    fn pwm_enable(&mut self, mode: i32) -> HubResult<String>;
    fn pwm_max(&mut self) -> HubResult<String>;
    fn pwm(&mut self, value: i32) -> HubResult<String>;
    /// Set the CPU's and the GPU's fan apart.
    fn pwms(&mut self, cpu: i32, gpu: i32) -> HubResult<String> { self.pwm(cpu.max(gpu)) }
    fn separate_fans(&self) -> bool { false }
    fn keyboard_color(&mut self, zone: Option<i32>, red: u8, green: u8, blue: u8) -> HubResult<String>;
    fn keyboard_brightness(&mut self, level: i32) -> HubResult<String>;
    fn keyboard_user_brightness(&mut self, level: i32) -> HubResult<String>;
    /// End of one frame of `keyboard_color` calls.
    fn keyboard_frame_done(&mut self) {}
    /// Wait a moment for writes that happen in the background.
    fn keyboard_flush(&mut self) {}
    /// Where the keys are on a per-key keyboard, in zone order.
    fn keyboard_keys(&self) -> &[KeySpot] { &[] }
    fn zone_count(&self) -> i32;
    /// The backlight has no colours, only on and off.
    fn keyboard_white(&self) -> bool { false }
    /// Whether the firmware has the backlight on. The laptop's own backlight
    /// key changes this without telling anyone. `None` where it cannot be read.
    fn keyboard_backlight(&self) -> Option<bool> { None }
    /// The level Linux has for each keyboard LED, without asking the firmware.
    /// Desktops write it through UPower; the backlight key does not change it.
    fn keyboard_levels(&self) -> Vec<i32> { Vec::new() }
    /// Tell the desktop which level the keyboard has now. It cannot see that by
    /// itself, and brings back the level it knows after idling or sleep.
    fn keyboard_tell_desktop(&mut self, _level: i32) {}
    /// Whether a display is lit. `None` when that is unknown.
    fn display_lit(&self) -> Option<bool> { None }
    fn manual_fan(&self) -> bool;
    fn pwm_percent(&self) -> Option<f64>;
    fn temps(&mut self, disable_nvidia: bool) -> HubResult<(Option<f64>, Option<f64>)>;
    fn ryzenadj(&mut self, stapm: i32, fast: i32, slow: i32, tctl: i32) -> HubResult<String>;
    fn intel_power(&mut self, pl1: i32, pl2: i32) -> HubResult<String>;
    /// Lower the CPU's voltage. On AMD, `core_mv` is the curve offset instead.
    fn undervolt(&mut self, core_mv: i32, cache_mv: i32) -> HubResult<String>;
    fn undervolt_kind(&self) -> Option<UndervoltKind> { None }
    fn cpu_frequency(&mut self, minimum: i32, maximum: i32) -> HubResult<String>;
    fn intel_cpu(&self) -> bool;
    fn profile_index(&self) -> Option<i32>;
    fn note_profile(&mut self, _index: i32) {}
    fn apply_profile(&mut self, index: i32) -> HubResult<String>;
    fn ac_online(&self) -> Option<bool>;
    fn sensors(&mut self, keys: &[String], disable_nvidia: bool) -> SensorSnapshot;
    fn cpu_power(&mut self) -> CpuPowerSample;
    fn gpu_mux(&mut self, mode: i32) -> HubResult<String>;
    /// Set the GPU power level, an index into `GPU_POWER_LEVELS`.
    fn gpu_power(&mut self, _level: i32) -> HubResult<String> { Err(HubError::new("GPU power control is unavailable")) }
    /// Add watts to the budget the CPU and the GPU share.
    fn power_gain(&mut self, _watts: i32) -> HubResult<String> { Err(HubError::new("power gain is unavailable")) }
    /// The battery's charge in percent, and whether the firmware keeps it from charging.
    fn battery(&self) -> Option<(i32, bool)> { None }
    fn hold_battery(&mut self, _hold: bool) -> HubResult<String> { Err(HubError::new("battery limit is unavailable")) }
    fn capabilities(&self) -> Value;
    fn idle_elapsed(&self) -> f64;
    fn release_gpu(&mut self) {}
    fn gpu_policy(&self, _fan: bool, _disabled: bool, _suspended: bool) {}
    /// The dGPU is runtime-suspended, or its queries are switched off.
    fn gpu_asleep(&self, disable_nvidia: bool) -> bool { disable_nvidia }
}

#[derive(Debug, Clone)]
pub struct FakePlatform {
    pub log: Vec<String>,
    pub temps: (Option<f64>, Option<f64>),
    pub temp_reads: usize,
    pub sensor_reads: usize,
    pub manual: bool,
    pub zones: i32,
    pub profile: Option<i32>,
    pub ac: Option<bool>,
    pub intel: bool,
    pub undervolt_kind: Option<UndervoltKind>,
    pub idle: f64,
    pub pwm_pct: Option<f64>,
    pub sensors_snap: SensorSnapshot,
    pub power: CpuPowerSample,
    pub opened_msr: bool,
    pub gpu_asleep: bool,
    pub white: bool,
    pub battery: Option<(i32, bool)>,
    /// The firmware's on/off state, for keyboards that report one.
    pub backlight: Option<bool>,
    /// The LED level Linux reports, for keyboards with LEDs.
    pub led: Option<i32>,
    /// The level the desktop believes the keyboard has.
    pub desktop_level: i32,
    pub display: Option<bool>,
    pub keys: Vec<KeySpot>,
}

impl Default for FakePlatform {
    fn default() -> Self {
        Self {
            log: Vec::new(),
            temps: (Some(50.0), Some(50.0)),
            temp_reads: 0,
            sensor_reads: 0,
            manual: true,
            zones: 4,
            profile: Some(1),
            ac: Some(true),
            intel: false,
            undervolt_kind: Some(UndervoltKind::Intel),
            idle: -1.0,
            pwm_pct: Some(20.0),
            sensors_snap: SensorSnapshot::default(),
            power: CpuPowerSample::Sampling { source: "scratch".into() },
            opened_msr: false,
            gpu_asleep: false,
            white: false,
            battery: None,
            backlight: None,
            led: None,
            desktop_level: 255,
            display: None,
            keys: Vec::new(),
        }
    }
}

impl Platform for FakePlatform {
    fn pwm_enable(&mut self, mode: i32) -> HubResult<String> {
        self.log.push(format!("pwm-enable {mode}"));
        Ok(format!("pwm-enable {mode}"))
    }
    fn pwm_max(&mut self) -> HubResult<String> {
        self.log.push("pwm-max".into());
        Ok("pwm-max".into())
    }
    fn separate_fans(&self) -> bool { true }
    fn pwms(&mut self, cpu: i32, gpu: i32) -> HubResult<String> {
        self.log.push(format!("pwms {cpu} {gpu}"));
        Ok("pwms".into())
    }
    fn pwm(&mut self, value: i32) -> HubResult<String> {
        self.log.push(format!("pwm {value}"));
        Ok(format!("pwm {value}"))
    }
    fn keyboard_color(&mut self, zone: Option<i32>, red: u8, green: u8, blue: u8) -> HubResult<String> {
        self.log.push(format!("color {zone:?} {red} {green} {blue}"));
        if self.led.is_some() { self.led = Some(255); }
        Ok("color".into())
    }
    fn keyboard_brightness(&mut self, level: i32) -> HubResult<String> {
        self.log.push(format!("brightness {level}"));
        if self.backlight.is_some() { self.backlight = Some(level > 0); }
        if self.led.is_some() { self.led = Some(level); }
        Ok("brightness".into())
    }
    fn keyboard_user_brightness(&mut self, level: i32) -> HubResult<String> {
        self.log.push(format!("user-brightness {level}"));
        if self.backlight.is_some() && level > 0 { self.backlight = Some(true); }
        if self.led.is_some() { self.led = Some(level); }
        Ok("user-brightness".into())
    }
    fn keyboard_frame_done(&mut self) {
        self.log.push("frame".into());
    }
    fn keyboard_flush(&mut self) {
        self.log.push("flush".into());
    }
    fn keyboard_keys(&self) -> &[KeySpot] {
        &self.keys
    }
    fn zone_count(&self) -> i32 {
        self.zones
    }
    fn keyboard_white(&self) -> bool {
        self.white
    }
    fn keyboard_backlight(&self) -> Option<bool> {
        self.backlight
    }
    fn keyboard_levels(&self) -> Vec<i32> {
        self.led.into_iter().collect()
    }
    fn keyboard_tell_desktop(&mut self, level: i32) {
        self.desktop_level = level;
    }
    fn display_lit(&self) -> Option<bool> {
        self.display
    }
    fn manual_fan(&self) -> bool {
        self.manual
    }
    fn pwm_percent(&self) -> Option<f64> {
        self.pwm_pct
    }
    fn temps(&mut self, _disable_nvidia: bool) -> HubResult<(Option<f64>, Option<f64>)> {
        self.temp_reads += 1;
        Ok(self.temps)
    }
    fn ryzenadj(&mut self, stapm: i32, fast: i32, slow: i32, tctl: i32) -> HubResult<String> {
        self.log.push(format!("ryzenadj {stapm} {fast} {slow} {tctl}"));
        Ok("ryzenadj".into())
    }
    fn intel_power(&mut self, pl1: i32, pl2: i32) -> HubResult<String> {
        self.log.push(format!("intel-power {pl1} {pl2}"));
        Ok("intel-power".into())
    }
    fn undervolt_kind(&self) -> Option<UndervoltKind> { self.undervolt_kind }
    fn undervolt(&mut self, core_mv: i32, cache_mv: i32) -> HubResult<String> {
        self.opened_msr = true;
        self.log.push(format!("undervolt {core_mv} {cache_mv}"));
        Ok("undervolt".into())
    }
    fn cpu_frequency(&mut self, minimum: i32, maximum: i32) -> HubResult<String> {
        self.log.push(format!("cpufreq {minimum} {maximum}"));
        Ok("cpufreq".into())
    }
    fn intel_cpu(&self) -> bool {
        self.intel
    }
    fn profile_index(&self) -> Option<i32> {
        self.profile
    }
    fn apply_profile(&mut self, index: i32) -> HubResult<String> {
        self.profile = Some(index);
        self.log.push(format!("profile {index}"));
        Ok(format!("profile {index}"))
    }
    fn ac_online(&self) -> Option<bool> {
        self.ac
    }
    fn sensors(&mut self, _keys: &[String], _disable_nvidia: bool) -> SensorSnapshot {
        self.sensor_reads += 1;
        self.sensors_snap.clone()
    }
    fn cpu_power(&mut self) -> CpuPowerSample {
        self.power.clone()
    }
    fn gpu_mux(&mut self, mode: i32) -> HubResult<String> {
        self.log.push(format!("mux {mode}"));
        Ok(format!("mux {mode}"))
    }
    fn gpu_power(&mut self, level: i32) -> HubResult<String> {
        self.log.push(format!("gpu-power {level}"));
        Ok(format!("gpu-power {level}"))
    }
    fn power_gain(&mut self, watts: i32) -> HubResult<String> {
        self.log.push(format!("power-gain {watts}"));
        Ok(format!("power-gain {watts}"))
    }
    fn battery(&self) -> Option<(i32, bool)> { self.battery }
    fn hold_battery(&mut self, hold: bool) -> HubResult<String> {
        let Some(battery) = &mut self.battery else { return Err(HubError::new("battery limit is unavailable")) };
        battery.1 = hold;
        self.log.push(format!("hold-battery {hold}"));
        Ok("battery".into())
    }
    fn capabilities(&self) -> Value {
        json!({
            "fan_modes": ["auto", "max", "smart", "custom"],
            "keyboard_lighting": true,
            "gpu_mux": null,
        })
    }
    fn idle_elapsed(&self) -> f64 {
        self.idle
    }
    fn gpu_asleep(&self, disable_nvidia: bool) -> bool {
        disable_nvidia || self.gpu_asleep
    }
}
