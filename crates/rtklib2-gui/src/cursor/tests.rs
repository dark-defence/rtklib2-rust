//! Tests of the moment of the cursor on made-up times.

use std::time::{Duration, Instant};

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

// Play on made-up epochs. The frames are handed in as
// times of the clock, so no test waits.

/// Seconds after [`midnight`].
fn after(at: Option<Time>) -> Option<f64> {
    at.map(|at| at - midnight())
}

/// Layers, their scale, a cursor that plays, and the
/// time of the last frame.
struct Playing<'a> {
    layers: Vec<&'a dyn Epochs>,
    scale: TimeScale,
    cursor: TimeCursor,
    now: Instant,
}

impl<'a> Playing<'a> {
    fn new(layers: Vec<&'a dyn Epochs>) -> Self {
        let spans: Vec<[Time; 2]> = layers.iter().filter_map(|layer| layer.span()).collect();
        Self {
            layers,
            scale: TimeScale::new(&spans).expect("a scale"),
            cursor: TimeCursor::default(),
            now: Instant::now(),
        }
    }

    fn start(&mut self) {
        self.cursor.play(&self.layers, &self.scale, self.now);
    }

    /// A frame `ms` after the one before.
    fn frame(&mut self, ms: u64, speed: f64, live: bool) -> Option<Duration> {
        self.now += Duration::from_millis(ms);
        self.cursor
            .advance(&self.layers, &self.scale, speed, self.now, live)
    }

    fn at(&self) -> Option<f64> {
        after(self.cursor.at())
    }
}

/// An epoch each second from 0 to 100 s.
fn hundred() -> Vec<f64> {
    (0..=100).map(f64::from).collect()
}

#[test]
fn play_goes_on_by_the_time_of_the_frames_times_the_speed() {
    let times = hundred();
    let layer = file(&times);
    let mut play = Playing::new(vec![&layer]);
    play.start();
    assert_eq!(play.at(), Some(0.0), "from no moment: the beginning");
    for _ in 0..10 {
        play.frame(100, 10.0, false);
    }
    assert_eq!(play.at(), Some(10.0));
}

#[test]
fn a_frame_after_a_hidden_window_covers_one_second() {
    let times = hundred();
    let layer = file(&times);
    let mut play = Playing::new(vec![&layer]);
    play.start();
    play.frame(30_000, 10.0, false);
    assert_eq!(play.at(), Some(10.0));
}

#[test]
fn play_starts_at_the_beginning_from_the_end_and_keeps_its_place_on_a_new_speed() {
    let times = hundred();
    let layer = file(&times);
    let mut play = Playing::new(vec![&layer]);
    play.cursor.keep(midnight() + 100.0);
    play.start();
    assert_eq!(play.at(), Some(0.0), "at the end");
    play.frame(500, 10.0, false);
    assert_eq!(play.at(), Some(5.0));
    play.frame(500, 60.0, false);
    assert_eq!(play.at(), Some(35.0));
    play.cursor.pause();
    assert!(!play.cursor.playing());
    assert_eq!(play.frame(500, 60.0, false), None);
    assert_eq!(play.at(), Some(35.0), "paused");
    play.start();
    assert_eq!(play.at(), Some(35.0), "goes on from there");
}

#[test]
fn a_step_or_a_slider_while_playing_is_where_play_goes_on() {
    let times = hundred();
    let layer = file(&times);
    let mut play = Playing::new(vec![&layer]);
    play.start();
    assert!(!play.cursor.point(midnight() + 90.0), "the pointer");
    assert_eq!(play.at(), Some(0.0));
    play.cursor.keep(midnight() + 50.0);
    play.frame(200, 10.0, false);
    assert_eq!(play.at(), Some(52.0));
}

#[test]
fn play_stops_at_the_end() {
    let times = [0.0, 1.0, 2.0];
    let layer = file(&times);
    for (live, wanted) in [(true, None), (false, Some(2.0))] {
        let mut play = Playing::new(vec![&layer]);
        play.start();
        assert_eq!(play.frame(1_000, 10.0, live), None);
        assert!(!play.cursor.playing());
        assert_eq!(play.at(), wanted, "live: {live}");
    }
}

// Two layers 1,000 s apart: the scale draws the empty
// time short.
#[test]
fn play_jumps_over_empty_time_that_the_scale_draws_short() {
    let one: Vec<f64> = (0..=10).map(f64::from).collect();
    let other: Vec<f64> = (1_000..=1_010).map(f64::from).collect();
    let (one, other) = (file(&one), file(&other));
    let mut play = Playing::new(vec![&one, &other]);
    play.cursor.keep(midnight() + 9.0);
    play.start();
    play.frame(1_000, 1.0, false);
    assert_eq!(play.at(), Some(10.0), "the last epoch is shown");
    play.frame(16, 1.0, false);
    assert_eq!(play.at(), Some(1_000.0));
}

// A short empty time is drawn as long as it is: play
// goes through it.
#[test]
fn play_goes_through_empty_time_that_is_drawn_whole() {
    let one: Vec<f64> = (0..=1_000).map(f64::from).collect();
    let other: Vec<f64> = (1_005..=2_000).map(f64::from).collect();
    let (one, other) = (file(&one), file(&other));
    let mut play = Playing::new(vec![&one, &other]);
    play.cursor.keep(midnight() + 1_000.0);
    play.start();
    play.frame(1_000, 1.0, false);
    assert_eq!(play.at(), Some(1_000.0), "nearest epoch at 1001 s");
    play.frame(1_000, 1.0, false);
    play.frame(1_000, 1.0, false);
    assert_eq!(play.at(), Some(1_005.0), "nearest epoch at 1003 s");
}

// The next frame is asked for when the nearest epoch
// changes: in the middle between two, within 16 ms and
// half a second.
#[test]
fn play_asks_for_its_next_frame_when_the_next_epoch_is_due() {
    let times = [0.0, 1.0, 2.0, 62.0, 122.0];
    let layer = file(&times);
    let mut play = Playing::new(vec![&layer]);
    play.start();
    let wait = |ms| Some(Duration::from_millis(ms));
    assert_eq!(play.frame(0, 1.0, false), wait(500), "0.5 s to 1 s");
    assert_eq!(play.frame(200, 1.0, false), wait(300), "0.2 s gone");
    assert_eq!(play.frame(0, 600.0, false), wait(16), "never under 16 ms");
    play.cursor.keep(midnight() + 2.0);
    assert_eq!(play.frame(0, 1.0, false), wait(500), "never over 0.5 s");
}

#[test]
fn a_double_click_gives_back_the_moment_of_before() {
    let mut cursor = TimeCursor::default();
    let at = |second: f64| Some(midnight() + second);
    assert!(!cursor.click(None), "beside all marks");
    assert!(cursor.click(at(5.0)));
    assert!(cursor.take_back());
    assert_eq!(cursor.at(), None, "no moment before");
    cursor.keep(midnight() + 1.0);
    cursor.click(at(5.0));
    assert!(cursor.take_back());
    assert_eq!(after(cursor.at()), Some(1.0));
    assert!(!cursor.take_back(), "once");
    cursor.click(at(5.0));
    // The next click, beside all marks, ends what can
    // be taken back.
    cursor.click(None);
    assert!(!cursor.take_back());
    assert_eq!(after(cursor.at()), Some(5.0));
}

#[test]
fn a_click_and_its_taking_back_move_a_running_play() {
    let times = hundred();
    let layer = file(&times);
    let mut play = Playing::new(vec![&layer]);
    play.start();
    play.frame(100, 10.0, false);
    play.cursor.click(Some(midnight() + 50.0));
    play.cursor.take_back();
    play.frame(100, 10.0, false);
    assert_eq!(play.at(), Some(2.0));
}

// The layer that Play is in goes away, and the one that
// is left lies later: Play goes on from its first epoch
// at once.
#[test]
fn play_goes_on_from_the_moment_when_its_layer_goes() {
    let one: Vec<f64> = (0..=10).map(f64::from).collect();
    let other: Vec<f64> = (1_000..=1_010).map(f64::from).collect();
    let (one, other) = (file(&one), file(&other));
    let mut play = Playing::new(vec![&one, &other]);
    play.cursor.keep(midnight() + 5.0);
    play.start();
    play.scale = Playing::new(vec![&other]).scale;
    play.layers = vec![&other];
    play.cursor.settle(&play.layers);
    play.frame(100, 10.0, false);
    assert_eq!(play.at(), Some(1_001.0));
}

// Play starts where the bar stands, also when that is
// under the pointer of a plot.
#[test]
fn play_starts_at_the_moment_under_the_pointer() {
    let times = hundred();
    let layer = file(&times);
    let mut play = Playing::new(vec![&layer]);
    play.cursor.keep(midnight() + 20.0);
    play.cursor.point(midnight() + 50.0);
    play.start();
    assert_eq!(play.at(), Some(50.0));
}

// Play runs over layers that begin after the moment,
// which is of a layer that it does not run over: it
// goes to their beginning at once.
#[test]
fn play_started_before_its_layers_goes_to_their_beginning() {
    let times: Vec<f64> = (1_000..=1_010).map(f64::from).collect();
    let layer = file(&times);
    let mut play = Playing::new(vec![&layer]);
    play.cursor.keep(midnight() + 5.0);
    play.start();
    assert_eq!(play.at(), Some(1_000.0));
    play.frame(100, 10.0, false);
    assert_eq!(play.at(), Some(1_001.0));
}

// The same for a moment before them that is kept while
// Play runs; one past them stops Play at their end.
#[test]
fn a_moment_outside_its_layers_does_not_hold_play_up() {
    let times: Vec<f64> = (1_000..=1_010).map(f64::from).collect();
    let layer = file(&times);
    let mut play = Playing::new(vec![&layer]);
    play.start();
    play.cursor.keep(midnight() + 5.0);
    play.frame(100, 10.0, false);
    assert_eq!(play.at(), Some(1_000.0));
    play.frame(100, 10.0, false);
    assert_eq!(play.at(), Some(1_001.0));
    play.cursor.keep(midnight() + 2_000.0);
    assert_eq!(play.frame(100, 10.0, false), None);
    assert!(!play.cursor.playing());
    assert_eq!(play.at(), Some(1_010.0));
}

/// The large marks of `layers` at `at` seconds: the time
/// of each, and the age of a held one, both rounded to a
/// millisecond.
fn marked(layers: &[&dyn Epochs], at: f64) -> Vec<Option<(f64, Option<f64>)>> {
    let round = |value: f64| (value * 1000.0).round() / 1000.0;
    let found = marks(layers, midnight() + at);
    found
        .into_iter()
        .zip(layers)
        .map(|(mark, layer)| {
            mark.map(|mark| {
                // The index is that of the time.
                let near = layer.nearest(mark.time).expect("an epoch");
                assert_eq!(near.index, mark.index);
                (round(mark.time - midnight()), mark.age_s.map(round))
            })
        })
        .collect()
}

fn at_moment(time: f64) -> Option<(f64, Option<f64>)> {
    Some((time, None))
}

fn held(time: f64, age: f64) -> Option<(f64, Option<f64>)> {
    Some((time, Some(age)))
}

// Only epochs of the moment would leave the slow layers
// without a mark at 5.1 and 5.9.
#[test]
fn a_slow_layer_holds_its_mark_between_its_epochs() {
    let made = Made::new();
    let (a, b, c, d) = (made.layer(A), made.layer(B), made.layer(C), made.layer(D));
    let all: [&dyn Epochs; 4] = [&a, &b, &c, &d];
    let at_5_0 = [
        at_moment(5.0),
        at_moment(5.0),
        at_moment(5.4),
        at_moment(5.3),
    ];
    assert_eq!(marked(&all, 5.0), at_5_0);
    let at_5_1 = [
        held(5.0, 0.1),
        at_moment(5.1),
        held(4.4, 0.7),
        at_moment(5.3),
    ];
    assert_eq!(marked(&all, 5.1), at_5_1);
    // The layer of one epoch has no usual step, so it is
    // never held.
    let at_5_9 = [held(5.0, 0.9), at_moment(5.9), held(5.4, 0.5), None];
    assert_eq!(marked(&all, 5.9), at_5_9);
}

// The nearest epoch, 5.4, lies after the moment.
#[test]
fn a_held_mark_is_never_after_the_moment() {
    let made = Made::new();
    let (b, c) = (made.layer(B), made.layer(C));
    let got = marked(&[&b, &c], 5.3);
    assert_eq!(got[1], held(4.4, 0.9));
}

#[test]
fn a_missing_epoch_ends_the_mark_at_one_whole_step() {
    let made = Made::new();
    let gapped = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 8.0, 9.0, 10.0];
    let a = FileEpochs {
        midnight: midnight(),
        times: &gapped,
        step_s: Some(1.0),
    };
    let b = made.layer(B);
    let of_a = |at| marked(&[&a, &b], at)[0];
    assert_eq!(of_a(5.9), held(5.0, 0.9));
    assert_eq!(of_a(6.0), None);
    assert_eq!(of_a(6.5), None);
    assert_eq!(of_a(7.0), at_moment(7.0));
}

#[test]
fn the_mark_ends_a_step_after_the_last_epoch_and_starts_at_the_first() {
    let made = Made::new();
    let tenths: Vec<f64> = (0..=150).map(|i| f64::from(i) / 10.0).collect();
    let long = FileEpochs {
        midnight: midnight(),
        times: &tenths,
        step_s: Some(0.1),
    };
    let a = made.layer(A);
    let of_a = |at| marked(&[&a, &long], at)[0];
    assert_eq!(of_a(10.0), at_moment(10.0));
    assert_eq!(of_a(10.9), held(10.0, 0.9));
    assert_eq!(of_a(11.0), None);
    let (b, c) = (made.layer(B), made.layer(C));
    assert_eq!(marked(&[&b, &c], 0.1)[1], None);
}

// Outside the times of all layers there is no moment,
// and still one entry for each layer.
#[test]
fn a_moment_outside_all_layers_has_an_entry_for_each() {
    let made = Made::new();
    let a = made.layer(A);
    assert_eq!(marked(&[&a], 10.6), [held(10.0, 0.6)]);
    assert_eq!(marked(&[&a], 11.0), [None]);
}

#[test]
fn a_slow_file_holds_its_mark_for_its_own_step() {
    let slow = FileEpochs {
        midnight: midnight(),
        times: &[0.0, 30.0, 90.0],
        step_s: Some(30.0),
    };
    let seconds: Vec<f64> = (0..=100).map(f64::from).collect();
    let fast = FileEpochs {
        midnight: midnight(),
        times: &seconds,
        step_s: Some(1.0),
    };
    let of_slow = |at| marked(&[&slow, &fast], at)[0];
    assert_eq!(of_slow(29.0), held(0.0, 29.0));
    assert_eq!(of_slow(30.0), at_moment(30.0));
    assert_eq!(of_slow(59.0), held(30.0, 29.0));
    assert_eq!(of_slow(60.0), None);
    assert_eq!(of_slow(90.0), at_moment(90.0));
}

// The times of a live track may go back: the latest time
// before the moment counts, not the last point of the
// list before it.
#[test]
fn a_held_mark_of_times_that_go_back_is_found_by_time() {
    let mut points = Points::default();
    for second in [0.0, 1.0, 2.0, 10.0, 3.0, 4.0, 5.0, 6.0] {
        let time = Some(midnight() + second);
        points.push(TrackPoint::new(
            time,
            [6_378_137.0, 0.0, 0.0],
            SolutionKind::Fix,
        ));
    }
    points.set_step(Some(1.0));
    let made = Made::new();
    let b = made.layer(B);
    let found = marks(&[&points, &b], midnight() + 4.3)[0].expect("a mark");
    assert_eq!((found.index, found.time - midnight()), (5, 4.0));
    let age = found.age_s.expect("held");
    assert!((age - 0.3).abs() < 1e-9, "{age}");
}
