//! CI tests of the site point check (`tests/site/mod.rs`): the measure, the bands, the
//! rule, the parser of the site file, the count line, the constants and the path. They
//! use made-up data that each test writes by hand and never read the local test data
//! folder.
//!
//! The source of the expected values is made-up data with a known answer, written by hand.
//! For SC1 the truth ECEF position comes from the definition of WGS84 (`RE_WGS84` and
//! `FE_WGS84`, NIMA technical report on WGS84, as `rtklib2_core::consts`) and from the
//! axes of the local frame (east, north, up; at latitude 0 and longitude 0 as utest3 of
//! `test/utest/t_coord.c`). No expected value comes from the code under test. Each assert
//! message starts with the id of its check; search the id in this file to find the check.

mod site;

use rtklib2_core::consts::{FE_WGS84, RE_WGS84};
use site::{
    BAND_EDGES_M, BANDS, HEIGHT_KEY, HEIGHT_MAX_M, HEIGHT_MIN_M, HORIZONTAL_BOUND_M, LATITUDE_KEY,
    LATITUDE_LIMIT_DEG, LONGITUDE_KEY, LONGITUDE_LIMIT_DEG, MAX_ERROR_M, SiteFormat, SitePoint,
    SiteRule, VERTICAL_BOUND_M, band_counts, check_site_bands, parse_site_point, position_error,
    site_line, site_point_relative,
};

/// Far below the bands and far above the rounding of f64 at the size of the Earth (m).
const TOLERANCE_M: f64 = 1e-6;

/// Counts with `count` epochs in band `band` and no other.
fn at(count: u64, band: usize) -> [u64; BANDS] {
    let mut counts = [0; BANDS];
    counts[band] = count;
    counts
}

/// The sum of two band count arrays.
fn plus(a: [u64; BANDS], b: [u64; BANDS]) -> [u64; BANDS] {
    let mut counts = [0; BANDS];
    for (out, (x, y)) in counts.iter_mut().zip(a.iter().zip(b.iter())) {
        *out = x + y;
    }
    counts
}

/// A rule case: the horizontal counts, the vertical counts and the expected result.
type RuleCase = ([u64; BANDS], [u64; BANDS], Result<(), SiteRule>);

/// A site text with the three keys and the given values.
fn text_of(latitude: &str, longitude: &str, height: &str) -> String {
    format!("{LATITUDE_KEY} {latitude}\n{LONGITUDE_KEY} {longitude}\n{HEIGHT_KEY} {height}\n")
}

#[test]
fn sc1_measure_matches_hand_made_cases() {
    let polar = RE_WGS84 * (1.0 - FE_WGS84);
    // (latitude, longitude, height, solution ECEF, horizontal, vertical)
    let cases: [(f64, f64, f64, [f64; 3], f64, f64); 5] = [
        (0.0, 0.0, 0.0, [RE_WGS84 + 7.0, 3.0, 4.0], 5.0, 7.0),
        (0.0, 0.0, 0.0, [RE_WGS84 - 7.0, -3.0, -4.0], 5.0, 7.0),
        (0.0, 0.0, 10.0, [RE_WGS84, 0.0, 0.0], 0.0, 10.0),
        (0.0, 90.0, 0.0, [-3.0, RE_WGS84 + 7.0, 4.0], 5.0, 7.0),
        (90.0, 0.0, 0.0, [-4.0, 3.0, polar - 7.0], 5.0, 7.0),
    ];
    for (latitude_deg, longitude_deg, height_m, position, horizontal, vertical) in cases {
        let point = SitePoint {
            latitude_deg,
            longitude_deg,
            height_m,
        };
        let error = position_error(&point, &position);
        assert!(
            (error.horizontal_m - horizontal).abs() < TOLERANCE_M,
            "SC1 the horizontal distance of a hand made case"
        );
        assert!(
            (error.vertical_m - vertical).abs() < TOLERANCE_M,
            "SC1 the vertical distance of a hand made case"
        );
    }
}

#[test]
fn sc2_bands_hold_lower_exclusive_upper_inclusive() {
    let mut errors = vec![0.0, f64::NAN, f64::INFINITY];
    for edge in BAND_EDGES_M {
        errors.push(edge);
        errors.push(edge + 0.5);
    }
    // 0.0 and the first edge are in band 0; each other edge is in its band and each
    // edge + 0.5 is in the next band; NaN, infinity and the last edge + 0.5 are in the
    // last band.
    assert!(
        band_counts(&errors) == [2, 2, 2, 2, 2, 2, 2, 3],
        "SC2 the band counts of the edges"
    );
}

#[test]
fn sc3_rule_cases() {
    let cases: Vec<RuleCase> = vec![
        (at(20, 0), at(20, 0), Ok(())),
        (at(20, 3), at(20, 4), Ok(())),
        (plus(at(19, 0), at(1, 4)), at(20, 0), Ok(())),
        (
            plus(at(18, 0), at(2, 4)),
            at(20, 0),
            Err(SiteRule::Horizontal95),
        ),
        (at(20, 0), plus(at(19, 0), at(1, 5)), Ok(())),
        (
            at(20, 0),
            plus(at(18, 0), at(2, 5)),
            Err(SiteRule::Vertical95),
        ),
        (plus(at(39, 0), at(1, 6)), at(40, 0), Ok(())),
        (
            plus(at(39, 0), at(1, 7)),
            at(40, 0),
            Err(SiteRule::HorizontalMax),
        ),
        (
            at(40, 0),
            plus(at(39, 0), at(1, 7)),
            Err(SiteRule::VerticalMax),
        ),
        (at(0, 0), at(0, 0), Err(SiteRule::Empty)),
        (at(20, 0), at(19, 0), Err(SiteRule::Counts)),
        (at(0, 0), at(1, 0), Err(SiteRule::Empty)),
        (at(20, 7), at(20, 7), Err(SiteRule::Horizontal95)),
        (at(20, 0), at(20, 7), Err(SiteRule::Vertical95)),
        (
            plus(at(39, 0), at(1, 7)),
            plus(at(39, 0), at(1, 7)),
            Err(SiteRule::HorizontalMax),
        ),
    ];
    for (horizontal, vertical, expected) in cases {
        assert!(
            check_site_bands(&horizontal, &vertical) == expected,
            "SC3 the rule result of a case"
        );
    }
}

#[test]
fn sc4_parser_good_text() {
    let text = "# comment\r\n\r\n  \r\nlongitude_deg\t-2.25\r\nellipsoidal_height_m   3.75\r\n  latitude_deg 1.5";
    let expected = SitePoint {
        latitude_deg: 1.5,
        longitude_deg: -2.25,
        height_m: 3.75,
    };
    assert!(
        parse_site_point(text) == Ok(expected),
        "SC4 the good text gives the point"
    );
    let with_note = format!("  # note\n{}", text_of("1.5", "-2.25", "3.75"));
    assert!(
        parse_site_point(&with_note) == Ok(expected),
        "SC4 an indented comment line is skipped"
    );
}

#[test]
fn sc4_parser_limits_are_accepted() {
    let cases = [
        (LATITUDE_LIMIT_DEG, 0.0, 0.0),
        (-LATITUDE_LIMIT_DEG, 0.0, 0.0),
        (0.0, -LONGITUDE_LIMIT_DEG, 0.0),
        (0.0, LONGITUDE_LIMIT_DEG, 0.0),
        (0.0, 0.0, HEIGHT_MIN_M),
        (0.0, 0.0, HEIGHT_MAX_M),
    ];
    for (latitude_deg, longitude_deg, height_m) in cases {
        let text = text_of(
            &latitude_deg.to_string(),
            &longitude_deg.to_string(),
            &height_m.to_string(),
        );
        let expected = SitePoint {
            latitude_deg,
            longitude_deg,
            height_m,
        };
        assert!(
            parse_site_point(&text) == Ok(expected),
            "SC4 a value on a limit is accepted"
        );
    }
}

#[test]
fn sc4_parser_errors() {
    let valid = text_of("1.5", "-2.25", "3.75");
    // Each case replaces one key line of the valid text, or is a whole text.
    let fields = [
        "latitude_deg 1.5 2\nlongitude_deg 2\nellipsoidal_height_m 3\n",
        "latitude_deg\nlongitude_deg 2\nellipsoidal_height_m 3\n",
    ];
    for text in fields {
        assert!(
            parse_site_point(text) == Err(SiteFormat::Fields),
            "SC4 a line without 2 fields"
        );
    }
    for text in [
        "height_m 3.75\nlongitude_deg 2\nellipsoidal_height_m 3\n",
        "Latitude_deg 1.5\nlongitude_deg 2\nellipsoidal_height_m 3\n",
    ] {
        assert!(
            parse_site_point(text) == Err(SiteFormat::UnknownKey),
            "SC4 an unknown key"
        );
    }
    let twice = format!("{LATITUDE_KEY} 1.5\n{valid}");
    assert!(
        parse_site_point(&twice) == Err(SiteFormat::Twice),
        "SC4 a key two times"
    );
    for key in [LATITUDE_KEY, LONGITUDE_KEY, HEIGHT_KEY] {
        let text: String = valid
            .lines()
            .filter(|line| !line.starts_with(key))
            .map(|line| format!("{line}\n"))
            .collect();
        assert!(
            parse_site_point(&text) == Err(SiteFormat::Missing),
            "SC4 a missing key"
        );
    }
    for text in ["", "# only a comment\n# and another\n"] {
        assert!(
            parse_site_point(text) == Err(SiteFormat::Missing),
            "SC4 a text without any key"
        );
    }
    for value in ["1,5", "north"] {
        assert!(
            parse_site_point(&text_of(value, "2", "3")) == Err(SiteFormat::Number),
            "SC4 a value that is not a number"
        );
    }
    for value in ["inf", "-inf", "NaN"] {
        assert!(
            parse_site_point(&text_of(value, "2", "3")) == Err(SiteFormat::NotFinite),
            "SC4 a value that is not finite"
        );
    }
    let outside = [
        text_of(&format!("{}", LATITUDE_LIMIT_DEG + 0.5), "2", "3"),
        text_of(&format!("{}", -LATITUDE_LIMIT_DEG - 0.5), "2", "3"),
        text_of("1", &format!("{}", LONGITUDE_LIMIT_DEG + 0.5), "3"),
        text_of("1", &format!("{}", -LONGITUDE_LIMIT_DEG - 0.5), "3"),
        text_of("1", "2", &format!("{}", HEIGHT_MIN_M - 0.5)),
        text_of("1", "2", &format!("{}", HEIGHT_MAX_M + 0.5)),
    ];
    for text in &outside {
        assert!(
            parse_site_point(text) == Err(SiteFormat::Range),
            "SC4 a value outside its range"
        );
    }
    // The first bad line gives the error, also when a key is missing.
    assert!(
        parse_site_point("latitude_deg 1 2\nheight_m 3\n") == Err(SiteFormat::Fields),
        "SC4 a Fields line comes before an unknown key"
    );
    assert!(
        parse_site_point("latitude_deg north\n") == Err(SiteFormat::Number),
        "SC4 a bad line and a missing key give the error of the line"
    );
}

#[test]
fn sc5_line() {
    let line = site_line(
        "gps",
        &[19, 1, 0, 0, 0, 0, 0, 0],
        &[18, 2, 0, 0, 0, 0, 0, 0],
    );
    assert!(
        line == "site gps solved 20 horizontal 19 1 0 0 0 0 0 0 vertical 18 2 0 0 0 0 0 0",
        "SC5 the count line"
    );
}

#[test]
fn sc6_constants() {
    let edges = BAND_EDGES_M;
    let (horizontal, vertical, largest) = (HORIZONTAL_BOUND_M, VERTICAL_BOUND_M, MAX_ERROR_M);
    assert!(
        horizontal == edges[3],
        "SC6 the horizontal bound is an edge"
    );
    assert!(vertical == edges[4], "SC6 the vertical bound is an edge");
    assert!(
        largest == edges[edges.len() - 1],
        "SC6 the largest error is the last edge"
    );
    assert!(edges[0] > 0.0, "SC6 the first edge is above 0");
    assert!(
        edges.windows(2).all(|pair| pair[0] < pair[1]),
        "SC6 the edges rise"
    );
    assert!(BANDS == edges.len() + 1, "SC6 one band above each edge");
    let (share, all) = (site::SHARE_PERCENT, site::ALL_PERCENT);
    assert!(
        horizontal == 30.0 && vertical == 60.0 && largest == 300.0 && share == 95 && all == 100,
        "SC6 the values of the bounds, the largest error and the share"
    );
}

#[test]
fn sc7_path() {
    assert!(
        site_point_relative("s1") == "site/s1.txt",
        "SC7 the path of the site file"
    );
}
