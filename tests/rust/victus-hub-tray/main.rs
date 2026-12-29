use super::*;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::time::Duration;

#[test]
fn the_tray_quits_when_the_session_bus_goes_away() {
    let started = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut daemon) = started else {
        eprintln!("skipped: dbus-daemon is not installed");
        return;
    };
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().expect("output")).read_line(&mut address).expect("address");
    let bus = zbus::blocking::connection::Builder::address(address.trim()).and_then(|builder| builder.build()).expect("bus");
    let (sender, events) = mpsc::channel();
    quit_with_session(&bus, EventSender::new(sender)).expect("watch");

    // Taking the tray's name is a message, but not the end of the session.
    assert!(own_session_name(&bus).expect("name"));
    assert!(events.recv_timeout(Duration::from_millis(300)).is_err());

    daemon.kill().expect("stop the bus");
    daemon.wait().expect("bus");
    assert!(matches!(events.recv_timeout(Duration::from_secs(5)), Ok(Event::Quit)));
}
