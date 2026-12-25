//! The strips above the plots: for each shown file one line with the worst kind of
//! solution of each pixel column, on the time axis of the plots.

use eframe::egui;
use rtklib2_core::time::Time;

use super::PlotFile;
use crate::layers::{cut_middle, paint_mark};
use crate::panels::kind_color;
use crate::series::strip;
use crate::track::SolutionKind;

/// The most files that have a strip.
const FILES_MAX: usize = 12;

/// Height of the strips of up to [`FILES_IN_FULL`] files, the least height, and the room
/// between two strips, in points.
const HEIGHT: f32 = 10.0;
const HEIGHT_MIN: f32 = 4.0;
const SPACING: f32 = 2.0;
const FILES_IN_FULL: usize = 6;

/// The room of the mark left of a name, in points.
const MARK_WIDTH: f32 = 12.0;

/// The room of the line that says that files have no strip, in points.
const REST_HEIGHT: f32 = 16.0;

/// Height of one strip of `count` files.
fn line_height(count: usize) -> f32 {
    let count = count.min(FILES_MAX);
    (HEIGHT * FILES_IN_FULL as f32 / count.max(FILES_IN_FULL) as f32).max(HEIGHT_MIN)
}

/// Height of all strips of `count` files.
pub(super) fn height(count: usize) -> f32 {
    let lines = count.min(FILES_MAX) as f32;
    let rest = if count > FILES_MAX { REST_HEIGHT } else { 0.0 };
    lines * (line_height(count) + SPACING) + rest
}

/// What the columns were made for.
#[derive(PartialEq)]
struct Key {
    numbers: Vec<u64>,
    range: [f64; 2],
    columns: usize,
}

/// The columns of the last frame.
#[derive(Default)]
pub(super) struct Strips {
    key: Option<Key>,
    /// For each file, the worst kind of each column.
    pub(super) lines: Vec<Vec<Option<SolutionKind>>>,
}

impl Strips {
    fn prepare(&mut self, files: &[PlotFile<'_>], origin: Time, range: [f64; 2], columns: usize) {
        let key = Key {
            numbers: files.iter().map(|f| f.file.number()).collect(),
            range,
            columns,
        };
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.lines = files
            .iter()
            .take(FILES_MAX)
            .map(|plotted| {
                let series = plotted.file.series();
                let shift = series.midnight - origin;
                let own = range.map(|t| t - shift);
                strip(&series.times, &series.kinds, own, columns, &series.gaps)
            })
            .collect();
        self.key = Some(key);
    }

    /// Paints the strips into `area`, whose time axis goes from `x[0]` to `x[1]`; the
    /// names stand left of it.
    pub(super) fn paint(
        &mut self,
        ui: &egui::Ui,
        files: &[PlotFile<'_>],
        (area, x): (egui::Rect, [f32; 2]),
        origin: Time,
        range: [f64; 2],
    ) {
        let width = (x[1] - x[0]).max(0.0);
        self.prepare(files, origin, range, width as usize);
        let height = line_height(files.len());
        let dark = ui.visuals().dark_mode;
        let text_color = ui.visuals().weak_text_color();
        let names = egui::Rect::from_min_max(area.min, egui::pos2(x[0] - SPACING, area.bottom()));
        let painter = ui.painter();
        let mut top = area.top();
        for (plotted, line) in files.iter().zip(&self.lines) {
            let font = egui::FontId::proportional(height.min(HEIGHT) + 1.0);
            let layout = |text| painter.layout_no_wrap(text, font.clone(), text_color);
            let room = names.width() - MARK_WIDTH;
            let fits = |text: &str| layout(text.to_owned()).size().x <= room;
            let galley = layout(cut_middle(plotted.file.name(), fits));
            let at = egui::pos2(
                area.left() + MARK_WIDTH,
                top + (height - galley.size().y) / 2.0,
            );
            let clipped = painter.with_clip_rect(area);
            clipped.galley(at, galley, text_color);
            let mark = egui::pos2(area.left() + MARK_WIDTH / 2.0, top + height / 2.0);
            let radius = height.min(HEIGHT) / 2.0;
            paint_mark(&clipped, mark, radius, plotted.mark, plotted.color);
            let line_area = egui::Rect::from_min_size(
                egui::pos2(area.left(), top),
                egui::vec2(names.width(), height),
            );
            let id = ui.scope_id().with(("plots_strip", plotted.file.number()));
            ui.interact(line_area, id, egui::Sense::hover())
                .on_hover_text(plotted.file.name());
            let column_width = width / line.len().max(1) as f32;
            let mut from = 0;
            for run in line.chunk_by(|a, b| a == b) {
                if let Some(kind) = run[0] {
                    let left = x[0] + from as f32 * column_width;
                    let size = egui::vec2(run.len() as f32 * column_width, height);
                    let rect = egui::Rect::from_min_size(egui::pos2(left, top), size);
                    painter.rect_filled(rect, 0.0, kind_color(kind, dark));
                }
                from += run.len();
            }
            top += height + SPACING;
        }
        if files.len() > FILES_MAX {
            painter.text(
                egui::pos2(area.left(), top),
                egui::Align2::LEFT_TOP,
                format!("{} more files have no strip.", files.len() - FILES_MAX),
                egui::TextStyle::Small.resolve(ui.style()),
                text_color,
            );
        }
    }
}
