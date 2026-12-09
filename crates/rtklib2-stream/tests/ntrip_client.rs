//! Loopback tests of the NTRIP 1.0 client (RR-36). The test caster is a thread with a
//! `TcpListener` on `127.0.0.1` port 0. No test talks to another host.
//!
//! Expected texts: the request texts are written here by hand from C `reqntrip_c`
//! (`src/stream.c:1611-1631`) for the case with no user. For the case with a user the
//! expected bytes come from `rtklib2_formats::ntrip::client_request` (RR-91, checked
//! there), and the one line `Authorization: Basic` is checked by hand: base64 of the
//! made-up credential `user:pw` is `dXNlcjpwdw==` (RFC 4648 encoding of the ASCII
//! text).

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rtklib2_formats::ntrip::{Refusal, client_request};
use rtklib2_stream::Error;
use rtklib2_stream::ntrip::{MAX_SOURCE_TABLE, NtripClient, NtripSettings, source_table};

const TIMEOUT: Duration = Duration::from_secs(10);
const SHORT_TIMEOUT: Duration = Duration::from_millis(400);
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A test caster: one connection, handled by `handler` in a thread.
struct Caster {
    port: u16,
    /// Dropping or sending lets the handler end (it waits on the receiver).
    release: mpsc::Sender<()>,
    thread: JoinHandle<Vec<u8>>,
}

/// What the handler gets: the stream and the receiver that tells "test is done".
type Handler = Box<dyn FnOnce(&mut TcpStream, &mpsc::Receiver<()>) + Send>;

fn caster(handler: Handler) -> Caster {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (release, wait) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let mut stream = accept_before(&listener);
        let request = read_request(&mut stream);
        handler(&mut stream, &wait);
        request
    });
    Caster {
        port,
        release,
        thread,
    }
}

/// Accepts one connection; panics when none comes in `TIMEOUT`, so that a client that
/// failed before it connected makes the test fail, not hang.
fn accept_before(listener: &TcpListener) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                // Some systems keep the flag of the listener on the new stream.
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                assert!(start.elapsed() < TIMEOUT, "no connection to the caster");
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(error) => panic!("accept failed: {error}"),
        }
    }
}

impl Caster {
    /// Lets the handler end and returns the request bytes.
    fn finish(self) -> Vec<u8> {
        let _ = self.release.send(());
        self.thread.join().unwrap()
    }
}

/// Reads up to and including the empty line that ends a request.
fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut request = Vec::new();
    let mut byte = [0u8; 1];
    while !request.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        request.push(byte[0]);
    }
    request
}

fn settings(port: u16, mountpoint: &str) -> NtripSettings {
    let mut settings = NtripSettings::new("127.0.0.1", mountpoint);
    settings.port = port;
    settings
}

/// Reads until `Err`; gives the bytes and the error. Fails the test after `limit`.
fn read_to_error(client: &mut NtripClient, limit: Duration) -> (Vec<u8>, Error) {
    let start = Instant::now();
    let mut data = Vec::new();
    let mut buffer = [0u8; 7];
    loop {
        match client.read(&mut buffer) {
            Ok(count) => data.extend_from_slice(&buffer[..count]),
            Err(error) => return (data, error),
        }
        assert!(start.elapsed() < limit, "no error after {data:?}");
    }
}

fn io_kind(error: &Error) -> ErrorKind {
    match error {
        Error::Io(error) => error.kind(),
        other => panic!("not an io error: {other:?}"),
    }
}

fn ntrip_request_no_user(mountpoint: &str, proxy_url: &str) -> Vec<u8> {
    format!(
        "GET {proxy_url}/{mountpoint} HTTP/1.0\r\nUser-Agent: NTRIP rtklib2/{VERSION}\r\n\
         Accept: */*\r\nConnection: close\r\n\r\n"
    )
    .into_bytes()
}

#[test]
fn ntrip_connect_request_without_user_and_data_order() {
    let caster = caster(Box::new(|stream, wait| {
        // The first data bytes come in the same write as the answer line.
        stream.write_all(b"ICY 200 OK\r\nabc").unwrap();
        stream.write_all(b"defghij").unwrap();
        stream.write_all(b"klm").unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut client = NtripClient::connect(&settings(caster.port, "MOUNT"), TIMEOUT).unwrap();
    let mut data = Vec::new();
    let mut buffer = [0u8; 4];
    let start = Instant::now();
    while data.len() < 13 {
        let count = client.read(&mut buffer).unwrap();
        data.extend_from_slice(&buffer[..count]);
        assert!(start.elapsed() < TIMEOUT);
    }
    assert_eq!(data, b"abcdefghijklm");
    assert_eq!(caster.finish(), ntrip_request_no_user("MOUNT", ""));
}

#[test]
fn ntrip_connect_request_with_user_and_write_all() {
    let (sent, received) = mpsc::channel();
    let caster = caster(Box::new(move |stream, wait| {
        stream.write_all(b"ICY 200 OK\r\n").unwrap();
        let mut gga = [0u8; 9];
        stream.read_exact(&mut gga).unwrap();
        sent.send(gga.to_vec()).unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut settings = settings(caster.port, "MOUNT");
    settings.user = "user".to_owned();
    settings.password = "pw".to_owned();
    let mut client = NtripClient::connect(&settings, TIMEOUT).unwrap();
    client.write_all(b"$GPGGA,1*").unwrap();
    assert_eq!(received.recv_timeout(TIMEOUT).unwrap(), b"$GPGGA,1*");
    let request = caster.finish();
    let agent = format!("rtklib2/{VERSION}");
    assert_eq!(
        request,
        client_request("MOUNT", "user", "pw", &agent, None).unwrap()
    );
    let text = String::from_utf8(request).unwrap();
    assert!(text.contains("\r\nAuthorization: Basic dXNlcjpwdw==\r\n"));
    // The agent line has the crate version, once.
    let line = format!("User-Agent: NTRIP rtklib2/{VERSION}\r\n");
    assert_eq!(text.matches(&line).count(), 1);
    assert_eq!(text.matches("NTRIP").count(), 1);
}

#[test]
fn ntrip_source_table_two_entries_and_empty_mountpoint_request() {
    let caster = caster(Box::new(|stream, wait| {
        stream
            .write_all(b"SOURCETABLE 200 OK\r\nServer: test\r\nContent-Type: text/plain\r\n\r\n")
            .unwrap();
        stream
            .write_all(b"CAS;test;2101;x\r\nSTR;MNT1;Id1;RTCM 3.2;1004(1);2;GPS;NET;DEU;50.00;8.00;1;0;gen;none;B;N;9600;misc\r\n")
            .unwrap();
        stream
            .write_all(b"STR;MNT2;Id2;RTCM 3.3;1005(1);2;GPS+GLO;NET;DEU;51.00;9.00;0;0;gen;none;N;N;4800;\r\nENDSOURCETABLE\r\n")
            .unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    // The mountpoint of the settings is not used for the table (KD-NC3).
    let entries = source_table(&settings(caster.port, "IGNORED"), TIMEOUT).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].mountpoint, "MNT1");
    assert_eq!(entries[1].mountpoint, "MNT2");
    let request = String::from_utf8(caster.finish()).unwrap();
    assert!(request.starts_with("GET / HTTP/1.0\r\n"), "{request}");
}

#[test]
fn ntrip_source_table_cut_by_close_is_an_error() {
    let caster = caster(Box::new(|stream, _| {
        stream
            .write_all(b"SOURCETABLE 200 OK\r\n\r\nSTR;MNT1;Id1;RTCM 3.2;1004(1);2;GPS;NET;DEU;50.00;8.00;1;0;gen;none;B;N;9600;misc\r\n")
            .unwrap();
    }));
    let result = source_table(&settings(caster.port, ""), TIMEOUT);
    assert!(matches!(result, Err(Error::SourceTable(_))), "{result:?}");
    caster.finish();
}

#[test]
fn ntrip_connect_refusals_are_typed() {
    // HTTP 401.
    let c = caster(Box::new(|stream, _| {
        stream
            .write_all(b"HTTP/1.0 401 Unauthorized\r\n\r\n")
            .unwrap();
    }));
    let result = NtripClient::connect(&settings(c.port, "MOUNT"), TIMEOUT);
    assert!(
        matches!(result, Err(Error::NtripRefused(Refusal::Unauthorized))),
        "{result:?}"
    );
    c.finish();
    // Source table for a mountpoint request.
    let c = caster(Box::new(|stream, wait| {
        stream
            .write_all(b"SOURCETABLE 200 OK\r\n\r\nENDSOURCETABLE\r\n")
            .unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let result = NtripClient::connect(&settings(c.port, "MOUNT"), TIMEOUT);
    assert!(
        matches!(result, Err(Error::NtripRefused(Refusal::NoMountpoint))),
        "{result:?}"
    );
    c.finish();
    // Answer of 32767 bytes with no status (KD-N1 of the message module).
    let c = caster(Box::new(|stream, wait| {
        let _ = stream.write_all(&vec![b'x'; 40_000]);
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let result = NtripClient::connect(&settings(c.port, "MOUNT"), TIMEOUT);
    assert!(
        matches!(result, Err(Error::NtripRefused(Refusal::TooLong))),
        "{result:?}"
    );
    c.finish();
}

#[test]
fn ntrip_connect_bad_password_then_close_is_eof_error() {
    let c = caster(Box::new(|stream, _| {
        stream.write_all(b"ERROR - Bad Password\r\n").unwrap();
    }));
    let error = NtripClient::connect(&settings(c.port, "MOUNT"), TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::UnexpectedEof, "{error:?}");
    assert!(error.to_string().contains("disconnected"), "{error}");
    c.finish();
}

#[test]
fn ntrip_connect_silent_caster_times_out() {
    let c = caster(Box::new(|_, wait| {
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let start = Instant::now();
    let error = NtripClient::connect(&settings(c.port, "MOUNT"), SHORT_TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::TimedOut, "{error:?}");
    assert!(start.elapsed() < TIMEOUT);
    c.finish();
    // A read timeout longer than `timeout` does not make the wait longer.
    let c = caster(Box::new(|_, wait| {
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut long_read = settings(c.port, "MOUNT");
    long_read.read_timeout = TIMEOUT;
    let start = Instant::now();
    let error = NtripClient::connect(&long_read, SHORT_TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::TimedOut, "{error:?}");
    assert!(start.elapsed() < SHORT_TIMEOUT + Duration::from_secs(1));
    c.finish();
}

#[test]
fn ntrip_read_no_data_is_ok_zero_and_close_is_eof_error() {
    let (go, wait_go) = mpsc::channel::<()>();
    let c = caster(Box::new(move |stream, _| {
        stream.write_all(b"ICY 200 OK\r\n").unwrap();
        // Hold the connection open and silent until the test has read Ok(0).
        let _ = wait_go.recv_timeout(TIMEOUT);
        stream.write_all(b"tail").unwrap();
    }));
    let mut settings = settings(c.port, "MOUNT");
    settings.read_timeout = Duration::from_millis(50);
    let mut client = NtripClient::connect(&settings, TIMEOUT).unwrap();
    let mut buffer = [0u8; 16];
    let start = Instant::now();
    assert_eq!(client.read(&mut buffer).unwrap(), 0);
    assert!(start.elapsed() < settings.read_timeout + Duration::from_secs(1));
    // An empty buffer gives Ok(0) too.
    assert_eq!(client.read(&mut []).unwrap(), 0);
    go.send(()).unwrap();
    let (data, error) = read_to_error(&mut client, TIMEOUT);
    assert_eq!(data, b"tail");
    assert_eq!(io_kind(&error), ErrorKind::UnexpectedEof);
    c.finish();
}

#[test]
fn ntrip_proxy_gets_full_url_in_request_line() {
    for (caster_port, url) in [
        (None, "http://caster.test:2101"),
        (Some(5000), "http://caster.test:5000"),
    ] {
        let proxy = caster(Box::new(|stream, wait| {
            stream.write_all(b"ICY 200 OK\r\n").unwrap();
            let _ = wait.recv_timeout(TIMEOUT);
        }));
        let mut settings = NtripSettings::new("caster.test", "MOUNT");
        if let Some(port) = caster_port {
            settings.port = port;
        }
        settings.proxy = Some(format!("127.0.0.1:{}", proxy.port));
        let _client = NtripClient::connect(&settings, TIMEOUT).unwrap();
        assert_eq!(proxy.finish(), ntrip_request_no_user("MOUNT", url));
    }
}

#[test]
fn ntrip_proxy_without_valid_port_is_typed_error() {
    let mut settings = NtripSettings::new("caster.test", "MOUNT");
    // No port: C "port error" (src/stream.c:1472-1476).
    settings.proxy = Some("127.0.0.1".to_owned());
    let result = NtripClient::connect(&settings, TIMEOUT);
    assert!(
        matches!(&result, Err(Error::InvalidPort(text)) if text.is_empty()),
        "{result:?}"
    );
    // A user and a password are no part of a proxy text (KD-NC4, KD-P8).
    settings.proxy = Some("user:pw@127.0.0.1:80".to_owned());
    let result = NtripClient::connect(&settings, TIMEOUT);
    assert!(
        matches!(
            result,
            Err(Error::InvalidPathPart {
                part: "user and password",
                ..
            })
        ),
        "{result:?}"
    );
    for text in [
        "127.0.0.1:",
        "127.0.0.1:abc",
        "127.0.0.1:0",
        "127.0.0.1:70000",
    ] {
        settings.proxy = Some(text.to_owned());
        let result = NtripClient::connect(&settings, TIMEOUT);
        assert!(
            matches!(result, Err(Error::InvalidPort(_))),
            "{text}: {result:?}"
        );
    }
}

#[test]
fn ntrip_no_password_in_debug_or_error_text() {
    // Made-up secret that is no real credential and not a base64 header value.
    let secret = ["sec", "ret", "-pw"].concat();
    let mut settings = NtripSettings::new("127.0.0.1", "MOUNT");
    settings.user = "user".to_owned();
    settings.password = secret.clone();
    let debug = format!("{settings:?}");
    assert!(!debug.contains(&secret), "{debug}");
    assert!(debug.contains("MOUNT"));
    // Error texts of a refused connection.
    let c = caster(Box::new(|stream, _| {
        stream
            .write_all(b"HTTP/1.0 401 Unauthorized\r\n\r\n")
            .unwrap();
    }));
    settings.port = c.port;
    let error = NtripClient::connect(&settings, TIMEOUT).unwrap_err();
    assert!(!format!("{error} {error:?}").contains(&secret));
    c.finish();
    // Debug of a connected client.
    let c = caster(Box::new(|stream, wait| {
        stream.write_all(b"ICY 200 OK\r\n").unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    settings.port = c.port;
    let client = NtripClient::connect(&settings, TIMEOUT).unwrap();
    assert!(!format!("{client:?}").contains(&secret));
    c.finish();
}

#[test]
fn ntrip_settings_defaults() {
    let settings = NtripSettings::new("host", "MNT");
    assert_eq!(settings.port, 2101);
    assert!(settings.user.is_empty() && settings.password.is_empty());
    assert!(settings.proxy.is_none());
    assert_eq!(settings.agent, format!("rtklib2/{VERSION}"));
    assert_eq!(settings.read_timeout, Duration::from_millis(50));
}

/// A block of table lines for a test caster. Send it again and again to reach
/// `MAX_SOURCE_TABLE` bytes.
fn table_filler_lines() -> Vec<u8> {
    // 64 KiB of lines that are no `ENDSOURCETABLE` line and no `STR` line.
    let mut block = Vec::new();
    while block.len() < 64 * 1024 {
        block.extend_from_slice(&[b'x'; 62]);
        block.extend_from_slice(b"\r\n");
    }
    block
}

#[test]
fn ntrip_connect_empty_mountpoint_hands_out_the_answer_from_the_first_byte() {
    let answer: &[u8] = b"SOURCETABLE 200 OK\r\nServer: x\r\n\r\nENDSOURCETABLE\r\n";
    let caster = caster(Box::new(move |stream, wait| {
        stream.write_all(answer).unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut client = NtripClient::connect(&settings(caster.port, ""), TIMEOUT).unwrap();
    let mut data = Vec::new();
    let mut buffer = [0u8; 16];
    let start = Instant::now();
    while data.len() < answer.len() {
        let count = client.read(&mut buffer).unwrap();
        data.extend_from_slice(&buffer[..count]);
        assert!(start.elapsed() < TIMEOUT, "{data:?}");
    }
    assert_eq!(data, answer);
    let request = String::from_utf8(caster.finish()).unwrap();
    assert!(request.starts_with("GET / HTTP/1.0\r\n"), "{request}");
}

#[test]
fn ntrip_read_hands_out_bytes_of_the_answer_packet_in_buffer_sized_parts() {
    let caster = caster(Box::new(|stream, wait| {
        stream
            .write_all(b"ICY 200 OK\r\n0123456789abcdefghij")
            .unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut client = NtripClient::connect(&settings(caster.port, "MOUNT"), TIMEOUT).unwrap();
    let mut buffer = [0u8; 7];
    let mut parts = Vec::new();
    for _ in 0..3 {
        let count = client.read(&mut buffer).unwrap();
        parts.push(buffer[..count].to_vec());
    }
    // The 20 bytes after the answer line, 7 at a time, none lost.
    assert_eq!(
        parts,
        [b"0123456".to_vec(), b"789abcd".to_vec(), b"efghij".to_vec()]
    );
    caster.finish();
}

#[test]
fn ntrip_source_table_longer_than_the_limit_is_invalid_data() {
    let caster = caster(Box::new(|stream, wait| {
        let _ = stream.write_all(b"SOURCETABLE 200 OK\r\n\r\n");
        let block = table_filler_lines();
        for _ in 0..(MAX_SOURCE_TABLE / block.len() + 2) {
            if stream.write_all(&block).is_err() {
                break;
            }
        }
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let error = source_table(&settings(caster.port, ""), TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::InvalidData, "{error:?}");
    caster.finish();
}

#[test]
fn ntrip_source_table_of_exactly_the_limit_is_invalid_data() {
    // Rule of the limit (own value, no C value): `MAX_SOURCE_TABLE` bytes since the
    // request, the answer line counted, no end line: `InvalidData`, not a parse error.
    let caster = caster(Box::new(|stream, _| {
        let status: &[u8] = b"SOURCETABLE 200 OK\r\n\r\n";
        stream.write_all(status).unwrap();
        let block = table_filler_lines();
        let mut left = MAX_SOURCE_TABLE - status.len();
        while left > 0 {
            let part = left.min(block.len());
            if stream.write_all(&block[..part]).is_err() {
                break;
            }
            left -= part;
        }
        // The handler returns: the caster closes the connection.
    }));
    let error = source_table(&settings(caster.port, ""), TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::InvalidData, "{error:?}");
    caster.finish();
}

#[test]
fn ntrip_source_table_silent_caster_times_out_with_a_long_read_timeout() {
    let caster = caster(Box::new(|stream, wait| {
        stream.write_all(b"SOURCETABLE 200 OK\r\n\r\n").unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut long_read = settings(caster.port, "");
    long_read.read_timeout = TIMEOUT;
    let start = Instant::now();
    let error = source_table(&long_read, SHORT_TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::TimedOut, "{error:?}");
    assert!(start.elapsed() < SHORT_TIMEOUT + Duration::from_secs(1));
    caster.finish();
}

#[test]
fn ntrip_timeout_too_large_for_the_clock_is_invalid_input() {
    // No caster: the check comes before any connection.
    let settings = NtripSettings::new("127.0.0.1", "MOUNT");
    let error = NtripClient::connect(&settings, Duration::MAX).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::InvalidInput, "{error:?}");
    let error = source_table(&settings, Duration::MAX).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::InvalidInput, "{error:?}");
}

#[test]
fn ntrip_client_can_move_to_a_thread() {
    fn assert_send<T: Send>() {}
    assert_send::<NtripClient>();
    assert_send::<NtripSettings>();
}

#[test]
fn ntrip_write_all_times_out_when_the_caster_reads_nothing() {
    let caster = caster(Box::new(|stream, wait| {
        stream.write_all(b"ICY 200 OK\r\n").unwrap();
        // Read nothing until the test is done.
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut client = NtripClient::connect(&settings(caster.port, "MOUNT"), SHORT_TIMEOUT).unwrap();
    // The zero bytes are not touched until a socket takes them.
    let bytes = vec![0u8; 64 * 1024 * 1024];
    let start = Instant::now();
    let error = client.write_all(&bytes).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::TimedOut, "{error:?}");
    assert!(
        start.elapsed() < SHORT_TIMEOUT + Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    caster.finish();
}

// KD-NC7: one deadline for the whole call. The caster reads slowly, so each socket
// write moves bytes; a timeout per write would not end the call before the caster
// stops reading at `TIMEOUT`.
#[test]
fn ntrip_write_all_has_one_deadline_for_the_whole_call() {
    const SLOW_STEP: Duration = Duration::from_millis(50);
    let caster = caster(Box::new(|stream, wait| {
        stream.write_all(b"ICY 200 OK\r\n").unwrap();
        stream.set_read_timeout(Some(SLOW_STEP)).unwrap();
        let start = Instant::now();
        let mut sink = [0u8; 4096];
        while start.elapsed() < TIMEOUT {
            // Take at most 4 KiB, drop the bytes, then rest. `Ok(0)`: client gone.
            match stream.read(&mut sink) {
                Ok(0) => break,
                Ok(_) => {}
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(_) => break,
            }
            match wait.recv_timeout(SLOW_STEP) {
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                _ => return,
            }
        }
        // Read nothing more, keep the socket open until the test is done.
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut client = NtripClient::connect(&settings(caster.port, "MOUNT"), SHORT_TIMEOUT).unwrap();
    // Zero pages: not touched until a socket takes them.
    let bytes = vec![0u8; 64 * 1024 * 1024];
    let start = Instant::now();
    let error = client.write_all(&bytes).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::TimedOut, "{error:?}");
    assert!(
        start.elapsed() < SHORT_TIMEOUT + Duration::from_secs(2),
        "{:?}",
        start.elapsed()
    );
    caster.finish();
}

#[test]
fn ntrip_request_field_with_a_line_end_opens_no_connection() {
    // A port that nobody listens on: a connect would give an io error, not this one.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let result = NtripClient::connect(&settings(port, "M\r\nX: 1"), TIMEOUT);
    assert!(matches!(result, Err(Error::NtripRequest(_))), "{result:?}");
    let error = result.unwrap_err();
    assert!(!error.to_string().contains("X: 1"), "{error}");
    let mut with_agent = settings(port, "M");
    with_agent.agent = "a\n".to_owned();
    let result = source_table(&with_agent, TIMEOUT);
    assert!(matches!(result, Err(Error::NtripRequest(_))), "{result:?}");
}

#[test]
fn ntrip_debug_of_settings_shows_only_the_host_part_of_the_proxy() {
    let secret = ["prox", "y-sec", "ret"].concat();
    let mut settings = NtripSettings::new("127.0.0.1", "MOUNT");
    settings.proxy = Some(format!("user:{secret}@127.0.0.1:3128"));
    let debug = format!("{settings:?}");
    assert!(!debug.contains(&secret), "{debug}");
    assert!(debug.contains("127.0.0.1:3128"), "{debug}");
    settings.proxy = Some("127.0.0.1:3128".to_owned());
    assert!(format!("{settings:?}").contains("127.0.0.1:3128"));
}
