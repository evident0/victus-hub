//! What the pinned readout shows and where. It is drawn by `readout_view.rs`,
//! and GNOME's is in `data/gnome-extension`. Both keep their settings in the
//! same file.

use std::path::{Path, PathBuf};

use gtk4::glib;
use victus_core::SensorSnapshot;

const GROUP: &str = "readout";
/// How solid the panel behind the numbers is, in percent.
pub(super) const BACKGROUNDS: [i32; 5] = [0, 25, 50, 75, 100];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Spot {
    #[default]
    TopLeft,
    Top,
    TopRight,
    Left,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
    /// Where it was dropped, counted from the monitor's top left corner.
    At(i32, i32),
}

/// The name of `Spot::At` in the settings, where its place has names of its own.
const FREE: &str = "free";

impl Spot {
    /// The places the readout snaps to, and their names in the settings.
    pub(crate) const EDGES: [(Self, &str); 8] = [
        (Self::TopLeft, "top-left"), (Self::Top, "top"), (Self::TopRight, "top-right"), (Self::Left, "left"), (Self::Right, "right"),
        (Self::BottomLeft, "bottom-left"), (Self::Bottom, "bottom"), (Self::BottomRight, "bottom-right"),
    ];
    /// The places with a button.
    pub(super) const BUTTONS: [(Self, &str, &str); 6] = [
        (Self::TopLeft, "↖", "Top left"), (Self::Top, "↑", "Top"), (Self::TopRight, "↗", "Top right"),
        (Self::BottomLeft, "↙", "Bottom left"), (Self::Bottom, "↓", "Bottom"), (Self::BottomRight, "↘", "Bottom right"),
    ];

    /// -1 is left or top, 0 the middle, and 1 right or bottom.
    pub(super) fn sides(self) -> (i32, i32) {
        match self {
            Self::TopLeft | Self::At(..) => (-1, -1),
            Self::Top => (0, -1),
            Self::TopRight => (1, -1),
            Self::Left => (-1, 0),
            Self::Right => (1, 0),
            Self::BottomLeft => (-1, 1),
            Self::Bottom => (0, 1),
            Self::BottomRight => (1, 1),
        }
    }

    fn load(file: &glib::KeyFile) -> Option<Self> {
        let name = file.string(GROUP, "corner").ok()?;
        if name == FREE { return Some(Self::At(file.integer(GROUP, "x").ok()?, file.integer(GROUP, "y").ok()?)); }
        Self::EDGES.into_iter().find(|(_, key)| *key == name).map(|(spot, _)| spot)
    }

    fn save(self, file: &glib::KeyFile) {
        if let Self::At(x, y) = self {
            file.set_integer(GROUP, "x", x);
            file.set_integer(GROUP, "y", y);
        }
        file.set_string(GROUP, "corner", Self::EDGES.into_iter().find(|(spot, _)| *spot == self).map_or(FREE, |(_, key)| key));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Layout {
    /// A big frame rate, and a row for each part of the laptop.
    #[default]
    Card,
    /// One slim strip.
    Line,
}

impl Layout {
    pub(super) const ALL: [Self; 2] = [Self::Card, Self::Line];
    fn key(self) -> &'static str { match self { Self::Card => "card", Self::Line => "line" } }
    pub(super) fn name(self) -> &'static str { match self { Self::Card => "Card", Self::Line => "Line" } }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TextSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl TextSize {
    pub(super) const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];
    fn key(self) -> &'static str { match self { Self::Small => "small", Self::Medium => "medium", Self::Large => "large" } }
    pub(super) fn name(self) -> &'static str { match self { Self::Small => "Small", Self::Medium => "Medium", Self::Large => "Large" } }
    pub(super) fn scale(self) -> f64 { match self { Self::Small => 0.85, Self::Medium => 1.0, Self::Large => 1.25 } }
}

/// What can be shown, in the order of the readout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Item {
    Fps,
    Low,
    FrameTime,
    Cpu,
    Gpu,
    Clocks,
    Fans,
    Ram,
    Vram,
    Battery,
    Time,
}

impl Item {
    pub(crate) const ALL: [Self; 11] = [
        Self::Fps, Self::Low, Self::FrameTime, Self::Cpu, Self::Gpu, Self::Clocks, Self::Fans, Self::Ram, Self::Vram, Self::Battery, Self::Time,
    ];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Fps => "fps",
            Self::Low => "low",
            Self::FrameTime => "frame-time",
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
            Self::Clocks => "clocks",
            Self::Fans => "fans",
            Self::Ram => "ram",
            Self::Vram => "vram",
            Self::Battery => "battery",
            Self::Time => "time",
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Fps => "FPS",
            Self::Low => "1% low",
            Self::FrameTime => "Frame time",
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
            Self::Clocks => "Clocks",
            Self::Fans => "Fans",
            Self::Ram => "RAM",
            Self::Vram => "VRAM",
            Self::Battery => "Battery",
            Self::Time => "Time",
        }
    }
}

/// A set of items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Items(u16);

impl Items {
    pub(crate) fn of(items: &[Item]) -> Self { items.iter().fold(Self(0), |set, item| set.with(*item, true)) }
    pub(crate) fn has(self, item: Item) -> bool { self.0 & (1 << item as u16) != 0 }

    pub(crate) fn with(self, item: Item, on: bool) -> Self {
        let bit = 1 << item as u16;
        Self(if on { self.0 | bit } else { self.0 & !bit })
    }

    /// Whether anything needs the frames of the active window.
    pub(super) fn wants_frames(self) -> bool { [Item::Fps, Item::Low, Item::FrameTime].into_iter().any(|item| self.has(item)) }

    /// What the daemon has to read for them, and nothing else, so that the GPU
    /// can sleep while none of its numbers are shown.
    pub(crate) fn sensor_keys(self) -> Vec<&'static str> {
        let mut keys = Vec::new();
        for item in Item::ALL.into_iter().filter(|item| self.has(*item)) {
            keys.extend_from_slice(match item {
                Item::Cpu => &["cpu-temp", "cpu-usage", "cpu-power"][..],
                Item::Gpu => &["gpu-temp", "gpu-usage", "gpu-power"],
                Item::Fans => &["cpu-fan", "gpu-fan"],
                Item::Ram => &["ram-usage"],
                // The temperature tells whether the GPU sleeps.
                Item::Vram if self.has(Item::Gpu) => &["gpu-memory"],
                Item::Vram => &["gpu-temp", "gpu-memory"],
                Item::Battery => &["battery"],
                Item::Fps | Item::Low | Item::FrameTime | Item::Clocks | Item::Time => &[],
            });
        }
        if self.has(Item::Clocks) {
            if self.has(Item::Cpu) { keys.push("cpu-clock"); }
            if self.has(Item::Gpu) { keys.push("gpu-clock"); }
        }
        keys
    }

    fn text(self) -> String {
        Item::ALL.into_iter().filter(|item| self.has(*item)).map(Item::key).collect::<Vec<_>>().join(",")
    }
}

impl Default for Items {
    fn default() -> Self { Self::of(&[Item::Fps, Item::Low, Item::FrameTime, Item::Cpu, Item::Gpu, Item::Fans, Item::Ram]) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) pinned: bool,
    pub(crate) spot: Spot,
    pub(crate) background: i32,
    pub(crate) layout: Layout,
    pub(crate) size: TextSize,
    pub(crate) show: Items,
}

impl Default for Settings {
    fn default() -> Self {
        Self { pinned: false, spot: Spot::default(), background: 75, layout: Layout::default(), size: TextSize::default(), show: Items::default() }
    }
}

pub(super) fn settings_path() -> PathBuf {
    glib::user_config_dir().join("victus-hub/overlay.conf")
}

impl Settings {
    /// Anything missing or unknown keeps its default.
    pub(crate) fn load(path: &Path) -> Self {
        fn choice<T: Copy>(file: &glib::KeyFile, name: &str, all: &[T], key: fn(T) -> &'static str) -> Option<T> {
            let text = file.string(GROUP, name).ok()?;
            all.iter().copied().find(|item| key(*item) == text)
        }
        let file = glib::KeyFile::new();
        let _ = file.load_from_file(path, glib::KeyFileFlags::NONE);
        let default = Self::default();
        Self {
            pinned: file.boolean(GROUP, "pinned").unwrap_or(default.pinned),
            spot: Spot::load(&file).unwrap_or(default.spot),
            background: file.integer(GROUP, "background").ok().filter(|value| BACKGROUNDS.contains(value)).unwrap_or(default.background),
            layout: choice(&file, "layout", &Layout::ALL, Layout::key).unwrap_or(default.layout),
            size: choice(&file, "size", &TextSize::ALL, TextSize::key).unwrap_or(default.size),
            show: file.string(GROUP, "show").map_or(default.show, |text| {
                Items::of(&Item::ALL.into_iter().filter(|item| text.split(',').any(|name| name == item.key())).collect::<Vec<_>>())
            }),
        }
    }

    pub(crate) fn save(self, path: &Path) -> Result<(), String> {
        write_settings(path, |file| {
            file.set_boolean(GROUP, "pinned", self.pinned);
            self.spot.save(file);
            file.set_integer(GROUP, "background", self.background);
            file.set_string(GROUP, "layout", self.layout.key());
            file.set_string(GROUP, "size", self.size.key());
            file.set_string(GROUP, "show", &self.show.text());
        })
    }
}

/// Change some settings in the file, and keep the others.
pub(super) fn write_settings(path: &Path, change: impl FnOnce(&glib::KeyFile)) -> Result<(), String> {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(path, glib::KeyFileFlags::NONE);
    change(&file);
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent).map_err(|error| error.to_string())?; }
    file.save_to_file(path).map_err(|error| error.to_string())
}

/// How a value is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    Usual,
    Warm,
    Hot,
}

/// One part of the laptop: its name, the number that matters, and quieter ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) name: &'static str,
    pub(crate) value: String,
    pub(crate) level: Level,
    /// The clock, the power and the usage of the CPU and the GPU, which line
    /// up. Other rows use only the last one.
    pub(crate) details: [String; 3],
}

/// The rows below the frame rate. Dashes are better than old numbers, and what
/// the laptop does not report in the details is left out.
pub(crate) fn rows(show: Items, sensors: Option<&SensorSnapshot>, time: &str) -> Vec<Row> {
    let blank = SensorSnapshot::default();
    let known = sensors.is_some();
    let sensors = sensors.unwrap_or(&blank);
    let dash = || "—".to_owned();
    let part = |name, temp: Option<f64>, clock: Option<f64>, power: &str, usage: Option<f64>| Row {
        name,
        value: temp.map_or_else(dash, |temp| format!("{temp:.0}°")),
        level: match temp { Some(temp) if temp > 95.0 => Level::Hot, Some(temp) if temp >= 90.0 => Level::Warm, _ => Level::Usual },
        details: [
            clock.filter(|_| show.has(Item::Clocks)).map_or_else(String::new, |mhz| format!("{:.1} GHz", mhz / 1000.0)),
            number(power).filter(|watts| *watts > 0.0).map_or_else(String::new, |watts| format!("{watts:.0} W")),
            usage.map_or_else(String::new, |usage| format!("{usage:.0}%")),
        ],
    };
    let plain = |name, value: String, detail: String| Row { name, value, level: Level::Usual, details: [String::new(), String::new(), detail] };
    let memory = |name, used: Option<f64>, total: Option<f64>| {
        plain(name, used.map_or_else(dash, |used| format!("{used:.1}")), total.map_or_else(String::new, |total| format!("of {total:.0} GB")))
    };
    let gpu_rest = match sensors.gpu_temp.value.as_str() { "Suspended" | "Idle" => Some("asleep"), "Disabled" => Some("off"), _ => None };
    let mut rows = Vec::new();
    for item in Item::ALL.into_iter().filter(|item| show.has(*item)) {
        rows.push(match (item, gpu_rest) {
            (Item::Cpu, _) => part("CPU", sensors.cpu_temp_c, sensors.cpu_clock_mhz, &sensors.cpu_power.value, sensors.cpu_usage_pct),
            (Item::Gpu, Some(rest)) => plain("GPU", rest.to_owned(), String::new()),
            (Item::Vram, Some(rest)) => plain("VRAM", rest.to_owned(), String::new()),
            (Item::Gpu, None) => part("GPU", sensors.gpu_temp_c, sensors.gpu_clock_mhz, &sensors.gpu_power.value, sensors.gpu_usage_pct),
            (Item::Vram, None) => memory("VRAM", sensors.gpu_memory_used_gb, sensors.gpu_memory_total_gb),
            (Item::Fans, _) => {
                let speeds = [&sensors.cpu_fan, &sensors.gpu_fan].into_iter().filter(|_| known).filter_map(|fan| number(&fan.value))
                    .map(|speed| format!("{speed:.0}")).collect::<Vec<_>>();
                if speeds.is_empty() { plain("FAN", dash(), String::new()) } else { plain("FAN", speeds.join(" · "), "rpm".into()) }
            }
            (Item::Ram, _) => memory("RAM", sensors.ram_used_gb, sensors.ram_total_gb),
            (Item::Battery, _) => {
                let low = sensors.plugged_in == Some(false) && sensors.battery_pct.is_some_and(|charge| charge <= 20.0);
                Row {
                    level: if low { Level::Warm } else { Level::Usual },
                    ..plain("BAT", sensors.battery_pct.map_or_else(dash, |charge| format!("{charge:.0}%")),
                        match sensors.plugged_in { Some(true) => "plugged in", Some(false) => "on battery", None => "" }.into())
                }
            }
            (Item::Time, _) => plain("TIME", time.to_owned(), String::new()),
            (Item::Fps | Item::Low | Item::FrameTime | Item::Clocks, _) => continue,
        });
    }
    rows
}

fn number(text: &str) -> Option<f64> { text.split_whitespace().next()?.parse().ok() }

#[cfg(test)]
#[path = "../../../../tests/rust/victus-hub/ui/readout.rs"]
mod tests;
