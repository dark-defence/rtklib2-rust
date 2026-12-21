// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use super::least_squares::least_squares;
use super::{MAX_ITERATIONS, SatData, UsedRecord, Velocity, carrier_frequency};
use crate::consts::{CLIGHT, OMGE};
use crate::coord::{EcefPosition, ecef_to_geodetic, enu_rotation, norm, sum_products};
use crate::math;
use alloc::vec::Vec;

/// Standard deviation of the Doppler measurement (Hz). Default of RTKLIB-EX. The option
/// `stats-errdoppler` is not supported, so this value is fixed.
pub(super) const DOPPLER_ERROR_HZ: f64 = 1.0;

/// The velocity iteration has converged when the norm of the update is below this value
/// (m/s). RTKLIB-EX value.
const VELOCITY_CONVERGENCE_LIMIT: f64 = 1e-6;

/// Number of states of the velocity estimate: the velocity and the clock drift. Fewer rows
/// than this end the estimate.
const VELOCITY_STATES: usize = 4;

/// The rows of one iteration of the velocity estimate: the design row and the residual of
/// each record that counts, both divided by the standard deviation of the range rate.
///
/// `position` is the receiver position, `enu` the rotation matrix to the local frame at it
/// (rows east, north, up) and `x` the velocity and the clock drift (m/s).
fn range_rate_rows(
    sats: &[SatData],
    used: &[UsedRecord],
    position: &[f64; 3],
    enu: &[[f64; 3]; 3],
    x: &[f64; VELOCITY_STATES],
) -> Vec<(Vec<f64>, f64)> {
    let mut rows = Vec::new();
    for record in used {
        let Some(sat) = sats.get(record.record) else {
            continue;
        };
        let freq = sat
            .observation
            .and_then(|(code, _)| carrier_frequency(sat, code));
        let (Some(doppler), Some(freq), Some(state)) = (sat.doppler, freq, &sat.state) else {
            continue;
        };
        // a record with no Doppler or no satellite velocity does not count
        if doppler == 0.0 || norm(&state.velocity) <= 0.0 {
            continue;
        }
        // line of sight in the local frame, then in ECEF
        let (az, el) = record.azel;
        let cosel = math::cos(el);
        let a = [math::sin(az) * cosel, math::cos(az) * cosel, math::sin(el)];
        let mut e = [0.0; 3];
        for (i, out) in e.iter_mut().enumerate() {
            *out = sum_products(enu.iter().zip(&a).map(|(row, a)| row[i] * a));
        }
        // satellite velocity relative to the receiver
        let sv = &state.velocity;
        let vs = [sv[0] - x[0], sv[1] - x[1], sv[2] - x[2]];
        // range rate with the Earth rotation correction
        let sp = state.position.as_array();
        let rate = vs[0] * e[0]
            + vs[1] * e[1]
            + vs[2] * e[2]
            + OMGE / CLIGHT
                * (sv[1] * position[0] + sp[1] * x[0] - sv[0] * position[1] - sp[0] * x[1]);
        // standard deviation of the range rate (m/s)
        let sig = DOPPLER_ERROR_HZ * CLIGHT / freq;
        // range rate residual and design row
        let v = (-doppler * CLIGHT / freq - (rate + x[3] - CLIGHT * state.clock_drift)) / sig;
        let h = e.iter().map(|e| -e / sig).chain([1.0 / sig]).collect();
        rows.push((h, v));
    }
    rows
}

/// The receiver velocity and clock drift from the Doppler of the used records.
///
/// `position` is the position of the solution, `used` the used records of the solution with
/// their look angles. `None` where RTKLIB-EX leaves the velocity unset: fewer than 4 rows, a
/// failed least squares, no convergence in `MAX_ITERATIONS` iterations (known difference D5
/// of the module documentation of `rtklib2_core::spp`).
pub(super) fn estimate_velocity(
    position: &EcefPosition,
    sats: &[SatData],
    used: &[UsedRecord],
) -> Option<Velocity> {
    let enu = enu_rotation(&ecef_to_geodetic(position));
    let mut x = [0.0; VELOCITY_STATES];
    for _ in 0..MAX_ITERATIONS {
        let rows = range_rate_rows(sats, used, position.as_array(), &enu, &x);
        if rows.len() < VELOCITY_STATES {
            return None;
        }
        let (dx, q) = least_squares(&rows, VELOCITY_STATES)?;
        for (state, update) in x.iter_mut().zip(&dx) {
            *state += update;
        }
        if norm(&dx) < VELOCITY_CONVERGENCE_LIMIT {
            let n = VELOCITY_STATES;
            return Some(Velocity {
                ecef: [x[0], x[1], x[2]],
                covariance: [
                    [q[0], q[n], q[2 * n]],
                    [q[n], q[n + 1], q[2 * n + 1]],
                    [q[2 * n], q[2 * n + 1], q[2 * n + 2]],
                ],
                clock_drift: Some(x[3] / CLIGHT),
            });
        }
    }
    None
}
