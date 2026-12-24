//! Tests of solution files in the window: opening, rows, views, map and plots. A frame
//! runs through `egui::Context::run_ui`, as in the program. The files are the stored
//! output of RTKLIB-EX in `testdata/reference/`, or made up.

use std::future::{pending, ready};
use std::path::{Path, PathBuf};

use eframe::egui::epaint::{ColorMode, Shape};
use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};

use super::draw_tests::{
    MADE_UP_PORT, SCREEN, click, draw_every_view, frame, map_window, place_of, spoken,
};
use super::*;
use crate::map::ground::Base;
use crate::map::projection::Camera;
use crate::open::Row;
use crate::open::tests::{settle, stored, waiting_reader};
use crate::panels::rinex::RinexWindow;

/// Right of this lies the central panel, not the left one (points).
const LEFT_PANEL_RIGHT: f32 = 236.0;

/// A dropped file, as the window system gives it.
#[derive(Debug)]
struct Given(PathBuf);

impl egui::DroppedFile for Given {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        Err("a test reads no bytes of a dropped file".to_owned())
    }
}

/// Opens the stored files of `names` and reads them.
fn open(app: &mut App, names: &[&str]) {
    app.open(names.iter().map(|name| stored(name)).collect());
    settle(&mut app.files, &app.ctx);
}

/// The number of the first file of the list.
fn first_number(app: &App) -> u64 {
    app.files.rows().next().expect("a row").number()
}

/// A frame of the whole window, of `size` points.
fn window_frame(app: &mut App, input: egui::RawInput, size: egui::Vec2) -> egui::FullOutput {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..input
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    output
}

fn all_text(app: &mut App) -> String {
    let ctx = app.ctx.clone();
    frame(&ctx, Vec::new(), |ui| app.draw(ui)).text
}

/// The colours of the strokes of the lines that the window draws.
fn line_colors(app: &mut App) -> Vec<egui::Color32> {
    fn walk(shape: &Shape, out: &mut Vec<egui::Color32>) {
        match shape {
            Shape::Path(path) => {
                if let ColorMode::Solid(color) = path.stroke.color {
                    out.push(color);
                }
            }
            Shape::LineSegment { stroke, .. } => out.push(stroke.color),
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            _ => (),
        }
    }
    window_frame(app, egui::RawInput::default(), SCREEN);
    let output = window_frame(app, egui::RawInput::default(), SCREEN);
    let mut out = Vec::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

/// A camera over the first point of the first file, `width_m` wide.
fn over_first_file(app: &App, width_m: f64) -> Camera {
    let open = app.files.open_files().next().expect("an open file");
    let point = open
        .track()
        .expect("a track")
        .points()
        .next()
        .expect("a point");
    let place = ecef_to_geodetic(&EcefPosition::from_raw(point.ecef()));
    Camera {
        lat: place.latitude_rad(),
        lon: place.longitude_rad(),
        width_m,
    }
}

#[test]
fn the_start_view_has_no_tab_and_gives_way_to_a_connection_or_a_file() {
    // A computer with no serial port and one with a receiver.
    let lists: [(&[&str], &str); 2] = [(&[], "(pick a port)"), (&[MADE_UP_PORT], MADE_UP_PORT)];
    let mut app = App::offline();
    assert_eq!(app.view, View::Start);
    assert!(View::ALL.iter().all(|&(view, _)| view != View::Start));
    for (ports, shown) in lists {
        app.connection = ConnectionPanel::offline(ports);
        let text = all_text(&mut app);
        let parts = ["Look at files", "Use a receiver", "Drop files here", ".pos"];
        for part in parts.into_iter().chain([shown]) {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
    app.connected("/dev/x", TagIssuer::default(), &[]);
    assert_eq!(app.view, View::Receiver);
    for view in [View::Map, View::Configuration] {
        app.view = view;
        app.connected("/dev/x", TagIssuer::default(), &[]);
        assert_eq!(app.view, view);
    }

    for (before, after) in [
        (View::Start, View::Plots),
        (View::Map, View::Map),
        (View::Plots, View::Plots),
        (View::Configuration, View::Plots),
    ] {
        let mut app = App::offline();
        app.view = before;
        app.open(vec![stored("pos_form_llh")]);
        assert_eq!(app.view, after, "{before:?}");
        app.files.stop(first_number(&app));
        all_text(&mut app);
        assert_eq!(app.view, after, "{before:?}");
    }
    let mut app = App::offline();
    app.open(Vec::new());
    assert_eq!(app.view, View::Start);
}

#[test]
fn a_tab_leaves_the_start_view() {
    let mut app = App::offline();
    let at = place_of(&mut app, "Plots");
    click(&mut app, at);
    assert_eq!(app.view, View::Plots);
    assert!(all_text(&mut app).contains("Open a solution file to see its plots."));
}

#[test]
fn the_button_asks_for_the_dialog_and_is_off_while_it_is_open() {
    let mut app = App::offline();
    app.view = View::Messages;
    let at = spoken(&mut app, "Open files...");
    click(&mut app, at);
    assert!(std::mem::take(&mut app.dialog_wish));
    app.files.wait_for(Box::pin(pending()));
    click(&mut app, at);
    assert!(!app.dialog_wish);

    let mut app = App::offline();
    let answer = Some(vec![stored("pos_form_llh")]);
    app.files.wait_for(Box::pin(ready(answer)));
    let ctx = app.ctx.clone();
    app.poll_files(&ctx);
    assert_eq!(app.view, View::Plots);
    assert_eq!(app.files.rows().count(), 1);

    let mut app = App::offline();
    app.files.wait_for(Box::pin(ready(None)));
    app.poll_files(&ctx);
    assert_eq!((app.view, app.files.rows().count()), (View::Start, 0));
}

#[test]
fn files_held_over_the_window_say_so_and_a_dropped_one_opens() {
    let mut app = App::offline();
    app.view = View::Dashboard;
    let hovering = egui::RawInput {
        hovered_files: vec![egui::HoveredFile::default()],
        ..egui::RawInput::default()
    };
    let output = window_frame(&mut app, hovering, SCREEN);
    let mut text = String::new();
    for clipped in &output.shapes {
        super::draw_tests::collect_text(&clipped.shape, &mut text);
    }
    assert!(text.contains(DROP_TEXT), "{text}");
    assert!(!all_text(&mut app).contains(DROP_TEXT));

    let dropped = egui::RawInput {
        dropped_files: vec![std::sync::Arc::new(Given(stored("pos_form_llh")))],
        ..egui::RawInput::default()
    };
    window_frame(&mut app, dropped, SCREEN);
    settle(&mut app.files, &app.ctx);
    assert_eq!(app.view, View::Plots);
    assert_eq!(app.files.rows().count(), 1);
}

#[test]
fn a_folder_given_to_the_program_is_no_solution_file() {
    let mut app = App::offline();
    app.open(vec![PathBuf::from(env!("CARGO_MANIFEST_DIR"))]);
    settle(&mut app.files, &app.ctx);
    assert!(all_text(&mut app).contains("Not a regular file."));
}

#[test]
fn the_status_bar_counts_the_open_files_and_their_points() {
    assert_eq!(files_text(1, 1), "1 file, 1 point");
    assert_eq!(files_text(2, 230), "2 files, 230 points");
    let mut app = App::offline();
    assert!(!all_text(&mut app).contains(" files, "));
    open(&mut app, &["rtk_gps_age", "rtk_gps_ar_cont"]);
    assert!(all_text(&mut app).contains("2 files, 230 points"));
    assert_eq!(app.entry().model.status, STATUS_NOT_CONNECTED);
}

#[test]
fn a_connection_keeps_the_files_and_starts_the_tracks_anew() {
    let mut app = App::offline();
    open(&mut app, &["rtk_gps_age"]);
    app.connected("/dev/x", TagIssuer::default(), &[]);
    assert_eq!(app.files.open_files().count(), 1);
    all_text(&mut app);
    let shown = app
        .layers
        .shown(&app.entry().model.tracks, &app.files, true, true);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].name, "rtk_gps_age.pos");
}

#[test]
fn go_to_of_a_file_shows_its_track_and_is_off_without_a_place() {
    let mut app = App::offline();
    open(&mut app, &["rtk_gps_age"]);
    app.view = View::Dashboard;
    let at = spoken(&mut app, "Menu of rtk_gps_age.pos");
    click(&mut app, at);
    let at = place_of(&mut app, "Go to");
    click(&mut app, at);
    assert_eq!(app.view, View::Map);
    let camera = app.map.camera.expect("a camera");
    let want = over_first_file(&app, 1.0);
    assert!((camera.lat - want.lat).abs() < 1e-4, "{camera:?}");
    assert!((camera.lon - want.lon).abs() < 1e-4, "{camera:?}");
    assert!(camera.width_m < 1000.0, "{camera:?}");

    let mut app = App::offline();
    open(&mut app, &["pos_form_enu_nobase"]);
    app.view = View::Dashboard;
    let text = all_text(&mut app);
    assert!(text.contains("No place on the map: the file names no base station."));
    let at = spoken(&mut app, "Menu of pos_form_enu_nobase.pos");
    click(&mut app, at);
    let at = place_of(&mut app, "Go to");
    click(&mut app, at);
    assert_eq!(app.view, View::Dashboard);
}

#[test]
fn files_count_for_show_all_and_not_for_the_receiver_buttons() {
    let mut app = map_window(20.0, 10.0, 17_000_000.0);
    open(&mut app, &["rtk_gps_age"]);
    app.map.stay();
    let at = spoken(&mut app, "Go to receiver");
    click(&mut app, at);
    let before = app.map.camera.expect("a camera");
    assert_eq!(before.width_m, 17_000_000.0);
    let at = spoken(&mut app, "Show all");
    click(&mut app, at);
    let camera = app.map.camera.expect("a camera");
    assert!(camera.width_m < 1000.0, "{camera:?}");
}

// The second file has as many points as the first one: the drawing of the first one
// must not stay.
#[test]
fn a_file_after_a_removed_one_is_drawn_with_its_own_places() {
    let view_of = |names: &[&str]| {
        let mut app = map_window(0.0, 0.0, 100.0);
        open(&mut app, names);
        app.map.stay();
        app
    };
    let mut app = view_of(&["rtk_gps_age"]);
    app.map.camera = Some(over_first_file(&app, 100.0));
    all_text(&mut app);
    let first = app.map.marks_of(TrackOrigin::File(first_number(&app)));
    assert!(!first.is_empty());
    app.files.stop(first_number(&app));
    open(&mut app, &["rtk_gps_ar_cont"]);
    all_text(&mut app);
    let second = app.map.marks_of(TrackOrigin::File(first_number(&app)));

    let mut fresh = view_of(&["rtk_gps_ar_cont"]);
    fresh.map.camera = app.map.camera;
    all_text(&mut fresh);
    let alone = fresh.map.marks_of(TrackOrigin::File(first_number(&fresh)));
    assert_eq!(second, alone);
    assert_ne!(first, second);
}

// A dark program over the light map of streets: the plot has the colour of the dark
// theme, the track on the map that of the light one.
#[test]
fn the_map_takes_the_look_of_its_ground_and_the_plots_that_of_the_program() {
    let dark = egui::Color32::from_rgb(0x33, 0x8c, 0xed);
    let light = egui::Color32::from_rgb(0x25, 0x7d, 0xe0);
    let mut app = map_window(0.0, 0.0, 100.0);
    app.ctx.set_theme(egui::Theme::Dark);
    open(&mut app, &["rtk_gps_age"]);
    app.map.camera = Some(over_first_file(&app, 100.0));
    app.map.stay();
    app.ground.base = Base::Streets;
    let map = line_colors(&mut app);
    assert!(map.contains(&light) && !map.contains(&dark), "{map:?}");
    app.view = View::Plots;
    let plots = line_colors(&mut app);
    assert!(
        plots.contains(&dark) && !plots.contains(&light),
        "{plots:?}"
    );
}

/// The texts of the left panel and of the tooltips of all its texts: the pointer goes
/// to each of them in turn.
fn left_texts_and_tooltips(app: &mut App) -> String {
    app.ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    window_frame(app, egui::RawInput::default(), SCREEN);
    let output = window_frame(app, egui::RawInput::default(), SCREEN);
    let places: Vec<egui::Pos2> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) => Some(text.visual_bounding_rect().center()),
            _ => None,
        })
        .filter(|at| at.x < LEFT_PANEL_RIGHT)
        .collect();
    let mut all = String::new();
    for at in places {
        let ctx = app.ctx.clone();
        let moved = vec![egui::Event::PointerMoved(at)];
        all += &frame(&ctx, moved, |ui| app.draw(ui)).text;
        all += &frame(&ctx, Vec::new(), |ui| app.draw(ui)).text;
    }
    all
}

/// The names of the rows of files, before a row cuts them.
fn row_names(app: &App) -> Vec<String> {
    app.files
        .rows()
        .map(|row| match row {
            Row::Open(open) => open.name().to_owned(),
            Row::Kml(open) => open.name().to_owned(),
            Row::Waiting { name, .. }
            | Row::Reading { name, .. }
            | Row::Failed { name, .. }
            | Row::Recording { name, .. } => name.to_owned(),
        })
        .collect()
}

#[test]
fn the_folder_of_a_file_is_in_no_text_of_the_window() {
    let folder = std::env::temp_dir().join(format!("rtklib2-secretfolder-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    std::fs::copy(stored("rtk_gps_age"), folder.join("a.pos")).expect("a copy");
    std::fs::write(folder.join("b.pos"), "nothing\n").expect("a file");

    // Waiting and read rows.
    let mut app = App::offline();
    let (files, begun, go, seen) = waiting_reader();
    app.files = files;
    app.open(
        ["wait.pos", "next.pos"]
            .map(|name| folder.join(name))
            .into(),
    );
    let ctx = app.ctx.clone();
    app.poll_files(&ctx);
    begun.recv().expect("the work reads");
    app.view = View::Dashboard;
    assert_eq!(row_names(&app), ["wait.pos", "next.pos"]);
    let mut texts = left_texts_and_tooltips(&mut app);
    app.files.stop(0);
    go.send(()).expect("the work waits");
    assert_eq!(seen.recv(), Ok(true));

    // Open and failed rows.
    let mut app = App::offline();
    let paths = ["a.pos", "b.pos", "gone.pos"].map(|name| folder.join(name));
    app.open(paths.into());
    texts += &all_text(&mut app);
    settle(&mut app.files, &app.ctx);
    assert_eq!(row_names(&app), ["a.pos", "b.pos", "gone.pos"]);
    for (_, drawn) in draw_every_view(&mut app) {
        texts += &drawn.text;
    }
    app.view = View::Dashboard;
    texts += &left_texts_and_tooltips(&mut app);
    std::fs::remove_dir_all(&folder).expect("removed");
    for part in [
        "Not a solution file.",
        "Cannot read the file: ",
        // The spread of `rtk_gps_age.pos`, computed apart from its lines: 0.563 m.
        "95% of the points are at most a horizontal distance of 0.56 m away from the mean \
         place of the file.",
        "waiting",
    ] {
        assert!(texts.contains(part), "{part}: {texts}");
    }
    assert!(!texts.contains("secretfolder"), "{texts}");
}

#[test]
fn rows_of_files_that_are_not_open_stop_and_remove() {
    let mut app = App::offline();
    let (files, begun, go, seen) = waiting_reader();
    app.files = files;
    app.open(vec![PathBuf::from("wait.pos"), PathBuf::from("next.pos")]);
    let ctx = app.ctx.clone();
    app.poll_files(&ctx);
    begun.recv().expect("the work reads");
    app.view = View::Dashboard;
    let text = all_text(&mut app);
    for part in ["wait.pos", "next.pos", "waiting", "Cancel", "40%"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let at = place_of(&mut app, "Cancel");
    click(&mut app, at);
    assert_eq!(app.files.rows().count(), 1);
    go.send(()).expect("the work waits");
    assert_eq!(seen.recv(), Ok(true));
    settle(&mut app.files, &ctx);
    assert!(
        app.files
            .rows()
            .all(|row| matches!(row, Row::Failed { .. }))
    );
    let at = place_of(&mut app, "Remove");
    click(&mut app, at);
    assert_eq!(app.files.rows().count(), 0);
}

#[test]
fn the_plots_and_the_tabs_fit_a_low_window() {
    for size in [SCREEN, egui::vec2(800.0, 500.0)] {
        let mut app = App::offline();
        open(&mut app, &["rtk_gps_age", "rtk_gps_ar_cont"]);
        window_frame(&mut app, egui::RawInput::default(), size);
        let output = window_frame(&mut app, egui::RawInput::default(), size);
        assert!(app.plots.heights().iter().all(|&h| h >= 90.0), "{size:?}");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let labels = View::ALL.map(|(_, title)| title);
        let mut found = Vec::new();
        for clipped in &output.shapes {
            if let Shape::Text(text) = &clipped.shape
                && (labels.contains(&text.galley.text()) || text.galley.text() == "Open files...")
            {
                assert!(
                    screen.contains_rect(text.visual_bounding_rect()),
                    "{size:?}"
                );
                found.push(text.galley.text().to_owned());
            }
        }
        for label in labels.iter().chain(&["Open files..."]) {
            assert!(found.iter().any(|f| f == label), "{size:?}: {label}");
        }
    }
}

/// The names of the shown tracks in the order of the list.
fn shown_names(app: &App) -> Vec<String> {
    let shown = app
        .layers
        .shown(&app.entry().model.tracks, &app.files, false, true);
    shown.iter().map(|one| one.name.to_owned()).collect()
}

const THREE: [&str; 3] = ["rtk_gps_age", "rtk_gps_ar_cont", "rtk_multi_ar_cont"];

/// Opens the menu of the row `name` and clicks `item` in it.
fn menu(app: &mut App, name: &str, item: &str) {
    let at = spoken(app, &format!("Menu of {name}"));
    click(app, at);
    let at = place_of(app, item);
    click(app, at);
}

#[test]
fn remove_in_the_menu_takes_that_file_and_no_other() {
    let mut app = App::offline();
    open(&mut app, &THREE);
    app.view = View::Dashboard;
    menu(&mut app, "rtk_gps_ar_cont.pos", "Remove");
    all_text(&mut app);
    let left = ["rtk_gps_age.pos", "rtk_multi_ar_cont.pos"];
    assert_eq!(row_names(&app), left);
    assert_eq!(shown_names(&app), left);
}

#[test]
fn move_up_in_the_menu_of_a_file_swaps_it_with_the_one_above() {
    let mut app = App::offline();
    open(&mut app, &THREE);
    app.view = View::Dashboard;
    menu(&mut app, "rtk_multi_ar_cont.pos", "Move up");
    let order = [
        "rtk_gps_age.pos",
        "rtk_multi_ar_cont.pos",
        "rtk_gps_ar_cont.pos",
    ];
    assert_eq!(shown_names(&app), order);
}

#[test]
fn a_double_click_on_the_row_of_a_file_goes_to_its_track() {
    let mut app = App::offline();
    open(&mut app, &["rtk_gps_age"]);
    app.view = View::Dashboard;
    // The shares of the solution types stand right of the box.
    let at = spoken(&mut app, "Show rtk_gps_age.pos") + egui::vec2(60.0, 0.0);
    click(&mut app, at);
    click(&mut app, at);
    all_text(&mut app);
    assert_eq!(app.view, View::Map);
    let camera = app.map.camera.expect("a camera");
    let want = over_first_file(&app, 1.0);
    assert!((camera.lat - want.lat).abs() < 1e-4, "{camera:?}");
    assert!((camera.lon - want.lon).abs() < 1e-4, "{camera:?}");
}

#[test]
fn back_returns_after_go_to_of_a_file() {
    let mut app = map_window(20.0, 10.0, 1_000_000.0);
    open(&mut app, &["rtk_gps_age"]);
    app.map.stay();
    all_text(&mut app);
    let before = app.map.camera.expect("a camera");
    menu(&mut app, "rtk_gps_age.pos", "Go to");
    all_text(&mut app);
    assert_ne!(app.map.camera, Some(before));
    let at = spoken(&mut app, "Back");
    click(&mut app, at);
    all_text(&mut app);
    assert_eq!(app.map.camera, Some(before));
}

/// The places of every button that opens the dialog.
fn open_buttons(app: &mut App) -> Vec<egui::Pos2> {
    window_frame(app, egui::RawInput::default(), SCREEN);
    let output = window_frame(app, egui::RawInput::default(), SCREEN);
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) if text.galley.text() == "Open files..." => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_buttons_of_the_start_card_and_of_the_plots_are_off_while_the_dialog_is_open() {
    for view in [View::Start, View::Plots] {
        let mut app = App::offline();
        app.view = view;
        let places = open_buttons(&mut app);
        assert_eq!(places.len(), 2, "{view:?}: the left panel and the view");
        for &at in &places {
            app.view = view;
            click(&mut app, at);
            assert!(std::mem::take(&mut app.dialog_wish), "{view:?} {at:?}");
        }
        app.files.wait_for(Box::pin(pending()));
        for &at in &places {
            app.view = view;
            click(&mut app, at);
            assert!(!app.dialog_wish, "{view:?} {at:?}");
        }
    }
}

/// A recording in a folder of its own, with a made-up message of a receiver.
struct Recorded(PathBuf);

impl Recorded {
    fn new(test: &str) -> Recorded {
        let folder = format!("rtklib2-gui-{test}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let message = rtklib2_formats::ubx::Frame::poll(0x0a, 0x04);
        let bytes = message.to_bytes().repeat(100_000);
        std::fs::write(folder.join("log.ubx"), bytes).expect("a recording");
        Recorded(folder)
    }

    fn path(&self) -> PathBuf {
        self.0.join("log.ubx")
    }
}

impl Drop for Recorded {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_card_of_files_names_recordings() {
    let mut app = App::offline();
    let text = all_text(&mut app);
    for part in [".ubx", "Recording of a u-blox receiver: make RINEX files"] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

// A recording alone leaves the view as it is. Its row has its size and the button of
// the window, and it is not counted as an open file.
#[test]
fn a_recording_has_a_row_with_the_button_of_the_rinex_window() {
    let recording = Recorded::new("row");
    for view in [View::Start, View::Dashboard] {
        let mut app = App::offline();
        app.view = view;
        app.open(vec![recording.path()]);
        settle(&mut app.files, &app.ctx);
        assert_eq!(app.view, view);
        assert_eq!(app.files.open_count(), 0);
    }
    let mut app = App::offline();
    app.view = View::Dashboard;
    app.open(vec![recording.path()]);
    settle(&mut app.files, &app.ctx);
    let text = all_text(&mut app);
    for part in ["log.ubx", "Recording, 0.8 MB", "Make RINEX...", "Remove"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains(" file, "), "{text}");
    let at = place_of(&mut app, "Make RINEX...");
    click(&mut app, at);
    let text = all_text(&mut app);
    assert!(text.contains("Make RINEX files"), "{text}");
    assert!(!app.entry().has_session());
    let at = place_of(&mut app, "Remove");
    click(&mut app, at);
    assert_eq!(app.files.rows().count(), 0);
}

// The button in the row of an opened recording sends nothing to a connected receiver.
#[test]
fn the_button_in_the_row_of_a_recording_sends_the_receiver_nothing() {
    let recording = Recorded::new("row-sends");
    let mut app = App::offline();
    let (session, commands, _events) = SessionHandle::fed();
    app.entry_mut().set_session(session);
    app.connected("/dev/x", TagIssuer::default(), &[]);
    app.view = View::Dashboard;
    app.open(vec![recording.path()]);
    settle(&mut app.files, &app.ctx);
    all_text(&mut app);
    // The poll of the version that a connection sends.
    while commands.try_recv().is_ok() {}
    let at = place_of(&mut app, "Make RINEX...");
    click(&mut app, at);
    let text = all_text(&mut app);
    assert!(text.contains("Make RINEX files"), "{text}");
    assert!(
        commands.try_recv().is_err(),
        "a request went to the receiver"
    );
    assert!(app.entry_mut().model.take_outbox().is_empty());
}

// The last recording of a receiver has a line and the button in the left panel. While
// its files are made, every button of the window is grey, and the receiver gets no
// request.
#[test]
fn the_last_recording_of_a_receiver_has_the_button_and_sends_it_nothing() {
    let recording = Recorded::new("last");
    let mut app = App::offline();
    let (end, ended) = std::sync::mpsc::channel::<()>();
    let ended = std::sync::Mutex::new(ended);
    let started = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = std::sync::Arc::clone(&started);
    app.rinex = RinexWindow::with_work(move |_, _| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        ended
            .lock()
            .expect("lock")
            .recv()
            .expect("the test ends it");
        Err(crate::rinex::Failure::Cancelled)
    });
    let (session, commands, events) = SessionHandle::fed();
    app.entry_mut().set_session(session);
    app.connected("/dev/x", TagIssuer::default(), &[]);
    let path = recording.path();
    let bytes = 3_900_000;
    let stopped = Event::RecordingStopped { path, bytes };
    events.send(stopped).expect("room");
    app.receivers.poll(app.options, test_now());
    // The recording turned on nothing, and nothing was asked for yet.
    assert!(commands.try_recv().is_err());

    app.view = View::Dashboard;
    app.open(vec![recording.path()]);
    settle(&mut app.files, &app.ctx);
    let text = all_text(&mut app);
    assert!(text.contains("Last recording: log.ubx, 3.9 MB"), "{text}");
    let at = place_of(&mut app, "Make RINEX...");
    click(&mut app, at);
    all_text(&mut app);
    let at = place_of(&mut app, "Make RINEX");
    click(&mut app, at);
    assert!(app.rinex.busy().is_some());

    app.ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    // Tall enough for the whole left panel, so that both buttons are seen.
    let tall = egui::vec2(SCREEN.x, 1600.0);
    let drawn = |app: &mut App, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            events,
            ..egui::RawInput::default()
        };
        window_frame(app, input, tall)
    };
    drawn(&mut app, Vec::new());
    let output = drawn(&mut app, Vec::new());
    let found: Vec<egui::Pos2> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) if text.galley.text() == "Make RINEX..." => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .collect();
    // The one of the recording and the one of the row of the file.
    assert_eq!(found.len(), 2, "{found:?}");
    // egui shows no tooltip right after a click: some frames pass before the pointer
    // moves on.
    for _ in 0..20 {
        drawn(&mut app, Vec::new());
    }
    for at in found {
        let beside = at + egui::vec2(1.0, 1.0);
        drawn(&mut app, vec![egui::Event::PointerMoved(beside)]);
        drawn(&mut app, vec![egui::Event::PointerMoved(at)]);
        drawn(&mut app, Vec::new());
        let mut shown = String::new();
        for clipped in &drawn(&mut app, Vec::new()).shapes {
            super::draw_tests::collect_text(&clipped.shape, &mut shown);
        }
        assert!(
            shown.contains("RINEX files are being made."),
            "{at:?}: {shown}"
        );
    }
    // The thread of the work may start late on a busy computer.
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while started.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        assert!(std::time::Instant::now() < limit, "the work did not start");
        std::thread::yield_now();
    }
    assert_eq!(started.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(
        commands.try_recv().is_err(),
        "a request went to the receiver"
    );
    assert!(app.entry_mut().model.take_outbox().is_empty());
    end.send(()).expect("the work waits");
}
