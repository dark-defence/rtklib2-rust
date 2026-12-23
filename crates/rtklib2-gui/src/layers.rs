//! The list of the tracks under "Layers" in the left panel: for each track its mark, its
//! name and how much its points spread.

use eframe::egui;

use crate::panels::distance_text;
use crate::track::{LIVE_POINTS_MAX, SolutionKind, Track, TrackOrigin};

/// Said in a row whose track lost its oldest points.
const DROPPED_NOTE: &str = "oldest points removed";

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
