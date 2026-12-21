//! Loopback tests of the NTRIP client stream (`NtripClientStream`), opened by
//! `open_stream` as `str2str` opens an input. The test caster is a `TcpListener` on
//! `127.0.0.1` port 0 that the test thread serves between the calls of the client. No
//! test talks to another host.
//!
//! The request texts come from the C `str2str` runs stored under `testdata/reference/`
//! (`str2str_ntrip_request_a.txt` to `_d.txt`, made as section 21 of `commands.txt`
//! says). The answer rules of RTKLIB-EX are read from its source; no C run checks them.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use rtklib2_stream::path::{Direction, StreamPath, parse_stream};
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState, open_stream};

#[allow(
    dead_code,
    reason = "this file serves the listener between client calls, so it needs no `accept_before`"
)]
mod loopback;

use loopback::{TIMEOUT, read_request, with_port_agent};

/// Reconnect interval of the tests (start value, untested).
const RECONNECT: Duration = Duration::from_millis(50);
/// A stream is active this long after data moved (RTKLIB-EX value).
const ACTIVE_WINDOW: Duration = Duration::from_millis(200);

fn options(proxy: Option<String>) -> StreamOptions {
    let mut options = StreamOptions::default();
    options.reconnect = RECONNECT;
    options.proxy = proxy;
    options
}

/// The client of a stream text, opened as `str2str` opens an input stream.
fn client(text: &str, proxy: Option<String>) -> Box<dyn ByteStream> {
    let (path, _) = parse_stream(text, Direction::Input).expect("path");
    assert!(
        matches!(path, StreamPath::NtripClient(_)),
        "not an NTRIP client path: {text}"
    );
    open_stream(&path, Direction::Input, &options(proxy)).expect("client")
}

/// A client for `ntrip://127.0.0.1:<port>/<mountpoint>`.
fn local_client(listener: &TcpListener, mountpoint: &str) -> Box<dyn ByteStream> {
    let port = listener.local_addr().expect("address").port();
    client(&format!("ntrip://127.0.0.1:{port}{mountpoint}"), None)
}

fn listener() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("non-blocking");
    listener
}

/// Calls `read` of the client until a connection comes to `listener`, as the client
/// connects inside its calls. Gives the connection and its request, or `None` when no
/// connection came in `TIMEOUT`.
fn try_serve(client: &mut dyn ByteStream, listener: &TcpListener) -> Option<(TcpStream, Vec<u8>)> {
    let start = Instant::now();
    let mut buffer = [0u8; 64];
    loop {
        assert_eq!(client.read(&mut buffer).expect("read"), 0, "data too soon");
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).expect("blocking");
                let request = read_request(&mut stream);
                return Some((stream, request));
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if start.elapsed() >= TIMEOUT {
                    return None;
                }
            }
            Err(error) => panic!("accept failed: {error}"),
        }
    }
}

/// [`try_serve`] for a connection that must come.
fn serve(client: &mut dyn ByteStream, listener: &TcpListener) -> (TcpStream, Vec<u8>) {
    try_serve(client, listener).expect("no connection")
}

/// Reads until `done` says so after a call; gives the bytes read. Fails after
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

fn stored(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference");
    std::fs::read(path.join(name)).expect("stored C request")
}

// The request is the stored request of RTKLIB-EX with one change: the agent text
// `rtklib2/<crate version>`, known difference KD-NC2 of the module documentation of
// `rtklib2_stream::ntrip`: rule of rtklib2.
#[test]
fn request_equals_c_str2str() {
    let cases = [
        // Run with user, password and mountpoint, no proxy.
        ("ntrip://user:pw@127.0.0.1:{port}/MOUNT", false, "a"),
        // Run through a proxy: the TCP connection goes to the proxy only.
        ("ntrip://user:pw@caster.invalid/MOUNT", true, "b"),
        // Run with no user and no mountpoint: the source table request.
        ("ntrip://127.0.0.1:{port}", false, "c"),
        // Through a proxy with the port text 02101, kept as typed in the URL.
        ("ntrip://user:pw@caster.invalid:02101/MOUNT", true, "d"),
    ];
    for (text, use_proxy, run) in cases {
        let listener = listener();
        let port = listener.local_addr().expect("address").port();
        let proxy = use_proxy.then(|| format!("127.0.0.1:{port}"));
        let mut client = client(&text.replace("{port}", &port.to_string()), proxy);
        // No connection or a cut request gives the bytes that came; the assert shows
        // them against the C text.
        let request = try_serve(client.as_mut(), &listener)
            .map(|(_, request)| request)
            .unwrap_or_default();
        let expected = with_port_agent(&stored(&format!("str2str_ntrip_request_{run}.txt")));
        assert_eq!(
            String::from_utf8_lossy(&request),
            String::from_utf8_lossy(&expected),
            "case {text}"
        );
    }
}

// The state `Waiting` right after the open is known difference KD-TC8 of the module
// documentation of `rtklib2_stream::tcp`: RTKLIB-EX has the state 0 until a later call
// makes a socket. Rule of rtklib2.
#[test]
fn ok_answer_gives_bytes_after_answer_and_message() {
    let listener = listener();
    let mut client = local_client(&listener, "/MOUNT");
    assert_eq!(client.state(), StreamState::Waiting);
    let (mut caster, _) = serve(client.as_mut(), &listener);
    // The answer and the first data bytes come in one write (RTKLIB-EX source, read).
    caster.write_all(b"ICY 200 OK\r\nabcdef").expect("write");
    // Taken before the data moves in the reads of `read_while`.
    let before = Instant::now();
    let data = read_while(client.as_mut(), |_, bytes| bytes.len() >= 6);
    assert_eq!(data, b"abcdef");
    assert_eq!(client.message().as_deref(), Some("127.0.0.1/MOUNT"));
    // Active up to 200 ms after the data (RTKLIB-EX rule); a runner that stalled
    // longer may see `Connected`.
    let state = client.state();
    let took = before.elapsed();
    if took <= ACTIVE_WINDOW {
        assert_eq!(state, StreamState::Active, "after {took:?}");
    } else {
        assert!(
            matches!(state, StreamState::Active | StreamState::Connected),
            "{state:?} after {took:?}"
        );
    }
    // Later data and a write to the caster.
    caster.write_all(b"xyz").expect("write");
    assert_eq!(
        read_while(client.as_mut(), |_, bytes| bytes.len() >= 3),
        b"xyz"
    );
    assert_eq!(client.write(b"$GPGGA").expect("write"), 6);
    let mut got = [0u8; 6];
    caster.read_exact(&mut got).expect("caster read");
    assert_eq!(&got, b"$GPGGA");
}

#[test]
fn answer_in_two_parts_waits_and_nothing_is_written_before_it() {
    let listener = listener();
    let mut client = local_client(&listener, "/MOUNT");
    let (mut caster, _) = serve(client.as_mut(), &listener);
    caster.write_all(b"ICY 20").expect("write");
    // Part of the answer: no data, no state change, and a write gives 0 bytes.
    let mut buffer = [0u8; 16];
    assert_eq!(client.read(&mut buffer).expect("read"), 0);
    assert_eq!(client.state(), StreamState::Waiting);
    assert_eq!(client.write(b"abc").expect("write"), 0);
    caster.write_all(b"0 OK\r\nq").expect("write");
    assert_eq!(
        read_while(client.as_mut(), |_, bytes| !bytes.is_empty()),
        b"q"
    );
}

#[test]
fn source_table_request_gives_whole_answer() {
    let listener = listener();
    let mut client = local_client(&listener, "");
    let (mut caster, _) = serve(client.as_mut(), &listener);
    let answer = b"SOURCETABLE 200 OK\r\nServer: test\r\n\r\nSTR;MOUNT\r\nENDSOURCETABLE\r\n";
    caster.write_all(answer).expect("write");
    // RTKLIB-EX keeps the whole answer in its buffer (source, read).
    let data = read_while(client.as_mut(), |_, bytes| bytes.len() >= answer.len());
    assert_eq!(data, answer);
    assert_eq!(client.message().as_deref(), Some("source table received"));
}

// The state `Waiting` after the answer line is known difference KD-TC8 of the module
// documentation of `rtklib2_stream::tcp`: RTKLIB-EX has the state 0 until a later call
// makes a socket. Rule of rtklib2.
#[test]
fn http_answer_gives_status_line() {
    for line in ["HTTP/1.1 401 Unauthorized", "HTTP/1.0 404 Not Found"] {
        let listener = listener();
        let mut client = local_client(&listener, "/MOUNT");
        let (mut caster, _) = serve(client.as_mut(), &listener);
        // Message of RTKLIB-EX: the text from `HTTP` to the first CR (source, read).
        caster
            .write_all(format!("{line}\r\nServer: x\r\n\r\n").as_bytes())
            .expect("write");
        read_while(client.as_mut(), |client, _| {
            client.message().as_deref() == Some(line)
        });
        assert_eq!(client.state(), StreamState::Waiting, "{line}");
    }
}

// The state `Waiting` after the disconnect is known difference KD-TC8 of the module
// documentation of `rtklib2_stream::tcp`: RTKLIB-EX has the state 0 until a later call
// makes a socket. Rule of rtklib2.
#[test]
fn answer_overflow_disconnects() {
    let listener = listener();
    let mut client = local_client(&listener, "/MOUNT");
    let (mut caster, _) = serve(client.as_mut(), &listener);
    // 32767 bytes of no known answer give the text of RTKLIB-EX (RTKLIB-EX itself never
    // gets there, KD-NC9 of `rtklib2_stream::ntrip`; the limit is 32767, source read).
    caster.write_all(&[b'x'; 32_767]).expect("write");
    read_while(client.as_mut(), |client, _| {
        client.message().as_deref() == Some("response overflow")
    });
    assert_eq!(client.state(), StreamState::Waiting);
}

// The state `Waiting` after the answer is known difference KD-TC8 of the module
// documentation of `rtklib2_stream::tcp`: RTKLIB-EX has the state 0 until a later call
// makes a socket. Rule of rtklib2.
#[test]
fn source_table_with_mountpoint_reconnects() {
    let listener = listener();
    let mut client = local_client(&listener, "/MOUNT");
    let (mut first, request) = serve(client.as_mut(), &listener);
    // A source table for a request with a mountpoint (RTKLIB-EX source, read).
    first
        .write_all(b"SOURCETABLE 200 OK\r\n\r\nENDSOURCETABLE\r\n")
        .expect("write");
    read_while(client.as_mut(), |client, _| {
        client.message().as_deref() == Some("no mountp. reconnect...")
    });
    assert_eq!(client.state(), StreamState::Waiting);
    // The client connects again and sends the request again.
    let (_second, again) = serve(client.as_mut(), &listener);
    assert_eq!(again, request);
}

// The state `Waiting` after the disconnect is known difference KD-NC8 of the module
// documentation of `rtklib2_stream::ntrip`: RTKLIB-EX keeps the state 2 until the next
// read or write call, where it sets 0. Rule of rtklib2.
#[test]
fn closed_connection_sends_request_again() {
    let listener = listener();
    let mut client = local_client(&listener, "/MOUNT");
    let (mut first, request) = serve(client.as_mut(), &listener);
    first.write_all(b"ICY 200 OK\r\nab").expect("write");
    read_while(client.as_mut(), |_, bytes| bytes.len() >= 2);
    drop(first);
    // A close shows as message and state, never as an error (RTKLIB-EX source, read).
    read_while(client.as_mut(), |client, _| {
        client.message().as_deref() == Some("disconnected")
    });
    assert_eq!(client.state(), StreamState::Waiting);
    let (mut second, again) = serve(client.as_mut(), &listener);
    assert_eq!(again, request);
    second.write_all(b"ICY 200 OK\r\ncd").expect("write");
    assert_eq!(
        read_while(client.as_mut(), |_, bytes| bytes.len() >= 2),
        b"cd"
    );
    assert_eq!(client.message().as_deref(), Some("127.0.0.1/MOUNT"));
}
