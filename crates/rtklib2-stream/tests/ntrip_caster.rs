//! Public GET caster checks. Stored pinned-C requests are inputs, not response
//! oracles. Opaque payload: public upstream UBX fixture. Literal response values
//! follow the caster answers of RTKLIB-EX (source, read); failure/slot cases use
//! synthetic peer events. Exact deadlines and native backpressure rules have
//! deterministic unit checks.

use rtklib2_stream::Error;
use rtklib2_stream::ntrip::{NtripCasterStream, NtripClient, NtripSettings};
use rtklib2_stream::path::{Direction, NtripPath, StreamPath, parse_stream};
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState, open_stream};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[allow(dead_code, reason = "GET peers drive caster directly")]
mod loopback;
use loopback::{TIMEOUT, caster_client};
const REQUEST: &[u8] = include_bytes!("../../../testdata/reference/str2str_ntrip_request_a.txt");
const ICY: &[u8] = b"ICY 200 OK\r\n";
const DATA: &[u8] = include_bytes!("../../../testdata/raw/ubx_20080526.ubx");

fn path() -> NtripPath {
    let (StreamPath::NtripCaster(path), _) = parse_stream(
        "ntripc://user:pw@127.0.0.1:1234/MOUNT:RTCM3",
        Direction::Output,
    )
    .unwrap() else {
        panic!("caster path")
    };
    path
}
fn caster() -> NtripCasterStream {
    let mut options = StreamOptions::default();
    options.timeout = Some(Duration::from_secs(1));
    NtripCasterStream::bind("127.0.0.1:0".parse().unwrap(), &path(), &options).unwrap()
}
fn wait(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < TIMEOUT, "caster progress guard");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn reply(caster: &mut NtripCasterStream, peer: &mut TcpStream, close: bool) -> Vec<u8> {
    peer.set_nonblocking(true).unwrap();
    let mut bytes = Vec::new();
    wait(|| {
        assert_eq!(caster.read(&mut [0; 256]).unwrap(), 0);
        let mut buffer = [0; 64];
        loop {
            match peer.read(&mut buffer) {
                Ok(0) => {
                    assert!(close, "unexpected reply close");
                    return true;
                }
                Ok(count) => bytes.extend_from_slice(&buffer[..count]),
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(_) => panic!("GET reply read failed"),
            }
        }
        !close && bytes.ends_with(ICY)
    });
    peer.set_nonblocking(false).unwrap();
    bytes
}
fn body(peer: &mut TcpStream, expected: &[u8]) {
    let mut actual = Vec::new();
    let start = Instant::now();
    while actual.len() < expected.len() {
        let left = TIMEOUT.saturating_sub(start.elapsed());
        assert!(!left.is_zero(), "body guard");
        peer.set_read_timeout(Some(left)).unwrap();
        let mut buffer = [0; 127];
        let count = peer
            .read(&mut buffer[..127.min(expected.len() - actual.len())])
            .unwrap();
        assert!(count > 0, "short GET body");
        actual.extend_from_slice(&buffer[..count]);
    }
    assert_eq!(actual, expected);
}

// Checks the public construction and the factory of this crate: expected values
// follow the documentation of the items, not RTKLIB-EX.
#[test]
fn ntripc_public_construction_and_factory() {
    fn send<T: Send>(_: &T) {}
    let stream = caster();
    send(&stream);
    assert_eq!(stream.local_addr().unwrap().ip().to_string(), "127.0.0.1");
    assert_ne!(stream.local_addr().unwrap().port(), 0);
    let boxed: Box<dyn ByteStream> = Box::new(stream);
    assert_eq!(boxed.state(), StreamState::Waiting);
    for _ in 0..10 {
        let held = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = held.local_addr().unwrap();
        let mut selected = path();
        selected.port = Some(address.port());
        let selected = StreamPath::NtripCaster(selected);
        assert!(matches!(
            open_stream(&selected, Direction::Input, &StreamOptions::default()),
            Err(Error::DirectionNotAllowed {
                scheme: "ntripc",
                direction: Direction::Input
            })
        ));
        assert!(matches!(
            open_stream(&selected, Direction::Output, &StreamOptions::default()),
            Err(Error::Open { .. })
        ));
        drop(held);
        match open_stream(&selected, Direction::Output, &StreamOptions::default()) {
            Ok(stream) => {
                assert_eq!(stream.state(), StreamState::Waiting);
                return;
            }
            Err(Error::Open { .. }) => continue,
            Err(_) => panic!("factory error"),
        }
    }
    panic!("factory bind collisions");
}

// Cases with CR, LF or NUL in the mountpoint or source table text are known
// difference KD-CAS5 of the module documentation of `rtklib2_stream::ntrip`; the host
// name case is KD-P8 of `rtklib2_stream::path`. Both are the rule of rtklib2. The
// other cases (an empty mountpoint, the largest timeout) follow the rule of this
// crate.
#[test]
fn ntripc_config_validation_precedes_socket_work() {
    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = occupied.local_addr().unwrap();
    for (field, value) in [
        ("mountpoint", ""),
        ("mountpoint", "x\r"),
        ("mountpoint", "x\n"),
        ("mountpoint", "x\0"),
        ("source table", "x\r"),
        ("source table", "x\n"),
        ("source table", "x\0"),
    ] {
        let mut path = path();
        if field == "mountpoint" {
            path.mountpoint = value.into();
        } else {
            path.extra = value.into();
        }
        let result = NtripCasterStream::bind(address, &path, &StreamOptions::default());
        assert!(
            matches!(result, Err(Error::InvalidPathPart { part, text }) if part == field && text.is_empty())
        );
    }
    let mut options = StreamOptions::default();
    options.timeout = Some(Duration::MAX);
    assert!(
        matches!(NtripCasterStream::bind(address, &path(), &options), Err(Error::Io(error)) if error.kind() == ErrorKind::InvalidInput)
    );
    let mut invalid = path();
    invalid.host = "localhost".into();
    assert!(matches!(
        open_stream(
            &StreamPath::NtripCaster(invalid),
            Direction::Output,
            &StreamOptions::default()
        ),
        Err(Error::InvalidPathPart { part: "host", .. })
    ));
}

#[test]
fn ntripc_c_get_and_fanout() {
    let mut caster = caster();
    let address = caster.local_addr().unwrap();
    let mut first = caster_client(address, REQUEST);
    assert_eq!(reply(&mut caster, &mut first, false), ICY);
    let (a, b) = (&DATA[..4096], &DATA[4096..8192]);
    assert_ne!(a, b);
    assert_eq!(caster.write(a).unwrap(), a.len());
    body(&mut first, a);
    let mut second = caster_client(address, REQUEST);
    assert_eq!(reply(&mut caster, &mut second, false), ICY);
    assert_eq!(caster.write(b).unwrap(), b.len());
    body(&mut first, b);
    body(&mut second, b);
    let mut buffer = [0; 32];
    assert_eq!(caster.read(&mut buffer).unwrap(), 0);
    let state = caster.state();
    let message = caster.message();
    assert_eq!(caster.read(&mut []).unwrap(), 0);
    assert_eq!(caster.message(), message);
    assert!(matches!(
        state,
        StreamState::Connected | StreamState::Active
    ));
    assert!(matches!(
        caster.state(),
        StreamState::Connected | StreamState::Active
    ));
    second.write_all(b"SYNTHETIC\r\n").unwrap();
    let mut received = Vec::new();
    wait(|| {
        let count = caster.read(&mut buffer).unwrap();
        received.extend_from_slice(&buffer[..count]);
        received.len() == 11
    });
    assert_eq!(received, b"SYNTHETIC\r\n");
    drop(first);
    drop(second);
    wait(|| {
        caster.read(&mut buffer).unwrap();
        caster.state() == StreamState::Waiting
    });
    assert_eq!(caster.message().as_deref(), Some("waiting..."));
    let mut replacement = caster_client(address, REQUEST);
    assert_eq!(reply(&mut caster, &mut replacement, false), ICY);
    assert_eq!(caster.write(a).unwrap(), a.len());
    body(&mut replacement, a);
}

#[test]
fn ntripc_refusal_and_source_table() {
    let mut caster = caster();
    let address = caster.local_addr().unwrap();
    let negative = rtklib2_formats::ntrip::base64_encode(b"user:wrong");
    for request in [
        format!("GET /MOUNT HTTP/1.0\r\nUser-Agent: x\r\nAuthorization: Basic {negative}\r\n\r\n"),
        "GET /MOUNT HTTP/1.0\r\nUser-Agent: x\r\n\r\n".into(),
    ] {
        let mut peer = caster_client(address, request.as_bytes());
        assert_eq!(
            reply(&mut caster, &mut peer, true),
            b"HTTP/1.0 401 Unauthorized\r\n"
        );
        assert_eq!(caster.write(&DATA[..4096]).unwrap(), 0);
    }
    for request in [
        include_bytes!("../../../testdata/reference/str2str_ntrip_request_c.txt").as_slice(),
        b"GET /OTHER HTTP/1.0\r\nUser-Agent: x\r\n\r\n",
    ] {
        let mut peer = caster_client(address, request);
        let received = reply(&mut caster, &mut peer, true);
        let text = std::str::from_utf8(&received).unwrap();
        let (header, table) = text.split_once("\r\n\r\n").unwrap();
        assert!(header.starts_with("SOURCETABLE 200 OK\r\nServer: RTKLIB EX 2.5.1\r\nDate: "));
        assert!(header.contains(
            " UTC\r\nConnection: close\r\nContent-Type: text/plain\r\nContent-Length: 33"
        ));
        assert_eq!(table, "STR;MOUNT;RTCM3\r\nENDSOURCETABLE\r\n");
    }
}

// The 33rd client waits outside the 32 slots; in a freed slot its request with no end
// gets no answer and is closed. No assert here times the wait before that close.
#[test]
fn ntripc_request_timeout_and_full_slots() {
    let mut caster = caster();
    let address = caster.local_addr().unwrap();
    let mut clients = Vec::new();
    for _ in 0..32 {
        let mut peer = caster_client(address, REQUEST);
        assert_eq!(reply(&mut caster, &mut peer, false), ICY);
        clients.push(peer);
    }
    let mut late = caster_client(address, b"GET /MOUNT HTTP/1.0\r\n");
    assert_eq!(caster.write(b"A").unwrap(), 1);
    late.set_nonblocking(true).unwrap();
    assert!(matches!(late.read(&mut [0; 32]), Err(error) if error.kind() == ErrorKind::WouldBlock));
    late.set_nonblocking(false).unwrap();
    drop(clients.remove(7));
    wait(|| {
        caster.read(&mut [0; 32]).unwrap();
        caster.message().as_deref() == Some("31 clients")
    });
    // Fresh slot is pending; no earlier authorization or payload crosses replacement.
    caster.read(&mut [0; 32]).unwrap();
    assert_eq!(caster.message().as_deref(), Some("31 clients"));
    let received = reply(&mut caster, &mut late, true);
    assert!(received.is_empty());
    let mut replacement = caster_client(address, REQUEST);
    assert_eq!(reply(&mut caster, &mut replacement, false), ICY);
    assert_eq!(caster.message().as_deref(), Some("32 clients"));
}

// The write right after the state `Connected` reaches the client: known difference
// KD-CAS4 of `rtklib2_stream::ntrip`, the state counts an authorized client at once;
// RTKLIB-EX copies the state of the TCP server of an earlier call, so it can show
// `Connected` before the request is judged. Rule of rtklib2.
#[test]
fn ntripc_existing_get_client() {
    let mut caster = caster();
    let address: SocketAddr = caster.local_addr().unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let serving = scope.spawn(|| {
            let start = Instant::now();
            let mut sent = false;
            while !stop.load(Ordering::Acquire) && start.elapsed() < TIMEOUT {
                caster.read(&mut [0; 32]).unwrap();
                if !sent && caster.state() == StreamState::Connected {
                    assert_eq!(caster.write(&DATA[..4096]).unwrap(), 4096);
                    sent = true;
                }
            }
            sent
        });
        let (StreamPath::NtripClient(path), _) = parse_stream(
            &format!("ntrip://user:pw@{address}/MOUNT"),
            Direction::Input,
        )
        .unwrap() else {
            panic!("client path")
        };
        let mut settings = NtripSettings::new(path.host, path.mountpoint);
        settings.port = path.port.expect("explicit caster port");
        settings.user = path.user;
        settings.password = path.password;
        let mut client = NtripClient::connect(&settings, TIMEOUT).unwrap();
        let mut bytes = Vec::new();
        wait(|| {
            let mut buffer = [0; 127];
            let count = client.read(&mut buffer).unwrap();
            bytes.extend_from_slice(&buffer[..count]);
            bytes.len() == 4096
        });
        assert_eq!(bytes, &DATA[..4096]);
        stop.store(true, Ordering::Release);
        assert!(serving.join().unwrap());
    });
}
