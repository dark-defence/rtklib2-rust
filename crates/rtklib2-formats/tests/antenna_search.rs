//! The search of an antenna by name. Expected entries follow from the names in the files
//! and the rule of the module `antex`; made texts stand for files that hold one name
//! before another.

mod common;

use common::testdata;
use rtklib2_core::coord::EnuVector;
use rtklib2_formats::antex::{
    AntennaFile, AntennaMatch, AntennaSetup, read_antenna_file, read_antex, read_ngs,
    set_up_antenna,
};
use rtklib2_formats::rinex::{ObsStation, read_obs_file};

fn stored(name: &str) -> AntennaFile {
    read_antenna_file(testdata(name)).unwrap()
}

/// The first 20 characters of the name of the entry that is found, blanks cut, and the
/// kind of the match.
fn found(file: &AntennaFile, name: &str) -> Option<(String, AntennaMatch)> {
    file.find(name).map(|(antenna, matched)| {
        let head: String = antenna.name.chars().take(20).collect();
        (head.trim_end().to_owned(), matched)
    })
}

fn exact(name: &str) -> Option<(String, AntennaMatch)> {
    Some((name.to_owned(), AntennaMatch::Exact))
}

fn other(name: &str) -> Option<(String, AntennaMatch)> {
    Some((name.to_owned(), AntennaMatch::OtherRadome))
}

#[test]
fn antex_names_are_found_by_type_and_radome() {
    let file = stored("antenna/igs14_cut.atx");
    for (name, want) in [
        ("ASH701945C_M    NONE", exact("ASH701945C_M    NONE")),
        ("ASH701945C_M    SCIT", exact("ASH701945C_M    SCIT")),
        ("ASH701945C_M    OLGA", other("ASH701945C_M    NONE")),
        ("  LEIAR25.R3 NONE extra", exact("LEIAR25.R3      NONE")),
        // The SCIS entry stands first in the file.
        ("TRM29659.00", exact("TRM29659.00     NONE")),
        ("TRM29659.00     UNAV", other("TRM29659.00     SCIS")),
        ("NOSUCH NONE", None),
        ("trm29659.00", None),
        ("TRM29659.0", None),
        ("", None),
        ("    ", None),
        ("BLOCK IIA", None),
    ] {
        assert_eq!(found(&file, name), want, "{name}");
    }
}

#[test]
fn a_blank_radome_of_an_ngs_file_is_none() {
    let file = stored("antenna/ngs_abs_cut.pcv");
    for name in ["TRM29659.00", "TRM29659.00 NONE"] {
        assert_eq!(found(&file, name), exact("TRM29659.00"), "{name}");
    }
}

fn labelled(data: &str, label: &str) -> String {
    format!("{data:<60}{label}\n")
}

/// An ANTEX antenna with one GPS L1 section, `up` in mm.
fn antex_entry(name: &str, up: &str) -> String {
    [
        labelled("", "START OF ANTENNA"),
        labelled(name, "TYPE / SERIAL NO"),
        labelled("   G01", "START OF FREQUENCY"),
        labelled(
            &format!("      0.00      0.00{up:>10}"),
            "NORTH / EAST / UP",
        ),
        labelled("   G01", "END OF FREQUENCY"),
        labelled("", "END OF ANTENNA"),
    ]
    .concat()
}

/// An NGS entry with the name line `name` and `up` (mm) for L1.
fn ngs_entry(name: &[u8], up: &str) -> Vec<u8> {
    let zeros = |count: usize| "   0.0".repeat(count);
    let rows = format!("   0.0   0.0  {up}\n{}\n{}\n", zeros(10), zeros(9));
    let mut entry = name.to_vec();
    entry.push(b'\n');
    entry.extend_from_slice(rows.repeat(2).as_bytes());
    entry
}

fn up_of(file: &AntennaFile, name: &str) -> Option<(f64, AntennaMatch)> {
    file.find(name)
        .map(|(antenna, matched)| (antenna.phase_centers[0].offset.up(), matched))
}

#[test]
fn a_longer_type_in_front_does_not_win() {
    let text = [
        antex_entry("STXS900A        NONE", "71.04"),
        antex_entry("STXS900         NONE", "70.06"),
    ]
    .concat();
    let file = read_antex(text.as_bytes()).unwrap();
    assert_eq!(
        up_of(&file, "STXS900 NONE"),
        Some((70.06 * 1e-3, AntennaMatch::Exact))
    );
    assert_eq!(up_of(&file, "STXS90 NONE"), None);

    let text = [
        ngs_entry(b"LEIAT504GG      NONE", "88.6"),
        ngs_entry(b"LEIAT504", "90.5"),
    ]
    .concat();
    let file = read_ngs(text.as_slice()).unwrap();
    for (name, matched) in [
        ("LEIAT504 NONE", AntennaMatch::Exact),
        ("LEIAT504 SCIS", AntennaMatch::OtherRadome),
    ] {
        assert_eq!(up_of(&file, name), Some((90.5 * 1e-3, matched)), "{name}");
    }
    assert_eq!(up_of(&file, "LEIAT50 NONE"), None);
}

// The name of an entry is cut to 20 characters, not bytes: a byte that is not UTF-8
// becomes one character of 3 bytes.
#[test]
fn an_entry_name_is_cut_by_characters() {
    let line = |columns_before: usize| {
        let mut name = format!("{:<columns_before$}", "LEIAT504").into_bytes();
        name.push(0xE9);
        name
    };
    for (columns_before, matched) in [(19, AntennaMatch::OtherRadome), (20, AntennaMatch::Exact)] {
        let file = read_ngs(ngs_entry(&line(columns_before), "1.0").as_slice()).unwrap();
        assert_eq!(
            up_of(&file, "LEIAT504"),
            Some((1e-3, matched)),
            "{columns_before}"
        );
    }
}

// The names and deltas of the two option files and the header of the first rover file.
#[test]
fn the_setup_takes_name_and_delta_from_the_option_or_the_header() {
    let file = stored("antenna/igs14_cut.atx");
    let header = read_obs_file(testdata("rinex/STR100AUS_R_20263000000_01H_30S_MO.rnx"))
        .unwrap()
        .station;
    let given = EnuVector::from_raw([1.0, 2.0, 3.0]);
    let summary = |setup: &AntennaSetup| {
        (
            setup.asked.clone(),
            setup.name.clone(),
            setup.matched,
            setup.antenna.delta.into_array(),
            setup.antenna.phase_centers.len(),
        )
    };
    let text = str::to_owned;
    let ash = "ASH701945C_M    NONE";
    let exact = Some(AntennaMatch::Exact);
    assert_eq!(
        summary(&set_up_antenna("*", given, &header, &file)),
        (text(ash), text(ash), exact, [0.0, 0.0, 0.004], 2)
    );
    let olga = "ASH701945C_M    OLGA";
    assert_eq!(
        summary(&set_up_antenna(olga, given, &header, &file)),
        (
            text(olga),
            text(ash),
            Some(AntennaMatch::OtherRadome),
            [1.0, 2.0, 3.0],
            2
        )
    );
    assert_eq!(
        summary(&set_up_antenna(
            "*",
            given,
            &header,
            &AntennaFile::default()
        )),
        (text(ash), text(""), None, [0.0, 0.0, 0.004], 0)
    );
    let no_header = ObsStation::default();
    assert_eq!(
        summary(&set_up_antenna("*", given, &no_header, &file)),
        (text(""), text(""), None, [0.0; 3], 0)
    );
}

// The header of the stored run `post_ant_name` of the C program RTKLIB-EX names the
// antenna that C used for each receiver, and the delta of the option file. The names
// and deltas below are those of its option file.
#[test]
fn names_and_deltas_agree_with_the_header_of_the_c_program() {
    let file = stored("antenna/igs14_cut.atx");
    let c = std::fs::read_to_string(testdata("reference/post_ant_name.pos")).unwrap();
    for (label, name, delta) in [
        ("% antenna1  : ", "CNTAT340        NONE", [0.01, -0.02, 1.5]),
        ("% antenna2  : ", "ASH701945C_M    OLGA", [0.03, 0.04, 0.1]),
    ] {
        let line = c.lines().find_map(|line| line.strip_prefix(label)).unwrap();
        let (c_name, c_delta) = line.split_once('(').unwrap();
        let c_delta: Vec<f64> = c_delta
            .trim_end_matches(')')
            .split_whitespace()
            .map(|number| number.parse().unwrap())
            .collect();
        let delta = EnuVector::from_raw(delta);
        let setup = set_up_antenna(name, delta, &ObsStation::default(), &file);
        assert_eq!(setup.name, c_name.trim_end(), "{label}");
        assert_eq!(setup.antenna.delta.into_array(), *c_delta, "{label}");
    }
}
