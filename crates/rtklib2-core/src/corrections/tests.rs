//! Expected values are written by hand from the docs of the types. The variance values
//! follow from the formula of [`RangeAccuracy::variance`].

use super::*;

fn validity(issue: u8) -> Validity {
    Validity::new(Time::from_gps_week(2442, 100.0).unwrap(), 5.0, issue)
}

#[test]
fn variance_of_the_accuracy_index() {
    let cases = [
        (0, 0.15),
        (1, 0.25e-3),
        (7, 1.75e-3),
        (8, 2e-3),
        (9, 2.75e-3),
        (62, 5.4665),
        (63, 5.4665),
        (255, 5.4665),
    ];
    for (index, deviation) in cases {
        let variance = RangeAccuracy::new(validity(0), index).variance();
        let expected: f64 = deviation * deviation;
        assert!((variance / expected - 1.0).abs() < 1e-15, "index {index}");
    }
}
