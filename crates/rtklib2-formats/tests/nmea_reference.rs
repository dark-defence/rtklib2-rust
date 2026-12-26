//! Comparison of the GGA writer of `rtklib2-formats` with the stored output of the C program
//! `rnx2rtkp -n` built from the reference commit.
//!
//! Source of the expected values: `testdata/reference/spp_gps_0759.nmea` (the GGA lines; run
//! `spp_gps_0759_nmea`, `testdata/reference/commands.txt`, section 18). The positions come
//! from the single point positioning that `spp_reference.rs` checks. The second source is
//! `testdata/reference/str2str_gga_points.txt` (13 GGA lines that the C program `str2str`
//! sends at fixed positions, section 66), compared byte for byte, and
//! `testdata/reference/str2str_gga_half_digits.txt` (8 lines of the same program at
//! positions whose arc minutes lie on half a print step, where the unit of the arc seconds
//! chooses the digit), compared byte for byte.
//!
//! The latitude, the longitude and the altitude pass through `sin`, `cos`, `atan2` (engine,
//! `ecef_to_geodetic`) and a power function (C), so they are compared by a bound on every
//! target and build, never as text. Bounds, all print rounding: an angle field has the
//! position bound of the single point check (`common::POSITION_BOUND`) plus half a print step
//! of `%010.7f`. The altitude has half a print step for the `%.3f` of C, half a print step
//! for that of the writer, and the position bound. That the height of the engine agrees with
//! C is checked in `spp_reference.rs` with `POSITION_BOUND`. The separation is the value of
//! the built-in geoid model at the position, as C, and is compared as text. Time, letters,
//! quality, satellites, HDOP, age, station and line end come from exact values and are
//! compared as text.

mod common;
mod convbin;

use common::{POSITION_BOUND, spp_gps_0759_epochs, spp_gps_0759_nav, testdata, written_solutions};
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::{Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::spp::{Solution, SolutionStatus, SppOptions};
use rtklib2_core::time::CalendarFields;
use rtklib2_formats::nmea::{GgaFix, gga, gga_quality};

/// Number of solutions of the run: one GGA line each (the `.pos` file of the same run has 115
/// lines, `spp_reference.rs`).
const SOLUTIONS: usize = 115;

/// One print step of the minutes of latitude and longitude, `%010.7f`: 1e-7 arc minutes.
const MINUTE_STEP: f64 = 1e-7;

/// One print step of the altitude and the separation, `%.3f` (m).
const HEIGHT_STEP: f64 = 0.001;

/// Metres of one arc minute of latitude on a sphere of radius `RE_WGS84`: the same scale as
/// the position bound of the single point check uses (`common::POSITION_BOUND`).
fn metres_per_minute() -> f64 {
    RE_WGS84 * core::f64::consts::PI / (180.0 * 60.0)
}

/// Bound of an angle field in metres: the position bound plus half the print step.
fn angle_bound() -> f64 {
    POSITION_BOUND + 0.5 * MINUTE_STEP * metres_per_minute()
}

/// Bound of the altitude (m): half a print step for the `%.3f` of C, half a print step for
/// ours, and the bound of the position.
const ALTITUDE_BOUND: f64 = HEIGHT_STEP + POSITION_BOUND;

/// The check sum of a line: XOR of the bytes between `$` and `*`, and the two hex digits after
/// `*`. Returns (computed, printed).
fn check_sum(line: &str) -> (String, String) {
    let star = line.find('*').expect("star");
    let sum = line[1..star].bytes().fold(0u8, |sum, byte| sum ^ byte);
    (format!("{sum:02X}"), line[star + 1..star + 3].to_string())
}

/// `ddmm.mmmmmmm` or `dddmm.mmmmmmm` to (whole degrees, minutes), with `degree_digits` digits
/// of degrees.
fn parse_angle(field: &str, degree_digits: usize) -> (f64, f64) {
    let degrees = field[..degree_digits].parse::<f64>().expect("degrees");
    let minutes = field[degree_digits..].parse::<f64>().expect("minutes");
    (degrees, minutes)
}

/// Difference of two angle fields in metres, along the meridian (`scale` 1) or the parallel
/// (`scale` the cosine of the latitude).
fn angle_difference(ours: &str, c: &str, degree_digits: usize, scale: f64) -> f64 {
    let (our_degrees, our_minutes) = parse_angle(ours, degree_digits);
    let (c_degrees, c_minutes) = parse_angle(c, degree_digits);
    let minutes = (our_degrees - c_degrees) * 60.0 + (our_minutes - c_minutes);
    minutes.abs() * metres_per_minute() * scale
}

/// The GGA lines of the stored C output, each with its CR LF.
fn c_gga_lines() -> Vec<String> {
    let path = testdata("reference").join("spp_gps_0759.nmea");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    text.split_inclusive("\r\n")
        .filter(|line| line.starts_with("$GPGGA,"))
        .map(str::to_string)
        .collect()
}

/// The GGA fix of a solution as a caller builds it: UTC from `Time::gps_to_utc`, the
/// geodetic position of `ecef_to_geodetic`, no own geoid separation. The fix comes from
/// `new` and the age is set by assignment.
fn fix_of(solution: &Solution) -> GgaFix {
    let utc = solution.time.gps_to_utc().to_calendar();
    let geodetic = ecef_to_geodetic(&solution.position);
    let mut fix = GgaFix::new(
        utc,
        geodetic.latitude_rad().to_degrees(),
        geodetic.longitude_rad().to_degrees(),
        geodetic.height_m(),
        gga_quality(solution.status),
        solution.satellites,
    );
    fix.age = solution.age;
    fix
}

/// Source: the 115 GGA lines of the stored C file.
#[test]
fn gga_lines_agree_with_the_c_program() {
    let epochs = spp_gps_0759_epochs();
    let nav = spp_gps_0759_nav();
    let c_lines = c_gga_lines();
    assert_eq!(c_lines.len(), SOLUTIONS);

    let solutions = written_solutions(convbin::run_spp(SppOptions::default(), &epochs, &nav));
    assert_eq!(solutions.len(), SOLUTIONS);

    let mut largest_latitude: f64 = 0.0;
    let mut largest_longitude: f64 = 0.0;
    let mut largest_altitude: f64 = 0.0;
    for (index, (solution, c_line)) in solutions.iter().zip(&c_lines).enumerate() {
        let fix = fix_of(solution);
        let line = gga(&fix);

        // Line end and check sum of both lines.
        assert!(
            line.ends_with("\r\n") && c_line.ends_with("\r\n"),
            "epoch {index}"
        );
        let (sum, printed) = check_sum(&line);
        assert_eq!(sum, printed, "epoch {index}: our check sum");
        let (c_sum, c_printed) = check_sum(c_line);
        assert_eq!(c_sum, c_printed, "epoch {index}: C check sum");

        let ours: Vec<&str> = line.trim_end().split(',').collect();
        let c: Vec<&str> = c_line.trim_end().split(',').collect();
        assert_eq!(ours.len(), c.len(), "epoch {index}: field count");
        // Text fields: talker, time, hemisphere letters, quality, satellites, HDOP, the
        // letters M, separation and age. The check sums can differ: the altitude and the
        // angle texts can differ in the last digit. So only the id before `*` is compared.
        for field in [0, 1, 3, 5, 6, 7, 8, 10, 11, 12, 13] {
            assert_eq!(ours[field], c[field], "epoch {index}: field {field}");
        }
        assert_eq!(
            ours[14].split('*').next(),
            c[14].split('*').next(),
            "epoch {index}: station"
        );

        // Latitude and longitude by bound. The parallel scale is the cosine of the latitude.
        let latitude = fix.latitude.to_radians();
        let latitude_difference = angle_difference(ours[2], c[2], 2, 1.0);
        let longitude_difference = angle_difference(ours[4], c[4], 3, latitude.cos());
        assert!(
            latitude_difference <= angle_bound(),
            "epoch {index}: latitude {} against {} ({latitude_difference} m)",
            ours[2],
            c[2]
        );
        assert!(
            longitude_difference <= angle_bound(),
            "epoch {index}: longitude {} against {} ({longitude_difference} m)",
            ours[4],
            c[4]
        );

        let our_altitude = ours[9].parse::<f64>().expect("our altitude");
        let c_altitude = c[9].parse::<f64>().expect("C altitude");
        let altitude_difference = (our_altitude - c_altitude).abs();
        assert!(
            altitude_difference <= ALTITUDE_BOUND,
            "epoch {index}: altitude {our_altitude} against {c_altitude}"
        );

        largest_latitude = largest_latitude.max(latitude_difference);
        largest_longitude = largest_longitude.max(longitude_difference);
        largest_altitude = largest_altitude.max(altitude_difference);
    }
    println!(
        "largest differences: latitude {largest_latitude:.3e} m, longitude {largest_longitude:.3e} m, altitude {largest_altitude:.3e} m"
    );
    println!(
        "bounds: angle {:.3e} m, altitude {ALTITUDE_BOUND:.3e} m",
        angle_bound()
    );
}

/// Positions of the stored run of `str2str` (latitude, longitude in degrees, height 100 m),
/// in the order of the lines: both sides of the equator and of Greenwich, longitude 180,
/// both poles and one position within a degree of each pole.
const POINTS: [[f64; 2]; 13] = [
    [35.27, 139.63],
    [35.27, -120.37],
    [-35.27, 149.13],
    [-35.27, -70.37],
    [0.0, 0.0],
    [51.48, -0.37],
    [-17.23, 179.63],
    [-17.23, -179.63],
    [-17.23, 180.0],
    [90.0, 0.0],
    [-90.0, 0.0],
    [89.63, -45.37],
    [-89.63, 45.37],
];

/// Positions of the second run of `str2str`: the arc minutes of latitude or longitude lie
/// on half a print step.
const HALF_DIGIT_POINTS: [[f64; 2]; 8] = [
    [-43.20948471416, -167.84453158836],
    [46.09181241583, 121.29148039476],
    [28.3022674897, -72.03219938917],
    [-55.0093600625, -127.92842029367],
    [-71.09495547458, 39.09798083417],
    [-37.4437344675, -48.02977427869],
    [-56.7493574303, -48.02633778251],
    [-1.11083858917, 156.22181273804],
];

/// Height of every position of both runs (m).
const POINT_HEIGHT: f64 = 100.0;

/// Satellites of the GGA request of `str2str`.
const POINT_SATELLITES: usize = 10;

/// Checks the GGA lines of the stored C file `name` at `points`, byte for byte. The time
/// field of each C line is the clock of the run; its date is not printed.
fn assert_points(name: &str, points: &[[f64; 2]]) {
    let path = testdata("reference").join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let c_lines: Vec<&str> = text.split_inclusive("\r\n").collect();
    assert_eq!(c_lines.len(), points.len(), "{name}");
    for (&[latitude, longitude], c_line) in points.iter().zip(c_lines) {
        let time = c_line.split(',').nth(1).expect("time field");
        let part = |from: usize, to: usize| time[from..to].parse::<f64>().expect("time");
        let utc = CalendarFields::from_raw([
            2026.0,
            12.0,
            26.0,
            part(0, 2),
            part(2, 4),
            part(4, time.len()),
        ]);
        let ecef = geodetic_to_ecef(&Geodetic::from_raw([
            latitude.to_radians(),
            longitude.to_radians(),
            POINT_HEIGHT,
        ]));
        let position = ecef_to_geodetic(&ecef);
        let fix = GgaFix::new(
            utc,
            position.latitude_rad().to_degrees(),
            position.longitude_rad().to_degrees(),
            position.height_m(),
            gga_quality(SolutionStatus::Single),
            POINT_SATELLITES,
        );
        assert_eq!(gga(&fix), c_line, "position {latitude} {longitude}");
    }
}

/// Source: the 13 and the 8 GGA lines of the stored C files.
#[test]
fn gga_lines_of_points_equal_those_of_c() {
    assert_points("str2str_gga_points.txt", &POINTS);
    assert_points("str2str_gga_half_digits.txt", &HALF_DIGIT_POINTS);
}
