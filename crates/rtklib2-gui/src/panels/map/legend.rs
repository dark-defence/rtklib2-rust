//! The colours of the tracks on the map: the list that chooses them.

use eframe::egui;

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
