//! The cursor in the plots: which epoch of each file is of its moment, the values at the
//! top right of a plot, the text below the plots and what a time plot tells the view.

use eframe::egui;
use egui_plot::{MarkerShape, PlotPoints, PlotUi, Points};

use super::time_plot::Shown;
use super::{MARK_RADIUS, PlotFile, PlotsView};
use crate::cursor::{self, Epochs, FileEpochs};
use crate::layers::{Mark, kind_name, paint_mark};
use crate::panels::time_bar::full_text;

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

/// Writes the values of the cursor at the top right of `frame`, the first one leftmost,
/// and returns the right end of the room that is left of them.
pub(super) fn values(ui: &egui::Ui, frame: egui::Rect, values: &[(Sign, String)]) -> f32 {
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
    right
}

fn as_epochs<'a>(layers: &'a [FileEpochs<'_>]) -> Vec<&'a dyn Epochs> {
    layers.iter().map(|layer| layer as &dyn Epochs).collect()
}

impl PlotsView {
    /// The shown files as layers of epochs.
    fn layers<'a>(files: &[PlotFile<'a>]) -> Vec<FileEpochs<'a>> {
        files
            .iter()
            .map(|plotted| {
                let series = plotted.file.series();
                FileEpochs {
                    midnight: series.midnight,
                    times: &series.times,
                    step_s: plotted.file.file().step_s,
                }
            })
            .collect()
    }

    /// The moment of the cursor and the epochs of it; `None` when there is no cursor or
    /// its moment is outside the times of all shown files.
    pub(super) fn pointed(&self, files: &[PlotFile<'_>]) -> Option<Pointed> {
        let at = self.cursor.at()?;
        let layers = Self::layers(files);
        cursor::moment(&as_epochs(&layers), at)
    }

    /// Takes what the user did with a time plot: the range of time, and the moment under
    /// a pointer that moved, which becomes the nearest epoch of `files`. A click keeps
    /// it.
    pub(super) fn take(&mut self, ctx: &egui::Context, shown: &Shown, files: &[PlotFile<'_>]) {
        if let Some(range) = shown.range {
            self.range = range;
            ctx.request_repaint();
        }
        let (Some(at), Some(origin)) = (shown.pointer, self.origin) else {
            return;
        };
        let layers = Self::layers(files);
        let Some(epoch) = cursor::snap(&as_epochs(&layers), origin + at) else {
            return;
        };
        // A pointer that rests leaves the moment to the keys and to Play.
        let place = ctx.input(|input| input.pointer.latest_pos());
        let moved = std::mem::replace(&mut self.pointed_from, place) != place;
        // A double click shows all times again: it takes back what its first click kept.
        let changed = if matches!(shown.range, Some(None)) {
            self.cursor.take_back()
        } else if shown.clicked {
            self.cursor.click(Some(epoch))
        } else {
            moved && self.cursor.point(epoch)
        };
        if changed {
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
            ui.label(full_text(pointed.time));
            for (plotted, epoch) in files.iter().zip(&pointed.epochs) {
                if let Some(i) = *epoch {
                    let kind = plotted.file.series().kinds[i];
                    ui.label(format!("{}: {}", plotted.file.name(), kind_name(kind)));
                }
            }
        });
    }
}
