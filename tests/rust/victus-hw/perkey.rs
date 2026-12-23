use super::*;
use std::collections::HashSet;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, Ordering};

use nix::sys::socket::{socketpair, AddressFamily, SockFlag, SockType};

const RED: RgbColor = RgbColor::new(200, 100, 50);

fn nowhere() -> HidPaths {
    HidPaths { class: "/nonexistent/class".into(), dev: "/nonexistent/dev".into() }
}

fn device(vendor: u16, product: u16) -> HidDevice {
    HidDevice { node: "/nonexistent/dev/hidraw0".into(), vendor, product, interface: Some(2), numbered: false, collections: Vec::new() }
}

// --- key maps ---------------------------------------------------------------

#[test]
fn every_primax_key_has_its_own_leds_and_place() {
    for (table, count, slots) in [(CYBUG_KEYS, 96, 168), (RALPH_KEYS, 90, 167)] {
        let keys = primax_keys(table);
        assert_eq!((keys.len(), table.len()), (count, count));
        let mut seen = HashSet::new();
        for key in &keys {
            assert!(!key.leds.is_empty(), "{}", key.spot.label);
            assert!(!key.spot.label.is_empty() || key.leds.len() > 4, "only the space bar has no label");
            for led in &key.leds { assert!(*led < slots && seen.insert(*led), "led {led}"); }
        }
        no_overlap(&keys.iter().map(|key| key.spot.clone()).collect::<Vec<_>>());
        for label in ["Q", "Esc", "F12", "Enter", "Shift", "↑", "Fn"] {
            assert!(keys.iter().any(|key| key.spot.label == label), "{label}");
        }
    }
    assert!(primax_table(0x4e9a).is_some() && primax_table(0x4f1e).is_some() && primax_table(0x1234).is_none());
}

fn no_overlap(keys: &[KeySpot]) {
    for (index, a) in keys.iter().enumerate() {
        for b in &keys[index + 1..] {
            let x = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
            let y = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
            assert!(x < 0.03 || y < 0.03, "{a:?} overlaps {b:?}");
        }
    }
}

#[test]
fn only_harmless_primax_commands_exist() {
    let mut sent = vec![PrimaxCommand::DeviceInfo.bytes(), PrimaxCommand::LightingOn.bytes()];
    for channel in 0..=u8::MAX { for page in 0..=u8::MAX { sent.push(PrimaxCommand::Leds { channel, page }.bytes()); } }
    assert!(sent.iter().all(|bytes| matches!((bytes[0], bytes[1]), (0x80, 1) | (0x09, 0) | (0x05..=0x07, 0..=2))));
}

// --- Primax -----------------------------------------------------------------

/// A keyboard on the other end of a socket that keeps packet borders.
fn primax_device(refuse: u8) -> (File, JoinHandle<Vec<[u8; 65]>>) {
    let (ours, theirs) = socketpair(AddressFamily::Unix, SockType::SeqPacket, None, SockFlag::SOCK_CLOEXEC).unwrap();
    let (ours, mut theirs): (OwnedFd, File) = (ours, theirs.into());
    let thread = thread::spawn(move || {
        let mut packets = Vec::new();
        let mut packet = [0_u8; 65];
        while let Ok(65) = theirs.read(&mut packet) {
            packets.push(packet);
            let mut answer = [0_u8; 64];
            // A key press and an answer to something else arrive first.
            answer[4..6].copy_from_slice(&[0xec, 0xbd]);
            theirs.write_all(&answer).unwrap();
            answer[..2].copy_from_slice(&[0x83, 0]);
            theirs.write_all(&answer).unwrap();
            answer[..2].copy_from_slice(&packet[1..3]);
            answer[4..6].copy_from_slice(&[0xec, if packet[1] == refuse { 0xfa } else { 0xac }]);
            if packet[1] == 0x80 { answer[8] = 1; }
            theirs.write_all(&answer).unwrap();
        }
        packets
    });
    (ours.into(), thread)
}

#[test]
fn primax_frames_put_each_colour_on_the_keys_leds() {
    let (io, thread) = primax_device(0);
    let mut keyboard = Primax::new(&nowhere(), &device(PRIMAX, 0x4e9a), CYBUG_KEYS, io).unwrap();
    let mut colors = vec![RgbColor::new(0, 0, 0); 96];
    let enter = keyboard.keys.iter().position(|key| key.spot.label == "Enter").unwrap();
    colors[enter] = RED;
    keyboard.paint(&colors, 255, true).unwrap();
    keyboard.paint(&colors, 128, false).unwrap();
    keyboard.paint(&colors, 0, true).unwrap();
    drop(keyboard);
    let packets = thread.join().unwrap();
    // Handshake, lighting on with nine pages, nine pages, nine dark pages.
    assert_eq!(packets.len(), 1 + 10 + 9 + 9);
    assert_eq!(packets[0][..5], [0, 0x80, 1, 0, 0]);
    assert_eq!(packets[1][..6], [0, 0x09, 0, 1, 0, 1]);
    let order: Vec<_> = packets[2..11].iter().map(|packet| (packet[1], packet[2])).collect();
    assert_eq!(order, [(5, 0), (5, 1), (5, 2), (6, 0), (6, 1), (6, 2), (7, 0), (7, 1), (7, 2)]);
    // Enter is LEDs 146 to 148: third page, places 26 to 28.
    let lit = |packet: &[u8; 65]| packet[5..].iter().enumerate().filter(|(_, value)| **value != 0).map(|(led, value)| (led, *value)).collect::<Vec<_>>();
    assert!(lit(&packets[2]).is_empty() && lit(&packets[3]).is_empty());
    assert_eq!(lit(&packets[4]), [(26, 200), (27, 200), (28, 200)]);
    assert_eq!(lit(&packets[7]), [(26, 100), (27, 100), (28, 100)]);
    assert_eq!(lit(&packets[13]), [(26, 100), (27, 100), (28, 100)]);
    assert!(packets[20..].iter().all(|packet| lit(packet).is_empty()));
}

#[test]
fn a_refusal_or_a_dead_keyboard_is_an_error() {
    let (io, thread) = primax_device(6);
    let mut keyboard = Primax::new(&nowhere(), &device(PRIMAX, 0x4e9b), RALPH_KEYS, io).unwrap();
    assert!(keyboard.paint(&[RED], 255, true).unwrap_err().to_string().contains("refused"));
    drop(keyboard);
    thread.join().unwrap();

    let (ours, theirs) = socketpair(AddressFamily::Unix, SockType::SeqPacket, None, SockFlag::SOCK_CLOEXEC).unwrap();
    let started = Instant::now();
    let silent = Primax::new(&nowhere(), &device(PRIMAX, 0x4e9b), RALPH_KEYS, ours.into()).err().unwrap();
    assert_eq!(silent.kind(), io::ErrorKind::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(3));
    drop(theirs);
}

#[test]
fn other_hid_devices_are_never_opened() {
    // The node does not exist, so an attempt to open it would be an error.
    let paths = nowhere();
    let mut other = device(PRIMAX, 0x4e9a);
    other.collections = vec![crate::hid::Collection { input_len: 65, output_len: 65, ..Default::default() }];
    assert!(Primax::open(&paths, &other).is_some());
    let changes: [fn(&mut HidDevice); 4] = [|d| d.interface = Some(1), |d| d.vendor = 0x046d, |d| d.product = 1, |d| d.collections[0].output_len = 9];
    for change in changes {
        let mut device = other.clone();
        change(&mut device);
        assert!(Primax::open(&paths, &device).is_none());
    }
    other.collections = vec![crate::hid::Collection { usage_page: 0x59, usage: 1, ..Default::default() }];
    assert!(LampArray::open(&paths, &other).is_some());
    // A LampArray keyboard somebody plugged in.
    other.vendor = 0x046d;
    assert!(LampArray::open(&paths, &other).is_none());
}

// --- LampArray --------------------------------------------------------------

fn lamp(usage: u8, x: f64, y: f64) -> Lamp {
    Lamp { usage, x: (x * 18_500.0) as i32 + 9_000, y: (y * 18_500.0) as i32 + 9_000 }
}

/// Bottom rows of a laptop keyboard: five lamps under the space bar, two under
/// left Shift of which one has no name, Fn without a usage, half-height arrows.
fn sample_lamps() -> Vec<Lamp> {
    let mut lamps = vec![
        lamp(0x14, 1.5, 0.0), lamp(0x1a, 2.5, 0.0), lamp(0x08, 3.5, 0.0), lamp(0x15, 4.5, 0.0),
        lamp(0xe1, 0.6, 2.0), lamp(0, 1.1, 2.0), lamp(0x1d, 2.3, 2.0), lamp(0x1b, 3.3, 2.0),
        lamp(0xe0, 0.0, 3.0), lamp(0, 1.0, 3.0), lamp(0xe3, 2.0, 3.0), lamp(0xe2, 3.0, 3.0),
    ];
    for index in 0..5 { lamps.push(lamp(0x2c, 4.2 + f64::from(index), 3.0)); }
    lamps.extend([lamp(0xe6, 9.5, 3.0), lamp(0x50, 10.5, 3.0), lamp(0x52, 11.5, 2.75), lamp(0x51, 11.5, 3.25), lamp(0x4f, 12.5, 3.0)]);
    lamps
}

#[test]
fn lamps_become_keys_where_the_device_says_they_are() {
    let lamps = sample_lamps();
    let (keys, owner) = lamp_keys(&lamps);
    let label = |lamp: usize| keys[owner[lamp]].label.as_str();
    assert_eq!((label(0), label(4), label(5)), ("Q", "Shift", "Shift"));
    assert!((12..17).all(|lamp| owner[lamp] == owner[12]), "one space bar");
    // Fn has a key of its own, so it can be coloured.
    assert_eq!(owner.iter().filter(|key| **key == owner[9]).count(), 1);
    assert_eq!(keys.len(), lamps.len() - 4 - 1);
    no_overlap(&keys);
    let up = &keys[owner[19]];
    assert!((up.h - 0.5).abs() < 0.05, "{up:?}");
    assert!(keys.iter().all(|key| key.x >= 0.0 && key.y >= 0.0 && key.w > 0.2));
    assert!(owner[0] < owner[1] && owner[1] < owner[6] && owner[6] < owner[8], "reading order");
}

#[test]
fn lamps_without_positions_still_get_keys_to_click_on() {
    let lamps: Vec<_> = (4..60).map(|usage| Lamp { usage, x: 0, y: 0 }).collect();
    let (keys, _) = lamp_keys(&lamps);
    assert_eq!(keys.len(), 56);
    no_overlap(&keys);
    lamp_keys(&[Lamp::default(); 9]);
    lamp_keys(&[Lamp { usage: 4, x: i32::MIN, y: i32::MAX }, Lamp { usage: 5, x: i32::MAX, y: i32::MIN }]);
}

#[derive(Default)]
struct Board {
    lamps: Vec<Lamp>,
    asked: usize,
    reports: Vec<Vec<u8>>,
    programmable: bool,
}

struct MockLamps(Arc<Mutex<Board>>);

impl Features for MockLamps {
    fn set(&mut self, report: &mut [u8]) -> io::Result<()> {
        let mut board = self.0.lock().unwrap();
        if report[0] == LAMP_REQUEST { board.asked = usize::from(u16_at(report, 1)); } else { board.reports.push(report.to_vec()); }
        Ok(())
    }
    fn get(&mut self, report: &mut [u8]) -> io::Result<usize> {
        let board = self.0.lock().unwrap();
        if report[0] == LAMP_ATTRIBUTES {
            report[1..3].copy_from_slice(&(board.lamps.len() as u16).to_le_bytes());
            report[15] = 1;
            report[19..23].copy_from_slice(&33_000_i32.to_le_bytes());
        } else {
            let lamp = board.lamps[board.asked];
            report[1..3].copy_from_slice(&(board.asked as u16).to_le_bytes());
            report[3..7].copy_from_slice(&lamp.x.to_le_bytes());
            report[7..11].copy_from_slice(&lamp.y.to_le_bytes());
            report[27] = u8::from(board.programmable);
            report[28] = lamp.usage;
        }
        Ok(report.len())
    }
}

fn lengths() -> BTreeMap<u8, usize> {
    BTreeMap::from([(1, 23), (2, 3), (3, 29), (4, 51), (5, 10), (6, 2)])
}

fn lamp_array(programmable: bool) -> (io::Result<LampArray>, Arc<Mutex<Board>>) {
    let board = Arc::new(Mutex::new(Board { lamps: sample_lamps(), programmable, ..Board::default() }));
    (LampArray::new(&nowhere(), &device(0x0d62, 1), lengths(), Box::new(MockLamps(Arc::clone(&board)))), board)
}

#[test]
fn lamp_arrays_are_claimed_painted_at_once_and_given_back() {
    let (keyboard, board) = lamp_array(true);
    let mut keyboard = keyboard.unwrap();
    assert!(board.lock().unwrap().reports.is_empty(), "looking changes nothing");
    let space = keyboard.owner[12];
    let mut colors = vec![RgbColor::new(0, 0, 0); keyboard.keys.len()];
    colors[space] = RED;
    keyboard.paint(&colors, 128, true).unwrap();
    let reports = std::mem::take(&mut board.lock().unwrap().reports);
    assert_eq!(reports[0], [LAMP_CONTROL, 0]);
    let updates = &reports[1..];
    assert_eq!(updates.iter().map(|report| (report[1], report[2])).collect::<Vec<_>>(), [(8, 0), (8, 0), (6, 1)]);
    let mut lit = Vec::new();
    for report in updates {
        for slot in 0..usize::from(report[1]) {
            let color = &report[19 + slot * 4..23 + slot * 4];
            assert_eq!(color[3], 128);
            if color[..3] == [200, 100, 50] { lit.push(u16_at(report, 3 + slot * 2)); }
        }
    }
    assert_eq!(lit, [12, 13, 14, 15, 16]);
    keyboard.paint(&colors, 0, false).unwrap();
    keyboard.release();
    keyboard.release();
    let reports = &board.lock().unwrap().reports;
    assert_eq!(reports[0], [LAMP_RANGE_UPDATE, 1, 0, 0, 21, 0, 0, 0, 0, 0]);
    assert_eq!(reports[1..], [vec![LAMP_CONTROL, 1]]);
}

#[test]
fn lamp_arrays_that_cannot_be_painted_are_refused() {
    let (keyboard, board) = lamp_array(false);
    assert!(keyboard.is_err());
    let mut short = lengths();
    short.insert(LAMP_MULTI_UPDATE, 20);
    assert!(LampArray::new(&nowhere(), &device(0x0d62, 1), short, Box::new(MockLamps(Arc::clone(&board)))).is_err());
    assert!(board.lock().unwrap().reports.is_empty());
}

// --- the thread -------------------------------------------------------------

#[derive(Default)]
struct Log {
    frames: Vec<(Vec<RgbColor>, u8, bool)>,
    reopened: usize,
    released: usize,
}

struct FakeKeyboard { log: Arc<Mutex<Log>>, broken: Arc<AtomicBool> }

impl Backend for FakeKeyboard {
    fn keys(&self) -> Vec<KeySpot> { sample_keys() }
    fn min_interval(&self) -> Duration { Duration::from_millis(20) }
    fn paint(&mut self, colors: &[RgbColor], brightness: u8, claim: bool) -> io::Result<()> {
        if self.broken.load(Ordering::Relaxed) { return Err(io::Error::other("dead handle")); }
        self.log.lock().unwrap().frames.push((colors.to_vec(), brightness, claim));
        Ok(())
    }
    fn reopen(&mut self) -> io::Result<()> {
        self.log.lock().unwrap().reopened += 1;
        self.broken.store(false, Ordering::Relaxed);
        Ok(())
    }
    fn release(&mut self) { self.log.lock().unwrap().released += 1; }
}

#[test]
fn the_thread_shows_the_newest_frame_and_recovers() {
    let (log, broken) = (Arc::new(Mutex::new(Log::default())), Arc::new(AtomicBool::new(false)));
    let keyboard = PerKeyKeyboard::spawn(Some(Box::new(FakeKeyboard { log: Arc::clone(&log), broken: Arc::clone(&broken) })), |_| None);
    let wait = Duration::from_secs(5);
    assert_eq!(keyboard.keys().unwrap().len(), 90);
    // A brightness alone has no colours to show.
    keyboard.set_brightness(255);
    assert!(keyboard.flush(wait) && log.lock().unwrap().frames.is_empty());
    for red in 1..=100 { keyboard.set_colors(vec![RgbColor::new(red, 0, 0)]); }
    assert!(keyboard.flush(wait));
    {
        let log = log.lock().unwrap();
        let (colors, brightness, _) = log.frames.last().unwrap();
        assert_eq!((colors[0], colors[1], colors.len(), *brightness), (RgbColor::new(100, 0, 0), RgbColor::new(0, 0, 0), 90, 255));
        assert!(log.frames[0].2 && log.frames.len() < 100, "frames in between are skipped");
    }
    broken.store(true, Ordering::Relaxed);
    keyboard.set_brightness(0);
    assert!(keyboard.flush(wait));
    {
        let log = log.lock().unwrap();
        assert_eq!((log.reopened, log.frames.last().unwrap().1, log.frames.last().unwrap().2), (1, 0, true));
    }
    keyboard.stop();
    keyboard.stop();
    assert_eq!(log.lock().unwrap().released, 1);
}

#[test]
fn a_keyboard_that_turns_up_late_is_used() {
    let log = Arc::new(Mutex::new(Log::default()));
    let backend = FakeKeyboard { log: Arc::clone(&log), broken: Arc::default() };
    let (tell, told) = std::sync::mpsc::channel();
    let keyboard = PerKeyKeyboard::spawn(None, move |_| { told.recv().unwrap(); Some(Box::new(backend)) });
    assert!(keyboard.keys().is_none());
    tell.send(()).unwrap();
    keyboard.set_colors(vec![RED]);
    assert!(keyboard.flush(Duration::from_secs(5)));
    assert!(keyboard.keys().is_some());
    keyboard.stop();

    // None at all: stopping does not wait for the search to end.
    let started = Instant::now();
    PerKeyKeyboard::start(nowhere(), || true).stop();
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn a_refusing_keyboard_is_asked_less_and_less() {
    let seconds: Vec<_> = (1..10).map(|failures| retry_delay(failures).as_secs()).collect();
    assert_eq!(seconds, [0, 0, 5, 10, 20, 40, 60, 60, 60]);
}
