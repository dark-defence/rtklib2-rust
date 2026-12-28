//! Unit tests of [`find_ocean_loading`] on made-up text. The expected values come from the
//! rules of the module documentation.

use super::*;

/// A row whose 11 numbers are `first`, `first` + 1, ...
fn row(first: usize) -> String {
    (first..first + CONSTITUENTS)
        .map(|v| format!(" {v}.5"))
        .collect::<String>()
        + "\n"
}

/// Six rows; the first number of row `r` is `100 * r + base`.
fn rows(base: usize) -> Vec<String> {
    (0..ROWS).map(|r| row(100 * r + base)).collect()
}

fn record(name: &str, base: usize) -> String {
    format!("  {name}\n{}", rows(base).concat())
}

fn find(text: &str, name: &str) -> Option<OceanLoading> {
    match find_ocean_loading(text.as_bytes(), name) {
        Ok(found) => found,
        Err(error) => panic!("{error}"),
    }
}

/// The first number of the first row: which record was read.
fn base(text: &str, name: &str) -> Option<f64> {
    find(text, name).map(|l| l.amplitudes_m[0][0] - 0.5)
}

#[test]
fn rows_go_to_components_and_phases_change_sign() {
    let loading = find(&record("ABC", 0), "abc").unwrap();
    for i in 0..CONSTITUENTS {
        for k in 0..3 {
            let amplitude = (100 * k + i) as f64 + 0.5;
            assert_eq!(loading.amplitudes_m[i][k], amplitude);
            assert_eq!(loading.phases_deg[i][k], -(amplitude + 300.0));
        }
    }
}

#[test]
fn names_of_station_lines() {
    let text = record("abcdefghijklmnopq more words", 1) + &record("SHORT", 2);
    assert_eq!(base(&text, "ABCDEFGHIJKLMNOP"), Some(1.0));
    assert_eq!(base(&text, "abcdefghijklmnopXYZ"), Some(1.0));
    assert_eq!(base(&text, "  short other"), Some(2.0));
    assert_eq!(base(&text, "more"), None);
    assert_eq!(base(&text, ""), None);
    assert_eq!(base(&text, "   "), None);
    // The name starts at column 3; a comment is no station line.
    let text = format!("$$SHORT\n{}", rows(9).concat()) + &record("SHORT", 2);
    assert_eq!(base(&text, "SHORT"), Some(2.0));
    assert_eq!(
        base(&record("SHORT", 3).replace("  SHORT", "XYSHORT"), "SHORT"),
        Some(3.0)
    );
    // The first whole record counts.
    let two = record("A", 4) + &record("A", 5);
    assert_eq!(base(&two, "A"), Some(4.0));
}

#[test]
fn comments_blank_lines_long_exponents_and_extra_words() {
    let mut lines = rows(7);
    lines.insert(2, "$$ comment\n\n \t\r\n".to_owned());
    lines[0] = lines[0].replace('\n', " words\r\n");
    lines[1] = lines[1].replace("107.5", "1.075D2");
    let text = format!("  A\n$$ {}\n{}", "x".repeat(2_000), lines.concat());
    assert_eq!(base(&text, "A"), Some(7.0));
    assert_eq!(find(&text, "A").unwrap().amplitudes_m[0][1], 107.5);
}

/// KD-OL1: a record with a missing or damaged line gives no value.
#[test]
fn damaged_records_give_no_value() {
    let whole = rows(1);
    let long = format!("{}{}\n", whole[0].trim_end(), " ".repeat(LINE_LIMIT));
    let damaged = [
        row(1).replace(" 11.5", ""),
        row(1).replace("11.5", "11.5x"),
        row(1).replace("11.5", "nan"),
        row(1).replace("11.5", "inf"),
        row(1).replace("11.5", "0x1A"),
        row(1).replace("5 3", "5-3"),
        "text\n".to_owned(),
        long,
    ];
    for bad in damaged {
        for place in [0, 5] {
            let mut lines = whole.clone();
            lines[place] = bad.clone();
            let text = format!("  A\n{}{}", lines.concat(), record("B", 2));
            assert_eq!(find(&text, "A"), None, "{bad}");
            assert_eq!(base(&text, "B"), Some(2.0), "{bad}");
        }
    }
    // Five rows before the next station: its rows do not fill the record.
    let short = format!("  A\n{}{}", whole[..5].concat(), record("B", 2));
    assert_eq!(find(&short, "A"), None);
    // The file ends inside the record.
    assert_eq!(find(&format!("  A\n{}", whole[..5].concat()), "A"), None);
    assert_eq!(find("  A\n", "A"), None);
}

#[test]
fn the_line_that_broke_a_record_can_start_one() {
    let start = format!("  A\n{}", rows(1)[..2].concat());
    let text = start.clone() + &record("A", 8);
    assert_eq!(base(&text, "A"), Some(8.0));
    // Also after several broken starts.
    let text = start.repeat(3) + "  A\n  A\n" + &record("A", 9);
    assert_eq!(base(&text, "A"), Some(9.0));
    // A later record of the station counts after a damaged one and another station.
    let text = start + "text\n" + &record("B", 2) + &record("A", 6);
    assert_eq!(base(&text, "A"), Some(6.0));
}

#[test]
fn a_read_error_is_returned() {
    struct Broken;
    impl std::io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("broken"))
        }
    }
    let result = find_ocean_loading(std::io::BufReader::new(Broken), "A");
    assert!(matches!(result, Err(Error::Io(_))));
}
