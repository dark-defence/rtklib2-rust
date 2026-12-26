//! The view at program start: a card to look at files and a card to use a receiver.

use eframe::egui;

use crate::layers::OPEN_TEXT;
use crate::panels::connection::{Action, ConnectionPanel};

/// The width of the view from which the cards stand side by side (points).
const SIDE_BY_SIDE_WIDTH: f32 = 700.0;

/// The widest card (points).
const CARD_WIDTH_MAX: f32 = 440.0;

/// The width of the column of names in a card (points).
const NAME_WIDTH: f32 = 80.0;

/// The height of the cards side by side, to set them in the middle of a tall view
/// (points, start value, `untested`).
const CARD_HEIGHT: f32 = 350.0;

/// The room inside a card and inside the drop zone (points).
const CARD_MARGIN: i8 = 16;
const ZONE_PADDING: f32 = 24.0;

/// The dashes of the drop zone: length, gap and width (points).
const DASH_LENGTH: f32 = 6.0;
const DASH_GAP: f32 = 4.0;
const DASH_WIDTH: f32 = 1.0;

const FILES_HEADING: &str = "Look at files";
const DROP_HINT: &str = "Drop files here";
const FILE_KINDS: [(&str, &str); 3] = [
    (".pos", "Solution of rtklib2 or RTKLIB: map and plots"),
    (".kml .kmz", "Places, routes and areas: map"),
    (
        ".ubx",
        "Recording of a u-blox receiver: map, plots, all views, RINEX",
    ),
];
const FILES_FOOT: &str = "Several files open side by side. The program changes no file that \
                           you open.";

const RECEIVER_HEADING: &str = "Use a receiver";
const RECEIVER_HINT: &str = "u-blox receiver on USB or serial";
const AFTER_CONNECT: &str = "After the connection:";
const VIEWS: [(&str, &str); 3] = [
    ("Map", "track of the receiver and of rtklib2, live"),
    ("Fix and sky", "position, satellites, accuracy"),
    ("Record", "keep all data for later"),
];
const RECEIVER_FOOT: &str = "The program switches messages on in RAM only. The receiver \
                             forgets this at power off.";

/// What the user asked for on the cards.
#[derive(Default)]
pub(crate) struct Asked {
    /// The button that opens the dialog of the system.
    pub(crate) open: bool,
    pub(crate) connection: Option<Action>,
}

/// Draws the two cards; `asking`: the dialog of the system is open.
pub(crate) fn show(ui: &mut egui::Ui, connection: &mut ConnectionPanel, asking: bool) -> Asked {
    let mut asked = Asked::default();
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            if ui.available_width() >= SIDE_BY_SIDE_WIDTH {
                ui.add_space(((ui.available_height() - CARD_HEIGHT) / 2.0).max(0.0));
                ui.columns(2, |columns| {
                    card(&mut columns[0], |ui| asked.open = files_card(ui, asking));
                    card(&mut columns[1], |ui| {
                        asked.connection = receiver_card(ui, connection);
                    });
                });
            } else {
                card(ui, |ui| asked.open = files_card(ui, asking));
                card(ui, |ui| asked.connection = receiver_card(ui, connection));
            }
        });
    asked
}

/// A framed card, at most [`CARD_WIDTH_MAX`] wide, in the middle of its place.
fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width().min(CARD_WIDTH_MAX);
    ui.vertical_centered(|ui| {
        ui.set_max_width(width);
        egui::Frame::group(ui.style())
            .inner_margin(egui::Margin::same(CARD_MARGIN))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), add);
            });
    });
}

/// A button that stands out: the main action of its card.
fn main_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let fill = ui.visuals().selection.bg_fill;
    ui.add(egui::Button::new(text).fill(fill))
}

/// Lines of a name and what it gives.
fn table(ui: &mut egui::Ui, rows: &[(&str, &str)]) {
    for (name, text) in rows {
        ui.horizontal_top(|ui| {
            let size = egui::vec2(NAME_WIDTH, ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.set_width(NAME_WIDTH);
                ui.strong(*name);
            });
            ui.add(egui::Label::new(egui::RichText::new(*text).weak()).wrap());
        });
    }
}

/// The card "Look at files"; true: the button was pressed.
fn files_card(ui: &mut egui::Ui, asking: bool) -> bool {
    ui.heading(FILES_HEADING);
    let mut pressed = false;
    let zone = egui::Frame::NONE
        .inner_margin(egui::Margin::same(ZONE_PADDING as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.weak(DROP_HINT);
                ui.add_enabled_ui(!asking, |ui| {
                    pressed = main_button(ui, OPEN_TEXT).clicked();
                });
            });
        });
    let rect = zone.response.rect;
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
        rect.left_top(),
    ];
    let stroke = egui::Stroke::new(DASH_WIDTH, ui.visuals().weak_text_color());
    ui.painter().extend(egui::Shape::dashed_line(
        &corners,
        stroke,
        DASH_LENGTH,
        DASH_GAP,
    ));
    table(ui, &FILE_KINDS);
    ui.add_space(ZONE_PADDING);
    ui.small(FILES_FOOT);
    pressed
}

/// The card "Use a receiver": the port list and the button of the left panel.
fn receiver_card(ui: &mut egui::Ui, connection: &mut ConnectionPanel) -> Option<Action> {
    ui.heading(RECEIVER_HEADING);
    ui.weak(RECEIVER_HINT);
    let mut action = None;
    ui.push_id("start_card", |ui| {
        connection.port_list(ui, ui.available_width());
        ui.horizontal(|ui| {
            if main_button(ui, "Connect").clicked() {
                action = Some(connection.connect_action());
            }
            if ui.button("Refresh").clicked() {
                connection.refresh();
            }
        });
    });
    ui.separator();
    ui.weak(AFTER_CONNECT);
    table(ui, &VIEWS);
    ui.add_space(ZONE_PADDING);
    ui.small(RECEIVER_FOOT);
    action
}
