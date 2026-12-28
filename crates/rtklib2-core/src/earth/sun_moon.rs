// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Low-precision series of the positions of the sun and the moon. The numbers of the
//! series are RTKLIB-EX values.

use super::{DAYS_PER_CENTURY, EarthOrientation, SunMoon, eci_to_ecef, fundamental_arguments};
use crate::consts::{AU, RE_WGS84};
use crate::coord::EcefPosition;
use crate::math;
use crate::time::{SECS_PER_DAY, Time};
use core::f64::consts::PI;

/// One degree (rad).
const D2R: f64 = PI / 180.0;

/// Obliquity of the ecliptic (degrees): the value at J2000 and the change per Julian
/// century.
const OBLIQUITY_DEG: [f64; 2] = [23.439291, -0.0130042];

/// Mean anomaly of the sun (degrees): at J2000 and per century.
const SUN_ANOMALY_DEG: [f64; 2] = [357.5277233, 35999.05034];

/// Ecliptic longitude of the sun (degrees): mean value at J2000, change per century and
/// the factors of the sine of the mean anomaly and of twice the anomaly.
const SUN_LONGITUDE_DEG: [f64; 4] = [280.460, 36000.770, 1.914666471, 0.019994643];

/// Distance of the sun (astronomical units): mean value and the factors of the cosine of
/// the mean anomaly and of twice the anomaly.
const SUN_DISTANCE_AU: [f64; 3] = [1.000140612, -0.016708617, -0.000139589];

/// Ecliptic longitude of the moon (degrees): mean value at J2000, change per century and
/// the factors of the sines of l, l - 2D, 2D, 2l, l' and 2F.
const MOON_LONGITUDE_DEG: [f64; 8] = [218.32, 481267.883, 6.29, -1.27, 0.66, 0.21, -0.19, -0.11];

/// Ecliptic latitude of the moon (degrees): the factors of the sines of F, l + F, F - l
/// and F - 2D.
const MOON_LATITUDE_DEG: [f64; 4] = [5.13, 0.28, -0.28, -0.17];

/// Horizontal parallax of the moon (degrees): mean value and the factors of the cosines
/// of l, l - 2D, 2D and 2l.
const MOON_PARALLAX_DEG: [f64; 5] = [0.9508, 0.0518, 0.0095, 0.0078, 0.0028];

/// Julian centuries of UT1 from J2000, and the sine and cosine of the obliquity.
fn epoch(utc: Time, ut1_utc: f64) -> (f64, f64, f64) {
    let t = (utc + ut1_utc - Time::J2000) / SECS_PER_DAY as f64 / DAYS_PER_CENTURY;
    let [at_epoch, rate] = OBLIQUITY_DEG;
    let eps = at_epoch + rate * t;
    (t, math::sin(eps * D2R), math::cos(eps * D2R))
}

/// Position of the sun (m) in equatorial coordinates of date.
fn sun_position(utc: Time, ut1_utc: f64) -> [f64; 3] {
    let (t, sine, cose) = epoch(utc, ut1_utc);
    let [at_epoch, rate] = SUN_ANOMALY_DEG;
    let anomaly = at_epoch + rate * t;
    let [mean, rate, once, twice] = SUN_LONGITUDE_DEG;
    let longitude =
        mean + rate * t + once * math::sin(anomaly * D2R) + twice * math::sin(2.0 * anomaly * D2R);
    let [mean, once, twice] = SUN_DISTANCE_AU;
    let distance =
        AU * (mean + once * math::cos(anomaly * D2R) + twice * math::cos(2.0 * anomaly * D2R));
    let sinl = math::sin(longitude * D2R);
    let cosl = math::cos(longitude * D2R);
    [
        distance * cosl,
        distance * cose * sinl,
        distance * sine * sinl,
    ]
}

/// Position of the moon (m) in equatorial coordinates of date.
fn moon_position(utc: Time, ut1_utc: f64) -> [f64; 3] {
    let (t, sine, cose) = epoch(utc, ut1_utc);
    let [l, lp, f, d, _] = fundamental_arguments(t);
    let [mean, rate, a, b, c, e, g, h] = MOON_LONGITUDE_DEG;
    let longitude = mean
        + rate * t
        + a * math::sin(l)
        + b * math::sin(l - 2.0 * d)
        + c * math::sin(2.0 * d)
        + e * math::sin(2.0 * l)
        + g * math::sin(lp)
        + h * math::sin(2.0 * f);
    let [a, b, c, e] = MOON_LATITUDE_DEG;
    let latitude =
        a * math::sin(f) + b * math::sin(l + f) + c * math::sin(f - l) + e * math::sin(f - 2.0 * d);
    let [mean, a, b, c, e] = MOON_PARALLAX_DEG;
    let parallax = mean
        + a * math::cos(l)
        + b * math::cos(l - 2.0 * d)
        + c * math::cos(2.0 * d)
        + e * math::cos(2.0 * l);
    let distance = RE_WGS84 / math::sin(parallax * D2R);
    let sinl = math::sin(longitude * D2R);
    let cosl = math::cos(longitude * D2R);
    let sinp = math::sin(latitude * D2R);
    let cosp = math::cos(latitude * D2R);
    [
        distance * cosp * cosl,
        distance * (cose * cosp * sinl - sine * sinp),
        distance * (sine * cosp * sinl + cose * sinp),
    ]
}

/// Positions of the sun and the moon in Earth-fixed axes (m) at the time `utc`, with the
/// Earth orientation values of that time.
///
/// The series are of low precision: they serve the tides and the attitude of satellites,
/// not astronomy. They give coordinates of date, and the matrix of [`eci_to_ecef`] applies
/// the precession from J2000 to them again, as RTKLIB-EX does. So the direction of the sun
/// was 0.15 degrees off in 2010 and the error grows by about 0.014 degrees per year.
///
/// Values that are not finite give positions that are not finite.
///
/// ```
/// use rtklib2_core::earth::{EarthOrientation, sun_moon_positions};
/// use rtklib2_core::time::Time;
///
/// let utc = Time::from_mjd(55561.0)?;
/// let bodies = sun_moon_positions(utc, &EarthOrientation::default());
/// let distance = bodies.sun.into_array().iter().map(|v| v * v).sum::<f64>().sqrt();
/// assert!((distance / 1.471e11 - 1.0).abs() < 0.01); // at the start of January
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
pub fn sun_moon_positions(utc: Time, orientation: &EarthOrientation) -> SunMoon {
    let rotation = eci_to_ecef(utc, orientation);
    let fixed = |inertial: [f64; 3]| {
        EcefPosition::from_raw(rotation.matrix.map(|row| {
            let mut sum = 0.0;
            for (value, component) in row.iter().zip(inertial) {
                sum += value * component;
            }
            sum
        }))
    };
    SunMoon {
        sun: fixed(sun_position(utc, orientation.ut1_utc)),
        moon: fixed(moon_position(utc, orientation.ut1_utc)),
        gmst: rotation.gmst,
    }
}
