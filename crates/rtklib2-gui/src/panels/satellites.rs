//! The satellites of the selected receiver in the window: the choices of the layer of the
//! view Map and its row in the left panel.
//!
//! Privacy rule. The satellites and their angles give away roughly where the receiver
//! is: what is kept here are counts only.

use std::time::Instant;

use eframe::egui;
use rtklib2_formats::ubx::nav_sat::NavSat;

use crate::map::orbits::Object;
use crate::message::{Latest, STALE_LIMIT};
use crate::panels::{STALE_COLOR, satellite_label, system_of};
use crate::satellites::{Entry, Place, Satellites, entries};
use crate::track::TrackStore;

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

/// What the view Map takes of the selected receiver.
pub(crate) struct Sky<'a> {
    pub(crate) view: &'a mut SatelliteView,
    pub(crate) satellites: &'a Satellites,
    /// The newest NAV-SAT.
    pub(crate) sat: Option<&'a Latest<NavSat>>,
    /// The position of the receiver in ECEF (m).
    pub(crate) receiver: Option<[f64; 3]>,
    /// The time of this frame.
    pub(crate) now: Instant,
}

impl Sky<'_> {
    /// Each satellite of the newest NAV-SAT with its place. After [`STALE_LIMIT`] with
    /// no new NAV-SAT the places stand still.
    pub(crate) fn placed(&self) -> impl Iterator<Item = (Entry, Option<Place>)> {
        let time = self
            .sat
            .and_then(|sat| self.satellites.time_until(self.now, sat.at + STALE_LIMIT));
        let all = self.sat.into_iter().flat_map(|sat| entries(&sat.value));
        all.map(move |one| (one, self.satellites.place(&one, self.receiver, time)))
    }

    /// The newest NAV-SAT is old.
    pub(crate) fn is_stale(&self) -> bool {
        self.sat.is_some_and(|sat| sat.is_stale(self.now))
    }
}

/// The position of the receiver: the newest point that it reports, else the newest one
/// of rtklib2, also while their boxes are off.
pub(crate) fn receiver_position(tracks: &TrackStore) -> Option<[f64; 3]> {
    let points = tracks.tracks().iter().filter_map(|track| {
        track.origin().receiver()?;
        Some((track.origin(), track.points().next_back()?.ecef()))
    });
    points.min_by_key(|&(origin, _)| origin).map(|(_, p)| p)
}

/// The satellites with a place, the weakest first: it is drawn first and lies under the
/// stronger ones.
pub(crate) fn objects(placed: &[(Entry, Option<Place>)]) -> Vec<Object> {
    let mut objects: Vec<Object> = placed
        .iter()
        .filter_map(|(one, place)| {
            Some(Object {
                label: satellite_label(one.satellite, one.key.gnss_id, one.key.sv_id),
                system: system_of(one.satellite, one.key.gnss_id),
                place: place.as_ref()?.ecef,
                cno_dbhz: one.cno_dbhz,
                used: one.used,
            })
        })
        .collect();
    objects.sort_by_key(|object| object.cno_dbhz);
    objects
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
