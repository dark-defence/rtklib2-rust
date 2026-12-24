//! What the view Map draws of a KML file. [`prepare`] puts the places of the file on
//! the ground once, in the thread that reads the file.
//!
//! A line is the shortest way between its places on the ground and a border of an area
//! is straight in longitude and latitude, as [`path`](super::path) says. They are made
//! of straight pieces of 1 km.
//!
//! No type here has `Debug`: names are content of the file.

use std::sync::Arc;

use rtklib2_core::consts::RE_WGS84;

use super::fill::Area;
use super::path::{PIECE_M, line, on_ellipsoid};
use super::projection::on_ground;
use super::world::Ball;
use crate::job::Progress;
use crate::kml::{Geometry, KmlFile, KmlTrack, LonLat, Look, WIDTH_DEFAULT};
use crate::solution_file::Failure;

/// The most characters of a name on the map; a longer one ends in `...`.
const NAME_CHARS_MAX: usize = 40;

/// A ball whose middle is nearer than this to the middle of the Earth has no side of
/// the globe (m).
const MIDDLE_NEAR_M: f64 = 1_000.0;

#[cfg(test)]
mod tests;

/// A KML file, ready to draw.
pub(crate) struct Prepared {
    /// The groups of the file, in its order.
    pub(crate) groups: Vec<PreparedGroup>,
    /// The tracks of the file, in its order.
    pub(crate) tracks: Vec<PreparedTrack>,
    /// The coordinates that were read.
    pub(crate) coordinates: usize,
    /// What a user is told: the notes of the reader.
    pub(crate) notes: Vec<String>,
}

/// The shapes of one group, each kind for itself.
pub(crate) struct PreparedGroup {
    /// The name of the folder.
    pub(crate) name: Option<Arc<str>>,
    /// The group holds the shapes beside the folders.
    pub(crate) beside: bool,
    /// The file hides the group.
    pub(crate) hidden: bool,
    pub(crate) places: Shapes,
    pub(crate) lines: Shapes,
    pub(crate) areas: Shapes,
}

/// One track.
pub(crate) struct PreparedTrack {
    pub(crate) name: Option<Arc<str>>,
    /// The file hides it.
    pub(crate) hidden: bool,
    /// The number of its places.
    pub(crate) points: usize,
    /// Its line, or its dot when it has one place.
    pub(crate) shapes: Shapes,
}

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

/// The places of one track.
struct Path {
    name: Option<Arc<str>>,
    hidden: bool,
    line: Option<[u8; 4]>,
    places: Vec<LonLat>,
}

/// [`Failure::Cancelled`] when the work shall stop.
fn look(progress: &Progress) -> Result<(), Failure> {
    if progress.is_cancelled() {
        return Err(Failure::Cancelled);
    }
    Ok(())
}

/// Cuts names to [`NAME_CHARS_MAX`]. The pieces of one `MultiGeometry` share one name,
/// which is cut once.
#[derive(Default)]
struct Names {
    last: Option<(Arc<str>, Arc<str>)>,
}

impl Names {
    fn cut(&mut self, name: Arc<str>) -> Arc<str> {
        let Some((at, _)) = name.char_indices().nth(NAME_CHARS_MAX) else {
            return name;
        };
        if let Some((long, short)) = &self.last
            && Arc::ptr_eq(long, &name)
        {
            return short.clone();
        }
        let short: Arc<str> = format!("{}...", &name[..at]).into();
        self.last = Some((name, short.clone()));
        short
    }
}

/// Puts the shapes and tracks of a file on the ground.
pub(crate) fn prepare(mut file: KmlFile, progress: &Progress) -> Result<Prepared, Failure> {
    let tracks: Vec<Path> = std::mem::take(&mut file.tracks)
        .into_iter()
        .map(path_of)
        .collect();
    let piece_m = PIECE_M;
    let mut names = Names::default();
    let mut groups = Vec::with_capacity(file.groups.len());
    for group in file.groups {
        let mut made = PreparedGroup {
            name: group.name,
            beside: group.beside,
            hidden: group.hidden,
            places: Shapes::default(),
            lines: Shapes::default(),
            areas: Shapes::default(),
        };
        for shape in group.shapes {
            look(progress)?;
            let (kind, form) = match shape.geometry {
                Geometry::Place(at) => (&mut made.places, Form::Dot(on_ellipsoid(at))),
                Geometry::Line(at) => (&mut made.lines, Form::Line(line(&at, piece_m))),
                Geometry::Area { outer, holes } => (
                    &mut made.areas,
                    Form::Area(Area::new(&outer, &holes, piece_m)),
                ),
            };
            kind.push(form, shape.look, shape.name.map(|name| names.cut(name)));
        }
        groups.push(made);
    }
    let tracks = tracks
        .into_iter()
        .map(|track| {
            look(progress)?;
            Ok(prepared_track(track, piece_m))
        })
        .collect::<Result<_, Failure>>()?;
    Ok(Prepared {
        groups,
        tracks,
        coordinates: file.coordinates,
        notes: file.notes,
    })
}

/// A track without its times, which no view shows.
fn path_of(track: KmlTrack) -> Path {
    Path {
        name: track.name,
        hidden: track.hidden,
        line: track.line,
        places: track.points.into_iter().map(|(_, at)| at).collect(),
    }
}

fn prepared_track(track: Path, piece_m: f64) -> PreparedTrack {
    let mut shapes = Shapes::default();
    let form = match track.places.as_slice() {
        &[at] => Form::Dot(on_ellipsoid(at)),
        places => Form::Line(line(places, piece_m)),
    };
    let look = Look {
        icon: track.line,
        line: track.line,
        area: None,
        width: WIDTH_DEFAULT,
        fill: true,
        outline: true,
    };
    shapes.push(form, look, None);
    PreparedTrack {
        name: track.name,
        hidden: track.hidden,
        points: track.places.len(),
        shapes,
    }
}
