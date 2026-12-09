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
/// E14: no effect. Values: `%14.3f` of `fmod`, `%14.4f`, `%9.2f`, calendar fields of
/// `floor`. `time2epoch_n` threshold `0.5/pow(10.0,n)` (`src/rtkcmn.c:1663`) is an exact
/// power of ten (E14 item 8); port uses `powi`. No platform math function on the path.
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

// ---------------------------------------------------------------------------------
// Header lines. Expected text: by hand from the C format strings of `src/rinex.c`.
// ---------------------------------------------------------------------------------

/// Width of the text part of a header line and of its label (`%-60.60s%-20s`,
/// `src/rinex.c:2306`).
const CONTENT_WIDTH: usize = 60;
const LABEL_WIDTH: usize = 20;

/// Time of the first observation of the made-up headers.
const FIRST: [f64; 6] = [2008.0, 5.0, 26.0, 5.0, 59.0, 24.999];

/// Time of the last observation of the made-up headers.
const LAST: [f64; 6] = [2010.0, 12.0, 31.0, 23.0, 59.0, 59.5];

fn time(calendar: [f64; 6]) -> Time {
    Time::from_calendar(calendar).unwrap()
}

fn pad(text: &str, width: usize) -> String {
    format!("{text:<width$}")
}

fn right(text: &str, width: usize) -> String {
    format!("{text:>width$}")
}

/// A header line of the C layout: the content padded to 60, then the label padded to 20.
fn l80(content: &str, label: &str) -> String {
    format!("{}{}", pad(content, CONTENT_WIDTH), pad(label, LABEL_WIDTH))
}

/// Types of version 3 from a list of systems and their type texts.
fn types3(lists: &[(System, &[&str])]) -> ObsTypes {
    let mut types = ObsTypes::new();
    for (system, list) in lists {
        types.set(*system, list.iter().map(|text| text.to_string()).collect());
    }
    types
}

fn types2(list: &[&str]) -> ObsTypes {
    let mut types = ObsTypes::new();
    types.set_version2(list.iter().map(|text| text.to_string()).collect());
    types
}

/// A header with the system GPS and the made-up times.
fn header(version: u16, types: ObsTypes) -> ObsHeader {
    let mut header = ObsHeader::new(version, types, time(FIRST), time(LAST));
    header.systems = vec![System::Gps];
    header
}

fn header_text(header: &ObsHeader) -> String {
    let mut text = String::new();
    write_obs_header(&mut text, header).expect("header");
    text
}

/// The lines of the header that carry the label.
fn labelled(text: &str, label: &str) -> Vec<String> {
    text.lines()
        .filter(|line| {
            line.get(CONTENT_WIDTH..)
                .is_some_and(|rest| rest.trim_end() == label)
        })
        .map(str::to_string)
        .collect()
}

/// The first line of the header: the version line.
fn first_line(header: &ObsHeader) -> String {
    header_text(header).lines().next().unwrap().to_string()
}

/// By hand from `src/rinex.c:2290-2300`: `%9.2f`, 11 blanks, `OBSERVATION DATA`, the
/// system text of 20 chars, the label. One system gives its own text, any other set gives
/// `M: Mixed`.
#[test]
fn version_line_names_the_system() {
    let rows: [(&[System], &str); 10] = [
        (&[System::Gps], "G: GPS"),
        (&[System::Glonass], "R: GLONASS"),
        (&[System::Galileo], "E: Galileo"),
        (&[System::Qzss], "J: QZSS"),
        (&[System::BeiDou], "C: BeiDou"),
        (&[System::Navic], "I: IRNSS"),
        (&[System::Sbas], "S: SBAS Payload"),
        (&[System::Gps, System::Sbas], "M: Mixed"),
        (&[System::Gps, System::Gps], "G: GPS"),
        (&[], "M: Mixed"),
    ];
    for (systems, name) in rows {
        let mut h = header(304, ObsTypes::new());
        h.systems = systems.to_vec();
        let expected = l80(
            &format!("     3.04           OBSERVATION DATA    {name}"),
            "RINEX VERSION / TYPE",
        );
        assert_eq!(first_line(&h), expected, "{name}");
    }
    // Version 2.11: `%9.2f` of 2.11, same layout.
    let h = header(211, types2(&["C1"]));
    let expected = l80(
        "     2.11           OBSERVATION DATA    G: GPS",
        "RINEX VERSION / TYPE",
    );
    assert_eq!(first_line(&h), expected);
}

/// By hand from `src/rinex.c:2301-2302`: three texts cut to 20 chars, then the label.
#[test]
fn program_line_cuts_each_text() {
    let mut h = header(304, ObsTypes::new());
    h.program = "ABCDEFGHIJKLMNOPQRSTUVWXYZ".to_string();
    h.run_by = "RUNBY".to_string();
    h.date = "20261209 110322 UTC".to_string();
    let content = [
        "ABCDEFGHIJKLMNOPQRST".to_string(),
        pad("RUNBY", 20),
        "20261209 110322 UTC".to_string(),
    ]
    .concat();
    assert_eq!(
        labelled(&header_text(&h), "PGM / RUN BY / DATE"),
        vec![l80(&content, "PGM / RUN BY / DATE")]
    );
}

/// By hand from `src/rinex.c:2304-2307`: one line for each comment that is not empty,
/// cut to 60 chars, in the order of the list.
#[test]
fn comment_lines_skip_empty_and_cut() {
    let mut h = header(304, ObsTypes::new());
    h.comments = vec![
        "first".to_string(),
        String::new(),
        "x".repeat(70),
        "third".to_string(),
    ];
    assert_eq!(
        labelled(&header_text(&h), "COMMENT"),
        vec![
            l80("first", "COMMENT"),
            l80(&"x".repeat(60), "COMMENT"),
            l80("third", "COMMENT"),
        ]
    );
}

/// By hand from `src/rinex.c:2308-2317`: marker, observer and receiver lines. The marker
/// type line exists from version 3.00 (line 2311).
#[test]
fn marker_observer_receiver_lines() {
    let mut h = header(304, ObsTypes::new());
    h.marker_name = "NAME".to_string();
    h.marker_number = "NUM01".to_string();
    h.marker_type = "GEODETIC".to_string();
    h.observer = "OBS".to_string();
    h.agency = "AGENCY".to_string();
    h.receiver = ["REC1".to_string(), "RECTYPE".to_string(), "1.0".to_string()];
    let text = header_text(&h);
    assert_eq!(
        labelled(&text, "MARKER NAME"),
        vec![l80("NAME", "MARKER NAME")]
    );
    assert_eq!(
        labelled(&text, "MARKER NUMBER"),
        vec![l80("NUM01", "MARKER NUMBER")]
    );
    assert_eq!(
        labelled(&text, "MARKER TYPE"),
        vec![l80("GEODETIC", "MARKER TYPE")]
    );
    let observer = [pad("OBS", 20), "AGENCY".to_string()].concat();
    assert_eq!(
        labelled(&text, "OBSERVER / AGENCY"),
        vec![l80(&observer, "OBSERVER / AGENCY")]
    );
    let receiver = [pad("REC1", 20), pad("RECTYPE", 20), "1.0".to_string()].concat();
    assert_eq!(
        labelled(&text, "REC # / TYPE / VERS"),
        vec![l80(&receiver, "REC # / TYPE / VERS")]
    );
    // Version 2.11: no marker type line.
    let mut h = header(211, types2(&["C1"]));
    h.marker_type = "GEODETIC".to_string();
    assert!(labelled(&header_text(&h), "MARKER TYPE").is_empty());
}

/// By hand from `igsanttype`, `src/rinex.c:2234-2271`, and `src/rinex.c:2318-2320`: the
/// antenna number of 20 chars, then the type in the IGS form of 20 chars (name up to 15
/// chars from column 1, radome up to 4 chars from column 17).
#[test]
fn antenna_type_in_igs_form() {
    let rows = [
        // name 11 chars, 5 blanks, radome (lines 2246-2249, 2262-2266)
        ("TRM41249.00     NONE", "TRM41249.00     NONE"),
        // leading blanks skipped (2241), 6 blanks to column 17
        ("  LEIAR25.R3      LEIT", "LEIAR25.R3      LEIT"),
        // 20 chars without a blank: name cut at 15, rest skipped (2250-2254)
        ("ABCDEFGHIJKLMNOPQRST", "ABCDEFGHIJKLMNO     "),
        // radome of 10 chars: 4 are taken (2263-2266)
        ("ANT   LONGRADOME", "ANT             LONG"),
        // radome of 2 chars
        ("ANT AB", "ANT             AB  "),
        // no radome (2258-2259)
        ("ANTENNA", "ANTENNA            "),
        // empty and blank types (2242)
        ("", "                    "),
        ("    ", "                    "),
    ];
    for (input, buffer) in rows {
        let mut h = header(304, ObsTypes::new());
        h.antenna = ["0001".to_string(), input.to_string()];
        let content = [pad("0001", 20), buffer.to_string()].concat();
        assert_eq!(
            labelled(&header_text(&h), "ANT # / TYPE"),
            vec![l80(&content, "ANT # / TYPE")],
            "{input:?}"
        );
    }
}

/// By hand from `src/rinex.c:2322-2327`: three `%14.4f` values and 18 blanks; a value
/// whose absolute value is 1E8 or more, or that is not a number, is written as 0.
#[test]
fn position_and_delta_lines() {
    let mut h = header(304, ObsTypes::new());
    h.approx_position = [1.5, -2.25, 99999999.0];
    h.antenna_delta = [1e8, -1e8, f64::NAN];
    let text = header_text(&h);
    let position = [
        right("1.5000", 14),
        right("-2.2500", 14),
        right("99999999.0000", 14),
    ]
    .concat();
    let delta = [
        right("0.0000", 14),
        right("0.0000", 14),
        right("0.0000", 14),
    ]
    .concat();
    assert_eq!(
        labelled(&text, "APPROX POSITION XYZ"),
        vec![l80(&position, "APPROX POSITION XYZ")]
    );
    assert_eq!(
        labelled(&text, "ANTENNA: DELTA H/E/N"),
        vec![l80(&delta, "ANTENNA: DELTA H/E/N")]
    );
}

/// By hand from `src/rinex.c:2329-2332` and `outobstype_ver2`, `src/rinex.c:2092-2111`:
/// the line `WAVELENGTH FACT L1/2` and the types: the count `%6d`, 9 types of `%6s` on a
/// line, a continuation line of 6 blanks, the blank fill to column 60.
#[test]
fn version_2_type_lines() {
    let wavelength = l80(
        &format!("{}{}", right("1", 6), right("1", 6)),
        "WAVELENGTH FACT L1/2",
    );
    let h = header(211, types2(&["C1", "L1", "D1", "S1"]));
    let text = header_text(&h);
    assert_eq!(labelled(&text, "WAVELENGTH FACT L1/2"), vec![wavelength]);
    let content = ["     4", "    C1", "    L1", "    D1", "    S1"].concat();
    assert_eq!(
        labelled(&text, "# / TYPES OF OBSERV"),
        vec![l80(&content, "# / TYPES OF OBSERV")]
    );
    // 9 types: one line (the fill is empty, line 2108).
    let nine = ["C1", "L1", "D1", "S1", "C2", "L2", "D2", "S2", "P1"];
    let content = [
        "     9".to_string(),
        nine.iter().map(|t| right(t, 6)).collect::<String>(),
    ]
    .concat();
    let h = header(211, types2(&nine));
    assert_eq!(
        labelled(&header_text(&h), "# / TYPES OF OBSERV"),
        vec![l80(&content, "# / TYPES OF OBSERV")]
    );
    // 10 types: second line has 6 blanks and one type.
    let ten = ["C1", "L1", "D1", "S1", "C2", "L2", "D2", "S2", "P1", "P2"];
    let first = [
        "    10".to_string(),
        ten[..9].iter().map(|t| right(t, 6)).collect::<String>(),
    ]
    .concat();
    let second = ["      ", "    P2"].concat();
    let h = header(211, types2(&ten));
    assert_eq!(
        labelled(&header_text(&h), "# / TYPES OF OBSERV"),
        vec![
            l80(&first, "# / TYPES OF OBSERV"),
            l80(&second, "# / TYPES OF OBSERV")
        ]
    );
    // No type: the count 0 and 54 blanks (line 2108-2109).
    let h = header(211, ObsTypes::new());
    assert_eq!(
        labelled(&header_text(&h), "# / TYPES OF OBSERV"),
        vec![l80("     0", "# / TYPES OF OBSERV")]
    );
}

/// By hand from `outobstype_ver3`, `src/rinex.c:2113-2143`: the system letter, 2 blanks,
/// the count `%3d`, 13 types of `" %3s"` on a line, 2 blanks and the label; a list of
/// more than 13 types goes on a line that starts with 6 blanks.
#[test]
fn version_3_type_lines() {
    let label = "SYS / # / OBS TYPES";
    let thirteen = [
        "C1C", "L1C", "D1C", "S1C", "C2W", "L2W", "D2W", "S2W", "C5X", "L5X", "D5X", "S5X", "C1W",
    ];
    let body: String = thirteen.iter().map(|t| format!(" {t}")).collect();
    let h = header(304, types3(&[(System::Gps, &thirteen)]));
    assert_eq!(
        labelled(&header_text(&h), label),
        vec![l80(&format!("G   13{body}"), label)]
    );
    let mut fourteen = thirteen.to_vec();
    fourteen.push("L1W");
    let h = header(304, types3(&[(System::Gps, &fourteen)]));
    assert_eq!(
        labelled(&header_text(&h), label),
        vec![
            l80(&format!("G   14{body}"), label),
            l80("       L1W", label)
        ]
    );
}

/// By hand from `src/rinex.c:2121-2122`: the lists come in the C order of the systems
/// (GPS, GLONASS, Galileo, QZSS, SBAS, BeiDou, NavIC), not in the order of the calls; a
/// system that is not in the header or that has no type is left out.
#[test]
fn version_3_type_lists_follow_c_order() {
    let label = "SYS / # / OBS TYPES";
    let mut types = ObsTypes::new();
    types.set(System::BeiDou, vec!["C2I".to_string()]);
    types.set(System::Galileo, vec!["C1X".to_string(), "L1X".to_string()]);
    types.set(System::Gps, vec!["C1C".to_string()]);
    types.set(System::Glonass, vec!["C1C".to_string()]);
    types.set(System::Qzss, Vec::new());
    types.set(System::Sbas, vec!["C1C".to_string()]);
    let mut h = header(304, types);
    // GLONASS and SBAS are not in the header.
    h.systems = vec![System::BeiDou, System::Galileo, System::Gps, System::Qzss];
    assert_eq!(
        labelled(&header_text(&h), label),
        vec![
            l80("G    1 C1C", label),
            l80("E    2 C1X L1X", label),
            l80("C    1 C2I", label),
        ]
    );
}

/// By hand from `src/rinex.c:2131-2134`: BeiDou types with `2` as second char are
/// written with `1` in version 3.02 only; other versions and other systems keep them.
#[test]
fn beidou_types_of_version_3_02() {
    let label = "SYS / # / OBS TYPES";
    let list: &[&str] = &["C2I", "C7I"];
    for (version, expected) in [(302, "C    2 C1I C7I"), (303, "C    2 C2I C7I")] {
        let mut h = header(version, types3(&[(System::BeiDou, list)]));
        h.systems = vec![System::BeiDou];
        assert_eq!(
            labelled(&header_text(&h), label),
            vec![l80(expected, label)],
            "{version}"
        );
    }
    let h = header(302, types3(&[(System::Gps, &["C2W"])]));
    assert_eq!(
        labelled(&header_text(&h), label),
        vec![l80("G    1 C2W", label)]
    );
}

/// By hand from `src/rinex.c:2336-2338`: the line `INTERVAL` (`%10.3f`, 50 blanks) only
/// when the interval is above 0.
#[test]
fn interval_line() {
    let label = "INTERVAL";
    for (interval, expected) in [
        (Some(1.0), vec![l80("     1.000", label)]),
        (Some(0.0), vec![]),
        (Some(-1.0), vec![]),
        (None, vec![]),
    ] {
        let mut h = header(304, ObsTypes::new());
        h.interval = interval;
        assert_eq!(labelled(&header_text(&h), label), expected, "{interval:?}");
    }
}

/// By hand from `src/rinex.c:2339-2345`: `  %04.0f    %02.0f    %02.0f    %02.0f    %02.0f
///   %010.7f     %-12s` with the system text `GPS`. `time2epoch` has no carry and no
/// rounding to the next second (unlike `time2epoch_n` of the epoch line): second 59.99999996
/// prints `60.0000000` and keeps the minute.
#[test]
fn time_lines() {
    let text = header_text(&header(304, ObsTypes::new()));
    assert_eq!(
        labelled(&text, "TIME OF FIRST OBS"),
        vec![l80(
            "  2008    05    26    05    59   24.9990000     GPS",
            "TIME OF FIRST OBS"
        )]
    );
    assert_eq!(
        labelled(&text, "TIME OF LAST OBS"),
        vec![l80(
            "  2010    12    31    23    59   59.5000000     GPS",
            "TIME OF LAST OBS"
        )]
    );
    let mut h = header(304, ObsTypes::new());
    h.last = time([2010.0, 12.0, 31.0, 23.0, 59.0, 59.0]) + 0.99999996;
    assert_eq!(
        labelled(&header_text(&h), "TIME OF LAST OBS"),
        vec![l80(
            "  2010    12    31    23    59   60.0000000     GPS",
            "TIME OF LAST OBS"
        )]
    );
}

/// By hand from `outrnx_phase_shift`, `src/rinex.c:2145-2181`, and the table
/// `ref_code` (2148-2156): a line for each `L` type; a reference code of the system gets
/// no value, any other code gets `%8.5f` of the shift, which is 0 here. Lines exist
/// from version 3.01 (line 2347). BeiDou types of 3.02 are named `1x` after the check.
#[test]
fn phase_shift_lines() {
    let label = "SYS / PHASE SHIFT";
    let mut types = ObsTypes::new();
    types.set(
        System::Gps,
        ["C1C", "L1C", "L2W", "L5X", "LZZ"]
            .map(String::from)
            .to_vec(),
    );
    types.set(System::Galileo, ["L1B", "L1X"].map(String::from).to_vec());
    types.set(
        System::BeiDou,
        ["L2I", "L2X", "L7I"].map(String::from).to_vec(),
    );
    let systems = vec![System::Gps, System::Galileo, System::BeiDou];
    let mut h = header(301, types);
    h.systems = systems;
    let expected = vec![
        l80("G L1C", label),
        l80("G L2W  0.00000", label),
        l80("G L5X  0.00000", label),
        l80("G LZZ  0.00000", label),
        l80("E L1B", label),
        l80("E L1X  0.00000", label),
        l80("C L2I", label),
        l80("C L2X  0.00000", label),
        l80("C L7I", label),
    ];
    assert_eq!(labelled(&header_text(&h), label), expected);
    // Version 3.02: B2 is named B1 in the printed type, the reference test is on `2I`.
    h.version = 302;
    let expected302 = vec![
        l80("G L1C", label),
        l80("G L2W  0.00000", label),
        l80("G L5X  0.00000", label),
        l80("G LZZ  0.00000", label),
        l80("E L1B", label),
        l80("E L1X  0.00000", label),
        l80("C L1I", label),
        l80("C L1X  0.00000", label),
        l80("C L7I", label),
    ];
    assert_eq!(labelled(&header_text(&h), label), expected302);
    // Version 3.00: no phase shift line.
    h.version = 300;
    assert!(labelled(&header_text(&h), label).is_empty());
}

/// By hand from `outrnx_glo_fcn`, `src/rinex.c:2183-2211`: `%3d` of the count, then
/// ` R%02d %2d` for each slot, 8 on a line, the fill of 7 blanks for each missing slot,
/// one blank and the label; slots in the order of the slot number; none when the system
/// GLONASS is not in the header. The lines exist from version 3.02 (line 2350).
#[test]
fn glonass_slot_lines() {
    let label = "GLONASS SLOT / FRQ #";
    let mut h = header(302, ObsTypes::new());
    // GLONASS not in the header: count 0.
    h.glonass_slots = vec![(3, -4)];
    assert_eq!(labelled(&header_text(&h), label), vec![l80("  0", label)]);
    h.systems = vec![System::Glonass];
    h.glonass_slots = vec![(3, -4), (1, 5)];
    assert_eq!(
        labelled(&header_text(&h), label),
        vec![l80("  2 R01  5 R03 -4", label)]
    );
    // 9 slots: two lines, the second starts with 3 blanks.
    h.glonass_slots = (1..=9).map(|prn| (prn, 1)).collect();
    let first = format!(
        "  9{}",
        " R01  1 R02  1 R03  1 R04  1 R05  1 R06  1 R07  1 R08  1"
    );
    assert_eq!(
        labelled(&header_text(&h), label),
        vec![l80(&first, label), l80("    R09  1", label)]
    );
    // Version 3.01: no line.
    h.version = 301;
    assert!(labelled(&header_text(&h), label).is_empty());
}

/// By hand from `outrnx_glo_bias`, `src/rinex.c:2213-2227`: with GLONASS four pairs of
/// the code and `%8.3f`, then 8 blanks; without GLONASS 60 blanks. From version 3.02.
#[test]
fn glonass_bias_line() {
    let label = "GLONASS COD/PHS/BIS";
    let mut h = header(302, ObsTypes::new());
    h.glonass_biases = [-1.5, 0.25, 10.0, 0.0];
    assert_eq!(labelled(&header_text(&h), label), vec![l80("", label)]);
    h.systems = vec![System::Glonass];
    let content = " C1C   -1.500 C1P    0.250 C2C   10.000 C2P    0.000";
    assert_eq!(labelled(&header_text(&h), label), vec![l80(content, label)]);
    h.version = 301;
    assert!(labelled(&header_text(&h), label).is_empty());
}

/// By hand from `src/rinex.c:2288-2354`: whole made-up header with no value set, version
/// 3.04, lines in C order. Also the E12 test: header built with `ObsHeader::new` and
/// `ObsTypes::new`, fields set by assignment.
#[test]
fn whole_header_in_c_order() {
    let mut h = ObsHeader::new(304, ObsTypes::new(), time(FIRST), time(LAST));
    h.marker_name = "M".to_string();
    let zeros = [
        right("0.0000", 14),
        right("0.0000", 14),
        right("0.0000", 14),
    ]
    .concat();
    let lines = [
        l80(
            "     3.04           OBSERVATION DATA    M: Mixed",
            "RINEX VERSION / TYPE",
        ),
        l80("", "PGM / RUN BY / DATE"),
        l80("M", "MARKER NAME"),
        l80("", "MARKER NUMBER"),
        l80("", "MARKER TYPE"),
        l80("", "OBSERVER / AGENCY"),
        l80("", "REC # / TYPE / VERS"),
        l80("", "ANT # / TYPE"),
        l80(&zeros, "APPROX POSITION XYZ"),
        l80(&zeros, "ANTENNA: DELTA H/E/N"),
        l80(
            "  2008    05    26    05    59   24.9990000     GPS",
            "TIME OF FIRST OBS",
        ),
        l80(
            "  2010    12    31    23    59   59.5000000     GPS",
            "TIME OF LAST OBS",
        ),
        l80("  0", "GLONASS SLOT / FRQ #"),
        l80("", "GLONASS COD/PHS/BIS"),
        l80("", "END OF HEADER"),
    ];
    let expected = lines
        .iter()
        .map(|line| format!("{line}\n"))
        .collect::<String>();
    assert_eq!(header_text(&h), expected);
}

/// Version rules (epic D8): 2.10 to 2.12 and 3.00 to 3.05 are written; version 4.00 and
/// the others give `UnsupportedVersion` and nothing is written.
#[test]
fn unsupported_versions() {
    for version in [210, 211, 212, 300, 301, 302, 303, 304, 305] {
        let types = if version < 300 {
            types2(&["C1"])
        } else {
            ObsTypes::new()
        };
        let mut text = String::new();
        let h = header(version, types);
        assert!(write_obs_header(&mut text, &h).is_ok(), "{version}");
    }
    for version in [0, 209, 213, 250, 299, 306, 400, 500] {
        let h = header(version, ObsTypes::new());
        let mut text = String::new();
        match write_obs_header(&mut text, &h) {
            Err(Error::UnsupportedVersion { version: found }) => {
                assert_eq!(found, f64::from(version) / 100.0);
            }
            other => panic!("version {version}: {other:?}"),
        }
        assert!(text.is_empty(), "{version}");
        let epoch = ObsEpoch {
            time: time(FIRST),
            satellites: Vec::new(),
            code_selection: None,
        };
        assert!(matches!(
            write_obs_epoch(&mut text, &h, &epoch),
            Err(Error::UnsupportedVersion { .. })
        ));
    }
}

/// Lists of types that do not fit the version, and a type text that is not 2 or 3 ASCII
/// chars, give `Error::ObsTypes` and nothing is written (KD-O3).
#[test]
fn obs_types_that_do_not_fit() {
    let mut cases = vec![
        header(211, types3(&[(System::Gps, &["C1C"])])),
        header(304, types2(&["C1"])),
        header(304, types3(&[(System::Gps, &["C"])])),
        header(304, types3(&[(System::Gps, &["C1CX"])])),
        header(211, types2(&["C\u{e9}"])),
    ];
    // A list of version 3 for a system that the header does not write is also checked.
    let mut other = header(304, types3(&[(System::Glonass, &["C1CX"])]));
    other.systems = vec![System::Gps];
    cases.push(other);
    for h in cases {
        let mut text = String::new();
        assert!(matches!(
            write_obs_header(&mut text, &h),
            Err(Error::ObsTypes { .. })
        ));
        assert!(text.is_empty());
        let epoch = ObsEpoch {
            time: time(FIRST),
            satellites: Vec::new(),
            code_selection: None,
        };
        assert!(matches!(
            write_obs_epoch(&mut text, &h, &epoch),
            Err(Error::ObsTypes { .. })
        ));
    }
}

// ---------------------------------------------------------------------------------
// Epoch records. Expected text: by hand from `outrnxobsb`, `src/rinex.c:2472-2594`, and
// `outrnxobsf`, `src/rinex.c:2357-2372`.
// ---------------------------------------------------------------------------------

/// Width of one observation field: `%14.3f`, the LLI digit, the strength digit.
const FIELD_TEXT_WIDTH: usize = 16;

/// A signal with the four values.
fn signal(code: Code, values: [f64; 4], lli: u8) -> SignalObs {
    SignalObs {
        code,
        pseudorange: Some(values[0]),
        phase: Some(values[1]),
        doppler: Some(values[2]),
        snr: Some(values[3]),
        lli,
    }
}

/// A signal with a pseudorange only.
fn pseudorange_only(code: Code, value: f64) -> SignalObs {
    SignalObs {
        code,
        pseudorange: Some(value),
        phase: None,
        doppler: None,
        snr: None,
        lli: 0,
    }
}

fn epoch(calendar: [f64; 6], satellites: Vec<SatObs>) -> ObsEpoch {
    ObsEpoch {
        time: time(calendar),
        satellites,
        code_selection: None,
    }
}

fn epoch_text(header: &ObsHeader, epoch: &ObsEpoch) -> String {
    let mut text = String::new();
    write_obs_epoch(&mut text, header, epoch).expect("epoch");
    text
}

/// The text of one field: `%14.3f` of the value, the LLI digit, a blank.
fn field(value: &str, lli: &str) -> String {
    format!("{}{}", right(value, 14), pad(lli, 2))
}

fn blank_field() -> String {
    " ".repeat(FIELD_TEXT_WIDTH)
}

/// Epoch line of version 3 with the first time of the made-up header and `count`
/// satellites. C: `"> %04.0f %02.0f ... %010.7f  %d%3d%21s"`, `src/rinex.c:2521`.
fn epoch_line_3(count: usize) -> String {
    format!(
        "> 2008 05 26 05 59 24.9990000  0{count:3}{}\n",
        " ".repeat(21)
    )
}

const GPS_TYPES: [&str; 4] = ["C1C", "L1C", "D1C", "S1C"];

/// Values of the first record: pseudorange, phase, doppler, strength.
const VALUES: [f64; 4] = [21234567.891, 111598765.4321, -1234.5, 45.0];

/// A version 3 record: the satellite id of 3 chars and the four fields. By hand from
/// `%14.3f` of each value (lines 2363, 2534, 2546-2570); the pseudorange, the doppler and
/// the strength have a blank LLI (the C call passes -1).
#[test]
fn version_3_epoch_and_record() {
    let h = header(304, types3(&[(System::Gps, &GPS_TYPES)]));
    let e = epoch(
        FIRST,
        vec![convbin::sat_obs(
            System::Gps,
            5,
            vec![signal(Code::L1C, VALUES, 0)],
        )],
    );
    let record = [
        "G05".to_string(),
        field("21234567.891", ""),
        field("111598765.432", ""),
        field("-1234.500", ""),
        field("45.000", ""),
        "\n".to_string(),
    ]
    .concat();
    assert_eq!(epoch_text(&h, &e), [epoch_line_3(1), record].concat());
}

/// By hand from `src/rinex.c:2365-2370`: the LLI digit is `lli & 7`, blank for 0; the bits
/// 0x40 and 0x80 are not printed. Only the phase field has the digit (the other C calls
/// pass -1: lines 2559, 2568, 2569).
#[test]
fn lli_digit_of_the_phase_field() {
    let h = header(304, types3(&[(System::Gps, &GPS_TYPES)]));
    let rows = [
        (0x00, ""),
        (0x01, "1"),
        (0x02, "2"),
        (0x04, "4"),
        (0x03, "3"),
        (0x07, "7"),
        (0x40, ""),
        (0x80, ""),
        (0xc0, ""),
        (0x45, "5"),
    ];
    for (lli, digit) in rows {
        let e = epoch(
            FIRST,
            vec![convbin::sat_obs(
                System::Gps,
                1,
                vec![signal(Code::L1C, VALUES, lli)],
            )],
        );
        let record = [
            "G01".to_string(),
            field("21234567.891", ""),
            field("111598765.432", digit),
            field("-1234.500", ""),
            field("45.000", ""),
            "\n".to_string(),
        ]
        .concat();
        assert_eq!(
            epoch_text(&h, &e),
            [epoch_line_3(1), record].concat(),
            "lli {lli:#04x}"
        );
    }
}

/// By hand from `src/rinex.c:2359-2364`: a value of 0 is 14 blanks; a value of 1e9 or more
/// is `fmod(value,1e9)` (the test for 0 comes first, so exactly 1e9 gives `0.000`); a
/// negative value keeps its sign. A blank phase keeps its LLI digit (line 2365 tests
/// only `lli`).
#[test]
fn value_forms_of_a_field() {
    let types = ["L1C"];
    let h = header(304, types3(&[(System::Gps, &types)]));
    let phase = |value: Option<f64>, lli: u8| SignalObs {
        code: Code::L1C,
        pseudorange: None,
        phase: value,
        doppler: None,
        snr: None,
        lli,
    };
    let rows: [(Option<f64>, u8, String); 7] = [
        (Some(1234567890.123), 0, field("234567890.123", "")),
        (Some(1e9), 0, field("0.000", "")),
        (Some(-1234567890.5), 0, field("-234567890.500", "")),
        (Some(0.0), 0, blank_field()),
        (None, 0, blank_field()),
        (None, 1, format!("{}1 ", " ".repeat(14))),
        (Some(-0.0004), 0, field("-0.000", "")),
    ];
    for (value, lli, text) in rows {
        let e = epoch(
            FIRST,
            vec![convbin::sat_obs(System::Gps, 1, vec![phase(value, lli)])],
        );
        let record = ["G01", &text, "\n"].concat();
        assert_eq!(
            epoch_text(&h, &e),
            [epoch_line_3(1), record].concat(),
            "{value:?}"
        );
    }
}

/// By hand from `src/rinex.c:2483-2504`, `2524-2539`: the written satellites keep the
/// order of the epoch; an excluded satellite, a satellite of a system that is not in the
/// header, a satellite with no signal of a listed type and a satellite of a system with
/// no type list are left out, and the count of the epoch line is the number written.
#[test]
fn satellite_selection() {
    let mut h = header(
        304,
        types3(&[
            (System::Gps, &["C1C"]),
            (System::Galileo, &["C1X"]),
            (System::BeiDou, &["C2I"]),
        ]),
    );
    h.systems = vec![System::Gps, System::Galileo, System::Glonass];
    h.excluded = vec![convbin::satellite(System::Gps, 3)];
    let p = |code| vec![pseudorange_only(code, 20000000.0)];
    let e = epoch(
        FIRST,
        vec![
            convbin::sat_obs(System::Gps, 18, p(Code::L1C)),
            convbin::sat_obs(System::Gps, 3, p(Code::L1C)),
            convbin::sat_obs(System::Gps, 5, p(Code::L2W)),
            convbin::sat_obs(System::Galileo, 7, p(Code::L1X)),
            convbin::sat_obs(System::BeiDou, 6, p(Code::L2I)),
            convbin::sat_obs(System::Glonass, 2, p(Code::L1C)),
            convbin::sat_obs(System::Gps, 9, p(Code::L1C)),
        ],
    );
    let value = field("20000000.000", "");
    let expected = [
        epoch_line_3(3),
        format!("G18{value}\n"),
        format!("E07{value}\n"),
        format!("G09{value}\n"),
    ]
    .concat();
    assert_eq!(epoch_text(&h, &e), expected);
}

/// By hand from `src/rinex.c:2505`: an epoch with no written satellite writes nothing.
#[test]
fn epoch_without_satellites_writes_nothing() {
    let h = header(304, types3(&[(System::Gps, &["C1C"])]));
    let none = epoch(FIRST, Vec::new());
    assert_eq!(epoch_text(&h, &none), "");
    let other = epoch(
        FIRST,
        vec![convbin::sat_obs(
            System::Gps,
            1,
            vec![pseudorange_only(Code::L2W, 2e7)],
        )],
    );
    assert_eq!(epoch_text(&h, &other), "");
}

/// By hand from `src/rinex.c:2483`: at most 96 satellites (`MAXOBS`, `src/rtklib.h:253`).
/// 97 satellites that would all be written: 32 GPS, 27 GLONASS, 36 Galileo, 2 BeiDou; the
/// last (C02) is left out and the count is 96.
#[test]
fn at_most_96_satellites() {
    let list: &[&str] = &["C1C"];
    let mut h = header(
        304,
        types3(&[
            (System::Gps, list),
            (System::Glonass, list),
            (System::Galileo, list),
            (System::BeiDou, list),
        ]),
    );
    h.systems = vec![
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::BeiDou,
    ];
    let one = || vec![pseudorange_only(Code::L1C, 2e7)];
    let mut sats = Vec::new();
    for (system, last) in [
        (System::Gps, 32),
        (System::Glonass, 27),
        (System::Galileo, 36),
        (System::BeiDou, 2),
    ] {
        for prn in 1..=last {
            sats.push(convbin::sat_obs(system, prn, one()));
        }
    }
    assert_eq!(sats.len(), 97);
    let text = epoch_text(&h, &epoch(FIRST, sats));
    assert!(text.starts_with(&epoch_line_3(96)));
    assert!(text.contains("\nC01"));
    assert!(!text.contains("\nC02"));
    assert_eq!(text.lines().count(), 97);
}

/// By hand from `obsindex`, `src/rinex.c:2380-2385`, `2497-2501`, `2529-2531`: a masked
/// code is not used. Version 3: the mask of the system. A satellite whose only signal is
/// masked is not written. Version 2: the filter uses the GPS mask and the GPS type list
/// for every system (line 2497); the field uses the mask of the satellite's system (2531).
#[test]
fn code_mask() {
    // Version 3: C1C is masked, C2W is not.
    let mut h = header(304, types3(&[(System::Gps, &["C1C", "C2W"])]));
    h.masked = vec![(System::Gps, Code::L1C)];
    let e = epoch(
        FIRST,
        vec![
            convbin::sat_obs(
                System::Gps,
                1,
                vec![
                    pseudorange_only(Code::L1C, 1.0e7),
                    pseudorange_only(Code::L2W, 2.0e7),
                ],
            ),
            convbin::sat_obs(System::Gps, 2, vec![pseudorange_only(Code::L1C, 1.0e7)]),
        ],
    );
    let expected = [
        epoch_line_3(1),
        format!("G01{}{}\n", blank_field(), field("20000000.000", "")),
    ]
    .concat();
    assert_eq!(epoch_text(&h, &e), expected);
    // Version 2: the GLONASS mask is used for the field only.
    let mut h = header(211, types2(&["C1"]));
    h.systems = vec![System::Gps, System::Glonass];
    h.masked = vec![(System::Glonass, Code::L1C)];
    let e = epoch(
        FIRST,
        vec![
            convbin::sat_obs(System::Glonass, 4, vec![pseudorange_only(Code::L1C, 1.0e7)]),
            convbin::sat_obs(System::Gps, 4, vec![pseudorange_only(Code::L1C, 1.0e7)]),
        ],
    );
    let expected = [
        " 08 05 26 05 59 24.9990000  0  2R04G04\n".to_string(),
        format!("{}\n", blank_field()),
        format!("{}\n", field("10000000.000", "")),
    ]
    .concat();
    assert_eq!(epoch_text(&h, &e), expected);
    // Version 2: the GPS mask drops a satellite of another system too (line 2497).
    h.masked = vec![(System::Gps, Code::L1C)];
    let e = epoch(
        FIRST,
        vec![convbin::sat_obs(
            System::Glonass,
            4,
            vec![pseudorange_only(Code::L1C, 1.0e7)],
        )],
    );
    assert_eq!(epoch_text(&h, &e), "");
}

/// By hand from the version 2 branch of `obsindex`, `src/rinex.c:2387-2429`, with the
/// order of its `else if` chain. Each row: the version, the type, the system, the code
/// and whether the signal fills the type. A row where a rule on the frequency digit alone
/// would give the other answer is marked.
#[test]
fn version_2_type_matching() {
    use System::{BeiDou, Galileo, Glonass, Gps, Qzss, Sbas};
    // (version, type, system, code, found)
    let rows = [
        (211, "C1", Gps, Code::L1C, true),
        (211, "C1", Gps, Code::L1W, false), // digit alone: true
        (211, "C1", Sbas, Code::L1C, true),
        (211, "C1", Galileo, Code::L1X, true), // not in the list of line 2388: id[0]
        (211, "P1", Gps, Code::L1W, true),
        (211, "P1", Gps, Code::L1C, false), // digit alone: true
        (211, "P1", Gps, Code::L1N, true),
        (211, "C2", Gps, Code::L2X, true),
        (211, "C2", Qzss, Code::L2L, true),
        (211, "C2", Gps, Code::L2W, false), // digit alone: true
        (211, "C2", Glonass, Code::L2C, true),
        (211, "C2", Glonass, Code::L2P, false), // digit alone: true
        (211, "P2", Gps, Code::L2W, true),
        (211, "P2", Glonass, Code::L2P, true),
        (211, "P2", Gps, Code::L2X, false), // digit alone: true
        (211, "L1", Gps, Code::L1C, true),
        (211, "L2", Gps, Code::L2W, true),
        (211, "L5", Gps, Code::L5Q, true),
        (211, "S1", Gps, Code::L1W, true),
        (211, "D2", Gps, Code::L2P, true),
        (211, "L2", Gps, Code::L1C, false),
        // RINEX 2.12 letters (lines 2407-2420), not in 2.11
        (212, "LA", Gps, Code::L1C, true),
        (211, "LA", Gps, Code::L1C, false),
        (212, "LB", Gps, Code::L1L, true),
        (212, "LB", Gps, Code::L1C, false),
        (212, "LC", Gps, Code::L2L, true),
        (212, "LC", Gps, Code::L2W, false),
        (212, "LD", Glonass, Code::L2C, true),
        (212, "LD", Gps, Code::L2C, false),
        // BeiDou B1 is `2` in version 2 (line 2421)
        (211, "L2", BeiDou, Code::L2I, true),
        (211, "L2", BeiDou, Code::L2X, true),
        (211, "L2", BeiDou, Code::L2W, false), // digit alone: true
        (211, "C2", BeiDou, Code::L2Q, true),
    ];
    for (version, tobs, system, code, found) in rows {
        let mut h = header(version, types2(&[tobs]));
        h.systems = vec![system];
        let e = epoch(
            FIRST,
            vec![convbin::sat_obs(
                system,
                match system {
                    Qzss => 193,
                    Sbas => 120,
                    _ => 3,
                },
                vec![pseudorange_only(code, 2e7)],
            )],
        );
        let text = epoch_text(&h, &e);
        assert_eq!(
            !text.is_empty(),
            found,
            "{version} {tobs} {system:?} {code:?}"
        );
    }
}

/// By hand from `src/rinex.c:2430-2433`: in version 3 the code text must equal the type
/// without its first char.
#[test]
fn version_3_type_matching() {
    let h = header(304, types3(&[(System::Gps, &["C1W"])]));
    for (code, found) in [(Code::L1W, true), (Code::L1C, false), (Code::L2W, false)] {
        let e = epoch(
            FIRST,
            vec![convbin::sat_obs(
                System::Gps,
                3,
                vec![pseudorange_only(code, 2e7)],
            )],
        );
        assert_eq!(!epoch_text(&h, &e).is_empty(), found, "{code:?}");
    }
}

/// By hand from `src/rinex.c:2380-2433`: the first signal in the list that fits the type
/// is the one that is written (the C slot order), also when a later one fits too.
#[test]
fn first_matching_signal_wins() {
    let h = header(211, types2(&["L1"]));
    let first = SignalObs {
        code: Code::L1W,
        pseudorange: None,
        phase: Some(100.0),
        doppler: None,
        snr: None,
        lli: 0,
    };
    let second = SignalObs {
        code: Code::L1C,
        phase: Some(200.0),
        ..first.clone()
    };
    let e = epoch(
        FIRST,
        vec![convbin::sat_obs(System::Gps, 3, vec![first, second])],
    );
    let expected = [
        " 08 05 26 05 59 24.9990000  0  1G03\n".to_string(),
        format!("{}\n", field("100.000", "")),
    ]
    .concat();
    assert_eq!(epoch_text(&h, &e), expected);
}

/// Version 2 epoch: 13 satellites need two satellite lines (12 on the first, a
/// continuation of 32 blanks), 6 types need two field lines (5 on the first). By hand
/// from `src/rinex.c:2512-2519`, `2538-2542`, `2593`. The signals have `L1C` codes; type
/// `C1` and `L1` find the signal, `C2` and `L2` find none.
#[test]
fn version_2_epoch_lines() {
    let h = header(211, types2(&["C1", "L1", "D1", "S1", "C2", "L2"]));
    let sats: Vec<SatObs> = (1..=13)
        .map(|prn| {
            convbin::sat_obs(
                System::Gps,
                prn,
                vec![pseudorange_only(Code::L1C, 2e7 + f64::from(prn))],
            )
        })
        .collect();
    let mut expected = String::from(" 08 05 26 05 59 24.9990000  0 13");
    for prn in 1..=12 {
        expected += &format!("G{prn:02}");
    }
    expected += &format!("\n{}G13\n", " ".repeat(32));
    for prn in 1..=13 {
        let first = [
            field(&format!("200000{prn:02}.000"), ""),
            blank_field(),
            blank_field(),
            blank_field(),
            blank_field(),
        ]
        .concat();
        expected += &format!("{first}\n{}\n", blank_field());
    }
    assert_eq!(epoch_text(&h, &epoch(FIRST, sats)), expected);
}

/// By hand from `src/rinex.c:2514`: the year of the version 2 line is `(int)ep[0]%100`.
#[test]
fn version_2_year_has_two_digits() {
    let h = header(211, types2(&["C1"]));
    for (year, text) in [
        (1999.0, "99"),
        (2000.0, "00"),
        (2008.0, "08"),
        (2079.0, "79"),
    ] {
        let e = epoch(
            [year, 1.0, 2.0, 3.0, 4.0, 5.0],
            vec![convbin::sat_obs(
                System::Gps,
                1,
                vec![pseudorange_only(Code::L1C, 1.0)],
            )],
        );
        let line = epoch_text(&h, &e).lines().next().unwrap().to_string();
        assert_eq!(line, format!(" {text} 01 02 03 04 05.0000000  0  1G01"));
    }
}

/// By hand from `time2epoch_n`, `src/rtkcmn.c:1660-1665`: the time is rounded to 7
/// decimals, and a fraction with `1-frac < 0.5e-7` rounds to the next second. 0.99999996
/// rounds up (4e-8 < 5e-8), 0.99999994 does not (6e-8) and prints 7 decimals.
#[test]
fn epoch_time_rounds_to_7_decimals() {
    let h = header(304, types3(&[(System::Gps, &["C1C"])]));
    let one = || {
        vec![convbin::sat_obs(
            System::Gps,
            1,
            vec![pseudorange_only(Code::L1C, 1.0)],
        )]
    };
    let base = time([2008.0, 5.0, 26.0, 5.0, 59.0, 24.0]);
    for (fraction, text) in [
        (0.99999996, "2008 05 26 05 59 25.0000000"),
        (0.99999994, "2008 05 26 05 59 24.9999999"),
    ] {
        let e = ObsEpoch {
            time: base + fraction,
            satellites: one(),
            code_selection: None,
        };
        let line = epoch_text(&h, &e).lines().next().unwrap().to_string();
        assert_eq!(line, format!("> {text}  0  1{}", " ".repeat(21)));
    }
}

/// By hand from `sat2code`, `src/rinex.c:192-198`: SBAS 120 is `S20` (line 195), QZSS 193
/// is `J01` (line 196).
#[test]
fn record_ids_of_sbas_and_qzss() {
    let mut h = header(
        304,
        types3(&[(System::Sbas, &["C1C"]), (System::Qzss, &["C1C"])]),
    );
    h.systems = vec![System::Sbas, System::Qzss];
    let e = epoch(
        FIRST,
        vec![
            convbin::sat_obs(System::Sbas, 120, vec![pseudorange_only(Code::L1C, 1.0)]),
            convbin::sat_obs(System::Qzss, 193, vec![pseudorange_only(Code::L1C, 1.0)]),
        ],
    );
    let text = epoch_text(&h, &e);
    let ids: Vec<&str> = text.lines().skip(1).map(|line| &line[..3]).collect();
    assert_eq!(ids, ["S20", "J01"]);
}
