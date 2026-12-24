//! The search of the view: its field and the marks of the words that it found.

use eframe::egui;

use super::{QUIET_SIZE, quiet, quiet_text, speak};
use crate::config_model::{ConfigModel, hit};

/// The name and the hint of the search field.
pub(super) const SEARCH_NAME: &str = "Search a setting";

/// The widest search field, points.
const SEARCH_WIDTH: f32 = 200.0;

/// The field of the search. Escape clears it when no list, menu or dialog is open.
pub(super) fn field(ui: &mut egui::Ui, model: &mut ConfigModel) {
    let mut text = model.search().to_owned();
    let hint = quiet_text(ui, SEARCH_NAME);
    let field = egui::TextEdit::singleline(&mut text)
        .id_salt("config_search")
        .hint_text(hint)
        .desired_width(SEARCH_WIDTH.min(ui.available_width()));
    let response = ui.add(field);
    speak(ui, response.id, SEARCH_NAME, None, None);
    if response.changed() {
        model.set_search(text);
    }
}

/// Clears the search at Escape. Call it before the view is drawn, while the lists and
/// menus of the last frame are still known.
pub(super) fn escape(ui: &egui::Ui, model: &mut ConfigModel) {
    let pressed = ui.input(|input| input.key_pressed(egui::Key::Escape));
    if pressed && model.confirm().is_none() && !egui::Popup::is_any_open(ui.ctx()) {
        model.set_search(String::new());
    }
}

/// `text` with the words that the search found in the accent colours. `small` gives
/// the size of the lines of the second rank.
pub(super) fn marked(ui: &egui::Ui, text: &str, query: &str, small: bool) -> egui::text::LayoutJob {
    let visuals = ui.visuals();
    let plain = |part: &str| {
        let part = egui::RichText::new(part);
        if small {
            part.size(QUIET_SIZE).color(quiet(visuals))
        } else {
            part.color(visuals.text_color())
        }
    };
    let found = hit(text, query).unwrap_or(0..0);
    let parts = [
        plain(&text[..found.start]),
        plain(&text[found.clone()])
            .color(visuals.selection.stroke.color)
            .background_color(visuals.selection.bg_fill),
        plain(&text[found.end..]),
    ];
    let mut job = egui::text::LayoutJob::default();
    for part in parts {
        if !part.is_empty() {
            part.append_to(
                &mut job,
                ui.style(),
                egui::FontSelection::Default,
                egui::Align::Center,
            );
        }
    }
    job
}
