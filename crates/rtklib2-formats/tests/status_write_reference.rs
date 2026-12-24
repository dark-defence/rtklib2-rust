//! The status file of RTK runs against the C program.
//!
//! Source of the expected values: the stored status files of the C program
//! (`testdata/reference/rtk_*.pos.stat`) with the lines of the C program with one changed
//! function (`testdata/reference/stable_status/`), described in
//! `testdata/reference/commands.txt`, sections 14, 45 and 46.

mod common;

mod rtk_harness;

mod status_text;

use std::collections::BTreeSet;

use common::{read_original_run_file, read_reference_text, testdata};
use rtk_harness::{pair_options, read_rtk_run};
use rtklib2_core::rtk::Rtk;
use status_text::{
    STATUS_FOLDER, VIEW_RUN_LINES, WHOLE_FILE_RUN, changed_lines, check_writers, expected_status,
    lines_file_name, writers,
};

/// The fields that name a status line: the kind, the week and the time of week, and for a
/// satellite line also the fields that name the satellite and the frequency or receiver.
fn line_key(line: &str) -> Vec<&str> {
    let fields: Vec<&str> = line.split(',').collect();
    let count = match fields[0] {
        "$SAT" | "$ION" | "$TROP" => 5,
        _ => 3,
    };
    fields[..count].to_vec()
}

/// The rows of the table of section 46 of `commands.txt`: the run, the lines of the stored
/// file and its bytes.
fn recorded_files() -> Vec<(String, usize, usize)> {
    let text = read_reference_text("commands.txt");
    let section = &text[text.find("\n46. ").expect("section 46")..];
    let table = &section[section.find("SHA-256\n").expect("table")..];
    table
        .lines()
        .skip(1)
        .map_while(|row| {
            let columns: Vec<&str> = row.split_whitespace().collect();
            let [run, _, stored, bytes, _] = columns[..] else {
                return None;
            };
            Some((
                run.to_string(),
                stored.parse().expect("lines"),
                bytes.parse().expect("bytes"),
            ))
        })
        .collect()
}

#[test]
fn the_stored_status_lines_fit_the_stored_files() {
    let recorded = recorded_files();
    let mut names = BTreeSet::new();
    for (run, lines, bytes) in &recorded {
        let name = if run == WHOLE_FILE_RUN {
            format!("rtk_{run}.pos.stat")
        } else {
            lines_file_name(run)
        };
        let text = read_reference_text(&format!("{STATUS_FOLDER}/{name}"));
        assert_eq!(text.lines().count(), *lines, "{run}: lines");
        assert_eq!(text.len(), *bytes, "{run}: bytes");
        names.insert(name);
        if run == WHOLE_FILE_RUN {
            continue;
        }
        let stored = read_original_run_file(run, ".pos.stat");
        let stored: Vec<&str> = stored.lines().collect();
        let mut previous = 0;
        for (number, line) in changed_lines(&text) {
            assert!(number > previous, "{run}: line {number} is out of order");
            previous = number;
            let old = stored[number - 1];
            assert_eq!(line_key(line), line_key(old), "{run}: line {number}");
            assert_ne!(line, old, "{run}: line {number} is equal");
        }
    }
    let found: BTreeSet<String> = std::fs::read_dir(testdata("reference").join(STATUS_FOLDER))
        .expect("status folder")
        .map(|entry| entry.expect("entry").file_name().to_string_lossy().into())
        .collect();
    assert_eq!(found, names, "the files of the folder and of section 46");
}

#[test]
fn the_whole_file_of_the_kinematic_run_has_velocities() {
    let text = expected_status(WHOLE_FILE_RUN);
    let epochs = text
        .lines()
        .filter(|line| line.starts_with("$POS,"))
        .count();
    assert_eq!(epochs, 120);
    // the velocity of the states: the three fields after the status
    let moving = text
        .lines()
        .filter(|line| line.starts_with("$VELACC,"))
        .filter(|line| {
            line.split(',')
                .skip(4)
                .take(3)
                .any(|field| field.parse::<f64>().expect("a number") != 0.0)
        })
        .count();
    assert!(moving > 0);
}

/// The runs that test T1 of `rtk_reference.rs` does not have, with their lines.
const OTHER_RUNS: [&str; 3] = [WHOLE_FILE_RUN, "gps_ar_cont", "gps_ar_gap"];

/// The lines of the status files of the 22 runs that are compared: those of the 19 runs of
/// T1 and those of [`OTHER_RUNS`].
const STATUS_LINES: usize = 69_384;

#[test]
fn the_status_text_of_three_more_runs_is_that_of_c() {
    let mut lines = 0;
    for name in OTHER_RUNS {
        let run = read_rtk_run(name);
        let mut rtk = Rtk::new(pair_options(&run)).expect("valid options");
        let mut writers = writers();
        for (index, rover) in run.rover.iter().enumerate() {
            let base = run.engine_base(index);
            let Ok(solution) = rtk.solve(rover, &base, &run.base_position, &run.nav) else {
                continue;
            };
            for writer in &mut writers {
                writer.write_rtk(&solution, &rtk).expect("written");
            }
        }
        lines += check_writers(name, writers, &[]);
    }
    assert_eq!(VIEW_RUN_LINES + lines, STATUS_LINES);
}
