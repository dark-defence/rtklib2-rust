//! The one rule that compares a sentence of `rtklib2_formats::nmea` with a sentence of the
//! C program. A test file uses it as `mod common; mod nmea_text;`.
//!
//! Text fields are equal. Latitude, longitude and altitude pass through `sin`, `cos`,
//! `atan2` (engine) and a power function (C), so they are compared by a bound on every
//! host and build, never as text. All bounds there are print rounding: latitude and
//! longitude have the position bound of the single point check (`common::POSITION_BOUND`)
//! plus half a print step of `%010.7f`; the altitude has half a print step of each side
//! plus that bound. Speed and course are compared by one print step (0.01 knot, 0.01
//! deg), the angle of the error ellipse by one print step (0.001 deg), and the deviations
//! and axes by `DEVIATION_BOUND`. One step is right for the angle: the C program and the
//! library differ by the single precision of the covariance in C, at most 0.00008 deg in
//! the stored runs, so that two prints differ by one step at most.
//!
//! The files of a run are those of the C program with one changed function where the folder
//! `stable` has them ([`read_stable_or_original_text`]).

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use crate::common::{
    DEVIATION_BOUND, POSITION_BOUND, read_reference_text, read_stable_or_original_text,
};
use rtklib2_core::consts::RE_WGS84;

/// One print step of the speed and of the course, `%4.2f`.
const SPEED_STEP: f64 = 0.01;

/// One print step of the angle of the ellipse, `%.3f`.
const ANGLE_STEP: f64 = 0.001;

/// One print step of the minutes of latitude and longitude, `%010.7f`: 1e-7 arc minutes.
const MINUTE_STEP: f64 = 1e-7;

/// One print step of the altitude, `%.3f` (m).
const HEIGHT_STEP: f64 = 0.001;

/// Room for the binary form of two printed numbers that differ by one step.
const FLOAT_MARGIN: f64 = 1e-9;

/// The lines of the stored file `name` that start with `$GP<id>,`, each with its CR LF.
pub fn c_lines(name: &str, id: &str) -> Vec<String> {
    lines_of(&read_stable_or_original_text(name), id)
}

/// The same lines of the file of the unchanged C program.
pub fn original_c_lines(name: &str, id: &str) -> Vec<String> {
    lines_of(&read_reference_text(name), id)
}

fn lines_of(text: &str, id: &str) -> Vec<String> {
    let start = format!("$GP{id},");
    text.split_inclusive("\r\n")
        .filter(|line| line.starts_with(&start))
        .map(str::to_string)
        .collect()
}

/// The fields of a sentence without its check sum. Panics when the line has no CR LF or its
/// check sum is not the XOR of the bytes between `$` and `*`.
pub fn fields<'a>(context: &str, line: &'a str) -> Vec<&'a str> {
    let text = line.strip_suffix("\r\n").expect("CR LF");
    let (body, printed) = text.split_once('*').expect("star");
    let sum = body[1..].bytes().fold(0u8, |sum, byte| sum ^ byte);
    assert_eq!(format!("{sum:02X}"), printed, "{context}: check sum");
    body.split(',').collect()
}

fn number(context: &str, field: &str) -> f64 {
    field
        .parse()
        .unwrap_or_else(|_| panic!("{context}: {field:?} is not a number"))
}

/// `ddmm.mmmmmmm` or `dddmm.mmmmmmm`, with `digits` digits of degrees, in arc minutes.
fn arc_minutes(context: &str, field: &str, digits: usize) -> f64 {
    number(context, &field[..digits]) * 60.0 + number(context, &field[digits..])
}

/// Metres of one arc minute on a sphere of radius `RE_WGS84`.
fn metres_per_minute() -> f64 {
    RE_WGS84 * core::f64::consts::PI / (180.0 * 60.0)
}

/// Checks latitude (field `first`) and longitude (field `first + 2`) by the position bound.
fn assert_place(context: &str, ours: &[&str], c: &[&str], first: usize) {
    let latitude = arc_minutes(context, c[first], 2) / 60.0;
    for (field, digits, scale) in [(first, 2, 1.0), (first + 2, 3, latitude.to_radians().cos())] {
        let minutes =
            arc_minutes(context, ours[field], digits) - arc_minutes(context, c[field], digits);
        let metres = minutes.abs() * metres_per_minute() * scale;
        let bound = POSITION_BOUND + 0.5 * MINUTE_STEP * metres_per_minute();
        assert!(
            metres <= bound,
            "{context}: field {field}: {} against {}",
            ours[field],
            c[field]
        );
    }
}

/// Checks the fields `places` of both sentences by `bound`.
fn assert_near(context: &str, ours: &[&str], c: &[&str], places: &[usize], bound: f64) {
    for &field in places {
        let difference = (number(context, ours[field]) - number(context, c[field])).abs();
        assert!(
            difference <= bound,
            "{context}: field {field}: {} against {}",
            ours[field],
            c[field]
        );
    }
}

/// Checks the fields `places` of both sentences as text.
fn assert_equal(context: &str, ours: &[&str], c: &[&str], places: &[usize]) {
    for &field in places {
        assert_eq!(ours[field], c[field], "{context}: field {field}");
    }
}

/// The mode letter of an RMC sentence for the GGA quality of the same solution: the letter
/// of NMEA 0183 that `rtklib2_formats::nmea::RmcWriter::sentence` writes (known difference
/// KD-NM4).
pub fn mode_letter(quality: &str) -> &'static str {
    match quality {
        "1" => "A",
        "2" => "D",
        "3" => "P",
        "4" => "R",
        "5" => "F",
        other => panic!("quality {other:?}"),
    }
}

/// Metres per second of one knot.
pub const KNOT: f64 = 0.514_444_444;

/// Speed over ground (knots) of a velocity: its horizontal part, as
/// `rtklib2_formats::nmea::RmcWriter` takes it (known difference KD-NM5).
pub fn horizontal_knots(north: f64, east: f64) -> f64 {
    (north * north + east * east).sqrt() / KNOT
}

/// Columns of a solution line in degrees, counted after the two time fields: the standard
/// deviations north and east, the signed root of their covariance, and the velocity north,
/// east, up.
pub const SDN: usize = 5;
pub const SDE: usize = 6;
pub const SDNE: usize = 8;
pub const VELOCITY: usize = 13;

/// The numbers of the solution lines of a stored `.pos` file, without the two time fields.
pub fn pos_columns(name: &str) -> Vec<Vec<f64>> {
    columns_of(name, &read_stable_or_original_text(name))
}

/// The same numbers of the file of the unchanged C program.
pub fn original_pos_columns(name: &str) -> Vec<Vec<f64>> {
    columns_of(name, &read_reference_text(name))
}

fn columns_of(name: &str, text: &str) -> Vec<Vec<f64>> {
    text.lines()
        .filter(|line| !line.starts_with('%'))
        .map(|line| {
            line.split_whitespace()
                .skip(2)
                .map(|field| number(name, field))
                .collect()
        })
        .collect()
}

/// Half a print step of a deviation of a `.pos` file (m).
pub const HALF_DEVIATION_STEP: f64 = 0.000_05;

/// Semi-major and semi-minor axis (m) and angle of the semi-major axis from north (deg) of
/// the standard deviations north and east and the signed root of their covariance: the
/// eigenvalues of the symmetric 2x2 matrix in closed form. This is the source of the
/// expected values of the ellipse of `rtklib2_formats::nmea::gst` (known difference
/// KD-NM6).
pub fn closed_form_ellipse(sdn: f64, sde: f64, sdne: f64) -> [f64; 3] {
    let (north, east) = (sdn * sdn, sde * sde);
    let cross = sdne.signum() * sdne * sdne;
    let mean = (north + east) / 2.0;
    let half = (((north - east) / 2.0).powi(2) + cross * cross).sqrt();
    let angle = (2.0 * cross).atan2(north - east).to_degrees() / 2.0;
    [(mean + half).sqrt(), (mean - half).max(0.0).sqrt(), angle]
}

/// Which of axis, axis and angle of the printed `values` are a print of a number of the
/// range that the closed form gives when each of the three numbers `deviations` moves by
/// `half_width`. The ends of the range are rounded to the decimals of the sentence, as the
/// printed number is. An angle that differs by 180 degrees is the same axis.
pub fn in_ellipse_range(values: [f64; 3], deviations: [f64; 3], half_width: f64) -> [bool; 3] {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for corner in 0..8 {
        let moved = [0, 1, 2].map(|axis| {
            let side = if corner & (1 << axis) == 0 { -1.0 } else { 1.0 };
            deviations[axis] + side * half_width
        });
        let mut at_corner = closed_form_ellipse(moved[0], moved[1], moved[2]);
        at_corner[2] += ((values[2] - at_corner[2]) / 180.0).round() * 180.0;
        for field in 0..3 {
            low[field] = low[field].min(at_corner[field]);
            high[field] = high[field].max(at_corner[field]);
        }
    }
    // Decimals of the two axes and of the angle in GST.
    let print = |number: f64, field: usize| -> f64 {
        let decimals = if field == 2 { 3 } else { 4 };
        format!("{number:.decimals$}").parse().expect("a number")
    };
    [0, 1, 2].map(|field| {
        (print(low[field], field)..=print(high[field], field)).contains(&values[field])
    })
}

/// The axes and the angle of a GST sentence.
pub fn ellipse_of(context: &str, line: &str) -> [f64; 3] {
    let fields = fields(context, line);
    [3, 4, 5].map(|field| number(context, fields[field]))
}

/// Whether a GST sentence of the C program has the angle 0.000 and the deviations of
/// latitude and longitude as axes: the short way of nearly equal variances.
pub fn is_short_way(context: &str, c_line: &str) -> bool {
    let fields = fields(context, c_line);
    fields[5] == "0.000" && fields[3] == fields[6] && fields[4] == fields[7]
}

/// `line` with the fields at the given places replaced, and its check sum made again. A test
/// puts a value that is not the one of the C program into the C line with it.
pub fn with_fields(line: &str, changes: &[(usize, String)]) -> String {
    let mut fields: Vec<String> = fields("with_fields", line)
        .iter()
        .map(|field| field.to_string())
        .collect();
    for (place, value) in changes {
        fields[*place].clone_from(value);
    }
    let body = fields.join(",");
    let sum = body[1..].bytes().fold(0u8, |sum, byte| sum ^ byte);
    format!("{body}*{sum:02X}\r\n")
}

/// Compares our sentence with the sentence of the C program, both RMC, GGA or GST.
pub fn assert_sentence(context: &str, ours: &str, c_line: &str) {
    let ours = fields(context, ours);
    let c = fields(context, c_line);
    assert_eq!(ours.len(), c.len(), "{context}: field count of {c_line}");
    assert_eq!(ours[0], c[0], "{context}: id");
    match c[0] {
        "$GPRMC" => {
            assert_equal(context, &ours, &c, &[1, 2, 4, 6, 9, 10, 11, 12, 13]);
            assert_place(context, &ours, &c, 3);
            assert_near(context, &ours, &c, &[7, 8], SPEED_STEP + FLOAT_MARGIN);
        }
        "$GPGGA" => {
            assert_equal(context, &ours, &c, &[1, 3, 5, 6, 7, 8, 10, 11, 12, 13, 14]);
            assert_place(context, &ours, &c, 2);
            assert_near(context, &ours, &c, &[9], HEIGHT_STEP + POSITION_BOUND);
        }
        "$GPGST" => {
            assert_equal(context, &ours, &c, &[1, 2]);
            assert_near(context, &ours, &c, &[3, 4, 6, 7, 8], DEVIATION_BOUND);
            assert_near(context, &ours, &c, &[5], ANGLE_STEP + FLOAT_MARGIN);
        }
        other => panic!("{context}: no rule for {other}"),
    }
}
