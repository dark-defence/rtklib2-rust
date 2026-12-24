// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Station position files: the position of one station from its name.
//!
//! [`find_station`] takes two forms of text.
//!
//! # Station list
//!
//! A line holds latitude and longitude (degrees), the ellipsoidal height (m) on WGS84 and
//! the name, separated by blanks. Text after `%` is a comment. A line without three finite
//! numbers and a name is passed over, and words after the name do not count. Any finite
//! longitude is taken.
//!
//! The names are compared without case (ASCII). A line with the whole name wins and ends
//! the search. Else the line with the longest common start of more than 3 characters counts,
//! where one of the two names ends with that start; of two lines of equal length the first.
//!
//! # SINEX
//!
//! A line that starts with `%=SN` makes the text a SINEX file (it is the first line of
//! such a file, `%=SNX`; only these four characters are compared, as in RTKLIB-EX). Only
//! the block `+SOLUTION/ESTIMATE` is read: the kinds `STAX`, `STAY` and `STAZ` of the site
//! whose code is the first 4 characters of the name, without case. The position is there
//! when all three kinds are seen; a later line of the same kind before that replaces the
//! value. Lines that start with `*` are comments. Velocity, epoch and solution number are
//! not read: the position is the estimate at the epoch of the file. A value can have `D`
//! for the `E` of its exponent, as a Fortran number.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-PP18: a line of a list with a latitude beyond 90 degrees gives no position, and a
//!   SINEX line whose value is not a number is left out. RTKLIB-EX computes a position from
//!   such a latitude and reads such a value as 0. A line of more than 1,024 bytes is left
//!   out; RTKLIB-EX reads a long line in pieces of 255 bytes.
//!
//! # Memory
//!
//! The reader holds one line.
//!
//! # Example
//!
//! ```
//! use rtklib2_formats::station::find_station;
//!
//! let list = "% lat lon height name\n\
//!             35.0 139.0 10.0 BASE1\n\
//!             36.0 140.0 20.0 BASE2\n";
//! assert!(find_station(list.as_bytes(), "base2")?.is_some());
//! assert!(find_station(list.as_bytes(), "rover")?.is_none());
//! # Ok::<(), rtklib2_formats::Error>(())
//! ```

use std::io::BufRead;

use rtklib2_core::coord::{EcefPosition, Geodetic, geodetic_to_ecef};

use crate::Error;
use crate::rinex::{LineEnd, Lines};

/// The longest line that is read (bytes). A longer line is left out.
const LINE_LIMIT: usize = 1_024;

/// The shortest common start of two names that counts as a match (characters).
const SHORTEST_START: usize = 4;

/// The largest latitude of a position (degrees).
const MAX_LATITUDE_DEG: f64 = 90.0;

/// The start of the first line of a SINEX file that is compared: the first 4 of the
/// characters `%=SNX` (SINEX format, header line), RTKLIB-EX value.
const SINEX_MARK: &[u8] = b"%=SN";

/// The first line of the block of the estimates (SINEX format, block SOLUTION/ESTIMATE).
const ESTIMATE_START: &[u8] = b"+SOLUTION/ESTIMATE";

/// The last line of the block of the estimates.
const ESTIMATE_END: &[u8] = b"-SOLUTION/ESTIMATE";

/// The shortest line of an estimate that is read (bytes without the line end),
/// RTKLIB-EX value.
const ESTIMATE_LINE_MIN: usize = 67;

/// The columns of the parameter type of an estimate that are compared: the first 4 of
/// the columns 8 to 13 (SINEX format).
const TYPE_COLUMNS: std::ops::Range<usize> = 7..11;

/// The columns of the site code of an estimate (SINEX format, columns 15 to 18).
const CODE_COLUMNS: std::ops::Range<usize> = 14..18;

/// The columns of the value of an estimate (SINEX format, columns 48 to 68).
const VALUE_COLUMNS: std::ops::Range<usize> = 47..68;

/// The parameter types of the position, x, y and z (SINEX format).
const AXES: [&[u8]; 3] = [b"STAX", b"STAY", b"STAZ"];

/// Finds the position of the station `name` (ECEF, m) in a station list or a SINEX file.
/// See the [module documentation](self) for the forms and the match of the names. An empty
/// name finds nothing.
///
/// # Errors
///
/// [`Error::Io`] when the text cannot be read.
pub fn find_station<R: BufRead>(reader: R, name: &str) -> Result<Option<EcefPosition>, Error> {
    if name.is_empty() {
        return Ok(None);
    }
    let name = name.as_bytes();
    let mut lines = Lines::new(reader);
    let mut buffer = Vec::new();
    let mut list = ListSearch::default();
    let mut sinex: Option<SinexSearch> = None;
    while let Some(end) = lines.read_bounded(&mut buffer, LINE_LIMIT)? {
        if end == LineEnd::TooLong {
            continue;
        }
        if let Some(search) = sinex.as_mut() {
            if let Some(position) = search.line(&buffer, name) {
                return Ok(Some(position));
            }
        } else if buffer.starts_with(SINEX_MARK) {
            sinex = Some(SinexSearch::default());
        } else if let Some(whole) = list.line(&buffer, name) {
            return Ok(whole);
        }
    }
    // The starts of a list do not count once the text proved to be a SINEX file.
    Ok(sinex.map_or(list.best.map(|(_, position)| position), |_| None))
}

/// The search in a station list: the best line so far, by the length of its common start.
#[derive(Default)]
struct ListSearch {
    best: Option<(usize, EcefPosition)>,
}

impl ListSearch {
    /// Takes one line. `Some` when the line has the whole name: the search then ends with
    /// its position, or with none when the line holds no position.
    fn line(&mut self, line: &[u8], name: &[u8]) -> Option<Option<EcefPosition>> {
        let text = line.split(|&byte| byte == b'%').next().unwrap_or_default();
        let mut words = text
            .split(u8::is_ascii_whitespace)
            .filter(|word| !word.is_empty());
        let latitude = number(words.next()?)?;
        let longitude = number(words.next()?)?;
        let height = number(words.next()?)?;
        let station = words.next()?;
        let common = station
            .iter()
            .zip(name)
            .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
            .count();
        let whole = common == station.len() && common == name.len();
        let longer = self.best.is_none_or(|(length, _)| common > length);
        let start =
            common >= SHORTEST_START && (common == station.len() || common == name.len()) && longer;
        if !whole && !start {
            return None;
        }
        let position = (latitude.abs() <= MAX_LATITUDE_DEG).then(|| {
            let radians = [latitude.to_radians(), longitude.to_radians(), height];
            geodetic_to_ecef(&Geodetic::from_raw(radians))
        });
        if whole {
            return Some(position);
        }
        if let Some(position) = position {
            self.best = Some((common, position));
        }
        None
    }
}

/// The finite number of a word.
fn number(word: &[u8]) -> Option<f64> {
    let value: f64 = std::str::from_utf8(word).ok()?.parse().ok()?;
    value.is_finite().then_some(value)
}

/// The search in a SINEX file: whether it is in the block of the estimates, and the values
/// seen so far.
#[derive(Default)]
struct SinexSearch {
    estimates: bool,
    values: [Option<f64>; 3],
}

impl SinexSearch {
    /// Takes one line. `Some` when the three values of the station are there.
    fn line(&mut self, line: &[u8], name: &[u8]) -> Option<EcefPosition> {
        if line.starts_with(b"*") {
            return None;
        }
        if line.starts_with(ESTIMATE_START) {
            self.estimates = true;
        } else if line.starts_with(ESTIMATE_END) {
            self.estimates = false;
        } else if self.estimates && line.len() >= ESTIMATE_LINE_MIN {
            self.estimate(line, name);
        }
        let [Some(x), Some(y), Some(z)] = self.values else {
            return None;
        };
        Some(EcefPosition::from_raw([x, y, z]))
    }

    /// Takes one estimate, when it is of the station and its value is a number.
    fn estimate(&mut self, line: &[u8], name: &[u8]) {
        let code = line.get(CODE_COLUMNS).unwrap_or_default().trim_ascii_end();
        let wanted = name.get(..CODE_COLUMNS.len()).unwrap_or(name);
        if !code.eq_ignore_ascii_case(wanted) {
            return;
        }
        let kind = line.get(TYPE_COLUMNS);
        let Some(axis) = AXES.iter().position(|&axis| kind == Some(axis)) else {
            return;
        };
        // A line can end before the last value column. A Fortran number has `D` for `E`.
        let end = line.len().min(VALUE_COLUMNS.end);
        let text: Vec<u8> = line
            .get(VALUE_COLUMNS.start..end)
            .unwrap_or_default()
            .trim_ascii()
            .iter()
            .map(|&byte| {
                if byte.eq_ignore_ascii_case(&b'd') {
                    b'E'
                } else {
                    byte
                }
            })
            .collect();
        if let (Some(value), Some(slot)) = (number(&text), self.values.get_mut(axis)) {
            *slot = Some(value);
        }
    }
}

#[cfg(test)]
mod tests;
