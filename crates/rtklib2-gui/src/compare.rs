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

/// The difference of a position to a reference: position minus reference, east, north and
/// up in m, in the local frame at the reference. In the view of rtklib2 the position is
/// its solution and the reference the position of the receiver, which is in the datum of
/// the receiver (WGS 84 by default); no datum transformation is applied.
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

/// The difference of a solution (ECEF in m) to a reference, for example the position of
/// the receiver: solution minus reference, in the local frame at the reference.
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
    rank_value(&mut distances, SHARE_PERCENT, 100)
}

/// The smallest of `values` that at least `part` of `of` values do not exceed; `None` for
/// no value. It changes the order of `values`. The rank counts from 1, so that no value
/// between two ranks is made up.
pub(crate) fn rank_value(values: &mut [f64], part: usize, of: usize) -> Option<f64> {
    let rank = (part * values.len()).div_ceil(of);
    let index = rank.checked_sub(1)?;
    let (_, value, _) = values.select_nth_unstable_by(index, f64::total_cmp);
    Some(*value)
}

/// What the positions of a file say about an origin: east, north and up (m). A value
/// that is NaN stays NaN.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Summary {
    pub(crate) mean: [f64; 3],
    /// Standard deviation about the mean, divisor n - 1; `None` for one point.
    pub(crate) std_dev: Option<[f64; 3]>,
    /// Root of the mean square about the origin, divisor n.
    pub(crate) rms: [f64; 3],
    /// [`rank_value`] of the horizontal distances from the origin, at 95 %.
    pub(crate) horizontal_95: f64,
}

/// The [`Summary`] of `points`, which are offsets from the origin; `None` for no point.
pub(crate) fn summary(points: &[[f64; 3]]) -> Option<Summary> {
    let statistics = statistics(points)?;
    let mut distances: Vec<f64> = points.iter().map(|p| p[0].hypot(p[1])).collect();
    Some(Summary {
        mean: statistics.mean,
        std_dev: statistics.sample_std_dev(),
        rms: rms(points)?,
        horizontal_95: rank_value(&mut distances, SHARE_PERCENT, 100)?,
    })
}

/// The root of the mean square of each axis about the origin; `None` for no point.
pub(crate) fn rms(points: &[[f64; 3]]) -> Option<[f64; 3]> {
    let n = (!points.is_empty()).then_some(points.len() as f64)?;
    let squares = points.iter().fold([0.0; 3], |sum: [f64; 3], point| {
        std::array::from_fn(|axis| sum[axis] + point[axis] * point[axis])
    });
    Some(squares.map(|sum| (sum / n).sqrt()))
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

impl Statistics {
    /// The standard deviation with the divisor n - 1; `None` for one point.
    pub(crate) fn sample_std_dev(&self) -> Option<[f64; 3]> {
        (self.n > 1).then(|| {
            let n = self.n as f64;
            let factor = (n / (n - 1.0)).sqrt();
            self.std_dev.map(|value| value * factor)
        })
    }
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

/// The slack of a time difference in s: times are read with milliseconds, and their
/// difference as `f64` may be off by far less than this.
const TIME_SLACK_S: f64 = 1e-6;

/// The usual step of `times` in rising order, the median without interpolation (s);
/// `None` for fewer than two.
pub(crate) fn usual_step(times: &[f64]) -> Option<f64> {
    let mut steps: Vec<f64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    rank_value(&mut steps, 1, 2)
}

/// The pairs of indices of the epochs of two files that are of one moment. Both lists of
/// times are in s from one origin, in rising order. Each epoch of `a` takes the nearest
/// one of `b`, the earlier one of two at one distance; the two are a pair when they are at
/// most `longest` seconds apart and at most half of the shorter usual step of the files.
/// With a file of one point only `longest` holds. An epoch of `b` is in one pair: the
/// nearest epoch of `a` takes it, the earlier one of two at one distance. No value is made
/// up between epochs.
pub(crate) fn pairs(a: &[f64], b: &[f64], longest: f64) -> Vec<(usize, usize)> {
    let limit = longest_apart(usual_step(a), usual_step(b), longest);
    nearest_pairs((a.len(), |i| a[i]), (b.len(), |j| b[j]), limit)
}

/// The longest time between two epochs of one moment (s), for files with the usual steps
/// `a` and `b`: half of the shorter step and at most `longest`, `longest` itself when a
/// file has no usual step; with the slack of the times.
pub(crate) fn longest_apart(a: Option<f64>, b: Option<f64>, longest: f64) -> f64 {
    let limit = match (a, b) {
        (Some(x), Some(y)) => longest.min(x.min(y) / 2.0),
        _ => longest,
    };
    limit + TIME_SLACK_S
}

/// The walk of [`pairs`] through both lists, each given by its length and its times. It
/// asks for each time once or twice.
fn nearest_pairs(
    (a_count, mut a): (usize, impl FnMut(usize) -> f64),
    (b_count, mut b): (usize, impl FnMut(usize) -> f64),
    limit: f64,
) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    if b_count == 0 {
        return out;
    }
    // The first epoch of `b` after `from` with a time that is not `time`.
    let after = |from: usize, time: f64, b: &mut dyn FnMut(usize) -> f64| {
        (from + 1..b_count)
            .map(|k| (k, b(k)))
            .find(|&(_, other)| other != time)
    };
    let (mut at, mut here) = (0, b(0));
    let mut next = after(0, here, &mut b);
    // The distance of the last pair (s).
    let mut last = 0.0;
    for i in 0..a_count {
        let time = a(i);
        while let Some((k, there)) = next {
            if (there - time).abs() >= (here - time).abs() {
                break;
            }
            (at, here) = (k, there);
            next = after(at, here, &mut b);
        }
        let distance = (here - time).abs();
        if distance > limit {
            continue;
        }
        match out.last_mut() {
            Some(pair) if pair.1 == at => {
                if distance < last {
                    pair.0 = i;
                    last = distance;
                }
            }
            _ => {
                out.push((i, at));
                last = distance;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::consts::RE_WGS84;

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

    // Hand values: the points (1, 0, 2) and (3, 4, 2). Mean (2, 2, 2). Divisor n - 1:
    // std sqrt(2), sqrt(8), 0. RMS about 0: sqrt(5), sqrt(8), 2. Distances 1 and 5:
    // the number ceil(0.95 * 2) = 2 is 5.
    #[test]
    fn a_summary_of_two_points() {
        let got = summary(&[[1.0, 0.0, 2.0], [3.0, 4.0, 2.0]]).unwrap();
        assert_eq!((got.mean, got.horizontal_95), ([2.0, 2.0, 2.0], 5.0));
        let std = got.std_dev.unwrap();
        for (got, want) in std.iter().zip([2.0_f64.sqrt(), 8.0_f64.sqrt(), 0.0]) {
            assert!((got - want).abs() < 1e-12, "{got} {want}");
        }
        for (got, want) in got.rms.iter().zip([5.0_f64.sqrt(), 8.0_f64.sqrt(), 2.0]) {
            assert!((got - want).abs() < 1e-12, "{got} {want}");
        }
        assert_eq!(summary(&[[1.0, 2.0, 3.0]]).unwrap().std_dev, None);
        assert_eq!(summary(&[]), None);
    }

    // The point at latitude 0 and longitude 0 at height 0 has ECEF x = `RE_WGS84`. East is
    // y there, north is z, up is x.
    //
    // Distances sorted: 1, 1, 2, 2, ... 20, 20. The number ceil(0.95 * 40) = 38 is 19.
    #[test]
    fn the_95_percent_distance_takes_the_rank_without_interpolation() {
        let points: Vec<[f64; 3]> = (1..=20)
            .flat_map(|k| [f64::from(k), -f64::from(k)])
            .map(|y| [RE_WGS84, y, 0.0])
            .collect();
        let got = horizontal_95(&points).unwrap();
        assert!((got - 19.0).abs() < 1e-9, "{got}");
    }

    // Two points 2 m apart east, and 10 m apart in height: only the 1 m east counts.
    #[test]
    fn the_95_percent_distance_is_horizontal_and_needs_two_points() {
        let pair = [[RE_WGS84 - 5.0, -1.0, 0.0], [RE_WGS84 + 5.0, 1.0, 0.0]];
        let got = horizontal_95(&pair).unwrap();
        assert!((got - 1.0).abs() < 1e-9, "{got}");
        assert_eq!(horizontal_95(&pair[..1]), None);
        assert_eq!(horizontal_95(&[]), None);
    }

    // Times by hand: 10 Hz for 3 s against 1 Hz that is 0.04 s late.
    fn tenths(count: usize) -> Vec<f64> {
        (0..count).map(|i| i as f64 / 10.0).collect()
    }

    #[test]
    fn ten_hertz_against_one_takes_the_nearest_epoch_once() {
        let a = tenths(31);
        assert_eq!(
            pairs(&a, &[0.04, 1.04, 2.04], 0.5),
            [(0, 0), (10, 1), (20, 2)]
        );
        // 0.06 s late: the next epoch of the fast file is the nearer one.
        assert_eq!(
            pairs(&a, &[0.06, 1.06, 2.06], 0.5),
            [(1, 0), (11, 1), (21, 2)]
        );
        // Both ways round.
        assert_eq!(
            pairs(&[0.04, 1.04, 2.04], &a, 0.5),
            [(0, 0), (1, 10), (2, 20)]
        );
    }

    #[test]
    fn the_earlier_epoch_wins_at_one_distance() {
        assert_eq!(pairs(&[0.0, 1.0], &[0.5], 0.5), [(0, 0)]);
        assert_eq!(pairs(&[0.5], &[0.0, 1.0], 0.5), [(0, 0)]);
        // One point has no usual step: 0.5 s holds.
        assert_eq!(pairs(&[1.0], &[1.5], 0.5), [(0, 0)]);
        assert!(pairs(&[1.0], &[1.6], 0.5).is_empty());
    }

    // The fast file has no epoch at 5.0 s: its next one is 0.1 s away, more than half of
    // its step of 0.1 s.
    #[test]
    fn a_missing_epoch_gives_no_pair_from_its_neighbor() {
        let mut a = tenths(81);
        a.remove(50);
        let b: Vec<f64> = (0..8).map(f64::from).collect();
        let got = pairs(&a, &b, 0.5);
        assert_eq!(got.len(), 7);
        assert!(got.iter().all(|&(_, j)| j != 5), "{got:?}");
    }

    #[test]
    fn equal_times_pair_only_when_equal_and_once() {
        let times = [1.0, 1.0, 1.0, 1.0];
        assert_eq!(pairs(&times, &times, 0.5), [(0, 0)]);
        // One point: 0.5 s holds. Two files with a usual step of 0: equal times only.
        assert_eq!(pairs(&times, &[1.01], 0.5).len(), 1);
        assert!(pairs(&times, &[1.01, 1.01], 0.5).is_empty());
        assert!(pairs(&[], &times, 0.5).is_empty() && pairs(&times, &[], 0.5).is_empty());
    }

    // A day at 10 Hz against a day at 1 Hz, times made directly. Each time is asked for
    // at most 3 times, so the walk is one pass.
    #[test]
    fn a_day_at_ten_hertz_is_walked_once() {
        let fast: Vec<f64> = (0..864_000).map(|i| f64::from(i) / 10.0).collect();
        let slow: Vec<f64> = (0..86_400).map(f64::from).collect();
        for (a, b) in [(&fast, &slow), (&slow, &fast)] {
            assert_eq!(pairs(a, b, 0.5).len(), 86_400);
            let (mut of_a, mut of_b) = (vec![0_u8; a.len()], vec![0_u8; b.len()]);
            let got = nearest_pairs(
                (a.len(), |i| {
                    of_a[i] += 1;
                    a[i]
                }),
                (b.len(), |j| {
                    of_b[j] += 1;
                    b[j]
                }),
                0.05,
            );
            assert_eq!(got.len(), 86_400);
            assert!(of_a.iter().chain(&of_b).all(|&n| n <= 3));
        }
    }
}
