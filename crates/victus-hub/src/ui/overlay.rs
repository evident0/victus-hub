//! The panel opened over games and other apps: power mode, fan mode, and
//! temperatures. GNOME draws the same panel in `data/gnome-extension`.

use std::cell::{Cell, RefCell};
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
    config_from_value, config_to_value, fan_mode_steps, parse_sensors_response, parse_status_response, transact, FanConfig,
    FanMode, SensorSnapshot, DEFAULT_SOCKET, HOME_PAGE_KEYS, PROFILE_WARNING,
};

use super::labels::{accent_rgb, fan_mode_from_key, mode_name};
use super::readings::{temp_text, vital_detail};
use super::shell::{configure_font_rendering, have_display, install_css, prepare_fonts};
use super::widgets;

const APP_ID: &str = "io.github.evident0.VictusHub.Overlay";

/// Open the overlay, or close the one that is open. `attach` puts the window
/// above all others.
pub fn run(attach: impl Fn(&gtk4::ApplicationWindow) -> Result<(), String> + 'static) -> Result<(), String> {
    if !have_display() { return Err("no display".into()); }
    let _fonts = prepare_fonts();
    let socket = std::env::var_os("VICTUS_HUB_SOCKET").map_or_else(|| PathBuf::from(DEFAULT_SOCKET), PathBuf::from);
    let app = libadwaita::Application::new(Some(APP_ID), gio::ApplicationFlags::empty());
    let failure = Rc::new(RefCell::new(None));
    let shown = Rc::new(Cell::new(false));
    let (failed, opened, for_window) = (Rc::clone(&failure), Rc::clone(&shown), socket.clone());
    app.connect_activate(move |app| {
        if let Some(window) = app.windows().first() {
            window.close();
            return;
        }
        libadwaita::StyleManager::default().set_color_scheme(libadwaita::ColorScheme::ForceDark);
        configure_font_rendering();
        let window = gtk4::ApplicationWindow::new(app);
        if let Err(error) = attach(&window) {
            *failed.borrow_mut() = Some(error);
            window.destroy();
            return;
        }
        install_css(&window, &gtk4::CssProvider::new());
        let panel = fill(&window, for_window.clone());
        opened.set(true);
        window.present();
        glib::spawn_future_local(follow_sensors(Rc::downgrade(&panel)));
        glib::spawn_future_local(follow_state(Rc::downgrade(&panel)));
        // The window owns the panel's widgets, and this keeps the rest.
        window.connect_destroy(move |_| { let _ = &panel; });
    });
    let code = app.run();
    // Without a reader the daemon lets the GPU sleep again.
    if shown.get() { let _ = transact(&socket, "sensors", Duration::from_secs(1)); }
    if let Some(error) = failure.take() { return Err(error); }
    if code == glib::ExitCode::SUCCESS { Ok(()) } else { Err(format!("GTK exited with status {}", code.get())) }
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
    socket: PathBuf,
    profile: Cell<Option<i32>>,
    fan: RefCell<FanConfig>,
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
    space.append(&panel.root);
    window.set_child(Some(&space));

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
    open.set_margin_top(18);
    open.connect_clicked(move |_| {
        let Some(window) = weak.upgrade() else { return };
        open_app(&window);
        window.close();
    });
    panel.root.append(&open);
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

    let status = Label::new(None);
    status.add_css_class("warn");
    status.set_wrap(true);
    status.set_xalign(0.0);
    status.set_max_width_chars(40);
    status.set_margin_top(12);
    status.set_visible(false);
    root.append(&status);

    let panel = Rc::new(Panel {
        root, cpu, gpu, ram, ram_bar, profiles, fans: modes.into_iter().zip(buttons).collect(), status, socket,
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
                button.set_visible(modes.iter().filter_map(Value::as_str).filter_map(fan_mode_from_key).any(|offered| offered == *mode));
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

    fn show_status(&self, text: &str) {
        self.status.set_text(text);
        self.status.set_visible(!text.is_empty());
    }

    fn choose_profile(self: &Rc<Self>, index: i32) {
        // Changing the mode can take several seconds.
        self.send(format!("set-profile\t{index}"), Duration::from_secs(60), self.profiles.clone());
    }

    fn choose_fan(self: &Rc<Self>, mode: FanMode) {
        let Some(config) = fan_mode_steps(&self.fan.borrow(), mode).pop() else { return };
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

async fn follow_sensors(panel: Weak<Panel>) {
    while let Some(socket) = panel.upgrade().map(|panel| panel.socket.clone()) {
        let request = format!("sensors\t{}", HOME_PAGE_KEYS.join(","));
        let answer = blocking(move || {
            transact(&socket, &request, Duration::from_secs(2)).and_then(|line| parse_sensors_response(&line)).map_err(|error| error.to_string())
        }).await;
        let Some(open) = panel.upgrade() else { return };
        // A lost daemon is reported by `follow_state`.
        if let Ok(sensors) = answer { open.show_sensors(&sensors); }
        drop(open);
        glib::timeout_future_seconds(1).await;
    }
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
