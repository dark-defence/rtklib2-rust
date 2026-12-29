//! The PPP engine against stored output of RTKLIB-EX (`testdata/reference/commands.txt`,
//! section 76): the solution lines and the status file of 10 runs with broadcast orbits,
//! of 20 runs with precise products, antennas, tides, the eclipse test and the day
//! boundary reset, and the MOPS model.
//!
//! The run with the MOPS model is compared with the output of a C program that computes the
//! model at each call, as the engine does (known difference KD-PV1), and its positions also
//! with the unchanged program.

mod common;
mod ppp_harness;

use crate::common::{Largest, assert_pos_values, parse_pos_lines, read_reference_text};
use crate::ppp_harness::{
    PPP_RUNS, PRECISE_RUNS, PppRun, Step, read_ppp_run, solve_run, status_epochs, step,
};
use rtklib2_core::Error;
use rtklib2_core::atmos::mops_delay;
use rtklib2_core::consts::CLIGHT;
use rtklib2_core::coord::EcefVector;
use rtklib2_core::coord::{Geodetic, ecef_to_enu, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::ppp::{Ppp, PppEvent};
use rtklib2_core::precise::PreciseProducts;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{Solution, SolutionStatus};
use rtklib2_core::tides::TideOptions;
use rtklib2_core::time::Time;
use std::collections::BTreeMap;

/// Bounds of a position coordinate and of a deviation of a solution line (m).
const BOUND: f64 = 3e-4;
/// Bound of a `$SAT` residual and of a `$POS` value of the status file (m).
const METRE_BOUND: f64 = 3e-4;
/// Bound of a receiver clock (ns).
const CLOCK_BOUND: f64 = 0.003;
/// Bounds of the first epochs of a run: position of a solution line, then position and code
/// residual of the status file (m). Without the deviations of the satellite clocks the
/// first epochs are ill-conditioned: RTKLIB-EX itself moves by up to 9e-4 m there when the
/// last digit of `sin`, `cos`, `atan2` or `pow` changes, as it does between platforms.
const START_BOUNDS: [(&str, f64, f64); 3] = [
    ("rapid_static_nosig", 8e-4, 7e-4),
    ("rapid_static_nosig_tide", 8e-4, 7e-4),
    ("rapid_kine_nosig_tide", 1e-3, 7e-4),
];
/// The number of epochs that have the bounds of [`START_BOUNDS`].
const START_EPOCHS: usize = 7;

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
    metre_bound: f64,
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
                        metre_bound,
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
                f.check(&place, "code residual", code, &line[7], metre_bound);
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
        let start = START_BOUNDS
            .iter()
            .find(|(run, _, _)| *run == name && index < START_EPOCHS);
        let (position, metre) = start.map_or((BOUND, METRE_BOUND), |&(_, p, m)| (p, m));
        assert_pos_values(
            &context,
            index,
            solution,
            line,
            &mut largest,
            position,
            BOUND,
        );
        let place = format!("{name} epoch {index}");
        compare_status(&place, step, solution, &status[index], metre, &mut fields);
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
        // the next test has the rule of this run, which differs from C (KD-PV8)
        if *name != "str_snr" {
            compare(name);
        }
    }
}

/// The run with levels of 40 dB-Hz for the first frequency and 20 dB-Hz for the second:
/// a satellite is used when each of its signals is above its own level.
#[test]
fn the_mask_of_each_slot_holds() {
    let steps = solve_run(&read_ppp_run("str_snr"));
    assert_eq!(steps.iter().filter(|s| s.result.is_ok()).count(), 120);
    let mut between = 0;
    for status in steps.iter().flat_map(|step| &step.satellites) {
        if status.frequencies[0].valid {
            let first = status.frequencies[0].snr_rover.expect("signal strength");
            let second = status.frequencies[1].snr_rover.expect("signal strength");
            assert!(first >= 40.0 && second >= 20.0, "{status:?}");
            between += usize::from(second < 40.0);
        }
    }
    println!("str_snr: {between} uses with a second signal of 20 to 40 dB-Hz");
    assert!(between > 0);
}

#[test]
fn wut_runs_agree_with_c() {
    // wut_back differs from C (KD-PV7); its rule is the last test of this file
    compare("wut_dyn");
}

#[test]
fn precise_runs_agree_with_c() {
    // the next test has the rule of the other runs, which differ from C (KD-PV4)
    for name in PRECISE_RUNS {
        if !CLOCK_START_RUNS.contains(&name) {
            compare(name);
        }
    }
}

/// The runs with precise products of more than GPS. RTKLIB-EX starts the clocks of the
/// other systems at that of GPS, the engine at their offsets (KD-PV4).
const CLOCK_START_RUNS: [&str; 2] = ["prec_all", "prec_made"];

/// Each epoch of these runs has a solution, and its position is that of RTKLIB-EX within
/// 0.05 m (the largest difference of the clock start in these runs is 0.046 m).
#[test]
fn the_clock_start_moves_the_position_by_centimetres() {
    for name in CLOCK_START_RUNS {
        let steps = solve_run(&read_ppp_run(name));
        let lines = parse_pos_lines(&read_reference_text(&format!("ppp_{name}.pos")));
        assert_eq!(lines.len(), 120, "{name}");
        assert_eq!(ppp_epochs(&steps), 120, "{name}");
        let mut largest = 0.0_f64;
        for (step, line) in steps.iter().zip(&lines) {
            let at = step.result.as_ref().expect("solution").position;
            let place = Geodetic::try_new(
                line.latitude.to_radians(),
                line.longitude.to_radians(),
                line.height,
            );
            let c = geodetic_to_ecef(&place.expect("position")).into_array();
            let d = at.into_array();
            largest = largest.max((d[0] - c[0]).hypot(d[1] - c[1]).hypot(d[2] - c[2]));
        }
        println!("{name}: largest distance to RTKLIB-EX {largest:.3} m");
        assert!(largest < 0.05, "{name}: {largest}");
    }
}

/// The number of epochs with a PPP solution.
fn ppp_epochs(steps: &[Step]) -> usize {
    let solved = steps.iter().filter_map(|s| s.result.as_ref().ok());
    solved.filter(|s| s.status == SolutionStatus::Ppp).count()
}

/// Galileo, GLONASS or GPS alone on the made-up station, whose receiver clock is 3000 m:
/// each epoch is solved and the last one is within 2 mm. With the clock at 0 no epoch of
/// Galileo or GLONASS has a solution. On the stored hour Galileo alone has all 120 epochs.
#[test]
fn a_system_without_gps_is_solved_with_precise_products() {
    let truth = Geodetic::try_new((-35.3_f64).to_radians(), 149.0_f64.to_radians(), 600.0);
    let truth = geodetic_to_ecef(&truth.expect("station")).into_array();
    for system in [System::Galileo, System::Glonass, System::Gps] {
        let mut run = read_ppp_run("prec_made");
        run.options.systems = vec![system];
        let steps = solve_run(&run);
        assert_eq!(ppp_epochs(&steps), 120, "{system:?}");
        let last = steps.last().and_then(|s| s.result.as_ref().ok());
        let at = last.expect("solution").position.into_array();
        let [x, y, z] = [0, 1, 2].map(|i| at[i] - truth[i]);
        assert!(x.hypot(y).hypot(z) < 2e-3, "{system:?}");
    }
    let mut run = read_ppp_run("prec_base");
    run.options.systems = vec![System::Galileo];
    assert_eq!(ppp_epochs(&solve_run(&run)), 120);
}

/// The station of `ppp_made_station.rnx` has no noise: the engine finds its place from the
/// first epoch and within 2 mm at the end.
#[test]
fn a_made_up_station_without_noise_is_found() {
    let steps = solve_run(&read_ppp_run("prec_made"));
    let truth = Geodetic::try_new((-35.3_f64).to_radians(), 149.0_f64.to_radians(), 600.0)
        .expect("station");
    let error = |step: &Step| {
        let at = step.result.as_ref().expect("solution").position;
        let [x, y, z] = at.into_array();
        let [a, b, c] = rtklib2_core::coord::geodetic_to_ecef(&truth).into_array();
        (x - a).hypot(y - b).hypot(z - c)
    };
    let first = error(steps.first().expect("epochs"));
    let last = error(steps.last().expect("epochs"));
    assert!(first < 0.15 && last < 2e-3, "{first} {last}");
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

/// A satellite that is left out after the update stays out in the next rounds of the epoch.
#[test]
fn an_outlier_stays_out_of_its_epoch() {
    let run = read_ppp_run("str_static");
    let mut ppp = Ppp::new(run.options.clone()).expect("options");
    for epoch in &run.rover[..39] {
        step(&mut ppp, epoch, &run.nav);
    }
    let first = step(&mut ppp, &run.rover[39], &run.nav);
    let satellite = first
        .satellites
        .iter()
        .find(|s| s.frequencies[0].valid && s.satellite.system() == System::Gps)
        .expect("a used satellite")
        .satellite;
    let mut epoch = run.rover[40].clone();
    lengthen(&mut epoch, satellite, 20.0);
    let second = step(&mut ppp, &epoch, &run.nav);
    assert!(second.result.is_ok(), "{:?}", second.events);
    // one rejection, after the update: no later round tests the satellite again
    let rejected: Vec<(usize, bool)> = second
        .events
        .iter()
        .filter_map(|event| match *event {
            PppEvent::OutlierRejected {
                round,
                after_update,
                satellite: s,
                ..
            } if s == satellite => Some((round, after_update)),
            _ => None,
        })
        .collect();
    assert_eq!(rejected, [(0, true)], "{:?}", second.events);
    let status = second.satellites.iter().find(|s| s.satellite == satellite);
    assert!(!status.expect("a status").frequencies[0].valid);
}

/// Makes the range of `satellite` longer by `metres` in code and phase: no slip test sees
/// it.
fn lengthen(epoch: &mut ObsEpoch, satellite: Satellite, metres: f64) {
    let records = epoch.satellites.iter_mut();
    for record in records.filter(|r| r.satellite == satellite) {
        for signal in record.signals.iter_mut() {
            let frequency = match format!("{:?}", signal.code).chars().nth(1) {
                Some('1') => 1575.42e6,
                Some('2') => 1227.60e6,
                _ => 1176.45e6,
            };
            let cycles: f64 = metres * frequency / CLIGHT;
            signal.phase = signal.phase.map(|l| l + cycles);
            signal.pseudorange = signal.pseudorange.map(|p| p + metres);
        }
    }
}

/// An engine of the static run with GPS only after 40 epochs, the next epoch, the
/// satellites whose phases that epoch uses, and the navigation data.
fn gps_static() -> (Ppp, ObsEpoch, Vec<Satellite>, Navigation) {
    let mut run = read_ppp_run("str_static");
    run.options.systems = vec![System::Gps];
    // without the test before the update, an outlier is found after it
    (
        run.options.max_innovation_phase,
        run.options.max_innovation_code,
    ) = (0.0, 0.0);
    let mut ppp = Ppp::new(run.options.clone()).expect("options");
    for epoch in &run.rover[..40] {
        step(&mut ppp, epoch, &run.nav);
    }
    let epoch = run.rover[40].clone();
    let next = step(&mut ppp.clone(), &epoch, &run.nav);
    let used = next
        .satellites
        .iter()
        .filter(|s| s.frequencies[0].valid)
        .map(|s| s.satellite)
        .collect();
    (ppp, epoch, used, run.nav)
}

/// A solution needs 4 satellites with a used phase.
#[test]
fn four_satellites_give_a_solution() {
    let (ppp, epoch, used, nav) = gps_static();
    // satellites that are far apart enough for a single point position
    let chosen = [used[1], used[2], used[4], used[5]];
    for count in [4, 3] {
        let mut few = epoch.clone();
        few.satellites
            .retain(|s| chosen[..count].contains(&s.satellite));
        let out = step(&mut ppp.clone(), &few, &nav);
        match out.result {
            Ok(solution) => {
                assert_eq!(count, 4);
                assert_eq!(solution.status, SolutionStatus::Ppp);
                assert_eq!(solution.satellites, 4);
            }
            Err(error) => assert_eq!((count, error), (3, Error::TooFewSatellites { used: 3 })),
        }
    }
}

/// Three outliers of one epoch are left out one after the other, and the fourth round
/// gives the solution.
#[test]
fn three_outliers_leave_in_three_rounds() {
    let (mut ppp, mut epoch, used, nav) = gps_static();
    assert!(used.len() >= 7, "{used:?}");
    for &satellite in &used[..3] {
        lengthen(&mut epoch, satellite, 20.0);
    }
    let out = step(&mut ppp, &epoch, &nav);
    let rounds: Vec<(usize, bool)> = out
        .events
        .iter()
        .filter_map(|event| match *event {
            PppEvent::OutlierRejected {
                round,
                after_update,
                ..
            } => Some((round, after_update)),
            _ => None,
        })
        .collect();
    assert_eq!(rounds, [(0, true), (1, true), (2, true)]);
    assert!(out.result.is_ok(), "{:?}", out.events);
}

/// A satellite that an epoch does not have keeps no azimuth and elevation of the epoch
/// before.
#[test]
fn a_missing_satellite_has_no_direction() {
    let (mut ppp, mut epoch, used, nav) = gps_static();
    epoch.satellites.retain(|s| s.satellite != used[0]);
    let out = step(&mut ppp, &epoch, &nav);
    let status = out.satellites.iter().find(|s| s.satellite == used[0]);
    let status = status.expect("a status");
    assert_eq!((status.azimuth, status.elevation), (None, None));
}

/// With one frequency there is no combination, so only the single point position can be
/// given.
#[test]
fn the_point_position_is_given_only_when_asked() {
    let mut run = read_ppp_run("str_static");
    run.options.frequencies = 1;
    for output_single in [true, false] {
        run.options.output_single = output_single;
        let mut ppp = Ppp::new(run.options.clone()).expect("options");
        let out = step(&mut ppp, &run.rover[0], &run.nav);
        let status = out.result.ok().map(|solution| solution.status);
        assert_eq!(status, output_single.then_some(SolutionStatus::Single));
    }
}

/// An epoch with a value that is not finite changes no state, also a value that the PPP
/// rows do not read.
#[test]
fn a_value_that_is_not_finite_is_refused() {
    let (mut ppp, mut epoch, _, nav) = gps_static();
    epoch.satellites[0].signals[0].doppler = Some(f64::NAN);
    let before = (ppp.states(), ppp.satellites());
    assert_eq!(ppp.solve(&epoch, &nav), Err(Error::NotFinite));
    assert_eq!(ppp.events(), [PppEvent::NotFinite]);
    assert_eq!((ppp.states(), ppp.satellites()), before);
}

/// A process noise so large that the variance overflows: the engine keeps the state of
/// before the call.
#[test]
fn a_state_that_is_not_finite_is_not_stored() {
    let mut run = read_ppp_run("str_static");
    run.options.position_noise = 1e200;
    let mut ppp = Ppp::new(run.options.clone()).expect("options");
    let before = (ppp.states(), ppp.satellites());
    let result = ppp.solve(&run.rover[0], &run.nav);
    assert_eq!(result, Err(Error::NotFinite));
    assert_eq!(ppp.events(), [PppEvent::NotFinite]);
    assert_eq!((ppp.states(), ppp.satellites()), before);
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

/// The same input gives the same bits, also from a clone taken in the middle of a run.
#[test]
fn a_run_repeats_and_a_clone_goes_on_as_the_original() {
    for name in ["str_grad", "wut_dyn", "made_slip", "prec_all"] {
        let run = read_ppp_run(name);
        let epochs = run.epochs();
        let mut ppp = Ppp::new(run.options.clone()).expect("options");
        let mut half = None;
        let mut first = Vec::new();
        for (index, epoch) in epochs.iter().enumerate() {
            if index == epochs.len() / 2 {
                half = Some(ppp.clone());
            }
            first.push(format!("{:?}", step(&mut ppp, epoch, &run.nav)));
        }
        let again: Vec<String> = solve_run(&run).iter().map(|s| format!("{s:?}")).collect();
        assert!(first == again, "{name}: a second run");
        let mut clone = half.expect("a clone");
        for (index, epoch) in epochs.iter().enumerate().skip(epochs.len() / 2) {
            let next = format!("{:?}", step(&mut clone, epoch, &run.nav));
            assert!(next == first[index], "{name} epoch {index}: the clone");
        }
    }
}

/// Values of antennas and tides that are not finite, or so large that the displacement is
/// not finite, are not used: no panic, and the run is the one without that part.
#[test]
fn a_correction_that_is_not_finite_is_not_used() {
    let text = |run: &PppRun| -> Vec<String> {
        let steps = solve_run(run);
        assert_eq!(steps.iter().filter(|s| s.result.is_ok()).count(), 120);
        steps.iter().map(|s| format!("{:?}", s.result)).collect()
    };
    let changed = |change: &dyn Fn(&mut PreciseProducts)| {
        let mut run = read_ppp_run("prec_all");
        let mut products = run.nav.precise().expect("products").clone();
        change(&mut products);
        run.nav.set_precise(Some(products));
        run
    };
    // the variation of the satellite antennas
    let broken = changed(&|products| {
        for (_, antenna) in &mut products.antennas {
            antenna.variations = [[f64::NAN; 19]; 4];
        }
    });
    let mut off = read_ppp_run("prec_all");
    off.options.satellite_variation = false;
    assert!(text(&broken) == text(&off), "variation");
    // an ocean loading whose sum overflows
    let mut huge = read_ppp_run("prec_all");
    let loading = huge.options.ocean_loading_rover.as_mut().expect("loading");
    loading.amplitudes_m = [[f64::MAX; 3]; 11];
    loading.phases_deg = [[0.0; 3]; 11];
    let mut still = read_ppp_run("prec_all");
    still.options.tides = TideOptions::default();
    assert!(text(&huge) == text(&still), "tide");
}

/// A satellite whose antenna offset in the products is not finite has no state: each epoch
/// has a solution, and it is that of a run which excludes this satellite and no other.
#[test]
fn an_antenna_offset_that_is_not_finite_loses_only_its_satellite() {
    let mut run = read_ppp_run("prec_all");
    let plain = solve_run(&run);
    let used = |step: &Step, satellite| {
        let mut all = step.satellites.iter();
        all.any(|s| s.satellite == satellite && s.frequencies[0].valid)
    };
    let mut products = run.nav.precise().expect("products").clone();
    // a satellite that every epoch uses: its loss changes each of them
    let (satellite, antenna) = products
        .antennas
        .iter_mut()
        .find(|(satellite, _)| plain.iter().all(|step| used(step, *satellite)))
        .expect("a satellite of all epochs");
    let satellite = *satellite;
    antenna.offsets = [[f64::NAN; 3]; 2];
    run.nav.set_precise(Some(products));
    let mut without = read_ppp_run("prec_all");
    without.options.excluded_satellites = vec![satellite];
    let steps = solve_run(&run).into_iter().zip(solve_run(&without));
    for (index, ((lost, excluded), plain)) in steps.zip(&plain).enumerate() {
        assert!(lost.result.is_ok(), "{index}: {:?}", lost.events);
        assert!(!used(&lost, satellite), "{index}");
        assert_eq!(lost.result, excluded.result, "{index}");
        assert_ne!(lost.result, plain.result, "{index}");
    }
}

/// The order of the records of an epoch does not change the result.
#[test]
fn the_order_of_the_records_does_not_matter() {
    for name in ["str_static", "wut_dyn", "made_slip"] {
        let run = read_ppp_run(name);
        let plain = solve_run(&run);
        let mut shuffled = read_ppp_run(name);
        let mut random = Random(7);
        for epoch in &mut shuffled.rover {
            let n = epoch.satellites.len();
            for i in (1..n).rev() {
                epoch.satellites.swap(i, random.below(i + 1));
            }
        }
        for (index, (a, b)) in plain.iter().zip(solve_run(&shuffled)).enumerate() {
            let place = format!("{name} epoch {index}");
            let (Ok(a), Ok(b)) = (&a.result, &b.result) else {
                assert_eq!(a.result, b.result, "{place}");
                continue;
            };
            assert_eq!(
                (a.status, a.satellites),
                (b.status, b.satellites),
                "{place}"
            );
            for (x, y) in a.position.as_array().iter().zip(b.position.as_array()) {
                assert!((x - y).abs() < 1e-6, "{place}: {x} {y}");
            }
        }
    }
}

/// A small generator of repeatable numbers.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n
    }
}

/// An epoch with damaged values: not finite, zero or missing values, repeated and missing
/// records and a changed time.
fn damaged(epoch: &ObsEpoch, random: &mut Random) -> ObsEpoch {
    let mut epoch = epoch.clone();
    for _ in 0..1 + random.below(4) {
        let n = epoch.satellites.len();
        if n == 0 {
            break;
        }
        let at = random.below(n);
        match random.below(6) {
            0 => {
                let record = epoch.satellites[at].clone();
                epoch.satellites.push(record);
            }
            1 => {
                epoch.satellites.truncate(at);
            }
            2 => epoch.time = epoch.time + [-3600.0, -30.0, 0.0, 3600.0][random.below(4)],
            _ => {
                let bad = [f64::NAN, f64::INFINITY, 0.0][random.below(3)];
                let signals = &mut epoch.satellites[at].signals;
                let count = signals.len().max(1);
                if let Some(signal) = signals.get_mut(random.below(count)) {
                    let value = (random.below(5) > 0).then_some(bad);
                    match random.below(4) {
                        0 => signal.pseudorange = value,
                        1 => signal.phase = value,
                        2 => signal.snr = value,
                        _ => signal.lli = random.below(4) as u8,
                    }
                }
            }
        }
    }
    epoch
}

/// 1000 damaged epochs: no panic, the states stay finite, and a good epoch after them gives
/// a solution.
#[test]
fn damaged_epochs_leave_a_usable_engine() {
    let mut random = Random(1);
    let mut kinds = [0; 2];
    for name in ["str_grad", "wut_dyn"] {
        let run = read_ppp_run(name);
        let mut ppp = Ppp::new(run.options.clone()).expect("options");
        for round in 0..100 {
            let at = round % (run.rover.len() - 7);
            for offset in 0..5 {
                let epoch = damaged(&run.rover[at + offset], &mut random);
                let out = step(&mut ppp, &epoch, &run.nav);
                kinds[usize::from(out.result.is_ok())] += 1;
                if let Ok(solution) = &out.result {
                    let values = solution.position.as_array();
                    assert!(values.iter().all(|v| v.is_finite()), "{name} {round}");
                }
                let states = out.states;
                assert!(
                    states.position.iter().all(|v| v.is_finite()),
                    "{name} {round}"
                );
            }
            // The next good epoch gives a solution; after a gap in time it can take one more:
            // the variance of the position is tested before the prediction over the gap, as
            // in RTKLIB-EX.
            let recovered = (5..7)
                .map(|offset| step(&mut ppp, &run.rover[at + offset], &run.nav))
                .any(|out| out.result.is_ok());
            assert!(recovered, "{name} round {round}: no solution again");
        }
    }
    assert_eq!(kinds[0] + kinds[1], 1000);
    assert!(kinds[0] > 0 && kinds[1] > 0, "{kinds:?}");
}

/// A run back in time reports a loss of lock after the flag: for a band of the epoch, the
/// last record with a phase of that band that the run has seen has the flag.
#[test]
fn a_flag_of_a_backward_run_is_of_a_record_before() {
    let run = read_ppp_run("wut_back");
    let steps = solve_run(&run);
    assert_eq!(steps.iter().filter(|s| s.result.is_ok()).count(), 300);
    let epochs = run.epochs();
    // the phases of a satellite in an epoch: band (the digit of the code) and flags
    let phases = |index: usize, satellite: Satellite| -> Vec<(char, u8)> {
        let satellites = epochs[index].satellites.iter();
        satellites
            .filter(|s| s.satellite == satellite)
            .flat_map(|s| &s.signals)
            .filter(|s| s.phase.is_some())
            .map(|s| {
                let code = format!("{:?}", s.code);
                (code.chars().nth(1).expect("band"), s.lli & 3)
            })
            .collect()
    };
    let mut events = 0;
    for (index, step) in steps.iter().enumerate() {
        for event in &step.events {
            let PppEvent::SlipLossOfLock { satellite, .. } = *event else {
                continue;
            };
            let flagged = phases(index, satellite).iter().any(|&(band, _)| {
                let last = (0..index)
                    .rev()
                    .map(|i| phases(i, satellite))
                    .find(|p| p.iter().any(|v| v.0 == band));
                last.is_some_and(|p| p.iter().any(|v| v.0 == band && v.1 != 0))
            });
            assert!(flagged, "epoch {index} {satellite:?}");
            events += 1;
        }
    }
    println!("wut_back: {events} slips by a flag");
    assert!(events > 0);
}
