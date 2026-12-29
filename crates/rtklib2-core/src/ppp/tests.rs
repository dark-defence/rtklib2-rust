//! Tests of the PPP engine with made-up input. The stored runs of the C program are compared
//! in `crates/rtklib2-formats/tests/ppp_reference.rs`.

use super::update::*;
use super::*;
use crate::consts::CLIGHT;
use crate::earth::EarthOrientationTable;
use crate::rtk::state::{StateKey, States};
use crate::time::Time;

/// Options that [`Ppp::new`] takes.
fn options() -> PppOptions {
    PppOptions {
        ionosphere: PppIonosphere::IonoFree,
        ..PppOptions::default()
    }
}

/// The error of [`Ppp::new`] for the options of [`options`] after `change`.
fn refused(change: impl Fn(&mut PppOptions)) -> Option<Error> {
    let mut o = options();
    change(&mut o);
    Ppp::new(o).err()
}

/// Each option that the engine does not have, and each value that is not valid. The list is
/// the one of the rustdoc of [`Ppp::new`].
#[test]
fn options_that_are_not_valid_or_not_there_are_refused() {
    assert_eq!(refused(|_| ()), None);
    let invalid: [fn(&mut PppOptions); 14] = [
        |o| o.ionosphere = PppIonosphere::Broadcast,
        |o| o.ionosphere = PppIonosphere::Estimate,
        |o| o.ephemeris = EphemerisSource::Precise,
        |o| o.ephemeris = EphemerisSource::CorrectedAntenna,
        |o| o.antenna_variation = true,
        |o| o.tides.solid = true,
        |o| o.tides.ocean = true,
        |o| o.tides.pole = true,
        |o| o.frequencies = 0,
        |o| o.frequencies = 5,
        |o| o.bias_noise = -1.0,
        |o| o.position_noise = f64::NAN,
        |o| o.elevation_mask = f64::INFINITY,
        |o| o.mode = PppMode::Fixed(EcefPosition::from_raw([f64::NAN, 0.0, 0.0])),
    ];
    for (index, change) in invalid.into_iter().enumerate() {
        assert_eq!(refused(change), Some(Error::InvalidOptions), "case {index}");
    }
    let zeros = |o: &mut PppOptions| o.mode = PppMode::Fixed(EcefPosition::from_raw([0.0; 3]));
    assert_eq!(refused(zeros), Some(Error::RoverPositionUnknown));
    // values of an orientation table without a tide are not read
    let table = |o: &mut PppOptions| o.tides.earth_orientation = EarthOrientationTable::default();
    assert_eq!(refused(table), None);
    for frequencies in 1..=4 {
        let mut o = options();
        o.frequencies = frequencies;
        assert!(Ppp::new(o).is_ok());
    }
}

/// The defaults are those of RTKLIB-EX (its option defaults, read in the source).
#[test]
fn the_defaults_are_those_of_c() {
    let o = PppOptions::default();
    assert_eq!(
        (o.mode, o.ionosphere),
        (PppMode::Kinematic, PppIonosphere::Broadcast)
    );
    assert_eq!(o.troposphere, PppTroposphere::Saastamoinen);
    assert_eq!((o.frequencies, o.max_outage, o.dynamics), (2, 20, true));
    assert_eq!(o.elevation_mask, 15.0_f64.to_radians());
    assert_eq!(o.error_ratio, [300.0; 4]);
    assert_eq!((o.phase_error, o.phase_error_elevation), (0.003, 0.003));
    assert_eq!((o.bias_noise, o.troposphere_noise), (1e-4, 1e-4));
    assert_eq!(o.ionosphere_noise, 1e-3);
    assert_eq!(
        (
            o.acceleration_noise_horizontal,
            o.acceleration_noise_vertical
        ),
        (0.1, 0.01)
    );
    assert_eq!((o.position_variance_limit, o.position_noise), (0.25, 0.0));
    assert_eq!((o.max_innovation_phase, o.max_innovation_code), (5.0, 30.0));
    assert_eq!(o.slip_threshold_gf, Some(0.05));
}

/// A position near the surface of the earth (m).
const PLACE: [f64; 3] = [-4467103.0, 2683039.0, -3666949.0];

/// The variance of a state of the position block.
fn variance(states: &States, i: usize) -> f64 {
    states.variance(StateKey::Position(i))
}

#[test]
fn the_position_states_start_and_move_by_the_mode() {
    let solution = [PLACE[0], PLACE[1], PLACE[2], 1.0, 2.0, 3.0];
    let mut events = Vec::new();
    let mut o = options();
    // fixed: the given position, at once and in each call
    o.mode = PppMode::Fixed(EcefPosition::from_raw(PLACE));
    let mut states = States::new();
    update_position(&mut states, &o, 0.0, &[0.0; 6], &mut events);
    assert_eq!(position(&states), PLACE);
    assert_eq!(variance(&states, 0), 1E-8);
    // static: the single point position once, then the noise only
    o.mode = PppMode::Static;
    o.dynamics = false;
    o.position_noise = 2.0;
    let mut states = States::new();
    update_position(&mut states, &o, 0.0, &solution, &mut events);
    update_position(&mut states, &o, -3.0, &[1.0; 6], &mut events);
    assert_eq!(position(&states), PLACE);
    assert_eq!(variance(&states, 1), 3600.0 + 4.0 * 3.0);
    // kinematic without dynamics: the single point position in each call
    o.mode = PppMode::Kinematic;
    update_position(
        &mut states,
        &o,
        1.0,
        &solution.map(|v| v + 1.0),
        &mut events,
    );
    assert_eq!(position(&states), PLACE.map(|v| v + 1.0));
    assert_eq!(variance(&states, 1), 3600.0);
    assert!(events.is_empty());
}

/// The velocity moves the position, and the acceleration term has the sign of `tt^2` in
/// both directions of time (the RTK engine turns its sign).
#[test]
fn a_converged_position_takes_the_acceleration_in_both_directions() {
    let mut o = options();
    o.position_variance_limit = 1e9;
    let solution = [PLACE[0], PLACE[1], PLACE[2], 1.0, 0.0, 0.0];
    for tt in [10.0, -10.0] {
        let mut states = States::new();
        update_position(&mut states, &o, 0.0, &solution, &mut Vec::new());
        states.set_value(StateKey::Position(6), 2.0);
        update_position(&mut states, &o, tt, &solution, &mut Vec::new());
        // position + velocity * tt + acceleration * tt^2 / 2
        assert!((position(&states)[0] - (PLACE[0] + tt + 100.0)).abs() < 1e-6);
    }
}

#[test]
fn a_large_position_variance_sets_the_states_again() {
    let o = options();
    let solution = [PLACE[0], PLACE[1], PLACE[2], 0.0, 0.0, 0.0];
    let mut states = States::new();
    let mut events = Vec::new();
    update_position(&mut states, &o, 0.0, &solution, &mut events);
    states.add_variance(StateKey::Position(0), 3.0);
    update_position(&mut states, &o, 1.0, &solution, &mut events);
    assert_eq!(events, [PppEvent::PositionReset { variance: 3601.0 }]);
    assert_eq!(variance(&states, 0), 3600.0);
}

#[test]
fn clocks_start_again_and_the_zenith_delay_starts_once() {
    let mut states = States::new();
    update_clocks(&mut states, 1e-3, [1e-6, 2e-6, 3e-6, 4e-6]);
    for i in 0..CLOCKS {
        let expected = CLIGHT * (1e-3 + i as f64 * 1e-6);
        assert!(
            (states.value(StateKey::Clock(i)) - expected).abs() < 1e-6,
            "clock {i}"
        );
        assert_eq!(states.variance(StateKey::Clock(i)), 3600.0);
    }
    let mut o = options();
    o.troposphere = PppTroposphere::EstimateZenithAndGradient;
    o.troposphere_noise = 0.1;
    let time = Time::from_gps_week(2300, 0.0).unwrap();
    update_troposphere(&mut states, &o, 0.0, time, PLACE);
    let start = states.value(troposphere_key(0));
    let before = states.variance(troposphere_key(0));
    assert!(start > 1.0 && start < 3.0, "{start}");
    update_troposphere(&mut states, &o, -5.0, time, [0.0; 3]);
    assert_eq!(states.value(troposphere_key(0)), start);
    assert_eq!(
        states.variance(troposphere_key(0)),
        before + (0.1 * 0.1) * 5.0
    );
    assert!((states.variance(troposphere_key(2)) - (1e-4 + 0.01 * 0.01 * 5.0)).abs() < 1e-12);
}

#[test]
fn the_code_delay_is_there_with_three_frequencies() {
    let mut o = options();
    let mut states = States::new();
    update_code_delay(&mut states, &o);
    assert!(states.keys().is_empty());
    o.frequencies = 3;
    update_code_delay(&mut states, &o);
    assert_eq!(states.variance(StateKey::CodeDelay), 900.0);
}
