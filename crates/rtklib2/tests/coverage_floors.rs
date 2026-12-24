//! Line coverage floors. The file `testdata/coverage/floors.tsv` has one row per Rust
//! source file of the library crates and of the CLI: the path, a floor in percent (an
//! integer from 0 to 100, or `none`) and a note. Fields are separated by a tab.
//!
//! Without the variable `RTKLIB2_COVERAGE_LCOV` the test checks the form of the file and
//! its file set only, so it runs in every check job. With the variable (one or more
//! lcov files made by cargo-llvm-cov, split like a path list) it also checks the measured
//! lines. Each hit prints as `floors.tsv:<line>: <tag> <text>`; line 0 means a source
//! file with no row. The rules:
//!
//! * C1: the first line is the header `path`, `floor`, `note`.
//! * C2: each row has 3 fields; rows are sorted by path (byte order); no path twice.
//! * C3: the floor is an integer from 0 to 100 or `none`; a `none` row has a note.
//! * C4: the row paths are exactly the `.rs` files below `crates/<crate>/src/` of the
//!   crates `rtklib2`, `rtklib2-cli`, `rtklib2-core`, `rtklib2-formats` and
//!   `rtklib2-stream`, without the files that cargo-llvm-cov leaves out by default (a
//!   folder named `tests`, `examples` or `benches` in the path; a file `tests.rs`,
//!   `*_tests.rs` or `*-tests.rs`).
//! * C5 (lcov given): a row with a number has a record in each lcov file (its `SF:` path
//!   ends with `/` and the row path) with `LF:` above 0.
//! * C6 (lcov given): the measured value (100 x LH / LF, the lowest over the lcov files)
//!   is at least the floor.
//!
//! The test prints the number of rows, the rows with a number, the measured value of each
//! row with lines and each row that is more than `STALE_GAP` points above its floor.
//!
//! Update mode: with `RTKLIB2_UPDATE_COVERAGE_FLOORS=1` the test first rewrites the file
//! (sorted). It stops and writes nothing when the old file has a hit of C1 to C3. A new
//! source file gets `none` and the note `new`; a gone file loses its row. Each removed
//! numbered row prints its path and old floor. With lcov files: a spread (highest minus
//! lowest measured value over the files) above the slack of the crate gives `none` and
//! the note `timing`; no record or no lines gives `none` and the note `no lines`; else
//! the floor is the lowest measured value minus the slack, rounded down, at least 0,
//! and never lower than the old number (note `measured` for a first number). A row that
//! has a number keeps it in the first two cases and a line is printed; with no lines
//! C5 then fails. So the tool never lowers a floor: a lower floor is a hand edit. Then
//! the rules run on the new file.
//!
//! A floor says that a line ran under some test, not that a test checked its result.
//! The percent of a file counts the lines of its own unit tests too. Only Linux on
//! x86-64, a debug build and the default features are measured; code for other systems
//! and the build without `std` is not. A refactor can lower a percent with no loss of
//! tests; then a floor is lowered by hand. Timing code of `rtklib2-stream` moves between
//! runs, so that crate has a larger slack and `timing` rows have no floor.

use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

mod common;

use common::{CRATES_DIR, is_rust_source, root, walk};

/// The floors file, from the workspace root.
const FLOORS_FILE: &str = "testdata/coverage/floors.tsv";

/// Name of the floors file in a hit.
const FLOORS_NAME: &str = "floors.tsv";

/// The first line of the floors file.
const HEADER: &str = "path\tfloor\tnote";

/// Number of fields of a row.
const FIELD_COUNT: usize = 3;

/// The crates whose sources have rows.
const CRATES: [&str; 5] = [
    "rtklib2",
    "rtklib2-cli",
    "rtklib2-core",
    "rtklib2-formats",
    "rtklib2-stream",
];

/// Folder of the sources inside a crate folder.
const SRC_DIR: &str = "src";

/// Variable with the lcov files, split like a path list.
const LCOV_VARIABLE: &str = "RTKLIB2_COVERAGE_LCOV";

/// Variable that switches the update mode on, with the value `1`.
const UPDATE_VARIABLE: &str = "RTKLIB2_UPDATE_COVERAGE_FLOORS";

/// Value of the update variable.
const UPDATE_ON: &str = "1";

/// The value of a row without a floor.
const NONE: &str = "none";

/// Note of a row for a file that is new.
const NOTE_NEW: &str = "new";

/// Note of a row whose measured value moves between runs.
const NOTE_TIMING: &str = "timing";

/// Note of a row for a file with no measured lines.
const NOTE_NO_LINES: &str = "no lines";

/// Note of a row that has a floor made by the update mode.
const NOTE_MEASURED: &str = "measured";

/// Allowed spread and distance of the floor, in points of percent.
const SLACK: f64 = 1.0;

/// The same for the crate with threads, sockets and timers.
const STREAM_SLACK: f64 = 5.0;

/// Folder of the crate that gets `STREAM_SLACK`, with the slash.
const STREAM_PREFIX: &str = "crates/rtklib2-stream/";

/// A measured value this many points above its floor is printed as stale.
const STALE_GAP: f64 = 10.0;

/// Highest floor.
const MAX_FLOOR: u32 = 100;

/// One row of the floors file.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// Line number in the file, from 1.
    line: usize,
    /// Path of the source file, with `/`.
    path: String,
    /// The floor in percent; `None` for `none`.
    floor: Option<u32>,
    /// The note.
    note: String,
}

/// The floor field: `none` or an integer from 0 to 100 in plain form (no sign, no
/// leading zero).
fn parse_floor(field: &str) -> Option<Option<u32>> {
    if field == NONE {
        return Some(None);
    }
    field
        .parse::<u32>()
        .ok()
        .filter(|n| *n <= MAX_FLOOR && n.to_string() == field)
        .map(Some)
}

/// The rows that have 3 fields and a valid floor; other lines are left to `check_form`.
fn parse_rows(text: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate().skip(1) {
        let fields: Vec<&str> = line.split('\t').collect();
        if let [path, floor, note] = fields[..]
            && let Some(floor) = parse_floor(floor)
        {
            rows.push(Row {
                line: index + 1,
                path: path.to_string(),
                floor,
                note: note.to_string(),
            });
        }
    }
    rows
}

/// A hit of the floors file at `line`.
fn hit(line: usize, tag: &str, text: &str) -> String {
    format!("{FLOORS_NAME}:{line}: {tag} {text}")
}

/// Rules C1 to C3.
fn check_form(text: &str) -> Vec<String> {
    let mut hits = Vec::new();
    if text.lines().next() != Some(HEADER) {
        hits.push(hit(1, "C1", "the first line is not the header"));
    }
    let mut previous: Option<&str> = None;
    for (index, line) in text.lines().enumerate().skip(1) {
        let number = index + 1;
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != FIELD_COUNT {
            hits.push(hit(number, "C2", "the row has not 3 fields"));
            continue;
        }
        let path = fields[0];
        match previous {
            Some(last) if last == path => hits.push(hit(number, "C2", "path twice")),
            Some(last) if last > path => hits.push(hit(number, "C2", "rows are not sorted")),
            _ => {}
        }
        previous = Some(path);
        match parse_floor(fields[1]) {
            None => hits.push(hit(
                number,
                "C3",
                "the floor is not an integer 0 to 100 or none",
            )),
            Some(None) if fields[2].is_empty() => {
                hits.push(hit(number, "C3", "a none row has no note"));
            }
            Some(_) => {}
        }
    }
    hits
}

/// Folders that cargo-llvm-cov 0.9.4 leaves out by default (`src/report.rs`,
/// `ignore_filename_regex`; `examples` only without `--include-examples`).
const LEFT_OUT_DIRS: [&str; 3] = ["tests", "examples", "benches"];

/// True for a source file that cargo-llvm-cov leaves out by default: a path with a folder
/// of `LEFT_OUT_DIRS`, a file `tests.rs`, `*_tests.rs` or `*-tests.rs`.
fn left_out_by_the_tool(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let name = parts.pop().unwrap_or_default();
    parts.iter().any(|part| LEFT_OUT_DIRS.contains(part))
        || name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.ends_with("-tests.rs")
}

/// The source files that need a row: the `.rs` files below `crates/<crate>/src` of the
/// crates, sorted, without the files that the tool leaves out.
fn source_files(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    for name in CRATES {
        walk(
            root,
            &format!("{CRATES_DIR}/{name}/{SRC_DIR}"),
            is_rust_source,
            &mut files,
        );
    }
    rows_needed(files)
}

/// The walked files `files` that need a row: without the files that the tool leaves out,
/// sorted.
fn rows_needed(mut files: Vec<String>) -> Vec<String> {
    files.retain(|path| !left_out_by_the_tool(path));
    files.sort();
    files
}

/// Rule C4: the row paths are exactly `files`.
fn check_files(rows: &[Row], files: &[String]) -> Vec<String> {
    let mut hits = Vec::new();
    for row in rows {
        if !files.contains(&row.path) {
            hits.push(hit(row.line, "C4", &format!("no source file {}", row.path)));
        }
    }
    for path in files {
        if !rows.iter().any(|row| &row.path == path) {
            hits.push(hit(0, "C4", &format!("no row for {path}")));
        }
    }
    hits
}

/// One record of an lcov file: a source file with its counts of lines and hit lines.
#[derive(Debug, PartialEq)]
struct Record {
    /// The `SF:` path.
    file: String,
    /// The `LF:` value.
    lines: u64,
    /// The `LH:` value.
    hit: u64,
}

/// The records of an lcov text; other lines are skipped.
fn parse_lcov(text: &str) -> Vec<Record> {
    let mut records = Vec::new();
    let mut current = Record {
        file: String::new(),
        lines: 0,
        hit: 0,
    };
    for line in text.lines() {
        if let Some(file) = line.strip_prefix("SF:") {
            current.file = file.to_string();
        } else if let Some(value) = line.strip_prefix("LF:") {
            current.lines = value.trim().parse().unwrap_or(0);
        } else if let Some(value) = line.strip_prefix("LH:") {
            current.hit = value.trim().parse().unwrap_or(0);
        } else if line == "end_of_record" {
            records.push(std::mem::replace(
                &mut current,
                Record {
                    file: String::new(),
                    lines: 0,
                    hit: 0,
                },
            ));
        }
    }
    records
}

/// The measured percent of the file `path` in one lcov file: the record whose `SF:` path
/// ends with `/` and `path`. `None` when there is no record or it has no lines.
fn measured(records: &[Record], path: &str) -> Option<f64> {
    let tail = format!("/{path}");
    let record = records.iter().find(|r| r.file.ends_with(&tail))?;
    (record.lines > 0).then_some(100.0 * record.hit as f64 / record.lines as f64)
}

/// Rules C5 and C6 for every row with a number, over the lcov files `runs`.
fn check_lcov(rows: &[Row], runs: &[Vec<Record>]) -> Vec<String> {
    let mut hits = Vec::new();
    for row in rows {
        let Some(floor) = row.floor else { continue };
        let values: Vec<Option<f64>> = runs.iter().map(|r| measured(r, &row.path)).collect();
        if values.contains(&None) {
            hits.push(hit(
                row.line,
                "C5",
                &format!("no lines measured for {}", row.path),
            ));
            continue;
        }
        let lowest = values
            .iter()
            .flatten()
            .fold(f64::INFINITY, |a, b| a.min(*b));
        if lowest < f64::from(floor) {
            let text = format!(
                "{} measured {:.1} below floor {floor}",
                row.path,
                shown(lowest)
            );
            hits.push(hit(row.line, "C6", &text));
        }
    }
    hits
}

/// Tenths in one point: a printed measured value is cut down to tenths, so a value
/// below a floor never prints as the floor.
const TENTHS: f64 = 10.0;

/// `value` cut down to tenths, for text.
fn shown(value: f64) -> f64 {
    (value * TENTHS).floor() / TENTHS
}

/// The slack of the crate that owns `path`, in points of percent.
fn slack_of(path: &str) -> f64 {
    if path.starts_with(STREAM_PREFIX) {
        STREAM_SLACK
    } else {
        SLACK
    }
}

/// A row without a floor.
fn none_row(path: &str, note: &str) -> Row {
    Row {
        line: 0,
        path: path.to_string(),
        floor: None,
        note: note.to_string(),
    }
}

/// The old row when it has a number, with `reason` printed; else a `none` row with
/// `note`. A row that has a number never loses it here.
fn kept_or_none(
    old: Option<&Row>,
    path: &str,
    note: &str,
    reason: String,
    log: &mut Vec<String>,
) -> Row {
    match old {
        Some(row) if row.floor.is_some() => {
            log.push(format!("{path}: {reason}, floor kept"));
            row.clone()
        }
        _ => none_row(path, note),
    }
}

/// The new row of the source file `path`. `old` is its row in the file, if any. `runs`
/// are the lcov files, if given. A line for the log goes to `log`.
fn updated_row(
    old: Option<&Row>,
    path: &str,
    runs: Option<&[Vec<Record>]>,
    log: &mut Vec<String>,
) -> Row {
    let Some(runs) = runs else {
        return old.cloned().unwrap_or_else(|| none_row(path, NOTE_NEW));
    };
    let old_floor = old.and_then(|row| row.floor);
    let values: Vec<Option<f64>> = runs.iter().map(|run| measured(run, path)).collect();
    if values.contains(&None) {
        return kept_or_none(
            old,
            path,
            NOTE_NO_LINES,
            "no lines measured".to_string(),
            log,
        );
    }
    let lowest = values
        .iter()
        .flatten()
        .fold(f64::INFINITY, |a, b| a.min(*b));
    let highest = values
        .iter()
        .flatten()
        .fold(f64::NEG_INFINITY, |a, b| a.max(*b));
    let slack = slack_of(path);
    if highest - lowest > slack {
        let reason = format!("spread {:.1} above slack {slack}", highest - lowest);
        return kept_or_none(old, path, NOTE_TIMING, reason, log);
    }
    let candidate = (lowest - slack).floor().max(0.0) as u32;
    let floor = old_floor.map_or(candidate, |number| number.max(candidate));
    let note = match old {
        Some(row) if old_floor.is_some() => row.note.clone(),
        _ => NOTE_MEASURED.to_string(),
    };
    Row {
        line: 0,
        path: path.to_string(),
        floor: Some(floor),
        note,
    }
}

/// New rows for source files `files`, sorted by path. Gone rows drop; each removed
/// numbered row logs its path and old floor.
fn update_rows(
    old: &[Row],
    files: &[String],
    runs: Option<&[Vec<Record>]>,
    log: &mut Vec<String>,
) -> Vec<Row> {
    for row in old {
        if let Some(floor) = row.floor
            && !files.contains(&row.path)
        {
            log.push(format!(
                "{}: source removed, previous floor {floor}",
                row.path
            ));
        }
    }
    files
        .iter()
        .map(|path| updated_row(old.iter().find(|row| &row.path == path), path, runs, log))
        .collect()
}

/// The text of the floors file for `rows`.
fn render(rows: &[Row]) -> String {
    let mut text = format!("{HEADER}\n");
    for row in rows {
        let floor = row
            .floor
            .map_or_else(|| NONE.to_string(), |n| n.to_string());
        text.push_str(&format!("{}\t{floor}\t{}\n", row.path, row.note));
    }
    text
}

/// The lcov files named by the variable, read; `None` when it is not set.
fn read_runs() -> Option<Vec<Vec<Record>>> {
    let value = env::var_os(LCOV_VARIABLE)?;
    let runs = env::split_paths(&value)
        .map(|path: PathBuf| {
            let text = fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("cannot read lcov file {}: {e}", path.display()));
            parse_lcov(&text)
        })
        .collect();
    Some(runs)
}

/// The rows of the old floors file for update mode, or the hits of C1 to C3: update
/// mode would drop such a row and lose its floor.
fn old_rows(text: &str) -> Result<Vec<Row>, Vec<String>> {
    let hits = check_form(text);
    if hits.is_empty() {
        Ok(parse_rows(text))
    } else {
        Err(hits)
    }
}

/// Update mode: rewrites the floors file for `files` and `runs`.
fn update_file(path: &Path, files: &[String], runs: Option<&[Vec<Record>]>) {
    let old = match fs::read_to_string(path) {
        Ok(text) => old_rows(&text).unwrap_or_else(|hits| {
            panic!(
                "update stops, fix the floors file by hand first:\n{}",
                hits.join("\n")
            )
        }),
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("cannot read {}: {e}", path.display()),
    };
    let mut log = Vec::new();
    let rows = update_rows(&old, files, runs, &mut log);
    for line in &log {
        println!("{line}");
    }
    let folder = path.parent().expect("folder of the floors file");
    fs::create_dir_all(folder).unwrap_or_else(|e| panic!("create {}: {e}", folder.display()));
    fs::write(path, render(&rows)).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
}

/// Prints the counts, the measured value of each row with lines and the stale rows.
fn print_report(rows: &[Row], runs: Option<&[Vec<Record>]>) {
    let numbered = rows.iter().filter(|row| row.floor.is_some()).count();
    println!("rows {}, with a number {numbered}", rows.len());
    let Some(runs) = runs else { return };
    for row in rows {
        let values: Vec<f64> = runs
            .iter()
            .filter_map(|run| measured(run, &row.path))
            .collect();
        if values.len() != runs.len() {
            continue;
        }
        let lowest = values.iter().fold(f64::INFINITY, |a, b| a.min(*b));
        println!(
            "{} measured {:.1} floor {}",
            row.path,
            shown(lowest),
            row.floor.map_or(NONE.to_string(), |n| n.to_string())
        );
        if let Some(floor) = row.floor
            && lowest > f64::from(floor) + STALE_GAP
        {
            println!(
                "{}: stale, measured {:.1} above floor {floor}",
                row.path,
                shown(lowest)
            );
        }
    }
}

#[test]
fn coverage_floors_hold() {
    let root = root();
    let path = root.join(FLOORS_FILE);
    let runs = read_runs();
    let files = source_files(&root);
    if env::var(UPDATE_VARIABLE).as_deref() == Ok(UPDATE_ON) {
        update_file(&path, &files, runs.as_deref());
    }
    let text =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    let rows = parse_rows(&text);
    let mut hits = check_form(&text);
    hits.extend(check_files(&rows, &files));
    if let Some(runs) = &runs {
        hits.extend(check_lcov(&rows, runs));
    }
    print_report(&rows, runs.as_deref());
    assert!(hits.is_empty(), "{} hits:\n{}", hits.len(), hits.join("\n"));
}

/// A record of a made-up lcov file.
fn record(file: &str, lines: u64, hit: u64) -> Record {
    Record {
        file: file.to_string(),
        lines,
        hit,
    }
}

/// A made-up row with a floor.
fn row(path: &str, floor: Option<u32>) -> Row {
    Row {
        line: 2,
        path: path.to_string(),
        floor,
        note: NOTE_MEASURED.to_string(),
    }
}

/// The made-up source file of the lcov unit tests, and its absolute path in a record.
const SAMPLE: &str = "crates/rtklib2-core/src/time.rs";
const SAMPLE_ABSOLUTE: &str = "/work/rtklib/crates/rtklib2-core/src/time.rs";

/// One made-up lcov run that has the sample file with `hit` of 100 lines hit.
fn run_of(hit: u64) -> Vec<Record> {
    vec![record(SAMPLE_ABSOLUTE, 100, hit)]
}

#[test]
fn lcov_record_is_read() {
    let text = "TN:\nSF:/a/b.rs\nFN:1,f\nDA:1,3\nDA:2,0\nLF:2\nLH:1\nend_of_record\n\
                SF:/a/c.rs\nLF:0\nLH:0\nend_of_record\n";
    assert_eq!(
        parse_lcov(text),
        vec![record("/a/b.rs", 2, 1), record("/a/c.rs", 0, 0)]
    );
}

#[test]
fn row_matches_by_path_end() {
    let records = vec![
        record("/w/xcrates/a/src/lib.rs", 10, 1),
        record("/w/crates/a/src/lib.rs", 10, 5),
    ];
    assert_eq!(measured(&records, "crates/a/src/lib.rs"), Some(50.0));
    assert_eq!(measured(&records, "crates/b/src/lib.rs"), None);
    assert_eq!(
        measured(
            &[record("/w/crates/a/src/lib.rs", 0, 0)],
            "crates/a/src/lib.rs"
        ),
        None
    );
}

#[test]
fn lowest_measure_of_two_runs_is_used() {
    let runs = vec![run_of(90), run_of(85)];
    assert!(check_lcov(&[row(SAMPLE, Some(85))], &runs).is_empty());
    let hits = check_lcov(&[row(SAMPLE, Some(86))], &runs);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].starts_with("floors.tsv:2: C6 "), "{hits:?}");
    assert!(hits[0].contains("measured 85.0 below floor 86"), "{hits:?}");
    let missing = check_lcov(&[row(SAMPLE, Some(1))], &[run_of(90), Vec::new()]);
    assert!(missing[0].contains(" C5 "), "{missing:?}");
}

#[test]
fn floor_never_goes_down() {
    let runs = [run_of(80)];
    let mut log = Vec::new();
    let high = updated_row(Some(&row(SAMPLE, Some(90))), SAMPLE, Some(&runs), &mut log);
    assert_eq!(high.floor, Some(90));
    let low = updated_row(Some(&row(SAMPLE, Some(10))), SAMPLE, Some(&runs), &mut log);
    assert_eq!(low.floor, Some(79));
    let fresh = updated_row(
        Some(&none_row(SAMPLE, NOTE_NEW)),
        SAMPLE,
        Some(&runs),
        &mut log,
    );
    assert_eq!(
        (fresh.floor, fresh.note.as_str()),
        (Some(79), NOTE_MEASURED)
    );
    let zero = updated_row(None, SAMPLE, Some(&[run_of(0)]), &mut log);
    assert_eq!(zero.floor, Some(0));
}

#[test]
fn spread_above_slack_gives_timing() {
    let runs = [run_of(80), run_of(85)];
    let mut log = Vec::new();
    let fresh = updated_row(None, SAMPLE, Some(&runs), &mut log);
    assert_eq!((fresh.floor, fresh.note.as_str()), (None, NOTE_TIMING));
    assert!(log.is_empty());
    let kept = updated_row(Some(&row(SAMPLE, Some(70))), SAMPLE, Some(&runs), &mut log);
    assert_eq!(kept.floor, Some(70));
    assert_eq!(log.len(), 1);
    let equal = updated_row(None, SAMPLE, Some(&[run_of(80), run_of(81)]), &mut log);
    assert_eq!(equal.floor, Some(79));
    let stream = "crates/rtklib2-stream/src/server.rs";
    let stream_runs = [
        vec![record("/w/crates/rtklib2-stream/src/server.rs", 100, 80)],
        vec![record("/w/crates/rtklib2-stream/src/server.rs", 100, 84)],
    ];
    let wide = updated_row(None, stream, Some(&stream_runs), &mut log);
    assert_eq!(wide.floor, Some(75));
    let none = updated_row(None, SAMPLE, Some(&[Vec::new()]), &mut log);
    assert_eq!((none.floor, none.note.as_str()), (None, NOTE_NO_LINES));
}

#[test]
fn file_left_out_by_the_tool_needs_no_row() {
    for path in [
        "crates/a/src/tests/x.rs",
        "crates/a/src/tests.rs",
        "crates/a/src/x_tests.rs",
        "crates/a/src/x-tests.rs",
        "crates/a/src/examples/x.rs",
        "crates/a/src/benches/x.rs",
    ] {
        assert!(left_out_by_the_tool(path), "{path}");
    }
    for path in [
        "crates/a/src/lib.rs",
        "crates/a/src/testsuite.rs",
        "crates/a/src/contests.rs",
    ] {
        assert!(!left_out_by_the_tool(path), "{path}");
    }
    let rows = [row("crates/a/src/lib.rs", None)];
    let files = vec!["crates/a/src/lib.rs".to_string()];
    assert!(check_files(&rows, &files).is_empty());
    let more = vec![
        "crates/a/src/lib.rs".to_string(),
        "crates/a/src/b.rs".to_string(),
    ];
    let hits = check_files(&rows, &more);
    assert_eq!(
        hits,
        vec!["floors.tsv:0: C4 no row for crates/a/src/b.rs".to_string()]
    );
    let walked = vec![
        "crates/a/src/x_tests.rs".to_string(),
        "crates/a/src/lib.rs".to_string(),
        "crates/a/src/tests/x.rs".to_string(),
        "crates/a/src/b.rs".to_string(),
    ];
    assert_eq!(
        rows_needed(walked),
        ["crates/a/src/b.rs", "crates/a/src/lib.rs"]
    );
}

#[test]
fn unsorted_rows_are_a_hit() {
    let text = format!("{HEADER}\nb.rs\t1\tx\na.rs\t1\tx\na.rs\t1\tx\nc.rs\t1\n");
    let hits = check_form(&text);
    assert_eq!(hits.len(), 3, "{hits:?}");
    assert!(hits[0].starts_with("floors.tsv:3: C2 "), "{hits:?}");
    assert!(hits[1].starts_with("floors.tsv:4: C2 "), "{hits:?}");
    assert!(hits[2].starts_with("floors.tsv:5: C2 "), "{hits:?}");
    assert_eq!(
        check_form("path\tfloor\n")[0],
        "floors.tsv:1: C1 the first line is not the header"
    );
}

#[test]
fn none_without_note_is_a_hit() {
    let text = [
        HEADER,
        "a.rs\tnone\t",
        "b.rs\t101\tx",
        "c.rs\tnone\tx",
        "d.rs\t0\t",
        "e.rs\t+5\tx",
        "f.rs\t05\tx",
        "g.rs\t100\tx",
    ]
    .join("\n");
    let hits = check_form(&text);
    assert_eq!(hits.len(), 4, "{hits:?}");
    for (hit, line) in hits.iter().zip([2, 3, 6, 7]) {
        assert!(
            hit.starts_with(&format!("floors.tsv:{line}: C3 ")),
            "{hits:?}"
        );
    }
}

#[test]
fn measure_below_floor_is_a_hit() {
    let hits = check_lcov(&[row(SAMPLE, Some(91))], &[run_of(90)]);
    assert_eq!(
        hits,
        vec![format!(
            "floors.tsv:2: C6 {SAMPLE} measured 90.0 below floor 91"
        )]
    );
    assert!(check_lcov(&[row(SAMPLE, None)], &[run_of(0)]).is_empty());
    let near = [vec![record(SAMPLE_ABSOLUTE, 10_000, 8_596)]];
    let hits = check_lcov(&[row(SAMPLE, Some(86))], &near);
    assert!(hits[0].contains("measured 85.9 below floor 86"), "{hits:?}");
}

#[test]
fn rows_for_new_and_gone_files() {
    let old = vec![
        row("crates/a/src/gone.rs", Some(5)),
        none_row("crates/a/src/gone_none.rs", NOTE_NEW),
        row("crates/a/src/gone_zero.rs", Some(0)),
        row("crates/a/src/kept.rs", Some(7)),
    ];
    let files = vec![
        "crates/a/src/kept.rs".to_string(),
        "crates/a/src/new.rs".to_string(),
    ];
    let runs = [vec![
        record("/w/crates/a/src/kept.rs", 100, 8),
        record("/w/crates/a/src/new.rs", 100, 3),
    ]];
    let expected_text = [
        "path\tfloor\tnote\ncrates/a/src/kept.rs\t7\tmeasured\ncrates/a/src/new.rs\tnone\tnew\n",
        "path\tfloor\tnote\ncrates/a/src/kept.rs\t7\tmeasured\ncrates/a/src/new.rs\t2\tmeasured\n",
    ];
    let mut logs = Vec::new();
    for (runs, expected) in [None, Some(runs.as_slice())].into_iter().zip(expected_text) {
        let mut log = Vec::new();
        let rows = update_rows(&old, &files, runs, &mut log);
        let text = render(&rows);
        assert_eq!(text, expected);
        assert!(check_form(&text).is_empty());
        logs.push(log);
    }
    let expected_log = vec![
        "crates/a/src/gone.rs: source removed, previous floor 5",
        "crates/a/src/gone_zero.rs: source removed, previous floor 0",
    ];
    assert_eq!(logs, [expected_log.clone(), expected_log]);
}

#[test]
fn floor_is_kept_with_no_lines() {
    let old = row(SAMPLE, Some(70));
    let no_record: [Vec<Record>; 1] = [Vec::new()];
    let no_lines = [vec![record(SAMPLE_ABSOLUTE, 0, 0)]];
    let mut log = Vec::new();
    for runs in [&no_record, &no_lines] {
        let kept = updated_row(Some(&old), SAMPLE, Some(runs), &mut log);
        assert_eq!(kept, old);
    }
    assert_eq!(
        log,
        vec![format!("{SAMPLE}: no lines measured, floor kept"); 2]
    );
    assert_eq!(check_lcov(&[old], &no_record).len(), 1);
}

#[test]
fn update_refuses_a_file_with_form_hits() {
    let good = format!("{HEADER}\na.rs\t80\tx\n");
    assert_eq!(old_rows(&good).map(|rows| rows.len()), Ok(1));
    let typo = format!("{HEADER}\na.rs\t8O\tx\n");
    let hits = old_rows(&typo).expect_err("a floor 8O is a hit");
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].starts_with("floors.tsv:2: C3 "), "{hits:?}");
}
