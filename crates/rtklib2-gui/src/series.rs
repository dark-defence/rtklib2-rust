//! The series of a solution file for plots: east, north and up of each point over time,
//! and the thinning of a series to the width that it gets on screen. It has no drawing
//! code.

use egui_plot::PlotPoint;
use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};
use rtklib2_core::time::{CalendarFields, Time};

use crate::compare;
use crate::solution_file::{Places, Values};
use crate::track::{Gaps, SolutionKind, TrackPoint};

pub(crate) mod difference;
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

/// The number of satellites, the age of the differential data (s) and the ratio of the
/// fix of each point of a file, in this order, one value for each point; NaN where the
/// point has none. A column that no point has is empty.
pub(crate) type Others = [Vec<f64>; 3];

/// [`Others`] of the values of a file.
pub(crate) fn others(values: &[Values]) -> Others {
    let columns: [fn(&Values) -> f32; 3] = [|v| v.satellites, |v| v.age_s, |v| v.ratio];
    columns.map(|of| {
        if values.iter().all(|v| of(v).is_nan()) {
            return Vec::new();
        }
        values.iter().map(|v| f64::from(of(v))).collect()
    })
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

impl Column {
    fn new(at: i64, i: usize) -> Column {
        Column {
            at,
            first: i,
            low: i,
            high: i,
            last: i,
        }
    }

    /// Takes point `i` of the column.
    fn take(&mut self, i: usize, values: &[f64]) {
        if values[i] < values[self.low] {
            self.low = i;
        }
        if values[i] > values[self.high] {
            self.high = i;
        }
        self.last = i;
    }

    /// Puts the points that the column keeps at the end of `out`, in their order.
    fn keep(self, times: &[f64], values: &[f64], out: &mut Vec<PlotPoint>) {
        let mut kept = [self.first, self.low, self.high, self.last];
        kept.sort_unstable();
        for (place, &i) in kept.iter().enumerate() {
            if place == 0 || kept[place - 1] != i {
                out.push(PlotPoint::new(times[i], values[i]));
            }
        }
    }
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
        if let Some(column) = column {
            column.keep(times, values, piece);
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
            Some(column) if column.at == at => column.take(i, values),
            _ => keep(open.replace(Column::new(at, i)), &mut piece),
        }
    }
    keep(open, &mut piece);
    if !piece.is_empty() {
        pieces.push(piece);
    }
    pieces
}

/// How bad a kind of solution is: the smaller, the worse.
pub(crate) fn rank(kind: SolutionKind) -> u8 {
    match kind {
        SolutionKind::Other => 0,
        SolutionKind::Single => 1,
        SolutionKind::Corrected => 2,
        SolutionKind::Float => 3,
        SolutionKind::Fix => 4,
    }
}

/// The worst kind of each of `columns` pixel columns for the times `range`; `None` where
/// no point is. A point covers the columns up to the next one, unless a gap (`gaps`) lies
/// between them. So one bad epoch stays in its column among many good ones.
pub(crate) fn strip(
    times: &[f64],
    kinds: &[SolutionKind],
    range: [f64; 2],
    columns: usize,
    gaps: &[usize],
) -> Vec<Option<SolutionKind>> {
    let [start, end] = range;
    let mut out: Vec<Option<SolutionKind>> = vec![None; columns];
    let count = times.len().min(kinds.len());
    if columns == 0 || end <= start {
        return out;
    }
    let column_of = |time: f64| ((time - start) / (end - start) * columns as f64).floor() as i64;
    let from = times[..count]
        .partition_point(|&t| t < start)
        .saturating_sub(1);
    let mut gap = gaps.partition_point(|&g| g <= from);
    for i in from..count {
        if times[i] > end {
            break;
        }
        while gaps.get(gap).is_some_and(|&g| g <= i) {
            gap += 1;
        }
        let joined = gaps.get(gap) != Some(&(i + 1));
        let mut first = column_of(times[i]);
        let mut last = match times.get(i + 1) {
            Some(&next) if joined => (column_of(next) - 1).max(first),
            _ => first,
        };
        // A point at the end of the range is in the last column.
        if times[i] >= start {
            first = first.min(columns as i64 - 1);
            last = last.max(first);
        }
        for column in first.max(0)..=last.min(columns as i64 - 1) {
            let slot = &mut out[column as usize];
            if slot.is_none_or(|kind| rank(kinds[i]) < rank(kind)) {
                *slot = Some(kinds[i]);
            }
        }
    }
    out
}

/// The points of `values` over `times` (rising) in `range` that each kind of solution
/// keeps for `columns` pixel columns: the first, the smallest, the largest and the last
/// one of each column, in the order of [`SolutionKind::ALL`]. A NaN value is left out.
pub(crate) fn kind_points(
    times: &[f64],
    values: &[f64],
    kinds: &[SolutionKind],
    range: [f64; 2],
    columns: usize,
) -> [Vec<PlotPoint>; SolutionKind::ALL.len()] {
    let [start, end] = range;
    let count = times.len().min(values.len()).min(kinds.len());
    let columns = columns.max(1) as i64;
    let mut out: [Vec<PlotPoint>; SolutionKind::ALL.len()] = Default::default();
    let mut open: [Option<Column>; SolutionKind::ALL.len()] = Default::default();
    for i in times[..count].partition_point(|&t| t < start)..count {
        if times[i] > end {
            break;
        }
        if values[i].is_nan() {
            continue;
        }
        let at = (((times[i] - start) / (end - start) * columns as f64) as i64).min(columns - 1);
        let kind = kinds[i] as usize;
        match &mut open[kind] {
            Some(column) if column.at == at => column.take(i, values),
            slot => {
                if let Some(column) = slot.replace(Column::new(at, i)) {
                    column.keep(times, values, &mut out[kind]);
                }
            }
        }
    }
    for (column, out) in open.into_iter().zip(&mut out) {
        if let Some(column) = column {
            column.keep(times, values, out);
        }
    }
    out
}

#[cfg(test)]
mod tests;
