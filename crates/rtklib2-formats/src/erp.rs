// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! IGS ERP files (version 2): pole, UT1-UTC and length of day by date.
//!
//! [`read_erp`] gives the records in the order of the file. Join the lists of several files
//! and build an [`EarthOrientationTable`](rtklib2_core::earth::EarthOrientationTable) of
//! them: it sorts the records and gives the values at a time.
//!
//! # What is read
//!
//! Nothing counts before a line that holds `version 2` or `VERSION 2`; each such line
//! starts a new part, so joined files are read. After it, the first line that holds one of
//! the words `MJD`, `Xpole`, `Ypole`, `UT1`, `UTC`, `TAI` or `LOD` (all capital or all
//! small; `Xpole` and `Ypole` also small) is the header. After the header a line of digits,
//! points, signs, blanks and tabs with at least 5 numbers is a record. The numbers are the
//! Modified Julian Date, the pole x and y (1E-6 arc second), UT1-UTC (0.1 microsecond),
//! the length of day (0.1 microsecond per day) and, in the columns 13 and 14, the rates of
//! the pole (1E-6 arc second per day), which are 0 when the line ends before them. A sign
//! starts a new number, also with no blank before it. A part that is no number ends the
//! numbers of its line. Where the header says `TAI`, the third value is UT1-TAI and the
//! reader turns it into UT1-UTC with the leap seconds of the date.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-ER1: RTKLIB-EX takes UT1-TAI when the header line holds `TAI` or `tai` anywhere, so
//!   a text line before the header can decide wrongly (a "contains" or a list of columns).
//!   rtklib2 takes the last of the words `UT1TAI`, `UT1-TAI`, `UT1_TAI`, `UT1UTC`,
//!   `UT1-UTC` and `UT1_UTC` (any case) between the version line and the first record.
//!   Without such a word the header line decides as in RTKLIB-EX. Seen in made-up files
//!   only.
//! - KD-ER2: a line of more than 1,024 bytes is left out; RTKLIB-EX reads a long line in
//!   pieces of 255 bytes, and a piece can give a record. A number with two points, or one
//!   that is too large for a finite value, ends the numbers of its line; RTKLIB-EX reads two
//!   numbers or an infinite one.
//!
//! A record with UT1-TAI of a date that a [`Time`] cannot hold is left out.
//!
//! # Example
//!
//! ```
//! use rtklib2_formats::erp::read_erp;
//!
//! let text = "version 2\n\
//!             MJD X Y UT1-UTC LOD\n\
//!             56228.50 145507 311622 3469742 10253\n";
//! let records = read_erp(text.as_bytes())?;
//! assert_eq!(records.len(), 1);
//! assert!((records[0].ut1_utc - 0.3469742).abs() < 1e-12);
//! # Ok::<(), rtklib2_formats::Error>(())
//! ```

use std::io::BufRead;

use rtklib2_core::consts::AS2R;
use rtklib2_core::earth::EarthOrientationRecord;
use rtklib2_core::time::Time;

use crate::Error;
use crate::rinex::{LineEnd, Lines, is_space};

/// The longest line that is read (bytes). A longer line is left out.
const LINE_LIMIT: usize = 1_024;

/// The line that starts a part of the file, IGS ERP format version 2.
const VERSION_LINES: [&[u8]; 2] = [b"version 2", b"VERSION 2"];

/// Words of which one marks the header line.
const HEADER_WORDS: [&[u8]; 14] = [
    b"MJD", b"mjd", b"Xpole", b"xpole", b"Ypole", b"ypole", b"UT1", b"ut1", b"UTC", b"utc", b"TAI",
    b"tai", b"LOD", b"lod",
];

/// The words of a header that says UT1-TAI, in the older rule.
const TAI_WORDS: [&[u8]; 2] = [b"TAI", b"tai"];

/// The names of the third column, in small letters: with whether it is UT1-TAI.
const COLUMN_NAMES: [(&[u8], bool); 6] = [
    (b"ut1tai", true),
    (b"ut1-tai", true),
    (b"ut1_tai", true),
    (b"ut1utc", false),
    (b"ut1-utc", false),
    (b"ut1_utc", false),
];

/// Columns of a record that are read.
const COLUMNS: usize = 14;

/// The fewest numbers of a record.
const FEWEST_COLUMNS: usize = 5;

/// Unit of the pole and its rates (arc seconds, arc seconds per day).
const POLE_UNIT_AS: f64 = 1E-6;

/// Unit of UT1-UTC and of the length of day (s, s per day).
const TIME_UNIT_S: f64 = 1E-7;

/// TAI minus GPS time (s).
const TAI_MINUS_GPST: f64 = 19.0;

/// The part of the file that the reader is in.
#[derive(Clone, Copy)]
enum Part {
    /// No version line yet.
    Outside,
    /// After a version line, before the header.
    Version,
    /// After the header; whether it says UT1-TAI by the older rule.
    Records { header_tai: bool },
}

/// Reads the records of an ERP file, in the order of the file. See the
/// [module documentation](self) for the format. A file with no record gives an empty list.
///
/// # Errors
///
/// [`Error::Io`] when the text cannot be read.
pub fn read_erp<R: BufRead>(reader: R) -> Result<Vec<EarthOrientationRecord>, Error> {
    let mut lines = Lines::new(reader);
    let mut buffer = Vec::new();
    let mut records = Vec::new();
    let mut part = Part::Outside;
    // Of the current part: what the column names said, and what the records take.
    let (mut named, mut tai) = (None, None);
    while let Some(end) = lines.read_bounded(&mut buffer, LINE_LIMIT)? {
        if end == LineEnd::TooLong {
            continue;
        }
        // The text ends at a 0 byte, as a C string does.
        let line = buffer.split(|&b| b == 0).next().unwrap_or_default();
        if VERSION_LINES.iter().any(|word| contains(line, word)) {
            (part, named, tai) = (Part::Version, None, None);
            continue;
        }
        if tai.is_none() {
            named = column_name(line).or(named);
        }
        match part {
            Part::Outside => {}
            Part::Version => {
                if HEADER_WORDS.iter().any(|word| contains(line, word)) {
                    let header_tai = TAI_WORDS.iter().any(|word| contains(line, word));
                    part = Part::Records { header_tai };
                }
            }
            Part::Records { header_tai } => {
                let Some(values) = values(line) else {
                    continue;
                };
                let is_tai = *tai.get_or_insert(named.unwrap_or(header_tai));
                records.extend(record(&values, is_tai));
            }
        }
    }
    Ok(records)
}

fn contains(line: &[u8], word: &[u8]) -> bool {
    line.windows(word.len()).any(|window| window == word)
}

/// Whether the last column name of the line says UT1-TAI. `None` when the line has none.
fn column_name(line: &[u8]) -> Option<bool> {
    let line = line.to_ascii_lowercase();
    COLUMN_NAMES
        .iter()
        .filter_map(|&(name, tai)| {
            let place = line
                .windows(name.len())
                .rposition(|window| window == name)?;
            Some((place, tai))
        })
        .max_by_key(|&(place, _)| place)
        .map(|(_, tai)| tai)
}

/// The numbers of a data line, 0 for those that the line does not have. `None` when the
/// line is not one of numbers or has too few.
fn values(line: &[u8]) -> Option<[f64; COLUMNS]> {
    let before_cr = line.split(|&b| b == b'\r').next().unwrap_or_default();
    let numeric = |b: &u8| b.is_ascii_digit() || b".-+ \t".contains(b);
    if !before_cr.iter().all(numeric) || !before_cr.iter().any(u8::is_ascii_digit) {
        return None;
    }
    let numbers = line
        .split(|&b| is_space(b))
        .flat_map(|word| word.chunk_by(|_, &next| next != b'+' && next != b'-'))
        .map_while(|piece| {
            let value: f64 = std::str::from_utf8(piece).ok()?.parse().ok()?;
            value.is_finite().then_some(value)
        });
    let mut values = [0.0; COLUMNS];
    let mut count = 0;
    for (slot, value) in values.iter_mut().zip(numbers) {
        *slot = value;
        count += 1;
    }
    (count >= FEWEST_COLUMNS).then_some(values)
}

/// The record of the numbers of a line. `None` for UT1-TAI of a date that a [`Time`]
/// cannot hold.
fn record(values: &[f64; COLUMNS], tai: bool) -> Option<EarthOrientationRecord> {
    let &[mjd, xp, yp, ut1, lod, .., xp_rate, yp_rate] = values;
    let mut ut1_utc = ut1 * TIME_UNIT_S;
    if tai {
        let utc = Time::from_mjd(mjd).ok()?;
        ut1_utc += (utc.utc_to_gps() - utc) + TAI_MINUS_GPST;
    }
    Some(EarthOrientationRecord {
        mjd,
        xp: xp * POLE_UNIT_AS * AS2R,
        yp: yp * POLE_UNIT_AS * AS2R,
        xp_rate: xp_rate * POLE_UNIT_AS * AS2R,
        yp_rate: yp_rate * POLE_UNIT_AS * AS2R,
        ut1_utc,
        lod: lod * TIME_UNIT_S,
    })
}

#[cfg(test)]
mod tests;
