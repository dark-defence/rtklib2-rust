//! The table of numbers: one column for each shown file, computed from the whole file.

use eframe::egui;

use super::PlotFile;
use super::position::{Numbers, Position};
use crate::layers::paint_mark;

const NONE_TEXT: &str = "none";

/// The width that the names of the rows take, the least width of the name of a file, and
/// the most files whose names share the width, in points.
const ROW_NAMES_WIDTH: f32 = 110.0;
const NAME_WIDTH_MIN: f32 = 50.0;
const FILES_IN_VIEW: usize = 4;

/// The room of the mark left of a name, in points.
const MARK_WIDTH: f32 = 24.0;

const WHOLE_TEXT: &str = "Whole file, not only the times on screen.";

/// The name of each row and the sentence that says what its number is.
pub(super) const ROWS: [(&str, &str); 12] = [
    ("Epochs", "Solution lines of the file that have a place."),
    (
        "Share of fix",
        "Epochs with a fixed solution, of all epochs.",
    ),
    ("Mean E", "Mean east offset from the origin."),
    ("Mean N", "Mean north offset from the origin."),
    ("Mean U", "Mean up offset from the origin."),
    (
        "Std E",
        "Spread of east about its mean, with the divisor n - 1.",
    ),
    (
        "Std N",
        "Spread of north about its mean, with the divisor n - 1.",
    ),
    (
        "Std U",
        "Spread of up about its mean, with the divisor n - 1.",
    ),
    ("RMS E", "Root of the mean square of east about the origin."),
    (
        "RMS N",
        "Root of the mean square of north about the origin.",
    ),
    ("RMS U", "Root of the mean square of up about the origin."),
    (
        "Horizontal 95%",
        "95 of 100 epochs are no farther from the origin on the ground than this.",
    ),
];

/// A number in m with 4 decimals; `none` for no number.
fn meters(value: Option<f64>) -> String {
    let Some(value) = value.filter(|v| v.is_finite()) else {
        return NONE_TEXT.to_owned();
    };
    let text = format!("{value:.4}");
    // A value that rounds to zero has no sign.
    match text.strip_prefix('-') {
        Some(rest) if rest.chars().all(|c| c == '0' || c == '.') => rest.to_owned(),
        _ => text,
    }
}

/// The texts of a column, in the order of [`ROWS`].
pub(super) fn column(numbers: &Numbers) -> [String; ROWS.len()] {
    let summary = numbers.summary;
    let of = |axis: usize, values: Option<[f64; 3]>| meters(values.map(|v| v[axis]));
    let mean = summary.map(|s| s.mean);
    let std = summary.and_then(|s| s.std_dev);
    let rms = summary.map(|s| s.rms);
    [
        numbers.epochs.to_string(),
        format!("{:.1} %", numbers.fix_percent),
        of(0, mean),
        of(1, mean),
        of(2, mean),
        of(0, std),
        of(1, std),
        of(2, std),
        of(0, rms),
        of(1, rms),
        of(2, rms),
        meters(summary.map(|s| s.horizontal_95)),
    ]
}

/// The rows of [`ROWS`] that a difference has, after its number of pairs.
const DIFFERENCE_FROM: usize = 2;

/// Draws the table of a difference: one column.
pub(super) fn show_difference(ui: &mut egui::Ui, numbers: &Numbers) {
    let column = column(numbers);
    egui::Grid::new("plots_difference_numbers").show(ui, |ui| {
        ui.weak("metres");
        ui.label("difference");
        ui.end_row();
        ui.weak("Pairs")
            .on_hover_text("Moments that both files have.");
        ui.label(&column[0]);
        ui.end_row();
        for (row, (name, rule)) in ROWS.iter().enumerate().skip(DIFFERENCE_FROM) {
            ui.weak(*name).on_hover_text(*rule);
            ui.label(&column[row]);
            ui.end_row();
        }
    });
}

/// Draws the table; it scrolls sideways when the files do not fit.
pub(super) fn show(ui: &mut egui::Ui, files: &[PlotFile<'_>], position: &Position) {
    let columns: Vec<Option<[String; ROWS.len()]>> = files
        .iter()
        .map(|plotted| {
            let entry = position.entry(plotted.file.number());
            entry.map(|entry| column(&entry.numbers))
        })
        .collect();
    let shared = files.len().clamp(1, FILES_IN_VIEW) as f32;
    let free = (ui.available_width() - ROW_NAMES_WIDTH) / shared;
    let name_width = (free - MARK_WIDTH).max(NAME_WIDTH_MIN);
    egui::ScrollArea::horizontal()
        .id_salt("plots_table")
        .show(ui, |ui| {
            egui::Grid::new("plots_numbers").show(ui, |ui| {
                ui.weak("metres");
                for plotted in files {
                    ui.horizontal(|ui| {
                        let size = egui::Vec2::splat(10.0);
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        let painter = ui.painter();
                        paint_mark(painter, rect.center(), 5.0, plotted.mark, plotted.color);
                        ui.scope(|ui| {
                            ui.set_max_width(name_width);
                            let name = plotted.file.name();
                            ui.add(egui::Label::new(name).wrap());
                        });
                    });
                }
                ui.end_row();
                for (row, (name, rule)) in ROWS.iter().enumerate() {
                    ui.weak(*name).on_hover_text(*rule);
                    for column in &columns {
                        let text = column.as_ref().map_or("", |column| &column[row]);
                        ui.label(text);
                    }
                    ui.end_row();
                }
            });
        });
    ui.weak(WHOLE_TEXT);
}
