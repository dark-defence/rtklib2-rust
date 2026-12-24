//! The colours of the tracks on the map: the list that chooses them.

use eframe::egui;

use crate::panels::keep_group;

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
