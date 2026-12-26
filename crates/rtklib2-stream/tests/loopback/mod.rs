//! Helpers of the loopback tests that more than one test file uses. The test peers are
//! threads with a `TcpListener` on `127.0.0.1` port 0. No test talks to another host.

use std::fmt::Display;
use std::io::{ErrorKind, Read};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// Longest time a test waits for a connection or a message (start value, untested).
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// Windows system error of Winsock `WSAENOBUFS`: no buffer space, or a full queue.
/// A loopback connect on a Windows test runner can end with it now and then. Other
/// systems do not give this number.
#[allow(dead_code, reason = "not every test file connects by itself")]
pub const NO_BUFFER_SPACE: i32 = 10055;

/// Wait between two tries of a connect (start value, untested).
const REPEAT_PAUSE: Duration = Duration::from_millis(50);

/// An error that may hold the number of a system error.
pub trait SystemError: Display {
    fn system_error(&self) -> Option<i32>;
}

impl SystemError for std::io::Error {
    fn system_error(&self) -> Option<i32> {
        self.raw_os_error()
    }
}

impl SystemError for rtklib2_stream::Error {
    fn system_error(&self) -> Option<i32> {
        match self {
            rtklib2_stream::Error::Io(error) => error.raw_os_error(),
            _ => None,
        }
    }
}

/// Runs `connect` and runs it again while it ends with [`NO_BUFFER_SPACE`]. No new try
/// starts after `TIMEOUT`; the last one can take its own time limit more. See
/// [`repeat_within`].
#[allow(dead_code, reason = "not every test file connects by itself")]
pub fn repeat_connect<T, E: SystemError>(connect: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    repeat_within(TIMEOUT, connect)
}

/// Runs `connect` again, after a short wait, while it ends with [`NO_BUFFER_SPACE`]
/// and `limit` is not over. Prints one line for each repeat, also when the test
/// passes. Gives every other result to the caller at once, and at the end of `limit`
/// the last error.
///
/// A test peer takes one connection. When the error comes after the peer took it,
/// the next try gets no answer: it ends by its own time limit, and a test that
/// wants an answer fails.
#[allow(dead_code, reason = "not every test file connects by itself")]
pub fn repeat_within<T, E: SystemError>(
    limit: Duration,
    mut connect: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    use std::io::Write;
    let start = Instant::now();
    let mut repeats = 0;
    loop {
        match connect() {
            Err(error)
                if error.system_error() == Some(NO_BUFFER_SPACE) && start.elapsed() < limit =>
            {
                repeats += 1;
                // Not `eprintln!`: its text is hidden when the test passes.
                let _ = writeln!(std::io::stderr(), "connect repeated, {repeats}: {error}");
                std::thread::sleep(REPEAT_PAUSE);
            }
            result => return result,
        }
    }
}

/// Accepts one connection; panics when none comes in `TIMEOUT`, so that a client that
/// failed before it connected makes the test fail, not hang.
pub fn accept_before(listener: &TcpListener) -> TcpStream {
    try_accept_before(listener).expect("no connection to the test listener")
}

/// Accepts one connection, or gives `None` when none comes in `TIMEOUT`: for a test
/// whose client may give up before it connects (a short timeout on a stalled runner).
pub fn try_accept_before(listener: &TcpListener) -> Option<TcpStream> {
    listener.set_nonblocking(true).unwrap();
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                // Some systems keep the flag of the listener on the new stream.
                stream.set_nonblocking(false).unwrap();
                return Some(stream);
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if start.elapsed() >= TIMEOUT {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(error) => panic!("accept failed: {error}"),
        }
    }
}

/// Reads through `delimiter`, bounded by total time and retained bytes. An early
/// close or silence returns the bytes seen; caller checks the complete frame.
pub fn read_until(stream: &mut TcpStream, delimiter: &[u8], limit: usize) -> Vec<u8> {
    let start = Instant::now();
    let mut bytes = Vec::new();
    while bytes.len() < limit && !bytes.ends_with(delimiter) {
        let remaining = TIMEOUT.saturating_sub(start.elapsed());
        if remaining.is_zero() {
            break;
        }
        stream.set_read_timeout(Some(remaining)).expect("timeout");
        let mut byte = [0];
        match stream.read(&mut byte) {
            Ok(1) => bytes.push(byte[0]),
            _ => break,
        }
    }
    bytes
}

/// Reads an NTRIP request through its empty line. Cap is test-peer protection.
#[allow(dead_code, reason = "TCP-only peers need no NTRIP request reader")]
pub fn read_request(stream: &mut TcpStream) -> Vec<u8> {
    read_until(stream, b"\r\n\r\n", 16 * 1024)
}

/// Checks a complete equator GGA test frame independently of the product writer.
/// Metadata follows the solution output of RTKLIB-EX and the values of its GGA request
/// (single solution, 10 satellites) (source, read). No stored sender or timing result
/// is claimed.
#[allow(dead_code, reason = "TCP-only peers need no GGA frame check")]
pub fn gga_fields(line: &[u8]) -> Vec<String> {
    assert!(line.starts_with(b"$GPGGA,") && line.ends_with(b"\r\n"));
    assert_eq!(line.iter().filter(|&&byte| byte == b'\n').count(), 1);
    let text = std::str::from_utf8(line).unwrap();
    let (body, checksum) = text[1..text.len() - 2].split_once('*').unwrap();
    assert_eq!(checksum.len(), 2);
    assert_eq!(
        u8::from_str_radix(checksum, 16).unwrap(),
        body.bytes().fold(0, |sum, byte| sum ^ byte)
    );
    let fields: Vec<_> = body.split(',').map(str::to_owned).collect();
    assert_eq!(fields.len(), 15);
    // The position of the test is on the ellipsoid: the altitude is the height minus
    // the geoid height at latitude 0 and longitude 0, which the stored run of
    // RTKLIB-EX gives as 17.162 (`testdata/reference/str2str_gga_points.txt`, line 5).
    assert_eq!(
        &fields[6..],
        &[
            "1", "10", "1.0", "-17.162", "M", "17.162", "M", "0.0", "0000"
        ]
    );
    assert_eq!(fields[1].len(), 9);
    let time = &fields[1];
    assert!(time[..2].parse::<u8>().unwrap() < 24);
    assert!(time[2..4].parse::<u8>().unwrap() < 60);
    assert!(time[4..].parse::<f64>().unwrap() < 60.0);
    fields
}

/// Agent text of RTKLIB-EX in stored requests.
#[allow(dead_code, reason = "TCP-only peers need no stored request mapping")]
const C_AGENT: &str = "RTKLIB/EX_2.5.1";

/// The request of the stored C run with the agent text of the port (the one known
/// difference of the request).
#[allow(dead_code, reason = "TCP-only peers need no stored request mapping")]
pub fn with_port_agent(c_request: &[u8]) -> Vec<u8> {
    let text = String::from_utf8(c_request.to_vec()).expect("text");
    let port_agent = format!("rtklib2/{}", env!("CARGO_PKG_VERSION"));
    assert!(text.contains(C_AGENT));
    text.replace(C_AGENT, &port_agent).into_bytes()
}

/// Drive a SOURCE stream until its request reaches a loopback listener. No connection
/// or incomplete request returns the bytes seen, for stored-output assertions.
#[allow(dead_code, reason = "GET/TCP peers need no SOURCE driver")]
pub fn source_peer(
    source: &mut dyn rtklib2_stream::stream::ByteStream,
    listener: &TcpListener,
) -> Option<(TcpStream, Vec<u8>)> {
    listener.set_nonblocking(true).unwrap();
    let start = Instant::now();
    loop {
        source.read(&mut [0u8; 1]).expect("source read");
        match listener.accept() {
            Ok((mut socket, _)) => {
                socket.set_nonblocking(false).unwrap();
                let request = read_request(&mut socket);
                return Some((socket, request));
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if start.elapsed() >= TIMEOUT {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(_) => panic!("source accept failed"),
        }
    }
}

/// Connects a bounded GET peer and sends its request. Caller checks reply bytes.
#[allow(dead_code, reason = "SOURCE/TCP peers need no GET connection")]
pub fn caster_client(address: std::net::SocketAddr, request: &[u8]) -> TcpStream {
    use std::io::Write;
    assert!(address.ip().is_loopback(), "local GET peer only");
    let mut socket =
        repeat_connect(|| TcpStream::connect_timeout(&address, TIMEOUT)).expect("GET connect");
    socket.set_read_timeout(Some(TIMEOUT)).unwrap();
    socket.set_write_timeout(Some(TIMEOUT)).unwrap();
    socket.write_all(request).expect("GET request");
    socket
}
