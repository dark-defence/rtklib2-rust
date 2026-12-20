// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use super::least_squares::least_squares;
use super::{MAX_ITERATIONS, SatData, UsedRecord, Velocity, carrier_frequency};
use crate::consts::{CLIGHT, OMGE};
use crate::coord::{EcefPosition, ecef_to_geodetic, enu_rotation, norm, sum_products};
use crate::math;
use alloc::vec::Vec;

/// Standard deviation of the Doppler measurement (Hz). C: `opt->err[4]`, 1.0 in
/// `src/rtkcmn.c:214`, read by `estvel` in `src/pntpos.c:603`. The option `stats-errdoppler`
/// is not ported, so the branch `err<=0.0` (`src/pntpos.c:584`) cannot run.
pub(super) const DOPPLER_ERROR_HZ: f64 = 1.0;

/// The velocity iteration has converged when the norm of the update is below this value
/// (m/s). C: `1E-6`, `src/pntpos.c:619`.
const VELOCITY_CONVERGENCE_LIMIT: f64 = 1e-6;

/// Number of states of the velocity estimate: the velocity and the clock drift. C: `x[4]`,
/// `src/pntpos.c:602`; fewer rows than this end the estimate (`src/pntpos.c:611`).
const VELOCITY_STATES: usize = 4;

/// The rows of one iteration of the velocity estimate: the design row and the residual of
/// each record that counts, both divided by the standard deviation of the range rate.
///
/// C: `resdop`, `src/pntpos.c:549-596`. `position` is `rr`, `enu` the matrix `E` of
/// `xyz2enu` at `rr` (rows east, north, up) and `x` the velocity and the clock drift (m/s).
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
        // C: `freq=sat2freq(obs[i].sat,obs[i].code[0],nav)`, `src/pntpos.c:563`.
        let freq = sat
            .observation
            .and_then(|(code, _)| carrier_frequency(sat, code));
        let (Some(doppler), Some(freq), Some(state)) = (sat.doppler, freq, &sat.state) else {
            continue;
        };
        // C: `obs[i].D[0]==0.0||...||norm(rs+3+i*6,3)<=0.0`, `src/pntpos.c:565-567`.
        if doppler == 0.0 || norm(&state.velocity) <= 0.0 {
            continue;
        }
        // line of sight in ECEF: `a` (`src/pntpos.c:569-572`), `E'*a` (`matmul("TN",...)`,
        // `src/pntpos.c:573`)
        let (az, el) = record.azel;
        let cosel = math::cos(el);
        let a = [math::sin(az) * cosel, math::cos(az) * cosel, math::sin(el)];
        let mut e = [0.0; 3];
        for (i, out) in e.iter_mut().enumerate() {
            *out = sum_products(enu.iter().zip(&a).map(|(row, a)| row[i] * a));
        }
        // satellite velocity relative to the receiver (`src/pntpos.c:576-578`)
        let sv = &state.velocity;
        let vs = [sv[0] - x[0], sv[1] - x[1], sv[2] - x[2]];
        // range rate with the Earth rotation correction (`src/pntpos.c:580-581`)
        let sp = state.position.as_array();
        let rate = vs[0] * e[0]
            + vs[1] * e[1]
            + vs[2] * e[2]
            + OMGE / CLIGHT
                * (sv[1] * position[0] + sp[1] * x[0] - sv[0] * position[1] - sp[0] * x[1]);
        // `sig=(err<=0.0)?1.0:err*CLIGHT/freq`, `src/pntpos.c:584`
        let sig = DOPPLER_ERROR_HZ * CLIGHT / freq;
        // range rate residual (`src/pntpos.c:587`) and design row (`src/pntpos.c:590-592`)
        let v = (-doppler * CLIGHT / freq - (rate + x[3] - CLIGHT * state.clock_drift)) / sig;
        let h = e.iter().map(|e| -e / sig).chain([1.0 / sig]).collect();
        rows.push((h, v));
    }
    rows
}

/// The receiver velocity and clock drift from the Doppler of the used records.
///
/// C: `estvel`, `src/pntpos.c:598-630`. `position` is the position of the solution (C:
/// `sol->rr`), `used` the used records of the solution with their look angles. `None` where C
/// leaves the velocity unset: fewer than 4 rows (`src/pntpos.c:611`), a failed least squares
/// (`src/pntpos.c:615`), no convergence in `MAX_ITERATIONS` iterations (`src/pntpos.c:608`).
pub(super) fn estimate_velocity(
    position: &[f64; 3],
    sats: &[SatData],
    used: &[UsedRecord],
) -> Option<Velocity> {
    let enu = enu_rotation(&ecef_to_geodetic(&EcefPosition::from_raw(*position)));
    let mut x = [0.0; VELOCITY_STATES];
    for _ in 0..MAX_ITERATIONS {
        let rows = range_rate_rows(sats, used, position, &enu, &x);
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
                // C: `qv` from `Q[0]`, `Q[5]`, `Q[10]`, `Q[1]`, `Q[6]`, `Q[2]`,
                // `src/pntpos.c:622-627`.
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
