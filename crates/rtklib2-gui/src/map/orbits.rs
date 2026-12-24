//! The satellites on the globe: how strong they are drawn and the parts of a line that
//! the Earth does not hide.

use eframe::egui::Pos2;

use super::projection::Projection;
use crate::satellites::GLONASS_RADIUS_M;

/// A satellite is not drawn while the eye is at most this many times as far from the
/// middle of the Earth as the satellite.
const HIDDEN_UP_TO: f64 = 1.12;

/// From this ratio of the two distances on a satellite is drawn in full.
const FULL_FROM: f64 = 1.32;

/// A part of a line that is longer than this (m) is split, so that a part behind the
/// Earth is found.
const SPLIT_M: f64 = 1_000_000.0;

/// The halvings that find where a line goes behind the Earth.
const CUT_HALVINGS: u8 = 8;

/// The distance of an ECEF point from the middle of the Earth (m).
fn from_centre(p: [f64; 3]) -> f64 {
    p[0].hypot(p[1]).hypot(p[2])
}

/// How strong a satellite at `p` (ECEF) is drawn, from 0 to 1: by the ratio of the
/// distances of the eye and of `p` from the middle of the Earth.
pub(crate) fn strength(projection: &Projection, p: [f64; 3]) -> f32 {
    let ratio = from_centre(projection.eye()) / from_centre(p);
    ((ratio - HIDDEN_UP_TO) / (FULL_FROM - HIDDEN_UP_TO)).clamp(0.0, 1.0) as f32
}

/// Whether the eye is far enough for the satellites of the lowest orbits of the mean
/// radii to be drawn.
pub(crate) fn in_range(projection: &Projection) -> bool {
    from_centre(projection.eye()) > HIDDEN_UP_TO * GLONASS_RADIUS_M
}

/// The points with more points between them where two are farther apart than
/// [`SPLIT_M`].
fn split(points: &[[f64; 3]]) -> Vec<[f64; 3]> {
    let mut all: Vec<[f64; 3]> = points.first().copied().into_iter().collect();
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let length = from_centre(std::array::from_fn(|i| b[i] - a[i]));
        let parts = (length / SPLIT_M).ceil().max(1.0) as u32;
        all.extend((1..=parts).map(|part| -> [f64; 3] {
            let share = f64::from(part) / f64::from(parts);
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * share)
        }));
    }
    all
}

/// The parts of the line through these ECEF points that the Earth does not hide, in
/// screen points.
pub(crate) fn pieces(projection: &Projection, points: &[[f64; 3]]) -> Vec<Vec<Pos2>> {
    let seen = |p: [f64; 3]| {
        let shown = (!projection.hides(p)).then(|| projection.to_screen(p));
        shown.flatten()
    };
    let mut all = Vec::new();
    let mut piece: Vec<Pos2> = Vec::new();
    let mut before: Option<([f64; 3], bool)> = None;
    for point in split(points) {
        let shown = seen(point);
        if let Some((last, last_shown)) = before
            && last_shown != shown.is_some()
        {
            let (mut visible, mut hidden) = if last_shown {
                (last, point)
            } else {
                (point, last)
            };
            for _ in 0..CUT_HALVINGS {
                let middle = std::array::from_fn(|i| (visible[i] + hidden[i]) / 2.0);
                if seen(middle).is_some() {
                    visible = middle;
                } else {
                    hidden = middle;
                }
            }
            piece.extend(seen(visible));
        }
        before = Some((point, shown.is_some()));
        match shown {
            Some(pos) => piece.push(pos),
            None => all.push(std::mem::take(&mut piece)),
        }
    }
    all.push(piece);
    all.retain(|piece| piece.len() > 1);
    all
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Rect, Vec2};

    use super::super::projection::Camera;
    use super::*;
    use crate::satellites::tests::{satellite_of, traced};

    /// The size of the made-up view of most tests (points).
    const SIZE: Vec2 = Vec2::new(1002.0, 619.0);

    fn view(lat_deg: f64, lon_deg: f64, width_m: f64, size: Vec2) -> Projection {
        let camera = Camera {
            lat: lat_deg.to_radians(),
            lon: lon_deg.to_radians(),
            width_m,
        };
        Projection::new(camera, Rect::from_min_size(Pos2::ZERO, size))
    }

    // The sets and the distance of the eye come from a separate computation; the nearest
    // satellite passes 206 km beside the Earth.
    #[test]
    fn b1_the_earth_hides_the_satellites_behind_it() {
        let places = traced("00:07:30");
        assert_eq!(places.len(), 46, "B1 count");
        let hidden = |projection: &Projection| {
            let behind = places.iter().filter(|(_, t)| projection.hides(t.rs));
            let mut names: Vec<String> = behind
                .map(|(&key, _)| satellite_of(key).to_string())
                .collect();
            names.sort();
            names
        };
        let west = view(35.0, -31.0, 98_000_000.0, SIZE);
        let eye = from_centre(west.eye());
        assert!((eye - 102_377_000.0).abs() < 1_000.0, "B1 eye {eye}");
        assert_eq!(hidden(&west), ["E23", "G25", "J02", "R15"], "B1 west");
        let other = view(0.0, 149.0, 98_000_000.0, SIZE);
        assert_eq!(hidden(&other), Vec::<String>::new(), "B1 other side");
    }

    // A straight line in the plane of the equator, seen from above longitude 0. It goes
    // behind the Earth where it meets the tangent from the eye to the equator.
    #[test]
    fn b3_a_line_ends_where_it_goes_behind_the_earth() {
        const ORBIT_M: f64 = 26_560_000.0;
        const EARTH_M: f64 = 6_378_137.0;
        let size = Vec2::new(1000.0, 620.0);
        let width_m = 92_000_000.0;
        let projection = view(0.0, 0.0, width_m, size);
        let line = [[0.0, ORBIT_M, 0.0], [-ORBIT_M, 0.0, 0.0]];
        let parts = pieces(&projection, &line);
        assert_eq!(parts.len(), 1, "B3 {parts:?}");

        let f = f64::from(size.y) / (2.0 * 17.5_f64.to_radians().tan());
        let height = width_m / f64::from(size.x) * f;
        // The angle of the point where the tangent from the eye meets the circle.
        let (sin, cos) = (EARTH_M / (EARTH_M + height)).acos().sin_cos();
        // The share of the line at which x cos + y sin = EARTH_M.
        let share = (ORBIT_M * sin - EARTH_M) / (ORBIT_M * (sin + cos));
        let (x, east) = (-share * ORBIT_M, (1.0 - share) * ORBIT_M);
        let across = f64::from(size.x) / 2.0 + east * f / (height - (x - EARTH_M));
        let expected = Pos2::new(across as f32, size.y / 2.0);
        let end = *parts[0].last().expect("B3 end");
        assert!(end.distance(expected) < 0.5, "B3 {end:?} {expected:?}");
    }

    #[test]
    fn b4_a_satellite_fades_as_the_eye_comes_near() {
        let projection = view(10.0, 20.0, 98_000_000.0, SIZE);
        for (ratio, expected) in [(1.12, 0.0), (1.22, 0.5), (1.32, 1.0), (5.0, 1.0)] {
            let p = projection.eye().map(|v| v / ratio);
            let found = strength(&projection, p);
            assert!((found - expected).abs() < 1e-5, "B4 {ratio}: {found}");
        }
    }

    // With the whole Earth in a view that is wider than high the eye is 23,364 km from
    // the middle of the Earth. In a view that is higher than wide it stands farther, so
    // that case says nothing about the range here.
    #[test]
    fn b6_satellites_are_in_range_only_from_far() {
        for size in [SIZE, Vec2::new(547.0, 380.0), Vec2::new(400.0, 700.0)] {
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            let whole = Projection::new(Camera::whole_earth(0.6, 0.2, size), rect);
            assert!(whole.sees_whole_earth(), "B6 {size:?}");
            if size.x > size.y {
                assert!(!in_range(&whole), "B6 {size:?}");
            }
            let near = view(35.0, 10.0, 5_000_000.0, size);
            assert!(!near.sees_whole_earth() && !in_range(&near), "B6 {size:?}");
        }
        assert!(in_range(&view(35.0, 10.0, 98_000_000.0, SIZE)), "B6 far");
    }
}
