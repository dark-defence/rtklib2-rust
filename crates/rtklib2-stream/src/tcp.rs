//! The TCP server stream and the TCP client stream.
//!
//! [`TcpServerStream`] is the port of the C functions `opentcpsvr`, `accsock`,
//! `waittcpsvr`, `readtcpsvr`, `writetcpsvr`, `statetcpsvr` and `updatetcpsvr`
//! (`src/stream.c` lines 1229, 1289, 1326, 1338, 1365, 1392 and 1266). It listens on
//! one address and keeps at most 32 clients (`MAXCLI`, line 104). [`TcpClientStream`]
//! is the port of `opentcpcli`, `waittcpcli`, `readtcpcli`, `writetcpcli` and
//! `statetcpcli` (lines 1462, 1492, 1516, 1540 and 1561). `Reconnect` is the one owner
//! of the reconnect and inactivity rules of the client kinds (C `consock` line 1431,
//! `waittcpcli` line 1492, `discontcp` line 1219).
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
//!   rest with a wait of at most the timeout of the options (10 s when `None` or 0);
//!   then it is closed and the other clients go on. C writes to these sockets with a
//!   blocking `send` and no send timeout (`src/stream.c:1019-1026`, 1140): when
//!   `select` reports room and the block does not fit, C waits until that client
//!   reads, and its whole stream server waits with it (one thread for all streams,
//!   `src/streamsvr.c:503-554`; its stop waits for the thread, `src/streamsvr.c:751`).
//!   A client whose socket is full gets nothing of the block and stays, as in C
//!   (`src/stream.c:1136-1138`). C asks `select` whether the socket is writable; the
//!   port tries a write without wait, so for a socket with a little room C may skip a
//!   block that the port sends with the wait above (not checked by a run).
//! - KD-TC5: an error text holds the text of the std error. C prints a number
//!   (for example `accept error (<n>)`, `accsock` line 1306).
//! - KD-TC6: `TcpClientStream` tries each address of the host name in order, IPv4 and
//!   IPv6, until one connects (same rule as KD-NC5 of [`crate::ntrip`]). C takes
//!   the first IPv4 address (`gentcp` lines 1170, 1201 and 1211).
//! - KD-TC7: a failed `accept` that is not "no client waiting": from then on `read`
//!   and `write` give `Err`, the state is [`StreamState::Error`] and `message()` is
//!   `accept error (<error text>)`. C closes the listener, sets the state 0 and the
//!   message `accept error (<n>)`, and reads and writes nothing more (`accsock`
//!   lines 1305-1310, `waittcpsvr` line 1330).
//! - KD-TC8: the state of `TcpClientStream` is [`StreamState::Waiting`] from a
//!   disconnect or a failed name lookup until it is connected. C has 0 after a
//!   disconnect until the next call makes a socket (`discontcp` line 1224, `waittcpcli`
//!   lines 1498-1499), and keeps 0 while the name lookup fails (`gentcp` line 1206).
//! - KD-TC9: `TcpClientStream` looks the host name up right before each connect try,
//!   and after a disconnect or a failed lookup that try waits the reconnect interval.
//!   C looks the name up each time it makes a socket (`waittcpcli` lines 1498-1499,
//!   `gentcp` line 1201): at the first call after a disconnect, and at each call while
//!   the lookup fails, where each failure sets the disconnect time again (`gentcp`
//!   lines 1206-1208); it waits the interval from that time only before the connect
//!   (`consock` lines 1438-1441). After failed lookups C connects one interval after
//!   the last failed one, and the port connects up to one interval earlier, at its
//!   first lookup that works (read from the code, not checked by a run). The bytes are
//!   the same. A lookup at each call would ask the name server up to 100 times a
//!   second (one call each poll time of 10 ms).

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::thread;
use std::time::{Duration, Instant};

use crate::Error;
use crate::read_result::map_read_result;
use crate::stream::{Activity, ByteStream, Failure, POLL_TIME, StreamOptions, StreamState};

/// An interval above this grows after a source table answer (C `src/stream.c` line
/// 1710: `tirecon>300000`).
const GROW_ABOVE: Duration = Duration::from_millis(300_000);
/// The growth is `interval * 5 / 4` (C `src/stream.c` line 1710).
const GROW_NUMERATOR: u128 = 5;
/// See [`GROW_NUMERATOR`].
const GROW_DENOMINATOR: u128 = 4;

/// Most clients of a TCP server (`MAXCLI`, `src/stream.c` line 104).
pub(crate) const MAX_CLIENTS: usize = 32;

/// Text of the server message with no client (`updatetcpsvr`, `src/stream.c` line
/// 1282).
const WAITING_MESSAGE: &str = "waiting...";

/// Text that `read` of a client gives at the end of its stream (`readtcpcli`,
/// `src/stream.c` line 1530; the server closes the client with no message).
const DISCONNECTED_TEXT: &str = "disconnected";

/// Smallest read or write timeout of a socket. A std socket refuses a zero timeout.
pub(crate) const MIN_READ_TIMEOUT: Duration = Duration::from_millis(1);

/// Most bytes that one socket write gets: the default buffer of the C stream server,
/// which reads and writes at most that many bytes per call (`opts[3]`,
/// `app/consapp/str2str/str2str.c:295`; `src/streamsvr.c:507`, 515). It bounds each
/// hand-off to the system (KD-NC7 of `rtklib2_stream::ntrip`).
pub(crate) const WRITE_CHUNK: usize = 32_768;

/// Sets the options of a connected socket: `TCP_NODELAY` (`setsock`, `src/stream.c`
/// line 1037). The buffer sizes are KD-TC1.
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

/// One write without wait, the port of C `send_nb` (`src/stream.c` lines 1126-1147).
/// Gives `None` when the socket has no room (`WouldBlock`; C lines 1136-1138), else
/// the bytes that the socket took, maybe 0. `Interrupted`: write again. The caller
/// sets the no-wait mode.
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
///   `Ok(0)`, the client stays and gets nothing of this block (C `send_nb` lines
///   1136-1138). `Interrupted`: write again. `Ok(0)` from the socket: `Err` of kind
///   `WriteZero`. Another error: `Err`.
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
/// name error is told from a connect error (C `gentcp` lines 1201-1209 against
/// `consock` lines 1443-1449).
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
/// `0.0.0.0` (C binds `INADDR_ANY` when the stream text has no host, `gentcp` lines
/// 1169-1171; the parser rejects a host in a `tcpsvr` text).
pub(crate) fn server_address(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))
}

/// The reconnect and inactivity rules of the TCP client kinds. All methods take the
/// time as an argument.
///
/// - A first try is allowed at once (`tcon` 0, `opentcpcli` line 1478).
/// - After a disconnect the next try, lookup and connect, waits the interval from that
///   time; after a failed name lookup it waits the options value (`discontcp` lines
///   1219-1227 take the interval, `gentcp` line 1207 takes `ticonnect`; `consock` lines
///   1438-1441). C waits only before the connect and looks the name up again at each
///   call while it fails (KD-TC9).
/// - A failed connect changes nothing: the next call tries again (`consock` lines
///   1444-1449).
/// - Data that moved in a read or a write count as activity (`readtcpcli` line 1535,
///   `writetcpcli` line 1556); `timeout` with no activity is inactivity (`waittcpcli`
///   lines 1505-1506, strict "longer than").
/// - The NTRIP client makes the interval 5/4 as long after a source table answer to a
///   mountpoint request when it is above 300000 ms, and sets it back to the options
///   value after a good answer (`src/stream.c` lines 1694 and 1710).
#[derive(Clone, Debug)]
pub(crate) struct Reconnect {
    /// Wait between a disconnect and the next try. Starts as `base`; the NTRIP client
    /// changes it (C `tirecon`).
    interval: Duration,
    /// The `options.reconnect` value (C `ticonnect`).
    base: Duration,
    /// Wait of the next try from `disconnect`: `interval` after a disconnect, `base`
    /// after a failed name lookup (C `discontcp` line 1225, `gentcp` line 1207).
    wait: Duration,
    /// Inactivity timeout (`options.timeout`); `None` or 0: no timeout.
    timeout: Option<Duration>,
    /// When the last disconnect or name error happened (C `tdis`).
    disconnect: Option<Instant>,
    /// When data moved last, or the connect time (C `svr.tact`).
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

    /// Makes the interval 5/4 as long when it is above 300000 ms (C `src/stream.c`
    /// line 1710, integer ms). It never grows from a smaller value, and it does not
    /// overflow (KD-NC10 of [`crate::ntrip`]).
    pub(crate) fn grow(&mut self) {
        if self.interval > GROW_ABOVE {
            let millis = self.interval.as_millis() * GROW_NUMERATOR / GROW_DENOMINATOR;
            self.interval = Duration::from_millis(u64::try_from(millis).unwrap_or(u64::MAX));
        }
    }

    /// Sets the interval back to the value of the options (C line 1694).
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

    /// The connection is made at `now` (C line 1458).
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

    /// The connection was closed at `now`: the next try waits the interval (C
    /// `discontcp` line 1225).
    pub(crate) fn disconnected(&mut self, now: Instant) {
        self.disconnect = Some(now);
        self.wait = self.interval;
    }

    /// The name lookup failed at `now`: the next try waits the options value, also when
    /// the interval grew (C `gentcp` line 1207 sets `tcon=ticonnect`; KD-TC9).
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
    /// The IP address text of the peer, without the port (C `inet_ntoa`, line 1317).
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
/// client that gives `Err` (C `writetcpsvr` lines 1373-1388). A client that took
/// nothing stays (C `send_nb` lines 1136-1138). Gives the largest count that one
/// client took and whether a client was closed.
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
    /// - [`Error::Open`]: the address cannot be bound (C
    ///   `bind error (<errno>) : <port>`, `src/stream.c` line 1192). Holds the address
    ///   text.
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

    /// Accepts the clients that wait, while a slot is free (C `waittcpsvr` line 1332,
    /// `accsock` lines 1298-1304: with 32 clients nothing is accepted and the others
    /// wait in the listen queue).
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

    /// Makes the message from the clients (C `updatetcpsvr`, lines 1275-1286).
    fn update_message(&mut self) {
        self.message = self.sockets.message(|_| true);
    }
}

impl ByteStream for TcpServerStream {
    /// Reads from the first client that has data, in slot order. New clients are
    /// accepted first (C `readtcpsvr` line 1344). A client at its end or with an error
    /// is closed in this call. With no data the call waits the poll time (10 ms) and
    /// gives `Ok(0)`.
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

    /// Writes `bytes` to every client in slot order (C `writetcpsvr`, line 1365) and
    /// gives the largest count that one client took (lines 1385 and 1389). New clients
    /// are accepted first. A client that takes none of the block stays; a client that
    /// takes a part gets the rest with a wait of at most the timeout; a client with an
    /// error or a timeout is closed and the others go on (KD-TC4). Each client that
    /// takes a part has its own wait, so one call may take up to 32 times the timeout
    /// (320 s with a timeout of 10 s). No client: `Ok(0)`.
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
    /// last 200 ms (C `updatetcpsvr` lines 1280-1285). `Error` after a failed accept.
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
    /// `<n> clients` with more (C `updatetcpsvr` lines 1282 and 1286); the failure
    /// text after a failed accept.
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
/// It connects inside its first `read` or `write`, as C `opentcpcli` does no connect
/// (line 1462), and again after the reconnect interval of the options. A failed connect
/// is no error of `read` or `write`: the state is [`StreamState::Waiting`] and
/// `message()` names the failure, as C keeps trying. With a timeout set, a connection
/// with no data moved for that time is closed and connected again (C `waittcpcli`, line
/// 1492). Known differences: KD-TC1, KD-TC2, KD-TC5, KD-TC6, KD-TC8 and KD-TC9 in the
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

    /// True when the connection is made (C `svr.state` at least 2).
    pub(crate) fn is_connected(&self) -> bool {
        self.socket.is_some()
    }

    /// Closes the connection, keeps `message` and starts the reconnect wait (C
    /// `discontcp`, line 1219). For the NTRIP layer.
    pub(crate) fn disconnect(&mut self, message: String) {
        self.close(message, Instant::now());
    }

    /// Replaces the status text. C has one text buffer for the TCP and the NTRIP layer
    /// (`msg` of `readntrip` and `readtcpcli`).
    pub(crate) fn set_message(&mut self, message: String) {
        self.message = Some(message);
    }

    /// The reconnect rules, for the NTRIP layer (C `tirecon`).
    pub(crate) fn reconnect_mut(&mut self) -> &mut Reconnect {
        &mut self.reconnect
    }

    /// Closes the connection and keeps `message` (C `discontcp`, line 1219).
    fn close(&mut self, message: String, now: Instant) {
        self.socket = None;
        self.message = Some(message);
        self.reconnect.disconnected(now);
    }

    /// Makes sure that the stream is connected, as C `waittcpcli` (line 1492). Gives
    /// true when it is. A connection with no activity for too long is closed first
    /// (message `timeout`). A lookup and a connect are tried only when the reconnect
    /// interval has passed since the last disconnect or failed lookup (KD-TC9). A name
    /// error and a connect error give `address error (<host>)` and
    /// `connect error (<error text>)` (C lines 1202 and 1445) and no `Err`.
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
            .and_then(|socket| {
                // C only writes a message for a failed option (`setsock`, line 1039).
                let _ = set_socket_options(&socket);
                socket.set_read_timeout(Some(POLL_TIME))?;
                Ok(socket)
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
        let result = (|| -> Result<usize, Error> {
            socket.set_nonblocking(true)?;
            let read = if peek {
                socket.peek(buffer)
            } else {
                socket.read(buffer)
            };
            let restored = socket.set_nonblocking(false);
            let count = map_read_result(buffer.len(), read, DISCONNECTED_TEXT)?;
            restored?;
            Ok(count)
        })();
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
    /// Reads bytes (C `readtcpcli`, line 1516). Connects first when it is due. The end
    /// of the stream (the peer closed) gives `Ok(0)` and the message `disconnected`; a
    /// read error gives `Ok(0)` and `recv error (<error text>)` (lines 1527 and 1530).
    /// Both set the state `Waiting`, and the stream connects again after the reconnect
    /// interval. Not connected: waits the poll time (10 ms), gives `Ok(0)`.
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if !self.ready() {
            thread::sleep(POLL_TIME);
            return Ok(0);
        }
        let Some(socket) = self.socket.as_mut() else {
            return Ok(0);
        };
        let result = std::io::Read::read(socket, buffer);
        match map_read_result(buffer.len(), result, DISCONNECTED_TEXT) {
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

    /// Writes bytes with one write without wait (C `writetcpcli`, line 1540). Connects
    /// first when it is due. Gives the bytes that the socket took, maybe a part, maybe
    /// 0; the rest is not sent again (C line 1140). An error gives `Ok(0)` and
    /// `send error (<error text>)`, and the stream connects again after the reconnect
    /// interval (lines 1551 and 1553).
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

/// One write to a socket without wait. `WouldBlock` gives 0 bytes (C `send_nb` lines
/// 1136-1138). The socket waits again after the call.
fn send_nowait<S: NoWait>(socket: &mut S, bytes: &[u8]) -> std::io::Result<usize> {
    socket.set_no_wait(true)?;
    // `None` (no room) and `Some(0)` both keep the connection (C lines 1548-1558).
    let result = write_now(socket, bytes).map(Option::unwrap_or_default);
    socket.set_no_wait(false)?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::DEFAULT_TIMEOUT;
    use std::collections::VecDeque;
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

    fn new_server() -> (TcpServerStream, SocketAddr) {
        let address: SocketAddr = "127.0.0.1:0".parse().expect("address");
        let server = TcpServerStream::bind(address, &StreamOptions::default()).expect("bind");
        let local = server.local_addr().expect("local address");
        (server, local)
    }

    /// Reads until `count` bytes came, or the limit. Gives the bytes.
    fn read_bytes(server: &mut TcpServerStream, count: usize) -> Vec<u8> {
        let end = Instant::now() + WAIT_LIMIT;
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 64];
        while bytes.len() < count && Instant::now() < end {
            let read = server.read(&mut buffer).expect("read");
            bytes.extend_from_slice(&buffer[..read]);
        }
        bytes
    }

    /// Reads until the message is `text`, or the limit. Gives true when it is.
    fn read_until_message(server: &mut TcpServerStream, text: &str) -> bool {
        let end = Instant::now() + WAIT_LIMIT;
        let mut buffer = [0u8; 64];
        while Instant::now() < end {
            assert_eq!(
                server.read(&mut buffer).expect("read"),
                0,
                "no data expected"
            );
            if server.message().as_deref() == Some(text) {
                return true;
            }
        }
        false
    }

    // Instants are made from one `Instant::now()` plus offsets, so no test depends on
    // the speed of the runner. Expected values are the comparisons of C `consock`
    // lines 1438-1441 and `waittcpcli` lines 1505-1506 (`>` strict for inactivity,
    // "not under the interval" for the reconnect wait).
    #[test]
    fn reconnect_first_try_at_once() {
        let reconnect = Reconnect::new(&StreamOptions::default());
        assert!(reconnect.may_connect(Instant::now()));
    }

    #[test]
    fn interval_grows_only_above_300000_ms_and_resets() {
        // C `src/stream.c` line 1710: `if (tirecon>300000) tirecon=tirecon*5/4`, int ms.
        let options = StreamOptions {
            reconnect: Duration::from_millis(300_000),
            ..StreamOptions::default()
        };
        let mut rule = Reconnect::new(&options);
        rule.grow();
        assert_eq!(rule.interval, Duration::from_millis(300_000));
        rule.interval = Duration::from_millis(400_000);
        rule.grow();
        assert_eq!(rule.interval, Duration::from_millis(500_000));
        rule.grow();
        assert_eq!(rule.interval, Duration::from_millis(625_000));
        // 5/4 of an odd value cuts the ms (int math): 300001 * 5 / 4 = 375001.
        rule.interval = Duration::from_millis(300_001);
        rule.grow();
        assert_eq!(rule.interval, Duration::from_millis(375_001));
        rule.reset_interval();
        assert_eq!(rule.interval, Duration::from_millis(300_000));
    }

    #[test]
    fn reconnect_waits_interval_after_disconnect_and_name_error() {
        let ms = Duration::from_millis;
        let options = StreamOptions {
            reconnect: ms(200),
            ..StreamOptions::default()
        };
        let t = Instant::now();
        let mut after_disconnect = Reconnect::new(&options);
        after_disconnect.disconnected(t);
        let mut after_name_error = Reconnect::new(&options);
        after_name_error.name_error(t);
        for reconnect in [&after_disconnect, &after_name_error] {
            assert!(!reconnect.may_connect(t));
            assert!(!reconnect.may_connect(t + ms(199)));
            assert!(reconnect.may_connect(t + ms(200)));
            assert!(reconnect.may_connect(t + ms(900)));
        }
    }

    #[test]
    fn reconnect_inactivity_is_strict_and_counts_moved_bytes() {
        let ms = Duration::from_millis;
        let options = StreamOptions {
            timeout: Some(ms(300)),
            ..StreamOptions::default()
        };
        let t = Instant::now();
        let mut reconnect = Reconnect::new(&options);
        reconnect.connected(t);
        assert!(!reconnect.inactive(t + ms(300)));
        assert!(reconnect.inactive(t + ms(301)));
        // Bytes that moved at t+200 ms move the limit; 0 bytes change nothing.
        let mut moved = reconnect.clone();
        moved.moved(5, t + ms(200));
        assert!(!moved.inactive(t + ms(450)));
        assert!(!moved.inactive(t + ms(500)));
        assert!(moved.inactive(t + ms(501)));
        let mut none = reconnect.clone();
        none.moved(0, t + ms(200));
        assert!(none.inactive(t + ms(301)));
    }

    #[test]
    fn reconnect_without_timeout_is_never_inactive() {
        let options = StreamOptions {
            timeout: None,
            ..StreamOptions::default()
        };
        let t = Instant::now();
        let mut reconnect = Reconnect::new(&options);
        reconnect.connected(t);
        assert!(!reconnect.inactive(t + Duration::from_secs(100_000)));
    }

    #[test]
    fn name_error_waits_the_options_value_after_growth() {
        // C `gentcp` line 1207 (`tcon=ticonnect`), `discontcp` line 1225, line 1710.
        let options = StreamOptions {
            reconnect: Duration::from_millis(400_000),
            ..StreamOptions::default()
        };
        let mut rule = Reconnect::new(&options);
        rule.grow();
        assert_eq!(rule.interval, Duration::from_millis(500_000));
        let start = Instant::now();
        rule.name_error(start);
        assert!(!rule.may_connect(start + Duration::from_millis(399_999)));
        assert!(rule.may_connect(start + Duration::from_millis(400_000)));
        rule.disconnected(start);
        assert!(!rule.may_connect(start + Duration::from_millis(499_999)));
        assert!(rule.may_connect(start + Duration::from_millis(500_000)));
    }

    // A failed name lookup (KD-TC9). A NUL byte in the host makes std refuse
    // the name before any name query (read from the std source), so no network is
    // used; the first assert makes a change of std visible.
    #[test]
    fn name_error_waits_the_interval_and_says_why() {
        const HOST: &str = "bad\0name";
        assert!(lookup(HOST, 1).is_err());
        let options = StreamOptions {
            reconnect: Duration::from_secs(10),
            timeout: None,
            ..StreamOptions::default()
        };
        let mut client = TcpClientStream::new(HOST, 1, &options).expect("new");
        let mut buffer = [0u8; 8];
        assert_eq!(client.read(&mut buffer).expect("read"), 0);
        assert_eq!(client.state(), StreamState::Waiting);
        assert_eq!(
            client.message().as_deref(),
            Some("address error (bad\0name)")
        );
        assert!(!client.reconnect.may_connect(Instant::now()));
    }

    // C: 0 is no inactivity timeout (`toinact>0`, `waittcpcli` line 1505).
    #[test]
    fn zero_timeout_is_no_timeout() {
        let options = StreamOptions {
            timeout: Some(Duration::ZERO),
            ..StreamOptions::default()
        };
        let server = TcpServerStream::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), &options)
            .expect("bind");
        assert_eq!(server.timeout, DEFAULT_TIMEOUT);
        let client = TcpClientStream::new("127.0.0.1", 1, &options).expect("new");
        assert_eq!(client.connect_timeout, DEFAULT_TIMEOUT);
        let t = Instant::now();
        let mut reconnect = Reconnect::new(&options);
        reconnect.connected(t);
        assert!(!reconnect.inactive(t + Duration::from_secs(3_600)));
    }

    // Source: C binds `INADDR_ANY`, the address `0.0.0.0:<port>` (`gentcp` lines
    // 1169-1171).
    #[test]
    fn server_address_is_any_address() {
        assert_eq!(server_address(5000).to_string(), "0.0.0.0:5000");
    }

    #[test]
    fn bind_error_is_open_error_with_the_address() {
        let (server, address) = new_server();
        match TcpServerStream::bind(address, &StreamOptions::default()) {
            Err(Error::Open { path, .. }) => assert_eq!(path, address.to_string()),
            other => panic!("unexpected {other:?}"),
        }
        drop(server);
    }

    // A read with no client takes at least the poll time (a sleep is never shorter, so a
    // slow runner cannot fail it). Also: state and message with no client.
    #[test]
    fn read_without_client_waits_poll_time() {
        with_limit(|| {
            let (mut server, _) = new_server();
            let mut buffer = [0u8; 8];
            let start = Instant::now();
            assert_eq!(server.read(&mut buffer).expect("read"), 0);
            assert!(start.elapsed() >= POLL_TIME);
            assert_eq!(server.state(), StreamState::Waiting);
            assert_eq!(server.message().as_deref(), Some("waiting..."));
        });
    }

    // Messages of the server, and the bytes of a client, read in order.
    #[test]
    fn clients_messages_and_bytes_in_order() {
        with_limit(|| {
            let (mut server, address) = new_server();
            let mut a = TcpStream::connect(address).expect("connect a");
            a.write_all(b"abc").expect("write");
            a.write_all(b"def").expect("write");
            assert_eq!(read_bytes(&mut server, 6), b"abcdef");
            assert_eq!(server.message().as_deref(), Some("127.0.0.1"));
            assert!(matches!(
                server.state(),
                StreamState::Connected | StreamState::Active
            ));
            let b = TcpStream::connect(address).expect("connect b");
            assert!(read_until_message(&mut server, "2 clients"));
            // B closes: the read that sees it frees the slot, A stays.
            drop(b);
            assert!(read_until_message(&mut server, "127.0.0.1"));
            a.write_all(b"xyz").expect("write");
            assert_eq!(read_bytes(&mut server, 3), b"xyz");
            drop(a);
            assert!(read_until_message(&mut server, "waiting..."));
            assert_eq!(server.state(), StreamState::Waiting);
        });
    }

    // Selection rule: the first client in slot order with data wins, not the first that
    // sent. B (slot 1) sends before A (slot 0); a wrong rule returns B first (C
    // `readtcpsvr` lines 1346-1361).
    #[test]
    fn read_takes_first_slot_with_data() {
        with_limit(|| {
            let (mut server, address) = new_server();
            let mut a = TcpStream::connect(address).expect("connect a");
            // A must be accepted before B: wait for A's slot.
            assert!(read_until_message(&mut server, "127.0.0.1"));
            let mut b = TcpStream::connect(address).expect("connect b");
            assert!(read_until_message(&mut server, "2 clients"));
            b.write_all(b"bb").expect("write");
            a.write_all(b"aa").expect("write");
            // Wait until both bytes are in the sockets, with no read of the server.
            let end = Instant::now() + WAIT_LIMIT;
            for client in server.sockets.slots.iter().take(2).flatten() {
                let mut byte = [0u8; 1];
                while client.socket.peek(&mut byte).is_err() {
                    assert!(Instant::now() < end, "data did not arrive");
                    thread::sleep(Duration::from_millis(1));
                }
            }
            let mut buffer = [0u8; 8];
            let read = server.read(&mut buffer).expect("read");
            assert_eq!(&buffer[..read], b"aa");
            let read = server.read(&mut buffer).expect("read");
            assert_eq!(&buffer[..read], b"bb");
        });
    }

    // With 32 clients a 33rd is not accepted (its bytes are not read); after one
    // closes, the next call accepts it. Not accepted cannot be faster than a runner,
    // so the first check holds on any speed.
    #[test]
    fn thirty_third_client_waits_for_a_free_slot() {
        with_limit(|| {
            let (mut server, address) = new_server();
            let mut clients: Vec<TcpStream> = Vec::new();
            for _ in 0..MAX_CLIENTS {
                clients.push(TcpStream::connect(address).expect("connect"));
            }
            assert!(read_until_message(&mut server, "32 clients"));
            let mut late = TcpStream::connect(address).expect("connect 33rd");
            late.write_all(b"late").expect("write");
            let mut buffer = [0u8; 16];
            for _ in 0..5 {
                assert_eq!(server.read(&mut buffer).expect("read"), 0);
                assert_eq!(server.message().as_deref(), Some("32 clients"));
            }
            // One of the 32 closes: the read that sees it frees the slot.
            drop(clients.remove(7));
            assert!(read_until_message(&mut server, "31 clients"));
            // A later call accepts the 33rd; no `Err` came back.
            assert_eq!(read_bytes(&mut server, 4), b"late");
            assert_eq!(server.message().as_deref(), Some("32 clients"));
        });
    }

    // The accepted socket has TCP_NODELAY (C `setsock` line 1037). The accepted
    // socket is also in no-wait mode: a read with no data gives `Ok(0)`, it does not
    // block (the macOS accepted socket keeps the listener mode, Linux does not).
    #[test]
    fn accepted_socket_has_nodelay_and_no_wait() {
        with_limit(|| {
            let (mut server, address) = new_server();
            let _client = TcpStream::connect(address).expect("connect");
            assert!(read_until_message(&mut server, "127.0.0.1"));
            let client = server.sockets.slots[0].as_ref().expect("slot");
            assert!(client.socket.nodelay().expect("nodelay"));
            let mut byte = [0u8; 1];
            let error = (&client.socket).read(&mut byte).expect_err("no data");
            assert_eq!(error.kind(), ErrorKind::WouldBlock);
        });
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

    // KD-TC7. The failure of the system `accept` cannot be made on loopback, so the
    // test calls the failure path with a made-up error; the path is the one that
    // `accept_clients` takes for any error but `WouldBlock` and `Interrupted`.
    #[test]
    fn accept_failure_is_kept() {
        with_limit(|| {
            let (mut server, _) = new_server();
            let made_up = std::io::Error::from(ErrorKind::ConnectionAborted);
            let first = server.accept_failed(&made_up);
            let expected = format!("accept error ({made_up})");
            match first {
                Error::Io(ref error) => {
                    assert_eq!(error.kind(), ErrorKind::ConnectionAborted);
                    assert_eq!(error.to_string(), expected);
                }
                ref other => panic!("unexpected {other:?}"),
            }
            assert_eq!(server.state(), StreamState::Error);
            assert_eq!(server.message().as_deref(), Some(expected.as_str()));
            let mut buffer = [0u8; 8];
            for _ in 0..2 {
                match server.read(&mut buffer) {
                    Err(Error::Io(error)) => {
                        assert_eq!(error.kind(), ErrorKind::ConnectionAborted);
                        assert_eq!(error.to_string(), expected);
                    }
                    other => panic!("unexpected {other:?}"),
                }
            }
        });
    }

    /// A socket for the tests: gives the next result of `script` first, else takes each
    /// write whole after `delay`. Records the size of each write and each timeout.
    struct FakeSocket {
        script: VecDeque<std::io::Result<usize>>,
        delay: Duration,
        writes: Vec<usize>,
        timeouts: Vec<Duration>,
        /// The modes that `set_no_wait` got, in order.
        modes: Vec<bool>,
        /// When true, `set_no_wait(true)` records the mode and fails.
        restore_fails: bool,
    }

    impl FakeSocket {
        fn new(script: Vec<std::io::Result<usize>>, delay: Duration) -> FakeSocket {
            FakeSocket {
                script: script.into(),
                delay,
                writes: Vec::new(),
                timeouts: Vec::new(),
                modes: Vec::new(),
                restore_fails: false,
            }
        }
    }

    impl Write for FakeSocket {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.writes.push(bytes.len());
            if let Some(result) = self.script.pop_front() {
                return result;
            }
            std::thread::sleep(self.delay);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl TimedWrite for FakeSocket {
        fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
            self.timeouts.push(timeout);
            Ok(())
        }
    }

    impl NoWait for FakeSocket {
        fn set_no_wait(&mut self, no_wait: bool) -> std::io::Result<()> {
            self.modes.push(no_wait);
            if no_wait && self.restore_fails {
                return Err(ErrorKind::PermissionDenied.into());
            }
            Ok(())
        }
    }

    fn kind_of<T: std::fmt::Debug>(result: Result<T, Error>) -> ErrorKind {
        match result {
            Err(Error::Io(error)) => error.kind(),
            other => panic!("unexpected {other:?}"),
        }
    }

    // Rule of the `write_before` doc; no C value (C does not wait).
    #[test]
    fn write_before_hands_at_most_one_chunk_per_write() {
        let mut socket = FakeSocket::new(Vec::new(), Duration::ZERO);
        let bytes = vec![0u8; 3 * WRITE_CHUNK + 5];
        let deadline = Instant::now() + Duration::from_secs(10);
        write_before(&mut socket, deadline, &bytes).unwrap();
        assert_eq!(socket.writes, [WRITE_CHUNK, WRITE_CHUNK, WRITE_CHUNK, 5]);
    }

    // One deadline for the whole call: a loop with no deadline check, or a fresh
    // timeout for each write, would write all 20 chunks and give `Ok`.
    #[test]
    fn write_before_checks_the_deadline_between_writes() {
        const LIMIT: Duration = Duration::from_millis(100);
        let mut socket = FakeSocket::new(Vec::new(), Duration::from_millis(30));
        let bytes = vec![0u8; 20 * WRITE_CHUNK];
        let start = Instant::now();
        let result = write_before(&mut socket, start + LIMIT, &bytes);
        let elapsed = start.elapsed();
        assert_eq!(kind_of(result), ErrorKind::TimedOut);
        // 20 writes take at least 600 ms, so the deadline must stop the loop.
        assert!(socket.writes.len() < 20, "{:?}", socket.writes);
        assert!(!socket.timeouts.is_empty());
        for pair in socket.timeouts.windows(2) {
            assert!(pair[1] < pair[0], "{:?}", socket.timeouts);
        }
        assert!(
            socket.timeouts.iter().all(|t| *t <= LIMIT),
            "{:?}",
            socket.timeouts
        );
        // Wide bound: a loaded runner can stop a test for seconds. The count of writes
        // above shows that the deadline stopped the loop.
        assert!(elapsed < LIMIT + WAIT_LIMIT, "{elapsed:?}");
    }

    #[test]
    fn write_before_maps_write_errors() {
        let run = |script: Vec<std::io::Result<usize>>| {
            let mut socket = FakeSocket::new(script, Duration::ZERO);
            let deadline = Instant::now() + Duration::from_secs(10);
            let result = write_before(&mut socket, deadline, &[0u8; 10]);
            (result, socket.writes.len())
        };
        let error = |kind| Err(std::io::Error::from(kind));
        // An interrupted write is tried again.
        let (result, writes) = run(vec![error(ErrorKind::Interrupted)]);
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(writes, 2);
        // Both kinds of a write timeout give one kind and the text `write timeout`.
        for kind in [ErrorKind::WouldBlock, ErrorKind::TimedOut] {
            let result = run(vec![error(kind)]).0;
            let text = format!("{result:?}");
            assert!(text.contains("write timeout"), "{text}");
            assert_eq!(kind_of(result), ErrorKind::TimedOut);
        }
        assert_eq!(kind_of(run(vec![Ok(0)]).0), ErrorKind::WriteZero);
        let reset = run(vec![error(ErrorKind::ConnectionReset)]).0;
        assert_eq!(kind_of(reset), ErrorKind::ConnectionReset);
    }

    // Hand-made cases of the rules of `connect_first`; no C value (C takes one address).
    #[test]
    fn connect_first_with_no_address_or_no_time() {
        let deadline = Instant::now() + Duration::from_secs(10);
        match connect_first(&[], deadline) {
            Err(Error::Io(error)) => {
                assert_eq!(error.kind(), ErrorKind::InvalidInput);
                assert_eq!(error.to_string(), "no address for the host name");
            }
            other => panic!("unexpected {other:?}"),
        }
        // A deadline in the past: no connect is tried, so no network is needed.
        let address: SocketAddr = "127.0.0.1:9".parse().expect("address");
        match connect_first(&[address], Instant::now()) {
            Err(Error::Io(error)) => assert_eq!(error.kind(), ErrorKind::TimedOut),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn lookup_and_connect_first_reach_a_listener() {
        with_limit(|| {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let port = listener.local_addr().expect("address").port();
            let addresses = lookup("127.0.0.1", port).expect("lookup");
            assert_eq!(
                addresses,
                ["127.0.0.1".parse::<Ipv4Addr>().expect("ip")]
                    .map(|ip| SocketAddr::from((ip, port)))
            );
            let deadline = Instant::now() + WAIT_LIMIT;
            let socket = connect_first(&addresses, deadline).expect("connect");
            assert_eq!(socket.peer_addr().expect("peer").port(), port);
        });
    }

    // No C value: C `send_nb` does not wait (lines 1126-1147); the rest-with-wait rule
    // is KD-TC4.
    const BLOCK: [u8; 10] = [0; 10];
    const TIMEOUT_10_S: Duration = Duration::from_secs(10);

    fn block_run(script: Vec<std::io::Result<usize>>) -> (Result<usize, Error>, FakeSocket) {
        let mut socket = FakeSocket::new(script, Duration::ZERO);
        let result = send_block(&mut socket, &BLOCK, TIMEOUT_10_S);
        (result, socket)
    }

    #[test]
    fn send_block_all_taken_or_nothing_taken() {
        // All taken, one write, no mode change.
        let (result, socket) = block_run(vec![Ok(10)]);
        assert_eq!(result.expect("all"), 10);
        assert_eq!(socket.writes, [10]);
        assert!(socket.modes.is_empty());
        // `WouldBlock`: nothing taken, one write, no mode change.
        let (result, socket) = block_run(vec![Err(ErrorKind::WouldBlock.into())]);
        assert_eq!(result.expect("none"), 0);
        assert_eq!(socket.writes, [10]);
        assert!(socket.modes.is_empty());
        // Empty bytes: no write.
        let mut socket = FakeSocket::new(Vec::new(), Duration::ZERO);
        assert_eq!(
            send_block(&mut socket, &[], TIMEOUT_10_S).expect("empty"),
            0
        );
        assert!(socket.writes.is_empty());
    }

    #[test]
    fn send_block_part_taken_writes_the_rest_with_wait() {
        // 3 bytes taken, then the rest: writes [10, 7], waiting mode only inside.
        let (result, socket) = block_run(vec![Ok(3)]);
        assert_eq!(result.expect("all"), 10);
        assert_eq!(socket.writes, [10, 7]);
        assert_eq!(socket.modes, [false, true]);
        // 3 bytes taken, then a full socket: timeout error, mode back to no-wait.
        let (result, socket) = block_run(vec![Ok(3), Err(ErrorKind::WouldBlock.into())]);
        let text = format!("{result:?}");
        assert!(text.contains("write timeout"), "{text}");
        assert_eq!(kind_of(result), ErrorKind::TimedOut);
        assert_eq!(socket.modes, [false, true]);
    }

    // The slot loop of `TcpServerStream::write`. C `writetcpsvr` lines
    // 1373-1388 and `send_nb` lines 1136-1138.
    #[test]
    fn write_clients_keeps_a_full_client_and_closes_a_failed_one() {
        let client = |script: Vec<std::io::Result<usize>>| {
            Some(Client {
                socket: FakeSocket::new(script, Duration::ZERO),
                address: String::new(),
                phase: (),
            })
        };
        let full = || vec![Err(ErrorKind::WouldBlock.into())];
        let mut slots = vec![
            client(vec![Ok(10)]),
            None,
            client(full()),
            client(vec![Ok(3), Err(ErrorKind::WouldBlock.into())]),
            client(vec![Err(ErrorKind::ConnectionReset.into())]),
        ];
        let result = write_clients(&mut slots, &BLOCK, TIMEOUT_10_S);
        assert_eq!(result, (10, true));
        let kept: Vec<bool> = slots.iter().map(Option::is_some).collect();
        assert_eq!(kept, [true, false, true, false, false]);
        // A client with a full socket only: nothing taken, nothing closed.
        let mut slots = vec![client(full())];
        assert_eq!(write_clients(&mut slots, &BLOCK, TIMEOUT_10_S), (0, false));
        assert!(slots[0].is_some());
    }

    // One write of `send_nowait`.
    #[test]
    fn send_nowait_maps_one_write() {
        let run = |script: Vec<std::io::Result<usize>>| {
            let mut socket = FakeSocket::new(script, Duration::ZERO);
            let result = send_nowait(&mut socket, &BLOCK);
            (result, socket)
        };
        let (result, socket) = run(vec![Err(ErrorKind::WouldBlock.into())]);
        assert_eq!(result.expect("none"), 0);
        assert_eq!(socket.modes, [true, false]);
        // C `writetcpcli` lines 1548-1558: 0 keeps the connection.
        let (result, _) = run(vec![Ok(0)]);
        assert_eq!(result.expect("zero"), 0);
        let (result, socket) = run(vec![Err(ErrorKind::Interrupted.into())]);
        assert_eq!(result.expect("again"), 10);
        assert_eq!(socket.writes, [10, 10]);
        let (result, socket) = run(vec![Err(ErrorKind::ConnectionReset.into())]);
        assert_eq!(
            result.expect_err("reset").kind(),
            ErrorKind::ConnectionReset
        );
        assert_eq!(socket.modes, [true, false]);
    }

    #[test]
    fn send_block_errors() {
        // A reset is an error of that kind.
        let (result, _) = block_run(vec![Err(ErrorKind::ConnectionReset.into())]);
        assert_eq!(kind_of(result), ErrorKind::ConnectionReset);
        // A socket that takes 0 bytes.
        let (result, _) = block_run(vec![Ok(0)]);
        assert_eq!(kind_of(result), ErrorKind::WriteZero);
        // An interrupted write is written again.
        let (result, socket) = block_run(vec![Err(ErrorKind::Interrupted.into())]);
        assert_eq!(result.expect("all"), 10);
        assert_eq!(socket.writes, [10, 10]);
    }

    // A timeout that is too large for an `Instant` fails before the mode changes, so the
    // socket stays in no-wait mode (the doc of `send_block`).
    #[test]
    fn send_block_too_large_timeout_keeps_no_wait_mode() {
        let mut socket = FakeSocket::new(vec![Ok(3)], Duration::ZERO);
        let result = send_block(&mut socket, &BLOCK, Duration::MAX);
        assert_eq!(kind_of(result), ErrorKind::InvalidInput);
        assert!(socket.modes.is_empty(), "{:?}", socket.modes);
        assert_eq!(socket.writes, [10]);
    }

    // The write error is given back even when the restore of the mode fails too.
    #[test]
    fn send_block_gives_the_write_error_before_the_restore_error() {
        let mut socket = FakeSocket::new(
            vec![Ok(3), Err(ErrorKind::ConnectionReset.into())],
            Duration::ZERO,
        );
        socket.restore_fails = true;
        let result = send_block(&mut socket, &BLOCK, TIMEOUT_10_S);
        assert_eq!(kind_of(result), ErrorKind::ConnectionReset);
        assert_eq!(socket.modes, [false, true]);
        // A restore error alone is given back.
        let mut socket = FakeSocket::new(vec![Ok(3)], Duration::ZERO);
        socket.restore_fails = true;
        let result = send_block(&mut socket, &BLOCK, TIMEOUT_10_S);
        assert_eq!(kind_of(result), ErrorKind::PermissionDenied);
    }

    /// Longest timer tick of the `HZ` choices of `kernel/Kconfig.hz` (100, 250, 300 and
    /// 1000, lines 20-56 of Linux 6.12): 10 ms at `HZ` 100. x86 and arm64 kernels take
    /// `HZ` from that file, so the bound holds on the Linux systems that run these
    /// tests. Linux keeps a socket timeout in whole ticks, rounded up
    /// (`sock_set_timeout`, `net/core/sock.c` lines 453-454), and reads it back as that
    /// number of ticks (`sock_get_timeout`, lines 370-371): 10 ms reads back as 12 ms at
    /// `HZ` 250 and as 13.333 ms at `HZ` 300. Every kernel with at least 50 ticks per
    /// second reads back at most 20 ms. A slower tick fails this test, for example `HZ`
    /// 24 or 48 (`arch/mips/Kconfig`) or 32 (`arch/alpha/Kconfig`). macOS and Windows
    /// give back the asked 10 ms (seen in CI).
    const LONGEST_KERNEL_TICK: Duration = Duration::from_millis(10);

    // The client socket has TCP_NODELAY (C `setsock` line 1037) and the poll time as
    // its read timeout, which the kernel may round up by up to one tick. Connecting to
    // a listener that never accepts is enough: the connection waits in its queue.
    #[test]
    fn client_socket_has_nodelay_and_the_poll_read_timeout() {
        with_limit(|| {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let port = listener.local_addr().expect("address").port();
            let mut client =
                TcpClientStream::new("127.0.0.1", port, &StreamOptions::default()).expect("new");
            assert!(client.ready());
            let socket = client.socket.as_ref().expect("socket");
            assert!(socket.nodelay().expect("nodelay"));
            let timeout = socket
                .read_timeout()
                .expect("timeout")
                .expect("a read timeout");
            assert!(
                (POLL_TIME..=POLL_TIME + LONGEST_KERNEL_TICK).contains(&timeout),
                "{timeout:?}"
            );
        });
    }
}

#[cfg(test)]
mod source_write_tests {
    use super::*;
    use std::collections::VecDeque;

    struct ClockWriter {
        now: Instant,
        script: VecDeque<(Duration, std::io::Result<usize>)>,
        writes: Vec<usize>,
        timeouts: Vec<Duration>,
    }

    impl Write for ClockWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.writes.push(bytes.len());
            assert!(self.writes.len() < 10, "unbounded write loop");
            let (after, result) = self
                .script
                .pop_front()
                .expect("unexpected extra native write");
            self.now += after;
            result.map(|count| count.min(bytes.len()))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl TimedWrite for ClockWriter {
        fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
            self.timeouts.push(timeout);
            Ok(())
        }
        fn now(&self) -> Instant {
            self.now
        }
    }

    fn writer(script: Vec<(u64, std::io::Result<usize>)>) -> ClockWriter {
        ClockWriter {
            now: Instant::now(),
            script: script
                .into_iter()
                .map(|(ms, result)| (Duration::from_millis(ms), result))
                .collect(),
            writes: Vec::new(),
            timeouts: Vec::new(),
        }
    }

    #[test]
    fn ntrips_write_deadline_and_progress() {
        let mut writer = writer(vec![
            (30, Ok(WRITE_CHUNK)),
            (40, Err(ErrorKind::Interrupted.into())),
            (30, Ok(5)),
        ]);
        let (count, result) = write_counted(
            &mut writer,
            Duration::from_millis(100),
            &vec![0; 3 * WRITE_CHUNK],
        );
        assert_eq!(count, WRITE_CHUNK + 5);
        assert!(matches!(result, Err(Error::Io(error)) if error.kind() == ErrorKind::TimedOut));
        assert_eq!(writer.writes, [WRITE_CHUNK; 3]);
        assert_eq!(writer.timeouts, [100, 70, 30].map(Duration::from_millis));
        assert!(writer.script.is_empty());
    }

    #[test]
    fn ntrips_write_error_prefix_empty_and_late_success() {
        for kind in [
            ErrorKind::WouldBlock,
            ErrorKind::TimedOut,
            ErrorKind::BrokenPipe,
        ] {
            let mut writer = writer(vec![(0, Ok(3)), (0, Err(kind.into()))]);
            let (count, result) =
                write_counted(&mut writer, Duration::from_millis(100), b"abcdefgh");
            assert_eq!(count, 3);
            let expected = if kind == ErrorKind::WouldBlock {
                ErrorKind::TimedOut
            } else {
                kind
            };
            assert!(matches!(result, Err(Error::Io(error)) if error.kind() == expected));
            assert_eq!(writer.writes, [8, 5]);
        }
        let mut zero = writer(vec![(0, Ok(2)), (0, Ok(0))]);
        let (count, result) = write_counted(&mut zero, Duration::from_millis(100), b"abcd");
        assert_eq!(count, 2);
        assert!(matches!(result, Err(Error::Io(error)) if error.kind() == ErrorKind::WriteZero));
        let mut empty = writer(Vec::new());
        assert!(
            write_counted(&mut empty, Duration::from_millis(100), &[])
                .1
                .is_ok()
        );
        assert!(empty.writes.is_empty() && empty.timeouts.is_empty());
        let mut late = writer(vec![(101, Ok(4))]);
        let (count, result) = write_counted(&mut late, Duration::from_millis(100), b"abcd");
        assert_eq!(count, 4);
        assert!(result.is_ok());
        for offset in [0, 1] {
            let mut expired = writer(Vec::new());
            let deadline = expired.now - Duration::from_millis(offset);
            assert!(write_before(&mut expired, deadline, b"x").is_err());
            assert!(expired.writes.is_empty() && expired.timeouts.is_empty());
        }
    }

    #[test]
    fn ntrips_none_and_zero_budget_is_ten_seconds() {
        for timeout in [None, Some(Duration::ZERO)] {
            let options = StreamOptions {
                timeout,
                ..StreamOptions::default()
            };
            let mut writer = writer(vec![(0, Ok(1))]);
            assert_eq!(write_counted(&mut writer, options.wait_limit(), b"x").0, 1);
            assert_eq!(writer.timeouts, [Duration::from_secs(10)]);
        }
    }
}
