use super::*;
use crate::offline_scratch;
use std::os::unix::net::UnixListener;
use std::thread;

#[test]
fn client_talks_only_to_the_temporary_socket() {
    let dir = offline_scratch("client");
    let path = dir.join("hub.sock");
    assert!(path.starts_with(std::env::temp_dir()));
    assert_ne!(path, std::path::Path::new(DEFAULT_SOCKET));
    let listener = UnixListener::bind(&path).unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = Vec::new();
        let mut byte = [0_u8; 1];
        loop {
            if stream.read(&mut byte).unwrap() == 0 || byte[0] == b'\n' {
                break;
            }
            buffer.push(byte[0]);
        }
        assert_eq!(String::from_utf8(buffer).unwrap(), "get-state");
        stream.write_all(b"OK\t{}\n").unwrap();
    });
    let reply = transact(&path, "get-state", Duration::from_secs(2)).unwrap();
    assert_eq!(reply, "OK\t{}\n");
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn watching_hands_over_states_until_the_daemon_ends_it() {
    let dir = offline_scratch("watch");
    let path = dir.join("hub.sock");
    let stop = AtomicBool::new(false);
    assert!(!watch_state(&path, &stop, |_| panic!("no daemon")));
    let serve = |answer: &'static [u8]| {
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut request = String::new();
            let mut reader = BufReader::new(stream);
            reader.read_line(&mut request).unwrap();
            assert_eq!(request, "shortcut-events\n");
            reader.into_inner().write_all(answer).unwrap();
        })
    };
    let mut seen = Vec::new();
    let server = serve(b"OK\tshortcut-events\nSTATE\t{\"revision\":1}\nSHOW\nSTATE\tbroken\nSTATE\t{\"revision\":2}\n");
    assert!(watch_state(&path, &stop, |value| seen.push(value["revision"].as_i64().unwrap())));
    assert_eq!(seen, [1, 2]);
    server.join().unwrap();
    let server = serve(b"ERR\taccess denied\n");
    assert!(!watch_state(&path, &stop, |_| panic!("denied")));
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
