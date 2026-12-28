// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Earth rotation: sidereal time, the matrix from inertial to Earth-fixed axes, and the
//! positions of the sun and the moon.
//!
//! The inertial axes are the mean equator and equinox of J2000. The Earth-fixed axes are
//! those of the terrestrial reference frame of the Earth orientation values. The matrix
//! is built from the IAU 1976 precession, the IAU 1980 nutation, the Greenwich apparent
//! sidereal time of the IAU 1982 model and the polar motion (IERS Conventions 1996,
//! chapter 5). All times are UTC: build one from GPS time with
//! [`Time::gps_to_utc`](crate::time::Time::gps_to_utc).
//!
//! [`EarthOrientation`] holds pole, UT1-UTC and length of day of one moment. Without
//! such values use the default (all zero). [`EarthOrientationTable`] holds the records
//! of ERP files and gives the values at a time.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-EO1: RTKLIB-EX keeps the last matrix and gives it again for a time less than 10 ms
//!   away, also when the Earth orientation values differ; a first call within 10 ms of
//!   1970-01-01 gives a matrix of zeros. rtklib2 computes each call from its inputs.
//! - KD-EO2: RTKLIB-EX reads UT1-UTC across a leap second as a slope, and extrapolation
//!   past a leap second misses the step of 1 s. rtklib2 moves each record that it uses
//!   to the leap second count of the asked time, so a value near a leap second can differ
//!   by up to 1 s. All other values are equal.
//! - KD-EO3: RTKLIB-EX keeps records in the order of the files, so with several files
//!   whose order is not that of their dates it uses wrong records, with no message.
//!   rtklib2 sorts the records by date. Seen in made-up files only.
//!
//! ```
//! use rtklib2_core::earth::{EarthOrientation, eci_to_ecef};
//! use rtklib2_core::time::Time;
//!
//! let utc = Time::from_mjd(51544.5)?;
//! let rotation = eci_to_ecef(utc, &EarthOrientation::default());
//! // The third row is near the axis of rotation of the Earth.
//! assert!((rotation.matrix[2][2] - 1.0).abs() < 1e-6);
//! # Ok::<(), rtklib2_core::Error>(())
//! ```

mod nutation;
mod orientation;
mod sun_moon;

use crate::consts::AS2R;
use crate::coord::EcefPosition;
use crate::math;
use crate::time::{SECS_PER_DAY, SECS_PER_MIN, Time};
use core::f64::consts::PI;
use nutation::nutation;
pub use orientation::{EarthOrientationRecord, EarthOrientationTable};
pub use sun_moon::sun_moon_positions;

/// Days of a Julian century.
const DAYS_PER_CENTURY: f64 = 36525.0;

/// TAI minus GPS time (s).
const TAI_MINUS_GPST: f64 = 19.0;

/// Terrestrial time minus TAI (s).
const TT_MINUS_TAI: f64 = 32.184;

/// Sidereal time at 0h UT1 (s) as powers 0 to 3 of the Julian centuries of UT1 from
/// J2000 (IAU 1982).
const GMST_AT_MIDNIGHT: [f64; 4] = [24110.54841, 8640184.812866, 0.093104, -6.2E-6];

/// Sidereal seconds of one second of UT1 (IAU 1982).
const SIDEREAL_RATE: f64 = 1.002737909350795;

/// Seconds of sidereal time of a half turn.
const SECS_PER_HALF_TURN: f64 = 43200.0;

/// Arguments l, l', F, D and Omega of the nutation theory: the constant (degrees) and the
/// factors of the powers 1 to 4 of the Julian centuries (arc seconds), IAU 1980.
const ARGUMENTS: [[f64; 5]; 5] = [
    [
        134.96340251,
        1717915923.2178,
        31.8792,
        0.051635,
        -0.00024470,
    ],
    [357.52910918, 129596581.0481, -0.5532, 0.000136, -0.00001149],
    [
        93.27209062,
        1739527262.8478,
        -12.7512,
        -0.001037,
        0.00000417,
    ],
    [
        297.85019547,
        1602961601.2090,
        -6.3706,
        0.006593,
        -0.00003169,
    ],
    [125.04455501, -6962890.2665, 7.4722, 0.007702, -0.00005939],
];

/// Seconds of an arc degree.
const ARCSEC_PER_DEGREE: f64 = 3600.0;

/// Precession angle zeta (arc seconds) as powers 1 to 3 of the centuries (IAU 1976).
const PRECESSION_ZETA: [f64; 3] = [2306.2181, 0.30188, 0.017998];

/// Precession angle theta (arc seconds) as powers 1 to 3 of the centuries (IAU 1976).
const PRECESSION_THETA: [f64; 3] = [2004.3109, -0.42665, -0.041833];

/// Precession angle z (arc seconds) as powers 1 to 3 of the centuries (IAU 1976).
const PRECESSION_Z: [f64; 3] = [2306.2181, 1.09468, 0.018203];

/// Mean obliquity of the ecliptic (arc seconds) as powers 0 to 3 of the centuries
/// (IAU 1980).
const OBLIQUITY: [f64; 4] = [84381.448, -46.8150, -0.00059, 0.001813];

/// Terms of the equation of the equinoxes (arc seconds) with the sine of Omega and of
/// twice Omega (IAU 1994, resolution C7).
const EQUINOX_TERMS: [f64; 2] = [0.00264, 0.000063];

/// Earth orientation values of one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EarthOrientation {
    /// Pole coordinate x (rad).
    pub xp: f64,
    /// Pole coordinate y (rad).
    pub yp: f64,
    /// UT1 minus UTC (s).
    pub ut1_utc: f64,
    /// Length of day: excess over 86,400 s (s per day). No function of this module
    /// reads it.
    pub lod: f64,
}

/// Matrix from inertial to Earth-fixed axes at one time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EciToEcef {
    /// Rows of the matrix: `ecef[i]` is the sum of `matrix[i][j] * eci[j]`.
    pub matrix: [[f64; 3]; 3],
    /// Greenwich mean sidereal time (rad), as [`gmst`] gives it.
    pub gmst: f64,
}

/// Positions of the sun and the moon in Earth-fixed axes at one time, as
/// [`sun_moon_positions`] gives them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunMoon {
    /// Sun (m).
    pub sun: EcefPosition,
    /// Moon (m).
    pub moon: EcefPosition,
    /// Greenwich mean sidereal time (rad), as [`gmst`] gives it.
    pub gmst: f64,
}

/// The day (its start) and the seconds of the day of a time.
fn seconds_of_day(time: Time) -> (f64, Time) {
    let of_day = time.secs().rem_euclid(SECS_PER_DAY);
    // Whole hours and minutes, then the second with its fraction, as RTKLIB-EX adds them.
    let second = (of_day % SECS_PER_MIN) as f64 + time.frac();
    let seconds = (of_day - of_day % SECS_PER_MIN) as f64 + second;
    let day = time - time.frac() - of_day as f64;
    (seconds, day)
}

/// Greenwich mean sidereal time (rad) of the time `utc` with `ut1_utc` seconds of UT1
/// minus UTC (IAU 1982).
///
/// The result is the remainder of a division by a full turn with the sign of the time
/// since 2000: it lies in `-2*PI..2*PI` and is negative before 2000, as in RTKLIB-EX.
pub fn gmst(utc: Time, ut1_utc: f64) -> f64 {
    let (seconds, day) = seconds_of_day(utc + ut1_utc);
    let t1 = (day - Time::J2000) / SECS_PER_DAY as f64 / DAYS_PER_CENTURY;
    let t2 = t1 * t1;
    let t3 = t2 * t1;
    let [a, b, c, d] = GMST_AT_MIDNIGHT;
    let midnight = a + b * t1 + c * t2 + d * t3;
    let gmst = midnight + SIDEREAL_RATE * seconds;
    (gmst % SECS_PER_DAY as f64) * PI / SECS_PER_HALF_TURN
}

/// The fundamental arguments l, l', F, D and Omega (rad) at `t` Julian centuries from
/// J2000, each the remainder of a division by a full turn.
fn fundamental_arguments(t: f64) -> [f64; 5] {
    let powers = [t, t * t, t * t * t, t * t * t * t];
    ARGUMENTS.map(|[degrees, factors @ ..]| {
        let mut value = degrees * ARCSEC_PER_DEGREE;
        for (factor, power) in factors.iter().zip(powers) {
            value += factor * power;
        }
        (value * AS2R) % (2.0 * PI)
    })
}

type Matrix = [[f64; 3]; 3];

/// Rotation of the axes about x by `angle` (rad).
fn rotate_x(angle: f64) -> Matrix {
    let (c, s) = (math::cos(angle), math::sin(angle));
    [[1.0, 0.0, 0.0], [0.0, c, s], [0.0, -s, c]]
}

/// Rotation of the axes about y by `angle` (rad).
fn rotate_y(angle: f64) -> Matrix {
    let (c, s) = (math::cos(angle), math::sin(angle));
    [[c, 0.0, -s], [0.0, 1.0, 0.0], [s, 0.0, c]]
}

/// Rotation of the axes about z by `angle` (rad).
fn rotate_z(angle: f64) -> Matrix {
    let (c, s) = (math::cos(angle), math::sin(angle));
    [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]]
}

/// Matrix product, each sum from 0.0 in the order of the columns of `a`.
fn product(a: &Matrix, b: &Matrix) -> Matrix {
    let mut c = [[0.0; 3]; 3];
    for (row, a_row) in c.iter_mut().zip(a) {
        for (j, out) in row.iter_mut().enumerate() {
            let mut sum = 0.0;
            for (value, b_row) in a_row.iter().zip(b) {
                sum += value * b_row[j];
            }
            *out = sum;
        }
    }
    c
}

/// Matrix from the inertial axes to the Earth-fixed axes at the time `utc`, with the
/// Earth orientation values of that time. See the [module documentation](self).
///
/// Values that are not finite give a result that is not finite.
pub fn eci_to_ecef(utc: Time, orientation: &EarthOrientation) -> EciToEcef {
    // Julian centuries of terrestrial time from J2000.
    let tt = utc.utc_to_gps() - Time::J2000 + TAI_MINUS_GPST + TT_MINUS_TAI;
    let t = tt / SECS_PER_DAY as f64 / DAYS_PER_CENTURY;
    let t2 = t * t;
    let t3 = t2 * t;
    let f = fundamental_arguments(t);

    let angle = |[a, b, c]: [f64; 3]| (a * t + b * t2 + c * t3) * AS2R;
    let zeta = angle(PRECESSION_ZETA);
    let theta = angle(PRECESSION_THETA);
    let z = angle(PRECESSION_Z);
    let [e0, e1, e2, e3] = OBLIQUITY;
    let eps = (e0 + e1 * t + e2 * t2 + e3 * t3) * AS2R;
    let precession = product(&product(&rotate_z(-z), &rotate_y(theta)), &rotate_z(-zeta));

    let (dpsi, deps) = nutation(t, &f);
    let nutation = product(
        &product(&rotate_x(-eps - deps), &rotate_z(-dpsi)),
        &rotate_x(eps),
    );

    // Greenwich apparent sidereal time.
    let gmst = gmst(utc, orientation.ut1_utc);
    let [first, second] = EQUINOX_TERMS;
    let omega = f[4];
    let mut gast = gmst + dpsi * math::cos(eps);
    gast += (first * math::sin(omega) + second * math::sin(2.0 * omega)) * AS2R;

    let polar = product(&rotate_y(-orientation.xp), &rotate_x(-orientation.yp));
    let rotation = product(&polar, &rotate_z(gast));
    EciToEcef {
        matrix: product(&rotation, &product(&nutation, &precession)),
        gmst,
    }
}

#[cfg(test)]
mod tests;
