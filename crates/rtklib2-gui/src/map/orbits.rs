//! The satellites on the globe: how strong they are drawn.

use super::projection::Projection;
use crate::satellites::GLONASS_RADIUS_M;

/// A satellite is not drawn while the eye is at most this many times as far from the
/// middle of the Earth as the satellite.
const HIDDEN_UP_TO: f64 = 1.12;

/// From this ratio of the two distances on a satellite is drawn in full.
const FULL_FROM: f64 = 1.32;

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

#[cfg(test)]
mod tests {
    use eframe::egui::{Pos2, Rect, Vec2};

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
