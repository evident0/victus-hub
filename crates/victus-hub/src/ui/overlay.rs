//! The panel opened over games and other apps: power mode, fan mode, and
//! temperatures. GNOME draws the same panel in `data/gnome-extension`.

use std::cell::{Cell, OnceCell, RefCell};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

use gtk4::gio;
use gtk4::glib::{self, Propagation};
use gtk4::prelude::*;
use gtk4::{Align, Button, Label, Orientation, ProgressBar};
use serde_json::Value;
use victus_core::{
    config_from_value, config_to_value, parse_sensors_response, parse_status_response, transact, FanConfig,
    FanMode, SensorSnapshot, DEFAULT_SOCKET, HOME_PAGE_KEYS, PROFILE_WARNING,
};

use super::frames::FrameCounter;
use super::graphs::{picker, small_button, GraphSettings, Graphs};
use super::kwin::{Areas, Script};
use super::labels::{accent_rgb, mode_name};
use super::paint;
use super::readings::{temp_text, vital_detail};
use super::readout::{settings_path, Settings, Spot};
use super::readout_choices::Choices;
use super::readout_place::{place, size_of, Area, Holder};
use super::readout_view::Readout;
use super::sampler::{Sampler, User};
use super::shell::{configure_font_rendering, have_display, install_css, prepare_fonts};
use super::widgets;

const APP_ID: &str = "io.github.evident0.VictusHub.Overlay";

/// Where `attach` puts a window: above all others in each case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Over the whole monitor, with the keyboard and the mouse.
    Panel,
    /// At an edge beside the desktop's own panels, without taking any input.
    /// Across and down, -1 is left or top, 0 the middle, and 1 right or bottom.
    Edge { across: i32, down: i32, monitor: Option<gtk4::gdk::Monitor> },
    /// At a place on a monitor, without taking any input.
    At { x: i32, y: i32, monitor: Option<gtk4::gdk::Monitor> },
}

type Attach = dyn Fn(&gtk4::ApplicationWindow, &Place) -> Result<(), String>;

/// What this process has on screen. The panel comes and goes with the key, and
/// the readout and the graphs stay while they are pinned.
struct Overlay {
    app: libadwaita::Application,
    socket: PathBuf,
    attach: Box<Attach>,
    /// Weak, because a closed window is destroyed only once nobody holds it.
    panel: glib::WeakRef<gtk4::ApplicationWindow>,
    readout: RefCell<Option<Rc<Readout>>>,
    sampler: Rc<Sampler>,
    graphs: Rc<Graphs>,
    /// The readout in the panel, while that is open.
    holder: RefCell<Option<Rc<Holder>>>,
    /// Where the panel was last, and what is pinned with it.
    monitor: RefCell<Option<gtk4::gdk::Monitor>>,
    /// What KDE's panels leave of the monitors.
    areas: RefCell<Areas>,
    /// The window of pinned graphs, while the panel is closed.
    above: RefCell<Option<gtk4::ApplicationWindow>>,
    frames: RefCell<Option<FrameCounter>>,
    stacking: RefCell<Option<Script>>,
    failure: RefCell<Option<String>>,
    shown: Cell<bool>,
}

/// Open the panel, or close the one that is open. With `--readout`, show only
/// what is pinned, which is what the tray runs at login. With `--quit`, close
/// everything. `attach` puts a window above all others, and moves one that is
/// already there.
pub fn run(attach: impl Fn(&gtk4::ApplicationWindow, &Place) -> Result<(), String> + 'static) -> Result<(), String> {
    match std::env::args().nth(1).as_deref() {
        Some("--readout") if !Settings::load(&settings_path()).pinned && !GraphSettings::load(&settings_path()).is_shown_at_login() => return Ok(()),
        None | Some("--quit" | "--readout") => {}
        Some(_) => return Err("usage: victus-hub-overlay [--readout | --quit]".into()),
    }
    if !have_display() { return Err("no display".into()); }
    let _fonts = prepare_fonts();
    let socket = std::env::var_os("VICTUS_HUB_SOCKET").map_or_else(|| PathBuf::from(DEFAULT_SOCKET), PathBuf::from);
    let app = libadwaita::Application::new(Some(APP_ID), gio::ApplicationFlags::HANDLES_COMMAND_LINE);
    // Widgets can be made only once GTK has started.
    let slot = Rc::new(OnceCell::<Rc<Overlay>>::new());
    let (made, own_socket, attach) = (Rc::clone(&slot), socket.clone(), RefCell::new(Some(Box::new(attach) as Box<Attach>)));
    app.connect_startup(move |app| {
        let Some(attach) = attach.take() else { return };
        let sampler = Sampler::new(own_socket.clone());
        let overlay = Rc::new(Overlay {
            app: app.clone(), socket: own_socket.clone(), attach, panel: glib::WeakRef::new(), readout: RefCell::default(),
            holder: RefCell::default(), monitor: RefCell::default(), areas: RefCell::default(),
            graphs: Graphs::new(Rc::clone(&sampler), settings_path()), sampler, above: RefCell::default(), frames: RefCell::default(),
            stacking: RefCell::default(), failure: RefCell::default(), shown: Cell::new(false),
        });
        overlay.start_stacking();
        let _ = made.set(overlay);
        libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark);
        configure_font_rendering();
    });
    let handler = Rc::clone(&slot);
    app.connect_command_line(move |app, command| {
        let Some(handler) = handler.get() else { return glib::ExitCode::FAILURE };
        let result = match command.arguments().get(1).and_then(|argument| argument.to_str()) {
            Some("--quit") => { app.quit(); Ok(()) }
            Some("--readout") => handler.show_pinned(),
            _ => handler.toggle(),
        };
        if let Err(error) = result { *handler.failure.borrow_mut() = Some(error); }
        glib::ExitCode::SUCCESS
    });
    let code = app.run();
    // Empty when another process already runs and was asked instead.
    if let Some(overlay) = slot.get() {
        // KWin puts the game back when the panel's window goes, which has to
        // happen before the script does.
        if let Some(window) = overlay.panel.upgrade() { window.destroy(); }
        if let Some(display) = gtk4::gdk::Display::default() { display.sync(); }
        overlay.stacking.take();
        overlay.frames.take();
        // Without a reader the daemon lets the GPU sleep again.
        if overlay.shown.get() { let _ = transact(&socket, "sensors", Duration::from_secs(1)); }
        if let Some(error) = overlay.failure.take() { return Err(error); }
    }
    if code == glib::ExitCode::SUCCESS { Ok(()) } else { Err(format!("GTK exited with status {}", code.get())) }
}

impl Overlay {
    fn window(&self, place: &Place) -> Result<gtk4::ApplicationWindow, String> {
        let window = gtk4::ApplicationWindow::new(&self.app);
        if let Err(error) = (self.attach)(&window, place) {
            window.destroy();
            return Err(error);
        }
        install_css(&window, &gtk4::CssProvider::new());
        self.shown.set(true);
        Ok(window)
    }

    fn start_stacking(self: &Rc<Self>) {
        let Some(bus) = self.app.dbus_connection() else { return };
        let weak = Rc::downgrade(self);
        let script = Script::stacking(&bus, move |areas| {
            let Some(overlay) = weak.upgrade() else { return };
            if overlay.areas.replace(areas) == *overlay.areas.borrow() { return; }
            if let Some(holder) = overlay.holder.borrow().as_ref() { holder.arrange(); }
        });
        match script {
            Ok(script) => *self.stacking.borrow_mut() = Some(script),
            Err(error) => eprintln!("victus-hub-overlay: {error}"),
        }
    }

    /// Everything that stays without the panel.
    fn show_pinned(self: &Rc<Self>) -> Result<(), String> {
        self.show_readout(Settings::load(&settings_path()))?;
        if self.panel.upgrade().is_none() && self.above.borrow().is_none() && self.graphs.settings().is_shown_at_login() { self.show_graphs(None)?; }
        Ok(())
    }

    fn toggle(self: &Rc<Self>) -> Result<(), String> {
        if let Some(window) = self.panel.upgrade() {
            window.close();
            return Ok(());
        }
        let settings = Settings::load(&settings_path());
        let window = self.window(&Place::Panel)?;
        let panel = fill(&window, self.socket.clone());
        let weak = Rc::downgrade(self);
        panel.connect_readout(settings, move |settings| {
            let Some(overlay) = weak.upgrade() else { return Ok(()) };
            overlay.show_readout(settings)?;
            settings.save(&settings_path())
        });
        if self.graphs.settings().shown { self.graphs.show(); }
        let above = self.above.take();
        if let Some(above) = &above { above.set_child(None::<&gtk4::Widget>); }
        panel.connect_graphs(&self.graphs);
        let holder = panel.holder(self);
        window.connect_realize(move |window| {
            // It is not known before which monitor this is.
            let holder = Rc::clone(&holder);
            if let Some(surface) = window.surface() { surface.connect_enter_monitor(move |_, _| holder.arrange()); }
        });
        window.present();
        if let Some(above) = above { above.close(); }
        if let Err(error) = self.show_readout(settings) { panel.show_status(&error); }
        let weak = Rc::downgrade(&panel);
        self.sampler.set(User::Panel, HOME_PAGE_KEYS, 1, move |sensors| {
            // A lost daemon is reported by `follow_state`.
            if let (Some(panel), Some(sensors)) = (weak.upgrade(), sensors) { panel.show_sensors(sensors); }
        });
        glib::spawn_future_local(follow_state(Rc::downgrade(&panel)));
        let weak = Rc::downgrade(self);
        window.connect_close_request(move |window| {
            let Some(overlay) = weak.upgrade() else { return Propagation::Proceed };
            overlay.sampler.remove(User::Panel);
            let monitor = monitor_of(window);
            *overlay.monitor.borrow_mut() = monitor.clone();
            let report = |result: Result<(), String>| if let Err(error) = result { eprintln!("victus-hub-overlay: {error}"); };
            // Before this window is gone, as the program ends with its last one.
            if let Some(holder) = overlay.holder.take() { holder.release(); }
            report(overlay.place_readout());
            if overlay.graphs.leave() { report(overlay.show_graphs(monitor)); }
            Propagation::Proceed
        });
        // The window owns the panel's widgets, and this keeps the rest.
        window.connect_destroy(move |_| { let _ = &panel; });
        self.panel.set(Some(&window));
        Ok(())
    }

    /// Give pinned graphs a window of their own. The desktop chooses the
    /// monitor if there is none.
    fn show_graphs(&self, monitor: Option<gtk4::gdk::Monitor>) -> Result<(), String> {
        let window = gtk4::ApplicationWindow::new(&self.app);
        window.set_title(Some("Victus Hub graphs"));
        window.add_css_class("victus");
        click_through(&window);
        install_css(&window, &gtk4::CssProvider::new());
        let known = monitor.clone().or_else(|| RootExt::display(&window).monitors().item(0).and_downcast());
        let size = known.map(|monitor| (monitor.geometry().width(), monitor.geometry().height()));
        let (x, y) = self.graphs.show_above(&window, size);
        (self.attach)(&window, &Place::At { x, y, monitor })?;
        self.shown.set(true);
        window.present();
        *self.above.borrow_mut() = Some(window);
        Ok(())
    }

    fn show_readout(self: &Rc<Self>, settings: Settings) -> Result<(), String> {
        if !settings.pinned {
            let open = self.readout.take();
            self.sampler.remove(User::Readout);
            self.frames.take();
            if let Some(holder) = self.holder.borrow().as_ref() { holder.release(); }
            if let Some(readout) = open { readout.window.close(); }
            return Ok(());
        }
        let open = self.readout.borrow().clone();
        let readout = if let Some(readout) = open {
            readout.apply(settings);
            readout
        } else {
            let (across, down) = settings.spot.sides();
            let readout = Readout::new(self.window(&Place::Edge { across, down, monitor: None })?, settings);
            let weak = Rc::downgrade(self);
            // One that was moved is kept on the monitor.
            readout.connect_resized(move || if let Some(overlay) = weak.upgrade() && let Err(error) = overlay.place_readout() {
                eprintln!("victus-hub-overlay: {error}");
            });
            readout
        };
        let weak = Rc::downgrade(&readout);
        let keys = settings.show.sensor_keys();
        if keys.is_empty() { self.sampler.remove(User::Readout); } else {
            self.sampler.set(User::Readout, &keys, 2, move |sensors| if let Some(readout) = weak.upgrade() { readout.show(sensors); });
        }
        if !settings.show.wants_frames() {
            self.frames.take();
        } else if let Some(bus) = self.app.dbus_connection().filter(|_| self.frames.borrow().is_none()) {
            let (counted, shown) = (Rc::downgrade(&readout), Rc::downgrade(&readout));
            let counter = FrameCounter::start(&bus, move |available| if let Some(readout) = counted.upgrade() { readout.count_frames(available); },
                move |report| if let Some(readout) = shown.upgrade() { readout.add_frames(report); });
            match counter {
                Ok(counter) => *self.frames.borrow_mut() = Some(counter),
                Err(error) => eprintln!("victus-hub-overlay: frame counter: {error}"),
            }
        }
        *self.readout.borrow_mut() = Some(readout);
        self.place_readout()
    }

    /// Put the readout into the open panel, or into its own window.
    fn place_readout(&self) -> Result<(), String> {
        let Some(readout) = self.readout.borrow().clone() else { return Ok(()) };
        let window = &readout.window;
        if let Some(holder) = self.holder.borrow().as_ref() {
            if window.child().is_some() {
                window.set_visible(false);
                window.set_child(None::<&gtk4::Widget>);
            }
            holder.hold(&readout.area, readout.spot());
            return Ok(());
        }
        if window.child().is_none() { window.set_child(Some(&readout.area)); }
        let monitor = self.monitor.borrow().clone().filter(gtk4::gdk::Monitor::is_valid);
        let place = match readout.spot() {
            spot @ Spot::At(..) => {
                let known = monitor.clone().or_else(|| monitor_of(window)).or_else(|| RootExt::display(window).monitors().item(0).and_downcast());
                let Some(size) = known.map(|monitor| (monitor.geometry().width(), monitor.geometry().height())) else { return Ok(()) };
                let (x, y) = place(spot, size_of(&readout.area), size, Area::whole(size));
                Place::At { x, y, monitor }
            }
            spot => {
                let (across, down) = spot.sides();
                Place::Edge { across, down, monitor }
            }
        };
        (self.attach)(window, &place)?;
        window.set_visible(true);
        Ok(())
    }
}

fn monitor_of(window: &gtk4::ApplicationWindow) -> Option<gtk4::gdk::Monitor> {
    RootExt::display(window).monitor_at_surface(&window.surface()?)
}

/// Clicks and keys go to what is behind the window.
pub(super) fn click_through(window: &gtk4::ApplicationWindow) {
    window.set_decorated(false);
    window.set_focusable(false);
    window.add_css_class("readout");
    window.connect_map(|window| {
        if let Some(surface) = window.surface() { surface.set_input_region(&gtk4::cairo::Region::create()); }
    });
}

pub(super) struct Vital {
    pub(super) temp: Label,
    pub(super) usage: Label,
    pub(super) bar: ProgressBar,
    pub(super) detail: Label,
}

pub(super) struct Panel {
    pub(super) root: gtk4::Box,
    pub(super) cpu: Vital,
    pub(super) gpu: Vital,
    pub(super) ram: Label,
    pub(super) ram_bar: ProgressBar,
    pub(super) profiles: Vec<Button>,
    pub(super) fans: Vec<(FanMode, Button)>,
    pub(super) status: Label,
    /// "Off", then the places.
    pub(super) spots: Vec<Button>,
    pub(super) readout_title: Label,
    /// Opens the choices for the readout.
    pub(super) customize: Button,
    readout: RefCell<Option<Rc<ReadoutControl>>>,
    pub(super) choices: RefCell<Option<Choices>>,
    pub(super) graph: Button,
    actions: gtk4::Box,
    /// Covers the monitor. The graphs have a place of their own in it.
    layer: gtk4::Overlay,
    /// The box beside the panel.
    pub(super) side: RefCell<Option<(Side, gtk4::Box)>>,
    socket: PathBuf,
    profile: Cell<Option<i32>>,
    fan: RefCell<FanConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Sensors,
    Readout,
}

struct ReadoutControl {
    settings: Cell<Settings>,
    /// Shows and saves what was chosen.
    changed: Box<dyn Fn(Settings) -> Result<(), String>>,
}

/// Put the panel in a corner of the otherwise empty window. Escape and a click
/// beside the panel close the overlay.
pub(super) fn fill(window: &gtk4::ApplicationWindow, socket: PathBuf) -> Rc<Panel> {
    window.set_title(Some("Victus Hub overlay"));
    window.set_decorated(false);
    window.add_css_class("victus");
    window.add_css_class("overlay");
    let panel = build(socket);
    let space = gtk4::Box::new(Orientation::Vertical, 0);
    space.add_css_class("overlay-space");
    space.append(&panel.root);
    panel.layer.set_child(Some(&space));
    window.set_child(Some(&panel.layer));

    let click = gtk4::GestureClick::new();
    let (weak, inner) = (window.downgrade(), panel.root.downgrade());
    click.connect_pressed(move |gesture, _, x, y| {
        let (Some(window), Some(inner), Some(space)) = (weak.upgrade(), inner.upgrade(), gesture.widget()) else { return };
        let point = gtk4::graphene::Point::new(x as f32, y as f32);
        let inside = space.compute_point(&inner, &point).is_some_and(|at| inner.contains(f64::from(at.x()), f64::from(at.y())));
        if !inside { window.close(); }
    });
    space.add_controller(click);
    let keys = gtk4::EventControllerKey::new();
    let weak = window.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key != gtk4::gdk::Key::Escape { return Propagation::Proceed; }
        if let Some(window) = weak.upgrade() { window.close(); }
        Propagation::Stop
    });
    window.add_controller(keys);
    let weak = window.downgrade();
    let open = widgets::pill("Open Victus Hub");
    open.set_hexpand(true);
    open.connect_clicked(move |_| {
        let Some(window) = weak.upgrade() else { return };
        open_app(&window);
        window.close();
    });
    panel.actions.append(&open);
    panel
}

fn build(socket: PathBuf) -> Rc<Panel> {
    let root = gtk4::Box::new(Orientation::Vertical, 0);
    root.add_css_class("overlay-panel");
    root.set_halign(Align::End);
    root.set_valign(Align::Start);

    let head = gtk4::Box::new(Orientation::Horizontal, 0);
    let title = Label::new(Some("Victus Hub"));
    title.add_css_class("title");
    title.set_hexpand(true);
    title.set_halign(Align::Start);
    let hint = Label::new(Some("Esc to close"));
    hint.add_css_class("sub");
    head.append(&title);
    head.append(&hint);
    root.append(&head);

    let vitals = gtk4::Box::new(Orientation::Horizontal, 12);
    vitals.set_homogeneous(true);
    vitals.set_margin_top(16);
    let cpu = vital(&vitals, "CPU");
    let gpu = vital(&vitals, "GPU");
    root.append(&vitals);

    let ram_row = gtk4::Box::new(Orientation::Horizontal, 0);
    ram_row.set_margin_top(14);
    ram_row.append(&section("Memory"));
    let ram = Label::new(Some("—"));
    ram.add_css_class("mono");
    ram_row.append(&ram);
    root.append(&ram_row);
    let ram_bar = bar();
    root.append(&ram_bar);

    let title = section("Power mode");
    title.set_margin_top(20);
    root.append(&title);
    let (row, profiles) = widgets::segment(&[0, 1, 2].map(mode_name));
    row.set_margin_top(8);
    root.append(&row);

    let title = section("Fans");
    title.set_margin_top(16);
    root.append(&title);
    let modes = [FanMode::Auto, FanMode::Smart, FanMode::Max, FanMode::Custom];
    let (row, buttons) = widgets::segment(&modes.map(FanMode::label));
    row.set_margin_top(8);
    root.append(&row);

    let head = gtk4::Box::new(Orientation::Horizontal, 0);
    head.set_margin_top(12);
    let readout_title = section("Pinned readout");
    head.append(&readout_title);
    let customize = small_button("Customize");
    head.append(&customize);
    root.append(&head);
    let mut choices = vec!["Off"];
    choices.extend(Spot::BUTTONS.map(|(_, arrow, _)| arrow));
    let (row, spots) = widgets::segment(&choices);
    for ((_, _, name), button) in Spot::BUTTONS.into_iter().zip(&spots[1..]) {
        button.update_property(&[gtk4::accessible::Property::Label(name)]);
    }
    row.set_margin_top(8);
    root.append(&row);

    let status = Label::new(None);
    status.add_css_class("warn");
    status.set_wrap(true);
    status.set_xalign(0.0);
    status.set_max_width_chars(40);
    status.set_margin_top(12);
    status.set_visible(false);
    root.append(&status);

    let actions = gtk4::Box::new(Orientation::Horizontal, 8);
    actions.set_homogeneous(true);
    actions.set_margin_top(18);
    let graph = widgets::pill("Graph sensors");
    graph.set_hexpand(true);
    actions.append(&graph);
    root.append(&actions);

    let panel = Rc::new(Panel {
        root, cpu, gpu, ram, ram_bar, profiles, readout_title, fans: modes.into_iter().zip(buttons).collect(), status, spots, customize, graph, actions, socket,
        layer: gtk4::Overlay::new(), side: RefCell::default(), readout: RefCell::default(), choices: RefCell::default(),
        profile: Cell::new(None), fan: RefCell::new(FanConfig::default()),
    });
    for (index, button) in (0..).zip(&panel.profiles) {
        let weak = Rc::downgrade(&panel);
        button.connect_clicked(move |_| { if let Some(panel) = weak.upgrade() { panel.choose_profile(index); } });
    }
    for (mode, button) in &panel.fans {
        let (weak, mode) = (Rc::downgrade(&panel), *mode);
        button.connect_clicked(move |_| { if let Some(panel) = weak.upgrade() { panel.choose_fan(mode); } });
    }
    panel
}

fn section(text: &str) -> Label {
    let label = Label::new(Some(text));
    label.add_css_class("sub");
    label.set_halign(Align::Start);
    label.set_hexpand(true);
    label
}

fn bar() -> ProgressBar {
    let bar = ProgressBar::new();
    bar.set_margin_top(8);
    bar
}

fn vital(parent: &gtk4::Box, name: &str) -> Vital {
    let tile = gtk4::Box::new(Orientation::Vertical, 0);
    tile.add_css_class("overlay-tile");
    let head = gtk4::Box::new(Orientation::Horizontal, 0);
    head.append(&section(name));
    let usage = Label::new(Some("—"));
    usage.add_css_class("mono");
    head.append(&usage);
    tile.append(&head);
    let value = gtk4::Box::new(Orientation::Horizontal, 4);
    let temp = Label::new(Some("—"));
    temp.add_css_class("overlay-temp");
    let unit = Label::new(Some("°C"));
    unit.add_css_class("unit");
    unit.set_valign(Align::Baseline);
    temp.set_valign(Align::Baseline);
    value.append(&temp);
    value.append(&unit);
    tile.append(&value);
    let bar = bar();
    tile.append(&bar);
    let detail = Label::new(None);
    detail.add_css_class("mono");
    detail.set_halign(Align::Start);
    detail.set_margin_top(8);
    tile.append(&detail);
    parent.append(&tile);
    Vital { temp, usage, bar, detail }
}

impl Vital {
    fn show(&self, temp: Option<f64>, usage: Option<f64>, power: &str, fan: &str) {
        self.temp.set_text(&temp_text(temp));
        if temp.is_some_and(|temp| temp > 95.0) { self.temp.add_css_class("hot"); } else { self.temp.remove_css_class("hot"); }
        self.usage.set_text(&usage.map_or_else(|| "—".into(), |usage| format!("{usage:.0}%")));
        self.bar.set_fraction(fraction(usage));
        self.detail.set_text(&vital_detail(power, fan));
    }
}

fn fraction(percent: Option<f64>) -> f64 {
    (percent.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0)
}

impl Panel {
    pub(super) fn show_sensors(&self, sensors: &SensorSnapshot) {
        self.cpu.show(sensors.cpu_temp_c, sensors.cpu_usage_pct, &sensors.cpu_power.value, &sensors.cpu_fan.value);
        self.gpu.show(sensors.gpu_temp_c, sensors.gpu_usage_pct, &sensors.gpu_power.value, &sensors.gpu_fan.value);
        self.ram.set_text(&match (sensors.ram_used_gb, sensors.ram_total_gb) {
            (Some(used), Some(total)) => format!("{used:.1} / {total:.0} GB"),
            _ => "—".into(),
        });
        self.ram_bar.set_fraction(fraction(sensors.ram_usage_pct));
    }

    /// `capabilities` are only in the first answer, not in later updates.
    pub(super) fn show_state(&self, state: &Value) {
        if let Some(modes) = state.pointer("/capabilities/fan_modes").and_then(Value::as_array).filter(|modes| !modes.is_empty()) {
            for (mode, button) in &self.fans {
                button.set_visible(modes.iter().filter_map(Value::as_str).filter_map(FanMode::from_key).any(|offered| offered == *mode));
            }
        }
        *self.fan.borrow_mut() = config_from_value(state.get("fan").unwrap_or(&Value::Null));
        self.profile.set(state.get("profile").and_then(Value::as_i64).and_then(|index| i32::try_from(index).ok()));
        self.mark();
    }

    fn mark(&self) {
        let profile = self.profile.get();
        widgets::mark(&self.profiles, profile.and_then(|index| usize::try_from(index).ok()));
        let mode = FanMode::from_config(&self.fan.borrow());
        let buttons = self.fans.iter().map(|(_, button)| button.clone()).collect::<Vec<_>>();
        widgets::mark(&buttons, self.fans.iter().position(|(item, _)| *item == mode));
        widgets::set_accent_color(accent_rgb(profile.unwrap_or(1)));
        for (index, class) in (0..).zip(["eco", "balanced", "performance"]) {
            if profile.unwrap_or(1) == index { self.root.add_css_class(class); } else { self.root.remove_css_class(class); }
        }
    }

    /// `changed` shows and saves what was chosen.
    pub(super) fn connect_readout(self: &Rc<Self>, settings: Settings, changed: impl Fn(Settings) -> Result<(), String> + 'static) {
        *self.readout.borrow_mut() = Some(Rc::new(ReadoutControl { settings: Cell::new(settings), changed: Box::new(changed) }));
        self.mark_readout(settings);
        let connect = |button: &Button, spot: Option<Spot>| {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| if let Some(panel) = weak.upgrade() {
                panel.change_readout(&|settings| {
                    settings.pinned = spot.is_some();
                    settings.spot = spot.unwrap_or(settings.spot);
                });
            });
        };
        connect(&self.spots[0], None);
        for ((spot, ..), button) in Spot::BUTTONS.into_iter().zip(&self.spots[1..]) { connect(button, Some(spot)); }
        let weak = Rc::downgrade(self);
        self.customize.connect_clicked(move |_| if let Some(panel) = weak.upgrade() { panel.toggle_choices(); });
    }

    /// Takes the readout into the panel's window, where it can be moved.
    fn holder(self: &Rc<Self>, overlay: &Rc<Overlay>) -> Rc<Holder> {
        let (weak, layer) = (Rc::downgrade(overlay), self.layer.downgrade());
        let area = move || {
            let monitor = monitor_of(&layer.upgrade()?.root()?.downcast().ok()?)?;
            weak.upgrade()?.areas.borrow().get(monitor.connector()?.as_str()).copied()
        };
        let holder = self.hold_readout(area);
        *overlay.holder.borrow_mut() = Some(Rc::clone(&holder));
        holder
    }

    pub(super) fn hold_readout(self: &Rc<Self>, area: impl Fn() -> Option<Area> + 'static) -> Rc<Holder> {
        let (others, dropped) = (Rc::downgrade(self), Rc::downgrade(self));
        Holder::new(&self.layer, area, move || others.upgrade().map_or_else(Vec::new, |panel| panel.boxes()), move |spot| {
            if let Some(panel) = dropped.upgrade() { panel.change_readout(&|settings| settings.spot = spot); }
        })
    }

    /// Where the panel and the box beside it are.
    fn boxes(&self) -> Vec<Area> {
        let Some(bounds) = self.root.compute_bounds(&self.layer) else { return Vec::new() };
        let number = |value: f32| paint::round_i32(f64::from(value));
        let panel = Area { x: number(bounds.x()), y: number(bounds.y()), width: number(bounds.width()), height: number(bounds.height()) };
        let side = self.side.borrow().as_ref().map(|(_, root)| {
            let (width, height) = size_of(root);
            // Its margins put it there.
            Area { x: self.layer.width() - width, y: 0, width: width - root.margin_end(), height }
        });
        std::iter::once(panel).chain(side).collect()
    }

    fn change_readout(&self, change: &dyn Fn(&mut Settings)) {
        let Some(readout) = self.readout.borrow().clone() else { return };
        let mut settings = readout.settings.get();
        change(&mut settings);
        readout.settings.set(settings);
        self.mark_readout(settings);
        self.show_status(&(readout.changed)(settings).err().unwrap_or_default());
    }

    fn toggle_choices(self: &Rc<Self>) {
        if self.close_side() == Some(Side::Readout) { return; }
        let Some(settings) = self.readout.borrow().as_ref().map(|readout| readout.settings.get()) else { return };
        let weak = Rc::downgrade(self);
        let (choices, _) = Choices::new(settings, move |change| if let Some(panel) = weak.upgrade() { panel.change_readout(change); });
        let weak = Rc::downgrade(self);
        choices.close.connect_clicked(move |_| if let Some(panel) = weak.upgrade() { panel.close_side(); });
        self.open_side(Side::Readout, choices.root.clone());
        *self.choices.borrow_mut() = Some(choices);
    }

    pub(super) fn connect_graphs(self: &Rc<Self>, graphs: &Rc<Graphs>) {
        let weak = Rc::downgrade(self);
        graphs.enter(&self.layer, move |text| if let Some(panel) = weak.upgrade() { panel.show_status(text); });
        let (weak, graphs) = (Rc::downgrade(self), Rc::clone(graphs));
        self.graph.connect_clicked(move |_| if let Some(panel) = weak.upgrade() { panel.toggle_picker(&graphs); });
    }

    /// Also opens the graphs chosen before.
    fn toggle_picker(self: &Rc<Self>, graphs: &Rc<Graphs>) {
        if self.close_side() == Some(Side::Sensors) { return; }
        graphs.show();
        let (picker, close, _) = picker(graphs);
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| if let Some(panel) = weak.upgrade() { panel.close_side(); });
        self.open_side(Side::Sensors, picker);
    }

    /// Returns what was open.
    fn close_side(&self) -> Option<Side> {
        self.choices.take();
        let (side, root) = self.side.take()?;
        self.layer.remove_overlay(&root);
        Some(side)
    }

    fn open_side(&self, side: Side, root: gtk4::Box) {
        // Beside the panel.
        if let Some(panel) = self.root.compute_bounds(&self.layer) {
            root.set_margin_end(self.layer.width() - paint::round_i32(f64::from(panel.x())) + 12);
            root.set_margin_top(paint::round_i32(f64::from(panel.y())));
        }
        self.layer.add_overlay(&root);
        *self.side.borrow_mut() = Some((side, root));
    }

    fn mark_readout(&self, settings: Settings) {
        let spot = Spot::BUTTONS.iter().position(|(spot, ..)| *spot == settings.spot).map(|index| index + 1);
        self.readout_title.set_text(if settings.pinned { "Pinned readout · drag to move" } else { "Pinned readout" });
        widgets::mark(&self.spots, if settings.pinned { spot } else { Some(0) });
        if let Some(choices) = self.choices.borrow().as_ref() { choices.mark(settings); }
        // Keeps its place, so that the panel does not move.
        self.customize.set_opacity(if settings.pinned { 1.0 } else { 0.0 });
        self.customize.set_sensitive(settings.pinned);
        if !settings.pinned && self.choices.borrow().is_some() { self.close_side(); }
    }

    fn show_status(&self, text: &str) {
        self.status.set_text(text);
        self.status.set_visible(!text.is_empty());
    }

    fn choose_profile(self: &Rc<Self>, index: i32) {
        // Changing the mode can take several seconds.
        self.send(format!("set-profile\t{index}"), Duration::from_secs(60), self.profiles.clone());
    }

    fn choose_fan(self: &Rc<Self>, mode: FanMode) {
        let config = self.fan.borrow().with_mode(mode);
        let buttons = self.fans.iter().map(|(_, button)| button.clone()).collect();
        self.send(format!("fan-config\t{}", config_to_value(&config)), Duration::from_secs(10), buttons);
    }

    /// The daemon reports the new state itself, which moves the marks.
    fn send(self: &Rc<Self>, request: String, timeout: Duration, buttons: Vec<Button>) {
        for button in &buttons { button.set_sensitive(false); }
        let (weak, socket) = (Rc::downgrade(self), self.socket.clone());
        glib::spawn_future_local(async move {
            let answer = ask(socket, request, timeout).await;
            for button in &buttons { button.set_sensitive(true); }
            let Some(panel) = weak.upgrade() else { return };
            panel.show_status(match &answer {
                Err(error) => error,
                Ok(message) if message.starts_with(PROFILE_WARNING) => message,
                Ok(_) => "",
            });
        });
    }
}

async fn ask(socket: PathBuf, request: String, timeout: Duration) -> Result<String, String> {
    blocking(move || {
        transact(&socket, &request, timeout).and_then(|line| parse_status_response(&line)).map_err(|error| error.to_string())
    }).await
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    gio::spawn_blocking(work).await.unwrap_or_else(|_| Err("the request failed".into()))
}

pub(super) async fn read_sensors(socket: PathBuf, keys: &[&str]) -> Result<SensorSnapshot, String> {
    let request = format!("sensors\t{}", keys.join(","));
    blocking(move || {
        transact(&socket, &request, Duration::from_secs(2)).and_then(|line| parse_sensors_response(&line)).map_err(|error| error.to_string())
    }).await
}

/// Show changes made elsewhere, such as by a keyboard shortcut.
async fn follow_state(panel: Weak<Panel>) {
    while let Some(socket) = panel.upgrade().map(|panel| panel.socket.clone()) {
        let result = follow_connection(&panel, socket).await;
        let Some(open) = panel.upgrade() else { return };
        if let Err(error) = result { open.show_status(&error); }
        drop(open);
        glib::timeout_future_seconds(2).await;
    }
}

async fn follow_connection(panel: &Weak<Panel>, socket: PathBuf) -> Result<(), String> {
    let body = ask(socket.clone(), "get-state".into(), Duration::from_secs(2)).await?;
    let state: Value = serde_json::from_str(&body).map_err(|_| "Daemon state was not valid".to_owned())?;
    let Some(open) = panel.upgrade() else { return Ok(()) };
    open.show_state(&state);
    open.show_status("");
    drop(open);
    let mut stream = blocking(move || subscribe(&socket)).await?;
    loop {
        let (next, line) = blocking(move || {
            let mut line = String::new();
            stream.read_line(&mut line).map_err(|error| error.to_string())?;
            Ok((stream, line))
        }).await?;
        stream = next;
        let Some(open) = panel.upgrade() else { return Ok(()) };
        if line.is_empty() { return Ok(()); }
        if let Some(error) = line.strip_prefix("ERR\t") { return Err(error.trim().to_owned()); }
        if let Some(state) = line.strip_prefix("STATE\t").and_then(|body| serde_json::from_str(body.trim()).ok()) { open.show_state(&state); }
    }
}

fn subscribe(socket: &Path) -> Result<BufReader<UnixStream>, String> {
    let mut stream = UnixStream::connect(socket).map_err(|error| error.to_string())?;
    stream.write_all(b"shortcut-events\n").map_err(|error| error.to_string())?;
    Ok(BufReader::new(stream))
}

fn open_app(window: &gtk4::ApplicationWindow) {
    let context = RootExt::display(window).app_launch_context();
    let launched = gio::AppInfo::create_from_commandline("victus-hub", Some("Victus Hub"), gio::AppInfoCreateFlags::SUPPORTS_STARTUP_NOTIFICATION)
        .and_then(|app| app.launch(&[], Some(&context)));
    if let Err(error) = launched { eprintln!("victus-hub-overlay: {error}"); }
}
