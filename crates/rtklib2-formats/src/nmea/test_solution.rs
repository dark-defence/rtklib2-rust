//! A solution that unit tests of the sentences change field by field.

use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};
use rtklib2_core::spp::{Solution, SolutionStatus, Velocity};
use rtklib2_core::time::{CalendarFields, Time};

pub(super) struct TestSolution(pub(super) Solution);

/// A single solution at latitude 0 and longitude 0 without velocity, at UTC 23:59:42 of
/// 2026-04-01 (GPS time 00:00:00 of the next day).
pub(super) fn solution() -> TestSolution {
    let mut solution = TestSolution(Solution {
        time: Time::from_gps_week(2000, 0.0).expect("time"),
        position: geodetic_to_ecef(&Geodetic::from_raw([0.0; 3])),
        covariance: [[0.0; 3]; 3],
        clock_bias: 0.0,
        time_offsets: Vec::new(),
        status: SolutionStatus::Single,
        satellites: 7,
        age: None,
        ratio: None,
        raim_excluded: None,
        velocity: None,
    });
    solution.set_calendar([2026.0, 4.0, 2.0, 0.0, 0.0, 0.0]);
    solution
}

impl TestSolution {
    /// Sets the GPS time.
    pub(super) fn set_calendar(&mut self, gps: [f64; 6]) {
        self.0.time = Time::from_calendar(CalendarFields::from_raw(gps)).expect("time");
    }

    /// Sets latitude and longitude (deg), height 0.
    pub(super) fn set_position(&mut self, latitude: f64, longitude: f64) {
        let place = Geodetic::from_raw([latitude.to_radians(), longitude.to_radians(), 0.0]);
        self.0.position = geodetic_to_ecef(&place);
    }

    /// Sets the velocity (m/s) at latitude 0 and longitude 0.
    pub(super) fn set_velocity(&mut self, east: f64, north: f64, up: f64) {
        self.0.velocity = Some(Velocity {
            ecef: [up, east, north],
            covariance: [[0.0; 3]; 3],
            clock_drift: None,
        });
    }
}
