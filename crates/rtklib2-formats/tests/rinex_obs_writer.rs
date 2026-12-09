//! Tests of the RINEX observation writer (`rtklib2_formats::rinex::write_obs`, task
//! RR-101).
//!
//! Sources of expected values:
//! - the 8 stored C files of `convbin` (`testdata/reference/ubx_20080526_*.{obs,nav}`,
//!   section 19 of `testdata/reference/commands.txt`): tests `round_trip_c_files` and
//!   `run_date_of_c_files`;
//! - the C format strings of `src/rinex.c` at the reference commit 62d4677, worked out
//!   by hand: each such value says "By hand from <C lines>". These tests check the
//!   branches that the 4 stored files do not reach; they are no check against C output.
//!
//! The header values of the round trip are written here from the public files. The
//! order of the satellites of each epoch comes from the C text, through the parsers of
//! `tests/convbin/mod.rs` (the reader of the library sorts them).

mod common;
mod convbin;

use std::path::PathBuf;

use common::testdata;
use rtklib2_core::obs::{ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::rinex::{
    ObsHeader, ObsTypes, read_obs_file, run_date_text, write_obs_epoch, write_obs_header,
};

/// First column (0-based) of the run date in the line `PGM / RUN BY / DATE`. C:
/// `%-20.20s%-20.20s%-20.20s`, `src/rinex.c:2301`.
const RUN_DATE_START: usize = 40;

/// Width of the run date field. C: `%-20.20s`, `src/rinex.c:2301`.
const RUN_DATE_WIDTH: usize = 20;

/// Width of the date text `yyyymmdd hhmmss UTC`. C: `src/rinex.c:184`.
const RUN_DATE_TEXT_WIDTH: usize = 19;

/// Label of the program line.
const PROGRAM_LABEL: &str = "PGM / RUN BY / DATE";

/// The stored C files of section 19 (the obs and the nav files).
const C_FILES: [&str; 8] = [
    "ubx_20080526_304.obs",
    "ubx_20080526_304.nav",
    "ubx_20080526_211.obs",
    "ubx_20080526_211.nav",
    "ubx_20080526_u3.obs",
    "ubx_20080526_u3.nav",
    "ubx_20080526_u4.obs",
    "ubx_20080526_u4.nav",
];

fn stored(name: &str) -> PathBuf {
    testdata("reference").join(name)
}

fn stored_text(name: &str) -> String {
    std::fs::read_to_string(stored(name)).expect("stored C file")
}

/// First column (0-based) of the label of a header line. C: `%-60.60s`, `src/rinex.c:2306`.
const LABEL_START: usize = 60;

/// Whether the line is the program line.
fn is_program_line(line: &str) -> bool {
    line.get(LABEL_START..)
        .is_some_and(|label| label.starts_with(PROGRAM_LABEL))
}

/// The text with the 20 columns of the run date removed from the program line (section
/// 10 of `commands.txt`).
fn without_run_date(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|line| {
            if is_program_line(line) {
                let mut kept = line.to_string();
                kept.replace_range(RUN_DATE_START..RUN_DATE_START + RUN_DATE_WIDTH, "");
                kept
            } else {
                line.to_string()
            }
        })
        .collect()
}

/// Asserts equal lines; the first difference of public data is printed.
fn assert_same_text(name: &str, written: &str, stored: &str) {
    let left = without_run_date(written);
    let right = without_run_date(stored);
    for (index, (a, b)) in left.iter().zip(&right).enumerate() {
        assert_eq!(a, b, "{name}: line {} differs", index + 1);
    }
    assert_eq!(left.len(), right.len(), "{name}: number of lines");
}

// ---------------------------------------------------------------------------------
// Round trip on the stored C files
// ---------------------------------------------------------------------------------

/// Systems of the C default of `convbin` (the C `navsys`), all seven.
const ALL_SYSTEMS: [System; 7] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
    System::Navic,
    System::Sbas,
];

/// Satellite order of each epoch (as in the C text) and the types, from the parsers of
/// `tests/convbin/mod.rs`.
struct CText {
    types: ObsTypes,
    order: Vec<Vec<Satellite>>,
}

/// File u2, version 2.11: `convbin::read_obs_211`.
fn c_text_211(name: &str) -> CText {
    let parsed = convbin::read_obs_211(&stored(name));
    let mut types = ObsTypes::new();
    types.set_version2(parsed.types.clone());
    let order = parsed.epochs.iter().map(|e| e.satellites.clone()).collect();
    CText { types, order }
}

/// Files of version 3.04 and 3.03: `convbin::parse_obs_304`. The parser takes only the
/// version 3.04; the text of u4 gets its version line changed in memory (same layout).
fn c_text_304(name: &str, version_text: &str) -> CText {
    let text = stored_text(name).replacen(version_text, "     3.04", 1);
    let parsed = convbin::parse_obs_304(&text).expect("parse stored C file");
    let mut types = ObsTypes::new();
    for (system, list) in &parsed.types {
        types.set(*system, list.clone());
    }
    let order = parsed.epochs.iter().map(|e| e.satellites.clone()).collect();
    CText { types, order }
}

/// The header values that the C run put into the file (section 19 of `commands.txt`,
/// options of the run).
fn c_header(version: u16, text: CText, epochs: &[ObsEpoch]) -> (ObsHeader, Vec<Vec<Satellite>>) {
    let first = epochs.first().expect("epochs").time;
    let last = epochs.last().expect("epochs").time;
    let mut header = ObsHeader::new(version, text.types, first, last);
    header.program = "CONVBIN EX 2.5.1".to_string();
    header.date = run_date_text(first);
    header.systems = ALL_SYSTEMS.to_vec();
    (header, text.order)
}

/// The epochs of the file in the order of the C text.
fn ordered_epochs(read: &[ObsEpoch], order: &[Vec<Satellite>]) -> Vec<ObsEpoch> {
    assert_eq!(read.len(), order.len(), "number of epochs");
    read.iter()
        .zip(order)
        .enumerate()
        .map(|(index, (epoch, ids))| {
            let satellites = ids
                .iter()
                .map(|id| {
                    epoch
                        .satellites
                        .iter()
                        .find(|sat| sat.satellite == *id)
                        .unwrap_or_else(|| panic!("epoch {index}: reader dropped {id}"))
                        .clone()
                })
                .collect();
            ObsEpoch {
                time: epoch.time,
                satellites,
                code_selection: None,
            }
        })
        .collect()
}

fn write_all(header: &ObsHeader, epochs: &[ObsEpoch]) -> String {
    let mut text = String::new();
    write_obs_header(&mut text, header).expect("header");
    for epoch in epochs {
        write_obs_epoch(&mut text, header, epoch).expect("epoch");
    }
    text
}

/// Check against C: the writer gives the 4 stored observation files of `convbin`, byte
/// for byte except columns 41 to 60 of `PGM / RUN BY / DATE` (E7). u1 is 3.04 with the
/// systems G and S, u2 is 2.11, u3 has the header options of the run (`-hc -hm -hn -ht
/// -ho -hr -ha -hp -hd`, `-ti 2`, `-x G05`, `-sortsats`), u4 is 3.03 without SBAS
/// (`-y S`).
///
/// E14: no effect. The values are written with `%14.3f` of `fmod`, `%14.4f`, `%9.2f`
/// and calendar fields of `floor`; none goes through a platform math function.
#[test]
fn round_trip_c_files() {
    let comments = vec![
        "format: u-blox UBX".to_string(),
        "log: testdata/raw/ubx_20080526.ubx".to_string(),
    ];
    let position = [-3869302.1924, 3436557.7997, 3717357.2463];

    // u1
    let name = "ubx_20080526_304.obs";
    let read = read_obs_file(stored(name)).expect("read u1");
    let text = c_text_304(name, "     3.04");
    let (mut header, order) = c_header(304, text, &read.epochs);
    header.comments = comments.clone();
    header.approx_position = position;
    let epochs = ordered_epochs(&read.epochs, &order);
    assert_same_text(name, &write_all(&header, &epochs), &stored_text(name));

    // u2
    let name = "ubx_20080526_211.obs";
    let read = read_obs_file(stored(name)).expect("read u2");
    let (mut header, order) = c_header(211, c_text_211(name), &read.epochs);
    header.comments = comments.clone();
    header.approx_position = position;
    let epochs = ordered_epochs(&read.epochs, &order);
    assert_same_text(name, &write_all(&header, &epochs), &stored_text(name));

    // u3
    let name = "ubx_20080526_u3.obs";
    let read = read_obs_file(stored(name)).expect("read u3");
    let (mut header, order) = c_header(304, c_text_304(name, "     3.04"), &read.epochs);
    header.comments = [vec!["RTKLIB2_TEST".to_string()], comments.clone()].concat();
    header.marker_name = "MARKER".to_string();
    header.marker_number = "0001".to_string();
    header.marker_type = "GEODETIC".to_string();
    header.observer = "OBSERVER".to_string();
    header.agency = "AGENCY".to_string();
    header.receiver = [
        "0001".to_string(),
        "RECEIVER".to_string(),
        "1.0".to_string(),
    ];
    header.antenna = ["0001".to_string(), "ANTENNA".to_string()];
    header.approx_position = [1000.0, 2000.0, 3000.0];
    header.antenna_delta = [0.1, 0.2, 0.3];
    header.interval = Some(2.0);
    header.excluded = vec![Satellite::new(System::Gps, 5).unwrap()];
    let epochs = ordered_epochs(&read.epochs, &order);
    assert_same_text(name, &write_all(&header, &epochs), &stored_text(name));

    // u4
    let name = "ubx_20080526_u4.obs";
    let read = read_obs_file(stored(name)).expect("read u4");
    let (mut header, order) = c_header(303, c_text_304(name, "     3.03"), &read.epochs);
    header.comments = comments;
    header.approx_position = position;
    header.systems = ALL_SYSTEMS
        .into_iter()
        .filter(|system| *system != System::Sbas)
        .collect();
    let epochs = ordered_epochs(&read.epochs, &order);
    assert_same_text(name, &write_all(&header, &epochs), &stored_text(name));
}

/// Check against C: the date text of `PGM / RUN BY / DATE` (`timestr_rnx`,
/// `src/rinex.c:177-186`). The six numbers of columns 41 to 59 of each of the 8 stored
/// files build a time; `run_date_text` of it gives the text of the file. The seconds
/// part of the time is made non-zero first: C cuts it (`time.sec=0.0`, line 182).
#[test]
fn run_date_of_c_files() {
    for name in C_FILES {
        let text = stored_text(name);
        let line = text
            .lines()
            .find(|line| is_program_line(line))
            .expect("program line");
        let date = &line[RUN_DATE_START..RUN_DATE_START + RUN_DATE_TEXT_WIDTH];
        let number = |from: usize, to: usize| -> f64 { date[from..to].parse().unwrap() };
        let calendar = [
            number(0, 4),
            number(4, 6),
            number(6, 8),
            number(9, 11),
            number(11, 13),
            number(13, 15) + 0.75,
        ];
        let time = Time::from_calendar(calendar).unwrap();
        assert_eq!(run_date_text(time), date, "{name}");
    }
}

// Silence of the shared helpers that this file does not use.
#[allow(dead_code)]
fn unused(_: &SatObs, _: &SignalObs, _: Code, _: Error) {}
