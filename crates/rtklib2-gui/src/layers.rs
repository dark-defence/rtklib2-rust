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
    /// A filled triangle that points up.
    TriangleUp,
    /// A filled square.
    Square,
    /// A filled triangle that points down.
    TriangleDown,
    /// Two thick lines across each other.
    Cross,
}

impl Mark {
    /// How much larger the radius of the mark under this one is, so that the edge it
    /// leaves is one point wide for each point that is asked for.
    pub(crate) fn rim_factor(self) -> f32 {
        match self {
            Mark::Circle => 1.0,
            Mark::Diamond | Mark::Cross => std::f32::consts::SQRT_2,
            // The sides of a triangle lie half a radius from its middle.
            Mark::TriangleUp | Mark::TriangleDown => 2.0,
            Mark::Square => 1.25,
        }
    }
}

/// A look that a track can have: a shape and a colour for the dark and the light theme.
/// Shape and colour go together, so that tracks differ also without colour.
struct Slot {
    mark: Mark,
    name: &'static str,
    dark: (u8, u8, u8),
    light: (u8, u8, u8),
}

/// The colours of the first three slots were checked for people who do not see all
/// colours; those of the others are start values, `untested`.
const SLOTS: [Slot; 6] = [
    Slot {
        mark: Mark::Circle,
        name: "blue circle",
        dark: (0x33, 0x8c, 0xed),
        light: (0x25, 0x7d, 0xe0),
    },
    Slot {
        mark: Mark::Diamond,
        name: "orange diamond",
        dark: (0xe7, 0x66, 0x24),
        light: (0xf4, 0x72, 0x30),
    },
    Slot {
        mark: Mark::TriangleUp,
        name: "green triangle up",
        dark: (0x00, 0xa8, 0x88),
        light: (0x00, 0xb8, 0x94),
    },
    Slot {
        mark: Mark::Square,
        name: "magenta square",
        dark: (0xd5, 0x5b, 0xb5),
        light: (0xb8, 0x39, 0x8f),
    },
    Slot {
        mark: Mark::TriangleDown,
        name: "violet triangle down",
        dark: (0x9a, 0x7b, 0xea),
        light: (0x73, 0x50, 0xd0),
    },
    Slot {
        mark: Mark::Cross,
        name: "yellow cross",
        dark: (0xd9, 0xc0, 0x2a),
        light: (0x8f, 0x7a, 0x00),
    },
];

/// The mark and the colour of a slot, for a dark or a light theme.
fn style(slot: usize, dark: bool) -> (Mark, egui::Color32) {
    let slot = &SLOTS[slot];
    let (r, g, b) = if dark { slot.dark } else { slot.light };
    (slot.mark, egui::Color32::from_rgb(r, g, b))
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
            polygon(painter, center, &corners, color);
        }
        Mark::TriangleUp | Mark::TriangleDown => {
            let up = if mark == Mark::TriangleUp { 1.0 } else { -1.0 };
            // The corners of an equal-sided triangle on a circle of `radius`.
            let (side, base) = (0.866 * radius, 0.5 * radius * up);
            let corners = [(0.0, -radius * up), (side, base), (-side, base)];
            polygon(painter, center, &corners, color);
        }
        Mark::Square => {
            let side = egui::Vec2::splat(1.6 * radius);
            let square = egui::Rect::from_center_size(center, side);
            painter.rect_filled(square, 0.0, color);
        }
        Mark::Cross => {
            let stroke = egui::Stroke::new(0.6 * radius, color);
            for reach in [egui::vec2(0.7, 0.7), egui::vec2(0.7, -0.7)] {
                let reach = reach * radius;
                painter.line_segment([center - reach, center + reach], stroke);
            }
        }
    }
}

/// A filled convex shape with its corners around `center`.
fn polygon(
    painter: &egui::Painter,
    center: egui::Pos2,
    corners: &[(f32, f32)],
    color: egui::Color32,
) {
    let corners = corners.iter().map(|&(x, y)| center + egui::vec2(x, y));
    painter.add(egui::Shape::convex_polygon(
        corners.collect(),
        color,
        egui::Stroke::NONE,
    ));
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
pub(crate) fn kind_name(kind: SolutionKind) -> &'static str {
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

/// How the list and the map show the track of one origin.
#[derive(Clone, Copy)]
struct RowState {
    shown: bool,
    slot: usize,
}

/// What a row asks the program to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayerAction {
    /// Show the track on the view Map.
    GoTo(TrackOrigin),
}

/// What the user did with a row.
#[derive(Clone, Copy)]
enum RowChange {
    Toggle,
    GoTo,
    Colour(usize),
    Up,
    Down,
}

/// The state of the rows. It stays when a connection starts or ends; it is not stored.
pub(crate) struct LayerList {
    /// One entry for each origin, in the order of [`TrackOrigin`].
    spreads: [Option<Spread>; 2],
    /// One entry for each origin, in the order of [`TrackOrigin`].
    rows: [RowState; 2],
    /// The order of the rows, from the top.
    order: [TrackOrigin; 2],
}

impl Default for LayerList {
    fn default() -> LayerList {
        LayerList {
            spreads: [None; 2],
            rows: [0, 1].map(|slot| RowState { shown: true, slot }),
            order: [TrackOrigin::Receiver, TrackOrigin::Rtklib2],
        }
    }
}

impl LayerList {
    /// The spread of `track`. A sort of all points costs time, so a track that grows
    /// while `connected` gets a new value only after [`SPREAD_PERIOD`] for each started
    /// [`SPREAD_STEP_POINTS`] points, and a track with more than that many points gets
    /// none while the user is `busy` with the pointer or the wheel. The first value
    /// comes at once.
    fn spread(&mut self, track: &Track, connected: bool, busy: bool, now: Instant) -> Option<f64> {
        let slot = &mut self.spreads[track.origin() as usize];
        let due = slot.is_none_or(|old| {
            let steps = track.len().div_ceil(SPREAD_STEP_POINTS) as u32;
            old.id != track.id()
                || old.revision != track.revision()
                    && !(busy && track.len() > SPREAD_STEP_POINTS)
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
        self.present(tracks)
            .filter(|track| self.rows[track.origin() as usize].shown)
            .map(|track| {
                let (mark, color) = style(self.rows[track.origin() as usize].slot, dark);
                Shown {
                    track,
                    name: name_of(track.origin()),
                    mark,
                    color,
                }
            })
            .collect()
    }

    /// The tracks in the order of the rows.
    fn present<'a>(&self, tracks: &'a TrackStore) -> impl Iterator<Item = &'a Track> {
        self.order
            .into_iter()
            .filter_map(|origin| tracks.tracks().iter().find(|t| t.origin() == origin))
    }

    /// Hides the track of `origin`, as the box of its row does.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn hide(&mut self, origin: TrackOrigin) {
        self.rows[origin as usize].shown = false;
    }

    fn apply(&mut self, origin: TrackOrigin, change: RowChange) -> Option<LayerAction> {
        match change {
            RowChange::Toggle => self.rows[origin as usize].shown ^= true,
            RowChange::GoTo => return Some(LayerAction::GoTo(origin)),
            RowChange::Colour(slot) => {
                // Two tracks never have the same look: they swap.
                let old = self.rows[origin as usize].slot;
                for row in &mut self.rows {
                    if row.slot == slot {
                        row.slot = old;
                    }
                }
                self.rows[origin as usize].slot = slot;
            }
            // There are two origins: a move swaps them.
            RowChange::Up | RowChange::Down => self.order.swap(0, 1),
        }
        None
    }

    /// Draws the heading and one row for each track of `tracks`, and returns what the
    /// user asks the program to do.
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        tracks: &TrackStore,
        connected: bool,
        now: Instant,
    ) -> Option<LayerAction> {
        for (index, slot) in self.spreads.iter_mut().enumerate() {
            if tracks.tracks().iter().all(|t| t.origin() as usize != index) {
                *slot = None;
            }
        }
        ui.heading(HEADING);
        if tracks.tracks().is_empty() {
            ui.label(EMPTY_TEXT);
            return None;
        }
        ui.label(if connected {
            "receiver, live"
        } else {
            "receiver, last connection"
        });
        let busy = ui.input(|i| {
            i.pointer.any_down()
                || i.smooth_scroll_delta() != egui::Vec2::ZERO
                || i.zoom_delta() != 1.0
        });
        let dark = ui.visuals().dark_mode;
        let present: Vec<&Track> = self.present(tracks).collect();
        let mut change = None;
        for (index, track) in present.iter().enumerate() {
            let origin = track.origin();
            let spread = self.spread(track, connected, busy, now);
            let state = self.rows[origin as usize];
            let (mark, color) = style(state.slot, dark);
            let look = RowLook {
                mark,
                color,
                state,
                first: index == 0,
                last: index + 1 == present.len(),
            };
            if let Some(asked) = row(ui, &row_texts(track, spread), &look) {
                change = Some((origin, asked));
            }
        }
        ui.label(SPREAD_NOTE);
        change.and_then(|(origin, asked)| self.apply(origin, asked))
    }
}

/// How a row looks besides its texts.
struct RowLook {
    mark: Mark,
    color: egui::Color32,
    state: RowState,
    first: bool,
    last: bool,
}

/// Draws one row: the box, the mark, the name, the number and the menu. Returns what the
/// user did with it.
fn row(ui: &mut egui::Ui, texts: &RowTexts, look: &RowLook) -> Option<RowChange> {
    let mut change = None;
    let shown = look.state.shown;
    let label = |text: &str| {
        let text = egui::RichText::new(text);
        let text = if shown { text } else { text.weak() };
        egui::Label::new(text).selectable(false)
    };
    let response = ui
        .vertical(|ui| {
            ui.horizontal(|ui| {
                let mut on = shown;
                let tick = ui.add(egui::Checkbox::without_text(&mut on));
                if tick.changed() {
                    change = Some(RowChange::Toggle);
                }
                let name = format!("Show {}", texts.name);
                tick.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &name)
                });
                let size = egui::Vec2::splat(2.0 * MARK_RADIUS);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                paint_mark(
                    ui.painter(),
                    rect.center(),
                    MARK_RADIUS,
                    look.mark,
                    look.color,
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    change = row_menu(ui, texts.name, look).or(change);
                    if let Some(number) = &texts.number {
                        ui.add(label(number));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(label(texts.name).truncate());
                    });
                });
            });
            if let Some(note) = texts.note {
                ui.add(egui::Label::new(egui::RichText::new(note).small()).selectable(false));
            }
        })
        .response;
    response
        .interact(egui::Sense::hover())
        .on_hover_text(&texts.hover);
    change
}

/// The menu of the row of the track `name`.
fn row_menu(ui: &mut egui::Ui, name: &str, look: &RowLook) -> Option<RowChange> {
    let mut change = None;
    let menu = ui.menu_button("...", |ui| {
        let item = |ui: &mut egui::Ui, enabled: bool, text: &str| {
            let clicked = ui.add_enabled(enabled, egui::Button::new(text)).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        if item(ui, look.state.shown, "Go to") {
            change = Some(RowChange::GoTo);
        }
        ui.menu_button("Colour", |ui| {
            for (slot, choice) in SLOTS.iter().enumerate() {
                if ui.radio(slot == look.state.slot, choice.name).clicked() {
                    change = Some(RowChange::Colour(slot));
                    ui.close();
                }
            }
        });
        if item(ui, !look.first, "Move up") {
            change = Some(RowChange::Up);
        }
        if item(ui, !look.last, "Move down") {
            change = Some(RowChange::Down);
        }
    });
    let spoken = format!("Menu of {name}");
    menu.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &spoken));
    change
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
        let value = list.spread(&store.tracks()[0], connected, false, now);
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

    // A long track keeps its number while the user is busy with the pointer, and gets
    // the new one in the first frame without input. A short or a new track does not
    // wait.
    #[test]
    fn a_long_track_waits_for_its_spread_while_the_user_is_busy() {
        let base = Instant::now();
        let fill = |store: &mut TrackStore, count: usize| {
            for _ in 0..count {
                push(store, 0.0, SolutionKind::Single, None);
            }
        };
        let revision = |list: &mut LayerList, store: &TrackStore, busy, ms| {
            let now = base + Duration::from_millis(ms);
            list.spread(&store.tracks()[0], true, busy, now);
            list.spreads[0].map(|spread| spread.revision)
        };
        let mut store = TrackStore::default();
        let mut list = LayerList::default();
        fill(&mut store, SPREAD_STEP_POINTS + 1);
        assert_eq!(revision(&mut list, &store, false, 0), Some(100_001));
        fill(&mut store, 1);
        assert_eq!(revision(&mut list, &store, true, 2_000), Some(100_001));
        assert_eq!(revision(&mut list, &store, false, 2_000), Some(100_002));

        let mut store = TrackStore::default();
        fill(&mut store, SPREAD_STEP_POINTS - 1);
        assert_eq!(revision(&mut list, &store, true, 3_000), Some(99_999));
        fill(&mut store, 1);
        assert_eq!(revision(&mut list, &store, true, 4_000), Some(100_000));

        let mut store = TrackStore::default();
        fill(&mut store, SPREAD_STEP_POINTS + 2);
        assert_eq!(revision(&mut list, &store, true, 4_001), Some(100_002));
    }

    /// The names, marks and origins of the tracks that the map gets, from the top.
    fn looks(list: &LayerList, store: &TrackStore) -> Vec<(&'static str, Mark)> {
        let shown = list.shown(store, true);
        shown.iter().map(|s| (s.name, s.mark)).collect()
    }

    // A taken look is swapped, a move swaps the rows, a hidden track leaves the map.
    #[test]
    fn the_rows_swap_their_looks_and_places_and_hide() {
        let mut store = TrackStore::default();
        for origin in [TrackOrigin::Receiver, TrackOrigin::Rtklib2] {
            let point = TrackPoint::new(None, [RE_WGS84, 0.0, 0.0], SolutionKind::Single);
            store.push(origin, point, Instant::now());
        }
        let receiver = |mark| ("receiver", mark);
        let rtklib2 = |mark| ("rtklib2 single", mark);
        let mut list = LayerList::default();
        assert_eq!(
            looks(&list, &store),
            [receiver(Mark::Circle), rtklib2(Mark::Diamond)]
        );
        list.apply(TrackOrigin::Receiver, RowChange::Colour(1));
        assert_eq!(
            looks(&list, &store),
            [receiver(Mark::Diamond), rtklib2(Mark::Circle)]
        );
        list.apply(TrackOrigin::Receiver, RowChange::Colour(5));
        assert_eq!(
            looks(&list, &store),
            [receiver(Mark::Cross), rtklib2(Mark::Circle)]
        );
        list.apply(TrackOrigin::Rtklib2, RowChange::Up);
        assert_eq!(
            looks(&list, &store),
            [rtklib2(Mark::Circle), receiver(Mark::Cross)]
        );
        list.apply(TrackOrigin::Rtklib2, RowChange::Down);
        list.apply(TrackOrigin::Receiver, RowChange::Toggle);
        assert_eq!(looks(&list, &store), [rtklib2(Mark::Circle)]);
        assert_eq!(
            list.apply(TrackOrigin::Receiver, RowChange::GoTo),
            Some(LayerAction::GoTo(TrackOrigin::Receiver))
        );
    }
}
