//! Tests of the observation types of the converter (`rtklib2_formats::convert::obstypes`,
//! task RR-104).
//!
//! Source of expected values: the type lines (`# / TYPES OF OBSERV`,
//! `SYS / # / OBS TYPES`) of the local C output of `convbin` (section 10 of
//! `testdata/reference/commands.txt`, Q3, never in Git): run 1 (2.11,
//! `-ro -MULTICODE -od -os`), run 2 (3.04, the same options) and run 9 (3.04, `-od -os`
//! with the combined codes of C). The tests of single rules, by hand from the C lines,
//! are unit tests in `src/convert/obstypes.rs` and `src/ubx/ids.rs`; they are no check
//! against C output.
//!
//! The local test prints nothing. It compares with `assert!` and an id, never with a
//! macro that shows a value.

mod common;
mod convbin;
mod local_record;

use local_record::{
    LOCAL_RECORD, RECORD_SYSTEM_ORDER, RECORD_SYSTEMS, ZEDF9P_20261205, ZEDF9P_20261205_COUNTS,
    ZEDF9P_20261205_RR103, ZEDF9P_20261205_RR103_COUNTS, local_file, quiet_panics,
    read_local_record, rinex2_obs_relative, rinex3_obs_combined_relative, rinex3_obs_relative,
    ubx_log_relative,
};
use rtklib2_core::obs::{ObsEpoch, SignalObs};
use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;
use rtklib2_formats::Error;
use rtklib2_formats::convert::obstypes::{ObsKinds, SignalMask, select_obs_types};
use rtklib2_formats::rinex::{ObsHeader, write_obs_header};
use rtklib2_formats::ubx::ids::combined_code;

/// Systems of C `navsys` (`app/consapp/convbin/convbin.c:435`), the order of
/// `RNX_SYSTEMS`.
const ALL_SYSTEMS: [System; 7] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::Sbas,
    System::BeiDou,
    System::Navic,
];

/// Systems that C keeps for version 2.11: `sys_GRS|SYS_GAL` is GPS, GLONASS, SBAS and
/// Galileo (`src/convrnx.c:1470`, `1480`). C limits `navsys` by version before the scan
/// (`src/convrnx.c:1479-1484`); `convrnx_s` gets that copy (`1493`) and gives it to
/// `scan_file` (`1332`). Above 3.02 there is no limit.
const SYSTEMS_2_11: [System; 4] = [System::Gps, System::Glonass, System::Galileo, System::Sbas];

/// RINEX version number 2.11 (run 1).
const VERSION_2_11: u16 = 211;

/// Most codes of one system that the scan keeps (`n[l]<32`, `src/convrnx.c:795`).
const SCAN_CODES_PER_SYSTEM: usize = 32;

/// Value of `-f` of `convbin` that is the default (`nf=6`, `convbin.c:430`).
const DEFAULT_FREQUENCIES: u8 = 6;

/// Column (0-based) of the label of a header line.
const LABEL_COLUMN: usize = 60;

/// Label of the type lines of version 2.
const LABEL_TYPES_2: &str = "# / TYPES OF OBSERV";

/// Label of the type lines of version 3.
const LABEL_TYPES_3: &str = "SYS / # / OBS TYPES";

/// Width of the count in a first type line of version 2 (`%6d`, `src/rinex.c:2099`).
const COUNT_WIDTH_2: usize = 6;

/// Columns of the count in a first type line of version 3 (`%c  %3d`,
/// `src/rinex.c:2124`).
const COUNT_COLUMNS_3: std::ops::Range<usize> = 3..6;

/// The codes of each system seen in the data and the kinds seen for each, in the order of
/// first sight (`scan_file`, `src/convrnx.c:779-804`).
fn scan(epochs: &[ObsEpoch], combined: bool) -> Vec<(System, Code, ObsKinds)> {
    let mut seen: Vec<(System, Code, ObsKinds)> = Vec::new();
    for epoch in epochs {
        for sat in &epoch.satellites {
            let system = sat.satellite.system();
            // Run 9: the code is the combined one; a signal with no combined code is
            // dropped (`CODE_NONE`, `sig_idx` -1, `src/rcv/ublox.c:485`).
            let signals: Vec<SignalObs> = sat
                .signals
                .iter()
                .filter_map(|signal| {
                    let code = if combined {
                        combined_code(system, signal.code)?
                    } else {
                        signal.code
                    };
                    Some(SignalObs {
                        code,
                        ..signal.clone()
                    })
                })
                .collect();
            let (slots, _) = convbin::c_slots(system, &signals);
            for index in slots.into_iter().flatten() {
                let signal = &signals[index];
                let known = seen
                    .iter()
                    .position(|(s, code, _)| *s == system && *code == signal.code);
                let count = seen.iter().filter(|(s, ..)| *s == system).count();
                let position = match known {
                    Some(position) => position,
                    None if count < SCAN_CODES_PER_SYSTEM => {
                        seen.push((system, signal.code, ObsKinds::default()));
                        seen.len() - 1
                    }
                    None => continue,
                };
                let kinds = &mut seen[position].2;
                kinds.code |= convbin::signal_kind_value(signal, 'C').is_some();
                kinds.phase |= convbin::signal_kind_value(signal, 'L').is_some();
                kinds.doppler |= convbin::signal_kind_value(signal, 'D').is_some();
                kinds.strength |= convbin::signal_kind_value(signal, 'S').is_some();
            }
        }
    }
    seen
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

/// The type lines that the library writes for the selected types.
fn written_type_lines(
    version: u16,
    seen: &[(System, Code, ObsKinds)],
    first: &ObsEpoch,
) -> Vec<String> {
    let kinds = ObsKinds::new(true, true, true, true); // `-od -os`, code and phase on
    let systems: &[System] = if version == VERSION_2_11 {
        &SYSTEMS_2_11
    } else {
        &ALL_SYSTEMS
    };
    let types = select_obs_types(
        version,
        seen,
        systems,
        DEFAULT_FREQUENCIES,
        &SignalMask::new(),
        kinds,
    )
    .expect("the options are valid");
    let mut header = ObsHeader::new(version, types, first.time, first.time);
    header.systems = systems.to_vec();
    let mut text = String::new();
    write_obs_header(&mut text, &header).expect("the header is valid");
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

/// Rule 5 of RR-104 (E8): the codes and kinds of the local RAWX log give type lines that
/// equal the type lines of the C header of runs 1 (2.11), 2 (3.04) and 9 (3.04, combined
/// codes), all with `-od -os`. Counts of the record are checked too. The test prints
/// nothing; a failed check names its id by the location of the assert.
#[test]
#[ignore = "local data (Q3)"]
fn local_convert_obstypes() {
    quiet_panics();
    let folder = common::local_testdata_dir();
    let record_file = local_file(&folder, LOCAL_RECORD);
    let record = read_local_record(&record_file, ZEDF9P_20261205, &ZEDF9P_20261205_COUNTS);
    let record_9 = read_local_record(
        &record_file,
        ZEDF9P_20261205_RR103,
        &ZEDF9P_20261205_RR103_COUNTS,
    );
    let log_file = local_file(&folder, &ubx_log_relative(ZEDF9P_20261205));
    let obs_2 = local_file(&folder, &rinex2_obs_relative(ZEDF9P_20261205));
    let obs_3 = local_file(&folder, &rinex3_obs_relative(ZEDF9P_20261205));
    let obs_9 = local_file(&folder, &rinex3_obs_combined_relative(ZEDF9P_20261205));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "T0 the log can be read");
    let log = convbin::decode_ubx_log(&log_bytes.unwrap_or_default());
    assert!(!log.epochs.is_empty(), "T1 the log has epochs");
    let first = &log.epochs[0];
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

    let plain = scan(&log.epochs, false);
    let combined = scan(&log.epochs, true);
    // Scan order is data order. C sorts the codes of each system (`sort_obstype`). For
    // distinct keys (frequency index, priority) the sorted order does not depend on the
    // input order, so the reverse scan order must give the C lines too: it makes the sort
    // do work. Premise: no two codes of one system share a key. Equal keys can change
    // place with the input order, so T4b, T7b or T10b would fail then (no false pass).
    let plain_reversed: Vec<_> = plain.iter().rev().copied().collect();
    let combined_reversed: Vec<_> = combined.iter().rev().copied().collect();

    // Run 1, version 2.11: one list; the count of the record N04.
    let lines_c = type_lines(&text_2, LABEL_TYPES_2);
    let lines_rust = written_type_lines(VERSION_2_11, &plain, first);
    assert!(!lines_c.is_empty(), "T3 run 1 has type lines");
    assert!(lines_rust == lines_c, "T4 run 1 type lines equal C");
    assert!(
        written_type_lines(VERSION_2_11, &plain_reversed, first) == lines_c,
        "T4b run 1 type lines equal C for the reverse scan order"
    );
    assert!(
        count_2(&lines_rust) == Some(record.count("N04")[0]),
        "T5 run 1 count of types equals the record"
    );

    // Run 2, version 3.04: per system; the counts of the record N05.
    let lines_c = type_lines(&text_3, LABEL_TYPES_3);
    let lines_rust = written_type_lines(304, &plain, first);
    assert!(!lines_c.is_empty(), "T6 run 2 has type lines");
    assert!(lines_rust == lines_c, "T7 run 2 type lines equal C");
    assert!(
        written_type_lines(304, &plain_reversed, first) == lines_c,
        "T7b run 2 type lines equal C for the reverse scan order"
    );
    assert!(
        counts_3(&lines_rust)[..] == record.count("N05")[..],
        "T8 run 2 counts of types equal the record"
    );

    // Run 9, version 3.04 with the combined codes; the counts of the record M04.
    let lines_c = type_lines(&text_9, LABEL_TYPES_3);
    let lines_rust = written_type_lines(304, &combined, first);
    assert!(!lines_c.is_empty(), "T9 run 9 has type lines");
    assert!(lines_rust == lines_c, "T10 run 9 type lines equal C");
    assert!(
        written_type_lines(304, &combined_reversed, first) == lines_c,
        "T10b run 9 type lines equal C for the reverse scan order"
    );
    assert!(
        counts_3(&lines_rust)[..] == record_9.count("M04")[..],
        "T11 run 9 counts of types equal the record"
    );
    // The combined codes change the lists: run 9 differs from run 2.
    assert!(
        type_lines(&text_9, LABEL_TYPES_3) != type_lines(&text_3, LABEL_TYPES_3),
        "T12 premise: the combined codes change the type lines"
    );
}

/// The public API reports the three known differences with the C names of the values.
#[test]
fn public_api_errors_of_the_known_differences() {
    // KD-OT1, KD-OT2 and KD-OT3, no C result: C skips the token, takes -f 0 as no
    // frequency and checks RINEX 4 codes against `ver4code`.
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
