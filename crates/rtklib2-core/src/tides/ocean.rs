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

//! Ocean tide loading: the deformation of the Earth by the weight of the ocean tides.
//!
//! The loading values of a station give 11 constituents. Their admittance, the value of a
//! constituent divided by its equilibrium amplitude, is interpolated over the frequency in
//! three bands (long period, diurnal, semi-diurnal), and 342 constituents are summed.
//!
//! # Derived work of the IERS Conventions software
//!
//! This module is based on the routines of the IERS Conventions Center for ocean loading.
//! It is not IERS Conventions software, and the Center has neither distributed nor endorsed
//! it. The IERS Conventions Software License applies to it; its text stands at the head of
//! the source file and in the file `LICENSE`. A program that holds this code must come with
//! the source of this file.
//!
//! How it is based on the original and differs from it:
//!
//! * It is a Rust translation of the translation into C in RTKLIB-EX, not of the original
//!   Fortran. The routines that make a time series of many samples and read files are left
//!   out.
//! * All routines have new names.
//! * One call gives the value of one time: the constituents are summed in the order of the
//!   table, with no recursion from sample to sample.
//! * The fundamental arguments and the splines are computed once for the three components.
//!   No value is kept between calls (known difference KD-TD3).
//! * Numbers are `f64`, in arrays of fixed size; the time is the time type of this library.
//!   A BLQ file is read by the library, not here.

use core::f64::consts::PI;

use super::constituents::{CONSTITUENT_TABLE, LOADING_CONSTITUENTS};
use super::{CONSTITUENTS, OceanLoading};
use crate::math;
use crate::time::Time;

/// Degrees to radians.
const D2R: f64 = PI / 180.0;
/// Radians to degrees.
const R2D: f64 = 180.0 / PI;

/// The Doodson variables (degrees) and their rates (cycles per day) at one time.
pub(super) struct Variables {
    value: [f64; 6],
    rate: [f64; 6],
}

impl Variables {
    /// The variables at the time `ut1`.
    pub(super) fn at(ut1: Time) -> Variables {
        let calendar = ut1.to_calendar();
        let day_part =
            calendar.hour() / 24.0 + calendar.minute() / 1440.0 + calendar.second() / 86400.0;
        // Julian centuries from J2000.0.
        let t = (ut1.utc_to_gps() - super::j2000_gps()) / 86400.0 / 36525.0;
        // The Delaunay arguments of the IERS Conventions (degrees): the mean anomalies of
        // the moon and the sun, the argument of latitude of the moon, the elongation of
        // the moon from the sun and the longitude of the node of the moon.
        let anomaly = t * (t * (t * (t * -6.8e-8 + 1.43431e-5) + 0.0088553333) + 477198.8675605)
            + 134.96340251;
        let sun_anomaly = t * (t * (t * (t * -3.2e-9 + 3.78e-8) - 1.536667e-4) + 35999.0502911389)
            + 357.5291091806;
        let latitude =
            t * (t * (t * (t * 1.2e-9 - 2.881e-7) - 0.003542) + 483202.0174577222) + 93.27209062;
        let elongation = t
            * (t * (t * (t * -8.8e-9 + 1.8314e-6) - 0.0017696111) + 445267.1114469445)
            + 297.8501954694;
        let node = t * (t * (t * (t * -1.65e-8 + 2.1394e-6) + 0.0020756111) - 1934.1362619722)
            + 125.04455501;

        let mut value = [0.0; 6];
        value[0] = day_part * 360.0 - elongation;
        value[1] = latitude + node;
        value[2] = value[1] - elongation;
        value[3] = value[1] - anomaly;
        value[4] = -node;
        value[5] = value[2] - sun_anomaly;

        let anomaly_rate = t * 1.3e-9 + 0.0362916471;
        let sun_rate = 0.0027377786;
        let latitude_rate = 0.0367481951 - t * 5e-10;
        let elongation_rate = 0.033863192 - t * 3e-10;
        let node_rate = t * 3e-10 - 1.470938e-4;
        let mut rate = [0.0; 6];
        rate[0] = 1.0 - elongation_rate;
        rate[1] = latitude_rate + node_rate;
        rate[2] = rate[1] - elongation_rate;
        rate[3] = rate[1] - anomaly_rate;
        rate[4] = -node_rate;
        rate[5] = rate[2] - sun_rate;
        Variables { value, rate }
    }

    /// The frequency (cycles per day) and the phase (0 to 360 degrees) of the constituent
    /// with the multipliers `multipliers`.
    pub(super) fn constituent(&self, multipliers: &[i8; 6]) -> (f64, f64) {
        let mut frequency = 0.0;
        let mut phase = 0.0;
        for ((&n, value), rate) in multipliers.iter().zip(self.value).zip(self.rate) {
            frequency += f64::from(n) * rate;
            phase += f64::from(n) * value;
        }
        phase %= 360.0;
        if phase < 0.0 {
            phase += 360.0;
        }
        (frequency, phase)
    }
}

/// The frequencies of the loading constituents in rising order, how many of them are in
/// each band, and where each comes from.
struct Knots {
    /// Frequencies (cycles per day), rising.
    frequency: [f64; CONSTITUENTS],
    /// The number of the constituent of the loading values at each place.
    place: [usize; CONSTITUENTS],
    /// The amplitude in the table of each constituent of the loading values, its size.
    equilibrium: [f64; CONSTITUENTS],
    long_period: usize,
    diurnal: usize,
    semidiurnal: usize,
}

impl Knots {
    fn at(variables: &Variables) -> Knots {
        let mut equilibrium = [1.0; CONSTITUENTS];
        let mut found = [(0.0, 0); CONSTITUENTS];
        for (i, (multipliers, out)) in LOADING_CONSTITUENTS.iter().zip(&mut found).enumerate() {
            // Each constituent of the loading values is in the table.
            if let Some((amplitude, _)) = CONSTITUENT_TABLE.iter().find(|(_, m)| m == multipliers) {
                equilibrium[i] = amplitude.abs();
            }
            *out = (variables.constituent(multipliers).0, i);
        }
        // Equal frequencies keep their order.
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        let count = |from: f64, to: f64| found.iter().filter(|(f, _)| *f < to && *f > from).count();
        Knots {
            frequency: found.map(|(f, _)| f),
            place: found.map(|(_, i)| i),
            equilibrium,
            long_period: count(f64::NEG_INFINITY, 0.5),
            diurnal: count(0.5, 1.5),
            semidiurnal: count(1.5, 2.5),
        }
    }
}

/// One band of the admittance of one component: its knots, its real and imaginary parts
/// and their second derivatives.
struct Band<'a> {
    x: &'a [f64],
    real: &'a [f64],
    imaginary: &'a [f64],
    real_second: [f64; CONSTITUENTS],
    imaginary_second: [f64; CONSTITUENTS],
}

impl<'a> Band<'a> {
    fn new(x: &'a [f64], real: &'a [f64], imaginary: &'a [f64]) -> Band<'a> {
        Band {
            x,
            real,
            imaginary,
            real_second: second_derivatives(x, real),
            imaginary_second: second_derivatives(x, imaginary),
        }
    }

    /// The real and the imaginary part of the admittance at the frequency `f`.
    fn at(&self, f: f64) -> (f64, f64) {
        (
            interpolate(f, self.x, self.real, &self.real_second),
            interpolate(f, self.x, self.imaginary, &self.imaginary_second),
        )
    }
}

/// The slope at the end of a curve through three points: the differences `u1`, `u2` of
/// the values and `x1`, `x2` of the places to the end point.
fn end_slope(u1: f64, x1: f64, u2: f64, x2: f64) -> f64 {
    (u1 / (x1 * x1) - u2 / (x2 * x2)) / (1.0 / x1 - 1.0 / x2)
}

/// The second derivatives of the cubic spline through the points `x`, `u` (at most
/// [`CONSTITUENTS`]). For 3 points or less they are 0: straight lines.
fn second_derivatives(x: &[f64], u: &[f64]) -> [f64; CONSTITUENTS] {
    let mut s = [0.0; CONSTITUENTS];
    let n = x.len();
    if n <= 3 {
        return s;
    }
    let q1 = end_slope(u[1] - u[0], x[1] - x[0], u[2] - u[0], x[2] - x[0]);
    let qn = end_slope(
        u[n - 2] - u[n - 1],
        x[n - 2] - x[n - 1],
        u[n - 3] - u[n - 1],
        x[n - 3] - x[n - 1],
    );
    s[0] = ((u[1] - u[0]) / (x[1] - x[0]) - q1) * 6.0;
    for i in 1..n - 1 {
        s[i] = (u[i - 1] / (x[i] - x[i - 1])
            - u[i] * (1.0 / (x[i] - x[i - 1]) + 1.0 / (x[i + 1] - x[i]))
            + u[i + 1] / (x[i + 1] - x[i]))
            * 6.0;
    }
    s[n - 1] = (qn + (u[n - 2] - u[n - 1]) / (x[n - 1] - x[n - 2])) * 6.0;
    let mut a = [0.0; CONSTITUENTS];
    a[0] = (x[1] - x[0]) * 2.0;
    a[1] = (x[1] - x[0]) * 1.5 + (x[2] - x[1]) * 2.0;
    s[1] -= s[0] * 0.5;
    for i in 2..n - 1 {
        let c = (x[i] - x[i - 1]) / a[i - 1];
        a[i] = (x[i + 1] - x[i - 1]) * 2.0 - c * (x[i] - x[i - 1]);
        s[i] -= c * s[i - 1];
    }
    let c = (x[n - 1] - x[n - 2]) / a[n - 2];
    a[n - 1] = (2.0 - c) * (x[n - 1] - x[n - 2]);
    s[n - 1] -= c * s[n - 2];
    // Back substitution.
    s[n - 1] /= a[n - 1];
    for i in (0..n - 1).rev() {
        s[i] = (s[i] - (x[i + 1] - x[i]) * s[i + 1]) / a[i];
    }
    s
}

/// The value at `y` of the spline with the second derivatives `s`. Outside the points it
/// is the value of the end point; with no point it is 0.
fn interpolate(y: f64, x: &[f64], u: &[f64], s: &[f64; CONSTITUENTS]) -> f64 {
    let (Some(&first), Some(&last)) = (u.first(), u.last()) else {
        return 0.0;
    };
    let n = x.len();
    if n == 1 || y <= x[0] {
        return first;
    }
    if y >= x[n - 1] {
        return last;
    }
    let (mut k1, mut k2) = (0, 0);
    for k in 1..n {
        if x[k - 1] < y && x[k] >= y {
            (k1, k2) = (k - 1, k);
        }
    }
    let (dy, dy1, dk) = (x[k2] - y, y - x[k1], x[k2] - x[k1]);
    let f1 = (s[k1] * dy * dy * dy + s[k2] * dy1 * dy1 * dy1) / (dk * 6.0);
    let f2 = dy1 * (u[k2] / dk - s[k2] * dk / 6.0);
    let f3 = dy * (u[k1] / dk - s[k1] * dk / 6.0);
    f1 + f2 + f3
}

/// The ocean loading displacement (m) at the time `ut1`: radial (up), west, south.
pub(super) fn displacement(ut1: Time, loading: &OceanLoading) -> [f64; 3] {
    let variables = Variables::at(ut1);
    let knots = Knots::at(&variables);
    // The real and imaginary parts of the admittance of each component, in the order of
    // the frequencies.
    let parts: [[[f64; CONSTITUENTS]; 2]; 3] = core::array::from_fn(|component| {
        let part = |turn: fn(f64) -> f64| {
            knots.place.map(|i| {
                loading.amplitudes_m[i][component] * turn(loading.phases_deg[i][component] * D2R)
                    / knots.equilibrium[i]
            })
        };
        [part(math::cos), part(math::sin)]
    });
    let diurnal = knots.long_period;
    let semidiurnal = diurnal + knots.diurnal;
    let ranges = [
        0..diurnal,
        diurnal..semidiurnal,
        semidiurnal..semidiurnal + knots.semidiurnal,
    ];
    let bands: [[Band; 3]; 3] = core::array::from_fn(|component| {
        let [real, imaginary] = &parts[component];
        ranges.clone().map(|range| {
            Band::new(
                &knots.frequency[range.clone()],
                &real[range.clone()],
                &imaginary[range],
            )
        })
    });

    let mut sum = [0.0; 3];
    for (amplitude, multipliers) in &CONSTITUENT_TABLE {
        // The band, and the phase of the equilibrium tide of the band (degrees).
        let (band, turn) = match multipliers[0] {
            0 => (0, 180.0),
            1 => (1, 90.0),
            _ => (2, 0.0),
        };
        if band == 0 && knots.long_period == 0 {
            continue;
        }
        let (frequency, phase) = variables.constituent(multipliers);
        for (out, component) in sum.iter_mut().zip(&bands) {
            let (real, imaginary) = component[band].at(frequency);
            let size = amplitude * math::sqrt(real * real + imaginary * imaginary);
            let mut angle = phase + turn + math::atan2(imaginary, real) * R2D;
            if angle > 180.0 {
                angle -= 360.0;
            }
            *out += size * math::cos(D2R * angle);
        }
    }
    sum
}
