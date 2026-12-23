//! The list of the tracks under "Layers" in the left panel: for each track its mark, its
//! name and how much its points spread.

use std::time::{Duration, Instant};

use eframe::egui;

use crate::compare::horizontal_95;
use crate::panels::distance_text;
use crate::track::{LIVE_POINTS_MAX, SolutionKind, Track, TrackOrigin, TrackStore};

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
    let name = match track.origin() {
        TrackOrigin::Receiver => "receiver",
        TrackOrigin::Rtklib2 => "rtklib2 single",
    };
    let points = if track.len() == 1 { "point" } else { "points" };
    let mut lines = vec![format!("{} {points}", track.len())];
    let first = track.points().find_map(|point| point.time);
    let last = track.points().rev().find_map(|point| point.time);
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
            old.revision != track.revision()
                && (!connected
                    || old.value.is_none()
                    // A smaller revision is a new track.
                    || track.revision() < old.revision
                    || now.saturating_duration_since(old.at) >= SPREAD_PERIOD * steps)
        });
        if due {
            let points: Vec<[f64; 3]> = track.points().map(|point| point.ecef).collect();
            *slot = Some(Spread {
                value: horizontal_95(&points),
                revision: track.revision(),
                at: now,
            });
        }
        slot.and_then(|spread| spread.value)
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

