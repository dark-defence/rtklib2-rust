//! Comparison of the integer ambiguity resolution of the RTK engine with the stored output of
//! the C program `rnx2rtkp` built from the reference commit.
//!
//! Source of the expected values: the stored files of the runs with integer ambiguities in
//! `testdata/reference` (option file, `.pos` file, trace extract, status file), described in
//! `testdata/reference/commands.txt`, section 38, and the input files of section 14.

mod common;

mod rtk_harness;

use common::{
    Largest, POSITION_BOUND, RTK_FIX_RUNS, RTK_FIXED_DEVIATION_BOUND,
    RTK_KINEMATIC_DEVIATION_BOUND, RTK_RATIO_BOUND, assert_pos_values, conf_entries,
    parse_pos_lines, print_largest, read_rtk_run_file,
};
use rtk_harness::{ambiguity_options, check_whole_c_text, pair_options, read_rtk_run, run_engine};
use rtklib2_core::rtk::{AmbiguityMode, AmbiguityOptions, GlonassAmbiguity};
use rtklib2_core::spp::{Solution, SolutionStatus};

/// Number of solution lines of each run of `RTK_FIX_RUNS`, and how many of them are fixed.
const LINES: [(usize, usize); 2] = [(115, 111), (115, 111)];

/// Each epoch of the run `name` gives the stored line: week, time, Q, ns, age, ratio,
/// position and deviations within their bounds, and the whole text where rule RT holds.
fn check_run(name: &str, lines_wanted: usize, fixed_wanted: usize) {
    let run = read_rtk_run(name);
    let lines = parse_pos_lines(&read_rtk_run_file(name, ".pos"));
    let outcome = run_engine(&run, pair_options(&run));
    let solutions: Vec<&Solution> = outcome
        .results
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .collect();
    assert_eq!(lines.len(), lines_wanted, "{name}");
    assert_eq!(solutions.len(), lines_wanted, "{name}");
    let (mut fixed, mut largest, mut largest_ratio) = (0, Largest::default(), 0.0_f64);
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        let is_fixed = solution.status == SolutionStatus::Fix;
        fixed += usize::from(is_fixed);
        let deviation_bound = if is_fixed {
            RTK_FIXED_DEVIATION_BOUND
        } else {
            RTK_KINEMATIC_DEVIATION_BOUND
        };
        assert_pos_values(
            &format!("{name}: "),
            index,
            solution,
            line,
            &mut largest,
            POSITION_BOUND,
            deviation_bound,
        );
        let age = solution.age.expect("an age");
        assert_eq!(
            format!("{age:.2}"),
            format!("{:.2}", line.age),
            "{name}: {index}"
        );
        let ratio = solution.ratio.unwrap_or(0.0);
        let difference = (ratio - line.ratio).abs();
        largest_ratio = largest_ratio.max(difference);
        assert!(
            difference <= RTK_RATIO_BOUND,
            "{name}: epoch {index}: ratio {ratio}"
        );
    }
    print_largest(&largest);
    println!("{name}: largest ratio difference {largest_ratio:.3}");
    assert_eq!(fixed, fixed_wanted, "{name}: fixed epochs");
    check_whole_c_text(name, &solutions);
}

#[test]
fn fixed_solutions_agree_with_the_stored_lines() {
    for (name, (lines, fixed)) in RTK_FIX_RUNS.iter().zip(LINES) {
        check_run(name, lines, fixed);
    }
}

/// The options of the integer search of the stored option file of the run `name`.
fn file_options(name: &str) -> AmbiguityOptions {
    ambiguity_options(&conf_entries(&read_rtk_run_file(name, ".conf")))
}

/// The harness takes each key of an option file with integer ambiguities.
#[test]
fn harness_reads_the_keys_of_the_option_files() {
    let cont = file_options("gps_ar_cont");
    let mut expected = AmbiguityOptions::default();
    expected.mode = AmbiguityMode::Continuous;
    expected.glonass = GlonassAmbiguity::Off;
    assert_eq!(cont, expected);
    let part = file_options("multi_ar_part");
    assert_eq!(part.mode, AmbiguityMode::Continuous);
    assert_eq!(part.glonass, GlonassAmbiguity::On);
    assert!(part.beidou);
    assert!(!part.filter_new_satellites);
    assert_eq!(part.ratio_threshold, 5.7);
    assert_eq!(part.ratio_threshold_min, 2.0);
    assert_eq!(part.ratio_threshold_max, 2.17);
    assert_eq!(part.elevation_mask, 15.5_f64.to_radians());
    assert_eq!(part.min_fixed_satellites, 45);
    assert_eq!(part.min_drop_pairs, 46);
    assert_eq!(part.min_fixed_epochs, 20);
}

/// An option file of a float run gives the mode off.
#[test]
fn harness_gives_mode_off_for_a_float_run() {
    assert_eq!(file_options("gps_nodyn").mode, AmbiguityMode::Off);
}

/// A mode that the engine does not have stops the harness with its name.
#[test]
#[should_panic(expected = "pos2-armode \"instantaneous\"")]
fn harness_refuses_a_mode_that_the_engine_does_not_have() {
    file_options("gps_ar_inst");
}
