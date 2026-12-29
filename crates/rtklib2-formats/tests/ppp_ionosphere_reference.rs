//! The PPP engine with the ionosphere estimated or from the broadcast model against stored
//! output of RTKLIB-EX (`testdata/reference/commands.txt`, section 77): the solution lines
//! and the status files.

mod common;
mod ppp_compare;
mod ppp_harness;

use crate::common::{parse_pos_lines, read_reference_text};
use crate::ppp_compare::compare;
use crate::ppp_harness::{IONOSPHERE_RUNS, Step, read_ppp_run, run_options, solve_run};
use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::EphemerisSource;

#[test]
fn estimated_delays_agree_with_c() {
    for name in IONOSPHERE_RUNS {
        // the last test has the rule of the run with a delay of 30 m
        if name == "made_delay30" {
            continue;
        }
        if name.starts_with("stec") || name.starts_with("made") {
            // a satellite that rises after the gap has its own rule: the next test
            if name != "stec_wut5" {
                compare(name);
            }
        }
    }
}

/// A run of GPS with a gap of 5 epochs, in which G08 rises later. RTKLIB-EX reads the outage
/// count of another satellite and never uses it (KD-PV2); the engine does at 18 of its 31
/// epochs.
#[test]
fn a_satellite_that_rises_after_the_gap_is_used() {
    let g08: rtklib2_core::sat::Satellite = "G08".parse().expect("satellite");
    let used_by_c = crate::ppp_harness::status_epochs("stec_wut5")
        .iter()
        .flatten()
        .filter(|line| line[0] == "$SAT" && line[3] == "G08" && line[9] == "1")
        .count();
    assert_eq!(used_by_c, 0);
    let steps = solve_run(&read_ppp_run("stec_wut5"));
    assert_eq!(steps.iter().filter(|s| s.result.is_ok()).count(), 40);
    let slots: Vec<bool> = steps
        .iter()
        .filter_map(|step| step.satellites.iter().find(|s| s.satellite == g08))
        .filter(|status| status.spp_valid)
        .map(|status| status.frequencies[0].valid)
        .collect();
    assert_eq!(slots.len(), 31);
    assert_eq!(slots.iter().filter(|valid| **valid).count(), 18);
}

#[test]
fn the_broadcast_model_agrees_with_c() {
    for name in ["brdc1_str", "brdc3_str"] {
        compare(name);
    }
}

/// The true place of the made-up stations (ECEF, m).
fn station() -> [f64; 3] {
    let place = Geodetic::try_new((-35.3_f64).to_radians(), 149.0_f64.to_radians(), 600.0);
    geodetic_to_ecef(&place.expect("station")).into_array()
}

/// The distance of the solution of one call from `truth` (m).
fn error(step: &Step, truth: [f64; 3]) -> f64 {
    let at = step.result.as_ref().expect("solution").position.as_array();
    let d: [f64; 3] = core::array::from_fn(|i| at[i] - truth[i]);
    d[0].hypot(d[1]).hypot(d[2])
}

/// The made-up station without noise: its ionosphere is one vertical delay of 20 TEC units,
/// so the estimated delays can find its place.
#[test]
fn a_made_up_station_is_found_with_estimated_delays() {
    let truth = station();
    let mut run = read_ppp_run("prec_made");
    (run.options, _, _) = run_options("stec_str");
    // the station is made from precise products, which the run holds
    run.options.ephemeris = EphemerisSource::Precise;
    let errors: Vec<f64> = solve_run(&run)
        .iter()
        .map(|step| error(step, truth))
        .collect();
    assert_eq!(errors.len(), 120);
    let last = errors[119];
    println!("first {:.4} m, last {last:.5} m", errors[0]);
    // the first epoch has the start value of the zenith delay; RTKLIB-EX is 0.66 m off
    // there too
    assert!(errors[0] < 0.7, "{}", errors[0]);
    let after = errors[1..].iter().fold(0.0_f64, |a, b| a.max(*b));
    assert!(after < 0.15, "{after}");
    assert!(last < 0.002, "{last}");
}

/// The made-up station whose codes of the third frequency are 30 m long: RTKLIB-EX has no
/// solution at any epoch (KD-PV5), the engine at each. The stored file of RTKLIB-EX has no
/// solution line.
#[test]
fn a_large_delay_of_the_third_frequency_does_not_stop_the_solutions() {
    assert!(parse_pos_lines(&read_reference_text("ppp_made_delay30.pos")).is_empty());
    let truth = station();
    let mut run = read_ppp_run("made_delay30");
    // the station is made from precise products
    run.nav = read_ppp_run("prec_made").nav;
    run.options.ephemeris = EphemerisSource::Precise;
    let steps = solve_run(&run);
    assert_eq!(steps.len(), 20);
    let errors: Vec<f64> = steps.iter().map(|step| error(step, truth)).collect();
    let after = errors[5..].iter().fold(0.0_f64, |a, b| a.max(*b));
    println!("largest error from the sixth epoch {after:.3} m");
    // the codes have a noise of 0.3 m
    assert!(after < 0.2, "{after}");
}
