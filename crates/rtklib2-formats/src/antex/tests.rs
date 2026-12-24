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
fn a_satellite_antenna_is_skipped_without_a_note() {
    let body = section("G01", "      NORTH     2.00      3.00", &row(1.0));
    let text = [
        antenna("BLOCK IIA", "G01", &body),
        labelled("", "START OF ANTENNA"),
        labelled("BLOCK IIA           R02", "TYPE / SERIAL NO"),
    ]
    .concat();
    assert_eq!(read(&text), AntennaFile::default());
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
