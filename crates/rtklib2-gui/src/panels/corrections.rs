//! The view Corrections of one receiver: the state of the connection to a caster, the
//! fields, the boxes, what came and pictures of it.
//!
//! Every text that comes from a caster or a station goes through
//! [`shown_text`](super::shown_text).

use std::time::Instant;

use eframe::egui;

use super::{STALE_COLOR, kind_color, shown_text, value_label};
use crate::corrections::{Corrections, FileState, State};
use crate::layers::{Mark, paint_mark};
use crate::message::{LiveData, STALE_LIMIT, is_stale};
use crate::ntrip_session::{GGA_PERIOD, gga_fix};
use crate::track::SolutionKind;

#[cfg(all(test, debug_assertions))]
mod tests;

/// The heading of the view.
const HEADING: &str = "Corrections from an NTRIP caster";

/// Said in the view of a recording.
const RECORDING_TEXT: &str = "This is a recording. There is no receiver to correct.";
const RECORDING_HINT: &str = "Select a connected receiver, or connect one.";

/// Said below the fields.
const PRIVACY_NOTE: &str = "NTRIP sends the user name and the password without encryption. \
                            The program keeps them only in memory.";

/// The boxes.
const GGA_BOX: &str = "Send my position to the caster (GGA)";
const FORWARD_BOX: &str = "Send the corrections to the receiver";

/// The line of the files while no recording of the caster runs.
const FILE_HINT: &str = "Record in the left panel also saves the corrections, in a file of \
                         their own.";

/// The widest field of the form, points.
const FIELD_WIDTH: f32 = 260.0;

/// The radius of the mark of the state, points.
const STATE_RADIUS: f32 = 6.0;

/// Most characters of the reason of the end in the state line: the reason is cut when
/// it is taken, so this only bounds its escapes.
const STATE_CHARS: usize = 400;

/// What the user asks for in the view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    GetList,
    Connect,
    Disconnect,
}

/// What the view takes of the receiver.
pub(crate) struct Seen<'a> {
    pub(crate) recording: bool,
    pub(crate) live: &'a LiveData,
    pub(crate) now: Instant,
}

/// Draws the view and returns what the user asks for.
pub(crate) fn show(
    ui: &mut egui::Ui,
    corrections: &mut Corrections,
    seen: &Seen<'_>,
) -> Option<Ask> {
    ui.heading(HEADING);
    if seen.recording {
        ui.label(RECORDING_TEXT);
        ui.label(RECORDING_HINT);
        return None;
    }
    let mut asked = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            state_line(ui, corrections, seen.now);
            asked = form(ui, corrections);
            ui.separator();
            boxes(ui, corrections, seen);
            ui.separator();
            file_line(ui, &corrections.file);
        });
    asked
}

/// The mark, the colour and the words of the state at `now`.
fn state_of(corrections: &Corrections, now: Instant) -> (Mark, SolutionKind, String) {
    let data = corrections.received.last_data;
    match &corrections.state {
        State::Idle => (
            Mark::Square,
            SolutionKind::Other,
            "Not connected".to_owned(),
        ),
        State::Connecting => (
            Mark::Diamond,
            SolutionKind::Float,
            "Connecting...".to_owned(),
        ),
        State::Connected => match data {
            Some(at) if !is_stale(at, now, STALE_LIMIT) => {
                (Mark::Circle, SolutionKind::Fix, "Connected".to_owned())
            }
            _ => {
                let what = if data.is_some() {
                    "no new data"
                } else {
                    "waiting for data"
                };
                let words = format!("Connected, {what}");
                (Mark::TriangleUp, SolutionKind::Float, words)
            }
        },
        State::Ended(reason) => {
            let words = format!("Ended: {}", shown_text(reason, STATE_CHARS));
            (Mark::Cross, SolutionKind::Single, words)
        }
    }
}

/// The mark and the words of the state, and the age of the newest data.
fn state_line(ui: &mut egui::Ui, corrections: &Corrections, now: Instant) {
    let (mark, kind, words) = state_of(corrections, now);
    ui.horizontal(|ui| {
        let side = egui::Vec2::splat(2.0 * STATE_RADIUS + 2.0);
        let (rect, response) = ui.allocate_exact_size(side, egui::Sense::hover());
        let color = kind_color(kind, ui.visuals().dark_mode);
        paint_mark(ui.painter(), rect.center(), STATE_RADIUS, mark, color);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, words.as_str()));
        ui.add(egui::Label::new(words.as_str()).wrap());
    });
    if let Some(at) = corrections.received.last_data {
        let seen = corrections.received.seen_at(now);
        let age = seen.saturating_duration_since(at).as_secs_f64();
        let stale = is_stale(at, now, STALE_LIMIT);
        value_label(ui, format!("Last data {age:.1} s ago"), stale);
    }
}

/// One line of a field with its name.
fn field(ui: &mut egui::Ui, name: &str, text: &mut String, password: bool) -> bool {
    let label = ui.label(name);
    let width = FIELD_WIDTH.min(ui.available_width());
    let edit = egui::TextEdit::singleline(text)
        .password(password)
        .desired_width(width);
    let changed = ui.add(edit).labelled_by(label.id).changed();
    ui.end_row();
    changed
}

/// The fields and the buttons.
fn form(ui: &mut egui::Ui, corrections: &mut Corrections) -> Option<Ask> {
    let busy = corrections.is_busy();
    let form = &mut corrections.form;
    ui.add_enabled_ui(!busy, |ui| {
        egui::Grid::new("corrections_form")
            .num_columns(2)
            .show(ui, |ui| {
                field(ui, "Caster", &mut form.caster, false);
                field(ui, "Port", &mut form.port, false);
                field(ui, "User", &mut form.user, false);
                field(ui, "Password", &mut form.password.0, true);
                // A mountpoint of a list is shown with its escapes; it stays as it is
                // until the user types.
                let mut shown = shown_text(&form.mountpoint, usize::MAX);
                if field(ui, "Mountpoint", &mut shown, false) {
                    form.mountpoint = shown;
                }
            });
    });
    let note = egui::RichText::new(PRIVACY_NOTE).weak();
    ui.add(egui::Label::new(note).wrap());
    let mut asked = None;
    ui.horizontal_wrapped(|ui| {
        for (enabled, text, ask) in [
            (!busy, "Get the list", Ask::GetList),
            (!busy, "Connect", Ask::Connect),
            (busy, "Disconnect", Ask::Disconnect),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(text)).clicked() {
                asked = Some(ask);
            }
        }
    });
    if let Some(error) = &corrections.input_error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    asked
}

/// The line below the box of the position.
fn gga_text(corrections: &Corrections, seen: &Seen<'_>) -> String {
    let fresh = seen
        .live
        .pvt
        .as_ref()
        .is_some_and(|pvt| !pvt.is_stale(seen.now));
    if !fresh || gga_fix(seen.live, seen.now).is_none() {
        return "No position is sent: the receiver has no fix.".to_owned();
    }
    let every = format!("Every {} s.", GGA_PERIOD.as_secs());
    match corrections.gga_sent {
        Some(at) => {
            let age = corrections.received.seen_at(seen.now);
            let age = age.saturating_duration_since(at).as_secs();
            format!("{every} Last sent {age} s ago.")
        }
        None => every,
    }
}

/// The line below the box of the receiver.
fn forward_text(corrections: &Corrections) -> String {
    if !corrections.has_port() {
        return "Nothing is sent: the receiver is not connected.".to_owned();
    }
    let (written, waiting, left_out) = corrections.forwarded();
    format!("Sent {written} messages, waiting {waiting}, left out {left_out}.")
}

fn boxes(ui: &mut egui::Ui, corrections: &mut Corrections, seen: &Seen<'_>) {
    let mut gga = corrections.gga();
    if ui.checkbox(&mut gga, GGA_BOX).changed() {
        corrections.set_gga(gga);
    }
    if gga {
        let text = egui::RichText::new(gga_text(corrections, seen)).weak();
        ui.add(egui::Label::new(text).wrap());
    }
    let mut forward = corrections.forward();
    if ui.checkbox(&mut forward, FORWARD_BOX).changed() {
        corrections.set_forward(forward);
    }
    if forward {
        let text = egui::RichText::new(forward_text(corrections)).weak();
        ui.add(egui::Label::new(text).wrap());
    }
}

/// What the file of the corrections does.
fn file_line(ui: &mut egui::Ui, file: &FileState) {
    let (text, warning) = match file {
        FileState::None => (FILE_HINT.to_owned(), false),
        FileState::Recording { path, bytes } => {
            let path = path.display();
            (
                format!("Recording the corrections to {path}: {bytes} bytes"),
                false,
            )
        }
        FileState::Saved { path, bytes } => {
            let path = path.display();
            (format!("Corrections saved: {path}, {bytes} bytes"), false)
        }
        FileState::Failed(text) => (text.clone(), true),
    };
    let text = egui::RichText::new(text);
    let color = if warning {
        ui.visuals().warn_fg_color
    } else {
        STALE_COLOR
    };
    ui.add(egui::Label::new(text.color(color)).wrap());
}
