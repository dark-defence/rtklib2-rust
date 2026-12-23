//! How far a position is from a reference: the difference of two positions in the local
//! frame and statistics of many positions. It has no state and no drawing code.

use rtklib2_core::coord::{EcefVector, Geodetic, ecef_to_enu};

use crate::history::GeoPoint;

/// East, north and up of `point_ecef` from `reference_ecef`, in m, in the local frame at
/// `reference_geodetic` (latitude and longitude in radians, height in m). The one place
/// that subtracts two ECEF points and turns the result to the local frame; only
/// `rtklib2_core::coord` does the geodesy.
pub(crate) fn enu_offset(
    point_ecef: &[f64; 3],
    reference_ecef: &[f64; 3],
    reference_geodetic: &Geodetic,
) -> [f64; 3] {
    let delta = [
        point_ecef[0] - reference_ecef[0],
        point_ecef[1] - reference_ecef[1],
        point_ecef[2] - reference_ecef[2],
    ];
    ecef_to_enu(reference_geodetic, &EcefVector::from_raw(delta)).into_array()
}

/// The difference of the rtklib2 solution to the receiver position: rtklib2 minus
/// receiver, east, north and up in m, in the local frame at the receiver position. The
/// receiver position is in the datum of the receiver (WGS 84 by default); no datum
/// transformation is applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Difference {
    /// East in m.
    pub(crate) east: f64,
    /// North in m.
    pub(crate) north: f64,
    /// Up in m.
    pub(crate) up: f64,
}

impl Difference {
    /// The horizontal distance in m.
    pub(crate) fn horizontal(&self) -> f64 {
        self.east.hypot(self.north)
    }

    /// The three-dimensional distance in m.
    pub(crate) fn length(&self) -> f64 {
        (self.east * self.east + self.north * self.north + self.up * self.up).sqrt()
    }
}

/// The difference of a solution (ECEF in m) to the position of the receiver: solution
/// minus receiver, in the local frame at the receiver.
pub(crate) fn difference(solution_ecef: &[f64; 3], receiver: GeoPoint) -> Difference {
    let [east, north, up] = enu_offset(solution_ecef, &receiver.ecef(), &receiver.geodetic());
    Difference { east, north, up }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geo(lat_deg: f64, lon_deg: f64, height_m: f64) -> GeoPoint {
        GeoPoint {
            lat_deg,
            lon_deg,
            height_m,
        }
    }

    // The values of the two tests above, derived again with 40-digit decimal
    // arithmetic. North: N (1 - e2) sin(1e-5 deg) = 1.105742758215938 m, up
    // -9.649e-8 m. East: a x 1e-5 deg in radians = 1.11319490793 m, up -9.714e-8 m.
    // The tolerance is 1e-6 m (f64 ECEF values near 6.4e6 m have a step of 9.3e-10
    // m).
    #[test]
    fn difference_of_a_point_north_at_the_equator() {
        let receiver = geo(0.0, 0.0, 0.0);
        let solution = geo(1e-5, 0.0, 0.0).ecef();
        let diff = difference(&solution, receiver);
        assert!((diff.north - 1.1057428).abs() < 1e-6, "{diff:?}");
        assert!(diff.east.abs() < 1e-9, "{diff:?}");
        assert!(diff.up.abs() < 1e-6, "{diff:?}");
        assert!((diff.horizontal() - 1.1057428).abs() < 1e-6, "{diff:?}");
        assert!((diff.length() - 1.1057428).abs() < 1e-6, "{diff:?}");
    }

    #[test]
    fn difference_of_a_point_east_at_the_equator() {
        let receiver = geo(0.0, 0.0, 0.0);
        let solution = geo(0.0, 1e-5, 0.0).ecef();
        let diff = difference(&solution, receiver);
        assert!((diff.east - 1.1131949).abs() < 1e-6, "{diff:?}");
        assert!(diff.north.abs() < 1e-9, "{diff:?}");
        assert!(diff.up.abs() < 1e-6, "{diff:?}");
    }

    // 3-4-12 triangle: horizontal 5, length 13 (Pythagoras).
    #[test]
    fn horizontal_and_length_follow_pythagoras() {
        let diff = Difference {
            east: 3.0,
            north: 4.0,
            up: 12.0,
        };
        assert!((diff.horizontal() - 5.0).abs() < 1e-12);
        assert!((diff.length() - 13.0).abs() < 1e-12);
    }
}
