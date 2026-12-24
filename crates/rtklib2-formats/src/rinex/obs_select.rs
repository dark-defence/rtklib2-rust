// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! What the observation reader keeps: the time span and step, the slip flags of the epochs
//! that are left out, and the signals for the positioning engines.

use crate::convert::screen::screent;
use rtklib2_core::obs::{CodeSelection, ObsEpoch, SatObs};
use rtklib2_core::sat::Satellite;
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use std::cmp::Ordering;
use std::collections::BTreeSet;

/// Bit of the loss of lock indicator: cycle slip.
const LLI_SLIP: u8 = 0x01;

/// What [`read_obs_with`](super::read_obs_with) keeps of a file.
///
/// The default keeps every epoch and every signal. An epoch is kept when its time is
/// `start` minus 0.025 s or later, earlier than `end` plus 0.025 s, and, with an
/// `interval`, its second of the GPS week plus 0.025 s is at most 0.05 s above a multiple
/// of `interval` (the RTKLIB-EX rule).
///
/// ```
/// use rtklib2_formats::rinex::ObsReadOptions;
///
/// let mut options = ObsReadOptions::default();
/// options.interval = Some(30.0);
/// assert_eq!(options.start, None);
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct ObsReadOptions {
    /// First time to keep (GPST). `None`: from the start of the file.
    pub start: Option<Time>,
    /// Last time to keep (GPST). `None`: to the end of the file.
    pub end: Option<Time>,
    /// Step of the epochs (s). `None`, or 0 or less: every epoch.
    pub interval: Option<f64>,
    /// Keep only the signals that the positioning engines can use: those whose code is in
    /// the [`ObsEpoch::code_selection`] of the epoch. An epoch with no selection (RINEX
    /// 2.11 and lower) keeps all. The results of the engines do not change.
    pub engine_signals_only: bool,
}

impl ObsReadOptions {
    /// Whether this time (GPST) is inside `start` to `end`, whatever the step.
    pub(super) fn in_span(&self, time: Time) -> bool {
        screent(time, self.start, self.end, None)
    }

    /// Whether an epoch of this time (GPST) is kept.
    pub(super) fn keeps(&self, time: Time) -> bool {
        screent(time, self.start, self.end, self.interval)
    }
}

/// The order of two times. A difference that has no order (NaN) counts as equal, so a sort
/// never panics.
pub(super) fn time_order(a: Time, b: Time) -> Ordering {
    (a - b).partial_cmp(&0.0).unwrap_or(Ordering::Equal)
}

/// Slip flags of the epochs that were left out, until a kept epoch takes them.
///
/// The flag of a signal that was left out goes to the next kept record of the same
/// satellite and code that has a phase. The half cycle bit is not carried. RTKLIB-EX
/// drops the flag at the first kept record, also when it has no phase (known difference
/// KD-PP5 of [`read_obs_with`](super::read_obs_with)).
#[derive(Default)]
pub(super) struct SlipHold(BTreeSet<(Satellite, Code)>);

impl SlipHold {
    /// Takes the slip flags of an epoch that is left out.
    pub(super) fn hold(&mut self, satellites: &[SatObs]) {
        for sat in satellites {
            for signal in sat.signals.iter().filter(|s| s.lli & LLI_SLIP != 0) {
                self.0.insert((sat.satellite, signal.code));
            }
        }
    }

    /// Sets the held flags on the phases of a kept epoch.
    pub(super) fn restore(&mut self, satellites: &mut [SatObs]) {
        for sat in satellites {
            for signal in sat.signals.iter_mut().filter(|s| s.phase.is_some()) {
                if self.0.remove(&(sat.satellite, signal.code)) {
                    signal.lli |= LLI_SLIP;
                }
            }
        }
    }
}

/// Drops the signals that the code selection of the epoch does not hold and gives back the
/// unused space.
pub(super) fn keep_engine_signals(epoch: &mut ObsEpoch) {
    if let Some(selection) = epoch.code_selection {
        for sat in &mut epoch.satellites {
            let system = sat.satellite.system();
            sat.signals.retain(|signal| {
                (0..CodeSelection::FREQUENCY_INDEXES)
                    .any(|index| selection.code(system, index) == Some(signal.code))
            });
        }
    }
    for sat in &mut epoch.satellites {
        sat.signals.shrink_to_fit();
    }
    epoch.satellites.shrink_to_fit();
}
