//! The left panel: the connection, the recording and the two switches of the message
//! outputs. It scrolls, so that a low window reaches all of it.

use eframe::egui;

use crate::app::{DeviceOptions, OUTPUTS_STAY_TEXT};
use crate::panels::connection::{Action, ConnectionPanel, ConnectionView, FIELD_WIDTH};

/// The parts of the program that the left panel shows or changes.
pub(crate) struct LeftPanel<'a> {
    /// Port, baud rate and recording file.
    pub(crate) connection: &'a mut ConnectionPanel,
    /// The state of the connection.
    pub(crate) view: &'a ConnectionView,
    /// The two switches of the message outputs.
    pub(crate) options: &'a mut DeviceOptions,
}

/// Draws the panel and returns what the user asked for.
pub(crate) fn show(ui: &mut egui::Ui, input: LeftPanel<'_>) -> Option<Action> {
    let LeftPanel {
        connection,
        view,
        options,
    } = input;
    egui::ScrollArea::vertical()
        .auto_shrink([true, false])
        .show(ui, |ui| {
            // Long texts wrap, so that they do not make the panel wider than the fields.
            ui.set_max_width(FIELD_WIDTH);
            let action = connection.show(ui, view);
            ui.separator();
            ui.add_enabled(
                !view.connected,
                egui::Checkbox::new(&mut options.gui_messages, "Turn on the GUI messages in RAM"),
            )
            .on_hover_text(format!("Used when the port opens. {OUTPUTS_STAY_TEXT}"));
            ui.checkbox(
                &mut options.raw_measurements,
                "Turn on raw measurements in RAM",
            )
            .on_hover_text(format!("Used when a recording starts. {OUTPUTS_STAY_TEXT}"));
            action
        })
        .inner
}
