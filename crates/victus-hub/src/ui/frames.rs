//! Frames per second of the active window on KDE. Only the compositor sees
//! every app's frames, so a script in KWin counts them. GNOME's counter is in
//! `data/gnome-extension/fps.js`.

use std::cell::RefCell;

use gtk4::gio;

use super::kwin::Script;

const SCRIPT: &str = include_str!("../../../../data/kwin/frames.js");
const PATH: &str = "/io/github/evident0/VictusHub/Frames";
const INTERFACE: &str = "<node><interface name='io.github.evident0.VictusHub.Frames'><method name='Show'><arg type='s' direction='in'/></method></interface></node>";

pub(super) struct FrameCounter {
    bus: gio::DBusConnection,
    object: RefCell<Option<gio::RegistrationId>>,
    _script: Script,
}

/// What the script reported, or `None` without any frames.
pub(super) fn parse(text: &str) -> Option<u32> {
    text.parse().ok().filter(|fps| *fps > 0)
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
        Ok(Self { bus: bus.clone(), object: RefCell::new(Some(object)), _script: Script::start(bus, "victus-hub-frames", SCRIPT, available) })
    }
}

impl Drop for FrameCounter {
    fn drop(&mut self) {
        if let Some(object) = self.object.take() { let _ = self.bus.unregister_object(object); }
    }
}

#[cfg(test)]
#[path = "../../../../tests/rust/victus-hub/ui/frames.rs"]
mod tests;
