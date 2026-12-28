//! Frames per second of the active window on KDE. Only the compositor sees
//! every app's frames, so a small script in KWin counts them. GNOME's counter
//! is in `data/gnome-extension/fps.js`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::gio;
use gtk4::glib::{self, variant::ToVariant};

const KWIN: &str = "org.kde.KWin";
const NAME: &str = "victus-hub-frames";
const SCRIPT: &str = include_str!("../../../../data/kwin/frames.js");
const PATH: &str = "/io/github/evident0/VictusHub/Frames";
const INTERFACE: &str = "<node><interface name='io.github.evident0.VictusHub.Frames'><method name='Show'><arg type='s' direction='in'/></method></interface></node>";

pub(super) struct FrameCounter {
    bus: gio::DBusConnection,
    object: RefCell<Option<gio::RegistrationId>>,
    unwatch: RefCell<Option<Box<dyn FnOnce()>>>,
    loaded: Rc<Cell<bool>>,
}

/// What the script reported, or `None` without any frames.
pub(super) fn parse(text: &str) -> Option<u32> {
    text.parse().ok().filter(|fps| *fps > 0)
}

pub(super) fn script(service: &str, pid: u32) -> String {
    SCRIPT.replace("@SERVICE@", service).replace("@PID@", &pid.to_string())
}

impl FrameCounter {
    /// `available` tells whether KWin is there to count, and `show` is called
    /// about once a second.
    pub(super) fn start(bus: &gio::DBusConnection, available: impl Fn(bool) + 'static, show: impl Fn(Option<u32>) + 'static) -> Result<Self, String> {
        let node = gio::DBusNodeInfo::for_xml(INTERFACE).map_err(|error| error.to_string())?;
        let interface = node.interfaces().first().ok_or("no interface")?;
        let object = bus.register_object(PATH, interface).method_call(move |_, _, _, _, _, parameters, invocation| {
            if let Some(text) = parameters.child_value(0).str() { show(parse(text)); }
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
                if let Err(error) = load(&bus).await { eprintln!("victus-hub-overlay: frame counter: {error}"); }
            });
        }, move |_, _| gone(false));
        Ok(Self { bus: bus.clone(), object: RefCell::new(Some(object)), unwatch: RefCell::new(Some(Box::new(move || gio::bus_unwatch_name(watch)))), loaded })
    }
}

impl Drop for FrameCounter {
    fn drop(&mut self) {
        if let Some(unwatch) = self.unwatch.take() { unwatch(); }
        if let Some(object) = self.object.take() { let _ = self.bus.unregister_object(object); }
        if self.loaded.get() {
            // The process may be about to end, so this waits for the answer.
            let _ = self.bus.call_sync(Some(KWIN), "/Scripting", "org.kde.kwin.Scripting", "unloadScript",
                Some(&(NAME,).to_variant()), None, gio::DBusCallFlags::NO_AUTO_START, 1_000, gio::Cancellable::NONE);
        }
    }
}

async fn load(bus: &gio::DBusConnection) -> Result<(), String> {
    let service = bus.unique_name().ok_or("no session bus")?;
    let path = glib::user_runtime_dir().join("victus-hub-frames.js");
    std::fs::write(&path, script(&service, std::process::id())).map_err(|error| error.to_string())?;
    let call = |object: String, interface: &'static str, method: &'static str, arguments: Option<glib::Variant>| async move {
        bus.call_future(Some(KWIN), &object, interface, method, arguments.as_ref(), None, gio::DBusCallFlags::NO_AUTO_START, 5_000)
            .await.map_err(|error| error.to_string())
    };
    let scripting = || "/Scripting".to_owned();
    // One from a process that was killed would keep the name.
    call(scripting(), "org.kde.kwin.Scripting", "unloadScript", Some((NAME,).to_variant())).await?;
    let reply = call(scripting(), "org.kde.kwin.Scripting", "loadScript", Some((path.to_string_lossy().as_ref(), NAME).to_variant())).await?;
    let id = reply.child_value(0).get::<i32>().filter(|id| *id >= 0).ok_or("KWin did not load the script")?;
    call(format!("/Scripting/Script{id}"), "org.kde.kwin.Script", "run", None).await?;
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/rust/victus-hub/ui/frames.rs"]
mod tests;
