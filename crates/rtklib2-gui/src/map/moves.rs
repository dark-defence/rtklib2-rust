//! The moves of the camera of the view Map that the program makes: to a place, and back
//! to where the view was before a jump.

use crate::map::projection::{Camera, on_ground};

/// The width of the view that a move to one place leaves at most (m, start value,
/// `untested`).
pub(crate) const FOCUS_WIDTH_M: f64 = 500.0;

/// The narrowest view of a move to places (m, start value, `untested`).
pub(crate) const GO_TO_MIN_M: f64 = 20.0;

/// The most views that are kept to go back to.
const JUMPS_MAX: usize = 10;

/// The camera over the ground point `place` (ECEF), `width_m` wide.
fn over(place: [f64; 3], width_m: f64) -> Camera {
    let place = on_ground(place);
    Camera {
        lat: place.latitude_rad(),
        lon: place.longitude_rad(),
        width_m,
    }
}

/// The camera that shows the ground point `place` (ECEF) near: as wide as `camera`, but
/// at most [`FOCUS_WIDTH_M`].
pub(crate) fn focus(camera: Camera, place: [f64; 3]) -> Camera {
    over(place, camera.width_m.clamp(GO_TO_MIN_M, FOCUS_WIDTH_M))
}

/// The views before the jumps.
#[derive(Default)]
pub(crate) struct Moves {
    /// The newest last, at most [`JUMPS_MAX`].
    back: Vec<Camera>,
}

impl Moves {
    /// Keeps the camera `from` of before a jump.
    pub(crate) fn jump(&mut self, from: Camera) {
        if self.back.len() == JUMPS_MAX {
            self.back.remove(0);
        }
        self.back.push(from);
    }

    /// The view before the last jump.
    pub(crate) fn back(&mut self) -> Option<Camera> {
        self.back.pop()
    }

    /// True when there is a view to go back to.
    pub(crate) fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};

    use super::*;

    /// The ECEF point on the ground at `lat`, `lon` (deg).
    fn ground(lat: f64, lon: f64) -> [f64; 3] {
        let place = Geodetic::from_raw([lat.to_radians(), lon.to_radians(), 0.0]);
        geodetic_to_ecef(&place).into_array()
    }

    fn camera(lat: f64, lon: f64, width_m: f64) -> Camera {
        Camera {
            lat: lat.to_radians(),
            lon: lon.to_radians(),
            width_m,
        }
    }

    // A wide view comes to 500 m, a near one stays, and no view gets narrower than 20 m.
    #[test]
    fn a_focus_looks_at_the_place_from_near() {
        let place = ground(-10.0, -20.0);
        for (width, wanted) in [(17_000_000.0, 500.0), (100.0, 100.0), (5.0, 20.0)] {
            let after = focus(camera(20.0, 10.0, width), place);
            assert_eq!(after.width_m, wanted, "{width}");
            assert!((after.lat.to_degrees() + 10.0).abs() < 1e-7, "{after:?}");
            assert!((after.lon.to_degrees() + 20.0).abs() < 1e-7, "{after:?}");
        }
    }

    // Of 12 views the last 10 are kept and come back the newest first.
    #[test]
    fn ten_jumps_come_back_in_turned_order() {
        let mut moves = Moves::default();
        assert!(!moves.can_go_back());
        for width in 1..=12 {
            moves.jump(camera(0.0, 0.0, f64::from(width)));
        }
        let back: Vec<f64> = std::iter::from_fn(|| moves.back())
            .map(|camera| camera.width_m)
            .collect();
        assert_eq!(back, [12.0, 11.0, 10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0]);
        assert!(!moves.can_go_back());
    }
}
