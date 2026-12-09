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
use rtklib2_stream::ntrip::{NtripClient, NtripSettings, source_table};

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
        let (mut stream, _) = listener.accept().unwrap();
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
    assert_eq!(request, client_request("MOUNT", "user", "pw", &agent, None));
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
    assert!(matches!(
        result,
        Err(Error::NtripRefused(Refusal::Unauthorized))
    ));
    c.finish();
    // Source table for a mountpoint request.
    let c = caster(Box::new(|stream, wait| {
        stream
            .write_all(b"SOURCETABLE 200 OK\r\n\r\nENDSOURCETABLE\r\n")
            .unwrap();
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let result = NtripClient::connect(&settings(c.port, "MOUNT"), TIMEOUT);
    assert!(matches!(
        result,
        Err(Error::NtripRefused(Refusal::NoMountpoint))
    ));
    c.finish();
    // Answer of 32767 bytes with no status (KD-N1 of the message module).
    let c = caster(Box::new(|stream, wait| {
        let _ = stream.write_all(&vec![b'x'; 40_000]);
        let _ = wait.recv_timeout(TIMEOUT);
    }));
    let result = NtripClient::connect(&settings(c.port, "MOUNT"), TIMEOUT);
    assert!(matches!(result, Err(Error::NtripRefused(Refusal::TooLong))));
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
    assert!(matches!(
        NtripClient::connect(&settings, TIMEOUT),
        Err(Error::InvalidPort(text)) if text.is_empty()
    ));
    // A user and a password are no part of a proxy text (KD-NC4, KD-P8).
    settings.proxy = Some("user:pw@127.0.0.1:80".to_owned());
    assert!(matches!(
        NtripClient::connect(&settings, TIMEOUT),
        Err(Error::InvalidPathPart {
            part: "user and password",
            ..
        })
    ));
    for text in [
        "127.0.0.1:",
        "127.0.0.1:abc",
        "127.0.0.1:0",
        "127.0.0.1:70000",
    ] {
        settings.proxy = Some(text.to_owned());
        assert!(
            matches!(
                NtripClient::connect(&settings, TIMEOUT),
                Err(Error::InvalidPort(_))
            ),
            "{text}"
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
