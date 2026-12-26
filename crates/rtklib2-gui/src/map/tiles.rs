//! Which tiles of a map service a view needs, and the triangles that carry their
//! pictures on the globe.
//!
//! Tiles are squares of Web Mercator (EPSG method 1024) on the WGS84 ellipsoid: column
//! `x` of level `z` starts at the longitude `360 (x / 2^z) - 180` degrees, row `y` at
//! the latitude `atan(sinh(pi (1 - 2 y / 2^z)))`.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use eframe::egui::{Color32, Mesh, Pos2, Rect, TextureId, Vec2, epaint::Vertex};
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};

use super::projection::Projection;
use super::source::{Detail, Source, TileId};
use super::world::Ball;

/// The width and height of the picture of a tile (pixels).
const TILE_PIXELS: f64 = 256.0;

/// The points of the view that one pixel of a picture with letters takes, so that the
/// letters stay readable on screens with two pixels for each point (`untested`).
const TEXT_POINTS_PER_PIXEL: f64 = 0.8;

/// The places of the view, across and down, that decide the level.
const VIEW_SAMPLES: u8 = 5;

/// The parts of a tile, across and down, whose corners give the ball around it.
const BALL_PARTS: u64 = 4;

/// The old level stays while the need of the view lies this near to it.
const LEVEL_HOLD: f64 = 0.6;

/// The places on the edge of the globe that tell where it lies in the view.
const GLOBE_EDGE_PLACES: usize = 64;

/// The part of the globe in the view, across and down, whose places give the level. At
/// the edge of the globe the ground is seen from the side.
const MIDDLE_PART: f32 = 0.8;

/// The most tiles of one layer (`untested`).
pub(crate) const TILES_MAX: usize = 320;

/// The coarsest level whose tiles are skipped when the view does not show them. A ball
/// around a larger tile says little.
const FIRST_SKIP_LEVEL: u8 = 3;

/// The cells of a tile, across and down, are the smallest power of two whose square,
/// times the tiles across the world, reaches this number: flat triangles then stay
/// within about one point of the globe.
const CELLS_ACROSS_WORLD: u64 = 800;

/// The places of the last latitude with pictures that are looked up in the view.
const CAP_EDGE_PLACES: u32 = 72;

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

/// The ground under places of `rect`: corners, edges and places between them. A place
/// beside the globe gives none.
fn ground_in(projection: &Projection, rect: Rect) -> impl Iterator<Item = Geodetic> {
    let steps = f32::from(VIEW_SAMPLES - 1);
    (0..VIEW_SAMPLES * VIEW_SAMPLES).filter_map(move |k| {
        let across = f32::from(k % VIEW_SAMPLES) / steps;
        let down = f32::from(k / VIEW_SAMPLES) / steps;
        projection.ground_at(rect.min + Vec2::new(across * rect.width(), down * rect.height()))
    })
}

/// The middle part of the globe in the view. When the eye is near, that is the middle
/// part of the view.
fn globe_part(projection: &Projection) -> Rect {
    let edge = projection.edge_of_globe(GLOBE_EDGE_PLACES);
    let edge: Vec<Pos2> = edge
        .into_iter()
        .filter_map(|place| projection.to_screen(place))
        .collect();
    let globe = projection.rect().intersect(Rect::from_points(&edge));
    globe.scale_from_center(MIDDLE_PART)
}

/// The size on the ground of one pixel of level 0 at the latitude `lat` (rad), in
/// metres. Beyond the last row of tiles it is that of the last row.
pub(crate) fn pixel_metres(lat: f64) -> f64 {
    TAU * RE_WGS84 * lat.abs().min(latitude(0, 1)).cos() / TILE_PIXELS
}

/// The level that the view asks for, as a number with a fraction: the middle value over
/// places of the globe in the view of the level whose pixels are as large as the pixels
/// that are wanted there.
pub(crate) fn need(projection: &Projection, detail: Detail, pixels_per_point: f32) -> f64 {
    let points_per_pixel = match detail {
        Detail::Pixels => 1.0 / f64::from(pixels_per_point),
        Detail::Text => TEXT_POINTS_PER_PIXEL,
    };
    let mut needs: Vec<f64> = ground_in(projection, globe_part(projection))
        .map(|ground| {
            let metres = projection.metres_per_point_at(geodetic_to_ecef(&ground).into_array());
            let pixel = pixel_metres(ground.latitude_rad());
            (pixel / (metres * points_per_pixel)).log2()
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

/// The ball around places of `tile`, and with `pole` also around the pole that the first
/// or the last row reaches.
fn ball_of(tile: TileId, pole: Option<f64>) -> Ball {
    #[cfg(test)]
    tests::BALLS.with(|balls| balls.set(balls.get() + 1));
    let places: Vec<[f64; 3]> = (0..=BALL_PARTS)
        .flat_map(|j| (0..=BALL_PARTS).map(move |i| tile_place(tile, i, j, BALL_PARTS)))
        .chain(pole.map(|lat| ecef(lat, 0.0)))
        .collect();
    Ball::around(places.iter().copied())
}

/// Whether the view shows ground between the pole at latitude `pole` and the last
/// latitude that has pictures: a place of that circle is in the view, or the view lies
/// past it.
fn shows_cap(projection: &Projection, pole: f64) -> bool {
    let edge = latitude(0, 1);
    let circle = (0..CAP_EDGE_PLACES).any(|k| {
        let lon = TAU * f64::from(k) / f64::from(CAP_EDGE_PLACES);
        let place = ecef(edge.copysign(pole), lon);
        projection.horizon(place) > 0.0
            && projection
                .to_screen(place)
                .is_some_and(|pos| projection.rect().contains(pos))
    });
    circle
        || ground_in(projection, projection.rect()).any(|g| g.latitude_rad() * pole.signum() > edge)
}

/// The ball of `tile` when the view may show the tile. A tile of the first or the last
/// row also reaches to a pole. The ball around all of it is far larger than its part
/// with a picture, so it counts only when `caps`, north and south, say that the view
/// shows the ground near that pole.
fn seen(projection: &Projection, caps: [bool; 2], tile: TileId) -> Option<Ball> {
    let shows = |ball: Ball| projection.shows(ball.middle, ball.radius_m);
    let body = ball_of(tile, None);
    if shows(body) {
        return Some(body);
    }
    let last = (1_u32 << tile.z) - 1;
    let north = tile.y == 0 && caps[0] && shows(ball_of(tile, Some(FRAC_PI_2)));
    let south = tile.y == last && caps[1] && shows(ball_of(tile, Some(-FRAC_PI_2)));
    (north || south).then_some(body)
}

/// The level and its tiles that the view may show, those near the target first: `wanted`,
/// or the last level before it that has at most [`TILES_MAX`] tiles. Each level is made
/// from the tiles of the one before, so no level is looked through twice.
fn tiles_down_to(projection: &Projection, wanted: u8) -> (u8, Vec<TileId>) {
    let caps = [FRAC_PI_2, -FRAC_PI_2].map(|pole| shows_cap(projection, pole));
    let whole = TileId { z: 0, x: 0, y: 0 };
    let mut found = vec![(ball_of(whole, None).middle, whole)];
    let mut level = 0;
    while level < wanted {
        let children = found.iter().flat_map(|&(_, tile)| {
            (0..4).map(move |k| TileId {
                z: tile.z + 1,
                x: 2 * tile.x + k % 2,
                y: 2 * tile.y + k / 2,
            })
        });
        let next: Vec<_> = children
            .filter_map(|tile| {
                let ball = if tile.z < FIRST_SKIP_LEVEL {
                    Some(ball_of(tile, None))
                } else {
                    seen(projection, caps, tile)
                };
                ball.map(|ball| (ball.middle, tile))
            })
            .take(TILES_MAX + 1)
            .collect();
        if next.len() > TILES_MAX {
            break;
        }
        found = next;
        level += 1;
    }
    let target = projection.target();
    let away = |p: &[f64; 3]| -> f64 { (0..3).map(|i| (p[i] - target[i]).powi(2)).sum() };
    found.sort_by(|a, b| away(&a.0).total_cmp(&away(&b.0)));
    (level, found.into_iter().map(|(_, tile)| tile).collect())
}

/// The level and the tiles of one layer of `source`. `old` is the level of the frame
/// before. A level with too many tiles gives way to a coarser one.
pub(crate) fn view(
    projection: &Projection,
    source: &Source,
    pixels_per_point: f32,
    old: Option<u8>,
) -> (u8, Vec<TileId>) {
    let need = need(projection, source.detail, pixels_per_point);
    tiles_down_to(projection, level(need, old, source.level_max))
}

/// One corner of a triangle that is cut at the horizon: a corner of the triangle, when
/// `from` and `to` are the same, or the place a part `t` of the way between two.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Corner {
    pub(crate) place: [f64; 3],
    pub(crate) from: usize,
    pub(crate) to: usize,
    pub(crate) t: f64,
}

/// The part of a triangle that the eye sees, as a ring of up to 4 corners, and their
/// count. `horizon` holds [`Projection::horizon`] of the three `places`.
pub(crate) fn cut(places: [[f64; 3]; 3], horizon: [f64; 3]) -> ([Corner; 4], usize) {
    let mut ring = [Corner::default(); 4];
    let mut len = 0;
    for a in 0..3 {
        let b = (a + 1) % 3;
        let seen = horizon[a] > 0.0;
        if seen {
            ring[len] = Corner {
                place: places[a],
                from: a,
                to: a,
                t: 0.0,
            };
            len += 1;
        }
        if seen != (horizon[b] > 0.0) {
            let t = horizon[a] / (horizon[a] - horizon[b]);
            let (p, q) = (places[a], places[b]);
            let place = std::array::from_fn(|n| p[n] + (q[n] - p[n]) * t);
            ring[len] = Corner {
                place,
                from: a,
                to: b,
                t,
            };
            len += 1;
        }
    }
    (ring, len)
}

/// The cells of a tile of level `z`, across and down.
fn cells(z: u8) -> u64 {
    let mut cells: u64 = 1;
    while (cells * cells) << z < CELLS_ACROSS_WORLD {
        cells *= 2;
    }
    cells
}

/// A corner of the grid of a tile.
#[derive(Clone, Copy)]
struct Point {
    place: [f64; 3],
    horizon: f64,
    /// The part of the picture, from 0 to 1, across and down.
    uv: [f64; 2],
}

/// The grid of `tile` by rows, with the columns of each row, and the count of columns.
/// The picture is the one of `picture`, the tile itself or a coarser one that holds it.
/// Service pictures end near 85 degrees: from there to each pole one more row of cells
/// repeats the edge of the picture, so there is no hole.
fn grid(projection: &Projection, tile: TileId, picture: TileId) -> (Vec<Point>, usize) {
    let parts = cells(tile.z);
    let levels_up = tile.z - picture.z;
    let span = 1.0 / f64::from(1_u32 << levels_up);
    let start = [tile.x, tile.y].map(|v| f64::from(v % (1 << levels_up)) * span);
    let point = |lat: f64, i: u64, down: f64| {
        let den = parts << tile.z;
        let place = ecef(lat, longitude(u64::from(tile.x) * parts + i, den));
        let across = i as f64 / parts as f64;
        Point {
            place,
            horizon: projection.horizon(place),
            uv: [start[0] + across * span, start[1] + down * span],
        }
    };
    let north = (tile.y == 0).then_some((FRAC_PI_2, 0.0));
    let south = (tile.y == (1 << tile.z) - 1).then_some((-FRAC_PI_2, 1.0));
    let rows = (0..=parts).map(|j| {
        let lat = latitude(u64::from(tile.y) * parts + j, parts << tile.z);
        (lat, j as f64 / parts as f64)
    });
    let points = north
        .into_iter()
        .chain(rows)
        .chain(south)
        .flat_map(|(lat, down)| (0..=parts).map(move |i| point(lat, i, down)))
        .collect();
    (points, parts as usize + 1)
}

/// The seen part of `tile` as triangles that carry the picture of `picture` in the
/// texture `texture`, with the opacity `alpha`.
pub(crate) fn mesh(
    projection: &Projection,
    tile: TileId,
    picture: TileId,
    texture: TextureId,
    alpha: u8,
) -> Mesh {
    let (points, columns) = grid(projection, tile, picture);
    let colour = Color32::from_white_alpha(alpha);
    let mut mesh = Mesh::with_texture(texture);
    let add = |mesh: &mut Mesh, pos: Pos2, uv: [f64; 2]| {
        mesh.vertices.push(Vertex {
            pos,
            uv: Pos2::new(uv[0] as f32, uv[1] as f32),
            color: colour,
        });
        mesh.vertices.len() as u32 - 1
    };
    // The vertex of each corner of the grid, made at its first use.
    let mut vertex: Vec<Option<u32>> = vec![None; points.len()];
    let rows = points.len() / columns;
    let cells = (0..rows - 1).flat_map(|j| (0..columns - 1).map(move |i| j * columns + i));
    let triangles = cells.flat_map(|a| {
        let (b, c, d) = (a + 1, a + columns + 1, a + columns);
        [[a, b, c], [a, c, d]]
    });
    for triangle in triangles {
        let corners = triangle.map(|k| points[k]);
        let (ring, len) = cut(corners.map(|p| p.place), corners.map(|p| p.horizon));
        let mut made = [0; 4];
        let mut count = 0;
        for corner in &ring[..len] {
            let kept = corner.from == corner.to;
            let index = match vertex[triangle[corner.from]] {
                Some(index) if kept => Some(index),
                _ => projection.to_screen(corner.place).map(|pos| {
                    let (a, b) = (corners[corner.from].uv, corners[corner.to].uv);
                    let uv = [0, 1].map(|n| a[n] + (b[n] - a[n]) * corner.t);
                    let index = add(&mut mesh, pos, uv);
                    if kept {
                        vertex[triangle[corner.from]] = Some(index);
                    }
                    index
                }),
            };
            if let Some(index) = index {
                made[count] = index;
                count += 1;
            }
        }
        for k in 2..count {
            mesh.add_triangle(made[0], made[k - 1], made[k]);
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Pos2, Rect};

    use super::*;
    use crate::map::projection::Camera;
    use crate::map::source::{NAMES, SATELLITE};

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

    /// The tiles of `level`, or `None` when they are too many.
    fn tiles_at(projection: &Projection, level: u8) -> Option<Vec<TileId>> {
        let (reached, tiles) = tiles_down_to(projection, level);
        (reached == level).then_some(tiles)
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
            (projection(0.0, 180.0, 4_000_000.0), 1.0, 5.22),
            (projection(20.0, 10.0, 17_000_000.0), 1.0, 2.97),
            (projection(80.0, 0.0, 12_000_000.0), 2.0, 3.63),
            (projection(60.0, 10.0, 20_000_000.0), 1.0, 2.29),
            (projection(85.0, 10.0, 45_000_000.0), 1.0, 1.30),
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
        let (far, _) = view(&projection(0.0, 0.0, 250_000_000.0), &SATELLITE, 1.0, None);
        assert!(far <= 1, "{far}");
        let (near, _) = view(&paris_wide(0.5), &SATELLITE, 1.0, None);
        assert_eq!(near, 23);
    }

    fn paris_wide(width_m: f64) -> Projection {
        projection(48.8584, 2.2945, width_m)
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

    /// The tiles as a set of columns and rows, checked for their count.
    fn block(view: &Projection, level: u8) -> Vec<(u32, u32)> {
        let tiles = tiles_at(view, level).expect("few");
        assert!(tiles.iter().all(|t| t.z == level));
        let mut block: Vec<(u32, u32)> = tiles.iter().map(|t| (t.x, t.y)).collect();
        block.sort_unstable();
        block
    }

    #[test]
    fn a_view_asks_for_the_tiles_it_shows() {
        let expected: Vec<(u32, u32)> = (33182..=33188)
            .flat_map(|x| (22543..=22547).map(move |y| (x, y)))
            .collect();
        assert_eq!(block(&paris(), 16), expected);
        // Across the date line the columns go on at the other end.
        let across = projection(0.0, 180.0, 4_000_000.0);
        let expected: Vec<(u32, u32)> = (0..=2)
            .chain(13..=15)
            .flat_map(|x| (6..=9).map(move |y| (x, y)))
            .collect();
        assert_eq!(block(&across, 4), expected);
    }

    #[test]
    fn the_tiles_nearest_to_the_target_come_first() {
        let tiles = tiles_at(&paris(), 16).expect("few");
        let away = |tile: &TileId| {
            let pos = paris().to_screen(tile_place(*tile, 1, 1, 2)).expect("seen");
            pos.distance(MIDDLE)
        };
        assert!(away(&tiles[0]) < 90.0, "{}", away(&tiles[0]));
        assert!(away(&tiles[34]) > away(&tiles[0]) + 300.0);
    }

    #[test]
    fn a_view_with_too_many_tiles_takes_a_coarser_level() {
        let wide = paris_wide(2_000.0);
        assert!(tiles_at(&wide, 19).is_none());
        let (level, tiles) = view(&wide, &SATELLITE, 16.0, None);
        assert!(level < 19 && tiles.len() <= TILES_MAX && !tiles.is_empty());
        assert!(tiles_at(&wide, level + 1).is_none(), "{level}");
        // Names need no finer level on a finer screen.
        assert_eq!(view(&wide, &NAMES, 16.0, None).0, 16);
    }

    thread_local! {
        /// The balls that this test made.
        pub(super) static BALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    // At a pole all columns of its row meet, so a fine level has too many tiles.
    #[test]
    fn a_view_at_a_pole_looks_through_each_level_once() {
        let view_of = projection(90.0, 0.0, 20.0);
        BALLS.set(0);
        view(&view_of, &SATELLITE, 2.0, None);
        assert!(BALLS.get() <= 5_000, "{}", BALLS.get());
    }

    // The pictures end north of these views, 560 km and 120 km away: no tile of the row
    // at the pole is near them.
    #[test]
    fn a_view_near_the_last_latitude_keeps_its_level() {
        for (lat, width, expected) in [(80.0, 2_862.5, 14), (-80.0, 2_862.5, 14), (84.0, 152.0, 18)]
        {
            let view_of = projection(lat, 0.0, width);
            let (level, tiles) = view(&view_of, &SATELLITE, 2.0, None);
            assert_eq!(level, expected, "{lat}");
            let last = (1 << level) - 1;
            let inner = tiles.iter().all(|t| t.y > 0 && t.y < last);
            assert!(tiles.len() < 100 && inner, "{}", tiles.len());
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

    #[test]
    fn a_triangle_is_cut_where_the_horizon_value_is_zero() {
        let places = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        let ring = |horizon| {
            let (ring, len) = cut(places, horizon);
            ring[..len]
                .iter()
                .map(|c| (c.place, c.from, c.to, c.t))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ring([1.0, -1.0, 3.0]),
            [
                (places[0], 0, 0, 0.0),
                ([1.0, 0.0, 0.0], 0, 1, 0.5),
                ([1.5, 0.5, 0.0], 1, 2, 0.25),
                (places[2], 2, 2, 0.0),
            ]
        );
        assert_eq!(ring([-1.0, -1.0, -3.0]), []);
        assert_eq!(ring([1.0, 1.0, 3.0]).len(), 3);
    }

    /// The mesh of `tile` with its own picture.
    fn own_mesh(view: &Projection, tile: TileId) -> Mesh {
        mesh(view, tile, tile, TextureId::User(1), 200)
    }

    /// The tiles and meshes of the view, at the level of a screen with two pixels for a
    /// point.
    fn meshes(view_of: &Projection, ratio: f32) -> Vec<(TileId, Mesh)> {
        let (_, tiles) = view(view_of, &SATELLITE, ratio, None);
        tiles
            .into_iter()
            .map(|tile| (tile, own_mesh(view_of, tile)))
            .collect()
    }

    #[test]
    fn a_coarse_tile_has_more_cells() {
        for (z, expected) in [(0, 32), (1, 32), (2, 16), (3, 16), (4, 8), (5, 8)] {
            assert_eq!(cells(z), expected, "{z}");
        }
        for (z, expected) in [(6, 4), (7, 4), (8, 2), (9, 2), (10, 1), (23, 1)] {
            assert_eq!(cells(z), expected, "{z}");
        }
    }

    /// The screen places of a vertex and of the middle between two vertices.
    fn on_screen(view: &Projection, tile: TileId, uv: Pos2) -> Option<Pos2> {
        let den = f64::from(1_u32 << tile.z);
        let x = f64::from(tile.x) + f64::from(uv.x);
        let y = f64::from(tile.y) + f64::from(uv.y);
        let lat = (PI * (1.0 - 2.0 * y / den)).sinh().atan();
        let place = ecef(lat, TAU * x / den - PI);
        (view.horizon(place) > 0.0).then(|| view.to_screen(place))?
    }

    #[test]
    fn flat_triangles_stay_near_the_globe() {
        let widths = [17_000, 8_900, 5_000, 2_400, 1_200, 600, 300, 150];
        for (lat, ratio, limit) in [
            (0.0, 2.0, 0.5),
            (45.0, 2.0, 0.5),
            (70.0, 2.0, 0.5),
            (0.0, 1.0, 1.0),
            (45.0, 1.0, 1.0),
            (70.0, 1.0, 1.0),
        ] {
            for width in widths {
                let view = projection(lat, 0.0, f64::from(width) * 1000.0);
                let mut checked = 0;
                for (tile, mesh) in meshes(&view, ratio) {
                    for triangle in mesh.indices.as_chunks::<3>().0 {
                        for k in 0..3 {
                            let [a, b] =
                                [k, (k + 1) % 3].map(|n| mesh.vertices[triangle[n] as usize]);
                            // A vertex at a pole or on the edge of the globe is not
                            // at the place that its picture point names.
                            let exact = |v: Vertex| {
                                on_screen(&view, tile, v.uv)
                                    .is_some_and(|p| p.distance(v.pos) < 0.05)
                            };
                            let middle = a.pos + (b.pos - a.pos) / 2.0;
                            if !exact(a) || !exact(b) || !view.rect().contains(middle) {
                                continue;
                            }
                            let uv = a.uv + (b.uv - a.uv) / 2.0;
                            let Some(true_place) = on_screen(&view, tile, uv) else {
                                continue;
                            };
                            let off = middle.distance(true_place);
                            assert!(off < limit, "{lat} {width} {ratio} {tile:?}: {off}");
                            checked += 1;
                        }
                    }
                }
                // The coarse view of 150 km at one pixel for a point has few edges.
                let floor = if ratio == 1.0 && width == 150 {
                    40
                } else {
                    100
                };
                assert!(checked > floor, "{lat} {width} {ratio}: {checked}");
            }
        }
    }

    #[test]
    fn a_tile_is_cut_at_the_edge_of_the_globe() {
        let view = projection(0.0, 0.0, 17_000_000.0);
        let of = |x| own_mesh(&view, TileId { z: 4, x, y: 7 });
        let mesh = of(11);
        let right = |v: &Vertex| v.pos.x - MIDDLE.x;
        let farthest = mesh.vertices.iter().map(right).fold(0.0, f32::max);
        assert!(farthest < 282.8, "{farthest}");
        // The equator is the bottom edge of the row.
        assert!(
            mesh.vertices.iter().any(|v| (right(v) - 282.5).abs() < 0.2
                && (v.pos.y - MIDDLE.y).abs() < 0.01
                && (v.uv.x - 0.287).abs() < 0.002),
            "{farthest}"
        );
        assert!(of(12).indices.is_empty() && of(12).vertices.is_empty());
        assert_eq!(mesh.texture_id, TextureId::User(1));
        let white = Color32::from_white_alpha(200);
        assert!(mesh.vertices.iter().all(|v| v.color == white));
    }

    #[test]
    fn a_view_over_a_pole_has_no_hole() {
        let view = projection(90.0, 0.0, 3_000_000.0);
        let mut edges = std::collections::HashMap::new();
        let mut at_middle = false;
        for (_, mesh) in meshes(&view, 2.0) {
            // Corners at the same place to a hundredth of a point are one corner.
            let key = |i: u32| {
                let pos = mesh.vertices[i as usize].pos;
                [pos.x, pos.y].map(|v| (f64::from(v) * 100.0).round() as i64)
            };
            at_middle |= mesh.vertices.iter().any(|v| v.pos.distance(MIDDLE) < 0.01);
            for triangle in mesh.indices.as_chunks::<3>().0 {
                for k in 0..3 {
                    let mut edge = [key(triangle[k]), key(triangle[(k + 1) % 3])];
                    if edge[0] == edge[1] {
                        continue;
                    }
                    edge.sort_unstable();
                    *edges.entry(edge).or_insert(0) += 1;
                }
            }
        }
        assert!(at_middle);
        let inside = view.rect();
        let mut single = 0;
        for (edge, _) in edges.iter().filter(|&(_, &uses)| uses == 1) {
            let [a, b] = edge.map(|p| Pos2::new(p[0] as f32 / 100.0, p[1] as f32 / 100.0));
            for step in 0..=100u8 {
                let at = a + (b - a) * (f32::from(step) / 100.0);
                assert!(!inside.contains(at), "{a:?} {b:?}");
            }
            single += 1;
        }
        assert!(single > 0 && edges.len() > 1000, "{single} {}", edges.len());
    }

    #[test]
    fn a_coarser_picture_gives_its_part_to_a_tile() {
        let tile = TileId {
            z: 15,
            x: 16593,
            y: 11275,
        };
        let coarse = TileId {
            z: 13,
            x: 4148,
            y: 2818,
        };
        let mesh = mesh(&paris(), tile, coarse, TextureId::User(2), 255);
        let span = |pick: fn(&Vertex) -> f32| {
            let values = mesh.vertices.iter().map(pick);
            [
                values.clone().fold(1.0, f32::min),
                values.fold(0.0, f32::max),
            ]
        };
        assert_eq!(span(|v| v.uv.x), [0.25, 0.5]);
        assert_eq!(span(|v| v.uv.y), [0.75, 1.0]);
    }
}
