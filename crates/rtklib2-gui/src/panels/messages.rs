//! The message table: which messages come in and how often.

use std::time::Instant;

use eframe::egui;
use rtklib2_formats::ubx::message_name;

use super::{STALE_COLOR, none_text, value_label};
use crate::message::{Counts, RATE_WINDOW};
use crate::session::StreamStats;

/// Said after a disconnect: the table does not move any more.
const DISCONNECTED_TEXT: &str = "Disconnected: the values stop at the disconnect";

/// Said of a recording: the table is that of the moment that is shown.
const RECORDING_TEXT: &str = "Recording: the values are those at the shown time";

/// Draws the reader counters and the table of messages. The table is seen at
/// `view_time`: the time of the disconnect after a disconnect (`ended`), when every cell
/// is grey, else the current time. A `recording` is seen at the shown time, and nothing
/// of it is grey for its age.
pub(crate) fn show(
    ui: &mut egui::Ui,
    counts: &Counts<(u8, u8)>,
    stats: Option<&StreamStats>,
    view_time: Instant,
    ended: bool,
    recording: bool,
) {
    ui.heading("Messages");
    let ended = ended && !recording;
    if recording {
        ui.label(RECORDING_TEXT);
    }
    if ended {
        ui.colored_label(STALE_COLOR, DISCONNECTED_TEXT);
    }
    match stats {
        Some(stats) => {
            ui.label(format!(
                "bytes {}   frames {}   skipped bytes {}   bad checksums {}   too long {}   dropped events {}",
                stats.bytes_read,
                stats.reader.frames,
                stats.reader.skipped_bytes,
                stats.reader.bad_checksums,
                stats.reader.too_long,
                stats.dropped_events,
            ));
        }
        None => {
            ui.label(none_text("data", recording));
        }
    }
    ui.separator();
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("message_table")
                .striped(true)
                .num_columns(6)
                .show(ui, |ui| {
                    ui.strong("Class");
                    ui.strong("Id");
                    ui.strong("Name");
                    ui.strong("Count");
                    ui.strong(format!("Rate /s ({} s)", RATE_WINDOW.as_secs()));
                    ui.strong("Since last");
                    ui.end_row();
                    for row in counts.rows(view_time) {
                        let (class, id) = row.key;
                        value_label(ui, format!("0x{class:02x}"), ended);
                        value_label(ui, format!("0x{id:02x}"), ended);
                        value_label(ui, message_name(class, id).unwrap_or(""), ended);
                        value_label(ui, row.count.to_string(), ended);
                        value_label(ui, format!("{:.1}", row.rate), ended);
                        value_label(ui, format!("{:.1} s", row.since_last.as_secs_f64()), ended);
                        ui.end_row();
                    }
                });
        });
}
