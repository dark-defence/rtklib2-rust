// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! The TCP server stream and the TCP client stream.
//!
//! [`TcpServerStream`] listens on one address and keeps at most 32 clients (RTKLIB-EX
//! value). [`TcpClientStream`] connects to a host and a port. `Reconnect` is the one
//! owner of the reconnect and inactivity rules of the client kinds.
//!
//! # Known differences from C
//!
//! - KD-TC1: no `SO_RCVBUF` and no `SO_SNDBUF`. RTKLIB-EX sets both to the buffer
//!   size; std has no setter. The system sizes stay. A failed `TCP_NODELAY` gives no
//!   message here and the socket stays; RTKLIB-EX writes a message and keeps the socket
//!   too.
//! - KD-TC2: `TcpClientStream` connects with a wait of at most the timeout
//!   (`TcpStream::connect_timeout`), in the worker thread of the stream. RTKLIB-EX
//!   connects without wait and shows `connecting...`. The name lookup has no time
//!   limit, as in RTKLIB-EX.
//! - KD-TC3: the length of the listen queue is set by std. RTKLIB-EX sets 5.
//! - KD-TC4: a client of [`TcpServerStream`] that takes a part of a block gets the
//!   rest with a wait of at most the timeout of the options (10 s when `None` or 0);
//!   then it is closed and the other clients go on. RTKLIB-EX writes to these sockets
//!   with a blocking send and no send timeout: when its readiness check reports room
//!   and the block does not fit, RTKLIB-EX waits until that client reads, and its whole
//!   stream server waits with it (one thread for all streams; its stop waits for the
//!   thread). A client whose socket is full gets nothing of the block and stays, as in
//!   RTKLIB-EX. RTKLIB-EX asks the readiness check whether the socket is writable; the
//!   port tries a write without wait, so for a socket with a little room RTKLIB-EX may
//!   skip a block that the port sends with the wait above (not checked by a run).
//! - KD-TC5: an error text holds the text of the std error. RTKLIB-EX prints a number
//!   (for example `accept error (<n>)`).
//! - KD-TC6: `TcpClientStream` tries each address of the host name in order, IPv4 and
//!   IPv6, until one connects (same rule as KD-NC5 of [`crate::ntrip`]). RTKLIB-EX
//!   takes the first IPv4 address.
//! - KD-TC7: a failed `accept` that is not "no client waiting": from then on `read`
//!   and `write` give `Err`, the state is [`StreamState::Error`] and `message()` is
//!   `accept error (<error text>)`. RTKLIB-EX closes the listener, sets the state 0 and
//!   the message `accept error (<n>)`, and reads and writes nothing more. The NTRIP
//!   caster stream has the same rule for its state and message and gives `Err` also for
//!   the clients that were connected before; RTKLIB-EX keeps reading and writing those
//!   clients (read, not run).
//! - KD-TC8: the state of `TcpClientStream` is [`StreamState::Waiting`] from a
//!   disconnect or a failed name lookup until it is connected, and right after the
//!   open and after a failed connect. RTKLIB-EX has 0 after a disconnect until the next
//!   call makes a socket, and keeps 0 while the name lookup fails, right after the open
//!   and after a failed connect.
//! - KD-TC9: `TcpClientStream` looks the host name up right before each connect try,
//!   and after a disconnect or a failed lookup that try waits the reconnect interval.
//!   RTKLIB-EX looks the name up each time it makes a socket: at the first call after a
//!   disconnect, and at each call while the lookup fails, where each failure sets the
//!   disconnect time again; it waits the interval from that time only before the
//!   connect. After failed lookups RTKLIB-EX connects one interval after the last
//!   failed one, and the port connects up to one interval earlier, at its first lookup
//!   that works (read from the code, not checked by a run). The bytes are the same. A
//!   lookup at each call would ask the name server up to 100 times a second (one call
//!   each poll time of 10 ms).
//! - KD-TC10: a write that a signal interrupts is tried again. This holds for the
//!   writes of [`TcpServerStream`], [`TcpClientStream`] (also under the NTRIP client
//!   and server streams) and the NTRIP caster stream, and for
//!   `NtripClient::write_all`. RTKLIB-EX does not try again: its readiness check or
//!   send that a signal interrupts gives -1, and it then closes that client of a TCP
//!   server or of an NTRIP caster, or disconnects a TCP client (its NTRIP client and
//!   server too). A client of [`TcpServerStream`] whose socket takes 0 bytes of a
//!   block gets `WriteZero` and is closed; the other clients go on. RTKLIB-EX keeps a
//!   client of a TCP server whose send gives 0 bytes. `TcpClientStream` keeps the
//!   connection after 0 bytes, as RTKLIB-EX does. The NTRIP server stream closes a
//!   write that is not complete (KD-NS3 of `rtklib2_stream::ntrip`).

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::thread;
use std::time::{Duration, Instant};

use crate::Error;
use crate::read_result::map_read_result;
use crate::stream::{Activity, ByteStream, Failure, POLL_TIME, StreamOptions, StreamState};

/// An interval above this grows after a source table answer (RTKLIB-EX value).
const GROW_ABOVE: Duration = Duration::from_millis(300_000);
/// The growth is `interval * 5 / 4` (RTKLIB-EX rule).
const GROW_NUMERATOR: u128 = 5;
/// See [`GROW_NUMERATOR`].
const GROW_DENOMINATOR: u128 = 4;

/// Most clients of a TCP server (RTKLIB-EX value).
pub(crate) const MAX_CLIENTS: usize = 32;

/// Text of the server message with no client.
const WAITING_MESSAGE: &str = "waiting...";

/// Text that `read` of a client gives at the end of its stream (the server closes the
/// client with no message).
const DISCONNECTED_TEXT: &str = "disconnected";

/// Smallest read or write timeout of a socket. A std socket refuses a zero timeout.
/// It is also the smallest wait of `NtripClient::read`.
pub(crate) const MIN_READ_TIMEOUT: Duration = Duration::from_millis(1);

/// Most bytes that one socket write gets: the default buffer of the stream server of
/// RTKLIB-EX, which reads and writes at most that many bytes per call. It bounds each
/// hand-off to the system (KD-NC7 of `rtklib2_stream::ntrip`).
pub(crate) const WRITE_CHUNK: usize = 32_768;

/// Sets the options of a connected socket: `TCP_NODELAY`. The buffer sizes are KD-TC1.
pub(crate) fn set_socket_options(socket: &TcpStream) -> std::io::Result<()> {
    socket.set_nodelay(true)
}

pub(crate) fn io_error(kind: std::io::ErrorKind, text: &str) -> Error {
    Error::Io(std::io::Error::new(kind, text.to_owned()))
}

/// The end of a call that may take `timeout`. A `timeout` that is too large for an
/// `Instant` (for example `Duration::MAX`) is an `InvalidInput` error.
pub(crate) fn deadline_after(timeout: Duration) -> Result<Instant, Error> {
    Instant::now()
        .checked_add(timeout)
        .ok_or_else(|| io_error(std::io::ErrorKind::InvalidInput, "timeout is too large"))
}

/// A writer with a write timeout: the socket, or a fake in the unit tests.
pub(crate) trait TimedWrite: Write {
    /// Sets the longest wait of one write.
    fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()>;

    /// Monotonic time at this same writer boundary.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

impl TimedWrite for TcpStream {
    fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
        self.set_write_timeout(Some(timeout))
    }
}

/// Writes all `bytes` in at most the time left to `deadline`. Each write gets at most
/// [`WRITE_CHUNK`] bytes and waits at most the time left (at least
/// [`MIN_READ_TIMEOUT`]); the time is checked before each write. No time left, or a
/// socket that is full for that time, gives `TimedOut` on every platform (the std kind
/// is `WouldBlock` on Unix and `TimedOut` on Windows). After an `Err` a part of
/// `bytes` may be sent.
pub(crate) fn write_before<W: TimedWrite>(
    writer: &mut W,
    deadline: Instant,
    bytes: &[u8],
) -> Result<(), Error> {
    let mut sent = 0;
    while sent < bytes.len() {
        let left = deadline.saturating_duration_since(writer.now());
        if left.is_zero() {
            return Err(io_error(std::io::ErrorKind::TimedOut, "write timeout"));
        }
        writer.set_timeout(left.max(MIN_READ_TIMEOUT))?;
        let end = bytes.len().min(sent + WRITE_CHUNK);
        match writer.write(&bytes[sent..end]) {
            Ok(0) => {
                return Err(io_error(
                    std::io::ErrorKind::WriteZero,
                    "the peer takes no bytes",
                ));
            }
            Ok(count) => sent += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Err(io_error(std::io::ErrorKind::TimedOut, "write timeout"));
            }
            Err(error) => return Err(Error::Io(error)),
        }
    }
    Ok(())
}

/// Counts accepted bytes without changing the shared write loop or its deadline.
struct Progress<'a, W> {
    writer: &'a mut W,
    accepted: usize,
}

impl<W: TimedWrite> Write for Progress<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let count = self.writer.write(bytes)?;
        self.accepted += count;
        Ok(count)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.writer.flush()
    }
}

impl<W: TimedWrite> TimedWrite for Progress<'_, W> {
    fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
        self.writer.set_timeout(timeout)
    }

    fn now(&self) -> Instant {
        self.writer.now()
    }
}

/// One bounded transaction and its accepted prefix, including progress before error.
pub(crate) fn write_counted<W: TimedWrite>(
    writer: &mut W,
    budget: Duration,
    bytes: &[u8],
) -> (usize, Result<(), Error>) {
    let Some(deadline) = writer.now().checked_add(budget) else {
        return (
            0,
            Err(io_error(ErrorKind::InvalidInput, "timeout is too large")),
        );
    };
    let mut progress = Progress {
        writer,
        accepted: 0,
    };
    let result = write_before(&mut progress, deadline, bytes);
    (progress.accepted, result)
}

/// A socket that can switch between no-wait and waiting writes: the socket, or a fake
/// in the unit tests.
pub(crate) trait NoWait: TimedWrite {
    /// Sets or clears the no-wait mode of the socket.
    fn set_no_wait(&mut self, no_wait: bool) -> std::io::Result<()>;
}

impl NoWait for TcpStream {
    fn set_no_wait(&mut self, no_wait: bool) -> std::io::Result<()> {
        self.set_nonblocking(no_wait)
    }
}

/// One receive without wait, mapped by `map_read_result`. The socket waits again
/// after the call, also after an end of stream or an error; a failed receive is told
/// before a failed change of the mode.
///
/// It is the one receive of `TcpClientStream`, and of `NtripClient` after its
/// handshake. A timed receive is not used there: Windows says of it "If a blocking
/// receive call times out, the connection is in an indeterminate state and should be
/// closed", and these clients keep their connection
/// (<https://learn.microsoft.com/en-us/windows/win32/winsock/sol-socket-socket-options>).
pub(crate) fn receive_now<S: NoWait>(
    socket: &mut S,
    buffer: &mut [u8],
    receive: impl FnOnce(&mut S, &mut [u8]) -> std::io::Result<usize>,
) -> Result<usize, Error> {
    socket.set_no_wait(true)?;
    let read = receive(socket, buffer);
    let restored = socket.set_no_wait(false);
    let count = map_read_result(buffer.len(), read, DISCONNECTED_TEXT)?;
    restored?;
    Ok(count)
}

/// Receives with a total wait of `wait`: [`receive_now`] at once, then after each
/// sleep. Data, an end of stream and an error are seen when the current sleep ends.
/// A sleep asks for at most the poll time (10 ms, the cycle of `str2str` of
/// RTKLIB-EX); a busy system can make it longer. No data by the end of `wait` gives
/// `Ok(0)`; an empty `buffer` does not wait.
pub(crate) fn receive_within<S: NoWait + Read>(
    socket: &mut S,
    buffer: &mut [u8],
    wait: Duration,
) -> Result<usize, Error> {
    let start = Instant::now();
    loop {
        let count = receive_now(socket, buffer, Read::read)?;
        let left = wait.saturating_sub(start.elapsed());
        if count > 0 || buffer.is_empty() || left.is_zero() {
            return Ok(count);
        }
        thread::sleep(left.min(POLL_TIME));
    }
}

/// One write without wait. Gives `None` when the socket has no room (`WouldBlock`),
/// else the bytes that the socket took, maybe 0. `Interrupted`: write again. The
/// caller sets the no-wait mode.
fn write_now<W: Write>(socket: &mut W, bytes: &[u8]) -> std::io::Result<Option<usize>> {
    loop {
        match socket.write(bytes) {
            Ok(count) => return Ok(Some(count)),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(None),
            Err(error) => return Err(error),
        }
    }
}

/// Writes one block to a client socket of a server (KD-TC4). The socket is in no-wait
/// mode before and after the call.
///
/// - Empty `bytes`: `Ok(0)`, no write.
/// - One write without wait. All taken: `Ok(len)`. `WouldBlock` before the first byte:
///   `Ok(0)`, the client stays and gets nothing of this block. `Interrupted`: write
///   again. `Ok(0)` from the socket: `Err` of kind `WriteZero`. Another error: `Err`.
/// - A part taken: the rest goes out with a wait of at most `timeout`
///   ([`write_before`]), so a client never gets a cut block while it stays. The first
///   `Err` (timeout or error) is given back; the caller closes that client.
pub(crate) fn send_block<S: NoWait>(
    socket: &mut S,
    bytes: &[u8],
    timeout: Duration,
) -> Result<usize, Error> {
    if bytes.is_empty() {
        return Ok(0);
    }
    let taken = match write_now(socket, bytes)? {
        None => return Ok(0),
        Some(0) => {
            return Err(io_error(
                std::io::ErrorKind::WriteZero,
                "the peer takes no bytes",
            ));
        }
        Some(count) => count,
    };
    if taken >= bytes.len() {
        return Ok(bytes.len());
    }
    // The deadline comes first: when it fails, the socket is still in no-wait mode.
    let deadline = deadline_after(timeout)?;
    socket.set_no_wait(false)?;
    let result = write_before(socket, deadline, &bytes[taken..]);
    let restored = socket.set_no_wait(true);
    // The write error comes before the error of the restore.
    result?;
    restored?;
    Ok(bytes.len())
}

/// A complete bounded send from no-wait mode, including initial backpressure.
/// Restore no-wait mode on every path; retain accepted prefix after any error.
pub(crate) fn send_counted<S: NoWait>(
    socket: &mut S,
    bytes: &[u8],
    timeout: Duration,
) -> (usize, Result<(), Error>) {
    if bytes.is_empty() {
        return (0, Ok(()));
    }
    let (count, result) = match socket.set_no_wait(false) {
        Ok(()) => write_counted(socket, timeout, bytes),
        Err(error) => (0, Err(Error::Io(error))),
    };
    let restored = socket.set_no_wait(true).map_err(Error::Io);
    (count, result.and(restored))
}

/// The addresses of a host name or an address text, in the order of the system. The
/// lookup has no time limit (KD-TC2). The client uses it apart from the connect, so a
/// name error is told from a connect error.
pub(crate) fn lookup(host: &str, port: u16) -> Result<Vec<SocketAddr>, Error> {
    Ok((host, port).to_socket_addrs()?.collect())
}

/// Connects to the first of `addresses` that takes the connection, with a limit
/// `deadline` for the whole call. An empty list is an `InvalidInput` error.
pub(crate) fn connect_first(
    addresses: &[SocketAddr],
    deadline: Instant,
) -> Result<TcpStream, Error> {
    let mut last = io_error(
        std::io::ErrorKind::InvalidInput,
        "no address for the host name",
    );
    for address in addresses {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io_error(std::io::ErrorKind::TimedOut, "connect timeout"));
        }
        match TcpStream::connect_timeout(address, left) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = Error::Io(error),
        }
    }
    Err(last)
}

/// TCP connect with a limit for the whole call over all addresses of the name.
pub(crate) fn tcp_connect(host: &str, port: u16, deadline: Instant) -> Result<TcpStream, Error> {
    connect_first(&lookup(host, port)?, deadline)
}

/// The address that a `tcpsvr` stream listens on: every IPv4 address of the host,
/// `0.0.0.0` (RTKLIB-EX binds every address when the stream text has no host; the
/// parser rejects a host in a `tcpsvr` text).
pub(crate) fn server_address(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))
}

/// The reconnect and inactivity rules of the TCP client kinds. All methods take the
/// time as an argument.
///
/// - A first try is allowed at once.
/// - After a disconnect the next try, lookup and connect, waits the interval from that
///   time; after a failed name lookup it waits the options value. RTKLIB-EX waits only
///   before the connect and looks the name up again at each call while it fails
///   (KD-TC9).
/// - A failed connect changes nothing: the next call tries again.
/// - Data that moved in a read or a write count as activity; `timeout` with no
///   activity is inactivity (strict "longer than").
/// - The NTRIP client makes the interval 5/4 as long after a source table answer to a
///   mountpoint request when it is above 300000 ms, and sets it back to the options
///   value after a good answer.
#[derive(Clone, Debug)]
pub(crate) struct Reconnect {
    /// Wait between a disconnect and the next try. Starts as `base`; the NTRIP client
    /// changes it.
    interval: Duration,
    /// The `options.reconnect` value.
    base: Duration,
    /// Wait of the next try from `disconnect`: `interval` after a disconnect, `base`
    /// after a failed name lookup.
    wait: Duration,
    /// Inactivity timeout (`options.timeout`); `None` or 0: no timeout.
    timeout: Option<Duration>,
    /// When the last disconnect or name error happened.
    disconnect: Option<Instant>,
    /// When data moved last, or the connect time.
    activity: Option<Instant>,
}

impl Reconnect {
    /// Rules of `options`.
    pub(crate) fn new(options: &StreamOptions) -> Self {
        Reconnect {
            interval: options.reconnect,
            base: options.reconnect,
            wait: options.reconnect,
            timeout: options.nonzero_timeout(),
            disconnect: None,
            activity: None,
        }
    }

    /// Makes the interval 5/4 as long when it is above 300000 ms (integer ms). It
    /// never grows from a smaller value, and it does not overflow (KD-NC10 of
    /// [`crate::ntrip`]).
    pub(crate) fn grow(&mut self) {
        if self.interval > GROW_ABOVE {
            let millis = self.interval.as_millis() * GROW_NUMERATOR / GROW_DENOMINATOR;
            self.interval = Duration::from_millis(u64::try_from(millis).unwrap_or(u64::MAX));
        }
    }

    /// Sets the interval back to the value of the options.
    pub(crate) fn reset_interval(&mut self) {
        self.interval = self.base;
    }

    /// True when a connect try is allowed at `now`.
    pub(crate) fn may_connect(&self, now: Instant) -> bool {
        match self.disconnect {
            Some(time) => now.saturating_duration_since(time) >= self.wait,
            None => true,
        }
    }

    /// The connection is made at `now`.
    pub(crate) fn connected(&mut self, now: Instant) {
        self.activity = Some(now);
    }

    /// `count` bytes moved at `now`; nothing for 0.
    pub(crate) fn moved(&mut self, count: usize, now: Instant) {
        if count > 0 {
            self.activity = Some(now);
        }
    }

    /// True when a timeout is set and the connection had no activity for longer than
    /// it at `now`.
    pub(crate) fn inactive(&self, now: Instant) -> bool {
        match (self.timeout, self.activity) {
            (Some(timeout), Some(time)) => now.saturating_duration_since(time) > timeout,
            _ => false,
        }
    }

    /// The connection was closed at `now`: the next try waits the interval.
    pub(crate) fn disconnected(&mut self, now: Instant) {
        self.disconnect = Some(now);
        self.wait = self.interval;
    }

    /// The name lookup failed at `now`: the next try waits the options value, also when
    /// the interval grew (KD-TC9).
    pub(crate) fn name_error(&mut self, now: Instant) {
        self.disconnect = Some(now);
        self.wait = self.base;
    }
}

/// One accepted client of the server. `S` is the socket: a `TcpStream`, or a fake in
/// the unit tests.
#[derive(Debug)]
pub(crate) struct Client<S = TcpStream, P = ()> {
    /// The socket, in no-wait mode.
    pub(crate) socket: S,
    /// The IP address text of the peer, without the port.
    pub(crate) address: String,
    pub(crate) phase: P,
}

/// Native receive boundary, also used by deterministic server tests.
pub(crate) trait ServerSocket: NoWait + Read {
    fn peek(&mut self, buffer: &mut [u8]) -> std::io::Result<usize>;
}

impl ServerSocket for TcpStream {
    fn peek(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        TcpStream::peek(self, buffer)
    }
}

impl<S: ServerSocket, P> Client<S, P> {
    pub(crate) fn read(&mut self, buffer: &mut [u8], peek: bool) -> Result<usize, Error> {
        let result = if peek {
            self.socket.peek(buffer)
        } else {
            self.socket.read(buffer)
        };
        map_read_result(buffer.len(), result, DISCONNECTED_TEXT)
    }
}

/// First positive selected slot wins. Observed EOF/error frees that slot now.
pub(crate) fn read_clients<S: ServerSocket, P>(
    slots: &mut [Option<Client<S, P>>],
    buffer: &mut [u8],
    selected: impl Fn(&P) -> bool,
) -> (usize, bool) {
    let mut closed = false;
    for slot in slots {
        let Some(client) = slot.as_mut().filter(|client| selected(&client.phase)) else {
            continue;
        };
        match client.read(buffer, false) {
            Ok(0) => {}
            Ok(count) => return (count, closed),
            Err(_) => {
                *slot = None;
                closed = true;
            }
        }
    }
    (0, closed)
}

/// Shared listener and connection slots. Protocol metadata dies with its socket.
#[derive(Debug)]
pub(crate) struct ServerSockets<P> {
    listener: TcpListener,
    pub(crate) slots: Vec<Option<Client<TcpStream, P>>>,
}

impl<P> ServerSockets<P> {
    pub(crate) fn bind(address: SocketAddr) -> Result<Self, Error> {
        let listener = TcpListener::bind(address).map_err(|error| Error::Open {
            path: address.to_string(),
            error,
        })?;
        listener.set_nonblocking(true)?;
        let mut slots = Vec::with_capacity(MAX_CLIENTS);
        slots.resize_with(MAX_CLIENTS, || None);
        Ok(Self { listener, slots })
    }

    pub(crate) fn local_addr(&self) -> Result<SocketAddr, Error> {
        Ok(self.listener.local_addr()?)
    }

    /// `finite` also bounds setup failures and interrupted accepts for protocol peers.
    pub(crate) fn accept_clients(
        &mut self,
        finite: bool,
        mut phase: impl FnMut(&TcpStream) -> P,
    ) -> std::io::Result<()> {
        let mut attempts = 0;
        while let Some(index) = self.slots.iter().position(Option::is_none) {
            if finite && attempts >= MAX_CLIENTS {
                break;
            }
            attempts += 1;
            match self.listener.accept() {
                Ok((socket, peer)) => {
                    // Accepted socket mode differs by system. Always set it.
                    if socket.set_nonblocking(true).is_err() {
                        continue;
                    }
                    let _ = set_socket_options(&socket);
                    self.slots[index] = Some(Client {
                        phase: phase(&socket),
                        socket,
                        address: peer.ip().to_string(),
                    });
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    pub(crate) fn message(&self, selected: impl Fn(&P) -> bool) -> String {
        let mut clients = self.slots.iter().flatten().filter(|c| selected(&c.phase));
        match clients.next() {
            None => WAITING_MESSAGE.to_owned(),
            Some(first) => match clients.count() {
                0 => first.address.clone(),
                others => format!("{} clients", others + 1),
            },
        }
    }
}

/// Writes `bytes` to each client in slot order with [`send_block`] and closes each
/// client that gives `Err`. A client that took nothing stays. Gives the largest count
/// that one client took and whether a client was closed.
fn write_clients<S: NoWait>(
    slots: &mut [Option<Client<S>>],
    bytes: &[u8],
    timeout: Duration,
) -> (usize, bool) {
    let mut largest = 0;
    let mut closed = false;
    for slot in slots {
        let Some(client) = slot.as_mut() else {
            continue;
        };
        match send_block(&mut client.socket, bytes, timeout) {
            Ok(count) => largest = largest.max(count),
            Err(_) => {
                *slot = None;
                closed = true;
            }
        }
    }
    (largest, closed)
}

/// A TCP server stream: listens on one address, keeps at most 32 clients.
///
/// A `read` takes the first client that has data, in slot order; a client that is at
/// its end or has an error is closed in the same call and its slot is free at once.
/// Known differences: KD-TC1, KD-TC3, KD-TC4, KD-TC5 and KD-TC7 in the
/// [module documentation](self).
#[derive(Debug)]
pub struct TcpServerStream {
    sockets: ServerSockets<()>,
    message: String,
    /// Longest wait for the rest of a block (KD-TC4).
    timeout: Duration,
    activity: Activity,
    failure: Failure,
}

impl TcpServerStream {
    /// Listens on `address`. The listener is in no-wait mode. The timeout of `options`
    /// (10 s when `None` or 0) is the longest wait for the rest of a block (KD-TC4).
    ///
    /// # Errors
    ///
    /// - [`Error::Open`]: the address cannot be bound (RTKLIB-EX gives
    ///   `bind error (<errno>) : <port>`). Holds the address text.
    /// - [`Error::Io`]: the listener cannot be set to no-wait mode, or the timeout is
    ///   too large for an `Instant`.
    pub fn bind(address: SocketAddr, options: &StreamOptions) -> Result<Self, Error> {
        let sockets = ServerSockets::bind(address)?;
        let timeout = options.wait_limit();
        deadline_after(timeout)?;
        Ok(TcpServerStream {
            sockets,
            message: WAITING_MESSAGE.to_owned(),
            timeout,
            activity: Activity::default(),
            failure: Failure::default(),
        })
    }

    /// The address that the server listens on. Useful when the port was 0.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the system gives no address.
    pub fn local_addr(&self) -> Result<SocketAddr, Error> {
        self.sockets.local_addr()
    }

    /// Accepts the clients that wait, while a slot is free: with 32 clients nothing is
    /// accepted and the others wait in the listen queue.
    fn accept_clients(&mut self) -> Result<(), Error> {
        if let Err(error) = self.sockets.accept_clients(false, |_| ()) {
            return Err(self.accept_failed(&error));
        }
        self.update_message();
        Ok(())
    }

    /// Keeps the failure of an `accept` (KD-TC7) and gives it back.
    fn accept_failed(&mut self, error: &std::io::Error) -> Error {
        let failed = io_error(error.kind(), &format!("accept error ({error})"));
        self.failure.keep(failed)
    }

    /// Makes the message from the clients.
    fn update_message(&mut self) {
        self.message = self.sockets.message(|_| true);
    }
}

impl ByteStream for TcpServerStream {
    /// Reads from the first client that has data, in slot order. New clients are
    /// accepted first. A client at its end or with an error is closed in this call.
    /// With no data the call waits the poll time (10 ms) and gives `Ok(0)`.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] after a failed accept (KD-TC7).
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.failure.check()?;
        self.accept_clients()?;
        let (count, closed) = read_clients(&mut self.sockets.slots, buffer, |_| true);
        if closed {
            self.update_message();
        }
        if count > 0 {
            self.activity.moved(count);
        } else {
            thread::sleep(POLL_TIME);
        }
        Ok(count)
    }

    /// Writes `bytes` to every client in slot order and gives the largest count that
    /// one client took. New clients are accepted first. A client that takes none of
    /// the block stays; a client that takes a part gets the rest with a wait of at
    /// most the timeout; a client with an error or a timeout is closed and the others
    /// go on (KD-TC4). Each client that takes a part has its own wait, so one call may
    /// take up to 32 times the timeout (320 s with a timeout of 10 s). No client:
    /// `Ok(0)`.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] after a failed accept (KD-TC7). A failed client is no error.
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.failure.check()?;
        self.accept_clients()?;
        let (largest, closed) = write_clients(&mut self.sockets.slots, bytes, self.timeout);
        if closed {
            self.update_message();
        }
        self.activity.moved(largest);
        Ok(largest)
    }

    /// `Waiting` with no client, else `Connected`, or `Active` when data moved in the
    /// last 200 ms. `Error` after a failed accept.
    fn state(&self) -> StreamState {
        if self.failure.is_set() {
            StreamState::Error
        } else if self.sockets.slots.iter().all(Option::is_none) {
            StreamState::Waiting
        } else {
            self.activity.state(StreamState::Connected)
        }
    }

    /// The message: `waiting...` with no client, the address of the client with one,
    /// `<n> clients` with more; the failure text after a failed accept.
    fn message(&self) -> Option<String> {
        match self.failure.text() {
            Some(text) => Some(text.to_owned()),
            None => Some(self.message.clone()),
        }
    }
}

/// A TCP client stream: connects to a host and a port, and connects again after the
/// peer closed or the connection was silent too long.
///
/// It connects inside its first `read` or `write`, as the open of RTKLIB-EX makes no
/// connect, and again after the reconnect interval of the options. A failed connect
/// is no error of `read` or `write`: the state is [`StreamState::Waiting`] and
/// `message()` names the failure, as RTKLIB-EX keeps trying. With a timeout set, a
/// connection with no data moved for that time is closed and connected again. Known
/// differences: KD-TC1, KD-TC2, KD-TC5, KD-TC6, KD-TC8 and KD-TC9 in the
/// [module documentation](self).
#[derive(Debug)]
pub struct TcpClientStream {
    host: String,
    port: u16,
    /// Longest wait of one connect: the options timeout, 10 s when `None` or 0.
    connect_timeout: Duration,
    socket: Option<TcpStream>,
    reconnect: Reconnect,
    message: Option<String>,
    activity: Activity,
}

impl TcpClientStream {
    /// Makes the stream. It connects at its first `read` or `write`.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the timeout of `options` is too large for an `Instant`.
    pub fn new(host: &str, port: u16, options: &StreamOptions) -> Result<Self, Error> {
        let connect_timeout = options.wait_limit();
        deadline_after(connect_timeout)?;
        Ok(TcpClientStream {
            host: host.to_owned(),
            port,
            connect_timeout,
            socket: None,
            reconnect: Reconnect::new(options),
            message: None,
            activity: Activity::default(),
        })
    }

    /// True when the connection is made.
    pub(crate) fn is_connected(&self) -> bool {
        self.socket.is_some()
    }

    /// Closes the connection, keeps `message` and starts the reconnect wait. For the
    /// NTRIP layer.
    pub(crate) fn disconnect(&mut self, message: String) {
        self.close(message, Instant::now());
    }

    /// Replaces the status text. RTKLIB-EX has one text buffer for the TCP and the
    /// NTRIP layer.
    pub(crate) fn set_message(&mut self, message: String) {
        self.message = Some(message);
    }

    /// The reconnect rules, for the NTRIP layer.
    pub(crate) fn reconnect_mut(&mut self) -> &mut Reconnect {
        &mut self.reconnect
    }

    /// Closes the connection and keeps `message`.
    fn close(&mut self, message: String, now: Instant) {
        self.socket = None;
        self.message = Some(message);
        self.reconnect.disconnected(now);
    }

    /// Makes sure that the stream is connected. Gives true when it is. A connection
    /// with no activity for too long is closed first (message `timeout`). A lookup and
    /// a connect are tried only when the reconnect interval has passed since the last
    /// disconnect or failed lookup (KD-TC9). A name error and a connect error give
    /// `address error (<host>)` and `connect error (<error text>)` and no `Err`.
    pub(crate) fn ready(&mut self) -> bool {
        let now = Instant::now();
        if self.socket.is_some() {
            if self.reconnect.inactive(now) {
                self.close("timeout".to_owned(), now);
                return false;
            }
            return true;
        }
        if !self.reconnect.may_connect(now) {
            return false;
        }
        let addresses = match lookup(&self.host, self.port) {
            Ok(addresses) if !addresses.is_empty() => addresses,
            _ => {
                self.message = Some(format!("address error ({})", self.host));
                self.reconnect.name_error(now);
                return false;
            }
        };
        let connected = deadline_after(self.connect_timeout)
            .and_then(|deadline| connect_first(&addresses, deadline))
            .inspect(|socket| {
                // Known difference KD-TC1 of the module documentation: a failed
                // `TCP_NODELAY` gives no message here; RTKLIB-EX writes one and keeps
                // the socket.
                let _ = set_socket_options(socket);
            });
        match connected {
            Ok(socket) => {
                self.socket = Some(socket);
                self.message = Some(self.host.clone());
                self.reconnect.connected(Instant::now());
                true
            }
            Err(error) => {
                let text = match error {
                    Error::Io(error) => error.to_string(),
                    other => other.to_string(),
                };
                self.message = Some(format!("connect error ({text})"));
                false
            }
        }
    }

    /// Nonwaiting read or positive-size health peek of this connection only. Never
    /// connects. Restores blocking mode even after EOF or a native error.
    pub(crate) fn read_prepared(&mut self, buffer: &mut [u8], peek: bool) -> usize {
        use std::io::Read;
        let Some(socket) = self.socket.as_mut() else {
            return 0;
        };
        let result = receive_now(socket, buffer, |socket, buffer| {
            if peek {
                socket.peek(buffer)
            } else {
                socket.read(buffer)
            }
        });
        match result {
            Ok(count) => {
                if !peek {
                    self.reconnect.moved(count, Instant::now());
                    self.activity.moved(count);
                }
                count
            }
            Err(error) => {
                let message = match error {
                    Error::Io(error) if error.kind() == ErrorKind::UnexpectedEof => {
                        DISCONNECTED_TEXT.to_owned()
                    }
                    other => format!("recv error ({other})"),
                };
                self.disconnect(message);
                0
            }
        }
    }

    /// Bounded write on this prepared socket only. Incomplete writes close it; the
    /// accepted prefix remains visible to the source data counter.
    pub(crate) fn write_prepared(&mut self, bytes: &[u8]) -> usize {
        let Some(socket) = self.socket.as_mut() else {
            return 0;
        };
        let (count, result) = write_counted(socket, self.connect_timeout, bytes);
        self.reconnect.moved(count, Instant::now());
        if let Err(error) = result {
            self.disconnect(format!("send error ({error})"));
        }
        count
    }
}

impl ByteStream for TcpClientStream {
    /// Reads bytes. Connects first when it is due. The end of the stream (the peer
    /// closed) gives `Ok(0)` and the message `disconnected`; a read error gives
    /// `Ok(0)` and `recv error (<error text>)`. Both set the state `Waiting`, and
    /// the stream connects again after the reconnect interval. Not connected: waits
    /// the poll time (10 ms), gives `Ok(0)`. Connected with no data: the call gives
    /// `Ok(0)` after the poll time; it sleeps between receives without wait.
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if !self.ready() {
            thread::sleep(POLL_TIME);
            return Ok(0);
        }
        let Some(socket) = self.socket.as_mut() else {
            return Ok(0);
        };
        match receive_within(socket, buffer, POLL_TIME) {
            Ok(count) => {
                self.reconnect.moved(count, Instant::now());
                self.activity.moved(count);
                Ok(count)
            }
            Err(Error::Io(error)) => {
                let message = if error.kind() == ErrorKind::UnexpectedEof {
                    DISCONNECTED_TEXT.to_owned()
                } else {
                    format!("recv error ({error})")
                };
                self.close(message, Instant::now());
                Ok(0)
            }
            Err(other) => Err(other),
        }
    }

    /// Writes bytes with one write without wait. Connects first when it is due. Gives
    /// the bytes that the socket took, maybe a part, maybe 0; the rest is not sent
    /// again. An error gives `Ok(0)` and `send error (<error text>)`, and the stream
    /// connects again after the reconnect interval.
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        if bytes.is_empty() || !self.ready() {
            return Ok(0);
        }
        let Some(socket) = self.socket.as_mut() else {
            return Ok(0);
        };
        let result = send_nowait(socket, bytes);
        match result {
            Ok(count) => {
                self.reconnect.moved(count, Instant::now());
                self.activity.moved(count);
                Ok(count)
            }
            Err(error) => {
                self.close(format!("send error ({error})"), Instant::now());
                Ok(0)
            }
        }
    }

    /// `Waiting` until connected, then `Connected`, or `Active` when data moved in the
    /// last 200 ms (KD-TC8).
    fn state(&self) -> StreamState {
        match self.socket {
            Some(_) => self.activity.state(StreamState::Connected),
            None => StreamState::Waiting,
        }
    }

    /// The last status text: the host after a connect, `address error (<host>)`,
    /// `connect error (<error text>)`, `timeout`, `disconnected`, `recv error (...)` or
    /// `send error (...)`. `None` before the first try.
    fn message(&self) -> Option<String> {
        self.message.clone()
    }
}

/// One write to a socket without wait. `WouldBlock` gives 0 bytes. The socket waits
/// again after the call.
fn send_nowait<S: NoWait>(socket: &mut S, bytes: &[u8]) -> std::io::Result<usize> {
    socket.set_no_wait(true)?;
    // `None` (no room) and `Some(0)` both keep the connection.
    let result = write_now(socket, bytes).map(Option::unwrap_or_default);
    socket.set_no_wait(false)?;
    result
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod source_write_tests;
