//! Lines on the ground: the places of a line or of a border given in degrees of
//! longitude and latitude, as points on the WGS84 ellipsoid (ECEF, m, height 0), and
//! the parts of them that a view shows.
//!
//! The two follow different rules of OGC KML 2.2 (07-147r2). A *line* follows table 1
//! of clause 6.3.2: each point of the straight line between two places goes to the
//! ground along the line through the middle of the Earth. A *border* of a polygon
//! follows table 2 of clause 6.3.3: it is straight in the plane of longitude and
//! latitude.
//!
//! All coordinates must be finite, a longitude in -360 to 360 and a latitude in -90 to
//! 90.

use eframe::egui::Vec2;
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};

use super::projection::{Projection, from_unit, unit_space};

/// Longest piece of a line or of a border (m, start value, `untested`). Straight pieces
/// of this length miss a line by at most 0.02 m and a parallel at 60 degrees by at
/// most 0.04 m.
pub(crate) const PIECE_M: f64 = 1_000.0;

/// The most degrees of longitude in one piece of a border.
const BORDER_PIECE_DEG: f64 = 1.0;

/// The length of one degree of latitude at a pole, the longest one (m, WGS 84).
const DEGREE_OF_LATITUDE_M: f64 = 111_694.0;

/// The length of one degree of longitude at the equator (m, WGS 84).
const DEGREE_OF_LONGITUDE_M: f64 = 111_320.0;

/// What a part of a line is cut at: the view, this many points larger to each side.
const VIEW_MARGIN_PT: f64 = 10.0;

/// Two ends of a line are opposite each other when the sum of their vectors in the
/// space of the unit sphere is shorter than this.
const OPPOSITE: f64 = 1e-9;

/// Which rule joins two places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rule {
    /// The line of table 1.
    Line,
    /// The border of table 2, a ring that is closed.
    Border,
}

/// The ECEF point of `[longitude, latitude]` in degrees, at height 0.
pub(crate) fn on_ellipsoid([lon, lat]: [f64; 2]) -> [f64; 3] {
    let place = Geodetic::from_raw([lat.to_radians(), lon.to_radians(), 0.0]);
    geodetic_to_ecef(&place).into_array()
}

/// The number of pieces that a length of `ratio` pieces needs, at least 1.
fn count(ratio: f64) -> usize {
    // A ratio past the largest integer stays at the largest one.
    (ratio.ceil() as usize).max(1)
}

/// The great circle from one place to another in the space of the unit sphere.
struct Arc {
    from: [f64; 3],
    to: [f64; 3],
    /// The angle between the two (rad).
    angle: f64,
}

impl Arc {
    /// `None` when the two places lie opposite each other, so no way is defined.
    fn new(a: [f64; 2], b: [f64; 2]) -> Option<Arc> {
        let from = unit_space(&on_ellipsoid(a));
        let to = unit_space(&on_ellipsoid(b));
        let sum: [f64; 3] = std::array::from_fn(|i| from[i] + to[i]);
        if norm(sum) < OPPOSITE {
            return None;
        }
        let cross = [
            from[1] * to[2] - from[2] * to[1],
            from[2] * to[0] - from[0] * to[2],
            from[0] * to[1] - from[1] * to[0],
        ];
        let dot: f64 = (0..3).map(|i| from[i] * to[i]).sum();
        let angle = norm(cross).atan2(dot);
        Some(Arc { from, to, angle })
    }

    fn pieces(&self, piece_m: f64) -> usize {
        count(self.angle * RE_WGS84 / piece_m)
    }

    /// The point at the share `t`, inside `0 < t < 1`, of the angle.
    fn at(&self, t: f64) -> [f64; 3] {
        let part = |share: f64| (share * self.angle).sin() / self.angle.sin();
        let (near, far) = (part(1.0 - t), part(t));
        from_unit(std::array::from_fn(|i| {
            near * self.from[i] + far * self.to[i]
        }))
    }
}

/// The length of a vector.
fn norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// The degrees of longitude from `from` to `to` in a border. A step of up to 180 degrees
/// stays. From a longer one whole turns are taken away and the short way round is used,
/// so 170 to -170 is 20 degrees over the date line. A step of whole turns only, such as
/// -180 to 180, is one turn: it goes around the whole Earth.
pub(super) fn longitude_step(from: f64, to: f64) -> f64 {
    let step = to - from;
    if step.abs() <= 180.0 {
        return step;
    }
    let rest = step % 360.0;
    if rest == 0.0 {
        360f64.copysign(step)
    } else if rest.abs() > 180.0 {
        rest - 360f64.copysign(rest)
    } else {
        rest
    }
}

/// The places of a ring without the last one where it repeats the first.
pub(super) fn open_ring(ring: &[[f64; 2]]) -> &[[f64; 2]] {
    match ring {
        [first, .., last] if first == last => &ring[..ring.len() - 1],
        _ => ring,
    }
}

/// Each side of a ring: where it starts, its step in longitude and latitude, and the
/// number of its pieces. A piece is at most `piece_m` long and at most one degree of
/// longitude wide. The length is bounded from above with the latitude of the side that
/// is nearest to the equator.
fn sides(ring: &[[f64; 2]], piece_m: f64) -> impl Iterator<Item = ([f64; 2], [f64; 2], usize)> {
    let ring = open_ring(ring);
    (0..ring.len()).map(move |i| {
        let from = ring[i];
        let to = ring[(i + 1) % ring.len()];
        let step = [longitude_step(from[0], to[0]), to[1] - from[1]];
        let nearest = if from[1] * to[1] <= 0.0 {
            0.0
        } else {
            from[1].abs().min(to[1].abs())
        };
        let length = (step[1] * DEGREE_OF_LATITUDE_M)
            .hypot(step[0] * DEGREE_OF_LONGITUDE_M * nearest.to_radians().cos());
        let n = count(length / piece_m).max(count(step[0].abs() / BORDER_PIECE_DEG));
        (from, step, n)
    })
}

/// The border of a polygon through the places of `ring`, closed: the last point is
/// followed by the first one and is not repeated.
///
/// The caller keeps the size of the result within its limit with [`pieces`].
/// `piece_m` must be above 0.
pub(crate) fn border(ring: &[[f64; 2]], piece_m: f64) -> Vec<[f64; 3]> {
    let mut points = Vec::new();
    for (from, step, n) in sides(ring, piece_m) {
        points.extend((0..n).map(|i| {
            let t = i as f64 / n as f64;
            on_ellipsoid([from[0] + step[0] * t, from[1] + step[1] * t])
        }));
    }
    points
}

#[cfg(test)]
thread_local! {
    /// How often [`line()`] ran in this thread: its points must not be made to be thrown
    /// away.
    pub(crate) static LINES_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The line through `points` with pieces of at most `piece_m`. The result has more than
/// one part when two places that follow each other lie opposite each other.
///
/// The caller keeps the size of the result within its limit with [`pieces`], which
/// counts it without making it. `piece_m` must be above 0.
pub(crate) fn line(points: &[[f64; 2]], piece_m: f64) -> Vec<Vec<[f64; 3]>> {
    #[cfg(test)]
    LINES_HERE.set(LINES_HERE.get() + 1);
    let Some(&first) = points.first() else {
        return Vec::new();
    };
    let mut parts = Vec::new();
    let mut part = vec![on_ellipsoid(first)];
    for pair in points.windows(2) {
        if let Some(arc) = Arc::new(pair[0], pair[1]) {
            let n = arc.pieces(piece_m);
            part.extend((1..n).map(|i| arc.at(i as f64 / n as f64)));
        } else {
            parts.push(std::mem::take(&mut part));
        }
        part.push(on_ellipsoid(pair[1]));
    }
    parts.push(part);
    parts
}

/// How many points [`line()`] or [`border`] makes of `points`, without making them.
///
/// The number grows with the length, so a caller with a limit makes `piece_m` larger
/// until the number fits. There is a floor that no `piece_m` goes under: each pair of
/// places gives 1 point in a line, and in a border 1 point for each degree of longitude
/// between them, so up to 360. A caller with a limit must also handle that case.
pub(crate) fn pieces(points: &[[f64; 2]], rule: Rule, piece_m: f64) -> usize {
    match rule {
        Rule::Line if points.is_empty() => 0,
        Rule::Line => points.windows(2).fold(1, |sum: usize, pair| {
            let n = Arc::new(pair[0], pair[1]).map_or(1, |arc| arc.pieces(piece_m));
            sum.saturating_add(n)
        }),
        Rule::Border => sides(points, piece_m).fold(0, |sum, (_, _, n)| sum.saturating_add(n)),
    }
}

/// The parts of a line or of a ring that the eye sees, in the points of the plane of
/// `projection` (x to the right, y up, from the middle of the view). `closed` joins the
/// last point to the first one.
///
/// A part ends on the horizon where the line goes behind the Earth. A point nearer than
/// `step_pt` points to the last one that is kept is left out; the last one of a part
/// stays. Each part is cut at the view and [`VIEW_MARGIN_PT`] around it.
pub(crate) fn visible(
    projection: &Projection,
    points: &[[f64; 3]],
    closed: bool,
    step_pt: f64,
) -> Vec<Vec<[f64; 2]>> {
    let half = projection.rect().size() / 2.0 + Vec2::splat(VIEW_MARGIN_PT as f32);
    let half = [f64::from(half.x), f64::from(half.y)];
    let mut out = Vec::new();
    for part in in_front(projection, points, closed) {
        cut(&thinned(&part, step_pt), half, &mut out);
    }
    out
}

/// The parts of a line in front of the horizon, in the plane.
fn in_front(projection: &Projection, points: &[[f64; 3]], closed: bool) -> Vec<Vec<[f64; 2]>> {
    let n = points.len();
    if n == 0 {
        return Vec::new();
    }
    // A ring starts at a hidden point, so that no part is split at its start.
    let start = if closed {
        points
            .iter()
            .position(|&p| projection.horizon(p) <= 0.0)
            .unwrap_or(0)
    } else {
        0
    };
    let steps = if closed { n + 1 } else { n };
    let mut parts = Vec::new();
    let mut part: Vec<[f64; 2]> = Vec::new();
    let mut before: Option<([f64; 3], f64)> = None;
    for p in (0..steps).map(|i| points[(start + i) % n]) {
        let height = projection.horizon(p);
        // The point where the side from the point before crosses the horizon.
        if let Some((q, h)) = before
            && (h > 0.0) != (height > 0.0)
        {
            let t = h / (h - height);
            part.extend(projection.plane(std::array::from_fn(|i| q[i] + (p[i] - q[i]) * t)));
        }
        if height > 0.0 {
            part.extend(projection.plane(p));
        } else if !part.is_empty() {
            parts.push(std::mem::take(&mut part));
        }
        before = Some((p, height));
    }
    if !part.is_empty() {
        parts.push(part);
    }
    parts
}

/// The part without the points that are nearer than `step_pt` to the last one kept.
/// The last point stays.
pub(super) fn thinned(part: &[[f64; 2]], step_pt: f64) -> Vec<[f64; 2]> {
    let mut kept: Vec<[f64; 2]> = Vec::new();
    for &p in part {
        if kept
            .last()
            .is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) >= step_pt)
        {
            kept.push(p);
        }
    }
    if let (Some(&last), Some(&end)) = (part.last(), kept.last())
        && last != end
    {
        kept.push(last);
    }
    kept
}

/// Adds to `out` the pieces of `part` inside the rectangle of `half` width and height
/// to each side of the middle.
fn cut(part: &[[f64; 2]], half: [f64; 2], out: &mut Vec<Vec<[f64; 2]>>) {
    let mut piece: Vec<[f64; 2]> = Vec::new();
    for pair in part.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        // The share of the side that lies inside.
        let (mut first, mut last) = (0.0f64, 1.0f64);
        for axis in 0..2 {
            let step = b[axis] - a[axis];
            if step == 0.0 {
                if a[axis].abs() > half[axis] {
                    last = -1.0;
                }
                continue;
            }
            let t = [
                (-half[axis] - a[axis]) / step,
                (half[axis] - a[axis]) / step,
            ];
            first = first.max(t[0].min(t[1]));
            last = last.min(t[0].max(t[1]));
        }
        if first <= last {
            let at = |t: f64| {
                std::array::from_fn(|i| (a[i] + (b[i] - a[i]) * t).clamp(-half[i], half[i]))
            };
            if piece.is_empty() {
                piece.push(at(first));
            }
            piece.push(at(last));
        }
        if (first > last || last < 1.0) && !piece.is_empty() {
            out.push(std::mem::take(&mut piece));
        }
    }
    if !piece.is_empty() {
        out.push(piece);
    }
}

#[cfg(test)]
mod tests;
