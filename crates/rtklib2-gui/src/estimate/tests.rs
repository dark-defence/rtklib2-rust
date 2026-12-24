//! Tests of the ellipse. Expected half axes and angles come from the formulas of the
//! covariance matrix of two dimensions, worked out apart from this code.

use super::*;

/// The relative difference that a computed value may have.
const TOLERANCE: f64 = 1e-9;

fn near(got: f64, expected: f64) -> bool {
    (got - expected).abs() <= TOLERANCE * expected.abs().max(TOLERANCE)
}

/// Half axes (m) and angle (degrees, one of a half turn).
fn check(input: [f64; 3], major: f64, minor: f64, angle_deg: f64) {
    let [east, north, cross] = input;
    let got = axes(east, north, cross).expect("an ellipse");
    assert!(near(got.major_m, major), "{input:?} {got:?}");
    assert!(near(got.minor_m, minor), "{input:?} {got:?}");
    let turn = (got.angle_rad.to_degrees() - angle_deg).rem_euclid(180.0);
    // The given angles have six decimals.
    assert!(turn.min(180.0 - turn) < 1e-6, "{input:?} {got:?}");
}

#[test]
fn the_ellipse_of_deviations_along_the_axes() {
    check([3.0, 1.0, 0.0], 7.343240492, 2.447746831, 0.0);
    check([1.0, 3.0, 0.0], 7.343240492, 2.447746831, 90.0);
}

#[test]
fn the_sign_of_the_covariance_turns_the_ellipse() {
    let cross = 2.0_f64.sqrt();
    check([2.0, 2.0, cross], 5.995730755, 3.461636765, 45.0);
    check([2.0, 2.0, -cross], 5.995730755, 3.461636765, 135.0);
    check([2.0, 1.0, 1.0], 5.077393789, 2.043867669, 16.845033763);
}

// Rounded prints can give a covariance that is larger than the deviations allow.
#[test]
fn a_short_axis_is_not_below_zero() {
    check([0.0003, 0.0003, 0.0004], 0.001223873415, 0.0, 45.0);
}

// The first solution lines of two stored files.
#[test]
fn the_ellipse_of_printed_deviations() {
    check(
        [1.5766, 1.7163, -0.1320],
        4.201537799,
        3.858606039,
        92.166042,
    );
    check(
        [1.2230, 1.5867, 0.6000],
        3.970863976,
        2.877161605,
        72.416154,
    );
}

#[test]
fn values_that_give_no_ellipse() {
    for (east, north, cross) in [
        (0.0, 0.0, 0.0),
        (0.0, 0.0, 1.0),
        (-1.0, 1.0, 0.0),
        (1.0, -1.0, 0.0),
        (f64::NAN, 1.0, 0.0),
        (1.0, f64::INFINITY, 0.0),
        (1.0, 1.0, f64::NAN),
    ] {
        assert_eq!(axes(east, north, cross), None);
        assert_eq!(Estimate::ellipse(east, north, cross), Estimate::None);
    }
    // One direction alone is a line.
    check([1.0, 0.0, 0.0], 2.447746830680816, 0.0, 0.0);
}

#[test]
fn a_reported_radius_is_a_length_above_zero_and_no_ellipse() {
    assert_eq!(Estimate::reported(1.5), Estimate::Reported(1.5));
    for radius in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(Estimate::reported(radius), Estimate::None);
    }
    assert_eq!(Estimate::Reported(1.5).axes(), None);
    assert_eq!(Estimate::None.axes(), None);
    let stored = Estimate::ellipse(3.0, 1.0, 0.0).axes().expect("an ellipse");
    assert!(near(stored.major_m, 7.343240492), "{stored:?}");
}
