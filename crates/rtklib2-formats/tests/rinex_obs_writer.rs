//! Tests of RINEX observation writer (`rtklib2_formats::rinex::write_obs`).
//!
//! Sources of expected values:
//! - the 8 stored C files of `convbin` (`testdata/reference/ubx_20080526_*.{obs,nav}`,
//!   section 19 of `testdata/reference/commands.txt`): tests `round_trip_c_files` and
//!   `run_date_of_c_files`;
//! - the format rules of the RTKLIB-EX writer (reference commit 62d4677), worked out by
//!   hand: each such test says "By hand". These tests check branches that the 4 stored
//!   files do not reach; they are no check against C output.
//!
//! Header values of round trip are written here from public files. Order of satellites of
//! each epoch comes from C text, through parsers of `tests/convbin/mod.rs` (reader of
//! library sorts them).

mod common;
mod convbin;

use convbin::{
    ALL_SYSTEMS, LABEL_AT, RUN_DATE_START, RUN_DATE_TEXT_WIDTH, assert_same_text, is_program_line,
    l80, stored, stored_text,
};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::obs::{ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::Error;
use rtklib2_formats::rinex::{
    ObsHeader, ObsTypes, ObservationType, ObservationTypeV2, RinexObs, read_obs, read_obs_file,
    run_date_text, write_obs_epoch, write_obs_header,
};

/// Stored C files of section 19 (obs and nav files).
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

// ---------------------------------------------------------------------------------
// Round trip on stored C files
// ---------------------------------------------------------------------------------

/// Satellite order of each epoch (as in C text) and types, from parsers of
/// `tests/convbin/mod.rs`.
struct CText {
    types: ObsTypes,
    order: Vec<Vec<Satellite>>,
}

/// File u2, version 2.11: `convbin::read_obs_211`.
fn c_text_211(name: &str) -> CText {
    let parsed = convbin::read_obs_211(&stored(name));
    let mut types = ObsTypes::new();
    types.set_version2(parsed.types.iter().map(|text| name2(text)).collect());
    let order = parsed.epochs.iter().map(|e| e.satellites.clone()).collect();
    CText { types, order }
}

/// Files of version 3.04 and 3.03: `convbin::parse_obs_304`. Parser takes only version
/// 3.04; text of u4 gets its version line changed in memory (same layout).
fn c_text_304(name: &str, version_text: &str) -> CText {
    let text = stored_text(name).replacen(version_text, "     3.04", 1);
    let parsed = convbin::parse_obs_304(&text).expect("parse stored C file");
    let mut types = ObsTypes::new();
    for (system, list) in &parsed.types {
        types.set(*system, list.iter().map(|text| type3(text)).collect());
    }
    let order = parsed.epochs.iter().map(|e| e.satellites.clone()).collect();
    CText { types, order }
}

/// Header values that C run put into file (section 19 of `commands.txt`, options of run).
fn c_header(version: u16, text: CText, epochs: &[ObsEpoch]) -> (ObsHeader, Vec<Vec<Satellite>>) {
    let first = epochs.first().expect("epochs").time;
    let last = epochs.last().expect("epochs").time;
    let mut header = ObsHeader::new(version, text.types, first, last);
    header.program = "CONVBIN EX 2.5.1".to_string();
    header.date = run_date_text(first);
    header.systems = ALL_SYSTEMS.to_vec();
    (header, text.order)
}

/// Epochs of file in order of C text.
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

/// Check against C: writer gives the 4 stored observation files of `convbin`, byte for
/// byte except columns 41 to 60 of `PGM / RUN BY / DATE` (the date when the file was
/// made). u1 is 3.04 with systems G and S, u2 is 2.11, u3 has header options of run
/// (`-hc -hm -hn -ht -ho -hr -ha -hp -hd`, `-ti 2`, `-x G05`, `-sortsats`), u4 is 3.03
/// without SBAS (`-y S`).
///
/// No platform effect. Values: `%14.3f` of the value (size below 1e9), `%14.4f`, `%9.2f`,
/// calendar fields of the floor of the time. The rounding threshold of the epoch time is
/// 0.5 / 10^7: RTKLIB-EX and the port (`powi`) give exact 1e7 for the power of 10, so
/// threshold has same bits. No platform math function on path.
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
    assert_eq!(read.unread_values, 0);
    let text = c_text_304(name, "     3.04");
    let (mut header, order) = c_header(304, text, &read.epochs);
    header.comments = comments.clone();
    header.approx_position = EcefPosition::from_raw(position);
    let epochs = ordered_epochs(&read.epochs, &order);
    assert_same_text(name, &write_all(&header, &epochs), &stored_text(name));

    // u2
    let name = "ubx_20080526_211.obs";
    let read = read_obs_file(stored(name)).expect("read u2");
    assert_eq!(read.unread_values, 0);
    let (mut header, order) = c_header(211, c_text_211(name), &read.epochs);
    header.comments = comments.clone();
    header.approx_position = EcefPosition::from_raw(position);
    let epochs = ordered_epochs(&read.epochs, &order);
    assert_same_text(name, &write_all(&header, &epochs), &stored_text(name));

    // u3
    let name = "ubx_20080526_u3.obs";
    let read = read_obs_file(stored(name)).expect("read u3");
    assert_eq!(read.unread_values, 0);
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
    header.approx_position = EcefPosition::from_raw([1000.0, 2000.0, 3000.0]);
    header.antenna_delta = [0.1, 0.2, 0.3];
    header.interval = Some(2.0);
    header.excluded = vec![convbin::satellite(System::Gps, 5)];
    let epochs = ordered_epochs(&read.epochs, &order);
    assert_same_text(name, &write_all(&header, &epochs), &stored_text(name));

    // u4
    let name = "ubx_20080526_u4.obs";
    let read = read_obs_file(stored(name)).expect("read u4");
    assert_eq!(read.unread_values, 0);
    let (mut header, order) = c_header(303, c_text_304(name, "     3.03"), &read.epochs);
    header.comments = comments;
    header.approx_position = EcefPosition::from_raw(position);
    header.systems = ALL_SYSTEMS
        .into_iter()
        .filter(|system| *system != System::Sbas)
        .collect();
    let epochs = ordered_epochs(&read.epochs, &order);
    assert_same_text(name, &write_all(&header, &epochs), &stored_text(name));
}

/// Check against C: date text of `PGM / RUN BY / DATE`. Six numbers of columns 41 to 59
/// of each of the 8 stored files build time; `run_date_text` of it gives text of file.
/// Seconds part of time is made non-zero first: C cuts it.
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
        let time = Time::from_calendar(CalendarFields::from_raw(calendar)).unwrap();
        assert_eq!(run_date_text(time), date, "{name}");
    }
}

// ---------------------------------------------------------------------------------
// Header lines. Expected text: by hand from the format rules of the RTKLIB-EX writer.
// ---------------------------------------------------------------------------------

/// Time of first observation of made-up headers.
const FIRST: [f64; 6] = [2008.0, 5.0, 26.0, 5.0, 59.0, 24.999];

/// Time of last observation of made-up headers.
const LAST: [f64; 6] = [2010.0, 12.0, 31.0, 23.0, 59.0, 59.5];

fn time(calendar: [f64; 6]) -> Time {
    Time::from_calendar(CalendarFields::from_raw(calendar)).unwrap()
}

fn pad(text: &str, width: usize) -> String {
    format!("{text:<width$}")
}

fn right(text: &str, width: usize) -> String {
    format!("{text:>width$}")
}

/// Type of version 3 from its text.
fn type3(text: &str) -> ObservationType {
    text.parse().expect("a type of version 3")
}

/// Name of version 2 from its text.
fn name2(text: &str) -> ObservationTypeV2 {
    text.parse().expect("a name of version 2")
}

/// List of types of version 3 from texts.
fn list3(list: &[&str]) -> Vec<ObservationType> {
    list.iter().map(|text| type3(text)).collect()
}

/// Types of version 3 from list of systems and their type texts.
fn types3(lists: &[(System, &[&str])]) -> ObsTypes {
    let mut types = ObsTypes::new();
    for (system, list) in lists {
        types.set(*system, list3(list));
    }
    types
}

fn types2(list: &[&str]) -> ObsTypes {
    let mut types = ObsTypes::new();
    types.set_version2(list.iter().map(|text| name2(text)).collect());
    types
}

/// Header with system GPS and made-up times.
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

/// Lines of header that carry label.
fn labelled(text: &str, label: &str) -> Vec<String> {
    text.lines()
        .filter(|line| {
            line.get(LABEL_AT..)
                .is_some_and(|rest| rest.trim_end() == label)
        })
        .map(str::to_string)
        .collect()
}

/// First line of header: version line.
fn first_line(header: &ObsHeader) -> String {
    header_text(header).lines().next().unwrap().to_string()
}

/// By hand from the RTKLIB-EX source (read): `%9.2f`, 11 blanks, `OBSERVATION DATA`,
/// system text of 20 chars, label. One system gives its own text, any other set gives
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

/// By hand from the RTKLIB-EX source (read): three texts cut to 20 chars, then label.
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

/// By hand from the RTKLIB-EX source (read): one line for each comment that is not
/// empty, cut to 60 chars, in order of list.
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

/// By hand from the RTKLIB-EX source (read): marker, observer and receiver lines. Marker
/// type line exists from version 3.00.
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

/// By hand from the RTKLIB-EX source (read): the IGS antenna type rule and the antenna
/// lines: antenna number of 20 chars, then type in IGS form of 20 chars (name up to 15
/// chars from column 1, radome up to 4 chars from column 17).
#[test]
fn antenna_type_in_igs_form() {
    let rows = [
        // Name 11 chars, 5 blanks, radome
        ("TRM41249.00     NONE", "TRM41249.00     NONE"),
        // Leading blanks skipped, 6 blanks to column 17
        ("  LEIAR25.R3      LEIT", "LEIAR25.R3      LEIT"),
        // 20 chars without blank: name cut at 15, rest skipped
        ("ABCDEFGHIJKLMNOPQRST", "ABCDEFGHIJKLMNO     "),
        // Radome of 10 chars: 4 are taken
        ("ANT   LONGRADOME", "ANT             LONG"),
        // Radome of 2 chars
        ("ANT AB", "ANT             AB  "),
        // No radome
        ("ANTENNA", "ANTENNA            "),
        // Empty and blank types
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

/// By hand from the RTKLIB-EX source (read): three `%14.4f` values and 18 blanks; value
/// whose absolute value is 1E8 or more, or NaN, is written as 0.
#[test]
fn position_and_delta_lines() {
    let mut h = header(304, ObsTypes::new());
    h.approx_position = EcefPosition::from_raw([1.5, -2.25, 99999999.0]);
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

/// By hand from the RTKLIB-EX source (read): line `WAVELENGTH FACT L1/2` and types:
/// count `%6d`, 9 types of `%6s` on line, continuation line of 6 blanks, blank fill to
/// column 60.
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
    // 9 types: one line (fill is empty).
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
    // No type: count 0 and 54 blanks.
    let h = header(211, ObsTypes::new());
    assert_eq!(
        labelled(&header_text(&h), "# / TYPES OF OBSERV"),
        vec![l80("     0", "# / TYPES OF OBSERV")]
    );
}

/// By hand from the RTKLIB-EX source (read): system letter, 2 blanks, count `%3d`, 13
/// types of `" %3s"` on line, 2 blanks and label; list of more than 13 types goes on
/// line that starts with 6 blanks.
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

/// By hand from the RTKLIB-EX source (read): lists come in C order of systems (GPS,
/// GLONASS, Galileo, QZSS, SBAS, BeiDou, NavIC), not in order of calls; system that is
/// not in header or that has no type is left out.
#[test]
fn version_3_type_lists_follow_c_order() {
    let label = "SYS / # / OBS TYPES";
    let mut types = ObsTypes::new();
    types.set(System::BeiDou, list3(&["C2I"]));
    types.set(System::Galileo, list3(&["C1X", "L1X"]));
    types.set(System::Gps, list3(&["C1C"]));
    types.set(System::Glonass, list3(&["C1C"]));
    types.set(System::Qzss, Vec::new());
    types.set(System::Sbas, list3(&["C1C"]));
    let mut h = header(304, types);
    // GLONASS and SBAS are not in header.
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

/// By hand from the RTKLIB-EX source (read): BeiDou types with `2` as second char are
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

/// By hand from the RTKLIB-EX source (read): line `INTERVAL` (`%10.3f`, 50 blanks) only
/// when interval is above 0.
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

/// By hand from the RTKLIB-EX source (read): first observation line: 2 blanks, year of
/// 4 digits, then month, day, hour and minute of 2 digits each (every one after 4
/// blanks), 3 blanks, seconds (10 chars with 7 decimals, zero filled), 5 blanks, system
/// text (`GPS`) padded to 12 chars and left aligned. The calendar conversion of this
/// line has no carry and no rounding to next second (unlike the one of epoch line): C
/// prints second 59.99999996 as `60.0000000` and keeps minute. Here it goes to the next
/// minute (KD-TX1 of `rtklib2_core::time`). Expected value of that case: by hand, a
/// second is below 60; no C result.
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
            "  2011    01    01    00    00   00.0000000     GPS",
            "TIME OF LAST OBS"
        )]
    );
}

/// By hand from the RTKLIB-EX source (read): its table of reference codes: line for each
/// `L` type; reference code of system gets no value, any other code gets `%8.5f` of
/// shift, which is 0 here. Lines exist from version 3.01. BeiDou types of 3.02 are named
/// `1x` after check.
#[test]
fn phase_shift_lines() {
    let label = "SYS / PHASE SHIFT";
    let mut types = ObsTypes::new();
    types.set(System::Gps, list3(&["C1C", "L1C", "L2W", "L5X"]));
    types.set(System::Galileo, list3(&["L1B", "L1X"]));
    types.set(System::BeiDou, list3(&["L2I", "L2X", "L7I"]));
    let systems = vec![System::Gps, System::Galileo, System::BeiDou];
    let mut h = header(301, types);
    h.systems = systems;
    let expected = vec![
        l80("G L1C", label),
        l80("G L2W  0.00000", label),
        l80("G L5X  0.00000", label),
        l80("E L1B", label),
        l80("E L1X  0.00000", label),
        l80("C L2I", label),
        l80("C L2X  0.00000", label),
        l80("C L7I", label),
    ];
    assert_eq!(labelled(&header_text(&h), label), expected);
    // Version 3.02: B2 is named B1 in printed type, reference test is on `2I`.
    h.version = 302;
    let expected302 = vec![
        l80("G L1C", label),
        l80("G L2W  0.00000", label),
        l80("G L5X  0.00000", label),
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

/// By hand from the RTKLIB-EX source (read): `%3d` of count, then ` R%02d %2d` for each
/// slot, 8 on line, fill of 7 blanks for each missing slot, one blank and label; slots
/// in order of slot number; none when system GLONASS is not in header. Lines exist from
/// version 3.02.
#[test]
fn glonass_slot_lines() {
    let label = "GLONASS SLOT / FRQ #";
    let mut h = header(302, ObsTypes::new());
    // GLONASS not in header: count 0.
    h.glonass_slots = vec![(3, -4)];
    assert_eq!(labelled(&header_text(&h), label), vec![l80("  0", label)]);
    h.systems = vec![System::Glonass];
    h.glonass_slots = vec![(3, -4), (1, 5)];
    assert_eq!(
        labelled(&header_text(&h), label),
        vec![l80("  2 R01  5 R03 -4", label)]
    );
    // 9 slots: two lines, second starts with 3 blanks.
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

/// By hand from the RTKLIB-EX source (read): with GLONASS four pairs of code and
/// `%8.3f`, then 8 blanks; without GLONASS 60 blanks. From version 3.02.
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

/// By hand from the RTKLIB-EX source (read): whole made-up header with no value set,
/// version 3.04, lines in C order. Also a header built with `ObsHeader::new` and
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

/// Version rules: 2.10 to 2.12 and 3.00 to 3.05 are written; version 4.00 and others
/// give `UnsupportedVersion` and nothing is written. This is known difference KD-O2 of
/// `rtklib2_formats::rinex::write_obs` for the versions outside the two ranges:
/// RTKLIB-EX writes any version number. Expected values follow the rule of rtklib2.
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

/// Lists of types that do not fit version give `Error::ObsTypes` and nothing is written
/// (KD-O3 of `rtklib2_formats::rinex::write_obs`).
#[test]
fn obs_types_that_do_not_fit() {
    let mut cases = vec![
        header(211, types3(&[(System::Gps, &["C1C"])])),
        header(304, types2(&["C1"])),
        header(211, types2(&["CA"])),
        header(210, types2(&["LD"])),
    ];
    // List of version 3 for system that header does not write is also checked.
    cases.push(header(211, types3(&[(System::Glonass, &["C1C"])])));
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

// Epoch records. Expected text: by hand from the epoch record rules of the RTKLIB-EX
// writer.

/// Width of one observation field: `%14.3f`, LLI digit, strength digit.
const FIELD_TEXT_WIDTH: usize = 16;

/// Signal with four values.
fn signal(code: Code, values: [f64; 4], lli: u8) -> SignalObs {
    SignalObs {
        source_slot: None,
        code,
        pseudorange: Some(values[0]),
        phase: Some(values[1]),
        doppler: Some(values[2]),
        snr: Some(values[3]),
        lli,
        ..SignalObs::new(code)
    }
}

/// Signal with pseudorange only.
fn pseudorange_only(code: Code, value: f64) -> SignalObs {
    SignalObs {
        source_slot: None,
        code,
        pseudorange: Some(value),
        phase: None,
        doppler: None,
        snr: None,
        lli: 0,
        ..SignalObs::new(code)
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

/// Text of one field: `%14.3f` of value, LLI digit, blank.
fn field(value: &str, lli: &str) -> String {
    format!("{}{}", right(value, 14), pad(lli, 2))
}

fn blank_field() -> String {
    " ".repeat(FIELD_TEXT_WIDTH)
}

/// Epoch line of version 3 with first time of made-up header and `count` satellites.
/// Format: `>`, time fields with one blank between them, 2 blanks, flag `%d`, count
/// `%3d` and a field of 21 chars.
fn epoch_line_3(count: usize) -> String {
    format!(
        "> 2008 05 26 05 59 24.9990000  0{count:3}{}\n",
        " ".repeat(21)
    )
}

const GPS_TYPES: [&str; 4] = ["C1C", "L1C", "D1C", "S1C"];

/// Values of first record: pseudorange, phase, doppler, strength.
const VALUES: [f64; 4] = [21234567.891, 111598765.4321, -1234.5, 45.0];

/// Version 3 record: satellite id of 3 chars and four fields. By hand from `%14.3f` of
/// each value; pseudorange, doppler and strength have blank LLI (RTKLIB-EX gives them no
/// LLI).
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

/// By hand from the RTKLIB-EX source (read): LLI digit is the low 3 bits of the LLI,
/// blank for 0; bits 0x40 and 0x80 are not printed. Only phase field has digit (other
/// fields get no LLI).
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

/// Value of 0 is 14 blanks; a nonzero value that fits F14.3 is written as it is, also
/// from 1e9 to 9999999999.999, and a negative one keeps its sign; a phase below -1e9 is
/// written as its remainder by 1e9 with bit 0 of the LLI set. Blank phase keeps its LLI
/// digit (RTKLIB-EX tests only the LLI there). Source: RINEX 2.11 Table A2, RINEX 3.05
/// section 6.7 (F14.3, 14 columns; clip by 10**9, bit 0 of LLI); texts by hand.
#[test]
fn value_forms_of_a_field() {
    let types = ["L1C"];
    let h = header(304, types3(&[(System::Gps, &types)]));
    let phase = |value: Option<f64>, lli: u8| SignalObs {
        source_slot: None,
        code: Code::L1C,
        pseudorange: None,
        phase: value,
        doppler: None,
        snr: None,
        lli,
        ..SignalObs::new(Code::L1C)
    };
    let rows: [(Option<f64>, u8, String); 7] = [
        (Some(1234567890.123), 0, field("1234567890.123", "")),
        (Some(1e9), 0, field("1000000000.000", "")),
        (Some(-1234567890.5), 0, field("765432109.500", "1")),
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

/// Text of the record of one satellite that has the pseudorange or the phase `value`
/// (the other kind is missing), written with types `C1C` and `L1C`.
fn record_of_value(phase: bool, value: f64, lli: u8) -> String {
    let h = header(304, types3(&[(System::Gps, &["C1C", "L1C"])]));
    let signal = SignalObs {
        source_slot: None,
        code: Code::L1C,
        pseudorange: (!phase).then_some(value),
        phase: phase.then_some(value),
        doppler: None,
        snr: None,
        lli,
        ..SignalObs::new(Code::L1C)
    };
    let e = epoch(FIRST, vec![convbin::sat_obs(System::Gps, 1, vec![signal])]);
    let text = epoch_text(&h, &e);
    text.lines().nth(1).expect("record line").to_string()
}

/// Values that do not fit F14.3 (below -1e9 or from 1e10): a phase is written as its
/// remainder by 1e9 from 0.001 to 1000000000.000 with bit 0 of the LLI digit set; a
/// pseudorange is missing. A value that fits, or one unit past a bound, has no mark.
/// Source: RINEX 2.11 Table A2, RINEX 3.04 Table A3, RINEX 3.05 section 6.7 and 6.7.1
/// (F14.3; overflow clipped by 10**9, bit 0 of LLI, phase only); texts by hand.
#[test]
fn values_past_the_field_follow_the_standard() {
    // (value, LLI given, text of the phase field, digit)
    let phase_rows: [(f64, u8, &str, &str); 17] = [
        (2000000000.0003, 0, "2000000000.000", ""),
        (9999999999.999, 0, "9999999999.999", ""),
        (9999999999.9996, 0, "9999999999.999", ""),
        (1e10, 0, "1000000000.000", "1"),
        (12345678901.25, 0, "345678901.250", "1"),
        (30000000000.0002, 0, "1000000000.000", "1"),
        (-1e9, 0, "-999999999.999", ""),
        (-1000000000.0004, 0, "1000000000.000", "1"),
        (-2e9, 0, "1000000000.000", "1"),
        (12345678901.25, 2, "345678901.250", "3"),
        (123456789.123, 0, "123456789.123", ""),
        (-999999999.9994, 0, "-999999999.999", ""),
        (999999999.9996, 0, "1000000000.000", ""),
        (-0.0004, 0, "-0.000", ""),
        (f64::NAN, 1, "NaN", "1"),
        (f64::INFINITY, 0, "NaN", ""),
        (f64::NEG_INFINITY, 4, "NaN", "4"),
    ];
    for (value, lli, text, digit) in phase_rows {
        let expected = format!("G01{}{}", blank_field(), field(text, digit));
        assert_eq!(
            record_of_value(true, value, lli),
            expected,
            "phase {value:?} LLI {lli}"
        );
    }
    let code_rows: [(f64, Option<&str>); 6] = [
        (1234567890.123, Some("1234567890.123")),
        (12345678901.25, None),
        (-1234567890.5, None),
        (1e10, None),
        (-1e9, Some("-999999999.999")),
        (f64::NEG_INFINITY, Some("NaN")),
    ];
    for (value, text) in code_rows {
        let first = text.map_or_else(blank_field, |text| field(text, ""));
        let expected = format!("G01{first}{}", blank_field());
        assert_eq!(record_of_value(false, value, 0), expected, "code {value:?}");
    }
}

/// For `s * 10^k * (1 + u)` with k from 8 to 11, a sign s and u from a small set: the
/// phase text has 14 columns and is never `0.000` or `-0.000` from 1e9 in size; the
/// read value equals the input minus a whole number of 1e9 within 0.0011 (no number
/// when the value fits); bit 0 of the LLI is set exactly below -1e9 or from 1e10.
/// Source: RINEX 2.11 Table A2, RINEX 3.05 section 6.7 (F14.3, clip by 10**9, bit 0 of
/// LLI); the read-back is the property.
#[test]
fn values_past_the_field_keep_their_residue() {
    let h = header(304, types3(&[(System::Gps, &["L1C"])]));
    for k in 8..=11 {
        let scale = 10f64.powi(k);
        for sign in [-1.0, 1.0] {
            for u in [-1e-12, 0.0, 1e-12, 3e-4 / scale] {
                let value = sign * scale * (1.0 + u);
                let signal = SignalObs {
                    source_slot: None,
                    code: Code::L1C,
                    pseudorange: None,
                    phase: Some(value),
                    doppler: None,
                    snr: None,
                    lli: 0,
                    ..SignalObs::new(Code::L1C)
                };
                let e = epoch(FIRST, vec![convbin::sat_obs(System::Gps, 1, vec![signal])]);
                let record = epoch_text(&h, &e).lines().nth(1).unwrap().to_string();
                let text = &record[3..17];
                assert_eq!(record.len(), 3 + FIELD_TEXT_WIDTH, "{value:?}");
                if value.abs() >= 1e9 {
                    assert!(
                        text.trim() != "0.000" && text.trim() != "-0.000",
                        "{value:?}: {text}"
                    );
                }
                let read = write_then_read(&h, &e);
                let read = &read.epochs[0].satellites[0].signals[0];
                let phase = read.phase.expect("phase is not missing");
                let whole = ((value - phase) / 1e9).round();
                assert!(
                    (value - whole * 1e9 - phase).abs() < 0.0011,
                    "{value:?}: read {phase:?}"
                );
                let marked = !(-1e9..1e10).contains(&value);
                assert_eq!(read.lli & 1 == 1, marked, "{value:?}");
                if !marked {
                    assert_eq!(whole, 0.0, "{value:?}");
                }
            }
        }
    }
}

/// A phase of 12345678901.25 with LLI 0 is read back as 345678901.25 with LLI 1, and
/// one of 1234567890.123 whole with LLI 0; the other values are as written. Versions
/// 3.04 and 2.11. Source: RINEX 2.11 Table A2, RINEX 3.05 section 6.7 (clip by 10**9,
/// bit 0 of LLI); the read-back is the property. The values are made up.
#[test]
fn phase_past_the_field_is_read_back_with_the_mark() {
    let cases: [(u16, [&str; 4]); 2] = [
        (304, ["C1C", "L1C", "D1C", "S1C"]),
        (211, ["C1", "L1", "D1", "S1"]),
    ];
    for (version, names) in cases {
        let types = if version == 304 {
            types3(&[(System::Gps, &names)])
        } else {
            types2(&names)
        };
        let h = header(version, types);
        for (phase, expected, lli) in [
            (12345678901.25, 345678901.25, 1),
            (1234567890.123, 1234567890.123, 0),
        ] {
            let e = epoch(
                FIRST,
                vec![convbin::sat_obs(
                    System::Gps,
                    3,
                    vec![signal(
                        Code::L1C,
                        [21000000.123, phase, -1234.567, 45.25],
                        0,
                    )],
                )],
            );
            let read = write_then_read(&h, &e);
            let signal = &read.epochs[0].satellites[0].signals[0];
            assert!(
                (signal.phase.unwrap() - expected).abs() < 1e-6,
                "{version}: phase {:?}",
                signal.phase
            );
            assert_eq!(signal.lli, lli, "{version} {phase}");
            assert_eq!(signal.pseudorange, Some(21000000.123), "{version}");
            assert_eq!(signal.doppler, Some(-1234.567), "{version}");
            assert_eq!(signal.snr, Some(45.25), "{version}");
        }
    }
}

/// By hand from the RTKLIB-EX source (read): written satellites keep order of epoch;
/// excluded satellite, satellite of system that is not in header, satellite with no
/// signal of listed type and satellite of system with no type list are left out, and
/// count of epoch line is number written.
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

/// By hand from the RTKLIB-EX source (read): epoch with no written satellite writes
/// nothing.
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

/// By hand from the RTKLIB-EX source (read): at most 96 satellites (the limit of
/// RTKLIB-EX for observations of one epoch). 97 satellites that would all be written: 32
/// GPS, 27 GLONASS, 36 Galileo, 2 BeiDou; last (C02) is left out and count is 96.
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

/// By hand from the RTKLIB-EX source (read): the code index: masked code is not used.
/// Version 3: mask of system. Satellite whose only signal is masked is not written.
/// Version 2: filter uses GPS mask and GPS type list for every system; field uses mask
/// of satellite's system.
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
    // Version 2: GLONASS mask is used for field only.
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
    // Version 2: GPS mask drops satellite of another system too.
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

/// By hand from the RTKLIB-EX source (read): version 2 branch of the code index, with
/// order of its tests. Each row: version, type, system, code and whether signal fills
/// type. Row where rule on frequency digit alone would give other answer is marked.
#[test]
fn version_2_type_matching() {
    use System::{BeiDou, Galileo, Glonass, Gps, Qzss, Sbas};
    // (version, type, system, code, found)
    let rows = [
        (211, "C1", Gps, Code::L1C, true),
        (211, "C1", Gps, Code::L1W, false), // digit alone: true
        (211, "C1", Sbas, Code::L1C, true),
        // The system is not in the list of the `C1` rule, so the frequency digit rule
        // applies.
        (211, "C1", Galileo, Code::L1X, true),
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
        // RINEX 2.12 letters; a header before 2.12 refuses them
        (212, "LA", Gps, Code::L1C, true),
        (212, "LB", Gps, Code::L1L, true),
        (212, "LB", Gps, Code::L1C, false),
        (212, "LC", Gps, Code::L2L, true),
        (212, "LC", Gps, Code::L2W, false),
        (212, "LD", Glonass, Code::L2C, true),
        (212, "LD", Gps, Code::L2C, false),
        // BeiDou B1 is `2` in version 2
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

/// By hand from the RTKLIB-EX source (read): in version 3 code text must equal type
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

/// By hand from the RTKLIB-EX source (read): first signal in list that fits type is one
/// that is written (C slot order), also when later one fits too.
#[test]
fn first_matching_signal_wins() {
    let h = header(211, types2(&["L1"]));
    let first = SignalObs {
        source_slot: None,
        code: Code::L1W,
        pseudorange: None,
        phase: Some(100.0),
        doppler: None,
        snr: None,
        lli: 0,
        ..SignalObs::new(Code::L1W)
    };
    let second = SignalObs {
        source_slot: None,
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

/// Version 2 epoch: 13 satellites need two satellite lines (12 on first, continuation of
/// 32 blanks), 6 types need two field lines (5 on first). By hand from the RTKLIB-EX
/// source (read). Signals have `L1C` codes; type `C1` and `L1` find signal, `C2` and
/// `L2` find none.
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

/// By hand from the RTKLIB-EX source (read): year of version 2 line is the year modulo
/// 100.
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

/// By hand from the RTKLIB-EX source (read): time is rounded to 7 decimals, and fraction
/// less than 0.5e-7 below 1 rounds to next second. 0.99999996 rounds up (4e-8 < 5e-8),
/// 0.99999994 does not (6e-8) and prints 7 decimals.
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

/// Epoch second that prints as 60 goes to next minute (KD-TX1 of `rtklib2_core::time`).
/// Fraction 0.99999995 at second 59: the calendar conversion of RTKLIB-EX does not carry
/// (1 minus the fraction is not below 0.5e-7 in `f64`) and C prints `60.0000000`.
/// Expected values: by hand, a second is below 60; no C result. 0.99999994 keeps the
/// text of C.
#[test]
fn epoch_second_that_prints_as_60_goes_to_the_next_minute() {
    let h3 = header(304, types3(&[(System::Gps, &["C1C"])]));
    let h2 = header(211, types2(&["C1"]));
    let base = time([2010.0, 12.0, 31.0, 23.0, 59.0, 59.0]);
    let blanks = " ".repeat(21);
    for (fraction, text3, text2) in [
        (
            0.99999995,
            "2011 01 01 00 00 00.0000000",
            "11 01 01 00 00 00.0000000",
        ),
        (
            0.99999994,
            "2010 12 31 23 59 59.9999999",
            "10 12 31 23 59 59.9999999",
        ),
    ] {
        let e = ObsEpoch {
            time: base + fraction,
            satellites: vec![convbin::sat_obs(
                System::Gps,
                1,
                vec![pseudorange_only(Code::L1C, 1.0)],
            )],
            code_selection: None,
        };
        let line = epoch_text(&h3, &e).lines().next().unwrap().to_string();
        assert_eq!(line, format!("> {text3}  0  1{blanks}"));
        let line = epoch_text(&h2, &e).lines().next().unwrap().to_string();
        assert_eq!(line, format!(" {text2}  0  1G01"));
    }
}

/// By hand from the RTKLIB-EX source (read): SBAS 120 is `S20`, QZSS 193 is `J01`.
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

// ---------------------------------------------------------------------------------
// Write then read. Source: made-up data with a known answer and the property that the
// reader gives back what the writer got. The type of each field is mapped by hand from
// the RTKLIB-EX source (read): the code index of the writer and the code conversion of
// the reader. The C files that `round_trip_c_files` writes again hold only the types
// `C1 L1 D1 S1` and `?1C`.
// ---------------------------------------------------------------------------------

/// Writes header and epoch, then reads the text.
fn write_then_read(header: &ObsHeader, epoch: &ObsEpoch) -> RinexObs {
    let mut text = header_text(header);
    text.push_str(&epoch_text(header, epoch));
    read_obs(text.as_bytes()).expect("read what the writer wrote")
}

/// The read signals of each satellite equal the input signals, both sorted by code, and
/// the epoch has the time of the input.
fn assert_read_equals_input(read: &RinexObs, input: &ObsEpoch) {
    assert_eq!(read.epochs.len(), 1);
    assert_eq!(read.unread_values, 0);
    assert!((read.epochs[0].time - input.time).abs() < 1e-6);
    let sorted = |satellites: &[SatObs]| {
        let mut satellites = satellites.to_vec();
        satellites.sort_by_key(|sat| sat.satellite);
        for sat in &mut satellites {
            sat.signals.sort_by_key(|signal| signal.code);
        }
        satellites
    };
    assert_eq!(
        sorted(&read.epochs[0].satellites),
        sorted(&input.satellites)
    );
}

/// Signal with a pseudorange and a phase.
fn signal_pr_cp(code: Code, pseudorange: f64, phase: f64) -> SignalObs {
    SignalObs {
        source_slot: None,
        phase: Some(phase),
        ..pseudorange_only(code, pseudorange)
    }
}

/// A type text that is no type gives `Error::ObservationType` with the text, so no list
/// with a `Z1C` next to a `C1C` can be built; a header with `C1C` alone writes its value
/// and the reader finds it. Known difference KD-O3 of `rtklib2_formats::rinex::write_obs`
/// for the refused texts: RTKLIB-EX writes any text as a type. Expected values follow the
/// rule of rtklib2.
#[test]
fn z1c_next_to_c1c_is_refused() {
    let list: Result<Vec<ObservationType>, Error> =
        ["Z1C", "C1C"].iter().map(|text| text.parse()).collect();
    assert!(matches!(list, Err(Error::ObservationType { text }) if text == "Z1C"));
    let name = "Z1".parse::<ObservationTypeV2>();
    assert!(matches!(name, Err(Error::ObservationType { text }) if text == "Z1"));
    let h = header(304, types3(&[(System::Gps, &["C1C"])]));
    let e = epoch(
        FIRST,
        vec![convbin::sat_obs(
            System::Gps,
            1,
            vec![pseudorange_only(Code::L1C, 21234567.891)],
        )],
    );
    let read = write_then_read(&h, &e);
    assert_eq!(
        read.epochs[0].satellites[0].signals[0].pseudorange,
        Some(21234567.891)
    );
}

/// Version 3.04 and 3.02 (BeiDou band 2 is printed as 1): the reader gives back every
/// kind of every signal.
#[test]
fn write_then_read_version_3_gives_every_kind() {
    let mut h = header(
        304,
        types3(&[
            (
                System::Gps,
                &["C1C", "L1C", "D1C", "S1C", "C2W", "L2W", "D2W", "S2W"],
            ),
            (System::Galileo, &["C1X", "L1X", "D1X", "S1X", "C7Q", "L7Q"]),
            (System::BeiDou, &["C2I", "L2I", "D2I", "S2I"]),
        ]),
    );
    h.systems = vec![System::Gps, System::Galileo, System::BeiDou];
    let e = epoch(
        FIRST,
        vec![
            convbin::sat_obs(
                System::Gps,
                3,
                vec![
                    signal(Code::L1C, [21000003.125, 110000003.25, -1234.5, 45.75], 1),
                    signal(Code::L2W, [21000004.375, 85000004.5, -962.25, 38.5], 0),
                ],
            ),
            convbin::sat_obs(
                System::Galileo,
                11,
                vec![
                    signal(Code::L1X, [23000011.5, 120000011.125, 2345.625, 47.25], 0),
                    signal_pr_cp(Code::L7Q, 23000012.75, 91000012.375),
                ],
            ),
            convbin::sat_obs(
                System::BeiDou,
                12,
                vec![signal(
                    Code::L2I,
                    [24000012.875, 125000012.625, 345.5, 41.0],
                    0,
                )],
            ),
        ],
    );
    assert_read_equals_input(&write_then_read(&h, &e), &e);
    // Version 3.02: the header names the BeiDou types `1x`, the reader reads band 1 of
    // that version as band 2.
    let mut h = header(
        302,
        types3(&[
            (System::Gps, &["C1C", "L1C"]),
            (System::BeiDou, &["C2I", "L2I", "D2I", "S2I"]),
        ]),
    );
    h.systems = vec![System::Gps, System::BeiDou];
    let e = epoch(
        FIRST,
        vec![
            convbin::sat_obs(
                System::Gps,
                1,
                vec![signal_pr_cp(Code::L1C, 20000001.5, 105000001.25)],
            ),
            convbin::sat_obs(
                System::BeiDou,
                12,
                vec![signal(
                    Code::L2I,
                    [24000012.875, 125000012.625, 345.5, 41.0],
                    0,
                )],
            ),
        ],
    );
    let text = header_text(&h);
    assert!(
        labelled(&text, "SYS / # / OBS TYPES")
            .contains(&l80("C    4 C1I L1I D1I S1I", "SYS / # / OBS TYPES"))
    );
    assert_read_equals_input(&write_then_read(&h, &e), &e);
}

/// Version 2.11 and 2.12 (names `CA`, `LB`, `D` of GLONASS, `P1`): the reader gives
/// back every kind of every signal. The type mapping is by hand from the RTKLIB-EX
/// source (read): 2.11: `C1` is 1C, `P1` is 1W, `P2` is 2W, the other names take the
/// first signal of their band. 2.12: `A` is 1C, `B` is 1X, `C` is 2X and `D` is 2C of
/// GLONASS; the writer also fills `B` with 1S or 1L and `C` with 2S or 2L.
#[test]
fn write_then_read_version_2_gives_every_kind() {
    let h = header(
        211,
        types2(&["C1", "P1", "L1", "D1", "S1", "P2", "L2", "D2", "S2"]),
    );
    let e = epoch(
        FIRST,
        vec![convbin::sat_obs(
            System::Gps,
            3,
            vec![
                signal(Code::L1C, [21000003.125, 110000003.25, -1234.5, 45.75], 1),
                pseudorange_only(Code::L1W, 21000004.375),
                signal(Code::L2W, [21000005.5, 85000005.125, -962.25, 38.5], 0),
            ],
        )],
    );
    assert_read_equals_input(&write_then_read(&h, &e), &e);
    let mut h = header(
        212,
        types2(&[
            "CA", "LA", "DA", "SA", "P1", "CB", "LB", "CC", "LC", "P2", "L2", "CD", "LD",
        ]),
    );
    h.systems = vec![System::Gps, System::Glonass];
    let e = epoch(
        FIRST,
        vec![
            convbin::sat_obs(
                System::Gps,
                3,
                vec![
                    signal(Code::L1C, [21000003.125, 110000003.25, -1234.5, 45.75], 1),
                    signal_pr_cp(Code::L1X, 21000004.375, 110000004.5),
                    pseudorange_only(Code::L1W, 21000005.625),
                    signal_pr_cp(Code::L2W, 21000006.75, 85000006.875),
                    signal_pr_cp(Code::L2X, 21000007.125, 85000007.375),
                ],
            ),
            convbin::sat_obs(
                System::Glonass,
                5,
                vec![
                    signal(Code::L1C, [19000005.25, 100000005.5, 1500.75, 42.5], 0),
                    pseudorange_only(Code::L1P, 19000006.5),
                    signal_pr_cp(Code::L2P, 19000007.75, 78000007.125),
                    signal_pr_cp(Code::L2C, 19000008.875, 78000008.25),
                ],
            ),
        ],
    );
    assert_read_equals_input(&write_then_read(&h, &e), &e);
}

/// A carrier phase that lies 0.0006 below the most negative F14.3 value is written as
/// that value (14 columns), so the flag digit and every later field stay in place. The
/// reader gives back the phase within 1e-6 of -999999999.999, the flag 1 and the other
/// values as written. Source: RINEX 3.05 section 6.7 and Table A3, RINEX 2.11 Table A2
/// (F14.3, 14 columns); the read-back is the property.
#[test]
fn phase_below_field_edge_is_clipped_and_later_fields_stay() {
    let cases: [(u16, [&str; 4], usize); 2] = [
        (304, ["C1C", "L1C", "D1C", "S1C"], 3 + FIELD_TEXT_WIDTH),
        (211, ["C1", "L1", "D1", "S1"], FIELD_TEXT_WIDTH),
    ];
    for (version, names, phase_at) in cases {
        let types = if version == 304 {
            types3(&[(System::Gps, &names)])
        } else {
            types2(&names)
        };
        let h = header(version, types);
        let e = epoch(
            FIRST,
            vec![convbin::sat_obs(
                System::Gps,
                3,
                vec![signal(
                    Code::L1C,
                    [21000000.123, -999999999.9996, -1234.567, 45.25],
                    1,
                )],
            )],
        );
        let text = epoch_text(&h, &e);
        let line = text
            .lines()
            .find(|line| line.contains("-999999999.999"))
            .expect("a line with the phase");
        assert_eq!(
            &line[phase_at..phase_at + 14],
            "-999999999.999",
            "{version}"
        );
        let read = write_then_read(&h, &e);
        let signal = &read.epochs[0].satellites[0].signals[0];
        assert!(
            (signal.phase.unwrap() + 999_999_999.999).abs() < 1e-6,
            "{version}: phase {:?}",
            signal.phase
        );
        assert_eq!(signal.lli, 1, "{version}");
        assert_eq!(signal.pseudorange, Some(21000000.123), "{version}");
        assert_eq!(signal.doppler, Some(-1234.567), "{version}");
        assert_eq!(signal.snr, Some(45.25), "{version}");
    }
}
