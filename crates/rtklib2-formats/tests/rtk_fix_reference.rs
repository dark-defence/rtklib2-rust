//! Comparison of the integer ambiguity resolution of the RTK engine with the stored output of
//! the C program `rnx2rtkp` built from the reference commit.
//!
//! Source of the expected values: the stored files of the runs with integer ambiguities in
//! `testdata/reference` (option file, `.pos` file, trace extract, status file), described in
//! `testdata/reference/commands.txt`, section 38, and the input files of section 14.

mod common;

mod rtk_harness;

use common::{conf_entries, read_rtk_run_file};
use rtk_harness::ambiguity_options;
use rtklib2_core::rtk::{AmbiguityMode, AmbiguityOptions, GlonassAmbiguity};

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
