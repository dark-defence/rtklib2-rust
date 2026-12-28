//! Rules of the phase wind-up that need no reference. The values against RTKLIB-EX are in
//! the integration tests of `rtklib2-formats`.

use super::*;

fn position(x: f64, y: f64, z: f64) -> EcefPosition {
    EcefPosition::try_new(x, y, z).unwrap()
}

#[test]
fn the_result_is_the_one_nearest_to_the_previous_value() {
    let time = Time::from_gps_week(2442, 172_800.0).unwrap();
    let satellite = position(15e6, 10e6, 19e6);
    let receiver = position(3e6, 3e6, 4.5e6);
    let velocity = [-2000.0, 1000.0, 1100.0];
    let windup = |previous| phase_windup(time, satellite, velocity, receiver, previous);
    let first = windup(0.0).unwrap();
    assert!(first != 0.0 && first.abs() <= 0.5, "{first}");
    for previous in [-7.5, 3.0, 1000.25] {
        let got = windup(previous).unwrap();
        assert!((got - previous).abs() <= 0.5, "{previous}: {got}");
        let turns = got - first;
        assert!((turns - math::floor(turns + 0.5)).abs() < 1e-9, "{turns}");
    }
}

#[test]
fn no_attitude_or_no_direction_gives_nothing() {
    let time = Time::from_gps_week(2442, 172_800.0).unwrap();
    let satellite = position(26_560_000.0, 0.0, 0.0);
    let receiver = position(3e6, 3e6, 4.5e6);
    let velocity = [0.0, 0.0, 3000.0];
    let windup = |s, v, r, previous| phase_windup(time, s, v, r, previous);
    assert!(windup(satellite, velocity, receiver, 0.0).is_some());
    let centre = position(0.0, 0.0, 0.0);
    assert_eq!(windup(centre, velocity, receiver, 0.0), None);
    assert_eq!(windup(satellite, velocity, satellite, 0.0), None);
    // At rest in the frame that does not turn with the Earth.
    let rest = [0.0, -OMGE * 26_560_000.0, 0.0];
    assert_eq!(windup(satellite, rest, receiver, 0.0), None);
    for value in [f64::NAN, f64::INFINITY] {
        assert_eq!(windup(satellite, velocity, receiver, value), None);
        assert_eq!(windup(satellite, [value; 3], receiver, 0.0), None);
    }
}

// The product of the two vectors is one last place above 1 and below -1 on every
// platform. Without the limit the arc cosine is not a number.
#[test]
fn a_product_outside_the_range_gives_the_angle_at_its_limit() {
    let a = [1.0 + f64::EPSILON, 0.0, 0.0];
    assert_eq!(angle_between(a, [1.0, 0.0, 0.0]), 0.0);
    assert_eq!(angle_between(a, [-1.0, 0.0, 0.0]), PI);
}

/// Each value of `v` moved by `steps` last places.
fn nudged(v: [f64; 3], steps: [i64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| f64::from_bits(v[i].to_bits().wrapping_add_signed(steps[i])))
}

/// The wind-up of every position within 3 last places of `satellite` in each axis that
/// has an attitude. Which of them has a product outside its range depends on the
/// rounding of the platform. A position whose orbit plane comes out exactly normal to
/// the sun has no attitude.
fn assert_wind_up_around(time: Time, satellite: [f64; 3], velocity: [f64; 3], receiver: [f64; 3]) {
    let [x, y, z] = receiver;
    let receiver = position(x, y, z);
    let mut with_attitude = 0;
    for k in 0..343 {
        let steps = [k % 7 - 3, k / 7 % 7 - 3, k / 49 - 3];
        let at = nudged(satellite, steps);
        if satellite_axes(time, at, velocity).is_some() {
            let got = phase_windup(time, position(at[0], at[1], at[2]), velocity, receiver, 0.0);
            assert!(got.is_some(), "{steps:?}");
            with_attitude += 1;
        }
    }
    assert!(with_attitude > 171, "{with_attitude}");
}

// A satellite in the direction of the sun within its orbit plane, at 03:00 GPS time of
// 2026-10-27: the cosine of its orbit angle rounds to above 1. A position 1 m to the
// side has no such rounding, and its wind-up differs by far less than the bound.
#[test]
fn an_orbit_angle_at_the_sun_gives_a_wind_up() {
    let time = Time::from_gps_week(2442, 183_600.0).unwrap();
    let receiver = [
        -4_467_485.784_236_867,
        2_684_336.273_813_391,
        -3_665_542.927_568_842_7,
    ];
    let velocity = [
        -2_032.816_386_636_421_8,
        1_769.016_195_086_703,
        -863.477_223_866_642_9,
    ];
    let at = [
        14_582_606.458_125_424,
        6_378_742.434_504_767,
        -21_262_474.781_682_56,
    ];
    assert_wind_up_around(time, at, velocity, receiver);
    let windup = |x: f64| {
        let satellite = position(x, at[1], at[2]);
        let receiver = position(receiver[0], receiver[1], receiver[2]);
        phase_windup(time, satellite, velocity, receiver, 0.0).unwrap()
    };
    let difference = windup(at[0]) - windup(at[0] + 1.0);
    assert!(difference.abs() < 1e-6, "{difference}");
}

// The sun along the normal of the orbit plane, with a made-up velocity: the cosine of
// the angle of the sun above the orbit plane rounds to above 1. RTKLIB-EX gives no
// number for this case.
#[test]
fn a_sun_along_the_orbit_normal_gives_a_wind_up() {
    let time = Time::from_gps_week(2442, 185_400.0).unwrap();
    let receiver = [
        -4_467_485.784_236_867,
        2_684_336.273_813_391,
        -3_665_542.927_568_843,
    ];
    let velocity = [
        829.789_421_724_466_4,
        -2_513.430_428_049_202,
        -2_860.542_367_840_820_6,
    ];
    let at = [
        22_248_032.753_947_362,
        13_471_497.221_550_731,
        -5_383_066.151_278_132,
    ];
    assert_wind_up_around(time, at, velocity, receiver);
}
