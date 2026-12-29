//! Rules of the sources with corrections of [`Navigation::satellite_state_from`] and of
//! the store of corrections in [`Navigation`]. The values against RTKLIB-EX are checked in
//! `crates/rtklib2-formats/tests`.

use super::*;
use crate::corrections::{
    ClockCorrection, CorrectionPart, Corrections, HighRateClock, OrbitCorrection, RangeAccuracy,
    Validity,
};
use crate::precise::{PreciseProducts, SatelliteAntenna};
use alloc::vec;

const RANGE: f64 = 2.2e7;

/// Bound of a position difference of the hand made cases (m): the offsets are of 1 m, and
/// the along axis of the record below differs from the y axis by 4e-8 rad.
const HAND_BOUND_M: f64 = 1e-6;

fn store_with(offset: f64) -> Corrections {
    let validity = Validity::new(week_time(0.0), 5.0, 1);
    let mut store = Corrections::default();
    let clock = ClockCorrection::new(validity, [offset, 0.0, 0.0]);
    store.apply(gps(1), CorrectionPart::Clock(clock));
    store
}

// Source: the documentation of the three methods and of `Navigation::merge`.
#[test]
fn the_store_of_corrections_is_kept_and_merged() {
    let mut nav = Navigation::new(Vec::new(), None);
    assert_eq!(nav.corrections(), None);
    let empty = nav.clone();
    assert!(nav.corrections_mut().satellites().is_empty());
    assert_ne!(nav, empty, "an empty store is a store");
    *nav.corrections_mut() = store_with(1.0);
    assert_eq!(nav.corrections(), Some(&store_with(1.0)));

    // A container with no store keeps the one of `self`; one with a store replaces it.
    nav.merge(Navigation::new(Vec::new(), None));
    assert_eq!(nav.corrections(), Some(&store_with(1.0)));
    let mut other = Navigation::new(Vec::new(), None);
    other.set_corrections(Some(store_with(2.0)));
    assert_ne!(nav, other);
    nav.merge(other);
    assert_eq!(nav.corrections(), Some(&store_with(2.0)));

    nav.set_corrections(None);
    assert_eq!(nav, empty);
}

/// A record of GPS satellite 1 that is on the x axis at its `toe` and moves to +y there:
/// a circle in the equator, at perigee 0. So radial is x, along-track y, cross-track z.
fn on_the_x_axis(issue: i32) -> Ephemeris {
    let mut eph = plain(1, issue, week_time(0.0), week_time(0.0));
    (eph.e, eph.i0, eph.omg0, eph.omg, eph.m0) = (0.0, 0.0, 0.0, 0.0, 0.0);
    eph
}

/// The time of an observation with the transmission time `toe` of [`on_the_x_axis`].
fn at_toe() -> Time {
    week_time(RANGE / CLIGHT)
}

/// An orbit and a clock correction of `satellite` of the issue 1 and the record `issue`,
/// made at `time`, with no update interval.
fn corrected(
    nav: &mut Navigation,
    satellite: Satellite,
    issue: i32,
    time: Time,
    offset: [f64; 3],
    clock: f64,
) {
    let validity = Validity::new(time, 0.0, 1);
    let orbit = OrbitCorrection::new(validity, issue, offset, [0.0; 3]);
    let clock = ClockCorrection::new(validity, [clock, 0.0, 0.0]);
    let store = nav.corrections_mut();
    store.apply(satellite, CorrectionPart::Orbit(orbit));
    store.apply(satellite, CorrectionPart::Clock(clock));
}

fn state_of(nav: &Navigation, source: EphemerisSource, time: Time) -> Option<SatState> {
    nav.satellite_state_from(source, gps(1), time, time, RANGE)
}

fn shift(state: SatState, broadcast: SatState) -> [f64; 3] {
    let (a, b) = (state.position.into_array(), broadcast.position.into_array());
    [0, 1, 2].map(|i| a[i] - b[i])
}

fn assert_shift(got: [f64; 3], want: [f64; 3]) {
    for (got, want) in got.iter().zip(want) {
        assert!((got - want).abs() <= HAND_BOUND_M, "{got} {want}");
    }
}

// Source: the definition of the offset: radial outward, along the velocity, cross-track
// normal to the orbit plane (position cross velocity), each taken off the position; the
// clock is added. 29.9792458 m are 0.1 us.
#[test]
fn an_offset_moves_the_satellite_against_its_axes() {
    let cases = [
        ([1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        ([0.0, 1.0, 0.0], [0.0, -1.0, 0.0]),
        ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]),
    ];
    for (offset, want) in cases {
        let mut nav = Navigation::new(vec![on_the_x_axis(7)], None);
        corrected(&mut nav, gps(1), 7, at_toe(), offset, 29.9792458);
        let broadcast = nav.satellite_state(gps(1), at_toe(), RANGE).unwrap();
        let state = state_of(&nav, EphemerisSource::CorrectedAntenna, at_toe()).unwrap();
        assert_shift(shift(state, broadcast), want);
        // The relativity term of position and velocity is below 1e-13 s here.
        assert!((state.clock_bias - broadcast.clock_bias - 1e-7).abs() < 1e-13);
        assert_eq!(state.velocity, broadcast.velocity);
        assert_eq!(state.transmit_time, broadcast.transmit_time);
    }
}

// Source: the documentation of `satellite_state_from`: with an update interval of 1 s or
// more the rates count from the middle of the interval.
#[test]
fn rates_count_from_the_middle_of_the_interval() {
    for (interval, age) in [(0.5, 8.0), (1.0, 7.5), (10.0, 3.0)] {
        let mut nav = Navigation::new(vec![on_the_x_axis(7)], None);
        let validity = Validity::new(week_time(-8.0), interval, 1);
        let orbit = OrbitCorrection::new(validity, 7, [0.0; 3], [0.5, 0.0, 0.0]);
        let clock = ClockCorrection::new(validity, [0.0, 29.9792458, 0.0]);
        nav.corrections_mut()
            .apply(gps(1), CorrectionPart::Orbit(orbit));
        nav.corrections_mut()
            .apply(gps(1), CorrectionPart::Clock(clock));
        let broadcast = nav.satellite_state(gps(1), at_toe(), RANGE).unwrap();
        let state = state_of(&nav, EphemerisSource::CorrectedAntenna, at_toe()).unwrap();
        assert_shift(shift(state, broadcast), [-0.5 * age, 0.0, 0.0]);
        assert!((state.clock_bias - broadcast.clock_bias - 1e-7 * age).abs() < 1e-13);
    }
}

// Source: the documentation of `satellite_state_from`: the first record of the store with
// the number, not the nearest one; the time limit of `select` from the selection time.
#[test]
fn the_record_of_a_correction_is_the_first_with_its_number() {
    let record = |issue: i32, toe: f64, mark: u32| {
        let mut eph = on_the_x_axis(issue);
        (eph.toe, eph.toc, eph.ttr) = (week_time(toe), week_time(toe), week_time(toe));
        eph.svh = mark;
        eph
    };
    let time = week_time(7200.0);
    let health = |records: Vec<Ephemeris>, issue: i32| {
        let mut nav = Navigation::new(records, None);
        corrected(&mut nav, gps(1), issue, time, [0.0; 3], 0.0);
        state_of(&nav, EphemerisSource::CorrectedAntenna, time).map(|state| state.health)
    };
    // The record at `time` has another number; of the two with the number 7 the first one
    // of the store is farther away.
    let records = vec![
        record(8, 7200.0, 1),
        record(7, 3600.0, 2),
        record(7, 7200.0, 3),
    ];
    assert_eq!(health(records.clone(), 7), Some(2));
    assert_eq!(health(records.clone(), 8), Some(1));
    assert_eq!(health(records.clone(), 9), None);
    assert_eq!(health(records, -1), None);
    // The limit of GPS is 7201 s from the selection time.
    let near = vec![record(8, 7200.0, 1), record(7, -1.0, 2)];
    assert_eq!(health(near, 7), Some(2));
    let far = vec![record(8, 7200.0, 1), record(7, -2.0, 2)];
    assert_eq!(health(far, 7), None);
}

// Source: the documentation of `satellite_state_from`: a Galileo record has its `toe`
// before the selection time.
#[test]
fn a_galileo_record_of_a_correction_is_from_before_the_time() {
    let satellite = Satellite::new(System::Galileo, 1).unwrap();
    let record = |issue: i32, toe: f64| {
        let mut eph = on_the_x_axis(issue);
        eph.satellite = satellite;
        (eph.toe, eph.toc, eph.ttr) = (week_time(toe), week_time(toe), week_time(toe));
        eph
    };
    let time = week_time(7200.0);
    for (toe, found) in [(7199.0, true), (7200.0, false), (7201.0, false)] {
        let mut nav = Navigation::new(vec![record(8, 3600.0), record(7, toe)], None);
        corrected(&mut nav, satellite, 7, time, [0.0; 3], 0.0);
        let source = EphemerisSource::CorrectedAntenna;
        let state = nav.satellite_state_from(source, satellite, time, time, RANGE);
        assert_eq!(state.is_some(), found, "{toe}");
    }
    // The selection time decides, not the time of transmission, 200 s before it.
    let observed = week_time(7000.0);
    let mut nav = Navigation::new(vec![record(7, 7100.0)], None);
    corrected(&mut nav, satellite, 7, observed, [0.0; 3], 0.0);
    let source = EphemerisSource::CorrectedAntenna;
    let state = nav.satellite_state_from(source, satellite, time, observed, RANGE);
    assert!(state.is_some());
}

// Source: the documentation of `satellite_state_from`: GLONASS takes the record with the
// number within 1800 s, SBAS the nearest record whatever the number.
#[test]
fn glonass_takes_the_number_and_sbas_the_nearest_record() {
    let time = week_time(7200.0);
    let glonass = |issue: i32, toe: f64, mark: u32| {
        let mut eph = glonass_plain(1, issue, week_time(toe), week_time(toe));
        eph.svh = mark;
        eph
    };
    let health = |second: f64, issue: i32| {
        let mut nav = Navigation::new(Vec::new(), None);
        nav.insert_glonass(glonass(8, 7200.0, 1));
        nav.insert_glonass(glonass(7, second, 2));
        corrected(&mut nav, glo(1), issue, time, [0.0; 3], 0.0);
        let source = EphemerisSource::CorrectedAntenna;
        let state = nav.satellite_state_from(source, glo(1), time, time, RANGE);
        state.map(|state| state.health)
    };
    assert_eq!(health(5400.0, 7), Some(2));
    assert_eq!(health(5400.0, 8), Some(1));
    assert_eq!(health(5399.0, 7), None);

    let satellite = Satellite::new(System::Sbas, 120).unwrap();
    let sbas = |t0: f64, mark: u32| SbasEphemeris {
        satellite,
        t0: week_time(t0),
        tof: week_time(t0),
        sva: 0,
        svh: mark,
        position: EcefPosition::from_raw([4.2e7, 0.0, 0.0]),
        velocity: [0.0, 1.0, 0.0],
        acceleration: [0.0; 3],
        af0: 1e-6,
        af1: 0.0,
    };
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_sbas(sbas(6900.0, 1));
    nav.insert_sbas(sbas(7200.0, 2));
    corrected(&mut nav, satellite, 12345, time, [0.0; 3], 29.9792458);
    let source = EphemerisSource::CorrectedAntenna;
    let state = nav
        .satellite_state_from(source, satellite, time, time, RANGE)
        .unwrap();
    assert_eq!(state.health, 2);
    assert!((state.clock_bias - 1.1e-6).abs() < 1e-15);
}

// Source: the documentation of the variants: the centre of mass source adds the antenna
// offset of the products; with no antenna it is the antenna phase center source. The
// other sources do not read the corrections.
#[test]
fn only_the_source_of_the_centre_of_mass_adds_the_antenna() {
    let mut nav = Navigation::new(vec![on_the_x_axis(7)], None);
    corrected(&mut nav, gps(1), 7, at_toe(), [1.0, 0.0, 0.0], 3.0);
    let antenna_source = state_of(&nav, EphemerisSource::CorrectedAntenna, at_toe()).unwrap();
    let mass = state_of(&nav, EphemerisSource::CorrectedMass, at_toe()).unwrap();
    assert_eq!(mass, antenna_source);

    let antenna = SatelliteAntenna::new([[0.0, 0.0, 2.0]; 2]);
    let products = PreciseProducts {
        antennas: vec![(gps(1), antenna.clone())],
        ..PreciseProducts::default()
    };
    nav.set_precise(Some(products));
    let same = state_of(&nav, EphemerisSource::CorrectedAntenna, at_toe()).unwrap();
    assert_eq!(same, antenna_source);
    let mass = state_of(&nav, EphemerisSource::CorrectedMass, at_toe()).unwrap();
    let broadcast = nav.satellite_state(gps(1), at_toe(), RANGE).unwrap();
    let offset = antenna.offset(gps(1), broadcast.transmit_time, broadcast.position);
    // The z axis of the body points to the centre of the Earth, -x here.
    assert!(offset.into_array()[0] < -1.0);
    assert_shift(shift(mass, antenna_source), offset.into_array());

    let brdc = state_of(&nav, EphemerisSource::Broadcast, at_toe()).unwrap();
    assert_eq!(brdc, broadcast);
}

// Source: the documentation of `satellite_state_from`: without a store, a correction of
// the satellite or both parts there is no state. An accuracy index gives the variance.
#[test]
fn a_satellite_without_corrections_has_no_state() {
    let mut nav = Navigation::new(vec![on_the_x_axis(7)], None);
    let source = EphemerisSource::CorrectedAntenna;
    assert_eq!(state_of(&nav, source, at_toe()), None);
    nav.corrections_mut();
    assert_eq!(state_of(&nav, source, at_toe()), None);
    let validity = Validity::new(at_toe(), 0.0, 1);
    let high = HighRateClock::new(validity, 1.0);
    nav.corrections_mut()
        .apply(gps(1), CorrectionPart::HighRateClock(high));
    assert_eq!(state_of(&nav, source, at_toe()), None);

    corrected(&mut nav, gps(1), 7, at_toe(), [0.0; 3], 0.0);
    let state = state_of(&nav, source, at_toe()).unwrap();
    assert!((state.variance - 0.0225).abs() < 1e-15);
    // Index 9: 3^1 * (1 + 1/4) - 1 = 2.75 mm.
    let accuracy = RangeAccuracy::new(validity, 9);
    nav.corrections_mut()
        .apply(gps(1), CorrectionPart::Accuracy(accuracy));
    let state = state_of(&nav, source, at_toe()).unwrap();
    assert!((state.variance - 0.00275 * 0.00275).abs() < 1e-18);
}

// Source: known difference D20 in the documentation of `satellite_state_from`: a
// correction that is not finite gives no state.
#[test]
fn a_correction_that_is_not_finite_gives_no_state() {
    type Values = ([f64; 3], [f64; 3], [f64; 3], f64, f64);
    let finite: Values = ([0.0; 3], [0.0; 3], [0.0; 3], 0.0, 0.0);
    let found = |(offset, rate, clock, high, interval): Values| {
        let mut nav = Navigation::new(vec![on_the_x_axis(7)], None);
        let validity = Validity::new(at_toe(), interval, 1);
        let orbit = OrbitCorrection::new(validity, 7, offset, rate);
        let clock = ClockCorrection::new(validity, clock);
        let high = HighRateClock::new(Validity::new(at_toe(), 0.0, 1), high);
        let store = nav.corrections_mut();
        store.apply(gps(1), CorrectionPart::Orbit(orbit));
        store.apply(gps(1), CorrectionPart::Clock(clock));
        store.apply(gps(1), CorrectionPart::HighRateClock(high));
        state_of(&nav, EphemerisSource::CorrectedAntenna, at_toe()).is_some()
    };
    assert!(found(finite));
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for i in 0..3 {
            let mut values = [finite; 3];
            values[0].0[i] = bad;
            values[1].1[i] = bad;
            values[2].2[i] = bad;
            for (part, case) in values.into_iter().enumerate() {
                assert!(!found(case), "part {part}, value {i}: {bad}");
            }
        }
        assert!(!found((finite.0, finite.1, finite.2, bad, 0.0)), "{bad}");
    }
    // Half of an infinite interval is taken off the age: 0 * infinity is NaN.
    assert!(!found((finite.0, finite.1, finite.2, 0.0, f64::INFINITY)));
}

// Source: known difference D20 in the documentation of `satellite_state_from`: a satellite
// whose antenna offset is not finite has no state. A finite offset is used as it is.
#[test]
fn an_antenna_that_is_not_finite_gives_no_state_of_its_satellite() {
    let mut second = on_the_x_axis(7);
    second.satellite = gps(2);
    let mut nav = Navigation::new(vec![on_the_x_axis(7), second], None);
    for satellite in [gps(1), gps(2)] {
        corrected(&mut nav, satellite, 7, at_toe(), [0.0; 3], 0.0);
    }
    let mut states = |z: f64| {
        let antenna = |z: f64| SatelliteAntenna::new([[0.0, 0.0, z]; 2]);
        nav.set_precise(Some(PreciseProducts {
            antennas: vec![(gps(1), antenna(z)), (gps(2), antenna(2.0))],
            ..PreciseProducts::default()
        }));
        [gps(1), gps(2)].map(|satellite| {
            let source = EphemerisSource::CorrectedMass;
            nav.satellite_state_from(source, satellite, at_toe(), at_toe(), RANGE)
        })
    };
    let [_, other] = states(2.0);
    assert!(other.is_some());
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(states(bad), [None, other], "{bad}");
    }
    let [huge, _] = states(1e30);
    assert!(huge.unwrap().position.into_array()[0] < -1e29);
}

// Source: the documentation of `satellite_state_from`: the orbit and the clock are each at
// most 90 s from the transmission time, also when their time is after it. The record below
// has no clock error, so the transmission time is its `toe`.
#[test]
fn a_correction_from_more_than_90_s_after_the_time_is_not_used() {
    for (orbit_age, clock_age, found) in [
        (-90.001, 5.0, false),
        (5.0, -90.001, false),
        (-89.999, 5.0, true),
    ] {
        let mut nav = Navigation::new(vec![on_the_x_axis(7)], None);
        let validity = |age: f64| Validity::new(week_time(-age), 0.0, 1);
        let orbit = OrbitCorrection::new(validity(orbit_age), 7, [0.0; 3], [0.0; 3]);
        let clock = ClockCorrection::new(validity(clock_age), [0.0; 3]);
        nav.corrections_mut()
            .apply(gps(1), CorrectionPart::Orbit(orbit));
        nav.corrections_mut()
            .apply(gps(1), CorrectionPart::Clock(clock));
        let state = state_of(&nav, EphemerisSource::CorrectedAntenna, at_toe());
        assert_eq!(state.is_some(), found, "{orbit_age} {clock_age}");
    }
}

// Source: the documentation of `satellite_state_from`: the orbit offset is at most 10 m
// long and the clock correction at most 1 us. A value on the limit is used.
#[test]
fn a_correction_on_a_size_limit_is_used() {
    let limit = 1E-6 * CLIGHT;
    for (offset, clock, found) in [
        ([6.0, 8.0, 0.0], 0.0, true),
        ([6.0, 8.000001, 0.0], 0.0, false),
        ([0.0; 3], limit, true),
        ([0.0; 3], -limit, true),
        ([0.0; 3], limit + 1e-6, false),
        ([0.0; 3], -limit - 1e-6, false),
    ] {
        let mut nav = Navigation::new(vec![on_the_x_axis(7)], None);
        corrected(&mut nav, gps(1), 7, at_toe(), offset, clock);
        let state = state_of(&nav, EphemerisSource::CorrectedAntenna, at_toe());
        assert_eq!(state.is_some(), found, "{offset:?} {clock}");
    }
}

// Source: the documentation of `satellite_state_from`: the clock is that of the parameters
// of the record, which count from its `toc`. With `toc` 1000 s before `toe` and a rate of
// 1 ns/s it is 1 us at `toe`; the relativity term of the circle is below 1e-12 s.
#[test]
fn the_clock_of_a_corrected_state_counts_from_the_time_of_clock() {
    let mut eph = on_the_x_axis(7);
    (eph.toc, eph.f1) = (week_time(-1000.0), 1e-9);
    let mut nav = Navigation::new(vec![eph], None);
    corrected(&mut nav, gps(1), 7, at_toe(), [0.0; 3], 0.0);
    let state = state_of(&nav, EphemerisSource::CorrectedAntenna, at_toe()).unwrap();
    assert!(
        (state.clock_bias - 1e-6).abs() < 1e-12,
        "{}",
        state.clock_bias
    );
}

// Source: the documentation of `satellite_state_from`: only GPS, Galileo, QZSS and BeiDou
// take the clock of the parameters; NavIC keeps the broadcast clock and drift.
#[test]
fn navic_keeps_the_broadcast_clock() {
    let satellite = Satellite::new(System::Navic, 2).unwrap();
    let mut eph = plain(1, 7, week_time(0.0), week_time(0.0));
    eph.satellite = satellite;
    (eph.toc, eph.f1, eph.f2) = (week_time(-1000.0), 1e-9, 1e-12);
    let mut nav = Navigation::new(vec![eph], None);
    corrected(&mut nav, satellite, 7, at_toe(), [0.0; 3], 0.0);
    let broadcast = nav.satellite_state(satellite, at_toe(), RANGE).unwrap();
    let source = EphemerisSource::CorrectedAntenna;
    let state = nav
        .satellite_state_from(source, satellite, at_toe(), at_toe(), RANGE)
        .unwrap();
    assert_eq!(state.clock_bias, broadcast.clock_bias);
    assert_eq!(state.clock_drift, broadcast.clock_drift);
}

// Source: the documentation of `satellite_state_from`: the transmission time is that of
// the broadcast source, which has no GLONASS state for a `taun` above 1 s in size.
#[test]
fn a_glonass_record_with_a_large_clock_bias_gives_no_corrected_state() {
    for (taun, found) in [
        (1.0, true),
        (-1.0, true),
        (1.000001, false),
        (-1.000001, false),
    ] {
        let time = week_time(7200.0);
        let mut eph = glonass_plain(1, 7, time, time);
        eph.taun = taun;
        let mut nav = Navigation::new(Vec::new(), None);
        nav.insert_glonass(eph);
        corrected(&mut nav, glo(1), 7, time, [0.0; 3], 0.0);
        let source = EphemerisSource::CorrectedAntenna;
        let state = nav.satellite_state_from(source, glo(1), time, time, RANGE);
        assert_eq!(state.is_some(), found, "{taun}");
    }
}

// KD-RS6: a BeiDou record of a RINEX file holds AODE in `iode`; a correction names it by
// `(toc / 720) mod 240` with `toc` in BeiDou time. Week 1356 starts at 2006-01-01: a
// `toc` of 7214 s GPS time is 7200 s BeiDou time, number 10; 7213 s is number 9. The
// `toe` of the record, 1440 s later, gives another number.
#[test]
fn a_beidou_record_is_found_by_the_number_of_its_time_of_clock() {
    let satellite = Satellite::new(System::BeiDou, 20).unwrap();
    let at = |seconds: f64| Time::from_gps_week(1356, seconds).unwrap();
    for (toc, number) in [(7214.0, 10), (7213.0, 9)] {
        let mut eph = on_the_x_axis(1);
        eph.satellite = satellite;
        (eph.toe, eph.toc, eph.ttr) = (at(toc + 1440.0), at(toc), at(toc));
        for (issue, found) in [(number, true), (1, false), (19 - number, false)] {
            let mut nav = Navigation::new(vec![eph.clone()], None);
            corrected(&mut nav, satellite, issue, at(toc), [0.0; 3], 0.0);
            let source = EphemerisSource::CorrectedAntenna;
            let state = nav.satellite_state_from(source, satellite, at(toc), at(toc), RANGE);
            assert_eq!(state.is_some(), found, "{toc} {issue}");
        }
    }
}
