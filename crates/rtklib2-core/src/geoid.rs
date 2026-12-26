// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! Height of the geoid above the WGS84 ellipsoid, from the built-in model of RTKLIB-EX.
//!
//! The model is EGM96 as a grid of 1 degree, the built-in model of RTKLIB-EX. Between the
//! grid points the height is interpolated. The grid is data of the program: it takes about
//! 130 kB, and only a program that calls [`geoid_height`], directly or through a writer
//! that uses it, holds it. There are no other models and no model files.
//!
//! A height above the geoid (often called height above mean sea level) is the height above
//! the ellipsoid minus [`geoid_height`].
//!
//! The module uses only `core` items and reads no file.

mod egm96;

use crate::coord::Geodetic;

/// Longitudes of the grid, one for each degree. The next one is the first one again.
const LONGITUDES: usize = 360;

/// Latitudes of the grid, one for each degree from the south pole to the north pole.
const LATITUDES: usize = 181;

/// Millimetres of a metre: the unit of the grid.
const MM_PER_M: f32 = 1000.0;

/// Degrees of a full turn.
const FULL_TURN_DEG: f64 = 360.0;

/// Degrees from the equator to a pole.
const POLE_DEG: f64 = 90.0;

/// Longitudes from this value to 360 degrees have no height (deg). RTKLIB-EX value.
const LONGITUDE_MARGIN_DEG: f64 = 1e-12;

/// Height of the geoid above the WGS84 ellipsoid (m) at the latitude and longitude of
/// `position`. The height of `position` is not used.
///
/// The latitude is from -90 to 90 degrees. A negative longitude gets one full turn, so
/// longitudes from -180 to 180 degrees are all inside. Outside these ranges the result is
/// 0.0, as in RTKLIB-EX: a latitude beyond a pole, a longitude below -360 degrees or above
/// 360 degrees less 1e-12, which also covers 360 degrees itself and a negative value
/// within 1e-12 degrees of zero. A latitude or longitude that is NaN also gives 0.0
/// (RTKLIB-EX has no defined result there).
///
/// ```
/// use rtklib2_core::coord::Geodetic;
/// use rtklib2_core::geoid::geoid_height;
///
/// // North pole: the height of the grid of EGM96 there.
/// let pole = Geodetic::from_raw([90f64.to_radians(), 0.0, 0.0]);
/// assert!((geoid_height(&pole) - 13.606).abs() < 1e-3);
/// ```
pub fn geoid_height(position: &Geodetic) -> f64 {
    let latitude = position.latitude_rad().to_degrees();
    let mut longitude = position.longitude_rad().to_degrees();
    if longitude < 0.0 {
        longitude += FULL_TURN_DEG;
    }
    // Written as ranges that NaN is not in.
    if !(0.0..=FULL_TURN_DEG - LONGITUDE_MARGIN_DEG).contains(&longitude)
        || !(-POLE_DEG..=POLE_DEG).contains(&latitude)
    {
        return 0.0;
    }
    let north = latitude + POLE_DEG;
    let (east0, south) = (longitude as usize, north as usize);
    let (a, b) = (longitude - east0 as f64, north - south as f64);
    let east1 = (east0 + 1) % LONGITUDES;
    // The north pole has no latitude above it.
    let next = (south + 1).min(LATITUDES - 1);
    node(east0, south) * (1.0 - a) * (1.0 - b)
        + node(east1, south) * a * (1.0 - b)
        + node(east0, next) * (1.0 - a) * b
        + node(east1, next) * a * b
}

/// Height (m) of the grid point `longitude` degrees east, `latitude` degrees north of the
/// south pole, with the precision of the grid of RTKLIB-EX (`f32`).
fn node(longitude: usize, latitude: usize) -> f64 {
    let millimetres: i32 = egm96::STEPS_MM[longitude][..=latitude]
        .iter()
        .map(|&step| i32::from(step))
        .sum();
    f64::from(millimetres as f32 / MM_PER_M)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points of the RTKLIB-EX unit test `test/utest/t_geoid.c`, test `utest2`: latitude
    /// (deg), longitude (deg), geoid height (m). The heights are those of a web page that
    /// the test names; rows of 0.000 are out of range. The bound of 2.5 m is that of the
    /// test.
    const UPSTREAM_POINTS: [[f64; 3]; 22] = [
        [90.001, 80.000, 0.000],
        [-90.001, 80.000, 0.000],
        [30.000, 360.000, 0.000],
        [-30.000, -360.001, 0.000],
        [-90.000, 359.999, -29.534],
        [90.000, 80.000, 13.606],
        [-90.000, -60.000, -29.534],
        [30.000, -360.000, 35.387],
        [-30.000, 359.999, 21.409],
        [10.000, 45.000, -20.486],
        [-60.123, 135.123, -33.152],
        [19.999, 135.000, 41.602],
        [50.001, 135.000, 20.555],
        [35.000, 119.999, 4.386],
        [35.000, 150.001, 14.779],
        [20.000, 120.000, 21.269],
        [50.000, 150.000, 20.277],
        [35.000, 135.000, 36.355],
        [45.402, 141.750, 27.229],
        [24.454, 122.942, 21.652],
        [33.120, 139.797, 43.170],
        [30.000, 135.000, 36.017],
    ];

    /// The bound of the upstream test (m).
    const UPSTREAM_BOUND: f64 = 2.5;

    /// FNV-1a 64 of the 361 x 181 heights of the grid of RTKLIB-EX as `f32` little-endian,
    /// longitude by longitude. Value of the script of section 66 of
    /// `testdata/reference/commands.txt`, which reads the table of RTKLIB-EX.
    const GRID_FNV: u64 = 0xf44a_3740_44cf_9cbd;

    fn height_at(latitude_deg: f64, longitude_deg: f64) -> f64 {
        geoid_height(&Geodetic::from_raw([
            latitude_deg.to_radians(),
            longitude_deg.to_radians(),
            0.0,
        ]))
    }

    #[test]
    fn upstream_points_are_within_the_upstream_bound() {
        for [latitude, longitude, height] in UPSTREAM_POINTS {
            let found = height_at(latitude, longitude);
            if height == 0.0 {
                assert_eq!(found, 0.0, "{latitude} {longitude}");
            } else {
                assert!(
                    (found - height).abs() < UPSTREAM_BOUND,
                    "{latitude} {longitude}: {found}"
                );
            }
        }
    }

    #[test]
    fn grid_is_the_grid_of_rtklib_ex() {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for longitude in 0..=LONGITUDES {
            for latitude in 0..LATITUDES {
                let value = node(longitude % LONGITUDES, latitude) as f32;
                for byte in value.to_le_bytes() {
                    hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
        assert_eq!(hash, GRID_FNV);
    }

    #[test]
    fn nan_has_no_height() {
        assert_eq!(height_at(f64::NAN, 10.0), 0.0);
        assert_eq!(height_at(10.0, f64::NAN), 0.0);
    }
}
