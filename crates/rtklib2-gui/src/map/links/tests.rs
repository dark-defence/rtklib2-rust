use rtklib2_core::coord::{EnuVector, Geodetic, enu_to_ecef, geodetic_to_ecef};

use super::*;
use crate::map::projection::Camera;
use crate::track::{SolutionKind, TrackPoint};

const LAT_DEG: f64 = 35.0;
const LON_DEG: f64 = 139.0;

/// Points every `step` seconds for `seconds`, from `start` east of the first place (m),
/// that go `speed` metres a second to the north.
fn track(seconds: u32, step: u32, speed: f64, start: f64) -> Points {
    let place = Geodetic::from_raw([LAT_DEG.to_radians(), LON_DEG.to_radians(), 0.0]);
    let from = geodetic_to_ecef(&place).into_array();
    let midnight = Time::from_gps_week(1316, 518_400.0).expect("a time");
    let mut points = Points::default();
    for second in (0..seconds).step_by(step as usize) {
        let enu = [start, speed * f64::from(second), 0.0];
        let offset = enu_to_ecef(&place, &EnuVector::from_raw(enu)).into_array();
        let ecef = std::array::from_fn(|i| from[i] + offset[i]);
        let time = midnight + f64::from(second);
        points.push(TrackPoint::new(Some(time), ecef, SolutionKind::Fix));
    }
    points.set_step(Some(f64::from(step)));
    points
}

fn layer(id: u64, points: &Points) -> Layer<'_> {
    Layer { id, points }
}

#[test]
fn n_is_the_first_step_that_gives_few_moments_and_moves_the_reference() {
    // Speed (m/s), length (s), step (s), metres in a point, the N.
    for (speed, seconds, step, mpp, wanted) in [
        (1.5, 600, 1, 0.1, 2.0),
        (1.5, 600, 1, 1.0, 10.0),
        (15.0, 7_200, 1, 1.0, 20.0),
        (0.0, 600, 1, 0.1, 2.0),
        (15.0, 86_400, 30, 0.5, 300.0),
    ] {
        let points = track(seconds, step, speed, 0.0);
        let got = Links::default().every_s(layer(1, &points), 1, mpp);
        assert_eq!(
            got,
            Some(wanted),
            "{speed} m/s, {seconds} s, step {step} s, {mpp} m"
        );
    }
}

#[test]
fn a_line_longer_than_half_of_the_smaller_side_is_left_out() {
    let [reference, near, far] = [0.0, 10.0, 400.0].map(|east| track(100, 1, 1.0, east));
    let camera = Camera {
        lat: LAT_DEG.to_radians(),
        lon: LON_DEG.to_radians(),
        width_m: 800.0,
    };
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 500.0));
    let projection = Projection::new(camera, rect);
    let shapes_to = |other: &Points| {
        let mut links = Links::default();
        let ends = links.lines(layer(1, &reference), &[layer(2, other)], 10.0);
        assert_eq!(ends.len(), 10);
        let white = egui::Color32::WHITE;
        shapes(&projection, &ends, white, white).len()
    };
    assert_eq!(shapes_to(&near), 20, "near");
    assert_eq!(shapes_to(&far), 0, "far");
}

#[test]
fn thirty_tracks_of_one_day_give_no_more_than_the_most_lines() {
    let tracks: Vec<Points> = (0..30)
        .map(|i| track(86_400, 60, 1.0, f64::from(i)))
        .collect();
    let others: Vec<Layer<'_>> = tracks
        .iter()
        .zip(1..)
        .skip(1)
        .map(|(points, id)| layer(id, points))
        .collect();
    let mut links = Links::default();
    let every_s = links
        .every_s(layer(1, &tracks[0]), others.len(), 1.0)
        .expect("an N");
    let lines = links.lines(layer(1, &tracks[0]), &others, every_s).len();
    assert!(
        lines <= 5_000 && lines > 2_500,
        "every {every_s} s: {lines}"
    );
}

// A slow track holds its mark: the same pair is one line. A moment at which a track has
// no position gives none, and the kept lines follow a new multiple of N.
#[test]
fn a_pair_is_one_line_and_a_new_multiple_makes_the_lines_again() {
    let reference = track(100, 1, 1.0, 0.0);
    let slow = track(100, 30, 1.0, 5.0);
    let mut links = Links::default();
    let ends = links.lines(layer(1, &reference), &[layer(2, &slow)], 10.0);
    assert_eq!(ends.len(), 4, "pairs at 0, 30, 60 and 90 s");
    let short = track(50, 1, 1.0, 5.0);
    let others = [layer(3, &short)];
    assert_eq!(links.lines(layer(1, &reference), &others, 10.0).len(), 5);
    let grown = track(200, 1, 1.0, 0.0);
    let longer = track(200, 1, 1.0, 5.0);
    let others = [layer(3, &longer)];
    assert_eq!(links.lines(layer(1, &grown), &others, 10.0).len(), 20);
}

// The slow track has positions at 7, 37 and 67 s, between the multiples of 10 s: each
// line is between the two positions that a row would compare then.
#[test]
fn a_slow_track_has_its_lines_at_the_times_of_its_own_positions() {
    let reference = track(100, 1, 1.0, 0.0);
    let mut slow = Points::default();
    let all = track(100, 1, 1.0, 5.0);
    for point in all.points().skip(7).step_by(30).take(3) {
        slow.push(*point);
    }
    slow.set_step(Some(30.0));
    let ends = Links::default().lines(layer(1, &reference), &[layer(2, &slow)], 10.0);
    let wanted: Vec<Ends> = [7, 37, 67]
        .iter()
        .zip(0..)
        .map(|(&second, i)| {
            let from = reference.get(second).expect("a point").ground();
            [from, slow.get(i).expect("a point").ground()]
        })
        .collect();
    assert_eq!(ends, wanted);
}

// A track at its limit loses old points while its newest multiple stays. That takes the
// lines of those points, for the reference and for another track.
#[test]
fn old_points_that_leave_take_their_lines() {
    let full = track(100, 1, 1.0, 0.0);
    let mut cut = Points::default();
    for point in full.points().skip(50) {
        cut.push(*point);
    }
    let other = track(100, 1, 1.0, 5.0);
    let others = [layer(2, &other)];
    let mut links = Links::default();
    assert_eq!(links.lines(layer(1, &full), &others, 10.0).len(), 10);
    assert_eq!(links.lines(layer(1, &cut), &others, 10.0).len(), 5);
    // Only the other track loses its first points.
    let mut cut = Points::default();
    for point in other.points().skip(50) {
        cut.push(*point);
    }
    cut.set_step(Some(1.0));
    let mut links = Links::default();
    assert_eq!(links.lines(layer(1, &full), &others, 10.0).len(), 10);
    let others = [layer(2, &cut)];
    assert_eq!(links.lines(layer(1, &full), &others, 10.0).len(), 5);
}

#[test]
fn only_a_track_that_changed_is_made_again() {
    let reference = track(100, 1, 1.0, 0.0);
    let [still, short, long] = [50, 60, 80].map(|seconds| track(seconds, 1, 1.0, 5.0));
    let mut links = Links::default();
    let mut lines = |second: &Points| {
        let others = [layer(2, &still), layer(3, second)];
        let count = links.lines(layer(1, &reference), &others, 10.0).len();
        (count, links.made)
    };
    assert_eq!(lines(&short), (11, 2));
    assert_eq!(lines(&short), (11, 2));
    assert_eq!(lines(&long), (13, 3));
}

// At rest no N moves the reference, and 1 s would give few enough moments.
#[test]
fn n_is_not_below_the_usual_step_of_the_reference() {
    let points = track(420, 30, 0.0, 0.0);
    let got = Links::default().every_s(layer(1, &points), 1, 0.001);
    assert_eq!(got, Some(30.0));
}

// The track starts 7 s after a multiple of 10 s of GPS time.
#[test]
fn moments_are_whole_multiples_of_n_of_gps_time() {
    let full = track(100, 1, 1.0, 0.0);
    let mut late = Points::default();
    for point in full.points().skip(7).take(30) {
        late.push(*point);
    }
    late.set_step(Some(1.0));
    let other = track(100, 1, 1.0, 5.0);
    let ends = Links::default().lines(layer(1, &late), &[layer(2, &other)], 10.0);
    let wanted: Vec<[f64; 3]> = [10, 20, 30]
        .iter()
        .map(|&second| full.get(second).expect("a point").ground())
        .collect();
    let got: Vec<[f64; 3]> = ends.iter().map(|ends| ends[0]).collect();
    assert_eq!(got, wanted);
}
