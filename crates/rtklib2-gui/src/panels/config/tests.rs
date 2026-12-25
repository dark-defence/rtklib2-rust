//! Draw tests of the view Configuration, without a window or a receiver. All values
//! are made up.

use eframe::egui;
use rtklib2_formats::ubx::cfg::{AckOutcome, KeyInfo, Layer, RawValue, ValGet, ValGetResult, keys};

use super::*;
use crate::config_model::Keep;
use crate::config_model::tests::loaded;
use crate::message::LiveData;
use crate::session::{Request, RequestOutcome, RequestReport, ResetKind, Tag, TagIssuer};

/// The made-up screen in points.
pub(super) const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

/// A screen high enough to show every open group.
pub(super) const TALL: egui::Vec2 = egui::vec2(1280.0, 4000.0);

/// The small screen of the program.
pub(super) const SMALL: egui::Vec2 = egui::vec2(800.0, 500.0);

/// The ids of a clash of two widgets, as egui writes them in a debug build.
const ID_CLASH_TEXTS: [&str; 3] = ["Double use of", "First use of", "Second use of"];

/// The texts of one frame with their rectangles, the button and the AccessKit nodes.
pub(super) struct Drawn {
    pub(super) texts: Vec<(String, egui::Rect, egui::Rect)>,
    /// The colours of each of the texts, part by part.
    inks: Vec<Vec<egui::Color32>>,
    button: Option<ConfigButton>,
    pub(super) nodes: Vec<(egui::accesskit::NodeId, egui::accesskit::Node)>,
    focus: Option<egui::accesskit::NodeId>,
}

impl Drawn {
    pub(super) fn has(&self, part: &str) -> bool {
        self.texts.iter().any(|(text, ..)| text.contains(part))
    }

    /// The colours of the parts of the text `wanted`.
    fn inks_of(&self, wanted: &str) -> &[egui::Color32] {
        let found = self.texts.iter().position(|(text, ..)| text == wanted);
        &self.inks[found.unwrap_or_else(|| panic!("no text {wanted}"))]
    }

    /// The colours of the "?" on the line of the text `name`.
    fn mark_inks(&self, name: &str) -> &[egui::Color32] {
        let line = self.rect_of(name).expect("the name").center().y;
        let found = self.texts.iter().position(|(text, rect, _)| {
            text == "?" && (rect.center().y - line).abs() < rect.height()
        });
        &self.inks[found.expect("the mark")]
    }

    pub(super) fn rect_of(&self, wanted: &str) -> Option<egui::Rect> {
        let found = self.texts.iter().find(|(text, ..)| text == wanted);
        found.map(|(_, rect, _)| *rect)
    }

    pub(super) fn node(&self, name: &str) -> Option<&egui::accesskit::Node> {
        let found = self
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(name));
        found.map(|(_, node)| node)
    }

    fn focused_name(&self) -> Option<&str> {
        let focus = self.focus?;
        let found = self.nodes.iter().find(|(id, _)| *id == focus);
        found.and_then(|(_, node)| node.label())
    }
}

fn collect(shape: &egui::epaint::Shape, clip: egui::Rect, out: &mut Drawn) {
    match shape {
        egui::epaint::Shape::Text(text) => {
            let words = text.galley.text().to_owned();
            if !words.is_empty() {
                let rect = text.galley.rect.translate(text.pos.to_vec2());
                out.texts.push((words, rect, clip));
                let parts = text.galley.job.sections.iter();
                out.inks.push(
                    parts
                        .map(|part| match text.override_text_color {
                            Some(color) => color,
                            None if part.format.color == egui::Color32::PLACEHOLDER => {
                                text.fallback_color
                            }
                            None => part.format.color,
                        })
                        .collect(),
                );
            }
        }
        egui::epaint::Shape::Vec(shapes) => {
            for shape in shapes {
                collect(shape, clip, out);
            }
        }
        _ => (),
    }
}

pub(super) struct Screen {
    pub(super) ctx: egui::Context,
    size: egui::Vec2,
    scale: f32,
    pub(super) connected: bool,
    /// The live data of the receiver and the time of the frame.
    pub(super) live: Option<(LiveData, std::time::Instant)>,
}

impl Screen {
    pub(super) fn new(size: egui::Vec2) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        Screen {
            ctx,
            size,
            scale: 1.0,
            connected: true,
            live: None,
        }
    }

    /// Another size and scale of the screen.
    pub(super) fn resize(&mut self, size: egui::Vec2, scale: f32) {
        (self.size, self.scale) = (size, scale);
    }

    fn frame(&self, model: &mut ConfigModel, events: Vec<egui::Event>) -> Drawn {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            events,
            ..egui::RawInput::default()
        };
        input
            .viewports
            .entry(input.viewport_id)
            .or_default()
            .native_pixels_per_point = Some(self.scale);
        let mut button = None;
        let mut output = self.ctx.run_ui(input, |ui| {
            button = match &self.live {
                Some((live, now)) => {
                    let seen = Seen { live, now: *now };
                    show_for(ui, model, self.connected, None, &seen)
                }
                None => show(ui, model, self.connected),
            };
        });
        output.textures_delta.clear();
        let mut drawn = Drawn {
            texts: Vec::new(),
            inks: Vec::new(),
            button,
            nodes: Vec::new(),
            focus: None,
        };
        for clipped in &output.shapes {
            collect(&clipped.shape, clipped.clip_rect, &mut drawn);
        }
        if let Some(update) = output.platform_output.accesskit_update {
            drawn.nodes = update.nodes;
            drawn.focus = Some(update.focus);
        }
        let primitives = self.ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(!primitives.is_empty(), "the frame drew nothing");
        for clash in ID_CLASH_TEXTS {
            assert!(!drawn.has(clash), "egui drew an id clash: {clash}");
        }
        drawn
    }

    /// A few frames without input; the last one.
    pub(super) fn settle(&self, model: &mut ConfigModel) -> Drawn {
        self.frame(model, Vec::new());
        self.frame(model, Vec::new());
        self.frame(model, Vec::new())
    }

    /// A click in the middle of the text `wanted`.
    pub(super) fn click(&self, model: &mut ConfigModel, wanted: &str) -> Drawn {
        self.press(model, wanted);
        self.settle(model)
    }

    /// [`Screen::click_at`] in the middle of the text `wanted`.
    pub(super) fn press(&self, model: &mut ConfigModel, wanted: &str) -> Option<ConfigButton> {
        let drawn = self.settle(model);
        let rect = drawn.rect_of(wanted);
        let place = rect.unwrap_or_else(|| panic!("no text {wanted}")).center();
        self.click_at(model, place)
    }

    /// A click at `place`. Returns the button of the frame of the release.
    fn click_at(&self, model: &mut ConfigModel, place: egui::Pos2) -> Option<ConfigButton> {
        self.frame(model, vec![egui::Event::PointerMoved(place)]);
        let mut button = None;
        for pressed in [true, false] {
            let click = egui::Event::PointerButton {
                pos: place,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            button = self.frame(model, vec![click]).button;
        }
        self.frame(model, vec![egui::Event::PointerGone]);
        button
    }

    fn key(&self, model: &mut ConfigModel, key: egui::Key) -> Drawn {
        for pressed in [true, false] {
            let event = egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(model, vec![event]);
        }
        self.settle(model)
    }

    /// Opens every closed group.
    pub(super) fn open_groups(&self, model: &mut ConfigModel) {
        for group in &Group::LISTED[1..] {
            self.click(model, group.title());
        }
    }
}

fn raw(info: &KeyInfo, bits: u64) -> RawValue {
    RawValue::new(info.kind.size(), bits).expect("a value of the size of the key")
}

fn answer(layer: Layer, items: &[(KeyInfo, u64)]) -> RequestOutcome {
    let values = items.iter().map(|(info, bits)| (info.id, raw(info, *bits)));
    RequestOutcome::Read(ValGetResult {
        answer: Some(ValGet {
            layer,
            position: 0,
            items: values.collect(),
        }),
        outcome: AckOutcome::Acked,
    })
}

fn read_model() -> (ConfigModel, TagIssuer) {
    loaded()
}

fn report(model: &mut ConfigModel, tags: &mut TagIssuer, tag: Tag, outcome: RequestOutcome) {
    let report = RequestReport {
        tag,
        class_id: None,
        outcome,
        uncertain: false,
    };
    model.on_report(tags, &report);
}

/// Answers a request and returns the tag of the first request that follows.
fn follow(model: &mut ConfigModel, tags: &mut TagIssuer, tag: Tag, outcome: RequestOutcome) -> Tag {
    let report = RequestReport {
        tag,
        class_id: None,
        outcome,
        uncertain: false,
    };
    let effect = model
        .on_report(tags, &report)
        .expect("a report of this model");
    effect.follow_up[0].0
}

#[test]
fn the_view_reads_once_after_connect() {
    let screen = Screen::new(SCREEN);
    let mut model = ConfigModel::new();
    assert_eq!(
        screen.frame(&mut model, Vec::new()).button,
        Some(ConfigButton::Read)
    );
    for _ in 0..3 {
        assert_eq!(screen.frame(&mut model, Vec::new()).button, None);
    }
    // A new connection has a new model: it reads again.
    let mut next = ConfigModel::new();
    assert_eq!(
        screen.frame(&mut next, Vec::new()).button,
        Some(ConfigButton::Read)
    );
    // A busy model and one without a connection read nothing.
    let mut busy = ConfigModel::new();
    busy.press_read(&mut TagIssuer::default());
    assert_eq!(screen.frame(&mut busy, Vec::new()).button, None);
    let mut off = Screen::new(SCREEN);
    off.connected = false;
    let mut model = ConfigModel::new();
    let drawn = off.settle(&mut model);
    assert_eq!(drawn.button, None);
    assert!(drawn.has(CONNECT_TEXT));
}

#[test]
fn a_frame_without_input_changes_nothing_and_shows_the_read_values() {
    let screen = Screen::new(TALL);
    let (mut model, _) = read_model();
    let drawn = screen.settle(&mut model);
    assert_eq!(drawn.button, None);
    assert!(model.changes().is_empty());
    for text in [
        "Receiver type",
        "Base",
        "Where is the base?",
        "Measure the point",
        "Everyday settings",
        "Measurement rate",
        "1 per second",
        "Car",
        "Nothing changed",
        "Write",
        "4 settings",
        "8 settings",
    ] {
        assert!(drawn.has(text), "{text}");
    }
}

#[test]
fn a_changed_value_shows_what_it_was_and_the_bar_counts_it() {
    let screen = Screen::new(TALL);
    let (mut model, _) = read_model();
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    let drawn = screen.settle(&mut model);
    for text in [
        "Changed, was 1 per second",
        "Undo",
        "1 change not written",
        "Undo all",
    ] {
        assert!(drawn.has(text), "{text}");
    }
    assert!(drawn.has("Until power off"));
    assert_eq!(screen.press(&mut model, "Write"), Some(ConfigButton::Write));
    let drawn = screen.click(&mut model, "Undo");
    assert!(model.changes().is_empty());
    assert!(!drawn.has("Changed, was"));
}

#[test]
fn a_wrong_value_shows_its_error_and_write_is_off() {
    let screen = Screen::new(TALL);
    let (mut model, _) = read_model();
    assert!(
        model
            .set_number_text(keys::NAVSPG_INFIL_MINELEV.id, "95")
            .is_err()
    );
    assert!(
        model
            .set_number_text(keys::NAVSPG_INFIL_MINCNO.id, "1,5")
            .is_err()
    );
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    screen.settle(&mut model);
    screen.open_groups(&mut model);
    let drawn = screen.settle(&mut model);
    for text in [
        "From -90 to 90 deg.",
        "Use a point, not a comma.",
        "3 changes, 2 wrong",
        "95",
    ] {
        assert!(drawn.has(text), "{text}");
    }
    assert_eq!(screen.press(&mut model, "Write"), None);
    assert!(model.confirm().is_none());
}

#[test]
fn the_values_after_power_off_and_the_signal_hints_show() {
    let screen = Screen::new(TALL);
    let (mut model, mut tags) = read_model();
    let requests = model.press_read(&mut tags);
    for (tag, request) in requests {
        let Request::Read(read) = request else {
            panic!("a poll");
        };
        let dynmodel = keys::NAVSPG_DYNMODEL;
        let items = match read.layer {
            Layer::Ram => vec![
                (dynmodel, 4),
                (keys::SIGNAL_GPS_ENA, 0),
                (keys::SIGNAL_GPS_L1CA_ENA, 1),
                (keys::SIGNAL_GAL_E1_ENA, 1),
                (keys::SIGNAL_GAL_E5B_ENA, 0),
            ],
            Layer::Flash => vec![(dynmodel, 3)],
            _ => Vec::new(),
        };
        let outcome = answer(read.layer, &items);
        report(&mut model, &mut tags, tag, outcome);
    }
    screen.open_groups(&mut model);
    let drawn = screen.settle(&mut model);
    for text in [
        "after power off: Walking",
        "1 setting is lost at power off",
        "Switch GPS on first.",
        "Needs the same as Galileo E5b.",
        "not in this receiver",
    ] {
        assert!(drawn.has(text), "{text}");
    }
}

#[test]
fn the_states_of_a_write_show_their_words() {
    let screen = Screen::new(TALL);
    let dynmodel = keys::NAVSPG_DYNMODEL;
    let start = || {
        let (mut model, mut tags) = read_model();
        model.set_named(dynmodel.id, 2).unwrap();
        let requests = model.press_write(&mut tags);
        let tag = requests[0].0;
        (model, tags, tag)
    };
    let (mut model, _, _) = start();
    assert!(screen.settle(&mut model).has("writing ..."));
    assert!(screen.settle(&mut model).has("Waiting for the receiver."));

    let (mut model, mut tags, tag) = start();
    let refused = RequestOutcome::Ack(AckOutcome::Rejected);
    report(&mut model, &mut tags, tag, refused);
    assert!(
        screen
            .settle(&mut model)
            .has("The receiver refused this. Nothing was written.")
    );

    let (mut model, mut tags, tag) = start();
    let none = RequestOutcome::Ack(AckOutcome::NoAnswer);
    let read = follow(&mut model, &mut tags, tag, none);
    let lost = RequestOutcome::NotSent("lost".to_owned());
    report(&mut model, &mut tags, read, lost);
    assert!(
        screen
            .settle(&mut model)
            .has("No answer. Read again to see the value.")
    );

    let (mut model, mut tags, tag) = start();
    let acked = RequestOutcome::Ack(AckOutcome::Acked);
    let read = follow(&mut model, &mut tags, tag, acked.clone());
    let kept = answer(Layer::Ram, &[(dynmodel, 4)]);
    report(&mut model, &mut tags, read, kept);
    assert!(screen.settle(&mut model).has("The receiver kept Car."));

    let (mut model, mut tags, tag) = start();
    let read = follow(&mut model, &mut tags, tag, acked);
    let written = answer(Layer::Ram, &[(dynmodel, 2)]);
    report(&mut model, &mut tags, read, written);
    assert!(
        screen
            .settle(&mut model)
            .has("1 change written and read back")
    );

    let (mut model, mut tags, _) = start();
    model.on_disconnect(&mut tags);
    let drawn = screen.settle(&mut model);
    assert!(drawn.has("Connection ended. Read again to see the value."));
}

#[test]
fn a_model_that_is_not_the_selected_one_takes_no_draft() {
    let screen = Screen::new(TALL);
    let (mut first, _) = read_model();
    let (mut second, _) = read_model();
    assert!(
        first
            .set_number_text(keys::NAVSPG_INFIL_MINELEV.id, "95")
            .is_err()
    );
    screen.settle(&mut first);
    // The second receiver is selected: its field shows its own value.
    let drawn = screen.settle(&mut second);
    assert!(!drawn.has("95"));
    assert!(second.changes().is_empty());
    assert!(second.refused(keys::NAVSPG_INFIL_MINELEV.id).is_none());
}

#[test]
fn controls_have_the_name_of_their_setting() {
    let screen = Screen::new(TALL);
    let (mut model, _) = read_model();
    screen.open_groups(&mut model);
    let drawn = screen.settle(&mut model);
    for name in [
        "Measurement rate",
        "Kind of movement",
        "Lowest satellite angle",
        "GPS",
        "Watch for interference",
        "More about Measurement rate",
        "Restart and reset",
    ] {
        assert!(drawn.node(name).is_some(), "{name}");
    }
    let switch = drawn.node("GPS").expect("the switch of GPS");
    assert_eq!(switch.role(), egui::accesskit::Role::Switch);
    assert!(switch.toggled().is_some());
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    assert!(
        model
            .set_number_text(keys::NAVSPG_INFIL_MINCNO.id, "x")
            .is_err()
    );
    let drawn = screen.settle(&mut model);
    assert!(drawn.node("Undo Measurement rate").is_some());
    let field = drawn.node("Weakest signal to use").expect("the field");
    assert_eq!(field.description(), Some("This is not a number."));
}

#[test]
fn space_turns_a_switch() {
    let screen = Screen::new(TALL);
    let (mut model, _) = read_model();
    // Tab goes through the controls in the order of the screen.
    let mut drawn = screen.settle(&mut model);
    for _ in 0..60 {
        if drawn.focused_name() == Some("GPS") {
            break;
        }
        drawn = screen.key(&mut model, egui::Key::Tab);
    }
    assert_eq!(drawn.focused_name(), Some("GPS"));
    let was = model.current_value(keys::SIGNAL_GPS_ENA.id);
    screen.key(&mut model, egui::Key::Space);
    assert_ne!(model.current_value(keys::SIGNAL_GPS_ENA.id), was);
    assert_eq!(model.changes().len(), 1);
}

#[test]
fn details_show_the_words_and_the_stored_values() {
    let screen = Screen::new(TALL);
    let (mut model, _) = read_model();
    let drawn = screen.settle(&mut model);
    assert!(!drawn.has("u-blox name:"));
    model.toggle_details(keys::NAVSPG_DYNMODEL.id);
    let drawn = screen.settle(&mut model);
    for text in [
        "Car: up to 100 m/s, height up to 6 km.",
        "Now (RAM)",
        "Backup battery (BBR)",
        "For good (Flash)",
        "Factory",
        "Use the factory value",
        "u-blox name: CFG-NAVSPG-DYNMODEL, AUTOMOT",
    ] {
        assert!(drawn.has(text), "{text}");
    }
}

#[test]
fn every_dialog_draws_and_focus_starts_on_cancel() {
    let screen = Screen::new(SCREEN);
    let mut models: Vec<(ConfigModel, &str)> = Vec::new();
    let (mut write, mut tags) = read_model();
    write.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    write.set_keep(Keep::ForGood);
    assert!(write.press_write(&mut tags).is_empty());
    models.push((write, "Write to the receiver?"));
    let (mut rover, mut tags) = read_model();
    rover.set_mode(0);
    assert!(rover.press_write(&mut tags).is_empty());
    models.push((rover, "Change from base to rover?"));
    for (kind, title) in [
        (ResetKind::Hot, "Start again and keep all data?"),
        (ResetKind::Warm, "Start again and forget the orbits?"),
        (ResetKind::Cold, "Start again and forget all?"),
        (ResetKind::Restart, "Restart the receiver?"),
    ] {
        let (mut model, _) = read_model();
        model.ask_reset(kind);
        models.push((model, title));
    }
    let (mut defaults, _) = read_model();
    defaults.ask_defaults();
    defaults.set_defaults_layers(true, true);
    models.push((defaults, "Back to factory settings?"));
    for (mut model, title) in models {
        let drawn = screen.settle(&mut model);
        assert!(drawn.has(title), "{title}");
        assert!(drawn.has("Cancel"), "{title}");
        assert_eq!(drawn.focused_name(), Some("Cancel"), "{title}");
        assert!(model.confirm().is_some(), "{title}");
    }
}

#[test]
fn escape_closes_in_order() {
    let screen = Screen::new(SCREEN);
    let (mut model, _) = read_model();
    model.ask_reset(ResetKind::Restart);
    screen.settle(&mut model);
    screen.key(&mut model, egui::Key::Escape);
    assert!(model.confirm().is_none());
    // A list first closes itself, and a second Escape changes nothing.
    screen.click(&mut model, "1 per second");
    assert!(screen.settle(&mut model).has("4 per second"));
    let drawn = screen.key(&mut model, egui::Key::Escape);
    assert!(!drawn.has("4 per second"));
    assert!(model.changes().is_empty());
    let drawn = screen.click(&mut model, RESTART_MENU);
    assert!(drawn.has("Back to factory settings..."));
    let drawn = screen.key(&mut model, egui::Key::Escape);
    assert!(!drawn.has("Back to factory settings..."));
}

#[test]
fn the_view_fits_800_by_500_in_both_themes_at_scale_1_and_2() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scale in [1.0, 2.0] {
            let mut screen = Screen::new(SMALL);
            screen.scale = scale;
            screen.ctx.set_theme(theme);
            let (mut model, _) = read_model();
            model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
            model.toggle_details(keys::NAVSPG_DYNMODEL.id);
            screen.size = TALL;
            screen.open_groups(&mut model);
            screen.size = SMALL;
            let drawn = screen.settle(&mut model);
            for (text, rect, clip) in &drawn.texts {
                if rect.intersects(*clip) {
                    let inside = rect.left() >= 0.0 && rect.right() <= SMALL.x + 0.5;
                    assert!(inside, "{text} leaves the view: {rect:?}");
                }
            }
            for part in ["1 change not written", "Write", "Keep"] {
                let rect = drawn.rect_of(part).unwrap_or_else(|| panic!("no {part}"));
                assert!(rect.bottom() <= SMALL.y, "{part}: {rect:?}");
            }
        }
    }
}

#[test]
fn a_two_receiver_dialog_names_the_receiver() {
    assert_eq!(
        named(Some("Base"), "Change from base to rover?"),
        "Base: change from base to rover?"
    );
}

/// The contrast of two colours, WCAG 2.1, "contrast ratio": (L1 + 0.05) / (L2 + 0.05)
/// with the relative luminance L of the same document, L1 the lighter one.
pub(crate) fn contrast(one: egui::Color32, other: egui::Color32) -> f32 {
    let luminance = |color: egui::Color32| {
        let linear = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    };
    let (one, other) = (luminance(one), luminance(other));
    (one.max(other) + 0.05) / (one.min(other) + 0.05)
}

#[test]
fn the_contrast_formula_gives_the_values_of_the_document() {
    // Black on white is 21 to 1, the largest value.
    let ratio = contrast(egui::Color32::BLACK, egui::Color32::WHITE);
    assert!((ratio - 21.0).abs() < 0.01, "{ratio}");
}

#[test]
fn the_words_of_the_second_rank_have_a_contrast_of_4_5_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let ctx = egui::Context::default();
        ctx.set_theme(theme);
        let visuals = ctx.global_style().visuals.clone();
        assert_eq!(visuals.dark_mode, theme == egui::Theme::Dark);
        // Premultiplied colours: the fill of the card lies over the panel.
        let over = |top: egui::Color32| visuals.panel_fill.blend(top);
        for back in [
            visuals.panel_fill,
            visuals.window_fill,
            over(card_fill(&visuals)),
        ] {
            for color in [
                quiet(&visuals),
                link_color(&visuals),
                error_color(&visuals),
                warn_color(&visuals),
            ] {
                let ratio = contrast(color, back);
                assert!(ratio >= 4.5, "{theme:?}: {ratio} on {back:?}");
            }
        }
        let accent = contrast(visuals.selection.stroke.color, visuals.selection.bg_fill);
        assert!(accent >= 4.5, "{theme:?}: {accent} on the accent");
    }
}

#[test]
fn a_write_that_is_off_says_the_true_reason() {
    let (mut model, mut tags) = read_model();
    assert_eq!(write_reason(&model, false), Some("Not connected."));
    assert_eq!(write_reason(&model, true), Some("Nothing changed."));
    assert!(
        model
            .set_number_text(keys::NAVSPG_INFIL_MINELEV.id, "95")
            .is_err()
    );
    let wrong = Some("Correct the wrong value first.");
    assert_eq!(write_reason(&model, true), wrong);
    model.undo_all();
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    assert_eq!(write_reason(&model, true), None);
    model.press_write(&mut tags);
    assert_eq!(write_reason(&model, true), Some("The receiver is busy."));
}

/// Frames with a pointer that rests, long enough for a hover text to show.
const HOVER_FRAMES: usize = 90;

#[test]
fn the_write_that_is_off_shows_its_reason_under_the_pointer() {
    let mut screen = Screen::new(SCREEN);
    let (mut model, _) = read_model();
    assert!(
        model
            .set_number_text(keys::NAVSPG_INFIL_MINELEV.id, "95")
            .is_err()
    );
    let cases = [
        (true, "Correct the wrong value first."),
        (false, "Not connected."),
    ];
    for (connected, reason) in cases {
        screen.connected = connected;
        let drawn = screen.settle(&mut model);
        assert!(!drawn.has(reason), "{reason} shows without a pointer");
        let place = drawn.rect_of("Write").expect("the button").center();
        screen.frame(&mut model, vec![egui::Event::PointerMoved(place)]);
        let mut shown = false;
        for _ in 0..HOVER_FRAMES {
            shown |= screen.frame(&mut model, Vec::new()).has(reason);
        }
        assert!(shown, "{reason}");
        screen.frame(&mut model, vec![egui::Event::PointerGone]);
    }
}

/// The fixture in RAM; Flash holds another kind of movement and another rate.
fn lost_model() -> (ConfigModel, TagIssuer) {
    crate::config_model::tests::loaded_with(|layer| match layer {
        Layer::Ram => crate::config_model::tests::ram_fixture(),
        Layer::Flash => vec![
            (keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 0)),
            (keys::RATE_MEAS.id, raw(&keys::RATE_MEAS, 200)),
        ],
        _ => Vec::new(),
    })
}

#[test]
fn the_typed_search_filters_and_shows_the_name_of_the_key() {
    let screen = Screen::new(TALL);
    let (mut model, _) = read_model();
    screen.click(&mut model, search::SEARCH_NAME);
    screen.frame(&mut model, vec![egui::Event::Text("sbas".to_owned())]);
    let drawn = screen.settle(&mut model);
    assert_eq!(model.search(), "sbas");
    for text in [
        "1 of 9",
        "1 of 12",
        "SBAS L1 C/A",
        "CFG-SIGNAL-SBAS_ENA",
        "CFG-SIGNAL-SBAS_L1CA_ENA",
    ] {
        assert!(drawn.has(text), "{text}");
    }
    // The card, the other groups and the other rows are left out.
    for text in ["Measurement rate", "Position calculation", "Receiver type"] {
        assert!(!drawn.has(text), "{text}");
    }
    assert!(drawn.node(search::SEARCH_NAME).is_some());
    assert!(drawn.node("SBAS L1 C/A").is_some());
}

#[test]
fn a_search_with_no_hit_says_so_and_clears() {
    let screen = Screen::new(TALL);
    let (mut model, _) = read_model();
    model.set_search("zzz".to_owned());
    let drawn = screen.settle(&mut model);
    assert!(drawn.has("No setting has \"zzz\" in its name or text."));
    assert!(!drawn.has("Everyday settings"));
    let drawn = screen.click(&mut model, "Clear the search");
    assert!(model.search().is_empty());
    assert!(drawn.has("Everyday settings"));
}

#[test]
fn escape_clears_the_search_after_a_dialog_and_a_list() {
    let screen = Screen::new(SCREEN);
    let (mut model, _) = read_model();
    model.set_search("rate".to_owned());
    model.ask_reset(ResetKind::Restart);
    screen.settle(&mut model);
    screen.key(&mut model, egui::Key::Escape);
    assert!(model.confirm().is_none());
    assert_eq!(model.search(), "rate");
    screen.click(&mut model, "1 per second");
    screen.key(&mut model, egui::Key::Escape);
    assert_eq!(model.search(), "rate");
    screen.key(&mut model, egui::Key::Escape);
    assert_eq!(model.search(), "");
}

#[test]
fn show_lists_the_lost_settings_and_show_all_brings_the_others_back() {
    let screen = Screen::new(TALL);
    let (mut model, _) = lost_model();
    let drawn = screen.settle(&mut model);
    assert!(drawn.has("2 settings are lost at power off"));
    assert!(drawn.has(KEEP_BUTTON));
    assert!(!drawn.has("Undo all"));
    let drawn = screen.click(&mut model, "Show");
    assert!(model.only());
    assert!(drawn.has("2 of 9"));
    assert!(drawn.has("Measurement rate") && drawn.has("Kind of movement"));
    assert!(!drawn.has("Lowest satellite angle") && !drawn.has("Position calculation"));
    let drawn = screen.click(&mut model, "Show all");
    assert!(drawn.has("Lowest satellite angle"));
}

#[test]
fn keep_for_good_in_the_bar_asks_and_writes_at_the_ok() {
    let screen = Screen::new(SCREEN);
    let (mut model, _) = lost_model();
    let drawn = screen.click(&mut model, KEEP_BUTTON);
    for text in [
        "Keep these settings for good?",
        "else 5 per second after power off",
        "Keep 2 settings",
    ] {
        assert!(drawn.has(text), "{text}");
    }
    assert_eq!(drawn.focused_name(), Some("Cancel"));
    assert_eq!(
        screen.press(&mut model, "Keep 2 settings"),
        Some(ConfigButton::ConfirmOk)
    );
    assert!(!model.busy());
}

#[test]
fn keep_for_good_in_the_details_keeps_that_setting() {
    let screen = Screen::new(TALL);
    let (mut model, _) = lost_model();
    model.toggle_details(keys::NAVSPG_DYNMODEL.id);
    let drawn = screen.settle(&mut model);
    // The button of the details stands above that of the bar.
    let places = drawn.texts.iter().filter(|(text, ..)| text == KEEP_BUTTON);
    let places: Vec<egui::Pos2> = places.map(|(_, rect, _)| rect.center()).collect();
    assert_eq!(places.len(), 2);
    let place = if places[0].y < places[1].y {
        places[0]
    } else {
        places[1]
    };
    screen.click_at(&mut model, place);
    let drawn = screen.settle(&mut model);
    assert!(drawn.has("Keep 1 setting"));
}

#[test]
fn the_factory_dialog_shows_its_boxes_and_counts() {
    let screen = Screen::new(SCREEN);
    let (mut model, _) = lost_model();
    model.ask_defaults();
    let drawn = screen.settle(&mut model);
    let flash = "Delete the settings kept for good: 2";
    for text in [
        flash,
        "Delete the settings kept by the backup battery: nothing stored",
        "Values after the next restart:",
        "now 1 per second",
        "The stored base point stays in the receiver. Deleted settings cannot be brought back.",
        "Delete 2 settings",
    ] {
        assert!(drawn.has(text), "{text}");
    }
    assert!(drawn.has("Delete the stored base point too"));
    let drawn = screen.click(&mut model, flash);
    assert!(!model.confirm_ready());
    assert!(drawn.has("Choose what to delete."));
}

#[test]
fn the_restart_hint_shows_after_the_settings_are_deleted() {
    let screen = Screen::new(SCREEN);
    let (mut model, mut tags) = lost_model();
    let hint = "To make the change act, use Restart and reset.";
    assert!(!screen.settle(&mut model).has(hint));
    model.ask_defaults();
    let requests = model.confirm_ok(&mut tags);
    let acked = RequestOutcome::Ack(AckOutcome::Acked);
    report(&mut model, &mut tags, requests[0].0, acked);
    assert!(screen.settle(&mut model).has(hint));
}

#[test]
fn a_group_that_the_receiver_lacks_is_one_closed_line() {
    let screen = Screen::new(TALL);
    let (mut model, _) = crate::config_model::tests::loaded_with(|layer| {
        let mut items = crate::config_model::tests::ram_fixture();
        let absent = [keys::ITFM_ENABLE.id, keys::TMODE_MODE.id];
        items.retain(|(id, _)| layer == Layer::Ram && !absent.contains(id));
        items
    });
    let drawn = screen.settle(&mut model);
    assert!(drawn.has("Interference watch"));
    assert!(drawn.has("not in this receiver"));
    assert!(drawn.has("This receiver cannot work as a base."));
    let drawn = screen.click(&mut model, "Interference watch");
    assert!(!drawn.has("Watch for interference"));
}

#[test]
fn a_search_and_the_lost_line_fit_800_by_500() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scale in [1.0, 2.0] {
            let mut screen = Screen::new(SMALL);
            screen.scale = scale;
            screen.ctx.set_theme(theme);
            let (mut model, _) = lost_model();
            model.set_search("measurement".to_owned());
            let drawn = screen.settle(&mut model);
            for (text, rect, clip) in &drawn.texts {
                if rect.intersects(*clip) {
                    let inside = rect.left() >= 0.0 && rect.right() <= SMALL.x + 0.5;
                    assert!(inside, "{text} leaves the view: {rect:?}");
                }
            }
            for part in ["Show", KEEP_BUTTON, "Write", "Read again"] {
                let rect = drawn.rect_of(part).unwrap_or_else(|| panic!("no {part}"));
                assert!(rect.bottom() <= SMALL.y, "{part}: {rect:?}");
            }
        }
    }
}

#[test]
fn a_setting_that_the_receiver_lacks_is_quiet_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let screen = Screen::new(TALL);
        screen.ctx.set_theme(theme);
        let absent = keys::NAVSPG_DYNMODEL;
        let (mut model, _) = crate::config_model::tests::loaded_with(|layer| {
            let mut items = crate::config_model::tests::ram_fixture();
            items.retain(|(id, _)| layer == Layer::Ram && *id != absent.id);
            items
        });
        let visuals = screen.ctx.global_style().visuals.clone();
        let (normal, faint) = (visuals.text_color(), dim(&visuals));
        assert_ne!(faint, normal, "{theme:?}");
        for back in [visuals.panel_fill, visuals.window_fill] {
            let ratio = contrast(faint, back);
            assert!(ratio >= 4.5, "{theme:?}: {ratio}");
        }
        let entry = config_text::entry_of(absent.id).expect("a setting");
        let known = config_text::entry_of(keys::RATE_MEAS.id).expect("a setting");
        let drawn = screen.settle(&mut model);
        assert!(drawn.has("not in this receiver"), "{theme:?}");
        for text in [entry.name, entry.help] {
            assert_eq!(drawn.inks_of(text), [faint], "{theme:?}: {text}");
        }
        assert_eq!(drawn.mark_inks(entry.name), [faint], "{theme:?}");
        for text in [known.name, known.help] {
            assert_eq!(drawn.inks_of(text), [normal], "{theme:?}: {text}");
        }
        assert_ne!(drawn.mark_inks(known.name), [faint], "{theme:?}");
        // The words that a search finds keep their colours.
        model.set_search("movement".to_owned());
        let drawn = screen.settle(&mut model);
        let found = visuals.selection.stroke.color;
        let inks = drawn.inks_of(entry.name);
        assert!(inks.contains(&found) && inks.contains(&faint), "{inks:?}");
    }
}

#[test]
fn escape_closes_an_open_menu_first_and_clears_the_search_after_it() {
    let screen = Screen::new(SCREEN);
    let (mut model, _) = read_model();
    model.set_search("rate".to_owned());
    let drawn = screen.click(&mut model, RESTART_MENU);
    assert!(drawn.has("Back to factory settings..."));
    let drawn = screen.key(&mut model, egui::Key::Escape);
    assert!(!drawn.has("Back to factory settings..."));
    assert_eq!(model.search(), "rate");
    screen.key(&mut model, egui::Key::Escape);
    assert_eq!(model.search(), "");
}

/// The parts of the bottom bar stand inside the small window and apart from each other.
fn assert_bar_fits(drawn: &Drawn, parts: &[&str], case: &str) {
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, SMALL);
    let rects: Vec<(&str, egui::Rect)> = parts
        .iter()
        .map(|part| {
            // The lowest one: a row of the list can have the same words.
            let found = drawn.texts.iter().filter(|(text, ..)| text == part);
            let lowest = found
                .map(|(_, rect, _)| *rect)
                .max_by(|one, other| one.top().total_cmp(&other.top()));
            (*part, lowest.unwrap_or_else(|| panic!("{case}: no {part}")))
        })
        .collect();
    for (at, (part, rect)) in rects.iter().enumerate() {
        assert!(window.contains_rect(*rect), "{case}: {part} {rect:?}");
        for (other, second) in &rects[at + 1..] {
            assert!(!rect.intersects(*second), "{case}: {part} on {other}");
        }
    }
}

#[test]
fn the_bottom_bar_with_its_longest_words_fits_800_by_500() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for scale in [1.0, 2.0] {
            let mut screen = Screen::new(SMALL);
            screen.scale = scale;
            screen.ctx.set_theme(theme);
            let case = format!("{theme:?} at {scale}");
            // Changes with a wrong one: the longest words of the line, and the list
            // with its longest choice.
            let (mut model, _) = read_model();
            model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
            let angle = keys::NAVSPG_INFIL_MINELEV.id;
            assert!(model.set_number_text(angle, "95").is_err());
            model.set_keep(Keep::Battery);
            let parts = [
                "2 changes, 1 wrong",
                "Show",
                "Undo all",
                "With backup battery",
                "Keep",
                "Write",
            ];
            assert_bar_fits(&screen.settle(&mut model), &parts, &case);
            let (mut model, _) = lost_model();
            let parts = [
                "2 settings are lost at power off",
                "Show",
                KEEP_BUTTON,
                "Write",
            ];
            assert_bar_fits(&screen.settle(&mut model), &parts, &case);
        }
    }
}

#[test]
fn read_again_is_off_while_a_request_is_open() {
    let screen = Screen::new(SCREEN);
    let (mut model, mut tags) = read_model();
    assert_eq!(
        screen.press(&mut model, "Read again"),
        Some(ConfigButton::Read)
    );
    model.press_read(&mut tags);
    assert!(model.busy());
    assert_eq!(screen.press(&mut model, "Read again"), None);
}
