//! Whether a program is using the NVIDIA GPU, found out without touching it.
//!
//! Every NVML query restarts the driver's idle timer, so sampling once a second
//! keeps an awake GPU awake for good. With no program on it there is nothing to
//! measure, and the GPU should be left to fall asleep.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::sysfs::read_text;

/// How often `/proc` is searched while no program is known to use the GPU.
const SCAN_INTERVAL: Duration = Duration::from_secs(3);
/// Keep measuring this long after the last program left, while the GPU cools.
const LINGER: Duration = Duration::from_secs(30);

/// Programs that hold the GPU open without giving it work, as in
/// `/proc/<pid>/comm`, which is cut to 15 characters. Desktops open every GPU at
/// login and the driver still lets it sleep.
const IDLE_HOLDERS: &[&str] = &[
    "victus-hub", "victus-hub-tray", "victus-hubd", "nvidia-persiste", "nvidia-powerd",
    "kwin_wayland", "kwin_wayland_wr", "kwin_x11", "plasmashell", "ksmserver", "kded5", "kded6",
    "gnome-shell", "mutter", "gjs", "gnome-software", "xdg-desktop-por", "sddm-greeter", "gdm-wayland-ses",
    "Xwayland", "Xorg", "X", "Hyprland", "sway", "weston", "cosmic-comp", "niri", "labwc", "wayfire",
    "muffin", "cinnamon", "gala", "xfwm4", "marco", "picom",
];

pub struct GpuClients {
    proc: PathBuf,
    /// The open file that showed the GPU in use, checked first next time.
    known: Option<PathBuf>,
    scanned: Option<Instant>,
    seen: Option<Instant>,
}

impl GpuClients {
    pub fn new(proc: impl Into<PathBuf>) -> Self {
        Self { proc: proc.into(), known: None, scanned: None, seen: None }
    }

    pub fn in_use(&mut self, now: Instant) -> bool {
        if self.known.as_deref().is_some_and(is_gpu_file) {
            self.seen = Some(now);
            return true;
        }
        if self.known.take().is_some() || self.scanned.is_none_or(|at| now.saturating_duration_since(at) >= SCAN_INTERVAL) {
            self.scanned = Some(now);
            match find_client(&self.proc) {
                Ok(client) => self.known = client,
                // Processes hidden from the daemon prove nothing: keep measuring.
                Err(()) => return true,
            }
            if self.known.is_some() { self.seen = Some(now); }
        }
        self.seen.is_some_and(|at| now.saturating_duration_since(at) < LINGER)
    }
}

fn find_client(proc: &Path) -> Result<Option<PathBuf>, ()> {
    let mut readable = false;
    for entry in std::fs::read_dir(proc).map_err(|_| ())?.flatten() {
        if !entry.file_name().to_string_lossy().bytes().all(|byte| byte.is_ascii_digit()) { continue; }
        let Ok(files) = std::fs::read_dir(entry.path().join("fd")) else { continue };
        let own = entry.file_name().to_string_lossy().parse() == Ok(std::process::id());
        readable |= !own;
        if own { continue; }
        if let Some(file) = files.flatten().map(|file| file.path()).find(|file| is_gpu_file(file)) {
            let name = read_text(&entry.path().join("comm")).unwrap_or_default();
            if !IDLE_HOLDERS.contains(&name.as_str()) { return Ok(Some(file)); }
        }
    }
    if readable { Ok(None) } else { Err(()) }
}

/// `/dev/nvidia0` and up. The control nodes are open in idle programs too.
fn is_gpu_file(link: &Path) -> bool {
    std::fs::read_link(link).ok()
        .and_then(|target| target.to_str()?.strip_prefix("/dev/nvidia").map(str::to_owned))
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Whether this GPU goes to sleep when nothing uses it. Runtime power management
/// may be off for it, and one that drives a lit display stays awake anyway.
/// `runtime_status` is the file in its `power` directory.
pub fn gpu_can_sleep(runtime_status: Option<&Path>) -> bool {
    let Some(power) = runtime_status.and_then(Path::parent) else { return false };
    if read_text(&power.join("control")).as_deref() != Some("auto") { return false; }
    let Some(cards) = power.parent().and_then(|device| std::fs::read_dir(device.join("drm")).ok()) else { return true };
    !cards.flatten().filter(|card| card.file_name().to_string_lossy().starts_with("card")).any(|card| {
        std::fs::read_dir(card.path()).is_ok_and(|outputs| {
            outputs.flatten().any(|output| read_text(&output.path().join("enabled")).as_deref() == Some("enabled"))
        })
    })
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hw/gpu_clients.rs"]
mod tests;
