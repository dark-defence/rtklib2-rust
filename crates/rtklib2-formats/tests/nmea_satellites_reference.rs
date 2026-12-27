//! GSA and GSV against three sources.
//!
//! First source: the text that the C functions of GSA and GSV (commit 62d4677, unchanged)
//! wrote for satellites that the same file names (`nmea_satellites.txt`), compared byte for
//! byte. A program of 85 lines that calls these functions made it. The satellites of the
//! cases `measured_first_epoch` and `measured_14_beidou_used` are real, from the run
//! `multi_static`; those of all other cases are made up, to reach systems, counts, unknown
//! values and rounding edges that no stored run has.
//!
//! Second source: the satellite lines of the stored status file of the run `multi_static` of
//! the C program (`rtk_multi_static.pos.stat`, commit 62d4677, five systems). The program
//! that writes this file does not write GSA or GSV, so the test builds the sentences from
//! these values and compares their fields with the values of the file.
//!
//! Third source: the GSA and GSV sentences that a receiver wrote into its own log
//! (`testdata/raw/ubx_20080526.ubx`). The library solves the observations of the same log
//! (`ubx_20080526_304.obs`, GPS only).

mod common;
mod convbin;
mod nmea_text;

use std::collections::BTreeMap;

use common::{StatSatellite, parse_stat, read_reference_text, testdata};
use nmea_text::with_fields;
use rtklib2_core::{
    coord::EcefPosition,
    sat::{Satellite, System},
    spp::{Solution, SolutionStatus, Spp, SppSatellite},
    time::Time,
};
use rtklib2_formats::{
    nmea::{NmeaSatellite, gsa, gsv},
    pos::{PosForm, PosOptions, PosWriter},
    rinex::{read_nav_file, read_obs_file},
};

/// The fields of each sentence of `text`, after a check of its check sum.
fn fields(text: &str) -> Vec<Vec<String>> {
    text.split_terminator("\r\n")
        .map(|line| {
            let (body, sum) = line.split_once('*').expect("a check sum");
            let expected = body[1..].bytes().fold(0u8, |sum, byte| sum ^ byte);
            assert_eq!(sum, format!("{expected:02X}"), "{line}");
            body.split(',').map(String::from).collect()
        })
        .collect()
}

/// The satellite id of NMEA 0183: SBAS 33 to 64, GLONASS 65 to 99, QZSS 01 to 10.
fn nmea_id(satellite: Satellite) -> i32 {
    let prn = i32::from(satellite.prn());
    match satellite.system() {
        System::Sbas => prn - 87,
        System::Glonass => prn + 64,
        System::Qzss => prn - 192,
        _ => prn,
    }
}

/// The talker and the system id of NMEA 0183 of the group of `system`.
fn group(system: System) -> (&'static str, &'static str) {
    match system {
        System::Gps | System::Sbas => ("GP", "1"),
        System::Glonass => ("GL", "2"),
        System::Galileo => ("GA", "3"),
        System::BeiDou => ("GB", "4"),
        System::Qzss => ("GQ", "5"),
        System::Navic => ("GI", "6"),
        other => panic!("no group of NMEA: {other:?}"),
    }
}

fn number(text: &str) -> f64 {
    text.parse()
        .unwrap_or_else(|_| panic!("a number: {text:?}"))
}

/// Checks the GSA sentences of one epoch. Returns the most used satellites of one group.
fn check_gsa(context: &str, lines: &[Vec<String>], states: &[&StatSatellite]) -> usize {
    let mut used: BTreeMap<&str, Vec<i32>> = BTreeMap::new();
    let mut systems = Vec::new();
    for state in states.iter().filter(|state| state.valid) {
        let system = state.satellite.system();
        used.entry(group(system).1)
            .or_default()
            .push(nmea_id(state.satellite));
        if !systems.contains(&system) {
            systems.push(system);
        }
    }
    assert_eq!(lines.len(), used.len(), "{context}: GSA sentences");
    for (line, (system_id, ids)) in lines.iter().zip(&used) {
        let talker = if systems.len() > 1 {
            "GN"
        } else {
            group(systems[0]).0
        };
        assert_eq!(line[0], format!("${talker}GSA"), "{context}");
        assert_eq!(
            (line[1].as_str(), line[2].as_str()),
            ("A", "3"),
            "{context}"
        );
        let printed: Vec<i32> = line[3..15]
            .iter()
            .filter(|field| !field.is_empty())
            .map(|field| field.parse().expect("an id"))
            .collect();
        assert_eq!(printed, ids[..ids.len().min(12)], "{context}: GSA ids");
        assert_eq!(&line[18], system_id, "{context}: system id");
    }
    used.values().map(Vec::len).max().unwrap_or(0)
}

/// Checks the GSV sentences of one epoch.
fn check_gsv(context: &str, lines: &[Vec<String>], states: &[&StatSatellite]) {
    let mut visible: BTreeMap<&str, (&str, Vec<&StatSatellite>)> = BTreeMap::new();
    for &state in states.iter().filter(|state| state.elevation > 0.0) {
        let (talker, system_id) = group(state.satellite.system());
        visible
            .entry(system_id)
            .or_insert((talker, Vec::new()))
            .1
            .push(state);
    }
    let count: usize = visible
        .values()
        .map(|(_, list)| list.len().div_ceil(4))
        .sum();
    assert_eq!(lines.len(), count, "{context}: GSV sentences");
    let mut lines = lines.iter();
    for (talker, list) in visible.values() {
        let messages = list.len().div_ceil(4);
        for (index, four) in list.chunks(4).enumerate() {
            let line = lines.next().expect("a sentence");
            assert_eq!(line.len(), 21, "{context}");
            assert_eq!(line[0], format!("${talker}GSV"), "{context}");
            assert_eq!(number(&line[1]), messages as f64, "{context}: messages");
            assert_eq!(number(&line[2]), (index + 1) as f64, "{context}: number");
            assert_eq!(number(&line[3]), list.len() as f64, "{context}: in view");
            for (place, state) in four.iter().enumerate() {
                let values = &line[4 + 4 * place..8 + 4 * place];
                assert_eq!(number(&values[0]), f64::from(nmea_id(state.satellite)));
                // The file prints one decimal, the sentence none.
                let elevation = (number(&values[1]) - state.elevation).abs();
                let azimuth = (number(&values[2]) - state.azimuth.rem_euclid(360.0) + 180.0)
                    .rem_euclid(360.0)
                    - 180.0;
                assert!(elevation <= 0.55, "{context}: elevation {values:?}");
                assert!(azimuth.abs() <= 0.55, "{context}: azimuth {values:?}");
                assert_eq!(number(&values[3]), state.snr, "{context}: strength");
            }
            let empty = &line[4 + 4 * four.len()..20];
            assert!(
                empty.iter().all(String::is_empty),
                "{context}: empty places"
            );
            assert_eq!(line[20], "0", "{context}: signal id");
        }
    }
}

/// One case of `nmea_satellites.txt`: the satellites and the text that the C program wrote
/// for them.
struct Case {
    name: String,
    status: u8,
    /// Time of week (s), deviation of each axis (m), limit of the deviation (m) and
    /// second NMEA interval (s) of the case.
    writer: [f64; 4],
    satellites: Vec<NmeaSatellite>,
    text: String,
}

/// The cases of the stored file. A case line is `case`, name, status, time of week,
/// deviation, limit and interval; a satellite line is id, used, azimuth, elevation (deg)
/// and signal strength (dB-Hz), with `-` for an unknown value; a sentence starts with `$`.
fn cases() -> Vec<Case> {
    let unknown = |field: &str| (field != "-").then(|| number(field));
    let mut cases: Vec<Case> = Vec::new();
    for line in read_reference_text("nmea_satellites.txt").split_inclusive('\n') {
        let words: Vec<&str> = line.split_whitespace().collect();
        if line.starts_with('$') {
            cases.last_mut().expect("a case").text.push_str(line);
        } else if words[0] == "case" {
            cases.push(Case {
                name: words[1].to_string(),
                status: words[2].parse().expect("status"),
                writer: [3, 4, 5, 6].map(|place| number(words[place])),
                satellites: Vec::new(),
                text: String::new(),
            });
        } else {
            let [id, used, azimuth, elevation, snr] = words[..] else {
                panic!("a satellite line: {line:?}");
            };
            cases
                .last_mut()
                .expect("a case")
                .satellites
                .push(NmeaSatellite::new(
                    id.parse().expect("a satellite"),
                    unknown(azimuth).map(f64::to_radians),
                    unknown(elevation).map(f64::to_radians),
                    unknown(snr),
                    used == "1",
                ));
        }
    }
    cases
}

/// Puts `000` where the C program printed an azimuth of `360` (known difference KD-NM2) and
/// counts the fields that it changed.
fn without_360(text: &str, changed: &mut usize) -> String {
    text.split_inclusive("\r\n")
        .map(|line| {
            let fields = fields(line).remove(0);
            let changes: Vec<(usize, String)> = [6, 10, 14, 18]
                .into_iter()
                .filter(|&place| fields[0].ends_with("GSV") && fields[place] == "360")
                .map(|place| (place, String::from("000")))
                .collect();
            *changed += changes.len();
            if changes.is_empty() {
                line.to_string()
            } else {
                with_fields(line, &changes)
            }
        })
        .collect()
}

/// The cases whose C text is empty because of the second interval or the limit of the
/// deviation: they are rules of the writer of positions, not of GSA and GSV.
const WRITER_RULE_CASES: [&str; 3] = ["interval_not_reached", "interval_negative", "above_limit"];

/// Each case: GSA followed by GSV equals the text of the C program, byte for byte, with the
/// azimuth 360 as the only change.
#[test]
fn sentences_equal_those_of_the_c_program() {
    let cases = cases();
    assert_eq!(cases.len(), 26);
    let (mut sentences, mut changed, mut left_out) = (0, 0, 0);
    let mut differing = Vec::new();
    for case in &cases {
        sentences += case.text.matches("\r\n").count();
        if WRITER_RULE_CASES.contains(&case.name.as_str()) {
            assert_eq!(case.text, "", "{}", case.name);
            left_out += 1;
            continue;
        }
        let ours = gsa(case.status != 0, &case.satellites) + &gsv(&case.satellites);
        let c = without_360(&case.text, &mut changed);
        if ours != c {
            differing.push((case.name.as_str(), ours, c));
        }
    }
    assert!(differing.is_empty(), "{differing:#?}");
    assert_eq!((sentences, changed, left_out), (128, 6, 3));
}

/// The same cases through the writer of positions in its NMEA form, which also holds the
/// second interval and the limit of the deviation: GPS week 2200, the variance of each
/// axis is the deviation squared. The case `no_solution` is left out, as a solution always
/// has a position.
#[test]
fn satellites_of_the_position_writer_equal_those_of_the_c_program() {
    let (mut count, mut empty, mut changed) = (0, 0, 0);
    for case in cases().iter().filter(|case| case.status != 0) {
        let [tow, deviation, limit, interval] = case.writer;
        let variance = deviation * deviation;
        let solution = Solution {
            time: Time::from_gps_week(2200, tow).expect("a time"),
            position: EcefPosition::from_raw([6_378_137.0, 0.0, 0.0]),
            covariance: [
                [variance, 0.0, 0.0],
                [0.0, variance, 0.0],
                [0.0, 0.0, variance],
            ],
            clock_bias: 0.0,
            time_offsets: Vec::new(),
            status: SolutionStatus::Single,
            satellites: 0,
            age: None,
            ratio: None,
            raim_excluded: None,
            velocity: None,
        };
        let mut options = PosOptions::default();
        options.form = PosForm::Nmea;
        options.max_deviation = (limit > 0.0).then_some(limit);
        options.nmea_satellite_interval = interval;
        let mut writer = PosWriter::with_options(Vec::new(), None, &options).expect("a writer");
        writer
            .write_satellites(&solution, &case.satellites)
            .expect("written");
        let ours = String::from_utf8(writer.into_inner()).expect("text");
        assert_eq!(ours, without_360(&case.text, &mut changed), "{}", case.name);
        count += 1;
        empty += usize::from(ours.is_empty());
    }
    // The C text is empty for the three cases of the writer rules and for `no_satellite`.
    assert_eq!((count, empty, changed), (25, 4, 6));
}

/// Every epoch of the stored status file: ids by system, elevation, azimuth, signal
/// strength, counts and check sums. GSA names the first 12 used satellites of a group.
#[test]
fn status_values_give_the_sentences() {
    let epochs = parse_stat(&read_reference_text("rtk_multi_static.pos.stat"));
    let mut most_used = 0;
    for epoch in &epochs {
        let context = format!("week {} time {}", epoch.week, epoch.tow);
        let states: Vec<&StatSatellite> = epoch
            .satellites
            .iter()
            .filter(|state| state.frequency == 1)
            .collect();
        let satellites: Vec<NmeaSatellite> = states
            .iter()
            .map(|state| {
                NmeaSatellite::new(
                    state.satellite,
                    Some(state.azimuth.to_radians()),
                    Some(state.elevation.to_radians()),
                    Some(state.snr),
                    state.valid,
                )
            })
            .collect();
        let lines = fields(&gsa(true, &satellites));
        most_used = most_used.max(check_gsa(&context, &lines, &states));
        check_gsv(&context, &fields(&gsv(&satellites)), &states);
    }
    assert_eq!(epochs.len(), 120);
    assert!(most_used > 12, "the cut at 12 is not reached: {most_used}");
}

/// The sentences of one kind of the receiver, without the text between them.
fn receiver_sentences(log: &[u8], id: &str) -> Vec<Vec<String>> {
    let text = String::from_utf8_lossy(log);
    text.match_indices(&format!("$GP{id},"))
        .map(|(start, _)| {
            let line = text[start..].split("\r\n").next().expect("a line");
            fields(line).remove(0)
        })
        .collect()
}

/// Id, elevation, azimuth and signal strength of the GPS satellites of one GSV sentence.
fn views(line: &[String]) -> impl Iterator<Item = (i32, [String; 3])> + '_ {
    line[4..]
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|four| !four[0].is_empty())
        .map(|four| {
            let id = four[0].parse().expect("an id");
            (id, [four[1].clone(), four[2].clone(), four[3].clone()])
        })
        .filter(|(id, _)| *id <= 32)
}

/// The library and the receiver see the same sky: per epoch the same used satellites, the
/// same signal strengths, elevation and azimuth within 2 deg, the DOP values within 0.06.
#[test]
fn a_solved_log_agrees_with_the_sentences_of_the_receiver() {
    let log = std::fs::read(testdata("raw").join("ubx_20080526.ubx")).expect("stored log");
    let their_gsa = receiver_sentences(&log, "GSA");
    let mut their_gsv: Vec<BTreeMap<i32, [String; 3]>> = Vec::new();
    for line in receiver_sentences(&log, "GSV") {
        if line[2] == "1" {
            their_gsv.push(BTreeMap::new());
        }
        their_gsv
            .last_mut()
            .expect("a first sentence")
            .extend(views(&line));
    }
    let reference = testdata("reference");
    let epochs = read_obs_file(reference.join("ubx_20080526_304.obs"))
        .expect("stored observation file")
        .epochs;
    let nav = read_nav_file(reference.join("ubx_20080526_304.nav")).expect("navigation file");
    assert_eq!(
        (epochs.len(), their_gsa.len(), their_gsv.len()),
        (242, 242, 242)
    );

    let mut solver = Spp::new(convbin::options_of(&[System::Gps]));
    for (index, epoch) in epochs.iter().enumerate() {
        let context = format!("epoch {index}");
        let (_, states): (_, Vec<SppSatellite>) = solver
            .solve_with_satellites(epoch, &nav)
            .expect("a solution");
        let satellites: Vec<NmeaSatellite> = states.iter().map(NmeaSatellite::from).collect();

        let ours = fields(&gsa(true, &satellites));
        assert_eq!(ours.len(), 1, "{context}");
        let ids = |line: &[String]| {
            let mut ids: Vec<i32> = line[3..15]
                .iter()
                .filter(|field| !field.is_empty())
                .map(|field| field.parse().expect("an id"))
                .collect();
            ids.sort_unstable();
            ids
        };
        let theirs = &their_gsa[index];
        assert_eq!(ids(&ours[0]), ids(theirs), "{context}: used satellites");
        // PDOP, HDOP and VDOP.
        for (ours, theirs) in ours[0][15..18].iter().zip(&theirs[15..18]) {
            let difference = (number(ours) - number(theirs)).abs();
            assert!(difference <= 0.06, "{context}: DOP {difference}");
        }

        let mut seen = 0;
        for line in fields(&gsv(&satellites)) {
            for (id, [elevation, azimuth, strength]) in views(&line) {
                let theirs = &their_gsv[index][&id];
                let elevation = (number(&elevation) - number(&theirs[0])).abs();
                let azimuth =
                    (number(&azimuth) - number(&theirs[1]) + 180.0).rem_euclid(360.0) - 180.0;
                assert!(elevation <= 2.0, "{context}: {id}: elevation {elevation}");
                assert!(azimuth.abs() <= 2.0, "{context}: {id}: azimuth {azimuth}");
                assert_eq!(
                    number(&strength),
                    number(&theirs[2]),
                    "{context}: {id}: strength"
                );
                seen += 1;
            }
        }
        assert!(seen >= ids(theirs).len(), "{context}: satellites in view");
    }
}
