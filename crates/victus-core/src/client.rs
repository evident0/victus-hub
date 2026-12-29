use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

use crate::{parse_status_response, HubError, HubResult};

pub const DEFAULT_SOCKET: &str = "/run/victus-hubd/victus-hub.sock";

/// Send one request line and read one response line.
///
/// Callers pass the socket path. Library tests use a temporary socket and
/// never the installed daemon socket.
pub fn transact(socket: &Path, request: &str, timeout: Duration) -> HubResult<String> {
    let mut stream = UnixStream::connect(socket).map_err(|error| HubError::new(format!("daemon socket: {error}")))?;
    stream.set_read_timeout(Some(timeout)).ok();
    stream.set_write_timeout(Some(timeout)).ok();
    let mut line = request.to_owned();
    if !line.ends_with('\n') {
        line.push('\n');
    }
    stream.write_all(line.as_bytes()).map_err(|error| HubError::new(format!("daemon write: {error}")))?;
    let mut buffer = Vec::new();
    BufReader::new(stream).take(1_048_577).read_until(b'\n', &mut buffer)
        .map_err(|error| HubError::new(format!("daemon read: {error}")))?;
    if buffer.len() > 1_048_576 { return Err(HubError::new("daemon response is too large")); }
    if buffer.is_empty() {
        return Err(HubError::new("empty response"));
    }
    String::from_utf8(buffer).map_err(|_| HubError::new("daemon response is not utf-8"))
}

/// Ask the daemon for its whole state.
pub fn fetch_state(socket: &Path) -> HubResult<Value> {
    let line = transact(socket, "get-state", Duration::from_secs(2))?;
    serde_json::from_str(&parse_status_response(&line)?).map_err(|_| HubError::new("Daemon state was not valid"))
}

/// Hand over every state the daemon sends until the connection ends or `stop` is
/// set. Returns whether the daemon had accepted the request.
pub fn watch_state(socket: &Path, stop: &AtomicBool, mut on_state: impl FnMut(Value)) -> bool {
    let Ok(mut stream) = UnixStream::connect(socket) else { return false };
    // Reading gives up every second to look at `stop`.
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(1))).ok();
    if stream.write_all(b"shortcut-events\n").is_err() { return false; }
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut accepted = false;
    while !stop.load(Ordering::Relaxed) {
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                if line.len() > 65_536 || line.starts_with("ERR\t") { break; }
                accepted |= line.trim() == "OK\tshortcut-events";
                if let Some(value) = line.strip_prefix("STATE\t").and_then(|body| serde_json::from_str(body.trim()).ok()) {
                    on_state(value);
                }
                line.clear();
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
    }
    accepted
}

#[cfg(test)]
#[path = "../../../tests/rust/victus-core/client.rs"]
mod tests;
