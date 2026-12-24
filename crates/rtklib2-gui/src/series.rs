//! The series of a solution file for plots: east, north and up of each point over time,
//! and the thinning of a series to the width that it gets on screen. It has no drawing
//! code.

use egui_plot::PlotPoint;
use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};
use rtklib2_core::time::{CalendarFields, Time};

use crate::compare;
use crate::solution_file::Places;
use crate::track::{Gaps, SolutionKind, TrackPoint};

pub(crate) mod origin;

/// East, north and up (m) of the points of a file about their mean, in the order of time.
#[derive(Debug)]
pub(crate) struct Series {
    /// Midnight (GPS time) of the day of the first point.
    pub(crate) midnight: Time,
    /// Seconds from [`Series::midnight`].
    pub(crate) times: Vec<f64>,
    pub(crate) east: Vec<f64>,
    pub(crate) north: Vec<f64>,
    pub(crate) up: Vec<f64>,
    /// The points to which no line leads from the point before, in rising order.
    pub(crate) gaps: Vec<usize>,
    /// The kind of solution of each point.
    pub(crate) kinds: Vec<SolutionKind>,
}

impl Series {
    /// The series of `places`; `None` for no point.
    pub(crate) fn of(places: &Places) -> Option<Series> {
        let midnight = midnight(places.times().next()?);
        let offsets = offsets(places);
        let mut rule = Gaps::default();
        let gaps = places
            .times()
            .enumerate()
            .filter_map(|(i, time)| (!rule.follows(Some(time)) && i > 0).then_some(i))
            .collect();
        Some(Series {
            midnight,
            times: places.times().map(|time| time - midnight).collect(),
            east: offsets.iter().map(|o| o[0]).collect(),
            north: offsets.iter().map(|o| o[1]).collect(),
            up: offsets.iter().map(|o| o[2]).collect(),
            gaps,
            kinds: match places {
                Places::Earth { points, .. } => points.points().map(TrackPoint::kind).collect(),
                Places::FromBase(points) => points.iter().map(|point| point.kind).collect(),
            },
        })
    }
}

/// The start of the day of `time`.
fn midnight(time: Time) -> Time {
    let [year, month, day, ..] = time.to_calendar().into_array();
    let fields = CalendarFields::from_raw([year, month, day, 0.0, 0.0, 0.0]);
    // A year outside the range of the calendar keeps the time itself.
    Time::from_calendar(fields).unwrap_or(time)
}

/// East, north and up of each point from the mean of all points (m).
fn offsets(places: &Places) -> Vec<[f64; 3]> {
    let (points, on_earth): (Vec<[f64; 3]>, bool) = match places {
        Places::Earth { points, .. } => (points.points().map(TrackPoint::ecef).collect(), true),
        Places::FromBase(points) => (points.iter().map(|p| p.vector).collect(), false),
    };
    let Some(mean) = compare::statistics(&points).map(|statistics| statistics.mean) else {
        return Vec::new();
    };
    if on_earth {
        let frame = ecef_to_geodetic(&EcefPosition::from_raw(mean));
        points
            .iter()
            .map(|point| compare::enu_offset(point, &mean, &frame))
            .collect()
    } else {
        points
            .iter()
            .map(|point| std::array::from_fn(|axis| point[axis] - mean[axis]))
            .collect()
    }
}

/// The points of one column of the plot: the first and the last one, and those with the
/// smallest and the largest value.
struct Column {
    at: i64,
    first: usize,
    low: usize,
    high: usize,
    last: usize,
}

/// The line pieces of `values` over `times` (rising) for a plot of the times `range` that
/// is `columns` pixel columns wide. Each column keeps at most 4 points of a piece: the
/// first, the smallest, the largest and the last one, so no peak is lost. One point on
/// each side outside the range stays, so that a line runs to the edge. A value that is
/// NaN and a point of `gaps` end a piece, when the points on both sides of it lie in two
/// columns: inside one column nobody sees it. So there are at most 4 × (`columns` + 2)
/// points.
pub(crate) fn columns(
    times: &[f64],
    values: &[f64],
    range: [f64; 2],
    columns: usize,
    gaps: &[usize],
) -> Vec<Vec<PlotPoint>> {
    let [start, end] = range;
    let count = times.len().min(values.len());
    let times = &times[..count];
    let from = times.partition_point(|&t| t < start);
    let to = times.partition_point(|&t| t <= end);
    // The whole series lies before the range or after it.
    if to == 0 || from == count {
        return Vec::new();
    }
    let columns = columns.max(1) as i64;
    let column_of = |time: f64| {
        if time < start {
            -1
        } else if time > end {
            columns
        } else {
            // A range of no width gives NaN, which becomes column 0.
            (((time - start) / (end - start) * columns as f64) as i64).min(columns - 1)
        }
    };
    let keep = |column: Option<Column>, piece: &mut Vec<PlotPoint>| {
        let Some(column) = column else {
            return;
        };
        let mut kept = [column.first, column.low, column.high, column.last];
        kept.sort_unstable();
        for (place, &i) in kept.iter().enumerate() {
            if place == 0 || kept[place - 1] != i {
                piece.push(PlotPoint::new(times[i], values[i]));
            }
        }
    };
    let first = from.saturating_sub(1);
    let mut gap = gaps.partition_point(|&g| g <= first);
    let mut pieces = Vec::new();
    let mut piece = Vec::new();
    let mut open: Option<Column> = None;
    // Whether no line may lead to the next value from the one before.
    let mut broken = false;
    for i in first..(to + 1).min(count) {
        if gaps.get(gap) == Some(&i) {
            gap += 1;
            broken = true;
        }
        let value = values[i];
        if value.is_nan() {
            broken = true;
            continue;
        }
        let at = column_of(times[i]);
        let seen = std::mem::take(&mut broken);
        if seen && open.as_ref().is_some_and(|column| column.at != at) {
            keep(open.take(), &mut piece);
            if !piece.is_empty() {
                pieces.push(std::mem::take(&mut piece));
            }
        }
        match &mut open {
            Some(column) if column.at == at => {
                if value < values[column.low] {
                    column.low = i;
                }
                if value > values[column.high] {
                    column.high = i;
                }
                column.last = i;
            }
            _ => {
                let new = Column {
                    at,
                    first: i,
                    low: i,
                    high: i,
                    last: i,
                };
                keep(open.replace(new), &mut piece);
            }
        }
    }
    keep(open, &mut piece);
    if !piece.is_empty() {
        pieces.push(piece);
    }
    pieces
}

#[cfg(test)]
mod tests;
