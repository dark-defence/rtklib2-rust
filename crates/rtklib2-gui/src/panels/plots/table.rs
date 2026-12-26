//! The table of numbers: one column for each shown file, computed from the whole file.

use eframe::egui;

use super::PlotFile;
use super::position::{Numbers, Position};
use crate::layers::{cut_middle, paint_mark};
use crate::panels::number_text;
use crate::recording::TRACK_TAILS;

const NONE_TEXT: &str = "none";

/// The width that the names of the rows take, the least width of the name of a file, and
/// the most files whose names share the width, in points.
const ROW_NAMES_WIDTH: f32 = 110.0;
const NAME_WIDTH_MIN: f32 = 50.0;
const FILES_IN_VIEW: usize = 4;

/// The room of the mark left of a name, in points.
const MARK_WIDTH: f32 = 24.0;

/// The half size of the mark in the head of a column, in points.
const MARK_RADIUS: f32 = 5.0;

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
    number_text(value, 4)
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

/// The lines of the name in the head of a column, each as wide as `fits` allows. A name
/// breaks at blanks only. The word of [`TRACK_TAILS`] at its end stays whole on the lines
/// below what is before it; that part, or a word that is too wide, is cut in its middle.
fn head_lines(name: &str, fits: impl Fn(&str) -> bool) -> Vec<String> {
    if fits(name) {
        return vec![name.to_owned()];
    }
    let parts = TRACK_TAILS
        .iter()
        .find_map(|&tail| Some((name.strip_suffix(tail)?, tail)));
    let (mut lines, words, cut) = match parts {
        Some((head, tail)) => {
            let head = cut_middle(&format!("{head},"), &fits);
            (vec![head, String::new()], &tail[", ".len()..], false)
        }
        None => (vec![String::new()], name, true),
    };
    for word in words.split(' ') {
        let line = lines.last_mut().expect("a line");
        let joined = format!("{line} {word}");
        let word = if cut {
            cut_middle(word, &fits)
        } else {
            word.to_owned()
        };
        if line.is_empty() {
            *line = word;
        } else if fits(&joined) {
            *line = joined;
        } else {
            lines.push(word);
        }
    }
    lines
}

/// The head of the column of a file: its mark and its name, whose first line stands beside
/// the mark. The whole name shows on the pointer.
fn head_cell(ui: &mut egui::Ui, plotted: &PlotFile<'_>, name_width: f32) {
    let name = plotted.file.name();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = ui.visuals().text_color();
    let painter = ui.painter().clone();
    let layout = |text: String| painter.layout(text, font.clone(), color, f32::INFINITY);
    let lines = head_lines(name, |text| layout(text.to_owned()).size().x <= name_width);
    let first = layout(lines[0].clone());
    let rest = (lines.len() > 1).then(|| layout(lines[1..].join("\n")));
    let indent = 2.0 * MARK_RADIUS + ui.spacing().item_spacing.x;
    let below = rest.as_ref().map_or(egui::Vec2::ZERO, |rest| rest.size());
    let width = (indent + first.size().x).max(below.x);
    let size = egui::vec2(width, first.size().y + below.y);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let middle = rect.left_top() + egui::vec2(MARK_RADIUS, first.size().y / 2.0);
    paint_mark(&painter, middle, MARK_RADIUS, plotted.mark, plotted.color);
    let under = rect.left_top() + egui::vec2(0.0, first.size().y);
    painter.galley(rect.left_top() + egui::vec2(indent, 0.0), first, color);
    if let Some(rest) = rest {
        painter.galley(under, rest, color);
    }
    response.on_hover_text(name);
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
                    head_cell(ui, plotted, name_width);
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

#[cfg(test)]
mod tests {
    use super::head_lines;

    #[test]
    fn a_name_breaks_at_blanks_and_keeps_its_tail() {
        let lines = |name: &str| head_lines(name, |text| text.chars().count() <= 9);
        assert_eq!(lines("short.pos"), ["short.pos"]);
        assert_eq!(lines("a b c d e f"), ["a b c d e", "f"]);
        assert_eq!(lines("log.ubx, processed"), ["log.ubx,", "processed"]);
        assert_eq!(lines("log.ubx, no weight"), ["log.ubx,", "no weight"]);
        let long = lines("station_on_the_roof.ubx, processed");
        assert_eq!(long[1..], ["processed"]);
        assert!(
            long[0].chars().count() <= 9 && long[0].ends_with("bx,"),
            "{long:?}"
        );
        // A word of a tail is never cut, however narrow the column.
        let narrow = head_lines("log.ubx, processed", |text| text.chars().count() <= 5);
        assert_eq!(narrow[1..], ["processed"]);
    }
}
