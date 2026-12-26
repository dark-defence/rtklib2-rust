// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use super::velocity::estimate_velocity;
use super::{Kept, POSITION_STATES, SatData, Solution, Spp, UsedRecord, sqr};
use crate::atmos::Klobuchar;
use crate::error::Error;
use crate::math;
use crate::time::Time;
use alloc::vec::Vec;

/// RAIM runs only for an epoch with at least this number of records. RTKLIB-EX value.
const RAIM_MIN_RECORDS: usize = 6;

/// A RAIM trial needs at least this number of used satellites. RTKLIB-EX value.
pub(super) const RAIM_MIN_SATELLITES: usize = 5;

/// The rms (m) that a RAIM trial must not exceed at the start. RTKLIB-EX value.
pub(super) const RAIM_START_RMS: f64 = 100.0;

/// Tests if the rms of a RAIM trial is accepted: it is not above the best rms so far, so an
/// equal value replaces the earlier trial. A NaN is accepted.
pub(super) fn is_not_worse(rms: f64, best: f64) -> bool {
    rms.partial_cmp(&best) != Some(core::cmp::Ordering::Greater)
}

impl Spp {
    /// [`Spp::solve_records`]. With `kept`, it also stores what RTKLIB-EX keeps for the
    /// solution, the look angles, the used flags and the residuals (see [`SppForRtk`]);
    /// without it nothing of that is built. After a kept RAIM trial the look angles of every
    /// record but the dropped one, and the used records, are those of the trial; the dropped
    /// record keeps the angles it had before that trial. `sats` is the same after the call.
    pub(super) fn solve_kept(
        &mut self,
        time: Time,
        sats: &mut Vec<SatData>,
        klobuchar: Option<&Klobuchar>,
        mut kept: Option<&mut Kept>,
    ) -> Result<Solution, Error> {
        let options = &self.options;
        let first = Self::estimate_into(
            &mut self.position,
            options,
            time,
            sats,
            klobuchar,
            kept.as_deref_mut(),
        );
        let error = match first {
            Ok((mut solution, _, used)) => {
                // the velocity follows a valid position
                solution.velocity =
                    estimate_velocity(&solution.position, sats, &used, options.doppler_error);
                return Ok(solution);
            }
            Err(error) => error,
        };
        if !(self.options.raim && sats.len() >= RAIM_MIN_RECORDS) {
            return Err(error);
        }
        // The trial position is zero once per call: the first trial starts at (0, 0, 0) and a
        // later trial at the position of the last trial that converged.
        let mut chain = [0.0; POSITION_STATES];
        let mut best: Option<(Solution, Vec<UsedRecord>)> = None;
        let mut best_rms = RAIM_START_RMS;
        for i in 0..sats.len() {
            // The trial drops the record i.
            let dropped = sats.remove(i);
            let mut trial_kept = kept.is_some().then(Kept::default);
            let trial = Self::estimate_into(
                &mut chain,
                options,
                time,
                sats,
                klobuchar,
                trial_kept.as_mut(),
            );
            sats.insert(i, dropped);
            let Ok((mut solution, residuals, mut used)) = trial else {
                continue;
            };
            if solution.satellites < RAIM_MIN_SATELLITES {
                continue;
            }
            // the sum of the squares in record order, then the root of the mean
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
            // place.
            for record in &mut used {
                if record.record >= i {
                    record.record += 1;
                }
            }
            if let (Some(kept), Some(trial_kept)) = (kept.as_deref_mut(), trial_kept) {
                kept.estimate = trial_kept.estimate;
                // Every record but `i` takes its angles from the trial; the record `i` keeps its
                // own.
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
        // the velocity follows the kept trial
        let (mut solution, used) = best.ok_or(error)?;
        let doppler_error = self.options.doppler_error;
        solution.velocity = estimate_velocity(&solution.position, sats, &used, doppler_error);
        Ok(solution)
    }
}
