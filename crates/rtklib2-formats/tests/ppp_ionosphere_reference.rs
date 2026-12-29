//! The PPP engine with the ionosphere estimated or from the broadcast model against stored
//! output of RTKLIB-EX (`testdata/reference/commands.txt`, section 77): the solution lines
//! and the status files.

mod common;
mod ppp_compare;
mod ppp_harness;

use crate::ppp_compare::compare;
use crate::ppp_harness::{IONOSPHERE_RUNS, read_ppp_run, run_options, solve_run};
use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::EphemerisSource;

#[test]
fn estimated_delays_agree_with_c() {
    for name in IONOSPHERE_RUNS {
        if name.starts_with("stec") || name.starts_with("made") {
            compare(name);
        }
    }
}

#[test]
fn the_broadcast_model_agrees_with_c() {
    for name in ["brdc1_str", "brdc3_str"] {
        compare(name);
    }
}

/// The made-up station without noise: its ionosphere is one vertical delay of 20 TEC units,
/// so the estimated delays can find its place.
#[test]
fn a_made_up_station_is_found_with_estimated_delays() {
    let truth = Geodetic::try_new((-35.3_f64).to_radians(), 149.0_f64.to_radians(), 600.0);
    let truth = geodetic_to_ecef(&truth.expect("station")).into_array();
    let mut run = read_ppp_run("prec_made");
    (run.options, _, _) = run_options("stec_str");
    // the station is made from precise products, which the run holds
    run.options.ephemeris = EphemerisSource::Precise;
    let errors: Vec<f64> = solve_run(&run)
        .iter()
        .map(|step| {
            let at = step.result.as_ref().expect("solution").position.as_array();
            let d: [f64; 3] = core::array::from_fn(|i| at[i] - truth[i]);
            d[0].hypot(d[1]).hypot(d[2])
        })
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
