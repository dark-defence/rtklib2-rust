//! The passes of `rtklib2_core::post::process` against the stored output of the C program:
//! forward, backward and combined runs, with and without time interpolation of the base.
//!
//! Source of every expected value: the C program `rnx2rtkp` built from the reference commit
//! and the runs of `testdata/reference/commands.txt` (sections 42, 47 and 67). The folder
//! `stable` holds the files of the same program with one changed function (section 45);
//! those files count where they exist.
//!
//! In a release build on macOS ARM64 every solution line must equal the C text. In every
//! other build a line must have the time, status and number of satellites of C and lie
//! within the bounds of the other RTK tests. Each test prints the number of equal lines.
//!
//! Each run against a C file takes its options and its direction from
//! `OptionSet::post_options` of the stored option file. These options are also compared with
//! those that the test reads from the same file by code of its own.

mod common;
mod rtk_harness;

use std::ops::ControlFlow;

use rtklib2_core::coord::{EcefPosition, EcefVector, ecef_to_enu, ecef_to_geodetic};
use rtklib2_core::obs::TimeMark;
use rtklib2_core::post::{Direction, PostInput, PostMethod, PostOptions, PostPass, process};
use rtklib2_core::rtk::RtkMode;
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_core::time::Time;
use rtklib2_formats::options::{OptionSet, read_options_file};
use rtklib2_formats::pos::PosWriter;
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};

use common::{
    BASE_LINE_DEVIATION_BOUND, DEVIATION_BOUND, RTK_RATIO_BOUND, assert_printed_position,
    parse_pos_lines, read_stable_or_original_text, testdata,
};
use rtk_harness::{
    WHOLE_C_TEXT_RULE, check_post_lines, pair_options, pos_solution_text_lines, read_post_run,
    read_post_run_step, read_rtk_run, run_engine, solve_post_run,
};

const GPS: [&str; 3] = [
    "rinex/07590920.05o",
    "rinex/30400920.05o",
    "rinex/07590920.05n",
];
const GPS60: [&str; 3] = [
    "rinex/07590920.05o",
    "rinex/30400920_60s.05o",
    "rinex/07590920.05n",
];
const MULTI: [&str; 3] = [
    "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR200AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR100AUS_R_20263000000_01D_MN.rnx",
];
const MULTI60: [&str; 3] = [
    "rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx",
    "rinex/STR200AUS_60s_gps.rnx",
    "rinex/STR100AUS_R_20263000000_01D_MN.rnx",
];

/// One run of the C program of `commands.txt`.
struct PostCase {
    name: &'static str,
    inputs: [&'static str; 3],
    /// The end of the span of the option `-te`, as a time of the GPS week.
    end: Option<(i32, f64)>,
    /// The step of the epochs (s) of the option `-ti`.
    step: Option<f64>,
    /// The number of solution lines of the C file.
    lines: usize,
}

const fn case(name: &'static str, inputs: [&'static str; 3], lines: usize) -> PostCase {
    PostCase {
        name,
        inputs,
        end: None,
        step: None,
        lines,
    }
}

const BACK_FLOAT: PostCase = case("back_float", GPS, 115);
const BACK_FIX: PostCase = case("back_fix", GPS, 115);
const BACK_INTP: PostCase = case("back_intp", GPS60, 115);
/// `-te 2026/10/27 0:10:00`: GPS week 2442, 173400 s.
const fn tie(name: &'static str) -> PostCase {
    PostCase {
        name,
        inputs: MULTI60,
        end: Some((2442, 173_400.0)),
        step: None,
        lines: 21,
    }
}
const COMB_GAP_FORE: PostCase = case("comb_gap_fore", MULTI, 87);
const COMB_GAP_BACK: PostCase = case("comb_gap_back", MULTI, 92);
const COMB_FLOAT: PostCase = case("comb_float", GPS, 115);
const COMB_FIX: PostCase = case("comb_fix", GPS, 115);
const COMB_INTP: PostCase = case("comb_intp", GPS60, 115);
const COMB_MIXED: PostCase = case("comb_mixed", GPS, 115);
const KEEP_FLOAT: PostCase = case("keep_float", GPS, 115);
const KEEP_INTP: PostCase = case("keep_intp", GPS60, 115);
const KEEP_FIX: PostCase = case("keep_fix", GPS, 115);
/// The integer search with hold, and the check of the difference of the two directions.
const COMB_VALID: PostCase = case("comb_valid", MULTI, 120);
/// The C file has 92 lines; 6 epochs that the forward pass alone solved are lost there.
const COMB_GAP: PostCase = case("comb_gap", MULTI, 92);
/// One line for a static run, `-te` at 00:02:00 (`commands.txt`, section 42).
const fn one(name: &'static str) -> PostCase {
    PostCase {
        name,
        inputs: MULTI,
        end: Some((2442, 172_920.0)),
        step: None,
        lines: 1,
    }
}
const ONE_FORE: PostCase = one("one_fore");
const ONE_BACK: PostCase = one("one_back");
const ONE_COMB: PostCase = one("one_comb");
/// `-ti 1800`.
const FORM_ZTD: PostCase = PostCase {
    step: Some(1800.0),
    ..case("form_ztd", MULTI, 2)
};

/// Checks solutions against the C file of the run and prints the count of equal lines.
fn check_case(case: &PostCase, solutions: &[Solution]) {
    let name = case.name;
    let text = read_stable_or_original_text(&format!("post_{name}.pos"));
    let lines = parse_pos_lines(&text).len();
    assert_eq!(lines, case.lines, "{name}: lines of the C file");
    check_post_lines(name, &text, solutions, BASE_LINE_DEVIATION_BOUND);
}

/// The solutions of `case` with the options and the direction that `post_options` takes
/// from its option file, and the base position of that file.
fn solve_from_option_set(case: &PostCase) -> Vec<Solution> {
    let (run, _) = read_post_run_step(case.name, case.inputs, case.end, case.step);
    let set = option_set(case.name);
    let (options, unsupported) = set.post_options();
    assert_eq!(unsupported, [], "{}", case.name);
    let base_position = set.base_position().expect("a base position");
    let input = PostInput::relative(&run.rover, &run.base, base_position, &run.nav);
    let result = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("options");
    assert!(!result.stopped);
    result.solutions
}

/// Runs `case` with its option file and checks it.
fn check_run(case: &PostCase) -> Vec<Solution> {
    let solutions = solve_from_option_set(case);
    check_case(case, &solutions);
    solutions
}

fn assert_times_fall(solutions: &[Solution]) {
    assert!(
        solutions
            .windows(2)
            .all(|pair| pair[1].time - pair[0].time < 0.0)
    );
}

fn count_status(solutions: &[Solution], q: u8) -> usize {
    solutions.iter().filter(|s| s.status.q() == q).count()
}

#[test]
fn backward_float_run_is_that_of_c() {
    let solutions = check_run(&BACK_FLOAT);
    assert_times_fall(&solutions);
    assert_eq!(count_status(&solutions, 2), 115);
}

#[test]
fn backward_fix_run_is_that_of_c() {
    let solutions = check_run(&BACK_FIX);
    assert_times_fall(&solutions);
    assert_eq!(count_status(&solutions, 1), 109);
    assert_eq!(count_status(&solutions, 2), 6);
}

#[test]
fn backward_interpolated_base_run_is_that_of_c() {
    let solutions = check_run(&BACK_INTP);
    assert_times_fall(&solutions);
}

#[test]
fn forward_tie_takes_the_later_base_epoch() {
    let solutions = check_run(&tie("fore_tie"));
    let ages: Vec<f64> = solutions.iter().map(|s| s.age.expect("an age")).collect();
    assert!(ages.iter().all(|&age| age == 0.0 || age == -30.0));
    assert!(ages.contains(&-30.0));
}

#[test]
fn backward_tie_takes_the_earlier_base_epoch() {
    let solutions = check_run(&tie("back_tie"));
    assert_times_fall(&solutions);
    let ages: Vec<f64> = solutions.iter().map(|s| s.age.expect("an age")).collect();
    assert!(ages.iter().all(|&age| age == 0.0 || age == 30.0));
    assert!(ages.contains(&30.0));
}

#[test]
fn forward_run_with_a_high_mask_is_that_of_c() {
    check_run(&COMB_GAP_FORE);
}

#[test]
fn backward_run_with_a_high_mask_is_that_of_c() {
    let solutions = check_run(&COMB_GAP_BACK);
    assert_times_fall(&solutions);
}

#[test]
fn combined_float_run_is_that_of_c() {
    let solutions = check_run(&COMB_FLOAT);
    assert_eq!(count_status(&solutions, 2), 115);
}

#[test]
fn combined_fix_run_is_that_of_c() {
    let solutions = check_run(&COMB_FIX);
    assert_eq!(count_status(&solutions, 1), 115);
}

#[test]
fn combined_interpolated_base_run_is_that_of_c() {
    check_run(&COMB_INTP);
}

/// A run with float and single point solutions: the better status wins.
#[test]
fn combined_run_with_two_kinds_of_status_is_that_of_c() {
    let solutions = check_run(&COMB_MIXED);
    assert_eq!(count_status(&solutions, 2), 71);
    assert_eq!(count_status(&solutions, 4), 44);
}

#[test]
fn combined_run_that_keeps_the_filter_is_that_of_c() {
    check_run(&KEEP_FLOAT);
}

#[test]
fn interpolated_run_that_keeps_the_filter_is_that_of_c() {
    check_run(&KEEP_INTP);
}

#[test]
fn combined_fix_and_hold_run_that_keeps_the_filter_is_that_of_c() {
    let solutions = check_run(&KEEP_FIX);
    assert_eq!(count_status(&solutions, 1), 115);
}

/// The two directions of two epochs are too far apart to be one fixed solution: the lines
/// of these epochs have the status float.
#[test]
fn combined_run_that_checks_the_two_directions_is_that_of_c() {
    let solutions = check_run(&COMB_VALID);
    assert_eq!(count_status(&solutions, 1), 118);
    assert_eq!(count_status(&solutions, 2), 2);
}

/// Troposphere estimated with its gradients, ionosphere estimated, four frequencies and
/// GLONASS calibration, at a step of 1800 s. The options are those of the stored file.
#[test]
fn combined_run_with_estimated_troposphere_is_that_of_c() {
    check_run(&FORM_ZTD);
}

/// The solution lines of `solutions` in the form of `set`, with `base` as the origin of a
/// baseline.
fn written_lines(set: &OptionSet, base: EcefPosition, solutions: &[Solution]) -> Vec<String> {
    let mut options = set.pos_options().0;
    options.base = Some(base);
    let mut writer = PosWriter::with_options(Vec::new(), None, &options).expect("writer");
    for solution in solutions {
        writer.write(solution).expect("line");
    }
    let text = String::from_utf8(writer.into_inner()).expect("text");
    pos_solution_text_lines(&text)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

/// The written lines against those of C, for the forms that the harness does not read: a
/// baseline and a calendar time. The rule of the module documentation; the position
/// columns are compared in steps of their last digit.
fn check_written_lines(name: &str, written: &[String], c: &[&str]) {
    assert_eq!(written.len(), c.len(), "{name}: lines");
    let equal = written.iter().zip(c).filter(|(a, b)| a == *b).count();
    println!(
        "{name}: lines with the whole C text: {equal} of {}",
        c.len()
    );
    for (index, (port, c)) in written.iter().zip(c).enumerate() {
        let at = format!("{name}: line {index}");
        if WHOLE_C_TEXT_RULE {
            assert_eq!(port, c, "{at}");
            continue;
        }
        let [port, c] = [port.as_str(), *c].map(|line| line.split_whitespace().collect::<Vec<_>>());
        assert_eq!(port.len(), c.len(), "{at}: words");
        assert_eq!(port[..2], c[..2], "{at}: time");
        let q = 2 + assert_printed_position(&at, &port, &c);
        assert_eq!(port[q..q + 2], c[q..q + 2], "{at}: Q and ns");
        assert_eq!(port[q + 8], c[q + 8], "{at}: age");
        let bound = if c[q] == "1" {
            BASE_LINE_DEVIATION_BOUND
        } else {
            DEVIATION_BOUND
        };
        let number = |word: &str| word.parse::<f64>().expect("a number");
        for column in q + 2..q + 8 {
            let difference = (number(port[column]) - number(c[column])).abs();
            assert!(difference <= bound, "{at}: deviation {column}");
        }
        let ratio = (number(port[q + 9]) - number(c[q + 9])).abs();
        assert!(ratio <= RTK_RATIO_BOUND, "{at}: ratio");
    }
}

/// Largest difference of one axis (m) between a written baseline and the position of the
/// x/y/z file of C turned into the frame of the base: both are printed with 4 decimals.
const TURNED_POSITION_BOUND: f64 = 2e-4;

/// The first two epochs have a solution of one direction only. C leaves them out of its
/// file (KD-PP1 of `rtklib2_core::post`); their positions are those of the same run of C
/// with positions in the x/y/z form, turned into the frame of the base.
#[test]
fn combined_run_with_a_baseline_is_that_of_c() {
    let (run, _) = read_post_run("comb_enu", MULTI, None);
    let set = option_set("comb_enu");
    let base = set.base_position().expect("a base position");
    let solutions = solve_from_option_set(&case("comb_enu", MULTI, 118));
    let written = written_lines(&set, base, &solutions);
    assert_eq!(written.len(), 120);
    assert_eq!(run.rover.len(), 120);

    let added = ["172800.000", "172830.000"];
    let tow = |line: &str| line.split_whitespace().nth(1).map(str::to_owned);
    let is_added = |line: &str| added.iter().any(|&t| tow(line).as_deref() == Some(t));
    let (only_one, both): (Vec<String>, Vec<String>) =
        written.into_iter().partition(|line| is_added(line));
    let c = read_stable_or_original_text("post_comb_enu.pos");
    let c = pos_solution_text_lines(&c);
    assert_eq!(c.len(), 118);
    check_written_lines("comb_enu", &both, &c);

    let xyz = read_stable_or_original_text("post_comb_enu_xyz.pos");
    let xyz: Vec<&str> = pos_solution_text_lines(&xyz)
        .into_iter()
        .filter(|line| is_added(line))
        .collect();
    assert_eq!((only_one.len(), xyz.len()), (2, 2));
    for (port, c) in only_one.iter().zip(xyz) {
        let [port, c] = [port.as_str(), c].map(|line| line.split_whitespace().collect::<Vec<_>>());
        assert_eq!(port[..2], c[..2], "time");
        assert_eq!([port[5], port[6]], ["2", "34"], "Q and ns");
        assert_eq!(port[5..7], c[5..7], "Q and ns");
        let number = |word: &str| word.parse::<f64>().expect("a number");
        let origin = base.into_array();
        let line = [2, 3, 4].map(|i| number(c[i]) - origin[i - 2]);
        let turned = ecef_to_enu(&ecef_to_geodetic(&base), &EcefVector::from_raw(line));
        for (axis, expected) in turned.into_array().into_iter().enumerate() {
            let difference = (number(port[2 + axis]) - expected).abs();
            assert!(
                difference <= TURNED_POSITION_BOUND,
                "axis {axis}: {expected}"
            );
        }
    }
}

/// An option file that the program `rtkpost` wrote: a combined run with fix-and-hold, a mask
/// of the signal strength and four systems. As in the C run, the base position is that of
/// the command line, and no status file is written.
#[test]
fn combined_run_of_an_option_file_of_rtkpost_is_that_of_c() {
    let (mut set, _) =
        read_options_file(testdata("options").join("f9p_ppk.conf")).expect("option file");
    for (key, value) in [
        ("ant2-postype", "xyz"),
        ("ant2-pos1", "-3869317"),
        ("ant2-pos2", "3436570"),
        ("ant2-pos3", "3717371"),
        ("out-outstat", "off"),
    ] {
        set.set(key, value).expect("a value");
    }
    let (options, unsupported) = set.post_options();
    assert_eq!(unsupported, []);
    let data = |name: &str| testdata("reference").join(name);
    let rover = read_obs_file(data("ubx_20080526_tm2_304.obs")).expect("rover file");
    let base_file = read_obs_file(data("ubx_20080526_304.obs")).expect("base file");
    let nav = read_nav_file(data("ubx_20080526_304.nav")).expect("navigation file");
    let base = set.base_position().expect("a base position");
    let input = PostInput::relative(&rover.epochs, &base_file.epochs, base, &nav);
    let result = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("options");
    let c = read_stable_or_original_text("post_opt_ppk.pos");
    let c = pos_solution_text_lines(&c);
    assert_eq!(c.len(), 24);
    check_written_lines("opt_ppk", &written_lines(&set, base, &result.solutions), &c);
    assert_eq!(count_status(&result.solutions, 2), 24);
}

/// The forward pass has no solution after 175830 s and the backward pass solves six later
/// epochs. The C file ends at 175830 s (KD-PP1 of `rtklib2_core::post`); the lines of these
/// epochs are those of the run of one direction that has them.
#[test]
fn combined_run_keeps_the_epochs_of_one_direction() {
    let solutions = solve_from_option_set(&COMB_GAP);
    let combined = read_stable_or_original_text("post_comb_gap.pos");
    assert_eq!(parse_pos_lines(&combined).len(), COMB_GAP.lines);
    let forward = read_stable_or_original_text("post_comb_gap_fore.pos");
    let only = [
        175_860.0, 175_890.0, 175_920.0, 175_950.0, 175_980.0, 176_010.0,
    ];
    let added: String = pos_solution_text_lines(&forward)
        .into_iter()
        .filter(|line| only.contains(&parse_pos_lines(line)[0].tow))
        .collect();
    assert_eq!(parse_pos_lines(&added).len(), only.len());
    check_post_lines(
        "comb_gap",
        &(combined + &added),
        &solutions,
        BASE_LINE_DEVIATION_BOUND,
    );
}

/// The forward pass of the library gives the solutions of the loop of the harness, which the
/// stored runs of C prove, bit for bit.
#[test]
fn forward_pass_equals_the_loop_of_the_harness() {
    for name in ["gps_nodyn", "gps_intp", "gps_ar_cont", "multi_kin"] {
        let run = read_rtk_run(name);
        let outcome = run_engine(&run, pair_options(&run));
        let expected: Vec<Solution> = outcome.results.into_iter().flatten().collect();
        assert_eq!(solve_post_run(&run, Direction::Forward), expected, "{name}");
    }
}

/// The single point run is a loop over one solver, and the direction changes nothing: the
/// same list as the single point solver gives, which the runs `spp_*` compare with C.
#[test]
fn single_run_is_the_loop_over_the_single_point_solver() {
    let run = read_rtk_run("gps_nodyn");
    let mut spp = Spp::new(SppOptions::default());
    let expected: Vec<Solution> = run
        .rover
        .iter()
        .filter_map(|epoch| spp.solve(epoch, &run.nav).ok())
        .collect();
    assert!(!expected.is_empty());
    let mut options = PostOptions::single(SppOptions::default());
    for direction in [Direction::Forward, Direction::Backward] {
        options.direction = direction;
        let mut passes = Vec::new();
        let result = process(
            &PostInput::single(&run.rover, &run.nav),
            &options,
            &mut |step| {
                assert!(step.rtk.is_none());
                passes.push((step.pass, step.index));
                ControlFlow::Continue(())
            },
        )
        .expect("options");
        assert_eq!(result.solutions, expected);
        let forward: Vec<_> = (0..run.rover.len())
            .map(|i| (PostPass::Forward, i))
            .collect();
        assert_eq!(passes, forward);
    }
}

/// The observer stops a backward run at its tenth epoch: the result holds the solutions of
/// these epochs, the tenth one too. The first epochs of this pass have no solution.
#[test]
fn a_stopped_run_holds_the_solutions_so_far() {
    let (run, direction) = read_post_run(BACK_FLOAT.name, BACK_FLOAT.inputs, BACK_FLOAT.end);
    let all = solve_post_run(&run, direction);
    let mut options = PostOptions::relative(pair_options(&run));
    options.direction = direction;
    let input = PostInput::relative(&run.rover, &run.base, run.base_position, &run.nav);
    let mut seen = Vec::new();
    let mut solved = 0;
    let result = process(&input, &options, &mut |step| {
        seen.push((step.pass, step.index));
        solved += usize::from(step.solution.is_ok());
        if seen.len() == 10 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .expect("options");
    assert!(result.stopped);
    assert!((1..10).contains(&solved), "{solved} solutions");
    assert!(seen.len() == 10 && result.solutions.len() == solved);
    assert_eq!(result.solutions, all[..solved]);
    let last = run.rover.len() - 1;
    assert_eq!(
        seen,
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map(|n| (PostPass::Backward, last - n))
    );
}

/// The option set of a stored option file of a post-processing run.
fn option_set(name: &str) -> OptionSet {
    let stable = testdata("reference").join(format!("stable/post_{name}.conf"));
    let path = if stable.exists() {
        stable
    } else {
        testdata("reference").join(format!("post_{name}.conf"))
    };
    read_options_file(path).expect("option file").0
}

/// Each run of this file: `post_options` of its option file, as stored, gives the
/// options and the direction with which the run is equal to C.
#[test]
fn option_set_gives_the_options_of_each_run() {
    let cases = [
        BACK_FLOAT,
        BACK_FIX,
        BACK_INTP,
        tie("fore_tie"),
        tie("back_tie"),
        COMB_GAP_FORE,
        COMB_GAP_BACK,
        COMB_GAP,
        COMB_FLOAT,
        COMB_FIX,
        COMB_INTP,
        COMB_MIXED,
        COMB_VALID,
        ONE_FORE,
        ONE_BACK,
        ONE_COMB,
        KEEP_FLOAT,
        KEEP_FIX,
        KEEP_INTP,
    ];
    for case in &cases {
        let (run, direction) = read_post_run(case.name, case.inputs, case.end);
        let (options, unsupported) = option_set(case.name).post_options();
        assert_eq!(unsupported, [], "{}", case.name);
        assert_eq!(options.direction, direction, "{}", case.name);
        let PostMethod::Relative(rtk) = options.method else {
            panic!("{}: not a relative run", case.name);
        };
        assert_eq!(*rtk, pair_options(&run), "{}", case.name);
    }
}

/// A single point run is forward, whatever `pos1-soltype` and `out-solstatic` say:
/// RTKLIB-EX runs single point forward only.
#[test]
fn single_point_options_of_a_file_run_forward() {
    let mut set = option_set("form_single");
    for changes in [
        [].as_slice(),
        &[("pos1-soltype", "backward"), ("out-solstatic", "single")],
    ] {
        for (key, value) in changes {
            set.set(key, value).expect("a value");
        }
        let (options, unsupported) = set.post_options();
        assert_eq!(unsupported, []);
        assert_eq!(options.direction, Direction::Forward);
        let PostMethod::Single(spp) = options.method else {
            panic!("not a single point run");
        };
        assert_eq!(*spp, set.spp_options().0);
    }
}

/// The options of the default set, without the integer search that the engine cannot do,
/// are accepted by the run.
#[test]
fn options_of_the_default_set_run() {
    let mut set = OptionSet::default();
    set.set("pos2-armode", "off").expect("a value");
    let (options, unsupported) = set.post_options();
    assert_eq!(unsupported, []);
    let run = read_rtk_run("gps_nodyn");
    let input = PostInput::relative(&run.rover, &run.base, run.base_position, &run.nav);
    assert!(process(&input, &options, &mut |_| ControlFlow::Continue(())).is_ok());
}

/// The time of week (s) of the first solution.
fn first_tow(solutions: &[Solution]) -> f64 {
    solutions[0].time.to_gps_week().1
}

#[test]
fn one_line_for_a_static_run_is_that_of_c() {
    for case in [ONE_FORE, ONE_BACK, ONE_COMB] {
        let solutions = check_run(&case);
        assert!(
            (first_tow(&solutions) - 172_800.0).abs() < 0.01,
            "{}",
            case.name
        );
    }
}

/// The base starts 5 minutes after the rover (`commands.txt`, section 62, part (b)). The
/// forward and the combined run give the time of the first rover epoch, which has no
/// solution; the backward run that of the earliest solution.
#[test]
fn one_line_has_the_time_of_the_first_epoch_that_reached_the_filter() {
    for (name, late, tow) in [
        ("one_fore", "one_late_fore", 172_800.0),
        ("one_back", "one_late_back", 173_070.0),
        ("one_comb", "one_late_comb", 172_800.0),
    ] {
        let (mut run, _) = read_post_run(name, MULTI, Some((2442, 173_160.0)));
        let start = Time::from_gps_week(2442, 173_100.0).expect("a time");
        run.base.retain(|epoch| epoch.time - start > -0.025);
        let (options, unsupported) = option_set(name).post_options();
        assert_eq!(unsupported, [], "{late}");
        let input = PostInput::relative(&run.rover, &run.base, run.base_position, &run.nav);
        let result = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("run");
        check_case(&case(late, MULTI, 1), &result.solutions);
        assert!((first_tow(&result.solutions) - tow).abs() < 0.01, "{late}");
    }
}

/// The option counts for a relative run in a static mode only.
#[test]
fn one_solution_changes_nothing_outside_a_static_run() {
    let kinematic = read_rtk_run("gps_kin");
    for mut options in [
        PostOptions::relative(pair_options(&kinematic)),
        PostOptions::single(SppOptions::default()),
    ] {
        let input = PostInput::relative(
            &kinematic.rover,
            &kinematic.base,
            kinematic.base_position,
            &kinematic.nav,
        );
        let all = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("run");
        options.one_solution = true;
        let one = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("run");
        assert!(all.solutions.len() > 1);
        assert_eq!(one, all);
    }
}

/// Without the option a static run has one line for each epoch that RTK solves, also with
/// the data of a run whose option file asks for one line; and the engine names the time of
/// each such epoch.
#[test]
fn the_default_gives_a_line_for_each_solved_epoch_of_a_static_run() {
    let (run, _) = read_post_run(ONE_FORE.name, ONE_FORE.inputs, ONE_FORE.end);
    let (set_options, _) = option_set(ONE_FORE.name).post_options();
    let PostMethod::Relative(rtk) = set_options.method else {
        panic!("a relative run");
    };
    assert_eq!(rtk.mode, RtkMode::Static);
    let options = PostOptions::relative((*rtk).clone());
    let input = PostInput::relative(&run.rover, &run.base, run.base_position, &run.nav);
    let mut solved = 0;
    let result = process(&input, &options, &mut |step| {
        if let (Ok(solution), Some(rtk)) = (step.solution, step.rtk) {
            assert_eq!(rtk.processed_time(), Some(solution.time));
            solved += 1;
        }
        ControlFlow::Continue(())
    })
    .expect("run");
    assert!(solved > 1);
    assert_eq!(result.solutions.len(), solved);
}

/// Each solution names its rover epoch: an epoch without one is not named, a backward run
/// names them in falling order, and the one line of a static run names none. The expected
/// indexes are the epochs for which the observer of the run saw a solution.
#[test]
fn each_solution_names_its_rover_epoch() {
    let run = read_rtk_run("gps_kin");
    let mut rover = run.rover.clone();
    rover[2].satellites.clear();
    let input = PostInput::relative(&rover, &run.base, run.base_position, &run.nav);
    let relative = |direction| {
        let mut options = PostOptions::relative(pair_options(&run));
        options.direction = direction;
        options
    };
    for options in [
        PostOptions::single(SppOptions::default()),
        relative(Direction::Forward),
        relative(Direction::Backward),
    ] {
        let mut solved = Vec::new();
        let result = process(&input, &options, &mut |step| {
            if step.solution.is_ok() {
                solved.push(step.index);
            }
            ControlFlow::Continue(())
        })
        .expect("run");
        assert!(!solved.contains(&2) && solved.contains(&1) && solved.contains(&3));
        assert_eq!(result.epochs, solved);
        assert_eq!(result.epochs.len(), result.solutions.len());
        let falls = options.direction == Direction::Backward;
        assert!(result.epochs.is_sorted_by(|a, b| (a > b) == falls));
    }
    let RtkMode::Kinematic = pair_options(&run).mode else {
        panic!("kinematic run")
    };
    for direction in [Direction::Forward, Direction::Combined] {
        let mut options = relative(direction);
        if let PostMethod::Relative(rtk) = &mut options.method {
            rtk.mode = RtkMode::Static;
        }
        options.one_solution = true;
        let result = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("run");
        let counts = (result.solutions.len(), result.epochs.len());
        assert_eq!(counts, (1, 0), "{direction:?}");
    }
}

/// Marks take their positions from the solutions of the epochs, with one line or all.
#[test]
fn one_solution_keeps_the_marks() {
    for case in [ONE_FORE, ONE_BACK, ONE_COMB] {
        let (run, _) = read_post_run(case.name, case.inputs, case.end);
        let (mut options, _) = option_set(case.name).post_options();
        let time = run.rover[2].time - 10.0;
        let marks = [TimeMark { time, epoch: 2 }];
        let mut input = PostInput::relative(&run.rover, &run.base, run.base_position, &run.nav);
        input.marks = &marks;
        let one = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("run");
        options.one_solution = false;
        let all = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("run");
        assert!(all.marks[0].solution.is_some(), "{}", case.name);
        assert_eq!(one.marks, all.marks, "{}", case.name);
        assert_eq!(
            (one.solutions.len(), all.solutions.len()),
            (1, 5),
            "{}",
            case.name
        );
    }
}

#[test]
fn combined_dgps_run_is_that_of_c() {
    let solutions = check_run(&case("dgps_comb", GPS, 120));
    assert_eq!(count_status(&solutions, 4), 120);
}

#[test]
fn combined_fixed_run_is_that_of_c() {
    let solutions = check_run(&case("fixed_comb", GPS, 115));
    assert_eq!(count_status(&solutions, 1), 115);
}

/// KD-PP3 (`rtklib2_core::post::combine`): in the mode `fixed` with dynamics the velocity
/// covariance is zero, so RTKLIB-EX writes no solution line in a combined run. rtklib2 gives
/// the forward solution of each epoch: the lines of the forward run `gps_fixed_dyn`.
#[test]
fn combined_fixed_run_with_dynamics_gives_the_forward_solutions() {
    let run = case("fixed_comb_dyn", GPS, 0);
    let c = read_stable_or_original_text("post_fixed_comb_dyn.pos");
    assert_eq!(parse_pos_lines(&c).len(), run.lines);
    let solutions = solve_from_option_set(&run);
    let forward = read_stable_or_original_text("rtk_gps_fixed_dyn.pos");
    assert_eq!(parse_pos_lines(&forward).len(), 120);
    check_post_lines(
        "fixed_comb_dyn",
        &forward,
        &solutions,
        BASE_LINE_DEVIATION_BOUND,
    );
}
