//! The time bar under the views Map and Plots: the steps, the slider with its strip of
//! solution types, the button **Live** and the time of the moment. It moves the
//! [`TimeCursor`] of the program over the times of the layers that the caller gives.

use std::time::{Duration, Instant};

use eframe::egui;
use rtklib2_core::time::Time;

use crate::cursor::{self, Epochs, TimeCursor};
use crate::panels::kind_color;
use crate::series::{Series, rank};
use crate::time_scale::TimeScale;
use crate::track::{Gaps, SolutionKind, Track, TrackPoint};

#[cfg(test)]
mod tests;

/// The height of the bar and of the slider with its strip, in points.
const BAR_HEIGHT: f32 = 36.0;
const SLIDER_HEIGHT: f32 = 26.0;

/// The radius of the knob, the thickness of the rail and of the strip, and the places of
/// the middle of the rail and of the top of the strip below the top of the slider.
const KNOB_RADIUS: f32 = 7.0;
const RAIL_HEIGHT: f32 = 6.0;
const RAIL_MIDDLE: f32 = 9.0;
const STRIP_TOP: f32 = 19.0;
const STRIP_HEIGHT: f32 = 4.0;

/// The room above and below the strip where the pointer names it, in points.
const STRIP_REACH: f32 = 3.0;

/// The widest time of the bar, which holds its width while the time changes.
const WIDEST_TIME: &str = "0000-00-00 00:00:00.0 GPST";
const WIDEST_TIME_OF_DAY: &str = "00:00:00.0 GPST";

/// The longest time for which a strip of a track that grows stays, though the track or
/// the scale changed. The value is not tested with users.
const LIVE_STRIP_AGE: Duration = Duration::from_secs(1);

/// The scale of the slider for `layers`; `None` when they hold fewer than two moments.
pub(crate) fn range(layers: &[&dyn Epochs]) -> Option<TimeScale> {
    let spans: Vec<[Time; 2]> = layers.iter().filter_map(|layer| layer.span()).collect();
    TimeScale::new(&spans)
}

/// The whole text of a time, to 0.1 s.
pub(crate) fn full_text(time: Time) -> String {
    format!("{} GPST", time.format(1).replace('/', "-"))
}

/// Whether the layers lie on more than one day.
pub(crate) fn days(scale: &TimeScale) -> bool {
    let date = |time: Time| {
        let [year, month, day, ..] = time.to_calendar().into_array();
        [year, month, day]
    };
    match scale.pieces() {
        [first, .., last] => date(first.span[0]) != date(last.span[1]),
        [only] => date(only.span[0]) != date(only.span[1]),
        [] => false,
    }
}

/// The time of a moment, with its date when `days`, without the name of the time system.
pub(crate) fn short_text(time: Time, days: bool) -> String {
    let text = time.format(1).replace('/', "-");
    match text.split_once(' ') {
        Some((_, of_day)) if !days => of_day.to_owned(),
        _ => text,
    }
}

/// What the strip shows: the kinds of one shown file, or of a track of a receiver.
#[derive(Clone, Copy)]
pub(crate) enum StripSource<'a> {
    File {
        number: u64,
        name: &'a str,
        series: &'a Series,
    },
    Track {
        name: &'a str,
        track: &'a Track,
        /// The track grows while a receiver is connected.
        live: bool,
    },
}

/// What a strip was made for.
#[derive(Clone, PartialEq)]
struct Key {
    of: (bool, u64),
    columns: usize,
    revision: u64,
    pieces: Vec<[Time; 2]>,
}

/// The strip of the last frame.
struct Strip {
    key: Key,
    at: Instant,
    /// The worst kind of each pixel column.
    columns: Vec<Option<SolutionKind>>,
}

/// What one frame of the bar is drawn from.
pub(crate) struct Bar<'a, 'l> {
    /// The layers of the moments, the first one on top.
    pub(crate) layers: &'l [&'a dyn Epochs],
    pub(crate) scale: TimeScale,
    pub(crate) strip: Option<StripSource<'a>>,
    /// A connected receiver has a shown track: the button **Live** is there.
    pub(crate) live: bool,
    pub(crate) now: Instant,
}

/// The state of the bar.
#[derive(Default)]
pub(crate) struct TimeBar {
    strip: Option<Strip>,
    /// How often a strip was made.
    #[cfg(test)]
    pub(crate) made: usize,
    /// The slider of the last frame that drew one.
    #[cfg(test)]
    pub(crate) slider: Option<egui::Response>,
}

impl TimeBar {
    /// Draws the bar in its own panel at the bottom and moves `cursor`.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, cursor: &mut TimeCursor, bar: &Bar<'_, '_>) {
        egui::Panel::bottom("time_bar")
            .exact_size(BAR_HEIGHT)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| self.row(ui, cursor, bar));
            });
    }

    fn row(&mut self, ui: &mut egui::Ui, cursor: &mut TimeCursor, bar: &Bar<'_, '_>) {
        let end = bar.layers.iter().filter_map(|layer| Some(layer.span()?[1]));
        let Some(end) = end.max_by(|a, b| (*a - *b).total_cmp(&0.0)) else {
            return;
        };
        let at = cursor.at();
        let current = at.unwrap_or(end);
        let before = cursor::step(bar.layers, current, false);
        let after = at.and_then(|at| cursor::step(bar.layers, at, true));
        for (text, to, hover) in [("<", before, "Previous epoch"), (">", after, "Next epoch")] {
            let button = ui.add_enabled(to.is_some(), egui::Button::new(text));
            if button.on_hover_text(hover).clicked()
                && let Some(to) = to
            {
                cursor.keep(to);
            }
        }
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(layout, |ui| {
            let days = days(&bar.scale);
            // Read again: a step of this frame shows at once.
            let shown = cursor.at().unwrap_or(end);
            let widest = if days {
                WIDEST_TIME
            } else {
                WIDEST_TIME_OF_DAY
            };
            let font = egui::TextStyle::Body.resolve(ui.style());
            let color = ui.visuals().text_color();
            let width = ui
                .painter()
                .layout_no_wrap(widest.to_owned(), font, color)
                .size()
                .x;
            let size = egui::vec2(width, ui.spacing().interact_size.y);
            let text = format!("{} GPST", short_text(shown, days));
            ui.add_sized(size, egui::Label::new(text).selectable(false))
                .on_hover_text(full_text(shown));
            if bar.live {
                let live = egui::Button::new("Live").selected(cursor.at().is_none());
                if ui
                    .add(live)
                    .on_hover_text("Shows the newest data.")
                    .clicked()
                {
                    cursor.live();
                }
            }
            self.slider(ui, cursor, bar, end);
        });
    }

    fn slider(&mut self, ui: &mut egui::Ui, cursor: &mut TimeCursor, bar: &Bar<'_, '_>, end: Time) {
        let size = egui::vec2(ui.available_width().max(0.0), SLIDER_HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        #[cfg(test)]
        {
            self.slider = Some(response.clone());
        }
        let left = rect.left() + KNOB_RADIUS;
        let width = (rect.width() - 2.0 * KNOB_RADIUS).max(1.0);
        if (response.clicked() || response.dragged())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let place = f64::from((pos.x - left) / width).clamp(0.0, 1.0);
            if let Some(to) = cursor::snap(bar.layers, bar.scale.time(place)) {
                cursor.keep(to);
            }
        }
        if response.has_focus() {
            let filter = egui::EventFilter {
                horizontal_arrows: true,
                ..Default::default()
            };
            ui.memory_mut(|memory| memory.set_focus_lock_filter(response.id, filter));
            for (key, forward) in [(egui::Key::ArrowLeft, false), (egui::Key::ArrowRight, true)] {
                if ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, key)) {
                    let at = cursor.at().unwrap_or(end);
                    if let Some(to) = cursor::step(bar.layers, at, forward) {
                        cursor.keep(to);
                    }
                }
            }
        }
        let place = bar.scale.place(cursor.at().unwrap_or(end));
        response.widget_info(|| egui::WidgetInfo::slider(true, place, "Time"));

        let visuals = ui.visuals();
        let rail = egui::Rect::from_min_size(
            egui::pos2(left, rect.top() + RAIL_MIDDLE - RAIL_HEIGHT / 2.0),
            egui::vec2(width, RAIL_HEIGHT),
        );
        let painter = ui.painter();
        painter.rect_filled(rail, RAIL_HEIGHT / 2.0, visuals.widgets.inactive.bg_fill);
        let knob = egui::pos2(left + width * place as f32, rail.center().y);
        let style = visuals.widgets.style(&response);
        painter.circle_filled(knob, KNOB_RADIUS, visuals.text_color());
        if response.has_focus() || response.hovered() {
            painter.circle_stroke(knob, KNOB_RADIUS + 2.0, style.fg_stroke);
        }
        let strip = egui::Rect::from_min_size(
            egui::pos2(left, rect.top() + STRIP_TOP),
            egui::vec2(width, STRIP_HEIGHT),
        );
        if let Some(source) = bar.strip {
            self.paint_strip(ui, strip, source, bar);
        }
    }

    fn paint_strip(
        &mut self,
        ui: &egui::Ui,
        area: egui::Rect,
        source: StripSource<'_>,
        bar: &Bar<'_, '_>,
    ) {
        let columns = (area.width() as usize).max(1);
        let (of, revision, live, name) = match source {
            StripSource::File { number, name, .. } => ((false, number), 0, false, name),
            StripSource::Track { name, track, live } => {
                ((true, track.id()), track.revision(), live, name)
            }
        };
        let key = Key {
            of,
            columns,
            revision,
            pieces: bar.scale.pieces().iter().map(|piece| piece.span).collect(),
        };
        // A track that grows changes all the time: its strip is made once a second.
        let kept = self.strip.as_ref().filter(|strip| {
            let same_thing = strip.key.of == of && strip.key.columns == columns;
            let young = bar.now.saturating_duration_since(strip.at) < LIVE_STRIP_AGE;
            strip.key == key || live && same_thing && young
        });
        match kept {
            Some(strip) if strip.key != key => {
                let age = bar.now.saturating_duration_since(strip.at);
                ui.ctx().request_repaint_after(LIVE_STRIP_AGE - age);
            }
            Some(_) => {}
            None => {
                self.strip = Some(Strip {
                    columns: columns_of(source, &bar.scale, columns),
                    key,
                    at: bar.now,
                });
                #[cfg(test)]
                {
                    self.made += 1;
                }
            }
        }
        let Some(strip) = &self.strip else {
            return;
        };
        let dark = ui.visuals().dark_mode;
        let column_width = area.width() / strip.columns.len() as f32;
        let mut from = 0;
        for run in strip.columns.chunk_by(|a, b| a == b) {
            if let Some(kind) = run[0] {
                let left = area.left() + from as f32 * column_width;
                let size = egui::vec2(run.len() as f32 * column_width, area.height());
                let part = egui::Rect::from_min_size(egui::pos2(left, area.top()), size);
                ui.painter().rect_filled(part, 0.0, kind_color(kind, dark));
            }
            from += run.len();
        }
        let id = ui.scope_id().with("time_strip");
        let reach = area.expand2(egui::vec2(0.0, STRIP_REACH));
        ui.interact(reach, id, egui::Sense::hover())
            .on_hover_text(name);
    }
}

/// The worst kind of solution of each of `count` columns of the slider. A point covers
/// the columns up to the next one, unless a gap of its source lies between them.
fn columns_of(
    source: StripSource<'_>,
    scale: &TimeScale,
    count: usize,
) -> Vec<Option<SolutionKind>> {
    match source {
        StripSource::File { series, .. } => {
            let mut gaps = series.gaps.iter().copied().peekable();
            let points = series.times.iter().zip(&series.kinds).enumerate();
            let points = points.map(|(i, (&seconds, &kind))| {
                let joined = gaps.next_if_eq(&i).is_none();
                (series.midnight + seconds, kind, joined)
            });
            fill(points, scale, count)
        }
        StripSource::Track { track, .. } => {
            let mut gaps = Gaps::default();
            let points = track.points().filter_map(|point: &TrackPoint| {
                let joined = gaps.follows(point.time());
                Some((point.time()?, point.kind(), joined))
            });
            fill(points, scale, count)
        }
    }
}

fn fill(
    points: impl Iterator<Item = (Time, SolutionKind, bool)>,
    scale: &TimeScale,
    count: usize,
) -> Vec<Option<SolutionKind>> {
    let mut columns = vec![None; count];
    let worst = |slot: &mut Option<SolutionKind>, kind: SolutionKind| {
        if slot.is_none_or(|old| rank(kind) < rank(old)) {
            *slot = Some(kind);
        }
    };
    let mut before: Option<(usize, SolutionKind)> = None;
    for (time, kind, joined) in points {
        let at = ((scale.place(time) * count as f64) as usize).min(count - 1);
        if let Some((from, last)) = before.filter(|_| joined)
            && from < at
        {
            columns[from..at]
                .iter_mut()
                .for_each(|slot| worst(slot, last));
        }
        worst(&mut columns[at], kind);
        before = Some((at, kind));
    }
    columns
}
