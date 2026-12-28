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

// A satellite in the direction of the sun within its orbit plane, at 03:00 GPS time of
// 2026-10-27: the cosine of its orbit angle rounds to above 1. A position 1 m to the
// side has no such rounding, and its wind-up differs by far less than the bound.
#[test]
fn an_orbit_angle_at_the_sun_gives_a_wind_up() {
    let time = Time::from_gps_week(2442, 183_600.0).unwrap();
    let receiver = position(
        -4_467_485.784_236_867,
        2_684_336.273_813_391,
        -3_665_542.927_568_842_7,
    );
    let velocity = [
        -2_032.816_386_636_421_8,
        1_769.016_195_086_703,
        -863.477_223_866_642_9,
    ];
    let at = |x: f64| {
        let satellite = position(x, 6_378_742.434_504_767, -21_262_474.781_682_56);
        phase_windup(time, satellite, velocity, receiver, 0.0)
    };
    let x = 14_582_606.458_125_424;
    let (here, beside) = (at(x), at(x + 1.0));
    assert!(here.is_some() && beside.is_some(), "{here:?} {beside:?}");
    let difference = here.unwrap_or_default() - beside.unwrap_or_default();
    assert!(difference.abs() < 1e-6, "{difference}");
}
