//! Parser of the stream texts of the C program `str2str` (`-in`, `-out`).
//!
//! [`parse_stream`] turns a text like `ntrip://user:pass@host:2101/MOUNT#rtcm3` into a
//! [`StreamPath`] and an optional [`StreamFormat`]. It ports C `decodefmt` and
//! `decodepath` (`app/consapp/str2str/str2str.c` lines 148-206), C `decodetcppath`
//! (`src/stream.c` lines 970-1006), the path part of C `openserial` (`src/stream.c`
//! lines 386-403) and the `::` options of C `openfile` (`src/stream.c` lines 705-713).
//! It opens nothing.
//!
//! The text of `-log` is no stream text: C passes it as it is to `stropen(STR_FILE)`
//! (`src/streamsvr.c` lines 699-700). [`parse_file_path`] reads it.
//!
//! # Passwords
//!
//! A password is the text between the first `:` and the last `@` of a TCP or NTRIP
//! text, as C `decodetcppath` reads it (`src/stream.c` lines 985 and 993-998). No
//! `Debug` text and no error holds it. A text with no `@` has no user and no password
//! (C reads it as host, port and mountpoint), and a file or serial text has none. An
//! error may show a part of such a text (a port, a mountpoint, a file option, a format
//! name), also when the user meant that part as a password.
//!
//! # Known differences from C
//!
//! C parses with `sscanf` and `strncmp` and ignores what it does not know. This parser
//! gives a typed [`Error`] instead, so a bad text never runs with a silent default.
//! Each item below is a known difference, with its id.
//!
//! - KD-P1: C does not check the direction. This parser gives
//!   [`Error::DirectionNotAllowed`] for `ntrips`, `ntripc` and `udpcli` as input and for
//!   `udpsvr` as output (help of `str2str.c` lines 74-77).
//! - KD-P2: C keeps an unknown `#name` in the path (`str2str.c` line 171). This parser
//!   does the same when the name after the last `#` is empty or has a byte that is not
//!   an ASCII letter or digit (for example a `#` in a password). A name of ASCII
//!   letters and digits that is not a format name gives [`Error::UnknownFormat`] with
//!   that name.
//! - KD-P3: C compares only the first 4 to 6 characters of the text with a scheme
//!   (`strncmp`, `str2str.c` lines 191-199), so `serialx://` is serial. This parser
//!   compares the whole scheme before `://`.
//! - KD-P4: C takes the baud rate from the list of its platform (`stream.c` lines
//!   352-355 Windows, 363-365 macOS, 370-373 Linux). This parser takes the 13 values of
//!   the Linux list (300 to 921600) on every platform; a rate that the system refuses
//!   fails at open (C on macOS lists only up to 230400, `stream.c` lines 363-365).
//! - KD-P5: C on Unix sets 7 data bits for 7 and 8 for every other value
//!   (`stream.c` line 480). This parser takes 5 to 8 and sets that size (C on Windows
//!   takes them from `BuildCommDCB`, lines 424-425). C on Unix reads parity `O` and
//!   `E` and takes every other letter as none (line 481), and stop bits 2 or else 1
//!   (line 482). This parser takes `N`, `O` and `E` (either case), and 1 or 2; other
//!   values are errors.
//! - KD-P6: C cuts the user, password and mountpoint to 255 bytes (`%.255s`,
//!   `stream.c` lines 991, 996, 998), the string to 255 bytes (`NTRIP_MAXSTR-1`, line
//!   989), and the port and the address to 255 bytes (lines 1003, 1005). This parser
//!   keeps the whole text.
//! - KD-P7: C ignores a left-out or bad number of a `::` file option and an unknown
//!   `::` option (`sscanf`, `stream.c` lines 705-711). This parser gives
//!   [`Error::InvalidPathPart`]. `::P=` takes only 4 or 8.
//! - KD-P8: C ignores a user, a password, a mountpoint and a string in `tcpsvr`,
//!   `tcpcli`, `udpsvr` and `udpcli` (it passes NULL or does not read them), and a host
//!   in `ntripc`. Plain socket fields give [`Error::InvalidPathPart`]. Rust caster
//!   URLs accept optional numeric IPv4 bind host; omitted host means all IPv4
//!   interfaces, `127.0.0.1` local only. C ignores it (`stream.c:1893`, 1905).
//!   Hostname/IPv6 caster host gives `InvalidPathPart`. See [`crate::ntrip`].
//!   C also ignores UDP input host (`stream.c` lines 2201 and 2208) and binds every
//!   IPv4 interface (line 2164). Rust accepts numeric IPv4 input host; omitted host
//!   means every IPv4 interface. A hostname or IPv6 there gives `InvalidPathPart`.
//!   C `tcpsvr` binds to a host that the text gives (`stream.c` lines 1180-1190). A
//!   host in a `tcpsvr` text gives [`Error::InvalidPathPart`]; [`StreamPath::TcpServer`]
//!   has no host, so its server listens on every address. C needs a port for `tcpsvr`,
//!   `tcpcli`, `udpsvr` and `udpcli` (lines 1239, 1472, 2203, 2263), and the help line
//!   72 shows it as optional for `tcpcli`; this parser requires it and gives
//!   [`Error::InvalidPort`] for an empty port. C needs a mountpoint for `ntripc` (line
//!   1896); so does this parser.
//! - KD-P9: a serial text has a field left out between two colons (`port::8`): C
//!   stops reading at the empty field and keeps the defaults of the rest; this parser
//!   takes the default for that field only and reads the next ones.
//! - KD-P10: a file text with an empty path and options (`::T`, `file://::x2`): C uses
//!   standard input or output (`stream.c` lines 607-611; the path is cut at the first
//!   `::`, line 719) and opens no tag file. This parser gives
//!   [`Error::InvalidPathPart`]. An empty file text with no option (`file://`) is
//!   [`StreamPath::Stdio`], as in C.
//! - KD-P11: C reads a number with `sscanf %d` (`stream.c` lines 388, 1239, 1472, 2203,
//!   2263): it takes leading blanks and a sign, stops at the first byte that is not a
//!   digit (`80x` is 80; a serial text then keeps the defaults of the next fields), and
//!   gives a port of 0 or above 65535 to the socket call. This parser takes only ASCII
//!   digits for a port, a baud rate, data bits and stop bits; a port is 1 to 65535
//!   ([`Error::InvalidPort`]); a serial value outside its list gives
//!   [`Error::InvalidSerialSetting`].

use std::fmt;
use std::net::Ipv4Addr;

use crate::Error;
use crate::serial::{FlowControl, Parity, SerialSettings, char_size, stop_bits};

/// Default baud rate of a serial text (`src/stream.c` line 349, `brate=115200`).
const DEFAULT_SERIAL_BAUD_RATE: u32 = 115_200;

/// Baud rates of a serial text: the list `br` of Linux and Windows (`src/stream.c`
/// lines 370-373 and 352-355).
pub(crate) const SERIAL_BAUD_RATES: [u32; 13] = [
    300, 600, 1200, 2400, 4800, 9600, 19_200, 38_400, 57_600, 115_200, 230_400, 460_800, 921_600,
];

/// Text of the flow control field that switches RTS and CTS on (`src/stream.c` lines
/// 432 and 483).
const FLOW_CONTROL_RTS: &str = "rts";

/// Default value of `::P=` of a file (`size_fpos=4`, `src/stream.c` line 698).
const DEFAULT_TAG_POSITION_BYTES: u8 = 4;

/// Default replay speed of a file (`speed=1.0`, `src/stream.c` line 696).
const DEFAULT_FILE_SPEED: f64 = 1.0;

/// Format names after `#` (`app/consapp/str2str/str2str.c` lines 155-170; `#cnav` of
/// line 159 is under `RTK_DISABLED`, so it is not here).
const FORMAT_NAMES: [(&str, StreamFormat); 13] = [
    ("rtcm2", StreamFormat::Rtcm2),
    ("rtcm3", StreamFormat::Rtcm3),
    ("nov", StreamFormat::Novatel),
    ("ubx", StreamFormat::Ubx),
    ("swift", StreamFormat::Swift),
    ("hemis", StreamFormat::Hemisphere),
    ("stq", StreamFormat::Skytraq),
    ("javad", StreamFormat::Javad),
    ("nvs", StreamFormat::Nvs),
    ("binex", StreamFormat::Binex),
    ("rt17", StreamFormat::Rt17),
    ("sbf", StreamFormat::Sbf),
    ("unicore", StreamFormat::Unicore),
];

/// A stream of a stream text, with the parts of its text.
///
/// The default port of an NTRIP stream (C `NTRIP_CLI_PORT` 2101 and `NTRIP_SVR_PORT`
/// 80, `src/stream.c` lines 109-110) is applied when the stream opens, so a left-out
/// port is `None`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum StreamPath {
    /// Serial port, `serial://port[:brate[:bsize[:parity[:stopb[:fctr]]]]]`.
    Serial {
        /// Port name as in the text (for example `ttyACM0` or `COM3`).
        port: String,
        /// The settings of the text; the read timeout is the default one.
        settings: SerialSettings,
    },
    /// TCP server, `tcpsvr://:port`.
    TcpServer {
        /// Port to listen on.
        port: u16,
    },
    /// TCP client, `tcpcli://addr:port`.
    TcpClient {
        /// Host name or address.
        host: String,
        /// Port to connect to.
        port: u16,
    },
    /// NTRIP client, `ntrip://[user[:passwd]@]addr[:port][/mntpnt[:str]]`.
    NtripClient(NtripPath),
    /// NTRIP server, `ntrips://[:passwd@]addr[:port]/mntpnt[:str]` (output only).
    NtripServer(NtripPath),
    /// NTRIP caster, `ntripc://[user:passwd@][addr][:port]/mntpnt[:srctbl]`.
    /// Output only; optional numeric IPv4 bind host (KD-P8).
    NtripCaster(NtripPath),
    /// UDP server, `udpsvr://[addr]:port` (input only; KD-P8).
    UdpServer {
        /// Numeric IPv4 bind address. Omitted host means [`Ipv4Addr::UNSPECIFIED`].
        address: Ipv4Addr,
        /// Port to listen on.
        port: u16,
    },
    /// UDP client, `udpcli://addr:port` (output only).
    UdpClient {
        /// Host name or address.
        host: String,
        /// Port to send to.
        port: u16,
    },
    /// File, `[file://]path[::T][::+start][::xspeed][::S=swap][::P={4|8}]`.
    File(FilePath),
    /// Standard input or output: the empty text or `file://`.
    Stdio,
}

/// Parts of an NTRIP stream text (`src/stream.c` lines 970-1006).
///
/// Made by [`parse_stream`]. The `Debug` text has no password.
#[non_exhaustive]
#[derive(Clone, PartialEq)]
pub struct NtripPath {
    /// User name, empty when left out.
    pub user: String,
    /// Password, empty when left out.
    pub password: String,
    /// Host name or address; caster accepts optional numeric IPv4 bind address.
    pub host: String,
    /// Port, `None` when left out.
    pub port: Option<u16>,
    /// Port text as typed (for example `02101`), empty when left out. C writes this
    /// text into the caster URL of a request through a proxy (`src/stream.c` lines 1792
    /// and 1796), so a client request keeps it. It is not checked against `port`: a
    /// caller that changes `port` changes this text too.
    pub port_text: String,
    /// Mountpoint, empty when left out.
    pub mountpoint: String,
    /// Text after the first `:` behind the mountpoint (`str` of a client and a
    /// server, source table text of a caster), empty when left out.
    pub extra: String,
}

impl fmt::Debug for NtripPath {
    // The password is left out of the text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NtripPath")
            .field("user", &self.user)
            .field("host", &self.host)
            .field("port", &self.port)
            .field("port_text", &self.port_text)
            .field("mountpoint", &self.mountpoint)
            .field("extra", &self.extra)
            .finish_non_exhaustive()
    }
}

/// Parts of a file stream text (`openfile`, `src/stream.c` lines 705-713).
///
/// Made by [`parse_stream`] and [`parse_file_path`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct FilePath {
    /// File path, the text before the first `::`.
    pub path: String,
    /// `::T`: the file has a time tag file.
    pub time_tag: bool,
    /// `::+start`: start offset in seconds, 0 when left out or not positive.
    pub start: f64,
    /// `::xspeed`: replay speed, 1 when left out.
    pub speed: f64,
    /// `::S=swap`: swap interval in hours, `None` when left out or not positive.
    pub swap_hours: Option<f64>,
    /// `::P=4` or `::P=8`: bytes of the file position in a time tag file, 4 when left
    /// out.
    pub tag_position_bytes: u8,
}

/// Format of a stream (the name after `#`, `str2str.c` lines 155-170).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamFormat {
    /// `#rtcm2`.
    Rtcm2,
    /// `#rtcm3`.
    Rtcm3,
    /// `#nov`: NovAtel OEM4.
    Novatel,
    /// `#ubx`: u-blox.
    Ubx,
    /// `#swift`: Swift Piksi.
    Swift,
    /// `#hemis`: Hemisphere.
    Hemisphere,
    /// `#stq`: SkyTraq.
    Skytraq,
    /// `#javad`.
    Javad,
    /// `#nvs`.
    Nvs,
    /// `#binex`.
    Binex,
    /// `#rt17`: Trimble RT17.
    Rt17,
    /// `#sbf`: Septentrio.
    Sbf,
    /// `#unicore`.
    Unicore,
}

/// Direction of a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Input stream (`-in`).
    Input,
    /// Output stream (`-out`).
    Output,
}

impl fmt::Display for Direction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Direction::Input => "input",
            Direction::Output => "output",
        })
    }
}

/// Parses a stream text of `str2str`.
///
/// The text is `[scheme://]path[#format]`. The text after the last `#` is the format
/// name when it is ASCII letters and digits only (known difference KD-P2); another text
/// stays in the path. No `://` means a file; an empty text (after the format) or
/// `file://` means standard input or output. Schemes: `serial`, `tcpsvr`, `tcpcli`,
/// `ntrip`, `ntrips`, `ntripc`, `file`, `udpsvr`, `udpcli`.
/// UDP input accepts an optional numeric IPv4 bind address; omitted host means
/// every IPv4 interface (KD-P8). `udpsvr://127.0.0.1:5000` limits input to this host.
///
/// Known differences from C are in the [module documentation](self).
///
/// # Errors
///
/// - [`Error::UnknownScheme`]: the scheme is not in the list.
/// - [`Error::InvalidPort`]: a port is not a number from 1 to 65535, or is left out
///   where it is needed.
/// - [`Error::InvalidSerialSetting`]: a serial rate, size, parity, stop bits or flow
///   control value is outside the C values.
/// - [`Error::UnknownFormat`]: the text after the last `#` is ASCII letters and digits
///   and not a format name (KD-P2).
/// - [`Error::SerialTcpPort`]: a serial text has `#port`.
/// - [`Error::DirectionNotAllowed`]: the kind cannot have `direction`.
/// - [`Error::InvalidPathPart`]: another part is missing, empty or not valid.
///
/// # Example
///
/// ```
/// use rtklib2_stream::path::{parse_stream, Direction, StreamFormat, StreamPath};
///
/// # fn main() -> Result<(), rtklib2_stream::Error> {
/// let (path, format) =
///     parse_stream("tcpcli://base.example:5000#ubx", Direction::Input)?;
/// assert_eq!(
///     path,
///     StreamPath::TcpClient { host: "base.example".to_owned(), port: 5000 }
/// );
/// assert_eq!(format, Some(StreamFormat::Ubx));
/// # Ok(())
/// # }
/// ```
pub fn parse_stream(
    text: &str,
    direction: Direction,
) -> Result<(StreamPath, Option<StreamFormat>), Error> {
    let (body, format) = split_format(text)?;
    let path = parse_body(body)?;
    check_direction(&path, direction)?;
    Ok((path, format))
}

/// Splits the format name after the last `#` (C `decodefmt`, `str2str.c` lines
/// 148-174). A name that is empty or has a byte that is not an ASCII letter or digit
/// stays in the path, as C keeps an unknown name (line 171; known difference KD-P2).
fn split_format(text: &str) -> Result<(&str, Option<StreamFormat>), Error> {
    let Some(index) = text.rfind('#') else {
        return Ok((text, None));
    };
    let (body, name) = (&text[..index], &text[index + 1..]);
    if let Some((_, format)) = FORMAT_NAMES.iter().find(|(known, _)| *known == name) {
        return Ok((body, Some(*format)));
    }
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Ok((text, None));
    }
    // A serial `#port` is read by `parse_serial` (one owner of that rule); the text
    // goes through whole.
    if text.starts_with("serial://") && digits::<u32>(name).is_some() {
        return Ok((text, None));
    }
    Err(Error::UnknownFormat(name.to_owned()))
}

/// Parses the text without the format (C `decodepath`, `str2str.c` lines 176-206).
fn parse_body(body: &str) -> Result<StreamPath, Error> {
    if body.is_empty() {
        return Ok(StreamPath::Stdio);
    }
    let Some((scheme, rest)) = body.split_once("://") else {
        return Ok(StreamPath::File(parse_file(body)?));
    };
    match scheme {
        "serial" => parse_serial(rest),
        "tcpsvr" => {
            let (_, port) = plain_tcp(rest, false)?;
            Ok(StreamPath::TcpServer { port })
        }
        "tcpcli" => {
            let (host, port) = plain_tcp(rest, true)?;
            Ok(StreamPath::TcpClient { host, port })
        }
        "udpsvr" => {
            let parts = plain_parts(rest)?;
            let address = if parts.host.is_empty() {
                Ipv4Addr::UNSPECIFIED
            } else {
                parts.host.parse().map_err(|_| part_error("host", ""))?
            };
            let port = parse_port(parts.port)?;
            Ok(StreamPath::UdpServer { address, port })
        }
        "udpcli" => {
            let (host, port) = plain_tcp(rest, true)?;
            Ok(StreamPath::UdpClient { host, port })
        }
        "ntrip" => Ok(StreamPath::NtripClient(ntrip_path(rest, true, false)?)),
        "ntrips" => Ok(StreamPath::NtripServer(ntrip_path(rest, true, false)?)),
        "ntripc" => Ok(StreamPath::NtripCaster(ntrip_path(rest, false, true)?)),
        // `file://` with nothing behind it: standard input or output (`str2str.c` lines
        // 197 and 204; `src/stream.c` lines 607-611).
        "file" if rest.is_empty() => Ok(StreamPath::Stdio),
        "file" => Ok(StreamPath::File(parse_file(rest)?)),
        other => Err(Error::UnknownScheme(alphanumeric_or_empty(other))),
    }
}

/// Checks the direction (help of `str2str.c` lines 74-77).
fn check_direction(path: &StreamPath, direction: Direction) -> Result<(), Error> {
    let (scheme, allowed) = match path {
        StreamPath::NtripServer(_) => ("ntrips", Direction::Output),
        StreamPath::NtripCaster(_) => ("ntripc", Direction::Output),
        StreamPath::UdpClient { .. } => ("udpcli", Direction::Output),
        StreamPath::UdpServer { .. } => ("udpsvr", Direction::Input),
        _ => return Ok(()),
    };
    if direction == allowed {
        Ok(())
    } else {
        Err(Error::DirectionNotAllowed { scheme, direction })
    }
}

/// The number of a text of ASCII digits only (no sign, no space), else `None`.
fn digits<T: std::str::FromStr>(text: &str) -> Option<T> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// The text when it is ASCII letters and digits only, else empty text. For the scheme:
/// a text before `://` with other bytes is no scheme name and may hold a user and a
/// password (`user:pw@host://...`, scheme left out), so the error does not show it.
fn alphanumeric_or_empty(text: &str) -> String {
    if text.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        text.to_owned()
    } else {
        String::new()
    }
}

/// The text when it is ASCII digits only, else empty text. For a port and a serial
/// `#port`: other text there is no number and is not shown. Best effort for a text with
/// a left-out `@`, no promise (module doc, section Passwords).
fn digits_or_empty(text: &str) -> String {
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.to_owned()
    } else {
        String::new()
    }
}

/// Parses a port text: a number from 1 to 65535.
fn parse_port(text: &str) -> Result<u16, Error> {
    digits::<u16>(text)
        .filter(|port| *port != 0)
        .ok_or_else(|| Error::InvalidPort(digits_or_empty(text)))
}

/// Parts of a TCP or NTRIP path.
struct TcpParts<'a> {
    user: &'a str,
    /// None for omitted field; Some for an explicit field, including empty.
    password: Option<&'a str>,
    host: &'a str,
    port: &'a str,
    mountpoint: &'a str,
    extra: &'a str,
}

/// Splits `[user[:passwd]@]addr[:port][/mntpnt[:str]]` as C `decodetcppath`
/// (`src/stream.c` lines 970-1006): the last `@` ends the user part (and its first `:`
/// splits the user and the password), the first `/` behind it starts the mountpoint,
/// the first `:` behind that `/` starts the string, the first `:` of the rest splits
/// the host and the port.
fn split_tcp_path(path: &str) -> TcpParts<'_> {
    let at_start = path.rfind('@').unwrap_or(0);
    let mut head = path;
    let mut mountpoint = "";
    let mut extra = "";
    if let Some(offset) = path[at_start..].find('/') {
        let slash = at_start + offset;
        let tail = &path[slash + 1..];
        match tail.split_once(':') {
            Some((name, rest)) => {
                mountpoint = name;
                extra = rest;
            }
            None => mountpoint = tail,
        }
        head = &path[..slash];
    }
    let (user, password, rest) = match head.rfind('@') {
        Some(index) => {
            let info = &head[..index];
            let (user, password) = info
                .split_once(':')
                .map_or((info, None), |(user, password)| (user, Some(password)));
            (user, password, &head[index + 1..])
        }
        None => ("", None, head),
    };
    let (host, port) = rest.split_once(':').unwrap_or((rest, ""));
    TcpParts {
        user,
        password,
        host,
        port,
        mountpoint,
        extra,
    }
}

/// Path of `tcpsvr`, `tcpcli` and `udpcli`: `[addr]:port`. A TCP server has no
/// host; a client needs one. Gives the host and the port.
///
/// Also reads the NTRIP proxy text, as C `opentcpcli` does (`src/stream.c` lines 1471,
/// 1797-1800; KD-NC4 of [`crate::ntrip`]).
pub(crate) fn plain_tcp(text: &str, need_host: bool) -> Result<(String, u16), Error> {
    let parts = plain_parts(text)?;
    // The part name is enough: the host is empty, or a host where none is allowed;
    // no error shows the user part.
    if need_host && parts.host.is_empty() {
        return Err(part_error("host", ""));
    }
    if !need_host && !parts.host.is_empty() {
        return Err(part_error("host", ""));
    }
    let port = parse_port(parts.port)?;
    Ok((parts.host.to_owned(), port))
}

/// Rejects nonempty user/password and mount/string parts of plain socket paths.
fn plain_parts(text: &str) -> Result<TcpParts<'_>, Error> {
    let parts = split_tcp_path(text);
    if !parts.user.is_empty() || parts.password.is_some_and(|password| !password.is_empty()) {
        return Err(part_error("user and password", ""));
    }
    if !parts.mountpoint.is_empty() || !parts.extra.is_empty() {
        return Err(part_error("mountpoint", parts.mountpoint));
    }
    Ok(parts)
}

/// The part of a TCP or NTRIP text after its last `@`, the whole text when it has none:
/// the user and the password stand before that `@` (C `decodetcppath`, `src/stream.c`
/// lines 985 and 993-1000). For `Debug` texts of a proxy.
pub(crate) fn without_user_part(text: &str) -> &str {
    text.rfind('@').map_or(text, |at| &text[at + 1..])
}

/// Path of `ntrip`, `ntrips` and `ntripc`. A client and a server need a host; a caster
/// accepts optional numeric IPv4 bind host and needs a mountpoint (KD-P8).
fn ntrip_path(text: &str, need_host: bool, need_mountpoint: bool) -> Result<NtripPath, Error> {
    let parts = split_tcp_path(text);
    if need_host && parts.host.is_empty() {
        return Err(part_error("host", ""));
    }
    if !need_host {
        caster_host(parts.host)?;
    }
    if need_mountpoint && parts.mountpoint.is_empty() {
        return Err(part_error("mountpoint", ""));
    }
    let port = if parts.port.is_empty() {
        None
    } else {
        Some(parse_port(parts.port)?)
    };
    Ok(NtripPath {
        user: parts.user.to_owned(),
        password: parts.password.map(str::to_owned).unwrap_or_default(),
        host: parts.host.to_owned(),
        port,
        port_text: parts.port.to_owned(),
        mountpoint: parts.mountpoint.to_owned(),
        extra: parts.extra.to_owned(),
    })
}

/// Selected caster URL bind rule. Shared by parser and materialized-path factory.
pub(crate) fn caster_host(host: &str) -> Result<Ipv4Addr, Error> {
    if host.is_empty() {
        Ok(Ipv4Addr::UNSPECIFIED)
    } else {
        host.parse().map_err(|_| part_error("host", ""))
    }
}

/// An [`Error::InvalidPathPart`].
fn part_error(part: &'static str, text: &str) -> Error {
    Error::InvalidPathPart {
        part,
        text: text.to_owned(),
    }
}

/// An [`Error::InvalidSerialSetting`].
fn setting_error(setting: &'static str, value: &str) -> Error {
    Error::InvalidSerialSetting {
        setting,
        value: value.to_owned(),
    }
}

/// Parses `port[:brate[:bsize[:parity[:stopb[:fctr]]]]]` (`src/stream.c` lines
/// 386-403). An empty field takes the default value (known difference KD-P9).
fn parse_serial(text: &str) -> Result<StreamPath, Error> {
    // C reads the TCP port at the first `#` (`src/stream.c` lines 392-393); not
    // supported.
    if let Some((_, tcp_port)) = text.split_once('#') {
        return Err(Error::SerialTcpPort(digits_or_empty(tcp_port)));
    }
    let mut fields = text.split(':');
    let port = fields.next().unwrap_or("");
    if port.is_empty() {
        return Err(part_error("serial port", ""));
    }
    let mut next = || fields.next().filter(|field| !field.is_empty());
    let mut settings = SerialSettings {
        baud_rate: DEFAULT_SERIAL_BAUD_RATE,
        ..SerialSettings::default()
    };
    if let Some(field) = next() {
        settings.baud_rate = digits::<u32>(field)
            .filter(|rate| SERIAL_BAUD_RATES.contains(rate))
            .ok_or_else(|| setting_error("baud rate", field))?;
    }
    if let Some(field) = next() {
        let bits = digits::<u8>(field).ok_or_else(|| setting_error("data bits", field))?;
        char_size(bits)?;
        settings.data_bits = bits;
    }
    if let Some(field) = next() {
        settings.parity = match field {
            "N" | "n" => Parity::None,
            "O" | "o" => Parity::Odd,
            "E" | "e" => Parity::Even,
            _ => return Err(setting_error("parity", field)),
        };
    }
    if let Some(field) = next() {
        let bits = digits::<u8>(field).ok_or_else(|| setting_error("stop bits", field))?;
        stop_bits(bits)?;
        settings.stop_bits = bits;
    }
    if let Some(field) = next() {
        if field != FLOW_CONTROL_RTS {
            return Err(setting_error("flow control", field));
        }
        settings.flow_control = FlowControl::RtsCts;
    }
    if let Some(extra) = fields.find(|field| !field.is_empty()) {
        return Err(part_error("serial settings", extra));
    }
    Ok(StreamPath::Serial {
        port: port.to_owned(),
        settings,
    })
}

/// Parses the text of a file stream that has no scheme and no format, as C passes a
/// `-log` text to `stropen(STR_FILE)` (`src/streamsvr.c` lines 699-700):
/// `path[::T][::+start][::xspeed][::S=swap][::P={4|8}]`. A `#` and `file://` stay part
/// of the file name. The caller treats an empty `-log` text as no log.
///
/// # Errors
///
/// [`Error::InvalidPathPart`] for an empty path (also with options, known difference
/// KD-P10) and for a bad or unknown option (KD-P7).
///
/// # Example
///
/// ```
/// use rtklib2_stream::path::parse_file_path;
///
/// # fn main() -> Result<(), rtklib2_stream::Error> {
/// let file = parse_file_path("a#ubx.log::T")?;
/// assert_eq!(file.path, "a#ubx.log");
/// assert!(file.time_tag);
/// # Ok(())
/// # }
/// ```
pub fn parse_file_path(text: &str) -> Result<FilePath, Error> {
    parse_file(text)
}

/// Parses `path[::T][::+start][::xspeed][::S=swap][::P={4|8}]` (`src/stream.c` lines
/// 705-713). A later option of the same kind wins, as in C.
fn parse_file(text: &str) -> Result<FilePath, Error> {
    let (path, options) = match text.split_once("::") {
        Some((path, options)) => (path, Some(options)),
        None => (text, None),
    };
    if path.is_empty() {
        return Err(part_error("file path", ""));
    }
    let mut file = FilePath {
        path: path.to_owned(),
        time_tag: false,
        start: 0.0,
        speed: DEFAULT_FILE_SPEED,
        swap_hours: None,
        tag_position_bytes: DEFAULT_TAG_POSITION_BYTES,
    };
    for option in options.into_iter().flat_map(|options| options.split("::")) {
        if option == "T" {
            file.time_tag = true;
        } else if let Some(value) = option.strip_prefix('+') {
            file.start = file_number(option, value)?.max(0.0);
        } else if let Some(value) = option.strip_prefix('x') {
            file.speed = file_number(option, value)?;
        } else if let Some(value) = option.strip_prefix("S=") {
            let hours = file_number(option, value)?;
            file.swap_hours = (hours > 0.0).then_some(hours);
        } else if let Some(value) = option.strip_prefix("P=") {
            file.tag_position_bytes = match value {
                "4" => 4,
                "8" => 8,
                _ => return Err(part_error("file option", option)),
            };
        } else {
            return Err(part_error("file option", option));
        }
    }
    Ok(file)
}

/// The finite number of a file option.
fn file_number(option: &str, value: &str) -> Result<f64, Error> {
    value
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| part_error("file option", option))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values of this module come from the C lines that each test names
    // (printed at the reference commit `62d4677`). These values are worked out by hand
    // from the C source, not from C output; the tests do not count for the port map
    // column `check`.

    fn ok(text: &str, direction: Direction) -> (StreamPath, Option<StreamFormat>) {
        parse_stream(text, direction).unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    fn path(text: &str, direction: Direction) -> StreamPath {
        ok(text, direction).0
    }

    fn ntrip(
        user: &str,
        password: &str,
        host: &str,
        port: Option<u16>,
        mount: &str,
        extra: &str,
    ) -> NtripPath {
        NtripPath {
            user: user.to_owned(),
            password: password.to_owned(),
            host: host.to_owned(),
            port,
            port_text: port.map(|port| port.to_string()).unwrap_or_default(),
            mountpoint: mount.to_owned(),
            extra: extra.to_owned(),
        }
    }

    fn serial(
        port: &str,
        rate: u32,
        bits: u8,
        parity: Parity,
        stop: u8,
        flow: FlowControl,
    ) -> StreamPath {
        StreamPath::Serial {
            port: port.to_owned(),
            settings: SerialSettings {
                baud_rate: rate,
                data_bits: bits,
                parity,
                stop_bits: stop,
                flow_control: flow,
                ..SerialSettings::default()
            },
        }
    }

    fn file(path: &str) -> FilePath {
        FilePath {
            path: path.to_owned(),
            time_tag: false,
            start: 0.0,
            speed: 1.0,
            swap_hours: None,
            tag_position_bytes: 4,
        }
    }

    // `str2str.c` 155-170: each name gives its format; no `#` gives none.
    #[test]
    fn format_names() {
        let names = [
            ("rtcm2", StreamFormat::Rtcm2),
            ("rtcm3", StreamFormat::Rtcm3),
            ("nov", StreamFormat::Novatel),
            ("ubx", StreamFormat::Ubx),
            ("swift", StreamFormat::Swift),
            ("hemis", StreamFormat::Hemisphere),
            ("stq", StreamFormat::Skytraq),
            ("javad", StreamFormat::Javad),
            ("nvs", StreamFormat::Nvs),
            ("binex", StreamFormat::Binex),
            ("rt17", StreamFormat::Rt17),
            ("sbf", StreamFormat::Sbf),
            ("unicore", StreamFormat::Unicore),
        ];
        assert_eq!(names.len(), 13);
        for (name, format) in names {
            let (parsed, found) = ok(&format!("tcpcli://host:1#{name}"), Direction::Input);
            assert_eq!(found, Some(format), "{name}");
            assert_eq!(
                parsed,
                StreamPath::TcpClient {
                    host: "host".to_owned(),
                    port: 1
                }
            );
        }
        assert_eq!(ok("tcpcli://host:1", Direction::Input).1, None);
        // The last `#` starts the name (`strrchr`, line 154).
        let (parsed, found) = ok("a#b.ubx#ubx", Direction::Input);
        assert_eq!(parsed, StreamPath::File(file("a#b.ubx")));
        assert_eq!(found, Some(StreamFormat::Ubx));
        // `#cnav` is under RTK_DISABLED (line 158): unknown here.
        assert_eq!(
            parse_stream("x#cnav", Direction::Input)
                .unwrap_err()
                .to_string(),
            "unknown stream format: cnav"
        );
    }

    // `str2str.c` 62-64 and 186-190: empty text is standard input or output; no `://`
    // is a file.
    #[test]
    fn stdio_and_plain_file() {
        assert_eq!(ok("", Direction::Input), (StreamPath::Stdio, None));
        assert_eq!(ok("", Direction::Output), (StreamPath::Stdio, None));
        assert_eq!(
            ok("#rtcm3", Direction::Output),
            (StreamPath::Stdio, Some(StreamFormat::Rtcm3))
        );
        assert_eq!(
            path("log.ubx", Direction::Output),
            StreamPath::File(file("log.ubx"))
        );
        assert_eq!(
            path("file://dir/log.ubx", Direction::Input),
            StreamPath::File(file("dir/log.ubx"))
        );
    }

    // `stream.c` 705-713 (options), 696 and 698 (defaults).
    #[test]
    fn file_options() {
        let mut expected = file("a.ubx");
        expected.time_tag = true;
        expected.start = 12.5;
        expected.speed = 2.0;
        expected.swap_hours = Some(0.5);
        expected.tag_position_bytes = 8;
        assert_eq!(
            path("a.ubx::T::+12.5::x2::S=0.5::P=8", Direction::Input),
            StreamPath::File(expected.clone())
        );
        assert_eq!(
            path("file://a.ubx::P=8::S=0.5::x2::+12.5::T", Direction::Input),
            StreamPath::File(expected)
        );
        // Each option left out gives its default.
        let mut only_start = file("a.ubx");
        only_start.start = 3.0;
        assert_eq!(
            path("a.ubx::+3", Direction::Input),
            StreamPath::File(only_start)
        );
        let mut only_tag = file("a.ubx");
        only_tag.time_tag = true;
        assert_eq!(
            path("a.ubx::T", Direction::Input),
            StreamPath::File(only_tag)
        );
        let mut only_speed = file("a.ubx");
        only_speed.speed = 0.25;
        assert_eq!(
            path("a.ubx::x0.25", Direction::Input),
            StreamPath::File(only_speed)
        );
        let mut only_size = file("a.ubx");
        only_size.tag_position_bytes = 8;
        assert_eq!(
            path("a.ubx::P=8", Direction::Input),
            StreamPath::File(only_size)
        );
        // Lines 712-713: a start or swap that is not positive becomes 0.
        assert_eq!(
            path("a.ubx::+-5::S=-1", Direction::Input),
            StreamPath::File(file("a.ubx"))
        );
        assert_eq!(
            path("a.ubx::S=0", Direction::Input),
            StreamPath::File(file("a.ubx"))
        );
        // A Windows drive letter is no option.
        assert_eq!(
            path(r"C:\data\a.ubx::T", Direction::Input),
            StreamPath::File({
                let mut f = file(r"C:\data\a.ubx");
                f.time_tag = true;
                f
            })
        );
    }

    #[test]
    fn file_option_errors() {
        for text in [
            "a::Q",
            "a::+",
            "a::+x",
            "a::xfast",
            "a::S=",
            "a::P=5",
            "a::P=",
            "a::",
            "a::T::",
            "a::x1e999",
            "a::xnan",
            "::T",
            "file://::x2",
            "file://::T",
        ] {
            assert!(
                matches!(
                    parse_stream(text, Direction::Input),
                    Err(Error::InvalidPathPart { .. })
                ),
                "{text}"
            );
        }
    }

    // Help `str2str.c` 70 and defaults `stream.c` 349-350.
    #[test]
    fn serial_forms_and_defaults() {
        use FlowControl as F;
        use Parity as P;
        let table = [
            (
                "serial://ttyUSB0",
                serial("ttyUSB0", 115_200, 8, P::None, 1, F::None),
            ),
            (
                "serial://ttyUSB0:9600",
                serial("ttyUSB0", 9600, 8, P::None, 1, F::None),
            ),
            (
                "serial://ttyUSB0:921600:7",
                serial("ttyUSB0", 921_600, 7, P::None, 1, F::None),
            ),
            (
                "serial://COM3:300:5:O",
                serial("COM3", 300, 5, P::Odd, 1, F::None),
            ),
            (
                "serial://COM3:38400:6:e:2",
                serial("COM3", 38_400, 6, P::Even, 2, F::None),
            ),
            (
                "serial://ttyS1:230400:8:N:1:rts",
                serial("ttyS1", 230_400, 8, P::None, 1, F::RtsCts),
            ),
            // Parity is made upper case (line 403).
            (
                "serial://ttyS1:115200:8:n:2:rts",
                serial("ttyS1", 115_200, 8, P::None, 2, F::RtsCts),
            ),
            // An empty field takes its default (KD-P9).
            (
                "serial://ttyS1::7",
                serial("ttyS1", 115_200, 7, P::None, 1, F::None),
            ),
        ];
        for (text, expected) in table {
            assert_eq!(path(text, Direction::Input), expected, "{text}");
        }
        // The 13 values of `stream.c` lines 370-373, written out.
        for rate in [
            300, 600, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
        ] {
            let text = format!("serial://p:{rate}");
            assert!(matches!(
                path(&text, Direction::Output),
                StreamPath::Serial { settings, .. } if settings.baud_rate == rate
            ));
        }
        // Read timeout stays the default.
        match path("serial://p:9600", Direction::Input) {
            StreamPath::Serial { settings, .. } => {
                assert_eq!(
                    settings.read_timeout,
                    SerialSettings::default().read_timeout
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn serial_errors() {
        let setting =
            |text: &str, name: &str, value: &str| match parse_stream(text, Direction::Input) {
                Err(Error::InvalidSerialSetting {
                    setting,
                    value: found,
                }) => {
                    assert_eq!((setting, found.as_str()), (name, value), "{text}");
                }
                other => panic!("{text}: {other:?}"),
            };
        // Rates outside lines 370-373.
        setting("serial://p:115201", "baud rate", "115201");
        setting("serial://p:0", "baud rate", "0");
        setting("serial://p:fast", "baud rate", "fast");
        setting("serial://p:-9600", "baud rate", "-9600");
        setting("serial://p:1843200", "baud rate", "1843200");
        setting("serial://p:9600:4", "data bits", "4");
        setting("serial://p:9600:9", "data bits", "9");
        setting("serial://p:9600:x", "data bits", "x");
        setting("serial://p:9600:8:X", "parity", "X");
        setting("serial://p:9600:8:NO", "parity", "NO");
        setting("serial://p:9600:8:N:3", "stop bits", "3");
        setting("serial://p:9600:8:N:0", "stop bits", "0");
        setting("serial://p:9600:8:N:1:cts", "flow control", "cts");
        setting("serial://p:9600:8:N:1:RTS", "flow control", "RTS");
        for text in [
            "serial://",
            "serial://:9600",
            "serial://p:9600:8:N:1:rts:extra",
        ] {
            assert!(
                matches!(
                    parse_stream(text, Direction::Input),
                    Err(Error::InvalidPathPart { .. })
                ),
                "{text}"
            );
        }
        // Serial `#port` (lines 392-393 of stream.c; help lines 66 and 70 of str2str.c
        // allow `#tcp_port` before the format) is not supported, with or without a
        // format after it.
        for text in [
            "serial://p:9600#4000",
            "serial://p#4000",
            "serial://p#4000#ubx",
            "serial://p:115200#4000#ubx",
        ] {
            assert!(
                matches!(
                    parse_stream(text, Direction::Output),
                    Err(Error::SerialTcpPort(port)) if port == "4000"
                ),
                "{text}"
            );
        }
        // Any field after an empty one is checked.
        for text in [
            "serial://p:9600:8:N:1:rts::junk",
            "serial://p:9600:8:N:1::junk",
            "serial://p:9600:8:N:1:::x",
        ] {
            assert!(
                matches!(
                    parse_stream(text, Direction::Input),
                    Err(Error::InvalidPathPart { .. })
                ),
                "{text}"
            );
        }
        // Empty fields at the end are fine.
        assert!(parse_stream("serial://p:9600:8:N:1:rts:::", Direction::Input).is_ok());
        // A format name after it still works.
        assert_eq!(
            ok("serial://p:9600#ubx", Direction::Input).1,
            Some(StreamFormat::Ubx)
        );
    }

    // Help `str2str.c` 71-77 and `decodetcppath` lines 970-1006.
    #[test]
    fn tcp_and_udp_forms() {
        assert_eq!(
            path("tcpsvr://:5000", Direction::Output),
            StreamPath::TcpServer { port: 5000 }
        );
        assert_eq!(
            path("tcpcli://base.example:2101", Direction::Input),
            StreamPath::TcpClient {
                host: "base.example".to_owned(),
                port: 2101
            }
        );
        assert_eq!(
            path("udpsvr://:65535", Direction::Input),
            StreamPath::UdpServer {
                address: Ipv4Addr::UNSPECIFIED,
                port: 65535
            }
        );
        assert_eq!(
            path("udpcli://192.0.2.7:1", Direction::Output),
            StreamPath::UdpClient {
                host: "192.0.2.7".to_owned(),
                port: 1
            }
        );
        // Both directions are fine for tcpsvr and tcpcli.
        assert!(parse_stream("tcpsvr://:5000", Direction::Input).is_ok());
        assert!(parse_stream("tcpcli://h:5", Direction::Output).is_ok());
    }

    // Bind grammar and omitted-host default of KD-P8; no socket opened.
    #[test]
    fn udp_bind_host_forms() {
        for (text, address) in [
            ("udpsvr://:5000", Ipv4Addr::UNSPECIFIED),
            ("udpsvr://0.0.0.0:5000", Ipv4Addr::UNSPECIFIED),
            ("udpsvr://127.0.0.1:5000", Ipv4Addr::LOCALHOST),
            ("udpsvr://203.0.113.7:5000", Ipv4Addr::new(203, 0, 113, 7)),
        ] {
            assert_eq!(
                path(text, Direction::Input),
                StreamPath::UdpServer {
                    address,
                    port: 5000
                }
            );
        }
        assert_eq!(
            ok("udpsvr://127.0.0.1:5000#ubx", Direction::Input).1,
            Some(StreamFormat::Ubx)
        );
        // Empty parsed parts retain their existing meaning, including markers.
        for text in [
            "udpsvr://@:5",
            "udpsvr://@127.0.0.1:5/",
            "udpsvr://127.0.0.1:5/:",
        ] {
            assert!(parse_stream(text, Direction::Input).is_ok(), "{text}");
        }
    }

    #[test]
    fn udp_bind_host_errors() {
        for text in [
            "udpsvr://localhost:5",
            "udpsvr://127.0.0:5",
            "udpsvr://127.0.0.256:5",
            "udpsvr://127.00.0.1:5",
            "udpsvr:// 127.0.0.1:5",
            "udpsvr://[::1]:5",
            "udpsvr://2001:db8::1:5",
            "udpsvr://host:bad",
        ] {
            assert!(matches!(parse_stream(text, Direction::Input),
                Err(Error::InvalidPathPart { part: "host", text }) if text.is_empty()));
        }
        for (suffix, expected) in [
            ("", ""),
            (":", ""),
            (":0", "0"),
            (":65536", "65536"),
            (":bad", ""),
        ] {
            assert!(
                matches!(parse_stream(&format!("udpsvr://127.0.0.1{suffix}"), Direction::Input),
                Err(Error::InvalidPort(text)) if text == expected)
            );
        }
        for (text, expected_part, expected_text) in [
            ("udpsvr://user:pw@127.0.0.1:0", "user and password", ""),
            ("udpsvr://:pw@127.0.0.1:5", "user and password", ""),
            ("udpsvr://127.0.0.1:bad/m", "mountpoint", "m"),
            ("udpsvr://127.0.0.1:5/:text", "mountpoint", ""),
        ] {
            match parse_stream(text, Direction::Input) {
                Err(Error::InvalidPathPart { part, text }) => {
                    assert_eq!((part, text.as_str()), (expected_part, expected_text))
                }
                other => panic!("expected sanitized part error: {other:?}"),
            }
        }
        for text in ["udpsvr://:5", "udpsvr://127.0.0.1:5"] {
            assert!(matches!(
                parse_stream(text, Direction::Output),
                Err(Error::DirectionNotAllowed {
                    scheme: "udpsvr",
                    direction: Direction::Output
                })
            ));
        }
        assert!(parse_stream("udpcli://127.0.0.1:5", Direction::Output).is_ok());
        assert!(matches!(
            parse_stream("udpcli://127.0.0.1:5", Direction::Input),
            Err(Error::DirectionNotAllowed {
                scheme: "udpcli",
                direction: Direction::Input
            })
        ));
    }

    #[test]
    fn tcp_and_udp_errors() {
        for text in [
            "tcpsvr://",
            "tcpsvr://:",
            "tcpsvr://:0",
            "tcpsvr://:65536",
            "tcpsvr://:-1",
            "tcpsvr://:+80",
            "tcpsvr://:80x",
            "tcpcli://h",
            "tcpcli://h:",
            "udpsvr://:x",
            "udpcli://h:99999",
        ] {
            assert!(
                matches!(
                    parse_stream(text, Direction::Input),
                    Err(Error::InvalidPort(_))
                ) || matches!(
                    parse_stream(text, Direction::Output),
                    Err(Error::InvalidPort(_))
                ),
                "{text}"
            );
        }
        for text in [
            "tcpsvr://host:5000",
            "tcpsvr://127.0.0.1:5000",
            "tcpcli://:5000",
            "tcpcli://u:p@h:5",
            "tcpcli://h:5/m",
            "udpsvr://h:5",
            "udpcli://:5",
            "tcpsvr://:5/m:x",
        ] {
            let result = parse_stream(text, Direction::Input)
                .or_else(|_| parse_stream(text, Direction::Output));
            assert!(
                matches!(result, Err(Error::InvalidPathPart { .. })),
                "{text}: {result:?}"
            );
        }
    }

    #[test]
    fn ntrip_password_presence_and_public_values() {
        let cases = [
            ("host:2101/MNT:str", "", None, ""),
            ("user@host:2101/MNT:str", "user", None, ""),
            ("@host:2101/MNT:str", "", None, ""),
            ("user:@host:2101/MNT:str", "user", Some(""), ""),
            (":@host:2101/MNT:str", "", Some(""), ""),
            ("user:pw@host:2101/MNT:str", "user", Some("pw"), "pw"),
            (":pw@host:2101/MNT:str", "", Some("pw"), "pw"),
            ("user:p:q@host:2101/MNT:str", "user", Some("p:q"), "p:q"),
            (
                "user:p@ss:w@rd@host:2101/MNT:str",
                "user",
                Some("p@ss:w@rd"),
                "p@ss:w@rd",
            ),
            ("user:p/q@host:2101/MNT:str", "user", Some("p/q"), "p/q"),
        ];
        for (text, user, password, public_password) in cases {
            let parts = split_tcp_path(text);
            assert_eq!(parts.user, user);
            assert_eq!(parts.password, password);
            assert_eq!(
                (parts.host, parts.port, parts.mountpoint, parts.extra),
                ("host", "2101", "MNT", "str")
            );
            let public = ntrip_path(text, true, false).unwrap();
            assert_eq!(public.user, user);
            assert_eq!(public.password, public_password);
        }
    }

    #[test]
    fn tcp_and_proxy_empty_password_fields() {
        for text in ["host:2101", "@host:2101", ":@host:2101"] {
            assert_eq!(plain_tcp(text, true).unwrap(), ("host".to_owned(), 2101));
        }
        for text in [":2101", "@:2101", ":@:2101"] {
            assert_eq!(plain_tcp(text, false).unwrap(), (String::new(), 2101));
        }
        for text in [
            "user@host:2101",
            "user:@host:2101",
            "user:pw@host:2101",
            ":pw@host:2101",
        ] {
            assert!(matches!(plain_tcp(text, true),
                Err(Error::InvalidPathPart { part: "user and password", text })
                    if text.is_empty()));
        }
    }

    // Help `str2str.c` 73-75 and `decodetcppath` lines 985-1005.
    #[test]
    fn ntrip_forms() {
        let table = [
            (
                "ntrip://u:p@host:2101/MNT:str",
                Direction::Input,
                ntrip("u", "p", "host", Some(2101), "MNT", "str"),
            ),
            (
                "ntrip://u:p@host:2101/MNT",
                Direction::Input,
                ntrip("u", "p", "host", Some(2101), "MNT", ""),
            ),
            (
                "ntrip://u:p@host:2101",
                Direction::Input,
                ntrip("u", "p", "host", Some(2101), "", ""),
            ),
            (
                "ntrip://u:p@host/MNT",
                Direction::Input,
                ntrip("u", "p", "host", None, "MNT", ""),
            ),
            (
                "ntrip://u@host:80/MNT",
                Direction::Input,
                ntrip("u", "", "host", Some(80), "MNT", ""),
            ),
            (
                "ntrip://host:2101/MNT",
                Direction::Input,
                ntrip("", "", "host", Some(2101), "MNT", ""),
            ),
            (
                "ntrip://host",
                Direction::Input,
                ntrip("", "", "host", None, "", ""),
            ),
            // The user part is left out but its `@` stays.
            (
                "ntrip://:p@host/MNT",
                Direction::Input,
                ntrip("", "p", "host", None, "MNT", ""),
            ),
            // Password with `@` and `:` (last `@`, first `:`; lines 985, 993, 995).
            (
                "ntrip://u:p@ss:w@rd@host:2101/MNT",
                Direction::Input,
                ntrip("u", "p@ss:w@rd", "host", Some(2101), "MNT", ""),
            ),
            (
                "ntrip://u:p:q@host/MNT",
                Direction::Input,
                ntrip("u", "p:q", "host", None, "MNT", ""),
            ),
            // A `/` in the password stays before the last `@` (line 987).
            (
                "ntrip://u:p/q@host/MNT",
                Direction::Input,
                ntrip("u", "p/q", "host", None, "MNT", ""),
            ),
            // String with `:` (first `:` after the `/`, line 988).
            (
                "ntrip://host/MNT:a:b",
                Direction::Input,
                ntrip("", "", "host", None, "MNT", "a:b"),
            ),
            (
                "ntrips://:pw@host:80/MNT:str",
                Direction::Output,
                ntrip("", "pw", "host", Some(80), "MNT", "str"),
            ),
            (
                "ntrips://host:80/MNT:str",
                Direction::Output,
                ntrip("", "", "host", Some(80), "MNT", "str"),
            ),
            (
                "ntrips://:pw@host/MNT",
                Direction::Output,
                ntrip("", "pw", "host", None, "MNT", ""),
            ),
            (
                "ntripc://u:p@:2101/MNT:tbl",
                Direction::Output,
                ntrip("u", "p", "", Some(2101), "MNT", "tbl"),
            ),
            (
                "ntripc://:2101/MNT",
                Direction::Output,
                ntrip("", "", "", Some(2101), "MNT", ""),
            ),
            (
                "ntripc:///MNT",
                Direction::Output,
                ntrip("", "", "", None, "MNT", ""),
            ),
        ];
        for (text, direction, expected) in table {
            let kind = match path(text, direction) {
                StreamPath::NtripClient(parts)
                | StreamPath::NtripServer(parts)
                | StreamPath::NtripCaster(parts) => parts,
                other => panic!("{text}: {other:?}"),
            };
            assert_eq!(kind, expected, "{text}");
        }
        assert!(matches!(
            path("ntrip://h", Direction::Input),
            StreamPath::NtripClient(_)
        ));
        assert!(matches!(
            path("ntrips://h/m", Direction::Output),
            StreamPath::NtripServer(_)
        ));
        assert!(matches!(
            path("ntripc://:1/m", Direction::Output),
            StreamPath::NtripCaster(_)
        ));
        // Long parts are kept whole (KD-P6).
        let long = "m".repeat(300);
        match path(&format!("ntrip://h/{long}"), Direction::Input) {
            StreamPath::NtripClient(parts) => assert_eq!(parts.mountpoint, long),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn ntrip_port_text_is_kept_as_typed() {
        // C keeps the port text (`decodetcppath`, line 1003) and an empty one gives the
        // default port (lines 1789-1791).
        let cases = [
            ("ntrip://host:02101/MNT", Some(2101), "02101"),
            ("ntrip://host:2101/MNT", Some(2101), "2101"),
            ("ntrip://host/MNT", None, ""),
            ("ntrip://host:/MNT", None, ""),
        ];
        for (text, port, port_text) in cases {
            match parse_stream(text, Direction::Input).unwrap().0 {
                StreamPath::NtripClient(path) => {
                    assert_eq!(path.port, port, "{text}");
                    assert_eq!(path.port_text, port_text, "{text}");
                }
                other => panic!("{text}: {other:?}"),
            }
        }
    }

    #[test]
    fn ntrip_errors() {
        for text in [
            "ntrip://h:0",
            "ntrip://h:70000",
            "ntrip://h:x/m",
            "ntrips://h:-5/m",
            "ntripc://:x/m",
        ] {
            let result = parse_stream(text, Direction::Output)
                .or_else(|_| parse_stream(text, Direction::Input));
            assert!(
                matches!(result, Err(Error::InvalidPort(_))),
                "{text}: {result:?}"
            );
        }
        // A client and a server need a host; a caster needs a mountpoint and has no host.
        for text in [
            "ntrip://",
            "ntrip://:2101/m",
            "ntrips:///m",
            "ntripc://:2101",
            "ntripc://host:2101/m",
        ] {
            let result = parse_stream(text, Direction::Output)
                .or_else(|_| parse_stream(text, Direction::Input));
            assert!(
                matches!(result, Err(Error::InvalidPathPart { .. })),
                "{text}: {result:?}"
            );
        }
    }

    // Lines 191-199 compare 4 to 6 characters; this parser compares the whole scheme
    // (KD-P3).
    #[test]
    fn unknown_schemes() {
        for scheme in [
            "ftp", "http", "serialx", "ntripq", "NTRIP", "tcp", "udp", "fil", "",
        ] {
            let text = format!("{scheme}://x:1");
            match parse_stream(&text, Direction::Input) {
                Err(Error::UnknownScheme(found)) => assert_eq!(found, scheme),
                other => panic!("{text}: {other:?}"),
            }
        }
    }

    #[test]
    fn unknown_formats() {
        for text in [
            "tcpcli://h:1#RTCM3",
            "tcpcli://h:1#rtcm",
            "a.ubx#xyz",
            "tcpcli://h:1#4000",
            "#cnav",
        ] {
            assert!(
                matches!(
                    parse_stream(text, Direction::Input),
                    Err(Error::UnknownFormat(_))
                ),
                "{text}"
            );
        }
    }

    // A name that is empty or has a byte that is not a letter or digit stays in the
    // path, as C keeps an unknown name (`str2str.c` line 171; KD-P2).
    #[test]
    fn unknown_name_with_other_bytes_stays_in_the_path() {
        let (parsed, format) = ok("ntrip://user:pw#1@host:2101/M", Direction::Input);
        assert_eq!(format, None);
        assert!(matches!(
            parsed,
            StreamPath::NtripClient(parts)
                if parts == ntrip("user", "pw#1", "host", Some(2101), "M", "")
        ));
        for (text, name) in [("rec#raw.ubx", "rec#raw.ubx"), ("rec#", "rec#")] {
            assert_eq!(
                ok(text, Direction::Output),
                (StreamPath::File(file(name)), None),
                "{text}"
            );
        }
        assert!(matches!(
            parse_stream("rec#xyz", Direction::Output),
            Err(Error::UnknownFormat(name)) if name == "xyz"
        ));
    }

    // `str2str.c` lines 197 and 204 and `src/stream.c` lines 607-611: `file://` with
    // nothing behind it is standard input or output, as the empty text.
    #[test]
    fn file_scheme_with_empty_path_is_stdio() {
        assert_eq!(ok("file://", Direction::Input), (StreamPath::Stdio, None));
        assert_eq!(
            ok("file://#ubx", Direction::Output),
            (StreamPath::Stdio, Some(StreamFormat::Ubx))
        );
    }

    // `-log` text, `src/streamsvr.c` lines 699-700, and `src/stream.c` lines 705-711.
    #[test]
    fn log_text_is_a_file_path() {
        let mut tagged = file("a.log");
        tagged.time_tag = true;
        assert_eq!(parse_file_path("a.log::T").unwrap(), tagged);
        assert_eq!(parse_file_path("a#ubx.log").unwrap(), file("a#ubx.log"));
        assert_eq!(
            parse_file_path("file://a.log").unwrap(),
            file("file://a.log")
        );
        assert_eq!(parse_file_path("a#rtcm3").unwrap(), file("a#rtcm3"));
        for text in ["", "::T", "a.log::Q"] {
            assert!(
                matches!(parse_file_path(text), Err(Error::InvalidPathPart { .. })),
                "{text}"
            );
        }
    }

    // Help `str2str.c` 74-77: ntrips, ntripc and udpcli only out; udpsvr only in.
    #[test]
    fn directions() {
        let output_only = [
            ("ntrips://h/m", "ntrips"),
            ("ntripc://:1/m", "ntripc"),
            ("udpcli://h:1", "udpcli"),
        ];
        for (text, scheme) in output_only {
            assert!(parse_stream(text, Direction::Output).is_ok(), "{text}");
            match parse_stream(text, Direction::Input) {
                Err(Error::DirectionNotAllowed {
                    scheme: found,
                    direction,
                }) => {
                    assert_eq!((found, direction), (scheme, Direction::Input));
                }
                other => panic!("{text}: {other:?}"),
            }
        }
        assert!(parse_stream("udpsvr://:1", Direction::Input).is_ok());
        match parse_stream("udpsvr://:1", Direction::Output) {
            Err(Error::DirectionNotAllowed { scheme, direction }) => {
                assert_eq!((scheme, direction), ("udpsvr", Direction::Output));
            }
            other => panic!("{other:?}"),
        }
        // The other kinds take both directions.
        for text in [
            "",
            "a.ubx",
            "serial://p",
            "tcpsvr://:1",
            "tcpcli://h:1",
            "ntrip://h/m",
            "file://a",
        ] {
            assert!(parse_stream(text, Direction::Input).is_ok(), "{text}");
            assert!(parse_stream(text, Direction::Output).is_ok(), "{text}");
        }
    }

    // No password in a `Debug` text of a path or of an error.
    #[test]
    fn debug_has_no_password() {
        // Made-up word. A `#` cuts it in two pieces; no error may hold either piece.
        const PASSWORD: &str = "s3cr3tPW";
        const PIECES: [&str; 2] = ["s3cr", "3tPW"];
        for (text, direction) in [
            (
                format!("ntrip://user:{PASSWORD}@host:2101/MNT"),
                Direction::Input,
            ),
            (format!("ntrips://:{PASSWORD}@host/MNT"), Direction::Output),
            (
                format!("ntripc://user:{PASSWORD}@:2101/MNT"),
                Direction::Output,
            ),
        ] {
            let (parsed, _) = ok(&text, direction);
            let shown = format!("{parsed:?} {parsed:#?}");
            assert!(!shown.contains(PASSWORD), "{shown}");
            assert!(shown.contains("NtripPath"), "{shown}");
        }
        // The user stays in the text.
        let (parsed, _) = ok("ntrip://alice:pw@host/m", Direction::Input);
        assert!(format!("{parsed:?}").contains("alice"));
        // An error text has no password either, also with a bad port.
        for text in [
            format!("ntrip://user:{PASSWORD}@host:99999/MNT"),
            format!("ntripc://user:{PASSWORD}@host:1/MNT"),
            format!("tcpcli://user:{PASSWORD}@host:1"),
            format!("ntrips://user:{PASSWORD}@host:1/MNT#bad"),
        ] {
            let error = parse_stream(&text, Direction::Output).unwrap_err();
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains(PASSWORD), "{shown}");
        }
        // Best effort, no promise (module doc, Passwords): a secret typed where C reads
        // no password. A port that is not digits, a scheme that is no name and a format
        // text that is not letters and digits are not shown.
        for text in [
            // No `@`: C reads the secret as the port; it is not digits, so the error
            // hides it.
            format!("ntrip://user:{PASSWORD}/MNT"),
            format!("ntrips://user:{PASSWORD}/MNT"),
            format!("ntripc://user:{PASSWORD}/MNT"),
            // The password stands in the scheme part.
            format!("user:{PASSWORD}@host://MNT"),
            "user:s3cr#3tPW@host://MNT".to_owned(),
            // Bad format name behind a path with a `#` in the password.
            "ntripc://user:s3cr#3tPW@host:1/MNT#nofmt".to_owned(),
            "ntrip://user:s3cr#3tPW@host:1/MNT#nofmt".to_owned(),
        ] {
            for direction in [Direction::Input, Direction::Output] {
                let Err(error) = parse_stream(&text, direction) else {
                    continue;
                };
                let shown = format!("{error} {error:?} {error:#?}");
                for piece in PIECES {
                    assert!(!shown.contains(piece), "{text}: {shown}");
                }
            }
        }
        // A `#` inside the password: C keeps the text (`str2str.c` line 171), so the
        // password reaches the parts whole and `Debug` still hides it.
        for (text, direction) in [
            ("ntrip://user:s3cr#3tPW@host:2101/MNT", Direction::Input),
            ("ntrips://user:s3cr#3tPW@host:2101/MNT", Direction::Output),
            ("ntripc://user:s3cr#3tPW@:2101/MNT", Direction::Output),
        ] {
            let (parsed, format) = ok(text, direction);
            assert_eq!(format, None, "{text}");
            let host = if text.starts_with("ntripc") {
                ""
            } else {
                "host"
            };
            let parts = match &parsed {
                StreamPath::NtripClient(parts)
                | StreamPath::NtripServer(parts)
                | StreamPath::NtripCaster(parts) => parts,
                other => panic!("{text}: {other:?}"),
            };
            assert_eq!(
                *parts,
                ntrip("user", "s3cr#3tPW", host, Some(2101), "MNT", ""),
                "{text}"
            );
            let shown = format!("{parsed:?} {parsed:#?}");
            for piece in PIECES {
                assert!(!shown.contains(piece), "{shown}");
            }
        }
        // A `#` in the password and a format name after it.
        let (parsed, format) = ok("ntrip://user:pw#1@host/M#rtcm3", Direction::Input);
        assert_eq!(format, Some(StreamFormat::Rtcm3));
        assert!(matches!(
            parsed,
            StreamPath::NtripClient(parts) if parts == ntrip("user", "pw#1", "host", None, "M", "")
        ));
        // A `#` in the password and a bad format name: the name has only letters and
        // digits, so it is no part of the password; it is an error with that name.
        assert!(matches!(
            parse_stream("ntrip://user:pw#1@host/M#xyz", Direction::Input),
            Err(Error::UnknownFormat(name)) if name == "xyz"
        ));
    }
}
