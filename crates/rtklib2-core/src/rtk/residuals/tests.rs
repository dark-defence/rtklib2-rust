//! Source of the expected rules: the RTKLIB-EX source (read), unless a test names
//! another source; a test of a known difference names its label and the contrast. In the
//! test docs, `var_i` and `var_j` are the two variance entries of a row
//! (`reference_variances`, `satellite_variances`).

use super::*;
use crate::antenna::{PhaseCenter, ReceiverAntenna, VARIATION_VALUES};
use crate::atmos::ionospheric_mapping;
use crate::consts::{FREQL1, FREQL2, FREQL5, RE_WGS84};
use crate::coord::{EcefPosition, EnuVector, Geodetic, enu_rotation, geodetic_to_ecef};
use crate::ephemeris::GroupDelay;
use crate::rtk::RtkMode;
use crate::rtk::atmosphere::tests::c_prectrop;
use crate::rtk::slip::tests::{c_cycle_length, c_iono_free};
use crate::rtk::{BaselineConstraint, RtkIonosphere, RtkTroposphere};
use crate::signal::Code;
use crate::spp::SnrMask;
use crate::tides::{CONSTITUENTS, OceanLoading, TideOptions};

fn sat(system: System, prn: u8) -> Satellite {
    Satellite::new(system, prn).unwrap()
}

fn g(prn: u8) -> Satellite {
    sat(System::Gps, prn)
}

fn epoch() -> Time {
    Time::from_gps_week(2000, 0.0).unwrap()
}

fn record(satellite: Satellite) -> ObsRecord {
    ObsRecord {
        satellite,
        receiver: Receiver::Rover,
        time: epoch(),
        code: [Some(Code::L1C), Some(Code::L2W), None, None],
        phase: [Some(1.0e8), Some(7.0e7), None, None],
        pseudorange: [Some(2.2e7), Some(2.2e7 + 3.0), None, None],
        doppler: [None; 4],
        snr: [None; 4],
        pseudorange_std: [0.0; 4],
        phase_std: [0.0; 4],
        lli: [0; 4],
    }
}

// ---- zero_difference ----

fn geodetic() -> Geodetic {
    Geodetic::from_raw([35.0 * D2R, 135.0 * D2R, 50.0])
}

/// A point at 2e7 m from the receiver in the direction `east*E + up*U` (ECEF, m).
fn point(rr: &[f64; 3], east: f64, up: f64) -> [f64; 3] {
    let rotation = enu_rotation(&geodetic());
    let mut out = *rr;
    for (k, value) in out.iter_mut().enumerate() {
        *value += 2.0e7 * (east * rotation[0][k] + up * rotation[2][k]);
    }
    out
}

fn state(position: [f64; 3], clock_bias: f64, health: u32) -> SatState {
    SatState {
        transmit_time: epoch(),
        position: EcefPosition::from_raw(position),
        velocity: [0.0; 3],
        clock_bias,
        clock_drift: 0.0,
        variance: 1.0,
        health,
        group_delay: GroupDelay::Tgd(0.0),
    }
}

fn options() -> RtkOptions {
    RtkOptions {
        elevation_mask: 15.0 * D2R,
        ..RtkOptions::default()
    }
}

fn nav() -> Navigation {
    Navigation::new(Vec::new(), None)
}

/// The range of a record, with the owners of the single steps.
fn expected_range(rr: &[f64; 3], state: &SatState) -> f64 {
    let rr = EcefPosition::from_raw(*rr);
    let (distance, unit) = geometric_distance(&state.position, &rr).unwrap();
    let geodetic = ecef_to_geodetic(&rr);
    let (_, elevation) = azimuth_elevation(&geodetic, &unit);
    let zhd = saastamoinen_delay(&geodetic, 90.0 * D2R, 0.0);
    let (mapfh, _) = niell_mapping(epoch(), &geodetic, elevation);
    let mut r = distance;
    r += -CLIGHT * state.clock_bias;
    r += mapfh * zhd;
    r
}

/// A position with a norm up to `RE_WGS84/2` is not a position.
#[test]
fn a_receiver_at_the_origin_gives_an_error() {
    let (records, states) = (vec![record(g(1))], vec![None]);
    let run = |receiver, position: [f64; 3]| {
        zero_difference(
            receiver,
            &records,
            &states,
            &EcefPosition::from_raw(position),
            &options(),
            &nav(),
        )
    };
    assert_eq!(
        run(Receiver::Rover, [0.0; 3]),
        Err(Error::RoverPositionUnknown)
    );
    assert_eq!(
        run(Receiver::Base, [0.0; 3]),
        Err(Error::BasePositionUnknown)
    );
    let half = RE_WGS84 / 2.0;
    assert!(run(Receiver::Rover, [half, 0.0, 0.0]).is_err()); // `<=`
    assert!(run(Receiver::Rover, [half + 1.0, 0.0, 0.0]).is_ok());
}

/// No state, a state with a norm below `RE_WGS84`, and a distance that is 0
/// (the satellite is at the receiver) give no look angles and no residuals.
#[test]
fn a_record_without_state_or_distance_has_nothing() {
    let rr = [RE_WGS84 + 1000.0, 0.0, 0.0];
    let records = vec![record(g(1)), record(g(2)), record(g(3))];
    let states = vec![
        None,
        Some(state([1.0e6, 0.0, 0.0], 0.0, 0)),
        Some(state(rr, 0.0, 0)),
    ];
    let out = zero_difference(
        Receiver::Rover,
        &records,
        &states,
        &EcefPosition::from_raw(rr),
        &options(),
        &nav(),
    )
    .unwrap();
    assert_eq!(out, vec![ZeroDifference::default(); 3]);
}

/// Below the mask the look angles are set and nothing else.
#[test]
fn a_record_below_the_mask_has_look_angles_only() {
    let rr = geodetic_to_ecef(&geodetic()).into_array();
    let low = state(point(&rr, 0.95, 0.05), 0.0, 0);
    let out = zero_difference(
        Receiver::Rover,
        &[record(g(1))],
        &[Some(low)],
        &EcefPosition::from_raw(rr),
        &options(),
        &nav(),
    )
    .unwrap();
    let look = out[0].look.unwrap();
    assert!(look.elevation > 0.0 && look.elevation < 15.0 * D2R);
    assert_eq!(out[0].phase, [None; 4]);
    assert_eq!(out[0].code, [None; 4]);
    assert_eq!(out[0].frequency, [None; 4]);
}

/// An unhealthy satellite has the look angles and nothing else.
#[test]
fn an_unhealthy_record_has_look_angles_only() {
    let rr = geodetic_to_ecef(&geodetic()).into_array();
    let high = point(&rr, 0.0, 1.0);
    let states = [Some(state(high, 0.0, 1)), Some(state(high, 0.0, 0))];
    let records = [record(g(1)), record(g(2))];
    let out = zero_difference(
        Receiver::Rover,
        &records,
        &states,
        &EcefPosition::from_raw(rr),
        &options(),
        &nav(),
    )
    .unwrap();
    assert!(out[0].look.is_some());
    assert_eq!((out[0].phase[0], out[0].code[0]), (None, None));
    assert!(out[1].phase[0].is_some() && out[1].code[0].is_some());
}

/// A slot without a carrier frequency has no residual; a slot at or above
/// `frequencies` is not looked at; GLONASS band 1 without a channel has no frequency.
#[test]
fn a_slot_without_a_carrier_frequency_has_no_residual() {
    let rr = geodetic_to_ecef(&geodetic()).into_array();
    let high = Some(state(point(&rr, 0.0, 1.0), 0.0, 0));
    let mut no_code = record(g(1));
    no_code.code[1] = None;
    let glonass = record(sat(System::Glonass, 1));
    let records = [no_code, glonass, record(g(2))];
    let states = [high, high, high];
    let mut two = options();
    two.frequencies = 2;
    let out = zero_difference(
        Receiver::Rover,
        &records,
        &states,
        &EcefPosition::from_raw(rr),
        &two,
        &nav(),
    )
    .unwrap();
    assert_eq!(out[0].frequency, [Some(FREQL1), None, None, None]);
    assert!(out[0].phase[0].is_some() && out[0].phase[1].is_none());
    assert!(out[0].code[1].is_none());
    assert_eq!(out[1].frequency, [None; 4]);
    assert_eq!(out[2].frequency, [Some(FREQL1), Some(FREQL2), None, None]);
    let mut one = options();
    one.frequencies = 1;
    let out = zero_difference(
        Receiver::Rover,
        &records,
        &states,
        &EcefPosition::from_raw(rr),
        &one,
        &nav(),
    )
    .unwrap();
    assert_eq!(out[2].frequency, [Some(FREQL1), None, None, None]);
    assert_eq!(out[2].phase[1], None);
}

/// Each receiver gets its own antenna: phase and code of each slot move by minus the
/// correction of that antenna, the value of [`ReceiverAntenna::range_corrections`] for the
/// look angles of the record. The third record slot has its own phase center.
#[test]
fn each_receiver_gets_the_correction_of_its_antenna() {
    let rr = geodetic_to_ecef(&geodetic());
    let records = [three_slot_record()];
    let states = [Some(state(point(rr.as_array(), 0.6, 0.8), 1e-4, 0))];
    let antenna = |up: f64| ReceiverAntenna {
        delta: EnuVector::from_raw([0.0, 0.0, up]),
        phase_centers: (0..3)
            .map(|slot| PhaseCenter {
                slot,
                offset: EnuVector::from_raw([0.1 * slot as f64, 0.0, 0.05]),
                variation: [0.001 * (slot + 1) as f64; VARIATION_VALUES],
            })
            .collect(),
    };
    let mut with = RtkOptions {
        frequencies: 3,
        antenna_variation: true,
        antenna_rover: antenna(1.5),
        antenna_base: antenna(-0.7),
        ..options()
    };
    let plain = RtkOptions {
        frequencies: 3,
        ..options()
    };
    for (receiver, own) in [(Receiver::Rover, 1.5), (Receiver::Base, -0.7)] {
        let run = |options: &RtkOptions| {
            zero_difference(receiver, &records, &states, &rr, options, &nav())
                .unwrap()
                .remove(0)
        };
        let (before, after) = (run(&plain), run(&with));
        let look = after.look.unwrap();
        let dant = antenna(own).range_corrections(look.azimuth, look.elevation, true);
        for (slot, want) in dant.into_iter().enumerate().take(3) {
            for code in [false, true] {
                let moved =
                    before.residual(code, slot).unwrap() - after.residual(code, slot).unwrap();
                assert!((moved - want).abs() < 1e-8, "{receiver:?} {slot} {code}");
            }
        }
    }
    with.antenna_variation = false;
    let run = |options: &RtkOptions| {
        zero_difference(Receiver::Rover, &records, &states, &rr, options, &nav()).unwrap()
    };
    assert_ne!(run(&with)[0].phase[0], run(&plain)[0].phase[0]);
}

/// `L*CLIGHT/freq-r-dant` and `P-r-dant` with
/// `r = distance - CLIGHT*clock_bias + mapfh*zhd`. The bits are equal: the test makes the
/// operations in the same order with the owners of the single steps.
#[test]
fn residuals_follow_the_c_formula() {
    let rr = geodetic_to_ecef(&geodetic()).into_array();
    let high = state(point(&rr, 0.2, 0.8), 1.0e-4, 0);
    let r = expected_range(&rr, &high);
    let record = record(g(1));
    let out = zero_difference(
        Receiver::Rover,
        core::slice::from_ref(&record),
        &[Some(high)],
        &EcefPosition::from_raw(rr),
        &options(),
        &nav(),
    )
    .unwrap();
    let (l, p) = (record.phase[0].unwrap(), record.pseudorange[0].unwrap());
    let dant = 0.0;
    assert_eq!(out[0].phase[0], Some(l * CLIGHT / FREQL1 - r - dant));
    assert_eq!(out[0].code[0], Some(p - r - dant));
    let (l2, p2) = (record.phase[1].unwrap(), record.pseudorange[1].unwrap());
    assert_eq!(out[0].phase[1], Some(l2 * CLIGHT / FREQL2 - r - dant));
    assert_eq!(out[0].code[1], Some(p2 - r - dant));
    // the clock term and the troposphere term are in r: the range is not the distance
    let (distance, _) = geometric_distance(&high.position, &EcefPosition::from_raw(rr)).unwrap();
    assert!((r - distance - (-CLIGHT * 1.0e-4)).abs() > 1.0);
}

fn iono_free_options(frequencies: usize) -> RtkOptions {
    RtkOptions {
        frequencies,
        ionosphere: RtkIonosphere::IonoFree,
        ..options()
    }
}

/// A GPS record with the codes L1C, L2W and L5Q in the slots 0 to 2.
fn three_slot_record() -> ObsRecord {
    let mut record = record(g(1));
    record.code[2] = Some(Code::L5Q);
    record.phase[2] = Some(6.0e7);
    record.pseudorange[2] = Some(2.2e7 + 4.0);
    record
}

/// Runs `zero_difference` for one record of a high satellite and gives the result with
/// the range `r`.
fn iono_free_run(record: &ObsRecord, options: &RtkOptions) -> (ZeroDifference, f64) {
    let rr = geodetic_to_ecef(&geodetic()).into_array();
    let high = state(point(&rr, 0.2, 0.8), 1.0e-4, 0);
    let r = expected_range(&rr, &high);
    let records = core::slice::from_ref(record);
    let out = zero_difference(
        Receiver::Rover,
        records,
        &[Some(high)],
        &EcefPosition::from_raw(rr),
        options,
        &nav(),
    );
    (out.unwrap().remove(0), r)
}

/// With the ionosphere-free combination: slot 0 phase
/// `C1*L0*CLIGHT/freq1+C2*L2*CLIGHT/freq2-r-dant_if` and code `C1*P0+C2*P2-r-dant_if`,
/// with `dant_if` 0.0 and the frequency 1.0; the other slots stay empty. The values come
/// from `c_iono_free`, the same formulas.
#[test]
fn zero_difference_makes_the_ionosphere_free_residuals() {
    let record = record(g(1));
    let (out, r) = iono_free_run(&record, &iono_free_options(2));
    let (l, p) = ((1.0e8, 7.0e7), (2.2e7, 2.2e7 + 3.0));
    assert_eq!(
        out.phase[0],
        Some(c_iono_free(FREQL1, FREQL2, l, true) - r - 0.0)
    );
    assert_eq!(
        out.code[0],
        Some(c_iono_free(FREQL1, FREQL2, p, false) - r - 0.0)
    );
    assert_eq!(out.frequency[0], Some(1.0));
    for slot in 1..4 {
        let (phase, code, frequency) = (out.phase[slot], out.code[slot], out.frequency[slot]);
        assert_eq!((phase, code, frequency), (None, None, None));
    }
}

/// A missing phase or pseudorange of one of the two slots leaves that residual out; no
/// code in slot 1 means no frequency, so nothing at all, also no `frequency[0]`.
#[test]
fn the_ionosphere_free_residual_needs_both_slots() {
    let options = iono_free_options(2);
    let mut no_phase = record(g(1));
    no_phase.phase[1] = None;
    let (out, _) = iono_free_run(&no_phase, &options);
    assert_eq!((out.phase[0], out.code[0].is_some()), (None, true));
    let mut zero_phase = record(g(1));
    zero_phase.phase[0] = Some(0.0);
    let (out, _) = iono_free_run(&zero_phase, &options);
    assert_eq!((out.phase[0], out.code[0].is_some()), (None, true));
    let mut no_code = record(g(1));
    no_code.pseudorange[0] = None;
    let (out, _) = iono_free_run(&no_code, &options);
    assert_eq!((out.code[0], out.phase[0].is_some()), (None, true));
    let mut one_code = record(g(1));
    one_code.pseudorange[1] = None;
    let (out, _) = iono_free_run(&one_code, &options);
    assert_eq!((out.code[0], out.phase[0].is_some()), (None, true));
    let mut no_signal = record(g(1));
    no_signal.code[1] = None;
    let (out, _) = iono_free_run(&no_signal, &options);
    assert_eq!(out.phase, [None; 4]);
    assert_eq!(out.code, [None; 4]);
    assert_eq!(out.frequency, [None; 4]);
}

/// The second slot of the combination: with 3 frequencies a GPS record uses slot 2 and
/// `FREQL5`, with 2 frequencies slot 1 and `FREQL2`.
#[test]
fn the_ionosphere_free_residual_takes_the_slot_of_seliflc() {
    let record = three_slot_record();
    for (frequencies, freq2, l2, p2) in [
        (3, FREQL5, 6.0e7, 2.2e7 + 4.0),
        (2, FREQL2, 7.0e7, 2.2e7 + 3.0),
    ] {
        let (out, r) = iono_free_run(&record, &iono_free_options(frequencies));
        assert_eq!(
            out.phase[0],
            Some(c_iono_free(FREQL1, freq2, (1.0e8, l2), true) - r - 0.0)
        );
        assert_eq!(
            out.code[0],
            Some(c_iono_free(FREQL1, freq2, (2.2e7, p2), false) - r - 0.0)
        );
        assert_eq!(out.frequency, [Some(1.0), None, None, None]);
    }
}

/// A phase or code value of 0.0 gives no residual, and a
/// residual that is exactly 0.0 counts as missing.
#[test]
fn a_zero_value_or_a_zero_residual_is_missing() {
    let rr = geodetic_to_ecef(&geodetic()).into_array();
    let high = state(point(&rr, 0.2, 0.8), 0.0, 0);
    let r = expected_range(&rr, &high);
    let mut zero_phase = record(g(1));
    zero_phase.phase[0] = Some(0.0);
    let mut exact = record(g(2));
    exact.pseudorange[0] = Some(r); // `P-r-dant` is exactly 0.0
    let mut no_code = record(g(3));
    no_code.pseudorange[0] = None;
    let records = [zero_phase, exact, no_code];
    let states = [Some(high); 3];
    let out = zero_difference(
        Receiver::Rover,
        &records,
        &states,
        &EcefPosition::from_raw(rr),
        &options(),
        &nav(),
    )
    .unwrap();
    assert_eq!((out[0].phase[0], out[0].code[0].is_some()), (None, true));
    assert_eq!((out[1].code[0], out[1].phase[0].is_some()), (None, true));
    assert_eq!((out[2].code[0], out[2].phase[0].is_some()), (None, true));
}

// ---- common_satellites ----

fn look(elevation: f64) -> ZeroDifference {
    ZeroDifference {
        look: Some(Look {
            unit: [0.0; 3],
            azimuth: 0.0,
            elevation,
        }),
        ..ZeroDifference::default()
    }
}

/// Two sorted lists with gaps on both sides; the common satellites come in
/// order with both indexes. The base elevation of G02 is above the mask, of G04 equal
/// to it, of G06 one bit below; E01 is above.
#[test]
fn common_satellites_are_found_in_order_with_the_mask() {
    let mask = 15.0 * D2R;
    let rover: Vec<_> = [g(1), g(2), g(4), g(6), sat(System::Galileo, 1)]
        .map(record)
        .into();
    let base: Vec<_> = [
        g(2),
        g(3),
        g(4),
        g(5),
        g(6),
        sat(System::Galileo, 1),
        sat(System::Galileo, 3),
    ]
    .map(record)
    .into();
    let below = f64::from_bits(mask.to_bits() - 1);
    let elevations = [0.5, 0.5, mask, 0.5, below, 0.5, 0.5];
    let differences: Vec<_> = elevations.map(look).into();
    assert_eq!(
        common_satellites(&rover, &base, &differences, mask),
        vec![(1, 0), (2, 2), (4, 5)]
    );
    assert_eq!(common_satellites(&rover, &base, &differences, 0.75), vec![]);
    assert_eq!(common_satellites(&rover, &[], &[], mask), vec![]);
}

/// A base record without look angles has the elevation 0.0, so a mask of 0.0 takes it and
/// a mask above does not.
#[test]
fn a_base_record_without_look_angles_has_the_elevation_zero() {
    let rover = [record(g(1))];
    let base = [record(g(1))];
    let none = [ZeroDifference::default()];
    assert_eq!(common_satellites(&rover, &base, &none, 0.0), vec![(0, 0)]);
    assert_eq!(common_satellites(&rover, &base, &none, 0.1), vec![]);
}

// ---- measurement_variance ----

fn variance_options() -> RtkOptions {
    RtkOptions {
        phase_error: 0.5,
        phase_error_elevation: 0.25,
        phase_error_baseline: 0.5,
        clock_stability: 0.0,
        error_ratio: [300.0, 600.0, 300.0, 300.0],
        ..RtkOptions::default()
    }
}

fn terms(system: System, frequency: usize, code: bool) -> VarianceTerms {
    VarianceTerms {
        system,
        elevation: 90.0 * D2R, // sin is exactly 1.0
        snr_rover: 0.0,
        snr_base: 0.0,
        rover_std: 0.0,
        baseline: 0.0,
        dt: 0.0,
        frequency,
        code,
        iono_free_factor: 1.0,
    }
}

/// Phase `fact=error_ratio[frq]/error_ratio[0]`, code `fact=error_ratio[frq]`,
/// `var=2.0*(a*a+b*b/sinel/sinel+c*c)+d*d` with powers of two, so the tolerance is 0. GPS
/// phase: a=0.5, b=0.25: 2*(0.25+0.0625). Phase on frequency 2: fact 2. Code on frequency
/// 2: fact 600, a=300, b=150. GLONASS phase: fact 1.5, a=0.75, b=0.375.
#[test]
fn variances_of_gps_and_glonass_are_exact() {
    let o = variance_options();
    let var = |s, f, c| measurement_variance(&o, &terms(s, f, c));
    assert_eq!(var(System::Gps, 0, false), 0.625);
    assert_eq!(var(System::Gps, 1, false), 2.5);
    assert_eq!(var(System::Gps, 1, true), 225000.0);
    assert_eq!(var(System::Glonass, 0, false), 1.40625);
}

/// The factor of each system, phase on
/// frequency 1 with `b=0`: `2*(fact*0.5)^2`.
#[test]
fn each_system_has_its_error_factor() {
    let o = RtkOptions {
        phase_error_elevation: 0.0,
        ..variance_options()
    };
    let var = |s| measurement_variance(&o, &terms(s, 0, false));
    assert_eq!(var(System::Gps), 0.5);
    assert_eq!(var(System::Glonass), 1.125);
    assert_eq!(var(System::Galileo), 0.5);
    assert_eq!(var(System::Qzss), 0.5);
    assert_eq!(var(System::BeiDou), 0.5);
    assert_eq!(var(System::Navic), 1.125);
    assert_eq!(var(System::Sbas), 4.5);
}

fn close(value: f64, expected: f64) {
    assert!(
        (value - expected).abs() <= 1e-15 * expected.abs(),
        "{value} against {expected}"
    );
}

/// With `dt` and `bl` not 0 and the elevation of 30 degrees. The expected
/// numbers come from the formula worked out in double precision outside the code:
/// GLONASS code on frequency 2 (fact 900, a=450, b=225, c=0.5*10000/1e4,
/// d=CLIGHT*1e-9*2) and GPS code on frequency 1 (fact 300).
#[test]
fn variances_with_baseline_clock_and_elevation() {
    let o = RtkOptions {
        clock_stability: 1e-9,
        ..variance_options()
    };
    let all = VarianceTerms {
        elevation: 30.0 * D2R,
        baseline: 10000.0,
        dt: 2.0,
        ..terms(System::Glonass, 1, true)
    };
    close(measurement_variance(&o, &all), 810000.8595020716);
    let plain = VarianceTerms {
        elevation: 30.0 * D2R,
        ..terms(System::Gps, 0, true)
    };
    let o = RtkOptions {
        phase_error_baseline: 0.0,
        ..variance_options()
    };
    close(measurement_variance(&o, &plain), 90000.00000000001);
}

/// The SNR term for `snr_error>0`, with the SNR as a 32-bit value (40.3 is
/// 40.29999923706055 in `f64`). Rover 40.3 and base 60 (above `snr_max`, the maximum
/// is 0 dB: the factor is 1); and rover 40.3 and base 45.7. The numbers are worked out
/// in double precision outside the code. With `snr_error` of 0 there is no term.
#[test]
fn the_snr_term_uses_the_float_values() {
    let o = RtkOptions {
        snr_error: 0.5,
        snr_max: 52.0,
        ..variance_options()
    };
    let with = |rover, base| VarianceTerms {
        snr_rover: rover,
        snr_base: base,
        ..terms(System::Gps, 0, false)
    };
    close(
        measurement_variance(&o, &with(40.3, 60.0)),
        4.572771620020209,
    );
    close(
        measurement_variance(&o, &with(40.3, 45.7)),
        5.389220229677626,
    );
    let off = RtkOptions {
        snr_error: 0.0,
        ..o
    };
    assert_eq!(measurement_variance(&off, &with(40.3, 45.7)), 0.625);
}

/// With `IonoFree` the variance is exactly `iono_free_factor` times the one without it,
/// for phase and code, with and without the SNR term (the factor comes after it); with
/// `Estimate` it does not change. The port does not use the factor 9 of RTKLIB-EX. Known
/// difference KD-RK11 of the module documentation of `rtklib2_core::rtk`: RTKLIB-EX
/// multiplies by 9; expected values follow the rule of rtklib2.
#[test]
fn measurement_variance_has_the_ionosphere_free_factor() {
    let factor = 8.87;
    for code in [false, true] {
        let mut plain = None;
        for snr_error in [0.0, 100.0] {
            let mut terms = terms(System::Gps, 1, code);
            terms.snr_rover = 40.0;
            terms.snr_base = 45.0;
            terms.iono_free_factor = factor;
            let with = |ionosphere| {
                let options = RtkOptions {
                    ionosphere,
                    snr_error,
                    ..variance_options()
                };
                measurement_variance(&options, &terms)
            };
            let off = with(RtkIonosphere::Off);
            assert!(off.is_finite() && off > 0.0);
            assert_eq!(with(RtkIonosphere::IonoFree), off * factor);
            assert_eq!(with(RtkIonosphere::Estimate), off);
            // the SNR term is in the value that is multiplied
            assert_ne!(plain.replace(off), Some(off));
        }
    }
}

/// The receiver error term is `(2*std)^2` for code and `(2*std*0.2)^2` for phase, added
/// after the other terms and before the ionosphere-free factor (4 here). A deviation of 0
/// and a factor of 0 add nothing.
#[test]
fn measurement_variance_adds_the_receiver_error_term() {
    let options = RtkOptions {
        receiver_error: 2.0,
        ..variance_options()
    };
    let with = |code, std| VarianceTerms {
        rover_std: std,
        iono_free_factor: 4.0,
        ..terms(System::Gps, 0, code)
    };
    let var = |options: &RtkOptions, code, std| measurement_variance(options, &with(code, std));
    // phase 0.625, code (fact 300): 2*(150^2 + 75^2) = 56250
    assert_eq!(var(&options, true, 0.5), 56250.0 + 1.0);
    let phase = 2.0 * f64::from(0.02_f32) * 0.2;
    assert_eq!(var(&options, false, 0.02), 0.625 + phase * phase);
    assert_eq!(var(&options, true, 0.0), 56250.0);
    let iono_free = RtkOptions {
        ionosphere: RtkIonosphere::IonoFree,
        ..options.clone()
    };
    assert_eq!(var(&iono_free, true, 0.5), (56250.0 + 1.0) * 4.0);
    assert_eq!(var(&variance_options(), true, 0.5), 56250.0);
}

/// Both variances of a double difference take the deviation of the rover record of their
/// own satellite, code from the pseudorange and phase from the phase deviation. The base
/// records are not read.
#[test]
fn the_receiver_error_term_reads_the_rover_record_only() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    let plain = case.run(true);
    case.options.receiver_error = 1.0;
    for record in &mut case.base_records {
        record.pseudorange_std = [9.0; 4];
        record.phase_std = [9.0; 4];
    }
    let base_only = case.run(true);
    assert_eq!(base_only.reference_variances, plain.reference_variances);
    assert_eq!(base_only.satellite_variances, plain.satellite_variances);
    case.records[1].pseudorange_std[0] = 3.0; // G02, the reference
    case.records[0].phase_std[0] = 5.0; // G01, the other satellite
    let out = case.run(true);
    let added = |a: &[f64], b: &[f64]| [a[0] - b[0], a[1] - b[1]];
    let reference = added(&out.reference_variances, &plain.reference_variances);
    assert_eq!(reference, [0.0, 9.0]);
    close(
        out.satellite_variances[0] - plain.satellite_variances[0],
        1.0,
    );
    assert_eq!(out.satellite_variances[1], plain.satellite_variances[1]);
}

/// `validate` does not reject an error ratio of 0, so `measurement_variance` runs with it.
/// Phase with `error_ratio[0]` of 0: `0/0` is NaN for the first frequency, and
/// another ratio above 0 divided by 0 is infinity (the variance is infinity, or NaN
/// with an error term of 0 since `inf*0` is NaN); code with a ratio of 0 has the factor
/// 0 and keeps the baseline and clock terms.
#[test]
fn an_error_ratio_of_zero_does_what_c_does() {
    let o = RtkOptions {
        error_ratio: [0.0, 300.0, 300.0, 300.0],
        ..variance_options()
    };
    assert!(RtkOptions::validate(&o).is_ok());
    assert!(measurement_variance(&o, &terms(System::Gps, 0, false)).is_nan());
    assert_eq!(
        measurement_variance(&o, &terms(System::Gps, 1, false)),
        f64::INFINITY
    );
    let no_error = RtkOptions {
        phase_error: 0.0,
        phase_error_elevation: 0.0,
        ..o.clone()
    };
    assert!(measurement_variance(&no_error, &terms(System::Gps, 1, false)).is_nan());
    let with_baseline = VarianceTerms {
        baseline: 10000.0,
        ..terms(System::Gps, 0, true)
    };
    // fact 0: a=b=0; c=0.5, so 2*(0+0+0.25)
    assert_eq!(measurement_variance(&o, &with_baseline), 0.5);
}

// ---- double_difference_covariance ----

/// Two groups of 2 and 1 rows. The element `(k+i, k+j)` is `ri[k+i]` plus `rj[k+i]` on
/// the diagonal; the others are 0.0. The matrix, with the element `(a, b)` at `a + b*3`,
/// is [[11, 1, 0], [2, 22, 0], [0, 0, 33]]. An empty group changes nothing.
#[test]
fn the_covariance_is_the_c_block_matrix() {
    let (ri, rj) = ([1.0, 2.0, 3.0], [10.0, 20.0, 30.0]);
    let expected = vec![11.0, 2.0, 0.0, 1.0, 22.0, 0.0, 0.0, 0.0, 33.0];
    assert_eq!(double_difference_covariance(&[2, 1], &ri, &rj), expected);
    assert_eq!(double_difference_covariance(&[2, 0, 1], &ri, &rj), expected);
    assert_eq!(double_difference_covariance(&[], &[], &[]), vec![]);
}

// ---- double_differences ----

/// Satellites with the rover elevation (degrees); index `k` of the list gives the unit
/// vector `[0.5k, 0.25, 0.125k]`, the rover phase `10+0.25k` and code `20+0.25k`, the
/// base phase 10 and code 20, the carrier frequency CLIGHT (so `CLIGHT/freq` is 1.0) and
/// bias states with the value 0 and the variance 1. The double difference of the
/// reference `i` and the satellite `j` is then `0.25*(k_i-k_j)` for phase and code.
struct Case {
    records: Vec<ObsRecord>,
    base_records: Vec<ObsRecord>,
    pairs: Vec<(usize, usize)>,
    rover: Vec<ZeroDifference>,
    base: Vec<ZeroDifference>,
    states: States,
    options: RtkOptions,
    tracks: Tracks,
    events: Vec<RtkEvent>,
    base_position: [f64; 3],
    dt: f64,
    nav: Navigation,
}

fn unit(k: usize) -> [f64; 3] {
    [0.5 * k as f64, 0.25, 0.125 * k as f64]
}

impl Case {
    fn new(list: &[(Satellite, f64)]) -> Case {
        let mut states = States::new();
        for (k, value) in [3.0, 4.0, 0.0].into_iter().enumerate() {
            states.init(StateKey::Position(k), value, 1.0);
        }
        let (mut records, mut rover, mut base) = (Vec::new(), Vec::new(), Vec::new());
        for (k, (satellite, degrees)) in list.iter().enumerate() {
            let rover_offset = 0.25 * k as f64;
            records.push(record(*satellite));
            rover.push(ZeroDifference {
                look: Some(Look {
                    unit: unit(k),
                    azimuth: 0.0,
                    elevation: degrees * D2R,
                }),
                phase: [Some(10.0 + rover_offset), None, None, None],
                code: [Some(20.0 + rover_offset), None, None, None],
                frequency: [Some(CLIGHT), None, None, None],
            });
            base.push(ZeroDifference {
                phase: [Some(10.0), None, None, None],
                code: [Some(20.0), None, None, None],
                ..ZeroDifference::default()
            });
            states.init(StateKey::Bias(0, *satellite), 0.0, 1.0);
        }
        let options = RtkOptions {
            frequencies: 1,
            phase_error: 0.5,
            phase_error_elevation: 0.0,
            phase_error_baseline: 0.0,
            clock_stability: 0.0,
            ..RtkOptions::default()
        };
        Case {
            base_records: records.clone(),
            pairs: (0..records.len()).map(|k| (k, k)).collect(),
            records,
            rover,
            base,
            states,
            options,
            tracks: Tracks::new(),
            events: Vec::new(),
            base_position: [0.0; 3],
            dt: 0.0,
            nav: Navigation::new(Vec::new(), None),
        }
    }

    fn track(&mut self, satellite: Satellite) -> &mut super::super::state::SatTrack {
        self.tracks.track_mut(satellite, 1, 20, 0)
    }

    /// A pass of the iteration loop (`true`, `Iteration(0)`) or the pass after the update
    /// (`false`, `PostFit`).
    fn run(&mut self, build_rows: bool) -> DoubleDifferences {
        let pass = if build_rows {
            DoubleDifferencePass::Iteration(0)
        } else {
            DoubleDifferencePass::PostFit
        };
        self.run_pass(pass)
    }

    fn run_pass(&mut self, pass: DoubleDifferencePass) -> DoubleDifferences {
        let input = DoubleDifferenceInput {
            records: &self.records,
            base_records: &self.base_records,
            rover: &self.rover,
            base: &self.base,
            pairs: &self.pairs,
            states: &self.states,
            base_position: &EcefPosition::from_raw(self.base_position),
            time: epoch(),
            dt: self.dt,
            options: &self.options,
            nav: &self.nav,
        };
        double_differences(&input, &mut self.tracks, &mut self.events, pass)
    }
}

/// The reference, the satellite and the kind of each trace row.
fn trace(out: &DoubleDifferences) -> Vec<(Satellite, Satellite, ResidualKind)> {
    let list = out.trace.iter();
    list.map(|row| (row.reference, row.satellite, row.kind))
        .collect()
}

use ResidualKind::{Code as P, Phase as L};

/// The reference is the satellite with the highest rover elevation (G02); phase rows
/// come before code rows; a phase row has the coefficients `-e_i+e_j` and the two biases
/// with `CLIGHT/freq` of 1 and -1; a code row has the position only; `var_i` and `var_j` are
/// the variances of the measurement (phase `2*0.5^2`, code `2*(300*0.5)^2`); the
/// residuals of the satellites are saved after all were cleared; the trace row has the
/// lock of the satellite, the value and the variance of its bias state; the valid flags
/// are set for phase only.
#[test]
fn the_reference_has_the_highest_elevation_and_the_rows_are_built() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0), (g(3), 45.0)]);
    case.track(g(10)).code_residual[0] = Some(7.0);
    case.track(g(3)).lock[0] = 5;
    let out = case.run(true);
    assert_eq!(
        trace(&out),
        [
            (g(2), g(1), L),
            (g(2), g(3), L),
            (g(2), g(1), P),
            (g(2), g(3), P)
        ]
    );
    assert_eq!(out.group_sizes, [2, 2]);
    assert_eq!(out.reference_variances, [0.5, 0.5, 45000.0, 45000.0]);
    assert_eq!(out.satellite_variances, out.reference_variances);
    let pos = StateKey::Position;
    let bias = |s| StateKey::Bias(0, s);
    let first = &out.rows[0]; // G02 (k=1) against G01 (k=0)
    assert_eq!(first.v, 0.25);
    assert_eq!(
        first.h,
        [
            (pos(0), -0.5),
            (pos(1), 0.0),
            (pos(2), -0.125),
            (bias(g(2)), 1.0),
            (bias(g(1)), -1.0)
        ]
    );
    assert_eq!(out.rows[1].v, -0.25); // against G03 (k=2)
    assert_eq!(out.rows[2].h, first.h[..3]);
    assert_eq!(out.rows.len(), 4);
    let row = &out.trace[1];
    assert_eq!((row.residual, row.lock), (-0.25, 5));
    assert_eq!((row.bias, row.bias_variance), (None, Some(1.0)));
    assert_eq!((row.reference_variance, row.satellite_variance), (0.5, 0.5));
    let t = |s| case.tracks.get(s).unwrap().clone();
    assert_eq!(t(g(1)).phase_residual[0], Some(0.25));
    assert_eq!(t(g(3)).code_residual[0], Some(-0.25));
    assert_eq!(t(g(2)).phase_residual[0], None); // the reference
    assert_eq!(t(g(10)).code_residual[0], None);
    assert!(t(g(1)).valid[0] && t(g(2)).valid[0] && t(g(3)).valid[0]);
    assert!(case.events.is_empty());
}

/// A later satellite with the same elevation replaces the reference (`>=`);
/// a lower one does not.
#[test]
fn a_later_satellite_with_equal_elevation_becomes_the_reference() {
    let mut case = Case::new(&[(g(1), 60.0), (g(2), 60.0), (g(3), 30.0)]);
    let out = case.run(true);
    assert_eq!(trace(&out)[..2], [(g(2), g(1), L), (g(2), g(3), L)]);
}

/// The reference is the highest valid satellite without a slip bit; only when every
/// valid satellite has one it is the highest valid one. Only bit 0 of `slip` counts.
/// Cases: a) G02 is higher but slipped; b) the first valid satellite G01 is slipped and
/// a lower one is free; c) the first valid G01 is the highest and slipped, two others
/// are free (RTKLIB-EX keeps G01); d) a saved base LLI bit (0x10, bits 5-4) is no slip;
/// d2) the half-cycle bit 0x02 is no slip; e) all three slipped: the highest; f) a tie
/// of elevation: the later satellite, free or all slipped. Known difference KD-RK8 of
/// the module documentation of `rtklib2_core::rtk`: in cases b, c, e and the tie of f with
/// all satellites slipped, RTKLIB-EX keeps the first valid satellite G01 as the
/// reference; expected values follow the rule of rtklib2.
#[test]
fn a_slipped_satellite_is_the_reference_only_when_all_have_a_slip() {
    let reference = |list: &[(Satellite, f64)], slipped: &[(Satellite, u8)]| {
        let mut case = Case::new(list);
        for (satellite, bits) in slipped {
            case.track(*satellite).slip[0] = *bits;
        }
        trace(&case.run(true))[0].0
    };
    let (a, b) = ([(g(1), 40.0), (g(2), 80.0)], [(g(1), 40.0), (g(2), 30.0)]);
    assert_eq!(reference(&a, &[(g(2), 1)]), g(1)); // a
    assert_eq!(reference(&b, &[(g(1), 1)]), g(2)); // b
    let c = [(g(1), 80.0), (g(2), 40.0), (g(3), 50.0)];
    assert_eq!(reference(&c, &[(g(1), 1)]), g(3)); // c
    assert_eq!(reference(&a, &[(g(2), 0x10)]), g(2)); // d
    assert_eq!(reference(&a, &[(g(2), 0x02)]), g(2)); // d2
    let all = [(g(1), 1), (g(2), 1), (g(3), 1)];
    let e = [(g(1), 40.0), (g(2), 80.0), (g(3), 50.0)];
    assert_eq!(reference(&e, &all), g(2)); // e
    let f = [(g(1), 60.0), (g(2), 60.0), (g(3), 30.0)];
    assert_eq!(reference(&f, &[]), g(2)); // f
    assert_eq!(reference(&f, &all), g(2)); // f
    let f = [(g(1), 60.0), (g(2), 60.0), (g(3), 80.0)];
    assert_eq!(reference(&f, &[(g(3), 1)]), g(2)); // f
}

/// SBAS is never the reference but is a satellite of the group of GPS. Without
/// a GPS satellite there is no reference and no row.
#[test]
fn sbas_is_never_the_reference() {
    let sbas = |prn| sat(System::Sbas, prn);
    let mut case = Case::new(&[(g(1), 40.0), (sbas(120), 80.0)]);
    let out = case.run(true);
    assert_eq!(trace(&out), [(g(1), sbas(120), L), (g(1), sbas(120), P)]);
    assert_eq!(out.reference_variances, [0.5, 45000.0]);
    assert_eq!(out.satellite_variances, [4.5, 405000.0]); // SBAS factor 3
    let mut case = Case::new(&[(sbas(120), 80.0), (sbas(121), 40.0)]);
    let out = case.run(true);
    assert_eq!((out.rows.len(), out.group_sizes.len()), (0, 0));
}

/// The systems form separate groups in the order GPS, GLONASS, Galileo, BeiDou, QZSS,
/// NavIC, whatever the order of the input. In each group the phase comes before the
/// code. The second satellite of each system is the higher one, so it is the reference;
/// the variance has the factor of the system (GLONASS and NavIC 1.5).
#[test]
fn systems_form_separate_groups_in_the_c_order() {
    let order = [
        System::Qzss,
        System::Gps,
        System::Navic,
        System::Galileo,
        System::Glonass,
        System::BeiDou,
    ];
    let prns = |system: System| match system {
        System::Qzss => (193, 194),
        _ => (1, 2),
    };
    let list: Vec<_> = order
        .iter()
        .flat_map(|s| {
            let (a, b) = prns(*s);
            [(sat(*s, a), 30.0), (sat(*s, b), 50.0)]
        })
        .collect();
    let mut case = Case::new(&list);
    let out = case.run(true);
    let expected: Vec<_> = [
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::BeiDou,
        System::Qzss,
        System::Navic,
    ]
    .iter()
    .flat_map(|s| {
        let (a, b) = prns(*s);
        [(sat(*s, b), sat(*s, a), L), (sat(*s, b), sat(*s, a), P)]
    })
    .collect();
    assert_eq!(trace(&out), expected);
    assert_eq!(out.group_sizes, [1; 12]);
    let phase: Vec<_> = out.reference_variances.iter().step_by(2).collect();
    assert_eq!(phase, [&0.5, &1.125, &0.5, &0.5, &0.5, &1.125]);
}

/// The bias terms. G02 (reference, k=1) has the bias 3 and the frequency
/// CLIGHT; G01 has the bias 1 and the frequency CLIGHT/2. `CLIGHT/freq` is 1 and 2:
/// `v = 0.25 - (1*3 - 2*1) = -0.75`, `H` has 1 and -2 for the two biases.
#[test]
fn the_bias_terms_change_the_residual_and_the_coefficients() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.rover[0].frequency[0] = Some(CLIGHT / 2.0);
    case.states.init(StateKey::Bias(0, g(2)), 3.0, 1.0);
    case.states.init(StateKey::Bias(0, g(1)), 1.0, 1.0);
    let out = case.run(true);
    assert_eq!(out.rows[0].v, -0.75);
    assert_eq!(
        out.rows[0].h[3..],
        [
            (StateKey::Bias(0, g(2)), 1.0),
            (StateKey::Bias(0, g(1)), -2.0)
        ]
    );
    assert_eq!(
        (out.trace[0].bias, out.trace[0].bias_variance),
        (Some(1.0), Some(1.0))
    );
    assert_eq!(out.rows[1].v, 0.25); // code: no bias
}

/// A phase residual of 7.75 (limit 5) is rejected: no row and no trace row, the group
/// has size 0, the residual is saved, the valid flag of the satellite is false,
/// `reject_count` is 1, one event is pushed, and the reference is not valid (no accepted
/// phase row). A code residual of 19.75 passes (limit 30), one of 40.25 is rejected and
/// also clears the valid flag that the phase row set (the valid flag is cleared for code
/// too).
#[test]
fn a_large_residual_is_rejected() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.rover[0].phase[0] = Some(2.5); // v = 0.25 - (2.5 - 10) = 7.75
    let out = case.run(true);
    assert_eq!(trace(&out), [(g(2), g(1), P)]);
    assert_eq!(out.group_sizes, [0, 1]);
    let t = case.tracks.get(g(1)).unwrap();
    assert_eq!((t.valid[0], t.reject_count[0]), (false, 1));
    assert_eq!(t.phase_residual[0], Some(7.75));
    assert!(case.tracks.get(g(2)).is_none_or(|t| !t.valid[0]));
    assert_eq!(
        case.events,
        [RtkEvent::OutlierRejected {
            reference: g(2),
            satellite: g(1),
            kind: L,
            frequency: 0,
            residual: 7.75
        }]
    );
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.rover[0].code[0] = Some(0.5); // v = 0.25 - (0.5 - 20) = 19.75
    assert_eq!(case.run(true).rows.len(), 2);
    assert!(case.events.is_empty());
    case.rover[0].code[0] = Some(-20.0); // v = 40.25
    let out = case.run(true);
    assert_eq!(trace(&out), [(g(2), g(1), L)]);
    let t = case.tracks.get(g(1)).unwrap();
    assert_eq!((t.valid[0], t.reject_count[0]), (false, 1));
    assert!(matches!(
        case.events[..],
        [RtkEvent::OutlierRejected { kind: P, residual, .. }] if residual == 40.25
    ));
}

/// With the variance of a bias state exactly `bias_std^2` (4*4, computed
/// as the product) the limit is 10 times larger: 7.75 passes (limit 50); for the
/// second satellite and for the reference. With a variance one bit above it is rejected
/// again, and one bit below too.
#[test]
fn a_new_bias_opens_the_outlier_limit() {
    let key = |s| StateKey::Bias(0, s);
    let run = |satellite: Satellite, variance: f64| {
        let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
        case.options.bias_std = 4.0;
        case.rover[0].phase[0] = Some(2.5); // v = 7.75
        case.states.init(key(satellite), 0.0, variance);
        (case.run(true).rows.len(), case.events.len())
    };
    assert_eq!(run(g(1), 16.0), (2, 0)); // the second satellite
    assert_eq!(run(g(2), 16.0), (2, 0)); // the reference
    let above = f64::from_bits(16.0f64.to_bits() + 1);
    let below = f64::from_bits(16.0f64.to_bits() - 1);
    assert_eq!(run(g(1), above), (1, 1));
    assert_eq!(run(g(1), below), (1, 1));
}

/// For a phase row `var_i` gets 0.01 when the rover record of the reference
/// has the half-cycle bit (0x02) in the slot and `var_j` gets it when the rover record of
/// the other satellite has it; the code row gets nothing; bit 0 alone gets nothing.
#[test]
fn the_half_cycle_flag_adds_to_the_phase_variance() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.records[1].lli[0] = 0x02; // the reference G02
    let out = case.run(true);
    assert_eq!(out.reference_variances, [0.5 + 0.01, 45000.0]);
    assert_eq!(out.satellite_variances, [0.5, 45000.0]);
    case.records[1].lli[0] = 0x01;
    case.records[0].lli[0] = 0x03; // the other satellite G01
    let out = case.run(true);
    assert_eq!(out.reference_variances, [0.5, 45000.0]);
    assert_eq!(out.satellite_variances, [0.5 + 0.01, 45000.0]);
}

/// With the ionosphere-free combination a half-cycle flag in the second slot (slot 1
/// with 2 frequencies) of the rover record adds 0.01 to the phase variance, as a flag in
/// slot 0 does (RTKLIB-EX reads slot 0 only); the code rows stay. A flag in slot 2 adds
/// nothing. Flags in slot 0 and in the second slot of one record add 0.01 once. G01 is
/// the other satellite j. Known difference KD-RK9 of the module documentation of
/// `rtklib2_core::rtk`: RTKLIB-EX reads slot 0 only; expected values follow the rule of
/// rtklib2.
#[test]
fn the_half_cycle_flag_of_the_second_slot_adds_its_variance() {
    let mut case = iono_free_case(0.0);
    let plain = case.run(true).satellite_variances;
    case.records[0].lli[1] = 0x02;
    assert_eq!(
        case.run(true).satellite_variances,
        [plain[0] + 0.01, plain[1]]
    );
    case.records[0].lli[1] = 0;
    case.records[0].lli[2] = 0x02;
    assert_eq!(case.run(true).satellite_variances, plain);
    case.records[0].lli[2] = 0;
    case.records[0].lli[0] = 0x02; // slot 0 alone
    assert_eq!(
        case.run(true).satellite_variances,
        [plain[0] + 0.01, plain[1]]
    );
    case.records[0].lli[1] = 0x02; // both slots of one record: 0.01 once
    assert_eq!(
        case.run(true).satellite_variances,
        [plain[0] + 0.01, plain[1]]
    );
}

/// The half-cycle flag of the base record adds 0.01 to the phase variance of its
/// satellite too, after the 0.01 of the rover record (two separate additions). The phase
/// error is 0.3, so the phase variance of both satellites is `2.0 * (0.3 * 0.3)` = 0.18
/// (rounded), the code variance 16200 (error ratio 300), and the sum `(0.18 + 0.01) +
/// 0.01` differs in the last bit from `0.18 + 0.02`. G02 is the reference i, G01 the
/// other satellite j; the code row stays. The base list has the other order of the rover
/// list (pairs `(0, 1)` and `(1, 0)`), so a read of the base record by the rover index
/// reads the flag of the other satellite. Known difference KD-RK10 of the module
/// documentation of `rtklib2_core::rtk`: RTKLIB-EX reads only the rover record; expected
/// values follow the rule of rtklib2.
#[test]
fn the_half_cycle_flag_of_the_base_adds_its_variance() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.options.phase_error = 0.3;
    case.base.reverse();
    case.base_records.reverse();
    case.pairs = vec![(0, 1), (1, 0)];
    let plain = 2.0 * (0.3 * 0.3);
    // the code variance: `2.0 * (300.0 * 0.3)^2`
    let flag = |case: &mut Case, base_index: usize, rover_index: Option<usize>| {
        for record in &mut case.base_records {
            record.lli[0] = 0;
        }
        for record in &mut case.records {
            record.lli[0] = 0;
        }
        case.base_records[base_index].lli[0] = 0x02;
        if let Some(index) = rover_index {
            case.records[index].lli[0] = 0x02;
        }
        let out = case.run(true);
        (out.reference_variances, out.satellite_variances)
    };
    // the base record of G02 (base index 0): var_i only
    let (ri, rj) = flag(&mut case, 0, None);
    assert_eq!(ri, [plain + 0.01, 16200.0]);
    assert_eq!(rj, [plain, 16200.0]);
    // the base record of G01 (base index 1): var_j only
    let (ri, rj) = flag(&mut case, 1, None);
    assert_eq!(ri, [plain, 16200.0]);
    assert_eq!(rj, [plain + 0.01, 16200.0]);
    // the rover and the base record of G02: two additions, the rover first
    let (ri, _) = flag(&mut case, 0, Some(1));
    assert_eq!(ri, [plain + 0.01 + 0.01, 16200.0]);
    assert_ne!(plain + 0.01 + 0.01, plain + 0.02);
}

/// With no rows requested (the pass after the update) the trace, the variances and the
/// counters are made as before, and the outlier test still rejects.
#[test]
fn the_pass_without_rows_still_rejects() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.rover[0].phase[0] = Some(2.5);
    let out = case.run(false);
    assert!(out.rows.is_empty());
    assert_eq!(trace(&out), [(g(2), g(1), P)]);
    assert_eq!(out.reference_variances, [45000.0]);
    assert_eq!(case.events.len(), 1);
    assert_eq!(case.tracks.get(g(1)).unwrap().reject_count[0], 1);
    let mut full = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    let out = full.run(false);
    assert!(out.rows.is_empty() && out.trace.len() == 2);
    assert!(full.tracks.get(g(1)).unwrap().valid[0]);
}

/// Every trace row carries the pass of the call. A pass of the iteration loop also makes
/// the rows of the measurement update, one for each trace row here (no row is rejected);
/// the pass after the update makes none.
#[test]
fn every_row_carries_its_pass() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0), (g(3), 45.0)]);
    let pass = DoubleDifferencePass::Iteration(2);
    let out = case.run_pass(pass);
    assert!(!out.trace.is_empty());
    assert!(out.trace.iter().all(|row| row.pass == pass));
    assert_eq!(out.rows.len(), out.trace.len());
    let out = case.run_pass(DoubleDifferencePass::PostFit);
    assert!(!out.trace.is_empty());
    assert!(
        out.trace
            .iter()
            .all(|row| row.pass == DoubleDifferencePass::PostFit)
    );
    assert!(out.rows.is_empty());
}

/// `valid` is set for phase rows only. Without a rover phase residual the
/// code row exists and no flag is set.
#[test]
fn valid_is_set_by_phase_rows_only() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.rover[0].phase[0] = None;
    let out = case.run(true);
    assert_eq!(trace(&out), [(g(2), g(1), P)]);
    assert!(!case.tracks.get(g(1)).unwrap().valid[0]);
    assert!(case.tracks.get(g(2)).is_none_or(|t| !t.valid[0]));
}

/// The `Dgps` mode uses the codes only: no phase row, and the code rows set the valid
/// flags (in the other modes only phase rows do). Source: the RTKLIB-EX rule (source read).
#[test]
fn dgps_has_code_rows_only_and_they_set_the_valid_flag() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0), (g(3), 45.0)]);
    case.options.mode = RtkMode::Dgps;
    let out = case.run(true);
    assert_eq!(trace(&out), [(g(2), g(1), P), (g(2), g(3), P)]);
    assert_eq!(out.group_sizes, [2]);
    for k in 1..4 {
        assert!(case.tracks.get(g(k)).unwrap().valid[0]);
    }
}

/// With a bias start deviation of 0 a satellite without a bias state has the start
/// variance 0, so the phase modes open the outlier limit 10 times. The `Dgps` mode keeps
/// the limit: the residual of 49.75 m is above the code limit of 30 m and below 300 m.
/// Source: the RTKLIB-EX rule (source read).
#[test]
fn dgps_keeps_the_outlier_limit_with_a_bias_deviation_of_0() {
    let run = |mode| {
        let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
        case.options.mode = mode;
        case.options.bias_std = 0.0;
        for k in 1..3 {
            case.states.init(StateKey::Bias(0, g(k)), 0.0, 0.0);
        }
        case.rover[0].phase[0] = None;
        case.rover[0].code[0] = Some(70.0);
        (case.run(true).rows.len(), case.events.len())
    };
    assert_eq!(run(RtkMode::Kinematic), (1, 0));
    assert_eq!(run(RtkMode::Dgps), (0, 1));
}

/// A satellite without a base residual, with a residual of exactly 0.0, or with a
/// carrier frequency of 0 has no row.
#[test]
fn a_satellite_without_valid_data_has_no_row() {
    let list = [
        (g(1), 30.0),
        (g(2), 60.0),
        (g(3), 40.0),
        (g(4), 20.0),
        (g(5), 10.0),
    ];
    let mut case = Case::new(&list);
    case.base[0].phase[0] = None; // G01 without a base phase residual
    case.rover[2].phase[0] = Some(0.0); // G03: exactly 0.0
    case.rover[3].frequency[0] = Some(0.0); // G04: frequency not above 0
    let out = case.run(true);
    let phase: Vec<_> = trace(&out).into_iter().filter(|r| r.2 == L).collect();
    assert_eq!(phase, [(g(2), g(5), L)]);
}

/// The baseline length (3, 4, 0 against the base at the origin: 5 m) with
/// `phase_error_baseline` of 10000 gives `c=5`; `dt` of 2 s with a clock stability of
/// 1e-9 gives `d=CLIGHT*1e-9*2`; the SNR of the track of each satellite (rover 40.3 and
/// base 45.7 as 32-bit values for G02, none for G01) gives the SNR term with `snr_error`
/// 0.5 and `snr_max` 52. The reference G02 (60 degrees) has `var_i` 55.62372230117235 and
/// G01 has `var_j` 79295.5191251272 (the SNR 0.0 gives a large term). Both numbers are the
/// formula worked out in double precision outside the code.
#[test]
fn baseline_time_difference_and_snr_reach_the_variance() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.options.phase_error_baseline = 10000.0;
    case.options.clock_stability = 1e-9;
    case.options.snr_error = 0.5;
    case.dt = 2.0;
    case.track(g(2)).snr_rover[0] = 40.3;
    case.track(g(2)).snr_base[0] = 45.7;
    let out = case.run(true);
    close(out.reference_variances[0], 55.62372230117235);
    close(out.satellite_variances[0], 79295.5191251272);
}

/// `var_i` uses the rover elevation of the reference i (60 degrees) and `var_j` that of the
/// other satellite j (30 degrees) with `phase_error_elevation` of 0.25. Phase:
/// `2*(0.5^2 + 0.25^2/sin^2)`: 0.6666666666666667 at 60 degrees (`sin^2` is 0.75) and
/// 1.0000000000000002 at 30 degrees; code (fact 300): 60000.0 and 90000.00000000001. The
/// numbers are worked out in double precision outside the code.
#[test]
fn each_variance_uses_the_elevation_of_its_own_satellite() {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.options.phase_error_elevation = 0.25;
    let out = case.run(true);
    close(out.reference_variances[0], 0.6666666666666667);
    close(out.satellite_variances[0], 1.0000000000000002);
    close(out.reference_variances[1], 60000.0);
    close(out.satellite_variances[1], 90000.00000000001);
}

/// The second frequency: `frequencies` 2 with `error_ratio` 300 and 150. Slot 1 has the
/// rover phase `30+0.5k`, the code `40+0.5k`, the base 30 and 40, and the frequency
/// CLIGHT/2, so `CLIGHT/freq` is 2.0; the bias states of slot 1 have the value 0 and the
/// variance 1. The double difference of the reference i and j in slot 1 is
/// `0.5*(k_i-k_j)`. Phase `fact` of slot 1 is 150/300 = 0.5: `var_i = 2*(0.5*0.5)^2 =
/// 0.125`; code `fact` 150: `var_i = 2*(150*0.5)^2 = 11250`.
fn two_frequencies(list: &[(Satellite, f64)]) -> Case {
    let mut case = Case::new(list);
    case.options.frequencies = 2;
    case.options.error_ratio = [300.0, 150.0, 300.0, 300.0];
    for (k, (satellite, _)) in list.iter().enumerate() {
        let offset = 0.5 * k as f64;
        case.rover[k].phase[1] = Some(30.0 + offset);
        case.rover[k].code[1] = Some(40.0 + offset);
        case.rover[k].frequency[1] = Some(CLIGHT / 2.0);
        case.base[k].phase[1] = Some(30.0);
        case.base[k].code[1] = Some(40.0);
        case.states.init(StateKey::Bias(1, *satellite), 0.0, 1.0);
    }
    case
}

fn track_two(case: &mut Case, satellite: Satellite) -> &mut super::super::state::SatTrack {
    case.tracks.track_mut(satellite, 2, 20, 0)
}

/// With two frequencies the rows of a group are phase slot 0, phase slot 1, code slot 0,
/// code slot 1 (not L1, P1, L2, P2). The slot-1 phase row has the keys `Bias(1,i)` and
/// `Bias(1,j)` with `CLIGHT/freq` of slot 1 (2 and -2), and
/// `v = 0.5 - (2*1 - 2*0.5) = -0.5` with the biases 1 and 0.5 of slot 1 (G03 has 0:
/// `-0.5 - 2 = -2.5`) (the biases of slot 0 are 0, so slot 0 does not change). `var_i`
/// follows the slot: 0.5, 0.125, 45000, 11250. The lock and the bias state of the trace
/// row are those of slot 1.
#[test]
fn two_frequencies_make_rows_in_the_c_order_with_the_slot_data() {
    let mut case = two_frequencies(&[(g(1), 30.0), (g(2), 60.0), (g(3), 45.0)]);
    case.states.init(StateKey::Bias(1, g(2)), 1.0, 1.0);
    case.states.init(StateKey::Bias(1, g(1)), 0.5, 2.0);
    track_two(&mut case, g(1)).lock = [5, 7, 0, 0];
    let out = case.run(true);
    let slots = |kind, frequency| [(g(2), g(1), kind, frequency), (g(2), g(3), kind, frequency)];
    let expected: Vec<_> = [(L, 0), (L, 1), (P, 0), (P, 1)]
        .into_iter()
        .flat_map(|(kind, frequency)| slots(kind, frequency))
        .collect();
    let seen: Vec<_> = out
        .trace
        .iter()
        .map(|r| (r.reference, r.satellite, r.kind, r.frequency))
        .collect();
    assert_eq!(seen, expected);
    assert_eq!(out.group_sizes, [2, 2, 2, 2]);
    let ri = [0.5, 0.5, 0.125, 0.125, 45000.0, 45000.0, 11250.0, 11250.0];
    assert_eq!(out.reference_variances, ri);
    // slot 1 phase row of G01: rows[2]
    let row = &out.rows[2];
    assert_eq!(row.v, -0.5);
    assert_eq!(out.rows[3].v, -2.5);
    assert_eq!(
        row.h[3..],
        [
            (StateKey::Bias(1, g(2)), 2.0),
            (StateKey::Bias(1, g(1)), -2.0)
        ]
    );
    assert_eq!((out.trace[2].lock, out.trace[0].lock), (7, 5));
    assert_eq!(
        (out.trace[2].bias, out.trace[2].bias_variance),
        (Some(0.5), Some(2.0))
    );
    assert_eq!(out.rows[0].v, 0.25); // slot 0 has the biases 0
    assert_eq!(out.rows[6].v, 0.5); // slot 1 code: no bias term
    assert_eq!(out.rows[6].h.len(), 3);
    let t = case.tracks.get(g(1)).unwrap();
    assert_eq!(t.phase_residual[..2], [Some(0.25), Some(-0.5)]);
    assert_eq!(t.code_residual[..2], [Some(0.25), Some(0.5)]);
    assert_eq!(t.valid[..2], [true, true]);
}

/// The half-cycle bit only in slot 1 of the reference record adds 0.01 to the
/// slot-1 phase `var_i` only (0.125 + 0.01); slot 0 phase and both code rows stay.
#[test]
fn a_half_cycle_flag_in_slot_1_changes_the_slot_1_phase_variance_only() {
    let mut case = two_frequencies(&[(g(1), 30.0), (g(2), 60.0)]);
    case.records[1].lli[1] = 0x02;
    let out = case.run(true);
    assert_eq!(
        out.reference_variances,
        [0.5, 0.125 + 0.01, 45000.0, 11250.0]
    );
    assert_eq!(out.satellite_variances, [0.5, 0.125, 45000.0, 11250.0]);
}

/// The half-cycle bit only in slot 1 of the rover record of the other satellite
/// (G01, the second satellite j) adds 0.01 to the slot-1 phase `var_j` only (0.125 + 0.01);
/// `var_i` and the rows of slot 0 and of both code rows stay.
#[test]
fn a_half_cycle_flag_in_slot_1_of_the_second_satellite_changes_rj_only() {
    let mut case = two_frequencies(&[(g(1), 30.0), (g(2), 60.0)]);
    case.records[0].lli[1] = 0x02;
    let out = case.run(true);
    assert_eq!(
        out.satellite_variances,
        [0.5, 0.125 + 0.01, 45000.0, 11250.0]
    );
    assert_eq!(out.reference_variances, [0.5, 0.125, 45000.0, 11250.0]);
}

/// A slip bit only in slot 1 of G02 (80 degrees, the highest) changes the
/// reference of slot 1 to G01 (the first valid one, 40 degrees) for phase and code;
/// slot 0 keeps G02.
#[test]
fn a_slip_bit_in_slot_1_changes_the_slot_1_reference_only() {
    let mut case = two_frequencies(&[(g(1), 40.0), (g(2), 80.0)]);
    track_two(&mut case, g(2)).slip[1] = 1;
    let out = case.run(true);
    let seen: Vec<_> = out
        .trace
        .iter()
        .map(|r| (r.kind, r.frequency, r.reference))
        .collect();
    assert_eq!(
        seen,
        [(L, 0, g(2)), (L, 1, g(1)), (P, 0, g(2)), (P, 1, g(1))]
    );
}

/// A slot-1 phase residual of 8.5 (`0.5 - (22 - 30)`, limit 5) is rejected; only
/// `valid[1]`, `reject_count[1]` and `phase_residual[1]` of the other satellite change;
/// slot 0 and the slot-1 code row are as without the outlier.
#[test]
fn an_outlier_in_slot_1_writes_slot_1_only() {
    let mut case = two_frequencies(&[(g(1), 30.0), (g(2), 60.0)]);
    case.rover[0].phase[1] = Some(22.0);
    let out = case.run(true);
    assert_eq!(out.group_sizes, [1, 0, 1, 1]);
    let t = case.tracks.get(g(1)).unwrap();
    assert_eq!(t.reject_count[..2], [0, 1]);
    assert_eq!(t.valid[..2], [true, false]);
    assert_eq!(t.phase_residual[..2], [Some(0.25), Some(8.5)]);
    assert_eq!(t.code_residual[..2], [Some(0.25), Some(0.5)]);
    assert_eq!(
        case.events,
        [RtkEvent::OutlierRejected {
            reference: g(2),
            satellite: g(1),
            kind: L,
            frequency: 1,
            residual: 8.5
        }]
    );
}

/// A GLONASS satellite with a record of the navigation data has the channel of the first
/// record. Channel 3 gives G1 `1.602e9 + 0.5625e6*3 = 1603687500` Hz and G2
/// `1.246e9 + 0.4375e6*3 = 1247312500` Hz (`FREQ1_GLO`, `DFRQ1_GLO`, `FREQ2_GLO`,
/// `DFRQ2_GLO`).
#[test]
fn a_glonass_channel_from_the_navigation_data_gives_the_fdma_frequency() {
    use crate::ephemeris::GlonassEphemeris;
    let rr = geodetic_to_ecef(&geodetic()).into_array();
    let high = state(point(&rr, 0.2, 0.8), 0.0, 0);
    let satellite = sat(System::Glonass, 5);
    let mut navigation = nav();
    navigation.insert_glonass(GlonassEphemeris {
        satellite,
        iode: 1,
        channel: 3,
        svh: 0,
        sva: None,
        age: 0,
        flags: None,
        toe: epoch(),
        tof: epoch(),
        position: EcefPosition::from_raw([0.0; 3]),
        velocity: [0.0; 3],
        acceleration: [0.0; 3],
        taun: 0.0,
        gamn: 0.0,
        dtaun: None,
    });
    let mut glonass = record(satellite);
    glonass.code = [Some(Code::L1C), Some(Code::L2P), None, None];
    let mut two = options();
    two.frequencies = 2;
    let out = zero_difference(
        Receiver::Rover,
        core::slice::from_ref(&glonass),
        &[Some(high)],
        &EcefPosition::from_raw(rr),
        &two,
        &navigation,
    )
    .unwrap();
    let r = expected_range(&rr, &high);
    let (f1, f2) = (1_603_687_500.0, 1_247_312_500.0);
    assert_eq!(out[0].frequency, [Some(f1), Some(f2), None, None]);
    assert_eq!(out[0].phase[0], Some(1.0e8 * CLIGHT / f1 - r - 0.0));
    assert_eq!(out[0].phase[1], Some(7.0e7 * CLIGHT / f2 - r - 0.0));
}

// ---- the cases of two receivers ----

/// Two GPS satellites, G01 first with the rover elevation 60 degrees, a rover and a base
/// on the earth and other look angles for each receiver, no phase bias state with a value.
fn two_receiver_case() -> Case {
    let mut case = Case::new(&[(g(1), 60.0), (g(2), 30.0)]);
    let rover_position = geodetic_to_ecef(&geodetic()).into_array();
    for (k, value) in rover_position.into_iter().enumerate() {
        case.states.init(StateKey::Position(k), value, 1.0);
    }
    case.base_position =
        geodetic_to_ecef(&Geodetic::from_raw([35.001 * D2R, 135.0 * D2R, 60.0])).into_array();
    for (zero_difference, azimuth) in case.rover.iter_mut().zip([1.25, 2.5]) {
        if let Some(look) = zero_difference.look.as_mut() {
            look.azimuth = azimuth;
        }
    }
    for (zero_difference, (azimuth, elevation)) in
        case.base.iter_mut().zip([(0.5, 1.0), (3.0, 0.5)])
    {
        zero_difference.look = Some(Look {
            unit: [0.0; 3],
            azimuth,
            elevation,
        });
    }
    case
}

fn is_troposphere(key: &StateKey) -> bool {
    matches!(key, StateKey::Troposphere(..))
}

fn is_ionosphere(key: &StateKey) -> bool {
    matches!(key, StateKey::Ionosphere(_))
}

/// The coefficients of a row for the keys that are of the kind (`of_kind` true) or are not
/// of the kind (`of_kind` false); `kind` is `is_troposphere` or `is_ionosphere`.
fn entries(row: &Measurement, kind: fn(&StateKey) -> bool, of_kind: bool) -> Vec<(StateKey, f64)> {
    row.h
        .iter()
        .copied()
        .filter(|(key, _)| kind(key) == of_kind)
        .collect()
}

// ---- the troposphere terms ----

/// The troposphere states of `troposphere_case`: the zenith delay and the two gradients of
/// the rover and of the base.
const ROVER_TROPOSPHERE: [f64; 3] = [0.125, 0.0625, -0.03125];
const BASE_TROPOSPHERE: [f64; 3] = [0.25, 0.03125, -0.0625];

/// The delays and the derivatives of the troposphere states for G01 and G02 of
/// `troposphere_case`, in the order rover G01, rover G02, base G01, base G02. The rover
/// delays use the geodetic position of the case and the rover look angles (azimuth,
/// elevation) of `two_receiver_case`, the base ones the base position and the base look
/// angles; the state values are the ones above. The tests of the troposphere term take their
/// expected delays only from here; it does not call the code under test.
fn c_troposphere_delays(base_position: &[f64; 3], gradients: bool) -> [(f64, [f64; 3]); 4] {
    let rover = ecef_to_geodetic(&geodetic_to_ecef(&geodetic()));
    let base = ecef_to_geodetic(&EcefPosition::from_raw(*base_position));
    let delay = |geodetic, look, x| c_prectrop(epoch(), geodetic, look, x, gradients);
    [
        delay(&rover, (1.25, 60.0 * D2R), ROVER_TROPOSPHERE),
        delay(&rover, (2.5, 30.0 * D2R), ROVER_TROPOSPHERE),
        delay(&base, (0.5, 1.0), BASE_TROPOSPHERE),
        delay(&base, (3.0, 0.5), BASE_TROPOSPHERE),
    ]
}

/// The troposphere term: the rover delay difference minus the base delay difference,
/// `(rover_i - rover_j) - (base_i - base_j)`, of the delays of [`c_troposphere_delays`].
fn c_troposphere_term(delays: &[(f64, [f64; 3]); 4]) -> f64 {
    (delays[0].0 - delays[1].0) - (delays[2].0 - delays[3].0)
}

/// The case of two receivers with the troposphere option and its states.
fn troposphere_case(troposphere: RtkTroposphere) -> Case {
    let mut case = two_receiver_case();
    case.options.troposphere = troposphere;
    if troposphere != RtkTroposphere::Model {
        let values = [
            (Receiver::Rover, ROVER_TROPOSPHERE),
            (Receiver::Base, BASE_TROPOSPHERE),
        ];
        let held = if troposphere == RtkTroposphere::Estimate {
            1
        } else {
            3
        };
        for (receiver, x) in values {
            for (k, value) in x.into_iter().enumerate().take(held) {
                case.states
                    .init(StateKey::Troposphere(receiver, k), value, 1.0);
            }
        }
    }
    case
}

/// With an estimated troposphere the phase row and the code row of the second satellite
/// have `v` of the model case minus the troposphere term (the rover delay difference
/// minus the base one) and the coefficients: the rover derivative difference `(i - j)`
/// and the negative of the base ones, 1 per receiver with `Estimate` and 3 with
/// `EstimateGradient`. The rover delays use the geodetic position of the states and the
/// rover look angles, the base ones the base position and the base look angles. With
/// `Model` no row has a troposphere key and the other coefficients do not change.
#[test]
fn the_troposphere_terms_change_the_residual_and_the_coefficients() {
    let mut model = troposphere_case(RtkTroposphere::Model);
    let model_out = model.run(true);
    assert_eq!(model_out.rows.len(), 2);
    assert!(
        model_out
            .rows
            .iter()
            .all(|r| entries(r, is_troposphere, true).is_empty())
    );
    for (troposphere, count) in [
        (RtkTroposphere::Estimate, 1),
        (RtkTroposphere::EstimateGradient, 3),
    ] {
        let gradients = troposphere == RtkTroposphere::EstimateGradient;
        let mut case = troposphere_case(troposphere);
        let out = case.run(true);
        assert_eq!(out.rows.len(), 2, "{troposphere:?}");
        let delays = c_troposphere_delays(&model.base_position, gradients);
        let [(_, du_i), (_, du_j), (_, dr_i), (_, dr_j)] = delays;
        let trop = c_troposphere_term(&delays);
        // the terms are not 0.0 and the two receivers differ
        assert!(trop != 0.0);
        let mut expected_h = Vec::new();
        for k in 0..count {
            expected_h.push((StateKey::Troposphere(Receiver::Rover, k), du_i[k] - du_j[k]));
        }
        for k in 0..count {
            expected_h.push((
                StateKey::Troposphere(Receiver::Base, k),
                -(dr_i[k] - dr_j[k]),
            ));
        }
        for (row, model_row) in out.rows.iter().zip(&model_out.rows) {
            assert_eq!(row.v, model_row.v - trop);
            assert_eq!(
                entries(row, is_troposphere, true),
                expected_h,
                "{troposphere:?}"
            );
            // the other coefficients are those of the model case
            assert_eq!(
                entries(row, is_troposphere, false),
                entries(model_row, is_troposphere, false)
            );
        }
    }
}

/// The pass after the update has no rows and its residuals carry the troposphere term,
/// equal to the `v` of the first pass.
#[test]
fn the_post_fit_pass_has_the_troposphere_term_in_the_residual() {
    let mut case = troposphere_case(RtkTroposphere::EstimateGradient);
    let first = case.run(true);
    let mut case = troposphere_case(RtkTroposphere::EstimateGradient);
    let post = case.run(false);
    assert!(post.rows.is_empty());
    assert_eq!(post.trace.len(), 2);
    let first_v: Vec<f64> = first.rows.iter().map(|r| r.v).collect();
    let post_v: Vec<f64> = post.trace.iter().map(|t| t.residual).collect();
    assert_eq!(post_v, first_v);
    let mut model = troposphere_case(RtkTroposphere::Model);
    let model_v: Vec<f64> = model.run(false).trace.iter().map(|t| t.residual).collect();
    assert_ne!(post_v, model_v);
}

// ---- the ionosphere terms ----

/// The case of two receivers with the rover frequency of both satellites `FREQL2` (so
/// `(FREQL1/f)^2` is neither 1 nor `FREQL1/f`) and the ionosphere option; with `Estimate`
/// the states of G01 and G02 are 0.125 and -0.0625.
fn ionosphere_case(ionosphere: RtkIonosphere) -> Case {
    let mut case = two_receiver_case();
    add_ionosphere(&mut case, ionosphere);
    case
}

/// The ionosphere option, the rover frequencies and the states of `ionosphere_case`, added
/// to a case that already has the two receivers.
fn add_ionosphere(case: &mut Case, ionosphere: RtkIonosphere) {
    case.options.ionosphere = ionosphere;
    for zero_difference in case.rover.iter_mut() {
        zero_difference.frequency = [Some(FREQL2), None, None, None];
    }
    if ionosphere == RtkIonosphere::Estimate {
        for (k, value) in [0.125, -0.0625].into_iter().enumerate() {
            case.states
                .init(StateKey::Ionosphere(g(1 + k as u8)), value, 1.0);
        }
    }
}

/// The mapping factors of G01 and G02 for the given base elevations, worked out from
/// `ionospheric_mapping` (checked by the tests of `atmos`): the mean of the rover and
/// the base mapping factors, `(rover + base) / 2`.
fn c_ionosphere_factors(base_position: &[f64; 3], base_elevation: [f64; 2]) -> [f64; 2] {
    let rover = ecef_to_geodetic(&geodetic_to_ecef(&geodetic()));
    let base = ecef_to_geodetic(&EcefPosition::from_raw(*base_position));
    let rover_elevation = [60.0 * D2R, 30.0 * D2R];
    [0, 1].map(|k| {
        (ionospheric_mapping(&rover, rover_elevation[k])
            + ionospheric_mapping(&base, base_elevation[k]))
            / 2.0
    })
}

/// With the estimated ionosphere the phase row and the code row of the second satellite
/// have `v` of the case without it minus `didx_i*x_i - didx_j*x_j`, with `x` the
/// ionosphere state and `didx = sign*im*(FREQL1/freq)^2` (`sign` -1 for code, 1 for
/// phase), and the coefficients `didx_i` and `-didx_j`. With `Off` no row has an
/// ionosphere key. A base look of G02 that is missing gives the base elevation 0.0.
#[test]
fn the_ionosphere_terms_change_the_residual_and_the_coefficients() {
    let mut off = ionosphere_case(RtkIonosphere::Off);
    let off_out = off.run(true);
    assert_eq!(off_out.rows.len(), 2);
    assert!(
        off_out
            .rows
            .iter()
            .all(|r| entries(r, is_ionosphere, true).is_empty())
    );
    let squared = (FREQL1 / FREQL2) * (FREQL1 / FREQL2);
    for (base_elevation, look_missing) in [([1.0, 0.5], false), ([1.0, 0.0], true)] {
        let mut case = ionosphere_case(RtkIonosphere::Estimate);
        if look_missing {
            case.base[1].look = None;
        }
        let out = case.run(true);
        assert_eq!(out.rows.len(), 2);
        let im = c_ionosphere_factors(&off.base_position, base_elevation);
        assert!(im[0] != im[1] && im[0] > 1.0);
        // rows[0] is the phase row, rows[1] the code row
        for (row, (off_row, sign)) in out.rows.iter().zip(off_out.rows.iter().zip([1.0, -1.0])) {
            let didx_i = sign * im[0] * squared;
            let didx_j = sign * im[1] * squared;
            assert_eq!(row.v, off_row.v - (didx_i * 0.125 - didx_j * -0.0625));
            assert_eq!(
                entries(row, is_ionosphere, true),
                [
                    (StateKey::Ionosphere(g(1)), didx_i),
                    (StateKey::Ionosphere(g(2)), -didx_j)
                ]
            );
            assert_eq!(
                entries(row, is_ionosphere, false),
                entries(off_row, is_ionosphere, false)
            );
        }
    }
}

/// The pass after the update has no rows and its residuals carry the ionosphere term,
/// equal to the `v` of the first pass.
#[test]
fn the_post_fit_pass_has_the_ionosphere_term_in_the_residual() {
    let mut case = ionosphere_case(RtkIonosphere::Estimate);
    let first = case.run(true);
    let mut case = ionosphere_case(RtkIonosphere::Estimate);
    let post = case.run(false);
    assert!(post.rows.is_empty());
    assert_eq!(post.trace.len(), 2);
    let first_v: Vec<f64> = first.rows.iter().map(|r| r.v).collect();
    let post_v: Vec<f64> = post.trace.iter().map(|t| t.residual).collect();
    assert_eq!(post_v, first_v);
    let mut off = ionosphere_case(RtkIonosphere::Off);
    let off_v: Vec<f64> = off.run(false).trace.iter().map(|t| t.residual).collect();
    assert_ne!(post_v, off_v);
}

/// With the estimated ionosphere and the estimated troposphere both held (values that
/// are not 0.0) each row, phase and code, has `v = ((v_off - iono) - trop)` in this
/// order, with `v_off` the `v` of the same zero differences with the model troposphere
/// and without the estimated ionosphere, `iono=didx_i*x_i - didx_j*x_j` (`x` the
/// ionosphere state) and `trop` the rover delay difference minus the base one. The row
/// `h` has the ionosphere and the troposphere coefficients. A swap of the two blocks
/// changes the last bits of `v`.
#[test]
fn the_ionosphere_term_comes_before_the_troposphere_term() {
    let mut off = ionosphere_case(RtkIonosphere::Off);
    let off_out = off.run(true);
    let mut both = troposphere_case(RtkTroposphere::Estimate);
    add_ionosphere(&mut both, RtkIonosphere::Estimate);
    let out = both.run(true);
    assert_eq!((off_out.rows.len(), out.rows.len()), (2, 2));
    let squared = (FREQL1 / FREQL2) * (FREQL1 / FREQL2);
    let im = c_ionosphere_factors(&both.base_position, [1.0, 0.5]);
    let trop = c_troposphere_term(&c_troposphere_delays(&both.base_position, false));
    // rows[0] is the phase row, rows[1] the code row
    for (row, (off_row, sign)) in out.rows.iter().zip(off_out.rows.iter().zip([1.0, -1.0])) {
        let didx_i = sign * im[0] * squared;
        let didx_j = sign * im[1] * squared;
        let iono = didx_i * 0.125 - didx_j * -0.0625;
        assert!(iono != 0.0 && trop != 0.0);
        assert_eq!(row.v, (off_row.v - iono) - trop);
        assert_eq!(entries(row, is_ionosphere, true).len(), 2);
        assert_eq!(entries(row, is_troposphere, true).len(), 2);
    }
}

// ---- the ionosphere-free combination ----

/// The bias states of the ionosphere-free case (m, exact in binary).
const BIAS_G01: f64 = 1734651.875;
const BIAS_G02: f64 = 8716013.375;
/// The variance of a new bias with the combination: the square of `bias_std` (30
/// cycles) times the length of one cycle of the combination, 0.614143 m for GPS L1 and L2
/// (known difference KD-RK16 of the module documentation of `rtklib2_core::rtk`). The value
/// is the one the engine starts a bias with, so that the compare of the test is exact; the
/// length is checked against its closed form here.
fn new_bias_variance(case: &Case) -> f64 {
    let variance = bias_start_variance(&case.records[0], &case.options, &case.nav);
    let length = c_cycle_length(FREQL1, FREQL2);
    assert!((variance - (30.0 * length) * (30.0 * length)).abs() < 1e-9 * variance);
    variance
}

/// G01 (index 0, elevation 30) and G02 (the reference, 60) with the ionosphere-free
/// combination, the frequency 1.0, the bias states of m above and the rover
/// phase of G02 so that the double difference without the bias term is `extra` more than
/// the double difference of the biases `BIAS_G02 - BIAS_G01` (6981361.5).
fn iono_free_case(extra: f64) -> Case {
    let mut case = Case::new(&[(g(1), 30.0), (g(2), 60.0)]);
    case.options.ionosphere = RtkIonosphere::IonoFree;
    case.options.frequencies = 2;
    case.options.bias_std = 30.0;
    for zero_difference in &mut case.rover {
        zero_difference.frequency[0] = Some(1.0);
    }
    case.rover[1].phase[0] = Some(10.0 + (BIAS_G02 - BIAS_G01) + extra);
    let variance = new_bias_variance(&case);
    case.states
        .init(StateKey::Bias(0, g(1)), BIAS_G01, variance);
    case.states
        .init(StateKey::Bias(0, g(2)), BIAS_G02, variance);
    case
}

/// A row with the ionosphere-free combination has the variance of the plain row times
/// `C1*C1+C2*C2` of the two frequencies of its satellite. Made-up rows, worked out by
/// hand: GPS L1 1575.42 MHz and L2 1227.60 MHz (IS-GPS-200). With `a=f1*f1` and
/// `b=f2*f2` the coefficients are `a/(a-b)` and `-b/(a-b)`, so the factor is
/// `(a*a+b*b)/((a-b)*(a-b))`, 8.8700 at 4 decimals. Phase rows: G01 and the reference
/// G02 have `2*0.5^2` = 0.5 plain, so 0.5 times the factor (each); code rows have
/// 45000 plain, so 45000 times the factor. A satellite without a second frequency gives
/// no row. Known difference KD-RK11 of the module documentation of `rtklib2_core::rtk`:
/// RTKLIB-EX multiplies by 9; expected values follow the rule of rtklib2.
#[test]
fn an_ionosphere_free_row_has_the_factor_of_its_satellite() {
    let (a, b) = (FREQL1 * FREQL1, FREQL2 * FREQL2);
    let factor = (a * a + b * b) / ((a - b) * (a - b));
    assert!((factor - 8.8700).abs() < 5e-5);
    let mut case = iono_free_case(7.75);
    let out = case.run(true);
    assert_eq!(out.rows.len(), 2);
    for (got, plain) in [
        (&out.reference_variances, [0.5, 45000.0]),
        (&out.satellite_variances, [0.5, 45000.0]),
    ]
    .into_iter()
    .flat_map(|(got, plain)| got.iter().copied().zip(plain))
    {
        assert!((got - plain * factor).abs() <= 1e-12 * plain * factor);
    }
    // no second frequency: no row
    let mut case = iono_free_case(7.75);
    case.records[0].code[1] = None;
    assert!(case.run(true).rows.is_empty());
}

/// The two satellites of one row have the factors of their own frequencies. G02 (60
/// degrees, the reference) has L1 and L2, an SBAS satellite (30 degrees, factor 3 of its
/// system) has L1 and L5 (slot 1: code 5Q, 1176.45 MHz, IS-GPS-705). With `a=f1*f1` and
/// `b=f2*f2` the factor of a pair is `(a*a+b*b)/((a-b)*(a-b))`: F12 for L1 and L2, F15 for
/// L1 and L5. Plain variances: G02 phase `2*0.5^2` = 0.5, code `2*(300*0.5)^2` = 45000;
/// SBAS phase `2*(3*0.5)^2` = 4.5, code 405000. So the reference has 0.5*F12 (phase) and
/// 45000*F12 (code), the SBAS satellite 4.5*F15 and 405000*F15. Known difference KD-RK11
/// of the module documentation of `rtklib2_core::rtk`: RTKLIB-EX multiplies by 9 for
/// every pair; expected values follow the rule of rtklib2.
#[test]
fn the_two_satellites_of_a_row_have_the_factors_of_their_own_frequencies() {
    let factor = |f1: f64, f2: f64| {
        let (a, b) = (f1 * f1, f2 * f2);
        (a * a + b * b) / ((a - b) * (a - b))
    };
    let (f12, f15) = (factor(FREQL1, FREQL2), factor(FREQL1, FREQL5));
    assert!((f12 - f15).abs() > 2.0);
    let sbas = sat(System::Sbas, 120);
    let mut case = Case::new(&[(sbas, 30.0), (g(2), 60.0)]);
    case.options.ionosphere = RtkIonosphere::IonoFree;
    case.options.frequencies = 2;
    case.records[0].code[1] = Some(Code::L5Q);
    for zero_difference in &mut case.rover {
        zero_difference.frequency[0] = Some(1.0);
    }
    let out = case.run(true);
    assert_eq!(out.rows.len(), 2);
    let close = |got: f64, wanted: f64| assert!((got - wanted).abs() <= 1e-12 * wanted);
    close(out.reference_variances[0], 0.5 * f12);
    close(out.reference_variances[1], 45000.0 * f12);
    close(out.satellite_variances[0], 4.5 * f15);
    close(out.satellite_variances[1], 405000.0 * f15);
}

/// The phase row has `v` of the double difference of the residuals minus `x_i - x_j`
/// (the two bias states, m), the coefficients 1.0 and -1.0 of the two biases (reference
/// first); the code row has no bias key; the variance of each bias state is exactly the
/// start variance of its satellite (`new_bias_variance`), so the limit of the test is 10
/// times the limit 5.0 and a `v` of 7.75 stays; with another variance it is rejected.
/// The trace row has the bias of the second satellite.
#[test]
fn the_ionosphere_free_phase_row_has_the_bias_coefficients_one() {
    let mut case = iono_free_case(7.75);
    let out = case.run(true);
    assert_eq!(out.rows.len(), 2);
    let double_difference = (10.0 + (BIAS_G02 - BIAS_G01) + 7.75 - 10.0) - (10.0 - 10.0);
    assert_eq!(out.rows[0].v, double_difference - (BIAS_G02 - BIAS_G01));
    assert_eq!(out.rows[0].v, 7.75);
    assert_eq!(
        out.rows[0].h[3..],
        [
            (StateKey::Bias(0, g(2)), 1.0),
            (StateKey::Bias(0, g(1)), -1.0)
        ]
    );
    assert_eq!(out.rows[1].h.len(), 3); // the code row: position only
    assert!(
        out.rows[1]
            .h
            .iter()
            .all(|(key, _)| matches!(key, StateKey::Position(_)))
    );
    assert_eq!(out.trace[1].kind, ResidualKind::Code);
    assert_eq!(
        (out.trace[0].bias, out.trace[0].bias_variance),
        (Some(BIAS_G01), Some(new_bias_variance(&case)))
    );
    // not a new bias: the limit is 5.0 and the row is rejected
    let mut old = iono_free_case(7.75);
    old.states.init(
        StateKey::Bias(0, g(1)),
        BIAS_G01,
        new_bias_variance(&case) + 1.0,
    );
    old.states.init(
        StateKey::Bias(0, g(2)),
        BIAS_G02,
        new_bias_variance(&case) + 1.0,
    );
    let out = old.run(true);
    assert_eq!(out.trace.len(), 1); // only the code row
    assert_eq!(out.trace[0].kind, ResidualKind::Code);
    assert_eq!(old.events.len(), 1);
    assert!(matches!(
        old.events[0],
        RtkEvent::OutlierRejected {
            kind: ResidualKind::Phase,
            ..
        }
    ));
}

/// With the combination: a bias whose variance is the start variance of its satellite,
/// `(bias_std * cycle length)^2`, is a new bias and opens the limit of the test (factor
/// 10): the phase row with `v` 7.75 stays. A bias with the variance `bias_std^2` (900,
/// the RTKLIB-EX value in m) is not new: the limit is 5.0 and the row is rejected. Known
/// difference KD-RK16 of the module documentation of `rtklib2_core::rtk`: RTKLIB-EX
/// tests for the variance `bias_std^2`; expected values follow the rule of rtklib2.
#[test]
fn a_new_ionosphere_free_bias_opens_the_outlier_threshold() {
    let mut new = iono_free_case(7.75);
    assert_eq!(new.run(true).rows.len(), 2);
    assert!(new.events.is_empty());
    let mut old = iono_free_case(7.75);
    for prn in [1, 2] {
        let key = StateKey::Bias(0, g(prn));
        old.states.init(key, old.states.value(key), 900.0);
    }
    assert_eq!(old.run(true).trace.len(), 1); // only the code row
    assert!(matches!(
        old.events[0],
        RtkEvent::OutlierRejected {
            kind: ResidualKind::Phase,
            ..
        }
    ));
}

/// The pass after the update has no rows, and its trace
/// row has the bias term in the residual.
#[test]
fn the_ionosphere_free_post_fit_pass_has_the_bias_term() {
    let mut case = iono_free_case(7.75);
    let out = case.run(false);
    assert!(out.rows.is_empty());
    assert_eq!(out.trace[0].kind, ResidualKind::Phase);
    assert_eq!(out.trace[0].residual, 7.75);
}

/// With the ionosphere-free combination the reference skips a satellite with a slip bit
/// in slot 0 or in the second slot (slot 1 with 2 frequencies), as the bias reset
/// does. G02 has the highest elevation: a slip in either slot gives the
/// reference to G01; a slip in an unrelated slot 2 keeps G02. Without the combination
/// the slot 1 slip does not count for slot 0 rows. Known difference KD-RK7 of the module
/// documentation of `rtklib2_core::rtk`: RTKLIB-EX reads only slot 0 for the reference;
/// expected values follow the rule of rtklib2.
#[test]
fn the_ionosphere_free_reference_skips_a_slip_of_the_second_slot() {
    let reference = |slot: usize, iono_free: bool| {
        let mut case = iono_free_case(0.0);
        if !iono_free {
            case.options.ionosphere = RtkIonosphere::Off;
        }
        case.track(g(2)).slip[slot] = LLI_SLIP;
        trace(&case.run(true))[0].0
    };
    assert_eq!(reference(0, true), g(1));
    assert_eq!(reference(1, true), g(1));
    assert_eq!(reference(2, true), g(2));
    assert_eq!(reference(1, false), g(2));
}

/// A second term in the same residual: with the estimated troposphere with gradients
/// and the ionosphere-free bias term, the troposphere term comes before the bias term:
/// `v == (v0 - trop) - (x_i - x_j)` exactly, where `v0` is `v` with the model
/// troposphere and zero biases and `trop` the double difference of the delays; the keys
/// of `h` are the position, the troposphere of the rover, of the base, then the biases.
#[test]
fn the_ionosphere_free_row_has_the_c_order_with_the_estimated_troposphere() {
    let build = |troposphere, biases: Option<(f64, f64)>| {
        let mut case = troposphere_case(troposphere);
        case.options.ionosphere = RtkIonosphere::IonoFree;
        case.options.frequencies = 2; // the second slot of the combination is L2
        for zero_difference in &mut case.rover {
            zero_difference.frequency[0] = Some(1.0);
        }
        if let Some((x_reference, x_other)) = biases {
            case.states.init(StateKey::Bias(0, g(1)), x_reference, 1.0);
            case.states.init(StateKey::Bias(0, g(2)), x_other, 1.0);
        }
        case
    };
    let model_out = build(RtkTroposphere::Model, None).run(true);
    let (x_reference, x_other) = (0.5, 1.75);
    let out = build(
        RtkTroposphere::EstimateGradient,
        Some((x_reference, x_other)),
    )
    .run(true);
    let base_position = build(RtkTroposphere::Model, None).base_position;
    // the reference is G01 (index 0): the rover elevation 60 against 30 of G02
    let trop = c_troposphere_term(&c_troposphere_delays(&base_position, true));
    assert!(trop != 0.0);
    let (reference, other) = (out.trace[0].reference, out.trace[0].satellite);
    assert_eq!((reference, other), (g(1), g(2)));
    assert_eq!(
        out.rows[0].v,
        (model_out.rows[0].v - trop) - (x_reference - x_other)
    );
    let keys: Vec<StateKey> = out.rows[0].h.iter().map(|(key, _)| *key).collect();
    let mut expected: Vec<StateKey> = (0..3).map(StateKey::Position).collect();
    for receiver in [Receiver::Rover, Receiver::Base] {
        expected.extend((0..3).map(|k| StateKey::Troposphere(receiver, k)));
    }
    expected.extend([StateKey::Bias(0, g(1)), StateKey::Bias(0, g(2))]);
    assert_eq!(keys, expected);
}

// ---- the baseline length constraint ----

/// A case with the baseline constraint of `length` and `sigma` (m). The position states
/// are (3, 4, 0) and the base position is the origin, so the baseline vector is (3, 4, 0)
/// and its length is 5.
fn baseline_case(list: &[(Satellite, f64)], length: f64, sigma: f64) -> Case {
    let mut case = Case::new(list);
    case.options.baseline = Some(BaselineConstraint::new(length, sigma));
    case
}

/// In a pass of the iteration loop the last row has `v` = 5.5 - 5 = 0.5 and the
/// coefficients `b[i]/bb` = (0.6, 0.8, 0.0), worked out by hand; `var_i` is 0.0 and
/// `var_j` is the square of 0.2; the group has the size 1. The input has no pair, so the
/// baseline row is the only row and the only group.
#[test]
fn the_baseline_row_has_the_c_residual_coefficients_and_variances() {
    let out = baseline_case(&[], 5.5, 0.2).run(true);
    assert_eq!(
        out.rows,
        vec![Measurement {
            v: 0.5,
            h: vec![
                (StateKey::Position(0), 0.6),
                (StateKey::Position(1), 0.8),
                (StateKey::Position(2), 0.0),
            ],
        }]
    );
    assert_eq!(out.reference_variances, vec![0.0]);
    assert_eq!(out.satellite_variances, vec![0.2 * 0.2]);
    assert_eq!(out.group_sizes, vec![1]);
    assert!(out.trace.is_empty());
    assert_eq!(
        out.baseline,
        Some(BaselineResidual {
            pass: DoubleDifferencePass::Iteration(0),
            residual: 0.5,
            variance: 0.2 * 0.2,
        })
    );
}

/// With double differences: the baseline row is the last row, after the
/// double differences of all groups, and the last group. The rows and the variances have
/// one entry more than the trace; the trace has no baseline entry.
#[test]
fn the_baseline_row_comes_after_the_double_differences() {
    let list = [(g(1), 30.0), (g(2), 60.0), (g(3), 45.0)];
    let plain = Case::new(&list).run(true);
    let out = baseline_case(&list, 5.5, 0.2).run(true);
    assert_eq!(out.trace, plain.trace);
    assert_eq!(out.rows[..plain.rows.len()], plain.rows[..]);
    assert_eq!(out.rows.len(), plain.rows.len() + 1);
    assert_eq!(out.rows.last().map(|row| row.v), Some(0.5));
    assert_eq!(out.reference_variances.len(), plain.rows.len() + 1);
    assert_eq!(out.reference_variances.last(), Some(&0.0));
    assert_eq!(out.satellite_variances.last(), Some(&(0.2 * 0.2)));
    assert_eq!(
        out.group_sizes[..plain.group_sizes.len()],
        plain.group_sizes[..]
    );
    assert_eq!(out.group_sizes.last(), Some(&1));
    assert_eq!(out.group_sizes.len(), plain.group_sizes.len() + 1);
}

/// In the post-fit pass there is no row, but the variances, the group and the residual
/// are there, and the residual uses the states of the pass.
#[test]
fn the_post_fit_pass_has_no_baseline_row_but_the_rest() {
    let out = baseline_case(&[], 5.5, 0.2).run(false);
    assert!(out.rows.is_empty());
    assert_eq!(out.reference_variances, vec![0.0]);
    assert_eq!(out.satellite_variances, vec![0.2 * 0.2]);
    assert_eq!(out.group_sizes, vec![1]);
    assert_eq!(
        out.baseline,
        Some(BaselineResidual {
            pass: DoubleDifferencePass::PostFit,
            residual: 0.5,
            variance: 0.2 * 0.2,
        })
    );
}

/// A length of 0 and no constraint give no row, no group and no baseline, and the result
/// equals the one without the option.
#[test]
fn a_zero_length_or_no_constraint_gives_no_baseline_row() {
    let list = [(g(1), 30.0), (g(2), 60.0), (g(3), 45.0)];
    let plain = Case::new(&list).run(true);
    assert_eq!(plain.baseline, None);
    let zero = baseline_case(&list, 0.0, 0.2).run(true);
    assert_eq!(zero, plain);
    let empty = baseline_case(&[], 0.0, 0.2).run(true);
    assert_eq!(empty, DoubleDifferences::default());
}

/// The rover position equals the base position, so `bb` is 0.0: RTKLIB-EX would give `v`
/// = the length and `0.0/0.0` coefficients (NaN); the port makes no row, no group and no
/// baseline residual, in the iteration pass and in the post-fit pass. With the position
/// one metre away the row exists. Known difference KD-RK13 of the module documentation
/// of `rtklib2_core::rtk`: RTKLIB-EX gives the NaN row; expected values follow the rule
/// of rtklib2.
#[test]
fn a_baseline_of_length_zero_gives_no_constraint_row() {
    let mut case = baseline_case(&[], 5.5, 0.2);
    case.base_position = [3.0, 4.0, 0.0];
    for rows in [true, false] {
        let out = case.run(rows);
        assert_eq!(out, DoubleDifferences::default());
    }
    case.base_position = [2.0, 4.0, 0.0];
    let out = case.run(true);
    assert_eq!(out.rows.len(), 1);
    assert!(out.baseline.is_some());
}

/// With NaN input: a NaN position state or a NaN base position gives a NaN
/// residual and NaN coefficients, a NaN sigma gives a NaN variance; the row is always made.
/// No panic (the states of the engine are finite in practice).
#[test]
fn a_nan_input_gives_a_nan_baseline_row() {
    let mut position = baseline_case(&[], 5.5, 0.2);
    position.states.init(StateKey::Position(0), f64::NAN, 1.0);
    let mut base = baseline_case(&[], 5.5, 0.2);
    base.base_position = [f64::NAN, 0.0, 0.0];
    for case in [&mut position, &mut base] {
        let out = case.run(true);
        assert_eq!(out.rows.len(), 1);
        assert!(out.rows[0].v.is_nan());
        assert!(matches!(
            out.rows[0].h.as_slice(),
            [
                (StateKey::Position(0), x),
                (StateKey::Position(1), y),
                (StateKey::Position(2), z)
            ] if x.is_nan() && y.is_nan() && z.is_nan()
        ));
        assert!(out.baseline.is_some_and(|row| row.residual.is_nan()));
        assert_eq!(out.satellite_variances, vec![0.2 * 0.2]);
    }
    let out = baseline_case(&[], 5.5, f64::NAN).run(true);
    assert_eq!(out.rows[0].v, 0.5);
    assert!(out.satellite_variances[0].is_nan());
    assert!(out.baseline.is_some_and(|row| row.variance.is_nan()));
}

/// The covariance of a group list that ends with the baseline group. The first
/// group has 2 rows (`ri` 1 and 2, `rj` 10 and 20), the baseline group has `ri` 0.0 and
/// `rj` the square of 0.2: the last diagonal element is `0.0 + 0.2*0.2`, and the other
/// elements of its row and column are 0.0.
#[test]
fn the_covariance_of_the_baseline_group_is_its_own_block() {
    let sigma_squared = 0.2 * 0.2;
    let r = double_difference_covariance(&[2, 1], &[1.0, 2.0, 0.0], &[10.0, 20.0, sigma_squared]);
    let expected = vec![11.0, 2.0, 0.0, 1.0, 22.0, 0.0, 0.0, 0.0, sigma_squared];
    assert_eq!(r, expected);
}

// ---- SNR mask and satellite lists ----

/// Options with the levels 40 dB-Hz on the frequency indexes 0 and 1 and the switches of
/// the receivers.
fn masked_options(rover: bool, base: bool) -> RtkOptions {
    let mut levels = [[0.0; 9]; 4];
    levels[0] = [40.0; 9];
    levels[1] = [40.0; 9];
    RtkOptions {
        snr_mask: SnrMask::try_new(levels).unwrap(),
        snr_mask_rover: rover,
        snr_mask_base: base,
        ..options()
    }
}

fn record_with_snr(snr: [Option<f32>; 4]) -> ObsRecord {
    ObsRecord {
        snr,
        ..record(g(1))
    }
}

/// The residuals of one record of a high satellite with a healthy or unhealthy state.
fn one_record(
    receiver: Receiver,
    record: &ObsRecord,
    health: u32,
    options: &RtkOptions,
) -> ZeroDifference {
    let rr = geodetic_to_ecef(&geodetic()).into_array();
    let high = state(point(&rr, 0.2, 0.8), 0.0, health);
    let records = core::slice::from_ref(record);
    let states = [Some(high)];
    let position = EcefPosition::from_raw(rr);
    zero_difference(receiver, records, &states, &position, options, &nav())
        .unwrap()
        .remove(0)
}

/// A masked slot has its frequency and no residual; the other slot keeps both residuals.
#[test]
fn a_masked_slot_loses_only_its_own_residuals() {
    let options = masked_options(true, false);
    let weak = Some(30.0);
    let strong = Some(50.0);
    for (snr, masked, kept) in [([weak, strong], 0, 1), ([strong, weak], 1, 0)] {
        let record = record_with_snr([snr[0], snr[1], None, None]);
        let out = one_record(Receiver::Rover, &record, 0, &options);
        assert_eq!((out.phase[masked], out.code[masked]), (None, None));
        assert!(out.phase[kept].is_some() && out.code[kept].is_some());
        assert!(out.frequency[masked].is_some());
    }
    // a record without a signal strength counts as 0 dB-Hz
    let out = one_record(Receiver::Rover, &record(g(1)), 0, &options);
    assert_eq!(out.phase, [None; 4]);
    assert_eq!(out.code, [None; 4]);
}

/// With the ionosphere-free combination a masked slot 0 or second slot leaves no
/// residual and no frequency.
#[test]
fn a_masked_slot_removes_the_ionosphere_free_record() {
    let options = RtkOptions {
        ionosphere: RtkIonosphere::IonoFree,
        ..masked_options(true, false)
    };
    let strong = Some(50.0);
    let both = record_with_snr([strong, strong, None, None]);
    let out = one_record(Receiver::Rover, &both, 0, &options);
    assert!(out.phase[0].is_some() && out.frequency[0].is_some());
    for snr in [[Some(30.0), strong], [strong, Some(30.0)]] {
        let record = record_with_snr([snr[0], snr[1], None, None]);
        let out = one_record(Receiver::Rover, &record, 0, &options);
        assert!(out.look.is_some());
        assert_eq!(out.phase, [None; 4]);
        assert_eq!(out.code, [None; 4]);
        assert_eq!(out.frequency, [None; 4]);
    }
}

/// The switch of one receiver does not act on the other one.
#[test]
fn each_receiver_has_its_own_mask_switch() {
    let record = record_with_snr([Some(30.0), Some(30.0), None, None]);
    for (rover, base) in [(true, false), (false, true)] {
        let options = masked_options(rover, base);
        for (receiver, on) in [(Receiver::Rover, rover), (Receiver::Base, base)] {
            let out = one_record(receiver, &record, 0, &options);
            assert_eq!(out.phase[0].is_none(), on, "{rover} {base} {receiver:?}");
            assert_eq!(out.code[1].is_none(), on, "{rover} {base} {receiver:?}");
        }
    }
}

/// An included satellite skips the health test, and the SNR mask still removes it.
#[test]
fn an_included_satellite_skips_the_health_test_only() {
    let record = record_with_snr([Some(30.0), Some(30.0), None, None]);
    let mut included = options();
    included.included_satellites = vec![g(1)];
    let out = one_record(Receiver::Rover, &record, 1, &included);
    assert!(out.phase[0].is_some() && out.code[0].is_some());
    let mut masked = masked_options(true, false);
    masked.included_satellites = vec![g(1)];
    let out = one_record(Receiver::Rover, &record, 1, &masked);
    assert_eq!((out.phase[0], out.code[0]), (None, None));
}

/// With the GLONASS mode fix-and-hold a phase and a code row of a GPS reference and an SBAS
/// satellite, and of two GLONASS satellites, are reduced by the channel biases: the carrier
/// of G01 is `CLIGHT` (1 m for one cycle) and that of the other satellite `CLIGHT/2` (2 m),
/// so with the biases 0.25 and 0.125 cycles both rows change by `-(0.25*1 - 0.125*2)` = 0,
/// with 0.25 and 0.5 by `-(0.25 - 1.0)` = 0.75. In the mode on nothing changes.
#[test]
fn channel_biases_reduce_phase_and_code_rows() {
    let sbas = Satellite::new(System::Sbas, 129).unwrap();
    let glonass = |prn| Satellite::new(System::Glonass, prn).unwrap();
    for (reference, other) in [(g(1), sbas), (glonass(1), glonass(2))] {
        let residuals = |mode, biases: [f64; 2]| {
            let mut case = Case::new(&[(reference, 60.0), (other, 30.0)]);
            case.options.systems = vec![System::Gps, System::Glonass, System::Sbas];
            case.options.ambiguity.glonass = mode;
            case.rover[1].frequency[0] = Some(CLIGHT / 2.0);
            for (satellite, bias) in [reference, other].into_iter().zip(biases) {
                case.track(satellite).channel_bias[0] = bias;
            }
            let out = case.run(true);
            assert_eq!(trace(&out), [(reference, other, L), (reference, other, P)]);
            [out.trace[0].residual, out.trace[1].residual]
        };
        let plain = residuals(GlonassAmbiguity::FixAndHold, [0.0; 2]);
        for (biases, change) in [([0.25, 0.125], 0.0), ([0.25, 0.5], 0.75)] {
            let with = residuals(GlonassAmbiguity::FixAndHold, biases);
            assert_eq!(with, plain.map(|v| v + change), "{other:?} {biases:?}");
            assert_eq!(residuals(GlonassAmbiguity::On, biases), plain);
        }
    }
}

/// The pairs that take their channel biases.
#[test]
fn which_pairs_take_channel_biases() {
    use System::{Galileo, Glonass, Gps, Sbas};
    let cases = [
        ((Glonass, Glonass), 1, true),
        ((Glonass, Glonass), 2, false),
        ((Gps, Sbas), 3, true),
        ((Gps, Gps), 0, false),
        ((Galileo, Galileo), 0, false),
    ];
    for (systems, frq, wanted) in cases {
        assert_eq!(has_channel_bias(systems, frq), wanted, "{systems:?} {frq}");
    }
}

/// Auto calibration: a phase and a code row of two GLONASS satellites are reduced by `df`
/// times the bias of their frequency and get the coefficient `df`, the frequency
/// difference divided by the channel step of its frequency, for code too. The carriers
/// are 4 channels of the first frequency apart (step 0.5625 MHz), and 4 of the second
/// (0.4375 MHz).
#[test]
fn an_auto_calibration_bias_reduces_phase_and_code_rows() {
    let glonass = |prn| Satellite::new(System::Glonass, prn).unwrap();
    let (reference, other) = (glonass(1), glonass(2));
    let carriers = [
        [1_603_687_500.0, 1_601_437_500.0],
        [1_247_312_500.0, 1_245_562_500.0],
    ];
    let residuals = |mode| {
        let mut case = Case::new(&[(reference, 60.0), (other, 30.0)]);
        case.options.frequencies = 2;
        case.options.systems = vec![System::Glonass];
        case.options.ambiguity.glonass = mode;
        for (receiver, difference) in case.rover.iter_mut().zip([0, 1]) {
            receiver.phase[1] = receiver.phase[0];
            receiver.code[1] = receiver.code[0];
            receiver.frequency = [
                Some(carriers[0][difference]),
                Some(carriers[1][difference]),
                None,
                None,
            ];
        }
        for receiver in &mut case.base {
            receiver.phase[1] = receiver.phase[0];
            receiver.code[1] = receiver.code[0];
        }
        for satellite in [reference, other] {
            case.states.init(StateKey::Bias(1, satellite), 0.0, 1.0);
        }
        for (f, bias) in [0.25, 0.5].into_iter().enumerate() {
            case.states.init(StateKey::GlonassBias(f), bias, 1.0);
        }
        case.run(true)
    };
    let (plain, auto) = (
        residuals(GlonassAmbiguity::On),
        residuals(GlonassAmbiguity::AutoCalibration),
    );
    // phase L1, phase L2, code L1, code L2: the difference of the channel numbers is 4 in
    // each (known difference KD-RK20 of `rtklib2_core::rtk`)
    let expected = [(0, 4.0), (1, 4.0), (0, 4.0), (1, 4.0)];
    assert_eq!(auto.trace.len(), expected.len());
    for (k, (f, df)) in expected.into_iter().enumerate() {
        let bias = [0.25, 0.5][f];
        let change = auto.trace[k].residual - plain.trace[k].residual;
        assert!((change + df * bias).abs() < 1e-6, "row {k}: {change}");
        let key = StateKey::GlonassBias(f);
        assert!(
            auto.rows[k].h.contains(&(key, df)),
            "row {k}: {:?}",
            auto.rows[k].h
        );
        assert!(plain.rows[k].h.iter().all(|(held, _)| *held != key));
    }
}

/// With a tide on, the residuals are those of the position that the tide moved, with the
/// ocean loading of that receiver.
#[test]
fn the_tides_move_the_receiver_before_its_residuals() {
    let rr = EcefPosition::from_raw(position_of_geodetic());
    let loading = |amplitude: f64| OceanLoading {
        amplitudes_m: [[amplitude; 3]; CONSTITUENTS],
        phases_deg: [[0.0; 3]; CONSTITUENTS],
    };
    let tides = TideOptions {
        solid: true,
        ocean: true,
        ..TideOptions::default()
    };
    // Far larger than real loading values, so that the latitude and the height move.
    let with = RtkOptions {
        tides: tides.clone(),
        ocean_loading_rover: Some(loading(5.0)),
        ocean_loading_base: Some(loading(-3.0)),
        ..options()
    };
    let records = vec![record(g(1))];
    let states = vec![Some(state(point(&rr.into_array(), 0.3, 0.9), 0.0, 0))];
    let run = |receiver, position: &EcefPosition, options: &RtkOptions| {
        zero_difference(receiver, &records, &states, position, options, &nav()).unwrap()
    };
    for (receiver, loading) in [
        (Receiver::Rover, &with.ocean_loading_rover),
        (Receiver::Base, &with.ocean_loading_base),
    ] {
        let by = tides
            .displacement(epoch(), rr, loading.as_ref())
            .into_array();
        assert!(by.iter().any(|v| v.abs() > 1.0), "{by:?}");
        let mut moved = rr.into_array();
        for (value, add) in moved.iter_mut().zip(by) {
            *value += add;
        }
        let moved = EcefPosition::from_raw(moved);
        let out = run(receiver, &rr, &with);
        assert!(out[0].phase[0].is_some());
        assert_eq!(out, run(receiver, &moved, &options()));
        assert_ne!(out, run(receiver, &rr, &options()));
    }
}

fn position_of_geodetic() -> [f64; 3] {
    geodetic_to_ecef(&geodetic()).into_array()
}
