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
///
/// Known difference KD-NM5, speed over ground. RTKLIB-EX takes the length of the whole
/// velocity, vertical part included, for the speed and for the limit of 1 m/s below which
/// the course is held. Here both use the horizontal part.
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
    /// letter; longitude `dddmm.mmmmmmm` and its letter; speed (knots); course (deg);
    /// date `ddmmyy`; magnetic variation 0.0 and `E`; mode letter (`A` single, `D`
    /// differential and SBAS, `F` float RTK, `R` fixed RTK, `P` precise point); `V`. The
    /// speed is the horizontal part of the velocity (known difference KD-NM5). A solution
    /// without velocity counts as speed 0. The second is carried from 0.995 before the
    /// date is made. A course that would print as 360.00 prints as 0.00 (known difference
    /// KD-NM2 of [`crate::nmea`]).
    ///
    /// Known difference KD-NM4, mode letter of a float solution. RTKLIB-EX prints `R` for
    /// a float and for a fixed RTK solution. Here a float solution prints `F`. In the
    /// mode field of NMEA 0183 `R` means RTK with fixed integers and `F` RTK with float
    /// ambiguities (field list read in "NMEA Revealed" of the gpsd project). The GGA
    /// sentence of the same solution has quality 5 for float and 4 for fixed.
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

/// Speed of the sentence (m/s): the horizontal part of the velocity.
fn ground_speed(velocity: &EnuVector) -> f64 {
    let [east, north, _] = velocity.into_array();
    (north * north + east * east).sqrt()
}

/// Mode letter of the sentence for a solution status.
fn mode_letter(status: SolutionStatus) -> &'static str {
    match status {
        SolutionStatus::Dgps | SolutionStatus::Sbas => "D",
        SolutionStatus::Float => "F",
        SolutionStatus::Fix => "R",
        SolutionStatus::Ppp => "P",
        // Single, and a status that this version does not know.
        _ => "A",
    }
}

#[cfg(test)]
mod tests {
    // Source of the expected values: the RMC writer of RTKLIB-EX (source, read), worked by
    // hand. A test of a known difference takes its values from the rule of rtklib2.
    use super::super::test_solution::solution;
    use super::*;

    /// Fields of a sentence.
    fn fields(text: &str) -> Vec<&str> {
        text.trim_end().split(['*', ',']).collect()
    }

    /// The course of a velocity of 5 m/s in the north, east, south and west direction. At
    /// latitude 0 and longitude 0 east is ECEF y, north ECEF z. By hand: 5 m/s is
    /// 9.7192 knots.
    #[test]
    fn course_of_four_directions() {
        for (east, north, course) in [
            (0.0, 5.0, "0.00"),
            (5.0, 0.0, "90.00"),
            (0.0, -5.0, "180.00"),
            (-5.0, 0.0, "270.00"),
        ] {
            let mut solution = solution();
            solution.set_velocity(east, north, 0.0);
            let text = RmcWriter::new().sentence(&solution.0);
            assert_eq!(&fields(&text)[7..9], ["9.72", course]);
        }
    }

    /// The speed is the horizontal part: 3, 4 and 12 m/s (east, north, up) give 5 m/s,
    /// 9.72 knots. A course is held below 1 m/s; a new writer holds 0; a writer keeps the
    /// course of its start.
    #[test]
    fn course_is_held_below_one_metre_a_second() {
        let mut writer = RmcWriter::new();
        let mut moving = solution();
        moving.set_velocity(3.0, 4.0, 12.0);
        let text = writer.sentence(&moving.0);
        assert_eq!(&fields(&text)[7..9], ["9.72", "36.87"]);
        // A fast climb with a horizontal speed of 0.5 m/s keeps the course.
        let mut slow = solution();
        slow.set_velocity(0.3, 0.4, 5.0);
        let text = writer.sentence(&slow.0);
        assert_eq!(&fields(&text)[7..9], ["0.97", "36.87"]);
        assert_eq!(fields(&RmcWriter::new().sentence(&slow.0))[8], "0.00");
        let copy = RmcWriter::with_course(writer.course()).sentence(&slow.0);
        assert_eq!(fields(&copy)[8], "36.87");
        // A horizontal speed of exactly 1 m/s gives a new course.
        let mut edge = solution();
        edge.set_velocity(1.0, 0.0, 5.0);
        assert_eq!(&fields(&writer.sentence(&edge.0))[7..9], ["1.94", "90.00"]);
    }

    /// A solution without velocity has speed 0 and keeps the course.
    #[test]
    fn missing_velocity_counts_as_zero() {
        let mut writer = RmcWriter::with_course(12.5);
        let text = writer.sentence(&solution().0);
        assert_eq!(&fields(&text)[7..9], ["0.00", "12.50"]);
    }

    /// Known difference KD-NM2: a course from 359.995 deg prints as 0.00.
    #[test]
    fn course_that_rounds_to_360_prints_as_zero() {
        let held = RmcWriter::with_course(359.996).sentence(&solution().0);
        assert_eq!(fields(&held)[8], "0.00");
        let held = RmcWriter::with_course(359.994).sentence(&solution().0);
        assert_eq!(fields(&held)[8], "359.99");
    }

    /// A second fraction of 0.995 goes to the next second before the date is made: the
    /// date and the year roll. By hand: GPS time is 18 s ahead of UTC in 2026.
    #[test]
    fn the_carry_rolls_the_date() {
        for (gps, wanted_time, wanted_date) in [
            ([2026.0, 4.0, 2.0, 0.0, 0.0, 17.995], "000000.00", "020426"),
            ([2027.0, 1.0, 1.0, 0.0, 0.0, 17.995], "000000.00", "010127"),
            ([2026.0, 4.0, 2.0, 0.0, 0.0, 17.994], "235959.99", "010426"),
        ] {
            let mut at = solution();
            at.set_calendar(gps);
            let text = RmcWriter::new().sentence(&at.0);
            assert_eq!(fields(&text)[1], wanted_time);
            assert_eq!(fields(&text)[9], wanted_date);
        }
    }

    /// South and west print absolute values with `S` and `W`.
    #[test]
    fn southern_and_western_position() {
        let mut at = solution();
        at.set_position(-35.5, -139.25);
        let text = RmcWriter::new().sentence(&at.0);
        assert_eq!(
            &fields(&text)[3..7],
            ["3530.0000000", "S", "13915.0000000", "W"]
        );
    }

    /// The mode letter of each status, and the two fixed letters around it.
    #[test]
    fn mode_letter_of_each_status() {
        for (status, letter) in [
            (SolutionStatus::Single, "A"),
            (SolutionStatus::Dgps, "D"),
            (SolutionStatus::Sbas, "D"),
            (SolutionStatus::Float, "F"),
            (SolutionStatus::Fix, "R"),
            (SolutionStatus::Ppp, "P"),
        ] {
            let mut at = solution();
            at.0.status = status;
            let text = RmcWriter::new().sentence(&at.0);
            assert_eq!(&fields(&text)[10..14], ["0.0", "E", letter, "V"]);
        }
    }

    /// The text of the empty sentence: 13 commas after the id, check sum 0x67 (XOR of
    /// `GPRMC` is 0x4B, and the 13 commas leave one 0x2C).
    #[test]
    fn empty_sentence_has_c_text() {
        assert_eq!(rmc_empty(), "$GPRMC,,,,,,,,,,,,,*67\r\n");
    }
}
