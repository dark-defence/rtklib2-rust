// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use crate::coord::sum_products;
use crate::geometry::invert_finite;
use alloc::vec;
use alloc::vec::Vec;

/// Least squares by the normal equation. `rows` holds the design row (`n` values) and the
/// residual of each equation. Gives the update `dx` and the inverse `q` of the normal
/// matrix (rows one after the other), or `None` when the normal matrix cannot be inverted or
/// its inverse is not finite. The caller checks that there are at least `n` rows.
///
/// C: `lsq`, `src/rtkcmn.c:1428-1441`: `Ay=A*y`, `Q=A*A'`, `matinv`, `x=Q*Ay`
/// (`src/rtkcmn.c:1436-1438`). The sums keep the order of the C `matmul`. One owner for the
/// position and the velocity.
pub(super) fn least_squares(rows: &[(Vec<f64>, f64)], n: usize) -> Option<(Vec<f64>, Vec<f64>)> {
    let mut ay = vec![0.0; n];
    for (i, out) in ay.iter_mut().enumerate() {
        *out = sum_products(rows.iter().map(|(h, v)| h[i] * v));
    }
    let mut normal = vec![0.0; n * n];
    for (i, normal_row) in normal.chunks_exact_mut(n).enumerate() {
        for (j, out) in normal_row.iter_mut().enumerate() {
            *out = sum_products(rows.iter().map(|(h, _)| h[i] * h[j]));
        }
    }
    let q = invert_finite(n, &normal)?;
    let mut dx = vec![0.0; n];
    for (out, q_row) in dx.iter_mut().zip(q.chunks_exact(n)) {
        *out = sum_products(q_row.iter().zip(&ay).map(|(a, b)| a * b));
    }
    Some((dx, q))
}
