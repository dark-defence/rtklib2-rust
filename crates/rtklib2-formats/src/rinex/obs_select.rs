// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! What the observation reader keeps: the time span and step, the slip flags of the epochs
//! that are left out .

use crate::convert::screen::screent;
#[cfg(doc)]
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::obs::SatObs;
use rtklib2_core::sat::Satellite;
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use std::collections::BTreeSet;

/// Bit of the loss of lock indicator: cycle slip.
const LLI_SLIP: u8 = 0x01;

/// What [`read_obs_with`](super::read_obs_with) keeps of a file.
///
/// The default keeps every epoch. An epoch is kept when its time is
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
}

impl ObsReadOptions {
    /// Whether an epoch of this time (GPST) is kept.
    pub(super) fn keeps(&self, time: Time) -> bool {
        screent(time, self.start, self.end, self.interval)
    }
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
