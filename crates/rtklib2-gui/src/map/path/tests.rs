use eframe::egui::{Pos2, Rect, Vec2};

use super::*;
use crate::map::projection::Camera;

/// The place of an ECEF point as `[longitude, latitude]` in degrees.
fn degrees(p: [f64; 3]) -> [f64; 2] {
    let place = crate::map::projection::on_ground(p);
    [
        place.longitude_rad().to_degrees(),
        place.latitude_rad().to_degrees(),
    ]
}

fn assert_near(a: [f64; 3], b: [f64; 3], tolerance: f64) {
    for i in 0..3 {
        assert!((a[i] - b[i]).abs() < tolerance, "{a:?} {b:?}");
    }
}

/// The piece length that splits the line from `a` to `b` in two.
fn halves(a: [f64; 2], b: [f64; 2]) -> f64 {
    Arc::new(a, b).expect("not opposite").angle * RE_WGS84 / 2.0 * 1.001
}

// The example of table 1 of KML 2.2: the line along 30 N from 135 W to 80 W. The middle
// of the straight line lies at 107.5 W, and its latitude put on the ground along the
// line through the middle of the Earth is atan(tan 30 / cos 27.5). The ECEF numbers
// are that place on the ellipsoid. The angle between the two ends in the space of the
// unit sphere is 0.823474 rad, so the line is 5,252.2 km of the equatorial radius and
// 5,253 pieces of 1 km, which are 5,254 points.
#[test]
fn a_line_takes_the_middle_through_the_earth() {
    let ends = [[-135.0, 30.0], [-80.0, 30.0]];
    let parts = line(&ends, halves(ends[0], ends[1]));
    assert_eq!((parts.len(), parts[0].len()), (1, 3));
    let [lon, lat] = degrees(parts[0][1]);
    assert!((lon + 107.5).abs() < 1e-9, "{lon}");
    assert!((lat - 33.059_872_469_697).abs() < 1e-9, "{lat}");
    assert_near(
        parts[0][1],
        [-1_609_033.248, -5_103_201.486, 3_459_525.654],
        1e-3,
    );
    assert_eq!(pieces(&ends, Rule::Line, PIECE_M), 5_254);
    assert_eq!(line(&ends, PIECE_M)[0].len(), 5_254);
}

// The short way from 170 E to 170 W goes over 180: its middle is the point of the
// equator at 180, which has x = -radius.
#[test]
fn a_line_goes_the_short_way_over_the_date_line() {
    let ends = [[170.0, 0.0], [-170.0, 0.0]];
    let parts = line(&ends, halves(ends[0], ends[1]));
    assert_near(parts[0][1], [-RE_WGS84, 0.0, 0.0], 1e-6);
    assert!(line(&ends, PIECE_M)[0].iter().all(|p| p[0] < 0.0));
}

// Between two opposite places no way is shorter than another.
#[test]
fn a_line_between_opposite_places_is_broken() {
    let ends = [[0.0, 0.0], [180.0, 0.0]];
    let parts = line(&ends, PIECE_M);
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|part| part.len() == 1));
    assert!(parts.concat().iter().flatten().all(|v| v.is_finite()));
    assert_eq!(pieces(&ends, Rule::Line, PIECE_M), 2);
}

// 500 m on the equator is the angle 500 / radius, in degrees.
#[test]
fn a_short_line_is_one_piece() {
    let east = (500.0 / RE_WGS84).to_degrees();
    for ends in [[[10.0, 50.0], [10.0, 50.0]], [[0.0, 0.0], [east, 0.0]]] {
        assert_eq!(line(&ends, PIECE_M)[0].len(), 2, "{ends:?}");
        assert_eq!(pieces(&ends, Rule::Line, PIECE_M), 2, "{ends:?}");
    }
    assert!(line(&[], PIECE_M).is_empty());
    assert_eq!(pieces(&[], Rule::Line, PIECE_M), 0);
}

fn view(lat_deg: f64, lon_deg: f64, width_m: f64) -> Projection {
    let camera = Camera {
        lat: lat_deg.to_radians(),
        lon: lon_deg.to_radians(),
        width_m,
    };
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 620.0));
    Projection::new(camera, rect)
}

// Table 2 of KML 2.2: the border from (0, 60) to (30, 60) is the parallel of 60, where
// the great circle would reach 60.85 in the middle. One degree of longitude there is
// half of 111,320 m, so 30 degrees are 1,669.8 km and 1,670 pieces of 1 km, there and
// back again.
#[test]
fn a_border_stays_on_its_parallel() {
    let ring = [[0.0, 60.0], [30.0, 60.0]];
    let points = border(&ring, PIECE_M);
    assert_eq!(points.len(), 2 * 1_670);
    assert_eq!(pieces(&ring, Rule::Border, PIECE_M), points.len());
    for p in points {
        let [_, lat] = degrees(p);
        assert!((lat - 60.0).abs() < 1e-9, "{lat}");
    }
}

// 170 to -170 is 20 degrees over the date line; -180 to 180 is all 360 degrees. The
// lengths are those degrees times cos 5 and cos 0 times 111,320 m.
#[test]
fn a_border_takes_the_short_step_and_keeps_a_full_turn() {
    let ring = [[170.0, 5.0], [-170.0, 5.0]];
    let points = border(&ring, PIECE_M);
    assert_eq!(points.len(), 2 * 2_218);
    assert!(points.iter().all(|&p| degrees(p)[0].abs() > 169.999));
    let ring = [[-180.0, 0.0], [180.0, 0.0]];
    let points = border(&ring, PIECE_M);
    assert_eq!(points.len(), 2 * 40_076);
    for lon in [-90.0, 0.0, 90.0] {
        assert!(points.iter().any(|&p| (degrees(p)[0] - lon).abs() < 0.01));
    }
}

// By hand: whole turns of 360 are taken away from a step over 180, and what is left
// goes the short way round: 700 - 2 * 360 = -20, 540 - 360 = 180, 400 - 360 = 40, and
// 720 is whole turns only.
#[test]
fn a_step_over_half_a_turn_loses_its_whole_turns() {
    for (step, expected) in [
        (20.0, 20.0),
        (180.0, 180.0),
        (-180.0, -180.0),
        (340.0, -20.0),
        (-340.0, 20.0),
        (360.0, 360.0),
        (-360.0, -360.0),
        (400.0, 40.0),
        (540.0, 180.0),
        (-540.0, -180.0),
        (700.0, -20.0),
        (-700.0, 20.0),
        (720.0, 360.0),
    ] {
        assert_eq!(longitude_step(0.0, step), expected, "{step}");
    }
}

// A ring that repeats its first place gives no point twice, and a ring of no places
// gives none. With long pieces each degree of longitude still has one.
#[test]
fn a_border_has_a_piece_for_each_degree() {
    let ring = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 0.0]];
    assert_eq!(border(&ring, 1e12).len(), 10 + 1 + 10);
    assert_eq!(pieces(&ring, Rule::Border, 1e12), 21);
    assert!(border(&[], PIECE_M).is_empty());
}

// Seen from over (0, 0) the whole equator goes behind the Earth and comes back. The
// eye at the distance d from the middle sees the equator up to the longitude
// acos(radius / d); both parts end there, within one piece of 100 km.
#[test]
fn a_line_behind_the_earth_is_broken_at_the_horizon() {
    let projection = view(0.0, 0.0, 22_000_000.0);
    let points = line(
        &[[0.0, 0.0], [120.0, 0.0], [-120.0, 0.0], [0.0, 0.0]],
        100_000.0,
    );
    let parts = visible(&projection, &points[0], false, 1.5);
    assert_eq!(parts.len(), 2);
    let limit = (RE_WGS84 / projection.eye()[0]).acos().to_degrees();
    let piece = (100_000.0 / RE_WGS84).to_degrees();
    let x = |lon: f64| projection.plane(on_ellipsoid([lon, 0.0])).expect("seen")[0];
    let ends = [parts[0].last().unwrap()[0], parts[1][0][0]];
    for (end, side) in ends.into_iter().zip([1.0, -1.0]) {
        let slack = (x(side * limit) - x(side * (limit - piece))).abs();
        assert!((end - x(side * limit)).abs() <= slack + 1e-6, "{end}");
    }
}

// A view of 100 m, and a line along the equator of 3,000 km through its middle: one
// part, cut 10 points outside of the view, which is 1,000 points wide.
#[test]
fn a_long_line_is_cut_at_the_view() {
    let projection = view(0.0, 0.0, 100.0);
    let points = line(&[[-13.5, 0.0], [13.5, 0.0]], PIECE_M);
    let parts = visible(&projection, &points[0], false, 1.5);
    assert_eq!(parts.len(), 1);
    let part = &parts[0];
    assert!(
        part.iter()
            .all(|p| p[0].abs() <= 510.0 && p[1].abs() <= 320.0)
    );
    assert!((part[0][0] + 510.0).abs() < 1e-6 && (part.last().unwrap()[0] - 510.0).abs() < 1e-6);
}

// A ring that is all in front comes back to its start; one that goes behind the Earth
// keeps the part over its start whole.
#[test]
fn a_closed_ring_comes_back_to_its_start() {
    let projection = view(0.0, 0.0, 22_000_000.0);
    let near = border(
        &[[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]],
        PIECE_M,
    );
    let parts = visible(&projection, &near, true, 1.5);
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].first(), parts[0].last());
    let around = border(&[[0.0, 20.0], [120.0, 20.0], [-120.0, 20.0]], 100_000.0);
    assert_eq!(visible(&projection, &around, true, 1.5).len(), 1);
}
