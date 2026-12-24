// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Station position files: the position of one station from its name.
//!
//! [`find_station`] reads a list of stations.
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
//! # Differences from RTKLIB-EX
//!
//! - KD-PP18: a line of a list with a latitude beyond 90 degrees gives no position.
//!   RTKLIB-EX computes a position from such a latitude. A line of more than 1,024 bytes
//!   is left out; RTKLIB-EX reads a long line in pieces of 255 bytes.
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

/// Finds the position of the station `name` (ECEF, m) in a station list.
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
    while let Some(end) = lines.read_bounded(&mut buffer, LINE_LIMIT)? {
        if end == LineEnd::TooLong {
            continue;
        }
        if let Some(whole) = list.line(&buffer, name) {
            return Ok(whole);
        }
    }
    Ok(list.best.map(|(_, position)| position))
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
