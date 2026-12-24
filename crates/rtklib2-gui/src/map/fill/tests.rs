use super::*;
use crate::map::path::PIECE_M;

/// The area inside a ring, with holes.
fn area(outer: &[[f64; 2]], holes: &[&[[f64; 2]]]) -> Area {
    let holes: Vec<_> = holes.iter().map(|hole| hole.to_vec()).collect();
    Area::new(outer, &holes, PIECE_M)
}

/// The four corners of a rectangle of longitude and latitude.
fn rectangle(west: f64, south: f64, east: f64, north: f64) -> [[f64; 2]; 4] {
    [[west, south], [east, south], [east, north], [west, north]]
}

/// The square from 10 to 20 E and 40 to 50 N with a hole in its middle.
fn holed() -> Area {
    let hole = rectangle(13.0, 43.0, 17.0, 47.0);
    area(&rectangle(10.0, 40.0, 20.0, 50.0), &[&hole])
}

/// The ring of 36 places at 66.5 N, from 180 W to 170 E.
fn cap() -> Area {
    let ring: Vec<_> = (0..36)
        .map(|i| [-180.0 + 10.0 * f64::from(i), 66.5])
        .collect();
    area(&ring, &[])
}

/// The whole world, from `west` eastward, with a hole from 0 to 20 E and 40 to 55 N.
fn world(west: f64) -> Area {
    let hole = rectangle(0.0, 40.0, 20.0, 55.0);
    area(&rectangle(west, -90.0, west + 360.0, 90.0), &[&hole])
}

/// Asserts that the places of `inside` lie in the area and those of `outside` do not.
fn assert_places(area: &Area, inside: &[[f64; 2]], outside: &[[f64; 2]]) {
    for &at in inside {
        assert!(area.contains(at), "{at:?}");
    }
    for &at in outside {
        assert!(!area.contains(at), "{at:?}");
    }
}

// A place is inside by the count of crossings in the plane of longitude and latitude:
// the rectangles and their places are read from the numbers. The ring at 66.5 N goes
// all around, so it is closed through the north pole.
#[test]
fn a_place_is_inside_by_the_count_of_crossings() {
    assert_places(
        &holed(),
        &[[11.0, 45.0], [19.0, 45.0], [15.0, 41.0]],
        &[[15.0, 45.0], [5.0, 45.0], [25.0, 45.0]],
    );
    let lons = [-179.0, -45.0, 0.0, 180.0];
    assert_places(&cap(), &lons.map(|l| [l, 89.0]), &lons.map(|l| [l, 60.0]));
}

/// The places in and out of the 20 degrees of longitude over the date line, between
/// 10 S and 10 N.
fn assert_over_the_date_line(area: &Area) {
    assert_places(
        area,
        &[[180.0, 0.0], [175.0, 5.0], [-175.0, -5.0]],
        &[[165.0, 0.0], [-165.0, 0.0], [0.0, 0.0]],
    );
}

// The same 20 degrees written in four ways: from 170 E to 170 W, the last step of one
// ring going over 180 (340 degrees to the other side of 20), and with longitudes past
// 180 in both directions.
#[test]
fn an_area_over_the_date_line_is_the_same_in_each_way_of_writing() {
    for ring in [
        rectangle(170.0, -10.0, -170.0, 10.0),
        [
            [-170.0, -10.0],
            [-170.0, 10.0],
            [170.0, 10.0],
            [170.0, -10.0],
        ],
        rectangle(170.0, -10.0, 190.0, 10.0),
        rectangle(-190.0, -10.0, -170.0, 10.0),
    ] {
        assert_over_the_date_line(&area(&ring, &[]));
    }
}

// 350 to -350 is a step of -700 degrees: without two turns it is +20, so the ring
// lies from 10 W to 10 E.
#[test]
fn a_step_of_nearly_two_turns_is_twenty_degrees() {
    let ring = rectangle(350.0, -10.0, -350.0, 10.0);
    assert_places(
        &area(&ring, &[]),
        &[[0.0, 0.0], [5.0, 0.0]],
        &[[15.0, 0.0], [180.0, 0.0]],
    );
}

// The world from 180 W to 180 E and from 0 to 360 is the same world; its hole is read
// from the numbers.
#[test]
fn the_whole_world_has_its_hole() {
    for west in [-180.0, 0.0] {
        assert_places(
            &world(west),
            &[[-20.0, 20.0], [40.0, 0.0], [10.0, 70.0]],
            &[[10.0, 48.0]],
        );
    }
}

// The known limit of the module: from 180 W to 180 E on one parallel is flat, so the
// cap is not inside.
#[test]
fn a_ring_from_end_to_end_of_a_parallel_fills_no_cap() {
    let ring: Vec<_> = (0..=36)
        .map(|i| [-180.0 + 10.0 * f64::from(i), 66.5])
        .collect();
    assert_places(&area(&ring, &[]), &[], &[[0.0, 89.0], [90.0, 80.0]]);
}

/// The sum of the areas of the trapezoids of flat rings.
fn covered(rings: &[&[[f64; 2]]]) -> f64 {
    let rings: Vec<_> = rings.iter().map(|ring| ring.to_vec()).collect();
    sweep(&rings)
        .iter()
        .map(|s| {
            let width = (s.right[0] - s.left[0] + s.right[1] - s.left[1]) / 2.0;
            width * (s.y[1] - s.y[0])
        })
        .sum()
}

fn assert_covered(rings: &[&[[f64; 2]]], expected: f64) {
    let area = covered(rings);
    assert!((area - expected).abs() < 1e-6, "{area} {expected}");
}

// 100 x 60 less 20 x 10; two triangles of base 10 and height 5; 30 x 30 less 10 x 10.
#[test]
fn a_hole_a_crossing_and_a_walk_to_a_hole_leave_their_parts_empty() {
    let outer = rectangle(0.0, 0.0, 100.0, 60.0);
    assert_covered(&[&outer, &rectangle(20.0, 20.0, 40.0, 30.0)], 5_800.0);
    let bow = [[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]];
    assert_covered(&[&bow], 50.0);
    let walked = [
        [0.0, 0.0],
        [30.0, 0.0],
        [30.0, 30.0],
        [0.0, 30.0],
        [0.0, 0.0],
        [10.0, 10.0],
        [10.0, 20.0],
        [20.0, 20.0],
        [20.0, 10.0],
        [10.0, 10.0],
    ];
    assert_covered(&[&walked], 800.0);
}

// A star of five points drawn in one line, with radius R: the inner corners lie at
// r = R cos 72 / cos 36. The outline has the area 5 R r sin 36 and the pentagon in the
// middle, which is empty, 5/2 r r sin 72.
#[test]
fn a_star_has_an_empty_middle() {
    let radius = 100.0;
    let star: Vec<_> = (0..5)
        .map(|i| {
            let angle = f64::from(90 + 144 * i).to_radians();
            [radius * angle.cos(), radius * angle.sin()]
        })
        .collect();
    let sin = |degrees: f64| degrees.to_radians().sin();
    let cos = |degrees: f64| degrees.to_radians().cos();
    let inner = radius * cos(72.0) / cos(36.0);
    let expected = 5.0 * radius * inner * sin(36.0) - 2.5 * inner * inner * sin(72.0);
    assert!((expected - 7_756.767_522).abs() < 1e-5, "{expected}");
    assert_covered(&[&star], expected);
}

// A border of no height covers nothing, and the same ring twice crosses twice.
#[test]
fn a_flat_ring_and_a_ring_twice_cover_nothing() {
    assert_covered(&[&[[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]]], 0.0);
    let ring = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
    assert_covered(&[&ring, &ring], 0.0);
    assert!(sweep(&[]).is_empty());
}

// 3,000 sides that run nearly across each other have millions of crossings: the sweep
// ends at its limit of work with nothing.
#[test]
fn a_border_with_too_many_crossings_is_not_filled() {
    let ring: Vec<_> = (0..3_001)
        .map(|i| {
            let angle = std::f64::consts::PI * 2.0 * f64::from(i * 1_500 % 3_001) / 3_001.0;
            [500.0 * angle.cos(), 300.0 * angle.sin()]
        })
        .collect();
    assert!(sweep(&[ring]).is_empty());
}
