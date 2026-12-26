//! The dashboard: plots of the live data over the last minutes, and the scatter of the
//! horizontal positions with their numbers.

use std::time::{Duration, Instant};

use eframe::egui;
use egui_plot::{AxisHints, Legend, Line, LineStyle, PlotTransform, Points, VLine};
use rtklib2_formats::ubx::Message;
use rtklib2_formats::ubx::nav::NavPvt;
use rtklib2_formats::ubx::nav_sat::NavSig;

use super::fix::{HP_METRE_DECIMALS, PVT_METRE_DECIMALS};
use super::plots::{square_axes, value_axis};
use super::{STALE_COLOR, fixed_plot, none_text, number_text, value_label};
use crate::compare::{Reference, local_points, statistics};
use crate::history::{EpochSample, HISTORY_WINDOW, History};
use crate::message::{STALE_LIMIT, is_stale};

/// Height of a time plot in points (start value, `untested`).
const PLOT_HEIGHT: f32 = 130.0;
/// Height of the scatter in points (start value, `untested`).
const SCATTER_HEIGHT: f32 = 300.0;
/// The colour of the first line of a plot (start value, `untested`).
pub(crate) const LINE_COLOR: egui::Color32 = egui::Color32::from_rgb(66, 133, 244);
/// The colour of the second accuracy line (start value, `untested`).
const SECOND_LINE_COLOR: egui::Color32 = egui::Color32::from_rgb(244, 160, 0);
/// The colour of the scatter points (start value, `untested`).
const POINT_COLOR: egui::Color32 = egui::Color32::from_rgb(15, 157, 88);
/// The radius of a scatter point in points (start value, `untested`).
const POINT_RADIUS: f32 = 2.5;
/// Decimals of the mean C/N0 in dB-Hz (start value, `untested`).
const CNO_DECIMALS: usize = 1;
/// Decimals of the number of satellites: it is a count.
const SATELLITE_DECIMALS: usize = 0;
/// The scale of the scatter: one metre east is as long as one metre north.
const SCATTER_DATA_ASPECT: f32 = 1.0;
/// Decimals of the PDOP: the scale of `pDOP` is 0.01 (UBX-22008968 R01, 3.15.13).
const PDOP_DECIMALS: usize = 2;
/// The label of the time axis.
const TIME_AXIS_LABEL: &str = "s before now";
/// The same for a recording, which is seen at the shown time.
const RECORDED_AXIS_LABEL: &str = "s before the shown time";
/// The start reference of the scatter (start value, `untested`).
pub(crate) const START_REFERENCE: Reference = Reference::FirstFix;
/// The x value of a sample on the time axis: the seconds before the view time, so it
/// is 0 or less. The view time is the time of the disconnect after a disconnect, so the
/// plots stop moving then.
pub(crate) fn x_seconds(at: Instant, view_time: Instant) -> f64 {
    -view_time.saturating_duration_since(at).as_secs_f64()
}

/// True when a plot is grey: its newest sample is older than the stale limit at `now`.
/// A plot with no sample is not grey; it shows its "no value yet" text.
pub(crate) fn plot_is_grey(newest: Option<Instant>, now: Instant) -> bool {
    newest.is_some_and(|at| is_stale(at, now, STALE_LIMIT))
}

/// The samples of one line of a plot.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LineData {
    /// The points: seconds before the view time and the value.
    pub(crate) points: Vec<[f64; 2]>,
    /// Arrival time and value of the newest sample that has a value, for the title.
    pub(crate) newest: Option<(Instant, f64)>,
    /// Arrival time of the newest point, for the grey of the plot. It stays when the
    /// title takes no value of it.
    pub(crate) last_at: Option<Instant>,
}

/// True when a plot of these lines is grey at `now`: by its newest point.
pub(crate) fn lines_are_grey<'a>(
    lines: impl IntoIterator<Item = &'a LineData>,
    now: Instant,
) -> bool {
    let newest = lines.into_iter().filter_map(|data| data.last_at).max();
    plot_is_grey(newest, now)
}

/// The line of the samples `(time, value)`, where a sample without a value is left
/// out, seen at `view_time`.
pub(crate) fn line_data<'a>(
    samples: impl Iterator<Item = (Instant, Option<f64>)> + 'a,
    view_time: Instant,
) -> LineData {
    let mut data = LineData::default();
    for (at, value) in samples {
        if let Some(value) = value {
            data.points.push([x_seconds(at, view_time), value]);
            data.newest = Some((at, value));
            data.last_at = Some(at);
        }
    }
    data
}

/// A line of the epoch samples; `pick` gives the value of a sample.
fn epoch_line(
    history: &History,
    view_time: Instant,
    pick: fn(&EpochSample) -> Option<f64>,
) -> LineData {
    line_data(
        history.epochs(view_time).map(|(at, s)| (*at, pick(s))),
        view_time,
    )
}

/// The text of the newest value in the title of a plot: the value with `decimals` and
/// the `unit`.
pub(crate) fn newest_text(data: &LineData, decimals: usize, unit: &str) -> Option<String> {
    data.newest.map(|(_, value)| {
        let value = number_text(value, decimals);
        format!("{value} {unit}").trim_end().to_owned()
    })
}

/// Empty space between two labels of one row in points (start value, `untested`).
const LABEL_GAP: f32 = 6.0;
/// The most rows of labels above a time plot (start value, `untested`).
const LABEL_ROWS: usize = 3;
/// Space between the edge of a label box and its text in points (start value,
/// `untested`).
const LABEL_PAD: egui::Vec2 = egui::vec2(4.0, 1.0);
/// The width of the line of a mark in points (start value, `untested`).
const MARK_WIDTH: f32 = 1.5;
/// The length of a dash of a mark in points, as `LineStyle::dashed_dense`.
const MARK_DASH: f32 = 5.0;
/// The gap between two dashes of a mark: the dash in the golden ratio, as `egui_plot`
/// draws it.
const MARK_DASH_GAP: f32 = MARK_DASH * (std::f32::consts::GOLDEN_RATIO - 1.0);

/// A change at one time of a plot: a vertical line with a label above the plot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Mark {
    /// Seconds before the view time.
    pub(crate) x: f64,
    /// The label.
    pub(crate) text: &'static str,
    /// The line is dashed, else solid.
    pub(crate) dashed: bool,
}

/// The pieces of a line that is cut at the x values of `cuts`, which rise: a point at or
/// left of a cut is on its left side. No piece is empty, but a line without points is
/// one empty piece, so that it keeps its legend entry.
pub(crate) fn cut_at(points: &[[f64; 2]], cuts: &[f64]) -> Vec<Vec<[f64; 2]>> {
    let mut pieces = Vec::new();
    let mut rest = points;
    for &cut in cuts {
        let (left, right) = rest.split_at(rest.partition_point(|p| p[0] <= cut));
        if !left.is_empty() {
            pieces.push(left.to_vec());
        }
        rest = right;
    }
    if !rest.is_empty() || pieces.is_empty() {
        pieces.push(rest.to_vec());
    }
    pieces
}

/// The place of a label above a time plot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LabelPlace {
    /// The row, 0 next to the plot.
    pub(crate) row: usize,
    /// The left edge of the box.
    pub(crate) left: f32,
}

/// Places the labels `(x of the line, width of the box)`, which come in the order of x,
/// in the strip from `left` to `right`. A box starts at its line and moves left when it
/// would leave the strip. The label of the line at the right is placed first; each takes
/// the lowest row where it is at least [`LABEL_GAP`] from every other box. `None` when
/// [`LABEL_ROWS`] rows have no room.
pub(crate) fn label_places(
    left: f32,
    right: f32,
    labels: &[(f32, f32)],
) -> Vec<Option<LabelPlace>> {
    let mut places = vec![None; labels.len()];
    let mut taken: [Vec<(f32, f32)>; LABEL_ROWS] = Default::default();
    for (place, &(x, width)) in places.iter_mut().zip(labels).rev() {
        let start = x.min(right - width).max(left);
        let end = start + width;
        let free = taken.iter().position(|row| {
            row.iter()
                .all(|&(a, b)| end + LABEL_GAP <= a || b + LABEL_GAP <= start)
        });
        if let Some(row) = free {
            taken[row].push((start, end));
            *place = Some(LabelPlace { row, left: start });
        }
    }
    places
}

/// What a time plot says about itself.
pub(crate) struct PlotSpec<'a> {
    /// Id of the plot.
    pub(crate) id: &'a str,
    /// Title, before the newest values.
    pub(crate) title: &'a str,
    /// Decimals of the newest value.
    pub(crate) decimals: usize,
    /// Unit of the newest value.
    pub(crate) unit: &'a str,
    /// Shown when no line has a value.
    pub(crate) empty_text: &'a str,
    /// The marks of the plot, oldest first. Each line is cut at each mark.
    pub(crate) marks: &'a [Mark],
    /// The data is that of a recording.
    pub(crate) recorded: bool,
    /// The time that the plot shows before now.
    pub(crate) window: Duration,
    /// The least width of the value axis, for plots whose frames stand in line.
    pub(crate) axis_width: Option<f32>,
}

/// The text of the newest value of one line: the value, with the name of the line before
/// it when the line has a name.
pub(crate) fn line_value_text(name: &str, value: &str) -> String {
    if name.is_empty() {
        value.to_owned()
    } else {
        format!("{name} {value}")
    }
}

/// The lines of the time plots at one view time.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PlotLines {
    /// Satellites used.
    pub(crate) satellites: LineData,
    /// Horizontal accuracy.
    pub(crate) horizontal: LineData,
    /// Vertical accuracy.
    pub(crate) vertical: LineData,
    /// Position DOP.
    pub(crate) pdop: LineData,
    /// Mean C/N0 of the used signals.
    pub(crate) strength: LineData,
}

/// The lines of all time plots as seen at `view_time`. It does not look at `now`: after
/// a disconnect the view time stays at the disconnect, so the lines stop moving.
pub(crate) fn plot_lines(history: &History, view_time: Instant) -> PlotLines {
    PlotLines {
        satellites: epoch_line(history, view_time, |s| Some(f64::from(s.num_sv))),
        horizontal: epoch_line(history, view_time, |s| s.h_acc_m),
        vertical: epoch_line(history, view_time, |s| s.v_acc_m),
        pdop: epoch_line(history, view_time, |s| s.pdop),
        strength: line_data(
            history.strengths(view_time).map(|(at, v)| (*at, Some(*v))),
            view_time,
        ),
    }
}

/// The height of one row of labels.
fn label_row_height(ui: &egui::Ui) -> f32 {
    ui.text_style_height(&egui::TextStyle::Body) + 2.0 * LABEL_PAD.y
}

/// Draws the labels of `marks` in `strip`, the space above the plot of `transform`,
/// and the line of each placed label up to its row. The lines are drawn first, so
/// that each lies behind the labels of the others.
fn mark_labels(ui: &egui::Ui, strip: egui::Rect, transform: &PlotTransform, marks: &[Mark]) {
    let painter = ui.painter();
    let color = ui.visuals().text_color();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let height = label_row_height(ui);
    let galleys: Vec<_> = marks
        .iter()
        .map(|mark| painter.layout_no_wrap(mark.text.to_owned(), font.clone(), color))
        .collect();
    let labels: Vec<(f32, f32)> = marks
        .iter()
        .zip(&galleys)
        .map(|(mark, galley)| {
            let x = transform.position_from_point_x(mark.x);
            (x, galley.size().x + 2.0 * LABEL_PAD.x)
        })
        .collect();
    let frame = transform.frame();
    let places = label_places(frame.left(), frame.right(), &labels);
    let stroke = egui::Stroke::new(MARK_WIDTH, color);
    let row_top = |row: usize| strip.bottom() - height * (row as f32 + 1.0);
    for ((mark, &(x, _)), place) in marks.iter().zip(&labels).zip(&places) {
        let Some(place) = place else { continue };
        let line = [
            egui::pos2(x, frame.top()),
            egui::pos2(x, row_top(place.row)),
        ];
        if mark.dashed {
            painter.extend(egui::Shape::dashed_line(
                &line,
                stroke,
                MARK_DASH,
                MARK_DASH_GAP,
            ));
        } else {
            painter.line_segment(line, stroke);
        }
    }
    for ((galley, &(_, width)), place) in galleys.into_iter().zip(&labels).zip(&places) {
        let Some(place) = place else { continue };
        let min = egui::pos2(place.left, row_top(place.row));
        // The plate starts right of a line at the left edge of the box.
        let plate = egui::Rect::from_min_max(
            min + egui::vec2(MARK_WIDTH, 0.0),
            min + egui::vec2(width, height),
        );
        painter.rect_filled(plate, 0.0, ui.visuals().panel_fill);
        painter.galley(min + LABEL_PAD, galley, color);
    }
}

/// Draws one time plot with a title that shows the newest value of each line. `lines`
/// holds the name, the data and the colour of each line.
pub(crate) fn time_plot(
    ui: &mut egui::Ui,
    spec: &PlotSpec,
    lines: &[(&str, &LineData, egui::Color32)],
    now: Instant,
) {
    let PlotSpec {
        id,
        title,
        decimals,
        unit,
        empty_text,
        marks,
        recorded,
        window,
        axis_width,
    } = *spec;
    let grey = lines_are_grey(lines.iter().map(|(_, data, _)| *data), now);
    let values: Vec<String> = lines
        .iter()
        .filter_map(|(name, data, _)| {
            newest_text(data, decimals, unit).map(|text| line_value_text(name, &text))
        })
        .collect();
    let heading = if values.is_empty() {
        format!("{title}: {empty_text}")
    } else {
        format!("{title}: {}", values.join(", "))
    };
    value_label(ui, heading, grey);
    let series: Vec<(String, Vec<[f64; 2]>, egui::Color32)> = lines
        .iter()
        .map(|(name, data, color)| {
            let color = if grey { STALE_COLOR } else { *color };
            ((*name).to_owned(), data.points.clone(), color)
        })
        .collect();
    // The space of the labels, only while there is a mark: one row for each, up to
    // the most rows.
    let strip = (!marks.is_empty()).then(|| {
        let rows = marks.len().min(LABEL_ROWS) as f32;
        let size = egui::vec2(ui.available_width(), rows * label_row_height(ui));
        ui.allocate_exact_size(size, egui::Sense::hover()).0
    });
    let cuts: Vec<f64> = marks.iter().map(|mark| mark.x).collect();
    let stroke = egui::Stroke::new(MARK_WIDTH, ui.visuals().text_color());
    let plot = fixed_plot(id.to_owned()).height(PLOT_HEIGHT);
    // A value with no decimals is a count.
    let mut axis = AxisHints::new_y();
    if let Some(width) = axis_width {
        axis = axis.min_thickness(width);
    }
    let mut plot = value_axis(plot, axis, decimals == 0);
    // A plot with several named lines needs a legend to tell them apart.
    if lines.len() > 1 {
        plot = plot.legend(Legend::default());
    }
    let response = plot
        .include_x(-window.as_secs_f64())
        .include_x(0.0)
        .include_y(0.0)
        .x_axis_label(if recorded {
            RECORDED_AXIS_LABEL
        } else {
            TIME_AXIS_LABEL
        })
        .show(ui, |plot_ui| {
            // A line with no name has no legend entry.
            for mark in marks {
                let style = if mark.dashed {
                    LineStyle::dashed_dense()
                } else {
                    LineStyle::Solid
                };
                let line = VLine::new("", mark.x).stroke(stroke).style(style);
                plot_ui.vline(line.allow_hover(false));
            }
            // The pieces of one line share its name and so one legend entry.
            for (name, points, color) in series {
                for piece in cut_at(&points, &cuts) {
                    plot_ui.line(Line::new(name.clone(), piece).color(color));
                }
            }
        });
    if let Some(strip) = strip {
        mark_labels(ui, strip, &response.transform, marks);
    }
}

/// The local points (east, north, up in m) of the positions in the window at
/// `view_time`, and the reference that they use.
pub(crate) fn local_view(
    history: &History,
    view_time: Instant,
    reference: Reference,
) -> Vec<[f64; 3]> {
    let points: Vec<_> = history.positions(view_time).map(|(_, p)| *p).collect();
    local_points(&points, history.first_position(), reference)
}

/// Draws the scatter and the numbers.
fn scatter(
    ui: &mut egui::Ui,
    history: &History,
    reference: &mut Reference,
    view_time: Instant,
    now: Instant,
    recording: bool,
) {
    ui.heading("Horizontal position");
    ui.horizontal(|ui| {
        ui.label("Reference:");
        ui.selectable_value(reference, Reference::FirstFix, "first fix");
        ui.selectable_value(reference, Reference::WindowMean, "window mean");
    });
    let newest = history.positions(view_time).last().map(|(at, _)| *at);
    let grey = plot_is_grey(newest, now);
    let local = local_view(history, view_time, *reference);
    if local.is_empty() {
        ui.label(none_text("fix", recording));
    }
    let color = if grey { STALE_COLOR } else { POINT_COLOR };
    let points: Vec<[f64; 2]> = local.iter().map(|p| [p[0], p[1]]).collect();
    let reach = points
        .iter()
        .flatten()
        .fold(0.0_f64, |most, v| most.max(v.abs()));
    let plot = fixed_plot("dashboard_scatter")
        .height(SCATTER_HEIGHT)
        .data_aspect(SCATTER_DATA_ASPECT);
    square_axes(plot, ui, reach, ["east (m)", "north (m)"]).show(ui, move |plot_ui| {
        plot_ui.points(
            Points::new("position", points)
                .color(color)
                .radius(POINT_RADIUS),
        );
    });
    let stats = statistics(&local);
    egui::Grid::new("dashboard_statistics")
        .striped(true)
        .num_columns(3)
        .show(ui, |ui| {
            ui.strong("");
            ui.strong("mean (m)");
            ui.strong("std dev (m)");
            ui.end_row();
            value_label(ui, format!("n = {}", stats.map_or(0, |s| s.n)), grey);
            ui.end_row();
            for (axis, name) in ["east", "north", "up"].into_iter().enumerate() {
                ui.label(name);
                match stats {
                    Some(s) => {
                        value_label(ui, number_text(s.mean[axis], HP_METRE_DECIMALS), grey);
                        value_label(
                            ui,
                            format!("{:.*}", HP_METRE_DECIMALS, s.std_dev[axis]),
                            grey,
                        );
                    }
                    None => {
                        ui.label("-");
                        ui.label("-");
                    }
                }
                ui.end_row();
            }
        });
}

/// Draws the dashboard. `view_time` is the time of the disconnect after a disconnect,
/// else `now`; `reference` is the choice of the reference of the scatter.
pub(crate) fn show(
    ui: &mut egui::Ui,
    history: &History,
    reference: &mut Reference,
    view_time: Instant,
    now: Instant,
    recording: bool,
) {
    let lines = plot_lines(history, view_time);
    let no_pvt = none_text(NavPvt::NAME, recording);
    let no_fix = none_text("fix", recording);
    let no_signal = format!("{} ({})", none_text("used signal", recording), NavSig::NAME);
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.columns(2, |columns| {
                let ui = &mut columns[0];
                time_plot(
                    ui,
                    &PlotSpec {
                        id: "dashboard_satellites",
                        title: "Satellites used",
                        decimals: SATELLITE_DECIMALS,
                        unit: "",
                        empty_text: &no_pvt,
                        marks: &[],
                        recorded: recording,
                        window: HISTORY_WINDOW,
                        axis_width: None,
                    },
                    &[("", &lines.satellites, LINE_COLOR)],
                    now,
                );
                time_plot(
                    ui,
                    &PlotSpec {
                        id: "dashboard_strength",
                        title: "Mean C/N0 of used signals",
                        decimals: CNO_DECIMALS,
                        unit: "dB-Hz",
                        empty_text: &no_signal,
                        marks: &[],
                        recorded: recording,
                        window: HISTORY_WINDOW,
                        axis_width: None,
                    },
                    &[("", &lines.strength, LINE_COLOR)],
                    now,
                );
                time_plot(
                    ui,
                    &PlotSpec {
                        id: "dashboard_accuracy",
                        title: "Accuracy",
                        decimals: PVT_METRE_DECIMALS,
                        unit: "m",
                        empty_text: &no_fix,
                        marks: &[],
                        recorded: recording,
                        window: HISTORY_WINDOW,
                        axis_width: None,
                    },
                    &[
                        ("horizontal", &lines.horizontal, LINE_COLOR),
                        ("vertical", &lines.vertical, SECOND_LINE_COLOR),
                    ],
                    now,
                );
                time_plot(
                    ui,
                    &PlotSpec {
                        id: "dashboard_pdop",
                        title: "PDOP",
                        decimals: PDOP_DECIMALS,
                        unit: "",
                        empty_text: &no_fix,
                        marks: &[],
                        recorded: recording,
                        window: HISTORY_WINDOW,
                        axis_width: None,
                    },
                    &[("", &lines.pdop, LINE_COLOR)],
                    now,
                );
                scatter(
                    &mut columns[1],
                    history,
                    reference,
                    view_time,
                    now,
                    recording,
                );
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Model;
    use crate::message::Decoded;
    use crate::session::Event;
    use rtklib2_formats::ubx::Frame;
    use std::time::Duration;

    #[test]
    fn a_sample_before_the_view_time_has_a_negative_x() {
        let view = Instant::now() + Duration::from_secs(100);
        let sample = view - Duration::from_millis(2500);
        assert_eq!(x_seconds(sample, view), -2.5);
        assert_eq!(x_seconds(view, view), 0.0);
    }

    /// A NAV-PVT event that arrived at `at` (3.15.13: 92 bytes; all zero gives
    /// `numSV` 0).
    fn pvt_event(at: Instant) -> Event {
        let frame = Frame::new(0x01, 0x07, vec![0u8; 92]).unwrap();
        Event::Message(Decoded::from_frame(&frame), at)
    }

    // One NAV-PVT arrived 2 s before the disconnect at t0. The view time is the time of
    // the disconnect, so the lines are the same 1 s and 10 s later, with x = -2. They use
    // `Model::view_time`, so a line that took `now` instead would show x = -3 at t0 + 1 s
    // and x = -12 at t0 + 10 s, and the equality and the value would fail. A model that
    // has not ended follows `now`: x = -12 at t0 + 10 s.
    #[test]
    fn the_lines_stop_at_the_disconnect_and_follow_now_before_it() {
        let t0 = Instant::now() + Duration::from_secs(100);
        let mut model = Model::new();
        model.apply(pvt_event(t0 - Duration::from_secs(2)));
        let live = plot_lines(&model.history, model.view_time(t0));
        assert_eq!(live.satellites.points, [[-2.0, 0.0]]);
        let running = plot_lines(
            &model.history,
            model.view_time(t0 + Duration::from_secs(10)),
        );
        assert_eq!(running.satellites.points, [[-12.0, 0.0]]);
        model.mark_ended(t0);
        let soon = plot_lines(&model.history, model.view_time(t0 + Duration::from_secs(1)));
        let later = plot_lines(
            &model.history,
            model.view_time(t0 + Duration::from_secs(10)),
        );
        assert_eq!(soon, later);
        assert_eq!(later.satellites.points, [[-2.0, 0.0]]);
    }

    #[test]
    fn the_value_text_has_no_extra_space_without_a_name() {
        assert_eq!(line_value_text("", "1.0 m"), "1.0 m");
        assert_eq!(line_value_text("horizontal", "1.0 m"), "horizontal 1.0 m");
    }

    #[test]
    fn a_plot_is_grey_only_when_its_newest_sample_is_older_than_3_s() {
        let base = Instant::now();
        let at = |s: u64| base + Duration::from_secs(s);
        assert!(!plot_is_grey(None, at(100)), "no sample: not grey");
        assert!(!plot_is_grey(Some(at(0)), at(3)), "exactly 3 s is fresh");
        assert!(plot_is_grey(Some(at(0)), at(4)));
        assert!(!plot_is_grey(Some(at(2)), at(4)));
    }

    #[test]
    fn a_sample_without_a_value_is_left_out_and_the_newest_is_the_last_value() {
        let base = Instant::now();
        let samples = [
            (base, Some(1.0)),
            (base + Duration::from_secs(1), None),
            (base + Duration::from_secs(2), Some(3.0)),
            (base + Duration::from_secs(3), None),
        ];
        let data = line_data(samples.into_iter(), base + Duration::from_secs(3));
        assert_eq!(data.points, [[-3.0, 1.0], [-1.0, 3.0]]);
        assert_eq!(data.newest, Some((base + Duration::from_secs(2), 3.0)));
    }

    #[test]
    fn a_line_is_cut_at_each_mark() {
        let points = [[-10.0, 1.0], [-8.0, 2.0], [-6.0, 3.0], [-4.0, 4.0]];
        assert_eq!(
            cut_at(&points, &[-8.0, -5.0]),
            [
                vec![[-10.0, 1.0], [-8.0, 2.0]],
                vec![[-6.0, 3.0]],
                vec![[-4.0, 4.0]]
            ]
        );
    }

    #[test]
    fn a_line_without_a_mark_is_one_piece() {
        let points = [[-10.0, 1.0], [-8.0, 2.0]];
        assert_eq!(cut_at(&points, &[]), [points.to_vec()]);
        assert_eq!(cut_at(&[], &[]), [Vec::<[f64; 2]>::new()]);
        assert_eq!(cut_at(&points, &[-1.0]), [points.to_vec()]);
    }

    // Strip 0 to 500, boxes of 60. By hand: 495 moves to 440; 160 is row 0 (box 160 to
    // 220); 140 meets it, row 1; 120 meets both, row 2; 100 (box 100 to 160) is closer
    // than 6 to 160 and meets the other two: no row.
    #[test]
    fn close_labels_take_rows_and_the_newest_comes_first() {
        let labels = [100.0, 120.0, 140.0, 160.0, 495.0].map(|x| (x, 60.0));
        let place = |row, left| Some(LabelPlace { row, left });
        assert_eq!(
            label_places(0.0, 500.0, &labels),
            [
                None,
                place(2, 120.0),
                place(1, 140.0),
                place(0, 160.0),
                place(0, 440.0)
            ]
        );
    }

    // 300 sets of 1 to 8 lines from a fixed list of steps.
    #[test]
    fn placed_labels_never_touch_and_stay_in_the_strip() {
        const STEPS: [u16; 11] = [3, 71, 12, 0, 58, 29, 133, 7, 44, 1, 90];
        let (left, right, mut next) = (20.0_f32, 420.0_f32, 0);
        let mut step = || {
            next += 1;
            f32::from(STEPS[next % STEPS.len()])
        };
        for set in 0..300 {
            let mut x = left + step();
            let labels: Vec<(f32, f32)> = (0..=set % 8)
                .map(|_| {
                    x = (x + step()).min(right);
                    (x, 40.0 + step() / 4.0)
                })
                .collect();
            let places = label_places(left, right, &labels);
            assert_eq!(places.last().and_then(|p| p.map(|p| p.row)), Some(0));
            let boxes: Vec<(usize, f32, f32)> = places
                .iter()
                .zip(&labels)
                .filter_map(|(p, (_, w))| p.map(|p| (p.row, p.left, p.left + w)))
                .collect();
            for (i, &(row, a, b)) in boxes.iter().enumerate() {
                assert!(
                    row < 3 && a >= left && b <= right + 0.001,
                    "{set}: {labels:?}"
                );
                for &(other, c, d) in &boxes[i + 1..] {
                    let apart = b + LABEL_GAP <= c || d + LABEL_GAP <= a;
                    assert!(row != other || apart, "{set}: {labels:?}");
                }
            }
        }
    }

    #[test]
    fn the_newest_value_text_has_its_decimals_and_unit() {
        let base = Instant::now();
        let data = line_data([(base, Some(42.0))].into_iter(), base);
        assert_eq!(
            newest_text(&data, 1, "dB-Hz").as_deref(),
            Some("42.0 dB-Hz")
        );
        assert_eq!(newest_text(&data, 0, "").as_deref(), Some("42"));
        assert_eq!(newest_text(&LineData::default(), 1, "m"), None);
    }

    // A line between 0.90 and 1.10 keeps at least three values beside it, 0 among them.
    #[test]
    fn a_plot_over_time_has_values_that_can_be_read() {
        let points = (0..60)
            .map(|k| [-60.0 + f64::from(k), 1.0 + 0.1 * f64::from(k % 3 - 1)])
            .collect();
        let data = LineData {
            points,
            newest: None,
            last_at: None,
        };
        let spec = PlotSpec {
            id: "readable",
            title: "Value",
            decimals: 2,
            unit: "m",
            empty_text: "none",
            marks: &[],
            recorded: false,
            window: HISTORY_WINDOW,
            axis_width: None,
        };
        let ctx = egui::Context::default();
        let mut found = Vec::new();
        for _ in 0..3 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let lines = [("", &data, egui::Color32::RED)];
                time_plot(ui, &spec, &lines, Instant::now());
            });
            output.textures_delta.clear();
            found = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                    _ => None,
                })
                .collect();
        }
        for label in ["0.0", "0.5", "1.0"] {
            assert!(found.iter().any(|text| text == label), "{label}: {found:?}");
        }
    }

    /// NAV-PVT with a fix and NAV-HPPOSLLH of one epoch (UBX-22008968 R01, 3.15.13 and
    /// 3.15.7); latitude and longitude in units of 1e-7 degrees.
    fn position_events(itow: u32, lat: i32, lon: i32, at: Instant) -> [Event; 2] {
        let mut pvt = [0u8; 92];
        pvt[..4].copy_from_slice(&itow.to_le_bytes());
        pvt[20] = 3;
        pvt[21] = 1;
        let mut hp = [0u8; 36];
        hp[4..8].copy_from_slice(&itow.to_le_bytes());
        hp[8..12].copy_from_slice(&lon.to_le_bytes());
        hp[12..16].copy_from_slice(&lat.to_le_bytes());
        [(0x07, &pvt[..]), (0x14, &hp[..])].map(|(id, payload)| {
            let frame = Frame::new(0x01, id, payload.to_vec()).unwrap();
            Event::Message(Decoded::from_frame(&frame), at)
        })
    }

    /// The labels beside and below the scatter in a window of `size`, for positions up to
    /// `step` units of 1e-7 degrees apart: the values along east and along north.
    fn scatter_labels(size: egui::Vec2, step: i32) -> [Vec<(f64, egui::Rect)>; 2] {
        let now = Instant::now();
        let mut model = Model::new();
        for k in 0..5 {
            let lat = 470_000_000 + step * (k % 3);
            let lon = 80_000_000 + step * k / 4;
            for event in position_events(k as u32 * 1000, lat, lon, now) {
                model.apply(event);
            }
        }
        let ctx = egui::Context::default();
        let mut reference = Reference::WindowMean;
        let mut texts = Vec::new();
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                show(ui, &model.history, &mut reference, now, now, false);
            });
            output.textures_delta.clear();
            texts = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => Some((
                        text.galley.text().to_owned(),
                        text.galley.rect.translate(text.pos.to_vec2()),
                        text.galley.job.sections[0].format.color,
                    )),
                    _ => None,
                })
                .collect();
        }
        let rect_of = |wanted: &str| {
            let found = texts.iter().find(|(text, ..)| text == wanted);
            let (_, rect, colour) = found.expect("an axis name");
            (*rect, *colour)
        };
        let ((east, _), (north, _)) = (rect_of("east (m)"), rect_of("north (m)"));
        // A label in full strength has the text colour of the theme.
        let full = ctx.global_style().visuals.text_color();
        let numbers = texts.iter().filter_map(|(text, rect, colour)| {
            let value = text.parse::<f64>().ok().filter(|_| *colour == full)?;
            Some((value, *rect))
        });
        // The row of values just above the name of the east axis is the lowest one of
        // the plot; the column beside the plot lies above it.
        let above = numbers
            .clone()
            .filter(|(_, rect)| rect.center().y < east.top());
        let row = above
            .clone()
            .fold(0.0_f32, |low, (_, rect)| low.max(rect.center().y));
        let along_east = above
            .clone()
            .filter(|(_, rect)| (rect.center().y - row).abs() < 2.0 && rect.left() > north.left());
        let along_north = above.filter(|(_, rect)| {
            let x = rect.center().x;
            x > north.left() && x < north.left() + 90.0 && rect.center().y < row - 2.0
        });
        [along_east.collect(), along_north.collect()]
    }

    #[test]
    fn the_scatter_has_values_along_both_axes_in_one_step() {
        // From about 1 cm to about 1 km between positions.
        for step in [1, 50, 150, 700, 100_000] {
            for size in [egui::vec2(1280.0, 800.0), egui::vec2(800.0, 500.0)] {
                let (mut steps, mut all) = (Vec::new(), Vec::new());
                for found in scatter_labels(size, step) {
                    let mut values: Vec<f64> = found.iter().map(|(v, _)| *v).collect();
                    values.sort_by(f64::total_cmp);
                    values.dedup();
                    assert!(values.len() >= 3, "{size} {step}: {values:?}");
                    steps.push(values[1] - values[0]);
                    all.extend(found);
                }
                for (i, (_, a)) in all.iter().enumerate() {
                    for (_, b) in &all[i + 1..] {
                        assert!(!a.intersects(*b), "{size} {step}: {all:?}");
                    }
                }
                let apart = (steps[0] - steps[1]).abs();
                assert!(apart < 1e-6 * steps[0], "{size} {step}: {steps:?}");
            }
        }
    }
}
