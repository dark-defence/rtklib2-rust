//! Tests of the half-cycle correction of the converter (`ConvertOptions::half_cycle`,
//! C option `-halfc`), through `rtklib2_formats::convert`.
//!
//! Source of expected values: the files of the C program `convbin` for the public UBX
//! log and for a changed copy of it with loss of lock bytes put in
//! (`testdata/raw/ubx_20080526_halfc.ubx`; the script, the commands, the status lines and
//! the facts of each run are in section 26 of `testdata/reference/commands.txt`). The
//! tests give the library the options of each run; pass 1 and pass 2 write whole
//! observation files, and they are compared with the stored ones. The data is public: a
//! failure message names the line of the two texts. The unit tests of the single rules
//! are in `src/convert/halfc.rs`; they are no check against C output.
//!
//! One field of the C files is not expected from the library: where the receiver sent no
//! phase for a signal inside a resolved span, C writes 0.500 or -0.500 cycles and the
//! library writes no phase (known difference KD-CW4 of `rtklib2_formats::convert::write`).
//! The helper `without_phantom_phases` blanks these fields in the C text before the
//! compare, and the test of the helper shows that it blanks nothing else.

mod common;
mod convbin;

use convbin::without_phantom_phases;

/// The header of a made-up observation text: only the end label matters.
fn header() -> String {
    format!("{:60}END OF HEADER\n", "")
}

/// One observation field: the value right-aligned in 14 columns, the LLI digit and the
/// signal strength digit (blank for none).
fn field(value: &str, lli: char, strength: char) -> String {
    format!("{value:>14}{lli}{strength}")
}

/// A satellite line: the code and the fields.
fn line(code: &str, fields: &[String]) -> String {
    format!("{code}{}", fields.concat())
}

/// A text of one epoch.
fn text(satellites: &[String]) -> String {
    let mut text = header();
    text.push_str("> 2008 05 26 06 00 49.9990000  0 11\n");
    for satellite in satellites {
        text.push_str(satellite);
        text.push('\n');
    }
    text
}

/// A value of 0.500 or -0.500 over a blank value becomes 14 blanks and is counted; a 0.500
/// over a value stays; the digits of the LLI and the signal strength, the header and the
/// epoch line stay; a satellite line with no partner or with another length gives `None`.
#[test]
fn without_phantom_phases_blanks_only_a_value_over_no_value() {
    let blank = field("", ' ', ' ');
    let value = field("132292799.336", ' ', '7');
    let base = text(&[
        line("G26", &[blank.clone(), value.clone(), blank.clone()]),
        line("G05", &[field("", ' ', '5'), field("10.250", ' ', ' ')]),
    ]);
    let with_option = text(&[
        line(
            "G26",
            &[
                field("0.500", '1', ' '),
                value.clone(),
                field("-0.500", ' ', ' '),
            ],
        ),
        line("G05", &[field("0.500", ' ', '5'), field("0.500", ' ', ' ')]),
    ]);
    let expected = text(&[
        line("G26", &[field("", '1', ' '), value, blank.clone()]),
        line("G05", &[field("", ' ', '5'), field("0.500", ' ', ' ')]),
    ]);
    let (fixed, blanked) = without_phantom_phases(&with_option, &base).expect("a text");
    assert_eq!(fixed, expected);
    assert_eq!(blanked, 3);
    // A text equal to its base has nothing to blank.
    assert_eq!(
        without_phantom_phases(&base, &base),
        Some((base.clone(), 0))
    );
    // No partner: another satellite code, or another epoch line.
    let other = text(&[line("G27", &[field("", ' ', ' ')])]);
    assert_eq!(without_phantom_phases(&other, &base), None);
    let later = with_option.replace("49.9990000", "50.9990000");
    assert_eq!(without_phantom_phases(&later, &base), None);
    // Another length of a satellite line.
    let longer = text(&[line(
        "G05",
        &[
            field("", ' ', '5'),
            field("10.250", ' ', ' '),
            blank.clone(),
        ],
    )]);
    assert_eq!(without_phantom_phases(&longer, &base), None);
    // A text with no end of header.
    assert_eq!(without_phantom_phases("G05\n", &base), None);
}
