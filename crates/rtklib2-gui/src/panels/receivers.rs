//! The block "Receivers" at the top of the left panel: each receiver with its name, its
//! state, its menu and the two rows of its positions. Also the line that chooses the
//! receiver at the head of the views of one receiver.

use std::time::Instant;

use eframe::egui;

use crate::layers::{LayerAction, LayerList, ListState};
use crate::panels::satellites::{self, SatelliteView};
use crate::position::PositionState;
use crate::receivers::{RECEIVERS_MAX, Receiver, ReceiverId, Receivers};
use crate::track::TrackOrigin;

/// The heading of the block and its button.
const HEADING: &str = "Receivers";
const ADD_TEXT: &str = "Add";

/// Why the button **Add** is off.
const FULL_HOVER: &str = "At most 8 receivers.";

/// Why **Remove** of a connected receiver is off.
const CONNECTED_HOVER: &str = "Disconnect first.";

/// The items of the menu of a receiver.
const RENAME_TEXT: &str = "Rename";
const GO_TO_TEXT: &str = "Go to";
const COPY_TEXT: &str = "Copy latitude, longitude";
const UP_TEXT: &str = "Move up";
const DOWN_TEXT: &str = "Move down";
const REMOVE_TEXT: &str = "Remove";

/// The room between the lines of a receiver and the edge of its background, in points.
const HEAD_MARGIN: egui::Margin = egui::Margin::symmetric(4, 2);

/// The word of a receiver whose connection records.
const RECORDING_TEXT: &str = "recording";

/// The text of the button that opens the menu of an entry.
const MENU_TEXT: &str = "...";
/// The widest field of a name, points.
const FIELD_MOST: f32 = 150.0;
/// The label of the line at the head of a view.
const VIEW_LINE_TEXT: &str = "Receiver";

/// What the user asks for in the block.
pub(crate) enum EntryAction {
    Add,
    Select(ReceiverId),
    Rename(ReceiverId, String),
    /// Show the receiver on the view Map.
    GoTo(ReceiverId),
    /// Put the newest place of the receiver on the clipboard.
    Copy(ReceiverId),
    /// Move the receiver by this many places.
    Move(ReceiverId, isize),
    Remove(ReceiverId),
    /// What a row of a position of this receiver asks for.
    Row(ReceiverId, LayerAction),
}

/// The name that the user types in place of the old one.
struct Renaming {
    id: ReceiverId,
    text: String,
    /// The field has not had the focus yet.
    new: bool,
}

/// The state of the block.
#[derive(Default)]
pub(crate) struct ReceiversPanel {
    renaming: Option<Renaming>,
}

/// What the block shows.
pub(crate) struct Block<'a> {
    pub(crate) receivers: &'a Receivers,
    pub(crate) layers: &'a mut LayerList,
    pub(crate) satellites: &'a mut SatelliteView,
    pub(crate) now: Instant,
}

impl ReceiversPanel {
    /// Draws the block and returns all that the user asks for in this frame, in the
    /// order to do it. A click elsewhere ends a rename and asks for its own thing in
    /// the same frame: the new name comes first.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, block: Block<'_>) -> Vec<EntryAction> {
        let Block {
            receivers,
            layers,
            satellites,
            now,
        } = block;
        let mut asked = Vec::new();
        ui.horizontal(|ui| {
            ui.heading(HEADING);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let room = receivers.len() < RECEIVERS_MAX;
                let add = ui
                    .add_enabled(room, egui::Button::new(ADD_TEXT))
                    .on_disabled_hover_text(FULL_HOVER);
                if add.clicked() {
                    asked.push(EntryAction::Add);
                }
            });
        });
        let selected = receivers.selected().id();
        let several = receivers.len() > 1;
        let mut any_rows = false;
        for (place, one) in receivers.iter().enumerate() {
            let id = one.id();
            let edges = Edges {
                first: place == 0,
                last: place + 1 == receivers.len(),
                removable: receivers.can_remove(id),
                marked: several && id == selected,
                go_to: go_to_origin(one, layers).is_some(),
            };
            ui.push_id(("receiver", id), |ui| {
                self.head(ui, one, &edges, now, &mut asked);
            });
            let tracks = &one.model.tracks;
            let listed = is_listed(one);
            let calculating = one.spp_switch.is_on();
            if listed {
                any_rows = true;
                let state = ListState {
                    connected: one.model.connected,
                    listed,
                    calculating,
                    spp: &one.model.spp,
                };
                if let Some(action) = layers.receiver_rows(ui, id, tracks, state, now) {
                    asked.push(EntryAction::Row(id, action));
                }
                if id == selected {
                    let sat = one.model.live.sat.as_ref();
                    satellites::rows(ui, satellites, sat, calculating, now);
                }
            }
        }
        if any_rows {
            LayerList::notes(ui);
        }
        asked.sort_by_key(|action| !matches!(action, EntryAction::Rename(..)));
        asked
    }

    /// The lines of one receiver: its name, state and menu, then its model, whether it
    /// records and what ended its connection.
    fn head(
        &mut self,
        ui: &mut egui::Ui,
        one: &Receiver,
        edges: &Edges,
        now: Instant,
        asked: &mut Vec<EntryAction>,
    ) {
        let id = one.id();
        let fill = if edges.marked {
            ui.visuals().widgets.inactive.weak_bg_fill
        } else {
            egui::Color32::TRANSPARENT
        };
        let area = ui.scope_builder(egui::UiBuilder::new().sense(egui::Sense::click()), |ui| {
            egui::Frame::NONE
                .fill(fill)
                .inner_margin(HEAD_MARGIN)
                .corner_radius(4)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    self.name_line(ui, one, edges, now, asked);
                    if let Some(text) = second_line(one) {
                        let text = egui::RichText::new(text).weak();
                        ui.add(egui::Label::new(text).selectable(false));
                    }
                    if let Some(error) = one.error() {
                        let text = egui::RichText::new(error).weak();
                        ui.add(egui::Label::new(text).selectable(false).truncate())
                            .on_hover_text(error);
                    }
                });
        });
        if area.response.double_clicked() {
            asked.push(EntryAction::GoTo(id));
        } else if area.response.clicked() {
            asked.push(EntryAction::Select(id));
        }
    }

    /// The name, or the field that renames it, with the state and the menu at the right.
    fn name_line(
        &mut self,
        ui: &mut egui::Ui,
        one: &Receiver,
        edges: &Edges,
        now: Instant,
        asked: &mut Vec<EntryAction>,
    ) {
        let id = one.id();
        let state = state_text(one, now);
        ui.horizontal(|ui| {
            // The name is cut before the state word and the button of the menu.
            let room = (ui.available_width() - tail_width(ui, &state)).max(0.0);
            if self.renaming.as_ref().is_some_and(|r| r.id == id) {
                asked.extend(self.field(ui, id, room));
            } else {
                ui.scope(|ui| {
                    ui.set_max_width(room);
                    ui.add(egui::Label::new(one.name()).selectable(false).truncate());
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                asked.extend(self.menu(ui, one, edges));
                let state = egui::RichText::new(state).weak();
                ui.add(egui::Label::new(state).selectable(false));
            });
        });
    }

    /// The field that renames the entry `id`; the new name when the user is done with
    /// it. Escape leaves the old name; Enter and a click elsewhere take.
    fn field(&mut self, ui: &mut egui::Ui, id: ReceiverId, room: f32) -> Option<EntryAction> {
        let renaming = self.renaming.as_mut().filter(|r| r.id == id)?;
        let field = egui::TextEdit::singleline(&mut renaming.text)
            .desired_width(FIELD_MOST.min(room - ui.spacing().button_padding.x * 2.0));
        let field = ui.add(field);
        if std::mem::take(&mut renaming.new) {
            field.request_focus();
            return None;
        }
        if !field.lost_focus() {
            return None;
        }
        let left = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let text = std::mem::take(&mut renaming.text);
        self.renaming = None;
        (!left).then_some(EntryAction::Rename(id, text))
    }

    fn menu(&mut self, ui: &mut egui::Ui, one: &Receiver, edges: &Edges) -> Option<EntryAction> {
        let id = one.id();
        let has_point = copy_origin(one).is_some();
        let mut asked = None;
        let menu = ui.menu_button(MENU_TEXT, |ui| {
            let item = |ui: &mut egui::Ui, enabled: bool, text: &str| {
                let button = ui.add_enabled(enabled, egui::Button::new(text));
                if button.clicked() {
                    ui.close();
                }
                button
            };
            if item(ui, true, RENAME_TEXT).clicked() {
                self.renaming = Some(Renaming {
                    id,
                    text: one.name().to_owned(),
                    new: true,
                });
            }
            if item(ui, edges.go_to, GO_TO_TEXT).clicked() {
                asked = Some(EntryAction::GoTo(id));
            }
            if item(ui, has_point, COPY_TEXT).clicked() {
                asked = Some(EntryAction::Copy(id));
            }
            if item(ui, !edges.first, UP_TEXT).clicked() {
                asked = Some(EntryAction::Move(id, -1));
            }
            if item(ui, !edges.last, DOWN_TEXT).clicked() {
                asked = Some(EntryAction::Move(id, 1));
            }
            let remove = item(ui, edges.removable, REMOVE_TEXT);
            let remove = if one.has_session() {
                remove.on_disabled_hover_text(CONNECTED_HOVER)
            } else {
                remove
            };
            if remove.clicked() {
                asked = Some(EntryAction::Remove(id));
            }
        });
        let spoken = format!("Menu of {}", one.name());
        menu.response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &spoken));
        asked
    }
}

/// The positions of `one` that have a point, but not the one of rtklib2 while its
/// calculation is off.
fn origins(one: &Receiver) -> impl Iterator<Item = TrackOrigin> {
    let processed = one.spp_switch.is_on();
    let origins = one.model.tracks.tracks().iter().map(|track| track.origin());
    origins.filter(move |origin| processed || !matches!(origin, TrackOrigin::Processed(_)))
}

/// The position of `one` that **Copy** of its lines takes: the one that it reports,
/// else the one of rtklib2.
pub(crate) fn copy_origin(one: &Receiver) -> Option<TrackOrigin> {
    origins(one).min()
}

/// The position of `one` that **Go to** of its lines takes: as [`copy_origin`], of those
/// whose box is on.
pub(crate) fn go_to_origin(one: &Receiver, layers: &LayerList) -> Option<TrackOrigin> {
    origins(one).filter(|&origin| layers.is_shown(origin)).min()
}

/// The width that the state word `state` and the button of the menu take at the right
/// of the first line, with the space before each, in points.
fn tail_width(ui: &egui::Ui, state: &str) -> f32 {
    let width = |text: &str| {
        let galley = egui::WidgetText::from(text).into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Button,
        );
        galley.size().x
    };
    let spacing = ui.spacing();
    width(state) + width(MENU_TEXT) + 2.0 * (spacing.button_padding.x + spacing.item_spacing.x)
}

/// Where an entry stands in the list and how it is drawn.
struct Edges {
    first: bool,
    last: bool,
    removable: bool,
    /// The background of the selected entry, from two entries on.
    marked: bool,
    /// A position of the entry has a box that is on.
    go_to: bool,
}

/// A port was asked for once, so the entry has its rows.
pub(crate) fn is_listed(one: &Receiver) -> bool {
    one.has_session()
        || one.model.connected
        || one.model.has_ended()
        || !one.model.tracks.tracks().is_empty()
}

/// The state of the position that the receiver reports, as the head of its lines says
/// it. The row itself says that a point is one of a base.
fn state_text(one: &Receiver, now: Instant) -> String {
    let states = one.model.position_states(one.spp_switch.is_on(), now);
    match states.raw {
        PositionState::BasePoint => PositionState::Live,
        other => other,
    }
    .text()
}

/// The model of the receiver and whether it records; `None` when there is neither.
fn second_line(one: &Receiver) -> Option<String> {
    let ver = one.model.mon_ver.as_ref();
    let model = ver.and_then(|ver| ver.extension("MOD"));
    let recording = one.model.recording.is_some().then_some(RECORDING_TEXT);
    let parts: Vec<&str> = model.into_iter().chain(recording).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// The line at the head of a view of one receiver, from two receivers on: which one the
/// view shows, with its model and state. Returns the receiver that the user chose.
pub(crate) fn view_line(
    ui: &mut egui::Ui,
    receivers: &Receivers,
    now: Instant,
) -> Option<ReceiverId> {
    let selected = receivers.selected();
    let mut chosen = selected.id();
    ui.horizontal(|ui| {
        ui.label(VIEW_LINE_TEXT);
        egui::ComboBox::from_id_salt("view_receiver")
            .selected_text(selected.name())
            .show_ui(ui, |ui| {
                for one in receivers.iter() {
                    ui.selectable_value(&mut chosen, one.id(), one.name());
                }
            });
        let mut said: Vec<String> = second_line(selected).into_iter().collect();
        let states = selected
            .model
            .position_states(selected.spp_switch.is_on(), now);
        said.push(states.raw.text());
        ui.weak(said.join(", "));
    });
    (chosen != selected.id()).then_some(chosen)
}
