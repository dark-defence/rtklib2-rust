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
//! phase for a signal inside a span resolved with half a cycle added or subtracted, C
//! writes 0.500 or -0.500 cycles and the library writes no phase (known difference KD-CW4
//! of `rtklib2_formats::convert::write`). The helper `without_phantom_phases` blanks
//! these fields in the C text before the compare, and the test of the helper shows that
//! it blanks nothing else.
//!
//! The runs are on the public log (h1) and on the changed copy (c0 to c3); the options of
//! each are in section 26 of `testdata/reference/commands.txt`.

mod common;
mod convbin;

use convbin::{
    FileInput, at, line_of, obs_file_difference, run_options, stored_text, without_phantom_phases,
    written_files_of,
};
use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};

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

/// The helper of known difference KD-CW4 of `rtklib2_formats::convert::write`: a value of
/// 0.500 or -0.500 over a blank value becomes 14 blanks and is counted; a 0.500 over a
/// value stays; the digits of the LLI and the signal strength, the header and the epoch
/// line stay; a satellite line with no partner or with another length gives `None`.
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

/// The path text of the input of the runs on the public log, as the header comment `log:`
/// has it.
const LOG_NAME: &str = "testdata/raw/ubx_20080526.ubx";

/// The path text of the input of the runs on the changed copy.
const COPY_NAME: &str = "testdata/raw/ubx_20080526_halfc.ubx";

/// One run of `convbin` with its stored C file.
struct Run {
    name: &'static str,
    /// The input, as the path text of the run and the path under `testdata/raw`.
    input: (&'static str, &'static str),
    options: ConvertOptions,
    /// The stored C file of the run.
    stored: &'static str,
    /// The stored C file of the run without `-halfc`, when the run has fields of the
    /// known difference; `None` when the C file is compared as it is.
    base: Option<&'static str>,
    /// The number of fields of the known difference in the C file.
    phantoms: usize,
    /// `O=` of the status line: the epochs that pass 2 writes.
    epochs: usize,
}

/// The options of the runs with `-halfc`.
fn half_cycle_options() -> ConvertOptions {
    let mut options = run_options(304);
    options.half_cycle = true;
    options
}

/// Check against C: the observation file that pass 2 writes with `half_cycle` equals the
/// stored file of `convbin -halfc` for the public log (h1) and for the changed copy: c1
/// has the span states "added", "subtracted" and "kept" and the true slip (section 26 of
/// `commands.txt`); c2 has an end time before the flag that closes a span, and c3 an
/// interval that drops the epoch of that flag, so they show that pass 1 stops at the end
/// time and has no interval screen. c0 is the copy without the option. The C files with
/// `-halfc` equal the library file after `without_phantom_phases` with the C file of the
/// same run without `-halfc` as the base (the exception of known difference KD-CW4 of
/// `rtklib2_formats::convert::write`); the count of the blanked fields is checked too.
#[test]
fn public_half_cycles_equal_c() {
    let mut until = half_cycle_options();
    until.end = Some(at(6.0, 0.0, 54.999));
    let mut every = half_cycle_options();
    every.interval = Some(2.0);
    let copy = (COPY_NAME, "raw/ubx_20080526_halfc.ubx");
    let log = (LOG_NAME, "raw/ubx_20080526.ubx");
    let base = Some("ubx_20080526_halfc_base.obs");
    let runs = [
        Run {
            name: "h1",
            input: log,
            options: half_cycle_options(),
            stored: "ubx_20080526_304_halfc.obs",
            base: Some("ubx_20080526_304.obs"),
            phantoms: 0,
            epochs: 242,
        },
        Run {
            name: "c0",
            input: copy,
            options: run_options(304),
            stored: "ubx_20080526_halfc_base.obs",
            base: None,
            phantoms: 0,
            epochs: 26,
        },
        Run {
            name: "c1",
            input: copy,
            options: half_cycle_options(),
            stored: "ubx_20080526_halfc_304.obs",
            base,
            phantoms: 1,
            epochs: 26,
        },
        Run {
            name: "c2",
            input: copy,
            options: until,
            stored: "ubx_20080526_halfc_te.obs",
            base,
            phantoms: 0,
            epochs: 20,
        },
        Run {
            name: "c3",
            input: copy,
            options: every,
            stored: "ubx_20080526_halfc_ti.obs",
            base,
            phantoms: 1,
            epochs: 13,
        },
    ];
    for run in runs {
        let name = run.name;
        let input = FileInput {
            name: run.input.0.to_string(),
            path: common::testdata(run.input.1),
        };
        let inputs: [&dyn ConvertInput; 1] = [&input];
        let written = written_files_of(&inputs, InputFormat::Ubx, &run.options, &[], false);
        let stored = stored_text(run.stored);
        let expected = match run.base {
            Some(base) => {
                let (text, blanked) = without_phantom_phases(&stored, &stored_text(base))
                    .unwrap_or_else(|| panic!("{name}: the C files do not line up"));
                assert_eq!(blanked, run.phantoms, "{name} fields of the difference");
                text
            }
            None => stored,
        };
        let obs = &written.observation;
        if let Some((line, what)) = obs_file_difference(obs, &expected) {
            panic!(
                "{name} obs file: {what}, line {line}\nwritten: {}\nC:       {}",
                line_of(obs, line),
                line_of(&expected, line)
            );
        }
        assert_eq!(written.counts.observation, run.epochs, "{name} epoch count");
    }
}
