use std::fmt;

use crate::path::Direction;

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
    /// A file, a serial device or a TCP server address cannot be opened. Holds its
    /// path and the error of the operating system (C `file open error: <path>`,
    /// `src/stream.c` line 622; `<device> open error (<errno>)`, line 467;
    /// `bind error (<errno>) : <port>`, line 1192).
    Open {
        /// The path of the file, the device name of the serial port, or the address
        /// text of the TCP server.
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
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => write!(f, "input or output error: {error}"),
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
            Error::SourceTable(error) | Error::NtripRequest(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}
