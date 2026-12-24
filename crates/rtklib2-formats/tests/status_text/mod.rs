//! The status file that the C program writes for a stored RTK run, made from the stored
//! files of `testdata/reference` and `testdata/reference/stable_status` (`commands.txt`,
//! section 46). A test file uses it as `mod common; mod status_text;`.

#![allow(dead_code, reason = "each test crate uses a part of this module")]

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
