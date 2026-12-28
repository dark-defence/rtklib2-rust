//! Unit tests of the tide displacement. The expected values are worked out by hand from
//! the formulas, or are published test cases.

use super::*;
use crate::earth::EarthOrientation;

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
    let mut tides = TideOptions::default();
    (tides.solid, tides.ocean, tides.pole) = (true, true, true);
    let centre = EcefPosition::from_raw([0.0; 3]);
    let loading = OceanLoading {
        amplitudes_m: [[0.01; 3]; CONSTITUENTS],
        phases_deg: [[10.0; 3]; CONSTITUENTS],
    };
    let at_centre = tides.displacement(time, centre, Some(&loading));
    assert_eq!(at_centre.into_array(), [0.0; 3]);
}

#[test]
fn values_outside_any_station_give_finite_results() {
    let mut tides = TideOptions::default();
    (tides.solid, tides.ocean, tides.pole) = (true, true, true);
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
