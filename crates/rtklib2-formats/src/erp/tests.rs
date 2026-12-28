//! Unit tests of [`read_erp`] on made-up text. The expected values come from the rules of
//! the module documentation; TAI minus UTC is 36 s on 2016-12-31 and 37 s on 2017-01-01
//! (IERS Bulletin C).

use super::*;

const HEADER: &str = "  MJD X Y UT1-UTC LOD Xsig Ysig UTsig LODsig Nr Nf Nt Xrt Yrt\n";

fn read(text: &str) -> Vec<EarthOrientationRecord> {
    match read_erp(text.as_bytes()) {
        Ok(records) => records,
        Err(error) => panic!("{error}"),
    }
}

/// The records of the data lines after a version line and a header.
fn data(lines: &str) -> Vec<EarthOrientationRecord> {
    read(&format!("version 2\n{HEADER}{lines}"))
}

fn dates(records: &[EarthOrientationRecord]) -> Vec<f64> {
    records.iter().map(|r| r.mjd).collect()
}

fn ut1_of(text: &str) -> f64 {
    let records = read(text);
    assert_eq!(records.len(), 1, "{text}");
    records[0].ut1_utc
}

fn assert_near(value: f64, want: f64) {
    assert!((value - want).abs() < 1e-12, "{value} {want}");
}

#[test]
fn units_of_the_columns() {
    let records =
        data("56228.50 1000000 -2000000 10000000 20000000 4 5 0 8 0 0 0 3000000 4000000\n");
    let r = records[0];
    // One arc second in radians.
    let second = std::f64::consts::PI / 648_000.0;
    assert_eq!(r.mjd, 56228.5);
    assert_near(r.xp, second);
    assert_near(r.yp, -2.0 * second);
    assert_near(r.ut1_utc, 1.0);
    assert_near(r.lod, 2.0);
    assert_near(r.xp_rate, 3.0 * second);
    assert_near(r.yp_rate, 4.0 * second);
    // 12 columns: no rates.
    let r = data("56228.50 1 1 1 1 4 5 0 8 0 0 0\n")[0];
    assert_eq!((r.xp_rate, r.yp_rate), (0.0, 0.0));
}

#[test]
fn lines_that_give_records_and_lines_that_do_not() {
    // Nothing before the version line, nothing before the header.
    assert!(read(&format!("{HEADER}1 2 3 4 5\n")).is_empty());
    assert!(read("version 2\n1 2 3 4 5\n").is_empty());
    assert!(read("Version 2\nMJD\n1 2 3 4 5\n").is_empty());
    assert!(read("").is_empty());
    // A second version line asks for a header again.
    let two = format!("VERSION 2\n{HEADER}1 2 3 4 5\nversion 2\n2 2 3 4 5\n{HEADER}3 2 3 4 5\n");
    assert_eq!(dates(&read(&two)), [1.0, 3.0]);
    // Fewer than 5 numbers, a letter, no digit.
    assert!(data("1 2 3 4\n1 2 3 4 5 x\n1 2 3 4 5e1\n- + . \n\n1 2 3 4 nan\n").is_empty());
    // A lone sign ends the numbers; a sign starts a number; CR ends the checked part.
    let records = data("1 2 3 4 5 - 6\n2 2-3+4 5\r\n3 2 3 4\r5\n+4\t2 3 4 5\0 x\n5 2 3 4 - 5\n");
    assert_eq!(dates(&records), [1.0, 2.0, 3.0, 4.0]);
    assert_near(records[1].lod, 5e-7);
    assert!(records[1].yp < 0.0);
}

/// KD-ER1: the column name decides between UT1-UTC and UT1-TAI.
#[test]
fn the_column_name_says_which_time() {
    let line = "56228.50 1 1 3469742 1\n";
    let contains = format!("version 2\nThis file contains daily values\n{HEADER}{line}");
    assert_near(ut1_of(&contains), 0.3469742);

    let before = "version 2\nSOURCE: Xpole,Ypole,LOD\nMJD X Y UT1-TAI LOD\n";
    let tai = format!("{before}57753.50 1 1 -364080000 1\n");
    assert_near(ut1_of(&tai), -0.408);
    for name in ["UT1TAI", "ut1_tai", "Ut1-Tai"] {
        let text = format!("version 2\nMJD X Y {name}\n57754.50 1 1 -364090000 1\n");
        assert_near(ut1_of(&text), 0.591);
    }
    // The last name counts, in one line and over lines; a name after the first record
    // does not.
    for head in [
        "MJD UT1-TAI to UT1-UTC\n",
        "MJD UT1-TAI\nUT1UTC\n",
        "UT1_UTC\nMJD TAI\n",
    ] {
        assert_near(
            ut1_of(&format!("version 2\n{head}{line}UT1-TAI\n")),
            0.3469742,
        );
    }
    // No column name: the header line decides.
    let old = "version 2\nMJD in TAI\n57753.50 1 1 -364080000 1\n";
    assert_near(ut1_of(old), -0.408);
    // Each part decides for itself.
    let parts = format!("{tai}version 2\n{HEADER}{line}");
    assert_near(read(&parts)[1].ut1_utc, 0.3469742);
    // A date that no time can hold.
    assert!(read("version 2\nUT1-TAI\nMJD\n99999999999999999999 1 1 1 1\n").is_empty());
}

/// KD-ER2: long lines and bad numbers.
#[test]
fn long_lines_and_bad_numbers() {
    let long = |spaces: usize| format!("1 2 3 4 5{}\n2 2 3 4 5\n", " ".repeat(spaces));
    assert_eq!(dates(&data(&long(LINE_LIMIT - 9))), [1.0, 2.0]);
    assert_eq!(dates(&data(&long(LINE_LIMIT - 8))), [2.0]);
    // A piece of a long line gives no record.
    let tail = format!("{}1 2 3 4 5\n", " ".repeat(2_000));
    assert!(data(&tail).is_empty());
    // A number with two points, and one that is too large.
    assert!(data("1 2 3 4.5.6 7 8\n").is_empty());
    assert!(data(&format!("1 2 3 4 {}\n", "9".repeat(400))).is_empty());
    let after = data("1 2 3 4 5 6.7.8 9\n");
    assert_eq!(dates(&after), [1.0]);
}

#[test]
fn a_read_error_is_returned() {
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("broken"))
        }
    }
    let result = read_erp(std::io::BufReader::new(Broken));
    assert!(matches!(result, Err(Error::Io(_))));
}
