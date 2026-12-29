//! Tests of the ANTEX reader with made text. Stored files are read by the integration
//! test `antenna_reference`. Line rules follow the format description ANTEX 1.4.

use super::*;
use rtklib2_core::time::CalendarFields;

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
            satellite: false,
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
fn a_satellite_antenna_is_never_a_receiver_antenna() {
    // A date that cannot be read makes the entry of a satellite broken.
    let date = labelled("  2015    13     1     0     0    0.0000000", "VALID FROM");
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
            antenna("BLOCK IIA", &field, &[date.as_str(), &bad].concat()),
            antenna("A               NONE", "", &good),
            labelled("", "START OF ANTENNA"),
            labelled(&format!("{:<20}{field}", "BLOCK IIA"), "TYPE / SERIAL NO"),
        ]
        .concat();
        let file = read(&text);
        let names: Vec<&str> = file.antennas.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["A               NONE"], "{serial}");
        assert!(file.satellites.is_empty(), "{serial}");
        // The broken entry and the one with no end of a satellite that the library has
        // are named; those above its numbers are left out without a note.
        let above = serial.starts_with("E5") || serial.starts_with("C5") || serial == "C60";
        let above = above || serial == "C61";
        assert_eq!(file.notes.len(), if above { 0 } else { 2 }, "{serial}");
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
            satellite: false,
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
            satellite: false,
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
            satellite: false,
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

/// A frequency section of a satellite antenna with a variation row of one value.
fn satellite_section(code: &str, offset: &str) -> String {
    section(code, offset, &row(1.0))
}

fn grid(step: &str) -> String {
    labelled(&format!("     0.0  14.0{step:>6}"), "ZEN1 / ZEN2 / DZEN")
}

#[test]
fn satellite_entries_keep_their_values_and_their_dates() {
    let body = [
        grid("1.0"),
        labelled("  2015     1     1     0     0    0.0000000", "VALID FROM"),
        labelled("  2015    12    31    23    59   59.9999999", "VALID UNTIL"),
        satellite_section("G01", "      1.00      2.00      3.00"),
        satellite_section("G02", "      4.00      5.00      6.00"),
        satellite_section("G05", "      7.00      8.00      9.00"),
    ]
    .concat();
    let file = read(&antenna("BLOCK IIF", "G01", &body));
    assert!(file.antennas.is_empty() && file.notes.is_empty());
    let [entry] = &file.satellites[..] else {
        panic!("one entry: {:?}", file.satellites);
    };
    assert_eq!(entry.satellite.to_string(), "G01");
    assert_eq!(entry.antenna.satellite_type, "BLOCK IIF");
    // North, east and up of the file are x, y and z.
    let offsets = entry.antenna.offsets.map(|o| o.map(|m| (m * 1e9).round()));
    assert_eq!(offsets, [[1e6, 2e6, 3e6], [4e6, 5e6, 6e6]]);
    for row in &entry.antenna.variations[..3] {
        assert!(row.iter().all(|&v| (v - 0.001).abs() < 1e-15), "{row:?}");
    }
    assert_eq!(entry.antenna.variations[3], [0.0; VARIATION_VALUES]);
    let from = entry.valid_from.map(Time::secs);
    let until = entry.valid_until.map(|t| (t.secs(), t.frac() > 0.999));
    assert_eq!(from, Some(1_420_070_400));
    assert_eq!(until, Some((1_451_606_399, true)));
}

#[test]
fn a_bad_satellite_entry_is_named_in_the_notes() {
    let offset = satellite_section("G01", "      1.00      2.00      3.00");
    for (first, kind) in [
        (
            labelled("  2015    13     1     0     0    0.0000000", "VALID FROM"),
            AntennaNoteKind::BadDate,
        ),
        (
            labelled("  2015     1     1", "VALID UNTIL"),
            AntennaNoteKind::BadDate,
        ),
        (
            satellite_section("G02", "      1.00       nan      3.00"),
            AntennaNoteKind::NotANumber,
        ),
    ] {
        let body = [first.as_str(), offset.as_str()].concat();
        let file = read(&antenna("BLOCK IIF", "G01", &body));
        assert!(file.satellites.is_empty(), "{kind:?}");
        let kinds: Vec<_> = file.notes.iter().map(|note| note.kind).collect();
        assert_eq!(kinds, [kind]);
        // A satellite above the numbers of the library is left out without a note.
        let file = read(&antenna("GALILEO-2", "E51", &body));
        assert_eq!(file, AntennaFile::default(), "{kind:?}");
    }
    let open = antenna("BLOCK IIF", "G01", &offset).replace("END OF ANTENNA", "COMMENT");
    let file = read(&open);
    assert!(file.satellites.is_empty());
    assert_eq!(file.notes[0].kind, AntennaNoteKind::Unfinished);
}

// Expected values: the offsets of the made-up entry; its variations belong to angles
// that the grid does not give (KD-AN3).
#[test]
fn a_satellite_entry_with_another_grid_keeps_its_offsets_only() {
    let offset = satellite_section("G01", "      1.00      2.00      3.00");
    for first in [
        grid("5.0"),
        grid("2.0"),
        grid("0.3"),
        grid("0.0"),
        grid("-0.5"),
        // 20 steps in a degree.
        grid("0.05"),
        labelled("     1.0  14.0   1.0", "ZEN1 / ZEN2 / DZEN"),
        labelled("     0.5  14.0   0.5", "ZEN1 / ZEN2 / DZEN"),
    ] {
        // Also with the grid line behind the values.
        for body in [format!("{first}{offset}"), format!("{offset}{first}")] {
            let file = read(&antenna("GALILEO-2", "G01", &body));
            let [entry] = &file.satellites[..] else {
                panic!("one entry: {:?}", file.satellites);
            };
            let up = (entry.antenna.offsets[0][2] * 1e9).round();
            assert_eq!(up, 3e6);
            let variations = entry.antenna.variations;
            assert_eq!(variations, SatelliteAntenna::default().variations);
            let [note] = &file.notes[..] else {
                panic!("one note: {:?}", file.notes);
            };
            assert_eq!(note.kind, AntennaNoteKind::OtherSatelliteGrid);
            assert!(note.to_string().starts_with("antenna variations left out"));
        }
    }
}

/// The numbers of a variation row; the number at the place `i` is `i + 0.5` mm. A short
/// row is filled with blanks up to the column of a label.
fn numbered_row(count: u32) -> String {
    let values: String = (0..count)
        .map(|i| format!("{:8.2}", f64::from(i) + 0.5))
        .collect();
    format!("{values:<52}")
}

// Expected values: the number that the made-up row holds at the angle of each whole
// degree, place `degree * n` for a step of 1/n degrees; the last number further on.
#[test]
fn a_satellite_grid_of_part_degrees_gives_the_values_at_whole_degrees() {
    for (step, n, count) in [
        ("1.0", 1, 15),
        ("1.0", 1, 25),
        ("0.5", 2, 1),
        // Ends at 14 degrees, at 14.5 degrees and at 18 degrees, and goes further.
        ("0.5", 2, 29),
        ("0.5", 2, 30),
        ("0.5", 2, 37),
        ("0.5", 2, 41),
        ("0.25", 4, 73),
        ("0.2", 5, 72),
        // The longest row that is used, 181 numbers.
        ("0.1", 10, 181),
    ] {
        let offset = "      1.00      2.00      3.00";
        let body = format!(
            "{}{}",
            grid(step),
            section("G01", offset, &numbered_row(count))
        );
        let file = read(&antenna("GALILEO-2", "G01", &body));
        assert_eq!(file.notes, [], "{step} {count}");
        let got = file.satellites[0].antenna.variations[0];
        for (degree, got) in (0_u32..).zip(got) {
            let place = (degree * n).min(count - 1);
            let want = (f64::from(place) + 0.5) * 1e-3;
            assert_eq!(got, want, "{step} {count}: {degree} degrees");
        }
    }
}

// Expected values: a row before the grid line has been read with a step of 1 degree,
// so only that step holds for it.
#[test]
fn a_grid_line_behind_a_row_holds_only_with_a_step_of_one_degree() {
    for (step, notes) in [("1.0", 0), ("0.5", 1)] {
        let offset = satellite_section("G01", "      1.00      2.00      3.00");
        let body = format!("{offset}{}", grid(step));
        let file = read(&antenna("GALILEO-2", "G01", &body));
        assert_eq!(file.notes.len(), notes, "{step}");
        let zero = file.satellites[0].antenna.variations == [[0.0; 19]; 4];
        assert_eq!(zero, notes == 1, "{step}");
    }
}

// Expected value: the kind of the note of a row with a text that is no number.
#[test]
fn a_bad_number_between_two_whole_degrees_is_named() {
    let bad = numbered_row(9).replace("1.50", "1.5x");
    let body = format!(
        "{}{}",
        grid("0.5"),
        section("G01", "      1.00      2.00      3.00", &bad)
    );
    let file = read(&antenna("GALILEO-2", "G01", &body));
    assert!(file.satellites.is_empty());
    assert_eq!(file.notes[0].kind, AntennaNoteKind::NotANumber);
}

// Expected values: the dates of the made-up entries; the rule of the first entry that
// holds is in the documentation of `satellite_antennas`.
#[test]
fn the_first_entry_that_holds_at_the_time_counts() {
    let entry = |name: &str, dates: &[(&str, &str)]| {
        let body: String = dates.iter().map(|(d, label)| labelled(d, label)).collect();
        antenna(name, "G01", &body)
    };
    let date = |year: u32| format!("  {year}     1     1     0     0    0.0000000");
    let (from, until) = ("VALID FROM", "VALID UNTIL");
    let file = read(
        &[
            entry("OLD", &[(&date(2000), from), (&date(2010), until)]),
            entry("NEW", &[(&date(2012), from)]),
            entry("LATE", &[(&date(2014), from)]),
        ]
        .concat(),
    );
    let at = |year: u32, seconds: f64| {
        let fields = [f64::from(year), 1.0, 1.0, 0.0, 0.0, seconds];
        let time = Time::from_calendar(CalendarFields::from_raw(fields)).unwrap();
        let chosen = file.satellite_antennas(time);
        chosen
            .into_iter()
            .map(|(_, a)| a.satellite_type)
            .collect::<String>()
    };
    for (year, seconds, want) in [
        (1999, 0.0, ""),
        (2000, 0.0, "OLD"),
        (2010, 0.0, "OLD"),
        (2010, 0.5, ""),
        (2012, 0.0, "NEW"),
        (2020, 0.0, "NEW"),
    ] {
        assert_eq!(at(year, seconds), want, "{year} {seconds}");
    }
}

// Expected values: the carrier of each frequency number (ANTEX 1.4) and the slot of
// that carrier in an observation.
#[test]
fn a_frequency_section_of_a_satellite_goes_to_the_slot_of_its_carrier() {
    let body = [
        satellite_section("C01", "      1.00      1.00      1.00"),
        satellite_section("C02", "      2.00      2.00      2.00"),
        // Another system than the satellite: not the B1I values, although the number
        // is the same.
        satellite_section("G02", "      4.00      4.00      4.00"),
        satellite_section("C07", "      7.00      7.00      7.00"),
        satellite_section("C08", "      8.00      8.00      8.00"),
        satellite_section("G01", "      9.00      9.00      9.00"),
    ]
    .concat();
    let file = read(&antenna("BEIDOU-3M", "C19", &body));
    let antenna = &file.satellites[0].antenna;
    let offsets = antenna.offsets.map(|o| (o[2] * 1e9).round());
    assert_eq!(offsets, [2e6, 7e6]);
    assert_eq!(antenna.variations[2..], [[0.0; VARIATION_VALUES]; 2]);
}
