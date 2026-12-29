// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Readers of antenna calibration files: ANTEX (`.atx`) and NGS antenna files.
//!
//! The readers give the calibrated receiver antennas of a file, with the offset and the
//! variation of each frequency slot as [`PhaseCenter`] values of
//! [`rtklib2_core::antenna`]. A file holds them in millimetres in north, east and up
//! order; the values here are in metres in east, north and up order.
//!
//! [`read_antex`] and [`read_ngs`] read from any buffered reader,
//! [`read_antenna_file`] reads a file and chooses the reader by the file name.
//!
//! The ANTEX reader follows the format description ANTEX 1.4. It reads the sections
//! `G01`, `G02` and `G05` of a receiver antenna into the slots 0, 1 and 2, and only the
//! values that do not depend on the azimuth (`NOAZI`). Other systems and frequencies of
//! receiver antennas, rms values, validity dates of receiver antennas and the kind of the
//! values (`PCV TYPE / REFANT`, absolute or relative) are not read.
//!
//! # Satellite antennas
//!
//! [`AntennaFile::satellites`] holds the satellite antennas, with the offsets (x, y and z
//! are the north, east and up values of the file, m), the variation at the nadir angles
//! 0 to 18 degrees and the time for which each entry holds;
//! [`AntennaFile::satellite_antennas`] gives the antennas of one time. Of a variation row
//! (`NOAZI`) the values of the whole degrees are read: 1 to 19 of them when the zenith
//! step is 1 degree, every 2nd number of the row for a step of 0.5 degrees, and so on
//! down to every 10th for 0.1 degrees. The last number of a shorter row holds further
//! on. As in RTKLIB-EX, a row shorter than 60 columns is skipped.
//! An entry of a satellite above the satellite numbers of this library is left out
//! without a note.
//!
//! # Frequencies of a satellite
//!
//! - KD-AN5: a frequency section of a satellite goes to the slot of its carrier. The
//!   frequency numbers of the slots 0, 1, 2 and 3 are: GPS 1, 2, 5; GLONASS 1, 2, 3;
//!   Galileo 1, 7, 5, 6; QZSS 1, 2, 5, 6; BeiDou 2, 7, 5, 6; NavIC 5, 9, 1; SBAS 1, 5.
//!   Other numbers, such as `C01` (B1C) and `C08`, and sections of another system than
//!   that of the satellite are not used. RTKLIB-EX puts the numbers 1, 2 and 5 of every
//!   system into the slots 0, 1 and 2, and 7 of Galileo into the slot 1. So the offsets
//!   of BeiDou come from B1C and B1I in place of B1I and B2I, and NavIC has no offset.
//!
//! # Bad entries
//!
//! The only error of a reader is [`Error::Io`]. An entry that cannot be read does not
//! stop the file: it is left out, and [`AntennaFile::notes`] names the line.
//!
//! - KD-AN2: an ANTEX entry is a satellite antenna only when its serial field is a
//!   system letter and two digits, as ANTEX writes a satellite. The number can be above
//!   the satellite numbers of this library (`E51`, `C60`). RTKLIB-EX takes any text of
//!   3 characters that reads as one of its satellite numbers (for example `012`) as a
//!   satellite: north and east change places, and the sections of all systems count. It
//!   keeps a satellite above its numbers as a receiver antenna with no values; rtklib2
//!   leaves it out. A
//!   receiver with a serial number such as `G12` cannot be told from a satellite and is
//!   left out without a note. ANTEX also allows a satellite entry with a blank serial
//!   field (a whole satellite type); it is read as a receiver antenna, as in RTKLIB-EX.
//! - KD-AN3: a receiver entry whose zenith grid does not start at 0 with a step of 5
//!   degrees is left out and named in the notes. A satellite entry whose grid starts at
//!   0 with a step of 1/n degrees (n a whole number from 1 to 10) takes the values at
//!   the whole degrees. With another grid it keeps its offsets and its dates, has no
//!   variations (all zero), and is named in the notes; the same when a line with a step
//!   below 1 degree comes after a variation row. RTKLIB-EX does not read the grid: it
//!   takes the first 19 numbers of a satellite row as the values at 0 to 18 degrees.
//! - KD-AN4: an entry with a value that is not a finite number, with missing numbers, a
//!   satellite entry with a date that cannot be read, or an entry with no end is left out
//!   and named in the notes. RTKLIB-EX reads 0 for a text that is no number, takes a
//!   satellite entry with a date that it cannot read as one with no such date, and drops
//!   an entry with no end with no word. An ANTEX variation row
//!   that ends before 90 degrees is kept, also when the zenith grid goes further: its
//!   last value holds up to 90 degrees, as in RTKLIB-EX.
//!
//! # Search by name
//!
//! [`AntennaFile::find`] gives the entry of an antenna name, and [`set_up_antenna`] the
//! antenna of one receiver.
//!
//! - KD-AN1: the antenna type and the radome are compared as whole words, the type and
//!   the radome first, then the same type with another radome. An entry of another type
//!   is never taken. RTKLIB-EX takes the first entry whose text holds the words of the
//!   name, so another type or another radome can win, also when the file holds the
//!   right entry. With no such entry it takes the first one that starts with the type.
//!   Only receiver antennas are searched; RTKLIB-EX also finds a satellite type such as
//!   `BLOCK IIA`.
//!
//! # Memory and time
//!
//! A reader takes the file line by line. It keeps at most 2048 bytes of one line, and
//! the rest of a longer line is skipped. The time grows with the size of the file, and
//! the memory of the result grows in proportion to it (a few times its size at most).
//!
//! # Example
//!
//! ```
//! use rtklib2_formats::antex::read_antex;
//!
//! let line = |text: &str, label: &str| format!("{text:<60}{label}\n");
//! let text = [
//!     line("", "START OF ANTENNA"),
//!     line("MYANTENNA       NONE", "TYPE / SERIAL NO"),
//!     line("   G01", "START OF FREQUENCY"),
//!     line("      0.00      0.00     90.00", "NORTH / EAST / UP"),
//!     line("   G01", "END OF FREQUENCY"),
//!     line("", "END OF ANTENNA"),
//! ].concat();
//! let file = read_antex(text.as_bytes())?;
//! assert_eq!(file.antennas[0].name, "MYANTENNA       NONE");
//! assert_eq!(file.antennas[0].phase_centers[0].offset.up(), 0.09);
//! assert!(file.notes.is_empty());
//! # Ok::<(), rtklib2_formats::Error>(())
//! ```

use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use rtklib2_core::antenna::{PhaseCenter, VARIATION_STEP_DEG, VARIATION_VALUES};
use rtklib2_core::coord::EnuVector;
use rtklib2_core::precise::SatelliteAntenna;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use crate::Error;
use crate::rinex::{
    LABEL_COLUMN, Lines, field, field_text, header_label, label_has, parse_number, parse_time,
};

mod ngs;
mod satellites;
mod setup;

pub use ngs::read_ngs;
pub use satellites::SatelliteAntennaEntry;
use satellites::satellite_slot;
pub use setup::{AntennaMatch, AntennaSetup, set_up_antenna};

/// Longest line that a reader keeps (bytes). A variation row of a satellite with a step
/// of 0.1 degrees up to 18 degrees has 1456; the other lines of a calibration file are
/// far shorter.
const LINE_LIMIT: usize = 2048;

/// Metres of one millimetre, the unit of the calibration files.
const MM_TO_M: f64 = 1e-3;

/// Width of the antenna type and of the serial number of ANTEX (ANTEX 1.4).
const TEXT_WIDTH: usize = 20;

/// Columns of the `NOAZI` label before the first value of a variation row (ANTEX 1.4).
const NOAZI_WIDTH: usize = 8;

/// Column of the system letter of a frequency code such as `G01` (ANTEX 1.4).
const SYSTEM_COLUMN: usize = 3;

/// The frequency numbers of the slots 0, 1 and 2.
const SLOT_FREQUENCIES: [u32; 3] = [1, 2, 5];

/// Length of the serial field of a satellite antenna: a system letter and two digits
/// (ANTEX 1.4).
const SATELLITE_ID_LENGTH: usize = 3;

/// Start of the zenith grid that is read (degrees).
const GRID_START_DEG: f64 = 0.0;

/// Largest number of grid steps in one degree of the nadir grid of a satellite antenna:
/// ANTEX writes the step with one decimal (ANTEX 1.4).
const MAX_STEPS_PER_DEGREE: f64 = 10.0;

/// Largest difference from one degree of the whole steps that make it up.
const STEP_TOLERANCE_DEG: f64 = 1e-9;

/// Width of the date and the time of a validity line.
const DATE_WIDTH: usize = 43;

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
    /// The satellite antenna entries, in the order of the file. NGS files have none.
    pub satellites: Vec<SatelliteAntennaEntry>,
    /// What was left out: whole entries, and the variations of a satellite entry
    /// ([`AntennaNoteKind::OtherSatelliteGrid`]).
    pub notes: Vec<AntennaNote>,
}

/// What a reader left out, with the line where it was seen.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct AntennaNote {
    /// Line number in the file, from 1.
    pub line: usize,
    /// Why it was left out.
    pub kind: AntennaNoteKind,
    /// The entry is one of a satellite antenna. A caller that uses receiver antennas
    /// only can pass over such a note.
    pub satellite: bool,
}

/// Why something was left out.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AntennaNoteKind {
    /// A value is not a finite number, or a row has too few numbers.
    NotANumber,
    /// The entry has no end.
    Unfinished,
    /// The zenith grid does not start at 0 with a step of 5 degrees.
    OtherGrid,
    /// The zenith grid of a satellite does not start at 0 with a step that goes a whole
    /// number of times, at most 10, into 1 degree, or such a step below 1 degree comes
    /// after a variation row. Only the variations are left out; the entry stays.
    OtherSatelliteGrid,
    /// A validity date of a satellite cannot be read.
    BadDate,
}

impl fmt::Display for AntennaNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self.kind {
            AntennaNoteKind::NotANumber => "a value is missing or not a number",
            AntennaNoteKind::Unfinished => "the entry has no end",
            AntennaNoteKind::OtherGrid => {
                "the zenith grid does not start at 0 with a step of 5 degrees"
            }
            AntennaNoteKind::OtherSatelliteGrid => {
                "the zenith grid of a satellite does not give its values at whole degrees"
            }
            AntennaNoteKind::BadDate => "a validity date cannot be read",
        };
        let what = match self.kind {
            AntennaNoteKind::OtherSatelliteGrid => "antenna variations",
            _ => "antenna entry",
        };
        write!(f, "{what} left out at line {}: {reason}", self.line)
    }
}

/// Reads an ANTEX file. See the [module documentation](self) for what is read.
///
/// The only error is [`Error::Io`].
pub fn read_antex<R: BufRead>(reader: R) -> Result<AntennaFile, Error> {
    let mut lines = Lines::new(reader);
    let mut buffer = Vec::new();
    let mut file = AntennaFile::default();
    let mut open: Option<Block> = None;
    while lines.read_bounded(&mut buffer, LINE_LIMIT)?.is_some() {
        let line = buffer.as_slice();
        let label = header_label(line);
        if line.len() < LABEL_COLUMN || label_has(label, "COMMENT") {
            continue;
        }
        if label_has(label, "START OF ANTENNA") {
            if let Some(block) = open.replace(Block::default()) {
                block.unfinished(lines.number(), &mut file);
            }
        } else if label_has(label, "END OF ANTENNA") {
            if let Some(block) = open.take() {
                block.finish(&mut file);
            }
        } else if let Some(block) = &mut open {
            block.read_line(line, lines.number());
        }
    }
    if let Some(block) = open {
        block.unfinished(lines.number(), &mut file);
    }
    Ok(file)
}

/// Reads an antenna file from disk: an ANTEX file when the name ends in `.atx` or
/// `.ATX`, an NGS antenna file otherwise, as RTKLIB-EX does.
///
/// The only error is [`Error::Io`].
pub fn read_antenna_file<P: AsRef<Path>>(path: P) -> Result<AntennaFile, Error> {
    let path = path.as_ref();
    let name = path.as_os_str().as_encoded_bytes();
    let reader = BufReader::new(File::open(path)?);
    if name.ends_with(b".atx") || name.ends_with(b".ATX") {
        read_antex(reader)
    } else {
        read_ngs(reader)
    }
}

/// The entry between `START OF ANTENNA` and `END OF ANTENNA`.
#[derive(Default)]
struct Block {
    name: String,
    serial: String,
    /// The serial field names a satellite.
    satellite: bool,
    /// The values of a satellite antenna.
    antenna: SatelliteAntenna,
    valid_from: Option<Time>,
    valid_until: Option<Time>,
    /// The slot of the frequency section that is open.
    slot: Option<usize>,
    phase_centers: Vec<PhaseCenter>,
    /// Numbers of a variation row of a satellite from one whole degree to the next, as
    /// the grid says. `None`: no grid line, which reads as a step of 1 degree.
    stride: Option<usize>,
    /// A variation row of a satellite has been read.
    row_read: bool,
    /// The first reason to leave the entry out.
    problem: Option<AntennaNote>,
    /// The zenith grid of a satellite is another one: its variations are left out.
    other_grid: Option<AntennaNote>,
}

impl Block {
    fn read_line(&mut self, line: &[u8], number: usize) {
        let label = header_label(line);
        if label_has(label, "TYPE / SERIAL NO") {
            self.name = field_text(field(line, 0, TEXT_WIDTH));
            self.serial = field_text(field(line, TEXT_WIDTH, TEXT_WIDTH))
                .trim_start()
                .to_owned();
            self.satellite = is_satellite_id(&self.serial);
        } else if self.satellite && label_has(label, "VALID FROM") {
            self.valid_from = self.read_date(line, number);
        } else if self.satellite && label_has(label, "VALID UNTIL") {
            self.valid_until = self.read_date(line, number);
        } else if label_has(label, "ZEN1 / ZEN2 / DZEN") {
            self.read_grid(field(line, 0, LABEL_COLUMN), number);
        } else if label_has(label, "START OF FREQUENCY") {
            self.slot = if self.satellite {
                satellite_frequency_slot(line, &self.serial)
            } else {
                frequency_slot(line)
            };
        } else if label_has(label, "END OF FREQUENCY") {
            self.slot = None;
        } else if let Some(slot) = self.slot {
            if label_has(label, "NORTH / EAST / UP") {
                self.read_offset(slot, field(line, 0, LABEL_COLUMN), number);
            } else if label_has(line, "NOAZI") {
                self.read_variation(slot, line.get(NOAZI_WIDTH..).unwrap_or_default(), number);
            }
        }
    }

    /// Checks the start and the step of the zenith grid (degrees).
    fn read_grid(&mut self, data: &[u8], number: usize) {
        let mut degrees = data
            .split(u8::is_ascii_whitespace)
            .filter(|token| !token.is_empty())
            .map(|token| parse_number(token).ok().flatten());
        match (degrees.next(), degrees.next(), degrees.next()) {
            (Some(Some(start)), Some(Some(_)), Some(Some(step))) => {
                if self.satellite {
                    self.read_satellite_grid(start, step, number);
                } else if start != GRID_START_DEG || step != VARIATION_STEP_DEG {
                    self.fail(number, AntennaNoteKind::OtherGrid);
                }
            }
            _ => self.fail(number, AntennaNoteKind::NotANumber),
        }
    }

    /// Takes the stride of the variation rows from the grid of a satellite, or notes a
    /// grid that has none.
    fn read_satellite_grid(&mut self, start: f64, step: f64, number: usize) {
        // A row read before this line was read with a stride of 1.
        let stride = steps_per_degree(step)
            .filter(|&stride| start == GRID_START_DEG && (stride == 1 || !self.row_read));
        if stride.is_some() {
            self.stride = stride;
        } else {
            let kind = AntennaNoteKind::OtherSatelliteGrid;
            let satellite = true;
            self.other_grid = Some(AntennaNote {
                line: number,
                kind,
                satellite,
            });
        }
    }

    fn read_date(&mut self, line: &[u8], number: usize) -> Option<Time> {
        let date = parse_time(field(line, 0, DATE_WIDTH)).ok();
        if date.is_none() {
            self.fail(number, AntennaNoteKind::BadDate);
        }
        date
    }

    fn read_offset(&mut self, slot: usize, data: &[u8], number: usize) {
        match numbers::<3>(data) {
            Some(neu) if self.satellite => {
                // The body axes x, y and z take the values in the order of the file. A
                // satellite antenna keeps the offsets of the slots 0 and 1.
                if let Some(offset) = self.antenna.offsets.get_mut(slot) {
                    *offset = neu;
                }
            }
            Some([north, east, up]) => {
                self.center(slot).offset = EnuVector::from_raw([east, north, up]);
            }
            None => self.fail(number, AntennaNoteKind::NotANumber),
        }
    }

    fn read_variation(&mut self, slot: usize, data: &[u8], number: usize) {
        // A receiver row holds one number for each value.
        let stride = self.stride.filter(|_| self.satellite).unwrap_or(1);
        let wanted = (VARIATION_VALUES - 1) * stride + 1;
        let mut variation = [0.0; VARIATION_VALUES];
        let mut count = 0_usize;
        let mut last = 0.0;
        for (index, token) in millimetres(data).take(wanted).enumerate() {
            let Some(value) = token else {
                return self.fail(number, AntennaNoteKind::NotANumber);
            };
            if index % stride == 0
                && let Some(kept) = variation.get_mut(index / stride)
            {
                *kept = value;
            }
            last = value;
            count = index + 1;
        }
        if count == 0 {
            return self.fail(number, AntennaNoteKind::NotANumber);
        }
        // The last number of a short row holds up to the horizon.
        for value in variation.iter_mut().skip(count.div_ceil(stride)) {
            *value = last;
        }
        if !self.satellite {
            self.center(slot).variation = variation;
        } else if let Some(row) = self.antenna.variations.get_mut(slot) {
            *row = variation;
            self.row_read = true;
        }
    }

    /// The phase center of a slot, made with zeros at its first use.
    fn center(&mut self, slot: usize) -> &mut PhaseCenter {
        let at = self
            .phase_centers
            .iter()
            .position(|center| center.slot == slot);
        let at = at.unwrap_or_else(|| {
            self.phase_centers.push(empty_center(slot));
            self.phase_centers.len() - 1
        });
        &mut self.phase_centers[at]
    }

    fn fail(&mut self, line: usize, kind: AntennaNoteKind) {
        let satellite = self.satellite;
        self.problem.get_or_insert(AntennaNote {
            line,
            kind,
            satellite,
        });
    }

    /// Keeps a complete entry, or its note.
    fn finish(mut self, file: &mut AntennaFile) {
        if self.satellite {
            return self.finish_satellite(file);
        }
        if let Some(note) = self.problem {
            file.notes.push(note);
        } else {
            self.phase_centers.shrink_to_fit();
            file.antennas.push(CalibratedAntenna {
                name: self.name,
                serial: self.serial,
                phase_centers: self.phase_centers,
            });
        }
    }

    /// Keeps a complete satellite entry, or its note.
    fn finish_satellite(mut self, file: &mut AntennaFile) {
        // A satellite that the library does not have is left out.
        let Ok(satellite) = self.serial.parse::<Satellite>() else {
            return;
        };
        if let Some(note) = self.problem {
            file.notes.push(note);
        } else {
            if let Some(note) = self.other_grid {
                // The values belong to other angles. The offsets do not depend on them.
                self.antenna.variations = SatelliteAntenna::default().variations;
                file.notes.push(note);
            }
            self.antenna.satellite_type = self.name;
            file.satellites.push(SatelliteAntennaEntry {
                satellite,
                antenna: self.antenna,
                valid_from: self.valid_from,
                valid_until: self.valid_until,
            });
        }
    }

    /// The note of an entry that has no end.
    fn unfinished(self, line: usize, file: &mut AntennaFile) {
        if !self.satellite || self.serial.parse::<Satellite>().is_ok() {
            file.notes.push(self.problem.unwrap_or(AntennaNote {
                line,
                kind: AntennaNoteKind::Unfinished,
                satellite: self.satellite,
            }));
        }
    }
}

/// A phase center with no offset and no variation.
fn empty_center(slot: usize) -> PhaseCenter {
    PhaseCenter {
        slot,
        offset: EnuVector::from_raw([0.0; 3]),
        variation: [0.0; VARIATION_VALUES],
    }
}

/// True for a serial field that names a satellite: a system letter and two digits. The
/// number can be above the satellite numbers of this library.
fn is_satellite_id(serial: &str) -> bool {
    let mut chars = serial.chars();
    serial.len() == SATELLITE_ID_LENGTH
        && chars.next().and_then(System::from_letter).is_some()
        && chars.all(|c| c.is_ascii_digit())
}

/// The number of grid steps of `step` degrees in one degree, when it is a whole number
/// from 1 to [`MAX_STEPS_PER_DEGREE`].
fn steps_per_degree(step: f64) -> Option<usize> {
    let steps = (1.0 / step).round();
    let whole = (1.0..=MAX_STEPS_PER_DEGREE).contains(&steps)
        && (steps * step - 1.0).abs() <= STEP_TOLERANCE_DEG;
    // A whole number from 1 to 10 converts exactly.
    whole.then_some(steps as usize)
}

/// The slot of a `START OF FREQUENCY` line, for the sections of GPS.
fn frequency_slot(line: &[u8]) -> Option<usize> {
    if line.get(SYSTEM_COLUMN) != Some(&b'G') {
        return None;
    }
    let frequency = frequency_number(line)?;
    SLOT_FREQUENCIES.iter().position(|&f| f == frequency)
}

/// The slot of a `START OF FREQUENCY` line of the satellite `serial`, for the sections
/// of its system.
fn satellite_frequency_slot(line: &[u8], serial: &str) -> Option<usize> {
    if line.get(SYSTEM_COLUMN) != serial.as_bytes().first() {
        return None;
    }
    let system = serial.chars().next().and_then(System::from_letter)?;
    satellite_slot(system, frequency_number(line)?)
}

/// The frequency number of a `START OF FREQUENCY` line.
fn frequency_number(line: &[u8]) -> Option<u32> {
    let text = field(line, SYSTEM_COLUMN + 1, LABEL_COLUMN - SYSTEM_COLUMN - 1);
    let token = text
        .split(u8::is_ascii_whitespace)
        .find(|t| !t.is_empty())?;
    std::str::from_utf8(token).ok()?.parse().ok()
}

/// The tokens of a row in metres. A token that is no finite number is `None`.
fn millimetres(data: &[u8]) -> impl Iterator<Item = Option<f64>> {
    data.split(u8::is_ascii_whitespace)
        .filter(|token| !token.is_empty())
        .map(|token| parse_number(token).ok().flatten().map(|mm| mm * MM_TO_M))
}

/// The first `N` numbers of a row in metres. `None` when one of them is missing or is no
/// finite number.
fn numbers<const N: usize>(data: &[u8]) -> Option<[f64; N]> {
    let mut tokens = millimetres(data);
    let mut values = [0.0; N];
    for value in &mut values {
        *value = tokens.next()??;
    }
    Some(values)
}

#[cfg(test)]
mod tests;
