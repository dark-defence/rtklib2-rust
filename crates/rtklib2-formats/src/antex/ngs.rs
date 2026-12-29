// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Reader of NGS antenna files (the form of the file `ngs_abs.pcv` of the US National
//! Geodetic Survey).

use std::io::BufRead;

use rtklib2_core::antenna::VARIATION_VALUES;
use rtklib2_core::coord::EnuVector;

use super::{
    AntennaFile, AntennaNote, AntennaNoteKind, CalibratedAntenna, LINE_LIMIT, empty_center, numbers,
};
use crate::Error;
use crate::rinex::{Lines, field_text};

/// Column of the mark of a head line, from 0 (NGS antenna file form).
const HEAD_MARK_COLUMN: usize = 61;

/// The mark of a head line.
const HEAD_MARK: u8 = b'|';

/// Width of the name of an entry: type, radome and description.
const NAME_WIDTH: usize = 61;

/// Lines of one entry: the name, then offset and two rows of variation for L1 and for
/// L2 (NGS antenna file form).
const ENTRY_LINES: usize = 7;

/// The last line of the values of L1, counted from the name as 1.
const L1_LAST_LINE: usize = 4;

/// Numbers of the first row of the variation (NGS antenna file form).
const FIRST_ROW_VALUES: usize = 10;

/// Numbers of the second row of the variation: the rest of the grid.
const SECOND_ROW_VALUES: usize = VARIATION_VALUES - FIRST_ROW_VALUES;

/// Reads an NGS antenna file. The file has no serial numbers, and its slots are 0 (L1)
/// and 1 (L2).
///
/// An entry is 7 lines. The first starts with no blank and holds the name in 61
/// columns. Then come the offset of L1 (north, east, up in mm), 19 values of the
/// variation (10 and 9 numbers, zenith angle 0 to 90 degrees), and the same for L2.
/// Lines with `|` in column 62 are head lines. A name with a blank line or with the
/// next name after it has no entry and no note. More numbers on a line are not read.
///
/// The file `ngs_abs.pcv` has 0 at 85 and 90 degrees in nearly every entry, so with
/// it the variation goes to 0 below 10 degrees of elevation, as in RTKLIB-EX.
///
/// The only error is [`Error::Io`]. See the [module documentation](super) for bad
/// entries.
pub fn read_ngs<R: BufRead>(reader: R) -> Result<AntennaFile, Error> {
    let mut lines = Lines::new(reader);
    let mut buffer = Vec::new();
    let mut file = AntennaFile::default();
    let mut open: Option<Entry> = None;
    while lines.read_bounded(&mut buffer, LINE_LIMIT)?.is_some() {
        let line = buffer.as_slice();
        if line.get(HEAD_MARK_COLUMN) == Some(&HEAD_MARK) {
            continue;
        }
        if line.first() != Some(&b' ') {
            if let Some(entry) = open.replace(Entry::new(line)) {
                entry.cut(lines.number(), &mut file);
            }
        } else if let Some(entry) = &mut open
            && entry.row(line, lines.number(), &mut file)
        {
            open = None;
        }
    }
    if let Some(entry) = open {
        entry.cut(lines.number(), &mut file);
    }
    Ok(file)
}

/// An entry that is being read.
struct Entry {
    antenna: CalibratedAntenna,
    /// Lines of the entry that are read, the name included.
    lines: usize,
}

impl Entry {
    fn new(line: &[u8]) -> Self {
        Self {
            antenna: CalibratedAntenna {
                name: field_text(line.get(..NAME_WIDTH).unwrap_or(line)),
                serial: String::new(),
                phase_centers: vec![empty_center(0), empty_center(1)],
            },
            lines: 1,
        }
    }

    /// Reads one line after the name. True when the entry is finished: complete, bad,
    /// or no entry at all.
    fn row(&mut self, line: &[u8], number: usize, file: &mut AntennaFile) -> bool {
        self.lines += 1;
        // Lines 2 to 4 are L1, lines 5 to 7 are L2.
        let slot = usize::from(self.lines > L1_LAST_LINE);
        let center = &mut self.antenna.phase_centers[slot];
        let read = match self.lines {
            2 if line.iter().all(u8::is_ascii_whitespace) => return true,
            2 | 5 => numbers::<3>(line).map(|[north, east, up]| {
                center.offset = EnuVector::from_raw([east, north, up]);
            }),
            3 | 6 => numbers::<FIRST_ROW_VALUES>(line).map(|values| {
                center.variation[..FIRST_ROW_VALUES].copy_from_slice(&values);
            }),
            _ => numbers::<SECOND_ROW_VALUES>(line).map(|values| {
                center.variation[FIRST_ROW_VALUES..].copy_from_slice(&values);
            }),
        };
        if read.is_none() {
            file.notes.push(AntennaNote {
                line: number,
                kind: AntennaNoteKind::NotANumber,
                satellite: false,
            });
            return true;
        }
        if self.lines < ENTRY_LINES {
            return false;
        }
        file.antennas.push(CalibratedAntenna {
            name: std::mem::take(&mut self.antenna.name),
            serial: String::new(),
            phase_centers: std::mem::take(&mut self.antenna.phase_centers),
        });
        true
    }

    /// The note of an entry that ends before its seventh line.
    fn cut(self, line: usize, file: &mut AntennaFile) {
        if self.lines > 1 {
            file.notes.push(AntennaNote {
                line,
                kind: AntennaNoteKind::Unfinished,
                satellite: false,
            });
        }
    }
}
