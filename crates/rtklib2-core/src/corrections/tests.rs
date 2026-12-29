//! Expected values are written by hand from the docs of the types. The variance values
//! follow from the formula of [`RangeAccuracy::variance`].

use super::*;
use crate::sat::System;

fn gps(prn: u8) -> Satellite {
    Satellite::new(System::Gps, prn).unwrap()
}

fn validity(issue: u8) -> Validity {
    Validity::new(Time::from_gps_week(2442, 100.0).unwrap(), 5.0, issue)
}

/// One part of each kind, with the issue `issue`.
fn parts(issue: u8) -> [CorrectionPart; 6] {
    let v = validity(issue);
    [
        CorrectionPart::Orbit(OrbitCorrection::new(v, 3, [1.0, 2.0, 3.0], [0.1; 3])),
        CorrectionPart::Clock(ClockCorrection::new(v, [1.0, 2.0, 3.0])),
        CorrectionPart::HighRateClock(HighRateClock::new(v, 0.25)),
        CorrectionPart::Accuracy(RangeAccuracy::new(v, 9)),
        CorrectionPart::CodeBiases(CodeBiases::new(v, vec![(Code::L1C, 0.5)])),
        CorrectionPart::PhaseBiases(PhaseBiases::new(v, vec![(Code::L2W, -0.5)])),
    ]
}

/// The issue numbers of the six parts of a satellite, `None` for a part that is not there.
fn issues(entry: &SatelliteCorrections) -> [Option<u8>; 6] {
    [
        entry.orbit.as_ref().map(|c| c.validity.issue),
        entry.clock.as_ref().map(|c| c.validity.issue),
        entry.high_rate_clock.as_ref().map(|c| c.validity.issue),
        entry.accuracy.as_ref().map(|c| c.validity.issue),
        entry.code_biases.as_ref().map(|c| c.validity.issue),
        entry.phase_biases.as_ref().map(|c| c.validity.issue),
    ]
}

#[test]
fn each_part_replaces_only_its_kind() {
    for (kind, part) in parts(2).into_iter().enumerate() {
        let mut store = Corrections::default();
        for first in parts(1) {
            store.apply(gps(4), first);
        }
        store.apply(gps(4), part.clone());
        let mut expected = [Some(1); 6];
        expected[kind] = Some(2);
        assert_eq!(issues(store.satellite(gps(4)).unwrap()), expected);
        // the same part again changes nothing
        let before = store.clone();
        store.apply(gps(4), part);
        assert_eq!(store, before);
    }
}

#[test]
fn satellites_are_sorted_and_can_be_removed() {
    let mut store = Corrections::default();
    assert!(store.satellite(gps(1)).is_none());
    let [_, clock, ..] = parts(1);
    for prn in [9, 2, 30, 2] {
        store.apply(gps(prn), clock.clone());
    }
    let order: Vec<u8> = store.satellites().iter().map(|(s, _)| s.prn()).collect();
    assert_eq!(order, [2, 9, 30]);
    let entry = store.satellite(gps(9)).unwrap();
    assert_eq!(issues(entry), [None, Some(1), None, None, None, None]);
    store.remove(gps(9));
    store.remove(gps(9));
    assert!(store.satellite(gps(9)).is_none());
    assert_eq!(store.satellites().len(), 2);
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
