//! Loopback tests of the TCP server and client streams. The test peers are sockets
//! of the test on `127.0.0.1` port 0. No test talks to another host.
//!
//! Expected values come from the TCP server and client behaviours of RTKLIB-EX
//! (source, read) and, where the port differs from it, from the known differences of
//! `rtklib2_stream::tcp`.
//!
//! Known differences: KD-TC8 (the state `Waiting`) and KD-TC4 (a stuck client), for
//! example. Timing: every lower bound is measured from an instant taken before the
//! call that starts the wait, so a slow runner cannot break it. Waits end at the
//! first moment that the thing happens and fail only after `TIMEOUT`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use rtklib2_stream::path::{Direction, parse_stream};
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState, open_stream};
use rtklib2_stream::tcp::{TcpClientStream, TcpServerStream};

mod loopback;

use loopback::{TIMEOUT, accept_before, repeat_connect};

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

/// A test client of a server, its connect repeated as [`repeat_connect`] says.
fn connect(address: SocketAddr) -> std::io::Result<TcpStream> {
    repeat_connect(|| TcpStream::connect(address))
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

/// Connect, bytes in order both ways, the end of the peer, a new connection.
/// The state `Waiting` at the call that sees the end is known difference KD-TC8 of
/// `rtklib2_stream::tcp`: rule of rtklib2. The state `Waiting` right after the open
/// differs too: RTKLIB-EX has 0 until the first read or write makes a socket. The
/// other values are those of RTKLIB-EX.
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

/// A connection with no data for the timeout is closed (message `timeout`) and made
/// again after the reconnect interval (RTKLIB-EX source, read). The state `Waiting`
/// after the close is known difference KD-TC8 of `rtklib2_stream::tcp`: RTKLIB-EX has
/// the state 0 until a later call makes a socket. Rule of rtklib2.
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

/// Runs `step` every 5 ms for 1.5 s on a client with a timeout of 600 ms, and checks
/// that the client stays on one connection: the span is longer than the timeout and
/// the reconnect interval together, so only data that the step moves keep it open. The
/// period is far under the timeout, so a sleep that wakes 100 to 200 ms late cannot
/// make the client time out. A run with a gap of half the timeout (a stalled runner)
/// proves nothing, so it is made again; when every run stalls the panic text lists the
/// gaps that were measured. A gap is the time from the end of one step (or from the
/// start of the connect) to the call of the next one: the sleep, and in the first gap
/// also the connect and the accept of the peer.
fn stays_on_one_connection(mut step: impl FnMut(&mut TcpClientStream, &mut TcpStream)) {
    const INACTIVE: Duration = Duration::from_millis(600);
    const PERIOD: Duration = Duration::from_millis(5);
    const SPAN: Duration = Duration::from_millis(1500);
    const RUNS: usize = 3;
    let mut stalls = Vec::new();
    for _ in 0..RUNS {
        let (listener, address) = listener();
        let mut client = client_to(address, Some(INACTIVE));
        let mut last = Instant::now();
        read_while(&mut client, |c, _| c.state() != StreamState::Waiting);
        let mut peer = accept_before(&listener);
        let end = Instant::now() + SPAN;
        let mut longest_gap = Duration::ZERO;
        while Instant::now() < end {
            std::thread::sleep(PERIOD);
            longest_gap = longest_gap.max(last.elapsed());
            step(&mut client, &mut peer);
            last = Instant::now();
        }
        if longest_gap >= INACTIVE / 2 {
            stalls.push(longest_gap);
            continue;
        }
        assert_ne!(client.state(), StreamState::Waiting);
        match listener.accept() {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            other => panic!("second connection: {other:?}"),
        }
        return;
    }
    panic!("every run had a gap of half the timeout or more: {stalls:?}");
}

/// A write counts as activity (RTKLIB-EX source, read). The client writes and
/// gets nothing.
#[test]
fn client_writes_count_as_activity() {
    stays_on_one_connection(|client, _| {
        client.write(b"x").expect("write");
    });
}

/// A read of data counts as activity (RTKLIB-EX source, read). The peer sends one
/// byte each step and the client reads it; the client writes nothing.
#[test]
fn client_reads_count_as_activity() {
    stays_on_one_connection(|client, peer| {
        peer.write_all(b"y").expect("peer write");
        let bytes = read_while(client, |_, bytes| !bytes.is_empty());
        assert_eq!(bytes, b"y");
    });
}

/// One case of the `Active` state. `setup` gives a stream that is connected and has
/// moved no data, and its test peer. `act` moves data with one call. `state()` right
/// after it is `Active`; after more than 200 ms with no data it is `Connected` (rule
/// of RTKLIB-EX, source read). The elapsed time is measured from before
/// `act`, so when it is under 200 ms `Active` is sure and is asserted; else the run
/// proves nothing and is made again (3 runs at most, then the panic text lists the
/// times). The sleep of 250 ms is never shorter, so `Connected` is sure.
fn active_then_connected<K>(
    mut setup: impl FnMut() -> (Box<dyn ByteStream>, TcpStream, K),
    mut act: impl FnMut(&mut dyn ByteStream, &mut TcpStream),
) {
    const ACTIVE: Duration = Duration::from_millis(200);
    const QUIET: Duration = Duration::from_millis(250);
    let mut slow = Vec::new();
    for _ in 0..3 {
        let (mut stream, mut peer, _keep) = setup();
        assert_eq!(stream.state(), StreamState::Connected);
        let before = Instant::now();
        act(&mut *stream, &mut peer);
        let state = stream.state();
        let took = before.elapsed();
        if took >= ACTIVE {
            slow.push(took);
            continue;
        }
        assert_eq!(state, StreamState::Active, "after {took:?}");
        std::thread::sleep(QUIET);
        assert_eq!(stream.state(), StreamState::Connected);
        return;
    }
    panic!("every run took 200 ms or more: {slow:?}");
}

/// A server with one accepted client that has moved no data.
fn server_with_client() -> (Box<dyn ByteStream>, TcpStream, ()) {
    let (mut server, address) = server(None);
    let peer = connect(address).expect("connect");
    read_until_message(&mut server, "127.0.0.1");
    (Box::new(server), peer, ())
}

/// A client that is connected to a test peer and has moved no data.
fn client_with_peer() -> (Box<dyn ByteStream>, TcpStream, TcpListener) {
    let (listener, address) = listener();
    let mut client = client_to(address, None);
    read_while(&mut client, |c, _| c.state() != StreamState::Waiting);
    let peer = accept_before(&listener);
    (Box::new(client), peer, listener)
}

/// The server reads bytes.
#[test]
fn server_read_makes_the_state_active() {
    active_then_connected(server_with_client, |server, peer| {
        peer.write_all(b"x").expect("peer write");
        assert_eq!(read_while(server, |_, bytes| !bytes.is_empty()), b"x");
    });
}

/// The server writes bytes.
#[test]
fn server_write_makes_the_state_active() {
    active_then_connected(server_with_client, |server, _| {
        assert_eq!(server.write(b"x").expect("write"), 1);
    });
}

/// The client reads bytes.
#[test]
fn client_read_makes_the_state_active() {
    active_then_connected(client_with_peer, |client, peer| {
        peer.write_all(b"x").expect("peer write");
        assert_eq!(read_while(client, |_, bytes| !bytes.is_empty()), b"x");
    });
}

/// The client writes bytes.
#[test]
fn client_write_makes_the_state_active() {
    active_then_connected(client_with_peer, |client, _| {
        assert_eq!(client.write(b"x").expect("write"), 1);
    });
}

/// No listener gives `Ok(0)`, state `Waiting` and a message that starts with
/// `connect error (`. A call takes at least the poll time (a sleep is never shorter;
/// the measure starts before the call). No time of the connect is asserted (on
/// Windows a refused connect may take long). Known difference KD-TC8 of
/// `rtklib2_stream::tcp`: the state `Waiting` after the failed connect differs;
/// RTKLIB-EX has the state 0.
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

/// A connection that is open with no data and no timeout gives `Ok(0)` and stays
/// connected (a timeout of a read is not an end of stream).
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

/// `open_stream` makes a `tcpcli` stream that reads the bytes of the test listener in
/// order. Known difference KD-TC8 of `rtklib2_stream::tcp`: the state `Waiting` right
/// after the open differs from RTKLIB-EX, which has 0 until the first read or write
/// makes a socket.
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

fn server(timeout: Option<Duration>) -> (TcpServerStream, SocketAddr) {
    let address: SocketAddr = "127.0.0.1:0".parse().expect("address");
    let server = TcpServerStream::bind(address, &options(timeout)).expect("bind");
    let local = server.local_addr().expect("local address");
    (server, local)
}

/// Reads the server until its message is `text`. Fails after `TIMEOUT`.
fn read_until_message(server: &mut TcpServerStream, text: &str) {
    read_while(server, |s, bytes| {
        assert!(bytes.is_empty(), "unexpected bytes {bytes:?}");
        s.message().as_deref() == Some(text)
    });
}

/// Reads exactly `count` bytes of a test client socket. Fails after `TIMEOUT`.
fn receive(client: &mut TcpStream, count: usize) -> Vec<u8> {
    client.set_read_timeout(Some(TIMEOUT)).expect("timeout");
    let mut bytes = vec![0u8; count];
    client.read_exact(&mut bytes).expect("client read");
    bytes
}

/// Bytes of client A are read; written bytes reach A and B in order; after B closed,
/// A still gets the bytes and no `Err` comes back (RTKLIB-EX source, read).
#[test]
fn server_reads_one_client_and_writes_to_all() {
    let (mut server, address) = server(None);
    let mut a = connect(address).expect("connect a");
    read_until_message(&mut server, "127.0.0.1");
    let mut b = connect(address).expect("connect b");
    read_until_message(&mut server, "2 clients");
    a.write_all(b"from a").expect("write");
    let bytes = read_while(&mut server, |_, bytes| bytes.len() >= 6);
    assert_eq!(bytes, b"from a");
    assert_eq!(server.write(b"one").expect("write"), 3);
    assert_eq!(server.write(b"two").expect("write"), 3);
    assert_eq!(receive(&mut a, 6), b"onetwo");
    assert_eq!(receive(&mut b, 6), b"onetwo");
    // B has read all bytes, so its close sends no reset.
    drop(b);
    let start = Instant::now();
    let mut sent = 0;
    while server.message().as_deref() != Some("127.0.0.1") {
        assert_eq!(server.write(b"z").expect("write must not fail"), 1);
        sent += 1;
        assert!(start.elapsed() < TIMEOUT, "the close of B was not seen");
        std::thread::sleep(Duration::from_millis(1));
    }
    // A still gets the next bytes, and every byte so far.
    assert_eq!(server.write(b"end").expect("write"), 3);
    let mut expected = vec![b'z'; sent];
    expected.extend_from_slice(b"end");
    assert_eq!(receive(&mut a, expected.len()), expected);
}

/// With 32 clients a 33rd connects and gets no byte of the next write; the 32 get it.
/// After one of the 32 closed and the server saw it, the next write accepts the 33rd,
/// which gets the bytes of that write and no `Err` came back (RTKLIB-EX source, read).
#[test]
fn server_keeps_32_clients_and_accepts_the_33rd_when_a_slot_is_free() {
    const CLIENTS: usize = 32;
    let (mut server, address) = server(None);
    let mut clients: Vec<TcpStream> = (0..CLIENTS)
        .map(|_| connect(address).expect("connect"))
        .collect();
    read_until_message(&mut server, "32 clients");
    let mut late = connect(address).expect("connect 33rd");
    assert_eq!(server.write(b"abc").expect("write"), 3);
    for client in &mut clients {
        assert_eq!(receive(client, 3), b"abc");
    }
    // No byte for the 33rd: the wait ends with a timeout kind, not with data.
    late.set_read_timeout(Some(Duration::from_millis(300)))
        .expect("timeout");
    let mut byte = [0u8; 1];
    match late.read(&mut byte) {
        Err(error) => assert!(matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        )),
        Ok(count) => panic!("the 33rd client got {count} byte(s)"),
    }
    // One of the 32 closes; the read that sees it frees the slot.
    drop(clients.remove(5));
    read_until_message(&mut server, "31 clients");
    assert_eq!(server.write(b"later").expect("write"), 5);
    assert_eq!(receive(&mut late, 5), b"later");
    assert_eq!(receive(&mut clients[0], 5), b"later");
    assert_eq!(server.message().as_deref(), Some("32 clients"));
}

/// Tells a reader thread to end when the test function ends, also by a panic.
struct StopOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// One client reads and one never reads. The server writes 16 MiB in 64 KiB blocks of
/// a known pattern, each block after the reading client has all bytes before it. The
/// reading client gets every byte in order; no `write` call takes longer than the
/// timeout plus 2 s; the stuck client has a prefix of the pattern, whole blocks when
/// it was not closed (KD-TC4). No assert says that the stuck client is closed: the
/// system may take all bytes (read for Windows, not checked by a run), or the buffers
/// may fill at a block end so that each later write skips it (as RTKLIB-EX sends). The
/// upper bound of a call is the only wall-clock assert; it holds unless a runner
/// stalls for 2 s.
#[test]
fn server_with_a_stuck_client_serves_the_other_client() {
    const BLOCK: usize = 64 * 1024;
    const TOTAL: usize = 16 * 1024 * 1024;
    const TIMEOUT_OF_STREAM: Duration = Duration::from_secs(1);
    const SLACK: Duration = Duration::from_secs(2);
    // Known pattern: the byte at offset `i`.
    fn pattern(offset: usize) -> u8 {
        (offset % 251) as u8
    }
    let (mut server, address) = server(Some(TIMEOUT_OF_STREAM));
    let a = connect(address).expect("connect a");
    let mut b = connect(address).expect("connect b");
    read_until_message(&mut server, "2 clients");
    // Client A reads in a thread and counts; the thread ends when `stop` is set.
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    // A failed assert drops this guard, so the reader thread ends in every case.
    let _guard = StopOnDrop(stop.clone());
    let reader = {
        let (count, stop) = (count.clone(), stop.clone());
        let mut a = a;
        std::thread::spawn(move || {
            use std::sync::atomic::Ordering::SeqCst;
            a.set_read_timeout(Some(Duration::from_millis(50)))
                .expect("timeout");
            let mut bytes = Vec::with_capacity(TOTAL);
            let mut buffer = vec![0u8; BLOCK];
            loop {
                match a.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => {
                        bytes.extend_from_slice(&buffer[..read]);
                        count.store(bytes.len(), SeqCst);
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        if stop.load(SeqCst) {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            bytes
        })
    };
    for block in 0..TOTAL / BLOCK {
        let start = Instant::now();
        while count.load(std::sync::atomic::Ordering::SeqCst) < block * BLOCK {
            assert!(start.elapsed() < TIMEOUT, "A did not read block {block}");
            std::thread::sleep(Duration::from_millis(1));
        }
        let bytes: Vec<u8> = (block * BLOCK..(block + 1) * BLOCK).map(pattern).collect();
        let start = Instant::now();
        server.write(&bytes).expect("write");
        let elapsed = start.elapsed();
        assert!(
            elapsed < TIMEOUT_OF_STREAM + SLACK,
            "block {block}: {elapsed:?}"
        );
    }
    let start = Instant::now();
    while count.load(std::sync::atomic::Ordering::SeqCst) < TOTAL {
        assert!(start.elapsed() < TIMEOUT, "A did not read the last block");
        std::thread::sleep(Duration::from_millis(1));
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let from_a = reader.join().expect("reader");
    assert!(
        from_a
            .iter()
            .enumerate()
            .all(|(i, byte)| *byte == pattern(i))
            && from_a.len() == TOTAL,
        "A has {} bytes, not the pattern",
        from_a.len()
    );
    // B reads what it has: until the end of the stream or 2 s without data.
    b.set_read_timeout(Some(SLACK)).expect("timeout");
    let mut got = Vec::new();
    let mut buffer = vec![0u8; BLOCK];
    let ended = loop {
        match b.read(&mut buffer) {
            Ok(0) => break true,
            Ok(read) => got.extend_from_slice(&buffer[..read]),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                break false;
            }
            // A reset after the close of the server: the end of the stream.
            Err(_) => break true,
        }
    };
    assert!(got.len() <= TOTAL);
    assert!(
        got.iter().enumerate().all(|(i, byte)| *byte == pattern(i)),
        "B has bytes that are not a prefix of the pattern"
    );
    if !ended {
        assert_eq!(got.len() % BLOCK, 0, "B has a cut block and was not closed");
    }
}
