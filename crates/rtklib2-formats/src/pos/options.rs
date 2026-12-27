// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The options of the writer of solution files.

use rtklib2_core::coord::EcefPosition;

/// Decimals of the seconds of a solution line when nothing else is set.
/// RTKLIB-EX value.
const DEFAULT_TIME_DECIMALS: usize = 3;

/// The position columns of a `.pos` file (option `out-solformat` of RTKLIB).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PosForm {
    /// Latitude, longitude and height, WGS84 (value `llh`). The height is above the
    /// ellipsoid or above the geoid, see [`PosOptions::height`].
    #[default]
    Geodetic,
    /// X, y and z in ECEF (value `xyz`).
    Ecef,
    /// East, north and up from the base station (value `enu`).
    Baseline,
    /// NMEA 0183 sentences in place of lines (value `nmea`): RMC, GGA and GST for each
    /// solution, and GSA and GSV from
    /// [`PosWriter::write_satellites`](super::PosWriter::write_satellites). The file has no
    /// header, no legend and no option lines; times are UTC and positions latitude and
    /// longitude. The other options of the columns have no effect.
    Nmea,
}

/// The height of the position columns of [`PosForm::Geodetic`] (option `out-height` of
/// RTKLIB).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PosHeight {
    /// Height above the WGS84 ellipsoid (value `ellipsoidal`).
    #[default]
    Ellipsoidal,
    /// Height above the geoid (value `geodetic`): the height above the ellipsoid minus
    /// [`geoid_height`](rtklib2_core::geoid::geoid_height), the built-in model of RTKLIB-EX.
    Geodetic,
}

/// How latitude and longitude print (option `out-degform` of RTKLIB).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PosAngleForm {
    /// Degrees with 9 decimals (value `deg`).
    #[default]
    Degrees,
    /// Degrees, minutes and seconds with 5 decimals (value `dms`).
    DegreesMinutesSeconds,
}

/// The time system of the times of a `.pos` file (option `out-timesys` of RTKLIB).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PosTimeSystem {
    /// GPS time (value `gpst`).
    #[default]
    Gps,
    /// UTC (value `utc`): GPS time minus the leap seconds.
    Utc,
    /// Japan Standard Time (value `jst`): UTC plus 9 hours.
    Jst,
}

/// How a `.pos` line prints its time (option `out-timeform` of RTKLIB).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PosTimeForm {
    /// Week and time of week (value `tow`).
    #[default]
    Week,
    /// Date and time of day (value `hms`), at most 12 decimals.
    Calendar,
}

/// The options of [`PosWriter`](super::PosWriter). The default is the form that
/// `rnx2rtkp` writes with no option.
///
/// The struct is `#[non_exhaustive]`: start from [`PosOptions::default`] and set the
/// fields by assignment.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PosOptions {
    /// Position columns (option `out-solformat`).
    pub form: PosForm,
    /// Height of the solution lines of [`PosForm::Geodetic`], also in degrees, minutes and
    /// seconds (option `out-height`). The other forms do not use it, and the height of the
    /// line `ref pos` is always above the ellipsoid, as in RTKLIB-EX.
    pub height: PosHeight,
    /// Degrees with decimals, or degrees, minutes and seconds (option `out-degform`).
    /// It acts on the latitude and longitude of [`PosForm::Geodetic`] and of the base
    /// station line.
    pub angle_form: PosAngleForm,
    /// Time system of the times (option `out-timesys`). The week and the time of week in
    /// the header lines `obs start` and `obs end` stay GPS time.
    pub time_system: PosTimeSystem,
    /// Week and time of week, or date and time of day (option `out-timeform`).
    pub time_form: PosTimeForm,
    /// Decimals of the seconds (option `out-timendec`); more than 20 counts as 20. The
    /// date and time form prints at most 12, but its column name has the width of the
    /// given number.
    pub time_decimals: usize,
    /// Text between two fields (option `out-fieldsep`). An empty text is one blank, the
    /// two characters `\t` (backslash, t) are a tab, any other text is written as it is.
    /// The date and the time of day keep one blank between them.
    ///
    /// A separator that holds a digit, a sign, a point, `/`, `:`, a letter or a line end
    /// can give a file that no reader can read back. The writer does not check this.
    pub separator: String,
    /// Velocity columns after the ratio (option `out-outvel`): north, east, up, or x, y,
    /// z with [`PosForm::Ecef`], or east, north, up of the base station with
    /// [`PosForm::Baseline`], and their six deviations. A solution without a velocity
    /// prints nine zeros.
    pub velocity: bool,
    /// Largest standard deviation of a solution line, m (option `out-maxsolstd`). A
    /// solution whose largest deviation of x, y and z is above it gives no line. The
    /// comparison is made before the rounding to the printed decimals and with the `f64`
    /// covariance (known difference K10 of the module `rtklib2_formats::pos`), so a
    /// deviation that equals the limit within single precision can fall on the other side
    /// than in RTKLIB-EX. `None`, 0, a negative number and NaN are no limit.
    pub max_deviation: Option<f64>,
    /// Interval of RMC, GGA and GST in [`PosForm::Nmea`], s (option `out-nmeaintv1`). 0
    /// writes every solution, a positive number those whose time of week is within 0.025
    /// s of a multiple of it, a number below 0 writes none. A time mark is written
    /// whatever a positive number says (known difference KD-NM3 of the module
    /// `rtklib2_formats::pos`).
    pub nmea_interval: f64,
    /// Interval of GSA and GSV in [`PosForm::Nmea`], s (option `out-nmeaintv2`), as
    /// [`PosOptions::nmea_interval`].
    pub nmea_satellite_interval: f64,
    /// The base station (ECEF, m; options `-r` and `-l` of `rnx2rtkp`): the header line
    /// `ref pos` and the origin of [`PosForm::Baseline`]. The line is written when a
    /// base is set, also without a header. RTKLIB writes it for DGPS, kinematic, static,
    /// static-start and fixed runs only, so leave `base` empty for a single point,
    /// moving-base or PPP file. Its height is above the ellipsoid.
    pub base: Option<EcefPosition>,
    /// Lines after the input files, each written after `% `. The writer takes them as
    /// given; with option `out-outopt` they are those of
    /// [`OptionSet::option_lines`](crate::options::OptionSet::option_lines).
    pub option_lines: Vec<String>,
}

impl Default for PosOptions {
    fn default() -> PosOptions {
        PosOptions {
            form: PosForm::default(),
            height: PosHeight::default(),
            angle_form: PosAngleForm::default(),
            time_system: PosTimeSystem::default(),
            time_form: PosTimeForm::default(),
            time_decimals: DEFAULT_TIME_DECIMALS,
            separator: String::new(),
            velocity: false,
            max_deviation: None,
            nmea_interval: 0.0,
            nmea_satellite_interval: 0.0,
            base: None,
            option_lines: Vec::new(),
        }
    }
}
