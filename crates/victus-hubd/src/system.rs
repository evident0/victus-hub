//! Live sysfs platform. Construct it with [`SysPlatform::installed`] only from
//! the daemon binary. Tests use [`crate::platform::FakePlatform`] or the pure
//! helpers below with a scratch directory.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use victus_core::{
    keys_to_value, profile_index_for_name, tuned_profile_for, CpuPowerSample, HubError, HubResult, KeySpot, RgbColor,
    SensorSnapshot, PROFILE_KEYS, PROFILE_LABELS, PROFILE_WARNING,
};
use victus_hw::{
    amd_or_nouveau_temp_c, apply_limits, apply_ryzenadj, apply_undervolt, cpu_temp_c, detect_capabilities,
    dgpu_suspended, find_executable, find_hwmon, gpu_can_sleep, intel_power_limits, keyboard_led_names,
    keyboard_zone_count, manual_fan_supported, note_smi_failures, nvidia_hwmon_temp_c, nvml_may_close, parse_smi_csv,
    read_pwm_percent, read_smi_line, read_text, smi_due, write_gpu_mux, write_led_color, write_pwm, write_pwm_enable,
    write_sysfs, GpuClients, NvidiaFields, NvidiaWanted, Nvml, PathBufRef, PerKeyKeyboard, RaplSampler, SensorSampler,
    SmiBackoff,
};

use crate::platform::Platform;

pub struct SysPlatform {
    gpu_monitor: Option<Arc<crate::gpu::GpuMonitor>>,
    profile_cache: Option<Arc<AtomicI32>>,
    hwmon_class: PathBuf,
    leds: PathBuf,
    kbd_platform: PathBuf,
    mux: PathBuf,
    cpufreq: PathBuf,
    powercap: PathBuf,
    power_supply: PathBuf,
    platform_profiles: PathBuf,
    tuned_active: PathBuf,
    ryzenadj: PathBuf,
    msr: PathBuf,
    proc_stat: PathBuf,
    meminfo: PathBuf,
    cpu_root: PathBuf,
    dgpu_status: Option<PathBuf>,
    emulate_zones: Option<i32>,
    allow_nvml: bool,
    nvidia_present: bool,
    intel: bool,
    undervolt_kind: Option<victus_core::UndervoltKind>,
    per_key: Option<Arc<PerKeyKeyboard>>,
    /// The frame being put together for a per-key keyboard.
    key_colors: Vec<RgbColor>,
    user_brightness: i32,
    idle_elapsed: f64,
    sensors: SensorSampler,
    rapl: RaplSampler,
    nvml: Option<Nvml>,
    gpu_clients: GpuClients,
    smi_backoff: SmiBackoff,
    smi_path: PathBuf,
    started: Instant,
}

impl SysPlatform {
    /// Paths for a normal root daemon. Library tests must not call this.
    pub fn installed() -> Self {
        let pci = Path::new("/sys/bus/pci/devices");
        Self {
            gpu_monitor: None,
            profile_cache: None,
            hwmon_class: PathBuf::from("/sys/class/hwmon"),
            leds: PathBuf::from("/sys/class/leds"),
            kbd_platform: PathBuf::from("/sys/devices/platform/hp-kbd-rgb"),
            mux: PathBuf::from("/sys/devices/platform/hp-wmi"),
            cpufreq: PathBuf::from("/sys/devices/system/cpu/cpufreq"),
            powercap: PathBuf::from("/sys/class/powercap"),
            power_supply: PathBuf::from("/sys/class/power_supply"),
            platform_profiles: PathBuf::from("/sys/class/platform-profile"),
            tuned_active: PathBuf::from("/etc/tuned/active_profile"),
            ryzenadj: find_executable(None, &[PathBufRef(Path::new("/usr/local/bin/ryzenadj")), PathBufRef(Path::new("/usr/bin/ryzenadj"))])
                .unwrap_or_else(|| PathBuf::from("/usr/local/bin/ryzenadj")),
            msr: PathBuf::from("/dev/cpu/0/msr"),
            proc_stat: PathBuf::from("/proc/stat"),
            meminfo: PathBuf::from("/proc/meminfo"),
            cpu_root: PathBuf::from("/sys/devices/system/cpu"),
            dgpu_status: find_nvidia_runtime(pci),
            emulate_zones: None,
            allow_nvml: true,
            nvidia_present: Path::new("/sys/module/nvidia").exists(),
            intel: cpu_is_intel(Path::new("/proc/cpuinfo")),
            undervolt_kind: std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|text| victus_core::undervolt_kind(&text)),
            per_key: None,
            key_colors: Vec::new(),
            user_brightness: 255,
            idle_elapsed: -1.0,
            sensors: SensorSampler::default(),
            rapl: RaplSampler::default(),
            nvml: None,
            gpu_clients: GpuClients::new("/proc"),
            smi_backoff: SmiBackoff::default(),
            smi_path: PathBuf::from("/usr/bin/nvidia-smi"),
            started: Instant::now(),
        }
    }

    pub fn set_idle_elapsed(&mut self, seconds: f64) {
        self.idle_elapsed = seconds;
    }

    /// Light a per-key keyboard, if there is one, in place of the zone LEDs.
    pub fn with_keyboard(mut self, keyboard: Arc<PerKeyKeyboard>) -> Self {
        self.per_key = Some(keyboard);
        self
    }

    fn per_key(&self) -> Option<(&PerKeyKeyboard, &[KeySpot])> {
        let keyboard = self.per_key.as_deref()?;
        Some((keyboard, keyboard.keys()?))
    }

    pub fn with_caches(mut self, gpu: Arc<crate::gpu::GpuMonitor>, profile: Arc<AtomicI32>) -> Self {
        self.gpu_monitor = Some(gpu);
        self.profile_cache = Some(profile);
        self
    }

    fn hwmon(&self) -> Option<PathBuf> {
        find_hwmon(&self.hwmon_class, &["hp", "hp_wmi", "hp-wmi"])
    }

    fn led(&self, zone: Option<i32>) -> HubResult<Vec<PathBuf>> {
        let names = keyboard_led_names(self.zone_count());
        match zone {
            None => Ok(names.into_iter().map(|name| self.leds.join(name)).collect()),
            Some(zone) => {
                let name = names.get(zone as usize).copied().ok_or_else(|| HubError::new(format!("zone {zone} out of range")))?;
                Ok(vec![self.leds.join(name)])
            }
        }
    }

    fn gpu_temp(&mut self, disable_nvidia: bool) -> Option<f64> {
        if !self.nvidia_present {
            return amd_or_nouveau_temp_c(&self.hwmon_class);
        }
        self.nvidia_fields(NvidiaWanted { temperature: true, ..NvidiaWanted::default() }, disable_nvidia).temp_c
    }

    /// Hardware order matches the Python query: hwmon, then NVML, then nvidia-smi.
    /// `Nvml::open` and `nvidia-smi` run only from this live platform.
    pub(crate) fn nvidia_fields(&mut self, wanted: NvidiaWanted, disable_nvidia: bool) -> NvidiaFields {
        if disable_nvidia || !self.nvidia_present {
            self.try_release_gpu();
            return NvidiaFields::default();
        }
        // Asleep: keep the session as it is. Ending it would wake the GPU.
        if dgpu_suspended(self.dgpu_status.as_deref()) { return NvidiaFields::default(); }
        if let Some(monitor) = &self.gpu_monitor { return monitor.snapshot(); }
        if gpu_can_sleep(self.dgpu_status.as_deref()) && !self.gpu_clients.in_use(Instant::now()) {
            self.try_release_gpu();
            return NvidiaFields { idle: true, ..NvidiaFields::default() };
        }
        let NvidiaWanted { temperature, power, utilization, clock, memory } = wanted;
        let mut fields = NvidiaFields::default();
        if temperature {
            if let Some(temp) = nvidia_hwmon_temp_c(&self.hwmon_class) {
                fields.temp_c = Some(temp);
                fields.temp_source = "hwmon:nvidia".into();
            }
        }
        if temperature && fields.temp_c.is_some() && !power && !utilization && !clock && !memory {
            return fields;
        }
        if self.allow_nvml {
            if self.nvml.is_none() {
                self.nvml = Nvml::open();
            }
            if let Some(nvml) = &self.nvml {
                if power {
                    fields.power_w = nvml.power_w();
                    if fields.power_w.is_some() {
                        fields.power_source = "nvml".into();
                    }
                }
                if utilization {
                    fields.util_pct = nvml.util_pct();
                    if fields.util_pct.is_some() {
                        fields.util_source = "nvml".into();
                    }
                }
                if clock { fields.clock_mhz = nvml.clock_mhz(); }
                if memory { (fields.memory_used_gb, fields.memory_total_gb) = nvml.memory_gb().unzip(); }
                if temperature && fields.temp_c.is_none() {
                    fields.temp_c = nvml.temperature_c();
                    if fields.temp_c.is_some() {
                        fields.temp_source = "nvml".into();
                    }
                }
            }
        }
        let missing_temp = temperature && fields.temp_c.is_none();
        let missing_power = power && fields.power_w.is_none();
        let missing_util = utilization && fields.util_pct.is_none();
        if missing_temp || missing_power || missing_util {
            self.fill_from_smi(&mut fields, missing_temp, missing_util, missing_power);
        }
        fields
    }

    /// Ask for a profile the way the desktop does. `Ok` means that the service
    /// or tool accepted it, not that the firmware did.
    fn request_profile(&mut self, index: i32) -> HubResult<String> {
        // The service is the desktop's own slider. Behind it, tuned-ppd turns
        // the three names into the profiles this distribution chose.
        if let Ok(bus) = gio::bus_get_sync(gio::BusType::System, None::<&gio::Cancellable>) {
            match set_bus_profile(&bus, index) {
                Some(Ok(label)) => return Ok(label),
                Some(Err(error)) => log::warn!("power profile service refused, trying the command line: {error}"),
                None => {}
            }
        }
        let tuned = find_executable(None, &[PathBufRef(Path::new("/usr/sbin/tuned-adm")), PathBufRef(Path::new("/usr/bin/tuned-adm"))]);
        let ppctl = find_executable(None, &[PathBufRef(Path::new("/usr/bin/powerprofilesctl"))]);
        let names = if let Some(tuned) = &tuned {
            let output = victus_hw::run_command(tuned, &["list".into()])?;
            victus_core::parse_tuned_list(&output.stdout)
        } else {
            Vec::new()
        };
        let (program, args, label) = profile_command(index, tuned.as_deref(), &names, ppctl.as_deref())?;
        let output = victus_hw::run_command(&program, &args)?;
        if output.status != 0 {
            let message = if output.stderr.trim().is_empty() { output.stdout.trim() } else { output.stderr.trim() };
            return Err(HubError::new(if message.is_empty() { "profile command failed".into() } else { message.to_owned() }));
        }
        Ok(label)
    }

    /// End the NVML session unless that would wake a sleeping GPU. Returns
    /// false while a session is still held and should be released later.
    pub(crate) fn try_release_gpu(&mut self) -> bool {
        if self.nvml.is_some() && !nvml_may_close(self.dgpu_status.as_deref()) { return false; }
        self.nvml = None;
        true
    }

    /// At exit a session held over a sleeping GPU is left for the kernel to
    /// close with the process instead of being shut down.
    pub(crate) fn finish_gpu(&mut self) {
        if !self.try_release_gpu() { std::mem::forget(self.nvml.take()); }
    }

    fn fill_from_smi(&mut self, fields: &mut NvidiaFields, temperature: bool, utilization: bool, power: bool) {
        let now = elapsed_secs(self.started, Instant::now()).as_secs_f64();
        if self.smi_backoff.known_missing {
            return;
        }
        let columns = smi_due(&self.smi_backoff, now, temperature, utilization, power);
        if columns.is_empty() {
            return;
        }
        if !self.smi_path.is_file() {
            self.smi_backoff.known_missing = true;
            return;
        }
        let Some(line) = read_smi_line(&self.smi_path, &columns) else {
            note_smi_failures(&mut self.smi_backoff, now, &["temperature", "utilization", "power"]);
            return;
        };
        let parsed = parse_smi_csv(&line, &columns);
        let mut failed = Vec::new();
        for (field, value) in parsed {
            match (field, value) {
                ("temperature", Some(temp)) => {
                    fields.temp_c = Some(temp);
                    fields.temp_source = "nvidia-smi".into();
                }
                ("utilization", Some(util)) => {
                    fields.util_pct = Some(util);
                    fields.util_source = "nvidia-smi".into();
                }
                ("power", Some(watts)) => {
                    fields.power_w = Some(watts);
                    fields.power_source = "nvidia-smi".into();
                }
                (name, None) => failed.push(name),
                _ => {}
            }
        }
        note_smi_failures(&mut self.smi_backoff, now, &failed);
    }
}

impl Platform for SysPlatform {
    fn pwm_enable(&mut self, mode: i32) -> HubResult<String> {
        log::info!("[fan-control] pwm-enable {mode}");
        write_pwm_enable(self.hwmon().as_deref(), mode)
    }
    fn pwm_max(&mut self) -> HubResult<String> {
        self.pwm_enable(0)
    }
    fn pwm(&mut self, value: i32) -> HubResult<String> {
        log::info!("[fan-control] pwm {value}/255");
        write_pwm(self.hwmon().as_deref(), value)
    }
    fn pwms(&mut self, cpu: i32, gpu: i32) -> HubResult<String> {
        log::info!("[fan-control] pwm {cpu}/255, GPU fan {gpu}/255");
        victus_hw::write_pwms(self.hwmon().as_deref(), cpu, gpu)
    }
    fn separate_fans(&self) -> bool {
        victus_hw::has_separate_fans(self.hwmon().as_deref())
    }
    fn keyboard_color(&mut self, zone: Option<i32>, red: u8, green: u8, blue: u8) -> HubResult<String> {
        if let Some((_, keys)) = self.per_key() {
            let count = keys.len();
            self.key_colors.resize(count, RgbColor::new(0, 0, 0));
            let color = RgbColor::new(red, green, blue);
            match zone.map(usize::try_from) {
                None => self.key_colors.fill(color),
                Some(Ok(zone)) if zone < count => self.key_colors[zone] = color,
                Some(_) => return Err(HubError::new("key out of range")),
            }
            return Ok("per-key".into());
        }
        let leds = self.led(zone)?;
        let mut label = String::new();
        for led in leds {
            label = write_led_color(&led, red, green, blue, self.user_brightness)?;
        }
        Ok(label)
    }
    fn keyboard_brightness(&mut self, level: i32) -> HubResult<String> {
        let level = level.clamp(0, 255);
        if let Some((keyboard, _)) = self.per_key() {
            keyboard.set_brightness(level as u8);
            return Ok(format!("per-key brightness {level}"));
        }
        // Off in firmware keeps the colours for the backlight key to bring back.
        let switch = self.kbd_platform.join("backlight_on");
        if level == 0 && switch.exists() {
            if let Ok(label) = write_sysfs(&switch, "0") { return Ok(label); }
        }
        let leds = self.led(None)?;
        let mut label = String::new();
        for led in leds {
            label = write_sysfs(&led.join("brightness"), &level.to_string())?;
        }
        Ok(label)
    }
    fn keyboard_user_brightness(&mut self, level: i32) -> HubResult<String> {
        self.user_brightness = level.clamp(0, 255);
        self.keyboard_brightness(self.user_brightness)
    }
    fn keyboard_frame_done(&mut self) {
        if let Some((keyboard, _)) = self.per_key() { keyboard.set_colors(self.key_colors.clone()); }
    }
    fn keyboard_flush(&mut self) {
        if let Some((keyboard, _)) = self.per_key()
            && !keyboard.flush(Duration::from_secs(1)) {
            log::warn!("[keyboard-rgb] the keyboard did not switch in time");
        }
    }
    fn keyboard_keys(&self) -> &[KeySpot] {
        self.per_key().map_or(&[], |(_, keys)| keys)
    }
    fn zone_count(&self) -> i32 {
        if let Some((_, keys)) = self.per_key() { return keys.len() as i32; }
        keyboard_zone_count(&self.kbd_platform, self.emulate_zones)
    }
    fn keyboard_white(&self) -> bool {
        self.per_key().is_none() && victus_hw::keyboard_white_only(&self.leds)
    }
    fn keyboard_backlight(&self) -> Option<bool> {
        if self.per_key().is_some() { return None; }
        read_text(&self.kbd_platform.join("backlight_on")).map(|text| text == "1")
    }
    fn keyboard_levels(&self) -> Vec<i32> {
        if self.per_key().is_some() { return Vec::new(); }
        self.led(None).unwrap_or_default().iter()
            .filter_map(|led| victus_hw::read_int(&led.join("brightness"))).map(|level| level as i32).collect()
    }
    fn keyboard_tell_desktop(&mut self, level: i32) {
        if self.per_key().is_some() { return; }
        // UPower has one level for all keyboards, so leave it alone when it
        // would switch somebody else's too.
        let ours = keyboard_led_names(self.zone_count());
        let Ok(entries) = std::fs::read_dir(&self.leds) else { return };
        let names: Vec<_> = entries.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("kbd_backlight")).collect();
        if names.is_empty() || names.iter().any(|name| !ours.contains(&name.as_str())) { return; }
        if let Ok(bus) = gio::bus_get_sync(gio::BusType::System, None::<&gio::Cancellable>) {
            tell_upower_keyboard_level(&bus, level);
        }
    }
    fn display_lit(&self) -> Option<bool> {
        victus_hw::display_lit(Path::new("/sys/class/drm"))
    }
    fn manual_fan(&self) -> bool {
        manual_fan_supported(self.hwmon().as_deref())
    }
    fn pwm_percent(&self) -> Option<f64> {
        read_pwm_percent(self.hwmon().as_deref())
    }
    fn temps(&mut self, disable_nvidia: bool) -> HubResult<(Option<f64>, Option<f64>)> {
        Ok((cpu_temp_c(&self.hwmon_class), self.gpu_temp(disable_nvidia)))
    }
    fn ryzenadj(&mut self, stapm: i32, fast: i32, slow: i32, tctl: i32) -> HubResult<String> {
        log::info!("[power-limits] STAPM={stapm} fast={fast} slow={slow} tctl={tctl}");
        apply_ryzenadj(&self.ryzenadj, stapm, fast, slow, tctl)
    }
    fn intel_power(&mut self, pl1: i32, pl2: i32) -> HubResult<String> {
        log::info!("[power-limits] Intel PL1={pl1} PL2={pl2}");
        intel_power_limits(&self.powercap, pl1, pl2, self.intel)
    }
    fn undervolt_kind(&self) -> Option<victus_core::UndervoltKind> { self.undervolt_kind }
    fn undervolt(&mut self, core_mv: i32, cache_mv: i32) -> HubResult<String> {
        if self.undervolt_kind == Some(victus_core::UndervoltKind::Amd) { return victus_hw::apply_curve_offset(&self.ryzenadj, core_mv); }
        apply_undervolt(&self.msr, self.undervolt_kind.is_some(), core_mv, cache_mv)
    }
    fn cpu_frequency(&mut self, minimum: i32, maximum: i32) -> HubResult<String> {
        apply_limits(&self.cpufreq, minimum, maximum)
    }
    fn intel_cpu(&self) -> bool {
        self.intel
    }
    fn profile_index(&self) -> Option<i32> {
        if let Some(cache) = &self.profile_cache {
            let index = cache.load(Ordering::Relaxed);
            return (0..=2).contains(&index).then_some(index);
        }
        read_system_profile(&self.tuned_active)
    }
    fn note_profile(&mut self, index: i32) {
        if let Some(cache) = &self.profile_cache { cache.store(index, Ordering::Relaxed); }
    }
    fn apply_profile(&mut self, index: i32) -> HubResult<String> {
        let label = self.request_profile(index)?;
        // TuneD may still be working when it answers.
        for attempt in 0..10 {
            if attempt > 0 { std::thread::sleep(Duration::from_millis(100)); }
            if firmware_profile_mismatch(&self.platform_profiles, index).is_none() { return Ok(label); }
        }
        let Some(kept) = firmware_profile_mismatch(&self.platform_profiles, index) else { return Ok(label) };
        let wanted = PROFILE_LABELS[victus_core::clamp_profile(index) as usize];
        let warning = format!("{PROFILE_WARNING}the system switched to {wanted}, but the laptop's firmware stayed on \"{kept}\"");
        log::error!("{warning}");
        Ok(warning)
    }
    fn ac_online(&self) -> Option<bool> {
        victus_hw::ac_online(&self.power_supply)
    }
    fn sensors(&mut self, keys: &[String], disable_nvidia: bool) -> SensorSnapshot {
        if let Some(monitor) = &self.gpu_monitor { monitor.display(keys); }
        if keys.is_empty() { return SensorSnapshot::default(); }
        let power = keys.iter().any(|key| key == "cpu-power")
            .then(|| self.rapl.read(&self.powercap, elapsed_secs(self.started, Instant::now())));
        let suspended = dgpu_suspended(self.dgpu_status.as_deref());
        let wants = |key: &str| keys.iter().any(|item| item == key);
        let wanted = NvidiaWanted::from_keys(keys);
        let gpu = if self.nvidia_present && wanted.any() {
            Some(self.nvidia_fields(wanted, disable_nvidia || suspended))
        } else if disable_nvidia {
            self.try_release_gpu();
            None
        } else {
            None
        };
        let mut snap = self.sensors.read(
            keys,
            &self.hwmon_class,
            &self.proc_stat,
            &self.meminfo,
            &self.cpu_root,
            power.as_ref(),
            gpu.as_ref(),
            suspended,
            disable_nvidia,
            self.nvidia_present,
        );
        if wants("battery") {
            snap.battery_pct = victus_hw::read_battery_percent(&self.power_supply).map(f64::from);
            snap.plugged_in = victus_hw::ac_online(&self.power_supply);
        }
        snap
    }
    fn cpu_power(&mut self) -> CpuPowerSample {
        self.rapl.read(&self.powercap, elapsed_secs(self.started, Instant::now()))
    }
    fn gpu_mux(&mut self, mode: i32) -> HubResult<String> {
        write_gpu_mux(&self.mux, mode)
    }
    fn gpu_power(&mut self, level: i32) -> HubResult<String> {
        victus_hw::write_gpu_power(&self.mux, level)
    }
    fn power_gain(&mut self, watts: i32) -> HubResult<String> {
        victus_hw::write_power_gain(&self.mux, watts)
    }
    fn battery(&self) -> Option<(i32, bool)> {
        victus_hw::read_battery_percent(&self.power_supply).zip(victus_hw::read_battery_inhibited(&self.mux))
    }
    fn hold_battery(&mut self, hold: bool) -> HubResult<String> {
        victus_hw::write_battery_inhibited(&self.mux, hold)
    }
    fn capabilities(&self) -> Value {
        let mut value = detect_capabilities(&self.hwmon_class, &self.leds, &self.mux).to_value();
        if let Some((_, keys)) = self.per_key() {
            value["keyboard_lighting"] = true.into();
            value["keyboard_white"] = false.into();
            value["keyboard_keys"] = keys_to_value(keys);
        }
        value
    }
    fn idle_elapsed(&self) -> f64 {
        self.idle_elapsed
    }
    fn release_gpu(&mut self) {
        self.try_release_gpu();
    }
    fn gpu_asleep(&self, disable_nvidia: bool) -> bool {
        self.nvidia_present && (disable_nvidia || dgpu_suspended(self.dgpu_status.as_deref())
            || self.gpu_monitor.as_ref().is_some_and(|monitor| monitor.snapshot().idle))
    }
    fn gpu_policy(&self, fan: bool, disabled: bool, suspended: bool) {
        if let Some(monitor) = &self.gpu_monitor { monitor.policy(fan, disabled, suspended); }
    }
}

pub fn cpu_is_intel(cpuinfo: &Path) -> bool {
    std::fs::read_to_string(cpuinfo).is_ok_and(|text| text.contains("GenuineIntel"))
}

pub fn profile_from_active_file(path: &Path) -> Option<i32> {
    let text = std::fs::read_to_string(path).ok()?;
    profile_index_for_name(text.trim())
}

pub fn read_system_profile(tuned_active: &Path) -> Option<i32> {
    let bus = gio::bus_get_sync(gio::BusType::System, None::<&gio::Cancellable>).ok();
    if let Some(index) = read_bus_profile(tuned_active, bus.as_ref()) { return Some(index); }
    // CLI discovery is only used for the startup snapshot, never by HostWatch.
    for (program, argument) in [("/usr/bin/powerprofilesctl", "get"), ("/usr/sbin/tuned-adm", "active"), ("/usr/bin/tuned-adm", "active")] {
        if let Ok(output) = victus_hw::run_command_timeout(Path::new(program), &[argument.into()], Duration::from_secs(2)) {
            if output.status == 0 {
                let name = output.stdout.trim().strip_prefix("Current active profile:").unwrap_or(output.stdout.trim()).trim();
                if let Some(index) = profile_index_for_name(name) { return Some(index); }
            }
        }
    }
    None
}

/// The firmware mode hp-wmi reports, when it is not the one asked for. TuneD and
/// amd-pmf both answer "done" when the HP firmware has refused, so ask the HP
/// driver itself. `None` also when that cannot be told: no such driver, a mode
/// this laptop does not offer, or a name with no counterpart here.
pub fn firmware_profile_mismatch(class: &Path, index: i32) -> Option<String> {
    let driver = std::fs::read_dir(class).ok()?.flatten().map(|entry| entry.path())
        .find(|path| read_text(&path.join("name")).as_deref() == Some("hp-wmi"))?;
    let mode = |name: &str| match name {
        "low-power" | "quiet" | "cool" => Some(0),
        "balanced" => Some(1),
        "performance" => Some(2),
        _ => None,
    };
    let choices = read_text(&driver.join("choices"))?;
    let index = victus_core::clamp_profile(index);
    if !choices.split_whitespace().any(|name| mode(name) == Some(index)) { return None; }
    let current = read_text(&driver.join("profile"))?;
    (mode(&current)? != index).then_some(current)
}

/// Set UPower's keyboard level to what the LED has already. The LED driver does
/// nothing for that, but UPower remembers it and tells KDE and GNOME. Without
/// UPower there is nobody to tell.
pub fn tell_upower_keyboard_level(bus: &gio::DBusConnection, level: i32) {
    use gio::glib::variant::ToVariant;
    if let Err(error) = bus.call_sync(Some("org.freedesktop.UPower"), "/org/freedesktop/UPower/KbdBacklight",
        "org.freedesktop.UPower.KbdBacklight", "SetBrightness", Some(&(level,).to_variant()), None,
        gio::DBusCallFlags::NO_AUTO_START, 1000, None::<&gio::Cancellable>) {
        log::debug!("[keyboard-rgb] UPower was not told: {}", error.message());
    }
}

/// Both names the power-profiles service answers to, with their object paths.
const PROFILE_SERVICES: [(&str, &str); 2] = [
    ("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles"),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles"),
];

/// Switch through the power-profiles service. `None` when it is not running:
/// starting it here could stop the TuneD, TLP or auto-cpufreq that manages this
/// machine, because the units conflict.
pub fn set_bus_profile(bus: &gio::DBusConnection, index: i32) -> Option<HubResult<String>> {
    use gio::glib::variant::ToVariant;
    let (service, path) = PROFILE_SERVICES.into_iter().find(|(service, _)| bus_has_owner(Some(bus), service))?;
    let key = PROFILE_KEYS[victus_core::clamp_profile(index) as usize];
    let arguments = (service, "ActiveProfile", key.to_variant()).to_variant();
    Some(bus.call_sync(Some(service), path, "org.freedesktop.DBus.Properties", "Set", Some(&arguments), None,
        gio::DBusCallFlags::NO_AUTO_START, 5000, None::<&gio::Cancellable>)
        .map(|_| format!("Applied power profile: {key}"))
        .map_err(|error| HubError::new(error.message())))
}

/// Query the existing connection, with no process creation on host events.
/// The power-profiles service answers first. TuneD's own profile name is only a
/// guess at the mode: tuned-ppd uses `balanced-battery` for Balanced on battery,
/// and distributions map the modes to names this program has never heard of.
pub fn read_bus_profile(tuned_active: &Path, bus: Option<&gio::DBusConnection>) -> Option<i32> {
    if let Some(index) = bus.and_then(service_profile) { return Some(index); }
    if let Some(index) = profile_from_active_file(tuned_active) { return Some(index); }
    let reply = bus?.call_sync(Some("com.redhat.tuned"), "/Tuned", "com.redhat.tuned.control", "active_profile",
        None, None, gio::DBusCallFlags::NO_AUTO_START, 2000, None::<&gio::Cancellable>).ok()?;
    reply.get::<(String,)>().and_then(|(name,)| profile_index_for_name(&name))
}

fn service_profile(bus: &gio::DBusConnection) -> Option<i32> {
    use gio::glib::variant::ToVariant;
    for (service, path) in PROFILE_SERVICES {
        if let Ok(reply) = bus.call_sync(Some(service), path, "org.freedesktop.DBus.Properties", "Get",
            Some(&(service, "ActiveProfile").to_variant()), None, gio::DBusCallFlags::NO_AUTO_START, 2000, None::<&gio::Cancellable>) {
            if let Some((value,)) = reply.get::<(gio::glib::Variant,)>() {
                if let Some(name) = value.str() { if let Some(index) = profile_index_for_name(name) { return Some(index); } }
            }
        }
    }
    None
}

pub fn bus_has_owner(bus: Option<&gio::DBusConnection>, name: &str) -> bool {
    use gio::glib::variant::ToVariant;
    bus.is_some_and(|bus| {
        bus.call_sync(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner",
            Some(&(name,).to_variant()), None, gio::DBusCallFlags::NONE, 2000, None::<&gio::Cancellable>)
            .ok().and_then(|reply| reply.get::<(bool,)>()).is_some_and(|(owned,)| owned)
    })
}

/// Only the properties that can change power policy warrant a refresh.
pub fn relevant_host_properties(path: &str, parameters: &gio::glib::Variant) -> bool {
    let property = match path {
        "/org/freedesktop/UPower" => "OnBattery",
        "/org/freedesktop/UPower/PowerProfiles" | "/net/hadess/PowerProfiles" => "ActiveProfile",
        _ => return false,
    };
    if let Some((_, changed, invalidated)) = parameters.get::<(String, std::collections::HashMap<String, gio::glib::Variant>, Vec<String>)>() {
        return changed.contains_key(property) || invalidated.iter().any(|key| key == property);
    }
    false
}

pub fn find_nvidia_runtime(pci_devices: &Path) -> Option<PathBuf> {
    for entry in std::fs::read_dir(pci_devices).ok()?.flatten() {
        let path = entry.path();
        let class = read_text(&path.join("class")).unwrap_or_default();
        if read_text(&path.join("vendor")).as_deref() == Some("0x10de")
            && (class.starts_with("0x0300") || class.starts_with("0x0302"))
            && read_text(&path.join("boot_vga")).as_deref() != Some("1") {
            let status = path.join("power/runtime_status");
            if status.is_file() { return Some(status); }
        }
    }
    None
}

pub fn profile_command(
    index: i32,
    tuned: Option<&Path>,
    tuned_names: &[String],
    ppctl: Option<&Path>,
) -> HubResult<(PathBuf, Vec<String>, String)> {
    let index = index.clamp(0, 2);
    let names: Vec<&str> = tuned_names.iter().map(String::as_str).collect();
    if let Some(tuned) = tuned {
        if let Some(name) = tuned_profile_for(index, &names) {
            return Ok((tuned.to_path_buf(), vec!["profile".into(), (*name).to_owned()], format!("Applied tuned profile: {name}")));
        }
    }
    if let Some(ppctl) = ppctl {
        let key = PROFILE_KEYS[index as usize];
        return Ok((ppctl.to_path_buf(), vec!["set".into(), key.to_owned()], format!("Applied powerprofilesctl profile: {key}")));
    }
    Err(HubError::new(format!("no backend profile found for index {index}")))
}

/// Monotonic seconds since `origin`, for tests that inject a clock.
pub fn elapsed_secs(origin: Instant, now: Instant) -> Duration {
    now.saturating_duration_since(origin)
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hubd/system.rs"]
mod tests;
