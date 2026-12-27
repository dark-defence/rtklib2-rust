// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The `.pos` solution file of RTKLIB.
//!
//! [`PosWriter`] writes the solution file of the RTKLIB-EX program `rnx2rtkp`.
//! [`PosWriter::new`] gives the file of a run with no option: latitude, longitude and
//! ellipsoidal height in degrees and metres (WGS84), the time as GPS week and time of
//! week with 3 decimals, a single space between the fields and the header on.
//! [`PosWriter::with_options`] takes [`PosOptions`] for the other forms:
//!
//! - `form`: option `out-solformat`, degrees (`llh`), XYZ (`xyz`) or east, north, up from
//!   a base station (`enu`).
//! - `angle_form`: option `out-degform`, degrees (`deg`) or degrees-minutes-seconds
//!   (`dms`).
//! - `time_system`: option `out-timesys`, GPS time, UTC or JST.
//! - `time_form`: option `out-timeform`, week and time of week (`tow`) or date and time
//!   (`hms`).
//! - `time_decimals`: option `out-timendec`, 0 to 20.
//! - `separator`: option `out-fieldsep`, a blank, a tab or any text.
//! - `base`: options `-r` and `-l`, the line `ref pos` and the origin of the baseline form.
//! - `option_lines`: option `out-outopt`, lines of the header as given;
//!   [`OptionSet::option_lines`](crate::options::OptionSet::option_lines) makes those of
//!   RTKLIB.
//! - `height`: option `out-height`, the height of the latitude, longitude and height
//!   columns: above the ellipsoid, or above the geoid of the built-in model.
//! - `velocity`: option `out-outvel`, nine velocity columns in the axes of the form.
//! - `max_deviation`: option `out-maxsolstd`, a limit of the standard deviation.
//!
//! - `form` also takes `nmea`, [`PosForm::Nmea`], with `nmea_interval` (option
//!   `out-nmeaintv1`) and `nmea_satellite_interval` (option `out-nmeaintv2`).
//!
//! The header can be left out (`out-outhead=off`).
//!
//! # NMEA sentences
//!
//! In [`PosForm::Nmea`] the writer writes no header. [`PosWriter::write`] writes the RMC,
//! GGA and GST sentences of a solution, [`PosWriter::write_satellites`] the GSA and GSV
//! sentences of its satellites, and [`PosWriter::write_mark`] the three sentences of a
//! time mark. The course of RMC below 1 m/s is that of the last faster solution of the
//! writer ([`PosWriter::course`]).
//!
//! Known difference KD-NM3: RTKLIB-EX applies the interval of the sentences to time marks
//! too, so a mark whose time is no multiple of it gets no sentence and no other line. The
//! writer writes the sentences of every time mark that has a position. The interval holds
//! for the other solutions; an interval below 0 gives no sentences at all, as in RTKLIB-EX.
//!
//! The header comes first, then the legend of two lines, then one line for each
//! solution. A file of time marks has the same header, and [`PosWriter::write_mark`]
//! writes its lines. The number formats follow the `printf` rule of C11 (7.21.6.1): the value
//! is rounded to the printed decimals from its exact value, half to even; Rust float
//! formatting does the same. A negative value that rounds to zero keeps its sign in
//! both (`-0.0000`).
//!
//! # Line ends
//!
//! The header lines end with LF (`\n`). The option lines, the two legend lines and every
//! solution line end with CR LF (`\r\n`). The writer writes exactly these bytes on every
//! host.
//!
//! # Known difference K10
//!
//! C stores the covariance of a solution in single precision. The writer prints the
//! roots of the `f64` covariance, so a standard deviation can differ from the C file
//! in its last digit (one print step, 0.0001 m). A covariance that prints as zero keeps its
//! sign, and this sign can differ from the C file (`-0.0000` against `0.0000`). It happens
//! in the mode `fixed`, where the covariances of the position are very small.
//!
//! # Names that RTKLIB-EX writes as they are
//!
//! In the degrees-minutes-seconds form the sixth deviation column is named `sdue(m)`
//! although it holds the up-north value. The height of the line `ref pos` is above the
//! ellipsoid in every form, also with [`PosHeight::Geodetic`].
//!
//! # Forms
//!
//! XYZ, with the date and time form:
//!
//! ```
//! use rtklib2_formats::pos::{PosForm, PosOptions, PosTimeForm, PosWriter};
//!
//! let mut options = PosOptions::default();
//! options.form = PosForm::Ecef;
//! options.time_form = PosTimeForm::Calendar;
//! let writer = PosWriter::with_options(Vec::new(), None, &options)?;
//! let text = String::from_utf8(writer.into_inner()).unwrap();
//! assert!(text.starts_with("%  GPST                  "));
//! assert!(text.contains(" x-ecef(m) "));
//! # Ok::<(), rtklib2_formats::Error>(())
//! ```
//!
//! East, north and up from a base station, in UTC:
//!
//! ```
//! use rtklib2_core::coord::EcefPosition;
//! use rtklib2_formats::pos::{PosForm, PosOptions, PosTimeSystem, PosWriter};
//!
//! let mut options = PosOptions::default();
//! options.form = PosForm::Baseline;
//! options.time_system = PosTimeSystem::Utc;
//! options.base = Some(EcefPosition::from_raw([-3_978_242.4, 3_382_841.2, 3_649_902.8]));
//! let writer = PosWriter::with_options(Vec::new(), None, &options)?;
//! let text = String::from_utf8(writer.into_inner()).unwrap();
//! assert!(text.starts_with("% ref pos   :  35."));
//! assert!(text.contains("e-baseline(m)"));
//! # Ok::<(), rtklib2_formats::Error>(())
//! ```
//!
//! Degrees-minutes-seconds with a comma between the fields:
//!
//! ```
//! use rtklib2_formats::pos::{PosAngleForm, PosOptions, PosWriter};
//!
//! let mut options = PosOptions::default();
//! options.angle_form = PosAngleForm::DegreesMinutesSeconds;
//! options.separator = ",".to_string();
//! let writer = PosWriter::with_options(Vec::new(), None, &options)?;
//! let text = String::from_utf8(writer.into_inner()).unwrap();
//! assert!(text.contains("latitude(d'\""));
//! # Ok::<(), rtklib2_formats::Error>(())
//! ```
//!
//! # Values that C prints differently
//!
//! - KD-PS13: a time of week exactly half a print step before the week end. RTKLIB-EX
//!   prints `604800` with the old week; this is possible only with 0 decimals. The
//!   writer prints 0 of the next week.
//! - KD-PS14: a separator of more than 16 characters. RTKLIB-EX cuts it between the week
//!   and the time of week, and with 20 decimals and a separator of 9 or more characters
//!   it writes past the end of its text buffer. The writer writes the whole separator.
//! - KD-PS15: east, north, up with no base station. RTKLIB-EX writes the header and no
//!   solution line, with no message. The writer gives an error and writes nothing.
//! - KD-PS16: east, north, up with the velocity. RTKLIB-EX names the nine velocity
//!   columns and writes no numbers in any line. The writer writes them: velocity east,
//!   north, up in the local frame of the base station, then their deviations.
//! - KD-PS2: a value that is NaN. The writer prints `NaN`; RTKLIB-EX prints the text of
//!   the C library, in lower case (`nan`, or `-nan` on some systems). A standard
//!   deviation on the diagonal is never NaN: it is 0.0 for a NaN. The three signed roots
//!   and the other values can be NaN.
//! - A value that is infinite: both print `inf` or `-inf`.
//! - A value that is wider than its column: both print all digits and the line gets
//!   longer; nothing is cut and no value is clamped. C writes into a buffer of 32768
//!   bytes and the writer builds a `String`, so the writer has no limit of the line
//!   length.
//! - A time before the GPS start: the writer prints the week of [`Time::to_gps_week`],
//!   which uses floor division (a negative week and a time of week in `0..604800`, known
//!   difference K4). C divides toward zero: for a time less than one week before the GPS
//!   start it prints week 0 with a negative time of week (the whole seconds are negative
//!   and the fraction of the second, below 1, is added after them, so the sum stays below
//!   0), for an earlier time a negative week with a time of week from -604800 (not
//!   included) to below 1.
//! - A time whose week does not fit `i32` (known difference K12): [`Time::to_gps_week`]
//!   stops the week at `i32::MIN` or `i32::MAX`, and the time of week still comes from
//!   the whole number of seconds, so the pair is not a valid week and time of week. The
//!   writer prints these two numbers. C casts the week to a 32-bit integer, which is
//!   implementation-defined for such a value (C11 6.3.1.3 paragraph 3).
//! - An empty program text (known difference K12): the writer prints it as it is, the
//!   line `% program   : `. C prints `RTKLIB ver.<version> <patch level>` then;
//!   `rnx2rtkp` always sets the text, so this case does not occur in C runs.
//! - The week rollover (see below) at the largest `i32` week (known difference K12)
//!   prints the week as a number one above it; C overflows a 32-bit integer there, which
//!   is undefined.
//! - The date and time text of the lines `obs start` and `obs end` and of the solution
//!   lines in the date and time form: where C prints second `60`, the writer prints second
//!   `00` of the next minute. Known difference KD-TX1 of [`Time::to_calendar_for_text`].
//! - Known difference KD-PS1: the time of week of the lines `obs start` and `obs end`
//!   never prints as `604800.0`. A time of week that would print so prints as `0.0` of
//!   the next week, the rule of the solution lines (here with 1 decimal). C prints
//!   these two values with no such rule: a time in the last 0.05 s of a GPS week
//!   prints `604800.0` with the old week, while the date text of the same line already
//!   shows the next day.
//!
//! ```
//! use rtklib2_core::coord::EcefPosition;
//! use rtklib2_core::spp::{Solution, SolutionStatus};
//! use rtklib2_core::time::Time;
//! use rtklib2_formats::pos::{PosHeader, PosWriter};
//!
//! let first = Time::from_gps_week(1316, 518400.0)?;
//! let last = Time::from_gps_week(1316, 521970.0)?;
//! let header = PosHeader {
//!     program: "my program".to_string(),
//!     inputs: vec!["rover.obs".to_string(), "nav.nav".to_string()],
//!     first_epoch: first,
//!     last_epoch: last,
//! };
//! let mut writer = PosWriter::new(Vec::new(), &header)?;
//! let solution = Solution {
//!     time: first,
//!     position: EcefPosition::from_raw([-3_960_000.0, 3_350_000.0, 3_700_000.0]),
//!     covariance: [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 4.0]],
//!     clock_bias: 0.0,
//!     time_offsets: Vec::new(),
//!     status: SolutionStatus::Single,
//!     satellites: 7,
//!     age: None,
//!     ratio: None,
//!     raim_excluded: None,
//!     velocity: None,
//! };
//! writer.write(&solution)?;
//! let text = String::from_utf8(writer.into_inner()).unwrap();
//! assert!(text.starts_with("% program   : my program\n"));
//! assert!(text.contains("\n1316 518400.000 "));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Reading
//!
//! [`PosReader`] reads a solution file record by record, so the memory does not grow with
//! the file. A record holds the values in the form of the file: latitude, longitude and
//! height in degrees, XYZ, or east, north and up from a base station, with the velocity
//! columns when the line has them. Latitude and longitude become radians. The time of a
//! record is GPS time.
//!
//! The reader reads these forms: latitude and longitude in degrees or in degrees, minutes
//! and seconds; XYZ; east, north and up; week and time of week or date and time of day;
//! the time labels GPST, UTC and JST; blanks, a tab or another text between the fields;
//! heights above the geoid; GSI daily coordinate files (from a line that starts with
//! `+SITE/INF`; the time of a line minus 12 hours is taken as GPS time and the quality
//! number is 1). NMEA sentences and solution status lines give an error.
//!
//! - A column line (it names the position columns) sets the form, the separator and the
//!   time label of all lines after it, until the next column line. A base station line and
//!   the legend line belong to the next column line.
//! - Without a column line the lines are read as latitude, longitude and height in degrees
//!   and GPS time; the reader gives one error for this.
//! - Each line that cannot be read gives one error with its line number, and the next call
//!   reads on. A last line with no line end is an error: the file can be cut inside a
//!   number. A line of more than 4096 bytes is an error; a comment line of that length is
//!   one only when it is a column line or a base station line. `collect` into a `Result`
//!   stops at the first error; `filter_map` skips the bad lines.
//! - A line may end after the position or after any group of fields. The fields after the
//!   last known one are not read.
//! - [`PosRecord::to_solution`] turns a record into ECEF. It adds the vector of a baseline
//!   line to the base station. The reader of RTKLIB-EX keeps east, north and up.
//!
//! ```
//! use rtklib2_formats::pos::{PosPosition, PosReader};
//!
//! let text = "%  GPST  x-ecef(m)  y-ecef(m)  z-ecef(m)   Q  ns\r\n\
//!             1316 518400.000  -3976219.9514   3382373.1614   3652513.4082   2   7\r\n";
//! for record in PosReader::new(text.as_bytes())? {
//!     let record = record?;
//!     assert_eq!(record.quality, Some(2));
//!     assert!(matches!(record.position, PosPosition::Ecef(_)));
//! }
//! # Ok::<(), rtklib2_formats::Error>(())
//! ```
//!
//! [`PosReader::open`] reads a file by its path.
//!
//! # Known differences of the reader
//!
//! RTKLIB-EX writes files that its own reader reads wrong. The reader gives the value that
//! the file says:
//!
//! - KD-PS3: time in week form with the label UTC or JST. RTKLIB-EX takes it as GPS time,
//!   which moves each time by the leap seconds and, for JST, by 9 hours. rtklib2 turns it
//!   into GPS time.
//! - KD-PS4: velocity of an XYZ line. RTKLIB-EX drops the last three of its deviation
//!   fields when the line ends with them, so these covariances are 0. rtklib2 reads them.
//!   The same holds for the roots of the position covariances of a line in degrees that
//!   ends with them, and RTKLIB-EX then takes the first two of them as age and ratio; a
//!   file of RTKLIB-EX has age and ratio after them.
//! - KD-PS5: a separator after columns of degrees, minutes and seconds. RTKLIB-EX reads it
//!   one byte too far. In a comma-separated file of `rnx2rtkp` a blank stands there, so it
//!   splits the lines at blanks. It then reads wrong fields: the position is wrong, or the
//!   line is left out, with no message. rtklib2 reads the separator from its place.
//! - KD-PS6: an angle of `-0` degrees with minutes or seconds. RTKLIB-EX takes it as
//!   positive, so the point is on the wrong side of the equator or of the meridian.
//!   rtklib2 takes it as south or west.
//! - KD-PS7: the base station of a baseline file in degrees, minutes and seconds.
//!   RTKLIB-EX reads its first three numbers as degrees and height, so the base station is
//!   at another place. rtklib2 reads the seven numbers.
//! - KD-PS8: a file with a tab between the fields. RTKLIB-EX gives no line of it. rtklib2
//!   reads the lines.
//! - KD-PS9: heights above the geoid. RTKLIB-EX takes them as ellipsoidal heights, so the
//!   height is wrong by the height of the geoid. rtklib2 gives them as their own kind of
//!   position, [`PosPosition::AboveGeoid`], when the legend line names them. A file that
//!   `rnx2rtkp` writes with the header off has no legend line and does not say which
//!   heights it has: both readers take them as ellipsoidal heights.
//!
//! Other differences:
//!
//! - KD-PS10: RTKLIB-EX takes the form of the lines from the first 100 lines of the file
//!   and the time label from any header line that holds its word. rtklib2 takes both from
//!   each column line, wherever it stands, and the base station line and the legend belong
//!   to the next column line.
//! - KD-PS11: a line that cannot be read. RTKLIB-EX gives no message: it drops the line
//!   or gives wrong values. It reads the leading number of a field such as `12ab`, takes
//!   a field with no number as 0, moves all later fields for an empty field between two
//!   separators, and drops a last line with no line end. The events file of `rnx2rtkp`
//!   can hold lines that end with `Q=0, Time mark is not valid`: in the default form
//!   RTKLIB-EX reads such a line as latitude, longitude and height 0 with quality 0.
//!   rtklib2 gives one error for each such line, also one for data lines that have no
//!   column line.
//! - KD-PS12: RTKLIB-EX keeps the covariances, the age and the ratio in single precision,
//!   sets a quality number above 7 to 0 and keeps the number of satellites in 8 bits.
//!   rtklib2 keeps `f64` values and both numbers as the file has them.

mod columns;
#[cfg(test)]
mod nmea_tests;
mod options;
mod read;

pub use options::{PosAngleForm, PosForm, PosHeight, PosOptions, PosTimeForm, PosTimeSystem};
pub use read::{PosDeviations, PosPosition, PosReader, PosRecord, PosVelocity};

use crate::Error;
use crate::convert::screen::screent;
use crate::nmea::{GgaFix, NmeaSatellite, RmcWriter, gga, gsa, gst, gsv};
use rtklib2_core::coord::{EcefPosition, covariance_roots};
use rtklib2_core::post::MarkSolution;
use rtklib2_core::spp::Solution;
use rtklib2_core::time::Time;
use std::io::Write;

/// Comment mark of a header line.
/// RTKLIB-EX value.
const COMMENT: &str = "%";

/// Line end of the header lines.
/// RTKLIB-EX value.
const HEADER_LINE_END: &str = "\n";

/// Line end of the legend lines and of the solution lines.
/// RTKLIB-EX value.
const SOLUTION_LINE_END: &str = "\r\n";

/// The field separator of an empty [`PosOptions::separator`]: a single space.
/// RTKLIB-EX value.
const SEPARATOR: &str = " ";

/// The separator text that stands for a tab: a backslash and `t`.
/// RTKLIB-EX value.
const TAB_WORD: &str = "\\t";

/// The blanks of the line of a time mark that has no position: between week and time of
/// week, and before [`NOT_VALID_MARK`].
///
/// RTKLIB-EX value.
const MARK_GAP: &str = "   ";

/// The words of the line of a time mark that has no position.
/// RTKLIB-EX value.
const NOT_VALID_MARK: &str = "Q=0, Time mark is not valid";

/// Most decimals of the seconds of a solution line.
/// RTKLIB-EX value.
const MAX_TIME_DECIMALS: usize = 20;

/// Japan Standard Time minus UTC (s): 9 hours.
const JST_MINUS_UTC_S: f64 = 9.0 * 3600.0;

/// Number of decimals of the times of the lines `obs start` and `obs end`.
/// RTKLIB-EX value.
const HEADER_TIME_DECIMALS: usize = 1;

/// Width of the week in the header (zero filled).
/// RTKLIB-EX value.
const HEADER_WEEK_WIDTH: usize = 4;

/// Width and decimals of the time of week in the header.
/// RTKLIB-EX value.
const HEADER_TOW_WIDTH: usize = 8;
const HEADER_TOW_DECIMALS: usize = 1;
/// The label of the program line.
/// RTKLIB-EX value.
const PROGRAM_LABEL: &str = "program   :";

/// The label of an input file line.
/// RTKLIB-EX value.
const INPUT_LABEL: &str = "inp file  :";

/// The label of the line of the first observation.
/// RTKLIB-EX value.
const OBS_START_LABEL: &str = "obs start :";

/// The label of the line of the last observation.
/// RTKLIB-EX value.
const OBS_END_LABEL: &str = "obs end   :";

/// The first legend line after `% (` and the word of the position form: the legends of
/// the quality flag and of the number of satellites.
///
/// RTKLIB-EX value.
const LEGEND_FLAGS: &str = ",Q=1:fix,2:float,3:sbas,4:dgps,5:single,6:ppp,ns=# of satellites)";

/// The label of the base station line.
/// RTKLIB-EX value.
const BASE_LABEL: &str = "ref pos   :";

/// Why a baseline form has no base station to start from.
const REASON_NO_BASE: &str = "the baseline form needs a base station position";

/// Width of the week of a solution line.
/// RTKLIB-EX value.
const WEEK_WIDTH: usize = 4;

/// Width of the time of week without its decimals and point: 6 digits.
/// RTKLIB-EX value.
const TOW_DIGITS: usize = 6;

/// Width of the column name of the time, without the decimals of the seconds and the
/// point before them: of the week form and of the date and time form.
/// RTKLIB-EX value.
const WEEK_LABEL_WIDTH: usize = 8;
const CALENDAR_LABEL_WIDTH: usize = 16;

/// Seconds of a week.
const SECS_PER_WEEK: f64 = 86400.0 * 7.0;

/// The values of the header of a `.pos` file.
///
/// The texts are written as given. The first and the last epoch are the times of the
/// first and the last observation epoch of the rover, also epochs without a solution.
#[derive(Clone, Debug, PartialEq)]
pub struct PosHeader {
    /// The program name of the line `% program   :`. An empty text is printed as it
    /// is; C prints `RTKLIB ver.<version> <patch level>` then, and `rnx2rtkp` always
    /// sets the text. Known difference K12.
    pub program: String,
    /// The input files, one line `% inp file  :` each, in this order and as given.
    pub inputs: Vec<String>,
    /// Time of the first observation epoch in GPST (line `% obs start :`).
    pub first_epoch: Time,
    /// Time of the last observation epoch in GPST (line `% obs end   :`).
    pub last_epoch: Time,
}

/// Writes solutions as lines of a `.pos` file, one line for each call of
/// [`PosWriter::write`].
///
/// See the [module](self) documentation for the format.
#[derive(Debug)]
pub struct PosWriter<W: Write> {
    out: W,
    options: PosOptions,
    /// The RMC sentences of [`PosForm::Nmea`]; holds the course.
    rmc: RmcWriter,
}

impl<W: Write> PosWriter<W> {
    /// A writer with the default [`PosOptions`]: writes the header and the legend of the
    /// file to `out`. It is [`PosWriter::with_options`] with a header.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when `out` cannot be written.
    pub fn new(out: W, header: &PosHeader) -> Result<PosWriter<W>, Error> {
        PosWriter::with_options(out, Some(header), &PosOptions::default())
    }

    /// Writes the lines before the solutions to `out` and returns the writer.
    ///
    /// In [`PosForm::Nmea`] nothing is written.
    ///
    /// With a header: the program, input and observation time lines, the legend and the
    /// column line. With `None` (option `out-outhead=off`) no header lines; the column
    /// line stays, readers of the file need it. The option lines and the base station
    /// line are written in both cases, when the options have them. The header lines end
    /// with LF; the option lines, the legend and the column line with CR LF. The lines
    /// `obs start` and `obs end`: known difference KD-PS1, module doc.
    ///
    /// # Errors
    ///
    /// [`Error::PosOptions`] when the form is [`PosForm::Baseline`] and
    /// [`PosOptions::base`] is missing, all zero or not finite (known difference
    /// KD-PS15); nothing is written. [`Error::Io`] when `out` cannot be written.
    pub fn with_options(
        out: W,
        header: Option<&PosHeader>,
        options: &PosOptions,
    ) -> Result<PosWriter<W>, Error> {
        let usable = |base: EcefPosition| {
            let values = base.into_array();
            values.iter().all(|v| v.is_finite()) && values != [0.0; 3]
        };
        if options.form == PosForm::Baseline && !options.base.is_some_and(usable) {
            return Err(Error::PosOptions {
                reason: REASON_NO_BASE,
            });
        }
        let mut writer = PosWriter {
            out,
            options: options.clone(),
            rmc: RmcWriter::new(),
        };
        if options.form == PosForm::Nmea {
            return Ok(writer);
        }
        let mut text = String::new();
        if let Some(header) = header {
            text.push_str(&header_text(header, writer.options.time_system));
        }
        for line in &options.option_lines {
            text.push_str(&format!("{COMMENT} {line}{SOLUTION_LINE_END}"));
        }
        if let Some(base) = &options.base {
            text.push_str(&base_line(base, options));
        }
        if header.is_some() || !options.option_lines.is_empty() {
            text.push_str(&format!("{COMMENT}{HEADER_LINE_END}"));
        }
        if !text.is_empty() {
            writer.out.write_all(text.as_bytes())?;
        }
        let legend = legend_text(header.is_some(), &writer.options);
        writer.out.write_all(legend.as_bytes())?;
        Ok(writer)
    }

    /// Writes one solution line, or none when [`PosWriter::leaves_out`] says so.
    ///
    /// The time, the position and the velocity are written as [`PosOptions`] says. In the
    /// week form a time of week that is half a print step or less before the week end goes
    /// to the next week, with time of week 0 (known difference KD-PS13).
    ///
    /// Latitude and longitude come from
    /// [`ecef_to_geodetic`](rtklib2_core::coord::ecef_to_geodetic), with the deviations of
    /// [`Solution::enu_deviations`] in the order `sdn`, `sde`, `sdu`, `sdne`, `sdeu`,
    /// `sdun`. XYZ has the deviations x, y, z, xy, yz, zx. A baseline has east, north, up,
    /// east-north, north-up, up-east, in the local frame of the base station. A missing age
    /// or ratio is printed as 0 (the value of a single point solution). The velocity
    /// columns follow the ratio: north, east, up of the solution position, x, y, z, or
    /// east, north, up of the base station (known difference KD-PS16), then six deviations
    /// in the order of those of the position.
    ///
    /// In [`PosForm::Nmea`] the solution gives the sentences RMC, GGA and GST in place of a
    /// line.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the output cannot be written. A value that is NaN, infinite or
    /// wider than its column is written as the module documentation says; it is never
    /// an error.
    pub fn write(&mut self, solution: &Solution) -> Result<(), Error> {
        if self.leaves_out(solution) {
            return Ok(());
        }
        let text = self.text_of(solution);
        self.out.write_all(text.as_bytes())?;
        Ok(())
    }

    /// Whether [`PosWriter::write`] writes nothing for `solution`: its deviation is above
    /// [`PosOptions::max_deviation`], or, in [`PosForm::Nmea`], its time is not one of
    /// [`PosOptions::nmea_interval`].
    pub fn leaves_out(&self, solution: &Solution) -> bool {
        above_limit(solution, self.options.max_deviation)
            || (self.options.form == PosForm::Nmea
                && outside_interval(solution.time, self.options.nmea_interval))
    }

    /// The line of `solution`, or its three sentences.
    fn text_of(&mut self, solution: &Solution) -> String {
        if self.options.form != PosForm::Nmea {
            return solution_text(solution, &self.options);
        }
        let mut text = self.rmc.sentence(solution);
        text.push_str(&gga(&GgaFix::from_solution(solution)));
        text.push_str(&gst(solution));
        text
    }

    /// Writes the GSA and GSV sentences of the satellites of `solution` ([`gsa`], [`gsv`]).
    /// Writes nothing in the other forms, for a solution above
    /// [`PosOptions::max_deviation`], and at a time that is not one of
    /// [`PosOptions::nmea_satellite_interval`].
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the output cannot be written.
    ///
    /// ```
    /// use rtklib2_core::coord::EcefPosition;
    /// use rtklib2_core::sat::{Satellite, System};
    /// use rtklib2_core::spp::{Solution, SolutionStatus};
    /// use rtklib2_core::time::Time;
    /// use rtklib2_formats::nmea::NmeaSatellite;
    /// use rtklib2_formats::pos::{PosForm, PosOptions, PosWriter};
    ///
    /// let mut options = PosOptions::default();
    /// options.form = PosForm::Nmea;
    /// let mut writer = PosWriter::with_options(Vec::new(), None, &options)?;
    /// let solution = Solution {
    ///     time: Time::from_gps_week(2000, 100.0)?,
    ///     position: EcefPosition::from_raw([6_378_137.0, 0.0, 0.0]),
    ///     covariance: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    ///     clock_bias: 0.0,
    ///     time_offsets: Vec::new(),
    ///     status: SolutionStatus::Single,
    ///     satellites: 7,
    ///     age: None,
    ///     ratio: None,
    ///     raim_excluded: None,
    ///     velocity: None,
    /// };
    /// let gps = Satellite::new(System::Gps, 5).expect("a GPS satellite");
    /// let satellite = NmeaSatellite::new(gps, Some(1.0), Some(0.5), Some(44.0), true);
    /// writer.write(&solution)?;
    /// writer.write_satellites(&solution, &[satellite])?;
    /// let text = String::from_utf8(writer.into_inner())?;
    /// let kinds: Vec<&str> = text.lines().map(|line| &line[..6]).collect();
    /// assert_eq!(kinds, ["$GPRMC", "$GPGGA", "$GPGST", "$GPGSA", "$GPGSV"]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn write_satellites(
        &mut self,
        solution: &Solution,
        satellites: &[NmeaSatellite],
    ) -> Result<(), Error> {
        if self.options.form != PosForm::Nmea
            || above_limit(solution, self.options.max_deviation)
            || outside_interval(solution.time, self.options.nmea_satellite_interval)
        {
            return Ok(());
        }
        // A solution has a position, so GSA says that there is one.
        let mut text = gsa(true, satellites);
        text.push_str(&gsv(satellites));
        self.out.write_all(text.as_bytes())?;
        Ok(())
    }

    /// The course that a RMC sentence below 1 m/s prints (deg), see [`RmcWriter::course`].
    pub fn course(&self) -> f64 {
        self.rmc.course()
    }

    /// Sets the course of [`PosWriter::course`], for example to that of another writer of
    /// the same output.
    pub fn set_course(&mut self, degrees: f64) {
        self.rmc = RmcWriter::with_course(degrees);
    }

    /// Writes the line of one time mark of a run: the line that [`PosWriter::write`] writes
    /// for its solution. A mark with no solution, and one whose solution is above
    /// [`PosOptions::max_deviation`], gives the time of the mark and the words
    /// `Q=0, Time mark is not valid`, so no mark is lost.
    ///
    /// The time of that line has the form, the time system and the decimals of the other
    /// lines. Its separators are three blanks, also with another
    /// [`PosOptions::separator`], and it ends with LF.
    ///
    /// In [`PosForm::Nmea`] a mark with a position gives its sentences RMC, GGA and GST also
    /// at a time that is not one of a positive [`PosOptions::nmea_interval`] (known
    /// difference KD-NM3); an interval below 0 gives no sentences. The sentences of a mark
    /// use the course of the writer and do not change it. The line of a mark without
    /// position is the same as in the other forms.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the output cannot be written.
    ///
    /// ```
    /// use core::ops::ControlFlow;
    /// use rtklib2_core::ephemeris::Navigation;
    /// use rtklib2_core::obs::TimeMark;
    /// use rtklib2_core::post::{PostInput, PostOptions, process};
    /// use rtklib2_core::spp::SppOptions;
    /// use rtklib2_core::time::Time;
    /// use rtklib2_formats::pos::{PosOptions, PosWriter};
    ///
    /// // A run with no epoch has no position for its mark.
    /// let navigation = Navigation::new(Vec::new(), None);
    /// let time = Time::from_gps_week(1481, 107_988.5)?;
    /// let marks = [TimeMark { time, epoch: 0 }];
    /// let mut input = PostInput::single(&[], &navigation);
    /// input.marks = &marks;
    /// let options = PostOptions::single(SppOptions::default());
    /// let result = process(&input, &options, &mut |_| ControlFlow::Continue(()))?;
    /// let mut writer = PosWriter::with_options(Vec::new(), None, &PosOptions::default())?;
    /// writer.write_mark(&result.marks[0])?;
    /// let text = String::from_utf8(writer.into_inner())?;
    /// assert!(text.ends_with("\n1481   107988.500   Q=0, Time mark is not valid\n"));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn write_mark(&mut self, mark: &MarkSolution) -> Result<(), Error> {
        let limit = self.options.max_deviation;
        match &mark.solution {
            Some(solution) if !above_limit(solution, limit) => {
                if self.options.form == PosForm::Nmea && self.options.nmea_interval < 0.0 {
                    return Ok(());
                }
                let course = self.course();
                let text = self.text_of(solution);
                self.set_course(course);
                self.out.write_all(text.as_bytes())?;
                Ok(())
            }
            _ => {
                let time = time_text(mark.time, &self.options, MARK_GAP);
                let line = format!("{time}{MARK_GAP}{NOT_VALID_MARK}{HEADER_LINE_END}");
                self.out.write_all(line.as_bytes())?;
                Ok(())
            }
        }
    }

    /// Returns the output.
    pub fn into_inner(self) -> W {
        self.out
    }
}

/// The header lines `program`, `inp file`, `obs start` and `obs end` (LF line ends).
fn header_text(header: &PosHeader, system: PosTimeSystem) -> String {
    let mut text = format!(
        "{COMMENT} {PROGRAM_LABEL} {}{HEADER_LINE_END}",
        header.program
    );
    for input in &header.inputs {
        text.push_str(&format!("{COMMENT} {INPUT_LABEL} {input}{HEADER_LINE_END}"));
    }
    text.push_str(&time_line(OBS_START_LABEL, header.first_epoch, system));
    text.push_str(&time_line(OBS_END_LABEL, header.last_epoch, system));
    text
}

/// The time `time` (GPST) in the time system `system`, and the name of the system.
fn in_system(time: Time, system: PosTimeSystem) -> (Time, &'static str) {
    match system {
        PosTimeSystem::Gps => (time, "GPST"),
        PosTimeSystem::Utc => (time.gps_to_utc(), "UTC"),
        PosTimeSystem::Jst => (time.gps_to_utc() + JST_MINUS_UTC_S, "JST"),
    }
}

/// Week and time of week of a time as text with `decimals` decimals. A time of week that
/// is half a print step or less before the week end becomes week + 1 and 0.0 (known
/// difference KD-PS13). The week is `i64` so that the rollover cannot overflow.
pub(crate) fn week_for_text(time: Time, decimals: usize) -> (i64, f64) {
    let (week, tow) = time.to_gps_week();
    let half_step = 0.5 / 10_f64.powi(decimals as i32);
    if SECS_PER_WEEK - tow <= half_step {
        (i64::from(week) + 1, 0.0)
    } else {
        (i64::from(week), tow)
    }
}

/// One line `obs start` or `obs end`: the date in the time system `system`, then the GPS
/// week and the time of week. Known difference KD-PS1 (module doc): the week carry of
/// the solution lines.
fn time_line(label: &str, time: Time, system: PosTimeSystem) -> String {
    let (week, tow) = week_for_text(time, HEADER_TOW_DECIMALS);
    let (shown, name) = in_system(time, system);
    format!(
        "{COMMENT} {label} {} {name} (week{week:0week_width$} {tow:tow_width$.tow_decimals$}s){HEADER_LINE_END}",
        shown.format(HEADER_TIME_DECIMALS),
        week_width = HEADER_WEEK_WIDTH,
        tow_width = HEADER_TOW_WIDTH,
        tow_decimals = HEADER_TOW_DECIMALS,
    )
}

/// The text between two fields for [`PosOptions::separator`].
fn separator_of(text: &str) -> &str {
    match text {
        "" => SEPARATOR,
        TAB_WORD => "\t",
        text => text,
    }
}

/// The time of a solution line. `gap` stands between the week and the time of week.
fn time_text(time: Time, options: &PosOptions, gap: &str) -> String {
    let decimals = options.time_decimals.min(MAX_TIME_DECIMALS);
    let (time, _) = in_system(time, options.time_system);
    match options.time_form {
        PosTimeForm::Calendar => time.format(decimals),
        PosTimeForm::Week => {
            let (week, tow) = week_for_text(time, decimals);
            let width = if decimals == 0 {
                TOW_DIGITS
            } else {
                TOW_DIGITS + decimals + 1
            };
            format!("{week:WEEK_WIDTH$}{gap}{tow:width$.decimals$}")
        }
    }
}

/// The base station line (LF line end).
fn base_line(base: &EcefPosition, options: &PosOptions) -> String {
    let fields = columns::base_fields(base, options);
    format!(
        "{COMMENT} {BASE_LABEL} {}{HEADER_LINE_END}",
        fields.join(separator_of(&options.separator))
    )
}

/// The legend line, when `legend` is set, and the column line (CR LF line ends).
fn legend_text(legend: bool, options: &PosOptions) -> String {
    let mut text = String::new();
    if legend {
        let word = columns::legend_word(options.form, options.height);
        text.push_str(&format!(
            "{COMMENT} ({word}{LEGEND_FLAGS}{SOLUTION_LINE_END}"
        ));
    }
    let label = match options.time_system {
        PosTimeSystem::Gps => "GPST",
        PosTimeSystem::Utc => "UTC ",
        PosTimeSystem::Jst => "JST ",
    };
    let width = match options.time_form {
        PosTimeForm::Week => WEEK_LABEL_WIDTH,
        PosTimeForm::Calendar => CALENDAR_LABEL_WIDTH,
    } + options.time_decimals.min(MAX_TIME_DECIMALS)
        + 1;
    let separator = separator_of(&options.separator);
    text.push_str(&format!("{COMMENT}  {label:<width$}{separator}"));
    text.push_str(&columns::names(options).join(separator));
    text.push_str(SOLUTION_LINE_END);
    text
}

/// Whether the largest standard deviation of x, y and z is above the limit. A limit
/// that is 0, negative or NaN is none.
fn above_limit(solution: &Solution, limit: Option<f64>) -> bool {
    limit.is_some_and(|limit| {
        let (axes, _) = covariance_roots(&solution.covariance);
        limit > 0.0 && axes.into_iter().fold(0.0, f64::max) > limit
    })
}

/// Whether `time` is not one of the interval of sentences: an interval below 0 has none,
/// 0 has all.
fn outside_interval(time: Time, interval: f64) -> bool {
    interval < 0.0 || !screent(time, None, None, Some(interval))
}

/// One solution line: the time, then the other fields.
fn solution_text(solution: &Solution, options: &PosOptions) -> String {
    let separator = separator_of(&options.separator);
    let mut fields = vec![time_text(solution.time, options, separator)];
    fields.extend(columns::values(solution, options));
    let mut text = fields.join(separator);
    text.push_str(SOLUTION_LINE_END);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::ops::ControlFlow;
    use rtklib2_core::consts::RE_WGS84;
    use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};
    use rtklib2_core::ephemeris::Navigation;
    use rtklib2_core::obs::TimeMark;
    use rtklib2_core::post::{PostInput, PostOptions, process};
    use rtklib2_core::spp::{SolutionStatus, SppOptions, Velocity};

    fn header() -> PosHeader {
        PosHeader {
            program: "rtklib2 test".to_string(),
            inputs: vec!["a.obs".to_string(), "b.nav".to_string()],
            first_epoch: Time::from_gps_week(1316, 518400.0).unwrap(),
            last_epoch: Time::from_gps_week(1317, 3600.5).unwrap(),
        }
    }

    /// The limit of the deviation: a deviation equal to the limit is not above it, the
    /// largest of x, y and z counts, and a limit that is 0, negative or NaN is none.
    /// Source: RTKLIB-EX source, read. The largest deviation is that of x, 4 m.
    #[test]
    fn a_solution_above_the_limit_is_left_out() {
        let solution = equator_solution(DISTINCT);
        for (limit, written) in [
            (None, true),
            (Some(4.0), true),
            (Some(3.999), false),
            (Some(0.0), true),
            (Some(-1.0), true),
            (Some(f64::NAN), true),
        ] {
            assert_eq!(!above_limit(&solution, limit), written, "{limit:?}");
        }
    }

    /// East, north, up with the velocity: nine values in the local frame of the base
    /// station, in the order ve, vn, vu and their deviations e, n, u, en, nu, ue. The
    /// base is on the equator at longitude 0, so there east is the ECEF y axis, north z
    /// and up x. The solution is at longitude 90, where these axes are others, so a turn
    /// at its place fails. Source: the printf rule, by hand. Velocity x 1, y 2, z 3:
    /// east 2, north 3, up 1. Covariance as `DISTINCT`: east 2, north 3, up 4,
    /// east-north 0.5, north-up 2.5, up-east -1.5.
    #[test]
    fn the_velocity_of_a_baseline_is_in_the_frame_of_the_base() {
        let mut solution = equator_solution(DISTINCT);
        solution.position = EcefPosition::from_raw([0.0, RE_WGS84 + 100.0, 0.0]);
        solution.velocity = Some(Velocity {
            ecef: [1.0, 2.0, 3.0],
            covariance: DISTINCT,
            clock_drift: None,
        });
        let mut options = PosOptions::default();
        (options.form, options.velocity) = (PosForm::Baseline, true);
        options.base = Some(EcefPosition::from_raw([RE_WGS84, 0.0, 0.0]));
        let mut writer = PosWriter::with_options(Vec::new(), None, &options).unwrap();
        writer.write(&solution).unwrap();
        let text = String::from_utf8(writer.into_inner()).unwrap();
        let values = "    2.00000    3.00000    1.00000   2.00000  3.00000  4.00000  0.50000  2.50000 -1.50000\r\n";
        assert!(last_line(&text).ends_with(values), "{:?}", last_line(&text));
    }

    /// The line of the mark at `seconds` of GPS week 1481 of a run with no epoch, which has
    /// no position for it.
    fn not_valid_line(seconds: f64, options: &PosOptions) -> String {
        let navigation = Navigation::new(Vec::new(), None);
        let time = Time::from_gps_week(1481, seconds).unwrap();
        let marks = [TimeMark { time, epoch: 0 }];
        let mut input = PostInput::single(&[], &navigation);
        input.marks = &marks;
        let run = PostOptions::single(SppOptions::default());
        let result = process(&input, &run, &mut |_| ControlFlow::Continue(())).unwrap();
        let mut writer = PosWriter::with_options(Vec::new(), None, options).unwrap();
        let head = writer.out.len();
        writer.write_mark(&result.marks[0]).unwrap();
        String::from_utf8(writer.into_inner().split_off(head)).unwrap()
    }

    /// Source: the format of RTKLIB-EX, by hand. GPS week 1481 starts on 2008-05-25, UTC
    /// is 14 s behind GPS time then, and JST 9 hours ahead of UTC. The separator of the
    /// options does not count, and 0 decimals round half to even.
    #[test]
    fn a_mark_without_position_has_its_time_and_fixed_blanks() {
        use PosTimeForm::Calendar;
        use PosTimeSystem::{Jst, Utc};
        type Change = fn(&mut PosOptions);
        let cases: [(Change, &str); 8] = [
            (|_| {}, "1481   107988.500"),
            (|o| o.separator = "\\t".into(), "1481   107988.500"),
            (|o| o.separator = ";".into(), "1481   107988.500"),
            (|o| o.time_system = Utc, "1481   107974.500"),
            (
                |o| (o.time_system, o.time_form) = (Jst, Calendar),
                "2008/05/26 14:59:34.500",
            ),
            (
                |o| (o.time_system, o.time_form) = (Utc, Calendar),
                "2008/05/26 05:59:34.500",
            ),
            (|o| o.time_decimals = 0, "1481   107988"),
            (|o| o.time_decimals = 12, "1481   107988.500000000000"),
        ];
        for (change, time) in cases {
            let mut options = PosOptions::default();
            change(&mut options);
            let expected = format!("{time}   Q=0, Time mark is not valid\n");
            assert_eq!(not_valid_line(107_988.5, &options), expected);
        }
        // Half a print step or less before the week end: the next week (KD-PS13).
        let line = not_valid_line(604_799.999_6, &PosOptions::default());
        assert_eq!(line, "1482        0.000   Q=0, Time mark is not valid\n");
    }

    /// A point on the equator at longitude 0, 100 m above the ellipsoid. There the local
    /// frame is exact: east is the ECEF y axis, north is z and up is x, so the ECEF
    /// covariance below gives these local values and no rounding noise.
    fn equator_solution(covariance: [[f64; 3]; 3]) -> Solution {
        Solution {
            time: Time::from_gps_week(1316, 518400.0).unwrap(),
            position: EcefPosition::from_raw([RE_WGS84 + 100.0, 0.0, 0.0]),
            covariance,
            clock_bias: 0.0,
            time_offsets: Vec::new(),
            status: SolutionStatus::Single,
            satellites: 7,
            age: None,
            ratio: None,
            raim_excluded: None,
            velocity: None,
        }
    }

    /// ECEF covariance with x = up, y = east, z = north (see `equator_solution`):
    /// variances up 16, east 4, north 9; covariances east-north 0.25 (y-z), east-up
    /// -2.25 (x-y) and up-north 6.25 (x-z).
    const DISTINCT: [[f64; 3]; 3] = [[16.0, -2.25, 6.25], [-2.25, 4.0, 0.25], [6.25, 0.25, 9.0]];

    fn text_of(solution: &Solution) -> String {
        let mut writer = PosWriter::new(Vec::new(), &header()).unwrap();
        writer.write(solution).unwrap();
        String::from_utf8(writer.into_inner()).unwrap()
    }

    /// The last line of the output (the one solution line), with its line end.
    fn last_line(text: &str) -> &str {
        text.split_inclusive('\n').next_back().unwrap()
    }

    /// Source: the printf rule (C11 7.21.6.1) and the RTKLIB-EX source, read. The
    /// first and the last epoch differ, so a swap shows. The date of week 1317 second
    /// 3600.5 is 2005/04/03 01:00:00.5 (week 1316 starts 2005/03/27, the stored file
    /// has week 1316 second 518400 at 2005/04/02).
    #[test]
    fn header_and_legend_bytes() {
        let writer = PosWriter::new(Vec::new(), &header()).unwrap();
        let text = String::from_utf8(writer.into_inner()).unwrap();
        let expected = [
            "% program   : rtklib2 test\n",
            "% inp file  : a.obs\n",
            "% inp file  : b.nav\n",
            "% obs start : 2005/04/02 00:00:00.0 GPST (week1316 518400.0s)\n",
            "% obs end   : 2005/04/03 01:00:00.5 GPST (week1317   3600.5s)\n",
            "%\n",
            "% (lat/lon/height=WGS84/ellipsoidal,Q=1:fix,2:float,3:sbas,4:dgps,5:single,6:ppp,ns=# of satellites)\r\n",
            "%  GPST          latitude(deg) longitude(deg)  height(m)   Q  ns   sdn(m)   sde(m)   sdu(m)  sdne(m)  sdeu(m)  sdun(m) age(s)  ratio\r\n",
        ]
        .concat();
        assert_eq!(text, expected);
    }

    /// Source: RTKLIB-EX source, read: the order of the six values is north, east, up,
    /// north-east, east-up and up-north. The input has a different value for each
    /// column: north 3, east 2, up 4, north-east 0.5, east-up -1.5, up-north 2.5.
    #[test]
    fn the_six_deviations_are_in_the_order_of_c() {
        let text = text_of(&equator_solution(DISTINCT));
        let line = last_line(&text);
        let fields: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(
            &fields[7..13],
            ["3.0000", "2.0000", "4.0000", "0.5000", "-1.5000", "2.5000"]
        );
        // The whole line: latitude and longitude 0, height 100 m, Q 5, ns 7.
        assert_eq!(
            line,
            "1316 518400.000    0.000000000    0.000000000   100.0000   5   7   3.0000   2.0000   4.0000   0.5000  -1.5000   2.5000   0.00    0.0\r\n"
        );
    }

    /// Source: RTKLIB-EX source, read: latitude first, then longitude. The position has
    /// latitude 30 and longitude 60 degrees, 100 m height.
    #[test]
    fn latitude_comes_before_longitude() {
        let mut solution = equator_solution(DISTINCT);
        solution.position = geodetic_to_ecef(&Geodetic::from_raw([
            30f64.to_radians(),
            60f64.to_radians(),
            100.0,
        ]));
        let text = text_of(&solution);
        let fields: Vec<&str> = last_line(&text).split_whitespace().collect();
        assert_eq!(&fields[2..5], ["30.000000000", "60.000000000", "100.0000"]);
    }

    /// Source: RTKLIB-EX source, read, for the order Q, ns, age, ratio and their
    /// widths. Q 2, ns 12, age 1.25, ratio 6.5.
    #[test]
    fn status_satellites_age_and_ratio_are_in_their_columns() {
        let mut solution = equator_solution(DISTINCT);
        solution.status = SolutionStatus::Float;
        solution.satellites = 12;
        solution.age = Some(1.25);
        solution.ratio = Some(6.5);
        let text = text_of(&solution);
        let line = last_line(&text);
        assert!(line.contains("100.0000   2  12 "), "{line:?}");
        assert!(line.ends_with("   2.5000   1.25    6.5\r\n"), "{line:?}");
    }

    /// Source: RTKLIB-EX source, read: it prints the value 0 of a single point
    /// solution with 2 decimals for the age and 1 decimal for the ratio.
    #[test]
    fn missing_age_and_ratio_print_as_zero() {
        let text = text_of(&equator_solution(DISTINCT));
        assert!(last_line(&text).ends_with("   2.5000   0.00    0.0\r\n"));
    }

    /// Source: RTKLIB-EX source, read: a time of week less than 0.0005 s below the
    /// week end gives week + 1 and time of week 0. The time of week 604799.9996 is
    /// 0.0004 s below the end of the week (below 0.0005); the time of week 604799.9994
    /// is 0.0006 s below, so it stays: printed with 3 decimals it gives 604799.999.
    #[test]
    fn the_week_rolls_over_when_the_time_rounds_to_the_next_week() {
        let mut solution = equator_solution(DISTINCT);
        solution.time = Time::from_gps_week(1316, 604799.9996).unwrap();
        let text = text_of(&solution);
        assert!(last_line(&text).starts_with("1317      0.000 "));
        solution.time = Time::from_gps_week(1316, 604799.9994).unwrap();
        let text = text_of(&solution);
        assert!(last_line(&text).starts_with("1316 604799.999 "));
    }

    /// The week of the largest `i32` rolls over without overflow (C overflows a 32-bit
    /// integer there, which is undefined; known difference K12). Source: the module
    /// documentation of this file; not a stored result.
    #[test]
    fn the_rollover_at_the_largest_week_does_not_overflow() {
        let mut solution = equator_solution(DISTINCT);
        solution.time = Time::from_gps_week(i32::MAX, 604799.9996).unwrap();
        let text = text_of(&solution);
        assert!(last_line(&text).starts_with("2147483648      0.000 "));
    }

    /// Source: C11 7.21.6.1 (the value -0.00001 is rounded to 4 decimals and keeps its
    /// sign, `-0.0000`, in a field of width 8): the east-north covariance -1e-10 gives
    /// -1e-5.
    #[test]
    fn a_small_negative_deviation_keeps_its_sign() {
        let mut covariance = DISTINCT;
        covariance[1][2] = -1e-10;
        covariance[2][1] = -1e-10;
        let text = text_of(&equator_solution(covariance));
        let line = last_line(&text);
        assert!(line.contains("   4.0000  -0.0000  -1.5000"), "{line:?}");
    }

    /// Source: C11 7.21.6.1: 0.03125 is exact in binary, the tie goes to the even last
    /// digit, `0.0312`, in a field of width 8. The covariance 0.03125^2 = 0.0009765625
    /// is exact; its root is exact, 0.03125.
    #[test]
    fn a_tie_rounds_to_even() {
        let mut covariance = DISTINCT;
        covariance[1][2] = 0.0009765625;
        covariance[2][1] = 0.0009765625;
        let text = text_of(&equator_solution(covariance));
        let line = last_line(&text);
        assert!(line.contains("   4.0000   0.0312  -1.5000"), "{line:?}");
    }

    /// NaN, infinity and a value wider than its column: no panic, no clamp. Source: the
    /// documentation of the module; this is not a stored result. Difference from
    /// RTKLIB-EX, see "Values that C prints differently" in the module documentation:
    /// NaN prints as `NaN` where RTKLIB-EX prints `nan` (known difference KD-PS2), and a
    /// time before the GPS start gets a negative week (known difference K4). Expected
    /// values follow the rule of rtklib2.
    #[test]
    fn unusual_values_are_printed_in_full() {
        let mut solution = equator_solution(DISTINCT);
        solution.age = Some(f64::NAN);
        solution.ratio = Some(f64::INFINITY);
        let text = text_of(&solution);
        assert!(last_line(&text).ends_with("   2.5000    NaN    inf\r\n"));

        let mut wide = equator_solution(DISTINCT);
        wide.age = Some(-1.0e12);
        wide.satellites = 123456;
        let text = text_of(&wide);
        let line = last_line(&text);
        assert!(line.contains(" 123456 "), "{line:?}");
        assert!(line.ends_with("-1000000000000.00    0.0\r\n"), "{line:?}");

        // A position that is not finite and a time before the GPS origin.
        let mut bad = equator_solution(DISTINCT);
        bad.position = EcefPosition::from_raw([f64::NAN, f64::INFINITY, f64::NEG_INFINITY]);
        bad.time = Time::from_gps_week(-1, 100.0).unwrap();
        let text = text_of(&bad);
        assert!(last_line(&text).starts_with("  -1    100.000 "));
        assert!(text.ends_with("\r\n"));
    }

    /// Worked by hand: week 1316 starts 2005-03-27, so its end is 2005-04-03 00:00:00. A
    /// time of week of 604799.96 prints 604800.0 with 1 decimal, so it is week 1317 and
    /// 0.0; 604799.94 prints 604799.9, no carry. Known difference KD-PS1 of the module
    /// documentation: RTKLIB-EX prints 604800.0 with the old week; expected values follow
    /// the rule of rtklib2.
    #[test]
    fn header_time_of_week_at_the_week_end_goes_to_the_next_week() {
        let mut head = header();
        head.first_epoch = Time::from_gps_week(1316, 604799.96).unwrap();
        head.last_epoch = Time::from_gps_week(1316, 604799.94).unwrap();
        let text = header_text(&head, PosTimeSystem::Gps);
        assert!(
            text.contains("% obs start : 2005/04/03 00:00:00.0 GPST (week1317      0.0s)\n"),
            "{text}"
        );
        assert!(
            text.contains("% obs end   : 2005/04/02 23:59:59.9 GPST (week1316 604799.9s)\n"),
            "{text}"
        );
    }

    /// Source: not a stored result; bad input must not panic: a header time that is NaN.
    #[test]
    fn a_header_with_a_time_that_is_not_finite_does_not_panic() {
        let mut bad = header();
        bad.first_epoch = bad.first_epoch + f64::NAN;
        bad.last_epoch = bad.last_epoch + f64::INFINITY;
        let writer = PosWriter::new(Vec::new(), &bad).unwrap();
        assert!(!writer.into_inner().is_empty());
    }

    /// The lines of a writer with `options` and no header: the column line and one
    /// solution line at `time`.
    fn lines_with(options: &PosOptions, time: Time) -> String {
        let mut solution = equator_solution(DISTINCT);
        solution.time = time;
        let mut writer = PosWriter::with_options(Vec::new(), None, options).unwrap();
        writer.write(&solution).unwrap();
        String::from_utf8(writer.into_inner()).unwrap()
    }

    /// Worked by hand: GPS week 1316, 518400 s is 2005/04/02 00:00:00. UTC is 13 leap
    /// seconds earlier and JST 9 hours later than UTC. A week and time of week line
    /// takes the shifted time too.
    #[test]
    fn utc_and_jst_move_the_time() {
        let time = Time::from_gps_week(1316, 518400.0).unwrap();
        let mut options = PosOptions {
            time_system: PosTimeSystem::Utc,
            ..PosOptions::default()
        };
        let text = lines_with(&options, time);
        assert!(text.starts_with("%  UTC           latitude(deg)"), "{text}");
        assert!(last_line(&text).starts_with("1316 518387.000 "), "{text}");
        options.time_system = PosTimeSystem::Jst;
        options.time_form = PosTimeForm::Calendar;
        options.time_decimals = 1;
        let text = lines_with(&options, time);
        assert!(
            text.starts_with("%  JST                 latitude(deg)"),
            "{text}"
        );
        assert!(
            last_line(&text).starts_with("2005/04/02 08:59:47.0 "),
            "{text}"
        );
    }

    /// Source: the module documentation, known difference KD-PS13; not a stored result.
    /// With 0 decimals a time exactly half a second before the week end goes to the next
    /// week, one that is 0.6 s before it stays.
    #[test]
    fn a_tie_at_the_week_end_goes_to_the_next_week() {
        let options = PosOptions {
            time_decimals: 0,
            ..PosOptions::default()
        };
        let at = |tow| lines_with(&options, Time::from_gps_week(1316, tow).unwrap());
        assert!(last_line(&at(604799.5)).starts_with("1317      0 "));
        assert!(last_line(&at(604799.4)).starts_with("1316 604799 "));
    }

    /// By hand: an empty separator is a blank, `\t` as two characters is a tab, and a
    /// separator of 20 characters stands whole between the week and the time of week
    /// (known difference KD-PS14).
    #[test]
    fn the_separator_is_written_whole() {
        let time = Time::from_gps_week(1316, 518400.0).unwrap();
        let mut options = PosOptions::default();
        for (given, used) in [
            ("", " "),
            ("\\t", "\t"),
            ("ABCDEFGHIJKLMNOPQRST", "ABCDEFGHIJKLMNOPQRST"),
        ] {
            options.separator = given.to_string();
            let line = lines_with(&options, time);
            let start = format!("1316{used}518400.000{used}");
            assert!(last_line(&line).starts_with(&start), "{line:?}");
        }
    }

    /// Source: the module documentation, known difference KD-PS15; not a stored result.
    /// A baseline with no usable base station gives an error and writes nothing.
    #[test]
    fn a_baseline_with_no_base_station_writes_nothing() {
        let bad = [
            None,
            Some([0.0; 3]),
            Some([f64::NAN, 1.0, 1.0]),
            Some([1.0, f64::INFINITY, 1.0]),
        ];
        for base in bad {
            let options = PosOptions {
                form: PosForm::Baseline,
                base: base.map(EcefPosition::from_raw),
                ..PosOptions::default()
            };
            let mut out = Vec::new();
            let result = PosWriter::with_options(&mut out, Some(&header()), &options);
            assert!(matches!(result, Err(Error::PosOptions { .. })), "{base:?}");
            assert!(out.is_empty(), "{base:?}");
        }
    }

    /// By hand: an angle between -1 and 0 degrees keeps its sign on zero degrees, as `%4.0f`
    /// of C11 (7.21.6.1) prints -0.0.
    #[test]
    fn an_angle_just_below_zero_prints_minus_zero_degrees() {
        let [latitude, longitude] = [-0.5_f64, -0.25].map(f64::to_radians);
        let place = Geodetic::from_raw([latitude, longitude, 100.0]);
        let mut solution = equator_solution(DISTINCT);
        solution.position = geodetic_to_ecef(&place);
        let options = PosOptions {
            angle_form: PosAngleForm::DegreesMinutesSeconds,
            ..PosOptions::default()
        };
        let mut writer = PosWriter::with_options(Vec::new(), None, &options).unwrap();
        writer.write(&solution).unwrap();
        let text = String::from_utf8(writer.into_inner()).unwrap();
        let line = last_line(&text);
        assert!(
            line.contains("  -0 30 00.00000   -0 15 00.00000"),
            "{line:?}"
        );
    }

    /// By hand: 518400 s is a whole number, so 20 decimals are 20 zeros. RTKLIB-EX counts
    /// more than 20 decimals as 20.
    #[test]
    fn more_than_20_decimals_count_as_20() {
        let time = Time::from_gps_week(1316, 518400.0).unwrap();
        let line = |time_decimals| {
            let options = PosOptions {
                time_decimals,
                ..PosOptions::default()
            };
            last_line(&lines_with(&options, time)).to_string()
        };
        assert_eq!(line(25), line(20));
        assert!(line(20).starts_with("1316 518400.00000000000000000000 "));
    }

    /// Worked by hand: 5 s into week 1316 minus 13 leap seconds is 8 s before the week
    /// start, so week 1315 and 604800 - 8 = 604792 s.
    #[test]
    fn utc_moves_a_time_into_the_week_before() {
        let options = PosOptions {
            time_system: PosTimeSystem::Utc,
            ..PosOptions::default()
        };
        let text = lines_with(&options, Time::from_gps_week(1316, 5.0).unwrap());
        assert!(last_line(&text).starts_with("1315 604792.000 "), "{text}");
    }

    /// Source: the RTKLIB-EX format of the column line, read: the time name has the width
    /// 16 plus the decimals plus 1, that is 17 for 0 decimals.
    #[test]
    fn the_date_and_time_form_with_no_decimals() {
        let options = PosOptions {
            time_form: PosTimeForm::Calendar,
            time_decimals: 0,
            ..PosOptions::default()
        };
        let time = Time::from_gps_week(1316, 518400.0).unwrap();
        let text = lines_with(&options, time);
        let column = format!("%  {:<17} {:>14}", "GPST", "latitude(deg)");
        assert!(text.starts_with(&column), "{text}");
        assert!(
            last_line(&text).starts_with("2005/04/02 00:00:00 "),
            "{text}"
        );
    }

    struct FailingWriter {
        accept: usize,
    }

    impl Write for FailingWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            if self.accept == 0 {
                return Err(std::io::Error::other("closed"));
            }
            self.accept -= 1;
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// A write error gives `Error::Io`, in `new` and in `write`. Source: the documented
    /// behaviour of this crate; not a stored result.
    #[test]
    fn a_write_error_is_an_io_error() {
        assert!(matches!(
            PosWriter::new(FailingWriter { accept: 0 }, &header()),
            Err(Error::Io(_))
        ));
        // `new` makes two writes (header, legend); the third one fails.
        let mut writer = PosWriter::new(FailingWriter { accept: 2 }, &header()).unwrap();
        assert!(matches!(
            writer.write(&equator_solution(DISTINCT)),
            Err(Error::Io(_))
        ));
    }
}
