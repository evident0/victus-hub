//! Shows the overlay above everything else through wlr-layer-shell. Running it
//! again closes it, so any key can be bound to this command.
//!
//! Only this program links gtk4-layer-shell. It wraps libwayland and has to be
//! loaded before it, which Cargo's link order does: the library is needed by the
//! program itself, and libwayland only by GTK.

use std::process::ExitCode;

use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use victus_hub::ui::overlay::{run, Place};

fn main() -> ExitCode {
    match run(attach) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("victus-hub-overlay: {error}");
            ExitCode::FAILURE
        }
    }
}

/// KDE takes the kind of a window from this name. It makes those of an unknown
/// kind grow when they open and shrink when they close, and fades the ones of
/// an on-screen display. A utility window is there at once.
fn namespace() -> &'static str {
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|names| names.split(':').any(|name| name == "KDE"));
    if kde { "utility" } else { "victus-hub-overlay" }
}

/// Put a window above all others, fullscreen ones included, or move it.
fn attach(window: &gtk4::ApplicationWindow, place: &Place) -> Result<(), String> {
    if !gtk4_layer_shell::is_supported() {
        return Err("this desktop does not offer wlr-layer-shell. On GNOME, turn on the overlay in Victus Hub's settings".into());
    }
    if !window.is_layer_window() {
        window.init_layer_shell();
        window.set_namespace(Some(namespace()));
        window.set_layer(Layer::Overlay);
    }
    let edges = match place {
        // The keyboard goes to the panel while it is open, which also frees a
        // mouse pointer held by a game.
        Place::Panel => {
            window.set_keyboard_mode(KeyboardMode::Exclusive);
            window.set_exclusive_zone(-1);
            [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom].map(|edge| (edge, true))
        }
        Place::At { x, y, monitor } => {
            window.set_keyboard_mode(KeyboardMode::None);
            // Counted from the monitor's edge, as in the panel's window.
            window.set_exclusive_zone(-1);
            window.set_monitor(monitor.as_ref());
            window.set_margin(Edge::Left, *x);
            window.set_margin(Edge::Top, *y);
            [(Edge::Left, true), (Edge::Right, false), (Edge::Top, true), (Edge::Bottom, false)]
        }
        // Without an edge on either side, it is in the middle.
        Place::Edge { across, down, monitor } => {
            window.set_keyboard_mode(KeyboardMode::None);
            // At the monitor's edge, above a taskbar.
            window.set_exclusive_zone(-1);
            window.set_monitor(monitor.as_ref());
            window.set_margin(Edge::Left, 0);
            window.set_margin(Edge::Top, 0);
            [(Edge::Left, *across < 0), (Edge::Right, *across > 0), (Edge::Top, *down < 0), (Edge::Bottom, *down > 0)]
        }
    };
    for (edge, anchored) in edges {
        window.set_anchor(edge, anchored);
    }
    Ok(())
}
