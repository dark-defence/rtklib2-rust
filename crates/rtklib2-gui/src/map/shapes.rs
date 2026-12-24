//! What the view Map draws of a KML file. [`prepare`] puts the places of the file on
//! the ground once, in the thread that reads the file, and [`draw`] makes the egui
//! shapes of them for each view.
//!
//! A line is the shortest way between its places on the ground and a border of an area
//! is straight in longitude and latitude, as [`path`](super::path) says. They are made
//! of straight pieces of 1 km. A file that would need more than a million points that
//! way gets longer pieces, and one that would need pieces over 128 km is refused.
//!
//! No type here has `Debug`: names are content of the file.

use std::collections::HashSet;
use std::sync::Arc;

use eframe::egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, Vec2};
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::geodetic_to_ecef;

use super::fill::{Area, Budget, Slab, fill};
use super::path::{PIECE_M, Rule, line, on_ellipsoid, pieces, visible};
use super::projection::{Projection, on_ground};
use super::world::Ball;
use crate::job::Progress;
use crate::kml::{Geometry, KmlFile, KmlTrack, LonLat, Look, WIDTH_DEFAULT};
use crate::solution_file::{Failure, message};

#[cfg(test)]
mod tests;

/// The most points that are made on the ground for one file (start value, `untested`).
const MADE_POINTS_MAX: usize = 1_000_000;

/// The longest piece of a line or of a border (m, start value, `untested`). A line of
/// such pieces is up to 321 m off.
const PIECE_MAX_M: f64 = 128_000.0;

/// Above this piece the file gets a note (m, start value, `untested`). Up to it a line is
/// at most 0.3 m off.
const PIECE_NOTED_M: f64 = 4_000.0;

/// The text for a file that would need pieces over [`PIECE_MAX_M`].
const TOO_LONG_TEXT: &str = "The lines and borders of the file are too long to draw.";

/// The note for a file with pieces over [`PIECE_NOTED_M`].
const LONG_LINES_TEXT: &str =
    "The file has very long lines: a near view shows them up to 400 m off, or not at all.";

/// The most characters of a name on the map; a longer one ends in `...`.
const NAME_CHARS_MAX: usize = 40;

/// A ball whose middle is nearer than this to the middle of the Earth has no side of
/// the globe (m).
const MIDDLE_NEAR_M: f64 = 1_000.0;

/// The distance between the points of a line or of a border on screen (points).
const STEP_PT: f64 = 1.5;

/// How much the edge line under a line is wider than the line (points).
const EDGE_WIDER_PT: f32 = 2.0;

/// A line or an area that is smaller than this on screen is a small dot (points).
const SMALL_PT: f64 = 3.0;

/// The radius of a small dot (points).
const SMALL_RADIUS_PT: f32 = 2.0;

/// The side of the square that stands for a small dot (points).
const SMALL_SQUARE_PT: f32 = 4.0;

/// The radius of the dot of a place (points).
const DOT_RADIUS_PT: f32 = 3.6;

/// The radius of the edge around the dot of a place (points).
const DOT_EDGE_RADIUS_PT: f32 = 5.0;

/// The side of the square that stands for the dot of a place (points).
const DOT_SQUARE_PT: f32 = 5.0;

/// The side of the edge around that square (points).
const DOT_EDGE_SQUARE_PT: f32 = 7.0;

/// The most dots that are circles; more are squares in one mesh (start value,
/// `untested`).
const DOT_CIRCLES_MAX: usize = 1_500;

/// The side of a cell of the view that holds one dot of each colour (points).
const DOT_CELL_PT: f32 = 2.0;

/// The most dots of each sort in a view; the cells grow to hold them (start value,
/// `untested`).
const DOTS_MAX: usize = 20_000;

/// A KML file, ready to draw.
pub(crate) struct Prepared {
    /// The groups of the file, in its order.
    pub(crate) groups: Vec<PreparedGroup>,
    /// The tracks of the file, in its order.
    pub(crate) tracks: Vec<PreparedTrack>,
    /// The coordinates that were read.
    pub(crate) coordinates: usize,
    /// What a user is told: the notes of the reader, and the one on long pieces.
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

/// How many points are made of the whole file with pieces of `piece_m`.
fn made_points(
    file: &KmlFile,
    tracks: &[Path],
    piece_m: f64,
    progress: &Progress,
) -> Result<usize, Failure> {
    let mut count = 0usize;
    for shape in file.groups.iter().flat_map(|group| &group.shapes) {
        look(progress)?;
        count = count.saturating_add(match &shape.geometry {
            Geometry::Place(_) => 1,
            Geometry::Line(places) => pieces(places, Rule::Line, piece_m),
            Geometry::Area { outer, holes } => std::iter::once(outer)
                .chain(holes)
                .map(|ring| pieces(ring, Rule::Border, piece_m))
                .fold(0, usize::saturating_add),
        });
    }
    for track in tracks {
        look(progress)?;
        count = count.saturating_add(pieces(&track.places, Rule::Line, piece_m));
    }
    Ok(count)
}

/// The piece, 1 km doubled as often as needed, at which the file has at most
/// [`MADE_POINTS_MAX`] points. No point is made for this.
fn piece_for(file: &KmlFile, tracks: &[Path], progress: &Progress) -> Result<f64, Failure> {
    let mut piece_m = PIECE_M;
    loop {
        let count = made_points(file, tracks, piece_m, progress)?;
        if count <= MADE_POINTS_MAX {
            return Ok(piece_m);
        }
        // Twice the piece never gives less than half the points, so no power of two
        // below this one can do.
        piece_m *= count.div_ceil(MADE_POINTS_MAX).next_power_of_two() as f64;
        if piece_m > PIECE_MAX_M {
            return Err(message(TOO_LONG_TEXT));
        }
    }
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
    let piece_m = piece_for(&file, &tracks, progress)?;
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
    let mut notes = file.notes;
    notes.extend((piece_m > PIECE_NOTED_M).then(|| LONG_LINES_TEXT.to_owned()));
    Ok(Prepared {
        groups,
        tracks,
        coordinates: file.coordinates,
        notes,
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

/// The colours of the program, for what a file gives no colour.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Colours {
    /// Of lines, borders and dots.
    pub(crate) own: Color32,
    /// Of the inside of areas.
    pub(crate) own_area: Color32,
    /// Of the edge around a line or a dot.
    pub(crate) edge: Color32,
}

/// A set of shapes that a view draws.
pub(crate) struct Wanted<'a> {
    pub(crate) shapes: &'a Shapes,
}

/// The egui shapes of one view. The areas lie under the lines.
#[derive(Default)]
pub(crate) struct Drawing {
    pub(crate) areas: Vec<Shape>,
    pub(crate) lines: Vec<Shape>,
    /// The small dots, under the dots of the places.
    pub(crate) dots: Vec<Shape>,
}

#[derive(Clone, Copy)]
struct Dot {
    at: Pos2,
    colour: Color32,
}

/// The dots of a view: the first one of each cell and colour, in the order in which they
/// come. A cell is doubled as often as it takes to stay at [`DOTS_MAX`].
struct Cells {
    size: f32,
    seen: HashSet<(i32, i32, Color32)>,
    kept: Vec<Dot>,
}

/// The cell of side `size` and the colour of a dot.
fn cell_of(dot: &Dot, size: f32) -> (i32, i32, Color32) {
    let at = |v: f32| (v / size).floor() as i32;
    (at(dot.at.x), at(dot.at.y), dot.colour)
}

impl Cells {
    fn new() -> Cells {
        Cells {
            size: DOT_CELL_PT,
            seen: HashSet::new(),
            kept: Vec::new(),
        }
    }

    fn add(&mut self, dot: Dot) {
        if !self.seen.insert(cell_of(&dot, self.size)) {
            return;
        }
        self.kept.push(dot);
        while self.kept.len() > DOTS_MAX {
            // A larger cell holds whole smaller ones, so the first dot of each is
            // among the ones kept.
            self.size *= 2.0;
            self.seen.clear();
            let (size, seen) = (self.size, &mut self.seen);
            self.kept.retain(|dot| seen.insert(cell_of(dot, size)));
        }
    }

    /// Adds the dot of the point on the ground when the view shows it, or is so near to
    /// it that the dot reaches in.
    fn add_at(&mut self, projection: &Projection, p: [f64; 3], colour: Color32) {
        if colour.a() == 0 || projection.horizon(p) <= 0.0 {
            return;
        }
        let near = projection.rect().expand(DOT_EDGE_RADIUS_PT);
        if let Some(at) = projection.to_screen(p).filter(|&at| near.contains(at)) {
            self.add(Dot { at, colour });
        }
    }
}

/// How the dots of one sort look: the circle and the square, and the colour of an edge
/// around them.
struct DotLook {
    radius: f32,
    square: f32,
    edge: Option<(f32, f32, Color32)>,
}

/// Adds the dots to `out`: circles, or one mesh of squares for many. All edges lie
/// under all dots.
fn push_dots(out: &mut Vec<Shape>, dots: &[Dot], look: DotLook) {
    if dots.len() <= DOT_CIRCLES_MAX {
        if let Some((radius, _, colour)) = look.edge {
            out.extend(
                dots.iter()
                    .map(|d| Shape::circle_filled(d.at, radius, colour)),
            );
        }
        let circle = |d: &Dot| Shape::circle_filled(d.at, look.radius, d.colour);
        out.extend(dots.iter().map(circle));
        return;
    }
    let mut mesh = Mesh::default();
    let mut square = |dot: &Dot, side: f32, colour: Color32| {
        mesh.add_colored_rect(Rect::from_center_size(dot.at, Vec2::splat(side)), colour);
    };
    if let Some((_, side, colour)) = look.edge {
        dots.iter().for_each(|d| square(d, side, colour));
    }
    dots.iter().for_each(|d| square(d, look.square, d.colour));
    out.push(Shape::mesh(mesh));
}

/// The colour of a file as egui takes it, or the one of the program.
fn color(of_file: Option<[u8; 4]>, own: Color32) -> Color32 {
    of_file.map_or(own, |[r, g, b, a]| {
        Color32::from_rgba_unmultiplied(r, g, b, a)
    })
}

/// The trapezoids as one mesh of one colour.
fn mesh_of(projection: &Projection, slabs: &[Slab], colour: Color32) -> Shape {
    let mut mesh = Mesh::default();
    for slab in slabs {
        let first = mesh.vertices.len() as u32;
        let [low, high] = slab.y;
        for [x, y] in [
            [slab.left[0], low],
            [slab.right[0], low],
            [slab.right[1], high],
            [slab.left[1], high],
        ] {
            mesh.colored_vertex(projection.screen([x, y]), colour);
        }
        mesh.add_triangle(first, first + 1, first + 2);
        mesh.add_triangle(first, first + 2, first + 3);
    }
    Shape::mesh(mesh)
}

/// A part of a line or of a ring as a line on screen.
fn path_of_screen(projection: &Projection, part: &[[f64; 2]]) -> Vec<Pos2> {
    part.iter().map(|&p| projection.screen(p)).collect()
}

/// The parts of the lines of a shape that the view shows.
fn line_parts(projection: &Projection, parts: &[Vec<[f64; 3]>], step: f64) -> Vec<Vec<Pos2>> {
    parts
        .iter()
        .flat_map(|part| visible(projection, part, false, step))
        .map(|part| path_of_screen(projection, &part))
        .collect()
}

/// The colour that marks an area as a whole: the one of its line, or the one of the
/// program when that line is not seen.
fn mark_colour(look: Look, colours: Colours) -> Color32 {
    let line = color(look.line, colours.own);
    if line.a() > 0 { line } else { colours.own }
}

/// Whether the file wants anything of an area to be seen.
fn shows_area(look: Look, colours: Colours) -> bool {
    (look.fill && color(look.area, colours.own_area).a() > 0)
        || (look.outline && color(look.line, colours.own).a() > 0)
}

/// The fill of an area and its outline: the inside as a mesh, and the borders as closed
/// lines. An area whose fill is too much work keeps its outline, also when the file
/// has none, as else it would be gone.
fn area_shapes(
    projection: &Projection,
    area: &Area,
    look: Look,
    colours: Colours,
    budget: &mut Budget,
) -> Vec<Shape> {
    let inside = color(look.area, colours.own_area);
    let edge = color(look.line, colours.own);
    let filled = look.fill && inside.a() > 0;
    let slabs = if filled {
        fill(projection, area, STEP_PT, budget)
    } else {
        Some(Vec::new())
    };
    let outlined = (look.outline && edge.a() > 0) || slabs.is_none();
    let edge = mark_colour(look, colours);
    let mut shapes = Vec::new();
    if let Some(slabs) = slabs.filter(|slabs| !slabs.is_empty()) {
        shapes.push(mesh_of(projection, &slabs, inside));
    }
    if outlined {
        for ring in area.borders() {
            for part in visible(projection, ring, true, STEP_PT) {
                let points = path_of_screen(projection, &part);
                shapes.push(Shape::line(points, Stroke::new(look.width, edge)));
            }
        }
    }
    shapes
}

/// The size of a ball on screen: its diameter (points).
fn size_on_screen(projection: &Projection, ball: &Ball) -> f64 {
    2.0 * ball.radius_m / projection.metres_per_point_at(ball.middle)
}

/// The point on the ground under the middle of a ball (ECEF, m).
fn ground_under(ball: &Ball) -> [f64; 3] {
    geodetic_to_ecef(&on_ground(ball.middle)).into_array()
}

/// The egui shapes of the sets of `wanted`, the first set lowest. All edge lines lie
/// under all lines, so lines that cross stay clean.
pub(crate) fn draw(projection: &Projection, wanted: &[Wanted<'_>], colours: Colours) -> Drawing {
    let mut drawing = Drawing::default();
    let mut budget = Budget::default();
    let mut lines = Vec::new();
    let (mut places, mut small) = (Cells::new(), Cells::new());
    for item in wanted.iter().flat_map(|wanted| &wanted.shapes.items) {
        if !projection.shows(item.ball.middle, item.ball.radius_m) {
            continue;
        }
        match &item.form {
            Form::Dot(p) => {
                places.add_at(projection, *p, color(item.look.icon, colours.own));
            }
            Form::Line(parts) => {
                let colour = color(item.look.line, colours.own);
                if colour.a() == 0 {
                    continue;
                }
                if size_on_screen(projection, &item.ball) < SMALL_PT {
                    small.add_at(projection, ground_under(&item.ball), colour);
                    continue;
                }
                // A part of one point draws no line.
                for &p in parts.iter().filter_map(|part| match part.as_slice() {
                    [p] => Some(p),
                    _ => None,
                }) {
                    small.add_at(projection, p, colour);
                }
                for points in line_parts(projection, parts, STEP_PT) {
                    let edge = Stroke::new(item.look.width + EDGE_WIDER_PT, colours.edge);
                    drawing.lines.push(Shape::line(points.clone(), edge));
                    lines.push(Shape::line(points, Stroke::new(item.look.width, colour)));
                }
            }
            Form::Area(area) => {
                if !shows_area(item.look, colours) {
                    continue;
                }
                if size_on_screen(projection, &item.ball) < SMALL_PT {
                    let at = ground_under(&item.ball);
                    small.add_at(projection, at, mark_colour(item.look, colours));
                    continue;
                }
                let shapes = area_shapes(projection, area, item.look, colours, &mut budget);
                drawing.areas.extend(shapes);
            }
        }
    }
    drawing.lines.extend(lines);
    let small_look = DotLook {
        radius: SMALL_RADIUS_PT,
        square: SMALL_SQUARE_PT,
        edge: None,
    };
    push_dots(&mut drawing.dots, &small.kept, small_look);
    let place_look = DotLook {
        radius: DOT_RADIUS_PT,
        square: DOT_SQUARE_PT,
        edge: Some((DOT_EDGE_RADIUS_PT, DOT_EDGE_SQUARE_PT, colours.edge)),
    };
    push_dots(&mut drawing.dots, &places.kept, place_look);
    drawing
}
