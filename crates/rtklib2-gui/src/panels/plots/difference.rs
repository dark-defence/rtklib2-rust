//! The tab Difference: the two files that the user picks, first minus second, at the
//! moments that both have. The difference is taken in a thread; its result keeps the
//! names of its two files, so that its texts stay right until the next result is there.

use crate::panels::time_bar::full_text;
use crate::panels::{keep_together, number_text};
use std::sync::Arc;

use eframe::egui;
use egui_plot::{Line, MarkerShape, PlotPoint, PlotPoints, Points};

use super::pointer::{self, Pointed, Sign};
use super::position::{Numbers, extent_of_offsets};
use super::scatter::{self, Cloud, Marks};
use super::time_plot::{self, Spec};
use super::{
    AXES, Axis, MARK_RADIUS, Part, PlotFile, PlotsView, SCATTER_SIDE, Tab, column_count, layout,
    marks, number_now, table, tabs, y_range,
};
use crate::compare;
use crate::cursor;
use crate::job::{Job, Polled};
use crate::layers::cut_middle;
use crate::series::difference::{Differences, difference};
use crate::series::origin::{Input, NoUp};
use crate::series::{Series, columns};
use crate::solution_file::LocalPoint;
use crate::solution_file::Places;
use crate::track::SolutionKind;

const ONE_FILE_TEXT: &str = "Show two files to see their difference.";
const NO_PLACE_TEXT: &str = "These two files have no common place.";
const NO_MOMENT_TEXT: &str = "The files have no moment in common.";
const VECTORS_TEXT: &str = "Both files must have the same base station. The files do not name it.";
const FAILED_TEXT: &str = "The difference was not computed: an error in the program.";
const MILLISECONDS: f64 = 1_000.0;
const MEAN_TEXT: &str =
    "Relative to the mean of each file: a constant offset between the files does not show.";

/// The choices of the list `Relative to`: nothing, or the mean of each file.
const RELATIVE_TO: [(bool, &str); 2] = [(false, "none"), (true, "mean of each file")];

#[cfg(test)]
mod tests;

#[cfg(test)]
thread_local! {
    /// How often [`about_own_mean`] ran in this thread: it walks over a whole file, so it
    /// must not run in the thread that draws.
    pub(super) static MEANS_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The numbers of the two files that the difference is of, first and second, and whether
/// each is taken about its own mean.
type Key = ([u64; 2], bool);

/// The offsets of a file about the mean of all its points, as vectors from one origin:
/// [`difference`] takes them as they stand, so it gives one line of the tab Position
/// minus the other. Every form of file has them, with Up.
fn about_own_mean(series: &Series) -> Input {
    #[cfg(test)]
    MEANS_HERE.set(MEANS_HERE.get() + 1);
    let offsets = series.east.iter().zip(&series.north).zip(&series.up);
    let points = series.times.iter().zip(offsets).zip(&series.kinds);
    let points = points.map(|((&time, ((&east, &north), &up)), &kind)| LocalPoint {
        time: series.midnight + time,
        vector: [east, north, up],
        kind,
    });
    Input {
        places: Places::FromBase(Arc::new(points.collect())),
        base: None,
    }
}

/// The result of the work.
struct Outcome {
    names: [String; 2],
    /// Whether each file is taken about its own mean.
    about_mean: bool,
    /// `None`: the files have no common place.
    result: Option<Differences>,
    /// Half of the width of the ground plot (m): at the start, and for all pairs.
    extent: [f64; 2],
}

/// One line of the difference in a plot.
#[derive(Default)]
struct Drawn {
    pieces: Vec<Vec<PlotPoint>>,
    marks: Vec<PlotPoint>,
}

/// What the lines were made for.
#[derive(PartialEq)]
struct DrawKey {
    version: u64,
    range: [f64; 2],
    width: usize,
}

/// What the ground plot was made for: the result, the range, the side and the half width.
type GroundKey = (u64, [f64; 2], f32, f64);

#[derive(Default)]
pub(super) struct DifferenceTab {
    /// The files that the user picked.
    pub(super) picked: [Option<u64>; 2],
    /// The choice of the list `Relative to`.
    about_mean: bool,
    job: Option<(Key, Job<Outcome>)>,
    outcome: Option<(Key, Outcome)>,
    failed: Option<Key>,
    /// Counts the results.
    version: u64,
    drawn: Option<(DrawKey, [Drawn; AXES.len()])>,
    ground: Option<(GroundKey, Marks)>,
    /// Whether the ground plot shows all pairs.
    all_points: bool,
}

impl DifferenceTab {
    pub(super) fn clear(&mut self) {
        self.job = None;
        self.outcome = None;
        self.failed = None;
        self.drawn = None;
        self.ground = None;
    }

    /// Forgets the result and the work of a file that `files` no more has, so that no
    /// value of a removed file stays in memory.
    pub(super) fn forget_gone(&mut self, files: &[PlotFile<'_>]) {
        let gone = |of: &Key| {
            let shown = |number: u64| files.iter().any(|f| f.file.number() == number);
            !of.0.into_iter().all(shown)
        };
        let outcome = self.outcome.as_ref().is_some_and(|(of, _)| gone(of));
        if outcome || self.job.as_ref().is_some_and(|(of, _)| gone(of)) {
            self.clear();
        }
    }

    /// Whether a result is kept.
    #[cfg(all(test, debug_assertions))]
    pub(super) fn holds_result(&self) -> bool {
        self.outcome.is_some()
    }

    #[cfg(all(test, debug_assertions))]
    pub(super) fn computing(&self) -> bool {
        self.job.is_some()
    }

    /// The numbers of the first and second file among the shown `files`: the picked ones
    /// while they are shown, else the first shown ones that are not the other side;
    /// `None` for fewer than two.
    pub(super) fn selected(&self, files: &[PlotFile<'_>]) -> Option<[u64; 2]> {
        if files.len() < 2 {
            return None;
        }
        let numbers = || files.iter().map(|f| f.file.number());
        let [first, second] = self
            .picked
            .map(|pick| pick.and_then(|picked| number_now(files, picked)));
        // An empty side takes the first shown file that is not the other side.
        let first = first.or_else(|| numbers().find(|&n| Some(n) != second))?;
        let second = second.or_else(|| numbers().find(|&n| n != first))?;
        Some([first, second])
    }

    /// Takes the result of the work when it is there, and starts new work when the files
    /// are not those of the result.
    fn update(&mut self, ctx: &egui::Context, files: &[PlotFile<'_>], key: Key) {
        if let Some((of, job)) = &mut self.job {
            match job.poll() {
                Polled::Running => (),
                Polled::Done(outcome) => {
                    self.outcome = Some((*of, outcome));
                    self.version += 1;
                    self.job = None;
                }
                Polled::Failed => {
                    self.failed = Some(*of);
                    self.job = None;
                }
            }
        }
        // A file can get another name while its number stays.
        if let Some(((numbers, _), outcome)) = &mut self.outcome {
            for (number, name) in numbers.iter().zip(&mut outcome.names) {
                let shown = files.iter().find(|f| f.file.number() == *number);
                if let Some(shown) = shown {
                    shown.file.name().clone_into(name);
                }
            }
        }
        let has = |of: Option<Key>| of == Some(key);
        let held = has(self.outcome.as_ref().map(|(of, _)| *of));
        if held {
            // The numbers on screen are good: no text of a failed run stays beside them.
            self.failed = None;
        }
        if held || has(self.failed) {
            self.job = None;
        } else if !has(self.job.as_ref().map(|(of, _)| *of)) {
            // The text of a run that failed is about other choices.
            self.failed = None;
            let of = |number| files.iter().find(|f| f.file.number() == number);
            let ([first, second], about_mean) = key;
            let (Some(first), Some(second)) = (of(first), of(second)) else {
                return;
            };
            // The series of a file is shared with the work, which walks over it there.
            let inputs = [first, second].map(|f| {
                let series = about_mean.then(|| f.file.shared_series());
                (Input::of(f.file.file()), series)
            });
            let names = [first, second].map(|f| f.file.name().to_owned());
            let wake = ctx.clone();
            let job = Job::start(
                "plot-difference",
                move |progress| {
                    let inputs = inputs.map(|(places, series)| {
                        series.map_or(places, |series| about_own_mean(&series))
                    });
                    let mut result = difference(&inputs[0], &inputs[1], progress);
                    // The files need no common base station about their own means.
                    if let Some(result) = &mut result {
                        result.vectors &= !about_mean;
                    }
                    let extent = result
                        .as_ref()
                        .map_or([0.0; 2], |d| extent_of_offsets(&d.values[0], &d.values[1]));
                    Outcome {
                        names,
                        about_mean,
                        result,
                        extent,
                    }
                },
                move || wake.request_repaint(),
            );
            self.job = Some((key, job));
        }
    }

    /// The tabs and the two lists with their button.
    fn head(&mut self, ui: &mut egui::Ui, files: &[PlotFile<'_>], tab: &mut Tab) {
        let selected = self.selected(files);
        ui.horizontal_wrapped(|ui| {
            tabs(ui, tab);
            let Some(selected) = selected else {
                return;
            };
            for (side, label) in ["First", "Second"].into_iter().enumerate() {
                let chosen = files.iter().find(|f| f.file.number() == selected[side]);
                keep_together(ui, label, |ui| {
                    let word = ui.label(label);
                    let list = egui::ComboBox::from_id_salt(("plots_difference", side))
                        .selected_text(chosen.map_or("", |f| f.file.name()))
                        .show_ui(ui, |ui| {
                            for plotted in files {
                                let number = plotted.file.number();
                                let picked = number == selected[side];
                                if ui.selectable_label(picked, plotted.file.name()).clicked() {
                                    self.picked = selected.map(Some);
                                    self.picked[side] = Some(number);
                                }
                            }
                        });
                    [word, list.response]
                });
            }
            if ui.button("Swap").clicked() {
                self.picked = [Some(selected[1]), Some(selected[0])];
            }
            let chosen = RELATIVE_TO[usize::from(self.about_mean)].1;
            keep_together(ui, "relative", |ui| {
                let word = ui.label("Relative to");
                let list = egui::ComboBox::from_id_salt("plots_difference_relative")
                    .selected_text(chosen)
                    .show_ui(ui, |ui| {
                        for (choice, text) in RELATIVE_TO {
                            ui.selectable_value(&mut self.about_mean, choice, text);
                        }
                    });
                [word, list.response]
            });
            if self.job.is_some() {
                ui.weak("computing");
            }
            if self.failed.is_some() {
                ui.label(FAILED_TEXT);
            }
        });
    }
}

/// The title of a plot.
fn title(axis: &str, [first, second]: [&str; 2]) -> String {
    format!("{axis}, {first} minus {second}")
}

/// The title of a plot with the names cut in the middle, when it is wider than `room`;
/// `width` gives the width of a text. A short name leaves its room to the other one.
fn title_in(axis: &str, names: [&str; 2], room: f32, width: impl Fn(&str) -> f32) -> String {
    let left = room - width(&title(axis, ["", ""]));
    let [first, second] = names.map(&width);
    let cut = |name: &str, other: f32| {
        let most = left - other.min(left / 2.0);
        cut_middle(name, |text| width(text) <= most)
    };
    title(axis, [&cut(names[0], second), &cut(names[1], first)])
}

/// The lines of text of a result that has no pairs.
fn without_pairs(ui: &mut egui::Ui, outcome: &Outcome) {
    let Some(result) = &outcome.result else {
        ui.label(NO_PLACE_TEXT);
        return;
    };
    ui.label(NO_MOMENT_TEXT);
    for (name, [first, last]) in outcome.names.iter().zip(result.spans) {
        let (first, last) = (full_text(first), full_text(last));
        ui.label(format!("{name}: {first} to {last}"));
    }
}

/// The lines of text below the plots.
fn below(ui: &mut egui::Ui, names: &[String; 2], result: &Differences, about_mean: bool) {
    let largest = result.largest_apart_s * MILLISECONDS;
    ui.label(format!(
        "{} of {} moments are in both files. Largest time distance: {largest:.0} ms.",
        result.times.len(),
        result.fewer
    ));
    if about_mean {
        ui.label(MEAN_TEXT);
    }
    if result.vectors {
        ui.label(VECTORS_TEXT);
    }
    if let Some(lost) = result.no_up {
        let above = &names[usize::from(lost == NoUp::Reference)];
        ui.label(format!(
            "{above}: heights above the geoid, no Up here. East and north can move by up \
             to 2 cm for each km from the reference."
        ));
    }
}

impl PlotsView {
    pub(super) fn difference_tab(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        (axis, range): (Axis, [f64; 2]),
    ) {
        self.difference.head(ui, files, &mut self.tab);
        let Some(selected) = self.difference.selected(files) else {
            ui.label(ONE_FILE_TEXT);
            return;
        };
        let key = (selected, self.difference.about_mean);
        self.difference.update(ui.ctx(), files, key);
        // The result stands aside while the view draws from it.
        let Some((of, outcome)) = self.difference.outcome.take() else {
            return;
        };
        match &outcome.result {
            Some(result) if !result.times.is_empty() => {
                let shown = (of.0, &outcome, result);
                self.plot_difference(ui, files, shown, (axis, range));
            }
            _ => without_pairs(ui, &outcome),
        }
        self.difference.outcome = Some((of, outcome));
    }

    /// The strips, the three plots, the ground plot and the table of a result.
    fn plot_difference(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        (of, outcome, result): ([u64; 2], &Outcome, &Differences),
        (axis, range): (Axis, [f64; 2]),
    ) {
        let (names, extent) = (&outcome.names, outcome.extent);
        // The files of the result that are still shown, in its order.
        let strips: Vec<PlotFile<'_>> = of
            .iter()
            .filter_map(|&number| files.iter().find(|f| f.file.number() == number))
            .map(|f| PlotFile {
                file: f.file,
                mark: f.mark,
                color: f.color,
            })
            .collect();
        let shift = result.midnight - axis.origin;
        let pointed = self.pointed(files);
        // The pair of the epoch that the first file has at the cursor. Only the two files
        // are asked: the moment of the list may be that of a third, faster one.
        let pair = self.pointed(&strips).and_then(|of_two| {
            let place = strips.iter().position(|f| f.file.number() == of[0])?;
            let series = strips[place].file.series();
            let at = series.midnight - result.midnight + series.times[of_two.epochs[place]?];
            let i = cursor::nearest(&result.times, at)?;
            let same = compare::longest_apart(None, None, 0.0);
            ((result.times[i] - at).abs() <= same).then_some(i)
        });
        layout(ui, (true, true, strips.len()), &mut |ui, part| match part {
            Part::Plots(height) => {
                let size = egui::vec2(ui.available_width(), super::strip::height(strips.len()));
                let (area, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                self.lines_of_difference(ui, result, (shift, range), ui.available_width());
                let mut x = [area.left() + super::Y_AXIS_WIDTH, area.right()];
                for (index, name) in AXES.iter().enumerate() {
                    let at = pair
                        .map(|i| (shift + result.times[i], result.values[index][i]))
                        .filter(|at| at.1.is_finite());
                    // The pointer snaps to the epochs of these two files only.
                    let frame = self.difference_plot(
                        ui,
                        &strips,
                        (index, name, names),
                        (axis, range, height),
                        (pointed.as_ref(), at),
                    );
                    if let Some(frame) = frame.filter(|_| index == 0) {
                        x = [frame.left(), frame.right()];
                    }
                }
                self.strips
                    .paint(ui, &strips, (area, x), axis.origin, range);
            }
            Part::Below => {
                if let Some(pointed) = &pointed {
                    self.pointed_text(ui, files, pointed);
                }
                below(ui, names, result, outcome.about_mean);
            }
            Part::Side => {
                self.ground_of_difference(ui, files, result, (shift, range, extent), pair);
                let numbers = Numbers {
                    epochs: result.times.len(),
                    fix_percent: 0.0,
                    summary: result.summary,
                };
                table::show_difference(ui, &numbers);
            }
        });
    }

    /// Makes the lines of the three plots, when they are not the kept ones.
    fn lines_of_difference(
        &mut self,
        ui: &egui::Ui,
        result: &Differences,
        (shift, range): (f64, [f64; 2]),
        width: f32,
    ) {
        let tab = &mut self.difference;
        let key = DrawKey {
            version: tab.version,
            range,
            width: width as usize,
        };
        if tab.drawn.as_ref().is_some_and(|(of, _)| *of == key) {
            return;
        }
        ui.ctx().request_repaint();
        let count = column_count(width, 1, 1);
        let own = range.map(|t| t - shift);
        let drawn = std::array::from_fn(|axis| {
            let values = &result.values[axis];
            let mut pieces = columns(&result.times, values, own, count, &result.gaps);
            for point in pieces.iter_mut().flatten() {
                point.x += shift;
            }
            Drawn {
                marks: marks(&pieces, range, count),
                pieces,
            }
        });
        tab.drawn = Some((key, drawn));
    }

    fn difference_plot(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        (index, name, names): (usize, &str, &[String; 2]),
        (axis, range, height): (Axis, [f64; 2], f32),
        (pointed, at): (Option<&Pointed>, Option<(f64, f64)>),
    ) -> Option<egui::Rect> {
        let (_, drawn) = self.difference.drawn.as_ref()?;
        let one = &drawn[index];
        let as_drawing = super::Drawing {
            pieces: one.pieces.clone(),
            ..Default::default()
        };
        let both = [names[0].as_str(), names[1].as_str()];
        let title = title(name, both);
        let spec = Spec {
            id: ("difference_plot", index),
            label: name,
            height,
            lowest: index + 1 == AXES.len(),
            axis,
            range,
            y: y_range(std::iter::once(&as_drawing), range),
            whole: false,
            cursor: pointed.map(|pointed| pointed.time - axis.origin),
        };
        let color = ui.visuals().text_color();
        let shown = time_plot::show(ui, &spec, |plot_ui| {
            for piece in &one.pieces {
                let points = PlotPoints::Borrowed(piece.as_slice());
                plot_ui.line(Line::new(title.as_str(), points).color(color));
            }
            if !one.marks.is_empty() {
                let points = PlotPoints::Borrowed(one.marks.as_slice());
                let marks = Points::new(title.as_str(), points).shape(MarkerShape::Circle);
                plot_ui.points(marks.radius(MARK_RADIUS).color(color));
            }
            if let Some((time, value)) = at {
                pointer::point(plot_ui, MarkerShape::Circle, [time, value], color);
            }
        });
        let painter = ui.painter_at(shown.frame);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let corner = shown.frame.left_top() + egui::vec2(6.0, 6.0);
        let value = at.map(|(_, value)| (Sign::Line(color), number_text(value, 3)));
        let end = pointer::values(ui, shown.frame, value.as_slice());
        let painted = title_in(name, both, end - corner.x, |text| {
            let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), color);
            galley.size().x
        });
        painter.text(corner, egui::Align2::LEFT_TOP, painted, font, color);
        self.take(ui.ctx(), &shown, files);
        Some(shown.frame)
    }

    /// The ground plot of the differences: the cross stands at zero.
    fn ground_of_difference(
        &mut self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        result: &Differences,
        (shift, range, extent): (f64, [f64; 2], [f64; 2]),
        pair: Option<usize>,
    ) {
        let tab = &mut self.difference;
        let side = ui.available_width().min(SCATTER_SIDE);
        let half = scatter::half_of(extent[usize::from(tab.all_points)]);
        let key = (tab.version, range, side, half);
        if !tab.ground.as_ref().is_some_and(|(of, _)| *of == key) {
            let kinds = vec![SolutionKind::Fix; result.times.len()];
            let cloud = Cloud {
                times: &result.times,
                east: &result.values[0],
                north: &result.values[1],
                kinds: &kinds,
                shift,
            };
            let drawn = scatter::marks(&[Some(cloud)], range, half, side, false);
            tab.ground = Some((key, drawn));
        }
        let Some((_, drawn)) = &tab.ground else {
            return;
        };
        // The marks of the differences have the colour of the lines.
        let one = [PlotFile {
            file: files[0].file,
            mark: files[0].mark,
            color: ui.visuals().text_color(),
        }];
        let at: Vec<(usize, [f64; 2])> = pair
            .map(|i| (0, [result.values[0][i], result.values[1][i]]))
            .into_iter()
            .collect();
        if scatter::paint(ui, &one, drawn, half, (side, false), &at) {
            tab.all_points = true;
            ui.ctx().request_repaint();
        }
        if drawn.outside > 0 {
            ui.label(scatter::outside_text(drawn.outside));
        }
    }
}
