// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The one solution of a static run (the rules are in the documentation of [`crate::post`]).

use alloc::vec::Vec;

use super::combine::rank;
use crate::spp::Solution;
use crate::time::Time;

/// The solution that is kept of `solutions`, which are in the order of the run. `start` is
/// the time of the first epoch that went on to the relative step; `None` leaves the time to
/// the solutions.
pub(super) fn one_solution(solutions: Vec<Solution>, start: Option<Time>) -> Vec<Solution> {
    let mut time = start;
    let mut kept: Option<Solution> = None;
    for solution in solutions {
        if kept
            .as_ref()
            .is_none_or(|kept| rank(solution.status) <= rank(kept.status))
        {
            if time.is_none_or(|time| solution.time < time) {
                time = Some(solution.time);
            }
            kept = Some(solution);
        }
    }
    if let (Some(kept), Some(time)) = (&mut kept, time) {
        kept.time = time;
    }
    kept.into_iter().collect()
}

/// The `start` of [`one_solution`] for a combined run: the time of the first epoch, in time
/// order, that the forward pass (`forward`) or the backward pass (`backward`) took to the
/// relative step; with both, the middle of the two times. `None` when the combined list has
/// a solution of that epoch (`solved` is the epoch of its first solution): the time is then
/// that of the solution.
pub(super) fn combined_start(
    forward: Option<(usize, Time)>,
    backward: Option<(usize, Time)>,
    solved: Option<usize>,
) -> Option<Time> {
    let (index, time) = match (forward, backward) {
        (Some((first, forward)), Some((second, backward))) if first == second => {
            (first, forward + (backward - forward) / 2.0)
        }
        (Some(first), Some(second)) if first.0 < second.0 => first,
        (Some(_), Some(second)) => second,
        (first, second) => first.or(second)?,
    };
    (solved != Some(index)).then_some(time)
}
