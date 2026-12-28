//! The frames of the active window on KDE. Only the compositor sees every
//! app's frames, so a script in KWin notes when they come. GNOME's counter is
//! in `data/gnome-extension/fps.js`, with the same arithmetic.

use std::cell::RefCell;
use std::collections::VecDeque;

use gtk4::gio;

use super::kwin::Script;

const SCRIPT: &str = include_str!("../../../../data/kwin/frames.js");
const PATH: &str = "/io/github/evident0/VictusHub/Frames";
const INTERFACE: &str = "<node><interface name='io.github.evident0.VictusHub.Frames'><method name='Show'><arg type='s' direction='in'/></method></interface></node>";

/// The 1% low looks this far back, in milliseconds.
const KEPT: f64 = 60_000.0;
/// Without a frame for this long, nothing is being drawn.
const STILL: f64 = 1500.0;
/// One percent of fewer frames would rest on a handful of them.
const LEAST_FOR_LOW: usize = 500;
/// Each slice of the graph is a tenth of a second.
pub(super) const SLICES: usize = 100;
const SLICE: f64 = 100.0;

/// When the last frames came, in milliseconds.
#[derive(Default)]
pub(crate) struct FrameTimes(VecDeque<f64>);

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Rates {
    pub(crate) fps: Option<f64>,
    /// The rate that 99 % of the frames of the last minute reach.
    pub(crate) low: Option<f64>,
    /// The slowest frame in each slice of the last ten seconds, oldest first.
    pub(crate) graph: Vec<Option<f64>>,
}

impl FrameTimes {
    pub(crate) fn add(&mut self, time: f64) { self.0.push_back(time); }
    pub(super) fn clear(&mut self) { self.0.clear(); }

    pub(crate) fn read(&mut self, now: f64) -> Rates {
        while self.0.front().is_some_and(|time| *time < now - KEPT) { self.0.pop_front(); }
        let times = self.0.make_contiguous();
        let Some(newest) = times.last().copied().filter(|newest| times.len() > 1 && now - newest <= STILL) else { return Rates::default() };
        let recent = &times[times.partition_point(|time| *time < newest - 1000.0)..];
        let span = newest - recent[0];
        let fps = (span > 0.0).then(|| (recent.len() - 1) as f64 * 1000.0 / span);

        let mut graph = vec![None; SLICES];
        // Longer than a second is a loading screen, not a frame.
        let mut lengths = Vec::with_capacity(times.len());
        for pair in times.windows(2) {
            let length = pair[1] - pair[0];
            if length >= 1000.0 { continue; }
            lengths.push(length);
            let ago = ((newest - pair[1]) / SLICE) as usize;
            if ago < SLICES {
                let slice: &mut Option<f64> = &mut graph[SLICES - 1 - ago];
                *slice = Some(slice.map_or(length, |most| most.max(length)));
            }
        }
        let low = (lengths.len() >= LEAST_FOR_LOW).then(|| {
            let index = lengths.len() * 99 / 100;
            1000.0 / *lengths.select_nth_unstable_by(index, f64::total_cmp).1
        }).filter(|low| low.is_finite());
        Rates { fps, low, graph }
    }
}

/// What the script sends each second.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Report {
    /// Another number means another window.
    pub(super) window: u32,
    pub(super) now: f64,
    pub(super) times: Vec<f64>,
}

/// The number of the window, the time, and how long ago each frame came.
pub(super) fn parse(text: &str) -> Option<Report> {
    let mut parts = text.split(' ');
    let window = parts.next()?.parse().ok()?;
    let now = parts.next()?.parse::<f64>().ok().filter(|now| now.is_finite())?;
    let times = parts.map(|ago| ago.parse::<u32>().ok().map(|ago| now - f64::from(ago))).collect::<Option<_>>()?;
    Some(Report { window, now, times })
}

pub(super) struct FrameCounter {
    bus: gio::DBusConnection,
    object: RefCell<Option<gio::RegistrationId>>,
    _script: Script,
}

impl FrameCounter {
    /// `available` tells whether KWin is there to count, and `show` is called
    /// about once a second.
    pub(super) fn start(bus: &gio::DBusConnection, available: impl Fn(bool) + 'static, show: impl Fn(&Report) + 'static) -> Result<Self, String> {
        let node = gio::DBusNodeInfo::for_xml(INTERFACE).map_err(|error| error.to_string())?;
        let interface = node.interfaces().first().ok_or("no interface")?;
        let object = bus.register_object(PATH, interface).method_call(move |_, _, _, _, _, parameters, invocation| {
            if let Some(report) = parameters.child_value(0).str().and_then(parse) { show(&report); }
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
