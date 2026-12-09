//! Loopback tests of the TCP server and client streams (RR-85). The test peers are
//! sockets of the test on `127.0.0.1` port 0. No test talks to another host.
//!
//! Expected values come from the rules of the task record (the C behaviours that they
//! name are `src/stream.c` lines 1289-1390 for the server and 1431-1560 for the client).
//! Timing: every lower bound is measured from an instant taken before the call that
//! starts the wait, so a slow runner cannot break it. Waits end at the first moment
//! that the thing happens and fail only after `TIMEOUT`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::time::{Duration, Instant};

use rtklib2_stream::path::{Direction, parse_stream};
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState, open_stream};
use rtklib2_stream::tcp::TcpClientStream;

mod loopback;

use loopback::{TIMEOUT, accept_before};

/// Reconnect interval of the client tests (start value, untested).
const RECONNECT: Duration = Duration::from_millis(200);

fn options(timeout: Option<Duration>) -> StreamOptions {
    let mut options = StreamOptions::default();
    options.reconnect = RECONNECT;
    options.timeout = timeout;
    options
}

fn listener() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let address = listener.local_addr().expect("address");
    (listener, address)
}

fn client_to(address: SocketAddr, timeout: Option<Duration>) -> TcpClientStream {
    TcpClientStream::new("127.0.0.1", address.port(), &options(timeout)).expect("client")
}

/// Reads until `done` says so after a call, and gives the bytes read. Fails after
/// `TIMEOUT`.
fn read_while(
    stream: &mut dyn ByteStream,
    mut done: impl FnMut(&dyn ByteStream, &[u8]) -> bool,
) -> Vec<u8> {
    let start = Instant::now();
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 64];
    loop {
        let count = stream.read(&mut buffer).expect("read");
        bytes.extend_from_slice(&buffer[..count]);
        if done(&*stream, &bytes) {
            return bytes;
        }
        assert!(start.elapsed() < TIMEOUT, "wait ended with {bytes:?}");
    }
}

/// Rule 4: connect, bytes in order both ways, the end of the peer, a new connection.
#[test]
fn client_reads_writes_and_connects_again_after_the_peer_closed() {
    let (listener, address) = listener();
    let mut client = client_to(address, None);
    assert_eq!(client.state(), StreamState::Waiting);
    assert_eq!(client.message(), None);
    read_while(&mut client, |c, _| c.state() != StreamState::Waiting);
    let mut peer = accept_before(&listener);
    assert_eq!(client.message().as_deref(), Some("127.0.0.1"));
    peer.write_all(b"hello").expect("peer write");
    peer.write_all(b"world").expect("peer write");
    let bytes = read_while(&mut client, |_, bytes| bytes.len() >= 10);
    assert_eq!(bytes, b"helloworld");
    assert_eq!(client.write(b"ping").expect("write"), 4);
    peer.set_read_timeout(Some(TIMEOUT)).expect("timeout");
    let mut got = [0u8; 4];
    peer.read_exact(&mut got).expect("peer read");
    assert_eq!(&got, b"ping");
    // The peer has read all bytes, so its close is an end of stream, not a reset.
    drop(peer);
    // The call that sees the end: `Ok(0)`, state `Waiting`, message `disconnected`.
    let mut buffer = [0u8; 8];
    let mut before;
    let start = Instant::now();
    loop {
        before = Instant::now();
        let count = client.read(&mut buffer).expect("read");
        if client.message().as_deref() == Some("disconnected") {
            assert_eq!(count, 0);
            assert_eq!(client.state(), StreamState::Waiting);
            break;
        }
        assert!(start.elapsed() < TIMEOUT, "no end of stream seen");
    }
    // The next connect waits the reconnect interval from the disconnect, which came
    // after `before`.
    read_while(&mut client, |c, _| c.state() != StreamState::Waiting);
    assert!(before.elapsed() >= RECONNECT, "{:?}", before.elapsed());
    // Two accepts on the one listener: the second is the new connection.
    let _second = accept_before(&listener);
}

/// Rule 5: a connection with no data for the timeout is closed (message `timeout`) and
/// made again after the reconnect interval (C `waittcpcli` lines 1505-1510).
#[test]
fn client_connects_again_after_inactivity() {
    const INACTIVE: Duration = Duration::from_millis(300);
    let (listener, address) = listener();
    let mut client = client_to(address, Some(INACTIVE));
    // The connect is inside the first read, so the connection is not older than this.
    let before = Instant::now();
    read_while(&mut client, |c, _| c.state() != StreamState::Waiting);
    let _first = accept_before(&listener);
    read_while(&mut client, |c, _| {
        c.message().as_deref() == Some("timeout")
    });
    assert!(before.elapsed() >= INACTIVE, "{:?}", before.elapsed());
    assert_eq!(client.state(), StreamState::Waiting);
    read_while(&mut client, |c, _| c.state() != StreamState::Waiting);
    // Two accepts on the one listener: the second is the new connection.
    let _second = accept_before(&listener);
}

/// Rule 6: a write counts as activity (C `writetcpcli` line 1556). A client with a
/// timeout of 300 ms that writes every 100 ms and gets nothing stays on one connection
/// for 1 s. A run in which a sleep took too long (a gap of half the timeout) proves
/// nothing, so it is made again; a slow runner cannot fail the test by that.
#[test]
fn client_writes_count_as_activity() {
    const INACTIVE: Duration = Duration::from_millis(300);
    const PERIOD: Duration = Duration::from_millis(100);
    const SPAN: Duration = Duration::from_secs(1);
    const RUNS: usize = 5;
    for _ in 0..RUNS {
        let (listener, address) = listener();
        let mut client = client_to(address, Some(INACTIVE));
        read_while(&mut client, |c, _| c.state() != StreamState::Waiting);
        let _peer = accept_before(&listener);
        let end = Instant::now() + SPAN;
        let mut last = Instant::now();
        let mut longest_gap = Duration::ZERO;
        while Instant::now() < end {
            std::thread::sleep(PERIOD);
            longest_gap = longest_gap.max(last.elapsed());
            client.write(b"x").expect("write");
            last = Instant::now();
        }
        if longest_gap >= INACTIVE / 2 {
            continue;
        }
        assert_ne!(client.state(), StreamState::Waiting);
        match listener.accept() {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            other => panic!("second connection: {other:?}"),
        }
        return;
    }
    panic!("every run had a gap that is too long for the timeout");
}

/// Rule 7 and the client half of rule 12: no listener gives `Ok(0)`, state `Waiting`
/// and a message that starts with `connect error (`. A call takes at least the poll
/// time (a sleep is never shorter; the measure starts before the call). No time of
/// the connect is asserted (on Windows a refused connect may take long).
#[test]
fn client_without_listener_waits_and_says_why() {
    const POLL: Duration = Duration::from_millis(10);
    let (listener, address) = listener();
    drop(listener);
    let mut client = client_to(address, Some(Duration::from_secs(2)));
    let mut buffer = [0u8; 8];
    let start = Instant::now();
    assert_eq!(client.read(&mut buffer).expect("read"), 0);
    assert!(start.elapsed() >= POLL);
    assert_eq!(client.state(), StreamState::Waiting);
    let message = client.message().expect("message");
    assert!(message.starts_with("connect error ("), "{message}");
}

/// Rule 8: a connection that is open with no data and no timeout gives `Ok(0)` and
/// stays connected (a timeout of a read is not an end of stream, rule E13).
#[test]
fn client_with_no_timeout_stays_connected_without_data() {
    let (listener, address) = listener();
    let mut client = client_to(address, None);
    read_while(&mut client, |c, _| c.state() != StreamState::Waiting);
    let _peer = accept_before(&listener);
    let mut buffer = [0u8; 8];
    for _ in 0..3 {
        assert_eq!(client.read(&mut buffer).expect("read"), 0);
        assert!(matches!(
            client.state(),
            StreamState::Connected | StreamState::Active
        ));
    }
    assert_eq!(client.message().as_deref(), Some("127.0.0.1"));
}

/// Rule 16: `open_stream` makes a `tcpcli` stream that reads the bytes of the test
/// listener in order.
#[test]
fn open_stream_tcpcli_reads_the_bytes_of_the_peer() {
    let (listener, address) = listener();
    let text = format!("tcpcli://127.0.0.1:{}", address.port());
    let (path, _) = parse_stream(&text, Direction::Input).expect("path");
    let mut stream = open_stream(&path, Direction::Input, &options(None)).expect("open");
    assert_eq!(stream.state(), StreamState::Waiting);
    read_while(&mut *stream, |s, _| s.state() != StreamState::Waiting);
    let mut peer = accept_before(&listener);
    peer.write_all(b"one").expect("peer write");
    peer.write_all(b"two").expect("peer write");
    let bytes = read_while(&mut *stream, |_, bytes| bytes.len() >= 6);
    assert_eq!(bytes, b"onetwo");
}
