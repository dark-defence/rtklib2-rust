//! The rows of a KML file in the list: what each box stands for and how the rows look.
//! A file has a box for each of its groups and tracks; a file of one group has one for
//! each kind of shape instead. No type here has `Debug`: names are content of the file.

use eframe::egui;

use super::{
    MARK_RADIUS, RowChange, RowLook, box_and_mark, name_line, number_of, paint_mark, row_menu,
};
use crate::map::shapes::{Colours, Prepared, Shapes, TRACKS_TIMED_MAX};
use crate::open::OpenKml;
use crate::solution_file::grouped;
use crate::track::{Block, Track};

#[cfg(test)]
mod tests;

/// The most rows of folders of one file; one more row stands for the rest.
const GROUP_ROWS_MAX: usize = 30;

/// The boxes of the kinds in a file of one group: places, lines and areas.
const KIND_BOXES: usize = 3;

/// The name of the row of the shapes that are in no folder.
const BESIDE_TEXT: &str = "Other shapes";

/// The shape that a row shows before its words.
#[derive(Clone, Copy)]
enum Icon {
    Place,
    Route,
    Area,
    Folder,
    Track,
}

/// One row below the name of a file.
pub(crate) struct KmlRow {
    icon: Icon,
    name: String,
    count: String,
    /// The boxes that the row stands for.
    pub(crate) boxes: Vec<usize>,
    /// The place of the track with times of this row among those of the file.
    track: Option<usize>,
}

/// The number of boxes for the groups of a file.
fn group_boxes(prepared: &Prepared) -> usize {
    match prepared.groups.len() {
        1 => KIND_BOXES,
        count => count,
    }
}

/// The box of the track at `part` among the tracks of a file.
pub(crate) fn track_box(prepared: &Prepared, part: usize) -> usize {
    group_boxes(prepared) + part
}

/// The corners around what the box `at` switches: of its shapes, or of its track.
pub(crate) fn corners_of(open: &OpenKml, at: usize) -> impl Iterator<Item = [[f64; 3]; 2]> {
    let prepared = open.prepared();
    let shapes = shapes_of(prepared, at).into_iter();
    let part = at.checked_sub(group_boxes(prepared));
    let track = part.and_then(|part| open.tracks().get(part));
    let blocks = track.into_iter().flat_map(Track::blocks);
    shapes
        .filter_map(Shapes::corners)
        .chain(blocks.map(Block::corners))
}

/// The boxes of a new file: on for what the file does not hide.
pub(crate) fn start_boxes(prepared: &Prepared) -> Vec<bool> {
    let groups = prepared.groups.iter().map(|group| !group.hidden);
    let mut boxes: Vec<bool> = match prepared.groups.len() {
        1 => groups.flat_map(|on| [on; KIND_BOXES]).collect(),
        _ => groups.collect(),
    };
    boxes.extend(prepared.tracks.iter().map(|track| !track.hidden));
    boxes
}

/// The shapes that the box `at` switches.
pub(crate) fn shapes_of(prepared: &Prepared, at: usize) -> Vec<&Shapes> {
    let in_groups = group_boxes(prepared);
    if at >= in_groups {
        let track = prepared.tracks.get(at - in_groups);
        return track.iter().map(|track| &track.shapes).collect();
    }
    match prepared.groups.as_slice() {
        [one] => vec![[&one.places, &one.lines, &one.areas][at]],
        groups => {
            let group = &groups[at];
            vec![&group.places, &group.lines, &group.areas]
        }
    }
}

/// `word` for one, and `word` with an `s` else.
fn plural(count: usize, word: &str) -> String {
    let ending = if count == 1 { "" } else { "s" };
    format!("{word}{ending}")
}

/// The one row that stands for the boxes `rest`: how many, and how many are off when
/// others are on.
fn rest_row(icon: Icon, rest: Vec<usize>, boxes: &[bool], word: &str) -> KmlRow {
    let off = rest.iter().filter(|&&at| !boxes[at]).count();
    let count = rest.len();
    let mut name = format!("{} more {}", grouped(count), plural(count, word));
    if off > 0 && off < count {
        name = format!("{name}, {} off", grouped(off));
    }
    KmlRow {
        icon,
        name,
        count: String::new(),
        boxes: rest,
        track: None,
    }
}

/// The rows of a file whose boxes are `boxes`.
pub(crate) fn rows(prepared: &Prepared, boxes: &[bool]) -> Vec<KmlRow> {
    let mut rows = group_rows(prepared, boxes);
    let first = group_boxes(prepared);
    let tracks = prepared.tracks.iter().enumerate().take(TRACKS_TIMED_MAX);
    rows.extend(tracks.map(|(i, track)| KmlRow {
        icon: Icon::Track,
        name: track.name.to_string(),
        count: format!(
            "{} {}",
            grouped(track.points),
            plural(track.points, "point")
        ),
        boxes: vec![first + i],
        track: Some(i),
    }));
    if prepared.tracks.len() > TRACKS_TIMED_MAX {
        let rest = (first + TRACKS_TIMED_MAX..first + prepared.tracks.len()).collect();
        rows.push(rest_row(Icon::Track, rest, boxes, "track"));
    }
    rows
}

/// The rows of the kinds of one group, or of the folders.
fn group_rows(prepared: &Prepared, boxes: &[bool]) -> Vec<KmlRow> {
    if let [one] = prepared.groups.as_slice() {
        let kinds = [
            (Icon::Place, "place", &one.places),
            (Icon::Route, "route", &one.lines),
            (Icon::Area, "area", &one.areas),
        ];
        let kinds = kinds.into_iter().enumerate();
        return kinds
            .filter(|(_, (_, _, shapes))| shapes.len() > 0)
            .map(|(at, (icon, word, shapes))| KmlRow {
                icon,
                name: plural(shapes.len(), word),
                count: grouped(shapes.len()),
                boxes: vec![at],
                track: None,
            })
            .collect();
    }
    let mut folder = 0;
    let mut rows = Vec::new();
    for (at, group) in prepared.groups.iter().enumerate().take(GROUP_ROWS_MAX) {
        folder += usize::from(!group.beside);
        let name = match &group.name {
            _ if group.beside => BESIDE_TEXT.to_owned(),
            Some(name) => name.to_string(),
            None => format!("Folder {folder}"),
        };
        let count = group.places.len() + group.lines.len() + group.areas.len();
        rows.push(KmlRow {
            icon: Icon::Folder,
            name,
            count: grouped(count),
            boxes: vec![at],
            track: None,
        });
    }
    if prepared.groups.len() > GROUP_ROWS_MAX {
        let rest = (GROUP_ROWS_MAX..prepared.groups.len()).collect();
        rows.push(rest_row(Icon::Folder, rest, boxes, "folder"));
    }
    rows
}

/// What the user did with the rows of a file.
pub(crate) enum Chosen {
    /// What a menu or the box of the file asks for.
    File(RowChange),
    /// The box of a row below the name: its boxes and the new state.
    Boxes(Vec<usize>, bool),
    /// Show the shapes of the row at this place on the view Map.
    GoTo(usize),
    /// Give the track with times at this place the look of this slot.
    Colour(usize, usize),
}

/// Draws the rows of the file `open`: its name with box and menu, a row for each thing
/// that has a box, then what there is to say about the file. `tracks`: how the rows of
/// the tracks with times look.
pub(super) fn show(
    ui: &mut egui::Ui,
    open: &OpenKml,
    boxes: &[bool],
    look: &RowLook,
    tracks: &[RowLook],
) -> Option<Chosen> {
    let mut chosen = head_row(ui, open.name(), look).map(Chosen::File);
    for (at, row) in rows(open.prepared(), boxes).into_iter().enumerate() {
        let track = row.track.and_then(|part| tracks.get(part));
        let made = ui.push_id(at, |ui| {
            sub_row(ui, open.name(), at, &row, boxes, (look.on, track))
        });
        chosen = made.inner.or(chosen);
    }
    for note in &open.prepared().notes {
        let text = egui::RichText::new(note).small().weak();
        ui.add(egui::Label::new(text).selectable(false));
    }
    chosen
}

fn head_row(ui: &mut egui::Ui, name: &str, look: &RowLook) -> Option<RowChange> {
    let mut change = None;
    let response = ui
        .horizontal(|ui| {
            box_and_mark(ui, name, look, &mut change);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                change = row_menu(ui, name, look).or(change);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    name_line(ui, name, !look.on);
                });
            });
        })
        .response;
    let response = response.interact(egui::Sense::click());
    if response.double_clicked() && look.on && look.has_point {
        change = Some(RowChange::GoTo);
    }
    change
}

/// The row at the place `at` below the name of `file`.
fn sub_row(
    ui: &mut egui::Ui,
    file: &str,
    at: usize,
    row: &KmlRow,
    boxes: &[bool],
    (file_on, track): (bool, Option<&RowLook>),
) -> Option<Chosen> {
    let mut chosen = None;
    let on = row.boxes.iter().any(|&one| boxes[one]);
    let shown = on && file_on;
    let response = ui
        .horizontal(|ui| {
            ui.add_space(ui.spacing().indent);
            let mut ticked = on;
            let tick = ui.add(egui::Checkbox::without_text(&mut ticked));
            if tick.changed() {
                chosen = Some(Chosen::Boxes(row.boxes.clone(), ticked));
            }
            let spoken = format!("Show {} of {file}", row.name);
            tick.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::CheckBox, true, ticked, &spoken)
            });
            match track {
                Some(track) => paint_track_mark(ui, track),
                None => paint_icon(ui, row.icon),
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let (Some(look), Some(part)) = (track, row.track) {
                    chosen = match row_menu(ui, &row.name, look) {
                        Some(RowChange::GoTo) => Some(Chosen::GoTo(at)),
                        Some(RowChange::Colour(slot)) => Some(Chosen::Colour(part, slot)),
                        _ => chosen.take(),
                    };
                }
                if let Some(track) = track {
                    number_of(ui, track);
                }
                if !row.count.is_empty() {
                    let count = egui::RichText::new(&row.count).small().weak();
                    ui.add(egui::Label::new(count).selectable(false));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    name_line(ui, &row.name, !shown);
                });
            });
        })
        .response;
    let response = response.interact(egui::Sense::click());
    if response.double_clicked() && shown {
        chosen = Some(Chosen::GoTo(at));
    }
    if let Some(told) = track.and_then(|track| track.told.as_ref())
        && !told.hover.is_empty()
    {
        response.on_hover_text(&told.hover);
    }
    chosen
}

/// Draws the mark of a track with times.
fn paint_track_mark(ui: &mut egui::Ui, look: &RowLook) {
    let size = egui::Vec2::splat(2.0 * MARK_RADIUS);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    paint_mark(
        ui.painter(),
        rect.center(),
        MARK_RADIUS,
        look.mark,
        look.color,
    );
}

/// Draws the shape of a row in the colour of the program.
fn paint_icon(ui: &mut egui::Ui, icon: Icon) {
    let size = egui::Vec2::splat(2.0 * MARK_RADIUS);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let color = Colours::of(ui.visuals().dark_mode).own;
    let stroke = egui::Stroke::new(1.5, color);
    let at = |&(x, y): &(f32, f32)| rect.min + egui::vec2(x, y) * rect.size();
    let line = |points: &[(f32, f32)]| egui::Shape::line(points.iter().map(at).collect(), stroke);
    let painter = ui.painter();
    match icon {
        Icon::Place => {
            painter.circle_filled(rect.center(), 0.7 * MARK_RADIUS, color);
        }
        Icon::Route => {
            painter.add(line(&[(0.0, 0.8), (0.35, 0.55)]));
            painter.add(line(&[(0.65, 0.45), (1.0, 0.2)]));
        }
        Icon::Area => {
            let corners = [(0.1, 0.2), (0.9, 0.2), (0.9, 0.8), (0.1, 0.8), (0.1, 0.2)];
            painter.add(line(&corners));
        }
        Icon::Folder => {
            let corners = [
                (0.0, 0.9),
                (0.0, 0.1),
                (0.4, 0.1),
                (0.55, 0.3),
                (1.0, 0.3),
                (1.0, 0.9),
                (0.0, 0.9),
            ];
            painter.add(line(&corners));
        }
        Icon::Track => {
            painter.add(line(&[(0.0, 0.9), (0.3, 0.3), (0.6, 0.7), (1.0, 0.1)]));
        }
    }
}
