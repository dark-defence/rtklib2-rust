//! Helpers of the loopback tests that more than one test file uses. The test peers are
//! threads with a `TcpListener` on `127.0.0.1` port 0. No test talks to another host.

use std::io::{ErrorKind, Read};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// Longest time a test waits for a connection or a message (start value, untested).
pub const TIMEOUT: Duration = Duration::from_secs(10);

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
/// Metadata follows C `src/solution.c:1371-1377`, request values streamsvr.c:546-547.
/// No stored sender or timing result is claimed.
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
    assert_eq!(
        &fields[6..],
        &["1", "10", "1.0", "0.000", "M", "0.000", "M", "0.0", "0000"]
    );
    assert_eq!(fields[1].len(), 9);
    let time = &fields[1];
    assert!(time[..2].parse::<u8>().unwrap() < 24);
    assert!(time[2..4].parse::<u8>().unwrap() < 60);
    assert!(time[4..].parse::<f64>().unwrap() < 60.0);
    fields
}
