//! Tests of the PPP engine with made-up input. The stored runs of the C program are compared
//! in `crates/rtklib2-formats/tests/ppp_reference.rs`.

use super::slip::update_biases;
use super::track::Tracks;
use super::update::*;
use super::*;
use crate::consts::CLIGHT;
use crate::earth::EarthOrientationTable;
use crate::ephemeris::Navigation;
use crate::rtk::Receiver;
use crate::rtk::state::{ObsRecord, StateKey, States};
use crate::signal::Code;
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

const F1: f64 = 1.57542E9;
const F2: f64 = 1.22760E9;

fn gps(prn: u8) -> Satellite {
    Satellite::new(System::Gps, prn).unwrap()
}

/// A record of a satellite at the range `range` (m) with `ambiguity` cycles on the first
/// frequency, without an ionosphere.
fn record(prn: u8, range: f64, ambiguity: f64) -> ObsRecord {
    let mut record = ObsRecord {
        satellite: gps(prn),
        receiver: Receiver::Rover,
        time: Time::from_gps_week(2300, 0.0).unwrap(),
        code: [None; 4],
        phase: [None; 4],
        pseudorange: [None; 4],
        doppler: [None; 4],
        snr: [None; 4],
        pseudorange_std: [0.0; 4],
        phase_std: [0.0; 4],
        lli: [0; 4],
    };
    record.code[0] = Some(Code::L1C);
    record.code[1] = Some(Code::L2W);
    record.phase[0] = Some(range * F1 / CLIGHT + ambiguity);
    record.phase[1] = Some(range * F2 / CLIGHT);
    record.pseudorange[0] = Some(range);
    record.pseudorange[1] = Some(range);
    record
}

/// One bias update of `records` with the signal strength mask off.
fn biases(
    states: &mut States,
    tracks: &mut Tracks,
    records: &[ObsRecord],
    o: &PppOptions,
) -> Vec<PppEvent> {
    let nav = Navigation::new(Vec::new(), None);
    let mut events = Vec::new();
    for r in records {
        tracks.track_mut(r.satellite);
    }
    update_biases(states, tracks, records, o, &nav, 1.0, &mut events);
    events
}

fn bias(states: &States, prn: u8) -> f64 {
    states.value(StateKey::Bias(0, gps(prn)))
}

/// Without a test that fires, a bias stays. A jump of the code of all satellites against
/// their phase moves every bias: no stored run has it, because a jump of the wide-lane
/// combination starts the biases again first when both frequencies jump by the same code.
#[test]
fn a_code_jump_moves_all_biases() {
    let mut o = options();
    o.slip_threshold_gf = None;
    let mut states = States::new();
    let mut tracks = Tracks::default();
    let records = [record(1, 2.0e7, 5.0), record(2, 2.1e7, -3.0)];
    assert!(biases(&mut states, &mut tracks, &records, &o).is_empty());
    let before = [bias(&states, 1), bias(&states, 2)];
    // the pseudoranges grow by 1 ms; the wide-lane test sees it, so the last values are
    // cleared to keep it quiet
    let jump = 0.001 * CLIGHT;
    let mut moved = records.clone();
    for r in &mut moved {
        r.pseudorange[0] = r.pseudorange[0].map(|p| p + jump);
        r.pseudorange[1] = r.pseudorange[1].map(|p| p + jump);
    }
    for (_, track) in tracks.iter_mut() {
        track.wide_lane = Default::default();
    }
    let events = biases(&mut states, &mut tracks, &moved, &o);
    assert!(
        matches!(events[..], [PppEvent::PhaseCodeJump { satellites: 2, .. }]),
        "{events:?}"
    );
    for (prn, before) in [(1, before[0]), (2, before[1])] {
        assert!((bias(&states, prn) - (before - jump)).abs() < 1e-3);
    }
}

#[test]
fn slips_start_the_bias_again_and_an_outage_removes_it() {
    let mut o = options();
    o.max_outage = 1;
    let mut states = States::new();
    let mut tracks = Tracks::default();
    biases(&mut states, &mut tracks, &[record(1, 2.0e7, 5.0)], &o);
    let start = bias(&states, 1);
    // one cycle on the first frequency: the geometry-free test
    let events = biases(&mut states, &mut tracks, &[record(1, 2.0e7, 6.0)], &o);
    assert!(
        matches!(
            events[..],
            [PppEvent::SlipGeometryFree { frequency: 1, .. }]
        ),
        "{events:?}"
    );
    assert!(bias(&states, 1) != start);
    assert_eq!(states.variance(StateKey::Bias(0, gps(1))), 3600.0);
    // without records the bias stays for max_outage updates
    tracks.iter_mut().for_each(|(_, t)| t.outage = 0);
    biases(&mut states, &mut tracks, &[], &o);
    assert!(bias(&states, 1) != 0.0);
    biases(&mut states, &mut tracks, &[], &o);
    assert_eq!(bias(&states, 1), 0.0);
    // a satellite that was never seen has the outage count of all updates
    assert_eq!(tracks.track_mut(gps(9)).outage, 4);
}
