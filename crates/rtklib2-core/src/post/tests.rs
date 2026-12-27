//! Tests of the pairs and of the passes with hand-made epochs. The expected base epochs and
//! orders follow the rules of the module documentation of `post`. The values are chosen by
//! hand, so that a wrong tie, a wrong direction or a wrong tolerance gives another epoch.

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ops::ControlFlow;

use super::pairs::Pairing;
use super::*;
use crate::rtk::RtkMode;
use crate::time::Time;

fn at(seconds: f64) -> Time {
    Time::from_gps_week(2300, seconds).expect("a time")
}

fn epochs(seconds: &[f64]) -> Vec<ObsEpoch> {
    seconds
        .iter()
        .map(|&s| ObsEpoch {
            time: at(s),
            satellites: Vec::new(),
            code_selection: None,
        })
        .collect()
}

/// The time of week (s) of the base epoch of each rover time, in the order of `rover`.
fn pairs(base: &[f64], rover: &[f64], interpolate: bool, backward: bool) -> Vec<Option<f64>> {
    let base = epochs(base);
    let mut pairing = Pairing::new(&base, interpolate, backward);
    rover
        .iter()
        .map(|&s| {
            pairing
                .next_base(at(s))
                .map(|epoch| epoch.time.to_gps_week().1)
        })
        .collect()
}

const BASE: [f64; 3] = [0.0, 30.0, 60.0];

#[test]
fn closest_epoch_with_ties_in_both_directions() {
    let forward = pairs(&BASE, &[14.0, 15.0, 44.0, 45.0, 100.0], false, false);
    assert_eq!(
        forward,
        [0.0, 30.0, 30.0, 60.0, 60.0].map(Some),
        "a tie takes the later epoch"
    );
    let backward = pairs(&BASE, &[46.0, 45.0, 16.0, 15.0, -9.0], false, true);
    assert_eq!(
        backward,
        [60.0, 30.0, 30.0, 0.0, 0.0].map(Some),
        "a tie takes the earlier epoch"
    );
}

#[test]
fn the_search_does_not_go_back() {
    assert_eq!(pairs(&BASE, &[60.0, 0.0], false, false), [Some(60.0); 2]);
    assert_eq!(pairs(&BASE, &[0.0, 60.0], false, true), [Some(0.0); 2]);
}

#[test]
fn interpolation_takes_the_first_epoch_after_the_rover() {
    let forward = pairs(&BASE, &[10.0, 30.02, 30.03, 60.0, 61.0, 0.0], true, false);
    assert_eq!(
        forward,
        [Some(30.0), Some(30.0), Some(60.0), Some(60.0), None, None]
    );
    let backward = pairs(&BASE, &[50.0, 29.98, 29.97, 0.0, -1.0, 60.0], true, true);
    assert_eq!(
        backward,
        [Some(30.0), Some(30.0), Some(0.0), Some(0.0), None, None]
    );
}

#[test]
fn short_base_lists() {
    for interpolate in [false, true] {
        for backward in [false, true] {
            assert_eq!(pairs(&[], &[1.0, 2.0], interpolate, backward), [None, None]);
        }
    }
    assert_eq!(pairs(&[30.0], &[0.0, 90.0], false, false), [Some(30.0); 2]);
    assert_eq!(pairs(&[30.0], &[90.0, 0.0], false, true), [Some(30.0); 2]);
    assert_eq!(
        pairs(&[30.0], &[0.0, 90.0], true, false),
        [Some(30.0), None]
    );
    assert_eq!(pairs(&[30.0], &[90.0, 0.0], true, true), [Some(30.0), None]);
    // A base that ends before the rover: the last epoch, or none with interpolation.
    assert_eq!(pairs(&BASE, &[90.0], false, false), [Some(60.0)]);
    assert_eq!(pairs(&BASE, &[90.0], true, false), [None]);
}

/// What the observer of a run over `rover` and `base` sees: the pass and the index of each
/// call, and whether each call had a solution. `stop` is the call that gives `Break`.
fn observe(
    rover: &[f64],
    method: PostMethod,
    direction: Direction,
    stop: Option<usize>,
) -> (Vec<(PostPass, usize, bool)>, PostSolution) {
    let rover = epochs(rover);
    let base = epochs(&BASE);
    let navigation = Navigation::new(Vec::new(), None);
    let mut options = PostOptions::new(method);
    options.direction = direction;
    let input = PostInput::relative(
        &rover,
        &base,
        EcefPosition::from_raw([6_378_137.0, 0.0, 0.0]),
        &navigation,
    );
    let mut calls = Vec::new();
    let result = process(&input, &options, &mut |step| {
        calls.push((step.pass, step.index, step.solution.is_ok()));
        assert_eq!(
            step.rtk.is_some(),
            matches!(options.method, PostMethod::Relative(_))
        );
        if stop == Some(calls.len()) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .expect("options");
    (calls, result)
}

fn relative() -> PostMethod {
    PostMethod::Relative(Box::default())
}

const ROVER: [f64; 4] = [0.0, 30.0, 60.0, 90.0];

#[test]
fn the_observer_sees_each_epoch_once_in_the_order_of_the_pass() {
    for (direction, pass, order) in [
        (Direction::Forward, PostPass::Forward, [0, 1, 2, 3]),
        (Direction::Backward, PostPass::Backward, [3, 2, 1, 0]),
    ] {
        let (calls, result) = observe(&ROVER, relative(), direction, None);
        assert_eq!(calls, order.map(|index| (pass, index, false)));
        assert!(result.solutions.is_empty() && !result.stopped);
    }
}

/// The observer sees the base epoch of each pair, and none when the engine gets an epoch
/// without records or when the run is a single point one.
#[test]
fn the_observer_sees_the_base_epoch_of_each_pair() {
    let (rover, base) = (epochs(&[0.0, 30.0, 90.0]), epochs(&[0.0, 30.0]));
    let navigation = Navigation::new(Vec::new(), None);
    let position = EcefPosition::from_raw([6_378_137.0, 0.0, 0.0]);
    let input = PostInput::relative(&rover, &base, position, &navigation);
    let interpolate = RtkOptions {
        interpolate_base: true,
        ..RtkOptions::default()
    };
    for (options, expected) in [
        (
            PostOptions::relative(interpolate),
            [Some(0.0), Some(30.0), None],
        ),
        (PostOptions::single(SppOptions::default()), [None; 3]),
    ] {
        let mut seen = Vec::new();
        process(&input, &options, &mut |step| {
            seen.push(step.base.map(|epoch| epoch.time.to_gps_week().1));
            ControlFlow::Continue(())
        })
        .expect("options");
        assert_eq!(seen, expected);
    }
}

#[test]
fn a_break_stops_the_run() {
    let (calls, result) = observe(&ROVER, relative(), Direction::Backward, Some(2));
    assert_eq!(calls.len(), 2);
    assert!(result.stopped);
}

const COMBINED: [Direction; 2] = [Direction::Combined, Direction::CombinedKeepFilter];

#[test]
fn a_combined_run_shows_both_passes_to_the_observer() {
    let forward = [0, 1, 2, 3].map(|i| (PostPass::Forward, i, false));
    let backward = [3, 2, 1, 0].map(|i| (PostPass::Backward, i, false));
    for direction in COMBINED {
        let (calls, result) = observe(&ROVER, relative(), direction, None);
        assert_eq!(calls, [forward, backward].concat());
        assert!(result.solutions.is_empty() && !result.stopped);
    }
}

/// A stop in either pass ends the run: no call after it, and no solution.
#[test]
fn a_break_stops_a_combined_run() {
    for direction in COMBINED {
        for stop in [2, 4, 6, 8] {
            let (calls, result) = observe(&ROVER, relative(), direction, Some(stop));
            assert_eq!(calls.len(), stop);
            assert!(result.stopped && result.solutions.is_empty());
        }
    }
}

/// The check of fixed pairs is for the kinematic mode only, and the mean of velocities
/// for a run with dynamics only.
#[test]
fn the_options_of_a_combination_follow_the_engine_options() {
    for (mode, dynamics, check_fixed) in [
        (RtkMode::Kinematic, false, true),
        (RtkMode::Static, true, false),
        (RtkMode::StaticStart, false, false),
        (RtkMode::Dgps, false, false),
        (RtkMode::Dgps, true, false),
        (RtkMode::Fixed, false, false),
        (RtkMode::Fixed, true, false),
    ] {
        let options = RtkOptions {
            mode,
            dynamics,
            ..RtkOptions::default()
        };
        let expected = CombineOptions {
            check_fixed,
            velocity: dynamics,
        };
        assert_eq!(combine_options(&options), expected, "{mode:?}");
    }
}

/// A single point run takes the epochs forward also when the options say backward.
#[test]
fn a_single_run_is_always_forward() {
    let method = PostMethod::Single(Box::default());
    for direction in [Direction::Backward, Direction::Combined] {
        let (calls, _) = observe(&ROVER, method.clone(), direction, None);
        assert_eq!(calls, [0, 1, 2, 3].map(|i| (PostPass::Forward, i, false)));
    }
}

#[test]
fn epochs_out_of_order_end_without_a_panic() {
    let shuffled = [90.0, 0.0, 60.0, 30.0];
    for interpolate in [false, true] {
        for backward in [false, true] {
            assert_eq!(
                pairs(&shuffled, &shuffled, interpolate, backward).len(),
                shuffled.len()
            );
        }
    }
    for direction in [Direction::Forward, Direction::Backward] {
        let (calls, _) = observe(&shuffled, relative(), direction, None);
        assert_eq!(calls.len(), shuffled.len());
    }
}

#[test]
fn options_that_the_engine_refuses_stop_the_run() {
    let options = RtkOptions {
        frequencies: 0,
        ..RtkOptions::default()
    };
    let navigation = Navigation::new(Vec::new(), None);
    let result = process(
        &PostInput::single(&[], &navigation),
        &PostOptions::relative(options),
        &mut |_| ControlFlow::Continue(()),
    );
    assert_eq!(result, Err(Error::InvalidOptions));
}

mod combine;
mod marks;
mod one;
