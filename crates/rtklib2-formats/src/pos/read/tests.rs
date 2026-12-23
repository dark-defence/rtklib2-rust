//! Unit tests of the reader on made-up lines: none of them is from a real file. Expected
//! values follow from the columns of the line and the rules of the module documentation.

use super::*;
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
        ("2005/04/02 00:00:00.000 1 2 3", REASON_CALENDAR),
        ("100,5,1,2,3", REASON_TIME),
        ("100\t5\t1\t2\t3", REASON_TIME),
    ] {
        let kind = kinds(format!("{LLH}{line}\n").as_bytes());
        assert_eq!(kind, [format!("record 2 {reason}")], "{line}");
    }
}
