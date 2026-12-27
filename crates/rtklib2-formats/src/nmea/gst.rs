// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! The GST sentence: the estimated errors of a position.

use super::{TALKER, finish, time_text, utc_fields};
use alloc::format;
use alloc::string::String;
use core::f64::consts::FRAC_PI_2;
use rtklib2_core::coord::{covariance_roots, covariance_to_enu, ecef_to_geodetic};
use rtklib2_core::spp::Solution;

/// RMS of the range errors that the sentence prints. RTKLIB-EX computes none and always
/// prints 0 (RTKLIB-EX value).
const RANGE_RMS: f64 = 0.0;

/// Writes the GST sentence of `solution`, with check sum and CR LF.
///
/// Fields: time of day of UTC `hhmmss.ss` (the second is carried from 0.995); RMS of the
/// range errors, always 0.000 as in RTKLIB-EX; semi-major and semi-minor axis of the error
/// ellipse (m); angle of the semi-major axis from north (deg); standard deviations of
/// latitude, longitude and height (m). The position covariance is that of
/// [`Solution::covariance`].
///
/// Known difference KD-NM6, error ellipse of nearly equal deviations. When the variances
/// north and east differ by less than 1e-6 m^2, which is usual for a fixed solution,
/// RTKLIB-EX leaves the covariance between them out: it prints the angle 0.000 and the
/// deviations of latitude and longitude as axes. Here one formula holds for every solution.
/// The angle is that of the longer axis from true north, positive to the east, from -45 to
/// 135 degrees. Equal variances without covariance are a circle and print 0.000.
///
/// ```
/// use rtklib2_core::coord::EcefPosition;
/// use rtklib2_core::spp::{Solution, SolutionStatus};
/// use rtklib2_core::time::Time;
/// use rtklib2_formats::nmea::gst;
///
/// let solution = Solution {
///     time: Time::from_gps_week(2000, 100.0)?,
///     position: EcefPosition::from_raw([6_378_137.0, 0.0, 0.0]),
///     covariance: [[4.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 9.0]],
///     clock_bias: 0.0,
///     time_offsets: Vec::new(),
///     status: SolutionStatus::Single,
///     satellites: 7,
///     age: None,
///     ratio: None,
///     raim_excluded: None,
///     velocity: None,
/// };
/// // Here east is ECEF y, north is z, up is x.
/// assert!(gst(&solution).starts_with("$GPGST,000122.00,0.000,3.0000,1.0000,0.000,"));
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
pub fn gst(solution: &Solution) -> String {
    let utc = utc_fields(solution.time);
    let geodetic = ecef_to_geodetic(&solution.position);
    let q = covariance_to_enu(&geodetic, &solution.covariance);
    let ([east_std, north_std, up_std], _) = covariance_roots(&q);
    let (major, minor, angle) = error_ellipse(q[0][0], q[1][1], q[1][0]);
    let body = format!(
        "{TALKER}GST,{time},{RANGE_RMS:.3},{major:.4},{minor:.4},{angle:.3},\
         {north_std:.4},{east_std:.4},{up_std:.4}",
        time = time_text(utc.hour(), utc.minute(), utc.second()),
        angle = angle.to_degrees(),
    );
    finish(&body)
}

/// Semi-major and semi-minor axis (m) and angle of the semi-major axis from north (rad) of
/// the error ellipse of the variances east and north and the covariance between them.
fn error_ellipse(east: f64, north: f64, cross: f64) -> (f64, f64, f64) {
    // A negative number or NaN gives 0.
    let root = |variance: f64| variance.max(0.0).sqrt();
    if east == 0.0 {
        return (root(north), 0.0, 0.0);
    }
    if north == 0.0 {
        return (root(east), 0.0, FRAC_PI_2);
    }
    // A circle: the rotation below would divide 0 by 0.
    if cross == 0.0 && east == north {
        return (root(north), root(north), 0.0);
    }
    // Rotation of Jacobi that makes the 2x2 matrix diagonal.
    let tau = (north - east) / cross / 2.0;
    let t = 1.0_f64.copysign(tau) / (tau.abs() + (1.0 + tau * tau).sqrt());
    let c = 1.0 / (1.0 + t * t).sqrt();
    let s = t * c;
    let (first, second) = (east - t * cross, north + t * cross);
    // The larger eigenvalue gives the direction of the major axis.
    if first.abs() > second.abs() {
        (root(first), root(second), c.atan2(-s))
    } else {
        (root(second), root(first), s.atan2(c))
    }
}

#[cfg(test)]
mod tests {
    // Source of the expected values: the GST writer of RTKLIB-EX (source, read), worked by
    // hand: eigenvalues and angle of a symmetric 2x2 matrix.
    use super::super::test_solution::solution;
    use super::*;

    /// The ellipse fields (major, minor, angle) of the variances east, north and the
    /// covariance, at latitude 0 and longitude 0 (east is ECEF y, north ECEF z).
    fn ellipse(east: f64, north: f64, cross: f64) -> Vec<String> {
        let mut at = solution();
        at.0.covariance = [[1.0, 0.0, 0.0], [0.0, east, cross], [0.0, cross, north]];
        let text = gst(&at.0);
        text.split(',').skip(3).take(3).map(String::from).collect()
    }

    #[test]
    fn a_zero_variance_takes_the_other_axis() {
        assert_eq!(ellipse(0.0, 4.0, 0.0), ["2.0000", "0.0000", "0.000"]);
        assert_eq!(ellipse(4.0, 0.0, 0.0), ["2.0000", "0.0000", "90.000"]);
    }

    #[test]
    fn zero_covariance_names_the_larger_axis() {
        assert_eq!(ellipse(1.0, 4.0, 0.0), ["2.0000", "1.0000", "0.000"]);
        assert_eq!(ellipse(4.0, 1.0, 0.0), ["2.0000", "1.0000", "90.000"]);
    }

    /// Known difference KD-NM6: variances that differ by little keep their covariance.
    /// Expected values: closed form of the eigenvalues of a symmetric 2x2 matrix. Variances
    /// in 1e-6 m^2.
    #[test]
    fn nearly_equal_variances_use_the_covariance() {
        for (east, north, cross, major, minor, angle) in [
            (25.0, 25.0, 9.0, "0.0058", "0.0040", "45.000"),
            (25.0, 25.0, -9.0, "0.0058", "0.0040", "-45.000"),
            (25.25, 24.75, 0.6, "0.0051", "0.0049", "56.310"),
            (25.25, 24.75, -0.6, "0.0051", "0.0049", "123.690"),
            (24.75, 25.25, 0.6, "0.0051", "0.0049", "33.690"),
            (24.75, 25.25, -0.6, "0.0051", "0.0049", "-33.690"),
            (1.0, 0.25, 0.0, "0.0010", "0.0005", "90.000"),
            (0.25, 1.0, 0.0, "0.0010", "0.0005", "0.000"),
            (1.0, 1.0, 0.0, "0.0010", "0.0010", "0.000"),
            (4.0, 4.999, 0.5, "0.0023", "0.0019", "22.514"),
            (4.0, 5.001, 0.5, "0.0023", "0.0019", "22.486"),
            (0.0, 4.0, 0.0, "0.0020", "0.0000", "0.000"),
            (4.0, 0.0, 0.0, "0.0020", "0.0000", "90.000"),
        ] {
            let unit = 1e-6;
            assert_eq!(
                ellipse(east * unit, north * unit, cross * unit),
                [major, minor, angle],
                "{east} {north} {cross}"
            );
        }
        assert_eq!(
            ellipse(4.0, 4.000_000_1, 2.0),
            ["2.4495", "1.4142", "45.000"]
        );
    }

    /// Matrix [[2, -1], [-1, 2]] with a north variance a little larger than the limit: the
    /// major axis is at -45 deg from north. By hand: eigenvalues 3 and 1.
    #[test]
    fn a_negative_angle_of_a_negative_covariance() {
        assert_eq!(
            ellipse(2.0, 2.000_01, -1.0),
            ["1.7321", "1.0000", "-45.000"]
        );
        assert_eq!(ellipse(2.0, 2.000_01, 1.0), ["1.7321", "1.0000", "45.000"]);
    }

    /// The three deviations in the order latitude, longitude, height.
    #[test]
    fn deviations_follow_the_ellipse() {
        let mut at = solution();
        at.0.covariance = [[9.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 4.0]];
        let text = gst(&at.0);
        assert!(text.starts_with("$GPGST,235942.00,0.000,"), "{text}");
        assert!(text.contains(",2.0000,1.0000,3.0000*"), "{text}");
    }
}
