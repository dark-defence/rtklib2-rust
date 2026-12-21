//! Public SOURCE upload checks. Request oracle: stored C captures in
//! `testdata/reference/commands.txt`, section "NTRIP source requests". Only agent text
//! differs (KD-NC2 of `rtklib2_stream::ntrip`). Other cases use synthetic peer events;
//! opaque payload comes from the public upstream UBX fixture. No outside network.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use rtklib2_stream::Error;
use rtklib2_stream::command::{Command, parse_command_file};
use rtklib2_stream::ntrip::NtripServerStream;
use rtklib2_stream::path::{Direction, StreamPath, parse_stream};
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState, open_stream};

#[allow(dead_code, reason = "source peer serves between stream calls")]
mod loopback;
use loopback::{TIMEOUT, source_peer, with_port_agent};

fn options(proxy: Option<String>) -> StreamOptions {
    let mut options = StreamOptions::default();
    options.timeout = Some(Duration::from_secs(1));
    options.reconnect = Duration::from_millis(50);
    options.proxy = proxy;
    options
}

fn source(text: &str, proxy: Option<String>) -> Box<dyn ByteStream> {
    let (path, _) = parse_stream(text, Direction::Output).unwrap();
    open_stream(&path, Direction::Output, &options(proxy)).unwrap()
}

fn wait(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < TIMEOUT, "source progress guard");
        std::thread::sleep(Duration::from_millis(2));
    }
}

// Checks the public construction and the factory of this crate: expected values follow
// the documentation of the items, not RTKLIB-EX. Known difference KD-NC8 of
// `rtklib2_stream::ntrip`: the state `Waiting` right after the open differs; RTKLIB-EX
// has the state 0 until the first call makes a socket.
#[test]
fn ntrips_external_construction_and_factory() {
    fn send<T: Send>(_: &T) {}
    let (path, _) = parse_stream(
        "ntrips://user:pw@127.0.0.1:1234/MOUNT:RTCM3",
        Direction::Output,
    )
    .unwrap();
    let StreamPath::NtripServer(caster) = &path else {
        panic!("source path")
    };
    let mut options = StreamOptions::default();
    options.timeout = Some(Duration::from_secs(1));
    let stream = NtripServerStream::new(caster, &options).unwrap();
    send(&stream);
    let stream: Box<dyn ByteStream> = Box::new(stream);
    assert_eq!(stream.state(), StreamState::Waiting);
    assert!(stream.message().is_none());
    assert!(open_stream(&path, Direction::Output, &options).is_ok());
    assert!(matches!(
        open_stream(&path, Direction::Input, &options),
        Err(Error::DirectionNotAllowed {
            scheme: "ntrips",
            direction: Direction::Input
        })
    ));
}

#[test]
fn ntrips_request_equals_c() {
    for (text, proxy, stored) in [
        (
            "ntrips://user:pw@127.0.0.1:{port}/MOUNT:RTCM3",
            false,
            include_bytes!("../../../testdata/reference/str2str_ntrips_request_a.txt").as_slice(),
        ),
        (
            "ntrips://caster.invalid/MOUNT",
            true,
            include_bytes!("../../../testdata/reference/str2str_ntrips_request_b.txt").as_slice(),
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut source = source(
            &text.replace("{port}", &port.to_string()),
            proxy.then(|| format!("127.0.0.1:{port}")),
        );
        // Missing request remains an empty capture; first verdict compares C bytes.
        let actual = source_peer(source.as_mut(), &listener)
            .map(|(_, bytes)| bytes)
            .unwrap_or_default();
        assert_eq!(actual, with_port_agent(stored), "stored C SOURCE request");
    }
}

// Bytes written before `OK` are lost; the tail of the answer after `OK` and later
// return bytes reach `read` in order, also after writes. The values are those of
// RTKLIB-EX (source, read).
#[test]
fn ntrips_answer_tail_payload_and_write_side_probe_preserves_return_data() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut source = source(&format!("ntrips://:pw@127.0.0.1:{port}/MOUNT"), None);
    let (mut peer, request) = source_peer(source.as_mut(), &listener).unwrap();
    assert!(request.ends_with(b"\r\n\r\n"));
    assert_eq!(source.write(b"LOST").unwrap(), 0);
    peer.write_all(b"unknown O").unwrap();
    assert_eq!(source.write(b"ALSO LOST").unwrap(), 0);
    peer.write_all(b"K\r\nTAIL").unwrap();
    wait(|| {
        source.write(&[]).unwrap();
        source.state() == StreamState::Connected
    });
    peer.write_all(b"LATER").unwrap();
    let payload = &include_bytes!("../../../testdata/raw/ubx_20080526.ubx")[..4096];
    assert_eq!(source.write(payload).unwrap(), payload.len());
    peer.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut received = vec![0; payload.len()];
    peer.read_exact(&mut received).unwrap();
    assert_eq!(received, payload);
    let mut back = Vec::new();
    wait(|| {
        let mut chunk = [0; 2];
        let count = source.read(&mut chunk).unwrap();
        back.extend_from_slice(&chunk[..count]);
        back.len() == 9
    });
    assert_eq!(back, b"TAILLATER");
    assert_eq!(source.read(&mut []).unwrap(), 0);
    assert_eq!(source.read(&mut [0; 2]).unwrap(), 0);
    assert!(matches!(
        source.state(),
        StreamState::Connected | StreamState::Active
    ));
}

// Checks known differences KD-NS1 (a refusal) and KD-NS4 (a write of 0 bytes sees the
// close of the caster) of `rtklib2_stream::ntrip`: rule of rtklib2.
#[test]
fn ntrips_refusal_and_native_close_reconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut source = source(&format!("ntrips://:pw@127.0.0.1:{port}/MOUNT"), None);
    for refusal in [
        b"ERROR - Bad Password\r\n".as_slice(),
        b"ERROR - Bad Mountpoint\r\n",
        b"ERROR pw\x1b\n\r\n",
    ] {
        let (mut peer, request) = source_peer(source.as_mut(), &listener).unwrap();
        assert!(request.starts_with(b"SOURCE pw MOUNT\r\n"));
        peer.write_all(refusal).unwrap();
        wait(|| {
            source.read(&mut [0; 2]).unwrap();
            source.state() == StreamState::Error
        });
        let message = source.message().unwrap();
        assert!(!message.contains("pw"), "credential leak");
        assert!(!message.chars().any(char::is_control), "control leak");
    }
    let (mut peer, request) = source_peer(source.as_mut(), &listener).unwrap();
    peer.write_all(b"OK\r\n").unwrap();
    wait(|| {
        source.write(&[]).unwrap();
        source.state() == StreamState::Connected
    });
    drop(peer);
    wait(|| {
        source.write(&[]).unwrap();
        source.state() == StreamState::Waiting
    });
    assert!(source.message().is_some());
    let (peer, again) = source_peer(source.as_mut(), &listener).unwrap();
    assert_eq!(again, request);
    // Native EOF before OK also returns to Waiting and permits another request.
    peer.shutdown(std::net::Shutdown::Both).unwrap();
    wait(|| {
        source.read(&mut [0; 1]).unwrap();
        source.message().as_deref() == Some("disconnected")
    });
    let (_, again) = source_peer(source.as_mut(), &listener).unwrap();
    assert_eq!(again, request);
}

#[test]
fn ntrips_peer_fixture_sections() {
    let text = include_str!("../../../testdata/stream/ntrips_peer.cmd");
    assert_eq!(text, "# Loopback SOURCE peer\n@\n@\nOK #100\n");
    let commands = parse_command_file(text).unwrap();
    assert!(commands.start.is_empty() && commands.stop.is_empty());
    assert_eq!(
        commands.periodic,
        [(Command::Text("OK".into()), Duration::from_millis(100))]
    );
}
