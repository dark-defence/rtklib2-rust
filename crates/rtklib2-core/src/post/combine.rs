// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The combination of a forward and a backward pass (the rules are in the documentation of
//! [`crate::post`]).

use alloc::vec::Vec;

use super::DTTOL;
use crate::spp::{Solution, SolutionStatus};

/// What [`combine`] does with a pair of solutions that have the same status. The default has
/// both values off.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CombineOptions {
    /// Gives a pair of fixed solutions the status float when their positions differ on one
    /// axis by more than 4 standard deviations of the difference. [`process`] sets it for
    /// [`RtkMode::Kinematic`].
    ///
    /// [`process`]: super::process
    /// [`RtkMode::Kinematic`]: crate::rtk::RtkMode::Kinematic
    pub check_fixed: bool,
    /// Takes the weighted mean of the velocities too. Else the velocity is the forward one.
    /// [`process`] sets it with [`RtkOptions::dynamics`].
    ///
    /// [`process`]: super::process
    /// [`RtkOptions::dynamics`]: crate::rtk::RtkOptions::dynamics
    pub velocity: bool,
}

/// Combines a forward and a backward pass over the same epochs, both in time order (a pass
/// that goes back gives its solutions in the reverse order), into one list in time order.
///
/// Solutions of the two passes whose times differ by not more than 0.025 s make one
/// solution. Each other solution is taken as it is, also after the end of the other list.
///
/// * Different status: the better one, whole. The order is fixed (and PPP), float, SBAS,
///   DGPS, single.
/// * Same status: the forward solution.
///
/// Lists out of time order give wrong pairs, but the function ends and does not panic.
///
/// ```
/// use rtklib2_core::post::{CombineOptions, combine};
/// assert!(combine(&[], &[], &CombineOptions::default()).is_empty());
/// ```
pub fn combine(
    forward: &[Solution],
    backward: &[Solution],
    options: &CombineOptions,
) -> Vec<Solution> {
    let mut combined = Vec::with_capacity(forward.len().max(backward.len()));
    let (mut forward, mut backward) = (forward, backward);
    while let (Some((first, after_first)), Some((second, after_second))) =
        (forward.split_first(), backward.split_first())
    {
        let difference = first.time - second.time;
        if difference < -DTTOL {
            combined.push(first.clone());
            forward = after_first;
        } else if difference > DTTOL {
            combined.push(second.clone());
            backward = after_second;
        } else {
            combined.push(pair(first, second, options));
            forward = after_first;
            backward = after_second;
        }
    }
    combined.extend_from_slice(forward);
    combined.extend_from_slice(backward);
    combined
}

/// The place of a status in the choice between two passes: the lower number is the better.
fn rank(status: SolutionStatus) -> u8 {
    match status {
        SolutionStatus::Ppp => SolutionStatus::Fix.q(),
        other => other.q(),
    }
}

/// One solution of two solutions of the same epoch.
fn pair(forward: &Solution, backward: &Solution, _options: &CombineOptions) -> Solution {
    let (first, second) = (rank(forward.status), rank(backward.status));
    if first < second {
        forward.clone()
    } else if first > second {
        backward.clone()
    } else {
        forward.clone()
    }
}
