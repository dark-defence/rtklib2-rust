use super::position::MAX_GDOP;
use super::pseudorange::{
    corrected_pseudorange, pseudorange_variance, rescode, rescode_with_looks,
};
use super::raim::{RAIM_MIN_SATELLITES, RAIM_START_RMS, is_not_worse};
use super::solution::signed_sqrt;
use super::*;
use crate::atmos::{Klobuchar, klobuchar_delay, saastamoinen_delay};
use crate::consts::{CLIGHT, FREQ1_GLO, FREQL1, OMGE};
use crate::coord::{EcefPosition, Geodetic, geodetic_to_ecef};
use crate::coord::{ecef_to_geodetic, norm};
use crate::corrections::{ClockCorrection, CorrectionPart, OrbitCorrection, Validity};
use crate::ephemeris::Ephemeris;
use crate::ephemeris::EphemerisSource;
use crate::ephemeris::GroupDelay;
use crate::geometry::{azimuth_elevation, geometric_distance};
use crate::math;
use crate::obs::{SatObs, SignalObs};
use crate::precise::{OrbitEpoch, OrbitRecord, PreciseProducts, SatelliteAntenna};
use crate::rtk::{Rtk, RtkOptions};
use alloc::vec;
use core::f64::consts::PI;

// Source of the rules: the single point solution of RTKLIB-EX, its default options and
// its solution output, read; each test names its rule. The end-to-end values are in
// `crates/rtklib2-formats/tests/spp_reference.rs`. The inputs of the tests are made-up
// numbers; each expected value is worked out from the formula in the comment.

fn epoch_time() -> Time {
    Time::from_gps_week(1316, 518400.0).unwrap()
}

fn healthy_state(position: EcefPosition) -> SatState {
    SatState {
        transmit_time: epoch_time(),
        position,
        velocity: [0.0; 3],
        clock_bias: 0.0,
        clock_drift: 0.0,
        variance: 5.76,
        health: 0,
        group_delay: GroupDelay::Tgd(0.0),
    }
}

fn sat_data(prn: u8, state: Option<SatState>, pr: Option<f64>) -> SatData {
    SatData {
        satellite: Satellite::new(System::Gps, prn).unwrap(),
        state,
        observation: pr.map(|p| (Code::L1C, p)),
        channel: None,
        doppler: None,
        snr: 0.0,
        pseudorange_std: 0.0,
    }
}

/// The receiver of the tests (geodetic 35 N, 139 E, 70 m) and a satellite that is
/// 20200 km above the point `(lat, lon)`.
fn receiver() -> [f64; 3] {
    geodetic_to_ecef(&Geodetic::from_raw([
        35f64.to_radians(),
        139f64.to_radians(),
        70.0,
    ]))
    .into_array()
}

fn satellite_above(lat_deg: f64, lon_deg: f64) -> EcefPosition {
    geodetic_to_ecef(&Geodetic::from_raw([
        lat_deg.to_radians(),
        lon_deg.to_radians(),
        20_200_000.0,
    ]))
}

/// The residual and the look angles of the satellite as RTKLIB-EX computes them in one
/// pass; `pos` is the geodetic position of the receiver.
fn look(rr: &[f64; 3], rs: &EcefPosition) -> (f64, f64, f64, f64) {
    let rr = EcefPosition::from_raw(*rr);
    let (r, e) = geometric_distance(rs, &rr).unwrap();
    let pos = ecef_to_geodetic(&rr);
    let (az, el) = azimuth_elevation(&pos, &e);
    (r, az, el, e.x())
}

const MASK: f64 = 15.0 * (PI / 180.0);

/// The variance of a record without signal strength, with the default options.
fn default_variance(elevation: f64, system: System) -> f64 {
    pseudorange_variance(&SppOptions::default(), elevation, system, 0.0, 0.0)
}

fn one_row(iteration: usize, sat: SatData, rr: [f64; 3], dtr: f64, time: Time) -> Vec<Row> {
    let mut x = [0.0; NX];
    x[..4].copy_from_slice(&[rr[0], rr[1], rr[2], dtr]);
    rescode(iteration, &[sat], &x, time, None, MASK).0
}

/// Source: RTKLIB-EX source, read: the variance is the sum of the squared constant error
/// term and the squared elevation term divided by `sin(el)`, times the squared error ratio.
/// At 30 degrees: (9e-6 + 9e-6/0.5) * 90000 = 2.43. A division by the square of `sin(el)`
/// would give (9e-6 + 9e-6/0.25) * 90000 = 4.05.
#[test]
fn variance_divides_by_the_sine_not_its_square() {
    let v = default_variance(30f64.to_radians(), System::Gps);
    assert!((v - 2.43).abs() < 1e-9, "{v}");
    assert!((v - 4.05).abs() > 1.0);
}

/// Source: RTKLIB-EX source, read: an elevation below 5 degrees counts as 5
/// degrees. At 5 degrees: (9e-6 + 9e-6/sin 5deg) * 90000. A value of 6 degrees
/// differs, so the clip is not applied to every elevation.
#[test]
fn variance_uses_at_least_five_degrees() {
    let at_five = default_variance(5f64.to_radians(), System::Gps);
    let expected = (9e-6 + 9e-6 / 5f64.to_radians().sin()) * 90000.0;
    assert!((at_five - expected).abs() < 1e-9);
    assert_eq!(default_variance(2f64.to_radians(), System::Gps), at_five);
    assert_eq!(default_variance(-1.0, System::Gps), at_five);
    assert!(default_variance(6f64.to_radians(), System::Gps) < at_five);
    assert!(default_variance(f64::NAN, System::Gps).is_nan());
}

/// Iteration 0: no atmosphere. The residual is `p - (r + dtr - CLIGHT * clock_bias)` with
/// the pseudorange `p`, the distance `r`, the receiver clock `dtr` and the satellite
/// clock bias `clock_bias`; the variance is the variance of the satellite state plus
/// 0.3^2 (`ERR_CBIAS`) plus `pseudorange_variance`. The clock bias and the receiver clock
/// are set so that a mistake in a sign or in `CLIGHT` shows.
#[test]
fn iteration_zero_has_no_atmosphere() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let (r, _, el, _) = look(&rr, &rs);
    let mut state = healthy_state(rs);
    state.clock_bias = 1e-4; // 29979 m
    let pr = 21_000_000.0;
    let rows = one_row(
        0,
        sat_data(3, Some(state), Some(pr)),
        rr,
        1000.0,
        epoch_time(),
    );
    assert_eq!(rows.len(), 1);
    let expected_v = pr - (r + 1000.0 - CLIGHT * 1e-4);
    assert_eq!(rows[0].v, expected_v);
    let expected_var = 5.76 + 0.09 + default_variance(el, System::Gps);
    assert_eq!(rows[0].var, expected_var);
    // the design row is [-e, 1] and 0 in the columns of the other groups
    let (_, e) = geometric_distance(&rs, &EcefPosition::from_raw(rr)).unwrap();
    assert_eq!(
        rows[0].h,
        [-e.x(), -e.y(), -e.z(), 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]
    );
}

/// Iteration 1: the Klobuchar delay `dion` and the Saastamoinen delay `dtrp` enter
/// the residual, and `(0.5*dion)^2` and `(0.3/(sin(el)+0.1))^2` enter the variance. The
/// satellite is above the receiver at 40 degrees elevation, so `sin(el)` and its
/// square differ.
#[test]
fn later_iterations_add_the_atmosphere_and_its_variances() {
    let rr = receiver();
    let rs = satellite_above(70.0, 139.0);
    let (r, az, el, _) = look(&rr, &rs);
    assert!(el > 30f64.to_radians() && el < 60f64.to_radians());
    let pos = ecef_to_geodetic(&EcefPosition::from_raw(rr));
    let dion = klobuchar_delay(epoch_time(), None, &pos, az, el);
    let dtrp = saastamoinen_delay(&pos, el, 0.7);
    assert!(dion > 1.0 && dtrp > 1.0);
    let pr = 21_000_000.0;
    let state = healthy_state(rs);
    let rows = one_row(
        1,
        sat_data(3, Some(state), Some(pr)),
        rr,
        10.0,
        epoch_time(),
    );
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].v, pr - (r + 10.0 - CLIGHT * 0.0 + dion + dtrp));
    let vion = (dion * 0.5) * (dion * 0.5);
    let vtrp = (0.3 / (el.sin() + 0.1)) * (0.3 / (el.sin() + 0.1));
    assert_eq!(
        rows[0].var,
        5.76 + 0.09 + vion + vtrp + default_variance(el, System::Gps)
    );
    // The values with the square of `sin(el)` or without the 0.1 are far from the right one.
    let wrong = 5.76 + 0.09 + vion + (0.3 / (el.sin() * el.sin() + 0.1)).powi(2);
    assert!((rows[0].var - wrong).abs() > 1e-3);
}

/// The ionosphere term uses the time that the caller passes (the observation time, not the
/// transmission time). Two times 6 hours apart give two delays; the difference of the
/// residuals is the difference of the Klobuchar delays.
#[test]
fn ionosphere_uses_the_given_time() {
    let rr = receiver();
    let rs = satellite_above(70.0, 139.0);
    let (_, az, el, _) = look(&rr, &rs);
    let pos = ecef_to_geodetic(&EcefPosition::from_raw(rr));
    let t1 = epoch_time();
    let t2 = t1 + 21600.0;
    let d1 = klobuchar_delay(t1, None, &pos, az, el);
    let d2 = klobuchar_delay(t2, None, &pos, az, el);
    assert!((d1 - d2).abs() > 0.5);
    let state = healthy_state(rs);
    let a = one_row(1, sat_data(3, Some(state), Some(2.1e7)), rr, 0.0, t1);
    let b = one_row(1, sat_data(3, Some(state), Some(2.1e7)), rr, 0.0, t2);
    assert!(((a[0].v - b[0].v) - (d2 - d1)).abs() < 1e-9);
}

/// A satellite whose elevation is below the mask is skipped; exactly at the mask it is
/// used. Also, from the start position (0, 0, 0) every satellite has the elevation PI/2, so
/// none is skipped in the first iteration of the first epoch.
#[test]
fn mask_uses_the_elevation_of_the_current_position() {
    let rr = receiver();
    let rs = satellite_above(35.0, 150.0);
    let (_, _, el, _) = look(&rr, &rs);
    let state = healthy_state(rs);
    let mut x = [0.0; NX];
    x[..3].copy_from_slice(&rr);
    let sat = || sat_data(3, Some(state), Some(2.1e7));
    let run = |mask: f64, x: &[f64; NX]| rescode(0, &[sat()], x, epoch_time(), None, mask).0.len();
    assert_eq!(run(el, &x), 1);
    assert_eq!(run(f64::from_bits(el.to_bits() + 1), &x), 0);
    // from the origin: no mask applies
    assert_eq!(run(el, &[0.0; NX]), 1);
    assert_eq!(run(1.5, &[0.0; NX]), 1);
}

/// Health not 0, or a variance above 300^2. A variance of exactly 300^2 is used.
#[test]
fn unhealthy_and_inaccurate_satellites_are_excluded() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let count = |state: SatState| {
        one_row(
            0,
            sat_data(3, Some(state), Some(2.1e7)),
            rr,
            0.0,
            epoch_time(),
        )
        .len()
    };
    assert_eq!(count(healthy_state(rs)), 1);
    let mut s = healthy_state(rs);
    s.health = 1;
    assert_eq!(count(s), 0);
    s.health = 0;
    s.variance = 90000.0;
    assert_eq!(count(s), 1);
    s.variance = 90000.0 + 1e-9;
    assert_eq!(count(s), 0);
}

/// The pseudorange is `P1 - TGD*CLIGHT`; the group delay is not part of the satellite
/// clock term. A TGD of 1e-8 s changes the residual by -2.99792458 m.
#[test]
fn group_delay_reduces_the_pseudorange() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let row = |delay: f64| {
        let mut s = healthy_state(rs);
        s.group_delay = GroupDelay::Tgd(delay);
        one_row(0, sat_data(3, Some(s), Some(2.1e7)), rr, 0.0, epoch_time())[0].v
    };
    let diff = row(1e-8) - row(0.0);
    assert!((diff + 2.99792458).abs() < 1e-6, "{diff}");
}

/// A pseudorange of 0 and a corrected pseudorange of 0 skip the satellite; so does a
/// satellite without a state or without an observation.
#[test]
fn missing_or_zero_pseudorange_skips_the_satellite() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let state = healthy_state(rs);
    let count = |sat: SatData| one_row(0, sat, rr, 0.0, epoch_time()).len();
    assert_eq!(count(sat_data(3, Some(state), Some(2.1e7))), 1);
    assert_eq!(count(sat_data(3, Some(state), Some(0.0))), 0);
    assert_eq!(count(sat_data(3, Some(state), None)), 0);
    assert_eq!(count(sat_data(3, None, Some(2.1e7))), 0);
    // P1 - TGD*CLIGHT == 0
    let mut s = state;
    s.group_delay = GroupDelay::Tgd(1.0 / CLIGHT);
    assert_eq!(count(sat_data(3, Some(s), Some(1.0))), 0);
    // P1 == 0 is tested before the correction: with a group delay the
    // corrected value is not 0, and the satellite is still skipped
    assert_eq!(count(sat_data(3, Some(s), Some(0.0))), 0);
}

/// In the iterations after 0 a code without a frequency (here `L7Q`, which has none for
/// GPS) skips the satellite; in iteration 0 it is used because the frequency is not read
/// there.
#[test]
fn code_without_frequency_is_skipped_after_iteration_zero() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let make = || SatData {
        satellite: Satellite::new(System::Gps, 3).unwrap(),
        state: Some(healthy_state(rs)),
        observation: Some((Code::L7Q, 2.1e7)),
        channel: None,
        doppler: None,
        snr: 0.0,
        pseudorange_std: 0.0,
    };
    assert_eq!(one_row(0, make(), rr, 0.0, epoch_time()).len(), 1);
    assert_eq!(one_row(1, make(), rr, 0.0, epoch_time()).len(), 0);
}

/// When the next record has the same satellite, both records are skipped; two equal
/// records that do not stand side by side are both used.
#[test]
fn adjacent_duplicate_records_are_both_skipped() {
    let rr = receiver();
    let state = healthy_state(satellite_above(37.0, 140.0));
    let other = healthy_state(satellite_above(40.0, 130.0));
    let mut x = [0.0; NX];
    x[..3].copy_from_slice(&rr);
    let count = |sats: &[SatData]| rescode(0, sats, &x, epoch_time(), None, MASK).0.len();
    let g3 = || sat_data(3, Some(state), Some(2.1e7));
    let g5 = || sat_data(5, Some(other), Some(2.2e7));
    assert_eq!(count(&[g3(), g5()]), 2);
    assert_eq!(count(&[g3(), g3(), g5()]), 1);
    assert_eq!(count(&[g5(), g3(), g3()]), 1);
    // three equal records: the first two are skipped, the third is used
    assert_eq!(count(&[g3(), g3(), g3()]), 1);
    // not side by side: both are used
    assert_eq!(count(&[g3(), g5(), g3()]), 3);
}

fn galileo_only_epoch() -> ObsEpoch {
    ObsEpoch {
        time: epoch_time(),
        satellites: vec![SatObs {
            satellite: Satellite::new(System::Galileo, 1).unwrap(),
            signals: vec![SignalObs {
                source_slot: None,
                code: Code::L1C,
                pseudorange: Some(2.1e7),
                phase: None,
                doppler: None,
                snr: None,
                lli: 0,
                ..SignalObs::new(Code::L1C)
            }],
        }],
        code_selection: None,
    }
}

/// RTKLIB-EX keeps only the records of the selected systems and skips an epoch with none:
/// with the option `[Gps]` a Galileo-only epoch has no observation. With the default
/// systems the Galileo record stays; the navigation data has no record for it, so the
/// satellite state fails, the geometric distance rejects it and the number of rows is 6
/// (the constraint rows), below the 9 states: no satellite is used. An empty epoch has no
/// observation for any options.
#[test]
fn epoch_without_records_of_the_systems_has_no_observations() {
    let nav = Navigation::new(Vec::new(), None);
    let epoch = galileo_only_epoch();
    let options = SppOptions {
        systems: vec![System::Gps],
        ..SppOptions::default()
    };
    assert_eq!(
        Spp::new(options).solve(&epoch, &nav),
        Err(Error::NoObservations)
    );
    let options = SppOptions {
        systems: vec![System::Gps, System::Qzss],
        ..SppOptions::default()
    };
    assert_eq!(
        Spp::new(options).solve(&epoch, &nav),
        Err(Error::NoObservations)
    );
    assert_eq!(
        Spp::new(SppOptions::default()).solve(&epoch, &nav),
        Err(Error::TooFewSatellites { used: 0 })
    );
    let empty = ObsEpoch {
        satellites: Vec::new(),
        ..epoch
    };
    assert_eq!(
        Spp::new(SppOptions::default()).solve(&empty, &nav),
        Err(Error::NoObservations)
    );
}

/// The entry with satellites gives the error of `solve` and no list.
#[test]
fn solve_with_satellites_gives_the_error_of_solve() {
    let nav = Navigation::new(Vec::new(), None);
    let epoch = galileo_only_epoch();
    let empty = ObsEpoch {
        satellites: Vec::new(),
        ..epoch.clone()
    };
    for epoch in [epoch, empty] {
        let expected = Spp::new(SppOptions::default()).solve(&epoch, &nav);
        let detail = Spp::new(SppOptions::default()).solve_with_satellites(&epoch, &nav);
        assert_eq!(detail.map(|(solution, _)| solution), expected);
    }
}

/// The default systems of `rnx2rtkp` are GPS, GLONASS, Galileo and BeiDou: QZSS, NavIC and
/// SBAS are not in it.
#[test]
fn default_systems_are_those_of_rnx2rtkp() {
    assert_eq!(
        SppOptions::default().systems,
        vec![
            System::Gps,
            System::Glonass,
            System::Galileo,
            System::BeiDou
        ]
    );
}

/// Too few rows give "lack of valid sats" in RTKLIB-EX. Satellites without an
/// ephemeris are counted as not used: `used` is 0 here.
#[test]
fn satellites_without_ephemeris_are_not_used() {
    let nav = Navigation::new(Vec::new(), None);
    let mut spp = Spp::new(SppOptions::default());
    let signal = SignalObs {
        source_slot: None,
        code: Code::L1C,
        pseudorange: Some(2.1e7),
        phase: None,
        doppler: None,
        snr: None,
        lli: 0,
        ..SignalObs::new(Code::L1C)
    };
    let epoch = ObsEpoch {
        time: epoch_time(),
        satellites: (1..=5)
            .map(|prn| SatObs {
                satellite: Satellite::new(System::Gps, prn).unwrap(),
                signals: vec![signal.clone()],
            })
            .collect(),
        code_selection: None,
    };
    assert_eq!(
        spp.solve(&epoch, &nav),
        Err(Error::TooFewSatellites { used: 0 })
    );
}

/// The single point status is 5. All six numbers.
#[test]
fn status_numbers_are_those_of_c() {
    assert_eq!(SolutionStatus::Fix.q(), 1);
    assert_eq!(SolutionStatus::Float.q(), 2);
    assert_eq!(SolutionStatus::Sbas.q(), 3);
    assert_eq!(SolutionStatus::Dgps.q(), 4);
    assert_eq!(SolutionStatus::Single.q(), 5);
    assert_eq!(SolutionStatus::Ppp.q(), 6);
}

/// Each of the numbers 1 to 6 gives the status with that number; other numbers give none.
#[test]
fn status_from_quality_number() {
    for q in 1..=6 {
        assert_eq!(SolutionStatus::from_q(q).map(SolutionStatus::q), Some(q));
    }
    for q in [0, 7, u8::MAX] {
        assert_eq!(SolutionStatus::from_q(q), None);
    }
}

/// The default mask is 15 degrees.
#[test]
fn default_mask_is_fifteen_degrees() {
    assert_eq!(SppOptions::default().elevation_mask, 15.0 * (PI / 180.0));
}

fn solution_with(position: [f64; 3], covariance: [[f64; 3]; 3]) -> Solution {
    Solution {
        time: epoch_time(),
        position: EcefPosition::from_raw(position),
        covariance,
        clock_bias: 0.0,
        time_offsets: Vec::new(),
        status: SolutionStatus::Single,
        satellites: 4,
        age: None,
        ratio: None,
        raim_excluded: None,
        velocity: None,
    }
}

/// Source: RTKLIB-EX source, read: the deviations are the roots of the diagonal of the
/// local covariance matrix and the signed roots of its north-east, up-east and up-north
/// terms. At latitude 0 and longitude 0 the local axes are east = y, north = z, up = x.
/// With xx = 9, yy = 4, zz = 1 the standard deviations are up 3, east 2, north 1.
/// The covariances: (north, east) = zy = 0.25, (up, east) = xy = -0.5, (up, north) =
/// xz = -0.1. A swap of two of the values shows.
#[test]
fn enu_deviations_follow_outpos() {
    let cov = [[9.0, -0.5, -0.1], [-0.5, 4.0, 0.25], [-0.1, 0.25, 1.0]];
    let d = solution_with([RE_WGS84, 0.0, 0.0], cov).enu_deviations();
    let tol = 1e-12;
    assert!((d.north - 1.0).abs() < tol);
    assert!((d.east - 2.0).abs() < tol);
    assert!((d.up - 3.0).abs() < tol);
    assert!((d.north_east - 0.5).abs() < tol);
    assert!((d.east_up + 0.5_f64.sqrt()).abs() < tol);
    assert!((d.up_north + 0.1_f64.sqrt()).abs() < tol);
}

/// A negative diagonal element gives 0.0 and the other elements are not changed; the
/// signed root keeps the sign of an element. A NaN in the covariance gives 0.0 for the
/// three standard deviations (the product with the rotation matrix spreads it to all
/// elements).
#[test]
fn enu_deviations_of_bad_variances() {
    let cov = [[-9.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 1.0]];
    let d = solution_with([RE_WGS84, 0.0, 0.0], cov).enu_deviations();
    assert_eq!(d.up, 0.0);
    assert!((d.east - 2.0).abs() < 1e-12);
    assert!((d.north - 1.0).abs() < 1e-12);
    let nan = [[9.0, 0.0, 0.0], [0.0, f64::NAN, 0.0], [0.0, 0.0, 1.0]];
    let d = solution_with([RE_WGS84, 0.0, 0.0], nan).enu_deviations();
    assert_eq!((d.north, d.east, d.up), (0.0, 0.0, 0.0));
    assert_eq!(signed_sqrt(-4.0), -2.0);
    assert_eq!(signed_sqrt(4.0), 2.0);
    assert_eq!(signed_sqrt(0.0), 0.0);
}

// ---- rules of the systems ----

fn code_of(system: System) -> Code {
    match system {
        System::BeiDou => Code::L2I,
        System::Navic => Code::L5A,
        _ => Code::L1C,
    }
}

/// A record of any system; `number` is 1 for the first satellite of the system. A GLONASS
/// satellite has the channel 0.
fn sat_in(system: System, number: u8, state: Option<SatState>, pr: Option<f64>) -> SatData {
    let first_prn = match system {
        System::Qzss => 193,
        System::Sbas => 120,
        _ => 1,
    };
    SatData {
        satellite: Satellite::new(system, first_prn + number - 1).unwrap(),
        state,
        observation: pr.map(|p| (code_of(system), p)),
        channel: (system == System::Glonass).then_some(0),
        doppler: None,
        snr: 0.0,
        pseudorange_std: 0.0,
    }
}

const ALL_SYSTEMS: [System; 7] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
    System::Navic,
    System::Sbas,
];

/// Bound for a compared sum of variances (about 8 m2): the two sums can differ in the
/// last bits, and the elevation goes through trigonometric functions.
const SUM_BOUND: f64 = 1e-12;

/// Source: RTKLIB-EX source, read: the factor is GPS 1.0, GLONASS 1.5, SBAS 3.0, BeiDou
/// 1.0, QZSS 1.0, NavIC 1.5; Galileo has no case and takes the default, the factor of GPS
/// (1.0). The variance is the square of the factor times 2.43, the variance at 30 degrees
/// (see `variance_divides_by_the_sine_not_its_square`): 2.43 for the factor 1.0, 2.25 *
/// 2.43 = 5.4675 for 1.5 and 9 * 2.43 = 21.87 for 3.0.
#[test]
fn error_factor_depends_on_the_system() {
    let el = 30f64.to_radians();
    for (system, expected) in [
        (System::Gps, 2.43),
        (System::Glonass, 5.4675),
        (System::Galileo, 2.43),
        (System::Qzss, 2.43),
        (System::BeiDou, 2.43),
        (System::Navic, 5.4675),
        (System::Sbas, 21.87),
    ] {
        let v = default_variance(el, system);
        assert!((v - expected).abs() < 1e-9, "{system:?}: {v}");
    }
    // The row of a GLONASS satellite has the variance of the satellite state plus 0.3^2
    // plus `pseudorange_variance` with the factor 1.5, the row of a GPS satellite at the
    // same place with the factor 1.0.
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let (_, _, el, _) = look(&rr, &rs);
    let mut x = [0.0; NX];
    x[..3].copy_from_slice(&rr);
    let var = |system| {
        let sat = sat_in(system, 3, Some(healthy_state(rs)), Some(2.1e7));
        rescode(0, &[sat], &x, epoch_time(), None, MASK).0[0].var
    };
    let gps = var(System::Gps);
    assert_eq!(gps, 5.76 + 0.09 + default_variance(el, System::Gps));
    let glonass = var(System::Glonass);
    assert!((glonass - (5.76 + 0.09 + 2.25 * (gps - 5.76 - 0.09))).abs() < SUM_BOUND);
    assert!(var(System::Glonass) > gps + 0.1);
}

/// Source: RTKLIB-EX source, read: GLONASS is unhealthy when bit 0 or bit 3 is set, or
/// bit 2 is set with bit 1 clear: 1 (bit 0), 8 (bit 3) and 4 are excluded; 2 and 6 are
/// not. QZSS masks bit 0: 1 is used, 2 is excluded. Every other system is excluded by any
/// `svh`: GPS 1 and 2, Galileo 16 and 130 (the values of E14 and E18 in the STR1 file)
/// and also Galileo 1, which QZSS would mask. The same value gives a different result in
/// two systems.
#[test]
fn health_rule_depends_on_the_system() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let used = |system: System, svh: u32| {
        let mut state = healthy_state(rs);
        state.health = svh;
        let mut x = [0.0; NX];
        x[..3].copy_from_slice(&rr);
        let sat = sat_in(system, 3, Some(state), Some(2.1e7));
        rescode(0, &[sat], &x, epoch_time(), None, MASK).0.len() == 1
    };
    for (svh, expected) in [
        (0, true),
        (1, false),
        (8, false),
        (4, false),
        (2, true),
        (6, true),
    ] {
        assert_eq!(used(System::Glonass, svh), expected, "GLONASS {svh}");
    }
    // 9 and 5: bits of the mask 9; 3: bit 0 and 1
    for svh in [9, 5, 3, 12] {
        assert!(!used(System::Glonass, svh), "GLONASS {svh}");
    }
    assert!(used(System::Qzss, 1));
    assert!(!used(System::Qzss, 2));
    assert!(!used(System::Qzss, 3));
    assert!(!used(System::Qzss, 130));
    for system in [System::Gps, System::Galileo, System::BeiDou, System::Navic] {
        for svh in [1, 2, 16, 130] {
            assert!(!used(system, svh), "{system:?} {svh}");
        }
        assert!(used(system, 0), "{system:?}");
    }
    // The same values with the system GLONASS: 2 is used there, not in GPS.
    assert!(used(System::Glonass, 2) && !used(System::Gps, 2));
}

/// A variance above 300^2 excludes a satellite of every system, and exactly 300^2 does
/// not.
#[test]
fn large_variance_excludes_in_every_system() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let mut x = [0.0; NX];
    x[..3].copy_from_slice(&rr);
    for system in ALL_SYSTEMS {
        let count = |variance: f64| {
            let mut state = healthy_state(rs);
            state.variance = variance;
            let sat = sat_in(system, 3, Some(state), Some(2.1e7));
            rescode(0, &[sat], &x, epoch_time(), None, MASK).0.len()
        };
        assert_eq!(count(90000.0), 1, "{system:?}");
        assert_eq!(count(90000.0 + 1e-9), 0, "{system:?}");
    }
}

/// The row of a satellite of a group other than GPS and SBAS subtracts the state of its
/// group and has 1.0 in its column; column 3 is 1.0 in every row. The five states have
/// five different values, so a row that takes the state of another group differs.
#[test]
fn a_row_takes_the_clock_value_of_its_group() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let (r, _, _, _) = look(&rr, &rs);
    let mut x = [0.0; NX];
    x[..3].copy_from_slice(&rr);
    x[3] = 100.0;
    for (column, value) in [
        (4, 1000.0),
        (5, 2000.0),
        (6, 3000.0),
        (7, 4000.0),
        (8, 5000.0),
    ] {
        x[column] = value;
    }
    let pr = 2.1e7;
    for (system, group) in [
        (System::Gps, 0),
        (System::Sbas, 0),
        (System::Glonass, 1),
        (System::Galileo, 2),
        (System::BeiDou, 3),
        (System::Navic, 4),
        (System::Qzss, 5),
    ] {
        let sat = sat_in(system, 3, Some(healthy_state(rs)), Some(pr));
        let rows = rescode(0, &[sat], &x, epoch_time(), None, MASK).0;
        assert_eq!(rows.len(), 1, "{system:?}");
        let row = &rows[0];
        assert_eq!(row.group, group, "{system:?}");
        let group_value = if group == 0 { 0.0 } else { x[3 + group] };
        assert_eq!(row.v, pr - (r + 100.0) - group_value, "{system:?}");
        let mut expected = [0.0; NX];
        let (_, e) = geometric_distance(&rs, &EcefPosition::from_raw(rr)).unwrap();
        expected[..3].copy_from_slice(&[-e.x(), -e.y(), -e.z()]);
        expected[3] = 1.0;
        if group > 0 {
            expected[3 + group] = 1.0;
        }
        assert_eq!(row.h, expected, "{system:?}");
    }
}

/// The single frequency group delay. The numbers are worked out from the RTKLIB-EX rules
/// with `CLIGHT` 299792458 and a delay of 1e-8 s, which is 2.99792458 m. Every pair of
/// inputs that the code could mix has two different values: `tgd1` 1e-8 and `tgd2` 3e-8,
/// `e1_e5a` 1e-8 and `e1_e5b` 3e-8.
///
/// * GPS and QZSS: `P1-b1`, 2.99792458 m less.
/// * GLONASS: `b1=-dtaun*c` is -2.99792458; `gamma=(1.602/1.246)^2`, that is
///   `(9/7)^2 = 81/49`; `gamma-1` is 32/49; `P1-b1/(gamma-1)` is 2.99792458 * 49/32 =
///   4.590572 m more. No `dtaun` (a record before RINEX 3.05) gives no correction.
/// * Galileo (no F/NAV selection): the second delay, the BGD E5b/E1: 3e-8 s is
///   8.99377374 m less.
/// * BeiDou: the code `L2I` takes the first delay, TGD1: 2.99792458 m less; another code
///   (`L2Q`, `L2X`, `L1P`) takes delays that the records do not have.
/// * NavIC: `gamma=(2.492028/1.17645)^2` is 4.487029; `P1-gamma*b1` is
///   4.487029 * 2.99792458 = 13.45177 m less.
/// * SBAS: `P1`.
#[test]
fn group_delays_follow_prange() {
    let p1 = 2.1e7;
    let unit = 2.99792458;
    let check = |system, code, delay: GroupDelay, expected: f64| {
        let got = corrected_pseudorange(system, code, delay, p1);
        assert!(
            (got - (p1 + expected)).abs() < 1e-6,
            "{system:?} {code:?}: {}",
            got - p1
        );
    };
    for system in [System::Gps, System::Qzss] {
        check(system, Code::L1C, GroupDelay::Tgd(1e-8), -unit);
        check(system, Code::L1C, GroupDelay::Tgd(0.0), 0.0);
    }
    check(
        System::Glonass,
        Code::L1C,
        GroupDelay::Glonass { dtaun: Some(1e-8) },
        unit * 49.0 / 32.0,
    );
    check(
        System::Glonass,
        Code::L1C,
        GroupDelay::Glonass { dtaun: None },
        0.0,
    );
    let galileo = GroupDelay::Galileo {
        e1_e5a: 1e-8,
        e1_e5b: 3e-8,
    };
    check(System::Galileo, Code::L1C, galileo, -3.0 * unit);
    let beidou = GroupDelay::BeiDou {
        tgd1: 1e-8,
        tgd2: 3e-8,
    };
    check(System::BeiDou, Code::L2I, beidou, -unit);
    for code in [Code::L2Q, Code::L2X, Code::L1P, Code::L1C] {
        check(System::BeiDou, code, beidou, 0.0);
    }
    check(
        System::Navic,
        Code::L5A,
        GroupDelay::Tgd(1e-8),
        -13.451774865,
    );
    check(System::Sbas, Code::L1C, GroupDelay::Tgd(1e-8), 0.0);
    // A variant that does not fit the system gives no correction.
    check(System::Gps, Code::L1C, galileo, 0.0);
    check(System::Galileo, Code::L1C, GroupDelay::Tgd(1e-8), 0.0);
    check(System::BeiDou, Code::L2I, galileo, 0.0);
}

/// A GLONASS satellite takes the carrier frequency of its channel, `FREQ1_GLO` plus
/// `DFRQ1_GLO` times the channel: 1.602e9 + 0.5625e6 * (-4) = 1.59975e9 Hz for channel -4
/// and 1.602e9 + 0.5625e6 * 2 = 1.603125e9 Hz for channel 2. The ionosphere delay and its
/// variance scale with `(FREQL1/freq)^2` and its square. No channel gives no frequency:
/// the satellite is skipped from the iteration 1 on, and used in the iteration 0.
#[test]
fn glonass_ionosphere_uses_the_channel() {
    let rr = receiver();
    let rs = satellite_above(70.0, 139.0);
    let (_, az, el, _) = look(&rr, &rs);
    let pos = ecef_to_geodetic(&EcefPosition::from_raw(rr));
    let dion = klobuchar_delay(epoch_time(), None, &pos, az, el);
    let mut x = [0.0; NX];
    x[..3].copy_from_slice(&rr);
    let row = |channel: Option<i32>, iteration: usize| {
        let mut sat = sat_in(System::Glonass, 3, Some(healthy_state(rs)), Some(2.1e7));
        sat.channel = channel;
        rescode(iteration, &[sat], &x, epoch_time(), None, MASK).0
    };
    let a = row(Some(-4), 1);
    let b = row(Some(2), 1);
    assert_eq!(a.len(), 1);
    assert_eq!(b.len(), 1);
    // 0.9698140496 and 0.9657349203 (squares of 1.57542e9 over the two frequencies)
    let expected = dion * (0.9698140496196552 - 0.9657349203871277);
    assert!(((b[0].v - a[0].v) - expected).abs() < 1e-9);
    assert!(expected.abs() > 1e-3);
    assert!((a[0].var - b[0].var).abs() > 1e-6);
    assert_eq!(row(None, 1).len(), 0);
    assert_eq!(row(None, 0).len(), 1);
    // a channel outside -7 to 6 has no frequency (the frequency lookup gives none)
    assert_eq!(row(Some(7), 1).len(), 0);
}

// ---- solutions of several systems ----

/// Twelve points (latitude, longitude in degrees) near the receiver (35 N, 139 E); a
/// satellite 20200 km above each has an elevation of more than 20 degrees.
const POINTS: [(f64, f64); 12] = [
    (35.3, 139.2),
    (58.0, 139.0),
    (12.0, 139.0),
    (35.0, 168.0),
    (35.0, 110.0),
    (55.0, 160.0),
    (55.0, 118.0),
    (15.0, 160.0),
    (15.0, 118.0),
    (45.0, 150.0),
    (25.0, 128.0),
    (45.0, 128.0),
];

/// Records of the plan `(system, point index, clock value in m)`: the state is healthy
/// at the point, the pseudorange is the geometric distance plus the clock value (no
/// atmosphere). A GPS value is the receiver clock; the value of another system is the
/// receiver clock of GPS plus the time offset, here without the GPS part.
fn synthetic(plan: &[(System, usize, f64)]) -> Vec<SatData> {
    let rr = receiver();
    plan.iter()
        .enumerate()
        .map(|(number, &(system, point, clock))| {
            let (lat, lon) = POINTS[point];
            let rs = satellite_above(lat, lon);
            let (r, _, el, _) = look(&rr, &rs);
            assert!(el > 20f64.to_radians(), "point {point}");
            let prn = u8::try_from(number + 1).unwrap();
            sat_in(system, prn, Some(healthy_state(rs)), Some(r + clock))
        })
        .collect()
}

fn solve_plan(plan: &[(System, usize, f64)]) -> Result<Solution, Error> {
    let sats = synthetic(plan);
    Spp::new(SppOptions::default()).solve_records(epoch_time(), sats, None)
}

fn distance_to_receiver(solution: &Solution) -> f64 {
    let rr = receiver();
    let d = [
        solution.position.as_array()[0] - rr[0],
        solution.position.as_array()[1] - rr[1],
        solution.position.as_array()[2] - rr[2],
    ];
    norm(&d)
}

/// The pseudoranges have no atmosphere and the engine models one (a few metres), so
/// the position and the clock values are right within 60 m. The clock values of the
/// groups are far apart (1000 m to 5000 m), so a value taken for another group is a
/// failure. The offsets are listed in the order GLONASS, Galileo, BeiDou, NavIC,
/// QZSS; the clock of GPS is `clock_bias`.
#[test]
fn time_offsets_are_listed_in_the_c_order() {
    use System::{BeiDou, Galileo, Glonass, Gps, Navic, Qzss};
    let plan = [
        (Gps, 0, 300.0),
        (Gps, 1, 300.0),
        (Gps, 2, 300.0),
        (Qzss, 3, 5300.0),
        (Qzss, 4, 5300.0),
        (Glonass, 5, 1300.0),
        (Glonass, 6, 1300.0),
        (Galileo, 7, 2300.0),
        (Galileo, 8, 2300.0),
        (BeiDou, 9, 3300.0),
        (BeiDou, 10, 3300.0),
        (Navic, 11, 4300.0),
    ];
    let solution = solve_plan(&plan).expect("a solution");
    assert!(distance_to_receiver(&solution) < 60.0);
    assert_eq!(solution.satellites, 12);
    let tolerance = 60.0 / CLIGHT;
    assert!((solution.clock_bias - 300.0 / CLIGHT).abs() < tolerance);
    let systems: Vec<System> = solution.time_offsets.iter().map(|t| t.system).collect();
    assert_eq!(systems, [Glonass, Galileo, BeiDou, Navic, Qzss]);
    // The pseudorange of a satellite of another group is the clock of GPS (300 m) plus
    // the offset, so the offsets are 1000 m, 2000 m, 3000 m, 4000 m and 5000 m.
    for (offset, metres) in solution
        .time_offsets
        .iter()
        .zip([1000.0, 2000.0, 3000.0, 4000.0, 5000.0])
    {
        assert!(
            (offset.offset - metres / CLIGHT).abs() < tolerance,
            "{:?}: {}",
            offset.system,
            offset.offset * CLIGHT
        );
    }
    // the time of the solution is the epoch time minus the clock bias
    assert_eq!(solution.time, epoch_time() + (-solution.clock_bias));
}

/// Only the groups with a used satellite are listed, and a group without a satellite does
/// not change the other values. Without a GPS or SBAS satellite `clock_bias` is 0.0 and
/// the time of the solution is the observation time; the offsets are then the full clock
/// values. RTKLIB-EX ties the clock state of GPS by a constraint row, so its update is 0
/// up to rounding and nothing of it is printed; the engine does not estimate it.
#[test]
fn without_gps_the_clock_bias_stays_zero() {
    use System::{Galileo, Glonass, Qzss};
    let plan = [
        (Glonass, 0, 1000.0),
        (Glonass, 1, 1000.0),
        (Glonass, 2, 1000.0),
        (Qzss, 3, 2000.0),
        (Qzss, 4, 2000.0),
        (Galileo, 5, 3000.0),
        (Galileo, 6, 3000.0),
    ];
    let solution = solve_plan(&plan).expect("a solution");
    assert!(distance_to_receiver(&solution) < 60.0);
    assert_eq!(solution.clock_bias, 0.0);
    assert_eq!(solution.time, epoch_time());
    let listed: Vec<(System, f64)> = solution
        .time_offsets
        .iter()
        .map(|t| (t.system, (t.offset * CLIGHT / 100.0).round() * 100.0))
        .collect();
    assert_eq!(
        listed,
        [(Glonass, 1000.0), (Galileo, 3000.0), (Qzss, 2000.0),]
    );
    // SBAS counts with GPS: its clock is `clock_bias`.
    let sbas = [
        (System::Sbas, 0, 700.0),
        (System::Sbas, 1, 700.0),
        (System::Sbas, 2, 700.0),
        (System::Sbas, 3, 700.0),
    ];
    let solution = solve_plan(&sbas).expect("a solution");
    assert!((solution.clock_bias * CLIGHT - 700.0).abs() < 60.0);
    assert!(solution.time_offsets.is_empty());
}

/// The least number of used satellites is 3 plus the number of groups with a used
/// satellite (RTKLIB-EX counts the constraint rows: the used satellites plus 6 minus the
/// groups must be at least 9). One group: 4 give a solution, 3 do not. Two groups: 5 give
/// a solution, 4 do not (also without GPS). Three groups: 6 and 5.
#[test]
fn the_least_number_of_satellites_is_three_plus_the_groups() {
    use System::{Galileo, Glonass, Gps};
    let ok = |plan: &[(System, usize, f64)]| solve_plan(plan).map(|s| s.satellites);
    let few = |used| Err(Error::TooFewSatellites { used });
    let gps = [(Gps, 0, 0.0), (Gps, 1, 0.0), (Gps, 3, 0.0), (Gps, 4, 0.0)];
    assert_eq!(ok(&gps), Ok(4));
    assert_eq!(ok(&gps[..3]), few(3));
    // two groups
    let mut two = gps.to_vec();
    two.push((Glonass, 5, 500.0));
    assert_eq!(ok(&two), Ok(5));
    assert_eq!(ok(&two[1..]), few(4));
    let no_gps = [
        (Glonass, 0, 0.0),
        (Glonass, 1, 0.0),
        (Glonass, 3, 0.0),
        (Galileo, 4, 500.0),
        (Galileo, 5, 500.0),
    ];
    assert_eq!(ok(&no_gps), Ok(5));
    assert_eq!(ok(&no_gps[1..]), few(4));
    // three groups
    let mut three = two.clone();
    three.push((Galileo, 6, 900.0));
    assert_eq!(ok(&three), Ok(6));
    assert_eq!(ok(&three[1..]), few(5));
    // A group with a satellite that is not used (no state) does not count.
    let mut with_lost = gps.to_vec();
    with_lost.push((Glonass, 5, 500.0));
    let mut sats = synthetic(&with_lost);
    sats[4].state = None;
    assert_eq!(
        Spp::new(SppOptions::default())
            .solve_records(epoch_time(), sats, None)
            .map(|s| s.satellites),
        Ok(4)
    );
}

/// A geometry with a GDOP above 30 gives `BadGeometry`. Four satellites within 2 degrees
/// of each other; the matrix is not singular but the GDOP is far above 30. With a good
/// geometry of the same number of satellites the same code gives a solution.
#[test]
fn a_large_gdop_is_a_bad_geometry() {
    let rr = receiver();
    let close: Vec<SatData> = [(35.0, 139.0), (36.0, 140.0), (35.5, 139.8), (34.5, 138.4)]
        .iter()
        .enumerate()
        .map(|(number, &(lat, lon))| {
            let rs = satellite_above(lat, lon);
            let (r, _, _, _) = look(&rr, &rs);
            let prn = u8::try_from(number + 1).unwrap();
            sat_in(System::Gps, prn, Some(healthy_state(rs)), Some(r))
        })
        .collect();
    let result = Spp::new(SppOptions::default()).solve_records(epoch_time(), close, None);
    match result {
        Err(Error::BadGeometry { gdop: Some(gdop) }) => assert!(gdop > MAX_GDOP, "{gdop}"),
        other => panic!("{other:?}"),
    }
}

/// A GLONASS record that is far below the horizon of the receiver: the point opposite to
/// it on the Earth (35 S, 41 W), so it is below the mask at every later position (the
/// test result shows it). Its pseudorange is consistent with the true receiver.
fn below_the_horizon(number: u8, clock: f64) -> SatData {
    let rr = receiver();
    let rs = satellite_above(-35.0, -41.0);
    let (r, _, el, _) = look(&rr, &rs);
    assert!(el < 0.0);
    sat_in(
        System::Glonass,
        number,
        Some(healthy_state(rs)),
        Some(r + clock),
    )
}

/// A group that has a row in the iteration 0 and none at convergence. The iteration
/// starts at the origin (0, 0, 0), where every satellite has the elevation PI/2, so the
/// GLONASS satellite that is below the horizon of the receiver is used in the first
/// iteration. From the iteration 1 on the elevation is that of the position found, below
/// the mask (the test result shows it): the elevation mask skips it, so its group stays
/// unused and RTKLIB-EX ties its state with a constraint row. By hand, in the last
/// iteration: 5 GPS rows and 5 constraint rows give 10 rows, not below the 9 states; the
/// count of used satellites is 5. The group is not in the offsets, and `satellites` is
/// the 5 rows of the last iteration, not the 6 of the first.
#[test]
fn a_group_that_loses_its_only_row_is_not_listed() {
    use System::Gps;
    let mut sats = synthetic(&[
        (Gps, 0, 300.0),
        (Gps, 1, 300.0),
        (Gps, 2, 300.0),
        (Gps, 3, 300.0),
        (Gps, 4, 300.0),
    ]);
    sats.push(below_the_horizon(1, 1300.0));
    // Premise: at the origin every satellite is seen at PI/2, so the mask drops no row:
    // 6 rows in the iteration 0.
    assert_eq!(
        rescode(0, &sats, &[0.0; NX], epoch_time(), None, MASK)
            .0
            .len(),
        6
    );
    let solution = Spp::new(SppOptions::default())
        .solve_records(epoch_time(), sats, None)
        .expect("a solution");
    assert!(solution.time_offsets.is_empty());
    assert_eq!(solution.satellites, 5);
    assert!(distance_to_receiver(&solution) < 60.0);
    assert!((solution.clock_bias * CLIGHT - 300.0).abs() < 60.0);
}

/// The same loss makes the rows too few in the iteration 1. Three GPS rows and one
/// GLONASS row above the mask, plus the GLONASS satellite below the horizon: the
/// iteration 0 has 5 rows and 2 groups, so 5 + 4 = 9 rows, not below the 9 states. In the
/// iteration 1 the satellite below the horizon is skipped: 4 rows and 2 groups give 4 + 4
/// = 8 < 9, "lack of valid sats ns=8" in RTKLIB-EX. The count of this port is the number
/// of used satellites of the current iteration, 4.
#[test]
fn the_rows_of_the_current_iteration_decide() {
    use System::{Glonass, Gps};
    let mut sats = synthetic(&[
        (Gps, 1, 300.0),
        (Gps, 3, 300.0),
        (Gps, 4, 300.0),
        (Glonass, 2, 1300.0),
    ]);
    sats.push(below_the_horizon(2, 1300.0));
    // Premise: at the origin the mask drops no row (see the test above): 5 rows.
    assert_eq!(
        rescode(0, &sats, &[0.0; NX], epoch_time(), None, MASK)
            .0
            .len(),
        5
    );
    let result = Spp::new(SppOptions::default()).solve_records(epoch_time(), sats, None);
    assert_eq!(
        result.map(|s| s.satellites),
        Err(Error::TooFewSatellites { used: 4 })
    );
}

// RAIM tests. The records are made from `synthetic` with the atmosphere of the model
// added (see `with_model_atmosphere`), so a trial without the faulty record is consistent
// and finds the receiver; the expected position is the one that the records are made
// from.

/// An rms that counts as about 0 in the RAIM tests (m).
const ABOUT_ZERO_RMS: f64 = 1e-3;

/// The bound of each position axis of a RAIM solution from the receiver (m).
const AT_RECEIVER_BOUND: f64 = 1e-4;

const RAIM_PLAN: [(System, usize, f64); 6] = [
    (System::Gps, 0, 300.0),
    (System::Gps, 1, 300.0),
    (System::Gps, 2, 300.0),
    (System::Gps, 3, 300.0),
    (System::Gps, 4, 300.0),
    (System::Gps, 5, 300.0),
];

/// Adds to each pseudorange the ionosphere and troposphere terms that the engine models
/// at the position of the receiver (iteration 1): the term is the distance plus the clock
/// value minus the pseudorange plus the residual. A record without a state gets nothing.
fn with_model_atmosphere(sats: &mut [SatData]) {
    let rr = receiver();
    let x = [rr[0], rr[1], rr[2], 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    for sat in sats.iter_mut() {
        let (Some(state), Some((code, pr))) = (&sat.state, sat.observation) else {
            continue;
        };
        let (r, _) = geometric_distance(&state.position, &EcefPosition::from_raw(rr)).unwrap();
        let rows = rescode(1, core::slice::from_ref(sat), &x, epoch_time(), None, MASK).0;
        assert_eq!(rows.len(), 1);
        // v = pr - r - term (the clock group value is not in `x`)
        let term = pr - r - rows[0].v;
        sat.observation = Some((code, pr + term));
    }
}

fn add_error(sat: &mut SatData, metres: f64) {
    let (code, pr) = sat.observation.unwrap();
    sat.observation = Some((code, pr + metres));
}

fn raim_engine(raim: bool, start: [f64; 3]) -> Spp {
    let mut spp = Spp::new(SppOptions {
        raim,
        ..SppOptions::default()
    });
    spp.position = start;
    spp
}

fn antipode() -> [f64; 3] {
    let rr = receiver();
    [-rr[0], -rr[1], -rr[2]]
}

fn gps(number: u8) -> Satellite {
    Satellite::new(System::Gps, number).unwrap()
}

fn assert_at_receiver(solution: &Solution) {
    let rr = receiver();
    for (axis, (value, wanted)) in solution.position.as_array().iter().zip(&rr).enumerate() {
        let error = value - wanted;
        assert!(error.abs() < AT_RECEIVER_BOUND, "axis {axis}: {error}");
    }
}

/// The first solve at the antipode: the receiver sees no satellite there (all are below the
/// mask), so the first solve fails in the iteration 0 with 0 used satellites.
fn assert_first_solve_fails(sats: Vec<SatData>) {
    let result = raim_engine(false, antipode()).solve_records(epoch_time(), sats, None);
    assert_eq!(result, Err(Error::TooFewSatellites { used: 0 }));
}

/// The RAIM trials for the records, as (rms, used satellites) of each trial that
/// converges: the same start chain as the engine.
fn raim_trials(mut sats: Vec<SatData>) -> Vec<Option<(f64, usize)>> {
    let mut chain = [0.0; POSITION_STATES];
    let mut out = Vec::new();
    for i in 0..sats.len() {
        let dropped = sats.remove(i);
        let trial = Spp::estimate(&mut chain, MASK, epoch_time(), &sats, None);
        sats.insert(i, dropped);
        out.push(trial.ok().map(|(solution, residuals, _)| {
            let sum: f64 = residuals.iter().map(|v| v * v).sum();
            (
                math::sqrt(sum / residuals.len() as f64),
                solution.satellites,
            )
        }));
    }
    out
}

/// The first solve fails, 6 records, one with a blunder of 3000 m. The engine starts at
/// the antipode, so every start that the trials could take from the engine position
/// fails; they start at (0, 0, 0) and find the receiver. Without RAIM the error of the
/// first solve stays. The engine position is the position of the accepted trial.
#[test]
fn raim_trials_start_at_the_origin() {
    let build = || {
        let mut sats = synthetic(&RAIM_PLAN);
        with_model_atmosphere(&mut sats);
        add_error(&mut sats[2], 3000.0);
        sats
    };
    assert_eq!(build().len(), 6);
    // The premise: the first solve of the tested list fails, and with RAIM off the error
    // is the result.
    assert_first_solve_fails(build());
    let mut spp = raim_engine(true, antipode());
    let solution = spp.solve_records(epoch_time(), build(), None).unwrap();
    assert_eq!(solution.raim_excluded, Some(gps(3)));
    assert_eq!(solution.satellites, 5);
    assert_at_receiver(&solution);
    assert_eq!(spp.position, solution.position.into_array());
}

/// A trial with fewer than 5 used satellites is skipped. 5 good records, one of them with
/// a small error of 4 m, and the second record without a state. The trial that drops the
/// record without a state has 5 used satellites and an rms between 0 and 100 m. A trial
/// that drops a good record has 4 used satellites and residuals of about 0, which would
/// win without the rule.
#[test]
fn raim_trial_needs_five_used_satellites() {
    let sats = synthetic_with_error_and_gap();
    assert_eq!(sats.len(), 6);
    // The premise: the trial without the record with index 1 has 5 used satellites and an
    // rms that is clearly above 0 and below 100 m; the other trials have 4 or fail.
    let trials = raim_trials(synthetic_with_error_and_gap());
    assert_eq!(trials.len(), 6);
    let (rms, used) = trials[1].unwrap();
    assert_eq!(used, 5);
    assert!(rms > 0.5 && rms < RAIM_START_RMS, "{rms}");
    // The trial without the record 0 fails (the geometry of its 4 records), the others
    // converge with 4 used satellites and an rms of about 0.
    let mut four = 0;
    for (i, trial) in trials.iter().enumerate().filter(|(i, _)| *i != 1) {
        if let Some((rms, used)) = trial {
            assert_eq!(*used, 4, "trial {i}");
            assert!(*rms < ABOUT_ZERO_RMS, "trial {i}: {rms}");
            four += 1;
        }
    }
    assert_eq!(four, 4);
    assert_first_solve_fails(synthetic_with_error_and_gap());
    let solution = raim_engine(true, antipode())
        .solve_records(epoch_time(), sats, None)
        .unwrap();
    assert_eq!(solution.raim_excluded, Some(gps(2)));
    assert_eq!(solution.satellites, 5);
}

fn synthetic_with_error_and_gap() -> Vec<SatData> {
    let mut sats = synthetic(&RAIM_PLAN);
    with_model_atmosphere(&mut sats);
    add_error(&mut sats[4], 4.0);
    sats[1].state = None;
    sats
}

/// Two blunders (5000 m and -8000 m). The premise: every trial with 5 or more used
/// satellites has an rms above 100 m, and one exists. Then no trial is kept, the error of
/// the first solve is the result and the engine position stays at the start.
#[test]
fn raim_without_an_accepted_trial_returns_the_first_error() {
    let two_blunders = || {
        let mut sats = synthetic(&RAIM_PLAN);
        with_model_atmosphere(&mut sats);
        add_error(&mut sats[1], 5000.0);
        add_error(&mut sats[4], -8000.0);
        sats
    };
    let sats = two_blunders();
    assert_eq!(sats.len(), 6);
    let trials = raim_trials(two_blunders());
    assert_eq!(trials.len(), 6);
    // A trial counts as converged when it has 5 or more used satellites; one with fewer is
    // skipped at once.
    let mut converged = 0;
    for (i, trial) in trials.iter().enumerate() {
        if let Some((rms, used)) = trial.filter(|(_, used)| *used >= RAIM_MIN_SATELLITES) {
            assert!(rms > RAIM_START_RMS, "trial {i}: {rms} with {used} used");
            converged += 1;
        }
    }
    assert!(converged >= 1);
    let mut spp = raim_engine(true, antipode());
    let result = spp.solve_records(epoch_time(), sats, None);
    assert_eq!(result, Err(Error::TooFewSatellites { used: 0 }));
    assert_eq!(spp.position, antipode());
}

/// A trial drops one record, not one satellite. 4 good records, then the good record D
/// and a record D' of the same satellite with a blunder of 2500 m, side by side. The
/// trial without D' has 5 used satellites and finds the receiver. The trial without D has
/// the blunder. A trial without a good record keeps D and D' side by side: the residual
/// pass skips both (3 used, too few). A trial that dropped a whole satellite would have 4
/// rows.
#[test]
fn raim_drops_one_record_of_a_duplicated_pair() {
    let sats = pair_records();
    assert_eq!(sats.len(), 6);
    assert_eq!(sats[4].satellite, sats[5].satellite);
    // The premise: a trial without a good record fails (D and D' are skipped, 3 used), the
    // trial without D has 5 used satellites and a large rms, the trial without D' has 5
    // used satellites and an rms of about 0.
    let trials = raim_trials(pair_records());
    assert_eq!(trials.len(), 6);
    assert!(trials[..4].iter().all(Option::is_none));
    let (blunder_rms, used) = trials[4].unwrap();
    assert_eq!(used, 5);
    assert!(blunder_rms > RAIM_START_RMS, "{blunder_rms}");
    let (good_rms, used) = trials[5].unwrap();
    assert_eq!(used, 5);
    assert!(good_rms < ABOUT_ZERO_RMS, "{good_rms}");
    assert_first_solve_fails(pair_records());
    let solution = raim_engine(true, antipode())
        .solve_records(epoch_time(), sats, None)
        .unwrap();
    assert_eq!(solution.raim_excluded, Some(gps(5)));
    assert_eq!(solution.satellites, 5);
    assert_at_receiver(&solution);
}

/// 4 good records, the good record D of the satellite 5 and a record D' of the same
/// satellite with a blunder of 2500 m.
fn pair_records() -> Vec<SatData> {
    let mut sats = synthetic(&RAIM_PLAN[..5]);
    with_model_atmosphere(&mut sats);
    let (_, pr) = sats[4].observation.unwrap();
    let position = sats[4].state.unwrap().position;
    let mut twin = sat_in(System::Gps, 5, Some(healthy_state(position)), Some(pr));
    add_error(&mut twin, 2500.0);
    sats.push(twin);
    sats
}

/// A trial with 5 used satellites in two clock groups has as many satellites as states
/// and residuals of about 0. 4 GPS records, 1 Galileo record and 1 record without a state
/// (the Galileo clock value is 900 m, the GPS value 300 m). The trial without the record
/// with no state is the only one with 5 used satellites; the others have 4 used or too
/// few rows for two groups.
#[test]
fn raim_accepts_as_many_satellites_as_states() {
    let plan = [
        (System::Gps, 0, 300.0),
        (System::Gps, 1, 300.0),
        (System::Gps, 2, 300.0),
        (System::Galileo, 3, 900.0),
        (System::Gps, 4, 300.0),
        (System::Gps, 5, 300.0),
    ];
    let build = || {
        let mut sats = synthetic(&plan);
        with_model_atmosphere(&mut sats);
        sats[5].state = None;
        sats
    };
    let trials = raim_trials(build());
    assert_eq!(trials.len(), 6);
    assert_eq!(trials[5].map(|(_, used)| used), Some(5));
    assert!(trials[5].unwrap().0 < ABOUT_ZERO_RMS);
    for trial in &trials[..5] {
        assert!(trial.is_none_or(|(_, used)| used < RAIM_MIN_SATELLITES));
    }
    assert_first_solve_fails(build());
    let solution = raim_engine(true, antipode())
        .solve_records(epoch_time(), build(), None)
        .unwrap();
    assert_eq!(solution.raim_excluded, Some(gps(6)));
    assert_eq!(solution.satellites, 5);
    assert_eq!(solution.time_offsets.len(), 1);
    assert_eq!(solution.time_offsets[0].system, System::Galileo);
}

/// The first solve is valid, with a blunder of 40 m absorbed by the solution (6 records,
/// start at the origin). RAIM does not run: the solutions with and without RAIM are equal
/// and nothing is excluded.
#[test]
fn raim_does_not_run_after_a_valid_first_solve() {
    let build = || {
        let mut sats = synthetic(&RAIM_PLAN);
        with_model_atmosphere(&mut sats);
        add_error(&mut sats[2], 40.0);
        sats
    };
    assert_eq!(build().len(), 6);
    let off = raim_engine(false, [0.0; 3])
        .solve_records(epoch_time(), build(), None)
        .unwrap();
    // The premise: the blunder moves the solution by more than 5 m.
    let rr = receiver();
    let moved = norm(&[
        off.position.as_array()[0] - rr[0],
        off.position.as_array()[1] - rr[1],
        off.position.as_array()[2] - rr[2],
    ]);
    assert!(moved > 5.0, "{moved}");
    let on = raim_engine(true, [0.0; 3])
        .solve_records(epoch_time(), build(), None)
        .unwrap();
    assert_eq!(on, off);
    assert_eq!(on.raim_excluded, None);
}

/// An equal rms is accepted, so the later trial wins. 100.0 against the start value is
/// accepted, the next value above 100.0 is not. A NaN is not above anything and is
/// accepted.
#[test]
fn raim_comparison_follows_c() {
    assert!(is_not_worse(1.25, 1.25));
    assert!(is_not_worse(1.0, 1.25));
    assert!(!is_not_worse(1.5, 1.25));
    assert_eq!(RAIM_START_RMS, 100.0);
    assert!(is_not_worse(100.0, RAIM_START_RMS));
    let above = f64::from_bits(100.0_f64.to_bits() + 1);
    assert!(above > 100.0);
    assert!(!is_not_worse(above, RAIM_START_RMS));
    assert!(is_not_worse(f64::NAN, RAIM_START_RMS));
}

/// The records of `pair_records` and one good record F after the pair.
fn pair_and_record_after() -> Vec<SatData> {
    let mut sats = pair_records();
    let mut records = synthetic(&RAIM_PLAN);
    with_model_atmosphere(&mut records);
    sats.push(records.pop().unwrap());
    sats
}

/// Known difference K13: the records g1 to g4, D, D' and F (D and D' of one satellite, side
/// by side, D' with a blunder of 2500 m). Each trial of RTKLIB-EX has 6 slots; the records
/// without the dropped one fill the slots 0 to 5 in order, and the residual pass skips both
/// records of a pair without writing the second slot. By hand:
///
/// * The trials without g1 to g4 (trials 0 to 3) have D and D' at the slots 3 and 4 and
///   read the slot 4. No earlier trial wrote it (trials 0 to 3 skip it), so the used flag
///   of that slot was never set: C is not defined for these trials.
/// * The trial without D (trial 4) has D' at the slot 4 and F at the slot 5; the trial
///   without D' (trial 5) has D at the slot 4 and F at the slot 5. In trial 5, F is used
///   with a residual of about 0.
/// * The trial without F (trial 6) has D and D' at the slots 4 and 5 and reads the slot 5.
///   The residual pass does not write it, so it holds what trial 5 wrote for F. C counts
///   4 real rows and that slot: 5 satellites and an rms of about 0. It keeps the trial when
///   its rms is not above the best rms so far, which is that of trial 5 when the trials 0
///   to 3 kept no smaller one.
///
/// This port counts only the real rows of a trial: the trial without F has 4 used
/// satellites and is skipped (fewer than 5). The trial without D' has 6 used satellites
/// and an rms of about 0 and is kept. Expected values follow the rule of rtklib2 for
/// known difference K13 (see the module documentation of `spp`).
#[test]
fn raim_counts_only_the_rows_of_a_trial_with_a_pair() {
    let sats = pair_and_record_after();
    assert_eq!(sats.len(), 7);
    assert_eq!(sats[4].satellite, sats[5].satellite);
    assert_ne!(sats[6].satellite, sats[5].satellite);
    // The premise: the trial without F has the pair side by side and 4 real rows.
    let trials = raim_trials(pair_and_record_after());
    assert_eq!(trials.len(), 7);
    let (_, used) = trials[6].unwrap();
    assert_eq!(used, 4);
    // The trial without D has the blunder; the trial without D' has 6 rows and no error.
    let (blunder_rms, used) = trials[4].unwrap();
    assert_eq!(used, 6);
    assert!(blunder_rms > RAIM_START_RMS, "{blunder_rms}");
    let (good_rms, used) = trials[5].unwrap();
    assert_eq!(used, 6);
    assert!(good_rms < ABOUT_ZERO_RMS, "{good_rms}");
    assert_first_solve_fails(pair_and_record_after());
    let solution = raim_engine(true, antipode())
        .solve_records(epoch_time(), sats, None)
        .unwrap();
    assert_eq!(solution.raim_excluded, Some(gps(5)));
    assert_eq!(solution.satellites, 6);
    assert_at_receiver(&solution);
}

/// The satellite L of the test of the start chain: a GPS record that is far below the
/// horizon of the receiver (the point opposite to it on the Earth) with a
/// pseudorange that is 1.0e8 m too large.
fn low_blunder() -> SatData {
    let rr = receiver();
    // The point opposite to the receiver: latitude negated, longitude minus 180 degrees.
    let pos = ecef_to_geodetic(&EcefPosition::from_raw(rr));
    let rs = satellite_above(
        -pos.latitude_rad().to_degrees(),
        pos.longitude_rad().to_degrees() - 180.0,
    );
    let (r, _, _, _) = look(&rr, &rs);
    sat_in(System::Gps, 7, Some(healthy_state(rs)), Some(r + 1.0e8))
}

/// The records of the test of the start chain, in this order: L, g1 (a blunder of 3000 m),
/// g2 to g5 and Y (good, high satellites).
fn chain_records() -> Vec<SatData> {
    // The points of g1 to Y: g1 at the edge, g2 to Y spread around the sky and one of them
    // near the zenith, so that the 5 satellites without g1 have a good geometry.
    let plan = [
        (System::Gps, 5, 300.0),
        (System::Gps, 0, 300.0),
        (System::Gps, 1, 300.0),
        (System::Gps, 2, 300.0),
        (System::Gps, 3, 300.0),
        (System::Gps, 4, 300.0),
    ];
    let mut sats = synthetic(&plan);
    with_model_atmosphere(&mut sats);
    add_error(&mut sats[0], 3000.0);
    sats.insert(0, low_blunder());
    sats
}

/// The trial position is zero once per RAIM call, and the engine writes the position at
/// convergence, before the validation, also for a trial that is not accepted. Records L,
/// g1, g2, g3, g4, g5, Y (see `chain_records`). Trial 0 (without L) starts at (0, 0, 0),
/// converges with the blunder of g1 and an rms above 100 m, is not accepted, and moves
/// the chain. Trial 1 (without g1) starts there, where L is below the mask from the first
/// iteration; its 5 good satellites give an rms of about 0: accepted. A chain that is
/// reset for each trial, or that moves only on an accepted trial, starts trial 1 at (0,
/// 0, 0), where L is used and breaks the trial.
#[test]
fn raim_chain_moves_with_every_converged_trial() {
    let sats = chain_records();
    assert_eq!(sats.len(), 7);
    let rr = receiver();
    // (p1) the first solve fails: at the antipode only L is above the horizon, so one
    // satellite is used.
    let first = raim_engine(false, antipode()).solve_records(epoch_time(), chain_records(), None);
    assert_eq!(first, Err(Error::TooFewSatellites { used: 1 }));
    // (p4) L is below the elevation mask at the receiver.
    let (_, _, el, _) = look(&rr, &sats[0].state.unwrap().position);
    assert!(el < MASK, "{el}");
    // (p2) the list of trial 1 (without g1) from (0, 0, 0) fails: L is used there (the
    // elevation at the origin is PI/2) and its blunder breaks the solve.
    let mut without_g1 = chain_records();
    without_g1.remove(1);
    assert_eq!(without_g1.len(), 6);
    let mut origin = [0.0; POSITION_STATES];
    let from_origin = Spp::estimate(&mut origin, MASK, epoch_time(), &without_g1, None);
    assert!(
        from_origin.is_err(),
        "{:?}",
        from_origin.map(|r| r.0.satellites)
    );
    // (p3) trial 0 (without L) from (0, 0, 0) converges with 5 or more used satellites
    // and an rms above 100 m; it is not accepted. Trial 1 (without g1) is the last
    // accepted trial: about 0 rms with 5 used satellites; each of the trials 2 to 6 fails
    // or has a larger rms (the later trials keep g1).
    let trials = raim_trials(chain_records());
    assert_eq!(trials.len(), 7);
    let (rms, used) = trials[0].unwrap();
    assert!(used >= RAIM_MIN_SATELLITES, "{used}");
    assert!(rms > RAIM_START_RMS, "{rms}");
    let (rms, used) = trials[1].unwrap();
    assert_eq!(used, 5);
    assert!(rms < ABOUT_ZERO_RMS, "{rms}");
    for (i, trial) in trials.iter().enumerate().skip(2) {
        if let Some((rms, _)) = trial {
            assert!(*rms > RAIM_START_RMS, "trial {i}: {rms}");
        }
    }
    // The position of trial 0 is the start of trial 1; L is below the mask there.
    let mut without_l = chain_records();
    without_l.remove(0);
    let mut chain = [0.0; POSITION_STATES];
    Spp::estimate(&mut chain, MASK, epoch_time(), &without_l, None).unwrap();
    let (_, _, el_chain, _) = look(&chain, &sats[0].state.unwrap().position);
    assert!(el_chain < MASK, "{el_chain}");
    let solution = raim_engine(true, antipode())
        .solve_records(epoch_time(), sats, None)
        .unwrap();
    assert_eq!(solution.raim_excluded, Some(gps(1)));
    assert_eq!(solution.satellites, 5);
    assert_at_receiver(&solution);
}

use crate::consts::RE_WGS84;

// ---- the receiver velocity ----
//
// The expected values come from a model of the range rate that the test writes from the
// RTKLIB-EX source: `e` is the unit vector from the receiver to the satellite, `vs` the
// satellite velocity minus the receiver velocity, `rate` the sum of the dot product of
// `vs` and `e` and the Earth rotation term, and the residual is zero when
// `-D * CLIGHT / freq = rate + receiver clock drift - CLIGHT * satellite clock drift`,
// with `D` the Doppler and `freq` the carrier frequency. The receiver velocity, its clock
// drift, the satellite velocities and the satellite clock drifts are inputs; the Doppler
// of each record is made from them. The engine must give the receiver values back.

use crate::consts::DFRQ1_GLO;

/// The receiver velocity of the velocity tests in ECEF (m/s): three non-zero values that
/// differ. It is large (a vehicle) so that the Earth rotation term of the satellite
/// position with the receiver velocity is above 10 times `VELOCITY_RULE_BOUND`.
const RECEIVER_VELOCITY: [f64; 3] = [12.5, -19.0, 4.5];

/// The receiver clock drift of the velocity tests (s/s).
const RECEIVER_DRIFT: f64 = 2.5e-9;

/// The bound of a velocity component and of the drift (m/s) in these tests. The model is
/// exact; the position of the solution differs from the receiver by about 1e-4 m at
/// most, which moves the line of sight by about 1e-11 rad.
const VELOCITY_RULE_BOUND: f64 = 1e-6;

/// The error that a record that must not be used gets in its Doppler (Hz): 1000 Hz is
/// about 190 m/s at the GPS L1 frequency.
const DOPPLER_BLUNDER_HZ: f64 = 1000.0;

/// The GLONASS channel of the velocity tests: not 0, so that the frequency differs from
/// `FREQ1_GLO`.
const GLONASS_TEST_CHANNEL: i32 = 5;

/// Each part of the Earth rotation term must be above this factor times
/// `VELOCITY_RULE_BOUND` for at least one record.
const EARTH_ROTATION_FACTOR: f64 = 10.0;

/// The offset (Hz) of the Doppler of a satellite with a zero velocity from its model Doppler
/// in T4: well above the default Doppler error, and below `DOPPLER_BLUNDER_HZ`.
const ZERO_VELOCITY_DOPPLER_OFFSET_HZ: f64 = 50.0;

/// The satellite number of the record below the mask (it differs from the plan numbers).
const BELOW_MASK_PRN: u8 = 20;

/// The blunder of the pseudorange of the records that RAIM must drop (m).
const PSEUDORANGE_BLUNDER: f64 = 2500.0;

/// The velocity of the satellite `k` of a test (m/s, ECEF): non-zero axes that differ.
fn satellite_velocity(k: usize) -> [f64; 3] {
    let k = k as f64;
    [2100.0 + 130.0 * k, -1450.0 + 210.0 * k, 900.0 - 170.0 * k]
}

/// The clock drift of the satellite `k` of a test (s/s): non-zero, differs from every
/// other satellite and from `RECEIVER_DRIFT`.
fn satellite_drift(k: usize) -> f64 {
    1.0e-11 * (k as f64 + 1.0)
}

/// The carrier frequency of a record of the tests (Hz), from the constants `FREQL1`,
/// `FREQ1_GLO` and `DFRQ1_GLO`: GPS L1 and GLONASS G1 with the channel.
fn test_frequency(sat: &SatData) -> f64 {
    match sat.satellite.system() {
        System::Glonass => FREQ1_GLO + DFRQ1_GLO * f64::from(sat.channel.unwrap()),
        _ => FREQL1,
    }
}

/// The Doppler of the model and the two parts of its Earth rotation term (m/s).
struct Model {
    doppler: f64,
    /// The Earth rotation term of the satellite velocity and the receiver position.
    velocity_part: f64,
    /// The Earth rotation term of the satellite position and the receiver velocity.
    position_part: f64,
}

/// The Doppler (Hz) of a receiver at `rr` with the velocity `vr` and the drift `drift`
/// (s/s) for the satellite state: the solution of the range rate residual for 0.
fn model_doppler(rr: &[f64; 3], state: &SatState, freq: f64, vr: &[f64; 3], drift: f64) -> Model {
    let (sp, sv) = (state.position.as_array(), &state.velocity);
    let d = [sp[0] - rr[0], sp[1] - rr[1], sp[2] - rr[2]];
    let r = norm(&d);
    let e = [d[0] / r, d[1] / r, d[2] / r];
    let vs = [sv[0] - vr[0], sv[1] - vr[1], sv[2] - vr[2]];
    let velocity_part = OMGE / CLIGHT * (sv[1] * rr[0] - sv[0] * rr[1]);
    let position_part = OMGE / CLIGHT * (sp[1] * vr[0] - sp[0] * vr[1]);
    let rate = vs[0] * e[0] + vs[1] * e[1] + vs[2] * e[2] + velocity_part + position_part;
    let doppler = -(rate + drift * CLIGHT - CLIGHT * state.clock_drift) * freq / CLIGHT;
    Model {
        doppler,
        velocity_part,
        position_part,
    }
}

/// The model Doppler of a record at the receiver of the tests with the known velocity.
fn known_doppler(sat: &SatData) -> Model {
    model_doppler(
        &receiver(),
        sat.state.as_ref().unwrap(),
        test_frequency(sat),
        &RECEIVER_VELOCITY,
        RECEIVER_DRIFT,
    )
}

/// The records of a plan with the velocities and drifts of the satellites, the GLONASS
/// channel, pseudoranges with the model atmosphere (so the position is the receiver) and
/// the Doppler of the model.
fn velocity_sats(plan: &[(System, usize, f64)]) -> Vec<SatData> {
    let mut sats = synthetic(plan);
    for (k, sat) in sats.iter_mut().enumerate() {
        let state = sat.state.as_mut().unwrap();
        state.velocity = satellite_velocity(k);
        state.clock_drift = satellite_drift(k);
        if sat.satellite.system() == System::Glonass {
            sat.channel = Some(GLONASS_TEST_CHANNEL);
        }
    }
    with_model_atmosphere(&mut sats);
    for sat in &mut sats {
        sat.doppler = Some(known_doppler(sat).doppler);
    }
    sats
}

const GPS_PLAN_6: [(System, usize, f64); 6] = RAIM_PLAN;

/// 6 GPS records and 1 GLONASS record (clock value 900 m).
const MIXED_PLAN_7: [(System, usize, f64); 7] = [
    (System::Gps, 0, 300.0),
    (System::Gps, 1, 300.0),
    (System::Gps, 2, 300.0),
    (System::Gps, 3, 300.0),
    (System::Gps, 4, 300.0),
    (System::Gps, 5, 300.0),
    (System::Glonass, 6, 900.0),
];

/// 8 GPS records.
const GPS_PLAN_8: [(System, usize, f64); 8] = [
    (System::Gps, 0, 300.0),
    (System::Gps, 1, 300.0),
    (System::Gps, 2, 300.0),
    (System::Gps, 3, 300.0),
    (System::Gps, 4, 300.0),
    (System::Gps, 5, 300.0),
    (System::Gps, 6, 300.0),
    (System::Gps, 7, 300.0),
];

/// 4 GPS records: the least number for a position.
const GPS_PLAN_4: [(System, usize, f64); 4] = [
    (System::Gps, 0, 300.0),
    (System::Gps, 1, 300.0),
    (System::Gps, 2, 300.0),
    (System::Gps, 3, 300.0),
];

fn solve_velocity_sats(sats: Vec<SatData>) -> Solution {
    Spp::new(SppOptions::default())
        .solve_records(epoch_time(), sats, None)
        .unwrap()
}

/// The velocity of the solution is the known receiver velocity and drift.
fn assert_known_velocity(solution: &Solution) {
    let velocity = solution.velocity.expect("a velocity");
    for (axis, (got, want)) in velocity.ecef.iter().zip(&RECEIVER_VELOCITY).enumerate() {
        let error = got - want;
        assert!(error.abs() <= VELOCITY_RULE_BOUND, "axis {axis}: {error}");
    }
    let drift = velocity.clock_drift.expect("a clock drift");
    let drift_error = (drift - RECEIVER_DRIFT) * CLIGHT;
    assert!(
        drift_error.abs() <= VELOCITY_RULE_BOUND,
        "drift: {drift_error}"
    );
}

/// T1: the Dopplers of the model give back the velocity and the drift. 6 GPS records and
/// 1 GLONASS record with the channel 5.
#[test]
fn t1_the_velocity_and_the_drift_come_back_from_the_model_dopplers() {
    let sats = velocity_sats(&MIXED_PLAN_7);
    assert_eq!(sats.len(), MIXED_PLAN_7.len());
    // Premises: the velocity axes are non-zero and differ; the satellite drifts are
    // non-zero and differ from each other and from the receiver drift.
    let mut drifts = Vec::new();
    for sat in &sats {
        let state = sat.state.as_ref().unwrap();
        let v = state.velocity;
        assert!(v.iter().all(|axis| *axis != 0.0));
        assert!(v[0] != v[1] && v[1] != v[2] && v[0] != v[2]);
        assert!(state.clock_drift != 0.0 && state.clock_drift != RECEIVER_DRIFT);
        drifts.push(state.clock_drift);
    }
    for (i, a) in drifts.iter().enumerate() {
        assert!(drifts.iter().skip(i + 1).all(|b| a != b));
    }
    // Premise: the GLONASS record has a channel other than 0 and its frequency is not
    // the base frequency.
    let glonass = sats.last().unwrap();
    assert_eq!(glonass.satellite.system(), System::Glonass);
    assert_eq!(glonass.channel, Some(GLONASS_TEST_CHANNEL));
    assert!(test_frequency(glonass) != FREQ1_GLO);
    // Premise: both parts of the Earth rotation term are above 10 times the bound for at
    // least one record, so a missing part is seen.
    let parts: Vec<Model> = sats.iter().map(known_doppler).collect();
    assert_eq!(parts.len(), sats.len());
    let wide = EARTH_ROTATION_FACTOR * VELOCITY_RULE_BOUND;
    assert!(parts.iter().any(|m| m.velocity_part.abs() > wide));
    assert!(parts.iter().any(|m| m.position_part.abs() > wide));
    let solution = solve_velocity_sats(sats);
    assert_eq!(solution.satellites, MIXED_PLAN_7.len());
    assert_at_receiver(&solution);
    assert_known_velocity(&solution);
}

/// T2: a used record with Doppler `None` and one with `Some(0.0)` are not used (a missing
/// Doppler is 0 in RTKLIB-EX).
#[test]
fn t2_a_missing_doppler_and_a_zero_doppler_are_not_used() {
    let mut sats = velocity_sats(&MIXED_PLAN_7);
    // Premise: the model Doppler of both records is far from 0.
    let (none_model, zero_model) = (known_doppler(&sats[1]), known_doppler(&sats[3]));
    assert!(none_model.doppler.abs() > DOPPLER_BLUNDER_HZ);
    assert!(zero_model.doppler.abs() > DOPPLER_BLUNDER_HZ);
    sats[1].doppler = None;
    sats[3].doppler = Some(0.0);
    let solution = solve_velocity_sats(sats);
    // Premise: the position uses both records.
    assert_eq!(solution.satellites, MIXED_PLAN_7.len());
    assert_known_velocity(&solution);
}

/// A GPS record below the elevation mask of the receiver (the point opposite to it on the
/// Earth) with a state, a pseudorange and the known Doppler; `k` is the index in the list.
fn below_the_mask_record(k: usize) -> SatData {
    let rr = receiver();
    let rs = satellite_above(-35.0, -41.0);
    let (r, _, el, _) = look(&rr, &rs);
    assert!(el < MASK);
    let mut state = healthy_state(rs);
    state.velocity = satellite_velocity(k);
    state.clock_drift = satellite_drift(k);
    let mut low = sat_in(System::Gps, BELOW_MASK_PRN, Some(state), Some(r + 300.0));
    low.doppler = Some(known_doppler(&low).doppler);
    low
}

/// T3: a record that the position does not use (below the mask) with a Doppler 1000 Hz
/// off is not used.
#[test]
fn t3_a_record_that_the_position_does_not_use_is_not_used() {
    let mut sats = velocity_sats(&GPS_PLAN_6);
    let mut low = below_the_mask_record(sats.len());
    low.doppler = Some(known_doppler(&low).doppler + DOPPLER_BLUNDER_HZ);
    // Premise: it has a state, a pseudorange and a Doppler.
    assert!(low.state.is_some() && low.observation.is_some() && low.doppler.is_some());
    sats.push(low);
    let solution = solve_velocity_sats(sats);
    // Premise: the position leaves it out.
    assert_eq!(solution.satellites, GPS_PLAN_6.len());
    assert_known_velocity(&solution);
}

/// T4: a used record whose satellite velocity is 0 is not used.
#[test]
fn t4_a_satellite_with_zero_velocity_is_not_used() {
    let mut sats = velocity_sats(&MIXED_PLAN_7);
    let state = sats[2].state.as_mut().unwrap();
    state.velocity = [0.0; 3];
    // Premise: its Doppler differs by more than the Doppler error of one measurement from
    // the model Doppler of the zero velocity.
    let at_zero = known_doppler(&sats[2]).doppler;
    let wrong = at_zero + ZERO_VELOCITY_DOPPLER_OFFSET_HZ;
    sats[2].doppler = Some(wrong);
    assert!((wrong - at_zero).abs() > SppOptions::default().doppler_error);
    let solution = solve_velocity_sats(sats);
    assert_eq!(solution.satellites, MIXED_PLAN_7.len());
    assert_known_velocity(&solution);
}

/// T5: 4 records with Dopplers give a velocity; with one Doppler `None` there are 3 rows
/// and no velocity, while the position is valid. The `None` follows the rule of rtklib2 for
/// known difference D5 (see the documentation of `Solution::velocity`).
#[test]
fn t5_fewer_than_four_rows_give_no_velocity() {
    let sats = velocity_sats(&GPS_PLAN_4);
    assert_eq!(sats.len(), GPS_PLAN_4.len());
    assert!(sats.iter().all(|sat| sat.doppler.is_some()));
    let solution = solve_velocity_sats(sats);
    assert_eq!(solution.satellites, GPS_PLAN_4.len());
    assert_known_velocity(&solution);
    let mut sats = velocity_sats(&GPS_PLAN_4);
    sats[1].doppler = None;
    let solution = solve_velocity_sats(sats);
    assert_eq!(solution.satellites, GPS_PLAN_4.len());
    assert_at_receiver(&solution);
    assert_eq!(solution.velocity, None);
    assert_eq!(solution.velocity_enu(), None);
    assert_eq!(solution.velocity_enu_deviations(), None);
}

/// An epoch without any Doppler gives a valid position and no velocity.
/// Expected values follow the rule of rtklib2 for known difference D5 (see the documentation
/// of `Solution::velocity`).
#[test]
fn an_epoch_without_dopplers_has_no_velocity() {
    let mut sats = velocity_sats(&GPS_PLAN_6);
    assert_eq!(sats.len(), GPS_PLAN_6.len());
    for sat in &mut sats {
        sat.doppler = None;
    }
    let solution = solve_velocity_sats(sats);
    assert_eq!(solution.satellites, GPS_PLAN_6.len());
    assert_eq!(solution.velocity, None);
}

/// The records of T6: 6 GPS records, the record 2 (not first, not last) has a blunder in
/// the pseudorange and a Doppler 1000 Hz off.
fn t6_sats() -> Vec<SatData> {
    let mut sats = velocity_sats(&GPS_PLAN_6);
    add_error(&mut sats[2], PSEUDORANGE_BLUNDER);
    let model = known_doppler(&sats[2]).doppler;
    sats[2].doppler = Some(model + DOPPLER_BLUNDER_HZ);
    sats
}

/// T6 (RAIM): the velocity of a kept trial uses the used records of that trial, mapped
/// back to the list. The record of the blunder stands in the middle of the list, so a
/// record after it moves by one place in the trial.
#[test]
fn t6_the_velocity_after_raim_uses_the_records_of_the_kept_trial() {
    let sats = t6_sats();
    let k = 2;
    assert!(0 < k && k < sats.len() - 1);
    // Premise: the first solve fails.
    assert_first_solve_fails(t6_sats());
    let solution = raim_engine(true, antipode())
        .solve_records(epoch_time(), sats, None)
        .unwrap();
    // Premise: RAIM leaves out the record k.
    assert_eq!(solution.raim_excluded, Some(t6_sats()[k].satellite));
    assert_eq!(solution.satellites, GPS_PLAN_6.len() - 1);
    assert_at_receiver(&solution);
    assert_known_velocity(&solution);
}

/// The records of T7: 5 good records, one record B with a blunder in the pseudorange
/// (index 2) and a pair of one satellite side by side (index 4 and 5); the Dopplers of
/// the pair and of B are 1000 Hz off.
fn t7_sats() -> Vec<SatData> {
    let mut sats = velocity_sats(&GPS_PLAN_8);
    add_error(&mut sats[2], PSEUDORANGE_BLUNDER);
    sats[5].satellite = sats[4].satellite;
    for index in [2, 4, 5] {
        let model = known_doppler(&sats[index]).doppler;
        sats[index].doppler = Some(model + DOPPLER_BLUNDER_HZ);
    }
    sats
}

/// T7 (K13): the kept trial has the pair side by side. C reads the slot of the second
/// record of the pair, which the residual pass never writes; this port uses only the used
/// records, and the pair is not used. Expected values follow the rule of rtklib2 for
/// known difference K13 (see the module documentation of `spp`).
#[test]
fn t7_a_pair_in_the_kept_trial_is_not_used_for_the_velocity() {
    let sats = t7_sats();
    // Premises: the pair stands side by side and B is another satellite.
    assert_eq!(sats.len(), GPS_PLAN_8.len());
    assert_eq!(sats[4].satellite, sats[5].satellite);
    assert!(sats[2].satellite != sats[4].satellite);
    // Premise: the first solve fails.
    assert_first_solve_fails(t7_sats());
    let solution = raim_engine(true, antipode())
        .solve_records(epoch_time(), sats, None)
        .unwrap();
    // Premises: the kept trial drops B, not a record of the pair; it has 5 satellites.
    assert_eq!(solution.raim_excluded, Some(t7_sats()[2].satellite));
    // The pair (2 records) and B are not used.
    assert_eq!(solution.satellites, GPS_PLAN_8.len() - 3);
    assert_at_receiver(&solution);
    assert_known_velocity(&solution);
}

/// T8: a Doppler that is not finite in a used record gives no velocity and no panic, and
/// the position is valid (the iteration does not converge). The same Doppler in a record
/// that the velocity does not use (below the mask) changes nothing. The `None` follows
/// the rule of rtklib2 for known difference D5 (see the documentation of
/// `Solution::velocity`).
#[test]
fn t8_a_doppler_that_is_not_finite_gives_no_velocity() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut sats = velocity_sats(&MIXED_PLAN_7);
        sats[3].doppler = Some(bad);
        let solution = solve_velocity_sats(sats);
        assert_eq!(solution.satellites, MIXED_PLAN_7.len());
        assert_at_receiver(&solution);
        assert_eq!(solution.velocity, None, "{bad}");
        // The same value in a record below the mask: the velocity does not use it.
        let mut sats = velocity_sats(&GPS_PLAN_6);
        let mut low = below_the_mask_record(sats.len());
        low.doppler = Some(bad);
        sats.push(low);
        let solution = solve_velocity_sats(sats);
        // Premise: the position leaves the record out.
        assert_eq!(solution.satellites, GPS_PLAN_6.len(), "{bad}");
        assert_known_velocity(&solution);
    }
}

/// At latitude 0 and longitude 0 the local axes are east = y, north = z, up = x. The
/// velocity `[1, 2, 3]` in ECEF is east 2, north 3, up 1. With the covariance xx = 9, yy
/// = 4, zz = 1, xy = 0.5, yz = 0.25, zx = 0.125 the values are as those of
/// `enu_deviations_follow_outpos`: up 3, east 2, north 1 and the signed roots of the
/// north-east (zy), up-east (xy) and up-north (xz) terms.
#[test]
fn velocity_enu_and_its_deviations_follow_outpos() {
    let position = [crate::consts::RE_WGS84, 0.0, 0.0];
    let mut solution = solution_with(position, [[0.0; 3]; 3]);
    assert_eq!(solution.velocity_enu(), None);
    assert_eq!(solution.velocity_enu_deviations(), None);
    solution.velocity = Some(Velocity {
        ecef: [1.0, 2.0, 3.0],
        covariance: [[9.0, 0.5, 0.125], [0.5, 4.0, 0.25], [0.125, 0.25, 1.0]],
        clock_drift: None,
    });
    assert_eq!(solution.velocity_enu(), Some([2.0, 3.0, 1.0]));
    let d = solution.velocity_enu_deviations().unwrap();
    assert_eq!((d.north, d.east, d.up), (1.0, 2.0, 3.0));
    assert_eq!(d.north_east, 0.25f64.sqrt());
    assert_eq!(d.east_up, 0.5f64.sqrt());
    assert_eq!(d.up_north, 0.125f64.sqrt());
    // The position deviations of the same solution are those of the position covariance.
    assert_eq!(solution.enu_deviations().north, 0.0);
}

// Tests of the data for the RTK engine: the look angles, the used flags and the residuals
// of the records.

fn near(angles: Option<(f64, f64)>, want: (f64, f64)) {
    let (az, el) = angles.expect("look angles");
    let turn = (az - want.0).rem_euclid(2.0 * PI);
    assert!(
        turn.min(2.0 * PI - turn) < 1e-4 && (el - want.1).abs() < 1e-4,
        "{az} {el}"
    );
}

/// The start is the given position, the result is the one of `solve`, and a record
/// without a state has no angles. For the epoch without records the time is `epoch.time`,
/// the rule of rtklib2 for known difference D15 (see the documentation of
/// `SppForRtk::time`).
#[test]
fn solve_for_rtk_gives_the_result_of_solve() {
    let nav = Navigation::new(Vec::new(), None);
    let record = SatObs {
        satellite: gps(5),
        signals: Vec::new(),
    };
    let epoch = ObsEpoch {
        time: epoch_time(),
        satellites: vec![record],
        code_selection: None,
    };
    let mut spp = Spp::new(SppOptions::default());
    let out = spp.solve_for_rtk(receiver(), &epoch, &nav);
    assert_eq!(spp.position, receiver());
    assert_eq!(out.result, Err(Error::TooFewSatellites { used: 0 }));
    assert_eq!(
        out.result,
        raim_engine(false, receiver()).solve(&epoch, &nav)
    );
    assert!(out.estimate.is_none());
    assert_eq!(out.time, epoch_time());
    assert_eq!(out.records.len(), 1);
    assert!(out.records[0].azel.is_none() && !out.records[0].used);
    let empty = ObsEpoch {
        satellites: Vec::new(),
        ..epoch
    };
    let out = spp.solve_for_rtk(receiver(), &empty, &nav);
    assert_eq!(out.result, Err(Error::NoObservations));
    assert!(out.records.is_empty());
    assert_eq!(out.time, epoch_time());
}

/// Records below the mask have angles and are not used; an unhealthy record and a record
/// without a state have none. The residual of an unused record is 0.
#[test]
fn angles_are_set_for_every_record_that_reaches_satazel() {
    let mut sats = synthetic(&RAIM_PLAN);
    // a satellite above the horizon but below the mask
    let low_rs = satellite_above(35.0, -139.0);
    sats.push(sat_in(
        System::Gps,
        7,
        Some(healthy_state(low_rs)),
        Some(2.1e7),
    ));
    let mut unhealthy = healthy_state(satellite_above(45.0, 150.0));
    unhealthy.health = 1;
    sats.push(sat_in(System::Gps, 8, Some(unhealthy), Some(2.1e7)));
    sats.push(sat_in(System::Gps, 9, None, Some(2.1e7)));
    let rs: Vec<_> = sats.iter().map(|s| s.state.map(|s| s.position)).collect();
    let out = raim_engine(false, receiver()).solve_detail(epoch_time(), sats, None);
    assert_eq!(out.result.map(|s| s.satellites), Ok(6));
    for (i, record) in out.records.iter().enumerate() {
        if i <= 6 {
            let want = look(&receiver(), &rs[i].unwrap());
            near(record.azel, (want.1, want.2));
            // only the record 6 is above the horizon and below the mask
            assert_eq!(record.azel.unwrap().1 < MASK, i == 6);
        } else {
            assert!(record.azel.is_none());
        }
        assert_eq!(record.used, i < 6);
        assert_eq!(record.residual != 0.0, i < 6, "{i}");
    }
}

/// A converged estimate whose GDOP test fails: the estimate is written before the
/// validation, so the position, clock and time are the converged ones, and the start
/// of the next epoch is that position.
#[test]
fn a_failed_geometry_still_gives_the_converged_estimate() {
    let rr = receiver();
    let close: Vec<SatData> = [(35.0, 139.0), (36.0, 140.0), (35.5, 139.8), (34.5, 138.4)]
        .iter()
        .zip(1..)
        .map(|(&(lat, lon), prn)| {
            let rs = satellite_above(lat, lon);
            sat_in(
                System::Gps,
                prn,
                Some(healthy_state(rs)),
                Some(look(&rr, &rs).0),
            )
        })
        .collect();
    let mut spp = Spp::new(SppOptions::default());
    let out = spp.solve_detail(epoch_time(), close, None);
    assert!(matches!(out.result, Err(Error::BadGeometry { .. })));
    let estimate = out.estimate.unwrap();
    assert_eq!(estimate.position.into_array(), spp.position);
    assert_eq!(
        (estimate.satellites, estimate.status),
        (4, SolutionStatus::Single)
    );
    assert_eq!(out.time, estimate.time);
    assert_eq!(out.time, epoch_time() + (-estimate.clock_bias));
    assert!(out.records.iter().all(|r| r.used && r.azel.is_some()));
}

/// After a kept RAIM trial the records have the angles and the use of the trial, and the
/// dropped record has the angles of the first estimate, which fails at the start (the
/// antipode, where the record has another elevation) and is not used. The estimate is the
/// one of the trial.
#[test]
fn a_kept_raim_trial_gives_its_records_and_the_dropped_record_keeps_its_angles() {
    let mut sats = synthetic(&RAIM_PLAN);
    with_model_atmosphere(&mut sats);
    add_error(&mut sats[2], 3000.0);
    let rs: Vec<_> = sats.iter().map(|s| s.state.unwrap().position).collect();
    let mut spp = raim_engine(true, antipode());
    let out = spp.solve_detail(epoch_time(), sats, None);
    let solution = out.result.unwrap();
    assert_eq!(solution.raim_excluded, Some(gps(3)));
    let estimate = out.estimate.unwrap();
    assert_eq!(estimate.position, solution.position);
    for (i, (record, rs)) in out.records.iter().zip(&rs).enumerate() {
        let at = if i == 2 { antipode() } else { receiver() };
        let want = look(&at, rs);
        near(record.azel, (want.1, want.2));
        assert_eq!(record.used, i != 2);
    }
    assert!(out.records[2].azel.unwrap().1 < 0.0);
}

/// The records of the satellite 5 in the plan, a good D and a twin D' side by side, with
/// no RAIM: both are skipped by the residual pass and have no angles, are
/// not used and have the residual 0; the other four records are used.
#[test]
fn a_side_by_side_pair_is_not_reached() {
    let mut sats = pair_records();
    sats.swap(4, 5);
    let out = raim_engine(false, receiver()).solve_detail(epoch_time(), sats, None);
    assert_eq!(out.result.map(|s| s.satellites), Ok(4));
    for (i, record) in out.records.iter().enumerate() {
        assert_eq!(record.used, i < 4, "{i}");
        assert_eq!(record.azel.is_some(), i < 4, "{i}");
        assert_eq!(record.residual != 0.0, i < 4, "{i}");
    }
}

/// A kept RAIM trial that drops one record of the pair, in both orders (D' with the
/// blunder last, then first): the dropped record is not used and keeps the angles of the
/// first estimate, which is none because the pair is skipped there; the other record of
/// the pair is used and has its angles.
#[test]
fn a_kept_trial_drops_one_record_of_the_pair() {
    for blunder_first in [false, true] {
        let mut sats = pair_records();
        if blunder_first {
            sats.swap(4, 5);
        }
        let rs = sats[4].state.unwrap().position;
        let out = raim_engine(true, antipode()).solve_detail(epoch_time(), sats, None);
        let dropped = if blunder_first { 4 } else { 5 };
        assert_eq!(out.result.map(|s| s.raim_excluded), Ok(Some(gps(5))));
        for (i, record) in out.records.iter().enumerate() {
            assert_eq!(record.used, i != dropped, "{blunder_first} {i}");
            if i == dropped {
                assert!(record.azel.is_none() && record.residual == 0.0);
            } else if i >= 4 {
                let want = look(&receiver(), &rs);
                near(record.azel, (want.1, want.2));
            }
        }
    }
}

/// K13: the kept trial of `t7_sats` has the pair side by side. C copies the slot that the
/// residual pass never wrote; here both records of the pair give `None`, `false` and 0.0,
/// and the record B that the trial drops is not used. Expected values follow the rule of
/// rtklib2 for known difference K13 (see the module documentation of `spp`).
#[test]
fn k13_the_pair_in_the_kept_trial_has_no_data() {
    let out = raim_engine(true, antipode()).solve_detail(epoch_time(), t7_sats(), None);
    assert_eq!(
        out.result.map(|s| s.raim_excluded),
        Ok(Some(t7_sats()[2].satellite))
    );
    for (i, record) in out.records.iter().enumerate() {
        if i == 4 || i == 5 {
            assert!(
                record.azel.is_none() && !record.used && record.residual == 0.0,
                "{i}"
            );
        } else {
            assert_eq!(record.used, i != 2, "{i}");
            assert!(record.azel.is_some(), "{i}");
        }
    }
}

fn two_kept_records() -> Vec<SatData> {
    let mut sats = synthetic(&RAIM_PLAN);
    with_model_atmosphere(&mut sats);
    add_error(&mut sats[4], 4.0);
    sats
}

/// Two kept trials: with an error of 4 m on the record 4, the trials 1 and 2 are kept in
/// turn (a later trial with an rms not above the best replaces the earlier)
/// and then the trial 4 (about 0). The record 4, dropped by the last kept trial, keeps the
/// angles that the trial 2 gave it (near the receiver), not those of the first estimate (the
/// antipode, elevation below 0).
#[test]
fn the_record_of_the_last_kept_trial_keeps_the_angles_of_the_earlier_one() {
    let sats = two_kept_records();
    let rs = sats[4].state.unwrap().position;
    // Premise: the trial 0 fails; the trials 1 and 2 are kept (rms below 100 m, the second
    // not above the first) and the trial 4 (about 0) is the last one that is kept.
    let trials = raim_trials(two_kept_records());
    assert!(trials[0].is_none());
    let (first, second) = (trials[1].unwrap().0, trials[2].unwrap().0);
    assert!(
        second <= first && first < RAIM_START_RMS,
        "{first} {second}"
    );
    assert!(trials[3].unwrap().0 > second && trials[4].unwrap().0 < second);
    let out = raim_engine(true, antipode()).solve_detail(epoch_time(), sats, None);
    assert_eq!(out.result.map(|s| s.raim_excluded), Ok(Some(gps(5))));
    near(out.records[4].azel, {
        let want = look(&receiver(), &rs);
        (want.1, want.2)
    });
    assert!(!out.records[4].used);
    assert!(look(&antipode(), &rs).2 < 0.0);
}

/// 24 made-up GPS orbits, an epoch with their exact ranges and the receiver position, where
/// the most satellites are above 20 degrees.
fn orbit_scene() -> (Navigation, ObsEpoch, [f64; 3]) {
    let orbit = |k: u8| {
        let angle = f64::from(k);
        Ephemeris {
            satellite: gps(k + 1),
            iode: 1,
            iodc: 0,
            sva: 0,
            svh: 0,
            week: 1316,
            code: 0,
            flag: 0,
            toe: epoch_time(),
            toc: epoch_time(),
            ttr: epoch_time(),
            a: 26_560_000.0,
            e: 0.01,
            i0: 0.9,
            omg0: angle * 0.63,
            omg: 0.6,
            m0: angle * 1.3,
            deln: 0.0,
            omgd: 0.0,
            idot: 0.0,
            crc: 0.0,
            crs: 0.0,
            cuc: 0.0,
            cus: 0.0,
            cic: 0.0,
            cis: 0.0,
            toes: 518_400.0,
            fit: 0.0,
            f0: 0.0,
            f1: 0.0,
            f2: 0.0,
            group_delay: GroupDelay::Tgd(0.0),
        }
    };
    let nav = Navigation::new((0..24).map(orbit).collect(), None);
    let positions: Vec<EcefPosition> = (0..24)
        .map(|k| {
            nav.satellite_state(gps(k + 1), epoch_time(), 2.2e7)
                .unwrap()
                .position
        })
        .collect();
    let visible = |rr: &[f64; 3]| {
        let rr = EcefPosition::from_raw(*rr);
        let pos = ecef_to_geodetic(&rr);
        let above = |rs: &&EcefPosition| {
            geometric_distance(rs, &rr)
                .is_some_and(|(_, e)| azimuth_elevation(&pos, &e).1 > 20f64.to_radians())
        };
        positions.iter().filter(above).count()
    };
    let grid = (-8..=8).flat_map(|i| (-17..=17).map(move |j| (f64::from(i), f64::from(j))));
    let rr = grid
        .map(|(i, j)| {
            geodetic_to_ecef(&Geodetic::from_raw([
                (i * 10.0f64).to_radians(),
                (j * 10.0f64).to_radians(),
                50.0,
            ]))
            .into_array()
        })
        .max_by_key(visible)
        .unwrap();
    assert!(visible(&rr) >= 6, "{}", visible(&rr));
    let satellites = (0..24u8)
        .map(|k| {
            let pr = geometric_distance(&positions[usize::from(k)], &EcefPosition::from_raw(rr))
                .unwrap()
                .0;
            SatObs {
                satellite: gps(k + 1),
                signals: vec![SignalObs {
                    source_slot: None,
                    code: Code::L1C,
                    pseudorange: Some(pr),
                    phase: None,
                    doppler: None,
                    snr: None,
                    lli: 0,
                    ..SignalObs::new(Code::L1C)
                }],
            }
        })
        .collect();
    let epoch = ObsEpoch {
        time: epoch_time(),
        satellites,
        code_selection: None,
    };
    (nav, epoch, rr)
}

/// An epoch whose estimate converges: `solve_for_rtk` gives the result of `Spp::solve` on
/// an engine in the same start state, and the estimate and the records are set. 24 GPS
/// records with made-up orbits; the receiver is the grid point that sees most of them.
#[test]
fn solve_for_rtk_gives_the_result_of_solve_when_the_estimate_converges() {
    let (nav, epoch, rr) = orbit_scene();
    let solved = raim_engine(false, rr).solve(&epoch, &nav).unwrap();
    let out = raim_engine(false, [0.0; 3]).solve_for_rtk(rr, &epoch, &nav);
    assert_eq!(out.result.as_ref(), Ok(&solved));
    assert_eq!(
        out.estimate.as_ref().map(|e| e.position),
        Some(solved.position)
    );
    assert_eq!(out.records.len(), 24);
    assert_eq!(
        out.records.iter().filter(|r| r.used).count(),
        solved.satellites
    );
    assert!(
        out.records
            .iter()
            .filter(|r| r.used)
            .all(|r| r.azel.is_some() && r.residual != 0.0)
    );
}

// ---- weight options ----

/// The 32-bit value of 44.1, as a 64-bit number.
const SNR_44_1_AS_32_BIT: f64 = 44.099998474121094;

/// Options with the signal strength term on: `snr_error` 0.003 m, `snr_max` 52 dB-Hz.
fn snr_options() -> SppOptions {
    SppOptions {
        snr_error: 0.003,
        ..SppOptions::default()
    }
}

/// The formula of the variance with the signal strength term for GPS: the constant part,
/// the elevation part over `sin(el)`, the term `0.003^2 * 10^(0.1*(52 - snr))`, times the
/// error ratio 300 squared. `snr` is at most 52.
fn snr_formula(elevation: f64, snr: f64) -> f64 {
    let base = 0.003 * 0.003;
    let mut sum = base + base / elevation.sin();
    sum += base * 10f64.powf(0.1 * (52.0 - snr));
    sum * 90000.0
}

/// An epoch with one GPS satellite that has a pseudorange and the given signal strength.
fn one_signal_epoch(snr: Option<f64>) -> ObsEpoch {
    ObsEpoch {
        time: epoch_time(),
        satellites: vec![SatObs {
            satellite: Satellite::new(System::Gps, 3).unwrap(),
            signals: vec![SignalObs {
                code: Code::L1C,
                source_slot: None,
                pseudorange: Some(2.1e7),
                phase: None,
                doppler: None,
                snr,
                lli: 0,
                ..SignalObs::new(Code::L1C)
            }],
        }],
        code_selection: None,
    }
}

/// The signal strength enters as a 32-bit value: a record of 44.1 dB-Hz is 44.099998...
/// and the variance of that value differs from the one of 44.1.
#[test]
fn the_signal_strength_enters_as_a_32_bit_value() {
    let nav = Navigation::new(Vec::new(), None);
    let spp = Spp::new(snr_options());
    let sats = spp.records(&one_signal_epoch(Some(44.1)), &nav);
    assert_eq!(
        f64::from(sats[0].snr).to_bits(),
        SNR_44_1_AS_32_BIT.to_bits()
    );
    let el = 30f64.to_radians();
    let expected = snr_formula(el, SNR_44_1_AS_32_BIT);
    assert_ne!(expected.to_bits(), snr_formula(el, 44.1).to_bits());
    let got = pseudorange_variance(&snr_options(), el, System::Gps, sats[0].snr, 0.0);
    assert_eq!(got.to_bits(), expected.to_bits());
}

/// A record without a signal strength counts as 0 dB-Hz: the largest term.
#[test]
fn a_record_without_signal_strength_counts_as_zero() {
    let nav = Navigation::new(Vec::new(), None);
    let spp = Spp::new(snr_options());
    let sats = spp.records(&one_signal_epoch(None), &nav);
    assert_eq!(sats[0].snr, 0.0);
    let el = 30f64.to_radians();
    let got = pseudorange_variance(&snr_options(), el, System::Gps, sats[0].snr, 0.0);
    assert_eq!(got.to_bits(), snr_formula(el, 0.0).to_bits());
}

/// The row of a record uses its signal strength.
#[test]
fn a_row_uses_the_signal_strength_of_its_record() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let (_, _, el, _) = look(&rr, &rs);
    let mut x = [0.0; NX];
    x[..3].copy_from_slice(&rr);
    let mut sat = sat_data(3, Some(healthy_state(rs)), Some(2.1e7));
    sat.snr = 40.0;
    let options = snr_options();
    let rows = rescode_with_looks(0, &[sat], &x, epoch_time(), None, &options, &mut []).0;
    let expected = 5.76 + 0.09 + pseudorange_variance(&options, el, System::Gps, 40.0, 0.0);
    assert_eq!(rows[0].var, expected);
    assert_ne!(rows[0].var, 5.76 + 0.09 + default_variance(el, System::Gps));
}

/// `snr_error` 0, below 0 or not a number: there is no signal strength term.
#[test]
fn the_signal_strength_term_needs_an_error_above_zero() {
    let el = 30f64.to_radians();
    for snr_error in [0.0, -0.003, f64::NAN] {
        let options = SppOptions {
            snr_error,
            ..SppOptions::default()
        };
        let got = pseudorange_variance(&options, el, System::Gps, 20.0, 0.0);
        assert_eq!(
            got.to_bits(),
            default_variance(el, System::Gps).to_bits(),
            "{snr_error}"
        );
    }
}

/// The default options give the variance of the constant terms 0.003 m, 0.003 m and the
/// ratio 300, without the signal strength; `snr_max` is 52 dB-Hz.
#[test]
fn the_default_weight_is_the_one_of_the_constant_terms() {
    let options = SppOptions::default();
    assert_eq!(options.phase_error, 0.003);
    assert_eq!(options.phase_error_elevation, 0.003);
    assert_eq!(options.error_ratio, 300.0);
    assert_eq!(options.snr_max, 52.0);
    assert_eq!(options.snr_error, 0.0);
    let el = 30f64.to_radians();
    let base: f64 = 0.003 * 0.003;
    let expected = (base + base / el.sin()) * 90000.0;
    assert_eq!(
        pseudorange_variance(&options, el, System::Gps, 40.0, 0.0).to_bits(),
        expected.to_bits()
    );
}

/// The terms and the ratio come from the options. At 30 degrees, with the constant term
/// 0.005 m, the elevation term 0.002 m and the ratio 100: (25e-6 + 4e-6/0.5) * 1e4 = 0.33.
#[test]
fn the_error_terms_come_from_the_options() {
    let options = SppOptions {
        phase_error: 0.005,
        phase_error_elevation: 0.002,
        error_ratio: 100.0,
        ..SppOptions::default()
    };
    let v = pseudorange_variance(&options, 30f64.to_radians(), System::Gps, 0.0, 0.0);
    assert!((v - 0.33).abs() < 1e-9, "{v}");
}

/// A term that is not finite gives an error, not a value; an engine with the default
/// options solves the same records.
#[test]
fn an_error_term_that_is_not_finite_gives_an_error() {
    let plan = [
        (System::Gps, 0, 0.0),
        (System::Gps, 1, 0.0),
        (System::Gps, 3, 0.0),
        (System::Gps, 4, 0.0),
    ];
    let options = SppOptions {
        phase_error: f64::NAN,
        ..SppOptions::default()
    };
    let result = Spp::new(options).solve_records(epoch_time(), synthetic(&plan), None);
    assert!(result.is_err(), "{result:?}");
    assert!(solve_plan(&plan).is_ok());
}

// ---- receiver error term ----

/// The 32-bit value of 40.96, as a 64-bit number: the deviation that the RINEX digit 7
/// gives.
const STD_40_96_AS_32_BIT: f64 = 40.959999084472656;

/// Options with the receiver error term on with the factor 2.
fn receiver_error_options() -> SppOptions {
    SppOptions {
        receiver_error: 2.0,
        ..SppOptions::default()
    }
}

/// The deviation of a record enters as a 32-bit value; a record without one counts as 0.
#[test]
fn the_deviation_enters_as_a_32_bit_value() {
    let nav = Navigation::new(Vec::new(), None);
    let spp = Spp::new(receiver_error_options());
    let mut epoch = one_signal_epoch(None);
    let sats = spp.records(&epoch, &nav);
    assert_eq!(sats[0].pseudorange_std, 0.0);
    epoch.satellites[0].signals[0].pseudorange_std = Some(40.96);
    let sats = spp.records(&epoch, &nav);
    assert_eq!(
        f64::from(sats[0].pseudorange_std).to_bits(),
        STD_40_96_AS_32_BIT.to_bits()
    );
}

/// The term `(factor * std)^2` is added after the error ratio, so the ratio does not scale
/// it, and before the square of the factor of the system (1.5 for GLONASS).
#[test]
fn the_receiver_error_term_follows_the_ratio() {
    let options = receiver_error_options();
    let el = 30f64.to_radians();
    for (system, factor) in [(System::Gps, 1.0), (System::Glonass, 1.5)] {
        let base: f64 = 0.003 * 0.003;
        let term = (2.0 * STD_40_96_AS_32_BIT).powi(2);
        let expected = factor * factor * ((base + base / el.sin()) * 90000.0 + term);
        let got = pseudorange_variance(&options, el, system, 0.0, 40.96);
        assert_eq!(got.to_bits(), expected.to_bits(), "{system:?}");
    }
}

/// A factor of 0, below 0 or not a number, or a record without a deviation, gives no term.
#[test]
fn the_receiver_error_term_needs_a_factor_and_a_deviation() {
    let el = 30f64.to_radians();
    let plain = default_variance(el, System::Gps);
    for (receiver_error, std) in [(0.0, 40.96), (-1.0, 40.96), (f64::NAN, 40.96), (1.0, 0.0)] {
        let options = SppOptions {
            receiver_error,
            ..SppOptions::default()
        };
        let got = pseudorange_variance(&options, el, System::Gps, 0.0, std);
        assert_eq!(got.to_bits(), plain.to_bits(), "{receiver_error} {std}");
    }
}

// ---- SNR mask and satellite lists ----

/// Levels (dB-Hz) of the first frequency index, unlike each other so that the elevation
/// step and the interpolation show.
const MASK_ROW: [f64; 9] = [10.0, 22.0, 30.0, 44.0, 50.0, 61.0, 70.0, 83.0, 90.0];

/// A mask with `MASK_ROW` for the first index and the same level for each other index.
fn test_mask() -> SnrMask {
    SnrMask::try_new([MASK_ROW, [21.0; 9], [31.0; 9], [41.0; 9]]).unwrap()
}

/// The level of an elevation: below 5 degrees the first one, from 85 degrees the last one,
/// linear between the levels at 5, 15, ... 85 degrees. At 10 degrees the level is half
/// way from 10 to 22, at 80 degrees half way from 83 to 90.
#[test]
fn the_mask_level_follows_the_elevation() {
    let mask = test_mask();
    for (degrees, level) in [
        (0.0, 10.0),
        (5.0, 10.0),
        (10.0, 16.0),
        (45.0, 50.0),
        (80.0, 86.5),
        (85.0, 90.0),
        (90.0, 90.0),
    ] {
        let el = f64::to_radians(degrees);
        assert!(mask.rejects(0, el, level - 1e-6), "{degrees}");
        assert!(!mask.rejects(0, el, level + 1e-6), "{degrees}");
    }
}

/// A signal strength equal to the level passes: it is exact below 5 degrees and from 85
/// degrees.
#[test]
fn a_signal_strength_equal_to_the_level_passes() {
    let mask = test_mask();
    for (degrees, level) in [(0.0, 10.0), (90.0, 90.0)] {
        let el = f64::to_radians(degrees);
        assert!(!mask.rejects(0, el, level), "{degrees}");
        assert!(mask.rejects(0, el, level - 1e-6), "{degrees}");
    }
}

/// Each frequency index has its own levels; an index without levels rejects nothing. A
/// record without a signal strength (0 dB-Hz) is rejected by every level above 0, and the
/// default mask rejects nothing.
#[test]
fn the_mask_takes_the_levels_of_the_frequency_index() {
    let mask = test_mask();
    let el = 45f64.to_radians();
    for (index, level) in [(1, 21.0), (2, 31.0), (3, 41.0)] {
        assert!(mask.rejects(index, el, level - 1e-6), "{index}");
        assert!(!mask.rejects(index, el, level + 1e-6), "{index}");
        assert!(mask.rejects(index, el, 0.0), "{index}");
    }
    assert!(!mask.rejects(4, el, 0.0));
    for index in 0..4 {
        assert!(!SnrMask::default().rejects(index, el, 0.0), "{index}");
    }
    assert_eq!(mask.levels()[0], MASK_ROW);
}

/// A level that is not finite is refused in every place.
#[test]
fn the_mask_refuses_a_level_that_is_not_finite() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for index in 0..4 {
            for place in 0..9 {
                let mut levels = [[0.0; 9]; 4];
                levels[index][place] = bad;
                assert_eq!(SnrMask::try_new(levels), Err(Error::InvalidOptions));
            }
        }
    }
}

/// A mask with the same level at every elevation of the first frequency index.
fn flat_mask(level: f64) -> SnrMask {
    let mut levels = [[0.0; 9]; 4];
    levels[0] = [level; 9];
    SnrMask::try_new(levels).unwrap()
}

/// The first iteration has no mask: the position is not known yet. Every later one has it.
#[test]
fn the_first_iteration_has_no_snr_mask() {
    let rr = receiver();
    let rs = satellite_above(37.0, 140.0);
    let mut x = [0.0; NX];
    x[..3].copy_from_slice(&rr);
    let mut sat = sat_data(3, Some(healthy_state(rs)), Some(2.1e7));
    sat.snr = 30.0;
    let sats = [sat];
    let options = SppOptions {
        snr_mask: Some(flat_mask(40.0)),
        ..SppOptions::default()
    };
    let rows = |iteration| {
        rescode_with_looks(iteration, &sats, &x, epoch_time(), None, &options, &mut []).0
    };
    assert_eq!(rows(0).len(), 1);
    assert_eq!(rows(1).len(), 0);
}

/// Options that force the satellite G03 in.
fn forced_options() -> SppOptions {
    SppOptions {
        included_satellites: vec![gps(3)],
        ..SppOptions::default()
    }
}

/// The number of rows of one satellite with the options, after the first iteration.
fn rows_of(options: &SppOptions, sat: SatData) -> usize {
    let mut x = [0.0; NX];
    x[..3].copy_from_slice(&receiver());
    rescode_with_looks(1, &[sat], &x, epoch_time(), None, options, &mut [])
        .0
        .len()
}

/// A forced satellite passes the health test and the variance test. The elevation mask,
/// the SNR mask and a missing ephemeris still remove it.
#[test]
fn a_forced_satellite_skips_only_the_health_and_variance_tests() {
    let above = satellite_above(37.0, 140.0);
    let unhealthy = SatState {
        health: 1,
        ..healthy_state(above)
    };
    let inaccurate = SatState {
        variance: 1e6,
        ..healthy_state(above)
    };
    for state in [unhealthy, inaccurate] {
        let sat = || sat_data(3, Some(state), Some(2.1e7));
        assert_eq!(rows_of(&SppOptions::default(), sat()), 0);
        assert_eq!(rows_of(&forced_options(), sat()), 1);
        let masked = SppOptions {
            snr_mask: Some(flat_mask(40.0)),
            ..forced_options()
        };
        assert_eq!(rows_of(&masked, sat()), 0);
    }
    // the elevation of a satellite on the other side of the Earth is below the mask
    let below = SatState {
        health: 1,
        ..healthy_state(satellite_above(-35.0, -41.0))
    };
    let sat = sat_data(3, Some(below), Some(2.1e7));
    assert_eq!(rows_of(&forced_options(), sat), 0);
    assert_eq!(
        rows_of(&forced_options(), sat_data(3, None, Some(2.1e7))),
        0
    );
}

/// An epoch of one record with a pseudorange for each satellite id.
fn epoch_of(ids: &[&str]) -> ObsEpoch {
    let mut epoch = one_signal_epoch(None);
    let template = epoch.satellites[0].clone();
    epoch.satellites = ids
        .iter()
        .map(|id| SatObs {
            satellite: id.parse().unwrap(),
            ..template.clone()
        })
        .collect();
    epoch
}

/// An excluded satellite leaves the epoch, also when it is in the list of forced
/// satellites too. A forced satellite of a system that is not selected stays out.
#[test]
fn an_excluded_satellite_leaves_the_epoch() {
    let options = SppOptions {
        systems: vec![System::Gps],
        excluded_satellites: vec![gps(3), gps(4)],
        included_satellites: vec![gps(4), "E14".parse().unwrap()],
        ..SppOptions::default()
    };
    let spp = Spp::new(options);
    let epoch = epoch_of(&["G03", "G04", "G05", "E14"]);
    let nav = Navigation::new(Vec::new(), None);
    let used: Vec<Satellite> = spp
        .records(&epoch, &nav)
        .iter()
        .map(|sat| sat.satellite)
        .collect();
    assert_eq!(used, [gps(5)]);
    let requested: Vec<Satellite> = spp.state_satellites(&epoch).collect();
    assert_eq!(requested, [gps(5)]);
}

// ---- the Doppler error ----

/// Relative bound of a covariance element that is scaled by a ratio of weights.
const COVARIANCE_SCALE_BOUND: f64 = 1e-9;

/// A Doppler error of the option `stats-errdoppler` that is not the default (Hz).
const LARGE_DOPPLER_ERROR: f64 = 10.0;

/// The solution of an epoch of GPS records with a Doppler error. With `raim` the engine
/// starts where the first solve of the records of T6 fails.
fn solve_with_doppler_error(doppler_error: f64, sats: Vec<SatData>, raim: bool) -> Solution {
    let mut spp = Spp::new(SppOptions {
        doppler_error,
        raim,
        ..SppOptions::default()
    });
    if raim {
        spp.position = antipode();
    }
    spp.solve_records(epoch_time(), sats, None).unwrap()
}

/// The velocity, its covariance and the clock drift of a solution as bits.
fn velocity_bits(solution: &Solution) -> Vec<u64> {
    let velocity = solution.velocity.expect("a velocity");
    let covariance = velocity.covariance.into_iter().flatten();
    let drift = velocity.clock_drift.expect("a clock drift");
    let values = velocity.ecef.into_iter().chain(covariance).chain([drift]);
    values.map(f64::to_bits).collect()
}

/// Each element of the velocity covariance is `ratio` times the element of `base`.
fn assert_covariance_scaled(solution: &Solution, base: &Solution, ratio: f64) {
    let got = solution.velocity.expect("a velocity").covariance;
    let base = base.velocity.expect("a velocity").covariance;
    for (got, base) in got.iter().flatten().zip(base.iter().flatten()) {
        let want = ratio * base;
        let error = (got - want).abs();
        assert!(error <= COVARIANCE_SCALE_BOUND * want.abs(), "{got} {want}");
    }
}

/// Above 0 the deviation of a range rate is the Doppler error times the wavelength, so the
/// covariance goes with its square. At 0 it is 1 m/s, so against 1 Hz on GPS the covariance
/// goes with the square of the inverse wavelength.
#[test]
fn the_doppler_error_scales_the_velocity_covariance() {
    let solve = |error| solve_with_doppler_error(error, velocity_sats(&GPS_PLAN_6), false);
    let one = solve(1.0);
    let ten = solve(LARGE_DOPPLER_ERROR);
    assert_covariance_scaled(&ten, &one, LARGE_DOPPLER_ERROR * LARGE_DOPPLER_ERROR);
    let zero = solve(0.0);
    assert_covariance_scaled(&zero, &one, sqr(FREQL1 / CLIGHT));
}

/// Every value of 0 or below gives the same result.
#[test]
fn a_doppler_error_of_zero_or_below_gives_one_result() {
    let solve = |error| solve_with_doppler_error(error, velocity_sats(&GPS_PLAN_6), false);
    let zero = velocity_bits(&solve(0.0));
    for error in [-1.0, f64::NEG_INFINITY] {
        assert_eq!(velocity_bits(&solve(error)), zero, "{error}");
    }
}

/// A Doppler error that is not a number, or plus infinity, gives no velocity and does not
/// change the position.
#[test]
fn a_doppler_error_that_is_not_finite_gives_no_velocity() {
    let solve = |error| solve_with_doppler_error(error, velocity_sats(&GPS_PLAN_6), false);
    let position = |solution: &Solution| solution.position.into_array().map(f64::to_bits);
    let default = solve(SppOptions::default().doppler_error);
    assert!(default.velocity.is_some());
    for error in [f64::NAN, f64::INFINITY] {
        let solution = solve(error);
        assert_eq!(solution.velocity, None, "{error}");
        assert_eq!(position(&solution), position(&default), "{error}");
    }
}

/// A huge or a tiny finite Doppler error takes the squares of the weights out of the
/// number range: it gives no velocity and does not change the position.
#[test]
fn a_huge_or_a_tiny_doppler_error_gives_no_velocity() {
    let solve = |error| solve_with_doppler_error(error, velocity_sats(&GPS_PLAN_6), false);
    let position = |solution: &Solution| solution.position.into_array().map(f64::to_bits);
    let default = solve(SppOptions::default().doppler_error);
    for error in [1e300, 1e-300] {
        let solution = solve(error);
        assert_eq!(solution.velocity, None, "{error}");
        assert_eq!(position(&solution), position(&default), "{error}");
    }
}

/// The velocity after RAIM takes the Doppler error too.
#[test]
fn a_kept_raim_trial_takes_the_doppler_error() {
    let solve = |error| solve_with_doppler_error(error, t6_sats(), true);
    let one = solve(1.0);
    assert!(one.raim_excluded.is_some());
    let ten = solve(LARGE_DOPPLER_ERROR);
    assert_eq!(ten.raim_excluded, one.raim_excluded);
    assert_covariance_scaled(&ten, &one, LARGE_DOPPLER_ERROR * LARGE_DOPPLER_ERROR);
}

// ---- the values of the ionosphere model ----

/// Values of the ionosphere model that are not the default set.
const SAMPLE_IONOSPHERE: Klobuchar = Klobuchar {
    alpha: [4.0e-8, -1.0e-7, 6.0e-8, 4.0e-8],
    beta: [1.9e5, -5.0e5, 6.5e5, -2.0e5],
};

/// The solution of the orbit scene with a choice of the ionosphere values and with the
/// values of GPS and of QZSS in the store.
fn solve_scene(
    ionosphere: SppIonosphere,
    gps: Option<Klobuchar>,
    qzss: Option<Klobuchar>,
) -> Solution {
    let (scene, epoch, rr) = orbit_scene();
    let mut nav = Navigation::new(scene.ephemerides().to_vec(), gps);
    nav.set_qzss_klobuchar(qzss);
    let mut spp = Spp::new(SppOptions {
        ionosphere,
        ..SppOptions::default()
    });
    spp.position = rr;
    spp.solve(&epoch, &nav).unwrap()
}

#[test]
fn the_values_of_qzss_act_as_the_same_values_of_gps() {
    let values = Some(SAMPLE_IONOSPHERE);
    let qzss = solve_scene(SppIonosphere::BroadcastQzss, None, values);
    let gps = solve_scene(SppIonosphere::Broadcast, values, None);
    assert_eq!(qzss, gps);
    let other = solve_scene(SppIonosphere::BroadcastQzss, values, None);
    assert_ne!(qzss, other);
}

/// Without values of QZSS, with eight zeros and with a NaN the result is one, and it is not
/// the one with the default set of GPS.
#[test]
fn qzss_without_usable_values_takes_no_delay() {
    let zeros = Klobuchar {
        alpha: [0.0; 4],
        beta: [0.0; 4],
    };
    let mut bad = SAMPLE_IONOSPHERE;
    bad.alpha[0] = f64::NAN;
    let gps = Some(SAMPLE_IONOSPHERE);
    let none = solve_scene(SppIonosphere::BroadcastQzss, None, None);
    for (gps, qzss) in [(gps, None), (None, Some(zeros)), (None, Some(bad))] {
        let solution = solve_scene(SppIonosphere::BroadcastQzss, gps, qzss);
        assert_eq!(solution, none, "{qzss:?}");
    }
    assert_ne!(none, solve_scene(SppIonosphere::Broadcast, None, None));
}

/// The default choice and the RTK engine do not read the values of QZSS.
#[test]
fn the_default_choice_ignores_the_values_of_qzss() {
    let values = Some(SAMPLE_IONOSPHERE);
    let without = solve_scene(SppIonosphere::Broadcast, None, None);
    assert_eq!(solve_scene(SppIonosphere::Broadcast, None, values), without);
    let rtk_position = |qzss: Option<Klobuchar>| {
        let (mut nav, epoch, _) = orbit_scene();
        nav.set_qzss_klobuchar(qzss);
        let options = RtkOptions {
            output_single: true,
            ..RtkOptions::default()
        };
        let base = ObsEpoch {
            satellites: Vec::new(),
            ..epoch.clone()
        };
        let base_position = EcefPosition::from_raw([RE_WGS84, 0.0, 0.0]);
        let mut rtk = Rtk::new(options).unwrap();
        rtk.solve(&epoch, &base, &base_position, &nav).unwrap()
    };
    assert_eq!(rtk_position(values), rtk_position(None));
}

// ---- satellite antennas ----

/// Precise orbits that follow the records of `nav`, 12 epochs of 900 s around the epoch of
/// the tests, each with a clock of 1 ns.
fn precise_orbits_of(nav: &Navigation) -> PreciseProducts {
    let epochs = (-6..6)
        .map(|k| {
            let time = epoch_time() + 900.0 * f64::from(k);
            let records = (1..=24u8)
                .map(|prn| OrbitRecord {
                    satellite: gps(prn),
                    position: Some(nav.satellite_state(gps(prn), time, 0.0).unwrap().position),
                    position_std: [0.01; 3],
                    clock: Some(1e-9),
                    clock_std: 0.0,
                })
                .collect();
            OrbitEpoch { time, records }
        })
        .collect();
    let mut products = PreciseProducts::default();
    products.orbits.add(epochs).unwrap();
    products
}

/// Source: known difference D20 in the documentation of `satellite_state_from`: only the
/// satellite whose antenna offset is not finite is left out. The expected solution is the
/// one of the epoch without that satellite.
#[test]
fn an_antenna_that_is_not_finite_leaves_out_its_satellite_only() {
    let (mut nav, epoch, rr) = orbit_scene();
    let mut products = precise_orbits_of(&nav);
    for prn in 1..=24u8 {
        let validity = Validity::new(epoch_time(), 0.0, 1);
        let orbit = OrbitCorrection::new(validity, 1, [0.0; 3], [0.0; 3]);
        let clock = ClockCorrection::new(validity, [0.0; 3]);
        let store = nav.corrections_mut();
        store.apply(gps(prn), CorrectionPart::Orbit(orbit));
        store.apply(gps(prn), CorrectionPart::Clock(clock));
    }
    let antenna = |z: f64| SatelliteAntenna::new([[0.0, 0.0, z]; 2]);
    products.antennas = (1..=24u8).map(|prn| (gps(prn), antenna(1.0))).collect();

    for source in [EphemerisSource::Precise, EphemerisSource::CorrectedMass] {
        let options = SppOptions {
            ephemeris: source,
            ..SppOptions::default()
        };
        nav.set_precise(Some(products.clone()));
        let solved = Spp::new(options.clone()).solve_with_satellites(&epoch, &nav);
        let (all, records) = solved.unwrap();
        let bad = records.iter().find(|record| record.used).unwrap().satellite;
        let mut without = epoch.clone();
        without.satellites.retain(|record| record.satellite != bad);
        let want = Spp::new(options.clone()).solve(&without, &nav).unwrap();
        assert_eq!(want.satellites, all.satellites - 1);
        assert!(all.satellites > 5);
        let at = want.position.into_array();
        assert!(norm(&[at[0] - rr[0], at[1] - rr[1], at[2] - rr[2]]) < 1000.0);
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut damaged = products.clone();
            for (satellite, held) in &mut damaged.antennas {
                if *satellite == bad {
                    *held = antenna(value);
                }
            }
            nav.set_precise(Some(damaged));
            let got = Spp::new(options.clone()).solve(&epoch, &nav);
            assert_eq!(got, Ok(want.clone()), "{source:?} {value}");
        }
    }
}
