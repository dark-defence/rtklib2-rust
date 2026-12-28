//! Rules of the clock reader. Its values against RTKLIB-EX are checked in
//! `crates/rtklib2-formats/tests/precise_reference.rs`.
//!
//! Source of the expected values: the documentation of the reader.

use super::*;
use rtklib2_core::time::{CalendarFields, Time};

const RECORD: &str =
    "AS G05  2010 07 01 00 01  0.000000  2    1.000000000000e-05  2.000000000000e-11";

fn head(version: &str) -> String {
    format!("{version:>9}{:11}C\n", "").replace('\n', "")
        + &format!("{:39}RINEX VERSION / TYPE\n", "")
}

fn file(system: Option<&str>, records: &[&str]) -> String {
    let mut text = head("3.00");
    if let Some(system) = system {
        text += &format!("{:<60}TIME SYSTEM ID\n", format!("   {system}"));
    }
    text += &format!("{:<60}END OF HEADER\n", "");
    text + &records.join("\n")
}

fn read(text: &str) -> Result<Vec<ClockEpoch>, Error> {
    read_clock(text.as_bytes())
}

fn at(second: f64) -> Time {
    Time::from_calendar(CalendarFields::from_raw([
        2010.0, 7.0, 1.0, 0.0, 1.0, second,
    ]))
    .unwrap()
}

#[test]
fn time_systems_are_moved_to_gps_time() {
    // UTC was 15 s behind GPS time in 2010.
    for (system, offset) in [
        (None, 0.0),
        (Some("GPS"), 0.0),
        (Some("TAI"), -19.0),
        (Some("BDT"), 14.0),
        (Some("UTC"), 15.0),
        (Some("GLO"), 0.0),
    ] {
        let epochs = read(&file(system, &[RECORD])).unwrap();
        assert_eq!(epochs[0].time, at(0.0) + offset, "{system:?}");
    }
}

#[test]
fn records_that_do_not_count_and_blank_values() {
    let epochs = read(&file(
        None,
        &[
            "AR ABPO 2010 07 01 00 00  0.000000  2    x",
            "AS X01  no time",
            "    continuation",
            "AS G05  2010 07 01 00 01  0.000000  0",
        ],
    ))
    .unwrap();
    assert_eq!(epochs.len(), 1);
    let record = epochs[0].records[0];
    assert_eq!((record.bias, record.std), (0.0, 0.0));
}

#[test]
fn errors_of_a_file() {
    let bad_record = |line: &str| {
        assert!(
            matches!(read(&file(None, &[line])), Err(Error::Record { .. })),
            "{line}"
        );
    };
    bad_record("AS G05  no time");
    bad_record(&RECORD.replace("1.0000", "1.00x0"));
    bad_record(&RECORD.replace("2.000000000000e-11", "2.000000000000e+99"));
    assert!(matches!(read(""), Err(Error::Header { .. })));
    assert!(matches!(read(&head("3.00")), Err(Error::Header { .. })));
    let end = format!("{:<60}END OF HEADER\n", "");
    assert!(matches!(read(&end), Err(Error::Header { .. })));
    let observation = file(None, &[]).replacen("C ", "O ", 1);
    assert!(matches!(
        read(&observation),
        Err(Error::WrongFileType { found: 'O' })
    ));
    let later = file(None, &[]).replacen("3.00", "4.00", 1);
    assert!(matches!(
        read(&later),
        Err(Error::UnsupportedVersion { .. })
    ));
}

#[test]
fn a_type_letter_in_column_21_counts_from_version_3_04() {
    let line = |version: &str, column: usize| {
        let mut first = format!("{version:>9}{:11}", "");
        first += &format!("{:>width$}", "C", width = column - 19);
        format!("{first:<60}RINEX VERSION / TYPE\n{:<60}END OF HEADER\n", "")
    };
    assert!(read(&line("3.04", 21)).is_ok());
    assert!(read(&line("3.04", 20)).is_ok());
    assert!(matches!(
        read(&line("3.02", 21)),
        Err(Error::WrongFileType { found: ' ' })
    ));
}
