// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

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
//! Payloads above 65507 bytes are refused (RFC 8085 section 1); native limits may
//! be lower. A short nonempty send fails; no tail is sent as another packet.
//! Parsed input binds its numeric IPv4 address, with omission meaning all IPv4
//! interfaces (KD-P8 of [`crate::path`]). Output to a resolved loopback destination
//! binds `127.0.0.1:0`; other destinations keep the wildcard ephemeral bind.
//!
//! # Known differences from C
//!
//! - KD-UDP1: on Apple targets, output raises its system send buffer to the stream
//!   buffer size when the current value is smaller; it never lowers it. Other
//!   system buffer sizes keep their defaults. RTKLIB-EX requests both sizes from its
//!   stream buffer.
//! - KD-UDP2: no `SO_REUSEADDR`. The recorded C build enables it; std UDP bind
//!   has no portable setter. One listener owns its address; another program's
//!   socket options are outside this rule.
//! - KD-UDP3: output waits at most one stream-timeout budget per whole packet, 10 s
//!   for `None` or 0. Unsent packets may retry before that deadline; accepted
//!   packets never retry. Apple send `ENOBUFS` also retries within that budget
//!   (Apple `sendto(2)`, ERRORS: temporary buffer or output-queue congestion).
//!   Expiry returns 0, message `write timeout`, no Error state.
//!   Stream server counts the whole packet once in `dropped` and continues, also
//!   for file input. Startup empty packet expiry loses zero payload bytes. Stop
//!   keeps the in-flight packet's original deadline, separate from queue write-out
//!   time. RTKLIB-EX can wait without limit in its send call. No measured
//!   kernel-pressure timing bound is claimed.
//! - KD-UDP4: empty packet read gives 0, and an empty read buffer consumes
//!   nothing. RTKLIB-EX maps zero receive to -1. Nontransient I/O errors and
//!   oversized writes are typed and sticky with Error state; RTKLIB-EX returns
//!   native failure and keeps state 2. Buffer read/setup or broadcast setup
//!   failure stops open; RTKLIB-EX continues after failed buffer or broadcast
//!   options. Error text comes from std.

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

/// Retry only unsent UDP output. Apple `sendto(2)` lists ENOBUFS as temporary;
/// setup failures and datagram reads keep their separate error rules.
fn output_can_retry(error: &io::Error) -> bool {
    #[cfg(target_vendor = "apple")]
    {
        is_transient(error.kind())
            || error.raw_os_error() == Some(rustix::io::Errno::NOBUFS.raw_os_error())
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        is_transient(error.kind())
    }
}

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
                Err(error) if output_can_retry(&error) => {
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
/// Parsed paths use their bind address (KD-P8 of [`crate::path`]).
///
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
/// Name lookup happens once at open, with no time limit, choosing first IPv4.
/// Each write sends one complete packet within `options.timeout`; `None` or 0
/// gives 10 s. No split, resend after acceptance, reconnect or inactivity close.
/// Resolved loopback destinations bind localhost port 0; others bind wildcard
/// port 0 so the system chooses the outgoing interface. On Apple,
/// `options.buffer_size` raises the system send buffer when smaller; it never
/// lowers it, and 0 keeps the current value. Other options have no effect.
/// Native size limits still apply. Drop closes socket. Known differences:
/// KD-UDP1, KD-UDP3 and KD-UDP4 in [module documentation](self).
#[derive(Debug)]
pub struct UdpClientStream {
    socket: UdpSocket,
    destination: SocketAddrV4,
    wait_limit: Duration,
    status: Status,
}

/// First IPv4 address, as RTKLIB-EX takes it.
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

/// Loopback destination keeps its sending socket explicitly on localhost.
fn client_bind_address(destination: SocketAddrV4) -> SocketAddrV4 {
    let address = if destination.ip().is_loopback() {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    SocketAddrV4::new(address, 0)
}

/// Broadcast follows original host text exactly, as in RTKLIB-EX.
fn set_broadcast(socket: &UdpSocket, host: &str) -> io::Result<()> {
    socket.set_broadcast(host == "255.255.255.255")
}

/// Apple output needs room for a complete block (as in RTKLIB-EX).
/// Keep an existing larger buffer; rustix checks requests that exceed native int.
#[cfg(target_vendor = "apple")]
fn raise_send_buffer(socket: &UdpSocket, requested: usize) -> io::Result<()> {
    let current = rustix::net::sockopt::socket_send_buffer_size(socket)?;
    if requested > current {
        rustix::net::sockopt::set_socket_send_buffer_size(socket, requested)?;
    }
    Ok(())
}

impl UdpClientStream {
    /// Resolves `host` now, binds an ephemeral port and enables broadcast only
    /// for exact text `255.255.255.255` (as in RTKLIB-EX). Resolved loopback IPv4
    /// binds `127.0.0.1:0`; other destinations bind `0.0.0.0:0`. Direct
    /// construction uses timeout as supplied; call [`StreamOptions::checked`]
    /// explicitly to apply its minimums. Apple send buffer is raised to
    /// `options.buffer_size` only when smaller; direct 0 leaves it alone.
    /// Required buffer getter/setter errors abort open.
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
        let socket = UdpSocket::bind(client_bind_address(destination)).map_err(open)?;
        #[cfg(target_vendor = "apple")]
        raise_send_buffer(&socket, options.buffer_size).map_err(open)?;
        socket.set_nonblocking(true).map_err(open)?;
        set_broadcast(&socket, host).map_err(open)?;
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

/// Crate-local test bridge to the production transaction and status lifecycle.
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    #[derive(Default)]
    pub(crate) struct Output(Status);

    impl Output {
        pub(crate) fn write_before(
            &mut self,
            bytes: &[u8],
            deadline: Instant,
            send: impl FnMut(&[u8]) -> io::Result<usize>,
            now: impl FnMut() -> Instant,
            wait: impl FnMut(Duration),
        ) -> Result<usize, Error> {
            self.0.write_before(bytes, || Ok(deadline), send, now, wait)
        }

        pub(crate) fn state(&self) -> StreamState {
            self.0.state()
        }

        pub(crate) fn message(&self) -> Option<String> {
            self.0.message()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    /// Original transient results plus Apple native output congestion.
    fn transient_errors() -> Vec<io::Error> {
        let errors = [
            io::ErrorKind::WouldBlock,
            io::ErrorKind::Interrupted,
            io::ErrorKind::TimedOut,
        ]
        .into_iter()
        .map(io::Error::from)
        .collect::<Vec<_>>();
        #[cfg(target_vendor = "apple")]
        let errors = errors
            .into_iter()
            .chain([io::Error::from_raw_os_error(
                rustix::io::Errno::NOBUFS.raw_os_error(),
            )])
            .collect();
        errors
    }

    // The block size of `str2str` of RTKLIB-EX.
    #[cfg(target_vendor = "apple")]
    const DEFAULT_BLOCK_SIZE: usize = 32_768;

    // Checks known difference KD-UDP1 of `rtklib2_stream::udp`: the send buffer
    // is raised when it is smaller than needed and never lowered. This is the
    // rule of rtklib2.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn udp_apple_send_buffer_raises_only_when_needed() {
        use rustix::net::sockopt::{set_socket_send_buffer_size, socket_send_buffer_size};
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        // Synthetic small setup, not an output-pressure measurement.
        set_socket_send_buffer_size(&socket, 4096).unwrap();
        assert!(socket_send_buffer_size(&socket).unwrap() < DEFAULT_BLOCK_SIZE);
        raise_send_buffer(&socket, DEFAULT_BLOCK_SIZE).unwrap();
        let enlarged = socket_send_buffer_size(&socket).unwrap();
        assert!(enlarged >= DEFAULT_BLOCK_SIZE);
        for requested in [4096, 0, enlarged] {
            raise_send_buffer(&socket, requested).unwrap();
            assert_eq!(socket_send_buffer_size(&socket).unwrap(), enlarged);
        }
    }

    // A failed buffer setup stops the open: known difference KD-UDP4 of the module
    // documentation of `crate::udp`, the rule of rtklib2.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn udp_apple_buffer_size_overflow_is_open_error() {
        use rustix::net::sockopt::socket_send_buffer_size;
        let peer = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = peer.local_addr().unwrap().port();
        let mut options = StreamOptions {
            buffer_size: usize::MAX,
            ..StreamOptions::default()
        };
        let Err(Error::Open { path, error }) = UdpClientStream::new("127.0.0.1", port, &options)
        else {
            panic!("expected required buffer setup error");
        };
        assert_eq!(path, format!("127.0.0.1:{port}"));
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        peer.set_nonblocking(true).unwrap();
        assert_eq!(
            peer.recv_from(&mut [0; 1]).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        let native_default = socket_send_buffer_size(&peer).unwrap();
        options.buffer_size = 0;
        let client = UdpClientStream::new("127.0.0.1", port, &options).unwrap();
        assert_eq!(
            socket_send_buffer_size(&client.socket).unwrap(),
            native_default
        );
    }

    /// Scripted socket and monotonic time. No kernel pressure or real waits.
    struct Script {
        now: Cell<Instant>,
        deadline: Cell<Instant>,
        replies: RefCell<VecDeque<io::Result<usize>>>,
        attempts: RefCell<Vec<Vec<u8>>>,
        accepted: RefCell<Vec<Vec<u8>>>,
        waits: RefCell<Vec<(Duration, Duration)>>,
        late_wake: Cell<Duration>,
        final_send: Cell<bool>,
    }

    impl Script {
        fn new(replies: impl IntoIterator<Item = io::Result<usize>>) -> Self {
            let now = Instant::now();
            Self {
                now: Cell::new(now),
                deadline: Cell::new(now + Duration::from_millis(25)),
                replies: RefCell::new(replies.into_iter().collect()),
                attempts: RefCell::new(Vec::new()),
                accepted: RefCell::new(Vec::new()),
                waits: RefCell::new(Vec::new()),
                late_wake: Cell::new(Duration::ZERO),
                final_send: Cell::new(false),
            }
        }

        fn write(&self, status: &mut Status, bytes: &[u8]) -> Result<usize, Error> {
            status.write_before(
                bytes,
                || Ok(self.deadline.get()),
                |bytes| {
                    assert!(!self.final_send.get(), "send after accepted UDP packet");
                    assert!(
                        self.now.get() < self.deadline.get(),
                        "attempt after original deadline"
                    );
                    self.attempts.borrow_mut().push(bytes.to_vec());
                    let reply = self
                        .replies
                        .borrow_mut()
                        .pop_front()
                        .expect("extra UDP send");
                    if matches!(reply, Ok(count) if count == bytes.len()) {
                        self.accepted.borrow_mut().push(bytes.to_vec());
                        self.final_send.set(true);
                        self.now.set(self.deadline.get() + Duration::from_nanos(1));
                    }
                    reply
                },
                || {
                    assert!(
                        !self.final_send.get(),
                        "clock read after accepted UDP packet"
                    );
                    self.now.get()
                },
                |pause| {
                    assert!(!self.final_send.get(), "wait after accepted UDP packet");
                    let remaining = self
                        .deadline
                        .get()
                        .saturating_duration_since(self.now.get());
                    assert!(pause <= remaining);
                    self.waits.borrow_mut().push((pause, remaining));
                    self.now.set(self.now.get() + pause + self.late_wake.get());
                },
            )
        }
    }

    // Expected rule: one complete packet may recover within one fixed budget.
    // Known difference KD-UDP3 of the module documentation of `crate::udp`: the
    // wait of one budget per packet is the rule of rtklib2.
    #[test]
    fn udp_output_recovers_before_deadline() {
        for payload in [b"whole packet".as_slice(), b""] {
            for error in transient_errors() {
                let script = Script::new([Err(error), Ok(payload.len())]);
                let mut status = Status::default();
                assert_eq!(script.write(&mut status, payload).unwrap(), payload.len());
                assert_eq!(
                    *script.attempts.borrow(),
                    [payload.to_vec(), payload.to_vec()]
                );
                assert_eq!(*script.accepted.borrow(), [payload.to_vec()]);
                assert_eq!(script.waits.borrow().len(), 1);
                assert_eq!(status.message(), None);
                assert!(!status.failure.is_set());
            }
        }
    }

    // Known difference KD-UDP3 of the module documentation of `crate::udp`:
    // expiry gives 0, the message `write timeout` and no `Error` state. This is
    // the rule of rtklib2.
    #[test]
    fn udp_output_deadline_boundary() {
        for offset in [Duration::ZERO, Duration::from_nanos(1)] {
            let script = Script::new([Ok(4)]);
            script.now.set(script.deadline.get() + offset);
            let mut status = Status::default();
            assert_eq!(script.write(&mut status, b"late").unwrap(), 0);
            assert!(script.attempts.borrow().is_empty());
            assert_eq!(status.state(), StreamState::Connected);
            assert_eq!(status.message().as_deref(), Some("write timeout"));
            assert!(!status.failure.is_set());
        }
        let script = Script::new([Ok(4)]);
        script
            .now
            .set(script.deadline.get() - Duration::from_nanos(1));
        assert_eq!(script.write(&mut Status::default(), b"last").unwrap(), 4);
        assert_eq!(script.accepted.borrow().len(), 1);

        for error in transient_errors() {
            let script = Script::new((0..3).map(|_| {
                Err(match error.raw_os_error() {
                    Some(raw) => io::Error::from_raw_os_error(raw),
                    None => error.kind().into(),
                })
            }));
            let mut status = Status::default();
            assert_eq!(script.write(&mut status, b"full").unwrap(), 0);
            assert_eq!(script.attempts.borrow().len(), 3);
            assert_eq!(
                script.waits.borrow().last().unwrap().0,
                Duration::from_millis(5)
            );
            assert!(script.accepted.borrow().is_empty());
            assert_eq!(status.state(), StreamState::Connected);
        }

        let script = Script::new([Err(io::ErrorKind::WouldBlock.into())]);
        script.late_wake.set(Duration::from_secs(1));
        assert_eq!(
            script.write(&mut Status::default(), b"late wake").unwrap(),
            0
        );
        assert_eq!(script.attempts.borrow().len(), 1);
    }

    // A packet that the socket accepts is sent once, as in RTKLIB-EX. A short send is
    // a typed error with the state `Error`: known difference KD-UDP4 of the module
    // documentation of `crate::udp`; RTKLIB-EX gives the count and keeps the state.
    #[test]
    fn udp_output_success_is_final() {
        for payload in [b"one packet".as_slice(), b""] {
            let script = Script::new([Ok(payload.len())]);
            assert_eq!(
                script.write(&mut Status::default(), payload).unwrap(),
                payload.len()
            );
            assert_eq!(*script.accepted.borrow(), [payload.to_vec()]);
            assert_eq!(script.attempts.borrow().len(), 1);
            assert!(script.waits.borrow().is_empty());
        }
        let script = Script::new([Ok(2)]);
        let mut status = Status::default();
        let Err(Error::Io(error)) = script.write(&mut status, b"partial") else {
            panic!("expected short-send error");
        };
        assert_eq!(error.kind(), io::ErrorKind::WriteZero);
        assert_eq!(script.attempts.borrow().len(), 1);
        assert!(script.accepted.borrow().is_empty());
        assert_eq!(status.state(), StreamState::Error);
    }

    // Known difference KD-UDP3 of the module documentation of `crate::udp`: the
    // rule of rtklib2.
    #[test]
    fn udp_output_expiry_keeps_next_packet_usable() {
        for first in [b"lost packet".as_slice(), b""] {
            for error in transient_errors() {
                let script = Script::new([Err(error), Ok(4)]);
                script.late_wake.set(Duration::from_secs(1));
                let mut status = Status::default();
                assert_eq!(script.write(&mut status, first).unwrap(), 0);
                assert_eq!(status.message().as_deref(), Some("write timeout"));
                assert!(!status.failure.is_set());
                assert_eq!(status.state(), StreamState::Connected);
                script
                    .deadline
                    .set(script.now.get() + Duration::from_secs(1));
                assert_eq!(script.write(&mut status, b"next").unwrap(), 4);
                assert_eq!(*script.accepted.borrow(), [b"next".to_vec()]);
                assert_eq!(status.message(), None);
                assert!(!status.failure.is_set());
            }
        }
    }

    // Known difference KD-UDP3 of the module documentation of `crate::udp`: the
    // retry on Apple `ENOBUFS` is the rule of rtklib2.
    #[cfg(target_vendor = "apple")]
    #[test]
    fn udp_apple_enobufs_is_only_output_transient() {
        let error = || io::Error::from_raw_os_error(rustix::io::Errno::NOBUFS.raw_os_error());
        assert!(output_can_retry(&error()));
        assert!(matches!(
            map_datagram_result(Err(error())),
            Err(Error::Io(_))
        ));
        assert!(!output_can_retry(&io::Error::other("fatal UDP send")));
    }

    // Known difference KD-UDP4 of the module documentation of `crate::udp`: a
    // nontransient error is typed and sticky. This is the rule of rtklib2.
    #[test]
    fn udp_fatal_errors_keep_first_failure_without_more_io() {
        for kind in [io::ErrorKind::BrokenPipe, io::ErrorKind::PermissionDenied] {
            let mut status = Status::default();
            status
                .complete(Err(io_error(kind, "first UDP failure")))
                .unwrap_err();
            let script = Script::new([]);
            let Err(Error::Io(error)) = script.write(&mut status, b"no send") else {
                panic!("expected kept failure");
            };
            assert_eq!(error.kind(), kind);
            assert_eq!(error.to_string(), "first UDP failure");
            assert!(script.attempts.borrow().is_empty());
            assert_eq!(status.message().as_deref(), Some("first UDP failure"));
            assert_eq!(status.state(), StreamState::Error);
        }
        let mut server = UdpServerStream::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        server
            .status
            .complete(Err(io_error(io::ErrorKind::Other, "read failure")))
            .unwrap_err();
        assert!(server.read(&mut []).is_err());
        assert_eq!(server.write(b"unused direction").unwrap(), 0);
    }

    #[test]
    fn udp_broadcast_option_matches_host_text() {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        for (host, expected) in [("255.255.255.255", true), ("127.0.0.1", false)] {
            set_broadcast(&socket, host).unwrap();
            assert_eq!(socket.broadcast().unwrap(), expected);
        }
    }

    #[test]
    fn udp_client_bind_address_choice() {
        for destination in [Ipv4Addr::LOCALHOST, Ipv4Addr::new(127, 23, 45, 67)] {
            assert_eq!(
                client_bind_address(SocketAddrV4::new(destination, 5000)),
                SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)
            );
        }
        for destination in [
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::BROADCAST,
            Ipv4Addr::new(203, 0, 113, 7),
        ] {
            assert_eq!(
                client_bind_address(SocketAddrV4::new(destination, 5000)),
                SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)
            );
        }
    }

    #[test]
    fn udp_client_loopback_local_address_before_send() {
        let client = UdpClientStream::new("127.0.0.1", 9, &StreamOptions::default()).unwrap();
        assert_eq!(
            client.socket.local_addr().unwrap().ip(),
            std::net::IpAddr::V4(Ipv4Addr::LOCALHOST)
        );
    }

    #[test]
    fn udp_client_uses_first_ipv4() {
        let addresses = [
            "[::1]:1".parse().unwrap(),
            "127.0.0.2:2".parse().unwrap(),
            "127.0.0.3:3".parse().unwrap(),
        ];
        assert_eq!(
            SocketAddr::V4(first_ipv4(&addresses).unwrap()),
            addresses[1]
        );
        assert!(first_ipv4(&addresses[..1]).is_err());
        assert!(first_ipv4(&[]).is_err());
        assert!(matches!(
            UdpClientStream::new("::1", 9, &StreamOptions::default()),
            Err(Error::Open { .. })
        ));
    }

    // Known difference KD-UDP3 of the module documentation of `crate::udp`: the
    // wait limit is the rule of rtklib2.
    #[test]
    fn udp_output_wait_limit_uses_stream_options() {
        let mut options = StreamOptions::default();
        for timeout in [
            options.timeout,
            None,
            Some(Duration::ZERO),
            Some(Duration::from_millis(37)),
        ] {
            options.timeout = timeout;
            let client = UdpClientStream::new("127.0.0.1", 9, &options).unwrap();
            assert_eq!(
                client.wait_limit,
                timeout
                    .filter(|value| !value.is_zero())
                    .unwrap_or(Duration::from_secs(10))
            );
        }
        options.timeout = Some(Duration::from_millis(500));
        let checked = options.clone().checked();
        assert_eq!(
            UdpClientStream::new("127.0.0.1", 9, &checked)
                .unwrap()
                .wait_limit,
            Duration::from_secs(1)
        );
        options.timeout = Some(Duration::MAX);
        let Err(Error::Io(error)) = UdpClientStream::new("invalid host@[]", 9, &options) else {
            panic!("timeout must fail before lookup");
        };
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        options.timeout = Some(Duration::from_secs(1));
        let epoch = rtklib2_core::time::Time::from_parts(0, 0.0).unwrap();
        options.clock = crate::clock::Clock::manual(epoch, 0);
        let mut client = UdpClientStream::new("127.0.0.1", 9, &options).unwrap();
        let now = Cell::new(Instant::now());
        let deadline = now.get() + client.wait_limit;
        assert_eq!(
            client
                .status
                .write_before(
                    b"clock independent",
                    || Ok(deadline),
                    |_| {
                        options.clock.set(epoch + 1_000_000.0);
                        Err(io::ErrorKind::WouldBlock.into())
                    },
                    || now.get(),
                    |pause| now.set(now.get() + pause),
                )
                .unwrap(),
            0
        );
        assert_eq!(now.get(), deadline);
    }
}
