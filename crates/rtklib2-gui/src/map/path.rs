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
//! All coordinates must be finite, a longitude in -180 to 180 and a latitude in -90 to
//! 90.

use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};

use super::projection::{from_unit, unit_space};

/// Longest piece of a line or of a border (m, start value, `untested`). Straight pieces
/// of this length miss a line by at most 0.02 m and a parallel at 60 degrees by at
/// most 0.03 m.
pub(crate) const PIECE_M: f64 = 1_000.0;

/// Two ends of a line are opposite each other when the sum of their vectors in the
/// space of the unit sphere is shorter than this.
const OPPOSITE: f64 = 1e-9;

/// Which rule joins two places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rule {
    /// The line of table 1.
    Line,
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

/// The line through `points` with pieces of at most `piece_m`. The result has more than
/// one part when two places that follow each other lie opposite each other.
///
/// The caller keeps the size of the result within its limit with [`pieces`], which
/// counts it without making it. `piece_m` must be above 0.
pub(crate) fn line(points: &[[f64; 2]], piece_m: f64) -> Vec<Vec<[f64; 3]>> {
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

/// How many points [`line`] makes of `points`, without making them.
///
/// The number grows with the length of the line, so a caller with a limit makes
/// `piece_m` larger until the number fits. Each pair of places still gives 1 point.
pub(crate) fn pieces(points: &[[f64; 2]], rule: Rule, piece_m: f64) -> usize {
    match rule {
        Rule::Line if points.is_empty() => 0,
        Rule::Line => points.windows(2).fold(1, |sum: usize, pair| {
            let n = Arc::new(pair[0], pair[1]).map_or(1, |arc| arc.pieces(piece_m));
            sum.saturating_add(n)
        }),
    }
}

#[cfg(test)]
mod tests;
