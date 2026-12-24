//! Tests of the ANTEX reader with made text. Stored files are read by the integration
//! test `antenna_reference`. Line rules follow the format description ANTEX 1.4.

use super::*;

fn labelled(data: &str, label: &str) -> String {
    format!("{data:<60}{label}\n")
}

/// A frequency section with an offset (mm, north, east, up) and a variation row.
fn section(code: &str, offset: &str, variation: &str) -> String {
    [
        labelled(&format!("   {code}"), "START OF FREQUENCY"),
        labelled(offset, "NORTH / EAST / UP"),
        format!("   NOAZI{variation}\n"),
        labelled(&format!("   {code}"), "END OF FREQUENCY"),
    ]
    .concat()
}

fn antenna(name: &str, serial: &str, body: &str) -> String {
    [
        labelled("", "START OF ANTENNA"),
        labelled(&format!("{name:<20}{serial}"), "TYPE / SERIAL NO"),
        body.to_owned(),
        labelled("", "END OF ANTENNA"),
    ]
    .concat()
}

/// A variation row long enough to be read: `value` at each of 8 angles, 19 numbers
/// after the repeat of the last one.
fn row(value: f64) -> String {
    format!("{value:8.2}").repeat(8)
}

fn read(text: &str) -> AntennaFile {
    read_antex(text.as_bytes()).unwrap()
}

fn offset_mm(center: &PhaseCenter) -> [f64; 3] {
    center
        .offset
        .into_array()
        .map(|m| (m * 1e3 * 1e6).round() / 1e6)
}

#[test]
fn only_the_gps_sections_of_a_receiver_are_read() {
    let body = [
        section("G01", "      1.00      2.00      3.00", &row(1.0)),
        section("R01", "     11.00     12.00     13.00", &row(2.0)),
        section("E01", "     21.00     22.00     23.00", &row(3.0)),
        section("G05", "     31.00     32.00     33.00", &row(5.0)),
        labelled("   G01", "START OF FREQ RMS"),
        labelled("     41.00     42.00     43.00", "NORTH / EAST / UP"),
        labelled("   G01", "END OF FREQ RMS"),
    ]
    .concat();
    let file = read(&antenna("A               NONE", "", &body));
    let centers = &file.antennas[0].phase_centers;
    let slots: Vec<usize> = centers.iter().map(|c| c.slot).collect();
    assert_eq!(slots, [0, 2]);
    assert_eq!(offset_mm(&centers[0]), [2.0, 1.0, 3.0]);
    assert_eq!(offset_mm(&centers[1]), [32.0, 31.0, 33.0]);
    assert!((centers[0].variation[18] - 0.001).abs() < 1e-12);
    assert!((centers[1].variation[0] - 0.005).abs() < 1e-12);
}

#[test]
fn a_serial_number_does_not_make_a_receiver_a_satellite() {
    let body = [
        section("G01", "      1.00      2.00      3.00", &row(1.0)),
        section("R01", "     11.00     12.00     13.00", &row(2.0)),
    ]
    .concat();
    for serial in [
        "012", "123", "12A", "G1A", "A12", "5546", "L05", "G1", "G123",
    ] {
        let file = read(&antenna("A               NONE", serial, &body));
        let [antenna] = &file.antennas[..] else {
            panic!("{serial}: one receiver");
        };
        assert_eq!(antenna.serial, serial);
        let [center] = &antenna.phase_centers[..] else {
            panic!("{serial}: only the GPS section");
        };
        assert_eq!(offset_mm(center), [2.0, 1.0, 3.0], "{serial}");
    }
}

#[test]
fn another_zenith_grid_leaves_the_entry_out() {
    let body = section("G01", "      1.00      2.00      3.00", &row(1.0));
    let grid = |numbers: &str| {
        let line = labelled(numbers, "ZEN1 / ZEN2 / DZEN");
        antenna("A", "", &[line, body.clone()].concat())
    };
    for numbers in ["     0.0  90.0   2.5", "     5.0  90.0   5.0"] {
        let file = read(&grid(numbers));
        assert!(file.antennas.is_empty(), "{numbers}");
        let want = AntennaNote {
            line: 3,
            kind: AntennaNoteKind::OtherGrid,
        };
        assert_eq!(file.notes, [want], "{numbers}");
    }
    let file = read(&grid("     0.0  80.0   5.0"));
    assert_eq!(file.antennas.len(), 1);
    assert!(file.notes.is_empty());
    let file = read(&grid("     0.0  90.0"));
    assert_eq!(file.notes[0].kind, AntennaNoteKind::NotANumber);
}

#[test]
fn a_satellite_antenna_is_skipped_without_a_note() {
    let grid = labelled("     0.0  13.0   1.0", "ZEN1 / ZEN2 / DZEN");
    let bad = section("G01", "      NORTH     2.00      3.00", &row(1.0));
    let good = section("G01", "      1.00      2.00      3.00", &row(1.0));
    // E51 to C61 are above the satellite numbers of this library; S20 is the letter
    // of SBAS.
    for serial in [
        "G01", "R27", "J07", "I07", "E51", "E52", "C56", "C57", "C58", "C59", "C60", "C61", "S20",
    ] {
        // Columns 41 to 60 of a real file hold further numbers of the satellite.
        let numbers = match serial {
            "E51" => "E001      2005-051A",
            "C60" => "C229      2020-017A",
            _ => "",
        };
        let field = format!("{serial:<20}{numbers}");
        let text = [
            antenna("BLOCK IIA", &field, &[grid.as_str(), &bad].concat()),
            antenna("A               NONE", "", &good),
            labelled("", "START OF ANTENNA"),
            labelled(&format!("{:<20}{field}", "BLOCK IIA"), "TYPE / SERIAL NO"),
        ]
        .concat();
        let file = read(&text);
        let names: Vec<&str> = file.antennas.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["A               NONE"], "{serial}");
        assert!(file.notes.is_empty(), "{serial}");
    }
}

#[test]
fn a_bad_number_leaves_the_entry_out_and_the_next_one_is_read() {
    let good = section("G01", "      1.00      2.00      3.00", &row(1.0));
    let cases = [
        section("G01", "      NORTH     2.00      3.00", &row(1.0)),
        section("G01", "      1.00     1e400      3.00", &row(1.0)),
        section("G01", "      1.00      2.00", &row(1.0)),
        section(
            "G01",
            "      1.00      2.00      3.00",
            &[row(0.0), "       x".to_owned()].concat(),
        ),
        section("G01", "      1.00      2.00      3.00", &" ".repeat(60)),
    ];
    for (case, bad) in cases.iter().enumerate() {
        let first = antenna("BAD", "", bad);
        let text = [first.clone(), antenna("GOOD", "", &good)].concat();
        let file = read(&text);
        let names: Vec<&str> = file.antennas.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["GOOD"], "case {case}");
        // The offset row is line 4 of the text, the variation row line 5.
        let line = if case < 3 { 4 } else { 5 };
        let want = AntennaNote {
            line,
            kind: AntennaNoteKind::NotANumber,
        };
        assert_eq!(file.notes, [want], "case {case}");
    }
}

#[test]
fn an_entry_without_end_is_named() {
    let open = antenna("OPEN", "", "").replace(&labelled("", "END OF ANTENNA"), "");
    // At the next start and at the end of the file.
    let file = read(&[open.clone(), open].concat());
    assert!(file.antennas.is_empty());
    let lines: Vec<usize> = file.notes.iter().map(|n| n.line).collect();
    assert_eq!(lines, [3, 4]);
    let note = &file.notes[0];
    assert_eq!(note.kind, AntennaNoteKind::Unfinished);
    assert_eq!(
        note.to_string(),
        "antenna entry left out at line 3: the entry has no end"
    );
}

#[test]
fn line_ends_and_long_lines_do_not_matter() {
    let body = section("G01", "      1.00      2.00      3.00", &row(1.0));
    let text = antenna("A", "", &body);
    let long = format!("{}\n{text}{}", " ".repeat(5000), "x".repeat(5000));
    for other in [text.replace('\n', "\r\n"), long] {
        assert_eq!(read(&other), read(&text));
    }
    // A comment and a line that ends before the label column have no effect.
    let noise = [
        labelled("END OF ANTENNA", "COMMENT"),
        "END OF ANTENNA\n".to_owned(),
    ]
    .concat();
    let with_noise = text.replacen("\n", &format!("\n{noise}"), 1);
    assert_eq!(read(&with_noise), read(&text));
}

/// The six rows of an NGS entry: offsets 1, 2, 3 and 4, 5, 6, variations in order.
fn ngs_rows() -> [String; 6] {
    let row = |from: u32, count: u32| {
        let values: String = (from..from + count).map(|v| format!(" {v}.0")).collect();
        format!("{values}\n")
    };
    [
        row(1, 3),
        row(1, 10),
        row(11, 9),
        row(4, 3),
        row(21, 10),
        row(31, 9),
    ]
}

fn read_ngs_text(text: &str) -> AntennaFile {
    read_ngs(text.as_bytes()).unwrap()
}

#[test]
fn an_ngs_entry_has_two_slots() {
    let head = format!("{:61}|\n", "  [north]");
    let text = ["A    NONE\n", &head, &ngs_rows().concat()].concat();
    let file = read_ngs_text(&text);
    assert!(file.notes.is_empty());
    let antenna = &file.antennas[0];
    assert_eq!(antenna.name, "A    NONE");
    let [first, second] = &antenna.phase_centers[..] else {
        panic!("two slots");
    };
    assert_eq!((first.slot, second.slot), (0, 1));
    assert_eq!(offset_mm(first), [2.0, 1.0, 3.0]);
    assert_eq!(offset_mm(second), [5.0, 4.0, 6.0]);
    for (index, mm) in [(0, 1.0), (10, 11.0), (18, 19.0)] {
        assert!((first.variation[index] - mm * 1e-3).abs() < 1e-12);
        assert!((second.variation[index] - (mm + 20.0) * 1e-3).abs() < 1e-12);
    }
}

#[test]
fn a_bad_ngs_entry_is_named_and_the_next_one_is_read() {
    let good = ["GOOD\n", &ngs_rows().concat()].concat();
    let mut short = ngs_rows();
    short[2] = "    1.0 2.0 3.0 4.0 5.0 6.0 7.0 8.0\n".to_owned();
    let mut word = ngs_rows();
    word[0] = " 1.0 NORTH 3.0\n".to_owned();
    for (rows, line) in [(short, 4), (word, 2)] {
        let text = ["BAD\n", &rows.concat(), &good].concat();
        let file = read_ngs_text(&text);
        assert_eq!(file.antennas.len(), 1);
        let want = AntennaNote {
            line,
            kind: AntennaNoteKind::NotANumber,
        };
        assert_eq!(file.notes, [want]);
    }
    // Cut after two rows: at the next name, and at the end of the file.
    let cut = ["CUT\n", &ngs_rows()[..2].concat()].concat();
    let file = read_ngs_text(&[cut.clone(), good, cut].concat());
    assert_eq!(file.antennas.len(), 1);
    let want: Vec<AntennaNote> = [4, 13]
        .map(|line| AntennaNote {
            line,
            kind: AntennaNoteKind::Unfinished,
        })
        .to_vec();
    assert_eq!(file.notes, want);
}

#[test]
fn a_name_with_no_rows_gives_no_entry_and_no_note() {
    let text = [
        "HEAD\n   \n",
        "NONE\n",
        "ALSO\n",
        " \n 1.0 2.0 3.0\n",
        "LAST\n",
    ]
    .concat();
    assert_eq!(read_ngs_text(&text), AntennaFile::default());
}
