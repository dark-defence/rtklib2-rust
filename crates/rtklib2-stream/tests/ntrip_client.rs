//! Loopback tests of the NTRIP 1.0 client. The test caster is a thread with a
//! `TcpListener` on `127.0.0.1` port 0. No test talks to another host.
//!
//! Expected texts: the request texts are written here by hand from the client
//! request of RTKLIB-EX (source, read) for the case with no user, except the agent
//! text `rtklib2/<crate version>` (KD-NC2 of `rtklib2_stream::ntrip`). For the case
//! with a user the expected bytes come from `rtklib2_formats::ntrip::client_request`
//! (checked there), and the one line `Authorization: Basic` is checked by hand:
//! base64 of the made-up credential `user:pw` is `dXNlcjpwdw==` (RFC 4648 encoding
//! of the ASCII text).

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rtklib2_formats::ntrip::{Refusal, client_request};
use rtklib2_stream::Error;
use rtklib2_stream::ntrip::{NtripClient, NtripSettings, SourceTableEntry, source_table};
use rtklib2_stream::path::{Direction, StreamPath, parse_stream};

#[allow(dead_code, reason = "this file uses only the tolerant accept")]
mod loopback;

use loopback::{TIMEOUT, repeat_connect, try_accept_before};

/// Timeout of a call that must end early. A stalled runner may not even connect
/// in it.
const SHORT_TIMEOUT: Duration = Duration::from_millis(400);
/// Upper bound of a call that must end early (by `SHORT_TIMEOUT` or a short read
/// timeout): the hold of the test caster, not a small margin, because a loaded runner
/// can stop a test for seconds (more than 6 s was seen). A call that waits until the
/// caster gives up still fails: it ends after this bound, or with what the caster
/// sends at that time (more data or the close) in place of the expected result.
const EARLY_END: Duration = TIMEOUT;
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A test caster: one connection, handled by `handler` in a thread.
struct Caster {
    port: u16,
    /// Dropping or sending lets the handler end (it waits on the receiver).
    release: mpsc::Sender<()>,
    thread: JoinHandle<Option<Vec<u8>>>,
    /// A second handle of the listener: the port stays bound until the caster is
    /// dropped, also after its thread has ended.
    _bound: TcpListener,
}

/// What the handler gets: the stream and the receiver that tells "test is done".
type Handler = Box<dyn FnOnce(&mut TcpStream, &mpsc::Receiver<()>) + Send>;

fn caster(handler: Handler) -> Caster {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let bound = listener.try_clone().unwrap();
    let (release, wait) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let mut stream = try_accept_before(&listener)?;
        let request = read_request(&mut stream)?;
        handler(&mut stream, &wait);
        Some(request)
    });
    Caster {
        port,
        release,
        thread,
        _bound: bound,
    }
}

impl Caster {
    /// Lets the handler end and returns the request bytes. Fails the test when no
    /// whole request came.
    fn finish(self) -> Vec<u8> {
        let _ = self.release.send(());
        self.thread
            .join()
            .unwrap()
            .expect("the test caster got no whole request")
    }

    /// [`Caster::finish`] for a test whose client gives up with a timeout. On a
    /// stalled runner the client may give up before it connects or before its
    /// request is whole, so the caster may have no request. A connection of its own
    /// wakes a caster that still waits in accept. Gives the request, or `None`.
    fn finish_after_timeout(self) -> Option<Vec<u8>> {
        // Made and closed at once. After the thread has ended it waits in the
        // queue of `_bound`: the port stays bound, so no other test can have it.
        let _ = tcp_connect(self.port);
        let _ = self.release.send(());
        self.thread.join().unwrap()
    }
}

/// Reads up to and including the empty line that ends a request. `None` when the
/// connection ends, fails or is silent for `TIMEOUT` first.
fn read_request(stream: &mut TcpStream) -> Option<Vec<u8>> {
    stream.set_read_timeout(Some(TIMEOUT)).unwrap();
    let mut request = Vec::new();
    let mut byte = [0u8; 1];
    while !request.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        request.push(byte[0]);
    }
    Some(request)
}

fn settings(port: u16, mountpoint: &str) -> NtripSettings {
    let mut settings = NtripSettings::new("127.0.0.1", mountpoint);
    settings.port = port;
    settings
}

/// `NtripClient::connect`, repeated as [`repeat_connect`] says.
fn connect(settings: &NtripSettings, timeout: Duration) -> Result<NtripClient, Error> {
    repeat_connect(|| NtripClient::connect(settings, timeout))
}

/// `source_table`, repeated as [`repeat_connect`] says.
fn table(settings: &NtripSettings, timeout: Duration) -> Result<Vec<SourceTableEntry>, Error> {
    repeat_connect(|| source_table(settings, timeout))
}

/// A connect to a test caster, repeated as [`repeat_connect`] says.
fn tcp_connect(port: u16) -> std::io::Result<TcpStream> {
    repeat_connect(|| TcpStream::connect(("127.0.0.1", port)))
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

// The agent text `rtklib2/<crate version>` is known difference KD-NC2 of the module
// documentation of `rtklib2_stream::ntrip`: rule of rtklib2. The other request bytes
// and the order of the data are those of RTKLIB-EX (source, read).
#[test]
fn ntrip_connect_request_without_user_and_data_order() {
    let caster = caster(Box::new(|stream, wait| {
        // The first data bytes come in the same write as the answer line.
        stream.write_all(b"ICY 200 OK\r\nabc").unwrap();
        stream.write_all(b"defghij").unwrap();
        stream.write_all(b"klm").unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut client = connect(&settings(caster.port, "MOUNT"), TIMEOUT).unwrap();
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

// The agent text `rtklib2/<crate version>` is known difference KD-NC2 of the module
// documentation of `rtklib2_stream::ntrip`: rule of rtklib2.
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
    let (path, _) = parse_stream(
        &format!("ntrip://user:pw@127.0.0.1:{}/MOUNT", caster.port),
        Direction::Input,
    )
    .unwrap();
    let StreamPath::NtripClient(path) = path else {
        panic!("NTRIP client path expected");
    };
    let mut settings = NtripSettings::new(path.host, path.mountpoint);
    settings.port = path.port.expect("explicit caster port");
    settings.user = path.user;
    settings.password = path.password;
    let mut client = connect(&settings, TIMEOUT).unwrap();
    client.write_all(b"$GPGGA,1*").unwrap();
    assert_eq!(received.recv_timeout(TIMEOUT).unwrap(), b"$GPGGA,1*");
    let request = caster.finish();
    let agent = format!("rtklib2/{VERSION}");
    assert_eq!(
        request,
        client_request(
            &settings.mountpoint,
            &settings.user,
            &settings.password,
            &agent,
            None,
        )
        .unwrap()
    );
    let text = String::from_utf8(request).unwrap();
    assert!(text.starts_with("GET /MOUNT HTTP/1.0\r\n"));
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
        stream.write_all(&table_filler_lines()).unwrap();
        stream
            .write_all(b"CAS;test;2101;x\r\nSTR;MNT1;Id1;RTCM 3.2;1004(1);2;GPS;NET;DEU;50.00;8.00;1;0;gen;none;B;N;9600;misc\r\n")
            .unwrap();
        stream
            .write_all(b"STR;MNT2;Id2;RTCM 3.3;1005(1);2;GPS+GLO;NET;DEU;51.00;9.00;0;0;gen;none;N;N;4800;\r\nENDSOURCETABLE\r\n")
            .unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    // The mountpoint of the settings is not used for the table (KD-NC3 of
    // `rtklib2_stream::ntrip`).
    let entries = table(&settings(caster.port, "IGNORED"), TIMEOUT).unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].mountpoint, "MNT1");
    assert_eq!(entries[1].mountpoint, "MNT2");
    let request = String::from_utf8(caster.finish()).unwrap();
    assert!(request.starts_with("GET / HTTP/1.0\r\n"), "{request}");
}

// Known difference KD-NC3 of the module documentation of `rtklib2_stream::ntrip`: a
// close before the line `ENDSOURCETABLE` is an error. This is the rule of rtklib2.
#[test]
fn ntrip_source_table_cut_by_close_is_an_error() {
    let caster = caster(Box::new(|stream, _| {
        stream
            .write_all(b"SOURCETABLE 200 OK\r\n\r\nSTR;MNT1;Id1;RTCM 3.2;1004(1);2;GPS;NET;DEU;50.00;8.00;1;0;gen;none;B;N;9600;misc\r\n")
            .unwrap();
    }));
    let result = table(&settings(caster.port, ""), TIMEOUT);
    assert!(matches!(result, Err(Error::SourceTable(_))), "{result:?}");
    caster.finish();
}

// Checks known difference KD-NC1 of `rtklib2_stream::ntrip`: a refusal is a typed
// error. This is the rule of rtklib2.
#[test]
fn ntrip_connect_refusals_are_typed() {
    // HTTP 401.
    let c = caster(Box::new(|stream, _| {
        stream
            .write_all(b"HTTP/1.0 401 Unauthorized\r\n\r\n")
            .unwrap();
    }));
    let result = connect(&settings(c.port, "MOUNT"), TIMEOUT);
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
    let result = connect(&settings(c.port, "MOUNT"), TIMEOUT);
    assert!(
        matches!(result, Err(Error::NtripRefused(Refusal::NoMountpoint))),
        "{result:?}"
    );
    c.finish();
    // Answer of 32767 bytes with no status (KD-N1 of `rtklib2_formats::ntrip`).
    let c = caster(Box::new(|stream, wait| {
        let _ = stream.write_all(&vec![b'x'; 40_000]);
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let result = connect(&settings(c.port, "MOUNT"), TIMEOUT);
    assert!(
        matches!(result, Err(Error::NtripRefused(Refusal::TooLong))),
        "{result:?}"
    );
    c.finish();
}

// Checks known difference KD-NC1 of `rtklib2_stream::ntrip`: the text `ERROR - Bad
// Password` is no answer, and when the caster closes, the call gives `Err` of kind
// `UnexpectedEof`. This is the rule of rtklib2.
#[test]
fn ntrip_connect_bad_password_then_close_is_eof_error() {
    let c = caster(Box::new(|stream, _| {
        stream.write_all(b"ERROR - Bad Password\r\n").unwrap();
    }));
    let error = connect(&settings(c.port, "MOUNT"), TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::UnexpectedEof, "{error:?}");
    assert!(error.to_string().contains("disconnected"), "{error}");
    c.finish();
}

// Known difference KD-NC1 of the module documentation of `rtklib2_stream::ntrip`: the
// error `TimedOut` is the rule of rtklib2.
#[test]
fn ntrip_connect_silent_caster_times_out() {
    let c = caster(Box::new(|_, wait| {
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let start = Instant::now();
    let error = NtripClient::connect(&settings(c.port, "MOUNT"), SHORT_TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::TimedOut, "{error:?}");
    assert!(start.elapsed() < EARLY_END);
    c.finish_after_timeout();
    // A read timeout longer than `timeout` does not make the wait longer.
    let c = caster(Box::new(|_, wait| {
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut long_read = settings(c.port, "MOUNT");
    // Longer than the hold of the caster: a client that waits for it gets the close.
    long_read.read_timeout = TIMEOUT * 2;
    let start = Instant::now();
    let error = NtripClient::connect(&long_read, SHORT_TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::TimedOut, "{error:?}");
    assert!(start.elapsed() < EARLY_END);
    c.finish_after_timeout();
}

// A zero `timeout` gives `TimedOut` before any connect (the time left is checked
// first, `connect_first`). The caster gets no request, and its tolerant end gives
// `None` and does not fail the test. Known difference KD-NC1 of the module
// documentation of `rtklib2_stream::ntrip`: rule of rtklib2.
#[test]
fn ntrip_connect_zero_timeout_times_out_before_a_connection() {
    let c = caster(Box::new(|_, wait| {
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let error = NtripClient::connect(&settings(c.port, "MOUNT"), Duration::ZERO).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::TimedOut, "{error:?}");
    assert_eq!(c.finish_after_timeout(), None);
}

// The port of a caster stays bound after its thread has ended, so the wake
// connection of `finish_after_timeout` never reaches a listener of another test that
// got the same port: a connection to the port still works. A freed port refuses it.
#[test]
fn ntrip_test_caster_keeps_its_port_after_its_thread_ended() {
    let c = caster(Box::new(|_, _| {}));
    // A client that closes before its request is whole ends the caster thread.
    drop(tcp_connect(c.port).unwrap());
    let start = Instant::now();
    while !c.thread.is_finished() {
        assert!(start.elapsed() < TIMEOUT, "the caster thread did not end");
        std::thread::sleep(Duration::from_millis(2));
    }
    tcp_connect(c.port).expect("the port of the caster is free");
    assert_eq!(c.finish_after_timeout(), None);
}

// The error of kind `UnexpectedEof` after a close is the read contract of
// `rtklib2_stream::ntrip` for this one-connection client; RTKLIB-EX gives 0 bytes and
// connects again.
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
    let mut client = connect(&settings, TIMEOUT).unwrap();
    let mut buffer = [0u8; 16];
    let start = Instant::now();
    assert_eq!(client.read(&mut buffer).unwrap(), 0);
    assert!(start.elapsed() < EARLY_END);
    // An empty buffer gives Ok(0) too.
    assert_eq!(client.read(&mut []).unwrap(), 0);
    go.send(()).unwrap();
    let (data, error) = read_to_error(&mut client, TIMEOUT);
    assert_eq!(data, b"tail");
    assert_eq!(io_kind(&error), ErrorKind::UnexpectedEof);
    c.finish();
}

// The request line holds the full URL of the caster, as RTKLIB-EX writes it for a
// proxy. The agent text `rtklib2/<crate version>` is known difference KD-NC2 of
// `rtklib2_stream::ntrip`: rule of rtklib2.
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
        let _client = connect(&settings, TIMEOUT).unwrap();
        assert_eq!(proxy.finish(), ntrip_request_no_user("MOUNT", url));
    }
}

#[test]
fn ntrip_proxy_without_valid_port_is_typed_error() {
    let mut settings = NtripSettings::new("caster.test", "MOUNT");
    // No port: the "port error" of RTKLIB-EX (source, read).
    settings.proxy = Some("127.0.0.1".to_owned());
    let result = NtripClient::connect(&settings, TIMEOUT);
    assert!(
        matches!(&result, Err(Error::InvalidPort(text)) if text.is_empty()),
        "{result:?}"
    );
    // A user and a password are no part of a proxy text (KD-NC4 of
    // `rtklib2_stream::ntrip`, KD-P8 of `rtklib2_stream::path`).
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
    let client = connect(&settings, TIMEOUT).unwrap();
    assert!(!format!("{client:?}").contains(&secret));
    c.finish();
}

// The default agent text `rtklib2/<crate version>` is known difference KD-NC2 of the
// module documentation of `rtklib2_stream::ntrip`: rule of rtklib2. The other
// defaults follow the documentation of `NtripSettings`.
#[test]
fn ntrip_settings_defaults() {
    let settings = NtripSettings::new("host", "MNT");
    assert_eq!(settings.port, 2101);
    assert!(settings.user.is_empty() && settings.password.is_empty());
    assert!(settings.proxy.is_none());
    assert_eq!(settings.agent, format!("rtklib2/{VERSION}"));
    assert_eq!(settings.read_timeout, Duration::from_millis(50));
}

/// Table lines for public source-table test, forcing reads beyond answer buffer.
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
    let mut client = connect(&settings(caster.port, ""), TIMEOUT).unwrap();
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
    let mut client = connect(&settings(caster.port, "MOUNT"), TIMEOUT).unwrap();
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

// Known differences KD-NC1 and KD-NC3 of the module documentation of
// `rtklib2_stream::ntrip`: the error `TimedOut` is the rule of rtklib2.
#[test]
fn ntrip_source_table_silent_caster_times_out_with_a_long_read_timeout() {
    let caster = caster(Box::new(|stream, wait| {
        // The client may have given up already.
        let _ = stream.write_all(b"SOURCETABLE 200 OK\r\n\r\n");
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let mut long_read = settings(caster.port, "");
    // Longer than the hold of the caster: a client that waits for it gets the close.
    long_read.read_timeout = TIMEOUT * 2;
    let start = Instant::now();
    let error = source_table(&long_read, SHORT_TIMEOUT).unwrap_err();
    assert_eq!(io_kind(&error), ErrorKind::TimedOut, "{error:?}");
    assert!(start.elapsed() < EARLY_END);
    caster.finish_after_timeout();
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

// KD-NC7: the call ends in time. On Unix the socket buffers fill and the call gives
// `TimedOut`. Windows may take the whole block for sending at once (seen in CI: `Ok`
// for 64 MiB with no wait), so there `Ok` is right too. The rule "one deadline for
// the whole call" is held by the unit tests of `write_before`. A connect that times
// out (the whole handshake in 400 ms, which a stalled runner may miss) proves nothing
// about the write, so that run is made again, for at most `TIMEOUT` in all: a loaded
// runner can be slow for seconds.
#[test]
fn ntrip_write_all_times_out_when_the_caster_reads_nothing() {
    let begin = Instant::now();
    let mut stalls = 0;
    while begin.elapsed() < TIMEOUT {
        let caster = caster(Box::new(|stream, wait| {
            // The client may have given up already.
            let _ = stream.write_all(b"ICY 200 OK\r\n");
            // Read nothing until the test is done.
            let _ = wait.recv_timeout(TIMEOUT);
        }));
        let settings = settings(caster.port, "MOUNT");
        let mut client = match connect(&settings, SHORT_TIMEOUT) {
            Ok(client) => client,
            Err(Error::Io(error)) if error.kind() == ErrorKind::TimedOut => {
                stalls += 1;
                caster.finish_after_timeout();
                continue;
            }
            Err(error) => panic!("connect: {error:?}"),
        };
        // The zero bytes are not touched until a socket takes them.
        let bytes = vec![0u8; 64 * 1024 * 1024];
        let start = Instant::now();
        let result = client.write_all(&bytes);
        let elapsed = start.elapsed();
        match &result {
            Err(error) => assert_eq!(io_kind(error), ErrorKind::TimedOut, "{error:?}"),
            // Windows may take the whole block for sending at once (seen in CI).
            Ok(()) if cfg!(not(unix)) => {}
            Ok(()) => panic!("Ok on Unix: the socket took 64 MiB"),
        }
        assert!(elapsed < EARLY_END, "{elapsed:?}");
        caster.finish();
        return;
    }
    let took = begin.elapsed();
    panic!("every connect timed out: {stalls} runs in {took:?}");
}

// Known difference KD-N5 of the module documentation of `rtklib2_formats::ntrip`:
// rule of rtklib2.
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
