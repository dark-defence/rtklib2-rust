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
    EcefPosition, EcefVector, Geodetic, ecef_to_enu, ecef_to_geodetic, enu_rotation,
    geodetic_to_ecef,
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

/// The polar radius of WGS84 (m).
const POLAR_RADIUS_M: f64 = RE_WGS84 * (1.0 - FE_WGS84);

/// The dot product.
fn dot(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `p` in the space where the ellipsoid is the sphere of radius 1.
fn unit_space(p: &[f64; 3]) -> [f64; 3] {
    [p[0] / RE_WGS84, p[1] / RE_WGS84, p[2] / POLAR_RADIUS_M]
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
}

/// The length in points that stands for [`VIEW_ANGLE_RAD`] in a view of `size`.
fn focal(size: Vec2) -> f64 {
    f64::from(size.y) / (2.0 * (VIEW_ANGLE_RAD / 2.0).tan())
}

/// A camera in a view rectangle, made once per frame.
pub(crate) struct Projection {
    /// The place of the target.
    place: Geodetic,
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
            place,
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

    /// The eye in ECEF (m).
    pub(crate) fn eye(&self) -> [f64; 3] {
        self.eye
    }

    /// The offset of the ECEF point `p` from the middle of the view in points, x to the
    /// right and y up. The point may have any height. `None` when it lies beside or
    /// behind the eye.
    pub(crate) fn plane(&self, p: [f64; 3]) -> Option<[f64; 2]> {
        let d = EcefVector::from_raw(std::array::from_fn(|i| p[i] - self.target[i]));
        let local = ecef_to_enu(&self.place, &d);
        let depth = self.height_m - local.up();
        if depth <= 0.0 {
            return None;
        }
        let scale = self.f / depth;
        Some([local.east() * scale, local.north() * scale])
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
