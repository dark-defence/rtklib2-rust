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

use super::tests::{hp, ver_decoded};
use super::*;
use crate::config_model::tests::loaded;
use crate::config_model::{Confirm, ItemStatus, confirm_text, reset_name};
use crate::live_spp::tests::{ecef, failed, solved, solved_with_offsets, update};
use crate::live_spp::{SppRun, StoreSummary};
use crate::map::projection::{Camera, Projection};
use crate::message::Decoded;
use crate::panels::config::show as show_config;
use crate::panels::map::MapView;
use crate::session::{ResetKind, StreamStats, TagIssuer};
use crate::track::{SolutionKind, TrackPoint};
use rtklib2_formats::ubx::cfg::{KeyId, RawValue, keys};

/// The size of the made-up screen in points.
const SCREEN: egui::Vec2 = egui::vec2(1280.0, 800.0);

/// How many frames each state is drawn.
const FRAMES: usize = 2;

/// What a frame left: the texts that it drew, and whether it made an AccessKit update.
struct Drawn {
    text: String,
    accesskit: bool,
}

/// The texts that egui draws for a clash of two widget ids in a debug build
/// (`egui-0.38.0/src/context.rs`, `check_for_id_clash`: line 1517 "Double use of", line
/// 1519 "First use of", line 1520 "Second use of"). The check is on when debug
/// assertions are on (`memory/mod.rs:347`). It shows text, it does not panic.
const ID_CLASH_TEXTS: [&str; 3] = ["Double use of", "First use of", "Second use of"];

impl Drawn {
    fn has(&self, part: &str) -> bool {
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
fn frame(ctx: &egui::Context, events: Vec<egui::Event>, draw: impl FnMut(&mut egui::Ui)) -> Drawn {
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
    let mut app = App::new(egui::Context::default());
    app.model.begin_connect("/dev/x", TagIssuer::default(), &[]);
    // `begin_connect` resets the model: the configuration comes after it.
    app.model.config = ram_model();
    app.model.apply(Event::Opened);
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
        app.model.apply(Event::Message(message, now));
    }
    app.model.apply(Event::Stats(StreamStats {
        bytes_read: 1000,
        reader: ReaderStats::default(),
        dropped_events: 0,
        recorded_bytes: 500,
    }));
    app.model
        .apply(Event::RecordingStarted(PathBuf::from("a.ubx")));
    app
}

/// Draws every view for `FRAMES` frames. Returns the last frame of each view with its
/// title. The window must not open a session and must not change its status.
fn draw_every_view(app: &mut App) -> Vec<(&'static str, Drawn)> {
    // The context of the app, as in the program: a lock call on it inside `draw` is seen.
    let ctx = app.ctx.clone();
    let status = app.model.status.clone();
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
    assert!(app.session.is_none(), "drawing opened a session");
    assert_eq!(app.model.status, status, "drawing changed the status");
    assert!(
        app.model.take_outbox().is_empty(),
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
    let mut app = App::new(egui::Context::default());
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
    assert_eq!(app.model.status, STATUS_NOT_CONNECTED);
    for (title, drawn) in &drawn {
        assert!(drawn.has("\nLayers\n"), "{title}");
        assert!(drawn.has("appear here after Connect."), "{title}");
    }
}

/// [`window_with_data`] with two solutions of rtklib2, 2e-5 deg apart in latitude.
fn window_with_two_tracks() -> App {
    let mut app = window_with_data();
    app.model.start_spp(SppRun::test(1));
    let events = vec![
        solved(1.0, ecef(0.0, 0.0, 10.0)),
        solved(2.0, ecef(2e-5, 0.0, 10.0)),
    ];
    app.model
        .apply(Event::Spp(update(1, events, Instant::now())));
    app
}

// The receiver points lie at latitude 0 and 1e-5 deg, so each is 0.55 m from their mean;
// those of rtklib2 are 2e-5 deg apart, 1.11 m from their mean (1 deg of latitude is
// 110,574 m at the equator).
fn assert_two_tracks(drawn: &[(&'static str, Drawn)], title: &str) {
    for (view, drawn) in drawn {
        for text in [title, "\nreceiver\n", "rtklib2 single", "0.55 m", "1.11 m"] {
            assert!(drawn.has(text), "{view}: {text}: {}", drawn.text);
        }
    }
}

#[test]
fn every_view_lists_the_two_tracks_in_both_themes_and_after_the_end() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut app = window_with_two_tracks();
        app.ctx.set_theme(theme);
        assert_two_tracks(&draw_every_view(&mut app), "receiver, live");
        app.model
            .apply(Event::Disconnected("Disconnected: gone".to_owned()));
        assert_two_tracks(&draw_every_view(&mut app), "receiver, last connection");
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
fn place_of(app: &mut App, text: &str) -> egui::Pos2 {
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
    place_of(&mut app, "rtklib2 single");
    let row = place_of(&mut app, "rtklib2 single");
    let mut drawn = frame(&ctx, vec![egui::Event::PointerMoved(row)], |ui| {
        app.draw(ui)
    });
    for _ in 0..FRAMES {
        drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    }
    assert!(drawn.has("2 points\n"), "{}", drawn.text);
    assert!(drawn.has("GPST\nsingle 2"), "{}", drawn.text);
}

// A low window scrolls its left panel down to the list. At 500 points the whole panel
// fits; at 300 points the list is below the edge until the wheel moves.
#[test]
fn a_low_window_scrolls_to_the_list_of_tracks() {
    for (height, hidden_before) in [(500.0, false), (300.0, true)] {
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
    assert!(app.model.status.starts_with("Recording to"));
    let drawn = draw_every_view(&mut app);
    assert_views_with_data(&drawn);
    // AccessKit is off by default: no frame makes an update (the tests with AccessKit
    // on assert the opposite).
    assert!(drawn.iter().all(|(_, view)| !view.accesskit));
}

#[test]
fn every_view_draws_after_the_connection_ended() {
    let mut app = window_with_data();
    assert!(app.model.apply(Event::Disconnected("x".to_owned())));
    app.model.mark_ended(Instant::now());
    assert!(app.model.has_ended());
    let drawn = draw_every_view(&mut app);
    assert_eq!(app.model.status, "x");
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
    let mut app = App::new(egui::Context::default());
    app.view = View::Rtklib2;
    assert!(
        app.spp_switch.set(on, false).is_empty(),
        "no session: no step"
    );
    assert_eq!(app.spp_switch.is_on(), on);
    if connected {
        app.model.begin_connect("/dev/x", TagIssuer::default(), &[]);
        app.model.apply(Event::Opened);
        app.model.spp.start(SppRun::test(1));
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
    let status = app.model.status.clone();
    let boxes = (app.spp_switch.is_on(), app.spp_switch.is_weighted());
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
    assert!(app.session.is_none(), "drawing opened a session");
    // The outbox cannot see an SPP request (it goes through `queue_automatic`, which does
    // nothing without a session); the guard against a step of the SPP switch is the
    // unchanged switch, checked below.
    assert!(
        app.model.take_outbox().is_empty(),
        "drawing queued a request"
    );
    assert_eq!(app.model.status, status, "drawing changed the status");
    assert_eq!(
        (app.spp_switch.is_on(), app.spp_switch.is_weighted()),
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
    app.model.spp.start(SppRun::test(1));
    app.model.apply(spp_solution(Instant::now(), gps_store()));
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
    app.model.apply(Event::Spp(update(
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
    app.model.apply(Event::Spp(event));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("No solution: too few satellites: 3 used"));
    assert!(drawn.has("ephemerides: GPS 9"));
}

#[test]
fn the_rtklib2_view_draws_a_solution_with_a_pair() {
    let mut app = spp_app(true, true);
    let at = Instant::now();
    app.model.apply(spp_fix(at));
    app.model.apply(spp_solution(at, gps_store()));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("Solution"));
    // The point is 1e-5 deg north of the receiver: 1.1057 m (test
    // `difference_of_a_point_north_at_the_equator` of `compare.rs`).
    assert!(drawn.has("N 1.106 m"), "{}", drawn.text);
    assert!(drawn.has("rtklib2 minus receiver"));
    assert!(drawn.has("1 with a solution, 0 without, 1 paired"));
    assert_eq!(app.model.history.differences(at).count(), 1);
}

// A change of the weight keeps the old points under a mark; the values of the title are
// those of the pair of the new run, which comes 1 ms after the click.
#[test]
fn the_rtklib2_view_draws_a_mark_at_a_change_of_the_weight() {
    let mut app = spp_app(true, true);
    let at = Instant::now();
    app.model.apply(spp_fix(at));
    app.model.apply(spp_solution(at, gps_store()));
    let steps = app.spp_switch.set_weight(false, true);
    app.do_spp_steps(steps);
    let run = app.model.spp.run().expect("a run");
    let later = Instant::now() + Duration::from_millis(1);
    app.model.apply(spp_fix(later));
    let mut new = update(1, vec![solved(1.0, ecef(1e-5, 0.0, 10.0))], later);
    new.run = run;
    app.model.apply(Event::Spp(new));
    assert_eq!(app.model.history.differences(later).count(), 2);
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
                app.model.history.push_difference(at, difference);
                if second < 4 {
                    let click = at + Duration::from_millis(500);
                    app.model.history.mark_weight(click, second % 2 == 1);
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
        app.model.apply(spp_fix(at));
        app.model.apply(spp_solution(at, gps_store()));
        assert_eq!(app.model.history.differences(at).count(), 1);
        app.model.apply(Event::Spp(update(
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
        let steps = app.spp_switch.set(false, true);
        app.do_spp_steps(steps);
        assert!(draw_spp(&mut app).has("rtklib2 SPP is off."));
        let steps = app.spp_switch.set(true, true);
        app.do_spp_steps(steps);
        assert!(draw_spp(&mut app).has("Waiting for RXM-RAWX"));
        assert_eq!(app.model.spp.stopped(), None);
        assert!(app.model.spp.newest().is_none());
    }
}

#[test]
fn the_rtklib2_view_draws_a_solution_without_a_pair() {
    let mut app = spp_app(true, true);
    app.model.apply(spp_solution(Instant::now(), gps_store()));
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
    app.model.apply(spp_fix(old));
    app.model.apply(spp_solution(old, gps_store()));
    let view =
        crate::panels::rtklib2::spp_view(&app.model.spp, &app.spp_switch, true, Instant::now());
    assert!(
        view.grey,
        "premise: the values are older than the stale limit"
    );
    assert!(!app.model.spp.any_fresh(Instant::now()));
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
    app.model.apply(Event::Spp(event));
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
    app.model.apply(Event::Spp(event));
    let drawn = draw_spp(&mut app);
    assert!(drawn.has("Solution"));
    assert!(drawn.has("\nother systems\n"));
    assert!(drawn.has("\nGLONASS, Galileo, QZSS, BeiDou\n"));
}

// A solution that used no other system.
#[test]
fn the_rtklib2_view_draws_a_solution_with_no_other_system() {
    let mut app = spp_app(true, true);
    app.model.apply(spp_solution(Instant::now(), gps_store()));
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
        let before = (app.spp_switch.is_on(), app.spp_switch.is_weighted());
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
        let after = (app.spp_switch.is_on(), app.spp_switch.is_weighted());
        assert_eq!(after, expected, "{label}");
        assert_eq!(app.model.spp.run(), None, "{label}");
        assert!(app.model.take_outbox().is_empty(), "{label}");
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
            app.spp_switch.set_weight(weighted, false);
            app.model.spp.start(SppRun::test_with(1, weighted));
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

// ---- the view Map --------------------------------------------------------------------

/// A window on the view Map with the camera over `lat`, `lon` (deg), `width_m` wide.
fn map_window(lat: f64, lon: f64, width_m: f64) -> App {
    let mut app = App::new(egui::Context::default());
    app.view = View::Map;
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
            assert!(app.session.is_none() && app.model.take_outbox().is_empty());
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
fn map_frame(app: &mut App, events: Vec<egui::Event>) {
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
    app.model.start_spp(SppRun::test(2));
    app.model.apply(Event::Spp(update(
        2,
        vec![solved(3.0, ecef(1.0, 1.0, 10.0))],
        Instant::now(),
    )));
    map_frame(&mut app, Vec::new());
    assert_eq!(app.map.camera, Some(there));
    app.model.begin_connect("/dev/x", TagIssuer::default(), &[]);
    map_frame(&mut app, Vec::new());
    assert_eq!(app.map.camera, Some(there));

    let mut app = App::new(egui::Context::default());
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
    app.model = window_with_two_tracks().model;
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

/// The text of the ring around two tracks that are far.
const RING_NAMES: &str = "receiver\nrtklib2 single";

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
            assert_eq!(drawn.has(RING_NAMES), far, "{width}: {}", drawn.text);
            assert!(drawn.has("Go to tracks") && drawn.accesskit);
            assert!(app.session.is_none() && app.model.take_outbox().is_empty());
        }
    }
    let mut app = map_with_two_tracks(17_000_000.0);
    app.layers.hide(TrackOrigin::Rtklib2);
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(!drawn.has(RING_NAMES), "{}", drawn.text);
    assert!(drawn.has("rtklib2 single"), "the row stays: {}", drawn.text);

    let mut app = map_window(0.0, 0.0, 17_000_000.0);
    let ctx = app.ctx.clone();
    let drawn = frame(&ctx, Vec::new(), |ui| app.draw(ui));
    assert!(drawn.has("Go to tracks"), "{}", drawn.text);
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
    app.model
        .apply(Event::Disconnected("Disconnected: gone".to_owned()));
    assert_eq!(circles(&mut app, 6.0), [grey]);

    let mut app = map_with_two_tracks(20.0);
    app.ctx.set_theme(egui::Theme::Dark);
    let point = *app.model.tracks.tracks()[0]
        .points()
        .last()
        .expect("a point");
    let long_ago = Instant::now() - Duration::from_secs(10);
    app.model.tracks.clear(TrackOrigin::Receiver);
    app.model
        .tracks
        .push(TrackOrigin::Receiver, point, long_ago);
    assert_eq!(circles(&mut app, 6.0), [grey]);
}

/// The middle of the widget that a screen reader calls `label`.
fn spoken(app: &mut App, label: &str) -> egui::Pos2 {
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

fn click(app: &mut App, at: egui::Pos2) {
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

// The box of a row hides its track, and "Go to" of its menu opens the view Map on it.
#[test]
fn the_box_and_the_menu_of_a_row_work() {
    let mut app = window_with_two_tracks();
    app.view = View::Dashboard;
    let at = spoken(&mut app, "Show rtklib2 single");
    click(&mut app, at);
    let names: Vec<_> = app
        .layers
        .shown(&app.model.tracks, true)
        .iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["receiver"]);

    let at = spoken(&mut app, "Menu of receiver");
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
    assert!(app.session.is_none() && app.model.take_outbox().is_empty());
}

// The place under the pointer is drawn and goes nowhere else. It touches no other text
// of the map, and beside the globe there is none.
#[test]
fn the_place_under_the_pointer_is_drawn_apart_from_the_other_texts() {
    for size in [SCREEN, egui::vec2(800.0, 500.0)] {
        for width in [20.0, 60_000.0, 17_000_000.0] {
            let mut app = map_window(-10.0, -20.0, width);
            let ctx = app.ctx.clone();
            let status = app.model.status.clone();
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
            assert_eq!(app.model.status, status);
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
    let place = Geodetic::from_raw([-10f64.to_radians(), -20f64.to_radians(), 0.0]);
    let start = geodetic_to_ecef(&place).into_array();
    let now = Instant::now();
    for (lane, origin) in [(0.0, TrackOrigin::Receiver), (2.0, TrackOrigin::Rtklib2)] {
        app.model.tracks.clear(origin);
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
            app.model.tracks.push(origin, point, now);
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
        let mut app = App::new(egui::Context::default());
        app.view = View::Map;
        push_many(&mut app, count, way);
        for &width in widths {
            let camera = map_window(-10.0, -20.0, width).map.camera;
            let with = vertices(&mut app, camera);
            let tracks = std::mem::take(&mut app.model.tracks);
            let without = vertices(&mut app, camera);
            app.model.tracks = tracks;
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
    app.ctx.set_theme(egui::Theme::Dark);
    let run = |app: &mut App, number, north: f64| {
        app.model.start_spp(SppRun::test(number));
        let events = vec![solved(1.0, ecef(north, 0.0, 10.0))];
        app.model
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
    for origin in [TrackOrigin::Receiver, TrackOrigin::Rtklib2] {
        let point = TrackPoint::new(None, ecef, SolutionKind::Single);
        app.model.tracks.push(origin, point, Instant::now());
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
    let at = spoken(&mut app, "Show rtklib2 single");
    click(&mut app, at);
    let at = spoken(&mut app, "Menu of rtklib2 single");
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
        ("Menu of receiver", true, false),
        ("Menu of rtklib2 single", false, true),
    ] {
        let mut app = window_with_two_tracks();
        let at = spoken(&mut app, menu);
        click(&mut app, at);
        assert_eq!(is_off(&mut app, "Move up"), up_off, "{menu}");
        assert_eq!(is_off(&mut app, "Move down"), down_off, "{menu}");
    }
}

#[test]
fn go_to_tracks_is_off_while_no_track_is_shown() {
    let mut app = map_window(0.0, 0.0, 17_000_000.0);
    assert!(is_off(&mut app, "Go to tracks"));
    let mut app = window_with_two_tracks();
    app.view = View::Map;
    assert!(!is_off(&mut app, "Go to tracks"));
    app.layers.hide(TrackOrigin::Receiver);
    assert!(!is_off(&mut app, "Go to tracks"));
    app.layers.hide(TrackOrigin::Rtklib2);
    assert!(is_off(&mut app, "Go to tracks"));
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
            app.model.history.push_difference(ago(age), old);
        }
        app.model.history.mark_weight(ago(150), true);
        if let Some(first) = new_age {
            for age in [first, first - 1, first - 2] {
                app.model.history.push_difference(ago(age), new);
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
        for origin in [TrackOrigin::Receiver, TrackOrigin::Rtklib2] {
            let point = TrackPoint::new(None, ecef, SolutionKind::Single);
            app.model.tracks.push(origin, point, Instant::now());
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
