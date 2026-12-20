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
mod tests;
