//! Tests of the moment of the cursor on made-up times.

use super::*;

fn midnight() -> Time {
    Time::from_gps_week(1316, 518_400.0).expect("a time")
}

// Epochs each 30 s, then a gap of 600 s.
const TIMES: [f64; 5] = [0.0, 30.0, 60.0, 660.0, 690.0];

fn snapped(at: f64) -> f64 {
    let got = snap(std::iter::once((midnight(), &TIMES[..])), midnight() + at);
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
    let other = [44.0];
    let files = [(midnight(), &TIMES[..]), (midnight(), &other[..])];
    let got = snap(files.into_iter(), midnight() + 45.0).expect("an epoch");
    assert_eq!(got - midnight(), 44.0);
    assert!(snap(std::iter::empty(), midnight()).is_none());
    assert_eq!(nearest(&[], 1.0), None);
}
