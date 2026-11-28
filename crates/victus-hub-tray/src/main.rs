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

fn run(socket: PathBuf) -> Result<(), String> {
    let (reader, wake) = wake_pair()?;
    let wake_reader = Rc::new(RefCell::new(Some(reader)));
    let stop = Arc::new(AtomicBool::new(false));
    let current = Rc::new(RefCell::new(None::<Resident>));
    let failure = Rc::new(RefCell::new(None::<String>));
    let command_slot = Rc::new(RefCell::new(None::<mpsc::Sender<Command>>));
    let app = gio::Application::new(Some(TRAY_APP_ID), gio::ApplicationFlags::empty());

    let stop_for_shutdown = Arc::clone(&stop);
    let commands_for_shutdown = Rc::clone(&command_slot);
    app.connect_shutdown(move |_| {
        stop_for_shutdown.store(true, Ordering::Relaxed);
        if let Some(commands) = commands_for_shutdown.borrow_mut().take() {
            let _ = commands.send(Command::Shutdown);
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
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        *command_slot.borrow_mut() = Some(command_tx.clone());
        let fan = Arc::new(Mutex::new(FanConfig::default()));
        let events = EventSender::new(event_tx, Arc::clone(&wake));
        worker::spawn_state_worker(
            socket.clone(),
            Arc::clone(&stop_for_activate),
            Arc::clone(&fan),
            events.clone(),
        );
        worker::spawn_command_worker(socket.clone(), command_rx, fan, events);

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
                let command = match action {
                    tray::Action::Show => Command::Ui(UiCommand::Show),
                    tray::Action::Toggle => Command::Ui(UiCommand::Toggle),
                    tray::Action::Quit => Command::Ui(UiCommand::Quit),
                    tray::Action::Profile(index) => Command::Profile(index),
                    tray::Action::Fan(mode) => Command::Fan(mode),
                };
                if command_tx.send(command).is_err() {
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
