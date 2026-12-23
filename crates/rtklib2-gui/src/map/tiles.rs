//! Which tiles of a map service a view needs, and the triangles that carry their
//! pictures on the globe.
//!
//! Tiles are squares of Web Mercator (EPSG method 1024) on the WGS84 ellipsoid: column
//! `x` of level `z` starts at the longitude `360 (x / 2^z) - 180` degrees, row `y` at
//! the latitude `atan(sinh(pi (1 - 2 y / 2^z)))`.

use std::f64::consts::{PI, TAU};

use eframe::egui::Vec2;
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};

use super::projection::Projection;
use super::source::{Detail, TileId};

/// The width and height of the picture of a tile (pixels).
const TILE_PIXELS: f64 = 256.0;

/// The points of the view that one pixel of a picture with letters takes, so that the
/// letters stay readable on screens with two pixels for each point (`untested`).
const TEXT_POINTS_PER_PIXEL: f64 = 0.8;

/// The places of the view, across and down, that decide the level.
const VIEW_SAMPLES: u8 = 5;

/// The old level stays while the need of the view lies this near to it.
const LEVEL_HOLD: f64 = 0.6;

/// The latitude (rad) of the place `num / den` of the way from the top of the tile
/// numbers to their bottom.
fn latitude(num: u64, den: u64) -> f64 {
    (PI - TAU * (num as f64 / den as f64)).sinh().atan()
}

/// The longitude (rad) of the place `num / den` of the way from the date line eastward.
fn longitude(num: u64, den: u64) -> f64 {
    TAU * (num as f64 / den as f64) - PI
}

/// The ECEF place on the ellipsoid.
fn ecef(lat: f64, lon: f64) -> [f64; 3] {
    geodetic_to_ecef(&Geodetic::from_raw([lat, lon, 0.0])).into_array()
}

/// The place `i` parts east and `j` parts south of the first corner of `tile`, when
/// `parts` parts make its side. The numbers are whole until the last step, so tiles
/// beside each other get the same place on their common edge.
fn tile_place(tile: TileId, i: u64, j: u64, parts: u64) -> [f64; 3] {
    let den = parts << tile.z;
    ecef(
        latitude(u64::from(tile.y) * parts + j, den),
        longitude(u64::from(tile.x) * parts + i, den),
    )
}

/// The level that the view asks for, as a number with a fraction: the middle value over
/// places of the view of the level whose pixels are as large as the pixels that are
/// wanted there.
pub(crate) fn need(projection: &Projection, detail: Detail, pixels_per_point: f32) -> f64 {
    let points_per_pixel = match detail {
        Detail::Pixels => 1.0 / f64::from(pixels_per_point),
        Detail::Text => TEXT_POINTS_PER_PIXEL,
    };
    let rect = projection.rect();
    let steps = f32::from(VIEW_SAMPLES - 1);
    let mut needs: Vec<f64> = (0..VIEW_SAMPLES * VIEW_SAMPLES)
        .filter_map(|k| {
            let across = f32::from(k % VIEW_SAMPLES) / steps;
            let down = f32::from(k / VIEW_SAMPLES) / steps;
            let pos = rect.min + Vec2::new(across * rect.width(), down * rect.height());
            let ground = projection.ground_at(pos)?;
            let metres = projection.metres_per_point_at(geodetic_to_ecef(&ground).into_array());
            let lat = ground.latitude_rad().abs().min(latitude(0, 1));
            // The size on the ground of one pixel of level 0.
            let pixel = TAU * RE_WGS84 * lat.cos() / TILE_PIXELS;
            Some((pixel / (metres * points_per_pixel)).log2())
        })
        .collect();
    needs.sort_by(f64::total_cmp);
    // The middle of the view is always on the globe, so there is a value.
    needs.get(needs.len() / 2).copied().unwrap_or(0.0)
}

/// The level for `need`: the old one while it is near enough, so the map does not jump
/// between two levels.
pub(crate) fn level(need: f64, old: Option<u8>, level_max: u8) -> u8 {
    match old {
        Some(old) if (need - f64::from(old)).abs() <= LEVEL_HOLD => old,
        // The cast keeps the value within the two limits.
        _ => need.round().clamp(0.0, f64::from(level_max)) as u8,
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Pos2, Rect};

    use super::*;
    use crate::map::projection::Camera;

    /// The middle of a view of 1000 x 620 points.
    const MIDDLE: Pos2 = Pos2::new(600.0, 360.0);

    fn projection(lat_deg: f64, lon_deg: f64, width_m: f64) -> Projection {
        let camera = Camera {
            lat: lat_deg.to_radians(),
            lon: lon_deg.to_radians(),
            width_m,
        };
        let rect = Rect::from_center_size(MIDDLE, Vec2::new(1000.0, 620.0));
        Projection::new(camera, rect)
    }

    /// The view over the Eiffel Tower, 2,000 m wide.
    fn paris() -> Projection {
        projection(48.8584, 2.2945, 2_000.0)
    }

    // The values come from a separate model of the projection and of the tile rule.
    #[test]
    fn the_need_of_a_view_is_its_middle_value() {
        for (view, ratio, expected) in [
            (paris(), 2.0, 16.65),
            (paris(), 1.0, 15.65),
            (projection(0.0, 180.0, 4_000_000.0), 1.0, 5.18),
            (projection(20.0, 10.0, 17_000_000.0), 1.0, 2.99),
            (projection(80.0, 0.0, 12_000_000.0), 2.0, 3.68),
        ] {
            let got = need(&view, Detail::Pixels, ratio);
            assert!((got - expected).abs() <= 0.05, "{ratio} {expected}: {got}");
        }
        // Pictures with letters take 0.8 points for a pixel on every screen.
        let pixels = need(&paris(), Detail::Pixels, 1.0);
        for ratio in [1.0, 2.0] {
            let text = need(&paris(), Detail::Text, ratio);
            assert!((text - (pixels - 0.8_f64.log2())).abs() < 1e-9);
        }
    }

    #[test]
    fn the_level_holds_near_its_old_value_and_stays_in_its_limits() {
        assert_eq!(level(5.55, Some(5), 23), 5);
        assert_eq!(level(5.65, Some(5), 23), 6);
        assert_eq!(level(5.55, None, 23), 6);
        assert_eq!(level(30.0, None, 19), 19);
    }

    // By the formula of EPSG method 1024.
    #[test]
    fn rows_start_at_the_latitudes_of_web_mercator() {
        for (row, levels, degrees) in [
            (1, 2, 66.513_260_44),
            (3, 3, 40.979_898_07),
            (0, 3, 85.051_128_78),
        ] {
            let got = latitude(row, 1 << levels).to_degrees();
            assert!((got - degrees).abs() < 2e-8, "{row} {levels}: {got}");
        }
    }

    // From the same separate model.
    #[test]
    fn a_tile_lies_where_it_belongs_on_the_screen() {
        let view = paris();
        let tile = TileId {
            z: 15,
            x: 16592,
            y: 11272,
        };
        for (i, expected) in [(0, [-342.76, -351.13]), (1, [60.27, 50.77])] {
            let pos = view.to_screen(tile_place(tile, i, i, 1)).expect("seen");
            let got = pos - MIDDLE;
            assert!(
                (f64::from(got.x) - expected[0]).abs() < 0.05
                    && (f64::from(got.y) - expected[1]).abs() < 0.05,
                "{got:?}"
            );
        }
    }

    #[test]
    fn tiles_beside_each_other_share_their_edge() {
        let tile = |x| TileId { z: 4, x, y: 7 };
        for j in 0..=8 {
            let (last, first) = (tile_place(tile(15), 8, j, 8), tile_place(tile(0), 0, j, 8));
            for k in 0..3 {
                assert!((last[k] - first[k]).abs() < 1e-8, "{j} {last:?} {first:?}");
            }
            assert_eq!(tile_place(tile(3), 8, j, 8), tile_place(tile(4), 0, j, 8));
        }
    }
}
