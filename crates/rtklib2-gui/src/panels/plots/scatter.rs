//! The ground plot: the east and north of the points of the times on screen, on a square
//! with the same scale in both directions and a cross at the origin.

use eframe::egui;

use super::{PlotFile, marker_radius};
use crate::layers::paint_mark;
use crate::panels::kind_color;
use crate::track::SolutionKind;

/// The most marks of all files together.
const MARKS_MAX: usize = 20_000;

/// The finest cell of one mark, in points.
const CELL: f32 = 2.0;

/// The factor of the radius of the mark of the cursor.
const POINTED_FACTOR: f32 = 2.0;

/// The room around the farthest point that the plot shows.
const ROOM: f64 = 1.05;

/// Half of the width of a plot of points that all lie at the origin (m).
const HALF_MIN_M: f64 = 0.01;

/// The grid lines of each half of the plot, about.
const LINES_PER_HALF: f64 = 4.0;

/// The points of one file for the plot.
pub(super) struct Cloud<'a> {
    pub(super) times: &'a [f64],
    pub(super) east: &'a [f64],
    pub(super) north: &'a [f64],
    pub(super) kinds: &'a [SolutionKind],
    /// Seconds from the start of the time axis to the start of the times.
    pub(super) shift: f64,
}

/// The kinds in the order in which the marks of one file are painted, so the last lies
/// on top. Bad points lie far out and show anyway; the fixed ones gather in a small
/// spot that the others would hide.
const PAINT_ORDER: [SolutionKind; 5] = [
    SolutionKind::Other,
    SolutionKind::Single,
    SolutionKind::Corrected,
    SolutionKind::Float,
    SolutionKind::Fix,
];

/// The marks of the plot, one for each cell that has a point of a file (and kind).
#[derive(Default)]
pub(super) struct Marks {
    /// File, kind and place from the upper left corner, in points.
    pub(super) marks: Vec<(usize, SolutionKind, egui::Vec2)>,
    /// Points on screen in time that lie outside the square.
    pub(super) outside: usize,
}

/// The marks of the points of `clouds` in the times `range`, on a square of `side`
/// points that shows `half` metres to each side. With `by_kind` each kind of a file has
/// marks of its own. The cells grow until there are at most [`MARKS_MAX`] marks.
pub(super) fn marks(
    clouds: &[Option<Cloud<'_>>],
    range: [f64; 2],
    half: f64,
    side: f32,
    by_kind: bool,
) -> Marks {
    let kinds = if by_kind { SolutionKind::ALL.len() } else { 1 };
    let mut cells = (side / CELL).ceil().max(1.0) as usize;
    let mut grids: Vec<Vec<bool>> = vec![Vec::new(); clouds.len() * kinds];
    let mut outside = 0;
    for (file, cloud) in clouds.iter().enumerate() {
        let Some(cloud) = cloud else {
            continue;
        };
        let from = cloud.times.partition_point(|&t| t + cloud.shift < range[0]);
        let to = cloud
            .times
            .partition_point(|&t| t + cloud.shift <= range[1]);
        for i in from..to {
            let (east, north) = (cloud.east[i], cloud.north[i]);
            if east.abs() > half || north.abs() > half {
                outside += 1;
                continue;
            }
            let cell = |part: f64| (((part + 1.0) / 2.0 * cells as f64) as usize).min(cells - 1);
            let (x, y) = (cell(east / half), cell(-north / half));
            let kind = if by_kind { cloud.kinds[i] as usize } else { 0 };
            let grid = &mut grids[file * kinds + kind];
            if grid.is_empty() {
                grid.resize(cells * cells, false);
            }
            grid[y * cells + x] = true;
        }
    }
    let count = |grids: &[Vec<bool>]| grids.iter().flatten().filter(|&&set| set).count();
    while count(&grids) > MARKS_MAX && cells > 1 {
        let larger = cells.div_ceil(2);
        for grid in grids.iter_mut().filter(|grid| !grid.is_empty()) {
            let mut merged = vec![false; larger * larger];
            for (i, _) in grid.iter().enumerate().filter(|(_, set)| **set) {
                merged[i / cells / 2 * larger + i % cells / 2] = true;
            }
            *grid = merged;
        }
        cells = larger;
    }
    let step = side / cells as f32;
    let mut marks = Vec::new();
    let order: &[SolutionKind] = if by_kind {
        &PAINT_ORDER
    } else {
        &SolutionKind::ALL[..1]
    };
    // The first file of the list lies on top, so it is painted last.
    for (file, grids) in grids.chunks(kinds).enumerate().rev() {
        for &kind in order {
            let grid = &grids[if by_kind { kind as usize } else { 0 }];
            for (i, _) in grid.iter().enumerate().filter(|(_, set)| **set) {
                let (x, y) = ((i % cells) as f32, (i / cells) as f32);
                let at = egui::vec2(x + 0.5, y + 0.5) * step;
                marks.push((file, kind, at));
            }
        }
    }
    Marks { marks, outside }
}

/// The smallest of 1, 2 and 5 times a power of ten that is at least `least`.
fn nice_step(least: f64) -> f64 {
    let power = 10f64.powf(least.log10().floor());
    let factor = [1.0, 2.0, 5.0].into_iter().find(|f| f * power >= least);
    factor.unwrap_or(10.0) * power
}

/// A grid step as text.
fn step_text(step_m: f64) -> String {
    let (value, unit) = if step_m < 0.01 {
        (step_m * 1_000.0, "mm")
    } else if step_m < 1.0 {
        (step_m * 100.0, "cm")
    } else if step_m < 1_000.0 {
        (step_m, "m")
    } else {
        (step_m / 1_000.0, "km")
    };
    format!("{} {unit}", (value * 1_000.0).round() / 1_000.0)
}

/// The line below a ground plot that says how many points it does not show.
pub(super) fn outside_text(count: usize) -> String {
    let points = if count == 1 { "point" } else { "points" };
    format!("{count} {points} outside")
}

/// Half of the width of the plot (m) for the farthest distance that it shall show.
pub(super) fn half_of(distance: f64) -> f64 {
    (distance * ROOM).max(HALF_MIN_M)
}

/// Draws the grid, the letters and the marks into a square of `side` points; true when
/// the user clicked it twice. `pointed` holds the file, east and north of each point of
/// the cursor, which gets a large mark with a rim.
pub(super) fn paint(
    ui: &mut egui::Ui,
    files: &[PlotFile<'_>],
    drawn: &Marks,
    half: f64,
    (side, by_kind): (f32, bool),
    pointed: &[(usize, [f64; 2])],
) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click());
    let painter = ui.painter_at(rect);
    let visuals = ui.visuals();
    let dark = visuals.dark_mode;
    painter.rect_filled(rect, 0.0, visuals.extreme_bg_color);
    let step = nice_step(half / LINES_PER_HALF);
    let grid = egui::Stroke::new(1.0, visuals.widgets.noninteractive.bg_stroke.color);
    let cross = egui::Stroke::new(1.0, visuals.weak_text_color());
    let scale = f64::from(side) / 2.0 / half;
    let last = (half / step) as i64;
    for k in -last..=last {
        let offset = (k as f64 * step * scale) as f32;
        let stroke = if k == 0 { cross } else { grid };
        let center = rect.center();
        painter.vline(center.x + offset, rect.y_range(), stroke);
        painter.hline(rect.x_range(), center.y - offset, stroke);
    }
    for &(file, kind, at) in &drawn.marks {
        let plotted = &files[file];
        let at = rect.min + at;
        if by_kind {
            let color = kind_color(kind, dark);
            paint_mark(&painter, at, marker_radius(), plotted.mark, color);
        } else {
            let square = egui::Rect::from_center_size(at, egui::Vec2::splat(CELL));
            painter.rect_filled(square, 0.0, plotted.color);
        }
    }
    for &(file, [east, north]) in pointed.iter().rev() {
        let offset = egui::vec2((east * scale) as f32, (-north * scale) as f32);
        let at = rect.center() + offset;
        if at.is_finite() {
            let plotted = &files[file];
            let radius = marker_radius() * POINTED_FACTOR;
            let rim = egui::Stroke::new(1.5, visuals.strong_text_color());
            painter.circle_stroke(at, radius + 2.0, rim);
            paint_mark(&painter, at, radius, plotted.mark, plotted.color);
        }
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let text = visuals.text_color();
    let inner = rect.shrink(4.0);
    for (at, align, label) in [
        (
            inner.left_top(),
            egui::Align2::LEFT_TOP,
            format!("Ground, grid {}", step_text(step)),
        ),
        (
            egui::pos2(rect.center().x + 4.0, inner.top() + 18.0),
            egui::Align2::LEFT_TOP,
            "N".to_owned(),
        ),
        (
            egui::pos2(inner.right(), rect.center().y - 2.0),
            egui::Align2::RIGHT_BOTTOM,
            "E".to_owned(),
        ),
    ] {
        painter.text(at, align, label, font.clone(), text);
    }
    response.double_clicked()
}

#[cfg(test)]
mod tests;
