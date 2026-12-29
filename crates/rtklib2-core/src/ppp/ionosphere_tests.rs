//! Tests of the PPP engine without the ionosphere-free combination with made-up input. The
//! stored runs of the C program are compared in
//! `crates/rtklib2-formats/tests/ppp_ionosphere_reference.rs`.

use super::ionosphere::{slant, update_ionosphere};
use super::residuals::{EpochData, Pass, measurement_variance, residuals};
use super::slip::update_biases;
use super::tests::{gps, options, record, seen, states_at_place};
use super::track::Tracks;
use super::*;
use crate::antenna::PhaseCenter;
use crate::atmos::klobuchar_delay;
use crate::consts::CLIGHT;
use crate::coord::{EcefPosition, EnuVector, Geodetic, geodetic_to_ecef};
use crate::ephemeris::{GlonassEphemeris, Navigation};
use crate::rtk::state::{ObsRecord, StateKey, States};
use crate::signal::Code;

const F1: f64 = 1.57542E9;
const F2: f64 = 1.22760E9;
/// `(F1/F2)^2`, the frequencies being 154 and 120 times 10.23 MHz.
const SQUARED: f64 = (77.0 / 60.0) * (77.0 / 60.0);
/// A place on the equator at height 0.
const EQUATOR: [f64; 3] = [6_378_137.0, 0.0, 0.0];

/// Options of the estimated ionosphere.
fn estimate() -> PppOptions {
    PppOptions {
        ionosphere: PppIonosphere::Estimate,
        ..options()
    }
}

/// A record with the L1 ionosphere delay `delay` (m) and `cycles` cycles of ambiguity on
/// the two frequencies.
fn delayed(prn: u8, delay: f64, cycles: [f64; 2]) -> ObsRecord {
    let range = 2.2e7;
    let mut r = record(prn, range, 0.0);
    for (f, (frequency, factor)) in [(F1, 1.0), (F2, SQUARED)].into_iter().enumerate() {
        r.pseudorange[f] = Some(range + delay * factor);
        r.phase[f] = Some((range - delay * factor) * frequency / CLIGHT + cycles[f]);
    }
    r
}

/// The factor of the single layer at 350 km for a receiver at height 0.
fn layer(elevation: f64) -> f64 {
    let sine = 6_378_137.0 / (6_378_137.0 + 350_000.0) * elevation.cos();
    1.0 / sine.asin().cos()
}

/// One time update of the delays at `EQUATOR`, each satellite at `elevation`.
fn update(
    states: &mut States,
    tracks: &mut Tracks,
    records: &[ObsRecord],
    o: &PppOptions,
    elevation: f64,
    tt: f64,
) {
    for r in records {
        tracks.track_mut(r.satellite).azel = Some([0.0, elevation]);
    }
    let nav = Navigation::new(Vec::new(), None);
    update_ionosphere(states, tracks, records, o, EQUATOR, &nav, tt);
}

fn delay(states: &States, prn: u8) -> f64 {
    states.value(StateKey::Ionosphere(gps(prn)))
}

#[test]
fn a_delay_starts_from_the_code_difference() {
    let records = [delayed(1, 6.0, [0.0; 2])];
    let elevation = 0.5;
    let mut states = States::new();
    let mut tracks = Tracks::default();
    update(
        &mut states,
        &mut tracks,
        &records,
        &estimate(),
        elevation,
        30.0,
    );
    let expected = 6.0 / layer(elevation);
    assert!((delay(&states, 1) - expected).abs() < 1e-8);
    assert_eq!(states.variance(StateKey::Ionosphere(gps(1))), 3600.0);
    // no code, or a level below the mask of one of the two slots: no delay
    let mut o = estimate();
    o.snr_mask_rover = true;
    for slot in [0, 1] {
        let mut levels = [[0.0; 9]; 4];
        levels[slot] = [40.0; 9];
        o.snr_mask = SnrMask::try_new(levels).unwrap();
        let mut r = records[0].clone();
        r.snr = [Some(30.0); 4];
        let mut states = States::new();
        update(
            &mut states,
            &mut Tracks::default(),
            &[r],
            &o,
            elevation,
            30.0,
        );
        assert_eq!(delay(&states, 1), 0.0, "slot {slot}");
    }
    let mut r = records[0].clone();
    r.pseudorange[1] = None;
    let mut states = States::new();
    update(
        &mut states,
        &mut Tracks::default(),
        &[r],
        &estimate(),
        elevation,
        30.0,
    );
    assert!(states.keys().is_empty());
}

#[test]
fn the_noise_of_a_delay_grows_below_an_elevation_of_five_degrees() {
    let records = [delayed(1, 6.0, [0.0; 2])];
    let mut o = estimate();
    o.ionosphere_noise = 0.01;
    for (elevation, taken) in [(2.0_f64, 5.0_f64), (30.0, 30.0)] {
        let mut states = States::new();
        let mut tracks = Tracks::default();
        let elevation = elevation.to_radians();
        update(&mut states, &mut tracks, &records, &o, elevation, 30.0);
        // backward in time the noise is the same
        update(&mut states, &mut tracks, &records, &o, elevation, -30.0);
        let noise = 0.01 / taken.to_radians().sin();
        let expected = 3600.0 + noise * noise * 30.0;
        let variance = states.variance(StateKey::Ionosphere(gps(1)));
        assert!((variance - expected).abs() < 1e-9, "{variance} {expected}");
    }
}

/// The delay of a satellite stays for `ionosphere_gap` bias updates without its phase.
#[test]
fn an_outage_above_the_gap_removes_the_delay() {
    let o = estimate();
    assert_eq!(o.ionosphere_gap, 120);
    for (outage, held) in [(120, true), (121, false)] {
        let mut states = States::new();
        let mut tracks = Tracks::default();
        states.init(StateKey::Ionosphere(gps(5)), 2.0, 1.0);
        tracks.track_mut(gps(5)).outage[0] = outage;
        update(&mut states, &mut tracks, &[], &o, 1.0, 30.0);
        assert_eq!(delay(&states, 5) == 2.0, held, "{outage}");
    }
}

/// A satellite gets its delay whenever it has none: after 200 updates a new one, whose
/// count of updates without a phase is that of all updates, and one that was out longer
/// than the gap, also when other satellites are not seen.
#[test]
fn a_delay_starts_at_any_time() {
    let mut states = States::new();
    let mut tracks = Tracks::default();
    for _ in 0..200 {
        tracks.add_update(1);
    }
    // never seen before
    let new = [delayed(9, 6.0, [0.0; 2])];
    update(&mut states, &mut tracks, &new, &estimate(), 1.0, 30.0);
    assert!(delay(&states, 9) > 0.0);
    // out for longer than the gap: removed and started again from the codes
    states.init(StateKey::Ionosphere(gps(9)), 99.0, 1.0);
    tracks.track_mut(gps(9)).outage[0] = 121;
    update(&mut states, &mut tracks, &new, &estimate(), 1.0, 30.0);
    assert!((delay(&states, 9) - 6.0 / layer(1.0)).abs() < 1e-8);
    assert_eq!(states.variance(StateKey::Ionosphere(gps(9))), 3600.0);
}

#[test]
fn the_broadcast_delay_has_half_of_it_as_deviation() {
    let o = PppOptions {
        ionosphere: PppIonosphere::Broadcast,
        ..options()
    };
    let time = record(1, 2.2e7, 0.0).time;
    let nav = Navigation::new(Vec::new(), None);
    let place = Geodetic::try_new(0.7, 0.3, 100.0).unwrap();
    let got = slant(gps(1), time, &nav, &place, [1.0, 0.6], &States::new(), &o);
    let got = got.expect("a model");
    let expected = klobuchar_delay(time, None, &place, 1.0, 0.6);
    assert!(expected > 1.0);
    assert_eq!(got.delay, expected);
    assert_eq!(got.variance, (0.5 * expected) * (0.5 * expected));
    assert!(got.partial.is_none());
    assert!(geodetic_to_ecef(&place).into_array()[0] > 0.0);
}

/// Each slot has a phase and a code row; the delay enters with the factor of the frequency,
/// negative in the phase; the code delay only in the code row of the third slot; GPS and
/// QZSS have 10 times the error there; nothing has the factor 9 of the combination.
#[test]
fn each_slot_has_its_rows() {
    let mut o = estimate();
    o.frequencies = 3;
    o.error_ratio = [100.0; 4];
    let rows = |system: System, prn: u8, with_delay: bool| {
        let (mut r, state) = seen(system, prn, 0.0, 30.0);
        r.code[2] = Some(if system == System::Gps {
            Code::L5Q
        } else {
            Code::L7Q
        });
        r.code[0] = Some(Code::L1C);
        r.code[1] = Some(if system == System::Gps {
            Code::L2W
        } else {
            Code::L5Q
        });
        r.pseudorange[2] = r.pseudorange[0];
        r.phase[2] = r.pseudorange[0].map(|p| p * 1.17645E9 / CLIGHT);
        let id = r.satellite;
        let records = [r];
        let mut states = states_at_place(&records);
        for f in 1..3 {
            states.init(StateKey::Bias(f, id), 1e-9, 1.0);
        }
        if with_delay {
            states.init(StateKey::Ionosphere(id), 2.0, 1.0);
        }
        let nav = Navigation::new(Vec::new(), None);
        let mut tracks = Tracks::default();
        tracks.track_mut(id).spp_valid = true;
        let satellites = [Some(state)];
        let data = EpochData {
            time: records[0].time,
            records: &records,
            satellites: &satellites,
            options: &o,
            nav: &nav,
            tide: [0.0; 3],
        };
        let which = Pass::Predicted(0);
        let mut excluded = [false];
        residuals(
            &data,
            which,
            &states,
            &mut tracks,
            &mut excluded,
            &mut Vec::new(),
        )
    };
    let gps_rows = rows(System::Gps, 1, true);
    assert_eq!(gps_rows.rows.len(), 6);
    let of = |key: StateKey, row: usize| {
        let h = &gps_rows.rows[row].h;
        h.iter().find(|(k, _)| *k == key).map(|(_, c)| *c)
    };
    let satellite = gps(1);
    let mapping = of(StateKey::Ionosphere(satellite), 1).expect("delay");
    assert!(mapping > 1.6 && mapping < 2.0, "{mapping}");
    let third = (154.0 / 115.0) * (154.0 / 115.0);
    for (row, factor) in [-1.0, 1.0, -SQUARED, SQUARED, -third, third]
        .into_iter()
        .enumerate()
    {
        let got = of(StateKey::Ionosphere(satellite), row).expect("delay");
        assert!((got - factor * mapping).abs() < 1e-12, "row {row}");
        assert_eq!(
            of(StateKey::CodeDelay, row),
            (row == 5).then_some(1.0),
            "row {row}"
        );
        assert_eq!(
            of(StateKey::Bias(row / 2, satellite), row),
            (row % 2 == 0).then_some(1.0),
            "row {row}"
        );
    }
    // the variance: 0.003 m and 0.003 m / sine, the troposphere 0.3 m, the orbit 1 m^2
    let expected = |factor: f64| {
        let a: f64 = factor * 0.003;
        a * a + a * a / 0.25 + 0.09 + 1.0
    };
    let close = |got: f64, want: f64| (got - want).abs() < 1e-9;
    assert!(close(gps_rows.variances[0], expected(1.0)));
    assert!(close(gps_rows.variances[1], expected(100.0)));
    assert!(close(gps_rows.variances[4], expected(10.0)));
    assert!(close(gps_rows.variances[5], expected(1000.0)));
    let galileo = rows(System::Galileo, 1, true);
    assert!(close(
        *galileo.variances.last().expect("rows"),
        expected(100.0)
    ));
    // without a delay state the satellite has no row
    assert!(rows(System::Gps, 1, false).rows.is_empty());
}

fn bias_update(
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

fn bias(states: &States, f: usize, prn: u8) -> f64 {
    states.value(StateKey::Bias(f, gps(prn)))
}

/// A slot starts its bias from phase minus code; the slots after the first add two times
/// their delay, which the two codes give. A flag restarts the bias of its slot only.
#[test]
fn each_slot_has_its_bias() {
    let o = estimate();
    let (delay, cycles) = (5.0, [1000.0, -700.0]);
    let mut states = States::new();
    let mut tracks = Tracks::default();
    bias_update(&mut states, &mut tracks, &[delayed(1, delay, cycles)], &o);
    let first = 1000.0 * CLIGHT / F1 - 2.0 * delay;
    let second = -700.0 * CLIGHT / F2;
    assert!((bias(&states, 0, 1) - first).abs() < 1e-6);
    assert!((bias(&states, 1, 1) - second).abs() < 1e-6);
    // a flag on the second slot
    let mut r = delayed(1, delay, [1000.0, -690.0]);
    r.lli[1] = 1;
    o.slip_threshold_gf
        .expect("the test of the geometry-free phase is on");
    let mut quiet = o.clone();
    quiet.slip_threshold_gf = None;
    tracks.iter_mut().for_each(|(_, t)| t.wide_lane = [0.0; 3]);
    bias_update(&mut states, &mut tracks, &[r], &quiet);
    assert!((bias(&states, 0, 1) - first).abs() < 1e-6);
    let moved = -690.0 * CLIGHT / F2;
    assert!((bias(&states, 1, 1) - moved).abs() < 1e-6);
}

/// The codes of the two frequencies jump against the phases so that the wide-lane
/// combination does not move: each slot moves its biases by its own mean.
#[test]
fn a_code_jump_moves_the_biases_of_each_slot() {
    let mut o = estimate();
    o.slip_threshold_gf = None;
    let mut states = States::new();
    let mut tracks = Tracks::default();
    let records = [delayed(1, 5.0, [3.0, 4.0]), delayed(2, 7.0, [5.0, 6.0])];
    bias_update(&mut states, &mut tracks, &records, &o);
    let before = [0, 1].map(|f| [1, 2].map(|prn| bias(&states, f, prn)));
    let a = 3.0e5;
    let jumped = records.map(|mut r| {
        r.pseudorange[0] = r.pseudorange[0].map(|p| p + a);
        r.pseudorange[1] = r.pseudorange[1].map(|p| p - a * 77.0 / 60.0);
        r
    });
    let events = bias_update(&mut states, &mut tracks, &jumped, &o);
    let jumps = [-a, a * (77.0 / 60.0) * (-137.0 / 17.0)];
    for (f, jump) in jumps.into_iter().enumerate() {
        for (prn, old) in [1, 2].into_iter().zip(before[f]) {
            let got = bias(&states, f, prn) - old;
            assert!((got - jump).abs() < 1e-3, "slot {f}: {got} {jump}");
        }
    }
    let slots: Vec<usize> = events
        .iter()
        .filter_map(|e| match e {
            PppEvent::PhaseCodeJump { frequency, .. } => Some(*frequency),
            _ => None,
        })
        .collect();
    assert_eq!(slots, [0, 1]);
}

/// With 3 frequencies the combination of GLONASS takes slot 1, so a flag on that slot
/// starts the bias again; a flag on slot 2, which the combination does not read, leaves it.
#[test]
fn a_slip_of_the_slot_of_the_glonass_combination_starts_the_bias() {
    let satellite = Satellite::new(System::Glonass, 5).unwrap();
    let time = record(1, 2.2e7, 0.0).time;
    let mut nav = Navigation::new(Vec::new(), None);
    nav.insert_glonass(GlonassEphemeris {
        satellite,
        iode: 1,
        channel: 0,
        svh: 0,
        sva: None,
        age: 0,
        flags: None,
        toe: time,
        tof: time,
        position: EcefPosition::from_raw([0.0; 3]),
        velocity: [0.0; 3],
        acceleration: [0.0; 3],
        taun: 0.0,
        gamn: 0.0,
        dtaun: None,
    });
    let range = 2.2e7;
    let mut r = record(1, range, 0.0);
    r.satellite = satellite;
    r.code = [Some(Code::L1C), Some(Code::L2C), Some(Code::L3Q), None];
    for (f, frequency) in [1.602E9, 1.246E9, 1.202025E9].into_iter().enumerate() {
        r.pseudorange[f] = Some(range);
        r.phase[f] = Some(range * frequency / CLIGHT + 100.0);
    }
    let mut o = options();
    o.frequencies = 3;
    o.slip_threshold_gf = None;
    let key = StateKey::Bias(0, satellite);
    for (slot, restarts) in [(1, true), (2, false)] {
        let mut states = States::new();
        let mut tracks = Tracks::default();
        tracks.track_mut(satellite);
        let update = |states: &mut States, tracks: &mut Tracks, r: ObsRecord| {
            update_biases(states, tracks, &[r], &o, &nav, 1.0, &mut Vec::new());
        };
        update(&mut states, &mut tracks, r.clone());
        let start = states.value(key);
        states.init(key, start + 7.0, 1.0);
        let mut flagged = r.clone();
        flagged.lli[slot] = 1;
        update(&mut states, &mut tracks, flagged);
        let expected = if restarts { start } else { start + 7.0 };
        assert_eq!(states.value(key), expected, "slot {slot}");
    }
}

/// With 4 slots the code delay is only in the code row of the third slot (index 2), and only
/// that slot has 10 times the error: the fourth slot has neither.
#[test]
fn the_fourth_slot_has_no_code_delay_and_no_third_slot_factor() {
    let mut o = estimate();
    o.frequencies = 4;
    o.error_ratio = [100.0; 4];
    let (mut r, state) = seen(System::Gps, 1, 0.0, 30.0);
    r.code = [Code::L1C, Code::L2W, Code::L5Q, Code::L1L].map(Some);
    for (f, frequency) in [F1, F2, 1.17645E9, F1].into_iter().enumerate() {
        r.pseudorange[f] = r.pseudorange[0];
        r.phase[f] = r.pseudorange[0].map(|p| p * frequency / CLIGHT);
    }
    let id = r.satellite;
    let records = [r];
    let mut states = states_at_place(&records);
    for f in 1..4 {
        states.init(StateKey::Bias(f, id), 1e-9, 1.0);
    }
    states.init(StateKey::Ionosphere(id), 2.0, 1.0);
    let nav = Navigation::new(Vec::new(), None);
    let mut tracks = Tracks::default();
    tracks.track_mut(id).spp_valid = true;
    let satellites = [Some(state)];
    let data = EpochData {
        time: records[0].time,
        records: &records,
        satellites: &satellites,
        options: &o,
        nav: &nav,
        tide: [0.0; 3],
    };
    let out = residuals(
        &data,
        Pass::Predicted(0),
        &states,
        &mut tracks,
        &mut [false],
        &mut Vec::new(),
    );
    assert_eq!(out.rows.len(), 8);
    for (row, measurement) in out.rows.iter().enumerate() {
        let delayed = measurement.h.iter().any(|(k, _)| *k == StateKey::CodeDelay);
        assert_eq!(delayed, row == 5, "row {row}");
    }
    // 0.003 m and 0.003 m / sine, the troposphere 0.3 m, the orbit 1 m^2
    let expected = |factor: f64| {
        let a: f64 = factor * 0.003;
        a * a + a * a / 0.25 + 0.09 + 1.0
    };
    for (row, factor) in [(4, 10.0), (5, 1000.0), (6, 1.0), (7, 100.0)] {
        let got = out.variances[row];
        assert!((got - expected(factor)).abs() < 1e-9, "row {row}: {got}");
    }
}

/// The variance of slot `f` takes the values of slot `f`: `varerr` of RTKLIB-EX computed by
/// hand. At 30 degrees the sine is 0.5.
#[test]
fn each_slot_has_the_variance_of_its_own_values() {
    let mut o = estimate();
    o.error_ratio = [100.0, 200.0, 300.0, 400.0];
    (o.phase_error, o.phase_error_elevation) = (0.004, 0.003);
    (o.snr_max, o.snr_error, o.receiver_error) = (52.0, 0.002, 0.5);
    let mut r = record(1, 2.0e7, 0.0);
    r.snr = [42.0, 32.0, 22.0, 12.0].map(Some);
    r.pseudorange_std = [2.0, 4.0, 6.0, 8.0];
    r.phase_std = [4.0, 8.0, 12.0, 16.0];
    let elevation = 30.0_f64.to_radians();
    // For the factor 1: 0.004^2 + 0.003^2 / 0.25 = 5.2e-5, and the signal strength part is
    // 0.002^2 * 10^(f + 1). Both take the square of the factor: 1, 1, 10, 1 for a phase;
    // the error ratio times that for a code. The receiver adds (0.5 * std * 0.2)^2 to a
    // phase and (0.5 * std)^2 to a code.
    let phase = [0.160092, 0.640452, 1.8452, 2.600052];
    let code = [1.92, 22.08, 36477.0, 6424.32];
    for f in 0..4 {
        for (is_code, expected) in [(false, phase[f]), (true, code[f])] {
            let got = measurement_variance(&o, &r, elevation, f, is_code);
            assert!(
                (got - expected).abs() < 1e-9 * expected.max(1.0),
                "slot {f} code {is_code}: {got} {expected}"
            );
        }
    }
}

/// A bias starts from the raw phase and code: the phase has no wind-up and no correction of
/// the receiver antenna, also with both options on.
#[test]
fn a_bias_starts_without_antenna_correction_and_wind_up() {
    let mut o = estimate();
    o.phase_windup = true;
    o.antenna_rover.delta = EnuVector::from_raw([0.3, -0.2, 2.0]);
    o.antenna_rover.phase_centers = [0, 1]
        .map(|slot| PhaseCenter {
            slot,
            offset: EnuVector::from_raw([0.1, 0.2, 0.5]),
            variation: [0.0; 19],
        })
        .to_vec();
    let (delay, cycles) = (5.0, [1000.0, -700.0]);
    let mut states = States::new();
    let mut tracks = Tracks::default();
    let track = tracks.track_mut(gps(1));
    (track.azel, track.windup) = (Some([1.0, 0.8]), 0.75);
    bias_update(&mut states, &mut tracks, &[delayed(1, delay, cycles)], &o);
    let first = 1000.0 * CLIGHT / F1 - 2.0 * delay;
    let second = -700.0 * CLIGHT / F2;
    assert!((bias(&states, 0, 1) - first).abs() < 1e-6);
    assert!((bias(&states, 1, 1) - second).abs() < 1e-6);
}
