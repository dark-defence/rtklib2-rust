//! Tests of the positions at time marks with hand-made solutions. The expected values are
//! worked out by hand from the rules of the documentation of `post`.

use alloc::vec::Vec;

use crate::coord::EcefPosition;
use crate::obs::TimeMark;
use crate::post::marks::{MarkSolution, solve_marks};
use crate::spp::{Solution, SolutionStatus, Velocity};
use crate::time::Time;

/// Accepted rounding of a value worked out by hand.
const ROUNDING: f64 = 1e-9;

fn at(seconds: f64) -> Time {
    Time::from_gps_week(2300, seconds).expect("a time")
}

fn solution(seconds: f64, x: f64) -> Solution {
    Solution {
        time: at(seconds),
        position: EcefPosition::from_raw([x, 0.0, 0.0]),
        covariance: [[1.0; 3]; 3],
        clock_bias: 0.0,
        time_offsets: Vec::new(),
        status: SolutionStatus::Float,
        satellites: 5,
        age: None,
        ratio: None,
        raim_excluded: None,
        velocity: None,
    }
}

/// Solutions of the epochs 0, 1 and 3 of 4 epochs: epoch 2 has none. The positions are not
/// on one line, so another pair of solutions gives another value.
fn solved() -> Vec<Solution> {
    Vec::from([
        solution(0.0, 0.0),
        solution(10.0, 100.0),
        solution(30.0, 500.0),
    ])
}

const EPOCHS: [usize; 3] = [0, 1, 3];

fn marks(places: &[(usize, f64)]) -> Vec<TimeMark> {
    places
        .iter()
        .map(|&(epoch, seconds)| TimeMark {
            time: at(seconds),
            epoch,
        })
        .collect()
}

/// The time of week of each result and the first axis of its position.
fn values(results: &[MarkSolution]) -> Vec<(f64, Option<f64>)> {
    results
        .iter()
        .map(|result| {
            let x = result.solution.as_ref().map(|s| s.position.into_array()[0]);
            (result.time.to_gps_week().1, x)
        })
        .collect()
}

fn assert_values(results: &[MarkSolution], expected: &[(f64, Option<f64>)]) {
    let found = values(results);
    assert_eq!(found.len(), expected.len(), "{found:?}");
    for ((time, x), (want_time, want_x)) in found.iter().zip(expected) {
        assert!((time - want_time).abs() < ROUNDING, "{found:?}");
        match (x, want_x) {
            (Some(x), Some(want)) => assert!((x - want).abs() < ROUNDING, "{found:?}"),
            _ => assert_eq!(x, want_x, "{found:?}"),
        }
    }
}

/// Order by place, marks of one place as they were; a mark behind the last epoch last, also
/// with a place above the number of epochs. A mark at epoch 3 takes the solutions of the
/// epochs 1 and 3, as epoch 2 has none.
#[test]
fn a_forward_run_takes_the_solution_before_in_the_order_of_the_run() {
    let marks = marks(&[
        (3, 25.0),
        (1, 4.0),
        (0, 1.0),
        (9, 41.0),
        (1, 12.0),
        (2, 15.0),
    ]);
    let results = solve_marks(&marks, 4, &solved(), &EPOCHS, false, |_| true);
    assert_values(
        &results,
        &[
            (1.0, None),
            (4.0, Some(40.0)),
            (12.0, Some(120.0)),
            (15.0, None),
            (25.0, Some(400.0)),
            (41.0, None),
        ],
    );
}

/// A backward run goes from epoch 3 to epoch 0, so the solution before epoch 1 is that of
/// epoch 3. The mark at 4 s lies outside the two times of its line.
#[test]
fn a_backward_run_takes_the_later_epoch_and_falling_places() {
    let mut solutions = solved();
    solutions.reverse();
    let marks = marks(&[(1, 4.0), (4, 41.0), (3, 25.0), (1, 12.0)]);
    let results = solve_marks(&marks, 4, &solutions, &[3, 1, 0], true, |_| true);
    assert_values(
        &results,
        &[
            (41.0, None),
            (25.0, None),
            (4.0, Some(-20.0)),
            (12.0, Some(140.0)),
        ],
    );
}

#[test]
fn a_mark_that_the_run_did_not_observe_gives_no_result() {
    let marks = marks(&[(1, 4.0), (3, 25.0)]);
    let results = solve_marks(&marks, 4, &solved(), &EPOCHS, false, |place| place < 3);
    assert_values(&results, &[(4.0, Some(40.0))]);
}

/// The status is the worse one in both orders, the number of satellites and the ratio are
/// the smaller ones, the velocity is on the line, and the rest is from the solution before.
#[test]
fn the_values_of_a_mark_come_from_both_solutions() {
    let velocity = |x| Velocity {
        ecef: [x, 0.0, 0.0],
        covariance: [[x; 3]; 3],
        clock_drift: None,
    };
    let mut before = solution(0.0, 0.0);
    (before.status, before.satellites, before.ratio) = (SolutionStatus::Fix, 8, Some(3.0));
    (before.age, before.velocity) = (Some(1.0), Some(velocity(1.0)));
    let mut after = solution(10.0, 100.0);
    (after.status, after.satellites, after.ratio) = (SolutionStatus::Single, 6, Some(5.0));
    (after.age, after.velocity) = (Some(2.0), Some(velocity(3.0)));
    after.covariance = [[9.0; 3]; 3];
    let mark = marks(&[(1, 5.0)]);
    let result = |first: &Solution, second: &Solution| {
        let solutions = [first.clone(), second.clone()];
        let mut results = solve_marks(&mark, 2, &solutions, &[0, 1], false, |_| true);
        results.remove(0).solution
    };
    let found = result(&before, &after).expect("a position");
    let mut expected = before.clone();
    expected.time = at(5.0);
    expected.position = EcefPosition::from_raw([50.0, 0.0, 0.0]);
    expected.status = SolutionStatus::Single;
    expected.satellites = 6;
    expected.velocity = Some(Velocity {
        ecef: [2.0, 0.0, 0.0],
        ..velocity(1.0)
    });
    assert_eq!(found, expected);

    (before.status, after.status) = (SolutionStatus::Single, SolutionStatus::Fix);
    (after.ratio, after.velocity) = (None, None);
    let found = result(&before, &after).expect("a position");
    assert_eq!(found.status, SolutionStatus::Single);
    assert_eq!((found.ratio, found.velocity), (None, None));

    after.time = before.time;
    assert_eq!(result(&before, &after), None);
}
