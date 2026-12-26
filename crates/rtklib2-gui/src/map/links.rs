//! The lines from the reference of the comparison to each other track for every whole
//! multiple of N seconds of GPS time, each between the two positions that a row of the
//! card would compare then. A track with fewer positions than multiples of N so has its
//! lines at the times of its own positions. N follows the zoom. The pairs are kept for
//! each track until its multiples of N or those of the reference change.

use std::collections::BTreeMap;

use eframe::egui;
use rtklib2_core::time::Time;

use crate::cursor::{self, Epochs, same_time_s};
use crate::map::moves::seen_at;
use crate::map::projection::Projection;
use crate::track::Points;

/// The values of N (s), from 1 s to 24 h.
const STEPS_S: [f64; 17] = [
    1.0, 2.0, 5.0, 10.0, 20.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1_200.0, 1_800.0, 3_600.0, 7_200.0,
    21_600.0, 43_200.0, 86_400.0,
];

/// The most moments of one track, and the most lines of all tracks together (start
/// values, `untested`).
const MOMENTS_MOST: i64 = 500;
const LINES_MOST: usize = 5_000;

/// N is large enough for the reference to move this far on the screen between two
/// moments, at the median (points, start value, `untested`).
const MOVE_LEAST_POINTS: f64 = 12.0;

/// The width of a line and of the rim on each side of it (points, start values,
/// `untested`).
const WIDTH: f32 = 1.0;
const RIM: f32 = 0.5;

/// A line longer than this part of the smaller side of the map is left out: a track far
/// from the reference would give a fan over the whole map.
const LONGEST_PART: f32 = 0.5;

/// A track of the lines.
#[derive(Clone, Copy)]
pub(crate) struct Layer<'a> {
    /// The number of the track: another one for a new track of the same origin.
    pub(crate) id: u64,
    pub(crate) points: &'a Points,
}

/// The ground points of the reference and of a track at one moment (ECEF, m).
type Ends = [[f64; 3]; 2];

/// What the pairs of one track were made for: N, the most moments, the number of the
/// reference, and the first and the last multiple of N of the reference and of the track.
#[derive(Clone, Copy, PartialEq)]
struct Key {
    every_s: f64,
    most: i64,
    reference: u64,
    multiples: [Option<[i64; 2]>; 2],
}

/// The kept results.
#[derive(Default)]
pub(crate) struct Links {
    /// The number of the reference of `moves`.
    reference: u64,
    /// The median way of the reference between two moments (m), by N in seconds, with
    /// the multiples that it was found for.
    moves: BTreeMap<u64, ([i64; 2], f64)>,
    /// The pairs of each track, by its number.
    pairs: BTreeMap<u64, (Key, Vec<Ends>)>,
    /// How often the pairs of a track were made.
    #[cfg(test)]
    made: usize,
}

/// The time from which the multiples of N count.
fn zero() -> Option<Time> {
    Time::from_gps_week(0, 0.0).ok()
}

/// The first and the last multiple of `every_s` in `span`, at most `most` of them: the
/// newest ones.
fn multiples(span: [Time; 2], every_s: f64, most: i64) -> Option<[i64; 2]> {
    let zero = zero()?;
    let [from, to] = span.map(|time| time - zero);
    let first = ((from - same_time_s()) / every_s).ceil() as i64;
    let last = ((to + same_time_s()) / every_s).floor() as i64;
    Some([first.max(last - most + 1), last])
}

/// The ground point of `reference` at the moment `time`.
fn ground_at(reference: &Points, time: Time) -> Option<[f64; 3]> {
    let index = cursor::moment(&[reference], time)?.epochs[0]?;
    Some(reference.get(index)?.ground())
}

/// The median way (m) between the places of `reference` at two multiples of `every_s`
/// that follow each other; 0 for none.
fn median_way(reference: &Points, every_s: f64, [first, last]: [i64; 2]) -> f64 {
    let Some(zero) = zero() else {
        return 0.0;
    };
    let mut before = None;
    let mut ways = Vec::new();
    for k in first..=last {
        let place = ground_at(reference, zero + k as f64 * every_s);
        if let Some((a, b)) = before.zip(place) {
            let [x, y, z] = std::array::from_fn(|i| {
                let [a, b]: [[f64; 3]; 2] = [a, b];
                b[i] - a[i]
            });
            ways.push(f64::hypot(x.hypot(y), z));
        }
        before = place;
    }
    if ways.is_empty() {
        return 0.0;
    }
    let middle = ways.len() / 2;
    *ways.select_nth_unstable_by(middle, f64::total_cmp).1
}

/// The most moments of each of `others` tracks.
fn most_moments(others: usize) -> i64 {
    MOMENTS_MOST.min((LINES_MOST / others.max(1)) as i64).max(1)
}

impl Links {
    /// N for a map with `metres_per_point` at the reference and `others` tracks beside
    /// it: the first value that is at least the usual step of the reference, gives no
    /// more moments than are drawn, and moves the reference [`MOVE_LEAST_POINTS`] or
    /// more. When none moves it so far, the first with few enough moments. `None` for a
    /// reference with no usual step.
    pub(crate) fn every_s(
        &mut self,
        reference: Layer<'_>,
        others: usize,
        metres_per_point: f64,
    ) -> Option<f64> {
        let points = reference.points;
        let (span, step) = (points.span()?, points.step_s()?);
        if self.reference != reference.id {
            self.reference = reference.id;
            self.moves.clear();
        }
        let most = most_moments(others);
        let mut fits = None;
        for every_s in STEPS_S {
            if every_s < step - same_time_s() {
                continue;
            }
            let [first, last] = multiples(span, every_s, i64::MAX / 2)?;
            if last - first + 1 > most {
                continue;
            }
            fits = fits.or(Some(every_s));
            let range = [first, last];
            let way = match self.moves.get(&(every_s as u64)) {
                Some(&(of, way)) if of == range => way,
                _ => {
                    let way = median_way(points, every_s, range);
                    self.moves.insert(every_s as u64, (range, way));
                    way
                }
            };
            if way >= MOVE_LEAST_POINTS * metres_per_point {
                return Some(every_s);
            }
        }
        fits.or(Some(STEPS_S[STEPS_S.len() - 1]))
    }

    /// The ends of the lines every `every_s` from `reference` to each of `others`,
    /// [`LINES_MOST`] at most.
    pub(crate) fn lines(
        &mut self,
        reference: Layer<'_>,
        others: &[Layer<'_>],
        every_s: f64,
    ) -> Vec<Ends> {
        let most = most_moments(others.len());
        let of = |layer: &Layer<'_>| {
            let span = layer.points.span();
            span.and_then(|span| multiples(span, every_s, most))
        };
        let of_reference = of(&reference);
        self.pairs
            .retain(|&id, _| others.iter().any(|other| other.id == id));
        let mut out = Vec::new();
        for other in others {
            let key = Key {
                every_s,
                most,
                reference: reference.id,
                multiples: [of_reference, of(other)],
            };
            let kept = self.pairs.remove(&other.id);
            let kept = kept.filter(|(of, _)| *of == key).unwrap_or_else(|| {
                #[cfg(test)]
                {
                    self.made += 1;
                }
                let found = pairs(reference.points, other.points, every_s, of_reference);
                (key, found)
            });
            let room = LINES_MOST.saturating_sub(out.len());
            out.extend(kept.1.iter().take(room));
            self.pairs.insert(other.id, kept);
        }
        out
    }
}

/// The pairs of `other` with `reference` for the multiples `of_reference` of `every_s`.
fn pairs(
    reference: &Points,
    other: &Points,
    every_s: f64,
    of_reference: Option<[i64; 2]>,
) -> Vec<Ends> {
    let mut out = Vec::new();
    let (Some(zero), Some([first, last])) = (zero(), of_reference) else {
        return out;
    };
    let layers: [&dyn Epochs; 2] = [reference, other];
    let mut before = None;
    for k in first..=last {
        let marks = cursor::marks(&layers, zero + k as f64 * every_s);
        let [Some(a), Some(b)] = [0, 1].map(|i| marks.get(i).copied().flatten()) else {
            continue;
        };
        let Some(found) = cursor::pair(layers, [a, b]) else {
            continue;
        };
        // A held mark gives the pair of the moment before again.
        if before == Some(found) {
            continue;
        }
        before = Some(found);
        let ends = reference.get(found[0]).zip(other.get(found[1]));
        out.extend(ends.map(|(a, b)| [a.ground(), b.ground()]));
    }
    out
}

/// The lines of `ends` as the map shows them: a line with a rim, and none that is longer
/// than [`LONGEST_PART`] of the smaller side of the map or has an end that is not seen.
pub(crate) fn shapes(
    projection: &Projection,
    ends: &[Ends],
    colour: egui::Color32,
    rim: egui::Color32,
) -> Vec<egui::Shape> {
    let size = projection.rect().size();
    let longest = LONGEST_PART * size.x.min(size.y);
    let seen: Vec<[egui::Pos2; 2]> = ends
        .iter()
        .filter_map(|&[from, to]| Some([seen_at(projection, from)?, seen_at(projection, to)?]))
        .filter(|[from, to]| from.distance(*to) <= longest)
        .collect();
    let rim = egui::Stroke::new(WIDTH + 2.0 * RIM, rim);
    let over = egui::Stroke::new(WIDTH, colour);
    let line = |stroke| move |&ends| egui::Shape::line_segment(ends, stroke);
    seen.iter()
        .map(line(rim))
        .chain(seen.iter().map(line(over)))
        .collect()
}

#[cfg(test)]
mod tests;
