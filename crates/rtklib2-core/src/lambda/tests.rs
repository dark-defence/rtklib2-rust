//! Tests of the module. The values with the names `FIRST_*` and `SECOND_*` are the ones of
//! the upstream test `test/utest/t_lambda.c` (functions `utest1` and `utest2`).

use super::*;

/// Covariance of the first upstream case (cycles^2), by rows.
#[rustfmt::skip]
const FIRST_COVARIANCE: [f64; 36] = [
    0.227134, 0.112202, 0.112202, 0.112202, 0.112202, 0.103473,
    0.112202, 0.227134, 0.112202, 0.112202, 0.112202, 0.103473,
    0.112202, 0.112202, 0.227134, 0.112202, 0.112202, 0.103473,
    0.112202, 0.112202, 0.112202, 0.227134, 0.112202, 0.103473,
    0.112202, 0.112202, 0.112202, 0.112202, 0.227134, 0.103473,
    0.103473, 0.103473, 0.103473, 0.103473, 0.103473, 0.434339,
];

/// Covariance of the second upstream case (cycles^2), by rows.
#[rustfmt::skip]
const SECOND_COVARIANCE: [f64; 100] = [
    0.446320, 0.223160, 0.223160, 0.223160, 0.223160,
    0.572775, 0.286388, 0.286388, 0.286388, 0.286388,
    0.223160, 0.446320, 0.223160, 0.223160, 0.223160,
    0.286388, 0.572775, 0.286388, 0.286388, 0.286388,
    0.223160, 0.223160, 0.446320, 0.223160, 0.223160,
    0.286388, 0.286388, 0.572775, 0.286388, 0.286388,
    0.223160, 0.223160, 0.223160, 0.446320, 0.223160,
    0.286388, 0.286388, 0.286388, 0.572775, 0.286388,
    0.223160, 0.223160, 0.223160, 0.223160, 0.446320,
    0.286388, 0.286388, 0.286388, 0.286388, 0.572775,
    0.572775, 0.286388, 0.286388, 0.286388, 0.286388,
    0.735063, 0.367531, 0.367531, 0.367531, 0.367531,
    0.286388, 0.572775, 0.286388, 0.286388, 0.286388,
    0.367531, 0.735063, 0.367531, 0.367531, 0.367531,
    0.286388, 0.286388, 0.572775, 0.286388, 0.286388,
    0.367531, 0.367531, 0.735063, 0.367531, 0.367531,
    0.286388, 0.286388, 0.286388, 0.572775, 0.286388,
    0.367531, 0.367531, 0.367531, 0.735063, 0.367531,
    0.286388, 0.286388, 0.286388, 0.286388, 0.572775,
    0.367531, 0.367531, 0.367531, 0.367531, 0.735063,
];

/// Float ambiguities of the first upstream case (cycles).
#[rustfmt::skip]
const FIRST_AMBIGUITIES: [f64; 6] = [
    1585184.171, -6716599.430, 3915742.905,
    7627233.455, 9565990.879, 989457273.200,
];

/// Float ambiguities of the second upstream case (cycles).
#[rustfmt::skip]
const SECOND_AMBIGUITIES: [f64; 10] = [
    -13324172.755747, -10668894.713608, -7157225.010770,
    -6149367.974367, -7454133.571066, -5969200.494550,
    8336734.058423, 6186974.084502, -17549093.883655,
    -13970158.922370,
];

/// Best integer vector of the first upstream case.
#[rustfmt::skip]
const FIRST_BEST: [f64; 6] = [
    1585184.000000, -6716599.000000, 3915743.000000, 7627234.000000, 9565991.000000, 989457273.000000,
];

/// Second best integer vector of the first upstream case.
#[rustfmt::skip]
const FIRST_NEXT: [f64; 6] = [
    1585184.000000, -6716600.000000, 3915743.000000, 7627233.000000, 9565991.000000, 989457273.000000,
];

/// Squared norms of the two vectors of the first upstream case.
#[rustfmt::skip]
const FIRST_NORMS: [f64; 2] = [
    3.507984, 3.708456,
];

/// Best integer vector of the second upstream case.
#[rustfmt::skip]
const SECOND_BEST: [f64; 10] = [
    -13324188.000000, -10668901.000000, -7157236.000000,
    -6149379.000000, -7454143.000000, -5969220.000000,
    8336726.000000, 6186960.000000, -17549108.000000,
    -13970171.000000,
];

/// Second best integer vector of the second upstream case.
#[rustfmt::skip]
const SECOND_NEXT: [f64; 10] = [
    -13324188.000000, -10668908.000000, -7157236.000000,
    -6149379.000000, -7454143.000000, -5969220.000000,
    8336717.000000, 6186960.000000, -17549108.000000,
    -13970171.000000,
];

/// Squared norms of the two vectors of the second upstream case.
#[rustfmt::skip]
const SECOND_NORMS: [f64; 2] = [
    1506.435789, 1612.811795,
];

/// The bound of the upstream test.
const UPSTREAM_BOUND: f64 = 1e-4;

/// Compares two candidates with the vectors and the squared norms of an upstream case.
fn assert_upstream(found: &[IntegerCandidate], vectors: [&[f64]; 2], norms: &[f64; 2]) {
    assert_eq!(found.len(), 2);
    for ((candidate, vector), norm) in found.iter().zip(vectors).zip(norms) {
        assert_eq!(candidate.ambiguities.len(), vector.len());
        for (got, want) in candidate.ambiguities.iter().zip(vector) {
            assert!((got - want).abs() < UPSTREAM_BOUND, "{got} {want}");
        }
        let got = candidate.squared_norm;
        assert!((got - norm).abs() < UPSTREAM_BOUND, "{got} {norm}");
    }
}

#[test]
fn both_steps_agree_with_the_upstream_test() {
    let found = integer_least_squares(&FIRST_AMBIGUITIES, &FIRST_COVARIANCE, 2).expect("found");
    assert_upstream(&found, [&FIRST_BEST, &FIRST_NEXT], &FIRST_NORMS);
    let found = integer_least_squares(&SECOND_AMBIGUITIES, &SECOND_COVARIANCE, 2).expect("found");
    assert_upstream(&found, [&SECOND_BEST, &SECOND_NEXT], &SECOND_NORMS);
}

/// The search without the reduction finds the first upstream case. The second one is too
/// correlated: it needs more than 10000 steps.
#[test]
fn the_search_alone_agrees_with_the_upstream_test() {
    let found = integer_search(&FIRST_AMBIGUITIES, &FIRST_COVARIANCE, 2).expect("ends");
    assert_upstream(&found, [&FIRST_BEST, &FIRST_NEXT], &FIRST_NORMS);
    let second = integer_search(&SECOND_AMBIGUITIES, &SECOND_COVARIANCE, 2);
    assert_eq!(second, Err(Error::NotConverged));
}

#[test]
fn the_reduction_gives_an_integer_matrix() {
    for covariance in [&FIRST_COVARIANCE[..], &SECOND_COVARIANCE[..]] {
        let z = decorrelation(covariance).expect("positive definite");
        assert_eq!(z.len(), covariance.len());
        assert!(z.iter().all(|value| value.fract() == 0.0));
    }
}
