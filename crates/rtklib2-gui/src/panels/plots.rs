//! The view Plots: east, north and up of each shown solution file over time, one plot
//! below the other with one time axis. A file is drawn about the mean of its own points,
//! so no place is needed. Positions are only drawn: no text of this view holds one.

use std::ops::RangeInclusive;

use eframe::egui;
use egui_plot::{GridInput, GridMark, Line, MarkerShape, Plot, PlotBounds, PlotPoint, PlotPoints};
use egui_plot::{PlotUi, Points};
use rtklib2_core::time::Time;

use crate::layers::Mark;
use crate::open::OpenFile;
use crate::series::columns;

#[cfg(all(test, debug_assertions))]
mod draw_tests;
#[cfg(test)]
mod tests;

/// The names of the three plots, in their order.
const AXES: [&str; 3] = ["East (m)", "North (m)", "Up (m)"];

const EMPTY_TEXT: &str = "Open a solution file to see its plots.";
const HIDDEN_TEXT: &str = "Show a file to see its plots.";
const MEAN_TEXT: &str = "Relative to the mean of each file.";
const BUTTON_TEXT: &str = "Open files...";

/// The least height of the area of one plot, in points; a lower view scrolls.
const PLOT_HEIGHT_MIN: f32 = 90.0;

/// The room of the labels below a plot, and of the title of the time axis, in points.
const LABELS_HEIGHT: f32 = 20.0;
const TITLE_HEIGHT: f32 = 20.0;

/// The most points of all lines together.
const LINE_POINTS_MAX: usize = 60_000;

/// The most points of one column of a line.
const POINTS_PER_COLUMN: usize = 4;

/// Marks are drawn when at least this many columns lie between two points.
const COLUMNS_PER_MARK: usize = 2;

/// Radius of a mark at a point, in points.
const MARK_RADIUS: f32 = 1.5;

/// Width left of each plot for its axis, so that the three time axes are in line.
const Y_AXIS_WIDTH: f32 = 60.0;

/// The room above and below the values, as a share of their range.
const Y_MARGIN: f64 = 0.05;

/// The room above and below a line of one value only, in m.
const Y_FLAT_M: f64 = 1.0;

/// The room before and after the only time of the files, in s.
const X_FLAT_S: f64 = 1.0;

/// How far one point of the wheel zooms: `e` to the power of scroll over this.
const SCROLL_PER_ZOOM: f32 = 200.0;

/// Ranges that differ by less than this share of their width are the same.
const SAME_RANGE: f64 = 1e-9;

/// The room on screen that one label of the time axis has, in points.
const LABEL_WIDTH_POINTS: f64 = 96.0;

/// The room on screen that egui_plot asks of `GridInput::base_step_size`, in points.
const GRID_SPACING_POINTS: f64 = 8.0;

/// The steps of the time axis, in s: seconds, minutes, hours and days. Longer steps are
/// the last one doubled.
const STEPS_S: [f64; 20] = [
    1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1_800.0, 3_600.0, 7_200.0,
    10_800.0, 21_600.0, 43_200.0, 86_400.0, 172_800.0, 432_000.0,
];

const MINUTE_S: f64 = 60.0;
const HOUR_S: f64 = 3_600.0;
const DAY_S: f64 = 86_400.0;

/// The shortest step of the list that is at least `least` seconds.
fn step_for(least: f64) -> f64 {
    let mut step = STEPS_S[STEPS_S.len() - 1];
    if let Some(&found) = STEPS_S.iter().find(|&&step| step >= least) {
        return found;
    }
    while step < least {
        step *= 2.0;
    }
    step
}

/// The marks of the time axis at the multiples of `step` in `bounds`, in s.
fn time_marks(bounds: (f64, f64), step: f64) -> Vec<GridMark> {
    let first = (bounds.0 / step).ceil() as i64;
    let last = (bounds.1 / step).floor() as i64;
    (first..=last)
        .map(|k| GridMark {
            value: k as f64 * step,
            step_size: step,
        })
        .collect()
}

/// The label of `seconds` after midnight of the first day on an axis with marks `step`
/// apart: `HH:MM`, or `HH:MM:SS` for steps under a minute; `days` puts the number of the
/// day before it, 1 for the first day.
fn time_label(seconds: f64, step: f64, days: bool) -> String {
    let of_day = seconds.rem_euclid(DAY_S).round() % DAY_S;
    let hours = (of_day / HOUR_S).floor();
    let minutes = ((of_day % HOUR_S) / MINUTE_S).floor();
    let mut label = format!("{hours:02.0}:{minutes:02.0}");
    if step < MINUTE_S {
        label = format!("{label}:{:02.0}", of_day % MINUTE_S);
    }
    if days {
        let day = (seconds / DAY_S).floor() + 1.0;
        label = format!("{day:.0} {label}");
    }
    label
}

/// A shown file with the look of its row in the list; the colour is the one of the theme
/// of the program.
pub(crate) struct PlotFile<'a> {
    pub(crate) file: &'a OpenFile,
    pub(crate) mark: Mark,
    pub(crate) color: egui::Color32,
}

/// The pieces of one file in one plot, and its marks.
#[derive(Default)]
struct Drawing {
    pieces: Vec<Vec<PlotPoint>>,
    marks: Vec<PlotPoint>,
}

/// What the lines were made for.
#[derive(PartialEq)]
struct Key {
    numbers: Vec<u64>,
    range: [f64; 2],
    columns: usize,
}

/// The lines of the last frame: for each file one [`Drawing`] for each plot.
struct Kept {
    key: Key,
    files: Vec<[Drawing; AXES.len()]>,
}

/// The time axis that the three plots share.
#[derive(Clone, Copy)]
struct Axis {
    /// The earliest midnight of the shown files; times are seconds from it.
    origin: Time,
    /// Whether the files go past the first day.
    days: bool,
}

/// The state of the view Plots.
#[derive(Default)]
pub(crate) struct PlotsView {
    /// The times that the user looks at, in s from `origin`; `None` for all.
    range: Option<[f64; 2]>,
    origin: Option<Time>,
    kept: Option<Kept>,
    /// How often lines were made.
    #[cfg(test)]
    computed: usize,
    /// The heights of the plots of the last frame.
    #[cfg(test)]
    heights: [f32; AXES.len()],
    /// The values that the plots of the last frame showed, after the input.
    #[cfg(test)]
    y_seen: [[f64; 2]; AXES.len()],
}

impl PlotsView {
    /// The heights of the plots of the last frame.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn heights(&self) -> [f32; AXES.len()] {
        self.heights
    }

    /// Draws the view for the shown `files`; `any_open` says whether a file is open, also
    /// a hidden one. True: the user pressed "Open files...".
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        any_open: bool,
    ) -> bool {
        let Some(origin) = origin_of(files) else {
            self.range = None;
            self.origin = None;
            self.kept = None;
            if any_open {
                ui.label(HIDDEN_TEXT);
                return false;
            }
            ui.label(EMPTY_TEXT);
            return ui.button(BUTTON_TEXT).clicked();
        };
        // The range stays on the same moments when another file starts the axis.
        if let (Some(before), Some(range)) = (self.origin, &mut self.range) {
            let shift = before - origin;
            *range = range.map(|t| t + shift);
        }
        self.origin = Some(origin);
        let all = whole_range(files, origin);
        let range = self.range.unwrap_or(all);
        let axis = Axis {
            origin,
            days: all[1] >= DAY_S,
        };
        ui.label(MEAN_TEXT);
        let spacing = ui.spacing().item_spacing.y;
        let count = AXES.len() as f32;
        // Each plot with its labels; the lowest one has the title of the time axis too.
        let free = ui.available_height() - spacing * count - TITLE_HEIGHT;
        let height = (free / count).max(PLOT_HEIGHT_MIN + LABELS_HEIGHT);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                self.prepare(files, origin, range, ui.available_width());
                for (index, name) in AXES.iter().enumerate() {
                    self.plot(ui, files, (index, name), axis, range, height);
                }
            });
        false
    }

    /// Makes the lines of the files for `range`, when they are not the kept ones.
    fn prepare(&mut self, files: &[PlotFile<'_>], origin: Time, range: [f64; 2], width: f32) {
        let lines = files.len() * AXES.len();
        let most = (LINE_POINTS_MAX / (POINTS_PER_COLUMN * lines)).saturating_sub(2);
        let count = (width as usize).min(most).max(1);
        let key = Key {
            numbers: files.iter().map(|f| f.file.number()).collect(),
            range,
            columns: count,
        };
        if self.kept.as_ref().is_some_and(|kept| kept.key == key) {
            return;
        }
        let drawings = files
            .iter()
            .map(|plotted| {
                let series = plotted.file.series();
                let shift = series.midnight - origin;
                let own = range.map(|t| t - shift);
                [&series.east, &series.north, &series.up].map(|values| {
                    let mut pieces = columns(&series.times, values, own, count, &series.gaps);
                    for point in pieces.iter_mut().flatten() {
                        point.x += shift;
                    }
                    let marks = marks(&pieces, range, count);
                    Drawing { pieces, marks }
                })
            })
            .collect();
        self.kept = Some(Kept {
            key,
            files: drawings,
        });
        #[cfg(test)]
        {
            self.computed += 1;
        }
    }

    /// Draws the plot of one axis and takes what the user did with it.
    fn plot(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        (index, name): (usize, &str),
        axis: Axis,
        range: [f64; 2],
        height: f32,
    ) {
        let Some(kept) = &self.kept else {
            return;
        };
        let lowest = index + 1 == AXES.len();
        let title = if lowest { TITLE_HEIGHT } else { 0.0 };
        let mut plot = Plot::new(("solution_plot", index))
            .height(height + title)
            .allow_zoom([true, false])
            .allow_drag([true, false])
            .allow_axis_zoom_drag([true, false])
            .allow_scroll(false)
            .show_x(false)
            .show_y(false)
            .label_formatter(|_| None)
            .y_axis_label(name)
            .y_axis_min_width(Y_AXIS_WIDTH)
            .x_grid_spacer(move |input: GridInput| {
                let least = input.base_step_size * LABEL_WIDTH_POINTS / GRID_SPACING_POINTS;
                time_marks(input.bounds, step_for(least))
            })
            .x_axis_formatter(move |mark: GridMark, _: &RangeInclusive<f64>| {
                time_label(mark.value, mark.step_size, axis.days)
            });
        if lowest {
            plot = plot.x_axis_label(time_title(axis));
        }
        let response = plot.show(ui, |plot_ui| {
            let y = y_range(kept.files.iter().map(|drawings| &drawings[index]), range);
            match y {
                Some(y) => plot_ui
                    .set_plot_bounds(PlotBounds::from_min_max([range[0], y[0]], [range[1], y[1]])),
                None => plot_ui.set_plot_bounds_x(range[0]..=range[1]),
            }
            zoom_with_wheel(plot_ui);
            // The first file of the list lies on top, as on the map.
            for (plotted, drawings) in files.iter().zip(&kept.files).rev() {
                draw(plot_ui, plotted, &drawings[index]);
            }
        });
        #[cfg(test)]
        {
            self.heights[index] = response.response.rect.height();
            let bounds = response.transform.bounds();
            self.y_seen[index] = [bounds.min()[1], bounds.max()[1]];
        }
        let bounds = response.transform.bounds();
        let seen = [bounds.min()[0], bounds.max()[0]];
        let tolerance = SAME_RANGE * (range[1] - range[0]);
        if response.response.double_clicked() {
            self.range = None;
            ui.ctx().request_repaint();
        } else if (seen[0] - range[0]).abs() > tolerance || (seen[1] - range[1]).abs() > tolerance {
            self.range = Some(seen);
            ui.ctx().request_repaint();
        }
    }
}

/// The earliest midnight of the files; `None` for no file.
fn origin_of(files: &[PlotFile<'_>]) -> Option<Time> {
    files
        .iter()
        .map(|plotted| plotted.file.series().midnight)
        .reduce(|a, b| if b < a { b } else { a })
}

/// From the first time of all files to the last one, in s from `origin`.
fn whole_range(files: &[PlotFile<'_>], origin: Time) -> [f64; 2] {
    let mut all = [f64::INFINITY, f64::NEG_INFINITY];
    for plotted in files {
        let series = plotted.file.series();
        let shift = series.midnight - origin;
        if let (Some(first), Some(last)) = (series.times.first(), series.times.last()) {
            all = [all[0].min(first + shift), all[1].max(last + shift)];
        }
    }
    if all[1] > all[0] {
        all
    } else {
        [all[0] - X_FLAT_S, all[0] + X_FLAT_S]
    }
}

/// The values that one plot shows: those of the points in `range`, or of all kept points
/// when a line only crosses it, with a margin. `None` for no point.
fn y_range<'a>(
    drawings: impl Iterator<Item = &'a Drawing> + Clone,
    range: [f64; 2],
) -> Option<[f64; 2]> {
    let points = drawings.flat_map(|drawing| drawing.pieces.iter().flatten());
    let span = |points: &mut dyn Iterator<Item = &PlotPoint>| {
        points.fold(None, |span: Option<[f64; 2]>, point| {
            let [low, high] = span.unwrap_or([point.y, point.y]);
            Some([low.min(point.y), high.max(point.y)])
        })
    };
    let inside = |p: &&PlotPoint| p.x >= range[0] && p.x <= range[1];
    let [low, high] = span(&mut points.clone().filter(inside)).or_else(|| span(&mut { points }))?;
    let room = if high > low {
        (high - low) * Y_MARGIN
    } else {
        Y_FLAT_M
    };
    Some([low - room, high + room])
}

/// The points of `pieces` that get a mark: all, when there is room between them for
/// marks, else only those that no line shows.
fn marks(pieces: &[Vec<PlotPoint>], range: [f64; 2], columns: usize) -> Vec<PlotPoint> {
    let inside = pieces
        .iter()
        .flatten()
        .filter(|p| p.x >= range[0] && p.x <= range[1])
        .count();
    let all = inside * COLUMNS_PER_MARK <= columns;
    pieces
        .iter()
        .filter(|piece| all || piece.len() == 1)
        .flatten()
        .copied()
        .collect()
}

/// The wheel over a plot zooms time around the pointer, and nothing else scrolls.
fn zoom_with_wheel(plot_ui: &mut PlotUi<'_>) {
    if !plot_ui.response().contains_pointer() {
        return;
    }
    let scroll = plot_ui.ctx().input(|input| input.smooth_scroll_delta.y);
    let Some(pointer) = plot_ui.pointer_coordinate() else {
        return;
    };
    if scroll != 0.0 {
        let factor = (scroll / SCROLL_PER_ZOOM).exp();
        plot_ui.zoom_bounds(egui::vec2(factor, 1.0), pointer);
        plot_ui
            .ctx()
            .input_mut(|input| input.smooth_scroll_delta = egui::Vec2::ZERO);
    }
}

/// The lines and marks of one file.
fn draw<'a>(plot_ui: &mut PlotUi<'a>, plotted: &PlotFile<'_>, drawing: &'a Drawing) {
    let name = plotted.file.name();
    for piece in &drawing.pieces {
        let points = PlotPoints::Borrowed(piece.as_slice());
        plot_ui.line(Line::new(name, points).color(plotted.color));
    }
    if !drawing.marks.is_empty() {
        let points = PlotPoints::Borrowed(drawing.marks.as_slice());
        plot_ui.points(
            Points::new(name, points)
                .shape(marker(plotted.mark))
                .radius(MARK_RADIUS)
                .color(plotted.color),
        );
    }
}

/// The shape of egui_plot for a mark of the list.
fn marker(mark: Mark) -> MarkerShape {
    match mark {
        Mark::Circle => MarkerShape::Circle,
        Mark::Diamond => MarkerShape::Diamond,
        Mark::TriangleUp => MarkerShape::Up,
        Mark::Square => MarkerShape::Square,
        Mark::TriangleDown => MarkerShape::Down,
        Mark::Cross => MarkerShape::Cross,
    }
}

/// The text below the time axis.
fn time_title(axis: Axis) -> String {
    if !axis.days {
        return "GPST".to_owned();
    }
    let [year, month, day, ..] = axis.origin.to_calendar().into_array();
    format!("GPST, day 1 = {year:04.0}-{month:02.0}-{day:02.0}")
}
