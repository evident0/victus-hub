//! The GNOME Shell extension that shows the overlay. It is part of this program,
//! and is copied to the user's extensions once they agree.

use std::fs;
use std::path::{Path, PathBuf};

use gtk4::gio;
use gtk4::glib;
use gtk4::glib::variant::ToVariant;
use gtk4::prelude::*;

pub(crate) const UUID: &str = "victus-hub@evident0.github.io";

const FILES: [(&str, &str); 11] = [
    ("metadata.json", include_str!("../../../data/gnome-extension/metadata.json")),
    ("extension.js", include_str!("../../../data/gnome-extension/extension.js")),
    ("daemon.js", include_str!("../../../data/gnome-extension/daemon.js")),
    ("readout.js", include_str!("../../../data/gnome-extension/readout.js")),
    ("fps.js", include_str!("../../../data/gnome-extension/fps.js")),
    ("graphs.js", include_str!("../../../data/gnome-extension/graphs.js")),
    ("place.js", include_str!("../../../data/gnome-extension/place.js")),
    ("sensors.js", include_str!("../../../data/gnome-extension/sensors.js")),
    ("widgets.js", include_str!("../../../data/gnome-extension/widgets.js")),
    ("settings.js", include_str!("../../../data/gnome-extension/settings.js")),
    ("stylesheet.css", include_str!("../../../data/gnome-extension/stylesheet.css")),
];

const ENABLED: &str = "enabled-extensions";
const DISABLED: &str = "disabled-extensions";

pub(crate) fn directory() -> PathBuf {
    glib::user_data_dir().join("gnome-shell/extensions").join(UUID)
}

pub(crate) fn is_installed(directory: &Path) -> bool {
    directory.join("metadata.json").is_file()
}

/// Write the files that are missing or from another version, and tell whether
/// there were any.
pub(crate) fn install(directory: &Path) -> Result<bool, String> {
    let fail = |error: std::io::Error| format!("Could not install the GNOME extension: {error}");
    fs::create_dir_all(directory).map_err(fail)?;
    let mut changed = false;
    for (name, text) in FILES {
        let path = directory.join(name);
        if fs::read_to_string(&path).is_ok_and(|present| present == text) { continue; }
        fs::write(&path, text).map_err(fail)?;
        changed = true;
    }
    Ok(changed)
}

/// GNOME's list of extensions, or `None` where GNOME Shell is not installed.
fn shell_settings() -> Option<gio::Settings> {
    // Opening an unknown schema would end the program.
    let schema = gio::SettingsSchemaSource::default()?.lookup("org.gnome.shell", true)?;
    [ENABLED, DISABLED].iter().all(|key| schema.has_key(key)).then(|| gio::Settings::new("org.gnome.shell"))
}

pub(crate) fn is_enabled() -> bool {
    shell_settings().is_some_and(|settings| {
        listed(&settings, ENABLED) && !listed(&settings, DISABLED)
    })
}

fn listed(settings: &gio::Settings, key: &str) -> bool {
    settings.strv(key).iter().any(|uuid| uuid == UUID)
}

/// GNOME follows this list at once for extensions it has found, and otherwise
/// from the next login.
pub(crate) fn set_enabled(enabled: bool) -> Result<(), String> {
    let settings = shell_settings().ok_or("GNOME Shell's settings were not found")?;
    let changes = if enabled { [(ENABLED, true), (DISABLED, false)] } else { [(ENABLED, false), (DISABLED, false)] };
    for (key, wanted) in changes {
        if listed(&settings, key) == wanted { continue; }
        let present = settings.strv(key).iter().map(ToString::to_string).collect::<Vec<_>>();
        settings.set_strv(key, with_uuid(present, wanted)).map_err(|error| error.to_string())?;
    }
    gio::Settings::sync();
    Ok(())
}

pub(crate) fn with_uuid(mut list: Vec<String>, wanted: bool) -> Vec<String> {
    list.retain(|uuid| uuid != UUID);
    if wanted { list.push(UUID.to_owned()); }
    list
}

/// What the user still has to do, or an empty text when the overlay is ready.
pub(crate) async fn pending() -> &'static str {
    if shell_settings().is_some_and(|settings| settings.boolean("disable-user-extensions")) {
        return note(None, true);
    }
    note(loaded_state().await, false)
}

pub(crate) fn note(state: Option<f64>, extensions_off: bool) -> &'static str {
    if extensions_off { return "GNOME extensions are turned off. Turn them on in the Extensions app."; }
    match state {
        None => "Log out and back in to finish. GNOME finds new extensions at login.",
        Some(3.0) => "GNOME could not start the extension. Log out and back in to try again.",
        Some(4.0) => "The extension does not support this version of GNOME.",
        Some(_) => "",
    }
}

/// The shell's `ExtensionState`, or `None` if it has not found the extension.
async fn loaded_state() -> Option<f64> {
    let bus = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let reply = bus.call_future(
        Some("org.gnome.Shell"), "/org/gnome/Shell", "org.gnome.Shell.Extensions", "GetExtensionInfo",
        Some(&(UUID,).to_variant()), None, gio::DBusCallFlags::NO_AUTO_START, 5_000,
    ).await.ok()?;
    let info = glib::VariantDict::new(Some(&reply.child_value(0)));
    info.lookup::<f64>("state").ok().flatten()
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hub/gnome.rs"]
mod tests;
