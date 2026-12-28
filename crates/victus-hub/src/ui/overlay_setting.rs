//! The overlay's switch in Settings. On GNOME it installs and enables a Shell
//! extension. On KDE the tray takes the key and starts `victus-hub-overlay`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gtk4::gio;
use gtk4::glib;
use gtk4::glib::variant::ToVariant;
use gtk4::prelude::*;

use super::session::Session;
use super::tray_launch::{ensure_tray, sibling_program, tray_is_running, TRAY_BUS_NAME};
use super::widgets;
use crate::gnome;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Desktop {
    Gnome,
    Kde,
    /// Perhaps with wlr-layer-shell, but without a way to take the key.
    OtherWayland,
    Unsupported,
}

pub(super) fn desktop(names: &str, wayland: bool) -> Desktop {
    let is = |wanted: &str| names.split(':').any(|name| name.eq_ignore_ascii_case(wanted));
    if is("GNOME") {
        Desktop::Gnome
    } else if !wayland {
        Desktop::Unsupported
    } else if is("KDE") {
        Desktop::Kde
    } else {
        Desktop::OtherWayland
    }
}

fn current_desktop() -> Desktop {
    let names = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    desktop(&names, std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()))
}

fn overlay_program() -> Option<PathBuf> {
    sibling_program("victus-hub-overlay")
}

const MISSING_PROGRAM: &str = "Install gtk4-layer-shell and its development package, then run the Victus Hub installer again.";

pub(super) fn wire(session: &Rc<Session>) {
    let desktop = current_desktop();
    let offline = session.model.borrow().offline;
    let switch = &session.built.settings.overlay;
    match desktop {
        _ if offline => {}
        Desktop::Gnome => {
            let directory = gnome::directory();
            if gnome::is_installed(&directory) {
                // The user agreed to it before. An update brings a new version.
                switch.set_active(gnome::is_enabled());
                match gnome::install(&directory) {
                    // GNOME keeps the code it has loaded.
                    Ok(true) if switch.is_active() => show_note(session, "Updated. Log out and back in to use the new version."),
                    Ok(_) => {}
                    Err(error) => show_note(session, &error),
                }
            }
        }
        Desktop::Kde => switch.set_active(saved(session)),
        Desktop::OtherWayland => {
            switch.set_sensitive(false);
            show_note(session, if overlay_program().is_some() {
                "Bind victus-hub-overlay to a key in your desktop's settings."
            } else {
                MISSING_PROGRAM
            });
        }
        Desktop::Unsupported => {
            switch.set_sensitive(false);
            show_note(session, "Needs GNOME, or KDE on Wayland.");
        }
    }
    let weak = Rc::downgrade(session);
    switch.connect_active_notify(move |switch| {
        let Some(session) = weak.upgrade() else { return };
        if session.suppress.get() || session.model.borrow().offline { return; }
        show_note(&session, "");
        match (desktop, switch.is_active()) {
            (Desktop::Gnome, true) if !gnome::is_installed(&gnome::directory()) => ask_to_install(&session),
            (Desktop::Gnome, true) => enable_extension(&session),
            (Desktop::Gnome, false) => {
                if let Err(error) = gnome::set_enabled(false) { refuse(&session, &error); }
            }
            (Desktop::Kde, true) if overlay_program().is_none() => refuse(&session, MISSING_PROGRAM),
            (Desktop::Kde, enabled) => set_kde(&session, enabled),
            _ => {}
        }
    });
}

fn show_note(session: &Session, text: &str) {
    session.built.settings.overlay_status.set_text(text);
    session.built.settings.overlay_status.set_visible(!text.is_empty());
}

/// Put the switch back and say why.
fn refuse(session: &Session, reason: &str) {
    let switch = &session.built.settings.overlay;
    let suppressed = session.suppress.replace(true);
    switch.set_active(!switch.is_active());
    session.suppress.set(suppressed);
    show_note(session, reason);
}

pub(super) fn ask_to_install(session: &Session) {
    let dialog = widgets::message_dialog(&session.window, "GNOME extension",
        "On GNOME the overlay is a Shell extension. Install it?\n\nIt is copied to your own extensions folder and works after you log out and back in.",
        &[("Cancel", gtk4::ResponseType::Cancel), ("Install", gtk4::ResponseType::Accept)]);
    dialog.set_default_response(gtk4::ResponseType::Cancel);
    let answered = Rc::new(Cell::new(false));
    let answer: Rc<dyn Fn(bool)> = Rc::new({
        let weak = session.self_weak.borrow().clone();
        move |install| {
            if answered.replace(true) { return; }
            let Some(session) = weak.upgrade() else { return };
            if !install { return refuse(&session, ""); }
            match gnome::install(&gnome::directory()) {
                Ok(_) => enable_extension(&session),
                Err(error) => refuse(&session, &error),
            }
        }
    });
    let respond = Rc::clone(&answer);
    dialog.connect_response(move |window, response| {
        respond(response == gtk4::ResponseType::Accept);
        window.close();
    });
    // Closing the window, by any means, is a "no".
    dialog.window().connect_close_request(move |_| { answer(false); glib::Propagation::Proceed });
    dialog.present();
}

fn enable_extension(session: &Session) {
    if let Err(error) = gnome::set_enabled(true) { return refuse(session, &error); }
    let weak = session.self_weak.borrow().clone();
    glib::spawn_future_local(async move {
        // Give the shell a moment to start an extension it knows.
        glib::timeout_future(Duration::from_millis(500)).await;
        let note = gnome::pending().await;
        let Some(session) = weak.upgrade() else { return };
        if session.built.settings.overlay.is_active() { show_note(&session, note); }
    });
}

fn saved(session: &Session) -> bool {
    let path = session.model.borrow().host.conf_path.clone();
    std::fs::read_to_string(path).is_ok_and(|text| victus_core::overlay_enabled(&text))
}

fn save(session: &Session, enabled: bool) -> Result<(), String> {
    let model = session.model.borrow();
    crate::persist::remember_overlay(model.offline, &model.host.conf_path, enabled)
}

/// The tray reads the saved setting when it starts, and is told of changes.
fn set_kde(session: &Session, enabled: bool) {
    if let Err(error) = save(session, enabled) { return refuse(session, &error); }
    if !tray_is_running() { return ensure_tray(); }
    let weak = session.self_weak.borrow().clone();
    session.built.settings.overlay.set_sensitive(false);
    glib::spawn_future_local(async move {
        let result = tell_tray(enabled).await;
        let Some(session) = weak.upgrade() else { return };
        session.built.settings.overlay.set_sensitive(true);
        if let Err(mut error) = result {
            gio::DBusError::strip_remote_error(&mut error);
            let _ = save(&session, !enabled);
            refuse(&session, error.message());
        }
    });
}

async fn tell_tray(enabled: bool) -> Result<(), glib::Error> {
    gio::bus_get_future(gio::BusType::Session).await?.call_future(
        Some(TRAY_BUS_NAME), "/io/github/evident0/VictusHub/Tray", TRAY_BUS_NAME, "SetOverlay",
        Some(&(enabled,).to_variant()), None, gio::DBusCallFlags::NONE, 10_000,
    ).await.map(|_| ())
}
