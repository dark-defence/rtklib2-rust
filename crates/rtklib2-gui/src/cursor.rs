//! The moment that the user points at in a time plot, and the epoch of each layer that is
//! of that moment. A layer is a list of epochs: a solution file or a track. The moment is
//! always the time of an epoch. It has no drawing code.

use std::cmp::Ordering;

use rtklib2_core::time::Time;

use crate::compare;
use crate::series::difference::LONGEST_APART_S;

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

/// Tracks whose newest epochs are at most this far apart end at one moment, in s. The
/// value is not tested with users.
const NEWEST_APART_S: f64 = 3.0;

/// The epochs of one layer. In a layer whose times are not in rising order, or lack, a
/// search may miss an epoch; an epoch that it returns is at the time returned with it.
pub(crate) trait Epochs {
    /// The epoch nearest to `at`, the earlier one of two at one distance.
    fn nearest(&self, at: Time) -> Option<Near>;

    /// The first and the last time.
    fn span(&self) -> Option<[Time; 2]>;

    /// The usual time between two epochs, in s; `None` for one epoch.
    fn step_s(&self) -> Option<f64>;

    /// The time of the first epoch after `at`, or of the last one before it.
    fn beside(&self, at: Time, forward: bool) -> Option<Time>;
}

/// An epoch of a layer: its index and its time.
pub(crate) struct Near {
    pub(crate) index: usize,
    pub(crate) time: Time,
}

/// A moment and the epoch of each layer that is of it. `epochs` has one entry for each
/// layer, in the given order: the index of the epoch, or `None` for no epoch.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the plots have their own copy of the rule")
)]
pub(crate) struct Moment {
    pub(crate) time: Time,
    pub(crate) epochs: Vec<Option<usize>>,
}

/// The layer of a file: its midnight, its times from there (s, rising order) and its
/// usual step.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the plots have their own copy of the rule")
)]
pub(crate) struct FileEpochs<'a> {
    pub(crate) midnight: Time,
    pub(crate) times: &'a [f64],
    pub(crate) step_s: Option<f64>,
}

impl Epochs for FileEpochs<'_> {
    fn nearest(&self, at: Time) -> Option<Near> {
        let index = nearest(self.times, at - self.midnight)?;
        let time = self.midnight + self.times[index];
        Some(Near { index, time })
    }

    fn span(&self) -> Option<[Time; 2]> {
        let (first, last) = (self.times.first()?, self.times.last()?);
        Some([self.midnight + *first, self.midnight + *last])
    }

    fn step_s(&self) -> Option<f64> {
        self.step_s
    }

    fn beside(&self, at: Time, forward: bool) -> Option<Time> {
        let at = at - self.midnight;
        let slack = same_time_s();
        let index = if forward {
            self.times.partition_point(|&t| t - at <= slack)
        } else {
            self.times
                .partition_point(|&t| t - at < -slack)
                .checked_sub(1)?
        };
        self.times.get(index).map(|&t| self.midnight + t)
    }
}

/// Two times that are at most this far apart are one time, in s.
fn same_time_s() -> f64 {
    compare::longest_apart(None, None, 0.0)
}

fn in_time(a: &Time, b: &Time) -> Ordering {
    (*a - *b).total_cmp(&0.0)
}

/// The moment `at` and the epoch of each layer that is of it; `None` when `at` is outside
/// the times of all layers. The owner of the moment is the first layer with an epoch at
/// `at`. A layer has the moment when its nearest epoch is at most half of the shorter
/// usual step of the layer and the owner away, and at most [`LONGEST_APART_S`]. Without an
/// owner the step of the layer alone counts.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the plots have their own copy of the rule")
)]
pub(crate) fn moment(layers: &[&dyn Epochs], at: Time) -> Option<Moment> {
    let slack = same_time_s();
    let inside = layers.iter().any(|layer| {
        layer
            .span()
            .is_some_and(|[first, last]| at - first >= -slack && at - last <= slack)
    });
    if !inside {
        return None;
    }
    let nearest: Vec<Option<(usize, f64)>> = layers
        .iter()
        .map(|layer| {
            let near = layer.nearest(at)?;
            Some((near.index, (near.time - at).abs()))
        })
        .collect();
    let owner = nearest
        .iter()
        .position(|found| found.is_some_and(|(_, apart)| apart <= slack));
    let owner_step = owner.map(|owner| layers[owner].step_s());
    let epochs = nearest
        .iter()
        .zip(layers)
        .map(|(found, layer)| {
            let step = layer.step_s();
            let other = owner_step.unwrap_or(step);
            let longest = compare::longest_apart(step, other, LONGEST_APART_S);
            found
                .filter(|&(_, apart)| apart <= longest)
                .map(|(index, _)| index)
        })
        .collect();
    Some(Moment { time: at, epochs })
}

/// The newest moment that the layers have in common: of the layers that end at most
/// [`NEWEST_APART_S`] before the latest end, the earliest end. `None` for no epoch.
#[cfg_attr(not(test), expect(dead_code, reason = "no view asks for it"))]
pub(crate) fn newest(layers: &[&dyn Epochs]) -> Option<Time> {
    let ends = || layers.iter().filter_map(|layer| Some(layer.span()?[1]));
    let latest = ends().max_by(in_time)?;
    let longest = compare::longest_apart(None, None, NEWEST_APART_S);
    ends()
        .filter(|&end| latest - end <= longest)
        .min_by(in_time)
}

/// The time of the next epoch after `at`, or of the last one before it: of the first layer
/// with an epoch at `at`, and when it has none there, of all layers.
#[cfg_attr(not(test), expect(dead_code, reason = "no view steps through epochs"))]
pub(crate) fn step(layers: &[&dyn Epochs], at: Time, forward: bool) -> Option<Time> {
    let slack = same_time_s();
    let owner = layers.iter().find(|layer| {
        let near = layer.nearest(at);
        near.is_some_and(|near| (near.time - at).abs() <= slack)
    });
    owner
        .and_then(|owner| owner.beside(at, forward))
        .or_else(|| {
            let all = layers.iter().filter_map(|layer| layer.beside(at, forward));
            if forward {
                all.min_by(in_time)
            } else {
                all.max_by(in_time)
            }
        })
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
