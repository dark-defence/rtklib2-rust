//! Tests of [`combine`] with hand-made solutions. The expected values are worked out by hand
//! from the rules of the documentation of `combine`; each case says how.

use alloc::vec::Vec;

use crate::coord::EcefPosition;
use crate::post::{CombineOptions, combine};
use crate::spp::{Solution, SolutionStatus, Velocity};
use crate::time::Time;

/// Accepted rounding of a value worked out by hand.
const ROUNDING: f64 = 1e-9;

const PLAIN: CombineOptions = CombineOptions {
    check_fixed: false,
    velocity: false,
};

fn diagonal(variance: f64) -> [[f64; 3]; 3] {
    core::array::from_fn(|r| core::array::from_fn(|c| if r == c { variance } else { 0.0 }))
}

/// A solution at `seconds` of the week with `x` on the first axis and the same variance on
/// each axis.
fn solution(seconds: f64, x: f64, variance: f64, status: SolutionStatus) -> Solution {
    Solution {
        time: Time::from_gps_week(2300, seconds).expect("a time"),
        position: EcefPosition::from_raw([x, 0.0, 0.0]),
        covariance: diagonal(variance),
        clock_bias: 0.0,
        time_offsets: Vec::new(),
        status,
        satellites: 5,
        age: None,
        ratio: None,
        raim_excluded: None,
        velocity: None,
    }
}

fn float(seconds: f64, x: f64, variance: f64) -> Solution {
    solution(seconds, x, variance, SolutionStatus::Float)
}

fn one(forward: Solution, backward: Solution, options: &CombineOptions) -> Solution {
    let mut combined = combine(&[forward], &[backward], options);
    assert_eq!(combined.len(), 1);
    combined.remove(0)
}

#[track_caller]
fn near(value: &[f64], expected: &[f64]) {
    assert_eq!(value.len(), expected.len());
    for (value, expected) in value.iter().zip(expected) {
        assert!(
            (value - expected).abs() <= ROUNDING,
            "{value} for {expected}"
        );
    }
}

fn seconds(solutions: &[Solution]) -> Vec<f64> {
    solutions.iter().map(|s| s.time.to_gps_week().1).collect()
}

/// Variances 1 and 3 give the weights 1 and 1/3: the mean of 0 and 4 m is 1 m, its
/// variance 0.75. The time is the middle; the other values are the forward ones.
#[test]
fn the_mean_is_weighted_by_the_inverse_covariances() {
    let mut backward = float(30.01, 4.0, 3.0);
    backward.satellites = 9;
    let result = one(float(30.0, 0.0, 1.0), backward, &PLAIN);
    near(&result.position.into_array(), &[1.0, 0.0, 0.0]);
    near(&result.covariance.concat(), &diagonal(0.75).concat());
    near(&seconds(core::slice::from_ref(&result)), &[30.005]);
    assert_eq!(
        (result.satellites, result.status),
        (5, SolutionStatus::Float)
    );
}

/// `Pf` has 2 on the diagonal and 1 elsewhere, `Pb` is the unit matrix. Then
/// `P = inv(inv(Pf) + I)` has 0.6 on the diagonal and 0.1 elsewhere, and with
/// `xf = (4, 0, 0)` and `xb = (0, 0, 5)`: `inv(Pf) xf = (3, -1, -1)`, `x = P (3, -1, 4)`.
#[test]
fn the_mean_uses_the_whole_covariance() {
    let mut forward = float(0.0, 4.0, 2.0);
    forward.covariance = [[2.0, 1.0, 1.0], [1.0, 2.0, 1.0], [1.0, 1.0, 2.0]];
    let mut backward = float(0.0, 0.0, 1.0);
    backward.position = EcefPosition::from_raw([0.0, 0.0, 5.0]);
    let result = one(forward, backward, &PLAIN);
    near(&result.position.into_array(), &[2.1, 0.1, 2.6]);
    let expected = [[0.6, 0.1, 0.1], [0.1, 0.6, 0.1], [0.1, 0.1, 0.6]];
    near(&result.covariance.concat(), &expected.concat());
}

/// Variances of 0.0001 give 4 deviations of the difference of 4 * sqrt(0.0002) = 0.056569 m.
#[test]
fn fixed_positions_more_than_four_deviations_apart_give_float() {
    let check = CombineOptions {
        check_fixed: true,
        ..PLAIN
    };
    let fix = |x| solution(0.0, x, 0.0001, SolutionStatus::Fix);
    for (difference, status) in [
        (0.0565, SolutionStatus::Fix),
        (0.0567, SolutionStatus::Float),
        (-0.0567, SolutionStatus::Float),
    ] {
        let result = one(fix(difference), fix(0.0), &check);
        assert_eq!(result.status, status, "{difference}");
        near(&result.position.into_array(), &[difference / 2.0, 0.0, 0.0]);
        let unchecked = one(fix(difference), fix(0.0), &PLAIN);
        assert_eq!(unchecked.status, SolutionStatus::Fix);
    }
    // Each axis counts, also the last one.
    let mut far = fix(0.0);
    far.position = EcefPosition::from_raw([0.0, 0.0, 0.0567]);
    assert_eq!(one(fix(0.0), far, &check).status, SolutionStatus::Float);
}

#[test]
fn the_better_status_wins_whole() {
    use SolutionStatus::{Dgps, Fix, Float, Ppp, Sbas, Single};
    let order = [Fix, Float, Sbas, Dgps, Single];
    for (place, &better) in order.iter().enumerate() {
        for &worse in &order[place + 1..] {
            let good = solution(0.01, 7.0, 4.0, better);
            let bad = solution(0.0, 1.0, 1.0, worse);
            assert_eq!(one(good.clone(), bad.clone(), &PLAIN), good);
            assert_eq!(one(bad, good.clone(), &PLAIN), good);
        }
    }
    // PPP has the rank of a fixed solution: the two make a mean.
    let ppp = solution(0.0, 4.0, 1.0, Ppp);
    let fix = solution(0.0, 0.0, 1.0, Fix);
    near(
        &one(ppp, fix, &PLAIN).position.into_array(),
        &[2.0, 0.0, 0.0],
    );
}

#[test]
fn a_covariance_without_inverse_gives_the_forward_solution() {
    for variances in [(0.0, 0.0), (0.0, 1.0), (1.0, 0.0)] {
        let forward = float(30.0, 0.0, variances.0);
        let backward = float(30.01, 4.0, variances.1);
        assert_eq!(one(forward.clone(), backward, &PLAIN), forward);
    }
}

fn moving(mut solution: Solution, x: f64, variance: f64) -> Solution {
    solution.velocity = Some(Velocity {
        ecef: [x, 0.0, 0.0],
        covariance: diagonal(variance),
        clock_drift: None,
    });
    solution
}

/// The velocity has its own weights: variances 1 and 3 for 0 and 4 m/s give 1 m/s, while the
/// position weights are the other way round.
#[test]
fn the_velocity_mean_is_an_option() {
    let forward = moving(float(0.0, 0.0, 3.0), 0.0, 1.0);
    let backward = moving(float(0.0, 4.0, 1.0), 4.0, 3.0);
    let with = CombineOptions {
        velocity: true,
        ..PLAIN
    };
    let result = one(forward.clone(), backward.clone(), &with);
    let velocity = result.velocity.expect("a velocity");
    near(&velocity.ecef, &[1.0, 0.0, 0.0]);
    near(&velocity.covariance.concat(), &diagonal(0.75).concat());
    near(&result.position.into_array(), &[3.0, 0.0, 0.0]);
    let without = one(forward.clone(), backward, &PLAIN);
    assert_eq!(without.velocity, forward.velocity);
    // No velocity on one side: there is no inverse, the forward solution stays.
    let still = float(0.0, 4.0, 1.0);
    assert_eq!(one(forward.clone(), still, &with), forward);
}

/// Epochs pair up to 0.025 s; an epoch of one list only stays, also after the other list.
#[test]
fn each_epoch_of_either_list_is_in_the_result() {
    let list =
        |times: &[f64]| -> Vec<Solution> { times.iter().map(|&s| float(s, 0.0, 1.0)).collect() };
    let forward = list(&[0.0, 30.0, 60.0, 120.0]);
    let backward = list(&[30.02, 90.0, 120.03, 150.0, 180.0]);
    let result = combine(&forward, &backward, &PLAIN);
    near(
        &seconds(&result),
        &[0.0, 30.01, 60.0, 90.0, 120.0, 120.03, 150.0, 180.0],
    );
    let result = combine(&backward, &forward, &PLAIN);
    assert_eq!(result.len(), 8);
    assert_eq!(combine(&forward, &[], &PLAIN), forward);
    assert_eq!(combine(&[], &backward, &PLAIN), backward);
}
