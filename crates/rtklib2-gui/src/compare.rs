//! How far a position is from a reference: the difference of two positions in the local
//! frame and statistics of many positions. It has no state and no drawing code.

use rtklib2_core::coord::{EcefPosition, EcefVector, Geodetic, ecef_to_enu, ecef_to_geodetic};

use crate::history::GeoPoint;

/// The reference point of the local coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reference {
    /// The first position sample after the connection.
    FirstFix,
    /// The mean of the points in the window.
    WindowMean,
}

/// East, north and up of each point of `points` from the reference point, in m. The
/// reference is the first fix, or the mean of the ECEF positions of `points`. Only
/// `rtklib2_core::coord` does the geodesy. With no reference (no first fix, or no
/// point) the result is empty.
pub(crate) fn local_points(
    points: &[GeoPoint],
    first: Option<GeoPoint>,
    reference: Reference,
) -> Vec<[f64; 3]> {
    let ecef: Vec<[f64; 3]> = points.iter().map(GeoPoint::ecef).collect();
    let (ref_ecef, ref_geodetic) = match reference {
        Reference::FirstFix => match first {
            Some(first) => (first.ecef(), first.geodetic()),
            None => return Vec::new(),
        },
        Reference::WindowMean => match mean(&ecef) {
            Some(mean) => (mean, ecef_to_geodetic(&EcefPosition::from_raw(mean))),
            None => return Vec::new(),
        },
    };
    ecef.iter()
        .map(|point| enu_offset(point, &ref_ecef, &ref_geodetic))
        .collect()
}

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

/// The mean of each axis; `None` for no point.
fn mean(points: &[[f64; 3]]) -> Option<[f64; 3]> {
    if points.is_empty() {
        return None;
    }
    let n = points.len() as f64;
    let sum = points.iter().fold([0.0; 3], |sum, point| {
        [sum[0] + point[0], sum[1] + point[1], sum[2] + point[2]]
    });
    Some(sum.map(|total| total / n))
}

/// The share of the points (percent) that [`horizontal_95`] covers.
const SHARE_PERCENT: usize = 95;

/// Smallest horizontal distance (m) from the mean place that at least 95 of 100 points
/// do not exceed; `None` for fewer than two points. The points are ECEF in m; the
/// horizontal plane is the one at the mean place.
pub(crate) fn horizontal_95(points: &[[f64; 3]]) -> Option<f64> {
    if points.len() < 2 {
        return None;
    }
    let center = mean(points)?;
    let frame = ecef_to_geodetic(&EcefPosition::from_raw(center));
    let mut distances: Vec<f64> = points
        .iter()
        .map(|point| {
            let [east, north, _] = enu_offset(point, &center, &frame);
            east.hypot(north)
        })
        .collect();
    // The rank counts from 1, so that no point between two ranks is made up.
    let rank = (SHARE_PERCENT * distances.len()).div_ceil(100);
    let (_, value, _) = distances.select_nth_unstable_by(rank - 1, f64::total_cmp);
    Some(*value)
}

/// Number, mean and standard deviation of local points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Statistics {
    /// Number of points.
    pub(crate) n: usize,
    /// Mean of east, north and up in m.
    pub(crate) mean: [f64; 3],
    /// Standard deviation of east, north and up in m; the divisor is `n`.
    pub(crate) std_dev: [f64; 3],
}

/// The statistics of `points`; `None` for no point.
pub(crate) fn statistics(points: &[[f64; 3]]) -> Option<Statistics> {
    let mean = mean(points)?;
    let n = points.len() as f64;
    let squares = points.iter().fold([0.0; 3], |sum, point| {
        let mut next = sum;
        for ((total, value), center) in next.iter_mut().zip(point).zip(mean) {
            *total += (value - center).powi(2);
        }
        next
    });
    Some(Statistics {
        n: points.len(),
        mean,
        std_dev: squares.map(|sum| (sum / n).sqrt()),
    })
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

    // WGS84: a = 6378137 m, f = 1/298.257223563, e2 = f (2 - f) = 0.00669437999014.
    // North: the meridian radius at the equator M = a (1 - e2) = 6335439.3272928 m,
    // times 1e-5 deg in radians = 1.1057428 m. East: a times 1e-5 deg in radians =
    // 1.11319490793 m. (Calculation by hand.)
    #[test]
    fn a_point_north_of_the_reference_at_the_equator() {
        let first = geo(0.0, 0.0, 0.0);
        let local = local_points(&[geo(1e-5, 0.0, 0.0)], Some(first), Reference::FirstFix);
        assert!((local[0][1] - 1.1057428).abs() < 1e-6, "{local:?}");
        assert!(local[0][0].abs() < 1e-9, "{local:?}");
        assert!(local[0][2].abs() < 1e-6, "{local:?}");
    }

    #[test]
    fn a_point_east_of_the_reference_at_the_equator() {
        let first = geo(0.0, 0.0, 0.0);
        let local = local_points(&[geo(0.0, 1e-5, 0.0)], Some(first), Reference::FirstFix);
        assert!((local[0][0] - 1.1131949).abs() < 1e-6, "{local:?}");
        assert!(local[0][1].abs() < 1e-9, "{local:?}");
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

    // The sum of the ECEF differences to the mean is 0, and the rotation to ENU is
    // linear, so the mean of E, N and U is 0.
    #[test]
    fn the_window_mean_reference_gives_a_zero_mean() {
        let points = [
            geo(47.0, 8.0, 400.0),
            geo(47.00001, 8.00002, 401.5),
            geo(46.99999, 8.00001, 399.0),
        ];
        let local = local_points(&points, None, Reference::WindowMean);
        assert_eq!(local.len(), 3);
        for axis in 0..3 {
            let mean = local.iter().map(|p| p[axis]).sum::<f64>() / 3.0;
            assert!(mean.abs() < 1e-8, "axis {axis}: {mean}");
        }
    }

    #[test]
    fn no_reference_gives_no_local_point() {
        assert!(local_points(&[geo(1.0, 1.0, 0.0)], None, Reference::FirstFix).is_empty());
        assert!(local_points(&[], None, Reference::WindowMean).is_empty());
    }

    // Hand values, divisor n: east 0, 1, 2: mean 1, variance (1 + 0 + 1) / 3 = 2/3,
    // std 0.8164966; north 0, 2, 4: mean 2, std 1.6329932; up 0, 3, 6: mean 3, std
    // 2.4494897.
    #[test]
    fn statistics_of_three_points() {
        let stats = statistics(&[[0.0, 0.0, 0.0], [1.0, 2.0, 3.0], [2.0, 4.0, 6.0]]).unwrap();
        assert_eq!(stats.n, 3);
        assert_eq!(stats.mean, [1.0, 2.0, 3.0]);
        for (got, want) in stats.std_dev.iter().zip([0.8164966, 1.6329932, 2.4494897]) {
            assert!((got - want).abs() < 1e-6, "{got} {want}");
        }
    }

    #[test]
    fn statistics_of_no_point_and_of_one_point() {
        assert_eq!(statistics(&[]), None);
        let one = statistics(&[[4.0, 5.0, 6.0]]).unwrap();
        assert_eq!(
            (one.n, one.mean, one.std_dev),
            (1, [4.0, 5.0, 6.0], [0.0; 3])
        );
    }

    /// The semi-major axis of WGS84 in m: the point at latitude 0 and longitude 0 at
    /// height 0 has this ECEF x. East is y there, north is z, up is x.
    const EQUATOR_X: f64 = 6_378_137.0;

    // Distances sorted: 1, 1, 2, 2, ... 20, 20. The number ceil(0.95 * 40) = 38 is 19.
    #[test]
    fn the_95_percent_distance_takes_the_rank_without_interpolation() {
        let points: Vec<[f64; 3]> = (1..=20)
            .flat_map(|k| [f64::from(k), -f64::from(k)])
            .map(|y| [EQUATOR_X, y, 0.0])
            .collect();
        let got = horizontal_95(&points).unwrap();
        assert!((got - 19.0).abs() < 1e-9, "{got}");
    }

    // Two points 2 m apart east, and 10 m apart in height: only the 1 m east counts.
    #[test]
    fn the_95_percent_distance_is_horizontal_and_needs_two_points() {
        let pair = [[EQUATOR_X - 5.0, -1.0, 0.0], [EQUATOR_X + 5.0, 1.0, 0.0]];
        let got = horizontal_95(&pair).unwrap();
        assert!((got - 1.0).abs() < 1e-9, "{got}");
        assert_eq!(horizontal_95(&pair[..1]), None);
        assert_eq!(horizontal_95(&[]), None);
    }
}
