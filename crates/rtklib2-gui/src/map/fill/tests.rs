use eframe::egui::{Pos2, Rect, Vec2};

use super::*;
use crate::map::path::{PIECE_M, on_ellipsoid};
use crate::map::projection::Camera;
use crate::map::projection::tests::Random;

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
    sweep(&rings, &mut Budget::default())
        .expect("swept")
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
    assert_covered(&[], 0.0);
}

// 2,000 sides that run nearly across each other have millions of crossings: the sweep
// ends at its limit of work with no answer. So does the fill of an area with such a
// border, and a square that lies out of the view gives an empty answer.
#[test]
fn a_border_with_too_many_crossings_is_not_filled() {
    let ring: Vec<_> = (0..2_001)
        .map(|i| {
            let angle = std::f64::consts::PI * 2.0 * f64::from(i * 1_000 % 2_001) / 2_001.0;
            [500.0 * angle.cos(), 300.0 * angle.sin()]
        })
        .collect();
    assert!(sweep(&[ring], &mut Budget::default()).is_none());
    let square = area(&rectangle(10.0, 40.0, 20.0, 50.0), &[]);
    let out_of_view = view([-90.0, 0.0], 1_000.0);
    assert!(filled(&out_of_view, &square).is_empty());
}

// Seen from far above (0, 0), the places 100 E on the equator and 100 W at 10 N are
// both hidden, 170 degrees of the edge apart: atan2(sin 10, -cos 10 sin 100) is 169.8
// degrees. Each side between them adds 169 points at a degree each, so 500 sides fit
// into the 100,000 points and 1,200 sides do not.
#[test]
fn a_border_to_and_fro_behind_the_earth_is_not_filled() {
    let projection = view([0.0, 0.0], 22_000.0);
    let ends = [[100.0, 0.0], [-100.0, 10.0]].map(on_ellipsoid);
    for (sides, fits) in [(500, true), (1_200, false)] {
        let area = Area {
            borders: vec![(0..sides).map(|i| ends[i % 2]).collect()],
            rings: Vec::new(),
        };
        let slabs = fill(&projection, &area, 1.5, &mut Budget::default());
        assert_eq!(slabs.is_some(), fits, "{sides}");
    }
}

// Two areas share one budget that holds the work of the first one and half of it.
#[test]
fn a_used_up_budget_leaves_the_next_area_unfilled() {
    let square = area(&rectangle(10.0, 40.0, 20.0, 50.0), &[]);
    let projection = view([15.0, 45.0], 3_000.0);
    let mut budget = Budget::default();
    assert!(fill(&projection, &square, 1.5, &mut budget).is_some());
    let used = DRAWING_WORK_MAX - budget.work;
    budget.work = used + used / 2;
    assert!(fill(&projection, &square, 1.5, &mut budget).is_some_and(|s| !s.is_empty()));
    assert!(fill(&projection, &square, 1.5, &mut budget).is_none());
    assert!(fill(&projection, &square, 1.5, &mut budget).is_none());
}

/// The size of the made-up view in points.
const SIZE: Vec2 = Vec2::new(1000.0, 620.0);

/// The view over `[longitude, latitude]` of `width_km`.
fn view([lon, lat]: [f64; 2], width_km: f64) -> Projection {
    let camera = Camera {
        lat: lat.to_radians(),
        lon: lon.to_radians(),
        width_m: width_km * 1_000.0,
    };
    Projection::new(camera, Rect::from_min_size(Pos2::ZERO, SIZE))
}

/// How many trapezoids hold the point of the plane.
fn covering(slabs: &[Slab], [x, y]: [f64; 2]) -> usize {
    slabs
        .iter()
        .filter(|s| {
            let t = (y - s.y[0]) / (s.y[1] - s.y[0]);
            let side = |ends: [f64; 2]| ends[0] + (ends[1] - ends[0]) * t;
            y >= s.y[0] && y < s.y[1] && x >= side(s.left) && x < side(s.right)
        })
        .count()
}

/// The trapezoids of an area that has a whole budget for itself.
fn filled(projection: &Projection, area: &Area) -> Vec<Slab> {
    fill(projection, area, 1.5, &mut Budget::default()).expect("filled")
}

/// Asserts which places the fill of `area` covers in a view, each named by longitude
/// and latitude and seen from there, and that no trapezoid goes past the globe.
fn assert_drawn(area: &Area, projection: &Projection, drawn: &[[f64; 2]], empty: &[[f64; 2]]) {
    let slabs = filled(projection, area);
    for (places, expected) in [(drawn, 1), (empty, 0)] {
        for &at in places {
            let p = on_ellipsoid(at);
            assert!(projection.horizon(p) > 0.0, "{at:?} is hidden");
            let place = projection.plane(p).expect("seen");
            assert_eq!(covering(&slabs, place), expected, "{at:?}");
        }
    }
    for slab in &slabs {
        for i in 0..2 {
            for x in [slab.left[i], slab.right[i]] {
                // A little inside: a corner on the edge of the globe rounds either way.
                let corner = [x * 0.999, slab.y[i] * 0.999];
                let ground = projection.ground_at(projection.screen(corner));
                assert!(ground.is_some(), "{slab:?}");
            }
        }
    }
}

// Places named by hand: in and out of the rectangles of longitude and latitude that the
// areas are.
#[test]
fn rectangles_with_holes_and_over_the_date_line_are_filled() {
    let at = [15.0, 45.0];
    assert_drawn(
        &holed(),
        &view(at, 3_000.0),
        &[[11.0, 45.0], [19.0, 45.0], [15.0, 41.0]],
        &[[15.0, 45.0], [5.0, 45.0], [25.0, 45.0]],
    );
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
        let area = area(&ring, &[]);
        assert_drawn(
            &area,
            &view([180.0, 0.0], 6_000.0),
            &[[180.0, 0.0], [175.0, 5.0], [-175.0, -5.0]],
            &[[165.0, 0.0], [-165.0, 0.0]],
        );
        assert_drawn(
            &area,
            &view([0.0, 0.0], 22_000.0),
            &[],
            &[[0.0, 0.0], [60.0, 0.0], [-60.0, 20.0]],
        );
    }
    for west in [-180.0, 0.0] {
        assert_drawn(
            &world(west),
            &view([10.0, 47.0], 22_000.0),
            &[[-20.0, 20.0], [40.0, 0.0], [10.0, 70.0]],
            &[[10.0, 48.0]],
        );
        assert_drawn(
            &world(west),
            &view([-150.0, -30.0], 22_000.0),
            &[[-150.0, -30.0], [-100.0, -30.0], [160.0, -10.0]],
            &[],
        );
    }
}

// The cap north of 66.5 N, seen from above the pole, from the side and from
// the far side.
#[test]
fn a_cap_over_the_pole_is_filled() {
    assert_drawn(
        &cap(),
        &view([0.0, 90.0], 12_000.0),
        &[[0.0, 89.0], [90.0, 70.0]],
        &[[0.0, 60.0], [180.0, 60.0]],
    );
    assert_drawn(
        &cap(),
        &view([0.0, 20.0], 22_000.0),
        &[[0.0, 80.0]],
        &[[0.0, 60.0], [0.0, 0.0]],
    );
    assert_drawn(
        &cap(),
        &view([0.0, -80.0], 22_000.0),
        &[],
        &[[0.0, -80.0], [90.0, -40.0]],
    );
}

// The half of the world from 90 W to 90 E, by its longitudes.
#[test]
fn half_of_the_world_is_filled_up_to_its_borders() {
    let half = area(&rectangle(-90.0, -90.0, 90.0, 90.0), &[]);
    assert_drawn(
        &half,
        &view([90.0, 0.0], 22_000.0),
        &[[60.0, 0.0], [85.0, 40.0]],
        &[[120.0, 0.0], [95.0, -40.0]],
    );
    assert_drawn(
        &half,
        &view([0.0, 0.0], 22_000.0),
        &[[0.0, 0.0], [60.0, 30.0], [-60.0, -30.0]],
        &[],
    );
    assert_drawn(
        &half,
        &view([180.0, 0.0], 22_000.0),
        &[],
        &[[180.0, 0.0], [120.0, 0.0]],
    );
}

// The ring that crosses itself in the middle has a triangle to the west and one to
// the east of the crossing, and nothing above and below it.
#[test]
fn an_area_that_crosses_itself_has_empty_parts() {
    let ring = [[0.0, 0.0], [20.0, 20.0], [20.0, 0.0], [0.0, 20.0]];
    assert_drawn(
        &area(&ring, &[]),
        &view([10.0, 10.0], 4_000.0),
        &[[3.0, 10.0], [17.0, 10.0], [9.0, 10.0]],
        &[[10.0, 3.0], [10.0, 17.0], [10.0, 9.0]],
    );
}

/// The border lies nearer than this to a place that is not checked (points).
const NEAR_BORDER_PT: f64 = 2.0;

/// Whether the ground under the point of the plane lies in the area; `false` beside the
/// globe.
fn on_area(area: &Area, projection: &Projection, at: [f64; 2]) -> bool {
    projection
        .ground_at(projection.screen(at))
        .is_some_and(|g| area.contains([g.longitude_rad(), g.latitude_rad()].map(f64::to_degrees)))
}

/// Whether a border of the area, or the edge of the globe, lies near the point: the
/// answer of [`on_area`] changes on a circle of [`NEAR_BORDER_PT`] around it.
fn near_border(area: &Area, projection: &Projection, [x, y]: [f64; 2]) -> bool {
    let here = on_area(area, projection, [x, y]);
    (0..16).any(|i| {
        let (sin, cos) = (std::f64::consts::TAU * f64::from(i) / 16.0).sin_cos();
        let at = [x + NEAR_BORDER_PT * cos, y + NEAR_BORDER_PT * sin];
        on_area(area, projection, at) != here
    })
}

/// A made-up point of the plane inside the view.
fn made_up_point(random: &mut Random) -> [f64; 2] {
    let mut share = || f64::from(random.next()) - 0.5;
    [share() * f64::from(SIZE.x), share() * f64::from(SIZE.y)]
}

/// Checks the fill at `count` made-up places against [`Area::contains`] of the ground
/// there, which shares with the fill the choice of the edge ring and the way round a
/// longitude. So the places named by hand above are needed too. No place may lie in two
/// trapezoids. Returns how many places were inside and far from every border.
fn check_places(area: &Area, projection: &Projection, random: &mut Random, count: usize) -> usize {
    let slabs = filled(projection, area);
    assert!(slabs.iter().all(|s| {
        let numbers = [s.y, s.left, s.right];
        numbers.iter().flatten().all(|v| v.is_finite())
    }));
    let mut inside = 0;
    for _ in 0..count {
        let at = made_up_point(random);
        let covered = covering(&slabs, at);
        assert!(covered <= 1, "{at:?}");
        if !near_border(area, projection, at) {
            let expected = on_area(area, projection, at);
            assert_eq!(covered == 1, expected, "{at:?}");
            inside += usize::from(expected);
        }
    }
    inside
}

// Seen from near the north pole the whole world is all of the globe; only the sky
// in the corners is empty. The seam of the border runs right behind the Earth.
#[test]
fn the_whole_world_fills_the_globe_and_not_the_sky() {
    let whole = area(&rectangle(-180.0, -90.0, 180.0, 90.0), &[]);
    let projection = view([0.0, 89.0], 20_000.0);
    assert_drawn(&whole, &projection, &[[139.9, 49.9]], &[]);
    let mut random = Random(1);
    let inside = check_places(&whole, &projection, &mut random, 5_000);
    assert!(inside > 1_500, "{inside}");
    let slabs = filled(&projection, &whole);
    let corner = [-490.0, 300.0];
    assert!(!on_area(&whole, &projection, corner));
    assert_eq!(covering(&slabs, corner), 0);
}

// Made-up places of the areas above and of a strip 0.01 degrees high, in 15 views.
#[test]
fn the_fill_agrees_with_the_areas_in_many_views() {
    let strip = rectangle(0.0, 45.0, 30.0, 45.01);
    let crossed = [[0.0, 0.0], [20.0, 20.0], [20.0, 0.0], [0.0, 20.0]];
    let areas = [
        holed(),
        area(&rectangle(170.0, -10.0, -170.0, 10.0), &[]),
        world(-180.0),
        cap(),
        area(&rectangle(-90.0, -90.0, 90.0, 90.0), &[]),
        area(&crossed, &[]),
        area(&rectangle(-180.0, -90.0, 180.0, 90.0), &[]),
        area(&strip, &[]),
    ];
    let views = [
        ([8.0, 47.0], 20_000.0),
        ([10.0, 20.0], 22_000.0),
        ([8.0, 47.0], 6_000.0),
        ([179.0, 0.0], 22_000.0),
        ([175.0, -41.0], 5_000.0),
        ([0.0, 89.0], 20_000.0),
        ([30.0, -85.0], 20_000.0),
        ([8.0, 47.0], 200.0),
        ([15.0, 45.0], 1_000.0),
        ([-4.0, -37.0], 22_000.0),
        ([10.0, 10.0], 3_000.0),
        ([0.0, 90.0], 20_000.0),
        ([0.0, -90.0], 20_000.0),
        ([0.0, 0.0], 22_000.0),
        ([180.0, 0.0], 22_000.0),
    ];
    let mut random = Random(2);
    let mut inside = 0;
    for area in &areas {
        for (at, width) in views {
            inside += check_places(area, &view(at, width), &mut random, 200);
        }
    }
    assert!(inside > 3_000, "{inside}");
}

// Rings of 3 to 12 made-up places, with long sides that cross each other and go around
// the poles, each in one made-up view.
#[test]
fn made_up_rings_are_filled_as_they_count() {
    let mut random = Random(3);
    let mut inside = 0;
    for _ in 0..300 {
        let corners = 3 + (random.next() * 10.0) as usize;
        let ring: Vec<_> = (0..corners)
            .map(|_| {
                let mut share = || f64::from(random.next()) - 0.5;
                [share() * 360.0, share() * 180.0]
            })
            .collect();
        // Longer pieces than usual: the made-up sides are very long.
        let area = Area::new(&ring, &[], 100_000.0);
        let at = [
            f64::from(random.next()) * 360.0 - 180.0,
            f64::from(random.next()) * 180.0 - 90.0,
        ];
        let width = 1_000.0 * 22f64.powf(f64::from(random.next()));
        let projection = view(at, width);
        inside += check_places(&area, &projection, &mut random, 40);
        let mut steps = EDGE_STEPS_MAX;
        let points: usize = screen_rings(&projection, &area, 1.5, &mut steps)
            .expect("few steps")
            .iter()
            .map(Vec::len)
            .sum();
        let slabs = filled(&projection, &area).len();
        assert!(slabs <= 8 * points, "{slabs} {points}");
    }
    assert!(inside > 1_000, "{inside}");
}

// With nothing left of the budget an area out of the view still gets its empty answer,
// and one in the view gets none.
#[test]
fn a_used_up_budget_still_answers_for_an_area_out_of_view() {
    let square = area(&rectangle(10.0, 40.0, 20.0, 50.0), &[]);
    let mut budget = Budget {
        work: 0,
        edge_steps: EDGE_STEPS_MAX,
    };
    let away = view([-90.0, 0.0], 1_000.0);
    assert!(fill(&away, &square, 1.5, &mut budget).is_some_and(|s| s.is_empty()));
    let over = view([15.0, 45.0], 3_000.0);
    assert!(fill(&over, &square, 1.5, &mut budget).is_none());
}
