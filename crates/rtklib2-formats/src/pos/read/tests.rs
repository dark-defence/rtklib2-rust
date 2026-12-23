//! Unit tests of the reader on made-up lines: none of them is from a real file. Expected
//! values follow from the columns of the line and the rules of the module documentation.

use super::*;
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::time::CalendarFields;
use std::io::Read;

const LLH: &str = "%  GPST latitude(deg) longitude(deg) height(m) Q\n";
const XYZ: &str = "%  GPST x-ecef(m) y-ecef(m) z-ecef(m) Q\n";
const ENU: &str = "%  GPST e-baseline(m) n-baseline(m) u-baseline(m) Q\n";

/// Six deviations in file order, age, ratio, three velocity values, six deviations.
const REST: &str = "1.5 2.5 3.5 -4 5 -6 7 8 9 10 11 12 13 14 -15 16 -17";

fn read(text: &[u8]) -> Vec<Result<PosRecord, Error>> {
    PosReader::new(text).unwrap().collect()
}

fn record(header: &str, line: &str) -> PosRecord {
    let mut items = read(format!("{header}{line}\n").as_bytes());
    assert_eq!(items.len(), 1, "{items:?}");
    items.remove(0).unwrap()
}

/// Each item as `ok`, or as the kind, line and reason of its error.
fn kinds(text: &[u8]) -> Vec<String> {
    read(text)
        .into_iter()
        .map(|item| match item {
            Ok(_) => "ok".to_string(),
            Err(Error::Header { line, reason }) => format!("header {line} {reason}"),
            Err(Error::Record { line, reason }) => format!("record {line} {reason}"),
            Err(other) => format!("{other}"),
        })
        .collect()
}

#[test]
fn columns_go_to_the_axes_of_each_form() {
    let line = format!("100 5.5 1 2 3 5 9 {REST}");
    let deviations = |axes, cross| {
        Some(PosDeviations {
            axes,
            cross: Some(cross),
        })
    };
    let llh = record(LLH, &line);
    assert_eq!(llh.time, Time::from_gps_week(100, 5.5).unwrap());
    assert_eq!(llh.quality, Some(5));
    assert_eq!(llh.status(), Some(SolutionStatus::Single));
    assert_eq!(llh.satellites, Some(9));
    assert_eq!(
        llh.deviations,
        deviations([2.5, 1.5, 3.5], [-4.0, -6.0, 5.0])
    );
    assert_eq!((llh.age, llh.ratio), (Some(7.0), Some(8.0)));
    let velocity = llh.velocity.unwrap();
    assert_eq!(velocity.components, [10.0, 9.0, 11.0]);
    assert_eq!(
        velocity.deviations,
        deviations([13.0, 12.0, 14.0], [-15.0, -17.0, 16.0])
    );
    for header in [XYZ, ENU] {
        let other = record(header, &line);
        assert_eq!(
            other.deviations,
            deviations([1.5, 2.5, 3.5], [-4.0, 5.0, -6.0])
        );
        let velocity = other.velocity.unwrap();
        assert_eq!(velocity.components, [9.0, 10.0, 11.0]);
        assert_eq!(
            velocity.deviations,
            deviations([12.0, 13.0, 14.0], [-15.0, 16.0, -17.0])
        );
    }
    assert_eq!(
        record(XYZ, &line).position,
        PosPosition::Ecef(EcefPosition::from_raw([1.0, 2.0, 3.0]))
    );
    assert_eq!(
        record(ENU, &line).position,
        PosPosition::Baseline {
            vector: EnuVector::from_raw([1.0, 2.0, 3.0]),
            base: None
        }
    );
    assert_eq!(
        llh.position,
        PosPosition::Geodetic(Geodetic::from_raw([PI / 180.0, 2.0 * (PI / 180.0), 3.0]))
    );
}

const DMS: &str = "%  GPST latitude(d'\") longitude(d'\") height(m) Q\n";

/// Deviations in the order of the file, then age, ratio, velocity and its deviations, at a
/// place where ECEF x is up, y is east and z is north.
#[test]
fn a_solution_turns_north_east_up_to_ecef() {
    // sdn sde sdu sdne sdeu sdun = 1 2 3 -4 5 -6, so east, north, up covariances are
    // ee 4, nn 1, uu 9, en -16, nu -36, ue 25.
    let line = "100 5 0 0 0 4 7 1 2 3 -4 5 -6 1.5 2.5 1 2 3 1 2 3 -4 5 -6";
    let solution = record(LLH, line).to_solution().unwrap();
    let covariance = [[9.0, 25.0, -36.0], [25.0, 4.0, -16.0], [-36.0, -16.0, 1.0]];
    assert_eq!(solution.time, Time::from_gps_week(100, 5.0).unwrap());
    assert_eq!(solution.position.into_array(), [RE_WGS84, 0.0, 0.0]);
    assert_eq!(solution.covariance, covariance);
    assert_eq!(solution.status, SolutionStatus::Dgps);
    assert_eq!(solution.satellites, 7);
    assert_eq!((solution.age, solution.ratio), (Some(1.5), Some(2.5)));
    assert_eq!(solution.clock_bias, 0.0);
    assert!(solution.time_offsets.is_empty() && solution.raim_excluded.is_none());
    let velocity = solution.velocity.unwrap();
    assert_eq!(velocity.ecef, [3.0, 2.0, 1.0]);
    assert_eq!(velocity.covariance, covariance);
    assert_eq!(velocity.clock_drift, None);
}

#[test]
fn a_solution_of_an_xyz_line_keeps_its_axes() {
    let line = "100 5 1 2 3 1 7 1 2 3 -4 5 -6 1.5 2.5 4 5 6 1 2 3 -4 5 -6";
    let solution = record(XYZ, line).to_solution().unwrap();
    let covariance = [[1.0, -16.0, -36.0], [-16.0, 4.0, 25.0], [-36.0, 25.0, 9.0]];
    assert_eq!(solution.position.into_array(), [1.0, 2.0, 3.0]);
    assert_eq!(solution.covariance, covariance);
    let velocity = solution.velocity.unwrap();
    assert_eq!(velocity.ecef, [4.0, 5.0, 6.0]);
    assert_eq!(velocity.covariance, covariance);
}

#[test]
fn a_solution_of_a_baseline_turns_at_the_base() {
    // The base is at latitude, longitude and height zero. The vector is so long that
    // the axes at the rover would be other ones.
    let header = format!("% ref pos : 0 0 0\n{ENU}");
    let line = "100 5 1000000 2 3 1 7 2 1 3 -4 -6 5 1.5 2.5 2 1 3 2 1 3 -4 -6 5";
    let solution = record(&header, line).to_solution().unwrap();
    let covariance = [[9.0, 25.0, -36.0], [25.0, 4.0, -16.0], [-36.0, -16.0, 1.0]];
    assert_eq!(
        solution.position.into_array(),
        [RE_WGS84 + 3.0, 1_000_000.0, 2.0]
    );
    assert_eq!(solution.covariance, covariance);
    let velocity = solution.velocity.unwrap();
    assert_eq!(velocity.ecef, [3.0, 2.0, 1.0]);
    assert_eq!(velocity.covariance, covariance);
}

#[test]
fn a_solution_of_a_short_line_has_zero_covariance() {
    let solution = record(XYZ, "100 5 1 2 3 5").to_solution().unwrap();
    assert_eq!(solution.covariance, [[0.0; 3]; 3]);
    assert_eq!((solution.satellites, solution.age), (0, None));
    assert_eq!((solution.ratio, solution.velocity), (None, None));
    // Three deviations with no roots: no cross terms.
    let diagonal = [[1.0, 0.0, 0.0], [0.0, 4.0, 0.0], [0.0, 0.0, 9.0]];
    let solution = record(XYZ, "100 5 1 2 3 5 7 1 2 3").to_solution().unwrap();
    assert_eq!(solution.covariance, diagonal);
    let line = "100 5 1 2 3 5 7 1 2 3 0 0 0 0 0 4 5 6 1 2 3";
    let solution = record(XYZ, line).to_solution().unwrap();
    assert_eq!(solution.velocity.unwrap().covariance, diagonal);
    // A velocity with no deviations.
    let solution = record(XYZ, "100 5 1 2 3 5 7 1 2 3 0 0 0 0 0 4 5 6")
        .to_solution()
        .unwrap();
    assert_eq!(solution.velocity.unwrap().covariance, [[0.0; 3]; 3]);
}

#[test]
fn a_record_with_too_little_gives_no_solution() {
    for line in ["100 5 1 2 3", "100 5 1 2 3 0", "100 5 1 2 3 7"] {
        assert_eq!(record(XYZ, line).to_solution(), None, "{line}");
    }
    assert_eq!(record(ENU, "100 5 1 2 3 1").to_solution(), None);
    let geoid = format!("% (lat/lon/height=WGS84/geodetic)\n{LLH}");
    assert_eq!(record(&geoid, "100 5 1 2 3 1").to_solution(), None);
}

#[test]
fn minus_zero_degrees_are_south_and_west() {
    let line = "100 5 -0 07 30.00000 -0 07 30.00000 3 1";
    // 7 minutes 30 seconds are 0.125 degrees.
    let angle = -0.125 * (PI / 180.0);
    assert_eq!(
        record(DMS, line).position,
        PosPosition::Geodetic(Geodetic::from_raw([angle, angle, 3.0]))
    );
    let base = format!("% ref pos : -0 07 30 -0 07 30 3\n{ENU}");
    let reader = PosReader::new(base.as_bytes()).unwrap();
    let decimal = format!("% ref pos : -0.125 -0.125 3\n{ENU}");
    assert_eq!(
        reader.base_position(),
        PosReader::new(decimal.as_bytes()).unwrap().base_position()
    );
    assert!(reader.base_position().is_some());
    for line in [
        "100 5 1.5 0 0 1 0 0 3",
        "100 5 1 60 0 1 0 0 3",
        "100 5 1 0 -1 1 0 0 3",
        "100 5 1 0 0 1 0 0",
        "100 5 1 0 x 1 0 0 3",
    ] {
        let kind = kinds(format!("{DMS}{line}\n").as_bytes());
        assert_eq!(kind, [format!("record 2 {REASON_POSITION}")], "{line}");
    }
}

fn calendar(numbers: [f64; 6]) -> Time {
    Time::from_calendar(CalendarFields::from_raw(numbers)).unwrap()
}

#[test]
fn week_and_calendar_lines_mix_and_the_label_gives_the_zone() {
    // Week 1316 starts at 2005-03-27 00:00:00; 518400 s later is 2005-04-02 00:00:00.
    let gps = calendar([2005.0, 4.0, 2.0, 0.0, 0.0, 0.0]);
    let week = "1316 518400 1 2 3";
    for (header, lines) in [
        (
            LLH.to_string(),
            [
                week,
                "2005/04/02 00:00:00.000 1 2 3",
                "05/04/02 00:00:00 1 2 3",
            ],
        ),
        // GPS time was 13 s ahead of UTC in 2005, Japan 9 hours ahead of UTC.
        (
            LLH.replace("GPST", "UTC "),
            [
                "1316 518387 1 2 3",
                "2005/04/01 23:59:47 1 2 3",
                "05/04/01 23:59:47 1 2 3",
            ],
        ),
        (
            LLH.replace("GPST", "JST "),
            [
                "1316 550787 1 2 3",
                "2005/04/02 08:59:47 1 2 3",
                "05/04/02 08:59:47 1 2 3",
            ],
        ),
    ] {
        for line in lines {
            assert_eq!(record(&header, line).time, gps, "{header}{line}");
        }
    }
    let comma = LLH.replace(" longitude", ",longitude");
    for line in [
        "2005/04/02 00:00:00.000,1,2,3",
        "2005/04/02   00:00:00,1,2,3",
    ] {
        assert_eq!(record(&comma, line).time, gps, "{line}");
    }
    let kind = kinds(format!("{comma}2005/04/02,00:00:00,1,2,3\n").as_bytes());
    assert_eq!(kind, [format!("record 2 {REASON_CALENDAR}")]);
}

#[test]
fn an_unknown_time_label_is_one_error_and_gps_time() {
    let header = LLH.replace("GPST", "TAI ");
    let text = format!("% ref pos : 1 2\n{header}100 5 1 2 3\n");
    assert_eq!(
        kinds(text.as_bytes()),
        [
            format!("header 1 {REASON_BASE}"),
            format!("header 2 {REASON_TIME_SYSTEM}"),
            "ok".to_string()
        ]
    );
    let record = read(text.as_bytes()).pop().unwrap().unwrap();
    assert_eq!(record.time, Time::from_gps_week(100, 5.0).unwrap());
}

#[test]
fn the_legend_word_geodetic_means_heights_above_the_geoid() {
    let legend = "% ref pos : 0 90 0\n% (lat/lon/height=WGS84/geodetic,Q=1:fix)\n";
    let above = PosPosition::AboveGeoid {
        latitude_rad: PI / 180.0,
        longitude_rad: 2.0 * (PI / 180.0),
        height_m: 3.0,
    };
    let text = format!("{legend}{LLH}100 5 1 2 3\n{LLH}100 5 1 2 3\n");
    let mut reader = PosReader::new(text.as_bytes()).unwrap();
    // The base station height is never above the geoid.
    let [x, _, z] = reader.base_position().unwrap().into_array();
    assert!(x.abs() < 1e-6 && z.abs() < 1e-6);
    assert_eq!(reader.next().unwrap().unwrap().position, above);
    // The legend belongs to the first column line only.
    assert!(matches!(
        reader.next().unwrap().unwrap().position,
        PosPosition::Geodetic(_)
    ));
    // A legend with no column line after it.
    let text = format!("{legend}100 5 1 2 3\n");
    let items = read(text.as_bytes());
    assert_eq!(items[1].as_ref().unwrap().position, above);
}

#[test]
fn a_column_line_counts_after_more_than_100_header_lines() {
    let text = format!(
        "{}{XYZ}100 5 1 2 3\n",
        "% inp file  : made up\n".repeat(150)
    );
    let items = read(text.as_bytes());
    assert_eq!(items.len(), 1);
    assert!(matches!(
        items[0].as_ref().unwrap().position,
        PosPosition::Ecef(_)
    ));
}

#[test]
fn a_line_may_end_after_each_group() {
    let full = format!("100 5 1 2 3 1 4 {REST}");
    let all: Vec<&str> = full.split(' ').collect();
    // Numbers of fields after which a group ends: position, Q, ns, deviations, roots, age,
    // ratio, velocity, its deviations, its roots.
    let ends = [5, 6, 7, 10, 13, 14, 15, 18, 21, 24];
    assert_eq!(all.len(), 24);
    for count in 5..=all.len() {
        let line = all[..count].join(" ");
        let expected = if ends.contains(&count) {
            "ok".to_string()
        } else {
            format!("record 2 {REASON_GROUP}")
        };
        assert_eq!(
            kinds(format!("{LLH}{line}\n").as_bytes()),
            [expected],
            "{count}"
        );
    }
    let short = record(LLH, "100 5 1 2 3");
    assert_eq!(
        (short.quality, short.satellites, short.deviations),
        (None, None, None)
    );
    assert_eq!((short.age, short.ratio, short.velocity), (None, None, None));
    assert_eq!(short.status(), None);
    let three = record(LLH, "100 5 1 2 3 1 4 1 2 3");
    assert_eq!(three.deviations.unwrap().cross, None);
    let velocity = record(LLH, "100 5 1 2 3 1 4 1 2 3 4 5 6 0 0 7 8 9").velocity;
    assert_eq!(velocity.unwrap().deviations, None);
}

#[test]
fn numbers_and_ranges() {
    let special = record(XYZ, "100 5 1 2 3 9 300 NaN -nan INF -inf nan 0 inf 0");
    assert_eq!(special.quality, Some(9));
    assert_eq!(special.status(), None);
    assert_eq!(special.satellites, Some(300));
    let deviations = special.deviations.unwrap();
    assert!(deviations.axes[0].is_nan() && deviations.axes[1].is_nan());
    assert_eq!(deviations.axes[2], f64::INFINITY);
    assert_eq!(special.ratio, Some(0.0));
    assert!(special.age.unwrap().is_infinite());
    let edge = record(LLH, "3000 604799.5 -90 180 3 255 4294967295");
    assert_eq!(
        (edge.quality, edge.satellites),
        (Some(255), Some(4_294_967_295))
    );
    for (line, reason) in [
        ("100 5 1 2 12ab", REASON_POSITION),
        ("100 5 1 2 nan", REASON_POSITION),
        ("100 5 1 2", REASON_POSITION),
        ("100 5 90.5 2 3", REASON_ANGLE_RANGE),
        ("100 5 1 -180.5 3", REASON_ANGLE_RANGE),
        ("3001 5 1 2 3", REASON_TIME),
        ("100.5 5 1 2 3", REASON_TIME),
        ("100 604800 1 2 3", REASON_TIME),
        ("100 -1 1 2 3", REASON_TIME),
        ("100 5 1 2 3 256", REASON_QUALITY),
        ("100 5 1 2 3 1.5", REASON_QUALITY),
        ("100 5 1 2 3 1 -1", REASON_SATELLITES),
        ("100 5 1 2 3 1 4294967296", REASON_SATELLITES),
        ("100 5 1 2 3 1 4 1 2 x", REASON_NUMBER),
        ("2005/04/02", REASON_CALENDAR),
        ("2005/04/02 00:00 1 2 3", REASON_CALENDAR),
        ("2005/04 00:00:00 1 2 3", REASON_CALENDAR),
        ("2005//02 00:00:00 1 2 3", REASON_CALENDAR),
        ("2005/04/02 00:00:00x 1 2 3", REASON_CALENDAR),
        ("2005/13/02 00:00:00 1 2 3", REASON_CALENDAR),
        ("100,5,1,2,3", REASON_TIME),
        ("100\t5\t1\t2\t3", REASON_TIME),
    ] {
        let kind = kinds(format!("{LLH}{line}\n").as_bytes());
        assert_eq!(kind, [format!("record 2 {reason}")], "{line}");
    }
}

#[test]
fn line_ends_blank_lines_and_bad_lines() {
    let mut text = LLH.replace('\n', "\r\n").into_bytes();
    text.extend_from_slice(b"\r\n  \n$GPGGA,1\n$POS,1\n\xff\xfe 5\n100 5 1 2 3\r\n100 6 1 2 3");
    assert_eq!(
        kinds(&text),
        [
            format!("record 4 {REASON_NMEA}"),
            format!("record 5 {REASON_STATUS}"),
            format!("record 6 {REASON_TIME}"),
            "ok".to_string(),
            format!("record 8 {REASON_NO_END}"),
        ]
    );
    assert_eq!(
        kinds(b"% ref pos : 1 2 3"),
        [format!("header 1 {REASON_NO_END}")]
    );
}

#[test]
fn a_file_with_no_column_line_is_read_as_degrees() {
    assert_eq!(
        kinds(b"100 5 1 2 3\n100 6 1 2 3\n"),
        [
            format!("header 1 {REASON_NO_COLUMN_LINE}"),
            "ok".to_string(),
            "ok".to_string()
        ]
    );
}

#[test]
fn each_column_line_switches_the_form_and_the_base() {
    let text = format!(
        "% ref pos : 1 2 3\n{XYZ}100 5 1 2 3\n{ENU}100 5 1 2 3\n\
         % slave pos : 4 5 6\n% ref pos : 7 8 9\n{XYZ}100 5 1 2 3\n\
         % ref pos : 0 90 0\n{ENU}100 5 1 2 3\n"
    );
    let mut reader = PosReader::new(text.as_bytes()).unwrap();
    let base = |x, y, z| Some(EcefPosition::from_raw([x, y, z]));
    assert_eq!(reader.base_position(), base(1.0, 2.0, 3.0));
    let first = reader.next().unwrap().unwrap();
    assert!(matches!(first.position, PosPosition::Ecef(_)));
    // The second column line has no base line before it.
    let joined = reader.next().unwrap().unwrap();
    assert!(matches!(
        joined.position,
        PosPosition::Baseline { base: None, .. }
    ));
    assert_eq!(reader.base_position(), None);
    reader.next().unwrap().unwrap();
    assert_eq!(reader.base_position(), base(7.0, 8.0, 9.0));
    let PosPosition::Baseline { base: named, .. } = reader.next().unwrap().unwrap().position else {
        panic!("not a baseline");
    };
    // Latitude 0 and longitude 90 degrees: the point lies on the y axis, one equatorial
    // radius of WGS84 from the centre.
    let [x, y, z] = named.unwrap().into_array();
    assert!(x.abs() < 1e-6 && (y - 6_378_137.0).abs() < 1e-6 && z.abs() < 1e-6);
    assert!(reader.next().is_none() && reader.next().is_none());
}

#[test]
fn a_base_line_that_does_not_parse_is_a_header_error() {
    for (line, header, reason) in [
        ("% ref pos : 1 2", LLH, REASON_BASE),
        ("% ref pos : 1 2 3 4", XYZ, REASON_BASE),
        ("% ref pos : 1 2 x", XYZ, REASON_BASE),
        ("% ref pos 1 2 3", XYZ, REASON_BASE),
        ("% ref pos : 91 2 3", ENU, REASON_ANGLE_RANGE),
        ("% ref pos : 35 7 55 139 37 60 55", ENU, REASON_BASE),
        ("% ref pos : 35 7 55 139 37 27 55", XYZ, REASON_BASE),
    ] {
        let text = format!("{line}\n{header}100 5 1 2 3\n");
        let reader = PosReader::new(text.as_bytes()).unwrap();
        assert_eq!(reader.base_position(), None, "{line}");
        assert_eq!(
            kinds(text.as_bytes()),
            [format!("header 1 {reason}"), "ok".to_string()],
            "{line}"
        );
    }
}

#[test]
fn a_column_line_with_no_second_column_gives_errors_and_no_values() {
    let header = LLH.replace("longitude(deg)", "east(deg)");
    assert_eq!(
        kinds(format!("{header}100 5 1 2 3\n").as_bytes()),
        [
            format!("header 1 {REASON_SECOND_COLUMN}"),
            format!("record 2 {REASON_SECOND_COLUMN}")
        ]
    );
}

// WGS84: the point at latitude 0, longitude 0 and height 0 lies on the x axis, one
// equatorial radius from the centre. There east is y, north is z and up is x.
#[test]
fn each_form_of_a_position_and_its_earth_fixed_place() {
    let base = EcefPosition::from_raw([RE_WGS84, 0.0, 0.0]);
    let vector = EnuVector::from_raw([1.0, 2.0, 3.0]);
    let place = |position: PosPosition| position.to_ecef().map(EcefPosition::into_array);
    assert_eq!(
        place(PosPosition::Geodetic(Geodetic::from_raw([0.0; 3]))),
        Some([RE_WGS84, 0.0, 0.0])
    );
    assert_eq!(place(PosPosition::Ecef(base)), Some([RE_WGS84, 0.0, 0.0]));
    let named = PosPosition::Baseline {
        vector,
        base: Some(base),
    };
    assert_eq!(place(named), Some([RE_WGS84 + 3.0, 1.0, 2.0]));
    let unnamed = PosPosition::Baseline { vector, base: None };
    assert_eq!(place(unnamed), None);
    let above_geoid = PosPosition::AboveGeoid {
        latitude_rad: 0.0,
        longitude_rad: 0.0,
        height_m: 0.0,
    };
    assert_eq!(place(above_geoid), None);
}

/// The block and its values are made up.
#[test]
fn a_gsi_block_gives_its_data_lines() {
    // The third line holds bytes that are no UTF-8.
    let mut text = b"% ref pos : 1 2 3\n+SITE/INF\n*SITE \x93\xfa\n".to_vec();
    text.extend_from_slice(
        b"-SITE/INF\n+SOLUTION\n\n*DATE      TIME      X Y Z\n\
          2005 04 02 12:00:00 -3978242.5 3382841.25 3649902.75 8 9\n\
          \x20 2005 04 03 12:00:00 1 2 3\n2005 04 04 12:00:00 1 2\n\
          2005 04 05 12:00 1 2 3\n-SOLUTION",
    );
    assert_eq!(
        kinds(&text),
        [
            "ok".to_string(),
            "ok".to_string(),
            format!("record 10 {REASON_POSITION}"),
            format!("record 11 {REASON_CALENDAR}"),
        ]
    );
    let mut reader = PosReader::new(text.as_slice()).unwrap();
    assert_eq!(reader.base_position(), None);
    let first = reader.next().unwrap().unwrap();
    // 12 hours before 2005-04-02 12:00:00.
    assert_eq!(first.time, calendar([2005.0, 4.0, 2.0, 0.0, 0.0, 0.0]));
    assert_eq!(
        first.position,
        PosPosition::Ecef(EcefPosition::from_raw([
            -3_978_242.5,
            3_382_841.25,
            3_649_902.75
        ]))
    );
    assert_eq!(first.quality, Some(1));
    assert_eq!(
        (first.satellites, first.deviations, first.velocity),
        (None, None, None)
    );
    // A column line after the block ends it.
    let text = format!("+SITE/INF\n{LLH}100 5 1 2 3\n");
    assert_eq!(kinds(text.as_bytes()), ["ok".to_string()]);
}

#[test]
fn the_column_line_gives_the_separator() {
    let blank = record(LLH, "100 5 1 2 3 1 4 1 2 3");
    for separator in [",", "\t", " ; ", "::"] {
        let header = LLH.replace(" longitude", &format!("{separator}longitude"));
        let line = ["100", " 5", "1", "  2", "3", "1", "4 ", "1", "2", "3"].join(separator);
        assert_eq!(record(&header, &line), blank, "{separator:?}");
        // A separator at the end of the line adds no field.
        assert_eq!(record(&header, &format!("{line}{separator}")), blank);
    }
    let comma = LLH.replace(" longitude", ",longitude");
    for (line, reason) in [
        ("100,5,1,,3", REASON_POSITION),
        ("100,5,1,2,3,1,,1,2,3", REASON_SATELLITES),
        ("100,5,1,2,3,,4", REASON_QUALITY),
        ("100,5,1,2,3,1,4,1,,3", REASON_NUMBER),
        ("100 5 1 2 3", REASON_TIME),
    ] {
        let kind = kinds(format!("{comma}{line}\n").as_bytes());
        assert_eq!(kind, [format!("record 2 {reason}")], "{line}");
    }
    // The base station line has the separator of the column line after it.
    let text = format!("% ref pos : 1,  2,3\n{}", XYZ.replace(" y-ecef", ",y-ecef"));
    let reader = PosReader::new(text.as_bytes()).unwrap();
    assert_eq!(
        reader.base_position(),
        Some(EcefPosition::from_raw([1.0, 2.0, 3.0]))
    );
}

#[test]
fn a_long_line_is_one_error_and_takes_no_memory() {
    let long = vec![b'7'; 5_000_000];
    let text = LLH
        .as_bytes()
        .chain(&long[..])
        .chain(&b"\n% inp file : "[..])
        .chain(&long[..])
        .chain(&b"\n100 5 1 2 3\n% "[..])
        .chain(&long[..]);
    let mut reader = PosReader::new(std::io::BufReader::new(text)).unwrap();
    assert!(matches!(
        reader.next(),
        Some(Err(Error::Record {
            line: 2,
            reason: REASON_TOO_LONG
        }))
    ));
    assert!(reader.next().unwrap().is_ok());
    assert!(reader.next().is_none());
    assert!(reader.buffer.capacity() < 2 * MAX_LINE_LENGTH);
    // A column line or a base line of that length is not stepped over.
    let pad = " ".repeat(MAX_LINE_LENGTH);
    let column = format!("{}{pad}\n100 5 1 2 3\n", LLH.trim_end());
    assert_eq!(
        kinds(column.as_bytes()),
        [
            format!("header 1 {REASON_TOO_LONG}"),
            format!("record 2 {REASON_TOO_LONG}")
        ]
    );
    let base = format!("% ref pos : 1 2 3{pad}\n{XYZ}100 5 1 2 3\n");
    assert_eq!(
        kinds(base.as_bytes()),
        [format!("header 1 {REASON_TOO_LONG}"), "ok".to_string()]
    );
}

/// Gives its bytes and then fails.
struct Failing(&'static [u8]);

impl Read for Failing {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self.0.read(buffer)? {
            0 => Err(std::io::Error::other("made-up failure")),
            count => Ok(count),
        }
    }
}

#[test]
fn the_reader_ends_after_a_failed_read() {
    assert!(matches!(
        PosReader::new(std::io::BufReader::new(Failing(b"% x\n"))),
        Err(Error::Io(_))
    ));
    let text = b"%  GPST latitude(deg) longitude(deg)\n100 5 1 2 3\n";
    let mut reader = PosReader::new(std::io::BufReader::new(Failing(text))).unwrap();
    assert!(reader.next().unwrap().is_ok());
    assert!(matches!(reader.next(), Some(Err(Error::Io(_)))));
    assert!(reader.next().is_none());
}
