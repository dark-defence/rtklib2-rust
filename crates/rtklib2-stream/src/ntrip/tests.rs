use super::*;
use std::cell::Cell;
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};

fn path(host: &str, mountpoint: &str) -> NtripPath {
    NtripPath {
        user: String::new(),
        password: String::new(),
        host: host.to_owned(),
        port: None,
        port_text: String::new(),
        mountpoint: mountpoint.to_owned(),
        extra: String::new(),
    }
}

fn with_proxy(proxy: &str) -> StreamOptions {
    StreamOptions {
        proxy: Some(proxy.to_owned()),
        ..StreamOptions::default()
    }
}

#[test]
fn bad_proxy_text_is_an_error_at_open() {
    // `addr:port` is needed (KD-NC4 of `crate::ntrip`); a user part is no part of
    // the text.
    for text in ["proxy.example", "proxy.example:0", "u:p@proxy.example:3128"] {
        let result = NtripClientStream::new(&path("caster.example", "MNT"), &with_proxy(text));
        assert!(result.is_err(), "{text}");
    }
}

// Known difference KD-N5 of the module documentation of `rtklib2_formats::ntrip`:
// rule of rtklib2.
#[test]
fn request_text_with_a_line_end_is_an_error_at_open() {
    let result = NtripClientStream::new(&path("caster.example", "A\r\nB"), &with_proxy(""));
    assert!(matches!(result, Err(Error::NtripRequest(_))));
}

#[test]
fn proxy_gives_the_full_url_with_the_default_port() {
    // RTKLIB-EX source, read: `http://`, the caster address, port 2101 if none.
    let options = with_proxy("127.0.0.1:3128");
    let stream = NtripClientStream::new(&path("caster.example", "MNT"), &options).unwrap();
    let text = String::from_utf8(stream.core.request).unwrap();
    assert!(text.starts_with("GET http://caster.example:2101/MNT HTTP/1.0\r\n"));
    assert_eq!(stream.core.tcp_host, "127.0.0.1");
}

#[test]
fn empty_proxy_text_is_no_proxy() {
    let stream = NtripClientStream::new(&path("caster.example", "MNT"), &with_proxy("")).unwrap();
    let text = String::from_utf8(stream.core.request).unwrap();
    assert!(text.starts_with("GET /MNT HTTP/1.0\r\n"));
    assert_eq!(stream.core.tcp_host, "caster.example");
}

#[test]
fn full_answer_buffer_ends_the_answer() {
    // The answer ends as `response overflow` here; RTKLIB-EX never reaches that text
    // (KD-NC9 of `crate::ntrip`). The buffer is set full by hand: the answer judge
    // ends a full answer first. The state `Waiting` at the end is known difference
    // KD-TC8 of `crate::tcp`: RTKLIB-EX has the state 0 after a disconnect until a
    // later call makes a socket.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut caster = path("127.0.0.1", "MNT");
    caster.port = Some(listener.local_addr().unwrap().port());
    let mut stream = NtripClientStream::new(&caster, &StreamOptions::default()).unwrap();
    let mut bytes = [0u8; 8];
    assert_eq!(stream.read(&mut bytes).unwrap(), 0);
    let accepted = (0..1000).find_map(|_| {
        listener.accept().ok().or_else(|| {
            std::thread::sleep(Duration::from_millis(10));
            None
        })
    });
    assert!(accepted.is_some(), "no connection");
    assert_eq!(stream.core.phase, Phase::Answer);
    stream.core.buffer = vec![b'x'; MAX_ANSWER];
    assert_eq!(stream.read(&mut bytes).unwrap(), 0);
    assert_eq!(stream.message().as_deref(), Some("response overflow"));
    assert!(stream.core.buffer.is_empty());
    assert_eq!(stream.core.phase, Phase::Request);
    assert_eq!(stream.state(), StreamState::Waiting);
}

#[test]
fn debug_text_has_no_request_and_no_password() {
    // A made-up password, put together so no whole secret stands in the source.
    let secret = ["sec", "ret", "-pw"].concat();
    let mut caster = path("caster.example", "MNT");
    caster.user = "user".to_owned();
    caster.password.clone_from(&secret);
    let stream = NtripClientStream::new(&caster, &StreamOptions::default()).unwrap();
    let coded = rtklib2_formats::ntrip::base64_encode(format!("user:{secret}").as_bytes());
    // The request holds the coded password, so the checks below can fail.
    assert!(String::from_utf8_lossy(&stream.core.request).contains(&coded));
    let request_list = format!("{:?}", stream.core.request);
    for text in [format!("{stream:?}"), format!("{stream:#?}")] {
        assert!(!text.contains(&request_list), "{text}");
        assert!(!text.contains(&secret), "{text}");
        assert!(!text.contains(&coded), "{text}");
        assert!(text.contains("caster.example"), "{text}");
    }
}

/// One arrival of a [`FakeReader`]: time after the start, and the read result
/// (bytes, `Ok` with no bytes for a close, or an error).
type Arrival = (Duration, std::io::Result<Vec<u8>>);

/// More reads or clock reads than any test makes: a loop that does not end fails the
/// test.
const READ_LIMIT: usize = MAX_SOURCE_TABLE / HANDSHAKE_READ_SIZE + 2;

/// A socket for the tests with its own clock, so no test depends on the speed of
/// the runner. A read gets the next arrival when it comes within the timeout (the
/// clock moves to it), else the clock moves by the whole timeout and the read
/// gives `WouldBlock`, as a silent socket does. Bytes that do not fit the buffer
/// stay for the next read. Records each timeout and each buffer size.
struct FakeReader {
    start: Instant,
    now: Instant,
    arrivals: VecDeque<Arrival>,
    timeout: Option<Duration>,
    timeouts: Vec<Duration>,
    reads: Vec<usize>,
    /// Calls of `now`: one per pass of a read loop, also a pass with no read.
    polls: Cell<usize>,
}

impl FakeReader {
    fn new(start: Instant, arrivals: Vec<Arrival>) -> FakeReader {
        FakeReader {
            start,
            now: start,
            arrivals: arrivals.into(),
            timeout: None,
            timeouts: Vec::new(),
            reads: Vec::new(),
            polls: Cell::new(0),
        }
    }
}

impl Read for FakeReader {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.reads.push(buffer.len());
        assert!(self.reads.len() <= READ_LIMIT, "the call does not end");
        let timeout = self.timeout.expect("a read with no timeout waits for ever");
        let wake = self.now + timeout;
        let due = self
            .arrivals
            .front()
            .is_some_and(|(after, _)| self.start + *after <= wake);
        if !due {
            self.now = wake;
            return Err(ErrorKind::WouldBlock.into());
        }
        let (after, result) = self.arrivals.pop_front().expect("an arrival is due");
        self.now = self.now.max(self.start + after);
        let mut bytes = result?;
        let count = bytes.len().min(buffer.len());
        buffer[..count].copy_from_slice(&bytes[..count]);
        if count < bytes.len() {
            let rest = bytes.split_off(count);
            self.arrivals.push_front((after, Ok(rest)));
        }
        Ok(count)
    }
}

impl TimedRead for FakeReader {
    fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
        self.timeout = Some(timeout);
        self.timeouts.push(timeout);
        Ok(())
    }

    fn now(&self) -> Instant {
        self.polls.set(self.polls.get() + 1);
        assert!(self.polls.get() <= READ_LIMIT, "the call does not end");
        self.now
    }
}

fn ms(count: u64) -> Duration {
    Duration::from_millis(count)
}

fn data(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    Ok(bytes.to_vec())
}

/// The kind and the text of an `Error::Io`; any other result fails the test.
fn io_error_of<T: std::fmt::Debug>(result: Result<T, Error>) -> (ErrorKind, String) {
    match result {
        Err(Error::Io(error)) => (error.kind(), error.to_string()),
        other => panic!("unexpected {other:?}"),
    }
}

/// Time of the whole call in the tests of the read loops.
const CALL_TIME: Duration = Duration::from_millis(100);

/// The answer line of a source table (the text of RTKLIB-EX). The tests of the table
/// read give it no header lines.
const TABLE_ANSWER: &[u8] = b"SOURCETABLE 200 OK\r\n";

// Rule of the `read_before` doc: no time left gives `TimedOut` with the given text,
// with no timeout set and no read; also for a deadline in the past.
#[test]
fn read_before_with_no_time_left_reads_nothing() {
    let start = Instant::now();
    for late in [ms(0), ms(5)] {
        let mut socket = FakeReader::new(start, Vec::from([(ms(0), data(b"x"))]));
        socket.now = start + late;
        let result = read_before(&mut socket, &mut [0u8; 8], start, "test text");
        assert_eq!(
            io_error_of(result),
            (ErrorKind::TimedOut, "test text".to_owned())
        );
        assert!(socket.timeouts.is_empty(), "{:?}", socket.timeouts);
        assert!(socket.reads.is_empty(), "{:?}", socket.reads);
    }
}

// Rule of the `read_before` doc: the read waits the time left to the deadline, at
// least `MIN_READ_TIMEOUT` (1 ms) when less than that is left.
#[test]
fn read_before_waits_the_time_left_and_at_least_1_ms() {
    let start = Instant::now();
    let cases = [
        (ms(40), ms(60)),
        (ms(99) + Duration::from_micros(600), ms(1)),
    ];
    for (now, expected) in cases {
        let mut socket = FakeReader::new(start, Vec::new());
        socket.now = start + now;
        let mut buffer = [0u8; 8];
        let count = read_before(&mut socket, &mut buffer, start + CALL_TIME, "test text");
        assert_eq!(count.unwrap(), 0);
        assert_eq!(socket.timeouts, [expected]);
    }
}

// Read contract of the module doc: data, a close by the caster as `UnexpectedEof`
// with the text `disconnected`, a socket timeout of either kind as `Ok(0)`, another
// error as that error.
#[test]
fn read_before_maps_read_results() {
    let start = Instant::now();
    let run = |result: std::io::Result<Vec<u8>>| {
        let mut socket = FakeReader::new(start, Vec::from([(ms(0), result)]));
        let mut buffer = [0u8; 8];
        let count = read_before(&mut socket, &mut buffer, start + CALL_TIME, "test text");
        (count, buffer)
    };
    let (count, buffer) = run(data(b"abc"));
    assert_eq!(count.unwrap(), 3);
    assert_eq!(&buffer[..3], b"abc");
    assert_eq!(
        io_error_of(run(data(b"")).0),
        (ErrorKind::UnexpectedEof, "disconnected".to_owned())
    );
    for kind in [ErrorKind::WouldBlock, ErrorKind::TimedOut] {
        assert_eq!(run(Err(kind.into())).0.unwrap(), 0, "{kind:?}");
    }
    let reset = run(Err(ErrorKind::ConnectionReset.into())).0;
    assert_eq!(io_error_of(reset).0, ErrorKind::ConnectionReset);
}

// One deadline for the whole wait for the answer (doc of `NtripClient::connect`).
// Parts of an answer that never completes come at 30, 60 and 90 ms. Each read waits
// the time left, and the call ends at the deadline. A fresh wait of the whole call
// time for each read would end at 190 ms.
// Checks known difference KD-NC1 of `rtklib2_stream::ntrip`: rule of rtklib2.
#[test]
fn answer_wait_has_one_deadline_for_all_reads() {
    let start = Instant::now();
    let parts = [
        (ms(30), data(b"IC")),
        (ms(60), data(b"Y 2")),
        (ms(90), data(b"00 ")),
    ];
    let mut socket = FakeReader::new(start, Vec::from(parts));
    let result = read_answer(&mut socket, true, start + CALL_TIME);
    assert_eq!(
        io_error_of(result),
        (ErrorKind::TimedOut, "no answer from the caster".to_owned())
    );
    assert_eq!(socket.timeouts, [ms(100), ms(70), ms(40), ms(10)]);
    assert_eq!(socket.now, start + CALL_TIME);
}

// One deadline for the answer and the whole table (doc of `source_table`): the
// answer took 40 ms of the call. Table lines come at 60 and 80 ms, and the line
// `ENDSOURCETABLE` never comes.
// Checks known difference KD-NC3 of `rtklib2_stream::ntrip`: rule of rtklib2.
#[test]
fn table_read_keeps_the_deadline_of_the_call() {
    let start = Instant::now();
    let lines = [(ms(60), data(b"STR;A\r\n")), (ms(80), data(b"STR;B\r\n"))];
    let mut socket = FakeReader::new(start, Vec::from(lines));
    socket.now = start + ms(40);
    let deadline = start + CALL_TIME;
    let mut received = TABLE_ANSWER.to_vec();
    let result = read_table(&mut socket, &mut received, TABLE_ANSWER.len(), deadline);
    assert_eq!(
        io_error_of(result),
        (ErrorKind::TimedOut, "no end of source table".to_owned())
    );
    assert_eq!(socket.timeouts, [ms(60), ms(40), ms(20)]);
    assert_eq!(socket.now, start + CALL_TIME);
    assert!(received.ends_with(b"STR;A\r\nSTR;B\r\n"));
}

// The read ends at the line `ENDSOURCETABLE` (the text of RTKLIB-EX), also when the
// line comes in two parts, and reads no more.
#[test]
fn table_read_ends_at_the_end_line_in_two_parts() {
    let start = Instant::now();
    let parts = [
        (ms(10), data(b"STR;A\r\nEND")),
        (ms(20), data(b"SOURCETABLE\r\n")),
    ];
    let mut socket = FakeReader::new(start, Vec::from(parts));
    let deadline = start + CALL_TIME;
    let mut received = TABLE_ANSWER.to_vec();
    read_table(&mut socket, &mut received, TABLE_ANSWER.len(), deadline).unwrap();
    assert_eq!(
        received,
        b"SOURCETABLE 200 OK\r\nSTR;A\r\nENDSOURCETABLE\r\n"
    );
    assert_eq!(socket.reads.len(), 2);
    assert_eq!(socket.timeouts, [ms(100), ms(90)]);
}

// Doc of `source_table`: answer, headers and table count toward `MAX_SOURCE_TABLE`.
// No end line at that limit gives `InvalidData`, with no read of EOF or extra bytes:
// known difference KD-NC3 of the module documentation of `crate::ntrip`, rule of
// rtklib2.
#[test]
fn table_read_stops_at_the_limit_and_reads_no_more() {
    let start = Instant::now();
    let deadline = start + CALL_TIME;
    let status = [TABLE_ANSWER, b"\r\n"].concat();
    let room = MAX_SOURCE_TABLE - status.len();
    let full_reads = room / HANDSHAKE_READ_SIZE;
    let final_room = room % HANDSHAKE_READ_SIZE;
    let mut filler = [b'x'; HANDSHAKE_READ_SIZE];
    filler[HANDSHAKE_READ_SIZE - 1] = b'\n';
    for over_limit in [false, true] {
        let mut arrivals = Vec::from([(ms(10), data(&status))]);
        arrivals.extend((0..full_reads).map(|_| (ms(10), data(&filler))));
        arrivals.push((
            ms(10),
            data(&filler[..final_room + usize::from(over_limit)]),
        ));
        if !over_limit {
            arrivals.push((ms(10), data(b"")));
        }
        let mut socket = FakeReader::new(start, arrivals);
        let (mut received, answer) = read_answer(&mut socket, false, deadline).unwrap();
        let Answer::SourceTable { header_len } = answer else {
            panic!("unexpected {answer:?}");
        };
        assert_eq!(header_len, TABLE_ANSWER.len());
        assert_eq!(received, status);
        let result = read_table(&mut socket, &mut received, header_len, deadline);
        assert_eq!(
            io_error_of(result),
            (
                ErrorKind::InvalidData,
                "source table is too long".to_owned()
            )
        );
        assert_eq!(received.len(), MAX_SOURCE_TABLE);
        assert_eq!(&received[..status.len()], status);
        assert!(
            received[status.len()..]
                .chunks(HANDSHAKE_READ_SIZE)
                .all(|part| part == &filler[..part.len()])
        );
        let mut expected_reads = vec![HANDSHAKE_READ_SIZE; full_reads + 1];
        expected_reads.push(final_room);
        assert_eq!(socket.reads, expected_reads);
        assert_eq!(socket.reads[1..].iter().sum::<usize>(), room);
        assert_eq!(socket.timeouts[0], CALL_TIME);
        assert_eq!(
            socket.timeouts[1..],
            vec![CALL_TIME - ms(10); full_reads + 1]
        );
        assert_eq!(socket.polls.get(), socket.reads.len());
        assert_eq!(socket.now, start + ms(10));
        assert_eq!(socket.arrivals.len(), 1);
        let (after, unread) = socket.arrivals.pop_front().unwrap();
        assert_eq!(after, ms(10));
        let expected_unread: &[u8] = if over_limit { b"x" } else { b"" };
        assert_eq!(unread.unwrap(), expected_unread);
    }
}

/// A client of a caster on loopback. The caster sends `answer` at once, `later`
/// after its pause, and keeps the connection until the sender is dropped.
fn loopback_client(
    answer: &'static [u8],
    later: Option<(Duration, &'static [u8])>,
    read_timeout: Duration,
) -> (NtripClient, std::sync::mpsc::Sender<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut settings = NtripSettings::new("127.0.0.1", "MOUNT");
    settings.port = listener.local_addr().unwrap().port();
    settings.read_timeout = read_timeout;
    let (keep, end) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        stream.write_all(answer).unwrap();
        if let Some((pause, bytes)) = later {
            std::thread::sleep(pause);
            stream.write_all(bytes).unwrap();
        }
        let _ = end.recv_timeout(LONG_WAIT);
    });
    let client = NtripClient::connect(&settings, LONG_WAIT).unwrap();
    (client, keep)
}

/// A wait that a test never has to reach.
const LONG_WAIT: Duration = Duration::from_secs(10);

// Rule of the `receive_now` doc: the connection that the handshake gives has no
// receive timeout, also when stream bytes came with the answer.
#[test]
fn ntrip_client_socket_has_no_read_timeout() {
    for answer in [&b"ICY 200 OK\r\n"[..], b"ICY 200 OK\r\ndata"] {
        let (client, _keep) = loopback_client(answer, None, ms(50));
        assert_eq!(client.stream.read_timeout().unwrap(), None);
    }
}

// Rule of the `read` doc: a silent open connection gives `Ok(0)` after the read
// timeout; data and a close that come during a long wait end the call long before
// that wait ends.
#[test]
fn ntrip_client_read_waits_the_read_timeout_in_total() {
    let wait = ms(100);
    let (mut client, _keep) = loopback_client(b"ICY 200 OK\r\n", None, wait);
    let start = Instant::now();
    assert_eq!(client.read(&mut [0; 8]).unwrap(), 0);
    assert!(start.elapsed() >= wait);

    let later = Some((ms(100), &b"late"[..]));
    let (mut client, keep) = loopback_client(b"ICY 200 OK\r\n", later, LONG_WAIT);
    let start = Instant::now();
    let mut buffer = [0; 8];
    let count = client.read(&mut buffer).unwrap();
    assert!(count > 0 && b"late".starts_with(&buffer[..count]));
    assert!(start.elapsed() < LONG_WAIT / 2, "{:?}", start.elapsed());
    let mut seen = count;
    while seen < 4 {
        seen += client.read(&mut buffer).unwrap();
    }
    drop(keep);
    let start = Instant::now();
    let (kind, text) = io_error_of(client.read(&mut buffer));
    assert_eq!(
        (kind, text.as_str()),
        (ErrorKind::UnexpectedEof, DISCONNECTED)
    );
    assert!(start.elapsed() < LONG_WAIT / 2, "{:?}", start.elapsed());
}
