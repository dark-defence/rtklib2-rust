//! NTRIP 1.0 client for one connection: source table and stream.
//!
//! The message code (request texts, answers, source table, base64) is
//! [`rtklib2_formats::ntrip`]; this module only runs it over one TCP connection. It
//! has no reconnect: a stream that connects again is a later task (RR-144).
//!
//! C source: `src/stream.c` at the reference commit. `openntrip` (1767) makes the TCP
//! connection, `waitntrip` (1736) sends the request and waits for the answer, the
//! answer test is `rspntrip_c` (1679). Default port 2101 is `NTRIP_CLI_PORT` (109).
//!
//! # Read contract (epic rule E13)
//!
//! [`NtripClient::read`]: `Ok(n)` with `n > 0` is data; `Ok(0)` is no data within the
//! read timeout, or an empty buffer; `Err` means the connection is gone. A close by
//! the caster is `Err` of kind `UnexpectedEof` with the text `disconnected` (C
//! `src/stream.c:1530`), never `Ok(0)`. The mapping is
//! `read_result::map_read_result`.
//!
//! # Passwords
//!
//! NTRIP 1.0 sends the password base64 coded, not encrypted. The password is in no
//! `Debug`, `Display`, error text or log of this module.
//!
//! # Known differences from C
//!
//! - KD-NC1: [`NtripClient::connect`] and [`source_table`] wait for the answer and give
//!   a typed error. C sends the request and keeps trying in its stream loop; `msg`
//!   holds the text (`src/stream.c:1736-1765`).
//! - KD-NC2: agent text is `rtklib2/<crate version>` (request line `User-Agent: NTRIP
//!   rtklib2/<version>`). C writes `RTKLIB/EX_2.5.1` (`NTRIP_AGENT`, 108).
//! - KD-NC3: [`NtripClient::connect`] with an empty mountpoint hands the answer bytes
//!   from the first byte to [`NtripClient::read`] when the caster sends the source
//!   table. C does the same (it keeps the status line in the buffer, 1697-1702, 1822-
//!   1835). With a mountpoint the bytes after the line `ICY 200 OK` are the first
//!   data (1686-1690).
//! - KD-NC4: [`source_table`] always asks with an empty mountpoint, as C does for a
//!   table request (1698), also when `settings.mountpoint` is not empty. It reads until
//!   the line `ENDSOURCETABLE`, a close, the timeout, or [`MAX_SOURCE_TABLE`] bytes.
//!   The table text is the body: the text after the first empty line behind the status
//!   line; with no empty line, the text after the status line.
//! - KD-NC5: an answer with `ERROR - Bad Password` is no client answer in C
//!   (`rspntrip_c` has no `ERROR` branch); the client waits for more bytes, and a close
//!   by the caster gives the error `UnexpectedEof`.
//! - KD-NC6: the proxy is a text `host:port`. The text is split at the last `:`; a text
//!   with no port is an error (C `port error`, 1472-1476). The request URL is
//!   `http://<caster>:<port>` (1789-1796).
//! - KD-NC7: the name of the caster is resolved by the operating system with no time
//!   limit; the connect timeout runs per address after that.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use rtklib2_formats::ntrip::{
    Answer, DEFAULT_CLIENT_PORT, client_answer, client_request, parse_source_table, proxy_url,
};

pub use rtklib2_formats::ntrip::{Refusal, SourceTableEntry};

use crate::Error;
use crate::read_result::map_read_result;

/// Default read timeout of [`NtripSettings::new`]: 50 ms (start value, untested).
pub const DEFAULT_READ_TIMEOUT: Duration = Duration::from_millis(50);

/// Smallest read timeout. A std socket refuses a zero timeout.
const MIN_READ_TIMEOUT: Duration = Duration::from_millis(1);

/// Text of the error when the caster closes the connection (C `disconnected`,
/// `src/stream.c:1530`).
const DISCONNECTED: &str = "disconnected";

/// Last line of a source table (C `NTRIP_RSP_TBLEND`, `src/stream.c:117`).
const TABLE_END: &str = "ENDSOURCETABLE";

/// Most bytes that [`source_table`] reads. Own limit (C has none: it stops at 32767
/// bytes of answer, `NTRIP_MAXRSP`, 111): a real table has some hundred KB at most.
pub const MAX_SOURCE_TABLE: usize = 4 * 1024 * 1024;

/// Size of one read of the handshake.
const HANDSHAKE_READ_SIZE: usize = 4096;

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
    /// HTTP proxy as `host:port`; the request goes to it with the full caster URL.
    pub proxy: Option<String>,
    /// Agent text after `NTRIP ` in the `User-Agent` line. Default `rtklib2/<crate
    /// version>` (KD-NC2).
    pub agent: String,
    /// How long [`NtripClient::read`] waits for data.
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
            .field("proxy", &self.proxy)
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
}

fn io_error(kind: std::io::ErrorKind, text: &str) -> Error {
    Error::Io(std::io::Error::new(kind, text.to_owned()))
}

/// Splits a proxy text at the last `:`. Square brackets of an IPv6 host are removed.
fn split_proxy(text: &str) -> Result<(&str, u16), Error> {
    let (host, port) = text
        .rsplit_once(':')
        .ok_or_else(|| Error::InvalidPathPart {
            part: "proxy",
            text: text.to_owned(),
        })?;
    let port_number = port
        .parse::<u16>()
        .ok()
        .filter(|number| *number != 0 && port.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| {
            let digits = port.bytes().all(|byte| byte.is_ascii_digit());
            Error::InvalidPort(if digits {
                port.to_owned()
            } else {
                String::new()
            })
        })?;
    let host = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    if host.is_empty() {
        return Err(Error::InvalidPathPart {
            part: "proxy",
            text: text.to_owned(),
        });
    }
    Ok((host, port_number))
}

/// TCP connect with a limit for the whole call over all addresses of the name.
fn tcp_connect(host: &str, port: u16, deadline: Instant) -> Result<TcpStream, Error> {
    let mut last = io_error(
        std::io::ErrorKind::InvalidInput,
        "no address for the host name",
    );
    for address in (host, port).to_socket_addrs()? {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io_error(std::io::ErrorKind::TimedOut, "connect timeout"));
        }
        match TcpStream::connect_timeout(&address, left) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = Error::Io(error),
        }
    }
    Err(last)
}

/// Connect, send the request, read until the answer is decided (C `openntrip` and
/// `waitntrip`). One function for every new connection (task decision 3).
fn handshake(
    settings: &NtripSettings,
    mountpoint: &str,
    timeout: Duration,
) -> Result<Handshake, Error> {
    let deadline = Instant::now() + timeout;
    let (url, mut stream) = match &settings.proxy {
        Some(proxy) => {
            let (proxy_host, proxy_port) = split_proxy(proxy)?;
            let port_text = settings.port.to_string();
            let url = proxy_url(&settings.host, Some(&port_text), DEFAULT_CLIENT_PORT);
            (Some(url), tcp_connect(proxy_host, proxy_port, deadline)?)
        }
        None => (None, tcp_connect(&settings.host, settings.port, deadline)?),
    };
    let read_timeout = settings.read_timeout.max(MIN_READ_TIMEOUT);
    stream.set_read_timeout(Some(read_timeout))?;
    stream.set_write_timeout(Some(timeout.max(MIN_READ_TIMEOUT)))?;
    let request = client_request(
        mountpoint,
        &settings.user,
        &settings.password,
        &settings.agent,
        url.as_deref(),
    );
    stream.write_all(&request)?;
    let has_mountpoint = !mountpoint.is_empty();
    let mut received = Vec::new();
    let mut chunk = [0u8; HANDSHAKE_READ_SIZE];
    loop {
        match client_answer(&received, has_mountpoint) {
            Answer::NeedMore => {}
            Answer::Refused(refusal) => return Err(Error::NtripRefused(refusal)),
            answer => {
                return Ok(Handshake {
                    stream,
                    received,
                    answer,
                });
            }
        }
        if Instant::now() >= deadline {
            return Err(io_error(
                std::io::ErrorKind::TimedOut,
                "no answer from the caster",
            ));
        }
        let count = map_read_result(chunk.len(), stream.read(&mut chunk), DISCONNECTED)?;
        received.extend_from_slice(&chunk[..count]);
    }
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
}

impl NtripClient {
    /// Connects to the caster and sends the request.
    ///
    /// `timeout` limits the connect and the wait for the answer. After `ICY 200 OK`
    /// the client is ready; bytes of the same packet after the answer line are the
    /// first bytes of [`NtripClient::read`]. With an empty `settings.mountpoint` the
    /// caster sends the source table and the client hands out the answer bytes from
    /// the first byte (KD-NC3).
    ///
    /// # Errors
    ///
    /// - [`Error::NtripRefused`]: the caster refused ([`Refusal`]).
    /// - [`Error::Io`] of kind `TimedOut`: no answer in `timeout`; kind
    ///   `UnexpectedEof`: the caster closed before the answer is complete.
    /// - [`Error::InvalidPathPart`] and [`Error::InvalidPort`]: a bad proxy text.
    pub fn connect(settings: &NtripSettings, timeout: Duration) -> Result<NtripClient, Error> {
        let Handshake {
            stream,
            received,
            answer,
        } = handshake(settings, &settings.mountpoint, timeout)?;
        let skip = match answer {
            Answer::Stream { header_len } => header_len,
            // Empty mountpoint: C keeps the status line in the buffer (KD-NC3).
            _ => 0,
        };
        Ok(NtripClient {
            stream,
            pending: received,
            taken: skip,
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

    /// Writes all `bytes` to the caster (for example a GGA line).
    pub fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.stream.write_all(bytes)?;
        Ok(())
    }
}

/// Start of the table text in `rest`, the bytes after the status line: after the first
/// empty line; 0 when there is no empty line (KD-NC4).
fn body_start(rest: &[u8]) -> usize {
    let mut start = 0;
    while let Some(offset) = rest[start..].iter().position(|byte| *byte == b'\n') {
        let line = &rest[start..start + offset];
        if line.is_empty() || line == b"\r" {
            return start + offset + 1;
        }
        start += offset + 1;
    }
    0
}

/// True when a line of `text` is `ENDSOURCETABLE`.
fn has_table_end(text: &[u8]) -> bool {
    text.split(|byte| *byte == b'\n')
        .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == TABLE_END.as_bytes())
}

/// Asks the caster for its source table and parses it.
///
/// Sends the request with an empty mountpoint, whatever `settings.mountpoint` holds
/// (KD-NC4). `timeout` limits the connect, the answer and the whole table.
///
/// # Errors
///
/// - [`Error::NtripRefused`]: the caster refused.
/// - [`Error::Io`]: kind `TimedOut` (no answer or no end of table in `timeout`),
///   `UnexpectedEof` (close before the answer), `InvalidData` (more than
///   [`MAX_SOURCE_TABLE`] bytes).
/// - [`Error::SourceTable`]: the table does not parse; also a close before the line
///   `ENDSOURCETABLE`.
pub fn source_table(
    settings: &NtripSettings,
    timeout: Duration,
) -> Result<Vec<SourceTableEntry>, Error> {
    let deadline = Instant::now() + timeout;
    let Handshake {
        mut stream,
        mut received,
        answer,
    } = handshake(settings, "", timeout)?;
    let header_len = match answer {
        Answer::SourceTable { header_len } | Answer::Stream { header_len } => header_len,
        _ => 0,
    };
    let mut chunk = [0u8; HANDSHAKE_READ_SIZE];
    loop {
        let rest = &received[header_len..];
        let body = &rest[body_start(rest)..];
        if has_table_end(body) || received.len() >= MAX_SOURCE_TABLE {
            break;
        }
        if Instant::now() >= deadline {
            return Err(io_error(
                std::io::ErrorKind::TimedOut,
                "no end of source table",
            ));
        }
        match map_read_result(chunk.len(), stream.read(&mut chunk), DISCONNECTED) {
            Ok(count) => received.extend_from_slice(&chunk[..count]),
            // The caster closed: parse what came; a cut table is an error there.
            Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(error),
        }
    }
    if received.len() > MAX_SOURCE_TABLE {
        return Err(io_error(
            std::io::ErrorKind::InvalidData,
            "source table is too long",
        ));
    }
    let rest = &received[header_len..];
    let text = String::from_utf8_lossy(&rest[body_start(rest)..]);
    parse_source_table(&text).map_err(Error::SourceTable)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-made cases of the table text rule (KD-NC4) and of the proxy split (KD-NC6).
    #[test]
    fn ntrip_body_start_cases() {
        assert_eq!(body_start(b"Server: x\r\n\r\nSTR;a\r\n"), 13);
        assert_eq!(body_start(b"\r\nSTR;a\r\n"), 2);
        assert_eq!(body_start(b"\nSTR;a\n"), 1);
        // No empty line: the whole rest.
        assert_eq!(body_start(b"STR;a\r\nENDSOURCETABLE\r\n"), 0);
        assert_eq!(body_start(b""), 0);
    }

    #[test]
    fn ntrip_table_end_line_cases() {
        assert!(has_table_end(b"STR;a\r\nENDSOURCETABLE\r\n"));
        assert!(has_table_end(b"ENDSOURCETABLE"));
        assert!(!has_table_end(b"STR;ENDSOURCETABLE\r\n"));
        assert!(!has_table_end(b"STR;a\r\n"));
    }

    #[test]
    fn ntrip_split_proxy_cases() {
        assert_eq!(
            split_proxy("proxy.test:8080").unwrap(),
            ("proxy.test", 8080)
        );
        assert_eq!(split_proxy("[::1]:3128").unwrap(), ("::1", 3128));
        assert!(matches!(
            split_proxy("proxy.test"),
            Err(Error::InvalidPathPart { part: "proxy", .. })
        ));
        assert!(matches!(
            split_proxy(":80"),
            Err(Error::InvalidPathPart { .. })
        ));
        assert!(matches!(split_proxy("h:+80"), Err(Error::InvalidPort(text)) if text.is_empty()));
    }
}
