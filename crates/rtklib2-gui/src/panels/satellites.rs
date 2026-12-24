//! The satellites of the selected receiver in the window: the choices of the layer of the
//! view Map, its row and key in the left panel, and what the status bar says of it.
//!
//! Privacy rule. The satellites and their angles give away roughly where the receiver
//! is: what is kept here are counts only.

use std::time::Instant;

use eframe::egui;
use rtklib2_core::sat::System;
use rtklib2_core::time::Time;
use rtklib2_formats::ubx::nav_sat::NavSat;

use crate::map::orbits::{self, LINE_OPACITIES, LINE_STEPS_DBHZ, LINE_WIDTHS, Object};
use crate::map::projection::Projection;
use crate::message::{Latest, STALE_LIMIT};
use crate::panels::{STALE_COLOR, satellite_label, system_color, system_name, system_of};
use crate::satellites::{Entry, Place, PlaceFrom, Satellites, entries};
use crate::track::TrackStore;

/// The systems of the key, in their order; `None` is any other one.
const SYSTEMS: [Option<System>; 8] = [
    Some(System::Gps),
    Some(System::Glonass),
    Some(System::Galileo),
    Some(System::BeiDou),
    Some(System::Sbas),
    Some(System::Qzss),
    Some(System::Navic),
    None,
];

/// The side of the space of a mark in the key (points).
const KEY_MARK: f32 = 14.0;

/// The length of the sample of a signal line in the key (points).
const KEY_LINE: f32 = 28.0;

/// The radius of the ring of the row (points).
const RING_RADIUS: f32 = 4.0;

/// What the pointer on the row says.
const ROW_HOVER: &str = "Used by the receiver, of all satellites with a signal.";

/// The layer of the view Map, one for the whole program.
#[derive(Debug)]
pub(crate) struct SatelliteView {
    /// The box of the layer.
    pub(crate) shown: bool,
    /// The signal lines are drawn.
    pub(crate) lines: bool,
    /// The paths are drawn.
    pub(crate) paths: bool,
    /// What the last frame of the view Map counted; `None` while another view is open,
    /// the box is off, the eye is too near or no satellite is seen.
    pub(crate) counts: Option<Counts>,
}

impl Default for SatelliteView {
    fn default() -> SatelliteView {
        SatelliteView {
            shown: true,
            lines: true,
            paths: true,
            counts: None,
        }
    }
}

/// Counts of the satellites of one frame: no id, no angle and no place.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Counts {
    seen: usize,
    used: usize,
    /// Near enough to be drawn but hidden by the Earth.
    behind: usize,
    /// Placed by the angles of the receiver.
    by_angles: usize,
    unplaced: usize,
    /// Each seen system with how many of its satellites are used and seen.
    systems: Vec<(Option<System>, usize, usize)>,
}

impl Counts {
    /// The counts of `placed` as `projection` sees them.
    pub(crate) fn of(placed: &[(Entry, Option<Place>)], projection: &Projection) -> Counts {
        let mut counts = Counts {
            seen: placed.len(),
            used: placed.iter().filter(|(one, _)| one.used).count(),
            ..Counts::default()
        };
        for (_, place) in placed {
            let Some(place) = place else {
                counts.unplaced += 1;
                continue;
            };
            counts.by_angles += usize::from(place.from == PlaceFrom::Angles);
            let near = orbits::strength(projection, place.ecef) > 0.0;
            counts.behind += usize::from(near && projection.hides(place.ecef));
        }
        for system in SYSTEMS {
            let of_it = placed.iter().filter(|(one, _)| {
                let found = system_of(one.satellite, one.key.gnss_id);
                SYSTEMS.contains(&found) && found == system
                    || system.is_none() && !SYSTEMS.contains(&found)
            });
            let (mut used, mut seen) = (0, 0);
            for (one, _) in of_it {
                seen += 1;
                used += usize::from(one.used);
            }
            if seen > 0 {
                counts.systems.push((system, used, seen));
            }
        }
        counts
    }
}

impl SatelliteView {
    /// The texts of the status bar: how many satellites are seen and used, and how many
    /// the Earth hides.
    pub(crate) fn status(&self) -> Vec<String> {
        let Some(counts) = &self.counts else {
            return Vec::new();
        };
        let ending = if counts.seen == 1 { "" } else { "s" };
        let seen = format!(
            "{} satellite{ending} seen, {} used",
            counts.seen, counts.used
        );
        let behind = (counts.behind > 0).then(|| format!("{} behind the Earth", counts.behind));
        std::iter::once(seen).chain(behind).collect()
    }
}

/// What the view Map takes of the selected receiver.
pub(crate) struct Sky<'a> {
    pub(crate) view: &'a mut SatelliteView,
    pub(crate) satellites: &'a mut Satellites,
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
        let time = self.time();
        let all = self.sat.into_iter().flat_map(|sat| entries(&sat.value));
        all.map(move |one| (one, self.satellites.place(&one, self.receiver, time)))
    }

    /// The time of the places. After [`STALE_LIMIT`] with no new NAV-SAT it stands
    /// still.
    fn time(&self) -> Option<Time> {
        let sat = self.sat?;
        self.satellites.time_until(self.now, sat.at + STALE_LIMIT)
    }

    /// Gives each of `objects` that stands by orbit data its path.
    pub(crate) fn add_paths(&mut self, objects: &mut [Object]) {
        let Some(time) = self.time() else {
            return;
        };
        for object in objects {
            if object.from == PlaceFrom::Orbit {
                object.path = Some(self.satellites.path(&object.entry, time).clone());
            }
        }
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
            let place = place.as_ref()?;
            Some(Object {
                label: satellite_label(one.satellite, one.key.gnss_id, one.key.sv_id),
                system: system_of(one.satellite, one.key.gnss_id),
                place: place.ecef,
                from: place.from,
                entry: *one,
                path: None,
            })
        })
        .collect();
    objects.sort_by_key(|object| object.entry.cno_dbhz);
    objects
}

/// `used of seen` for these satellites.
fn used_of(all: &[Entry]) -> String {
    let used = all.iter().filter(|one| one.used).count();
    format!("{used} of {}", all.len())
}

/// The row of the layer in the left panel and, while the view Map draws it, its key.
pub(crate) fn rows(
    ui: &mut egui::Ui,
    view: &mut SatelliteView,
    sat: Option<&Latest<NavSat>>,
    calculating: bool,
    now: Instant,
) {
    row(ui, view, sat, now);
    if view.shown
        && let Some(counts) = &view.counts
    {
        key(ui, counts, calculating);
    }
}

/// The box, a ring, the name and how many of the satellites of `sat` the receiver uses.
fn row(ui: &mut egui::Ui, view: &mut SatelliteView, sat: Option<&Latest<NavSat>>, now: Instant) {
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

/// A mark of the key, in a space of its own.
fn key_mark(ui: &mut egui::Ui, system: Option<System>, used: bool, colour: egui::Color32) {
    let size = egui::Vec2::splat(KEY_MARK);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let sky = ui.visuals().panel_fill;
    let shapes = orbits::mark_shapes(system, rect.center(), used, colour, sky);
    ui.painter().extend(shapes);
}

fn plain(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) {
    ui.add(egui::Label::new(text).selectable(false));
}

/// What the marks and lines mean, and what is missing.
fn key(ui: &mut egui::Ui, counts: &Counts, calculating: bool) {
    ui.separator();
    for &(system, used, seen) in &counts.systems {
        ui.horizontal(|ui| {
            key_mark(ui, system, true, system_color(system));
            plain(ui, system_name(system));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                plain(ui, format!("{used} of {seen}"));
            });
        });
    }
    let ink = ui.visuals().text_color();
    ui.horizontal(|ui| {
        key_mark(ui, None, true, ink);
        plain(ui, "used in position");
        key_mark(ui, None, false, ink);
        plain(ui, "not used");
    });
    ui.horizontal(|ui| {
        plain(ui, "weak");
        for (width, opacity) in LINE_WIDTHS.into_iter().zip(LINE_OPACITIES) {
            let size = egui::vec2(KEY_LINE, KEY_MARK);
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let stroke = egui::Stroke::new(width, ink.gamma_multiply(opacity));
            ui.painter()
                .line_segment([rect.left_center(), rect.right_center()], stroke);
        }
        plain(ui, "strong");
    });
    let [a, b, c] = LINE_STEPS_DBHZ;
    ui.weak(format!("Signal line: steps at {a}, {b}, {c} dB-Hz."));
    if counts.by_angles > 0 {
        ui.weak(format!(
            "{} without orbit data yet: placed by receiver angles, no path.",
            counts.by_angles
        ));
        if !calculating {
            ui.weak("Exact orbits: switch on rtklib2.");
        }
    }
    if counts.unplaced > 0 {
        ui.weak(format!("{} without a place yet.", counts.unplaced));
    }
}
