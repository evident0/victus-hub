//! Small scripts for what only KDE's compositor can do. They run inside KWin
//! while the overlay needs them, and some report back over the session bus.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gtk4::gio;
use gtk4::glib::{self, variant::ToVariant};

use super::readout_place::Area;

const KWIN: &str = "org.kde.KWin";
const SCRIPTING: &str = "org.kde.kwin.Scripting";
const STACKING: &str = include_str!("../../../../data/kwin/stacking.js");
/// Where scripts report to, with one text each time.
const INTERFACE: &str = "<node><interface name='io.github.evident0.VictusHub.Script'><method name='Show'><arg type='s' direction='in'/></method></interface></node>";

pub(super) struct Script {
    bus: gio::DBusConnection,
    name: &'static str,
    unwatch: RefCell<Option<Box<dyn FnOnce()>>>,
    loaded: Rc<Cell<bool>>,
    object: RefCell<Option<gio::RegistrationId>>,
}

/// The monitors without the desktop's own panels, by the monitor's name.
pub(super) type Areas = HashMap<String, Area>;

/// A line for each monitor: its name, and the place and size of its free part.
pub(super) fn parse_areas(text: &str) -> Areas {
    text.lines().filter_map(|line| {
        let mut parts = line.split('\t');
        let name = parts.next()?;
        let mut number = || parts.next()?.parse::<f64>().ok().map(super::paint::round_i32);
        Some((name.to_owned(), Area { x: number()?, y: number()?, width: number()?, height: number()? }))
    }).collect()
}

/// Fill in who runs the script.
pub(super) fn fill_in(text: &str, service: &str, pid: u32) -> String {
    text.replace("@SERVICE@", service).replace("@PID@", &pid.to_string())
}

impl Script {
    /// Keeps fullscreen windows above KDE's panels while the overlay is open,
    /// and tells how much of the monitors those panels leave.
    pub(super) fn stacking(bus: &gio::DBusConnection, areas: impl Fn(Areas) + 'static) -> Result<Self, String> {
        Self::start(bus, "victus-hub-stacking", "/io/github/evident0/VictusHub/Stacking", STACKING, |_| (), move |text| areas(parse_areas(text)))
    }

    /// `available` tells whether KWin is there to run the script, and `show`
    /// gets what it reports to `path`.
    pub(super) fn start(
        bus: &gio::DBusConnection, name: &'static str, path: &str, text: &'static str, available: impl Fn(bool) + 'static, show: impl Fn(&str) + 'static,
    ) -> Result<Self, String> {
        let node = gio::DBusNodeInfo::for_xml(INTERFACE).map_err(|error| error.to_string())?;
        let interface = node.interfaces().first().ok_or("no interface")?;
        let object = bus.register_object(path, interface).method_call(move |_, _, _, _, _, parameters, invocation| {
            if let Some(text) = parameters.child_value(0).str() { show(text); }
            invocation.return_value(None);
        }).build().map_err(|error| error.to_string())?;
        let loaded = Rc::new(Cell::new(false));
        let available = Rc::new(available);
        let (is_loaded, gone) = (Rc::clone(&loaded), Rc::clone(&available));
        // KWin forgets the script when it restarts.
        let watch = gio::bus_watch_name_on_connection(bus, KWIN, gio::BusNameWatcherFlags::NONE, move |bus, _, _| {
            available(true);
            is_loaded.set(true);
            glib::spawn_future_local(async move {
                if let Err(error) = load(&bus, name, text).await { eprintln!("victus-hub-overlay: {name}: {error}"); }
            });
        }, move |_, _| gone(false));
        Ok(Self { bus: bus.clone(), name, unwatch: RefCell::new(Some(Box::new(move || gio::bus_unwatch_name(watch)))), loaded, object: RefCell::new(Some(object)) })
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        if let Some(unwatch) = self.unwatch.take() { unwatch(); }
        if let Some(object) = self.object.take() { let _ = self.bus.unregister_object(object); }
        if self.loaded.get() {
            // The process may be about to end, so this waits for the answer.
            let _ = self.bus.call_sync(Some(KWIN), "/Scripting", SCRIPTING, "unloadScript",
                Some(&(self.name,).to_variant()), None, gio::DBusCallFlags::NO_AUTO_START, 1_000, gio::Cancellable::NONE);
        }
    }
}

async fn load(bus: &gio::DBusConnection, name: &str, text: &str) -> Result<(), String> {
    let service = bus.unique_name().ok_or("no session bus")?;
    let path = glib::user_runtime_dir().join(format!("{name}.js"));
    std::fs::write(&path, fill_in(text, &service, std::process::id())).map_err(|error| error.to_string())?;
    let call = |method: &'static str, arguments: Option<glib::Variant>| async move {
        bus.call_future(Some(KWIN), "/Scripting", SCRIPTING, method, arguments.as_ref(), None, gio::DBusCallFlags::NO_AUTO_START, 5_000)
            .await.map_err(|error| error.to_string())
    };
    // One from a process that was killed would keep the name.
    call("unloadScript", Some((name,).to_variant())).await?;
    let reply = call("loadScript", Some((path.to_string_lossy().as_ref(), name).to_variant())).await?;
    if reply.child_value(0).get::<i32>().is_none_or(|id| id < 0) { return Err("KWin did not load the script".into()); }
    // Runs those that do not run yet. KWin can give two scripts the same
    // number, so the new one cannot be run by its number.
    call("start", None).await?;
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/rust/victus-hub/ui/kwin.rs"]
mod tests;
