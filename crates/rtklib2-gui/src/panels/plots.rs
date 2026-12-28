//! The view Plots, tab Position: east, north and up of each shown solution file and of
//! each track of a recording over time, one plot below the other with one time axis, a
//! strip of the solution types above them, and at the right a ground plot and a table of
//! numbers. At the start a file is drawn about the mean of its own points, so no place is
//! needed; the user can pick another origin. Positions are only drawn: no status, log or
//! `Debug` of this view holds one.

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

use eframe::egui;
use egui_plot::{AxisHints, GridInput, GridMark, Line, MarkerShape, Plot, PlotPoint, PlotPoints};
use egui_plot::{PlotUi, Points};
use rtklib2_core::time::Time;

use crate::cursor::TimeCursor;
use crate::layers::{Mark, OPEN_TEXT, kind_name};
use crate::open::OpenFile;
use crate::panels::{kind_color, number_text};
use crate::recording::same_file;
use crate::series::origin::TypedPlace;
use crate::series::{Series, columns, kind_points};
use crate::track::SolutionKind;

use pointer::{Pointed, Sign};
use position::{Position, Shade};
use scatter::{Cloud, Marks};
use strip::Strips;
use time_plot::Spec;

mod difference;
mod pointer;
mod position;
mod scatter;
mod strip;
mod table;
mod time_plot;
mod values;

#[cfg(all(test, debug_assertions))]
mod draw_tests;
#[cfg(test)]
mod tests;

/// The names of the three plots, in their order.
const AXES: [&str; 3] = ["East (m)", "North (m)", "Up (m)"];

const EMPTY_TEXT: &str = "Open a solution file or a recording to see its plots.";
const HIDDEN_TEXT: &str = "Show a file to see its plots.";
const ONLY_KML_TEXT: &str = "A KML file has no plots; view Map shows it.";

/// The least height of the area of one plot, in points; a lower view scrolls.
const PLOT_HEIGHT_MIN: f32 = 90.0;

/// The room of the labels below a plot, and of the title of the time axis, in points.
const LABELS_HEIGHT: f32 = 20.0;
const TITLE_HEIGHT: f32 = 20.0;

/// The width of the column of the ground plot and the table, the width of the window
/// below which that column goes under the plots, and the largest side of the ground plot,
/// in points.
const SIDE_WIDTH: f32 = 320.0;
const WIDE_MIN: f32 = 1_000.0;
const SCATTER_SIDE: f32 = 300.0;

/// Width of the grey line under the points of a file that are coloured by type.
const TYPE_LINE_WIDTH: f32 = 0.5;

/// The most points of all lines together.
const LINE_POINTS_MAX: usize = 60_000;

/// The most points of one column of a line.
const POINTS_PER_COLUMN: usize = 4;

/// Marks are drawn when at least this many columns lie between two points.
const COLUMNS_PER_MARK: usize = 2;

/// Radius of a mark at a point, in points.
const MARK_RADIUS: f32 = 1.5;

/// Width left of each plot for its axis, so that the three time axes are in line.
pub(crate) const Y_AXIS_WIDTH: f32 = 84.0;

/// Radius of a mark in the ground plot, in points.
fn marker_radius() -> f32 {
    MARK_RADIUS
}

/// The room above and below the values, as a share of their range.
const Y_MARGIN: f64 = 0.05;

/// The room above and below a line of one value only, in m.
const Y_FLAT_M: f64 = 1.0;

/// The least range of values that the value axis shows, in m: values that differ by less
/// stand in the middle of it, and the labels keep a few decimals.
const Y_SPAN_MIN_M: f64 = 0.001;

/// The room before and after the only time of the files, in s.
const X_FLAT_S: f64 = 1.0;

/// How far one point of the wheel zooms: `e` to the power of scroll over this.
const SCROLL_PER_ZOOM: f32 = 200.0;

/// Ranges that differ by less than this share of their width are the same.
const SAME_RANGE: f64 = 1e-9;

/// The room on screen that one label of the time axis has, in points.
const LABEL_WIDTH_POINTS: f64 = 96.0;

/// Half of the width of a character of a time label, and the room that egui_plot leaves
/// between a label of the value axis and its plot, in points.
const HALF_CHAR_POINTS: f64 = 3.3;
const VALUE_LABEL_MARGIN_POINTS: f64 = 4.0;

/// The room on screen that egui_plot asks of `GridInput::base_step_size`, in points.
const GRID_SPACING_POINTS: f64 = 8.0;

/// The steps of the time axis, in s: seconds, minutes, hours and days. Longer steps are
/// the last one doubled.
const STEPS_S: [f64; 20] = [
    1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1_800.0, 3_600.0, 7_200.0,
    10_800.0, 21_600.0, 43_200.0, 86_400.0, 172_800.0, 432_000.0,
];

/// The least distance on screen between two labels of a value axis, in points: more than
/// the height of a label.
const VALUE_LABEL_GAP_POINTS: f64 = 18.0;

/// The free room between two labels of a horizontal axis, in points.
const X_LABEL_MARGIN_POINTS: f64 = 8.0;

/// Half the height of a label and a little more, in points.
const CORNER_POINTS: f64 = 9.0;

/// The steps of a value axis within one power of ten; the last one is the first step of
/// the next power.
const VALUE_STEPS: [f64; 4] = [1.0, 2.0, 5.0, 10.0];

/// The share of a power of ten that the logarithm of a step may miss by rounding.
const LOG_SLACK: f64 = 1e-9;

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

/// The shortest of the steps 1, 2 or 5 times a power of ten that is at least `least`.
fn value_step(least: f64) -> f64 {
    if !(least.is_finite() && least > 0.0) {
        return 1.0;
    }
    let power = 10_f64.powf(least.log10().floor());
    let mut steps = VALUE_STEPS.into_iter().map(|factor| factor * power);
    let found = steps.find(|&step| step >= least * (1.0 - LOG_SLACK));
    found.unwrap_or(VALUE_STEPS[VALUE_STEPS.len() - 1] * power)
}

/// The label of `value` on an axis with marks `step` apart: with the decimals of the
/// step, and zero without a sign.
fn tick_label(value: f64, step: f64) -> String {
    let decimals = (-(step.log10() + LOG_SLACK).floor()).max(0.0) as usize;
    let value = if value.abs() < step / 2.0 { 0.0 } else { value };
    format!("{value:.decimals$}")
}

/// `axis` with its labels in full strength, with the decimals of the step.
fn readable(axis: AxisHints<'_>) -> AxisHints<'_> {
    let gap = VALUE_LABEL_GAP_POINTS as f32;
    // A label is drawn in full from this distance on.
    axis.label_spacing(egui::Rangef::new(gap - 1.0, gap))
        .formatter(|mark: GridMark, _| tick_label(mark.value, mark.step_size))
}

/// Gives the plot a value axis that can be read: a grid line and a label at each step of
/// [`value_step`], as close as the labels may stand. `axis` holds the text and the width
/// of the axis; `whole` allows whole numbers only.
pub(crate) fn value_axis<'a>(plot: Plot<'a>, axis: AxisHints<'a>, whole: bool) -> Plot<'a> {
    let least_step = if whole { 1.0 } else { 0.0 };
    let axis = readable(axis);
    plot.custom_y_axes(vec![axis])
        .y_grid_spacer(move |input: GridInput| {
            let least = input.base_step_size * VALUE_LABEL_GAP_POINTS / GRID_SPACING_POINTS;
            time_marks(input.bounds, value_step(least).max(least_step))
        })
}

/// The step of both axes of a plot with one scale: the step of [`value_step`] for labels
/// that stand next to each other too. `least` is the step of [`VALUE_LABEL_GAP_POINTS`],
/// `reach` the largest value that a label has to hold and `digit` the width of a digit.
fn square_step(least: f64, reach: f64, digit: f64) -> f64 {
    let mut step = value_step(least);
    loop {
        // The sign makes the widest label.
        let width = tick_label(-reach, step).len() as f64 * digit + X_LABEL_MARGIN_POINTS;
        let points = width.max(VALUE_LABEL_GAP_POINTS);
        let next = value_step(least * points / VALUE_LABEL_GAP_POINTS);
        if next <= step {
            return step;
        }
        step = next;
    }
}

/// Gives a plot with one scale for both axes, a square grid, labels that can be read
/// along both. `reach` is the largest distance of a point from zero.
pub(crate) fn square_axes<'a>(
    plot: Plot<'a>,
    ui: &egui::Ui,
    reach: f64,
    [x, y]: [&'a str; 2],
) -> Plot<'a> {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let ten = ui
        .painter()
        .layout_no_wrap("0000000000".to_owned(), font, egui::Color32::WHITE);
    let digit = f64::from(ten.size().x) / 10.0;
    // The room beside the points can be wider than the points are from zero.
    let reach = 2.0 * reach.max(1.0);
    // The value of the gap of labels, known from the first call of a spacer on.
    let gap_value = Rc::new(Cell::new(0.0));
    let seen = Rc::clone(&gap_value);
    let step_of = move |input: &GridInput| {
        let least = input.base_step_size * VALUE_LABEL_GAP_POINTS / GRID_SPACING_POINTS;
        seen.set(least);
        square_step(least, reach, digit)
    };
    let beside_x = step_of.clone();
    let x_axis = readable(AxisHints::new_x().label(x));
    // A label of the upright axis at the lower end would be written over the first label
    // of the other axis.
    let y_axis = readable(AxisHints::new_y().label(y)).formatter(move |mark: GridMark, range| {
        let corner = gap_value.get() * CORNER_POINTS / VALUE_LABEL_GAP_POINTS;
        if mark.value - range.start() < corner {
            String::new()
        } else {
            tick_label(mark.value, mark.step_size)
        }
    });
    plot.custom_x_axes(vec![x_axis])
        .custom_y_axes(vec![y_axis])
        .x_grid_spacer(move |input| time_marks(input.bounds, beside_x(&input)))
        .y_grid_spacer(move |input| time_marks(input.bounds, step_of(&input)))
}

/// The marks of an axis at the multiples of `step` in `bounds`.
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

/// Whether a time label of `length` characters, centred `left` points right of the left
/// edge of its plot and `right` points left of the right edge, is left out: it would be
/// written over the lowest label of the value axis, or past the right edge.
fn over_an_edge(length: usize, left: f64, right: f64) -> bool {
    let half = length as f64 * HALF_CHAR_POINTS;
    left < half - VALUE_LABEL_MARGIN_POINTS || right < half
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
    /// The points of each kind, when they are coloured by type.
    kinds: [Vec<PlotPoint>; SolutionKind::ALL.len()],
}

/// What the lines were made for.
#[derive(PartialEq)]
struct Key {
    /// The number of each file and of the values that are drawn of it.
    numbers: Vec<(u64, Option<u64>)>,
    range: [f64; 2],
    width: usize,
    by_type: bool,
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

/// What the ground plot was made for.
#[derive(PartialEq)]
struct ScatterKey {
    numbers: Vec<(u64, Option<u64>)>,
    range: [f64; 2],
    side: f32,
    half: f64,
    by_type: bool,
}

/// The tabs of the view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Position,
    Difference,
    Values,
}

const TABS: [(Tab, &str); 3] = [
    (Tab::Position, "Position"),
    (Tab::Difference, "Difference"),
    (Tab::Values, "Satellites, ratio"),
];

/// The names of the tabs, the shown one marked.
fn tabs(ui: &mut egui::Ui, tab: &mut Tab) {
    for (choice, text) in TABS {
        ui.selectable_value(tab, choice, text);
    }
}

/// A part of the area of a tab.
enum Part {
    /// The plots, each of this height.
    Plots(f32),
    /// The lines of text below the plots.
    Below,
    /// The column beside the plots.
    Side,
}

/// Puts the parts of a tab into the view: the column beside the plots in a wide window,
/// below them in a narrow one. `strips` is the number of files that have a strip, and
/// `below` says whether there is text below the plots.
fn layout(
    ui: &mut egui::Ui,
    (side, below, strips): (bool, bool, usize),
    draw: &mut dyn FnMut(&mut egui::Ui, Part),
) {
    if ui.ctx().content_rect().width() < WIDE_MIN {
        let height = plot_height(ui.available_height(), ui, strips);
        egui::ScrollArea::vertical()
            .id_salt("plots_narrow")
            .auto_shrink(false)
            .show(ui, |ui| {
                draw(ui, Part::Plots(height));
                draw(ui, Part::Below);
                if side {
                    draw(ui, Part::Side);
                }
            });
        return;
    }
    let taken = if side {
        SIDE_WIDTH + ui.spacing().item_spacing.x
    } else {
        0.0
    };
    let left = ui.available_width() - taken;
    let size = egui::vec2(left, ui.available_height());
    ui.horizontal_top(|ui| {
        let down = egui::Layout::top_down(egui::Align::Min);
        ui.allocate_ui_with_layout(size, down, |ui| {
            ui.set_width(left);
            if below {
                egui::Panel::bottom("plots_notes")
                    .frame(egui::Frame::NONE)
                    .show_separator_line(false)
                    .show(ui, |ui| draw(ui, Part::Below));
            }
            let height = plot_height(ui.available_height(), ui, strips);
            egui::ScrollArea::vertical()
                .id_salt("plots_left")
                .auto_shrink(false)
                .show(ui, |ui| draw(ui, Part::Plots(height)));
        });
        if side {
            egui::ScrollArea::vertical()
                .id_salt("plots_side")
                .auto_shrink(false)
                .show(ui, |ui| ui.vertical(|ui| draw(ui, Part::Side)));
        }
    });
}

/// The state of the view Plots.
#[derive(Default)]
pub(crate) struct PlotsView {
    /// No solution file and no recording is open but a KML file is.
    pub(crate) only_kml: bool,
    /// The times that the user looks at, in s from `origin`; `None` for all.
    range: Option<[f64; 2]>,
    origin: Option<Time>,
    kept: Option<Kept>,
    tab: Tab,
    position: Position,
    difference: difference::DifferenceTab,
    values: values::ValuesTab,
    cursor: TimeCursor,
    /// Where the pointer was when a time plot last looked at it.
    pointed_from: Option<egui::Pos2>,
    strips: Strips,
    scatter: Option<(ScatterKey, Marks)>,
    /// What the ground plot shows all points of; else it starts near most of them.
    all_points: Option<position::Key>,
    /// How often lines were made.
    #[cfg(test)]
    computed: usize,
    /// The heights of the plots of the last frame.
    #[cfg(test)]
    heights: [f32; AXES.len()],
    /// The left and right edge of the area of the East plot of the last frame.
    #[cfg(test)]
    edges: [f32; 2],
    /// The values that the plots of the last frame showed, after the input.
    #[cfg(test)]
    y_seen: [[f64; 2]; AXES.len()],
    /// The areas of the values of the three plots of the last frame.
    #[cfg(test)]
    frames: [Option<egui::Rect>; AXES.len()],
}

/// It says what the user chose, and no number of a file and no known point.
impl fmt::Debug for PlotsView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlotsView")
            .field("relative", &self.position.relative)
            .field("colour", &self.position.shade)
            .finish_non_exhaustive()
    }
}

/// The number that the file `picked` has now among the shown `files`; `None` when it is
/// not shown.
fn number_now(files: &[PlotFile<'_>], picked: u64) -> Option<u64> {
    let mut numbers = files.iter().map(|plotted| plotted.file.number());
    numbers.find(|&number| same_file(number, picked))
}

/// The kinds of solution that the files have, in the order of [`SolutionKind::ALL`].
fn kinds_of(files: &[PlotFile<'_>]) -> Vec<SolutionKind> {
    let mut found = [false; SolutionKind::ALL.len()];
    for plotted in files {
        for &kind in &plotted.file.series().kinds {
            found[kind as usize] = true;
        }
    }
    SolutionKind::ALL
        .into_iter()
        .filter(|&kind| found[kind as usize])
        .collect()
}

impl PlotsView {
    /// Whether a thread works out the position of the files.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn computing(&self) -> bool {
        self.position.computing()
    }

    /// The heights of the plots of the last frame.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn heights(&self) -> [f32; AXES.len()] {
        self.heights
    }

    /// The left and right edge of the area of the East plot of the last frame.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn edges(&self) -> [f32; 2] {
        self.edges
    }

    /// The place of the file of each mark of the ground plot.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn ground_files(&self) -> Vec<usize> {
        let marks = self.scatter.iter().flat_map(|(_, drawn)| &drawn.marks);
        marks.map(|&(file, ..)| file).collect()
    }

    /// Gives the tab Position the known point of the program.
    pub(crate) fn set_known(&mut self, place: Option<TypedPlace>) {
        self.position.set_point(place);
    }

    /// Makes the positions relative to the known point, as the list does.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn relative_to_known_point(&mut self) {
        self.position.relative = position::Relative::Known;
    }

    /// Whether the button of the window of the known point was pressed; once.
    pub(crate) fn take_wants_point(&mut self) -> bool {
        std::mem::take(&mut self.position.wants_point)
    }

    /// [`PlotsView::show`] with `cursor`, the cursor of the program, which the view
    /// moves.
    pub(crate) fn show_with(
        &mut self,
        cursor: &mut TimeCursor,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        any_open: bool,
    ) -> bool {
        std::mem::swap(&mut self.cursor, cursor);
        let pressed = self.show(ui, files, any_open);
        std::mem::swap(&mut self.cursor, cursor);
        pressed
    }

    /// Draws the view for the shown `files`; `any_open` says whether a file is open, also
    /// a hidden one. True: the user pressed "Open files...".
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        any_open: bool,
    ) -> bool {
        // The tab Difference keeps the old result until the next one is there; else the
        // result of a file that is shown no more goes at once.
        if self.tab != Tab::Difference || files.len() < 2 {
            self.difference.forget_gone(files);
        }
        let Some(origin) = origin_of(files) else {
            self.range = None;
            self.origin = None;
            self.kept = None;
            self.scatter = None;
            self.position.clear();
            if !any_open {
                self.difference.clear();
            }
            self.values.clear();
            if !any_open {
                self.cursor.leave();
            }
            if any_open {
                ui.label(HIDDEN_TEXT);
                return false;
            }
            let text = if self.only_kml {
                ONLY_KML_TEXT
            } else {
                EMPTY_TEXT
            };
            ui.label(text);
            return ui.button(OPEN_TEXT).clicked();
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
        match self.tab {
            Tab::Position => self.position_tab(ui, files, (axis, range)),
            Tab::Difference => self.difference_tab(ui, files, (axis, range)),
            Tab::Values => self.values_tab(ui, files, (axis, range)),
        }
        false
    }

    fn position_tab(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        (axis, range): (Axis, [f64; 2]),
    ) {
        self.position.head(ui, files, &mut self.tab);
        self.position.update(ui.ctx(), files);
        let pointed = self.pointed(files);
        let below = pointed.is_some() || !self.position.notes(files).is_empty();
        layout(ui, (true, below, files.len()), &mut |ui, part| match part {
            Part::Plots(height) => {
                self.plots(ui, files, (axis, range, height), pointed.as_ref());
            }
            Part::Below => {
                if let Some(pointed) = &pointed {
                    self.pointed_text(ui, files, pointed);
                }
                self.notes(ui, files);
            }
            Part::Side => self.side(ui, files, range, pointed.as_ref()),
        });
    }

    /// The strips of the solution types and the three plots below them.
    fn plots(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        (axis, range, height): (Axis, [f64; 2], f32),
        pointed: Option<&Pointed>,
    ) {
        let size = egui::vec2(ui.available_width(), strip::height(files.len()));
        let (strips, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        self.prepare(files, axis.origin, range, ui.available_width());
        let mut x = [strips.left() + Y_AXIS_WIDTH, strips.right()];
        for (index, name) in AXES.iter().enumerate() {
            let frame = self.plot(ui, files, (index, name), (axis, range, height), pointed);
            if let Some(frame) = frame.filter(|_| index == 0) {
                x = [frame.left(), frame.right()];
            }
        }
        self.strips
            .paint(ui, files, (strips, x), axis.origin, range);
    }

    /// The ground plot, the names of the types, the table and what the values are about.
    fn side(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        range: [f64; 2],
        pointed: Option<&Pointed>,
    ) {
        let side = ui.available_width().min(SCATTER_SIDE);
        let by_type = self.position.shade == Shade::ByType;
        if let Some((of, outcome)) = self.position.outcome() {
            let all = self.all_points.as_ref() == Some(of);
            let extent = outcome.extent[usize::from(all)];
            let half = scatter::half_of(extent);
            self.prepare_scatter(files, range, side, half);
        } else {
            // Marks of a result that is gone are of another point, and maybe of other
            // files.
            self.scatter = None;
        }
        let at: Vec<(usize, [f64; 2])> = pointed.map_or_else(Vec::new, |pointed| {
            let places = pointed.epochs.iter().zip(files).enumerate();
            places
                .filter_map(|(file, (epoch, plotted))| {
                    let number = plotted.file.number();
                    let ([east, north, _], _) =
                        self.position.values(number, plotted.file.series())?;
                    Some((file, [east[(*epoch)?], north[(*epoch)?]]))
                })
                .collect()
        });
        if let Some((key, marks)) = &self.scatter {
            if scatter::paint(ui, files, marks, key.half, (side, by_type), &at) {
                self.all_points = self.position.outcome().map(|(of, _)| of.clone());
                ui.ctx().request_repaint();
            }
            if marks.outside > 0 {
                ui.label(scatter::outside_text(marks.outside));
            }
        }
        let dark = ui.visuals().dark_mode;
        for row in KEY_ROWS {
            ui.horizontal(|ui| key_row(ui, row, dark));
        }
        table::show(ui, files, &self.position);
        ui.label(self.position.origin_text(files));
    }

    /// One line under the plots for each thing that a shown file lacks.
    fn notes(&self, ui: &mut egui::Ui, files: &[PlotFile<'_>]) {
        for line in self.position.notes(files) {
            ui.label(line);
        }
    }

    fn prepare_scatter(&mut self, files: &[PlotFile<'_>], range: [f64; 2], side: f32, half: f64) {
        let Some(origin) = self.origin else {
            return;
        };
        let by_type = self.position.shade == Shade::ByType;
        let key = ScatterKey {
            numbers: self.drawn_numbers(files),
            range,
            side,
            half,
            by_type,
        };
        if self.scatter.as_ref().is_some_and(|(of, _)| *of == key) {
            return;
        }
        let clouds: Vec<Option<Cloud<'_>>> = files
            .iter()
            .map(|plotted| {
                let series = plotted.file.series();
                let ([east, north, _], _) = self.position.values(plotted.file.number(), series)?;
                Some(Cloud {
                    times: &series.times,
                    east,
                    north,
                    kinds: &series.kinds,
                    shift: series.midnight - origin,
                })
            })
            .collect();
        let marks = scatter::marks(&clouds, range, half, side, by_type);
        self.scatter = Some((key, marks));
    }

    /// The number of each file and of the values that are drawn of it.
    fn drawn_numbers(&self, files: &[PlotFile<'_>]) -> Vec<(u64, Option<u64>)> {
        files
            .iter()
            .map(|plotted| {
                let number = plotted.file.number();
                let values = self.position.values(number, plotted.file.series());
                (number, values.map(|(_, version)| version))
            })
            .collect()
    }

    /// Makes the lines of the files for `range`, when they are not the kept ones.
    fn prepare(&mut self, files: &[PlotFile<'_>], origin: Time, range: [f64; 2], width: f32) {
        let by_type = self.position.shade == Shade::ByType;
        let key = Key {
            numbers: self.drawn_numbers(files),
            range,
            width: width as usize,
            by_type,
        };
        if self.kept.as_ref().is_some_and(|kept| kept.key == key) {
            return;
        }
        // With colours by type a line has its grey line and the points of each type.
        let parts = if by_type {
            kinds_of(files).len() + 1
        } else {
            1
        };
        let count = column_count(width, files.len(), parts);
        let drawings = files
            .iter()
            .map(|plotted| {
                let series = plotted.file.series();
                let shift = series.midnight - origin;
                let own = range.map(|t| t - shift);
                match self.position.values(plotted.file.number(), series) {
                    Some((values, _)) => values
                        .map(|values| drawing(series, values, (shift, range, own), count, by_type)),
                    None => Default::default(),
                }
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
        (axis, range, height): (Axis, [f64; 2], f32),
        pointed: Option<&Pointed>,
    ) -> Option<egui::Rect> {
        let kept = self.kept.as_ref()?;
        // The file, its time on the axis and its value at the cursor.
        let at: Vec<(usize, f64, f64)> = pointed.map_or_else(Vec::new, |pointed| {
            let places = pointed.epochs.iter().zip(files).enumerate();
            places
                .filter_map(|(file, (epoch, plotted))| {
                    let (number, series) = (plotted.file.number(), plotted.file.series());
                    let (values, _) = self.position.values(number, series)?;
                    let i = (*epoch)?;
                    let time = series.midnight - axis.origin + series.times[i];
                    Some((file, time, values[index][i])).filter(|at| at.2.is_finite())
                })
                .collect()
        });
        let spec = Spec {
            id: ("solution_plot", index),
            label: name,
            height,
            lowest: index + 1 == AXES.len(),
            axis,
            range,
            y: y_range(kept.files.iter().map(|drawings| &drawings[index]), range),
            whole: false,
            cursor: pointed.map(|pointed| pointed.time - axis.origin),
        };
        let shown = time_plot::show(ui, &spec, |plot_ui| {
            // The first file of the list lies on top, as on the map.
            for (plotted, drawings) in files.iter().zip(&kept.files).rev() {
                draw(plot_ui, plotted, &drawings[index], kept.key.by_type);
            }
            for &(file, time, value) in at.iter().rev() {
                let plotted = &files[file];
                pointer::point(plot_ui, marker(plotted.mark), [time, value], plotted.color);
            }
        });
        let texts: Vec<(Sign, String)> = at
            .iter()
            .map(|&(file, _, value)| {
                let sign = Sign::File(files[file].mark, files[file].color);
                (sign, number_text(value, 3))
            })
            .collect();
        pointer::values(ui, shown.frame, &texts);
        #[cfg(test)]
        {
            self.heights[index] = shown.height;
            if index == 0 {
                self.edges = [shown.frame.left(), shown.frame.right()];
            }
            self.y_seen[index] = shown.y_seen;
            self.frames[index] = Some(shown.frame);
        }
        self.take(ui.ctx(), &shown, files);
        Some(shown.frame)
    }
}

/// The height of each plot, when the plots and the strips of `files` files fill `free`
/// points.
fn plot_height(free: f32, ui: &egui::Ui, files: usize) -> f32 {
    let count = AXES.len() as f32;
    // Each plot with its labels; the lowest one has the title of the time axis too.
    let free = free - strip::height(files) - ui.spacing().item_spacing.y * count - TITLE_HEIGHT;
    (free / count).max(PLOT_HEIGHT_MIN + LABELS_HEIGHT)
}

/// The types of the key, in the rows of the column.
const KEY_ROWS: [&[SolutionKind]; 2] = [
    &[SolutionKind::Fix, SolutionKind::Float, SolutionKind::Single],
    &[SolutionKind::Corrected, SolutionKind::Other],
];

/// The colour and name of each type of `row`.
fn key_row(ui: &mut egui::Ui, row: &[SolutionKind], dark: bool) {
    for &kind in row {
        let size = egui::Vec2::splat(10.0);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        ui.painter().rect_filled(rect, 0.0, kind_color(kind, dark));
        if kind == SolutionKind::Corrected {
            ui.label(format!("{} (DGPS, SBAS, PPP)", kind_name(kind)));
        } else {
            ui.label(kind_name(kind));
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
    let span = high - low;
    let room = if span >= Y_SPAN_MIN_M {
        span * Y_MARGIN
    } else if span > 0.0 {
        (Y_SPAN_MIN_M - span) / 2.0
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

/// The pixel columns of each line of `files` files whose lines have `parts` parts, on a
/// plot `width` points wide: all lines together have at most [`LINE_POINTS_MAX`] points.
fn column_count(width: f32, files: usize, parts: usize) -> usize {
    let lines = files * AXES.len() * parts;
    let most = (LINE_POINTS_MAX / (POINTS_PER_COLUMN * lines).max(1)).saturating_sub(2);
    (width as usize).min(most).max(1)
}

/// The lines, marks and points of one file in one plot. `times` holds the shift of the
/// times of the series, the range on screen and that range in the times of the series.
fn drawing(
    series: &Series,
    values: &[f64],
    (shift, range, own): (f64, [f64; 2], [f64; 2]),
    count: usize,
    by_type: bool,
) -> Drawing {
    let shifted = |points: &mut Vec<PlotPoint>| {
        for point in points {
            point.x += shift;
        }
    };
    let mut pieces = columns(&series.times, values, own, count, &series.gaps);
    pieces.iter_mut().for_each(shifted);
    let mut drawing = Drawing::default();
    if by_type {
        drawing.kinds = kind_points(&series.times, values, &series.kinds, own, count);
        drawing.kinds.iter_mut().for_each(shifted);
    } else {
        drawing.marks = marks(&pieces, range, count);
    }
    drawing.pieces = pieces;
    drawing
}

/// The lines and marks of one file.
fn draw<'a>(plot_ui: &mut PlotUi<'a>, plotted: &PlotFile<'_>, drawing: &'a Drawing, by_type: bool) {
    let name = plotted.file.name();
    let dark = plot_ui.ctx().theme() == egui::Theme::Dark;
    for piece in &drawing.pieces {
        let points = PlotPoints::Borrowed(piece.as_slice());
        let mut line = Line::new(name, points).color(plotted.color);
        if by_type {
            line = line.color(egui::Color32::GRAY).width(TYPE_LINE_WIDTH);
        }
        plot_ui.line(line);
    }
    let shape = marker(plotted.mark);
    let mut marked = |marks: &'a [PlotPoint], color| {
        if !marks.is_empty() {
            let points = PlotPoints::Borrowed(marks);
            plot_ui.points(
                Points::new(name, points)
                    .shape(shape)
                    .radius(MARK_RADIUS)
                    .color(color),
            );
        }
    };
    marked(&drawing.marks, plotted.color);
    for (kind, points) in SolutionKind::ALL.into_iter().zip(&drawing.kinds) {
        marked(points, kind_color(kind, dark));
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
