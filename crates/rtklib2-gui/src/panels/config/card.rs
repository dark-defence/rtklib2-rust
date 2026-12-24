//! The card of the receiver type: rover or base, where the base is and the
//! corrections that it sends.

use eframe::egui;
use rtklib2_formats::ubx::cfg::keys;

use super::live::{self, Seen};
use super::{
    BAR_INDENT, CONTROL_WIDTH, NARROW_CONTROL_WIDTH, NARROW_WIDTH, STATE_WIDTH, about, card_fill,
    column, details, error_color, heading, key_line, link, quiet, quiet_text, row, search, small,
    speak, state, switch, undo, warn_color,
};
use crate::config_base::{KNOWN, ROVER, SURVEY};
use crate::config_model::{ConfigModel, RowState};
use crate::config_text::{self, Entry};

/// The name of the switch over the correction messages.
const CORRECTIONS_NAME: &str = "Send corrections on USB";

/// Its help line and its long words.
const CORRECTIONS_HELP: &str =
    "The six messages that a rover needs. See \"Corrections for rovers\".";
const CORRECTIONS_INFO: &str = "On sends all six messages with every position. Off stops them. \
     The corrections go out on the USB port only. This program or another one must bring them to \
     the rover.";

/// The parts of the card that the search and "Show" leave in: the entry of the
/// receiver type and the fields. `None` when they leave out the whole card.
pub(super) fn shown(model: &ConfigModel) -> Option<(&'static Entry, Vec<&'static Entry>)> {
    let type_entry = config_text::entry_of(keys::TMODE_MODE.id)?;
    let fields: Vec<&Entry> = model
        .card_fields()
        .into_iter()
        .filter_map(config_text::entry_of)
        .collect();
    let listed: Vec<&Entry> = fields
        .into_iter()
        .filter(|entry| model.shows(entry))
        .collect();
    let found = model.shows(type_entry) || !listed.is_empty();
    found.then_some((type_entry, listed))
}

pub(super) fn card(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    (connected, seen): (bool, &Seen),
    entry: &Entry,
    fields: &[&Entry],
) {
    let fill = card_fill(ui.visuals());
    egui::Frame::group(ui.style()).fill(fill).show(ui, |ui| {
        ui.set_width(ui.available_width());
        type_line(ui, model, connected, entry);
        key_line(ui, model, entry, quiet(ui.visuals()));
        if model.is_changed(entry.key.id) {
            not_written(ui, model, entry);
        } else if model.row_state(&entry.key) != RowState::Nothing {
            ui.horizontal_wrapped(|ui| state(ui, model, entry));
        }
        if model.details_open(entry.key.id) {
            details(ui, model, entry, connected);
        }
        match model.mode() {
            Some(ROVER) if model.point_stored() => {
                ui.separator();
                small(
                    ui,
                    "A base point is stored in the receiver. It stays there while the receiver works as a rover.",
                );
            }
            Some(mode) if mode != ROVER => base(ui, model, (connected, seen), mode, fields),
            _ => (),
        }
    });
}

/// The name, the two buttons and what the chosen one means.
fn type_line(ui: &mut egui::Ui, model: &mut ConfigModel, connected: bool, entry: &Entry) {
    let mode = model.mode();
    ui.horizontal_wrapped(|ui| {
        let ink = ui.visuals().text_color();
        let name = search::marked(ui, entry.name, model.search(), false, ink);
        let style = egui::TextStyle::Heading.resolve(ui.style());
        ui.add(egui::Label::new(heading(name, style)));
        about(ui, model, entry, false);
        let Some(mode) = mode else {
            if model.has_ram_read() {
                ui.strong("Rover");
                ui.label("This receiver cannot work as a base.");
            } else {
                let text = model.cell_text(rtklib2_formats::ubx::cfg::Layer::Ram, &entry.key);
                ui.label(quiet_text(ui, text));
            }
            return;
        };
        let base = mode != ROVER;
        if let Some(chosen) = two(ui, connected, ["Rover", "Base"], Some(usize::from(base))) {
            let mode = if chosen == 0 {
                ROVER
            } else {
                model.base_mode()
            };
            model.set_mode(mode);
        }
        ui.label(if base {
            "The antenna stands still at one point. The receiver helps rovers with corrections."
        } else {
            "The receiver moves and finds its position."
        });
    });
}

/// Two buttons of which one is chosen. Returns the other one when it is pressed.
fn two(ui: &mut egui::Ui, enabled: bool, names: [&str; 2], chosen: Option<usize>) -> Option<usize> {
    let mut pressed = None;
    for (index, name) in names.into_iter().enumerate() {
        let button = egui::Button::selectable(chosen == Some(index), name);
        if ui.add_enabled(enabled, button).clicked() && chosen != Some(index) {
            pressed = Some(index);
        }
    }
    pressed
}

/// What the receiver still does, and the movement that changes with the choice.
fn not_written(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry) {
    ui.separator();
    let still = match model.ram_mode() {
        Some(SURVEY) => "as a base that measures its point",
        Some(KNOWN) => "as a base at a known point",
        _ => "as a rover",
    };
    ui.horizontal_wrapped(|ui| {
        ui.strong("Not written yet.");
        ui.label(format!("The receiver still works {still}."));
        undo(ui, model, entry);
    });
    let movement = keys::NAVSPG_DYNMODEL;
    let words = |raw| format!("\"{}\"", config_text::plain(&movement, raw));
    if model.is_changed(movement.id)
        && let (Some(new), Some(was)) = (
            model.current_value(movement.id),
            model.ram_value(movement.id),
        )
    {
        let name = config_text::name_of(movement.id);
        small(
            ui,
            format!(
                "With it changes: {name} to {}, was {}.",
                words(new),
                words(was)
            ),
        );
    }
}

/// Where the base is, its fields and its corrections.
fn base(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    (connected, seen): (bool, &Seen),
    mode: u64,
    fields: &[&Entry],
) {
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.label("Where is the base?");
        let chosen = usize::from(mode == KNOWN);
        let names = ["Measure the point", "Known point"];
        if let Some(index) = two(ui, connected, names, Some(chosen)) {
            model.set_mode(if index == 0 { SURVEY } else { KNOWN });
        }
        small(
            ui,
            if mode == KNOWN {
                "You know the coordinates of the antenna, or a survey found them."
            } else {
                "The receiver finds its point by itself. This is called survey-in. Do not move the antenna."
            },
        );
    });
    for entry in fields {
        row(ui, model, entry, connected);
    }
    if let Some(error) = model.point_error() {
        ui.colored_label(error_color(ui.visuals()), error);
    }
    if mode == KNOWN {
        live::far_warning(ui, model, seen);
    }
    if mode == SURVEY {
        live::survey_progress(ui, model, seen);
        ui.colored_label(
            warn_color(ui.visuals()),
            "After each start the receiver measures again and gets a slightly different point. For a base that stays, use Known point.",
        );
    }
    if !model.filtered() {
        live::take_button(ui, model, seen, connected);
    }
    if !model.filtered() || model.only() && model.corrections_changed() {
        corrections(ui, model, connected);
    }
}

/// The switch over the six correction messages.
fn corrections(ui: &mut egui::Ui, model: &mut ConfigModel, connected: bool) {
    if model.corrections_count() == 0 {
        return;
    }
    let width = ui.available_width() - BAR_INDENT;
    let narrow = width < NARROW_WIDTH;
    let spacing = ui.spacing().item_spacing.x;
    let (control_width, state_width) = if narrow {
        (NARROW_CONTROL_WIDTH, 0.0)
    } else {
        (CONTROL_WIDTH, STATE_WIDTH + spacing)
    };
    let name_width = width - control_width - state_width - 2.0 * spacing;
    ui.horizontal_top(|ui| {
        ui.add_space(BAR_INDENT - spacing);
        column(ui, name_width, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(CORRECTIONS_NAME);
                let info = egui::Button::new("?")
                    .small()
                    .selected(model.corrections_info());
                let info = ui.add(info);
                let name = format!("More about {CORRECTIONS_NAME}");
                speak(ui, info.id, &name, None, None);
                if info.clicked() {
                    model.toggle_corrections_info();
                }
            });
            small(ui, CORRECTIONS_HELP);
        });
        column(ui, control_width, |ui| {
            let mut on = model.corrections_are(true);
            ui.horizontal(|ui| {
                let response = ui.add_enabled(connected, switch::Switch { on: &mut on });
                speak(ui, response.id, CORRECTIONS_NAME, None, None);
                ui.label(quiet_text(ui, if on { "On" } else { "Off" }));
                if response.changed() {
                    model.set_corrections(on);
                }
            });
            if narrow {
                corrections_state(ui, model);
            }
        });
        if !narrow {
            column(ui, STATE_WIDTH, |ui| corrections_state(ui, model));
        }
    });
    if model.corrections_info() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(CORRECTIONS_INFO).wrap());
        });
    }
    live::usb_off(ui, model, connected);
}

fn corrections_state(ui: &mut egui::Ui, model: &mut ConfigModel) {
    if !model.corrections_changed() {
        return;
    }
    let was = if model.corrections_were_on() {
        "On"
    } else {
        "Off"
    };
    ui.label(format!("Changed, was {was}"));
    let response = ui.add(link(ui.visuals(), "Undo"));
    let name = format!("Undo {CORRECTIONS_NAME}");
    speak(ui, response.id, &name, None, None);
    if response.clicked() {
        model.undo_corrections();
    }
}

#[cfg(all(test, debug_assertions))]
mod tests;
