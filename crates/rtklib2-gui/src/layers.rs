//! The list of the tracks under "Layers" in the left panel: for each track its mark, its
//! name and how much its points spread.

use std::time::{Duration, Instant};

use eframe::egui;

use crate::compare::horizontal_95;
use crate::panels::distance_text;
use crate::track::{LIVE_POINTS_MAX, SolutionKind, Track, TrackOrigin, TrackPoint, TrackStore};

/// The heading of the list.
const HEADING: &str = "Layers";

/// Said while there is no track.
const EMPTY_TEXT: &str = "Tracks of the receiver and of rtklib2 appear here after Connect.";

/// What the numbers of the rows mean.
const SPREAD_NOTE: &str = "95% of the points are at most this horizontal distance away from the mean \
                           place of the track.";

/// Said in a row whose track lost its oldest points.
const DROPPED_NOTE: &str = "oldest points removed";

/// The shortest time between two calculations of the spread of a track that grows, for
/// each started [`SPREAD_STEP_POINTS`] points (start values, `untested`).
const SPREAD_PERIOD: Duration = Duration::from_secs(1);

/// See [`SPREAD_PERIOD`].
const SPREAD_STEP_POINTS: usize = 100_000;

/// Radius of the mark of a row, in points.
const MARK_RADIUS: f32 = 5.0;

/// The shape of the mark of a track. The name stands beside it, so colour and shape say
/// nothing alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// A filled circle.
    Circle,
    /// A filled square that stands on a corner.
    Diamond,
}

/// The mark and the colour of the track of `origin`, for a dark or a light theme. The
/// colours were checked for people who do not see all colours.
fn style(origin: TrackOrigin, dark: bool) -> (Mark, egui::Color32) {
    let color = egui::Color32::from_rgb;
    match (origin, dark) {
        (TrackOrigin::Receiver, true) => (Mark::Circle, color(0x33, 0x8c, 0xed)),
        (TrackOrigin::Receiver, false) => (Mark::Circle, color(0x25, 0x7d, 0xe0)),
        (TrackOrigin::Rtklib2, true) => (Mark::Diamond, color(0xe7, 0x66, 0x24)),
        (TrackOrigin::Rtklib2, false) => (Mark::Diamond, color(0xf4, 0x72, 0x30)),
    }
}

/// The name of the track of `origin` in the list and on the map.
fn name_of(origin: TrackOrigin) -> &'static str {
    match origin {
        TrackOrigin::Receiver => "receiver",
        TrackOrigin::Rtklib2 => "rtklib2 single",
    }
}

/// A track that the map shows, with its look.
pub(crate) struct Shown<'a> {
    pub(crate) track: &'a Track,
    pub(crate) name: &'static str,
    pub(crate) mark: Mark,
    pub(crate) color: egui::Color32,
}

/// Paints a mark of `radius` points at `center`.
pub(crate) fn paint_mark(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    mark: Mark,
    color: egui::Color32,
) {
    match mark {
        Mark::Circle => {
            painter.circle_filled(center, radius, color);
        }
        Mark::Diamond => {
            let corners = [(0.0, -radius), (radius, 0.0), (0.0, radius), (-radius, 0.0)];
            painter.add(egui::Shape::convex_polygon(
                corners.map(|(x, y)| center + egui::vec2(x, y)).to_vec(),
                color,
                egui::Stroke::NONE,
            ));
        }
    }
}

/// The texts of one row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowTexts {
    /// The name of the track.
    pub(crate) name: &'static str,
    /// The spread; `None` for fewer than two points.
    pub(crate) number: Option<String>,
    /// The second line.
    pub(crate) note: Option<&'static str>,
    /// The text that shows when the pointer is on the row.
    pub(crate) hover: String,
}

/// The name of a kind of solution.
fn kind_name(kind: SolutionKind) -> &'static str {
    match kind {
        SolutionKind::Fix => "fix",
        SolutionKind::Float => "float",
        SolutionKind::Corrected => "corrected",
        SolutionKind::Single => "single",
        SolutionKind::Other => "other",
    }
}

/// The texts of the row of `track`; `spread` is its 95% distance in m.
pub(crate) fn row_texts(track: &Track, spread: Option<f64>) -> RowTexts {
    let name = name_of(track.origin());
    let points = if track.len() == 1 { "point" } else { "points" };
    let mut lines = vec![format!("{} {points}", track.len())];
    let first = track.points().find_map(TrackPoint::time);
    let last = track.points().rev().find_map(TrackPoint::time);
    if let (Some(first), Some(last)) = (first, last) {
        lines.push(format!("{} to {} GPST", first.format(0), last.format(0)));
    }
    let kinds: Vec<String> = SolutionKind::ALL
        .into_iter()
        .filter(|&kind| track.count(kind) > 0)
        .map(|kind| format!("{} {}", kind_name(kind), track.count(kind)))
        .collect();
    lines.push(kinds.join(", "));
    if track.dropped() > 0 {
        lines.push(format!(
            "{} oldest points removed, limit {LIVE_POINTS_MAX} points",
            track.dropped()
        ));
    }
    RowTexts {
        name,
        number: spread.map(distance_text),
        note: (track.dropped() > 0).then_some(DROPPED_NOTE),
        hover: lines.join("\n"),
    }
}

/// The spread of a track as it was calculated last.
#[derive(Clone, Copy, Debug)]
struct Spread {
    value: Option<f64>,
    id: u64,
    revision: u64,
    at: Instant,
}

/// What the list keeps between two frames.
#[derive(Default)]
pub(crate) struct LayerList {
    /// One entry for each origin, in the order of [`TrackOrigin`].
    spreads: [Option<Spread>; 2],
}

impl LayerList {
    /// The spread of `track`. A sort of all points costs time, so a track that grows
    /// while `connected` gets a new value only after [`SPREAD_PERIOD`] for each started
    /// [`SPREAD_STEP_POINTS`] points. The first value comes at once.
    fn spread(&mut self, track: &Track, connected: bool, now: Instant) -> Option<f64> {
        let slot = &mut self.spreads[track.origin() as usize];
        let due = slot.is_none_or(|old| {
            let steps = track.len().div_ceil(SPREAD_STEP_POINTS) as u32;
            old.id != track.id()
                || old.revision != track.revision()
                    && (!connected
                        || old.value.is_none()
                        || now.saturating_duration_since(old.at) >= SPREAD_PERIOD * steps)
        });
        if due {
            let points: Vec<[f64; 3]> = track.points().map(TrackPoint::ecef).collect();
            *slot = Some(Spread {
                value: horizontal_95(&points),
                id: track.id(),
                revision: track.revision(),
                at: now,
            });
        }
        slot.and_then(|spread| spread.value)
    }

    /// The tracks that the map shows, in the order of the list: the first one lies on
    /// top.
    pub(crate) fn shown<'a>(&self, tracks: &'a TrackStore, dark: bool) -> Vec<Shown<'a>> {
        tracks
            .tracks()
            .iter()
            .map(|track| {
                let (mark, color) = style(track.origin(), dark);
                Shown {
                    track,
                    name: name_of(track.origin()),
                    mark,
                    color,
                }
            })
            .collect()
    }

    /// Draws the heading and one row for each track of `tracks`.
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        tracks: &TrackStore,
        connected: bool,
        now: Instant,
    ) {
        for (index, slot) in self.spreads.iter_mut().enumerate() {
            if tracks.tracks().iter().all(|t| t.origin() as usize != index) {
                *slot = None;
            }
        }
        ui.heading(HEADING);
        if tracks.tracks().is_empty() {
            ui.label(EMPTY_TEXT);
            return;
        }
        ui.label(if connected {
            "receiver, live"
        } else {
            "receiver, last connection"
        });
        for track in tracks.tracks() {
            let spread = self.spread(track, connected, now);
            row(ui, track.origin(), &row_texts(track, spread));
        }
        ui.label(SPREAD_NOTE);
    }
}

/// Draws one row: the mark, the name and the number at the right edge.
fn row(ui: &mut egui::Ui, origin: TrackOrigin, texts: &RowTexts) {
    let label = |text: egui::RichText| egui::Label::new(text).selectable(false);
    let response = ui
        .vertical(|ui| {
            ui.horizontal(|ui| {
                let size = egui::Vec2::splat(2.0 * MARK_RADIUS);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let (mark, color) = style(origin, ui.visuals().dark_mode);
                paint_mark(ui.painter(), rect.center(), MARK_RADIUS, mark, color);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(number) = &texts.number {
                        ui.add(label(number.into()));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(label(texts.name.into()).truncate());
                    });
                });
            });
            if let Some(note) = texts.note {
                ui.add(label(egui::RichText::new(note).small()));
            }
        })
        .response;
    response
        .interact(egui::Sense::hover())
        .on_hover_text(&texts.hover);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::consts::RE_WGS84;
    use rtklib2_core::time::Time;

    fn push(store: &mut TrackStore, y: f64, kind: SolutionKind, time: Option<Time>) {
        let point = TrackPoint::new(time, [RE_WGS84, y, 0.0], kind);
        store.push(TrackOrigin::Receiver, point, Instant::now());
    }

    fn texts_of(store: &TrackStore) -> RowTexts {
        row_texts(&store.tracks()[0], None)
    }

    #[test]
    fn a_row_of_one_point_without_a_time() {
        let mut store = TrackStore::default();
        push(&mut store, 0.0, SolutionKind::Single, None);
        let texts = texts_of(&store);
        assert_eq!(texts.name, "receiver");
        assert_eq!(texts.number, None);
        assert_eq!(texts.note, None);
        assert_eq!(texts.hover, "1 point\nsingle 1");
    }

    // 388,818 s of week 2399 is Thursday 2026-01-01 12:00:18 GPST. Points without a time
    // do not count for the first and the last time.
    #[test]
    fn a_row_tells_the_times_and_the_kinds_in_order() {
        let time = |tow| Some(Time::from_gps_week(2399, tow).expect("a time"));
        let mut store = TrackStore::default();
        push(&mut store, 0.0, SolutionKind::Single, None);
        push(&mut store, 0.0, SolutionKind::Single, time(388_818.0));
        push(&mut store, 0.0, SolutionKind::Corrected, time(388_878.0));
        push(&mut store, 0.0, SolutionKind::Fix, None);
        let texts = row_texts(&store.tracks()[0], Some(1.314));
        assert_eq!(texts.number.as_deref(), Some("1.31 m"));
        assert_eq!(
            texts.hover,
            "4 points\n2026/01/01 12:00:18 to 2026/01/01 12:01:18 GPST\n\
             fix 1, corrected 1, single 2"
        );
    }

    // 1,000,001 points: one block of 256 left.
    #[test]
    fn a_row_tells_that_old_points_left() {
        let mut store = TrackStore::default();
        for _ in 0..=LIVE_POINTS_MAX {
            push(&mut store, 0.0, SolutionKind::Float, None);
        }
        let texts = texts_of(&store);
        assert_eq!(texts.note, Some("oldest points removed"));
        assert_eq!(
            texts.hover,
            "999745 points\nfloat 999745\n256 oldest points removed, limit 1000000 points"
        );
    }

    /// The spread that the list shows `ms` after `base`.
    fn spread_at(
        list: &mut LayerList,
        store: &TrackStore,
        connected: bool,
        base: Instant,
        ms: u64,
    ) -> Option<f64> {
        let now = base + Duration::from_millis(ms);
        let value = list.spread(&store.tracks()[0], connected, now);
        value.map(|m| (m * 1000.0).round() / 1000.0)
    }

    // Two points 1 m from their mean, then two more 10 m from it: the 95% distance goes
    // from 1 m to 10 m.
    #[test]
    fn the_spread_of_a_growing_track_is_calculated_once_a_second() {
        let base = Instant::now();
        let mut store = TrackStore::default();
        let mut list = LayerList::default();
        push(&mut store, 1.0, SolutionKind::Single, None);
        assert_eq!(spread_at(&mut list, &store, true, base, 0), None);
        // The first value comes at once.
        push(&mut store, -1.0, SolutionKind::Single, None);
        assert_eq!(spread_at(&mut list, &store, true, base, 10), Some(1.0));
        push(&mut store, 10.0, SolutionKind::Single, None);
        push(&mut store, -10.0, SolutionKind::Single, None);
        assert_eq!(spread_at(&mut list, &store, true, base, 510), Some(1.0));
        assert_eq!(spread_at(&mut list, &store, true, base, 1010), Some(10.0));
    }

    #[test]
    fn the_spread_is_new_at_once_without_a_connection_and_for_a_new_track() {
        let base = Instant::now();
        let mut store = TrackStore::default();
        let mut list = LayerList::default();
        for y in [1.0, -1.0] {
            push(&mut store, y, SolutionKind::Single, None);
        }
        assert_eq!(spread_at(&mut list, &store, true, base, 0), Some(1.0));
        for y in [10.0, -10.0] {
            push(&mut store, y, SolutionKind::Single, None);
        }
        assert_eq!(spread_at(&mut list, &store, false, base, 1), Some(10.0));
        let mut new = TrackStore::default();
        for y in [2.0, -2.0] {
            push(&mut new, y, SolutionKind::Single, None);
        }
        assert_eq!(spread_at(&mut list, &new, true, base, 2), Some(2.0));
    }

    // A new store has a new track of the same origin, with more points than the old one.
    #[test]
    fn the_spread_of_a_new_track_of_the_same_origin_comes_at_once() {
        let base = Instant::now();
        let mut list = LayerList::default();
        let track_of = |count: u8, metres: f64| {
            let mut store = TrackStore::default();
            for i in 0..count {
                let y = if i % 2 == 0 { metres } else { -metres };
                push(&mut store, y, SolutionKind::Single, None);
            }
            store
        };
        let old = track_of(4, 1.0);
        assert_eq!(spread_at(&mut list, &old, true, base, 0), Some(1.0));
        let new = track_of(10, 3.0);
        assert_eq!(spread_at(&mut list, &new, true, base, 100), Some(3.0));
    }

    // 100,001 points are two steps of 100,000, so the next value comes after 2 s.
    #[test]
    fn a_long_track_waits_longer_for_its_next_spread() {
        let base = Instant::now();
        let mut store = TrackStore::default();
        let mut list = LayerList::default();
        for _ in 0..=SPREAD_STEP_POINTS {
            push(&mut store, 0.0, SolutionKind::Single, None);
        }
        let revision_at = |list: &mut LayerList, store: &TrackStore, ms| {
            spread_at(list, store, true, base, ms);
            list.spreads[0].map(|spread| spread.revision)
        };
        assert_eq!(revision_at(&mut list, &store, 0), Some(100_001));
        push(&mut store, 0.0, SolutionKind::Single, None);
        assert_eq!(revision_at(&mut list, &store, 1_500), Some(100_001));
        assert_eq!(revision_at(&mut list, &store, 2_000), Some(100_002));
    }
}
