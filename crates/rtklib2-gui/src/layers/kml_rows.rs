//! The rows of a KML file in the list: what each box stands for and how the rows look.
//! A file has a box for each of its groups and tracks; a file of one group has one for
//! each kind of shape instead. No type here has `Debug`: names are content of the file.

use crate::map::shapes::Prepared;
use crate::solution_file::grouped;

#[cfg(test)]
mod tests;

/// The most rows of folders of one file; one more row stands for the rest.
const GROUP_ROWS_MAX: usize = 30;

/// The most rows of tracks of one file; one more row stands for the rest.
const TRACK_ROWS_MAX: usize = 20;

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
}

/// The number of boxes for the groups of a file.
fn group_boxes(prepared: &Prepared) -> usize {
    match prepared.groups.len() {
        1 => KIND_BOXES,
        count => count,
    }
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
    }
}

/// The rows of a file whose boxes are `boxes`.
pub(crate) fn rows(prepared: &Prepared, boxes: &[bool]) -> Vec<KmlRow> {
    let mut rows = group_rows(prepared, boxes);
    let first = group_boxes(prepared);
    let tracks = prepared.tracks.iter().enumerate().take(TRACK_ROWS_MAX);
    rows.extend(tracks.map(|(i, track)| KmlRow {
        icon: Icon::Track,
        name: match &track.name {
            Some(name) => name.to_string(),
            None => format!("Track {}", i + 1),
        },
        count: format!(
            "{} {}",
            grouped(track.points),
            plural(track.points, "point")
        ),
        boxes: vec![first + i],
    }));
    if prepared.tracks.len() > TRACK_ROWS_MAX {
        let rest = (first + TRACK_ROWS_MAX..first + prepared.tracks.len()).collect();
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
        });
    }
    if prepared.groups.len() > GROUP_ROWS_MAX {
        let rest = (GROUP_ROWS_MAX..prepared.groups.len()).collect();
        rows.push(rest_row(Icon::Folder, rest, boxes, "folder"));
    }
    rows
}
