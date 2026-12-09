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

use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState};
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
