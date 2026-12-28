// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! RINEX readers with byte helpers, and observation and navigation writers (text).
//!
//! Column positions are the ones of the RINEX 2.11 and RINEX 3 documents. All reader
//! helpers work on bytes, because a RINEX line can hold bytes that are not UTF-8 (for
//! example in a `COMMENT` line), and a column position can cut a multi-byte character.

mod clock;
mod nav;
mod obs;
mod obs_select;
mod obs_type;

pub(crate) mod header_text;
pub mod write_obs;

pub mod write_nav;

pub use clock::read_clock;
pub use header_text::run_date_text;
pub use nav::{read_nav, read_nav_file};
pub use obs::{ObsStation, RinexObs, read_obs, read_obs_file, read_obs_with};
pub use obs_select::{ObsReadOptions, join_obs};
pub use obs_type::{ObservationKind, ObservationType, ObservationTypeV2};
pub use write_nav::{
    NavFileKind, NavHeader, NavIonosphere, write_ephemeris, write_glonass_ephemeris,
    write_nav_header, write_sbas_ephemeris,
};
pub use write_obs::{
    ObsHeader, ObsTypes, write_obs_epoch, write_obs_epoch_with_mark, write_obs_header,
};

use crate::Error;
use rtklib2_core::sat::Satellite;
use rtklib2_core::time::{CalendarFields, Time};
use std::io::BufRead;

// Source of the constants down to `CENTURY_1900`: the RINEX standard (versions 2 and 3, the
// column layout of header and epoch lines, the rule for a two-digit year of RINEX 2: 80 to
// 99 is 19xx, 0 to 79 is 20xx). The first version that the readers accept is a limit of this
// crate.

/// First RINEX version that the readers accept (RINEX 2).
pub(crate) const FIRST_VERSION: f64 = 2.0;

/// Last RINEX 2 version. The readers accept a larger limit of their own (RINEX 3). A
/// version up to this one selects the RINEX 2 layout.
pub(crate) const LAST_VERSION: f64 = 2.99;

/// Column and width of the version.
const VERSION_COLUMN: usize = 0;
const VERSION_WIDTH: usize = 9;

/// First RINEX 3 version. RTKLIB-EX takes the RINEX 3 layout for any version above 2.99 in
/// its observation reader and from 3.0 in its navigation reader. A version between
/// [`LAST_VERSION`] and this one is not a version of the standard: the readers give
/// [`Error::UnsupportedVersion`] for it (known difference D9 of [`read_obs`] and
/// [`read_nav`]).
pub(crate) const FIRST_VERSION_3: f64 = 3.0;

/// Marker `.999999999999E+09` for unknown GLONASS L1/L2 delay (s), RINEX 3.05 Table A10,
/// pp. 73-74, footnote 3. Shared by navigation reader and writer.
const GLONASS_UNKNOWN_DELAY: f64 = 999_999_999.999;

/// Column of the file type letter.
const FILE_TYPE_COLUMN: usize = 20;

/// Column of the satellite system letter.
const SYSTEM_COLUMN: usize = 40;

/// Column of the header label.
pub(crate) const LABEL_COLUMN: usize = 60;

/// Width of the text of the six calendar numbers of an epoch line (the epoch time).
pub(crate) const EPOCH_TIME_WIDTH: usize = 26;

/// Number of calendar numbers of an epoch time (year, month, day, hour, minute, second).
const CALENDAR_FIELDS: usize = 6;

/// A two-digit year below this limit is a year after 2000, otherwise one after 1900.
const YEAR_PIVOT: f64 = 80.0;

/// A year below this limit is a two-digit year.
const TWO_DIGIT_YEAR_LIMIT: f64 = 100.0;

/// Added to a two-digit year below [`YEAR_PIVOT`].
const CENTURY_2000: f64 = 2000.0;

/// Added to a two-digit year from [`YEAR_PIVOT`] on.
const CENTURY_1900: f64 = 1900.0;

/// Reason text of a time that does not parse.
const REASON_BAD_TIME: &str = "epoch time does not parse";

/// Reason text of a time with a value out of range.
const REASON_TIME_RANGE: &str = "epoch time is out of range";

/// The bytes of `line` from column `start` on, at most `width` of them. A column
/// behind the end of the line gives an empty field: a short line is blank.
pub(crate) fn field(line: &[u8], start: usize, width: usize) -> &[u8] {
    let begin = start.min(line.len());
    let end = start.saturating_add(width).min(line.len());
    line.get(begin..end).unwrap_or_default()
}

/// A field that is not a number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BadNumber;

/// True for the blank bytes: space, tab, line feed, vertical tab, form feed, carriage return.
pub(crate) fn is_space(byte: u8) -> bool {
    byte == b' ' || (b'\t'..=b'\r').contains(&byte)
}

/// The bytes without the blanks at both ends.
fn trim(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|&b| !is_space(b))
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|&b| !is_space(b))
        .map_or(start, |p| p + 1);
    bytes.get(start..end).unwrap_or_default()
}

/// True when the bytes are empty or only blanks.
pub(crate) fn is_blank(bytes: &[u8]) -> bool {
    trim(bytes).is_empty()
}

/// Reads a number field.
///
/// A field of blanks (or an empty one) is `Ok(None)`. The letters `d` and `D` are an
/// exponent mark. Text that is not a finite number is an error. Known difference K7 of
/// [`read_obs`] and [`read_nav`]: RTKLIB-EX reads a prefix of the text and gives 0.0 when
/// nothing parses.
pub(crate) fn parse_number(field: &[u8]) -> Result<Option<f64>, BadNumber> {
    let field = trim(field);
    if field.is_empty() {
        return Ok(None);
    }
    let text = std::str::from_utf8(field).map_err(|_| BadNumber)?;
    let text = text.replace(['d', 'D'], "E");
    match text.parse::<f64>() {
        Ok(value) if value.is_finite() => Ok(Some(value)),
        _ => Err(BadNumber),
    }
}

/// Reads the six calendar numbers of an epoch time.
///
/// The numbers are separated by blanks. A year below 100 gets 2000 when it is below 80
/// and 1900 otherwise. The text after the sixth number is not read. The error is a
/// reason text for a `Header` or `Record` error. Known difference K7: RTKLIB-EX reads a
/// prefix of a token. Known difference K18 of `rtklib2_core::time`: RTKLIB-EX gives the
/// time 0 for a month or a year out of range.
pub(crate) fn parse_time(field: &[u8]) -> Result<Time, &'static str> {
    let mut values = [0.0; CALENDAR_FIELDS];
    let mut tokens = field.split(|&b| is_space(b)).filter(|t| !t.is_empty());
    for value in &mut values {
        let token = tokens.next().ok_or(REASON_BAD_TIME)?;
        *value = parse_number(token).ok().flatten().ok_or(REASON_BAD_TIME)?;
    }
    if let Some(year) = values.first_mut()
        && *year < TWO_DIGIT_YEAR_LIMIT
    {
        *year += if *year < YEAR_PIVOT {
            CENTURY_2000
        } else {
            CENTURY_1900
        };
    }
    Time::from_calendar(CalendarFields::from_raw(values)).map_err(|_| REASON_TIME_RANGE)
}

/// The part of a header line from column 60 on: the label. Empty for a short line.
pub(crate) fn header_label(line: &[u8]) -> &[u8] {
    line.get(LABEL_COLUMN..).unwrap_or_default()
}

/// True when the label holds the text anywhere.
pub(crate) fn label_has(label: &[u8], text: &str) -> bool {
    let text = text.as_bytes();
    if text.is_empty() {
        return true;
    }
    label.windows(text.len()).any(|window| window == text)
}

/// Text of a field, trailing blanks cut. A byte that is not UTF-8 becomes U+FFFD.
pub(crate) fn field_text(field: &[u8]) -> String {
    let end = field
        .iter()
        .rposition(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .map_or(0, |last| last + 1);
    String::from_utf8_lossy(field.get(..end).unwrap_or_default()).into_owned()
}

/// The most bytes that [`read_file_type`] keeps of the first line.
const FIRST_LINE_LIMIT: usize = 1024;

/// The file type letter (`O`, `N`, `G`, `C`, ...) of a RINEX file, from its first line
/// `RINEX VERSION / TYPE`. A clock file of version 3.04 or later may have the letter `C`
/// one column later. `None` when the first line is not that line, or there is none.
/// It reads the first line only and keeps at most 1024 bytes of it.
///
/// # Errors
///
/// The error of the reader.
///
/// ```
/// use rtklib2_formats::rinex::read_file_type;
///
/// let line = format!("{:<60}RINEX VERSION / TYPE\n", "     3.04           OBSERVATION DATA");
/// assert_eq!(read_file_type(line.as_bytes())?, Some('O'));
/// assert_eq!(read_file_type("text\n".as_bytes())?, None);
/// # Ok::<(), std::io::Error>(())
/// ```
pub fn read_file_type<R: std::io::BufRead>(reader: R) -> std::io::Result<Option<char>> {
    let mut line = Vec::new();
    let read = Lines::new(reader).read_bounded(&mut line, FIRST_LINE_LIMIT)?;
    let version = read.is_some() && label_has(header_label(&line), "RINEX VERSION / TYPE");
    Ok(version.then(|| {
        let letter = file_type_letter(&line);
        let clock = version_number(&line)
            .is_some_and(|number| clock_file_type_letter(&line, number) == b'C');
        char::from(if letter == b' ' && clock {
            b'C'
        } else {
            letter
        })
    }))
}

/// The version of the line `RINEX VERSION / TYPE`, `None` when it does not parse.
pub(crate) fn version_number(line: &[u8]) -> Option<f64> {
    parse_number(field(line, VERSION_COLUMN, VERSION_WIDTH))
        .ok()
        .flatten()
}

/// The file type letter of a clock file: from version 3.04 on a `C` in column 21 counts,
/// else the letter of column 20.
pub(crate) fn clock_file_type_letter(line: &[u8], version: f64) -> u8 {
    if version >= clock::LONG_NAME_VERSION && line.get(FILE_TYPE_COLUMN + 1) == Some(&b'C') {
        b'C'
    } else {
        file_type_letter(line)
    }
}

/// The file type letter of the line `RINEX VERSION / TYPE` (column 20): a blank for a
/// short line.
pub(crate) fn file_type_letter(line: &[u8]) -> u8 {
    line.get(FILE_TYPE_COLUMN).copied().unwrap_or(b' ')
}

/// The satellite system letter of the line `RINEX VERSION / TYPE` (column 40): a blank for
/// a short line. Each reader keeps its own map of the letter.
pub(crate) fn system_letter(line: &[u8]) -> u8 {
    line.get(SYSTEM_COLUMN).copied().unwrap_or(b' ')
}

/// Reads a satellite id of 3 columns. An id that is not valid gives `None`, and the
/// reader drops the record.
pub(crate) fn parse_satellite(id: &[u8]) -> Option<Satellite> {
    std::str::from_utf8(id).ok()?.parse().ok()
}

/// Reads the line `RINEX VERSION / TYPE` for a reader of one file type and gives the
/// version.
///
/// A file type other than `file_type` is [`Error::WrongFileType`]. This is checked
/// first, as the reader needs the type before it reads the version. A version that
/// does not parse is [`Error::Header`]; a version outside 2.00 to `last`, and a version
/// above [`LAST_VERSION`] and below [`FIRST_VERSION_3`] (the gap, D9), is
/// [`Error::UnsupportedVersion`]. RTKLIB-EX has no such limits: it reads any number and
/// keeps going with the layout that the version selects. For a version below 2.00
/// (RINEX 1) that is the RINEX 2 layout: such a file is refused here (known difference
/// D9); no claim is made on real files of that age.
pub(crate) fn parse_version_line_up_to(
    line: &Line,
    file_type: u8,
    last: f64,
) -> Result<f64, Error> {
    parse_version_of_type(line, file_type_letter(&line.bytes), file_type, last)
}

/// [`parse_version_line_up_to`] for a reader that finds the file type letter `found`
/// itself.
pub(crate) fn parse_version_of_type(
    line: &Line,
    found: u8,
    file_type: u8,
    last: f64,
) -> Result<f64, Error> {
    if found != file_type {
        return Err(Error::WrongFileType {
            found: char::from(found),
        });
    }
    let version = version_number(&line.bytes).ok_or(Error::Header {
        line: line.number,
        reason: "the RINEX version does not parse",
    })?;
    if !(FIRST_VERSION..=last).contains(&version)
        || (version > LAST_VERSION && version < FIRST_VERSION_3)
    {
        return Err(Error::UnsupportedVersion { version });
    }
    Ok(version)
}

/// One line of a file, without the line end (LF or CR LF).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    /// Line number in the file, from 1.
    pub(crate) number: usize,
    /// The bytes of the line.
    pub(crate) bytes: Vec<u8>,
    /// False for a last line that the file ends without a line end.
    pub(crate) ended: bool,
}

/// How a line that [`Lines::read_bounded`] gives ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineEnd {
    /// LF or CR LF.
    Newline,
    /// The file ends with no line end.
    EndOfFile,
    /// The line is longer than the limit; its rest is skipped.
    TooLong,
}

/// Reads the lines of a file as bytes and counts them.
#[derive(Debug)]
pub(crate) struct Lines<R> {
    reader: R,
    number: usize,
}

impl<R: BufRead> Lines<R> {
    /// Starts at the first line.
    pub(crate) fn new(reader: R) -> Lines<R> {
        Lines { reader, number: 0 }
    }

    /// The number of the last line that was read (0 before the first).
    pub(crate) fn number(&self) -> usize {
        self.number
    }

    /// Reads the next line. `Ok(None)` at the end of the file. A line end is LF or
    /// CR LF; bytes that are not UTF-8 are kept.
    pub(crate) fn next_line(&mut self) -> std::io::Result<Option<Line>> {
        let mut bytes = Vec::new();
        if self.reader.read_until(b'\n', &mut bytes)? == 0 {
            return Ok(None);
        }
        self.number = self.number.saturating_add(1);
        let ended = bytes.last() == Some(&b'\n');
        if ended {
            bytes.pop();
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
        }
        Ok(Some(Line {
            number: self.number,
            bytes,
            ended,
        }))
    }

    /// Reads the next line into `buffer`, without the line end, and says how it ends.
    /// `Ok(None)` at the end of the file. At most `limit` bytes are kept, so the memory
    /// does not grow with the line.
    pub(crate) fn read_bounded(
        &mut self,
        buffer: &mut Vec<u8>,
        limit: usize,
    ) -> std::io::Result<Option<LineEnd>> {
        // One byte more than the limit: the CR of a line of full length.
        let keep = limit.saturating_add(1);
        buffer.clear();
        buffer.reserve_exact(keep);
        let (mut found, mut newline, mut cut) = (false, false, false);
        while !newline {
            let chunk = match self.reader.fill_buf() {
                Ok(chunk) => chunk,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            if chunk.is_empty() {
                break;
            }
            found = true;
            let end = chunk.iter().position(|&b| b == b'\n');
            newline = end.is_some();
            let content = chunk.get(..end.unwrap_or(chunk.len())).unwrap_or(chunk);
            let room = keep.saturating_sub(buffer.len()).min(content.len());
            buffer.extend_from_slice(content.get(..room).unwrap_or_default());
            cut |= room < content.len();
            let used = content.len() + usize::from(newline);
            self.reader.consume(used);
        }
        if !found {
            return Ok(None);
        }
        self.number = self.number.saturating_add(1);
        if newline && !cut && buffer.last() == Some(&b'\r') {
            buffer.pop();
        }
        Ok(Some(if cut || buffer.len() > limit {
            buffer.truncate(limit);
            LineEnd::TooLong
        } else if newline {
            LineEnd::Newline
        } else {
            LineEnd::EndOfFile
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Source of the tests `number_t_time_c_utest1` and `time_t_time_c_utest2`: the RTKLIB-EX
    // unit tests `utest1` (number reader) and `utest2` (time reader) of `t_time.c`. The
    // value 0.0 of a blank field is `None` here, and a text that does not parse is an error.
    // The cases with a negative start column have no Rust form: a column is a `usize`.

    const S1: &[u8] = b"123456789012345678901234567890";
    const S2: &[u8] = b"....3D45......................";
    const S3: &[u8] = b"...  3456.789 ................";

    fn number(line: &[u8], start: usize, width: usize) -> Option<f64> {
        parse_number(field(line, start, width)).unwrap()
    }

    #[test]
    fn number_t_time_c_utest1() {
        // Width 0.
        assert_eq!(number(S1, 0, 0), None);
        // Start at the end of the line.
        assert_eq!(number(S1, 30, 10), None);
        // Start 10, width 0.
        assert_eq!(number(S1, 10, 0), None);
        // Start 0, width 3.
        assert_eq!(number(S1, 0, 3), Some(123.0));
        // Start 10, width 6.
        assert_eq!(number(S1, 10, 6), Some(123456.0));
        // Start 28, width 10: the field is cut at the end of the line.
        assert_eq!(number(S1, 28, 10), Some(90.0));
        // Start 4, width 4: the exponent letter D.
        assert_eq!(number(S2, 4, 4), Some(3e45));
        // Start 4, width 8: blanks around the number.
        assert_eq!(number(S3, 4, 8), Some(3456.78));
    }

    // Source: the documented behaviour of this crate (a field after the end of the line is
    // blank).
    #[test]
    fn number_start_after_the_end_of_the_line_is_blank() {
        assert_eq!(number(S1, 31, 4), None);
        assert_eq!(number(S1, usize::MAX, usize::MAX), None);
        assert_eq!(number(b"", 0, 10), None);
    }

    // Source: the documented behaviour of this crate (a blank field has no value; the
    // exponent letter may be lower case).
    #[test]
    fn number_blank_and_lower_case_exponent() {
        assert_eq!(number(b"      ", 0, 6), None);
        assert_eq!(number(b" \t\r ", 0, 4), None);
        assert_eq!(number(b"1d3", 0, 3), Some(1000.0));
        assert_eq!(number(b"-1.5e2", 0, 6), Some(-150.0));
    }

    // Known difference K7: RTKLIB-EX reads a prefix and gives 0.0 for text that does not
    // parse: "12ab" gives 12.0, "abc" gives 0.0. Here both are errors. A value that is
    // not finite is an error too. Expected values follow the rule of this reader.
    #[test]
    fn number_text_that_does_not_parse_is_an_error() {
        for text in [
            &b"12ab"[..],
            b"abc",
            b"1 2",
            b"--1",
            b"nan",
            b"inf",
            b"-Infinity",
            b".",
            b"\xff\xfe",
        ] {
            assert!(
                parse_number(field(text, 0, text.len())).is_err(),
                "{text:?}"
            );
        }
    }

    fn time(line: &[u8], start: usize, width: usize) -> Result<[f64; 6], &'static str> {
        parse_time(field(line, start, width)).map(|time| time.to_calendar().into_array())
    }

    const T1: &[u8] = b"....2004 1 1 0 1 2.345........";
    const T2: &[u8] = b"....  00 2 3 23 59 59.999.....";
    const T3: &[u8] = b"....  80 10 30 6 58 9.........";
    const T4: &[u8] = b"....  37 12 31 1 2 3 .........";

    // The tolerances of the second here (1e-14 and 1e-13) are looser than those of the
    // upstream test (1e-15 and 1e-14).
    #[test]
    fn time_t_time_c_utest2() {
        // Width 0, start at the end of the line: error.
        assert!(time(T1, 0, 0).is_err());
        assert!(time(T1, 30, 10).is_err());
        assert!(time(T1, 10, 0).is_err());
        // Start 4, width 17: the second is 2.34 (the field ends there).
        let ep = time(T1, 4, 17).unwrap();
        assert_eq!(ep[..5], [2004.0, 1.0, 1.0, 0.0, 1.0]);
        assert!((ep[5] - 2.34).abs() < 1e-14);
        // Start 4, width 21: the year 00 is 2000.
        let ep = time(T2, 4, 21).unwrap();
        assert_eq!(ep[..5], [2000.0, 2.0, 3.0, 23.0, 59.0]);
        assert!((ep[5] - 59.999).abs() < 1e-13);
        // Start 4, width 20 of `T3` cut to the 17 columns that hold the numbers: the year
        // 80 is 1980. (The field has 3 more dots: see the K7 test below.)
        assert_eq!(
            time(T3, 4, 17).unwrap(),
            [1980.0, 10.0, 30.0, 6.0, 58.0, 9.0]
        );
        // Start 4, width 20: the year 37 is 2037; the text after the sixth number ("...")
        // is not read.
        assert_eq!(
            time(T4, 4, 20).unwrap(),
            [2037.0, 12.0, 31.0, 1.0, 2.0, 3.0]
        );
    }

    // Known difference K7: RTKLIB-EX reads `T3` from column 4, width 20, as 1980/10/30
    // 06:58:09, because it reads the prefix "9." of the token "9...". Here the sixth
    // token "9..." does not parse and the result is an error. Expected values follow the
    // rule of this reader.
    #[test]
    fn time_sixth_token_with_trailing_text_is_an_error() {
        assert!(time(T3, 4, 20).is_err());
    }

    // Source: the RINEX 2 rule for a two-digit year (80 to 99 is 19xx, 0 to 79 is 20xx) and
    // the documented behaviour of this crate for a time that does not parse. Month 13 is
    // known difference K7 (see `parse_time`): RTKLIB-EX gives the time 0 for it; the expected
    // value follows the rule of this reader.
    #[test]
    fn time_two_digit_year_pivot_and_bad_fields() {
        assert_eq!(
            time(b"79 1 1 0 0 0", 0, 12).unwrap(),
            [2079.0, 1.0, 1.0, 0.0, 0.0, 0.0]
        );
        assert_eq!(
            time(b"99 1 1 0 0 0", 0, 12).unwrap(),
            [1999.0, 1.0, 1.0, 0.0, 0.0, 0.0]
        );
        // Fewer than six numbers, month 13, text, a byte that is not UTF-8.
        assert!(time(b"2004 1 1 0 1", 0, 12).is_err());
        assert!(time(b"2004 13 1 0 1 2", 0, 15).is_err());
        assert!(time(b"2004 1 x 0 1 2", 0, 14).is_err());
        assert!(time(b"2004 1 1 0 1 \xff", 0, 14).is_err());
    }

    // Source: the documented behaviour of this crate.
    #[test]
    fn field_is_clamped_to_the_line() {
        assert_eq!(field(b"abcdef", 2, 3), b"cde");
        assert_eq!(field(b"abcdef", 4, 10), b"ef");
        assert_eq!(field(b"abcdef", 6, 1), b"");
        assert_eq!(field(b"abcdef", 9, 1), b"");
        assert_eq!(field(b"abcdef", 2, usize::MAX), b"cdef");
    }

    // Source: the RINEX standard (the label of a header line starts at column 60) and the
    // RTKLIB-EX source, read (the label text may stand anywhere after column 60).
    #[test]
    fn label_starts_at_column_60() {
        let mut line = vec![b' '; 60];
        line.extend_from_slice(b"END OF HEADER");
        assert!(label_has(header_label(&line), "END OF HEADER"));
        assert!(!label_has(header_label(&line), "COMMENT"));
        // A short line has no label.
        assert!(header_label(b"short").is_empty());
        assert!(!label_has(header_label(&line[..60]), "END OF HEADER"));
        // The label text is found anywhere after column 60.
        line.splice(60..60, *b"  ");
        assert!(label_has(header_label(&line), "END OF HEADER"));
    }

    // Source: the documented behaviour of this crate.
    #[test]
    fn label_has_an_empty_text_does_not_panic() {
        // Rule of the helper: the empty text is in every label.
        assert!(label_has(b"", ""));
        assert!(label_has(b"COMMENT", ""));
    }

    // Source: the documented behaviour of this crate.
    #[test]
    fn lines_split_on_lf_and_crlf_and_count_from_one() {
        let mut lines = Lines::new(&b"one\r\ntwo\nthree\xff\n\nlast"[..]);
        assert_eq!(lines.number(), 0);
        let mut seen = Vec::new();
        while let Some(line) = lines.next_line().unwrap() {
            seen.push((line.number, line.bytes));
        }
        assert_eq!(
            seen,
            [
                (1, b"one".to_vec()),
                (2, b"two".to_vec()),
                (3, b"three\xff".to_vec()),
                (4, Vec::new()),
                (5, b"last".to_vec()),
            ]
        );
        assert_eq!(lines.number(), 5);
        assert!(lines.next_line().unwrap().is_none());
    }

    // Source: the documented behaviour of this crate. The reader gives 3 bytes a time, so a
    // line spans several reads.
    #[test]
    fn bounded_lines_keep_the_limit_and_tell_the_end() {
        let text = &b"abcd\r\nabcde\nabcdefghij\r\n\nabcd\r\r\nab"[..];
        let mut lines = Lines::new(std::io::BufReader::with_capacity(3, text));
        let mut buffer = Vec::new();
        let mut seen = Vec::new();
        while let Some(end) = lines.read_bounded(&mut buffer, 4).unwrap() {
            seen.push((lines.number(), end, buffer.clone()));
        }
        assert_eq!(
            seen,
            [
                (1, LineEnd::Newline, b"abcd".to_vec()),
                (2, LineEnd::TooLong, b"abcd".to_vec()),
                (3, LineEnd::TooLong, b"abcd".to_vec()),
                (4, LineEnd::Newline, Vec::new()),
                (5, LineEnd::TooLong, b"abcd".to_vec()),
                (6, LineEnd::EndOfFile, b"ab".to_vec()),
            ]
        );
    }

    fn version_line(text: &str) -> Line {
        Line {
            number: 7,
            bytes: format!("{text:<60}RINEX VERSION / TYPE").into_bytes(),
            ended: true,
        }
    }

    // Source: the RINEX standard (the version is in column 0, width 9, and the file type in
    // column 20) and the version limits of this crate: 2.00 to `last`, without the gap
    // between 2.99 and 3.00 (D9).
    #[test]
    fn version_line_gives_the_version_for_the_expected_type() {
        let line = version_line("     2.10           N: GPS NAV DATA");
        assert_eq!(
            parse_version_line_up_to(&line, b'N', LAST_VERSION).unwrap(),
            2.10
        );
        let line = version_line("     2.99           O");
        assert_eq!(
            parse_version_line_up_to(&line, b'O', LAST_VERSION).unwrap(),
            2.99
        );
    }

    // Source: the documented behaviour of this crate (errors of the version line). The
    // versions that do not parse, the blank version and the versions outside the limits are
    // known differences K7 and D9: RTKLIB-EX reads them; expected values follow the rule of
    // this reader.
    #[test]
    fn version_line_errors() {
        let line = version_line("     2.10           N: GPS NAV DATA");
        assert!(matches!(
            parse_version_line_up_to(&line, b'O', LAST_VERSION),
            Err(Error::WrongFileType { found: 'N' })
        ));
        let line = version_line("     3.04           N");
        assert!(matches!(
            parse_version_line_up_to(&line, b'N', LAST_VERSION),
            Err(Error::UnsupportedVersion { version }) if version == 3.04
        ));
        let line = version_line("     1.99           N");
        assert!(matches!(
            parse_version_line_up_to(&line, b'N', LAST_VERSION),
            Err(Error::UnsupportedVersion { .. })
        ));
        let line = version_line("     abc            N");
        assert!(matches!(
            parse_version_line_up_to(&line, b'N', LAST_VERSION),
            Err(Error::Header { line: 7, .. })
        ));
        // A blank version is an error, not 0.0.
        let line = version_line("                    N");
        assert!(matches!(
            parse_version_line_up_to(&line, b'N', LAST_VERSION),
            Err(Error::Header { line: 7, .. })
        ));
    }

    // The gap (D9): with `last` 3.05, 2.99 and 3.00 read and 2.995 is an error; the versions
    // above `last` and below 2.00 are errors too. Known difference D9: RTKLIB-EX reads such
    // versions; expected values follow the rule of this reader.
    #[test]
    fn version_line_gap_between_2_99_and_3_00_is_an_error() {
        let read = |text: &str| {
            let line = version_line(&format!("{text:>9}           N"));
            parse_version_line_up_to(&line, b'N', 3.05)
        };
        assert_eq!(read("2.99").unwrap(), 2.99);
        assert_eq!(read("3.00").unwrap(), 3.0);
        assert_eq!(read("3.05").unwrap(), 3.05);
        for text in ["2.995", "2.991", "3.051", "1.99"] {
            assert!(
                matches!(read(text), Err(Error::UnsupportedVersion { .. })),
                "{text}"
            );
        }
    }

    // Source: the RINEX standard (columns of the file type and the system letter) and the
    // documented behaviour of this crate for a short line.
    #[test]
    fn letters_of_the_version_line_are_blank_for_a_short_line() {
        let line = version_line("     3.04           N: GNSS NAV DATA    M: MIXED");
        assert_eq!(file_type_letter(&line.bytes), b'N');
        assert_eq!(system_letter(&line.bytes), b'M');
        assert_eq!(file_type_letter(b"short"), b' ');
        assert_eq!(system_letter(b"short"), b' ');
    }

    // Source: the documented behaviour of the satellite id of this library.
    #[test]
    fn satellite_id_is_read_with_the_c_rules_of_the_core() {
        assert_eq!(
            parse_satellite(b"E14"),
            Some(Satellite::new(rtklib2_core::sat::System::Galileo, 14).unwrap())
        );
        assert_eq!(parse_satellite(b"C57"), None);
        assert_eq!(parse_satellite(b"\xff\xfe\xfd"), None);
    }
}
