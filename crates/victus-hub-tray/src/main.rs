//! Resident, per-user Victus Hub tray. The GTK UI is activated on demand.

mod overlay;
mod tray;
mod worker;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use tray::{Action, Event, Tray};
use victus_core::FanConfig;
use worker::{EventSender, HardwareCommand, UiCommand};
use zbus::blocking::Connection;
use zbus::fdo::{RequestNameFlags, RequestNameReply};

const TRAY_APP_ID: &str = "io.github.evident0.VictusHub.Tray";

fn main() {
    let socket = std::env::var("VICTUS_HUB_SOCKET").map_or_else(
        |_| PathBuf::from(victus_core::DEFAULT_SOCKET),
        PathBuf::from,
    );
    if let Err(error) = run(socket) {
        eprintln!("victus-hub-tray: {error}");
        std::process::exit(1);
    }
}

fn own_session_name(bus: &Connection) -> Result<bool, String> {
    match bus.request_name_with_flags(TRAY_APP_ID, RequestNameFlags::DoNotQueue.into()) {
        Ok(reply) => Ok(matches!(
            reply,
            RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner
        )),
        Err(zbus::Error::NameTaken) => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

/// Quit with the login session. GNOME starts a new bus at logout without
/// ending what runs, and a tray on the old one has no icon and no key left.
fn quit_with_session(bus: &Connection, events: EventSender) -> Result<(), String> {
    let messages = overlay::signals(bus, "org.freedesktop.DBus", "NameOwnerChanged", TRAY_APP_ID)?;
    std::thread::Builder::new()
        .name("victus-tray-session".into())
        .spawn(move || {
            // Ends when the connection does.
            messages.for_each(drop);
            events.send(Event::Quit);
        })
        .map(drop)
        .map_err(|error| error.to_string())
}

fn start_workers(
    socket: PathBuf,
    bus: &Connection,
    stop: Arc<AtomicBool>,
    events: EventSender,
) -> (mpsc::Sender<UiCommand>, mpsc::Sender<HardwareCommand>) {
    let (ui_tx, ui_rx) = mpsc::channel();
    let (hardware_tx, hardware_rx) = mpsc::channel();
    let fan = Arc::new(Mutex::new(FanConfig::default()));
    let latest = Arc::new(Mutex::new(tray::State::default()));
    worker::spawn_state_worker(
        socket.clone(),
        stop,
        Arc::clone(&fan),
        Arc::clone(&latest),
        events.clone(),
    );
    worker::spawn_ui_worker(ui_rx, bus.clone(), events.clone());
    worker::spawn_hardware_worker(socket, hardware_rx, fan, latest, events);
    (ui_tx, hardware_tx)
}

fn send<T>(sender: &mpsc::Sender<T>, command: T) -> Result<(), String> {
    sender
        .send(command)
        .map_err(|_| "Tray worker stopped unexpectedly".to_owned())
}

fn dispatch(
    action: Action,
    ui: &mpsc::Sender<UiCommand>,
    hardware: &mpsc::Sender<HardwareCommand>,
) -> Result<(), String> {
    match action {
        // UI lifecycle stays on its own channel so Quit is never queued
        // behind a profile or fan transition.
        Action::Show => send(ui, UiCommand::Show),
        Action::Quit => send(ui, UiCommand::Quit),
        Action::Profile(index) => send(hardware, HardwareCommand::Profile(index)),
        Action::Fan(mode) => send(hardware, HardwareCommand::Fan(mode)),
    }
}

fn run(socket: PathBuf) -> Result<(), String> {
    let bus = Connection::session().map_err(|error| error.to_string())?;
    if !own_session_name(&bus)? {
        // A duplicate launch leaves the existing tray alone and exits.
        return Ok(());
    }

    let (event_tx, event_rx) = mpsc::channel();
    let tray = Tray::install(event_tx.clone())?;
    // The rest of the tray works without the overlay.
    if let Err(error) = overlay::start(&bus) {
        eprintln!("victus-hub-tray: overlay: {error}");
    }
    let events = EventSender::new(event_tx);
    quit_with_session(&bus, events.clone())?;
    let stop = Arc::new(AtomicBool::new(false));
    let (ui_tx, hardware_tx) = start_workers(socket, &bus, Arc::clone(&stop), events);
    while let Ok(event) = event_rx.recv() {
        match event {
            Event::Action(action) => dispatch(action, &ui_tx, &hardware_tx)?,
            Event::State(state) => tray.sync(&state),
            Event::Quit => break,
        }
    }

    stop.store(true, Ordering::Relaxed);
    let _ = hardware_tx.send(HardwareCommand::Shutdown);
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-hub-tray/main.rs"]
mod tests;
