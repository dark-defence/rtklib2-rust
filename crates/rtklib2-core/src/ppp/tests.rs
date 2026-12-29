//! Tests of the PPP engine with made-up input. The stored runs of the C program are compared
//! in `crates/rtklib2-formats/tests/ppp_reference.rs`.

use super::corrections::{Corrections, corrections, exclude_eclipsed};
use super::residuals::{EpochData, Pass, Residuals, measurement_variance, residuals};
use super::slip::update_biases;
use super::track::Tracks;
use super::update::*;
use super::*;
use crate::consts::CLIGHT;
use crate::coord::{EnuVector, ecef_to_geodetic, enu_to_ecef};
use crate::earth::EarthOrientationTable;
use crate::ephemeris::Navigation;
use crate::ephemeris::{GroupDelay, SatState};
use crate::geometry::geometric_distance;
use crate::precise::{PreciseProducts, SatelliteAntenna};
use crate::rtk::Receiver;
use crate::rtk::ResidualKind;
use crate::rtk::state::{ObsRecord, StateKey, States};
use crate::signal::Code;
use crate::spp::{SnrMask, TimeOffset};
use crate::tides::{CONSTITUENTS, OceanLoading};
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
    let invalid: [fn(&mut PppOptions); 10] = [
        |o| o.ionosphere = PppIonosphere::Broadcast,
        |o| o.ionosphere = PppIonosphere::Estimate,
        |o| o.ephemeris = EphemerisSource::CorrectedAntenna,
        |o| {
            o.ocean_loading_rover = Some(OceanLoading {
                amplitudes_m: [[f64::NAN; 3]; CONSTITUENTS],
                phases_deg: [[0.0; 3]; CONSTITUENTS],
            });
        },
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
    // the tides and a finite ocean loading are there
    let tides = |o: &mut PppOptions| {
        (o.tides.solid, o.tides.ocean, o.tides.pole) = (true, true, true);
        o.ocean_loading_rover = Some(OceanLoading {
            amplitudes_m: [[0.0; 3]; CONSTITUENTS],
            phases_deg: [[0.0; 3]; CONSTITUENTS],
        });
    };
    assert_eq!(refused(tides), None);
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

#[test]
fn the_point_position_has_the_mask_only_when_the_rover_mask_is_on() {
    let mut o = options();
    o.snr_mask = SnrMask::try_new([[30.0; 9]; 4]).unwrap();
    o.snr_mask_rover = false;
    assert_eq!(o.single_point_options().snr_mask, None);
    o.snr_mask_rover = true;
    assert_eq!(o.single_point_options().snr_mask, Some(o.snr_mask.clone()));
}

/// RTKLIB-EX writes the offsets of GLONASS, Galileo and BeiDou from its states and keeps
/// those of the other systems.
#[test]
fn the_offsets_of_navic_and_qzss_stay_those_of_the_point_position() {
    let mut ppp = Ppp::new(options()).unwrap();
    let offset = |system, offset| TimeOffset { system, offset };
    let kept = [offset(System::Qzss, 1e-8), offset(System::Navic, 2e-8)];
    ppp.kept.time_offsets = kept.to_vec();
    ppp.store_result(&[]);
    for expected in kept {
        assert!(ppp.kept.time_offsets.contains(&expected), "{expected:?}");
    }
}

/// The receiver clock of each system, as in RTKLIB-EX.
#[test]
fn each_system_has_its_clock() {
    for (system, clock) in [
        (System::Gps, 0),
        (System::Sbas, 0),
        (System::Qzss, 0),
        (System::Glonass, 1),
        (System::Galileo, 2),
        (System::BeiDou, 3),
        (System::Navic, 4),
    ] {
        assert_eq!(clock_index(system), clock, "{system:?}");
    }
}

/// The variance of RTKLIB-EX, computed by hand. At 30 degrees the sine is 0.5.
#[test]
fn the_variance_of_a_measurement_has_each_of_its_terms() {
    let mut o = options();
    o.error_ratio = [200.0, 100.0, 100.0, 100.0];
    (o.phase_error, o.phase_error_elevation) = (0.004, 0.003);
    (o.snr_max, o.snr_error, o.receiver_error) = (52.0, 0.002, 0.5);
    let mut r = record(1, 2.0e7, 0.0);
    (r.snr[0], r.snr[1]) = (Some(42.0), Some(22.0));
    (r.phase_std[0], r.phase_std[1]) = (4.0, 40.0);
    (r.pseudorange_std[0], r.pseudorange_std[1]) = (2.0, 20.0);
    let elevation = 30.0_f64.to_radians();
    // phase: 0.004^2 + 0.003^2 / 0.25 = 5.2e-5; signal strength 0.002^2 * 10 = 4e-5;
    // receiver (0.5 * 4 * 0.2)^2 = 0.16; the combination takes 9 times the sum
    // code: 200^2 * 5.2e-5 = 2.08; (200 * 0.002)^2 * 10 = 1.6; (0.5 * 2)^2 = 1
    for (code, expected) in [(false, 9.0 * 0.160092), (true, 9.0 * 4.68)] {
        let variance = measurement_variance(&o, &r, elevation, code);
        assert!((variance - expected).abs() < 1e-9, "{variance} {expected}");
    }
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

/// The pseudoranges of a record 1 ms of light longer: a jump of the code of the receiver.
fn code_jump(record: &ObsRecord) -> ObsRecord {
    let mut moved = record.clone();
    for p in moved.pseudorange.iter_mut().flatten() {
        *p += 0.001 * CLIGHT;
    }
    moved
}

/// Clears the last wide-lane values, so that a jump of the code is no slip.
fn forget_wide_lanes(tracks: &mut Tracks) {
    for (_, track) in tracks.iter_mut() {
        track.wide_lane = Default::default();
    }
}

/// The mean of a code jump is that of the satellites without a slip, and it needs two of
/// them.
#[test]
fn a_code_jump_is_the_mean_of_two_satellites_without_a_slip() {
    let mut o = options();
    o.slip_threshold_gf = None;
    let records = [
        record(1, 2.0e7, 5.0),
        record(2, 2.1e7, -3.0),
        record(3, 2.2e7, 1.0),
    ];
    for (count, jumped) in [(3, true), (1, false)] {
        let mut states = States::new();
        let mut tracks = Tracks::default();
        biases(&mut states, &mut tracks, &records[..count], &o);
        let before = bias(&states, 1);
        forget_wide_lanes(&mut tracks);
        let mut moved: Vec<ObsRecord> = records[..count].iter().map(code_jump).collect();
        if let Some(third) = moved.get_mut(2) {
            third.lli[0] = 1;
        }
        let events = biases(&mut states, &mut tracks, &moved, &o);
        let satellites = events.iter().find_map(|event| match *event {
            PppEvent::PhaseCodeJump { satellites, .. } => Some(satellites),
            _ => None,
        });
        assert_eq!(satellites, jumped.then_some(2), "{events:?}");
        if !jumped {
            assert_eq!(bias(&states, 1), before);
        }
    }
}

#[test]
fn an_instantaneous_bias_starts_again_in_each_update() {
    for instantaneous in [false, true] {
        let mut o = options();
        o.instantaneous = instantaneous;
        let mut states = States::new();
        let mut tracks = Tracks::default();
        let records = [record(1, 2.0e7, 5.0)];
        biases(&mut states, &mut tracks, &records, &o);
        let start = bias(&states, 1);
        states.add_value(StateKey::Bias(0, gps(1)), 100.0);
        biases(&mut states, &mut tracks, &records, &o);
        let expected = if instantaneous { start } else { start + 100.0 };
        assert!(
            (bias(&states, 1) - expected).abs() < 1e-6,
            "{instantaneous}"
        );
    }
}

/// With 3 frequencies the combination of GPS takes slot 2, so a slip of that slot starts
/// the bias again and a slip of slot 1 alone does not.
#[test]
fn a_slip_of_the_second_slot_of_the_combination_starts_the_bias() {
    let mut o = options();
    o.frequencies = 3;
    o.slip_threshold_gf = None;
    let mut first = record(1, 2.0e7, 5.0);
    first.code[2] = Some(Code::L5Q);
    first.phase[2] = Some(2.0e7 * 1.17645E9 / CLIGHT);
    first.pseudorange[2] = Some(2.0e7);
    for (slot, again) in [(1, false), (2, true)] {
        let mut states = States::new();
        let mut tracks = Tracks::default();
        biases(&mut states, &mut tracks, core::slice::from_ref(&first), &o);
        let start = bias(&states, 1);
        states.add_value(StateKey::Bias(0, gps(1)), 100.0);
        let mut next = first.clone();
        next.lli[slot] = 1;
        biases(&mut states, &mut tracks, &[next], &o);
        let expected = if again { start } else { start + 100.0 };
        assert!((bias(&states, 1) - expected).abs() < 1e-6, "slot {slot}");
    }
}

#[test]
fn a_run_back_in_time_takes_the_flags_of_the_epoch_before() {
    let nav = Navigation::new(Vec::new(), None);
    let (mut states, mut tracks, o) = (States::new(), Tracks::default(), options());
    let mut slips = |lli: u8| {
        let mut r = record(1, 2.0e7, 0.0);
        r.lli[1] = lli;
        let mut events = Vec::new();
        update_biases(&mut states, &mut tracks, &[r], &o, &nav, -30.0, &mut events);
        events.len()
    };
    assert_eq!([slips(0), slips(1), slips(0), slips(0)], [0, 0, 1, 0]);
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

/// A satellite of `system` at the azimuth and elevation (deg) from `PLACE`, without clock
/// error, and a record at its range.
fn seen(system: System, prn: u8, azimuth: f64, elevation: f64) -> (ObsRecord, SatState) {
    let geodetic = ecef_to_geodetic(&EcefPosition::from_raw(PLACE));
    let (a, e) = (azimuth.to_radians(), elevation.to_radians());
    let enu = EnuVector::from_raw([e.cos() * a.sin(), e.cos() * a.cos(), e.sin()]);
    let unit = enu_to_ecef(&geodetic, &enu).into_array();
    let position: [f64; 3] = core::array::from_fn(|i| PLACE[i] + 2.0e7 * unit[i]);
    let position = EcefPosition::from_raw(position);
    let (range, _) = geometric_distance(&position, &EcefPosition::from_raw(PLACE)).unwrap();
    let mut record = record(prn, range, 0.0);
    record.satellite = Satellite::new(system, prn).unwrap();
    let state = SatState {
        transmit_time: record.time,
        position,
        velocity: [0.0; 3],
        clock_bias: 0.0,
        clock_drift: 0.0,
        variance: 1.0,
        health: 0,
        group_delay: GroupDelay::Tgd(0.0),
    };
    (record, state)
}

/// The states at `PLACE` with zero clocks (no value is 0 exactly) and a bias for each
/// record.
fn states_at_place(records: &[ObsRecord]) -> States {
    let mut states = States::new();
    for (i, value) in PLACE.iter().enumerate() {
        states.init(StateKey::Position(i), *value, 1.0);
    }
    for i in 0..CLOCKS {
        states.init(StateKey::Clock(i), 1e-9, 1.0);
    }
    for r in records {
        states.init(StateKey::Bias(0, r.satellite), 1e-9, 1.0);
    }
    states
}

/// [`pass_moved`] without a tide.
fn pass(
    records: &[ObsRecord],
    satellites: &[Option<SatState>],
    o: &PppOptions,
    unused: &[u8],
    which: Pass,
    excluded: &mut [bool],
) -> (Residuals, Tracks, Vec<PppEvent>) {
    let at = PassSetup { o, unused, which };
    pass_moved(records, satellites, at, [0.0; 3], excluded)
}

/// What a pass runs with.
struct PassSetup<'a> {
    o: &'a PppOptions,
    unused: &'a [u8],
    which: Pass,
}

/// One pass over made records with a tide displacement; all satellites are used by the
/// single point position but those of `unused`.
fn pass_moved(
    records: &[ObsRecord],
    satellites: &[Option<SatState>],
    at: PassSetup,
    tide: [f64; 3],
    excluded: &mut [bool],
) -> (Residuals, Tracks, Vec<PppEvent>) {
    let PassSetup { o, unused, which } = at;
    let nav = Navigation::new(Vec::new(), None);
    let mut tracks = Tracks::default();
    for r in records {
        tracks.track_mut(r.satellite).spp_valid = !unused.contains(&r.satellite.prn());
    }
    let data = EpochData {
        time: records[0].time,
        records,
        satellites,
        options: o,
        nav: &nav,
        tide,
    };
    let mut events = Vec::new();
    let states = states_at_place(records);
    let out = residuals(&data, which, &states, &mut tracks, excluded, &mut events);
    (out, tracks, events)
}

/// The satellites of a row set: those below the mask, not used by the single point
/// position, unhealthy, without an orbit or already out give no row and stay out.
#[test]
fn a_satellite_is_used_only_above_the_mask_and_after_the_point_position() {
    let mut o = options();
    o.elevation_mask = 10.0_f64.to_radians();
    let made: Vec<(ObsRecord, SatState)> = (1..=6)
        .map(|prn| {
            let elevation = if prn == 2 { 9.0 } else { 45.0 };
            seen(System::Gps, prn, f64::from(prn) * 50.0, elevation)
        })
        .collect();
    let records: Vec<ObsRecord> = made.iter().map(|m| m.0.clone()).collect();
    let mut satellites: Vec<Option<SatState>> = made.iter().map(|m| Some(m.1)).collect();
    satellites[3].as_mut().unwrap().health = 1;
    satellites[4] = None;
    let mut excluded = [false; 6];
    excluded[5] = true;
    let which = Pass::Predicted(1);
    let (out, tracks, _) = pass(&records, &satellites, &o, &[3], which, &mut excluded);
    // a phase row and a code row of satellite 1 only
    assert_eq!(out.rows.len(), 2);
    assert_eq!(excluded, [false, true, true, true, true, true]);
    assert!(tracks.get(gps(1)).valid);
    assert!(!tracks.get(gps(2)).valid);
    // an unhealthy satellite that is included is used
    o.included_satellites = alloc::vec![gps(4)];
    let mut excluded = [false; 6];
    let (out, ..) = pass(&records, &satellites, &o, &[3], which, &mut excluded);
    assert_eq!(out.rows.len(), 6);
}

/// After the update the limit of a residual is 4 standard deviations.
#[test]
fn a_residual_above_four_standard_deviations_is_an_outlier() {
    let mut o = options();
    o.troposphere = PppTroposphere::Saastamoinen;
    let made: Vec<(ObsRecord, SatState)> = (1..=2)
        .map(|prn| seen(System::Gps, prn, f64::from(prn) * 100.0, 45.0))
        .collect();
    let mut records: Vec<ObsRecord> = made.iter().map(|m| m.0.clone()).collect();
    let satellites: Vec<Option<SatState>> = made.iter().map(|m| Some(m.1)).collect();
    let which = Pass::Updated(0);
    let (start, ..) = pass(&records, &satellites, &o, &[], which, &mut [false; 2]);
    // the made values are moved onto the model, then one code is off
    for (record, rows) in records.iter_mut().zip(start.rows.chunks(2)) {
        for (i, frequency) in [F1, F2].into_iter().enumerate() {
            record.phase[i] = record.phase[i].map(|l| l - rows[0].v * frequency / CLIGHT);
            record.pseudorange[i] = record.pseudorange[i].map(|p| p - rows[1].v);
        }
    }
    let sigma = start.variances[3].sqrt();
    for (factor, accepted) in [(3.9, true), (4.1, false)] {
        let mut moved = records.clone();
        for p in moved[1].pseudorange.iter_mut().flatten() {
            *p += factor * sigma;
        }
        let (out, ..) = pass(&moved, &satellites, &o, &[], which, &mut [false; 2]);
        assert_eq!(out.accepted, accepted, "{factor}");
    }
}

/// The variance of a combination is 9 times that of a measurement, a GLONASS code has
/// 0.6^2 more, and the limit before the update is 1000 times larger in the first round.
#[test]
fn rows_have_their_variance_and_limits() {
    let mut o = options();
    o.troposphere = PppTroposphere::Saastamoinen;
    let (gps_record, gps_state) = seen(System::Gps, 1, 0.0, 90.0);
    let (mut glonass_record, glonass_state) = seen(System::Glonass, 1, 0.0, 90.0);
    // signals whose frequency does not need the channel number
    glonass_record.code[0] = Some(Code::L4A);
    glonass_record.code[1] = Some(Code::L6A);
    let range = glonass_record.pseudorange[0].unwrap();
    for (i, code) in [Code::L4A, Code::L6A].into_iter().enumerate() {
        let frequency = code.carrier_frequency(System::Glonass, None).unwrap();
        glonass_record.phase[i] = Some(range * frequency / CLIGHT);
    }
    let records = [gps_record, glonass_record];
    let satellites = [Some(gps_state), Some(glonass_state)];
    let mut excluded = [false; 2];
    let which = Pass::Predicted(0);
    let (out, ..) = pass(&records, &satellites, &o, &[], which, &mut excluded);
    // phase: (0.003^2 + 0.003^2) * 9; the troposphere 0.3^2 and the orbit 1
    let phase = |factor: f64| 9.0 * 2.0 * (factor * 0.003) * (factor * 0.003) + 0.09 + 1.0;
    let expected = [phase(1.0), phase(300.0), phase(1.5), phase(450.0) + 0.36];
    assert_eq!(out.variances.len(), 4);
    for (variance, expected) in out.variances.iter().zip(expected) {
        assert!((variance - expected).abs() < 1e-9, "{variance} {expected}");
    }
    // the phase residuals are the troposphere and the start of the combination
    let large = out.rows[0].v.abs();
    assert!(large > 1.0);
    o.max_innovation_phase = large / 500.0;
    o.max_innovation_code = large / 500.0;
    let mut excluded = [false; 2];
    let (first, ..) = pass(&records, &satellites, &o, &[], which, &mut excluded);
    assert_eq!((first.rows.len(), excluded), (4, [false; 2]));
    let which = Pass::Predicted(1);
    let (later, tracks, events) = pass(&records, &satellites, &o, &[], which, &mut excluded);
    assert_eq!((later.rows.len(), excluded), (0, [true; 2]));
    assert_eq!(events.len(), 4);
    // both rows of a satellite are counted
    assert_eq!(tracks.get(gps(1)).reject_count, [2, 0, 0, 0]);
    // the limit 0 switches the test off
    (o.max_innovation_phase, o.max_innovation_code) = (0.0, 0.0);
    let mut excluded = [false; 2];
    let (off, ..) = pass(&records, &satellites, &o, &[], which, &mut excluded);
    assert_eq!((off.rows.len(), excluded), (4, [false; 2]));
}

/// After the update the largest residual above 4 standard deviations is left out, and it
/// counts under the row kind.
#[test]
fn the_largest_residual_after_the_update_is_left_out() {
    let o = options();
    let made: Vec<(ObsRecord, SatState)> = (1..=3)
        .map(|prn| seen(System::Gps, prn, f64::from(prn) * 100.0, 45.0))
        .collect();
    let mut records: Vec<ObsRecord> = made.iter().map(|m| m.0.clone()).collect();
    let satellites: Vec<Option<SatState>> = made.iter().map(|m| Some(m.1)).collect();
    // the code of satellite 2 is 1 km long, that of satellite 3 half as much
    for (index, error) in [(1, 1000.0), (2, 500.0)] {
        for p in records[index].pseudorange.iter_mut().flatten() {
            *p += error;
        }
    }
    let mut excluded = [false; 3];
    let which = Pass::Updated(0);
    let (out, tracks, events) = pass(&records, &satellites, &o, &[], which, &mut excluded);
    assert!(!out.accepted);
    assert_eq!(excluded, [false, true, false]);
    assert_eq!(tracks.get(gps(2)).reject_count, [0, 1, 0, 0]);
    assert!(
        matches!(
            events[..],
            [PppEvent::OutlierRejected {
                after_update: true,
                kind: ResidualKind::Code,
                ..
            }]
        ),
        "{events:?}"
    );
}

#[test]
fn each_slot_has_its_own_mask() {
    let mut o = options();
    o.snr_mask_rover = true;
    let mut levels = [[0.0; 9]; 4];
    (levels[0], levels[1]) = ([40.0; 9], [20.0; 9]);
    o.snr_mask = crate::spp::SnrMask::try_new(levels).unwrap();
    let nav = Navigation::new(Vec::new(), None);
    let used = |first: f32, second: f32| {
        let mut r = record(1, 2.0e7, 0.0);
        (r.snr[0], r.snr[1]) = (Some(first), Some(second));
        super::slip::combination(&r, &o, &nav, 0.8, &Default::default()) != (0.0, 0.0)
    };
    assert!(used(45.0, 30.0));
    assert!(!used(45.0, 10.0));
    assert!(!used(35.0, 30.0));
}

/// RTKLIB-EX starts the clock of every system at that of GPS with precise orbits and
/// clocks, and with the offset of the system with broadcast ones.
#[test]
fn clocks_start_without_system_offsets_with_precise_products() {
    for (ephemeris, offset) in [
        (EphemerisSource::Broadcast, 1e-6),
        (EphemerisSource::Precise, 0.0),
    ] {
        let mut o = options();
        o.ephemeris = ephemeris;
        let mut ppp = Ppp::new(o).unwrap();
        ppp.kept.clock_bias = 1e-3;
        ppp.kept.time_offsets = vec![TimeOffset {
            system: System::Glonass,
            offset: 1e-6,
        }];
        let time = Time::from_gps_week(2442, 0.0).unwrap();
        let satellites = Vec::new();
        let epoch = ObsEpoch {
            time,
            satellites,
            code_selection: None,
        };
        ppp.time_update(&epoch, &[], &Navigation::new(Vec::new(), None));
        let clocks = ppp.states().clocks;
        let glonass = clocks[1].unwrap().value;
        assert!(
            (glonass - CLIGHT * (1e-3 + offset)).abs() < 1e-6,
            "{glonass}"
        );
    }
}

/// Each slot takes its own correction off the phase and the code before the combination.
#[test]
fn the_corrections_of_each_slot_come_off_before_the_combination() {
    let nav = Navigation::new(Vec::new(), None);
    let r = record(1, 2.0e7, 0.0);
    let plain = super::slip::combination(&r, &options(), &nav, 0.8, &Corrections::default());
    let shift = Corrections {
        range: [1.0, 3.0, 0.0, 0.0],
        windup: 0.0,
    };
    let moved = super::slip::combination(&r, &options(), &nav, 0.8, &shift);
    // the ionosphere-free factors of L1 and L2
    let c2 = -F2 * F2 / (F1 * F1 - F2 * F2);
    let expected = (1.0 - c2) * 1.0 + c2 * 3.0;
    assert!((plain.0 - moved.0 - expected).abs() < 1e-7, "{moved:?}");
    assert!((plain.1 - moved.1 - expected).abs() < 1e-7, "{moved:?}");
}

/// The delta of the receiver antenna moves the range; the variation of the satellite
/// antenna counts only with its option.
#[test]
fn the_receiver_and_the_satellite_antenna_correct_the_range() {
    let antenna = SatelliteAntenna {
        variations: [[0.25; 19]; 4],
        ..SatelliteAntenna::default()
    };
    let products = PreciseProducts {
        antennas: vec![(gps(1), antenna)],
        ..PreciseProducts::default()
    };
    let mut nav = Navigation::new(Vec::new(), None);
    nav.set_precise(Some(products));
    let (r, state) = seen(System::Gps, 1, 0.0, 1.0);
    let mut o = options();
    o.antenna_rover.delta = EnuVector::from_raw([0.0, 0.0, 2.0]);
    let place = EcefPosition::from_raw(PLACE);
    let zenith = [0.0, core::f64::consts::FRAC_PI_2];
    let off = corrections(&r, &state, place, zenith, &o, &nav);
    assert_eq!(off.range, [-2.0; 4]);
    o.satellite_variation = true;
    let on = corrections(&r, &state, place, zenith, &o, &nav);
    assert_eq!(on.range, [-1.75; 4]);
}

/// The wind-up comes off the phase only, in cycles of each slot.
#[test]
fn the_wind_up_moves_the_phase_and_not_the_code() {
    let nav = Navigation::new(Vec::new(), None);
    let r = record(1, 2.0e7, 0.0);
    let plain = super::slip::combination(&r, &options(), &nav, 0.8, &Corrections::default());
    let shift = Corrections {
        range: [0.0; 4],
        windup: 0.25,
    };
    let moved = super::slip::combination(&r, &options(), &nav, 0.8, &shift);
    // one cycle of each slot: the combination of the two wavelengths
    let c2 = -F2 * F2 / (F1 * F1 - F2 * F2);
    let expected = 0.25 * CLIGHT * ((1.0 - c2) / F1 + c2 / F2);
    assert!((plain.0 - moved.0 - expected).abs() < 1e-7, "{moved:?}");
    assert_eq!(plain.1, moved.1);
}

/// The tide moves the receiver toward or away from the satellite: the residual changes by
/// the displacement along the line of sight, to the first order.
#[test]
fn the_tide_moves_the_place_of_the_rows() {
    let o = options();
    let (r, state) = seen(System::Gps, 1, 0.0, 90.0);
    let records = [r];
    let satellites = [Some(state)];
    let up = {
        let geodetic = ecef_to_geodetic(&EcefPosition::from_raw(PLACE));
        enu_to_ecef(&geodetic, &EnuVector::from_raw([0.0, 0.0, 1.0])).into_array()
    };
    let which = Pass::Predicted(0);
    let residual = |tide: [f64; 3]| {
        let at = PassSetup {
            o: &o,
            unused: &[],
            which,
        };
        let (out, ..) = pass_moved(&records, &satellites, at, tide, &mut [false]);
        out.rows[1].v
    };
    // 0.5 m up is 0.5 m closer to the satellite at the zenith
    let moved = residual(up.map(|v| 0.5 * v)) - residual([0.0; 3]);
    assert!((moved - 0.5).abs() < 1e-3, "{moved}");
}

/// A variation that is not finite, of either antenna, counts as 0.
#[test]
fn a_correction_that_is_not_finite_counts_as_zero() {
    let mut variations = [[0.25; 19]; 4];
    variations[1] = [f64::NAN; 19];
    let antenna = SatelliteAntenna {
        variations,
        ..SatelliteAntenna::default()
    };
    let products = PreciseProducts {
        antennas: vec![(gps(1), antenna)],
        ..PreciseProducts::default()
    };
    let mut nav = Navigation::new(Vec::new(), None);
    nav.set_precise(Some(products));
    let (r, state) = seen(System::Gps, 1, 0.0, 90.0);
    let mut o = options();
    o.satellite_variation = true;
    // a delta so large that the sum of the two parts is not finite
    o.antenna_rover.delta = EnuVector::from_raw([0.0, 0.0, 2.0]);
    let place = EcefPosition::from_raw(PLACE);
    let zenith = [0.0, core::f64::consts::FRAC_PI_2];
    let out = corrections(&r, &state, place, zenith, &o, &nav);
    assert_eq!(out.range, [-1.75, -2.0, -1.75, -1.75]);
}

/// Which satellites the shadow takes: behind the Earth within its radius, of the antenna
/// type Block IIA or of no known type (RTKLIB-EX rule, read in the source).
#[test]
fn a_satellite_of_unknown_attitude_is_out_in_the_shadow() {
    let time = Time::from_gps_week(2442, 0.0).unwrap();
    let sun = crate::earth::sun_moon_positions(
        time.gps_to_utc(),
        &crate::earth::EarthOrientation::default(),
    )
    .sun
    .into_array();
    let length = sun.iter().map(|v| v * v).sum::<f64>().sqrt();
    let sun = sun.map(|v| v / length);
    // a unit vector at a right angle to the sun
    let side = crate::precise::unit(crate::precise::cross(sun, [0.0, 0.0, 1.0])).unwrap();
    let at = |along: f64, across: f64| {
        let position = core::array::from_fn(|i| along * sun[i] + across * side[i]);
        let (_, state) = seen(System::Gps, 1, 0.0, 90.0);
        Some(SatState {
            position: EcefPosition::from_raw(position),
            ..state
        })
    };
    let nav_of = |kind: &str| {
        let antenna = SatelliteAntenna {
            satellite_type: kind.into(),
            ..SatelliteAntenna::default()
        };
        let mut nav = Navigation::new(Vec::new(), None);
        nav.set_precise(Some(PreciseProducts {
            antennas: vec![(gps(1), antenna)],
            ..PreciseProducts::default()
        }));
        nav
    };
    let none = Navigation::new(Vec::new(), None);
    let radius = crate::consts::RE_WGS84;
    let cases = [
        // (position, navigation data, out)
        (at(-2.6e7, 0.0), &none, true),
        (at(-2.6e7, radius - 1e3), &none, true),
        (at(-2.6e7, radius + 1e3), &none, false),
        // in front of the Earth
        (at(2.6e7, 0.0), &none, false),
        (at(-2.6e7, 0.0), &nav_of(""), true),
        (at(-2.6e7, 0.0), &nav_of("BLOCK IIA"), true),
        (at(-2.6e7, 0.0), &nav_of("BLOCK IIF"), false),
    ];
    for (index, (state, nav, out)) in cases.into_iter().enumerate() {
        let records = [record(1, 2.0e7, 0.0)];
        let records = records.map(|r| ObsRecord { time, ..r });
        let mut satellites = [state];
        let mut events = Vec::new();
        exclude_eclipsed(time, &records, &mut satellites, nav, &mut events);
        assert_eq!(satellites[0].is_none(), out, "case {index}");
        let event = PppEvent::Eclipsed { satellite: gps(1) };
        assert_eq!(events == [event], out, "case {index}: {events:?}");
    }
}

/// The bias of a satellite starts again at the first observation of a day, to 0.1 s, and
/// only with the option.
#[test]
fn a_bias_starts_again_at_the_start_of_a_day() {
    for (on, tow, again) in [
        (true, 86_400.0, true),
        (true, 0.04, true),
        (true, 86_399.96, true),
        (true, 0.06, false),
        (true, 43_200.0, false),
        (false, 86_400.0, false),
    ] {
        let mut o = options();
        o.day_boundary_reset = on;
        let time = Time::from_gps_week(2442, tow).unwrap();
        let first = ObsRecord {
            time,
            ..record(1, 2.0e7, 5.0)
        };
        let mut states = States::new();
        let mut tracks = Tracks::default();
        let records = core::slice::from_ref(&first);
        biases(&mut states, &mut tracks, records, &o);
        let key = StateKey::Bias(0, first.satellite);
        states.set_value(key, states.value(key) + 7.0);
        let moved = states.value(key);
        biases(&mut states, &mut tracks, records, &o);
        assert_eq!(states.value(key) != moved, again, "{on} {tow}");
    }
}

/// A wind-up that is not finite is not used: the satellite has no rows, as one without an
/// attitude.
#[test]
fn a_wind_up_that_is_not_finite_gives_no_rows() {
    let mut o = options();
    o.phase_windup = true;
    let (r, state) = seen(System::Gps, 1, 0.0, 45.0);
    let records = [r];
    for (velocity, rows) in [([-2000.0, 1000.0, 1100.0], 2), ([f64::NAN; 3], 0)] {
        let satellites = [Some(SatState { velocity, ..state })];
        let which = Pass::Predicted(0);
        let (out, ..) = pass(&records, &satellites, &o, &[], which, &mut [false]);
        assert_eq!(out.rows.len(), rows, "{velocity:?}");
    }
}
