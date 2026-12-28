//! Three or four lines of each kind of `testdata/reference/earth_rotation.txt`, the output
//! of RTKLIB-EX (`testdata/reference/commands.txt`, section 70). This crate reads no file,
//! so the lines stand here; the tests of `rtklib2-formats` check all of them.

#![allow(
    clippy::excessive_precision,
    reason = "literals keep the 17 digits of the C output"
)]

use super::*;

/// Lines of kind `gmst`: time (seconds and fraction), UT1-UTC, value.
#[rustfmt::skip]
const GMST: [(i64, f64, f64, f64); 3] = [
    (920505600, 0.0, 0.64923200000000003, -3.4676314104603327),
    (1483228799, 0.5, 0.89000000000000001, 1.7599826871735984),
    (946684800, 0.10000000000000001, -0.34999999999999998, 1.7447489330409836),
];

type MatrixLine = (i64, f64, [f64; 3], [f64; 9], f64);

/// Lines of kind `matrix`: time, xp, yp, UT1-UTC, matrix by rows, sidereal time.
#[rustfmt::skip]
const MATRIX: [MatrixLine; 4] = [
    (920505600, 0.0, [3.2676442106782727e-07, 1.1981200501259963e-06, 0.64923200000000003],
     [-0.94737802742423316, 0.32011695682321079, -8.4309045642549848e-05, -0.32011695222764497, -0.94737803058968084, -6.3659259871741634e-05, -0.00010025094616549426, -3.3320629308317974e-05, 0.99999999441974174],
     -3.4676314104603327),
    (1293782950, 0.0, [2.9088820866572157e-06, -2.9088820866572157e-06, 0.89000000000000001],
     [-0.74544565453178313, -0.66656589959228474, 0.00082318916990978296, 0.66656549624803507, -0.74544610904906938, -0.00073329067467053889, 0.0011024297219449821, 2.0811506051186998e-06, 0.99999939232200374],
     3.8736444515113497),
    (1782030240, 0.0, [0.0, 0.0, 0.0],
     [0.8170175752937936, 0.57660882851974715, -0.002130852912607277, -0.57660696171829318, 0.81702035347594071, 0.001467550356173186, 0.0025871526915303934, 2.9650190184888958e-05, 0.99999665287530681],
     0.62049135215887363),
    (1483228800, 0.10000000000000001, [0.0, 0.0, -0.34999999999999998],
     [-0.18427829013247751, 0.98287404610691931, 0.00034824598243286353, -0.98287274071434427, -0.18427861320341446, 0.0016025843192162008, 0.0016393128207519182, -4.6959985058337114e-05, 0.99999865522321363],
     1.759936017569093),
];

/// Bound of an element of the matrix: the sine and the cosine of another math library can
/// differ by a unit in the last place.
const MATRIX_BOUND: f64 = 5e-15;

fn time(secs: i64, frac: f64) -> Time {
    Time::from_parts(secs, frac).unwrap()
}

fn orientation([xp, yp, ut1_utc]: [f64; 3]) -> EarthOrientation {
    EarthOrientation {
        xp,
        yp,
        ut1_utc,
        lod: 0.0,
    }
}

fn assert_matrix(got: &[[f64; 3]; 3], want: &[f64; 9]) {
    for (value, want) in got.iter().flatten().zip(want) {
        assert!((value - want).abs() <= MATRIX_BOUND, "{value} {want}");
    }
}

#[test]
fn sidereal_time_of_the_stored_lines() {
    for (secs, frac, ut1_utc, want) in GMST {
        assert_eq!(gmst(time(secs, frac), ut1_utc).to_bits(), want.to_bits());
    }
}

#[test]
fn rotation_matrix_of_the_stored_lines() {
    for (secs, frac, erp, want, want_gmst) in MATRIX {
        let got = eci_to_ecef(time(secs, frac), &orientation(erp));
        assert_eq!(got.gmst.to_bits(), want_gmst.to_bits());
        assert_matrix(&got.matrix, &want);
    }
}

/// KD-EO1: a call for the same time with other values gives their matrix, and a time next
/// to 1970 gives a rotation, not zeros.
#[test]
fn each_call_computes_its_own_matrix() {
    let (secs, frac, erp, want, _) = MATRIX[0];
    let utc = time(secs, frac);
    let zero = eci_to_ecef(utc, &EarthOrientation::default());
    let other = eci_to_ecef(utc, &orientation(erp));
    assert!(zero.matrix != other.matrix);
    assert_matrix(&other.matrix, &want);

    let early = eci_to_ecef(time(0, 0.005), &EarthOrientation::default());
    for row in early.matrix {
        let length: f64 = row.iter().map(|v| v * v).sum();
        assert!((length - 1.0).abs() < 1e-12);
    }
}
