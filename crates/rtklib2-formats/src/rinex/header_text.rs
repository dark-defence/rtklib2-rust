// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Header lines of the RINEX observation writer; the navigation writer (RR-102) is to use
//! the same ones.
//!
//! One owner for lines with one C format: version and type line, `PGM / RUN BY / DATE`,
//! `COMMENT`, `END OF HEADER`. Obs header: `src/rinex.c:2299-2307`, `2354`. Nav header:
//! `src/rinex.c:2746-2769`, `2774`. Text goes into `core::fmt::Write`.
//!
//! Known difference KD-O1: width and cut of text field (`%-20.20s`) count chars; C counts
//! bytes. Same for ASCII.

use core::fmt::{self, Write};

use rtklib2_core::time::Time;

/// Width of the text part of a header line. C: `%-60.60s`, `src/rinex.c:2306`.
pub(crate) const CONTENT_WIDTH: usize = 60;

/// Width of a header label. C: `%-20s`, `src/rinex.c:2300`.
pub(crate) const LABEL_WIDTH: usize = 20;

/// Width of one of the three texts of the line `PGM / RUN BY / DATE`. C: `%-20.20s`,
/// `src/rinex.c:2301`.
const PROGRAM_FIELD_WIDTH: usize = 20;

/// Width of the blank between the version and the file type. C: `%-11s` of an empty
/// text, `src/rinex.c:2299`; the nav header has 11 blanks in the format,
/// `src/rinex.c:2746`.
const VERSION_BLANK_WIDTH: usize = 11;

/// Label of the version line. C: `src/rinex.c:2300`.
const LABEL_VERSION: &str = "RINEX VERSION / TYPE";

/// Label of the program line. C: `src/rinex.c:2302`.
const LABEL_PROGRAM: &str = "PGM / RUN BY / DATE";

/// Label of a comment line. C: `src/rinex.c:2306`.
pub(crate) const LABEL_COMMENT: &str = "COMMENT";

/// Label of the last header line. C: `src/rinex.c:2354`.
const LABEL_END: &str = "END OF HEADER";

/// Divisor of a RINEX version number (301 is 3.01). C: `opt->rnxver/100.0`,
/// `src/rinex.c:2299`.
const VERSION_DIVISOR: f64 = 100.0;

/// Text after the date of the line `PGM / RUN BY / DATE`. C: `" UTC"` in the format of
/// `timestr_rnx`, `src/rinex.c:184`.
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

/// Writes the label of a header line, padded to 20 chars, and the line end. C:
/// `%-20s\n`, `src/rinex.c:2300`.
pub(crate) fn write_label(out: &mut impl Write, label: &str) -> fmt::Result {
    writeln!(out, "{label:<LABEL_WIDTH$}")
}

/// Writes a header line: `content` cut and padded to 60 chars, then the label. C:
/// `%-60.60s%-20s\n`, `src/rinex.c:2306`.
pub(crate) fn write_content_line(out: &mut impl Write, content: &str, label: &str) -> fmt::Result {
    write_text_field(out, content, CONTENT_WIDTH)?;
    write_label(out, label)
}

/// Writes the line `RINEX VERSION / TYPE`: the version `%9.2f`, 11 blanks, `file_type`
/// and `system` of 20 chars each. C: `src/rinex.c:2299-2300` (obs), `2746-2747` and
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

/// Writes the line `PGM / RUN BY / DATE`. C: `src/rinex.c:2301-2302` (obs), `2763-2764`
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

/// Writes one `COMMENT` line for each comment that is not empty. C: `src/rinex.c:2304-2307`
/// (obs), `2766-2769` (nav). A comment is cut to 60 chars.
pub(crate) fn write_comment_lines(out: &mut impl Write, comments: &[String]) -> fmt::Result {
    for comment in comments.iter().filter(|comment| !comment.is_empty()) {
        write_content_line(out, comment, LABEL_COMMENT)?;
    }
    Ok(())
}

/// Writes the line `END OF HEADER`. C: `src/rinex.c:2354` (obs), `2774` (nav).
pub(crate) fn write_end_of_header(out: &mut impl Write) -> fmt::Result {
    write_content_line(out, "", LABEL_END)
}

/// The date text of the line `PGM / RUN BY / DATE`: `yyyymmdd hhmmss UTC`.
///
/// C: `timestr_rnx`, `src/rinex.c:177-186`. The seconds are whole (C sets `time.sec=0.0`,
/// line 182) and the calendar comes from `time2epoch`. The caller gives the UTC time of
/// its clock (C `timeget`); the library reads no clock. The text has 19 chars; the
/// writers pad it to 20.
///
/// Known difference K4: [`Time::to_calendar`] floors, C divides toward zero; they
/// differ only before 1970.
///
/// ```
/// use rtklib2_core::time::Time;
/// use rtklib2_formats::rinex::run_date_text;
///
/// let time = Time::from_calendar([2026.0, 12.0, 9.0, 11.0, 3.0, 22.7])?;
/// assert_eq!(run_date_text(time), "20261209 110322 UTC");
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
pub fn run_date_text(time: Time) -> String {
    // C: `time.sec=0.0`. Subtracting the fraction leaves whole seconds.
    let whole = time - time.frac();
    let ep = whole.to_calendar();
    format!(
        "{:04.0}{:02.0}{:02.0} {:02.0}{:02.0}{:02.0} {RUN_DATE_ZONE}",
        ep[0], ep[1], ep[2], ep[3], ep[4], ep[5]
    )
}
