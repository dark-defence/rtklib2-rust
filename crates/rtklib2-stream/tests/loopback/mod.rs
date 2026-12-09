//! Helpers of the loopback tests that more than one test file uses. The test peers are
//! threads with a `TcpListener` on `127.0.0.1` port 0. No test talks to another host.

use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// Longest time a test waits for a connection or a message (start value, untested).
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// Accepts one connection; panics when none comes in `TIMEOUT`, so that a client that
/// failed before it connected makes the test fail, not hang.
pub fn accept_before(listener: &TcpListener) -> TcpStream {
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
                assert!(
                    start.elapsed() < TIMEOUT,
                    "no connection to the test listener"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            Err(error) => panic!("accept failed: {error}"),
        }
    }
}
