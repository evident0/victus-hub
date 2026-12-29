//! Raw HID through the kernel's hidraw driver.
//!
//! Listing devices only reads sysfs. A node is opened when a caller asks for
//! it, after matching the vendor, product, interface and report lengths.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// One top-level collection of a report descriptor. Lengths are the longest
/// report of each kind, with one byte added for the report id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Collection {
    pub usage_page: u16,
    pub usage: u16,
    pub input_len: usize,
    pub output_len: usize,
    /// Length of every feature report by id, id byte included.
    pub features: BTreeMap<u8, usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidDevice {
    pub node: PathBuf,
    pub vendor: u16,
    pub product: u16,
    /// USB interface number, `None` for a device that is not on USB.
    pub interface: Option<u8>,
    /// Reports start with an id. Input reports leave it out otherwise.
    pub numbered: bool,
    pub collections: Vec<Collection>,
}

/// Every hidraw device below `class` (`/sys/class/hidraw`), nodes in `dev`.
pub fn hid_devices(class: &Path, dev: &Path) -> Vec<HidDevice> {
    let Ok(entries) = fs::read_dir(class) else { return Vec::new() };
    let mut nodes: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    nodes.sort();
    nodes.iter().filter_map(|path| describe(path, dev)).collect()
}

fn describe(path: &Path, dev: &Path) -> Option<HidDevice> {
    // Resolved first, because the parent of the link is not that of the device.
    let device = fs::canonicalize(path.join("device")).ok()?;
    let uevent = fs::read_to_string(device.join("uevent")).ok()?;
    let id = uevent.lines().find_map(|line| line.strip_prefix("HID_ID="))?;
    let mut parts = id.split(':').skip(1).map(|part| u32::from_str_radix(part.trim(), 16).ok());
    let vendor = u16::try_from(parts.next()??).ok()?;
    let product = u16::try_from(parts.next()??).ok()?;
    let interface = device.parent()
        .and_then(|parent| fs::read_to_string(parent.join("bInterfaceNumber")).ok())
        .and_then(|text| u8::from_str_radix(text.trim(), 16).ok());
    let (collections, numbered) = parse_descriptor(&fs::read(device.join("report_descriptor")).ok()?);
    Some(HidDevice { node: dev.join(path.file_name()?), vendor, product, interface, numbered, collections })
}

/// USB HID 1.11, section 6.2.2. Returns the collections and whether reports
/// carry an id.
pub fn parse_descriptor(data: &[u8]) -> (Vec<Collection>, bool) {
    #[derive(Clone, Copy, Default)]
    struct Globals { page: u32, size: u32, count: u32, id: u8 }
    let mut globals = Globals::default();
    let mut stack = Vec::new();
    let mut usage = None;
    let mut depth = 0_u32;
    let mut numbered = false;
    let mut found: Vec<(Collection, [BTreeMap<u8, usize>; 3])> = Vec::new();
    let mut rest = data;
    while let Some((&prefix, tail)) = rest.split_first() {
        if prefix == 0xfe {
            let Some(&size) = tail.first() else { break };
            let Some(next) = tail.get(2 + usize::from(size)..) else { break };
            rest = next;
            continue;
        }
        let size = match prefix & 3 { 3 => 4, size => usize::from(size) };
        let Some((bytes, next)) = tail.split_at_checked(size) else { break };
        rest = next;
        let value = bytes.iter().rev().fold(0_u32, |value, byte| (value << 8) | u32::from(*byte));
        match ((prefix >> 2) & 3, prefix >> 4) {
            (1, 0) => globals.page = value,
            (1, 7) => globals.size = value,
            (1, 8) => { globals.id = value as u8; numbered = true; }
            (1, 9) => globals.count = value,
            (1, 10) => stack.push(globals),
            (1, 11) => if let Some(saved) = stack.pop() { globals = saved; },
            (2, 0) => { usage.get_or_insert(if size == 4 { value } else { (globals.page << 16) | value }); }
            (0, tag) => {
                match tag {
                    10 => {
                        if depth == 0 {
                            let usage = usage.unwrap_or(globals.page << 16);
                            let collection = Collection { usage_page: (usage >> 16) as u16, usage: usage as u16, ..Collection::default() };
                            found.push((collection, Default::default()));
                        }
                        depth += 1;
                    }
                    12 => depth = depth.saturating_sub(1),
                    8 | 9 | 11 if depth > 0 => {
                        if let Some((_, bits)) = found.last_mut() {
                            let kind = match tag { 8 => 0, 9 => 1, _ => 2 };
                            let field = u64::from(globals.size) * u64::from(globals.count);
                            // A report is at most a few KB. Nonsense stays nonsense without overflowing.
                            let total = bits[kind].entry(globals.id).or_default();
                            *total = total.saturating_add(usize::try_from(field).unwrap_or(usize::MAX));
                        }
                    }
                    _ => {}
                }
                usage = None;
            }
            _ => {}
        }
    }
    let bytes = |bits: usize| (bits / 8).saturating_add(usize::from(!bits.is_multiple_of(8))).saturating_add(1);
    let collections = found.into_iter().map(|(mut collection, [input, output, feature])| {
        collection.input_len = input.values().copied().map(bytes).max().unwrap_or(0);
        collection.output_len = output.values().copied().map(bytes).max().unwrap_or(0);
        collection.features = feature.into_iter().map(|(id, bits)| (id, bytes(bits))).collect();
        collection
    }).collect();
    (collections, numbered)
}

/// Open a node for reports. Reads never block.
pub fn open_node(node: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits()).open(node)
}

#[allow(unsafe_code)]
mod ioctl {
    // HIDIOCSFEATURE and HIDIOCGFEATURE from linux/hidraw.h.
    nix::ioctl_readwrite_buf!(set_feature, b'H', 0x06, u8);
    nix::ioctl_readwrite_buf!(get_feature, b'H', 0x07, u8);
}

/// `report` starts with the report id and has exactly that report's length.
#[allow(unsafe_code)]
pub fn set_feature(file: &File, report: &mut [u8]) -> io::Result<()> {
    // SAFETY: the kernel reads at most `report.len()` bytes, the size encoded in the request.
    unsafe { ioctl::set_feature(file.as_raw_fd(), report) }.map(|_| ()).map_err(io::Error::from)
}

/// Fill `report`, whose first byte names the report. Returns the length read.
#[allow(unsafe_code)]
pub fn get_feature(file: &File, report: &mut [u8]) -> io::Result<usize> {
    // SAFETY: the kernel writes at most `report.len()` bytes, the size encoded in the request.
    let count = unsafe { ioctl::get_feature(file.as_raw_fd(), report) }.map_err(io::Error::from)?;
    Ok(usize::try_from(count).unwrap_or(0).min(report.len()))
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hw/hid.rs"]
mod tests;
