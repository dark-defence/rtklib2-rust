//! The satellites of the selected receiver in the window: the choices of the layer of the
//! view Map, its row and key in the left panel, and what the status bar says of it.
//!
//! Privacy rule. The satellites and their angles give away roughly where the receiver
//! is: what is kept here are counts and the chosen satellite, and no `Debug` text tells
//! which one that is.

use std::fmt;

use eframe::egui;
use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};
use rtklib2_core::sat::System;
use rtklib2_core::time::Time;

use crate::cursor::{self, Epochs};
use crate::map::orbits::{self, LINE_OPACITIES, LINE_STEPS_DBHZ, LINE_WIDTHS, Object};
use crate::map::projection::Projection;
use crate::panels::{STALE_COLOR, satellite_label, system_color, system_name, system_of};
use crate::satellites::past::SkyAt;
use crate::satellites::{Entry, Place, PlaceFrom, SatelliteKey, Satellites};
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

/// The colour of the chosen satellite on a dark and on a light background.
pub(crate) fn chosen_colour(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(0x7f, 0xd0, 0xff)
    } else {
        egui::Color32::from_rgb(0x00, 0x73, 0xad)
    }
}

/// The satellite that the user chose in one of the views, one for the whole program.
/// Its `Debug` text does not tell which one.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Choice(Option<SatelliteKey>);

impl fmt::Debug for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = if self.0.is_some() { "set" } else { "none" };
        write!(f, "Choice({what})")
    }
}

impl Choice {
    pub(crate) fn holds(self, key: SatelliteKey) -> bool {
        self.0 == Some(key)
    }

    pub(crate) fn set(&mut self, key: SatelliteKey) {
        self.0 = Some(key);
    }

    /// A click: chooses `key`, or nothing when it was chosen.
    pub(crate) fn toggle(&mut self, key: SatelliteKey) {
        self.0 = (!self.holds(key)).then_some(key);
    }

    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }
}

/// Marks the chosen satellite among `objects` and moves it to the end: it is then drawn
/// last and gets its id first.
pub(crate) fn mark_chosen(objects: &mut [Object], choice: Choice) {
    for object in objects.iter_mut() {
        object.chosen = choice.holds(object.entry.key);
    }
    objects.sort_by_key(|object| object.chosen);
}

/// What the pointer on a satellite of the map says.
pub(crate) fn hover_text(object: &Object) -> String {
    let unused = if object.entry.used { "" } else { ", not used" };
    let mut text = format!("{}, {} dB-Hz{unused}", object.label, object.entry.cno_dbhz);
    if let Some((azimuth, elevation)) = object.entry.angles {
        text += &format!("\nelevation {elevation} deg, azimuth {azimuth} deg");
    }
    text
}

/// The width of the card of the chosen satellite (points).
const CARD_WIDTH: f32 = 250.0;

/// The height and the distance on the card are rounded to this (m).
const CARD_STEP_M: f64 = 10_000.0;

/// The last line of the card, for a satellite by orbit data with its path, and for one
/// placed by the angles of the receiver.
const PATH_NOTE: &str = "Line behind: past hour. Dots: next hour.";
const ANGLES_NOTE: &str = "No orbit data: direction from the receiver, mean distance, no path.";

/// What the card of the chosen satellite says beside the satellite itself.
#[derive(Clone, Copy)]
pub(crate) struct CardState {
    /// The position of the receiver in ECEF (m).
    pub(crate) receiver: Option<[f64; 3]>,
    /// The paths are shown.
    pub(crate) paths: bool,
    /// The satellites that stand are old.
    pub(crate) stale: bool,
}

/// A length of the card, rounded; `about` for a satellite placed by angles.
fn card_length(metres: f64, from: PlaceFrom) -> String {
    let km = (metres / CARD_STEP_M).round() * CARD_STEP_M / 1000.0;
    let about = if from == PlaceFrom::Angles {
        "about "
    } else {
        ""
    };
    format!("{about}{km} km")
}

/// The rows of the card of `one`: a name and a value.
fn card_rows(one: &Object, receiver: Option<[f64; 3]>) -> Vec<(&'static str, String)> {
    let angle = |angle: Option<i16>| match angle {
        Some(deg) => format!("{deg} deg"),
        None => "unknown".to_owned(),
    };
    let angles = one.entry.angles;
    let place = ecef_to_geodetic(&EcefPosition::from_raw(one.place));
    let mut rows = vec![
        ("Signal", format!("{} dB-Hz", one.entry.cno_dbhz)),
        ("Elevation", angle(angles.map(|(_, e)| e.into()))),
        ("Azimuth", angle(angles.map(|(a, _)| a))),
        ("Height", card_length(place.height_m(), one.from)),
    ];
    if let Some(receiver) = receiver {
        let apart: [f64; 3] = std::array::from_fn(|i| one.place[i] - receiver[i]);
        let distance = apart[0].hypot(apart[1]).hypot(apart[2]);
        rows.push(("Distance", card_length(distance, one.from)));
    }
    let used = if one.entry.used { "yes" } else { "no" };
    rows.push(("Used by receiver", used.to_owned()));
    let from = match one.from {
        PlaceFrom::Orbit => "broadcast orbit",
        PlaceFrom::Angles => "receiver angles",
    };
    rows.push(("Position from", from.to_owned()));
    rows
}

/// The card of the chosen satellite, with its top right corner at `corner`, kept inside
/// `view`. It has no button and takes no focus.
pub(crate) fn card(
    ui: &egui::Ui,
    view: egui::Rect,
    corner: egui::Pos2,
    one: &Object,
    state: CardState,
) {
    egui::Area::new(egui::Id::unique("satellite_card"))
        .fixed_pos(corner)
        .pivot(egui::Align2::RIGHT_TOP)
        .movable(false)
        .sense(egui::Sense::CLICK)
        .constrain_to(view)
        .show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(CARD_WIDTH);
                card_content(ui, one, state);
            });
        });
}

fn card_content(ui: &mut egui::Ui, one: &Object, state: CardState) {
    ui.horizontal(|ui| {
        key_mark(ui, one.system, true, system_color(one.system));
        let system = system_name(one.system);
        plain(ui, format!("{}, {system}", one.label));
    });
    for (name, value) in card_rows(one, state.receiver) {
        ui.horizontal(|ui| {
            plain(ui, egui::RichText::new(name).weak());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let value = egui::RichText::new(value);
                plain(
                    ui,
                    if state.stale {
                        value.color(STALE_COLOR)
                    } else {
                        value
                    },
                );
            });
        });
    }
    let note = match one.from {
        PlaceFrom::Angles => Some(ANGLES_NOTE),
        PlaceFrom::Orbit => state.paths.then_some(PATH_NOTE),
    };
    if let Some(note) = note {
        let text = egui::RichText::new(note).weak();
        ui.add(egui::Label::new(text).selectable(false).wrap());
    }
}

/// The layer of the view Map, one for the whole program.
#[derive(Debug)]
pub(crate) struct SatelliteView {
    /// The box of the layer.
    pub(crate) shown: bool,
    /// The signal lines are drawn.
    pub(crate) lines: bool,
    /// The paths are drawn.
    pub(crate) paths: bool,
    pub(crate) chosen: Choice,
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
            chosen: Choice::default(),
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
    /// What stands at the moment of the view; `None` for no satellite.
    pub(crate) at: Option<SkyAt>,
    /// A NAV-SAT came.
    pub(crate) known: bool,
    /// The position of the receiver in ECEF (m).
    pub(crate) receiver: Option<[f64; 3]>,
    /// The satellites are those of a recording.
    pub(crate) recording: bool,
}

impl Sky<'_> {
    /// Each satellite that stands at the moment with its place.
    pub(crate) fn placed(&self) -> impl Iterator<Item = (Entry, Option<Place>)> {
        let time = self.at.as_ref().and_then(|at| at.time);
        let all = self.at.iter().flat_map(|at| &at.entries);
        all.map(move |&one| (one, self.satellites.place(&one, self.receiver, time)))
    }

    /// Gives each of `objects` that stands by orbit data its path.
    pub(crate) fn add_paths(&mut self, objects: &mut [Object]) {
        let Some(time) = self.at.as_ref().and_then(|at| at.time) else {
            return;
        };
        for object in objects {
            if object.from == PlaceFrom::Orbit {
                object.path = Some(self.satellites.path(&object.entry, time).clone());
            }
        }
    }

    /// The satellites that stand are old.
    pub(crate) fn is_stale(&self) -> bool {
        self.at.as_ref().is_some_and(|at| at.stale)
    }
}

/// The position of the receiver at the moment `at`: the one that it reports, else that of
/// rtklib2, also while their boxes are off. Without a moment it is the newest point. At a
/// moment it is the epoch that the rule of the large marks gives for this track alone,
/// else the last one before the moment, so that a lost position leaves the lines where
/// they were.
pub(crate) fn receiver_position(tracks: &TrackStore, at: Option<Time>) -> Option<[f64; 3]> {
    // The tracks stand in the order: the receiver, rtklib2, without the weight.
    let mut own = tracks.tracks().iter();
    own.find_map(|track| {
        track.origin().receiver()?;
        let Some(at) = at else {
            return Some(track.points().next_back()?.ecef());
        };
        let epochs: &dyn Epochs = track.epochs();
        let held = cursor::marks(&[epochs], at)[0];
        let held = held.or_else(|| cursor::last_before(epochs, at))?;
        Some(track.epochs().get(held.index)?.ecef())
    })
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
                chosen: false,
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
    at: Option<&SkyAt>,
    calculating: bool,
    recording: bool,
) {
    row(ui, view, at);
    if view.shown
        && let Some(counts) = &view.counts
    {
        key(ui, counts, calculating, recording);
    }
}

/// The box, a ring, the name and how many of the satellites of `at` the receiver uses.
fn row(ui: &mut egui::Ui, view: &mut SatelliteView, at: Option<&SkyAt>) {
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
        if let Some(at) = at {
            let text = egui::RichText::new(used_of(&at.entries));
            let text = if at.stale {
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
fn key(ui: &mut egui::Ui, counts: &Counts, calculating: bool, recording: bool) {
    // No more orbit data comes from a recording.
    let yet = if recording { "" } else { " yet" };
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
            "{} without orbit data{yet}: placed by receiver angles, no path.",
            counts.by_angles
        ));
        if !calculating {
            ui.weak("Exact orbits: switch on rtklib2.");
        }
    }
    if counts.unplaced > 0 {
        ui.weak(format!("{} without a place{yet}.", counts.unplaced));
    }
}

#[cfg(test)]
mod tests {
    use crate::receivers::ReceiverId;
    use std::time::Instant;

    use super::*;
    use crate::satellites::tests::at_clock;
    use crate::track::{SolutionKind, TrackOrigin, TrackPoint};

    /// The texts of the key of `counts`, one on each line.
    fn key_texts(counts: &Counts, recording: bool) -> String {
        let ctx = egui::Context::default();
        let draw = |ui: &mut egui::Ui| key(ui, counts, true, recording);
        let mut output = ctx.run_ui(egui::RawInput::default(), draw);
        output.textures_delta.clear();
        let texts = output.shapes.iter().filter_map(|one| match &one.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned() + "\n"),
            _ => None,
        });
        texts.collect()
    }

    // More can come from a receiver, and nothing more from a recording.
    #[test]
    fn the_key_of_a_recording_waits_for_nothing() {
        let counts = Counts {
            by_angles: 2,
            unplaced: 1,
            ..Counts::default()
        };
        let live = key_texts(&counts, false);
        assert!(live.contains("2 without orbit data yet: "), "{live}");
        assert!(live.contains("1 without a place yet."), "{live}");
        let recorded = key_texts(&counts, true);
        assert!(recorded.contains("2 without orbit data: "), "{recorded}");
        assert!(recorded.contains("1 without a place."), "{recorded}");
    }

    /// A place of its own for each track and second.
    fn place(track: f64, second: f64) -> [f64; 3] {
        [6_378_137.0, 1000.0 * track, 10.0 * second]
    }

    /// The raw track with an epoch each second from 0 to 10 and from 20 to 30, after
    /// `late` seconds, and that of rtklib2 from 5 to 30.
    fn two_tracks(raw: bool, late: f64) -> TrackStore {
        let mut tracks = TrackStore::default();
        let start = at_clock(10, 0, 0.0);
        let now = Instant::now();
        let mut push = |origin, track: f64, second: u32| {
            let time = start + f64::from(second) + if track == 0.0 { late } else { 0.0 };
            let ecef = place(track, second.into());
            let point = TrackPoint::new(Some(time), ecef, SolutionKind::Single);
            tracks.push(origin, point, now);
        };
        for second in (0..=10).chain(20..=30).filter(|_| raw) {
            push(TrackOrigin::RAW, 0.0, second);
        }
        for second in 5..=30 {
            push(TrackOrigin::PROCESSED, 1.0, second);
        }
        tracks
    }

    fn found(tracks: &TrackStore, second: f64) -> Option<[f64; 3]> {
        receiver_position(tracks, Some(at_clock(10, 0, 0.0) + second))
    }

    // The receiver first; in a gap and after the end its last epoch; before all, none.
    #[test]
    fn p10_the_position_is_that_of_the_moment_or_the_last_one_before() {
        let tracks = two_tracks(true, 0.0);
        assert_eq!(found(&tracks, 3.0), Some(place(0.0, 3.0)), "P10 at 3");
        assert_eq!(found(&tracks, 12.0), Some(place(0.0, 10.0)), "P10 gap");
        assert_eq!(found(&tracks, 25.0), Some(place(0.0, 25.0)), "P10 at 25");
        assert_eq!(found(&tracks, 90.0), Some(place(0.0, 30.0)), "P10 after");
        assert_eq!(found(&tracks, -1.0), None, "P10 before");
        let newest = receiver_position(&tracks, None);
        assert_eq!(newest, Some(place(0.0, 30.0)), "P10 newest");
        let tracks = two_tracks(false, 0.0);
        assert_eq!(found(&tracks, 3.0), None, "P10 before rtklib2");
        assert_eq!(found(&tracks, 7.0), Some(place(1.0, 7.0)), "P10 rtklib2");
        let mut tracks = TrackStore::default();
        let unweighted = TrackOrigin::Unweighted(ReceiverId::FIRST);
        for (origin, track, second) in [
            (unweighted, 2.0, 0),
            (unweighted, 2.0, 7),
            (TrackOrigin::PROCESSED, 1.0, 5),
        ] {
            let time = at_clock(10, 0, 0.0) + f64::from(second);
            let ecef = place(track, second.into());
            let point = TrackPoint::new(Some(time), ecef, SolutionKind::Single);
            tracks.push(origin, point, Instant::now());
        }
        assert_eq!(found(&tracks, 3.0), Some(place(2.0, 0.0)), "P10 no weight");
        assert_eq!(
            found(&tracks, 7.0),
            Some(place(1.0, 5.0)),
            "P10 rtklib2 first"
        );
    }

    #[test]
    fn p11_an_epoch_a_little_after_the_moment_is_that_of_the_moment() {
        let tracks = two_tracks(true, 0.0002);
        assert_eq!(found(&tracks, 7.0), Some(place(0.0, 7.0)), "P11");
    }
}
