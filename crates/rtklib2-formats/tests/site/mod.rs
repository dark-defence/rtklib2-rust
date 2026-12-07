//! The site point check of task RR-145: the format of the site file, the measure of the
//! distance of a solution from the site point, the bands, the rule and the count line.
//!
//! The site file is `testdata-local/site/<set>.txt`. It is ignored by Git and holds one
//! private point: the antenna point of a local data set. Its format:
//!
//! * ASCII text. Lines are split at LF; a CR before the LF is dropped.
//! * A line is skipped when it is empty or blank, or when its first character that is
//!   not blank is `#`. A comment may name the sources; it never goes to Jira.
//! * Every other line has exactly 2 fields, split at blanks or tabs: a key and a number.
//! * Keys, each exactly once, in any order: `latitude_deg` (WGS84 latitude in decimal
//!   degrees, north positive, -90 to 90), `longitude_deg` (WGS84 longitude in decimal
//!   degrees, east positive, -180 to 180) and `ellipsoidal_height_m` (the height above the
//!   WGS84 ellipsoid in m, -1000 to 10000; it is not the height above sea level).
//! * A number is what `f64::from_str` takes, and it must be finite. A value on a limit is
//!   accepted.
//! * Template for the writer of the file (4 lines): `# antenna point of zedf9p_20261205
//!   (RR-145)`, `latitude_deg <degrees>`, `longitude_deg <degrees>`,
//!   `ellipsoidal_height_m <metres>`.
//!
//! This module owns the format, the parser, the measure, the bands, the rule and the
//! count line. No item prints, and no item has `panic!`, `assert!`, `unwrap` or `expect`:
//! the caller (`tests/ubx_reference.rs`) prints and panics with fixed texts, so a failing
//! local test cannot show a value. The types derive no `Debug`.
//!
//! The check finds only gross errors. It gives no accuracy figure: the error of the site
//! point is not verified (RR-145).

// Each test crate uses a part of this module.
#![allow(dead_code)]

use rtklib2_core::coord::{ecef_to_enu, geodetic_to_ecef};

/// The key of the latitude line of the site file.
pub const LATITUDE_KEY: &str = "latitude_deg";
/// The key of the longitude line of the site file.
pub const LONGITUDE_KEY: &str = "longitude_deg";
/// The key of the height line of the site file.
pub const HEIGHT_KEY: &str = "ellipsoidal_height_m";

/// The largest absolute latitude (degrees). A check of the unit and of typing errors
/// (D7 of RR-145).
pub const LATITUDE_LIMIT_DEG: f64 = 90.0;
/// The largest absolute longitude (degrees). A check of the unit and of typing errors
/// (D7 of RR-145).
pub const LONGITUDE_LIMIT_DEG: f64 = 180.0;
/// The smallest ellipsoidal height (m). A check of the unit and of typing errors (D7 of
/// RR-145).
pub const HEIGHT_MIN_M: f64 = -1000.0;
/// The largest ellipsoidal height (m). A check of the unit and of typing errors (D7 of
/// RR-145).
pub const HEIGHT_MAX_M: f64 = 10000.0;

/// The point of the site: WGS84 latitude and longitude in degrees and the height above the
/// WGS84 ellipsoid in m.
#[derive(Clone, Copy, PartialEq)]
pub struct SitePoint {
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    /// The ellipsoidal height (m).
    pub height_m: f64,
}

/// The reason why a site file has a wrong format (one per bad case of the parser).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SiteFormat {
    /// A line does not have 2 fields.
    Fields,
    /// A key is none of the three keys (the match is case sensitive).
    UnknownKey,
    /// A key is there two times.
    Twice,
    /// A key is missing.
    Missing,
    /// A value is not a number.
    Number,
    /// A value is not finite.
    NotFinite,
    /// A value is outside its closed range.
    Range,
}

/// Parses the text of a site file (the format is in the doc of this module). The first bad
/// line gives the error; a key that is not there gives `Missing` after the last line.
pub fn parse_site_point(text: &str) -> Result<SitePoint, SiteFormat> {
    // The places: latitude, longitude, height.
    let mut values: [Option<f64>; 3] = [None; 3];
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [key, number] = fields[..] else {
            return Err(SiteFormat::Fields);
        };
        let (place, low, high) = match key {
            LATITUDE_KEY => (0, -LATITUDE_LIMIT_DEG, LATITUDE_LIMIT_DEG),
            LONGITUDE_KEY => (1, -LONGITUDE_LIMIT_DEG, LONGITUDE_LIMIT_DEG),
            HEIGHT_KEY => (2, HEIGHT_MIN_M, HEIGHT_MAX_M),
            _ => return Err(SiteFormat::UnknownKey),
        };
        if values[place].is_some() {
            return Err(SiteFormat::Twice);
        }
        let Ok(value) = number.parse::<f64>() else {
            return Err(SiteFormat::Number);
        };
        if !value.is_finite() {
            return Err(SiteFormat::NotFinite);
        }
        if value < low || value > high {
            return Err(SiteFormat::Range);
        }
        values[place] = Some(value);
    }
    let [Some(latitude_deg), Some(longitude_deg), Some(height_m)] = values else {
        return Err(SiteFormat::Missing);
    };
    Ok(SitePoint {
        latitude_deg,
        longitude_deg,
        height_m,
    })
}

/// The distance of a position from the site point, in m, in the local frame of the site
/// point.
#[derive(Clone, Copy, PartialEq)]
pub struct PositionError {
    pub horizontal_m: f64,
    pub vertical_m: f64,
}

/// The measure of D4 of RR-145: the ECEF position of the point (`geodetic_to_ecef`, C
/// `pos2ecef`), the difference of the solution position and the point, the local frame
/// (east, north, up) at the site point (`ecef_to_enu`, C `ecef2enu`), then the horizontal
/// distance `e.hypot(n)` and the vertical distance `u.abs()`.
///
/// The three lines of the difference and the frame are a copy of `enu_offset` of
/// `crates/rtklib2-gui/src/history.rs`: that item is `pub(crate)` in a program crate and a
/// test of this crate cannot call it (D4 of RR-145 accepts the copy).
pub fn position_error(point: &SitePoint, position: &[f64; 3]) -> PositionError {
    let geodetic = [
        point.latitude_deg.to_radians(),
        point.longitude_deg.to_radians(),
        point.height_m,
    ];
    let truth = geodetic_to_ecef(&geodetic);
    let difference = [
        position[0] - truth[0],
        position[1] - truth[1],
        position[2] - truth[2],
    ];
    let [east, north, up] = ecef_to_enu(&geodetic, &difference);
    PositionError {
        horizontal_m: east.hypot(north),
        vertical_m: up.abs(),
    }
}

/// The upper edges of the bands of the count line (m). They include the three bounds of the
/// rule (`HORIZONTAL_BOUND_M`, `VERTICAL_BOUND_M`, `MAX_ERROR_M`), so the counts show each
/// rule (D6 of RR-145).
pub const BAND_EDGES_M: [f64; 7] = [5.0, 10.0, 20.0, 30.0, 60.0, 100.0, 300.0];

/// The number of bands: one below each edge and one above the last edge.
pub const BANDS: usize = 8;

/// The band of an error: the place of the first edge with `error_m <= edge`. An error above
/// the last edge, NaN and infinity go to the last band. So a band holds lower < e <= upper.
pub fn band_of(error_m: f64) -> usize {
    BAND_EDGES_M
        .iter()
        .position(|edge| error_m <= *edge)
        .unwrap_or(BANDS - 1)
}

/// The number of errors in each band.
pub fn band_counts(errors_m: &[f64]) -> [u64; BANDS] {
    let mut counts = [0; BANDS];
    for error in errors_m {
        counts[band_of(*error)] += 1;
    }
    counts
}

/// The horizontal bound (m) of the share rule (D5 of RR-145).
pub const HORIZONTAL_BOUND_M: f64 = 30.0;
/// The vertical bound (m) of the share rule (D5 of RR-145).
pub const VERTICAL_BOUND_M: f64 = 60.0;
/// The largest error (m) of any solved epoch on each axis (D5 of RR-145).
pub const MAX_ERROR_M: f64 = 300.0;
/// The share (percent) of the solved epochs that must be within a bound (D5 of RR-145).
pub const SHARE_PERCENT: u64 = 95;
/// All (percent), the factor of the share rule in whole numbers (D5 of RR-145).
pub const ALL_PERCENT: u64 = 100;

/// The rule that a set of band counts breaks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SiteRule {
    /// No solved epoch.
    Empty,
    /// The two axes count other numbers of epochs.
    Counts,
    /// Too few solved epochs within the horizontal bound.
    Horizontal95,
    /// Too few solved epochs within the vertical bound.
    Vertical95,
    /// A solved epoch is above the largest horizontal error.
    HorizontalMax,
    /// A solved epoch is above the largest vertical error.
    VerticalMax,
}

/// The number of epochs whose band has an upper edge of at most `bound_m`.
fn within(counts: &[u64; BANDS], bound_m: f64) -> u64 {
    BAND_EDGES_M
        .iter()
        .zip(counts)
        .filter(|(edge, _)| **edge <= bound_m)
        .map(|(_, count)| *count)
        .sum()
}

/// The rule of D5 of RR-145 on the band counts of the two axes, in this order: `Empty`,
/// `Counts`, `Horizontal95`, `Vertical95`, `HorizontalMax`, `VerticalMax`. The share rule
/// in whole numbers is `ALL_PERCENT * within >= SHARE_PERCENT * solved`.
pub fn check_site_bands(
    horizontal: &[u64; BANDS],
    vertical: &[u64; BANDS],
) -> Result<(), SiteRule> {
    let solved: u64 = horizontal.iter().sum();
    if solved == 0 {
        return Err(SiteRule::Empty);
    }
    if vertical.iter().sum::<u64>() != solved {
        return Err(SiteRule::Counts);
    }
    if ALL_PERCENT * within(horizontal, HORIZONTAL_BOUND_M) < SHARE_PERCENT * solved {
        return Err(SiteRule::Horizontal95);
    }
    if ALL_PERCENT * within(vertical, VERTICAL_BOUND_M) < SHARE_PERCENT * solved {
        return Err(SiteRule::Vertical95);
    }
    if horizontal[BANDS - 1] != 0 {
        return Err(SiteRule::HorizontalMax);
    }
    if vertical[BANDS - 1] != 0 {
        return Err(SiteRule::VerticalMax);
    }
    Ok(())
}

/// The count line of a run: `site <run> solved <n> horizontal <8 counts> vertical <8
/// counts>`, with one blank between the words. `<n>` is the sum of the horizontal counts.
pub fn site_line(run: &str, horizontal: &[u64; BANDS], vertical: &[u64; BANDS]) -> String {
    let join = |counts: &[u64; BANDS]| {
        counts
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let solved: u64 = horizontal.iter().sum();
    format!(
        "site {run} solved {solved} horizontal {} vertical {}",
        join(horizontal),
        join(vertical)
    )
}

/// The path of the site file of a data set, relative to the local folder (the way of the
/// helpers of `tests/local_record/mod.rs`).
pub fn site_point_relative(set: &str) -> String {
    format!("site/{set}.txt")
}
