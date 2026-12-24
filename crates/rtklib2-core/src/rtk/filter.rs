// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The Kalman filter measurement update of the RTK engine.
//!
//! The update is the gain `K = P H (H' P H + R)^-1`, `x' = x + K v` and
//! `P' = (I - K H') P (I - K H')' + K R K'`, a sum of two terms that, apart from rounding,
//! cannot be negative on the diagonal. The gain comes from the factors `L D L'` of
//! `H' P H + R`, with no square root and no inverse. `P'` is computed on one side of the
//! diagonal and written to both sides, so it is exactly symmetric. Known difference KD-RK18
//! of the module documentation of `rtklib2_core::rtk`. The states are compressed to those
//! with a value that is not 0.0 and a variance above 0.0; here these are
//! [`States::filter_keys`], in the same order.
//!
//! Every sum of a matrix product has the loop order of RTKLIB-EX: the sum starts at 0.0, the
//! inner index runs up, and the result is then stored, added to or subtracted from the
//! target (`coord::sum_products`). A term whose factor is exactly 0.0 is skipped: for a
//! finite other factor it is 0.0 and does not change a sum that starts at 0.0. Known
//! difference D20 of the module documentation of `rtklib2_core::rtk`: when the other factor
//! is infinite or NaN, RTKLIB-EX gets NaN from the product with 0.0 and the port does not;
//! this needs a `P`, `H` or `v` that is not finite, or a product that overflows to
//! infinity.
//!
//! Known difference K11: a gain with a value that is not finite is an error, where RTKLIB-EX
//! goes on.

use super::state::{StateKey, States};
use crate::coord::sum_products;
use crate::error::Error;
use alloc::vec::Vec;

/// One row of the measurement: the innovation and the coefficients of the states.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Measurement {
    /// The innovation (measured minus modelled, m).
    pub(crate) v: f64,
    /// The coefficients of the states. A key that is not in `States::filter_keys` is not
    /// used. A key that is given twice counts once, with the last value.
    pub(crate) h: Vec<(StateKey, f64)>,
}

/// A matrix of `rows` rows with the elements one column after the other: the element
/// `(i, j)` is at `i + j * rows`.
struct Matrix {
    rows: usize,
    data: Vec<f64>,
}

impl Matrix {
    /// A matrix with the element `(i, j)` from `element`, written column by column.
    fn from_fn(rows: usize, cols: usize, element: impl Fn(usize, usize) -> f64) -> Matrix {
        // `with_capacity` and `push` give the capacity `rows * cols`, no more
        let mut data = Vec::with_capacity(rows * cols);
        for j in 0..cols {
            for i in 0..rows {
                data.push(element(i, j));
            }
        }
        Matrix { rows, data }
    }

    fn get(&self, i: usize, j: usize) -> f64 {
        self.data[i + j * self.rows]
    }
}

/// The inner loop of the matrix products: the sum of `a(x)*b(x)` for `x` up
/// from 0 (owner: `coord::sum_products`). A term with a factor that is exactly 0.0 is left
/// out.
fn dot(len: usize, a: impl Fn(usize) -> f64, b: impl Fn(usize) -> f64) -> f64 {
    sum_products((0..len).filter_map(|t| {
        let (p, q) = (a(t), b(t));
        (p != 0.0 && q != 0.0).then_some(p * q)
    }))
}

/// The measurement update of the states.
///
/// `rows` are the `m` measurements. `r` is the `m x m` covariance of the measurements with
/// the elements one column after the other (the element `(i, j)` is `r[i + j * m]`).
/// Only the states in [`States::filter_keys`] change, and the covariances among them.
///
/// `r` is symmetric; only the lower triangle of `H' P H + R` is read.
///
/// Gives [`Error::SingularMatrix`], and changes nothing, when `H' P H + R` is not positive
/// definite in `f64` (known difference KD-RK18), or when a value of the gain is not finite
/// (known difference K11). The RTK engine keeps neither `x` nor `P` of a failed update.
/// Gives [`Error::SingularMatrix`] also when `r` does not have `m * m` values. With no
/// measurement it does nothing.
///
/// Memory: the matrices that are alive at the same time are counted in the module doc of
/// `rtk`; a buffer is dropped when its last reader is done, which changes no float
/// operation.
pub(crate) fn update(states: &mut States, rows: &[Measurement], r: &[f64]) -> Result<(), Error> {
    let m = rows.len();
    if r.len() != m * m {
        return Err(Error::SingularMatrix);
    }
    if m == 0 {
        return Ok(());
    }
    let keys = states.filter_keys();
    let n = keys.len();
    let x = Matrix::from_fn(n, 1, |i, _| states.value(keys[i]));
    let p = Matrix::from_fn(n, n, |i, j| states.covariance(keys[i], keys[j]));
    // the coefficients of the used states
    let h = Matrix::from_fn(n, m, |i, j| {
        rows[j]
            .h
            .iter()
            .rev()
            .find(|(key, _)| *key == keys[i])
            .map_or(0.0, |(_, coefficient)| *coefficient)
    });
    // F = P H
    let mut k = Matrix::from_fn(n, m, |i, j| dot(n, |t| p.get(i, t), |t| h.get(t, j)));
    // Q = R + H' F, the lower triangle
    let q = Matrix::from_fn(m, m, |i, j| {
        if i < j {
            return 0.0;
        }
        r[i + j * m] + dot(n, |t| h.get(t, i), |t| k.get(t, j))
    });
    // K = F Q^-1, in the buffer of F
    solve_gain(q, &mut k)?;
    // x' = x + K v
    let x_new = Matrix::from_fn(n, 1, |i, _| {
        x.get(i, 0) + dot(m, |t| k.get(i, t), |t| rows[t].v)
    });
    drop(x);
    // B = I - K H'
    let b = Matrix::from_fn(n, n, |i, j| {
        let one = if i == j { 1.0 } else { 0.0 };
        one - dot(m, |t| k.get(i, t), |t| h.get(j, t))
    });
    drop(h);
    // A = B P
    let a = Matrix::from_fn(n, n, |i, j| dot(n, |t| b.get(i, t), |t| p.get(t, j)));
    drop(p);
    // G = K R
    let g = Matrix::from_fn(n, m, |i, j| dot(m, |t| k.get(i, t), |t| r[t + j * m]));
    for (key, value) in keys.iter().zip(&x_new.data) {
        states.set_value(*key, *value);
    }
    drop(x_new);
    // P' = A B' + G K': one triangle, written to both sides
    for (j, second) in keys.iter().enumerate() {
        for (i, first) in keys.iter().enumerate().take(j + 1) {
            let value =
                dot(n, |t| a.get(i, t), |t| b.get(j, t)) + dot(m, |t| g.get(i, t), |t| k.get(j, t));
            states.set_covariance(*first, *second, value);
            states.set_covariance(*second, *first, value);
        }
    }
    Ok(())
}

/// Solves `K Q = F` in the buffer of `F`, with `Q = L D L'` (Cholesky factor without square
/// roots). Only the lower triangle of `q` is read.
///
/// Gives [`Error::SingularMatrix`] when a pivot (value of `D`) is not above 0.0 or not
/// finite: `q` is no covariance in the precision of `f64`; also when a value of the gain is
/// not finite.
fn solve_gain(mut q: Matrix, f: &mut Matrix) -> Result<(), Error> {
    let (n, m) = (f.rows, q.rows);
    // D on the diagonal, L below it
    for j in 0..m {
        let (left, rest) = q.data.split_at_mut(j * m);
        let column = &mut rest[j..m];
        for t in 0..j {
            let other = &left[j + t * m..(t + 1) * m];
            subtract(column, other, other[0] * left[t + t * m]);
        }
        let pivot = column[0];
        if !(pivot > 0.0 && pivot.is_finite()) {
            return Err(Error::SingularMatrix);
        }
        column[1..].iter_mut().for_each(|value| *value /= pivot);
    }
    // Z L' = F, first column first
    for j in 0..m {
        let (left, rest) = f.data.split_at_mut(j * n);
        for t in 0..j {
            subtract(&mut rest[..n], &left[t * n..(t + 1) * n], q.get(j, t));
        }
    }
    // K L = Z D^-1, last column first
    for j in (0..m).rev() {
        let (left, right) = f.data.split_at_mut((j + 1) * n);
        let column = &mut left[j * n..];
        let pivot = q.get(j, j);
        column.iter_mut().for_each(|value| *value /= pivot);
        for t in j + 1..m {
            let other = &right[(t - j - 1) * n..(t - j) * n];
            subtract(column, other, q.get(t, j));
        }
    }
    if f.data.iter().all(|value| value.is_finite()) {
        Ok(())
    } else {
        Err(Error::SingularMatrix)
    }
}

/// `column = column - other * factor`.
fn subtract(column: &mut [f64], other: &[f64], factor: f64) {
    for (value, o) in column.iter_mut().zip(other) {
        *value -= o * factor;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sat::{Satellite, System};

    // Expected values are worked out by hand from the rules of RTKLIB-EX (source read),
    // with exact binary numbers; a test of a known difference takes the rule of its label,
    // and a test of a rule that only this crate has (memory, keys, input length) takes the
    // rule of its documentation.

    fn key(i: usize) -> StateKey {
        StateKey::Position(i)
    }

    fn row(v: f64, h: &[(StateKey, f64)]) -> Measurement {
        Measurement { v, h: h.to_vec() }
    }

    /// One state and one measurement. P=4, R=4, H=1, v=2, x=1. `Q = R + H'PH = 8`,
    /// `K = P*H/Q = 0.5`, `x' = 1 + 0.5*2 = 2`, `P' = (1 - 0.5*1)*4 = 2`.
    /// All values are exact in binary.
    #[test]
    fn one_state_and_one_measurement() {
        let mut s = States::new();
        s.init(key(0), 1.0, 4.0);
        update(&mut s, &[row(2.0, &[(key(0), 1.0)])], &[4.0]).unwrap();
        assert_eq!(s.value(key(0)), 2.0);
        assert_eq!(s.variance(key(0)), 2.0);
    }

    /// Two states and a measurement on the second only. x=(1,2), P=[[4,2],[2,4]], H=(0,1),
    /// R=4, v=2. `F=P*H=(2,4)`, `Q=4+4=8`, `K=F/8=(0.25,0.5)`, `x'=(1+0.5, 2+1)=(1.5,3)`,
    /// `I-K*H'=[[1,-0.25],[0,0.5]]`, `P'=[[4-0.5, 2-1],[1,2]]=[[3.5,1],[1,2]]`: the first
    /// state changes only through the covariance.
    #[test]
    fn two_states_and_a_measurement_on_the_second() {
        let mut s = States::new();
        s.init(key(0), 1.0, 4.0);
        s.init(key(1), 2.0, 4.0);
        s.set_covariance(key(0), key(1), 2.0);
        s.set_covariance(key(1), key(0), 2.0);
        update(&mut s, &[row(2.0, &[(key(1), 1.0)])], &[4.0]).unwrap();
        assert_eq!(s.value(key(0)), 1.5);
        assert_eq!(s.value(key(1)), 3.0);
        assert_eq!(s.variance(key(0)), 3.5);
        assert_eq!(s.covariance(key(0), key(1)), 1.0);
        assert_eq!(s.covariance(key(1), key(0)), 1.0);
        assert_eq!(s.variance(key(1)), 2.0);
        // without the covariance the first state does not change
        let mut t = States::new();
        t.init(key(0), 1.0, 4.0);
        t.init(key(1), 2.0, 4.0);
        update(&mut t, &[row(2.0, &[(key(1), 1.0)])], &[4.0]).unwrap();
        assert_eq!(t.value(key(0)), 1.0);
        assert_eq!(t.variance(key(0)), 4.0);
        assert_eq!(t.value(key(1)), 3.0);
        assert_eq!(t.variance(key(1)), 2.0);
    }

    /// A state with the value 0.0 keeps its value and variance, and a coefficient
    /// on it is not used; a state with the variance 0.0 is also left out. The held state
    /// is updated as in the one-state case.
    #[test]
    fn a_state_with_the_value_zero_is_not_updated() {
        let mut s = States::new();
        let bias = StateKey::Bias(0, Satellite::new(System::Gps, 1).unwrap());
        s.init(key(0), 1.0, 4.0);
        s.init(key(1), 0.0, 9.0);
        s.init(bias, 3.0, 0.0);
        update(
            &mut s,
            &[row(2.0, &[(key(0), 1.0), (key(1), 1.0), (bias, 1.0)])],
            &[4.0],
        )
        .unwrap();
        assert_eq!(s.value(key(0)), 2.0);
        assert_eq!(s.variance(key(0)), 2.0);
        assert_eq!(s.value(key(1)), 0.0);
        assert_eq!(s.variance(key(1)), 9.0);
        assert_eq!(s.covariance(key(0), key(1)), 0.0);
        assert_eq!(s.value(bias), 3.0);
        assert_eq!(s.variance(bias), 0.0);
    }

    /// Two equal rows with R=0 give `Q=[[1,1],[1,1]]`, which has no inverse; the error
    /// is `SingularMatrix` and the states do not change.
    #[test]
    fn a_singular_matrix_leaves_the_states_unchanged() {
        let mut s = States::new();
        s.init(key(0), 1.0, 1.0);
        s.init(key(1), 2.0, 1.0);
        let before = s.clone();
        let rows = [row(1.0, &[(key(0), 1.0)]), row(1.0, &[(key(0), 1.0)])];
        assert_eq!(update(&mut s, &rows, &[0.0; 4]), Err(Error::SingularMatrix));
        assert_eq!(s, before);
        // a wrong length of R is also an error and does not panic
        assert_eq!(update(&mut s, &rows, &[0.0; 3]), Err(Error::SingularMatrix));
        assert_eq!(s, before);
    }

    /// Two correlated measurements, the second on no state. P=2, x=1, H=(1, 0), v=(4,2),
    /// R=[[2,2],[2,3]]. `F=(2,0)`, `Q=R+H'F=[[4,2],[2,3]]`, `K=F*Q^-1=(0.75,-0.5)`,
    /// `x'=1+0.75*4-0.5*2=3`, `P'=(1-0.75)^2*2+K*R*K'=0.125+0.375=0.5`.
    #[test]
    fn correlated_measurements_share_the_gain() {
        let mut s = States::new();
        s.init(key(0), 1.0, 2.0);
        let rows = [row(4.0, &[(key(0), 1.0)]), row(2.0, &[])];
        update(&mut s, &rows, &[2.0, 2.0, 2.0, 3.0]).unwrap();
        assert_eq!((s.value(key(0)), s.variance(key(0))), (3.0, 0.5));
    }

    /// Without a measurement or without a used state nothing changes; an update with no
    /// used state still needs an `R` that is positive definite.
    #[test]
    fn the_edge_cases_do_not_change_the_states() {
        let mut s = States::new();
        s.init(key(0), 1.0, 4.0);
        let before = s.clone();
        update(&mut s, &[], &[]).unwrap();
        assert_eq!(s, before);
        let mut empty = States::new();
        update(&mut empty, &[row(1.0, &[(key(0), 1.0)])], &[4.0]).unwrap();
        assert_eq!(empty, States::new());
        assert_eq!(
            update(&mut empty, &[row(1.0, &[])], &[0.0]),
            Err(Error::SingularMatrix)
        );
    }

    /// `H' P H + R` that is not positive definite in `f64` is refused and nothing changes,
    /// also with no used state: `R=[[1,2],[2,1]]` (its second pivot is -3), and `R`
    /// infinite or NaN.
    ///
    /// Source: known difference KD-RK18 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn a_matrix_that_is_not_positive_definite_leaves_the_states_unchanged() {
        let mut s = States::new();
        s.init(key(0), 0.0, 9.0);
        let before = s.clone();
        let two = [row(1.0, &[]), row(1.0, &[])];
        let refused = [
            (&two[..], &[1.0, 2.0, 2.0, 1.0][..]),
            (&two[..1], &[f64::INFINITY][..]),
            (&two[..1], &[f64::NAN][..]),
        ];
        for (rows, r) in refused {
            assert_eq!(update(&mut s, rows, r), Err(Error::SingularMatrix));
            assert_eq!(s, before);
        }
    }

    /// K11: a gain that is not finite is an error, and nothing changes. `P=[[1,1e300],
    /// [1e300,1e300]]`, H=(1e-150, 0), R=0: `F=(1e-150, 1e150)`, `Q=1e-300`, and the
    /// second value of `K=F/Q` overflows to infinity.
    ///
    /// Source: known difference K11 of the module documentation of `rtklib2_core::rtk`;
    /// the expected values follow the rule of rtklib2.
    #[test]
    fn a_gain_that_is_not_finite_leaves_the_states_unchanged() {
        let mut s = States::new();
        s.init(key(0), 1.0, 1.0);
        s.init(key(1), 1.0, 1e300);
        s.set_covariance(key(0), key(1), 1e300);
        s.set_covariance(key(1), key(0), 1e300);
        let before = s.clone();
        assert_eq!(
            update(&mut s, &[row(1.0, &[(key(0), 1e-150)])], &[0.0]),
            Err(Error::SingularMatrix)
        );
        assert_eq!(s, before);
    }

    /// One state with P=1 and one measurement with H=1 and R=2^-60: the variance after the
    /// update is `P R / (P + R)`, which rounds to R. A difference of two numbers near 1 would
    /// give 0.0 and the state would leave the filter (known difference KD-RK18).
    #[test]
    fn a_small_measurement_variance_stays_above_zero() {
        let small = 1.0 / (1_u64 << 60) as f64;
        let mut s = States::new();
        s.init(key(0), 1.0, 1.0);
        update(&mut s, &[row(0.0, &[(key(0), 1.0)])], &[small]).unwrap();
        assert_eq!(s.variance(key(0)), small);
    }

    /// A key that is given twice in a row counts once, with the last value (the doc of
    /// `Measurement::h`). The result is the one of `one_state_and_one_measurement`, where
    /// the coefficient is 1; with the first value 5 it would be another.
    #[test]
    fn a_key_given_twice_uses_the_last_value() {
        let mut s = States::new();
        s.init(key(0), 1.0, 4.0);
        update(&mut s, &[row(2.0, &[(key(0), 5.0), (key(0), 1.0)])], &[4.0]).unwrap();
        assert_eq!((s.value(key(0)), s.variance(key(0))), (2.0, 2.0));
    }

    /// Three states and two correlated measurements with values that are not exact in
    /// binary: the covariance of two states is the same number on both sides.
    ///
    /// Source: the documentation of `update` (one side is computed and written to both).
    #[test]
    fn the_covariance_is_exactly_symmetric() {
        let mut s = States::new();
        for i in 0..3 {
            s.init(key(i), 1.0, 0.1 + i as f64);
        }
        for (i, j, c) in [(0, 1, 0.03), (0, 2, -0.07), (1, 2, 0.11)] {
            s.set_covariance(key(i), key(j), c);
            s.set_covariance(key(j), key(i), c);
        }
        let rows = [
            row(0.3, &[(key(0), 0.7), (key(1), -0.3)]),
            row(0.1, &[(key(1), 0.9), (key(2), 0.2)]),
        ];
        update(&mut s, &rows, &[0.013, 0.004, 0.004, 0.017]).unwrap();
        for i in 0..3 {
            for j in 0..3 {
                let (one, other) = (s.covariance(key(i), key(j)), s.covariance(key(j), key(i)));
                assert_eq!(one.to_bits(), other.to_bits(), "states {i} and {j}");
            }
        }
    }

    #[test]
    fn the_buffers_have_the_exact_capacity() {
        // Each buffer of `update` has the capacity of its length, and the builder
        // writes column by column. The shapes are those of `P`, `B` and `A` (n x n), `H`,
        // `F` which becomes `K`, and `G` (n x m), `Q` (m x m), and `x` (n x 1), for the two
        // sizes of the module documentation of `rtk`.
        let shapes = [(29, 29), (29, 36), (36, 36), (29, 1)];
        let large = [(89, 89), (89, 144), (144, 144), (89, 1)];
        for (rows, cols) in shapes.into_iter().chain(large) {
            let matrix = Matrix::from_fn(rows, cols, |i, j| (i + j * rows) as f64);
            assert_eq!(matrix.data.len(), rows * cols);
            assert_eq!(matrix.data.capacity(), rows * cols);
            for (k, value) in matrix.data.iter().enumerate() {
                assert_eq!(*value, k as f64);
            }
        }
    }
}
