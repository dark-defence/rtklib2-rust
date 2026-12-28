// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

// This file is also a derived work of software of the IERS Conventions Center. It is
// not IERS Conventions software, and the Center has neither distributed nor endorsed
// it. The IERS Conventions Software License applies to it:
//
//+----------------------------------------------------------------------
//
//  Copyright (C) 2008
//  IERS Conventions Center
//
//  ==================================
//  IERS Conventions Software License
//  ==================================
//
//  NOTICE TO USER:
//
//  BY USING THIS SOFTWARE YOU ACCEPT THE FOLLOWING TERMS AND CONDITIONS
//  WHICH APPLY TO ITS USE.
//
//  1. The Software is provided by the IERS Conventions Center ("the
//     Center").
//
//  2. Permission is granted to anyone to use the Software for any
//     purpose, including commercial applications, free of charge,
//     subject to the conditions and restrictions listed below.
//
//  3. You (the user) may adapt the Software and its algorithms for your
//     own purposes and you may distribute the resulting "derived work"
//     to others, provided that the derived work complies with the
//     following requirements:
//
//     a) Your work shall be clearly identified so that it cannot be
//        mistaken for IERS Conventions software and that it has been
//        neither distributed by nor endorsed by the Center.
//
//     b) Your work (including source code) must contain descriptions of
//        how the derived work is based upon and/or differs from the
//        original Software.
//
//     c) The name(s) of all modified routine(s) that you distribute
//        shall be changed.
//
//     d) The origin of the IERS Conventions components of your derived
//        work must not be misrepresented; you must not claim that you
//        wrote the original Software.
//
//     e) The source code must be included for all routine(s) that you
//        distribute.  This notice must be reproduced intact in any
//        source distribution.
//
//  4. In any published work produced by the user and which includes
//     results achieved by using the Software, you shall acknowledge
//     that the Software was used in obtaining those results.
//
//  5. The Software is provided to the user "as is" and the Center makes
//     no warranty as to its use or performance.   The Center does not
//     and cannot warrant the performance or results which the user may
//     obtain by using the Software.  The Center makes no warranties,
//     express or implied, as to non-infringement of third party rights,
//     merchantability, or fitness for any particular purpose.  In no
//     event will the Center be liable to the user for any consequential,
//     incidental, or special damages, including any lost profits or lost
//     savings, even if a Center representative has been advised of such
//     damages, or for any claim by any third party.
//
//  Correspondence concerning IERS Conventions software should be
//  addressed as follows:
//
//                     Gerard Petit
//     Internet email: gpetit[at]bipm.org
//     Postal address: IERS Conventions Center
//                     Time, frequency and gravimetry section, BIPM
//                     Pavillon de Breteuil
//                     92312 Sevres  FRANCE
//
//     or
//
//                     Brian Luzum
//     Internet email: brian.luzum[at]usno.navy.mil
//     Postal address: IERS Conventions Center
//                     Earth Orientation Department
//                     3450 Massachusetts Ave, NW
//                     Washington, DC 20392
//
//
//-----------------------------------------------------------------------

//! The solid earth tide: the deformation of the Earth by the sun and the moon (IERS
//! Conventions 2010, section 7.1.1).
//!
//! # Derived work of the IERS Conventions software
//!
//! This module is based on the routines of the IERS Conventions Center for the solid earth
//! tide. It is not IERS Conventions software, and the Center has neither distributed nor
//! endorsed it. The IERS Conventions Software License applies to it; its text stands at the
//! head of the source file and in the file `LICENSE`. A program that holds this code must
//! come with the source of this file.
//!
//! How it is based on the original and differs from it:
//!
//! * It is a Rust translation of the translation into C in RTKLIB-EX, not of the original
//!   Fortran.
//! * All routines have new names, and one struct holds the sines and cosines of the
//!   station for all of them.
//! * Vectors are arrays of `f64`. The time is the time type of this library; the hour of
//!   day is that of UTC.
//! * The permanent tide is not put back (as in RTKLIB-EX): the result is tide free.
//! * The frequency-dependent corrections come in a later step.
//! * A station on the axis of the Earth gets longitude 0 (known difference KD-TD2).

use crate::coord::norm;
use crate::math;

/// Nominal Love and Shida numbers of degree 2.
const H2_NOMINAL: f64 = 0.6078;
const L2_NOMINAL: f64 = 0.0847;
/// Love and Shida numbers of degree 3.
const H3: f64 = 0.292;
const L3: f64 = 0.015;
/// Mass of the sun and of the moon in Earth masses.
const SUN_MASS_RATIO: f64 = 332946.0482;
const MOON_MASS_RATIO: f64 = 0.0123000371;
/// Equator radius of the Earth of these terms (m).
const EARTH_RADIUS: f64 = 6378136.6;

/// The sines and cosines of the geocentric latitude and longitude of a station.
pub(super) struct Angles {
    sinphi: f64,
    cosphi: f64,
    sinla: f64,
    cosla: f64,
}

impl Angles {
    /// The angles of the station `p` whose distance from the centre is `radius`.
    ///
    /// On the axis of the Earth the longitude is 0 (KD-TD2): RTKLIB-EX divides 0 by 0
    /// there.
    pub(super) fn new(p: [f64; 3], radius: f64) -> Angles {
        let cosphi = math::sqrt(p[0] * p[0] + p[1] * p[1]) / radius;
        let (cosla, sinla) = if cosphi == 0.0 {
            (1.0, 0.0)
        } else {
            (p[0] / cosphi / radius, p[1] / cosphi / radius)
        };
        Angles {
            sinphi: p[2] / radius,
            cosphi,
            sinla,
            cosla,
        }
    }

    /// The vector with the radial, north and east parts `dr`, `dn`, `de`.
    fn to_ecef(&self, dr: f64, dn: f64, de: f64) -> [f64; 3] {
        let Angles {
            sinphi,
            cosphi,
            sinla,
            cosla,
        } = *self;
        [
            dr * cosla * cosphi - de * sinla - dn * sinphi * cosla,
            dr * sinla * cosphi + de * cosla - dn * sinphi * sinla,
            dr * sinphi + dn * cosphi,
        ]
    }
}

/// A body that raises the tide: its position, its distance and its factor of degree 2.
pub(super) struct Body {
    pub(super) x: [f64; 3],
    pub(super) distance: f64,
    pub(super) factor: f64,
}

/// Adds the vector `part` to `sum`.
fn add(sum: &mut [f64; 3], part: [f64; 3]) {
    for (out, value) in sum.iter_mut().zip(part) {
        *out += value;
    }
}

/// The solid earth tide of the station `station` with the sun at `sun` and the moon at
/// `moon` (all ECEF, m).
pub(super) fn displacement(station: [f64; 3], sun: [f64; 3], moon: [f64; 3]) -> [f64; 3] {
    let square = |v: [f64; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let radius = math::sqrt(square(station));
    let sun_distance = math::sqrt(square(sun));
    let moon_distance = math::sqrt(square(moon));
    // The sum of the products runs from the last element to the first.
    let product = |a: [f64; 3], b: [f64; 3]| {
        let mut sum = 0.0;
        for (a, b) in a.iter().zip(b).rev() {
            sum += a * b;
        }
        sum
    };
    let sun_cos = product(station, sun) / radius / sun_distance;
    let moon_cos = product(station, moon) / radius / moon_distance;

    let cosphi = math::sqrt(station[0] * station[0] + station[1] * station[1]) / radius;
    let h2 = H2_NOMINAL - (1.0 - 3.0 / 2.0 * (cosphi * cosphi)) * 6e-4;
    let l2 = L2_NOMINAL + (1.0 - 3.0 / 2.0 * (cosphi * cosphi)) * 2e-4;

    let p2 = |c: f64| 3.0 * (h2 / 2.0 - l2) * (c * c) - h2 / 2.0;
    let p3 = |c: f64| 5.0 / 2.0 * (H3 - L3 * 3.0) * (c * c * c) + 3.0 / 2.0 * (L3 - H3) * c;
    // Along the direction of the body.
    let x2 = |c: f64| 3.0 * l2 * c;
    let x3 = |c: f64| 3.0 / 2.0 * L3 * (c * c * 5.0 - 1.0);

    let sun_ratio = EARTH_RADIUS / sun_distance;
    let sun_factor = SUN_MASS_RATIO * EARTH_RADIUS * (sun_ratio * sun_ratio) * sun_ratio;
    let moon_ratio = EARTH_RADIUS / moon_distance;
    let moon_factor = MOON_MASS_RATIO * EARTH_RADIUS * (moon_ratio * moon_ratio) * moon_ratio;
    let sun_factor3 = sun_factor * sun_ratio;
    let moon_factor3 = moon_factor * moon_ratio;

    let mut sum = [0.0; 3];
    for (i, out) in sum.iter_mut().enumerate() {
        *out = sun_factor
            * (x2(sun_cos) * sun[i] / sun_distance + p2(sun_cos) * station[i] / radius)
            + moon_factor
                * (x2(moon_cos) * moon[i] / moon_distance + p2(moon_cos) * station[i] / radius)
            + sun_factor3
                * (x3(sun_cos) * sun[i] / sun_distance + p3(sun_cos) * station[i] / radius)
            + moon_factor3
                * (x3(moon_cos) * moon[i] / moon_distance + p3(moon_cos) * station[i] / radius);
    }

    // The terms below take the distances with the sum from the last element.
    let angles = Angles::new(station, norm(&station));
    let sun = Body {
        x: sun,
        distance: norm(&sun),
        factor: sun_factor,
    };
    let moon = Body {
        x: moon,
        distance: norm(&moon),
        factor: moon_factor,
    };
    add(&mut sum, out_of_phase_diurnal(&angles, &sun, &moon));
    add(&mut sum, out_of_phase_semidiurnal(&angles, &sun, &moon));
    add(&mut sum, latitude_terms(&angles, &sun, &moon));
    sum
}

/// Out-of-phase part of the Love numbers in the diurnal band.
pub(super) fn out_of_phase_diurnal(a: &Angles, sun: &Body, moon: &Body) -> [f64; 3] {
    const DHI: f64 = -0.0025;
    const DLI: f64 = -7e-4;
    let Angles {
        sinphi,
        cosphi,
        sinla,
        cosla,
    } = *a;
    let cos2phi = cosphi * cosphi - sinphi * sinphi;
    let radial = |b: &Body| {
        DHI * -3.0 * sinphi * cosphi * b.factor * b.x[2] * (b.x[0] * sinla - b.x[1] * cosla)
            / (b.distance * b.distance)
    };
    let north = |b: &Body| {
        DLI * -3.0 * cos2phi * b.factor * b.x[2] * (b.x[0] * sinla - b.x[1] * cosla)
            / (b.distance * b.distance)
    };
    let east = |b: &Body| {
        DLI * -3.0 * sinphi * b.factor * b.x[2] * (b.x[0] * cosla + b.x[1] * sinla)
            / (b.distance * b.distance)
    };
    a.to_ecef(
        radial(sun) + radial(moon),
        north(sun) + north(moon),
        east(sun) + east(moon),
    )
}

/// Out-of-phase part of the Love numbers in the semi-diurnal band.
pub(super) fn out_of_phase_semidiurnal(a: &Angles, sun: &Body, moon: &Body) -> [f64; 3] {
    const DHI: f64 = -0.0022;
    const DLI: f64 = -7e-4;
    let Angles {
        sinphi,
        cosphi,
        sinla,
        cosla,
    } = *a;
    let cos2la = cosla * cosla - sinla * sinla;
    let sin2la = cosla * 2.0 * sinla;
    let odd =
        |b: &Body| (b.x[0] * b.x[0] - b.x[1] * b.x[1]) * sin2la - b.x[0] * 2.0 * b.x[1] * cos2la;
    let even =
        |b: &Body| (b.x[0] * b.x[0] - b.x[1] * b.x[1]) * cos2la + b.x[0] * 2.0 * b.x[1] * sin2la;
    let radial = |b: &Body| {
        -3.0 / 4.0 * DHI * (cosphi * cosphi) * b.factor * odd(b) / (b.distance * b.distance)
    };
    let north = |b: &Body| {
        3.0 / 2.0 * DLI * sinphi * cosphi * b.factor * odd(b) / (b.distance * b.distance)
    };
    let east =
        |b: &Body| -3.0 / 2.0 * DLI * cosphi * b.factor * even(b) / (b.distance * b.distance);
    a.to_ecef(
        radial(sun) + radial(moon),
        north(sun) + north(moon),
        east(sun) + east(moon),
    )
}

/// The terms of the latitude dependence of the Love numbers, diurnal and semi-diurnal.
pub(super) fn latitude_terms(a: &Angles, sun: &Body, moon: &Body) -> [f64; 3] {
    let Angles {
        sinphi,
        cosphi,
        sinla,
        cosla,
    } = *a;
    // These have no radial part.
    let to_ecef = |dn: f64, de: f64| {
        [
            -de * sinla - dn * sinphi * cosla,
            de * cosla - dn * sinphi * sinla,
            dn * cosphi,
        ]
    };
    let square = |b: &Body| b.distance * b.distance;

    let l1 = 0.0012;
    let north = |b: &Body| {
        -l1 * (sinphi * sinphi) * b.factor * b.x[2] * (b.x[0] * cosla + b.x[1] * sinla) / square(b)
    };
    let east = |b: &Body| {
        l1 * sinphi
            * (cosphi * cosphi - sinphi * sinphi)
            * b.factor
            * b.x[2]
            * (b.x[0] * sinla - b.x[1] * cosla)
            / square(b)
    };
    let de = 3.0 * (east(sun) + east(moon));
    let dn = 3.0 * (north(sun) + north(moon));
    let mut sum = to_ecef(dn, de);

    let l1 = 0.0024;
    let cos2la = cosla * cosla - sinla * sinla;
    let sin2la = 2.0 * cosla * sinla;
    let north = |b: &Body| {
        -l1 / 2.0
            * sinphi
            * cosphi
            * b.factor
            * ((b.x[0] * b.x[0] - b.x[1] * b.x[1]) * cos2la + b.x[0] * 2.0 * b.x[1] * sin2la)
            / square(b)
    };
    let east = |b: &Body| {
        -l1 / 2.0
            * (sinphi * sinphi)
            * cosphi
            * b.factor
            * ((b.x[0] * b.x[0] - b.x[1] * b.x[1]) * sin2la - b.x[0] * 2.0 * b.x[1] * cos2la)
            / square(b)
    };
    let de = 3.0 * (east(sun) + east(moon));
    let dn = 3.0 * (north(sun) + north(moon));
    add(&mut sum, to_ecef(dn, de));
    sum
}
