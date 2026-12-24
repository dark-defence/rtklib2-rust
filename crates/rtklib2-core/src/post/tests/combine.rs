//! Tests of [`combine`] with hand-made solutions. The expected values are worked out by hand
//! from the rules of the documentation of `combine`; each case says how.

use alloc::vec::Vec;

use crate::coord::EcefPosition;
use crate::post::{CombineOptions, combine};
use crate::spp::{Solution, SolutionStatus};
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

#[test]
fn the_better_status_wins_whole() {
    use SolutionStatus::{Dgps, Fix, Float, Sbas, Single};
    let order = [Fix, Float, Sbas, Dgps, Single];
    for (place, &better) in order.iter().enumerate() {
        for &worse in &order[place + 1..] {
            let good = solution(0.01, 7.0, 4.0, better);
            let bad = solution(0.0, 1.0, 1.0, worse);
            assert_eq!(one(good.clone(), bad.clone(), &PLAIN), good);
            assert_eq!(one(bad, good.clone(), &PLAIN), good);
        }
    }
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
