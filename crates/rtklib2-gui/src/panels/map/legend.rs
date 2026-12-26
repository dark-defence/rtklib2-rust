//! The colours of the tracks on the map: the list that chooses them, and the legend of
//! the solution types.

use eframe::egui;

use super::{LINE_HEIGHT, MARGIN, PLATE_CORNER, TEXT_GAP, TEXT_SIZE};
use crate::layers::{Shown, kind_name};
use crate::panels::{keep_group, kind_color};
use crate::track::SolutionKind;

/// What the colour of a mark of a track tells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Colouring {
    /// The track: each one has its own colour.
    #[default]
    Track,
    /// The solution type of the point; the shape of the mark tells the track.
    Kind,
}

/// The choices of the list **Colour**, with their words.
const CHOICES: [(Colouring, &str); 2] = [
    (Colouring::Track, "by track"),
    (Colouring::Kind, "by solution type"),
];

/// The line between the marks while they have the colours of the types: its grey on a
/// dark and on a light map, and its width in points (start values, `untested`).
const NEUTRAL_DARK_GREY: u8 = 200;
const NEUTRAL_LIGHT_GREY: u8 = 90;
const NEUTRAL_WIDTH: f32 = 1.0;

/// The space around the rows of the legend, the side of a sample of a colour and the
/// space between it and its word (points).
const PADDING: f32 = 6.0;
const SAMPLE_SIDE: f32 = 10.0;
const SAMPLE_GAP: f32 = 6.0;

impl Colouring {
    /// The colour of a mark of the kind `kind` of a track with the colour `track`, on a
    /// map that looks `dark`.
    pub(super) fn mark(
        self,
        track: egui::Color32,
        kind: SolutionKind,
        dark: bool,
    ) -> egui::Color32 {
        match self {
            Colouring::Track => track,
            Colouring::Kind => kind_color(kind, dark),
        }
    }

    /// The colour and the width of the line of a track with the colour `track`, whose
    /// width by track is `width`.
    pub(super) fn line(self, track: egui::Color32, width: f32, dark: bool) -> egui::Stroke {
        match self {
            Colouring::Track => egui::Stroke::new(width, track),
            Colouring::Kind => {
                let grey = if dark {
                    NEUTRAL_DARK_GREY
                } else {
                    NEUTRAL_LIGHT_GREY
                };
                egui::Stroke::new(NEUTRAL_WIDTH, egui::Color32::from_gray(grey))
            }
        }
    }
}

/// The word **Colour** and its list, in the row of the buttons over the map.
pub(super) fn list(ui: &mut egui::Ui, colouring: &mut Colouring) {
    let chosen = CHOICES.iter().find(|(of, _)| of == colouring);
    keep_group(ui, "colour", |ui| {
        let word = ui.add(egui::Label::new("Colour").selectable(false));
        let list = egui::ComboBox::from_id_salt("map_colour")
            .selected_text(chosen.map_or("", |(_, text)| text))
            .show_ui(ui, |ui| {
                for (choice, text) in CHOICES {
                    ui.selectable_value(colouring, choice, text);
                }
            });
        [word, list.response]
    });
}

/// The kinds of solution that a point of a shown track has, in the order of the lists.
fn kinds_of(shown: &[Shown<'_>]) -> Vec<SolutionKind> {
    SolutionKind::ALL
        .into_iter()
        .filter(|&kind| shown.iter().any(|one| one.track.count(kind) > 0))
        .collect()
}

/// The legend of the solution types of the shown tracks, at the left of the view `rect`
/// above the box `below` and clear of all boxes of `taken`, as far as it stays inside
/// of the view: a box that leaves no room above it does not move the legend. A map that
/// looks `dark` has the colours and the plate of the dark theme. Returns the box of the
/// legend; `None` when no track has a point.
pub(super) fn draw(
    painter: &egui::Painter,
    rect: egui::Rect,
    below: egui::Rect,
    taken: &[egui::Rect],
    shown: &[Shown<'_>],
    dark: bool,
) -> Option<egui::Rect> {
    let kinds = kinds_of(shown);
    if kinds.is_empty() {
        return None;
    }
    let visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let ink = visuals.text_color();
    let words: Vec<_> = kinds
        .iter()
        .map(|&kind| {
            let font = egui::FontId::proportional(TEXT_SIZE);
            painter.layout_no_wrap(kind_name(kind).to_owned(), font, ink)
        })
        .collect();
    let widest = words.iter().fold(0f32, |w, word| w.max(word.size().x));
    let size = egui::vec2(
        2.0 * PADDING + SAMPLE_SIDE + SAMPLE_GAP + widest,
        2.0 * PADDING + LINE_HEIGHT * kinds.len() as f32,
    );
    let at = |bottom: f32| {
        egui::Rect::from_min_size(egui::pos2(rect.left() + MARGIN, bottom - size.y), size)
    };
    let mut area = at(below.top() - TEXT_GAP);
    // Each step moves the legend up, above one more box.
    while let Some(other) = taken.iter().find(|other| other.intersects(area)) {
        let next = at(other.top() - TEXT_GAP);
        if next.top() < rect.top() {
            break;
        }
        area = next;
    }
    painter.rect_filled(area, PLATE_CORNER, visuals.panel_fill);
    let rows = kinds.iter().zip(words);
    for (row, (&kind, word)) in rows.enumerate() {
        let left = area.left() + PADDING;
        let middle = area.top() + PADDING + LINE_HEIGHT * (row as f32 + 0.5);
        let sample = egui::Rect::from_center_size(
            egui::pos2(left + SAMPLE_SIDE / 2.0, middle),
            egui::Vec2::splat(SAMPLE_SIDE),
        );
        painter.rect_filled(sample, 0.0, kind_color(kind, dark));
        let at = egui::pos2(
            left + SAMPLE_SIDE + SAMPLE_GAP,
            middle - word.size().y / 2.0,
        );
        painter.galley(at, word, ink);
    }
    Some(area)
}
