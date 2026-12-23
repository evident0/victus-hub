//! Page trees. Callbacks are attached after the session exists.

use gtk4::prelude::*;
use gtk4::{Align, Box, Button, DrawingArea, DropDown, Entry, Grid, Label, ListBox, Orientation, Scale, SelectionMode, SpinButton, Stack, Switch};
use victus_core::{effects_for_zone_count, ExtraSensor, PROGRAM_VERSION};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use super::widgets::{self, accent, column, head, metric, pill, settings_row, slider, stack_page, Slider};

pub struct Home {
    pub title: Label,
    pub head_status: Label,
    pub cpu_value: Label,
    pub cpu_caption: Label,
    pub gpu_value: Label,
    pub gpu_caption: Label,
    pub cpu_fan: Label,
    pub gpu_fan: Label,
    pub profile_buttons: Vec<Button>,
    pub fan_keys: Vec<String>,
    pub fan_buttons: Vec<Button>,
    pub curve: Button,
    pub curve_row: Box,
    pub power: Button,
    pub power_sub: Label,
    pub light_row: Button,
    pub light_sub: Label,
    pub mini: DrawingArea,
    pub footer_left: Label,
    pub footer_right: Label,
    pub mux_wrap: Box,
    pub mux_buttons: Vec<Button>,
    pub gpu_name: Label,
}

pub struct Power {
    pub head_status: Label,
    pub status: Label,
    pub enabled: Switch,
    pub note: Label,
    pub limits: Box,
    pub stapm: Slider,
    pub fast: Slider,
    pub slow: Slider,
    pub tctl: Slider,
    pub reapply: Slider,
    pub apply: Button,
    pub freq_wrap: Box,
    pub freq_sliders: Box,
    pub freq_min: Slider,
    pub freq_max: Slider,
    pub freq_note: Label,
    pub freq_apply: Button,
    pub gpu_wrap: Box,
    pub gpu_buttons: Vec<Button>,
    pub gain_wrap: Box,
    pub gain_buttons: Vec<Button>,
    pub battery_wrap: Box,
    pub battery_buttons: Vec<Button>,
    pub uv_wrap: Box,
    pub uv_core: Slider,
    pub uv_cache: Slider,
    pub uv_apply: Button,
    pub uv_status: Label,
}

pub struct Fans {
    pub head_status: Label,
    pub mode_keys: Vec<String>,
    pub mode_buttons: Vec<Button>,
    pub editor: Box,
    pub info: Label,
    pub cpu_link: Button,
    pub gpu_link: Button,
    pub chart: DrawingArea,
    pub response: DropDown,
    pub min_change: SpinButton,
    pub separate: Switch,
    pub separate_row: Box,
    pub max_row: Box,
    pub max_return: DropDown,
}

pub struct Keyboard {
    pub head_status: Label,
    pub effect_ids: Vec<String>,
    pub effect_buttons: Vec<Button>,
    pub zone_row: Box,
    pub zone_buttons: Vec<Button>,
    pub visual: DrawingArea,
    pub color_box: Box,
    pub hex: Entry,
    pub chip: DrawingArea,
    pub hue: DrawingArea,
    pub shade: DrawingArea,
    pub color2_box: Box,
    pub hex2: Entry,
    pub chip2: DrawingArea,
    pub speed_row: Box,
    pub speed: Scale,
    pub speed_value: Label,
    pub brightness: Scale,
    pub brightness_value: Label,
    pub idle: SpinButton,
    pub idle_enabled: Switch,
}

pub struct SensorRow {
    pub row: gtk4::ListBoxRow,
    pub key: String,
    pub name: String,
    pub group: String,
    pub unit: String,
    pub graphable: bool,
    pub min: f64,
    pub max: f64,
    pub current: Label,
    pub maximum: Label,
    pub minimum: Label,
    pub average: Label,
}

pub struct Sensors {
    pub list: ListBox,
    pub rows: Vec<SensorRow>,
    pub collapsed: Rc<RefCell<HashSet<String>>>,
}

pub struct Settings {
    pub head_status: Label,
    pub battery: Switch,
    pub fan_modes: Switch,
    pub nvidia: Switch,
    pub hardware: Switch,
    pub shortcut: Label,
    pub shortcut_set: Button,
    pub shortcut_clear: Button,
    pub update: Button,
    pub update_status: Label,
    pub diagnostics: Button,
}

pub struct Built {
    pub root: Box,
    pub sidebar: DrawingArea,
    pub stack: Stack,
    pub status: Label,
    pub home: Home,
    pub power: Power,
    pub fans: Fans,
    pub keyboard: Keyboard,
    pub sensors: Sensors,
    pub settings: Settings,
}

struct SensorMeta {
    key: &'static str,
    group: &'static str,
    name: &'static str,
    unit: &'static str,
    graphable: bool,
    min: f64,
    max: f64,
}

const BASE_SENSORS: &[SensorMeta] = &[
    SensorMeta { key: "cpu-temp", group: "CPU", name: "CPU Temp", unit: "°C", graphable: true, min: 0.0, max: 100.0 },
    SensorMeta { key: "cpu-usage", group: "CPU", name: "CPU Usage", unit: "%", graphable: true, min: 0.0, max: 100.0 },
    SensorMeta { key: "cpu-power", group: "CPU", name: "CPU Power", unit: "W", graphable: true, min: 0.0, max: 80.0 },
    SensorMeta { key: "gpu-temp", group: "GPU", name: "GPU Temp", unit: "°C", graphable: true, min: 0.0, max: 100.0 },
    SensorMeta { key: "gpu-usage", group: "GPU", name: "GPU Usage", unit: "%", graphable: true, min: 0.0, max: 100.0 },
    SensorMeta { key: "gpu-power", group: "GPU", name: "GPU Power", unit: "W", graphable: true, min: 0.0, max: 120.0 },
    SensorMeta { key: "cpu-fan", group: "HP Embedded Controller", name: "CPU Fan", unit: "RPM", graphable: true, min: 0.0, max: 6000.0 },
    SensorMeta { key: "gpu-fan", group: "HP Embedded Controller", name: "GPU Fan", unit: "RPM", graphable: true, min: 0.0, max: 6000.0 },
    SensorMeta { key: "pwm-value", group: "HP Embedded Controller", name: "HP PWM Value", unit: "PWM", graphable: true, min: 0.0, max: 255.0 },
    SensorMeta { key: "pwm-mode", group: "HP Embedded Controller", name: "HP PWM Mode", unit: "", graphable: false, min: 0.0, max: 2.0 },
    SensorMeta { key: "profile", group: "System", name: "System Profile", unit: "", graphable: false, min: 0.0, max: 2.0 },
    SensorMeta { key: "ram-usage", group: "Memory", name: "RAM Usage", unit: "GB", graphable: true, min: 0.0, max: 64.0 },
];

/// The offered battery limits, in percent.
pub const BATTERY_LIMITS: [i32; 5] = [0, 60, 70, 80, 90];

/// The offered power gains, in watts.
pub const POWER_GAINS: [i32; 4] = [0, 5, 10, 15];

pub fn fan_pairs(modes: &[String]) -> Vec<(&'static str, &'static str, &'static str)> {
    const ALL: &[(&str, &str, &str)] = &[
        ("auto", "Auto", "This model's own curve"),
        ("smart", "Smart", "Built-in curve with faster smoothing"),
        ("max", "Max", "Both fans at full speed"),
        ("custom", "Custom", "Your own curve, remembered per profile"),
    ];
    ALL.iter().copied().filter(|(key, _, _)| modes.is_empty() || modes.iter().any(|mode| mode == key)).collect()
}

pub fn clear_list(list: &ListBox) {
    while let Some(row) = list.row_at_index(0) {
        list.remove(&row);
    }
}

pub fn fill_sensors(list: &ListBox, extras: &[ExtraSensor], collapsed: &Rc<RefCell<HashSet<String>>>) -> Vec<SensorRow> {
    let mut rows = Vec::new();
    let mut groups: Vec<&str> = Vec::new();
    for meta in BASE_SENSORS {
        if !groups.contains(&meta.group) { groups.push(meta.group); }
    }
    for extra in extras {
        if !groups.contains(&extra.group.as_str()) { groups.push(&extra.group); }
    }
    for group in groups {
        let count = BASE_SENSORS.iter().filter(|meta| meta.group == group).count() + extras.iter().filter(|extra| extra.group == group).count();
        let (button, arrow) = widgets::sensor_group(list, group, count);
        let start = rows.len();
        for meta in BASE_SENSORS.iter().filter(|meta| meta.group == group) {
            rows.push(push_sensor(list, meta.key, meta.group, meta.name, meta.unit, meta.graphable, meta.min, meta.max));
        }
        for extra in extras.iter().filter(|extra| extra.group == group) {
            rows.push(push_sensor(list, &extra.key, &extra.group, &extra.name, &extra.unit, true, extra.value_min, extra.value_max));
        }
        let children: Vec<_> = rows[start..].iter().map(|row| row.row.clone()).collect();
        let is_collapsed = collapsed.borrow().contains(group);
        arrow.set_text(if is_collapsed { "▸" } else { "▾" });
        for row in &children { row.set_visible(!is_collapsed); }
        let collapsed = Rc::clone(collapsed);
        let name = group.to_owned();
        button.connect_clicked(move |_| {
            let mut state = collapsed.borrow_mut();
            let show = state.remove(&name);
            if !show { state.insert(name.clone()); }
            arrow.set_text(if show { "▾" } else { "▸" });
            for row in &children { row.set_visible(show); }
        });
    }
    rows
}

fn push_sensor(list: &ListBox, key: &str, group: &str, name: &str, unit: &str, graphable: bool, min: f64, max: f64) -> SensorRow {
    let cells = widgets::sensor_row(list, key, name, true);
    SensorRow {
        row: cells.row,
        key: key.to_owned(),
        name: name.to_owned(),
        group: group.to_owned(),
        unit: unit.to_owned(),
        graphable,
        min,
        max,
        current: cells.current,
        maximum: cells.maximum,
        minimum: cells.minimum,
        average: cells.average,
    }
}

pub fn build(model: &crate::Model) -> Built {
    let sidebar = DrawingArea::new();
    sidebar.set_content_width(62);
    sidebar.set_vexpand(true);
    sidebar.set_focusable(true);
    let stack = Stack::new();
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.set_hexpand(true);
    stack.set_vexpand(true);
    let (home_page, home) = home(model);
    let (power_page, power) = power(&model.host);
    let (fans_page, fans) = fans(&model.host);
    let (keyboard_page, keyboard) = keyboard(model.zones, model.host.keyboard_white);
    let (sensors_page, sensors) = sensors();
    let (settings_page, settings) = settings(&model.host.product);
    stack_page(&stack, "home", &home_page);
    stack_page(&stack, "power", &power_page);
    stack_page(&stack, "fans", &fans_page);
    stack_page(&stack, "keyboard", &keyboard_page);
    stack_page(&stack, "sensors", &sensors_page);
    stack_page(&stack, "settings", &settings_page);
    stack.set_visible_child_name("home");
    let status = Label::new(None);
    status.add_css_class("mono");
    status.set_halign(Align::Start);
    status.set_margin_start(24);
    status.set_margin_end(24);
    status.set_margin_bottom(12);
    status.set_wrap(true);
    status.set_xalign(0.0);
    let content = Box::new(Orientation::Vertical, 0);
    content.append(&stack);
    content.append(&status);
    content.set_hexpand(true);
    let root = Box::new(Orientation::Horizontal, 0);
    root.add_css_class("victus-root");
    root.append(&sidebar);
    root.append(&content);
    Built { root, sidebar, stack, status, home, power, fans, keyboard, sensors, settings }
}

fn home(model: &crate::Model) -> (Box, Home) {
    let page = column();
    let (head_row, title, head_status) = head("Balanced");
    page.append(&head_row);
    let (cpu, cpu_value, cpu_caption) = metric("CPU", "°C");
    let (gpu, gpu_value, gpu_caption) = metric("GPU", "°C");
    let (cpu_fan_box, cpu_fan, _) = metric("CPU fan", " rpm");
    let (gpu_fan_box, gpu_fan, _) = metric("GPU fan", " rpm");
    let grid = Grid::new();
    grid.set_column_homogeneous(true);
    grid.set_margin_top(24);
    grid.set_column_spacing(20);
    grid.attach(&cpu, 0, 0, 1, 1);
    grid.attach(&gpu, 1, 0, 1, 1);
    let rule = widgets::hairline();
    rule.set_margin_top(18);
    rule.set_margin_bottom(18);
    grid.attach(&rule, 0, 1, 2, 1);
    grid.attach(&cpu_fan_box, 0, 2, 1, 1);
    grid.attach(&gpu_fan_box, 1, 2, 1, 1);
    page.append(&grid);
    let (profile_row, profile_buttons) = widgets::segment(&["Eco", "Balanced", "Performance"]);
    profile_row.set_margin_top(24);
    page.append(&profile_row);
    let pairs = fan_pairs(&model.host.fan_modes);
    let fan_keys = pairs.iter().map(|(key, _, _)| (*key).to_owned()).collect::<Vec<_>>();
    let labels = pairs.iter().map(|(_, label, _)| *label).collect::<Vec<_>>();
    let (fan_links, fan_buttons) = widgets::links(&labels);
    for (button, (_, _, tip)) in fan_buttons.iter().zip(pairs.iter()) {
        button.set_tooltip_text(Some(tip));
    }
    let fan_row = Box::new(Orientation::Horizontal, 10);
    fan_row.set_margin_top(24);
    let fans_label = Label::new(Some("Fans"));
    fans_label.add_css_class("row-title");
    fans_label.set_hexpand(true);
    fans_label.set_halign(Align::Start);
    fan_row.append(&fans_label);
    fan_row.append(&fan_links);
    page.append(&fan_row);
    let curve = Button::with_label("Edit curve");
    curve.add_css_class("linkish");
    curve.add_css_class("curve-link");
    curve.add_css_class("on");
    let curve_row = Box::new(Orientation::Horizontal, 0);
    curve_row.set_margin_top(8);
    curve_row.set_halign(Align::End);
    curve_row.append(&curve);
    page.append(&curve_row);
    let mux_labels = model.host.mux.iter().map(|choice| choice.label.as_str()).collect::<Vec<_>>();
    let (mux_buttons_row, mux_buttons) = widgets::compact_segment(&mux_labels);
    let mux_wrap = Box::new(Orientation::Vertical, 8);
    mux_wrap.set_margin_top(20);
    let graphics = Label::new(Some("Graphics"));
    graphics.add_css_class("row-title");
    graphics.set_halign(Align::Start);
    let graphics_row = Box::new(Orientation::Horizontal, 8);
    let gpu_name = Label::new(Some(model.host.gpu_name.trim_start_matches("NVIDIA GeForce ")));
    gpu_name.add_css_class("sub");
    graphics_row.append(&graphics);
    graphics_row.append(&gpu_name);
    mux_wrap.append(&graphics_row);
    mux_wrap.append(&mux_buttons_row);
    mux_wrap.set_visible(!mux_labels.is_empty());
    page.append(&mux_wrap);
    let (power, power_sub) = jump_row("Power", "Limits off");
    power.set_margin_top(20);
    page.append(&power);
    let (light_row, light_sub, mini) = light_jump();
    light_row.set_margin_top(20);
    page.append(&light_row);
    let spacer = Box::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    page.append(&spacer);
    let (footer, footer_left, footer_right) = widgets::footer();
    footer_left.set_text(if model.host.product.is_empty() { "HP Laptop" } else { model.host.product.split('(').next().unwrap_or_default().trim() });
    page.append(&footer);
    let home = Home {
        title,
        head_status,
        cpu_value,
        cpu_caption,
        gpu_value,
        gpu_caption,
        cpu_fan,
        gpu_fan,
        profile_buttons,
        fan_keys,
        fan_buttons,
        curve,
        curve_row,
        power,
        power_sub,
        light_row,
        light_sub,
        mini,
        footer_left,
        footer_right,
        mux_wrap,
        mux_buttons,
        gpu_name,
    };
    (page, home)
}

fn jump_row(title: &str, subtitle: &str) -> (Button, Label) {
    let button = Button::new();
    button.add_css_class("row-link");
    button.add_css_class("home-jump");
    button.set_cursor_from_name(Some("pointer"));
    let row = Box::new(Orientation::Horizontal, 12);
    let label = Label::new(Some(title));
    label.add_css_class("row-title");
    label.set_hexpand(true);
    label.set_halign(Align::Start);
    let sub = Label::new(Some(subtitle));
    sub.add_css_class("sub");
    let arrow = Label::new(Some("→"));
    arrow.add_css_class("accent");
    arrow.add_css_class("jump-arrow");
    row.append(&label);
    row.append(&sub);
    row.append(&arrow);
    button.set_child(Some(&row));
    (button, sub)
}

fn light_jump() -> (Button, Label, DrawingArea) {
    let button = Button::new();
    button.set_vexpand(false);
    button.add_css_class("row-link");
    button.add_css_class("home-jump");
    button.set_cursor_from_name(Some("pointer"));
    let row = Box::new(Orientation::Horizontal, 12);
    row.set_vexpand(false);
    let text = Box::new(Orientation::Vertical, 3);
    text.set_hexpand(true);
    text.set_vexpand(false);
    let label = Label::new(Some("Lighting"));
    label.add_css_class("row-title");
    label.set_halign(Align::Start);
    label.set_vexpand(true);
    let sub = Label::new(Some("Off"));
    sub.add_css_class("sub");
    sub.set_halign(Align::Start);
    sub.set_vexpand(true);
    text.append(&label);
    text.append(&sub);
    let mini = DrawingArea::new();
    mini.set_content_width(145);
    mini.set_content_height(64);
    let arrow = Label::new(Some("→"));
    arrow.add_css_class("accent");
    arrow.add_css_class("jump-arrow");
    row.append(&text);
    row.append(&mini);
    row.append(&arrow);
    button.set_child(Some(&row));
    (button, sub, mini)
}

fn power(host: &crate::HostView) -> (Box, Power) {
    let intel = host.intel;
    let page = column();
    let (head_row, _, head_status) = head("Power");
    head_status.set_max_width_chars(54);
    head_status.set_text("CPU — W · Freq — MHz");
    page.append(&head_row);
    let enabled = widgets::switch();
    let enable_row = Box::new(Orientation::Horizontal, 12);
    enable_row.set_margin_top(24);
    let enable_label = Label::new(Some("Enable power limits"));
    enable_label.add_css_class("small-title");
    enable_label.set_halign(Align::Start);
    enable_row.append(&enabled);
    enable_row.append(&enable_label);
    enable_row.set_halign(Align::Start);
    page.append(&enable_row);
    let note = Label::new(Some("To reset power limits to firmware defaults a reboot is required."));
    note.add_css_class("sub");
    note.set_wrap(true);
    note.set_halign(Align::Start);
    note.set_xalign(0.0);
    note.set_margin_top(8);
    page.append(&note);
    let stapm = slider("STAPM", 15.0, 120.0, 1.0);
    let fast = slider(if intel { "PL2 (short)" } else { "Fast" }, 15.0, 120.0, 1.0);
    let slow = slider(if intel { "PL1 (long)" } else { "Slow" }, 15.0, 120.0, 1.0);
    let tctl = slider("Tctl", 75.0, 100.0, 1.0);
    let reapply = slider("Reapply", 1.0, 120.0, 1.0);
    stapm.row.set_visible(!intel);
    tctl.row.set_visible(!intel);
    let limits = Box::new(Orientation::Vertical, 0);
    limits.append(&stapm.row);
    if intel { limits.append(&slow.row); limits.append(&fast.row); }
    else { limits.append(&fast.row); limits.append(&slow.row); }
    limits.append(&tctl.row);
    limits.append(&reapply.row);
    let apply = accent("Apply");
    apply.set_margin_top(16);
    limits.append(&apply);
    let status = Label::new(None);
    status.add_css_class("sub");
    status.set_wrap(true);
    status.set_xalign(0.0);
    status.set_margin_top(8);
    status.set_visible(intel);
    limits.append(&status);
    page.append(&limits);
    let freq_min = slider("CPU min", 400_000.0, 6_000_000.0, 1000.0);
    let freq_max = slider("CPU max", 400_000.0, 6_000_000.0, 1000.0);
    let freq_note = Label::new(None);
    freq_note.add_css_class("sub");
    freq_note.set_wrap(true);
    freq_note.set_halign(Align::Start);
    freq_note.set_xalign(0.0);
    freq_note.set_margin_top(8);
    let freq_apply = accent("Apply CPU frequency");
    let freq_sliders = Box::new(Orientation::Vertical, 0);
    freq_sliders.append(&freq_min.row);
    freq_sliders.append(&freq_max.row);
    freq_sliders.append(&freq_apply);
    let freq_wrap = Box::new(Orientation::Vertical, 0);
    freq_wrap.set_margin_top(16);
    freq_wrap.append(&widgets::hairline());
    freq_wrap.append(&freq_sliders);
    freq_wrap.append(&freq_note);
    page.append(&freq_wrap);
    let (gpu_row, gpu_buttons) = widgets::compact_segment(&["Auto", "Base", "Boost", "Max"]);
    for (button, tip) in gpu_buttons.iter().zip([
        "Goes with the profile: Base in Eco, Boost in Balanced, Max in Performance",
        "The GPU's plain power limit",
        "Adds power the CPU leaves unused (Dynamic Boost)",
        "Raises the limit itself as well (cTGP)",
    ]) {
        button.set_tooltip_text(Some(tip));
    }
    let gpu_title = Label::new(Some("GPU power"));
    gpu_title.add_css_class("row-title");
    gpu_title.set_halign(Align::Start);
    let gpu_wrap = Box::new(Orientation::Vertical, 8);
    gpu_wrap.set_margin_top(16);
    gpu_wrap.append(&widgets::hairline());
    gpu_wrap.append(&gpu_title);
    gpu_wrap.append(&gpu_row);
    gpu_wrap.set_visible(host.gpu_power);
    page.append(&gpu_wrap);
    let (gain_row, gain_buttons) = widgets::compact_segment(&POWER_GAINS.map(|watts| if watts == 0 { "Off".to_owned() } else { format!("+{watts} W") }));
    let gain_title = Label::new(Some("Power gain"));
    gain_title.add_css_class("row-title");
    gain_title.set_halign(Align::Start);
    let gain_note = Label::new(Some("Raises the power the CPU and GPU share, which Dynamic Boost gives to the GPU. The laptop runs warmer."));
    gain_note.add_css_class("sub");
    gain_note.set_wrap(true);
    gain_note.set_xalign(0.0);
    let gain_wrap = Box::new(Orientation::Vertical, 8);
    gain_wrap.set_margin_top(16);
    gain_wrap.append(&widgets::hairline());
    gain_wrap.append(&gain_title);
    gain_wrap.append(&gain_row);
    gain_wrap.append(&gain_note);
    gain_wrap.set_visible(host.power_gain);
    page.append(&gain_wrap);
    let (battery_row, battery_buttons) = widgets::compact_segment(&BATTERY_LIMITS.map(|limit| if limit == 0 { "Off".to_owned() } else { format!("{limit} %") }));
    let battery_title = Label::new(Some("Battery limit"));
    battery_title.add_css_class("row-title");
    battery_title.set_halign(Align::Start);
    let battery_note = Label::new(Some("Stops charging at this level and starts again 5 % below it. Works while the laptop is on: asleep or switched off, it may charge past the limit."));
    battery_note.add_css_class("sub");
    battery_note.set_wrap(true);
    battery_note.set_xalign(0.0);
    let battery_wrap = Box::new(Orientation::Vertical, 8);
    battery_wrap.set_margin_top(16);
    battery_wrap.append(&widgets::hairline());
    battery_wrap.append(&battery_title);
    battery_wrap.append(&battery_row);
    battery_wrap.append(&battery_note);
    battery_wrap.set_visible(host.battery_limit);
    page.append(&battery_wrap);
    let uv_core = slider("Core offset", -250.0, 0.0, 1.0);
    let uv_cache = slider("Cache offset", -250.0, 0.0, 1.0);
    let uv_apply = accent("Apply undervolt");
    let uv_status = Label::new(None);
    uv_status.set_text("Intel core/cache offsets. Set both to 0 mV to reset. Requires the msr kernel module and firmware voltage-control support. Saved offsets are applied only when you click Apply undervolt.");
    uv_status.add_css_class("sub");
    uv_status.set_halign(Align::Start);
    uv_status.set_xalign(0.0);
    uv_status.set_wrap(true);
    uv_status.set_margin_top(8);
    let uv_wrap = Box::new(Orientation::Vertical, 0);
    uv_wrap.set_margin_top(16);
    uv_wrap.append(&widgets::hairline());
    uv_wrap.append(&uv_core.row);
    uv_wrap.append(&uv_cache.row);
    uv_wrap.append(&uv_apply);
    uv_wrap.append(&uv_status);
    uv_wrap.set_visible(intel);
    page.append(&uv_wrap);
    let spacer = Box::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    page.append(&spacer);
    let power = Power { head_status, status, enabled, note, limits, stapm, fast, slow, tctl, reapply, apply, freq_wrap, freq_sliders, freq_min, freq_max, freq_note, freq_apply, gpu_wrap, gpu_buttons, gain_wrap, gain_buttons, battery_wrap, battery_buttons, uv_wrap, uv_core, uv_cache, uv_apply, uv_status };
    (page, power)
}

fn fans(host: &crate::HostView) -> (Box, Fans) {
    let modes = &host.fan_modes;
    let page = column();
    let (head_row, _, head_status) = head("Fans");
    head_status.set_max_width_chars(60);
    page.append(&head_row);
    let pairs = fan_pairs(modes);
    let mode_keys = pairs.iter().map(|(key, _, _)| (*key).to_owned()).collect::<Vec<_>>();
    let labels = pairs.iter().map(|(_, label, _)| *label).collect::<Vec<_>>();
    let (mode_row, mode_buttons) = widgets::segment(&labels);
    for (button, (_, _, tip)) in mode_buttons.iter().zip(pairs.iter()) {
        button.set_tooltip_text(Some(tip));
    }
    mode_row.set_margin_top(24);
    page.append(&mode_row);
    let (curve_links, mut curve_buttons) = widgets::links(&["CPU curve", "GPU curve"]);
    let gpu_link = curve_buttons.pop().expect("gpu curve link");
    let cpu_link = curve_buttons.pop().expect("cpu curve link");
    let hint = Label::new(Some("Left-click to add points · Right-click to remove points"));
    hint.add_css_class("mono");
    hint.add_css_class("chart-hint");
    hint.set_halign(Align::End);
    hint.set_hexpand(true);
    hint.set_wrap(true);
    let links_row = Box::new(Orientation::Horizontal, 24);
    links_row.set_margin_top(24);
    links_row.append(&curve_links);
    links_row.append(&hint);
    let chart = DrawingArea::new();
    chart.set_content_height(220);
    chart.set_focusable(true);
    chart.set_cursor_from_name(Some("crosshair"));
    chart.set_vexpand(true);
    chart.set_hexpand(true);
    chart.set_margin_top(22);
    let response = widgets::dropdown(&["Smooth", "Aggressive"]);
    let response_row = settings_row("Fan response", "How quickly fan speed follows temperature", &response);
    let min_change = widgets::spin(0.0, 20.0, 0.5);
    min_change.set_width_chars(10);
    widgets::spin_suffix(&min_change, "%");
    let min_wrap = Box::new(Orientation::Horizontal, 6);
    min_wrap.append(&widgets::stepper(&min_change));
    let min_row = settings_row("Minimum fan change", "Ignore smaller PWM steps", &min_wrap);
    let editor = Box::new(Orientation::Vertical, 0);
    editor.set_vexpand(true);
    editor.append(&links_row);
    editor.append(&chart);
    editor.append(&response_row);
    editor.append(&min_row);
    let separate = widgets::switch();
    let separate_row = settings_row("Separate fans", "Each curve drives its own fan. Off, both fans follow the higher one", &separate);
    separate_row.set_visible(host.separate_fans);
    editor.append(&separate_row);
    page.append(&editor);
    let max_return = widgets::dropdown(&["Never", "When cool", "After 15 min", "After 30 min", "After 60 min"]);
    let max_row = settings_row("Return to Auto", "Cool means below 60 °C for two minutes", &max_return);
    page.append(&max_row);
    let info = Label::new(None);
    info.set_wrap(true);
    // GTK's default natural size for a wrapping label is roughly square, so
    // Auto, Smart, and Max stacked one phrase per line. Prefer one line and
    // wrap only when the page is narrower than the sentence.
    info.set_natural_wrap_mode(gtk4::NaturalWrapMode::None);
    info.set_hexpand(true);
    info.set_halign(Align::Fill);
    info.set_xalign(0.0);
    info.set_margin_top(24);
    info.set_vexpand(true);
    info.set_yalign(0.0);
    page.append(&info);
    let fans = Fans { head_status, mode_keys, mode_buttons, editor, info, cpu_link, gpu_link, chart, response, min_change, separate, separate_row, max_row, max_return };
    (page, fans)
}

fn keyboard(zones: i32, white: bool) -> (Box, Keyboard) {
    let page = column();
    page.set_margin_bottom(24);
    let (head_row, _, head_status) = head("Keyboard");
    let zone_status = if white { "White backlight".to_owned() } else if zones > 1 { format!("{zones} zones") } else { "Single zone".to_owned() };
    head_status.set_text(&zone_status);
    page.append(&head_row);
    let mut effect_ids = vec!["off".to_owned()];
    let mut effect_labels = vec!["Off".to_owned()];
    let choices: &[(&str, &str)] = if white { &[("static", "On")] } else { effects_for_zone_count(zones) };
    for (id, label) in choices {
        effect_ids.push((*id).to_owned());
        effect_labels.push((*label).to_owned());
    }
    let effects = Box::new(Orientation::Vertical, 10);
    effects.set_margin_top(24);
    let mut effect_buttons = Vec::new();
    let chunk = if effect_labels.len() > 7 { 6 } else { effect_labels.len() };
    for labels in effect_labels.chunks(chunk) {
        let (row, buttons) = widgets::links(labels);
        row.set_halign(Align::Start);
        effects.append(&row);
        effect_buttons.extend(buttons);
    }
    page.append(&effects);
    // Single keys are picked in the picture.
    let named_zones = if zones > 4 { 0 } else { usize::try_from(zones.max(1)).unwrap_or(1) };
    let mut zone_labels = victus_core::ZONE_NAMES.iter().take(named_zones).map(|name| (*name).to_owned()).collect::<Vec<_>>();
    if zones > 1 {
        zone_labels.push("All".to_owned());
    }
    let (zone_buttons_row, zone_buttons) = widgets::compact_segment(&zone_labels);
    zone_buttons_row.set_halign(Align::Start);
    zone_buttons_row.set_hexpand(false);
    let zone_row = Box::new(Orientation::Horizontal, 10);
    zone_row.set_margin_top(22);
    let select = Label::new(Some("Select"));
    select.add_css_class("select-label");
    zone_row.append(&select);
    zone_row.append(&zone_buttons_row);
    if zones > 4 {
        let hint = Label::new(Some("or click a key"));
        hint.add_css_class("sub");
        zone_row.append(&hint);
    }
    let zone_spacer = Box::new(Orientation::Horizontal, 0);
    zone_spacer.set_hexpand(true);
    zone_row.append(&zone_spacer);
    zone_row.set_visible(zones > 1);
    page.append(&zone_row);
    let visual = DrawingArea::new();
    visual.set_content_height(200);
    visual.set_vexpand(true);
    visual.set_hexpand(true);
    visual.set_margin_top(22);
    page.append(&visual);
    let editor_rule = widgets::hairline();
    editor_rule.set_margin_top(22);
    page.append(&editor_rule);
    let chip = DrawingArea::new();
    chip.set_cursor_from_name(Some("pointer"));
    chip.set_content_width(40);
    chip.set_content_height(32);
    let hex = widgets::hex_entry();
    let hue = DrawingArea::new();
    hue.set_cursor_from_name(Some("crosshair"));
    hue.set_content_height(33);
    hue.set_vexpand(false);
    hue.set_valign(Align::Start);
    hue.set_hexpand(true);
    let shade = DrawingArea::new();
    shade.set_cursor_from_name(Some("crosshair"));
    shade.set_content_height(33);
    shade.set_vexpand(false);
    shade.set_valign(Align::Start);
    shade.set_hexpand(true);
    let strips = Box::new(Orientation::Vertical, 0);
    strips.set_hexpand(true);
    strips.append(&hue);
    strips.append(&shade);
    let color_box = Box::new(Orientation::Horizontal, 12);
    color_box.set_margin_top(30);
    color_box.set_valign(Align::Start);
    let color_left = Box::new(Orientation::Vertical, 6);
    color_left.set_size_request(210, -1);
    color_left.set_hexpand(false);
    let hex_row = Box::new(Orientation::Horizontal, 0);
    hex_row.add_css_class("hex-field");
    hex_row.set_valign(Align::Start);
    hex_row.append(&chip);
    let hash = Label::new(Some("  #"));
    hash.add_css_class("mono");
    hex_row.append(&hash);
    hex_row.append(&hex);
    hex.set_hexpand(true);
    hex.set_width_chars(6);
    hex.set_max_width_chars(6);
    color_left.append(&hex_row);
    color_box.append(&color_left);
    color_box.append(&strips);
    page.append(&color_box);
    let chip2 = DrawingArea::new();
    chip2.set_cursor_from_name(Some("pointer"));
    chip2.set_content_width(34);
    chip2.set_content_height(28);
    let hex2 = widgets::hex_entry();
    let color2_box = Box::new(Orientation::Horizontal, 8);
    color2_box.set_margin_top(12);
    let color2_label = Label::new(Some("Color 2"));
    color2_label.add_css_class("small-title");
    color2_box.append(&color2_label);
    color2_box.append(&chip2);
    hex2.set_visible(false);
    page.append(&color2_box);
    let brightness = Scale::with_range(Orientation::Horizontal, 0.0, 255.0, 1.0);
    brightness.set_draw_value(false);
    brightness.set_hexpand(true);
    let brightness_value = Label::new(Some("100%"));
    brightness_value.add_css_class("mono");
    brightness_value.add_css_class("hex-value");
    brightness_value.add_css_class("head-status");
    brightness_value.set_size_request(36, -1);
    brightness_value.set_xalign(1.0);
    let brightness_row = Box::new(Orientation::Horizontal, 8);
    brightness_row.append(&brightness);
    brightness_row.append(&brightness_value);
    color_left.append(&brightness_row);
    let speed = Scale::with_range(Orientation::Horizontal, 1.0, 100.0, 1.0);
    speed.set_draw_value(false);
    speed.set_hexpand(true);
    let speed_value = Label::new(Some("50"));
    speed_value.add_css_class("mono");
    speed_value.add_css_class("hex-value");
    speed_value.set_size_request(32, -1);
    speed_value.set_xalign(1.0);
    let speed_row = Box::new(Orientation::Horizontal, 16);
    speed_row.set_margin_top(12);
    let speed_label = Label::new(Some("Speed"));
    speed_label.add_css_class("small-title");
    speed_label.set_halign(Align::Start);
    speed_row.append(&speed_label);
    speed_row.append(&speed);
    speed_row.append(&speed_value);
    page.append(&speed_row);
    let idle = widgets::spin(1.0, 600.0, 1.0);
    idle.set_width_chars(7);
    idle.set_digits(0);
    idle.set_value(30.0);
    let idle_enabled = widgets::switch();
    idle_enabled.add_css_class("small-switch");
    let idle_control = Box::new(Orientation::Horizontal, 10);
    let seconds = Label::new(Some("s"));
    seconds.add_css_class("sub");
    idle_control.append(&seconds);
    idle_control.append(&widgets::stepper(&idle));
    idle_control.append(&idle_enabled);
    page.append(&settings_row("Idle timeout", "Dim the backlight when you stop typing", &idle_control));
    let keyboard = Keyboard {
        head_status,
        effect_ids,
        effect_buttons,
        zone_row,
        zone_buttons,
        visual,
        color_box,
        hex,
        chip,
        hue,
        shade,
        color2_box,
        hex2,
        chip2,
        speed_row,
        speed,
        speed_value,
        brightness,
        brightness_value,
        idle,
        idle_enabled,
    };
    (page, keyboard)
}

fn sensors() -> (Box, Sensors) {
    let page = column();
    page.set_margin_end(16);
    page.set_margin_bottom(16);
    let (head_row, _, _) = head("Sensors");
    page.append(&head_row);
    let card = Box::new(Orientation::Vertical, 0);
    card.set_margin_start(6);
    card.set_margin_end(6);
    card.set_margin_top(22);
    card.set_margin_bottom(6);
    card.set_vexpand(true);
    card.append(&widgets::sensor_header());
    let list = ListBox::new();
    list.add_css_class("sensors");
    list.set_selection_mode(SelectionMode::Single);
    let collapsed = Rc::new(RefCell::new(HashSet::new()));
    let rows = fill_sensors(&list, &[], &collapsed);
    list.unselect_all();
    card.append(&widgets::scroll(&list));
    page.append(&card);
    (page, Sensors { list, rows, collapsed })
}

fn settings(product: &str) -> (Box, Settings) {
    let page = Box::new(Orientation::Vertical, 0);
    page.add_css_class("victus-page");
    page.set_vexpand(true);
    page.set_hexpand(true);
    let header = column();
    header.set_vexpand(false);
    header.set_margin_bottom(16);
    let (head_row, _, head_status) = head("Settings");
    head_status.set_text(product);
    header.append(&head_row);
    page.append(&header);
    let body = column();
    body.set_margin_top(4);
    body.set_margin_end(16);
    body.set_margin_bottom(8);
    let battery = widgets::switch();
    let nvidia = widgets::switch();
    let hardware = widgets::switch();
    body.append(&settings_row(
        "Power save on battery",
        "Switch to Power Save on battery; restore the previous mode on AC unless you manually change modes while Victus Hub is running",
        &battery,
    ));
    body.append(&widgets::hairline());
    let fan_modes = widgets::switch();
    body.append(&settings_row(
        "Fan mode for each power mode",
        "Eco, Balanced and Performance each remember their own fan mode and return to it",
        &fan_modes,
    ));
    body.append(&widgets::hairline());
    body.append(&settings_row(
        "Disable NVIDIA GPU queries",
        "Skip NVIDIA sensors and GPU-name detection, including NVML and nvidia-smi, to avoid waking the GPU and save battery. Only applies in Power Save mode.",
        &nvidia,
    ));
    body.append(&widgets::hairline());
    body.append(&settings_row(
        "Keyboard control shortcuts",
        "Left Ctrl + Left Shift + ↑ / ↓: brightness in 25% steps\nLeft Ctrl + Left Shift + ← / →: previous / next lighting effect (including Off)\nLeft Ctrl + Left Shift + M: cycle performance mode",
        &hardware,
    ));
    body.append(&widgets::hairline());
    let shortcut = Label::new(Some("Not set"));
    shortcut.add_css_class("mono");
    shortcut.add_css_class("sunken-chip");
    shortcut.set_size_request(120, -1);
    shortcut.set_xalign(0.0);
    let shortcut_set = pill("Set");
    let shortcut_clear = pill("Clear");
    let controls = Box::new(Orientation::Horizontal, 8);
    controls.append(&shortcut);
    controls.append(&shortcut_set);
    controls.append(&shortcut_clear);
    body.append(&settings_row("Program shortcut", "Ctrl/Alt/Super + key, or a function/OMEN key; capture with this window focused", &controls));
    body.append(&widgets::hairline());
    let update = pill("Check for updates");
    let update_status = Label::new(None);
    update_status.add_css_class("sub");
    update_status.set_halign(Align::Start);
    update_status.set_wrap(true);
    update_status.set_xalign(0.0);
    update_status.set_visible(false);
    body.append(&settings_row("Updates", "Check GitHub releases and reinstall Victus Hub", &update));
    body.append(&update_status);
    let spacer = Box::new(Orientation::Vertical, 0);
    spacer.set_vexpand(true);
    body.append(&spacer);
    page.append(&widgets::scroll(&body));
    let diagnostics = Button::with_label("Diagnostics");
    diagnostics.add_css_class("linkish");
    diagnostics.add_css_class("footer-link");
    diagnostics.set_cursor_from_name(Some("pointer"));
    let actions = Box::new(Orientation::Horizontal, 22);
    actions.add_css_class("settings-footer");
    actions.append(&diagnostics);
    let gap = Box::new(Orientation::Horizontal, 0);
    gap.set_hexpand(true);
    actions.append(&gap);
    let version = Label::new(Some(&format!("v{PROGRAM_VERSION}")));
    version.add_css_class("mono");
    version.add_css_class("footer-text");
    actions.append(&version);
    page.append(&actions);
    let settings = Settings { head_status, battery, fan_modes, nvidia, hardware, shortcut, shortcut_set, shortcut_clear, update, update_status, diagnostics };
    (page, settings)
}
