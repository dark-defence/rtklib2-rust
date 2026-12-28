// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The pole tide (IERS Conventions 2010, section 7.1.4).

use core::f64::consts::PI;

use crate::coord::{EnuVector, Geodetic};
use crate::earth::EarthOrientation;
use crate::math;
use crate::time::Time;

/// Arc seconds to radians.
const AS2R: f64 = PI / 180.0 / 3600.0;

/// The secular pole (IERS Conventions 2010, equation 21 of the chapter) at the time
/// `utc`: its two coordinates in milli arc seconds.
fn secular_pole(utc: Time) -> (f64, f64) {
    // Years of 365.25 days from J2000.0.
    let years = (utc.utc_to_gps() - super::j2000_gps()) / 86400.0 / 365.25;
    (55.0 + 1.677 * years, 320.5 + 3.460 * years)
}

/// The pole tide at the station `pos` at the time `utc`: east, north, up (m).
pub(super) fn displacement(utc: Time, pos: &Geodetic, pole: &EarthOrientation) -> EnuVector {
    let pos = pos.as_array();
    let (x_secular, y_secular) = secular_pole(utc);
    // Equation 7.24 (arc seconds).
    let m1 = pole.xp / AS2R - x_secular * 1E-3;
    let m2 = -pole.yp / AS2R + y_secular * 1E-3;
    let cosl = math::cos(pos[1]);
    let sinl = math::sin(pos[1]);
    EnuVector::from_raw([
        9E-3 * math::sin(pos[0]) * (m1 * sinl - m2 * cosl),
        -9E-3 * math::cos(2.0 * pos[0]) * (m1 * cosl + m2 * sinl),
        -33E-3 * math::sin(2.0 * pos[0]) * (m1 * cosl + m2 * sinl),
    ])
}
