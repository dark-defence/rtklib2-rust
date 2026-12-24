//! Tests of the moment of the cursor on made-up times.

use super::*;
use crate::track::{Points, SolutionKind, TrackPoint};

fn midnight() -> Time {
    Time::from_gps_week(1316, 518_400.0).expect("a time")
}

// Epochs each 30 s, then a gap of 600 s.
const TIMES: [f64; 5] = [0.0, 30.0, 60.0, 660.0, 690.0];

fn file(times: &[f64]) -> FileEpochs<'_> {
    FileEpochs {
        midnight: midnight(),
        times,
        step_s: None,
    }
}

fn snapped(at: f64) -> f64 {
    let got = snap(&[&file(&TIMES)], midnight() + at);
    got.expect("an epoch") - midnight()
}

#[test]
fn the_moment_is_the_nearest_epoch() {
    assert_eq!(snapped(31.0), 30.0);
    // In the middle between two epochs: the earlier one.
    assert_eq!(snapped(45.0), 30.0);
    assert_eq!(snapped(45.1), 60.0);
    // In a long gap: the epoch at the nearer edge.
    assert_eq!(snapped(300.0), 60.0);
    assert_eq!(snapped(400.0), 660.0);
    assert_eq!(snapped(-5.0), 0.0);
    assert_eq!(snapped(9_000.0), 690.0);
}

#[test]
fn the_epoch_of_two_files_is_the_nearest_of_both() {
    let (one, other) = (file(&TIMES), file(&[44.0]));
    let got = snap(&[&one, &other], midnight() + 45.0).expect("an epoch");
    assert_eq!(got - midnight(), 44.0);
    assert!(snap(&[], midnight()).is_none());
    assert_eq!(nearest(&[], 1.0), None);
}

/// Made-up layers: A from 0 to 10 s each second, B the
/// same each 0.1 s, C from 0.4 to 10.4 s each second
/// and D with one epoch at 5.3 s.
struct Made {
    times: [Vec<f64>; 4],
}

const A: usize = 0;
const B: usize = 1;
const C: usize = 2;
const D: usize = 3;
const STEPS: [Option<f64>; 4] = [Some(1.0), Some(0.1), Some(1.0), None];

impl Made {
    fn new() -> Self {
        let seconds = |first: f64| (0..11).map(|i| first + f64::from(i)).collect();
        let tenths = (0..101).map(|i| f64::from(i) / 10.0).collect();
        Self {
            times: [seconds(0.0), tenths, seconds(0.4), vec![5.3]],
        }
    }

    fn layer(&self, which: usize) -> FileEpochs<'_> {
        FileEpochs {
            midnight: midnight(),
            times: &self.times[which],
            step_s: STEPS[which],
        }
    }
}

/// The epoch time of each layer of `which` at `at`.
fn of(made: &Made, which: &[usize], at: f64) -> Option<Vec<Option<f64>>> {
    let layers: Vec<FileEpochs<'_>> = which.iter().map(|&i| made.layer(i)).collect();
    let refs: Vec<&dyn Epochs> = layers.iter().map(|l| l as &dyn Epochs).collect();
    let got = moment(&refs, midnight() + at)?;
    assert!((got.time - midnight() - at).abs() < 1e-9);
    let times = got
        .epochs
        .iter()
        .zip(which)
        .map(|(index, &layer)| index.map(|i| made.times[layer][i]));
    Some(times.collect())
}

/// Times as given, to 1 ns.
#[track_caller]
fn is(got: Option<Vec<Option<f64>>>, expected: &[Option<f64>]) {
    let round = |t: &Option<f64>| t.map(|t| (t * 1e9).round());
    let got = got.expect("a moment");
    assert_eq!(
        got.iter().map(round).collect::<Vec<_>>(),
        expected.iter().map(round).collect::<Vec<_>>()
    );
}

#[test]
fn each_layer_has_its_epoch_near_enough_to_the_owner() {
    let made = Made::new();
    let all = [A, B, C, D];
    is(
        of(&made, &all, 5.0),
        &[Some(5.0), Some(5.0), Some(5.4), Some(5.3)],
    );
    // Only B has an epoch here: it sets the step.
    is(of(&made, &all, 5.1), &[None, Some(5.1), None, Some(5.3)]);
    assert_eq!(of(&made, &[A, B], 11.0), None);
    assert_eq!(of(&made, &[], 1.0), None);
}

/// The newest moment of layers that end at `ends`.
fn newest_of(ends: &[f64]) -> (Option<f64>, Vec<Option<usize>>) {
    let times: Vec<[f64; 2]> = ends.iter().map(|&end| [end - 1.0, end]).collect();
    let layers: Vec<FileEpochs<'_>> = times
        .iter()
        .map(|times| FileEpochs {
            midnight: midnight(),
            times,
            step_s: Some(1.0),
        })
        .collect();
    let refs: Vec<&dyn Epochs> = layers.iter().map(|l| l as &dyn Epochs).collect();
    let at = newest(&refs);
    let epochs = at.and_then(|at| moment(&refs, at)).map(|m| m.epochs);
    (at.map(|at| at - midnight()), epochs.unwrap_or_default())
}

#[test]
fn the_newest_moment_is_the_earliest_of_the_ends_that_are_close() {
    assert_eq!(newest_of(&[100.0, 99.0, 50.0]).0, Some(99.0));
    // Exactly the limit is still close.
    assert_eq!(newest_of(&[100.0, 97.0]).0, Some(97.0));
    let (at, epochs) = newest_of(&[100.0, 90.0]);
    assert_eq!(at, Some(100.0));
    assert_eq!(epochs, [Some(1), None]);
    assert_eq!(newest_of(&[]).0, None);
}

#[test]
fn a_step_goes_by_the_epochs_of_the_owner_and_then_of_all() {
    let made = Made::new();
    let next = |which: &[usize], at: f64, forward: bool| {
        let layers: Vec<FileEpochs<'_>> = which.iter().map(|&i| made.layer(i)).collect();
        let refs: Vec<&dyn Epochs> = layers.iter().map(|l| l as &dyn Epochs).collect();
        let got = step(&refs, midnight() + at, forward);
        got.map(|t| ((t - midnight()) * 1e9).round() / 1e9)
    };
    assert_eq!(next(&[A, B, C, D], 5.0, true), Some(6.0));
    assert_eq!(next(&[A, B, C, D], 5.1, true), Some(5.2));
    assert_eq!(next(&[A, C], 10.0, true), Some(10.4));
    assert_eq!(next(&[A, C], 10.4, true), None);
    assert_eq!(next(&[A, B, C, D], 5.0, false), Some(4.0));
    assert_eq!(next(&[A, C], 0.4, false), Some(0.0));
    assert_eq!(next(&[A, C], 0.0, false), None);
    // No layer has an epoch at this time.
    assert_eq!(next(&[A, C], 5.2, false), Some(5.0));
    assert_eq!(next(&[A, C], 5.2, true), Some(5.4));
}

#[test]
fn a_pointed_moment_is_above_the_kept_one() {
    let [five, seven] = [5.0, 7.0].map(|t| midnight() + t);
    let mut cursor = TimeCursor::default();
    assert!(cursor.at().is_none());
    assert!(cursor.keep(five));
    assert!(!cursor.keep(five));
    assert!(cursor.at() == Some(five));
    assert!(cursor.point(seven));
    assert!(!cursor.point(seven));
    assert!(cursor.at() == Some(seven));
    cursor.leave();
    assert!(cursor.at() == Some(five));
    // Keeping forgets the pointed one.
    cursor.point(seven);
    assert!(!cursor.keep(seven));
    cursor.leave();
    assert!(cursor.at() == Some(seven));
    cursor.point(five);
    cursor.live();
    assert!(cursor.at().is_none());
}

// A file with no point and a track whose points lack
// their times are layers with no epoch. They stand
// first here, where the owner of a moment and of a
// step is looked for.
#[test]
fn a_layer_without_an_epoch_takes_no_part() {
    let made = Made::new();
    let (none, mut untimed) = (file(&[]), Points::default());
    untimed.push(TrackPoint::new(None, [0.0; 3], SolutionKind::Single));
    let a = made.layer(A);
    let layers: [&dyn Epochs; 3] = [&none, &untimed, &a];
    let got = moment(&layers, midnight() + 5.0).expect("a moment");
    assert_eq!(got.epochs, [None, None, Some(5)]);
    let end = newest(&layers).expect("an end");
    assert_eq!(end - midnight(), 10.0);
    let next = step(&layers, midnight() + 5.0, true).expect("an epoch");
    assert_eq!(next - midnight(), 6.0);
    let empty: [&dyn Epochs; 2] = [&none, &untimed];
    assert!(moment(&empty, midnight()).is_none());
    assert!(newest(&empty).is_none());
    assert!(step(&empty, midnight(), true).is_none());
    assert!(step(&empty, midnight(), false).is_none());
}

#[test]
fn a_step_never_goes_against_its_direction() {
    let made = Made::new();
    let layers: Vec<FileEpochs<'_>> = [A, B, C, D].iter().map(|&i| made.layer(i)).collect();
    // A track whose times go back.
    let mut back = Points::default();
    for t in [4.0, 9.0, 2.0, 7.05, -1.0] {
        let time = Some(midnight() + t);
        back.push(TrackPoint::new(time, [0.0; 3], SolutionKind::Single));
    }
    let mut refs: Vec<&dyn Epochs> = layers.iter().map(|l| l as &dyn Epochs).collect();
    for first in [false, true] {
        if first {
            refs.insert(0, &back);
        }
        for i in -40..240 {
            let at = midnight() + 0.05 * f64::from(i);
            if let Some(next) = step(&refs, at, true) {
                assert!(next - at > 0.0, "{i}");
            }
            if let Some(before) = step(&refs, at, false) {
                assert!(before - at < 0.0, "{i}");
            }
        }
    }
}

// A kept time that no shown layer has
// becomes the nearest epoch of them, and
// without a layer no time stays. A time
// that a layer has stays.
#[test]
fn a_time_that_no_layer_has_moves_to_the_nearest_epoch() {
    let (first, second) = (file(&[0.0, 1.0, 2.0]), file(&[10.0, 11.0]));
    let both: [&dyn Epochs; 2] = [&first, &second];
    let midnight = midnight();
    let at = |cursor: &TimeCursor| cursor.at().map(|at| at - midnight);
    let mut cursor = TimeCursor::default();
    cursor.keep(midnight + 11.0);
    cursor.settle(&both);
    assert_eq!(at(&cursor), Some(11.0));
    cursor.settle(&both[..1]);
    assert_eq!(at(&cursor), Some(2.0));
    cursor.point(midnight + 10.0);
    cursor.settle(&both[..1]);
    assert_eq!(at(&cursor), Some(2.0));
    cursor.settle(&[]);
    assert_eq!(at(&cursor), None);
}
