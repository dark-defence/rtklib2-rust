//! When the messages of a caster came: one row for each message number and one tick
//! for each arrival, over the same time as the plot of the data rate above it.

use std::time::{Duration, Instant};

use eframe::egui;
use egui_plot::{AxisHints, GridInput, GridMark};

use super::plot_name;
use crate::corrections::Received;
use crate::message::{STALE_LIMIT, is_stale};
use crate::panels::dashboard::LINE_COLOR;
use crate::panels::plots::Y_AXIS_WIDTH;
use crate::panels::{STALE_COLOR, fixed_plot};

/// The heading of the timeline.
pub(super) const HEADING: &str = "Messages over time";

/// The height of one row, points (start value, `untested`).
const ROW_HEIGHT: f32 = 14.0;

/// The height of the labels below the plot, points.
const LABELS_HEIGHT: f32 = 34.0;

/// The width of a tick, points (start value, `untested`), and its height as a part of
/// the height of a row.
const TICK_WIDTH: f32 = 1.5;
const TICK_PART: f32 = 0.7;

/// The part of the width of the data that a plot leaves free at each side, as the
/// default of `egui_plot`, so that the time axis stands in line with that of the plot
/// above.
const MARGIN_PART: f32 = 0.05;

/// The places of the ticks of one row on the x axis (points): at most one in each
/// column of pixels, with `pixels` pixels per point. `places` rise.
pub(super) fn one_per_column(places: impl Iterator<Item = f32>, pixels: f32) -> Vec<f32> {
    let mut last = None;
    places
        .filter(|&place| {
            let column = (place * pixels).floor();
            let new = last != Some(column);
            last = Some(column);
            new
        })
        .collect()
}

/// What the timeline says of the numbers that have no row.
pub(super) fn left_out_text(numbers: usize) -> String {
    format!("{numbers} more message numbers have no row. The table below counts them.")
}

/// Draws the heading and the timeline of the last `range`, seen at `now`.
pub(super) fn show(ui: &mut egui::Ui, received: &Received, range: Duration, now: Instant) {
    let history = received.history.as_ref();
    let rows = history.map_or_else(Vec::new, |history| history.arrivals(now, range));
    let grey = received
        .last_data
        .is_some_and(|at| is_stale(at, now, STALE_LIMIT));
    if rows.is_empty() {
        ui.label(format!("{HEADING}: no message yet"));
        return;
    }
    let heading = egui::RichText::new(HEADING);
    let heading = if grey {
        heading.color(STALE_COLOR)
    } else {
        heading
    };
    ui.label(heading);
    let count = rows.len();
    // The lowest number stands on top.
    let numbers: Vec<u16> = rows.iter().map(|row| row.0).collect();
    let height = |index: usize| (count - 1 - index) as f64;
    let axis = AxisHints::new_y()
        .min_thickness(Y_AXIS_WIDTH)
        .label_spacing(egui::Rangef::new(0.0, 1.0))
        .formatter(move |mark: GridMark, _| {
            let row = (count - 1).checked_sub(mark.value.round() as usize);
            let number = row
                .filter(|_| mark.value > -0.5)
                .and_then(|row| numbers.get(row));
            number.map(u16::to_string).unwrap_or_default()
        });
    let response = fixed_plot("corrections_timeline")
        .height(count as f32 * ROW_HEIGHT + LABELS_HEIGHT)
        .custom_y_axes(vec![axis])
        .y_grid_spacer(move |_: GridInput| {
            let mark = |row| GridMark {
                value: row as f64,
                step_size: 1.0,
            };
            (0..count).map(mark).collect()
        })
        .set_margin_fraction(egui::vec2(MARGIN_PART, 0.0))
        .include_x(-range.as_secs_f64())
        .include_x(0.0)
        .include_y(-0.5)
        .include_y(count as f64 - 0.5)
        .show_grid([true, false])
        .x_axis_label("s before now")
        .show(ui, |_| ());
    let transform = response.transform;
    let frame = *transform.frame();
    let color = if grey { STALE_COLOR } else { LINE_COLOR };
    let stroke = egui::Stroke::new(TICK_WIDTH, color);
    let painter = ui.painter().with_clip_rect(frame);
    let pixels = ui.ctx().pixels_per_point();
    let half = 0.5 * TICK_PART * frame.height() / count as f32;
    for (index, (_, times)) in rows.iter().enumerate() {
        let y = transform.position_from_point_y(height(index));
        let places = times
            .iter()
            .map(|&time| transform.position_from_point_x(time));
        for x in one_per_column(places, pixels) {
            let ends = [egui::pos2(x, y - half), egui::pos2(x, y + half)];
            painter.line_segment(ends, stroke);
        }
    }
    let name = format!(
        "{}. The table below has the numbers.",
        plot_name(HEADING, range)
    );
    response
        .response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name.as_str()));
    let without = history.map_or(0, |history| history.numbers_without_row());
    if without > 0 {
        ui.add(egui::Label::new(left_out_text(without)).wrap());
    }
}
