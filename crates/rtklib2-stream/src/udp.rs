//! IPv4 UDP streams. Input takes one datagram from any sender per read.
//!
//! Use a buffer large enough for each packet. A short buffer keeps native
//! `recv_from` behavior: Linux/macOS return its prefix and discard its tail;
//! Windows reports an oversized-message error and discards its tail. No tail is
//! saved. UDP has no EOF: no packet and an empty packet both give `Ok(0)`.
//! Output sends one whole datagram per successful write, including empty writes.
//! Success means local socket acceptance, never confirmed peer delivery. No
//! delivery, ordering or duplicate protection is added (RFC 768). A server relays
//! each input block as one write; upstream packet boundaries need not survive.
//! Kernel loss and discarded receive tails have no observable byte count here.
//!
//! # Known differences from C
//!
//! - KD-UDP1: system socket buffers keep their defaults. C requests both sizes from
//!   its stream buffer (`genudp`, `src/stream.c` lines 2154-2157); std has no setter.
//! - KD-UDP2: no `SO_REUSEADDR`. The recorded C build enables it (`src/stream.c`
//!   lines 2165-2167); std UDP bind has no portable setter. One listener owns its
//!   address; another program's socket options are outside this rule.
//! - KD-UDP3: output waits at most one stream-timeout budget per whole packet, 10 s
//!   for `None` or 0. Unsent packets may retry before that deadline; accepted
//!   packets never retry. Expiry returns 0, message `write timeout`, no Error state.
//!   Stream server counts the whole packet once in `dropped` and continues, also
//!   for file input. Startup empty packet expiry loses zero payload bytes. Stop
//!   keeps the in-flight packet's original deadline, separate from queue write-out
//!   time. C `sendto` can wait without limit (`src/stream.c` lines 2149-2189 and
//!   2279-2285). No measured kernel-pressure timing bound is claimed.
//! - KD-UDP4: empty packet read gives 0, and an empty read buffer consumes nothing.
//!   C maps zero receive to -1 (`src/stream.c` lines 2231-2232). Nontransient I/O
//!   errors and oversized writes are typed and sticky with Error state; C returns
//!   native failure and keeps state 2 (lines 2144, 2235-2237 and 2279-2290).
//!   Broadcast setup failure stops open; C continues (lines 2177-2182).
//!   Error text comes from std.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use crate::Error;
use crate::path::without_user_part;
use crate::read_result::{is_transient, map_datagram_result};
use crate::stream::{Activity, ByteStream, Failure, POLL_TIME, StreamOptions, StreamState};
use crate::tcp::{deadline_after, io_error, lookup};

/// Maximum IPv4 UDP payload, RFC 8085 section 1.
const MAX_PAYLOAD: usize = 65_507;
const TIMEOUT_TEXT: &str = "write timeout";

/// Shared UDP activity and first failure.
#[derive(Debug, Default)]
struct Status {
    activity: Activity,
    failure: Failure,
    timed_out: bool,
}

impl Status {
    fn complete(&mut self, result: Result<usize, Error>) -> Result<usize, Error> {
        match result {
            Ok(count) => {
                self.activity.moved(count);
                Ok(count)
            }
            Err(error) => Err(self.failure.keep(error)),
        }
    }

    fn state(&self) -> StreamState {
        if self.failure.is_set() {
            StreamState::Error
        } else {
            self.activity.state(StreamState::Connected)
        }
    }

    fn message(&self) -> Option<String> {
        self.failure
            .text()
            .or(self.timed_out.then_some(TIMEOUT_TEXT))
            .map(str::to_owned)
    }

    /// One packet transaction. Socket, monotonic clock and wait share this boundary.
    /// Deadline is constructed once, after kept-error and size checks.
    fn write_before(
        &mut self,
        bytes: &[u8],
        deadline: impl FnOnce() -> Result<Instant, Error>,
        mut send: impl FnMut(&[u8]) -> io::Result<usize>,
        mut now: impl FnMut() -> Instant,
        mut wait: impl FnMut(Duration),
    ) -> Result<usize, Error> {
        self.failure.check()?;
        if bytes.len() > MAX_PAYLOAD {
            return self.complete(Err(io_error(
                io::ErrorKind::InvalidInput,
                "UDP payload exceeds 65507 bytes",
            )));
        }
        let deadline = match deadline() {
            Ok(deadline) => deadline,
            Err(error) => return self.complete(Err(error)),
        };
        loop {
            if now() >= deadline {
                self.timed_out = true;
                return Ok(0);
            }
            match send(bytes) {
                Ok(count) if count == bytes.len() => {
                    self.timed_out = false;
                    return self.complete(Ok(count));
                }
                Ok(_) => {
                    return self.complete(Err(io_error(
                        io::ErrorKind::WriteZero,
                        "incomplete UDP datagram",
                    )));
                }
                Err(error) if is_transient(error.kind()) => {
                    let left = deadline.saturating_duration_since(now());
                    if !left.is_zero() {
                        wait(POLL_TIME.min(left));
                    }
                }
                Err(error) => return self.complete(Err(Error::Io(error))),
            }
        }
    }
}

/// A nonblocking IPv4 datagram input. `write` always gives `Ok(0)`.
///
/// Port of `openudpsvr` and `readudpsvr` (`src/stream.c` lines 2194 and 2219).
/// Drop closes the socket. Known differences: KD-UDP1, KD-UDP2 and KD-UDP4 in
/// [module documentation](self).
#[derive(Debug)]
pub struct UdpServerStream {
    socket: UdpSocket,
    status: Status,
}

impl UdpServerStream {
    /// Binds `address` now. Port 0 asks the system for a free port.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] when bind or nonblocking setup fails.
    ///
    /// ```
    /// use std::net::{Ipv4Addr, SocketAddrV4};
    /// use rtklib2_stream::udp::UdpServerStream;
    /// # fn main() -> Result<(), rtklib2_stream::Error> {
    /// let input = UdpServerStream::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
    /// assert_ne!(input.local_addr()?.port(), 0);
    /// # Ok(())
    /// # }
    /// ```
    pub fn bind(address: SocketAddrV4) -> Result<Self, Error> {
        let open = |error| Error::Open {
            path: address.to_string(),
            error,
        };
        let socket = UdpSocket::bind(address).map_err(open)?;
        socket.set_nonblocking(true).map_err(open)?;
        Ok(Self {
            socket,
            status: Status::default(),
        })
    }

    /// Bound address, including the port chosen for port 0.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the system cannot read the address.
    pub fn local_addr(&self) -> Result<SocketAddr, Error> {
        Ok(self.socket.local_addr()?)
    }
}

impl ByteStream for UdpServerStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.status.failure.check()?;
        if buffer.is_empty() {
            return Ok(0);
        }
        let result = map_datagram_result(self.socket.recv_from(buffer).map(|(count, _)| count));
        self.status.complete(result)
    }

    fn write(&mut self, _bytes: &[u8]) -> Result<usize, Error> {
        Ok(0)
    }

    fn state(&self) -> StreamState {
        self.status.state()
    }

    fn message(&self) -> Option<String> {
        self.status.message()
    }
}

/// A nonblocking IPv4 datagram output. `read` always gives `Ok(0)`.
///
/// Port of `openudpcli` and `writeudpcli` (`src/stream.c` lines 2254 and 2279).
/// Name lookup happens once at open, with no time limit, choosing first IPv4.
/// Each write sends one complete packet within `options.timeout`; `None` or 0
/// gives 10 s. No split, resend after acceptance, reconnect or inactivity close.
/// Other stream options have no effect. Drop closes socket. Known differences:
/// KD-UDP1, KD-UDP3 and KD-UDP4 in [module documentation](self).
#[derive(Debug)]
pub struct UdpClientStream {
    socket: UdpSocket,
    destination: SocketAddrV4,
    wait_limit: Duration,
    status: Status,
}

/// First IPv4 address, as C `gethostbyname` (`src/stream.c` lines 2183-2189).
fn first_ipv4(addresses: &[SocketAddr]) -> io::Result<SocketAddrV4> {
    addresses
        .iter()
        .find_map(|address| match address {
            SocketAddr::V4(address) => Some(*address),
            SocketAddr::V6(_) => None,
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "no IPv4 address for the host name",
            )
        })
}

impl UdpClientStream {
    /// Resolves `host` now, binds an ephemeral port and enables broadcast only for
    /// exact text `255.255.255.255` (C `src/stream.c` lines 2177-2189).
    /// Direct construction uses the timeout as supplied; call
    /// [`StreamOptions::checked`] explicitly to apply its minimums.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] for an unrepresentable timeout, before socket or name lookup.
    /// [`Error::Open`] for lookup, missing IPv4, bind or required socket options.
    pub fn new(host: &str, port: u16, options: &StreamOptions) -> Result<Self, Error> {
        let wait_limit = options.wait_limit();
        deadline_after(wait_limit)?;
        let open = |error| Error::Open {
            path: format!("{}:{port}", without_user_part(host)),
            error,
        };
        let addresses = lookup(host, port).map_err(|error| match error {
            Error::Io(error) => open(error),
            other => open(io::Error::other(other)),
        })?;
        let destination = first_ipv4(&addresses).map_err(open)?;
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(open)?;
        socket.set_nonblocking(true).map_err(open)?;
        socket
            .set_broadcast(host == "255.255.255.255")
            .map_err(open)?;
        Ok(Self {
            socket,
            destination,
            wait_limit,
            status: Status::default(),
        })
    }
}

impl ByteStream for UdpClientStream {
    fn read(&mut self, _buffer: &mut [u8]) -> Result<usize, Error> {
        Ok(0)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.status.write_before(
            bytes,
            || deadline_after(self.wait_limit),
            |bytes| self.socket.send_to(bytes, self.destination),
            Instant::now,
            std::thread::sleep,
        )
    }

    fn state(&self) -> StreamState {
        self.status.state()
    }

    fn message(&self) -> Option<String> {
        self.status.message()
    }
}
