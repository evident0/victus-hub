//! Draws the pinned readout: small numbers that stay while other apps are
//! used. Clicks go through it. GNOME's is in `data/gnome-extension/readout.js`,
//! and has the same measures.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use gtk4::cairo::Context;
use gtk4::prelude::*;
use gtk4::{glib, pango, DrawingArea};
use victus_core::SensorSnapshot;

use super::frames::{FrameTimes, Rates, Report, SLICES};
use super::overlay::click_through;
use super::paint::rounded;
use super::readout::{rows, Item, Layout, Level, Row, Settings, Spot};

type Color = (u8, u8, u8);

const TEXT: Color = (0xed, 0xed, 0xed);
const QUIET: Color = (0xc4, 0xc4, 0xc4);
const NAME: Color = (0xa8, 0xa8, 0xa8);
const CPU: Color = (0xf0, 0x4b, 0x4b);
const GPU: Color = (0x3a, 0xae, 0xef);
const WARM: Color = (0xf3, 0x82, 0x1d);
const HOT: Color = (0xff, 0x44, 0x44);
const LINE: Color = (0x3f, 0x8c, 0xff);

/// Size and weight of a text.
type Font = (f64, pango::Weight);
const BIG: Font = (40.0, pango::Weight::Semibold);
const VALUE: Font = (14.5, pango::Weight::Semibold);
const DETAIL: Font = (13.0, pango::Weight::Normal);
const SMALL: Font = (10.5, pango::Weight::Semibold);

/// What is on the screen.
#[derive(Clone, PartialEq)]
struct Content {
    settings: Settings,
    rows: Vec<Row>,
    /// `None` where nothing counts the frames.
    rates: Option<Rates>,
}

impl Content {
    fn has(&self, item: Item) -> bool { self.rates.is_some() && self.settings.show.has(item) }
}

fn whole(value: Option<f64>) -> String { value.map_or_else(|| "—".into(), |value| format!("{value:.0}")) }

/// The time a frame takes at this rate.
fn frame_time(rates: &Rates) -> String { rates.fps.map_or_else(|| "—".into(), |fps| format!("{:.1}", 1000.0 / fps)) }

fn name_color(row: &Row) -> Color { match row.name { "CPU" | "RAM" => CPU, "GPU" | "VRAM" => GPU, _ => NAME } }

fn value_color(row: &Row) -> Color { match row.level { Level::Usual => TEXT, Level::Warm => WARM, Level::Hot => HOT } }

/// The widest usual value, so that the readout does not move with its numbers.
fn room(row: &Row) -> &'static str {
    match row.name { "CPU" | "GPU" => "00°", "FAN" => "0000 · 0000", "RAM" | "VRAM" => "00.0", "BAT" => "00%", _ => "" }
}

const DETAIL_ROOMS: [&str; 3] = ["0.0 GHz", "000 W", "00%"];

/// Measures with a context of `None`, and draws otherwise.
struct Pen<'a> {
    cr: Option<&'a Context>,
    layout: pango::Layout,
    outline: bool,
}

impl Pen<'_> {
    fn text(&self, x: f64, baseline: f64, text: &str, font: Font, color: Color) -> f64 {
        let mut description = self.layout.context().font_description().unwrap_or_default();
        description.set_absolute_size(font.0 * f64::from(pango::SCALE));
        description.set_weight(font.1);
        self.layout.set_font_description(Some(&description));
        self.layout.set_text(text);
        if let Some(cr) = self.cr {
            cr.move_to(x, baseline - f64::from(self.layout.baseline()) / f64::from(pango::SCALE));
            if self.outline {
                // Readable on anything.
                pangocairo::functions::layout_path(cr, &self.layout);
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.6);
                cr.set_line_width(2.5);
                cr.set_line_join(gtk4::cairo::LineJoin::Round);
                let _ = cr.stroke();
                cr.move_to(x, baseline - f64::from(self.layout.baseline()) / f64::from(pango::SCALE));
            }
            source(cr, color, 1.0);
            pangocairo::functions::show_layout(cr, &self.layout);
        }
        f64::from(self.layout.size().0) / f64::from(pango::SCALE)
    }

    fn width(&self, text: &str, font: Font) -> f64 {
        Pen { cr: None, layout: self.layout.clone(), outline: false }.text(0.0, 0.0, text, font, TEXT)
    }

    /// Text that ends at `right`.
    fn right(&self, right: f64, baseline: f64, text: &str, font: Font, color: Color) -> f64 {
        let width = self.width(text, font);
        self.text(right - width, baseline, text, font, color);
        width
    }

    /// A value and its unit that end at `right`.
    fn pair(&self, right: f64, baseline: f64, value: &str, unit: &str) {
        let unit = self.right(right, baseline, unit, DETAIL, QUIET);
        self.right(right - unit - 5.0, baseline, value, VALUE, TEXT);
    }

    fn rule(&self, x: f64, y: f64, width: f64, height: f64) {
        let Some(cr) = self.cr else { return };
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.14);
        cr.rectangle(x, y, width, height);
        let _ = cr.fill();
    }

    /// Frame times from zero up, so that a steady game is a flat line and a
    /// stutter stands out of it.
    fn graph(&self, x: f64, y: f64, width: f64, height: f64, graph: &[Option<f64>]) {
        let Some(cr) = self.cr else { return };
        let mut known = graph.iter().flatten().copied().collect::<Vec<_>>();
        if known.len() < 2 {
            self.rule(x, y + height - 1.0, width, 1.0);
            return;
        }
        known.sort_unstable_by(f64::total_cmp);
        let usual = known[known.len() / 2];
        let most = known[known.len() - 1].clamp(usual * 2.0, usual * 5.0);
        cr.new_path();
        let mut open = false;
        for (index, length) in graph.iter().enumerate() {
            let Some(length) = length else { open = false; continue };
            let at = (x + width * index as f64 / (SLICES - 1) as f64, y + height * (1.0 - (length / most).min(1.0)));
            if open { cr.line_to(at.0, at.1); } else { cr.move_to(at.0, at.1); }
            open = true;
        }
        cr.set_line_join(gtk4::cairo::LineJoin::Round);
        if self.outline {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.6);
            cr.set_line_width(3.5);
            let _ = cr.stroke_preserve();
        }
        source(cr, LINE, 1.0);
        cr.set_line_width(1.5);
        let _ = cr.stroke();
    }

    /// Returns the size.
    fn card(&self, content: &Content) -> (f64, f64) {
        const PAD: f64 = 14.0;
        const ROW: f64 = 21.0;
        const GAP: f64 = 14.0;
        let (fps, low, time) = (content.has(Item::Fps), content.has(Item::Low), content.has(Item::FrameTime));
        let rows = &content.rows;
        // The clock, the power and the usage line up, and a column that no
        // row uses is left out.
        let columns: [f64; 3] = std::array::from_fn(|index| {
            rows.iter().filter(|row| matches!(row.name, "CPU" | "GPU") && !row.details[index].is_empty())
                .map(|row| GAP + self.width(&row.details[index], DETAIL).max(self.width(DETAIL_ROOMS[index], DETAIL))).fold(0.0, f64::max)
        });
        let names = rows.iter().map(|row| self.width(row.name, SMALL)).fold(0.0, f64::max) + 12.0;
        let mut inner = 180.0_f64;
        for row in rows {
            let details = if matches!(row.name, "CPU" | "GPU") { columns.iter().sum() } else { GAP + self.width(&row.details[2], DETAIL) };
            inner = inner.max(names + self.width(&row.value, VALUE).max(self.width(room(row), VALUE)) + details);
        }
        let right = PAD + inner;
        let mut y = 11.0;
        if let Some(rates) = content.rates.as_ref().filter(|_| fps || low || time) {
            let milliseconds = frame_time(rates);
            if fps || low {
                let baseline = y + 32.0;
                let (text, unit) = if fps { (whole(rates.fps), "fps") } else { (whole(rates.low), "1% low") };
                let width = self.text(PAD - 1.0, baseline, &text, BIG, TEXT);
                self.text(PAD + width + 4.0, baseline, unit, DETAIL, QUIET);
                if fps && low { self.pair(right, baseline - if time { 18.0 } else { 0.0 }, &whole(rates.low), "1% low"); }
                if time { self.pair(right, baseline, &milliseconds, "ms"); }
                y = baseline + 9.0;
            } else {
                self.text(PAD, y + 13.0, "FRAME TIME", SMALL, NAME);
                self.pair(right, y + 13.0, &milliseconds, "ms");
                y += 21.0;
            }
            if time {
                self.graph(PAD, y, inner, 26.0, &rates.graph);
                y += 32.0;
            }
            if !rows.is_empty() {
                self.rule(PAD, y + 2.0, inner, 1.0);
                y += 8.0;
            }
        }
        for row in rows {
            let baseline = y + 15.0;
            self.text(PAD, baseline, row.name, SMALL, name_color(row));
            self.text(PAD + names, baseline, &row.value, VALUE, value_color(row));
            let mut end = right;
            for index in (0..3).rev() {
                self.right(end, baseline, &row.details[index], DETAIL, QUIET);
                end -= columns[index];
            }
            y += ROW;
        }
        (inner + 2.0 * PAD, y + 9.0)
    }

    fn line(&self, content: &Content) -> (f64, f64) {
        const PAD: f64 = 14.0;
        const HEIGHT: f64 = 34.0;
        const BASELINE: f64 = 22.0;
        let mut x = PAD;
        let mut first = true;
        let mut group = |x: &mut f64| {
            if !std::mem::take(&mut first) {
                self.rule(*x + 11.0, 10.0, 1.0, HEIGHT - 20.0);
                *x += 23.0;
            }
        };
        // Keeps its place while the numbers move.
        let put = |x: &mut f64, text: &str, room: &str, font: Font, color: Color| {
            *x += self.text(*x, BASELINE, text, font, color).max(self.width(room, font));
        };
        if let Some(rates) = &content.rates {
            if content.has(Item::Fps) {
                group(&mut x);
                put(&mut x, &whole(rates.fps), "000", VALUE, TEXT);
                x += 5.0;
                put(&mut x, "FPS", "", SMALL, NAME);
            }
            if content.has(Item::Low) {
                group(&mut x);
                put(&mut x, "1%", "", SMALL, NAME);
                x += 6.0;
                put(&mut x, &whole(rates.low), "000", VALUE, TEXT);
            }
            if content.has(Item::FrameTime) {
                group(&mut x);
                self.graph(x, 9.0, 74.0, HEIGHT - 18.0, &rates.graph);
                x += 82.0;
                put(&mut x, &format!("{} ms", frame_time(rates)), "00.0 ms", DETAIL, QUIET);
            }
        }
        for row in &content.rows {
            group(&mut x);
            put(&mut x, row.name, "", SMALL, name_color(row));
            x += 7.0;
            put(&mut x, &row.value, if row.name == "FAN" { "" } else { room(row) }, VALUE, value_color(row));
            for (detail, room) in row.details.iter().zip(DETAIL_ROOMS).filter(|(detail, _)| !detail.is_empty()) {
                x += 8.0;
                put(&mut x, detail, if matches!(row.name, "CPU" | "GPU") { room } else { "" }, DETAIL, QUIET);
            }
        }
        (x + PAD, HEIGHT)
    }

    fn draw(&self, content: &Content) -> (f64, f64) {
        if content.rows.is_empty() && ![Item::Fps, Item::Low, Item::FrameTime].into_iter().any(|item| content.has(item)) { return (0.0, 0.0); }
        match content.settings.layout { Layout::Card => self.card(content), Layout::Line => self.line(content) }
    }
}

fn source(cr: &Context, (red, green, blue): Color, alpha: f64) {
    cr.set_source_rgba(f64::from(red) / 255.0, f64::from(green) / 255.0, f64::from(blue) / 255.0, alpha);
}

pub(super) struct Readout {
    pub(super) window: gtk4::ApplicationWindow,
    /// In the window, or in the open panel.
    pub(super) area: DrawingArea,
    settings: Cell<Settings>,
    sensors: RefCell<Option<SensorSnapshot>>,
    frames: RefCell<FrameTimes>,
    /// The window whose frames these are, and the script's clock.
    source: Cell<(u32, f64)>,
    counted: Cell<bool>,
    /// Whether a report was drawn since the last tick.
    reported: Cell<bool>,
    content: RefCell<Option<Content>>,
    /// The content's size before it is scaled.
    size: Cell<(f64, f64)>,
    resized: OnceCell<Box<dyn Fn()>>,
}

impl Readout {
    pub(super) fn new(window: gtk4::ApplicationWindow, settings: Settings) -> Rc<Self> {
        window.set_title(Some("Victus Hub readout"));
        window.add_css_class("victus");
        click_through(&window);
        let area = DrawingArea::new();
        area.add_css_class("readout-panel");
        window.set_child(Some(&area));
        let readout = Rc::new(Self {
            window, area, settings: Cell::new(settings), sensors: RefCell::default(), frames: RefCell::default(),
            source: Cell::default(), counted: Cell::new(false), reported: Cell::new(false), content: RefCell::default(), size: Cell::default(),
            resized: OnceCell::new(),
        });
        let weak = Rc::downgrade(&readout);
        readout.area.set_draw_func(move |area, cr, _, _| if let Some(readout) = weak.upgrade() { readout.draw(area, cr); });
        // For the clock, and where nothing else asks for a new picture.
        let weak = Rc::downgrade(&readout);
        glib::timeout_add_seconds_local(1, move || {
            let Some(readout) = weak.upgrade() else { return glib::ControlFlow::Break };
            // The frames come once a second too, unless KWin dropped the script.
            if !readout.reported.take() { readout.refresh(); }
            glib::ControlFlow::Continue
        });
        readout.refresh();
        readout
    }

    pub(super) fn spot(&self) -> Spot { self.settings.get().spot }

    pub(super) fn connect_resized(&self, resized: impl Fn() + 'static) { let _ = self.resized.set(Box::new(resized)); }

    pub(super) fn apply(&self, settings: Settings) {
        self.settings.set(settings);
        self.refresh();
    }

    pub(super) fn show(&self, sensors: Option<&SensorSnapshot>) {
        // Later ones are drawn with the frames or the clock, all in one picture.
        // The compositor and the game have work with each one.
        if self.sensors.replace(sensors.cloned()).is_none() { self.refresh(); }
    }

    pub(super) fn count_frames(&self, counted: bool) {
        self.counted.set(counted);
        self.frames.borrow_mut().clear();
        self.refresh();
    }

    pub(super) fn add_frames(&self, report: &Report) {
        {
            let mut frames = self.frames.borrow_mut();
            // The clock was set back, or this is another window.
            if self.source.get().0 != report.window || report.now < self.source.get().1 { frames.clear(); }
            for time in &report.times { frames.add(*time); }
        }
        self.source.set((report.window, report.now));
        self.reported.set(true);
        self.refresh();
    }

    /// Draw again if anything on the screen changes.
    fn refresh(&self) {
        let settings = self.settings.get();
        let time = glib::DateTime::now_local().and_then(|now| now.format("%H:%M")).unwrap_or_default();
        let content = Content {
            settings,
            rows: rows(settings.show, self.sensors.borrow().as_ref(), &time),
            rates: self.counted.get().then(|| self.frames.borrow_mut().read(self.source.get().1)),
        };
        if self.content.borrow().as_ref() == Some(&content) { return; }
        let size = Pen { cr: None, layout: self.area.create_pango_layout(None), outline: false }.draw(&content);
        self.size.set(size);
        let scale = settings.size.scale();
        let (width, height) = ((size.0 * scale).ceil() as i32, (size.1 * scale).ceil() as i32);
        let resized = (self.area.content_width(), self.area.content_height()) != (width, height);
        if resized {
            self.area.set_content_width(width);
            self.area.set_content_height(height);
            // Without this a window only grows.
            self.window.set_default_size(1, 1);
        }
        *self.content.borrow_mut() = Some(content);
        self.area.queue_draw();
        if let Some(moved) = self.resized.get().filter(|_| resized) { moved(); }
    }

    fn draw(&self, area: &DrawingArea, cr: &Context) {
        let content = self.content.borrow();
        let Some(content) = content.as_ref().filter(|_| self.size.get().0 > 0.0) else { return };
        let scale = content.settings.size.scale();
        cr.scale(scale, scale);
        let (width, height) = self.size.get();
        rounded(cr, 0.0, 0.0, width, height, 12.0);
        source(cr, (22, 22, 22), f64::from(content.settings.background) / 100.0);
        let _ = cr.fill();
        Pen { cr: Some(cr), layout: area.create_pango_layout(None), outline: content.settings.background <= 50 }.draw(content);
    }

    #[cfg(test)]
    pub(super) fn content_size(&self) -> (i32, i32) { (self.area.content_width(), self.area.content_height()) }
}
