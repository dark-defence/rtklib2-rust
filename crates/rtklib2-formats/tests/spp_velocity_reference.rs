//! Comparison of the receiver velocity of `rtklib2-core` with the velocity columns of the stored
//! output of the C program `rnx2rtkp` built from the reference commit.
//!
//! Source of the expected values: `testdata/reference/spp_vel_str1.pos` (one hour of the station
//! STR1, `out-outvel=on`) and `spp_raim_vel_fault.pos` (the fault file with RAIM and
//! `out-outvel=on`), `spp_multi_str1.pos` and `spp_raim_on_fault.pos` (the 15 fields that the
//! premises compare), and `spp_raim_on_fault_trace.txt` (the lines `excluded by raim`). The
//! runs are in `testdata/reference/commands.txt`, sections 9 and 12. The test
//! `a_doppler_of_another_code_than_the_selected_one_is_not_used` has no stored C value: its
//! expected value is the C rule that such a record gives no row, so the velocity equals the
//! one of the same epoch without that Doppler.
//!
//! The runs with another Doppler error are `spp_doppler_str1.pos` and
//! `spp_doppler_zero_str1.pos`, each made with the option file of the same name without
//! `_str1`, section 51.
//!
//! Known difference K8 of `rtklib2_formats::rinex::read_obs`: C stores the Doppler in single
//! precision. Each Doppler is cast to `f32` and back before the solve, so the input of both
//! programs is the same value.

mod common;

mod float_doppler;

use common::Largest;
use common::{
    PosLine, RaimEpochBlock, STORED_OUTPUT_HOST, VELOCITY_BOUND, VELOCITY_DEVIATION_BOUND,
    VelocityLargest, VelocityLine, assert_pos_line, compare_velocity_line, header_of,
    parse_pos_lines, print_largest, read_raim_trace_extract, read_reference_text,
    read_velocity_lines, rounding_steps, rtk_single_positions, testdata,
};
use float_doppler::cast_dopplers;
use rtklib2_core::Error;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_formats::options::read_options_file;
use rtklib2_formats::pos::{PosAngleForm, PosForm, PosOptions, PosWriter};
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};
use std::sync::OnceLock;

/// Number of epochs and of solution lines of the clean hour.
const CLEAN_EPOCHS: usize = 120;

/// Number of epochs and of solution lines of the fault file.
const FAULT_EPOCHS: usize = 20;

/// Number of epochs of the fault file in which RAIM leaves out G12: the epochs 6 to 15
/// (`commands.txt`, section 11).
const RAIM_EPOCHS: usize = 10;

/// The satellite that RAIM leaves out: G12.
const FAULT_PRN: u8 = 12;

/// The systems of the runs: `-sys G,R,E,J,C`.
const SYSTEMS: [System; 5] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
];

fn nav() -> &'static Navigation {
    static NAV: OnceLock<Navigation> = OnceLock::new();
    NAV.get_or_init(|| {
        read_nav_file(testdata("rinex").join("STR100AUS_R_20263000000_01D_MN.rnx"))
            .expect("stored navigation file")
    })
}

/// The epochs of an observation file with each Doppler cast to `f32` and back (K8).
fn epochs_with_float_dopplers(name: &str) -> Vec<ObsEpoch> {
    let mut epochs = read_obs_file(testdata("rinex").join(name))
        .expect("stored observation file")
        .epochs;
    cast_dopplers(&mut epochs);
    epochs
}

fn clean_epochs() -> &'static [ObsEpoch] {
    static EPOCHS: OnceLock<Vec<ObsEpoch>> = OnceLock::new();
    EPOCHS.get_or_init(|| epochs_with_float_dopplers("STR100AUS_R_20263000000_01H_30S_MO.rnx"))
}

fn fault_epochs() -> &'static [ObsEpoch] {
    static EPOCHS: OnceLock<Vec<ObsEpoch>> = OnceLock::new();
    EPOCHS.get_or_init(|| epochs_with_float_dopplers("str1_raim_fault.rnx"))
}

fn pos_lines(name: &str) -> Vec<PosLine> {
    let path = testdata("reference").join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    parse_pos_lines(&text)
}

/// One `Spp` with the systems of the runs over the epochs in order.
fn run(raim: bool, epochs: &[ObsEpoch]) -> Vec<Result<Solution, Error>> {
    let mut options = SppOptions::default();
    options.systems = SYSTEMS.to_vec();
    options.raim = raim;
    let mut spp = Spp::new(options);
    epochs.iter().map(|epoch| spp.solve(epoch, nav())).collect()
}

/// The numbers of one comparison, for the print.
struct Compared {
    epochs: usize,
    without_velocity: usize,
    largest: VelocityLargest,
    /// Per axis (north, east, up): the values that rounded to 5 decimals are one print step
    /// away from the printed C value. Information only, not a rule.
    one_step: [usize; 3],
}

/// The premise that the 15 fields of the velocity file equal those of the file of the earlier
/// run, then, for each epoch, the position values (`assert_pos_line`), `velocity` is `Some`
/// and the velocity and its deviations are within the bounds of the velocity columns.
fn compare_velocity(
    name: &str,
    results: &[Result<Solution, Error>],
    lines: &[(PosLine, VelocityLine)],
    earlier: &[PosLine],
) -> Compared {
    // Premises: one solution for each line, and the 15 fields are those of the earlier run.
    assert_eq!(
        results.len(),
        lines.len(),
        "{name}: one solution for each line"
    );
    assert_eq!(
        earlier.len(),
        lines.len(),
        "{name}: lines of the earlier run"
    );
    for (index, ((pos, _), earlier_pos)) in lines.iter().zip(earlier).enumerate() {
        assert_eq!(pos, earlier_pos, "{name}: epoch {index}: the 15 fields");
    }
    let context = format!("{name}: ");
    let mut position = Largest::default();
    let mut compared = Compared {
        epochs: 0,
        without_velocity: 0,
        largest: VelocityLargest::default(),
        one_step: [0; 3],
    };
    for (index, (result, (pos, velocity))) in results.iter().zip(lines).enumerate() {
        let solution = result
            .as_ref()
            .unwrap_or_else(|error| panic!("{name}: epoch {index}: {error:?}"));
        assert_pos_line(&context, index, solution, pos, &mut position);
        compared.epochs += 1;
        let Some(difference) = compare_velocity_line(solution, velocity) else {
            compared.without_velocity += 1;
            continue;
        };
        compared.largest.add(index, &difference);
        // Information only (the rule is `VELOCITY_BOUND`): the values that are one print step
        // away from the printed value after rounding to 5 decimals.
        let steps = rounding_steps(solution, velocity).expect("a velocity");
        for (count, step) in compared.one_step.iter_mut().zip(steps) {
            *count += usize::from(step == 1);
        }
        for (axis, value) in difference.velocity.iter().enumerate() {
            assert!(
                *value <= VELOCITY_BOUND,
                "{name}: epoch {index}: velocity axis {axis} differs by {value}"
            );
        }
        for (column, value) in difference.deviations.iter().enumerate() {
            assert!(
                *value <= VELOCITY_DEVIATION_BOUND,
                "{name}: epoch {index}: velocity deviation {column} differs by {value}"
            );
        }
    }
    print_largest(&position);
    println!(
        "{name}: compared epochs: {}, epochs with velocity None: {}",
        compared.epochs, compared.without_velocity
    );
    compared.largest.print();
    println!(
        "{name}: values one print step away after rounding to 5 decimals (north, east, up): \
         {:?}",
        compared.one_step
    );
    assert_eq!(
        compared.without_velocity, 0,
        "{name}: C has a velocity in every epoch"
    );
    compared
}

/// The velocity of the clean hour agrees with `spp_vel_str1.pos` in every epoch.
#[test]
fn the_velocity_of_the_clean_hour_agrees_with_c() {
    let epochs = clean_epochs();
    assert_eq!(epochs.len(), CLEAN_EPOCHS);
    let lines = read_velocity_lines("spp_vel_str1.pos");
    assert_eq!(lines.len(), CLEAN_EPOCHS);
    let earlier = pos_lines("spp_multi_str1.pos");
    let results = run(false, epochs);
    compare_velocity("spp_vel_str1.pos", &results, &lines, &earlier);
}

/// The velocity after RAIM agrees with `spp_raim_vel_fault.pos` in every epoch, and
/// `raim_excluded` is the satellite of the line `excluded by raim` of the epoch.
#[test]
fn the_velocity_with_raim_agrees_with_c() {
    let epochs = fault_epochs();
    assert_eq!(epochs.len(), FAULT_EPOCHS);
    let lines = read_velocity_lines("spp_raim_vel_fault.pos");
    assert_eq!(lines.len(), FAULT_EPOCHS);
    let earlier = pos_lines("spp_raim_on_fault.pos");
    let results = run(true, epochs);
    // Premise: the excluded satellite of each epoch is the one of the C trace extract.
    let blocks: Vec<RaimEpochBlock> = read_raim_trace_extract("spp_raim_on_fault_trace.txt");
    assert_eq!(blocks.len(), FAULT_EPOCHS);
    let fault = Satellite::new(System::Gps, FAULT_PRN).expect("valid satellite");
    let mut excluded = 0;
    for (index, (result, block)) in results.iter().zip(&blocks).enumerate() {
        let solution = result
            .as_ref()
            .unwrap_or_else(|error| panic!("epoch {index}: {error:?}"));
        let wanted = block.excluded.as_ref().map(|(_, satellite)| *satellite);
        assert_eq!(
            solution.raim_excluded, wanted,
            "epoch {index}: raim_excluded"
        );
        if wanted.is_some() {
            assert_eq!(wanted, Some(fault), "epoch {index}");
            excluded += 1;
        }
    }
    assert_eq!(excluded, RAIM_EPOCHS);
    compare_velocity("spp_raim_vel_fault.pos", &results, &lines, &earlier);
}

/// The runs with another Doppler error: the option file, the `.pos` file and the value of
/// the option (Hz).
const DOPPLER_RUNS: [(&str, &str, f64); 2] = [
    ("spp_doppler.conf", "spp_doppler_str1.pos", 10.0),
    ("spp_doppler_zero.conf", "spp_doppler_zero_str1.pos", 0.0),
];

/// The options that the option file module reads from a stored option file, with the systems
/// of the runs. The Doppler error of the file is `value`.
fn doppler_options(conf: &str, value: f64) -> SppOptions {
    let (set, _) = read_options_file(testdata("reference").join(conf)).unwrap();
    let (mut options, unsupported) = set.spp_options();
    assert_eq!(unsupported, [], "{conf}");
    assert_eq!(options.doppler_error, value, "{conf}");
    options.systems = SYSTEMS.to_vec();
    options
}

/// Position, velocity and deviations of the clean hour agree with the run with the Doppler
/// error of `conf` in every epoch.
fn assert_doppler_run((conf, pos, value): (&str, &str, f64)) {
    let lines = read_velocity_lines(pos);
    assert_eq!(lines.len(), CLEAN_EPOCHS);
    let mut spp = Spp::new(doppler_options(conf, value));
    let results: Vec<_> = clean_epochs()
        .iter()
        .map(|epoch| spp.solve(epoch, nav()))
        .collect();
    compare_velocity(pos, &results, &lines, &pos_lines("spp_multi_str1.pos"));
}

#[test]
fn doppler_error_equals_c() {
    assert_doppler_run(DOPPLER_RUNS[0]);
}

/// With the value 0 each range rate has one deviation, so the velocity changes too.
#[test]
fn doppler_error_of_zero_equals_c() {
    assert_doppler_run(DOPPLER_RUNS[1]);
}

/// The single point position of the RTK engine takes the Doppler error of its options. With
/// no base record, `output_single` and no dynamics the velocity of the solution is the one
/// of the single point position.
#[test]
fn rtk_gives_the_doppler_error_to_its_single_position() {
    for (conf, pos, value) in DOPPLER_RUNS {
        let options = doppler_options(conf, value);
        let mut solutions = rtk_single_positions(options, clean_epochs(), conf);
        // The base record has the time of the rover record, so the age is 0; the line of
        // the run with no base station has no age.
        for (index, solution) in solutions.iter_mut().enumerate() {
            assert_eq!(solution.age.take(), Some(0.0), "epoch {index}");
        }
        let results: Vec<_> = solutions.into_iter().map(Ok).collect();
        let lines = read_velocity_lines(pos);
        compare_velocity(pos, &results, &lines, &pos_lines("spp_multi_str1.pos"));
    }
}

/// Each run with another Doppler error differs from the run with the default one in every
/// line, so an engine that leaves the option out fails its comparison.
#[test]
fn doppler_runs_change_every_line() {
    let solution_lines = |name: &str| -> Vec<String> {
        let text = read_reference_text(name);
        let lines = text.lines().filter(|line| !line.starts_with('%'));
        lines.map(str::to_string).collect()
    };
    let default = solution_lines("spp_vel_str1.pos");
    assert_eq!(default.len(), CLEAN_EPOCHS);
    for (_, pos, _) in DOPPLER_RUNS {
        let changed = solution_lines(pos);
        assert_eq!(changed.len(), CLEAN_EPOCHS, "{pos}");
        let differing = default.iter().zip(&changed).filter(|(a, b)| a != b).count();
        assert_eq!(differing, CLEAN_EPOCHS, "{pos}");
    }
}

/// Number of epochs of the runs of the velocity in XYZ and in degrees, minutes and
/// seconds: up to 00:04:30 (`commands.txt`, section 39).
const FORM_EPOCHS: usize = 10;

/// The solutions of the first epochs written with the velocity in XYZ and in degrees,
/// minutes and seconds, against `pos_form_vel_xyz.pos` and `pos_form_vel_dms.pos`: the
/// whole text in a release build on macOS ARM64. Elsewhere the header lines are equal and
/// each field with decimals is at most one print step away.
#[test]
fn the_written_velocity_columns_are_those_of_c() {
    let results = run(false, &clean_epochs()[..FORM_EPOCHS]);
    let solutions: Vec<Solution> = results.into_iter().map(|result| result.unwrap()).collect();
    let mut xyz = PosOptions::default();
    (xyz.form, xyz.velocity) = (PosForm::Ecef, true);
    let mut dms = PosOptions::default();
    (dms.angle_form, dms.velocity) = (PosAngleForm::DegreesMinutesSeconds, true);
    for (name, options) in [("pos_form_vel_xyz.pos", xyz), ("pos_form_vel_dms.pos", dms)] {
        let path = testdata("reference").join(name);
        let text = std::fs::read_to_string(path).unwrap();
        let header = header_of(&text);
        let mut writer = PosWriter::with_options(Vec::new(), header.as_ref(), &options).unwrap();
        for solution in &solutions {
            writer.write(solution).unwrap();
        }
        let ours = String::from_utf8(writer.into_inner()).unwrap();
        assert_eq!(ours.lines().count(), text.lines().count(), "{name}");
        let lines = || ours.lines().zip(text.lines());
        let equal = lines().filter(|(a, b)| a == b).count();
        println!("{name}: equal lines: {equal} of {}", text.lines().count());
        if STORED_OUTPUT_HOST && !cfg!(debug_assertions) {
            assert_eq!(ours, text, "{name}");
        }
        for (ours, theirs) in lines() {
            assert!(
                ours == theirs || !theirs.starts_with('%') && within_one_step(ours, theirs),
                "{name}:\nours   {ours:?}\ntheirs {theirs:?}"
            );
        }
    }
}

/// Whether two solution lines have the same fields, where a field with decimals may be
/// one print step of the second line away.
fn within_one_step(ours: &str, theirs: &str) -> bool {
    let fields =
        |line: &str| -> Vec<String> { line.split_whitespace().map(str::to_string).collect() };
    let (ours, theirs) = (fields(ours), fields(theirs));
    ours.len() == theirs.len()
        && ours.iter().zip(&theirs).all(|(ours, theirs)| {
            let Some((_, decimals)) = theirs.split_once('.') else {
                return ours == theirs;
            };
            // Half a step more covers the rounding of the parse.
            let bound = 1.5 * 10_f64.powi(-(decimals.len() as i32));
            match (ours.parse::<f64>(), theirs.parse::<f64>()) {
                (Ok(a), Ok(b)) => (a - b).abs() < bound,
                _ => ours == theirs,
            }
        })
}

/// The error that the Doppler of the other code gets (Hz): 1000 Hz is about 190 m/s at the GPS
/// L1 frequency, so a use of it moves the velocity far above any bound of this file.
const OTHER_CODE_DOPPLER_OFFSET_HZ: f64 = 1000.0;

/// A solution of the first epoch of the clean hour with a fresh engine (the start is the
/// origin, as in C).
fn solve_first_epoch(epoch: &ObsEpoch) -> Solution {
    let mut options = SppOptions::default();
    options.systems = SYSTEMS.to_vec();
    Spp::new(options).solve(epoch, nav()).expect("a solution")
}

/// The Doppler of a record is the one of the code that the code selection of the epoch gives
/// (`SatObs::doppler`; test `o1_doppler_with_a_selection_is_the_one_of_the_selected_code` of
/// `obs.rs`), also in the engine: `Spp::solve` passes the selection of the epoch. A record
/// whose selected code has a pseudorange and no Doppler, and whose other code of the
/// frequency index 0 has a Doppler that is far off, gives no row (the Doppler of the record
/// stays 0 from the reset of the record, and the Doppler residual step skips the record). The
/// expected velocity is the one of the same epoch without any Doppler of that record.
#[test]
fn a_doppler_of_another_code_than_the_selected_one_is_not_used() {
    let epoch = &clean_epochs()[0];
    let selection = epoch.code_selection.as_ref().expect("a code selection");
    let selected = selection.code(System::Gps, 0).expect("a selected code");
    let other = Code::L1W;
    // Premises: the other code is another code of the index 0 of GPS.
    assert_ne!(selected, other);
    assert_eq!(other.frequency_index(System::Gps), Some(0));
    // The epoch without the Doppler of the selected code of one record.
    let without_doppler = |index: usize| {
        let mut without = epoch.clone();
        for signal in &mut without.satellites[index].signals {
            if signal.code == selected {
                signal.doppler = None;
            }
        }
        without
    };
    // The record: a GPS satellite whose selected code has a pseudorange and a Doppler, whose
    // other code has no Doppler, and that the velocity uses (without its Doppler the velocity
    // changes).
    let full = solve_first_epoch(epoch);
    let index = (0..epoch.satellites.len())
        .find(|&index| {
            let sat = &epoch.satellites[index];
            sat.satellite.system() == System::Gps
                && sat
                    .signals
                    .iter()
                    .all(|signal| signal.code != other || signal.doppler.is_none())
                && sat.signals.iter().any(|signal| {
                    signal.code == selected
                        && signal.pseudorange.is_some()
                        && signal.doppler.is_some()
                })
                && solve_first_epoch(&without_doppler(index)).velocity != full.velocity
        })
        .expect("a GPS record that the velocity uses");
    let original = epoch.satellites[index]
        .signals
        .iter()
        .find(|signal| signal.code == selected)
        .and_then(|signal| signal.doppler)
        .expect("a Doppler");
    let without = without_doppler(index);
    // The same epoch with a far-off Doppler of the other code and none of the selected code.
    let mut with_other = without.clone();
    let far_off = original + OTHER_CODE_DOPPLER_OFFSET_HZ;
    let signals = &mut with_other.satellites[index].signals;
    if let Some(signal) = signals.iter_mut().find(|signal| signal.code == other) {
        signal.doppler = Some(far_off);
    } else {
        let mut extra = signals[0].clone();
        extra.code = other;
        extra.pseudorange = None;
        extra.phase = None;
        extra.doppler = Some(far_off);
        signals.push(extra);
    }
    // Premises: with the selection the record has no Doppler; without it the far-off value.
    let record = &with_other.satellites[index];
    assert_eq!(record.doppler(0, Some(selection)), None);
    assert_eq!(record.doppler(0, None), Some((other, far_off)));
    assert!(record.pseudorange(0, Some(selection)).is_some());
    // Premise: the position uses the record in all three runs (the same count); the velocity
    // uses it in the first (chosen above).
    let removed = solve_first_epoch(&without);
    let extra_code = solve_first_epoch(&with_other);
    assert_eq!(full.satellites, removed.satellites);
    assert_eq!(full.satellites, extra_code.satellites);
    assert!(full.velocity.is_some() && removed.velocity.is_some());
    assert_ne!(full.velocity, removed.velocity);
    // The far-off Doppler of the other code is not used.
    assert_eq!(extra_code.velocity, removed.velocity);
}
