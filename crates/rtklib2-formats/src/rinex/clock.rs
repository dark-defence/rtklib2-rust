// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Reader of RINEX clock files.

use super::{
    Line, Lines, clock_file_type_letter, field, header_label, label_has, parse_number,
    parse_satellite, parse_time, parse_version_of_type, version_number,
};
use crate::Error;
use crate::time_system::TimeSystem;
use rtklib2_core::precise::{ClockEpoch, ClockRecord};
use std::io::BufRead;

/// File type letter of a clock file.
const CLOCK_FILE_TYPE: u8 = b'C';

/// Last version that the reader accepts (known difference D9).
const LAST_CLOCK_VERSION: f64 = 3.05;

/// First version with the longer satellite name, which moves the time and the values.
pub(super) const LONG_NAME_VERSION: f64 = 3.04;

/// Columns that the longer name adds.
const LONG_NAME_SHIFT: usize = 5;

/// Start of a record of a satellite clock.
const SATELLITE_CLOCK: &[u8] = b"AS";

/// Column and width of the satellite name.
const SATELLITE: (usize, usize) = (3, 4);

/// Column and width of the time of a record, before the shift.
const TIME: (usize, usize) = (8, 26);

/// Columns of the bias and of its standard deviation before the shift, and their width.
const BIAS_COLUMN: usize = 40;
const STD_COLUMN: usize = 60;
const VALUE_WIDTH: usize = 19;

/// Column and width of the word of the line `TIME SYSTEM ID`.
const TIME_SYSTEM: (usize, usize) = (3, 3);

/// Records whose times differ by no more than this are of one epoch (s).
const SAME_EPOCH_S: f64 = 1e-9;

/// What the header says about the records.
struct Layout {
    version: f64,
    time_system: TimeSystem,
}

fn read_header<R: BufRead>(lines: &mut Lines<R>) -> Result<Layout, Error> {
    let mut version = None;
    let mut time_system = TimeSystem::Gps;
    loop {
        let Some(line) = lines.next_line()? else {
            return Err(Error::Header {
                line: lines.number().max(1),
                reason: "the file ends before END OF HEADER",
            });
        };
        let label = header_label(&line.bytes);
        if label_has(label, "RINEX VERSION / TYPE") {
            version = Some(read_version_line(&line)?);
        } else if label_has(label, "PGM / RUN BY / DATE") || label_has(label, "COMMENT") {
            // No data of these lines is used.
        } else if label_has(label, "END OF HEADER") {
            return match version {
                Some(version) => Ok(Layout {
                    version,
                    time_system,
                }),
                None => Err(Error::Header {
                    line: line.number,
                    reason: "RINEX VERSION / TYPE is missing",
                }),
            };
        } else if version.is_some() && label_has(label, "TIME SYSTEM ID") {
            let (start, width) = TIME_SYSTEM;
            time_system = TimeSystem::from_word(field(&line.bytes, start, width));
        }
    }
}

fn read_version_line(line: &Line) -> Result<f64, Error> {
    let version = version_number(&line.bytes).unwrap_or(0.0);
    let found = clock_file_type_letter(&line.bytes, version);
    parse_version_of_type(line, found, CLOCK_FILE_TYPE, LAST_CLOCK_VERSION)
}

/// Reads a RINEX clock file: the clock biases of the satellites (records `AS`), in the
/// order of the file. Add the epochs to the clocks of
/// [`PreciseProducts`](rtklib2_core::precise::PreciseProducts) with one call for each
/// file, in the order of the files.
///
/// # What is read
///
/// The versions 2.00 to 2.99 and 3.00 to 3.05 are read. From version 3.04 on the
/// satellite name has 9 columns and the file type letter may stand in column 21; the
/// columns of the records depend on the version number only. Of the header the reader
/// takes the version line and `TIME SYSTEM ID`. A record of a satellite starts with `AS`:
/// the name from column 3, the time from column 8 (13 from version 3.04), the bias (s)
/// from column 40 (45) and its standard deviation (s) from column 60 (65), 19 columns
/// each. Columns count from 0. A blank value is 0: a bias of 0 is missing and a deviation
/// of 0 unknown. Records of receivers and other types, continuation lines and records of
/// satellites that the library does not have are left out. Records that follow each other
/// with the same time (to 1 ns) form one epoch.
///
/// The times are moved to GPS time from the system of `TIME SYSTEM ID`: `TAI`, `BDT` and
/// `UTC`. Every other word, and a file without the line, counts as GPS time, also `GLO`.
///
/// # Differences from RTKLIB-EX
///
/// - KD-PC1: RTKLIB-EX does not read `TIME SYSTEM ID`; the times of a file in TAI, BeiDou
///   time or UTC count as GPS time. rtklib2 moves them.
/// - K7: a record of a satellite with a time or a number that does not parse gives an
///   error; RTKLIB-EX leaves out the record or reads a prefix of the number.
/// - D9: a version outside those above gives an error.
///
/// A 3.04 file whose records have the columns of 3.00 is read with wrong times, as in
/// RTKLIB-EX.
///
/// # Errors
///
/// [`Error::Io`], [`Error::Header`] (also for a file without `END OF HEADER`),
/// [`Error::WrongFileType`], [`Error::UnsupportedVersion`] and [`Error::Record`].
///
/// ```
/// use rtklib2_formats::rinex::read_clock;
///
/// let text = format!(
///     "{:<20}{:<40}RINEX VERSION / TYPE\n{:<60}END OF HEADER\n\
///      AS G05  2010 07 01 00 00  0.000000  1   -1.067938443455e-05\n",
///     "     3.00", "C", ""
/// );
/// let epochs = read_clock(text.as_bytes())?;
/// assert_eq!(epochs[0].records[0].bias, -1.067938443455e-5);
/// # Ok::<(), rtklib2_formats::Error>(())
/// ```
pub fn read_clock<R: BufRead>(reader: R) -> Result<Vec<ClockEpoch>, Error> {
    let mut lines = Lines::new(reader);
    let layout = read_header(&mut lines)?;
    let shift = if layout.version >= LONG_NAME_VERSION {
        LONG_NAME_SHIFT
    } else {
        0
    };
    let mut epochs: Vec<ClockEpoch> = Vec::new();
    while let Some(line) = lines.next_line()? {
        if !line.bytes.starts_with(SATELLITE_CLOCK) {
            continue;
        }
        let (start, width) = SATELLITE;
        let Some(satellite) = parse_satellite(field(&line.bytes, start, width)) else {
            continue;
        };
        let error = |reason| Error::Record {
            line: line.number,
            reason,
        };
        let (start, width) = TIME;
        let time = parse_time(field(&line.bytes, start + shift, width)).map_err(error)?;
        let time = layout.time_system.to_gps(time);
        let value = |column: usize| {
            parse_number(field(&line.bytes, column + shift, VALUE_WIDTH))
                .map(|value| value.unwrap_or(0.0))
                .map_err(|_| error("a clock value does not parse"))
        };
        let bias = value(BIAS_COLUMN)?;
        let std = value(STD_COLUMN)? as f32;
        if !std.is_finite() {
            return Err(error("a standard deviation is too large"));
        }
        let record = ClockRecord {
            satellite,
            bias,
            std,
        };
        match epochs.last_mut() {
            Some(epoch) if (time - epoch.time).abs() <= SAME_EPOCH_S => epoch.records.push(record),
            _ => epochs.push(ClockEpoch {
                time,
                records: vec![record],
            }),
        }
    }
    Ok(epochs)
}

#[cfg(test)]
mod tests;
