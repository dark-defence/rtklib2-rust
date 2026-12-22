use super::*;
use crate::stream::DEFAULT_TIMEOUT;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::mpsc;

/// Longest time a test waits for something that must happen. Start value, not
/// tested on a slow runner; a wait ends as soon as the thing happens.
const WAIT_LIMIT: Duration = Duration::from_secs(10);

/// Runs `body` in a thread and panics when it does not end within `WAIT_LIMIT`
/// (a read that blocks for ever must fail the test, not hang it). The thread of a
/// body that hangs stays; the test process ends anyway.
fn with_limit<F: FnOnce() + Send + 'static>(body: F) {
    let (sender, receiver) = mpsc::channel();
    let handle = thread::spawn(move || {
        body();
        let _ = sender.send(());
    });
    // A body that panics drops the sender: `join` then shows its panic.
    if let Err(mpsc::RecvTimeoutError::Timeout) = receiver.recv_timeout(WAIT_LIMIT * 3) {
        panic!("test body did not end");
    }
    handle.join().expect("test body panicked");
}

fn new_server() -> (TcpServerStream, SocketAddr) {
    let address: SocketAddr = "127.0.0.1:0".parse().expect("address");
    let server = TcpServerStream::bind(address, &StreamOptions::default()).expect("bind");
    let local = server.local_addr().expect("local address");
    (server, local)
}

/// Reads until `count` bytes came, or the limit. Gives the bytes.
fn read_bytes(server: &mut TcpServerStream, count: usize) -> Vec<u8> {
    let end = Instant::now() + WAIT_LIMIT;
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 64];
    while bytes.len() < count && Instant::now() < end {
        let read = server.read(&mut buffer).expect("read");
        bytes.extend_from_slice(&buffer[..read]);
    }
    bytes
}

/// Reads until the message is `text`, or the limit. Gives true when it is.
fn read_until_message(server: &mut TcpServerStream, text: &str) -> bool {
    let end = Instant::now() + WAIT_LIMIT;
    let mut buffer = [0u8; 64];
    while Instant::now() < end {
        assert_eq!(
            server.read(&mut buffer).expect("read"),
            0,
            "no data expected"
        );
        if server.message().as_deref() == Some(text) {
            return true;
        }
    }
    false
}

// Instants are made from one `Instant::now()` plus offsets, so no test depends on
// the speed of the runner. Expected values are the comparisons of RTKLIB-EX (source,
// read): `>` strict for inactivity, "not under the interval" for the reconnect wait.
#[test]
fn reconnect_first_try_at_once() {
    let reconnect = Reconnect::new(&StreamOptions::default());
    assert!(reconnect.may_connect(Instant::now()));
}

#[test]
fn interval_grows_only_above_300000_ms_and_resets() {
    // RTKLIB-EX grows an interval above 300000 ms to 5/4 of it, in integer ms.
    let options = StreamOptions {
        reconnect: Duration::from_millis(300_000),
        ..StreamOptions::default()
    };
    let mut rule = Reconnect::new(&options);
    rule.grow();
    assert_eq!(rule.interval, Duration::from_millis(300_000));
    rule.interval = Duration::from_millis(400_000);
    rule.grow();
    assert_eq!(rule.interval, Duration::from_millis(500_000));
    rule.grow();
    assert_eq!(rule.interval, Duration::from_millis(625_000));
    // 5/4 of an odd value cuts the ms (int math): 300001 * 5 / 4 = 375001.
    rule.interval = Duration::from_millis(300_001);
    rule.grow();
    assert_eq!(rule.interval, Duration::from_millis(375_001));
    rule.reset_interval();
    assert_eq!(rule.interval, Duration::from_millis(300_000));
}

#[test]
fn reconnect_waits_interval_after_disconnect_and_name_error() {
    let ms = Duration::from_millis;
    let options = StreamOptions {
        reconnect: ms(200),
        ..StreamOptions::default()
    };
    let t = Instant::now();
    let mut after_disconnect = Reconnect::new(&options);
    after_disconnect.disconnected(t);
    let mut after_name_error = Reconnect::new(&options);
    after_name_error.name_error(t);
    for reconnect in [&after_disconnect, &after_name_error] {
        assert!(!reconnect.may_connect(t));
        assert!(!reconnect.may_connect(t + ms(199)));
        assert!(reconnect.may_connect(t + ms(200)));
        assert!(reconnect.may_connect(t + ms(900)));
    }
}

// The compare is strict and only bytes that moved renew the time, as in RTKLIB-EX
// (source, read).
#[test]
fn reconnect_inactivity_is_strict_and_counts_moved_bytes() {
    let ms = Duration::from_millis;
    let options = StreamOptions {
        timeout: Some(ms(300)),
        ..StreamOptions::default()
    };
    let t = Instant::now();
    let mut reconnect = Reconnect::new(&options);
    reconnect.connected(t);
    assert!(!reconnect.inactive(t + ms(300)));
    assert!(reconnect.inactive(t + ms(301)));
    // Bytes that moved at t+200 ms move the limit; 0 bytes change nothing.
    let mut moved = reconnect.clone();
    moved.moved(5, t + ms(200));
    assert!(!moved.inactive(t + ms(450)));
    assert!(!moved.inactive(t + ms(500)));
    assert!(moved.inactive(t + ms(501)));
    let mut none = reconnect.clone();
    none.moved(0, t + ms(200));
    assert!(none.inactive(t + ms(301)));
}

// No timeout means no inactivity limit, as in RTKLIB-EX (source, read).
#[test]
fn reconnect_without_timeout_is_never_inactive() {
    let options = StreamOptions {
        timeout: None,
        ..StreamOptions::default()
    };
    let t = Instant::now();
    let mut reconnect = Reconnect::new(&options);
    reconnect.connected(t);
    assert!(!reconnect.inactive(t + Duration::from_secs(100_000)));
}

#[test]
fn name_error_waits_the_options_value_after_growth() {
    // After a failed name lookup the wait is the options value; after a disconnect
    // it is the interval (RTKLIB-EX source, read).
    let options = StreamOptions {
        reconnect: Duration::from_millis(400_000),
        ..StreamOptions::default()
    };
    let mut rule = Reconnect::new(&options);
    rule.grow();
    assert_eq!(rule.interval, Duration::from_millis(500_000));
    let start = Instant::now();
    rule.name_error(start);
    assert!(!rule.may_connect(start + Duration::from_millis(399_999)));
    assert!(rule.may_connect(start + Duration::from_millis(400_000)));
    rule.disconnected(start);
    assert!(!rule.may_connect(start + Duration::from_millis(499_999)));
    assert!(rule.may_connect(start + Duration::from_millis(500_000)));
}

// A failed name lookup (KD-TC9 of `crate::tcp`). A NUL byte in the host makes std
// refuse the name before any name query (read from the std source), so no network
// is used; the first assert makes a change of std visible. The state `Waiting` after
// the failed lookup is known difference KD-TC8 of `crate::tcp`: RTKLIB-EX keeps the
// state 0 while the lookup fails.
#[test]
fn name_error_waits_the_interval_and_says_why() {
    const HOST: &str = "bad\0name";
    assert!(lookup(HOST, 1).is_err());
    let options = StreamOptions {
        reconnect: Duration::from_secs(10),
        timeout: None,
        ..StreamOptions::default()
    };
    let mut client = TcpClientStream::new(HOST, 1, &options).expect("new");
    let mut buffer = [0u8; 8];
    assert_eq!(client.read(&mut buffer).expect("read"), 0);
    assert_eq!(client.state(), StreamState::Waiting);
    assert_eq!(
        client.message().as_deref(),
        Some("address error (bad\0name)")
    );
    assert!(!client.reconnect.may_connect(Instant::now()));
}

// A timeout of 0 is no inactivity timeout, as in RTKLIB-EX (source, read).
#[test]
fn zero_timeout_is_no_timeout() {
    let options = StreamOptions {
        timeout: Some(Duration::ZERO),
        ..StreamOptions::default()
    };
    let server =
        TcpServerStream::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), &options).expect("bind");
    assert_eq!(server.timeout, DEFAULT_TIMEOUT);
    let client = TcpClientStream::new("127.0.0.1", 1, &options).expect("new");
    assert_eq!(client.connect_timeout, DEFAULT_TIMEOUT);
    let t = Instant::now();
    let mut reconnect = Reconnect::new(&options);
    reconnect.connected(t);
    assert!(!reconnect.inactive(t + Duration::from_secs(3_600)));
}

// Source: RTKLIB-EX binds every address, `0.0.0.0:<port>`, when the stream text has
// no host (source, read).
#[test]
fn server_address_is_any_address() {
    assert_eq!(server_address(5000).to_string(), "0.0.0.0:5000");
}

// A failed bind gives `Error::Open` with the address text: rule of this crate, from
// the documentation of `TcpServerStream::bind`.
#[test]
fn bind_error_is_open_error_with_the_address() {
    let (server, address) = new_server();
    match TcpServerStream::bind(address, &StreamOptions::default()) {
        Err(Error::Open { path, .. }) => assert_eq!(path, address.to_string()),
        other => panic!("unexpected {other:?}"),
    }
    drop(server);
}

// A read with no client takes at least the poll time (a sleep is never shorter, so
// a slow runner cannot fail it). Also: state and message with no client. The state
// `Waiting` and the text `waiting...` with no client are those of RTKLIB-EX
// (source, read).
#[test]
fn read_without_client_waits_poll_time() {
    with_limit(|| {
        let (mut server, _) = new_server();
        let mut buffer = [0u8; 8];
        let start = Instant::now();
        assert_eq!(server.read(&mut buffer).expect("read"), 0);
        assert!(start.elapsed() >= POLL_TIME);
        assert_eq!(server.state(), StreamState::Waiting);
        assert_eq!(server.message().as_deref(), Some("waiting..."));
    });
}

// Messages of the server, and the bytes of a client, read in order.
// The texts are those of RTKLIB-EX (source, read): the address of one client, `<n>
// clients` and `waiting...`.
#[test]
fn clients_messages_and_bytes_in_order() {
    with_limit(|| {
        let (mut server, address) = new_server();
        let mut a = TcpStream::connect(address).expect("connect a");
        a.write_all(b"abc").expect("write");
        a.write_all(b"def").expect("write");
        assert_eq!(read_bytes(&mut server, 6), b"abcdef");
        assert_eq!(server.message().as_deref(), Some("127.0.0.1"));
        assert!(matches!(
            server.state(),
            StreamState::Connected | StreamState::Active
        ));
        let b = TcpStream::connect(address).expect("connect b");
        assert!(read_until_message(&mut server, "2 clients"));
        // B closes: the read that sees it frees the slot, A stays.
        drop(b);
        assert!(read_until_message(&mut server, "127.0.0.1"));
        a.write_all(b"xyz").expect("write");
        assert_eq!(read_bytes(&mut server, 3), b"xyz");
        drop(a);
        assert!(read_until_message(&mut server, "waiting..."));
        assert_eq!(server.state(), StreamState::Waiting);
    });
}

// Selection rule: the first client in slot order with data wins, not the first that
// sent. B (slot 1) sends before A (slot 0); a wrong rule returns B first. Source:
// RTKLIB-EX source, read.
#[test]
fn read_takes_first_slot_with_data() {
    with_limit(|| {
        let (mut server, address) = new_server();
        let mut a = TcpStream::connect(address).expect("connect a");
        // A must be accepted before B: wait for A's slot.
        assert!(read_until_message(&mut server, "127.0.0.1"));
        let mut b = TcpStream::connect(address).expect("connect b");
        assert!(read_until_message(&mut server, "2 clients"));
        b.write_all(b"bb").expect("write");
        a.write_all(b"aa").expect("write");
        // Wait until both bytes are in the sockets, with no read of the server.
        let end = Instant::now() + WAIT_LIMIT;
        for client in server.sockets.slots.iter().take(2).flatten() {
            let mut byte = [0u8; 1];
            while client.socket.peek(&mut byte).is_err() {
                assert!(Instant::now() < end, "data did not arrive");
                thread::sleep(Duration::from_millis(1));
            }
        }
        let mut buffer = [0u8; 8];
        let read = server.read(&mut buffer).expect("read");
        assert_eq!(&buffer[..read], b"aa");
        let read = server.read(&mut buffer).expect("read");
        assert_eq!(&buffer[..read], b"bb");
    });
}

// With 32 clients a 33rd is not accepted (its bytes are not read); after one
// closes, the next call accepts it. Not accepted cannot be faster than a runner,
// so the first check holds on any speed.
#[test]
fn thirty_third_client_waits_for_a_free_slot() {
    with_limit(|| {
        let (mut server, address) = new_server();
        let mut clients: Vec<TcpStream> = Vec::new();
        for _ in 0..MAX_CLIENTS {
            clients.push(TcpStream::connect(address).expect("connect"));
        }
        assert!(read_until_message(&mut server, "32 clients"));
        let mut late = TcpStream::connect(address).expect("connect 33rd");
        late.write_all(b"late").expect("write");
        let mut buffer = [0u8; 16];
        for _ in 0..5 {
            assert_eq!(server.read(&mut buffer).expect("read"), 0);
            assert_eq!(server.message().as_deref(), Some("32 clients"));
        }
        // One of the 32 closes: the read that sees it frees the slot.
        drop(clients.remove(7));
        assert!(read_until_message(&mut server, "31 clients"));
        // A later call accepts the 33rd; no `Err` came back.
        assert_eq!(read_bytes(&mut server, 4), b"late");
        assert_eq!(server.message().as_deref(), Some("32 clients"));
    });
}

// The accepted socket has TCP_NODELAY, as RTKLIB-EX sets it (source, read). The
// accepted socket is also in no-wait mode: a read with no data gives `Ok(0)`, it
// does not block (the macOS accepted socket keeps the listener mode, Linux does
// not).
#[test]
fn accepted_socket_has_nodelay_and_no_wait() {
    with_limit(|| {
        let (mut server, address) = new_server();
        let _client = TcpStream::connect(address).expect("connect");
        assert!(read_until_message(&mut server, "127.0.0.1"));
        let client = server.sockets.slots[0].as_ref().expect("slot");
        assert!(client.socket.nodelay().expect("nodelay"));
        let mut byte = [0u8; 1];
        let error = (&client.socket).read(&mut byte).expect_err("no data");
        assert_eq!(error.kind(), ErrorKind::WouldBlock);
    });
}

#[test]
fn socket_options_set_nodelay() {
    with_limit(|| {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let socket = TcpStream::connect(listener.local_addr().expect("address")).expect("connect");
        assert!(!socket.nodelay().expect("nodelay"));
        set_socket_options(&socket).expect("options");
        assert!(socket.nodelay().expect("nodelay"));
    });
}

// KD-TC7. The failure of the system `accept` cannot be made on loopback, so the
// test calls the failure path with a made-up error; the path is the one that
// `accept_clients` takes for any error but `WouldBlock` and `Interrupted`.
#[test]
fn accept_failure_is_kept() {
    with_limit(|| {
        let (mut server, _) = new_server();
        let made_up = std::io::Error::from(ErrorKind::ConnectionAborted);
        let first = server.accept_failed(&made_up);
        let expected = format!("accept error ({made_up})");
        match first {
            Error::Io(ref error) => {
                assert_eq!(error.kind(), ErrorKind::ConnectionAborted);
                assert_eq!(error.to_string(), expected);
            }
            ref other => panic!("unexpected {other:?}"),
        }
        assert_eq!(server.state(), StreamState::Error);
        assert_eq!(server.message().as_deref(), Some(expected.as_str()));
        let mut buffer = [0u8; 8];
        for _ in 0..2 {
            match server.read(&mut buffer) {
                Err(Error::Io(error)) => {
                    assert_eq!(error.kind(), ErrorKind::ConnectionAborted);
                    assert_eq!(error.to_string(), expected);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    });
}

/// A socket for the tests: gives the next result of `script` first, else takes each
/// write whole after `delay`. Records the size of each write and each timeout.
struct FakeSocket {
    script: VecDeque<std::io::Result<usize>>,
    delay: Duration,
    writes: Vec<usize>,
    timeouts: Vec<Duration>,
    /// The modes that `set_no_wait` got, in order.
    modes: Vec<bool>,
    /// When true, `set_no_wait(true)` records the mode and fails.
    restore_fails: bool,
}

impl FakeSocket {
    fn new(script: Vec<std::io::Result<usize>>, delay: Duration) -> FakeSocket {
        FakeSocket {
            script: script.into(),
            delay,
            writes: Vec::new(),
            timeouts: Vec::new(),
            modes: Vec::new(),
            restore_fails: false,
        }
    }
}

impl Write for FakeSocket {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.writes.push(bytes.len());
        if let Some(result) = self.script.pop_front() {
            return result;
        }
        std::thread::sleep(self.delay);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl TimedWrite for FakeSocket {
    fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
        self.timeouts.push(timeout);
        Ok(())
    }
}

impl NoWait for FakeSocket {
    fn set_no_wait(&mut self, no_wait: bool) -> std::io::Result<()> {
        self.modes.push(no_wait);
        if no_wait && self.restore_fails {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

/// Each receive gives the next result of `script`, else `WouldBlock`, and checks
/// that the socket is in no-wait mode.
impl Read for FakeSocket {
    fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
        assert_eq!(self.modes.last(), Some(&true), "receive in no-wait mode");
        self.script
            .pop_front()
            .unwrap_or_else(|| Err(ErrorKind::WouldBlock.into()))
    }
}

fn kind_of<T: std::fmt::Debug>(result: Result<T, Error>) -> ErrorKind {
    match result {
        Err(Error::Io(error)) => error.kind(),
        other => panic!("unexpected {other:?}"),
    }
}

// Rule of the `write_before` doc: each write gets at most `WRITE_CHUNK` bytes. No
// RTKLIB-EX value: RTKLIB-EX hands a block to the socket in one call. Known
// difference KD-NC7 of the module documentation of `crate::ntrip`.
#[test]
fn write_before_hands_at_most_one_chunk_per_write() {
    let mut socket = FakeSocket::new(Vec::new(), Duration::ZERO);
    let bytes = vec![0u8; 3 * WRITE_CHUNK + 5];
    let deadline = Instant::now() + Duration::from_secs(10);
    write_before(&mut socket, deadline, &bytes).unwrap();
    assert_eq!(socket.writes, [WRITE_CHUNK, WRITE_CHUNK, WRITE_CHUNK, 5]);
}

// One deadline for the whole call: a loop with no deadline check, or a fresh
// timeout for each write, would write all 20 chunks and give `Ok`.
// Known difference KD-TC4 of the module documentation of `crate::tcp`: the deadline
// follows the rule of rtklib2; RTKLIB-EX waits with no limit.
#[test]
fn write_before_checks_the_deadline_between_writes() {
    const LIMIT: Duration = Duration::from_millis(100);
    let mut socket = FakeSocket::new(Vec::new(), Duration::from_millis(30));
    let bytes = vec![0u8; 20 * WRITE_CHUNK];
    let start = Instant::now();
    let result = write_before(&mut socket, start + LIMIT, &bytes);
    let elapsed = start.elapsed();
    assert_eq!(kind_of(result), ErrorKind::TimedOut);
    // 20 writes take at least 600 ms, so the deadline must stop the loop.
    assert!(socket.writes.len() < 20, "{:?}", socket.writes);
    assert!(!socket.timeouts.is_empty());
    for pair in socket.timeouts.windows(2) {
        assert!(pair[1] < pair[0], "{:?}", socket.timeouts);
    }
    assert!(
        socket.timeouts.iter().all(|t| *t <= LIMIT),
        "{:?}",
        socket.timeouts
    );
    // Wide bound: a loaded runner can stop a test for seconds. The count of writes
    // above shows that the deadline stopped the loop.
    assert!(elapsed < LIMIT + WAIT_LIMIT, "{elapsed:?}");
}

// Known difference KD-TC4 of the module documentation of `crate::tcp`: the timeout
// error and its text are the rule of rtklib2; RTKLIB-EX has no such error.
#[test]
fn write_before_maps_write_errors() {
    let run = |script: Vec<std::io::Result<usize>>| {
        let mut socket = FakeSocket::new(script, Duration::ZERO);
        let deadline = Instant::now() + Duration::from_secs(10);
        let result = write_before(&mut socket, deadline, &[0u8; 10]);
        (result, socket.writes.len())
    };
    let error = |kind| Err(std::io::Error::from(kind));
    // Known difference KD-TC10 of the module documentation of `crate::tcp`: rtklib2
    // tries an interrupted write again; RTKLIB-EX returns the error.
    let (result, writes) = run(vec![error(ErrorKind::Interrupted)]);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(writes, 2);
    // Both kinds of a write timeout give one kind and the text `write timeout`.
    for kind in [ErrorKind::WouldBlock, ErrorKind::TimedOut] {
        let result = run(vec![error(kind)]).0;
        let text = format!("{result:?}");
        assert!(text.contains("write timeout"), "{text}");
        assert_eq!(kind_of(result), ErrorKind::TimedOut);
    }
    assert_eq!(kind_of(run(vec![Ok(0)]).0), ErrorKind::WriteZero);
    let reset = run(vec![error(ErrorKind::ConnectionReset)]).0;
    assert_eq!(kind_of(reset), ErrorKind::ConnectionReset);
}

// Hand-made cases of the rules of `connect_first`; no RTKLIB-EX value (RTKLIB-EX
// takes one address and connects without wait): known differences KD-TC6 and KD-TC2
// of the module documentation of `crate::tcp`.
#[test]
fn connect_first_with_no_address_or_no_time() {
    let deadline = Instant::now() + Duration::from_secs(10);
    match connect_first(&[], deadline) {
        Err(Error::Io(error)) => {
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
            assert_eq!(error.to_string(), "no address for the host name");
        }
        other => panic!("unexpected {other:?}"),
    }
    // A deadline in the past: no connect is tried, so no network is needed.
    let address: SocketAddr = "127.0.0.1:9".parse().expect("address");
    match connect_first(&[address], Instant::now()) {
        Err(Error::Io(error)) => assert_eq!(error.kind(), ErrorKind::TimedOut),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn lookup_and_connect_first_reach_a_listener() {
    with_limit(|| {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let addresses = lookup("127.0.0.1", port).expect("lookup");
        assert_eq!(
            addresses,
            ["127.0.0.1".parse::<Ipv4Addr>().expect("ip")].map(|ip| SocketAddr::from((ip, port)))
        );
        let deadline = Instant::now() + WAIT_LIMIT;
        let socket = connect_first(&addresses, deadline).expect("connect");
        assert_eq!(socket.peer_addr().expect("peer").port(), port);
    });
}

// No RTKLIB-EX value: RTKLIB-EX writes a block to a server client in one blocking
// send with no limit; the rest-with-wait rule is KD-TC4 of the module documentation
// of `crate::tcp`.
const BLOCK: [u8; 10] = [0; 10];
const TIMEOUT_10_S: Duration = Duration::from_secs(10);

fn block_run(script: Vec<std::io::Result<usize>>) -> (Result<usize, Error>, FakeSocket) {
    let mut socket = FakeSocket::new(script, Duration::ZERO);
    let result = send_block(&mut socket, &BLOCK, TIMEOUT_10_S);
    (result, socket)
}

// Every case here gives the result of RTKLIB-EX (a block taken whole, or nothing
// taken); KD-TC4 of the module documentation of `crate::tcp` applies only when a
// part is taken.
#[test]
fn send_block_all_taken_or_nothing_taken() {
    // All taken, one write, no mode change.
    let (result, socket) = block_run(vec![Ok(10)]);
    assert_eq!(result.expect("all"), 10);
    assert_eq!(socket.writes, [10]);
    assert!(socket.modes.is_empty());
    // `WouldBlock`: nothing taken, one write, no mode change.
    let (result, socket) = block_run(vec![Err(ErrorKind::WouldBlock.into())]);
    assert_eq!(result.expect("none"), 0);
    assert_eq!(socket.writes, [10]);
    assert!(socket.modes.is_empty());
    // Empty bytes: no write.
    let mut socket = FakeSocket::new(Vec::new(), Duration::ZERO);
    assert_eq!(
        send_block(&mut socket, &[], TIMEOUT_10_S).expect("empty"),
        0
    );
    assert!(socket.writes.is_empty());
}

// Known difference KD-TC4 of the module documentation of `crate::tcp`: the rest goes
// out with a wait of at most the timeout, then a timeout error; RTKLIB-EX waits in
// its blocking send with no limit.
#[test]
fn send_block_part_taken_writes_the_rest_with_wait() {
    // 3 bytes taken, then the rest: writes [10, 7], waiting mode only inside.
    let (result, socket) = block_run(vec![Ok(3)]);
    assert_eq!(result.expect("all"), 10);
    assert_eq!(socket.writes, [10, 7]);
    assert_eq!(socket.modes, [false, true]);
    // 3 bytes taken, then a full socket: timeout error, mode back to no-wait.
    let (result, socket) = block_run(vec![Ok(3), Err(ErrorKind::WouldBlock.into())]);
    let text = format!("{result:?}");
    assert!(text.contains("write timeout"), "{text}");
    assert_eq!(kind_of(result), ErrorKind::TimedOut);
    assert_eq!(socket.modes, [false, true]);
}

// The slot loop of `TcpServerStream::write`. A client with a full socket stays and
// nothing is closed for it (RTKLIB-EX source, read). Known difference KD-TC4
// of the module documentation of `crate::tcp`: the client that took a part of the
// block and then waits past the timeout is closed here; RTKLIB-EX waits for it.
#[test]
fn write_clients_keeps_a_full_client_and_closes_a_failed_one() {
    let client = |script: Vec<std::io::Result<usize>>| {
        Some(Client {
            socket: FakeSocket::new(script, Duration::ZERO),
            address: String::new(),
            phase: (),
        })
    };
    let full = || vec![Err(ErrorKind::WouldBlock.into())];
    let mut slots = vec![
        client(vec![Ok(10)]),
        None,
        client(full()),
        client(vec![Ok(3), Err(ErrorKind::WouldBlock.into())]),
        client(vec![Err(ErrorKind::ConnectionReset.into())]),
    ];
    let result = write_clients(&mut slots, &BLOCK, TIMEOUT_10_S);
    assert_eq!(result, (10, true));
    let kept: Vec<bool> = slots.iter().map(Option::is_some).collect();
    assert_eq!(kept, [true, false, true, false, false]);
    // A client with a full socket only: nothing taken, nothing closed.
    let mut slots = vec![client(full())];
    assert_eq!(write_clients(&mut slots, &BLOCK, TIMEOUT_10_S), (0, false));
    assert!(slots[0].is_some());
}

// Rule of the `receive_now` doc: each receive runs in no-wait mode, and the socket
// waits again after data, no data, an end of stream and an error.
#[test]
fn receive_now_restores_the_waiting_mode_after_every_result() {
    let run = |result: std::io::Result<usize>| {
        let mut socket = FakeSocket::new(vec![result], Duration::ZERO);
        let result = receive_now(&mut socket, &mut [0; 8], Read::read);
        assert_eq!(socket.modes, [true, false]);
        result
    };
    assert_eq!(run(Ok(3)).expect("data"), 3);
    assert_eq!(run(Err(ErrorKind::WouldBlock.into())).expect("none"), 0);
    assert_eq!(kind_of(run(Ok(0))), ErrorKind::UnexpectedEof);
    let reset = run(Err(ErrorKind::ConnectionReset.into()));
    assert_eq!(kind_of(reset), ErrorKind::ConnectionReset);
}

// Rule of the `receive_within` doc: the wait is one total; data and an error that
// come during it end the call at the next try.
#[test]
fn receive_within_ends_at_data_at_an_error_or_after_the_wait() {
    let run = |script: Vec<std::io::Result<usize>>, wait: Duration| {
        let mut socket = FakeSocket::new(script, Duration::ZERO);
        let start = Instant::now();
        let result = receive_within(&mut socket, &mut [0; 8], wait);
        assert!(socket.modes.chunks(2).all(|pair| pair == [true, false]));
        (result, start.elapsed())
    };
    let none = || Err(ErrorKind::WouldBlock.into());
    let (result, elapsed) = run(vec![none(), Ok(3)], WAIT_LIMIT);
    assert_eq!(result.expect("data"), 3);
    assert!(elapsed < WAIT_LIMIT / 2, "{elapsed:?}");
    let reset = Err(ErrorKind::ConnectionReset.into());
    let (result, elapsed) = run(vec![none(), reset], WAIT_LIMIT);
    assert_eq!(kind_of(result), ErrorKind::ConnectionReset);
    assert!(elapsed < WAIT_LIMIT / 2, "{elapsed:?}");
    let wait = 3 * POLL_TIME;
    let (result, elapsed) = run(Vec::new(), wait);
    assert_eq!(result.expect("no data"), 0);
    assert!(elapsed >= wait, "{elapsed:?}");
}

// One write of `send_nowait`. Known difference KD-TC10 of the module documentation
// of `crate::tcp`: rtklib2 tries an interrupted write again; RTKLIB-EX returns the
// error (source, read). The other cases are those of RTKLIB-EX.
#[test]
fn send_nowait_maps_one_write() {
    let run = |script: Vec<std::io::Result<usize>>| {
        let mut socket = FakeSocket::new(script, Duration::ZERO);
        let result = send_nowait(&mut socket, &BLOCK);
        (result, socket)
    };
    let (result, socket) = run(vec![Err(ErrorKind::WouldBlock.into())]);
    assert_eq!(result.expect("none"), 0);
    assert_eq!(socket.modes, [true, false]);
    // A write of 0 keeps the connection (RTKLIB-EX source, read).
    let (result, _) = run(vec![Ok(0)]);
    assert_eq!(result.expect("zero"), 0);
    let (result, socket) = run(vec![Err(ErrorKind::Interrupted.into())]);
    assert_eq!(result.expect("again"), 10);
    assert_eq!(socket.writes, [10, 10]);
    let (result, socket) = run(vec![Err(ErrorKind::ConnectionReset.into())]);
    assert_eq!(
        result.expect_err("reset").kind(),
        ErrorKind::ConnectionReset
    );
    assert_eq!(socket.modes, [true, false]);
}

// The error kinds of a block write. A reset is an error of that kind, as in
// RTKLIB-EX. Known difference KD-TC10 of the module documentation of `crate::tcp`:
// a socket that takes 0 bytes gives `WriteZero` and the client is closed; RTKLIB-EX
// returns 0 and keeps the client. rtklib2 tries an interrupted write again;
// RTKLIB-EX returns the error.
#[test]
fn send_block_errors() {
    // A reset is an error of that kind.
    let (result, _) = block_run(vec![Err(ErrorKind::ConnectionReset.into())]);
    assert_eq!(kind_of(result), ErrorKind::ConnectionReset);
    // A socket that takes 0 bytes.
    let (result, _) = block_run(vec![Ok(0)]);
    assert_eq!(kind_of(result), ErrorKind::WriteZero);
    // Known difference KD-TC10: rtklib2 tries an interrupted write again; RTKLIB-EX
    // returns the error.
    let (result, socket) = block_run(vec![Err(ErrorKind::Interrupted.into())]);
    assert_eq!(result.expect("all"), 10);
    assert_eq!(socket.writes, [10, 10]);
}

// A timeout that is too large for an `Instant` fails before the mode changes, so the
// socket stays in no-wait mode (the doc of `send_block`).
#[test]
fn send_block_too_large_timeout_keeps_no_wait_mode() {
    let mut socket = FakeSocket::new(vec![Ok(3)], Duration::ZERO);
    let result = send_block(&mut socket, &BLOCK, Duration::MAX);
    assert_eq!(kind_of(result), ErrorKind::InvalidInput);
    assert!(socket.modes.is_empty(), "{:?}", socket.modes);
    assert_eq!(socket.writes, [10]);
}

// The write error is given back even when the restore of the mode fails too. Known
// difference KD-TC4 of the module documentation of `crate::tcp`: rule of rtklib2.
#[test]
fn send_block_gives_the_write_error_before_the_restore_error() {
    let mut socket = FakeSocket::new(
        vec![Ok(3), Err(ErrorKind::ConnectionReset.into())],
        Duration::ZERO,
    );
    socket.restore_fails = true;
    let result = send_block(&mut socket, &BLOCK, TIMEOUT_10_S);
    assert_eq!(kind_of(result), ErrorKind::ConnectionReset);
    assert_eq!(socket.modes, [false, true]);
    // A restore error alone is given back.
    let mut socket = FakeSocket::new(vec![Ok(3)], Duration::ZERO);
    socket.restore_fails = true;
    let result = send_block(&mut socket, &BLOCK, TIMEOUT_10_S);
    assert_eq!(kind_of(result), ErrorKind::PermissionDenied);
}

// The client socket has TCP_NODELAY, as RTKLIB-EX sets it (source, read), and no
// receive timeout (rule of the `receive_now` doc). Connecting to a listener that
// never accepts is enough: the connection waits in its queue.
#[test]
fn client_socket_has_nodelay_and_no_read_timeout() {
    with_limit(|| {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let mut client =
            TcpClientStream::new("127.0.0.1", port, &StreamOptions::default()).expect("new");
        assert!(client.ready());
        let socket = client.socket.as_ref().expect("socket");
        assert!(socket.nodelay().expect("nodelay"));
        assert_eq!(socket.read_timeout().expect("timeout"), None);
    });
}

// Rule of the `read` doc: a silent open connection gives `Ok(0)` after the poll
// time.
#[test]
fn client_read_of_a_silent_connection_waits_the_poll_time() {
    with_limit(|| {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let mut client =
            TcpClientStream::new("127.0.0.1", port, &StreamOptions::default()).expect("new");
        assert!(client.ready());
        let _peer = listener.accept().expect("accept");
        let start = Instant::now();
        assert_eq!(client.read(&mut [0; 8]).expect("read"), 0);
        assert!(start.elapsed() >= POLL_TIME);
        assert!(client.is_connected());
    });
}
