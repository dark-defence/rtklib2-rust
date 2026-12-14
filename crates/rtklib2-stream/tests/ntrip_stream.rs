//! Loopback tests of the NTRIP client stream (`NtripClientStream`). The test caster is a
//! `TcpListener` on `127.0.0.1` port 0 that the test thread serves between the calls of
//! the client. No test talks to another host.
//!
//! The request texts come from the C `str2str` runs stored under `testdata/reference/`
//! (`str2str_ntrip_request_a.txt` to `_c.txt`, made as the section of `commands.txt`
//! says). The answer rules (`rspntrip_c`, `src/stream.c` lines 1679-1734) are read from
//! the C lines; no C run checks them.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use rtklib2_stream::ntrip::NtripClientStream;
use rtklib2_stream::path::{Direction, StreamPath, parse_stream};
use rtklib2_stream::stream::{ByteStream, StreamOptions, StreamState};

// This file serves the listener between client calls, so it needs no `accept_before`.
#[allow(dead_code)]
mod loopback;

use loopback::TIMEOUT;

/// Reconnect interval of the tests (start value, untested).
const RECONNECT: Duration = Duration::from_millis(50);
/// The agent text of C in the stored requests (`NTRIP_AGENT`, `src/stream.c` line 108).
const C_AGENT: &str = "RTKLIB/EX_2.5.1";

fn options(proxy: Option<String>) -> StreamOptions {
    let mut options = StreamOptions::default();
    options.reconnect = RECONNECT;
    options.proxy = proxy;
    options
}

fn client(text: &str, proxy: Option<String>) -> NtripClientStream {
    let (path, _) = parse_stream(text, Direction::Input).expect("path");
    let StreamPath::NtripClient(path) = path else {
        panic!("not an NTRIP client path: {text}");
    };
    NtripClientStream::new(&path, &options(proxy)).expect("client")
}

/// A client for `ntrip://127.0.0.1:<port>/<mountpoint>`.
fn local_client(listener: &TcpListener, mountpoint: &str) -> NtripClientStream {
    let port = listener.local_addr().expect("address").port();
    client(&format!("ntrip://127.0.0.1:{port}{mountpoint}"), None)
}

fn listener() -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.set_nonblocking(true).expect("non-blocking");
    listener
}

/// Reads up to and including the empty line that ends a request.
fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    stream.set_read_timeout(Some(TIMEOUT)).expect("timeout");
    let mut request = Vec::new();
    let mut byte = [0u8; 1];
    while !request.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).expect("request byte");
        request.push(byte[0]);
    }
    request
}

/// Calls `read` of the client until a connection comes to `listener`, as the client
/// connects inside its calls. Gives the connection and its request. Fails after
/// `TIMEOUT`.
fn serve(client: &mut NtripClientStream, listener: &TcpListener) -> (TcpStream, Vec<u8>) {
    let start = Instant::now();
    let mut buffer = [0u8; 64];
    loop {
        assert_eq!(client.read(&mut buffer).expect("read"), 0, "data too soon");
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).expect("blocking");
                let request = read_request(&mut stream);
                return (stream, request);
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                assert!(start.elapsed() < TIMEOUT, "no connection");
            }
            Err(error) => panic!("accept failed: {error}"),
        }
    }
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

/// The request of the stored C run with the agent text of the port (the one known
/// difference of the request).
fn with_port_agent(c_request: &[u8]) -> Vec<u8> {
    let text = String::from_utf8(c_request.to_vec()).expect("text");
    let port_agent = format!("rtklib2/{}", env!("CARGO_PKG_VERSION"));
    assert!(text.contains(C_AGENT));
    text.replace(C_AGENT, &port_agent).into_bytes()
}

#[test]
fn request_equals_c_str2str() {
    let cases = [
        // Run with user, password and mountpoint, no proxy.
        ("ntrip://user:pw@127.0.0.1:{port}/MOUNT", false, "a"),
        // Run through a proxy: the TCP connection goes to the proxy only.
        ("ntrip://user:pw@caster.invalid/MOUNT", true, "b"),
        // Run with no user and no mountpoint: the source table request.
        ("ntrip://127.0.0.1:{port}", false, "c"),
    ];
    for (text, use_proxy, run) in cases {
        let listener = listener();
        let port = listener.local_addr().expect("address").port();
        let proxy = use_proxy.then(|| format!("127.0.0.1:{port}"));
        let mut client = client(&text.replace("{port}", &port.to_string()), proxy);
        let (_stream, request) = serve(&mut client, &listener);
        let expected = with_port_agent(&stored(&format!("str2str_ntrip_request_{run}.txt")));
        assert_eq!(
            String::from_utf8_lossy(&request),
            String::from_utf8_lossy(&expected),
            "case {text}"
        );
    }
}
