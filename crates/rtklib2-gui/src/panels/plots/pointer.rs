//! The cursor in the plots: which epoch of each file is of its moment, the values at the
//! top right of a plot, the text below the plots and what a time plot tells the view.

use eframe::egui;
use egui_plot::{MarkerShape, PlotPoints, PlotUi, Points};
use rtklib2_core::time::Time;

use super::time_plot::Shown;
use super::{MARK_RADIUS, PlotFile, PlotsView};
use crate::compare;
use crate::cursor;
use crate::layers::{Mark, kind_name, paint_mark};
use crate::series::difference::LONGEST_APART_S;

/// The room of a value at the top right of a plot, and of its mark, in points.
const VALUE_ROOM: f32 = 6.0;
const VALUE_MARK_RADIUS: f32 = 5.0;

/// The factor of the radius of the mark at the cursor on a line.
const POINTED_FACTOR: f32 = 2.0;

/// The moment of the cursor, and for each shown file the index of its epoch of that
/// moment.
pub(super) struct Pointed {
    pub(super) time: Time,
    pub(super) epochs: Vec<Option<usize>>,
}

/// What stands before a value.
#[derive(Clone, Copy)]
pub(super) enum Sign {
    File(Mark, egui::Color32),
    Line(egui::Color32),
}

/// The text of a moment, to 0.1 s.
pub(super) fn moment_text(time: Time) -> String {
    format!("{} GPST", time.format(1).replace('/', "-"))
}

/// The mark of the cursor on a line.
pub(super) fn point(
    plot_ui: &mut PlotUi<'_>,
    shape: MarkerShape,
    at: [f64; 2],
    color: egui::Color32,
) {
    if at[1].is_finite() {
        let points = Points::new("", PlotPoints::from(vec![at]));
        plot_ui.points(
            points
                .shape(shape)
                .radius(MARK_RADIUS * POINTED_FACTOR)
                .color(color),
        );
    }
}

/// Writes the values of the cursor at the top right of `frame`, the first one leftmost.
pub(super) fn values(ui: &egui::Ui, frame: egui::Rect, values: &[(Sign, String)]) {
    let painter = ui.painter_at(frame);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = ui.visuals().text_color();
    let mut right = frame.right() - VALUE_ROOM;
    let top = frame.top() + VALUE_ROOM;
    for (sign, value) in values.iter().rev() {
        let text = painter.layout_no_wrap(value.clone(), font.clone(), color);
        let at = egui::pos2(right - text.size().x, top);
        let middle = egui::pos2(
            at.x - VALUE_ROOM - VALUE_MARK_RADIUS,
            top + text.size().y / 2.0,
        );
        right = middle.x - VALUE_MARK_RADIUS - VALUE_ROOM * 2.0;
        painter.galley(at, text, color);
        match *sign {
            Sign::File(mark, color) => {
                paint_mark(&painter, middle, VALUE_MARK_RADIUS, mark, color);
            }
            Sign::Line(color) => {
                let half = egui::vec2(VALUE_MARK_RADIUS * 1.5, 0.0);
                let stroke = egui::Stroke::new(3.0, color);
                painter.line_segment([middle - half, middle + half], stroke);
            }
        }
    }
}

impl PlotsView {
    /// The usual step of the file, counted once.
    fn step_of(&mut self, plotted: &PlotFile<'_>) -> Option<f64> {
        let number = plotted.file.number();
        if let Some(&(_, step)) = self.steps.iter().find(|(of, _)| *of == number) {
            return step;
        }
        let step = compare::usual_step(&plotted.file.series().times);
        self.steps.push((number, step));
        step
    }

    /// The moment of the cursor and the epochs of it; `None` when there is no cursor or
    /// its moment is outside the times of all shown files.
    pub(super) fn pointed(&mut self, files: &[PlotFile<'_>]) -> Option<Pointed> {
        let time = self.cursor.at()?;
        // The distance of the moment to each epoch of a file that is nearest to it.
        let nearest: Vec<Option<(usize, f64, bool)>> = files
            .iter()
            .map(|plotted| {
                let series = plotted.file.series();
                let at = time - series.midnight;
                let i = cursor::nearest(&series.times, at)?;
                let slack = compare::longest_apart(None, None, 0.0);
                let inside = at >= series.times[0] - slack
                    && at <= series.times[series.times.len() - 1] + slack;
                Some((i, (series.times[i] - at).abs(), inside))
            })
            .collect();
        if !nearest.iter().flatten().any(|&(_, _, inside)| inside) {
            return None;
        }
        let steps: Vec<Option<f64>> = files.iter().map(|f| self.step_of(f)).collect();
        // The file that has the epoch of the moment, when it is still shown.
        let slack = compare::longest_apart(None, None, 0.0);
        let owner = nearest
            .iter()
            .position(|n| n.is_some_and(|(_, apart, _)| apart <= slack));
        let epochs = nearest
            .iter()
            .zip(&steps)
            .map(|(found, &step)| {
                let other = owner.map_or(step, |owner| steps[owner]);
                let longest = compare::longest_apart(step, other, LONGEST_APART_S);
                found
                    .filter(|&(_, apart, _)| apart <= longest)
                    .map(|(i, ..)| i)
            })
            .collect();
        Some(Pointed { time, epochs })
    }

    /// Takes what the user did with a time plot: the range of time and the moment under
    /// the pointer, which becomes the nearest epoch of the shown files.
    pub(super) fn take(&mut self, ctx: &egui::Context, shown: &Shown, files: &[PlotFile<'_>]) {
        if let Some(range) = shown.range {
            self.range = range;
            ctx.request_repaint();
        }
        let (Some(at), Some(origin)) = (shown.pointer, self.origin) else {
            return;
        };
        let all = files.iter().map(|plotted| {
            let series = plotted.file.series();
            (series.midnight, series.times.as_slice())
        });
        if let Some(epoch) = cursor::snap(all, origin + at)
            && self.cursor.set(epoch)
        {
            ctx.request_repaint();
        }
    }

    /// The moment of the cursor and the type of solution of each file at it.
    pub(super) fn pointed_text(
        &self,
        ui: &mut egui::Ui,
        files: &[PlotFile<'_>],
        pointed: &Pointed,
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.label(moment_text(pointed.time));
            for (plotted, epoch) in files.iter().zip(&pointed.epochs) {
                if let Some(i) = *epoch {
                    let kind = plotted.file.series().kinds[i];
                    ui.label(format!("{}: {}", plotted.file.name(), kind_name(kind)));
                }
            }
        });
    }
}
