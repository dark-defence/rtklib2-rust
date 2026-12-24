//! Tests of the search by time in the points of a track, on made-up times.

use super::*;

fn midnight() -> Time {
    Time::from_gps_week(2399, 0.0).expect("a time")
}

/// Points with these times after midnight (s).
fn made(times: impl IntoIterator<Item = Option<f64>>) -> Points {
    let mut points = Points::default();
    for time in times {
        let time = time.map(|t| midnight() + t);
        points.push(TrackPoint::new(time, [0.0; 3], SolutionKind::Single));
    }
    points
}

/// 600 points, one each second.
fn seconds() -> impl Iterator<Item = Option<f64>> {
    (0..600).map(|i| Some(f64::from(i)))
}

/// The index and the time of the epoch nearest to `at`.
fn nearest(points: &Points, at: f64) -> Option<(usize, f64)> {
    let near = points.nearest(midnight() + at)?;
    Some((near.index, near.time - midnight()))
}

fn span(points: &Points) -> Option<[f64; 2]> {
    Some(points.span()?.map(|time| time - midnight()))
}

#[test]
fn the_nearest_epoch_is_found_in_every_block() {
    let points = made(seconds());
    for (at, index) in [
        (0.0, 0),
        (255.4, 255),
        (255.6, 256),
        (256.0, 256),
        (599.0, 599),
        (700.0, 599),
    ] {
        assert_eq!(nearest(&points, at), Some((index, index as f64)), "{at}");
    }
    assert_eq!(span(&points), Some([0.0, 599.0]));
}

#[test]
fn a_point_without_a_time_is_no_epoch() {
    let points = made(seconds().map(|t| t.filter(|&t| t != 300.0)));
    // The earlier one of two at one distance.
    assert_eq!(nearest(&points, 300.0), Some((299, 299.0)));
}

// The times go back by 100 s at point 300, inside the second block: the times 200 to 299
// are there twice.
#[test]
fn times_that_go_back_are_all_searched() {
    let time = |i: u32| f64::from(if i < 300 { i } else { i - 100 });
    let points = made((0..600).map(|i| Some(time(i))));
    for (at, index) in [
        (250.0, 250),
        (299.0, 299),
        (299.4, 299),
        (300.0, 400),
        (420.0, 520),
        (900.0, 599),
    ] {
        assert_eq!(
            nearest(&points, at),
            Some((index, time(index as u32))),
            "{at}"
        );
    }
}

#[test]
fn the_span_is_of_all_points_not_of_the_first_and_the_last() {
    let times = (0..600).map(|i| match i {
        300 => Some(-5.0),
        400 => Some(9_000.0),
        _ => Some(f64::from(i)),
    });
    assert_eq!(span(&made(times)), Some([-5.0, 9_000.0]));
    assert_eq!(span(&made([None, None])), None);
    assert_eq!(span(&Points::default()), None);
}

#[test]
fn the_next_epoch_lies_in_the_asked_direction() {
    let points = made((0..600).map(|i| Some(f64::from(if i < 300 { i } else { i - 100 }))));
    let beside = |at, forward| {
        let time = points.beside(midnight() + at, forward)?;
        Some(time - midnight())
    };
    assert_eq!(beside(299.0, true), Some(300.0));
    assert_eq!(beside(299.0, false), Some(298.0));
    assert_eq!(beside(255.5, true), Some(256.0));
    assert_eq!(beside(499.0, true), None);
    assert_eq!(beside(0.0, false), None);
    assert_eq!(beside(9_000.0, false), Some(499.0));
    assert_eq!(beside(-9.0, true), Some(0.0));
}

#[test]
fn a_block_that_left_gives_no_epoch() {
    let mut points = made(seconds());
    points.drop_oldest_block();
    assert_eq!(nearest(&points, 0.0), Some((0, 256.0)));
    assert_eq!(span(&points), Some([256.0, 599.0]));
}

#[test]
fn the_usual_step_is_counted_again_when_a_block_is_full() {
    assert_eq!(made([Some(0.0)]).step_s(), None);
    assert_eq!(made([Some(0.0), Some(2.0)]).step_s(), Some(2.0));
    // 1,024 points at 1 s and then points at 0.25 s: the newest 1,000 steps decide, and
    // they are counted at the end of a block.
    let times = |fast: u32| {
        let slow = (0..1_024).map(f64::from);
        let fast = (1..=fast).map(|i| 1_023.0 + 0.25 * f64::from(i));
        slow.chain(fast).map(Some)
    };
    assert_eq!(made(times(511)).step_s(), Some(1.0));
    assert_eq!(made(times(768)).step_s(), Some(0.25));
}

// The first block spans the asked time, so it is looked at first, but its points lie far
// from it: the second block holds the answer.
#[test]
fn the_nearest_epoch_can_lie_outside_the_block_that_spans_the_time() {
    let points = made((0..512).map(|i| {
        Some(f64::from(match i {
            0..=254 => i,
            255 => 1_000,
            _ => i + 244,
        }))
    }));
    assert_eq!(nearest(&points, 499.0), Some((256, 500.0)));
}

#[test]
fn a_later_block_can_hold_the_next_epoch() {
    let times = (0..=255).map(|i| 10.0 * f64::from(i)).chain([5.0]);
    let points = made(times.map(Some));
    let next = points.beside(midnight(), true).expect("an epoch");
    assert_eq!(next - midnight(), 5.0);
}
