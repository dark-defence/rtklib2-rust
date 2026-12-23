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

/// The input and the result of one upstream case.
struct UpstreamCase {
    ambiguities: &'static [f64],
    covariance: &'static [f64],
    vectors: [&'static [f64]; 2],
    norms: &'static [f64; 2],
}

const UPSTREAM_CASES: [UpstreamCase; 2] = [
    UpstreamCase {
        ambiguities: &FIRST_AMBIGUITIES,
        covariance: &FIRST_COVARIANCE,
        vectors: [&FIRST_BEST, &FIRST_NEXT],
        norms: &FIRST_NORMS,
    },
    UpstreamCase {
        ambiguities: &SECOND_AMBIGUITIES,
        covariance: &SECOND_COVARIANCE,
        vectors: [&SECOND_BEST, &SECOND_NEXT],
        norms: &SECOND_NORMS,
    },
];

/// The reduction alone: an integer matrix `Z`, and the search on `Z' a` with the covariance
/// `Z' Q Z` finds the upstream vectors in the transformed form `Z' z`, with the upstream
/// squared norms.
#[test]
fn the_reduction_alone_agrees_with_the_upstream_test() {
    for case in UPSTREAM_CASES {
        let (ambiguities, covariance) = (case.ambiguities, case.covariance);
        let n = ambiguities.len();
        let z = decorrelation(covariance).expect("positive definite");
        assert_eq!(z.len(), n * n);
        assert!(z.iter().all(|value| value.fract() == 0.0));
        // `Z' v`: column `c` of `Z` times `v`
        let transform = |v: &[f64]| -> Vec<f64> {
            (0..n)
                .map(|c| (0..n).map(|r| z[r * n + c] * v[r]).sum())
                .collect()
        };
        let columns: Vec<Vec<f64>> = (0..n)
            .map(|c| transform_column(covariance, &z, c))
            .collect();
        let transformed: Vec<f64> = (0..n * n)
            .map(|at| transform(&columns[at % n])[at / n])
            .collect();
        let found = integer_search(&transform(ambiguities), &transformed, 2).expect("ends");
        let vectors = case.vectors.map(transform);
        assert_upstream(&found, [&vectors[0], &vectors[1]], case.norms);
    }
}

/// Column `c` of `Q Z`, both matrices by rows.
fn transform_column(q: &[f64], z: &[f64], c: usize) -> Vec<f64> {
    let n = q.len().isqrt();
    q.chunks_exact(n)
        .map(|row| row.iter().enumerate().map(|(k, q)| q * z[k * n + c]).sum())
        .collect()
}

/// The values above the diagonal of a covariance have no effect: other finite values there
/// give the same result, bit for bit.
#[test]
fn the_values_above_the_diagonal_have_no_effect() {
    for case in UPSTREAM_CASES {
        let (ambiguities, covariance) = (case.ambiguities, case.covariance);
        let n = ambiguities.len();
        let mut changed = covariance.to_vec();
        for row in 0..n {
            for column in row + 1..n {
                changed[row * n + column] = 1e3 + (row * n + column) as f64;
            }
        }
        assert_eq!(
            integer_least_squares(ambiguities, &changed, 2),
            integer_least_squares(ambiguities, covariance, 2)
        );
        assert_eq!(decorrelation(&changed), decorrelation(covariance));
    }
}

/// A made-up case of three correlated ambiguities.
const MADE_UP_AMBIGUITIES: [f64; 3] = [2.3, -1.6, 0.45];
#[rustfmt::skip]
const MADE_UP_COVARIANCE: [f64; 9] = [
    1.0, 0.8, 0.6,
    0.8, 1.2, 0.7,
    0.6, 0.7, 0.9,
];

/// The inverse of a matrix of three rows by its cofactors.
fn inverse_of_three(q: &[f64; 9]) -> [f64; 9] {
    let minor = |r: usize, c: usize| {
        let at = |i: usize, j: usize| q[(r + i) % 3 * 3 + (c + j) % 3];
        at(1, 1) * at(2, 2) - at(1, 2) * at(2, 1)
    };
    let determinant: f64 = (0..3).map(|c| q[c] * minor(0, c)).sum();
    core::array::from_fn(|at| minor(at % 3, at / 3) / determinant)
}

/// The candidates equal the best vectors of a full enumeration of the integer vectors around
/// the float ambiguities, for one to five candidates.
#[test]
fn the_candidates_are_the_best_of_all_integer_vectors() {
    const REACH: i32 = 10;
    let inverse = inverse_of_three(&MADE_UP_COVARIANCE);
    let norm = |z: &[f64; 3]| -> f64 {
        let d: [f64; 3] = core::array::from_fn(|i| z[i] - MADE_UP_AMBIGUITIES[i]);
        (0..9).map(|at| d[at / 3] * inverse[at] * d[at % 3]).sum()
    };
    let mut all = Vec::new();
    for x in -REACH..=REACH {
        for y in -REACH..=REACH {
            for z in -REACH..=REACH {
                let vector = [f64::from(x), f64::from(y), f64::from(z)];
                all.push((norm(&vector), vector));
            }
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    for candidates in 1..=5 {
        let found = integer_least_squares(&MADE_UP_AMBIGUITIES, &MADE_UP_COVARIANCE, candidates)
            .expect("found");
        assert_eq!(found.len(), candidates);
        for (candidate, (norm, vector)) in found.iter().zip(&all) {
            let rounded: Vec<f64> = candidate.ambiguities.iter().map(|v| v.round()).collect();
            assert_eq!(rounded, vector);
            assert!((candidate.squared_norm - norm).abs() <= 1e-9 * norm);
        }
    }
}

/// The errors of the three functions for one input.
fn errors(ambiguities: &[f64], covariance: &[f64], candidates: usize) -> [Option<Error>; 3] {
    [
        integer_least_squares(ambiguities, covariance, candidates).err(),
        integer_search(ambiguities, covariance, candidates).err(),
        decorrelation(covariance).err(),
    ]
}

#[test]
fn a_wrong_size_is_refused() {
    let invalid = Some(Error::InvalidSize);
    let same = [invalid.clone(), invalid.clone(), invalid.clone()];
    assert_eq!(errors(&[], &[], 2), same);
    assert_eq!(errors(&[1.0, 2.0], &[1.0; 3], 2), same);
    // no candidate asked for: the reduction alone has no such number
    let found = errors(&[1.0], &[1.0], 0);
    assert_eq!(found, [invalid.clone(), invalid, None]);
}

#[test]
fn a_value_that_is_not_finite_is_refused() {
    let error = Some(Error::NotFinite);
    let same = [error.clone(), error.clone(), error.clone()];
    let q = [1.0, 0.0, 0.0, 1.0];
    for bad in [f64::NAN, f64::INFINITY] {
        let found = errors(&[bad, 1.0], &q, 2);
        assert_eq!(found, [error.clone(), error.clone(), None]);
        // above the diagonal too
        assert_eq!(errors(&[1.0, 1.0], &[1.0, bad, 0.0, 1.0], 2), same);
    }
    // the factorization overflows
    assert_eq!(errors(&[1.0, 1.0], &[1.0, 1e200, 1e200, 1.0], 2), same);
    // the transformation overflows: it multiplies two factors of 2^513
    let p = |exponent: i32| 2.0_f64.powi(exponent);
    let q = [
        [p(1002) + p(952), p(489), 0.0],
        [p(489), p(26) + p(-24), p(-487)],
        [0.0, p(-487), p(-1000)],
    ];
    assert_eq!(decorrelation(q.as_flattened()), Err(Error::NotFinite));
    // the transformed ambiguities overflow
    let found = integer_least_squares(&[1e308, -1e308], &[5.0, 2.0, 2.0, 1.0], 2);
    assert_eq!(found, Err(Error::NotFinite));
}

/// KD-LA3 of the module documentation: a factor of 2^40 is outside a 32-bit integer.
#[test]
fn a_large_factor_stays_exact() {
    let p = |exponent: i32| 2.0_f64.powi(exponent);
    let z = decorrelation(&[p(80) + p(40), p(40), p(40), 1.0]);
    assert_eq!(z, Ok(alloc::vec![1.0, 0.0, -p(40), 1.0]));
}

#[test]
fn a_covariance_that_is_not_positive_definite_is_refused() {
    let error = Some(Error::NotPositiveDefinite);
    let same = [error.clone(), error.clone(), error];
    assert_eq!(errors(&[0.1, 0.2], &[1.0, 2.0, 2.0, 1.0], 2), same);
    assert_eq!(errors(&[0.1, 0.2], &[1.0, 0.0, 0.0, 0.0], 2), same);
}

/// One ambiguity: each step gives one candidate, then one step sets the bound and one ends.
/// So 9998 candidates need the 10000 steps of the limit, and 9999 need one more.
#[test]
fn the_search_stops_after_its_steps() {
    let found = integer_search(&[0.2], &[1.0], 9998).expect("10000 steps");
    assert_eq!(found.len(), 9998);
    let over = integer_search(&[0.2], &[1.0], 9999);
    assert_eq!(over, Err(Error::NotConverged));
    let over = integer_least_squares(&[0.2], &[1.0], 9999);
    assert_eq!(over, Err(Error::NotConverged));
}

/// A squared norm of 1e99 or more is outside the bound of the search: fewer candidates than
/// asked. With the variance 1e-100 the norm of the nearest integer of 0.2 is 4e98 and the
/// one of the next integer 6.4e99; for 0.5 the nearest is 2.5e99.
#[test]
fn fewer_candidates_than_asked_are_an_error() {
    assert_eq!(integer_search(&[0.2], &[1e-100], 1).map(|f| f.len()), Ok(1));
    let fewer = integer_search(&[0.2], &[1e-100], 2);
    assert_eq!(fewer, Err(Error::NotConverged));
    let none = integer_search(&[0.5], &[1e-100], 1);
    assert_eq!(none, Err(Error::NotConverged));
}

/// The diagonal covariance with the variances 1 and 4 needs one exchange.
#[test]
fn the_reduction_stops_after_its_exchanges() {
    let covariance = [1.0, 0.0, 0.0, 4.0];
    let reduced = |exchanges| {
        let mut factors = factorize(2, &covariance)?;
        reduce(&mut factors, exchanges)
    };
    assert_eq!(reduced(1), Ok(alloc::vec![0.0, 1.0, 1.0, 0.0]));
    assert_eq!(reduced(0), Err(Error::NotConverged));
}
