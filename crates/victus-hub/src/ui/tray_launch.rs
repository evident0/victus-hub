//! Launching the UI guarantees the resident tray exists. The tray process
//! itself stays independent: login autostart starts it, it keeps running
//! after the UI exits, and its Quit menu item closes both.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use gtk4::gio;
use gtk4::glib::variant::ToVariant;

pub(super) const TRAY_BUS_NAME: &str = "io.github.evident0.VictusHub.Tray";
const INSTALLED_PROGRAMS: &str = "/opt/victus-hub-app/current/bin";

/// Spawns the tray when the session has none. A miss on the session bus
/// skips the spawn: without a bus the tray cannot register either.
pub fn ensure_tray() {
    if tray_is_running() {
        return;
    }
    let Some(path) = sibling_program("victus-hub-tray") else {
        return;
    };
    if let Err(error) = spawn_detached(&path) {
        eprintln!("victus-hub: tray start: {error}");
    }
}

/// An unreadable answer counts as running: the spawn must only happen when
/// the tray is confirmed absent, or the UI would race the login autostart.
pub(super) fn tray_is_running() -> bool {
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

/// Another of our programs, or `None` if it is not installed.
pub(super) fn sibling_program(name: &str) -> Option<PathBuf> {
    program_path(std::env::current_exe().ok().as_deref(), name)
}

/// The program next to the running UI binary, or the installed release when the
/// sibling is missing. Every release directory and cargo build directory has
/// them side by side.
fn program_path(exe: Option<&Path>, name: &str) -> Option<PathBuf> {
    exe.and_then(Path::parent)
        .into_iter()
        .chain(std::iter::once(Path::new(INSTALLED_PROGRAMS)))
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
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
