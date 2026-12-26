//! Comparison of the integer ambiguity resolution of the RTK engine with the stored output of
//! the C program `rnx2rtkp` built from the reference commit.
//!
//! Source of the expected values: the stored files of the runs with integer ambiguities in
//! `testdata/reference` (option file, `.pos` file, trace extract, status file), described in
//! `testdata/reference/commands.txt`, section 38, and the input files of section 14; the
//! folder `stable` has the files of the C program with one changed function, where they
//! differ, and for the run `multi_ar_auto` also with one changed line, the channel step of
//! known difference KD-RK20 of `rtklib2_core::rtk`. The run with dynamics and 30 s epochs is
//! also checked against the surveyed marks of `testdata/station/igs20P2131_cut.snx`.

mod common;

mod rtk_harness;

use common::{
    DEVIATION_BOUND, FixTraceEpoch, Largest, POSITION_BOUND, PosLine, RTK_DEFAULT_RUN,
    RTK_DYNAMICS_RUN, RTK_FIX_RUNS, RTK_MOVE_RUN, RTK_RATIO_BOUND, STAT_CHANNEL_BIAS_BOUND,
    STAT_VARIANCE_BOUND, assert_pos_values, conf_entries, conf_value, parse_fix_trace_extract,
    parse_pos_lines, parse_stat, print_largest, read_original_run_file, read_rtk_run_file,
    satellite_of_c_number, soundness_counts, vector_errors,
};
mod status_text;
use status_text::{check_writers, expected_status, information_of, writers};

use rtk_harness::{
    FieldLargest, RtkRun, WHOLE_C_TEXT_RULE, ambiguity_options, assert_status_views,
    check_whole_c_text, pair_options, pos_solution_lines, read_rtk_run, run_engine,
};
use rtklib2_core::Error;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::rtk::{
    AmbiguityAttempt, AmbiguityMode, AmbiguityOptions, AmbiguityOutcome, AmbiguityUse,
    GlonassAmbiguity, Rtk, RtkEvent, RtkIonosphere, RtkMode, RtkOptions,
};
use rtklib2_core::sat::System;
use rtklib2_core::spp::{Solution, SolutionStatus};
use rtklib2_formats::status::{StatusLevel, StatusWriter};

/// Each epoch of the run `name` gives the stored line: week, time, Q, ns, age, ratio,
/// position and deviations within their bounds, and the whole text where rule RT holds.
fn check_run(name: &str, lines_wanted: usize, fixed_wanted: usize) {
    let run = read_rtk_run(name);
    let options = pair_options(&run);
    check_lines(name, &run, options, lines_wanted, fixed_wanted);
}

/// [`check_run`] for the engine with `options`.
fn check_lines(
    name: &str,
    run: &RtkRun,
    options: RtkOptions,
    lines_wanted: usize,
    fixed_wanted: usize,
) {
    let lines = parse_pos_lines(&read_rtk_run_file(name, ".pos"));
    let outcome = run_engine(run, options);
    let solutions: Vec<&Solution> = outcome
        .results
        .iter()
        .filter_map(|r| r.as_ref().ok())
        .collect();
    assert_eq!(lines.len(), lines_wanted, "{name}");
    assert_eq!(solutions.len(), lines_wanted, "{name}");
    check_values(name, &solutions, &lines, fixed_wanted);
    check_whole_c_text(name, &solutions);
}

/// Each solution against its line: week, time, Q, ns, age, ratio, position and deviations
/// within their bounds, and `fixed_wanted` fixed epochs.
fn check_values(name: &str, solutions: &[&Solution], lines: &[PosLine], fixed_wanted: usize) {
    let (mut fixed, mut largest, mut largest_ratio) = (0, Largest::default(), 0.0_f64);
    for (index, (solution, line)) in solutions.iter().zip(lines).enumerate() {
        let is_fixed = solution.status == SolutionStatus::Fix;
        fixed += usize::from(is_fixed);
        assert_pos_values(
            &format!("{name}: "),
            index,
            solution,
            line,
            &mut largest,
            POSITION_BOUND,
            DEVIATION_BOUND,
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
}

/// Every search, verdict and event of each epoch of the run `name` against the trace of the C
/// program, and `wanted`: searches, searches with too few pairs, delayed, left out, given
/// back, failed ratio tests.
fn check_searches(name: &str, wanted: [usize; 6]) {
    let run = read_rtk_run(name);
    let trace = parse_fix_trace_extract(&read_rtk_run_file(name, "_trace.txt"));
    assert_eq!(trace.len(), run.rover.len(), "{name}");
    let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
    let (mut counts, mut skips, mut above) = ([0_usize; 6], 0, Above::default());
    for (index, (epoch, c)) in run.rover.iter().zip(&trace).enumerate() {
        let what = format!("{name}: epoch {index}");
        let _ = rtk.solve(epoch, &run.engine_base(index), &run.base_position, &run.nav);
        let attempts = rtk.ambiguity_attempts();
        assert_eq!(attempts.len(), c.searches.len(), "{what}: searches");
        for (port, c) in attempts.iter().zip(&c.searches) {
            assert_search(&what, port, c, &mut above);
        }
        assert_events(&what, rtk.events(), c);
        counts[0] += attempts.len();
        counts[1] += attempts
            .iter()
            .filter(|a| a.outcome == AmbiguityOutcome::TooFewPairs)
            .count();
        for event in rtk.events() {
            match event {
                RtkEvent::AmbiguityDelayed { .. } => counts[2] += 1,
                RtkEvent::AmbiguityExcluded { .. } => counts[3] += 1,
                RtkEvent::AmbiguityRestored { .. } => counts[4] += 1,
                RtkEvent::AmbiguityValidationFailed { .. } => counts[5] += 1,
                _ => {}
            }
        }
        skips += usize::from(c.skipped);
    }
    let worst = [&above.float, &above.variance, &above.ratio];
    println!(
        "{name}: above half a print step, share of the bound: float {:.1e}, variance \
         {:.1e}, ratio and norms {:.1e}",
        above.float.share, above.variance.share, above.ratio.share
    );
    let over: Vec<&str> = worst
        .iter()
        .filter(|w| w.share.is_nan() || w.share > 1.0)
        .map(|w| w.text.as_str())
        .collect();
    assert!(over.is_empty(), "{}", over.join("\n"));
    assert_eq!(counts, wanted, "{name}");
    println!("{name}: {skips} epochs without search");
}

/// One stored run: each solution line, then each search and event.
fn check_stored_run(name: &str, lines: usize, fixed: usize, counts: [usize; 6]) {
    assert!(RTK_FIX_RUNS.contains(&name), "{name}");
    check_run(name, lines, fixed);
    check_searches(name, counts);
}

#[test]
fn gps_ar_cont_agrees_with_the_stored_c_run() {
    check_stored_run("gps_ar_cont", 115, 111, [111, 0, 0, 0, 0, 0]);
}

#[test]
fn gps_ar_iono_agrees_with_the_stored_c_run() {
    check_stored_run("gps_ar_iono", 115, 111, [111, 0, 0, 0, 0, 0]);
}

#[test]
fn multi_ar_cont_agrees_with_the_stored_c_run() {
    check_stored_run("multi_ar_cont", 120, 118, [149, 0, 53, 0, 0, 31]);
}

#[test]
fn multi_ar_part_agrees_with_the_stored_c_run() {
    check_stored_run("multi_ar_part", 120, 105, [118, 3, 0, 7, 5, 10]);
}

#[test]
fn gps_ar_inst_agrees_with_the_stored_c_run() {
    check_stored_run("gps_ar_inst", 115, 114, [114, 0, 0, 0, 0, 0]);
}

#[test]
fn multi_ar_inst_agrees_with_the_stored_c_run() {
    check_stored_run("multi_ar_inst", 120, 86, [128, 0, 15, 34, 22, 41]);
}

/// The switches to kinematic and the returns to the static phase of the run `name`, the
/// mode at its end, and the options as given.
fn check_static_start(name: &str, switches: usize, returns: usize) {
    let run = read_rtk_run(name);
    let options = pair_options(&run);
    let mut rtk = Rtk::new(options.clone()).expect("valid options");
    let outcome: Vec<RtkEvent> = run
        .rover
        .iter()
        .enumerate()
        .flat_map(|(index, epoch)| {
            let _ = rtk.solve(epoch, &run.engine_base(index), &run.base_position, &run.nav);
            rtk.events().to_vec()
        })
        .collect();
    let count = |wanted: fn(&RtkEvent) -> bool| outcome.iter().filter(|e| wanted(e)).count();
    let over = count(|e| matches!(e, RtkEvent::StaticStartFinished { .. }));
    let again = count(|e| matches!(e, RtkEvent::StaticStartAgain { .. }));
    assert_eq!((over, again), (switches, returns), "{name}");
    assert_eq!(rtk.mode(), RtkMode::Kinematic, "{name}");
    assert_eq!(rtk.options(), &options, "{name}");
    assert_eq!(options.mode, RtkMode::StaticStart, "{name}");
}

#[test]
fn gps_ar_start_agrees_with_the_stored_c_run() {
    check_stored_run("gps_ar_start", 115, 112, [112, 0, 0, 0, 0, 0]);
    check_static_start("gps_ar_start", 1, 0);
}

#[test]
fn gps_ar_gap_agrees_with_the_stored_c_run() {
    check_stored_run("gps_ar_gap", 11, 10, [10, 0, 0, 0, 0, 0]);
    check_static_start("gps_ar_gap", 10, 10);
}

/// The number of holds of the run `name` that change the filter and of those with too few
/// pairs, against `wanted`: the counts of the trace of the C program.
fn check_holds(name: &str, wanted: (usize, usize)) {
    let run = read_rtk_run(name);
    let outcome = run_engine(&run, pair_options(&run));
    let (mut held, mut too_few) = (0, 0);
    for event in outcome.events.iter().flatten() {
        match event {
            RtkEvent::AmbiguitiesHeld { .. } => held += 1,
            RtkEvent::TooFewToHold { .. } => too_few += 1,
            _ => {}
        }
    }
    assert_eq!((held, too_few), wanted, "{name}");
}

#[test]
fn gps_ar_hold_agrees_with_the_stored_c_run() {
    check_stored_run("gps_ar_hold", 115, 111, [111, 0, 0, 0, 0, 0]);
    check_holds("gps_ar_hold", (92, 0));
}

#[test]
fn multi_ar_hold_agrees_with_the_stored_c_run() {
    check_stored_run("multi_ar_hold", 120, 118, [136, 0, 34, 0, 0, 18]);
    check_holds("multi_ar_hold", (78, 21));
}

#[test]
fn multi_ar_glo_agrees_with_the_stored_c_run() {
    check_stored_run("multi_ar_glo", 120, 97, [134, 0, 0, 21, 16, 37]);
    check_holds("multi_ar_glo", (22, 0));
}

/// The run `multi_ar_slip` of section 53 stores no trace: its lines, and the counts of its
/// searches and holds against those of the trace of the C program.
#[test]
fn multi_ar_slip_agrees_with_the_stored_c_run() {
    check_run("multi_ar_slip", 120, 118);
    check_holds("multi_ar_slip", (99, 0));
    let run = read_rtk_run("multi_ar_slip");
    let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
    let (mut searches, mut failed, mut delayed) = (0, 0, 0);
    for (index, epoch) in run.rover.iter().enumerate() {
        let _ = rtk.solve(epoch, &run.engine_base(index), &run.base_position, &run.nav);
        searches += rtk.ambiguity_attempts().len();
        for event in rtk.events() {
            match event {
                RtkEvent::AmbiguityValidationFailed { .. } => failed += 1,
                RtkEvent::AmbiguityDelayed { .. } => delayed += 1,
                _ => {}
            }
        }
    }
    assert_eq!((searches, failed, delayed), (204, 86, 450));
}

/// The channel bias of each satellite and frequency of each epoch of the run `multi_ar_slip`
/// against the extract of the status file of the C program: the same rows that are not 0,
/// each within `STAT_CHANNEL_BIAS_BOUND`. The rows that the status writer prints are those of
/// the extract too, with the bias at most one unit of its last decimal apart.
#[test]
fn multi_ar_slip_has_the_channel_biases_of_the_c_program() {
    let run = read_rtk_run("multi_ar_slip");
    let extract = read_original_run_file("multi_ar_slip", "_icbias.txt");
    let mut wanted = extract.lines().map(|line| {
        let fields: Vec<&str> = line.split(',').collect();
        let [time, satellite, frequency, slip, bias] = fields[..] else {
            panic!("{line:?}")
        };
        let number = |text: &str| text.parse::<f64>().expect("a number");
        (
            (
                time.to_string(),
                satellite.to_string(),
                frequency.to_string(),
            ),
            (slip.parse::<u8>().expect("slip flags"), number(bias)),
        )
    });
    let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
    let (mut rows, mut slipped, mut largest) = (0, 0, 0.0_f64);
    let mut writer = StatusWriter::new(Vec::new(), StatusLevel::Residual);
    for (index, epoch) in run.rover.iter().enumerate() {
        let base = run.engine_base(index);
        let Ok(solution) = rtk.solve(epoch, &base, &run.base_position, &run.nav) else {
            continue;
        };
        writer.write_rtk(&solution, &rtk).expect("written");
        let time = format!("{:.3}", solution.time.to_gps_week().1);
        for view in rtk.satellites().iter().filter(|view| view.spp_valid) {
            for (f, status) in view.frequencies.iter().enumerate() {
                // the C program prints 5 decimals: a smaller value is a 0 there
                let bias = status.channel_bias.unwrap_or(0.0);
                if bias.abs() < 0.5e-5 {
                    continue;
                }
                let key = (
                    time.clone(),
                    view.satellite.to_string(),
                    (f + 1).to_string(),
                );
                let (c_key, (slip, c)) = wanted.next().expect("a row");
                assert_eq!(key, c_key, "row {rows}");
                assert_eq!(status.slip, slip, "{key:?}");
                largest = largest.max((bias - c).abs());
                assert!(
                    (bias - c).abs() <= STAT_CHANNEL_BIAS_BOUND,
                    "{key:?}: {bias}, {c}"
                );
                rows += 1;
                slipped += usize::from(slip & 1 != 0);
            }
        }
    }
    println!("multi_ar_slip: largest channel bias difference {largest:.1e} cycles");
    assert_eq!(wanted.next(), None);
    assert_eq!((rows, slipped), (818, 48));
    let text = String::from_utf8(writer.into_inner()).expect("text");
    assert_channel_bias_lines("multi_ar_slip", &text, &extract);
}

/// The satellite lines of `status` with a channel bias that is not 0 against `extract`: time
/// of week, satellite, frequency, slip flags and bias (5 decimals) of the C program. Each
/// field is equal as text, the bias at most one unit of its last decimal apart.
fn assert_channel_bias_lines(run: &str, status: &str, extract: &str) {
    let split = |line: &str| -> (String, i64) {
        let (key, bias) = line.rsplit_once(',').expect("fields");
        let units = bias.replace('.', "").parse().expect("5 decimals");
        (key.to_string(), units)
    };
    let written: Vec<(String, i64)> = status
        .lines()
        .filter(|line| line.starts_with("$SAT,"))
        .map(|line| {
            let fields: Vec<&str> = line.split(',').collect();
            split(&[2, 3, 4, 12, 19].map(|at| fields[at]).join(","))
        })
        .filter(|(_, units)| *units != 0)
        .collect();
    assert_eq!(written.len(), extract.lines().count(), "{run}: rows");
    let mut equal = 0;
    for ((key, units), line) in written.iter().zip(extract.lines()) {
        let (c_key, c_units) = split(line);
        assert_eq!(key, &c_key, "{run}: {line}");
        assert!(units.abs_diff(c_units) <= 1, "{run}: {line}: {units}");
        equal += usize::from(*units == c_units);
    }
    println!(
        "{run}: channel bias lines with the C digits: {equal} of {}",
        written.len()
    );
}

#[test]
fn multi_ar_kin_agrees_with_the_stored_c_run() {
    check_stored_run("multi_ar_kin", 120, 118, [132, 0, 29, 0, 0, 13]);
    check_holds("multi_ar_kin", (99, 0));
}

/// The default options give the lines of the run `gps_ar_default`: the mode, dynamics and
/// integer mode of its option file are those that the C program takes without one. Only the
/// base position and the data come from the run.
#[test]
fn the_default_options_give_the_lines_of_the_stored_c_run() {
    let run = read_rtk_run(RTK_DEFAULT_RUN);
    check_lines(RTK_DEFAULT_RUN, &run, RtkOptions::default(), 120, 116);
}

/// What the integer search does in a run: solution lines, fixed epochs, searches, searches
/// with too few pairs, delayed, left out, given back, failed ratio tests, search errors,
/// holds and holds with too few pairs.
#[derive(Debug, Default, PartialEq)]
struct SearchCounts {
    lines: usize,
    fixed: usize,
    searches: usize,
    too_few_pairs: usize,
    delayed: usize,
    excluded: usize,
    restored: usize,
    failed: usize,
    errors: usize,
    holds: usize,
    too_few_to_hold: usize,
}

/// The counts of the whole run of the moving receiver: the trace of the C program on the same
/// files.
const MOVE_COUNTS: SearchCounts = SearchCounts {
    lines: 300,
    fixed: 89,
    searches: 527,
    too_few_pairs: 2,
    delayed: 181,
    excluded: 195,
    restored: 189,
    failed: 428,
    errors: 8,
    holds: 70,
    too_few_to_hold: 0,
};

/// The counts of the first epochs of the same run, for a build with debug assertions, where
/// the whole run takes too long: the trace of the C program that ends after these epochs.
const MOVE_DEBUG_COUNTS: SearchCounts = SearchCounts {
    lines: 45,
    fixed: 4,
    searches: 41,
    too_few_pairs: 0,
    delayed: 2,
    excluded: 34,
    restored: 33,
    failed: 37,
    errors: 0,
    holds: 0,
    too_few_to_hold: 0,
};

/// A moving receiver, one epoch each second, with the default options: the lines of the C
/// program and its counts of searches and holds. The option file of the run holds the default
/// values. No true track is known, so the run says nothing about accuracy.
#[test]
fn the_default_options_give_the_lines_of_the_c_program_on_a_moving_receiver() {
    let run = read_rtk_run(RTK_MOVE_RUN);
    assert_eq!(pair_options(&run), RtkOptions::default(), "option file");
    let wanted = if cfg!(debug_assertions) {
        MOVE_DEBUG_COUNTS
    } else {
        MOVE_COUNTS
    };
    let mut lines = parse_pos_lines(&read_rtk_run_file(RTK_MOVE_RUN, ".pos"));
    assert_eq!(
        (lines.len(), run.rover.len()),
        (MOVE_COUNTS.lines, MOVE_COUNTS.lines)
    );
    lines.truncate(wanted.lines);
    let mut rtk = Rtk::new(RtkOptions::default()).expect("valid options");
    let (mut counts, mut solutions) = (SearchCounts::default(), Vec::new());
    for (index, epoch) in run.rover.iter().take(wanted.lines).enumerate() {
        let solution = rtk.solve(epoch, &run.engine_base(index), &run.base_position, &run.nav);
        solutions.push(solution.unwrap_or_else(|error| panic!("epoch {index}: {error}")));
        for attempt in rtk.ambiguity_attempts() {
            counts.searches += 1;
            counts.too_few_pairs += usize::from(attempt.outcome == AmbiguityOutcome::TooFewPairs);
        }
        for event in rtk.events() {
            match event {
                RtkEvent::AmbiguityDelayed { .. } => counts.delayed += 1,
                RtkEvent::AmbiguityExcluded { .. } => counts.excluded += 1,
                RtkEvent::AmbiguityRestored { .. } => counts.restored += 1,
                RtkEvent::AmbiguityValidationFailed { .. } => counts.failed += 1,
                RtkEvent::AmbiguitySearchFailed { .. } => counts.errors += 1,
                RtkEvent::AmbiguitiesHeld { .. } => counts.holds += 1,
                RtkEvent::TooFewToHold { .. } => counts.too_few_to_hold += 1,
                _ => {}
            }
        }
    }
    let solutions: Vec<&Solution> = solutions.iter().collect();
    let is_fixed = |s: &&&Solution| s.status == SolutionStatus::Fix;
    counts.lines = solutions.len();
    counts.fixed = solutions.iter().filter(is_fixed).count();
    assert_eq!(counts, wanted);
    check_values(RTK_MOVE_RUN, &solutions, &lines, wanted.fixed);
    if !cfg!(debug_assertions) {
        check_whole_c_text(RTK_MOVE_RUN, &solutions);
    }
}

/// The default options of the integer search are those of the option file of the run
/// `gps_ar_default`, but for GLONASS: the file switches it off, the pair has GPS only.
#[test]
fn the_default_search_differs_from_the_option_file_in_glonass_only() {
    let defaults = AmbiguityOptions::default();
    assert_eq!(defaults.mode, AmbiguityMode::FixAndHold);
    assert_eq!(defaults.glonass, GlonassAmbiguity::FixAndHold);
    let mut file = file_options(RTK_DEFAULT_RUN);
    assert_eq!(file.glonass, GlonassAmbiguity::Off);
    file.glonass = defaults.glonass;
    assert_eq!(file, defaults);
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
}

/// An option file of a float run gives the mode off.
#[test]
fn harness_gives_mode_off_for_a_float_run() {
    assert_eq!(file_options("gps_nodyn").mode, AmbiguityMode::Off);
}

/// A mode that the engine does not have stops the harness with its name.
#[test]
#[should_panic(expected = "pos2-gloarmode \"auto\"")]
fn harness_refuses_a_mode_that_the_engine_does_not_have() {
    ambiguity_options(&[("pos2-gloarmode".to_string(), "auto".to_string())]);
}

/// Bounds of the trace values where the build does not give the stored text
/// (`WHOLE_C_TEXT_RULE`): the part of a difference above half a print step, as a share of
/// the C value. A variance within `variance`, a squared norm and the ratio within `norm`.
/// The other last digits come from the math library (`testdata/reference/commands.txt`,
/// section 38, part (i)).
struct TraceBounds {
    /// Of a variance, as a share of the value.
    variance: f64,
    /// Of a squared norm and of the ratio, as a share of the value.
    norm: f64,
}

/// The bounds of every run.
const TRACE_BOUNDS: TraceBounds = TraceBounds {
    variance: 1e-6,
    norm: 3e-5,
};

/// The bound of a float value (cycles), as the bounds of [`TraceBounds`].
const FLOAT_BOUND: f64 = 3e-5;

/// The value of one kind with the largest share of its bound above half a print step.
#[derive(Default)]
struct Worst {
    share: f64,
    text: String,
}

/// The worst value of each kind in one run.
#[derive(Default)]
struct Above {
    float: Worst,
    variance: Worst,
    ratio: Worst,
}

/// One value of the trace, printed by RTKLIB-EX with `decimals`. Where `WHOLE_C_TEXT_RULE`
/// holds, the text of `port` equals that of `c`. Elsewhere `worst` keeps the value with the
/// largest part above half a print step, as a share of `bound`; the caller asserts it.
fn check_printed(what: &str, port: f64, c: f64, decimals: usize, bound: f64, worst: &mut Worst) {
    if WHOLE_C_TEXT_RULE {
        assert_eq!(
            format!("{port:.decimals$}"),
            format!("{c:.decimals$}"),
            "{what}: the text of the value"
        );
        return;
    }
    let half_step = 0.5 * 10_f64.powi(-(decimals as i32));
    let share = ((port - c).abs() - half_step) / bound;
    // a value that is not a number is the worst one
    if share.is_nan() || share > worst.share {
        worst.share = share;
        worst.text = format!("{what}: port {port}, C {c}, bound {bound:.1e} above half a step");
    }
}

/// One search against the lines of the trace.
fn assert_search(
    what: &str,
    port: &AmbiguityAttempt,
    c: &common::FixTraceAttempt,
    above: &mut Above,
) {
    let satellites = |numbers: &[u8]| -> Vec<_> {
        numbers
            .iter()
            .map(|&n| satellite_of_c_number(n).expect("a satellite"))
            .collect()
    };
    let reference: Vec<_> = port.pairs.iter().map(|pair| pair.reference).collect();
    let other: Vec<_> = port.pairs.iter().map(|pair| pair.satellite).collect();
    assert_eq!(reference, satellites(&c.reference), "{what}: references");
    assert_eq!(other, satellites(&c.satellite), "{what}: satellites");
    let Some(verdict) = &c.verdict else {
        assert_eq!(port.outcome, AmbiguityOutcome::TooFewPairs, "{what}");
        assert_eq!(port.ratio, None, "{what}");
        return;
    };
    assert_eq!(port.pairs.len(), verdict.pairs, "{what}: nb");
    assert_eq!(port.pairs.len(), c.float.len(), "{what}: N(0)");
    for (i, pair) in port.pairs.iter().enumerate() {
        check_printed(
            what,
            pair.value,
            c.float[i],
            2,
            FLOAT_BOUND,
            &mut above.float,
        );
        check_printed(
            what,
            pair.variance * 1000.0,
            c.variance[i],
            4,
            TRACE_BOUNDS.variance * c.variance[i],
            &mut above.variance,
        );
        let integer = pair.integer.expect("an integer");
        assert_eq!(integer.round(), c.best[i], "{what}: integer {i}");
    }
    let outcome = if verdict.passed {
        AmbiguityOutcome::Fixed
    } else {
        AmbiguityOutcome::RatioTooLow
    };
    assert_eq!(port.outcome, outcome, "{what}");
    let threshold = port.threshold.expect("a threshold");
    assert_eq!(
        format!("{threshold:.2}"),
        format!("{:.2}", verdict.threshold),
        "{what}"
    );
    let norms = port.squared_norms.expect("norms");
    for (port, c) in norms.iter().zip(&verdict.norms) {
        check_printed(what, *port, *c, 2, TRACE_BOUNDS.norm * c, &mut above.ratio);
    }
    let ratio = norms[1] / norms[0];
    check_printed(
        what,
        ratio,
        verdict.ratio,
        2,
        TRACE_BOUNDS.norm * verdict.ratio,
        &mut above.ratio,
    );
}

/// The events of one epoch against the messages and lines of the trace.
fn assert_events(what: &str, events: &[RtkEvent], c: &FixTraceEpoch) {
    let count = |wanted: fn(&RtkEvent) -> bool| events.iter().filter(|e| wanted(e)).count();
    let message = |start: &str| c.messages.iter().filter(|m| m.starts_with(start)).count();
    let pairs = [
        (
            "skip",
            count(|e| matches!(e, RtkEvent::AmbiguitySearchSkipped { .. })),
            usize::from(c.skipped),
        ),
        (
            "outage",
            count(|e| matches!(e, RtkEvent::OutageReset { .. })),
            c.outages,
        ),
        (
            "point pos error",
            count(|e| matches!(e, RtkEvent::PointPositionFailed { .. })),
            message("point pos error"),
        ),
        (
            "validation failed",
            count(|e| matches!(e, RtkEvent::AmbiguityValidationFailed { .. })),
            message("ambiguity validation failed"),
        ),
        (
            "too few",
            count(|e| matches!(e, RtkEvent::TooFewAmbiguities { .. })),
            message("not enough valid double-differences"),
        ),
        (
            "large residual",
            count(|e| matches!(e, RtkEvent::LargeResidual { .. })),
            message("large residual"),
        ),
        (
            "hold",
            count(|e| {
                matches!(
                    e,
                    RtkEvent::AmbiguitiesHeld { .. } | RtkEvent::TooFewToHold { .. }
                )
            }),
            usize::from(c.held),
        ),
        (
            "too few to hold",
            count(|e| matches!(e, RtkEvent::TooFewToHold { .. })),
            message("not enough sats to hold ambiguity"),
        ),
        (
            "static start over",
            count(|e| matches!(e, RtkEvent::StaticStartFinished { .. })),
            usize::from(c.switched),
        ),
        (
            "static start again",
            count(|e| matches!(e, RtkEvent::StaticStartAgain { .. })),
            usize::from(c.returned),
        ),
        (
            "search failed",
            count(|e| matches!(e, RtkEvent::AmbiguitySearchFailed { .. })),
            0,
        ),
    ];
    for (name, port, wanted) in pairs {
        assert_eq!(port, wanted, "{what}: {name}");
    }
    let satellite = |number: u8| satellite_of_c_number(number).expect("a satellite");
    let (mut excluded, mut restored, mut delayed) = (Vec::new(), Vec::new(), Vec::new());
    for event in events {
        match event {
            RtkEvent::AmbiguityExcluded { satellite } => excluded.push(*satellite),
            RtkEvent::AmbiguityRestored { satellite } => restored.push(*satellite),
            RtkEvent::AmbiguityDelayed {
                satellite,
                frequency,
            } => delayed.push((*satellite, *frequency)),
            _ => {}
        }
    }
    let wanted: Vec<_> = c.excluded.iter().map(|&n| satellite(n)).collect();
    assert_eq!(excluded, wanted, "{what}: excluded");
    let wanted: Vec<_> = c.restored.iter().map(|&n| satellite(n)).collect();
    assert_eq!(restored, wanted, "{what}: restored");
    let wanted: Vec<_> = c.delayed.iter().map(|&(n, f)| (satellite(n), f)).collect();
    assert_eq!(delayed, wanted, "{what}: delayed");
}

/// The satellites, the states and the fixed values of each epoch of the run `name` against
/// the status file of the C program. `wanted`: epochs and rows of `$SAT` by the flag (not
/// used, left out, used, held).
fn check_status_file(name: &str, epochs_wanted: usize, lines_wanted: usize, wanted: [usize; 4]) {
    let run = read_rtk_run(name);
    let stat = parse_stat(&expected_status(name));
    let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
    let mut largest = FieldLargest::default();
    let mut writers = writers();
    let mut epochs = stat.iter();
    // rows of `$SAT` by the flag: not used, left out, used, held
    let mut flags = [0_usize; 4];
    let mut count = 0;
    for (index, epoch) in run.rover.iter().enumerate() {
        let base = run.engine_base(index);
        let Ok(solution) = rtk.solve(epoch, &base, &run.base_position, &run.nav) else {
            continue;
        };
        let c = epochs.next().expect("a status epoch");
        assert_status_views(
            &format!("{name}: "),
            index,
            &rtk,
            &solution,
            c,
            &mut largest,
            STAT_VARIANCE_BOUND,
        );
        for writer in &mut writers {
            writer.write_rtk(&solution, &rtk).expect("written");
        }
        for view in rtk.satellites().iter().filter(|view| view.spp_valid) {
            for status in &view.frequencies {
                let at = match status.ambiguity {
                    AmbiguityUse::NotUsed => 0,
                    AmbiguityUse::LeftOut => 1,
                    AmbiguityUse::Used => 2,
                    _ => 3,
                };
                flags[at] += 1;
            }
        }
        count += 1;
    }
    assert_eq!(count, epochs_wanted, "{name}");
    assert_eq!(flags, wanted, "{name}");
    largest.print(name);
    let lines = check_writers(name, writers, information_of(name));
    assert_eq!(lines, lines_wanted, "{name}: status lines");
}

/// The positions of the first `AUTO_EPOCHS` epochs of `multi_ar_auto` with the integer search
/// off and the GLONASS mode `glonass`, and the first GLONASS receiver bias after each.
fn auto_positions(
    ionosphere: Option<RtkIonosphere>,
    glonass: GlonassAmbiguity,
) -> Vec<([f64; 3], Option<f64>)> {
    let run = read_rtk_run("multi_ar_auto");
    let mut options = pair_options(&run);
    options.ionosphere = ionosphere.unwrap_or(options.ionosphere);
    options.ambiguity.mode = AmbiguityMode::Off;
    options.ambiguity.glonass = glonass;
    options.ambiguity.glonass_bias = AUTO_BIAS;
    options.ambiguity.glonass_bias_variance = AUTO_BIAS_VARIANCE;
    let mut rtk = Rtk::new(options).expect("valid options");
    run.rover
        .iter()
        .take(AUTO_EPOCHS)
        .enumerate()
        .map(|(index, epoch)| {
            let base = run.engine_base(index);
            let solution = rtk
                .solve(epoch, &base, &run.base_position, &run.nav)
                .expect("a solution");
            (solution.position.into_array(), rtk.states().glonass_bias[0])
        })
        .collect()
}

/// Epochs of `auto_positions`, and the start value (m) and start variance (m^2) of the bias.
const AUTO_EPOCHS: usize = 20;
const AUTO_BIAS: f64 = 0.05;
const AUTO_BIAS_VARIANCE: f64 = 0.01;

/// With the ionosphere-free combination auto calibration changes no position and the bias
/// keeps its start value plus 0.000001, as in RTKLIB-EX (`testdata/reference/commands.txt`
/// states the changed program of the run). Without the combination, with the ionosphere of
/// the option file, every position differs.
#[test]
fn auto_calibration_changes_nothing_with_the_ionosphere_free_combination() {
    let iono_free = Some(RtkIonosphere::IonoFree);
    let on = auto_positions(iono_free, GlonassAmbiguity::On);
    let auto = auto_positions(iono_free, GlonassAmbiguity::AutoCalibration);
    assert_eq!(auto.len(), AUTO_EPOCHS);
    for (index, (on, auto)) in on.iter().zip(&auto).enumerate() {
        assert_eq!(auto.0, on.0, "epoch {index}: position");
        assert_eq!(auto.1, Some(AUTO_BIAS + 1e-6), "epoch {index}: bias");
    }
    let on = auto_positions(None, GlonassAmbiguity::On);
    let auto = auto_positions(None, GlonassAmbiguity::AutoCalibration);
    for (index, (on, auto)) in on.iter().zip(&auto).enumerate() {
        assert_ne!(auto.0, on.0, "epoch {index}: position of the control");
    }
}

#[test]
fn multi_ar_auto_agrees_with_the_stored_c_run() {
    check_stored_run("multi_ar_auto", 120, 118, [143, 0, 44, 0, 0, 25]);
    check_holds("multi_ar_auto", (109, 0));
}

#[test]
fn multi_ar_auto_agrees_with_the_c_status_file() {
    check_status_file("multi_ar_auto", 120, 9064, [1731, 145, 490, 6098]);
}

#[test]
fn gps_ar_cont_agrees_with_the_c_status_file() {
    check_status_file("gps_ar_cont", 115, 1795, [56, 0, 1394, 0]);
}

#[test]
fn gps_ar_gap_agrees_with_the_c_status_file() {
    check_status_file("gps_ar_gap", 11, 173, [14, 0, 126, 0]);
}

#[test]
fn gps_ar_hold_agrees_with_the_c_status_file() {
    check_status_file("gps_ar_hold", 115, 1795, [56, 0, 266, 1128]);
}

/// With the mode off the engine searches nothing: no ratio, no attempt, no fixed state and
/// no event of the search.
#[test]
fn the_mode_off_gives_no_search() {
    let run = read_rtk_run("gps_ar_cont");
    let mut options = pair_options(&run);
    options.ambiguity.mode = AmbiguityMode::Off;
    let mut rtk = Rtk::new(options).expect("valid options");
    let mut solved = 0;
    for (index, epoch) in run.rover.iter().enumerate() {
        let base = run.engine_base(index);
        let result = rtk.solve(epoch, &base, &run.base_position, &run.nav);
        if let Ok(solution) = result {
            assert_eq!(solution.ratio, None, "epoch {index}");
            assert_ne!(solution.status, SolutionStatus::Fix, "epoch {index}");
            solved += 1;
        }
        assert!(rtk.ambiguity_attempts().is_empty(), "epoch {index}");
        assert!(rtk.fixed_states().is_none(), "epoch {index}");
        let search = rtk.events().iter().any(|event| {
            matches!(
                event,
                RtkEvent::AmbiguitySearchSkipped { .. }
                    | RtkEvent::TooFewAmbiguities { .. }
                    | RtkEvent::AmbiguityValidationFailed { .. }
                    | RtkEvent::AmbiguitySearchFailed { .. }
            )
        });
        assert!(!search, "epoch {index}");
    }
    assert_eq!(solved, 115);
}

/// The GLONASS mode fix-and-hold in the mode continuous: nothing is ever held, so no search
/// has a GLONASS pair. With the ionosphere-free combination no search and no hold runs. In
/// both no channel bias is learned. Source: the rules of RTKLIB-EX (source read).
#[test]
fn glonass_fix_and_hold_needs_a_hold() {
    let run = read_rtk_run("multi_ar_glo");
    for (mode, ionosphere) in [
        (AmbiguityMode::Continuous, RtkIonosphere::Off),
        (AmbiguityMode::FixAndHold, RtkIonosphere::IonoFree),
    ] {
        let mut options = pair_options(&run);
        (options.ambiguity.mode, options.ionosphere) = (mode, ionosphere);
        let mut rtk = Rtk::new(options).expect("valid options");
        let mut searches = 0;
        for (index, epoch) in run.rover.iter().enumerate() {
            let _ = rtk.solve(epoch, &run.engine_base(index), &run.base_position, &run.nav);
            let pairs = rtk.ambiguity_attempts().iter().flat_map(|a| &a.pairs);
            for pair in pairs {
                assert_ne!(pair.satellite.system(), System::Glonass, "epoch {index}");
            }
            searches += rtk.ambiguity_attempts().len();
            let held = rtk.events().iter().any(|event| {
                matches!(
                    event,
                    RtkEvent::AmbiguitiesHeld { .. } | RtkEvent::TooFewToHold { .. }
                )
            });
            assert!(!held, "{mode:?}: epoch {index}");
            let satellites = rtk.satellites();
            let mut frequencies = satellites.iter().flat_map(|s| &s.frequencies);
            assert!(
                frequencies.all(|f| f.channel_bias.is_none()),
                "epoch {index}"
            );
        }
        assert_eq!(searches > 0, mode == AmbiguityMode::Continuous, "{mode:?}");
    }
}

/// With the ionosphere-free combination and the mode continuous, every value equals that of
/// the same run with the mode off (known difference KD-RK17). The expected values come from
/// the float run of this engine: a property, no value of RTKLIB-EX.
#[test]
fn the_ionosphere_free_combination_stays_float() {
    let run = read_rtk_run("gps_ar_cont");
    let mut options = pair_options(&run);
    options.ionosphere = RtkIonosphere::IonoFree;
    let mut float_options = options.clone();
    float_options.ambiguity.mode = AmbiguityMode::Off;
    let mut rtk = Rtk::new(options).expect("valid options");
    let mut float = Rtk::new(float_options).expect("valid options");
    let mut solved = 0;
    for (index, epoch) in run.rover.iter().enumerate() {
        let base = run.engine_base(index);
        let result = rtk.solve(epoch, &base, &run.base_position, &run.nav);
        let wanted = float.solve(epoch, &base, &run.base_position, &run.nav);
        assert_eq!(result, wanted, "epoch {index}");
        assert_eq!(rtk.events(), float.events(), "epoch {index}");
        assert_eq!(rtk.states(), float.states(), "epoch {index}");
        assert_eq!(rtk.satellites(), float.satellites(), "epoch {index}");
        assert!(rtk.ambiguity_attempts().is_empty(), "epoch {index}");
        solved += usize::from(result.is_ok());
    }
    assert_eq!(solved, 115);
}

/// The lines and the fixed lines of the run with dynamics.
const DYNAMICS_LINES: usize = 120;
const DYNAMICS_FIXED: usize = 118;

/// The largest distance (m) of a line and of a fixed line of the run with dynamics from the
/// position of the surveyed marks: a guard against jumps (the form that RTKLIB-EX uses is
/// off by metres to kilometres), not a claim of accuracy. The distance of the fixed lines is
/// about the offset of the two antennas, which the engine does not model.
const DYNAMICS_LINE_ERROR: f64 = 1.0;
const DYNAMICS_FIXED_ERROR: f64 = 0.15;

/// The largest distance (m) of the unmoved run from the surveyed position (the first line,
/// code only), as the guide page of the fixed defects states it.
const DYNAMICS_LARGEST_ERROR: f64 = 0.46;

/// The base position (m, ECEF) of the option file of the run with dynamics.
fn dynamics_base() -> [f64; 3] {
    let conf = conf_entries(&read_rtk_run_file(RTK_DYNAMICS_RUN, ".conf"));
    [1, 2, 3].map(|axis| {
        let value = conf_value(&conf, &format!("ant2-pos{axis}"));
        value.parse::<f64>().expect("base position")
    })
}

/// Whether `lines` of the run with dynamics, with the base position `base`, have the counts
/// of the run and lie within the distances above from the surveyed position; the reason when
/// not.
fn check_truth(lines: &[PosLine], base: [f64; 3]) -> Result<(), String> {
    let fixed = lines.iter().filter(|line| line.q == 1).count();
    if (lines.len(), fixed) != (DYNAMICS_LINES, DYNAMICS_FIXED) {
        return Err(format!("{} lines, {fixed} fixed", lines.len()));
    }
    check_distances(lines, base)
}

/// Whether each line of `lines` lies within its distance above from the surveyed position of
/// the base position `base`; the first one that does not when not.
fn check_distances(lines: &[PosLine], base: [f64; 3]) -> Result<(), String> {
    for (index, (line, error)) in lines.iter().zip(vector_errors(lines, base)).enumerate() {
        let bound = if line.q == 1 {
            DYNAMICS_FIXED_ERROR
        } else {
            DYNAMICS_LINE_ERROR
        };
        // negated so that a value that is not a number fails
        let within = error <= bound;
        if !within {
            return Err(format!("line {index}: {error} m, bound {bound} m"));
        }
    }
    Ok(())
}

/// The solution lines of the engine for the run with dynamics, with the base position `base`.
fn dynamics_lines(base: [f64; 3]) -> Vec<PosLine> {
    let mut run = read_rtk_run(RTK_DYNAMICS_RUN);
    run.base_position = EcefPosition::try_from(base).expect("base position");
    let outcome = run_engine(&run, pair_options(&run));
    let solutions: Vec<&Solution> = outcome.results.iter().flatten().collect();
    parse_pos_lines(&pos_solution_lines(&solutions).join("\n"))
}

/// The run with dynamics and 30 s epochs (known difference KD-RK18 of the module
/// documentation of `rtklib2_core::rtk`): 120 lines, 118 fixed, each against the line of the
/// changed C program, with the whole text where rule RT holds, and no deviation printed as
/// 0. The run has no trace, so it is not checked by searches and events.
#[test]
fn multi_ar_dyn_agrees_with_the_changed_c_program() {
    check_run(RTK_DYNAMICS_RUN, DYNAMICS_LINES, DYNAMICS_FIXED);
    let lines = dynamics_lines(dynamics_base());
    assert_eq!(soundness_counts(&lines), [0, 0], "zero and over");
}

/// The same run against the surveyed marks: see [`check_truth`]; the largest distance of any
/// line is 0.457 m.
#[test]
fn multi_ar_dyn_lies_at_the_surveyed_position() {
    let base = dynamics_base();
    let lines = dynamics_lines(base);
    check_truth(&lines, base).unwrap();
    let largest = vector_errors(&lines, base).into_iter().fold(0.0, f64::max);
    println!("multi_ar_dyn: largest distance from the surveyed position {largest:.4} m");
    assert!(largest <= DYNAMICS_LARGEST_ERROR, "{largest} m");
}

/// The check of the surveyed position can fail: the stored file of the unchanged C program,
/// which writes 26 lines that are up to 40 km off, does not pass it.
#[test]
fn the_unchanged_program_fails_the_check_of_the_surveyed_position() {
    let base = dynamics_base();
    let lines = parse_pos_lines(&read_original_run_file(RTK_DYNAMICS_RUN, ".pos"));
    assert_eq!(lines.len(), 26);
    // the count of the lines and their distances fail, each on its own
    assert!(check_truth(&lines, base).is_err());
    assert!(check_distances(&lines, base).is_err());
    let largest = vector_errors(&lines, base).into_iter().fold(0.0, f64::max);
    assert!((40_000.0..41_000.0).contains(&largest), "{largest} m");
}

/// The result does not hang on the last digits of the input: the base position is moved by 0
/// to 7 um along X, and each move gives the counts and the distances of [`check_truth`].
/// Only in a release build, as the eight runs take minutes in a debug build.
#[cfg(not(debug_assertions))]
#[test]
fn multi_ar_dyn_lies_at_the_surveyed_position_for_moved_base_positions() {
    let stored = dynamics_base();
    for microns in 0..8 {
        let mut base = stored;
        base[0] += f64::from(microns) * 1e-6;
        check_truth(&dynamics_lines(base), base)
            .unwrap_or_else(|error| panic!("{microns} um: {error}"));
    }
}

/// Each tenth epoch of the run with dynamics: 300 s between the epochs.
const LONG_STEP: usize = 10;

/// With 300 s between the epochs and dynamics on the precision of `f64` is at its limit.
/// Each epoch gives a position within the bounds of [`check_truth`], or
/// [`Error::SingularMatrix`]: never a wrong position without an error. How many epochs give
/// the error depends on the last bits and is only printed.
#[test]
fn multi_ar_dyn_with_300_s_epochs_gives_a_right_position_or_an_error() {
    let run = read_rtk_run(RTK_DYNAMICS_RUN);
    let base = dynamics_base();
    let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
    let (mut solutions, mut errors) = (Vec::new(), 0);
    for index in (0..run.rover.len()).step_by(LONG_STEP) {
        let epoch = &run.rover[index];
        match rtk.solve(epoch, &run.engine_base(index), &run.base_position, &run.nav) {
            Ok(solution) => solutions.push(solution),
            Err(Error::SingularMatrix) => errors += 1,
            Err(error) => panic!("epoch {index}: {error}"),
        }
    }
    let lines: Vec<&Solution> = solutions.iter().collect();
    let lines = parse_pos_lines(&pos_solution_lines(&lines).join("\n"));
    println!("{} positions, {errors} errors", lines.len());
    assert!(!lines.is_empty(), "{errors} errors");
    check_distances(&lines, base).unwrap();
}
