//! The view of the globe: the Earth as an eye sees it from above one place (EPSG method
//! 9838, Vertical Perspective, on the WGS84 ellipsoid). North is up. One formula holds
//! from the whole Earth down to half a metre of view width.
//!
//! The eye looks at the *target*, a point on the ellipsoid. For a point P with the
//! east, north and up offsets U, V and W from the target, H the height of the eye and f
//! the length that stands for the view angle, the offset from the middle of the view is
//! `x = U f / (H - W)` and `y = V f / (H - W)`.

use eframe::egui::{Pos2, Rect, Vec2};
use rtklib2_core::consts::{FE_WGS84, RE_WGS84};
use rtklib2_core::coord::{
    EcefPosition, Geodetic, ecef_to_geodetic, enu_rotation, geodetic_to_ecef,
};

/// The angle that the height of the view takes, seen from the eye (rad).
const VIEW_ANGLE_RAD: f64 = 35.0 * std::f64::consts::PI / 180.0;

/// The smallest width of the view (m).
pub(crate) const WIDTH_MIN_M: f64 = 0.5;

/// The largest width of the view (m): the globe is then small in the middle.
pub(crate) const WIDTH_MAX_M: f64 = 250_000_000.0;

/// The share of the shorter side of the view that the disc of the Earth takes when the
/// whole Earth is shown (start value, `untested`).
const EARTH_SHARE: f64 = 0.9;

/// Above this width of the view a drag turns the globe by an angle for each point, and
/// a zoom keeps the target (m, start value, `untested`).
pub(crate) const FREE_TURN_WIDTH_M: f64 = 33_000_000.0;

/// The largest turn for one point of drag (rad, start value, `untested`).
const TURN_PER_POINT_MAX_RAD: f64 = 0.3 * std::f64::consts::PI / 180.0;

/// The most steps of the search for the camera that keeps a ground point in place.
const SEARCH_STEPS: u8 = 8;

/// The most times a step of that search is halved.
const SEARCH_HALVINGS: u8 = 6;

/// The change of latitude and longitude for the derivative of that search (rad).
const DERIVATIVE_STEP_RAD: f64 = 1e-6;

/// The largest change of latitude or longitude in one step of that search (rad).
const SEARCH_STEP_MAX_RAD: f64 = 0.35;

/// The search ends when the point lies this near to its place (points).
const SEARCH_DONE_POINTS: f64 = 0.01;

/// The polar radius of WGS84 (m).
const POLAR_RADIUS_M: f64 = RE_WGS84 * (1.0 - FE_WGS84);

/// The line from the eye counts as cut only when it meets the ground before this part of
/// its length, so that a point on the ground does not hide itself. At 100,000 km this is
/// 100 m.
const HIDDEN_BEFORE: f64 = 1.0 - 1e-6;

/// The turn of the axis of [`Projection::at_edge`] off the direction of the eye (rad,
/// start value, `untested`). Without it a point right behind the Earth, and a border
/// that runs through it, has no side of the globe to go to.
const AXIS_TURN_RAD: f64 = 7e-7;

/// The dot product.
fn dot(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `p` in the space where the ellipsoid is the sphere of radius 1.
pub(super) fn unit_space(p: &[f64; 3]) -> [f64; 3] {
    [p[0] / RE_WGS84, p[1] / RE_WGS84, p[2] / POLAR_RADIUS_M]
}

/// The point of the space of [`unit_space`] back in ECEF (m).
pub(super) fn from_unit(q: [f64; 3]) -> [f64; 3] {
    [q[0] * RE_WGS84, q[1] * RE_WGS84, q[2] * POLAR_RADIUS_M]
}

/// The smallest `t > 0` with `origin + t direction` on the ellipsoid, for an origin
/// outside it.
pub(crate) fn first_ground(origin: &[f64; 3], direction: &[f64; 3]) -> Option<f64> {
    let (o, d) = (unit_space(origin), unit_space(direction));
    let (a, b, c) = (dot(&d, &d), dot(&o, &d), dot(&o, &o) - 1.0);
    let square = b * b - a * c;
    if square < 0.0 {
        return None;
    }
    // This form of the near root loses no digits close to the ground.
    let t = c / (square.sqrt() - b);
    (t > 0.0).then_some(t)
}

/// The place of an ECEF point on the ellipsoid, at height 0.
pub(crate) fn on_ground(p: [f64; 3]) -> Geodetic {
    let place = ecef_to_geodetic(&EcefPosition::from_raw(p));
    Geodetic::from_raw([place.latitude_rad(), place.longitude_rad(), 0.0])
}

/// Where the eye looks and how wide the view is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Camera {
    /// Latitude of the target (rad).
    pub(crate) lat: f64,
    /// Longitude of the target (rad).
    pub(crate) lon: f64,
    /// The width of the view at the target (m).
    pub(crate) width_m: f64,
}

impl Camera {
    /// The camera over `lat`, `lon` that shows the whole Earth in a view of `size`
    /// points.
    pub(crate) fn whole_earth(lat: f64, lon: f64, size: Vec2) -> Camera {
        let f = focal(size);
        let radius = 0.5 * EARTH_SHARE * f64::from(size.x.min(size.y));
        // The eye at this distance from the centre sees the disc at that radius.
        let distance = RE_WGS84 / (radius / f).atan().sin();
        let width = (distance - RE_WGS84) * f64::from(size.x) / f;
        Camera {
            lat,
            lon,
            width_m: width.clamp(WIDTH_MIN_M, WIDTH_MAX_M),
        }
    }

    /// Turns the camera until the ground point `point` (ECEF) lies under the screen
    /// place `pos` of a view in `rect`. North stays up, so near the edge of the globe
    /// and near a pole not every place can be reached: the camera then stays at the
    /// nearest view found.
    pub(crate) fn keep_under(&mut self, point: [f64; 3], pos: Pos2, rect: Rect) {
        let middle = rect.center();
        let wanted = [f64::from(pos.x - middle.x), f64::from(middle.y - pos.y)];
        // The offset of the point from its place, and whether the eye sees it.
        let miss = |camera: Camera| {
            let projection = Projection::new(camera, rect);
            let [x, y] = projection.plane(point)?;
            let seen = projection.horizon(point) > 0.0;
            Some(([x - wanted[0], y - wanted[1]], seen))
        };
        let size = |e: [f64; 2]| e[0].hypot(e[1]);
        let Some((mut error, _)) = miss(*self) else {
            return;
        };
        for _ in 0..SEARCH_STEPS {
            if size(error) < SEARCH_DONE_POINTS {
                return;
            }
            let near = |lat: f64, lon: f64| {
                miss(Camera {
                    lat: self.lat + lat,
                    lon: self.lon + lon,
                    ..*self
                })
            };
            let (Some((a, _)), Some((b, _))) = (
                near(DERIVATIVE_STEP_RAD, 0.0),
                near(0.0, DERIVATIVE_STEP_RAD),
            ) else {
                return;
            };
            // The derivative by rows: x and y against latitude and longitude.
            let d = [
                (a[0] - error[0]) / DERIVATIVE_STEP_RAD,
                (b[0] - error[0]) / DERIVATIVE_STEP_RAD,
                (a[1] - error[1]) / DERIVATIVE_STEP_RAD,
                (b[1] - error[1]) / DERIVATIVE_STEP_RAD,
            ];
            let determinant = d[0] * d[3] - d[1] * d[2];
            if determinant == 0.0 {
                return;
            }
            let lat = -(d[3] * error[0] - d[1] * error[1]) / determinant;
            let lon = -(d[0] * error[1] - d[2] * error[0]) / determinant;
            let mut part = (SEARCH_STEP_MAX_RAD / lat.abs().max(lon.abs())).min(1.0);
            let mut better = None;
            for _ in 0..=SEARCH_HALVINGS {
                let next = self.moved(lat * part, lon * part);
                if let Some((e, true)) = miss(next)
                    && size(e) < size(error)
                {
                    better = Some((next, e));
                    break;
                }
                part /= 2.0;
            }
            let Some((next, e)) = better else {
                return;
            };
            (*self, error) = (next, e);
        }
    }

    /// The camera with its target moved by `lat` and `lon` (rad). The latitude stops at
    /// a pole, the longitude goes around.
    fn moved(self, lat: f64, lon: f64) -> Camera {
        use std::f64::consts::{FRAC_PI_2, PI, TAU};
        Camera {
            lat: (self.lat + lat).clamp(-FRAC_PI_2, FRAC_PI_2),
            lon: (self.lon + lon + PI).rem_euclid(TAU) - PI,
            width_m: self.width_m,
        }
    }

    /// Turns the globe by an angle for a drag of `drag` points, for a drag that holds no
    /// ground point.
    pub(crate) fn turn_by(&mut self, drag: Vec2, rect: Rect) {
        let angle = (self.width_m / f64::from(rect.width()) / RE_WGS84).min(TURN_PER_POINT_MAX_RAD);
        // The screen y grows down.
        *self = self.moved(f64::from(drag.y) * angle, -f64::from(drag.x) * angle);
    }

    /// Makes the view `factor` times as wide, within the limits. The ground point under
    /// `pos` stays there; beside the globe and above [`FREE_TURN_WIDTH_M`] the target
    /// stays.
    pub(crate) fn zoom(&mut self, factor: f64, pos: Pos2, rect: Rect) {
        let ground = Projection::new(*self, rect).ground_at(pos);
        self.width_m = (self.width_m * factor).clamp(WIDTH_MIN_M, WIDTH_MAX_M);
        if let Some(ground) = ground
            && self.width_m <= FREE_TURN_WIDTH_M
        {
            self.keep_under(geodetic_to_ecef(&ground).into_array(), pos, rect);
        }
    }
}

/// The length in points that stands for [`VIEW_ANGLE_RAD`] in a view of `size`.
fn focal(size: Vec2) -> f64 {
    f64::from(size.y) / (2.0 * (VIEW_ANGLE_RAD / 2.0).tan())
}

/// A camera in a view rectangle, made once per frame.
pub(crate) struct Projection {
    /// The target in ECEF (m).
    target: [f64; 3],
    /// East, north and up at the target.
    frame: [[f64; 3]; 3],
    /// The eye in ECEF (m).
    eye: [f64; 3],
    /// The height of the eye above the target (m).
    height_m: f64,
    /// See [`focal`].
    f: f64,
    /// The view rectangle.
    rect: Rect,
    /// The width of the view at the target (m).
    width_m: f64,
}

impl Projection {
    /// The projection of `camera` into `rect`.
    pub(crate) fn new(camera: Camera, rect: Rect) -> Projection {
        let f = focal(rect.size());
        let height = camera.width_m / f64::from(rect.width()) * f;
        let place = Geodetic::from_raw([camera.lat, camera.lon, 0.0]);
        Projection::from_eye(place, height, f, rect)
    }

    /// The projection with the eye `height_m` above `place`, with the length `f`.
    fn from_eye(place: Geodetic, height_m: f64, f: f64, rect: Rect) -> Projection {
        let target = geodetic_to_ecef(&place).into_array();
        let frame = enu_rotation(&place);
        let up = frame[2];
        let eye = std::array::from_fn(|i| target[i] + up[i] * height_m);
        Projection {
            target,
            frame,
            eye,
            height_m,
            f,
            rect,
            width_m: height_m / f * f64::from(rect.width()),
        }
    }

    /// The view rectangle.
    pub(crate) fn rect(&self) -> Rect {
        self.rect
    }

    /// The width of the view at the target (m).
    pub(crate) fn width_m(&self) -> f64 {
        self.width_m
    }

    /// The metres at the target that one point of the view stands for.
    pub(crate) fn metres_per_point(&self) -> f64 {
        self.width_m / f64::from(self.rect.width())
    }

    /// The metres that one point of the view stands for at the ECEF point `p`, which
    /// lies in front of the eye. At the target this is [`Self::metres_per_point`].
    pub(crate) fn metres_per_point_at(&self, p: [f64; 3]) -> f64 {
        let [_, _, up] = self.local(p);
        (self.height_m - up) / self.f
    }

    /// The target in ECEF (m).
    pub(crate) fn target(&self) -> [f64; 3] {
        self.target
    }

    /// The eye in ECEF (m).
    #[cfg_attr(not(test), expect(dead_code, reason = "no view draws satellites"))]
    pub(crate) fn eye(&self) -> [f64; 3] {
        self.eye
    }

    /// The offset of the ECEF point `p` from the middle of the view in points, x to the
    /// right and y up. The point may have any height. `None` when it lies beside or
    /// behind the eye.
    pub(crate) fn plane(&self, p: [f64; 3]) -> Option<[f64; 2]> {
        let [east, north, up] = self.local(p);
        let depth = self.height_m - up;
        if depth <= 0.0 {
            return None;
        }
        let scale = self.f / depth;
        Some([east * scale, north * scale])
    }

    /// The east, north and up offsets of the ECEF point `p` from the target (m).
    fn local(&self, p: [f64; 3]) -> [f64; 3] {
        let d: [f64; 3] = std::array::from_fn(|i| p[i] - self.target[i]);
        self.frame.map(|axis| dot(&axis, &d))
    }

    /// The screen place of the ECEF point `p`; see [`Self::plane`].
    pub(crate) fn to_screen(&self, p: [f64; 3]) -> Option<Pos2> {
        let [x, y] = self.plane(p)?;
        let middle = self.rect.center();
        Some(Pos2::new(middle.x + x as f32, middle.y - y as f32))
    }

    /// For a point on the ellipsoid: above 0 when the eye sees it. The value is linear
    /// in `p`, so an edge from a seen point to a hidden one is cut at
    /// `t = h1 / (h1 - h2)`.
    pub(crate) fn horizon(&self, p: [f64; 3]) -> f64 {
        let (eye, point) = (unit_space(&self.eye), unit_space(&p));
        dot(&eye, &point) - 1.0
    }

    /// The edge of the globe as the eye sees it: `count` places on the ellipsoid where
    /// [`Self::horizon`] is 0.
    pub(crate) fn edge_of_globe(&self, count: usize) -> Vec<[f64; 3]> {
        // In the space of the unit sphere the edge is the circle where the plane
        // `eye . q = 1` cuts the sphere.
        let eye = unit_space(&self.eye);
        let square = dot(&eye, &eye);
        let radius = (1.0 - 1.0 / square).max(0.0).sqrt();
        // A direction across the eye, and the third one of the frame.
        let [x, y, z] = eye;
        let across = if x.abs() < y.abs() {
            [0.0, -z, y]
        } else {
            [z, 0.0, -x]
        };
        let across = across.map(|v| v / dot(&across, &across).sqrt());
        let third = [
            y * across[2] - z * across[1],
            z * across[0] - x * across[2],
            x * across[1] - y * across[0],
        ]
        .map(|v| v / square.sqrt());
        (0..count)
            .map(|i| {
                let (sin, cos) = (i as f64 / count as f64 * std::f64::consts::TAU).sin_cos();
                let q: [f64; 3] = std::array::from_fn(|k| {
                    eye[k] / square + radius * (across[k] * cos + third[k] * sin)
                });
                from_unit(q)
            })
            .collect()
    }

    /// The point of the edge of the globe that is nearest to the hidden point `p` of the
    /// ellipsoid in angle, seen from the middle of the Earth in the space where the
    /// ellipsoid is a sphere. The axis of that angle is the direction of the eye, turned
    /// by [`AXIS_TURN_RAD`].
    #[cfg_attr(not(test), expect(dead_code, reason = "no view draws shapes"))]
    pub(crate) fn at_edge(&self, p: [f64; 3]) -> [f64; 3] {
        let eye = unit_space(&self.eye);
        let square = dot(&eye, &eye);
        let (axis, turn) = self.turned_axis();
        let v = unit_space(&p);
        let along = dot(&v, &axis);
        let across: [f64; 3] = std::array::from_fn(|i| v[i] - along * axis[i]);
        let length = dot(&across, &across).sqrt();
        // A point on the axis itself takes the side of the turn.
        let across = if length > 0.0 {
            across.map(|c| c / length)
        } else {
            turn
        };
        let radius = (1.0 - 1.0 / square).max(0.0).sqrt();
        from_unit(std::array::from_fn(|i| {
            eye[i] / square + radius * across[i]
        }))
    }

    /// The place opposite to the camera, at height 0: where the axis of
    /// [`Self::at_edge`] leaves the Earth at the far side.
    #[cfg_attr(not(test), expect(dead_code, reason = "no view draws shapes"))]
    pub(crate) fn behind(&self) -> Geodetic {
        let (axis, _) = self.turned_axis();
        on_ground(from_unit(axis.map(|c| -c)))
    }

    /// The direction of the eye in the space of [`unit_space`], turned by
    /// [`AXIS_TURN_RAD`], and the direction of the turn. The turn goes mostly north and
    /// partly east of the target, so that it follows neither a meridian nor a parallel.
    fn turned_axis(&self) -> ([f64; 3], [f64; 3]) {
        let eye = unit_space(&self.eye);
        let length = dot(&eye, &eye).sqrt();
        let [east, north, _] = self.frame;
        let turn: [f64; 3] = std::array::from_fn(|i| 0.6 * east[i] + 0.8 * north[i]);
        let axis: [f64; 3] = std::array::from_fn(|i| eye[i] / length + AXIS_TURN_RAD * turn[i]);
        let size = dot(&axis, &axis).sqrt();
        (axis.map(|c| c / size), turn)
    }

    /// Whether the Earth hides the ECEF point `p`, which may have any height: the
    /// ellipsoid cuts the line from the eye to `p` before [`HIDDEN_BEFORE`] of it, so a
    /// point on the ground does not hide itself.
    #[cfg_attr(not(test), expect(dead_code, reason = "no view draws satellites"))]
    pub(crate) fn hides(&self, p: [f64; 3]) -> bool {
        let ray = std::array::from_fn(|i| p[i] - self.eye[i]);
        first_ground(&self.eye, &ray).is_some_and(|t| t < HIDDEN_BEFORE)
    }

    /// Whether the disc of the Earth fits into the shorter side of the view.
    #[cfg_attr(not(test), expect(dead_code, reason = "no view draws satellites"))]
    pub(crate) fn sees_whole_earth(&self) -> bool {
        let distance = dot(&self.eye, &self.eye).sqrt();
        // The eye sees a sphere of this radius at this angle from its middle.
        let radius = self.f * (RE_WGS84 / distance).asin().tan();
        2.0 * radius <= f64::from(self.rect.width().min(self.rect.height()))
    }

    /// Whether a ball of `radius_m` around `middle` may show in the view: `false` when
    /// the whole ball lies behind the horizon or beside the view.
    pub(crate) fn shows(&self, middle: [f64; 3], radius_m: f64) -> bool {
        // `horizon` is linear, so over the ball it grows at most by the radius times the
        // length of its gradient.
        let slope = [
            self.eye[0] / (RE_WGS84 * RE_WGS84),
            self.eye[1] / (RE_WGS84 * RE_WGS84),
            self.eye[2] / (POLAR_RADIUS_M * POLAR_RADIUS_M),
        ];
        if self.horizon(middle) + radius_m * dot(&slope, &slope).sqrt() <= 0.0 {
            return false;
        }
        let [east, north, up] = self.local(middle);
        let depth = self.height_m - up;
        // A ball that reaches past the eye has no near end: an offset toward the middle
        // of the view can then be of any size, one away from it is still bounded.
        let (near, far) = ((depth - radius_m).max(0.0), depth + radius_m);
        // The range of the offset on screen over the ball, from its extremes of the
        // offset on the ground and of the depth.
        let range = |v: f64| {
            let (low, high) = (v - radius_m, v + radius_m);
            [
                low * self.f / if low < 0.0 { near } else { far },
                high * self.f / if high > 0.0 { near } else { far },
            ]
        };
        let half = self.rect.size() / 2.0;
        let [x, y] = [range(east), range(north)];
        x[0] <= f64::from(half.x)
            && x[1] >= -f64::from(half.x)
            && y[0] <= f64::from(half.y)
            && y[1] >= -f64::from(half.y)
    }

    /// The place on the ground under the screen point `pos`, or `None` beside the
    /// globe.
    pub(crate) fn ground_at(&self, pos: Pos2) -> Option<Geodetic> {
        let middle = self.rect.center();
        let x = f64::from(pos.x - middle.x) / self.f;
        let y = f64::from(middle.y - pos.y) / self.f;
        let [east, north, up] = self.frame;
        let ray: [f64; 3] = std::array::from_fn(|i| east[i] * x + north[i] * y - up[i]);
        let t = first_ground(&self.eye, &ray)?;
        Some(on_ground(std::array::from_fn(|i| self.eye[i] + ray[i] * t)))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use rtklib2_core::coord::{EnuVector, enu_to_ecef};

    use super::*;

    /// The size of the made-up view in points.
    const SIZE: Vec2 = Vec2::new(1000.0, 620.0);

    fn view_rect() -> Rect {
        Rect::from_min_size(Pos2::new(100.0, 50.0), SIZE)
    }

    fn camera(lat_deg: f64, lon_deg: f64, width_m: f64) -> Camera {
        Camera {
            lat: lat_deg.to_radians(),
            lon: lon_deg.to_radians(),
            width_m,
        }
    }

    fn ecef(lat_deg: f64, lon_deg: f64, height_m: f64) -> [f64; 3] {
        let place = [lat_deg.to_radians(), lon_deg.to_radians(), height_m];
        geodetic_to_ecef(&Geodetic::from_raw(place)).into_array()
    }

    fn dms(degrees: f64, minutes: f64, seconds: f64) -> f64 {
        degrees + minutes / 60.0 + seconds / 3600.0
    }

    // The worked example of IOGP 373-7-2 (September 2019, page 86): origin 55 N, 5 E,
    // height 200 m, view height 5,900 km; the point 53 deg 48' 33.82" N,
    // 2 deg 07' 46.38" E, height 73 m has E -188878.767 and N -128550.090.
    #[test]
    fn the_plane_holds_the_example_of_the_projection_standard() {
        let place = [55f64.to_radians(), 5f64.to_radians(), 200.0];
        let projection = Projection::from_eye(
            Geodetic::from_raw(place),
            5_900_000.0,
            5_900_000.0,
            view_rect(),
        );
        let point = ecef(dms(53.0, 48.0, 33.82), dms(2.0, 7.0, 46.38), 73.0);
        let [east, north] = projection.plane(point).expect("in front of the eye");
        assert!((east + 188_878.767).abs() < 0.001, "{east}");
        assert!((north + 128_550.090).abs() < 0.001, "{north}");
    }

    // 1,000 points stand for 0.5 m, so 1 cm is 20 points.
    #[test]
    fn a_centimetre_at_the_smallest_width_is_twenty_points() {
        let projection = Projection::new(camera(10.0, 20.0, 0.5), view_rect());
        let place = Geodetic::from_raw([10f64.to_radians(), 20f64.to_radians(), 0.0]);
        let offset = enu_to_ecef(&place, &EnuVector::from_raw([0.01, 0.01, 0.0])).into_array();
        let target = geodetic_to_ecef(&place).into_array();
        let point = std::array::from_fn(|i| target[i] + offset[i]);
        let [x, y] = projection.plane(point).expect("in front of the eye");
        assert!(
            (x - 20.0).abs() < 0.01 && (y - 20.0).abs() < 0.01,
            "{x} {y}"
        );
    }

    // Only differences of longitude count.
    #[test]
    fn the_date_line_is_no_seam() {
        let across = Projection::new(camera(0.0, 179.9, 100_000.0), view_rect());
        let plain = Projection::new(camera(0.0, 0.0, 100_000.0), view_rect());
        let a = across.plane(ecef(0.0, -179.9, 0.0)).expect("seen");
        let b = plain.plane(ecef(0.0, 0.2, 0.0)).expect("seen");
        assert!(
            (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01,
            "{a:?} {b:?}"
        );
    }

    // With the target at the pole and longitude 0, the top of the view points to 180.
    #[test]
    fn the_pole_keeps_the_north_of_its_longitude() {
        let projection = Projection::new(camera(90.0, 0.0, 100_000.0), view_rect());
        let east = projection.plane(ecef(89.9, 90.0, 0.0)).expect("seen");
        let far = projection.plane(ecef(89.9, 180.0, 0.0)).expect("seen");
        assert!(east[0] > 1.0 && east[1].abs() < 0.01, "{east:?}");
        assert!(far[1] > 1.0 && far[0].abs() < 0.01, "{far:?}");
    }

    #[test]
    fn a_ground_point_projects_back_onto_its_screen_point() {
        for width in [0.5, 20.0, 10_000.0, 1_000_000.0, 20_000_000.0, WIDTH_MAX_M] {
            for lat in [0.0, 45.0, 89.9, -90.0] {
                let projection = Projection::new(camera(lat, -20.0, width), view_rect());
                let mut seen = 0;
                for i in 0..100u8 {
                    let across = f32::from(i % 10) / 9.0 - 0.5;
                    let down = f32::from(i / 10) / 9.0 - 0.5;
                    let pos = view_rect().center() + Vec2::new(across * 990.0, down * 610.0);
                    let pos = if i == 0 { view_rect().center() } else { pos };
                    let Some(place) = projection.ground_at(pos) else {
                        continue;
                    };
                    let back = projection
                        .to_screen(geodetic_to_ecef(&place).into_array())
                        .expect("seen");
                    assert!(back.distance(pos) < 0.01, "{width} {lat}: {pos:?} {back:?}");
                    seen += 1;
                }
                assert!(seen > 0, "{width} {lat}");
                if width >= 20_000_000.0 {
                    let corner = view_rect().min;
                    assert!(projection.ground_at(corner).is_none(), "{width} {lat}");
                }
            }
        }
    }

    // A satellite at the orbit radius of IS-GPS-200. Seen from an eye on the x axis, the
    // Earth hides it when the line from the eye meets the ground before the satellite.
    // The shadow of the Earth at the far side of the orbit has a radius of 8,145 km.
    #[test]
    fn a_point_of_any_height_is_hidden_only_behind_the_earth() {
        const ORBIT_M: f64 = 26_559_710.0;
        let projection = Projection::new(camera(0.0, 0.0, 92_000_000.0), view_rect());
        let eye = projection.eye();
        let hidden = |p: [f64; 3]| projection.hides(p);
        assert!(!hidden([ORBIT_M, 0.0, 0.0]), "before the Earth");
        assert!(hidden([-ORBIT_M, 0.0, 0.0]), "behind, on the axis");
        assert!(
            hidden([-ORBIT_M, 7_000_000.0, 0.0]),
            "behind, inside the shadow"
        );
        assert!(
            !hidden([-ORBIT_M, 9_000_000.0, 0.0]),
            "behind, outside the shadow"
        );
        assert!(
            projection.plane([eye[0] + 1_000_000.0, 0.0, 0.0]).is_none(),
            "behind the eye"
        );
        assert!(
            projection.plane([-ORBIT_M, 0.0, 0.0]).is_some(),
            "behind the Earth"
        );
    }

    // A receiver on the ground, also below the ellipsoid or high above it and then put
    // on it. The whole Earth is seen from above the receiver; the other eye looks 58
    // degrees east of it, far inside its horizon.
    #[test]
    fn a_receiver_on_the_ground_does_not_hide_itself() {
        for (lat, lon) in [(0.0, 0.0), (50.0, 10.0), (-65.0, -60.0), (90.0, 0.0)] {
            let whole = Camera::whole_earth(f64::to_radians(lat), f64::to_radians(lon), SIZE);
            for height in [-100.0, 0.0, 4_000.0] {
                let ground = on_ground(ecef(lat, lon, height));
                let place = geodetic_to_ecef(&ground).into_array();
                for seen_from in [whole, camera(lat / 2.0, lon + 58.0, 98_000_000.0)] {
                    let projection = Projection::new(seen_from, view_rect());
                    assert!(!projection.hides(place), "{lat} {lon} {height}");
                }
            }
        }
    }

    // The same test written out: the normal of the ellipsoid at P against eye - P.
    #[test]
    fn the_horizon_value_has_the_sign_of_the_normal_test() {
        let projection = Projection::new(camera(30.0, 40.0, 5_000_000.0), view_rect());
        let eye = projection.eye();
        let mut seen = [0u32; 2];
        for i in 0..200u32 {
            let lat = f64::from(i % 20) * 9.0 - 85.5;
            let lon = f64::from(i / 20) * 36.0 - 180.0;
            let p = ecef(lat, lon, 0.0);
            let (sin_lat, cos_lat) = lat.to_radians().sin_cos();
            let (sin_lon, cos_lon) = lon.to_radians().sin_cos();
            let normal = [cos_lat * cos_lon, cos_lat * sin_lon, sin_lat];
            let to_eye: [f64; 3] = std::array::from_fn(|k| eye[k] - p[k]);
            let visible = dot(&normal, &to_eye) > 0.0;
            assert_eq!(projection.horizon(p) > 0.0, visible, "{lat} {lon}");
            seen[usize::from(visible)] += 1;
        }
        assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
    }

    // The camera of the whole Earth gives the disc nine tenths of the shorter side; at
    // 5,000 km of width the disc is far larger than the view.
    #[test]
    fn the_whole_earth_fits_and_a_near_view_does_not() {
        for size in [[1002.0, 619.0], [547.0, 380.0], [400.0, 700.0]] {
            let size = Vec2::from(size);
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            let whole = Camera::whole_earth(0.6, 0.2, size);
            assert!(Projection::new(whole, rect).sees_whole_earth(), "{size:?}");
            let near = camera(35.0, 10.0, 5_000_000.0);
            assert!(!Projection::new(near, rect).sees_whole_earth(), "{size:?}");
        }
    }

    /// The distance from the middle of the view to the edge of the globe along `step`.
    fn disc_radius(projection: &Projection, step: Vec2) -> f32 {
        let middle = projection.rect().center();
        let (mut inside, mut outside) = (0.0f32, 2000.0f32);
        for _ in 0..40 {
            let half = (inside + outside) / 2.0;
            if projection.ground_at(middle + step * half).is_some() {
                inside = half;
            } else {
                outside = half;
            }
        }
        inside
    }

    // The radius of the whole Earth is worked out for the equatorial radius. The
    // ellipsoid is flatter, so the edge on the screen lies a little off it. The values are
    // the distances where a ray from the eye only touches the ellipsoid, to the sides, up
    // (north on the screen) and down.
    #[test]
    fn the_whole_earth_takes_nine_tenths_of_the_shorter_side() {
        let sizes = [SIZE, Vec2::new(560.0, 430.0)];
        for (lat, expected) in [
            (0.0, [[279.00, 278.06, 278.06], [193.50, 192.85, 192.85]]),
            (20.0, [[279.02, 278.65, 277.74], [193.52, 193.26, 192.63]]),
            (-45.0, [[279.10, 277.92, 279.34], [193.57, 192.75, 193.74]]),
            (90.0, [[279.20, 279.20, 279.20], [193.64, 193.64, 193.64]]),
        ] {
            for (size, [sides, up, down]) in sizes.into_iter().zip(expected) {
                let rect = Rect::from_min_size(Pos2::ZERO, size);
                let camera = Camera::whole_earth(f64::to_radians(lat), 0.17, size);
                let projection = Projection::new(camera, rect);
                for (step, expected) in [
                    (Vec2::X, sides),
                    (-Vec2::X, sides),
                    (-Vec2::Y, up),
                    (Vec2::Y, down),
                ] {
                    let radius = disc_radius(&projection, step);
                    assert!(
                        (radius - expected).abs() < 0.1,
                        "{lat} {size:?} {step:?} {radius}"
                    );
                }
            }
        }
    }

    /// A small made-up sequence of numbers from 0 to 1.
    pub(crate) struct Random(pub(crate) u64);

    impl Random {
        pub(crate) fn next(&mut self) -> f32 {
            // The constants of the generator of Knuth (MMIX).
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f32 / (1u32 << 24) as f32
        }

        /// A place inside the circle of `radius` around `middle`.
        fn inside(&mut self, middle: Pos2, radius: f32) -> Pos2 {
            let angle = self.next() * std::f32::consts::TAU;
            middle + Vec2::angled(angle) * radius * self.next().sqrt()
        }
    }

    /// The radius of the middle part of the view that lies well on the globe.
    fn inner_radius(projection: &Projection) -> f32 {
        let disc = disc_radius(projection, Vec2::X).min(disc_radius(projection, -Vec2::Y));
        0.6 * disc.min(SIZE.y / 2.0)
    }

    // The ground point that was under the pointer at the press is under it again. North
    // stays up, so a ground point can stand east or west of the middle by at most its
    // distance from the axis of the Earth. A pointer that asks for more can be served by
    // no view: the camera then only must not move the point away from the pointer.
    #[test]
    fn a_drag_keeps_the_ground_point_under_the_pointer() {
        let rect = view_rect();
        let mut random = Random(1);
        let (mut reachable, mut beyond) = (0, 0);
        for width in [0.5, 20.0, 10_000.0, 1_000_000.0, 5_000_000.0, 20_000_000.0] {
            for lat in [0.0, 30.0, -45.0, 60.0] {
                for _ in 0..50 {
                    let start = camera(lat, 8.0, width);
                    let projection = Projection::new(start, rect);
                    let radius = inner_radius(&projection);
                    let from = random.inside(rect.center(), radius);
                    let step = random.inside(Pos2::ZERO, 15.0).to_vec2();
                    let to = from + step;
                    if to.distance(rect.center()) > radius {
                        continue;
                    }
                    let ground = |pos| {
                        let place = projection.ground_at(pos).expect("on the globe");
                        geodetic_to_ecef(&place).into_array()
                    };
                    let (grab, there) = (ground(from), ground(to));
                    let place = Geodetic::from_raw([start.lat, start.lon, 0.0]);
                    let needed = dot(&there, &enu_rotation(&place)[0]).abs();
                    let axis = grab[0].hypot(grab[1]);
                    let mut camera = start;
                    camera.keep_under(grab, to, rect);
                    let now = Projection::new(camera, rect).to_screen(grab).expect("seen");
                    let bound = if needed > 0.99 * axis {
                        beyond += 1;
                        from.distance(to) + 0.01
                    } else {
                        reachable += 1;
                        0.02
                    };
                    assert!(
                        now.distance(to) <= bound,
                        "{width} {lat} {from:?} {to:?} {now:?}"
                    );
                }
            }
        }
        assert!(reachable >= 1_150 && beyond <= 10, "{reachable} {beyond}");
        println!("{reachable} pairs within reach, {beyond} beyond");
    }

    #[test]
    fn a_drag_at_a_pole_or_at_the_edge_never_makes_the_miss_larger() {
        let rect = view_rect();
        let mut random = Random(2);
        for width in [1_000.0, 2_000_000.0, 20_000_000.0] {
            for lat in [89.99, -90.0, 80.0] {
                for _ in 0..30 {
                    let start = camera(lat, 0.0, width);
                    let projection = Projection::new(start, rect);
                    let from = random.inside(rect.center(), 250.0);
                    let to = random.inside(rect.center(), 300.0);
                    let Some(grab) = projection.ground_at(from) else {
                        continue;
                    };
                    let grab = geodetic_to_ecef(&grab).into_array();
                    let mut camera = start;
                    camera.keep_under(grab, to, rect);
                    assert!(
                        camera.lat.is_finite() && camera.lon.is_finite(),
                        "{camera:?}"
                    );
                    assert!(
                        camera.lat.abs() <= std::f64::consts::FRAC_PI_2,
                        "{camera:?}"
                    );
                    assert!(camera.lon.abs() <= std::f64::consts::PI, "{camera:?}");
                    let now = Projection::new(camera, rect).to_screen(grab).expect("seen");
                    assert!(
                        now.distance(to) <= from.distance(to) + 0.01,
                        "{width} {lat}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_free_drag_turns_at_most_three_tenths_of_a_degree_for_a_point() {
        for width in [40_000_000.0, WIDTH_MAX_M] {
            let start = camera(0.0, 0.0, width);
            let mut turned = start;
            turned.turn_by(Vec2::new(10.0, 10.0), view_rect());
            // Right and down turns the globe: the target goes west and north.
            assert!(turned.lon < 0.0 && turned.lat > 0.0, "{turned:?}");
            for angle in [turned.lon, turned.lat] {
                assert!(angle.abs().to_degrees() <= 3.0 + 1e-9, "{width} {turned:?}");
            }
        }
    }

    #[test]
    fn a_zoom_keeps_the_ground_point_and_stops_at_the_limits() {
        let rect = view_rect();
        let mut random = Random(3);
        for width in [20.0, 10_000.0, 1_000_000.0, 10_000_000.0] {
            for factor in [0.5, 0.9, 1.1, 2.0] {
                let start = camera(40.0, 12.0, width);
                let projection = Projection::new(start, rect);
                let pos = random.inside(rect.center(), inner_radius(&projection) / 2.0);
                let grab = projection.ground_at(pos).expect("on the globe");
                let grab = geodetic_to_ecef(&grab).into_array();
                let mut camera = start;
                camera.zoom(factor, pos, rect);
                assert!((camera.width_m - width * factor).abs() < 1e-6, "{camera:?}");
                let now = Projection::new(camera, rect).to_screen(grab).expect("seen");
                assert!(now.distance(pos) < 0.02, "{width} {factor} {pos:?} {now:?}");
            }
        }
        for (factor, limit) in [(1e-30, WIDTH_MIN_M), (1e30, WIDTH_MAX_M)] {
            let mut camera = camera(40.0, 12.0, 1_000.0);
            camera.zoom(factor, rect.center(), rect);
            assert_eq!(camera.width_m, limit);
        }
    }

    // Above the free turn width the target stays.
    #[test]
    fn a_zoom_far_out_keeps_the_target() {
        let start = camera(40.0, 12.0, FREE_TURN_WIDTH_M);
        let mut camera = start;
        camera.zoom(
            2.0,
            view_rect().center() + Vec2::new(30.0, 30.0),
            view_rect(),
        );
        assert_eq!((camera.lat, camera.lon), (start.lat, start.lon));
    }

    #[test]
    fn the_edge_of_the_globe_lies_on_the_horizon_and_on_the_ellipsoid() {
        let projection = Projection::new(camera(50.0, 30.0, 40_000_000.0), view_rect());
        for p in projection.edge_of_globe(36) {
            assert!(projection.horizon(p).abs() < 1e-12);
            let q = unit_space(&p);
            assert!((dot(&q, &q) - 1.0).abs() < 1e-12);
        }
    }

    // Every point of the edge is at horizon value 0, up to the turn of the axis. The
    // nearest one in angle is found here by a search over 3,600 points of the edge.
    #[test]
    fn a_hidden_point_is_pulled_to_the_nearest_point_of_the_edge() {
        let projection = Projection::new(camera(20.0, 30.0, 40_000_000.0), view_rect());
        let edge = projection.edge_of_globe(3_600);
        let near = |a: &[f64; 3], b: &[f64; 3]| dot(&unit_space(a), &unit_space(b));
        for (lat, lon) in [
            (0.0, 150.0),
            (-60.0, -90.0),
            (50.0, -150.0),
            (-19.0, -149.0),
        ] {
            let p = ecef(lat, lon, 0.0);
            assert!(projection.horizon(p) < 0.0, "{lat} {lon}");
            let pulled = projection.at_edge(p);
            assert!(projection.horizon(pulled).abs() < 1e-5, "{lat} {lon}");
            let best = edge.iter().map(|q| near(q, &p)).fold(-1.0, f64::max);
            assert!(near(&pulled, &p) > best - 1e-5, "{lat} {lon}");
        }
    }

    // The camera over 20 N, 30 E has 20 S, 150 W behind it; also the point right there
    // gets a finite place on the edge.
    #[test]
    fn the_place_behind_is_opposite_to_the_camera() {
        let projection = Projection::new(camera(20.0, 30.0, 40_000_000.0), view_rect());
        let behind = projection.behind();
        assert!((behind.latitude_rad().to_degrees() + 20.0).abs() < 0.5);
        assert!((behind.longitude_rad().to_degrees() + 150.0).abs() < 0.5);
        let far = geodetic_to_ecef(&behind).into_array();
        assert!(projection.horizon(far) < -1.0);
        assert!(projection.at_edge(far).iter().all(|c| c.is_finite()));
    }

    // A ball that holds a seen place is not dropped; the far side of the Earth and a
    // place far beside a near view are.
    #[test]
    fn a_ball_out_of_sight_is_dropped() {
        let projection = Projection::new(camera(0.0, 0.0, 100_000.0), view_rect());
        assert!(projection.shows(ecef(0.0, 0.0, 0.0), 1_000.0));
        assert!(projection.shows(ecef(0.0, 0.6, 0.0), 20_000.0));
        assert!(!projection.shows(ecef(0.0, 3.0, 0.0), 1_000.0));
        assert!(!projection.shows(ecef(0.0, 180.0, 0.0), 1_000_000.0));
    }

    // The eye is about 10 m high, so balls of 100 m reach past it.
    #[test]
    fn a_ball_that_reaches_past_the_eye_is_dropped_beside_the_view() {
        let projection = Projection::new(camera(0.0, 0.0, 10.0), view_rect());
        assert!(projection.shows(ecef(0.0, 0.0, 0.0), 100.0));
        assert!(projection.shows(ecef(0.0, 0.0009, 0.0), 100.0));
        assert!(!projection.shows(ecef(0.0, 0.009, 0.0), 100.0));
    }
}
