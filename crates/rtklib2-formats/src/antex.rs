//! Readers of antenna calibration files: ANTEX (`.atx`) and NGS antenna files.
//!
//! The readers give the calibrated receiver antennas of a file, with the offset and the
//! variation of each frequency slot as [`PhaseCenter`] values of
//! [`rtklib2_core::antenna`]. A file holds them in millimetres in north, east and up
//! order; the values here are in metres in east, north and up order. Satellite
//! antennas are not read.
//!
//! The ANTEX reader follows the format description ANTEX 1.4. It reads the sections
//! `G01`, `G02` and `G05` of a receiver antenna into the slots 0, 1 and 2, and only the
//! values that do not depend on the azimuth (`NOAZI`). Other systems and frequencies,
//! rms values and validity dates are not read.

use std::fmt;

use rtklib2_core::antenna::PhaseCenter;

/// One calibrated receiver antenna of a file.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct CalibratedAntenna {
    /// Text of the file, trailing blanks cut: in ANTEX the antenna type and the radome
    /// (20 columns), in an NGS file the type, the radome and the description (61
    /// columns).
    pub name: String,
    /// Serial number of an individual calibration. Empty: a calibration of the type.
    pub serial: String,
    /// Phase center of each frequency slot that the file gives.
    pub phase_centers: Vec<PhaseCenter>,
}

/// The content of an antenna file.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AntennaFile {
    /// The receiver antennas, in the order of the file.
    pub antennas: Vec<CalibratedAntenna>,
    /// The entries that were left out.
    pub notes: Vec<AntennaNote>,
}

/// An entry that a reader left out, with the line where it was seen.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct AntennaNote {
    /// Line number in the file, from 1.
    pub line: usize,
    /// Why the entry was left out.
    pub kind: AntennaNoteKind,
}

/// Why an entry was left out.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AntennaNoteKind {
    /// A value is not a finite number, or a row has too few numbers.
    NotANumber,
    /// The entry has no end.
    Unfinished,
}

impl fmt::Display for AntennaNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self.kind {
            AntennaNoteKind::NotANumber => "a value is missing or not a number",
            AntennaNoteKind::Unfinished => "the entry has no end",
        };
        write!(f, "antenna entry left out at line {}: {reason}", self.line)
    }
}
