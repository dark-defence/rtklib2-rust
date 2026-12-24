// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! What the observation reader keeps: the time span and step.

use crate::convert::screen::screent;
#[cfg(doc)]
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::time::Time;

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
