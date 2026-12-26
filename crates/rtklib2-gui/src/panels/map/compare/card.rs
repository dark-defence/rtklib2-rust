//! The card of the comparison at the top right of the map: the reference, what is
//! drawn, and a row of numbers for each shown track.

use eframe::egui;

use super::{Chosen, Compare, Distance, Lines, Referred, Row, Table, number_text};
use crate::estimate::Estimate;
use crate::layers::{cut_middle, kind_name, paint_mark};
use crate::panels::distance_text;
use crate::panels::known_point::BUTTON;
use crate::panels::map::{Colouring, Tracks};

/// The head of the rows: while the time stands at a moment, while Play runs or without
/// a moment, and on a narrow map.
const HEAD_AT_MOMENT: &str = "Metres at this moment";
const HEAD_AT_LAST: &str = "Metres at the last common epoch";
const HEAD_NARROW: &str = "Metres";

/// The texts of rows that have no numbers.
const REFERENCE_TEXT: &str = "reference";
const NO_POSITION_TEXT: &str = "no position at this moment";
const NO_MOMENT_TEXT: &str = "no common moment";
const NONE_TEXT: &str = "none";

/// The known point as the reference of the list.
const POINT_TEXT: &str = "known point";
const POINT_NOTE_TEXT: &str = "Distances to the point that you gave. The program does \
                               not check that point. Own estimate: what each solution \
                               says of itself.";

const ONE_TRACK_TEXT: &str = "Show two tracks to compare them.";
const NOTE_TEXT: &str = "Distances between tracks, not errors: the reference can be wrong \
                         too. Own estimate: what each solution says of itself.";
const UP_HOVER: &str = "The two heights are of different kinds, or one is missing.";
const ESTIMATE_HOVER: &str = "From the standard deviations that the solution gives. The \
                              ellipse holds 95% of the positions when these deviations are \
                              right and the errors follow a normal distribution. Reported: \
                              a number of the receiver, which names no share. Nothing is \
                              tested against a known place.";

/// A map narrower than this has the columns Horizontal, Up and Type alone (points,
/// start value, `untested`).
const NARROW_BELOW: f32 = 700.0;

/// The most of the height of the map that the card covers (start value, `untested`).
const HEIGHT_PART: f32 = 0.6;

/// The widest name of a track in the card, on a wide and on a narrow map (points).
const NAME_WIDTH_WIDE: f32 = 220.0;
const NAME_WIDTH_NARROW: f32 = 160.0;

/// The side of the mark before a name and the space between the columns (points).
const MARK_SIDE: f32 = 12.0;
const COLUMN_GAP: f32 = 10.0;

/// The width of the note under the rows (points).
const NOTE_WIDTH: f32 = 420.0;

/// The inner margins of the card with its frame, which its height leaves to the rows.
const FRAME_HEIGHT: f32 = 16.0;

/// What the card is drawn from.
pub(crate) struct Card<'a, 't> {
    pub(crate) tracks: Tracks<'t>,
    pub(crate) table: Option<&'a Table>,
    pub(crate) colouring: Colouring,
    /// The map looks dark.
    pub(crate) dark: bool,
    /// The N of the lines every N seconds; `None` when the reference gives none.
    pub(crate) every_s: Option<f64>,
}

/// The entry of the list of the lines that draws them every `every_s` seconds.
fn every_text(every_s: Option<f64>) -> String {
    let Some(seconds) = every_s else {
        return "Lines: every N s".to_owned();
    };
    let (count, unit) = match seconds {
        _ if seconds < 60.0 => (seconds, "s"),
        _ if seconds < 3_600.0 => (seconds / 60.0, "min"),
        _ => (seconds / 3_600.0, "h"),
    };
    format!("Lines: every {count} {unit}")
}

/// The estimate as a row says it.
pub(crate) fn estimate_text(estimate: Estimate) -> String {
    match (estimate, estimate.axes()) {
        (_, Some(axes)) => format!(
            "{} x {} (95%)",
            distance_text(axes.major_m),
            distance_text(axes.minor_m)
        ),
        (Estimate::Reported(radius), None) => {
            format!("{} (reported)", distance_text(f64::from(radius)))
        }
        (_, None) => NONE_TEXT.to_owned(),
    }
}

/// The cells of the numbers East, North, Up and Horizontal of a row; `Err` holds the
/// one text that stands over them.
fn numbers(distance: Distance) -> Result<[String; 4], &'static str> {
    match distance {
        Distance::Of { offset, up } => {
            let up = match up {
                true => number_text(offset.up),
                false => NONE_TEXT.to_owned(),
            };
            Ok([
                number_text(offset.east),
                number_text(offset.north),
                up,
                number_text(offset.horizontal()),
            ])
        }
        Distance::Reference => Err(REFERENCE_TEXT),
        Distance::NoPosition => Err(NO_POSITION_TEXT),
        Distance::NoMoment => Err(NO_MOMENT_TEXT),
        Distance::Nothing => Err(""),
    }
}

/// The columns of numbers that a map of this width shows, as places in [`numbers`].
fn columns(narrow: bool) -> &'static [usize] {
    if narrow { &[3, 2] } else { &[0, 1, 2, 3] }
}

/// The names of the columns of [`numbers`].
const NUMBER_NAMES: [&str; 4] = ["East", "North", "Up", "Horizontal"];

/// Draws the card at the top right corner `corner` of the map `view`; returns its box,
/// and whether the button of the known point was pressed.
pub(crate) fn show(
    ui: &egui::Ui,
    view: egui::Rect,
    corner: egui::Pos2,
    card: &Card<'_, '_>,
    compare: &mut Compare,
) -> (egui::Rect, bool) {
    let mut wanted = false;
    let area = egui::Area::new(egui::Id::unique("compare_card"))
        .fixed_pos(corner)
        .pivot(egui::Align2::RIGHT_TOP)
        .movable(false)
        .sense(egui::Sense::CLICK)
        .constrain_to(view);
    let shown = area.show(ui.ctx(), |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            let narrow = view.width() < NARROW_BELOW;
            wanted = content(ui, card, compare, narrow, HEIGHT_PART * view.height());
        });
    });
    (shown.response.rect, wanted)
}

fn content(
    ui: &mut egui::Ui,
    card: &Card<'_, '_>,
    compare: &mut Compare,
    narrow: bool,
    most: f32,
) -> bool {
    let shown = card.tracks.shown;
    let enough = |table: &&Table| table.rows.len() > 1 || table.reference == Referred::Point;
    let Some(table) = card.table.filter(enough) else {
        label(ui, ONE_TRACK_TEXT);
        return ui.button(BUTTON).clicked();
    };
    let top = ui.cursor().top();
    // An area offers its content the size that it had in the frame before, and the rows
    // that scroll take no more than they are offered: offer the whole height.
    ui.set_max_height((most - FRAME_HEIGHT).max(0.0));
    controls(ui, card, table, compare);
    if let Referred::Track(at) = table.reference
        && !table.found
    {
        let name = shown[at].name;
        label(ui, format!("{name} has no position at this moment."));
    }
    // The head stays in view while the rows scroll.
    ui.spacing_mut().item_spacing.x = COLUMN_GAP;
    let layout = layout(ui, card, table, narrow);
    head(ui, card, &layout, narrow, note_of(table.reference));
    let used = ui.cursor().top() - top + FRAME_HEIGHT;
    let mut wanted = false;
    egui::ScrollArea::vertical()
        .max_height((most - used).max(0.0))
        .show(ui, |ui| {
            rows(ui, card, table, &layout, narrow);
            ui.horizontal_top(|ui| {
                wanted = ui.button(BUTTON).clicked();
                if !narrow {
                    ui.scope(|ui| {
                        ui.set_max_width(NOTE_WIDTH - ui.spacing().interact_size.x);
                        let note = egui::Label::new(note_of(table.reference));
                        ui.add(note.selectable(false).wrap());
                    });
                }
            });
        });
    wanted
}

/// The note of a card with this reference.
fn note_of(reference: Referred) -> &'static str {
    match reference {
        Referred::Track(_) => NOTE_TEXT,
        Referred::Point => POINT_NOTE_TEXT,
    }
}

/// The list of the reference, the list of the lines and the box of the ellipses.
fn controls(ui: &mut egui::Ui, card: &Card<'_, '_>, table: &Table, compare: &mut Compare) {
    let shown = card.tracks.shown;
    let point = card.tracks.compared.point.is_some();
    ui.horizontal(|ui| {
        label(ui, "Relative to");
        let chosen = match table.reference {
            Referred::Track(at) => shown[at].name,
            Referred::Point => POINT_TEXT,
        };
        egui::ComboBox::from_id_salt("compare_reference")
            .selected_text(cut(ui, chosen, NAME_WIDTH_NARROW))
            .show_ui(ui, |ui| {
                for (index, one) in shown.iter().enumerate() {
                    let on = table.reference == Referred::Track(index);
                    if ui.selectable_label(on, one.name).clicked() {
                        compare.reference = Some(Chosen::Track(one.track.origin()));
                    }
                }
                let on = table.reference == Referred::Point;
                if point && ui.selectable_label(on, POINT_TEXT).clicked() {
                    compare.reference = Some(Chosen::Point);
                }
            });
        // Lines at every N seconds are about a track alone.
        let to_point = table.reference == Referred::Point;
        let text = |lines| match lines {
            Lines::Off => "Lines: off".to_owned(),
            Lines::Moment => "Lines: this moment".to_owned(),
            Lines::Every => every_text(card.every_s),
        };
        let shown_lines = match compare.lines {
            Lines::Every if to_point => Lines::Moment,
            lines => lines,
        };
        egui::ComboBox::from_id_salt("compare_lines")
            .selected_text(text(shown_lines))
            .show_ui(ui, |ui| {
                for lines in [Lines::Off, Lines::Moment, Lines::Every] {
                    if !(to_point && lines == Lines::Every) {
                        ui.selectable_value(&mut compare.lines, lines, text(lines));
                    }
                }
            });
        ui.checkbox(&mut compare.ellipses, "Ellipses");
    });
}

fn label(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) -> egui::Response {
    ui.add(egui::Label::new(text).selectable(false))
}

/// The width of `text` in the font of the card.
fn width_of(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, egui::Color32::GRAY);
    galley.size().x.ceil()
}

/// `name`, cut in its middle when it is wider than `most`.
fn cut(ui: &egui::Ui, name: &str, most: f32) -> String {
    cut_middle(name, |text| width_of(ui, text) <= most)
}

/// A cell of `width` points with `text` at its left or right side.
fn cell(ui: &mut egui::Ui, width: f32, right: bool, text: &str) -> egui::Response {
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    let layout = match right {
        true => egui::Layout::right_to_left(egui::Align::Center),
        false => egui::Layout::left_to_right(egui::Align::Center),
    };
    let inner = ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_size(size);
        label(ui, text)
    });
    inner.inner
}

/// The texts of one row: the name, the numbers or the text over them, the type and the
/// estimate.
struct Cells {
    name: String,
    numbers: Result<Vec<String>, &'static str>,
    kind: &'static str,
    estimate: String,
}

/// The texts of `row` of the columns that the map has room for.
fn cells(ui: &egui::Ui, card: &Card<'_, '_>, row: &Row, narrow: bool) -> Cells {
    let one = &card.tracks.shown[row.index];
    let most = if narrow {
        NAME_WIDTH_NARROW
    } else {
        NAME_WIDTH_WIDE
    };
    let name = cut(ui, one.name, most);
    let kind = row.kind.map_or("", kind_name);
    let has = row.kind.is_some();
    Cells {
        name: crate::position::with_age(name, row.age_s),
        numbers: numbers(row.distance)
            .map(|all| columns(narrow).iter().map(|&i| all[i].clone()).collect()),
        kind,
        estimate: match has {
            true => estimate_text(row.estimate),
            false => String::new(),
        },
    }
}

/// The texts of the rows and the widths of the columns.
struct Layout {
    all: Vec<Cells>,
    name: f32,
    numbers: Vec<f32>,
    kind: f32,
    estimate: f32,
}

impl Layout {
    /// The width of all columns of numbers, with the space between them.
    fn over(&self) -> f32 {
        spans(&self.numbers)
    }
}

fn spans(widths: &[f32]) -> f32 {
    widths.iter().sum::<f32>() + COLUMN_GAP * (widths.len() as f32 - 1.0)
}

fn layout(ui: &egui::Ui, card: &Card<'_, '_>, table: &Table, narrow: bool) -> Layout {
    let all: Vec<Cells> = table
        .rows
        .iter()
        .map(|row| cells(ui, card, row, narrow))
        .collect();
    let widest = |texts: &mut dyn Iterator<Item = &str>| {
        texts.fold(0f32, |most, text| most.max(width_of(ui, text)))
    };
    // The head column is as wide as the longer of its two texts, so that the card does
    // not move when Play starts.
    let heads: &[&str] = match narrow {
        true => &[HEAD_NARROW],
        false => &[HEAD_AT_MOMENT, HEAD_AT_LAST],
    };
    let names = all.iter().map(|one| one.name.as_str());
    let names = widest(&mut names.into_iter()) + MARK_SIDE + COLUMN_GAP;
    let name_width = names.max(widest(&mut heads.iter().copied()));
    let mut number_widths: Vec<f32> = columns(narrow)
        .iter()
        .enumerate()
        .map(|(column, &number)| {
            let texts = all.iter().filter_map(|one| one.numbers.as_ref().ok());
            let texts = texts.map(|numbers| numbers[column].as_str());
            widest(&mut texts.chain([NUMBER_NAMES[number]]))
        })
        .collect();
    let over = all
        .iter()
        .filter_map(|one| one.numbers.as_ref().err().copied());
    let lack = widest(&mut over.into_iter()) - spans(&number_widths);
    if let Some(last) = number_widths.last_mut() {
        *last += lack.max(0.0);
    }
    let kind_width = widest(&mut all.iter().map(|one| one.kind).chain(["Type"]));
    let estimates = all.iter().map(|one| one.estimate.as_str());
    let estimate_width = widest(&mut estimates.chain(["Own estimate"]));
    Layout {
        all,
        name: name_width,
        numbers: number_widths,
        kind: kind_width,
        estimate: estimate_width,
    }
}

/// The head of the columns.
fn head(ui: &mut egui::Ui, card: &Card<'_, '_>, layout: &Layout, narrow: bool, note: &str) {
    let tracks = card.tracks;
    let stands = tracks.compared.at.is_some() && !tracks.playing;
    let text = match (narrow, stands) {
        (true, _) => HEAD_NARROW,
        (false, true) => HEAD_AT_MOMENT,
        (false, false) => HEAD_AT_LAST,
    };
    ui.horizontal(|ui| {
        let response = cell(ui, layout.name, false, text);
        if narrow {
            response.on_hover_text(format!("{note}\n\n{ESTIMATE_HOVER}"));
        }
        for (&number, &width) in columns(narrow).iter().zip(&layout.numbers) {
            cell(ui, width, true, NUMBER_NAMES[number]);
        }
        cell(ui, layout.kind, false, "Type");
        if !narrow {
            cell(ui, layout.estimate, true, "Own estimate").on_hover_text(ESTIMATE_HOVER);
        }
    });
}

/// The rows of the tracks.
fn rows(ui: &mut egui::Ui, card: &Card<'_, '_>, table: &Table, layout: &Layout, narrow: bool) {
    for (row, texts) in table.rows.iter().zip(&layout.all) {
        let line = ui.horizontal(|ui| {
            name_cell(ui, card, row, layout.name, &texts.name);
            match &texts.numbers {
                Ok(numbers) => {
                    let up = columns(narrow).iter().position(|&i| i == 2);
                    let parts = numbers.iter().zip(&layout.numbers).enumerate();
                    for (column, (text, &width)) in parts {
                        let response = cell(ui, width, true, text);
                        if !narrow && Some(column) == up && text == NONE_TEXT {
                            response.on_hover_text(UP_HOVER);
                        }
                    }
                }
                Err(over) => {
                    cell(ui, layout.over(), true, over);
                }
            }
            cell(ui, layout.kind, false, texts.kind);
            if !narrow {
                cell(ui, layout.estimate, true, &texts.estimate);
            }
        });
        // On a narrow map the whole row tells what it has no column for.
        let rest = if narrow {
            hover_text(row)
        } else {
            String::new()
        };
        // An empty text would still open an empty tip.
        if !rest.is_empty() {
            line.response.on_hover_text(rest);
        }
    }
}

/// The mark of the track of `row` and its name, as wide as `width`.
fn name_cell(ui: &mut egui::Ui, card: &Card<'_, '_>, row: &Row, width: f32, name: &str) {
    let one = &card.tracks.shown[row.index];
    let side = egui::Vec2::splat(MARK_SIDE);
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_min_size(size);
        let (area, _) = ui.allocate_exact_size(side, egui::Sense::hover());
        let kind = row.kind.unwrap_or(crate::track::SolutionKind::Other);
        let color = card.colouring.mark(one.color, kind, card.dark);
        paint_mark(
            ui.painter(),
            area.center(),
            MARK_SIDE / 2.0,
            one.mark,
            color,
        );
        label(ui, name);
    });
}

/// What a row of a narrow map says in its hover: the numbers that it has no column for.
fn hover_text(row: &Row) -> String {
    let mut lines = match numbers(row.distance) {
        Ok([east, north, ..]) => vec![format!("East {east}, North {north}")],
        Err(_) => Vec::new(),
    };
    if matches!(row.distance, Distance::Of { up: false, .. }) {
        lines.push(UP_HOVER.to_owned());
    }
    if row.kind.is_some() {
        lines.push(format!("Own estimate {}", estimate_text(row.estimate)));
    }
    lines.join("\n")
}
