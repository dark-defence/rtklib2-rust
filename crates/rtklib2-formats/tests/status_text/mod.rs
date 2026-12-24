//! The status file that the C program writes for a stored RTK run, made from the stored
//! files of `testdata/reference` and `testdata/reference/stable_status` (`commands.txt`,
//! section 46). A test file uses it as `mod common; mod status_text;`.

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use crate::common::{read_original_run_file, read_reference_text, testdata};

/// The folder of the status lines of the changed C program.
pub const STATUS_FOLDER: &str = "stable_status";

/// The run whose whole status file is stored: nearly every line of it differs from the file
/// of the unchanged program.
pub const WHOLE_FILE_RUN: &str = "gps_kin";

/// The name of the file with the lines that differ for `run`.
pub fn lines_file_name(run: &str) -> String {
    format!("rtk_{run}_stat_lines.txt")
}

/// The lines of a file `rtk_<run>_stat_lines.txt`: the line number in the stored status file
/// (from 1) and the line of the changed program.
pub fn changed_lines(text: &str) -> Vec<(usize, &str)> {
    text.lines()
        .map(|line| {
            let (number, line) = line.split_once(' ').expect("a line number and a line");
            (number.parse().expect("a line number"), line)
        })
        .collect()
}

/// The status file that the C program writes for the RTK run `run`, with the line ends.
pub fn expected_status(run: &str) -> String {
    if run == WHOLE_FILE_RUN {
        return read_reference_text(&format!("{STATUS_FOLDER}/rtk_{run}.pos.stat"));
    }
    let stored = read_original_run_file(run, ".pos.stat");
    let mut lines: Vec<&str> = stored.split_inclusive('\n').collect();
    let name = format!("{STATUS_FOLDER}/{}", lines_file_name(run));
    if !testdata("reference").join(&name).exists() {
        return stored;
    }
    let changed = read_reference_text(&name);
    let changed: Vec<(usize, String)> = changed_lines(&changed)
        .into_iter()
        .map(|(number, line)| (number, format!("{line}\n")))
        .collect();
    for (number, line) in &changed {
        lines[number - 1] = line;
    }
    lines.concat()
}
