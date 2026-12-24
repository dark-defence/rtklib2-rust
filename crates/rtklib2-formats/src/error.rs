use std::fmt;

/// Reason of [`Error::ReceiverOption`] for a word the decoder does not know.
pub(crate) const REASON_UNKNOWN_OPTION: &str = "unknown option";

/// Reason of [`Error::ReceiverOption`] for an option the decoder lacks.
pub(crate) const REASON_NOT_SUPPORTED: &str = "not supported";

/// Error of the crate `rtklib2-formats`.
///
/// Line numbers start at 1.
#[non_exhaustive]
#[derive(Debug)]
pub enum Error {
    /// A file or a stream could not be read or written.
    Io(std::io::Error),
    /// A header line is not valid, or the header is not complete.
    Header {
        /// Line number in the file.
        line: usize,
        /// What is wrong.
        reason: &'static str,
    },
    /// A data line is not valid.
    Record {
        /// Line number in the file.
        line: usize,
        /// What is wrong.
        reason: &'static str,
    },
    /// The RINEX version is not supported by the reader, a writer or the type
    /// selection of the converter.
    UnsupportedVersion {
        /// The version of the file or of the header.
        version: f64,
    },
    /// The RINEX file type is not the type that the reader reads.
    WrongFileType {
        /// The file type letter of the file (a blank when the line has none).
        found: char,
    },
    /// A UBX message cannot be read or built.
    Ubx {
        /// Class of the message.
        class: u8,
        /// Id of the message.
        id: u8,
        /// What is wrong.
        reason: &'static str,
    },
    /// A time-tag file header or record cannot be read or built.
    TimeTag {
        /// What is wrong.
        reason: &'static str,
    },
    /// A file path keyword cannot be replaced.
    PathKeyword {
        /// What is wrong.
        reason: &'static str,
    },
    /// An NTRIP source table is not valid.
    Ntrip {
        /// Line number in the table text.
        line: usize,
        /// What is wrong.
        reason: &'static str,
    },
    /// Observation types of a RINEX observation header do not fit its
    /// version, or the value of `-f` for the type selection is outside 1 to 7.
    ObsTypes {
        /// What is wrong.
        reason: &'static str,
    },
    /// A key or a value that [`crate::options::OptionSet::set`] does not take.
    OptionFile {
        /// The key as given.
        key: String,
        /// What is wrong. It never holds the value.
        reason: &'static str,
    },
    /// The text sink of a writer returned an error.
    TextWrite,
    /// A text for an NTRIP request holds a CR, an LF or a 0 byte (KD-N5 of
    /// [`crate::ntrip`]). Holds the name of the field, never its text.
    NtripRequest {
        /// Name of the field: `mountpoint`, `agent`, `proxy URL`, `password` or
        /// `STR text`.
        field: &'static str,
    },
    /// A token of a signal mask is not valid (`-mask`, `-nomask`).
    SignalMask {
        /// The token as given.
        token: String,
    },
    /// An RTCM 3 frame or message cannot be built or read.
    Rtcm3 {
        /// Message number, or 0 when the frame has none.
        number: u16,
        /// What is wrong.
        reason: &'static str,
    },
    /// Navigation record whose system does not fit the file kind (KD-NW2 of
    /// `rtklib2_formats::rinex::write_nav`).
    NavFileKind {
        /// What is wrong.
        reason: &'static str,
    },
    /// The options of the writer of solution files do not fit together.
    PosOptions {
        /// What is wrong.
        reason: &'static str,
    },
    /// A text is not an observation type that the RINEX observation writer can
    /// write: RINEX 3 needs `C`, `L`, `D` or `S` and a RINEX 3.04 code (`C1C`);
    /// RINEX 2 needs `C`, `P`, `L`, `D` or `S` and a band digit `1` to `9` or a
    /// letter `A` to `D` (`C1`, `LA`).
    ObservationType {
        /// The text as given.
        text: String,
    },
    /// A word of the receiver option text of a decoder is not valid.
    ReceiverOption {
        /// The word as given.
        word: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// A requested RTCM conversion message entry is not valid.
    ConversionMessage {
        /// One-based comma-list position, including empty entries.
        entry: usize,
        /// Fixed error class; never includes caller text.
        reason: &'static str,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(error) => write!(f, "read error: {error}"),
            Error::Header { line, reason } => write!(f, "header line {line}: {reason}"),
            Error::Record { line, reason } => write!(f, "record line {line}: {reason}"),
            Error::UnsupportedVersion { version } => {
                write!(f, "unsupported RINEX version {version}")
            }
            Error::WrongFileType { found } => write!(f, "wrong RINEX file type '{found}'"),
            Error::Ubx { class, id, reason } => {
                write!(f, "UBX message {class:#04x} {id:#04x}: {reason}")
            }
            Error::TimeTag { reason } => write!(f, "time-tag file: {reason}"),
            Error::PathKeyword { reason } => write!(f, "path keyword: {reason}"),
            Error::Ntrip { line, reason } => write!(f, "NTRIP source table line {line}: {reason}"),
            Error::ObsTypes { reason } => write!(f, "observation types: {reason}"),
            Error::OptionFile { key, reason } => write!(f, "option {key}: {reason}"),
            Error::TextWrite => write!(f, "the text sink of a writer failed"),
            Error::NtripRequest { field } => {
                write!(
                    f,
                    "NTRIP request field {field} holds a CR, an LF or a 0 byte"
                )
            }
            Error::SignalMask { token } => write!(f, "signal mask token '{token}' is not valid"),
            Error::Rtcm3 { number, reason } => write!(f, "RTCM 3 message {number}: {reason}"),
            Error::PosOptions { reason } => write!(f, "solution file options: {reason}"),
            Error::NavFileKind { reason } => write!(f, "navigation file kind: {reason}"),
            Error::ObservationType { text } => {
                write!(f, "observation type '{text}' is not valid")
            }
            Error::ReceiverOption { word, reason } => {
                write!(f, "receiver option '{word}': {reason}")
            }
            Error::ConversionMessage { entry, reason } => {
                write!(f, "RTCM conversion message entry {entry}: {reason}")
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
    fn from(error: std::io::Error) -> Error {
        Error::Io(error)
    }
}

impl From<fmt::Error> for Error {
    fn from(_: fmt::Error) -> Error {
        Error::TextWrite
    }
}
