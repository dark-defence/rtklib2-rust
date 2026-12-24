//! The satellites of the selected receiver in the window: the choices of the layer of the
//! view Map and its row in the left panel.
//!
//! Privacy rule. The satellites and their angles give away roughly where the receiver
//! is: what is kept here are counts only.

use std::time::Instant;

use eframe::egui;
use rtklib2_formats::ubx::nav_sat::NavSat;

use crate::message::Latest;
use crate::panels::STALE_COLOR;
use crate::satellites::{Entry, entries};

/// The radius of the ring of the row (points).
const RING_RADIUS: f32 = 4.0;

/// What the pointer on the row says.
const ROW_HOVER: &str = "Used by the receiver, of all satellites with a signal.";

/// The layer of the view Map, one for the whole program.
#[derive(Debug)]
pub(crate) struct SatelliteView {
    /// The box of the layer.
    pub(crate) shown: bool,
}

impl Default for SatelliteView {
    fn default() -> SatelliteView {
        SatelliteView { shown: true }
    }
}

/// `used of seen` for these satellites.
fn used_of(all: &[Entry]) -> String {
    let used = all.iter().filter(|one| one.used).count();
    format!("{used} of {}", all.len())
}

/// The row of the layer in the left panel: the box, a ring, the name and how many of the
/// satellites of `sat` the receiver uses.
pub(crate) fn row(
    ui: &mut egui::Ui,
    view: &mut SatelliteView,
    sat: Option<&Latest<NavSat>>,
    now: Instant,
) {
    let response = ui.horizontal(|ui| {
        let tick = ui.add(egui::Checkbox::without_text(&mut view.shown));
        let on = view.shown;
        tick.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, "Show Satellites")
        });
        let side = egui::Vec2::splat(2.0 * RING_RADIUS + 2.0);
        let (rect, _) = ui.allocate_exact_size(side, egui::Sense::hover());
        let stroke = egui::Stroke::new(1.5, ui.visuals().weak_text_color());
        ui.painter()
            .circle_stroke(rect.center(), RING_RADIUS, stroke);
        ui.add(egui::Label::new("Satellites").selectable(false));
        if let Some(sat) = sat {
            let text = egui::RichText::new(used_of(&entries(&sat.value)));
            let text = if sat.is_stale(now) {
                text.color(STALE_COLOR)
            } else {
                text
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add(egui::Label::new(text).selectable(false));
            });
        }
    });
    response.response.on_hover_text(ROW_HOVER);
}
