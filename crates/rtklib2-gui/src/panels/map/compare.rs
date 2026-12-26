//! The comparison of the shown tracks with one of them on the map: for each one, how
//! far it is from the reference at one moment. The distances are not errors: the
//! reference can be wrong too.
//!
//! The two positions of a row are of one moment that both tracks have. A held large
//! mark of a slow track is never compared with a position of another time.

use std::fmt;

use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};
use rtklib2_core::time::Time;

use super::Tracks;
use crate::compare::{self, Difference};
use crate::cursor::{self, Epochs, Held};
use crate::estimate::Estimate;
use crate::history::GeoPoint;
use crate::known_point::KnownPoint;
use crate::layers::Shown;
use crate::series::difference::up_counts;
use crate::solution_file::{Heights, grouped};
use crate::track::{SolutionKind, TrackOrigin, TrackPoint};

pub(super) mod card;
pub(super) mod draw;
#[cfg(test)]
mod tests;

/// Lengths below this have three decimals, longer ones below [`KM_FROM_M`] one (m).
const FINE_BELOW_M: f64 = 100.0;

/// From this length on a number is in whole kilometres (m).
const KM_FROM_M: f64 = 100_000.0;

const METRES_PER_KM: f64 = 1000.0;

/// What the card compares with, beside the tracks of the map.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Compared<'a> {
    /// The moment that the user looks at.
    pub(crate) at: Option<Time>,
    /// The end of the bar of a selected recording: the moment without one.
    pub(crate) end: Option<Time>,
    /// What the heights of each shown track are measured from; `None` when its source
    /// does not say.
    pub(crate) heights: &'a [Option<Heights>],
    /// The known point of the program.
    pub(crate) point: Option<&'a KnownPoint>,
}

/// The choice of the user for the comparison. It stays until the program ends.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Compare {
    /// The card is shown, with its lines and ellipses.
    pub(crate) on: bool,
    /// What the user chose to compare with. A track holds while it is shown, the known
    /// point while there is one.
    pub(crate) reference: Option<Chosen>,
    /// Which lines lead from the reference to the other tracks.
    pub(crate) lines: Lines,
    /// The estimates of the tracks are drawn.
    pub(crate) ellipses: bool,
}

/// The reference that the user chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chosen {
    Track(TrackOrigin),
    Point,
}

/// The reference of the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Referred {
    /// The place of a track among the shown ones.
    Track(usize),
    Point,
}

/// The lines from the reference to the other tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lines {
    Off,
    /// Those of the moment of the card.
    Moment,
    /// Those of the moment, and one at every N seconds.
    Every,
}

/// The card is off at the start; lines and ellipses are on (start values, `untested`).
impl Default for Compare {
    fn default() -> Compare {
        Compare {
            on: false,
            reference: None,
            lines: Lines::Moment,
            ellipses: true,
        }
    }
}

/// The distance columns of a row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Distance {
    /// The row of the reference.
    Reference,
    /// Track minus reference; `up` is `false` when the heights cannot be compared.
    Of { offset: Difference, up: bool },
    /// The track has no position at the moment.
    NoPosition,
    /// Both have a position, but no moment that both have.
    NoMoment,
    /// The reference has no position: there is nothing to measure from.
    Nothing,
}

/// One row of the card.
#[derive(Clone, Copy)]
pub(crate) struct Row {
    /// The place of the track among the shown ones.
    pub(crate) index: usize,
    pub(crate) distance: Distance,
    /// The type and the estimate of the position of the row, when it has one.
    pub(crate) kind: Option<SolutionKind>,
    pub(crate) estimate: Estimate,
    /// How long before the moment the positions of the row are (s), when the time
    /// stands and they are older.
    pub(crate) age_s: Option<f64>,
    /// The ground points of the reference and of the track that are compared.
    pub(crate) ends: Option<[[f64; 3]; 2]>,
}

/// It says nothing of `ends`: an end can be the known point.
impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Row")
            .field("index", &self.index)
            .field("distance", &self.distance)
            .field("kind", &self.kind)
            .field("estimate", &self.estimate)
            .field("age_s", &self.age_s)
            .finish_non_exhaustive()
    }
}

/// The card: its reference, and a row for each shown track.
#[derive(Clone, Debug)]
pub(crate) struct Table {
    pub(crate) reference: Referred,
    /// The reference has a position at the moment.
    pub(crate) found: bool,
    pub(crate) rows: Vec<Row>,
}

/// The reference of the card: the choice of the user while it is there (`point`: there
/// is a known point), else the first shown solution file, else the first shown track.
/// `None` without a shown track.
pub(crate) fn reference_of(
    shown: &[Shown<'_>],
    choice: Option<Chosen>,
    point: bool,
) -> Option<Referred> {
    let origins = || shown.iter().map(|one| one.track.origin());
    if shown.is_empty() {
        return None;
    }
    let chosen = match choice {
        Some(Chosen::Point) if point => return Some(Referred::Point),
        Some(Chosen::Track(choice)) => origins().position(|origin| origin == choice),
        _ => None,
    };
    let file = || origins().position(|origin| matches!(origin, TrackOrigin::File(_)));
    Some(Referred::Track(chosen.or_else(file).unwrap_or(0)))
}

/// The large marks of the shown tracks that the rows are measured at: those of the map,
/// and without a moment those at the end of a recording, else at the newest moment that
/// the tracks have in common.
fn marks_of(tracks: Tracks<'_>) -> Vec<Option<Held>> {
    if let Some(marks) = tracks.moment {
        return marks.to_vec();
    }
    let epochs = tracks.shown.iter();
    let layers: Vec<&dyn Epochs> = epochs.map(|one| one.track.epochs() as _).collect();
    let at = tracks.compared.end.or_else(|| cursor::newest(&layers));
    match at {
        Some(at) => cursor::marks(&layers, at),
        None => vec![None; layers.len()],
    }
}

/// The rows of the card, in the order of the tracks; `None` without a shown track.
pub(crate) fn table(tracks: Tracks<'_>, choice: Option<Chosen>) -> Option<Table> {
    let point = tracks.compared.point;
    let reference = reference_of(tracks.shown, choice, point.is_some())?;
    let marks = marks_of(tracks);
    let of_track = match reference {
        Referred::Track(at) => Some(at),
        Referred::Point => None,
    };
    let of_reference = of_track.and_then(|at| marks.get(at).copied().flatten());
    let rows = (0..tracks.shown.len()).map(|index| {
        let mark = marks.get(index).copied().flatten();
        let track = tracks.shown[index].track.epochs();
        let at = mark.and_then(|mark| track.get(mark.index));
        let mut row = Row {
            index,
            distance: Distance::Nothing,
            kind: at.map(TrackPoint::kind),
            estimate: at.map_or(Estimate::None, TrackPoint::estimate),
            age_s: None,
            ends: None,
        };
        if Some(index) == of_track {
            row.distance = Distance::Reference;
        } else if let Some((mark, place)) = mark.zip(at) {
            if let Some((of_track, of_reference)) = of_track.zip(of_reference) {
                measure(tracks, of_track, [of_reference, mark], &mut row);
            } else if let Some(point) = point.filter(|_| of_track.is_none()) {
                measure_to(tracks, point, place, mark, &mut row);
            }
        } else {
            row.distance = Distance::NoPosition;
        }
        row
    });
    Some(Table {
        reference,
        found: of_track.is_none() || of_reference.is_some(),
        rows: rows.collect(),
    })
}

/// Measures the row of a track against the known point, at the position `place` of its
/// large mark `mark`: the point has every moment.
fn measure_to(
    tracks: Tracks<'_>,
    point: &KnownPoint,
    place: &TrackPoint,
    mark: Held,
    row: &mut Row,
) {
    let heights = tracks.compared.heights.get(row.index).copied().flatten();
    let up = point.place.height_m.is_some() && heights == Some(Heights::Ellipsoid);
    let offset = point.place.difference(&place.ecef());
    row.distance = Distance::Of { offset, up };
    row.ends = Some([point.ground(), place.ground()]);
    // An age is said only while the time stands at a moment.
    let stands = tracks.compared.at.is_some() && !tracks.playing;
    row.age_s = mark.age_s.filter(|_| stands);
}

/// Measures the row of a track against the reference at the moment that both have: that
/// of the earlier of the times of their large marks, `[reference, track]`.
fn measure(tracks: Tracks<'_>, reference: usize, marks: [Held; 2], row: &mut Row) {
    let [from, to] = [reference, row.index].map(|index| tracks.shown[index].track.epochs());
    let found = cursor::pair([from, to], marks);
    // Two marks of the moment that are the pair are of the moment: no age to say.
    let of_moment = found.is_some_and(|found| {
        let mut both = marks.iter().zip(found);
        both.all(|(mark, epoch)| mark.age_s.is_none() && epoch == mark.index)
    });
    let pair = found.and_then(|[first, second]| Some((from.get(first)?, to.get(second)?)));
    let Some((origin, place)) = pair else {
        row.distance = Distance::NoMoment;
        return;
    };
    let of = tracks.compared.heights;
    let [first, second] = [row.index, reference].map(|i| of.get(i).copied().flatten());
    let up = up_counts(first, second);
    let offset = compare::difference(&place.ecef(), geo_point(origin.ecef()));
    row.distance = Distance::Of { offset, up };
    row.kind = Some(place.kind());
    row.estimate = place.estimate();
    row.ends = Some([origin.ground(), place.ground()]);
    let stands = tracks.compared.at.filter(|_| !tracks.playing && !of_moment);
    row.age_s = stands
        .zip(place.time())
        .map(|(at, of_place)| at - of_place)
        .filter(|&age| age > cursor::same_time_s());
}

/// The position `ecef` (m) as latitude, longitude and height.
fn geo_point(ecef: [f64; 3]) -> GeoPoint {
    let place = ecef_to_geodetic(&EcefPosition::from_raw(ecef));
    GeoPoint {
        lat_deg: place.latitude_rad().to_degrees(),
        lon_deg: place.longitude_rad().to_degrees(),
        height_m: place.height_m(),
    }
}

/// [`number_text`] with its unit where it has none: a number of whole kilometres says
/// its own.
pub(crate) fn metres_text(m: f64) -> String {
    let unit = if m.abs() < KM_FROM_M { " m" } else { "" };
    format!("{}{unit}", number_text(m))
}

/// A distance of `m` metres with its sign, as a row says it: three decimals below
/// [`FINE_BELOW_M`], one below [`KM_FROM_M`], else whole kilometres with their unit.
pub(crate) fn number_text(m: f64) -> String {
    let size = m.abs();
    if size >= KM_FROM_M {
        let sign = if m < 0.0 { "-" } else { "" };
        let km = (size / METRES_PER_KM).round() as usize;
        return format!("{sign}{} km", grouped(km));
    }
    let decimals = if size < FINE_BELOW_M { 3 } else { 1 };
    let text = format!("{size:.decimals$}");
    // A value that rounds to 0 has no sign.
    let below = m < 0.0 && text.bytes().any(|byte| matches!(byte, b'1'..=b'9'));
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let whole = whole.parse().map_or_else(|_| whole.to_owned(), grouped);
    format!("{}{whole}.{part}", if below { "-" } else { "" })
}
