//! Time system words of precise orbit and clock files, and the move to GPS time.

use rtklib2_core::time::Time;

/// TAI minus GPS time (s).
const TAI_MINUS_GPST: f64 = 19.0;

/// The time system of the times of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimeSystem {
    /// GPS time, and every system that the readers count as GPS time.
    Gps,
    Tai,
    BeiDou,
    Utc,
}

impl TimeSystem {
    /// The system of a word of a header. `GAL`, `QZS`, `IRN`, `GLO`, a blank word and an
    /// unknown one count as GPS time.
    pub(crate) fn from_word(word: &[u8]) -> Self {
        match word {
            b"TAI" => Self::Tai,
            b"BDT" => Self::BeiDou,
            b"UTC" => Self::Utc,
            _ => Self::Gps,
        }
    }

    /// The GPS time of a time of the system.
    pub(crate) fn to_gps(self, time: Time) -> Time {
        match self {
            Self::Gps => time,
            Self::Tai => time - TAI_MINUS_GPST,
            Self::BeiDou => time.bdt_to_gps(),
            Self::Utc => time.utc_to_gps(),
        }
    }
}
