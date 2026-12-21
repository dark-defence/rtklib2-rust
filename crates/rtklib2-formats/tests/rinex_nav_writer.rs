//! Tests of RINEX navigation writer (`rtklib2_formats::rinex::write_nav`).
//!
//! Sources of expected values:
//! - the stored C navigation files of runs u1 to u4 and the SBAS navigation file of run
//!   u6 (`testdata/reference/ubx_20080526_304.nav`, `_211.nav`, `_u3.nav`, `_u4.nav`,
//!   `_211.hnav`; section 19 of `testdata/reference/commands.txt`): test
//!   `round_trip_c_files`;
//! - the C files of runs u10 and u11 of that section, where `convbin` reads a stored
//!   navigation file: test `sbas_records_read_from_rinex_equal_c`;
//! - the local C navigation files of runs 1, 2 and 6 of each local data set: ignored test
//!   `local_rinex_nav_writer_roundtrip`; it prints no value and no text, only ids;
//! - C format strings of `src/rinex.c` at reference commit 62d4677, worked out by hand:
//!   each such value says "By hand from <C lines>". These tests check branches that the
//!   stored files do not reach; they are no check against C output.
//! - RINEX 3.05 Table A10, pp. 73-74, footnote 3, and section 6.8, p. 43.
//! - RINEX 3.05, navigation data records (format `4X,4D19.12`) and navigation header line
//!   `IONOSPHERIC CORR` (format `4D12.4`).
//!
//! Header values of round trip are written here from the C header text. Records are
//! paired by key (satellite and time of clock, first 23 chars of line 1 for version 3, 22
//! for version 2), because the reader of the library sorts the records and C writes them
//! in its own order.
//!
//! Number text depends on `log10` and `pow` of the math library. On the host of the
//! stored output, in a release build, the written text equals the C text. Elsewhere each
//! number token is within one print step of `%0*.0f` (`src/rinex.c:2600`), and every
//! other byte is equal.

mod common;
mod convbin;
mod local_record;

use convbin::{
    ALL_SYSTEMS, END_LABEL, ION_ALPHA_LABEL, ION_BETA_LABEL, IonLine, LABEL_AT, NAV_DIGITS,
    assert_same_text, header_digits, ion_lines, l80, line_matches, stored, stored_text,
    without_run_date,
};
use local_record::{
    Checked, LOCAL_FOLDER_PREFIX, LocalSet, local_file, premise, rinex2_gnav_relative,
    rinex2_nav_relative, rinex3_nav_relative, rinex305_nav_relative, run_sets,
};
use rtklib2_core::atmos::Klobuchar;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris, GroupDelay, Navigation, SbasEphemeris};
use rtklib2_core::sat::System;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::Error;
use rtklib2_formats::rinex::{
    NavFileKind, NavHeader, NavIonosphere, read_nav, read_nav_file, write_ephemeris,
    write_glonass_ephemeris, write_nav_header, write_sbas_ephemeris,
};

/// Label of a comment line.
const COMMENT_LABEL: &str = "COMMENT";

/// Blanks that start a continuation line of a record (`sep` is 3 or 4 blanks;
/// `src/rinex.c:2805`, `2810`, `2959`, `2965`).
const CONTINUATION: &str = "   ";

/// Width of the key of a record in a version 3 file: `%-3s %04.0f` and 5 times ` %02.0f`
/// (`src/rinex.c:2803`).
const KEY_WIDTH_V3: usize = 23;

/// Width of the key of a record in a version 2 file: `%2d %02d` and 4 times ` %02.0f`,
/// then ` %04.1f` (`src/rinex.c:2808`, `2957`).
const KEY_WIDTH_V2: usize = 22;

/// First version of RINEX 3 as a number.
const FIRST_VERSION_3: f64 = 3.0;

/// Systems of run u4 (`-y S`: SBAS off).
const NO_SBAS_SYSTEMS: [System; 6] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
    System::Navic,
];

// ---------------------------------------------------------------------------------
// Round trip: split of C text and comparison
// ---------------------------------------------------------------------------------

/// A file split into header lines and records.
struct Parts {
    version: f64,
    header: Vec<String>,
    /// Records: lines of each, sorted by key.
    records: Vec<Vec<String>>,
}

/// Splits a file. The run date is blanked first (`without_run_date`).
fn split_file(text: &str) -> Result<Parts, String> {
    let mut lines = without_run_date(text);
    if lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let end = lines
        .iter()
        .position(|line| {
            line.get(LABEL_AT..)
                .is_some_and(|l| l.starts_with(END_LABEL))
        })
        .ok_or("no END OF HEADER")?;
    let version = lines
        .first()
        .and_then(|line| line.get(..9))
        .and_then(|text| text.trim().parse::<f64>().ok())
        .ok_or("no version")?;
    let mut records: Vec<Vec<String>> = Vec::new();
    for line in &lines[end + 1..] {
        if line.starts_with(CONTINUATION) {
            records
                .last_mut()
                .ok_or("continuation line first")?
                .push(line.clone());
        } else {
            records.push(vec![line.clone()]);
        }
    }
    let width = if version < FIRST_VERSION_3 {
        KEY_WIDTH_V2
    } else {
        KEY_WIDTH_V3
    };
    records.sort_by(|a, b| key(a, width).cmp(key(b, width)));
    Ok(Parts {
        version,
        header: lines[..=end].to_vec(),
        records,
    })
}

/// Key of a record: the first `width` chars of its first line.
fn key(record: &[String], width: usize) -> &str {
    record[0].get(..width).unwrap_or(&record[0])
}

/// Compares the written text with the C text. `Ok` gives the number of records compared.
/// The error is a rule id with a line number; `show` adds the two lines (public data
/// only).
///
/// - RN1: same number of records.
/// - RN2: each key once in each file.
/// - RN3: records in key order equal.
/// - RN4: header lines equal.
fn compare_files(written: &str, c_text: &str, show: bool) -> Result<usize, String> {
    let fail = |id: &str, number: usize, w: &str, c: &str| {
        if show {
            format!("{id} line {number}:\n  written: {w}\n  C:       {c}")
        } else {
            format!("{id} line {number}")
        }
    };
    let written = split_file(written)?;
    let c = split_file(c_text)?;
    if written.header.len() != c.header.len() {
        return Err(fail("RN4 header lines", 0, "", ""));
    }
    for (index, (w, p)) in written.header.iter().zip(&c.header).enumerate() {
        if !line_matches(w, p, header_digits(p)) {
            return Err(fail("RN4", index + 1, w, p));
        }
    }
    if written.records.len() != c.records.len() {
        return Err(if show {
            format!(
                "RN1 records {} against {}",
                written.records.len(),
                c.records.len()
            )
        } else {
            "RN1 number of records".to_string()
        });
    }
    let width = if c.version < FIRST_VERSION_3 {
        KEY_WIDTH_V2
    } else {
        KEY_WIDTH_V3
    };
    for pair in c.records.windows(2).chain(written.records.windows(2)) {
        if key(&pair[0], width) == key(&pair[1], width) {
            return Err(fail("RN2", 0, "", ""));
        }
    }
    for (index, (w, p)) in written.records.iter().zip(&c.records).enumerate() {
        if w.len() != p.len() {
            return Err(fail("RN3 lines of record", index + 1, "", ""));
        }
        for (w_line, p_line) in w.iter().zip(p) {
            if !line_matches(w_line, p_line, NAV_DIGITS) {
                return Err(fail("RN3", index + 1, w_line, p_line));
            }
        }
    }
    Ok(c.records.len())
}

/// Header values from the C header text: program, run by, date, comments. Version, kind
/// and systems come from the caller.
fn header_from_text(
    text: &str,
    version: u16,
    kind: NavFileKind,
    systems: &[System],
    ionosphere: NavIonosphere,
) -> NavHeader {
    let mut header = NavHeader::new(version, kind);
    let mut lines = text.lines();
    let program_line = lines.nth(1).unwrap_or_default();
    header.program = program_line[..20].trim_end().to_string();
    header.run_by = program_line[20..40].trim_end().to_string();
    header.date = program_line[40..60].trim_end().to_string();
    header.comments = text
        .lines()
        .filter(|line| {
            line.get(LABEL_AT..)
                .is_some_and(|l| l.starts_with(COMMENT_LABEL))
        })
        .map(|line| line[..LABEL_AT].trim_end().to_string())
        .collect();
    header.systems = systems.to_vec();
    header.ionosphere = ionosphere;
    header
}

/// Text of header, Kepler records, GLONASS records, then SBAS records, as a converter
/// writes one file.
fn write_all(header: &NavHeader, navigation: &Navigation) -> String {
    let mut out = String::new();
    assert!(write_nav_header(&mut out, header).expect("header"));
    for eph in navigation.ephemerides() {
        write_ephemeris(&mut out, header, eph).expect("record");
    }
    for eph in navigation.glonass_ephemerides() {
        write_glonass_ephemeris(&mut out, header, eph).expect("GLONASS record");
    }
    for eph in navigation.sbas_ephemerides() {
        write_sbas_ephemeris(&mut out, header, eph).expect("SBAS record");
    }
    out
}

/// Version number of a file from its first line, as the number of the header (3.04 is
/// 304).
fn version_of(text: &str) -> u16 {
    let version: f64 = text
        .get(..9)
        .and_then(|t| t.trim().parse().ok())
        .expect("version");
    (version * 100.0).round() as u16
}

/// Round trip of one stored file of the kind `Mixed`.
fn round_trip(name: &str, systems: &[System]) {
    round_trip_kind(name, NavFileKind::Mixed, systems);
}

/// Round trip of one stored file of the given kind.
fn round_trip_kind(name: &str, kind: NavFileKind, systems: &[System]) {
    let c_text = stored_text(name);
    let navigation = read_nav_file(stored(name)).expect("read the C file");
    let header = header_from_text(
        &c_text,
        version_of(&c_text),
        kind,
        systems,
        NavIonosphere::default(),
    );
    let written = write_all(&header, &navigation);
    // The header of public files has no number: equal text, run date blanked.
    let header_end = c_text.find(END_LABEL).expect("end of header") + END_LABEL.len();
    let written_end = written.find(END_LABEL).expect("end of header") + END_LABEL.len();
    assert_same_text(name, &written[..written_end], &c_text[..header_end]);
    match compare_files(&written, &c_text, true) {
        Ok(count) => assert!(count > 0, "{name}: no record"),
        Err(error) => panic!("{name}: {error}"),
    }
}

#[test]
fn round_trip_c_files() {
    // u1: 3.04; u2: 2.11; u3: 3.04 with a comment; u4: 3.03, SBAS off; u6: the 2.11 SBAS
    // file.
    round_trip("ubx_20080526_304.nav", &ALL_SYSTEMS);
    round_trip("ubx_20080526_211.nav", &ALL_SYSTEMS);
    round_trip("ubx_20080526_u3.nav", &ALL_SYSTEMS);
    round_trip("ubx_20080526_u4.nav", &NO_SBAS_SYSTEMS);
    round_trip_kind("ubx_20080526_211.hnav", NavFileKind::Sbas, &ALL_SYSTEMS);
}

/// Runs u10 and u11 (section 19 of `testdata/reference/commands.txt`): C
/// `convbin -r rinex` reads a stored navigation file with `readrnxnavb` and
/// `decode_seph` (`src/rinex.c:1367-1398`, `:1400-1480`) and writes its SBAS records.
/// This reader and the writer give the same files.
#[test]
fn sbas_records_read_from_rinex_equal_c() {
    // u10: the RINEX 3.04 file of u1 (records `S29`, `S37`) to the RINEX 2.11 SBAS file.
    let c_text = stored_text("ubx_20080526_u10.hnav");
    let navigation = read_nav_file(stored("ubx_20080526_304.nav")).expect("read the u1 file");
    let header = header_from_text(
        &c_text,
        version_of(&c_text),
        NavFileKind::Sbas,
        &ALL_SYSTEMS,
        NavIonosphere::default(),
    );
    let mut written = String::new();
    assert!(write_nav_header(&mut written, &header).expect("header"));
    for eph in navigation.sbas_ephemerides() {
        assert!(write_sbas_ephemeris(&mut written, &header, eph).expect("SBAS record"));
    }
    assert_eq!(compare_files(&written, &c_text, true), Ok(4));
    // u11: the RINEX 2.11 SBAS file of u6 (PRN 29 and 37) to a RINEX 3.04 file.
    let c_text = stored_text("ubx_20080526_u11.nav");
    let navigation = read_nav_file(stored("ubx_20080526_211.hnav")).expect("read the u6 file");
    let header = header_from_text(
        &c_text,
        version_of(&c_text),
        NavFileKind::Mixed,
        &ALL_SYSTEMS,
        NavIonosphere::default(),
    );
    assert_eq!(
        compare_files(&write_all(&header, &navigation), &c_text, true),
        Ok(4)
    );
}

// ---------------------------------------------------------------------------------
// Local round trip
// ---------------------------------------------------------------------------------

/// Klobuchar set from two ION lines (alpha line, beta line); `None` when a line is
/// missing.
fn klobuchar_of(lines: &[IonLine], tags: [&str; 2]) -> Option<Klobuchar> {
    let find = |tag: &str| {
        lines
            .iter()
            .find(|line| line.system == tag)
            .map(|line| line.values.iter().map(|v| v.value).collect::<Vec<_>>())
    };
    let alpha = find(tags[0])?;
    let beta = find(tags[1])?;
    Some(Klobuchar {
        alpha: alpha.try_into().ok()?,
        beta: beta.try_into().ok()?,
    })
}

/// Ionosphere values of the ION lines of a version 3 header.
fn ionosphere_of_lines(lines: &[IonLine]) -> NavIonosphere {
    let mut ionosphere = NavIonosphere::default();
    ionosphere.gps = klobuchar_of(lines, ["GPSA", "GPSB"]);
    ionosphere.qzss = klobuchar_of(lines, ["QZSA", "QZSB"]);
    ionosphere.beidou = klobuchar_of(lines, ["BDSA", "BDSB"]);
    ionosphere.navic = klobuchar_of(lines, ["IRNA", "IRNB"]);
    ionosphere.galileo = lines
        .iter()
        .find(|line| line.system == "GAL")
        .and_then(|line| {
            line.values
                .iter()
                .map(|v| v.value)
                .collect::<Vec<_>>()
                .try_into()
                .ok()
        });
    ionosphere
}

/// One local file: size as in the local record file, round trip. Gives the count of
/// records, or the rule id of the first failure.
fn local_round_trip(
    folder: &std::path::Path,
    record: &local_record::LocalRecord,
    relative: &str,
    kind: NavFileKind,
) -> Result<usize, String> {
    let path = local_file(folder, relative);
    let size = std::fs::metadata(&path).map_err(|_| "L0 file size")?.len();
    if size != record.file_size(&format!("{LOCAL_FOLDER_PREFIX}{relative}")) {
        return Err("L0 the size differs from the record".into());
    }
    let c_text = std::fs::read_to_string(&path).map_err(|_| "L0 read")?;
    let navigation = read_nav_file(&path).map_err(|_| "L1 the library does not read the file")?;
    let version = version_of(&c_text);
    let ionosphere = if version >= 300 {
        ion_lines(&c_text)
            .map(|lines| ionosphere_of_lines(&lines))
            .ok_or("L2 ION lines")?
    } else {
        let mut ionosphere = NavIonosphere::default();
        // Only the GPS file has ION lines (`outrnxgnavh` has no `out_iono`).
        if kind == NavFileKind::Mixed
            && let text = convbin::read_nav_211(&path)
            && text.ion_alpha_lines > 0
        {
            let values: Vec<f64> = text.ion.iter().map(|v| v.value).collect();
            ionosphere.gps = values.get(..8).and_then(|v| {
                Some(Klobuchar {
                    alpha: v[..4].try_into().ok()?,
                    beta: v[4..].try_into().ok()?,
                })
            });
        }
        ionosphere
    };
    let header = header_from_text(&c_text, version, kind, &ALL_SYSTEMS, ionosphere);
    let written = write_all(&header, &navigation);
    compare_files(&written, &c_text, false)
}

/// Local C navigation files of runs 1 (2.11 GPS and GLONASS), 2 (3.04) and 6 (3.05): the
/// written text equals the C text. A failing assert prints no value of a local file, only
/// ids and counts.
#[test]
#[ignore = "local data"]
fn local_rinex_nav_writer_roundtrip() {
    run_sets(
        &common::local_testdata_dir(),
        check_rinex_nav_writer_roundtrip,
    );
}

/// The check of `local_rinex_nav_writer_roundtrip` on one data set.
fn check_rinex_nav_writer_roundtrip(set: &LocalSet) -> Checked {
    let record = set.record();
    let name = set.name();
    let cases = [
        (rinex2_nav_relative(name), NavFileKind::Mixed),
        (rinex2_gnav_relative(name), NavFileKind::Glonass),
        (rinex3_nav_relative(name), NavFileKind::Mixed),
        (rinex305_nav_relative(name), NavFileKind::Mixed),
    ];
    let mut counts = Vec::new();
    for (index, (relative, kind)) in cases.into_iter().enumerate() {
        let result = local_round_trip(set.folder(), &record, &relative, kind);
        // The hook of `quiet_panics` prints the location only: print the case and the id
        // here. An id is a rule and a line number, never a value of a local file.
        if let Err(id) = &result {
            eprintln!("local case {index} set {name}: {id}");
        }
        assert!(result.is_ok(), "the round trip of a local file fails");
        counts.push(result.unwrap_or(0));
    }
    premise(
        counts.iter().all(|count| *count > 0),
        "a local file has no record",
    )
}

// ---------------------------------------------------------------------------------
// Tests worked out by hand from the C format strings
// ---------------------------------------------------------------------------------

// Text of one value (`" %s.%0*.0f%s%+03.0f"`, `src/rinex.c:2600`, 12 digits), each worked
// out from the value and the formula of `outnavf_n` (`src/rinex.c:2598`): `e` is
// `floor(log10(|v|)+1)` and the digits are `|v| / 10^(e-12)`.
//
// - 0 gives e = 0 and digits 0 (`src/rinex.c:2598`).
// - 0.5: e = floor(-0.301+1) = 0, digits 0.5e12 = 500000000000.
// - -1.5e-5: e = floor(-4.82+1) = -4, digits 1.5e-5 * 1e16 = 150000000000.
// - 58: e = floor(1.76+1) = 2, digits 58e10 = 580000000000.
// - -100: e = floor(2+1) = 3, digits 100e9 = 100000000000.
// - 2 and -1: e = 1, digits 2e11 and 1e11.
// - 0.25: e = floor(-0.602+1) = 0, digits 2.5e11.
// - 4: e = 1, digits 4e11. 108000: e = floor(5.03+1) = 6, digits 1.08e11.
// - 1481: e = 4, digits 1.481e11. 125: e = 3, digits 1.25e11. 107986: e = 6.
// - 0.02: e = floor(-1.70+1) = -1, digits 0.02e13 = 2e11.
// - IODC 314: e = floor(2.50+1) = 3, digits 314e9 = 314000000000.
// - health 0b11011 = 27: e = floor(1.43+1) = 2, digits 27e10 = 270000000000.
const ZERO: &str = "  .000000000000D+00";
const HALF: &str = "  .500000000000D+00";
const NEG_HALF: &str = " -.500000000000D+00";
const QUARTER: &str = "  .250000000000D+00";
const F1: &str = " -.150000000000D-04";
const FIFTY_EIGHT: &str = "  .580000000000D+02";
const IODC: &str = "  .314000000000D+03";
const HEALTH: &str = "  .270000000000D+02";
const NEG_HUNDRED: &str = " -.100000000000D+03";
const TWO: &str = "  .200000000000D+01";
const ONE: &str = "  .100000000000D+01";
const NEG_ONE: &str = " -.100000000000D+01";
const FOUR: &str = "  .400000000000D+01";
const TOES: &str = "  .108000000000D+06";
const WEEK_GPS: &str = "  .148100000000D+04";
const WEEK_BDT: &str = "  .125000000000D+03";
const TTR_BDT: &str = "  .107986000000D+06";
const SISA_002: &str = "  .200000000000D-01";

const SEP3: &str = "   ";
const SEP4: &str = "    ";

fn join(parts: &[&str]) -> String {
    parts.concat()
}

fn lines(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn time(calendar: [f64; 6]) -> Time {
    Time::from_calendar(CalendarFields::from_raw(calendar)).expect("a valid calendar time")
}

/// GPS time 2008-05-26 06:00:00: week 1481, time of week 108000 s (1 day and 6 hours).
fn toc() -> Time {
    time([2008.0, 5.0, 26.0, 6.0, 0.0, 0.0])
}

/// A made-up record; zero except the values of the table above.
fn made_up(system: System, prn: u8, group_delay: GroupDelay) -> Ephemeris {
    Ephemeris {
        satellite: convbin::satellite(system, prn),
        iode: 58,
        iodc: 314,
        sva: 2,
        svh: 0b11011,
        week: 1481,
        code: 1,
        flag: 1,
        toe: toc(),
        toc: toc(),
        ttr: toc(),
        a: 16.0,
        e: 0.25,
        i0: 0.5,
        omg0: -1.0,
        omg: 0.0,
        m0: 2.0,
        deln: 0.0,
        omgd: 0.0,
        idot: 0.0,
        crc: 0.0,
        crs: -100.0,
        cuc: 0.0,
        cus: 0.0,
        cic: 0.0,
        cis: 0.0,
        toes: 108_000.0,
        fit: 4.0,
        f0: 0.5,
        f1: -1.5e-5,
        f2: 0.0,
        group_delay,
    }
}

fn header(version: u16, kind: NavFileKind, systems: &[System]) -> NavHeader {
    let mut header = NavHeader::new(version, kind);
    header.systems = systems.to_vec();
    header
}

fn record_text(header: &NavHeader, eph: &Ephemeris) -> (bool, String) {
    let mut out = String::new();
    let written = write_ephemeris(&mut out, header, eph).expect("a record");
    (written, out)
}

fn header_text(header: &NavHeader) -> (bool, String) {
    let mut out = String::new();
    let written = write_nav_header(&mut out, header).expect("a header");
    (written, out)
}

/// The line `RINEX VERSION / TYPE`: `%9.2f`, 11 blanks, two texts of 20 chars, label.
/// (`src/rinex.c:2746`, `2760`).
fn version_line(version: &str, file_type: &str, system: &str) -> String {
    format!(
        "{version:>9}{:11}{file_type:<20}{system:<20}RINEX VERSION / TYPE",
        ""
    )
}

#[test]
fn header_version_2_gps_file() {
    // By hand from `src/rinex.c:2745-2747`, `2763-2774`: text `N: GPS NAV DATA`, empty
    // system.
    let mut h = header(211, NavFileKind::Mixed, &[System::Gps]);
    h.program = "PROG".into();
    h.run_by = "ME".into();
    h.date = "20261209 110322 UTC".into();
    h.comments = vec!["first".into(), String::new(), "second".into()];
    let (written, text) = header_text(&h);
    assert!(written);
    let expected = lines(&[
        version_line("2.11", "N: GPS NAV DATA", ""),
        format!(
            "{:<20}{:<20}{:<20}{:<20}",
            "PROG", "ME", "20261209 110322 UTC", "PGM / RUN BY / DATE"
        ),
        l80("first", "COMMENT"),
        l80("second", "COMMENT"),
        l80("", "END OF HEADER"),
    ]);
    assert_eq!(text, expected);
}

#[test]
fn header_version_3_mixed_file_names_its_systems() {
    // By hand from `src/rinex.c:2750-2761`: one system gives its text, else `M: Mixed`.
    let cases: [(&[System], &str); 8] = [
        (&[System::Gps], "G: GPS"),
        (&[System::Glonass], "R: GLONASS"),
        (&[System::Galileo], "E: Galileo"),
        (&[System::Qzss], "J: QZSS"),
        (&[System::BeiDou], "C: BeiDou"),
        (&[System::Navic], "I: IRNSS"),
        (&[System::Sbas], "S: SBAS Payload"),
        (&[System::Gps, System::Glonass], "M: Mixed"),
    ];
    for (systems, text) in cases {
        let (written, out) = header_text(&header(304, NavFileKind::Mixed, systems));
        assert!(written);
        let first = out.lines().next().expect("a line");
        assert_eq!(
            first,
            version_line("3.04", "N: GNSS NAV DATA", text),
            "{text}"
        );
    }
    // No system: C `navsys` is 0, so no text matches and `sep_nav` is 0: `Mixed`.
    let (_, out) = header_text(&header(304, NavFileKind::Mixed, &[]));
    assert_eq!(
        out.lines().next().expect("a line"),
        version_line("3.04", "N: GNSS NAV DATA", "M: Mixed")
    );
}

#[test]
fn header_of_the_files_of_one_system() {
    // By hand from `src/rinex.c:2912-2918` (GLONASS), `3106-3107`, `3140-3141`,
    // `3174-3175`, `3208-3209`.
    let cases: [(u16, NavFileKind, &str, &str, &str); 8] = [
        (211, NavFileKind::Glonass, "2.11", "GLONASS NAV DATA", ""),
        (
            304,
            NavFileKind::Glonass,
            "3.04",
            "N: GNSS NAV DATA",
            "R: GLONASS",
        ),
        (
            212,
            NavFileKind::Galileo,
            "2.12",
            "N: GNSS NAV DATA",
            "E: Galileo",
        ),
        (
            304,
            NavFileKind::Galileo,
            "3.04",
            "N: GNSS NAV DATA",
            "E: Galileo",
        ),
        (
            302,
            NavFileKind::Qzss,
            "3.02",
            "N: GNSS NAV DATA",
            "J: QZSS",
        ),
        (
            302,
            NavFileKind::BeiDou,
            "3.02",
            "N: GNSS NAV DATA",
            "C: BeiDou",
        ),
        (
            303,
            NavFileKind::NavIc,
            "3.03",
            "N: GNSS NAV DATA",
            "I: IRNSS",
        ),
        (
            305,
            NavFileKind::NavIc,
            "3.05",
            "N: GNSS NAV DATA",
            "I: IRNSS",
        ),
    ];
    for (version, kind, text, file_type, system) in cases {
        let (written, out) = header_text(&header(version, kind, &ALL_SYSTEMS));
        assert!(written, "{version} {kind:?}");
        assert_eq!(
            out,
            lines(&[
                version_line(text, file_type, system),
                format!("{:<60}{:<20}", "", "PGM / RUN BY / DATE"),
                l80("", "END OF HEADER"),
            ]),
            "{version} {kind:?}"
        );
    }
}

#[test]
fn header_gates_write_nothing() {
    // By hand from `src/rinex.c:3102` (Galileo below 2.12), `3136` and `3170` (below
    // 3.02), `3204` (below 3.03).
    let cases: [(u16, NavFileKind); 7] = [
        (211, NavFileKind::Galileo),
        (211, NavFileKind::Qzss),
        (301, NavFileKind::Qzss),
        (301, NavFileKind::BeiDou),
        (211, NavFileKind::BeiDou),
        (302, NavFileKind::NavIc),
        (211, NavFileKind::NavIc),
    ];
    for (version, kind) in cases {
        let (written, out) = header_text(&header(version, kind, &ALL_SYSTEMS));
        assert!(!written, "{version} {kind:?}");
        assert!(out.is_empty(), "{version} {kind:?}");
    }
}

/// Klobuchar set for the ionosphere tests: alpha 0.5, 0.25, 0, 0 and beta -1, 0, 0, 0.
fn klobuchar() -> Klobuchar {
    Klobuchar {
        alpha: [0.5, 0.25, 0.0, 0.0],
        beta: [-1.0, 0.0, 0.0, 0.0],
    }
}

// Text of one ION value (`" "` and `outnavf_n(...,4)`, `src/rinex.c:2620-2621`): 0.5 is e
// = 0 and digits 0.5e4 = 5000; 0.25 is 2500; -1 is e = 1, digits 1e3 = 1000; 0 is 0000.
const ION_HALF: &str = "   .5000D+00";
const ION_QUARTER: &str = "   .2500D+00";
const ION_ZERO: &str = "   .0000D+00";
const ION_NEG_ONE: &str = "  -.1000D+01";

#[test]
fn ionosphere_lines_of_version_2_and_3() {
    // By hand from `src/rinex.c:2608-2625`. Version 2.11: tag empty, `%-1s ` gives 2
    // chars, gap 10, labels `ION ALPHA` and `ION BETA`. Tagged: `%-4s `, gap `7+12*(4-4)`
    // = 7, label `IONOSPHERIC CORR`; Galileo has 3 values: gap `7+12*(4-3)` = 19.
    let mut h = header(211, NavFileKind::Mixed, &[System::Gps]);
    h.ionosphere.gps = Some(klobuchar());
    let (_, text) = header_text(&h);
    let alpha = join(&[
        "  ",
        ION_HALF,
        ION_QUARTER,
        ION_ZERO,
        ION_ZERO,
        &" ".repeat(10),
    ]);
    let beta = join(&[
        "  ",
        ION_NEG_ONE,
        ION_ZERO,
        ION_ZERO,
        ION_ZERO,
        &" ".repeat(10),
    ]);
    assert!(text.contains(&format!(
        "{alpha}ION ALPHA           \n{beta}ION BETA            \n"
    )));
    // Version 2.12 and later: the tag `GPS`.
    let mut h = header(304, NavFileKind::Mixed, &[System::Gps, System::Galileo]);
    h.ionosphere.gps = Some(klobuchar());
    h.ionosphere.galileo = Some([0.5, 0.25, 0.0]);
    let (_, text) = header_text(&h);
    let gap = " ".repeat(7);
    let alpha = join(&["GPSA ", ION_HALF, ION_QUARTER, ION_ZERO, ION_ZERO, &gap]);
    let beta = join(&["GPSB ", ION_NEG_ONE, ION_ZERO, ION_ZERO, ION_ZERO, &gap]);
    let galileo = join(&["GAL  ", ION_HALF, ION_QUARTER, ION_ZERO, &" ".repeat(19)]);
    let expected = format!(
        "{alpha}IONOSPHERIC CORR    \n{beta}IONOSPHERIC CORR    \n{galileo}IONOSPHERIC CORR    \n"
    );
    assert!(text.contains(&expected));
}

#[test]
fn ionosphere_of_each_system_and_its_gates() {
    // By hand from `src/rinex.c:2631-2646` (versions, systems) and `2614` (norm).
    let tags = |text: &str| -> Vec<String> {
        text.lines()
            .map(str::trim_end)
            .filter(|line| {
                [convbin::ION_LABEL, ION_ALPHA_LABEL, ION_BETA_LABEL]
                    .iter()
                    .any(|label| line.ends_with(label))
            })
            .map(|line| line[..4].to_string())
            .collect()
    };
    let mut ionosphere = NavIonosphere::default();
    ionosphere.gps = Some(klobuchar());
    ionosphere.galileo = Some([0.5, 0.0, 0.0]);
    ionosphere.qzss = Some(klobuchar());
    ionosphere.beidou = Some(klobuchar());
    ionosphere.navic = Some(klobuchar());
    let with = |version: u16, kind: NavFileKind, systems: &[System]| {
        let mut h = header(version, kind, systems);
        h.ionosphere = ionosphere.clone();
        tags(&header_text(&h).1)
    };
    let all = [
        "GPSA", "GPSB", "GAL ", "QZSA", "QZSB", "BDSA", "BDSB", "IRNA", "IRNB",
    ];
    assert_eq!(with(305, NavFileKind::Mixed, &ALL_SYSTEMS), all);
    // 3.03: no NavIC below, no QZSS and BeiDou below 3.02, no Galileo below 2.12.
    assert_eq!(with(303, NavFileKind::Mixed, &ALL_SYSTEMS), all);
    assert_eq!(with(302, NavFileKind::Mixed, &ALL_SYSTEMS)[..7], all[..7]);
    assert_eq!(with(302, NavFileKind::Mixed, &ALL_SYSTEMS).len(), 7);
    assert_eq!(
        with(301, NavFileKind::Mixed, &ALL_SYSTEMS),
        ["GPSA", "GPSB", "GAL "]
    );
    assert_eq!(
        with(212, NavFileKind::Mixed, &ALL_SYSTEMS),
        ["GPSA", "GPSB", "GAL "]
    );
    // Version 2.11: GPS without tag (blank first 4 chars), no Galileo.
    assert_eq!(
        with(211, NavFileKind::Mixed, &ALL_SYSTEMS),
        ["    ", "    "]
    );
    // A system that is not in `systems` has no line (`sys&opt->navsys`).
    assert_eq!(with(305, NavFileKind::Mixed, &[System::Galileo]), ["GAL "]);
    // The files of one system have the lines of that system only
    // (`src/rinex.c:3116-3218`).
    assert_eq!(with(305, NavFileKind::Galileo, &ALL_SYSTEMS), ["GAL "]);
    assert_eq!(with(305, NavFileKind::Qzss, &ALL_SYSTEMS), ["QZSA", "QZSB"]);
    assert_eq!(
        with(305, NavFileKind::BeiDou, &ALL_SYSTEMS),
        ["BDSA", "BDSB"]
    );
    assert_eq!(
        with(305, NavFileKind::NavIc, &ALL_SYSTEMS),
        ["IRNA", "IRNB"]
    );
    assert!(with(305, NavFileKind::Glonass, &ALL_SYSTEMS).is_empty());
    // All values 0: norm 0, no line. `None`: no line.
    let mut h = header(305, NavFileKind::Mixed, &ALL_SYSTEMS);
    h.ionosphere.gps = Some(Klobuchar {
        alpha: [0.0; 4],
        beta: [0.0; 4],
    });
    h.ionosphere.galileo = Some([0.0; 3]);
    assert!(tags(&header_text(&h).1).is_empty());
    assert!(tags(&header_text(&header(305, NavFileKind::Mixed, &ALL_SYSTEMS)).1).is_empty());
}

#[test]
fn nothing_but_the_version_is_checked_for_the_header_kind() {
    // KD-NW1: 2.09, 2.13, 2.99 and 3.06 give the error; 4.00 too.
    for version in [0, 209, 213, 299, 306, 400] {
        let mut out = String::new();
        let result = write_nav_header(&mut out, &header(version, NavFileKind::Mixed, &[]));
        assert!(
            matches!(result, Err(Error::UnsupportedVersion { .. })),
            "{version}"
        );
        assert!(out.is_empty());
    }
}

#[test]
fn gps_record_of_version_3() {
    // By hand from `src/rinex.c:2803-2894`.
    let h = header(304, NavFileKind::Mixed, &ALL_SYSTEMS);
    let eph = made_up(System::Gps, 5, GroupDelay::Tgd(-0.5));
    let (written, text) = record_text(&h, &eph);
    assert!(written);
    let expected = lines(&[
        join(&["G05 2008 05 26 06 00 00", HALF, F1, ZERO]),
        join(&[SEP4, FIFTY_EIGHT, NEG_HUNDRED, ZERO, TWO]),
        join(&[SEP4, ZERO, QUARTER, ZERO, FOUR]),
        join(&[SEP4, TOES, ZERO, NEG_ONE, ZERO]),
        join(&[SEP4, HALF, ZERO, ZERO, ZERO]),
        join(&[SEP4, ZERO, ONE, WEEK_GPS, ONE]),
        join(&[SEP4, FOUR, HEALTH, NEG_HALF, IODC]),
        join(&[SEP4, TOES, FOUR]),
    ]);
    assert_eq!(text, expected);
}

#[test]
fn gps_record_of_version_2() {
    // By hand from `src/rinex.c:2807-2811`: `%2d %02d %02.0f ... %04.1f`, 3 blanks.
    let h = header(211, NavFileKind::Mixed, &[System::Gps]);
    let eph = made_up(System::Gps, 5, GroupDelay::Tgd(-0.5));
    let (written, text) = record_text(&h, &eph);
    assert!(written);
    let expected = lines(&[
        join(&[" 5 08 05 26 06 00 00.0", HALF, F1, ZERO]),
        join(&[SEP3, FIFTY_EIGHT, NEG_HUNDRED, ZERO, TWO]),
        join(&[SEP3, ZERO, QUARTER, ZERO, FOUR]),
        join(&[SEP3, TOES, ZERO, NEG_ONE, ZERO]),
        join(&[SEP3, HALF, ZERO, ZERO, ZERO]),
        join(&[SEP3, ZERO, ONE, WEEK_GPS, ONE]),
        join(&[SEP3, FOUR, HEALTH, NEG_HALF, IODC]),
        join(&[SEP3, TOES, FOUR]),
    ]);
    assert_eq!(text, expected);
}

#[test]
fn galileo_record() {
    // By hand from `src/rinex.c:2799`, `2851`, `2855-2857`, `2863-2865`, `2891-2892`:
    // version 3 form from 2.12; spare 0 in place of the flag; SISA of index 2 is 0.02 m;
    // two BGD; spare.
    let eph = made_up(
        System::Galileo,
        11,
        GroupDelay::Galileo {
            e1_e5a: -0.5,
            e1_e5b: 0.25,
        },
    );
    let expected = lines(&[
        join(&["E11 2008 05 26 06 00 00", HALF, F1, ZERO]),
        join(&[SEP4, FIFTY_EIGHT, NEG_HUNDRED, ZERO, TWO]),
        join(&[SEP4, ZERO, QUARTER, ZERO, FOUR]),
        join(&[SEP4, TOES, ZERO, NEG_ONE, ZERO]),
        join(&[SEP4, HALF, ZERO, ZERO, ZERO]),
        join(&[SEP4, ZERO, ONE, WEEK_GPS, ZERO]),
        join(&[SEP4, SISA_002, HEALTH, NEG_HALF, QUARTER]),
        join(&[SEP4, TOES, ZERO]),
    ]);
    // The mixed file of 3.04, the Galileo file of 3.04 and the Galileo file of 2.12.
    for (version, kind) in [
        (304, NavFileKind::Mixed),
        (304, NavFileKind::Galileo),
        (212, NavFileKind::Galileo),
    ] {
        let h = header(version, kind, &[System::Galileo]);
        let (written, text) = record_text(&h, &eph);
        assert!(written, "{version} {kind:?}");
        assert_eq!(text, expected, "{version} {kind:?}");
    }
}

#[test]
fn qzss_record() {
    // By hand from `src/rinex.c:2847-2849`, `2866-2868`, `2885-2887`: flag, IODC, and
    // `fit>2` gives 1.0 (the fit is 4.0 here, so 1.0; with 2.0 it is 0.0).
    let h = header(302, NavFileKind::Qzss, &[System::Qzss]);
    let mut eph = made_up(System::Qzss, 194, GroupDelay::Tgd(-0.5));
    let expected_with = |last: &str| {
        lines(&[
            join(&["J02 2008 05 26 06 00 00", HALF, F1, ZERO]),
            join(&[SEP4, FIFTY_EIGHT, NEG_HUNDRED, ZERO, TWO]),
            join(&[SEP4, ZERO, QUARTER, ZERO, FOUR]),
            join(&[SEP4, TOES, ZERO, NEG_ONE, ZERO]),
            join(&[SEP4, HALF, ZERO, ZERO, ZERO]),
            join(&[SEP4, ZERO, ONE, WEEK_GPS, ONE]),
            join(&[SEP4, FOUR, HEALTH, NEG_HALF, IODC]),
            join(&[SEP4, TOES, last]),
        ])
    };
    assert_eq!(record_text(&h, &eph).1, expected_with(ONE));
    eph.fit = 2.0;
    assert_eq!(record_text(&h, &eph).1, expected_with(ZERO));
}

#[test]
fn beidou_record_is_in_bdt() {
    // By hand from `src/rinex.c:2797`, `2863-2865`, `2877-2880`, `2888-2890`: time of
    // clock in BDT (GPS time minus 14 s: 05:59:46); transmission time in BDT: week 1481 -
    // 1356 = 125, time of week 108000 - 14 = 107986; spare in place of the flag; TGD1 and
    // TGD2; AODC.
    let h = header(302, NavFileKind::BeiDou, &[System::BeiDou]);
    let mut eph = made_up(
        System::BeiDou,
        5,
        GroupDelay::BeiDou {
            tgd1: -0.5,
            tgd2: 0.25,
        },
    );
    eph.week = 125;
    let expected_with = |week: &str, ttr: &str| {
        lines(&[
            join(&["C05 2008 05 26 05 59 46", HALF, F1, ZERO]),
            join(&[SEP4, FIFTY_EIGHT, NEG_HUNDRED, ZERO, TWO]),
            join(&[SEP4, ZERO, QUARTER, ZERO, FOUR]),
            join(&[SEP4, TOES, ZERO, NEG_ONE, ZERO]),
            join(&[SEP4, HALF, ZERO, ZERO, ZERO]),
            join(&[SEP4, ZERO, ONE, week, ZERO]),
            join(&[SEP4, FOUR, HEALTH, NEG_HALF, QUARTER]),
            join(&[SEP4, ttr, IODC]),
        ])
    };
    assert_eq!(record_text(&h, &eph).1, expected_with(WEEK_BDT, TTR_BDT));
    // A record week one below the week of the transmission time adds 604800 s: 107986 +
    // 604800 = 712786 (e = 6).
    eph.week = 124;
    let week_124 = "  .124000000000D+03";
    let ttr_next = "  .712786000000D+06";
    assert_eq!(record_text(&h, &eph).1, expected_with(week_124, ttr_next));
}

#[test]
fn navic_record() {
    // By hand from `src/rinex.c:2801`, `2851`, `2869-2871`, `2891-2892`: spare values.
    let h = header(303, NavFileKind::NavIc, &[System::Navic]);
    let eph = made_up(System::Navic, 3, GroupDelay::Tgd(-0.5));
    let expected = lines(&[
        join(&["I03 2008 05 26 06 00 00", HALF, F1, ZERO]),
        join(&[SEP4, FIFTY_EIGHT, NEG_HUNDRED, ZERO, TWO]),
        join(&[SEP4, ZERO, QUARTER, ZERO, FOUR]),
        join(&[SEP4, TOES, ZERO, NEG_ONE, ZERO]),
        join(&[SEP4, HALF, ZERO, ZERO, ZERO]),
        join(&[SEP4, ZERO, ONE, WEEK_GPS, ZERO]),
        join(&[SEP4, FOUR, HEALTH, NEG_HALF, ZERO]),
        join(&[SEP4, TOES, ZERO]),
    ]);
    assert_eq!(record_text(&h, &eph).1, expected);
}

#[test]
fn record_gates_write_nothing() {
    // By hand from `src/rinex.c:2791` (system not in `navsys`) and `2799-2814`
    // (versions).
    let tgd = GroupDelay::Tgd(0.0);
    let cases: [(u16, NavFileKind, System, u8); 5] = [
        (211, NavFileKind::Galileo, System::Galileo, 1),
        (301, NavFileKind::Qzss, System::Qzss, 193),
        (301, NavFileKind::BeiDou, System::BeiDou, 1),
        (302, NavFileKind::NavIc, System::Navic, 1),
        (302, NavFileKind::Mixed, System::Navic, 1),
    ];
    for (version, kind, system, prn) in cases {
        let h = header(version, kind, &ALL_SYSTEMS);
        let (written, text) = record_text(&h, &made_up(system, prn, tgd));
        assert!(!written, "{version} {system:?}");
        assert!(text.is_empty());
    }
    // QZSS record in a 2.12 file: version 2 form only for GPS, version 3 form for
    // Galileo: 2.12 Galileo is written, QZSS is not.
    let h = header(212, NavFileKind::Qzss, &ALL_SYSTEMS);
    assert!(!record_text(&h, &made_up(System::Qzss, 193, tgd)).0);
    // System not in `systems`.
    let h = header(304, NavFileKind::Mixed, &[System::Galileo]);
    let (written, text) = record_text(&h, &made_up(System::Gps, 5, tgd));
    assert!(!written && text.is_empty());
}

#[test]
fn record_of_another_system_than_the_file_is_an_error() {
    // KD-NW2. Order: version, kind, gates.
    let tgd = GroupDelay::Tgd(0.0);
    let kinds: [(u16, NavFileKind, System, u8); 6] = [
        (211, NavFileKind::Mixed, System::Galileo, 1),
        (304, NavFileKind::Galileo, System::Gps, 5),
        (304, NavFileKind::Qzss, System::BeiDou, 5),
        (304, NavFileKind::Glonass, System::Gps, 5),
        (304, NavFileKind::Mixed, System::Glonass, 5),
        (304, NavFileKind::Mixed, System::Sbas, 120),
    ];
    for (version, kind, system, prn) in kinds {
        let mut out = String::new();
        let h = header(version, kind, &ALL_SYSTEMS);
        let result = write_ephemeris(&mut out, &h, &made_up(system, prn, tgd));
        assert!(
            matches!(result, Err(Error::NavFileKind { .. })),
            "{version} {kind:?} {system:?}"
        );
        assert!(out.is_empty());
    }
    // The kind error comes before the gate: a Galileo record in a QZSS file below 3.02.
    let mut out = String::new();
    let h = header(301, NavFileKind::Qzss, &ALL_SYSTEMS);
    let result = write_ephemeris(&mut out, &h, &made_up(System::Galileo, 1, tgd));
    assert!(matches!(result, Err(Error::NavFileKind { .. })));
    // The version error comes before the kind error.
    let h = header(400, NavFileKind::Galileo, &ALL_SYSTEMS);
    let result = write_ephemeris(&mut out, &h, &made_up(System::Gps, 5, tgd));
    assert!(matches!(result, Err(Error::UnsupportedVersion { .. })));
}

/// A made-up GLONASS record: UTC time of ephemeris 06:15:00, GPS time 06:15:14 (14 s leap
/// seconds in 2008); frame time UTC 06:15:30.
fn made_up_glonass() -> GlonassEphemeris {
    GlonassEphemeris {
        satellite: convbin::satellite(System::Glonass, 5),
        iode: 0,
        channel: -4,
        svh: 0b11011,
        sva: Some(7),
        age: 3,
        flags: Some(2),
        toe: time([2008.0, 5.0, 26.0, 6.0, 15.0, 14.0]),
        tof: time([2008.0, 5.0, 26.0, 6.0, 15.0, 44.0]),
        position: EcefPosition::from_raw([1.0e7, -2.0e7, 5.0e6]),
        velocity: [1000.0, -2000.0, 500.0],
        acceleration: [0.0, -1500.0, 250.0],
        taun: -0.25,
        gamn: 0.5,
        dtaun: Some(0.5),
    }
}

fn glonass_text(header: &NavHeader, eph: &GlonassEphemeris) -> (bool, String) {
    let mut out = String::new();
    let written = write_glonass_ephemeris(&mut out, header, eph).expect("a record");
    (written, out)
}

// Text of the values of the GLONASS tests, from the formula of `outnavf_n`:
// - 0.25 (-taun): e = 0, digits 2.5e11. 0.5 (gamn): digits 5e11.
// - 108930 (frame time of the week, version 3): e = 6, digits 1.0893e11.
// - 22530 (version 2, fmod(108930, 86400)): e = 5, digits 2.253e11.
// - position 1e7 m / 1E3 = 1e4: e = 5, digits 1e11. -2e7 / 1E3 = -2e4: e = 5, digits
//   2e11. 5e6 / 1E3 = 5e3: e = 4, digits 5e11.
// - velocity 1000 / 1E3 = 1: e = 1, digits 1e11. -2000 / 1E3 = -2: e = 1, digits 2e11.
//   500 / 1E3 = 0.5: e = 0, digits 5e11.
// - acceleration -1500 / 1E3 = -1.5: e = 1, digits 1.5e11. 250 / 1E3 = 0.25: e = 0,
//   digits 2.5e11.
// - health `svh & 1` = 1: ONE. Channel -4: e = 1, digits 4e11. Age 3: e = 1, digits 3e11.
// - 3.05 line: flags 2 (TWO), `dtaun` 0.5 (HALF), accuracy 7 (e = 1, digits 7e11) and
//   `(svh >> 1) & 7` of 0b11011 = 0b101 = 5 (e = 1, digits 5e11); bit 4 is dropped.
const TAUN: &str = "  .250000000000D+00";
const TOF_V3: &str = "  .108930000000D+06";
const TOF_V2: &str = "  .225300000000D+05";
const POS_X: &str = "  .100000000000D+05";
const POS_Y: &str = " -.200000000000D+05";
const POS_Z: &str = "  .500000000000D+04";
const NEG_FOUR: &str = " -.400000000000D+01";
const NEG_TWO: &str = " -.200000000000D+01";
const NEG_ONE_HALF: &str = " -.150000000000D+01";
const THREE: &str = "  .300000000000D+01";
const SEVEN: &str = "  .700000000000D+01";
const FIVE: &str = "  .500000000000D+01";

/// RINEX 3.05 Table A10, pp. 73-74, footnote 3. D allowed by section 6.8, p. 43.
const UNKNOWN_GLONASS_DELAY: &str = "  .999999999999D+09";

#[test]
fn glonass_record_of_version_3() {
    // By hand from `src/rinex.c:2950-2995`: time of ephemeris in UTC (06:15:14 GPS is
    // 06:15:00), time of week of the frame in UTC (06:15:44 GPS is 06:15:30: 108930 s).
    let eph = made_up_glonass();
    let expected_304 = lines(&[
        join(&["R05 2008 05 26 06 15 00", TAUN, HALF, TOF_V3]),
        join(&[SEP4, POS_X, ONE, ZERO, ONE]),
        join(&[SEP4, POS_Y, NEG_TWO, NEG_ONE_HALF, NEG_FOUR]),
        join(&[SEP4, POS_Z, HALF, QUARTER, THREE]),
    ]);
    for kind in [NavFileKind::Mixed, NavFileKind::Glonass] {
        let h = header(304, kind, &ALL_SYSTEMS);
        let (written, text) = glonass_text(&h, &eph);
        assert!(written);
        assert_eq!(text, expected_304, "{kind:?}");
    }
    let expected_305 = lines(&[
        join(&["R05 2008 05 26 06 15 00", TAUN, HALF, TOF_V3]),
        join(&[SEP4, POS_X, ONE, ZERO, ONE]),
        join(&[SEP4, POS_Y, NEG_TWO, NEG_ONE_HALF, NEG_FOUR]),
        join(&[SEP4, POS_Z, HALF, QUARTER, THREE]),
        join(&[SEP4, TWO, HALF, SEVEN, FIVE]),
    ]);
    let h = header(305, NavFileKind::Glonass, &[System::Glonass]);
    assert_eq!(glonass_text(&h, &eph).1, expected_305);
    // Table A10 reserves marker for absent delay. Other absent fields stay zero.
    let mut bare = made_up_glonass();
    bare.flags = None;
    bare.sva = None;
    bare.dtaun = None;
    bare.svh = 1;
    let expected = lines(&[
        join(&["R05 2008 05 26 06 15 00", TAUN, HALF, TOF_V3]),
        join(&[SEP4, POS_X, ONE, ZERO, ONE]),
        join(&[SEP4, POS_Y, NEG_TWO, NEG_ONE_HALF, NEG_FOUR]),
        join(&[SEP4, POS_Z, HALF, QUARTER, THREE]),
        join(&[SEP4, ZERO, UNKNOWN_GLONASS_DELAY, ZERO, ZERO]),
    ]);
    assert_eq!(glonass_text(&h, &bare).1, expected);
}

// Table A10 places four blanks, then four D19.12 fields. Literal expected
// delay tokens independent of reader and writer. Other bytes and line widths pinned.
#[test]
fn glonass_delay_marker_zero_and_signed_values_round_trip() {
    let h = header(305, NavFileKind::Glonass, &[System::Glonass]);
    for (delay, field) in [
        (None, UNKNOWN_GLONASS_DELAY),
        (Some(0.0), ZERO),
        (Some(0.5), HALF),
        (Some(-0.5), NEG_HALF),
    ] {
        let mut eph = made_up_glonass();
        eph.dtaun = delay;
        let (written, text) = glonass_text(&h, &eph);
        assert!(written);
        let body: Vec<_> = text.lines().collect();
        assert_eq!(body.len(), 5);
        assert!(body.iter().all(|line| line.len() == 80));
        assert_eq!(&body[4][23..42], field);
        assert_eq!(body[4], join(&[SEP4, TWO, field, SEVEN, FIVE]));
        let file = header_text(&h).1 + &text;
        let nav = read_nav(file.as_bytes()).expect("3.05 reads");
        let record = &nav.glonass_ephemerides()[0];
        assert_eq!(record.dtaun, delay);
        // Reader derives Tb and keeps health bits 0 to 3, as in existing C rule.
        let mut expected = eph;
        expected.iode = 37;
        expected.svh &= 15;
        assert_eq!(record, &expected);
        let again = header_text(&h).1 + &glonass_text(&h, record).1;
        assert_eq!(read_nav(again.as_bytes()).unwrap(), nav);
    }
}

// Independent literal 3.04 record. Upgrading to 3.05 must preserve absent delay,
// with marker of Table A10. Flags and accuracy retain existing zero defaults.
#[test]
fn glonass_older_input_writes_unknown_delay_in_3_05() {
    let h304 = header(304, NavFileKind::Glonass, &[System::Glonass]);
    let body = lines(&[
        join(&["R05 2008 05 26 06 15 00", TAUN, HALF, TOF_V3]),
        join(&[SEP4, POS_X, ONE, ZERO, ONE]),
        join(&[SEP4, POS_Y, NEG_TWO, NEG_ONE_HALF, NEG_FOUR]),
        join(&[SEP4, POS_Z, HALF, QUARTER, THREE]),
    ]);
    let source = header_text(&h304).1 + &body;
    let old = read_nav(source.as_bytes()).expect("3.04 reads");
    let record = &old.glonass_ephemerides()[0];
    assert_eq!(record.dtaun, None);
    assert_eq!(glonass_text(&h304, record).1, body);
    let h305 = header(305, NavFileKind::Glonass, &[System::Glonass]);
    let expected = body + &join(&[SEP4, ZERO, UNKNOWN_GLONASS_DELAY, ZERO, ZERO, "\n"]);
    let text = glonass_text(&h305, record).1;
    assert_eq!(text, expected);
    let file = header_text(&h305).1 + &text;
    assert_eq!(
        read_nav(file.as_bytes()).unwrap().glonass_ephemerides()[0].dtaun,
        None
    );
}

#[test]
fn glonass_record_of_version_2() {
    // By hand from `src/rinex.c:2951`, `2956-2959`: time of the day (fmod of 108930 and
    // 86400 is 22530), `%2d %02d` form, 3 blanks. No fifth line below 3.05.
    let h = header(211, NavFileKind::Glonass, &[System::Glonass]);
    let (written, text) = glonass_text(&h, &made_up_glonass());
    assert!(written);
    let expected = lines(&[
        join(&[" 5 08 05 26 06 15 00.0", TAUN, HALF, TOF_V2]),
        join(&[SEP3, POS_X, ONE, ZERO, ONE]),
        join(&[SEP3, POS_Y, NEG_TWO, NEG_ONE_HALF, NEG_FOUR]),
        join(&[SEP3, POS_Z, HALF, QUARTER, THREE]),
    ]);
    assert_eq!(text, expected);
}

/// A record time whose second prints as 60 goes to the next minute (KD-TX1 of
/// `rtklib2_core::time`). C takes `time2epoch` with no carry and prints the second with
/// `%02.0f` (version 3 form) or `%04.1f` (version 2 form), `src/rinex.c:2794-2810` and
/// `2954-2964`, so it prints `60` or `60.0` here. Expected values: by hand, a second is
/// below 60; no C result. A second below the edge keeps the text of C. GLONASS: time of
/// ephemeris in UTC; GPS time 06:16:13 is UTC 06:15:59 in 2008 (14 s).
#[test]
fn record_time_that_prints_as_60_goes_to_the_next_minute() {
    let gps_base = time([2010.0, 12.0, 31.0, 23.0, 59.0, 59.0]);
    let gps = |version: u16, kind: NavFileKind, systems: &[System], fraction: f64| {
        let mut eph = made_up(System::Gps, 5, GroupDelay::Tgd(-0.5));
        eph.toc = gps_base + fraction;
        record_text(&header(version, kind, systems), &eph).1
    };
    for (fraction, text) in [
        (0.5, "G05 2011 01 01 00 00 00"),
        (0.4, "G05 2010 12 31 23 59 59"),
    ] {
        let out = gps(304, NavFileKind::Mixed, &ALL_SYSTEMS, fraction);
        assert!(out.starts_with(text), "{out}");
    }
    for (fraction, text) in [
        (0.95, " 5 11 01 01 00 00 00.0"),
        (0.9, " 5 10 12 31 23 59 59.9"),
    ] {
        let out = gps(211, NavFileKind::Mixed, &[System::Gps], fraction);
        assert!(out.starts_with(text), "{out}");
    }
    let glonass_base = time([2008.0, 5.0, 26.0, 6.0, 16.0, 13.0]);
    let glonass = |version: u16, fraction: f64| {
        let mut eph = made_up_glonass();
        eph.toe = glonass_base + fraction;
        let h = header(version, NavFileKind::Glonass, &[System::Glonass]);
        glonass_text(&h, &eph).1
    };
    for (fraction, text) in [
        (0.5, "R05 2008 05 26 06 16 00"),
        (0.4, "R05 2008 05 26 06 15 59"),
    ] {
        let out = glonass(304, fraction);
        assert!(out.starts_with(text), "{out}");
    }
    for (fraction, text) in [
        (0.95, " 5 08 05 26 06 16 00.0"),
        (0.9, " 5 08 05 26 06 15 59.9"),
    ] {
        let out = glonass(211, fraction);
        assert!(out.starts_with(text), "{out}");
    }
}

#[test]
fn glonass_record_gates_and_kinds() {
    let eph = made_up_glonass();
    // `(satsys&navsys)!=SYS_GLO` (`src/rinex.c:2948`): GLONASS not in the systems.
    let h = header(304, NavFileKind::Mixed, &[System::Gps]);
    let (written, text) = glonass_text(&h, &eph);
    assert!(!written && text.is_empty());
    // KD-NW2: version 2 takes the GLONASS kind only; version 3 the mixed and GLONASS
    // kinds.
    for (version, kind) in [
        (211, NavFileKind::Mixed),
        (304, NavFileKind::Galileo),
        (304, NavFileKind::Qzss),
    ] {
        let mut out = String::new();
        let h = header(version, kind, &ALL_SYSTEMS);
        let result = write_glonass_ephemeris(&mut out, &h, &eph);
        assert!(
            matches!(result, Err(Error::NavFileKind { .. })),
            "{version} {kind:?}"
        );
        assert!(out.is_empty());
    }
    // A record of another system is an error too.
    let mut gps = made_up_glonass();
    gps.satellite = convbin::satellite(System::Gps, 5);
    let mut out = String::new();
    let h = header(304, NavFileKind::Glonass, &ALL_SYSTEMS);
    assert!(matches!(
        write_glonass_ephemeris(&mut out, &h, &gps),
        Err(Error::NavFileKind { .. })
    ));
    // The version check comes first.
    let h = header(400, NavFileKind::Mixed, &ALL_SYSTEMS);
    assert!(matches!(
        write_glonass_ephemeris(&mut out, &h, &eph),
        Err(Error::UnsupportedVersion { .. })
    ));
}

/// A made-up SBAS record: `t0` 06:00:00 (time of week 108000), `tof` 24 s later (time of
/// week 108024), URA index 15 (8192 m), unhealthy.
fn made_up_sbas() -> SbasEphemeris {
    SbasEphemeris {
        satellite: convbin::satellite(System::Sbas, 137),
        t0: toc(),
        tof: toc() + 24.0,
        sva: 15,
        svh: 1,
        position: EcefPosition::from_raw([2000.0, -1000.0, 500.0]),
        velocity: [1000.0, -500.0, 250.0],
        acceleration: [0.0; 3],
        af0: 0.5,
        af1: -1.5e-5,
    }
}

fn sbas_text(header: &NavHeader, eph: &SbasEphemeris) -> (bool, String) {
    let mut out = String::new();
    let written = write_sbas_ephemeris(&mut out, header, eph).expect("a record");
    (written, out)
}

// Text of the values of the SBAS tests, from the formula of `outnavf_n` and the lines of
// `outrnxhnavb` (`src/rinex.c:3064-3084`): af0 0.5 (HALF), af1 (F1), time of week of
// `tof` 108024 (TOF_SBAS: e = 6, digits 1.08024e11); position / 1E3: 2 (TWO), -1
// (NEG_ONE), 0.5 (HALF); velocity / 1E3: 1 (ONE), -0.5 (NEG_HALF), 0.25 (QUARTER);
// acceleration 0 (ZERO); health 1 (ONE); URA index 15 gives 8192 (`uravalue`,
// `src/rinex.c:204-207`): e = 4, digits 8.192e11.
const TOF_SBAS: &str = "  .108024000000D+06";
const URA_8192: &str = "  .819200000000D+04";

#[test]
fn header_of_the_sbas_file() {
    // By hand from `src/rinex.c:3014-3033`: no ionosphere lines.
    let mut with_ionosphere = header(304, NavFileKind::Sbas, &ALL_SYSTEMS);
    with_ionosphere.ionosphere.gps = Some(klobuchar());
    let cases: [(u16, &str, &str, &str); 2] = [
        (211, "2.11", "H: GEO NAV MSG DATA", ""),
        (304, "3.04", "N: GNSS NAV DATA", "S: SBAS Payload"),
    ];
    for (version, text, file_type, system) in cases {
        let mut h = with_ionosphere.clone();
        h.version = version;
        let (written, out) = header_text(&h);
        assert!(written, "{version}");
        assert_eq!(
            out,
            lines(&[
                version_line(text, file_type, system),
                format!("{:<60}{:<20}", "", "PGM / RUN BY / DATE"),
                l80("", "END OF HEADER"),
            ]),
            "{version}"
        );
    }
}

#[test]
fn sbas_record_text() {
    // By hand from `src/rinex.c:3051-3086`.
    let v3 = lines(&[
        join(&["S37 2008 05 26 06 00 00", HALF, F1, TOF_SBAS]),
        join(&[SEP4, TWO, ONE, ZERO, ONE]),
        join(&[SEP4, NEG_ONE, NEG_HALF, ZERO, URA_8192]),
        join(&[SEP4, HALF, QUARTER, ZERO, ZERO]),
    ]);
    for kind in [NavFileKind::Sbas, NavFileKind::Mixed] {
        let h = header(304, kind, &ALL_SYSTEMS);
        assert_eq!(
            sbas_text(&h, &made_up_sbas()),
            (true, v3.clone()),
            "{kind:?}"
        );
    }
    // Version 2 form: PRN less 100, year of 2 digits, second with 1 decimal, 3 blanks.
    let h = header(211, NavFileKind::Sbas, &ALL_SYSTEMS);
    let v2 = lines(&[
        join(&["37 08 05 26 06 00 00.0", HALF, F1, TOF_SBAS]),
        join(&[SEP3, TWO, ONE, ZERO, ONE]),
        join(&[SEP3, NEG_ONE, NEG_HALF, ZERO, URA_8192]),
        join(&[SEP3, HALF, QUARTER, ZERO, ZERO]),
    ]);
    assert_eq!(sbas_text(&h, &made_up_sbas()), (true, v2));
}

#[test]
fn sbas_record_gates_and_kinds() {
    let eph = made_up_sbas();
    // KD-NW2 of `rinex::write_nav`: the kind must fit; the version 2 mixed file takes GPS
    // only.
    for (version, kind) in [
        (211, NavFileKind::Mixed),
        (304, NavFileKind::Glonass),
        (304, NavFileKind::Galileo),
    ] {
        let mut out = String::new();
        let h = header(version, kind, &ALL_SYSTEMS);
        assert!(
            matches!(
                write_sbas_ephemeris(&mut out, &h, &eph),
                Err(Error::NavFileKind { .. })
            ),
            "{version} {kind:?}"
        );
        assert!(out.is_empty());
    }
    // KD-NW2 of `rinex::write_nav`: a satellite that is not SBAS, and the other writers
    // into the SBAS kind.
    let mut out = String::new();
    let h = header(304, NavFileKind::Sbas, &ALL_SYSTEMS);
    let mut gps = made_up_sbas();
    gps.satellite = convbin::satellite(System::Gps, 5);
    assert!(matches!(
        write_sbas_ephemeris(&mut out, &h, &gps),
        Err(Error::NavFileKind { .. })
    ));
    let tgd = GroupDelay::Tgd(0.0);
    assert!(matches!(
        write_ephemeris(&mut out, &h, &made_up(System::Gps, 5, tgd)),
        Err(Error::NavFileKind { .. })
    ));
    assert!(matches!(
        write_glonass_ephemeris(&mut out, &h, &made_up_glonass()),
        Err(Error::NavFileKind { .. })
    ));
    assert!(out.is_empty());
    // `(satsys&navsys)!=SYS_SBS` (`src/rinex.c:3049`): SBAS not in the systems.
    let h = header(304, NavFileKind::Sbas, &[System::Gps]);
    assert_eq!(sbas_text(&h, &eph), (false, String::new()));
    // KD-NW1 of `rinex::write_nav`: the version check comes first, before the kind check
    // (a GLONASS file takes no SBAS record).
    let h = header(400, NavFileKind::Glonass, &ALL_SYSTEMS);
    assert!(matches!(
        write_sbas_ephemeris(&mut out, &h, &eph),
        Err(Error::UnsupportedVersion { .. })
    ));
    assert!(out.is_empty());
}

#[test]
fn values_that_are_not_finite_do_not_panic() {
    // KD-NW3: no expected text, `Ok` and no panic.
    let h = header(304, NavFileKind::Mixed, &ALL_SYSTEMS);
    let mut eph = made_up(System::Gps, 5, GroupDelay::Tgd(f64::NAN));
    eph.f0 = f64::INFINITY;
    eph.f1 = f64::NEG_INFINITY;
    eph.a = f64::NAN;
    eph.fit = f64::NAN;
    let mut out = String::new();
    assert!(write_ephemeris(&mut out, &h, &eph).is_ok());
    let mut glonass = made_up_glonass();
    glonass.position = EcefPosition::from_raw([f64::NAN; 3]);
    glonass.taun = f64::INFINITY;
    assert!(write_glonass_ephemeris(&mut out, &h, &glonass).is_ok());
}

#[test]
fn header_is_built_with_new_and_set_by_assignment() {
    // `NavHeader` is `#[non_exhaustive]`; a crate of its own builds it with `new`.
    let mut h = NavHeader::new(304, NavFileKind::Mixed);
    assert_eq!(h.version, 304);
    assert_eq!(h.kind, NavFileKind::Mixed);
    assert!(h.program.is_empty() && h.run_by.is_empty() && h.date.is_empty());
    assert!(h.comments.is_empty() && h.systems.is_empty());
    assert_eq!(h.ionosphere, NavIonosphere::default());
    let (written, text) = header_text(&h);
    assert!(written);
    assert_eq!(text.lines().count(), 3);
    // A comment is a line of its own: version, program, comment, end of header.
    h.comments = vec!["note".into()];
    let (written, text) = header_text(&h);
    assert!(written);
    assert_eq!(text.lines().count(), 4);
}

// KD-NW4 of `rtklib2_formats::rinex::write_nav`. Made-up value: 9.9999999999996e-06 is
// 4e-13 of its size below 1e-05, so its 12 digits round up to 10^12. D19.12 of the RINEX
// 3.05 navigation data records fixes the field width at 19; the value is 0.1 * 10^-4 =
// 1e-05. Expected
// text and values are written here by hand.
#[test]
fn nav_value_that_rounds_up_to_a_power_of_ten_keeps_its_field() {
    const ROUNDED_UP: &str = "  .100000000000D-04";
    // Version 3 continuation lines start with 4 blanks, version 2 with 3.
    for (version, lead) in [(304, 4), (211, 3)] {
        let h = header(version, NavFileKind::Mixed, &[System::Gps]);
        let mut eph = made_up(System::Gps, 1, GroupDelay::Tgd(-0.5));
        eph.cuc = 9.9999999999996e-06;
        let (written, text) = record_text(&h, &eph);
        assert!(written);
        let body: Vec<_> = text.lines().collect();
        // Every field has 19 chars: line 1 follows the time of clock, others the blanks.
        assert!(
            body[1..].iter().all(|line| (line.len() - lead) % 19 == 0),
            "{version}: {text}"
        );
        // Line 3 of the record starts with `cuc`, then `e`.
        assert_eq!(&body[2][lead..lead + 19], ROUNDED_UP, "{version}");
        let file = header_text(&h).1 + &text;
        let nav = read_nav(file.as_bytes()).expect("the file reads");
        assert_eq!(nav.ephemerides()[0].cuc, 1e-5, "{version}");
        // The record with the rounded value 1e-05 has the same text and the same fields.
        let mut plain = eph.clone();
        plain.cuc = 1e-5;
        let (_, plain_text) = record_text(&h, &plain);
        assert_eq!(text, plain_text, "{version}");
        let plain_file = header_text(&h).1 + &plain_text;
        let plain_nav = read_nav(plain_file.as_bytes()).expect("the plain file reads");
        assert_eq!(
            nav.ephemerides()[0],
            plain_nav.ephemerides()[0],
            "{version}"
        );
    }
}

// KD-NW4, ionosphere line: 9.9997e-09 has 4 digits 9999.7, which round up to 10^4; the
// field is D12.4 (RINEX 3.05 navigation header, `IONOSPHERIC CORR`) and reads back as
// 1e-08 with the three next values unchanged.
#[test]
fn ionosphere_value_that_rounds_up_keeps_its_field() {
    let mut h = header(304, NavFileKind::Mixed, &[System::Gps]);
    h.ionosphere.gps = Some(Klobuchar {
        alpha: [9.9997e-09, 0.25, 0.5, 0.0],
        beta: [-1.0, 0.0, 0.0, 0.0],
    });
    let (_, text) = header_text(&h);
    let alpha = text
        .lines()
        .find(|line| line.starts_with("GPSA"))
        .expect("alpha line");
    assert_eq!(
        alpha,
        join(&[
            "GPSA ",
            "   .1000D-07",
            ION_QUARTER,
            ION_HALF,
            ION_ZERO,
            &" ".repeat(7),
            "IONOSPHERIC CORR    "
        ])
    );
    let nav = read_nav(text.as_bytes()).expect("the header reads");
    let read = nav.klobuchar().expect("both lines");
    assert_eq!(read.alpha, [1e-8, 0.25, 0.5, 0.0]);
    assert_eq!(read.beta, [-1.0, 0.0, 0.0, 0.0]);
}
