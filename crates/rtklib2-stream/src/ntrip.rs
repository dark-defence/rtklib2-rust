//! NTRIP 1.0 GET clients, source tables, SOURCE uploads and a GET caster.
//!
//! The message code (request texts, answers, source table, base64) is
//! [`rtklib2_formats::ntrip`]; this module only runs it over TCP. [`NtripClient`] is
//! the blocking client for one connection. [`NtripClientStream`] is the same client as
//! a [`ByteStream`]: it connects and asks again after a close, as C `str2str` does.
//! [`NtripServerStream`] uploads bytes with SOURCE, default port 80 (`NTRIP_SVR_PORT`,
//! `src/stream.c:110`); request `reqntrip_s` (1592), answer `rspntrip_s` (1640).
//!
//! C source: `src/stream.c` at the reference commit. `openntrip` (line 1767) reads the
//! caster address, the default port and the proxy; it opens no connection
//! (`opentcpcli`, 1462). `waitntrip` (1736) makes the TCP connection (`waittcpcli`,
//! 1492), sends the request and waits for the answer; the answer test is `rspntrip_c`
//! (1679). Default port 2101 is `NTRIP_CLI_PORT` (109).
//!
//! # Read contract
//!
//! [`NtripClient::read`]: `Ok(n)` with `n > 0` is data; `Ok(0)` is no data within the
//! read timeout, or an empty buffer; `Err` means the connection is gone. A close by
//! the caster is `Err` of kind `UnexpectedEof` with the text `disconnected` (C
//! `src/stream.c:1530`), never `Ok(0)`. The mapping is `read_result::map_read_result`.
//!
//! # Passwords
//!
//! GET credentials use base64 through Basic; base64 is not encryption. SOURCE sends its
//! password in plain text. There is no TLS. Use only a trusted network. Source status
//! and Debug omit credentials, raw answers and STR text.
//!
//! # Known differences from C
//!
//! - KD-NC1: [`NtripClient::connect`] and [`source_table`] wait for the answer and give
//!   a typed error: a refusal, a close before the answer, or no answer in `timeout`. C
//!   sends the request and keeps trying in its stream loop; `msg` holds the text
//!   (`src/stream.c:1736-1765`). An answer `ERROR - Bad Password` is no client answer
//!   in C (`rspntrip_c` has no `ERROR` branch, 1686-1731), so both wait for more bytes;
//!   when the caster then closes, C connects again and this client gives `Err` of kind
//!   `UnexpectedEof`.
//! - KD-NC2: agent text is `rtklib2/<crate version>` in GET `User-Agent` and SOURCE
//!   `Source-Agent`, after `NTRIP `. C writes `RTKLIB/EX_2.5.1` (`NTRIP_AGENT`,
//!   `src/stream.c:108`, requests 1599 and 1618).
//! - KD-NC3: [`source_table`] has no C function. The C table readers (program
//!   `srctblbrows` and the NTRIP button of the TCP option dialog,
//!   `app/qtapp/srctblbrows_qt/browsmain.cpp:46-83`,
//!   `app/qtapp/appcmn_qt/tcpoptdlg.cpp:196-226`) read the table as stream data with an
//!   empty mountpoint. They stop at the text `ENDSOURCETABLE` anywhere in the bytes, at
//!   512000 bytes (`MAXSRCTBL`) or after 10 s (`NTRIP_TIMEOUT`), and use the part they
//!   have. [`source_table`] asks with an empty mountpoint also when
//!   `settings.mountpoint` is not empty, stops at the line `ENDSOURCETABLE`, and gives
//!   an error for a close before that line, for no end in `timeout`, and when
//!   [`MAX_SOURCE_TABLE`] bytes came (answer line counted) with no such line; it then
//!   reads no more (no silent short table). The scan for that line starts after the
//!   answer line, so a header line `ENDSOURCETABLE` also ends the read, as the text
//!   anywhere ends it in C; for such a broken caster the result is an error or the
//!   entries that came.
//! - KD-NC4: the proxy is a field of each [`NtripSettings`] and of each
//!   [`StreamOptions`] value; C has one proxy for all streams (`proxyaddr`,
//!   `src/stream.c:277`, set by `strsetproxy`, 3167). The text is read as C
//!   `opentcpcli` reads it (`decodetcppath`, 1471, 1797-1800), by the rules of a
//!   `tcpcli` text of [`crate::path`]: `addr:port`, the first `:` splits, a port is
//!   needed (C `port error`, 1472-1476). A user, a password or a mountpoint in the text
//!   gives an error (C ignores them; KD-P8 of [`crate::path`]); a port is ASCII digits,
//!   1 to 65535 (KD-P11 of [`crate::path`]). GET URL is `http://<caster>:<port>`
//!   (1789-1796); [`NtripClientStream`] keeps typed port text (`02101` stays `02101`),
//!   as C does (1792). SOURCE includes no proxy URL.
//! - KD-NC5: the client tries each address of the host name in order, IPv4 and IPv6,
//!   until one connects; `timeout` is for all of them together. C makes an IPv4 socket
//!   and takes the first address of `gethostbyname` (`src/stream.c` lines 1159, 1170,
//!   1201, 1211). In both, the name lookup has no time limit.
//! - KD-NC6: no inactivity timeout. C closes a connection that read and sent no byte for
//!   `toinact` ms (default 10000, `src/stream.c:272`; `waittcpcli`, 1504-1511) and
//!   connects again. Here [`NtripClient::read`] gives `Ok(0)` as long as the
//!   connection is open; the caller decides.
//! - KD-NC7: [`NtripClient::write_all`] waits until the system has taken all bytes for
//!   sending, at most the `timeout` of [`NtripClient::connect`] for the whole call,
//!   else `Err` of kind `TimedOut`. `Ok` does not say that the caster has read them.
//!   Each socket write gets at most 32768 bytes, and the time is checked between the
//!   writes. C `send_nb` does not wait (`select` with zero time,
//!   `src/stream.c:1126-1147`): it sends what the socket takes now, maybe nothing or a
//!   part, and the rest is lost. C sets the socket buffers to `buffsize`, 32768 bytes
//!   by default (`src/stream.c:275`, 1032-1033; `strsetopt` changes it, 3120); the
//!   port keeps the sizes of the system. Automatic SOURCE progress uses KD-NS3.
//! - KD-NC8: after a good answer, the state of either automatic NTRIP stream is
//!   [`StreamState::Waiting`] as soon as its TCP connection is lost. C `statentrip`
//!   gives the NTRIP state 2 (connect) until the next `readntrip` or `writentrip` call,
//!   where `waitntrip` sets it to 0 (`src/stream.c:1745`, 1851). Only the state
//!   differs, until that call.
//! - KD-NC9: an answer of 32767 bytes with no status ([`Refusal::TooLong`], KD-N1 of
//!   [`rtklib2_formats::ntrip`]) gives [`NtripClientStream`] the C text
//!   `response overflow`; the stream drops the answer bytes and connects again after
//!   the reconnect interval. C never reaches that text (`src/stream.c:1724-1730`,
//!   1755): its buffer stays full, as nothing clears it (1745), so it asks for 0 bytes,
//!   ends this connection and each later one as `disconnected` when the socket has a
//!   byte or a close (1104-1116, 1524-1532), or as `timeout` (1505-1510), and judges no
//!   answer again until the stream is opened again (1779; read from the code, not
//!   checked by a run). No byte of correct data differs.
//! - KD-NC10: the reconnect interval that grows after a source table answer to a
//!   mountpoint request (`tirecon*5/4`, `src/stream.c:1710`) is exact integer
//!   milliseconds here, up to `u64::MAX`. C computes it in `int`, which overflows above
//!   429496729 ms (undefined behaviour in C). No byte differs.
//! - KD-NS1: SOURCE refusal gives recoverable `Error` until the next retry attempt.
//!   C resets NTRIP/TCP state to 0 (`src/stream.c:1657-1665`, 1851). Bad Password and
//!   Bad Mountpoint remain recognizable; other peer ERROR text is suppressed. Dynamic
//!   status text redacts the password before escaping control characters.
//! - KD-NS2: incomplete source answers clear on disconnect. C `waitntrip` resets state
//!   without clearing `nb` (`src/stream.c:1745`). Old answer bytes cannot authorize a
//!   fresh connection. This defensive case has no real caster recording. Completed
//!   return data stays separate, bounded by `MAX_ANSWER`. With a saved tail, a new
//!   handshake peeks its answer and consumes only through OK; new return bytes stay
//!   on the socket until read, so write-only reconnects cannot grow a receive queue.
//! - KD-NS3: each source request or ready data write uses one bounded budget, at most
//!   32768 bytes per native write; incomplete transactions close. Data returns its
//!   accepted prefix and drops remainder, with no replay or delivery acknowledgement.
//!   None/0 limits each wait to 10 s. C nonwaiting send can lose a suffix without count
//!   (`src/stream.c:1126-1147`, 1598-1607, 1840-1846). Inactivity uses the shared TCP
//!   rule; KD-NC6 applies only to the one-connection client.
//! - KD-NS4: source read and write probe observable EOF without consuming return data.
//!   Waiting/Error source outputs also progress once per idle server cycle. C write
//!   does not probe the read side; output reads require state >=2 (`src/stream.c:1844`,
//!   `src/streamsvr.c:529-531`). Pre-OK application bytes still drop without replay.
//!   Unread native data can hide EOF. No universal shutdown/lookup time is claimed.
//!
//! Source message rules inherit KD-N1, KD-N3, KD-N5 and KD-N6 of
//! [`rtklib2_formats::ntrip`], and shared TCP address/connect limits of [`crate::tcp`].
//!
//! - KD-CAS1: incomplete GET requests wait up to 5 s from accept, without resetting
//!   for dripped bytes. C closes missing parts at once (`src/stream.c:1968-1973`);
//!   parser rules remain KD-N2 of [`rtklib2_formats::ntrip`].
//! - KD-CAS2: complete replies and data use one bounded write budget per client,
//!   including initial backpressure; failure closes only that client. C sends replies
//!   once; short ICY can authorize, data may block (`src/stream.c:1948-1949`,
//!   2003, 2010-2012, 2089-2097). TCP buffer/chunk limits remain in [`crate::tcp`].
//! - KD-CAS3: write count is largest accepted prefix across clients, including prefix
//!   before failure, counted once per input block. C returns last client's count
//!   (`src/stream.c:2089`, 2102, 2984-2986). Healthy payload bytes stay unchanged.
//! - KD-CAS4: status counts authorized clients immediately; idle outputs progress
//!   requests and closure. C copies earlier TCP state and gates return reads on it
//!   (`src/stream.c:2023`, `src/streamsvr.c:530`). Pre-join bytes have no replay.
//! - KD-CAS5: CR, LF or NUL in configured mountpoint/table text fails before bind;
//!   error names field only. C interpolates text (`src/stream.c:1938-1946`).
//!
//! Caster URL bind address follows KD-P8 of [`crate::path`]: optional numeric IPv4,
//! omitted host means all IPv4 interfaces. Use `127.0.0.1` for local clients only.
//! C ignores caster host (`src/stream.c:1893`, 1905). No SOURCE ingestion, NTRIP 2.0,
//! TLS, proxy service, multiple mountpoints, replay or delivery acknowledgement.

use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use rtklib2_formats::ntrip::{
    Answer, CasterDecision, DEFAULT_CLIENT_PORT, DEFAULT_SERVER_PORT, MAX_ANSWER, caster_decision,
    client_answer, client_request, parse_source_table, proxy_url, server_answer, server_request,
    source_table_answer, source_table_body, source_table_complete,
};

pub use rtklib2_formats::ntrip::{Refusal, SourceTableEntry};

use crate::Error;
use crate::clock::Clock;
use crate::path::{NtripPath, plain_tcp, without_user_part};
use crate::read_result::map_read_result;
use crate::stream::{Activity, ByteStream, Failure, POLL_TIME, StreamOptions, StreamState};
use crate::tcp::{
    Client, MIN_READ_TIMEOUT, Reconnect, ServerSocket, ServerSockets, TcpClientStream, TimedWrite,
    deadline_after, io_error, read_clients, send_counted, tcp_connect, write_before,
};

/// Default read timeout of [`NtripSettings::new`]: 50 ms (start value, untested).
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_millis(50);

/// Text of the error when the caster closes the connection (C `disconnected`,
/// `src/stream.c:1530`).
const DISCONNECTED: &str = "disconnected";

/// Most bytes that [`source_table`] reads: answer line, header and table. Own value
/// (start value, untested). The C table readers stop at 512000 bytes (`MAXSRCTBL`,
/// `app/qtapp/srctblbrows_qt/browsmain.cpp:31`) and use the part they have (KD-NC3).
pub const MAX_SOURCE_TABLE: usize = 4 * 1024 * 1024;

/// Size of one read of the answer and of the source table in [`NtripClient::connect`]
/// and [`source_table`].
const HANDSHAKE_READ_SIZE: usize = 4096;

/// Status text when the caster sent the source table to a request with a mountpoint
/// (`src/stream.c` line 1704).
const NO_MOUNTPOINT_TEXT: &str = "no mountp. reconnect...";
/// Status text when the answer is too long (`src/stream.c` line 1725; C never gets
/// there, KD-NC9).
const OVERFLOW_TEXT: &str = "response overflow";
/// Status text of a source table answer to an empty mountpoint (`src/stream.c` line
/// 1700).
const SOURCE_TABLE_TEXT: &str = "source table received";

/// Settings of one NTRIP 1.0 client connection.
///
/// Make it with [`NtripSettings::new`] and change the fields. The `Debug` text has no
/// password.
#[non_exhaustive]
#[derive(Clone)]
pub struct NtripSettings {
    /// Host name or address of the caster.
    pub host: String,
    /// Port of the caster.
    pub port: u16,
    /// Mountpoint; empty asks for the source table (see [`NtripClient::connect`]).
    pub mountpoint: String,
    /// User name; empty sends no `Authorization` line.
    pub user: String,
    /// Password.
    pub password: String,
    /// HTTP proxy as `addr:port` (KD-NC4); the request goes to it with the full caster
    /// URL.
    pub proxy: Option<String>,
    /// Agent text after `NTRIP ` in the `User-Agent` line. Default `rtklib2/<crate
    /// version>` (KD-NC2).
    pub agent: String,
    /// How long [`NtripClient::read`] waits for data. Zero counts as 1 ms (a std socket
    /// refuses zero).
    pub read_timeout: Duration,
}

impl NtripSettings {
    /// Settings for `host` and `mountpoint`: port 2101 (C `NTRIP_CLI_PORT`), no user, no
    /// password, no proxy, agent `rtklib2/<crate version>`, read timeout
    /// [`DEFAULT_READ_TIMEOUT`].
    pub fn new(host: impl Into<String>, mountpoint: impl Into<String>) -> NtripSettings {
        NtripSettings {
            host: host.into(),
            port: DEFAULT_CLIENT_PORT,
            mountpoint: mountpoint.into(),
            user: String::new(),
            password: String::new(),
            proxy: None,
            agent: format!("rtklib2/{}", env!("CARGO_PKG_VERSION")),
            read_timeout: DEFAULT_READ_TIMEOUT,
        }
    }
}

impl std::fmt::Debug for NtripSettings {
    // The password is left out of the text.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NtripSettings")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("mountpoint", &self.mountpoint)
            .field("user", &self.user)
            // A user and a password stand before the last `@` of the text.
            .field("proxy", &self.proxy.as_deref().map(without_user_part))
            .field("agent", &self.agent)
            .field("read_timeout", &self.read_timeout)
            .finish_non_exhaustive()
    }
}

/// A connection after the answer, and the bytes that came with the answer.
struct Handshake {
    stream: TcpStream,
    /// Every byte since the request.
    received: Vec<u8>,
    answer: Answer,
    /// End of the time of the call (`timeout` after its start).
    deadline: Instant,
}

/// A socket whose reads wait at most a set time, and the clock of its deadlines: a TCP
/// socket with the system clock, or a fake with its own clock in the unit tests.
trait TimedRead: Read {
    /// Sets the longest wait of one read.
    fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()>;

    /// The time now: [`Instant::now`] for a socket.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

impl TimedRead for TcpStream {
    fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
        self.set_read_timeout(Some(timeout))
    }
}

/// One read that waits at most the time left to `deadline`, but at least
/// [`MIN_READ_TIMEOUT`] (a std socket refuses zero). No time left gives `TimedOut` with
/// `timeout_text`, and no read. The time is `stream.now()`. Maps the result as the
/// read contract does: `Ok(0)` is no data in this call.
fn read_before<S: TimedRead>(
    stream: &mut S,
    buffer: &mut [u8],
    deadline: Instant,
    timeout_text: &str,
) -> Result<usize, Error> {
    let left = deadline.saturating_duration_since(stream.now());
    if left.is_zero() {
        return Err(io_error(std::io::ErrorKind::TimedOut, timeout_text));
    }
    stream.set_timeout(left.max(MIN_READ_TIMEOUT))?;
    map_read_result(buffer.len(), stream.read(buffer), DISCONNECTED)
}

/// Reads until the answer is decided, with one `deadline` for all reads (KD-NC1; C
/// `waitntrip` reads the answer with no wait, `src/stream.c` lines 1753-1762 and
/// `recv_nb` lines 1103-1104). Gives every byte since the request and the answer. A
/// refusal is [`Error::NtripRefused`], a close before the answer is complete `Err` of
/// kind `UnexpectedEof`, and no answer by `deadline` `Err` of kind `TimedOut`.
fn read_answer<S: TimedRead>(
    stream: &mut S,
    has_mountpoint: bool,
    deadline: Instant,
) -> Result<(Vec<u8>, Answer), Error> {
    let mut received = Vec::new();
    let mut chunk = [0u8; HANDSHAKE_READ_SIZE];
    loop {
        match client_answer(&received, has_mountpoint) {
            Answer::NeedMore => {}
            Answer::Refused(refusal) => return Err(Error::NtripRefused(refusal)),
            answer => return Ok((received, answer)),
        }
        let count = read_before(stream, &mut chunk, deadline, "no answer from the caster")?;
        received.extend_from_slice(&chunk[..count]);
    }
}

/// Reads the source table until the line `ENDSOURCETABLE`, with the `deadline` of the
/// whole call for all reads (KD-NC3). `received` holds every byte since the request;
/// the scan for that line starts at `header_len`, the end of the answer line. Gives
/// `Ok` at that line and at a close by the caster (the parse then finds a cut table),
/// `Err` of kind `TimedOut` at `deadline`, and `Err` of kind `InvalidData` when
/// [`MAX_SOURCE_TABLE`] bytes came with no such line; no read goes past that limit.
fn read_table<S: TimedRead>(
    stream: &mut S,
    received: &mut Vec<u8>,
    header_len: usize,
    deadline: Instant,
) -> Result<(), Error> {
    let mut chunk = [0u8; HANDSHAKE_READ_SIZE];
    // Start of the last line that has no LF yet: lines before it were checked.
    let mut scanned = header_len;
    loop {
        if source_table_complete(&received[scanned..]) {
            return Ok(());
        }
        if let Some(position) = received[scanned..].iter().rposition(|byte| *byte == b'\n') {
            scanned += position + 1;
        }
        // Cap each read, so that the error at the limit is the same for every read size.
        let room = MAX_SOURCE_TABLE.saturating_sub(received.len());
        if room == 0 {
            return Err(io_error(
                std::io::ErrorKind::InvalidData,
                "source table is too long",
            ));
        }
        let want = room.min(chunk.len());
        match read_before(
            stream,
            &mut chunk[..want],
            deadline,
            "no end of source table",
        ) {
            Ok(count) => received.extend_from_slice(&chunk[..count]),
            // The caster closed: parse what came; a cut table is an error there.
            Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Ok(());
            }
            Err(error) => return Err(error),
        }
    }
}

/// Shared TCP target/request preparation for one-connection GET and both stream
/// roles (C `openntrip`, `src/stream.c:1788-1800`). Proxy replaces TCP destination;
/// only GET includes an absolute URL, keeping typed client port text (1792, 1796).
fn target_and_request(
    settings: &NtripSettings,
    port_text: &str,
    mountpoint: &str,
    proxy: Option<&str>,
    source_text: Option<&str>,
) -> Result<((String, u16), Vec<u8>), Error> {
    // Validate source fields before proxy parsing or any socket work.
    let source = source_text
        .map(|text| {
            server_request(mountpoint, &settings.password, text, &settings.agent)
                .map_err(Error::NtripRequest)
        })
        .transpose()?;
    let (target, url) = match proxy {
        Some(text) => {
            // C reads the proxy text as a `tcpcli` text (KD-NC4).
            let target = plain_tcp(text, true).map_err(|error| {
                if source.is_none() {
                    return error;
                }
                match error {
                    Error::InvalidPathPart { part, .. } => Error::InvalidPathPart {
                        part,
                        text: String::new(),
                    },
                    Error::InvalidPort(_) => Error::InvalidPort(String::new()),
                    other => other,
                }
            })?;
            let url = source
                .is_none()
                .then(|| proxy_url(&settings.host, Some(port_text), DEFAULT_CLIENT_PORT));
            (target, url)
        }
        None => ((settings.host.clone(), settings.port), None),
    };
    let request = if let Some(request) = source {
        request
    } else {
        client_request(
            mountpoint,
            &settings.user,
            &settings.password,
            &settings.agent,
            url.as_deref(),
        )
        .map_err(Error::NtripRequest)?
    };
    Ok((target, request))
}

/// Connect, send the request, read until the answer is decided (C `openntrip` and
/// `waitntrip`). One function for every new connection.
fn handshake(
    settings: &NtripSettings,
    mountpoint: &str,
    timeout: Duration,
) -> Result<Handshake, Error> {
    let deadline = deadline_after(timeout)?;
    // Target and request come first: a bad field opens no connection.
    let ((host, port), request) = target_and_request(
        settings,
        &settings.port.to_string(),
        mountpoint,
        settings.proxy.as_deref(),
        None,
    )?;
    let mut stream = tcp_connect(&host, port, deadline)?;
    write_before(&mut stream, deadline, &request)?;
    let (received, answer) = read_answer(&mut stream, !mountpoint.is_empty(), deadline)?;
    // From now on `NtripClient::read` waits this long.
    stream.set_read_timeout(Some(settings.read_timeout.max(MIN_READ_TIMEOUT)))?;
    Ok(Handshake {
        stream,
        received,
        answer,
        deadline,
    })
}

/// One NTRIP 1.0 client connection, after the answer of the caster.
///
/// Made by [`NtripClient::connect`]. See the module doc for the read contract.
#[derive(Debug)]
pub struct NtripClient {
    stream: TcpStream,
    /// Bytes that came with the answer; handed out first.
    pending: Vec<u8>,
    /// Bytes of `pending` that are handed out already.
    taken: usize,
    /// The `timeout` of `connect`; every `write_all` may take that long.
    timeout: Duration,
}

impl NtripClient {
    /// Connects to the caster and sends the request.
    ///
    /// `timeout` limits the connect and the wait for the answer, and later each
    /// [`NtripClient::write_all`] (KD-NC7). After `ICY 200 OK` the client is ready;
    /// bytes of the same packet after the answer line are the first bytes of
    /// [`NtripClient::read`] (C `src/stream.c:1686-1690`). With an empty
    /// `settings.mountpoint` the caster sends the source table, and
    /// [`NtripClient::read`] hands out the answer bytes from the first byte, as C (it
    /// keeps the status line in its buffer, `src/stream.c:1697-1702`, 1822-1835).
    ///
    /// # Errors
    ///
    /// - [`Error::NtripRefused`]: the caster refused ([`Refusal`]).
    /// - [`Error::Io`] of kind `TimedOut`: no answer in `timeout` (also a zero
    ///   `timeout`); kind `UnexpectedEof`: the caster closed before the answer is
    ///   complete; kind `InvalidInput`: no address for the host name, or a `timeout`
    ///   too large for the clock (for example `Duration::MAX`); other kinds: the
    ///   operating system refused the lookup, the connect, the write or the read.
    /// - [`Error::InvalidPathPart`] and [`Error::InvalidPort`]: a bad proxy text
    ///   (KD-NC4).
    /// - [`Error::NtripRequest`]: a text of the request holds a CR, an LF or a 0 byte
    ///   (KD-N5 of [`rtklib2_formats::ntrip`]); no connection is opened.
    pub fn connect(settings: &NtripSettings, timeout: Duration) -> Result<NtripClient, Error> {
        let Handshake {
            stream,
            received,
            answer,
            ..
        } = handshake(settings, &settings.mountpoint, timeout)?;
        let skip = match answer {
            Answer::Stream { header_len } => header_len,
            // Empty mountpoint: C keeps the status line in the buffer (see `connect`).
            _ => 0,
        };
        Ok(NtripClient {
            stream,
            pending: received,
            taken: skip,
            timeout,
        })
    }

    /// Reads bytes. `Ok(n)` with `n > 0` is data; `Ok(0)` is no data within the read
    /// timeout, or an empty `buffer`; `Err` means the connection is gone (a close by
    /// the caster is `Err` of kind `UnexpectedEof`, never `Ok(0)`).
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if self.taken < self.pending.len() {
            let count = buffer.len().min(self.pending.len() - self.taken);
            buffer[..count].copy_from_slice(&self.pending[self.taken..self.taken + count]);
            self.taken += count;
            return Ok(count);
        }
        map_read_result(buffer.len(), self.stream.read(buffer), DISCONNECTED)
    }

    /// Writes all `bytes` to the caster (for example a GGA line). Waits at most the
    /// `timeout` of [`NtripClient::connect`] for the whole call (KD-NC7); then `Err` of
    /// kind `TimedOut`. `Ok` means that the system took all bytes for sending, not that
    /// the caster read them; bytes not sent yet are lost when the connection ends.
    /// After an `Err` a part of `bytes` may be sent: the client is not usable; drop it.
    pub fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        write_before(&mut self.stream, deadline_after(self.timeout)?, bytes)
    }
}

/// Asks the caster for its source table and parses it.
///
/// Sends the request with an empty mountpoint, whatever `settings.mountpoint` holds
/// (KD-NC3). `timeout` limits the connect, the answer and the whole table.
///
/// # Errors
///
/// - [`Error::NtripRefused`]: the caster refused.
/// - [`Error::Io`]: kind `TimedOut` (no answer or no end of table in `timeout`; also a
///   zero `timeout`), `UnexpectedEof` (close before the answer), `InvalidData`
///   ([`MAX_SOURCE_TABLE`] bytes came, the answer line counted, and no line
///   `ENDSOURCETABLE`; no more is read), `InvalidInput` (no address for the host name,
///   or a `timeout` too large for the clock, for example `Duration::MAX`); other
///   kinds: the operating system refused the lookup, the connect, the write or the
///   read.
/// - [`Error::InvalidPathPart`] and [`Error::InvalidPort`]: a bad proxy text (KD-NC4).
/// - [`Error::NtripRequest`]: a text of the request holds a CR, an LF or a 0 byte
///   (KD-N5 of [`rtklib2_formats::ntrip`]); no connection is opened.
/// - [`Error::SourceTable`]: the table does not parse; also a close before the line
///   `ENDSOURCETABLE`.
pub fn source_table(
    settings: &NtripSettings,
    timeout: Duration,
) -> Result<Vec<SourceTableEntry>, Error> {
    let Handshake {
        mut stream,
        mut received,
        answer,
        deadline,
    } = handshake(settings, "", timeout)?;
    let header_len = match answer {
        Answer::SourceTable { header_len } | Answer::Stream { header_len } => header_len,
        _ => 0,
    };
    read_table(&mut stream, &mut received, header_len, deadline)?;
    // The table text is the body (KD-NC3).
    let text = String::from_utf8_lossy(source_table_body(&received[header_len..]));
    parse_source_table(&text).map_err(Error::SourceTable)
}

/// Where the client is in the request and answer (C `ntrip->state`, 0 to 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The request is not sent (C 0).
    Request,
    /// The request is sent, the answer is not decided (C 1).
    Answer,
    /// The answer is good: bytes are stream data (C 2).
    Ready,
}

/// An NTRIP 1.0 client as a [`ByteStream`] (C `ntrip_t` of type client, `openntrip`,
/// `waitntrip`, `readntrip`, `writentrip` and `statentrip`, `src/stream.c` lines 1767,
/// 1736, 1816, 1840 and 1849).
///
/// It is made on a [`TcpClientStream`]: that stream connects, waits the reconnect
/// interval and gives the status text. At each `read` and `write` the client sends the
/// request when the TCP connection is new, and reads the answer; after the answer it
/// hands out the bytes that came with it and then the stream data. A close by the
/// caster, a refusal and a source table answer to a request with a mountpoint end the
/// connection; the next calls connect again after the reconnect interval and send the
/// request again. After an answer `SOURCETABLE 200 OK` to a request with a mountpoint
/// the interval grows as in C (`Reconnect::grow`).
///
/// With a proxy in the options the TCP connection goes to the proxy and the request
/// holds the full caster URL. The client makes no lookup and no connect of its own. The
/// `Debug` text has no request: its `Authorization` line holds the password, only
/// base64 coded. Known differences: KD-NC2 (agent text), KD-NC4 (proxy text), KD-NC8
/// (state after a lost connection), KD-NC9 (answer of 32767 bytes), KD-NC10 (long
/// reconnect interval), KD-N3 and KD-N6 of [`rtklib2_formats::ntrip`] (answer text),
/// and the ones of [`TcpClientStream`] in [`crate::tcp`].
pub struct NtripClientStream {
    core: StreamCore<TcpClientStream>,
}

/// NTRIP 1.0 SOURCE upload with automatic reconnect, as a [`ByteStream`].
///
/// Build from a parsed output path and [`StreamOptions`]. Default port is 80. The
/// username is ignored. A proxy changes only the TCP destination. SOURCE sends its
/// password in plain text; there is no TLS. Use only a trusted network.
///
/// Calls before OK drop application bytes. Ready writes report the accepted prefix;
/// the remaining suffix is dropped, without replay. Reads retain post-OK return data.
/// Request/answer traffic does not count as application activity. Known differences
/// KD-NS1 to KD-NS4 and inherited message rules are in this module documentation.
/// `Debug` omits request, response, password and STR text.
pub struct NtripServerStream {
    core: StreamCore<TcpClientStream>,
}

/// Private connection boundary shared by native transport and deterministic tests.
trait Transport: ByteStream {
    fn connected(&self) -> bool;
    fn prepare(&mut self) -> bool;
    fn read_now(&mut self, buffer: &mut [u8], peek: bool) -> usize;
    fn write_bounded(&mut self, bytes: &[u8]) -> usize;
    fn disconnect(&mut self, message: String);
    fn set_message(&mut self, message: String);
    fn reconnect(&mut self) -> &mut Reconnect;
    fn now(&self) -> Instant {
        Instant::now()
    }
}

impl Transport for TcpClientStream {
    fn connected(&self) -> bool {
        self.is_connected()
    }
    fn prepare(&mut self) -> bool {
        self.ready()
    }
    fn read_now(&mut self, buffer: &mut [u8], peek: bool) -> usize {
        self.read_prepared(buffer, peek)
    }
    fn write_bounded(&mut self, bytes: &[u8]) -> usize {
        self.write_prepared(bytes)
    }
    fn disconnect(&mut self, message: String) {
        self.disconnect(message);
    }
    fn set_message(&mut self, message: String) {
        self.set_message(message);
    }
    fn reconnect(&mut self) -> &mut Reconnect {
        self.reconnect_mut()
    }
}

/// Redact before escaping; never expose dynamic protocol text through diagnostics.
fn safe_text(text: String, password: &str) -> String {
    let text = if password.is_empty() || !text.contains(password) {
        text
    } else {
        text.replace(password, "[redacted]")
    };
    if !text.chars().any(char::is_control) {
        return text;
    }
    let mut safe = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            safe.extend(ch.escape_unicode());
        } else {
            safe.push(ch);
        }
    }
    safe
}

/// One owner of stream request phases, answer accumulation, tail and retry policy.
struct StreamCore<T> {
    tcp: T,
    request: Vec<u8>,
    tcp_host: String,
    mountpoint: String,
    /// None is GET; Some is SOURCE and holds its redaction text.
    password: Option<String>,
    phase: Phase,
    buffer: Vec<u8>,
    /// Actual return bytes from a completed source session, never answer bytes.
    saved: Vec<u8>,
    refused: bool,
    activity: Activity,
}

impl StreamCore<TcpClientStream> {
    fn new(path: &NtripPath, options: &StreamOptions, source: bool) -> Result<Self, Error> {
        let mut settings = NtripSettings::new(&path.host, &path.mountpoint);
        settings.port = path.port.unwrap_or(if source {
            DEFAULT_SERVER_PORT
        } else {
            DEFAULT_CLIENT_PORT
        });
        settings.user.clone_from(&path.user);
        settings.password.clone_from(&path.password);
        let proxy = options.proxy.as_deref().filter(|text| !text.is_empty());
        let ((tcp_host, tcp_port), request) = target_and_request(
            &settings,
            &path.port_text,
            &settings.mountpoint,
            proxy,
            source.then_some(path.extra.as_str()),
        )?;
        Ok(Self {
            tcp: TcpClientStream::new(&tcp_host, tcp_port, options)?,
            request,
            tcp_host,
            mountpoint: settings.mountpoint,
            password: source.then_some(settings.password),
            phase: Phase::Request,
            buffer: Vec::new(),
            saved: Vec::new(),
            refused: false,
            activity: Activity::default(),
        })
    }
}

impl<T: Transport> StreamCore<T> {
    fn source(&self) -> bool {
        self.password.is_some()
    }

    /// Redact raw password before escaping dynamic text, including endpoint text.
    fn safe(&self, text: String) -> String {
        let Some(password) = &self.password else {
            return text;
        };
        safe_text(text, password)
    }

    fn debug(&self, f: &mut std::fmt::Formatter<'_>, name: &str) -> std::fmt::Result {
        f.debug_struct(name)
            .field("tcp_host", &self.safe(self.tcp_host.clone()))
            .field("phase", &self.phase)
            .field("buffered", &(self.buffer.len() + self.saved.len()))
            .finish_non_exhaustive()
    }

    /// Source answer bytes belong to one TCP connection. Saved data stays separate.
    fn lost(&mut self) {
        if self.source() {
            if self.phase == Phase::Ready {
                self.saved.append(&mut self.buffer);
            }
            self.buffer.clear();
        }
        self.phase = Phase::Request;
    }

    fn wait(&mut self) -> bool {
        if !self.tcp.connected() {
            self.lost();
        }
        if self.source() {
            let now = self.tcp.now();
            if self.phase == Phase::Request {
                if !self.tcp.reconnect().may_connect(now) {
                    return false;
                }
                self.refused = false;
                self.activity = Activity::default();
            }
            // Prepare checks inactivity too. It may connect only in Request phase.
            if !self.tcp.prepare() {
                if !self.tcp.connected() {
                    self.lost();
                }
                return false;
            }
        }
        if self.phase == Phase::Request {
            let sent = if self.source() {
                self.tcp.write_bounded(&self.request)
            } else {
                self.tcp.write(&self.request).unwrap_or(0)
            };
            if sent != self.request.len() || !self.tcp.connected() {
                if self.source() {
                    self.lost();
                }
                return false;
            }
            self.phase = Phase::Answer;
        }
        if self.phase == Phase::Answer {
            let start = self.buffer.len();
            let room = MAX_ANSWER.saturating_sub(start);
            if room == 0 {
                return self.end_answer(OVERFLOW_TEXT.to_owned(), false);
            }
            self.buffer.resize(start + room, 0);
            let count = if self.source() && !self.saved.is_empty() {
                // Inspect the full available answer for OK priority, but leave new
                // return bytes native while an older saved tail still needs reading.
                let available = self.tcp.read_now(&mut self.buffer[start..], true);
                let end = start + available;
                let take = match server_answer(&self.buffer[..end]) {
                    Answer::Stream { header_len } => header_len.saturating_sub(start),
                    _ => available,
                };
                if take == 0 {
                    0
                } else {
                    self.tcp
                        .read_now(&mut self.buffer[start..start + take], false)
                }
            } else if self.source() {
                self.tcp.read_now(&mut self.buffer[start..], false)
            } else {
                self.tcp.read(&mut self.buffer[start..]).unwrap_or(0)
            };
            self.buffer.truncate(start + count);
            if !self.tcp.connected() && self.source() {
                self.lost();
            }
            if count == 0 {
                return false;
            }
            return self.judge_answer();
        }
        true
    }

    /// Protocol module owns status precedence and all text/size boundaries.
    fn judge_answer(&mut self) -> bool {
        let answer = if self.source() {
            server_answer(&self.buffer)
        } else {
            client_answer(&self.buffer, !self.mountpoint.is_empty())
        };
        let message = match answer {
            Answer::NeedMore => return false,
            Answer::Stream { header_len } => {
                self.buffer.drain(..header_len);
                self.phase = Phase::Ready;
                self.tcp
                    .set_message(format!("{}/{}", self.tcp_host, self.mountpoint));
                if !self.source() {
                    self.tcp.reconnect().reset_interval();
                }
                return true;
            }
            Answer::SourceTable { .. } => {
                self.phase = Phase::Ready;
                self.tcp.set_message(SOURCE_TABLE_TEXT.to_owned());
                return true;
            }
            Answer::Refused(Refusal::NoMountpoint) => {
                self.tcp.reconnect().grow();
                NO_MOUNTPOINT_TEXT.to_owned()
            }
            Answer::Refused(Refusal::TooLong) => OVERFLOW_TEXT.to_owned(),
            Answer::Refused(refusal) if self.source() => {
                let message = match refusal {
                    Refusal::BadPassword => "ERROR - Bad Password",
                    Refusal::BadMountpoint => "ERROR - Bad Mountpoint",
                    _ => "ERROR - source refused",
                };
                return self.end_answer(message.to_owned(), true);
            }
            Answer::Refused(refusal) => refusal.to_string(),
            _ => return false,
        };
        self.end_answer(message, false)
    }

    fn end_answer(&mut self, message: String, refused: bool) -> bool {
        self.buffer.clear();
        self.phase = Phase::Request;
        self.refused = refused;
        self.tcp.disconnect(message);
        false
    }

    /// Positive-size peek observes EOF without consuming return bytes.
    fn healthy(&mut self) -> bool {
        self.tcp.read_now(&mut [0u8; 1], true);
        if !self.tcp.connected() {
            self.lost();
            return false;
        }
        true
    }
}

impl NtripClientStream {
    /// Makes a GET stream; first read/write connects. Default port 2101.
    ///
    /// # Errors
    ///
    /// Bad proxy: [`Error::InvalidPathPart`] or [`Error::InvalidPort`]. Invalid request
    /// field: [`Error::NtripRequest`]. Unrepresentable timeout: [`Error::Io`].
    pub fn new(path: &NtripPath, options: &StreamOptions) -> Result<Self, Error> {
        Ok(Self {
            core: StreamCore::new(path, options, false)?,
        })
    }
}

impl NtripServerStream {
    /// Makes a SOURCE output; first read/write connects. Default port 80. Empty or
    /// absent proxy means direct connection. No application replay after failure.
    ///
    /// # Errors
    ///
    /// Bad proxy: [`Error::InvalidPathPart`] or [`Error::InvalidPort`], with field-only
    /// text. CR, LF or NUL in request fields: [`Error::NtripRequest`]. A timeout too
    /// large for an [`Instant`]: [`Error::Io`], before lookup or connect.
    pub fn new(path: &NtripPath, options: &StreamOptions) -> Result<Self, Error> {
        Ok(Self {
            core: StreamCore::new(path, options, true)?,
        })
    }
}

impl std::fmt::Debug for NtripClientStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.core.debug(f, "NtripClientStream")
    }
}

impl std::fmt::Debug for NtripServerStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.core.debug(f, "NtripServerStream")
    }
}

impl<T: Transport> ByteStream for StreamCore<T> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if self.source() && !self.tcp.connected() {
            self.lost();
        }
        if self.source() && !self.saved.is_empty() {
            let count = buffer.len().min(self.saved.len());
            buffer[..count].copy_from_slice(&self.saved[..count]);
            self.saved.drain(..count);
            self.activity.moved(count);
            return Ok(count);
        }
        if !self.wait() {
            if !self.source() && self.phase == Phase::Request {
                std::thread::sleep(POLL_TIME);
            }
            return Ok(0);
        }
        if self.source() && !self.healthy() {
            return Ok(0);
        }
        let count = if self.buffer.is_empty() {
            if self.source() {
                self.tcp.read_now(buffer, false)
            } else {
                self.tcp.read(buffer)?
            }
        } else {
            let count = buffer.len().min(self.buffer.len());
            buffer[..count].copy_from_slice(&self.buffer[..count]);
            self.buffer.drain(..count);
            count
        };
        if self.source() && !self.tcp.connected() {
            self.lost();
        }
        self.activity.moved(count);
        Ok(count)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        if !self.wait() {
            return Ok(0);
        }
        let count = if self.source() {
            if !self.healthy() {
                return Ok(0);
            }
            let count = self.tcp.write_bounded(bytes);
            if !self.tcp.connected() {
                self.lost();
            }
            count
        } else {
            self.tcp.write(bytes)?
        };
        self.activity.moved(count);
        Ok(count)
    }

    fn state(&self) -> StreamState {
        if self.refused {
            return StreamState::Error;
        }
        match self.phase {
            Phase::Request => self.tcp.state(),
            Phase::Answer => StreamState::Waiting,
            Phase::Ready if !self.tcp.connected() => StreamState::Waiting,
            Phase::Ready => self.activity.state(StreamState::Connected),
        }
    }

    fn message(&self) -> Option<String> {
        self.tcp.message().map(|text| self.safe(text))
    }
}

impl ByteStream for NtripClientStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.core.read(buffer)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.core.write(bytes)
    }
    fn state(&self) -> StreamState {
        self.core.state()
    }
    fn message(&self) -> Option<String> {
        self.core.message()
    }
}

impl ByteStream for NtripServerStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.core.read(buffer)
    }
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.core.write(bytes)
    }
    fn state(&self) -> StreamState {
        self.core.state()
    }
    fn message(&self) -> Option<String> {
        self.core.message()
    }
}

/// Maximum pending request age. Independent of application write/inactivity options.
const CASTER_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// Wire compatibility value from C `send_srctbl`, `src/stream.c:1941`, and rtklib.h.
const CASTER_SERVER: &str = "RTKLIB EX 2.5.1";

enum CasterPhase {
    Pending { since: Instant, request: Vec<u8> },
    Ready,
}

impl CasterPhase {
    fn pending(now: Instant) -> Self {
        Self::Pending {
            since: now,
            request: Vec::new(),
        }
    }

    fn ready(&self) -> bool {
        matches!(self, Self::Ready)
    }
}

/// One owner of caster decisions, application counts and status, native or scripted.
struct CasterState {
    mountpoint: String,
    user: String,
    password: String,
    table: String,
    clock: Clock,
    timeout: Duration,
    activity: Activity,
}

impl CasterState {
    fn new(path: &NtripPath, options: &StreamOptions) -> Result<Self, Error> {
        for (part, text) in [
            ("mountpoint", &path.mountpoint),
            ("source table", &path.extra),
        ] {
            if (part == "mountpoint" && text.is_empty()) || text.contains(['\r', '\n', '\0']) {
                return Err(Error::InvalidPathPart {
                    part,
                    text: String::new(),
                });
            }
        }
        let timeout = options.wait_limit();
        deadline_after(timeout)?;
        Ok(Self {
            mountpoint: path.mountpoint.clone(),
            user: path.user.clone(),
            password: path.password.clone(),
            table: path.extra.clone(),
            clock: options.clock.clone(),
            timeout,
            activity: Activity::default(),
        })
    }

    fn poll<S: ServerSocket>(&mut self, slots: &mut [Option<Client<S, CasterPhase>>]) {
        for slot in slots.iter_mut() {
            if let Some(client) = slot
                && !self.pending(client)
            {
                *slot = None;
            }
        }
        self.refresh(slots);
    }

    /// One bounded request read per pending client. Request tail is dropped, as C.
    fn pending<S: ServerSocket>(&self, client: &mut Client<S, CasterPhase>) -> bool {
        let CasterPhase::Pending { since, request } = &mut client.phase else {
            return true;
        };
        if client.socket.now().saturating_duration_since(*since) >= CASTER_REQUEST_TIMEOUT {
            return false;
        }
        let start = request.len();
        if start >= MAX_ANSWER {
            return false;
        }
        request.resize(MAX_ANSWER, 0);
        let result = map_read_result(
            MAX_ANSWER - start,
            client.socket.read(&mut request[start..]),
            DISCONNECTED,
        );
        let count = match result {
            Ok(count) => count,
            Err(_) => return false,
        };
        request.truncate(start + count);
        if client.socket.now().saturating_duration_since(*since) >= CASTER_REQUEST_TIMEOUT {
            return false;
        }
        if count == 0 {
            return true;
        }
        let (answer, accept) =
            match caster_decision(request, &self.mountpoint, &self.user, &self.password) {
                CasterDecision::NeedMore => return true,
                CasterDecision::Accept { answer } => (answer, true),
                CasterDecision::Reject { answer } => (answer, false),
                CasterDecision::SendSourceTable => (
                    source_table_answer(
                        &self.mountpoint,
                        &self.table,
                        CASTER_SERVER,
                        &self.clock.now().format(0),
                    ),
                    false,
                ),
                _ => return false,
            };
        let (_, result) = send_counted(&mut client.socket, &answer, self.timeout);
        if result.is_err() || !accept {
            return false;
        }
        client.phase = CasterPhase::Ready;
        true
    }

    fn read<S: ServerSocket>(
        &mut self,
        slots: &mut [Option<Client<S, CasterPhase>>],
        buffer: &mut [u8],
    ) -> usize {
        let (count, _) = read_clients(slots, buffer, CasterPhase::ready);
        self.activity.moved(count);
        self.refresh(slots);
        count
    }

    fn write<S: ServerSocket>(
        &mut self,
        slots: &mut [Option<Client<S, CasterPhase>>],
        bytes: &[u8],
    ) -> usize {
        let mut largest = 0;
        for slot in slots.iter_mut() {
            let Some(client) = slot.as_mut().filter(|client| client.phase.ready()) else {
                continue;
            };
            // Observe FIN before a send without consuming return bytes.
            if client.read(&mut [0; 1], true).is_err() {
                *slot = None;
                continue;
            }
            let (count, result) = send_counted(&mut client.socket, bytes, self.timeout);
            largest = largest.max(count);
            if result.is_err() {
                *slot = None;
            }
        }
        self.activity.moved(largest);
        self.refresh(slots);
        largest
    }

    fn refresh<S>(&mut self, slots: &[Option<Client<S, CasterPhase>>]) {
        if !slots.iter().flatten().any(|client| client.phase.ready()) {
            self.activity = Activity::default();
        }
    }

    fn state<S>(&self, slots: &[Option<Client<S, CasterPhase>>]) -> StreamState {
        if slots.iter().flatten().any(|client| client.phase.ready()) {
            self.activity.state(StreamState::Connected)
        } else {
            StreamState::Waiting
        }
    }
}

/// One-mountpoint NTRIP 1.0 GET caster, output and client return reads.
///
/// At most 32 pending/authorized clients share slots with their own request state.
/// Each read/write accepts peers and progresses requests. Only complete ICY replies
/// authorize application data. Refusal/table replies close after complete send or
/// failure. Reads return first positive authorized slot; request-read tails are lost.
/// Pending requests expire 5 s after accept. Authorized clients have no inactivity
/// timeout. Protocol bytes never count as application data. Drop closes all sockets.
///
/// A read may write a reply, bounded by the options timeout for each client. Data
/// writes have the same per-client budget (10 s for None/0); one call can use 32
/// budgets. Failed clients close independently. Return count is largest accepted
/// application prefix, including progress before failure; no replay or acknowledgement.
/// Known differences KD-CAS1 to KD-CAS5 and bind rules: module documentation.
/// Debug/status omit credentials, raw requests and table configuration. Basic is
/// encoding, not encryption. No TLS; use only a trusted network.
pub struct NtripCasterStream {
    sockets: ServerSockets<CasterPhase>,
    data: CasterState,
    failure: Failure,
}

impl NtripCasterStream {
    /// Bind explicit address, including port 0. `path` supplies credentials,
    /// mountpoint/table only; its host and port never override `address`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidPathPart`] for empty mountpoint or CR/LF/NUL in mountpoint/table;
    /// [`Error::Io`] for unrepresentable timeout or socket setup; [`Error::Open`] for
    /// failed bind. Configuration/timeout checks precede binding; diagnostics redact
    /// configured password and never show protocol text.
    pub fn bind(
        address: SocketAddr,
        path: &NtripPath,
        options: &StreamOptions,
    ) -> Result<Self, Error> {
        let data = CasterState::new(path, options)?;
        let sockets = ServerSockets::bind(address).map_err(|error| match error {
            Error::Open {
                path: endpoint,
                error,
            } => Error::Open {
                path: safe_text(endpoint, &path.password),
                error: std::io::Error::new(error.kind(), "caster bind failed"),
            },
            Error::Io(error) => io_error(error.kind(), "caster socket setup failed"),
            other => other,
        })?;
        Ok(Self {
            sockets,
            data,
            failure: Failure::default(),
        })
    }

    /// Actual listening address. Useful after binding port 0.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when system cannot return address.
    pub fn local_addr(&self) -> Result<SocketAddr, Error> {
        self.sockets
            .local_addr()
            .map_err(|_| io_error(std::io::ErrorKind::Other, "caster address unavailable"))
    }

    fn accept_failed(&mut self, error: &std::io::Error) -> Error {
        self.failure
            .keep(io_error(error.kind(), "caster accept failed"))
    }

    fn poll(&mut self) -> Result<(), Error> {
        self.failure.check()?;
        if let Err(error) = self
            .sockets
            .accept_clients(true, |socket| CasterPhase::pending(TimedWrite::now(socket)))
        {
            return Err(self.accept_failed(&error));
        }
        self.data.poll(&mut self.sockets.slots);
        Ok(())
    }
}

impl std::fmt::Debug for NtripCasterStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NtripCasterStream").finish_non_exhaustive()
    }
}

impl ByteStream for NtripCasterStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.poll()?;
        let count = self.data.read(&mut self.sockets.slots, buffer);
        if count == 0 {
            std::thread::sleep(POLL_TIME);
        }
        Ok(count)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.poll()?;
        Ok(self.data.write(&mut self.sockets.slots, bytes))
    }

    fn state(&self) -> StreamState {
        if self.failure.is_set() {
            StreamState::Error
        } else {
            self.data.state(&self.sockets.slots)
        }
    }

    fn message(&self) -> Option<String> {
        let text = self
            .failure
            .text()
            .map(str::to_owned)
            .unwrap_or_else(|| self.sockets.message(CasterPhase::ready));
        Some(safe_text(text, &self.data.password))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod source_tests;

#[cfg(test)]
pub(crate) mod caster_tests;
