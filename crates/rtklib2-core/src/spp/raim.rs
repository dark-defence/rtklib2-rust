// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use super::velocity::estimate_velocity;
use super::{Kept, POSITION_STATES, SatData, Solution, Spp, UsedRecord, sqr};
use crate::atmos::Klobuchar;
use crate::error::Error;
use crate::math;
use crate::time::Time;
use alloc::vec::Vec;

/// RAIM runs only for an epoch with at least this number of records. C: `n>=6`,
/// `src/pntpos.c:689`.
const RAIM_MIN_RECORDS: usize = 6;

/// A RAIM trial needs at least this number of used satellites. C: `nvsat<5`,
/// `src/pntpos.c:511`.
pub(super) const RAIM_MIN_SATELLITES: usize = 5;

/// The rms (m) that a RAIM trial must not exceed at the start. C: `rms=100.0`,
/// `src/pntpos.c:480`.
pub(super) const RAIM_START_RMS: f64 = 100.0;

/// Tests if the rms of a RAIM trial is accepted: it is not above the best rms so far, so an
/// equal value replaces the earlier trial. C: `if (rms_e>rms) continue;`, `src/pntpos.c:520`.
/// A NaN is accepted, as in C.
pub(super) fn is_not_worse(rms: f64, best: f64) -> bool {
    rms.partial_cmp(&best) != Some(core::cmp::Ordering::Greater)
}

impl Spp {
    /// [`Spp::solve_records`]. With `kept`, it also stores what C keeps in `sol`, `azel`,
    /// `vsat` and `resp` (see [`SppForRtk`]); without it nothing of that is built. After a
    /// kept RAIM trial the look angles of every record but the dropped one, and the used
    /// records, are those of the trial; the dropped record keeps the angles it had before
    /// that trial (C: `src/pntpos.c:523-534`). `sats` is the same after the call.
    pub(super) fn solve_kept(
        &mut self,
        time: Time,
        sats: &mut Vec<SatData>,
        klobuchar: Option<&Klobuchar>,
        mut kept: Option<&mut Kept>,
    ) -> Result<Solution, Error> {
        let mask = self.options.elevation_mask;
        let first = Self::estimate_into(
            &mut self.position,
            mask,
            time,
            sats,
            klobuchar,
            kept.as_deref_mut(),
        );
        let error = match first {
            Ok((mut solution, _, used)) => {
                // C: `estvel` after a valid `estpos`, `src/pntpos.c:693-695`.
                solution.velocity = estimate_velocity(&solution.position, sats, &used);
                return Ok(solution);
            }
            Err(error) => error,
        };
        if !(self.options.raim && sats.len() >= RAIM_MIN_RECORDS) {
            return Err(error);
        }
        // C: `raim_fde`, `src/pntpos.c:471-547`. `sol_e` is zero once per call
        // (`src/pntpos.c:478`): the first trial starts at (0, 0, 0) and a later trial at the
        // position of the last trial that converged.
        let mut chain = [0.0; POSITION_STATES];
        let mut best: Option<(Solution, Vec<UsedRecord>)> = None;
        let mut best_rms = RAIM_START_RMS;
        for i in 0..sats.len() {
            // The trial drops the record i (`src/pntpos.c:489-499`).
            let dropped = sats.remove(i);
            let mut trial_kept = kept.is_some().then(Kept::default);
            let trial =
                Self::estimate_into(&mut chain, mask, time, sats, klobuchar, trial_kept.as_mut());
            sats.insert(i, dropped);
            let Ok((mut solution, residuals, mut used)) = trial else {
                continue;
            };
            if solution.satellites < RAIM_MIN_SATELLITES {
                continue;
            }
            // C: `rms_e` is the sum of the squares in record order, then the root of the mean
            // (`src/pntpos.c:506-516`).
            let mut sum = 0.0;
            for residual in &residuals {
                sum += sqr(*residual);
            }
            let rms = math::sqrt(sum / solution.satellites as f64);
            if !is_not_worse(rms, best_rms) {
                continue;
            }
            solution.raim_excluded = Some(sats[i].satellite);
            self.position = solution.position.into_array();
            best_rms = rms;
            // The trial list lacks the record i: the records from i on move back by one
            // place (C: the copy of `vsat_e` and `azel_e` to every record except `i`,
            // `src/pntpos.c:523-528`).
            for record in &mut used {
                if record.record >= i {
                    record.record += 1;
                }
            }
            if let (Some(kept), Some(trial_kept)) = (kept.as_deref_mut(), trial_kept) {
                kept.estimate = trial_kept.estimate;
                // C copies `azel` of every record but `i`; the record `i` keeps its angles.
                let places = (0..sats.len()).filter(|&j| j != i);
                for (place, look) in places.zip(trial_kept.looks) {
                    kept.looks[place] = look;
                }
                kept.rows = used
                    .iter()
                    .zip(&residuals)
                    .map(|(record, &residual)| (record.record, residual))
                    .collect();
            }
            best = Some((solution, used));
        }
        // C: `estvel` after the kept trial, `src/pntpos.c:693-695`.
        let (mut solution, used) = best.ok_or(error)?;
        solution.velocity = estimate_velocity(&solution.position, sats, &used);
        Ok(solution)
    }
}
