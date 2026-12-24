// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use super::{COMMENT, SECS_PER_WEEK};
use crate::Error;
use crate::ntrip::find;
use crate::rinex::{LineEnd, Lines, is_blank, label_has, parse_number, parse_time};
use rtklib2_core::coord::{
    EcefPosition, EnuVector, Geodetic, covariance_to_ecef, ecef_to_geodetic, enu_to_ecef,
    geodetic_to_ecef,
};
use rtklib2_core::spp::{Solution, SolutionStatus, Velocity};
use rtklib2_core::time::Time;
use std::f64::consts::PI;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::iter::FusedIterator;
use std::path::Path;

/// Most bytes of a line that the reader keeps. Limit of this crate.
const MAX_LINE_LENGTH: usize = 4096;

/// The position columns of the column line: the first name, the second name and the form.
/// The last value says that latitude and longitude are degrees, minutes and seconds.
/// RTKLIB-EX value.
const COLUMNS: [(&str, &str, Form, bool); 4] = [
    ("x-ecef(m)", "y-ecef(m)", Form::Ecef, false),
    ("e-baseline(m)", "n-baseline(m)", Form::Baseline, false),
    ("latitude(deg)", "longitude(deg)", Form::Degrees, false),
    ("latitude(d'\")", "longitude(d'\")", Form::Degrees, true),
];

/// The words of a comment line that names the base station.
/// RTKLIB-EX value.
const BASE_WORDS: [&str; 2] = ["ref pos", "slave pos"];

/// Numbers of a position, and of one with degrees-minutes-seconds.
/// RTKLIB-EX value.
const POSITION_NUMBERS: usize = 3;
const DMS_NUMBERS: usize = 7;

/// The time labels of a column line.
/// RTKLIB-EX value.
const TIME_LABELS: [(&[u8], Zone); 3] = [
    (b"GPST", Zone::Gps),
    (b"UTC", Zone::Utc),
    (b"JST", Zone::Jst),
];

/// Japan Standard Time minus UTC (s): 9 hours.
const JST_MINUS_UTC_S: f64 = 9.0 * 3600.0;

/// Numbers of a calendar date and of a time of day.
const CALENDAR_PARTS: usize = 3;

/// Start of the legend line, and its word for the height above the geoid.
/// RTKLIB-EX value.
const LEGEND_START: &[u8] = b"% (lat/lon/height=";
const GEOID_WORD: &str = "/geodetic";

/// First bytes of a GSI daily coordinate file.
/// RTKLIB-EX value.
const GSI_START: &[u8] = b"+SITE/INF";

/// A GSI time minus this is the time of the record (s): 12 hours. RTKLIB-EX value.
const GSI_TIME_OFFSET_S: f64 = 12.0 * 3600.0;

/// The quality number of a GSI line. RTKLIB-EX value.
const GSI_QUALITY: u8 = 1;

/// The two bytes after `$` that start an NMEA sentence.
/// RTKLIB-EX value.
const NMEA_TALKERS: [&[u8]; 9] = [
    b"GP", b"GA", b"GL", b"GN", b"GB", b"GQ", b"GI", b"BD", b"QZ",
];

/// Largest GPS week of a line.
/// RTKLIB-EX value.
const MAX_WEEK: f64 = 3000.0;

/// Largest latitude and longitude (degrees).
const MAX_LATITUDE_DEG: f64 = 90.0;
const MAX_LONGITUDE_DEG: f64 = 180.0;

const RADIANS_PER_DEGREE: f64 = PI / 180.0;

/// Limit (not included) of minutes and seconds of an angle, and the units of a degree.
const SEXAGESIMAL: f64 = 60.0;
const SECONDS_PER_DEGREE: f64 = SEXAGESIMAL * SEXAGESIMAL;

/// The words of a value that is not finite, as the C library and Rust print them.
const NOT_FINITE_WORDS: [&[u8]; 4] = [b"nan", b"-nan", b"inf", b"-inf"];

const REASON_TOO_LONG: &str = "line is longer than 4096 bytes";
const REASON_NO_END: &str = "last line has no line end";
const REASON_NO_COLUMN_LINE: &str =
    "no column line; lines are read as latitude, longitude and height in degrees and GPS time";
const REASON_SECOND_COLUMN: &str = "the column line has no second position column";
const REASON_TIME_SYSTEM: &str = "unknown time label; the lines are read as GPS time";
const REASON_NMEA: &str = "NMEA sentence, not a solution line";
const REASON_STATUS: &str = "solution status line, not a solution line";
const REASON_BASE: &str = "base station line does not parse";
const REASON_CALENDAR: &str = "date and time do not parse";
const REASON_TIME: &str = "week and time of week do not parse";
const REASON_POSITION: &str = "position does not parse";
const REASON_ANGLE_RANGE: &str = "latitude or longitude is out of range";
const REASON_QUALITY: &str = "quality is not a whole number from 0 to 255";
const REASON_SATELLITES: &str = "number of satellites is not a whole number";
const REASON_NUMBER: &str = "a field is not a number";
const REASON_GROUP: &str = "line ends inside a group of three fields";

/// The time system of the lines after a column line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zone {
    Gps,
    Utc,
    Jst,
}

impl Zone {
    /// GPS time of a time of this system.
    fn to_gps(self, time: Time) -> Time {
        match self {
            Zone::Gps => time,
            Zone::Utc => time.utc_to_gps(),
            Zone::Jst => (time - JST_MINUS_UTC_S).utc_to_gps(),
        }
    }
}

/// How the data lines after a column line are read.
#[derive(Debug)]
struct Columns {
    form: Form,
    /// Latitude and longitude are degrees, minutes and seconds.
    dms: bool,
    zone: Zone,
    /// The heights of degree lines are above the geoid.
    above_geoid: bool,
    /// The bytes between two fields; empty for blanks.
    separator: Vec<u8>,
}

/// How the data lines are read.
#[derive(Debug)]
enum Layout {
    /// By the columns of a column line.
    Columns(Columns),
    /// As GSI daily coordinates.
    Gsi,
    /// Not at all, and why.
    Unread(&'static str),
}

/// The form of the position columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Degrees,
    Ecef,
    Baseline,
}

/// One solution line of a `.pos` file: the values that the file holds, in the form of the
/// file. A part that the line does not have is `None`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosRecord {
    /// Time of the solution (GPS time).
    pub time: Time,
    /// The position.
    pub position: PosPosition,
    /// The quality number `Q` as the file has it.
    pub quality: Option<u8>,
    /// Number of satellites (`ns`).
    pub satellites: Option<usize>,
    /// Standard deviations of the position (m).
    pub deviations: Option<PosDeviations>,
    /// Age of the differential data (s).
    pub age: Option<f64>,
    /// Ratio of the ambiguity test.
    pub ratio: Option<f64>,
    /// Velocity (m/s).
    pub velocity: Option<PosVelocity>,
}

impl PosRecord {
    /// The status of [`PosRecord::quality`] 1 to 6; `None` for another number or when the
    /// line has none.
    pub fn status(&self) -> Option<SolutionStatus> {
        self.quality.and_then(SolutionStatus::from_q)
    }

    /// The record as the solution type of the positioning engines: position, covariance
    /// and velocity in ECEF. Latitude, longitude and height are turned into ECEF, and
    /// the covariance and velocity of north, east, up at that place. The vector of a
    /// baseline is added to the base station, and all values are turned at the base
    /// station.
    ///
    /// `None` when [`PosRecord::status`] is `None`, or when the file does not give an
    /// ECEF position: a height above the geoid, or a baseline with no base station.
    ///
    /// What the line does not have is 0 (covariance, number of satellites) or `None`
    /// (age, ratio, velocity). The clock bias is 0, and there are no time offsets, no
    /// satellite that was left out and no clock drift.
    pub fn to_solution(&self) -> Option<Solution> {
        let status = self.status()?;
        let position = self.position.to_ecef()?;
        // The place whose east, north and up the values of the file have.
        let local = match self.position {
            PosPosition::Geodetic(position) => Some(position),
            PosPosition::Baseline { base, .. } => base.map(|base| ecef_to_geodetic(&base)),
            PosPosition::Ecef(_) | PosPosition::AboveGeoid { .. } => None,
        };
        let covariance = |deviations: Option<PosDeviations>| {
            let values = deviations.map_or([[0.0; 3]; 3], |d| d.covariance());
            match &local {
                Some(place) => covariance_to_ecef(place, &values),
                None => values,
            }
        };
        let velocity = self.velocity.map(|velocity| Velocity {
            ecef: match &local {
                Some(place) => {
                    let vector = EnuVector::from_raw(velocity.components);
                    enu_to_ecef(place, &vector).into_array()
                }
                None => velocity.components,
            },
            covariance: covariance(velocity.deviations),
            clock_drift: None,
        });
        Some(Solution {
            time: self.time,
            position,
            covariance: covariance(self.deviations),
            clock_bias: 0.0,
            time_offsets: Vec::new(),
            status,
            satellites: self.satellites.unwrap_or(0),
            age: self.age,
            ratio: self.ratio,
            raim_excluded: None,
            velocity,
        })
    }
}

/// The position of a record, in the form that the file holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PosPosition {
    /// Latitude, longitude (radians) and ellipsoidal height (m), WGS84. Also for a file
    /// with no legend line, which does not say which heights it has.
    Geodetic(Geodetic),
    /// The same, with the height above the geoid.
    AboveGeoid {
        /// Latitude (radians).
        latitude_rad: f64,
        /// Longitude (radians).
        longitude_rad: f64,
        /// Height above the geoid (m).
        height_m: f64,
    },
    /// Position in the Earth-fixed frame (m).
    Ecef(EcefPosition),
    /// East, north and up from the base station (m).
    Baseline {
        /// The vector from the base station to the rover.
        vector: EnuVector,
        /// The base station, when the file names it.
        base: Option<EcefPosition>,
    },
}

impl PosPosition {
    /// The position in the Earth-fixed frame (m). `None` for a height above the geoid and
    /// for a vector from a base station that the file does not name: they have no such
    /// position. The vector of a named base station is turned at that station and added
    /// to it.
    ///
    /// # Examples
    ///
    /// ```
    /// use rtklib2_core::coord::{EcefPosition, EnuVector};
    /// use rtklib2_formats::pos::PosPosition;
    ///
    /// // 3 m up from a base station on the equator at longitude 0.
    /// let position = PosPosition::Baseline {
    ///     vector: EnuVector::from_raw([0.0, 0.0, 3.0]),
    ///     base: Some(EcefPosition::from_raw([6_378_137.0, 0.0, 0.0])),
    /// };
    /// let [x_m, y_m, z_m] = position.to_ecef().unwrap().into_array();
    /// assert!((x_m - 6_378_140.0).abs() < 1e-6 && y_m.abs() < 1e-6 && z_m.abs() < 1e-6);
    /// ```
    pub fn to_ecef(&self) -> Option<EcefPosition> {
        match *self {
            PosPosition::Geodetic(position) => Some(geodetic_to_ecef(&position)),
            PosPosition::Ecef(position) => Some(position),
            PosPosition::Baseline {
                vector,
                base: Some(base),
            } => {
                let offset = enu_to_ecef(&ecef_to_geodetic(&base), &vector).into_array();
                let mut position = base.into_array();
                for (axis, offset) in position.iter_mut().zip(offset) {
                    *axis += offset;
                }
                Some(EcefPosition::from_raw(position))
            }
            PosPosition::Baseline { base: None, .. } | PosPosition::AboveGeoid { .. } => None,
        }
    }
}

/// Standard deviations of three axes, in the unit of their value. The axes are x, y, z
/// for [`PosPosition::Ecef`], else east, north, up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosDeviations {
    /// Standard deviation of each axis.
    pub axes: [f64; 3],
    /// Signed roots of the covariances of the axes 1 and 2, 2 and 3, 3 and 1. `None`: the
    /// line has no such fields.
    pub cross: Option<[f64; 3]>,
}

impl PosDeviations {
    /// The covariance matrix of the three axes, in the order of the fields. A value of the
    /// file is the root of a covariance with the sign of the covariance, so each element
    /// is the value times its size. A line with no roots of covariances gives 0 for them.
    pub fn covariance(&self) -> [[f64; 3]; 3] {
        let square = |root: f64| root * root.abs();
        let [a, b, c] = self.axes.map(square);
        let [ab, bc, ca] = self.cross.unwrap_or_default().map(square);
        [[a, ab, ca], [ab, b, bc], [ca, bc, c]]
    }
}

/// Velocity of a record (m/s).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosVelocity {
    /// The components. The axes are x, y, z for [`PosPosition::Ecef`], else east, north,
    /// up.
    pub components: [f64; 3],
    /// Standard deviations of the components.
    pub deviations: Option<PosDeviations>,
}

/// Reader of a solution text file (`.pos`), one record per step, with constant memory.
///
/// Each line that the reader cannot read gives one error with its line number; the next
/// call reads on. After [`Error::Io`] the reader ends. See the [module](super)
/// documentation.
#[derive(Debug)]
pub struct PosReader<R> {
    lines: Lines<R>,
    buffer: Vec<u8>,
    /// The layout that the last header gives.
    layout: Option<Layout>,
    /// A legend line says that the heights of the next columns are above the geoid.
    above_geoid: bool,
    /// Base station of the last column line.
    base: Option<EcefPosition>,
    /// Number and text of a base station line that waits for its column line.
    base_line: Option<(usize, Vec<u8>)>,
    /// The item that [`PosReader::new`] read ahead.
    first: Option<Result<PosRecord, Error>>,
    /// An error of the last line that waits for the next call.
    pending: Option<Error>,
    /// The line in `buffer` is still to be read.
    replay: bool,
    done: bool,
}

impl PosReader<BufReader<File>> {
    /// Opens a file and reads its header, see [`PosReader::new`].
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the file cannot be opened or read.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, Error> {
        PosReader::new(BufReader::new(File::open(path)?))
    }
}

impl<R: BufRead> PosReader<R> {
    /// Reads the header: all lines up to the first record or the first line with an
    /// error. That item is the first one of the iterator.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] for a failed read. A line that is not valid is no error of this
    /// function.
    pub fn new(reader: R) -> Result<Self, Error> {
        let mut reader = PosReader {
            lines: Lines::new(reader),
            buffer: Vec::new(),
            layout: None,
            above_geoid: false,
            base: None,
            base_line: None,
            first: None,
            pending: None,
            replay: false,
            done: false,
        };
        reader.first = match reader.read_item() {
            Some(Err(Error::Io(error))) => return Err(Error::Io(error)),
            item => item,
        };
        Ok(reader)
    }

    /// The base station position of the header whose column line was read last: after
    /// [`PosReader::new`] the one of the first header. `None` when that header names no
    /// base station, or its line does not parse.
    pub fn base_position(&self) -> Option<EcefPosition> {
        self.base
    }

    fn read_item(&mut self) -> Option<Result<PosRecord, Error>> {
        if let Some(error) = self.pending.take() {
            return Some(Err(error));
        }
        while !self.done {
            let end = if std::mem::take(&mut self.replay) {
                LineEnd::Newline
            } else {
                match self.lines.read_bounded(&mut self.buffer, MAX_LINE_LENGTH) {
                    Ok(Some(end)) => end,
                    Ok(None) => {
                        self.done = true;
                        break;
                    }
                    Err(error) => {
                        self.done = true;
                        return Some(Err(Error::Io(error)));
                    }
                }
            };
            if let Some(item) = self.read_line(end) {
                return Some(item);
            }
        }
        None
    }

    /// The item of the line in `buffer`; `None` for a line that gives none.
    fn read_line(&mut self, end: LineEnd) -> Option<Result<PosRecord, Error>> {
        let line = self.lines.number();
        if self.buffer.starts_with(COMMENT.as_bytes()) {
            return self.read_comment(end).map(Err);
        }
        if end != LineEnd::TooLong && is_blank(&self.buffer) {
            return None;
        }
        let record = |reason| Some(Err(Error::Record { line, reason }));
        // Between the data lines of a GSI file stand block marks, site data and titles.
        if matches!(self.layout, Some(Layout::Gsi))
            && !self
                .buffer
                .iter()
                .find(|&&b| b != b' ')
                .is_some_and(u8::is_ascii_digit)
        {
            return None;
        }
        match end {
            LineEnd::TooLong => return record(REASON_TOO_LONG),
            LineEnd::EndOfFile => return record(REASON_NO_END),
            LineEnd::Newline => {}
        }
        if self.buffer.starts_with(GSI_START) {
            self.layout = Some(Layout::Gsi);
            self.above_geoid = false;
            self.base = None;
            self.base_line = None;
            return None;
        }
        if let Some(rest) = self.buffer.strip_prefix(b"$") {
            let nmea = NMEA_TALKERS.iter().any(|talker| rest.starts_with(talker));
            return record(if nmea { REASON_NMEA } else { REASON_STATUS });
        }
        let item = match &self.layout {
            None => {
                self.layout = Some(Layout::Columns(Columns {
                    above_geoid: std::mem::take(&mut self.above_geoid),
                    form: Form::Degrees,
                    dms: false,
                    zone: Zone::Gps,
                    separator: Vec::new(),
                }));
                self.replay = true;
                let reason = REASON_NO_COLUMN_LINE;
                return Some(Err(Error::Header { line, reason }));
            }
            Some(Layout::Columns(columns)) => parse_record(&self.buffer, columns, self.base),
            Some(Layout::Gsi) => parse_gsi(&self.buffer),
            Some(Layout::Unread(reason)) => Err(*reason),
        };
        Some(item.map_err(|reason| Error::Record { line, reason }))
    }

    /// Reads a comment line: column line, base station line or legend. The error of a
    /// header line that cannot be read.
    fn read_comment(&mut self, end: LineEnd) -> Option<Error> {
        let line = self.lines.number();
        let text = self.buffer.as_slice();
        let column = COLUMNS.iter().find(|column| label_has(text, column.0));
        let is_base = BASE_WORDS.iter().any(|word| label_has(text, word));
        if end != LineEnd::Newline {
            let reason = match end {
                LineEnd::TooLong if column.is_none() && !is_base => return None,
                LineEnd::TooLong => REASON_TOO_LONG,
                _ => REASON_NO_END,
            };
            if column.is_some() {
                self.layout = Some(Layout::Unread(reason));
                self.base = None;
                self.base_line = None;
            }
            return Some(Error::Header { line, reason });
        }
        if let Some(&(first, second, form, dms)) = column {
            let mut label_error = None;
            let above_geoid = std::mem::take(&mut self.above_geoid);
            let columns = column_line(text, first, second, form).map(|(columns, unknown)| {
                label_error = unknown.map(|reason| Error::Header { line, reason });
                Columns {
                    dms,
                    above_geoid,
                    ..columns
                }
            });
            self.base = None;
            let base_line = self.base_line.take();
            let error = match &columns {
                Err(reason) => Some(Error::Header { line, reason }),
                Ok(columns) => {
                    base_line.and_then(|(line, text)| match parse_base(&text, columns) {
                        Ok(base) => {
                            self.base = Some(base);
                            None
                        }
                        Err(reason) => Some(Error::Header { line, reason }),
                    })
                }
            };
            self.layout = Some(match columns {
                Ok(columns) => Layout::Columns(columns),
                Err(reason) => Layout::Unread(reason),
            });
            // Two errors of one column line: the base station line stands first.
            return match error {
                Some(error) => {
                    self.pending = label_error;
                    Some(error)
                }
                None => label_error,
            };
        }
        if is_base {
            self.base_line = Some((line, text.to_vec()));
        } else if text.starts_with(LEGEND_START) && label_has(text, GEOID_WORD) {
            self.above_geoid = true;
        }
        None
    }
}

impl<R: BufRead> Iterator for PosReader<R> {
    type Item = Result<PosRecord, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.first.take().or_else(|| self.read_item())
    }
}

impl<R: BufRead> FusedIterator for PosReader<R> {}

/// The columns of a column line with the position names `first` and `second`. The
/// separator is the text between these two names, without the blanks at its ends.
fn column_line(
    text: &[u8],
    first: &str,
    second: &str,
    form: Form,
) -> Result<(Columns, Option<&'static str>), &'static str> {
    let start = find(text, first.as_bytes()).map(|place| place + first.len());
    let after = start
        .and_then(|start| text.get(start..))
        .unwrap_or_default();
    let between = find(after, second.as_bytes()).and_then(|end| after.get(..end));
    let separator = trim_blanks(between.ok_or(REASON_SECOND_COLUMN)?).to_vec();
    let after_mark = text.get(COMMENT.len()..).unwrap_or_default();
    // With no blank after the label the separator ends it.
    let label = split_fields(after_mark, b"").next().unwrap_or_default();
    let label = split_fields(label, &separator).next().unwrap_or_default();
    let zone = TIME_LABELS.iter().find(|entry| entry.0 == label);
    let columns = Columns {
        form,
        dms: false,
        above_geoid: false,
        zone: zone.map_or(Zone::Gps, |entry| entry.1),
        separator,
    };
    Ok((columns, zone.is_none().then_some(REASON_TIME_SYSTEM)))
}

/// The bytes without the blanks (0x20) at both ends.
fn trim_blanks(text: &[u8]) -> &[u8] {
    let start = text.iter().position(|&b| b != b' ').unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|&b| b != b' ')
        .map_or(start, |i| i + 1);
    text.get(start..end).unwrap_or_default()
}

/// The base station of the line `text`: the numbers after its first `:`, in the form of
/// the column line.
fn parse_base(text: &[u8], columns: &Columns) -> Result<EcefPosition, &'static str> {
    let colon = text.iter().position(|&b| b == b':').ok_or(REASON_BASE)?;
    let numbers: Vec<f64> = split_fields(
        text.get(colon + 1..).unwrap_or_default(),
        &columns.separator,
    )
    .take(DMS_NUMBERS + 1)
    .map(|field| finite(field).ok_or(REASON_BASE))
    .collect::<Result<_, _>>()?;
    let ecef = columns.form == Form::Ecef;
    let values = match <[f64; DMS_NUMBERS]>::try_from(numbers.as_slice()) {
        // The count tells the form of the angles, also for a baseline column line.
        Ok(numbers) if !ecef => degrees_of(numbers).ok_or(REASON_BASE)?,
        _ => <[f64; POSITION_NUMBERS]>::try_from(numbers).map_err(|_| REASON_BASE)?,
    };
    if ecef {
        Ok(EcefPosition::from_raw(values))
    } else {
        geodetic(values).map(|position| geodetic_to_ecef(&position))
    }
}

/// Latitude, longitude (degrees) and height of the seven numbers of a position in
/// degrees, minutes and seconds.
fn degrees_of([d1, m1, s1, d2, m2, s2, height]: [f64; DMS_NUMBERS]) -> Option<[f64; 3]> {
    Some([angle(d1, m1, s1)?, angle(d2, m2, s2)?, height])
}

/// An angle in degrees. The degrees are whole and carry the sign, also `-0`; minutes and
/// seconds are from 0 to below 60.
fn angle(degrees: f64, minutes: f64, seconds: f64) -> Option<f64> {
    let range = 0.0..SEXAGESIMAL;
    if degrees.fract() != 0.0 || !range.contains(&minutes) || !range.contains(&seconds) {
        return None;
    }
    let sign = if degrees.is_sign_negative() {
        -1.0
    } else {
        1.0
    };
    Some(sign * (degrees.abs() + minutes / SEXAGESIMAL + seconds / SECONDS_PER_DEGREE))
}

/// The fields of a line. With an empty `separator` they are separated by blanks. Else
/// each field loses its outer blanks, two separators in a row make an empty field, and a
/// separator at the end of the line makes none.
fn split_fields<'a>(line: &'a [u8], separator: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    let blank = separator.is_empty();
    let cut: &[u8] = if blank { b" " } else { separator };
    let mut rest = Some(line);
    std::iter::from_fn(move || {
        let text = rest?;
        if let Some(at) = find(text, cut) {
            rest = text.get(at + cut.len()..);
            text.get(..at).map(trim_blanks)
        } else {
            rest = None;
            Some(trim_blanks(text)).filter(|last| !last.is_empty())
        }
    })
    .filter(move |field| !(blank && field.is_empty()))
}

/// A finite number that is the whole field.
fn finite(field: &[u8]) -> Option<f64> {
    parse_number(field).ok().flatten()
}

/// A number that is the whole field, also NaN or infinite.
fn number(field: &[u8]) -> Result<f64, &'static str> {
    let word = NOT_FINITE_WORDS
        .iter()
        .any(|word| field.eq_ignore_ascii_case(word));
    let value = if word {
        std::str::from_utf8(field).ok().and_then(|t| t.parse().ok())
    } else {
        finite(field)
    };
    value.ok_or(REASON_NUMBER)
}

/// A whole number from 0 to `max`.
fn whole(field: &[u8], max: f64) -> Option<f64> {
    finite(field).filter(|value| value.fract() == 0.0 && (0.0..=max).contains(value))
}

/// The next field as a number, when the line has one.
fn optional<'a>(fields: &mut impl Iterator<Item = &'a [u8]>) -> Result<Option<f64>, &'static str> {
    fields.next().map(number).transpose()
}

/// The next three numbers; `None` when the line ends before them.
fn group<'a>(
    fields: &mut impl Iterator<Item = &'a [u8]>,
) -> Result<Option<[f64; 3]>, &'static str> {
    let mut values = [0.0; 3];
    for (place, value) in values.iter_mut().enumerate() {
        match fields.next() {
            Some(field) => *value = number(field)?,
            None if place == 0 => return Ok(None),
            None => return Err(REASON_GROUP),
        }
    }
    Ok(Some(values))
}

/// Values of the file in the order of the axes of the record: the degree form has north
/// before east.
fn axes([a, b, c]: [f64; 3], form: Form) -> [f64; 3] {
    match form {
        Form::Degrees => [b, a, c],
        Form::Ecef | Form::Baseline => [a, b, c],
    }
}

/// Three deviations and their three roots, in the order of the axes of the record.
fn deviations<'a>(
    fields: &mut impl Iterator<Item = &'a [u8]>,
    form: Form,
) -> Result<Option<PosDeviations>, &'static str> {
    let Some(values) = group(fields)? else {
        return Ok(None);
    };
    // The roots of the degree form are ne, eu, un; the axes need en, nu, ue.
    let cross = group(fields)?.map(|c| match form {
        Form::Degrees => [c[0], c[2], c[1]],
        Form::Ecef | Form::Baseline => c,
    });
    Ok(Some(PosDeviations {
        axes: axes(values, form),
        cross,
    }))
}

/// The record of a data line.
fn parse_record(
    line: &[u8],
    columns: &Columns,
    base: Option<EcefPosition>,
) -> Result<PosRecord, &'static str> {
    let form = columns.form;
    let mut fields = split_fields(line, &columns.separator);
    let time = line_time(&mut fields, &columns.separator)?;
    let time = columns.zone.to_gps(time);

    let mut axis = || fields.next().and_then(finite).ok_or(REASON_POSITION);
    let values = if columns.dms {
        let numbers = [
            axis()?,
            axis()?,
            axis()?,
            axis()?,
            axis()?,
            axis()?,
            axis()?,
        ];
        degrees_of(numbers).ok_or(REASON_POSITION)?
    } else {
        [axis()?, axis()?, axis()?]
    };
    let position = match form {
        Form::Degrees if columns.above_geoid => {
            let [latitude_rad, longitude_rad, height_m] = geodetic(values)?.into_array();
            PosPosition::AboveGeoid {
                latitude_rad,
                longitude_rad,
                height_m,
            }
        }
        Form::Degrees => PosPosition::Geodetic(geodetic(values)?),
        Form::Ecef => PosPosition::Ecef(EcefPosition::from_raw(values)),
        Form::Baseline => PosPosition::Baseline {
            vector: EnuVector::from_raw(values),
            base,
        },
    };
    let quality = fields
        .next()
        .map(|field| whole(field, f64::from(u8::MAX)).ok_or(REASON_QUALITY))
        .transpose()?;
    let satellites = fields
        .next()
        .map(|field| whole(field, f64::from(u32::MAX)).ok_or(REASON_SATELLITES))
        .transpose()?;
    let deviations_of_position = deviations(&mut fields, form)?;
    let age = optional(&mut fields)?;
    let ratio = optional(&mut fields)?;
    let velocity = match group(&mut fields)? {
        Some(values) => Some(PosVelocity {
            components: axes(values, form),
            deviations: deviations(&mut fields, form)?,
        }),
        None => None,
    };
    Ok(PosRecord {
        time,
        position,
        quality: quality.map(|q| q as u8),
        satellites: satellites.map(|n| n as usize),
        deviations: deviations_of_position,
        age,
        ratio,
        velocity,
    })
}

/// The time of a data line as the line says it: a date and a time of day when the first
/// field holds `/`, else week and time of week. A date and its time are two fields with
/// blank separators, else one field with a blank inside.
fn line_time<'a>(
    fields: &mut impl Iterator<Item = &'a [u8]>,
    separator: &[u8],
) -> Result<Time, &'static str> {
    let first = fields.next().ok_or(REASON_TIME)?;
    if !first.contains(&b'/') {
        let week = whole(first, MAX_WEEK).ok_or(REASON_TIME)?;
        let tow = fields
            .next()
            .and_then(finite)
            .filter(|tow| (0.0..SECS_PER_WEEK).contains(tow))
            .ok_or(REASON_TIME)?;
        return Time::from_gps_week(week as i32, tow).map_err(|_| REASON_TIME);
    }
    let (date, clock) = if separator.is_empty() {
        (first, fields.next().ok_or(REASON_CALENDAR)?)
    } else {
        let blank = first
            .iter()
            .position(|&b| b == b' ')
            .ok_or(REASON_CALENDAR)?;
        let (date, clock) = first.split_at(blank);
        (date, trim_blanks(clock))
    };
    let date: Vec<&[u8]> = date.split(|&b| b == b'/').collect();
    calendar_time(&date, clock)
}

/// The time of the three numbers of a date and of a text `hh:mm:ss.sss`.
fn calendar_time(date: &[&[u8]], clock: &[u8]) -> Result<Time, &'static str> {
    let clock: Vec<&[u8]> = clock.split(|&b| b == b':').collect();
    let whole_fields = date.iter().chain(&clock).all(|part| finite(part).is_some());
    if date.len() != CALENDAR_PARTS || clock.len() != CALENDAR_PARTS || !whole_fields {
        return Err(REASON_CALENDAR);
    }
    parse_time(&[date, &clock].concat().join(&b' ')).map_err(|_| REASON_CALENDAR)
}

/// The record of a GSI data line: date, time of day and x, y, z. The rest of the line is
/// not read. The time of the line minus 12 hours is taken as GPS time.
fn parse_gsi(line: &[u8]) -> Result<PosRecord, &'static str> {
    let mut fields = split_fields(line, b"");
    let mut next = |reason| fields.next().ok_or(reason);
    let date = [
        next(REASON_CALENDAR)?,
        next(REASON_CALENDAR)?,
        next(REASON_CALENDAR)?,
    ];
    let time = calendar_time(&date, next(REASON_CALENDAR)?)? - GSI_TIME_OFFSET_S;
    let mut axis = || {
        next(REASON_POSITION)
            .ok()
            .and_then(finite)
            .ok_or(REASON_POSITION)
    };
    let position = EcefPosition::from_raw([axis()?, axis()?, axis()?]);
    Ok(PosRecord {
        time,
        position: PosPosition::Ecef(position),
        quality: Some(GSI_QUALITY),
        satellites: None,
        deviations: None,
        age: None,
        ratio: None,
        velocity: None,
    })
}

/// Latitude and longitude in degrees and a height as a position in radians.
fn geodetic([latitude, longitude, height]: [f64; 3]) -> Result<Geodetic, &'static str> {
    if latitude.abs() > MAX_LATITUDE_DEG || longitude.abs() > MAX_LONGITUDE_DEG {
        return Err(REASON_ANGLE_RANGE);
    }
    Ok(Geodetic::from_raw([
        latitude * RADIANS_PER_DEGREE,
        longitude * RADIANS_PER_DEGREE,
        height,
    ]))
}

#[cfg(test)]
mod tests;
