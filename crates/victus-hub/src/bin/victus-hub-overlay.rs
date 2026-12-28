//! Shows the overlay above everything else through wlr-layer-shell. Running it
//! again closes it, so any key can be bound to this command.
//!
//! Only this program links gtk4-layer-shell. It wraps libwayland and has to be
//! loaded before it, which Cargo's link order does: the library is needed by the
//! program itself, and libwayland only by GTK.

use std::process::ExitCode;

use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};

fn main() -> ExitCode {
    match victus_hub::ui::overlay::run(attach) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("victus-hub-overlay: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Cover the whole monitor, above fullscreen windows. The keyboard goes to the
/// overlay while it is open, which also frees a mouse pointer held by a game.
fn attach(window: &gtk4::ApplicationWindow) -> Result<(), String> {
    if !gtk4_layer_shell::is_supported() {
        return Err("this desktop does not offer wlr-layer-shell. On GNOME, turn on the overlay in Victus Hub's settings".into());
    }
    window.init_layer_shell();
    window.set_namespace(Some("victus-hub-overlay"));
    window.set_layer(Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    window.set_exclusive_zone(-1);
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        window.set_anchor(edge, true);
    }
    Ok(())
}
