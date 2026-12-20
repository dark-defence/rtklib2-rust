// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use super::least_squares::least_squares;
use super::pseudorange::rescode_with_looks;
use super::{
    CLOCK_GROUPS, Kept, MAX_ITERATIONS, NX, OFFSET_SYSTEMS, POSITION_STATES, SatData, Solution,
    SolutionStatus, Spp, TimeOffset, UsedRecord,
};
use crate::atmos::Klobuchar;
use crate::consts::CLIGHT;
use crate::coord::{EcefPosition, norm};
use crate::error::Error;
use crate::geometry::dops;
use crate::math;
use crate::time::Time;
use alloc::vec;
use alloc::vec::Vec;

/// The iteration has converged when the norm of the update is below this value (m).
/// C: `1E-4`, `src/pntpos.c:439`.
const CONVERGENCE_LIMIT: f64 = 1e-4;

/// Largest GDOP of a valid solution. C: `MAX_GDOP`, `src/pntpos.c:48`.
pub(super) const MAX_GDOP: f64 = 30.0;

impl Spp {
    /// [`Spp::estimate_into`] without the data of C `sol`, `azel`, `vsat` and `resp`.
    #[cfg(test)]
    pub(super) fn estimate(
        position: &mut [f64; POSITION_STATES],
        elevation_mask: f64,
        time: Time,
        sats: &[SatData],
        klobuchar: Option<&Klobuchar>,
    ) -> Result<(Solution, Vec<f64>, Vec<UsedRecord>), Error> {
        Self::estimate_into(position, elevation_mask, time, sats, klobuchar, None)
    }

    /// The iteration of C `estpos` (`src/pntpos.c:401-470`) and the check of `valsol` for the
    /// records of one epoch; see [`Spp::solve`].
    ///
    /// `position` is the start and, at convergence, the end position (C: `sol->rr`,
    /// `src/pntpos.c:413` and `450`). The second value is the residual of each used record
    /// of the last iteration, in record order (C: `resp`, `src/pntpos.c:353`). The third
    /// value lists the used records of the last iteration with their look angles, in record
    /// order (C: `vsat` and `azel`, `src/pntpos.c:294` and `353`); the velocity estimate
    /// needs them. The velocity of the returned solution is `None`.
    ///
    /// With `kept` it also stores the data that C keeps in `sol`, `azel`, `vsat` and `resp`,
    /// also when the estimate fails (see [`Kept`]); without it nothing is built for them.
    pub(super) fn estimate_into(
        position: &mut [f64; POSITION_STATES],
        elevation_mask: f64,
        time: Time,
        sats: &[SatData],
        klobuchar: Option<&Klobuchar>,
        mut kept: Option<&mut Kept>,
    ) -> Result<(Solution, Vec<f64>, Vec<UsedRecord>), Error> {
        if let Some(kept) = kept.as_deref_mut() {
            *kept = Kept {
                looks: vec![None; sats.len()],
                ..Kept::default()
            };
        }
        let mut x = [0.0; NX];
        x[..POSITION_STATES].copy_from_slice(position);
        for iteration in 0..MAX_ITERATIONS {
            let (rows, azels) = rescode_with_looks(
                iteration,
                sats,
                &x,
                time,
                klobuchar,
                elevation_mask,
                kept.as_deref_mut()
                    .map_or(&mut [][..], |k| &mut k.looks[..]),
            );
            if let Some(kept) = kept.as_deref_mut() {
                kept.rows = rows.iter().map(|row| (row.record, row.v)).collect();
            }
            let mut used_groups = [false; CLOCK_GROUPS];
            for row in &rows {
                used_groups[row.group] = true;
            }
            let group_count = used_groups.iter().filter(|used| **used).count();
            if rows.len() < POSITION_STATES + group_count {
                return Err(Error::TooFewSatellites { used: rows.len() });
            }
            // The states of this iteration: the position and the clock of each group with a
            // used satellite, in the order of the columns of C.
            let mut columns: Vec<usize> = (0..POSITION_STATES).collect();
            for (group, used) in used_groups.iter().enumerate() {
                if *used {
                    columns.push(POSITION_STATES + group);
                }
            }
            let n = columns.len();
            // weight by the standard deviation (C: `src/pntpos.c:427-430`)
            let weighted: Vec<(Vec<f64>, f64)> = rows
                .iter()
                .map(|row| {
                    let sig = math::sqrt(row.var);
                    (
                        columns.iter().map(|&c| row.h[c] / sig).collect(),
                        row.v / sig,
                    )
                })
                .collect();
            let (dx, q) = least_squares(&weighted, n).ok_or(Error::SingularMatrix)?;
            for (&column, update) in columns.iter().zip(&dx) {
                x[column] += update;
            }
            if norm(&dx) < CONVERGENCE_LIMIT {
                // C sets the position before it validates the solution (`src/pntpos.c:450`).
                *position = [x[0], x[1], x[2]];
                let gdop = dops(&azels, elevation_mask).map(|d| d.gdop);
                let geometry_ok = matches!(gdop, Some(g) if g > 0.0 && g <= MAX_GDOP);
                // Without `kept` nothing reads the `Solution` on this path, so the test comes
                // first and nothing is built.
                if kept.is_none() && !geometry_ok {
                    return Err(Error::BadGeometry { gdop });
                }
                let time_offsets = OFFSET_SYSTEMS
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| used_groups[index + 1])
                    .map(|(index, &system)| TimeOffset {
                        system,
                        offset: x[POSITION_STATES + 1 + index] / CLIGHT,
                    })
                    .collect();
                let solution = Solution {
                    time: time + (-x[3] / CLIGHT),
                    position: EcefPosition::from_raw(*position),
                    // C: `qr[3]=Q[1]`, `qr[4]=Q[2+NX]`, `qr[5]=Q[2]`, `src/pntpos.c:451-454`.
                    covariance: [
                        [q[0], q[n], q[2 * n]],
                        [q[n], q[n + 1], q[2 * n + 1]],
                        [q[2 * n], q[2 * n + 1], q[2 * n + 2]],
                    ],
                    clock_bias: x[3] / CLIGHT,
                    time_offsets,
                    status: SolutionStatus::Single,
                    satellites: rows.len(),
                    age: None,
                    ratio: None,
                    raim_excluded: None,
                    velocity: None,
                };
                // C writes `sol` before `valsol` (`src/pntpos.c:440-456`).
                if let Some(kept) = kept.as_deref_mut() {
                    kept.estimate = Some(solution.clone());
                }
                if !geometry_ok {
                    return Err(Error::BadGeometry { gdop });
                }
                let residuals = rows.iter().map(|row| row.v).collect();
                let used = rows
                    .iter()
                    .zip(&azels)
                    .map(|(row, &azel)| UsedRecord {
                        record: row.record,
                        azel,
                    })
                    .collect();
                return Ok((solution, residuals, used));
            }
        }
        Err(Error::NotConverged)
    }
}
