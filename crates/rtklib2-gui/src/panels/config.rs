//! The configuration screen: a card for the receiver type, groups of settings with
//! plain names and a bar that writes the changes. The logic is in [`ConfigModel`] and
//! the words are in [`crate::config_text`]; this file draws them and turns clicks into
//! model calls. Only the buttons of [`ConfigButton`] need tags; the model builds their
//! requests.

#[cfg(all(test, debug_assertions))]
use std::time::Instant;

use eframe::egui::{self, AtomExt as _};
use rtklib2_formats::ubx::cfg::{KeyId, Layer, RawValue, keys};

use crate::config_base::{self, Form};
use crate::config_model::{ConfigModel, Keep, LAYERS, Preset, RowState, group_rows, hit};
use crate::config_text::{self, Control, Entry, Group, KEEP_CHOICES};
#[cfg(all(test, debug_assertions))]
use crate::message::LiveData;
use crate::panels::keep_together;

mod card;
mod live;
mod search;
mod switch;

pub(crate) use live::Seen;

#[cfg(all(test, debug_assertions))]
pub(crate) mod tests;

/// The buttons whose action needs tags and builds requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfigButton {
    /// Read all layers.
    Read,
    /// Write changes.
    Write,
    /// The OK of the open dialog.
    ConfirmOk,
}

/// The widest content of the view, points.
const CONTENT_WIDTH: f32 = 960.0;

/// Below this width the state stands under the control, points.
const NARROW_WIDTH: f32 = 700.0;

/// The column of the controls, wide and narrow, points.
const CONTROL_WIDTH: f32 = 230.0;
const NARROW_CONTROL_WIDTH: f32 = 200.0;

/// The column of the states of a wide view, points.
const STATE_WIDTH: f32 = 230.0;

/// The room left of a row for the bar of a changed or wrong value, and its width.
const BAR_INDENT: f32 = 12.0;
const BAR_WIDTH: f32 = 3.0;

/// The width of an input field of a number, points.
const NUMBER_FIELD_WIDTH: f32 = 70.0;

/// The width of an input field of a base: a coordinate has up to 14 signs.
const FIELD_WIDTH: f32 = 132.0;

/// The shortest survey that is also shown in minutes, s.
const MINUTE_S: u64 = 60;

/// The widest dialog, and the room around it and above and below its list, points.
const DIALOG_WIDTH: f32 = 560.0;
const DIALOG_MARGIN: f32 = 48.0;
const DIALOG_FIXED_HEIGHT: f32 = 270.0;

/// The names of the layers in the details of a setting.
const LAYER_TITLES: [&str; 4] = [
    "Now (RAM)",
    "Backup battery (BBR)",
    "For good (Flash)",
    "Factory",
];

/// The size of the help lines, group counts, layer titles and u-blox names, points:
/// below the names of the settings, which have the body size.
const QUIET_SIZE: f32 = 11.0;

/// The colour of the second rank of words in this view. The weak colour of egui has
/// less than 4.5 to 1 against the panel, so the rank shows by size only.
fn quiet(visuals: &egui::Visuals) -> egui::Color32 {
    visuals.text_color()
}

/// The shares of the text colour over the panel in the words of a setting that the
/// receiver does not have (start values): the faintest ones with 4.5 to 1 against the
/// panel and a small margin.
const DIM_SHARE_DARK: f32 = 0.93;
const DIM_SHARE_LIGHT: f32 = 0.83;

/// The colour of the name, the help line and "?" of a setting that the receiver does
/// not have. It keeps the contrast, so it is not an opacity.
fn dim(visuals: &egui::Visuals) -> egui::Color32 {
    let share = if visuals.dark_mode {
        DIM_SHARE_DARK
    } else {
        DIM_SHARE_LIGHT
    };
    visuals
        .panel_fill
        .lerp_to_gamma(visuals.text_color(), share)
}

/// The share of the text colour in the fill of the card of the receiver type.
const CARD_TINT: f32 = 0.05;

/// The fill of the card of the receiver type: a light tint over the panel.
fn card_fill(visuals: &egui::Visuals) -> egui::Color32 {
    visuals.text_color().gamma_multiply(CARD_TINT)
}

/// Words of the second rank.
fn quiet_text(ui: &egui::Ui, text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text).color(quiet(ui.visuals()))
}

/// A line of words of the second rank in the small size.
fn small(ui: &mut egui::Ui, text: impl Into<String>) {
    let text = quiet_text(ui, text).size(QUIET_SIZE);
    ui.add(egui::Label::new(text).wrap());
}

/// A button for the action that changes the receiver, in the accent colours.
fn accent(visuals: &egui::Visuals, text: &str) -> egui::Button<'static> {
    let text = egui::RichText::new(text).color(visuals.selection.stroke.color);
    egui::Button::new(text).fill(visuals.selection.bg_fill)
}

/// The colour of the links of this view. The link colour of egui has less than 4.5 to
/// 1 against the light panel.
fn link_color(visuals: &egui::Visuals) -> egui::Color32 {
    visuals.selection.stroke.color
}

/// The words of an error in the dark and in the light theme, and of a warning in the
/// light one. The colours of egui have less than 4.5 to 1 there.
const ERROR_ON_DARK: egui::Color32 = egui::Color32::from_rgb(255, 110, 110);
const ERROR_ON_LIGHT: egui::Color32 = egui::Color32::from_rgb(170, 0, 0);
const WARNING_ON_LIGHT: egui::Color32 = egui::Color32::from_rgb(140, 70, 0);

/// The colour of the words of an error.
pub(crate) fn error_color(visuals: &egui::Visuals) -> egui::Color32 {
    if visuals.dark_mode {
        ERROR_ON_DARK
    } else {
        ERROR_ON_LIGHT
    }
}

/// The colour of the words of a warning.
fn warn_color(visuals: &egui::Visuals) -> egui::Color32 {
    if visuals.dark_mode {
        visuals.warn_fg_color
    } else {
        WARNING_ON_LIGHT
    }
}

/// A link of this view.
fn link(visuals: &egui::Visuals, text: &str) -> egui::Link {
    egui::Link::new(egui::RichText::new(text).color(link_color(visuals)))
}

/// Why "Write" is off.
fn write_reason(model: &ConfigModel, connected: bool) -> Option<&'static str> {
    if !connected {
        Some("Not connected.")
    } else if model.busy() {
        Some("The receiver is busy.")
    } else if model.wrong_count() > 0 {
        Some("Correct the wrong value first.")
    } else if !model.has_ram_read() || model.changes().is_empty() {
        Some("Nothing changed.")
    } else {
        None
    }
}

/// The button that keeps the values of now.
const KEEP_BUTTON: &str = "Keep for good...";

/// The button of the menu.
const RESTART_MENU: &str = "Restart and reset";

/// The size of the arrow of the menu button, points.
const ARROW_SIZE: egui::Vec2 = egui::vec2(8.0, 5.0);

/// Said when no receiver is connected.
const CONNECT_TEXT: &str = "Connect a receiver to see and change its settings.";

/// [`show_for`] with a dialog that names no receiver.
#[cfg(all(test, debug_assertions))]
pub(crate) fn show(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    connected: bool,
) -> Option<ConfigButton> {
    let live = LiveData::default();
    let seen = Seen {
        live: &live,
        now: Instant::now(),
    };
    show_for(ui, model, connected, None, &seen)
}

/// Draws the screen and the open dialog, whose title names the receiver `name`.
/// Returns the button that needs tags: one that the user pressed, or the first read of
/// a connection.
pub(crate) fn show_for(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    connected: bool,
    name: Option<&str>,
    seen: &Seen,
) -> Option<ConfigButton> {
    let mut pressed = model.auto_read(connected).then_some(ConfigButton::Read);
    search::escape(ui, model);
    model.end_empty_show();
    top_line(ui, model, connected, &mut pressed);
    if !connected {
        ui.label(CONNECT_TEXT);
    }
    if !model.note().is_empty() {
        ui.label(quiet_text(ui, model.note()));
    }
    if model.restart_hint() {
        ui.label("To make the change act, use Restart and reset.");
    }
    if let Some(clause) = model.column_note(Layer::Ram) {
        ui.label(quiet_text(ui, format!("Values{clause}")));
    }
    if connected || model.has_ram_read() {
        egui::Panel::bottom(ui.scope_id().with("config_bar"))
            .show(ui, |ui| bar(ui, model, connected, &mut pressed));
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(CONTENT_WIDTH));
                settings(ui, model, connected, seen);
            });
    }
    if let Some(button) = show_dialog(ui, model, connected, name) {
        pressed = Some(button);
    }
    pressed
}

/// The card and the groups, or the words that the search found nothing.
fn settings(ui: &mut egui::Ui, model: &mut ConfigModel, connected: bool, seen: &Seen) {
    let mut shown = false;
    if let Some((entry, fields)) = card::shown(model) {
        card::card(ui, model, (connected, seen), entry, &fields);
        shown = true;
    }
    for group in Group::LISTED {
        shown |= show_group(ui, model, group, connected);
    }
    if !shown && model.filtered() {
        let query = model.search().trim();
        ui.label(format!("No setting has \"{query}\" in its name or text."));
        if ui.add(link(ui.visuals(), "Clear the search")).clicked() {
            model.set_search(String::new());
        }
    }
}

/// The search, "Read again" and the menu of restarts.
fn top_line(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    connected: bool,
    pressed: &mut Option<ConfigButton>,
) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
        ui.add_enabled_ui(connected, |ui| {
            // An empty part at the end of the button holds the room of the arrow.
            let room = egui::Atom::default().atom_size(ARROW_SIZE);
            let button = egui::Button::new((RESTART_MENU, room));
            let button = egui::containers::menu::MenuButton::from_button(button);
            let (button, _) = button.ui(ui, |ui| menu(ui, model));
            menu_arrow(ui, &button);
        });
        if ui
            .add_enabled(connected && !model.busy(), egui::Button::new("Read again"))
            .clicked()
        {
            *pressed = Some(ConfigButton::Read);
        }
        if connected || model.has_ram_read() {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                search::field(ui, model);
            });
        }
    });
}

/// The arrow of a menu, painted: the fonts of the program have no such sign.
fn menu_arrow(ui: &egui::Ui, button: &egui::Response) {
    let right = button.rect.right() - ui.spacing().button_padding.x;
    let center = egui::pos2(right - ARROW_SIZE.x / 2.0, button.rect.center().y);
    let arrow = egui::Rect::from_center_size(center, ARROW_SIZE);
    let color = ui.style().interact(button).fg_stroke.color;
    ui.painter().add(egui::Shape::convex_polygon(
        vec![arrow.left_top(), arrow.right_top(), arrow.center_bottom()],
        color,
        egui::Stroke::NONE,
    ));
}

fn menu(ui: &mut egui::Ui, model: &mut ConfigModel) {
    for (kind, title, help) in config_text::RESET_MENU {
        if ui.button(title).clicked() {
            model.ask_reset(kind);
        }
        small(ui, help);
    }
    let (title, help) = config_text::FACTORY_MENU;
    let factory = egui::Button::new(title);
    if ui.add_enabled(!model.busy(), factory).clicked() {
        model.ask_defaults();
    }
    small(ui, help);
}

/// The line of changes with "Undo all", "Keep" and "Write".
fn bar(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    connected: bool,
    pressed: &mut Option<ConfigButton>,
) {
    let line = model.bar();
    ui.horizontal(|ui| {
        if line.wrong {
            ui.colored_label(error_color(ui.visuals()), &line.text);
        } else {
            ui.label(&line.text);
        }
        if line.edits || line.lost {
            let word = if model.only() { "Show all" } else { "Show" };
            if ui.add(link(ui.visuals(), word)).clicked() {
                model.set_only(!model.only());
            }
        }
        if line.edits && ui.add(link(ui.visuals(), "Undo all")).clicked() {
            model.undo_all();
        }
        if line.lost {
            let keep = link(ui.visuals(), KEEP_BUTTON);
            if ui.add_enabled(connected, keep).clicked() {
                model.ask_keep(None);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let reason = write_reason(model, connected);
            let write = accent(ui.visuals(), "Write");
            let write = ui.add_enabled(reason.is_none(), write);
            let write = match reason {
                Some(reason) => write.on_disabled_hover_text(reason),
                None => write,
            };
            if write.clicked() {
                *pressed = Some(ConfigButton::Write);
            }
            if line.edits {
                keep_list(ui, model);
            }
        });
    });
}

fn keep_list(ui: &mut egui::Ui, model: &mut ConfigModel) {
    let now = model.keep();
    let mut chosen = now;
    let text = KEEP_CHOICES.iter().find(|(keep, _)| *keep == now);
    let text = text.map_or("", |(_, text)| *text);
    let response = egui::ComboBox::from_id_salt("config_keep")
        .selected_text(text)
        .show_ui(ui, |ui| {
            for (keep, text) in KEEP_CHOICES {
                let usable = keep != Keep::Battery || model.bbr_readable();
                ui.add_enabled_ui(usable, |ui| {
                    ui.selectable_value(&mut chosen, keep, text)
                        .on_disabled_hover_text(crate::config_model::BBR_UNREADABLE_TEXT);
                });
            }
        });
    speak(ui, response.response.id, "Keep", Some(text), None);
    ui.label("Keep");
    if chosen != now {
        model.set_keep(chosen);
    }
}

/// Gives a control the name of its setting for a screen reader.
fn speak(ui: &egui::Ui, id: egui::Id, name: &str, value: Option<&str>, error: Option<&str>) {
    ui.ctx().accesskit_node_builder(id, |node| {
        node.set_label(name);
        if let Some(value) = value {
            node.set_value(value);
        }
        if let Some(error) = error {
            node.set_description(error);
        }
    });
}

/// The button that shows and hides the details of a setting; `dimmed`: the receiver
/// does not have it.
fn about(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry, dimmed: bool) {
    let id = entry.key.id;
    let open = model.details_open(id);
    // The open button has the accent colours. A dim "?" has no fill at rest: the fill
    // of a button would lower its contrast.
    let dimmed = dimmed && !open;
    let mut mark = egui::RichText::new("?");
    if dimmed {
        mark = mark.color(dim(ui.visuals()));
    }
    let button = egui::Button::new(mark)
        .small()
        .selected(open)
        .frame_when_inactive(!dimmed);
    let response = ui.add(button);
    speak(
        ui,
        response.id,
        &format!("More about {}", entry.name),
        None,
        None,
    );
    if response.clicked() {
        model.toggle_details(id);
    }
}

/// A link that takes back the edit of a setting.
fn undo(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry) {
    let response = ui.add(link(ui.visuals(), "Undo"));
    speak(ui, response.id, &format!("Undo {}", entry.name), None, None);
    if response.clicked() {
        model.undo(entry.key.id);
    }
}

/// The words beside a setting.
fn state(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry) {
    let id = entry.key.id;
    if let Some(hint) = model.hint(id) {
        ui.colored_label(warn_color(ui.visuals()), hint);
    }
    match model.row_state(&entry.key) {
        RowState::Nothing => (),
        RowState::Wrong(reason) => {
            ui.colored_label(error_color(ui.visuals()), reason);
            // A field that nobody has filled has nothing to undo.
            if model.refused(id).is_some() || model.is_changed(id) {
                undo(ui, model, entry);
            }
        }
        RowState::Writing(text) => {
            ui.label(quiet_text(ui, text));
        }
        RowState::Problem(text) => {
            ui.colored_label(warn_color(ui.visuals()), text);
            if model.is_changed(id) {
                undo(ui, model, entry);
            }
        }
        RowState::Changed(was) => {
            ui.label(format!("Changed, was {was}"));
            undo(ui, model, entry);
        }
        RowState::AfterPowerOff(later) => {
            ui.label(quiet_text(ui, format!("after power off: {later}")));
        }
    }
}

/// `job` in the font of a heading.
fn heading(mut job: egui::text::LayoutJob, font: egui::FontId) -> egui::text::LayoutJob {
    for section in &mut job.sections {
        section.format.font_id = font.clone();
    }
    job
}

/// The u-blox name of a setting that the search found by it.
fn key_line(ui: &mut egui::Ui, model: &ConfigModel, entry: &Entry, ink: egui::Color32) {
    if hit(entry.key.name, model.search()).is_some() {
        let name = search::marked(ui, entry.key.name, model.search(), true, ink);
        ui.add(egui::Label::new(name).wrap());
    }
}

/// One group, open at the start for the everyday settings. A search and "Show" open
/// every group that has a setting to show. Returns false when nothing was drawn.
fn show_group(ui: &mut egui::Ui, model: &mut ConfigModel, group: Group, connected: bool) -> bool {
    let all = group_rows(group);
    let filtered = model.filtered();
    let rows: Vec<&Entry> = all.iter().copied().filter(|row| model.shows(row)).collect();
    if filtered && rows.is_empty() {
        return false;
    }
    let missing = |row: &&Entry| model.ram_value(row.key.id).is_none();
    if model.has_ram_read() && all.iter().all(missing) {
        ui.horizontal(|ui| {
            ui.add_space(ui.spacing().indent);
            ui.label(group.title());
            small(ui, "not in this receiver");
        });
        ui.separator();
        return true;
    }
    // A filtered group has its own open state, so the usual one stays as it was.
    let response = egui::CollapsingHeader::new(group.title())
        .id_salt(("config_group", group.title(), filtered))
        .default_open(group == Group::Everyday)
        .open(filtered.then_some(true))
        .show(ui, |ui| {
            if group == Group::Messages {
                presets(ui, model, connected);
            }
            for entry in &rows {
                row(ui, model, entry, connected);
            }
        });
    let count = all.len();
    let text = if filtered {
        Some(format!("{} of {count}", rows.len()))
    } else if response.body_returned.is_none() {
        let mut text = config_text::settings_text(count);
        let changed = model.changed_in(group);
        if changed > 0 {
            text = format!("{text}, {changed} changed");
        }
        Some(text)
    } else {
        None
    };
    if let Some(text) = text {
        let place = response.header_response.rect.right_center() + egui::vec2(BAR_INDENT, 0.0);
        let font = egui::FontId::proportional(QUIET_SIZE);
        let color = quiet(ui.visuals());
        ui.painter()
            .text(place, egui::Align2::LEFT_CENTER, text, font, color);
    }
    ui.separator();
    true
}

/// The buttons that set several message settings at once. They only edit.
fn presets(ui: &mut egui::Ui, model: &mut ConfigModel, connected: bool) {
    ui.horizontal_wrapped(|ui| {
        let [first, others @ .., _] = Preset::ALL;
        keep_together(ui, "presets", |ui| {
            let word = ui.label("Set several at once:");
            [word, preset_button(ui, model, first, connected)]
        });
        for preset in others {
            preset_button(ui, model, preset, connected);
        }
    });
}

fn preset_button(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    preset: Preset,
    connected: bool,
) -> egui::Response {
    let active = connected && model.preset_active(preset);
    let button = ui.add_enabled(active, egui::Button::new(preset.name()));
    let button = match model.inactive_reason(preset) {
        Some(reason) => button.on_disabled_hover_text(reason),
        None => button,
    };
    if button.clicked() {
        model.apply_preset(preset);
    }
    button
}

/// One setting: name, help, control and state, and its details when open.
fn row(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry, connected: bool) {
    let id = entry.key.id;
    let width = ui.available_width() - BAR_INDENT;
    let narrow = width < NARROW_WIDTH;
    let spacing = ui.spacing().item_spacing.x;
    let (control_width, state_width) = if narrow {
        (NARROW_CONTROL_WIDTH, 0.0)
    } else {
        (CONTROL_WIDTH, STATE_WIDTH + spacing)
    };
    let name_width = width - control_width - state_width - 2.0 * spacing;
    let missing = model.has_ram_read() && model.current_value(id).is_none();
    let (name_ink, help_ink) = if missing {
        (dim(ui.visuals()), dim(ui.visuals()))
    } else {
        (ui.visuals().text_color(), quiet(ui.visuals()))
    };
    let rect = ui
        .horizontal_top(|ui| {
            ui.add_space(BAR_INDENT - spacing);
            column(ui, name_width, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let name = search::marked(ui, entry.name, model.search(), false, name_ink);
                    ui.label(name);
                    about(ui, model, entry, missing);
                });
                let help = search::marked(ui, entry.help, model.search(), true, help_ink);
                ui.add(egui::Label::new(help).wrap());
                key_line(ui, model, entry, help_ink);
            });
            column(ui, control_width, |ui| {
                control(ui, model, entry, connected);
                if narrow {
                    state(ui, model, entry);
                }
            });
            if !narrow {
                column(ui, STATE_WIDTH, |ui| state(ui, model, entry));
            }
        })
        .response
        .rect;
    let wrong =
        model.field_error(id).is_some() || model.refused(id).is_some() && model.is_editable(id);
    let color = if wrong {
        Some(error_color(ui.visuals()))
    } else {
        model.is_changed(id).then(|| ui.visuals().hyperlink_color)
    };
    if let Some(color) = color {
        let bar = egui::Rect::from_min_size(rect.min, egui::vec2(BAR_WIDTH, rect.height()));
        ui.painter().rect_filled(bar, 0.0, color);
    }
    if model.details_open(id) {
        details(ui, model, entry, connected);
    }
}

/// A column of a row: its parts stand below each other.
fn column(ui: &mut egui::Ui, width: f32, content: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(width, 0.0),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            ui.set_width(width);
            content(ui);
        },
    );
}

/// The control of a setting. Before a read, and for a setting that the receiver does
/// not give, it is words.
fn control(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry, connected: bool) {
    let id = entry.key.id;
    if !model.has_ram_read() {
        ui.label(quiet_text(ui, model.cell_text(Layer::Ram, &entry.key)));
        return;
    }
    let Some(current) = model.current_value(id) else {
        ui.label(quiet_text(ui, "not in this receiver"));
        return;
    };
    let editable = connected && model.is_editable(id);
    match entry.control {
        Control::Type => (),
        Control::Form => form_list(ui, model, entry, editable),
        Control::Field => base_field(ui, model, entry, editable),
        Control::Switch => {
            let mut on = current.bits() != 0;
            ui.horizontal(|ui| {
                let response = ui.add_enabled(editable, switch::Switch { on: &mut on });
                speak(ui, response.id, entry.name, None, None);
                ui.label(quiet_text(ui, if on { "On" } else { "Off" }));
                if response.changed() {
                    // A refusal shows beside the setting.
                    let _ = model.set_bool(id, on);
                }
            });
        }
        Control::Choice => choice(ui, model, entry, current, editable),
        Control::Rate => listed(ui, model, entry, current, editable, &config_text::RATE_LIST),
        Control::Messages => {
            listed(
                ui,
                model,
                entry,
                current,
                editable,
                &config_text::OUTPUT_LIST,
            );
        }
        Control::Number => number_field(ui, model, entry, editable),
    }
}

/// A list of the listed values.
fn choice(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    entry: &Entry,
    current: RawValue,
    editable: bool,
) {
    let id = entry.key.id;
    let mut chosen = current.bits();
    let text = config_text::plain(&entry.key, current);
    combo(ui, entry, &text, editable, |ui| {
        for (bits, name) in config_text::choices(id) {
            ui.selectable_value(&mut chosen, *bits, *name);
        }
    });
    if chosen != current.bits() {
        let _ = model.set_named(id, chosen);
    }
}

/// A drop-down list with the name of its setting.
fn combo(
    ui: &mut egui::Ui,
    entry: &Entry,
    text: &str,
    editable: bool,
    content: impl FnOnce(&mut egui::Ui),
) {
    ui.add_enabled_ui(editable, |ui| {
        let response = egui::ComboBox::from_id_salt(("config_list", entry.key.id.value()))
            .width(ui.available_width())
            .selected_text(text)
            .show_ui(ui, content);
        speak(ui, response.response.id, entry.name, Some(text), None);
    });
}

/// The list of the two forms of a point.
fn form_list(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry, editable: bool) {
    let now = model.form();
    let mut chosen = now.bits();
    let listed = config_text::choices(entry.key.id);
    let text = listed.iter().find(|(bits, _)| *bits == chosen);
    let text = text.map_or("", |(_, name)| *name);
    combo(ui, entry, text, editable, |ui| {
        for (bits, name) in listed {
            ui.selectable_value(&mut chosen, *bits, *name);
        }
    });
    if chosen != now.bits() {
        model.set_form(Form::of(chosen));
    }
}

/// The text field of a number of the point or of the survey, with its unit.
fn base_field(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry, editable: bool) {
    let id = entry.key.id;
    let mut text = model.field_text(id);
    ui.horizontal(|ui| {
        let field = egui::TextEdit::singleline(&mut text)
            .id_salt(("config_number", id.value()))
            .desired_width(FIELD_WIDTH);
        let response = ui.add_enabled(editable, field);
        if response.changed() {
            model.set_field(id, &text);
        }
        if !response.has_focus() {
            model.leave_field(id);
        }
        let error = model.field_error(id);
        speak(ui, response.id, entry.name, None, error.as_deref());
        if error.is_some() {
            let stroke = egui::Stroke::new(1.0, error_color(ui.visuals()));
            ui.painter()
                .rect_stroke(response.rect, 2.0, stroke, egui::StrokeKind::Outside);
        }
        ui.label(quiet_text(ui, config_base::unit(id).0));
        let time = id == keys::TMODE_SVIN_MIN_DUR.id;
        if time
            && let Some(seconds) = model.current_value(id).map(|raw| raw.bits())
            && seconds >= MINUTE_S
        {
            let minutes = config_text::trim_number(seconds as f64 / MINUTE_S as f64);
            ui.label(quiet_text(ui, format!("= {minutes} min")));
        }
    });
}

/// A list of numbers with "Other...", which opens a field.
fn listed(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    entry: &Entry,
    current: RawValue,
    editable: bool,
    list: &[(u64, &str)],
) {
    let id = entry.key.id;
    let in_list = list.iter().any(|(bits, _)| *bits == current.bits());
    let other = model.other_chosen(id) || !in_list || model.refused(id).is_some();
    let text = if other {
        config_text::OTHER_TEXT.to_owned()
    } else {
        config_text::plain(&entry.key, current)
    };
    let mut picked = None;
    let mut wants_other = false;
    combo(ui, entry, &text, editable, |ui| {
        for (bits, name) in list {
            if ui
                .selectable_label(!other && *bits == current.bits(), *name)
                .clicked()
            {
                picked = Some(*bits);
            }
        }
        wants_other = ui
            .selectable_label(other, config_text::OTHER_TEXT)
            .clicked();
    });
    if let Some(bits) = picked {
        model.choose_other(id, false);
        set_raw(model, entry, id, bits);
    }
    if wants_other {
        model.choose_other(id, true);
    }
    if other && picked.is_none() {
        number_field(ui, model, entry, editable);
    }
}

/// Sets the value with the raw bits `bits`.
fn set_raw(model: &mut ConfigModel, entry: &Entry, id: KeyId, bits: u64) {
    let number = RawValue::new(entry.key.kind.size(), bits)
        .ok()
        .and_then(|raw| entry.key.to_number(raw).ok());
    if let Some(number) = number {
        // A refusal shows beside the setting.
        let _ = model.set_number(id, number);
    }
}

/// The field of a number with its unit. Its text stays in the model, so that it
/// belongs to its receiver.
fn number_field(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry, editable: bool) {
    let id = entry.key.id;
    let mut text = model.edit_text(&entry.key);
    ui.horizontal(|ui| {
        let field = egui::TextEdit::singleline(&mut text)
            .id_salt(("config_number", id.value()))
            .desired_width(NUMBER_FIELD_WIDTH);
        let response = ui.add_enabled(editable, field);
        if response.changed() {
            let _ = model.set_number_text(id, &text);
        }
        if !response.has_focus() {
            model.leave_field(id);
        }
        let error = model.refused(id).filter(|_| model.is_editable(id));
        speak(ui, response.id, entry.name, None, error);
        if error.is_some() {
            let stroke = egui::Stroke::new(1.0, error_color(ui.visuals()));
            ui.painter()
                .rect_stroke(response.rect, 2.0, stroke, egui::StrokeKind::Outside);
        }
        if let Some(unit) = entry.key.unit {
            ui.label(quiet_text(ui, unit));
        }
    });
    if id == keys::RATE_NAV.id
        && let Some(text) = model.positions_text()
    {
        ui.label(quiet_text(ui, text));
    }
}

/// The long words of a setting, its stored values and its name in the documents.
fn details(ui: &mut egui::Ui, model: &mut ConfigModel, entry: &Entry, connected: bool) {
    let id = entry.key.id;
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(egui::Label::new(entry.info).wrap());
        let current = model.current_value(id);
        if id == keys::NAVSPG_DYNMODEL.id
            && let Some(limits) = current.and_then(|raw| config_text::movement_limits(raw.bits()))
        {
            ui.label(limits);
        }
        egui::Grid::new(("config_details", id.value())).show(ui, |ui| {
            for title in LAYER_TITLES {
                let title = quiet_text(ui, title).size(QUIET_SIZE);
                ui.add(egui::Label::new(title).extend());
            }
            ui.end_row();
            for layer in LAYERS {
                let note = model.column_note(layer).unwrap_or_default();
                ui.label(format!("{}{note}", model.cell_text(layer, &entry.key)));
            }
            ui.end_row();
        });
        ui.horizontal_wrapped(|ui| {
            // The factory value of a part of a base is nothing: no button.
            let of_card = matches!(
                entry.control,
                Control::Type | Control::Form | Control::Field
            );
            let usable = connected && model.factory_value(id).is_some();
            let factory = egui::Button::new("Use the factory value");
            if !of_card && ui.add_enabled(usable, factory).clicked() {
                model.use_factory(id);
            }
            let lost = connected && !model.busy() && model.is_lost(id);
            if ui
                .add_enabled(lost, egui::Button::new(KEEP_BUTTON))
                .clicked()
            {
                model.ask_keep(Some(id));
            }
            let constant = current.and_then(|raw| keys::value_name(id, raw.bits()));
            let constant = constant.map(|name| format!(", {name}")).unwrap_or_default();
            let fine = config_base::fine_of(id);
            let fine = fine.map_or_else(String::new, |key| format!(", {}", key.name));
            small(
                ui,
                format!("u-blox name: {}{fine}{constant}", entry.key.name),
            );
        });
    });
}

/// `title` after the name of a receiver.
fn named(name: Option<&str>, title: &str) -> String {
    let Some(name) = name else {
        return title.to_owned();
    };
    let mut rest = title.chars();
    let first = rest.next().map(|first| first.to_ascii_lowercase());
    format!("{name}: {}{}", first.unwrap_or_default(), rest.as_str())
}

/// The open dialog, if there is one. Escape and a click outside cancel it. The focus
/// starts on Cancel, so that Return does nothing that cannot be undone.
fn show_dialog(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    connected: bool,
    name: Option<&str>,
) -> Option<ConfigButton> {
    let dialog = model.dialog()?;
    let fresh = model.take_fresh_dialog();
    let screen = ui.ctx().content_rect().size();
    let mut pressed = None;
    let response = egui::Modal::new(egui::Id::unique("config_confirm")).show(ui.ctx(), |ui| {
        ui.set_width(DIALOG_WIDTH.min(screen.x - DIALOG_MARGIN));
        ui.heading(named(name, &dialog.title));
        if let Some(mut boxes) = model.factory_boxes() {
            for part in &mut boxes {
                let tick = egui::Checkbox::new(&mut part.checked, part.label.as_str());
                ui.add_enabled(part.enabled, tick);
            }
            let chosen = |layer| boxes.iter().any(|part| part.layer == layer && part.checked);
            model.set_defaults_layers(chosen(Layer::Bbr), chosen(Layer::Flash));
            if let Some((mut point, held)) = model.factory_point() {
                let tick = egui::Checkbox::new(&mut point, "Delete the stored base point too");
                if ui.add_enabled(held, tick).changed() {
                    model.set_factory_point(point);
                }
            }
        }
        // A long list takes its full height at once, not a row more in each frame.
        let height = (screen.y - DIALOG_FIXED_HEIGHT).max(DIALOG_MARGIN);
        egui::ScrollArea::vertical()
            .max_height(height)
            .min_scrolled_height(height)
            .show(ui, |ui| {
                if let Some(intro) = &dialog.intro {
                    ui.add(egui::Label::new(intro).wrap());
                }
                egui::Grid::new("config_dialog_rows").show(ui, |ui| {
                    for [setting, new, was] in &dialog.rows {
                        ui.label(setting);
                        ui.strong(new);
                        ui.label(quiet_text(ui, was));
                        ui.end_row();
                    }
                });
                for point in &dialog.points {
                    ui.add(egui::Label::new(format!("\u{2022} {point}")).wrap());
                }
            });
        // These lines stay in view, however long the list is.
        for line in &dialog.lines {
            ui.add(egui::Label::new(line).wrap());
        }
        // The action stands at the right, Cancel left of it.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            let ready = connected && model.confirm_ready();
            let ok = ui.add_enabled(ready, accent(ui.visuals(), &dialog.ok));
            if ok.clicked() {
                pressed = Some(ConfigButton::ConfirmOk);
            }
            let cancel = ui.button("Cancel");
            if fresh {
                cancel.request_focus();
            }
            if cancel.clicked() {
                model.confirm_cancel();
            }
        });
    });
    if response.should_close() {
        model.confirm_cancel();
    }
    pressed
}
