//! The ionosphere values of the navigation messages (task RR-100): GPS, QZSS, Galileo and
//! BeiDou, against the lines `IONOSPHERIC CORR` of the 3.04 navigation file of the C
//! program `convbin`.
//!
//! The unit tests of the decoders (made-up words, scale factors of C) are in the modules
//! `navmsg::gps_lnav`, `navmsg::beidou` and `navmsg::galileo_inav`. This file holds the
//! parser of the ION header lines (template (e) of section 10 of
//! `testdata/reference/commands.txt`) with a test of it, and the local test that compares
//! the values of the decoders with the C file. The local test is ignored and stays silent
//! about data: it compares with `assert!` and an id, never with a macro that shows a value.

mod common;
mod convbin;
mod local_record;

use convbin::{NavValue, nav_value_matches, parse_nav_value};
use local_record::{
    ZEDF9P_20261205, local_file, quiet_panics, rinex3_nav_relative, ubx_log_relative,
};
use rtklib2_core::atmos::Klobuchar;
use rtklib2_formats::navmsg::NavEvent;

/// The label of an ION line of a 3.04 file (template (e); C `label2` of `out_iono_sys`,
/// `src/rinex.c:2610`).
const ION_LABEL: &str = "IONOSPHERIC CORR";

/// The digits of an ION value (C `outnavf_n(fp,ion[i*4+j],4)`, `src/rinex.c:2621`).
const ION_DIGITS: i32 = 4;

/// The number of values on a line of a Klobuchar set (C: `j<4`, `src/rinex.c:2619`).
const VALUES_PER_LINE: usize = 4;

/// One `IONOSPHERIC CORR` line: the first token (`GPSA`, `GPSB`, `GAL`, `QZSA`, `QZSB`,
/// `BDSA`, `BDSB`) and the values.
struct IonLine {
    system: String,
    values: Vec<NavValue>,
}

/// The ION lines of a 3.04 file. A line is split at blanks, not at columns, because a value
/// of 10 to the power n prints one digit more and moves the later columns (template (e)).
/// `None` when a value of a line does not parse.
fn ion_lines(text: &str) -> Option<Vec<IonLine>> {
    let mut lines = Vec::new();
    for line in text.lines().filter(|line| line.contains(ION_LABEL)) {
        let mut tokens = line.split_whitespace();
        let system = tokens.next()?.to_string();
        let mut values = Vec::new();
        for token in tokens {
            if token == ION_LABEL.split(' ').next()? {
                break;
            }
            values.push(parse_nav_value(token)?);
        }
        lines.push(IonLine { system, values });
    }
    Some(lines)
}

/// Whether the C writer prints the lines of a set: not when its norm is 0
/// (`if (norm(ion,n)<=0.0) return;`, `src/rinex.c:2614`).
fn is_written(values: &[f64]) -> bool {
    values.iter().any(|value| *value != 0.0)
}

/// Compares one system with the lines of the C file. `labels` are the first tokens of its
/// lines in order, `values` the Rust values (4 per label, or 3 for Galileo), `None` when the
/// decoder gave none. The lines exist if and only if the Rust value exists and is not all
/// zero; then each value matches within the print bound. Gives the number of lines compared,
/// or `None` on a failure (the caller turns it into an id).
fn compare_system(lines: &[IonLine], labels: &[&str], values: Option<&[f64]>) -> Option<usize> {
    let found: Vec<&IonLine> = lines
        .iter()
        .filter(|line| labels.contains(&line.system.as_str()))
        .collect();
    let Some(values) = values.filter(|values| is_written(values)) else {
        return found.is_empty().then_some(0);
    };
    if found.len() != labels.len() {
        return None;
    }
    for (index, label) in labels.iter().enumerate() {
        let line = found.iter().find(|line| line.system == *label)?;
        let start = index * VALUES_PER_LINE;
        let end = (start + VALUES_PER_LINE).min(values.len());
        let expected = values.get(start..end)?;
        if line.values.len() != expected.len() {
            return None;
        }
        for (x, printed) in expected.iter().zip(&line.values) {
            if !nav_value_matches(*x, printed, ION_DIGITS) {
                return None;
            }
        }
    }
    Some(found.len())
}

/// The eight values of a set in the order of C `ion[0-7]`: alpha, then beta.
fn klobuchar_values(set: &Klobuchar) -> Vec<f64> {
    set.alpha.iter().chain(&set.beta).copied().collect()
}

#[test]
fn ion_lines_are_split_at_blanks() {
    // Made up in the form of template (e): two Klobuchar lines, a Galileo line with 3
    // values, and a line that is no ION line. A value with a digit more (`.1000D+01` from a
    // rounded 0.99995) moves the label and the later columns.
    let text = "\
     3.04           N: GNSS NAV DATA    M: MIXED            RINEX VERSION / TYPE
GPSA   .1118D-07 -.7451D-08 -.5960D-07  .1192D-06       IONOSPHERIC CORR
GPSB   .9011D+05 -.6554D+05 -.1311D+06  .1000D+01 IONOSPHERIC CORR
GAL    .1500D+02  .2500D-01 -.1000D-02                  IONOSPHERIC CORR
";
    let lines = ion_lines(text).expect("the lines parse");
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].system, "GPSA");
    assert_eq!(lines[1].system, "GPSB");
    assert_eq!(lines[2].system, "GAL");
    assert_eq!(
        lines
            .iter()
            .map(|line| line.values.len())
            .collect::<Vec<_>>(),
        [4, 4, 3]
    );
    assert_eq!(lines[1].values[3].value, 1.0);
    assert_eq!(lines[1].values[3].exponent, 1);
    // A value that does not parse is an error, not a skipped value.
    assert!(ion_lines("GPSA   1118D-07 IONOSPHERIC CORR\n").is_none());
}

#[test]
fn a_system_matches_when_the_lines_and_the_values_agree() {
    let text = "\
GPSA   .1118D-07 -.7451D-08 -.5960D-07  .1192D-06       IONOSPHERIC CORR
GPSB   .9011D+05 -.6554D+05 -.1311D+06  .1000D+01       IONOSPHERIC CORR
GAL    .1500D+02  .2500D-01 -.1000D-02                  IONOSPHERIC CORR
";
    let lines = ion_lines(text).expect("the lines parse");
    let gps = [
        1.1180e-8, -7.451e-9, -5.960e-8, 1.192e-7, 9.011e4, -6.554e4, -1.311e5, 1.0,
    ];
    let labels = ["GPSA", "GPSB"];
    assert_eq!(compare_system(&lines, &labels, Some(&gps)), Some(2));
    // One value off by more than the print bound.
    let mut wrong = gps;
    wrong[5] = -6.56e4;
    assert_eq!(compare_system(&lines, &labels, Some(&wrong)), None);
    // No value from the decoder, but lines in the file.
    assert_eq!(compare_system(&lines, &labels, None), None);
    // All zero from the decoder: C writes no line, and the file has them.
    assert_eq!(compare_system(&lines, &labels, Some(&[0.0; 8])), None);
    // A value and no line.
    assert_eq!(compare_system(&lines, &["QZSA", "QZSB"], Some(&gps)), None);
    // No value and no line.
    assert_eq!(compare_system(&lines, &["QZSA", "QZSB"], None), Some(0));
    // Galileo: three values.
    assert_eq!(
        compare_system(&lines, &["GAL"], Some(&[15.0, 0.025, -0.001])),
        Some(1)
    );
}

/// Rule I1: the ionosphere values of the decoders are those of the ION lines of the
/// 3.04 navigation file of the C run 2 (`-v 3.04 -oi`). GPS is the last `Klobuchar` event,
/// QZSS the last `QzssKlobuchar`, BeiDou the last `BeiDouKlobuchar`, Galileo the value of
/// `SfrbxDecoder::galileo_ionosphere` at the end of the log (`ai` only). C writes the
/// header at the end of the log from the last stored values (`src/convrnx.c:917-933`). The
/// lines of a system exist if and only if the decoder gave values and one of the written
/// values is not 0 (`src/rinex.c:2614`, three Galileo values: `src/rinex.c:2636`).
#[test]
#[ignore = "local data (Q3)"]
fn local_nav_ionosphere_304() {
    quiet_panics();
    let folder = common::local_testdata_dir();
    let log_file = local_file(&folder, &ubx_log_relative(ZEDF9P_20261205));
    let nav_file = local_file(&folder, &rinex3_nav_relative(ZEDF9P_20261205));
    let log_bytes = std::fs::read(log_file);
    assert!(log_bytes.is_ok(), "I0 the log can be read");
    let nav_text = std::fs::read_to_string(nav_file);
    assert!(nav_text.is_ok(), "I0 the navigation file can be read");
    let lines = ion_lines(&nav_text.unwrap_or_default());
    assert!(lines.is_some(), "I0 the ION lines parse");
    let lines = lines.unwrap_or_default();
    let (log, decoder) = convbin::decode_ubx_log_with_state(&log_bytes.unwrap_or_default());

    let last = |pick: fn(&NavEvent) -> Option<&Klobuchar>| {
        log.nav.iter().rev().find_map(pick).map(klobuchar_values)
    };
    let gps = last(|event| match event {
        NavEvent::Klobuchar(set) => Some(set),
        _ => None,
    });
    let qzss = last(|event| match event {
        NavEvent::QzssKlobuchar(set) => Some(set),
        _ => None,
    });
    let beidou = last(|event| match event {
        NavEvent::BeiDouKlobuchar(set) => Some(set),
        _ => None,
    });
    let galileo = decoder.galileo_ionosphere().map(|ion| ion.ai);

    let gps_lines = compare_system(&lines, &["GPSA", "GPSB"], gps.as_deref());
    assert!(gps_lines.is_some(), "I1 GPS lines and values differ");
    let qzss_lines = compare_system(&lines, &["QZSA", "QZSB"], qzss.as_deref());
    assert!(qzss_lines.is_some(), "I2 QZSS lines and values differ");
    let beidou_lines = compare_system(&lines, &["BDSA", "BDSB"], beidou.as_deref());
    assert!(beidou_lines.is_some(), "I3 BeiDou lines and values differ");
    let galileo_lines = compare_system(&lines, &["GAL"], galileo.as_ref().map(|ai| &ai[..]));
    assert!(
        galileo_lines.is_some(),
        "I4 Galileo lines and values differ"
    );

    // Every ION line of the file belongs to a system that was compared: no line is left
    // over for a system that the test does not know.
    let compared = gps_lines.unwrap_or(0)
        + qzss_lines.unwrap_or(0)
        + beidou_lines.unwrap_or(0)
        + galileo_lines.unwrap_or(0);
    let known = ["GPSA", "GPSB", "QZSA", "QZSB", "BDSA", "BDSB", "GAL"];
    let in_file = lines
        .iter()
        .filter(|line| known.contains(&line.system.as_str()))
        .count();
    assert!(compared == in_file, "I6 a compared line is missing");
    assert!(compared > 0, "I7 no ION line was compared");
}
