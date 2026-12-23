//! The left panel: the connection, the recording, the two switches of the message
//! outputs and the list of the tracks. It scrolls, so that a low window reaches all of
//! it. The choice of the ground map stands below it and stays in view.

use std::time::Instant;

use eframe::egui;

use crate::app::{DeviceOptions, OUTPUTS_STAY_TEXT};
use crate::layers::{LayerAction, LayerList};
use crate::map::ground::{self, Base, Ground};
use crate::map::source::{NAMES, ROADS};
use crate::panels::connection::{Action, ConnectionPanel, ConnectionView, FIELD_WIDTH};
use crate::track::TrackStore;

/// The parts of the program that the left panel shows or changes.
pub(crate) struct LeftPanel<'a> {
    /// Port, baud rate and recording file.
    pub(crate) connection: &'a mut ConnectionPanel,
    /// The state of the connection.
    pub(crate) view: &'a ConnectionView,
    /// The two switches of the message outputs.
    pub(crate) options: &'a mut DeviceOptions,
    /// The tracks of the connection.
    pub(crate) tracks: &'a TrackStore,
    /// The list of the tracks.
    pub(crate) layers: &'a mut LayerList,
    /// The choice of the ground map.
    pub(crate) ground: &'a mut Ground,
    /// The time of this frame.
    pub(crate) now: Instant,
}

/// What the user asked for in the panel.
#[derive(Default)]
pub(crate) struct Asked {
    /// By the connection part.
    pub(crate) connection: Option<Action>,
    /// By a row of the list of the tracks.
    pub(crate) layer: Option<LayerAction>,
}

/// Draws the panel and returns what the user asked for.
pub(crate) fn show(ui: &mut egui::Ui, input: LeftPanel<'_>) -> Asked {
    let LeftPanel {
        connection,
        view,
        options,
        tracks,
        layers,
        ground,
        now,
    } = input;
    // The block at the bottom takes its place first; the rest scrolls above it.
    egui::Panel::bottom("ground_map").show(ui, |ui| {
        ui.set_max_width(FIELD_WIDTH);
        ground_map(ui, ground);
    });
    egui::ScrollArea::vertical()
        .auto_shrink([true, false])
        .show(ui, |ui| {
            // Long texts wrap, so that they do not make the panel wider than the fields.
            ui.set_max_width(FIELD_WIDTH);
            let action = connection.show(ui, view);
            ui.separator();
            ui.add_enabled(
                !view.connected,
                egui::Checkbox::new(&mut options.gui_messages, "Turn on the GUI messages in RAM"),
            )
            .on_hover_text(format!("Used when the port opens. {OUTPUTS_STAY_TEXT}"));
            ui.checkbox(
                &mut options.raw_measurements,
                "Turn on raw measurements in RAM",
            )
            .on_hover_text(format!("Used when a recording starts. {OUTPUTS_STAY_TEXT}"));
            ui.separator();
            Asked {
                connection: action,
                layer: layers.show(ui, tracks, view.connected, now),
            }
        })
        .inner
}

/// The heading and the button with the menu that chooses the ground map.
fn ground_map(ui: &mut egui::Ui, ground: &mut Ground) {
    ui.heading(ground::HEADING);
    let button = egui::Button::new(ground.base.name()).min_size(egui::vec2(FIELD_WIDTH, 0.0));
    let button = ui.add(button);
    // A screen reader tells it apart from the heading.
    let spoken = format!(
        "Choose {}: {}",
        ground::HEADING.to_lowercase(),
        ground.base.name()
    );
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &spoken));
    egui::Popup::menu(&button)
        .align(egui::RectAlign::TOP_START)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| menu(ui, ground));
}

/// The entries of the menu, each with its second line.
fn menu(ui: &mut egui::Ui, ground: &mut Ground) {
    let second = |ui: &mut egui::Ui, text: &str| {
        ui.indent("detail", |ui| ui.weak(text));
    };
    for base in Base::ALL {
        if base == Base::World {
            ui.separator();
        }
        ui.radio_value(&mut ground.base, base, base.name());
        ui.push_id(base.name(), |ui| second(ui, base.detail()));
        if base == Base::Satellite {
            ui.add_enabled_ui(ground.base == Base::Satellite, |ui| {
                ui.indent("layers", |ui| {
                    ui.checkbox(&mut ground.names, NAMES.name);
                    ui.checkbox(&mut ground.roads, ROADS.name);
                });
            });
        }
    }
}
