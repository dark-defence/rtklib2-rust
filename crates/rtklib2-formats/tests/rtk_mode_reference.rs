//! The RTK modes `dgps` and `fixed` against the output of the C program.
//!
//! The eight runs of the harness list `RTK_MODE_RUNS` use stored public data: `rtk_<name>.conf`, `.pos` and
//! `.pos.stat` of `testdata/reference` are the option file and the output of the C program
//! built from the reference commit, for the input files of `rtk_run_inputs`; where `stable/`
//! has a file of the changed program (`commands.txt`, section 67), that file is used. The
//! run `multi_dgps_auto` has no status file. In the mode
//! `fixed` a solution line shows the given position, so the status file (residuals,
//! ionosphere, biases) is the main proof there.

mod common;

mod float_doppler;

mod rtk_harness;

mod status_text;

use common::{
    DEVIATION_BOUND, Largest, POSITION_BOUND, PosLine, RTK_RATIO_BOUND, assert_pos_values,
    parse_pos_lines, print_largest, read_rtk_run_file,
};
use float_doppler::cast_dopplers;
use rtk_harness::{
    WHOLE_C_TEXT_RULE, check_whole_c_text, pair_options, pos_solution_lines,
    pos_solution_text_lines, read_rtk_run,
};
use rtklib2_core::rtk::Rtk;
use rtklib2_core::spp::{Solution, SolutionStatus};
use status_text::{check_writers, information_of, writers};

/// What the C files of a run hold: the solution lines, how many of them have Q 1, 2 and 4,
/// and the lines of the status file (all with level `residual`).
struct Counts {
    run: &'static str,
    lines: usize,
    q: [usize; 3],
    /// `None`: the run has no status file.
    status_lines: Option<usize>,
}

/// The counts of the files of the C program, by `grep -vc '^%'` on `.pos` (the Q column by
/// hand) and `wc -l` on `.pos.stat`.
const COUNTS: [Counts; 8] = [
    Counts {
        run: "gps_dgps",
        lines: 115,
        q: [0, 0, 115],
        status_lines: Some(1795),
    },
    Counts {
        run: "gps_dgps_reject",
        lines: 115,
        q: [0, 0, 115],
        status_lines: Some(1795),
    },
    Counts {
        run: "multi_dgps_iono",
        lines: 12,
        q: [0, 0, 12],
        status_lines: Some(1329),
    },
    Counts {
        run: "gps_fixed_iono",
        lines: 115,
        q: [115, 0, 0],
        status_lines: Some(2520),
    },
    Counts {
        run: "gps_fixed_dyn",
        lines: 120,
        q: [120, 0, 0],
        status_lines: Some(1860),
    },
    Counts {
        run: "multi_fixed_ar",
        lines: 12,
        q: [5, 7, 0],
        status_lines: Some(882),
    },
    Counts {
        run: "gps_dgps_dyn",
        lines: 120,
        q: [0, 0, 120],
        status_lines: Some(1860),
    },
    Counts {
        run: "multi_dgps_auto",
        lines: 120,
        q: [0, 0, 120],
        status_lines: None,
    },
];

/// The runs whose position covariances are rounded to `f32` before the comparison of
/// the text, as C holds them (known difference K10 of `rtklib2_formats::pos`):
/// `multi_fixed_ar` for the sign of a covariance that prints as zero, `gps_dgps_dyn`
/// for the last digit of a deviation, because code-only deviations are metres. A listed
/// run differs from C in a line without the rounding.
const ROUNDED_COVARIANCE_RUNS: [&str; 2] = ["multi_fixed_ar", "gps_dgps_dyn"];

/// Rounds each covariance to `f32` and back.
fn round_covariances(solutions: &mut [Solution]) {
    for solution in solutions {
        for value in solution.covariance.iter_mut().flatten() {
            *value = f64::from(*value as f32);
        }
    }
}

/// The asserts of one solution and its line of the `.pos` file: week, time, position, Q, ns
/// and deviations within the bounds of the other RTK runs, the age text and the ratio.
fn check_line(run: &str, index: usize, solution: &Solution, line: &PosLine, largest: &mut Largest) {
    assert_pos_values(
        &format!("{run}: "),
        index,
        solution,
        line,
        largest,
        POSITION_BOUND,
        DEVIATION_BOUND,
    );
    let age = solution.age.expect("an age");
    assert_eq!(
        format!("{age:.2}"),
        format!("{:.2}", line.age),
        "{run}: age of line {index}"
    );
    let ratio = solution.ratio.unwrap_or(0.0);
    assert!(
        (ratio - line.ratio).abs() <= RTK_RATIO_BOUND,
        "{run}: ratio of line {index}: {ratio}, C {}",
        line.ratio
    );
}

/// Without the rounding, a listed run differs from the C text in at least one solution
/// line; else its entry is not needed. Only a build that has the text of C shows it.
fn check_rounding_is_needed(run: &str, solutions: &[Solution]) {
    if !WHOLE_C_TEXT_RULE {
        return;
    }
    let text = read_rtk_run_file(run, ".pos");
    let written = pos_solution_lines(&solutions.iter().collect::<Vec<_>>());
    let stored = pos_solution_text_lines(&text);
    assert!(
        written.iter().zip(&stored).any(|(a, b)| a.as_str() != *b),
        "{run}: every line equals C without rounding; take the run out of the list"
    );
}

/// One run through the engine, epoch by epoch: every solution line within the bounds, and
/// the status text at both levels as the C file (`check_writers`). In a release build on
/// macOS on ARM64 the solution lines and the status text are the C text (rule RT), for the
/// runs of [`ROUNDED_COVARIANCE_RUNS`] after their covariances are rounded.
fn check_run(name: &str) {
    let counts = COUNTS
        .iter()
        .find(|counts| counts.run == name)
        .expect("a run of COUNTS");
    let mut run = read_rtk_run(name);
    // the Doppler as C holds it (`cast_dopplers`)
    cast_dopplers(&mut run.rover);
    cast_dopplers(&mut run.base);
    let lines = parse_pos_lines(&read_rtk_run_file(name, ".pos"));
    assert_eq!(lines.len(), counts.lines, "{name}: C lines");
    let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
    let mut writers = writers();
    let mut solutions = Vec::new();
    for (index, rover) in run.rover.iter().enumerate() {
        let base = run.engine_base(index);
        let Ok(solution) = rtk.solve(rover, &base, &run.base_position, &run.nav) else {
            continue;
        };
        for writer in &mut writers {
            writer.write_rtk(&solution, &rtk).expect("written");
        }
        solutions.push(solution);
    }
    assert_eq!(solutions.len(), lines.len(), "{name}: solutions");
    let mut largest = Largest::default();
    for (index, (solution, line)) in solutions.iter().zip(&lines).enumerate() {
        check_line(name, index, solution, line, &mut largest);
    }
    println!("{name}:");
    print_largest(&largest);
    let q = [
        SolutionStatus::Fix,
        SolutionStatus::Float,
        SolutionStatus::Dgps,
    ]
    .map(|status| solutions.iter().filter(|s| s.status == status).count());
    assert_eq!(q, counts.q, "{name}: Q 1, 2 and 4");
    if ROUNDED_COVARIANCE_RUNS.contains(&name) {
        check_rounding_is_needed(name, &solutions);
        round_covariances(&mut solutions);
    }
    check_whole_c_text(name, &solutions.iter().collect::<Vec<_>>());
    if let Some(expected) = counts.status_lines {
        assert!(information_of(name).is_empty(), "{name}: information");
        let status_lines = check_writers(name, writers, &[]);
        assert_eq!(status_lines, expected, "{name}: status lines");
    }
}

#[test]
fn gps_dgps_agrees_with_the_c_program() {
    check_run("gps_dgps");
}

#[test]
fn gps_dgps_reject_agrees_with_the_c_program() {
    check_run("gps_dgps_reject");
}

#[test]
fn multi_dgps_iono_agrees_with_the_c_program() {
    check_run("multi_dgps_iono");
}

#[test]
fn gps_fixed_iono_agrees_with_the_c_program() {
    check_run("gps_fixed_iono");
}

#[test]
fn gps_fixed_dyn_agrees_with_the_c_program() {
    check_run("gps_fixed_dyn");
}

#[test]
fn multi_fixed_ar_agrees_with_the_c_program() {
    check_run("multi_fixed_ar");
}

#[test]
fn gps_dgps_dyn_agrees_with_the_c_program() {
    check_run("gps_dgps_dyn");
}

#[test]
fn multi_dgps_auto_agrees_with_the_c_program() {
    check_run("multi_dgps_auto");
}
