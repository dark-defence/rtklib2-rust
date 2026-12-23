//! Tests of the reader of solution files on the stored output of RTKLIB-EX in
//! `testdata/reference/`. Expected numbers are computed from the text of the stored files
//! with 50-digit arithmetic, or are read from their columns.

use std::path::PathBuf;

use super::*;

/// The folder of the stored solution files.
fn stored() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/reference")
}

fn text(name: &str) -> Vec<u8> {
    std::fs::read(stored().join(format!("{name}.pos"))).expect("a stored file")
}

fn read_bytes(bytes: &[u8]) -> Result<SolutionFile, Failure> {
    read("x.pos".to_owned(), bytes, &Progress::default())
}

fn file(name: &str) -> SolutionFile {
    read_bytes(&text(name)).expect("a solution file")
}

/// The points of fix, float, corrected, single and other.
fn kinds(file: &SolutionFile) -> [usize; 5] {
    match &file.places {
        Places::Earth { points, .. } => SolutionKind::ALL.map(|kind| points.count(kind)),
        Places::FromBase(points) => {
            SolutionKind::ALL.map(|kind| points.iter().filter(|p| p.kind == kind).count())
        }
    }
}

// Lines of the file that are not empty and do not start with `%` are its solutions.
#[test]
fn every_stored_file_gives_a_point_for_each_solution_line() {
    let mut paths = Vec::new();
    let mut folders = vec![stored()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "pos") {
                paths.push(path);
            }
        }
    }
    let mut at_top = 0;
    for path in &paths {
        let bytes = std::fs::read(path).expect("a stored file");
        let lines = bytes
            .split(|&b| b == b'\n')
            .filter(|line| !line.trim_ascii().is_empty() && !line.starts_with(b"%"))
            .count();
        match read_bytes(&bytes) {
            Ok(read) => {
                assert_eq!(read.places.len(), lines, "{path:?}");
                assert_eq!(read.values.len(), lines, "{path:?}");
            }
            // One stored file has a header only.
            Err(failure) => {
                let none = Failure::Message("No solution lines.".to_owned());
                assert_eq!((failure, lines), (none, 0), "{path:?}");
            }
        }
        if path.parent() == Some(stored().as_path()) {
            at_top += lines;
        }
    }
    assert_eq!((paths.len(), at_top), (72, 5985));
}

// The counts of the quality column, the range of the column `ns` and the largest `ratio`.
#[test]
fn stored_files_give_their_kinds_satellites_ratio_and_base() {
    for (name, expected, satellites, ratio) in [
        ("rtk_gps_age", [0, 73, 0, 42, 0], (5.0, 7.0), 0.0),
        ("rtk_gps_ar_cont", [111, 4, 0, 0, 0], (5.0, 7.0), 419.1),
        ("rtk_multi_ar_cont", [118, 2, 0, 0, 0], (33.0, 37.0), 8.3),
        ("rtk_gps_kin", [0, 119, 1, 0, 0], (3.0, 7.0), 0.0),
    ] {
        let file = file(name);
        assert_eq!(kinds(&file), expected, "{name}");
        let ns = file.values.iter().map(|v| v.satellites);
        let range = (
            ns.clone().fold(f32::INFINITY, f32::min),
            ns.fold(f32::NEG_INFINITY, f32::max),
        );
        assert_eq!(range, satellites, "{name}");
        let largest = file.values.iter().map(|v| v.ratio).fold(0.0, f32::max);
        assert_eq!(largest, ratio, "{name}");
        assert!(file.base.is_some(), "{name}");
    }
}

#[test]
fn each_form_of_a_file_gives_its_kind_of_places() {
    let heights = |name| match file(name).places {
        Places::Earth { heights, .. } => Some(heights),
        Places::FromBase(_) => None,
    };
    assert_eq!(heights("pos_form_geoid"), Some(Heights::Geoid));
    assert_eq!(heights("pos_form_enu"), Some(Heights::Ellipsoid));
    assert_eq!(heights("pos_form_xyz"), Some(Heights::Ellipsoid));
    // The three columns after the time of each solution line.
    let written: Vec<[f64; 3]> = String::from_utf8(text("pos_form_enu_nobase"))
        .expect("text")
        .lines()
        .filter(|line| !line.starts_with('%'))
        .map(|line| {
            let mut fields = line.split_whitespace().skip(2);
            [(); 3].map(|()| {
                fields
                    .next()
                    .and_then(|f| f.parse().ok())
                    .expect("a number")
            })
        })
        .collect();
    let Places::FromBase(points) = file("pos_form_enu_nobase").places else {
        panic!("not from a base");
    };
    assert_eq!(written.len(), 5);
    assert_eq!(points.iter().map(|p| p.vector).collect::<Vec<_>>(), written);
}

// `spp_multi_str1` has 120 epochs 30 s apart; the column `age` of `pos_form_geoid` runs
// from -30.00 to 0.00.
#[test]
fn a_file_has_its_name_step_spread_and_ages() {
    let spp = file("spp_multi_str1");
    assert_eq!((spp.name.as_str(), spp.step_s), ("x.pos", Some(30.0)));
    let spread = spp.spread_m.expect("places on Earth");
    assert!((spread - 0.272199).abs() < 1e-6, "{spread}");
    assert_eq!(file("pos_form_enu_nobase").spread_m, None);
    let ages = file("pos_form_geoid").values;
    let oldest = ages.iter().map(|v| v.age_s).fold(0.0, f32::min);
    assert_eq!(oldest, -30.0);
}
