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

use super::path::{border, longitude_step, open_ring};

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

#[cfg(test)]
mod tests;
