//! The pinned readout: small numbers in a corner that stay while other apps are
//! used. Clicks go through it. GNOME's is in `data/gnome-extension/readout.js`,
//! and both keep their settings in the same file.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, Label};
use victus_core::SensorSnapshot;

use super::overlay::click_through;

const GROUP: &str = "readout";
/// How solid the panel behind the numbers is, in percent.
pub(super) const BACKGROUNDS: [i32; 5] = [0, 25, 50, 75, 100];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub(super) const ALL: [Self; 4] = [Self::TopLeft, Self::TopRight, Self::BottomLeft, Self::BottomRight];

    pub fn is_right(self) -> bool { matches!(self, Self::TopRight | Self::BottomRight) }
    pub fn is_bottom(self) -> bool { matches!(self, Self::BottomLeft | Self::BottomRight) }

    fn key(self) -> &'static str {
        match self {
            Self::TopLeft => "top-left",
            Self::TopRight => "top-right",
            Self::BottomLeft => "bottom-left",
            Self::BottomRight => "bottom-right",
        }
    }

    pub(super) fn arrow(self) -> &'static str {
        match self { Self::TopLeft => "↖", Self::TopRight => "↗", Self::BottomLeft => "↙", Self::BottomRight => "↘" }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomRight => "Bottom right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) pinned: bool,
    pub(crate) corner: Corner,
    pub(crate) background: i32,
}

pub(super) fn settings_path() -> PathBuf {
    glib::user_config_dir().join("victus-hub/overlay.conf")
}

impl Settings {
    /// Anything missing or unknown keeps its default.
    pub(crate) fn load(path: &Path) -> Self {
        let file = glib::KeyFile::new();
        let _ = file.load_from_file(path, glib::KeyFileFlags::NONE);
        Self {
            pinned: file.boolean(GROUP, "pinned").unwrap_or(false),
            corner: file.string(GROUP, "corner").ok()
                .and_then(|key| Corner::ALL.into_iter().find(|corner| corner.key() == key)).unwrap_or(Corner::TopLeft),
            background: file.integer(GROUP, "background").ok().filter(|value| BACKGROUNDS.contains(value)).unwrap_or(75),
        }
    }

    pub(crate) fn save(self, path: &Path) -> Result<(), String> {
        write_settings(path, |file| {
            file.set_boolean(GROUP, "pinned", self.pinned);
            file.set_string(GROUP, "corner", self.corner.key());
            file.set_integer(GROUP, "background", self.background);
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

/// Temperature, usage and a third number for the CPU, the GPU and the memory.
pub(super) fn texts(sensors: Option<&SensorSnapshot>) -> [[String; 3]; 3] {
    let number = |value: Option<f64>, unit: &str| value.map_or_else(|| "—".to_owned(), |value| format!("{value:.0}{unit}"));
    let watts = |power: Option<&str>| {
        power.and_then(|power| power.split_whitespace().next()?.parse::<f64>().ok()).filter(|watts| *watts > 0.0)
            .map_or_else(String::new, |watts| format!("{watts:.0} W"))
    };
    let get = |value: fn(&SensorSnapshot) -> Option<f64>| sensors.and_then(value);
    [
        [number(get(|s| s.cpu_temp_c), "°"), number(get(|s| s.cpu_usage_pct), "%"), watts(sensors.map(|s| s.cpu_power.value.as_str()))],
        [number(get(|s| s.gpu_temp_c), "°"), number(get(|s| s.gpu_usage_pct), "%"), watts(sensors.map(|s| s.gpu_power.value.as_str()))],
        [String::new(), number(get(|s| s.ram_usage_pct), "%"), get(|s| s.ram_used_gb).map_or_else(String::new, |used| format!("{used:.1} GB"))],
    ]
}

pub(super) struct Readout {
    pub(super) window: gtk4::ApplicationWindow,
    root: gtk4::Grid,
    pub(super) cells: [[Label; 3]; 3],
    /// Hidden where nothing counts the frames.
    frames: [Label; 2],
}

impl Readout {
    pub(super) fn new(window: gtk4::ApplicationWindow) -> Rc<Self> {
        window.set_title(Some("Victus Hub readout"));
        window.add_css_class("victus");
        click_through(&window);
        let root = gtk4::Grid::new();
        root.add_css_class("readout-panel");
        let name = |text: &str, row: i32| {
            let label = Label::new(Some(text));
            label.add_css_class("readout-name");
            label.set_halign(Align::Start);
            label.set_width_chars(5);
            label.set_xalign(0.0);
            root.attach(&label, 0, row, 1, 1);
            label
        };
        let number = |width: i32, column: i32, row: i32| {
            let cell = Label::new(None);
            // Wide enough for the usual numbers, so the readout does not move.
            cell.set_width_chars(width);
            cell.set_xalign(1.0);
            root.attach(&cell, column, row, 1, 1);
            cell
        };
        let mut row = 0;
        let cells = ["CPU", "GPU", "RAM"].map(|text| {
            name(text, row);
            let cells = [number(4, 1, row), number(5, 2, row), number(8, 3, row)];
            row += 1;
            cells
        });
        let frames = [name("FPS", row), number(5, 2, row)];
        window.set_child(Some(&root));
        let readout = Rc::new(Self { window, root, cells, frames });
        readout.show(None);
        readout.show_frames(None);
        readout.count_frames(false);
        readout
    }

    pub(super) fn set_background(&self, background: i32) {
        for value in BACKGROUNDS {
            let class = format!("shade-{value}");
            if value == background { self.root.add_css_class(&class); } else { self.root.remove_css_class(&class); }
        }
    }

    /// Dashes are better than old numbers.
    pub(super) fn show(&self, sensors: Option<&SensorSnapshot>) {
        for (cells, texts) in self.cells.iter().zip(texts(sensors)) {
            for (cell, text) in cells.iter().zip(texts) { cell.set_text(&text); }
        }
        let temps = [sensors.and_then(|s| s.cpu_temp_c), sensors.and_then(|s| s.gpu_temp_c)];
        for (cells, temp) in self.cells.iter().zip(temps) {
            if temp.is_some_and(|temp| temp > 95.0) { cells[0].add_css_class("hot"); } else { cells[0].remove_css_class("hot"); }
        }
    }

    pub(super) fn count_frames(&self, counted: bool) {
        for label in &self.frames { label.set_visible(counted); }
    }

    pub(super) fn show_frames(&self, fps: Option<u32>) {
        self.frames[1].set_text(&fps.map_or_else(|| "—".to_owned(), |fps| fps.to_string()));
    }
}

#[cfg(test)]
#[path = "../../../../tests/rust/victus-hub/ui/readout.rs"]
mod tests;
