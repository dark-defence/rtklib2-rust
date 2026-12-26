//! GSA and GSV against the satellite lines of the stored status file of the run
//! `multi_static` of the C program (`rtk_multi_static.pos.stat`, commit 62d4677, five
//! systems). The program that writes this file does not write GSA or GSV, so the test builds
//! the sentences from these values and compares their fields with the values of the file.

mod common;

use std::collections::BTreeMap;

use common::{StatSatellite, parse_stat, read_reference_text};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_formats::nmea::{NmeaSatellite, gsa, gsv};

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
