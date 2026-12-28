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
/// Longer is a loading screen, not a frame.
const LONGEST: f64 = 1000.0;
/// One percent of fewer frames would rest on a handful of them.
const LEAST_FOR_LOW: usize = 500;
/// Each slice of the graph is a tenth of a second.
pub(super) const SLICES: usize = 100;
const SLICE: f64 = 100.0;

/// A minute at 600 FPS. Of a faster game, only the newest frames are kept.
const MOST: usize = 36_000;
/// Frame lengths are counted in steps of a fiftieth of a millisecond.
const STEPS: f64 = 50.0;

/// When the last frames came, in milliseconds. Each length is counted when its
/// frame comes, and taken back when the frame is too old, so that reading does
/// not go through the whole minute.
pub(crate) struct FrameTimes {
    times: VecDeque<f64>,
    counts: Vec<u32>,
    lengths: usize,
}

impl Default for FrameTimes {
    fn default() -> Self { Self { times: VecDeque::new(), counts: vec![0; step(LONGEST) + 1], lengths: 0 } }
}

fn step(length: f64) -> usize { (length * STEPS).round() as usize }

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Rates {
    pub(crate) fps: Option<f64>,
    /// The rate that 99 % of the frames of the last minute reach.
    pub(crate) low: Option<f64>,
    /// The slowest frame in each slice of the last ten seconds, oldest first.
    pub(crate) graph: Vec<Option<f64>>,
}

impl FrameTimes {
    pub(crate) fn add(&mut self, time: f64) {
        if self.times.len() == MOST { self.drop_oldest(); }
        if let Some(step) = self.times.back().and_then(|before| counted(*before, time)) {
            self.counts[step] += 1;
            self.lengths += 1;
        }
        self.times.push_back(time);
    }

    pub(super) fn clear(&mut self) {
        self.times.clear();
        self.counts.fill(0);
        self.lengths = 0;
    }

    fn drop_oldest(&mut self) {
        let oldest = self.times.pop_front();
        if let Some(step) = oldest.zip(self.times.front()).and_then(|(before, time)| counted(before, *time)) {
            self.counts[step] -= 1;
            self.lengths -= 1;
        }
    }

    /// The length that 99 % of the frames do not exceed.
    fn slow(&self) -> Option<f64> {
        if self.lengths < LEAST_FOR_LOW { return None; }
        let mut left = self.lengths - self.lengths * 99 / 100;
        let step = self.counts.iter().rposition(|count| {
            left = left.saturating_sub(*count as usize);
            left == 0
        })?;
        (step > 0).then(|| step as f64 / STEPS)
    }

    pub(crate) fn read(&mut self, now: f64) -> Rates {
        while self.times.front().is_some_and(|time| *time < now - KEPT) { self.drop_oldest(); }
        let times = &self.times;
        let Some(newest) = times.back().copied().filter(|newest| times.len() > 1 && now - newest <= STILL) else { return Rates::default() };
        let recent = times.iter().rev().take_while(|time| **time >= newest - 1000.0);
        let (count, first) = recent.fold((0_u32, newest), |(count, _), time| (count + 1, *time));
        let span = newest - first;
        let fps = (span > 0.0).then(|| f64::from(count - 1) * 1000.0 / span);

        let mut graph = vec![None; SLICES];
        for (time, before) in times.iter().rev().zip(times.iter().rev().skip(1)) {
            let ago = ((newest - time) / SLICE) as usize;
            if ago >= SLICES { break; }
            let length = time - before;
            if length >= LONGEST { continue; }
            let slice: &mut Option<f64> = &mut graph[SLICES - 1 - ago];
            *slice = Some(slice.map_or(length, |most| most.max(length)));
        }
        Rates { fps, low: self.slow().map(|length| 1000.0 / length), graph }
    }
}

/// Where the length between two frames is counted, if it is.
fn counted(before: f64, time: f64) -> Option<usize> {
    let length = time - before;
    (0.0..LONGEST).contains(&length).then(|| step(length))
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
