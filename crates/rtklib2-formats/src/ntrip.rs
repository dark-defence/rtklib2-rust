//! NTRIP 1.0 messages, source table and base64. No I/O.
//!
//! Bytes in, bytes and decisions out. No socket, no clock, no thread. Only `core` and
//! `alloc` items are used, so a program with its own TCP stack can drive it.
//!
//! C source: `src/stream.c` at the reference commit. Client request `reqntrip_c`
//! (1611), server request `reqntrip_s` (1592), answers `rspntrip_c` (1679) and
//! `rspntrip_s` (1640), caster `rsp_ntripc` (1952) and `send_srctbl` (1934), base64
//! `encbase64` (1572).
//!
//! Standards: base64 is RFC 4648 (section 10 has the test vectors). The source table
//! fields are those of "Networked Transport of RTCM via Internet Protocol (Ntrip)",
//! version 1.0, BKG, 2004. No copy of that document was at hand, so the field list is
//! unverified against it (see [`SourceTableEntry`]).
//!
//! The agent text is a caller value. The functions write `NTRIP <agent>`, as C writes
//! `NTRIP %s` with `NTRIP_AGENT` (`src/stream.c:108`).
//!
//! # Known differences from C
//!
//! - KD-N1: C reads at most 32767 bytes of an answer and then disconnects with the
//!   text "disconnected" (`src/stream.c:1755`, 1113-1116, 1530-1532). The port gives
//!   [`Refusal::TooLong`]. Both close the connection.
//! - KD-N2: [`caster_decision`] gives [`CasterDecision::NeedMore`] for a request that
//!   lacks `GET`, its line end, `User-Agent:` or its line end. C rejects at once
//!   (`src/stream.c:1968-1973`).
//! - KD-N3: [`client_answer`] and [`server_answer`] wait for the line end before they
//!   refuse with a text. C refuses at once with the bytes it has
//!   (`src/stream.c:1657-1660`, 1714-1717).
//! - KD-N4: a typed [`Refusal`] stands for the C texts `HTTP/1.0 401 Unauthorized`,
//!   `ERROR - Bad Password` and `ERROR - Bad Mountpoint` (`src/stream.c:119-121`).
//!   C keeps only the text.

use alloc::string::String;
use alloc::vec::Vec;

use crate::Error;

/// Default port of an NTRIP client (`NTRIP_CLI_PORT`, `src/stream.c:109`).
pub const DEFAULT_CLIENT_PORT: u16 = 2101;
/// Default port of an NTRIP server (`NTRIP_SVR_PORT`, `src/stream.c:110`).
pub const DEFAULT_SERVER_PORT: u16 = 80;

/// Answer size limit in bytes. `NTRIP_MAXRSP` is 32768 (`src/stream.c:111`); C reads at
/// most `NTRIP_MAXRSP-1` bytes (`src/stream.c:1755`, caster 2032, test 1962).
const MAX_ANSWER: usize = 32767;
/// Length of a status text (`MAXSTATMSG`, `src/stream.c:105`).
const MAX_STATUS_MSG: usize = 32;
/// Size of a `%255s` token of `sscanf` (`src/stream.c:1975`).
const MAX_TOKEN: usize = 255;

/// `NTRIP_RSP_OK_CLI` (`src/stream.c:113`).
const RSP_OK_CLIENT: &[u8] = b"ICY 200 OK\r\n";
/// `NTRIP_RSP_OK_SVR` (`src/stream.c:114`).
const RSP_OK_SERVER: &[u8] = b"OK\r\n";
/// `NTRIP_RSP_SRCTBL` (`src/stream.c:115`).
const RSP_SOURCE_TABLE: &[u8] = b"SOURCETABLE 200 OK\r\n";
/// `NTRIP_RSP_TBLEND` (`src/stream.c:116`).
const RSP_TABLE_END: &str = "ENDSOURCETABLE";
/// `NTRIP_RSP_HTTP` (`src/stream.c:117`).
const RSP_HTTP: &[u8] = b"HTTP/";
/// `NTRIP_RSP_ERROR` (`src/stream.c:118`).
const RSP_ERROR: &[u8] = b"ERROR";
/// `NTRIP_RSP_UNAUTH` (`src/stream.c:119`).
const RSP_UNAUTHORIZED: &[u8] = b"HTTP/1.0 401 Unauthorized\r\n";
/// `NTRIP_RSP_ERR_PWD` without CR LF (`src/stream.c:120`).
const RSP_BAD_PASSWORD: &[u8] = b"ERROR - Bad Password";
/// `NTRIP_RSP_ERR_MNTP` without CR LF (`src/stream.c:121`).
const RSP_BAD_MOUNTPOINT: &[u8] = b"ERROR - Bad Mountpoint";

const BASE64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 text of `bytes`, with `=` padding (RFC 4648 section 4; C `encbase64`).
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

/// URL of a caster for a request through an HTTP proxy: `http://<address>:<port>`
/// (`openntrip`, `src/stream.c:1789-1797`). `port` of `None` or `Some("")` gives
/// `default_port`.
pub fn proxy_url(address: &str, port: Option<&str>, default_port: u16) -> String {
    match port {
        Some(port) if !port.is_empty() => alloc::format!("http://{address}:{port}"),
        _ => alloc::format!("http://{address}:{default_port}"),
    }
}

/// Request of an NTRIP client (C `reqntrip_c`, `src/stream.c:1611`).
///
/// The first line is `GET <proxy_url>/<mountpoint> HTTP/1.0`; the proxy part is empty
/// when `proxy_url` is `None`. An empty `user` gives `Accept` and `Connection` lines;
/// else an `Authorization: Basic` line with base64 of `user:password`. `agent` is the
/// text after `NTRIP `.
pub fn client_request(
    mountpoint: &str,
    user: &str,
    password: &str,
    agent: &str,
    proxy_url: Option<&str>,
) -> Vec<u8> {
    let mut text = alloc::format!(
        "GET {}/{} HTTP/1.0\r\nUser-Agent: NTRIP {}\r\n",
        proxy_url.unwrap_or(""),
        mountpoint,
        agent
    );
    if user.is_empty() {
        text.push_str("Accept: */*\r\nConnection: close\r\n");
    } else {
        let credentials = alloc::format!("{user}:{password}");
        text.push_str("Authorization: Basic ");
        text.push_str(&base64_encode(credentials.as_bytes()));
        text.push_str("\r\n");
    }
    text.push_str("\r\n");
    text.into_bytes()
}

/// Request of an NTRIP server (C `reqntrip_s`, `src/stream.c:1592`).
///
/// C writes the password before the mountpoint: `SOURCE <password> <mountpoint>`.
/// `str_text` is the text of the `STR:` line. `agent` is the text after `NTRIP `.
pub fn server_request(mountpoint: &str, password: &str, str_text: &str, agent: &str) -> Vec<u8> {
    alloc::format!(
        "SOURCE {password} {mountpoint}\r\nSource-Agent: NTRIP {agent}\r\nSTR: {str_text}\r\n\r\n"
    )
    .into_bytes()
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

/// Why a caster refused a connection.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The answer was `HTTP/1.0 401 Unauthorized`.
    Unauthorized,
    /// The answer was `ERROR - Bad Password`.
    BadPassword,
    /// The answer was `ERROR - Bad Mountpoint`.
    BadMountpoint,
    /// The caster sent the source table, but the client asked for a mountpoint
    /// (C text "no mountp.").
    NoMountpoint,
    /// Other `HTTP/` answer; the text is the line from `HTTP/` to the line end.
    Http(String),
    /// Other `ERROR` answer of a server request; the text is the first line, at most
    /// 32 bytes.
    Error(String),
    /// 32767 bytes or more came with no status (KD-N1).
    TooLong,
}

impl core::fmt::Display for Refusal {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Refusal::Unauthorized => f.write_str("HTTP/1.0 401 Unauthorized"),
            Refusal::BadPassword => f.write_str("ERROR - Bad Password"),
            Refusal::BadMountpoint => f.write_str("ERROR - Bad Mountpoint"),
            Refusal::NoMountpoint => f.write_str("no mountp."),
            Refusal::Http(text) | Refusal::Error(text) => f.write_str(text),
            Refusal::TooLong => f.write_str("response overflow"),
        }
    }
}

/// First position of `needle` in `hay`.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    hay.windows(needle.len())
        .position(|window| window == needle)
}

/// Answer to a client request (C `rspntrip_c`, `src/stream.c:1679`).
///
/// `received` is every byte since the request. `has_mountpoint` is true when the
/// request named a mountpoint. Checks run in the order of C: `ICY 200 OK` anywhere
/// gives [`Answer::Stream`]; `SOURCETABLE 200 OK` gives [`Answer::SourceTable`] or
/// [`Refusal::NoMountpoint`]; `HTTP/` gives [`Refusal::Http`] (KD-N3); 32767 bytes
/// give [`Refusal::TooLong`] (KD-N1). C has no `ERROR` branch here, so a text with only
/// `ERROR` gives [`Answer::NeedMore`].
pub fn client_answer(received: &[u8], has_mountpoint: bool) -> Answer {
    if let Some(pos) = find(received, RSP_OK_CLIENT) {
        return Answer::Stream {
            header_len: pos + RSP_OK_CLIENT.len(),
        };
    }
    if let Some(pos) = find(received, RSP_SOURCE_TABLE) {
        if has_mountpoint {
            return Answer::Refused(Refusal::NoMountpoint);
        }
        return Answer::SourceTable {
            header_len: pos + RSP_SOURCE_TABLE.len(),
        };
    }
    if let Some(pos) = find(received, RSP_HTTP) {
        if let Some(end) = find(&received[pos..], b"\r") {
            let line = &received[pos..pos + end];
            return Answer::Refused(if line == &RSP_UNAUTHORIZED[..RSP_UNAUTHORIZED.len() - 2] {
                Refusal::Unauthorized
            } else {
                Refusal::Http(String::from_utf8_lossy(line).into_owned())
            });
        }
    }
    too_long_or_more(received)
}

/// Answer to a server request (C `rspntrip_s`, `src/stream.c:1640`).
///
/// `OK` plus CR LF anywhere gives [`Answer::Stream`]. `ERROR` anywhere gives a
/// [`Refusal`] (KD-N3): the first line, at most 32 bytes, is the text. 32767 bytes
/// give [`Refusal::TooLong`] (KD-N1).
pub fn server_answer(received: &[u8]) -> Answer {
    if let Some(pos) = find(received, RSP_OK_SERVER) {
        return Answer::Stream {
            header_len: pos + RSP_OK_SERVER.len(),
        };
    }
    if find(received, RSP_ERROR).is_some() {
        let head = &received[..received.len().min(MAX_STATUS_MSG)];
        let cut = find(head, b"\r");
        if cut.is_some() || received.len() >= MAX_STATUS_MSG {
            let line = &head[..cut.unwrap_or(head.len())];
            return Answer::Refused(if line == RSP_BAD_PASSWORD {
                Refusal::BadPassword
            } else if line == RSP_BAD_MOUNTPOINT {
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

/// One `STR` line of a source table (NTRIP 1.0, field order after `STR`).
///
/// A number or a flag that is empty or bad is `None`. Text fields keep the text as it is.
/// The field order and the value forms come from the planner record, not from a copy
/// of the NTRIP 1.0 document: unverified.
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
    /// Carrier: 0 no, 1 L1, 2 L1 and L2.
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
    /// True when the caster needs a NMEA GGA from the client.
    pub needs_nmea: Option<bool>,
    /// Solution: 0 single base, 1 network.
    pub solution: Option<u8>,
    /// Generator text.
    pub generator: String,
    /// Compression or encryption text.
    pub compression: String,
    /// Authentication text: `N`, `B` or `D`.
    pub authentication: String,
    /// True when the stream costs a fee.
    pub fee: Option<bool>,
    /// Bit rate in bits per second.
    pub bitrate: Option<u32>,
    /// Rest of the line.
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
        needs_nmea: flag(field(), "1", "0"),
        solution: number(field()),
        generator: String::from(field()),
        compression: String::from(field()),
        authentication: String::from(field()),
        fee: None,
        bitrate: None,
        misc: String::new(),
    };
    let fee = field();
    entry.fee = match flag(fee, "Y", "N") {
        None => flag(fee, "1", "0"),
        found => found,
    };
    entry.bitrate = number(field());
    entry.misc = String::from(field());
    Ok(entry)
}

/// Entries of the `STR` lines of a source table text (the body of a
/// `SOURCETABLE 200 OK` answer).
///
/// `CAS` and `NET` lines are skipped; [`source_table_skipped`] counts them. The table
/// must end with the line `ENDSOURCETABLE`; else the result is [`Error::Ntrip`], so a
/// cut table is no silent short table. Lines end with CR LF or LF.
pub fn parse_source_table(text: &str) -> Result<Vec<SourceTableEntry>, Error> {
    let mut entries = Vec::new();
    let mut line_count = 0;
    for (index, line) in text.split('\n').enumerate() {
        line_count = index + 1;
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line == RSP_TABLE_END {
            return Ok(entries);
        }
        if line.starts_with("STR;") {
            entries.push(parse_str_line(line, index + 1)?);
        }
    }
    Err(Error::Ntrip {
        line: line_count,
        reason: "no ENDSOURCETABLE line",
    })
}

/// Number of `CAS` and `NET` lines before `ENDSOURCETABLE` that
/// [`parse_source_table`] skips.
pub fn source_table_skipped(text: &str) -> usize {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .take_while(|line| *line != RSP_TABLE_END)
        .filter(|line| line.starts_with("CAS;") || line.starts_with("NET;"))
        .count()
}

/// What a caster does with the bytes of a client request.
#[non_exhaustive]
#[derive(Debug, PartialEq)]
pub enum CasterDecision {
    /// The request is not complete (KD-N2). Give more bytes.
    NeedMore,
    /// Good request. Send `answer` (`ICY 200 OK`), then the stream. `request_len` is
    /// the request size: up to the end of the empty line when there is one, else all
    /// bytes.
    Accept {
        /// Bytes of the request.
        request_len: usize,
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

/// Skip C `isspace` bytes.
fn skip_space(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace() && *b != 0x0b);
    &bytes[start.unwrap_or(bytes.len())..]
}

/// One `%255s` token: leading space skipped, at most 255 non-space bytes.
fn token(bytes: &[u8]) -> (&[u8], &[u8]) {
    let bytes = skip_space(bytes);
    let len = bytes
        .iter()
        .take(MAX_TOKEN)
        .take_while(|b| !b.is_ascii_whitespace() && **b != 0x0b)
        .count();
    bytes.split_at(len)
}

/// Decision of a caster for the bytes of a client request (C `rsp_ntripc`,
/// `src/stream.c:1952`).
///
/// Order of C: 32767 bytes or more reject with no answer; the text needs `GET`, a
/// line end, `User-Agent:` and a line end ([`CasterDecision::NeedMore`] when it lacks
/// them, KD-N2); `GET <url> <proto>` with `HTTP/1.0` or `HTTP/1.1`, else reject with no
/// answer; the mountpoint is the text after the first `/` of the url, and an empty or
/// other one gives [`CasterDecision::SendSourceTable`]; when `password` is not empty
/// the text from the first `Authorization:` must start with
/// `Authorization: Basic <base64 of user:password>` plus CR LF, else reject with the
/// `401` answer (`user` may be empty). A good request is accepted.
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
    let Some(get) = find(received, b"GET") else {
        return CasterDecision::NeedMore;
    };
    let from_get = &received[get..];
    let Some(line_end) = find(from_get, b"\r\n") else {
        return CasterDecision::NeedMore;
    };
    let from_line_end = &from_get[line_end..];
    let Some(agent) = find(from_line_end, b"User-Agent:") else {
        return CasterDecision::NeedMore;
    };
    if find(&from_line_end[agent..], b"\r\n").is_none() {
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
        let credentials = alloc::format!("{user}:{password}");
        let expected = alloc::format!(
            "Authorization: Basic {}\r\n",
            base64_encode(credentials.as_bytes())
        );
        let good = find(received, b"Authorization:")
            .is_some_and(|pos| received[pos..].starts_with(expected.as_bytes()));
        if !good {
            return CasterDecision::Reject {
                answer: RSP_UNAUTHORIZED.to_vec(),
            };
        }
    }
    let request_len = find(received, b"\r\n\r\n").map_or(received.len(), |pos| pos + 4);
    CasterDecision::Accept {
        request_len,
        answer: RSP_OK_CLIENT.to_vec(),
    }
}

/// Source table answer of a caster (C `send_srctbl`, `src/stream.c:1934`).
///
/// Status line, `Server: <server>`, `Date: <date_utc> UTC`, `Connection: close`,
/// `Content-Type: text/plain`, `Content-Length`, an empty line, then the body
/// `STR;<mountpoint>;<table_text>` CR LF `ENDSOURCETABLE` CR LF. `server` and `date_utc`
/// are caller texts (C: `RTKLIB EX 2.5.1` and the time as `time2str`).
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
        // All 64 symbols and a byte above 0x7f.
        assert_eq!(base64_encode(&[0xfb, 0xff, 0xbf]), "+/+/");
    }

    #[test]
    fn client_request_texts_follow_the_c_lines() {
        // `src/stream.c:1617-1630`, typed from the C lines.
        assert_eq!(
            text(&client_request("MOUNT", "", "", AGENT, None)),
            "GET /MOUNT HTTP/1.0\r\nUser-Agent: NTRIP RTKLIB/EX_2.5.1\r\n\
             Accept: */*\r\nConnection: close\r\n\r\n"
        );
        assert_eq!(
            text(&client_request("MOUNT", "user", "pw", AGENT, None)),
            "GET /MOUNT HTTP/1.0\r\nUser-Agent: NTRIP RTKLIB/EX_2.5.1\r\n\
             Authorization: Basic dXNlcjpwdw==\r\n\r\n"
        );
        // No mountpoint: the source table request.
        assert_eq!(
            text(&client_request("", "", "", AGENT, None)),
            "GET / HTTP/1.0\r\nUser-Agent: NTRIP RTKLIB/EX_2.5.1\r\n\
             Accept: */*\r\nConnection: close\r\n\r\n"
        );
        // Proxy: the url of the caster comes before the mountpoint.
        let url = proxy_url("caster.example", Some("2101"), DEFAULT_CLIENT_PORT);
        assert_eq!(
            text(&client_request("MOUNT", "user", "pw", AGENT, Some(&url))),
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
        // `src/stream.c:1598-1601`: the password comes first.
        assert_eq!(
            text(&server_request(
                "MOUNT",
                "secret",
                "MOUNT;id;RTCM 3.2",
                AGENT
            )),
            "SOURCE secret MOUNT\r\nSource-Agent: NTRIP RTKLIB/EX_2.5.1\r\n\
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
        // The text holds at most 32 bytes (`MAXSTATMSG`).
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

    // Field list of NTRIP 1.0: STR;mountpoint;identifier;format;format-details;carrier;
    // nav-system;network;country;latitude;longitude;nmea;solution;generator;
    // compr-encryp;authentication;fee;bitrate;misc.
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
        assert_eq!(first.needs_nmea, Some(true));
        assert_eq!(first.solution, Some(0));
        assert_eq!(first.generator, "sNTRIP");
        assert_eq!(first.compression, "none");
        assert_eq!(first.authentication, "B");
        assert_eq!(first.fee, Some(false));
        assert_eq!(first.bitrate, Some(9600));
        assert_eq!(first.misc, "misc one");
        let second = &entries[1];
        assert_eq!(second.mountpoint, "MOUNT2");
        assert_eq!(second.longitude, Some(-2.35));
        assert_eq!(second.needs_nmea, Some(false));
        assert_eq!(second.solution, Some(1));
        assert_eq!(second.fee, Some(true));
        assert_eq!(second.bitrate, Some(19200));
        // The last field keeps its `;`.
        assert_eq!(second.misc, "a;b");
        assert_eq!(source_table_skipped(TABLE), 2);
    }

    #[test]
    fn source_table_bad_fields_are_none() {
        let table = "STR;M;id;f;d;x;GPS;n;DEU;north;;2;7;g;c;B;maybe;fast;m\nENDSOURCETABLE\n";
        let entries = parse_source_table(table).unwrap();
        let entry = &entries[0];
        assert_eq!(entry.carrier, None);
        assert_eq!(entry.latitude, None);
        assert_eq!(entry.longitude, None);
        assert_eq!(entry.needs_nmea, None);
        assert_eq!(entry.solution, Some(7));
        assert_eq!(entry.fee, None);
        assert_eq!(entry.bitrate, None);
        // Not a finite number.
        let nan = "STR;M;;;;;;;;NaN;inf\nENDSOURCETABLE\n";
        let entry = &parse_source_table(nan).unwrap()[0];
        assert_eq!((entry.latitude, entry.longitude), (None, None));
    }

    #[test]
    fn source_table_errors() {
        assert!(matches!(
            parse_source_table("STR;;id\nENDSOURCETABLE\n"),
            Err(Error::Ntrip { line: 1, .. })
        ));
        assert!(matches!(
            parse_source_table("STR;M;id\nSTR;N;id\n"),
            Err(Error::Ntrip {
                reason: "no ENDSOURCETABLE line",
                ..
            })
        ));
        // Lines after the end line are ignored.
        let entries = parse_source_table("ENDSOURCETABLE\nSTR;late\n").unwrap();
        assert!(entries.is_empty());
    }

    fn request(url_line: &str, extra: &str) -> Vec<u8> {
        alloc::format!("{url_line}\r\nUser-Agent: NTRIP test\r\n{extra}\r\n").into_bytes()
    }

    fn auth(user: &str, password: &str) -> String {
        let credentials = alloc::format!("{user}:{password}");
        alloc::format!(
            "Authorization: Basic {}\r\n",
            base64_encode(credentials.as_bytes())
        )
    }

    #[test]
    fn caster_decisions_of_ntrip_1_0() {
        let reject = CasterDecision::Reject { answer: Vec::new() };
        let accept = |len: usize| CasterDecision::Accept {
            request_len: len,
            answer: b"ICY 200 OK\r\n".to_vec(),
        };

        // Good request, no password set; HTTP/1.0 and HTTP/1.1.
        for proto in ["HTTP/1.0", "HTTP/1.1"] {
            let good = request(&alloc::format!("GET /MOUNT {proto}"), "");
            assert_eq!(caster_decision(&good, "MOUNT", "", ""), accept(good.len()));
        }
        // Bytes after the empty line are not part of the request.
        let mut good = request("GET /MOUNT HTTP/1.0", "");
        let len = good.len();
        good.extend_from_slice(b"junk");
        assert_eq!(caster_decision(&good, "MOUNT", "", ""), accept(len));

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
        // Request in two reads: wait, then accept (C rejects the first part).
        let whole = request("GET /MOUNT HTTP/1.0", "");
        for end in [0, 3, 10, 21, 30] {
            assert_eq!(
                caster_decision(&whole[..end], "MOUNT", "", ""),
                CasterDecision::NeedMore,
                "prefix of {end} bytes"
            );
        }
        assert_eq!(
            caster_decision(&whole, "MOUNT", "", ""),
            accept(whole.len())
        );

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
            caster_decision(&request("GET /OTHER HTTP/1.0", ""), "MOUNT", "user", "pw"),
            CasterDecision::SendSourceTable
        );
    }

    #[test]
    fn caster_authorization() {
        let unauthorized = CasterDecision::Reject {
            answer: b"HTTP/1.0 401 Unauthorized\r\n".to_vec(),
        };
        let line = "GET /MOUNT HTTP/1.0";
        // Missing, wrong user, wrong password.
        assert_eq!(
            caster_decision(&request(line, ""), "MOUNT", "user", "pw"),
            unauthorized
        );
        for (user, password) in [("other", "pw"), ("user", "other")] {
            let bad = request(line, &auth(user, password));
            assert_eq!(caster_decision(&bad, "MOUNT", "user", "pw"), unauthorized);
        }
        let good = request(line, &auth("user", "pw"));
        assert!(matches!(
            caster_decision(&good, "MOUNT", "user", "pw"),
            CasterDecision::Accept { .. }
        ));
        // Empty user with a password: the text is `:pw` (`src/stream.c:1994`).
        let good = request(line, &auth("", "pw"));
        assert!(matches!(
            caster_decision(&good, "MOUNT", "", "pw"),
            CasterDecision::Accept { .. }
        ));
        // The user is not checked when the password is empty.
        let any = request(line, &auth("x", "y"));
        assert!(matches!(
            caster_decision(&any, "MOUNT", "user", ""),
            CasterDecision::Accept { .. }
        ));
        // Header text must match to the line end.
        let cut = request(line, "Authorization: Basic dXNlcjpwdw==x\r\n");
        assert_eq!(caster_decision(&cut, "MOUNT", "user", "pw"), unauthorized);
    }

    #[test]
    fn caster_limit_is_32767_bytes() {
        let mut big = request("GET /MOUNT HTTP/1.0", "");
        big.resize(MAX_ANSWER - 1, b'x');
        assert!(matches!(
            caster_decision(&big, "MOUNT", "", ""),
            CasterDecision::Accept { .. }
        ));
        big.push(b'x');
        assert_eq!(
            caster_decision(&big, "MOUNT", "", ""),
            CasterDecision::Reject { answer: Vec::new() }
        );
    }

    #[test]
    fn source_table_answer_of_ntrip_1_0() {
        // `src/stream.c:1938-1946`, typed from the C lines.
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
        let secret = "s3cr3t-pw";
        let request = client_request("M", "user", secret, AGENT, None);
        let server = server_request("M", secret, "STR", AGENT);
        // The request bytes carry the password by design; the typed results do not.
        assert!(text(&server).contains(secret));
        assert!(!text(&request).contains(secret));
        let mut shown = alloc::format!("{:?}", client_answer(b"HTTP/1.0 403 Forbidden\r\n", true));
        shown.push_str(&alloc::format!(
            "{:?}",
            server_answer(b"ERROR - Bad Password\r\n")
        ));
        for text_in in [
            alloc::format!(
                "GET /M HTTP/1.0\r\nUser-Agent: x\r\n{}\r\n",
                auth("user", secret)
            ),
            alloc::format!(
                "GET /M HTTP/1.0\r\nUser-Agent: x\r\n{}\r\n",
                auth("user", "other")
            ),
        ] {
            shown.push_str(&alloc::format!(
                "{:?}",
                caster_decision(text_in.as_bytes(), "M", "user", secret)
            ));
        }
        let error = parse_source_table("STR;;x\n").unwrap_err();
        shown.push_str(&alloc::format!("{error:?}{error}"));
        assert!(!shown.contains(secret), "{shown}");
        assert!(!shown.contains(&base64_encode(alloc::format!("user:{secret}").as_bytes())));
    }
}
