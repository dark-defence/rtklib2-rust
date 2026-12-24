//! The cursor in the plots: which epoch of each file is of its moment, the values at the
//! top right of a plot, the text below the plots and what a time plot tells the view.

use eframe::egui;
use egui_plot::{MarkerShape, PlotPoints, PlotUi, Points};
use rtklib2_core::time::Time;

use super::time_plot::Shown;
use super::{MARK_RADIUS, PlotFile, PlotsView};
use crate::compare;
use crate::cursor::{self, Epochs, FileEpochs};
use crate::layers::{Mark, kind_name, paint_mark};

/// The moment of the cursor, and for each shown file the index of its epoch of that
/// moment.
pub(super) use crate::cursor::Moment as Pointed;

/// The room of a value at the top right of a plot, and of its mark, in points.
const VALUE_ROOM: f32 = 6.0;
const VALUE_MARK_RADIUS: f32 = 5.0;

/// The factor of the radius of the mark at the cursor on a line.
const POINTED_FACTOR: f32 = 2.0;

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

fn as_epochs<'a>(layers: &'a [FileEpochs<'_>]) -> Vec<&'a dyn Epochs> {
    layers.iter().map(|layer| layer as &dyn Epochs).collect()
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

    /// The shown files as layers of epochs.
    fn layers<'a>(&mut self, files: &[PlotFile<'a>]) -> Vec<FileEpochs<'a>> {
        files
            .iter()
            .map(|plotted| {
                let step_s = self.step_of(plotted);
                let series = plotted.file.series();
                FileEpochs {
                    midnight: series.midnight,
                    times: &series.times,
                    step_s,
                }
            })
            .collect()
    }

    /// The moment of the cursor and the epochs of it; `None` when there is no cursor or
    /// its moment is outside the times of all shown files.
    pub(super) fn pointed(&mut self, files: &[PlotFile<'_>]) -> Option<Pointed> {
        let at = self.cursor.at()?;
        let layers = self.layers(files);
        cursor::moment(&as_epochs(&layers), at)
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
        let layers = self.layers(files);
        if let Some(epoch) = cursor::snap(&as_epochs(&layers), origin + at)
            && self.cursor.keep(epoch)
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
