//! The status bar. In a narrow window the version of the receiver goes first, then the
//! name of the receiver is cut with dots, then the end of a long message; a cut text
//! shows whole under the pointer. The counts of the satellites stay.

use eframe::egui;

/// The width that egui gives a separator, in points.
const SEPARATOR_WIDTH: f32 = 6.0;
/// The mark at the end of a cut text.
const DOTS: char = '\u{2026}';

/// What the status bar says, from left to right.
pub(crate) struct Status<'a> {
    /// Said in place of the status of the receiver.
    pub(crate) notice: Option<&'a str>,
    /// The name of the receiver, when there are several.
    pub(crate) name: Option<&'a str>,
    pub(crate) status: &'a str,
    pub(crate) files: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) satellites: Vec<String>,
    pub(crate) error: Option<&'a str>,
}

fn width_of(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE);
    galley.size().x
}

/// `head` and then `tail` in at most `width` points: `head` loses its end first, with
/// dots in its place, down to its first character.
fn shortened(ui: &egui::Ui, head: &str, tail: &str, width: f32) -> String {
    let mut kept = head.to_owned();
    let mut text = format!("{head}{tail}");
    while width_of(ui, &text) > width && kept.chars().count() > 1 {
        kept.pop();
        text = format!("{kept}{DOTS}{tail}");
    }
    text
}

pub(crate) fn show(ui: &mut egui::Ui, status: Status<'_>) {
    ui.horizontal(|ui| {
        let gap = SEPARATOR_WIDTH + 2.0 * ui.spacing().item_spacing.x;
        let after = status.files.iter().chain(&status.satellites);
        let after = after.map(String::as_str).chain(status.error);
        let rest: f32 = after.map(|text| width_of(ui, text) + gap).sum();
        let free = ui.available_width() - rest;
        let name = status.name.filter(|_| status.notice.is_none());
        let said = status.notice.unwrap_or(status.status);
        let said = match name {
            Some(name) => format!("{name}: {said}"),
            None => said.to_owned(),
        };
        let said_width = width_of(ui, &said);
        let version = status
            .version
            .filter(|version| said_width + gap + width_of(ui, version) <= free);
        if said_width <= free {
            ui.label(said);
        } else {
            let mut shown = match name {
                Some(name) => shortened(ui, name, &format!(": {}", status.status), free),
                None => said.clone(),
            };
            if width_of(ui, &shown) > free {
                shown = shortened(ui, &shown, "", free);
            }
            ui.label(shown).on_hover_text(said);
        }
        for text in status
            .files
            .iter()
            .chain(&version)
            .chain(&status.satellites)
        {
            ui.separator();
            ui.label(text);
        }
        if let Some(error) = status.error {
            ui.separator();
            ui.label(error);
        }
    });
}
