// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! SP3 files of precise orbits and clocks, versions a to d.
//!
//! [`read_sp3`] gives the epochs of one file. Add them to the orbits of
//! [`PreciseProducts`](rtklib2_core::precise::PreciseProducts) with one call for each
//! file, in the order of the files.
//!
//! # What is read
//!
//! The first line must start with `#`; a text with another first line gives no epoch. Of
//! the header the reader takes the time system (columns 9 to 11 of the first `%c` line)
//! and the bases of the standard deviations (columns 3 to 12 and 14 to 25 of the first
//! `%f` line). The header ends at the first line that starts with `*`. Columns count
//! from 0.
//!
//! An epoch line starts with `*` and gives the time from column 3. The records up to the
//! next epoch line, a line that starts with `EOF` or the end of the text belong to it;
//! their number need not match the header. An epoch line with a time that does not parse
//! drops its records. An epoch without any value is left out. A line of more than 1,024
//! bytes, without its line end, is left out; a long epoch line counts as one with a time
//! that does not parse.
//!
//! A position record starts with `P`, the system letter (a blank is GPS) and the number
//! of the satellite in columns 2 and 3. The values are x, y and z (km) and the clock
//! (microseconds), 14 columns each from column 4; 0 and 999999.999999 are missing ones. A
//! position with a missing axis is no position. The standard deviations are exponents of
//! the bases in the columns 61, 64 and 67 (2 columns, mm) and 70 (3 columns,
//! picoseconds); 0 or a base of 0 gives an unknown one (0). The accuracy codes of the
//! `++` header lines are not read. Records of SBAS (`S`), of other letters and of numbers
//! that the system does not have are left out, as in RTKLIB-EX. Velocity records and the
//! event and prediction flags are not kept.
//!
//! The times are moved to GPS time from the time system of the header: `TAI`, `BDT` and
//! `UTC`. Every other word counts as GPS time, also `GLO`, as in RTKLIB-EX.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-SP1: RTKLIB-EX reads the records of an epoch by their count: one line (two for a
//!   version other than c and d) for each satellite of the header. A file of version a or
//!   b with positions only, event lines, a comment inside an epoch and a wrong count of
//!   the header then give positions of another time or lose records. rtklib2 reads the
//!   records up to the next epoch line.
//! - KD-SP2: RTKLIB-EX moves only `UTC` to GPS time; TAI (19 s) and BeiDou time (14 s)
//!   count as GPS time. rtklib2 moves these too. `GLO` still counts as GPS time.
//! - KD-SP3: velocity records, the prediction flags and the header satellite list are not
//!   kept. No function of RTKLIB-EX reads them after its reader.
//! - KD-SP4: a position with a missing axis is no position (RTKLIB-EX takes the other
//!   axes and 0). A number must be a whole finite number, and a line of more than 1,024
//!   bytes is left out; RTKLIB-EX reads a prefix of a text as the number and a long line
//!   in pieces. A value or a standard deviation that is too large for a finite one is
//!   missing.
//!
//! # Example
//!
//! ```
//! use rtklib2_core::precise::PreciseOrbits;
//! use rtklib2_formats::sp3::read_sp3;
//!
//! let text = "#cP2010  7  1\n\
//!             %c G  cc GPS\n\
//!             *  2010  7  1  0  0  0.00000000\n\
//!             PG05 -25251.856884   1285.343331  -8289.755668    -10.679384\n\
//!             EOF\n";
//! let epochs = read_sp3(text.as_bytes())?;
//! assert_eq!(epochs[0].records[0].satellite.to_string(), "G05");
//! let mut orbits = PreciseOrbits::default();
//! orbits.add(epochs)?;
//! assert_eq!(orbits.times().len(), 1);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::io::BufRead;

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::precise::{OrbitEpoch, OrbitRecord};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use crate::Error;
use crate::rinex::{LineEnd, Lines, field, parse_number, parse_time};
use crate::time_system::TimeSystem;

/// The longest line that is read (bytes).
const LINE_LIMIT: usize = 1_024;

/// Column and width of the time system of the `%c` line.
const TIME_SYSTEM: (usize, usize) = (9, 3);

/// Columns and widths of the bases of the `%f` line: position, then clock.
const BASES: [(usize, usize); 2] = [(3, 10), (14, 12)];

/// Column and width of the time of an epoch line.
const EPOCH_TIME: (usize, usize) = (3, 28);

/// Column and width of the number of a satellite in a position record.
const NUMBER: (usize, usize) = (2, 2);

/// Column of the first value of a position record, and the width of each.
const VALUES: (usize, usize) = (4, 14);

/// Columns and widths of the four exponents of the standard deviations.
const EXPONENTS: [(usize, usize); 4] = [(61, 2), (64, 2), (67, 2), (70, 3)];

/// The shortest position record that is read (bytes).
const SHORTEST_RECORD: usize = 3;

/// PRN of QZSS of the number 0 of a record.
const QZSS_PRN_OFFSET: f64 = 192.0;

/// A value this close to this one is missing.
const MISSING_VALUE: f64 = 999_999.999_999;
const MISSING_VALUE_TOLERANCE: f64 = 1e-6;

/// Units of a position (m per km), a clock (s per microsecond) and of their standard
/// deviations (m per mm, s per picosecond).
const POSITION_UNIT_M: f64 = 1000.0;
const CLOCK_UNIT_S: f64 = 1E-6;
const POSITION_STD_UNIT_M: f64 = 1E-3;
const CLOCK_STD_UNIT_S: f64 = 1E-12;

/// The number of a field; `None` when it is blank or does not parse.
fn number(line: &[u8], (start, width): (usize, usize)) -> Option<f64> {
    parse_number(field(line, start, width)).ok().flatten()
}

/// The satellite of a position record.
fn satellite(line: &[u8]) -> Option<Satellite> {
    let letter = char::from(*line.get(1)?);
    let system = match letter {
        ' ' => System::Gps,
        // SBAS has no letter in the files that RTKLIB-EX reads.
        'S' => return None,
        _ => System::from_letter(letter)?,
    };
    let mut prn = number(line, NUMBER)?.trunc();
    if system == System::Qzss {
        prn += QZSS_PRN_OFFSET;
    }
    let prn = (0.0..=f64::from(u8::MAX))
        .contains(&prn)
        .then_some(prn as u8)?;
    Satellite::new(system, prn).ok()
}

/// A position record, and whether it has a value.
fn record(line: &[u8], satellite: Satellite, bases: [f64; 2]) -> (OrbitRecord, bool) {
    let (column, width) = VALUES;
    let value = |j: usize, unit: f64| {
        number(line, (column + j * width, width))
            .filter(|&v| v != 0.0 && (v - MISSING_VALUE).abs() >= MISSING_VALUE_TOLERANCE)
            .map(|v| v * unit)
            .filter(|v| v.is_finite())
    };
    let axes = [0, 1, 2].map(|j| value(j, POSITION_UNIT_M));
    let clock = value(3, CLOCK_UNIT_S);
    let [position_base, clock_base] = bases;
    let std = |j: usize, base: f64, unit: f64| {
        let exponent = EXPONENTS
            .get(j)
            .and_then(|&place| number(line, place))
            .unwrap_or(0.0);
        if base > 0.0 && exponent > 0.0 {
            let std = (base.powf(exponent) * unit) as f32;
            if std.is_finite() { std } else { 0.0 }
        } else {
            0.0
        }
    };
    let has_value = clock.is_some() || axes.iter().any(Option::is_some);
    let position = match axes {
        [Some(x), Some(y), Some(z)] => Some(EcefPosition::from_raw([x, y, z])),
        _ => None,
    };
    let record = OrbitRecord {
        satellite,
        position,
        position_std: [0, 1, 2].map(|j| std(j, position_base, POSITION_STD_UNIT_M)),
        clock,
        clock_std: std(3, clock_base, CLOCK_STD_UNIT_S),
    };
    (record, has_value)
}

/// The epoch that is being read.
struct Open {
    epoch: OrbitEpoch,
    has_value: bool,
}

/// Reads the epochs of an SP3 file, in the order of the file. See the
/// [module documentation](self) for the format. A text that is no SP3 file gives an empty
/// list.
///
/// # Errors
///
/// [`Error::Io`] when the text cannot be read.
pub fn read_sp3<R: BufRead>(reader: R) -> Result<Vec<OrbitEpoch>, Error> {
    let mut lines = Lines::new(reader);
    let mut buffer = Vec::new();
    let mut epochs = Vec::new();
    let (mut system, mut bases) = (None, None);
    // Set by the first epoch line: the header has ended.
    let mut body = false;
    let mut open: Option<Open> = None;
    let close = |open: &mut Option<Open>, epochs: &mut Vec<OrbitEpoch>| {
        if let Some(open) = open.take()
            && open.has_value
        {
            epochs.push(open.epoch);
        }
    };
    while let Some(end) = lines.read_bounded(&mut buffer, LINE_LIMIT)? {
        // The text ends at a 0 byte, as a C string does.
        let line = buffer.split(|&b| b == 0).next().unwrap_or_default();
        if lines.number() == 1 && line.first() != Some(&b'#') {
            break;
        }
        let is_epoch = line.first() == Some(&b'*');
        if end == LineEnd::TooLong {
            if is_epoch {
                close(&mut open, &mut epochs);
                body = true;
            }
            continue;
        }
        if is_epoch {
            close(&mut open, &mut epochs);
            body = true;
            let (start, width) = EPOCH_TIME;
            open = parse_time(field(line, start, width))
                .ok()
                .map(|time: Time| Open {
                    epoch: OrbitEpoch {
                        time: system.unwrap_or(TimeSystem::Gps).to_gps(time),
                        records: Vec::new(),
                    },
                    has_value: false,
                });
        } else if !body {
            if line.starts_with(b"%c") {
                let (start, width) = TIME_SYSTEM;
                system.get_or_insert_with(|| TimeSystem::from_word(field(line, start, width)));
            } else if line.starts_with(b"%f") {
                bases.get_or_insert_with(|| BASES.map(|place| number(line, place).unwrap_or(0.0)));
            }
        } else if line.starts_with(b"EOF") {
            break;
        } else if line.len() >= SHORTEST_RECORD
            && line.first() == Some(&b'P')
            && let Some(open) = open.as_mut()
            && let Some(satellite) = satellite(line)
        {
            let (record, has_value) = record(line, satellite, bases.unwrap_or_default());
            open.epoch.records.push(record);
            open.has_value |= has_value;
        }
    }
    close(&mut open, &mut epochs);
    Ok(epochs)
}

#[cfg(test)]
mod tests;
