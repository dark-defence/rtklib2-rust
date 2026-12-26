//! The difference of two solution files at the moments that both have: first minus
//! second, as east, north and up at the place of the second, over time, with its numbers.
//! No value is made up between two epochs. It has no drawing code.

use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};
use rtklib2_core::time::Time;

use super::origin::{Input, NoUp, positions};
use crate::compare::{self, Summary};
use crate::job::Progress;
use crate::solution_file::{Heights, Places};
use crate::track::Gaps;

#[cfg(test)]
mod tests;

/// The pairs after which the work looks whether it shall stop.
const CANCEL_STEP: usize = 4_096;

/// The longest time between the two epochs of a pair (s).
pub(crate) const LONGEST_APART_S: f64 = 0.5;

/// The difference of two files. The first and the last time of each file are in
/// [`Differences::spans`].
pub(crate) struct Differences {
    /// Midnight (GPS time) of the day of the first epoch of the first file.
    pub(crate) midnight: Time,
    /// The time of the first file's epoch of each pair, in s from `midnight`.
    pub(crate) times: Vec<f64>,
    /// East, north and up of each pair (m); Up is NaN when there is none.
    pub(crate) values: [Vec<f64>; 3],
    /// The pairs to which no line leads from the pair before, in rising order.
    pub(crate) gaps: Vec<usize>,
    /// The epochs of the file that has fewer.
    pub(crate) fewer: usize,
    /// The largest time between the two epochs of a pair (s).
    pub(crate) largest_apart_s: f64,
    /// Both files hold vectors from a base station that they do not name.
    pub(crate) vectors: bool,
    /// The file whose heights are above the geoid while those of the other are not:
    /// [`NoUp::File`] is the first one, [`NoUp::Reference`] the second.
    pub(crate) no_up: Option<NoUp>,
    pub(crate) spans: [[Time; 2]; 2],
    /// `None` for no pair.
    pub(crate) summary: Option<Summary>,
}

/// The heights of a file whose places are on Earth.
fn heights(places: &Places) -> Option<Heights> {
    match places {
        Places::Earth { heights, .. } => Some(*heights),
        Places::FromBase(_) => None,
    }
}

/// The file that keeps Up out of a comparison of two files on Earth with these heights:
/// the one whose heights are above the geoid while those of the other are not.
/// [`NoUp::File`] is the first one, [`NoUp::Reference`] the second.
pub(crate) fn no_up(first: Option<Heights>, second: Option<Heights>) -> Option<NoUp> {
    match (first, second) {
        (Some(Heights::Geoid), Some(Heights::Ellipsoid)) => Some(NoUp::File),
        (Some(Heights::Ellipsoid), Some(Heights::Geoid)) => Some(NoUp::Reference),
        _ => None,
    }
}

/// Whether Up of two places with these heights counts: each source says what its
/// heights are from, and they are of one kind.
pub(crate) fn up_counts(first: Option<Heights>, second: Option<Heights>) -> bool {
    first.is_some() && second.is_some() && no_up(first, second).is_none()
}

/// `first` minus `second`; `None` when one file has places on Earth and the other one
/// vectors from a base station: they have no common place. It is not complete when
/// `progress` says to stop.
pub(crate) fn difference(
    first: &Input,
    second: &Input,
    progress: &Progress,
) -> Option<Differences> {
    let (of_first, of_second) = (heights(&first.places), heights(&second.places));
    if of_first.is_some() != of_second.is_some() {
        return None;
    }
    let no_up = no_up(of_first, of_second);
    let vectors = of_first.is_none();
    let a: Vec<(Time, [f64; 3])> = positions(&first.places).collect();
    let b: Vec<(Time, [f64; 3])> = positions(&second.places).collect();
    let (&(start, _), &(end, _)) = (a.first()?, a.last()?);
    let spans = [[start, end], [b.first()?.0, b.last()?.0]];
    let midnight = super::midnight(start);
    let times_of =
        |points: &[(Time, [f64; 3])]| points.iter().map(|p| p.0 - midnight).collect::<Vec<f64>>();
    let (a_times, b_times) = (times_of(&a), times_of(&b));
    let pairs = compare::pairs(&a_times, &b_times, LONGEST_APART_S);
    let mut times = Vec::with_capacity(pairs.len());
    let mut offsets = Vec::with_capacity(pairs.len());
    let mut gaps = Vec::new();
    let mut rule = Gaps::default();
    let mut largest_apart_s: f64 = 0.0;
    for (place, &(i, j)) in pairs.iter().enumerate() {
        if place % CANCEL_STEP == 0 && progress.is_cancelled() {
            break;
        }
        let ((time, at), (other, origin)) = (a[i], b[j]);
        let mut offset = if vectors {
            std::array::from_fn(|axis| at[axis] - origin[axis])
        } else {
            let frame = ecef_to_geodetic(&EcefPosition::from_raw(origin));
            compare::enu_offset(&at, &origin, &frame)
        };
        if no_up.is_some() {
            offset[2] = f64::NAN;
        }
        if !rule.follows(Some(time)) && place > 0 {
            gaps.push(place);
        }
        largest_apart_s = largest_apart_s.max((time - other).abs());
        times.push(a_times[i]);
        offsets.push(offset);
    }
    Some(Differences {
        midnight,
        times,
        values: std::array::from_fn(|axis| offsets.iter().map(|o| o[axis]).collect()),
        gaps,
        fewer: a.len().min(b.len()),
        largest_apart_s,
        vectors,
        no_up,
        spans,
        summary: compare::summary(&offsets),
    })
}
