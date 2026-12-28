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

fn clock_epoch(seconds: f64, bias: f64, std: f32) -> ClockEpoch {
    let record = ClockRecord {
        satellite: satellite(1),
        bias,
        std,
    };
    ClockEpoch {
        time: time(seconds),
        records: vec![record],
    }
}

/// The filled standard deviations of the only satellite.
fn deviations(clocks: &PreciseClocks) -> Vec<f32> {
    let values = clocks.store.values(satellite(1)).unwrap();
    values.iter().map(|v| v.std).collect()
}

// Source: the fill rule of the module documentation. The variance at a quarter of the
// way from 1 to 9 is 1 + (81 - 1) / 4 = 21 (the values are squares of 1 and 9).
#[test]
fn missing_clock_deviations_are_filled_in_variance() {
    let mut clocks = PreciseClocks::default();
    assert!(clocks.is_empty());
    clocks
        .add(vec![
            clock_epoch(0.0, 1.0, 0.0),
            clock_epoch(30.0, 1.0, 1.0),
            clock_epoch(60.0, 1.0, 0.0),
            clock_epoch(90.0, 0.0, 0.0),
            clock_epoch(150.0, 1.0, 9.0),
            clock_epoch(180.0, 1.0, 0.0),
            clock_epoch(210.0, 0.0, 0.0),
        ])
        .unwrap();
    assert_eq!(
        deviations(&clocks),
        [1.0, 1.0, 21_f32.sqrt(), 0.0, 9.0, 9.0, 0.0]
    );
    let bad = vec![clock_epoch(300.0, f64::NAN, 0.0)];
    assert_eq!(clocks.add(bad), Err(Error::NotFinite));
    assert_eq!(clocks.times().len(), 7);
}

// Source: KD-PE4 of the module documentation: a later file of an earlier time gives
// finite values, as linear in variance as between two records of one file.
#[test]
fn a_file_of_an_earlier_time_is_filled_after_the_sort() {
    let mut clocks = PreciseClocks::default();
    clocks.add(vec![clock_epoch(600.0, 1.0, 1.0)]).unwrap();
    clocks
        .add(vec![
            clock_epoch(0.0, 1.0, 9.0),
            clock_epoch(450.0, 1.0, 0.0),
        ])
        .unwrap();
    // A quarter of the way from 9 back to 1 in variance: 81 - 3 * (81 - 1) / 4 = 21.
    assert_eq!(deviations(&clocks), [9.0, 21_f32.sqrt(), 1.0]);
}

/// Products of one orbit file with the given epoch times (s) and one satellite at a
/// fixed position with a clock of 1 s.
fn products(times: &[f64]) -> PreciseProducts {
    let epochs = times
        .iter()
        .map(|&t| epoch(t, vec![record(1, 2.0e7, 1.0)]))
        .collect();
    let mut products = PreciseProducts::default();
    products.orbits.add(epochs).unwrap();
    products
}

/// `count` epochs of 900 s from `start`.
fn every_900(start: f64, count: u32) -> Vec<f64> {
    (0..count).map(|k| start + 900.0 * f64::from(k)).collect()
}

// Source: KD-PE1 of the module documentation: the steps of 3600 s and 900 s of extrapolation,
// and 11 epochs of one run.
#[test]
fn a_step_above_an_hour_ends_a_run_of_epochs() {
    let has = |products: &PreciseProducts, t: f64| products.clock(satellite(1), time(t)).is_some();
    // Two runs, 3601 s apart: 9000 is the last epoch of the first one.
    let mut times = every_900(0.0, 11);
    times.extend(every_900(12601.0, 11));
    let two = products(&times);
    for t in [-900.0, 0.0, 9000.0, 9900.0, 11701.0, 12601.0, 22501.0] {
        assert!(has(&two, t), "{t}");
    }
    for t in [-901.0, 9901.0, 11700.0, 22502.0] {
        assert!(!has(&two, t), "{t}");
    }
    // A step of 3600 s does not end a run.
    let mut times = every_900(0.0, 6);
    times.extend(every_900(8100.0, 5));
    assert!(has(&products(&times), 6300.0));
    // A run of 10 epochs gives nothing, also next to a run of 11.
    let mut times = every_900(0.0, 10);
    times.extend(every_900(20000.0, 11));
    let short = products(&times);
    assert!(!has(&short, 4500.0) && has(&short, 24500.0));
}

// Source: the documented zero cases of `SatelliteAntenna::offset`, and KD-PE3 (the
// GLONASS factors 81/32 and -49/32 add to 1, so two equal offsets give one offset).
#[test]
fn antenna_offset_cases() {
    let antenna = SatelliteAntenna::new([[0.0, 0.0, 1.0]; 2]);
    let at = |system, prn, position: [f64; 3]| {
        let satellite = Satellite::new(system, prn).unwrap();
        let position = EcefPosition::from_raw(position);
        antenna.offset(satellite, time(0.0), position).into_array()
    };
    let position = [2.0e7, 0.0, 0.0];
    assert_eq!(at(System::Sbas, 120, position), [0.0; 3]);
    assert_eq!(at(System::Gps, 1, [0.0; 3]), [0.0; 3]);
    // z points to the centre of the Earth.
    assert_eq!(at(System::Glonass, 3, position), [-1.0, 0.0, 0.0]);
}
