// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The positions at time marks (the rules are in the documentation of [`crate::post`]).

use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::coord::EcefPosition;
use crate::obs::TimeMark;
use crate::spp::{Solution, Velocity};
use crate::time::Time;

/// The result of one [`TimeMark`] of a run.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct MarkSolution {
    /// Time of the mark in GPST.
    pub time: Time,
    /// The position at the time of the mark, or `None` when the run has none for it.
    pub solution: Option<Solution>,
}

/// One result for each mark whose epoch the run `observed`.
///
/// `solutions` are in the order of the run, and `epochs` holds the index of the rover epoch
/// of each of them: rising, or falling when the run is `backward`. `length` is the number of
/// rover epochs.
pub(super) fn solve_marks(
    marks: &[TimeMark],
    length: usize,
    solutions: &[Solution],
    epochs: &[usize],
    backward: bool,
    observed: impl Fn(usize) -> bool,
) -> Vec<MarkSolution> {
    let mut places: Vec<(usize, Time)> = marks
        .iter()
        .map(|mark| (mark.epoch.min(length), mark.time))
        .filter(|(place, _)| observed(*place))
        .collect();
    // The sort is stable: marks of one place keep their order.
    if backward {
        places.sort_by_key(|(place, _)| Reverse(*place));
    } else {
        places.sort_by_key(|(place, _)| *place);
    }
    places
        .into_iter()
        .map(|(place, time)| {
            let index = epochs.partition_point(|&epoch| {
                if backward {
                    epoch > place
                } else {
                    epoch < place
                }
            });
            let solution = match (index.checked_sub(1), epochs.get(index)) {
                (Some(before), Some(&epoch)) if epoch == place => {
                    on_line(&solutions[before], &solutions[index], time)
                }
                _ => None,
            };
            MarkSolution { time, solution }
        })
        .collect()
}

/// The solution at `time` on the straight line through two solutions, also outside them.
/// `None` when the two have the same time. The status is the worse one, the number of
/// satellites and the ratio are the smaller ones, and every other value is that of
/// `before`.
fn on_line(before: &Solution, after: &Solution, time: Time) -> Option<Solution> {
    let span = after.time - before.time;
    if span == 0.0 {
        return None;
    }
    let part = (time - before.time) / span;
    let between = |first: [f64; 3], second: [f64; 3]| -> [f64; 3] {
        core::array::from_fn(|k| first[k] + part * (second[k] - first[k]))
    };
    let mut solution = before.clone();
    solution.time = time;
    solution.position = EcefPosition::from_raw(between(
        before.position.into_array(),
        after.position.into_array(),
    ));
    solution.velocity = before
        .velocity
        .zip(after.velocity)
        .map(|(first, second)| Velocity {
            ecef: between(first.ecef, second.ecef),
            ..first
        });
    if after.status.q() > before.status.q() {
        solution.status = after.status;
    }
    solution.satellites = before.satellites.min(after.satellites);
    solution.ratio = before.ratio.zip(after.ratio).map(|(a, b)| a.min(b));
    Some(solution)
}
