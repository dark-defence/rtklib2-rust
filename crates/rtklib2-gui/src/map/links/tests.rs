//! Each assert message starts with the id of its check; search the id in this file to
//! find the check.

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
        assert_eq!(got, Some(wanted), "N6 {speed} {seconds} {step} {mpp}");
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
        assert_eq!(ends.len(), 10, "N7");
        let white = egui::Color32::WHITE;
        shapes(&projection, ends, white, white).len()
    };
    assert_eq!(shapes_to(&near), 20, "N7 near");
    assert_eq!(shapes_to(&far), 0, "N7 far");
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
    assert!(lines <= 5_000 && lines > 2_500, "N8 {every_s} {lines}");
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
