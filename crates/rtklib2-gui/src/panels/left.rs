//! The left panel: the receivers, the connection and the recording of the
//! selected one, the two switches of the message outputs and the list of the
//! files. A selected recording has its own block in the place of the
//! connection and the switches. It scrolls, so that a low window reaches all of
//! it. The choice of the ground map stands below it and stays in view.

use std::time::Instant;

use eframe::egui;
use rtklib2_core::time::Time;

use crate::app::{DeviceOptions, OUTPUTS_STAY_TEXT};
use crate::layers::{LayerAction, LayerList};
use crate::map::ground::{self, Base, Ground};
use crate::map::source::{NAMES, ROADS};
use crate::open::Files;
use crate::panels::connection::{Action, ConnectionPanel, ConnectionView, FIELD_WIDTH};
use crate::panels::receivers::{Block, EntryAction, ReceiversPanel, is_listed, recording_block};
use crate::panels::satellites::SatelliteView;
use crate::receivers::Receivers;

/// The parts of the program that the left panel shows or changes.
pub(crate) struct LeftPanel<'a> {
    /// Every receiver.
    pub(crate) receivers: &'a Receivers,
    /// The block of the receivers.
    pub(crate) block: &'a mut ReceiversPanel,
    /// Port, baud rate and recording file of the selected receiver.
    pub(crate) connection: &'a mut ConnectionPanel,
    /// The state of the connection of the selected receiver.
    pub(crate) view: &'a ConnectionView,
    /// The two switches of the message outputs.
    pub(crate) options: &'a mut DeviceOptions,
    /// The list of the tracks.
    pub(crate) layers: &'a mut LayerList,
    /// The open files.
    pub(crate) files: &'a Files,
    /// The layer of the satellites.
    pub(crate) satellites: &'a mut SatelliteView,
    /// The choice of the ground map.
    pub(crate) ground: &'a mut Ground,
    /// The time of this frame.
    pub(crate) now: Instant,
    /// The moment that the view shows; `None` for the newest.
    pub(crate) moment: Option<Time>,
}

/// What the user asked for in the panel.
#[derive(Default)]
pub(crate) struct Asked {
    /// By the connection part.
    pub(crate) connection: Option<Action>,
    /// In the block of the receivers.
    pub(crate) entry: Vec<EntryAction>,
    /// By the list of the files.
    pub(crate) layer: Option<LayerAction>,
}

/// The width of the free strip at the right of the list, where its scroll bar
/// lies when the list scrolls (points): the right margin of a side panel.
fn bar_room(style: &egui::Style) -> i8 {
    egui::Frame::side_top_panel(style).inner_margin.right
}

/// The frame of the panel. Its right margin is inside the list, under the
/// scroll bar.
pub(crate) fn frame(style: &egui::Style) -> egui::Frame {
    let mut frame = egui::Frame::side_top_panel(style);
    frame.inner_margin.right = 0;
    frame
}

/// Draws the panel and returns what the user asked for.
pub(crate) fn show(ui: &mut egui::Ui, input: LeftPanel<'_>) -> Asked {
    let LeftPanel {
        receivers,
        block: receivers_block,
        connection,
        view,
        options,
        layers,
        files,
        satellites,
        ground,
        now,
        moment,
    } = input;
    // The block at the bottom takes its place first; the rest scrolls above it.
    let block = egui::Panel::bottom("ground_map").frame(egui::Frame::NONE);
    block.show(ui, |ui| {
        ui.set_max_width(FIELD_WIDTH);
        ground_map(ui, ground);
    });
    // The strip is there always: no row changes its width when the bar comes
    // or goes.
    let room = bar_room(ui.style());
    ui.spacing_mut().scroll.bar_width = f32::from(room);
    let strip = egui::Margin {
        right: room,
        ..egui::Margin::ZERO
    };
    egui::ScrollArea::vertical()
        .auto_shrink([true, false])
        .show(ui, |ui| {
            egui::Frame::NONE.inner_margin(strip).show(ui, |ui| {
                // Long texts wrap, so that they do not make the panel wider than
                // the fields.
                ui.set_max_width(FIELD_WIDTH);
                let mut entry = receivers_block.show(
                    ui,
                    Block {
                        receivers,
                        layers,
                        satellites,
                        now,
                        moment,
                    },
                );
                ui.separator();
                let mut action = None;
                let selected = receivers.selected();
                if selected.recording().is_some() {
                    entry.extend(recording_block(ui, selected, view.busy));
                } else {
                    // Ids per receiver: a field keeps its undo history by its
                    // id.
                    let own = ui.push_id(selected.id(), |ui| connection.show(ui, view));
                    action = own.inner;
                    ui.separator();
                    switches(ui, view.connected, options);
                }
                ui.separator();
                let listed = receivers.iter().any(is_listed);
                let layer = layers.show_files(ui, files, listed);
                Asked {
                    connection: action,
                    entry,
                    layer,
                }
            })
        })
        .inner
        .inner
}

/// The two switches of the message outputs.
fn switches(ui: &mut egui::Ui, connected: bool, options: &mut DeviceOptions) {
    ui.add_enabled(
        !connected,
        egui::Checkbox::new(&mut options.gui_messages, "Turn on the GUI messages in RAM"),
    )
    .on_hover_text(format!("Used when the port opens. {OUTPUTS_STAY_TEXT}"));
    ui.checkbox(
        &mut options.raw_measurements,
        "Turn on raw measurements in RAM",
    )
    .on_hover_text(format!("Used when a recording starts. {OUTPUTS_STAY_TEXT}"));
}

/// The side of the mark on the button of the ground map (points).
const MARK_SIDE: f32 = 8.0;

/// The heading and the button with the menu that chooses the ground map.
fn ground_map(ui: &mut egui::Ui, ground: &mut Ground) {
    ui.heading(ground::HEADING);
    let button = egui::Button::new(ground.base.name()).min_size(egui::vec2(FIELD_WIDTH, 0.0));
    let button = ui.add(button);
    // The mark of a list that opens, drawn: the fonts of the program lack it.
    let middle = button.rect.right_center() - egui::vec2(MARK_SIDE, 0.0);
    let half = MARK_SIDE / 2.0;
    let corners = [[-half, -half / 2.0], [half, -half / 2.0], [0.0, half / 2.0]];
    ui.painter().add(egui::Shape::convex_polygon(
        corners.map(|[x, y]| middle + egui::vec2(x, y)).to_vec(),
        ui.visuals().text_color(),
        egui::Stroke::NONE,
    ));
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
    ui.visuals_mut().indent_has_left_vline = false;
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
