//! What the card of a base shows of the live data: the button that takes the
//! position of now, the warning of a point far from it and the progress of a
//! survey. No text holds a coordinate.

use std::time::Instant;

use eframe::egui;
use rtklib2_formats::ubx::cfg::keys;
use rtklib2_formats::ubx::nav::FixType;
use rtklib2_formats::ubx::nav_svin::NavSvin;

use super::{link, quiet_text, small, speak, warn_color};
use crate::config_base::{self, KNOWN, SURVEY};
use crate::config_model::{ConfigModel, Place};
use crate::config_text;
use crate::message::LiveData;
use crate::solution_file::grouped;

/// The button.
const TAKE_NAME: &str = "Take the position of now";

/// Why the button is off.
const KNOWN_TEXT: &str = "The receiver works with a known point already.";
const NO_LIVE_TEXT: &str = "No live position from the receiver.";
const NO_FIX_TEXT: &str = "The receiver has no 3D fix.";

/// The warning of a point far from the receiver.
const FAR_TEXT: &str =
    "This point is more than 50 m from where the receiver is now. Check the numbers.";

/// The link that sets the USB port to send corrections.
const SWITCH_ON_NAME: &str = "Switch on";

/// Said beside the button while no survey is finished: a single fix is metres
/// off.
const SOURCE_TEXT: &str = "The best source is an RTK result.";

/// The live data of the receiver and the time of the program.
pub(crate) struct Seen<'a> {
    pub(crate) live: &'a LiveData,
    pub(crate) now: Instant,
}

/// The place that the receiver reports now, or why there is none. NAV-PVT says
/// whether the fix is one from satellites with a height and NAV-HPPOSLLH where
/// it is.
fn place(seen: &Seen) -> Result<Place, &'static str> {
    let fresh_pvt = seen.live.pvt.as_ref().filter(|one| !one.is_stale(seen.now));
    let fresh_hp = seen
        .live
        .hp_pos
        .as_ref()
        .filter(|one| !one.is_stale(seen.now));
    let (Some(pvt), Some(hp)) = (fresh_pvt, fresh_hp) else {
        return Err(NO_LIVE_TEXT);
    };
    // A 2D fix holds the last height, and dead reckoning alone uses no satellite.
    let with_height = matches!(
        pvt.value.fix_type,
        FixType::Fix3D | FixType::GnssDeadReckoning | FixType::TimeOnly
    );
    let position = hp
        .value
        .position
        .filter(|_| pvt.value.gnss_fix_ok && with_height);
    let position = position.ok_or(NO_FIX_TEXT)?;
    Ok(Place {
        lat_deg: position.lat_deg,
        lon_deg: position.lon_deg,
        height_m: position.height_m,
        accuracy_m: hp.value.h_acc_m.hypot(hp.value.v_acc_m),
    })
}

/// The survey progress that the receiver reports now.
fn fresh_svin(seen: &Seen) -> Option<NavSvin> {
    let svin = seen.live.svin.as_ref();
    svin.filter(|one| !one.is_stale(seen.now))
        .map(|one| one.value)
}

/// The survey that the receiver reports now is finished.
fn survey_done(model: &ConfigModel, seen: &Seen) -> bool {
    model.ram_mode() == Some(SURVEY)
        && fresh_svin(seen).is_some_and(|svin| svin.valid && !svin.active)
}

/// The button, with the reason beside it while it is off. Without a connection
/// the top of the view says why.
pub(super) fn take_button(ui: &mut egui::Ui, model: &mut ConfigModel, seen: &Seen, on: bool) {
    let place = if !on {
        Err("")
    } else if model.ram_mode() == Some(KNOWN) {
        Err(KNOWN_TEXT)
    } else {
        place(seen)
    };
    ui.horizontal_wrapped(|ui| {
        let response = ui.add_enabled(place.is_ok(), egui::Button::new(TAKE_NAME));
        let reason = place.err().filter(|reason| !reason.is_empty());
        speak(ui, response.id, TAKE_NAME, None, reason);
        if place.is_ok() && !survey_done(model, seen) {
            small(ui, SOURCE_TEXT);
        }
        match place {
            Ok(place) if response.clicked() => model.take_position(&place),
            Ok(_) => (),
            Err(_) => {
                if let Some(reason) = reason {
                    ui.label(quiet_text(ui, reason));
                }
            }
        }
    });
}

/// The warning under a typed point that lies far from the receiver.
pub(super) fn far_warning(ui: &mut egui::Ui, model: &ConfigModel, seen: &Seen) {
    if place(seen).is_ok_and(|place| model.point_is_far(&place)) {
        ui.colored_label(warn_color(ui.visuals()), FAR_TEXT);
    }
}

/// The words under the switch of the corrections when the USB port sends none,
/// with a link that makes the edit of the port's own setting.
pub(super) fn usb_off(ui: &mut egui::Ui, model: &mut ConfigModel, connected: bool) {
    if !model.usb_sends_no_corrections() {
        return;
    }
    let key = keys::USBOUTPROT_RTCM3X.id;
    let name = config_text::name_of(key);
    let words = format!("The USB port sends no corrections: \"{name}\" is off.");
    ui.colored_label(warn_color(ui.visuals()), words);
    let response = ui.add_enabled(connected, link(ui.visuals(), SWITCH_ON_NAME));
    let spoken = format!("{SWITCH_ON_NAME} {name}");
    speak(ui, response.id, &spoken, None, None);
    if response.clicked() {
        // The setting is one of the receiver, so the edit is taken.
        let _ = model.set_bool(key, true);
    }
}

/// A time of `seconds` as hours, minutes and seconds; parts of zero are left out.
fn time_text(seconds: u64) -> String {
    let hours = grouped(usize::try_from(seconds / 3600).unwrap_or(usize::MAX));
    let (minutes, rest) = (seconds / 60 % 60, seconds % 60);
    let mut parts = Vec::new();
    if seconds >= 3600 {
        parts.push(format!("{hours} h"));
    }
    if minutes > 0 {
        parts.push(format!("{minutes} min"));
    }
    if rest > 0 || parts.is_empty() {
        parts.push(format!("{rest} s"));
    }
    parts.join(" ")
}

/// An accuracy in metres with one decimal; below 1 m with two.
fn accuracy_text(metres: f64) -> String {
    if metres < 1.0 {
        return format!("{metres:.2} m");
    }
    let tenths = format!("{metres:.1}");
    let (whole, decimal) = tenths.split_once('.').unwrap_or((tenths.as_str(), "0"));
    let whole = whole.parse().map_or_else(|_| whole.to_owned(), grouped);
    format!("{whole}.{decimal} m")
}

/// The lines about the survey of the card.
fn survey_lines(model: &ConfigModel, seen: &Seen) -> Vec<String> {
    let one = |text: &str| vec![text.to_owned()];
    if model.ram_mode() != Some(SURVEY) {
        return one("The survey starts after Write.");
    }
    let Some(svin) = fresh_svin(seen) else {
        return one("Survey: waiting for the receiver.");
    };
    let time = time_text(svin.duration_s.into());
    let reached = accuracy_text(svin.mean_accuracy_m);
    if !svin.active {
        return if survey_done(model, seen) {
            vec![
                format!("Survey done: {time}, {reached} reached."),
                format!("\"{TAKE_NAME}\" and Write keep this point as a known point."),
            ]
        } else {
            one("No survey is running.")
        };
    }
    if svin.observations == 0 {
        return vec![format!("Survey: {time}, no position so far.")];
    }
    let mut lines = vec![format!("Survey: {time}, {reached} reached.")];
    let ram = |id| model.ram_value(id).map(|raw| raw.bits());
    let (Some(shortest), Some(limit)) = (
        ram(keys::TMODE_SVIN_MIN_DUR.id),
        ram(keys::TMODE_SVIN_ACC_LIMIT.id),
    ) else {
        return lines;
    };
    // A limit of zero has its own words.
    if limit == 0 {
        return lines;
    }
    let key = keys::TMODE_SVIN_ACC_LIMIT.id;
    let steps = i64::try_from(limit).unwrap_or(i64::MAX);
    let text = config_base::field_text(key, steps);
    let limit = config_base::to_number(key, steps);
    if u64::from(svin.duration_s) < shortest {
        lines.push(format!(
            "It goes on until both are met: at least {}, and {text} m or better.",
            time_text(shortest)
        ));
    } else if svin.mean_accuracy_m > limit {
        lines.push(format!(
            "The shortest time is over. It goes on until the accuracy is {text} m or better."
        ));
    }
    lines
}

/// The progress of the survey.
pub(super) fn survey_progress(ui: &mut egui::Ui, model: &ConfigModel, seen: &Seen) {
    for (index, line) in survey_lines(model, seen).into_iter().enumerate() {
        if index == 0 {
            ui.add(egui::Label::new(line).wrap());
        } else {
            small(ui, line);
        }
    }
    if let Some(words) = model.survey_warning() {
        ui.colored_label(warn_color(ui.visuals()), words);
    }
}

#[cfg(all(test, debug_assertions))]
mod tests;
