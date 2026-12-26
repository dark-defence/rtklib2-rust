//! The window of the known point: its three fields, the two ways to take a place from
//! elsewhere and what the user is told about it. The panel holds the point for the whole
//! program, in memory only. It has no `Debug`, so the fields go into no text.

use eframe::egui;

use crate::known_point::{FIELD_NAMES, KnownPoint, Source, read, texts, wrong};
use crate::open::Files;
use crate::panels::config::error_color;
use crate::series::origin::TypedPlace;

/// The button that opens the window.
pub(crate) const BUTTON: &str = "Known point...";

const TITLE: &str = "Known point";
const HEIGHT_TEXT: &str = "Height above the ellipsoid. No height: no Up.";
const CHECK_TEXT: &str = "The program does not check the point and does not change \
                          reference frames. Point and tracks must have the same frame and \
                          the same antenna point, or every distance is off by that much.";
const PICK_BUTTON: &str = "Pick on the map";
const BASE_BUTTON: &str = "Base station of a file...";
const NO_BASE_HOVER: &str = "No open file names a base station.";
const SKY_HOVER: &str = "Not while the satellites are drawn.";

/// The width of the window and of the column of the fields (points).
const WIDTH: f32 = 330.0;
const FIELD_WIDTH: f32 = 180.0;

/// Where the window stands at first, from the top left corner of the program (points,
/// start value, `untested`).
const PLACE: egui::Vec2 = egui::vec2(262.0, 80.0);

/// The room around the window that its height leaves free (points).
const ROOM: f32 = 60.0;

/// What the user did with the point, so that the views use it or no longer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Used,
    /// A new point, and the window stays open.
    Set,
    Removed,
}

/// The known point of the program and its window.
#[derive(Default)]
pub(crate) struct KnownPanel {
    point: Option<KnownPoint>,
    /// Another number for each new point.
    revision: u64,
    open: bool,
    /// What the fields hold.
    texts: [String; 3],
    /// The texts that show the point, as the program wrote them.
    filled: [String; 3],
    /// The next click on the map picks the point.
    picking: bool,
}

impl KnownPanel {
    pub(crate) fn point(&self) -> Option<&KnownPoint> {
        self.point.as_ref()
    }

    pub(crate) fn place(&self) -> Option<TypedPlace> {
        self.point.as_ref().map(|point| point.place)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// What the views show of the panel: the number of the point, whether the window
    /// is open and whether a pick waits.
    pub(crate) fn state(&self) -> (u64, bool, bool) {
        (self.revision, self.open, self.picking)
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn picking(&self) -> bool {
        self.picking
    }

    /// Opens the window with the fields of the point; an open one stays as it is. A
    /// pick that waits ends, so that the window shows.
    pub(crate) fn open(&mut self) {
        self.picking = false;
        if !self.open {
            self.texts = self.filled.clone();
            self.open = true;
        }
    }

    /// The user picked `point` on the map.
    pub(crate) fn picked(&mut self, point: KnownPoint) {
        self.picking = false;
        self.set(point);
    }

    /// Types `texts` into the fields.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn fill(&mut self, texts: [&str; 3]) {
        self.texts = texts.map(str::to_owned);
    }

    /// What the fields hold.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn fields(&self) -> &[String; 3] {
        &self.texts
    }

    /// Does what the cross of the window does.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn close(&mut self) {
        self.open = false;
    }

    /// Does what the button **Use** does, and closes the window.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn use_fields_of_window(&mut self) {
        self.use_fields();
        self.open = false;
    }

    /// Does what the button **Pick on the map** does.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn start_pick(&mut self) {
        self.open();
        self.picking = true;
    }

    pub(crate) fn stop_pick(&mut self) {
        self.picking = false;
    }

    fn set(&mut self, point: KnownPoint) {
        self.filled = texts(&point.place);
        self.texts = self.filled.clone();
        self.point = Some(point);
        self.revision += 1;
    }

    /// Takes the fields as the point, when they are not what the program wrote for it.
    /// While latitude and longitude stay, so does where the point comes from.
    fn use_fields(&mut self) {
        if self.point.is_some() && self.texts == self.filled {
            return;
        }
        if let Some(place) = read(&self.texts) {
            let same_place = self.texts[..2] == self.filled[..2];
            let source = match &self.point {
                Some(point) if same_place => point.source.clone(),
                _ => Source::Typed,
            };
            self.set(KnownPoint { place, source });
        }
    }

    fn remove(&mut self) {
        self.point = None;
        self.revision += 1;
        self.texts = Default::default();
        self.filled = Default::default();
    }

    /// Draws the window when it is open and no pick waits; `can_pick` is `false` while
    /// the satellites are drawn.
    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        files: &Files,
        can_pick: bool,
    ) -> Option<Change> {
        if !self.open || self.picking {
            return None;
        }
        let mut open = true;
        let mut change = None;
        let content = ctx.content_rect();
        egui::Window::new(TITLE)
            .collapsible(false)
            .resizable(false)
            .default_pos(content.left_top() + PLACE)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(WIDTH);
                egui::ScrollArea::vertical()
                    .max_height((content.height() - ROOM).max(0.0))
                    .show(ui, |ui| change = self.content(ui, files, can_pick));
            });
        if !open || matches!(change, Some(Change::Used | Change::Removed)) {
            self.open = false;
        }
        change
    }

    fn content(&mut self, ui: &mut egui::Ui, files: &Files, can_pick: bool) -> Option<Change> {
        egui::Grid::new("known_point_fields")
            .num_columns(2)
            .show(ui, |ui| {
                for (i, name) in FIELD_NAMES.iter().enumerate() {
                    ui.label(*name);
                    let field = egui::TextEdit::singleline(&mut self.texts[i]);
                    ui.add(field.desired_width(FIELD_WIDTH).id_salt(("known_point", i)));
                    ui.end_row();
                }
            });
        for i in 0..FIELD_NAMES.len() {
            if let Some(why) = wrong(&self.texts, i) {
                if self.texts[i].is_empty() {
                    ui.label(why);
                } else {
                    ui.colored_label(error_color(ui.visuals()), why);
                }
            }
        }
        ui.label(HEIGHT_TEXT);
        let mut change = None;
        ui.horizontal_wrapped(|ui| {
            let pick = ui.add_enabled(can_pick, egui::Button::new(PICK_BUTTON));
            if pick.on_disabled_hover_text(SKY_HOVER).clicked() {
                self.picking = true;
            }
            if self.base_button(ui, files) {
                change = Some(Change::Set);
            }
        });
        if let Some(text) = self.point.as_ref().and_then(KnownPoint::source_text) {
            ui.label(text);
        }
        ui.label(CHECK_TEXT);
        ui.horizontal(|ui| {
            let good = read(&self.texts).is_some();
            if ui.add_enabled(good, egui::Button::new("Use")).clicked() {
                self.use_fields();
                change = Some(Change::Used);
            }
            let has = self.point.is_some();
            if ui.add_enabled(has, egui::Button::new("Remove")).clicked() {
                self.remove();
                change = Some(Change::Removed);
            }
        });
        change
    }

    /// The button with the list of the files that name a base station; says whether
    /// one gave the point.
    fn base_button(&mut self, ui: &mut egui::Ui, files: &Files) -> bool {
        let based: Vec<_> = files
            .open_files()
            .filter_map(|open| Some((open.name(), open.file().base?)))
            .collect();
        let listed = ui.add_enabled_ui(!based.is_empty(), |ui| {
            let mut chosen = None;
            let button = ui.menu_button(BASE_BUTTON, |ui| {
                for (name, base) in &based {
                    if ui.button(*name).clicked() {
                        chosen = Some(KnownPoint::base_of(base, name));
                        ui.close();
                    }
                }
            });
            button.response.on_disabled_hover_text(NO_BASE_HOVER);
            let set = chosen.is_some();
            if let Some(point) = chosen {
                self.set(point);
            }
            set
        });
        listed.inner
    }
}
