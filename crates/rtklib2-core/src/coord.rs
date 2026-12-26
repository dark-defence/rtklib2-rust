// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Coordinate transforms: ECEF, geodetic (WGS84) and local east-north-up.
//!
//! Positions and vectors have distinct types. Matrices stay row-major `[[f64; 3]; 3]`.
//! Covariance entries use squared vector units. Rotation keeps those units.
//! Floating-point operations keep the order of RTKLIB-EX, so results agree with the
//! C library to the last bit where the platform math library agrees.
//!
//! Checked constructors reject non-finite components and invalid finite angles. Raw
//! construction keeps exact values. Transforms do no validation: non-finite input
//! can give non-finite or meaningless results. No function panics.
//!
//! Checked input and typed results pass directly between functions. At latitude and
//! longitude zero, east is ECEF y, north is ECEF z and up is ECEF x:
//!
//! ```
//! use rtklib2_core::coord::{EcefVector, Geodetic, ecef_to_enu, geodetic_to_ecef};
//! let pos = Geodetic::try_new(0.0, 0.0, -12.75)?;
//! let ecef = geodetic_to_ecef(&pos);
//! assert!(ecef.x_m().is_finite());
//! let direction = EcefVector::try_new(0.3, 0.4, 0.5)?;
//! let local = ecef_to_enu(&pos, &direction);
//! assert_eq!(local.into_array(), [0.4, 0.5, 0.3]);
//! # Ok::<(), rtklib2_core::Error>(())
//! ```
//!
//! Geodetic positions cannot stand in for Cartesian positions:
//!
//! ```compile_fail,E0308
//! use rtklib2_core::coord::{Geodetic, ecef_to_geodetic};
//! let pos = Geodetic::from_raw([0.0; 3]);
//! ecef_to_geodetic(&pos);
//! ```
//!
//! A vector cannot stand in for a position, even in the same frame:
//!
//! ```compile_fail,E0308
//! use rtklib2_core::coord::{EcefVector, ecef_to_geodetic};
//! let vector = EcefVector::from_raw([1.0; 3]);
//! ecef_to_geodetic(&vector);
//! ```
//!
//! Local and Earth-fixed vector frames cannot mix:
//!
//! ```compile_fail,E0308
//! use rtklib2_core::coord::{EnuVector, Geodetic, ecef_to_enu};
//! let pos = Geodetic::from_raw([0.0; 3]);
//! let local = EnuVector::from_raw([1.0; 3]);
//! ecef_to_enu(&pos, &local);
//! ```
//!
//! Array transfer is explicit, through checked construction or `from_raw`:
//!
//! ```compile_fail,E0308
//! use rtklib2_core::coord::geodetic_to_ecef;
//! geodetic_to_ecef(&[0.0; 3]);
//! ```

use crate::Error;
use crate::consts::{FE_WGS84, RE_WGS84};
use crate::geometry::{signed_sqrt, sqrt_or_zero};
use crate::math;
use core::f64::consts::{FRAC_PI_2, PI};

/// Earth-centred, Earth-fixed Cartesian position in metres: x, y, z.
///
/// Carries no datum or reference epoch. Keep source or caller conventions. No datum
/// conversion, radius limit or origin exclusion. Use compatible positions together.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EcefPosition([f64; 3]);

impl EcefPosition {
    /// Checks three finite components, in x, y, z order. Origin stays valid.
    /// Returns [`Error::NotFinite`] for NaN or infinity.
    pub fn try_new(x_m: f64, y_m: f64, z_m: f64) -> Result<Self, Error> {
        Self::try_from([x_m, y_m, z_m])
    }

    /// Marks raw x, y, z metres without checks. Invalid values can stay invalid.
    /// Use checked construction when finite components are required.
    pub const fn from_raw(components: [f64; 3]) -> Self {
        Self(components)
    }

    /// Borrows exact x, y, z components, without conversion.
    pub const fn as_array(&self) -> &[f64; 3] {
        &self.0
    }

    /// Returns exact x, y, z components, without conversion.
    pub const fn into_array(self) -> [f64; 3] {
        self.0
    }

    /// X component in metres.
    pub const fn x_m(&self) -> f64 {
        self.0[0]
    }

    /// Y component in metres.
    pub const fn y_m(&self) -> f64 {
        self.0[1]
    }

    /// Z component in metres.
    pub const fn z_m(&self) -> f64 {
        self.0[2]
    }
}

impl TryFrom<[f64; 3]> for EcefPosition {
    type Error = Error;

    fn try_from(components: [f64; 3]) -> Result<Self, Error> {
        finite_components(&components)?;
        Ok(Self(components))
    }
}

/// Latitude and longitude in radians, ellipsoidal height in metres, on WGS84.
///
/// No degree conversion, angle wrapping or datum conversion. Raw values may lie
/// outside checked ranges. Compatible terrestrial datum and epoch remain caller duties.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geodetic([f64; 3]);

impl Geodetic {
    /// Checks finite latitude, longitude and height, in that order of components.
    /// Latitude range is `[-PI/2, PI/2]`; longitude range is `[-PI, PI]`, inclusive.
    /// Keeps signed zero, both date line endpoints and negative height.
    /// Returns [`Error::NotFinite`] before [`Error::InvalidCoordinate`].
    pub fn try_new(latitude_rad: f64, longitude_rad: f64, height_m: f64) -> Result<Self, Error> {
        Self::try_from([latitude_rad, longitude_rad, height_m])
    }

    /// Marks raw latitude, longitude and height without checks or conversion.
    /// Invalid values can stay invalid; use checked construction to validate input.
    pub const fn from_raw(components: [f64; 3]) -> Self {
        Self(components)
    }

    /// Borrows exact latitude, longitude and height, without conversion.
    pub const fn as_array(&self) -> &[f64; 3] {
        &self.0
    }

    /// Returns exact latitude, longitude and height, without conversion.
    pub const fn into_array(self) -> [f64; 3] {
        self.0
    }

    /// Latitude in radians.
    pub const fn latitude_rad(&self) -> f64 {
        self.0[0]
    }

    /// Longitude in radians.
    pub const fn longitude_rad(&self) -> f64 {
        self.0[1]
    }

    /// Height above WGS84 ellipsoid in metres.
    pub const fn height_m(&self) -> f64 {
        self.0[2]
    }
}

impl TryFrom<[f64; 3]> for Geodetic {
    type Error = Error;

    fn try_from(components: [f64; 3]) -> Result<Self, Error> {
        finite_components(&components)?;
        if !(-FRAC_PI_2..=FRAC_PI_2).contains(&components[0])
            || !(-PI..=PI).contains(&components[1])
        {
            return Err(Error::InvalidCoordinate);
        }
        Ok(Self(components))
    }
}

/// Earth-fixed vector components x, y, z, in caller units.
///
/// Carries no origin, scale or norm promise. Rotation keeps input units and does not
/// normalize direction. Compatible datum and epoch remain caller duties.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EcefVector([f64; 3]);

impl EcefVector {
    /// Checks three finite components, in x, y, z order.
    /// Returns [`Error::NotFinite`] for NaN or infinity.
    pub fn try_new(x: f64, y: f64, z: f64) -> Result<Self, Error> {
        Self::try_from([x, y, z])
    }

    /// Marks raw x, y, z components without checks. Invalid values can stay invalid.
    /// Use checked construction when finite components are required.
    pub const fn from_raw(components: [f64; 3]) -> Self {
        Self(components)
    }

    /// Borrows exact x, y, z components, without conversion.
    pub const fn as_array(&self) -> &[f64; 3] {
        &self.0
    }

    /// Returns exact x, y, z components, without conversion.
    pub const fn into_array(self) -> [f64; 3] {
        self.0
    }

    /// X component in caller units.
    pub const fn x(&self) -> f64 {
        self.0[0]
    }

    /// Y component in caller units.
    pub const fn y(&self) -> f64 {
        self.0[1]
    }

    /// Z component in caller units.
    pub const fn z(&self) -> f64 {
        self.0[2]
    }
}

impl TryFrom<[f64; 3]> for EcefVector {
    type Error = Error;

    fn try_from(components: [f64; 3]) -> Result<Self, Error> {
        finite_components(&components)?;
        Ok(Self(components))
    }
}

/// Local vector components east, north, up, in caller units.
///
/// Axes follow local east, north, up at caller origin. Stores no origin, scale or norm.
/// Rotation keeps input units; it does not normalize direction.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnuVector([f64; 3]);

impl EnuVector {
    /// Checks three finite components, in east, north, up order.
    /// Returns [`Error::NotFinite`] for NaN or infinity.
    pub fn try_new(east: f64, north: f64, up: f64) -> Result<Self, Error> {
        Self::try_from([east, north, up])
    }

    /// Marks raw east, north, up components without checks. Invalid values can stay
    /// invalid. Use checked construction when finite components are required.
    pub const fn from_raw(components: [f64; 3]) -> Self {
        Self(components)
    }

    /// Borrows exact east, north, up components, without conversion.
    pub const fn as_array(&self) -> &[f64; 3] {
        &self.0
    }

    /// Returns exact east, north, up components, without conversion.
    pub const fn into_array(self) -> [f64; 3] {
        self.0
    }

    /// East component in caller units.
    pub const fn east(&self) -> f64 {
        self.0[0]
    }

    /// North component in caller units.
    pub const fn north(&self) -> f64 {
        self.0[1]
    }

    /// Up component in caller units.
    pub const fn up(&self) -> f64 {
        self.0[2]
    }
}

impl TryFrom<[f64; 3]> for EnuVector {
    type Error = Error;

    fn try_from(components: [f64; 3]) -> Result<Self, Error> {
        finite_components(&components)?;
        Ok(Self(components))
    }
}

fn finite_components(components: &[f64; 3]) -> Result<(), Error> {
    if components.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(Error::NotFinite)
    }
}

/// Stop limit of the height iteration of `ecef_to_geodetic` (m). RTKLIB-EX value.
const HEIGHT_ITER_TOL: f64 = 1e-4;

/// Largest horizontal distance squared (m^2) that still counts as the polar axis.
/// RTKLIB-EX value.
const POLAR_AXIS_R2: f64 = 1e-12;

/// Largest number of rounds of the height iteration of `ecef_to_geodetic`. The loop of
/// RTKLIB-EX has no limit; this is the known difference K6. It keeps every input from
/// looping without end.
///
/// Why 100 is enough from about 52 km outward (known difference K6): each round
/// shrinks the step `z - zk` by a factor of at most `e2 * RE_WGS84 / |r|` (the
/// slope of the map of `z`), and the first step is at most about 42.9 km (`v * e2`
/// with `v` at most 6399594 m, the radius of curvature at the pole, gives
/// 42.84 km). For `|r|` of 52.2 km or more the factor is at most 0.818
/// (`e2 * RE_WGS84` is 42697.7 m, divided by 52200 m), and 42.9 km * 0.818^99 is
/// 0.0989 mm, below `HEIGHT_ITER_TOL` (0.1 mm), so the loop of RTKLIB-EX ends
/// within 100 rounds (a derived, sufficient bound). At the surface the factor is
/// about 0.0067 and 5 rounds are enough. Nearer to the centre of the Earth the loop
/// of RTKLIB-EX can need many more rounds (about 1300 for `[43000, 0, 1]`) and the
/// result of this function can differ from it (known difference K6).
const MAX_HEIGHT_ITER: usize = 100;

/// Eccentricity squared of the WGS84 ellipsoid.
const E2_WGS84: f64 = FE_WGS84 * (2.0 - FE_WGS84);

/// Sum of the products of the first two elements.
pub(crate) fn dot2(a: &[f64], b: &[f64]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// Sum of products in the order of the matrix product of RTKLIB-EX: starts at 0.0 and
/// adds the terms one by one.
pub(crate) fn sum_products(terms: impl Iterator<Item = f64>) -> f64 {
    let mut d = 0.0;
    for t in terms {
        d += t;
    }
    d
}

/// Euclidean norm. The sum runs from the last element to the first, as in RTKLIB-EX.
pub(crate) fn norm(a: &[f64]) -> f64 {
    let mut c = 0.0;
    for x in a.iter().rev() {
        c += x * x;
    }
    math::sqrt(c)
}

/// Transforms an ECEF position (m) to a geodetic position `[latitude (rad),
/// longitude (rad), ellipsoidal height (m)]` on the WGS84 ellipsoid.
/// No datum conversion. Caller supplies compatible datum and epoch.
///
/// On the polar axis (horizontal distance squared at most `1E-12`) the longitude is 0
/// and the latitude is `PI/2` for `z > 0` and `-PI/2` otherwise. So the point
/// `(0, 0, 0)` gives `[-PI/2, 0, -RE_WGS84]`; the positioning engine starts from this
/// point. Input that is not finite gives a result that is not finite; the function does
/// not panic and always ends.
///
/// Known difference K6: the loop of RTKLIB-EX has no limit on the number of rounds;
/// this function stops after 100 rounds. The result can differ from RTKLIB-EX only for
/// points nearer than about 52 km to the centre of the Earth, where no receiver is. For
/// every other point the result is the one of RTKLIB-EX.
///
/// ```
/// use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};
///
/// // A point at latitude 31.8 and longitude 130.4 degrees (`t_coord.c` of RTKLIB-EX).
/// let ecef = EcefPosition::from_raw([-3.5173197701E+06, 4.1316679161E+06, 3.3412651227E+06]);
/// let pos = ecef_to_geodetic(&ecef);
/// assert!((pos.latitude_rad().to_degrees() - 31.796021375).abs() < 1e-7);
/// assert!((pos.longitude_rad().to_degrees() - 130.40799917).abs() < 1e-7);
/// assert!((pos.height_m() - 68.863206206).abs() < 1e-4);
/// ```
pub fn ecef_to_geodetic(r: &EcefPosition) -> Geodetic {
    let r = r.as_array();
    let r2 = dot2(r, r);
    let mut v = RE_WGS84;
    let mut z = r[2];
    let mut zk = 0.0;
    let mut rounds = 0;
    while (z - zk).abs() >= HEIGHT_ITER_TOL && rounds < MAX_HEIGHT_ITER {
        zk = z;
        let sinp = z / math::sqrt(r2 + z * z);
        v = RE_WGS84 / math::sqrt(1.0 - E2_WGS84 * sinp * sinp);
        z = r[2] + v * E2_WGS84 * sinp;
        rounds += 1;
    }
    let lat = if r2 > POLAR_AXIS_R2 {
        math::atan(z / math::sqrt(r2))
    } else if r[2] > 0.0 {
        FRAC_PI_2
    } else {
        -FRAC_PI_2
    };
    let lon = if r2 > POLAR_AXIS_R2 {
        math::atan2(r[1], r[0])
    } else {
        0.0
    };
    Geodetic::from_raw([lat, lon, math::sqrt(r2 + z * z) - v])
}

/// Transforms a geodetic position `[latitude (rad), longitude (rad), ellipsoidal
/// height (m)]` to an ECEF position (m) on the WGS84 ellipsoid.
/// No datum conversion. Caller supplies compatible datum and epoch.
///
/// Input that is not finite gives a result that is not finite; the function does not
/// panic.
pub fn geodetic_to_ecef(pos: &Geodetic) -> EcefPosition {
    let pos = pos.as_array();
    let (sinp, cosp) = (math::sin(pos[0]), math::cos(pos[0]));
    let (sinl, cosl) = (math::sin(pos[1]), math::cos(pos[1]));
    let v = RE_WGS84 / math::sqrt(1.0 - E2_WGS84 * sinp * sinp);
    EcefPosition::from_raw([
        (v + pos[2]) * cosp * cosl,
        (v + pos[2]) * cosp * sinl,
        (v * (1.0 - E2_WGS84) + pos[2]) * sinp,
    ])
}

/// Returns the matrix that turns an ECEF vector into a local vector `[east, north,
/// up]`. The rows are the east, north and up axes in ECEF. Only latitude and
/// longitude of `pos` are used.
///
/// RTKLIB-EX stores the matrix column by column; this function returns the same matrix
/// by rows. Input that is not finite gives elements that are not finite; the function
/// does not panic.
pub fn enu_rotation(pos: &Geodetic) -> [[f64; 3]; 3] {
    let pos = pos.as_array();
    let (sinp, cosp) = (math::sin(pos[0]), math::cos(pos[0]));
    let (sinl, cosl) = (math::sin(pos[1]), math::cos(pos[1]));
    [
        [-sinl, cosl, 0.0],
        [-sinp * cosl, -sinp * sinl, cosp],
        [cosp * cosl, cosp * sinl, sinp],
    ]
}

/// Transforms an ECEF vector `r` to the local tangential frame `[east, north, up]`
/// at the geodetic position `pos` (only latitude and longitude are used).
///
/// The sums keep the loop order of the matrix product of RTKLIB-EX (start at 0.0, add
/// the products in the order of the columns). Input that is not finite gives a result
/// that is not finite; the function does not panic.
pub fn ecef_to_enu(pos: &Geodetic, r: &EcefVector) -> EnuVector {
    let r = r.as_array();
    let m = enu_rotation(pos);
    let mut e = [0.0; 3];
    for (out, row) in e.iter_mut().zip(&m) {
        *out = sum_products(row.iter().zip(r).map(|(a, b)| a * b));
    }
    EnuVector::from_raw(e)
}

/// Transforms a local vector `[east, north, up]` at the geodetic position `pos` (only
/// latitude and longitude are used) to an ECEF vector: the transpose of
/// [`enu_rotation`] times `e`. This is the inverse of [`ecef_to_enu`]. The vector keeps
/// its units.
///
/// ```
/// use rtklib2_core::coord::{EnuVector, Geodetic, enu_to_ecef};
/// // At latitude and longitude zero, up is ECEF x.
/// let pos = Geodetic::try_new(0.0, 0.0, 0.0)?;
/// let up = EnuVector::try_new(0.0, 0.0, 1.0)?;
/// assert_eq!(enu_to_ecef(&pos, &up).into_array(), [1.0, 0.0, 0.0]);
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
///
/// The sums keep the loop order of the matrix product of RTKLIB-EX. Input that is not
/// finite gives a result that is not finite; the function does not panic.
pub fn enu_to_ecef(pos: &Geodetic, e: &EnuVector) -> EcefVector {
    let e = e.as_array();
    let m = enu_rotation(pos);
    let mut r = [0.0; 3];
    for (i, out) in r.iter_mut().enumerate() {
        *out = sum_products(m.iter().zip(e).map(|(row, a)| row[i] * a));
    }
    EcefVector::from_raw(r)
}

/// The roots of a covariance, as a solution file prints them: first the roots of the
/// three terms of the diagonal, then the signed roots of the terms in row and column
/// (1, 0), (2, 1) and (2, 0). The rows and columns are those of the input (x, y, z or
/// east, north, up).
///
/// A root of the diagonal is 0.0 for a negative value and for NaN. A signed root is the
/// root of the absolute value with the sign of the value; it is NaN for NaN.
pub fn covariance_roots(covariance: &[[f64; 3]; 3]) -> ([f64; 3], [f64; 3]) {
    let q = covariance;
    let diagonal = [q[0][0], q[1][1], q[2][2]].map(sqrt_or_zero);
    let cross = [q[1][0], q[2][1], q[2][0]].map(signed_sqrt);
    (diagonal, cross)
}

/// Transforms the covariance `p` of an ECEF vector to the local frame: `Q = E*P*E'`
/// with the matrix `E` of [`enu_rotation`]. Rows and columns of the result are east,
/// north, up. `p[i][j]` is the element in row `i` and column `j`.
///
/// The loop order of the matrix product of RTKLIB-EX is kept. Input that is not finite
/// gives a result that is not finite; the function does not panic.
pub fn covariance_to_enu(pos: &Geodetic, p: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let e = enu_rotation(pos);
    // EP = E * P
    let mut ep = [[0.0; 3]; 3];
    for (ep_row, e_row) in ep.iter_mut().zip(&e) {
        for (j, out) in ep_row.iter_mut().enumerate() {
            *out = sum_products(e_row.iter().zip(p).map(|(a, p_row)| a * p_row[j]));
        }
    }
    // Q = EP * E'
    let mut q = [[0.0; 3]; 3];
    for (q_row, ep_row) in q.iter_mut().zip(&ep) {
        for (out, e_row) in q_row.iter_mut().zip(&e) {
            *out = sum_products(ep_row.iter().zip(e_row).map(|(a, b)| a * b));
        }
    }
    q
}

/// Transforms the covariance `q` of a local vector `[east, north, up]` to ECEF:
/// `P = E'*Q*E` with the matrix `E` of [`enu_rotation`]. This is the inverse of
/// [`covariance_to_enu`]. `q[i][j]` is the element in row `i` and column `j`.
///
/// The loop order of the matrix product of RTKLIB-EX is kept. Input that is not finite
/// gives a result that is not finite; the function does not panic.
pub fn covariance_to_ecef(pos: &Geodetic, q: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let e = enu_rotation(pos);
    // EQ = E' * Q
    let mut eq = [[0.0; 3]; 3];
    for (i, eq_row) in eq.iter_mut().enumerate() {
        for (j, out) in eq_row.iter_mut().enumerate() {
            *out = sum_products(e.iter().zip(q).map(|(e_row, q_row)| e_row[i] * q_row[j]));
        }
    }
    // P = EQ * E
    let mut p = [[0.0; 3]; 3];
    for (p_row, eq_row) in p.iter_mut().zip(&eq) {
        for (j, out) in p_row.iter_mut().enumerate() {
            *out = sum_products(eq_row.iter().zip(&e).map(|(a, e_row)| a * e_row[j]));
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::{FE_WGS84, RE_WGS84};
    use core::f64::consts::{FRAC_PI_2, PI};

    /// Degrees to radians.
    const D2R: f64 = PI / 180.0;
    /// Radians to degrees.
    const R2D: f64 = 180.0 / PI;

    /// By hand: a covariance with a different value in each place. The roots of 4, 9
    /// and 16 are 2, 3 and 4; the terms (1, 0), (2, 1) and (2, 0) are -0.25, 6.25 and
    /// -2.25 with the roots -0.5, 2.5 and -1.5. A zero, a negative and a NaN on the
    /// diagonal give 0.0; a NaN cross term stays NaN.
    #[test]
    fn covariance_roots_keep_order_and_sign() {
        let q = [[4.0, -0.25, -2.25], [-0.25, 9.0, 6.25], [-2.25, 6.25, 16.0]];
        assert_eq!(covariance_roots(&q), ([2.0, 3.0, 4.0], [-0.5, 2.5, -1.5]));
        let q = [[0.0, 0.0, 0.0], [0.0, -1.0, 0.0], [f64::NAN, 0.0, f64::NAN]];
        let (diagonal, cross) = covariance_roots(&q);
        assert_eq!(diagonal, [0.0; 3]);
        assert_eq!((cross[0], cross[1]), (0.0, 0.0));
        assert!(cross[2].is_nan());
    }

    /// Interface properties: exact component order, finite checks and raw bits.
    #[test]
    fn ecef_position_construction() {
        let components = [1.25, -2.5, 3.75];
        let position = EcefPosition::try_new(1.25, -2.5, 3.75).unwrap();
        assert_eq!(position, EcefPosition::try_from(components).unwrap());
        assert_eq!([position.x_m(), position.y_m(), position.z_m()], components);
        assert_eq!(position.as_array(), &components);
        assert_eq!(position.into_array(), components);
        assert_eq!(
            EcefPosition::try_new(0.0, 0.0, 0.0).unwrap().into_array(),
            [0.0; 3]
        );
        assert!(EcefPosition::try_new(f64::MAX, f64::MIN, -0.0).is_ok());
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for slot in 0..3 {
                let mut values = components;
                values[slot] = bad;
                assert_eq!(EcefPosition::try_from(values), Err(Error::NotFinite));
                assert_eq!(
                    EcefPosition::try_new(values[0], values[1], values[2]),
                    Err(Error::NotFinite)
                );
            }
        }
    }

    /// Interface properties: ECEF vector order, no norm check and finite checks.
    #[test]
    fn ecef_vector_construction() {
        let values = [1.25, -2.5, 3.75];
        let vector = EcefVector::try_new(1.25, -2.5, 3.75).unwrap();
        assert_eq!(vector, EcefVector::try_from(values).unwrap());
        assert_eq!([vector.x(), vector.y(), vector.z()], values);
        assert_eq!(vector.as_array(), &values);
        assert_eq!(vector.into_array(), values);
        assert!(EcefVector::try_new(0.0, 0.0, 0.0).is_ok());
        assert!(EcefVector::try_new(f64::MAX, f64::MIN, -0.0).is_ok());
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for slot in 0..3 {
                let mut values = values;
                values[slot] = bad;
                assert_eq!(EcefVector::try_from(values), Err(Error::NotFinite));
                assert_eq!(
                    EcefVector::try_new(values[0], values[1], values[2]),
                    Err(Error::NotFinite)
                );
            }
        }
    }

    /// Interface properties: ENU vector order, no norm check and finite checks.
    #[test]
    fn enu_vector_construction() {
        let values = [1.25, -2.5, 3.75];
        let vector = EnuVector::try_new(1.25, -2.5, 3.75).unwrap();
        assert_eq!(vector, EnuVector::try_from(values).unwrap());
        assert_eq!([vector.east(), vector.north(), vector.up()], values);
        assert_eq!(vector.as_array(), &values);
        assert_eq!(vector.into_array(), values);
        assert!(EnuVector::try_new(0.0, 0.0, 0.0).is_ok());
        assert!(EnuVector::try_new(f64::MAX, f64::MIN, -0.0).is_ok());
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for slot in 0..3 {
                let mut values = values;
                values[slot] = bad;
                assert_eq!(EnuVector::try_from(values), Err(Error::NotFinite));
                assert_eq!(
                    EnuVector::try_new(values[0], values[1], values[2]),
                    Err(Error::NotFinite)
                );
            }
        }
    }

    /// Interface properties: angle endpoints, negative height and exact supplied bits.
    #[test]
    fn geodetic_checked_boundaries() {
        for values in [
            [0.25, -0.5, -12.75],
            [-FRAC_PI_2, -PI, f64::MIN],
            [FRAC_PI_2, PI, f64::MAX],
            [0.0, -0.0, -0.0],
            [-0.0, 0.0, 0.0],
        ] {
            let position = Geodetic::try_new(values[0], values[1], values[2]).unwrap();
            assert_eq!(position, Geodetic::try_from(values).unwrap());
            assert_eq!(
                position.as_array().map(f64::to_bits),
                values.map(f64::to_bits)
            );
            assert_eq!(
                [
                    position.latitude_rad(),
                    position.longitude_rad(),
                    position.height_m()
                ]
                .map(f64::to_bits),
                values.map(f64::to_bits)
            );
            assert_eq!(
                position.into_array().map(f64::to_bits),
                values.map(f64::to_bits)
            );
        }
        let outside_latitude = f64::from_bits(FRAC_PI_2.to_bits() + 1);
        let outside_longitude = f64::from_bits(PI.to_bits() + 1);
        for values in [
            [outside_latitude, 0.0, 0.0],
            [-outside_latitude, 0.0, 0.0],
            [0.0, outside_longitude, 0.0],
            [0.0, -outside_longitude, 0.0],
        ] {
            assert_eq!(Geodetic::try_from(values), Err(Error::InvalidCoordinate));
            assert_eq!(
                Geodetic::from_raw(values).into_array().map(f64::to_bits),
                values.map(f64::to_bits)
            );
            assert_eq!(
                Geodetic::try_new(values[0], values[1], values[2]),
                Err(Error::InvalidCoordinate)
            );
        }
    }

    /// Non-finite components take priority, even with other finite invalid angles.
    #[test]
    fn geodetic_nonfinite_error_priority() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for slot in 0..3 {
                let mut values = [PI, 2.0 * PI, -5.0];
                values[slot] = bad;
                assert_eq!(Geodetic::try_from(values), Err(Error::NotFinite));
                assert_eq!(
                    Geodetic::try_new(values[0], values[1], values[2]),
                    Err(Error::NotFinite)
                );
            }
        }
    }

    /// Interface properties: transparent payload, traits and exact checked/raw bits.
    #[test]
    fn coordinate_payloads_keep_bits() {
        fn payload<T: Copy + Clone + core::fmt::Debug + PartialEq>() {
            assert_eq!(core::mem::size_of::<T>(), core::mem::size_of::<[f64; 3]>());
            assert_eq!(
                core::mem::align_of::<T>(),
                core::mem::align_of::<[f64; 3]>()
            );
        }
        macro_rules! check {
            ($kind:ty, $first:ident, $second:ident, $third:ident) => {{
                payload::<$kind>();
                for bits in [
                    [0, 0x8000_0000_0000_0000, 0x7ff8_1234_5678_9abc],
                    [0x7ff0_0000_0000_0000, 0xfff0_0000_0000_0000, 1],
                    [
                        0xfff8_1234_5678_9abc,
                        0x7ff0_0000_0000_0001,
                        0x8000_0000_0000_0001,
                    ],
                ] {
                    let raw = <$kind>::from_raw(bits.map(f64::from_bits));
                    assert_eq!(raw.as_array().map(f64::to_bits), bits);
                    assert_eq!(
                        [raw.$first(), raw.$second(), raw.$third()].map(f64::to_bits),
                        bits
                    );
                    assert_eq!(raw.into_array().map(f64::to_bits), bits);
                }
                for values in [[0.25, -0.5, -12.75], [0.0, -0.0, -0.0], [-0.0, 0.0, 0.0]] {
                    let checked = <$kind>::try_from(values).unwrap();
                    let named = <$kind>::try_new(values[0], values[1], values[2]).unwrap();
                    let bits = values.map(f64::to_bits);
                    assert_eq!(checked.as_array().map(f64::to_bits), bits);
                    assert_eq!(checked.into_array().map(f64::to_bits), bits);
                    assert_eq!(named.into_array().map(f64::to_bits), bits);
                }
            }};
        }
        check!(EcefPosition, x_m, y_m, z_m);
        check!(Geodetic, latitude_rad, longitude_rad, height_m);
        check!(EcefVector, x, y, z);
        check!(EnuVector, east, north, up);
    }

    // Source of the expected values: RTKLIB-EX unit test `t_coord.c` (17 values of
    // `utest1`, the loop of `utest2`, 12 values of the ECEF to ENU part and 3 of the
    // reverse part of `utest3`).

    /// `utest1` of `t_coord.c`: the geodetic position of an ECEF position.
    #[test]
    fn utest1_ecef_to_geodetic() {
        // Origin
        let pos = ecef_to_geodetic(&EcefPosition::from_raw([0.0, 0.0, 0.0])).into_array();
        assert!(pos[2] < 0.0);
        // X axis; exact zeros
        let pos = ecef_to_geodetic(&EcefPosition::from_raw([10000000.0, 0.0, 0.0])).into_array();
        assert!(pos[0] == 0.0 && pos[1] == 0.0 && pos[2] > 0.0);
        // Y axis
        let pos = ecef_to_geodetic(&EcefPosition::from_raw([0.0, 10000000.0, 0.0])).into_array();
        assert!(pos[0] == 0.0 && (pos[1] - PI / 2.0).abs() < 1e-6 && pos[2] > 0.0);
        // +Z axis
        let pos = ecef_to_geodetic(&EcefPosition::from_raw([0.0, 0.0, 10000000.0])).into_array();
        assert!((pos[0] - PI / 2.0).abs() < 1e-6 && pos[2] > 0.0);
        // -Z axis
        let pos = ecef_to_geodetic(&EcefPosition::from_raw([0.0, 0.0, -10000000.0])).into_array();
        assert!((pos[0] + PI / 2.0).abs() < 1e-6 && pos[2] > 0.0);
        // Point in the northern hemisphere
        let pos = ecef_to_geodetic(&EcefPosition::from_raw([
            -3.5173197701E+06,
            4.1316679161E+06,
            3.3412651227E+06,
        ]))
        .into_array();
        assert!((pos[0] * R2D - 3.1796021375E+01).abs() < 1e-7);
        assert!((pos[1] * R2D - 1.3040799917E+02).abs() < 1e-7);
        assert!((pos[2] - 6.8863206206E+01).abs() < 1e-4);
        // Point in the southern hemisphere
        let pos = ecef_to_geodetic(&EcefPosition::from_raw([
            -3.5173197701E+06,
            4.1316679161E+06,
            -3.3412651227E+06,
        ]))
        .into_array();
        assert!((pos[0] * R2D + 3.1796021375E+01).abs() < 1e-7);
        assert!((pos[1] * R2D - 1.3040799917E+02).abs() < 1e-7);
        assert!((pos[2] - 6.8863206206E+01).abs() < 1e-4);
    }

    /// `utest2` of `t_coord.c`: ECEF position of a geodetic position, then back, on a
    /// grid.
    #[test]
    fn utest2_geodetic_round_trip() {
        let mut count = 0;
        let mut lat = -90.0;
        while lat <= 90.0 {
            let mut lon = -180.0;
            while lon < 180.0 {
                let mut h = -10.0;
                while h < 10000.0 {
                    let r = geodetic_to_ecef(&Geodetic::from_raw([lat * D2R, lon * D2R, h]));
                    let posi = ecef_to_geodetic(&r).into_array();
                    let at_pole = lat == -90.0 || lat == 90.0;
                    assert!((lat - posi[0] * R2D).abs() < 1e-7, "lat {lat} {lon} {h}");
                    assert!(
                        at_pole || (lon - posi[1] * R2D).abs() < 1e-7,
                        "lon {lat} {lon} {h}"
                    );
                    assert!((h - posi[2]).abs() < 1e-4, "h {lat} {lon} {h}");
                    count += 1;
                    h += 100.0;
                }
                lon += 5.0;
            }
            lat += 5.0;
        }
        assert_eq!(count, 37 * 72 * 101);
    }

    /// `utest3` of `t_coord.c`, the ECEF to ENU part.
    #[test]
    fn utest3_ecef_to_enu() {
        let pos1 = Geodetic::from_raw([0.000 * D2R, 0.000 * D2R, 0.0]);
        let pos2 = Geodetic::from_raw([35.000 * D2R, 140.000 * D2R, 0.0]);
        // exact values
        assert_eq!(
            ecef_to_enu(&pos1, &EcefVector::from_raw([1.0, 0.0, 0.0])).into_array(),
            [0.0, 0.0, 1.0]
        );
        assert_eq!(
            ecef_to_enu(&pos1, &EcefVector::from_raw([0.0, 1.0, 0.0])).into_array(),
            [1.0, 0.0, 0.0]
        );
        assert_eq!(
            ecef_to_enu(&pos1, &EcefVector::from_raw([0.0, 0.0, 1.0])).into_array(),
            [0.0, 1.0, 0.0]
        );
        // tolerance 1E-6
        let e = ecef_to_enu(&pos2, &EcefVector::from_raw([0.3, 0.4, 0.5])).into_array();
        assert!((e[0] + 0.499254).abs() < 1e-6);
        assert!((e[1] - 0.393916).abs() < 1e-6);
        assert!((e[2] - 0.309152).abs() < 1e-6);
    }

    /// `utest3` of `t_coord.c`, the reverse part: the local vector of 0.3, 0.4, 0.5
    /// turns back to it at 35 N 140 E.
    #[test]
    fn utest3_enu_to_ecef() {
        let pos2 = Geodetic::from_raw([35.000 * D2R, 140.000 * D2R, 0.0]);
        let e = ecef_to_enu(&pos2, &EcefVector::from_raw([0.3, 0.4, 0.5]));
        let r = enu_to_ecef(&pos2, &e).into_array();
        assert!((r[0] - 0.3).abs() < 1e-6);
        assert!((r[1] - 0.4).abs() < 1e-6);
        assert!((r[2] - 0.5).abs() < 1e-6);
    }

    /// The origin gives latitude -PI/2, longitude 0 and height -RE_WGS84.
    /// Source: RTKLIB-EX source, read.
    #[test]
    fn origin_gives_south_pole_and_minus_radius() {
        assert_eq!(
            ecef_to_geodetic(&EcefPosition::from_raw([0.0, 0.0, 0.0])).into_array(),
            [-FRAC_PI_2, 0.0, -RE_WGS84]
        );
    }

    /// Bad input must not panic and must not loop forever.
    #[test]
    fn not_finite_input_does_not_panic() {
        let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX];
        for &a in &bad {
            let _ = ecef_to_geodetic(&EcefPosition::from_raw([a, a, a])).into_array();
            let _ = ecef_to_geodetic(&EcefPosition::from_raw([1.0, 2.0, a])).into_array();
            let _ = geodetic_to_ecef(&Geodetic::from_raw([a, a, a])).into_array();
            let _ = enu_rotation(&Geodetic::from_raw([a, a, a]));
            let _ = ecef_to_enu(
                &Geodetic::from_raw([a, a, a]),
                &EcefVector::from_raw([a, a, a]),
            )
            .into_array();
            let _ = enu_to_ecef(
                &Geodetic::from_raw([a, a, a]),
                &EnuVector::from_raw([a, a, a]),
            )
            .into_array();
            let _ = covariance_to_enu(&Geodetic::from_raw([a, a, a]), &[[a; 3]; 3]);
        }
    }

    /// Rows of the rotation matrix have norm 1 and are orthogonal.
    #[test]
    fn enu_rotation_is_orthonormal() {
        for pos in [
            [0.0, 0.0, 0.0],
            [35.0 * D2R, 140.0 * D2R, 0.0],
            [-80.0 * D2R, -170.0 * D2R, 5.0],
            [PI / 2.0, 1.0, 0.0],
        ] {
            let m = enu_rotation(&Geodetic::from_raw(pos));
            for (i, ri) in m.iter().enumerate() {
                for (j, rj) in m.iter().enumerate() {
                    let d: f64 = ri.iter().zip(rj).map(|(a, b)| a * b).sum();
                    let want = if i == j { 1.0 } else { 0.0 };
                    assert!((d - want).abs() < 1e-15, "rows {i} {j} at {pos:?}");
                }
            }
        }
    }

    /// At latitude 0 and longitude 0, east is ECEF y, north is ECEF z and up is
    /// ECEF x.
    #[test]
    fn enu_axes_at_origin_of_angles() {
        let m = enu_rotation(&Geodetic::from_raw([0.0, 0.0, 0.0]));
        assert_eq!(m[0], [0.0, 1.0, 0.0]);
        assert_eq!(m[1], [0.0, 0.0, 1.0]);
        assert_eq!(m[2], [1.0, 0.0, 0.0]);
    }

    /// The covariance of the identity is the identity.
    #[test]
    fn covariance_of_identity_is_identity() {
        let id = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        for pos in [
            [35.0 * D2R, 140.0 * D2R, 0.0],
            [-80.0 * D2R, -170.0 * D2R, 0.0],
        ] {
            let q = covariance_to_enu(&Geodetic::from_raw(pos), &id);
            for (i, (q_row, id_row)) in q.iter().zip(&id).enumerate() {
                for (j, (a, b)) in q_row.iter().zip(id_row).enumerate() {
                    assert!((a - b).abs() < 1e-15, "{i} {j}");
                }
            }
        }
    }

    /// Derived: at latitude 0 and longitude 0 the rows are (y, z, x), so
    /// `Q[i][j] = P[perm[i]][perm[j]]` with perm = (1, 2, 0). A matrix that is not
    /// symmetric shows a swap of row and column.
    #[test]
    fn covariance_index_convention() {
        let p = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]];
        let q = covariance_to_enu(&Geodetic::from_raw([0.0, 0.0, 0.0]), &p);
        assert_eq!(q, [[5.0, 6.0, 4.0], [8.0, 9.0, 7.0], [2.0, 3.0, 1.0]]);
    }

    /// The covariance to ECEF is the inverse of the covariance to ENU because `E` is
    /// orthonormal: three made-up symmetric matrices at three positions, relative error
    /// below 1e-12.
    #[test]
    fn covariance_to_ecef_inverts_covariance_to_enu() {
        let matrices: [[[f64; 3]; 3]; 3] = [
            [[4.0, 1.0, 0.5], [1.0, 3.0, -0.25], [0.5, -0.25, 2.0]],
            [[100.0, -20.0, 5.0], [-20.0, 50.0, 10.0], [5.0, 10.0, 25.0]],
            [
                [0.01, 0.002, -0.003],
                [0.002, 0.04, 0.001],
                [-0.003, 0.001, 0.09],
            ],
        ];
        let positions = [
            [35.0 * D2R, 140.0 * D2R, 0.0],
            [-80.0 * D2R, -170.0 * D2R, 1000.0],
            [10.0 * D2R, 30.0 * D2R, 0.0],
        ];
        for (m, p) in matrices.iter().zip(&positions) {
            let scale = m.iter().flatten().fold(0.0_f64, |a, x| a.max(x.abs()));
            let back = covariance_to_ecef(
                &Geodetic::from_raw(*p),
                &covariance_to_enu(&Geodetic::from_raw(*p), m),
            );
            for (back_row, m_row) in back.iter().zip(m) {
                for (a, b) in back_row.iter().zip(m_row) {
                    assert!((a - b).abs() <= 1e-12 * scale, "{a} {b}");
                }
            }
        }
    }

    /// The covariance to ECEF at latitude 0 and longitude 0: `E` has the rows (y, z,
    /// x), so `P[i][j] = sum E[a][i]*Q[a][b]*E[b][j]` gives `P[1][1] = Q[0][0]`,
    /// `P[1][2] = Q[0][1]`, `P[2][0] = Q[1][2]` and so on. Worked out by hand for a
    /// matrix that is not symmetric.
    #[test]
    fn covariance_to_ecef_at_origin_is_a_permutation() {
        let q = [[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]];
        let p = covariance_to_ecef(&Geodetic::from_raw([0.0, 0.0, 100.0]), &q);
        assert_eq!(p, [[9.0, 7.0, 8.0], [3.0, 1.0, 2.0], [6.0, 4.0, 5.0]]);
    }

    /// Derived: `geodetic_to_ecef` at known points (equator on the prime meridian,
    /// and the pole: `b = a*(1-f)`).
    #[test]
    fn geodetic_to_ecef_known_points() {
        let r = geodetic_to_ecef(&Geodetic::from_raw([0.0, 0.0, 100.0])).into_array();
        assert!((r[0] - (RE_WGS84 + 100.0)).abs() < 1e-9 && r[1] == 0.0 && r[2] == 0.0);
        let r = geodetic_to_ecef(&Geodetic::from_raw([FRAC_PI_2, 0.0, 0.0])).into_array();
        // WGS84 semi-minor axis, NIMA TR8350.2: 6356752.3142 m
        assert!((r[2] - 6356752.3142).abs() < 1e-3);
    }

    /// The loop of the geodetic conversion without a round limit, written here as a
    /// derivation. Returns the position and the number of rounds.
    /// A cap of one million rounds only keeps the test itself from hanging.
    fn c_ecef2pos(r: &[f64; 3]) -> ([f64; 3], usize) {
        let e2 = FE_WGS84 * (2.0 - FE_WGS84);
        let r2 = r[0] * r[0] + r[1] * r[1];
        let (mut v, mut z, mut zk, mut rounds) = (RE_WGS84, r[2], 0.0_f64, 0);
        while (z - zk).abs() >= 1e-4 && rounds < 1_000_000 {
            zk = z;
            let sinp = z / (r2 + z * z).sqrt();
            v = RE_WGS84 / (1.0 - e2 * sinp * sinp).sqrt();
            z = r[2] + v * e2 * sinp;
            rounds += 1;
        }
        let lat = if r2 > 1e-12 {
            (z / r2.sqrt()).atan()
        } else if r[2] > 0.0 {
            PI / 2.0
        } else {
            -PI / 2.0
        };
        let lon = if r2 > 1e-12 { r[1].atan2(r[0]) } else { 0.0 };
        ([lat, lon, (r2 + z * z).sqrt() - v], rounds)
    }

    /// Known difference K6: the limit `MAX_HEIGHT_ITER` of rounds. Points at the
    /// surface and at 60 km from the centre need fewer rounds than the limit, so the
    /// result is exactly the one of the loop without limit. The point `[43000, 0, 1]` is
    /// near the centre; the loop without limit needs more rounds than the limit there
    /// and the result differs.
    #[test]
    fn k6_iteration_limit() {
        let same = [
            [-3.5173197701E+06, 4.1316679161E+06, 3.3412651227E+06], // `t_coord.c`
            [4.5e6, 3.0e6, 4.5e6],   // 7.04e6 m from the centre, 5 rounds
            [30000.0, 0.0, 51961.5], // 60.0 km from the centre
        ];
        for r in same {
            let (c, rounds) = c_ecef2pos(&r);
            assert!(
                rounds > 0 && rounds < MAX_HEIGHT_ITER,
                "{r:?}: {rounds} rounds"
            );
            assert_eq!(
                ecef_to_geodetic(&EcefPosition::from_raw(r)).into_array(),
                c,
                "{r:?}"
            );
        }
        let r = [43000.0, 0.0, 1.0];
        let (c, rounds) = c_ecef2pos(&r);
        assert!(rounds > MAX_HEIGHT_ITER, "{rounds} rounds");
        let rust = ecef_to_geodetic(&EcefPosition::from_raw(r)).into_array();
        assert!(rust.iter().all(|x| x.is_finite()));
        assert_ne!(rust[0], c[0]);
    }
}
