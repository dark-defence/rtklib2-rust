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

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use eframe::egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, Vec2};
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::geodetic_to_ecef;
use rtklib2_core::time::Time;

use super::fill::{Area, Budget, Slab, fill};
use super::path::{PIECE_M, Rule, line, on_ellipsoid, pieces, visible};
use super::projection::{Projection, on_ground};
use super::world::Ball;
use crate::job::Progress;
use crate::kml::{Geometry, KmlFile, KmlTrack, LonLat, Look, WIDTH_DEFAULT};
use crate::solution_file::{Failure, message};
use crate::solution_file::{grouped, median_step};
use crate::track::{BLOCK_POINTS, Points, SolutionKind, TrackPoint};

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

/// The most that the step grows for a view with too much in it (points).
const STEP_MAX_PT: f64 = 48.0;

/// A shape is never thinned by more than its size on screen over this number, so that a
/// small one keeps its corners.
const SIZE_IN_STEPS: f64 = 8.0;

/// The most points of the lines of one view, and the most trapezoids and outline points
/// of its areas (start value, `untested`).
const IN_VIEW_MAX: usize = 20_000;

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

/// The most dots of each sort in a view; the cells grow to hold them, and then take one
/// dot for all colours (start value, `untested`).
const DOTS_MAX: usize = 20_000;

/// The most names of places in one view.
const NAMES_MAX: usize = 200;

/// The colour of the program over a dark and over a light map.
const OWN_DARK: Color32 = Color32::from_rgb(0xe3, 0xcb, 0x6e);
const OWN_LIGHT: Color32 = Color32::from_rgb(0x8a, 0x6a, 0x00);

/// The opacity of an area in the colour of the program.
const OWN_AREA_ALPHA: u8 = 18;

/// The opacity of the edge around lines and dots, black over a dark map and white over
/// a light one.
const EDGE_DARK_ALPHA: u8 = 217;
const EDGE_LIGHT_ALPHA: u8 = 230;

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

/// One track. The first [`TRACKS_TIMED_MAX`] tracks of a file keep their times and have
/// no shapes; each further one is a shape.
pub(crate) struct PreparedTrack {
    /// The name of the file, or `Track` and its place among the tracks.
    pub(crate) name: Arc<str>,
    /// The file hides it.
    pub(crate) hidden: bool,
    /// The number of its places.
    pub(crate) points: usize,
    /// Its points with times, on the ellipsoid. The times do not go back, and a line
    /// is broken only where a step is much longer than the one before, also between the
    /// parts of a `MultiTrack`, where KML asks for no line.
    pub(crate) timed: Option<Arc<Points>>,
    /// Without `timed`: its line, or its dot when it has one place.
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

    /// The dots of the places (ECEF, m), with their names.
    pub(crate) fn places(&self) -> impl Iterator<Item = ([f64; 3], Option<&Arc<str>>)> {
        self.items.iter().filter_map(|item| match item.form {
            Form::Dot(at) => Some((at, item.name.as_ref())),
            _ => None,
        })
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

/// The most tracks of one file that keep their times and get a row, a mark and a colour
/// of their own (start value, `untested`).
pub(crate) const TRACKS_TIMED_MAX: usize = 20;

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
    for track in tracks.iter().skip(TRACKS_TIMED_MAX) {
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
    let mut timed = Vec::new();
    let tracks: Vec<Path> = std::mem::take(&mut file.tracks)
        .into_iter()
        .enumerate()
        .map(|(part, track)| {
            if part < TRACKS_TIMED_MAX {
                timed.push(timed_points(&track.points, progress)?);
            }
            Ok(path_of(track))
        })
        .collect::<Result<_, Failure>>()?;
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
    let mut timed = timed.into_iter();
    let tracks: Vec<PreparedTrack> = tracks
        .into_iter()
        .enumerate()
        .map(|(part, track)| {
            look(progress)?;
            let name = track
                .name
                .clone()
                .map(|name| names.cut(name))
                .unwrap_or_else(|| format!("Track {}", part + 1).into());
            Ok(prepared_track(name, track, timed.next(), piece_m))
        })
        .collect::<Result<_, Failure>>()?;
    let mut notes = file.notes;
    notes.extend((piece_m > PIECE_NOTED_M).then(|| LONG_LINES_TEXT.to_owned()));
    notes.extend(untimed_note(tracks.len().saturating_sub(TRACKS_TIMED_MAX)));
    Ok(Prepared {
        groups,
        tracks,
        coordinates: file.coordinates,
        notes,
    })
}

/// The places of a track with their times, at the height 0 of the ellipsoid.
fn timed_points(track: &[(Time, LonLat)], progress: &Progress) -> Result<Arc<Points>, Failure> {
    let mut points = Points::default();
    for (at, &(time, place)) in track.iter().enumerate() {
        if at % BLOCK_POINTS == 0 {
            look(progress)?;
        }
        let ecef = on_ellipsoid(place);
        points.push(TrackPoint::new(Some(time), ecef, SolutionKind::Other));
    }
    points.set_step(median_step(track.iter().map(|&(time, _)| time)));
    Ok(Arc::new(points))
}

/// What is said of the `count` tracks past [`TRACKS_TIMED_MAX`].
fn untimed_note(count: usize) -> Option<String> {
    let tracks = match count {
        0 => return None,
        1 => "1 more track is shown as a line".to_owned(),
        _ => format!("{} more tracks are shown as lines", grouped(count)),
    };
    Some(format!("{tracks}."))
}

/// A track without its times.
fn path_of(track: KmlTrack) -> Path {
    Path {
        name: track.name,
        hidden: track.hidden,
        line: track.line,
        places: track.points.into_iter().map(|(_, at)| at).collect(),
    }
}

fn prepared_track(
    name: Arc<str>,
    track: Path,
    timed: Option<Arc<Points>>,
    piece_m: f64,
) -> PreparedTrack {
    let mut shapes = Shapes::default();
    // A track with times is drawn from them: no line is made of it, which the limit of
    // made points does not count either.
    if timed.is_none() {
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
    }
    PreparedTrack {
        name,
        hidden: track.hidden,
        points: track.places.len(),
        timed,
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

impl Colours {
    /// The colours over a map that looks dark, such as a satellite picture, or light.
    pub(crate) fn of(dark: bool) -> Colours {
        let (own, edge) = if dark {
            (OWN_DARK, Color32::from_black_alpha(EDGE_DARK_ALPHA))
        } else {
            (OWN_LIGHT, Color32::from_white_alpha(EDGE_LIGHT_ALPHA))
        };
        let [r, g, b, _] = own.to_array();
        Colours {
            own,
            own_area: Color32::from_rgba_unmultiplied(r, g, b, OWN_AREA_ALPHA),
            edge,
        }
    }
}

/// A set of shapes that a view draws.
pub(crate) struct Wanted<'a> {
    pub(crate) shapes: &'a Shapes,
    /// Whether the names of its places are wanted.
    pub(crate) named: bool,
    /// What a place without a name of its own is called.
    pub(crate) unnamed: Option<&'a Arc<str>>,
}

/// Whether all of `parts` is one dot.
pub(crate) fn is_one_dot(parts: &[&Shapes]) -> bool {
    let mut items = parts.iter().flat_map(|shapes| &shapes.items);
    let first = items.next().map(|item| &item.form);
    matches!(first, Some(Form::Dot(_))) && items.next().is_none()
}

/// The name of a place whose dot the view shows.
pub(crate) struct Name {
    /// Where the dot is.
    pub(crate) at: Pos2,
    pub(crate) text: Arc<str>,
}

/// The egui shapes of one view. The areas lie under the lines.
#[derive(Default)]
pub(crate) struct Drawing {
    pub(crate) areas: Vec<Shape>,
    pub(crate) lines: Vec<Shape>,
    /// The small dots, under the dots of the places.
    pub(crate) dots: Vec<Shape>,
    /// The lines and areas that are too much for the view: a small dot stands for one
    /// that is left out, and an area whose fill is too much keeps its outline.
    pub(crate) missing: usize,
    /// Up to 200 names of the places that are dots, from the top one down.
    pub(crate) names: Vec<Name>,
}

/// What `make` gives for each shape, with its size on screen, in their order, and the
/// shapes that do not fit. `make` says how much of [`IN_VIEW_MAX`] a shape takes at a
/// step of thinning. Over the limit, the step doubles up to [`STEP_MAX_PT`] and all is
/// made again; there a shape that does not fit is left out.
fn within_limit<'a, T>(
    items: &[(&'a Item, f64)],
    mut make: impl FnMut(&'a Item, f64) -> (usize, T),
) -> (Vec<T>, Vec<&'a Item>) {
    let mut step = STEP_PT;
    'pass: loop {
        let (mut sum, mut made, mut left) = (0, Vec::new(), Vec::new());
        for &(item, size) in items {
            let own = step.min((size / SIZE_IN_STEPS).max(STEP_PT));
            let (count, value) = make(item, own);
            if sum + count <= IN_VIEW_MAX {
                sum += count;
                made.push(value);
            } else if step < STEP_MAX_PT {
                step *= 2.0;
                continue 'pass;
            } else {
                left.push(item);
            }
        }
        return (made, left);
    }
}

#[derive(Clone, Copy)]
struct Dot<'a> {
    at: Pos2,
    colour: Color32,
    name: Option<&'a Arc<str>>,
}

/// The dots of a view: the first one of each cell and colour. They come from the top
/// one down, so the one that lies on top stays. A dot without a name takes the one of
/// the next lower dot of its cell. While there are over [`DOTS_MAX`], a cell is
/// doubled, up to the largest one. Then a cell has one dot for all colours, so the
/// number of dots ends at the limit whatever the file says.
struct Cells<'a> {
    size: f32,
    /// The largest side of a cell, from [`largest_cell`].
    largest: f32,
    by_colour: bool,
    /// The place in `kept` of the dot of each cell.
    seen: HashMap<(i32, i32, Option<Color32>), usize>,
    kept: Vec<Dot<'a>>,
}

/// The side of a cell at which a view in `rect`, with the margin where dots still reach
/// in, has at most [`DOTS_MAX`] cells.
fn largest_cell(rect: Rect) -> f32 {
    let size = rect.expand(DOT_EDGE_RADIUS_PT).size();
    let mut side = DOT_CELL_PT;
    // Cells that begin and end inside of the view make one more in a row.
    while ((size.x / side).ceil() + 1.0) * ((size.y / side).ceil() + 1.0) > DOTS_MAX as f32 {
        side *= 2.0;
    }
    side
}

impl<'a> Cells<'a> {
    fn new(rect: Rect) -> Cells<'a> {
        Cells {
            size: DOT_CELL_PT,
            largest: largest_cell(rect),
            by_colour: true,
            seen: HashMap::new(),
            kept: Vec::new(),
        }
    }

    /// Keeps the dot when its cell has none; else gives the dot of the cell its name
    /// when it has none.
    fn put(&mut self, dot: Dot<'a>) {
        let at = |v: f32| (v / self.size).floor() as i32;
        let colour = self.by_colour.then_some(dot.colour);
        match self.seen.entry((at(dot.at.x), at(dot.at.y), colour)) {
            Entry::Vacant(cell) => {
                cell.insert(self.kept.len());
                self.kept.push(dot);
            }
            Entry::Occupied(cell) => {
                let kept = &mut self.kept[*cell.get()];
                kept.name = kept.name.or(dot.name);
            }
        }
    }

    fn add(&mut self, dot: Dot<'a>) {
        self.put(dot);
        while self.kept.len() > DOTS_MAX && self.by_colour {
            if self.size < self.largest {
                self.size *= 2.0;
            } else {
                self.by_colour = false;
            }
            // A larger cell holds whole smaller ones, so the first dot of each is
            // among the ones kept.
            self.seen.clear();
            for dot in std::mem::take(&mut self.kept) {
                self.put(dot);
            }
        }
    }

    /// Adds the dot of the point on the ground when the view shows it, or is so near to
    /// it that the dot reaches in.
    fn add_at(
        &mut self,
        projection: &Projection,
        p: [f64; 3],
        colour: Color32,
        name: Option<&'a Arc<str>>,
    ) {
        if colour.a() == 0 || projection.horizon(p) <= 0.0 {
            return;
        }
        let near = projection.rect().expand(DOT_EDGE_RADIUS_PT);
        if let Some(at) = projection.to_screen(p).filter(|&at| near.contains(at)) {
            self.add(Dot { at, colour, name });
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
/// under all dots, and the first dot of `dots` is painted last.
fn push_dots(out: &mut Vec<Shape>, dots: &[Dot<'_>], look: DotLook) {
    if dots.len() <= DOT_CIRCLES_MAX {
        if let Some((radius, _, colour)) = look.edge {
            out.extend(
                dots.iter()
                    .rev()
                    .map(|d| Shape::circle_filled(d.at, radius, colour)),
            );
        }
        let circle = |d: &Dot| Shape::circle_filled(d.at, look.radius, d.colour);
        out.extend(dots.iter().rev().map(circle));
        return;
    }
    let mut mesh = Mesh::default();
    let mut square = |dot: &Dot<'_>, side: f32, colour: Color32| {
        mesh.add_colored_rect(Rect::from_center_size(dot.at, Vec2::splat(side)), colour);
    };
    if let Some((_, side, colour)) = look.edge {
        dots.iter().rev().for_each(|d| square(d, side, colour));
    }
    dots.iter()
        .rev()
        .for_each(|d| square(d, look.square, d.colour));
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

/// An area on screen.
struct DrawnArea {
    shapes: Vec<Shape>,
    /// Its fill was too much work.
    unfilled: bool,
}

/// The fill of an area and its outline: the inside as a mesh, and the borders as closed
/// lines. An area whose fill is too much work keeps its outline, also when the file
/// has none, as else it would be gone. Gives the number of trapezoids and outline
/// points too.
fn area_shapes(
    projection: &Projection,
    area: &Area,
    look: Look,
    step: f64,
    colours: Colours,
    budget: &mut Budget,
) -> (usize, DrawnArea) {
    let inside = color(look.area, colours.own_area);
    let edge = color(look.line, colours.own);
    let filled = look.fill && inside.a() > 0;
    let slabs = if filled {
        fill(projection, area, step, budget)
    } else {
        Some(Vec::new())
    };
    let unfilled = slabs.is_none();
    let outlined = (look.outline && edge.a() > 0) || unfilled;
    let edge = mark_colour(look, colours);
    let mut shapes = Vec::new();
    let mut count = 0;
    if let Some(slabs) = slabs.filter(|slabs| !slabs.is_empty()) {
        count += slabs.len();
        shapes.push(mesh_of(projection, &slabs, inside));
    }
    if outlined {
        for ring in area.borders() {
            for part in visible(projection, ring, true, step) {
                let points = path_of_screen(projection, &part);
                count += points.len();
                shapes.push(Shape::line(points, Stroke::new(look.width, edge)));
            }
        }
    }
    (count, DrawnArea { shapes, unfilled })
}

/// The size of a ball on screen: its diameter (points).
fn size_on_screen(projection: &Projection, ball: &Ball) -> f64 {
    2.0 * ball.radius_m / projection.metres_per_point_at(ball.middle)
}

/// The point on the ground under the middle of a ball (ECEF, m).
fn ground_under(ball: &Ball) -> [f64; 3] {
    geodetic_to_ecef(&on_ground(ball.middle)).into_array()
}

/// The shapes of a view that are lines or areas, with their size on screen.
#[derive(Default)]
struct Large<'a> {
    lines: Vec<(&'a Item, f64)>,
    areas: Vec<(&'a Item, f64)>,
}

/// Sorts the shapes that may show, from the top one down: places and small shapes go to
/// their dots, the others are given back.
fn sort_out<'a>(
    projection: &Projection,
    wanted: &[Wanted<'a>],
    colours: Colours,
    places: &mut Cells<'a>,
    small: &mut Cells<'a>,
) -> Large<'a> {
    let mut large = Large::default();
    let items = wanted
        .iter()
        .rev()
        .flat_map(|w| w.shapes.items.iter().rev().map(move |item| (item, w)));
    for (item, one) in items {
        // A dot reaches into the view from a place that is just beside it.
        let reach = match item.form {
            Form::Dot(_) => {
                f64::from(DOT_EDGE_RADIUS_PT) * projection.metres_per_point_at(item.ball.middle)
            }
            _ => item.ball.radius_m,
        };
        if !projection.shows(item.ball.middle, reach) {
            continue;
        }
        let (mark, into) = match &item.form {
            Form::Dot(p) => {
                let name = item.name.as_ref().or(one.unnamed);
                let name = name.filter(|_| one.named);
                places.add_at(projection, *p, color(item.look.icon, colours.own), name);
                continue;
            }
            Form::Line(_) => (color(item.look.line, colours.own), &mut large.lines),
            Form::Area(_) if shows_area(item.look, colours) => {
                (mark_colour(item.look, colours), &mut large.areas)
            }
            Form::Area(_) => continue,
        };
        if mark.a() == 0 {
            continue;
        }
        let size = size_on_screen(projection, &item.ball);
        if size < SMALL_PT {
            small.add_at(projection, ground_under(&item.ball), mark, None);
            continue;
        }
        into.push((item, size));
        // A part of one point draws no line.
        if let Form::Line(parts) = &item.form {
            for part in parts {
                if let [p] = part.as_slice() {
                    small.add_at(projection, *p, mark, None);
                }
            }
        }
    }
    large
}

/// The egui shapes of the sets of `wanted`, the first set lowest and in a set each
/// shape over the ones before it. All edge lines lie under all lines, so lines that cross
/// stay clean.
///
/// What lies on top wins: the dot of a cell, the names, the [`Budget`] of the fills and
/// the limits of lines and areas are given out from the top down.
///
/// The cost of the view and what it draws are bounded: a shape that can not be seen is
/// skipped, one under 3 points is a small dot, there are at most 20,000 points of lines,
/// 20,000 trapezoids and outline points of areas, 20,000 dots of each sort and 200
/// names, and the fills share a [`Budget`]. [`Drawing::missing`] counts what does not
/// fit.
pub(crate) fn draw<'a>(
    projection: &Projection,
    wanted: &[Wanted<'a>],
    colours: Colours,
) -> Drawing {
    let mut drawing = Drawing::default();
    let rect = projection.rect();
    let (mut places, mut small) = (Cells::new(rect), Cells::new(rect));
    let large = sort_out(projection, wanted, colours, &mut places, &mut small);
    let mut budget = Budget::default();
    let (areas, areas_left) = within_limit(&large.areas, |item, step| match &item.form {
        Form::Area(area) => {
            let (count, drawn) =
                area_shapes(projection, area, item.look, step, colours, &mut budget);
            (count, Some(drawn))
        }
        _ => (0, None),
    });
    for area in areas.into_iter().flatten().rev() {
        drawing.missing += usize::from(area.unfilled);
        drawing.areas.extend(area.shapes);
    }
    let (lines, lines_left) = within_limit(&large.lines, |item, step| {
        let parts = match &item.form {
            Form::Line(parts) => line_parts(projection, parts, step),
            _ => Vec::new(),
        };
        (parts.iter().map(Vec::len).sum(), (item.look, parts))
    });
    let mut over = Vec::new();
    for (look, parts) in lines.into_iter().rev() {
        for points in parts {
            let edge = Stroke::new(look.width + EDGE_WIDER_PT, colours.edge);
            drawing.lines.push(Shape::line(points.clone(), edge));
            let stroke = Stroke::new(look.width, color(look.line, colours.own));
            over.push(Shape::line(points, stroke));
        }
    }
    drawing.lines.extend(over);
    // Lines lie over areas, so they come first here.
    for item in lines_left.into_iter().chain(areas_left) {
        let mark = mark_colour(item.look, colours);
        small.add_at(projection, ground_under(&item.ball), mark, None);
        drawing.missing += 1;
    }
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
    let seen = places
        .kept
        .iter()
        .filter(|d| projection.rect().contains(d.at));
    drawing.names = seen
        .filter_map(|dot| {
            let text = Arc::clone(dot.name?);
            Some(Name { at: dot.at, text })
        })
        .take(NAMES_MAX)
        .collect();
    drawing
}
