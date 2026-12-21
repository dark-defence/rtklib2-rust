// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Header lines of RINEX observation and navigation writers, and the version limits that
//! the writers and the type selection of the converter share.
//!
//! One owner for the lines that both headers share: version and type line,
//! `PGM / RUN BY / DATE`, `COMMENT`, `END OF HEADER`. Text goes into `core::fmt::Write`.
//!
//! Known difference KD-O1: width and cut of a text field count chars; RTKLIB-EX counts
//! bytes. Same for ASCII.

use core::fmt::{self, Write};

use rtklib2_core::time::Time;

use crate::Error;

// Source of the constants down to `VERSION_3_FIRST`: the RINEX standard (header line
// format, header labels, version history).

/// Width of the text part of a header line.
pub(crate) const CONTENT_WIDTH: usize = 60;

/// Width of the header label.
pub(crate) const LABEL_WIDTH: usize = 20;

/// Width of one of the three texts of line `PGM / RUN BY / DATE`.
const PROGRAM_FIELD_WIDTH: usize = 20;

/// Width of the blank between version and file type.
const VERSION_BLANK_WIDTH: usize = 11;

/// Label of the version line.
const LABEL_VERSION: &str = "RINEX VERSION / TYPE";

/// Label of the program line.
const LABEL_PROGRAM: &str = "PGM / RUN BY / DATE";

/// Label of the comment line.
pub(crate) const LABEL_COMMENT: &str = "COMMENT";

/// Label of the last header line.
const LABEL_END: &str = "END OF HEADER";

/// Divisor of the RINEX version number (301 is 3.01).
const VERSION_DIVISOR: f64 = 100.0;

/// Last version of the RINEX 2 layout.
pub(crate) const VERSION_2_LAST: u16 = 299;

/// First version of the RINEX 3 layout.
pub(crate) const VERSION_3_FIRST: u16 = 300;

/// Version 2.12: first with the type names of RINEX 2.12 and with Galileo navigation
/// data.
pub(crate) const VERSION_2_12: u16 = 212;

/// Error of a version that a writer or the converter does not take. The value is the
/// version number divided by 100.
pub(crate) fn unsupported_version(version: u16) -> Error {
    Error::UnsupportedVersion {
        version: f64::from(version) / VERSION_DIVISOR,
    }
}

/// Versions that the writers take: 2.10 to 2.12 and 3.00 to 3.05 (limits of this crate).
const VERSIONS_2: core::ops::RangeInclusive<u16> = 210..=VERSION_2_12;

/// See [`VERSIONS_2`].
const VERSIONS_3: core::ops::RangeInclusive<u16> = VERSION_3_FIRST..=305;

/// Checks the version of a writer: 2.10 to 2.12 or 3.00 to 3.05, else
/// [`Error::UnsupportedVersion`]. RTKLIB-EX writes any number (KD-O2 of `write_obs`, KD-NW1
/// of `write_nav`).
pub(crate) fn check_version(version: u16) -> Result<(), Error> {
    if VERSIONS_2.contains(&version) || VERSIONS_3.contains(&version) {
        Ok(())
    } else {
        Err(unsupported_version(version))
    }
}

/// Text after the date of line `PGM / RUN BY / DATE` (RTKLIB-EX value).
const RUN_DATE_ZONE: &str = "UTC";

/// Writes `text` cut to `width` chars and padded with blanks to `width` chars (KD-O1).
pub(crate) fn write_text_field(out: &mut impl Write, text: &str, width: usize) -> fmt::Result {
    let mut count = 0;
    for ch in text.chars().take(width) {
        out.write_char(ch)?;
        count += 1;
    }
    write!(out, "{:blank$}", "", blank = width - count)
}

/// Writes the label of a header line, padded to 20 chars, and the line end.
pub(crate) fn write_label(out: &mut impl Write, label: &str) -> fmt::Result {
    writeln!(out, "{label:<LABEL_WIDTH$}")
}

/// Writes a header line: `content` cut and padded to 60 chars, then the label.
pub(crate) fn write_content_line(out: &mut impl Write, content: &str, label: &str) -> fmt::Result {
    write_text_field(out, content, CONTENT_WIDTH)?;
    write_label(out, label)
}

/// Writes line `RINEX VERSION / TYPE`: version of width 9 with 2 decimals, 11 blanks,
/// `file_type` and `system` of 20 chars each. Version 301 gives `3.01`.
pub(crate) fn write_version_line(
    out: &mut impl Write,
    version: u16,
    file_type: &str,
    system: &str,
) -> fmt::Result {
    write!(
        out,
        "{:9.2}{:VERSION_BLANK_WIDTH$}",
        f64::from(version) / VERSION_DIVISOR,
        ""
    )?;
    write_text_field(out, file_type, LABEL_WIDTH)?;
    write_text_field(out, system, LABEL_WIDTH)?;
    write_label(out, LABEL_VERSION)
}

/// Writes line `PGM / RUN BY / DATE`. Each text is cut to 20 chars.
pub(crate) fn write_program_line(
    out: &mut impl Write,
    program: &str,
    run_by: &str,
    date: &str,
) -> fmt::Result {
    write_text_field(out, program, PROGRAM_FIELD_WIDTH)?;
    write_text_field(out, run_by, PROGRAM_FIELD_WIDTH)?;
    write_text_field(out, date, PROGRAM_FIELD_WIDTH)?;
    write_label(out, LABEL_PROGRAM)
}

/// Writes one `COMMENT` line for each comment that is not empty. A comment is cut to 60
/// chars.
pub(crate) fn write_comment_lines(out: &mut impl Write, comments: &[String]) -> fmt::Result {
    for comment in comments.iter().filter(|comment| !comment.is_empty()) {
        write_content_line(out, comment, LABEL_COMMENT)?;
    }
    Ok(())
}

/// Writes line `END OF HEADER`.
pub(crate) fn write_end_of_header(out: &mut impl Write) -> fmt::Result {
    write_content_line(out, "", LABEL_END)
}

/// Date text of line `PGM / RUN BY / DATE`: `yyyymmdd hhmmss UTC`.
///
/// Seconds are whole. The caller gives the UTC time of its clock; the library reads no
/// clock. Text has 19 chars; writers pad it to 20.
///
/// Known difference K4: [`Time::to_calendar`] floors, RTKLIB-EX divides toward zero; they
/// differ only before 1970.
///
/// ```
/// use rtklib2_core::time::{CalendarFields, Time};
/// use rtklib2_formats::rinex::run_date_text;
///
/// let time = Time::from_calendar(CalendarFields::from_raw([2026.0, 12.0, 9.0, 11.0, 3.0, 22.7]))?;
/// assert_eq!(run_date_text(time), "20261209 110322 UTC");
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
pub fn run_date_text(time: Time) -> String {
    // Subtracting the fraction leaves whole seconds.
    let whole = time - time.frac();
    let ep = whole.to_calendar();
    format!(
        "{:04.0}{:02.0}{:02.0} {:02.0}{:02.0}{:02.0} {RUN_DATE_ZONE}",
        ep.year(),
        ep.month(),
        ep.day(),
        ep.hour(),
        ep.minute(),
        ep.second()
    )
}
