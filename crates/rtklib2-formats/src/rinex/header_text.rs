// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Header lines of RINEX observation and navigation writers, and the version limits that
//! the writers and the type selection of the converter share.
//!
//! One owner for lines with one C format: version and type line, `PGM / RUN BY / DATE`,
//! `COMMENT`, `END OF HEADER`. Obs header: `src/rinex.c:2299-2307`, `2354`. Nav header:
//! `src/rinex.c:2746-2769`, `2774`. Text goes into `core::fmt::Write`.
//!
//! Known difference KD-O1: width and cut of text field (`%-20.20s`) count chars; C counts
//! bytes. Same for ASCII.

use core::fmt::{self, Write};

use rtklib2_core::time::Time;

use crate::Error;

/// Width of text part of header line. C: `%-60.60s`, `src/rinex.c:2306`.
pub(crate) const CONTENT_WIDTH: usize = 60;

/// Width of header label. C: `%-20s`, `src/rinex.c:2300`.
pub(crate) const LABEL_WIDTH: usize = 20;

/// Width of one of three texts of line `PGM / RUN BY / DATE`. C: `%-20.20s`,
/// `src/rinex.c:2301`.
const PROGRAM_FIELD_WIDTH: usize = 20;

/// Width of blank between version and file type. C: `%-11s` of empty text,
/// `src/rinex.c:2299`; nav header has 11 blanks in format, `src/rinex.c:2746`.
const VERSION_BLANK_WIDTH: usize = 11;

/// Label of version line. C: `src/rinex.c:2300`.
const LABEL_VERSION: &str = "RINEX VERSION / TYPE";

/// Label of program line. C: `src/rinex.c:2302`.
const LABEL_PROGRAM: &str = "PGM / RUN BY / DATE";

/// Label of comment line. C: `src/rinex.c:2306`.
pub(crate) const LABEL_COMMENT: &str = "COMMENT";

/// Label of last header line. C: `src/rinex.c:2354`.
const LABEL_END: &str = "END OF HEADER";

/// Divisor of RINEX version number (301 is 3.01). C: `opt->rnxver/100.0`,
/// `src/rinex.c:2299`.
const VERSION_DIVISOR: f64 = 100.0;

/// Last version of RINEX 2 layout. C: `rnxver<=299`, `src/rinex.c:2329`, `2745`, `2807`;
/// `src/convrnx.c:438`.
pub(crate) const VERSION_2_LAST: u16 = 299;

/// First version of RINEX 3 layout. C: `rnxver>=300`, `src/rinex.c:2311`, `2799`;
/// `src/convrnx.c:422`.
pub(crate) const VERSION_3_FIRST: u16 = 300;

/// Version 2.12: first with the type names of RINEX 2.12 and with Galileo navigation
/// data. C: `rnxver>=212`, `src/rinex.c:2407`, `2635`, `2799`; `src/convrnx.c:128`.
pub(crate) const VERSION_2_12: u16 = 212;

/// Error of a version that a writer or the converter does not take. Value as C prints it
/// (`opt->rnxver/100.0`, `src/rinex.c:2299`).
pub(crate) fn unsupported_version(version: u16) -> Error {
    Error::UnsupportedVersion {
        version: f64::from(version) / VERSION_DIVISOR,
    }
}

/// Versions that the writers take: 2.10 to 2.12 and 3.00 to 3.05.
const VERSIONS_2: core::ops::RangeInclusive<u16> = 210..=VERSION_2_12;

/// See [`VERSIONS_2`].
const VERSIONS_3: core::ops::RangeInclusive<u16> = VERSION_3_FIRST..=305;

/// Checks the version of a writer: 2.10 to 2.12 or 3.00 to 3.05, else
/// [`Error::UnsupportedVersion`]. C writes any number (KD-O2 of `write_obs`, KD-NW1 of
/// `write_nav`).
pub(crate) fn check_version(version: u16) -> Result<(), Error> {
    if VERSIONS_2.contains(&version) || VERSIONS_3.contains(&version) {
        Ok(())
    } else {
        Err(unsupported_version(version))
    }
}

/// Text after date of line `PGM / RUN BY / DATE`. C: `" UTC"` in format of `timestr_rnx`,
/// `src/rinex.c:184`.
const RUN_DATE_ZONE: &str = "UTC";

/// Writes `text` cut to `width` chars and padded with blanks to `width` chars. C:
/// `%-<width>.<width>s` (KD-O1).
pub(crate) fn write_text_field(out: &mut impl Write, text: &str, width: usize) -> fmt::Result {
    let mut count = 0;
    for ch in text.chars().take(width) {
        out.write_char(ch)?;
        count += 1;
    }
    write!(out, "{:blank$}", "", blank = width - count)
}

/// Writes label of header line, padded to 20 chars, and line end. C: `%-20s\n`,
/// `src/rinex.c:2300`.
pub(crate) fn write_label(out: &mut impl Write, label: &str) -> fmt::Result {
    writeln!(out, "{label:<LABEL_WIDTH$}")
}

/// Writes header line: `content` cut and padded to 60 chars, then label. C:
/// `%-60.60s%-20s\n`, `src/rinex.c:2306`.
pub(crate) fn write_content_line(out: &mut impl Write, content: &str, label: &str) -> fmt::Result {
    write_text_field(out, content, CONTENT_WIDTH)?;
    write_label(out, label)
}

/// Writes line `RINEX VERSION / TYPE`: version `%9.2f`, 11 blanks, `file_type` and
/// `system` of 20 chars each. C: `src/rinex.c:2299-2300` (obs), `2746-2747` and
/// `2760-2761` (nav). Version 301 gives `3.01`.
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

/// Writes line `PGM / RUN BY / DATE`. C: `src/rinex.c:2301-2302` (obs), `2763-2764`
/// (nav). Each text is cut to 20 chars.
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

/// Writes one `COMMENT` line for each comment that is not empty. C:
/// `src/rinex.c:2304-2307` (obs), `2766-2769` (nav). Comment is cut to 60 chars.
pub(crate) fn write_comment_lines(out: &mut impl Write, comments: &[String]) -> fmt::Result {
    for comment in comments.iter().filter(|comment| !comment.is_empty()) {
        write_content_line(out, comment, LABEL_COMMENT)?;
    }
    Ok(())
}

/// Writes line `END OF HEADER`. C: `src/rinex.c:2354` (obs), `2774` (nav).
pub(crate) fn write_end_of_header(out: &mut impl Write) -> fmt::Result {
    write_content_line(out, "", LABEL_END)
}

/// Date text of line `PGM / RUN BY / DATE`: `yyyymmdd hhmmss UTC`.
///
/// C: `timestr_rnx`, `src/rinex.c:177-186`. Seconds are whole (C sets `time.sec=0.0`,
/// line 182) and calendar comes from `time2epoch`. Caller gives UTC time of its clock (C
/// `timeget`); library reads no clock. Text has 19 chars; writers pad it to 20.
///
/// Known difference K4: [`Time::to_calendar`] floors, C divides toward zero; they differ
/// only before 1970.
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
    // C: `time.sec=0.0`. Subtracting fraction leaves whole seconds.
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
