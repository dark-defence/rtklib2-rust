//! The block "Receivers" at the top of the left panel: each receiver with its name, its
//! state, its menu and the rows of its positions. A recording is an entry too, with
//! its own block below the list. Also the line that chooses the receiver at the head of
//! the views of one receiver.

use std::time::Instant;

use eframe::egui;
use rtklib2_core::time::Time;

use crate::corrections::distance_m;
use crate::job::Progress;
use crate::layers::{LayerAction, LayerList, ListState, UNWEIGHTED_WORD, blank_box_and_mark};
use crate::panels::distance_text;
use crate::panels::rinex::make_rinex_button;
use crate::panels::satellites::{self, SatelliteView, receiver_position};
use crate::position::PositionState;
use crate::receivers::{RECEIVERS_MAX, Receiver, ReceiverId, Receivers};
use crate::recording::{Again, CHANGED_TEXT, Facts, NO_TIME_TEXT, State, Unread};
use crate::replay::Replay;
use crate::rinex;
use crate::satellites::past::SkyAt;
use crate::solution_file::grouped;
use crate::track::TrackOrigin;

/// The heading of the block and its button.
const HEADING: &str = "Receivers";
const ADD_TEXT: &str = "Add";

/// Why the button **Add** is off.
const FULL_HOVER: &str = "At most 8 receivers and recordings.";

/// Why **Remove** of a connected receiver is off.
const CONNECTED_HOVER: &str = "Disconnect first.";

/// The items of the menu of a receiver.
const RENAME_TEXT: &str = "Rename";
const GO_TO_TEXT: &str = "Go to";
const COPY_TEXT: &str = "Copy latitude, longitude";
const UP_TEXT: &str = "Move up";
const DOWN_TEXT: &str = "Move down";
const REMOVE_TEXT: &str = "Remove";
/// The item and the button that take a recording out of the list.
const CLOSE_TEXT: &str = "Close";

/// The word of an entry of a recording, and the heading of its block.
const RECORDING_WORD: &str = "Recording";
/// Said of a recording that waits for the one before it, and its button.
const WAITING_TEXT: &str = "Waiting";
const CANCEL_TEXT: &str = "Cancel";

/// The button that computes the position again, without the weight.
pub(crate) const AGAIN_TEXT: &str = "Compute without weight";
const AGAIN_HOVER: &str = "Computes the position again from the same recording, without \
                           the weight by signal strength. The first track stays.";

/// The room between the lines of a receiver and the edge of its background, in points.
const HEAD_MARGIN: egui::Margin = egui::Margin::symmetric(4, 2);

/// The row of the base station of a receiver.
const BASE_TEXT: &str = "Base station";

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
    /// Show the base station of this receiver on the map, or not.
    ShowBase(ReceiverId, bool),
    /// What a row of a position of this receiver asks for.
    Row(ReceiverId, LayerAction),
    /// Open the window that makes RINEX files at the file of this recording.
    MakeRinex(ReceiverId),
    /// Compute the position of this recording without the weight.
    ComputeAgain(ReceiverId),
    /// Take the track without the weight away, or stop the computation that makes it.
    DropAgain(ReceiverId),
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
    /// The moment that the view shows; `None` for the newest.
    pub(crate) moment: Option<Time>,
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
            moment,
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
                    recording: one.recording().is_some(),
                    calculating,
                    spp: &one.model.spp,
                };
                if let Some(action) = layers.receiver_rows(ui, id, tracks, state) {
                    asked.push(EntryAction::Row(id, action));
                }
                again_row(ui, one, &mut asked);
                if id == selected {
                    let model = &one.model;
                    let sat = model.live.sat.as_ref();
                    let (_, seen_at) = one.times(now);
                    let recording = one.recording().is_some();
                    let at = SkyAt::of(
                        &model.past,
                        &model.satellites,
                        sat,
                        moment,
                        recording,
                        seen_at,
                    );
                    satellites::rows(ui, satellites, at.as_ref(), calculating, recording);
                }
            }
            base_row(ui, one, moment, &mut asked);
        }
        if any_rows {
            layers.notes(ui);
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
                    reading(ui, one, asked);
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
            let remove = if one.recording().is_some() {
                CLOSE_TEXT
            } else {
                REMOVE_TEXT
            };
            let remove = item(ui, edges.removable, remove);
            let remove = if one.has_session() || one.corrections.is_open() {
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
/// else the one of rtklib2, else the one without the weight.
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

/// The row of the base station of the corrections of `one`, once its position came:
/// the box of the map and how far it is from the receiver at the moment.
fn base_row(ui: &mut egui::Ui, one: &Receiver, moment: Option<Time>, asked: &mut Vec<EntryAction>) {
    let Some(station) = one.corrections.base() else {
        return;
    };
    ui.horizontal(|ui| {
        let mut on = one.corrections.show_base;
        let tick = ui.add(egui::Checkbox::without_text(&mut on));
        let label = format!("Show base station of {}", one.name());
        tick.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, label.as_str())
        });
        if tick.changed() {
            asked.push(EntryAction::ShowBase(one.id(), on));
        }
        ui.add(egui::Label::new(BASE_TEXT).selectable(false));
        if let Some(receiver) = receiver_position(&one.model.tracks, moment) {
            let distance = distance_text(distance_m(station, receiver));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(distance).selectable(false));
            });
        }
    });
}

/// Below the name of a recording that is not read: its progress, or why it is not.
fn reading(ui: &mut egui::Ui, one: &Receiver, asked: &mut Vec<EntryAction>) {
    let Some(recording) = one.recording() else {
        return;
    };
    let part = match &recording.state {
        State::Ready(_) => return,
        State::Failed(unread) => {
            let text = match unread {
                Unread::NoTime => NO_TIME_TEXT,
                Unread::Text(text) => text,
            };
            let text = egui::RichText::new(text).weak();
            ui.add(egui::Label::new(text).selectable(false).wrap());
            return;
        }
        State::Waiting => None,
        State::Reading(job) => Some(part_done(job.progress())),
    };
    ui.horizontal(|ui| {
        if cancel_and_progress(ui, part) {
            asked.push(EntryAction::Remove(one.id()));
        }
    });
}

/// **Cancel** and how far a reading is, or that it waits (`part` is `None`). True:
/// **Cancel** was clicked.
fn cancel_and_progress(ui: &mut egui::Ui, part: Option<f32>) -> bool {
    let cancel = ui.button(CANCEL_TEXT).clicked();
    match part {
        Some(part) => ui.add(egui::ProgressBar::new(part).show_percentage()),
        None => ui.weak(WAITING_TEXT),
    };
    cancel
}

/// How far the work of `job` is, from 0 to 1.
fn part_done(progress: &Progress) -> f32 {
    progress.done() as f32 / progress.total().max(1) as f32
}

/// The row of the track without the weight while it is not computed: its progress and
/// **Cancel**.
fn again_row(ui: &mut egui::Ui, one: &Receiver, asked: &mut Vec<EntryAction>) {
    let part = match one.recording().map(|recording| &recording.again) {
        Some(Again::Waiting) => None,
        Some(Again::Running(job)) => Some(part_done(job.progress())),
        Some(Again::Idle | Again::Failed(_)) | None => return,
    };
    ui.horizontal(|ui| {
        blank_box_and_mark(ui);
        ui.add(egui::Label::new(UNWEIGHTED_WORD).selectable(false));
    });
    ui.horizontal(|ui| {
        blank_box_and_mark(ui);
        if cancel_and_progress(ui, part) {
            asked.push(EntryAction::DropAgain(one.id()));
        }
    });
}

/// A port was asked for once, or the recording was read, so the entry has its rows.
pub(crate) fn is_listed(one: &Receiver) -> bool {
    if let Some(recording) = one.recording() {
        return recording.facts().is_some();
    }
    one.has_session()
        || one.model.connected
        || one.model.has_ended()
        || !one.model.tracks.tracks().is_empty()
}

/// The state of the position that the receiver reports, as the head of its lines says
/// it. The row itself says that a point is one of a base.
fn state_text(one: &Receiver, now: Instant) -> String {
    if one.recording().is_some() {
        return String::new();
    }
    let states = one.model.position_states(one.spp_switch.is_on(), now);
    match states.raw {
        PositionState::BasePoint => PositionState::Live,
        other => other,
    }
    .text()
}

/// The model of the receiver and whether it records; `None` when there is neither. Of a
/// recording: the word and how long it is.
fn second_line(one: &Receiver) -> Option<String> {
    if let Some(recording) = one.recording() {
        let long = recording.facts().map(|facts| {
            let seconds = facts.end - facts.start;
            format!(", {}", duration_text(seconds))
        });
        return Some(format!("{RECORDING_WORD}{}", long.unwrap_or_default()));
    }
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
        ui.weak(view_words(selected, now));
    });
    (chosen != selected.id()).then_some(chosen)
}

/// What the line at the head of a view says of `one` behind its name: of a recording the
/// time of what is shown.
fn view_words(one: &Receiver, now: Instant) -> String {
    if let Some(recording) = one.recording() {
        let shown = one.replay().and_then(Replay::shown).map(|(time, _)| time);
        let end = recording.facts().map(|facts| {
            let (_, clock) = date_and_clock(shown.unwrap_or(facts.end), 1);
            format!(", {clock} GPST")
        });
        let word = RECORDING_WORD.to_lowercase();
        return format!("{word}{}", end.unwrap_or_default());
    }
    let mut said: Vec<String> = second_line(one).into_iter().collect();
    let states = one.model.position_states(one.spp_switch.is_on(), now);
    said.push(states.raw.text());
    said.join(", ")
}

/// The date, as `2026-01-01`, and the time of day of `time` with `decimals`.
fn date_and_clock(time: Time, decimals: usize) -> (String, String) {
    let text = time.format(decimals);
    let (date, clock) = text.split_once(' ').unwrap_or_default();
    (date.replace('/', "-"), clock.to_owned())
}

/// The first and the last time, with the date of the last one only when it is another.
fn span_text(start: Time, end: Time) -> String {
    let (first_day, first) = date_and_clock(start, 0);
    let (last_day, last) = date_and_clock(end, 0);
    let last_day = (last_day != first_day).then(|| format!("{last_day}, "));
    let last_day = last_day.unwrap_or_default();
    format!("{first_day}, {first} to {last_day}{last} GPST")
}

/// How long `seconds` are, in the two largest units that fit.
fn duration_text(seconds: f64) -> String {
    let whole = seconds.round() as u64;
    let (hours, minutes) = (whole / 3600, whole / 60 % 60);
    if hours > 0 {
        format!("{hours} h {minutes} min")
    } else if minutes > 0 {
        format!("{minutes} min")
    } else {
        format!("{whole} s")
    }
}

/// `number` with its word, in the plural but for one.
fn counted(number: usize, word: &str) -> String {
    let ending = if number == 1 { "" } else { "s" };
    format!("{} {word}{ending}", grouped(number))
}

/// The lines of the facts of a recording.
fn fact_lines(facts: &Facts) -> Vec<String> {
    let size = rinex::text::size(facts.bytes);
    let positions = counted(facts.positions, "position");
    let mut lines = vec![
        span_text(facts.start, facts.end),
        format!("{size}, {positions}"),
    ];
    if let Some(left_out) = facts.left_out {
        let (_, first) = date_and_clock(facts.start, 0);
        let (_, last) = date_and_clock(facts.end, 0);
        lines.push(format!(
            "Time jumps in this recording. Shown: {first} to {last}, the longest stretch. \
             {} left out.",
            counted(left_out, "epoch")
        ));
    }
    lines
}

/// The block of a recording, in the place of the connection of a receiver: what
/// it holds, **Make RINEX...** and **Close**. `busy`: why no RINEX files can be
/// made now.
pub(crate) fn recording_block(
    ui: &mut egui::Ui,
    one: &Receiver,
    busy: Option<&'static str>,
) -> Option<EntryAction> {
    let recording = one.recording()?;
    ui.label(RECORDING_WORD);
    // While it is read, the entry has the progress and Cancel.
    let rinex = match &recording.state {
        State::Waiting | State::Reading(_) => return None,
        State::Ready(facts) => {
            for line in fact_lines(facts) {
                ui.add(egui::Label::new(egui::RichText::new(line).weak()).wrap());
            }
            true
        }
        State::Failed(unread) => *unread == Unread::NoTime,
    };
    if one.replay().is_some_and(Replay::changed) {
        let text = egui::RichText::new(CHANGED_TEXT).color(ui.visuals().warn_fg_color);
        ui.add(egui::Label::new(text).wrap());
    }
    let changed = one.replay().is_some_and(Replay::changed);
    if let Again::Failed(text) = &recording.again
        && !changed
    {
        let text = egui::RichText::new(text).color(ui.visuals().warn_fg_color);
        ui.add(egui::Label::new(text).wrap());
    }
    let mut asked = None;
    ui.horizontal_wrapped(|ui| {
        if rinex && make_rinex_button(ui, busy) {
            asked = Some(EntryAction::MakeRinex(one.id()));
        }
        if ui.button(CLOSE_TEXT).clicked() {
            asked = Some(EntryAction::Remove(one.id()));
        }
    });
    if one.offers_again() {
        let button = ui.button(AGAIN_TEXT).on_hover_text(AGAIN_HOVER);
        if button.clicked() {
            asked = Some(EntryAction::ComputeAgain(one.id()));
        }
    }
    asked
}
