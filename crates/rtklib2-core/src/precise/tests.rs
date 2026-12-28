//! Rules of the stores. The values of the stores against RTKLIB-EX are checked in
//! `crates/rtklib2-formats/tests/precise_reference.rs`.

use super::*;
use crate::sat::System;
use alloc::vec;

fn satellite(prn: u8) -> Satellite {
    Satellite::new(System::Gps, prn).unwrap()
}

fn time(seconds: f64) -> Time {
    Time::from_gps_week(1590, seconds).unwrap()
}

fn record(prn: u8, x: f64, clock: f64) -> OrbitRecord {
    OrbitRecord {
        satellite: satellite(prn),
        position: (x != 0.0).then(|| EcefPosition::try_new(x, 2.0, 3.0).unwrap()),
        position_std: [0.5; 3],
        clock: (clock != 0.0).then_some(clock),
        clock_std: 0.25,
    }
}

fn epoch(seconds: f64, records: Vec<OrbitRecord>) -> OrbitEpoch {
    OrbitEpoch {
        time: time(seconds),
        records,
    }
}

/// x and clock of a satellite at each time.
fn run(orbits: &PreciseOrbits, prn: u8) -> Vec<(f64, f64)> {
    let values = orbits.store.values(satellite(prn)).unwrap();
    values.iter().map(|v| (v.position[0], v.clock)).collect()
}

// Source: the rule of the module documentation (order of the times, the later record
// wins with all its values, a record with no value changes nothing).
#[test]
fn later_file_wins_and_times_are_sorted() {
    let mut orbits = PreciseOrbits::default();
    assert!(orbits.is_empty());
    orbits
        .add(vec![
            epoch(900.0, vec![record(1, 10.0, 1.0), record(2, 20.0, 2.0)]),
            epoch(1800.0, vec![record(1, 11.0, 1.1), record(2, 21.0, 2.1)]),
        ])
        .unwrap();
    orbits
        .add(vec![
            epoch(
                1800.0 + 5e-10,
                vec![record(1, 12.0, 0.0), record(2, 0.0, 0.0)],
            ),
            epoch(0.0, vec![record(3, 30.0, 3.0)]),
        ])
        .unwrap();
    assert_eq!(orbits.times(), [time(0.0), time(900.0), time(1800.0)]);
    assert_eq!(run(&orbits, 1), [(0.0, 0.0), (10.0, 1.0), (12.0, 0.0)]);
    assert_eq!(run(&orbits, 2), [(0.0, 0.0), (20.0, 2.0), (21.0, 2.1)]);
    assert_eq!(run(&orbits, 3), [(30.0, 3.0), (0.0, 0.0), (0.0, 0.0)]);
}

// Source: the documented error of `add`.
#[test]
fn a_value_that_is_not_finite_changes_nothing() {
    let mut orbits = PreciseOrbits::default();
    orbits
        .add(vec![epoch(0.0, vec![record(1, 1.0, 1.0)])])
        .unwrap();
    let before = orbits.clone();
    let mut bad = record(1, 1.0, 1.0);
    bad.clock_std = f32::NAN;
    let mut far = record(1, 1.0, 1.0);
    far.position = Some(EcefPosition::from_raw([f64::INFINITY, 0.0, 0.0]));
    for record in [bad, far, record(1, 1.0, f64::NAN)] {
        let epochs = vec![epoch(900.0, vec![record])];
        assert_eq!(orbits.add(epochs), Err(Error::NotFinite));
        assert_eq!(orbits, before);
    }
}
