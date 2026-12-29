//! The tide displacement of a station against RTKLIB-EX.
//!
//! `testdata/reference/tides.txt` holds the values that the functions of RTKLIB-EX (commit
//! 62d4677, unchanged) gave for made-up and IGS Earth orientation records and made-up ocean
//! loading values (`testdata/reference/commands.txt`, section 73). Each line has a part:
//! the solid earth tide, ocean loading, the pole tide, or all of them.

mod common;

use common::{read_bytes, read_reference_text};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::earth::EarthOrientationTable;
use rtklib2_core::tides::{OceanLoading, TideOptions};
use rtklib2_core::time::Time;
use rtklib2_formats::blq::find_ocean_loading;
use rtklib2_formats::erp::read_erp;

/// Bound of a component of a displacement (m). With each sine, cosine, tangent and arc
/// function of RTKLIB-EX and each coordinate moved by up to a unit in the last place the
/// values moved by up to 8.9e-16 m.
const BOUND_M: f64 = 1e-12;

fn table(name: &str) -> EarthOrientationTable {
    if name == "-" {
        return EarthOrientationTable::default();
    }
    let records = read_erp(read_bytes(name).as_slice()).unwrap();
    assert!(!records.is_empty(), "{name}");
    EarthOrientationTable::try_new(records).unwrap()
}

fn loading(station: &str) -> Option<OceanLoading> {
    if station == "-" {
        return None;
    }
    let found = find_ocean_loading(read_bytes("tides/loading.blq").as_slice(), station).unwrap();
    Some(found.expect("station of the file"))
}

/// Compares one line with the parts that are on and gives the largest difference (m).
fn check_line(line: &str, parts_on: [bool; 3]) -> f64 {
    let words: Vec<&str> = line.split(' ').collect();
    let number = |i: usize| words[i].parse::<f64>().unwrap();
    let time = Time::from_parts(words[1].parse().unwrap(), number(2)).unwrap();
    let position = EcefPosition::from_raw([number(3), number(4), number(5)]);
    let mut tides = TideOptions::default();
    [tides.solid, tides.ocean, tides.pole] = parts_on;
    tides.earth_orientation = table(words[7]);
    let got = tides
        .displacement(time, position, loading(words[6]).as_ref())
        .into_array();
    let mut worst = 0.0_f64;
    for (got, column) in got.into_iter().zip(8..) {
        let difference = (got - number(column)).abs();
        assert!(difference <= BOUND_M, "{line}: {got:e}, {difference:e}");
        worst = worst.max(difference);
    }
    worst
}

/// Compares each line of one part and asserts their number.
fn check(part: &str, parts_on: [bool; 3], count: usize) {
    let text = read_reference_text("tides.txt");
    let mut lines = 0;
    let mut worst = 0.0_f64;
    for line in text.lines() {
        if !line.starts_with(&format!("{part} ")) {
            continue;
        }
        worst = worst.max(check_line(line, parts_on));
        lines += 1;
    }
    assert_eq!(lines, count, "{part}");
    eprintln!("{part}: {lines} lines, largest difference {worst:e} m");
}

#[test]
fn solid_tide() {
    check("solid", [true, false, false], 100);
}

#[test]
fn ocean_loading() {
    check("ocean", [false, true, false], 102);
}

#[test]
fn pole_tide() {
    check("pole", [false, false, true], 100);
}

#[test]
fn all_parts() {
    check("all", [true, true, true], 50);
}

/// KD-TD3: ocean loading at 1970-01-01 as the first call of a thread. A computation that
/// keeps its angles for the next call, and starts them at 0 for the time 0, fails here.
#[test]
fn ocean_loading_of_the_time_0_first_on_a_new_thread() {
    let text = read_reference_text("tides.txt");
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("ocean 0 0 "))
        .collect();
    assert_eq!(lines.len(), 2);
    for line in lines {
        let line = line.to_owned();
        std::thread::spawn(move || check_line(&line, [false, true, false]))
            .join()
            .expect("the values of the time 0");
    }
}
