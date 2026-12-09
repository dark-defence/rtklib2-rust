//! Comparison of the GGA writer of `rtklib2-formats` with the stored output of the C program
//! `rnx2rtkp -n` built from the reference commit.
//!
//! Source of the expected values: `testdata/reference/spp_gps_0759.nmea` (the GGA lines; run
//! `spp_gps_0759_nmea`, `testdata/reference/commands.txt`, section 18). The C call chain that
//! gives a line is `procpos` (`src/postpos.c`), `outsol` (`src/solution.c:1845`, its line 1853
//! calls `outsols`) and `outsols` (`src/solution.c:1725`, lines 1767-1769) with
//! `outnmea_gga` (`src/solution.c:1347`), `gpst2utc` (`src/rtkcmn.c:1914`), `ecef2pos` and
//! `deg2dms` (`src/rtkcmn.c:2088`). The positions come from the single point positioning that
//! `spp_reference.rs` checks.
//!
//! Rule E14 of epic RR-82: the latitude, the longitude and the altitude pass through `sin`,
//! `cos`, `atan2` (engine, `ecef_to_geodetic`) and `pow` (C `deg2dms`), so they are compared by
//! a bound on every target and build, never as text. Bounds, all print rounding: an angle field
//! has the position bound of the single point check (`common::POSITION_BOUND`) plus half a
//! print step of `%010.7f`. The altitude has 0.001 m plus half a print step: C prints the
//! altitude and the separation with `%.3f` (at most 0.5 mm each, 0.001 m together) and the
//! writer prints its altitude with `%.3f` (at most 0.5 mm more). That the height of the engine
//! agrees with C is checked in `spp_reference.rs` with `POSITION_BOUND`. Time, letters, quality,
//! satellites, HDOP, age, station and line end come from exact values and are compared as text.

mod common;

use common::{POSITION_BOUND, testdata};
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::ecef_to_geodetic;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_formats::nmea::{GgaFix, gga, gga_quality};
use rtklib2_formats::rinex::{read_nav_file, read_obs_file};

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

/// Bound of the altitude (m): the two `%.3f` prints of C (altitude and separation) give 0.001
/// together, and our `%.3f` print gives half a print step more.
const ALTITUDE_BOUND: f64 = 0.001 + 0.5 * HEIGHT_STEP;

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

fn stored_epochs() -> Vec<ObsEpoch> {
    read_obs_file(testdata("rinex").join("07590920.05o"))
        .expect("stored observation file")
        .epochs
}

fn stored_nav() -> Navigation {
    read_nav_file(testdata("rinex").join("07590920.05n")).expect("stored navigation file")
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
/// geodetic position of `ecef_to_geodetic`, no geoid separation. The fix comes from `new` and
/// the age is set by assignment (rule E12).
fn fix_of(solution: &Solution) -> GgaFix {
    let utc = solution.time.gps_to_utc().to_calendar();
    let geodetic = ecef_to_geodetic(&solution.position);
    let mut fix = GgaFix::new(
        utc,
        geodetic[0].to_degrees(),
        geodetic[1].to_degrees(),
        geodetic[2],
        gga_quality(solution.status),
        solution.satellites,
    );
    fix.age = solution.age;
    fix
}

/// Source: the 115 GGA lines of the stored C file. Outcome rule 2 of RR-37 (amendment A1).
#[test]
fn gga_lines_agree_with_the_c_program() {
    let epochs = stored_epochs();
    let nav = stored_nav();
    let c_lines = c_gga_lines();
    assert_eq!(c_lines.len(), SOLUTIONS);

    let mut spp = Spp::new(SppOptions::default());
    let solutions: Vec<Solution> = epochs
        .iter()
        .filter_map(|epoch| spp.solve(epoch, &nav).ok())
        .collect();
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
        // letters M and age. The check sums differ: altitude and separation differ (no
        // geoid) and the angle texts can differ in the last digit. So only the id before `*`
        // is compared.
        for field in [0, 1, 3, 5, 6, 7, 8, 10, 12, 13] {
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

        // Altitude: C altitude plus C separation is the height; ours has separation 0.
        let our_altitude = ours[9].parse::<f64>().expect("our altitude");
        let c_height =
            c[9].parse::<f64>().expect("C altitude") + c[11].parse::<f64>().expect("C separation");
        assert_eq!(ours[11], "0.000", "epoch {index}: our separation");
        let altitude_difference = (our_altitude - c_height).abs();
        assert!(
            altitude_difference <= ALTITUDE_BOUND,
            "epoch {index}: altitude {our_altitude} against {c_height}"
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
