use rtklib2_core::coord::{EnuVector, Geodetic, enu_to_ecef, geodetic_to_ecef};

use super::*;
use crate::track::{SolutionKind, TrackPoint};

fn midnight() -> Time {
    Time::from_gps_week(1316, 518_400.0).expect("a time")
}

/// A point `east` metres from 35 deg north, 139 deg east, at `second` after [`midnight`].
fn point(second: f64, east: f64) -> TrackPoint {
    let start = Geodetic::from_raw([35.0_f64.to_radians(), 139.0_f64.to_radians(), 60.0]);
    let from = geodetic_to_ecef(&start).into_array();
    let offset = enu_to_ecef(&start, &EnuVector::from_raw([east, 0.0, 0.0])).into_array();
    let ecef = std::array::from_fn(|i| from[i] + offset[i]);
    TrackPoint::new(Some(midnight() + second), ecef, SolutionKind::Fix)
}

/// A track of `count` points, one a second, `east` metres from the start.
fn track(count: u32, east: f64) -> Arc<Points> {
    let mut points = Points::default();
    for second in 0..count {
        points.push(point(f64::from(second), east));
    }
    Arc::new(points)
}

fn of<'a>(id: u64, name: &'a str, revision: u64, points: &Arc<Points>) -> Of<'a> {
    Of {
        origin: TrackOrigin::File(id),
        name,
        id,
        revision,
        points: Arc::clone(points),
        heights: Some(Heights::Ellipsoid),
    }
}

/// Updates until no work runs, and gives the texts of the last update.
fn settle(against: &mut Against, tracks: &[Of<'_>], reference: usize, now: Instant) -> Listed {
    let ctx = egui::Context::default();
    for _ in 0..1_000 {
        let listed = against.update(tracks, Some(With::Track(reference)), now, &ctx);
        if against.job.is_none() {
            return listed;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the work does not end");
}

fn number(listed: &Listed, id: u64) -> Option<&str> {
    listed.rows.get(&TrackOrigin::File(id))?.number.as_deref()
}

#[test]
fn a_track_that_grows_is_computed_again_after_a_wait() {
    // The time that each work counts as taken, and the runs in 10 s.
    for (took, most) in [(0.1, 5), (1.0, 1)] {
        let mut against = Against {
            took_set: Some(Duration::from_secs_f64(took)),
            ..Against::default()
        };
        let reference = track(200, 0.0);
        let mut live = Points::default();
        let start = Instant::now();
        for tick in 0..100_u32 {
            live.push(point(f64::from(tick) / 10.0, 1.0));
            let grown = Arc::new(live.clone());
            let tracks = [
                of(1, "reference", 0, &reference),
                of(2, "live", u64::from(tick) + 1, &grown),
            ];
            let now = start + Duration::from_millis(100) * tick;
            let listed = settle(&mut against, &tracks, 0, now);
            assert_eq!(
                number(&listed, 2),
                Some("1.00 m"),
                "taken {took} s, tick {tick}"
            );
        }
        assert!(
            against.runs <= most,
            "runs with {took} s taken: {}",
            against.runs
        );
        assert!(
            against.runs >= most.min(2),
            "runs with {took} s taken: {}",
            against.runs
        );
    }
}

#[test]
fn a_change_of_the_reference_never_shows_a_number_of_the_old_one() {
    let [one, other, third] = [track(10, 0.0), track(10, 1.0), track(10, 3.0)];
    let tracks = [
        of(1, "track", 0, &one),
        of(2, "near", 0, &other),
        of(3, "far", 0, &third),
    ];
    let mut against = Against::default();
    let ctx = egui::Context::default();
    let now = Instant::now();
    // The work against the second track is done but not taken.
    against.update(&tracks, Some(With::Track(1)), now, &ctx);
    std::thread::sleep(Duration::from_millis(200));
    for _ in 0..3 {
        let listed = against.update(&tracks, Some(With::Track(2)), now, &ctx);
        let got = number(&listed, 1);
        assert!(matches!(got, Some("computing" | "3.00 m")), "{got:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
    let listed = settle(&mut against, &tracks, 2, now);
    assert_eq!(number(&listed, 1), Some("3.00 m"));
    assert_eq!(number(&listed, 2), Some("2.00 m"));
    assert_eq!(number(&listed, 3), Some("reference"));
    assert_eq!(
        listed.note,
        "Numbers: 95% of the horizontal distances to far, at the same moments.",
    );
}

// A new track of the same origin does not show the number of the one before.
#[test]
fn a_new_track_of_an_origin_starts_without_a_number() {
    let [reference, first, second] = [track(10, 0.0), track(10, 1.0), track(10, 3.0)];
    let mut against = Against::default();
    let now = Instant::now();
    let tracks = [of(1, "a", 0, &reference), of(2, "b", 0, &first)];
    settle(&mut against, &tracks, 0, now);
    let mut new = of(5, "b", 0, &second);
    new.origin = TrackOrigin::File(2);
    let tracks = [of(1, "a", 0, &reference), new];
    let listed = against.update(
        &tracks,
        Some(With::Track(0)),
        now,
        &egui::Context::default(),
    );
    assert_eq!(number(&listed, 2), Some("computing"), "a new track");
}

// Points without a time, and with a time that goes back, are left out of the work.
#[test]
fn points_without_a_time_or_that_go_back_are_left_out() {
    let mut points = Points::default();
    for (second, east) in [(0.0, 1.0), (1.0, 1.0), (0.5, 50.0), (2.0, 1.0)] {
        points.push(point(second, east));
    }
    points.push(TrackPoint::new(None, [0.0; 3], SolutionKind::Fix));
    let kept = in_order(Arc::new(points));
    let times: Vec<f64> = kept
        .points()
        .filter_map(TrackPoint::time)
        .map(|time| time - midnight())
        .collect();
    assert_eq!(times, [0.0, 1.0, 2.0]);
    assert_eq!(kept.len(), 3);
    let same = track(3, 0.0);
    assert!(Arc::ptr_eq(&in_order(Arc::clone(&same)), &same));
}

// Heights of unknown kind give no Up in the hover.
#[test]
fn up_is_none_in_the_hover_when_the_heights_cannot_be_compared() {
    let [reference, other] = [track(10, 0.0), track(10, 1.0)];
    let mut unknown = of(2, "b", 0, &other);
    unknown.heights = None;
    let tracks = [of(1, "a", 0, &reference), unknown];
    let listed = settle(&mut Against::default(), &tracks, 0, Instant::now());
    let hover = &listed.rows[&TrackOrigin::File(2)].hover;
    assert!(hover.contains("10 moments"), "{hover}");
    assert!(hover.contains("Up none"), "{hover}");
    assert!(hover.contains("East 1.000 m, North 0.000 m"), "{hover}");
    assert!(hover.ends_with(WHOLE_TEXT), "{hover}");
}

// From 100 km on a number says its unit, which is then not said twice; below, metres.
#[test]
fn the_hover_says_each_unit_once() {
    let summary = |value: f64| Summary {
        mean: [value; 3],
        std_dev: Some([0.0; 3]),
        rms: [value; 3],
        horizontal_95: value,
    };
    for (value, wanted) in [(123_456.0, "123 km"), (1_105.9, "1,105.9 m")] {
        let outcome = Outcome {
            moments: 2,
            apart_s: 0.0,
            summary: Some(summary(value)),
            up: true,
        };
        let hover = numbers_hover("a", &outcome);
        for line in [
            format!("moments: {wanted}\n"),
            format!("Mean: East {wanted}, North {wanted}, Up {wanted}\n"),
        ] {
            assert!(hover.contains(&line), "{hover}");
        }
        assert!(!hover.contains("km m"), "{hover}");
    }
}

#[test]
fn work_that_has_failed_says_not_computed() {
    let points = track(3, 0.0);
    let tracks = [of(1, "a", 0, &points), of(2, "b", 0, &points)];
    let now = Instant::now();
    let mut against = Against {
        reference: Some(Reference::Track(1)),
        ..Against::default()
    };
    // Work that ends without a result: the panic hook is left out, so nothing is printed.
    let job = Job::start(
        "list-numbers",
        |_| std::panic::resume_unwind(Box::new("the work fails on purpose")),
        || (),
    );
    against.job = Some(Running {
        id: 2,
        revisions: [0, 0],
        job,
    });
    let ctx = egui::Context::default();
    let mut listed = against.update(&tracks, Some(With::Track(0)), now, &ctx);
    while number(&listed, 2) == Some("computing") {
        std::thread::sleep(Duration::from_millis(1));
        listed = against.update(&tracks, Some(With::Track(0)), now, &ctx);
    }
    assert_eq!(number(&listed, 2), Some("not computed"));
    let hover = &listed.rows[&TrackOrigin::File(2)].hover;
    assert_eq!(
        hover,
        "The distances to the reference could not be computed."
    );
}

// Two epochs of one moment are a little apart: the hover says how far.
#[test]
fn the_hover_says_the_longest_time_between_two_epochs() {
    let reference = track(10, 0.0);
    let mut late = Points::default();
    for second in 0..10 {
        late.push(point(f64::from(second) + 0.004, 1.0));
    }
    let late = Arc::new(late);
    let tracks = [of(1, "a", 0, &reference), of(2, "b", 0, &late)];
    let listed = settle(&mut Against::default(), &tracks, 0, Instant::now());
    let hover = &listed.rows[&TrackOrigin::File(2)].hover;
    assert!(
        hover.contains("Longest time between the two epochs of a moment: 0.004 s"),
        "{hover}"
    );
}
