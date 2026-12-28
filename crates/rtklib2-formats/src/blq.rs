// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! BLQ files: the ocean tide loading values of stations.
//!
//! # Format
//!
//! Lines that start with `$$` are comments. A line with the name of a station starts its
//! record: the name is the first word from column 3, at most 16 characters. The record is
//! six lines of 11 numbers, the constituents in the order of
//! [`CONSTITUENTS`]: the amplitudes (m) of the radial,
//! west and south components, then their phases (degrees, positive for a lag). Words after
//! the 11 numbers do not count. The names are compared without case (ASCII). The first
//! whole record of the station counts.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-OL1: a record is six lines of at least 11 finite whole numbers, with only blank and
//!   `$$` lines between them. Else the record gives no value, and the line that broke it is
//!   tried as a station line. RTKLIB-EX takes the next six lines with 11 numbers, also
//!   those of the next station, so a record with a damaged or missing line gets wrong
//!   values; it also takes a number with other characters after it, and values that are not
//!   finite. A Fortran `D` of an exponent is read. A line of more than 1,024 bytes is no
//!   row of a record. Seen in made-up files only.
//!
//! # Example
//!
//! ```
//! use rtklib2_formats::blq::find_ocean_loading;
//!
//! let row = " .001 .002 .003 .004 .005 .006 .007 .008 .009 .010 .011\n";
//! let text = format!("$$ made up\n  STATION\n{}", row.repeat(6));
//! let loading = find_ocean_loading(text.as_bytes(), "station")?;
//! assert_eq!(loading.map(|l| l.phases_deg[0][0]), Some(-0.001));
//! # Ok::<(), rtklib2_formats::Error>(())
//! ```

use std::io::BufRead;

use rtklib2_core::tides::{CONSTITUENTS, OceanLoading};

use crate::Error;
use crate::rinex::{LineEnd, Lines, is_space};

/// The longest line that is read (bytes).
const LINE_LIMIT: usize = 1_024;

/// The start of a comment line.
const COMMENT: &[u8] = b"$$";

/// The column where the name of a station line starts (counted from 0).
const NAME_COLUMN: usize = 2;

/// The characters of a station name that count.
const NAME_LENGTH: usize = 16;

/// The lines of a record: amplitudes and phases of three components.
const ROWS: usize = 6;

/// Finds the ocean loading values of the station `station`: its first word, at most 16
/// characters. `None` when the text has no whole record for it, also for an empty name. See
/// the [module documentation](self).
///
/// # Errors
///
/// [`Error::Io`] when the text cannot be read.
pub fn find_ocean_loading<R: BufRead>(
    reader: R,
    station: &str,
) -> Result<Option<OceanLoading>, Error> {
    let Some(name) = first_word(station.as_bytes()) else {
        return Ok(None);
    };
    let mut lines = Lines::new(reader);
    let mut buffer = Vec::new();
    while let Some(end) = lines.read_bounded(&mut buffer, LINE_LIMIT)? {
        if is_station_line(&buffer, end, name) {
            // A damaged record leaves the line that broke it in the buffer: it can be a
            // station line, also of this station.
            loop {
                match read_record(&mut lines, &mut buffer)? {
                    Record::Whole(loading) => return Ok(Some(*loading)),
                    Record::Broken(end) if is_station_line(&buffer, end, name) => {}
                    Record::Broken(_) => break,
                    Record::EndOfText => return Ok(None),
                }
            }
        }
    }
    Ok(None)
}

/// The first word of a text, cut to the characters of a name.
fn first_word(text: &[u8]) -> Option<&[u8]> {
    let word = text
        .split(|&b| is_space(b) || b == 0)
        .find(|word| !word.is_empty())?;
    Some(word.get(..NAME_LENGTH).unwrap_or(word))
}

/// Whether the line is the station line of the name. A comment or a line that is too long
/// is none.
fn is_station_line(line: &[u8], end: LineEnd, name: &[u8]) -> bool {
    end != LineEnd::TooLong
        && !line.starts_with(COMMENT)
        && line
            .get(NAME_COLUMN..)
            .and_then(first_word)
            .is_some_and(|word| word.eq_ignore_ascii_case(name))
}

enum Record {
    Whole(Box<OceanLoading>),
    /// A line that is no row ended the record; how that line ends.
    Broken(LineEnd),
    EndOfText,
}

/// Reads the six rows of a record.
fn read_record<R: BufRead>(lines: &mut Lines<R>, buffer: &mut Vec<u8>) -> std::io::Result<Record> {
    let mut rows = [[0.0; CONSTITUENTS]; ROWS];
    let mut count = 0;
    while let Some(end) = lines.read_bounded(buffer, LINE_LIMIT)? {
        if buffer.starts_with(COMMENT) || buffer.iter().all(|&b| is_space(b)) {
            continue;
        }
        let row = (end != LineEnd::TooLong).then(|| row(buffer)).flatten();
        let (Some(row), Some(slot)) = (row, rows.get_mut(count)) else {
            return Ok(Record::Broken(end));
        };
        *slot = row;
        count += 1;
        if count == ROWS {
            return Ok(Record::Whole(Box::new(loading(&rows))));
        }
    }
    Ok(Record::EndOfText)
}

/// The 11 numbers of a row.
fn row(line: &[u8]) -> Option<[f64; CONSTITUENTS]> {
    let mut words = line.split(|&b| is_space(b)).filter(|word| !word.is_empty());
    let mut row = [0.0; CONSTITUENTS];
    for slot in &mut row {
        let word: Vec<u8> = words
            .next()?
            .iter()
            .map(|&b| {
                if b.eq_ignore_ascii_case(&b'd') {
                    b'E'
                } else {
                    b
                }
            })
            .collect();
        let value: f64 = std::str::from_utf8(&word).ok()?.parse().ok()?;
        *slot = value.is_finite().then_some(value)?;
    }
    Some(row)
}

/// The values by constituent and component: the first three rows are the amplitudes, the
/// last three the phases, whose sign changes.
fn loading(rows: &[[f64; CONSTITUENTS]; ROWS]) -> OceanLoading {
    let [radial, west, south, radial_phase, west_phase, south_phase] = rows;
    OceanLoading {
        amplitudes_m: std::array::from_fn(|i| [radial[i], west[i], south[i]]),
        phases_deg: std::array::from_fn(|i| [-radial_phase[i], -west_phase[i], -south_phase[i]]),
    }
}

#[cfg(test)]
mod tests;
