// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! The RMC sentence: time, position, speed and course of a solution.

use super::{TALKER, finish, position_fields, time_text, utc_fields};
use alloc::format;
use alloc::string::String;
use rtklib2_core::coord::{EcefVector, EnuVector, ecef_to_enu, ecef_to_geodetic};
use rtklib2_core::spp::{Solution, SolutionStatus};

/// Metres per second of one knot.
/// RTKLIB-EX value.
const KNOT: f64 = 0.514_444_444;

/// Speed (m/s) from which the course follows the velocity.
/// RTKLIB-EX value.
const COURSE_SPEED: f64 = 1.0;

/// Writes RMC sentences and holds the course between them.
///
/// Below 1 m/s the velocity gives no usable direction, so the sentence repeats the course
/// of the last faster solution (0 at the start). Each writer holds its own course, so two
/// outputs do not mix (known difference KD-NM1 of [`crate::nmea`]).
#[derive(Clone, Debug, Default)]
pub struct RmcWriter {
    course: f64,
}

impl RmcWriter {
    /// A writer with course 0.
    pub fn new() -> RmcWriter {
        RmcWriter::default()
    }

    /// A writer that starts with `degrees` as its held course, for example that of another
    /// writer ([`RmcWriter::course`]).
    pub fn with_course(degrees: f64) -> RmcWriter {
        RmcWriter { course: degrees }
    }

    /// The held course (deg).
    pub fn course(&self) -> f64 {
        self.course
    }

    /// The RMC sentence of `solution`, with check sum and CR LF.
    ///
    /// Fields: time of day of UTC `hhmmss.ss`; `A`; latitude `ddmm.mmmmmmm` and its
    /// letter; longitude `dddmm.mmmmmmm` and its letter; speed (knots); course (deg); date
    /// `ddmmyy`; magnetic variation 0.0 and `E`; mode letter (`A` single, `D`
    /// differential and SBAS, `R` float and fixed RTK, `P` precise point); `V`. The speed
    /// is the length of the whole velocity, as RTKLIB-EX takes it. A solution without
    /// velocity counts as speed 0. The second is carried from 0.995 before the date is
    /// made. A course that would print as 360.00 prints as 0.00 (known difference KD-NM2
    /// of [`crate::nmea`]).
    ///
    /// ```
    /// use rtklib2_core::coord::EcefPosition;
    /// use rtklib2_core::spp::{Solution, SolutionStatus};
    /// use rtklib2_core::time::Time;
    /// use rtklib2_formats::nmea::RmcWriter;
    ///
    /// let solution = Solution {
    ///     time: Time::from_gps_week(2000, 100.0)?,
    ///     position: EcefPosition::from_raw([6_378_137.0, 0.0, 0.0]),
    ///     covariance: [[0.0; 3]; 3],
    ///     clock_bias: 0.0,
    ///     time_offsets: Vec::new(),
    ///     status: SolutionStatus::Single,
    ///     satellites: 7,
    ///     age: None,
    ///     ratio: None,
    ///     raim_excluded: None,
    ///     velocity: None,
    /// };
    /// let text = RmcWriter::new().sentence(&solution);
    /// assert!(text.starts_with("$GPRMC,000122.00,A,"));
    /// # Ok::<(), rtklib2_core::Error>(())
    /// ```
    pub fn sentence(&mut self, solution: &Solution) -> String {
        let utc = utc_fields(solution.time);
        let geodetic = ecef_to_geodetic(&solution.position);
        let velocity = solution.velocity.map_or([0.0; 3], |v| v.ecef);
        let enu = ecef_to_enu(&geodetic, &EcefVector::from_raw(velocity));
        let speed = ground_speed(&enu);
        if speed >= COURSE_SPEED {
            let [east, north, _] = enu.into_array();
            let course = east.atan2(north).to_degrees();
            self.course = if course < 0.0 { course + 360.0 } else { course };
        }
        let mut course = format!("{:.2}", self.course);
        if course == "360.00" {
            course = String::from("0.00");
        }
        let body = format!(
            "{TALKER}RMC,{time},A,{position},{knots:.2},{course},{day:02.0}{month:02.0}{year:02},\
             0.0,E,{mode},V",
            time = time_text(utc.hour(), utc.minute(), utc.second()),
            position = position_fields(
                geodetic.latitude_rad().to_degrees(),
                geodetic.longitude_rad().to_degrees()
            ),
            knots = speed / KNOT,
            day = utc.day(),
            month = utc.month(),
            year = utc.year() as i64 % 100,
            mode = mode_letter(solution.status),
        );
        finish(&body)
    }
}

/// Writes the RMC sentence for an epoch without a solution: all 13 fields empty.
pub fn rmc_empty() -> String {
    finish(&format!("{TALKER}RMC,,,,,,,,,,,,,"))
}

/// Speed of the sentence (m/s): the length of the whole velocity, summed up, north, east
/// as RTKLIB-EX does.
fn ground_speed(velocity: &EnuVector) -> f64 {
    velocity
        .into_array()
        .into_iter()
        .rev()
        .fold(0.0, |sum, v| sum + v * v)
        .sqrt()
}

/// Mode letter of the sentence for a solution status.
fn mode_letter(status: SolutionStatus) -> &'static str {
    match status {
        SolutionStatus::Dgps | SolutionStatus::Sbas => "D",
        SolutionStatus::Float | SolutionStatus::Fix => "R",
        SolutionStatus::Ppp => "P",
        // Single, and a status that this version does not know.
        _ => "A",
    }
}
