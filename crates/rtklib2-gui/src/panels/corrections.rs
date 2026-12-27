//! The view Corrections of one receiver: the state of the connection to a caster, the
//! fields, the boxes, what came and pictures of it.
//!
//! Every text that comes from a caster or a station goes through
//! [`shown_text`](super::shown_text).

use std::time::{Duration, Instant};

use eframe::egui;
use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};
use rtklib2_formats::ntrip::SourceTableEntry;

use super::dashboard::{LINE_COLOR, LineData, PlotSpec, time_plot};
use super::plots::Y_AXIS_WIDTH;
use super::{distance_text, kind_color, number_text, place_text, shown_text, value_label};
use crate::corrections::{Corrections, FileState, State, Table, distance_m, station_position};
use crate::history::HISTORY_WINDOW;
use crate::layers::{Mark, paint_mark};
use crate::message::{LiveData, RATE_WINDOW, STALE_LIMIT, is_stale};
use crate::ntrip_session::{GGA_PERIOD, gga_fix};
use crate::track::SolutionKind;

mod satellites;
#[cfg(all(test, debug_assertions))]
mod tests;
mod timeline;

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

/// Said while the age limit of the receiver for corrections is 0.
const AGE_LIMIT_WARNING: &str = "The receiver does not use the corrections: its age limit \
                                 for them (CFG-NAVSPG-CONSTR_DGNSSTO) is 0 s. This program \
                                 does not change it. Set it with another program, such as \
                                 u-center, for example to 60 s.";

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

/// Most characters of a cell of the list and of its hover text.
const CELL_CHARS: usize = 64;
const HOVER_CHARS: usize = 300;

/// The columns of the list and the part of the width that each takes.
const COLUMNS: [(&str, f32); 6] = [
    ("Mountpoint", 0.23),
    ("Format", 0.16),
    ("Systems", 0.21),
    ("Country", 0.10),
    ("Distance", 0.12),
    ("Wants position", 0.18),
];

/// The space between two columns, points.
const COLUMN_GAP: f32 = 6.0;

/// The height of the list, points; more rows scroll.
const TABLE_HEIGHT: f32 = 200.0;

/// The height of the table of the messages, points; more rows scroll.
const MESSAGES_HEIGHT: f32 = 300.0;

/// The widest column of that table, points.
const MESSAGE_COLUMN_WIDTH: f32 = 100.0;

/// The decimals of the place of a base station in degrees, under 2 cm on the ground,
/// and of its height (m).
const PLACE_DECIMALS: usize = 7;
const HEIGHT_DECIMALS: usize = 3;

/// Said of a value of the base station that no message gave.
const NOT_SENT_YET: &str = "not sent yet";

/// The shorter time of the plots; the longer one is [`HISTORY_WINDOW`].
const SHORT_RANGE: Duration = Duration::from_secs(120);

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
    /// The position of the receiver in ECEF (m).
    pub(crate) receiver: Option<[f64; 3]>,
    /// The receiver said that its age limit for corrections is 0.
    pub(crate) age_limit_is_zero: bool,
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
            table(ui, corrections, seen.receiver);
            ui.separator();
            boxes(ui, corrections, seen);
            ui.separator();
            file_line(ui, &corrections.file);
            ui.separator();
            received(ui, corrections, seen.now);
            ui.separator();
            let range = range_choice(ui, corrections);
            data_rate(ui, corrections, range, seen.now);
            timeline::show(ui, &corrections.received, range, seen.now);
            ui.separator();
            messages(ui, corrections, seen.now);
            ui.separator();
            base_station(ui, corrections, seen.receiver, seen.now);
            ui.separator();
            satellites::show(ui, &corrections.received, seen.live, seen.now);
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

/// One row of the list: its cells in the widths of [`COLUMNS`].
fn table_row(
    ui: &mut egui::Ui,
    cells: [&str; 6],
    strong: bool,
    sense: egui::Sense,
) -> egui::Response {
    let height = ui.text_style_height(&egui::TextStyle::Body);
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), sense);
    if sense.senses_click() && response.hovered() {
        let fill = ui.visuals().widgets.hovered.weak_bg_fill;
        ui.painter().rect_filled(rect, 0.0, fill);
    }
    let color = if strong {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let mut left = rect.left();
    for (cell, (_, part)) in cells.into_iter().zip(COLUMNS) {
        let room = width * part;
        let galley = egui::WidgetText::from(cell).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            (room - COLUMN_GAP).max(0.0),
            egui::TextStyle::Body,
        );
        ui.painter()
            .galley(egui::pos2(left, rect.top()), galley, color);
        left += room;
    }
    response
}

/// The texts of the row of `entry`, `away` metres from the receiver.
fn cells(entry: &SourceTableEntry, away: Option<f64>) -> [String; 6] {
    let text = |text: &str| shown_text(text, CELL_CHARS);
    let wants = match entry.nmea {
        Some(1) => "yes",
        Some(0) => "no",
        _ => "",
    };
    [
        text(&entry.mountpoint),
        text(&entry.format),
        text(&entry.systems),
        text(&entry.country),
        away.map(distance_text).unwrap_or_default(),
        wants.to_owned(),
    ]
}

/// What the pointer on the row of `entry` says.
fn row_hover(entry: &SourceTableEntry) -> String {
    [&entry.identifier, &entry.format_details, &entry.network]
        .map(|text| shown_text(text, HOVER_CHARS))
        .join("\n")
}

/// The list of mountpoints of the caster, or what became of its reading. A click on a
/// row takes its mountpoint, when the fields can change.
fn table(ui: &mut egui::Ui, corrections: &mut Corrections, receiver: Option<[f64; 3]>) {
    corrections.follow_form();
    let count = match &corrections.table {
        Table::None => return,
        Table::Reading(_) => {
            ui.label("Reading the list...");
            return;
        }
        Table::Failed(text) => {
            ui.add(egui::Label::new(text.as_str()).wrap());
            return;
        }
        Table::Rows(entries) => entries.len(),
    };
    if count == 0 {
        ui.label("The caster lists no mountpoint.");
        return;
    }
    let sense = if corrections.is_busy() {
        egui::Sense::hover()
    } else {
        egui::Sense::click()
    };
    table_row(
        ui,
        COLUMNS.map(|(name, _)| name),
        true,
        egui::Sense::hover(),
    );
    let height = ui.text_style_height(&egui::TextStyle::Body);
    let rows = corrections.rows(receiver).to_vec();
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt("source_table")
        .max_height(TABLE_HEIGHT)
        .auto_shrink([false, true])
        .show_rows(ui, height, rows.len(), |ui, shown| {
            let Table::Rows(entries) = &corrections.table else {
                return;
            };
            for &(row, away) in &rows[shown] {
                let entry = &entries[row];
                let texts = cells(entry, away);
                let chosen = entry.mountpoint == corrections.form.mountpoint;
                let response = table_row(ui, texts.each_ref().map(String::as_str), chosen, sense);
                let name = texts[0].clone();
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, chosen, name.as_str())
                });
                if response.on_hover_text(row_hover(entry)).clicked() {
                    picked = Some(row);
                }
            }
        });
    if let Some(row) = picked {
        corrections.pick(row);
    }
}

/// The line below the box of the position.
fn gga_text(corrections: &Corrections, seen: &Seen<'_>) -> String {
    if corrections.state != State::Connected {
        return "No position is sent: the caster is not connected.".to_owned();
    }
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
            let age = seen.now.saturating_duration_since(at).as_secs();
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
    // Messages that wait still go out after the caster is gone.
    if corrections.state != State::Connected && waiting == 0 {
        return "Nothing is sent: the caster is not connected.".to_owned();
    }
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
        if seen.age_limit_is_zero {
            let color = ui.visuals().warn_fg_color;
            let text = egui::RichText::new(AGE_LIMIT_WARNING).color(color);
            ui.add(egui::Label::new(text).wrap());
        }
    }
}

/// What the file of the corrections does. Grey means old data in this view, so the line
/// of a file has the colour of the text.
fn file_line(ui: &mut egui::Ui, file: &FileState) {
    let text = match file {
        FileState::None => egui::RichText::new(FILE_HINT).weak(),
        FileState::Recording { path, bytes } => {
            let path = path.display();
            egui::RichText::new(format!(
                "Recording the corrections to {path}: {bytes} bytes"
            ))
        }
        FileState::Saved { path, bytes } => {
            let path = path.display();
            egui::RichText::new(format!("Corrections saved: {path}, {bytes} bytes"))
        }
        FileState::Failed(text) => {
            egui::RichText::new(text.as_str()).color(ui.visuals().warn_fg_color)
        }
    };
    ui.add(egui::Label::new(text).wrap());
}

/// True when the values that came are grey: the newest data is old, or the connection
/// has ended.
fn grey(corrections: &Corrections, now: Instant) -> bool {
    let received = &corrections.received;
    received.ended_at.is_some()
        || received
            .last_data
            .is_some_and(|at| is_stale(at, now, STALE_LIMIT))
}

/// What came in all.
fn received(ui: &mut egui::Ui, corrections: &Corrections, now: Instant) {
    ui.strong("Received");
    let grey = grey(corrections, now);
    let received = &corrections.received;
    egui::Grid::new("corrections_received")
        .num_columns(2)
        .show(ui, |ui| {
            for (name, value) in [
                ("Bytes", received.bytes),
                ("Bad checksums", received.reader.bad_crc),
                ("Skipped bytes", received.reader.skipped_bytes),
            ] {
                ui.label(name);
                value_label(ui, value.to_string(), grey);
                ui.end_row();
            }
        });
}

/// The table of the messages by their number, seen at the end of the connection. A
/// caster can send 4096 numbers, so only the rows in view are drawn.
fn messages(ui: &mut egui::Ui, corrections: &Corrections, now: Instant) {
    let grey = grey(corrections, now);
    let at = corrections.received.seen_at(now);
    let width = ui.available_width() / 4.0 - ui.spacing().item_spacing.x;
    let width = width.min(MESSAGE_COLUMN_WIDTH);
    let grid = |id: &'static str| {
        egui::Grid::new(id)
            .striped(true)
            .num_columns(4)
            .min_col_width(width)
    };
    grid("corrections_messages_heading").show(ui, |ui| {
        ui.strong("Message");
        ui.strong("Count");
        ui.strong(format!("Rate /s ({} s)", RATE_WINDOW.as_secs()));
        ui.strong("Since last");
        ui.end_row();
    });
    let rows = corrections.received.counts.rows(at);
    let height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        .id_salt("message_table")
        .max_height(MESSAGES_HEIGHT)
        .auto_shrink([false, true])
        .show_rows(ui, height, rows.len(), |ui, shown| {
            grid("corrections_messages")
                .start_row(shown.start)
                .show(ui, |ui| {
                    for row in &rows[shown] {
                        value_label(ui, row.key.to_string(), grey);
                        value_label(ui, row.count.to_string(), grey);
                        value_label(ui, format!("{:.1}", row.rate), grey);
                        value_label(ui, format!("{:.1} s", row.since_last.as_secs_f64()), grey);
                        ui.end_row();
                    }
                });
        });
}

/// The rows of the base station: a name and a value.
fn base_rows(
    corrections: &Corrections,
    receiver: Option<[f64; 3]>,
) -> Option<[(&'static str, String); 6]> {
    let station = corrections.received.station.as_ref()?;
    let missing = || NOT_SENT_YET.to_owned();
    let text = |text: &str| {
        if text.is_empty() {
            NOT_SENT_YET.to_owned()
        } else {
            shown_text(text, CELL_CHARS)
        }
    };
    let position = station_position(station);
    let place = position.map(|at| ecef_to_geodetic(&EcefPosition::from_raw(at)));
    let distance = match (position, receiver) {
        (Some(base), Some(receiver)) => distance_text(distance_m(base, receiver)),
        (Some(_), None) => "no receiver position".to_owned(),
        (None, _) => missing(),
    };
    Some([
        (
            "Station id",
            station.station_id.map_or_else(missing, |id| id.to_string()),
        ),
        (
            "Latitude, longitude",
            place.map_or_else(missing, |place| {
                let lat = place.latitude_rad().to_degrees();
                let lon = place.longitude_rad().to_degrees();
                place_text(lat, lon, PLACE_DECIMALS)
            }),
        ),
        (
            "Height above ellipsoid (m)",
            place.map_or_else(missing, |place| {
                number_text(place.height_m(), HEIGHT_DECIMALS)
            }),
        ),
        ("Distance to the receiver", distance),
        ("Antenna", text(&station.antenna_descriptor)),
        ("Receiver", text(&station.receiver_type)),
    ])
}

fn base_station(
    ui: &mut egui::Ui,
    corrections: &Corrections,
    receiver: Option<[f64; 3]>,
    now: Instant,
) {
    ui.strong("Base station");
    let Some(rows) = base_rows(corrections, receiver) else {
        ui.label("No base station yet");
        return;
    };
    let grey = grey(corrections, now);
    // The texts of a station can be long: they wrap, so that the view stays as wide.
    egui::Grid::new("corrections_base")
        .num_columns(2)
        .max_col_width(ui.available_width() / 2.0 - ui.spacing().item_spacing.x)
        .show(ui, |ui| {
            for (name, value) in rows {
                ui.label(name);
                value_label(ui, value, grey);
                ui.end_row();
            }
        });
}

/// The choice of the time that the plots show, and that time.
fn range_choice(ui: &mut egui::Ui, corrections: &mut Corrections) -> Duration {
    ui.horizontal(|ui| {
        ui.label("Show the last");
        let long = &mut corrections.long_range;
        ui.selectable_value(long, false, "2 min");
        ui.selectable_value(long, true, "10 min");
    });
    if corrections.long_range {
        HISTORY_WINDOW
    } else {
        SHORT_RANGE
    }
}

/// What a screen reader calls a plot of `range` with the heading `heading`.
fn plot_name(heading: &str, range: Duration) -> String {
    format!("{heading}, the last {} minutes", range.as_secs() / 60)
}

/// The line of the data rate over `range`, seen at `now`; without data it is empty.
fn rate_line(corrections: &Corrections, range: Duration, now: Instant) -> LineData {
    let received = &corrections.received;
    let (Some(history), Some(at)) = (&received.history, received.last_data) else {
        return LineData::default();
    };
    let points = history.rate(now, range);
    let newest = points.last().map(|point| (at, point[1]));
    LineData {
        points,
        newest,
        last_at: Some(at),
    }
}

/// The plot of the bytes that came each second.
fn data_rate(ui: &mut egui::Ui, corrections: &Corrections, range: Duration, now: Instant) {
    let line = rate_line(corrections, range, now);
    let title = format!("Data rate ({} s)", RATE_WINDOW.as_secs());
    let spec = PlotSpec {
        id: "corrections_rate",
        title: &title,
        decimals: 0,
        unit: "bytes/s",
        empty_text: "no data yet",
        marks: &[],
        recorded: false,
        window: range,
        axis_width: Some(Y_AXIS_WIDTH),
    };
    let plot = ui.scope(|ui| time_plot(ui, &spec, &[("", &line, LINE_COLOR)], now));
    let name = plot_name(&title, range);
    plot.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name.as_str()));
}
