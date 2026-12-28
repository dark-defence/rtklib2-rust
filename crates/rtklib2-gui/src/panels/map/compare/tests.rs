//! Tests of the rows of the comparison on made-up tracks. Each assert message starts
//! with the id of its check; search the id in this file to find the check.

use std::sync::Arc;
use std::time::Instant;

use rtklib2_core::coord::{EnuVector, Geodetic, enu_to_ecef, geodetic_to_ecef};

use super::*;
use crate::known_point::{KnownPoint, Source};
use crate::layers::{Mark, Shown};
use crate::series::origin::TypedPlace;
use crate::track::{Points, Track};

fn midnight() -> Time {
    Time::from_gps_week(1316, 518_400.0).expect("a time")
}

fn base() -> Geodetic {
    Geodetic::from_raw([35.0_f64.to_radians(), 139.0_f64.to_radians(), 60.0])
}

/// The place `[east, north, up]` metres from [`base`].
fn ecef(enu: [f64; 3]) -> [f64; 3] {
    let from = geodetic_to_ecef(&base()).into_array();
    let to = enu_to_ecef(&base(), &EnuVector::from_raw(enu)).into_array();
    [from[0] + to[0], from[1] + to[1], from[2] + to[2]]
}

/// A file track with a point at each of `times` seconds, `place` of its time, and the
/// usual step `step_s`.
fn track(number: u64, times: &[f64], step_s: f64, place: impl Fn(f64) -> [f64; 3]) -> Track {
    let mut points = Points::default();
    for &second in times {
        let time = Some(midnight() + second);
        points.push(TrackPoint::new(
            time,
            ecef(place(second)),
            SolutionKind::Fix,
        ));
    }
    points.set_step(Some(step_s));
    Track::of_points(TrackOrigin::File(number), Arc::new(points))
}

/// 1 m north each 0.1 s.
fn run(second: f64) -> [f64; 3] {
    [0.0, 10.0 * second, 0.0]
}

/// The place of [`run`] at each whole second, 5 m east, 2 m north and 1 m up of it.
fn beside(second: f64) -> [f64; 3] {
    let [east, north, up] = run(second);
    [east + 5.0, north + 2.0, up + 1.0]
}

fn tenths() -> Vec<f64> {
    (0..=100).map(|i| f64::from(i) / 10.0).collect()
}

fn seconds() -> Vec<f64> {
    (0..=10).map(f64::from).collect()
}

fn fast() -> Track {
    track(1, &tenths(), 0.1, run)
}

fn slow() -> Track {
    track(2, &seconds(), 1.0, beside)
}

/// The table of `tracks` at `at` seconds, with or without Play.
fn rows(tracks: &[&Track], at: Option<f64>, playing: bool, choice: Option<usize>) -> Table {
    let choice = choice.map(|one| Chosen::Track(tracks[one].origin()));
    let heights = vec![Some(Heights::Ellipsoid); tracks.len()];
    rows_with(tracks, at, playing, (choice, None, &heights), None)
}

/// [`rows`] with the known point `point` and the heights of the tracks.
fn rows_with(
    tracks: &[&Track],
    at: Option<f64>,
    playing: bool,
    (choice, point, heights): (Option<Chosen>, Option<&KnownPoint>, &[Option<Heights>]),
    end: Option<f64>,
) -> Table {
    let shown: Vec<Shown<'_>> = tracks
        .iter()
        .map(|track| Shown {
            track,
            name: "t",
            head: "t",
            selected: false,
            mark: Mark::Circle,
            color: eframe::egui::Color32::GRAY,
            state: None,
        })
        .collect();
    let layers: Vec<&dyn Epochs> = tracks.iter().map(|one| one.epochs() as _).collect();
    let at = at.map(|at| midnight() + at);
    let marks = at.map(|at| cursor::marks(&layers, at));
    let tracks_of = Tracks {
        shown: &shown,
        kml: &[],
        known: true,
        now: Instant::now(),
        all: None,
        moment: marks.as_deref(),
        playing,
        shows: None,
        bases: &[],
        compared: Compared {
            at,
            end: end.map(|end| midnight() + end),
            heights,
            point,
        },
    };
    table(tracks_of, choice).expect("a table")
}

/// East, north and up of the row `index`, rounded to the millimetre.
fn offset(table: &Table, index: usize) -> [f64; 3] {
    let Distance::Of { offset, .. } = table.rows[index].distance else {
        panic!("{:?}", table.rows[index]);
    };
    [offset.east, offset.north, offset.up].map(|v| (v * 1000.0).round() / 1000.0)
}

#[test]
fn a_held_mark_is_measured_at_the_moment_that_both_have() {
    let (fast, slow) = (fast(), slow());
    let got = rows(&[&fast, &slow], Some(3.3), false, None);
    assert_eq!(offset(&got, 1), [5.0, 2.0, 1.0], "K14");
    let age = got.rows[1].age_s.expect("K14 age");
    assert!((age - 0.3).abs() < 1e-9, "K14 {age}");
    let ends = got.rows[1].ends.expect("K14 ends");
    let place = |second| TrackPoint::new(None, ecef(second), SolutionKind::Fix).ground();
    for (end, wanted) in ends.iter().zip([place(run(3.0)), place(beside(3.0))]) {
        let off = (0..3)
            .map(|i| (end[i] - wanted[i]).abs())
            .fold(0.0, f64::max);
        assert!(off < 1e-6, "K14 line {off}");
    }
    let playing = rows(&[&fast, &slow], Some(3.3), true, None);
    assert_eq!(offset(&playing, 1), [5.0, 2.0, 1.0], "K15");
    assert_eq!(playing.rows[1].age_s, None, "K15");
}

/// A known point under the start of [`run`], with or without the height of [`base`].
fn known(height: bool) -> KnownPoint {
    KnownPoint {
        place: TypedPlace {
            latitude_deg: 35.0,
            longitude_deg: 139.0,
            height_m: height.then_some(60.0),
        },
        source: Source::Typed,
    }
}

// The known point has every moment: each row is that of the mark of its track, and at
// a held mark it says its age while the time stands. Up needs two ellipsoid heights.
#[test]
fn the_rows_of_a_known_point_are_those_of_the_marks() {
    let (fast, slow) = (fast(), slow());
    let point = known(true);
    let heights = [Some(Heights::Ellipsoid), Some(Heights::Geoid)];
    let chosen = (Some(Chosen::Point), Some(&point), &heights[..]);
    let got = rows_with(&[&fast, &slow], Some(3.3), false, chosen, None);
    assert_eq!(got.reference, Referred::Point);
    assert!(got.found);
    assert_eq!(offset(&got, 0)[..2], [0.0, 33.0]);
    assert_eq!(offset(&got, 1)[..2], [5.0, 32.0]);
    let age = got.rows[1]
        .age_s
        .expect("the mark of the slow track is held");
    assert!((age - 0.3).abs() < 1e-9, "{age}");
    assert_eq!(got.rows[0].age_s, None);
    for (row, up) in got.rows.iter().zip([true, false]) {
        let Distance::Of { up: has, .. } = row.distance else {
            panic!("{row:?}");
        };
        assert_eq!(has, up, "{row:?}");
        assert_eq!(row.ends.expect("a line")[0], point.ground());
    }
    // No age while the time does not stand at a moment: without one the marks are
    // those of the end of a recording, and the slow track ends before it.
    let held = rows_with(&[&fast, &slow], None, false, chosen, Some(10.3));
    assert!(held.rows[1].kind.is_some(), "a mark: {held:?}");
    assert_eq!(held.rows[1].age_s, None, "{held:?}");
    // The point is in no debug text of the card.
    let text = format!("{got:?}");
    let end = got.rows[0].ends.expect("a line")[0][0];
    assert!(!text.contains(&format!("{end}")), "{text}");
    let ends = format!("{:?}", got.rows[0].ends);
    assert!(ends.contains(&format!("{end}")), "{ends}");
    let playing = rows_with(&[&fast, &slow], Some(3.3), true, chosen, None);
    assert_eq!(playing.rows[1].age_s, None);
    let flat = known(false);
    let chosen = (Some(Chosen::Point), Some(&flat), &heights[..]);
    let got = rows_with(&[&fast, &slow], Some(3.3), false, chosen, None);
    assert!(
        got.rows
            .iter()
            .all(|row| matches!(row.distance, Distance::Of { up: false, .. }))
    );
}

// The point chosen and then removed gives the default reference back.
#[test]
fn a_choice_of_no_known_point_is_the_default() {
    let (fast, slow) = (fast(), slow());
    let heights = [Some(Heights::Ellipsoid); 2];
    let chosen = (Some(Chosen::Point), None, &heights[..]);
    let got = rows_with(&[&fast, &slow], Some(3.0), false, chosen, None);
    assert_eq!(got.reference, Referred::Track(0));
}

// The age is that of the pair: the mark of the fast track is of the moment itself.
#[test]
fn the_row_of_a_fast_track_against_a_slow_reference_says_the_age_of_the_pair() {
    let (fast, slow) = (fast(), slow());
    let got = rows(&[&slow, &fast], Some(3.3), false, None);
    assert_eq!(offset(&got, 1), [-5.0, -2.0, -1.0], "K16");
    let age = got.rows[1].age_s.expect("K16 age");
    assert!((age - 0.3).abs() < 1e-9, "K16 {age}");
}

#[test]
fn tracks_without_a_moment_that_both_have_are_not_measured() {
    let thirty = |first: f64| [first, first + 30.0, first + 60.0];
    let one = track(1, &thirty(0.0), 30.0, run);
    let other = track(2, &thirty(10.0), 30.0, beside);
    let got = rows(&[&one, &other], Some(40.0), false, None);
    assert_eq!(got.rows[1].distance, Distance::NoMoment, "K17 files");
    assert_eq!(got.rows[1].ends, None, "K17 files");
    let mut gapped = tenths();
    gapped.remove(30);
    let gapped = track(1, &gapped, 0.1, run);
    let got = rows(&[&slow(), &gapped], Some(3.3), false, None);
    assert_eq!(got.rows[1].distance, Distance::NoMoment, "K17 gap");
}

// Two computed positions of one epoch can differ by a part of a millisecond: both are
// of the moment, and no row says an age, whichever of the two is the reference.
#[test]
fn positions_a_part_of_a_millisecond_apart_have_no_age() {
    let early: Vec<f64> = seconds().iter().map(|s| s - 0.0004).collect();
    let one = slow();
    let other = track(3, &early, 1.0, run);
    for choice in [0, 1] {
        let got = rows(&[&one, &other], Some(3.0), false, Some(choice));
        let row = got.rows[1 - choice];
        assert!(matches!(row.distance, Distance::Of { .. }), "L1 {row:?}");
        assert_eq!(row.age_s, None, "L1 reference {choice}");
    }
}

// Layers of the check of the cursor: A each second from 0, B each 0.1 s, C each second
// from 0.4. The pair of C and A is 4.4 and 4.0, whatever B does.
#[test]
fn the_step_of_a_third_track_does_not_decide_the_pair() {
    let shifted: Vec<f64> = seconds().iter().map(|s| s + 0.4).collect();
    let a = slow();
    let b = fast();
    let c = track(3, &shifted, 1.0, run);
    let got = rows(&[&b, &c, &a], Some(5.2), false, Some(1));
    assert_eq!(got.reference, Referred::Track(1), "K18");
    let [east, north, up] = offset(&got, 2);
    // A at 4.0 minus C at 4.4.
    assert_eq!([east, north, up], [5.0, -2.0, 1.0], "K18");
}

// A track of another day has no position at the moment; the reference of another day
// leaves nothing to measure from.
#[test]
fn a_track_of_another_day_has_no_position() {
    let later: Vec<f64> = seconds().iter().map(|s| s + 100_000.0).collect();
    let other = track(3, &later, 1.0, run);
    let got = rows(&[&fast(), &slow(), &other], Some(3.3), false, None);
    assert_eq!(got.rows[2].distance, Distance::NoPosition, "K3");
    assert_eq!(got.rows[2].ends, None, "K3");
    assert!(got.found, "K3");
    let got = rows(&[&fast(), &slow(), &other], Some(3.3), false, Some(2));
    assert!(!got.found, "K4");
    for index in [0, 1] {
        let row = got.rows[index];
        assert_eq!(row.distance, Distance::Nothing, "K4");
        assert_eq!(row.ends, None, "K4");
        assert_eq!(row.kind, Some(SolutionKind::Fix), "K4 types stay");
    }
    let away = track(4, &later, 1.0, beside);
    let got = rows(&[&fast(), &other, &away], Some(3.3), false, Some(1));
    assert_eq!(got.rows[2].distance, Distance::NoPosition, "K4 no mark");
    assert_eq!(got.rows[2].kind, None, "K4 no mark");
}

// Without a moment the rows are of the newest moment that the tracks have in common.
#[test]
fn without_a_moment_the_rows_are_of_the_newest_common_one() {
    let a = track(1, &[98.0, 99.0, 100.0], 1.0, run);
    let b = track(2, &[97.0, 98.0, 99.0], 1.0, beside);
    let got = rows(&[&a, &b], None, false, None);
    let at = |second: f64| TrackPoint::new(None, ecef(run(second)), SolutionKind::Fix).ground();
    let [from, _] = got.rows[1].ends.expect("K5 ends");
    let off = (0..3)
        .map(|i| (from[i] - at(99.0)[i]).abs())
        .fold(0.0, f64::max);
    assert!(off < 1e-6, "K5 {off}");
    assert_eq!(got.rows[1].age_s, None, "K5");
}

#[test]
fn a_length_says_fewer_decimals_the_longer_it_is() {
    assert_eq!(number_text(0.8439948), "0.844");
    assert_eq!(number_text(-0.44606), "-0.446");
    assert_eq!(number_text(-0.0001), "0.000");
    assert_eq!(number_text(99.9), "99.900");
    assert_eq!(number_text(36.139), "36.139");
    assert_eq!(number_text(-100.0), "-100.0");
    assert_eq!(number_text(12_345.64), "12,345.6");
    assert_eq!(number_text(1_234_400.0), "1,234 km");
    assert_eq!(number_text(-1_234_400.0), "-1,234 km");
}
