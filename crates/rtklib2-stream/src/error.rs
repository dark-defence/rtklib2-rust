use std::fmt;

use crate::path::Direction;

/// Error of the crate `rtklib2-stream`.
#[non_exhaustive]
#[derive(Debug)]
pub enum Error {
    /// An operation of the operating system failed.
    Io(std::io::Error),
    /// The scheme before `://` of a stream text is not known. Holds the scheme.
    UnknownScheme(String),
    /// A port is not a number from 1 to 65535. Holds the text of the port.
    InvalidPort(String),
    /// A serial setting has a value outside the C values.
    InvalidSerialSetting {
        /// Name of the setting: `baud rate`, `data bits`, `parity`, `stop bits` or
        /// `flow control`.
        setting: &'static str,
        /// The text of the value.
        value: String,
    },
    /// The text after the last `#` of a stream text is not a format name. Holds it.
    UnknownFormat(String),
    /// A serial stream text has `#port` (a TCP port that repeats the stream). Holds
    /// the port text.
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
        /// The text of the part. It never holds a password.
        text: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => write!(f, "input or output error: {error}"),
            Error::UnknownScheme(scheme) => write!(f, "unknown stream scheme: {scheme}"),
            Error::InvalidPort(text) => write!(f, "port is not a number from 1 to 65535: {text}"),
            Error::InvalidSerialSetting { setting, value } => {
                write!(f, "serial {setting} is not allowed: {value}")
            }
            Error::UnknownFormat(name) => write!(f, "unknown stream format: #{name}"),
            Error::SerialTcpPort(port) => {
                write!(f, "serial #port is not supported: #{port}")
            }
            Error::DirectionNotAllowed { scheme, direction } => {
                write!(f, "stream {scheme} cannot be used as {direction}")
            }
            Error::InvalidPathPart { part, text } => {
                write!(f, "bad stream path part {part}: {text}")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        Error::Io(error)
    }
}
