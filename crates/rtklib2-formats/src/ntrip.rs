// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! NTRIP 1.0 messages, source table and base64. No I/O.
//!
//! Bytes in, bytes and decisions out. No socket, no clock, no thread. Only `core` and
//! `alloc` items are used, so a program with its own TCP stack can drive it.
//!
//! Standards: base64 is RFC 4648 (section 10 has the test vectors). The NTRIP 1.0
//! document ("Networked Transport of RTCM via Internet Protocol (Ntrip)", version 1.0,
//! BKG, 2004) was not at hand: what this module takes from it is unverified (see
//! [`SourceTableEntry`]).
//!
//! The agent text is a caller value. The functions write `NTRIP <agent>`, as C does.
//!
//! A 0 byte ends the text, as in C: C ends its buffers with 0 and reads them with C
//! string functions. Every text search of [`client_answer`], [`server_answer`] and
//! [`caster_decision`] runs on the bytes before the first 0 byte. Size tests count
//! all bytes.
//!
//! # Known differences from C
//!
//! - KD-N1: [`client_answer`] and [`server_answer`] give [`Refusal::TooLong`] at once
//!   when 32767 bytes came with no status. C reads at most 32767 bytes, so its own
//!   size test of 32768 bytes never holds. C then asks for 0 bytes: when more bytes
//!   come or the peer closes, the read gives 0, which C takes as a close: text
//!   `disconnected`, connection closed. Else C waits. The caster limit is the same in
//!   C and port: reject with no answer at 32767 bytes.
//! - KD-N2: [`caster_decision`] gives [`CasterDecision::NeedMore`] for a request that
//!   lacks one of four parts: `GET`, the line end (CR LF) after it, `User-Agent:`
//!   after that line end, and the line end after `User-Agent:`. C drops the client at
//!   once with no answer, also when the rest of the request is still on its way. With
//!   a request that has all four parts in one read, both decide the same. A request
//!   that never gets them: C drops it at once, the port waits until 32767 bytes (then
//!   `Reject` with no answer, as C) or until the caller closes.
//! - KD-N3: [`client_answer`] and [`server_answer`] refuse with a text only when the
//!   line end is there (CR, or a 0 byte); [`server_answer`] also when 32 bytes came
//!   (the status text limit of C). C refuses at once with the bytes it has: server
//!   text is the first at most 32 bytes up to CR; client text is from `HTTP/` up to
//!   CR, or up to byte 128 of the buffer when no CR came. With the whole status line
//!   in one read, both give the same text.
//! - KD-N4: a typed [`Refusal`] stands for the C status text. `Display` gives the
//!   peer text for `Unauthorized`, `BadPassword`, `BadMountpoint` (the status texts
//!   of C without CR LF), `Http` and `Error` (the line, as C; control characters as
//!   `\u{..}`, KD-N6). Own texts: `NoMountpoint` gives `source table answer to a
//!   mountpoint request` (C text `no mountp. reconnect...` names a reconnect that
//!   this module does not do); `TooLong` gives `answer of 32767 bytes with no status`
//!   (C text `response overflow` is never reached: KD-N1).
//! - KD-N5: [`client_request`] and [`server_request`] give [`Error::NtripRequest`]
//!   when a text that goes into the request as it is (mountpoint, agent, proxy URL,
//!   server password, `STR` text) holds a CR, an LF or a 0 byte. C writes these texts
//!   into the request as they are, so a CR or an LF makes extra header lines; a 0
//!   byte cannot be in a C text. User and password of a client go base64 coded and
//!   are not checked, as in C.
//! - KD-N6: `Display` of [`Refusal::Http`] and [`Refusal::Error`] shows each control
//!   character of the peer text (`char::is_control`, for example ESC or LF) as
//!   `\u{..}` (`char::escape_unicode`). C copies the bytes into its status text as
//!   they are. The value in the variant stays as received.

use alloc::string::String;
use alloc::vec::Vec;

use crate::Error;

/// Default port of an NTRIP client (RTKLIB-EX value).
pub const DEFAULT_CLIENT_PORT: u16 = 2101;
/// Default port of an NTRIP server (RTKLIB-EX value).
pub const DEFAULT_SERVER_PORT: u16 = 80;

/// Answer size limit in bytes (RTKLIB-EX value). The size limit of C is 32768; C
/// reads at most 32767 bytes.
pub const MAX_ANSWER: usize = 32767;
/// Length of a status text (RTKLIB-EX value).
const MAX_STATUS_MSG: usize = 32;
/// Size of a token of the request line, 255 bytes (RTKLIB-EX value).
const MAX_TOKEN: usize = 255;
/// Vertical tab, a space byte of C that `u8::is_ascii_whitespace` leaves out
/// (RTKLIB-EX rule).
const VERTICAL_TAB: u8 = 0x0b;
/// Line end of the NTRIP texts.
const CRLF: &[u8] = b"\r\n";

/// Answer of a caster that starts the stream for a client (RTKLIB-EX value).
const RSP_OK_CLIENT: &[u8] = b"ICY 200 OK\r\n";
/// Answer of a caster that accepts a server (RTKLIB-EX value).
const RSP_OK_SERVER: &[u8] = b"OK\r\n";
/// Status line of a source table answer (RTKLIB-EX value).
const RSP_SOURCE_TABLE: &[u8] = b"SOURCETABLE 200 OK\r\n";
/// Last line of a source table (RTKLIB-EX value).
const RSP_TABLE_END: &str = "ENDSOURCETABLE";
/// Start of an HTTP status line (RTKLIB-EX value).
const RSP_HTTP: &[u8] = b"HTTP/";
/// Start of an error answer (RTKLIB-EX value).
const RSP_ERROR: &[u8] = b"ERROR";
/// Answer for a request with no valid authorization, without CR LF (RTKLIB-EX value).
const RSP_UNAUTHORIZED: &str = "HTTP/1.0 401 Unauthorized";
/// Answer for a bad password, without CR LF (RTKLIB-EX value).
const RSP_BAD_PASSWORD: &str = "ERROR - Bad Password";
/// Answer for a bad mountpoint, without CR LF (RTKLIB-EX value).
const RSP_BAD_MOUNTPOINT: &str = "ERROR - Bad Mountpoint";

const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 text of `bytes`, with `=` padding (RFC 4648 section 4).
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let word = (b0 << 16) | (b1 << 8) | b2;
        let sextet = |shift: u32| char::from(BASE64_TABLE[((word >> shift) & 0x3f) as usize]);
        out.push(sextet(18));
        out.push(sextet(12));
        out.push(if chunk.len() > 1 { sextet(6) } else { '=' });
        out.push(if chunk.len() > 2 { sextet(0) } else { '=' });
    }
    out
}

/// The line `Authorization: Basic <base64 of user:password>` with its CR LF. `user`
/// may be empty.
fn basic_authorization(user: &str, password: &str) -> String {
    let credentials = alloc::format!("{user}:{password}");
    alloc::format!(
        "Authorization: Basic {}\r\n",
        base64_encode(credentials.as_bytes())
    )
}

/// URL of a caster for a request through an HTTP proxy: `http://<address>:<port>`.
/// `port` of `None` or `Some("")` gives `default_port`: [`DEFAULT_CLIENT_PORT`] for a
/// client.
pub fn proxy_url(address: &str, port: Option<&str>, default_port: u16) -> String {
    match port {
        Some(port) if !port.is_empty() => alloc::format!("http://{address}:{port}"),
        _ => alloc::format!("http://{address}:{default_port}"),
    }
}

/// Request of an NTRIP client.
///
/// The first line is `GET <proxy_url>/<mountpoint> HTTP/1.0`; the proxy part is empty
/// when `proxy_url` is `None`. An empty `user` gives `Accept` and `Connection` lines;
/// else an `Authorization: Basic` line with base64 of `user:password`. `agent` is the
/// text after `NTRIP `.
///
/// # Errors
///
/// [`Error::NtripRequest`] when `mountpoint`, `agent` or `proxy_url` holds a CR, an LF
/// or a 0 byte (KD-N5).
pub fn client_request(
    mountpoint: &str,
    user: &str,
    password: &str,
    agent: &str,
    proxy_url: Option<&str>,
) -> Result<Vec<u8>, Error> {
    check_request_field("mountpoint", mountpoint)?;
    check_request_field("agent", agent)?;
    check_request_field("proxy URL", proxy_url.unwrap_or(""))?;
    let mut text = alloc::format!(
        "GET {}/{} HTTP/1.0\r\nUser-Agent: NTRIP {}\r\n",
        proxy_url.unwrap_or(""),
        mountpoint,
        agent
    );
    if user.is_empty() {
        text.push_str("Accept: */*\r\nConnection: close\r\n");
    } else {
        text.push_str(&basic_authorization(user, password));
    }
    text.push_str("\r\n");
    Ok(text.into_bytes())
}

/// KD-N5: a text of a request must hold no CR, LF or 0 byte. The error names `field`,
/// never the text.
fn check_request_field(field: &'static str, text: &str) -> Result<(), Error> {
    if text.bytes().any(|byte| matches!(byte, b'\r' | b'\n' | 0)) {
        Err(Error::NtripRequest { field })
    } else {
        Ok(())
    }
}

/// Request of an NTRIP server.
///
/// C writes the password before the mountpoint: `SOURCE <password> <mountpoint>`.
/// `str_text` is the text of the `STR:` line. `agent` is the text after `NTRIP `.
///
/// # Errors
///
/// [`Error::NtripRequest`] when `password`, `mountpoint`, `str_text` or `agent` holds a
/// CR, an LF or a 0 byte (KD-N5).
pub fn server_request(
    mountpoint: &str,
    password: &str,
    str_text: &str,
    agent: &str,
) -> Result<Vec<u8>, Error> {
    check_request_field("password", password)?;
    check_request_field("mountpoint", mountpoint)?;
    check_request_field("STR text", str_text)?;
    check_request_field("agent", agent)?;
    Ok(alloc::format!(
        "SOURCE {password} {mountpoint}\r\nSource-Agent: NTRIP {agent}\r\nSTR: {str_text}\r\n\r\n"
    )
    .into_bytes())
}

/// Judgment of the bytes that a caster answered to a client or server request.
#[non_exhaustive]
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// The answer is not complete. Give more bytes.
    NeedMore,
    /// The stream starts. `header_len` bytes up to the end of the status line are the
    /// answer; the bytes after them are stream data.
    Stream {
        /// Bytes of the answer, up to the end of the status line.
        header_len: usize,
    },
    /// The caster sent the source table (client request without a mountpoint).
    /// `header_len` is the end of the status line `SOURCETABLE 200 OK`; headers and
    /// the table text follow it.
    SourceTable {
        /// Bytes up to the end of the status line.
        header_len: usize,
    },
    /// The caster refused. Close the connection.
    Refused(Refusal),
}

/// Why a caster refused a connection. Known difference KD-N4: a typed value stands
/// for the C status text; see the module doc for the `Display` texts.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The answer was `HTTP/1.0 401 Unauthorized`.
    Unauthorized,
    /// The answer was `ERROR - Bad Password`.
    BadPassword,
    /// The answer was `ERROR - Bad Mountpoint`.
    BadMountpoint,
    /// The caster sent the source table, but the client asked for a mountpoint (C
    /// text "no mountp. reconnect..."; known difference KD-N4 of the module
    /// documentation).
    NoMountpoint,
    /// Other `HTTP/` answer; the text is the line from `HTTP/` to the line end.
    Http(String),
    /// Other `ERROR` answer of a server request; the text is the first line, at most
    /// 32 bytes.
    Error(String),
    /// 32767 bytes or more came with no status (KD-N1).
    TooLong,
}

/// Texts of KD-N4 and KD-N6. A connection error type shows a refusal with it.
impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Refusal::Unauthorized => f.write_str(RSP_UNAUTHORIZED),
            Refusal::BadPassword => f.write_str(RSP_BAD_PASSWORD),
            Refusal::BadMountpoint => f.write_str(RSP_BAD_MOUNTPOINT),
            Refusal::NoMountpoint => f.write_str("source table answer to a mountpoint request"),
            Refusal::Http(text) | Refusal::Error(text) => {
                // KD-N6: the peer text may hold control characters.
                text.chars().try_for_each(|ch| {
                    if ch.is_control() {
                        core::fmt::Display::fmt(&ch.escape_unicode(), f)
                    } else {
                        core::fmt::Write::write_char(f, ch)
                    }
                })
            }
            Refusal::TooLong => f.write_str("answer of 32767 bytes with no status"),
        }
    }
}

/// First position of `needle` in `hay`; 0 for an empty `needle`.
pub(crate) fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len())
        .position(|window| window == needle)
}

/// The bytes before the first 0 byte: the text that a C string function sees.
fn c_text(received: &[u8]) -> &[u8] {
    received.split(|b| *b == 0).next().unwrap_or(received)
}

/// The space test of C.
fn is_c_space(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte == VERTICAL_TAB
}

/// Answer to a client request.
///
/// `received` is every byte since the request. `has_mountpoint` is true when the
/// request named a mountpoint. Checks run in the order of C: the text `ICY 200 OK`
/// anywhere gives [`Answer::Stream`]; `SOURCETABLE 200 OK` gives
/// [`Answer::SourceTable`] or [`Refusal::NoMountpoint`]; `HTTP/` gives
/// [`Refusal::Http`] (KD-N3); 32767 bytes give [`Refusal::TooLong`] (KD-N1). C has no
/// `ERROR` branch here, so a text with only `ERROR` gives [`Answer::NeedMore`]. A 0
/// byte ends the text (module doc).
pub fn client_answer(received: &[u8], has_mountpoint: bool) -> Answer {
    let text = c_text(received);
    if let Some(pos) = find(text, RSP_OK_CLIENT) {
        return Answer::Stream {
            header_len: pos + RSP_OK_CLIENT.len(),
        };
    }
    if let Some(pos) = find(text, RSP_SOURCE_TABLE) {
        if has_mountpoint {
            return Answer::Refused(Refusal::NoMountpoint);
        }
        return Answer::SourceTable {
            header_len: pos + RSP_SOURCE_TABLE.len(),
        };
    }
    if let Some(pos) = find(text, RSP_HTTP) {
        let ended = text.len() < received.len();
        let end = find(&text[pos..], b"\r").or(ended.then_some(text.len() - pos));
        if let Some(end) = end {
            let line = &text[pos..pos + end];
            return Answer::Refused(if line == RSP_UNAUTHORIZED.as_bytes() {
                Refusal::Unauthorized
            } else {
                Refusal::Http(String::from_utf8_lossy(line).into_owned())
            });
        }
    }
    too_long_or_more(received)
}

/// Answer to a server request.
///
/// `OK` plus CR LF anywhere gives [`Answer::Stream`]. `ERROR` anywhere gives a
/// [`Refusal`] (KD-N3): the first line, at most 32 bytes, is the text. 32767 bytes
/// give [`Refusal::TooLong`] (KD-N1). A 0 byte ends the text (module doc).
pub fn server_answer(received: &[u8]) -> Answer {
    let text = c_text(received);
    if let Some(pos) = find(text, RSP_OK_SERVER) {
        return Answer::Stream {
            header_len: pos + RSP_OK_SERVER.len(),
        };
    }
    if find(text, RSP_ERROR).is_some() {
        let head = &text[..text.len().min(MAX_STATUS_MSG)];
        let cut = find(head, b"\r");
        let ended = text.len() < received.len();
        if cut.is_some() || ended || text.len() >= MAX_STATUS_MSG {
            let line = &head[..cut.unwrap_or(head.len())];
            return Answer::Refused(if line == RSP_BAD_PASSWORD.as_bytes() {
                Refusal::BadPassword
            } else if line == RSP_BAD_MOUNTPOINT.as_bytes() {
                Refusal::BadMountpoint
            } else {
                Refusal::Error(String::from_utf8_lossy(line).into_owned())
            });
        }
    }
    too_long_or_more(received)
}

fn too_long_or_more(received: &[u8]) -> Answer {
    if received.len() >= MAX_ANSWER {
        Answer::Refused(Refusal::TooLong)
    } else {
        Answer::NeedMore
    }
}

/// One `STR` line of a source table, fields in the order after `STR`.
///
/// The order is that of the 17 fields that the Qt and Windows GUIs of RTKLIB-EX write
/// for the caster; `misc` is from NTRIP 1.0 only. The NTRIP 1.0 document was not at
/// hand: `misc` and the meanings that the sources do not agree on are unverified. A
/// number or a flag that is empty or bad is `None`. Text fields keep the text as it
/// is.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SourceTableEntry {
    /// Mountpoint name.
    pub mountpoint: String,
    /// Identifier, usually the nearest city.
    pub identifier: String,
    /// Data format, for example `RTCM 3.2`.
    pub format: String,
    /// Format details, for example the message numbers.
    pub format_details: String,
    /// Carrier, raw. Qt GUI of RTKLIB-EX: 0 none, 1 L1, 2 L1 and L2; Windows GUI: 0
    /// to 3.
    pub carrier: Option<u8>,
    /// Navigation systems text, for example `GPS+GLO`.
    pub systems: String,
    /// Network name.
    pub network: String,
    /// Country code.
    pub country: String,
    /// Latitude in degrees.
    pub latitude: Option<f64>,
    /// Longitude in degrees.
    pub longitude: Option<f64>,
    /// NMEA field, raw. Windows GUI of RTKLIB-EX writes 0 or 1; Qt GUI writes the
    /// index 0 for "Supported" and 1 for "Unsupported". NTRIP 1.0 (unverified): 1
    /// means that the client sends GGA. The sources do not agree, so no flag.
    pub nmea: Option<u8>,
    /// Solution, raw: 0 single base, 1 network (Qt and Windows GUIs of RTKLIB-EX).
    pub solution: Option<u8>,
    /// Generator text.
    pub generator: String,
    /// Compression or encryption text.
    pub compression: String,
    /// Authentication text, raw. Windows GUI of RTKLIB-EX writes `N`, `B`, `D`; Qt
    /// GUI writes the index 0, 1, 2 for none, basic, digest.
    pub authentication: String,
    /// True when the stream costs a fee: `Y` or `1` true, `N` or `0` false. Windows
    /// GUI of RTKLIB-EX writes `N`, `Y`; Qt GUI writes the index 0 "No user fee", 1
    /// "Usage is charged".
    pub fee: Option<bool>,
    /// Bit rate in bits per second.
    pub bitrate: Option<u32>,
    /// Rest of the line (NTRIP 1.0 only, unverified).
    pub misc: String,
}

/// Number of fields of a `STR` line after the `STR` word.
const STR_FIELDS: usize = 18;

fn number<T: core::str::FromStr>(text: &str) -> Option<T> {
    text.trim().parse().ok()
}

fn degrees(text: &str) -> Option<f64> {
    number::<f64>(text).filter(|value| value.is_finite())
}

fn flag(text: &str, yes: &str, no: &str) -> Option<bool> {
    match text.trim() {
        value if value == yes => Some(true),
        value if value == no => Some(false),
        _ => None,
    }
}

fn parse_str_line(line: &str, line_no: usize) -> Result<SourceTableEntry, Error> {
    // `STR` plus 18 fields; the last field keeps any `;` it holds.
    let mut parts = line.splitn(STR_FIELDS + 1, ';');
    let _ = parts.next();
    let mut field = || parts.next().unwrap_or("");
    let mountpoint = field();
    if mountpoint.is_empty() {
        return Err(Error::Ntrip {
            line: line_no,
            reason: "STR line has no mountpoint",
        });
    }
    let mut entry = SourceTableEntry {
        mountpoint: String::from(mountpoint),
        identifier: String::from(field()),
        format: String::from(field()),
        format_details: String::from(field()),
        carrier: number(field()),
        systems: String::from(field()),
        network: String::from(field()),
        country: String::from(field()),
        latitude: degrees(field()),
        longitude: degrees(field()),
        nmea: number(field()),
        solution: number(field()),
        generator: String::from(field()),
        compression: String::from(field()),
        authentication: String::from(field()),
        fee: None,
        bitrate: None,
        misc: String::new(),
    };
    let fee = field();
    entry.fee = flag(fee, "Y", "N").or_else(|| flag(fee, "1", "0"));
    entry.bitrate = number(field());
    entry.misc = String::from(field());
    Ok(entry)
}

/// Lines of a table text with their numbers (from 1); CR LF or LF ends a line.
fn table_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_terminator('\n')
        .enumerate()
        .map(|(index, line)| (index + 1, line.strip_suffix('\r').unwrap_or(line)))
}

/// Entries of the `STR` lines of a source table text.
///
/// `text` is the body: the text after the empty line that ends the HTTP header. Lines
/// other than `STR` are skipped; [`source_table_skipped`] counts them. The table must
/// end with the line `ENDSOURCETABLE`; else the result is [`Error::Ntrip`], so a cut
/// table is no silent short table. Lines end with CR LF or LF.
pub fn parse_source_table(text: &str) -> Result<Vec<SourceTableEntry>, Error> {
    let mut entries = Vec::new();
    let mut last_line = 1;
    for (line_no, line) in table_lines(text) {
        last_line = line_no;
        if line == RSP_TABLE_END {
            return Ok(entries);
        }
        if line.starts_with("STR;") {
            entries.push(parse_str_line(line, line_no)?);
        }
    }
    Err(Error::Ntrip {
        line: last_line,
        reason: "no ENDSOURCETABLE line",
    })
}

/// Number of lines before `ENDSOURCETABLE` that are not empty and give no entry:
/// `CAS`, `NET`, any other text. Empty lines carry no data and are not counted.
///
/// `text` is the body: the text after the empty line that ends the HTTP header. Header
/// lines in `text` are counted as skipped. [`parse_source_table`] skips the same
/// lines.
pub fn source_table_skipped(text: &str) -> usize {
    table_lines(text)
        .map(|(_, line)| line)
        .take_while(|line| *line != RSP_TABLE_END)
        .filter(|line| !line.is_empty() && !line.starts_with("STR;"))
        .count()
}

/// Table text of a source table answer. `after_status` is the bytes after the status
/// line `SOURCETABLE 200 OK`. The text starts after the first empty line (end of the
/// HTTP header); with no empty line it is all of `after_status`. Give it to
/// [`parse_source_table`] and [`source_table_skipped`].
pub fn source_table_body(after_status: &[u8]) -> &[u8] {
    let mut start = 0;
    while let Some(offset) = after_status[start..].iter().position(|byte| *byte == b'\n') {
        let line = &after_status[start..start + offset];
        if line.is_empty() || line == b"\r" {
            return &after_status[start + offset + 1..];
        }
        start += offset + 1;
    }
    after_status
}

/// True when a line of `body` is `ENDSOURCETABLE`, the line that ends
/// [`parse_source_table`]. A line ends with CR LF or LF.
pub fn source_table_complete(body: &[u8]) -> bool {
    body.split(|byte| *byte == b'\n')
        .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == RSP_TABLE_END.as_bytes())
}

/// What a caster does with the bytes of a client request.
#[non_exhaustive]
#[derive(Debug, PartialEq)]
pub enum CasterDecision {
    /// The request is not complete (KD-N2). Give more bytes.
    NeedMore,
    /// Good request. Send `answer` (`ICY 200 OK`), then the stream. C drops all
    /// request bytes, also bytes after the empty line of the same read. The caller
    /// drops all of `received`.
    Accept {
        /// Bytes to send.
        answer: Vec<u8>,
    },
    /// Wrong or empty mountpoint. Send [`source_table_answer`], then close.
    SendSourceTable,
    /// Bad request. Send `answer` when it is not empty, then close.
    Reject {
        /// Bytes to send; empty for a request that C drops with no answer.
        answer: Vec<u8>,
    },
}

/// One `%255s` token: leading space skipped, at most 255 non-space bytes.
fn token(bytes: &[u8]) -> (&[u8], &[u8]) {
    let start = bytes.iter().position(|b| !is_c_space(*b));
    let bytes = &bytes[start.unwrap_or(bytes.len())..];
    let len = bytes
        .iter()
        .take(MAX_TOKEN)
        .take_while(|b| !is_c_space(**b))
        .count();
    bytes.split_at(len)
}

/// Decision of a caster for the bytes of a client request.
///
/// Order of C: 32767 bytes or more reject with no answer; the text needs `GET`, a
/// line end, `User-Agent:` and a line end ([`CasterDecision::NeedMore`] when it lacks
/// them, KD-N2); `GET <url> <proto>` with `HTTP/1.0` or `HTTP/1.1`, else reject with no
/// answer; the mountpoint is the text after the first `/` of the url, and an empty or
/// other one gives [`CasterDecision::SendSourceTable`]; when `password` is not empty
/// the text from the first `Authorization:` must start with
/// `Authorization: Basic <base64 of user:password>` plus CR LF, else reject with the
/// `401` answer (`user` may be empty). A good request is accepted. A 0 byte ends the
/// text (module doc).
pub fn caster_decision(
    received: &[u8],
    mountpoint: &str,
    user: &str,
    password: &str,
) -> CasterDecision {
    let reject = || CasterDecision::Reject { answer: Vec::new() };
    if received.len() >= MAX_ANSWER {
        return reject();
    }
    let text = c_text(received);
    let Some(get) = find(text, b"GET") else {
        return CasterDecision::NeedMore;
    };
    let from_get = &text[get..];
    let Some(line_end) = find(from_get, CRLF) else {
        return CasterDecision::NeedMore;
    };
    let from_line_end = &from_get[line_end..];
    let Some(agent) = find(from_line_end, b"User-Agent:") else {
        return CasterDecision::NeedMore;
    };
    if find(&from_line_end[agent..], CRLF).is_none() {
        return CasterDecision::NeedMore;
    }
    let (url, rest) = token(&from_get[b"GET".len()..]);
    let (proto, _) = token(rest);
    if url.is_empty() || (proto != b"HTTP/1.0" && proto != b"HTTP/1.1") {
        return reject();
    }
    let requested = url
        .iter()
        .position(|b| *b == b'/')
        .map_or(&[][..], |pos| &url[pos + 1..]);
    if requested.is_empty() || requested != mountpoint.as_bytes() {
        return CasterDecision::SendSourceTable;
    }
    if !password.is_empty() {
        let expected = basic_authorization(user, password);
        let good = find(text, b"Authorization:")
            .is_some_and(|pos| text[pos..].starts_with(expected.as_bytes()));
        if !good {
            return CasterDecision::Reject {
                answer: alloc::format!("{RSP_UNAUTHORIZED}\r\n").into_bytes(),
            };
        }
    }
    CasterDecision::Accept {
        answer: RSP_OK_CLIENT.to_vec(),
    }
}

/// Source table answer of a caster.
///
/// Status line, `Server: <server>`, `Date: <date_utc> UTC`, `Connection: close`,
/// `Content-Type: text/plain`, `Content-Length`, an empty line, then the body
/// `STR;<mountpoint>;<table_text>` CR LF `ENDSOURCETABLE` CR LF. `server` and
/// `date_utc` are caller texts (C uses the text `RTKLIB EX 2.5.1` and the time as
/// text).
pub fn source_table_answer(
    mountpoint: &str,
    table_text: &str,
    server: &str,
    date_utc: &str,
) -> Vec<u8> {
    let body = alloc::format!("STR;{mountpoint};{table_text}\r\n{RSP_TABLE_END}\r\n");
    let mut out = Vec::from(RSP_SOURCE_TABLE);
    out.extend_from_slice(
        alloc::format!(
            "Server: {server}\r\nDate: {date_utc} UTC\r\nConnection: close\r\n\
             Content-Type: text/plain\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .as_bytes(),
    );
    out.extend_from_slice(body.as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGENT: &str = "RTKLIB/EX_2.5.1";
    /// The one credential of the tests.
    const USER: &str = "user";
    const PASSWORD: &str = "pw";

    fn text(bytes: &[u8]) -> &str {
        core::str::from_utf8(bytes).unwrap()
    }

    // RFC 4648 section 10, test vectors.
    #[test]
    fn base64_matches_rfc4648_section_10() {
        let vectors: [(&str, &str); 7] = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (plain, coded) in vectors {
            assert_eq!(base64_encode(plain.as_bytes()), coded, "input {plain:?}");
        }
        // Symbols 62 and 63 (`+`, `/`) of RFC 4648 section 4, table 1: the bits of
        // 0xfb 0xff 0xbf are 111110 111111 111110 111111, worked by hand.
        assert_eq!(base64_encode(&[0xfb, 0xff, 0xbf]), "+/+/");
    }

    #[test]
    fn client_request_texts_follow_the_c_lines() {
        // Typed from the request text of RTKLIB-EX (source, read).
        assert_eq!(
            text(&client_request("MOUNT", "", "", AGENT, None).unwrap()),
            "GET /MOUNT HTTP/1.0\r\nUser-Agent: NTRIP RTKLIB/EX_2.5.1\r\n\
             Accept: */*\r\nConnection: close\r\n\r\n"
        );
        assert_eq!(
            text(&client_request("MOUNT", USER, PASSWORD, AGENT, None).unwrap()),
            "GET /MOUNT HTTP/1.0\r\nUser-Agent: NTRIP RTKLIB/EX_2.5.1\r\n\
             Authorization: Basic dXNlcjpwdw==\r\n\r\n"
        );
        // No mountpoint: the source table request.
        assert_eq!(
            text(&client_request("", "", "", AGENT, None).unwrap()),
            "GET / HTTP/1.0\r\nUser-Agent: NTRIP RTKLIB/EX_2.5.1\r\n\
             Accept: */*\r\nConnection: close\r\n\r\n"
        );
        // Proxy: the url of the caster comes before the mountpoint.
        let url = proxy_url("caster.example", Some("2101"), DEFAULT_CLIENT_PORT);
        assert_eq!(
            text(&client_request("MOUNT", USER, PASSWORD, AGENT, Some(&url)).unwrap()),
            "GET http://caster.example:2101/MOUNT HTTP/1.0\r\n\
             User-Agent: NTRIP RTKLIB/EX_2.5.1\r\nAuthorization: Basic dXNlcjpwdw==\r\n\r\n"
        );
    }

    #[test]
    fn proxy_url_uses_the_default_port() {
        assert_eq!(
            proxy_url("a.b", None, DEFAULT_CLIENT_PORT),
            "http://a.b:2101"
        );
        assert_eq!(
            proxy_url("a.b", Some(""), DEFAULT_SERVER_PORT),
            "http://a.b:80"
        );
        assert_eq!(
            proxy_url("a.b", Some("8080"), DEFAULT_SERVER_PORT),
            "http://a.b:8080"
        );
    }

    #[test]
    fn server_request_text_follows_the_c_lines() {
        // Typed from the request text of RTKLIB-EX (source, read): the password comes
        // first.
        assert_eq!(
            text(&server_request("MOUNT", PASSWORD, "MOUNT;id;RTCM 3.2", AGENT).unwrap()),
            "SOURCE pw MOUNT\r\nSource-Agent: NTRIP RTKLIB/EX_2.5.1\r\n\
             STR: MOUNT;id;RTCM 3.2\r\n\r\n"
        );
    }

    /// Feed `bytes` one by one; every prefix before `ready` must be `NeedMore`.
    fn one_by_one(bytes: &[u8], ready: usize, judge: impl Fn(&[u8]) -> Answer) -> Answer {
        for end in 0..ready {
            assert_eq!(
                judge(&bytes[..end]),
                Answer::NeedMore,
                "prefix of {end} bytes"
            );
        }
        judge(&bytes[..ready])
    }

    /// Known differences KD-N3 and KD-N4 (module doc): the refusal asserts (the
    /// `HTTP/1.1 404` line fed byte by byte, `NoMountpoint`) differ from C, which
    /// refuses at once with the bytes it has and gives a status text. The asserts for
    /// `ICY 200 OK`, the source table, `Unauthorized`, the `HTTP/1.1 404` line with a
    /// 0 byte in one read and the wait on `ERROR` are as in C. Expected values follow
    /// the rule of this crate.
    #[test]
    fn client_answers_of_ntrip_1_0() {
        let ok = b"ICY 200 OK\r\n\xd3\x00\x13data";
        assert_eq!(
            one_by_one(ok, 12, |b| client_answer(b, true)),
            Answer::Stream { header_len: 12 }
        );
        assert_eq!(client_answer(ok, true), Answer::Stream { header_len: 12 });
        // Bytes before the status are part of the header.
        assert_eq!(
            client_answer(b"xx ICY 200 OK\r\nA", true),
            Answer::Stream { header_len: 15 }
        );

        let table = b"SOURCETABLE 200 OK\r\nServer: x\r\n\r\nSTR;a";
        assert_eq!(
            one_by_one(table, 20, |b| client_answer(b, false)),
            Answer::SourceTable { header_len: 20 }
        );
        assert_eq!(
            one_by_one(table, 20, |b| client_answer(b, true)),
            Answer::Refused(Refusal::NoMountpoint)
        );

        let http = b"HTTP/1.1 404 Not Found\r\n";
        assert_eq!(
            one_by_one(http, 23, |b| client_answer(b, true)),
            Answer::Refused(Refusal::Http("HTTP/1.1 404 Not Found".into()))
        );
        // A 0 byte is a line end too (KD-N3).
        assert_eq!(
            client_answer(b"HTTP/1.1 404 Not Found\0", true),
            Answer::Refused(Refusal::Http("HTTP/1.1 404 Not Found".into()))
        );
        assert_eq!(
            client_answer(b"HTTP/1.0 401 Unauthorized\r\n", true),
            Answer::Refused(Refusal::Unauthorized)
        );
        // C has no ERROR branch in the client: it waits.
        assert_eq!(
            client_answer(b"ERROR - Bad Password\r\n", true),
            Answer::NeedMore
        );
    }

    /// Known difference KD-N1 (module doc): the assert on 32767 bytes with no status
    /// (`TooLong`) differs from C. Here the answer is refused at once; C waits until
    /// more bytes come or the peer closes, and then closes the connection (text
    /// `disconnected`). The assert on 32766 bytes and the one on a status inside the
    /// limit are as in C. Expected values follow the rule of this crate.
    #[test]
    fn client_answer_limit_is_32767_bytes() {
        let junk = alloc::vec![b'x'; MAX_ANSWER];
        assert_eq!(
            client_answer(&junk[..MAX_ANSWER - 1], true),
            Answer::NeedMore
        );
        assert_eq!(
            client_answer(&junk, true),
            Answer::Refused(Refusal::TooLong)
        );
        // A status inside the limit still wins.
        let mut long = alloc::vec![b'x'; MAX_ANSWER];
        long[10..22].copy_from_slice(RSP_OK_CLIENT);
        assert_eq!(
            client_answer(&long, true),
            Answer::Stream { header_len: 22 }
        );
    }

    /// Known differences KD-N3 and KD-N1 (module doc): the byte by byte feed of the
    /// `ERROR` line and the `TooLong` assert differ from C. The other asserts are as
    /// in C. Expected values follow the rule of this crate.
    #[test]
    fn server_answers_of_ntrip_1_0() {
        let ok = b"OK\r\nrest";
        assert_eq!(
            one_by_one(ok, 4, server_answer),
            Answer::Stream { header_len: 4 }
        );
        // C finds `OK` plus CR LF anywhere, also in `ICY 200 OK`.
        assert_eq!(
            server_answer(b"ICY 200 OK\r\n"),
            Answer::Stream { header_len: 12 }
        );

        let bad = b"ERROR - Bad Password\r\n";
        assert_eq!(
            one_by_one(bad, 21, server_answer),
            Answer::Refused(Refusal::BadPassword)
        );
        assert_eq!(
            server_answer(b"ERROR - Bad Mountpoint\r\n"),
            Answer::Refused(Refusal::BadMountpoint)
        );
        assert_eq!(
            server_answer(b"ERROR - other\r\n"),
            Answer::Refused(Refusal::Error("ERROR - other".into()))
        );
        // The text holds at most 32 bytes.
        let long = b"ERROR 0123456789012345678901234567890123456789";
        assert_eq!(
            server_answer(long),
            Answer::Refused(Refusal::Error(String::from(text(&long[..MAX_STATUS_MSG]))))
        );
        // The server has no HTTP branch.
        assert_eq!(
            server_answer(b"HTTP/1.0 401 Unauthorized\r\n"),
            Answer::NeedMore
        );

        let junk = alloc::vec![b'x'; MAX_ANSWER];
        assert_eq!(server_answer(&junk[..MAX_ANSWER - 1]), Answer::NeedMore);
        assert_eq!(server_answer(&junk), Answer::Refused(Refusal::TooLong));
    }

    /// Known difference KD-N4 (module doc): the two own texts at the end differ from
    /// C; the status texts and the peer lines are as in C.
    #[test]
    fn refusal_display_texts() {
        // The status texts of RTKLIB-EX without CR LF.
        assert_eq!(
            Refusal::Unauthorized.to_string(),
            "HTTP/1.0 401 Unauthorized"
        );
        assert_eq!(Refusal::BadPassword.to_string(), "ERROR - Bad Password");
        assert_eq!(Refusal::BadMountpoint.to_string(), "ERROR - Bad Mountpoint");
        // The line of the peer.
        assert_eq!(
            Refusal::Http("HTTP/1.1 404 x".into()).to_string(),
            "HTTP/1.1 404 x"
        );
        assert_eq!(Refusal::Error("ERROR y".into()).to_string(), "ERROR y");
        // Own texts of KD-N4.
        assert_eq!(
            Refusal::NoMountpoint.to_string(),
            "source table answer to a mountpoint request"
        );
        assert_eq!(
            Refusal::TooLong.to_string(),
            "answer of 32767 bytes with no status"
        );
    }

    // Field order after `STR`: mountpoint, identifier, format, format-details, carrier,
    // nav-system, network, country, latitude, longitude, nmea, solution, generator,
    // compr-encryp, authentication, fee, bitrate, misc.
    const TABLE: &str = "STR;MOUNT1;Berlin;RTCM 3.2;1004(1),1005/1007(5);2;GPS+GLO;NET1;DEU;\
52.52;13.40;1;0;sNTRIP;none;B;N;9600;misc one\r\n\
CAS;caster.example;2101;Example;Operator;0;DEU;50.00;8.00;http://example.invalid\r\n\
NET;NET1;Operator;B;N;http://example.invalid;http://example.invalid;none;a@example.invalid\r\n\
STR;MOUNT2;Paris;RTCM 2.3;1(1);1;GPS;NET2;FRA;48.85;-2.35;0;1;Gen;none;N;Y;19200;a;b\r\n\
ENDSOURCETABLE\r\n";

    #[test]
    fn source_table_of_ntrip_1_0() {
        let entries = parse_source_table(TABLE).unwrap();
        assert_eq!(entries.len(), 2);
        let first = &entries[0];
        assert_eq!(first.mountpoint, "MOUNT1");
        assert_eq!(first.identifier, "Berlin");
        assert_eq!(first.format, "RTCM 3.2");
        assert_eq!(first.format_details, "1004(1),1005/1007(5)");
        assert_eq!(first.carrier, Some(2));
        assert_eq!(first.systems, "GPS+GLO");
        assert_eq!(first.network, "NET1");
        assert_eq!(first.country, "DEU");
        assert_eq!(first.latitude, Some(52.52));
        assert_eq!(first.longitude, Some(13.40));
        assert_eq!(first.nmea, Some(1));
        assert_eq!(first.solution, Some(0));
        assert_eq!(first.generator, "sNTRIP");
        assert_eq!(first.compression, "none");
        assert_eq!(first.authentication, "B");
        assert_eq!(first.fee, Some(false));
        assert_eq!(first.bitrate, Some(9600));
        assert_eq!(first.misc, "misc one");
        // The last field keeps its `;`.
        let second = SourceTableEntry {
            mountpoint: "MOUNT2".into(),
            identifier: "Paris".into(),
            format: "RTCM 2.3".into(),
            format_details: "1(1)".into(),
            carrier: Some(1),
            systems: "GPS".into(),
            network: "NET2".into(),
            country: "FRA".into(),
            latitude: Some(48.85),
            longitude: Some(-2.35),
            nmea: Some(0),
            solution: Some(1),
            generator: "Gen".into(),
            compression: "none".into(),
            authentication: "N".into(),
            fee: Some(true),
            bitrate: Some(19200),
            misc: "a;b".into(),
        };
        assert_eq!(entries[1], second);
    }

    #[test]
    fn source_table_counts_the_skipped_lines() {
        // One `CAS`, one `NET`, one line of other text; an empty line is not counted.
        assert_eq!(source_table_skipped(TABLE), 2);
        let more = TABLE.replace("ENDSOURCETABLE", "\r\nXYZ;a\r\nENDSOURCETABLE");
        assert_eq!(source_table_skipped(&more), 3);
        assert_eq!(parse_source_table(&more).unwrap().len(), 2);
        // Lines after the end line are not counted.
        assert_eq!(source_table_skipped("ENDSOURCETABLE\nCAS;x\n"), 0);
    }

    #[test]
    fn source_table_bad_fields_are_none() {
        let table = "STR;M;id;f;d;x;GPS;n;DEU;north;;yes;7;g;c;B;maybe;fast;m\nENDSOURCETABLE\n";
        let entries = parse_source_table(table).unwrap();
        let entry = &entries[0];
        assert_eq!(entry.carrier, None);
        assert_eq!(entry.latitude, None);
        assert_eq!(entry.longitude, None);
        assert_eq!(entry.nmea, None);
        assert_eq!(entry.solution, Some(7));
        assert_eq!(entry.fee, None);
        assert_eq!(entry.bitrate, None);
        // Not a finite number.
        let nan = "STR;M;;;;;;;;NaN;inf\nENDSOURCETABLE\n";
        let entry = &parse_source_table(nan).unwrap()[0];
        assert_eq!((entry.latitude, entry.longitude), (None, None));
    }

    #[test]
    fn source_table_takes_the_forms_of_the_qt_gui() {
        // Qt GUI writes combo box indexes: authentication 1 (basic), fee 1 (charged).
        let table = "STR;M;id;f;d;1;GPS;n;DEU;1.5;2.5;0;1;g;c;1;1;9;m\nENDSOURCETABLE\n";
        let entry = &parse_source_table(table).unwrap()[0];
        assert_eq!(entry.authentication, "1");
        assert_eq!(entry.fee, Some(true));
    }

    #[test]
    fn source_table_errors() {
        assert!(matches!(
            parse_source_table("STR;;id\nENDSOURCETABLE\n"),
            Err(Error::Ntrip { line: 1, .. })
        ));
        // The line of the error is the last line, not an empty piece after it.
        assert!(matches!(
            parse_source_table("STR;M;id\nSTR;N;id\n"),
            Err(Error::Ntrip {
                line: 2,
                reason: "no ENDSOURCETABLE line"
            })
        ));
        assert!(matches!(
            parse_source_table("STR;M;id\nSTR;N;id"),
            Err(Error::Ntrip { line: 2, .. })
        ));
        // Lines after the end line are ignored.
        let entries = parse_source_table("ENDSOURCETABLE\nSTR;late\n").unwrap();
        assert!(entries.is_empty());
    }

    fn request(url_line: &str, extra: &str) -> Vec<u8> {
        alloc::format!("{url_line}\r\nUser-Agent: NTRIP test\r\n{extra}\r\n").into_bytes()
    }

    /// Header line built in the test, apart from `basic_authorization` of the code
    /// under test; the value comes from `base64_encode` (RFC 4648 vectors).
    fn auth_line(user: &str, password: &str) -> String {
        let credentials = alloc::format!("{user}:{password}");
        alloc::format!(
            "Authorization: Basic {}\r\n",
            base64_encode(credentials.as_bytes())
        )
    }

    /// The good header of the tests.
    fn good_auth() -> String {
        auth_line(USER, PASSWORD)
    }

    /// The good header with its first base64 symbol changed.
    fn tampered_auth() -> String {
        let mut line = good_auth();
        let at = line.find("Basic ").unwrap() + "Basic ".len();
        let symbol = if line.as_bytes()[at] == b'A' {
            "B"
        } else {
            "A"
        };
        line.replace_range(at..at + 1, symbol);
        line
    }

    fn accepted() -> CasterDecision {
        CasterDecision::Accept {
            answer: b"ICY 200 OK\r\n".to_vec(),
        }
    }

    /// Known difference KD-N2 (module doc): the `NeedMore` asserts and the request in
    /// two reads differ from C, which drops such a request at once. The assert of an
    /// empty request has no result of RTKLIB-EX: it decides nothing before the first
    /// byte. The other asserts are as in C. Expected values follow the rule of this
    /// crate.
    #[test]
    fn caster_decisions_of_ntrip_1_0() {
        let reject = CasterDecision::Reject { answer: Vec::new() };

        // Good request, no password set; HTTP/1.0 and HTTP/1.1.
        for proto in ["HTTP/1.0", "HTTP/1.1"] {
            let good = request(&alloc::format!("GET /MOUNT {proto}"), "");
            assert_eq!(caster_decision(&good, "MOUNT", "", ""), accepted());
        }
        // Bytes after the empty line: C drops them (`CasterDecision::Accept`).
        let mut good = request("GET /MOUNT HTTP/1.0", "");
        good.extend_from_slice(b"junk");
        assert_eq!(caster_decision(&good, "MOUNT", "", ""), accepted());

        // No GET, or no User-Agent: C rejects; the port waits for more bytes (KD-N2).
        assert_eq!(
            caster_decision(
                b"POST /MOUNT HTTP/1.0\r\nUser-Agent: x\r\n\r\n",
                "MOUNT",
                "",
                ""
            ),
            CasterDecision::NeedMore
        );
        assert_eq!(
            caster_decision(
                b"GET /MOUNT HTTP/1.0\r\nAccept: */*\r\n\r\n",
                "MOUNT",
                "",
                ""
            ),
            CasterDecision::NeedMore
        );
        // Known difference KD-N2 (module doc): request in two reads: wait, then
        // accept (C drops the first part).
        let whole = request("GET /MOUNT HTTP/1.0", "");
        for end in [0, 3, 10, 21, 30] {
            assert_eq!(
                caster_decision(&whole[..end], "MOUNT", "", ""),
                CasterDecision::NeedMore,
                "prefix of {end} bytes"
            );
        }
        assert_eq!(caster_decision(&whole, "MOUNT", "", ""), accepted());

        // Other protocol, missing protocol: reject with no answer.
        for line in ["GET /MOUNT HTTP/2.0", "GET /MOUNT RTSP/1.0", "GET /MOUNT"] {
            assert_eq!(
                caster_decision(&request(line, ""), "MOUNT", "", ""),
                reject,
                "{line}"
            );
        }

        // Wrong, empty or missing-slash mountpoint: the source table.
        for line in [
            "GET /OTHER HTTP/1.0",
            "GET / HTTP/1.0",
            "GET MOUNT HTTP/1.0",
        ] {
            assert_eq!(
                caster_decision(&request(line, ""), "MOUNT", "", ""),
                CasterDecision::SendSourceTable,
                "{line}"
            );
        }
        // The text after the first `/` is the mountpoint.
        assert_eq!(
            caster_decision(&request("GET /MOUNT/x HTTP/1.0", ""), "MOUNT", "", ""),
            CasterDecision::SendSourceTable
        );
        // A wrong mountpoint gets the table even without authorization.
        assert_eq!(
            caster_decision(&request("GET /OTHER HTTP/1.0", ""), "MOUNT", USER, PASSWORD),
            CasterDecision::SendSourceTable
        );
    }

    /// Source: RTKLIB-EX source, read.
    #[test]
    fn caster_authorization() {
        let unauthorized = CasterDecision::Reject {
            answer: b"HTTP/1.0 401 Unauthorized\r\n".to_vec(),
        };
        let line = "GET /MOUNT HTTP/1.0";
        // Missing, or a header that is not the good one.
        assert_eq!(
            caster_decision(&request(line, ""), "MOUNT", USER, PASSWORD),
            unauthorized
        );
        let bad = request(line, &tampered_auth());
        assert_eq!(caster_decision(&bad, "MOUNT", USER, PASSWORD), unauthorized);
        let good = request(line, &good_auth());
        assert_eq!(caster_decision(&good, "MOUNT", USER, PASSWORD), accepted());
        // Empty user with a password: the text is `:` and the password; the header of
        // `user` does not match it.
        let empty_user = request(line, &auth_line("", PASSWORD));
        assert_eq!(
            caster_decision(&empty_user, "MOUNT", "", PASSWORD),
            accepted()
        );
        assert_eq!(caster_decision(&good, "MOUNT", "", PASSWORD), unauthorized);
        // No check when the password is empty.
        assert_eq!(caster_decision(&good, "MOUNT", USER, ""), accepted());
        assert_eq!(caster_decision(&bad, "MOUNT", USER, ""), accepted());
        // Header text must match to the line end.
        let cut = request(line, &alloc::format!("{}x\r\n", good_auth().trim_end()));
        assert_eq!(caster_decision(&cut, "MOUNT", USER, PASSWORD), unauthorized);
    }

    #[test]
    fn caster_limit_is_32767_bytes() {
        let mut big = request("GET /MOUNT HTTP/1.0", "");
        big.resize(MAX_ANSWER - 1, b'x');
        assert_eq!(caster_decision(&big, "MOUNT", "", ""), accepted());
        big.push(b'x');
        assert_eq!(
            caster_decision(&big, "MOUNT", "", ""),
            CasterDecision::Reject { answer: Vec::new() }
        );
    }

    // C ends its buffer with 0 and reads it with C string functions (RTKLIB-EX
    // source, read).
    #[test]
    fn zero_byte_ends_the_text() {
        // The text search sees an empty text.
        assert_eq!(client_answer(b"\0ICY 200 OK\r\n", true), Answer::NeedMore);
        // The status text stops at the 0 byte.
        assert_eq!(
            server_answer(b"ERROR - Bad Password\0\r\n"),
            Answer::Refused(Refusal::BadPassword)
        );
        // The search does not see the `Authorization:` line behind the 0 byte.
        let head = b"GET /M HTTP/1.0\r\nUser-Agent: NTRIP t\r\n";
        let tail = alloc::format!("{}\r\n", good_auth());
        let mut cut = head.to_vec();
        cut.push(0);
        cut.extend_from_slice(tail.as_bytes());
        assert_eq!(
            caster_decision(&cut, "M", USER, PASSWORD),
            CasterDecision::Reject {
                answer: b"HTTP/1.0 401 Unauthorized\r\n".to_vec()
            }
        );
        // The same bytes with no 0 byte give a good request.
        let mut whole = head.to_vec();
        whole.extend_from_slice(tail.as_bytes());
        assert_eq!(caster_decision(&whole, "M", USER, PASSWORD), accepted());
    }

    #[test]
    fn source_table_answer_of_ntrip_1_0() {
        // Typed from the source table answer of RTKLIB-EX (source, read).
        let answer = source_table_answer(
            "MOUNT",
            "id;RTCM 3.2;;0;GPS;NET;DEU;0.00;0.00;0;0;gen;none;N;N;0;",
            "RTKLIB EX 2.5.1",
            "2026/12/09 10:00:00",
        );
        let body = "STR;MOUNT;id;RTCM 3.2;;0;GPS;NET;DEU;0.00;0.00;0;0;gen;none;N;N;0;\r\n\
                    ENDSOURCETABLE\r\n";
        let expected = alloc::format!(
            "SOURCETABLE 200 OK\r\nServer: RTKLIB EX 2.5.1\r\n\
             Date: 2026/12/09 10:00:00 UTC\r\nConnection: close\r\n\
             Content-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(text(&answer), expected);
        // A client takes the answer as a source table and parses it.
        assert_eq!(
            client_answer(&answer, false),
            Answer::SourceTable { header_len: 20 }
        );
        let table_start = text(&answer).find("STR;").unwrap();
        let entries = parse_source_table(&text(&answer)[table_start..]).unwrap();
        assert_eq!(entries[0].mountpoint, "MOUNT");
    }

    #[test]
    fn no_password_in_debug_or_error_text() {
        let request = client_request("M", USER, PASSWORD, AGENT, None).unwrap();
        let server = server_request("M", PASSWORD, "STR", AGENT).unwrap();
        // The request bytes carry the password by design; the typed results do not.
        assert!(text(&server).contains("SOURCE pw M"));
        assert!(!text(&request).contains("user:pw"));
        let mut shown = alloc::format!("{:?}", client_answer(b"HTTP/1.0 403 Forbidden\r\n", true));
        shown.push_str(&alloc::format!(
            "{:?}",
            server_answer(b"ERROR - Bad Password\r\n")
        ));
        for header in [good_auth(), tampered_auth()] {
            let text_in = alloc::format!("GET /M HTTP/1.0\r\nUser-Agent: x\r\n{header}\r\n");
            shown.push_str(&alloc::format!(
                "{:?}",
                caster_decision(text_in.as_bytes(), "M", USER, PASSWORD)
            ));
        }
        let error = parse_source_table("STR;;x\n").unwrap_err();
        shown.push_str(&alloc::format!("{error:?}{error}"));
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(!shown.contains(&base64_encode(b"user:pw")));
    }

    // Hand-made cases of the table text rule.
    #[test]
    fn source_table_body_cases() {
        assert_eq!(
            source_table_body(b"Server: x\r\n\r\nSTR;a\r\n"),
            b"STR;a\r\n"
        );
        assert_eq!(source_table_body(b"\r\nSTR;a\r\n"), b"STR;a\r\n");
        assert_eq!(source_table_body(b"\nSTR;a\n"), b"STR;a\n");
        // No empty line: all of it.
        let all = b"STR;a\r\nENDSOURCETABLE\r\n";
        assert_eq!(source_table_body(all), all);
        assert_eq!(source_table_body(b""), b"");
    }

    #[test]
    fn source_table_complete_cases() {
        assert!(source_table_complete(b"STR;a\r\nENDSOURCETABLE\r\n"));
        assert!(source_table_complete(b"ENDSOURCETABLE"));
        assert!(!source_table_complete(b"STR;ENDSOURCETABLE\r\n"));
        assert!(!source_table_complete(b"STR;a\r\n"));
    }

    // Rule of KD-N5; the expected fields come from the rule, not from the code.
    #[test]
    fn request_fields_with_a_line_end_are_refused() {
        let field = |result: Result<Vec<u8>, Error>| match result {
            Err(Error::NtripRequest { field }) => field,
            other => panic!("unexpected {other:?}"),
        };
        let client = |mountpoint, agent, url| client_request(mountpoint, "", "", agent, url);
        assert_eq!(field(client("M\r\nX: 1", AGENT, None)), "mountpoint");
        assert_eq!(field(client("M\0", AGENT, None)), "mountpoint");
        assert_eq!(field(client("M", "a\n", None)), "agent");
        assert_eq!(field(client("M", AGENT, Some("http://h\r:1"))), "proxy URL");
        // A space is sent as it is (C does the same).
        assert!(client("a b", AGENT, None).is_ok());
        let server = |password, mountpoint, str_text, agent| {
            server_request(mountpoint, password, str_text, agent)
        };
        let refused = server("p\r\n", "M", "s", AGENT);
        let text_of_error = alloc::format!("{}", refused.as_ref().unwrap_err());
        assert!(!text_of_error.contains("p\r"), "{text_of_error}");
        assert_eq!(field(refused), "password");
        assert_eq!(field(server("p", "M\n", "s", AGENT)), "mountpoint");
        assert_eq!(field(server("p", "M", "s\n", AGENT)), "STR text");
        assert_eq!(field(server("p", "M", "s", "a\r")), "agent");
    }

    // KD-N6: the text of the rule, with `\u{1b}` and `\u{a}` written as text.
    #[test]
    fn refusal_display_escapes_control_characters() {
        let shown = Refusal::Http("HTTP/1.0 500 x\u{1b}[2J\ny".into()).to_string();
        assert_eq!(shown, "HTTP/1.0 500 x\\u{1b}[2J\\u{a}y");
        let shown = Refusal::Error("ERROR a\rb".into()).to_string();
        assert_eq!(shown, "ERROR a\\u{d}b");
        assert_eq!(Refusal::Http("plain".into()).to_string(), "plain");
    }
}
