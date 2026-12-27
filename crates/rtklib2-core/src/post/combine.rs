// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The combination of a forward and a backward pass (the rules are in the documentation of
//! [`crate::post`]).

use alloc::vec::Vec;

use super::DTTOL;
use crate::coord::EcefPosition;
use crate::geometry::invert_finite;
use crate::spp::{Solution, SolutionStatus, Velocity};

/// Largest difference of two fixed positions on one axis, squared, as a multiple of the sum
/// of their variances: 4 standard deviations (RTKLIB-EX value).
const FIX_CHECK_VARIANCES: f64 = 16.0;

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
/// * Same status: the position and its covariance are the mean weighted by the inverses of
///   the two covariances. The time is the middle of the two times. All other values are
///   those of the forward solution, but see [`CombineOptions`].
/// * Same status and a covariance that has no inverse (also a velocity that one side does
///   not have, when [`CombineOptions::velocity`] is on): the whole forward solution.
///   KD-PP3: RTKLIB-EX writes no line for an epoch with such a covariance. For a missing
///   velocity it takes velocity 0 with the velocity covariance of an earlier epoch. In the
///   mode `fixed` with dynamics the velocity covariance is zero, so RTKLIB-EX writes no
///   solution line in a combined run.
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
    merge(forward, backward, options, |solution, _| {
        combined.push(solution)
    });
    combined
}

/// The pass and the index in its list of a combined solution. A pair of both passes counts
/// as one of the forward pass.
pub(super) enum Origin {
    Forward(usize),
    Backward(usize),
}

/// The walk of [`combine`] over both lists: gives `emit` each solution and its origin.
pub(super) fn merge(
    forward: &[Solution],
    backward: &[Solution],
    options: &CombineOptions,
    mut emit: impl FnMut(Solution, Origin),
) {
    let (mut i, mut j) = (0, 0);
    while let (Some(first), Some(second)) = (forward.get(i), backward.get(j)) {
        let difference = first.time - second.time;
        if difference < -DTTOL {
            emit(first.clone(), Origin::Forward(i));
            i += 1;
        } else if difference > DTTOL {
            emit(second.clone(), Origin::Backward(j));
            j += 1;
        } else {
            emit(pair(first, second, options), Origin::Forward(i));
            i += 1;
            j += 1;
        }
    }
    for (index, solution) in forward.iter().enumerate().skip(i) {
        emit(solution.clone(), Origin::Forward(index));
    }
    for (index, solution) in backward.iter().enumerate().skip(j) {
        emit(solution.clone(), Origin::Backward(index));
    }
}

/// The place of a status in the choice between two passes: the lower number is the better.
pub(super) fn rank(status: SolutionStatus) -> u8 {
    match status {
        SolutionStatus::Ppp => SolutionStatus::Fix.q(),
        other => other.q(),
    }
}

/// One solution of two solutions of the same epoch.
fn pair(forward: &Solution, backward: &Solution, options: &CombineOptions) -> Solution {
    let (first, second) = (rank(forward.status), rank(backward.status));
    if first < second {
        forward.clone()
    } else if first > second {
        backward.clone()
    } else {
        mean(forward, backward, options).unwrap_or_else(|| forward.clone())
    }
}

/// The weighted mean of two solutions of the same status, or `None` when a covariance has
/// no inverse.
fn mean(forward: &Solution, backward: &Solution, options: &CombineOptions) -> Option<Solution> {
    let mut solution = forward.clone();
    solution.time = forward.time + (backward.time - forward.time) / 2.0;
    let position = (forward.position.into_array(), &forward.covariance);
    let other = (backward.position.into_array(), &backward.covariance);
    if options.check_fixed && forward.status == SolutionStatus::Fix && !agree(position, other) {
        solution.status = SolutionStatus::Float;
    }
    let (value, covariance) = weighted_mean(position, other)?;
    solution.position = EcefPosition::from_raw(value);
    solution.covariance = covariance;
    if options.velocity {
        let (first, second) = (forward.velocity?, backward.velocity?);
        let (ecef, covariance) = weighted_mean(
            (first.ecef, &first.covariance),
            (second.ecef, &second.covariance),
        )?;
        solution.velocity = Some(Velocity {
            ecef,
            covariance,
            clock_drift: first.clock_drift,
        });
    }
    Some(solution)
}

/// Three values with their covariance.
type Estimate<'a> = ([f64; 3], &'a [[f64; 3]; 3]);

/// Whether two positions differ on each axis by not more than 4 standard deviations.
fn agree(first: Estimate<'_>, second: Estimate<'_>) -> bool {
    (0..3).all(|k| {
        let difference = first.0[k] - second.0[k];
        difference * difference <= FIX_CHECK_VARIANCES * (first.1[k][k] + second.1[k][k])
    })
}

/// The covariance as a matrix of rows, symmetric, from its lower triangle. RTKLIB-EX keeps
/// these six values only.
fn symmetric(covariance: &[[f64; 3]; 3]) -> [f64; 9] {
    core::array::from_fn(|i| {
        let (row, column) = (i / 3, i % 3);
        covariance[row.max(column)][row.min(column)]
    })
}

/// The product of a 3 by 3 matrix of rows and a vector.
fn product(matrix: &[f64], vector: [f64; 3]) -> [f64; 3] {
    core::array::from_fn(|row| (0..3).fold(0.0, |sum, k| sum + matrix[row * 3 + k] * vector[k]))
}

/// `P (inv(Pf) xf + inv(Pb) xb)` and `P = inv(inv(Pf) + inv(Pb))`, with the order of the
/// operations of RTKLIB-EX. `None` when a matrix has no finite inverse.
fn weighted_mean(first: Estimate<'_>, second: Estimate<'_>) -> Option<([f64; 3], [[f64; 3]; 3])> {
    let first_weight = invert_finite(3, &symmetric(first.1))?;
    let second_weight = invert_finite(3, &symmetric(second.1))?;
    let sum: Vec<f64> = first_weight
        .iter()
        .zip(&second_weight)
        .map(|(a, b)| a + b)
        .collect();
    let inverse = invert_finite(3, &sum)?;
    let mut weighted = product(&first_weight, first.0);
    for (value, more) in weighted.iter_mut().zip(product(&second_weight, second.0)) {
        *value += more;
    }
    let covariance = core::array::from_fn(|row| {
        core::array::from_fn(|column| inverse[row.max(column) * 3 + row.min(column)])
    });
    Some((product(&inverse, weighted), covariance))
}
