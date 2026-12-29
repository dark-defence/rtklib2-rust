//! The comparison of the PPP engine with a stored run of RTKLIB-EX: the solution lines and
//! the status file.

use crate::common::{Largest, assert_pos_values, parse_pos_lines, read_reference_text};
use crate::ppp_harness::{Step, read_ppp_run, solve_run, status_epochs};
use rtklib2_core::consts::CLIGHT;
use rtklib2_core::coord::{EcefVector, ecef_to_enu, ecef_to_geodetic};
use rtklib2_core::ppp::PppIonosphere;
use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::{Solution, SolutionStatus};
use std::collections::BTreeMap;

/// Bounds of a position coordinate and of a deviation of a solution line (m).
pub const BOUND: f64 = 3e-4;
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
struct Fields {
    largest: BTreeMap<&'static str, f64>,
    /// The bound of the positions and code residuals of the epoch at hand (m).
    metre_bound: f64,
}

impl Fields {
    /// Asserts that `port` is within `bound` of the text of the C program.
    fn check(&mut self, place: &str, field: &'static str, port: f64, c: &str, bound: f64) {
        let c: f64 = c.parse().unwrap_or_else(|_| panic!("{place}: {field} {c}"));
        let difference = (port - c).abs();
        let largest = self.largest.entry(field).or_insert(0.0);
        *largest = largest.max(difference);
        assert!(
            difference <= bound + 1e-9,
            "{place}: {field} {port} against {c}"
        );
    }
}

/// RTKLIB-EX takes the code delay of before the measurement update for the printed residual
/// of a code of the third slot, the engine that of after it (KD-PV5). This is what the
/// update added to the delay in the epoch that gave each residual: added to the residual of
/// the engine it gives the one of RTKLIB-EX.
struct ThirdCode {
    /// The delay after the last epoch; at the start the one that the state starts with.
    delay: f64,
    /// The residual of each satellite and what the update added in its epoch.
    seen: BTreeMap<Satellite, (u64, f64)>,
}

impl ThirdCode {
    fn new() -> ThirdCode {
        ThirdCode {
            delay: 1e-6,
            seen: BTreeMap::new(),
        }
    }

    /// Takes the residuals of one call.
    fn take(&mut self, step: &Step) {
        let after = step.states.code_delay.map_or(self.delay, |d| d.value);
        for status in &step.satellites {
            let Some(residual) = status.frequencies.get(2).and_then(|f| f.code_residual) else {
                continue;
            };
            let held = self.seen.entry(status.satellite).or_insert((0, 0.0));
            if held.0 != residual.to_bits() {
                *held = (residual.to_bits(), after - self.delay);
            }
        }
        self.delay = after;
    }

    fn added(&self, satellite: Satellite) -> f64 {
        self.seen.get(&satellite).map_or(0.0, |held| held.1)
    }
}

/// The status lines of one epoch against the values of one call; `slots` is the number of
/// `$SAT` lines of each used satellite.
fn compare_status(
    place: &str,
    step: &Step,
    solution: &Solution,
    lines: &[Vec<String>],
    slots: usize,
    third: &ThirdCode,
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
                        f.metre_bound,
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
            "$ION" => {
                let id: Satellite = line[4].parse().expect("satellite");
                let place = format!("{place} {}", line[4]);
                let status = step.satellites.iter().find(|s| s.satellite == id);
                let status = status.unwrap_or_else(|| panic!("{place}: no status"));
                assert!(status.spp_valid, "{place}: not used");
                let degrees = |v: Option<f64>| v.unwrap_or(0.0).to_degrees();
                f.check(&place, "azimuth", degrees(status.azimuth), &line[5], 0.1);
                f.check(
                    &place,
                    "elevation",
                    degrees(status.elevation),
                    &line[6],
                    0.1,
                );
                let held = states.ionosphere_delays.iter().find(|(s, _)| *s == id);
                let (_, delay) = held.unwrap_or_else(|| panic!("{place}: no delay"));
                assert_eq!(status.ionosphere, Some(delay.value), "{place}");
                f.check(&place, "delay", delay.value, &line[7], METRE_BOUND);
                f.check(&place, "delay std", delay.variance.sqrt(), &line[8], 2e-4);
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
                let index: usize = line[4].parse().expect("frequency");
                assert!((1..=slots).contains(&index), "{place}: frequency {index}");
                let slot = &status.frequencies[index - 1];
                let degrees = |v: Option<f64>| v.unwrap_or(0.0).to_degrees();
                f.check(&place, "azimuth", degrees(status.azimuth), &line[5], 0.1);
                f.check(
                    &place,
                    "elevation",
                    degrees(status.elevation),
                    &line[6],
                    0.1,
                );
                let mut code = slot.code_residual.unwrap_or(0.0);
                if index == 3 {
                    code += third.added(id);
                }
                let phase = slot.phase_residual.unwrap_or(0.0);
                f.check(&place, "code residual", code, &line[7], f.metre_bound);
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
        used * slots,
        "{place}: $SAT lines"
    );
    let delays = step.satellites.iter();
    let delays = delays.filter(|s| s.spp_valid && s.ionosphere.is_some());
    assert_eq!(
        kinds.get("$ION").copied().unwrap_or(0),
        delays.count(),
        "{place}: $ION lines"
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

/// One run against its two stored files.
pub fn compare(name: &str) {
    let run = read_ppp_run(name);
    let steps = solve_run(&run);
    let slots = match run.options.ionosphere {
        PppIonosphere::IonoFree => 1,
        _ => run.options.frequencies,
    };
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
    let mut third = ThirdCode::new();
    let mut taken = steps.iter();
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
        // also the calls without a solution before this one
        for earlier in taken.by_ref() {
            third.take(earlier);
            if std::ptr::eq(earlier, step) {
                break;
            }
        }
        fields.metre_bound = metre;
        compare_status(
            &place,
            step,
            solution,
            &status[index],
            slots,
            &third,
            &mut fields,
        );
    }
    println!(
        "{name}: {} lines, largest position difference {:.3e} {:.3e} {:.3e} m, deviation {:.3e} m",
        lines.len(),
        largest.position[0],
        largest.position[1],
        largest.position[2],
        largest.deviations.iter().fold(0.0_f64, |a, b| a.max(*b)),
    );
    println!("{name}: largest status differences {:?}", fields.largest);
}
