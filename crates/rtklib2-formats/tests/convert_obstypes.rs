//! Tests of the observation types of the converter
//! (`rtklib2_formats::convert::obstypes`).
//!
//! Source of expected values: the type lines (`# / TYPES OF OBSERV`,
//! `SYS / # / OBS TYPES`) of the local C output of `convbin`
//! (`testdata-local/reference/data-sets.txt`, never in Git): run 1 (2.11,
//! `-ro -MULTICODE -od -os`), run 2 (3.04, the same options) and run 9 (3.04, `-od -os`
//! with the combined codes of C). The tests of single rules, by hand from the C lines,
//! are unit tests in `src/convert/obstypes.rs` and `src/ubx/ids.rs`; they are no check
//! against C output.
//!
//! The local test scans the local UBX log of each data set with
//! `rtklib2_formats::convert::scan`, with the options of each run, and compares the types
//! of the header that the scan gives.
//!
//! The local test prints only the status lines of `run_sets`. It compares with `assert!`
//! and an id, never with a macro that shows a value.

mod common;
mod convbin;
mod local_record;

use convbin::{ALL_SYSTEMS, FileInput};
use local_record::{
    Checked, LOCAL_FOLDER_PREFIX, LocalSet, RECORD_SYSTEM_ORDER, RECORD_SYSTEMS, premise,
    rinex2_obs_relative, rinex3_obs_combined_relative, rinex3_obs_relative, run_sets,
    ubx_log_relative,
};
use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::convert::obstypes::{ObsKinds, SignalMask, select_obs_types};
use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};
use rtklib2_formats::convert::scan::{ScanResult, scan};
use rtklib2_formats::rinex::{ObsHeader, write_obs_header};

/// Systems that RTKLIB-EX keeps for version 2.11: GPS, GLONASS, SBAS and Galileo. The
/// scan limits the systems by the version; this list is for the call of
/// `select_obs_types` on a reversed order of the codes. Above 3.02 there is no limit.
const SYSTEMS_2_11: [System; 4] = [System::Gps, System::Glonass, System::Galileo, System::Sbas];

/// RINEX version number 2.11 (run 1).
const VERSION_2_11: u16 = 211;

/// Default value of `-f` of `convbin`.
const DEFAULT_FREQUENCIES: u8 = 6;

/// Column (0-based) of the label of a header line.
const LABEL_COLUMN: usize = 60;

/// Label of the type lines of version 2.
const LABEL_TYPES_2: &str = "# / TYPES OF OBSERV";

/// Label of the type lines of version 3.
const LABEL_TYPES_3: &str = "SYS / # / OBS TYPES";

/// Width of the count in a first type line of version 2 (field of the RINEX standard).
const COUNT_WIDTH_2: usize = 6;

/// Columns of the count in a first type line of version 3 (field of the RINEX standard).
const COUNT_COLUMNS_3: std::ops::Range<usize> = 3..6;

/// The scan of the log with the options of a run: RINEX version, receiver options, and
/// `-od -os`.
#[track_caller]
fn scan_log(log: &FileInput, version: u16, receiver_options: &str) -> ScanResult {
    let mut options = ConvertOptions::default();
    options.version = version;
    options.receiver_options = receiver_options.to_string();
    options.kinds = ObsKinds::new(true, true, true, true);
    let inputs: [&dyn ConvertInput; 1] = [log];
    match scan(&inputs, InputFormat::Ubx, &options) {
        Ok(result) => result,
        Err(_) => panic!("T0 the scan of the log succeeds"),
    }
}

/// The type lines of the observation header that a scan gives.
#[track_caller]
fn scan_type_lines(result: &ScanResult, label: &str) -> Vec<String> {
    let mut text = String::new();
    let written = write_obs_header(&mut text, &result.obs_header);
    assert!(written.is_ok(), "T2b the header can be written");
    type_lines(&text, label)
}

/// The type lines of a header text: the lines with the label of version 2 or 3.
fn type_lines(text: &str, label: &str) -> Vec<String> {
    text.lines()
        .take_while(|line| !line.contains("END OF HEADER"))
        .filter(|line| {
            line.get(LABEL_COLUMN..)
                .is_some_and(|rest| rest.starts_with(label))
        })
        .map(str::to_string)
        .collect()
}

/// The type lines that the library writes for the selected types. The panic texts are
/// fixed: they show no value of the data.
#[track_caller]
fn written_type_lines(version: u16, seen: &[(System, Code, ObsKinds)], first: Time) -> Vec<String> {
    let kinds = ObsKinds::new(true, true, true, true); // `-od -os`, code and phase on
    let systems: &[System] = if version == VERSION_2_11 {
        &SYSTEMS_2_11
    } else {
        &ALL_SYSTEMS
    };
    let Ok(types) = select_obs_types(
        version,
        seen,
        systems,
        DEFAULT_FREQUENCIES,
        &SignalMask::new(),
        kinds,
    ) else {
        panic!("the options are valid");
    };
    let mut header = ObsHeader::new(version, types, first, first);
    header.systems = systems.to_vec();
    let mut text = String::new();
    if write_obs_header(&mut text, &header).is_err() {
        panic!("the header is valid");
    }
    let label = if version < 300 {
        LABEL_TYPES_2
    } else {
        LABEL_TYPES_3
    };
    type_lines(&text, label)
}

/// The count of each system of the first lines of version 3, in record order (G R E S J C
/// I). A system with no line has 0.
fn counts_3(lines: &[String]) -> [u64; RECORD_SYSTEMS] {
    let mut counts = [0; RECORD_SYSTEMS];
    for line in lines.iter().filter(|line| !line.starts_with(' ')) {
        let letter = line.chars().next();
        let number = line
            .get(COUNT_COLUMNS_3)
            .and_then(|text| text.trim().parse::<u64>().ok());
        let place = RECORD_SYSTEM_ORDER
            .iter()
            .position(|system| Some(system.letter()) == letter);
        if let (Some(place), Some(number)) = (place, number) {
            counts[place] = number;
        }
    }
    counts
}

/// The count of the first line of version 2.
fn count_2(lines: &[String]) -> Option<u64> {
    lines
        .first()
        .and_then(|line| line.get(..COUNT_WIDTH_2))
        .and_then(|text| text.trim().parse::<u64>().ok())
}

/// The codes and kinds of the local RAWX log give type lines that equal the type lines
/// of the C header of runs 1 (2.11), 2 (3.04) and 9 (3.04, combined codes), all with
/// `-od -os`. Counts of the record are checked too. A failed check names its id by the
/// location of the assert.
#[test]
#[ignore = "local data"]
fn local_convert_obstypes() {
    run_sets(&common::local_testdata_dir(), check_convert_obstypes);
}

/// The check of `local_convert_obstypes` on one data set.
fn check_convert_obstypes(set: &LocalSet) -> Checked {
    let record = set.record();
    let record_9 = set.record_b();
    let log_file = set.file(&ubx_log_relative(set.name()));
    let obs_2 = set.file(&rinex2_obs_relative(set.name()));
    let obs_3 = set.file(&rinex3_obs_relative(set.name()));
    let obs_9 = set.file(&rinex3_obs_combined_relative(set.name()));
    let log = FileInput {
        name: format!("{LOCAL_FOLDER_PREFIX}{}", ubx_log_relative(set.name())),
        path: log_file,
    };
    let read_text = |path: &std::path::Path| {
        std::fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    };
    let text_2 = read_text(&obs_2);
    let text_3 = read_text(&obs_3);
    let text_9 = read_text(&obs_9);
    assert!(
        text_2.is_ok() && text_3.is_ok() && text_9.is_ok(),
        "T2 C files can be read"
    );
    let (text_2, text_3, text_9) = (
        text_2.unwrap_or_default(),
        text_3.unwrap_or_default(),
        text_9.unwrap_or_default(),
    );

    // The scan of the log with the options of the runs: `-ro -MULTICODE` for runs 1
    // and 2, none for run 9 (the combined codes of C), `-od -os` for all.
    let run_1 = scan_log(&log, VERSION_2_11, "-MULTICODE");
    let run_2 = scan_log(&log, 304, "-MULTICODE");
    let run_9 = scan_log(&log, 304, "");
    premise(!run_2.seen_codes().is_empty(), "T1 the log has codes")?;
    // Scan order is data order. RTKLIB-EX sorts the codes of each system. For
    // distinct keys (frequency index, priority) the sorted order does not depend on the
    // input order, so the reverse scan order must give the C lines too: it makes the sort
    // do work. Premise: no two codes of one system share a key. Equal keys can change
    // place with the input order, so T4b, T7b or T10b would fail then (no false pass).
    let reversed =
        |run: &ScanResult| -> Vec<_> { run.seen_codes().iter().rev().copied().collect() };

    // Run 1, version 2.11: one list; the count of the record N04.
    let lines_c = type_lines(&text_2, LABEL_TYPES_2);
    let lines_rust = scan_type_lines(&run_1, LABEL_TYPES_2);
    assert!(!lines_c.is_empty(), "T3 run 1 has type lines");
    assert!(lines_rust == lines_c, "T4 run 1 type lines equal C");
    assert!(
        written_type_lines(VERSION_2_11, &reversed(&run_1), run_1.obs_header.first) == lines_c,
        "T4b run 1 type lines equal C for the reverse scan order"
    );
    assert!(
        count_2(&lines_rust) == Some(record.count("N04")[0]),
        "T5 run 1 count of types equals the record"
    );

    // Run 2, version 3.04: per system; the counts of the record N05.
    let lines_c = type_lines(&text_3, LABEL_TYPES_3);
    let lines_rust = scan_type_lines(&run_2, LABEL_TYPES_3);
    assert!(!lines_c.is_empty(), "T6 run 2 has type lines");
    assert!(lines_rust == lines_c, "T7 run 2 type lines equal C");
    assert!(
        written_type_lines(304, &reversed(&run_2), run_2.obs_header.first) == lines_c,
        "T7b run 2 type lines equal C for the reverse scan order"
    );
    assert!(
        counts_3(&lines_rust)[..] == record.count("N05")[..],
        "T8 run 2 counts of types equal the record"
    );

    // Run 9, version 3.04 with the combined codes; the counts of the record M04.
    let lines_c = type_lines(&text_9, LABEL_TYPES_3);
    let lines_rust = scan_type_lines(&run_9, LABEL_TYPES_3);
    assert!(!lines_c.is_empty(), "T9 run 9 has type lines");
    assert!(lines_rust == lines_c, "T10 run 9 type lines equal C");
    assert!(
        written_type_lines(304, &reversed(&run_9), run_9.obs_header.first) == lines_c,
        "T10b run 9 type lines equal C for the reverse scan order"
    );
    assert!(
        counts_3(&lines_rust)[..] == record_9.count("M04")[..],
        "T11 run 9 counts of types equal the record"
    );
    // The combined codes change the lists: run 9 differs from run 2.
    premise(
        type_lines(&text_9, LABEL_TYPES_3) != type_lines(&text_3, LABEL_TYPES_3),
        "T12 premise: the combined codes change the type lines",
    )?;
    Ok(())
}

/// The public API gives an error for each of the three known differences. Known
/// differences KD-OT1, KD-OT2 and KD-OT3 of the module documentation of
/// `rtklib2_formats::convert::obstypes`: RTKLIB-EX skips a token of the mask that it
/// cannot read, takes -f 0 as no frequency and checks RINEX 4 codes against a table of
/// codes; rtklib2 gives an error in each of the three asserts. The expected values follow
/// the rule of rtklib2, they have no result of RTKLIB-EX.
#[test]
fn public_api_errors_of_the_known_differences() {
    // KD-OT1 (bad token), KD-OT2 (`-f` 0) and KD-OT3 (version 400).
    let result = SignalMask::only("GL1C,bad");
    assert!(matches!(&result, Err(Error::SignalMask { token }) if token == "bad"));
    let message = result.map(|_| ()).expect_err("must fail").to_string();
    assert_eq!(message, "signal mask token 'bad' is not valid");
    let result = select_obs_types(
        304,
        &[],
        &ALL_SYSTEMS,
        0,
        &SignalMask::new(),
        ObsKinds::new(true, true, false, false),
    );
    assert!(matches!(result, Err(Error::ObsTypes { .. })));
    let result = select_obs_types(
        400,
        &[],
        &ALL_SYSTEMS,
        6,
        &SignalMask::new(),
        ObsKinds::default(),
    );
    assert!(matches!(result, Err(Error::UnsupportedVersion { .. })));
}
