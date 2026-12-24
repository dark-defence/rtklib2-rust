//! The time bar under the views Map and Plots: the steps, the slider with its strip of
//! solution types, the button **Live** and the time of the moment. It moves the
//! [`TimeCursor`] of the program over the times of the layers that the caller gives.

use rtklib2_core::time::Time;

use crate::cursor::Epochs;
use crate::series::{Series, rank};
use crate::time_scale::TimeScale;
use crate::track::{Gaps, SolutionKind, Track, TrackPoint};

#[cfg(test)]
mod tests;

/// The scale of the slider for `layers`; `None` when they hold fewer than two moments.
pub(crate) fn range(layers: &[&dyn Epochs]) -> Option<TimeScale> {
    let spans: Vec<[Time; 2]> = layers.iter().filter_map(|layer| layer.span()).collect();
    TimeScale::new(&spans)
}

/// The whole text of a time, to 0.1 s.
pub(crate) fn full_text(time: Time) -> String {
    format!("{} GPST", time.format(1).replace('/', "-"))
}

/// Whether the layers lie on more than one day.
pub(crate) fn days(scale: &TimeScale) -> bool {
    let date = |time: Time| {
        let [year, month, day, ..] = time.to_calendar().into_array();
        [year, month, day]
    };
    match scale.pieces() {
        [first, .., last] => date(first.span[0]) != date(last.span[1]),
        [only] => date(only.span[0]) != date(only.span[1]),
        [] => false,
    }
}

/// The time of a moment, with its date when `days`, without the name of the time system.
pub(crate) fn short_text(time: Time, days: bool) -> String {
    let text = time.format(1).replace('/', "-");
    match text.split_once(' ') {
        Some((_, of_day)) if !days => of_day.to_owned(),
        _ => text,
    }
}

/// What the strip shows: the kinds of one shown file, or of a track of a receiver.
#[derive(Clone, Copy)]
pub(crate) enum StripSource<'a> {
    File {
        number: u64,
        name: &'a str,
        series: &'a Series,
    },
    Track {
        name: &'a str,
        track: &'a Track,
        /// The track grows while a receiver is connected.
        live: bool,
    },
}

/// The worst kind of solution of each of `count` columns of the slider. A point covers
/// the columns up to the next one, unless a gap of its source lies between them.
fn columns_of(
    source: StripSource<'_>,
    scale: &TimeScale,
    count: usize,
) -> Vec<Option<SolutionKind>> {
    match source {
        StripSource::File { series, .. } => {
            let mut gaps = series.gaps.iter().copied().peekable();
            let points = series.times.iter().zip(&series.kinds).enumerate();
            let points = points.map(|(i, (&seconds, &kind))| {
                let joined = gaps.next_if_eq(&i).is_none();
                (series.midnight + seconds, kind, joined)
            });
            fill(points, scale, count)
        }
        StripSource::Track { track, .. } => {
            let mut gaps = Gaps::default();
            let points = track.points().filter_map(|point: &TrackPoint| {
                let joined = gaps.follows(point.time());
                Some((point.time()?, point.kind(), joined))
            });
            fill(points, scale, count)
        }
    }
}

fn fill(
    points: impl Iterator<Item = (Time, SolutionKind, bool)>,
    scale: &TimeScale,
    count: usize,
) -> Vec<Option<SolutionKind>> {
    let mut columns = vec![None; count];
    let worst = |slot: &mut Option<SolutionKind>, kind: SolutionKind| {
        if slot.is_none_or(|old| rank(kind) < rank(old)) {
            *slot = Some(kind);
        }
    };
    let mut before: Option<(usize, SolutionKind)> = None;
    for (time, kind, joined) in points {
        let at = ((scale.place(time) * count as f64) as usize).min(count - 1);
        if let Some((from, last)) = before.filter(|_| joined)
            && from < at
        {
            columns[from..at]
                .iter_mut()
                .for_each(|slot| worst(slot, last));
        }
        worst(&mut columns[at], kind);
        before = Some((at, kind));
    }
    columns
}
