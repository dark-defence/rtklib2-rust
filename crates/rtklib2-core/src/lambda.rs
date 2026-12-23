// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Integer least squares for carrier phase ambiguities (LAMBDA with the MLAMBDA search).
//!
//! A float solution gives ambiguities `a` (cycles) that are not integers, and their
//! covariance `Q` (cycles^2). The integer least squares solution is the integer vector `z`
//! with the smallest squared norm `(z - a)' Q^-1 (z - a)`.
//!
//! The reduction finds an integer transformation that makes the ambiguities less correlated
//! (LAMBDA: P.J.G. Teunissen, The least-square ambiguity decorrelation adjustment: a method
//! for fast GPS ambiguity estimation, J. Geodesy 70, 65-82, 1995). The search then finds the
//! best integer vectors (MLAMBDA: X.-W. Chang, X. Yang, T. Zhou, MLAMBDA: A modified LAMBDA
//! method for integer least-squares estimation, J. Geodesy 79, 552-565, 2005).
//!
//! [`integer_least_squares`] does both steps; [`decorrelation`] and [`integer_search`] are
//! the two steps alone. The squared norms of the best and of the second best vector are the
//! input of a ratio test, which is the work of the caller.
//!
//! Matrices are slices with the rows one after the other. Only the lower triangle of a
//! covariance (column not above the row) has an effect; the other values must be finite.
//!
//! # Known differences from RTKLIB-EX
//!
//! * KD-LA1: values that are not finite. RTKLIB-EX does not test for NaN and infinity and
//!   can report success with values that nothing wrote. This module gives
//!   [`Error::NotFinite`] for such an input or result, and [`Error::NotConverged`] when the
//!   search ends with fewer candidates than asked.
//! * KD-LA2: limit of the reduction. RTKLIB-EX has no limit for the number of exchanges.
//!   This module stops after 100000 exchanges with [`Error::NotConverged`].
//! * KD-LA3: large factors. RTKLIB-EX converts a rounded factor of the reduction to a 32-bit
//!   integer, which has no defined result outside that range. This module keeps the factor as
//!   `f64`.

use crate::coord::sum_products;
use crate::error::Error;
use crate::geometry::invert_finite;
use crate::math;
use alloc::vec::Vec;

/// The largest number of steps of the search. RTKLIB-EX value.
const SEARCH_STEPS: usize = 10_000;
/// The bound of the squared norm while the search has not met more candidates than asked.
/// RTKLIB-EX value.
const START_BOUND: f64 = 1e99;
/// The margin of the exchange test (cycles^2): an exchange must lower the conditional
/// variance by more than this. RTKLIB-EX value.
const EXCHANGE_MARGIN: f64 = 1e-6;
/// The largest number of exchanges of the reduction (KD-LA2 of the module documentation).
const EXCHANGES: usize = 100_000;

/// One integer candidate.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct IntegerCandidate {
    /// The ambiguities (cycles). [`integer_search`] gives integers.
    /// [`integer_least_squares`] brings them back from the transformed ambiguities by a
    /// matrix product, as RTKLIB-EX does, so a value can differ from an integer by a rounding
    /// error (4e-6 cycles were seen with ambiguities of 7e7 cycles). Round the values when
    /// exact integers are needed.
    pub ambiguities: Vec<f64>,
    /// The squared norm `(z - a)' Q^-1 (z - a)`; it has no unit.
    pub squared_norm: f64,
}

/// The factors of a covariance, `Q = L' D L`.
struct Factors {
    /// The unit lower triangle `L`, the columns one after the other.
    l: Vec<f64>,
    /// The diagonal of `D`: the conditional variances (cycles^2).
    d: Vec<f64>,
}

/// Finds the `candidates` integer vectors with the smallest squared norms, the smallest
/// first. `ambiguities` are the float ambiguities (cycles) and `covariance` is their
/// covariance (cycles^2, `n * n` values).
///
/// # Errors
///
/// * [`Error::InvalidSize`]: no ambiguity, no candidate asked for, or `covariance` does not
///   have `n * n` values;
/// * [`Error::NotFinite`]: a value of the input, of a factor or of the result is NaN or
///   infinite;
/// * [`Error::NotPositiveDefinite`]: `covariance` is not positive definite;
/// * [`Error::NotConverged`]: the reduction needs more than 100000 exchanges, the search
///   does not end within 10000 steps, or it ends with fewer candidates than asked (squared
///   norms of 1e99 or more);
/// * [`Error::SingularMatrix`]: the transformation of the reduction cannot be inverted.
///
/// # Examples
///
/// ```
/// use rtklib2_core::lambda::integer_least_squares;
///
/// let ambiguities = [5.2, -3.9];
/// let covariance = [0.09, 0.05, 0.05, 0.09];
/// let found = integer_least_squares(&ambiguities, &covariance, 2)?;
/// assert_eq!(found[0].ambiguities, [5.0, -4.0]);
/// assert_eq!(found[1].ambiguities, [6.0, -3.0]);
/// // a ratio test: the second best vector is much worse than the best one
/// assert!(found[1].squared_norm / found[0].squared_norm > 3.0);
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
pub fn integer_least_squares(
    ambiguities: &[f64],
    covariance: &[f64],
    candidates: usize,
) -> Result<Vec<IntegerCandidate>, Error> {
    let n = check_input(ambiguities, covariance, candidates)?;
    let mut factors = factorize(n, covariance)?;
    let z = reduce(&mut factors, EXCHANGES)?;
    // z = Z' a; a column of Z is a run of `n` values
    let transformed: Vec<f64> = z
        .chunks_exact(n)
        .map(|column| sum_products(column.iter().zip(ambiguities).map(|(z, a)| z * a)))
        .collect();
    check_finite(&transformed)?;
    let mut found = search(&factors, &transformed, candidates)?;
    // back to the ambiguities of the caller: a = Z'^-1 z. The inverse of Z has the rows one
    // after the other.
    let inverse = invert_finite(n, &transpose(n, &z)).ok_or(Error::SingularMatrix)?;
    for candidate in &mut found {
        candidate.ambiguities = (0..n)
            .map(|i| {
                let column = inverse.iter().skip(i).step_by(n);
                sum_products(column.zip(&candidate.ambiguities).map(|(z, a)| z * a))
            })
            .collect();
        check_finite(&candidate.ambiguities)?;
    }
    Ok(found)
}

/// The reduction alone: gives the integer matrix `Z` (`n * n` values, the rows one after the
/// other) that makes the ambiguities `Z' a`, with the covariance `Z' Q Z`, less correlated.
/// `covariance` is `Q` (cycles^2). `Z` and its inverse have only integer values.
///
/// # Errors
///
/// * [`Error::InvalidSize`]: `covariance` has no value, or not the size of a square matrix;
/// * [`Error::NotFinite`]: a value of the input or of the result is NaN or infinite;
/// * [`Error::NotPositiveDefinite`]: `covariance` is not positive definite;
/// * [`Error::NotConverged`]: the reduction needs more than 100000 exchanges.
pub fn decorrelation(covariance: &[f64]) -> Result<Vec<f64>, Error> {
    let n = covariance.len().isqrt();
    if n == 0 || n * n != covariance.len() {
        return Err(Error::InvalidSize);
    }
    check_finite(covariance)?;
    let z = reduce(&mut factorize(n, covariance)?, EXCHANGES)?;
    Ok(transpose(n, &z))
}

/// The search alone, without the reduction: finds the `candidates` integer vectors with the
/// smallest squared norms, the smallest first. `ambiguities` are the float ambiguities
/// (cycles) and `covariance` is their covariance (cycles^2, `n * n` values). The ambiguities
/// of a short time span are strongly correlated, and then the search can need more than its
/// 10000 steps: transform them with [`decorrelation`] first.
///
/// # Errors
///
/// * [`Error::InvalidSize`]: no ambiguity, no candidate asked for, or `covariance` does not
///   have `n * n` values;
/// * [`Error::NotFinite`]: a value of the input or of a factor is NaN or infinite;
/// * [`Error::NotPositiveDefinite`]: `covariance` is not positive definite;
/// * [`Error::NotConverged`]: the search does not end within 10000 steps, or it ends with
///   fewer candidates than asked (squared norms of 1e99 or more).
pub fn integer_search(
    ambiguities: &[f64],
    covariance: &[f64],
    candidates: usize,
) -> Result<Vec<IntegerCandidate>, Error> {
    let n = check_input(ambiguities, covariance, candidates)?;
    search(&factorize(n, covariance)?, ambiguities, candidates)
}

/// The number of ambiguities of an input that is complete and finite.
fn check_input(ambiguities: &[f64], covariance: &[f64], candidates: usize) -> Result<usize, Error> {
    let n = ambiguities.len();
    if n == 0 || candidates == 0 || n.checked_mul(n) != Some(covariance.len()) {
        return Err(Error::InvalidSize);
    }
    check_finite(ambiguities)?;
    check_finite(covariance)?;
    Ok(n)
}

/// [`Error::NotFinite`] when a value is NaN or infinite.
fn check_finite(values: &[f64]) -> Result<(), Error> {
    if values.iter().all(|value| value.is_finite()) {
        Ok(())
    } else {
        Err(Error::NotFinite)
    }
}

/// The same `n * n` matrix with rows and columns exchanged.
fn transpose(n: usize, matrix: &[f64]) -> Vec<f64> {
    (0..n * n).map(|at| matrix[at / n + at % n * n]).collect()
}

/// The nearest integer; a half goes up.
fn round(value: f64) -> f64 {
    math::floor(value + 0.5)
}

/// -1.0 for a value that is not above 0.0, else 1.0.
fn sign(value: f64) -> f64 {
    if value <= 0.0 { -1.0 } else { 1.0 }
}

/// The factors of the covariance `q` (`n` rows). The order of every operation is the one of
/// RTKLIB-EX.
fn factorize(n: usize, q: &[f64]) -> Result<Factors, Error> {
    // the columns one after the other; only the lower triangle is read
    let mut a = transpose(n, q);
    let mut l = alloc::vec![0.0; n * n];
    let mut d = alloc::vec![0.0; n];
    for i in (0..n).rev() {
        d[i] = a[i + i * n];
        check_finite(&d[i..=i])?;
        if d[i] <= 0.0 {
            return Err(Error::NotPositiveDefinite);
        }
        let root = math::sqrt(d[i]);
        for j in 0..=i {
            l[i + j * n] = a[i + j * n] / root;
        }
        for j in 0..i {
            for k in 0..=j {
                a[j + k * n] -= l[i + k * n] * l[i + j * n];
            }
        }
        let diagonal = l[i + i * n];
        for j in 0..=i {
            l[i + j * n] /= diagonal;
        }
    }
    check_finite(&l)?;
    Ok(Factors { l, d })
}

/// Makes the ambiguities of the factors less correlated, with integer steps and exchanges of
/// neighbours from the last column to the first. Gives the transformation `Z`, the columns
/// one after the other. `exchanges` is the largest number of exchanges.
fn reduce(factors: &mut Factors, exchanges: usize) -> Result<Vec<f64>, Error> {
    let n = factors.d.len();
    let mut z = alloc::vec![0.0; n * n];
    for i in 0..n {
        z[i + i * n] = 1.0;
    }
    let last = n.saturating_sub(2);
    let mut next = n.checked_sub(2);
    // the columns after this one have their integer steps already
    let mut open = last;
    let mut left = exchanges;
    while let Some(j) = next {
        if j <= open {
            for i in j + 1..n {
                subtract_multiple(factors, &mut z, i, j);
            }
        }
        let factor = factors.l[j + 1 + j * n];
        let variance = factors.d[j] + factor * factor * factors.d[j + 1];
        if variance + EXCHANGE_MARGIN < factors.d[j + 1] {
            left = left.checked_sub(1).ok_or(Error::NotConverged)?;
            exchange(factors, &mut z, j, variance);
            open = j;
            next = Some(last);
        } else {
            next = j.checked_sub(1);
        }
    }
    check_finite(&z)?;
    check_finite(&factors.l)?;
    check_finite(&factors.d)?;
    Ok(z)
}

/// Subtracts from column `j` of `L` and `Z` the integer multiple of column `i` (`i > j`) that
/// makes the element `(i, j)` of `L` smallest.
fn subtract_multiple(factors: &mut Factors, z: &mut [f64], i: usize, j: usize) {
    let n = factors.d.len();
    // KD-LA3 of the module documentation: the factor stays `f64`.
    let multiple = round(factors.l[i + j * n]);
    if multiple == 0.0 {
        return;
    }
    for k in i..n {
        factors.l[k + j * n] -= multiple * factors.l[k + i * n];
    }
    for k in 0..n {
        z[k + j * n] -= multiple * z[k + i * n];
    }
}

/// Exchanges the ambiguities `j` and `j + 1`. `variance` is the conditional variance that
/// `j + 1` gets.
fn exchange(factors: &mut Factors, z: &mut [f64], j: usize, variance: f64) {
    let Factors { l, d } = factors;
    let n = d.len();
    let factor = l[j + 1 + j * n];
    let eta = d[j] / variance;
    let lambda = d[j + 1] * factor / variance;
    d[j] = eta * d[j + 1];
    d[j + 1] = variance;
    for column in l.chunks_exact_mut(n).take(j) {
        let (upper, lower) = (column[j], column[j + 1]);
        column[j] = -factor * upper + lower;
        column[j + 1] = eta * upper + lambda * lower;
    }
    l[j + 1 + j * n] = lambda;
    for k in j + 2..n {
        l.swap(k + j * n, k + (j + 1) * n);
    }
    for k in 0..n {
        z.swap(k + j * n, k + (j + 1) * n);
    }
}

/// The search: depth first from the last ambiguity to the first, each one from the nearest
/// integer outwards, inside a bound. The bound is the squared norm of the worst candidate
/// once there are more integer vectors than asked. The order of every operation is the one of
/// RTKLIB-EX.
fn search(
    factors: &Factors,
    ambiguities: &[f64],
    candidates: usize,
) -> Result<Vec<IntegerCandidate>, Error> {
    let Factors { l, d } = factors;
    let n = d.len();
    let mut found: Vec<IntegerCandidate> = Vec::new();
    // the index of the largest squared norm in `found`
    let mut worst = 0;
    let mut bound = START_BOUND;
    // for each level (ambiguity): the sums of the conditioning (the rows one after the
    // other), the squared norm of the levels above, the conditional ambiguity, the integer
    // tried and the step to the next one
    let mut sums = alloc::vec![0.0; n * n];
    let mut above = alloc::vec![0.0; n];
    let mut center = alloc::vec![0.0; n];
    let mut z = alloc::vec![0.0; n];
    let mut step = alloc::vec![0.0; n];
    let mut k = n - 1;
    center[k] = ambiguities[k];
    z[k] = round(center[k]);
    step[k] = sign(center[k] - z[k]);
    let mut ended = false;
    for _ in 0..SEARCH_STEPS {
        let residual = center[k] - z[k];
        let squared_norm = above[k] + residual * residual / d[k];
        if squared_norm < bound {
            if k > 0 {
                // one level down
                let offset = z[k] - center[k];
                k -= 1;
                for i in 0..=k {
                    sums[k * n + i] = sums[(k + 1) * n + i] + offset * l[k + 1 + i * n];
                }
                above[k] = squared_norm;
                center[k] = ambiguities[k] + sums[k * n + k];
                z[k] = round(center[k]);
                step[k] = sign(center[k] - z[k]);
                continue;
            }
            // a candidate
            if found.len() < candidates {
                if found.is_empty() || squared_norm > found[worst].squared_norm {
                    worst = found.len();
                }
                found.push(IntegerCandidate {
                    ambiguities: z.clone(),
                    squared_norm,
                });
            } else {
                if squared_norm < found[worst].squared_norm {
                    found[worst].ambiguities.copy_from_slice(&z);
                    found[worst].squared_norm = squared_norm;
                    worst = 0;
                    for (i, candidate) in found.iter().enumerate() {
                        if found[worst].squared_norm < candidate.squared_norm {
                            worst = i;
                        }
                    }
                }
                bound = found[worst].squared_norm;
            }
        } else if k == n - 1 {
            ended = true;
            break;
        } else {
            k += 1; // one level up
        }
        // the next integer of the level
        z[k] += step[k];
        step[k] = -step[k] - sign(step[k]);
    }
    if !ended || found.len() < candidates {
        return Err(Error::NotConverged);
    }
    // the sort of RTKLIB-EX: also two equal squared norms change their places
    for i in 0..candidates {
        for j in i + 1..candidates {
            if found[i].squared_norm >= found[j].squared_norm {
                found.swap(i, j);
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests;
