//! Per-key keyboard lighting over HID.
//!
//! These keyboards refuse the firmware's zone calls. They speak one of two
//! protocols: the HID LampArray standard, which describes its own lamps, or
//! the protocol of HP's Primax keyboards, whose key maps are below. Both are
//! ported from Ohman (GPL-3.0-or-later).
//!
//! A keyboard that stops answering must not hold up the fans, so one thread
//! owns the device and paints the newest frame it was given.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use nix::poll::{poll, PollFd, PollFlags};
use victus_core::{KeySpot, RgbColor};

use crate::hid::{get_feature, hid_devices, open_node, set_feature, HidDevice};

/// How long a keyboard may keep its own lighting before we claim it again.
/// Nothing tells us when it goes back to it.
const CLAIM_EVERY: Duration = Duration::from_secs(2);

/// Where hidraw devices are listed and opened.
#[derive(Debug, Clone)]
pub struct HidPaths {
    pub class: PathBuf,
    pub dev: PathBuf,
}

impl Default for HidPaths {
    fn default() -> Self {
        Self { class: "/sys/class/hidraw".into(), dev: "/dev".into() }
    }
}

trait Backend: Send {
    fn keys(&self) -> Vec<KeySpot>;
    fn min_interval(&self) -> Duration;
    /// Show one colour per key. `claim` first takes the keyboard off its own
    /// lighting. Brightness 0 is dark.
    fn paint(&mut self, colors: &[RgbColor], brightness: u8, claim: bool) -> io::Result<()>;
    /// Find and open the same keyboard again after a resume or a USB reset.
    fn reopen(&mut self) -> io::Result<()>;
    /// Give the keyboard back to its own lighting.
    fn release(&mut self);
}

fn find_backend(paths: &HidPaths) -> Option<Box<dyn Backend>> {
    let devices = hid_devices(&paths.class, &paths.dev);
    for device in &devices {
        match Primax::open(paths, device) {
            Some(Ok(keyboard)) => return Some(Box::new(keyboard)),
            Some(Err(error)) => log::warn!("[keyboard-rgb] {}: {error}", device.node.display()),
            None => {}
        }
    }
    let mut best: Option<LampArray> = None;
    for device in &devices {
        match LampArray::open(paths, device) {
            Some(Ok(keyboard)) if best.as_ref().is_none_or(|best| keyboard.owner.len() > best.owner.len()) => best = Some(keyboard),
            Some(Err(error)) => log::warn!("[keyboard-rgb] {}: {error}", device.node.display()),
            _ => {}
        }
    }
    best.map(|keyboard| Box::new(keyboard) as Box<dyn Backend>)
}

fn same_device(paths: &HidPaths, old: &HidDevice) -> io::Result<HidDevice> {
    hid_devices(&paths.class, &paths.dev).into_iter()
        .find(|device| (device.vendor, device.product, device.interface, &device.collections) == (old.vendor, old.product, old.interface, &old.collections))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "the keyboard is gone"))
}

// ---------------------------------------------------------------------------
// The thread that owns the keyboard

#[derive(Default)]
struct Wanted {
    colors: Option<Vec<RgbColor>>,
    brightness: u8,
    /// Counts requests. A request is done when `done` has caught up.
    asked: u64,
    done: u64,
    stop: bool,
}

struct Shared {
    wanted: Mutex<Wanted>,
    wake: Condvar,
    keys: OnceLock<Vec<KeySpot>>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Wanted> {
        self.wanted.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ask(&self, change: impl FnOnce(&mut Wanted)) {
        let mut wanted = self.lock();
        change(&mut wanted);
        wanted.asked += 1;
        self.wake.notify_all();
    }

    /// Sleep unless the daemon stops. Returns whether it did.
    fn pause(&self, time: Duration) -> bool {
        let guard = self.lock();
        self.wake.wait_timeout_while(guard, time, |wanted| !wanted.stop)
            .unwrap_or_else(PoisonError::into_inner).0.stop
    }
}

pub struct PerKeyKeyboard {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PerKeyKeyboard {
    /// Look for a per-key keyboard, and go on looking for a while when it has
    /// not turned up yet. `wanted` says whether one is needed at all: a
    /// keyboard the firmware lights is left alone.
    pub fn start(paths: HidPaths, wanted: impl Fn() -> bool + Send + 'static) -> Arc<Self> {
        let find = move || if wanted() { find_backend(&paths) } else { None };
        let first = find();
        Self::spawn(first, move |shared| {
            for seconds in [2, 5, 15, 30] {
                if shared.pause(Duration::from_secs(seconds)) { return None; }
                if let Some(backend) = find() { return Some(backend); }
            }
            None
        })
    }

    fn spawn(first: Option<Box<dyn Backend>>, later: impl FnOnce(&Shared) -> Option<Box<dyn Backend>> + Send + 'static) -> Arc<Self> {
        let shared = Arc::new(Shared { wanted: Mutex::default(), wake: Condvar::new(), keys: OnceLock::new() });
        if let Some(backend) = &first { let _ = shared.keys.set(backend.keys()); }
        let worker = Arc::clone(&shared);
        let thread = thread::spawn(move || {
            let Some(backend) = first.or_else(|| later(&worker)) else { return };
            let _ = worker.keys.set(backend.keys());
            run(&worker, backend);
        });
        Arc::new(Self { shared, thread: Mutex::new(Some(thread)) })
    }

    /// The keys in zone order, or `None` without such a keyboard.
    pub fn keys(&self) -> Option<&[KeySpot]> {
        self.shared.keys.get().map(Vec::as_slice)
    }

    pub fn set_colors(&self, colors: Vec<RgbColor>) {
        self.shared.ask(|wanted| wanted.colors = Some(colors));
    }

    pub fn set_brightness(&self, level: u8) {
        self.shared.ask(|wanted| wanted.brightness = level);
    }

    /// Wait until the keyboard shows what was asked. False if time ran out.
    pub fn flush(&self, time: Duration) -> bool {
        let guard = self.shared.lock();
        let guard = self.shared.wake.wait_timeout_while(guard, time, |wanted| wanted.done != wanted.asked && !wanted.stop)
            .unwrap_or_else(PoisonError::into_inner).0;
        guard.done == guard.asked
    }

    /// Hand the keyboard back and end the thread.
    pub fn stop(&self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_all();
        let thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(thread) = thread { let _ = thread.join(); }
    }
}

fn run(shared: &Shared, mut backend: Box<dyn Backend>) {
    let count = backend.keys().len();
    let mut shown: Option<(Vec<RgbColor>, u8, Instant)> = None;
    let mut failures = 0_u32;
    loop {
        let guard = shared.lock();
        let guard = shared.wake.wait_while(guard, |wanted| wanted.done == wanted.asked && !wanted.stop)
            .unwrap_or_else(PoisonError::into_inner);
        drop(guard);
        if let Some((_, _, at)) = &shown {
            if shared.pause(backend.min_interval().saturating_sub(at.elapsed())) { break; }
        }
        let (colors, brightness, request) = {
            let mut wanted = shared.lock();
            if wanted.stop { break; }
            if wanted.colors.is_none() && wanted.brightness > 0 {
                // Nothing to show yet: the colours follow the brightness.
                wanted.done = wanted.asked;
                shared.wake.notify_all();
                continue;
            }
            let mut colors = wanted.colors.clone().unwrap_or_default();
            colors.resize(count, RgbColor::new(0, 0, 0));
            (colors, wanted.brightness, wanted.asked)
        };
        let age = shown.as_ref().map(|(_, _, at)| at.elapsed());
        let same = shown.as_ref().is_some_and(|(old, level, _)| *level == brightness && *old == colors);
        let result = if same && age < Some(Duration::from_secs(1)) {
            Ok(false)
        } else {
            let claim = age.is_none_or(|age| age >= CLAIM_EVERY);
            backend.paint(&colors, brightness, claim).or_else(|error| {
                // A resume or a USB reset leaves a dead handle behind.
                if failures == 0 { log::warn!("[keyboard-rgb] {error}; opening the keyboard again"); }
                backend.reopen()?;
                backend.paint(&colors, brightness, true)
            }).map(|()| true)
        };
        match result {
            Ok(sent) => {
                failures = 0;
                if sent { shown = Some((colors, brightness, Instant::now())); }
                shared.lock().done = request;
                shared.wake.notify_all();
            }
            Err(error) => {
                shown = None;
                failures += 1;
                if failures <= 3 { log::error!("[keyboard-rgb] {error}"); }
                if shared.pause(retry_delay(failures)) { break; }
            }
        }
    }
    backend.release();
}

/// A keyboard that refuses does so on purpose, so ask less and less often.
fn retry_delay(failures: u32) -> Duration {
    if failures < 3 { return Duration::from_millis(500); }
    Duration::from_secs((5_u64 << (failures - 3).min(4)).min(60))
}

// ---------------------------------------------------------------------------
// HID LampArray (HID usage tables, page 0x59)

const LAMP_ATTRIBUTES: u8 = 1;
const LAMP_REQUEST: u8 = 2;
const LAMP_RESPONSE: u8 = 3;
const LAMP_MULTI_UPDATE: u8 = 4;
const LAMP_RANGE_UPDATE: u8 = 5;
const LAMP_CONTROL: u8 = 6;
/// Lamps in one multi-update report, fixed by the standard.
const LAMPS_PER_REPORT: usize = 8;
/// Makers of the keyboards HP builds in: Darfon, Primax, Chicony, ITE. A
/// keyboard somebody plugged in can be a LampArray too.
const BUILT_IN_VENDORS: [u16; 4] = [0x0d62, 0x0461, 0x04f2, 0x048d];

trait Features: Send {
    fn set(&mut self, report: &mut [u8]) -> io::Result<()>;
    fn get(&mut self, report: &mut [u8]) -> io::Result<usize>;
}

impl Features for File {
    fn set(&mut self, report: &mut [u8]) -> io::Result<()> { set_feature(self, report) }
    fn get(&mut self, report: &mut [u8]) -> io::Result<usize> { get_feature(self, report) }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Lamp {
    /// HID keyboard usage of the key above the lamp, 0 if it did not say.
    usage: u8,
    /// Micrometres from the left and top.
    x: i32,
    y: i32,
}

struct LampArray {
    paths: HidPaths,
    device: HidDevice,
    lengths: BTreeMap<u8, usize>,
    io: Box<dyn Features>,
    interval: Duration,
    keys: Vec<KeySpot>,
    /// The key each lamp belongs to.
    owner: Vec<usize>,
    held: bool,
}

fn u16_at(report: &[u8], at: usize) -> u16 {
    report.get(at..at + 2).map_or(0, |bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn i32_at(report: &[u8], at: usize) -> i32 {
    report.get(at..at + 4).map_or(0, |bytes| i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

impl LampArray {
    /// `None` for anything that is not a built-in lighting device.
    fn open(paths: &HidPaths, device: &HidDevice) -> Option<io::Result<Self>> {
        if !BUILT_IN_VENDORS.contains(&device.vendor) { return None; }
        let lengths = device.collections.iter().find(|item| (item.usage_page, item.usage) == (0x59, 1))?.features.clone();
        Some(open_node(&device.node).and_then(|file| Self::new(paths, device, lengths, Box::new(file))))
    }

    fn new(paths: &HidPaths, device: &HidDevice, lengths: BTreeMap<u8, usize>, mut io: Box<dyn Features>) -> io::Result<Self> {
        let unsupported = |what: &str| io::Error::new(io::ErrorKind::Unsupported, what.to_owned());
        for (id, least) in [(LAMP_ATTRIBUTES, 23), (LAMP_REQUEST, 3), (LAMP_RESPONSE, 28), (LAMP_MULTI_UPDATE, 51), (LAMP_RANGE_UPDATE, 10), (LAMP_CONTROL, 2)] {
            if lengths.get(&id).is_none_or(|length| !(least..=4096).contains(length)) {
                return Err(unsupported("lighting reports of an unknown shape"));
            }
        }
        let report = |id: u8| { let mut report = vec![0_u8; lengths[&id]]; report[0] = id; report };
        let mut attributes = report(LAMP_ATTRIBUTES);
        io.get(&mut attributes)?;
        let count = usize::from(u16_at(&attributes, 1));
        if i32_at(&attributes, 15) != 1 { return Err(unsupported("lighting device is not a keyboard")); }
        if !(LAMPS_PER_REPORT..=1024).contains(&count) { return Err(unsupported("not a per-key lamp count")); }
        let mut lamps = vec![Lamp::default(); count];
        let mut programmable = false;
        for index in 0..count {
            let mut request = report(LAMP_REQUEST);
            request[1..3].copy_from_slice(&(index as u16).to_le_bytes());
            let mut answer = report(LAMP_RESPONSE);
            if io.set(&mut request).is_err() || io.get(&mut answer).is_err() { continue; }
            // Some devices answer for a lamp of their own choosing.
            let id = Some(usize::from(u16_at(&answer, 1))).filter(|id| *id < count).unwrap_or(index);
            programmable |= answer[27] != 0;
            lamps[id] = Lamp { usage: answer.get(28).copied().unwrap_or(0), x: i32_at(&answer, 3), y: i32_at(&answer, 7) };
        }
        if !programmable { return Err(unsupported("no lamp can be programmed")); }
        let (keys, owner) = lamp_keys(&lamps);
        let interval = Duration::from_micros(u64::try_from(i32_at(&attributes, 19)).unwrap_or(0))
            .clamp(Duration::from_millis(50), Duration::from_secs(1));
        log::info!("[keyboard-rgb] per-key keyboard {:04x}:{:04x}: {count} lamps, {} keys", device.vendor, device.product, keys.len());
        Ok(Self { paths: paths.clone(), device: device.clone(), lengths, io, interval, keys, owner, held: false })
    }

    fn report(&self, id: u8) -> Vec<u8> {
        let mut report = vec![0_u8; self.lengths[&id]];
        report[0] = id;
        report
    }

    fn control(&mut self, own_lighting: bool) -> io::Result<()> {
        let mut report = self.report(LAMP_CONTROL);
        report[1] = u8::from(own_lighting);
        self.io.set(&mut report)
    }
}

impl Backend for LampArray {
    fn keys(&self) -> Vec<KeySpot> { self.keys.clone() }
    fn min_interval(&self) -> Duration { self.interval }

    fn paint(&mut self, colors: &[RgbColor], brightness: u8, claim: bool) -> io::Result<()> {
        if claim || !self.held {
            self.control(false)?;
            self.held = true;
        }
        let count = self.owner.len();
        if brightness == 0 {
            let mut report = self.report(LAMP_RANGE_UPDATE);
            report[1] = 1;
            report[4..6].copy_from_slice(&((count - 1) as u16).to_le_bytes());
            return self.io.set(&mut report);
        }
        for start in (0..count).step_by(LAMPS_PER_REPORT) {
            let end = (start + LAMPS_PER_REPORT).min(count);
            let mut report = self.report(LAMP_MULTI_UPDATE);
            report[1] = (end - start) as u8;
            // Only the last report shows the frame, so it appears at once.
            report[2] = u8::from(end == count);
            for (slot, lamp) in (start..end).enumerate() {
                let color = colors.get(self.owner[lamp]).copied().unwrap_or(RgbColor::new(0, 0, 0));
                report[3 + slot * 2..5 + slot * 2].copy_from_slice(&(lamp as u16).to_le_bytes());
                let at = 3 + LAMPS_PER_REPORT * 2 + slot * 4;
                report[at..at + 4].copy_from_slice(&[color.red, color.green, color.blue, brightness]);
            }
            self.io.set(&mut report)?;
        }
        Ok(())
    }

    fn reopen(&mut self) -> io::Result<()> {
        self.held = false;
        let device = same_device(&self.paths, &self.device)?;
        self.io = Box::new(open_node(&device.node)?);
        self.device = device;
        Ok(())
    }

    fn release(&mut self) {
        if self.held {
            let _ = self.control(true);
            self.held = false;
        }
    }
}

/// Group lamps into keys and lay the keys out where the lamps are. Several
/// lamps may light one key. A lamp that names no key belongs to the key next
/// to it, or is a key of its own (Fn has no usage).
fn lamp_keys(lamps: &[Lamp]) -> (Vec<KeySpot>, Vec<usize>) {
    struct Group { usage: u8, lamps: Vec<usize>, x: f64, y: f64, span: f64 }
    // Usages 0 to 3 are "none" and error codes.
    let named = |lamp: &Lamp| lamp.usage > 3;
    let distance = |a: &Lamp, b: &Lamp| ((f64::from(a.x) - f64::from(b.x)).abs(), (f64::from(a.y) - f64::from(b.y)).abs());
    let mut gaps: Vec<f64> = lamps.iter().filter(|lamp| named(lamp)).filter_map(|lamp| {
        lamps.iter().filter(|other| named(other) && other.usage != lamp.usage)
            .map(|other| distance(lamp, other))
            .filter(|(dx, dy)| *dy < 5000.0 && *dx > 5000.0)
            .map(|(dx, _)| dx).min_by(f64::total_cmp)
    }).collect();
    gaps.sort_by(f64::total_cmp);
    let pitch = gaps.get(gaps.len() / 2).copied().unwrap_or(19_000.0);

    let mut groups: Vec<Group> = Vec::new();
    let mut following = Vec::new();
    for (index, lamp) in lamps.iter().enumerate() {
        if named(lamp) {
            if let Some(group) = groups.iter_mut().find(|group| group.usage == lamp.usage) {
                group.lamps.push(index);
                continue;
            }
        } else {
            let near = lamps.iter().enumerate().filter(|(_, other)| named(other))
                .map(|(other, lamp_b)| (other, distance(lamp, lamp_b)))
                .filter(|(_, (dx, dy))| *dx < pitch * 0.6 && *dy < pitch * 0.4)
                .min_by(|a, b| a.1.0.total_cmp(&b.1.0));
            if let Some((other, _)) = near {
                following.push((index, other));
                continue;
            }
        }
        groups.push(Group { usage: if named(lamp) { lamp.usage } else { 0 }, lamps: vec![index], x: 0.0, y: 0.0, span: 0.0 });
    }
    for group in &mut groups {
        let xs = group.lamps.iter().map(|index| f64::from(lamps[*index].x) / pitch);
        let low = xs.clone().fold(f64::MAX, f64::min);
        let high = xs.fold(f64::MIN, f64::max);
        group.x = f64::midpoint(low, high);
        group.span = high - low;
        group.y = group.lamps.iter().map(|index| f64::from(lamps[*index].y) / pitch).sum::<f64>() / group.lamps.len() as f64;
    }
    // Reading order: rows from the top, keys from the left.
    groups.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut rows: Vec<Vec<Group>> = Vec::new();
    for group in groups {
        match rows.last_mut() {
            Some(row) if group.y - row[0].y < 0.4 => row.push(group),
            _ => rows.push(vec![group]),
        }
    }
    let mut keys = Vec::new();
    let mut owner = vec![0; lamps.len()];
    for row in &mut rows {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        let first = keys.len();
        for group in row.iter() {
            for lamp in &group.lamps { owner[*lamp] = keys.len(); }
            let width = usage_width(group.usage).max(group.span + 0.8);
            keys.push(KeySpot { label: usage_label(group.usage), x: group.x - width / 2.0, y: group.y, w: width, h: 1.0 });
        }
        for index in first + 1..keys.len() {
            let (left, right) = keys.split_at_mut(index);
            let (a, b) = (&mut left[index - 1], &mut right[0]);
            if a.x + a.w <= b.x { continue; }
            let end = b.x + b.w;
            // The wide key's nominal size gives way, not its neighbour's.
            let edge = if (a.w - b.w).abs() < 0.01 { f64::midpoint(a.x + a.w, b.x) } else if a.w > b.w { b.x } else { a.x + a.w };
            a.w = (edge - a.x).max(0.3);
            b.x = edge.max(a.x + a.w);
            b.w = (end - b.x).max(0.3);
        }
    }
    for (lamp, leader) in following { owner[lamp] = owner[leader]; }
    // Half-height keys, such as up and down on small boards.
    let heights: Vec<f64> = keys.iter().map(|key| {
        keys.iter().filter(|other| (key.x + key.w).min(other.x + other.w) - key.x.max(other.x) > 0.2)
            .map(|other| (key.y - other.y).abs()).filter(|dy| *dy > 0.3).fold(1.0, f64::min)
    }).collect();
    let left = keys.iter().map(|key| key.x).fold(f64::MAX, f64::min);
    let top = keys.iter().map(|key| key.y).fold(f64::MAX, f64::min);
    for (key, height) in keys.iter_mut().zip(heights) {
        key.x -= left;
        key.y -= top;
        key.h = height;
    }
    // Without usable positions every key still gets a place to click on.
    if keys.iter().any(|key| key.x + key.w > 40.0 || key.y > 12.0) || rows.len() == 1 {
        for (index, key) in keys.iter_mut().enumerate() {
            (key.x, key.y, key.w, key.h) = ((index % 16) as f64, (index / 16) as f64, 1.0, 1.0);
        }
    }
    (keys, owner)
}

fn usage_width(usage: u8) -> f64 {
    match usage {
        0x2a | 0x62 => 2.0,
        0x2b | 0x31 => 1.5,
        0x39 => 1.75,
        0x28 | 0xe1 => 2.25,
        0xe5 => 2.75,
        0x2c => 5.0,
        _ => 1.0,
    }
}

/// US names for the keyboard page of the HID usage tables.
fn usage_label(usage: u8) -> String {
    const NAMED: &[(u8, &str)] = &[
        (0x28, "Enter"), (0x29, "Esc"), (0x2a, "⌫"), (0x2b, "Tab"), (0x2d, "-"), (0x2e, "="), (0x2f, "["), (0x30, "]"),
        (0x31, "\\"), (0x32, "#"), (0x33, ";"), (0x34, "'"), (0x35, "`"), (0x36, ","), (0x37, "."), (0x38, "/"), (0x39, "Caps"),
        (0x46, "PrtSc"), (0x47, "ScrLk"), (0x48, "Pause"), (0x49, "Ins"), (0x4a, "Home"), (0x4b, "PgUp"), (0x4c, "Del"),
        (0x4d, "End"), (0x4e, "PgDn"), (0x4f, "→"), (0x50, "←"), (0x51, "↓"), (0x52, "↑"), (0x53, "Num"), (0x54, "/"),
        (0x55, "*"), (0x56, "-"), (0x57, "+"), (0x58, "Enter"), (0x63, "."), (0x64, "<>"), (0x65, "Menu"), (0x66, "Pwr"),
        (0xe0, "Ctrl"), (0xe1, "Shift"), (0xe2, "Alt"), (0xe3, "Win"), (0xe4, "Ctrl"), (0xe5, "Shift"), (0xe6, "Alt"), (0xe7, "Win"),
    ];
    match usage {
        0x04..=0x1d => char::from(b'A' + usage - 0x04).to_string(),
        0x1e..=0x26 => (usage - 0x1d).to_string(),
        0x59..=0x61 => (usage - 0x58).to_string(),
        0x27 | 0x62 => "0".to_owned(),
        0x3a..=0x45 => format!("F{}", usage - 0x39),
        _ => NAMED.iter().find(|(id, _)| *id == usage).map_or_else(String::new, |(_, label)| (*label).to_owned()),
    }
}

// ---------------------------------------------------------------------------
// HP's Primax keyboards: OMEN 16, OMEN 17 and Transcend 16, 2021 to 2024

const PRIMAX: u16 = 0x0461;
const PRIMAX_REPORT: usize = 65;
const PRIMAX_LEDS_PER_PAGE: usize = 60;
const PRIMAX_TIMEOUT: Duration = Duration::from_secs(1);

/// The only commands this file can send. The keyboard has others that write its
/// flash (0x0a) or enter factory and firmware update modes (0x10).
#[derive(Debug, Clone, Copy)]
enum PrimaxCommand {
    DeviceInfo,
    LightingOn,
    /// One page of one colour channel, 0 to 2 for red, green and blue.
    Leds { channel: u8, page: u8 },
}

impl PrimaxCommand {
    fn bytes(self) -> [u8; 4] {
        match self {
            Self::DeviceInfo => [0x80, 0x01, 0, 0],
            Self::LightingOn => [0x09, 0x00, 1, 0],
            Self::Leds { channel, page } => [0x05 + channel.min(2), page.min(2), 0, 0],
        }
    }
}

struct PrimaxKey {
    spot: KeySpot,
    leds: Vec<usize>,
}

struct Primax {
    paths: HidPaths,
    device: HidDevice,
    io: File,
    keys: Vec<PrimaxKey>,
}

impl Primax {
    /// `None` for anything that is not one of these keyboards' lighting interface.
    fn open(paths: &HidPaths, device: &HidDevice) -> Option<io::Result<Self>> {
        let table = primax_table(device.product).filter(|_| device.vendor == PRIMAX && device.interface == Some(2))?;
        device.collections.iter().find(|item| (item.input_len, item.output_len) == (PRIMAX_REPORT, PRIMAX_REPORT))?;
        Some(open_node(&device.node).and_then(|file| Self::new(paths, device, table, file)))
    }

    fn new(paths: &HidPaths, device: &HidDevice, table: &[&str], io: File) -> io::Result<Self> {
        let mut keyboard = Self { paths: paths.clone(), device: device.clone(), io, keys: primax_keys(table) };
        let info = keyboard.exchange(PrimaxCommand::DeviceInfo, &[])?;
        if info[4..6] == [0xec, 0xfa] || info[8] != 1 {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "the device does not answer as a keyboard"));
        }
        log::info!("[keyboard-rgb] per-key keyboard {:04x}:{:04x}: {} keys", device.vendor, device.product, keyboard.keys.len());
        Ok(keyboard)
    }

    /// Send one packet and wait for its answer: 64 bytes, without the report id.
    fn exchange(&mut self, command: PrimaxCommand, payload: &[u8]) -> io::Result<[u8; 64]> {
        let header = command.bytes();
        let mut packet = [0_u8; PRIMAX_REPORT];
        packet[1..5].copy_from_slice(&header);
        packet[5..5 + payload.len()].copy_from_slice(payload);
        if self.io.write(&packet)? != packet.len() { return Err(io::Error::other("the keyboard took part of a packet")); }
        let deadline = Instant::now() + PRIMAX_TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, format!("no answer to command {:#04x}", header[0])));
            }
            let mut ready = [PollFd::new(self.io.as_fd(), PollFlags::POLLIN)];
            match poll(&mut ready, left.as_millis().clamp(1, 1000) as u16) {
                Ok(0) | Err(nix::errno::Errno::EINTR) => continue,
                Ok(_) => {}
                Err(error) => return Err(error.into()),
            }
            if !ready[0].revents().is_some_and(|events| events.contains(PollFlags::POLLIN)) {
                return Err(io::Error::new(io::ErrorKind::NotConnected, "the keyboard went away"));
            }
            let mut buffer = [0_u8; PRIMAX_REPORT];
            let count = match self.io.read(&mut buffer) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::NotConnected, "the keyboard went away")),
                Ok(count) => count,
                Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => continue,
                Err(error) => return Err(error),
            };
            let start = usize::from(self.device.numbered);
            if count < start + 6 { continue; }
            let mut answer = [0_u8; 64];
            answer[..count - start].copy_from_slice(&buffer[start..count]);
            // EC BD is a key event. Anything else is a late answer.
            if answer[4..6] != [0xec, 0xbd] && answer[..2] == header[..2] { return Ok(answer); }
        }
    }

    fn set(&mut self, command: PrimaxCommand, payload: &[u8]) -> io::Result<()> {
        let answer = self.exchange(command, payload)?;
        if answer[4..6] == [0xec, 0xac] { return Ok(()); }
        Err(io::Error::other(format!("the keyboard refused {command:?}")))
    }
}

impl Backend for Primax {
    fn keys(&self) -> Vec<KeySpot> { self.keys.iter().map(|key| key.spot.clone()).collect() }
    /// A frame is nine packets, each with an answer.
    fn min_interval(&self) -> Duration { Duration::from_millis(100) }

    fn paint(&mut self, colors: &[RgbColor], brightness: u8, claim: bool) -> io::Result<()> {
        let mut channels = [[0_u8; PRIMAX_LEDS_PER_PAGE * 3]; 3];
        let scale = |value: u8| (u16::from(value) * u16::from(brightness) / 255) as u8;
        for (key, color) in self.keys.iter().zip(colors) {
            for led in &key.leds {
                channels[0][*led] = scale(color.red);
                channels[1][*led] = scale(color.green);
                channels[2][*led] = scale(color.blue);
            }
        }
        if claim && brightness > 0 { self.set(PrimaxCommand::LightingOn, &[1])?; }
        for (channel, leds) in (0_u8..).zip(&channels) {
            for (page, leds) in (0_u8..).zip(leds.chunks(PRIMAX_LEDS_PER_PAGE)) {
                self.set(PrimaxCommand::Leds { channel, page }, leds)?;
            }
        }
        Ok(())
    }

    fn reopen(&mut self) -> io::Result<()> {
        let device = same_device(&self.paths, &self.device)?;
        self.io = open_node(&device.node)?;
        self.device = device;
        Ok(())
    }

    /// The keyboard keeps its last frame until a restart loads its own again.
    fn release(&mut self) {}
}

fn primax_table(product: u16) -> Option<&'static [&'static str]> {
    match product {
        0x4e9a => Some(CYBUG_KEYS),
        0x4e9b | 0x4f03 | 0x4f11 | 0x4f1e => Some(RALPH_KEYS),
        _ => None,
    }
}

/// Entries read "name usage leds @x,y,width". LEDs are a list with ranges, and
/// positions are pixels in HP's drawing. LEDs that no key names stay dark, as
/// in HP's software.
fn primax_keys(table: &[&str]) -> Vec<PrimaxKey> {
    let parsed: Vec<(String, Vec<usize>, [f64; 3])> = table.iter().filter_map(|entry| {
        let mut parts = entry.split(' ');
        let (name, usage) = (parts.next()?, u8::from_str_radix(parts.next()?, 16).ok()?);
        let mut leds = Vec::new();
        for range in parts.next()?.split(',') {
            let (first, last) = range.split_once('-').unwrap_or((range, range));
            leds.extend(first.parse::<usize>().ok()?..=last.parse().ok()?);
        }
        leds.retain(|led| *led < PRIMAX_LEDS_PER_PAGE * 3);
        let mut place = parts.next()?.strip_prefix('@')?.split(',').map(|value| value.parse().ok());
        let label = match (usage, name) {
            (0, "FnL") => "Fn".to_owned(),
            // The key left of right Ctrl on ISO boards.
            (0, "FnR") => "<>".to_owned(),
            (0, "Omen") => "◆".to_owned(),
            (0, "NumPad") => "Num".to_owned(),
            (0, name) => name.to_owned(),
            (usage, _) => usage_label(usage),
        };
        Some((label, leds, [place.next()??, place.next()??, place.next()??]))
    }).collect();
    let column = |label: &str| parsed.iter().find(|key| key.0 == label).map_or((0.0, 0.0), |key| (key.2[0], key.2[2]));
    let ((q, width), (w, _)) = (column("Q"), column("W"));
    let pitch = (w - q).max(1.0);
    let left = parsed.iter().map(|key| key.2[0]).fold(f64::MAX, f64::min);
    let mut rows: Vec<f64> = parsed.iter().map(|key| key.2[1]).collect();
    rows.dedup();
    parsed.into_iter().map(|(label, leds, [x, y, w])| PrimaxKey {
        spot: KeySpot {
            label,
            x: (x - left) / pitch,
            y: rows.iter().position(|row| *row == y).unwrap_or(0) as f64,
            w: (w + pitch - width) / pitch,
            h: 1.0,
        },
        leds,
    }).collect()
}

/// A sample layout for previews without a keyboard.
pub fn sample_keys() -> Vec<KeySpot> {
    primax_keys(RALPH_KEYS).into_iter().map(|key| key.spot).collect()
}

// Key maps from HP's own data for these keyboards, by way of Ohman. The first
// is confirmed on an OMEN 17 (board 8BAD).
const CYBUG_KEYS: &[&str] = &[
    "P1 00 0,6 @352,125,24", "Esc 29 1,7 @386,125,24", "F1 3A 2,8 @412,125,24", "F2 3B 3,9 @438,125,24",
    "F3 3C 4,10 @464,125,24", "F4 3D 5,11 @490,125,24", "F5 3E 60,66 @516,125,24", "F6 3F 61,67 @542,125,24",
    "F7 40 62,68 @568,125,24", "F8 41 63,69 @594,125,24", "F9 42 64,70 @620,125,24", "F10 43 65,71 @646,125,24",
    "F11 44 120,126 @672,125,24", "F12 45 121,127 @698,125,24", "Power 66 122,128 @724,125,24", "Del 4C 123,129 @750,125,24",
    "Omen 00 124,130 @782,125,24", "NumPad 00 125,131 @808,125,24", "PrtSc 46 137,143 @834,125,24",
    "P2 00 12 @352,147,24", "Tilde 35 13 @386,147,24", "1 1E 14 @412,147,25", "2 1F 15 @439,147,25",
    "3 20 16 @466,147,25", "4 21 17 @493,147,25", "5 22 72 @520,147,25", "6 23 73 @547,147,25",
    "7 24 74 @574,147,25", "8 25 75 @601,147,25", "9 26 76 @628,147,25", "0 27 77 @655,147,25",
    "Hyphen 2D 132 @682,147,25", "Equal 2E 133 @709,147,25", "Back 2A 134-136 @736,147,38", "Ins 49 150 @782,147,24",
    "Home 4A 151 @808,147,24", "PageUp 4B 152 @834,147,24",
    "P3 00 18 @352,174,24", "Tab 2B 19,25,31 @386,174,37", "Q 14 20 @425,174,25", "W 1A 21 @452,174,25",
    "E 08 22 @479,174,25", "R 15 23 @506,174,25", "T 17 78 @533,174,25", "Y 1C 79 @560,174,25",
    "U 18 80 @587,174,25", "I 0C 81 @614,174,25", "O 12 82 @641,174,25", "P 13 83 @668,174,25",
    "BracketL 2F 138 @695,174,25", "BracketR 30 139 @722,174,25", "Backslash 31 140 @749,174,25", "Pause 48 153 @782,174,24",
    "End 4D 154 @808,174,24", "PageDn 4E 155 @834,174,24",
    "P4 00 24 @352,201,24", "Caps 39 26,27 @386,201,44", "A 04 28 @432,201,25", "S 16 29 @459,201,25",
    "D 07 35 @486,201,25", "F 09 84 @513,201,25", "G 0A 85 @540,201,25", "H 0B 86 @567,201,25",
    "J 0D 87 @594,201,25", "K 0E 88 @621,201,25", "L 0F 89 @648,201,25", "Semicolon 33 144 @675,201,25",
    "Quote 34 145 @702,201,25", "Enter 28 146-148 @729,201,44",
    "P5 00 30 @352,228,24", "ShiftL E1 36-38 @386,228,57", "Z 1D 32 @445,228,25", "X 1B 33 @472,228,25",
    "C 06 34 @499,228,25", "V 19 90 @526,228,25", "B 05 91 @553,228,25", "N 11 92 @580,228,25",
    "M 10 93 @607,228,25", "Comma 36 94 @634,228,25", "Dot 37 95 @661,228,25", "Slash 38 156 @688,228,25",
    "ShiftR E5 157-159 @715,228,58", "Up 52 160 @807,228,24",
    "P6 00 42 @352,255,24", "CtrlL E0 43 @386,255,24", "FnL 00 44 @412,255,25", "Win E3 45 @439,255,25",
    "AltL E2 46 @466,255,25", "Space 2C 96-100 @493,255,172", "AltR E6 101 @667,255,25", "Menu 65 107 @694,255,25",
    "FnR 00 163 @721,255,25", "CtrlR E4 164 @748,255,25", "Left 50 165 @781,255,24", "Down 51 166 @807,255,24",
    "Right 4F 167 @833,255,24",
];

/// Ralph, and the later boards that ship the same map. Not confirmed on hardware.
const RALPH_KEYS: &[&str] = &[
    "Esc 29 0,6 @352,125,25", "F1 3A 1,7 @380,125,25", "F2 3B 2,8 @408,125,25", "F3 3C 3,9 @436,125,25",
    "F4 3D 4,10 @464,125,25", "F5 3E 5,11 @492,125,25", "F6 3F 60,66 @520,125,25", "F7 40 61,67 @548,125,25",
    "F8 41 62,68 @576,125,25", "F9 42 63,69 @604,125,25", "F10 43 64,70 @632,125,25", "F11 44 65,71 @660,125,25",
    "F12 45 120,126 @688,125,25", "Power 66 121,127 @716,125,25", "Del 4C 122,128 @744,125,25", "Omen 00 123,129 @777,125,25",
    "NumPad 00 124,130 @805,125,25", "PrtSc 46 125,131 @833,125,25",
    "Tilde 35 12,18 @352,149,19", "1 1E 13 @374,149,26", "2 1F 14 @403,149,26", "3 20 15 @432,149,26",
    "4 21 16 @461,149,26", "5 22 17 @490,149,26", "6 23 72 @519,149,26", "7 24 73 @548,149,26",
    "8 25 74 @577,149,26", "9 26 75 @606,149,26", "0 27 76 @635,149,26", "Hyphen 2D 77 @664,149,26",
    "Equal 2E 132 @693,149,26", "Back 2A 133-135 @722,149,47", "Ins 49 138,139 @777,149,25", "Home 4A 140,141 @805,149,25",
    "PageUp 4B 142,143 @833,149,25",
    "Tab 2B 24,25 @352,178,34", "Q 14 19 @389,178,26", "W 1A 20 @418,178,26", "E 08 21 @447,178,26",
    "R 15 22 @476,178,26", "T 17 23 @505,178,26", "Y 1C 78 @534,178,26", "U 18 79 @563,178,26",
    "I 0C 80 @592,178,26", "O 12 81 @621,178,26", "P 13 82 @650,178,26", "BracketL 2F 83 @679,178,26",
    "BracketR 30 150 @708,178,26", "Backslash 31 136,137 @737,178,32", "Pause 48 144,145 @777,178,25", "End 4D 146,147 @805,178,25",
    "PageDn 4E 148,149 @833,178,25",
    "Caps 39 30-32 @352,207,41", "A 04 26 @396,207,26", "S 16 27 @425,207,26", "D 07 28 @454,207,26",
    "F 09 29 @483,207,26", "G 0A 84 @512,207,26", "H 0B 85 @541,207,26", "J 0D 86 @570,207,26",
    "K 0E 87 @599,207,26", "L 0F 88 @628,207,26", "Semicolon 33 89 @657,207,26", "Quote 34 151 @686,207,26",
    "Enter 28 152-154 @715,207,54",
    "ShiftL E1 36-38 @352,236,55", "Z 1D 33 @410,236,26", "X 1B 34 @439,236,26", "C 06 35 @468,236,26",
    "V 19 41 @497,236,26", "B 05 90 @526,236,26", "N 11 91 @555,236,26", "M 10 92 @584,236,26",
    "Comma 36 93 @613,236,26", "Dot 37 94 @642,236,26", "Slash 38 95 @671,236,26", "ShiftR E5 156-158 @700,236,69",
    "Up 52 159 @805,236,25",
    "CtrlL E0 42 @352,265,26", "FnL 00 43 @381,265,26", "Win E3 44 @410,265,26", "AltL E2 45 @439,265,26",
    "Space 2C 96-101 @468,265,185", "AltR E6 102 @656,265,26", "Menu 65 103 @685,265,26", "FnR 00 162 @714,265,26",
    "CtrlR E4 163 @743,265,26", "Left 50 164 @777,265,25", "Down 51 165 @805,265,25", "Right 4F 166 @833,265,25",
];

#[cfg(test)]
#[path = "../../../tests/rust/victus-hw/perkey.rs"]
mod tests;
