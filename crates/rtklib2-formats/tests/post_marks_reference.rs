//! The positions at time marks of `rtklib2_core::post::process` and their lines of
//! `PosWriter::write_mark`, against the stored events files of the C program.
//!
//! Source of the expected values: the C program `rnx2rtkp` built from the reference commit
//! and its runs of `testdata/reference/commands.txt` (sections 42 and 61). RTKLIB-EX leaves
//! out the line of some marks (known difference KD-PP15 of `rtklib2_core::post`): each test
//! says where the added line comes from. The marks of all inputs are made up.
//!
//! In a release build on macOS ARM64 every line must equal the C text. In every other build a
//! line with a position has the time, status, number of satellites and age of C, and every
//! other number lies within one step of its last printed digit.

mod common;

use std::ops::ControlFlow;

use common::{
    PRINTED_POSITION_STEPS, assert_printed_position, read_reference_text,
    read_stable_or_original_text, testdata,
};
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::{EcefPosition, EcefVector, ecef_to_enu, ecef_to_geodetic};
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::post::{Direction, PostInput, PostMethod, PostSolution, process};
use rtklib2_core::time::Time;
use rtklib2_formats::options::{OptionSet, read_options_file};
use rtklib2_formats::pos::{PosOptions, PosWriter};
use rtklib2_formats::rinex::{
    ObsReadOptions, RinexObs, join_obs, read_nav_file, read_obs, read_obs_file, read_obs_with,
};

const ROVER: &str = "reference/ubx_20080526_tm2_304.obs";
const BASE: &str = "reference/ubx_20080526_304.obs";
const NAV: &str = "reference/ubx_20080526_304.nav";

/// The line of the mark behind the last epoch, which RTKLIB-EX does not write.
const LAST_LINE: &str = "1481   107988.500   Q=0, Time mark is not valid\n";

/// The same in the date and time form of UTC, which is 14 s behind GPS time.
const LAST_LINE_UTC: &str = "2008/05/26 05:59:34.500   Q=0, Time mark is not valid\n";

/// The largest distance of a position from the straight line through two printed positions,
/// and of a position turned to east, north and up from the printed one (m): each printed
/// value has 4 decimals of a metre or 9 of a degree.
const LINE_TOLERANCE: f64 = 0.0002;

/// The inputs of one run.
struct Run {
    set: OptionSet,
    rover: RinexObs,
    base: Vec<ObsEpoch>,
    base_position: EcefPosition,
    nav: Navigation,
    pos: PosOptions,
    direction: Direction,
}

/// The run of the stored option file `post_<name>.conf`.
fn read_run(name: &str) -> Run {
    read_run_with(testdata("reference").join(format!("post_{name}.conf")))
}

fn read_run_with(conf: std::path::PathBuf) -> Run {
    let (set, _) = read_options_file(conf).expect("option file");
    let (pos, _) = set.pos_options();
    // The option set does not take a combined direction.
    let word = set.get("pos1-soltype").expect("a key").to_string();
    let direction = match word.as_str() {
        "combined" => Direction::Combined,
        "backward" => Direction::Backward,
        _ => Direction::Forward,
    };
    Run {
        base_position: set.base_position().unwrap_or(EcefPosition::from_raw([
            -3_869_317.0,
            3_436_570.0,
            3_717_371.0,
        ])),
        set,
        pos,
        direction,
        rover: read_obs_file(testdata(ROVER)).expect("rover file"),
        base: read_obs_file(testdata(BASE)).expect("base file").epochs,
        nav: read_nav_file(testdata(NAV)).expect("navigation file"),
    }
}

/// Solves `run`; the observer stops the run after `stop` calls.
fn solve(run: &Run, stop: Option<usize>) -> PostSolution {
    let (mut options, _) = run.set.post_options();
    let mut input = match options.method {
        PostMethod::Single(_) => PostInput::single(&run.rover.epochs, &run.nav),
        _ => {
            options.direction = run.direction;
            PostInput::relative(&run.rover.epochs, &run.base, run.base_position, &run.nav)
        }
    };
    input.marks = &run.rover.marks;
    let mut calls = 0;
    process(&input, &options, &mut |_| {
        calls += 1;
        if stop == Some(calls) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .expect("options")
}

/// The lines that `write` adds to the header of a writer.
fn lines(pos: &PosOptions, write: impl FnOnce(&mut PosWriter<Vec<u8>>)) -> Vec<String> {
    let header = PosWriter::with_options(Vec::new(), None, pos)
        .expect("options")
        .into_inner();
    let mut writer = PosWriter::with_options(Vec::new(), None, pos).expect("options");
    write(&mut writer);
    let text = writer.into_inner().split_off(header.len());
    let text = String::from_utf8(text).expect("text");
    text.split_inclusive('\n').map(String::from).collect()
}

fn mark_lines(pos: &PosOptions, result: &PostSolution) -> Vec<String> {
    lines(pos, |writer| {
        for mark in &result.marks {
            writer.write_mark(mark).expect("write");
        }
    })
}

fn solution_lines(pos: &PosOptions, result: &PostSolution) -> Vec<String> {
    lines(pos, |writer| {
        for solution in &result.solutions {
            writer.write(solution).expect("write");
        }
    })
}

/// The data lines of a stored file of the C program, with their line ends.
fn c_lines(name: &str) -> Vec<String> {
    read_stable_or_original_text(name)
        .split_inclusive('\n')
        .filter(|line| !line.starts_with('%'))
        .map(String::from)
        .collect()
}

/// Checks lines against those of C by the rule of the module doc.
fn assert_lines(context: &str, port: &[String], c: &[String]) {
    assert_eq!(port.len(), c.len(), "{context}: lines {port:#?}");
    for (index, (port, c)) in port.iter().zip(c).enumerate() {
        let at = format!("{context}: line {index}");
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) && !cfg!(debug_assertions)
            || c.contains("not valid")
        {
            assert_eq!(port, c, "{at}");
        } else {
            assert_near(&at, port, c);
        }
    }
}

fn assert_near(at: &str, port: &str, c: &str) {
    let [port, c] = [port, c].map(|line| line.split_whitespace().collect::<Vec<_>>());
    assert_eq!(port.len(), c.len(), "{at}: words");
    assert_eq!(port[..2], c[..2], "{at}: time");
    let q = 2 + assert_printed_position(at, &port, &c);
    // Q, the number of satellites and, behind the six deviations, the age.
    for word in [q, q + 1, q + 8] {
        assert_eq!(port[word], c[word], "{at}: word {word}");
    }
    for (port, c) in port[q + 2..].iter().zip(&c[q + 2..]) {
        let decimals = c.split_once('.').map_or(0, |(_, decimals)| decimals.len());
        let step = 10_f64.powi(-(decimals as i32));
        let [port, c] = [port, c].map(|word| word.parse::<f64>().expect("number"));
        assert!(
            (port - c).abs() <= (PRINTED_POSITION_STEPS as f64 + 0.01) * step,
            "{at}: {port} against {c}"
        );
    }
}

/// The C lines of the events file of `name`, and `last`.
fn with_last(name: &str, last: &str) -> Vec<String> {
    let mut lines = c_lines(&format!("post_{name}_events.pos"));
    assert_eq!(lines.len(), 5, "{name}: lines of the C file");
    lines.push(last.to_string());
    lines
}

fn check_events(name: &str, expected: &[String]) {
    let run = read_run(name);
    let result = solve(&run, None);
    assert_lines(name, &mark_lines(&run.pos, &result), expected);
}

fn positions(result: &PostSolution) -> usize {
    result.marks.iter().filter(|m| m.solution.is_some()).count()
}

#[test]
fn single_and_combined_runs_write_the_c_lines_and_the_last_mark() {
    for name in ["mark_single", "mark_comb"] {
        check_events(name, &with_last(name, LAST_LINE));
    }
}

/// The run of section 42 with a base position on the command line.
#[test]
fn a_run_of_a_kinematic_option_file_writes_the_c_lines_and_the_last_mark() {
    let mut run = read_run_with(testdata("options").join("f9p_ppk.conf"));
    run.base_position = EcefPosition::from_raw([-3_869_317.0, 3_436_570.0, 3_717_371.0]);
    let result = solve(&run, None);
    let last = "2008/05/26 05:59:48.500   Q=0, Time mark is not valid\n";
    let expected = with_last("opt_ppk", last);
    assert_lines("opt_ppk", &mark_lines(&run.pos, &result), &expected);
}

#[test]
fn a_backward_run_writes_the_last_mark_first() {
    let mut expected = c_lines("post_mark_back_events.pos");
    expected.insert(0, LAST_LINE.to_string());
    check_events("mark_back", &expected);
}

#[test]
fn a_mark_without_position_has_the_words_of_c() {
    check_events("mark_bad", &with_last("mark_bad", LAST_LINE));
    let run = read_run("mark_bad");
    let result = solve(&run, None);
    assert_eq!((result.marks.len(), positions(&result)), (6, 1));
}

/// A combined run of RTKLIB-EX writes one not valid line for each epoch, so it loses a mark
/// and writes a line out of its place. The four first lines are those of the forward run
/// `mark_fore_bad` of C, the position is that of the combined run of C.
#[test]
fn a_combined_run_writes_each_mark_at_its_place() {
    let forward = c_lines("post_mark_fore_bad_events.pos");
    let combined = c_lines("post_mark_comb_bad_events.pos");
    let position = combined
        .iter()
        .find(|line| line.starts_with("2008/05/26 05:59:46.500"))
        .expect("the line with a position");
    let mut expected = forward[..4].to_vec();
    expected.push(position.clone());
    expected.push(LAST_LINE_UTC.to_string());
    check_events("mark_comb_bad", &expected);
    check_events("mark_fore_bad", &with_last("mark_fore_bad", LAST_LINE_UTC));
}

/// RTKLIB-EX writes no line for a run with output as east, north and up. The expected values
/// are the lines of the run `vel_xyz` of C, which differs in the form of the output only,
/// turned by the base position. Rover and base are one recording, so the values are near 0.
#[test]
fn east_north_up_has_a_line_for_each_mark() {
    let run = read_run("form_vel_enu");
    let mut pos = run.pos.clone();
    pos.base = Some(run.base_position);
    let lines = mark_lines(&pos, &solve(&run, None));
    let xyz = c_lines("post_vel_xyz_events.pos");
    assert_eq!((lines.len(), xyz.len()), (6, 5), "lines: {lines:#?}");
    assert_eq!(lines[5], LAST_LINE);
    let base = run.base_position.into_array();
    let numbers = |line: &str| -> Vec<f64> {
        line.split_whitespace()
            .map(|w| w.parse().expect("number"))
            .collect()
    };
    for (line, c) in lines.iter().zip(&xyz) {
        let (line, c) = (numbers(line), numbers(c));
        assert_eq!(line[..2], c[..2], "time");
        let vector = EcefVector::from_raw(std::array::from_fn(|k| c[k + 2] - base[k]));
        let enu = ecef_to_enu(&ecef_to_geodetic(&run.base_position), &vector).into_array();
        for k in 0..3 {
            assert!((line[k + 2] - enu[k]).abs() <= LINE_TOLERANCE, "{line:?}");
        }
    }
}

/// Time of week (s) and position (degrees, degrees, m) of a printed line.
fn printed(line: &str) -> (f64, [f64; 3]) {
    let words: Vec<&str> = line.split_whitespace().collect();
    let number = |index: usize| words[index].parse::<f64>().expect("number");
    (number(1), [number(2), number(3), number(4)])
}

/// The offset of position `b` from position `a` on north, east and up (m).
fn offset(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        (b[0] - a[0]).to_radians() * RE_WGS84,
        (b[1] - a[1]).to_radians() * RE_WGS84 * a[0].to_radians().cos(),
        b[2] - a[2],
    ]
}

/// Checks that `line` lies on the straight line through the lines `first` and `second`.
fn assert_on_line(line: &str, first: &str, second: &str) {
    let [(t, p), (t1, p1), (t2, p2)] = [line, first, second].map(printed);
    let part = (t - t1) / (t2 - t1);
    let (step, got) = (offset(p1, p2), offset(p1, p));
    for k in 0..3 {
        let distance = (got[k] - part * step[k]).abs();
        assert!(distance <= LINE_TOLERANCE, "{line} axis {k}: {distance}");
    }
}

/// The line of C of the time of week `tow`.
fn line_at(lines: &[String], tow: &str) -> String {
    let found = lines.iter().find(|line| line.contains(tow));
    found.expect("a line of the time").clone()
}

/// With a step of 5 s the marks lie between other epochs; one lies before its two epochs.
#[test]
fn a_step_draws_each_mark_through_the_kept_epochs() {
    let mut run = read_run("mark_single");
    let mut options = ObsReadOptions::default();
    options.interval = Some(5.0);
    let text = std::fs::read(testdata(ROVER)).expect("rover file");
    run.rover = read_obs_with(&text[..], &options).expect("rover file");
    let result = solve(&run, None);
    let lines = mark_lines(&run.pos, &result);
    assert_eq!((result.solutions.len(), lines.len()), (5, 6));
    let c = c_lines("post_mark_single.pos");
    let epochs = ["107965", "107970", "107975", "107980", "107985"].map(|t| line_at(&c, t));
    // The third mark lies 3.5 steps behind its second epoch, so the rounding of the two
    // printed positions counts several times: it is checked against its line of C below.
    for (line, before) in [(0, 0), (1, 1), (3, 2)] {
        assert_on_line(&lines[line], &epochs[before], &epochs[before + 1]);
    }
    assert_eq!(
        lines[4..],
        [
            "1481   108000.500   Q=0, Time mark is not valid\n",
            LAST_LINE
        ]
    );
    // The line of C for the mark before its two epochs, run (e) of section 61.
    let [port, c] = [
        lines[2].trim_end(),
        "1481 107987.500   35.872912339  138.389820802   988.7684   5   8",
    ]
    .map(|line| line.split_whitespace().take(7).collect::<Vec<_>>());
    assert_eq!(port[..2], c[..2]);
    assert_printed_position("mark at 107987.5", &port, &c);
    assert_eq!(port[5..], c[5..]);
}

#[test]
fn a_run_without_a_solution_of_the_base_gives_no_position() {
    let mut run = read_run("mark_back");
    for epoch in &mut run.base {
        epoch.satellites.truncate(2);
    }
    let result = solve(&run, None);
    assert!(result.solutions.is_empty());
    assert_eq!((result.marks.len(), positions(&result)), (6, 0));
}

/// Two epochs are left out, and RTKLIB-EX would drop the epoch behind the mark there (known
/// difference K8 of `rtklib2_formats::rinex::read_obs`). Every kept epoch keeps its line.
#[test]
fn the_epoch_behind_a_mark_at_a_gap_stays() {
    let mut run = read_run("mark_single");
    let time = |tow| Time::from_gps_week(1481, tow).expect("a time");
    run.rover.epochs.drain(13..15);
    let mark = run.rover.marks[0];
    run.rover.marks = [(107_964.5, 0), (107_978.5, 13)]
        .map(|(tow, epoch)| {
            let mut moved = mark;
            (moved.time, moved.epoch) = (time(tow), epoch);
            moved
        })
        .to_vec();
    let result = solve(&run, None);
    let c = c_lines("post_mark_single.pos");
    let kept: Vec<String> = c
        .iter()
        .filter(|line| !line.contains("107978.000") && !line.contains("107979.000"))
        .cloned()
        .collect();
    assert_eq!(kept.len(), 22);
    let solved = solution_lines(&run.pos, &result);
    assert_lines("gap", &solved, &kept);
    // RTKLIB-EX writes 20 of these lines: it loses the epoch behind each mark at a gap.
    for tow in ["107965.000", "107980.000"] {
        assert_lines(tow, &[line_at(&solved, tow)], &[line_at(&c, tow)]);
    }
    let lines = mark_lines(&run.pos, &result);
    assert_eq!(
        lines[0],
        "1481   107964.500   Q=0, Time mark is not valid\n"
    );
    assert_on_line(
        &lines[1],
        &line_at(&c, "107977.000"),
        &line_at(&c, "107980.000"),
    );
    assert!((printed(&lines[1]).1[2] - 992.6859).abs() <= LINE_TOLERANCE);
}

/// A mark in the second file that is earlier than its first epoch, behind its first or its
/// second epoch: both give the line that C gives for one file with the same epochs, run (c)
/// of section 61 (known difference KD-PP19 of `rtklib2_formats::rinex::join_obs`).
#[test]
fn a_late_mark_of_a_second_file_goes_to_its_first_epoch() {
    let text = std::fs::read_to_string(testdata(ROVER)).expect("rover file");
    let end = text.find("END OF HEADER").expect("header");
    let start = end + text[end..].find('\n').expect("a line end") + 1;
    let (header, body) = text.split_at(start);
    let mut epochs: Vec<String> = Vec::new();
    for line in body.split_inclusive('\n') {
        match epochs.last_mut() {
            Some(epoch) if !line.starts_with('>') => epoch.push_str(line),
            _ => epochs.push(line.to_string()),
        }
    }
    // Epochs without the marks.
    epochs.retain(|epoch| epoch.as_bytes()[31] != b'5');
    assert_eq!(epochs.len(), 24);
    let mark = "> 2008 05 26 05 59 34.5000000  5  0\n";
    let file = |parts: &[&str]| {
        read_obs(format!("{header}{}", parts.concat()).as_bytes()).expect("a part")
    };
    let first = epochs[..10].concat();
    for place in [1, 2] {
        let second = [
            &epochs[10..10 + place].concat(),
            mark,
            &epochs[10 + place..].concat(),
        ];
        let mut run = read_run("mark_single");
        run.rover = join_obs(vec![file(&[&first]), file(&second)]);
        let result = solve(&run, None);
        assert_eq!(result.solutions.len(), 24);
        let expected = "1481 107974.500   35.872925754  138.389812084   992.5670   5   8   \
                        3.5541   3.4116   9.2547   1.7465   1.8019   3.0442   0.00    0.0\r\n";
        assert_lines(
            "joined files",
            &mark_lines(&run.pos, &result),
            &[expected.to_string()],
        );
    }
}

/// The counts of the C run (d) of section 61: 12 solution lines and 4 mark lines. The mark
/// at 108000.5 has a position above the limit.
#[test]
fn a_mark_above_the_limit_of_deviation_has_the_not_valid_line() {
    let mut run = read_run("mark_single");
    run.pos.max_deviation = Some(6.821);
    let result = solve(&run, None);
    assert_eq!(solution_lines(&run.pos, &result).len(), 12);
    let lines = mark_lines(&run.pos, &result);
    let valid = lines.iter().filter(|line| !line.contains("not valid"));
    assert_eq!((lines.len(), valid.count()), (6, 4), "{lines:#?}");
    assert!(lines[4].starts_with("1481   108000.500"), "{lines:#?}");
    assert!(lines[4].contains("not valid"), "{lines:#?}");
    assert!(result.marks[4].solution.is_some());
}

#[test]
fn a_stopped_run_gives_the_marks_of_the_observed_epochs() {
    let run = read_run("mark_single");
    let result = solve(&run, Some(5));
    assert!(result.stopped);
    let lines = mark_lines(&run.pos, &result);
    assert_eq!(lines.len(), 1, "{lines:#?}");
    assert!(lines[0].starts_with("1481 107967.300"), "{lines:#?}");
    // A combined run that is stopped in its second pass gives no solution and no mark.
    let run = read_run("mark_comb");
    let result = solve(&run, Some(run.rover.epochs.len() + 2));
    assert!(result.stopped && result.solutions.is_empty() && result.marks.is_empty());
}

#[test]
fn the_reader_gives_an_error_for_each_not_valid_line() {
    let text = read_reference_text("post_mark_bad_events.pos");
    let reader = rtklib2_formats::pos::PosReader::new(text.as_bytes()).expect("a reader");
    let (records, errors): (Vec<_>, Vec<_>) = reader.partition(Result::is_ok);
    assert_eq!((records.len(), errors.len()), (1, 4));
}
