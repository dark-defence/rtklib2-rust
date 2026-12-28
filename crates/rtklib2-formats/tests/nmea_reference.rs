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
//! The bounds of the first source are those of the module `nmea_text`. The separation is the
//! value of the built-in geoid model at the position, as C, and is compared as text, as are
//! time, letters, quality, satellites, HDOP, age, station and line end, which come from
//! exact values. That the height of the engine agrees with C is checked in
//! `spp_reference.rs` with `POSITION_BOUND`.

mod common;
mod convbin;
mod nmea_text;

use common::{spp_gps_0759_epochs, spp_gps_0759_nav, testdata, written_solutions};
use nmea_text::{assert_sentence, c_lines};
use rtklib2_core::coord::{Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::spp::{Solution, SolutionStatus, SppOptions};
use rtklib2_core::time::CalendarFields;
use rtklib2_formats::nmea::{GgaFix, gga, gga_quality};

/// Number of solutions of the run: one GGA line each (the `.pos` file of the same run has 115
/// lines, `spp_reference.rs`).
const SOLUTIONS: usize = 115;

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
    let c_lines = c_lines("spp_gps_0759.nmea", "GGA");
    assert_eq!(c_lines.len(), SOLUTIONS);

    let solutions = written_solutions(convbin::run_spp(SppOptions::default(), &epochs, &nav));
    assert_eq!(solutions.len(), SOLUTIONS);

    for (index, (solution, c_line)) in solutions.iter().zip(&c_lines).enumerate() {
        assert_sentence(&format!("epoch {index}"), &gga(&fix_of(solution)), c_line);
    }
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
