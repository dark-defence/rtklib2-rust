//! The TCP server stream and the TCP client stream.
//!
//! [`TcpServerStream`] is the port of the C functions `opentcpsvr`, `accsock`,
//! `waittcpsvr`, `readtcpsvr`, `statetcpsvr` and `updatetcpsvr` (`src/stream.c` lines
//! 1229, 1289, 1326, 1338, 1392 and 1266). It listens on one address and keeps at most
//! 32 clients (`MAXCLI`, line 104). `Reconnect` is the one owner of the reconnect and
//! inactivity rules of the client kinds (C `consock` line 1431, `waittcpcli` line 1492,
//! `discontcp` line 1219).
//!
//! # Known differences from C
//!
//! - KD-TC1: no `SO_RCVBUF` and no `SO_SNDBUF`. C sets both to the buffer size
//!   (`setsock` lines 1032-1033); std has no setter. The system sizes stay.
//! - KD-TC2: `TcpClientStream` connects with a wait of at most the timeout
//!   (`TcpStream::connect_timeout`), in the worker thread of the stream. C connects
//!   without wait and shows `connecting...` (`connect_nb` lines 1067-1097, `consock`
//!   line 1452). The name lookup has no time limit, as C `gethostbyname` (line 1201).
//! - KD-TC3: the length of the listen queue is set by std. C sets 5 (`gentcp` line
//!   1198).
//! - KD-TC4: a client of [`TcpServerStream`] that takes a part of a block gets the
//!   rest with a wait of at most the timeout of the options (10 s when `None`); then
//!   it is closed and the other clients go on. C writes to these sockets with a
//!   blocking `send` and no send timeout (`src/stream.c:1019-1026`, 1140): when
//!   `select` reports room and the block does not fit, C waits until that client
//!   reads, and its whole stream server waits with it (`src/streamsvr.c:751`). A
//!   client whose socket is full gets nothing of the block and stays, as in C
//!   (1136-1138). C asks `select` whether the socket is writable; the port tries a
//!   write without wait, so for a socket with a little room C may skip a block that
//!   the port sends with the wait above (not checked by a run).
//! - KD-TC5: an error text holds the text of the std error. C prints a number
//!   (for example `accept error (<n>)`, line 1306).
//! - KD-TC6: `TcpClientStream` tries each address of the host name in order, IPv4 and
//!   IPv6, until one connects (the same rule as KD-NC5 of the `ntrip` module). C takes
//!   the first IPv4 address (`gentcp` lines 1170, 1201 and 1211).
//! - KD-TC7: a failed `accept` that is not "no client waiting": from then on `read`
//!   and `write` give `Err`, the state is [`StreamState::Error`] and `message()` is
//!   `accept error (<error text>)` (rule E13 of epic RR-82). C closes the listener,
//!   sets the state 0 and the message `accept error (<n>)`, and reads and writes
//!   nothing more (`accsock` lines 1305-1310, `waittcpsvr` line 1330).
//! - KD-TC8: the state of `TcpClientStream` is [`StreamState::Waiting`] from a
//!   disconnect or a failed name lookup until it is connected. C has 0 after a
//!   disconnect until the next call makes a socket (`discontcp` line 1224, `waittcpcli`
//!   lines 1498-1499), and keeps 0 while the name lookup fails (`gentcp` line 1206).

#![allow(dead_code, unused_imports)] // part A is built up in commits

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use crate::Error;
use crate::read_result::map_read_result;
use crate::stream::{Activity, Failure, POLL_TIME, StreamOptions, StreamState};

/// Most clients of a TCP server (`MAXCLI`, `src/stream.c` line 104).
const MAX_CLIENTS: usize = 32;

/// Text of the server message with no client (`updatetcpsvr`, `src/stream.c` line
/// 1282).
const WAITING_MESSAGE: &str = "waiting...";

/// Text that `read` of a client gives at the end of its stream (`readtcpcli`,
/// `src/stream.c` line 1530; the server closes the client with no message).
const DISCONNECTED_TEXT: &str = "disconnected";

/// Sets the options of a connected socket: `TCP_NODELAY` (`setsock`, `src/stream.c`
/// line 1037). The buffer sizes are KD-TC1.
pub(crate) fn set_socket_options(socket: &TcpStream) -> std::io::Result<()> {
    socket.set_nodelay(true)
}

/// The address that a `tcpsvr` stream listens on: every address of the host, `0.0.0.0`
/// (C binds `INADDR_ANY` when the stream text has no host, `gentcp` lines 1169-1171;
/// the parser rejects a host in a `tcpsvr` text).
#[cfg_attr(not(test), allow(dead_code))] // used by `open_stream` when the stream is complete
pub(crate) fn server_address(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))
}

#[cfg(test)]
mod tests {
    use super::*;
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

    // Source: the plan (A2, section 3 item 6, `0.0.0.0:<port>`); C binds `INADDR_ANY`
    // (`gentcp` lines 1169-1171).
    #[test]
    fn server_address_is_any_address() {
        assert_eq!(server_address(5000).to_string(), "0.0.0.0:5000");
    }

    #[test]
    fn socket_options_set_nodelay() {
        with_limit(|| {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let socket =
                TcpStream::connect(listener.local_addr().expect("address")).expect("connect");
            assert!(!socket.nodelay().expect("nodelay"));
            set_socket_options(&socket).expect("options");
            assert!(socket.nodelay().expect("nodelay"));
        });
    }
}
