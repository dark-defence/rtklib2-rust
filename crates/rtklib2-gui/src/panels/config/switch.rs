//! A switch: on or off, with the role of a switch for a screen reader.

use eframe::egui;

/// The size of the track, points.
const SIZE: egui::Vec2 = egui::vec2(32.0, 18.0);

/// The distance of the knob from the edge of the track, points.
const KNOB_MARGIN: f32 = 3.0;

/// The distance of the focus ring from the track, points.
const RING: f32 = 2.0;

/// The switch of `on`. A click and, with the focus, Space turn it.
pub(super) struct Switch<'a> {
    pub(super) on: &'a mut bool,
}

impl egui::Widget for Switch<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let (rect, mut response) = ui.allocate_exact_size(SIZE, egui::Sense::click());
        if response.clicked() {
            *self.on = !*self.on;
            response.mark_changed();
        }
        let enabled = ui.is_enabled();
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::accesskit::Role::Switch, enabled, *self.on, "")
        });
        if ui.is_rect_visible(rect) {
            let visuals = ui.visuals();
            let radius = rect.height() / 2.0;
            let track = if *self.on {
                visuals.hyperlink_color
            } else {
                visuals.widgets.noninteractive.fg_stroke.color
            };
            let painter = ui.painter();
            painter.rect_filled(rect, radius, track);
            let x = if *self.on {
                rect.right() - radius
            } else {
                rect.left() + radius
            };
            painter.circle_filled(
                egui::pos2(x, rect.center().y),
                radius - KNOB_MARGIN,
                visuals.extreme_bg_color,
            );
            if response.has_focus() {
                painter.rect_stroke(
                    rect.expand(RING),
                    radius + RING,
                    visuals.selection.stroke,
                    egui::StrokeKind::Outside,
                );
            }
        }
        response
    }
}
