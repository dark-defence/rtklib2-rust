//! Tests of the scale of the slider on made-up times. The places are the lengths of the
//! pieces and empty times of each case, over their sum.

use super::*;

/// How far a place may be from its value.
const PLACE_TOLERANCE: f64 = 1e-9;

/// How far a time may be after the way to a place and back, in s.
const TIME_TOLERANCE_S: f64 = 1e-6;

/// The moments in the pieces for which the way back is taken.
const MOMENTS: usize = 100;

fn start() -> Time {
    Time::from_gps_week(1316, 518_400.0).expect("a time")
}

fn scale(spans: &[[f64; 2]]) -> Option<TimeScale> {
    let spans: Vec<[Time; 2]> = spans.iter().map(|span| span.map(|t| start() + t)).collect();
    TimeScale::new(&spans)
}

/// Checks the places of the moments of `places`, and the way back from a place to its
/// time.
#[track_caller]
fn check(spans: &[[f64; 2]], places: &[(f64, f64)]) -> TimeScale {
    let got = scale(spans).expect("a scale");
    for &(time, place) in places {
        let at = got.place(start() + time);
        assert!((at - place).abs() < PLACE_TOLERANCE, "{time}: {at}");
    }
    let pieces = got.pieces();
    for i in 0..MOMENTS {
        let piece = &pieces[i % pieces.len()];
        let inside = (i as f64 + 0.5) / MOMENTS as f64;
        let time = piece.span[0] + inside * (piece.span[1] - piece.span[0]);
        let back = got.time(got.place(time));
        assert!((back - time).abs() < TIME_TOLERANCE_S, "{}", back - time);
    }
    got
}

#[track_caller]
fn times(scale: &TimeScale, places: &[(f64, f64)]) {
    for &(place, time) in places {
        let at = scale.time(place) - start();
        assert!((at - time).abs() < TIME_TOLERANCE_S, "{place}: {at}");
    }
}

#[test]
fn a_long_empty_time_is_drawn_short() {
    let got = check(
        &[[0.0, 1000.0], [87_400.0, 90_400.0]],
        &[
            (500.0, 0.122549020),
            (1000.0, 0.245098039),
            (44_200.0, 0.254901961),
            (87_400.0, 0.264705882),
            (90_400.0, 1.0),
        ],
    );
    times(&got, &[(0.25, 22_600.0), (0.5, 88_360.0)]);
    times(&got, &[(-1.0, 0.0), (2.0, 90_400.0)]);
    assert_eq!(got.place(start() - 5.0), 0.0);
    assert_eq!(got.place(start() + 100_000.0), 1.0);
}

#[test]
fn a_short_piece_is_drawn_longer() {
    check(
        &[[20_000.0, 20_010.0], [0.0, 10_000.0]],
        &[(20_000.0, 0.990281836), (20_005.0, 0.995140918)],
    );
}

#[test]
fn layers_that_meet_are_one_piece_and_one_epoch_has_room() {
    let got = check(
        &[[0.0, 600.0], [300.0, 900.0], [905.0, 905.0]],
        &[
            (300.0, 0.328227571),
            (900.0, 0.984682713),
            (905.0, 0.990153173),
        ],
    );
    assert_eq!(got.pieces().len(), 2);
    // Spans that only touch are one piece too, in either order of their ends.
    let touching = scale(&[[10.0, 0.0], [10.0, 20.0]]).expect("a scale");
    assert_eq!(touching.pieces().len(), 1);
}

#[test]
fn a_short_empty_time_keeps_its_length() {
    check(
        &[[0.0, 1000.0], [1005.0, 2000.0]],
        &[(1000.0, 0.5), (1005.0, 0.5025)],
    );
}

#[test]
fn two_single_epochs_are_at_both_ends() {
    let got = check(&[[5.0, 5.0], [100.0, 100.0]], &[(5.0, 0.0), (100.0, 1.0)]);
    // Half of the way is half of the empty time.
    times(&got, &[(0.0, 5.0), (0.5, 52.5), (1.0, 100.0)]);
}

#[test]
fn one_moment_or_no_layer_has_no_scale() {
    assert!(scale(&[]).is_none());
    assert!(scale(&[[5.0, 5.0]]).is_none());
    assert!(scale(&[[5.0, 5.0], [5.0, 5.0]]).is_none());
}
