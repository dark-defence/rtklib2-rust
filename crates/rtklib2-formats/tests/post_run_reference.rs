//! The passes of `rtklib2_core::post::process` against the stored output of the C program:
//! forward, backward and combined runs, with and without time interpolation of the base.
//!
//! Source of every expected value: the C program `rnx2rtkp` built from the reference commit
//! and the runs of `testdata/reference/commands.txt` (sections 42 and 47). The folder
//! `stable` holds the files of the same program with one changed function (section 45);
//! those files count where they exist.
//!
//! In a release build on macOS ARM64 every solution line must equal the C text. In every
//! other build a line must have the time, status and number of satellites of C and lie
//! within the bounds of the other RTK tests. Each test prints the number of equal lines.
//!
//! The options that an option set gives for a run are compared with those that the test
//! reads from the same option file by code of its own.

mod common;
mod rtk_harness;

use std::ops::ControlFlow;

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::post::{Direction, PostInput, PostMethod, PostOptions, PostPass, process};
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_core::time::Time;
use rtklib2_formats::options::{OptionSet, read_options_file};
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};

use common::{
    BASE_LINE_DEVIATION_BOUND, DEVIATION_BOUND, Largest, POSITION_BOUND, PosLine, RTK_RATIO_BOUND,
    assert_pos_values, conf_entries, conf_value, parse_pos_lines, read_stable_or_original_text,
    testdata,
};
use rtk_harness::{
    RtkRun, WHOLE_C_TEXT_RULE, navsys_systems, pair_options, pos_solution_lines,
    pos_solution_text_lines, read_rtk_run, run_engine,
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
    /// The number of solution lines of the C file.
    lines: usize,
}

const fn case(name: &'static str, inputs: [&'static str; 3], lines: usize) -> PostCase {
    PostCase {
        name,
        inputs,
        end: None,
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
/// The C file has 92 lines; 6 epochs that the forward pass alone solved are lost there.
const COMB_GAP: PostCase = case("comb_gap", MULTI, 92);

/// The data of a run and the direction of its option file.
fn read_post_case(case: &PostCase) -> (RtkRun, Direction) {
    let mut conf = conf_entries(&read_stable_or_original_text(&format!(
        "post_{}.conf",
        case.name
    )));
    let mut direction = Direction::Forward;
    // `pair_options` of the harness takes forward option files only.
    for (key, value) in &mut conf {
        if key == "pos1-soltype" {
            direction = match value.trim() {
                "forward" => Direction::Forward,
                "backward" => Direction::Backward,
                "combined" => Direction::Combined,
                "combined-nophasereset" => Direction::CombinedKeepFilter,
                other => panic!("pos1-soltype {other:?}"),
            };
            *value = "forward".to_string();
        }
    }
    let number = |key: &str| -> f64 { conf_value(&conf, key).trim().parse().expect("a number") };
    let base_position = EcefPosition::from_raw([
        number("ant2-pos1"),
        number("ant2-pos2"),
        number("ant2-pos3"),
    ]);
    let mask: u32 = conf_value(&conf, "pos1-navsys")
        .trim()
        .parse()
        .expect("a mask");
    let [rover, base, nav] = case.inputs;
    let mut rover = read_obs_file(testdata(rover)).expect("rover file").epochs;
    let mut base = read_obs_file(testdata(base)).expect("base file").epochs;
    if let Some((week, tow)) = case.end {
        let end = Time::from_gps_week(week, tow).expect("a time");
        for epochs in [&mut rover, &mut base] {
            epochs.retain(|epoch| epoch.time - end < 0.025);
        }
    }
    let run = RtkRun {
        systems: navsys_systems(mask),
        rover,
        base,
        nav: read_nav_file(testdata(nav)).expect("navigation file"),
        base_position,
        pairs: Vec::new(),
        conf,
    };
    (run, direction)
}

/// The solutions of the library for a relative run.
fn solve_run(run: &RtkRun, direction: Direction) -> Vec<Solution> {
    let mut options = PostOptions::relative(pair_options(run));
    options.direction = direction;
    let input = PostInput::relative(&run.rover, &run.base, run.base_position, &run.nav);
    let result = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("options");
    assert!(!result.stopped);
    result.solutions
}

/// Checks solutions against the C file of the run and prints the count of equal lines.
fn check_case(case: &PostCase, solutions: &[Solution]) {
    let name = case.name;
    let text = read_stable_or_original_text(&format!("post_{name}.pos"));
    let lines = parse_pos_lines(&text).len();
    assert_eq!(lines, case.lines, "{name}: lines of the C file");
    check_lines(name, &text, solutions);
}

/// Checks solutions against the text of a `.pos` file.
fn check_lines(name: &str, text: &str, solutions: &[Solution]) {
    let lines: Vec<PosLine> = parse_pos_lines(text);
    assert_eq!(solutions.len(), lines.len(), "{name}: solutions");
    let stored = pos_solution_text_lines(text);
    let references: Vec<&Solution> = solutions.iter().collect();
    let written = pos_solution_lines(&references);
    let equal = written
        .iter()
        .zip(&stored)
        .filter(|(a, b)| a.as_str() == **b)
        .count();
    println!(
        "{name}: lines with the whole C text: {equal} of {}",
        lines.len()
    );
    if WHOLE_C_TEXT_RULE {
        for (index, (port, c)) in written.iter().zip(&stored).enumerate() {
            assert_eq!(port, c, "{name}: line {index}");
        }
    }
    let mut largest = Largest::default();
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        let deviation = if line.q == 1 {
            BASE_LINE_DEVIATION_BOUND
        } else {
            DEVIATION_BOUND
        };
        assert_pos_values(
            &format!("{name}: "),
            index,
            solution,
            line,
            &mut largest,
            POSITION_BOUND,
            deviation,
        );
        let age = solution.age.expect("an age");
        assert_eq!(
            format!("{age:.2}"),
            format!("{:.2}", line.age),
            "{name}: line {index}: age"
        );
        let ratio = solution.ratio.unwrap_or(0.0);
        assert!(
            (ratio - line.ratio).abs() <= RTK_RATIO_BOUND,
            "{name}: line {index}: ratio {ratio} against {}",
            line.ratio
        );
    }
}

/// Runs `case` with the direction of its option file and checks it.
fn check_run(case: &PostCase) -> Vec<Solution> {
    let (run, direction) = read_post_case(case);
    let solutions = solve_run(&run, direction);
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

/// The forward pass has no solution after 175830 s and the backward pass solves six later
/// epochs. The C file ends at 175830 s (KD-PP1 of `rtklib2_core::post`); the lines of these
/// epochs are those of the run of one direction that has them.
#[test]
fn combined_run_keeps_the_epochs_of_one_direction() {
    let (run, direction) = read_post_case(&COMB_GAP);
    let solutions = solve_run(&run, direction);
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
    check_lines("comb_gap", &(combined + &added), &solutions);
}

/// The forward pass of the library gives the solutions of the loop of the harness, which the
/// stored runs of C prove, bit for bit.
#[test]
fn forward_pass_equals_the_loop_of_the_harness() {
    for name in ["gps_nodyn", "gps_intp", "gps_ar_cont", "multi_kin"] {
        let run = read_rtk_run(name);
        let outcome = run_engine(&run, pair_options(&run));
        let expected: Vec<Solution> = outcome.results.into_iter().flatten().collect();
        assert_eq!(solve_run(&run, Direction::Forward), expected, "{name}");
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
    let (run, direction) = read_post_case(&BACK_FLOAT);
    let all = solve_run(&run, direction);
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
    ];
    for case in &cases {
        let (run, direction) = read_post_case(case);
        let (options, unsupported) = option_set(case.name).post_options();
        assert_eq!(unsupported, [], "{}", case.name);
        assert_eq!(options.direction, direction, "{}", case.name);
        let PostMethod::Relative(rtk) = options.method else {
            panic!("{}: not a relative run", case.name);
        };
        assert_eq!(*rtk, pair_options(&run), "{}", case.name);
    }
}

/// A backward run with integer search, with the options and the base position from the
/// option set only.
#[test]
fn backward_run_from_an_option_set_is_that_of_c() {
    let (run, _) = read_post_case(&BACK_FIX);
    let set = option_set(BACK_FIX.name);
    let (options, unsupported) = set.post_options();
    assert_eq!(unsupported, []);
    let base_position = set.base_position().expect("a base position");
    let input = PostInput::relative(&run.rover, &run.base, base_position, &run.nav);
    let result = process(&input, &options, &mut |_| ControlFlow::Continue(())).expect("options");
    check_case(&BACK_FIX, &result.solutions);
    assert_eq!(count_status(&result.solutions, 1), 109);
    assert_eq!(count_status(&result.solutions, 2), 6);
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
