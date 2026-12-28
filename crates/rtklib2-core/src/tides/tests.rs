//! Unit tests of the tide displacement. The expected values are worked out by hand from
//! the formulas, or are published test cases.

use super::*;
use crate::earth::{EarthOrientation, EarthOrientationRecord};
use alloc::vec;

/// J2000.0 (GPS time), where the secular pole is (55.0, 320.5) mas.
fn j2000() -> Time {
    j2000_gps()
}

fn assert_close(got: [f64; 3], want: [f64; 3], bound: f64) {
    for (got, want) in got.iter().zip(want) {
        assert!((got - want).abs() <= bound, "{got:e} against {want:e}");
    }
}

#[test]
fn pole_tide_at_two_places_by_hand() {
    let zero = EarthOrientation::default();
    // The formula takes UTC: the time that is J2000.0 in GPS time.
    let utc = j2000().gps_to_utc();
    // m1 = -0.055 as and m2 = 0.3205 as.
    let (m1, m2) = (-0.055, 0.3205);
    let at = |lat: f64, lon: f64| {
        let geodetic = crate::coord::Geodetic::from_raw([lat, lon, 0.0]);
        pole::displacement(utc, &geodetic, &zero).into_array()
    };
    // On the equator at longitude 0 only the north component is left.
    assert_close(at(0.0, 0.0), [0.0, -9e-3 * m1, 0.0], 1e-15);
    // At 45 degrees north and 90 degrees east.
    let half = core::f64::consts::FRAC_PI_4;
    let east = 9e-3 * core::f64::consts::FRAC_1_SQRT_2 * m1;
    assert_close(at(half, 2.0 * half), [east, 0.0, -33e-3 * m2], 1e-15);
}

#[test]
fn no_part_and_no_position_give_zero() {
    let time = j2000();
    let here = EcefPosition::from_raw([6378137.0, 0.0, 0.0]);
    let none = TideOptions::default().displacement(time, here, None);
    assert_eq!(none.into_array(), [0.0; 3]);
    let tides = TideOptions {
        solid: true,
        ocean: true,
        pole: true,
        ..TideOptions::default()
    };
    let centre = EcefPosition::from_raw([0.0; 3]);
    let loading = OceanLoading {
        amplitudes_m: [[0.01; 3]; CONSTITUENTS],
        phases_deg: [[10.0; 3]; CONSTITUENTS],
    };
    let at_centre = tides.displacement(time, centre, Some(&loading));
    assert_eq!(at_centre.into_array(), [0.0; 3]);
    // Ocean loading alone: it has no value that is not finite at the centre, so only the
    // test of the position gives zero.
    let ocean = TideOptions {
        ocean: true,
        ..TideOptions::default()
    };
    let at_centre = ocean.displacement(time, centre, Some(&loading));
    assert_eq!(at_centre.into_array(), [0.0; 3]);
    let at_station = ocean.displacement(time, here, Some(&loading));
    assert_ne!(at_station.into_array(), [0.0; 3]);
}

/// A table of one record with a pole of 0 and no rates: its values hold at every time.
fn pole_of_zero() -> EarthOrientationTable {
    let record = EarthOrientationRecord {
        mjd: 51544.5,
        xp: 0.0,
        yp: 0.0,
        xp_rate: 0.0,
        yp_rate: 0.0,
        ut1_utc: 0.0,
        lod: 0.0,
    };
    EarthOrientationTable::try_new(vec![record]).unwrap()
}

/// KD-TD1: the pole tide needs a record, also a record that says the pole is 0.
#[test]
fn no_pole_tide_without_a_record() {
    let here = EcefPosition::from_raw([-3957198.431, 3310198.621, 3737713.474]);
    let mut tides = TideOptions {
        pole: true,
        ..TideOptions::default()
    };
    let without = tides.displacement(j2000(), here, None);
    assert_eq!(without.into_array(), [0.0; 3]);
    tides.earth_orientation = pole_of_zero();
    let moved = tides.displacement(j2000(), here, None).into_array();
    assert!(crate::coord::norm(&moved) > 1e-3, "{moved:?}");
}

#[test]
fn values_outside_any_station_give_finite_results() {
    let tides = TideOptions {
        solid: true,
        ocean: true,
        pole: true,
        earth_orientation: pole_of_zero(),
    };
    let loading = OceanLoading {
        amplitudes_m: [[f64::MAX; 3]; CONSTITUENTS],
        phases_deg: [[f64::NAN; 3]; CONSTITUENTS],
    };
    let far = [
        [1e300, 1e300, 1e300],
        [1e-300, 0.0, 0.0],
        [0.0, 0.0, f64::MAX],
        [f64::NAN, 1.0, 1.0],
        [6378137.0, 0.0, 0.0],
    ];
    let times = [-1e17, -1e9, 0.0, 1e9, 1e17];
    for position in far {
        for seconds in times {
            let time = Time::J2000 + seconds;
            let moved = tides.displacement(time, EcefPosition::from_raw(position), Some(&loading));
            assert!(moved.into_array().iter().all(|v| v.is_finite()));
        }
    }
}

/// Station, sun and moon of the first test case of the IERS Conventions software (m).
const STATION_1: [f64; 3] = [4075578.385, 931852.890, 4801570.154];
const SUN_1: [f64; 3] = [137859926952.015, 54228127881.4350, 23509422341.6960];
const MOON_1: [f64; 3] = [-179996231.920342, -312468450.131567, -169288918.592160];

#[test]
fn out_of_phase_and_latitude_terms_of_the_published_cases() {
    let distance = crate::coord::norm;
    let angles = solid::Angles::new(STATION_1, distance(&STATION_1));
    // The factors of the published cases.
    let sun = solid::Body {
        x: SUN_1,
        distance: distance(&SUN_1),
        factor: 0.163271964478954,
    };
    let moon = solid::Body {
        x: MOON_1,
        distance: distance(&MOON_1),
        factor: 0.321989090026845,
    };
    let cases = [
        (
            solid::out_of_phase_diurnal(&angles, &sun, &moon),
            [
                -0.0002836337012840008,
                0.00011253423243475074,
                -0.0002471186224343683,
            ],
        ),
        (
            solid::out_of_phase_semidiurnal(&angles, &sun, &moon),
            [
                -0.0002801334805106874,
                2.939522229284325e-05,
                -6.0516779123167216e-05,
            ],
        ),
        (
            solid::latitude_terms(&angles, &sun, &moon),
            [
                0.0002367189532359759,
                0.0005181609907284959,
                -0.0003014881422940428,
            ],
        ),
    ];
    for (got, want) in cases {
        assert_close(got, want, 1e-17);
    }
}

#[test]
fn solid_tide_on_the_axis_is_that_beside_it() {
    let time = Time::J2000;
    let tides = TideOptions {
        solid: true,
        ..TideOptions::default()
    };
    for z in [6356752.3142, -6356752.3142] {
        let at = |x: f64, y: f64| {
            let position = EcefPosition::from_raw([x, y, z]);
            tides.displacement(time, position, None).into_array()
        };
        let beside = at(1e-9, 0.0);
        assert!(beside.iter().any(|v| v.abs() > 0.01), "{beside:?}");
        for x in [0.0, -0.0] {
            assert_close(at(x, 0.0), beside, 1e-9);
            assert_close(at(x, -0.0), beside, 1e-9);
        }
    }
}

#[test]
fn frequency_dependent_bands_of_the_published_cases() {
    let angles = solid::Angles::new(STATION_1, crate::coord::norm(&STATION_1));
    let centuries = 0.1059411362080767;
    let longitude = STATION_1[1].atan2(STATION_1[0]);
    assert_close(
        solid::diurnal_band(&angles, longitude, 0.0, centuries),
        [
            0.4193085327321285e-2,
            0.0014566812410146074,
            0.5123366597450317e-2,
        ],
        1e-15,
    );
    assert_close(
        solid::long_period_band(&angles, centuries),
        [
            -0.9780962849562108e-4,
            -2.2363496999327343e-05,
            0.3561945821351566e-3,
        ],
        1e-15,
    );
}

#[test]
fn solid_tide_of_the_published_cases() {
    // (date, station, sun, moon, displacement), all at 0 h.
    let cases = [
        (
            [2009.0, 4.0, 13.0],
            STATION_1,
            SUN_1,
            MOON_1,
            [
                0.07700420357108126,
                0.06304056321824967,
                0.05516568152597247,
            ],
        ),
        (
            [2012.0, 7.0, 13.0],
            [1112189.660, -4842955.026, 3985352.284],
            [-54537460436.2357, 130244288385.279, 56463429031.5996],
            [300396716.912, 243238281.451, 120548075.939],
            [
                -0.02036831479592076,
                0.05658254776225973,
                -0.07597679676871742,
            ],
        ),
        (
            [2015.0, 7.0, 15.0],
            [1112200.5696, -4842957.8511, 3985345.9122],
            [100210282451.6279, 103055630398.316, 56855096480.4475],
            [369817604.4348, 1897917.5258, 120804980.8284],
            [
                0.0050957086917236384,
                0.08286630259835287,
                -0.06366349254041896,
            ],
        ),
    ];
    for ([year, month, day], station, sun, moon, want) in cases {
        let fields = crate::time::CalendarFields::from_raw([year, month, day, 0.0, 0.0, 0.0]);
        let utc = Time::from_calendar(fields).unwrap();
        assert_close(solid::displacement(utc, station, sun, moon), want, 1e-12);
    }
}

#[test]
fn solid_tide_agrees_with_the_upstream_unit_test() {
    // test/utest/t_ppp.c of RTKLIB-EX, with its bound.
    let fields = crate::time::CalendarFields::from_raw([2010.0, 6.0, 7.0, 1.0, 2.0, 3.0]);
    // The upstream test gives this time to the function as UTC.
    let time = Time::from_calendar(fields).unwrap().utc_to_gps();
    let tides = TideOptions {
        solid: true,
        ..TideOptions::default()
    };
    let position = EcefPosition::from_raw([-3957198.431, 3310198.621, 3737713.474]);
    assert_close(
        tides.displacement(time, position, None).into_array(),
        [-0.05294, 0.075607, 0.03644],
        1.5e-3,
    );
}

/// The loading values of the published case of the station Onsala: amplitudes (m) and
/// lags (degrees) of the radial, west and south components.
fn onsala() -> OceanLoading {
    let amplitudes = [
        [
            0.00352, 0.00123, 0.00080, 0.00032, 0.00187, 0.00112, 0.00063, 0.00003, 0.00082,
            0.00044, 0.00037,
        ],
        [
            0.00144, 0.00035, 0.00035, 0.00008, 0.00053, 0.00049, 0.00018, 0.00009, 0.00012,
            0.00005, 0.00006,
        ],
        [
            0.00086, 0.00023, 0.00023, 0.00006, 0.00029, 0.00028, 0.00010, 0.00007, 0.00004,
            0.00002, 0.00001,
        ],
    ];
    let lags = [
        [
            -64.7, -52.0, -96.2, -55.2, -58.8, -151.4, -65.6, -138.1, 8.4, 5.2, 2.1,
        ],
        [
            85.5, 114.5, 56.5, 113.6, 99.4, 19.1, 94.1, -10.4, -167.4, -170.0, -177.7,
        ],
        [
            109.5, 147.0, 92.7, 148.8, 50.5, -55.1, 36.4, -170.4, -15.0, 2.3, 5.2,
        ],
    ];
    OceanLoading {
        amplitudes_m: core::array::from_fn(|i| core::array::from_fn(|c| amplitudes[c][i])),
        phases_deg: core::array::from_fn(|i| core::array::from_fn(|c| -lags[c][i])),
    }
}

#[test]
fn ocean_loading_of_the_published_case() {
    let fields = crate::time::CalendarFields::from_raw([2009.0, 6.0, 25.0, 1.0, 10.0, 45.0]);
    let start = Time::from_calendar(fields).unwrap();
    // Up, south and west of the first six hours, as printed.
    let want = [
        [0.003094, -0.001538, -0.000895],
        [0.001812, -0.000950, -0.000193],
        [0.000218, -0.000248, 0.000421],
        [-0.001104, 0.000404, 0.000741],
        [-0.001668, 0.000863, 0.000646],
        [-0.001209, 0.001042, 0.000137],
    ];
    let loading = onsala();
    for (hour, [up, south, west]) in want.into_iter().enumerate() {
        let time = start + 3600.0 * hour as f64;
        assert_close(ocean::displacement(time, &loading), [up, west, south], 5e-7);
    }
}

#[test]
fn frequency_and_phase_of_the_published_case() {
    // M2 on day 176 of 2009.
    let m2 = [2, 0, 0, 0, 0, 0];
    for (hour, minute, second, frequency, phase) in [
        (0.0, 0.0, 0.0, 1.93227361605688, 303.343338720297),
        (12.0, 1.0, 45.0, 1.93227361605689, 291.997959322689),
    ] {
        let fields = [2009.0, 6.0, 25.0, hour, minute, second];
        let time = Time::from_calendar(crate::time::CalendarFields::from_raw(fields)).unwrap();
        let (got_frequency, got_phase) = ocean::Variables::at(time).constituent(&m2);
        assert!((got_frequency - frequency).abs() < 1e-13, "{got_frequency}");
        assert!((got_phase - phase).abs() < 1e-6, "{got_phase}");
    }
}
