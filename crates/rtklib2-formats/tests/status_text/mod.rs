//! The status file that the C program writes for a stored RTK run, made from the stored
//! files of `testdata/reference` and `testdata/reference/stable_status` (`commands.txt`,
//! section 46), and the comparison with the text of `StatusWriter`. A test file uses it as
//! `mod common; mod rtk_harness; mod status_text;`.

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use rtklib2_formats::status::{StatusLevel, StatusWriter};

use crate::common::{read_original_run_file, read_reference_text, testdata};
use crate::rtk_harness::WHOLE_C_TEXT_RULE;

/// The lines of the status files of the 19 runs of test T1 of `rtk_reference.rs`.
pub const VIEW_RUN_LINES: usize = 65_556;

/// A writer into memory for each level: `residual`, then `state`.
pub fn writers() -> [StatusWriter<Vec<u8>>; 2] {
    [StatusLevel::Residual, StatusLevel::State].map(|level| StatusWriter::new(Vec::new(), level))
}

/// The entry of [`STATUS_INFORMATION`] for the run `name`.
pub fn information_of(name: &str) -> &'static [&'static str] {
    STATUS_INFORMATION
        .iter()
        .find(|(run, _)| *run == name)
        .map_or(&[][..], |(_, fields)| *fields)
}

/// Compares the text of [`writers`] after the run `run` with the status file of the C
/// program and returns the number of lines at level `residual`.
pub fn check_writers(
    run: &str,
    writers: [StatusWriter<Vec<u8>>; 2],
    information: &[&str],
) -> usize {
    let [residual, state] =
        writers.map(|writer| String::from_utf8(writer.into_inner()).expect("text"));
    let expected = expected_status(run);
    let (lines, _) = check_status_text(run, &residual, &expected, information, &[]);
    let expected = without_satellite_lines(&expected);
    check_status_text(run, &state, &expected, information, &[]);
    lines
}

/// The fields of the status files that are information for a run, not a rule: the residuals of
/// `multi_dop`, which are against the reference satellite (known difference KD-RK8 of the module
/// documentation of `rtklib2_core::rtk`), and the position, the residuals, the bias and its
/// variance of `gps_iflc`, which depend on the weights and the bias variances (known
/// differences KD-RK11 and KD-RK16 of the module documentation of `rtklib2_core::rtk`).
pub const STATUS_INFORMATION: [(&str, &[&str]); 2] = [
    ("multi_dop", &["$SAT resp", "$SAT resc"]),
    (
        "gps_iflc",
        &[
            "$POS",
            "$SAT resp",
            "$SAT resc",
            "$SAT bias",
            "$SAT variance",
        ],
    ),
];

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

/// The fields of a status line that a named field of `FieldLargest` holds: the kind of the
/// line and the numbers of the fields, from 0.
fn fields_of(name: &str) -> (&'static str, std::ops::Range<usize>) {
    match name {
        "$POS" => ("$POS", 4..7),
        "$SAT resp" => ("$SAT", 7..8),
        "$SAT resc" => ("$SAT", 8..9),
        "$SAT bias" => ("$SAT", 17..18),
        "$SAT variance" => ("$SAT", 18..19),
        _ => panic!("no status field {name}"),
    }
}

/// The difference of two numbers with a point, in units of the last decimal; `None` when
/// they do not have the same count of decimals or are not numbers with a point.
fn units_apart(port: &str, c: &str) -> Option<u128> {
    let units = |text: &str| -> Option<(i128, usize)> {
        let (whole, decimals) = text.split_once('.')?;
        let value = format!("{whole}{decimals}").parse().ok()?;
        Some((value, decimals.len()))
    };
    let ((port, port_decimals), (c, c_decimals)) = (units(port)?, units(c)?);
    (port_decimals == c_decimals).then(|| port.abs_diff(c))
}

/// Compares the status text `written` with `expected`, line by line. Returns the number of
/// lines and the number of lines with a difference in a field of `near`. The fields of
/// `information` are not compared.
///
/// On every target and build the count of lines and of fields is the same, a field without a
/// point is equal as text, and a field with a point has the same count of decimals and
/// differs by at most one unit of its last one. On macOS on ARM64 in a release build
/// (`WHOLE_C_TEXT_RULE`) every compared field is equal as text and the line ends are equal,
/// except that a field of `near` (kind of line, numbers of fields) may be one unit of its
/// last decimal apart. Each panic message starts with the run name and the line number.
pub fn check_status_text(
    run: &str,
    written: &str,
    expected: &str,
    information: &[&str],
    near: &[(&str, std::ops::Range<usize>)],
) -> (usize, usize) {
    let written: Vec<&str> = written.split_inclusive('\n').collect();
    let expected: Vec<&str> = expected.split_inclusive('\n').collect();
    assert!(!expected.is_empty(), "{run}: no expected status line");
    let skipped: Vec<_> = information.iter().map(|name| fields_of(name)).collect();
    let (mut equal, mut near_lines, mut largest) = (0, 0, (0, 0));
    for (index, (port, c)) in written.iter().zip(&expected).enumerate() {
        let number = index + 1;
        equal += usize::from(port == c);
        assert_eq!(port.ends_with('\n'), c.ends_with('\n'), "{run}: {number}");
        let port_fields: Vec<&str> = port.trim_end_matches('\n').split(',').collect();
        let c_fields: Vec<&str> = c.trim_end_matches('\n').split(',').collect();
        assert_eq!(
            port_fields.len(),
            c_fields.len(),
            "{run}: line {number}: port {port:?}, C {c:?}"
        );
        let mut is_near_line = false;
        for (field, (port_text, c_text)) in port_fields.iter().zip(&c_fields).enumerate() {
            let skip = |(kind, fields): &(&str, std::ops::Range<usize>)| {
                c_fields[0] == *kind && fields.contains(&field)
            };
            if skipped.iter().any(skip) || port_text == c_text {
                continue;
            }
            let units = units_apart(port_text, c_text);
            let is_near = near.iter().any(skip);
            is_near_line |= is_near;
            assert!(
                (is_near || !WHOLE_C_TEXT_RULE) && units.is_some_and(|units| units <= 1),
                "{run}: line {number}: field {field}: port {port_text:?}, C {c_text:?}"
            );
            largest = largest.max((units.unwrap_or(0), number));
        }
        near_lines += usize::from(is_near_line);
    }
    assert_eq!(
        written.len(),
        expected.len(),
        "{run}: count of status lines"
    );
    println!(
        "{run}: status lines with the whole C text: {equal} of {}; largest difference in \
         a compared field: {} units of the last decimal (line {})",
        expected.len(),
        largest.0,
        largest.1
    );
    (expected.len(), near_lines)
}

/// The lines of `status` without the satellite lines: what the level `state` holds.
pub fn without_satellite_lines(status: &str) -> String {
    status
        .split_inclusive('\n')
        .filter(|line| !line.starts_with("$SAT,"))
        .collect()
}

/// The fields of the velocity of a `$VELACC` line.
pub const VELOCITY_FIELDS: [(&str, std::ops::Range<usize>); 1] = [("$VELACC", 4..7)];

/// The kind, the week, the time and the satellite of each status line.
pub fn status_keys(text: &str) -> Vec<Vec<&str>> {
    let keys = |line: &str| if line.starts_with("$SAT") { 5 } else { 3 };
    text.lines()
        .map(|line| line.split(',').take(keys(line)).collect())
        .collect()
}

/// Velocity lines of a status file that are equal up to one unit of the last digit (known
/// difference K8, point 7, of `rtklib2_formats::rinex::obs`: the Doppler of the reader).
pub fn assert_single_status(port: &str, c: &str) {
    assert_eq!(port.lines().count(), c.lines().count());
    for (port, c) in port.lines().zip(c.lines()) {
        if port == c {
            continue;
        }
        assert!(c.starts_with("$VELACC"), "{port}\n{c}");
        let numbers = |line: &str| -> Vec<f64> {
            let fields = line.split(',').skip(1);
            fields
                .map(|field| field.parse().expect("a number"))
                .collect()
        };
        for (ours, theirs) in numbers(port).iter().zip(numbers(c)) {
            assert!((ours - theirs).abs() < 1.5e-4, "{port}\n{c}");
        }
    }
}
