//! Rules of the SP3 reader. Its values against RTKLIB-EX are checked in
//! `crates/rtklib2-formats/tests/precise_reference.rs`.
//!
//! Source of the expected values: the module documentation.

use super::*;
use rtklib2_core::time::CalendarFields;

const RECORD: &str = "PG05      1.000000      2.000000      3.000000      4.000000";

fn text(system: &str, lines: &[&str]) -> Vec<u8> {
    let head = format!("#cP2010  7  1\n%c G  cc {system}\n%f  1.2500000  1.025000000\n");
    (head + &lines.join("\n")).into_bytes()
}

fn epochs(system: &str, lines: &[&str]) -> Vec<OrbitEpoch> {
    read_sp3(text(system, lines).as_slice()).unwrap()
}

fn at(second: f64) -> Time {
    Time::from_calendar(CalendarFields::from_raw([
        2010.0, 7.0, 1.0, 0.0, 1.0, second,
    ]))
    .unwrap()
}

const EPOCH: &str = "*  2010  7  1  0  1  0.00000000";

#[test]
fn time_systems_are_moved_to_gps_time() {
    // UTC was 15 s behind GPS time in 2010.
    for (system, offset) in [
        ("GPS", 0.0),
        ("TAI", -19.0),
        ("BDT", 14.0),
        ("UTC", 15.0),
        ("GLO", 0.0),
        ("GAL", 0.0),
        ("ccc", 0.0),
    ] {
        let time = epochs(system, &[EPOCH, RECORD])[0].time;
        assert_eq!(time, at(0.0) + offset, "{system}");
    }
}

#[test]
fn a_text_with_another_first_line_gives_no_epoch() {
    let mut other = b"text\n".to_vec();
    other.extend(text("GPS", &[EPOCH, RECORD]));
    assert!(read_sp3(other.as_slice()).unwrap().is_empty());
    assert!(read_sp3(&b""[..]).unwrap().is_empty());
}

#[test]
fn records_that_do_not_count() {
    let long_record = format!("{RECORD}{}", " ".repeat(1_024));
    let long_epoch = format!("{EPOCH}{}", " ".repeat(1_024));
    let not_numbers = [
        "PG05      1.0000x0      2.000000      3.000000      4.000000",
        "PG05      1e308         2.000000      3.000000      1.000000",
    ];
    let read = epochs(
        "GPS",
        &[
            "*  no time",
            RECORD,
            EPOCH,
            &long_record,
            "PS20      1.000000      2.000000      3.000000      4.000000",
            "PG5x      1.000000      2.000000      3.000000      4.000000",
            not_numbers[0],
            not_numbers[1],
            &long_epoch,
            RECORD,
        ],
    );
    // A bad number and one that is too large make a missing value.
    assert_eq!(read.len(), 1);
    let records = &read[0].records;
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|r| r.position.is_none()));
    assert_eq!(records[0].clock, Some(4.0 * 1e-6));
}

#[test]
fn a_deviation_that_is_too_large_is_unknown() {
    let line = format!("{RECORD} 99 99 99 999");
    let text = format!("#cP\n%f    1.0E300      1.0E300\n{EPOCH}\n{line}\n");
    let read = read_sp3(text.as_bytes()).unwrap();
    let record = read[0].records[0];
    assert_eq!(record.position_std, [0.0; 3]);
    assert_eq!(record.clock_std, 0.0);
    assert!(record.position.is_some());
}

#[test]
fn the_text_ends_at_eof_and_a_cut_line_counts() {
    let other = "PG06      1.000000";
    let read = epochs("GPS", &[EPOCH, RECORD, other, "EOF", RECORD]);
    assert_eq!(read[0].records.len(), 2);
    assert_eq!(read[0].records[1].position, None);
}

#[test]
fn a_read_error_is_returned() {
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("broken"))
        }
    }
    let reader = std::io::BufReader::new(Broken);
    assert!(matches!(read_sp3(reader), Err(Error::Io(_))));
}

// The limit is on the bytes of the line without its end.
#[test]
fn a_line_of_1024_bytes_is_read_and_a_longer_one_is_left_out() {
    let padded = |length: usize| format!("{RECORD:<length$}\r\n");
    for (length, count) in [(1_024, 1), (1_025, 0)] {
        let line = padded(length);
        let read = epochs("GPS", &[EPOCH, &line]);
        assert_eq!(read.len(), count, "{length}");
    }
}
