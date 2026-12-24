//! The RTK engine with antenna corrections against the stored output of the C program.
//!
//! Source of every expected value: the C program `rnx2rtkp` built from the reference commit
//! and the runs of `testdata/reference/commands.txt` (section 42; the folder `stable` of
//! section 45 where it has the file).
//!
//! In a release build on macOS ARM64 every solution line must equal the C text. In every
//! other build a line must have the time, status, number of satellites and age of C and lie
//! within one print step of its position and deviations.

mod common;
mod rtk_harness;

use common::{DEVIATION_BOUND, parse_pos_lines, read_stable_or_original_text};
use rtk_harness::{check_post_lines, read_post_run, solve_post_run};

const GPS: [&str; 3] = [
    "rinex/07590920.05o",
    "rinex/30400920.05o",
    "rinex/07590920.05n",
];
const MULTI: [&str; 3] = [
    "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR100AUS_R_20263000000_01D_MN.rnx",
];

/// Runs `post_<name>.conf` and checks it against `post_<name>.pos`, which must have `lines`
/// solution lines, `fixed` of them with a fixed solution.
fn check(name: &str, inputs: [&str; 3], lines: usize, fixed: usize) {
    let text = read_stable_or_original_text(&format!("post_{name}.pos"));
    let c = parse_pos_lines(&text);
    assert_eq!(c.len(), lines, "{name}: lines of the C file");
    assert_eq!(
        c.iter().filter(|line| line.q == 1).count(),
        fixed,
        "{name}: fixed lines of the C file"
    );
    let (run, direction) = read_post_run(name, inputs, None);
    let solutions = solve_post_run(&run, direction);
    check_post_lines(name, &text, &solutions, DEVIATION_BOUND);
}

/// Offsets of two antenna models, names from the headers, five systems.
#[test]
fn offsets_of_two_antennas_with_names_from_the_headers() {
    check("ant_offset", MULTI, 120, 0);
}

/// The phase center variation and the integer search.
#[test]
fn variation_with_an_integer_search() {
    check("ant_pcv", MULTI, 120, 118);
}

/// The delta of the header counts with no antenna of the file.
#[test]
fn delta_of_the_header_without_an_antenna() {
    check("ant_star", MULTI, 120, 0);
}

/// Antenna names and deltas of the options, the L5 phase center and an unknown radome.
#[test]
fn names_and_deltas_of_the_options() {
    check("ant_name", MULTI, 120, 0);
}

/// A file of the NGS format, with a blank radome.
#[test]
fn antennas_of_an_ngs_file() {
    check("ant_ngs", GPS, 120, 0);
}
