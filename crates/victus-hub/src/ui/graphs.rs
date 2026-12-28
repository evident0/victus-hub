//! The overlay's window with sensor graphs. It belongs to the panel, and stays
//! on the screen after the panel closes if it is pinned. GNOME's is in
//! `data/gnome-extension/graphs.js`, and both keep their settings in the same
//! file.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Align, Button, CheckButton, DrawingArea, GestureDrag, Label, Orientation};
use victus_core::SensorSnapshot;

use super::graph::{group_accent, CAPACITY};
use super::pages::{graphable_sensors, SensorMeta};
use super::paint;
use super::readings::{current_text, sample_value};
use super::readout::write_settings;
use super::sampler::{Sampler, User};

const GROUP: &str = "graphs";
const LEAST_WIDTH: i32 = 260;
const LEAST_HEIGHT: i32 = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GraphSettings {
    pub(crate) sensors: Vec<&'static str>,
    /// Opens with the panel, until it is closed.
    pub(crate) shown: bool,
    pub(crate) pinned: bool,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    /// Of one graph, so the window grows with each one.
    pub(crate) height: i32,
}

impl GraphSettings {
    /// Anything missing or unknown keeps its default.
    pub(crate) fn load(path: &Path) -> Self {
        let file = glib::KeyFile::new();
        let _ = file.load_from_file(path, glib::KeyFileFlags::NONE);
        let number = |key, least, default| file.integer(GROUP, key).ok().filter(|value| *value >= least).unwrap_or(default);
        let chosen = file.string(GROUP, "sensors").unwrap_or_default();
        let pinned = file.boolean(GROUP, "pinned").unwrap_or(false);
        Self {
            sensors: graphable_sensors().map(|meta| meta.key).filter(|key| chosen.split(',').any(|name| name == *key)).collect(),
            shown: file.boolean(GROUP, "shown").unwrap_or(pinned),
            pinned,
            x: number("x", 0, 24),
            y: number("y", 0, 160),
            width: number("width", LEAST_WIDTH, 460),
            height: number("height", LEAST_HEIGHT, 80),
        }
    }

    pub(crate) fn save(&self, path: &Path) -> Result<(), String> {
        write_settings(path, |file| {
            file.set_string(GROUP, "sensors", &self.sensors.join(","));
            file.set_boolean(GROUP, "shown", self.shown);
            file.set_boolean(GROUP, "pinned", self.pinned);
            for (key, value) in [("x", self.x), ("y", self.y), ("width", self.width), ("height", self.height)] {
                file.set_integer(GROUP, key, value);
            }
        })
    }

    pub(super) fn is_shown_at_login(&self) -> bool { self.pinned && !self.sensors.is_empty() }
}

struct Graph {
    meta: &'static SensorMeta,
    root: gtk4::Box,
    value: Label,
    area: DrawingArea,
    most: Label,
    samples: RefCell<VecDeque<Option<f64>>>,
    max: Cell<f64>,
    hover: Cell<Option<usize>>,
}

impl Graph {
    fn new(meta: &'static SensorMeta, height: i32) -> Rc<Self> {
        let small = |text: &str| {
            let label = Label::new(Some(text));
            label.add_css_class("graphs-small");
            label
        };
        let root = gtk4::Box::new(Orientation::Vertical, 2);
        root.set_margin_bottom(6);
        let head = gtk4::Box::new(Orientation::Horizontal, 8);
        head.append(&small(meta.name));
        let value = small("—");
        value.add_css_class("graphs-value");
        head.append(&value);
        root.append(&head);
        let body = gtk4::Box::new(Orientation::Horizontal, 6);
        let area = DrawingArea::new();
        area.set_hexpand(true);
        area.set_content_height(height);
        body.append(&area);
        let range = gtk4::Box::new(Orientation::Vertical, 0);
        let most = small(&format!("{:.0}", meta.max));
        most.set_width_chars(4);
        most.set_xalign(0.0);
        most.set_valign(Align::Start);
        most.set_vexpand(true);
        let least = small("0");
        least.set_halign(Align::Start);
        range.append(&most);
        range.append(&least);
        body.append(&range);
        root.append(&body);

        let graph = Rc::new(Self {
            meta, root, value, area, most, samples: RefCell::new(VecDeque::from(vec![None; CAPACITY])), max: Cell::new(meta.max), hover: Cell::new(None),
        });
        let weak = Rc::downgrade(&graph);
        graph.area.set_draw_func(move |_, cr, width, height| {
            let Some(graph) = weak.upgrade() else { return };
            let samples = graph.samples.borrow_mut().make_contiguous().to_vec();
            paint::sensor_chart(cr, f64::from(width), f64::from(height), &samples, 0.0, graph.max.get(), group_accent(graph.meta.group), graph.hover.get(), graph.meta.unit);
        });
        let motion = gtk4::EventControllerMotion::new();
        let weak = Rc::downgrade(&graph);
        motion.connect_motion(move |_, x, _| {
            let Some(graph) = weak.upgrade() else { return };
            let part = (x / f64::from(graph.area.width().max(1))).clamp(0.0, 1.0);
            graph.set_hover(Some((part * (CAPACITY - 1) as f64).round() as usize));
        });
        let weak = Rc::downgrade(&graph);
        motion.connect_leave(move |_| if let Some(graph) = weak.upgrade() { graph.set_hover(None); });
        graph.area.add_controller(motion);
        graph
    }

    fn set_hover(&self, index: Option<usize>) {
        if self.hover.replace(index) != index { self.area.queue_draw(); }
    }

    fn push(&self, sensors: Option<&SensorSnapshot>) {
        if let Some(total) = sensors.and_then(|sensors| sensors.ram_total_gb).filter(|_| self.meta.key == "ram-usage") {
            self.max.set(total);
            self.most.set_text(&format!("{total:.0}"));
        }
        {
            let mut samples = self.samples.borrow_mut();
            samples.pop_front();
            samples.push_back(sensors.and_then(|sensors| sample_value(sensors, self.meta.key)));
        }
        self.value.set_text(&sensors.map_or_else(|| "—".into(), |sensors| current_text(sensors, self.meta.key, 0)));
        self.area.queue_draw();
    }
}

type Report = dyn Fn(&str);

pub(super) struct Graphs {
    path: PathBuf,
    sampler: Rc<Sampler>,
    settings: RefCell<GraphSettings>,
    pub(super) root: gtk4::Box,
    title: gtk4::Box,
    pub(super) pin: Button,
    pub(super) close: Button,
    rows: gtk4::Box,
    foot: gtk4::Box,
    charts: RefCell<Vec<Rc<Graph>>>,
    pub(super) open: Cell<bool>,
    /// The panel's window, while it is open.
    layer: RefCell<Option<gtk4::Overlay>>,
    report: RefCell<Option<Rc<Report>>>,
    /// Size of the monitor.
    space: Cell<(i32, i32)>,
    /// What one graph gets, which is less than wanted on a small monitor.
    height: Cell<i32>,
}

impl Graphs {
    pub(super) fn new(sampler: Rc<Sampler>, path: PathBuf) -> Rc<Self> {
        let settings = GraphSettings::load(&path);
        let root = gtk4::Box::new(Orientation::Vertical, 0);
        root.add_css_class("graphs-panel");
        root.set_halign(Align::Start);
        root.set_valign(Align::Start);
        let title = gtk4::Box::new(Orientation::Horizontal, 6);
        title.set_margin_bottom(6);
        let handle = Label::new(Some("Graphs"));
        handle.add_css_class("title");
        handle.set_hexpand(true);
        handle.set_xalign(0.0);
        handle.set_cursor_from_name(Some("move"));
        let pin = small_button("Pin");
        let close = small_button("✕");
        close.update_property(&[gtk4::accessible::Property::Label("Close graphs")]);
        title.append(&handle);
        title.append(&pin);
        title.append(&close);
        root.append(&title);
        let rows = gtk4::Box::new(Orientation::Vertical, 0);
        root.append(&rows);
        let foot = gtk4::Box::new(Orientation::Horizontal, 0);
        let hint = Label::new(Some("Drag the title to move"));
        hint.add_css_class("graphs-small");
        hint.set_hexpand(true);
        hint.set_xalign(0.0);
        let grip = Label::new(Some("◢"));
        grip.add_css_class("graphs-grip");
        grip.set_cursor_from_name(Some("se-resize"));
        foot.append(&hint);
        foot.append(&grip);
        root.append(&foot);

        let height = Cell::new(settings.height);
        let graphs = Rc::new(Self {
            path, sampler, settings: RefCell::new(settings), root, title, pin, close, rows, foot, charts: RefCell::default(), open: Cell::new(false),
            layer: RefCell::default(), report: RefCell::default(), space: Cell::new((0, 0)), height,
        });
        let weak = Rc::downgrade(&graphs);
        graphs.pin.connect_clicked(move |_| {
            let Some(graphs) = weak.upgrade() else { return };
            let pinned = !graphs.settings.borrow().pinned;
            graphs.settings.borrow_mut().pinned = pinned;
            graphs.mark_pin();
            graphs.save();
        });
        let weak = Rc::downgrade(&graphs);
        graphs.close.connect_clicked(move |_| {
            let Some(graphs) = weak.upgrade() else { return };
            graphs.forget();
            graphs.hide();
            graphs.save();
        });
        graphs.on_drag(&handle, |graphs, start, x, y| {
            {
                let mut settings = graphs.settings.borrow_mut();
                (settings.x, settings.y) = (start.x + x, start.y + y);
            }
            let place = graphs.fit();
            let mut settings = graphs.settings.borrow_mut();
            (settings.x, settings.y) = place;
        });
        graphs.on_drag(&grip, |graphs, start, x, y| {
            let count = i32::try_from(graphs.charts.borrow().len()).unwrap_or(1).max(1);
            let (space, extra) = (graphs.space.get(), graphs.extra());
            {
                let mut settings = graphs.settings.borrow_mut();
                settings.width = (start.width + x).min(space.0 - start.x).max(LEAST_WIDTH);
                settings.height = (start.height + y / count).min((space.1 - start.y - extra) / count).max(LEAST_HEIGHT);
            }
            graphs.fit();
        });
        graphs
    }

    pub(super) fn settings(&self) -> GraphSettings { self.settings.borrow().clone() }

    /// The panel opened in a window that covers its monitor.
    pub(super) fn enter(self: &Rc<Self>, layer: &gtk4::Overlay, report: impl Fn(&str) + 'static) {
        *self.layer.borrow_mut() = Some(layer.clone());
        *self.report.borrow_mut() = Some(Rc::new(report));
        if self.open.get() { self.attach(layer); }
        // The size is known once the window is on a monitor.
        let weak = Rc::downgrade(self);
        layer.add_tick_callback(move |layer, _| {
            let Some(graphs) = weak.upgrade() else { return glib::ControlFlow::Break };
            let size = (layer.width(), layer.height());
            if size.0 <= 1 || size.1 <= 1 { return glib::ControlFlow::Continue; }
            if graphs.space.replace(size) != size && graphs.open.get() { graphs.fit(); }
            glib::ControlFlow::Break
        });
    }

    /// The panel is closing. Returns whether the graphs stay.
    pub(super) fn leave(&self) -> bool {
        if let Some(layer) = self.layer.take() && self.open.get() { layer.remove_overlay(&self.root); }
        self.report.take();
        let stay = self.open.get() && self.settings.borrow().pinned;
        if !stay { self.hide(); }
        stay
    }

    fn attach(&self, layer: &gtk4::Overlay) {
        self.title.set_visible(true);
        self.foot.set_visible(true);
        layer.add_overlay(&self.root);
        self.fit();
    }

    /// Fill a window of its own, and return where it goes.
    pub(super) fn show_above(self: &Rc<Self>, window: &gtk4::ApplicationWindow, monitor: Option<(i32, i32)>) -> (i32, i32) {
        if let Some(size) = monitor { self.space.set(size); }
        self.show();
        self.title.set_visible(true);
        self.foot.set_visible(true);
        window.set_child(Some(&self.root));
        let (x, y) = self.fit();
        // The graphs stay where they are when the title goes.
        let title = self.title.measure(Orientation::Vertical, -1).1;
        self.root.set_margin_start(0);
        self.root.set_margin_top(0);
        self.title.set_visible(false);
        self.foot.set_visible(false);
        for graph in self.charts.borrow().iter() { graph.set_hover(None); }
        (x, y + title)
    }

    /// Show the graphs chosen before, if there are any.
    pub(super) fn show(self: &Rc<Self>) {
        if self.settings.borrow().sensors.is_empty() || self.open.replace(true) { return; }
        self.mark_pin();
        self.sync();
        let layer = self.layer.borrow().clone();
        if let Some(layer) = layer { self.attach(&layer); }
        let before = std::mem::replace(&mut self.settings.borrow_mut().shown, true);
        if !before { self.save(); }
    }

    /// Do not open the window with the panel any more.
    fn forget(&self) {
        let mut settings = self.settings.borrow_mut();
        settings.shown = false;
        settings.pinned = false;
    }

    fn hide(&self) {
        if !self.open.replace(false) { return; }
        self.sampler.remove(User::Graphs);
        if let Some(layer) = self.layer.borrow().as_ref() { layer.remove_overlay(&self.root); }
        for graph in self.charts.take() { self.rows.remove(&graph.root); }
    }

    pub(super) fn choose(self: &Rc<Self>, key: &str, on: bool) {
        let sensors = {
            let settings = self.settings.borrow();
            graphable_sensors().map(|meta| meta.key).filter(|name| if *name == key { on } else { settings.sensors.contains(name) }).collect::<Vec<_>>()
        };
        let none = sensors.is_empty();
        self.settings.borrow_mut().sensors = sensors;
        if none {
            self.forget();
            self.hide();
        } else if self.open.get() {
            self.sync();
            self.fit();
        } else {
            self.show();
        }
        self.save();
    }

    /// One graph for each chosen sensor. Those already there keep their past.
    fn sync(self: &Rc<Self>) {
        let chosen = self.settings.borrow().sensors.clone();
        let mut before = self.charts.take();
        let mut graphs = Vec::new();
        for meta in graphable_sensors().filter(|meta| chosen.contains(&meta.key)) {
            let graph = if let Some(index) = before.iter().position(|graph| graph.meta.key == meta.key) {
                before.swap_remove(index)
            } else {
                let graph = Graph::new(meta, self.height.get());
                self.rows.append(&graph.root);
                graph
            };
            self.rows.reorder_child_after(&graph.root, graphs.last().map(|graph: &Rc<Graph>| &graph.root));
            graphs.push(graph);
        }
        for graph in before { self.rows.remove(&graph.root); }
        *self.charts.borrow_mut() = graphs;
        let weak = Rc::downgrade(self);
        self.sampler.set(User::Graphs, &chosen, 1, move |sensors| {
            let Some(graphs) = weak.upgrade() else { return };
            for graph in graphs.charts.borrow().iter() { graph.push(sensors); }
        });
    }

    fn mark_pin(&self) {
        let pinned = self.settings.borrow().pinned;
        self.pin.set_label(if pinned { "Pinned" } else { "Pin" });
        if pinned { self.pin.add_css_class("on"); } else { self.pin.remove_css_class("on"); }
    }

    /// Height of everything but the graphs themselves.
    fn extra(&self) -> i32 {
        let count = i32::try_from(self.charts.borrow().len()).unwrap_or(0);
        self.root.measure(Orientation::Vertical, -1).1 - self.root.margin_top() - count * self.height.get()
    }

    /// Size and place the window, and return its place. Graphs get lower when
    /// the monitor is too small for them.
    fn fit(&self) -> (i32, i32) {
        let settings = self.settings.borrow();
        let (width, height) = self.space.get();
        // Not known yet, so nothing is moved.
        let (width, height) = if width > 1 { (width, height) } else { (i32::MAX, i32::MAX) };
        let graphs = self.charts.borrow();
        let count = i32::try_from(graphs.len()).unwrap_or(1).max(1);
        let extra = self.extra();
        let own = settings.width.min(width);
        self.height.set(settings.height.min((height - extra) / count).max(8));
        for graph in graphs.iter() { graph.area.set_content_height(self.height.get()); }
        self.root.set_width_request(own);
        let x = settings.x.min(width - own).max(0);
        let y = settings.y.min(height - extra - count * self.height.get()).max(0);
        self.root.set_margin_start(x);
        self.root.set_margin_top(y);
        (x, y)
    }

    fn save(&self) {
        let result = self.settings.borrow().save(&self.path);
        let report = self.report.borrow().clone();
        if let Some(report) = report { report(&result.err().unwrap_or_default()); }
    }

    /// `moved` gets the settings from before the drag, and the distance.
    fn on_drag(self: &Rc<Self>, handle: &Label, moved: impl Fn(&Rc<Self>, &GraphSettings, i32, i32) + 'static) {
        // The handle moves along, so places are taken in the window.
        let place = |gesture: &GestureDrag, x: f64, y: f64| {
            let widget = gesture.widget()?;
            let point = widget.compute_point(&widget.root()?, &gtk4::graphene::Point::new(x as f32, y as f32))?;
            Some((f64::from(point.x()), f64::from(point.y())))
        };
        let gesture = GestureDrag::new();
        let start = Rc::new(RefCell::new(None::<(GraphSettings, (f64, f64))>));
        let (weak, begun) = (Rc::downgrade(self), Rc::clone(&start));
        gesture.connect_drag_begin(move |gesture, x, y| {
            let (Some(graphs), Some(from)) = (weak.upgrade(), place(gesture, x, y)) else { return };
            gesture.set_state(gtk4::EventSequenceState::Claimed);
            let settings = GraphSettings { height: graphs.height.get(), ..graphs.settings() };
            *begun.borrow_mut() = Some((settings, from));
        });
        let weak = Rc::downgrade(self);
        gesture.connect_drag_update(move |gesture, x, y| {
            let (Some(graphs), Some(from)) = (weak.upgrade(), gesture.start_point()) else { return };
            let Some(at) = place(gesture, from.0 + x, from.1 + y) else { return };
            let start = start.borrow();
            let Some((settings, from)) = start.as_ref() else { return };
            moved(&graphs, settings, paint::round_i32(at.0 - from.0), paint::round_i32(at.1 - from.1));
        });
        let weak = Rc::downgrade(self);
        gesture.connect_drag_end(move |_, _, _| if let Some(graphs) = weak.upgrade() { graphs.save(); });
        handle.add_controller(gesture);
    }
}

pub(super) fn small_button(text: &str) -> Button {
    let button = Button::with_label(text);
    button.add_css_class("graphs-button");
    button
}

/// A box beside the panel, and the button that closes it.
pub(super) fn side_box(name: &str) -> (gtk4::Box, Button) {
    let root = gtk4::Box::new(Orientation::Vertical, 0);
    root.add_css_class("graphs-panel");
    root.set_halign(Align::End);
    root.set_valign(Align::Start);
    let head = gtk4::Box::new(Orientation::Horizontal, 12);
    head.set_margin_bottom(6);
    let title = Label::new(Some(name));
    title.add_css_class("title");
    title.set_hexpand(true);
    title.set_xalign(0.0);
    head.append(&title);
    let close = small_button("✕");
    close.update_property(&[gtk4::accessible::Property::Label("Close list")]);
    head.append(&close);
    root.append(&head);
    (root, close)
}

/// The list of sensors with a check box for each, and its close button.
pub(super) fn picker(graphs: &Rc<Graphs>) -> (gtk4::Box, Button, Vec<CheckButton>) {
    let (root, close) = side_box("Graph sensors");
    let chosen = graphs.settings().sensors;
    let checks = graphable_sensors().map(|meta| {
        let check = CheckButton::with_label(meta.name);
        check.add_css_class("graphs-check");
        check.set_active(chosen.contains(&meta.key));
        let weak = Rc::downgrade(graphs);
        check.connect_toggled(move |check| if let Some(graphs) = weak.upgrade() { graphs.choose(meta.key, check.is_active()); });
        root.append(&check);
        check
    }).collect();
    (root, close, checks)
}

#[cfg(test)]
#[path = "../../../../tests/rust/victus-hub/ui/graphs.rs"]
mod tests;
