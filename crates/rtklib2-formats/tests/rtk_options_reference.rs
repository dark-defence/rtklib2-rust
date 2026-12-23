//! Comparison of the RTK engine with the signal strength weight, the receiver error term,
//! the SNR mask and the satellite lists against the stored output of the C program `rnx2rtkp` built from the
//! reference commit.
//!
//! Source of the expected values: `testdata/reference/rtk_multi_snr.pos`,
//! `rtk_multi_mask_rover.pos`, `rtk_multi_mask_base.pos`, `rtk_multi_exclude.pos` and
//! `rtk_multi_std.pos`, each made with the option file of the same name, and the run `rtk_multi_static` with the
//! option file that they change. The runs are described in
//! `testdata/reference/commands.txt`, sections 14 and 37.
//!
//! Rule RT: on macOS on ARM64 in a build without debug assertions every solution line must
//! be the whole text of the stored line (`check_whole_c_text`).

mod common;

mod rtk_harness;

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, RTK_OPTION_RUNS, assert_rtk_pos_line, conf_entries,
    parse_pos_lines, print_largest, read_rtk_run_file,
};
use rtk_harness::{
    check_whole_c_text, pair_options, pos_solution_text_lines, read_rtk_run, run_engine,
};
use rtklib2_core::spp::{Solution, SolutionStatus};

/// Number of epochs of the observation files.
const EPOCHS: usize = 120;

/// The run that the option runs change.
const DEFAULT_RUN: &str = "multi_static";

/// Every epoch of the run `name` gives a float solution whose line agrees with the stored
/// line (week, Q, ns, age, ratio, time, position and the six deviations), and rule RT holds.
fn check_option_run(name: &str) {
    let run = read_rtk_run(name);
    let lines = parse_pos_lines(&read_rtk_run_file(name, ".pos"));
    assert_eq!(lines.len(), EPOCHS, "{name}");
    let outcome = run_engine(&run, pair_options(&run));
    assert_eq!(outcome.results.len(), EPOCHS, "{name}");
    let mut largest = Largest::default();
    let mut solutions: Vec<&Solution> = Vec::new();
    for (index, (result, line)) in outcome.results.iter().zip(&lines).enumerate() {
        let solution = result
            .as_ref()
            .unwrap_or_else(|error| panic!("{name}: epoch {index}: {error:?}"));
        assert_eq!(solution.status, SolutionStatus::Float, "{name}: {index}");
        assert_rtk_pos_line(
            &format!("{name}: "),
            index,
            solution,
            line,
            &mut largest,
            POSITION_BOUND,
            DEVIATION_BOUND,
        );
        solutions.push(solution);
    }
    print_largest(&largest);
    check_whole_c_text(name, &solutions);
}

#[test]
fn rtk_snr_weight_equals_c() {
    check_option_run("multi_snr");
}

#[test]
fn rtk_snr_mask_of_the_rover_equals_c() {
    check_option_run("multi_mask_rover");
}

#[test]
fn rtk_snr_mask_of_the_base_equals_c() {
    check_option_run("multi_mask_base");
}

#[test]
fn rtk_excluded_and_forced_satellites_equal_c() {
    check_option_run("multi_exclude");
}

#[test]
fn rtk_receiver_error_equals_c() {
    check_option_run("multi_std");
}

/// Each option run has 120 lines with Q 2, its option file differs from the one of the run
/// `multi_static` in the keys below only, and every line differs from the line of that run,
/// so an engine that leaves an option out fails the comparison with its run.
#[test]
fn rtk_option_runs_have_the_recorded_lines() {
    let changed_keys: [(&str, &[&str]); 5] = [
        ("multi_snr", &["stats-snrmax", "stats-errsnr"]),
        (
            "multi_mask_rover",
            &["pos1-snrmask_r", "pos1-snrmask_L1", "pos1-snrmask_L2"],
        ),
        (
            "multi_mask_base",
            &["pos1-snrmask_b", "pos1-snrmask_L1", "pos1-snrmask_L2"],
        ),
        ("multi_exclude", &["pos1-exclsats"]),
        ("multi_std", &["stats-errrcv"]),
    ];
    assert_eq!(changed_keys.map(|(name, _)| name), RTK_OPTION_RUNS);
    let conf = |name: &str| conf_entries(&read_rtk_run_file(name, ".conf"));
    let default_conf = conf(DEFAULT_RUN);
    let default_text = read_rtk_run_file(DEFAULT_RUN, ".pos");
    let default_lines = pos_solution_text_lines(&default_text);
    assert_eq!(default_lines.len(), EPOCHS);
    for (name, keys) in changed_keys {
        let differing_keys: Vec<String> = conf(name)
            .into_iter()
            .filter(|entry| !default_conf.contains(entry))
            .map(|(key, _)| key)
            .collect();
        assert_eq!(differing_keys, keys, "{name}");
        assert!(conf(name).len() >= default_conf.len(), "{name}");
        let text = read_rtk_run_file(name, ".pos");
        let lines = pos_solution_text_lines(&text);
        assert_eq!(lines.len(), EPOCHS, "{name}");
        for line in parse_pos_lines(&text) {
            assert_eq!(line.q, 2, "{name}");
        }
        let differing = default_lines.iter().zip(&lines).filter(|(a, b)| a != b);
        assert_eq!(differing.count(), EPOCHS, "{name}");
    }
}
