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

use super::path::{border, longitude_step, open_ring};

/// The most work of one sweep, counted as one for each edge in each band of heights
/// (start value, `untested`). A simple area needs a small part of it. A border that
/// crosses itself very often can need more; its area is then not filled.
const SWEEP_WORK_MAX: usize = 2_000_000;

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
/// Empty when the work goes over [`SWEEP_WORK_MAX`].
fn sweep(rings: &[Vec<[f64; 2]>]) -> Vec<Slab> {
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
            work += active.len() + 1;
            if work > SWEEP_WORK_MAX {
                return Vec::new();
            }
            let mut order = active.clone();
            sort_by_x(&mut order, &edges, [low, top]);
            let high = next_crossing(&edges, &order, low, top);
            let middle = (low + high) / 2.0;
            sort_by_x(&mut order, &edges, [middle, top]);
            let now: BTreeSet<(usize, usize)> =
                order.chunks_exact(2).map(|p| (p[0], p[1])).collect();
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
    slabs
}

#[cfg(test)]
mod tests;
