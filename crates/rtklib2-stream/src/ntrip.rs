//! NTRIP 1.0 GET clients, source tables and SOURCE upload streams.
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

use std::io::Read;
use std::net::TcpStream;
use std::time::{Duration, Instant};

use rtklib2_formats::ntrip::{
    Answer, DEFAULT_CLIENT_PORT, DEFAULT_SERVER_PORT, MAX_ANSWER, client_answer, client_request,
    parse_source_table, proxy_url, server_answer, server_request, source_table_body,
    source_table_complete,
};

pub use rtklib2_formats::ntrip::{Refusal, SourceTableEntry};

use crate::Error;
use crate::path::{NtripPath, plain_tcp, without_user_part};
use crate::read_result::map_read_result;
use crate::stream::{Activity, ByteStream, POLL_TIME, StreamOptions, StreamState};
use crate::tcp::{
    MIN_READ_TIMEOUT, Reconnect, TcpClientStream, deadline_after, io_error, tcp_connect,
    write_before,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::io::ErrorKind;

    fn path(host: &str, mountpoint: &str) -> NtripPath {
        NtripPath {
            user: String::new(),
            password: String::new(),
            host: host.to_owned(),
            port: None,
            port_text: String::new(),
            mountpoint: mountpoint.to_owned(),
            extra: String::new(),
        }
    }

    fn with_proxy(proxy: &str) -> StreamOptions {
        StreamOptions {
            proxy: Some(proxy.to_owned()),
            ..StreamOptions::default()
        }
    }

    #[test]
    fn bad_proxy_text_is_an_error_at_open() {
        // `addr:port` is needed (KD-NC4); a user part is no part of the text.
        for text in ["proxy.example", "proxy.example:0", "u:p@proxy.example:3128"] {
            let result = NtripClientStream::new(&path("caster.example", "MNT"), &with_proxy(text));
            assert!(result.is_err(), "{text}");
        }
    }

    #[test]
    fn request_text_with_a_line_end_is_an_error_at_open() {
        let result = NtripClientStream::new(&path("caster.example", "A\r\nB"), &with_proxy(""));
        assert!(matches!(result, Err(Error::NtripRequest(_))));
    }

    #[test]
    fn proxy_gives_the_full_url_with_the_default_port() {
        // C `openntrip`: `http://`, the caster address, port 2101 if none (1789-1796).
        let options = with_proxy("127.0.0.1:3128");
        let stream = NtripClientStream::new(&path("caster.example", "MNT"), &options).unwrap();
        let text = String::from_utf8(stream.core.request).unwrap();
        assert!(text.starts_with("GET http://caster.example:2101/MNT HTTP/1.0\r\n"));
        assert_eq!(stream.core.tcp_host, "127.0.0.1");
    }

    #[test]
    fn empty_proxy_text_is_no_proxy() {
        let stream =
            NtripClientStream::new(&path("caster.example", "MNT"), &with_proxy("")).unwrap();
        let text = String::from_utf8(stream.core.request).unwrap();
        assert!(text.starts_with("GET /MNT HTTP/1.0\r\n"));
        assert_eq!(stream.core.tcp_host, "caster.example");
    }

    #[test]
    fn full_answer_buffer_ends_the_answer() {
        // C ends the answer as `response overflow` (lines 1724-1730; KD-NC9). The
        // buffer is set full by hand: the answer judge ends a full answer first.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut caster = path("127.0.0.1", "MNT");
        caster.port = Some(listener.local_addr().unwrap().port());
        let mut stream = NtripClientStream::new(&caster, &StreamOptions::default()).unwrap();
        let mut bytes = [0u8; 8];
        assert_eq!(stream.read(&mut bytes).unwrap(), 0);
        let accepted = (0..1000).find_map(|_| {
            listener.accept().ok().or_else(|| {
                std::thread::sleep(Duration::from_millis(10));
                None
            })
        });
        assert!(accepted.is_some(), "no connection");
        assert_eq!(stream.core.phase, Phase::Answer);
        stream.core.buffer = vec![b'x'; MAX_ANSWER];
        assert_eq!(stream.read(&mut bytes).unwrap(), 0);
        assert_eq!(stream.message().as_deref(), Some("response overflow"));
        assert!(stream.core.buffer.is_empty());
        assert_eq!(stream.core.phase, Phase::Request);
        assert_eq!(stream.state(), StreamState::Waiting);
    }

    #[test]
    fn debug_text_has_no_request_and_no_password() {
        // A made-up password, put together so no whole secret stands in the source.
        let secret = ["sec", "ret", "-pw"].concat();
        let mut caster = path("caster.example", "MNT");
        caster.user = "user".to_owned();
        caster.password.clone_from(&secret);
        let stream = NtripClientStream::new(&caster, &StreamOptions::default()).unwrap();
        let coded = rtklib2_formats::ntrip::base64_encode(format!("user:{secret}").as_bytes());
        // The request holds the coded password, so the checks below can fail.
        assert!(String::from_utf8_lossy(&stream.core.request).contains(&coded));
        let request_list = format!("{:?}", stream.core.request);
        for text in [format!("{stream:?}"), format!("{stream:#?}")] {
            assert!(!text.contains(&request_list), "{text}");
            assert!(!text.contains(&secret), "{text}");
            assert!(!text.contains(&coded), "{text}");
            assert!(text.contains("caster.example"), "{text}");
        }
    }

    /// One arrival of a [`FakeReader`]: time after the start, and the read result
    /// (bytes, `Ok` with no bytes for a close, or an error).
    type Arrival = (Duration, std::io::Result<Vec<u8>>);

    /// More reads or clock reads than any test makes: a loop that does not end fails the
    /// test.
    const READ_LIMIT: usize = MAX_SOURCE_TABLE / HANDSHAKE_READ_SIZE + 2;

    /// A socket for the tests with its own clock, so no test depends on the speed of
    /// the runner. A read gets the next arrival when it comes within the timeout (the
    /// clock moves to it), else the clock moves by the whole timeout and the read
    /// gives `WouldBlock`, as a silent socket does. Bytes that do not fit the buffer
    /// stay for the next read. Records each timeout and each buffer size.
    struct FakeReader {
        start: Instant,
        now: Instant,
        arrivals: VecDeque<Arrival>,
        timeout: Option<Duration>,
        timeouts: Vec<Duration>,
        reads: Vec<usize>,
        /// Calls of `now`: one per pass of a read loop, also a pass with no read.
        polls: Cell<usize>,
    }

    impl FakeReader {
        fn new(start: Instant, arrivals: Vec<Arrival>) -> FakeReader {
            FakeReader {
                start,
                now: start,
                arrivals: arrivals.into(),
                timeout: None,
                timeouts: Vec::new(),
                reads: Vec::new(),
                polls: Cell::new(0),
            }
        }
    }

    impl Read for FakeReader {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.reads.push(buffer.len());
            assert!(self.reads.len() <= READ_LIMIT, "the call does not end");
            let timeout = self.timeout.expect("a read with no timeout waits for ever");
            let wake = self.now + timeout;
            let due = self
                .arrivals
                .front()
                .is_some_and(|(after, _)| self.start + *after <= wake);
            if !due {
                self.now = wake;
                return Err(ErrorKind::WouldBlock.into());
            }
            let (after, result) = self.arrivals.pop_front().expect("an arrival is due");
            self.now = self.now.max(self.start + after);
            let mut bytes = result?;
            let count = bytes.len().min(buffer.len());
            buffer[..count].copy_from_slice(&bytes[..count]);
            if count < bytes.len() {
                let rest = bytes.split_off(count);
                self.arrivals.push_front((after, Ok(rest)));
            }
            Ok(count)
        }
    }

    impl TimedRead for FakeReader {
        fn set_timeout(&mut self, timeout: Duration) -> std::io::Result<()> {
            self.timeout = Some(timeout);
            self.timeouts.push(timeout);
            Ok(())
        }

        fn now(&self) -> Instant {
            self.polls.set(self.polls.get() + 1);
            assert!(self.polls.get() <= READ_LIMIT, "the call does not end");
            self.now
        }
    }

    fn ms(count: u64) -> Duration {
        Duration::from_millis(count)
    }

    fn data(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
        Ok(bytes.to_vec())
    }

    /// The kind and the text of an `Error::Io`; any other result fails the test.
    fn io_error_of<T: std::fmt::Debug>(result: Result<T, Error>) -> (ErrorKind, String) {
        match result {
            Err(Error::Io(error)) => (error.kind(), error.to_string()),
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Time of the whole call in the tests of the read loops.
    const CALL_TIME: Duration = Duration::from_millis(100);

    /// The answer line of a source table (C `NTRIP_RSP_SRCTBL`, `src/stream.c` line
    /// 115). The tests of the table read give it no header lines.
    const TABLE_ANSWER: &[u8] = b"SOURCETABLE 200 OK\r\n";

    // Rule of the `read_before` doc: no time left gives `TimedOut` with the given text,
    // with no timeout set and no read; also for a deadline in the past.
    #[test]
    fn read_before_with_no_time_left_reads_nothing() {
        let start = Instant::now();
        for late in [ms(0), ms(5)] {
            let mut socket = FakeReader::new(start, Vec::from([(ms(0), data(b"x"))]));
            socket.now = start + late;
            let result = read_before(&mut socket, &mut [0u8; 8], start, "test text");
            assert_eq!(
                io_error_of(result),
                (ErrorKind::TimedOut, "test text".to_owned())
            );
            assert!(socket.timeouts.is_empty(), "{:?}", socket.timeouts);
            assert!(socket.reads.is_empty(), "{:?}", socket.reads);
        }
    }

    // Rule of the `read_before` doc: the read waits the time left to the deadline, at
    // least `MIN_READ_TIMEOUT` (1 ms) when less than that is left.
    #[test]
    fn read_before_waits_the_time_left_and_at_least_1_ms() {
        let start = Instant::now();
        let cases = [
            (ms(40), ms(60)),
            (ms(99) + Duration::from_micros(600), ms(1)),
        ];
        for (now, expected) in cases {
            let mut socket = FakeReader::new(start, Vec::new());
            socket.now = start + now;
            let mut buffer = [0u8; 8];
            let count = read_before(&mut socket, &mut buffer, start + CALL_TIME, "test text");
            assert_eq!(count.unwrap(), 0);
            assert_eq!(socket.timeouts, [expected]);
        }
    }

    // Read contract of the module doc: data, a close by the caster as `UnexpectedEof`
    // with the text `disconnected`, a socket timeout of either kind as `Ok(0)`, another
    // error as that error.
    #[test]
    fn read_before_maps_read_results() {
        let start = Instant::now();
        let run = |result: std::io::Result<Vec<u8>>| {
            let mut socket = FakeReader::new(start, Vec::from([(ms(0), result)]));
            let mut buffer = [0u8; 8];
            let count = read_before(&mut socket, &mut buffer, start + CALL_TIME, "test text");
            (count, buffer)
        };
        let (count, buffer) = run(data(b"abc"));
        assert_eq!(count.unwrap(), 3);
        assert_eq!(&buffer[..3], b"abc");
        assert_eq!(
            io_error_of(run(data(b"")).0),
            (ErrorKind::UnexpectedEof, "disconnected".to_owned())
        );
        for kind in [ErrorKind::WouldBlock, ErrorKind::TimedOut] {
            assert_eq!(run(Err(kind.into())).0.unwrap(), 0, "{kind:?}");
        }
        let reset = run(Err(ErrorKind::ConnectionReset.into())).0;
        assert_eq!(io_error_of(reset).0, ErrorKind::ConnectionReset);
    }

    // One deadline for the whole wait for the answer (doc of `NtripClient::connect`).
    // Parts of an answer that never completes come at 30, 60 and 90 ms. Each read waits
    // the time left, and the call ends at the deadline. A fresh wait of the whole call
    // time for each read would end at 190 ms.
    #[test]
    fn answer_wait_has_one_deadline_for_all_reads() {
        let start = Instant::now();
        let parts = [
            (ms(30), data(b"IC")),
            (ms(60), data(b"Y 2")),
            (ms(90), data(b"00 ")),
        ];
        let mut socket = FakeReader::new(start, Vec::from(parts));
        let result = read_answer(&mut socket, true, start + CALL_TIME);
        assert_eq!(
            io_error_of(result),
            (ErrorKind::TimedOut, "no answer from the caster".to_owned())
        );
        assert_eq!(socket.timeouts, [ms(100), ms(70), ms(40), ms(10)]);
        assert_eq!(socket.now, start + CALL_TIME);
    }

    // One deadline for the answer and the whole table (doc of `source_table`): the
    // answer took 40 ms of the call. Table lines come at 60 and 80 ms, and the line
    // `ENDSOURCETABLE` never comes.
    #[test]
    fn table_read_keeps_the_deadline_of_the_call() {
        let start = Instant::now();
        let lines = [(ms(60), data(b"STR;A\r\n")), (ms(80), data(b"STR;B\r\n"))];
        let mut socket = FakeReader::new(start, Vec::from(lines));
        socket.now = start + ms(40);
        let deadline = start + CALL_TIME;
        let mut received = TABLE_ANSWER.to_vec();
        let result = read_table(&mut socket, &mut received, TABLE_ANSWER.len(), deadline);
        assert_eq!(
            io_error_of(result),
            (ErrorKind::TimedOut, "no end of source table".to_owned())
        );
        assert_eq!(socket.timeouts, [ms(60), ms(40), ms(20)]);
        assert_eq!(socket.now, start + CALL_TIME);
        assert!(received.ends_with(b"STR;A\r\nSTR;B\r\n"));
    }

    // The read ends at the line `ENDSOURCETABLE` (C `NTRIP_RSP_TBLEND`, `src/stream.c`
    // line 116), also when the line comes in two parts, and reads no more.
    #[test]
    fn table_read_ends_at_the_end_line_in_two_parts() {
        let start = Instant::now();
        let parts = [
            (ms(10), data(b"STR;A\r\nEND")),
            (ms(20), data(b"SOURCETABLE\r\n")),
        ];
        let mut socket = FakeReader::new(start, Vec::from(parts));
        let deadline = start + CALL_TIME;
        let mut received = TABLE_ANSWER.to_vec();
        read_table(&mut socket, &mut received, TABLE_ANSWER.len(), deadline).unwrap();
        assert_eq!(
            received,
            b"SOURCETABLE 200 OK\r\nSTR;A\r\nENDSOURCETABLE\r\n"
        );
        assert_eq!(socket.reads.len(), 2);
        assert_eq!(socket.timeouts, [ms(100), ms(90)]);
    }

    // Doc of `source_table`: answer, headers and table count toward `MAX_SOURCE_TABLE`.
    // No end line at that limit gives `InvalidData`, with no read of EOF or extra bytes.
    #[test]
    fn table_read_stops_at_the_limit_and_reads_no_more() {
        let start = Instant::now();
        let deadline = start + CALL_TIME;
        let status = [TABLE_ANSWER, b"\r\n"].concat();
        let room = MAX_SOURCE_TABLE - status.len();
        let full_reads = room / HANDSHAKE_READ_SIZE;
        let final_room = room % HANDSHAKE_READ_SIZE;
        let mut filler = [b'x'; HANDSHAKE_READ_SIZE];
        filler[HANDSHAKE_READ_SIZE - 1] = b'\n';
        for over_limit in [false, true] {
            let mut arrivals = Vec::from([(ms(10), data(&status))]);
            arrivals.extend((0..full_reads).map(|_| (ms(10), data(&filler))));
            arrivals.push((
                ms(10),
                data(&filler[..final_room + usize::from(over_limit)]),
            ));
            if !over_limit {
                arrivals.push((ms(10), data(b"")));
            }
            let mut socket = FakeReader::new(start, arrivals);
            let (mut received, answer) = read_answer(&mut socket, false, deadline).unwrap();
            let Answer::SourceTable { header_len } = answer else {
                panic!("unexpected {answer:?}");
            };
            assert_eq!(header_len, TABLE_ANSWER.len());
            assert_eq!(received, status);
            let result = read_table(&mut socket, &mut received, header_len, deadline);
            assert_eq!(
                io_error_of(result),
                (
                    ErrorKind::InvalidData,
                    "source table is too long".to_owned()
                )
            );
            assert_eq!(received.len(), MAX_SOURCE_TABLE);
            assert_eq!(&received[..status.len()], status);
            assert!(
                received[status.len()..]
                    .chunks(HANDSHAKE_READ_SIZE)
                    .all(|part| part == &filler[..part.len()])
            );
            let mut expected_reads = vec![HANDSHAKE_READ_SIZE; full_reads + 1];
            expected_reads.push(final_room);
            assert_eq!(socket.reads, expected_reads);
            assert_eq!(socket.reads[1..].iter().sum::<usize>(), room);
            assert_eq!(socket.timeouts[0], CALL_TIME);
            assert_eq!(
                socket.timeouts[1..],
                vec![CALL_TIME - ms(10); full_reads + 1]
            );
            assert_eq!(socket.polls.get(), socket.reads.len());
            assert_eq!(socket.now, start + ms(10));
            assert_eq!(socket.arrivals.len(), 1);
            let (after, unread) = socket.arrivals.pop_front().unwrap();
            assert_eq!(after, ms(10));
            let expected_unread: &[u8] = if over_limit { b"x" } else { b"" };
            assert_eq!(unread.unwrap(), expected_unread);
        }
    }
}

#[cfg(test)]
pub(crate) mod source_tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    /// Scripted native boundary; time and I/O results are explicit policy inputs.
    pub(crate) struct Script {
        pub now: Instant,
        pub socket: bool,
        pub eof: bool,
        pub fail_connect: bool,
        pub prepare_advance: Duration,
        pub prepare_calls: usize,
        pub incoming: VecDeque<Vec<u8>>,
        pub takes: VecDeque<(usize, bool)>,
        pub writes: Vec<Vec<u8>>,
        pub attempts: usize,
        pub probes: usize,
        pub reads: usize,
        message: Option<String>,
    }

    struct ScriptedTransport {
        script: Arc<Mutex<Script>>,
        reconnect: Reconnect,
    }

    impl ByteStream for ScriptedTransport {
        fn read(&mut self, _: &mut [u8]) -> Result<usize, Error> {
            panic!("source used the reconnecting GET read");
        }
        fn write(&mut self, _: &[u8]) -> Result<usize, Error> {
            panic!("source used the no-wait GET write");
        }
        fn state(&self) -> StreamState {
            if self.connected() {
                StreamState::Connected
            } else {
                StreamState::Waiting
            }
        }
        fn message(&self) -> Option<String> {
            self.script.lock().unwrap().message.clone()
        }
    }

    impl Transport for ScriptedTransport {
        fn connected(&self) -> bool {
            self.script.lock().unwrap().socket
        }
        fn prepare(&mut self) -> bool {
            let mut s = self.script.lock().unwrap();
            s.prepare_calls += 1;
            let after = s.prepare_advance;
            s.now += after;
            if s.socket {
                if self.reconnect.inactive(s.now) {
                    s.socket = false;
                    s.message = Some("timeout".into());
                    self.reconnect.disconnected(s.now);
                    return false;
                }
                return true;
            }
            if !self.reconnect.may_connect(s.now) {
                return false;
            }
            s.attempts += 1;
            if std::mem::take(&mut s.fail_connect) {
                s.message = Some("connect error".into());
                return false;
            }
            s.socket = true;
            self.reconnect.connected(s.now);
            true
        }
        fn read_now(&mut self, buffer: &mut [u8], peek: bool) -> usize {
            let mut s = self.script.lock().unwrap();
            if peek {
                s.probes += 1;
            } else {
                s.reads += 1;
            }
            let result = if buffer.is_empty() {
                Ok(0)
            } else if let Some(bytes) = s.incoming.front_mut() {
                let n = buffer.len().min(bytes.len());
                buffer[..n].copy_from_slice(&bytes[..n]);
                if !peek {
                    bytes.drain(..n);
                    if bytes.is_empty() {
                        s.incoming.pop_front();
                    }
                }
                Ok(n)
            } else if s.eof {
                Ok(0)
            } else {
                Err(std::io::ErrorKind::WouldBlock.into())
            };
            match map_read_result(buffer.len(), result, DISCONNECTED) {
                Ok(n) => {
                    if !peek {
                        self.reconnect.moved(n, s.now);
                    }
                    n
                }
                Err(_) => {
                    s.socket = false;
                    s.message = Some(DISCONNECTED.into());
                    self.reconnect.disconnected(s.now);
                    0
                }
            }
        }
        fn write_bounded(&mut self, bytes: &[u8]) -> usize {
            if bytes.is_empty() {
                return 0;
            }
            let mut s = self.script.lock().unwrap();
            let (n, close) = s.takes.pop_front().unwrap_or((bytes.len(), false));
            let n = n.min(bytes.len());
            s.writes.push(bytes[..n].to_vec());
            self.reconnect.moved(n, s.now);
            if close {
                s.socket = false;
                s.message = Some("send error".into());
                self.reconnect.disconnected(s.now);
            }
            n
        }
        fn disconnect(&mut self, message: String) {
            let mut s = self.script.lock().unwrap();
            s.socket = false;
            s.message = Some(message);
            self.reconnect.disconnected(s.now);
        }
        fn set_message(&mut self, message: String) {
            self.script.lock().unwrap().message = Some(message);
        }
        fn reconnect(&mut self) -> &mut Reconnect {
            &mut self.reconnect
        }
        fn now(&self) -> Instant {
            self.script.lock().unwrap().now
        }
    }

    fn core() -> (StreamCore<ScriptedTransport>, Arc<Mutex<Script>>) {
        let script = Arc::new(Mutex::new(Script {
            now: Instant::now(),
            socket: false,
            eof: false,
            fail_connect: false,
            prepare_advance: Duration::ZERO,
            prepare_calls: 0,
            incoming: VecDeque::new(),
            takes: VecDeque::new(),
            writes: Vec::new(),
            attempts: 0,
            probes: 0,
            reads: 0,
            message: None,
        }));
        let options = StreamOptions {
            reconnect: Duration::from_millis(50),
            timeout: None,
            ..StreamOptions::default()
        };
        let tcp = ScriptedTransport {
            script: Arc::clone(&script),
            reconnect: Reconnect::new(&options),
        };
        let stream = StreamCore {
            tcp,
            request: include_bytes!("../../../testdata/reference/str2str_ntrips_request_b.txt")
                .to_vec(),
            tcp_host: "127.0.0.1".into(),
            mountpoint: "MOUNT".into(),
            password: Some(String::new()),
            phase: Phase::Request,
            buffer: Vec::new(),
            saved: Vec::new(),
            refused: false,
            activity: Activity::default(),
        };
        (stream, script)
    }

    pub(crate) fn scripted_source() -> (Box<dyn ByteStream>, Arc<Mutex<Script>>) {
        let (source, script) = core();
        (Box::new(source), script)
    }

    fn advance(script: &Arc<Mutex<Script>>) {
        script.lock().unwrap().now += Duration::from_millis(50);
    }

    #[test]
    fn ntrips_answer_fragments_tail_and_no_pre_ok_replay() {
        let (mut source, script) = core();
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"prefix O".to_vec());
        assert_eq!(source.write(b"LOST").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Waiting);
        assert_eq!(source.write(b"LOST AGAIN").unwrap(), 0);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"K\r\nabcdef".to_vec());
        let mut bytes = [0; 2];
        assert_eq!(source.read(&mut bytes).unwrap(), 2);
        assert_eq!(&bytes, b"ab");
        script.lock().unwrap().incoming.push_back(b"later".to_vec());
        assert_eq!(source.write(b"NEW").unwrap(), 3);
        let mut got = Vec::new();
        for _ in 0..5 {
            let n = source.read(&mut bytes).unwrap();
            got.extend_from_slice(&bytes[..n]);
        }
        assert_eq!(got, b"cdeflater");
        let s = script.lock().unwrap();
        assert_eq!(s.writes.len(), 2);
        assert_eq!(s.writes[1], b"NEW");
    }

    #[test]
    fn ntrips_refusal_retry_boundary_and_failed_connect_clear_error() {
        let (mut source, script) = core();
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"ERROR - Bad Password\r\n".to_vec());
        assert_eq!(source.write(b"A").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Error);
        assert_eq!(source.message().as_deref(), Some("ERROR - Bad Password"));
        {
            let mut s = script.lock().unwrap();
            s.now += Duration::from_millis(49);
            // A second time observation would cross the retry boundary.
            s.prepare_advance = Duration::from_millis(1);
        }
        assert_eq!(source.write(b"B").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Error);
        assert_eq!(script.lock().unwrap().attempts, 1);
        assert_eq!(script.lock().unwrap().prepare_calls, 1);
        {
            let mut s = script.lock().unwrap();
            s.prepare_advance = Duration::ZERO;
            s.now += Duration::from_millis(1);
            s.fail_connect = true;
        }
        assert_eq!(source.write(b"C").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Waiting);
        assert_eq!(script.lock().unwrap().attempts, 2);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"OK\r\n".to_vec());
        assert_eq!(source.write(b"D").unwrap(), 1);
        let s = script.lock().unwrap();
        assert_eq!(s.writes.len(), 3);
        assert_eq!(s.writes[0], s.writes[1]);
        assert_eq!(s.writes[2], b"D");
    }

    #[test]
    fn ntrips_close_in_read_and_write_and_before_ok() {
        for ready in [false, true] {
            for write_only in [false, true] {
                let (mut source, script) = core();
                if ready {
                    script
                        .lock()
                        .unwrap()
                        .incoming
                        .push_back(b"OK\r\n".to_vec());
                }
                source.write(&[]).unwrap();
                assert_eq!(
                    source.state(),
                    if ready {
                        StreamState::Connected
                    } else {
                        StreamState::Waiting
                    }
                );
                if ready {
                    assert_eq!(source.read(&mut []).unwrap(), 0);
                    assert_eq!(source.read(&mut [0; 3]).unwrap(), 0);
                    assert_eq!(source.state(), StreamState::Connected);
                }
                script.lock().unwrap().eof = true;
                let calls = script.lock().unwrap().writes.len();
                let n = if write_only {
                    source.write(b"MUST NOT SEND").unwrap()
                } else {
                    source.read(&mut [0; 3]).unwrap()
                };
                assert_eq!(n, 0);
                assert_eq!(source.state(), StreamState::Waiting);
                assert_eq!(source.message().as_deref(), Some(DISCONNECTED));
                assert_eq!(script.lock().unwrap().writes.len(), calls);
            }
        }
    }

    #[test]
    fn ntrips_new_connection_clears_answer_and_sends_fresh_request() {
        let (mut source, script) = core();
        script.lock().unwrap().incoming.push_back(b"O".to_vec());
        source.write(b"A").unwrap();
        script.lock().unwrap().eof = true;
        source.write(b"B").unwrap();
        assert!(source.buffer.is_empty());
        advance(&script);
        {
            let mut s = script.lock().unwrap();
            s.eof = false;
            s.incoming.push_back(b"K\r\n".to_vec());
        }
        assert_eq!(source.write(b"C").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Waiting);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"OK\r\n".to_vec());
        assert_eq!(source.write(b"D").unwrap(), 1);
        let s = script.lock().unwrap();
        assert_eq!(s.writes[0], s.writes[1]);
        assert_eq!(s.writes[2], b"D");
    }

    #[test]
    fn ntrips_partial_request_and_data_close_without_replay() {
        let (mut source, script) = core();
        script.lock().unwrap().takes.push_back((3, true));
        assert_eq!(source.write(b"A").unwrap(), 0);
        assert_eq!(source.phase, Phase::Request);
        assert!(!script.lock().unwrap().socket);
        assert_eq!(script.lock().unwrap().writes[0], b"SOU");
        assert_eq!(source.write(b"B").unwrap(), 0);
        assert_eq!(script.lock().unwrap().writes.len(), 1);
        advance(&script);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"OK\r\n".to_vec());
        source.write(&[]).unwrap();
        script.lock().unwrap().takes.push_back((2, true));
        assert_eq!(source.write(b"CDEF").unwrap(), 2);
        assert_eq!(source.state(), StreamState::Waiting);
        advance(&script);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"OK\r\n".to_vec());
        assert_eq!(source.write(b"NEW").unwrap(), 3);
        let s = script.lock().unwrap();
        assert_eq!(s.writes.len(), 5);
        assert_eq!(s.writes[1], s.writes[3]);
        assert_eq!(s.writes[2], b"CD");
        assert_eq!(s.writes[4], b"NEW");
    }

    #[test]
    fn ntrips_saved_tail_bounded_through_write_only_reconnects() {
        let (mut source, script) = core();
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"OK\r\nOLD".to_vec());
        source.write(&[]).unwrap();
        for _ in 0..8 {
            script.lock().unwrap().takes.push_back((0, true));
            source.write(b"X").unwrap();
            assert_eq!(source.saved, b"OLD");
            advance(&script);
            script
                .lock()
                .unwrap()
                .incoming
                .push_back(b"ERROR - ignored\r\nOK\r\n".to_vec());
            assert_eq!(source.write(b"NEW").unwrap(), 3);
            assert_eq!(source.saved, b"OLD");
            assert!(source.buffer.is_empty());
        }
        script.lock().unwrap().takes.push_back((0, true));
        source.write(b"X").unwrap();
        advance(&script);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"ERROR - ignored\r\nOK\r\nLATER".to_vec());
        assert_eq!(source.write(b"NEW").unwrap(), 3);
        assert!(source.buffer.is_empty());
        assert_eq!(script.lock().unwrap().incoming.front().unwrap(), b"LATER");
        let mut bytes = [0; 20];
        assert_eq!(source.read(&mut bytes).unwrap(), 3);
        assert_eq!(&bytes[..3], b"OLD");
        assert_eq!(source.read(&mut bytes).unwrap(), 5);
        assert_eq!(&bytes[..5], b"LATER");
    }

    #[test]
    fn ntrips_parser_boundaries_and_credentials_hidden() {
        let secret = ["hid", "den"].concat();
        for answer in [
            b"ERROR - Bad Mountpoint\r\n".to_vec(),
            format!("ERROR {secret}\x1b\n\r\n").into_bytes(),
            format!("ERROR {secret}\0OK\r\n").into_bytes(),
            [b"ERROR ".as_slice(), &[b'x'; 26]].concat(),
            vec![b'x'; MAX_ANSWER],
        ] {
            let (mut source, script) = core();
            source.password = Some(secret.clone());
            script.lock().unwrap().incoming.push_back(answer);
            assert_eq!(source.write(b"A").unwrap(), 0);
            assert!(matches!(
                source.state(),
                StreamState::Error | StreamState::Waiting
            ));
            let message = source.message().unwrap();
            assert!(!message.contains(&secret), "credential leak");
            assert!(!message.chars().any(char::is_control), "control leak");
            assert!(source.buffer.is_empty());
        }
        let (mut source, script) = core();
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"ERROR partial".to_vec());
        assert_eq!(source.write(b"A").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Waiting);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b" OK\r\ntail".to_vec());
        assert_eq!(source.write(b"B").unwrap(), 1);
        assert_eq!(source.buffer, b"tail");
    }

    #[test]
    fn ntrips_constructor_fields_defaults_and_diagnostics() {
        use crate::path::{Direction, StreamPath, parse_stream};
        let secret = ["hid", "den"].concat();
        for (port, expected) in [("", 80), (":1234", 1234)] {
            let (StreamPath::NtripServer(path), _) = parse_stream(
                &format!("ntrips://user:pw@127.0.0.1{port}/MOUNT:RTCM3"),
                Direction::Output,
            )
            .unwrap() else {
                panic!("path kind")
            };
            let source = NtripServerStream::new(&path, &StreamOptions::default()).unwrap();
            assert!(format!("{:?}", source.core.tcp).contains(&format!("port: {expected},")));
        }
        let (StreamPath::NtripServer(mut path), _) =
            parse_stream("ntrips://127.0.0.1/MOUNT", Direction::Output).unwrap()
        else {
            panic!("path kind")
        };
        for field in ["password", "mountpoint", "STR"] {
            for bad in ['\r', '\n', '\0'] {
                let mut path = path.clone();
                let target = match field {
                    "password" => &mut path.password,
                    "mountpoint" => &mut path.mountpoint,
                    _ => &mut path.extra,
                };
                *target = format!("{secret}{bad}");
                let error = NtripServerStream::new(&path, &StreamOptions::default()).unwrap_err();
                assert!(matches!(error, Error::NtripRequest(_)));
                assert!(
                    !format!("{error:?} {error}").contains(&secret),
                    "field leak"
                );
            }
        }
        path.password = secret.clone();
        path.host = secret.clone();
        path.mountpoint = secret.clone();
        path.extra = secret.clone();
        let source = NtripServerStream::new(&path, &StreamOptions::default()).unwrap();
        for text in [format!("{source:?}"), format!("{source:#?}")] {
            assert!(!text.contains(&secret), "debug leak");
            assert!(!text.contains("SOURCE"), "request leak");
        }
        for proxy in [
            format!("127.0.0.1:123/{secret}"),
            format!("127.0.0.1:{secret}"),
        ] {
            let options = StreamOptions {
                proxy: Some(proxy),
                ..StreamOptions::default()
            };
            let error = NtripServerStream::new(&path, &options).unwrap_err();
            assert!(matches!(
                error,
                Error::InvalidPathPart { .. } | Error::InvalidPort(_)
            ));
            assert!(
                !format!("{error:?} {error}").contains(&secret),
                "proxy leak"
            );
        }
        let options = StreamOptions {
            timeout: Some(Duration::MAX),
            ..StreamOptions::default()
        };
        assert!(matches!(
            NtripServerStream::new(&path, &options),
            Err(Error::Io(_))
        ));
    }

    #[test]
    fn ntrips_answer_size_and_nul_boundaries() {
        // C read cap is 32767 (src/stream.c:1755); formats module owns earlier refusal.
        let (mut source, script) = core();
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(vec![b'x'; MAX_ANSWER - 1]);
        assert_eq!(source.write(b"A").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Waiting);
        assert_eq!(source.buffer.len(), MAX_ANSWER - 1);
        script.lock().unwrap().incoming.push_back(vec![b'x']);
        assert_eq!(source.write(b"B").unwrap(), 0);
        assert_eq!(source.message().as_deref(), Some("response overflow"));
        assert!(source.buffer.is_empty());
        assert!(!script.lock().unwrap().socket);
        let (mut source, script) = core();
        script
            .lock()
            .unwrap()
            .incoming
            .push_back([b"ERROR ".as_slice(), &[b'x'; 25]].concat());
        assert_eq!(source.write(b"A").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Waiting);
        script.lock().unwrap().incoming.push_back(vec![b'x']);
        assert_eq!(source.write(b"B").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Error);
        assert_eq!(source.message().as_deref(), Some("ERROR - source refused"));
        let (mut source, script) = core();
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"prefix\0OK\r\n".to_vec());
        assert_eq!(source.write(b"A").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Waiting);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"OK\r\n".to_vec());
        assert_eq!(source.write(b"B").unwrap(), 0);
        assert_eq!(source.state(), StreamState::Waiting);
    }
}
