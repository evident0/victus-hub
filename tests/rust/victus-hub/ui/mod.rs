use std::cell::{Cell, RefCell};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gtk4::gio::ApplicationFlags;
use gtk4::glib;
use gtk4::prelude::*;
use victus_core::{FanMode, UndervoltKind};

use super::actions::*;
use super::maintenance::Release;
use super::overlay_setting::{ask_to_install, desktop, Desktop};
use super::session::*;
use super::shell::*;
use super::view::*;
use super::wiring::*;
use super::*;
use crate::Model;

#[test]
fn tray_toggle_treats_a_minimized_window_as_hidden() {
    assert!(window_shown(true, false));
    assert!(!window_shown(true, true));
    assert!(!window_shown(false, false));
    assert!(!window_shown(false, true));
}

#[test]
#[ignore = "requires a GTK display; run under Xvfb"]
fn gtk_controls_preserve_pending_edits_and_wire_lighting_and_navigation() {
    gtk4::init().unwrap();
    gtk4::Settings::default().unwrap().set_gtk_application_prefer_dark_theme(false);
    libadwaita::init().unwrap();
    configure_font_rendering();
    let app = libadwaita::Application::new(None, ApplicationFlags::NON_UNIQUE);
    app.register(None::<&gtk4::gio::Cancellable>).unwrap();
    let model = Rc::new(RefCell::new(Model::offline(4)));
    let (_, wake) = UnixStream::pair().unwrap();
    let session = build_ui(
        &app, &model, &Arc::new(AtomicUsize::new(0)), &Arc::new(AtomicBool::new(true)),
        &Arc::new(AtomicBool::new(false)), &Rc::new(RefCell::new(None)),
        &Arc::new(Mutex::new(Vec::new())), &Arc::new(wake), &Rc::new(RefCell::new(None)),
        &Arc::new((Mutex::new(0), Condvar::new())),
    );
    verify_page_parity(&session);
    verify_undervolt_trial(&session);
    verify_download_button(&session);
    verify_declined_extension(&session);
    assert!(!session.window.hides_on_close(), "closing the window exits the on-demand UI process");
    session.visible.store(false, std::sync::atomic::Ordering::Relaxed);
    session.window.set_visible(false);
    reveal(&session);
    assert!(session.visible.load(std::sync::atomic::Ordering::Relaxed));

    session.built.home.curve.emit_clicked();
    assert_eq!(model.borrow().page, 2);
    session.selected_point.set(Some(1));
    session.built.fans.gpu_link.emit_clicked();
    assert!(!session.curve_cpu.get());
    assert_eq!(session.selected_point.get(), None);
    session.built.fans.cpu_link.emit_clicked();
    assert!(session.curve_cpu.get());
    assert_eq!(session.selected_point.get(), Some(1), "CPU point selection was lost when switching curves");

    session.built.home.light_row.emit_clicked();
    assert_eq!(model.borrow().page, 3);
    let static_index = session.built.keyboard.effect_ids.iter().position(|id| id == "static").unwrap();
    session.built.keyboard.effect_buttons[static_index].emit_clicked();
    session.built.keyboard.brightness.set_value(128.0);
    session.built.keyboard.hex.set_text("123456");
    assert_ne!(model.borrow().state.lighting.color, "#123456", "hex edits should commit only when editing finishes");
    session.built.keyboard.hex.emit_activate();
    session.built.keyboard.hex2.set_text("ABCDEF");
    session.built.keyboard.hex2.emit_activate();
    assert_eq!(model.borrow().state.lighting.brightness, 128);
    assert_eq!(model.borrow().state.lighting.zone_colors, vec!["#123456"; 4]);
    assert_eq!(model.borrow().state.lighting.color2, "#ABCDEF");
    session.built.keyboard.zone_buttons[0].emit_clicked();
    session.built.keyboard.hex.set_text("654321");
    session.built.keyboard.hex.emit_activate();
    assert_eq!(model.borrow().state.lighting.zone_colors, ["#654321", "#123456", "#123456", "#123456"]);

    let mut remote = model.borrow().state.clone();
    remote.lighting.brightness = 255;
    remote.power.stapm_limit = 40_000;
    session.built.power.stapm.scale.set_value(35.0);
    let mut value = victus_core::state_to_value(&remote);
    value["instance"] = "test-daemon".into();
    value["revision"] = 2.into();
    apply_remote_state(&session, &value);
    assert_eq!(model.borrow().state.lighting.brightness, 128, "pending lighting edit was overwritten");
    assert_eq!(power_form(&session).stapm_limit, 35_000, "unsaved power form was overwritten");
    assert_eq!(session.applied_power.borrow().stapm_limit, 40_000);

    session.light_at.set(None);
    apply_remote_state(&session, &value);
    assert_eq!(model.borrow().state.lighting.brightness, 255);
    assert_eq!(paint::round_i32(session.built.keyboard.brightness.value()), 255);
    value["revision"] = 1.into();
    value["power"]["stapm_limit"] = 50_000.into();
    apply_remote_state(&session, &value);
    assert_eq!(session.applied_power.borrow().stapm_limit, 40_000, "stale state was accepted");
    show_page(&session, 4);
    let list = &session.built.sensors.list;
    let laid_out = Instant::now() + Duration::from_secs(2);
    while Instant::now() < laid_out {
        while glib::MainContext::default().iteration(false) {}
        if list.row_at_index(1).is_some_and(|row| row.height() > 0) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(list.row_at_index(1).is_some_and(|row| row.height() > 0), "sensor rows were not allocated");
    let row_y = |name: &str| -> f64 {
        let mut index = 0;
        while let Some(row) = list.row_at_index(index) {
            if row.widget_name() == name {
                let bounds = row.compute_bounds(list).expect("row bounds");
                return f64::from(bounds.y()) + f64::from(bounds.height()) / 2.0;
            }
            index += 1;
        }
        panic!("missing sensor row {name}");
    };
    let y = row_y("cpu-temp");
    assert!(sensor_at_point(&session, 12.0, y).is_some_and(|(pick, _)| pick.key == "cpu-temp" && pick.graphable));
    let group = list.row_at_index(0).expect("group row");
    let group_bounds = group.compute_bounds(list).expect("group bounds");
    assert!(sensor_at_point(&session, 12.0, f64::from(group_bounds.y()) + 2.0).is_none());
    let controllers = list.observe_controllers();
    let mut right_click = None;
    for index in 0..controllers.n_items() {
        if let Some(gesture) = controllers.item(index).and_downcast::<gtk4::GestureClick>() {
            if gesture.button() == 3 {
                right_click = Some(gesture);
                break;
            }
        }
    }
    let right_click = right_click.expect("right-click gesture");
    let release = |gesture: &gtk4::GestureClick, at: f64| {
        let presses = 1i32;
        let x = 12.0f64;
        gesture.emit_by_name::<()>("released", &[&presses, &x, &at]);
        while glib::MainContext::default().iteration(false) {}
    };
    release(&right_click, f64::from(group_bounds.y()) + 2.0);
    let menu = session.sensor_menu.borrow().clone().expect("sensor menu");
    assert!(!menu.is_visible(), "group rows do not open the sensor menu");
    release(&right_click, row_y("pwm-mode"));
    assert!(menu.is_visible(), "sensor menu stays open");
    let graph = menu.child().and_downcast::<gtk4::Button>().expect("graph item");
    assert!(!graph.is_sensitive(), "pwm mode is not graphable");
    assert_eq!(graph.tooltip_text().as_deref(), Some("Not graphable"));
    menu.popdown();
    release(&right_click, y);
    assert!(menu.is_visible(), "sensor menu stays open after right-click release");
    assert!(graph.is_sensitive());
    graph.emit_clicked();
    assert!(session.charts.has_visible(), "graph opens from the sensor menu");
    quit(&session);
    assert!(menu.parent().is_none(), "quit must detach the sensor popover before list disposal");
    verify_hardware_variants(&app);
}

/// The daemon answers "Trial": the user is asked, and closing the window is a no.
fn verify_undervolt_trial(session: &Session) {
    let asked = || gtk4::Window::list_toplevels().into_iter().filter_map(|widget| widget.downcast::<gtk4::Window>().ok())
        .find(|window| window.title().is_some_and(|title| title == "Undervolt") && window.is_visible());
    session.model.borrow_mut().host.undervolt = (-20, -10);
    control_result(session, ControlRequest::Undervolt(-90, -10), Ok(format!("{}applied", victus_core::UNDERVOLT_TRIAL)));
    assert_eq!(session.model.borrow().host.undervolt, (-20, -10), "an unconfirmed undervolt was saved");
    let question = asked().expect("trial question");
    settle_ui();
    let focus = gtk4::prelude::GtkWindowExt::focus(&question).expect("focused button");
    assert!(focus.is::<gtk4::Button>(), "the text has the focus, which selects it");
    question.close();
    let (kind, result) = loop {
        // Changing pages has queued other events.
        if let BackgroundEvent::Control(kind, result) = session.events_rx.borrow().recv_timeout(Duration::from_secs(5)).unwrap() { break (kind, result); }
    };
    assert!(matches!(kind, ControlRequest::UndervoltRevert));
    control_result(session, kind, result);
    assert_eq!(session.built.power.uv_core.scale.value(), -20.0);
    control_result(session, ControlRequest::UndervoltKeep(-90, -10), Ok("kept".into()));
    assert_eq!(session.model.borrow().host.undervolt, (-90, -10));
    assert!(session.built.power.uv_apply.is_sensitive());
}

/// The button comes with a newer release, survives a failed check, and asks.
fn verify_download_button(session: &Rc<Session>) {
    let shown = || session.update.borrow().is_some();
    assert!(!shown());
    maintenance::show_startup_release(session, Release::Failed);
    maintenance::show_startup_release(session, Release::Current);
    assert!(!shown());
    maintenance::show_startup_release(session, Release::Available("9.9.9".into()));
    assert!(shown());
    maintenance::show_release(session, Release::Failed);
    assert!(shown(), "a failed check hid the update");
    settle_ui();
    snapshot_ui(session, "update-button");
    let height = f64::from(session.built.sidebar.height());
    let y = paint::nav_buttons(true, true, height).into_iter().find(|button| button.page == paint::NAV_UPDATE).unwrap().y + 20.0;
    let click = session.built.sidebar.observe_controllers().into_iter().flatten()
        .find_map(|controller| controller.downcast::<gtk4::GestureClick>().ok()).expect("sidebar click");
    let page = session.model.borrow().page;
    click.emit_by_name::<()>("released", &[&1_i32, &31.0_f64, &y]);
    let question = gtk4::Window::list_toplevels().into_iter().filter_map(|widget| widget.downcast::<gtk4::Window>().ok())
        .find(|window| window.title().is_some_and(|title| title == "Update available") && window.is_visible()).expect("update question");
    question.close();
    assert_eq!(session.model.borrow().page, page);
    maintenance::show_release(session, Release::Current);
    assert!(!shown());
}

fn settle_ui() {
    let end = Instant::now() + Duration::from_millis(350);
    while Instant::now() < end {
        while glib::MainContext::default().iteration(false) {}
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn snapshot_ui(session: &Session, name: &str) {
    settle_ui();
    let Some(folder) = std::env::var_os("VICTUS_HUB_UI_SNAPSHOTS").map(PathBuf::from) else { return };
    std::fs::create_dir_all(&folder).unwrap();
    let paintable = gtk4::WidgetPaintable::new(Some(&session.built.root));
    let mut node = None;
    for _ in 0..10 {
        let snapshot = gtk4::Snapshot::new();
        paintable.snapshot(&snapshot, f64::from(session.built.root.width()), f64::from(session.built.root.height()));
        node = snapshot.to_node();
        if node.is_some() { break; }
        std::thread::sleep(Duration::from_millis(20));
        while glib::MainContext::default().iteration(false) {}
    }
    let node = node.unwrap_or_else(|| panic!("rendered UI for {name}: {}×{}", session.built.root.width(), session.built.root.height()));
    let texture = session.window.renderer().unwrap().render_texture(&node, None);
    texture.save_to_png(folder.join(format!("{name}-gtk.png"))).unwrap();
}

fn verify_page_parity(session: &Session) {
    let original = session.model.borrow().clone();
    session.model.borrow_mut().state.lighting.enabled = true;
    sync_controls(session);
    assert!(!session.built.power.limits.is_visible());
    assert!(!session.built.power.apply.is_sensitive());
    assert!(session.built.power.freq_sliders.is_visible(), "unavailable frequency controls stay visible but disabled");
    assert!(!session.built.power.freq_sliders.is_sensitive());
    assert!(session.built.settings.shortcut_clear.is_sensitive());
    assert_eq!(session.built.settings.shortcut.text(), "Omen Key");
    for (index, name) in PAGE_NAMES.iter().enumerate() {
        show_page(session, index);
        snapshot_ui(session, name);
        assert_eq!(session.window.width(), page_width(index), "{name} page forces a wider window than Qt");
    }
    let group = session.built.sensors.list.row_at_index(0).unwrap();
    let first_sensor = session.built.sensors.list.row_at_index(1).unwrap();
    let branch = group.child().unwrap().first_child().and_downcast::<gtk4::Button>().unwrap();
    session.built.sensors.list.select_row(Some(&group));
    assert!(first_sensor.is_visible(), "selecting a group must not collapse it");
    branch.emit_clicked();
    assert!(!first_sensor.is_visible());
    branch.emit_clicked();
    assert!(first_sensor.is_visible());
    session.built.sensors.list.unselect_all();
    session.model.borrow_mut().state.power.enabled = true;
    sync_controls(session);
    show_page(session, 1);
    assert!(session.built.power.limits.is_visible());
    session.built.power.stapm.scale.set_value(35.0);
    assert!(session.built.power.apply.is_sensitive(), "power changes enable Apply");
    assert!(session.built.power.stapm.value.text().ends_with(" W"));
    session.built.power.stapm.value.set_text("42 W");
    session.built.power.stapm.value.update();
    assert_eq!(paint::round_i32(session.built.power.stapm.scale.value()), 42, "numeric suffix prevents editing");
    snapshot_ui(session, "power-enabled");
    { let mut model = session.model.borrow_mut(); model.state.fan = model.state.fan.with_mode(FanMode::Custom); }
    refresh_view(session);
    show_page(session, 2);
    snapshot_ui(session, "fans-custom");
    show_page(session, 3);
    for effect in ["off", "wave", "cycle"] {
        let index = session.built.keyboard.effect_ids.iter().position(|id| id == effect).unwrap();
        session.built.keyboard.effect_buttons[index].emit_clicked();
        let expects_color = effect == "wave";
        assert_eq!(session.built.keyboard.color_box.is_visible(), expects_color);
        assert_eq!(session.built.keyboard.color2_box.is_visible(), expects_color);
        assert_eq!(session.built.keyboard.zone_row.is_visible(), expects_color);
        assert_eq!(session.built.keyboard.speed_row.is_visible(), effect != "off");
        snapshot_ui(session, &format!("keyboard-{effect}"));
    }
    let old_color = session.model.borrow().state.lighting.color.clone();
    session.built.keyboard.hex.set_text("GGGGGG");
    session.built.keyboard.hex.emit_activate();
    assert_eq!(session.model.borrow().state.lighting.color, old_color, "invalid hex editing changes the lighting policy");
    let hue = session.strip_hue.get();
    session.built.keyboard.hex.set_text("808080");
    session.built.keyboard.hex.emit_activate();
    assert_eq!(session.strip_hue.get().to_bits(), hue.to_bits(), "an achromatic color loses the shade strip's hue");
    session.light_at.set(None);
    session.fan_at.set(None);
    *session.model.borrow_mut() = original;
    sync_controls(session);
    show_page(session, 0);
}

fn verify_hardware_variants(app: &libadwaita::Application) {
    for (intel, zones, name) in [(true, 1, "intel-single"), (false, 4, "amd-mux")] {
        let mut model = Model::offline(zones);
        model.host.intel = intel;
        model.host.undervolt_kind = Some(if intel { UndervoltKind::Intel } else { UndervoltKind::Amd });
        model.host.frequency = Some(crate::FrequencyWindow { lower: 400_000, upper: 5_000_000, minimum: 800_000, maximum: 4_200_000, policies: 8, mixed: true });
        model.host.product = "HP Victus (test board)".into();
        model.host.gpu_name = "NVIDIA GeForce RTX 4060".into();
        model.host.mux = vec![crate::MuxChoice { label: "Hybrid".into(), index: 0 }, crate::MuxChoice { label: "Discrete".into(), index: 1 }];
        model.host.mux_index = 0;
        if intel { model.state.fan.manual_preset = Some("max".into()); model.state.fan.max_return = "cool".into(); }
        model.host.gpu_power = !intel;
        model.host.power_gain = !intel;
        model.host.battery_limit = !intel;
        model.host.separate_fans = !intel;
        if !intel { model.state.fan.custom_enabled = true; model.state.fan.separate_fans = true; }
        model.state.gpu_power = 2;
        model.state.lighting.enabled = true;
        model.state.power.enabled = true;
        let model = Rc::new(RefCell::new(model));
        let (_, wake) = UnixStream::pair().unwrap();
        let session = build_ui(app, &model, &Arc::new(AtomicUsize::new(0)), &Arc::new(AtomicBool::new(true)),
            &Arc::new(AtomicBool::new(false)), &Rc::new(RefCell::new(None)), &Arc::new(Mutex::new(Vec::new())),
            &Arc::new(wake), &Rc::new(RefCell::new(None)), &Arc::new((Mutex::new(0), Condvar::new())));
        assert_eq!(session.built.power.stapm.row.is_visible(), !intel);
        assert_eq!(session.built.power.tctl.row.is_visible(), !intel);
        assert!(session.built.power.uv_wrap.is_visible());
        assert_eq!(session.built.power.uv_cache.row.is_visible(), intel);
        assert_eq!(session.built.power.uv_core.scale.adjustment().lower(), if intel { -250.0 } else { -30.0 });
        assert_eq!(session.built.fans.max_row.is_visible(), intel);
        assert_eq!(session.built.fans.separate_row.is_visible(), !intel);
        assert_eq!(session.built.fans.separate.is_active(), !intel);
        assert_eq!(session.built.fans.max_return.selected(), u32::from(intel));
        session.built.fans.max_return.set_selected(3);
        assert_eq!(model.borrow().state.fan.max_return, "30");
        let settings = &session.built.settings;
        for wrap in [&settings.gpu_wrap, &settings.gain_wrap, &settings.limit_wrap] { assert_eq!(wrap.is_visible(), !intel); }
        assert!(settings.gpu_buttons[2].has_css_class("on"));
        settings.gpu_buttons[3].emit_clicked();
        assert_eq!(model.borrow().state.gpu_power, 3);
        // Showing the page sends nothing, and no limit is shown as 100 %.
        assert_eq!((settings.limit.scale.value(), settings.limit.value.value(), settings.gain.scale.value()), (100.0, 100.0, 0.0));
        assert!(session.firmware_at.get().is_none());
        settings.limit.scale.set_value(80.0);
        settings.gain.value.set_value(10.0);
        assert_eq!(model.borrow().state.battery_limit, 0, "only sent once the slider is still");
        assert!(session.firmware_at.get().is_some());
        std::thread::sleep(Duration::from_millis(600));
        settle_ui();
        assert_eq!((model.borrow().state.battery_limit, model.borrow().state.power_gain), (80, 10));
        assert_eq!((settings.limit.value.value(), settings.gain.scale.value()), (80.0, 10.0));
        assert_eq!([49.6, 95.0, 96.0, 100.0].map(super::actions::battery_limit_from_slider), [50, 95, 0, 0]);
        assert_eq!(session.built.keyboard.zone_row.is_visible(), zones > 1);
        assert_eq!(session.built.home.gpu_name.text(), "RTX 4060");
        assert_eq!(session.built.home.footer_left.text(), "HP Victus");
        assert!(session.built.power.freq_note.text().contains("all 8 CPU policies"));
        assert!(session.built.power.freq_note.text().contains("Current limits differ"));
        for index in [0, 1, 2, 3, 5] {
            show_page(&session, index);
            snapshot_ui(&session, &format!("{name}-{}", PAGE_NAMES[index]));
            if index == 5 && let Some(page) = session.built.settings.limit_wrap.ancestor(gtk4::ScrolledWindow::static_type()).and_downcast::<gtk4::ScrolledWindow>() {
                page.vadjustment().set_value(f64::MAX);
                snapshot_ui(&session, &format!("{name}-settings-end"));
            }
            assert_eq!(session.window.width(), page_width(index));
        }
        session.built.keyboard.idle_enabled.set_active(true);
        assert!(session.built.keyboard.idle.is_sensitive());
        session.built.keyboard.idle.set_value(45.0);
        assert_eq!(model.borrow().state.lighting.idle_timeout, 45);
        session.built.keyboard.idle_enabled.set_active(false);
        assert_eq!(model.borrow().state.lighting.idle_timeout, 0);
        session.built.power.slow.scale.set_value(45.0);
        if intel { assert_eq!(paint::round_i32(session.built.power.fast.scale.value()), 45); }
        assert!(session.built.power.apply.is_sensitive());
        control_result(&session, ControlRequest::Power(power_form(&session)), Ok(String::new()));
        assert!(!session.built.power.apply.is_sensitive(), "Apply stays disabled after a successful save");
        maintenance::show_release(&session, Release::Current);
        assert!(session.built.settings.update_status.is_visible());
        assert!(session.built.settings.update_status.has_css_class("ok"));
        maintenance::show_release(&session, Release::Failed);
        assert!(!session.built.settings.update_status.has_css_class("ok"));
        let response = Rc::new(Cell::new(None));
        let received = Rc::clone(&response);
        let dialog = widgets::message_dialog(&session.window, "Parity dialog", "Match Qt's compact modal layout.",
            &[("Cancel", gtk4::ResponseType::Cancel), ("Apply", gtk4::ResponseType::Accept)]);
        dialog.set_default_response(gtk4::ResponseType::Cancel);
        dialog.connect_response(move |window, id| { received.set(Some(id)); window.close(); });
        dialog.present();
        settle_ui();
        let window = gtk4::Window::list_toplevels().into_iter().filter_map(|widget| widget.downcast::<gtk4::Window>().ok())
            .find(|window| window.title().as_deref() == Some("Parity dialog")).unwrap();
        window.default_widget().and_downcast::<gtk4::Button>().unwrap().emit_clicked();
        assert_eq!(response.get(), Some(gtk4::ResponseType::Cancel));
        quit(&session);
    }
}

#[test]
fn frequency_range_is_the_intersection_of_all_policies() {
    let policy = |lower, upper, minimum, maximum| victus_hw::FrequencyPolicy {
        path: PathBuf::new(), hardware_min: lower, hardware_max: upper, minimum, maximum,
    };
    let policies = [policy(400_000, 5_000_000, 400_000, 5_000_000), policy(800_000, 3_800_000, 800_000, 3_800_000)];
    let common = frequency_window(&policies).unwrap();
    assert_eq!((common.lower, common.upper, common.minimum, common.maximum), (800_000, 3_800_000, 800_000, 3_800_000));
    assert!(common.mixed);
    assert!(frequency_window(&[policy(400_000, 700_000, 400_000, 700_000), policy(800_000, 3_800_000, 800_000, 3_800_000)]).is_err());
}

#[test]
#[ignore = "requires a GTK display; run under Xvfb"]
fn fan_mode_explanation_uses_one_line() {
    gtk4::init().unwrap();
    libadwaita::init().unwrap();
    configure_font_rendering();
    let app = libadwaita::Application::new(None, ApplicationFlags::NON_UNIQUE);
    app.register(None::<&gtk4::gio::Cancellable>).unwrap();
    let model = Rc::new(RefCell::new(Model::offline(4)));
    let (_, wake) = UnixStream::pair().unwrap();
    let session = build_ui(
        &app, &model, &Arc::new(AtomicUsize::new(0)), &Arc::new(AtomicBool::new(true)),
        &Arc::new(AtomicBool::new(false)), &Rc::new(RefCell::new(None)),
        &Arc::new(Mutex::new(Vec::new())), &Arc::new(wake), &Rc::new(RefCell::new(None)),
        &Arc::new((Mutex::new(0), Condvar::new())),
    );
    show_page(&session, 2);
    for mode in [FanMode::Auto, FanMode::Smart, FanMode::Max] {
        { let mut model = session.model.borrow_mut(); model.state.fan = model.state.fan.with_mode(mode); }
        refresh_view(&session);
        settle_ui();
        let layout = session.built.fans.info.layout();
        let lines = layout.line_count();
        assert_eq!(lines, 1, "{mode:?} explanation is {}px wide", session.built.fans.info.width());
        snapshot_ui(&session, &format!("fans-{}", mode.key()));
    }
    quit(&session);
}

#[test]
#[ignore = "requires a GTK display; run under Xvfb"]
fn frequency_sliders_show_kernel_limits_not_the_hardware_floor() {
    gtk4::init().unwrap();
    libadwaita::init().unwrap();
    let app = libadwaita::Application::new(None, ApplicationFlags::NON_UNIQUE);
    app.register(None::<&gtk4::gio::Cancellable>).unwrap();
    let model = Rc::new(RefCell::new(Model::offline(1)));
    let (_, wake) = UnixStream::pair().unwrap();
    let session = build_ui(
        &app, &model, &Arc::new(AtomicUsize::new(0)), &Arc::new(AtomicBool::new(true)),
        &Arc::new(AtomicBool::new(false)), &Rc::new(RefCell::new(None)),
        &Arc::new(Mutex::new(Vec::new())), &Arc::new(wake), &Rc::new(RefCell::new(None)),
        &Arc::new((Mutex::new(0), Condvar::new())),
    );
    // Startup has no policy yet, same as the real window. The later read is the
    // hardware floor plus the kernel's current scaling limits.
    apply_frequency_view(&session, Ok(crate::FrequencyWindow {
        lower: 419_421,
        upper: 5_137_904,
        minimum: 1_658_352,
        maximum: 4_600_000,
        policies: 16,
        mixed: false,
    }));
    let shown = (
        session.built.power.freq_min.value.value(),
        session.built.power.freq_max.value.value(),
        session.built.power.freq_min.scale.value(),
        session.built.power.freq_max.scale.value(),
    );
    assert_eq!(shown, (1658.352, 4600.0, 1_658_352.0, 4_600_000.0), "CPU min and max both stuck: {shown:?}");
    // A second identical policy must not move a pending edit back to the floor.
    session.built.power.freq_min.scale.set_value(1_200_000.0);
    apply_frequency_view(&session, Ok(crate::FrequencyWindow {
        lower: 419_421,
        upper: 5_137_904,
        minimum: 1_658_352,
        maximum: 4_600_000,
        policies: 16,
        mixed: false,
    }));
    assert_eq!(session.built.power.freq_min.scale.value(), 1_200_000.0);
}

#[test]
#[ignore = "requires a GTK display; run under Xvfb"]
fn power_sliders_show_saved_limits_not_the_range_floor() {
    gtk4::init().unwrap();
    libadwaita::init().unwrap();
    let app = libadwaita::Application::new(None, ApplicationFlags::NON_UNIQUE);
    app.register(None::<&gtk4::gio::Cancellable>).unwrap();
    let mut model = Model::offline(1);
    model.state.power.enabled = true;
    model.state.power.stapm_limit = 40_000;
    model.state.power.fast_limit = 55_000;
    model.state.power.slow_limit = 35_000;
    model.state.power.tctl_temp = 90;
    model.state.power.reapply_seconds = 8;
    let model = Rc::new(RefCell::new(model));
    let (_, wake) = UnixStream::pair().unwrap();
    let session = build_ui(
        &app, &model, &Arc::new(AtomicUsize::new(0)), &Arc::new(AtomicBool::new(true)),
        &Arc::new(AtomicBool::new(false)), &Rc::new(RefCell::new(None)),
        &Arc::new(Mutex::new(Vec::new())), &Arc::new(wake), &Rc::new(RefCell::new(None)),
        &Arc::new((Mutex::new(0), Condvar::new())),
    );
    let shown = |slider: &crate::ui::widgets::Slider| (slider.scale.value(), slider.value.value());
    assert_eq!(shown(&session.built.power.stapm), (40.0, 40.0), "STAPM stuck on the 15 W floor");
    assert_eq!(shown(&session.built.power.fast), (55.0, 55.0), "fast limit stuck on the 15 W floor");
    assert_eq!(shown(&session.built.power.slow), (35.0, 35.0), "slow limit stuck on the 15 W floor");
    assert_eq!(shown(&session.built.power.tctl), (90.0, 90.0), "Tctl stuck on the 75 °C floor");
    assert_eq!(shown(&session.built.power.reapply), (8.0, 8.0), "reapply stuck on 1 s");
    assert_eq!(session.built.power.stapm.value.text().as_str(), "40 W");
    assert_eq!(session.built.power.tctl.value.text().as_str(), "90 °C");
    assert_eq!(session.built.power.reapply.value.text().as_str(), "8 s");

    let mut remote = model.borrow().state.clone();
    remote.power.stapm_limit = 45_000;
    remote.power.tctl_temp = 88;
    remote.power.reapply_seconds = 12;
    let mut value = victus_core::state_to_value(&remote);
    value["instance"] = "test-daemon".into();
    value["revision"] = 1.into();
    apply_remote_state(&session, &value);
    assert_eq!(shown(&session.built.power.stapm), (45.0, 45.0));
    assert_eq!(shown(&session.built.power.tctl), (88.0, 88.0));
    assert_eq!(shown(&session.built.power.reapply), (12.0, 12.0));

    session.built.power.stapm.scale.set_value(42.0);
    value["revision"] = 2.into();
    value["power"]["stapm_limit"] = 50_000.into();
    apply_remote_state(&session, &value);
    assert_eq!(shown(&session.built.power.stapm), (42.0, 42.0), "a pending power edit was overwritten");
    quit(&session);
}

#[test]
#[ignore = "requires a GTK display; run under Xvfb"]
fn per_key_and_white_keyboards_show_only_what_they_can_do() {
    gtk4::init().unwrap();
    libadwaita::init().unwrap();
    configure_font_rendering();
    let app = libadwaita::Application::new(None, ApplicationFlags::NON_UNIQUE);
    app.register(None::<&gtk4::gio::Cancellable>).unwrap();
    let open = |model: Model| {
        let model = Rc::new(RefCell::new(model));
        let (_, wake) = UnixStream::pair().unwrap();
        let session = build_ui(
            &app, &model, &Arc::new(AtomicUsize::new(0)), &Arc::new(AtomicBool::new(true)),
            &Arc::new(AtomicBool::new(false)), &Rc::new(RefCell::new(None)),
            &Arc::new(Mutex::new(Vec::new())), &Arc::new(wake), &Rc::new(RefCell::new(None)),
            &Arc::new((Mutex::new(0), Condvar::new())),
        );
        show_page(&session, 3);
        settle_ui();
        session
    };

    let mut model = Model::offline(1);
    model.set_keys(victus_hw::sample_keys());
    model.state.lighting.enabled = true;
    model.state.lighting.zone_colors = ["#ff0000", "#00ff00", "#0000ff", "#ffffff"].map(str::to_owned).to_vec();
    let session = open(model);
    assert_eq!(session.built.keyboard.zone_buttons.len(), 1);
    assert_eq!(session.window.width(), page_width(3));
    let area = &session.built.keyboard.visual;
    let (width, height) = (f64::from(area.width()), f64::from(area.height()));
    let q = session.model.borrow().host.keys.iter().position(|key| key.label == "Q").unwrap();
    let (x, y) = (0..height as i32).flat_map(|y| (0..width as i32).map(move |x| (f64::from(x), f64::from(y))))
        .find(|(x, y)| paint::key_at(width, height, &session.model.borrow().host.keys, *x, *y) == Some(q)).unwrap();
    super::keyboard::pick_key(&session, x, y);
    session.built.keyboard.hex.set_text("FF8000");
    session.built.keyboard.hex.emit_activate();
    let colors = session.model.borrow().state.lighting.zone_colors.clone();
    assert_eq!(colors.len(), 90);
    assert_eq!(colors.iter().enumerate().filter(|(_, color)| *color == "#FF8000").map(|(index, _)| index).collect::<Vec<_>>(), [q]);
    snapshot_ui(&session, "keyboard-per-key");
    super::keyboard::pick_key(&session, x, y);
    assert_eq!(session.zone_target.get(), -1);
    session.model.borrow_mut().state.lighting.effect = "wave_rainbow".into();
    refresh_view(&session);
    snapshot_ui(&session, "keyboard-per-key-rainbow");
    show_page(&session, 0);
    snapshot_ui(&session, "home-per-key");
    session.light_at.set(None);
    quit(&session);

    let mut model = Model::offline(1);
    model.host.keyboard_white = true;
    model.state.lighting.enabled = true;
    model.state.lighting.effect = "breathing".into();
    let session = open(model);
    let page = &session.built.keyboard;
    assert_eq!(page.effect_ids, ["off", "static"]);
    assert!(!page.color_box.is_visible() && !page.zone_row.is_visible() && !page.speed_row.is_visible() && !page.color2_box.is_visible());
    snapshot_ui(&session, "keyboard-white");
    page.effect_buttons[0].emit_clicked();
    assert!(!session.model.borrow().state.lighting.enabled);
    page.effect_buttons[1].emit_clicked();
    assert!(session.model.borrow().state.lighting.enabled);
    session.light_at.set(None);
    quit(&session);
}

#[test]
fn the_download_button_sits_right_above_settings_when_there_is_an_update() {
    let buttons = paint::nav_buttons(true, true, 690.0);
    let y = |page| buttons.iter().find(|button| button.page == page).unwrap().y;
    assert!(y(4) < y(paint::NAV_UPDATE) && y(paint::NAV_UPDATE) < y(5));
    assert_eq!(paint::nav_page(true, true, 690.0, 31.0, y(paint::NAV_UPDATE) + 5.0), Some(paint::NAV_UPDATE));
    assert_eq!(paint::nav_page(true, false, 690.0, 31.0, y(paint::NAV_UPDATE) + 5.0), None);
    assert_eq!(paint::nav_page(true, false, 690.0, 31.0, y(5) + 5.0), Some(5));
}

#[test]
fn the_overlay_setting_knows_the_desktop() {
    for (names, wayland, expected) in [
        ("GNOME", true, Desktop::Gnome),
        ("ubuntu:GNOME", false, Desktop::Gnome),
        ("KDE", true, Desktop::Kde),
        ("KDE", false, Desktop::Unsupported),
        ("sway", true, Desktop::OtherWayland),
        ("X-Cinnamon", false, Desktop::Unsupported),
        ("", true, Desktop::OtherWayland),
    ] {
        assert_eq!(desktop(names, wayland), expected, "{names} {wayland}");
    }
}

/// Answers like the daemon and passes on what was asked, except for sensors.
fn fake_daemon(socket: &std::path::Path) -> std::sync::mpsc::Receiver<String> {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
            let answer = if line.starts_with("set-profile") { "ERR\thardware command already pending\n" } else { "OK\tfan-config\n" };
            stream.write_all(answer.as_bytes()).unwrap();
            tx.send(line.trim().to_owned()).unwrap();
        }
    });
    rx
}

#[test]
#[ignore = "requires a GTK display; run under Xvfb"]
fn the_overlay_shows_the_laptop_and_sends_choices() {
    gtk4::init().unwrap();
    libadwaita::init().unwrap();
    configure_font_rendering();
    let app = libadwaita::Application::new(None, ApplicationFlags::NON_UNIQUE);
    app.register(None::<&gtk4::gio::Cancellable>).unwrap();
    let scratch = victus_core::offline_scratch("overlay");
    let socket = scratch.join("daemon.sock");
    let requests = fake_daemon(&socket);
    let window = gtk4::ApplicationWindow::new(&app);
    install_css(&window, &gtk4::CssProvider::new());
    let panel = overlay::fill(&window, socket);
    window.present();

    let mut state = victus_core::state_to_value(&victus_core::DaemonState::default());
    state["profile"] = 2.into();
    state["capabilities"] = serde_json::json!({"fan_modes": ["auto", "max"]});
    panel.show_state(&state);
    let on = |button: &gtk4::Button| button.has_css_class("on");
    assert_eq!(panel.profiles.iter().map(on).collect::<Vec<_>>(), [false, false, true]);
    assert_eq!(panel.fans.iter().map(|(_, button)| on(button)).collect::<Vec<_>>(), [true, false, false, false]);
    assert_eq!(panel.fans.iter().map(|(_, button)| button.get_visible()).collect::<Vec<_>>(), [true, false, true, false]);
    assert!(panel.root.has_css_class("performance"));

    let mut sensors = victus_core::SensorSnapshot { cpu_temp_c: Some(96.4), cpu_usage_pct: Some(34.0), ..Default::default() };
    sensors.cpu_power.value = "45.2 W".into();
    sensors.cpu_fan.value = "2100 RPM".into();
    sensors.gpu_power.value = "Unavailable".into();
    sensors.gpu_fan.value = "Unavailable".into();
    panel.show_sensors(&sensors);
    assert_eq!(panel.cpu.temp.text(), "96");
    assert!(panel.cpu.temp.has_css_class("hot"));
    assert_eq!(panel.cpu.usage.text(), "34%");
    assert!((panel.cpu.bar.fraction() - 0.34).abs() < 0.001);
    assert_eq!(panel.cpu.detail.text(), "45 W · 2100 RPM");
    assert_eq!((panel.gpu.temp.text().as_str(), panel.gpu.detail.text().as_str()), ("—", ""));
    assert_eq!(panel.ram.text(), "—");
    assert_eq!(panel.ram_bar.fraction(), 0.0);

    let wait = |done: &dyn Fn() -> bool| {
        let end = Instant::now() + Duration::from_secs(5);
        while !done() && Instant::now() < end { glib::MainContext::default().iteration(false); std::thread::sleep(Duration::from_millis(1)); }
        assert!(done());
    };
    panel.fans[2].1.emit_clicked();
    assert!(!panel.fans[2].1.is_sensitive());
    wait(&|| panel.fans[2].1.is_sensitive());
    let request = requests.recv_timeout(Duration::from_secs(1)).unwrap();
    let config = serde_json::from_str(request.strip_prefix("fan-config\t").unwrap()).unwrap();
    assert_eq!(FanMode::from_config(&victus_core::config_from_value(&config)), FanMode::Max);
    assert!(!panel.status.is_visible());
    panel.profiles[0].emit_clicked();
    wait(&|| panel.profiles[0].is_sensitive());
    assert_eq!(requests.recv_timeout(Duration::from_secs(1)).unwrap(), "set-profile\t0");
    assert!(panel.status.is_visible() && panel.status.text().contains("pending"));
    assert!(on(&panel.profiles[2]), "a refused choice was marked");

    let start = readout::Settings::default();
    let chosen = std::rc::Rc::new(std::cell::Cell::new(start));
    let seen = std::rc::Rc::clone(&chosen);
    panel.connect_readout(start, move |settings| { seen.set(settings); Ok(()) });
    assert!(on(&panel.spots[0]) && !panel.customize.is_sensitive());
    panel.spots[6].emit_clicked();
    panel.customize.emit_clicked();
    {
        let choices = panel.choices.borrow();
        let choices = choices.as_ref().expect("choices for the readout");
        assert!(on(&choices.layouts[0]) && on(&choices.sizes[1]) && on(&choices.backgrounds[3]));
        choices.layouts[1].emit_clicked();
        choices.sizes[2].emit_clicked();
        choices.backgrounds[1].emit_clicked();
        assert!(on(&choices.layouts[1]) && on(&choices.sizes[2]) && on(&choices.backgrounds[1]) && !on(&choices.backgrounds[3]));
    }
    let wanted = readout::Settings {
        pinned: true, spot: readout::Spot::BottomRight, background: 25, layout: readout::Layout::Line, size: readout::TextSize::Large, ..start
    };
    assert_eq!(chosen.get(), wanted);
    assert!(on(&panel.spots[6]) && !on(&panel.spots[0]));
    panel.spots[0].emit_clicked();
    assert_eq!(chosen.get(), readout::Settings { pinned: false, ..wanted });
    assert!(panel.choices.borrow().is_none() && panel.side.borrow().is_none(), "choices for no readout");
    let seen = std::rc::Rc::clone(&chosen);
    let (_, items) = readout_choices::Choices::new(start, move |change| { let mut settings = seen.get(); change(&mut settings); seen.set(settings); });
    chosen.set(start);
    assert!(items[0].is_active() && !items[8].is_active());
    items[0].set_active(false);
    items[8].set_active(true);
    assert_eq!(chosen.get().show, start.show.with(readout::Item::Fps, false).with(readout::Item::Vram, true));

    let strip = readout_view::Readout::new(gtk4::ApplicationWindow::new(&app), readout::Settings { layout: readout::Layout::Line, ..start });
    let shown = strip.content_size();
    strip.count_frames(true);
    let counted = strip.content_size();
    assert!(counted.0 > shown.0 && counted.1 == shown.1, "{shown:?} {counted:?}");
    strip.show(Some(&sensors));
    let read = strip.content_size();
    strip.apply(readout::Settings { layout: readout::Layout::Line, size: readout::TextSize::Large, ..start });
    assert!(strip.content_size().0 > read.0 && strip.content_size().1 > read.1);
    strip.apply(start);
    assert!(strip.content_size().1 > strip.content_size().0 / 2, "a card is not a strip");
    strip.apply(readout::Settings { show: readout::Items::of(&[]), ..start });
    assert_eq!(strip.content_size(), (0, 0));
    strip.apply(start);
    verify_moving_the_readout(&panel, &strip, &chosen, &wait);
    strip.window.destroy();

    let conf = scratch.join("overlay.conf");
    let sampler = sampler::Sampler::new(scratch.join("daemon.sock"));
    let graphs = graphs::Graphs::new(Rc::clone(&sampler), conf.clone());
    panel.connect_graphs(&graphs);
    panel.graph.emit_clicked();
    assert!(panel.side.borrow().is_some() && !graphs.open.get(), "an empty graph window opened");
    let (_, _, checks) = graphs::picker(&graphs);
    checks[0].set_active(true);
    assert!(graphs.open.get() && graphs.root.parent().is_some());
    let height = || graphs.root.measure(gtk4::Orientation::Vertical, -1).1;
    let one = height();
    checks[1].set_active(true);
    checks[3].set_active(true);
    assert!(height() >= one + 2 * 80, "the window did not grow with its graphs");
    assert_eq!(sampler.keys(), ["cpu-temp", "cpu-usage", "gpu-temp"]);
    checks[1].set_active(false);
    graphs.pin.emit_clicked();
    let saved = graphs::GraphSettings::load(&conf);
    assert!(saved.shown && saved.pinned && saved.sensors == ["cpu-temp", "gpu-temp"]);
    assert!(graphs.leave() && graphs.open.get() && graphs.root.parent().is_none(), "pinned graphs did not stay");
    panel.connect_graphs(&graphs);
    graphs.close.emit_clicked();
    assert!(!graphs.open.get() && sampler.keys().is_empty(), "closed graphs still read the sensors");
    assert_eq!(graphs::GraphSettings::load(&conf), graphs::GraphSettings { shown: false, pinned: false, ..saved });
    graphs.show();
    assert!(!graphs.leave() && !graphs.open.get(), "graphs stayed without a pin");
    assert!(graphs::GraphSettings::load(&conf).shown, "closing the panel closed the graphs for good");
    window.destroy();
    let _ = std::fs::remove_dir_all(scratch);
}

fn verify_moving_the_readout(
    panel: &std::rc::Rc<overlay::Panel>, readout: &readout_view::Readout, chosen: &std::cell::Cell<readout::Settings>, wait: &dyn Fn(&dyn Fn() -> bool),
) {
    use readout::Spot;
    panel.spots[1].emit_clicked();
    let holder = panel.hold_readout(|| None);
    readout.window.set_child(None::<&gtk4::Widget>);
    holder.hold(&readout.area, Spot::TopLeft);
    let layer = readout.area.parent().expect("the panel's window");
    let at = || {
        let bounds = readout.area.compute_bounds(&layer).expect("a place");
        (bounds.x() as i32 - 12, bounds.y() as i32 - 12)
    };
    wait(&|| readout.area.width() > 1);
    assert_eq!(at(), (0, 0));
    holder.drag_by((2.0, 1.0));
    assert_eq!(chosen.get().spot, Spot::TopLeft, "a click moved the readout");
    holder.drag_by((0.0, 60.0));
    assert_eq!(chosen.get().spot, Spot::At(0, 60));
    assert!(panel.spots.iter().all(|button| !button.has_css_class("on")), "a button for a place without one");
    wait(&|| at() == (0, 60));
    holder.drag_by((10.0, -45.0));
    assert_eq!(chosen.get().spot, Spot::TopLeft, "it did not snap");
    assert!(panel.spots[1].has_css_class("on"));
    wait(&|| at() == (0, 0));
    holder.release();
    assert!(readout.area.parent().is_none());
}

fn verify_declined_extension(session: &std::rc::Rc<Session>) {
    session.built.settings.overlay.set_active(true);
    ask_to_install(session);
    let dialog = gtk4::Window::list_toplevels().into_iter().filter_map(|window| window.downcast::<gtk4::Window>().ok())
        .find(|window| window.title().as_deref() == Some("GNOME extension")).expect("install question");
    dialog.close();
    assert!(!session.built.settings.overlay.is_active(), "the overlay stayed on without its extension");
    assert!(!session.built.settings.overlay_status.is_visible());
}
