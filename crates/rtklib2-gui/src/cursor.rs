//! The moment that the user points at in a time plot, and the epoch of each file that is
//! of that moment. The moment is always the time of an epoch. It has no drawing code.

use rtklib2_core::time::Time;

#[cfg(test)]
mod tests;

/// The moment that the user points at.
#[derive(Default)]
pub(crate) struct TimeCursor {
    at: Option<Time>,
}

impl TimeCursor {
    pub(crate) fn at(&self) -> Option<Time> {
        self.at
    }

    /// Takes the time of an epoch; true when it is another one than before.
    pub(crate) fn set(&mut self, epoch: Time) -> bool {
        let changed = self.at != Some(epoch);
        self.at = Some(epoch);
        changed
    }

    pub(crate) fn clear(&mut self) {
        self.at = None;
    }
}

/// The index of the time in `times` (s, rising order) that is nearest to `at`, the
/// earlier one of two at one distance; `None` for no time.
pub(crate) fn nearest(times: &[f64], at: f64) -> Option<usize> {
    let after = times.partition_point(|&t| t < at);
    let before = after.checked_sub(1);
    let next = (after < times.len()).then_some(after);
    match (before, next) {
        (Some(before), Some(next)) if at - times[before] <= times[next] - at => Some(before),
        (before, next) => next.or(before),
    }
}

/// The time of the epoch of all `files` that is nearest to `at`, the earlier one of two at
/// one distance. Each file is its midnight and its times from there (s, rising order). So
/// in a gap of all files it is the epoch at an edge of the gap.
pub(crate) fn snap<'a>(files: impl Iterator<Item = (Time, &'a [f64])>, at: Time) -> Option<Time> {
    files
        .filter_map(|(midnight, times)| nearest(times, at - midnight).map(|i| midnight + times[i]))
        .min_by(|&a, &b| {
            let (one, other) = ((a - at).abs(), (b - at).abs());
            one.total_cmp(&other).then((a - b).total_cmp(&0.0))
        })
}
