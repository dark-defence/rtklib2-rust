// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The `.pos` solution file of RTKLIB.
//!
//! [`PosWriter`] writes the file that the RTKLIB-EX program `rnx2rtkp` writes with its
//! default options: latitude, longitude and ellipsoidal height in degrees and metres
//! (WGS84), the time as GPS week and time of week with 3 decimals, a single space between
//! the fields, the header on, no option lines and no velocity. The other formats of that
//! program (XYZ, ENU, UTC, JST, degrees-minutes-seconds, velocity, option lines) are not
//! written.
//!
//! The header comes first, then the legend of two lines, then one line for each
//! solution. The number formats follow the `printf` rule of C11 (7.21.6.1): the value
//! is rounded to the printed decimals from its exact value, half to even; Rust float
//! formatting does the same. A negative value that rounds to zero keeps its sign in
//! both (`-0.0000`).
//!
//! # Line ends
//!
//! The header lines end with LF (`\n`). The two legend lines and every solution line
//! end with CR LF (`\r\n`). The writer writes exactly these bytes on every host.
//!
//! # Known difference K10
//!
//! C stores the covariance of a solution in single precision. The writer prints
//! [`Solution::enu_deviations`], which is `f64`, so a standard deviation can differ
//! from the C file in its last digit (one print step, 0.0001 m).
//!
//! # Values that C prints differently
//!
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
//! - The date and time text of the lines `obs start` and `obs end`: where C prints
//!   second `60.0`, the writer prints second `00.0` of the next minute. Known
//!   difference KD-TX1 of [`Time::to_calendar_for_text`].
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

mod options;
mod read;

pub use options::{PosOptions, PosTimeForm, PosTimeSystem};
pub use read::{PosDeviations, PosPosition, PosReader, PosRecord, PosVelocity};

use crate::Error;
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

/// The field separator: a single space.
/// RTKLIB-EX value.
const SEPARATOR: &str = " ";

/// Number of decimals of the times of the lines `obs start` and `obs end`.
/// RTKLIB-EX value.
const HEADER_TIME_DECIMALS: usize = 1;

/// Name of the time system in the lines `obs start` and `obs end`.
/// RTKLIB-EX value.
const HEADER_TIME_SYSTEM: &str = "GPST";

/// Width of the week in the header (zero filled).
/// RTKLIB-EX value.
const HEADER_WEEK_WIDTH: usize = 4;

/// Width and decimals of the time of week in the header.
/// RTKLIB-EX value.
const HEADER_TOW_WIDTH: usize = 8;
const HEADER_TOW_DECIMALS: usize = 1;
/// Half of the unit of the last decimal of the time of week in the header: the limit of
/// the week carry, as `TOW_HALF_UNIT` for 1 decimal.
const HEADER_TOW_HALF_UNIT: f64 = 0.5 / 10.0;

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

/// The first legend line: the text `% (`, then `lat/lon/height=WGS84/ellipsoidal` (the
/// datum and the height), then the legends of the quality flag and of the number of
/// satellites.
///
/// RTKLIB-EX value.
const LEGEND_FIRST: &str = "% (lat/lon/height=WGS84/ellipsoidal,Q=1:fix,2:float,3:sbas,4:dgps,5:single,6:ppp,ns=# of satellites)";

/// Number of decimals of the time of week of a solution line.
/// RTKLIB-EX value.
const TOW_DECIMALS: usize = 3;

/// Width of the time of week of a solution line: 6 digits, the point and the decimals.
/// RTKLIB-EX value.
const TOW_WIDTH: usize = 6 + TOW_DECIMALS + 1;

/// Width of the week of a solution line.
/// RTKLIB-EX value.
const WEEK_WIDTH: usize = 4;

/// Width of the first column of the legend, the time label: 8 characters, the point and
/// the decimals of the time of week.
///
/// RTKLIB-EX value.
const TIME_COLUMN_WIDTH: usize = 8 + TOW_DECIMALS + 1;

/// The label of the time column of the legend.
/// RTKLIB-EX value.
const TIME_LABEL: &str = "GPST";

/// Seconds of a week.
const SECS_PER_WEEK: f64 = 86400.0 * 7.0;

/// Half of the unit of the last printed decimal of the time of week is the limit of the
/// rollover.
///
/// RTKLIB-EX value.
const TOW_HALF_UNIT: f64 = 0.5 / 1000.0;

/// Width and decimals of latitude and longitude.
/// RTKLIB-EX value.
const ANGLE_WIDTH: usize = 14;
const ANGLE_DECIMALS: usize = 9;

/// Width and decimals of the height.
/// RTKLIB-EX value.
const HEIGHT_WIDTH: usize = 10;
const HEIGHT_DECIMALS: usize = 4;

/// Width of Q and of the number of satellites.
/// RTKLIB-EX value.
const COUNT_WIDTH: usize = 3;

/// Width and decimals of a standard deviation.
/// RTKLIB-EX value.
const DEVIATION_WIDTH: usize = 8;
const DEVIATION_DECIMALS: usize = 4;

/// Width and decimals of the age.
/// RTKLIB-EX value.
const AGE_WIDTH: usize = 6;
const AGE_DECIMALS: usize = 2;

/// Width and decimals of the ratio.
/// RTKLIB-EX value.
const RATIO_WIDTH: usize = 6;
const RATIO_DECIMALS: usize = 1;

/// The names of the columns after the time, with the width of each column.
/// RTKLIB-EX value.
const LEGEND_COLUMNS: [(&str, usize); 13] = [
    ("latitude(deg)", ANGLE_WIDTH),
    ("longitude(deg)", ANGLE_WIDTH),
    ("height(m)", HEIGHT_WIDTH),
    ("Q", COUNT_WIDTH),
    ("ns", COUNT_WIDTH),
    ("sdn(m)", DEVIATION_WIDTH),
    ("sde(m)", DEVIATION_WIDTH),
    ("sdu(m)", DEVIATION_WIDTH),
    ("sdne(m)", DEVIATION_WIDTH),
    ("sdeu(m)", DEVIATION_WIDTH),
    ("sdun(m)", DEVIATION_WIDTH),
    ("age(s)", AGE_WIDTH),
    ("ratio", RATIO_WIDTH),
];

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
}

impl<W: Write> PosWriter<W> {
    /// Writes the header and the legend of the file to `out` and returns the writer.
    ///
    /// The header lines end with LF, the two legend lines with CR LF. The lines
    /// `obs start` and `obs end`: known difference KD-PS1, module doc.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when `out` cannot be written.
    pub fn new(out: W, header: &PosHeader) -> Result<PosWriter<W>, Error> {
        let mut writer = PosWriter { out };
        writer.out.write_all(header_text(header).as_bytes())?;
        writer.out.write_all(legend_text().as_bytes())?;
        Ok(writer)
    }

    /// Writes one solution line.
    ///
    /// The time is the GPS week and the time of week; when the time of week rounds to
    /// 604800 at 3 decimals (`604800 - tow < 0.0005`) the week goes up by one and the
    /// time of week is 0. The position is
    /// [`ecef_to_geodetic`](rtklib2_core::coord::ecef_to_geodetic), the six standard
    /// deviations are [`Solution::enu_deviations`] in the order `sdn`, `sde`, `sdu`,
    /// `sdne`, `sdeu`, `sdun`. A missing age or ratio is printed as 0 (the value of a
    /// single point solution).
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the output cannot be written. A value that is NaN, infinite or
    /// wider than its column is written as the module documentation says; it is never
    /// an error.
    pub fn write(&mut self, solution: &Solution) -> Result<(), Error> {
        self.out.write_all(solution_text(solution).as_bytes())?;
        Ok(())
    }

    /// Returns the output.
    pub fn into_inner(self) -> W {
        self.out
    }
}

/// The header lines (LF line ends), the last one is the line `%`.
fn header_text(header: &PosHeader) -> String {
    let mut text = format!(
        "{COMMENT} {PROGRAM_LABEL} {}{HEADER_LINE_END}",
        header.program
    );
    for input in &header.inputs {
        text.push_str(&format!("{COMMENT} {INPUT_LABEL} {input}{HEADER_LINE_END}"));
    }
    text.push_str(&time_line(OBS_START_LABEL, header.first_epoch));
    text.push_str(&time_line(OBS_END_LABEL, header.last_epoch));
    text.push_str(&format!("{COMMENT}{HEADER_LINE_END}"));
    text
}

/// GPS week and time of week of a time as text. A time of week that would print as the
/// week length (its half unit of the last printed decimal reaches it) becomes week + 1
/// and 0.0. The week is `i64` so that the rollover cannot overflow.
fn week_for_text(time: Time, half_unit: f64) -> (i64, f64) {
    let (week, tow) = time.to_gps_week();
    if SECS_PER_WEEK - tow < half_unit {
        (i64::from(week) + 1, 0.0)
    } else {
        (i64::from(week), tow)
    }
}

/// One line `obs start` or `obs end`: the date, the GPS week and the time of week. Known
/// difference KD-PS1 (module doc): the week carry of the solution lines.
fn time_line(label: &str, time: Time) -> String {
    let (week, tow) = week_for_text(time, HEADER_TOW_HALF_UNIT);
    format!(
        "{COMMENT} {label} {} {HEADER_TIME_SYSTEM} (week{week:0week_width$} {tow:tow_width$.tow_decimals$}s){HEADER_LINE_END}",
        time.format(HEADER_TIME_DECIMALS),
        week_width = HEADER_WEEK_WIDTH,
        tow_width = HEADER_TOW_WIDTH,
        tow_decimals = HEADER_TOW_DECIMALS,
    )
}

/// The two legend lines (CR LF line ends).
fn legend_text() -> String {
    let mut text = format!("{LEGEND_FIRST}{SOLUTION_LINE_END}");
    text.push_str(&format!(
        "{COMMENT}  {TIME_LABEL:<TIME_COLUMN_WIDTH$}{SEPARATOR}"
    ));
    let names: Vec<String> = LEGEND_COLUMNS
        .iter()
        .map(|(name, width)| format!("{name:>width$}"))
        .collect();
    text.push_str(&names.join(SEPARATOR));
    text.push_str(SOLUTION_LINE_END);
    text
}

/// A number with a width and decimals, as the `printf` conversion `%<width>.<decimals>f`.
fn number(value: f64, width: usize, decimals: usize) -> String {
    format!("{value:width$.decimals$}")
}

/// One solution line: the week and the time of week, then the other fields.
fn solution_text(solution: &Solution) -> String {
    let (week_number, tow) = week_for_text(solution.time, TOW_HALF_UNIT);
    let position = rtklib2_core::coord::ecef_to_geodetic(&solution.position);
    let deviations = solution.enu_deviations();
    let fields = [
        format!("{week_number:WEEK_WIDTH$}"),
        number(tow, TOW_WIDTH, TOW_DECIMALS),
        number(
            position.latitude_rad().to_degrees(),
            ANGLE_WIDTH,
            ANGLE_DECIMALS,
        ),
        number(
            position.longitude_rad().to_degrees(),
            ANGLE_WIDTH,
            ANGLE_DECIMALS,
        ),
        number(position.height_m(), HEIGHT_WIDTH, HEIGHT_DECIMALS),
        format!("{:COUNT_WIDTH$}", solution.status.q()),
        format!("{:COUNT_WIDTH$}", solution.satellites),
        number(deviations.north, DEVIATION_WIDTH, DEVIATION_DECIMALS),
        number(deviations.east, DEVIATION_WIDTH, DEVIATION_DECIMALS),
        number(deviations.up, DEVIATION_WIDTH, DEVIATION_DECIMALS),
        number(deviations.north_east, DEVIATION_WIDTH, DEVIATION_DECIMALS),
        number(deviations.east_up, DEVIATION_WIDTH, DEVIATION_DECIMALS),
        number(deviations.up_north, DEVIATION_WIDTH, DEVIATION_DECIMALS),
        number(solution.age.unwrap_or(0.0), AGE_WIDTH, AGE_DECIMALS),
        number(solution.ratio.unwrap_or(0.0), RATIO_WIDTH, RATIO_DECIMALS),
    ];
    let mut text = fields.join(SEPARATOR);
    text.push_str(SOLUTION_LINE_END);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::consts::RE_WGS84;
    use rtklib2_core::coord::{EcefPosition, Geodetic, geodetic_to_ecef};
    use rtklib2_core::spp::SolutionStatus;

    fn header() -> PosHeader {
        PosHeader {
            program: "rtklib2 test".to_string(),
            inputs: vec!["a.obs".to_string(), "b.nav".to_string()],
            first_epoch: Time::from_gps_week(1316, 518400.0).unwrap(),
            last_epoch: Time::from_gps_week(1317, 3600.5).unwrap(),
        }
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
        let text = header_text(&head);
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
