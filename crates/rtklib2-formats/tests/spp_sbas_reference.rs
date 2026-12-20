//! Single point positioning with SBAS satellites against the stored output of the C
//! program `rnx2rtkp` built from the reference commit.
//!
//! Source of the expected values: `testdata/reference/spp_sbas_ubx.pos` (the solution
//! lines) and `testdata/reference/spp_sbas_ubx_trace.txt` (the states of the SBAS
//! satellites), section 24 of `testdata/reference/commands.txt`: the files of run u1 of
//! section 19 with the systems GPS and SBAS. The navigation file holds 4 SBAS records of
//! message type 9, two for each of the satellites S29 and S37, and C uses both
//! satellites in every epoch. The C call chain: `satposs` (`src/ephemeris.c:781`) with
//! `ephclk`, `ephpos`, `selseph`, `seph2clk` and `seph2pos`, then `pntpos`
//! (`src/pntpos.c:646`).

mod common;
mod convbin;

use common::{
    Largest, NANO, SATPOSS_CLOCK_BOUND, SATPOSS_DT_BOUND, SATPOSS_POSITION_BOUND,
    SATPOSS_TIME_BOUND, SATPOSS_VARIANCE_BOUND, assert_pos_line, parse_pos_lines,
    parse_trace_extract, print_largest, satellite_of_c_number, testdata,
};
use rtklib2_core::consts::CLIGHT;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::System;
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};

/// Epochs of the observation file and solution lines of the `.pos` file (one for each
/// epoch).
const EPOCHS: usize = 242;

/// SBAS records of the navigation file (trace lines `uniqseph: ns=4` of the C run).
const SBAS_RECORDS: usize = 4;

/// `4 satposs` lines of the extract: S29 and S37 in each epoch.
const SBAS_LINES: usize = 484;

/// The epochs of the observation file of run u1.
fn observations() -> Vec<ObsEpoch> {
    read_obs_file(testdata("reference").join("ubx_20080526_304.obs"))
        .expect("the observation file")
        .epochs
}

/// The navigation data of run u1.
fn navigation() -> Navigation {
    read_nav_file(testdata("reference").join("ubx_20080526_304.nav")).expect("the navigation file")
}

fn position_difference(a: &[f64; 3], b: &[f64; 3]) -> Option<f64> {
    let mut largest = 0.0_f64;
    for (got, want) in a.iter().zip(b) {
        let difference = (got - want).abs();
        if difference <= SATPOSS_POSITION_BOUND {
            largest = largest.max(difference);
        } else {
            return None;
        }
    }
    Some(largest)
}

#[test]
fn position_difference_keeps_valid_maxima() {
    let limit = SATPOSS_POSITION_BOUND;
    assert_eq!(
        position_difference(&[limit / 2.0, -limit, 0.0], &[0.0; 3]),
        Some(limit)
    );
    let outside = f64::from_bits(limit.to_bits() + 1);
    for (value, expected) in [(0.0, Some(0.0)), (limit, Some(limit)), (outside, None)] {
        for axis in 0..3 {
            let mut position = [0.0; 3];
            position[axis] = -value;
            assert_eq!(position_difference(&position, &[0.0; 3]), expected);
        }
    }
}

/// Made-up inputs. Each position component must meet the positive bound.
#[test]
fn position_difference_rejects_nonfinite_components() {
    let mut accepted = 0;
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for axis in 0..3 {
            let mut position = [0.0; 3];
            position[axis] = value;
            accepted += usize::from(position_difference(&position, &[0.0; 3]).is_some());
            accepted += usize::from(position_difference(&[0.0; 3], &position).is_some());
        }
    }
    accepted += usize::from(position_difference(&[f64::NAN; 3], &[0.0; 3]).is_some());
    accepted +=
        usize::from(position_difference(&[f64::MAX, 0.0, 0.0], &[-f64::MAX, 0.0, 0.0]).is_some());
    assert_eq!(accepted, 0);
}

/// Source: the stored trace extract. For each `4 satposs` line of S29 and S37: the clock
/// correction `dt`, the fraction of the second of the transmission time, the position,
/// the clock bias (C `seph2pos`, `src/ephemeris.c:427`: no relativity correction for
/// SBAS) and the variance that C gives. Bounds: the print step of each field (`common`).
/// Each assert message holds the C value.
#[test]
fn sbas_satellite_states_match_the_c_trace() {
    let text = std::fs::read_to_string(testdata("reference").join("spp_sbas_ubx_trace.txt"))
        .expect("the trace extract");
    let trace = parse_trace_extract(&text);
    let epochs = observations();
    let nav = navigation();
    let records: usize = epochs.iter().map(|epoch| epoch.satellites.len()).sum();
    assert_eq!(trace.nobs, records);
    assert_eq!(trace.uniqeph, nav.ephemerides().len());
    assert_eq!(nav.sbas_ephemerides().len(), SBAS_RECORDS);
    assert_eq!((trace.epochs.len(), epochs.len()), (EPOCHS, EPOCHS));

    // Largest difference of dt, time, rs, dts and var, in this order.
    let mut largest = [0.0f64; 5];
    let mut checked = 0;
    for (index, (epoch, block)) in epochs.iter().zip(&trace.epochs).enumerate() {
        assert_eq!(epoch.time.format(3), block.teph, "epoch {index}");
        for line in &block.satellites {
            let satellite = satellite_of_c_number(line.sat)
                .unwrap_or_else(|| panic!("epoch {index}: C number {}", line.sat));
            let context = format!("epoch {index} {satellite}");
            assert_eq!(satellite.system(), System::Sbas, "{context}");
            let observed = epoch
                .satellites
                .iter()
                .find(|obs| obs.satellite == satellite)
                .and_then(|obs| obs.transmission_pseudorange(epoch.code_selection.as_ref()));
            // The trace prints the pseudorange with 3 decimals, as the file does.
            assert_eq!(observed, Some(line.pr), "{context}: pseudorange");

            let record = nav
                .select_sbas(satellite, epoch.time)
                .unwrap_or_else(|| panic!("{context}: no record, C dt {}", line.dt));
            let dt = record.clock_bias(epoch.time + (-line.pr / CLIGHT));
            let dt_diff = (dt - line.dt).abs();
            assert!(
                dt_diff <= SATPOSS_DT_BOUND,
                "{context}: dt {dt}, C {}",
                line.dt
            );
            let state = nav
                .satellite_state(satellite, epoch.time, line.pr)
                .unwrap_or_else(|| panic!("{context}: no state, C rs {:?}", line.rs));
            let time_diff = (state.transmit_time.frac() - line.time).abs();
            assert!(
                time_diff <= SATPOSS_TIME_BOUND,
                "{context}: time, C {}",
                line.time
            );
            let rs_diff =
                position_difference(state.position.as_array(), &line.rs).unwrap_or(f64::NAN);
            assert!(
                rs_diff <= SATPOSS_POSITION_BOUND,
                "{context}: rs {:?}, C {:?}",
                state.position,
                line.rs
            );
            let dts_diff = (state.clock_bias * NANO - line.dts).abs();
            assert!(
                dts_diff <= SATPOSS_CLOCK_BOUND,
                "{context}: dts, C {}",
                line.dts
            );
            let var_diff = (state.variance - line.var).abs();
            assert!(
                var_diff <= SATPOSS_VARIANCE_BOUND,
                "{context}: var {}, C {}",
                state.variance,
                line.var
            );
            let found = [dt_diff, time_diff, rs_diff, dts_diff, var_diff];
            for (worst, diff) in largest.iter_mut().zip(found) {
                *worst = worst.max(diff);
            }
            checked += 1;
        }
    }
    println!(
        "SBAS satposs lines {checked}; largest differences: dt {:e} s, time {:e} s, \
         rs {:e} m, dts {:e} ns, var {:e} m2",
        largest[0], largest[1], largest[2], largest[3], largest[4]
    );
    assert_eq!(checked, SBAS_LINES);
}

/// Source: the 242 solution lines of the stored `.pos` file: week, time, position, Q, ns
/// (10: 8 GPS and 2 SBAS satellites; the C run with GPS only gives 8) and the
/// deviations, within the bounds of `assert_pos_line`.
#[test]
fn gps_and_sbas_agree_with_the_c_program() {
    let text = std::fs::read_to_string(testdata("reference").join("spp_sbas_ubx.pos"))
        .expect("the .pos file");
    let lines = parse_pos_lines(&text);
    let epochs = observations();
    assert_eq!((lines.len(), epochs.len()), (EPOCHS, EPOCHS));
    let options = convbin::options_of(&[System::Gps, System::Sbas]);
    let results = convbin::run_spp(options, &epochs, &navigation());
    let mut largest = Largest::default();
    for (index, (result, line)) in results.iter().zip(&lines).enumerate() {
        let solution = result
            .as_ref()
            .unwrap_or_else(|error| panic!("epoch {index}: {error:?}, C ns {}", line.ns));
        assert_pos_line("", index, solution, line, &mut largest);
    }
    print_largest(&largest);
}
