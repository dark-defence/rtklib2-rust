//! Tests of the one solution of a static run with hand-made solutions. The expected values
//! are worked out by hand from the rules of the documentation of `post`.

use alloc::vec;
use alloc::vec::Vec;

use crate::coord::EcefPosition;
use crate::post::one::{combined_start, one_solution};
use crate::spp::{Solution, SolutionStatus};
use crate::time::Time;

fn at(seconds: f64) -> Time {
    Time::from_gps_week(2300, seconds).expect("a time")
}

/// A solution whose first axis says which one it is.
fn solution(seconds: f64, x: f64, status: SolutionStatus) -> Solution {
    Solution {
        time: at(seconds),
        position: EcefPosition::from_raw([x, 0.0, 0.0]),
        covariance: [[1.0; 3]; 3],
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

/// The time and the number of the solution that is kept.
fn kept(solutions: Vec<Solution>, start: Option<f64>) -> Vec<(Time, f64)> {
    one_solution(solutions, start.map(at))
        .iter()
        .map(|solution| (solution.time, solution.position.into_array()[0]))
        .collect()
}

use SolutionStatus::{Dgps, Fix, Float, Sbas, Single};

#[test]
fn an_equal_or_better_status_replaces_and_a_worse_one_does_not() {
    let order = [Single, Dgps, Sbas, Float, Fix];
    for (rank, &worse) in order.iter().enumerate() {
        for &better in &order[rank..] {
            let run = vec![solution(10.0, 1.0, worse), solution(20.0, 2.0, better)];
            assert_eq!(
                kept(run, Some(0.0)),
                [(at(0.0), 2.0)],
                "{worse:?} {better:?}"
            );
        }
        for &better in &order[rank + 1..] {
            let run = vec![solution(10.0, 1.0, better), solution(20.0, 2.0, worse)];
            assert_eq!(
                kept(run, Some(0.0)),
                [(at(0.0), 1.0)],
                "{worse:?} {better:?}"
            );
        }
    }
}

#[test]
fn a_run_back_in_time_takes_the_time_of_the_last_replacement() {
    let run = vec![solution(30.0, 1.0, Float), solution(20.0, 2.0, Float)];
    assert_eq!(kept(run, Some(30.0)), [(at(20.0), 2.0)]);
    let worse = vec![solution(30.0, 1.0, Float), solution(20.0, 2.0, Single)];
    assert_eq!(kept(worse, Some(30.0)), [(at(30.0), 1.0)]);
    let later = vec![solution(30.0, 1.0, Float), solution(20.0, 2.0, Fix)];
    assert_eq!(kept(later, Some(40.0)), [(at(20.0), 2.0)]);
}

#[test]
fn without_a_start_the_time_is_that_of_the_solutions_and_no_solution_gives_none() {
    let run = vec![solution(10.0, 1.0, Float), solution(20.0, 2.0, Float)];
    assert_eq!(kept(run, None), [(at(10.0), 2.0)]);
    assert_eq!(kept(Vec::new(), Some(0.0)), []);
}

#[test]
fn a_combined_run_starts_at_the_first_epoch_in_time_order() {
    let epoch = |index, seconds| Some((index, at(seconds)));
    let start = |forward, backward, solved| combined_start(forward, backward, solved);
    // Both passes: the middle. One pass, or an earlier epoch in one pass: that time.
    assert_eq!(
        start(epoch(0, 10.0), epoch(0, 11.0), Some(2)),
        Some(at(10.5))
    );
    assert_eq!(
        start(epoch(0, 10.0), epoch(1, 41.0), Some(2)),
        Some(at(10.0))
    );
    assert_eq!(
        start(epoch(1, 40.0), epoch(0, 11.0), Some(2)),
        Some(at(11.0))
    );
    assert_eq!(start(epoch(0, 10.0), None, Some(2)), Some(at(10.0)));
    assert_eq!(start(None, epoch(0, 11.0), None), Some(at(11.0)));
    assert_eq!(start(None, None, None), None);
    // The combined list has a solution of the epoch: its time counts.
    assert_eq!(start(epoch(0, 10.0), epoch(0, 11.0), Some(0)), None);
}
