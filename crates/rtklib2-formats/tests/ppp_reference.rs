//! The PPP engine against stored output of RTKLIB-EX (`testdata/reference/commands.txt`,
//! section 76): the solution lines and the status file of 10 runs, and the MOPS model.
//!
//! The run with the MOPS model is compared with the output of a C program that computes the
//! model at each call, as the engine does (known difference KD-PV1), and its positions also
//! with the unchanged program.

mod common;
mod ppp_harness;

use crate::common::{Largest, assert_pos_values, parse_pos_lines, read_reference_text};
use crate::ppp_harness::{PPP_RUNS, Step, read_ppp_run, solve_run, status_epochs};
use rtklib2_core::atmos::mops_delay;
use rtklib2_core::consts::CLIGHT;
use rtklib2_core::coord::EcefVector;
use rtklib2_core::coord::{Geodetic, ecef_to_enu, ecef_to_geodetic};
use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::{Solution, SolutionStatus};
use rtklib2_core::time::Time;
use std::collections::BTreeMap;

/// Bounds of a position coordinate and of a deviation of a solution line (m).
const BOUND: f64 = 3e-4;
/// Bound of a `$SAT` residual and of a `$POS` value of the status file (m).
const METRE_BOUND: f64 = 3e-4;
/// Bound of a receiver clock (ns).
const CLOCK_BOUND: f64 = 0.003;

/// The largest difference of each status field, in print steps.
#[derive(Default)]
struct Fields(BTreeMap<&'static str, f64>);

impl Fields {
    /// Asserts that `port` is within `bound` of the text of the C program.
    fn check(&mut self, place: &str, field: &'static str, port: f64, c: &str, bound: f64) {
        let c: f64 = c.parse().unwrap_or_else(|_| panic!("{place}: {field} {c}"));
        let difference = (port - c).abs();
        let largest = self.0.entry(field).or_insert(0.0);
        *largest = largest.max(difference);
        assert!(
            difference <= bound + 1e-9,
            "{place}: {field} {port} against {c}"
        );
    }
}

/// The status lines of one epoch against the values of one call.
fn compare_status(
    place: &str,
    step: &Step,
    solution: &Solution,
    lines: &[Vec<String>],
    f: &mut Fields,
) {
    let states = &step.states;
    let mut kinds = BTreeMap::new();
    for line in lines {
        *kinds.entry(line[0].as_str()).or_insert(0) += 1;
        match line[0].as_str() {
            "$POS" => {
                for i in 0..3 {
                    let std = solution.covariance[i][i].sqrt();
                    f.check(
                        place,
                        "position",
                        states.position[i],
                        &line[4 + i],
                        METRE_BOUND,
                    );
                    f.check(place, "position std", std, &line[7 + i], 2e-4);
                }
            }
            "$VELACC" => {
                let velocity = solution.velocity_enu().expect("velocity");
                let at = ecef_to_geodetic(&solution.position);
                let acceleration = states.acceleration.expect("acceleration");
                let acceleration =
                    ecef_to_enu(&at, &EcefVector::from_raw(acceleration)).into_array();
                for i in 0..3 {
                    f.check(place, "velocity", velocity[i], &line[4 + i], 2e-4);
                    f.check(place, "acceleration", acceleration[i], &line[7 + i], 2e-5);
                }
            }
            "$CLK" => {
                // C prints the deviation of the third clock twice
                for (i, std) in [0, 1, 2, 2].into_iter().enumerate() {
                    let clock = states.clocks[i].expect("clock");
                    let std_of = states.clocks[std].expect("clock").variance.sqrt();
                    f.check(
                        place,
                        "clock",
                        clock.value * 1e9 / CLIGHT,
                        &line[5 + i],
                        CLOCK_BOUND,
                    );
                    f.check(
                        place,
                        "clock std",
                        std_of * 1e9 / CLIGHT,
                        &line[9 + i],
                        0.002,
                    );
                }
            }
            "$TROP" => {
                let zenith = states.zenith_delay.expect("zenith delay");
                f.check(place, "zenith delay", zenith.value, &line[5], 2e-4);
                f.check(place, "zenith std", zenith.variance.sqrt(), &line[6], 2e-4);
            }
            "$TRPG" => {
                let gradients = states.gradients.expect("gradients");
                for (i, gradient) in gradients.iter().enumerate() {
                    f.check(place, "gradient", gradient.value, &line[5 + i], 2e-5);
                    f.check(
                        place,
                        "gradient std",
                        gradient.variance.sqrt(),
                        &line[7 + i],
                        2e-5,
                    );
                }
            }
            "$SAT" => {
                let id: Satellite = line[3].parse().expect("satellite");
                let place = format!("{place} {}", line[3]);
                let status = step
                    .satellites
                    .iter()
                    .find(|s| s.satellite == id)
                    .unwrap_or_else(|| panic!("{place}: no status"));
                assert!(status.spp_valid, "{place}: not used");
                assert_eq!(line[4], "1", "{place}: one frequency");
                let slot = &status.frequencies[0];
                let degrees = |v: Option<f64>| v.unwrap_or(0.0).to_degrees();
                f.check(&place, "azimuth", degrees(status.azimuth), &line[5], 0.1);
                f.check(
                    &place,
                    "elevation",
                    degrees(status.elevation),
                    &line[6],
                    0.1,
                );
                let code = slot.code_residual.unwrap_or(0.0);
                let phase = slot.phase_residual.unwrap_or(0.0);
                f.check(&place, "code residual", code, &line[7], METRE_BOUND);
                f.check(&place, "phase residual", phase, &line[8], METRE_BOUND);
                f.check(
                    &place,
                    "used",
                    f64::from(u8::from(slot.valid)),
                    &line[9],
                    0.0,
                );
                // the text of C, which rounds a half to the even number
                let snr = format!("{:.0}", slot.snr_rover.unwrap_or(0.0));
                assert_eq!(snr, line[10], "{place}: snr");
                assert_eq!(line[11], "0", "{place}: fix");
                f.check(&place, "slip", f64::from(slot.slip), &line[12], 0.0);
                f.check(&place, "lock", f64::from(slot.lock), &line[13], 0.0);
                f.check(&place, "outage", f64::from(slot.outage), &line[14], 0.0);
                f.check(
                    &place,
                    "slip count",
                    f64::from(slot.slip_count),
                    &line[15],
                    0.0,
                );
                f.check(
                    &place,
                    "rejected",
                    f64::from(slot.reject_count),
                    &line[16],
                    0.0,
                );
                f.check(&place, "bias", slot.bias.unwrap_or(0.0), &line[17], 0.02);
                let variance = slot.bias_variance.unwrap_or(0.0);
                f.check(&place, "bias variance", variance, &line[18], 2e-6);
            }
            other => panic!("{place}: line {other}"),
        }
    }
    let used = step.satellites.iter().filter(|s| s.spp_valid).count();
    assert_eq!(
        kinds.get("$SAT").copied().unwrap_or(0),
        used,
        "{place}: $SAT lines"
    );
    assert_eq!(
        kinds.contains_key("$VELACC"),
        states.velocity.is_some() || step.states.acceleration.is_some(),
        "{place}"
    );
    assert_eq!(
        kinds.contains_key("$TROP"),
        states.zenith_delay.is_some(),
        "{place}"
    );
    assert_eq!(
        kinds.contains_key("$TRPG"),
        states.gradients.is_some(),
        "{place}"
    );
}

/// Bound of a position of the run with the MOPS model against the unchanged C program (m):
/// the two C programs differ by up to 3E-4 m.
const MOPS_KEPT_BOUND: f64 = 6e-4;

/// One run against its two stored files.
fn compare(name: &str) {
    let run = read_ppp_run(name);
    let steps = solve_run(&run);
    let stored = if name == "str_mops" {
        "str_mops_each_call"
    } else {
        name
    };
    let lines = parse_pos_lines(&read_reference_text(&format!("ppp_{stored}.pos")));
    let status = status_epochs(stored);
    let solved: Vec<(&Step, &Solution)> = steps
        .iter()
        .filter_map(|step| step.result.as_ref().ok().map(|solution| (step, solution)))
        .collect();
    assert_eq!(solved.len(), lines.len(), "{name}: solved epochs");
    assert_eq!(status.len(), lines.len(), "{name}: status epochs");
    let mut largest = Largest::default();
    let mut fields = Fields::default();
    for (index, ((step, solution), line)) in solved.into_iter().zip(&lines).enumerate() {
        assert_eq!(solution.status, SolutionStatus::Ppp, "{name} epoch {index}");
        let context = format!("{name} ");
        assert_pos_values(&context, index, solution, line, &mut largest, BOUND, BOUND);
        let place = format!("{name} epoch {index}");
        compare_status(&place, step, solution, &status[index], &mut fields);
    }
    println!(
        "{name}: {} lines, largest position difference {:.3e} {:.3e} {:.3e} m, deviation {:.3e} m",
        lines.len(),
        largest.position[0],
        largest.position[1],
        largest.position[2],
        largest.deviations.iter().fold(0.0_f64, |a, b| a.max(*b)),
    );
    println!("{name}: largest status differences {:?}", fields.0);
}

#[test]
fn str_runs_agree_with_c() {
    for name in PPP_RUNS.iter().filter(|name| name.starts_with("str_")) {
        compare(name);
    }
}

#[test]
fn wut_runs_agree_with_c() {
    for name in ["wut_dyn", "wut_back"] {
        compare(name);
    }
}

#[test]
fn made_runs_agree_with_c() {
    for name in ["made_slip", "made_jump"] {
        compare(name);
    }
}

/// The unchanged C program keeps the zenith delay of the last place; its positions differ
/// from those of the engine by less than a millimetre in this hour.
#[test]
fn mops_run_is_near_the_unchanged_c_program() {
    let steps = solve_run(&read_ppp_run("str_mops"));
    let lines = parse_pos_lines(&read_reference_text("ppp_str_mops.pos"));
    let solutions: Vec<&Solution> = steps
        .iter()
        .filter_map(|s| s.result.as_ref().ok())
        .collect();
    assert_eq!(solutions.len(), lines.len());
    let mut largest = Largest::default();
    for (index, (solution, line)) in solutions.into_iter().zip(&lines).enumerate() {
        let bound = MOPS_KEPT_BOUND;
        assert_pos_values(
            "str_mops ",
            index,
            solution,
            line,
            &mut largest,
            bound,
            BOUND,
        );
    }
    println!("str_mops against unchanged C: {:?} m", largest.position);
}

/// The MOPS model at the places, days, heights and elevations of the stored table.
#[test]
fn mops_delay_agrees_with_c() {
    let mut rows = 0;
    let mut largest = [0.0_f64; 2];
    for line in read_reference_text("ppp_mops.txt").lines() {
        let v: Vec<f64> = line
            .split(' ')
            .map(|w| w.parse().expect("number"))
            .collect();
        let time = Time::from_parts(v[0] as i64, v[0].fract()).expect("time");
        let place = Geodetic::from_raw([v[1], v[2], v[3]]);
        let (delay, variance) = mops_delay(time, &place, v[4]).unwrap_or((0.0, 0.0));
        for (i, (port, c)) in [(delay, v[5]), (variance, v[6])].into_iter().enumerate() {
            let difference = (port - c).abs();
            largest[i] = largest[i].max(difference);
            assert!(difference <= 1e-12 * c.abs().max(1.0), "{line}: {port}");
        }
        rows += 1;
    }
    assert_eq!(rows, 1584);
    println!("MOPS: {rows} rows, largest difference of delay and variance {largest:?}");
}
