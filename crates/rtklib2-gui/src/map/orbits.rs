//! The satellites on the globe: their marks, ids, signal lines and paths, how strong they
//! are drawn, the parts of a line that the Earth does not hide, which mark the pointer
//! hits, and the camera that shows the whole set.

use eframe::egui::emath::Rot2;
use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, Vec2, vec2};
use rtklib2_core::coord::geodetic_to_ecef;
use rtklib2_core::sat::System;

use super::labels::{self, beside};
use super::projection::{Camera, Projection, WIDTH_MAX_M, WIDTH_MIN_M, on_ground};
use crate::panels::map::{PLATE_CORNER, PLATE_MARGIN, TEXT_SIZE};
use crate::panels::{STALE_COLOR, system_color};
use crate::satellites::{Entry, GLONASS_RADIUS_M, Path, PlaceFrom};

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

/// The longitude of the target of the camera, east of the receiver (rad): the receiver
/// and the lines to the satellites are then seen from the side.
const TARGET_EAST_RAD: f64 = 58.0 * std::f64::consts::PI / 180.0;

/// The eye of the camera is at least this many times as far from the middle of the Earth
/// as the farthest satellite.
const EYE_PAST_FARTHEST: f64 = 1.35;

/// The free room of the camera left and right of the satellites (points).
const SIDE_MARGIN: f64 = 38.0;

/// The free room of the camera above and below the satellites (points).
const TOP_MARGIN: f64 = 32.0;

/// The halvings of the search for the width of the camera.
const WIDTH_HALVINGS: u8 = 40;

/// The radius of the mark of a satellite (points).
pub(crate) const MARK_RADIUS: f32 = 5.0;

/// The width of the edge in the colour of the sky around a mark (points).
pub(crate) const MARK_EDGE: f32 = 1.5;

/// The width of the outline of the mark of a satellite that is not used (points).
const OUTLINE_WIDTH: f32 = 2.0;

/// From these signal strengths on (dB-Hz) a signal line is one step stronger.
pub(crate) const LINE_STEPS_DBHZ: [u8; 3] = [25, 35, 45];

/// The width of a signal line by its step (points).
pub(crate) const LINE_WIDTHS: [f32; 4] = [0.7, 1.1, 1.8, 2.8];

/// The opacity of a signal line by its step.
pub(crate) const LINE_OPACITIES: [f32; 4] = [0.27, 0.40, 0.54, 0.70];

/// The length of a dash and of the gap after it, in a line to a satellite that is not
/// used (points).
const DASH: f32 = 5.0;

/// The radii of the rings of the mark of the receiver (points), from the outer one.
const RECEIVER_RADII: [f32; 4] = [8.0, 6.5, 4.0, 2.0];

/// The width of the line of the past hour (points).
const PAST_WIDTH: f32 = 2.0;

/// The opacity of each part of the line of the past hour, the newest first.
const PAST_OPACITIES: [f32; 6] = [0.8, 0.666, 0.532, 0.398, 0.264, 0.13];

/// The steps of a path in each part of the line of the past hour: ten minutes.
const PAST_PART_STEPS: usize = 5;

/// The radius and the spacing of the dots of the next hour (points), and their opacity.
const DOT_RADIUS: f32 = 0.75;
const DOT_SPACING: f32 = 6.5;
const DOT_OPACITY: f32 = 0.6;

/// The radius and the width of the ring around the chosen satellite (points).
pub(crate) const RING_RADIUS: f32 = 11.0;
const RING_WIDTH: f32 = 2.0;

/// The widths of the path of the chosen satellite: of its line, and the radius of its
/// dots (points).
const CHOSEN_PATH_WIDTH: f32 = 3.0;
const CHOSEN_DOT_RADIUS: f32 = 1.5;

/// The signal line of the chosen satellite is this many times as wide.
const CHOSEN_LINE_FACTOR: f32 = 1.25;

/// A satellite is hit by the pointer within this distance of its mark (points).
const HIT_REACH: f32 = 12.0;

/// One satellite as the globe draws it.
pub(crate) struct Object {
    /// The id that stands beside the mark.
    pub(crate) label: String,
    pub(crate) system: Option<System>,
    /// Its place in ECEF (m).
    pub(crate) place: [f64; 3],
    pub(crate) from: PlaceFrom,
    pub(crate) entry: Entry,
    /// Where it was and where it goes, when the paths are shown and its place is from
    /// orbit data.
    pub(crate) path: Option<Path>,
    /// The user chose it.
    pub(crate) chosen: bool,
}

/// The colours of the layer.
#[derive(Clone, Copy)]
pub(crate) struct Colours {
    /// Of the lines and of the mark of the receiver.
    pub(crate) ink: Color32,
    /// Of the chosen satellite.
    pub(crate) bright: Color32,
    /// Of the space behind the globe: the edges of the marks.
    pub(crate) sky: Color32,
    /// The newest data are old: marks and lines are grey.
    pub(crate) stale: bool,
}

/// The corners of the mark of a satellite of `system` around its middle, at `radius`.
/// A system with no shape of its own gets a circle: `None`.
fn corners(system: Option<System>, radius: f32) -> Option<Vec<Vec2>> {
    let around = |count: u8, turn: f32| {
        let step = std::f32::consts::TAU / f32::from(count);
        let corner = move |i| Rot2::from_angle(turn + f32::from(i) * step) * vec2(0.0, -radius);
        (0..count).map(corner).collect()
    };
    Some(match system? {
        System::Glonass => around(4, 0.0),
        System::Galileo => around(3, 0.0),
        System::BeiDou => around(4, std::f32::consts::FRAC_PI_4),
        System::Sbas => around(3, std::f32::consts::PI),
        System::Qzss => around(5, 0.0),
        System::Navic => cross(radius),
        _ => return None,
    })
}

/// The corners of a cross with arms along the diagonals.
fn cross(radius: f32) -> Vec<Vec2> {
    let (long, short) = (radius, 0.35 * radius);
    let arm = [vec2(-short, -long), vec2(short, -long), vec2(short, -short)];
    let turn = |quarter: u8, p: Vec2| {
        Rot2::from_angle(f32::from(quarter) * std::f32::consts::FRAC_PI_2) * p
    };
    let eighth = std::f32::consts::FRAC_PI_4;
    let all = (0..4).flat_map(|quarter| arm.map(|p| Rot2::from_angle(eighth) * turn(quarter, p)));
    all.collect()
}

/// The shapes of the mark of a satellite of `system` at `at`: filled when it is used,
/// else an outline, each on an edge in the colour of the sky.
pub(crate) fn mark_shapes(
    system: Option<System>,
    at: Pos2,
    used: bool,
    colour: Color32,
    sky: Color32,
) -> Vec<Shape> {
    let points = |radius| {
        let corners = corners(system, radius)?;
        Some(corners.into_iter().map(|c| at + c).collect::<Vec<_>>())
    };
    if used {
        let filled = |radius, colour: Color32| match points(radius) {
            None => Shape::circle_filled(at, radius, colour),
            Some(points) => Shape::Path(egui::epaint::PathShape {
                points,
                closed: true,
                fill: colour,
                stroke: Stroke::NONE.into(),
            }),
        };
        vec![
            filled(MARK_RADIUS + MARK_EDGE, sky),
            filled(MARK_RADIUS, colour),
        ]
    } else {
        let outline = |width: f32, colour: Color32| match points(MARK_RADIUS) {
            None => Shape::circle_stroke(at, MARK_RADIUS, Stroke::new(width, colour)),
            Some(points) => Shape::closed_line(points, Stroke::new(width, colour)),
        };
        vec![
            outline(OUTLINE_WIDTH + 2.0 * MARK_EDGE, sky),
            outline(OUTLINE_WIDTH, colour),
        ]
    }
}

/// The colour of a mark: that of the system, grey when stale, weaker as the eye comes
/// near the satellite.
fn mark_colour(system: Option<System>, stale: bool, strength: f32) -> Color32 {
    let colour = if stale {
        STALE_COLOR
    } else {
        system_color(system)
    };
    colour.gamma_multiply(strength)
}

/// Where the mark of `object` is drawn: `None` when the eye is too near, when the Earth
/// hides it and outside of the view. With its strength.
pub(crate) fn mark_at(projection: &Projection, object: &Object) -> Option<(Pos2, f32)> {
    let strength = strength(projection, object.place);
    let seen = strength > 0.0 && !projection.hides(object.place);
    let pos = seen.then(|| projection.to_screen(object.place)).flatten()?;
    projection.rect().contains(pos).then_some((pos, strength))
}

/// Said while the whole globe is in view and the eye is too near for the satellites.
pub(crate) const FARTHER_TEXT: &str = "Satellites are farther than the eye. Zoom out to see them.";

/// Said while the whole globe is in view and every satellite that the Earth does not
/// hide lies beside the view.
pub(crate) const OUTSIDE_TEXT: &str = "Satellites are outside the view. Zoom out to see them.";

/// What the view says when it shows the whole globe and no mark of `objects`.
pub(crate) fn notice(projection: &Projection, objects: &[Object]) -> Option<&'static str> {
    if !projection.sees_whole_earth() || objects.is_empty() {
        return None;
    }
    let faded = |one: &Object| strength(projection, one.place) <= 0.0;
    if !in_range(projection) || objects.iter().all(faded) {
        return Some(FARTHER_TEXT);
    }
    let beside = |one: &Object| {
        let pos = projection.to_screen(one.place);
        !projection.hides(one.place) && !pos.is_some_and(|p| projection.rect().contains(p))
    };
    let none_drawn = objects.iter().all(|one| mark_at(projection, one).is_none());
    (none_drawn && objects.iter().any(beside)).then_some(OUTSIDE_TEXT)
}

/// The colour of what marks out the chosen satellite, grey when stale.
fn bright(colours: Colours) -> Color32 {
    if colours.stale {
        STALE_COLOR
    } else {
        colours.bright
    }
}

/// The satellite whose mark is nearest to `pos`, within [`HIT_REACH`]. Of two marks as
/// near, the one that lies on top.
pub(crate) fn hit<'a>(
    projection: &Projection,
    objects: &'a [Object],
    pos: Pos2,
) -> Option<&'a Object> {
    let near = objects.iter().rev().filter_map(|object| {
        let (at, _) = mark_at(projection, object)?;
        let away = at.distance(pos);
        (away <= HIT_REACH).then_some((away, object))
    });
    near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, one)| one)
}

/// The marks of `objects`, in their order, and the box of each.
pub(crate) fn marks(
    projection: &Projection,
    objects: &[Object],
    colours: Colours,
) -> (Vec<Shape>, Vec<Rect>) {
    let mut shapes = Vec::new();
    let mut boxes = Vec::new();
    for object in objects {
        let Some((at, strength)) = mark_at(projection, object) else {
            continue;
        };
        let colour = mark_colour(object.system, colours.stale, strength);
        let sky = colours.sky.gamma_multiply(strength);
        let used = object.entry.used;
        shapes.extend(mark_shapes(object.system, at, used, colour, sky));
        let mut reach = MARK_RADIUS + MARK_EDGE;
        if object.chosen {
            let stroke = Stroke::new(RING_WIDTH, bright(colours).gamma_multiply(strength));
            shapes.push(Shape::circle_stroke(at, RING_RADIUS, stroke));
            reach = RING_RADIUS + RING_WIDTH / 2.0;
        }
        boxes.push(Rect::from_center_size(at, Vec2::splat(2.0 * reach)));
    }
    (shapes, boxes)
}

/// The ids beside the marks of `objects`, the strongest first. An id that would cover a
/// box of `taken` on each side of its mark is left out. The boxes of the ids are added
/// to `taken`.
pub(crate) fn ids(
    painter: &egui::Painter,
    projection: &Projection,
    objects: &[Object],
    taken: &mut Vec<Rect>,
    text: Color32,
    plate: Color32,
) -> Vec<Shape> {
    let mut shapes = Vec::new();
    for object in objects.iter().rev() {
        let Some((at, strength)) = mark_at(projection, object) else {
            continue;
        };
        let font = egui::FontId::proportional(TEXT_SIZE);
        let colour = text.gamma_multiply(strength);
        let galley = painter.layout_no_wrap(object.label.clone(), font, colour);
        let size = galley.size() + Vec2::splat(2.0 * PLATE_MARGIN);
        let reach = if object.chosen {
            RING_RADIUS + RING_WIDTH / 2.0
        } else {
            MARK_RADIUS + MARK_EDGE
        };
        let keep = reach + labels::GAP;
        let Some(place) = beside(projection.rect(), taken, at, keep, size) else {
            continue;
        };
        let fill = plate.gamma_multiply(strength);
        shapes.push(Shape::rect_filled(place, PLATE_CORNER, fill));
        let corner = place.min + Vec2::splat(PLATE_MARGIN);
        shapes.push(Shape::galley(corner, galley, colour));
        taken.push(place);
    }
    shapes
}

/// The signal lines from the ground point of `receiver` (ECEF, m) to each of `objects`,
/// in their order.
pub(crate) fn signal_lines(
    projection: &Projection,
    receiver: [f64; 3],
    objects: &[Object],
    colours: Colours,
) -> Shape {
    let from = geodetic_to_ecef(&on_ground(receiver)).into_array();
    let mut all = Vec::new();
    for object in objects {
        let strength = strength(projection, object.place);
        if strength <= 0.0 {
            continue;
        }
        let cno = object.entry.cno_dbhz;
        let step = LINE_STEPS_DBHZ.iter().filter(|&&s| cno >= s);
        let step = step.count();
        let colour = if colours.stale {
            STALE_COLOR
        } else {
            colours.ink
        };
        let mut colour = colour.gamma_multiply(LINE_OPACITIES[step] * strength);
        let mut width = LINE_WIDTHS[step];
        if object.chosen {
            colour = bright(colours).gamma_multiply(strength);
            width *= CHOSEN_LINE_FACTOR;
        }
        let stroke = Stroke::new(width, colour);
        for piece in pieces(projection, &[from, object.place]) {
            all.push(if object.entry.used {
                Shape::line(piece, stroke)
            } else {
                Shape::Vec(Shape::dashed_line(&piece, stroke, DASH, DASH))
            });
        }
    }
    Shape::Vec(all)
}

/// The lines of the path of one satellite in ECEF (m).
pub(crate) struct PathLines {
    /// The parts of the past hour, the newest first.
    pub(crate) past: Vec<Vec<[f64; 3]>>,
    /// The next hour.
    pub(crate) ahead: Vec<[f64; 3]>,
}

/// The lines of the path of `object`: the parts of the past hour, the newest
/// first, and the next hour. Each starts where the part before it ends, and the first
/// ones at the drawn place.
pub(crate) fn path_lines(object: &Object) -> Option<PathLines> {
    let path = object.path.as_ref()?;
    let from_place = |points: &[[f64; 3]]| {
        let all = std::iter::once(&object.place).chain(points);
        all.copied().collect::<Vec<_>>()
    };
    let past = from_place(&path.past);
    // The drawn place is one point before the first step of the path.
    let parts = (0..PAST_OPACITIES.len()).map_while(|part| {
        let start = if part == 0 {
            0
        } else {
            part * PAST_PART_STEPS + 1
        };
        let end = ((part + 1) * PAST_PART_STEPS + 2).min(past.len());
        (start + 1 < end).then(|| past[start..end].to_vec())
    });
    Some(PathLines {
        past: parts.collect(),
        ahead: from_place(&path.ahead),
    })
}

/// The paths of `objects`: a line for the past hour, fainter with age, and dots for the
/// next one.
pub(crate) fn paths(projection: &Projection, objects: &[Object], colours: Colours) -> Shape {
    let mut all = Vec::new();
    for object in objects {
        let strength = strength(projection, object.place);
        let Some(PathLines { past, ahead }) = path_lines(object).filter(|_| strength > 0.0) else {
            continue;
        };
        let mut colour = if colours.stale {
            STALE_COLOR
        } else {
            system_color(object.system)
        };
        let (mut width, mut radius) = (PAST_WIDTH, DOT_RADIUS);
        if object.chosen {
            colour = bright(colours);
            (width, radius) = (CHOSEN_PATH_WIDTH, CHOSEN_DOT_RADIUS);
        }
        // The chosen path is not faint.
        let opacity_of = |opacity: f32| if object.chosen { 1.0 } else { opacity };
        for (part, opacity) in past.iter().zip(PAST_OPACITIES).rev() {
            let faded = colour.gamma_multiply(opacity_of(opacity) * strength);
            let stroke = Stroke::new(width, faded);
            let pieces = pieces(projection, part).into_iter();
            all.extend(pieces.map(|piece| Shape::line(piece, stroke)));
        }
        let colour = colour.gamma_multiply(opacity_of(DOT_OPACITY) * strength);
        for piece in pieces(projection, &ahead) {
            all.extend(Shape::dotted_line(&piece, colour, DOT_SPACING, radius));
        }
    }
    Shape::Vec(all)
}

/// The mark of the receiver where the signal lines start.
pub(crate) fn receiver_mark(at: Pos2, colours: Colours) -> Vec<Shape> {
    let fills = [colours.sky, colours.ink, colours.sky, colours.ink];
    let rings = RECEIVER_RADII.into_iter().zip(fills);
    rings
        .map(|(radius, fill)| Shape::circle_filled(at, radius, fill))
        .collect()
}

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

/// The camera that shows all `places` (ECEF) in a view of `size` points: its target is
/// east of the receiver at half of its latitude, or without a receiver the target of
/// `before`. Its width is the smallest one with the eye [`EYE_PAST_FARTHEST`] times as
/// far as the farthest place and each place in view, but never over [`WIDTH_MAX_M`].
/// `None` without places.
pub(crate) fn camera(
    receiver: Option<[f64; 3]>,
    places: &[[f64; 3]],
    before: Camera,
    size: Vec2,
) -> Option<Camera> {
    let farthest = places.iter().map(|&p| from_centre(p)).reduce(f64::max)?;
    let (lat, lon) = match receiver {
        None => (before.lat, before.lon),
        Some(receiver) => {
            use std::f64::consts::{PI, TAU};
            let place = on_ground(receiver);
            let east = place.longitude_rad() + TARGET_EAST_RAD;
            (place.latitude_rad() / 2.0, (east + PI).rem_euclid(TAU) - PI)
        }
    };
    let rect = Rect::from_min_size(Pos2::ZERO, size);
    let half = [
        f64::from(size.x) / 2.0 - SIDE_MARGIN,
        f64::from(size.y) / 2.0 - TOP_MARGIN,
    ];
    let fits = |width_m: f64| {
        let projection = Projection::new(Camera { lat, lon, width_m }, rect);
        from_centre(projection.eye()) >= EYE_PAST_FARTHEST * farthest
            && places.iter().all(|&p| {
                let plane = projection.plane(p);
                plane.is_some_and(|[x, y]| x.abs() <= half[0] && y.abs() <= half[1])
            })
    };
    let (mut narrow, mut wide) = (WIDTH_MIN_M, WIDTH_MAX_M);
    for _ in 0..WIDTH_HALVINGS {
        let middle = (narrow * wide).sqrt();
        if fits(middle) {
            wide = middle;
        } else {
            narrow = middle;
        }
    }
    Some(Camera {
        lat,
        lon,
        width_m: wide,
    })
}

#[cfg(test)]
mod tests {
    //! Each assert message starts with the id of its check; search the id in this file
    //! to find the check.

    use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};

    use super::*;
    use crate::satellites::tests::{ray_point, satellite_of, traced};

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
        // At this width the line goes behind the Earth far from the points at which it
        // is split.
        let width_m = 66_000_000.0;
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

    /// Made-up satellites around a receiver: 24 directions at two radii.
    fn around(receiver: [f64; 3]) -> Vec<[f64; 3]> {
        let mut places = Vec::new();
        for radius in [25_510_000.0, 42_164_000.0] {
            for azimuth in (0..360u16).step_by(45) {
                for elevation in [10.0, 40.0, 80.0] {
                    let az = f64::from(azimuth);
                    places.push(ray_point(receiver, az, elevation, radius));
                }
            }
        }
        places
    }

    // The bounds of the width come from a separate computation over these cases, with 1 %
    // of room.
    #[test]
    fn b5_the_camera_shows_all_satellites_and_the_receiver() {
        let before = Camera {
            lat: 0.1,
            lon: 0.2,
            width_m: 1_000.0,
        };
        let receivers = [
            (0.0, 0.0),
            (50.0, 10.0),
            (-65.0, -60.0),
            (90.0, 0.0),
            (20.0, 180.0),
        ];
        for (lat, lon) in receivers {
            let place = [f64::to_radians(lat), f64::to_radians(lon), 0.0];
            let receiver = geodetic_to_ecef(&Geodetic::from_raw(place)).into_array();
            let places = around(receiver);
            assert_eq!(places.len(), 48, "B5 count");
            let farthest = places.iter().map(|&p| from_centre(p)).fold(0.0, f64::max);
            for size in [SIZE, Vec2::new(547.0, 380.0), Vec2::new(400.0, 700.0)] {
                let case = format!("B5 {lat} {lon} {size:?}");
                let found = camera(Some(receiver), &places, before, size).expect("B5");
                let shows_all = |width_m: f64| {
                    let rect = Rect::from_min_size(Pos2::ZERO, size);
                    let projection = Projection::new(Camera { width_m, ..found }, rect);
                    let inside = rect.shrink2(Vec2::new(37.9, 31.9));
                    from_centre(projection.eye()) >= 1.35 * farthest
                        && places
                            .iter()
                            .all(|&p| projection.to_screen(p).is_some_and(|s| inside.contains(s)))
                };
                assert!(shows_all(found.width_m * 1.000_001), "{case}");
                assert!(!shows_all(found.width_m * 0.9), "{case}: too wide");
                let rect = Rect::from_min_size(Pos2::ZERO, size);
                assert!(!Projection::new(found, rect).hides(receiver), "{case}");
                assert!((found.lat.to_degrees() - lat / 2.0).abs() < 1e-6, "{case}");
                let east = (found.lon.to_degrees() - lon - 58.0).rem_euclid(360.0);
                assert!(east.min(360.0 - east) < 1e-6, "{case}: {east}");
                let width = found.width_m;
                assert!(
                    (0.99 * 98_000_000.0..1.01 * 151_000_000.0).contains(&width),
                    "{case} {width}"
                );
            }
        }
        let only = [[0.0, 30_000_000.0, 0.0]];
        let without = camera(None, &only, before, SIZE).expect("B5");
        assert_eq!(
            (without.lat, without.lon),
            (before.lat, before.lon),
            "B5 target"
        );
        assert_eq!(camera(None, &[], before, SIZE), None, "B5 no places");
    }

    // The eye would have to stand 1.35 million km from the middle of the Earth.
    #[test]
    fn b5_the_camera_is_never_wider_than_the_widest_view() {
        let before = Camera {
            lat: 0.1,
            lon: 0.2,
            width_m: 1_000.0,
        };
        let far = [[0.0, 1.0e9, 0.0]];
        let found = camera(None, &far, before, SIZE).expect("B5");
        assert_eq!(found.width_m, WIDTH_MAX_M, "B5 limit");
    }

    // With the whole Earth in a view that is wider than high the eye is 23,364 km from
    // the middle of the Earth, too near for the satellites. In the view of 400 x 700 it
    // stands 39,840 km from there, because the view angle goes with the height and the
    // disc with the width: the satellites are then in range.
    #[test]
    fn b6_satellites_are_in_range_only_from_far() {
        for size in [SIZE, Vec2::new(547.0, 380.0), Vec2::new(400.0, 700.0)] {
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            let whole = Projection::new(Camera::whole_earth(0.6, 0.2, size), rect);
            assert!(whole.sees_whole_earth(), "B6 {size:?}");
            assert_eq!(in_range(&whole), size.x < size.y, "B6 {size:?}");
            let near = view(35.0, 10.0, 5_000_000.0, size);
            assert!(!near.sees_whole_earth() && !in_range(&near), "B6 {size:?}");
        }
        assert!(in_range(&view(35.0, 10.0, 98_000_000.0, SIZE)), "B6 far");
    }
}
