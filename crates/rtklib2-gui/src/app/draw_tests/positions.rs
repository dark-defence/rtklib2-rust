//! Tests of the two positions of a receiver: the moves of the map to them and their
//! rows in the list.

use super::*;
use crate::layers::{LayerAction, row_texts};

/// The newest position of `origin`, a point of the ellipsoid (ECEF).
fn newest(app: &App, origin: TrackOrigin) -> [f64; 3] {
    let tracks = app.entry().model.tracks.tracks();
    let track = tracks.iter().find(|track| track.origin() == origin);
    let point = track.and_then(|track| track.points().next_back());
    point.expect("a point").ground()
}

/// A new point of rtklib2 at latitude 0 and `lon` (deg).
fn push_processed(app: &mut App, lon: f64) {
    let place = Geodetic::from_raw([0.0, lon.to_radians(), 0.0]);
    let place = geodetic_to_ecef(&place).into_array();
    let point = TrackPoint::new(None, place, SolutionKind::Single);
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::PROCESSED, point, Instant::now());
}

/// Clicks the widget that a screen reader calls `label` and draws one more frame.
fn press_spoken(app: &mut App, label: &str) {
    let at = spoken(app, label);
    click(app, at);
    map_frame(app, Vec::new());
}

/// True when the map looks at latitude 0 and longitude `lon` (deg).
fn looks_east(app: &App, lon: f64) -> bool {
    let camera = camera_of(app);
    camera.lat.to_degrees().abs() < 1e-7 && (camera.lon.to_degrees() - lon).abs() < 1e-7
}

#[test]
fn go_to_receiver_takes_processed_while_raw_is_off() {
    let mut app = map_from_far();
    press_spoken(&mut app, "Show Raw");
    press(&mut app, "Go to receiver");
    // The newest solution lies at latitude 2e-5 deg, the newest point of Raw at 1e-5.
    assert!(looks_at(camera_of(&app), 2e-5), "{:?}", camera_of(&app));
}

#[test]
fn follow_goes_on_with_processed_and_waits_without_a_position() {
    let mut app = following_map();
    // 1 km east of the view.
    push_processed(&mut app, 0.009);
    map_frame(&mut app, Vec::new());
    assert!(!looks_east(&app, 0.009), "Raw is followed");
    press_spoken(&mut app, "Show Raw");
    assert!(looks_east(&app, 0.009), "Processed is followed");

    press_spoken(&mut app, "Show Processed");
    // With no track shown the button Show all is off, and so is its key.
    key(&mut app, egui::Key::A, egui::Modifiers::NONE);
    assert!(app.map.follows());
    let waiting = camera_of(&app);
    push_receiver(&mut app, 0.0, 0.02);
    push_processed(&mut app, 0.03);
    map_frame(&mut app, Vec::new());
    assert_eq!(camera_of(&app), waiting);
    assert!(app.map.follows());

    press_spoken(&mut app, "Show Raw");
    assert!(app.map.follows());
    assert!(looks_east(&app, 0.02), "{:?}", camera_of(&app));
}

#[test]
fn backspace_does_nothing_while_the_button_back_is_off() {
    let mut app = map_from_far();
    // The view is where Follow would go, so Follow makes no jump and there is no view to
    // go back to.
    let place = newest(&app, TrackOrigin::RAW);
    app.map.camera = Some(crate::map::moves::focus(camera_of(&app), place));
    press(&mut app, "Follow");
    assert!(app.map.follows());
    key(&mut app, egui::Key::Backspace, egui::Modifiers::NONE);
    assert!(app.map.follows());
}

#[test]
fn a_new_connection_keeps_the_follow_and_the_views_to_go_back_to() {
    let mut app = map_from_far();
    let start = camera_of(&app);
    press(&mut app, "Follow");
    let near = camera_of(&app);
    // What Connect does to what the window shows: new tracks and a new model.
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    map_frame(&mut app, Vec::new());
    assert!(app.map.follows());
    assert_eq!(camera_of(&app), near, "no position yet");
    push_receiver(&mut app, 0.0, 0.009);
    map_frame(&mut app, Vec::new());
    assert!(looks_east(&app, 0.009), "{:?}", camera_of(&app));
    press(&mut app, "Back");
    assert_eq!(camera_of(&app), start);
}

#[test]
fn back_returns_after_go_to_of_a_row_and_after_a_double_click_on_a_mark() {
    let mut app = map_from_far();
    let start = camera_of(&app);
    press_spoken(&mut app, "Menu of Raw");
    press(&mut app, "Go to");
    assert_ne!(camera_of(&app), start, "Go to");
    press(&mut app, "Back");
    assert_eq!(camera_of(&app), start, "after Go to");

    let mut app = map_of_the_marks();
    let before = camera_of(&app);
    let mark = map_projection(&app)
        .to_screen(newest(&app, TrackOrigin::RAW))
        .expect("seen");
    double_click(&mut app, mark);
    assert_ne!(camera_of(&app), before, "double click");
    press(&mut app, "Back");
    assert_eq!(camera_of(&app), before, "after the double click");
}

/// Opens the menu of the row `row` and tells whether **Go to** and **Copy** are off.
fn menu_items_off(app: &mut App, row: &str) -> [bool; 2] {
    let at = spoken(app, &format!("Menu of {row}"));
    click(app, at);
    app.ctx.enable_accesskit();
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let update = output.platform_output.accesskit_update.expect("an update");
    ["Go to", "Copy latitude, longitude"].map(|item| {
        let node = update
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(item))
            .unwrap_or_else(|| panic!("{row}: no item {item}"));
        node.1.is_disabled()
    })
}

#[test]
fn go_to_and_copy_of_a_row_are_off_without_a_point_and_without_a_calculation() {
    for row in ["Raw", "Processed"] {
        let (mut app, _commands) = open_session();
        app.entry_mut().spp_switch.set(true, false);
        assert_eq!(menu_items_off(&mut app, row), [true; 2], "{row}: no point");

        let mut app = window_with_two_tracks();
        assert_eq!(menu_items_off(&mut app, row), [false; 2], "{row}: points");
    }
    let mut app = window_with_two_tracks();
    app.entry_mut().spp_switch.set(false, false);
    assert_eq!(menu_items_off(&mut app, "Processed"), [true; 2], "off");
}

// The types of the list that can be printed, and the status, hold no place. The types of
// the map and of the list that are not named here have no `Debug`; `Camera` and the types
// of the tracks have one, and they hold places as numbers.
#[test]
fn the_texts_of_a_row_and_the_status_hold_no_place() {
    let mut app = App::offline();
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    push_receiver(&mut app, -10.0, -20.0);
    press_spoken(&mut app, "Menu of Raw");
    press(&mut app, "Copy latitude, longitude");
    let texts = row_texts(&app.entry().model.tracks.tracks()[0], Some(1.0));
    let action = LayerAction::Copy(TrackOrigin::RAW);
    let printed = format!("{texts:?} {action:?} {:?}", app.entry().model.status);
    assert!(printed.contains("copied"), "{printed}");
    for place in ["10.0000", "20.0000"] {
        assert!(!printed.contains(place), "{printed}");
    }
}

// The block Ground map covers the row Processed in a low window: the list scrolls to it.
#[test]
fn a_low_window_scrolls_to_the_texts_of_a_waiting_row() {
    let size = egui::vec2(800.0, 500.0);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        let mut app = base_window();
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
        for row in [
            "Processed",
            "waiting",
            "for satellite orbits, about a minute",
        ] {
            assert_in_view(&texts, size, |text| text == row, row);
            let (_, rect, _) = texts.iter().find(|t| t.0 == row).expect(row);
            assert!(rect.right() <= 237.0, "{row}: {rect:?}");
        }
    }
}

/// The texts of one frame of `app`.
fn drawn_texts(app: &mut App) -> Vec<String> {
    clipped_of(app, SCREEN, Vec::new());
    let shapes = clipped_of(app, SCREEN, Vec::new());
    placed_texts(&shapes).into_iter().map(|t| t.0).collect()
}

// A row says "not connected" when the connection has ended and it got no point.
#[test]
fn a_row_without_a_point_says_not_connected_after_the_connection_ended() {
    let said = |texts: &[String], wanted: &str| texts.iter().filter(|t| *t == wanted).count();
    let mut app = App::offline();
    assert_eq!(said(&drawn_texts(&mut app), "not connected"), 0, "before");
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    app.entry_mut().spp_switch.set(true, false);
    let open = drawn_texts(&mut app);
    assert_eq!(said(&open, "not connected"), 0, "open: {open:?}");
    app.entry_mut().model.connected = false;
    app.entry_mut().model.mark_ended(Instant::now());
    let ended = drawn_texts(&mut app);
    // The head over the rows and Raw: Processed waits for the next Connect.
    assert_eq!(said(&ended, "not connected"), 2, "{ended:?}");
    assert_eq!(said(&ended, "starts with Connect"), 1, "{ended:?}");
}
