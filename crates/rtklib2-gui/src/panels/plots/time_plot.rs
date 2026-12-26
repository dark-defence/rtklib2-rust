//! One plot over the shared time axis: its marks of time, the zoom by the wheel, the line
//! of the cursor and what the user did with it.

use std::cell::Cell;
use std::ops::RangeInclusive;
use std::rc::Rc;

use eframe::egui;
use egui_plot::{AxisHints, GridInput, GridMark, Plot, PlotBounds, PlotUi, VLine};

use super::{
    Axis, GRID_SPACING_POINTS, LABEL_WIDTH_POINTS, SAME_RANGE, TITLE_HEIGHT, Y_AXIS_WIDTH,
    over_an_edge, step_for, time_label, time_marks, time_title, value_axis, zoom_with_wheel,
};

/// The key of the areas of the plots that were drawn, for the tests.
#[cfg(test)]
pub(super) const PLOT_AREAS: &str = "time_plot_areas";

/// What a plot shows.
pub(super) struct Spec<'a> {
    /// The name of the plot, for its state.
    pub(super) id: (&'static str, usize),
    /// The label of the value axis.
    pub(super) label: &'a str,
    pub(super) height: f32,
    /// The lowest plot has the title of the time axis.
    pub(super) lowest: bool,
    pub(super) axis: Axis,
    pub(super) range: [f64; 2],
    /// The values that the value axis shows; `None` leaves them to the plot.
    pub(super) y: Option<[f64; 2]>,
    /// The value axis has whole numbers only.
    pub(super) whole: bool,
    /// The time of the cursor on the axis.
    pub(super) cursor: Option<f64>,
}

/// What a plot was after its frame.
pub(super) struct Shown {
    /// The area of the values.
    pub(super) frame: egui::Rect,
    /// The height of the plot with its labels.
    #[cfg(test)]
    pub(super) height: f32,
    /// The values that the value axis showed, after the input.
    #[cfg(test)]
    pub(super) y_seen: [f64; 2],
    /// The range of time that the user asks for: `Some(None)` for all.
    pub(super) range: Option<Option<[f64; 2]>>,
    /// The time of the axis under the pointer.
    pub(super) pointer: Option<f64>,
    /// The user clicked into the plot.
    pub(super) clicked: bool,
}

pub(super) fn show<'a>(
    ui: &mut egui::Ui,
    spec: &Spec<'_>,
    draw: impl FnOnce(&mut PlotUi<'a>) + 'a,
) -> Shown {
    let Spec {
        axis,
        range,
        lowest,
        y,
        cursor,
        ..
    } = *spec;
    let title = if lowest { TITLE_HEIGHT } else { 0.0 };
    // The time of one spacing of the grid, known from the call of the spacer on.
    let spacing = Rc::new(Cell::new(0.0));
    let seen = Rc::clone(&spacing);
    let mut plot = Plot::new(spec.id)
        .height(spec.height + title)
        .allow_zoom([true, false])
        .allow_drag([true, false])
        .allow_axis_zoom_drag([true, false])
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .show_x(false)
        .show_y(false)
        .label_formatter(|_| None)
        .x_grid_spacer(move |input: GridInput| {
            seen.set(input.base_step_size);
            let least = input.base_step_size * LABEL_WIDTH_POINTS / GRID_SPACING_POINTS;
            time_marks(input.bounds, step_for(least))
        })
        .x_axis_formatter(move |mark: GridMark, shown: &RangeInclusive<f64>| {
            let label = time_label(mark.value, mark.step_size, axis.days);
            let point = spacing.get() / GRID_SPACING_POINTS;
            let left = (mark.value - shown.start()) / point;
            let right = (shown.end() - mark.value) / point;
            if over_an_edge(label.len(), left, right) {
                String::new()
            } else {
                label
            }
        });
    let values = AxisHints::new_y()
        .label(spec.label)
        .min_thickness(Y_AXIS_WIDTH);
    plot = value_axis(plot, values, spec.whole);
    if lowest {
        plot = plot.x_axis_label(time_title(axis));
    }
    // A place of its own in the tree of ids: else the id of the plot changes when the
    // text of the cursor appears below the plots, and the first drag is lost.
    let own = egui::UiBuilder::new().scope_id(egui::Id::unique(spec.id));
    let scope = ui.scope_builder(own, |ui| {
        plot.show(ui, move |plot_ui| {
            match y {
                Some(y) => plot_ui
                    .set_plot_bounds(PlotBounds::from_min_max([range[0], y[0]], [range[1], y[1]])),
                None => plot_ui.set_plot_bounds_x(range[0]..=range[1]),
            }
            zoom_with_wheel(plot_ui);
            let pointer = plot_ui
                .pointer_coordinate()
                .filter(|_| plot_ui.response().contains_pointer())
                .map(|at| at.x);
            draw(plot_ui);
            if let Some(at) = cursor {
                let color = plot_ui
                    .ctx()
                    .style_of(plot_ui.ctx().theme())
                    .visuals
                    .weak_text_color();
                plot_ui.vline(VLine::new("", at).color(color).width(1.0));
            }
            pointer
        })
    });
    let response = scope.inner;
    let bounds = response.transform.bounds();
    let seen = [bounds.min()[0], bounds.max()[0]];
    let tolerance = SAME_RANGE * (range[1] - range[0]);
    let changed = (seen[0] - range[0]).abs() > tolerance || (seen[1] - range[1]).abs() > tolerance;
    let asked = if response.response.double_clicked() {
        Some(None)
    } else {
        changed.then_some(Some(seen))
    };
    // The tests read where the plots of the last frames are.
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        let id = egui::Id::unique(PLOT_AREAS);
        let areas = data.get_temp_mut_or_default::<Vec<egui::Rect>>(id);
        areas.push(*response.transform.frame());
    });
    Shown {
        frame: *response.transform.frame(),
        #[cfg(test)]
        height: response.response.rect.height(),
        #[cfg(test)]
        y_seen: [bounds.min()[1], bounds.max()[1]],
        range: asked,
        pointer: response.inner,
        clicked: response.response.clicked(),
    }
}
