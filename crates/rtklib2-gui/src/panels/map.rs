//! The view Map: a globe that the user turns and zooms, with the built-in world map far
//! out and a grid in metres near the ground. It sends no request to a network. Each layer
//! is drawn by a function of its own, from the space behind the globe to the texts.

use eframe::egui;
use rtklib2_core::coord::geodetic_to_ecef;

use crate::map::projection::{Camera, FREE_TURN_WIDTH_M, Projection};

/// The first target of the camera, latitude and longitude in degrees (start values,
/// `untested`).
const FIRST_TARGET_DEG: (f64, f64) = (20.0, 10.0);

/// The points of wheel travel that double or halve the width of the view (start value,
/// `untested`).
const WHEEL_DOUBLING_POINTS: f64 = 240.0;

/// The factor of the buttons for the width of the view.
const BUTTON_FACTOR: f64 = 2.0;

/// The colours of the map in one theme (start values, `untested`).
#[derive(Clone, Copy)]
struct Palette {
    space: egui::Color32,
}

impl Palette {
    fn of(dark: bool) -> Palette {
        let rgb = egui::Color32::from_rgb;
        if dark {
            Palette {
                space: rgb(11, 13, 16),
            }
        } else {
            Palette {
                space: rgb(238, 241, 244),
            }
        }
    }
}

/// The state of the view. It stays when the user changes the view and when a connection
/// starts or ends.
#[derive(Default)]
pub(crate) struct MapView {
    /// The camera; `None` until the first frame, which knows the size of the view.
    pub(crate) camera: Option<Camera>,
    /// The ground point under the pointer at the press, while it is dragged.
    grab: Option<[f64; 3]>,
}

/// What the buttons ask for.
#[derive(Default)]
struct Buttons {
    whole_earth: bool,
    closer: bool,
    farther: bool,
}

fn buttons(ui: &mut egui::Ui) -> Buttons {
    ui.horizontal(|ui| Buttons {
        whole_earth: ui.button("Whole Earth").clicked(),
        closer: ui.button("+").on_hover_text("Zoom in").clicked(),
        farther: ui.button("-").on_hover_text("Zoom out").clicked(),
    })
    .inner
}

impl MapView {
    /// Draws the view in the rest of `ui` and does what the user asks for.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui) {
        let buttons = buttons(ui);
        let size = ui.available_size();
        if size.x < 1.0 || size.y < 1.0 {
            return;
        }
        let (response, painter) = ui.allocate_painter(size, egui::Sense::click_and_drag());
        let rect = response.rect;
        let mut camera = self.camera.unwrap_or_else(|| {
            let (lat, lon) = FIRST_TARGET_DEG;
            Camera::whole_earth(lat.to_radians(), lon.to_radians(), rect.size())
        });
        if buttons.whole_earth {
            camera = Camera::whole_earth(camera.lat, camera.lon, rect.size());
        }
        if buttons.closer {
            camera.zoom(1.0 / BUTTON_FACTOR, rect.center(), rect);
        }
        if buttons.farther {
            camera.zoom(BUTTON_FACTOR, rect.center(), rect);
        }
        self.drag(ui, &response, &mut camera);
        wheel(ui, &response, &mut camera);
        self.camera = Some(camera);
        let projection = Projection::new(camera, rect);
        let palette = Palette::of(ui.visuals().dark_mode);
        space(&painter, &projection, palette);
    }

    /// Turns the globe while the pointer drags it: the ground point of the press stays
    /// under the pointer. A press beside the globe, or a very wide view, turns by angle.
    fn drag(&mut self, ui: &egui::Ui, response: &egui::Response, camera: &mut Camera) {
        let rect = response.rect;
        if response.drag_started_by(egui::PointerButton::Primary) {
            let press = ui.input(|i| i.pointer.press_origin());
            self.grab = press
                .filter(|_| camera.width_m <= FREE_TURN_WIDTH_M)
                .and_then(|pos| Projection::new(*camera, rect).ground_at(pos))
                .map(|place| geodetic_to_ecef(&place).into_array());
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            match (self.grab, response.interact_pointer_pos()) {
                (Some(grab), Some(pos)) => camera.keep_under(grab, pos, rect),
                _ => camera.turn_by(response.drag_delta(), rect),
            }
        }
        if response.drag_stopped() {
            self.grab = None;
        }
    }
}

/// Zooms at the pointer by the wheel or a pinch, when the pointer is over the view.
fn wheel(ui: &egui::Ui, response: &egui::Response, camera: &mut Camera) {
    let Some(pos) = response.hover_pos() else {
        return;
    };
    let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
    let factor = 2f64.powf(-f64::from(scroll) / WHEEL_DOUBLING_POINTS) / f64::from(pinch);
    if factor != 1.0 {
        camera.zoom(factor, pos, response.rect);
    }
}

/// The space behind the globe.
fn space(painter: &egui::Painter, projection: &Projection, palette: Palette) {
    painter.rect_filled(projection.rect(), 0.0, palette.space);
}
