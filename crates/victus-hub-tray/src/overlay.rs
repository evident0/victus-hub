//! Shift+F2 on KDE. The tray runs for the whole session, so it holds the key
//! and starts `victus-hub-overlay`. GNOME has an extension for this.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use zbus::blocking::{Connection, MessageIterator};
use zbus::{MatchRule, Proxy, fdo, message};

const SERVICE: &str = "org.kde.kglobalaccel";
const COMPONENT: &str = "victus-hub";
/// Component, action, and their names in KDE's settings.
const ACTION: [&str; 4] = [COMPONENT, "overlay", "Victus Hub", "Show the overlay"];
/// `Qt::ShiftModifier | Qt::Key_F2`.
const SHIFT_F2: i32 = 0x0200_0000 | 0x0100_0031;
/// KGlobalAccel's flags for `setShortcut`.
const SET_PRESENT: u32 = 2;
const IS_DEFAULT: u32 = 8;
const OBJECT_PATH: &str = "/io/github/evident0/VictusHub/Tray";
const INSTALLED_PROGRAM: &str = "/opt/victus-hub-app/current/bin/victus-hub-overlay";

/// What Settings calls when the switch is used.
struct Control {
    enabled: Arc<AtomicBool>,
}

#[zbus::interface(name = "io.github.evident0.VictusHub.Tray")]
impl Control {
    async fn set_overlay(&self, enabled: bool, #[zbus(connection)] bus: &zbus::Connection) -> fdo::Result<()> {
        bind(bus, enabled).await.map_err(fdo::Error::Failed)?;
        self.enabled.store(enabled, Ordering::Relaxed);
        report(launch(Some(if enabled { "--readout" } else { "--quit" })));
        Ok(())
    }
}

/// Offer the switch to Settings, and take the key if it was left on.
pub fn start(bus: &Connection) -> Result<(), String> {
    let enabled = Arc::new(AtomicBool::new(on_kde() && saved()));
    bus.object_server()
        .at(OBJECT_PATH, Control { enabled: Arc::clone(&enabled) })
        .map_err(|error| error.to_string())?;
    if !on_kde() {
        return Ok(());
    }
    let presses = signals(bus, "org.kde.kglobalaccel.Component", "globalShortcutPressed", COMPONENT)?;
    let owners = signals(bus, "org.freedesktop.DBus", "NameOwnerChanged", SERVICE)?;
    spawn("victus-tray-overlay", move || follow_key(presses));
    if enabled.load(Ordering::Relaxed) {
        // It shows only a readout that was left pinned.
        report(launch(Some("--readout")));
    }
    let bus = bus.clone();
    spawn("victus-tray-overlay-key", move || {
        restore(&bus, &enabled);
        // KDE forgets who holds a key when its service restarts.
        for message in owners.flatten() {
            let gained = message.body().deserialize::<(String, String, String)>().is_ok_and(|(_, _, owner)| !owner.is_empty());
            if gained {
                restore(&bus, &enabled);
            }
        }
    });
    Ok(())
}

fn on_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|names| names.split(':').any(|name| name == "KDE"))
}

fn saved() -> bool {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".config")));
    config
        .and_then(|dir| std::fs::read_to_string(dir.join("victus-hub/victus-hub.conf")).ok())
        .is_some_and(|text| victus_core::overlay_enabled(&text))
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(name.into()).spawn(work);
}

pub fn signals(bus: &Connection, interface: &'static str, member: &'static str, first: &'static str) -> Result<MessageIterator, String> {
    let rule = || -> zbus::Result<MatchRule<'static>> {
        Ok(MatchRule::builder().msg_type(message::Type::Signal).interface(interface)?.member(member)?.arg(0, first)?.build())
    };
    rule().and_then(|rule| MessageIterator::for_match_rule(rule, bus, None)).map_err(|error| error.to_string())
}

fn restore(bus: &Connection, enabled: &AtomicBool) {
    if !enabled.load(Ordering::Relaxed) {
        return;
    }
    if let Err(error) = zbus::block_on(bind(bus.inner(), true)) {
        eprintln!("victus-hub-tray: overlay key: {error}");
    }
}

/// Take or release the key. A key the user chose in KDE's settings is kept.
async fn bind(bus: &zbus::Connection, enabled: bool) -> Result<(), String> {
    let action = ACTION.to_vec();
    let keys = async {
        let accel = Proxy::new(bus, SERVICE, "/kglobalaccel", "org.kde.KGlobalAccel").await?;
        if !enabled {
            accel.call::<_, _, ()>("setInactive", &(action,)).await?;
            return Ok(Vec::new());
        }
        accel.call::<_, _, ()>("doRegister", &(&action,)).await?;
        accel.call::<_, _, Vec<i32>>("setShortcut", &(&action, vec![SHIFT_F2], IS_DEFAULT)).await?;
        accel.call::<_, _, Vec<i32>>("setShortcut", &(&action, vec![SHIFT_F2], SET_PRESENT)).await
    }
    .await
    .map_err(|error: zbus::Error| format!("KDE's shortcut service did not answer: {error}"))?;
    if enabled && !keys.iter().any(|key| *key != 0) {
        return Err("Shift + F2 is taken or was cleared. Choose a key for Victus Hub in KDE's shortcut settings.".into());
    }
    Ok(())
}

fn follow_key(presses: MessageIterator) {
    let mut last = None::<Instant>;
    for message in presses.flatten() {
        if !message.body().deserialize::<(String, String, i64)>().is_ok_and(|(_, action, _)| action == ACTION[1]) {
            continue;
        }
        // A held key repeats on some versions.
        let repeated = last.replace(Instant::now()).is_some_and(|last| last.elapsed() < Duration::from_millis(200));
        if !repeated {
            report(launch(None));
        }
    }
}

fn report(result: Result<(), String>) {
    if let Err(error) = result {
        eprintln!("victus-hub-tray: overlay: {error}");
    }
}

/// Without an option it opens the panel, or closes the open one.
fn launch(option: Option<&str>) -> Result<(), String> {
    let program = program(std::env::current_exe().ok().as_deref());
    let mut child = Command::new(program)
        .args(option)
        // As in the app's launcher.
        .env("GSK_RENDERER", "cairo")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|error| error.to_string())?;
    spawn("victus-tray-overlay-wait", move || {
        let _ = child.wait();
    });
    Ok(())
}

fn program(exe: Option<&Path>) -> PathBuf {
    exe.map(|exe| exe.with_file_name("victus-hub-overlay"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(INSTALLED_PROGRAM))
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hub-tray/overlay.rs"]
mod tests;
