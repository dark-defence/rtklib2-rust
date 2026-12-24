//! What the view Map draws of a KML file. The places of the file are put on the
//! ground once, in the thread that reads the file.
//!
//! No type here has `Debug`: names are content of the file.

use std::sync::Arc;

use rtklib2_core::consts::RE_WGS84;

use super::fill::Area;
use super::projection::on_ground;
use super::world::Ball;
use crate::kml::Look;

/// A ball whose middle is nearer than this to the middle of the Earth has no side of
/// the globe (m).
const MIDDLE_NEAR_M: f64 = 1_000.0;

/// What one box of the list switches.
#[derive(Default)]
pub(crate) struct Shapes {
    items: Vec<Item>,
    corners: Option<[[f64; 3]; 2]>,
}

impl Shapes {
    /// The number of shapes.
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    /// The lowest and the highest x, y and z of the points of the shapes (ECEF, m);
    /// `None` without a shape.
    pub(crate) fn corners(&self) -> Option<[[f64; 3]; 2]> {
        self.corners
    }

    fn push(&mut self, form: Form, look: Look, name: Option<Arc<str>>) {
        let mut ball = Ball::around(form.points());
        if let Form::Area(area) = &form {
            widen_around_the_earth(&mut ball, area);
        }
        let [mut low, mut high] = self.corners.unwrap_or([ball.middle; 2]);
        for p in form.points() {
            low = std::array::from_fn(|i| low[i].min(p[i]));
            high = std::array::from_fn(|i| high[i].max(p[i]));
        }
        self.corners = Some([low, high]);
        self.items.push(Item {
            ball,
            form,
            look,
            name,
        });
    }
}

/// One shape on the ground.
struct Item {
    /// Holds all of the shape.
    ball: Ball,
    form: Form,
    look: Look,
    name: Option<Arc<str>>,
}

/// The points of a shape (ECEF, m).
enum Form {
    Dot([f64; 3]),
    /// The parts of [`line()`].
    Line(Vec<Vec<[f64; 3]>>),
    Area(Area),
}

impl Form {
    fn points(&self) -> impl Iterator<Item = [f64; 3]> + Clone + '_ {
        let (one, parts): (&[[f64; 3]], &[Vec<[f64; 3]>]) = match self {
            Form::Dot(p) => (std::slice::from_ref(p), &[]),
            Form::Line(parts) => (&[], parts),
            Form::Area(area) => (&[], area.borders()),
        };
        one.iter().chain(parts.iter().flatten()).copied()
    }
}

/// A ball around the border of an area can miss the area, when that goes more than
/// halfway around the Earth: it then holds the place opposite to the middle of the
/// ball, or that middle has no side. Such a ball is made to hold the whole Earth.
fn widen_around_the_earth(ball: &mut Ball, area: &Area) {
    let middle = ball.middle;
    let length = middle.iter().map(|v| v * v).sum::<f64>().sqrt();
    let holds_the_far_side = || {
        let far = on_ground(middle.map(|v| -v));
        area.contains([far.longitude_rad(), far.latitude_rad()].map(f64::to_degrees))
    };
    if length < MIDDLE_NEAR_M || holds_the_far_side() {
        ball.radius_m = length + RE_WGS84;
    }
}
