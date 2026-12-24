//! Tests that draw the views without a window, a display, a port or a thread.
//!
//! A frame runs through `egui::Context::run_ui`, the call that eframe makes for each
//! frame. The shapes of the frame are tessellated, as eframe does before the paint.
//! All data is made up: no value of a real receiver.
//!
//! The tests rely on the lock check of epaint in a debug build (`mutex.rs`, the `read`
//! and `write` functions of the lock): a thread that takes the lock of the context twice,
//! with at least one write lock, panics after 10 s. Without debug assertions such a defect
//! would hang the test. So this module is built only with debug assertions; the reason is
//! at the `mod draw_tests;` line in `app.rs`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui;
use rtklib2_core::coord::{EnuVector, Geodetic, enu_to_ecef, geodetic_to_ecef};
use rtklib2_core::sat::System;
use rtklib2_formats::ubx::mon::MonRf;
use rtklib2_formats::ubx::nav::{NavDop, NavPvt};
use rtklib2_formats::ubx::nav_sat::{NavSat, NavSig};
use rtklib2_formats::ubx::{Message, ReaderStats};

use super::*;
use crate::config_model::tests::loaded;
use crate::config_model::{Confirm, ItemStatus, confirm_text, reset_name};
use crate::live_spp::tests::{ecef, failed, solved, solved_with_offsets, update};
use crate::live_spp::{SppRun, StoreSummary};
use crate::map::ground::{Base, Ground};
use crate::map::pictures::Pictures;
use crate::map::projection::{Camera, Projection};
use crate::map::source::{NAMES, SATELLITE, Source, TileId};
use crate::message::Decoded;
use crate::model::tests::{hp, ver_decoded};
use crate::net::Answer;
use crate::panels::config::show as show_config;
use crate::panels::map::GroundMap;
use crate::panels::map::MapView;
use crate::session::{ResetKind, StreamStats, TagIssuer};
use crate::track::{SolutionKind, TrackPoint};
use rtklib2_formats::ubx::cfg::{KeyId, RawValue, keys};

pub(super) mod names;
mod positions;

/// A port that no test opens.
pub(super) const MADE_UP_PORT: &str = "/dev/ttyACM0";

/// The size of the made-up screen in points.
pub(super) const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

/// How many frames each state is drawn.
const FRAMES: usize = 2;

/// What a frame left: the texts that it drew, and whether it made an AccessKit update.
pub(super) struct Drawn {
    pub(super) text: String,
    accesskit: bool,
}

/// The texts that egui draws for a clash of two widget ids in a debug build
/// (`egui-0.38.0/src/context.rs`, `check_for_id_clash`: line 1517 "Double use of", line
/// 1519 "First use of", line 1520 "Second use of"). The check is on when debug
/// assertions are on (`memory/mod.rs:347`). It shows text, it does not panic.
const ID_CLASH_TEXTS: [&str; 3] = ["Double use of", "First use of", "Second use of"];

impl Drawn {
    pub(super) fn has(&self, part: &str) -> bool {
        self.text.contains(part)
    }
}

/// Collects the texts of the shapes.
pub(super) fn collect_text(shape: &egui::epaint::Shape, out: &mut String) {
    match shape {
        egui::epaint::Shape::Text(text) => {
            out.push_str(text.galley.text());
            out.push('\n');
        }
        egui::epaint::Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text(shape, out);
            }
        }
        _ => (),
    }
}

/// One frame with the given events. The texture delta is cleared, not uploaded: epaint
/// panics in a debug build when a delta that is not empty is dropped
/// (`epaint-0.38.0/src/textures.rs:335-343`). The shapes are tessellated and the list
/// must not be empty. No text of an id clash may be drawn (see [`ID_CLASH_TEXTS`]).
pub(super) fn frame(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    draw: impl FnMut(&mut egui::Ui),
) -> Drawn {
    frame_of(ctx, SCREEN, events, draw)
}

/// [`frame`] in a window of `size` points.
fn frame_of(
    ctx: &egui::Context,
    size: egui::Vec2,
    events: Vec<egui::Event>,
    draw: impl FnMut(&mut egui::Ui),
) -> Drawn {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, draw);
    output.textures_delta.clear();
    let mut text = String::new();
    for clipped in &output.shapes {
        collect_text(&clipped.shape, &mut text);
    }
    let accesskit = output.platform_output.accesskit_update.is_some();
    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
    assert!(!primitives.is_empty(), "the frame drew nothing");
    assert!(
        ctx.options(|options| options.warn_on_id_clash),
        "the id clash check of egui is off: the test cannot see a clash"
    );
    for clash in ID_CLASH_TEXTS {
        assert!(!text.contains(clash), "egui drew an id clash: {clash}");
    }
    Drawn { text, accesskit }
}

/// What the snapshot holds for one key of the screen: the key, its current value, the
/// reason of a refusal and the item state.
type KeySnapshot = (KeyId, Option<RawValue>, Option<String>, Option<ItemStatus>);

/// The state of the configuration model that a frame without input must not change.
/// It holds the open dialog, the layer choices, the changes, `busy()`, the note and the
/// restart hint, and for each key of the screen a `KeySnapshot`.
///
/// It does not see:
/// - an edit that equals its RAM value (`current_value` gives the RAM value again, and
///   `changes()` and `is_changed` leave such an edit out);
/// - the cells of the BBR, Flash and Default columns;
/// - `has_ram_read()`.
#[derive(Debug, PartialEq)]
struct Snapshot {
    confirm: Option<Confirm>,
    layers: (bool, bool),
    changes: Vec<(KeyId, RawValue)>,
    busy: bool,
    note: String,
    restart_hint: bool,
    keys: Vec<KeySnapshot>,
}

fn snapshot(model: &ConfigModel) -> Snapshot {
    Snapshot {
        confirm: model.confirm().cloned(),
        layers: model.chosen_layers(),
        changes: model.changes(),
        busy: model.busy(),
        note: model.note().to_owned(),
        restart_hint: model.restart_hint(),
        keys: keys::ALL
            .iter()
            .map(|info| {
                (
                    info.id,
                    model.current_value(info.id),
                    model.refused(info.id).map(str::to_owned),
                    model.item_status(info.id),
                )
            })
            .collect(),
    }
}

/// Draws the configuration screen for `FRAMES` frames with no input. Each frame must
/// return no button and must leave the snapshot as it was. Returns the last frame.
fn draw_config(ctx: &egui::Context, model: &mut ConfigModel, connected: bool) -> Drawn {
    let before = snapshot(model);
    let mut last: Option<Drawn> = None;
    let mut accesskit = false;
    for _ in 0..FRAMES {
        let mut button = None;
        let drawn = frame(ctx, Vec::new(), |ui| {
            button = show_config(ui, model, connected);
        });
        assert_eq!(button, None, "a frame with no input builds no button");
        assert_eq!(snapshot(model), before, "a frame changed the model");
        accesskit |= drawn.accesskit;
        last = Some(drawn);
    }
    let mut last = last.expect("FRAMES is not zero");
    last.accesskit = accesskit;
    last
}

/// The frame shows the dialog of `model`: its title and its text.
fn assert_dialog_drawn(drawn: &Drawn, model: &ConfigModel) {
    let confirm = model.confirm().expect("a dialog is open");
    assert!(
        drawn.has(&confirm_text(confirm)),
        "the dialog text is not drawn: {drawn_text}",
        drawn_text = drawn.text
    );
}

fn ram_model() -> ConfigModel {
    loaded().0
}

/// The rate that the number arm draws after the field of CFG-RATE-MEAS for the value
/// of the RAM fixture. By hand (UBX-22008968 R01, 6.9.18): the fixture holds 1000, the
/// scale is 0.001 s (`keys.rs`), so the period is 1 s and the rate is 1 / 1 s = 1 Hz.
/// The text form is `hz_text`: the number without trailing zeros, a space, "Hz".
const READ_RATE_TEXT: &str = "1 Hz";

/// The rate after the edit of CFG-RATE-MEAS to 0.2 s: 1 / 0.2 s = 5 Hz (6.9.18).
const EDITED_RATE_TEXT: &str = "5 Hz";

#[test]
fn the_configuration_screen_draws_before_a_read_and_while_reading() {
    let ctx = egui::Context::default();
    for connected in [true, false] {
        let mut model = ConfigModel::new();
        let drawn = draw_config(&ctx, &mut model, connected);
        assert!(drawn.has("Read all layers"));
        assert!(!drawn.has("Waiting for the receiver"), "nothing is waiting");
        assert!(!model.has_ram_read());
    }
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    let requests = model.press_read(&mut tags);
    assert!(!requests.is_empty(), "a read is polled");
    assert!(model.busy());
    let drawn = draw_config(&ctx, &mut model, true);
    assert!(drawn.has("Waiting for the receiver"));
    assert!(model.busy(), "the frames do not end the read");
}

#[test]
fn the_configuration_screen_draws_after_a_ram_read() {
    let ctx = egui::Context::default();
    for connected in [true, false] {
        let mut model = ram_model();
        assert!(model.has_ram_read());
        let drawn = draw_config(&ctx, &mut model, connected);
        // The rate label comes after the field of a number: it is drawn only when the
        // number arm has run to its end.
        assert!(drawn.has(READ_RATE_TEXT), "the number fields are not drawn");
        assert!(!drawn.has("Waiting for the receiver"));
    }
}

#[test]
fn the_configuration_screen_draws_edits_refusals_and_a_waiting_write() {
    let ctx = egui::Context::default();
    // Accepted edits.
    let mut model = ram_model();
    assert_eq!(model.set_number_text(keys::RATE_MEAS.id, "0.2"), Ok(()));
    assert_eq!(model.set_named(keys::NAVSPG_DYNMODEL.id, 2), Ok(()));
    assert_eq!(model.set_bool(keys::SIGNAL_GLO_ENA.id, true), Ok(()));
    assert_eq!(model.changes().len(), 3);
    let drawn = draw_config(&ctx, &mut model, true);
    // 0.2 s is 5 Hz, not the 1 Hz that was read: the label shows the edit.
    assert!(drawn.has(EDITED_RATE_TEXT), "the edited rate is drawn");
    assert!(!drawn.has(READ_RATE_TEXT), "the read rate is still drawn");

    // Refused edits.
    let mut refused = ram_model();
    assert!(refused.set_number_text(keys::RATE_MEAS.id, "0.01").is_err());
    assert!(refused.set_number_text(keys::RATE_NAV.id, "x").is_err());
    let reason = refused
        .refused(keys::RATE_NAV.id)
        .expect("a reason")
        .to_owned();
    assert_eq!(reason, "this is not a number");
    let drawn = draw_config(&ctx, &mut refused, true);
    assert!(drawn.has(&reason), "the refusal shows in the state column");
    assert!(refused.changes().is_empty());

    // A write waits.
    let mut tags = TagIssuer::default();
    let requests = model.press_write(&mut tags);
    assert!(!requests.is_empty(), "the write is queued");
    assert!(model.busy());
    let drawn = draw_config(&ctx, &mut model, true);
    assert!(drawn.has("Waiting for the receiver"));

    // The interrupted write after a disconnect.
    model.on_disconnect(&mut tags);
    let drawn = draw_config(&ctx, &mut model, false);
    assert!(
        drawn.has(model.note()),
        "the note of the disconnect is drawn"
    );
    assert!(!model.note().is_empty());
}

#[test]
fn every_dialog_draws_and_stays_open_without_input() {
    let ctx = egui::Context::default();
    let mut tags = TagIssuer::default();
    for connected in [true, false] {
        // Write to Flash, then with BBR too.
        for also_bbr in [false, true] {
            let mut model = ram_model();
            assert_eq!(model.set_number_text(keys::RATE_MEAS.id, "0.2"), Ok(()));
            model.choose_flash(true);
            model.choose_bbr(also_bbr);
            assert!(model.press_write(&mut tags).is_empty(), "Flash asks first");
            assert!(matches!(model.confirm(), Some(Confirm::Write { .. })));
            let drawn = draw_config(&ctx, &mut model, connected);
            assert_dialog_drawn(&drawn, &model);
            assert!(drawn.has("Write to Flash"));
        }
        // Back to defaults with each choice of layers.
        for (bbr, flash) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut model = ram_model();
            model.ask_defaults();
            model.set_defaults_layers(bbr, flash);
            let drawn = draw_config(&ctx, &mut model, connected);
            assert_dialog_drawn(&drawn, &model);
            assert_eq!(
                model.confirm(),
                Some(&Confirm::Defaults { bbr, flash }),
                "the dialog keeps its layers"
            );
        }
        // Each reset.
        for kind in [
            ResetKind::Hot,
            ResetKind::Warm,
            ResetKind::Cold,
            ResetKind::Restart,
        ] {
            let mut model = ram_model();
            model.ask_reset(kind);
            let drawn = draw_config(&ctx, &mut model, connected);
            assert_dialog_drawn(&drawn, &model);
            assert!(drawn.has(reset_name(kind)));
        }
    }
}

#[test]
fn escape_closes_a_dialog_and_builds_nothing() {
    let ctx = egui::Context::default();
    let mut model = ram_model();
    model.ask_reset(ResetKind::Restart);
    let mut buttons = Vec::new();
    let mut run = |model: &mut ConfigModel, events: Vec<egui::Event>| {
        let mut button = None;
        frame(&ctx, events, |ui| {
            button = show_config(ui, model, true);
        });
        buttons.push(button);
    };
    run(&mut model, Vec::new());
    run(&mut model, Vec::new());
    assert_eq!(
        model.confirm(),
        Some(&Confirm::Reset(ResetKind::Restart)),
        "the dialog stays open without input"
    );
    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    run(&mut model, vec![escape]);
    assert_eq!(model.confirm(), None, "Escape closes the dialog");
    assert_eq!(model.chosen_layers(), (false, false));
    assert_eq!(buttons, [None, None, None], "nothing was built");
}

// ---- the whole window --------------------------------------------------------------

/// Made-up data (no value of a real receiver): positions on the equator at longitude 0.
fn pvt(itow: u32, lat_deg: f64) -> NavPvt {
    // The one owner of the made-up NAV-PVT: iTOW, `gnssFixOK`, the position at longitude
    // 0 and height 10 m. This helper adds the four extra fields.
    let mut pvt = crate::live_spp::tests::pvt(itow, true, Some(lat_deg));
    pvt.num_sv = 2;
    pvt.h_acc_m = 1.5;
    pvt.v_acc_m = 2.5;
    pvt.pdop = 1.25;
    pvt
}

fn dop() -> NavDop {
    // 3.15.3: 18 bytes.
    let mut dop = NavDop::from_payload(&[0u8; 18]).expect("18 zero bytes decode");
    dop.pdop = 1.25;
    dop.hdop = 0.75;
    dop
}

fn sat() -> NavSat {
    // 3.15.16: 8 bytes and 12 for each satellite; version 1 at offset 4, numSvs at 5.
    // G05, E03 and G09.
    let mut payload = vec![0u8; 8 + 12 * 3];
    payload[4] = 1;
    payload[5] = 3;
    for (index, (gnss, sv)) in [(0u8, 5u8), (2, 3), (0, 9)].into_iter().enumerate() {
        payload[8 + 12 * index] = gnss;
        payload[9 + 12 * index] = sv;
        payload[10 + 12 * index] = 40;
    }
    let mut sat = NavSat::from_payload(&payload).expect("the payload decodes");
    sat.satellites[0].elevation_deg = Some(45);
    sat.satellites[0].azimuth_deg = Some(90);
    sat.satellites[0].used = true;
    sat.satellites[1].elevation_deg = Some(10);
    sat.satellites[1].azimuth_deg = Some(200);
    sat.satellites[1].used = false;
    sat.satellites[2].elevation_deg = None;
    sat.satellites[2].azimuth_deg = None;
    sat
}

fn sig() -> NavSig {
    // 3.15.18: 8 bytes and 16 for each signal; numSigs at offset 5. G05 and E03, sigId 0.
    let mut payload = vec![0u8; 8 + 16 * 2];
    payload[5] = 2;
    for (index, (gnss, sv)) in [(0u8, 5u8), (2, 3)].into_iter().enumerate() {
        payload[8 + 16 * index] = gnss;
        payload[9 + 16 * index] = sv;
    }
    let mut sig = NavSig::from_payload(&payload).expect("the payload decodes");
    sig.signals[0].cno_dbhz = 40;
    sig.signals[0].pr_used = true;
    sig.signals[1].cno_dbhz = 30;
    sig.signals[1].pr_used = false;
    sig
}

fn rf() -> MonRf {
    // 3.14.9: 4 bytes and 24 for each block; version 0 at offset 0, nBlocks at 1.
    let mut payload = vec![0u8; 4 + 24];
    payload[1] = 1;
    MonRf::from_payload(&payload).expect("the payload decodes")
}

/// A window that is connected and holds made-up data of two epochs, a RAM read of the
/// configuration, and a recording.
fn window_with_data() -> App {
    let mut app = App::offline();
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    // `begin_connect` resets the model: the configuration comes after it.
    app.entry_mut().model.config = ram_model();
    app.entry_mut().model.apply(Event::Opened);
    let now = Instant::now();
    let messages = [
        Decoded::NavPvt(Box::new(pvt(1000, 0.0))),
        Decoded::NavHpPosLlh(hp(1000, 0.0)),
        Decoded::NavDop(dop()),
        Decoded::NavSat(sat()),
        Decoded::NavSig(sig()),
        Decoded::MonRf(rf()),
        ver_decoded(),
        Decoded::NavPvt(Box::new(pvt(2000, 0.00001))),
        Decoded::NavHpPosLlh(hp(2000, 0.00001)),
    ];
    for message in messages {
        app.entry_mut().model.apply(Event::Message(message, now));
    }
    app.entry_mut().model.apply(Event::Stats(StreamStats {
        bytes_read: 1000,
        reader: ReaderStats::default(),
        dropped_events: 0,
        recorded_bytes: 500,
    }));
    app.entry_mut()
        .model
        .apply(Event::RecordingStarted(PathBuf::from("a.ubx")));
    app
}

/// Draws every view for `FRAMES` frames. Returns the last frame of each view with its
/// title. The window must not open a session and must not change its status.
pub(super) fn draw_every_view(app: &mut App) -> Vec<(&'static str, Drawn)> {
    // The context of the app, as in the program: a lock call on it inside `draw` is seen.
    let ctx = app.ctx.clone();
    let status = app.entry().model.status.clone();
    let mut drawn = Vec::new();
    for (view, title) in View::ALL {
        app.view = view;
        let mut last = None;
        let mut accesskit = false;
        for _ in 0..FRAMES {
            let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
            accesskit |= drawn.accesskit;
            last = Some(drawn);
        }
        let mut last: Drawn = last.expect("FRAMES is not zero");
        last.accesskit = accesskit;
        for (_, other) in View::ALL {
            assert!(last.has(other), "the tab {other} is not drawn in {title}");
        }
        drawn.push((title, last));
    }
    assert!(!app.entry().has_session(), "drawing opened a session");
    assert_eq!(
        app.entry().model.status,
        status,
        "drawing changed the status"
    );
    assert!(
        app.entry_mut().model.take_outbox().is_empty(),
        "drawing queued a request"
    );
    drawn
}

fn view<'a>(drawn: &'a [(&'static str, Drawn)], title: &str) -> &'a Drawn {
    &drawn
        .iter()
        .find(|(name, _)| *name == title)
        .expect("every view is drawn")
        .1
}

#[test]
fn every_view_draws_before_any_data() {
    let mut app = App::offline();
    let drawn = draw_every_view(&mut app);
    assert_eq!(drawn.len(), View::ALL.len());
    assert!(view(&drawn, "Map").has("Made with Natural Earth"));
    assert!(view(&drawn, "Fix and sky").has("No NAV-PVT yet"));
    assert!(view(&drawn, "Fix and sky").has("No NAV-SAT yet"));
    assert!(view(&drawn, "Signals").has("No NAV-SIG yet"));
    assert!(view(&drawn, "Dashboard").has("Horizontal position"));
    assert!(view(&drawn, "Device").has("No MON-VER yet"));
    assert!(view(&drawn, "Device").has("No MON-RF yet"));
    assert!(view(&drawn, "Configuration").has("Read all layers"));
    assert!(view(&drawn, "Messages").has("No data yet"));
    assert_eq!(app.entry().model.status, STATUS_NOT_CONNECTED);
    for (title, drawn) in &drawn {
        assert!(drawn.has("\nLayers\n"), "{title}");
        assert!(
            drawn.has("Open a solution file, or connect a receiver."),
            "{title}"
        );
    }
}

/// [`window_with_data`] with two solutions of rtklib2, 2e-5 deg apart in latitude.
pub(super) fn window_with_two_tracks() -> App {
    let mut app = window_with_data();
    app.entry_mut().spp_switch.set(true, false);
    app.entry_mut().model.start_spp(SppRun::test(1));
    let events = vec![
        solved(1.0, ecef(0.0, 0.0, 10.0)),
        solved(2.0, ecef(2e-5, 0.0, 10.0)),
    ];
    app.entry_mut()
        .model
        .apply(Event::Spp(update(1, events, Instant::now())));
    app
}

// The receiver points lie at latitude 0 and 1e-5 deg, so each is 0.55 m from their mean;
// those of rtklib2 are 2e-5 deg apart, 1.11 m from their mean (1 deg of latitude is
// 110,574 m at the equator).
fn assert_two_tracks(drawn: &[(&'static str, Drawn)], title: &str) {
    for (view, drawn) in drawn {
        for text in [title, "\nRaw\n", "Processed", "0.55 m", "1.11 m"] {
            assert!(drawn.has(text), "{view}: {text}: {}", drawn.text);
        }
    }
}

#[test]
fn every_view_lists_the_two_tracks_in_both_themes_and_after_the_end() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut app = window_with_two_tracks();
        app.ctx.set_theme(theme);
        assert_two_tracks(&draw_every_view(&mut app), "\nReceiver\nlive\n");
        app.entry_mut()
            .model
            .apply(Event::Disconnected("Disconnected: gone".to_owned()));
        assert_two_tracks(&draw_every_view(&mut app), "\nReceiver\nnot connected\n");
    }
}

// The pictures of the guide rest on a left panel of 237 points.
#[test]
fn the_left_panel_keeps_its_width_with_tracks() {
    let mut app = window_with_two_tracks();
    let ctx = app.ctx.clone();
    let size = egui::vec2(1180.0, 727.0);
    let mut panel_rect = egui::Rect::NOTHING;
    for _ in 0..4 {
        frame_of(&ctx, size, Vec::new(), |ui| {
            app.draw(ui);
            let id = ui.scope_id().with("connection");
            if let Some(panel) = egui::containers::panel::PanelState::load(ui, id) {
                panel_rect = panel.outer_rect;
            }
        });
    }
    assert_eq!(panel_rect.width().round(), 237.0);
    // The panel has a fixed width, so its edge offers no resize cursor.
    let edge = egui::Event::PointerMoved(panel_rect.right_center());
    let mut cursor = egui::CursorIcon::Default;
    for events in [vec![edge], Vec::new(), Vec::new()] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        cursor = output.platform_output.cursor_icon;
    }
    assert_eq!(cursor, egui::CursorIcon::Default);
}

/// The centre of the first drawn text that equals `text` in one frame of `app`.
pub(super) fn place_of(app: &mut App, text: &str) -> egui::Pos2 {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::epaint::Shape::Text(shape) if shape.galley.text() == text => {
                Some(shape.visual_bounding_rect().center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{text} is not drawn"))
}

#[test]
fn the_pointer_on_a_row_shows_the_points_of_its_track() {
    let mut app = window_with_two_tracks();
    let ctx = app.ctx.clone();
    ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    place_of(&mut app, "Processed");
    let row = place_of(&mut app, "Processed");
    let mut drawn = frame(&ctx, vec![egui::Event::PointerMoved(row)], |ui| {
        app.draw(ui)
    });
    for _ in 0..FRAMES {
        drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    }
    assert!(drawn.has("2 points\n"), "{}", drawn.text);
    assert!(drawn.has("GPST\nsingle 2"), "{}", drawn.text);
}

// A low window scrolls its left panel down to the list. At 600 points the whole panel
// fits; at 300 points the list is below the edge until the wheel moves.
#[test]
fn a_low_window_scrolls_to_the_list_of_tracks() {
    for (height, hidden_before) in [(600.0, false), (300.0, true)] {
        let size = egui::vec2(800.0, height);
        let mut app = window_with_two_tracks();
        let ctx = app.ctx.clone();
        let pointer = egui::Event::PointerMoved(egui::pos2(100.0, 150.0));
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        let first = frame_of(&ctx, size, vec![pointer.clone()], |ui| app.draw(ui));
        assert_eq!(first.has("horizontal distance"), !hidden_before, "{height}");
        let mut last = frame_of(&ctx, size, vec![pointer, wheel], |ui| app.draw(ui));
        // The scroll is smoothed over several frames.
        for _ in 0..60 {
            last = frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui));
        }
        assert!(last.has("\nLayers\n"), "{}", last.text);
        assert!(last.has("horizontal distance"), "{}", last.text);
    }
}

/// What the views draw for the made-up data of `window_with_data`.
fn assert_views_with_data(drawn: &[(&'static str, Drawn)]) {
    let receiver = view(drawn, "Fix and sky");
    assert!(!receiver.has("No NAV-PVT yet"));
    assert!(receiver.has("G05"));
    assert!(view(drawn, "Signals").has("G05"));
    assert!(!view(drawn, "Signals").has("No NAV-SIG yet"));
    assert!(view(drawn, "Device").has("ZED-F9P"));
    assert!(view(drawn, "Messages").has("NAV-PVT"));
    // The Configuration view holds a RAM read: it draws the number fields.
    assert!(view(drawn, "Configuration").has(READ_RATE_TEXT));
}

#[test]
fn every_view_draws_with_made_up_data() {
    let mut app = window_with_data();
    assert!(app.entry().model.status.starts_with("Recording to"));
    let drawn = draw_every_view(&mut app);
    assert_views_with_data(&drawn);
    // AccessKit is off by default: no frame makes an update (the tests with AccessKit
    // on assert the opposite).
    assert!(drawn.iter().all(|(_, view)| !view.accesskit));
}

#[test]
fn every_view_draws_after_the_connection_ended() {
    let mut app = window_with_data();
    assert!(
        app.entry_mut()
            .model
            .apply(Event::Disconnected("x".to_owned()))
    );
    app.entry_mut().model.mark_ended(Instant::now());
    assert!(app.entry().model.has_ended());
    let drawn = draw_every_view(&mut app);
    assert_eq!(app.entry().model.status, "x");
    assert!(view(&drawn, "Fix and sky").has("G05"));
    assert!(view(&drawn, "Messages").has("NAV-PVT"));
    assert!(view(&drawn, "Configuration").has(READ_RATE_TEXT));
}

// ---- frames with AccessKit on ------------------------------------------------------

// eframe turns AccessKit on when an assistive client asks for the tree
// (`eframe-0.38.0/src/native/winit_integration.rs:203-204`). `Context::enable_accesskit`
// (`egui-0.38.0/src/context.rs:4270`) does the same without a window. `FullOutput`
// holds the update in `platform_output.accesskit_update` (`data/output.rs:185`; the
// `accesskit` crate is a dependency of egui 0.38.0 with no feature switch).

#[test]
fn every_view_draws_with_accesskit_on() {
    let mut app = window_with_data();
    app.ctx.enable_accesskit();
    let drawn = draw_every_view(&mut app);
    assert_views_with_data(&drawn);
    for (title, view) in &drawn {
        assert!(view.accesskit, "no AccessKit update in the view {title}");
    }
}

#[test]
fn the_configuration_screen_and_every_dialog_draw_with_accesskit_on() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut model = ram_model();
    let drawn = draw_config(&ctx, &mut model, true);
    assert!(drawn.has(READ_RATE_TEXT));
    assert!(drawn.accesskit, "no AccessKit update for the screen");
    let mut tags = TagIssuer::default();
    let mut dialogs = Vec::new();
    let mut flash = ram_model();
    assert_eq!(flash.set_number_text(keys::RATE_MEAS.id, "0.2"), Ok(()));
    flash.choose_flash(true);
    assert!(flash.press_write(&mut tags).is_empty(), "Flash asks first");
    dialogs.push(flash);
    let mut defaults = ram_model();
    defaults.ask_defaults();
    defaults.set_defaults_layers(true, true);
    dialogs.push(defaults);
    for kind in [
        ResetKind::Hot,
        ResetKind::Warm,
        ResetKind::Cold,
        ResetKind::Restart,
    ] {
        let mut reset = ram_model();
        reset.ask_reset(kind);
        dialogs.push(reset);
    }
    for mut model in dialogs {
        let drawn = draw_config(&ctx, &mut model, true);
        assert_dialog_drawn(&drawn, &model);
        assert!(drawn.accesskit, "no AccessKit update for a dialog");
    }
}

// ---- the view "rtklib2" -------------------------------------------------------------

// The states of the view. Each is drawn with AccessKit on for `FRAMES` frames with
// made-up data. The app has no session, queues no request and keeps its status text; a
// frame with no input never changes the switch.

/// A window on the view "rtklib2": the switch is `on`; with `connected` a port is
/// taken as open (the model only) and a run exists.
fn spp_app(on: bool, connected: bool) -> App {
    let mut app = App::offline();
    app.view = View::Rtklib2;
    assert!(
        app.entry_mut().spp_switch.set(on, false).is_empty(),
        "no session: no step"
    );
    assert_eq!(app.entry().spp_switch.is_on(), on);
    if connected {
        app.entry_mut()
            .model
            .begin_connect("/dev/x", TagIssuer::default(), &[]);
        app.entry_mut().model.apply(Event::Opened);
        app.entry_mut().model.spp.start(SppRun::test(1));
    }
    app
}

/// The made-up NAV-PVT of the pair: iTOW 1000 ms, latitude 0.
fn spp_fix(at: Instant) -> Event {
    Event::Message(Decoded::NavPvt(Box::new(pvt(1000, 0.0))), at)
}

/// A solution at latitude 1e-5 deg, longitude 0, height 10 m, at 1.0 s of the week.
fn spp_solution(at: Instant, store: StoreSummary) -> Event {
    let mut update = update(1, vec![solved(1.0, ecef(1e-5, 0.0, 10.0))], at);
    update.store = store;
    Event::Spp(update)
}

/// A store with the largest count of each listed system (the PRN ranges of
/// `crates/rtklib2-core/src/sat.rs`; NavIC and SBAS give no live record).
fn five_system_store() -> StoreSummary {
    StoreSummary {
        systems: vec![
            (System::Gps, 32),
            (System::Glonass, 27),
            (System::Galileo, 36),
            (System::Qzss, 10),
            (System::BeiDou, 50),
        ],
        klobuchar: true,
    }
}

fn gps_store() -> StoreSummary {
    StoreSummary {
        systems: vec![(System::Gps, 9)],
        klobuchar: true,
    }
}

/// Draws the view for `FRAMES` frames with AccessKit on. Returns the last frame.
fn draw_spp(app: &mut App) -> Drawn {
    app.ctx.enable_accesskit();
    let ctx = app.ctx.clone();
    let status = app.entry().model.status.clone();
    let boxes = (
        app.entry().spp_switch.is_on(),
        app.entry().spp_switch.is_weighted(),
    );
    let mut accesskit = false;
    let mut last = None;
    for _ in 0..FRAMES {
        let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
        accesskit |= drawn.accesskit;
        last = Some(drawn);
    }
    let mut last: Drawn = last.expect("FRAMES is not zero");
    assert!(accesskit, "no AccessKit update");
    last.accesskit = accesskit;
    assert!(last.has("rtklib2 SPP"), "the switch is not drawn");
    assert!(!app.entry().has_session(), "drawing opened a session");
    // The outbox cannot see an SPP request (it goes through `queue_automatic`, which does
    // nothing without a session); the guard against a step of the SPP switch is the
    // unchanged switch, checked below.
    assert!(
        app.entry_mut().model.take_outbox().is_empty(),
        "drawing queued a request"
    );
    assert_eq!(
        app.entry().model.status,
        status,
        "drawing changed the status"
    );
    assert_eq!(
        (
            app.entry().spp_switch.is_on(),
            app.entry().spp_switch.is_weighted()
        ),
        boxes,
        "drawing changed a box"
    );
    last
}

#[test]
fn the_rtklib2_view_draws_with_the_switch_off() {
    let mut app = spp_app(false, false);
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("rtklib2 SPP is off."));
    assert!(!drawn.has("rtklib2 minus receiver"), "no plot while off");
}

#[test]
fn the_rtklib2_view_draws_with_the_switch_on_and_no_port() {
    let mut app = spp_app(true, false);
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("rtklib2 SPP is on. It starts when a port is open."));
    // An epoch of an earlier connection is kept: the text still says that no port is
    // open, the rows stay.
    let mut app = spp_app(true, false);
    app.entry_mut().model.spp.start(SppRun::test(1));
    app.entry_mut()
        .model
        .apply(spp_solution(Instant::now(), gps_store()));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("rtklib2 SPP is on. It starts when a port is open."));
    assert!(!drawn.has("Solution"), "no state text of a live run");
    assert!(drawn.has("1 with a solution, 0 without, 0 paired"));
}

#[test]
fn the_rtklib2_view_draws_while_it_waits_for_rawx() {
    let mut app = spp_app(true, true);
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("Waiting for RXM-RAWX"));
    assert!(drawn.has("ephemerides: none"));
    assert!(drawn.has("rtklib2 minus receiver"), "the plot is drawn");
}

#[test]
fn the_rtklib2_view_draws_while_it_waits_for_ephemerides() {
    let mut app = spp_app(true, true);
    let at = Instant::now();
    app.entry_mut().model.apply(Event::Spp(update(
        1,
        vec![failed(1.0, rtklib2_core::Error::NoObservations)],
        at,
    )));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("Waiting for ephemerides (RXM-SFRBX)"));
    assert!(drawn.has("0 with a solution, 1 without, 0 paired"));
}

#[test]
fn the_rtklib2_view_draws_the_reason_of_an_error() {
    let mut app = spp_app(true, true);
    let mut event = update(
        1,
        vec![failed(
            1.0,
            rtklib2_core::Error::TooFewSatellites { used: 3 },
        )],
        Instant::now(),
    );
    event.store = gps_store();
    app.entry_mut().model.apply(Event::Spp(event));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("No solution: too few satellites: 3 used"));
    assert!(drawn.has("ephemerides: GPS 9"));
}

#[test]
fn the_rtklib2_view_draws_a_solution_with_a_pair() {
    let mut app = spp_app(true, true);
    let at = Instant::now();
    app.entry_mut().model.apply(spp_fix(at));
    app.entry_mut().model.apply(spp_solution(at, gps_store()));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("Solution"));
    // The point is 1e-5 deg north of the receiver: 1.1057 m (test
    // `difference_of_a_point_north_at_the_equator` of `compare.rs`).
    assert!(drawn.has("N 1.106 m"), "{}", drawn.text);
    assert!(drawn.has("rtklib2 minus receiver"));
    assert!(drawn.has("1 with a solution, 0 without, 1 paired"));
    assert_eq!(app.entry().model.history.differences(at).count(), 1);
}

// A change of the weight keeps the old points under a mark; the values of the title are
// those of the pair of the new run, which comes 1 ms after the click.
#[test]
fn the_rtklib2_view_draws_a_mark_at_a_change_of_the_weight() {
    let mut app = spp_app(true, true);
    let at = Instant::now();
    app.entry_mut().model.apply(spp_fix(at));
    app.entry_mut().model.apply(spp_solution(at, gps_store()));
    let steps = app.entry_mut().spp_switch.set_weight(false, true);
    app.entry_mut().do_spp_steps(steps);
    let run = app.entry().model.spp.run().expect("a run");
    let later = Instant::now() + Duration::from_millis(1);
    app.entry_mut().model.apply(spp_fix(later));
    let mut new = update(1, vec![solved(1.0, ecef(1e-5, 0.0, 10.0))], later);
    new.run = run;
    app.entry_mut().model.apply(Event::Spp(new));
    assert_eq!(app.entry().model.history.differences(later).count(), 2);
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("weight off"), "{}", drawn.text);
    assert!(drawn.has("rtklib2 minus receiver: H"), "{}", drawn.text);
    assert!(!drawn.has("weight on"), "{}", drawn.text);
}

// Four changes 1 s apart lie on about one place of a plot of 10 minutes: three labels
// have a row, the oldest has none.
#[test]
fn close_marks_of_the_rtklib2_view_get_three_labels_in_both_themes() {
    let base = Instant::now()
        .checked_sub(Duration::from_secs(10))
        .expect("the clock is older than 10 s");
    let difference = crate::compare::Difference {
        east: 1.0,
        north: 1.0,
        up: 1.0,
    };
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for size in [SCREEN, egui::vec2(800.0, 500.0)] {
            let mut app = spp_app(true, true);
            app.ctx.set_theme(theme);
            for second in 0..5 {
                let at = base + Duration::from_secs(second);
                app.entry_mut()
                    .model
                    .history
                    .push_difference(at, difference);
                if second < 4 {
                    let click = at + Duration::from_millis(500);
                    app.entry_mut()
                        .model
                        .history
                        .mark_weight(click, second % 2 == 1);
                }
            }
            let ctx = app.ctx.clone();
            let mut text = String::new();
            for _ in 0..FRAMES {
                text = frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui)).text;
            }
            let labels = text
                .lines()
                .filter(|line| ["weight on", "weight off"].contains(line))
                .count();
            assert_eq!(labels, 3, "{theme:?} {size}: {text}");
        }
    }
}

#[test]
fn the_rtklib2_view_draws_terminal_causes_and_the_off_on_restart() {
    use rtklib2_core::ephemeris::LiveNavigationError;
    use rtklib2_stream::session::SessionEvent;
    let satellite = "G01".parse().unwrap();
    for (error, reason) in [
        (
            LiveNavigationError::MissingHistory { satellite },
            "epoch needs discarded navigation history",
        ),
        (
            LiveNavigationError::HistoryFull { satellite },
            "live navigation history is full",
        ),
    ] {
        let mut app = spp_app(true, true);
        let at = Instant::now();
        app.entry_mut().model.apply(spp_fix(at));
        app.entry_mut().model.apply(spp_solution(at, gps_store()));
        assert_eq!(app.entry().model.history.differences(at).count(), 1);
        app.entry_mut().model.apply(Event::Spp(update(
            1,
            vec![SessionEvent::Stopped { error }],
            at,
        )));
        let drawn = draw_spp(&mut app);
        assert!(drawn.has("Calculation stopped:"));
        assert!(drawn.has(reason));
        assert!(drawn.has("Turn rtklib2 SPP off, then on to start a new run."));
        assert!(!drawn.has("N 1.106 m"));
        assert!(!drawn.has("rtklib2 minus receiver"));
        assert!(!drawn.has("Solution"));
        let steps = app.entry_mut().spp_switch.set(false, true);
        app.entry_mut().do_spp_steps(steps);
        assert!(draw_spp(&mut app).has("rtklib2 SPP is off."));
        let steps = app.entry_mut().spp_switch.set(true, true);
        app.entry_mut().do_spp_steps(steps);
        assert!(draw_spp(&mut app).has("Waiting for RXM-RAWX"));
        assert_eq!(app.entry().model.spp.stopped(), None);
        assert!(app.entry().model.spp.newest().is_none());
    }
}

#[test]
fn the_rtklib2_view_draws_a_solution_without_a_pair() {
    let mut app = spp_app(true, true);
    app.entry_mut()
        .model
        .apply(spp_solution(Instant::now(), gps_store()));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("Solution"));
    assert!(drawn.has("No NAV-PVT with gnssFixOK within 12.5 ms of this epoch"));
    assert!(
        drawn.has("no pair yet"),
        "the plot says that no pair exists"
    );
}

// The values of a solution with a pair that arrived 4 s ago are stale: the view
// says grey, and the texts are still drawn.
#[test]
fn the_rtklib2_view_draws_stale_values() {
    let mut app = spp_app(true, true);
    let old = Instant::now()
        .checked_sub(Duration::from_secs(4))
        .expect("the clock is older than 4 s");
    app.entry_mut().model.apply(spp_fix(old));
    app.entry_mut().model.apply(spp_solution(old, gps_store()));
    let view = crate::panels::rtklib2::spp_view(
        &app.entry().model.spp,
        &app.entry().spp_switch,
        true,
        Instant::now(),
    );
    assert!(
        view.grey,
        "premise: the values are older than the stale limit"
    );
    assert!(!app.entry().model.spp.any_fresh(Instant::now()));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("N 1.106 m"));
    assert!(drawn.has("rtklib2 minus receiver"));
}

// The longest texts of the view: the option text of five systems, the store of five
// systems and an error text.
#[test]
fn the_rtklib2_view_draws_the_longest_texts() {
    let mut app = spp_app(true, true);
    let mut event = update(
        1,
        vec![failed(
            1.0,
            rtklib2_core::Error::TooFewSatellites { used: 3 },
        )],
        Instant::now(),
    );
    event.store = five_system_store();
    app.entry_mut().model.apply(Event::Spp(event));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("GPS, GLONASS, Galileo, QZSS, BeiDou, elevation mask 15 deg, RAIM off, "));
    assert!(drawn.has("ephemerides: GPS 32, GLONASS 27, Galileo 36, QZSS 10, BeiDou 50"));
    assert!(drawn.has("Klobuchar: yes"));
    assert!(drawn.has("No solution: too few satellites: 3 used"));
}

// The row "other systems" of a solution. The option text also holds the same names, so
// the whole galley (name and value, each followed by a newline) shows the row.
#[test]
fn the_rtklib2_view_draws_the_other_systems_of_a_solution() {
    let mut app = spp_app(true, true);
    let order = [
        System::Glonass,
        System::Galileo,
        System::BeiDou,
        System::Qzss,
    ];
    let mut event = update(
        1,
        vec![solved_with_offsets(1.0, ecef(1e-5, 0.0, 10.0), &order)],
        Instant::now(),
    );
    event.store = five_system_store();
    app.entry_mut().model.apply(Event::Spp(event));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("Solution"));
    assert!(drawn.has("\nother systems\n"));
    assert!(drawn.has("\nGLONASS, Galileo, QZSS, BeiDou\n"));
}

// A solution that used no other system.
#[test]
fn the_rtklib2_view_draws_a_solution_with_no_other_system() {
    let mut app = spp_app(true, true);
    app.entry_mut()
        .model
        .apply(spp_solution(Instant::now(), gps_store()));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("\nother systems\n"));
    assert!(drawn.has("\nnone\n"));
}

// A click on a box changes that box only. Without a port no run starts and nothing is
// queued.
#[test]
fn a_click_on_a_box_of_the_live_view_changes_that_box_only() {
    for label in ["rtklib2 SPP", "Weight by signal strength"] {
        let mut app = spp_app(false, false);
        let ctx = app.ctx.clone();
        let before = (
            app.entry().spp_switch.is_on(),
            app.entry().spp_switch.is_weighted(),
        );
        place_of(&mut app, label);
        let at = place_of(&mut app, label);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(at), button(true)],
            vec![button(false)],
        ] {
            frame(&ctx, events, |ui| app.draw(ui));
        }
        let weight_box = label != "rtklib2 SPP";
        let expected = (before.0 != !weight_box, before.1 != weight_box);
        let after = (
            app.entry().spp_switch.is_on(),
            app.entry().spp_switch.is_weighted(),
        );
        assert_eq!(after, expected, "{label}");
        assert_eq!(app.entry().model.spp.run(), None, "{label}");
        assert!(app.entry_mut().model.take_outbox().is_empty(), "{label}");
    }
}

/// The boxes, the options text and the state text of the view lie inside their clip
/// rectangle and inside the window of 800 x 500 points, in both themes.
#[test]
fn the_rtklib2_view_shows_the_weight_inside_a_small_window() {
    let size = egui::vec2(800.0, 500.0);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for weighted in [false, true] {
            let mut app = spp_app(true, true);
            app.ctx.set_theme(theme);
            app.entry_mut().spp_switch.set_weight(weighted, false);
            app.entry_mut()
                .model
                .spp
                .start(SppRun::test_with(1, weighted));
            let ctx = app.ctx.clone();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..egui::RawInput::default()
            };
            let mut shown = Vec::new();
            for _ in 0..FRAMES {
                let mut output = ctx.run_ui(input.clone(), |ui| app.draw(ui));
                output.textures_delta.clear();
                shown = output.shapes;
            }
            let end = if weighted {
                "weight by elevation and signal strength (0.01 m at 52 dB-Hz)"
            } else {
                "RAIM off, weight by elevation"
            };
            for part in [
                "rtklib2 SPP",
                "Weight by signal strength",
                end,
                "Waiting for RXM-RAWX",
            ] {
                let (rect, clip) = shown
                    .iter()
                    .find_map(|clipped| match &clipped.shape {
                        egui::epaint::Shape::Text(text) if text.galley.text().contains(part) => {
                            Some((text.visual_bounding_rect(), clipped.clip_rect))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("{part} is not drawn"));
                let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                assert!(clip.contains_rect(rect), "{part}: {rect:?} {clip:?}");
                assert!(window.contains_rect(rect), "{part}: {rect:?}");
            }
        }
    }
}

/// The clip rectangles and shapes of one frame of `app` in a window of `size`.
fn clipped_of(
    app: &mut App,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> Vec<egui::epaint::ClippedShape> {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    output.shapes
}

/// The texts of a frame with their rectangle and their clip rectangle. An empty text,
/// as of a field with nothing in it, has nothing to see and no rectangle: it is left out.
fn placed_texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, egui::Rect, egui::Rect)> {
    shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if !text.galley.text().is_empty() => Some((
                text.galley.text().to_owned(),
                text.visual_bounding_rect(),
                clipped.clip_rect,
            )),
            _ => None,
        })
        .collect()
}

/// The text that `wanted` picks lies whole in its clip rectangle and in the window.
fn assert_in_view(
    texts: &[(String, egui::Rect, egui::Rect)],
    size: egui::Vec2,
    wanted: impl Fn(&str) -> bool,
    name: &str,
) {
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let (_, rect, clip) = texts
        .iter()
        .find(|(text, ..)| wanted(text))
        .unwrap_or_else(|| panic!("{name} is not drawn"));
    assert!(clip.contains_rect(*rect), "{name}: {rect:?} {clip:?}");
    assert!(window.contains_rect(*rect), "{name}: {rect:?}");
}

/// The view "rtklib2" with a solution, a pair, 600 s of differences and three marks of
/// the weight, the newest 100 s old.
fn long_difference_view() -> App {
    let mut app = spp_app(true, true);
    let now = Instant::now();
    let ago = |s| {
        now.checked_sub(Duration::from_secs(s))
            .expect("the clock is older than 600 s")
    };
    let difference = crate::compare::Difference {
        east: 1.0,
        north: 1.0,
        up: 1.0,
    };
    for age in (1..600).rev() {
        app.entry_mut()
            .model
            .history
            .push_difference(ago(age), difference);
    }
    for (age, on) in [(300, false), (280, false), (100, true)] {
        app.entry_mut().model.history.mark_weight(ago(age), on);
    }
    app.entry_mut().model.apply(spp_fix(now));
    app.entry_mut()
        .model
        .apply(spp_solution(now, five_system_store()));
    app
}

/// The plot of the view "rtklib2" lies whole in view: title, legend, label and line of the
/// newest mark, and the name of the time axis.
fn assert_plot_in_view(app: &mut App, shapes: &[egui::epaint::ClippedShape], size: egui::Vec2) {
    let texts = placed_texts(shapes);
    let title = |text: &str| text.starts_with("rtklib2 minus receiver: H");
    assert_in_view(&texts, size, title, "title");
    for name in ["H", "U", "weight on", "s before now"] {
        assert_in_view(&texts, size, |text| text == name, name);
    }
    let color = app.ctx.global_style().visuals.text_color();
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let mut lines = Vec::new();
    for clipped in shapes {
        let mut painted = Vec::new();
        paths(&clipped.shape, &mut painted);
        lines.extend(
            painted
                .into_iter()
                .filter(|(p, _, c)| *c == color && p.len() == 2 && p[0].x == p[1].x)
                .map(|(p, ..)| (p, clipped.clip_rect)),
        );
    }
    let (points, clip) = lines
        .iter()
        .max_by(|a, b| a.0[0].x.total_cmp(&b.0[0].x))
        .expect("the line of a mark");
    for point in points {
        assert!(window.contains(*point), "newest mark: {point:?}");
        assert!(clip.contains(*point), "newest mark: {point:?} {clip:?}");
    }
}

// A low window: each text ends left of the right edge, and the wheel brings the whole
// plot into view.
#[test]
fn a_low_window_keeps_the_difference_view_inside_and_scrolls_to_the_plot() {
    let size = egui::vec2(800.0, 500.0);
    let themes = [egui::Theme::Light, egui::Theme::Dark];
    // A computer with no serial port and one with a receiver.
    let cases = themes
        .into_iter()
        .flat_map(|theme| [&[][..], &[MADE_UP_PORT]].map(|ports| (theme, ports)));
    for (theme, ports) in cases {
        let mut app = long_difference_view();
        app.connection = ConnectionPanel::offline(ports);
        app.ctx.set_theme(theme);
        clipped_of(&mut app, size, Vec::new());
        let shapes = clipped_of(&mut app, size, Vec::new());
        for (text, rect, _) in placed_texts(&shapes) {
            assert!(rect.right() <= size.x, "{theme:?} {text}: {rect:?}");
        }
        let pointer = egui::Event::PointerMoved(egui::pos2(500.0, 150.0));
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -4000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        clipped_of(&mut app, size, vec![pointer.clone(), wheel]);
        // The scroll is smoothed over several frames.
        for _ in 0..60 {
            clipped_of(&mut app, size, Vec::new());
        }
        clipped_of(&mut app, size, vec![egui::Event::PointerGone]);
        let shapes = clipped_of(&mut app, size, Vec::new());
        assert_plot_in_view(&mut app, &shapes, size);
    }
}

// A wide window: each value of the rows stays on one line and the plot is in view.
#[test]
fn a_wide_window_shows_each_value_of_the_difference_view_on_one_line() {
    let mut app = long_difference_view();
    clipped_of(&mut app, SCREEN, Vec::new());
    let shapes = clipped_of(&mut app, SCREEN, Vec::new());
    let view = crate::panels::rtklib2::spp_view(
        &app.entry().model.spp,
        &app.entry().spp_switch,
        true,
        Instant::now(),
    );
    assert!(!view.rows.is_empty());
    for (name, value) in &view.rows {
        let lines = shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == value => {
                    Some(text.galley.rows.len())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{name} is not drawn"));
        assert_eq!(lines, 1, "{name}: {value}");
    }
    assert_plot_in_view(&mut app, &shapes, SCREEN);
}

// ---- the view Map --------------------------------------------------------------------

/// A window on the view Map with the camera over `lat`, `lon` (deg), `width_m` wide.
pub(super) fn map_window(lat: f64, lon: f64, width_m: f64) -> App {
    let mut app = App::offline();
    app.view = View::Map;
    app.entry_mut().spp_switch.set(true, false);
    app.map.camera = Some(Camera {
        lat: lat.to_radians(),
        lon: lon.to_radians(),
        width_m,
    });
    app
}

#[test]
fn the_map_draws_in_both_themes_from_far_to_near() {
    let states = [
        (20.0, 10.0, 17_000_000.0),
        (90.0, 0.0, 17_000_000.0),
        (-90.0, 0.0, 6_000_000.0),
        (-20.0, 180.0, 9_000_000.0),
        (48.0, 11.0, 1_000_000.0),
        (48.0, 11.0, 60_000.0),
        (-10.0, -20.0, 20.0),
        (-10.0, -20.0, 0.5),
        (0.0, 0.0, 250_000_000.0),
    ];
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for (lat, lon, width) in states {
            let mut app = map_window(lat, lon, width);
            app.ctx.set_theme(theme);
            let ctx = app.ctx.clone();
            let mut drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
            for _ in 1..FRAMES {
                drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
            }
            for part in ["Whole Earth", "\n+\n", "\n-\n"] {
                assert!(drawn.has(part), "{lat} {lon} {width}: {part}");
            }
            let far = width >= 60_000.0;
            assert_eq!(drawn.has("Made with Natural Earth"), far, "{width}");
            assert_eq!(
                drawn.has("The built-in map has no detail here."),
                !far,
                "{width}"
            );
            assert!(!drawn.has("cannot be read"), "{width}");
            // At 60 km the grid is drawn over the fading map; at 1,000 km there is none.
            if width == 60_000.0 {
                assert!(drawn.has("Grid 5 km."), "{}", drawn.text);
            }
            if width == 1_000_000.0 {
                assert!(!drawn.has("Grid "), "{}", drawn.text);
            }
            assert!(!app.entry().has_session() && app.entry_mut().model.take_outbox().is_empty());
        }
    }
    let mut app = map_window(-10.0, -20.0, 20.0);
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    // 1,000 points and less show 20 m: 60 points are over a metre, so the step is 2 m.
    assert!(drawn.has("Grid 2 m."), "{}", drawn.text);
}

// Views that hold much coast and river. Each is made twice: the second time the fonts
// and the map are loaded.
#[test]
fn heavy_views_stay_within_the_vertices_of_one_frame() {
    let states = [
        (20.0, 10.0, 17_000_000.0),
        (60.0, 120.0, 17_000_000.0),
        (80.0, 0.0, 12_000_000.0),
        (80.0, 0.0, 8_900_000.0),
        (70.0, -60.0, 5_900_000.0),
    ];
    for (lat, lon, width) in states {
        let mut app = map_window(lat, lon, width);
        let ctx = app.ctx.clone();
        let camera = app.map.camera;
        let mut vertices = 0;
        for _ in 0..FRAMES {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
                ..egui::RawInput::default()
            };
            // A new state each time, so that the shapes are made again.
            app.map = MapView::default();
            app.map.camera = camera;
            let start = Instant::now();
            let mut output = ctx.run_ui(input, |ui| app.draw(ui));
            let made = start.elapsed();
            output.textures_delta.clear();
            let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
            vertices = primitives
                .iter()
                .map(|p| match &p.primitive {
                    egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.len(),
                    _ => 0,
                })
                .sum::<usize>();
            println!(
                "{lat} {lon} {width}: {vertices} vertices; {made:?} to make, {:?} in all",
                start.elapsed()
            );
        }
        assert!(vertices <= 150_000, "{lat} {lon} {width}: {vertices}");
    }
}

// A name that would be cut by the edge of the view or reach into space is left out, and
// so is a city on the far side.
#[test]
fn a_city_name_is_drawn_whole_or_not_at_all() {
    type State = (
        f64,
        f64,
        f64,
        &'static [&'static str],
        &'static [&'static str],
    );
    let states: [State; 2] = [
        (
            20.0,
            10.0,
            17_000_000.0,
            &["Cairo", "New York"],
            &["Kolkata", "Mumbai", "Sydney", "Tokyo", "Los Angeles"],
        ),
        (38.7, -9.1, 2_000_000.0, &["Lisbon"], &["Barcelona"]),
    ];
    for (lat, lon, width, drawn_names, left_out) in states {
        let mut app = map_window(lat, lon, width);
        let ctx = app.ctx.clone();
        let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
        for name in drawn_names {
            assert!(drawn.has(name), "{name}: {}", drawn.text);
        }
        for name in left_out {
            assert!(!drawn.has(name), "{name}: {}", drawn.text);
        }
    }
}

/// One frame of `app` with `events`.
pub(super) fn map_frame(app: &mut App, events: Vec<egui::Event>) {
    let ctx = app.ctx.clone();
    frame(&ctx, events, |ui| app.draw(ui));
}

/// The projection of the map of the last frame, in the rectangle that it was drawn in.
fn map_projection(app: &App) -> Projection {
    let camera = app.map.camera.expect("a frame was drawn");
    Projection::new(camera, app.map.rect().expect("a frame was drawn"))
}

#[test]
fn a_drag_on_the_map_keeps_the_ground_point_under_the_pointer() {
    let mut app = map_window(20.0, 10.0, 17_000_000.0);
    map_frame(&mut app, Vec::new());
    let from = map_projection(&app).rect().center() + egui::vec2(-60.0, 30.0);
    let to = from + egui::vec2(80.0, -40.0);
    let grab = map_projection(&app).ground_at(from).expect("on the globe");
    let grab = geodetic_to_ecef(&grab).into_array();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let before = app.map.camera;
    map_frame(&mut app, vec![egui::Event::PointerMoved(from)]);
    map_frame(&mut app, vec![button(from, true)]);
    map_frame(&mut app, vec![egui::Event::PointerMoved(to)]);
    map_frame(&mut app, vec![button(to, false)]);
    assert_ne!(app.map.camera, before);
    let now = map_projection(&app).to_screen(grab).expect("seen");
    assert!(now.distance(to) < 0.02, "{now:?} {to:?}");
}

#[test]
fn the_wheel_zooms_at_the_pointer_and_the_buttons_at_the_middle() {
    let mut app = map_window(48.0, 11.0, 1_000_000.0);
    map_frame(&mut app, Vec::new());
    let pos = map_projection(&app).rect().center() + egui::vec2(200.0, 100.0);
    let ground = map_projection(&app).ground_at(pos).expect("on the globe");
    let ground = geodetic_to_ecef(&ground).into_array();
    map_frame(&mut app, vec![egui::Event::PointerMoved(pos)]);
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 240.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    map_frame(&mut app, vec![wheel]);
    // The scroll is smoothed over several frames.
    for _ in 0..60 {
        map_frame(&mut app, Vec::new());
    }
    // 240 points of wheel travel halve the width.
    let width = app.map.camera.expect("drawn").width_m;
    assert!((width / 500_000.0 - 1.0).abs() < 0.01, "{width}");
    let now = map_projection(&app).to_screen(ground).expect("seen");
    assert!(now.distance(pos) < 0.5, "{now:?} {pos:?}");

    for (text, factor) in [("+", 0.5), ("-", 2.0), ("Whole Earth", 0.0)] {
        let before = app.map.camera.expect("drawn");
        let at = place_of(&mut app, text);
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        map_frame(&mut app, vec![egui::Event::PointerMoved(at)]);
        map_frame(&mut app, vec![click(true)]);
        map_frame(&mut app, vec![click(false)]);
        let after = app.map.camera.expect("drawn");
        if factor > 0.0 {
            assert!(
                (after.width_m / before.width_m - factor).abs() < 1e-9,
                "{text}"
            );
        } else {
            assert_eq!((after.lat, after.lon), (before.lat, before.lon));
            assert!(after.width_m > 10_000_000.0, "{}", after.width_m);
        }
    }
}

#[test]
fn a_pinch_zooms_at_the_pointer() {
    let mut app = map_window(48.0, 11.0, 1_000_000.0);
    map_frame(&mut app, Vec::new());
    let pos = map_projection(&app).rect().center() + egui::vec2(200.0, 100.0);
    let ground = map_projection(&app).ground_at(pos).expect("on the globe");
    let ground = geodetic_to_ecef(&ground).into_array();
    map_frame(&mut app, vec![egui::Event::PointerMoved(pos)]);
    map_frame(&mut app, vec![egui::Event::Zoom(2.0)]);
    let width = app.map.camera.expect("drawn").width_m;
    assert!((width / 500_000.0 - 1.0).abs() < 1e-6, "{width}");
    let now = map_projection(&app).to_screen(ground).expect("seen");
    assert!(now.distance(pos) < 0.05, "{now:?} {pos:?}");
}

// There is no ground point to hold, so the globe turns by an angle for each point.
#[test]
fn a_drag_from_beside_the_globe_turns_it() {
    let mut app = map_window(20.0, 10.0, 17_000_000.0);
    map_frame(&mut app, Vec::new());
    let projection = map_projection(&app);
    let rect = projection.rect();
    let from = rect.left_top() + egui::vec2(30.0, 30.0);
    assert!(projection.ground_at(from).is_none());
    let to = from + egui::vec2(40.0, 20.0);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let before = app.map.camera.expect("drawn");
    map_frame(&mut app, vec![egui::Event::PointerMoved(from)]);
    map_frame(&mut app, vec![button(from, true)]);
    map_frame(&mut app, vec![egui::Event::PointerMoved(to)]);
    map_frame(&mut app, vec![button(to, false)]);
    let after = app.map.camera.expect("drawn");
    // The angle of one point at the target, on the equatorial radius of WGS84.
    let angle = 17_000_000.0 / f64::from(rect.width()) / 6_378_137.0;
    let turned = [after.lon - before.lon, after.lat - before.lat];
    for (got, expected) in turned.into_iter().zip([-40.0 * angle, 20.0 * angle]) {
        assert!((got / expected - 1.0).abs() < 0.01, "{got} {expected}");
    }
}

// The first time the map meets a track it goes there, once: neither new points nor a
// new connection move it after that. A user who moved the view first is left alone.
#[test]
fn the_map_goes_to_the_tracks_once() {
    let mut app = window_with_two_tracks();
    app.view = View::Map;
    map_frame(&mut app, Vec::new());
    let there = app.map.camera.expect("drawn");
    assert!(there.width_m < 100.0, "{there:?}");
    app.entry_mut().model.start_spp(SppRun::test(2));
    app.entry_mut().model.apply(Event::Spp(update(
        2,
        vec![solved(3.0, ecef(1.0, 1.0, 10.0))],
        Instant::now(),
    )));
    map_frame(&mut app, Vec::new());
    assert_eq!(app.map.camera, Some(there));
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    map_frame(&mut app, Vec::new());
    assert_eq!(app.map.camera, Some(there));

    let mut app = App::offline();
    app.view = View::Map;
    map_frame(&mut app, Vec::new());
    let at = place_of(&mut app, "+");
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    map_frame(&mut app, vec![egui::Event::PointerMoved(at)]);
    map_frame(&mut app, vec![click(true)]);
    map_frame(&mut app, vec![click(false)]);
    let moved = app.map.camera.expect("drawn");
    let mut other = window_with_two_tracks();
    std::mem::swap(&mut app.entry_mut().model, &mut other.entry_mut().model);
    map_frame(&mut app, Vec::new());
    assert_eq!(app.map.camera, Some(moved));
}

/// The text of each tab lies inside its clip rectangle and inside a window of 800 x 500
/// points.
#[test]
fn every_tab_is_reached_in_a_small_window() {
    let size = egui::vec2(800.0, 500.0);
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    let mut app = window_with_data();
    app.view = View::Map;
    let ctx = app.ctx.clone();
    let mut shown = Vec::new();
    for _ in 0..FRAMES {
        let input = egui::RawInput {
            screen_rect: Some(window),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        shown = output.shapes;
    }
    for (_, title) in View::ALL {
        let (rect, clip) = shown
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Text(text) if text.galley.text() == title => {
                    Some((text.visual_bounding_rect(), clipped.clip_rect))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{title} is not drawn"));
        assert!(clip.contains_rect(rect), "{title}: {rect:?} {clip:?}");
        assert!(window.contains_rect(rect), "{title}: {rect:?}");
    }
}

// ---- tracks on the view Map ----------------------------------------------------------

/// [`window_with_two_tracks`] on the view Map, `width_m` wide over its tracks, which lie
/// at latitude 0 and longitude 0 to 2e-5 deg.
fn map_with_two_tracks(width_m: f64) -> App {
    let mut app = window_with_two_tracks();
    app.view = View::Map;
    app.map.camera = map_window(0.0, 0.0, width_m).map.camera;
    // The first frame goes to the tracks; the camera of the test is set after it.
    map_frame(&mut app, Vec::new());
    app.map.camera = map_window(0.0, 0.0, width_m).map.camera;
    app
}

/// The text of the ring around the receiver while no port is open.
const RING_NAMES: &str = "Receiver, not connected";

/// The shapes of one frame of `app`.
fn map_shapes(app: &mut App) -> Vec<egui::Shape> {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    output.shapes.into_iter().map(|c| c.shape).collect()
}

/// The number of rings on the map.
fn rings(app: &mut App) -> usize {
    let ring = |shape: &egui::Shape| matches!(shape, egui::Shape::Circle(c) if c.radius == 9.0 && c.fill == egui::Color32::TRANSPARENT);
    map_shapes(app).iter().filter(|shape| ring(shape)).count()
}

/// The texts that are drawn on the map.
fn map_words(app: &mut App) -> Vec<String> {
    let shapes = map_shapes(app);
    let map = app.map.rect().expect("drawn");
    let word = |shape: &egui::Shape| match shape {
        egui::Shape::Text(text) if map.contains_rect(text.visual_bounding_rect()) => {
            Some(text.galley.text().to_owned())
        }
        _ => None,
    };
    shapes.iter().filter_map(word).collect()
}

/// The colours of the filled circles of `radius` points in a frame.
fn circles(app: &mut App, radius: f32) -> Vec<egui::Color32> {
    map_shapes(app)
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Circle(circle) if circle.radius == radius => Some(circle.fill),
            _ => None,
        })
        .collect()
}

#[test]
fn the_map_draws_tracks_near_and_far_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for (width, far) in [(20.0, false), (1_000_000.0, true), (17_000_000.0, true)] {
            let mut app = map_with_two_tracks(width);
            app.ctx.set_theme(theme);
            app.ctx.enable_accesskit();
            let ctx = app.ctx.clone();
            let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
            assert_eq!(rings(&mut app), usize::from(far), "{width}");
            let words = map_words(&mut app);
            assert!(
                words.iter().any(|word| word.starts_with("Receiver")),
                "{words:?}"
            );
            assert!(drawn.has("Show all") && drawn.accesskit);
            assert!(!app.entry().has_session() && app.entry_mut().model.take_outbox().is_empty());
        }
    }
    let mut app = map_with_two_tracks(17_000_000.0);
    app.layers.hide(TrackOrigin::PROCESSED);
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(drawn.has("Processed"), "the row stays: {}", drawn.text);
    assert_eq!(rings(&mut app), 1);
    let words = map_words(&mut app);
    assert!(
        !words.iter().any(|word| word.contains("processed")),
        "{words:?}"
    );

    let mut app = map_window(0.0, 0.0, 17_000_000.0);
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(drawn.has("Show all"), "{}", drawn.text);
}

// The newest point of the receiver is a larger circle: in the colour of the track while
// points come, grey when they stop or the connection ends.
#[test]
fn the_newest_point_turns_grey_when_no_new_point_comes() {
    let grey = crate::panels::STALE_COLOR;
    let mut app = map_with_two_tracks(20.0);
    let blue = egui::Color32::from_rgb(0x33, 0x8c, 0xed);
    app.ctx.set_theme(egui::Theme::Dark);
    assert_eq!(circles(&mut app, 6.0), [blue]);
    app.entry_mut()
        .model
        .apply(Event::Disconnected("Disconnected: gone".to_owned()));
    assert_eq!(circles(&mut app, 6.0), [grey]);

    let mut app = map_with_two_tracks(20.0);
    app.ctx.set_theme(egui::Theme::Dark);
    let point = *app.entry().model.tracks.tracks()[0]
        .points()
        .last()
        .expect("a point");
    let long_ago = Instant::now() - Duration::from_secs(10);
    app.entry_mut().model.tracks.clear(TrackOrigin::RAW);
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::RAW, point, long_ago);
    assert_eq!(circles(&mut app, 6.0), [grey]);
}

/// The middle of the widget that a screen reader calls `label`.
pub(super) fn spoken(app: &mut App, label: &str) -> egui::Pos2 {
    app.ctx.enable_accesskit();
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("an update");
    let bounds = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("no widget {label}"));
    let scale = f64::from(output.pixels_per_point);
    egui::pos2(
        ((bounds.x0 + bounds.x1) / 2.0 / scale) as f32,
        ((bounds.y0 + bounds.y1) / 2.0 / scale) as f32,
    )
}

pub(super) fn click(app: &mut App, at: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    map_frame(app, vec![egui::Event::PointerMoved(at)]);
    map_frame(app, vec![button(true)]);
    map_frame(app, vec![button(false)]);
}

/// The view Map with two tracks and the camera wide over another place.
fn map_from_far() -> App {
    let mut app = window_with_two_tracks();
    app.view = View::Map;
    app.map.camera = map_window(20.0, 10.0, 1_000_000.0).map.camera;
    app.map.stay();
    map_frame(&mut app, Vec::new());
    app
}

/// Clicks the first drawn text `label` and draws one more frame.
fn press(app: &mut App, label: &str) {
    let at = place_of(app, label);
    click(app, at);
    map_frame(app, Vec::new());
}

fn camera_of(app: &App) -> Camera {
    app.map.camera.expect("a frame was drawn")
}

/// True when `camera` looks at latitude `lat`, longitude 0 (deg).
fn looks_at(camera: Camera, lat: f64) -> bool {
    (camera.lat.to_degrees() - lat).abs() < 1e-7 && camera.lon.to_degrees().abs() < 1e-7
}

// The newest point of the receiver lies at latitude 1e-5 deg: Go to receiver looks at it
// 500 m wide, and Back returns to the views before each jump.
#[test]
fn go_to_receiver_show_all_and_back_move_the_view() {
    let mut app = map_from_far();
    let start = camera_of(&app);
    press(&mut app, "Back");
    assert_eq!(camera_of(&app), start, "nothing to go back to");
    press(&mut app, "Go to receiver");
    let near = camera_of(&app);
    assert_eq!(near.width_m, 500.0);
    assert!(looks_at(near, 1e-5), "{near:?}");
    press(&mut app, "Show all");
    let all = camera_of(&app);
    assert!(all.width_m < 100.0, "{all:?}");
    press(&mut app, "Whole Earth");
    assert!(camera_of(&app).width_m > 10_000_000.0);
    press(&mut app, "+");
    for wanted in [all, near, start] {
        press(&mut app, "Back");
        assert_eq!(camera_of(&app), wanted);
    }
}

/// A new point of the receiver at `lat`, `lon` (deg).
fn push_receiver(app: &mut App, lat: f64, lon: f64) {
    let place = Geodetic::from_raw([lat.to_radians(), lon.to_radians(), 0.0]);
    let place = geodetic_to_ecef(&place).into_array();
    let point = TrackPoint::new(None, place, SolutionKind::Single);
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::RAW, point, Instant::now());
}

/// Where the newest point of the receiver is seen on the map.
fn receiver_on_screen(app: &App) -> egui::Pos2 {
    let track = &app.entry().model.tracks.tracks()[0];
    assert_eq!(track.origin(), TrackOrigin::RAW);
    let ground = track.points().next_back().expect("a point").ground();
    map_projection(app).to_screen(ground).expect("seen")
}

/// The view Map that follows the receiver, 500 m wide.
fn following_map() -> App {
    let mut app = map_from_far();
    press(&mut app, "Follow");
    assert!(app.map.follows());
    assert_eq!(camera_of(&app).width_m, 500.0);
    app
}

/// Degrees of longitude for 50 m east on the equator.
const EAST_50_M_DEG: f64 = 50.0 / 111_319.49;

/// Drags the map from its middle by `by` points.
fn drag_map(app: &mut App, by: egui::Vec2) {
    let from = map_projection(app).rect().center();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    map_frame(app, vec![egui::Event::PointerMoved(from)]);
    map_frame(app, vec![button(from, true)]);
    map_frame(app, vec![egui::Event::PointerMoved(from + by)]);
    map_frame(app, vec![button(from + by, false)]);
}

// A drag and each jump of the user end the follow.
#[test]
fn a_move_of_the_user_ends_the_follow() {
    let mut app = following_map();
    drag_map(&mut app, egui::vec2(80.0, 0.0));
    assert!(!app.map.follows(), "drag");
    let mut app = following_map();
    key(&mut app, egui::Key::ArrowLeft, egui::Modifiers::NONE);
    assert!(!app.map.follows(), "arrow");
    for label in ["Show all", "Whole Earth", "Back", "Follow"] {
        let mut app = following_map();
        press(&mut app, label);
        assert!(!app.map.follows(), "{label}");
    }
}

// Zoom, a new point and a disconnect keep the follow. The receiver lies 50 m east of the
// middle, inside the middle half, and a zoom keeps it at its place on the screen.
#[test]
fn a_zoom_goes_around_the_followed_receiver() {
    let mut app = following_map();
    let still = camera_of(&app);
    push_receiver(&mut app, 1e-5, EAST_50_M_DEG);
    map_frame(&mut app, Vec::new());
    assert_eq!(camera_of(&app), still, "new point");
    let pos = receiver_on_screen(&app);
    assert!(pos.x > map_projection(&app).rect().center().x + 50.0);
    for (label, width) in [("+", 250.0), ("-", 500.0)] {
        press(&mut app, label);
        assert!((camera_of(&app).width_m - width).abs() < 1e-9, "{label}");
        let now = receiver_on_screen(&app);
        assert!(now.distance(pos) < 0.5, "{label}: {now:?} {pos:?}");
    }
    let pointer = map_projection(&app).rect().left_top() + egui::vec2(20.0, 20.0);
    map_frame(&mut app, vec![egui::Event::PointerMoved(pointer)]);
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 240.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    };
    map_frame(&mut app, vec![wheel]);
    for _ in 0..60 {
        map_frame(&mut app, Vec::new());
    }
    assert!(camera_of(&app).width_m < 300.0, "wheel");
    let now = receiver_on_screen(&app);
    assert!(now.distance(pos) < 0.5, "wheel: {now:?} {pos:?}");
    app.entry_mut().model.connected = false;
    app.entry_mut().model.mark_ended(Instant::now());
    map_frame(&mut app, Vec::new());
    assert!(app.map.follows());
}

// Noise of 3 m does not move the map: the shapes of the globe and the lists of the tiles
// are made once.
#[test]
fn noise_of_a_position_does_not_move_a_followed_map() {
    let mut app = following_map();
    fill_app(&mut app, SCREEN);
    let (camera, made, listings) = (camera_of(&app), app.map.made, app.map.listings());
    for i in 0..200u32 {
        let angle = f64::from(i) * 0.7;
        // 2.7e-5 deg are 3 m.
        push_receiver(&mut app, 1e-5 + 2.7e-5 * angle.sin(), 2.7e-5 * angle.cos());
        map_frame(&mut app, Vec::new());
        assert_eq!(camera_of(&app), camera, "{i}");
    }
    assert_eq!((app.map.made, app.map.listings()), (made, listings));
}

/// Two clicks at `at`, soon after each other.
fn double_click(app: &mut App, at: egui::Pos2) {
    click(app, at);
    click(app, at);
    map_frame(app, Vec::new());
}

/// The view Map over the two tracks, 100 km wide.
fn map_of_the_marks() -> App {
    let mut app = map_from_far();
    app.map.camera = map_window(0.0, 0.0, 100_000.0).map.camera;
    map_frame(&mut app, Vec::new());
    app
}

// A double click on the newest mark goes there; beside the marks it halves the width and
// keeps the ground under the pointer.
#[test]
fn a_double_click_goes_to_a_mark_or_comes_closer() {
    let mut app = map_of_the_marks();
    let mark = receiver_on_screen(&app);
    double_click(&mut app, mark + egui::vec2(8.0, 0.0));
    assert_eq!(camera_of(&app).width_m, 500.0);
    assert!(looks_at(camera_of(&app), 1e-5), "{:?}", camera_of(&app));

    let mut app = map_of_the_marks();
    let beside = receiver_on_screen(&app) + egui::vec2(40.0, 0.0);
    let ground = map_projection(&app)
        .ground_at(beside)
        .expect("on the globe");
    let ground = geodetic_to_ecef(&ground).into_array();
    double_click(&mut app, beside);
    assert!((camera_of(&app).width_m - 50_000.0).abs() < 1e-6);
    let now = map_projection(&app).to_screen(ground).expect("seen");
    assert!(now.distance(beside) < 0.5, "{now:?} {beside:?}");
}

#[test]
fn a_double_click_beside_the_globe_or_on_the_sources_moves_nothing() {
    let mut app = map_window(20.0, 10.0, 17_000_000.0);
    map_frame(&mut app, Vec::new());
    let corner = map_projection(&app).rect().left_top() + egui::vec2(30.0, 30.0);
    let camera = camera_of(&app);
    double_click(&mut app, corner);
    assert_eq!(camera_of(&app), camera);

    let mut app = map_window(PARIS.0, PARIS.1, 2_000.0);
    fill_app(&mut app, SCREEN);
    let sources = spoken(&mut app, "Map sources");
    let camera = camera_of(&app);
    double_click(&mut app, sources);
    assert_eq!(camera_of(&app), camera);
}

/// One press of `key` with `modifiers`, and one more frame.
fn key(app: &mut App, key: egui::Key, modifiers: egui::Modifiers) {
    let event = |pressed| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events: vec![
            egui::Event::ModifiersChanged(modifiers),
            event(true),
            event(false),
        ],
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    map_frame(app, Vec::new());
}

#[test]
fn each_key_of_the_map_moves_the_view() {
    use egui::{Key, Modifiers};
    let none = Modifiers::NONE;
    // 500 m wide over (0, 0), after one jump.
    let start = || {
        let mut app = map_from_far();
        key(&mut app, Key::F, none);
        app
    };
    let mut app = start();
    let near = camera_of(&app);
    assert_eq!(near.width_m, 500.0);
    assert!(looks_at(near, 1e-5), "{near:?}");
    key(&mut app, Key::Backspace, none);
    assert_eq!(camera_of(&app).width_m, 1_000_000.0);
    let mut app = start();
    key(&mut app, Key::A, none);
    assert!(camera_of(&app).width_m < 100.0);
    for (pressed, width) in [
        (Key::Plus, 250.0),
        (Key::Equals, 250.0),
        (Key::Minus, 1000.0),
    ] {
        let mut app = start();
        key(&mut app, pressed, none);
        assert!(
            (camera_of(&app).width_m - width).abs() < 1e-9,
            "{pressed:?}"
        );
    }
    // The way of the arrow: east and north grow.
    for (pressed, east, north) in [
        (Key::ArrowLeft, -1.0, 0.0),
        (Key::ArrowRight, 1.0, 0.0),
        (Key::ArrowUp, 0.0, 1.0),
        (Key::ArrowDown, 0.0, -1.0),
    ] {
        let mut app = start();
        press(&mut app, "Follow");
        key(&mut app, pressed, none);
        let after = camera_of(&app);
        let turned = |a: f64, b: f64, way: f64| match way {
            0.0 => (a - b).abs() < 1e-9,
            _ => (a - b) * way > 1e-6,
        };
        assert!(turned(after.lon, near.lon, east), "{pressed:?} {after:?}");
        assert!(turned(after.lat, near.lat, north), "{pressed:?} {after:?}");
        assert!(!app.map.follows(), "{pressed:?}");
    }
}

/// Clicks the first text field of the window, the one of the port.
fn click_a_text_field(app: &mut App) {
    app.ctx.enable_accesskit();
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("an update");
    let bounds = update
        .nodes
        .iter()
        .find(|(_, node)| node.role() == egui::accesskit::Role::TextInput && !node.is_disabled())
        .and_then(|(_, node)| node.bounds())
        .expect("a text field");
    let at = egui::pos2(bounds.x0 as f32 + 5.0, bounds.y0 as f32 + 5.0);
    click(app, at);
    assert!(app.ctx.egui_wants_keyboard_input());
}

#[test]
fn the_keys_of_the_map_rest_while_something_else_takes_them() {
    use egui::{Key, Modifiers};
    let still = |app: &mut App, modifiers, case: &str| {
        let camera = camera_of(app);
        for pressed in [Key::F, Key::A, Key::Plus, Key::ArrowLeft] {
            key(app, pressed, modifiers);
            assert_eq!(camera_of(app), camera, "{case} {pressed:?}");
        }
    };
    let mut app = map_from_far();
    // The field of the port is open only without a connection.
    app.entry_mut().model.connected = false;
    click_a_text_field(&mut app);
    still(&mut app, Modifiers::NONE, "text field");
    let mut app = map_from_far();
    still(&mut app, Modifiers::COMMAND, "command");
    still(&mut app, Modifiers::CTRL, "control");
    still(&mut app, Modifiers::ALT, "alt");
    let mut app = map_from_far();
    let menu = format!("Choose ground map: {}", app.ground.base.name());
    let at = spoken(&mut app, &menu);
    click(&mut app, at);
    let ctx = app.ctx.clone();
    assert!(egui::Popup::is_any_open(&ctx), "the menu is open");
    let camera = camera_of(&app);
    key(&mut app, Key::F, Modifiers::NONE);
    assert_eq!(camera_of(&app), camera, "menu");
    let mut app = map_from_far();
    app.view = View::Dashboard;
    still(&mut app, Modifiers::NONE, "dashboard");
}

/// Whether the box that a screen reader calls `label` is ticked.
fn ticked(app: &mut App, label: &str) -> bool {
    app.ctx.enable_accesskit();
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("an update");
    let node = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| panic!("no widget {label}"));
    node.1.toggled() == Some(egui::accesskit::Toggled::True)
}

// The rows are there from Connect: Raw waits for its first point, Processed is off.
#[test]
fn the_rows_are_there_before_the_first_point() {
    let mut app = App::offline();
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    for text in ["\nRaw\n", "\nProcessed\n", "\nwaiting\n", "\noff\n"] {
        assert!(drawn.has(text), "{text}: {}", drawn.text);
    }
    assert!(drawn.has("Raw: position that the receiver reports."));
    assert!(ticked(&mut app, "Show Raw"));
    assert!(!ticked(&mut app, "Show Processed"));
}

// With the calculation off the points of the last run are not shown; a switch that is on
// again, without a session, shows them.
#[test]
fn processed_is_not_drawn_while_its_calculation_is_off() {
    let mut app = window_with_two_tracks();
    app.view = View::Map;
    app.entry_mut().spp_switch.set(false, false);
    assert!(diamonds(&mut app).is_empty());
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(drawn.has("\noff\n"), "{}", drawn.text);
    assert!(!drawn.has("Receiver, processed"), "{}", drawn.text);
    app.entry_mut().spp_switch.set(true, false);
    assert!(!diamonds(&mut app).is_empty());
}

// A double click on a row goes to its track, as Go to of its menu does.
#[test]
fn a_double_click_on_a_row_opens_the_map_on_it() {
    let mut app = window_with_two_tracks();
    app.view = View::Dashboard;
    let at = place_of(&mut app, "Processed");
    double_click(&mut app, at);
    assert_eq!(app.view, View::Map);
    assert!(camera_of(&app).width_m < 100.0);
}

// A low window: the wheel over the left panel reaches the line under the rows, the block
// of the ground map stays, and a box of a row can be clicked.
#[test]
fn a_low_window_scrolls_to_the_words_of_the_rows() {
    let size = egui::vec2(800.0, 500.0);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let mut app = window_with_two_tracks();
        app.ctx.set_theme(theme);
        clipped_of(&mut app, size, Vec::new());
        let pointer = egui::Event::PointerMoved(egui::pos2(100.0, 150.0));
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        clipped_of(&mut app, size, vec![pointer, wheel]);
        // The scroll is smoothed over several frames.
        for _ in 0..60 {
            clipped_of(&mut app, size, Vec::new());
        }
        let shapes = clipped_of(&mut app, size, vec![egui::Event::PointerGone]);
        let texts = placed_texts(&shapes);
        let words = |text: &str| text.starts_with("Raw: position");
        assert_in_view(&texts, size, words, "words");
        assert_in_view(&texts, size, |text| text == "Ground map", "ground map");
        click_spoken(&mut app, size, "Show Processed");
        let shown = app
            .layers
            .shown(&app.entry().model.tracks, &app.files, true, true);
        assert_eq!(shown.len(), 1);
    }
}

/// A window on the view Map with a receiver in base mode: its point is at latitude 0,
/// longitude 0, and rtklib2 has no orbit yet.
fn base_window() -> App {
    let mut app = App::offline();
    app.view = View::Map;
    app.entry_mut().spp_switch.set(true, false);
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    let now = Instant::now();
    for itow in [1000, 2000] {
        let mut base = pvt(itow, 0.0);
        base.fix_type = rtklib2_formats::ubx::nav::FixType::TimeOnly;
        for message in [
            Decoded::NavPvt(Box::new(base)),
            Decoded::NavHpPosLlh(hp(itow, 0.0)),
        ] {
            app.entry_mut().model.apply(Event::Message(message, now));
        }
    }
    app.entry_mut().model.start_spp(SppRun::test(1));
    let waits = vec![failed(1.0, rtklib2_core::Error::NoObservations)];
    app.entry_mut()
        .model
        .apply(Event::Spp(update(1, waits, now)));
    app
}

/// The texts of one frame of `app` on the map `width_m` wide, in a window of `size`.
fn map_texts_at(app: &mut App, size: egui::Vec2, width_m: f64) -> Vec<(String, egui::Rect)> {
    app.map.camera = map_window(0.0, 0.0, width_m).map.camera;
    app.map.stay();
    clipped_of(app, size, Vec::new());
    let shapes = clipped_of(app, size, Vec::new());
    placed_texts(&shapes)
        .into_iter()
        .map(|(text, rect, _)| (text, rect))
        .collect()
}

// A base point is named so on the map and in the list, and a position of rtklib2 that
// waits for orbits is not drawn. Two solutions 5 m away bring its mark and its name.
#[test]
fn a_base_point_and_a_waiting_solution_are_told_apart() {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        for size in [SCREEN, egui::vec2(800.0, 500.0)] {
            let mut app = base_window();
            app.ctx.set_theme(theme);
            for width in [1_000_000.0, 20.0] {
                let texts = map_texts_at(&mut app, size, width);
                assert!(
                    texts.iter().any(|t| t.0 == "Receiver, base point"),
                    "{width}"
                );
                assert!(!texts.iter().any(|t| t.0.contains("Receiver, processed")));
                // In the low window the row Processed lies below the block Ground map
                // until the panel is scrolled.
                let below: &[&str] = if size == SCREEN {
                    &["waiting", "for satellite orbits, about a minute"]
                } else {
                    &[]
                };
                let raw = ["base point", "stored in the receiver, not measured"];
                for &row in raw.iter().chain(below) {
                    let (_, rect) = texts.iter().find(|t| t.0 == row).expect(row);
                    assert!(rect.right() <= 237.0, "{row}: {rect:?}");
                }
            }
            assert!(diamonds(&mut app).is_empty());
            let events = vec![solved(2.0, ecef(4.5e-5, 0.0, 0.0))];
            app.entry_mut()
                .model
                .apply(Event::Spp(update(1, events, Instant::now())));
            let says = |texts: &[(String, egui::Rect)], word: &str| {
                texts.iter().filter(|t| t.0 == word).count()
            };
            // Far: one ring for both, which says what the receiver does.
            let far = map_texts_at(&mut app, size, 1_000_000.0);
            assert_eq!(says(&far, "Receiver, base point"), 1);
            assert_eq!(says(&far, "Receiver, processed"), 0);
            // Near: a name at each of the two marks.
            let near = map_texts_at(&mut app, size, 20.0);
            assert_eq!(says(&near, "Receiver, base point"), 1);
            assert_eq!(says(&near, "Receiver, processed"), 1);
            assert!(!diamonds(&mut app).is_empty());
        }
    }
}

/// A window with an open session without a thread, and its commands.
fn open_session() -> (App, std::sync::mpsc::Receiver<Command>) {
    let mut app = App::offline();
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    let (session, commands) = SessionHandle::without_thread();
    app.entry_mut().set_session(session);
    (app, commands)
}

// The box of the row Processed does what the box of the view of rtklib2 does, and it
// only hides when it is unticked. Without a session nothing is sent.
#[test]
fn the_box_of_processed_starts_the_calculation() {
    let (mut app, commands) = open_session();
    app.view = View::Rtklib2;
    let at = spoken(&mut app, "rtklib2 SPP");
    click(&mut app, at);
    let of_the_view: Vec<Command> = commands.try_iter().collect();
    assert_eq!(of_the_view.len(), 2);

    let (mut app, commands) = open_session();
    let at = spoken(&mut app, "Show Processed");
    click(&mut app, at);
    assert_eq!(commands.try_iter().collect::<Vec<_>>(), of_the_view);
    let run = app.entry().model.spp.run();
    let queued = |command: &Command| matches!(command, Command::Queue(_, request) if *request == spp_outputs_request());
    assert!(of_the_view.iter().any(queued), "{of_the_view:?}");
    for shown in [false, true] {
        let at = spoken(&mut app, "Show Processed");
        click(&mut app, at);
        assert_eq!(ticked(&mut app, "Show Processed"), shown);
        assert_eq!(commands.try_iter().count(), 0, "{shown}");
        assert_eq!(app.entry().model.spp.run(), run);
    }

    let mut app = App::offline();
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    let at = spoken(&mut app, "Show Processed");
    click(&mut app, at);
    assert!(app.entry().spp_switch.is_on() && app.entry().model.spp.run().is_none());
}

/// The texts that one frame with `events` puts on the clipboard.
fn copied(app: &mut App, events: Vec<egui::Event>) -> Vec<String> {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        events,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let commands = output.platform_output.commands.into_iter();
    commands
        .filter_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text),
            _ => None,
        })
        .collect()
}

// Copy puts the newest place on the clipboard, with a click only, and the program shows
// it nowhere.
#[test]
fn copy_puts_the_place_on_the_clipboard_and_nowhere_else() {
    let mut app = App::offline();
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    push_receiver(&mut app, -10.0, -20.0);
    let at = spoken(&mut app, "Menu of Raw");
    click(&mut app, at);
    let at = place_of(&mut app, "Copy latitude, longitude");
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    assert!(copied(&mut app, vec![egui::Event::PointerMoved(at)]).is_empty());
    assert!(copied(&mut app, vec![button(true)]).is_empty());
    assert_eq!(
        copied(&mut app, vec![button(false)]),
        ["-10.000000000, -20.000000000"]
    );
    assert_eq!(app.entry().model.status, "Latitude and longitude copied.");
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(drawn.has("Latitude and longitude copied."));
    assert!(!drawn.has("10.0000"), "{}", drawn.text);
}

// Go to of a row and a double click on the mark of the other position end the follow; a
// double click on the followed mark keeps it.
#[test]
fn a_move_to_another_position_ends_the_follow() {
    let mut app = following_map();
    app.map.go_to(TrackOrigin::PROCESSED);
    map_frame(&mut app, Vec::new());
    assert!(!app.map.follows(), "Go to");

    for (other, follows) in [(false, true), (true, false)] {
        let mut app = following_map();
        // A point of rtklib2 100 m east of the receiver.
        let place = Geodetic::from_raw([0.0, 2.0 * EAST_50_M_DEG.to_radians(), 0.0]);
        let place = geodetic_to_ecef(&place).into_array();
        let point = TrackPoint::new(None, place, SolutionKind::Single);
        app.entry_mut()
            .model
            .tracks
            .push(TrackOrigin::PROCESSED, point, Instant::now());
        map_frame(&mut app, Vec::new());
        let at = if other {
            map_projection(&app).to_screen(place).expect("seen")
        } else {
            receiver_on_screen(&app)
        };
        // Past the time in which a third click would count with those of Follow.
        for _ in 0..60 {
            map_frame(&mut app, Vec::new());
        }
        let before = camera_of(&app);
        double_click(&mut app, at);
        assert_eq!(app.map.follows(), follows, "{other}");
        assert_eq!(camera_of(&app) != before, other, "{other}");
    }
}

// A low window: each button over the map and the row Raw are whole.
#[test]
fn a_low_window_shows_the_buttons_of_the_map_whole() {
    let size = egui::vec2(800.0, 500.0);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let mut app = window_with_two_tracks();
        app.view = View::Map;
        app.ctx.set_theme(theme);
        clipped_of(&mut app, size, Vec::new());
        let texts = placed_texts(&clipped_of(&mut app, size, Vec::new()));
        for label in [
            "Go to receiver",
            "Follow",
            "Show all",
            "Whole Earth",
            "Back",
            "+",
            "-",
            "Raw",
        ] {
            assert_in_view(&texts, size, |text| text == label, label);
        }
        let ctx = app.ctx.clone();
        // No two widgets share an id.
        frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui));
    }
}

// The box of a row hides its track, and "Go to" of its menu opens the view Map on it.
#[test]
fn the_box_and_the_menu_of_a_row_work() {
    let mut app = window_with_two_tracks();
    app.view = View::Dashboard;
    let at = spoken(&mut app, "Show Processed");
    click(&mut app, at);
    let names: Vec<_> = app
        .layers
        .shown(&app.entry().model.tracks, &app.files, true, true)
        .iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["Receiver, raw"]);

    let at = spoken(&mut app, "Menu of Raw");
    click(&mut app, at);
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    for item in ["Go to\n", "Colour", "Move up", "Move down"] {
        assert!(drawn.has(item), "{item}: {}", drawn.text);
    }
    app.map.camera = map_window(40.0, 40.0, 5_000_000.0).map.camera;
    let at = place_of(&mut app, "Go to");
    click(&mut app, at);
    assert!(app.view == View::Map);
    let camera = app.map.camera.expect("drawn");
    assert!(camera.width_m < 100.0, "{camera:?}");
    assert!(
        camera.lat.abs() < 1e-6 && camera.lon.abs() < 1e-6,
        "{camera:?}"
    );
    assert!(!app.entry().has_session() && app.entry_mut().model.take_outbox().is_empty());
}

// The place under the pointer is drawn and goes nowhere else. It touches no other text
// of the map, and beside the globe there is none.
#[test]
fn the_place_under_the_pointer_is_drawn_apart_from_the_other_texts() {
    for size in [SCREEN, egui::vec2(800.0, 500.0)] {
        for width in [20.0, 60_000.0, 17_000_000.0] {
            let mut app = map_window(-10.0, -20.0, width);
            let ctx = app.ctx.clone();
            let status = app.entry().model.status.clone();
            frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui));
            let rect = app.map.rect().expect("drawn");
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events: vec![egui::Event::PointerMoved(rect.center())],
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.draw(ui));
            output.textures_delta.clear();
            let texts: Vec<(String, egui::Rect)> = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) => {
                        Some((text.galley.text().to_owned(), text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .filter(|(_, at)| rect.intersects(*at))
                .collect();
            let place = texts
                .iter()
                .find(|(text, _)| text.starts_with("lat "))
                .unwrap_or_else(|| panic!("{width}: {texts:?}"));
            assert!(place.0.starts_with("lat -10.0"), "{}", place.0);
            assert!(place.0.contains(", lon -20.0"), "{}", place.0);
            assert!(rect.contains_rect(place.1), "{width} {size:?}: {place:?}");
            for other in texts.iter().filter(|(text, _)| *text != place.0) {
                assert!(!other.1.intersects(place.1), "{width} {size:?}: {other:?}");
            }
            assert_eq!(app.entry().model.status, status);
        }
    }
    let mut app = map_window(0.0, 0.0, 17_000_000.0);
    map_frame(&mut app, Vec::new());
    let corner = app.map.rect().expect("drawn").left_top() + egui::vec2(30.0, 30.0);
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, vec![egui::Event::PointerMoved(corner)], |ui| {
        app.draw(ui)
    });
    assert!(!drawn.has("lat "), "{}", drawn.text);
}

/// The vertices of one frame of the view Map with a new drawing of everything.
fn vertices(app: &mut App, camera: Option<Camera>) -> usize {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    app.map = MapView::default();
    app.map.camera = camera;
    // A view that is placed stays where the test puts it.
    map_frame(app, Vec::new());
    app.map.camera = camera;
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    ctx.tessellate(output.shapes, output.pixels_per_point)
        .iter()
        .map(|p| match &p.primitive {
            egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.len(),
            _ => 0,
        })
        .sum()
}

/// Adds `count` points to both tracks of `app`, 0.05 m apart to the east in a zigzag way
/// (`way`) or scattered within 8 m, around latitude -10, longitude -20.
fn push_many(app: &mut App, count: u32, way: bool) {
    app.entry_mut().spp_switch.set(true, false);
    let place = Geodetic::from_raw([-10f64.to_radians(), -20f64.to_radians(), 0.0]);
    let start = geodetic_to_ecef(&place).into_array();
    let now = Instant::now();
    for (lane, origin) in [(0.0, TrackOrigin::RAW), (2.0, TrackOrigin::PROCESSED)] {
        app.entry_mut().model.tracks.clear(origin);
        for i in 0..count {
            let (east, north) = if way {
                let east = f64::from(i) * 0.05 - f64::from(count) * 0.025;
                (east, lane + f64::from(i % 100) * 0.01)
            } else {
                let angle = f64::from(i) * 2.399_963_229_728_653;
                let distance = 8.0 * (f64::from(i % 997) / 997.0).sqrt();
                (distance * angle.cos(), distance * angle.sin())
            };
            let offset = enu_to_ecef(&place, &EnuVector::from_raw([east, north, 0.0]));
            let offset = offset.into_array();
            let ecef = std::array::from_fn(|k| start[k] + offset[k]);
            let point = TrackPoint::new(None, ecef, SolutionKind::Single);
            app.entry_mut().model.tracks.push(origin, point, now);
        }
    }
}

// Two tracks of 432,000 points are a day at 10 a second; ways of 3,000 points have many
// shapes and lines. These tracks add at most 80,000 vertices, and the whole frame stays
// within that of the globe and that; a track of many short pieces with gaps can take
// about 160,000.
#[test]
fn the_tracks_stay_within_their_vertices() {
    for (count, way, widths) in [
        (
            432_000,
            false,
            &[0.05, 1.0, 14.0, 100.0, 2_000.0, 20_000_000.0][..],
        ),
        (3_000, true, &[60.0, 100.0, 140.0, 170.0, 200.0, 300.0][..]),
    ] {
        let mut app = App::offline();
        app.view = View::Map;
        push_many(&mut app, count, way);
        for &width in widths {
            let camera = map_window(-10.0, -20.0, width).map.camera;
            let with = vertices(&mut app, camera);
            let tracks = std::mem::take(&mut app.entry_mut().model.tracks);
            let without = vertices(&mut app, camera);
            app.entry_mut().model.tracks = tracks;
            let added = with - without;
            println!("{way} {width}: {added} of {with} vertices for the tracks");
            assert!(added <= 80_000, "{way} {width}: {added}");
            assert!(with <= 150_000, "{way} {width}: {with}");
        }
    }
}

/// The middles of the filled diamonds of one frame in the colour of the rtklib2 track,
/// on the map: the row of the list has one too.
fn diamonds(app: &mut App) -> Vec<egui::Pos2> {
    let orange = egui::Color32::from_rgb(0xe7, 0x66, 0x24);
    let shapes = map_shapes(app);
    let map = app.map.rect().expect("a frame was drawn");
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Path(path) if path.fill == orange && path.points.len() == 4 => {
                let sum = path
                    .points
                    .iter()
                    .fold(egui::Vec2::ZERO, |s, p| s + p.to_vec2());
                Some((sum / 4.0).to_pos2()).filter(|&middle| map.contains(middle))
            }
            _ => None,
        })
        .collect()
}

// A run of rtklib2 is drawn, the user looks at another view while a new run starts, and
// back on the map only the marks of the new run are there.
#[test]
fn the_map_shows_the_new_run_only() {
    let mut app = window_with_data();
    app.entry_mut().spp_switch.set(true, false);
    app.ctx.set_theme(egui::Theme::Dark);
    let run = |app: &mut App, number, north: f64| {
        app.entry_mut().model.start_spp(SppRun::test(number));
        let events = vec![solved(1.0, ecef(north, 0.0, 10.0))];
        app.entry_mut()
            .model
            .apply(Event::Spp(update(number, events, Instant::now())));
    };
    run(&mut app, 1, 0.0);
    app.view = View::Map;
    map_frame(&mut app, Vec::new());
    app.map.camera = map_window(0.0, 0.0, 100.0).map.camera;
    let first = diamonds(&mut app);
    assert!(!first.is_empty());
    app.view = View::Rtklib2;
    map_frame(&mut app, Vec::new());
    // 2e-4 deg of latitude are 22 m: a fifth of the view.
    run(&mut app, 2, 2e-4);
    app.view = View::Map;
    let second = diamonds(&mut app);
    assert!(!second.is_empty());
    for new in &second {
        assert!(
            first.iter().all(|old| old.y - new.y > 100.0),
            "{first:?} {second:?}"
        );
    }
}

// Two tracks in London lie on the name of the city when the whole Earth is shown. The
// ring and its names stay, and the city gives way.
#[test]
fn a_city_under_the_ring_of_the_tracks_is_not_drawn() {
    let view = || {
        let mut app = map_window(20.0, 10.0, 17_000_000.0);
        app.map.stay();
        app
    };
    let mut app = view();
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(drawn.has("London\n"), "{}", drawn.text);

    let mut app = view();
    let place = Geodetic::from_raw([51.5f64.to_radians(), -0.1f64.to_radians(), 0.0]);
    let ecef = geodetic_to_ecef(&place).into_array();
    for origin in [TrackOrigin::RAW, TrackOrigin::PROCESSED] {
        let point = TrackPoint::new(None, ecef, SolutionKind::Single);
        app.entry_mut()
            .model
            .tracks
            .push(origin, point, Instant::now());
    }
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(drawn.has(RING_NAMES), "{}", drawn.text);
    assert!(drawn.has("Cairo\n"), "{}", drawn.text);
    assert!(!drawn.has("London\n"), "{}", drawn.text);
    let shapes = map_shapes(&mut app);
    let map = app.map.rect().expect("drawn");
    let texts: Vec<(&str, egui::Rect)> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => Some((text.galley.text(), text.visual_bounding_rect())),
            _ => None,
        })
        .filter(|(_, at)| map.intersects(*at))
        .collect();
    let names = texts
        .iter()
        .find(|(text, _)| *text == RING_NAMES)
        .expect("the names of the ring")
        .1;
    for (text, at) in texts.iter().filter(|(text, _)| *text != RING_NAMES) {
        assert!(!at.intersects(names), "{text}: {at:?} {names:?}");
    }
}

// A move to a hidden track would show an empty map, so the menu of its row has "Go to"
// switched off.
#[test]
fn go_to_of_a_hidden_row_does_nothing() {
    let mut app = window_with_two_tracks();
    app.view = View::Dashboard;
    let at = spoken(&mut app, "Show Processed");
    click(&mut app, at);
    let at = spoken(&mut app, "Menu of Processed");
    click(&mut app, at);
    let camera = app.map.camera;
    let at = place_of(&mut app, "Go to");
    click(&mut app, at);
    assert!(app.view == View::Dashboard);
    assert_eq!(app.map.camera, camera);
}

/// Whether the widget that a screen reader calls `label` is switched off.
fn is_off(app: &mut App, label: &str) -> bool {
    app.ctx.enable_accesskit();
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("an update");
    update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .unwrap_or_else(|| panic!("no widget {label}"))
        .1
        .is_disabled()
}

// The first row can not move up and the last one not down.
#[test]
fn a_row_at_an_end_of_the_list_does_not_move_past_it() {
    for (menu, up_off, down_off) in [
        ("Menu of Raw", true, false),
        ("Menu of Processed", false, true),
    ] {
        let mut app = window_with_two_tracks();
        let at = spoken(&mut app, menu);
        click(&mut app, at);
        assert_eq!(is_off(&mut app, "Move up"), up_off, "{menu}");
        assert_eq!(is_off(&mut app, "Move down"), down_off, "{menu}");
    }
}

#[test]
fn show_all_is_off_while_no_track_is_shown() {
    let mut app = map_window(0.0, 0.0, 17_000_000.0);
    assert!(is_off(&mut app, "Show all"));
    let mut app = window_with_two_tracks();
    app.view = View::Map;
    assert!(!is_off(&mut app, "Show all"));
    app.layers.hide(TrackOrigin::RAW);
    assert!(!is_off(&mut app, "Show all"));
    app.layers.hide(TrackOrigin::PROCESSED);
    assert!(is_off(&mut app, "Show all"));
}

// The button of the left panel opens the menu of the ground map. A choice keeps the
// menu open, the boxes go with the satellite pictures only, and Escape or a click
// beside it close it.
#[test]
fn the_menu_of_the_ground_map_chooses_the_map() {
    let mut app = map_window(20.0, 10.0, 17_000_000.0);
    // The first frame measures the block of the left panel.
    map_frame(&mut app, Vec::new());
    let button = spoken(&mut app, "Choose ground map: Satellite pictures");
    click(&mut app, button);
    // The first frame of the menu only measures it.
    map_frame(&mut app, Vec::new());
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    for text in [
        "Esri World Imagery",
        "Names and borders",
        "Roads",
        "Streets",
        "Esri World Street Map",
        "Topographic",
        "Esri World Topographic Map",
        "World, built in",
        "Natural Earth. No internet.",
    ] {
        assert!(drawn.has(text), "{text}: {}", drawn.text);
    }
    assert!(!is_off(&mut app, "Roads"));
    let at = spoken(&mut app, "Roads");
    click(&mut app, at);
    assert!(app.ground.roads);
    let at = spoken(&mut app, "Streets");
    click(&mut app, at);
    assert_eq!(app.ground.base, Base::Streets);
    for name in ["Names and borders", "Roads"] {
        assert!(is_off(&mut app, name), "{name}");
    }
    let escape = egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    map_frame(&mut app, vec![escape]);
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(!drawn.has("Esri World Imagery"), "{}", drawn.text);
    let button = spoken(&mut app, "Choose ground map: Streets");
    click(&mut app, button);
    let beside = app.map.rect().expect("drawn").right_top() + egui::vec2(-30.0, 30.0);
    click(&mut app, beside);
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(!drawn.has("Esri World Imagery"), "{}", drawn.text);
}

// In a low window the block of the ground map stays whole in view below the list, which
// scrolls.
#[test]
fn the_ground_map_block_stays_in_view_in_a_low_window() {
    for view in [View::Start, View::Plots, View::Receiver] {
        ground_map_block_is_whole_at(view);
    }
}

fn ground_map_block_is_whole_at(view: View) {
    let size = egui::vec2(800.0, 500.0);
    let mut app = window_with_two_tracks();
    app.view = view;
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..egui::RawInput::default()
    };
    let mut first = ctx.run_ui(input.clone(), |ui| app.draw(ui));
    first.textures_delta.clear();
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let block: Vec<egui::Rect> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text)
                if ["Ground map", "Satellite pictures"].contains(&text.galley.text()) =>
            {
                let at = text.visual_bounding_rect();
                assert!(
                    clipped.clip_rect.contains_rect(at),
                    "{}",
                    text.galley.text()
                );
                Some(at)
            }
            _ => None,
        })
        .collect();
    assert_eq!(block.len(), 2, "{view:?}");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    assert!(
        block.iter().all(|&at| screen.contains_rect(at)),
        "{block:?}"
    );
}

// ---- the pictures of the map service -------------------------------------------------

/// The Eiffel Tower, a public place.
const PARIS: (f64, f64) = (48.8584, 2.2945);

/// The views with much coast and river of the built-in map.
const HEAVY_VIEWS: [(f64, f64, f64); 5] = [
    (20.0, 10.0, 17_000_000.0),
    (60.0, 120.0, 17_000_000.0),
    (80.0, 0.0, 12_000_000.0),
    (80.0, 0.0, 8_900_000.0),
    (70.0, -60.0, 5_900_000.0),
];

/// The view Map alone, with its own clock and a store of pictures that asks nobody.
struct Bench {
    ctx: egui::Context,
    map: MapView,
    pictures: Pictures,
    ground: Ground,
    now: Instant,
    size: egui::Vec2,
}

/// What a frame of a [`Bench`] left.
struct Picture {
    text: String,
    clipped: Vec<egui::epaint::ClippedShape>,
    shapes: Vec<egui::Shape>,
    pixels_per_point: f32,
}

impl Picture {
    fn has(&self, part: &str) -> bool {
        self.text.contains(part)
    }

    /// The meshes that carry pictures.
    fn pictures(&self) -> Vec<&egui::Mesh> {
        self.shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(mesh.as_ref())
                }
                _ => None,
            })
            .collect()
    }

    /// The count of lines; without tracks and far net these are the lines of the grid.
    fn lines(&self) -> usize {
        let paths = |shape: &&egui::Shape| matches!(shape, egui::Shape::Path(_));
        self.shapes.iter().filter(paths).count()
    }

    /// The vertices of the shapes that are clipped to `globe`.
    fn globe_vertices(&self, ctx: &egui::Context, globe: egui::Rect) -> usize {
        let on_globe = self.clipped.iter().filter(|c| c.clip_rect == globe);
        let clipped = on_globe.cloned().collect();
        ctx.tessellate(clipped, self.pixels_per_point)
            .iter()
            .map(|p| match &p.primitive {
                egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.len(),
                _ => 0,
            })
            .sum()
    }
}

/// A picture of one colour.
fn one_colour(source: &'static Source) -> Answer {
    let colour = if source.dark {
        egui::Color32::from_rgb(40, 60, 40)
    } else {
        egui::Color32::from_rgb(225, 225, 220)
    };
    Answer::Picture(egui::ColorImage::filled([4, 4], colour))
}

impl Bench {
    fn new(lat: f64, lon: f64, width_m: f64) -> Bench {
        let ctx = egui::Context::default();
        let mut map = MapView::default();
        map.camera = map_window(lat, lon, width_m).map.camera;
        Bench {
            pictures: Pictures::offline_in(&ctx),
            ctx,
            map,
            ground: Ground::default(),
            now: Instant::now(),
            size: SCREEN,
        }
    }

    fn look_at(&mut self, lat: f64, lon: f64, width_m: f64) {
        self.map.camera = map_window(lat, lon, width_m).map.camera;
    }

    fn frame(&mut self) -> Picture {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
            ..egui::RawInput::default()
        };
        let mut output = self.ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let tracks = crate::panels::map::Tracks {
                    shown: &[],
                    known: false,
                    now: self.now,
                };
                let map = GroundMap {
                    ground: self.ground,
                    pictures: &mut self.pictures,
                    dark: self.ground.dark(ui.visuals().dark_mode),
                };
                self.map.show(ui, tracks, map);
            });
        });
        output.textures_delta.clear();
        let mut text = String::new();
        for clipped in &output.shapes {
            collect_text(&clipped.shape, &mut text);
        }
        Picture {
            text,
            shapes: output.shapes.iter().map(|c| c.shape.clone()).collect(),
            clipped: output.shapes,
            pixels_per_point: output.pixels_per_point,
        }
    }

    /// A frame after `ms` of made-up time.
    fn after(&mut self, ms: u64) -> Picture {
        self.now += Duration::from_millis(ms);
        self.frame()
    }

    /// Answers everything that is asked for with `answer`, frame by frame, until
    /// nothing is awaited. Returns the last frame.
    fn fill_with(&mut self, answer: impl Fn(&'static Source, TileId) -> Answer) -> Picture {
        self.frame();
        for _ in 0..1_000 {
            while self.pictures.serve(self.now, &answer).is_some() {}
            let drawn = self.after(200);
            let sources = self.ground.layers();
            if self.pictures.wishes().is_empty()
                && !sources.iter().any(|source| self.pictures.waits(source))
            {
                return self.after(200);
            }
            drop(drawn);
        }
        panic!("the pictures do not end");
    }

    fn fill(&mut self) -> Picture {
        self.fill_with(|source, _| one_colour(source))
    }

    /// Answers all that may be asked now.
    fn answer(&mut self, answer: impl Fn() -> Answer) {
        while self.pictures.serve(self.now, |_, _| answer()).is_some() {}
    }
}

fn source_names(wishes: &[(&'static Source, TileId)]) -> Vec<&'static str> {
    let mut names: Vec<&str> = wishes.iter().map(|(source, _)| source.name).collect();
    names.sort_unstable();
    names.dedup();
    names
}

// Nothing is asked for before the view Map is opened.
#[test]
fn no_view_but_the_map_asks_for_pictures() {
    // The view at program start has no tab, so the loop below does not reach it.
    let mut app = App::offline();
    let ctx = app.ctx.clone();
    for _ in 0..FRAMES {
        frame(&ctx, Vec::new(), |ui| app.draw(ui));
    }
    assert!(app.view == View::Start);
    assert!(app.pictures.wishes().is_empty(), "at program start");

    let mut app = window_with_data();
    let ctx = app.ctx.clone();
    for (view, title) in View::ALL {
        if view == View::Map {
            continue;
        }
        app.view = view;
        for _ in 0..FRAMES {
            frame(&ctx, Vec::new(), |ui| app.draw(ui));
        }
        assert!(app.pictures.wishes().is_empty(), "{title}");
    }
}

// The pictures and names come at once, the coarse ones first, and nothing asks the user.
#[test]
fn the_map_asks_for_satellite_pictures_and_names_at_once() {
    let mut bench = Bench::new(20.0, 10.0, 17_000_000.0);
    bench.map.camera = None;
    let drawn = bench.frame();
    let wishes = bench.pictures.wishes();
    assert_eq!(
        source_names(&wishes),
        ["Names and borders", "Satellite pictures"]
    );
    let finest = wishes.iter().map(|(_, tile)| tile.z).max();
    assert!(
        wishes.first().map(|(_, tile)| tile.z) < finest,
        "{finest:?}"
    );
    assert!(!drawn.has("?"), "{}", drawn.text);
}

// With the built-in map chosen nothing is asked for, and the globe is drawn as before
// there were pictures: these counts and texts are of that drawing. Counted are the
// vertices of the shapes that are clipped to the globe: the map and the texts on it, not
// the buttons over it.
#[test]
fn the_built_in_map_alone_is_as_before() {
    let before = [82_511, 130_773, 139_572, 128_289, 115_527];
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for ((lat, lon, width), vertices) in HEAVY_VIEWS.into_iter().zip(before) {
            let mut bench = Bench::new(lat, lon, width);
            bench.ctx.set_theme(theme);
            bench.ground.base = Base::World;
            bench.frame();
            bench.frame();
            let drawn = bench.frame();
            let globe = bench.map.rect().expect("a frame was drawn");
            let drawn_vertices = drawn.globe_vertices(&bench.ctx, globe);
            assert_eq!(drawn_vertices, vertices, "{lat} {lon} {width}");
            assert!(bench.pictures.wishes().is_empty());
            assert!(drawn.has("Made with Natural Earth\n"), "{}", drawn.text);
            assert!(!drawn.has("Esri"), "{}", drawn.text);
        }
    }
}

#[test]
fn another_view_takes_the_wishes_back() {
    let mut app = map_window(PARIS.0, PARIS.1, 2_000.0);
    map_frame(&mut app, Vec::new());
    assert!(!app.pictures.wishes().is_empty());
    app.view = View::Dashboard;
    map_frame(&mut app, Vec::new());
    assert!(app.pictures.wishes().is_empty());
    // Back on the map the pictures are asked for again.
    app.view = View::Map;
    map_frame(&mut app, Vec::new());
    assert!(!app.pictures.wishes().is_empty());
}

// While the camera moves, pictures are asked for twice a second, and once when it rests.
#[test]
fn a_moving_camera_asks_now_and_then() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000.0);
    bench.frame();
    assert!(!bench.pictures.wishes().is_empty());
    let mut asked = Vec::new();
    let mut step = |bench: &mut Bench, ms: u64, at: u64| {
        bench.pictures.stop_wishes();
        bench.after(ms);
        if !bench.pictures.wishes().is_empty() {
            asked.push(at);
        }
    };
    // Eleven moves, one each 100 ms.
    for k in 1..=11 {
        bench.look_at(PARIS.0, PARIS.1 + 0.01 * k as f64, 2_000.0);
        step(&mut bench, 100, 100 * k);
    }
    step(&mut bench, 149, 1_249);
    step(&mut bench, 2, 1_251);
    step(&mut bench, 200, 1_451);
    assert_eq!(asked, [500, 1_000, 1_251]);
}

// Pictures that cover the view take the place of the land and the coasts and of the
// names of the cities. They lie over the sea and under the net of degrees.
#[test]
fn pictures_that_cover_the_view_replace_the_built_in_land() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000_000.0);
    let before = bench.frame();
    assert!(before.has("Paris"), "{}", before.text);
    let drawn = bench.fill();
    let land = egui::Color32::from_rgb(58, 68, 60);
    let coast = egui::Color32::from_rgb(111, 130, 114);
    let net = egui::Color32::from_white_alpha(14);
    let sea = egui::Color32::from_rgb(23, 50, 74);
    let has = |shape: &egui::Shape, colour: egui::Color32| match shape {
        egui::Shape::Mesh(mesh) => mesh.vertices.iter().any(|v| v.color == colour),
        egui::Shape::Rect(rect) => rect.fill == colour,
        egui::Shape::Path(path) => path.stroke.color == egui::epaint::ColorMode::Solid(colour),
        _ => false,
    };
    assert!(before.shapes.iter().any(|shape| has(shape, land)));
    assert!(before.shapes.iter().any(|shape| has(shape, coast)));
    assert!(!drawn.shapes.iter().any(|shape| has(shape, land)));
    assert!(!drawn.shapes.iter().any(|shape| has(shape, coast)));
    let textured = |shape: &egui::Shape| matches!(shape, egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default());
    let first = drawn.shapes.iter().position(textured).expect("pictures");
    let last = drawn.shapes.iter().rposition(textured).expect("pictures");
    let under = drawn.shapes.iter().rposition(|shape| has(shape, sea));
    let over = drawn.shapes.iter().position(|shape| has(shape, net));
    assert!(under.expect("the sea") < first && last < over.expect("the net"));
    for text in [
        "Powered by Esri\n",
        SATELLITE.attribution,
        NAMES.attribution,
    ] {
        assert!(drawn.has(text), "{text}: {}", drawn.text);
    }
    for text in ["Made with Natural Earth", "Paris", "Loading", "built-in"] {
        assert!(!drawn.has(text), "{text}: {}", drawn.text);
    }
}

// A proxy setting that cannot be read is said at once, and nothing is shown as loading.
#[test]
fn a_proxy_that_cannot_be_read_is_named() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000_000.0);
    bench.pictures = Pictures::with_client(&bench.ctx, None);
    bench.frame();
    let drawn = bench.after(10);
    let whole = "The proxy setting cannot be read. The built-in map is shown.\n";
    assert!(drawn.has(whole), "{}", drawn.text);
    let drawn = bench.after(2_000);
    assert!(drawn.has(whole), "{}", drawn.text);
    assert!(!drawn.has("Loading map"), "{}", drawn.text);
}

// One tile without any picture: the view is not covered, so the built-in land stays.
#[test]
fn a_hole_in_the_pictures_keeps_the_built_in_land() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000_000.0);
    bench.frame();
    let wishes = bench.pictures.wishes();
    let hole = wishes
        .iter()
        .filter(|(source, _)| **source == SATELLITE)
        .map(|&(_, tile)| tile)
        .max_by_key(|tile| tile.z)
        .expect("a tile");
    let drawn = bench.fill_with(|source, tile| {
        let above = std::iter::successors(Some(hole), |tile| tile.parent()).any(|t| t == tile);
        if *source == SATELLITE && above {
            Answer::Missing
        } else {
            one_colour(source)
        }
    });
    let land = egui::Color32::from_rgb(58, 68, 60);
    assert!(drawn.shapes.iter().any(|shape| {
        matches!(shape, egui::Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color == land))
    }));
    assert!(drawn.has("Powered by Esri\n"), "{}", drawn.text);
}

// The line says what keeps the pictures away, and that the built-in map is shown when no
// picture is there.
#[test]
fn a_service_that_fails_is_named_in_one_line() {
    type Fail = (fn() -> Answer, &'static str);
    let cases: [Fail; 3] = [
        (
            || Answer::NoAnswer,
            "No answer from the map service of Esri.",
        ),
        (
            || Answer::Refused,
            "The map service of Esri refuses the request.",
        ),
        (|| Answer::Busy(None), "The map service of Esri is busy."),
    ];
    for (answer, sentence) in cases {
        let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000_000.0);
        bench.frame();
        bench.answer(answer);
        let drawn = bench.after(10);
        let whole = format!("{sentence} The built-in map is shown.\n");
        assert!(drawn.has(&whole), "{whole}: {}", drawn.text);
        assert!(drawn.has("Made with Natural Earth\n"), "{}", drawn.text);

        // With pictures in view only the first sentence is said.
        let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000_000.0);
        bench.fill();
        bench.look_at(PARIS.0, PARIS.1, 200_000.0);
        bench.frame();
        bench.after(200);
        bench.answer(answer);
        let drawn = bench.after(10);
        assert!(drawn.has(&format!("{sentence}\n")), "{}", drawn.text);
        assert!(!drawn.has("built-in map is shown"), "{}", drawn.text);
    }
}

#[test]
fn pictures_that_take_more_than_a_second_are_said_to_load() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000_000.0);
    bench.frame();
    assert!(!bench.after(900).has("Loading map"));
    assert!(bench.after(200).has("Loading map\n"));
    let drawn = bench.fill();
    assert!(!drawn.has("Loading map"), "{}", drawn.text);
}

// Service pictures of level 19 have pixels of 0.1964 m there: on a view of 1,000 points
// they take 9.8 points at 20 m of width and 39.3 at 5 m.
#[test]
fn a_grid_comes_where_there_is_no_closer_picture() {
    for (width_m, closer) in [(20.0, true), (5.0, false)] {
        let mut bench = paris_bench(width_m);
        bench.ground.names = false;
        let drawn = bench.fill_with(up_to(19));
        assert_eq!(
            drawn.has("No closer picture here."),
            !closer,
            "{}",
            drawn.text
        );
        assert_eq!(drawn.has("Grid "), !closer, "{}", drawn.text);
        assert_eq!(drawn.lines() == 0, closer, "{width_m}: {}", drawn.lines());
        assert!(!drawn.has("no detail"), "{}", drawn.text);
        // The colour of the pictures fades by 1 - (log2(39.3) - 4) / 2 = 0.35.
        let alpha = if closer { 255 } else { 90 };
        let colours: Vec<u8> = drawn
            .pictures()
            .iter()
            .flat_map(|mesh| mesh.vertices.iter().map(|v| v.color.a()))
            .collect();
        assert!(colours.iter().all(|&a| a.abs_diff(alpha) <= 2), "{width_m}");
        assert!(!colours.is_empty());
    }
}

/// A view of `width_m` over Paris in a window whose map is 1,000 points wide.
fn paris_bench(width_m: f64) -> Bench {
    let mut bench = Bench::new(PARIS.0, PARIS.1, width_m);
    bench.size = egui::vec2(1016.0, 700.0);
    bench
}

/// As [`paris_bench`], after the whole Earth was seen with all its pictures, without
/// names.
fn after_the_whole_earth() -> Bench {
    let mut bench = paris_bench(2_000.0);
    bench.ground.names = false;
    bench.look_at(20.0, 10.0, 17_000_000.0);
    bench.fill();
    bench
}

/// The opacity of each vertex of the pictures.
fn alphas(drawn: &Picture) -> Vec<u8> {
    let meshes = drawn.pictures().into_iter();
    meshes
        .flat_map(|mesh| mesh.vertices.iter().map(|v| v.color.a()))
        .collect()
}

fn all_near(drawn: &Picture, alpha: u8) -> bool {
    let all = alphas(drawn);
    !all.is_empty() && all.iter().all(|a| a.abs_diff(alpha) <= 2)
}

/// Answers with a picture up to level `last` and with none above.
fn up_to(last: u8) -> impl Fn(&'static Source, TileId) -> Answer {
    move |source, tile| {
        if tile.z > last {
            Answer::Missing
        } else {
            one_colour(source)
        }
    }
}

/// Goes to 5 m over Paris and answers one request at a time, up to level 19, until
/// nothing was awaited for 200 ms. Every frame before the picture of the tile in the
/// middle arrived has its pictures in full colour and neither grid nor text.
fn jump_close(bench: &mut Bench) -> Picture {
    let middle = TileId {
        z: 19,
        x: 265_485,
        y: 180_365,
    };
    bench.look_at(PARIS.0, PARIS.1, 5.0);
    let mut drawn = bench.frame();
    let mut arrived = false;
    let mut quiet = 0;
    for _ in 0..10_000 {
        if !arrived {
            let text = &drawn.text;
            assert!(!text.contains("Grid "), "{text}");
            assert!(!text.contains("No closer picture here."), "{text}");
            assert!(!text.contains("no detail"), "{text}");
            assert_eq!(drawn.lines(), 0, "{text}");
            assert!(all_near(&drawn, 255), "{:?}", alphas(&drawn).first());
        }
        let served = bench.pictures.serve(bench.now, up_to(19));
        arrived |= served.is_some_and(|(source, tile)| *source == SATELLITE && tile == middle);
        quiet = if served.is_some() { 0 } else { quiet + 10 };
        drawn = bench.after(10);
        if quiet >= 200 {
            assert!(arrived);
            return drawn;
        }
    }
    panic!("the pictures do not end");
}

fn has_grid_and_no_closer_picture(drawn: &Picture) {
    assert!(drawn.has("No closer picture here."), "{}", drawn.text);
    assert!(drawn.has("Grid "), "{}", drawn.text);
    assert!(drawn.lines() > 0, "{}", drawn.text);
    assert!(all_near(drawn, 90), "{:?}", alphas(drawn).first());
}

// Pictures on their way are shown in full colour: no grid and no text in between. After
// the end, and while a view that moves a little waits, the text and the grid stay.
#[test]
fn a_jump_from_far_shows_no_grid_until_the_pictures_are_there() {
    let mut bench = after_the_whole_earth();
    let drawn = jump_close(&mut bench);
    has_grid_and_no_closer_picture(&drawn);
    // Five moves of 2 m to the east, with no answer.
    for step in 1..=5 {
        let east = PARIS.1 + f64::from(step) * 2.7256e-5;
        bench.look_at(PARIS.0, east, 5.0);
        has_grid_and_no_closer_picture(&bench.after(10));
    }
}

// A service without answer brings no closer picture: the built-in map is what counts.
#[test]
fn a_silent_service_near_the_ground_is_not_called_too_coarse() {
    let mut bench = after_the_whole_earth();
    bench.look_at(PARIS.0, PARIS.1, 20.0);
    bench.frame();
    bench.after(200);
    bench.answer(|| Answer::NoAnswer);
    let drawn = bench.after(10);
    for text in [
        "Grid ",
        "The built-in map has no detail here.",
        "No answer from the map service of Esri.",
    ] {
        assert!(drawn.has(text), "{text}: {}", drawn.text);
    }
    assert!(!drawn.has("No closer picture here."), "{}", drawn.text);
}

// Pictures that are too coarse to show give way to the built-in map, not to bare ground.
#[test]
fn faded_pictures_leave_the_built_in_land_in_view() {
    let mut bench = after_the_whole_earth();
    bench.look_at(PARIS.0, PARIS.1, 200_000.0);
    bench.frame();
    bench.after(200);
    bench.answer(|| Answer::NoAnswer);
    let drawn = bench.after(10);
    let land = egui::Color32::from_rgb(58, 68, 60);
    let has_land = drawn.shapes.iter().any(|shape| match shape {
        egui::Shape::Mesh(mesh) => mesh.vertices.iter().any(|v| v.color == land),
        _ => false,
    });
    assert!(has_land, "{}", drawn.text);
    assert!(!drawn.has("Grid "), "{}", drawn.text);
    let sentence = "No answer from the map service of Esri.";
    assert!(drawn.has(sentence), "{}", drawn.text);
}

// Names that end at a coarser level than the pictures under them fade by their own size.
#[test]
fn names_fade_by_their_own_pictures() {
    let names_to_17 = |source: &'static Source, tile: TileId| {
        if *source == NAMES && tile.z > 17 {
            Answer::Missing
        } else {
            one_colour(source)
        }
    };
    let mut bench = paris_bench(20.0);
    let drawn = bench.fill_with(names_to_17);
    assert!(all_near(&drawn, 255), "{}", drawn.text);
    assert!(drawn.has(SATELLITE.attribution), "{}", drawn.text);
    assert!(!drawn.has(NAMES.attribution), "{}", drawn.text);

    let mut bench = paris_bench(100.0);
    let all = alphas(&bench.fill_with(names_to_17));
    let near = |alpha: u8| all.iter().any(|a| a.abs_diff(alpha) <= 2);
    assert!(near(255) && near(131), "{}", all.len());
    assert!(
        all.iter()
            .all(|a| a.abs_diff(255) <= 2 || a.abs_diff(131) <= 2)
    );
}

#[test]
fn sharp_names_stay_where_the_pictures_under_them_are_gone() {
    let mut bench = paris_bench(5.0);
    let drawn = bench.fill_with(|source, tile| {
        if *source == SATELLITE && tile.z > 17 {
            Answer::Missing
        } else {
            one_colour(source)
        }
    });
    assert!(all_near(&drawn, 255), "{}", drawn.text);
    assert!(drawn.has(NAMES.attribution), "{}", drawn.text);
    assert!(!drawn.has(SATELLITE.attribution), "{}", drawn.text);
    assert!(drawn.has("No closer picture here."), "{}", drawn.text);
}

// The texts take the look of the chosen map, not of the theme of the program.
#[test]
fn the_look_of_the_texts_goes_by_the_chosen_map() {
    let dark = egui::Visuals::dark().text_color();
    let light = egui::Visuals::light().text_color();
    for (theme, base, colour) in [
        (egui::Theme::Light, Base::Satellite, dark),
        (egui::Theme::Dark, Base::Streets, light),
        (egui::Theme::Dark, Base::Topographic, light),
        (egui::Theme::Light, Base::World, light),
        (egui::Theme::Dark, Base::World, dark),
    ] {
        let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000_000.0);
        bench.ctx.set_theme(theme);
        bench.ground.base = base;
        let drawn = bench.fill();
        let colours: Vec<egui::Color32> = drawn
            .shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text().ends_with(" km") => {
                    Some(text.galley.job.sections.first()?.format.color)
                }
                _ => None,
            })
            .collect();
        assert_eq!(colours, [colour], "{base:?}");
    }
}

/// The texts on the map of one frame of `app` with their places.
fn map_texts(app: &mut App, size: egui::Vec2) -> Vec<(String, egui::Rect)> {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let rect = app.map.rect().expect("drawn");
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => {
                Some((text.galley.text().to_owned(), text.visual_bounding_rect()))
            }
            _ => None,
        })
        .filter(|(_, at)| rect.intersects(*at))
        .collect()
}

/// Draws `app` in a window of `size` and answers its wishes until all pictures are there.
fn fill_app(app: &mut App, size: egui::Vec2) {
    let ctx = app.ctx.clone();
    for _ in 0..500 {
        frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui));
        while app
            .pictures
            .serve(Instant::now(), |source, _| one_colour(source))
            .is_some()
        {}
        let sources = app.ground.layers();
        if !sources.iter().any(|source| app.pictures.waits(source)) {
            frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui));
            return;
        }
    }
    panic!("the pictures do not end");
}

/// The middle of the widget that a screen reader calls `label` in a window of `size`,
/// and a click on it.
fn click_spoken(app: &mut App, size: egui::Vec2, label: &str) {
    app.ctx.enable_accesskit();
    let ctx = app.ctx.clone();
    let input = |events| egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input(Vec::new()), |ui| app.draw(ui));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("an update");
    let bounds = update
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("no widget {label}"));
    let scale = f64::from(output.pixels_per_point);
    let at = egui::pos2(
        ((bounds.x0 + bounds.x1) / 2.0 / scale) as f32,
        ((bounds.y0 + bounds.y1) / 2.0 / scale) as f32,
    );
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![egui::Event::PointerMoved(at)],
        vec![button(true)],
        vec![button(false)],
        Vec::new(),
    ] {
        frame_of(&ctx, size, events, |ui| app.draw(ui));
    }
}

// The link stays whole, no two texts of the map touch, and a click shows the whole text
// of each drawn source.
#[test]
fn the_sources_of_the_pictures_are_named_at_the_bottom() {
    let roads = Ground {
        roads: true,
        ..Ground::default()
    };
    let base = |base| Ground {
        base,
        ..Ground::default()
    };
    let choices = [
        Ground::default(),
        roads,
        base(Base::Streets),
        base(Base::Topographic),
        base(Base::World),
    ];
    for size in [SCREEN, egui::vec2(800.0, 500.0)] {
        for ground in choices {
            for width in [20.0, 2_000_000.0] {
                let mut app = map_window(PARIS.0, PARIS.1, width);
                app.ground = ground;
                fill_app(&mut app, size);
                let texts = map_texts(&mut app, size);
                for (i, (text, at)) in texts.iter().enumerate() {
                    for (other, place) in &texts[i + 1..] {
                        assert!(
                            !at.intersects(*place),
                            "{size:?} {width} {text} / {other}: {at} {place}"
                        );
                    }
                }
                let link = texts.iter().any(|(text, _)| text == "Powered by Esri");
                assert_eq!(link, ground.base != Base::World, "{texts:?}");
                if !link {
                    continue;
                }
                click_spoken(&mut app, size, "Map sources");
                let ctx = app.ctx.clone();
                let drawn = frame_of(&ctx, size, Vec::new(), |ui| app.draw(ui));
                for source in ground.layers() {
                    let twice = drawn.text.matches(source.attribution).count() >= 2;
                    assert!(twice, "{size:?} {}: {}", source.name, drawn.text);
                }
            }
        }
    }
}

// The addresses of the pictures tell which place is looked at, so no text holds one. The
// link opens the page of the service.
#[test]
fn no_text_of_the_window_holds_an_address() {
    let mut app = map_window(PARIS.0, PARIS.1, 2_000.0);
    let status = app.entry().model.status.clone();
    let ctx = app.ctx.clone();
    let mut texts = String::new();
    frame(&ctx, Vec::new(), |ui| app.draw(ui));
    while app
        .pictures
        .serve(Instant::now(), |_, _| Answer::NoAnswer)
        .is_some()
    {}
    texts += &frame(&ctx, Vec::new(), |ui| app.draw(ui)).text;
    assert!(texts.contains("No answer"), "{texts}");
    let mut app = map_window(PARIS.0, PARIS.1, 2_000.0);
    fill_app(&mut app, SCREEN);
    click_spoken(&mut app, SCREEN, "Map sources");
    texts += &frame(&app.ctx.clone(), Vec::new(), |ui| app.draw(ui)).text;
    assert_eq!(app.entry().model.status, status);
    for part in ["http", "arcgisonline", "/tile/"] {
        assert!(!texts.contains(part), "{part}: {texts}");
    }
    app.ctx.enable_accesskit();
    let at = spoken(&mut app, "Powered by Esri");
    let ctx = app.ctx.clone();
    let mut opened = Vec::new();
    for pressed in [None, Some(true), Some(false)] {
        let event = match pressed {
            None => egui::Event::PointerMoved(at),
            Some(pressed) => egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        };
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            events: vec![event],
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        opened.extend(output.platform_output.commands);
    }
    let links: Vec<String> = opened
        .iter()
        .filter_map(|command| match command {
            egui::OutputCommand::OpenUrl(open) => Some(open.url.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(links, ["https://www.esri.com"]);
}

// The limits of the pictures and of the whole map in the views with much to draw, in a
// window of 1280 x 800 points on a screen of two pixels for a point.
#[test]
fn pictured_views_stay_within_their_vertices() {
    for (roads, most) in [(false, 25_000), (true, 38_000)] {
        for (lat, lon, width) in HEAVY_VIEWS {
            let mut app = map_window(lat, lon, width);
            app.ctx.set_pixels_per_point(2.0);
            app.ground.roads = roads;
            // Nothing has arrived: the built-in map.
            let all = app_vertices(&mut app).1;
            assert!(all <= 175_000, "{lat} {lon} {width}: {all}");
            fill_app(&mut app, SCREEN);
            let (pictures, all) = app_vertices(&mut app);
            println!("{roads} {lat} {lon} {width}: {pictures} of {all} vertices");
            assert!(pictures > 0 && pictures <= most, "{width}: {pictures}");
            assert!(all <= 60_000, "{lat} {lon} {width}: {all}");
        }
    }
}

/// The vertices of the pictures and of the whole window in one frame of `app`.
fn app_vertices(app: &mut App) -> (usize, usize) {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let pictures = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                Some(mesh.vertices.len())
            }
            _ => None,
        })
        .sum();
    let all = ctx
        .tessellate(output.shapes, output.pixels_per_point)
        .iter()
        .map(|p| match &p.primitive {
            egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.len(),
            _ => 0,
        })
        .sum();
    (pictures, all)
}

// Many more tiles lie in view at the pole than pictures are kept for later. A view that
// does not move keeps all of them, asks for none again and makes its shapes once.
#[test]
fn a_still_view_keeps_the_pictures_of_its_tiles() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000.0);
    bench.fill();
    bench.look_at(90.0, 0.0, 20.0);
    bench.fill();
    let textures = bench.ctx.tex_manager();
    let held = textures.read().num_allocated();
    assert!(held > 500, "{held}");
    let made = bench.map.made;
    for _ in 0..50 {
        let drawn = bench.after(100);
        assert!(drawn.has("No closer picture here."), "{}", drawn.text);
        assert!(drawn.pictures().is_empty());
        assert_eq!(textures.read().num_allocated(), held);
        assert!(bench.pictures.wishes().is_empty());
    }
    assert_eq!(bench.map.made, made);
}

#[test]
fn a_still_view_lists_its_tiles_once() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000.0);
    for _ in 0..50 {
        bench.after(100);
    }
    assert_eq!(bench.map.listings(), 2);
    bench.size = egui::vec2(1100.0, 700.0);
    bench.after(100);
    assert_eq!(bench.map.listings(), 4);
}

// A tile that the service does not have stays on the coarser picture, and nothing is said.
#[test]
fn a_tile_without_a_closer_picture_says_nothing() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000.0);
    bench.frame();
    let finest = bench.pictures.wishes().iter().map(|(_, tile)| tile.z).max();
    bench.fill_with(|source, tile| {
        if *source == SATELLITE && Some(tile.z) == finest {
            Answer::Missing
        } else {
            one_colour(source)
        }
    });
    for _ in 0..30 {
        let drawn = bench.after(100);
        assert!(!drawn.has("Loading map"), "{}", drawn.text);
        assert!(!drawn.has("map service"), "{}", drawn.text);
        assert!(bench.pictures.wishes().is_empty());
    }
}

// After a failure the pictures are asked for again without a move, and the line goes.
#[test]
fn pictures_are_asked_for_again_after_a_failure() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000.0);
    bench.frame();
    bench.answer(|| Answer::NoAnswer);
    let drawn = bench.after(200);
    assert!(drawn.has("No answer"), "{}", drawn.text);
    assert!(!bench.pictures.wishes().is_empty());
    bench.now += Duration::from_secs(2);
    let drawn = bench.fill();
    assert!(!drawn.has("No answer"), "{}", drawn.text);
    assert!(!drawn.pictures().is_empty());
}

// The one picture that failed is left when all others are there. Without a move of the
// view it is wished for again, and asked for after the pause.
#[test]
fn the_one_picture_that_failed_is_asked_for_again() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000.0);
    bench.frame();
    while bench.pictures.wishes().len() > 1 {
        let served = bench
            .pictures
            .serve(bench.now, |source, _| one_colour(source));
        assert!(served.is_some());
        bench.after(10);
    }
    let failed = bench.pictures.serve(bench.now, |_, _| Answer::NoAnswer);
    let failed = failed.expect("one picture is left");
    bench.after(200);
    assert_eq!(bench.pictures.wishes(), vec![failed]);
    bench.now += Duration::from_secs(2);
    let served = bench
        .pictures
        .serve(bench.now, |source, _| one_colour(source));
    assert_eq!(served, Some(failed));
}

#[test]
fn the_built_in_map_takes_the_wishes_back_at_once() {
    let mut bench = Bench::new(PARIS.0, PARIS.1, 2_000.0);
    bench.frame();
    assert!(!bench.pictures.wishes().is_empty());
    bench.ground.base = Base::World;
    bench.after(10);
    assert!(bench.pictures.wishes().is_empty());
}

// In a view too narrow for the link beside the scale bar, the line moves up and stays
// whole. The buttons keep the view 240 points wide; over 320 m its bar is 150 points
// long then.
#[test]
fn the_link_moves_up_where_it_does_not_fit() {
    for (width, above) in [(600.0, false), (200.0, true)] {
        let mut bench = Bench::new(PARIS.0, PARIS.1, 320.0);
        bench.size = egui::vec2(width, 300.0);
        let drawn = bench.fill();
        let bottom = |wanted: &dyn Fn(&str) -> bool| {
            drawn
                .clipped
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if wanted(text.galley.text()) => {
                        Some(text.visual_bounding_rect().bottom())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{}", drawn.text))
        };
        let scale = bottom(&|text| text.ends_with(" m") || text.ends_with(" km"));
        let link = bottom(&|text| text == "Powered by Esri");
        assert_eq!(link < scale, above, "{width}");
    }
}

/// The paths of two or more points in `shape`: their points, width and colour.
fn paths(shape: &egui::Shape, out: &mut Vec<(Vec<egui::Pos2>, f32, egui::Color32)>) {
    match shape {
        egui::Shape::Path(path) => {
            if let egui::epaint::ColorMode::Solid(color) = path.stroke.color {
                out.push((path.points.clone(), path.stroke.width, color));
            }
        }
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| paths(shape, out)),
        _ => (),
    }
}

// Old values far from the new ones, and a change between them: no painted line joins the
// two sides, and a plot whose newest point is older than 3 s is grey on both sides, as
// painted. The mark keeps the colour of the text.
#[test]
fn the_painted_lines_of_the_difference_plot_end_at_the_mark() {
    let series = [
        egui::Color32::from_rgb(66, 133, 244),
        egui::Color32::from_rgb(244, 160, 0),
    ];
    let grey = egui::Color32::GRAY;
    let old = crate::compare::Difference {
        east: 100.0,
        north: 0.0,
        up: 60.0,
    };
    let new = crate::compare::Difference {
        east: 1.0,
        north: 0.0,
        up: -40.0,
    };
    // Age in s of the first of the new samples, the colours of the lines and the
    // pieces of each.
    for (new_age, colors, pieces) in [
        (Some(3), series, 2),
        (Some(30), [grey; 2], 2),
        (None, [grey; 2], 1),
    ] {
        let mut app = spp_app(true, true);
        let now = Instant::now();
        let ago = |s| {
            now.checked_sub(Duration::from_secs(s))
                .expect("the clock is older than 300 s")
        };
        for age in [300, 299, 298] {
            app.entry_mut().model.history.push_difference(ago(age), old);
        }
        app.entry_mut().model.history.mark_weight(ago(150), true);
        if let Some(first) = new_age {
            for age in [first, first - 1, first - 2] {
                app.entry_mut().model.history.push_difference(ago(age), new);
            }
        }
        map_shapes(&mut app);
        let text = app.ctx.global_style().visuals.text_color();
        let mut painted = Vec::new();
        for shape in map_shapes(&mut app) {
            paths(&shape, &mut painted);
        }
        let marks: Vec<f32> = painted
            .iter()
            .filter(|(p, _, color)| *color == text && p.len() == 2 && p[0].x == p[1].x)
            .map(|(p, ..)| p[0].x)
            .collect();
        assert_eq!(marks.len(), 1, "{new_age:?}: the line of the mark");
        let lines: Vec<_> = painted
            .iter()
            .filter(|(_, _, color)| *color == grey || series.contains(color))
            .collect();
        for (points, ..) in &lines {
            let left = points.iter().filter(|p| p.x < marks[0]).count();
            assert!(
                left == 0 || left == points.len(),
                "{new_age:?}: a line crosses the mark"
            );
        }
        let count = |color| lines.iter().filter(|line| line.2 == color).count();
        for color in colors {
            let shared = colors.iter().filter(|&&other| other == color).count();
            assert_eq!(count(color), pieces * shared, "{new_age:?} {color:?}");
        }
        assert_eq!(lines.len(), 2 * pieces, "{new_age:?}");
    }
}

// Tracks on the far side of the globe have neither a newest point nor a ring.
#[test]
fn tracks_behind_the_earth_have_no_newest_point_and_no_ring() {
    let seen_from = |lon: f64| {
        let mut app = map_window(0.0, lon, 17_000_000.0);
        app.map.stay();
        let place = Geodetic::from_raw([0.0, 0.0, 0.0]);
        let ecef = geodetic_to_ecef(&place).into_array();
        for origin in [TrackOrigin::RAW, TrackOrigin::PROCESSED] {
            let point = TrackPoint::new(None, ecef, SolutionKind::Single);
            app.entry_mut()
                .model
                .tracks
                .push(origin, point, Instant::now());
        }
        map_frame(&mut app, Vec::new());
        // The rows of the left panel have the same names, so only one text of both counts.
        let names = map_shapes(&mut app).iter().any(
            |shape| matches!(shape, egui::Shape::Text(text) if text.galley.text() == RING_NAMES),
        );
        (names, !circles(&mut app, 6.0).is_empty())
    };
    assert_eq!(seen_from(0.0), (true, true));
    assert_eq!(seen_from(180.0), (false, false));
}
