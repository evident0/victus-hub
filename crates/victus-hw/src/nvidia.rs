use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use crate::sysfs::{hwmon_dirs, read_int, read_text};

#[derive(Debug, Clone, PartialEq)]
pub struct NvidiaFields {
    /// Not measured on purpose: no program uses the GPU and it may fall asleep.
    pub idle: bool,
    pub temp_c: Option<f64>,
    pub temp_source: String,
    pub power_w: Option<f64>,
    pub power_source: String,
    pub util_pct: Option<f64>,
    pub util_source: String,
    pub clock_mhz: Option<f64>,
    pub memory_used_gb: Option<f64>,
    pub memory_total_gb: Option<f64>,
}

/// What to ask the GPU for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NvidiaWanted {
    pub temperature: bool,
    pub power: bool,
    pub utilization: bool,
    pub clock: bool,
    pub memory: bool,
}

impl NvidiaWanted {
    pub fn from_keys(keys: &[String]) -> Self {
        let wants = |key: &str| keys.iter().any(|item| item == key);
        Self {
            temperature: wants("gpu-temp"), power: wants("gpu-power"), utilization: wants("gpu-usage"),
            clock: wants("gpu-clock"), memory: wants("gpu-memory"),
        }
    }

    pub fn any(self) -> bool { self != Self::default() }
}

impl Default for NvidiaFields {
    fn default() -> Self {
        Self {
            idle: false,
            temp_c: None,
            temp_source: String::new(),
            power_w: None,
            power_source: String::new(),
            util_pct: None,
            util_source: String::new(),
            clock_mhz: None,
            memory_used_gb: None,
            memory_total_gb: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SmiBackoff {
    pub temp_retry_at: f64,
    pub power_retry_at: f64,
    pub util_retry_at: f64,
    pub known_missing: bool,
}

impl Default for SmiBackoff {
    fn default() -> Self {
        Self { temp_retry_at: 0.0, power_retry_at: 0.0, util_retry_at: 0.0, known_missing: false }
    }
}

const SMI_BACKOFF_S: f64 = 30.0;

/// Column order matches the Python query: temperature, utilization, power.
pub fn smi_due(backoff: &SmiBackoff, now: f64, temperature: bool, utilization: bool, power: bool) -> Vec<&'static str> {
    let mut due = Vec::new();
    if temperature && now >= backoff.temp_retry_at {
        due.push("temperature.gpu");
    }
    if utilization && now >= backoff.util_retry_at {
        due.push("utilization.gpu");
    }
    if power && now >= backoff.power_retry_at {
        due.push("power.draw");
    }
    due
}

pub fn parse_smi_csv(line: &str, columns: &[&str]) -> Vec<(&'static str, Option<f64>)> {
    let parts: Vec<&str> = line.split(',').map(str::trim).collect();
    columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let field = match *column {
                "temperature.gpu" => "temperature",
                "utilization.gpu" => "utilization",
                "power.draw" => "power",
                other => other,
            };
            // The return type uses static field names only for the known columns.
            let field: &'static str = match field {
                "temperature" => "temperature",
                "utilization" => "utilization",
                "power" => "power",
                _ => "other",
            };
            let value = parts.get(index).and_then(|text| smi_float(text));
            (field, value)
        })
        .collect()
}

fn smi_float(text: &str) -> Option<f64> {
    if text.is_empty() || text.eq_ignore_ascii_case("N/A") || text.eq_ignore_ascii_case("[N/A]") {
        return None;
    }
    text.parse().ok()
}

/// Run the given `nvidia-smi` binary. Callers pass an explicit path. A missing
/// file returns `None` without searching `PATH`.
pub fn read_smi_line(program: &Path, columns: &[&str]) -> Option<String> {
    if columns.is_empty() || !program.is_file() {
        return None;
    }
    let args = [format!("--query-gpu={}", columns.join(",")), "--format=csv,noheader,nounits".to_owned()];
    let output = crate::run_command_timeout(program, &args, Duration::from_millis(1200)).ok()?;
    if output.status != 0 { return None; }
    output.stdout.lines().next().map(str::trim).filter(|line| !line.is_empty()).map(ToOwned::to_owned)
}

pub fn note_smi_failures(backoff: &mut SmiBackoff, now: f64, failed: &[&str]) {
    let until = now + SMI_BACKOFF_S;
    if failed.contains(&"temperature") {
        backoff.temp_retry_at = until;
    }
    if failed.contains(&"power") {
        backoff.power_retry_at = until;
    }
    if failed.contains(&"utilization") {
        backoff.util_retry_at = until;
    }
}

pub fn nvidia_hwmon_temp_c(hwmon_class: &Path) -> Option<f64> {
    let hwmon = crate::sysfs::find_hwmon(hwmon_class, &["nvidia"])?;
    let value = read_int(&hwmon.join("temp1_input"))?;
    (value > 0).then_some(value as f64 / 1000.0)
}

pub fn amd_or_nouveau_temp_c(hwmon_class: &Path) -> Option<f64> {
    let mut best = None;
    for hwmon in hwmon_dirs(hwmon_class) {
        let name = read_text(&hwmon.join("name")).unwrap_or_default().to_ascii_lowercase();
        if name != "amdgpu" && name != "nouveau" {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&hwmon) else { continue };
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let fname = fname.to_string_lossy();
            if !(fname.starts_with("temp") && fname.ends_with("_input")) {
                continue;
            }
            if let Some(value) = read_int(&entry.path()) {
                best = Some(best.map_or(value, |current: i64| current.max(value)));
            }
        }
    }
    best.map(|value| value as f64 / 1000.0)
}

pub fn runtime_suspended(status_file: Option<&Path>) -> bool {
    status_file.and_then(read_text).is_some_and(|text| text.eq_ignore_ascii_case("suspended"))
}

/// Whether an NVML session may be ended now. `nvmlShutdown` is an ioctl the
/// driver resumes a sleeping GPU to serve, so closing a session in D3 wakes the
/// card it was closed for. A session the GPU went to sleep with stays valid.
/// An unreadable status counts as awake.
pub fn nvml_may_close(status_file: Option<&Path>) -> bool {
    !status_file.and_then(read_text).is_some_and(|text| text.eq_ignore_ascii_case("suspended") || text.eq_ignore_ascii_case("suspending"))
}

/// An NVML session. `libnvidia-ml.so.1` is loaded only when a caller asks.
pub struct Nvml {
    library: &'static libloading::Library,
}

/// The library stays loaded for the life of the process. It keeps an eventfd
/// from its first `nvmlInit_v2` and reuses it, but never closes it: loading the
/// library again for every session would leave one more behind each time.
static NVML_LIBRARY: OnceLock<libloading::Library> = OnceLock::new();

impl Nvml {
    pub fn open() -> Option<Self> {
        Self::open_library(&NVML_LIBRARY, "libnvidia-ml.so.1".as_ref())
    }

    fn open_library(loaded: &'static OnceLock<libloading::Library>, name: &std::ffi::OsStr) -> Option<Self> {
        unsafe {
            if loaded.get().is_none() {
                let _ = loaded.set(libloading::Library::new(name).ok()?);
            }
            let library = loaded.get()?;
            let init: libloading::Symbol<unsafe extern "C" fn() -> i32> = library.get(b"nvmlInit_v2").ok()?;
            if init() != 0 {
                return None;
            }
            Some(Self { library })
        }
    }

    fn device(&self) -> Option<*mut std::ffi::c_void> {
        unsafe {
            let get_handle: libloading::Symbol<unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32> =
                self.library.get(b"nvmlDeviceGetHandleByIndex_v2").ok()?;
            let mut handle = std::ptr::null_mut();
            if get_handle(0, &mut handle) != 0 || handle.is_null() {
                return None;
            }
            Some(handle)
        }
    }

    pub fn temperature_c(&self) -> Option<f64> {
        let handle = self.device()?;
        unsafe {
            let get_temp: libloading::Symbol<unsafe extern "C" fn(*mut std::ffi::c_void, i32, *mut u32) -> i32> =
                self.library.get(b"nvmlDeviceGetTemperature").ok()?;
            let mut temp = 0_u32;
            if get_temp(handle, 0, &mut temp) != 0 {
                return None;
            }
            Some(f64::from(temp))
        }
    }

    pub fn power_w(&self) -> Option<f64> {
        let handle = self.device()?;
        unsafe {
            let get_power: libloading::Symbol<unsafe extern "C" fn(*mut std::ffi::c_void, *mut u32) -> i32> =
                self.library.get(b"nvmlDeviceGetPowerUsage").ok()?;
            let mut milliwatts = 0_u32;
            if get_power(handle, &mut milliwatts) != 0 || milliwatts > 200_000 {
                return None;
            }
            Some(f64::from(milliwatts) / 1000.0)
        }
    }

    pub fn util_pct(&self) -> Option<f64> {
        let handle = self.device()?;
        #[repr(C)]
        struct Rates {
            gpu: u32,
            memory: u32,
        }
        unsafe {
            let get_util: libloading::Symbol<unsafe extern "C" fn(*mut std::ffi::c_void, *mut Rates) -> i32> =
                self.library.get(b"nvmlDeviceGetUtilizationRates").ok()?;
            let mut rates = Rates { gpu: 0, memory: 0 };
            if get_util(handle, &mut rates) != 0 {
                return None;
            }
            Some(f64::from(rates.gpu))
        }
    }

    pub fn clock_mhz(&self) -> Option<f64> {
        const GRAPHICS: i32 = 0;
        let handle = self.device()?;
        unsafe {
            let get_clock: libloading::Symbol<unsafe extern "C" fn(*mut std::ffi::c_void, i32, *mut u32) -> i32> =
                self.library.get(b"nvmlDeviceGetClockInfo").ok()?;
            let mut mhz = 0_u32;
            (get_clock(handle, GRAPHICS, &mut mhz) == 0).then(|| f64::from(mhz))
        }
    }

    /// Used and total memory in GB, without what the driver keeps for itself.
    pub fn memory_gb(&self) -> Option<(f64, f64)> {
        const GB: f64 = 1_073_741_824.0;
        #[repr(C)]
        struct Memory {
            version: u32,
            total: u64,
            reserved: u64,
            free: u64,
            used: u64,
        }
        let handle = self.device()?;
        unsafe {
            let get_memory: libloading::Symbol<unsafe extern "C" fn(*mut std::ffi::c_void, *mut Memory) -> i32> =
                self.library.get(b"nvmlDeviceGetMemoryInfo_v2").ok()?;
            // NVML's versions are the size of the struct and a number.
            let version = std::mem::size_of::<Memory>() as u32 | (2 << 24);
            let mut memory = Memory { version, total: 0, reserved: 0, free: 0, used: 0 };
            (get_memory(handle, &mut memory) == 0 && memory.total > 0).then(|| (memory.used as f64 / GB, memory.total as f64 / GB))
        }
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        unsafe {
            if let Ok(shutdown) = self.library.get::<unsafe extern "C" fn() -> i32>(b"nvmlShutdown") {
                shutdown();
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hw/nvidia.rs"]
mod tests;
