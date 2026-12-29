//! Rules of [`Navigation::satellite_state_from`]. The values of the precise source
//! against RTKLIB-EX are checked by the runs of `crates/rtklib2-formats/tests`.

use super::*;
use crate::precise::{
    ClockEpoch, ClockRecord, OrbitEpoch, OrbitRecord, PreciseProducts, SatelliteAntenna,
};
use alloc::vec;

const RANGE: f64 = 2.2e7;
const CLOCK: f64 = 1e-4;

/// Orbit records of `satellite` at 12 epochs of 900 s: a circle in the x-y plane, each
/// with the clock [`CLOCK`].
fn products_of(satellite: Satellite) -> PreciseProducts {
    products_of_all(&[satellite])
}

/// [`products_of`] for more than one satellite, all on the same circle.
fn products_of_all(satellites: &[Satellite]) -> PreciseProducts {
    let epochs = (0..12)
        .map(|k| {
            let angle = 0.12 * f64::from(k);
            let position = [2.6e7 * angle.cos(), 2.6e7 * angle.sin(), 1.0e6];
            let record = |&satellite| OrbitRecord {
                satellite,
                position: Some(EcefPosition::from_raw(position)),
                position_std: [0.01; 3],
                clock: Some(CLOCK),
                clock_std: 0.0,
            };
            OrbitEpoch {
                time: week_time(900.0 * f64::from(k)),
                records: satellites.iter().map(record).collect(),
            }
        })
        .collect();
    let mut products = PreciseProducts::default();
    products.orbits.add(epochs).unwrap();
    products
}

fn navigation_with(products: PreciseProducts) -> Navigation {
    let mut nav = Navigation::new(Vec::new(), None);
    nav.set_precise(Some(products));
    nav
}

fn precise(nav: &Navigation, satellite: Satellite, time: Time) -> Option<SatState> {
    nav.satellite_state_from(EphemerisSource::Precise, satellite, time, time, RANGE)
}

// Source: the steps in the documentation of `satellite_state_from`: the transmission time
// is the receive time less the travel time and the precise clock; the group delay is the
// one of the first broadcast record; the health is 0.
#[test]
fn a_precise_state_follows_the_documented_steps() {
    let time = week_time(4500.0);
    let products = products_of(gps(1));
    let mut first = plain(1, 1, week_time(0.0), week_time(0.0));
    first.group_delay = GroupDelay::Tgd(5e-9);
    first.svh = 63;
    let mut later = plain(1, 2, week_time(4500.0), week_time(4500.0));
    later.group_delay = GroupDelay::Tgd(7e-9);
    let mut nav = Navigation::new(vec![later, first], None);
    nav.set_precise(Some(products.clone()));

    let transmit = time + (-RANGE / CLIGHT) + (-CLOCK);
    let want = products.state(gps(1), transmit, None).unwrap();
    let state = precise(&nav, gps(1), time).unwrap();
    assert_eq!(state.transmit_time, transmit);
    assert_eq!(state.position, want.position);
    assert_eq!(state.velocity, want.velocity);
    assert_eq!(Some((state.clock_bias, state.clock_drift)), want.clock);
    assert_eq!(state.variance, want.variance);
    assert_eq!(state.health, 0);
    assert_eq!(state.group_delay, GroupDelay::Tgd(5e-9));

    // The antenna of the satellite moves the position, the one of another does not.
    let antenna = SatelliteAntenna::new([[0.0, 0.0, 1.0]; 2]);
    let mut with = products.clone();
    with.antennas = vec![(gps(2), antenna.clone())];
    let other = precise(&navigation_with(with.clone()), gps(1), time).unwrap();
    assert_eq!(other.position, want.position);
    with.antennas.push((gps(1), antenna.clone()));
    let moved = precise(&navigation_with(with), gps(1), time).unwrap();
    let phase_center = products.state(gps(1), transmit, Some(&antenna)).unwrap();
    assert_eq!(moved.position, phase_center.position);
    assert_ne!(moved.position, want.position);
}

// Source: known difference D20 in the documentation of `satellite_state_from` and of
// `PreciseProducts::state`: a satellite whose antenna offset is not finite has no state. A
// finite offset is used as it is.
#[test]
fn an_antenna_that_is_not_finite_gives_no_precise_state_of_its_satellite() {
    let time = week_time(4500.0);
    let antenna = |z: f64| SatelliteAntenna::new([[0.0, 0.0, z]; 2]);
    let mut products = products_of_all(&[gps(1), gps(2)]);
    let mut states = |z: f64| {
        products.antennas = vec![(gps(1), antenna(z)), (gps(2), antenna(2.0))];
        let nav = navigation_with(products.clone());
        [gps(1), gps(2)].map(|satellite| precise(&nav, satellite, time))
    };
    let [_, other] = states(2.0);
    assert!(other.is_some());
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(states(bad), [None, other], "{bad}");
        let direct = products_of(gps(1)).state(gps(1), time, Some(&antenna(bad)));
        assert_eq!(direct, None, "{bad}");
    }
    let [huge, _] = states(1e30);
    let norm = crate::coord::norm(&huge.unwrap().position.into_array());
    assert!(norm > 1e29, "{norm}");
}

// Source: the documented group delay of a satellite with no broadcast record, and of
// GLONASS with one.
#[test]
fn a_precise_state_needs_no_broadcast_record() {
    let time = week_time(4500.0);
    for satellite in [gps(1), glo(1)] {
        let nav = navigation_with(products_of(satellite));
        let state = precise(&nav, satellite, time).unwrap();
        assert_eq!(state.group_delay, GroupDelay::Tgd(0.0));
        assert!(state.position.as_array().iter().all(|v| v.is_finite()));
    }
    let mut nav = navigation_with(products_of(glo(1)));
    let record = glonass_plain(1, 1, week_time(0.0), week_time(0.0));
    nav.insert_glonass(record.clone());
    let state = precise(&nav, glo(1), time).unwrap();
    let delay = GroupDelay::Glonass {
        dtaun: record.dtaun,
    };
    assert_eq!(state.group_delay, delay);
}

// Source: the documented `None` cases, and known difference K2: at 900 s after the last
// record of a clock file that lacks the satellite, the clock of the orbit file exists,
// but the state has none.
#[test]
fn a_precise_state_is_none_without_a_clock() {
    let time = week_time(4500.0);
    let mut nav = Navigation::new(vec![plain(1, 1, time, time)], None);
    assert!(precise(&nav, gps(1), time).is_none());
    nav.set_precise(Some(products_of(gps(1))));
    assert!(precise(&nav, gps(1), time).is_some());
    assert!(precise(&nav, gps(2), time).is_none());
    for range in [f64::NAN, f64::INFINITY, -f64::INFINITY] {
        let state = nav.satellite_state_from(EphemerisSource::Precise, gps(1), time, time, range);
        assert!(state.is_none(), "{range}");
    }

    let mut products = products_of(gps(1));
    let epochs = [0.0, 30.0]
        .map(|t| ClockEpoch {
            time: week_time(t),
            records: vec![ClockRecord {
                satellite: gps(2),
                bias: 1e-6,
                std: 0.0,
            }],
        })
        .to_vec();
    products.clocks.add(epochs).unwrap();
    let after = week_time(900.0);
    assert!(products.clock(gps(1), after).is_some());
    assert!(precise(&navigation_with(products), gps(1), after).is_none());
}

// Source: the documentation of `satellite_state_from`: the broadcast source is
// `satellite_state_at`, with and without products.
#[test]
fn the_broadcast_source_does_not_read_the_products() {
    let time = week_time(4500.0);
    let mut nav = Navigation::new(vec![plain(1, 1, time, time)], None);
    let want = nav.satellite_state_at(gps(1), time, time, RANGE);
    assert!(want.is_some());
    nav.set_precise(Some(products_of(gps(1))));
    let got = nav.satellite_state_from(EphemerisSource::default(), gps(1), time, time, RANGE);
    assert_eq!(got, want);
    assert_ne!(precise(&nav, gps(1), time), want);
}

// Source: the documentation of `merge` and of `Navigation`.
#[test]
fn merge_takes_the_products_of_the_other_store_when_it_has_some() {
    let first = products_of(gps(1));
    let second = products_of(gps(2));
    let empty = Navigation::new(Vec::new(), None);
    let mut nav = navigation_with(first.clone());
    assert_ne!(nav, empty);
    nav.merge(empty.clone());
    assert_eq!(nav.precise(), Some(&first));
    nav.merge(navigation_with(second.clone()));
    assert_eq!(nav.precise(), Some(&second));
    nav.set_precise(None);
    assert_eq!(nav, empty);
}

// Source: the documentation of `RtkOptions::ephemeris`.
#[test]
fn the_single_point_options_of_rtk_take_the_source() {
    let mut options = crate::rtk::RtkOptions::default();
    assert_eq!(options.ephemeris, EphemerisSource::Broadcast);
    options.ephemeris = EphemerisSource::Precise;
    let single = options.single_point_options();
    assert_eq!(single.ephemeris, EphemerisSource::Precise);
}
