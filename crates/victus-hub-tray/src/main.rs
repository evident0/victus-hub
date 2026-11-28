//! Resident, per-user Victus Hub tray. The GTK UI is activated on demand.

mod tray;
mod worker;

use std::cell::RefCell;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use gio::glib::{self, ControlFlow};
use gio::prelude::*;
use tray::Tray;
use victus_core::FanConfig;
use worker::{Command, Event, EventSender, UiCommand};

const TRAY_APP_ID: &str = "io.github.evident0.VictusHub.Tray";

struct Resident {
    tray: Tray,
    _hold: gio::ApplicationHoldGuard,
}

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

fn wake_pair() -> Result<(UnixStream, Arc<UnixStream>), String> {
    let (reader, wake) = UnixStream::pair().map_err(|error| error.to_string())?;
    reader
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    wake.set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    Ok((reader, Arc::new(wake)))
}

#[allow(clippy::forget_non_drop)]
fn retain(source: glib::SourceId) {
    // Dropping a glib SourceId does not remove its callback.
    std::mem::forget(source);
}

/// Spawns the state, UI, and hardware workers and returns the channel ends
/// the tray event loop needs: UI lifecycle commands, hardware commands, and
/// worker events.
fn start_workers(
    socket: PathBuf,
    stop: Arc<AtomicBool>,
    wake: &Arc<UnixStream>,
) -> (
    mpsc::Sender<Command>,
    mpsc::Sender<Command>,
    mpsc::Receiver<Event>,
) {
    let (ui_tx, ui_rx) = mpsc::channel();
    let (hardware_tx, hardware_rx) = mpsc::channel();
    let (event_tx, event_rx) = mpsc::channel();
    let fan = Arc::new(Mutex::new(FanConfig::default()));
    let latest = Arc::new(Mutex::new(tray::State::default()));
    let events = EventSender::new(event_tx, Arc::clone(wake));
    worker::spawn_state_worker(
        socket.clone(),
        stop,
        Arc::clone(&fan),
        Arc::clone(&latest),
        events.clone(),
    );
    worker::spawn_ui_worker(ui_rx, events.clone());
    worker::spawn_hardware_worker(socket, hardware_rx, fan, latest, events);
    (ui_tx, hardware_tx, event_rx)
}

fn run(socket: PathBuf) -> Result<(), String> {
    let (reader, wake) = wake_pair()?;
    let wake_reader = Rc::new(RefCell::new(Some(reader)));
    let stop = Arc::new(AtomicBool::new(false));
    let current = Rc::new(RefCell::new(None::<Resident>));
    let failure = Rc::new(RefCell::new(None::<String>));
    let hardware_slot = Rc::new(RefCell::new(None::<mpsc::Sender<Command>>));
    let app = gio::Application::new(Some(TRAY_APP_ID), gio::ApplicationFlags::empty());

    let stop_for_shutdown = Arc::clone(&stop);
    let hardware_for_shutdown = Rc::clone(&hardware_slot);
    app.connect_shutdown(move |_| {
        stop_for_shutdown.store(true, Ordering::Relaxed);
        if let Some(hardware) = hardware_for_shutdown.borrow_mut().take() {
            let _ = hardware.send(Command::Shutdown);
        }
    });

    let current_for_activate = Rc::clone(&current);
    let failure_for_activate = Rc::clone(&failure);
    let stop_for_activate = Arc::clone(&stop);
    app.connect_activate(move |app| {
        if current_for_activate.borrow().is_some() {
            return;
        }
        let tray = match Tray::install(Arc::clone(&wake)) {
            Ok(tray) => tray,
            Err(error) => {
                *failure_for_activate.borrow_mut() = Some(error);
                app.quit();
                return;
            }
        };
        let (ui_tx, hardware_tx, event_rx) = start_workers(
            socket.clone(),
            Arc::clone(&stop_for_activate),
            &wake,
        );
        *hardware_slot.borrow_mut() = Some(hardware_tx.clone());

        let Some(mut reader) = wake_reader.borrow_mut().take() else {
            *failure_for_activate.borrow_mut() =
                Some("Tray event loop was already initialized".to_owned());
            app.quit();
            return;
        };
        let app_for_events = app.clone();
        let current_for_events = Rc::clone(&current_for_activate);
        let fd = reader.as_raw_fd();
        let source = glib::source::unix_fd_add_local(fd, glib::IOCondition::IN, move |_, _| {
            let mut bytes = [0_u8; 256];
            while reader.read(&mut bytes).is_ok_and(|count| count > 0) {}
            for action in Tray::poll() {
                // UI lifecycle stays on its own channel so Quit is never
                // queued behind a profile or fan transition.
                let sent = match action {
                    tray::Action::Show => ui_tx.send(Command::Ui(UiCommand::Show)),
                    tray::Action::Toggle => ui_tx.send(Command::Ui(UiCommand::Toggle)),
                    tray::Action::Quit => ui_tx.send(Command::Ui(UiCommand::Quit)),
                    tray::Action::Profile(index) => hardware_tx.send(Command::Profile(index)),
                    tray::Action::Fan(mode) => hardware_tx.send(Command::Fan(mode)),
                };
                if sent.is_err() {
                    app_for_events.quit();
                    return ControlFlow::Break;
                }
            }
            while let Ok(event) = event_rx.try_recv() {
                match event {
                    Event::State(state) => {
                        if let Some(resident) = current_for_events.borrow().as_ref() {
                            resident.tray.sync(&state);
                        }
                    }
                    Event::Quit => {
                        app_for_events.quit();
                        return ControlFlow::Break;
                    }
                }
            }
            ControlFlow::Continue
        });
        retain(source);
        let hold = app.hold();
        *current_for_activate.borrow_mut() = Some(Resident { tray, _hold: hold });
    });

    let code = app.run();
    stop.store(true, Ordering::Relaxed);
    if let Some(error) = failure.borrow_mut().take() {
        return Err(error);
    }
    if code == glib::ExitCode::SUCCESS {
        Ok(())
    } else {
        Err(format!(
            "GIO exited with status {}",
            glib::ExitCode::get(&code)
        ))
    }
}
