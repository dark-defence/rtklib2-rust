//! The search of an antenna by name. Expected entries follow from the names in the files
//! and the rule of the module `antex`; made texts stand for files that hold one name
//! before another.

mod common;

use common::testdata;
use rtklib2_formats::antex::{AntennaFile, AntennaMatch, read_antenna_file};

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
