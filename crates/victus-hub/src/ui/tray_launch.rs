//! Launching the UI guarantees the resident tray exists. The tray process
//! itself stays independent: login autostart starts it, it keeps running
//! after the UI exits, and its Quit menu item closes both.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gtk4::gio;
use gtk4::glib::variant::ToVariant;

const TRAY_BUS_NAME: &str = "io.github.evident0.VictusHub.Tray";
const TRAY_FALLBACK_PATH: &str = "/opt/victus-hub-app/current/bin/victus-hub-tray";

/// Spawns the tray when the session has none. A miss on the session bus
/// skips the spawn: without a bus the tray cannot register either.
pub fn ensure_tray() {
    if tray_is_running() {
        return;
    }
    let Some(path) = tray_path(std::env::current_exe().ok().as_deref()) else {
        return;
    };
    if let Err(error) = spawn_detached(&path) {
        eprintln!("victus-hub: tray start: {error}");
    }
}

/// An unreadable answer counts as running: the spawn must only happen when
/// the tray is confirmed absent, or the UI would race the login autostart.
fn tray_is_running() -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>) else {
        return true;
    };
    let Ok(reply) = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(TRAY_BUS_NAME,).to_variant()),
        None,
        gio::DBusCallFlags::NONE,
        5_000,
        None::<&gio::Cancellable>,
    ) else {
        return true;
    };
    reply.get::<(bool,)>().is_none_or(|(owned,)| owned)
}

/// The tray binary next to the running UI binary, or the installed release
/// fallback when the sibling is missing.
fn tray_path(exe: Option<&Path>) -> Option<PathBuf> {
    exe.map(tray_path_for)
        .into_iter()
        .chain(std::iter::once(PathBuf::from(TRAY_FALLBACK_PATH)))
        .find(|path| path.is_file())
}

/// The tray binary ships beside the UI binary in every release directory
/// and in every cargo build directory.
fn tray_path_for(exe: &Path) -> PathBuf {
    exe.parent()
        .map_or_else(|| PathBuf::from(TRAY_FALLBACK_PATH), |dir| dir.join("victus-hub-tray"))
}

fn spawn_detached(path: &Path) -> Result<(), String> {
    Command::new(path)
        // Own process group: closing the launching terminal must not take
        // the tray down with it.
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "../../../../tests/rust/victus-hub/ui/tray_launch.rs"]
mod tests;
