use std::fmt;

use crate::path::Direction;
use crate::server::FileRole;

/// Error of the crate `rtklib2-stream`.
#[non_exhaustive]
#[derive(Debug)]
pub enum Error {
    /// An operation of the operating system failed.
    Io(std::io::Error),
    /// The scheme before `://` of a stream text is not known. Holds the scheme when
    /// it is ASCII letters and digits only, else empty text (the text before `://`
    /// may hold a user and a password).
    UnknownScheme(String),
    /// A port is not a number from 1 to 65535. Holds the text of the port when it
    /// is ASCII digits only, else empty text.
    InvalidPort(String),
    /// A serial setting has a value outside the C values.
    InvalidSerialSetting {
        /// Name of the setting: `baud rate`, `data bits`, `parity`, `stop bits` or
        /// `flow control`.
        setting: &'static str,
        /// The text of the value.
        value: String,
    },
    /// The text after the last `#` of a stream text is ASCII letters and digits
    /// only (as all C names, `str2str.c` lines 155-170) and is not a format name.
    /// Holds it. Another text after a `#` stays in the path (it may be part of a
    /// password).
    UnknownFormat(String),
    /// A serial stream text has `#port` (a TCP port that repeats the stream). Holds
    /// the port text when it is ASCII digits only, else empty text.
    SerialTcpPort(String),
    /// The kind of stream cannot have this direction.
    DirectionNotAllowed {
        /// The scheme of the stream text.
        scheme: &'static str,
        /// The direction that was asked.
        direction: Direction,
    },
    /// A part of a stream text is missing, empty or not valid.
    InvalidPathPart {
        /// Name of the part.
        part: &'static str,
        /// The text of the part. It holds no password (module doc of
        /// [`crate::path`], section Passwords); for a text with no `@` it may hold
        /// any part.
        text: String,
    },
    /// The stream kind or a stream option is not supported yet. Holds its name.
    Unsupported(&'static str),
    /// A file, serial device or TCP/UDP socket cannot be opened. Holds its
    /// path and the error of the operating system (C `file open error: <path>`,
    /// `src/stream.c` line 622; `<device> open error (<errno>)`, line 467;
    /// `bind error (<errno>) : <port>`, line 1192). UDP also uses this for name
    /// lookup and required socket-option failures.
    Open {
        /// The path of the file, the device name of the serial port, or the address
        /// text of the TCP server or UDP input/output.
        path: String,
        /// The error of the operating system.
        error: std::io::Error,
    },
    /// The NTRIP caster refused the request. The text of the refusal has no
    /// password.
    NtripRefused(rtklib2_formats::ntrip::Refusal),
    /// An NTRIP source table is not valid, or ends before `ENDSOURCETABLE`.
    SourceTable(rtklib2_formats::Error),
    /// A text for an NTRIP request holds a CR, an LF or a 0 byte (KD-N5 of
    /// `rtklib2_formats::ntrip`). The error names the field, never its text.
    NtripRequest(rtklib2_formats::Error),
    /// The number of outputs is not 1 to 4 (C: one input and at most four outputs,
    /// `MAXSTR`, `app/consapp/str2str/str2str.c` lines 39 and 319). Holds the
    /// number.
    OutputCount(usize),
    /// The relay back names no output. Holds the number (outputs count from 1).
    RelayBack(usize),
    /// An output path is the input path, or names the input file (C `output path
    /// error`, `src/streamsvr.c` line 679; KD-SV1 of [`crate::server`]). Holds the
    /// number of the output, from 1.
    OutputPath(usize),
    /// Two streams or logs of the server, or their time tag files, name one file
    /// (KD-SV1 of [`crate::server`]); an output that names the input file is
    /// [`Error::OutputPath`]. Holds both, the first in the order input, outputs,
    /// input log, output logs, and the name of the file of the second (time
    /// keywords replaced; `<name>.tag` for a time tag file).
    SameFile {
        /// The first of the two.
        first: FileRole,
        /// The second of the two.
        second: FileRole,
        /// The name of the file of the second.
        path: String,
    },
    /// A log is given for a file stream or for standard input or output (KD-SV2 of
    /// [`crate::server`]). Holds the number of the stream: 0 is the input, 1 to 4
    /// the outputs.
    LogNotAllowed(usize),
    /// A log path is not a file (KD-SV2 of [`crate::server`]). Holds the number of
    /// the stream: 0 is the input, 1 to 4 the outputs.
    LogPath(usize),
    /// The number of streams or logs given to `start_streams` is not the number of
    /// the configuration.
    StreamCount {
        /// The number that the configuration needs.
        expected: usize,
        /// The number that was given.
        given: usize,
    },
    /// Invalid command; physical source line and fixed reason, never payload.
    CommandSyntax {
        /// Physical line, counted from 1.
        line: usize,
        /// Fixed diagnostic text.
        reason: &'static str,
    },
    /// Number of command plans differs from the stream count.
    CommandCount {
        /// Needed count, input first.
        expected: usize,
        /// Supplied count.
        given: usize,
    },
    /// Invalid cycle or overflowing command deadline. Holds fixed reason only.
    CommandConfig(&'static str),
    /// Cancelled, expired, failed or short command batch. Holds fixed reason only.
    CommandExecution(&'static str),
    /// Invalid active GGA request. Holds fixed field and reason, never values.
    InvalidNmeaRequest {
        /// Invalid field: `cycle` or `position`.
        field: &'static str,
        /// Fixed diagnostic text.
        reason: &'static str,
    },
    /// Per-output conversion count differs from configured output count.
    ConversionCount {
        /// Required count.
        expected: usize,
        /// Supplied count.
        given: usize,
    },
    /// Failed forward encoding; output counted from 1. Converter supplies only
    /// fixed reasons and message numbers, never input or configuration payload.
    Conversion {
        /// Output number, from 1.
        output: usize,
        /// Safe converter encoding error.
        error: rtklib2_formats::Error,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::ConversionCount { expected, given } => {
                write!(f, "conversion count {given}, expected {expected}")
            }
            Error::Conversion { output, error } => {
                write!(f, "output {output} conversion failed: {error}")
            }
            Error::Io(error) => write!(f, "input or output error: {error}"),
            Error::CommandSyntax { line, reason } => write!(f, "command line {line}: {reason}"),
            Error::CommandCount { expected, given } => {
                write!(f, "command count {given}, expected {expected}")
            }
            Error::CommandConfig(reason) => write!(f, "command configuration: {reason}"),
            Error::CommandExecution(reason) => write!(f, "command failed: {reason}"),
            Error::InvalidNmeaRequest { field, reason } => {
                write!(f, "NMEA request {field}: {reason}")
            }
            Error::UnknownScheme(scheme) => write_with(f, "unknown stream scheme", scheme),
            Error::InvalidPort(text) => write_with(f, "port is not a number from 1 to 65535", text),
            Error::InvalidSerialSetting { setting, value } => {
                write!(f, "serial {setting} is not allowed: {value}")
            }
            Error::UnknownFormat(name) => write_with(f, "unknown stream format", name),
            Error::SerialTcpPort(port) => write_with(f, "serial #port is not supported", port),
            Error::DirectionNotAllowed { scheme, direction } => {
                write!(f, "stream {scheme} cannot be used as {direction}")
            }
            Error::InvalidPathPart { part, text } => {
                write!(f, "bad stream path part {part}: {text}")
            }
            Error::Unsupported(what) => write!(f, "stream not supported yet: {what}"),
            Error::Open { path, error } => write!(f, "open error: {path}: {error}"),
            Error::NtripRefused(refusal) => write!(f, "NTRIP caster refused: {refusal}"),
            Error::SourceTable(error) => write!(f, "NTRIP source table: {error}"),
            Error::NtripRequest(error) => write!(f, "{error}"),
            Error::OutputCount(count) => write!(f, "number of outputs is not 1 to 4: {count}"),
            Error::RelayBack(number) => write!(f, "relay back names no output: {number}"),
            Error::OutputPath(number) => {
                write!(f, "output path error: output {number} is the input path")
            }
            Error::SameFile {
                first,
                second,
                path,
            } => write!(f, "same file for {first} and {second}: {path}"),
            Error::LogNotAllowed(stream) => {
                write!(f, "no log for a file or standard stream: stream {stream}")
            }
            Error::LogPath(stream) => write!(f, "log path is not a file: stream {stream}"),
            Error::StreamCount { expected, given } => write!(
                f,
                "number of streams is not the one of the configuration: {given}, not {expected}"
            ),
        }
    }
}

/// Writes `label`, and `: text` when `text` is not empty.
fn write_with(f: &mut fmt::Formatter<'_>, label: &str, text: &str) -> fmt::Result {
    if text.is_empty() {
        f.write_str(label)
    } else {
        write!(f, "{label}: {text}")
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) | Error::Open { error, .. } => Some(error),
            Error::SourceTable(error)
            | Error::NtripRequest(error)
            | Error::Conversion { error, .. } => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}
