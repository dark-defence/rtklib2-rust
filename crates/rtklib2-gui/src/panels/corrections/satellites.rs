//! The satellites that the base station observed in its newest epoch, one row for each
//! system. A filled mark is a satellite that the receiver has a signal of too.

use std::time::Instant;

use eframe::egui;
use rtklib2_core::sat::{Satellite, System};

use crate::corrections::Received;
use crate::map::orbits;
use crate::message::{LiveData, STALE_LIMIT, is_stale};
use crate::panels::satellites::SYSTEMS;
use crate::panels::{STALE_COLOR, system_color, system_name, value_label};
use crate::satellites::entries;

/// The heading of the part.
const HEADING: &str = "Satellites from the base";

/// Said when no comparison can be made.
const NO_COMPARISON: &str = "No comparison: the receiver reports no satellites.";

/// The side of the space of a mark, points.
const MARK_SIDE: f32 = 14.0;

/// The satellites that the receiver has a signal of; `None` without a fresh NAV-SAT.
fn receiver_satellites(live: &LiveData, now: Instant) -> Option<Vec<Satellite>> {
    let sat = live.sat.as_ref().filter(|sat| !sat.is_stale(now))?;
    Some(
        entries(&sat.value)
            .iter()
            .filter_map(|entry| entry.satellite)
            .collect(),
    )
}

/// One system of the set: its satellites, each with whether the receiver has it too.
pub(super) struct SystemRow {
    system: Option<System>,
    pub(super) satellites: Vec<(Satellite, bool)>,
}

impl SystemRow {
    /// `GPS: 9 from the base, 7 also at the receiver`.
    pub(super) fn text(&self, compared: bool) -> String {
        let name = system_name(self.system);
        let from = self.satellites.len();
        let text = format!("{name}: {from} from the base");
        if !compared {
            return text;
        }
        let both = self.satellites.iter().filter(|one| one.1).count();
        format!("{text}, {both} also at the receiver")
    }
}

/// The rows of `base`, in the order of the systems of the view Satellites.
pub(super) fn rows(base: &[Satellite], receiver: Option<&[Satellite]>) -> Vec<SystemRow> {
    SYSTEMS
        .iter()
        .filter_map(|&system| {
            let mut satellites: Vec<(Satellite, bool)> = base
                .iter()
                .filter(|one| Some(one.system()) == system)
                .map(|&one| (one, receiver.is_some_and(|r| r.contains(&one))))
                .collect();
            satellites.sort_by_key(|one| one.0.to_string());
            (!satellites.is_empty()).then_some(SystemRow { system, satellites })
        })
        .collect()
}

/// What a screen reader calls one satellite.
pub(super) fn spoken(satellite: Satellite, both: Option<bool>) -> String {
    match both {
        Some(true) => format!("{satellite}, base and receiver"),
        Some(false) => format!("{satellite}, base only"),
        None => satellite.to_string(),
    }
}

/// A mark and a text in one piece that wraps as a whole.
fn marked(
    ui: &mut egui::Ui,
    system: Option<System>,
    filled: bool,
    color: egui::Color32,
    text: &str,
) -> egui::Response {
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    );
    let gap = ui.spacing().icon_spacing;
    let size = egui::vec2(
        MARK_SIDE + gap + galley.size().x,
        MARK_SIDE.max(galley.size().y),
    );
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let at = egui::pos2(rect.left() + 0.5 * MARK_SIDE, rect.center().y);
    let sky = ui.visuals().panel_fill;
    let shapes = orbits::mark_shapes(system, at, filled, color, sky);
    ui.painter().extend(shapes);
    let top = rect.center().y - 0.5 * galley.size().y;
    let left = rect.left() + MARK_SIDE + gap;
    let ink = ui.visuals().text_color();
    ui.painter().galley(egui::pos2(left, top), galley, ink);
    response
}

/// Draws the part, seen at `now`; `live` is that of the receiver.
pub(super) fn show(ui: &mut egui::Ui, received: &Received, live: &LiveData, now: Instant) {
    ui.strong(HEADING);
    let Some(set) = &received.satellites else {
        ui.label("No satellites from the base yet");
        return;
    };
    let seen = received.seen_at(now);
    let age = seen.saturating_duration_since(set.at).as_secs_f64();
    let grey = is_stale(set.at, now, STALE_LIMIT);
    value_label(ui, format!("Newest set {age:.1} s ago"), grey);
    let receiver = receiver_satellites(live, now);
    let compared = receiver.is_some();
    for row in rows(&set.satellites, receiver.as_deref()) {
        value_label(ui, row.text(compared), grey);
        let color = if grey {
            STALE_COLOR
        } else {
            system_color(row.system)
        };
        ui.horizontal_wrapped(|ui| {
            for &(satellite, both) in &row.satellites {
                let name = satellite.to_string();
                let response = marked(ui, row.system, both, color, &name);
                let spoken = spoken(satellite, compared.then_some(both));
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Image, true, spoken.as_str())
                });
            }
        });
    }
    if compared {
        ui.horizontal_wrapped(|ui| {
            let ink = ui.visuals().text_color();
            marked(ui, None, true, ink, "base and receiver");
            marked(ui, None, false, ink, "base only");
        });
    } else {
        ui.add(egui::Label::new(NO_COMPARISON).wrap());
    }
}
