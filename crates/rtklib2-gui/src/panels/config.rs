//! The configuration screen: reads the layers of the receiver, edits values, writes
//! them and shows what the receiver kept. The logic is in [`ConfigModel`]; this file
//! draws it and turns clicks into model calls. Only the three buttons of
//! [`ConfigButton`] need tags; the model builds their requests.

use eframe::egui;
use rtklib2_formats::ubx::cfg::{KeyInfo, Layer};

use crate::config_model::{
    ConfigModel, Confirm, Group, InputKind, LAYERS, Preset, confirm_text, group_rows, input_kind,
    layer_name, reset_name, value_text,
};
use crate::panels::keep_together;
use crate::session::ResetKind;

/// The buttons whose action needs tags and builds requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfigButton {
    /// Read all layers.
    Read,
    /// Write changes (RAM, and BBR when chosen; Flash after a confirm).
    Write,
    /// The OK of the open dialog.
    ConfirmOk,
}

/// Width of an input field of a number.
const NUMBER_FIELD_WIDTH: f32 = 70.0;

/// Maximum height of the list in a dialog, so that a long key list scrolls.
const DIALOG_LIST_HEIGHT: f32 = 220.0;

/// The resets that the screen offers, in the order of the buttons.
const RESETS: [ResetKind; 4] = [
    ResetKind::Hot,
    ResetKind::Warm,
    ResetKind::Cold,
    ResetKind::Restart,
];

/// The button that fills the values of `preset`.
fn preset_button(ui: &mut egui::Ui, model: &mut ConfigModel, preset: Preset) -> egui::Response {
    let active = model.preset_active(preset);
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

/// [`show_for`] with a dialog that names no receiver.
#[cfg(test)]
pub(crate) fn show(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    connected: bool,
) -> Option<ConfigButton> {
    show_for(ui, model, connected, None)
}

/// Draws the screen and the open dialog, whose title names the receiver `name`.
/// Returns the button that the user pressed, if it needs tags.
pub(crate) fn show_for(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    connected: bool,
    name: Option<&str>,
) -> Option<ConfigButton> {
    let mut pressed = None;
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(connected, egui::Button::new("Read all layers"))
            .clicked()
        {
            pressed = Some(ConfigButton::Read);
        }
        ui.separator();
        let (mut bbr, mut flash) = model.chosen_layers();
        ui.add_enabled(connected, egui::Checkbox::new(&mut bbr, "also write BBR"));
        ui.add_enabled(
            connected,
            egui::Checkbox::new(&mut flash, "also write Flash (asks first)"),
        );
        model.choose_bbr(bbr);
        model.choose_flash(flash);
        let can_write = connected && model.has_ram_read() && !model.busy();
        if ui
            .add_enabled(can_write, egui::Button::new("Write changes"))
            .on_hover_text("RAM is always written. The values are read back.")
            .clicked()
        {
            pressed = Some(ConfigButton::Write);
        }
    });
    if model.busy() {
        // Write and Back to defaults are off until every request has its report.
        ui.label("Waiting for the receiver. Write and Back to defaults are off until it answers.");
    }
    ui.horizontal_wrapped(|ui| {
        let [first, others @ ..] = Preset::ALL;
        keep_together(ui, "presets", |ui| {
            let word = ui.label("Presets (fill values only):");
            [word, preset_button(ui, model, first)]
        });
        for preset in others {
            preset_button(ui, model, preset);
        }
    });
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                connected && !model.busy(),
                egui::Button::new("Back to defaults"),
            )
            .clicked()
        {
            model.ask_defaults();
        }
        ui.separator();
        for kind in RESETS {
            if ui
                .add_enabled(connected, egui::Button::new(reset_name(kind)))
                .clicked()
            {
                model.ask_reset(kind);
            }
        }
    });
    if model.restart_hint() {
        ui.label("The defaults act after a restart. Use the Restart button.");
    }
    ui.label(model.note());
    ui.separator();
    egui::ScrollArea::vertical().show(ui, |ui| {
        for group in Group::ALL {
            ui.heading(group.title());
            show_group(ui, model, group);
        }
    });
    if let Some(button) = show_dialog(ui, model, connected, name) {
        pressed = Some(button);
    }
    pressed
}

/// The grid of one group.
fn show_group(ui: &mut egui::Ui, model: &mut ConfigModel, group: Group) {
    egui::Grid::new(("config_group", group.title()))
        .striped(true)
        .show(ui, |ui| {
            ui.label("Item");
            ui.label("Edit");
            for layer in LAYERS {
                let note = model.column_note(layer).unwrap_or_default();
                ui.label(format!("{}{note}", layer_name(layer)));
            }
            ui.label("State");
            ui.end_row();
            for row in group_rows(group) {
                show_row(ui, model, &row.info, row.indented);
                ui.end_row();
            }
        });
}

/// One row: the name, the edit widget, the four cells and the state.
fn show_row(ui: &mut egui::Ui, model: &mut ConfigModel, info: &KeyInfo, indented: bool) {
    ui.horizontal(|ui| {
        if indented {
            ui.add_space(ui.spacing().indent);
        }
        let name = egui::RichText::new(info.name);
        // An edited value that differs from RAM shows in bold until it is written.
        ui.label(if model.is_changed(info.id) {
            name.strong()
        } else {
            name
        });
    });
    // The grid takes one cell for each widget that is added to it, and an edit can
    // have a unit and a rate next to its field: all of it goes into one cell.
    ui.horizontal(|ui| show_edit(ui, model, info));
    for layer in LAYERS {
        ui.label(model.cell_text(layer, info));
    }
    let mut state = model
        .item_status(info.id)
        .map(|status| status.text())
        .unwrap_or_default();
    if let Some(reason) = model.refused(info.id) {
        state = reason.to_owned();
    }
    ui.label(state);
}

/// The edit widget of an item, with its unit and rate after it. A widget that cannot
/// be used now is off. It adds more than one widget, so the caller gives it a row of
/// its own inside one grid cell.
fn show_edit(ui: &mut egui::Ui, model: &mut ConfigModel, info: &KeyInfo) {
    let editable = model.is_editable(info.id);
    let Some(current) = model.current_value(info.id) else {
        ui.label("");
        return;
    };
    match input_kind(info) {
        InputKind::Bool => {
            let mut value = current.bits() != 0;
            let response = ui.add_enabled(editable, egui::Checkbox::without_text(&mut value));
            if response.changed() {
                // A refusal shows in the state column.
                let _ = model.set_bool(info.id, value);
            }
        }
        InputKind::Named => {
            let mut chosen = current.bits();
            let selected = value_text(info, current);
            ui.add_enabled_ui(editable, |ui| {
                egui::ComboBox::from_id_salt(("config_named", info.id.value()))
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        for (bits, name) in rtklib2_formats::ubx::cfg::keys::value_names(info.id) {
                            ui.selectable_value(&mut chosen, *bits, *name);
                        }
                    });
            });
            if chosen != current.bits() {
                let _ = model.set_named(info.id, chosen);
            }
        }
        InputKind::Number => {
            let id = egui::Id::unique(("config_number", info.id.value()));
            let mut text = ui
                .data(|data| data.get_temp::<String>(id))
                .unwrap_or_else(|| model.edit_text(info));
            let response = ui.add_enabled(
                editable,
                egui::TextEdit::singleline(&mut text).desired_width(NUMBER_FIELD_WIDTH),
            );
            if response.changed() {
                let _ = model.set_number_text(info.id, &text);
            }
            // While the field has the focus its text is kept, so that a half typed
            // number is not replaced by the value of the model. The focus is read
            // before `data_mut`: `Response::has_focus` locks the context, and a thread
            // that locks it a second time inside `data_mut` never gets the lock (egui
            // 0.38.0, response.rs:405-407, context.rs:1280-1282 and 1322-1324).
            let focused = response.has_focus();
            ui.data_mut(|data| {
                if focused {
                    data.insert_temp(id, text);
                } else {
                    data.remove::<String>(id);
                }
            });
            if let Some(unit) = info.unit {
                ui.label(unit);
            }
            if let Some(rate) = model.rate_text(info.id) {
                ui.label(rate);
            }
        }
    }
}

/// The title of a dialog.
fn dialog_title(confirm: &Confirm) -> String {
    match confirm {
        Confirm::Write { .. } => "Write to Flash".to_owned(),
        Confirm::Defaults { .. } => "Back to defaults".to_owned(),
        Confirm::Reset(kind) => reset_name(*kind).to_owned(),
    }
}

/// The open dialog, if there is one. Escape and a click outside cancel it.
fn show_dialog(
    ui: &mut egui::Ui,
    model: &mut ConfigModel,
    connected: bool,
    name: Option<&str>,
) -> Option<ConfigButton> {
    let confirm = model.confirm().cloned()?;
    let mut pressed = None;
    let response = egui::Modal::new(egui::Id::unique("config_confirm")).show(ui.ctx(), |ui| {
        let title = dialog_title(&confirm);
        ui.heading(name.map_or_else(|| title.clone(), |name| format!("{title}: {name}")));
        if let Confirm::Defaults { bbr, flash } = confirm {
            let (mut bbr, mut flash) = (bbr, flash);
            ui.checkbox(&mut bbr, layer_name(Layer::Bbr));
            ui.checkbox(&mut flash, layer_name(Layer::Flash));
            model.set_defaults_layers(bbr, flash);
        }
        let text = model.confirm().map(confirm_text).unwrap_or_default();
        egui::ScrollArea::vertical()
            .max_height(DIALOG_LIST_HEIGHT)
            .show(ui, |ui| {
                ui.label(text);
            });
        ui.horizontal(|ui| {
            let ok = ui.add_enabled(connected && model.confirm_ready(), egui::Button::new("OK"));
            if ok.clicked() {
                pressed = Some(ConfigButton::ConfirmOk);
            }
            if ui.button("Cancel").clicked() {
                model.confirm_cancel();
            }
        });
    });
    if response.should_close() {
        model.confirm_cancel();
    }
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_model::tests::{loaded_with, ram_fixture};
    use rtklib2_formats::ubx::cfg::{KeyId, RawValue, keys};

    /// A screen in points that is high enough to draw every group.
    const SCREEN: egui::Vec2 = egui::vec2(1280.0, 4000.0);

    /// The grid needs earlier frames to know the widths of its columns.
    const FRAMES: usize = 3;

    /// Largest distance in points between the middles of two texts in one row. The
    /// next row is farther away.
    const ROW_TOLERANCE: f32 = 9.0;

    /// Largest distance in points between the left edges of two texts in one column.
    const LEFT_TOLERANCE: f32 = 1.0;

    /// The headers of the four layers, in the order of the screen.
    const LAYER_HEADERS: [&str; 4] = ["RAM", "BBR", "Flash", "Default"];

    /// A drawn text: its left edge, its middle height and the text.
    #[derive(Clone, Debug)]
    struct Placed {
        left: f32,
        middle: f32,
        text: String,
    }

    fn collect(shape: &egui::epaint::Shape, out: &mut Vec<Placed>) {
        match shape {
            egui::epaint::Shape::Text(text) if !text.galley.text().is_empty() => {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                out.push(Placed {
                    left: rect.left(),
                    middle: rect.center().y,
                    text: text.galley.text().to_owned(),
                });
            }
            egui::epaint::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, out);
                }
            }
            _ => (),
        }
    }

    /// Draws the screen without a window and gives the texts of the last frame.
    fn draw(model: &mut ConfigModel) -> Vec<Placed> {
        let ctx = egui::Context::default();
        let mut placed = Vec::new();
        for _ in 0..FRAMES {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                assert_eq!(show(ui, model, true), None);
            });
            output.textures_delta.clear();
            placed.clear();
            for clipped in &output.shapes {
                collect(&clipped.shape, &mut placed);
            }
        }
        placed
    }

    /// The left edge of the header `name` of the group that holds the row at `middle`.
    fn header_left(placed: &[Placed], name: &str, middle: f32) -> f32 {
        let item = placed
            .iter()
            .filter(|p| p.text == "Item" && p.middle < middle)
            .max_by(|a, b| a.middle.total_cmp(&b.middle))
            .expect("a header row");
        placed
            .iter()
            .find(|p| p.text == name && (p.middle - item.middle).abs() < ROW_TOLERANCE)
            .unwrap_or_else(|| panic!("no header {name}"))
            .left
    }

    /// The middle of the row of `key` and its texts right of the name, from the left.
    fn row(placed: &[Placed], key: &str) -> (f32, Vec<Placed>) {
        let name = placed
            .iter()
            .find(|p| p.text == key)
            .unwrap_or_else(|| panic!("no row {key}"));
        let mut texts: Vec<Placed> = placed
            .iter()
            .filter(|p| (p.middle - name.middle).abs() < ROW_TOLERANCE && p.left > name.left)
            .cloned()
            .collect();
        texts.sort_by(|a, b| a.left.total_cmp(&b.left));
        (name.middle, texts)
    }

    /// What is wrong in the row of `key`: below each layer header stands one text
    /// (the text of `expected`, when given), and nothing stands at State or right
    /// of it.
    fn problems(placed: &[Placed], key: &str, expected: Option<[&str; 4]>) -> Vec<String> {
        let (middle, texts) = row(placed, key);
        let mut bad = Vec::new();
        for (index, header) in LAYER_HEADERS.iter().enumerate() {
            let left = header_left(placed, header, middle);
            let found: Vec<&str> = texts
                .iter()
                .filter(|p| (p.left - left).abs() < LEFT_TOLERANCE)
                .map(|p| p.text.as_str())
                .collect();
            let good = match expected {
                Some(expected) => found == [expected[index]],
                None => found.len() == 1,
            };
            if !good {
                bad.push(format!("{key} {header}: {found:?}"));
            }
        }
        let state = header_left(placed, "State", middle);
        for text in texts.iter().filter(|p| p.left > state - LEFT_TOLERANCE) {
            bad.push(format!("{key} State or right of it: {}", text.text));
        }
        bad
    }

    /// Items with another value in each layer: the key, the raw values and the texts
    /// of RAM, BBR, Flash and Default. The texts are worked out by hand from
    /// UBX-22008968 R01: the scale of CFG-RATE-MEAS is 0.001 s (6.9.18), the names
    /// of CFG-NAVSPG-DYNMODEL are those of Table 27, and the other items are plain
    /// numbers with their unit.
    const NUMBERS: [(&str, KeyId, [u64; 4], [&str; 4]); 5] = [
        (
            "CFG-RATE-MEAS",
            keys::RATE_MEAS.id,
            [1000, 200, 500, 250],
            ["1 s", "0.2 s", "0.5 s", "0.25 s"],
        ),
        (
            "CFG-RATE-NAV",
            keys::RATE_NAV.id,
            [1, 2, 3, 4],
            ["1", "2", "3", "4"],
        ),
        (
            "CFG-NAVSPG-INFIL_MINELEV",
            keys::NAVSPG_INFIL_MINELEV.id,
            [10, 15, 20, 5],
            ["10 deg", "15 deg", "20 deg", "5 deg"],
        ),
        (
            "CFG-NAVSPG-INFIL_MINCNO",
            keys::NAVSPG_INFIL_MINCNO.id,
            [6, 7, 8, 9],
            ["6 dBHz", "7 dBHz", "8 dBHz", "9 dBHz"],
        ),
        (
            "CFG-NAVSPG-DYNMODEL",
            keys::NAVSPG_DYNMODEL.id,
            [4, 0, 2, 3],
            ["AUTOMOT", "PORT", "STAT", "PED"],
        ),
    ];

    /// The values of one layer: those of [`NUMBERS`], else the RAM fixture.
    fn layer_items(layer: Layer) -> Vec<(KeyId, RawValue)> {
        let index = LAYERS.iter().position(|l| *l == layer).unwrap();
        ram_fixture()
            .into_iter()
            .map(|(id, raw)| match NUMBERS.iter().find(|n| n.1 == id) {
                Some(n) => {
                    let size = keys::info(id).unwrap().kind.size();
                    (id, RawValue::new(size, n.2[index]).unwrap())
                }
                None => (id, raw),
            })
            .collect()
    }

    /// The keys of the rows of the screen.
    fn rows() -> impl Iterator<Item = KeyInfo> {
        Group::ALL
            .into_iter()
            .flat_map(group_rows)
            .map(|row| row.info)
    }

    #[test]
    fn each_layer_value_stands_below_its_header() {
        let placed = draw(&mut loaded_with(layer_items).0);
        let mut bad = Vec::new();
        for info in rows() {
            let expected = NUMBERS.iter().find(|n| n.0 == info.name).map(|n| n.3);
            bad.extend(problems(&placed, info.name, expected));
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn a_row_with_no_ram_value_keeps_its_columns() {
        let mut model = loaded_with(|layer| {
            if layer == Layer::Ram {
                Vec::new()
            } else {
                layer_items(layer)
            }
        })
        .0;
        let placed = draw(&mut model);
        let mut bad = Vec::new();
        for info in rows() {
            bad.extend(problems(&placed, info.name, None));
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn a_refusal_stands_below_state() {
        let mut model = loaded_with(layer_items).0;
        assert!(model.set_number_text(keys::RATE_NAV.id, "x").is_err());
        let placed = draw(&mut model);
        let text = placed
            .iter()
            .find(|p| p.text == "this is not a number")
            .expect("the reason");
        let state = header_left(&placed, "State", text.middle);
        assert!((text.left - state).abs() < LEFT_TOLERANCE);
    }

    #[test]
    fn unit_and_rate_stand_in_the_edit_column() {
        let placed = draw(&mut loaded_with(layer_items).0);
        let (middle, texts) = row(&placed, "CFG-RATE-MEAS");
        let edit = header_left(&placed, "Edit", middle);
        let ram = header_left(&placed, "RAM", middle);
        for wanted in ["s", "1 Hz"] {
            let text = texts
                .iter()
                .find(|p| p.text == wanted)
                .unwrap_or_else(|| panic!("no text {wanted}"));
            assert!(
                edit < text.left && text.left < ram,
                "{wanted}: {}",
                text.left
            );
        }
    }
}
