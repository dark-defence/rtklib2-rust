//! The fill of areas of the globe: an area with holes, given in degrees of longitude
//! and latitude, as trapezoids in the plane of a view (x to the right, y up, from the
//! middle of the view).
//!
//! The fill is made anew for each view. The borders go to the screen and are swept from
//! bottom to top with the even-odd rule, so no triangles lie on the ground, and poles,
//! the date line and thin areas are no special cases. A place is inside when a way to
//! it from outside crosses the borders an odd number of times: a hole is empty, and a
//! border that crosses itself has empty parts.
//!
//! Not exact: a border lies within the thinning step of its true line, and where it
//! meets the horizon it is off by up to one piece.
//!
//! Known limit: a border that ends 360 degrees from its start on the same parallel,
//! such as one from -180 to 180 around a pole, is read in the plane of longitude and
//! latitude, as KML does for borders. Its line is drawn and the cap inside it is not
//! filled. The same cap from -180 to 170 is filled. No rule can tell the first one from
//! a true flat area.
//!
//! All coordinates must be finite, a longitude in -360 to 360 and a latitude in -90 to
//! 90. A caller keeps the number of points of an area within its limit with
//! [`pieces`](super::path::pieces).

use std::collections::{BTreeMap, BTreeSet};

use super::path::{border, longitude_step, open_ring, thinned};
use super::projection::Projection;

/// The most work that the areas of one drawing may cost together, counted as for
/// [`SWEEP_WORK_MAX`] (start value, `untested`).
const DRAWING_WORK_MAX: usize = 8_000_000;

/// The most work of one sweep, counted as one for each edge in each band of heights
/// (start value, `untested`). A simple area needs a small part of it. A border that
/// crosses itself very often can need more; its area is then not filled.
const SWEEP_WORK_MAX: usize = 2_000_000;

/// The step of screen angle along the edge of the globe between two hidden points of a
/// border (rad).
const EDGE_STEP_RAD: f64 = std::f64::consts::PI / 180.0;

/// The most points that the fills of one drawing add along the edge of the globe
/// together (start value, `untested`). A border that goes to and fro right behind the
/// Earth can ask for more; its area is then not filled.
const EDGE_STEPS_MAX: usize = 100_000;

/// The points of the ring of the edge of the globe.
const EDGE_RING_POINTS: usize = 360;

/// What the rings are cut at: the view, this many points larger to each side.
const VIEW_MARGIN_PT: f64 = 2.0;

/// Heights and places nearer than this count as equal in the sweep (points).
const SWEEP_SLACK_PT: f64 = 1e-9;

/// A trapezoid with two level sides, in the plane of the view. The first number of each
/// pair belongs to the lower side and the second one to the upper side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Slab {
    pub(crate) y: [f64; 2],
    pub(crate) left: [f64; 2],
    pub(crate) right: [f64; 2],
}

/// What the areas of one drawing may still cost together, so that a file with many
/// tangled areas does not stop the window.
#[derive(Debug)]
pub(crate) struct Budget {
    work: usize,
    edge_steps: usize,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            work: DRAWING_WORK_MAX,
            edge_steps: EDGE_STEPS_MAX,
        }
    }
}

/// An area with holes.
pub(crate) struct Area {
    /// The borders on the ground (ECEF, m), outer one first.
    borders: Vec<Vec<[f64; 3]>>,
    /// The same borders as closed rings in the plane of longitude and latitude
    /// (degrees), without jumps of 360 degrees.
    rings: Vec<Vec<[f64; 2]>>,
}

impl Area {
    /// The area inside `outer` and outside `holes`, with borders of pieces of at most
    /// `piece_m`, which must be above 0. A border needs no repeated closing point.
    pub(crate) fn new(outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>], piece_m: f64) -> Area {
        let given = || std::iter::once(outer).chain(holes.iter().map(Vec::as_slice));
        Area {
            borders: given().map(|ring| border(ring, piece_m)).collect(),
            rings: given().map(plane_ring).collect(),
        }
    }

    /// The borders on the ground (ECEF, m), outer one first, each without a repeat
    /// of its first point.
    pub(crate) fn borders(&self) -> &[Vec<[f64; 3]>] {
        &self.borders
    }

    /// Whether the place `[longitude, latitude]` (degrees) lies in the area.
    pub(crate) fn contains(&self, at: [f64; 2]) -> bool {
        let [lon, lat] = at;
        let mut inside = false;
        for ring in &self.rings {
            for side in ring.windows(2) {
                let ([x1, y1], [x2, y2]) = (side[0], side[1]);
                if (y1 <= lat) == (y2 <= lat) {
                    continue;
                }
                let x = x1 + (lat - y1) * (x2 - x1) / (y2 - y1);
                // The copies of the place, 360 degrees apart, that lie west of the
                // crossing: their number counts, up to one that is the same for each
                // side and drops out of the sum, as a ring is crossed an even number
                // of times.
                inside ^= ((x - lon) / 360.0).ceil().rem_euclid(2.0) == 1.0;
            }
        }
        inside
    }
}

/// A border as a closed ring in the plane of longitude and latitude, with the steps of
/// [`longitude_step`]. A ring that goes around a pole, so that its steps do not sum to
/// 0, is closed through the pole of the side where its mean latitude lies.
fn plane_ring(ring: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let ring = open_ring(ring);
    let Some(&first) = ring.first() else {
        return Vec::new();
    };
    let mut out = vec![first];
    let mut lon = first[0];
    for i in 1..=ring.len() {
        let to = ring[i % ring.len()];
        lon += longitude_step(ring[i - 1][0], to[0]);
        out.push([lon, to[1]]);
    }
    if (lon - first[0]).abs() > 180.0 {
        let pole = if ring.iter().map(|p| p[1]).sum::<f64>() < 0.0 {
            -90.0
        } else {
            90.0
        };
        out.extend([[lon, pole], [first[0], pole], first]);
    } else if let Some(last) = out.last_mut() {
        *last = first;
    }
    out
}

/// A side of a ring that is not level, its lower end first.
type Edge = [[f64; 2]; 2];

/// The `x` of an edge at the height `y`.
fn x_at([low, high]: &Edge, y: f64) -> f64 {
    low[0] + (high[0] - low[0]) * ((y - low[1]) / (high[1] - low[1]))
}

/// The height up to which the edges of `order`, sorted at `low`, keep that order: the
/// first crossing of two neighbours, or `top`.
fn next_crossing(edges: &[Edge], order: &[usize], low: f64, top: f64) -> f64 {
    let mut height = top;
    for pair in order.windows(2) {
        let (a, b) = (&edges[pair[0]], &edges[pair[1]]);
        let after = x_at(a, top) - x_at(b, top);
        if after > SWEEP_SLACK_PT {
            let before = x_at(b, low) - x_at(a, low);
            let y = low + (top - low) * before / (before + after);
            if y > low + SWEEP_SLACK_PT {
                height = height.min(y);
            }
        }
    }
    height
}

/// Sorts `order` by the `x` of the edges at the first height, and equal ones by the `x`
/// at the second.
fn sort_by_x(order: &mut [usize], edges: &[Edge], heights: [f64; 2]) {
    let mut keys: Vec<([f64; 2], usize)> = order
        .iter()
        .map(|&i| (heights.map(|y| x_at(&edges[i], y)), i))
        .collect();
    keys.sort_by(|(a, _), (b, _)| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    for (place, (_, i)) in order.iter_mut().zip(keys) {
        *place = i;
    }
}

/// The trapezoids of the inside of `rings` by the even-odd rule, from bottom to top.
/// Neighbouring bands of heights are joined as long as the same two edges bound them.
/// `None` when the work goes over [`SWEEP_WORK_MAX`] or over what `budget` has left.
fn sweep(rings: &[Vec<[f64; 2]>], budget: &mut Budget) -> Option<Vec<Slab>> {
    let mut edges: Vec<Edge> = Vec::new();
    for ring in rings {
        for (i, &b) in ring.iter().enumerate() {
            let a = ring[(i + ring.len() - 1) % ring.len()];
            if a[1] != b[1] {
                edges.push(if a[1] < b[1] { [a, b] } else { [b, a] });
            }
        }
    }
    edges.sort_by(|a, b| a[0][1].total_cmp(&b[0][1]));
    let mut heights: Vec<f64> = edges.iter().flat_map(|e| [e[0][1], e[1][1]]).collect();
    heights.sort_by(f64::total_cmp);
    heights.dedup();

    let slab = |(a, b): (usize, usize), from: f64, to: f64| Slab {
        y: [from, to],
        left: [x_at(&edges[a], from), x_at(&edges[a], to)],
        right: [x_at(&edges[b], from), x_at(&edges[b], to)],
    };
    let mut slabs = Vec::new();
    // The pairs of edges that bound the inside, with the height where each began.
    let mut open: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0;
    let mut work = 0;
    for band in heights.windows(2) {
        let (mut low, top) = (band[0], band[1]);
        active.retain(|&i| edges[i][1][1] > low);
        while next < edges.len() && edges[next][0][1] <= low {
            active.push(next);
            next += 1;
        }
        while low < top {
            let cost = active.len() + 1;
            work += cost;
            let Some(left) = budget.work.checked_sub(cost) else {
                budget.work = 0;
                return None;
            };
            budget.work = left;
            if work > SWEEP_WORK_MAX {
                return None;
            }
            let mut order = active.clone();
            sort_by_x(&mut order, &edges, [low, top]);
            let high = next_crossing(&edges, &order, low, top);
            let middle = (low + high) / 2.0;
            sort_by_x(&mut order, &edges, [middle, top]);
            let (pairs, _) = order.as_chunks::<2>();
            let now: BTreeSet<(usize, usize)> = pairs.iter().map(|&[a, b]| (a, b)).collect();
            open.retain(|&pair, &mut from| {
                let stays = now.contains(&pair);
                if !stays {
                    slabs.push(slab(pair, from, low));
                }
                stays
            });
            for &pair in &now {
                open.entry(pair).or_insert(low);
            }
            low = high;
        }
    }
    let top = heights.last().copied().unwrap_or_default();
    slabs.extend(open.into_iter().map(|(pair, from)| slab(pair, from, top)));
    Some(slabs)
}

/// The trapezoids that fill `area` in the view of `projection`, in the points of its
/// plane. Borders are thinned to points that are `step_pt` apart. Empty when the area
/// does not show. `None` when its borders cross too often or go too far behind the
/// Earth, or when `budget` is used up.
pub(crate) fn fill(
    projection: &Projection,
    area: &Area,
    step_pt: f64,
    budget: &mut Budget,
) -> Option<Vec<Slab>> {
    if budget.work == 0 {
        return None;
    }
    let rings = screen_rings(projection, area, step_pt, &mut budget.edge_steps)?;
    sweep(&rings, budget)
}

/// The rings in the plane of the view whose inside by the even-odd rule is the part of
/// the area that shows. `None` when `steps_left` is too small for them.
fn screen_rings(
    projection: &Projection,
    area: &Area,
    step_pt: f64,
    steps_left: &mut usize,
) -> Option<Vec<Vec<[f64; 2]>>> {
    let mut rings = area
        .borders
        .iter()
        .map(|border| on_screen(projection, border, steps_left))
        .collect::<Option<Vec<_>>>()?;
    // When the area holds the place behind the Earth, it lies all around the globe: the
    // edge of the globe is one more border of what shows of it.
    let behind = projection.behind();
    let behind = [behind.longitude_rad(), behind.latitude_rad()].map(f64::to_degrees);
    if area.contains(behind) {
        let edge = projection.edge_of_globe(EDGE_RING_POINTS);
        rings.push(
            edge.into_iter()
                .filter_map(|p| projection.plane(p))
                .collect(),
        );
    }
    let half = projection.rect().size() / 2.0;
    let half = [half.x, half.y].map(|h| f64::from(h) + VIEW_MARGIN_PT);
    let rings = rings
        .into_iter()
        .map(|ring| cut(thinned(&ring, step_pt), half))
        .filter(|ring| ring.len() >= 3)
        .collect();
    Some(rings)
}

/// A closed border in the plane of the view. A point that the Earth hides is pulled to
/// the edge of the globe. Between two such points the ring follows the edge the shorter
/// way round, in steps of [`EDGE_STEP_RAD`]. `None` when that takes more points than
/// `steps_left`.
fn on_screen(
    projection: &Projection,
    border: &[[f64; 3]],
    steps_left: &mut usize,
) -> Option<Vec<[f64; 2]>> {
    use std::f64::consts::{PI, TAU};
    let mut out = Vec::new();
    let mut hidden: Option<[f64; 2]> = None;
    for &p in border.iter().chain(border.first()) {
        if projection.horizon(p) > 0.0 {
            out.extend(projection.plane(p));
            hidden = None;
            continue;
        }
        let Some(q) = projection.plane(projection.at_edge(p)) else {
            continue;
        };
        if let Some(before) = hidden {
            let [from, to] = [before, q].map(|[x, y]| y.atan2(x));
            let turn = (to - from + PI).rem_euclid(TAU) - PI;
            let [r0, r1] = [before, q].map(|[x, y]| x.hypot(y));
            let steps = (turn.abs() / EDGE_STEP_RAD).ceil() as usize;
            let added = steps.saturating_sub(1);
            *steps_left = steps_left.checked_sub(added)?;
            out.extend((1..=added).map(|i| {
                let t = i as f64 / steps as f64;
                let (sin, cos) = (from + turn * t).sin_cos();
                let r = r0 + (r1 - r0) * t;
                [r * cos, r * sin]
            }));
        }
        out.push(q);
        hidden = Some(q);
    }
    Some(out)
}

/// The part of a closed ring inside the rectangle of `half` width and height to each
/// side of the middle, as one closed ring with the same inside there.
fn cut(mut ring: Vec<[f64; 2]>, half: [f64; 2]) -> Vec<[f64; 2]> {
    for (axis, side) in [(0, -1.0), (0, 1.0), (1, -1.0), (1, 1.0)] {
        // Above 0 inside of this side of the rectangle.
        let depth = |p: [f64; 2]| half[axis] - side * p[axis];
        let Some(&last) = ring.last() else {
            break;
        };
        let mut before = last;
        let mut kept = Vec::new();
        for &p in &ring {
            let (a, b) = (depth(before), depth(p));
            if (a >= 0.0) != (b >= 0.0) {
                let t = a / (a - b);
                kept.push(std::array::from_fn(|i| before[i] + (p[i] - before[i]) * t));
            }
            if b >= 0.0 {
                kept.push(p);
            }
            before = p;
        }
        ring = kept;
    }
    ring
}

#[cfg(test)]
mod tests;
