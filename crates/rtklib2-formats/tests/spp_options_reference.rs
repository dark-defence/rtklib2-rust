//! Comparison of the weight and satellite selection options of the single point
//! positioning with the stored output of the C program `rnx2rtkp` built from the reference
//! commit.
//!
//! Source of the expected values: `testdata/reference/spp_snr_str1.pos`,
//! `spp_errors_str1.pos`, `spp_std_str1.pos`, `spp_live_weight_str1.pos`,
//! `spp_mask_str1.pos` and `spp_exclude_str1.pos`, each made with the option file of the
//! same name without `_str1` (`spp_snr.conf`, `spp_errors.conf`, `spp_std.conf`,
//! `spp_live_weight.conf`, `spp_mask.conf`, `spp_exclude.conf`), and the run with the
//! default options, `testdata/reference/spp_multi_str1.pos`. The runs are described in
//! `testdata/reference/commands.txt`, sections 9, 37 and 41. The data is the station STR1
//! and the systems of `-sys G,R,E,J,C`.
//!
//! The options are read from the stored option files, by a reader of this test and by
//! the option file module of this crate.

mod common;

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, assert_pos_values, conf_entries, parse_pos_lines,
    print_largest, read_reference_text, satellite_lists, snr_mask_row, str1_epochs, str1_nav,
    testdata,
};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::rtk::{Rtk, RtkOptions};
use rtklib2_core::sat::System;
use rtklib2_core::spp::{SnrMask, Solution, SolutionStatus, Spp, SppOptions};
use rtklib2_formats::options::{OptionSet, read_options, read_options_file};

/// Number of epochs of the observation file.
const EPOCHS: usize = 120;

/// The systems of the runs: `-sys G,R,E,J,C`.
const SYSTEMS: [System; 5] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
];

/// The weight option runs: the option file and the `.pos` file of each.
const WEIGHT_RUNS: [(&str, &str); 4] = [
    ("spp_snr.conf", "spp_snr_str1.pos"),
    ("spp_errors.conf", "spp_errors_str1.pos"),
    ("spp_std.conf", "spp_std_str1.pos"),
    ("spp_live_weight.conf", "spp_live_weight_str1.pos"),
];

/// The SNR mask and satellite list runs.
const SELECTION_RUNS: [(&str, &str); 2] = [
    ("spp_mask.conf", "spp_mask_str1.pos"),
    ("spp_exclude.conf", "spp_exclude_str1.pos"),
];

/// The options of a stored option file over the defaults, with the systems of the runs. A
/// key that this function does not know is an error.
fn options_of(conf: &str) -> SppOptions {
    let mut options = SppOptions::default();
    options.systems = SYSTEMS.to_vec();
    let mut mask_on = false;
    let mut levels = [[0.0; 9]; 4];
    for (key, value) in conf_entries(&read_reference_text(conf)) {
        let number = || -> f64 {
            value
                .parse()
                .unwrap_or_else(|_| panic!("{key} {value:?} is not a number"))
        };
        match key.as_str() {
            // The time format of the output only.
            "out-timeform" => {}
            "stats-eratio1" => options.error_ratio = number(),
            "stats-errphase" => options.phase_error = number(),
            "stats-errphaseel" => options.phase_error_elevation = number(),
            "stats-snrmax" => options.snr_max = number(),
            "stats-errsnr" => options.snr_error = number(),
            "stats-errrcv" => options.receiver_error = number(),
            "pos1-snrmask_r" => mask_on = value == "on",
            "pos1-snrmask_L1" => levels[0] = snr_mask_row(&value),
            "pos1-exclsats" => {
                (options.excluded_satellites, options.included_satellites) =
                    satellite_lists(&value);
            }
            other => panic!("unknown key {other:?} in {conf}"),
        }
    }
    if mask_on {
        options.snr_mask = Some(SnrMask::try_new(levels).expect("finite levels"));
    }
    options
}

/// The option file module gives the options that this test reads from each file, apart
/// from the systems, which the command of each run names.
#[test]
fn option_set_gives_the_options_of_each_file() {
    for (conf, _) in WEIGHT_RUNS.into_iter().chain(SELECTION_RUNS) {
        let (set, _) = read_options_file(testdata("reference").join(conf)).unwrap();
        let (mut options, unsupported) = set.spp_options();
        assert_eq!(unsupported, [], "{conf}");
        options.systems = SYSTEMS.to_vec();
        assert_eq!(options, options_of(conf), "{conf}");
    }
}

/// The way back: the options of each stored file, set in a set, written and read,
/// are equal again.
#[test]
fn options_of_each_file_come_back_from_a_written_set() {
    for (conf, _) in WEIGHT_RUNS.into_iter().chain(SELECTION_RUNS) {
        let options = options_of(conf);
        let mut set = OptionSet::default();
        set.set_spp_options(&options);
        let mut file = Vec::new();
        set.write(&mut file, "way back").unwrap();
        let (set, notes) = read_options(&file[..]).unwrap();
        assert_eq!(notes, [], "{conf}");
        assert_eq!(set.spp_options(), (options, Vec::new()), "{conf}");
    }
}

/// The solutions agree with every line of the `.pos` file: Q, `ns`, time, position and the
/// six deviations. Each solution has the age `age` and no ratio; each line prints 0 for both.
fn assert_all_lines(name: &str, solutions: &[Solution], age: Option<f64>) {
    let lines = parse_pos_lines(&read_reference_text(name));
    assert_eq!(lines.len(), EPOCHS, "{name}");
    assert_eq!(solutions.len(), EPOCHS, "{name}");
    let mut largest = Largest::default();
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        assert_pos_values(
            &format!("{name}: "),
            index,
            solution,
            line,
            &mut largest,
            POSITION_BOUND,
            DEVIATION_BOUND,
        );
        assert_eq!((solution.age, solution.ratio), (age, None), "epoch {index}");
        assert_eq!((line.age, line.ratio), (0.0, 0.0), "epoch {index}");
    }
    println!("{name}: compared epochs: {}", solutions.len());
    print_largest(&largest);
}

/// One `Spp` over the epochs in order.
fn solve_all(options: SppOptions) -> Vec<Solution> {
    let nav = str1_nav();
    let mut spp = Spp::new(options);
    str1_epochs()
        .iter()
        .enumerate()
        .map(|(index, epoch)| {
            spp.solve(epoch, &nav)
                .unwrap_or_else(|error| panic!("epoch {index}: {error:?}"))
        })
        .collect()
}

#[test]
fn snr_weight_equals_c() {
    let options = options_of("spp_snr.conf");
    assert!(options.snr_error > 0.0);
    assert_all_lines("spp_snr_str1.pos", &solve_all(options), None);
}

/// The signal strength weight that the desktop program `rtklib2-gui` uses when its box is
/// on.
#[test]
fn live_weight_equals_c() {
    let options = options_of("spp_live_weight.conf");
    assert_eq!(options.snr_error, 0.01);
    assert_all_lines("spp_live_weight_str1.pos", &solve_all(options), None);
}

#[test]
fn error_model_equals_c() {
    let options = options_of("spp_errors.conf");
    assert_ne!(options.error_ratio, SppOptions::default().error_ratio);
    assert_all_lines("spp_errors_str1.pos", &solve_all(options), None);
}

#[test]
fn receiver_error_equals_c() {
    let options = options_of("spp_std.conf");
    assert!(options.receiver_error > 0.0);
    assert_all_lines("spp_std_str1.pos", &solve_all(options), None);
}

#[test]
fn snr_mask_equals_c() {
    let options = options_of("spp_mask.conf");
    assert!(options.snr_mask.is_some());
    assert_all_lines("spp_mask_str1.pos", &solve_all(options), None);
}

#[test]
fn excluded_and_forced_satellites_equal_c() {
    let options = options_of("spp_exclude.conf");
    assert!(!options.excluded_satellites.is_empty());
    assert!(!options.included_satellites.is_empty());
    assert_all_lines("spp_exclude_str1.pos", &solve_all(options), None);
}

/// The solutions of an [`Rtk`] engine with the options of a stored option file, no base
/// record, `output_single` and no dynamics.
fn rtk_single_positions(conf: &str) -> Vec<Solution> {
    let nav = str1_nav();
    let single = options_of(conf);
    let mut options = RtkOptions::default();
    options.systems = single.systems.clone();
    options.dynamics = false;
    options.output_single = true;
    options.error_ratio[0] = single.error_ratio;
    options.phase_error = single.phase_error;
    options.phase_error_elevation = single.phase_error_elevation;
    options.snr_max = single.snr_max;
    options.snr_error = single.snr_error;
    options.receiver_error = single.receiver_error;
    options.snr_mask_rover = single.snr_mask.is_some();
    options.snr_mask = single.snr_mask.unwrap_or_default();
    options.excluded_satellites = single.excluded_satellites;
    options.included_satellites = single.included_satellites;
    let mut rtk = Rtk::new(options).expect("valid options");
    // Any position: there is no base record.
    let base_position = EcefPosition::from_raw([6_378_137.0, 0.0, 0.0]);
    str1_epochs()
        .iter()
        .enumerate()
        .map(|(index, rover)| {
            let base = ObsEpoch {
                time: rover.time,
                satellites: Vec::new(),
                code_selection: None,
            };
            let solution = rtk
                .solve(rover, &base, &base_position, &nav)
                .unwrap_or_else(|error| panic!("{conf}: epoch {index}: {error:?}"));
            assert_eq!(solution.status, SolutionStatus::Single, "epoch {index}");
            solution
        })
        .collect()
}

/// The single point position of the RTK engine takes the error model of its options. With
/// no base record and `output_single` every epoch is the single point solution, and
/// without dynamics the engine does not smooth it, so the lines of the runs with `-p 0`
/// hold.
#[test]
fn rtk_gives_the_error_model_to_its_single_position() {
    for (conf, pos) in WEIGHT_RUNS {
        // The base record has the time of the rover record, so the age is 0.
        assert_all_lines(pos, &rtk_single_positions(conf), Some(0.0));
    }
}

/// Each option run differs from the run with the default options in every epoch, so an
/// engine that leaves an option out fails the comparison with its run.
#[test]
fn option_runs_change_every_line() {
    let solution_lines = |name: &str| -> Vec<String> {
        read_reference_text(name)
            .lines()
            .filter(|line| !line.starts_with('%'))
            .map(str::to_string)
            .collect()
    };
    let default = solution_lines("spp_multi_str1.pos");
    assert_eq!(default.len(), EPOCHS);
    for (_, pos) in WEIGHT_RUNS.into_iter().chain(SELECTION_RUNS) {
        let changed = solution_lines(pos);
        assert_eq!(changed.len(), EPOCHS, "{pos}");
        let differing = default.iter().zip(&changed).filter(|(a, b)| a != b).count();
        assert_eq!(differing, EPOCHS, "{pos}");
    }
}

/// The single point position of the RTK engine takes the mask of the rover and the
/// satellite lists of its options. With no base record and `output_single` every epoch is
/// the single point solution, so the lines of the runs with `-p 0` hold.
#[test]
fn rtk_gives_mask_and_satellites_to_its_single_position() {
    for (conf, pos) in SELECTION_RUNS {
        assert_all_lines(pos, &rtk_single_positions(conf), Some(0.0));
    }
}
