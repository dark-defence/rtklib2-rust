//! Tests of the time bar and the moment in the window. A frame runs through
//! `egui::Context::run_ui`, as in the program. All data is made up.

use std::fmt::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};
use rtklib2_core::time::Time;

use super::draw_tests::{collect_text, place_of};
use super::*;
use crate::map::moves::seen_at;
use crate::map::projection::Projection;
use crate::open::tests::settle;
use crate::panels::time_bar::TimeBar;
use crate::track::{SolutionKind, TrackPoint};

/// The size of the small window of the checks.
pub(super) const LOW: egui::Vec2 = egui::vec2(800.0, 500.0);
pub(super) const HIGH: egui::Vec2 = egui::vec2(1280.0, 800.0);

/// Midnight of the first day of the made-up files.
pub(super) fn midnight() -> Time {
    Time::from_gps_week(1316, 518_400.0).expect("a time")
}

/// Writes solution files, each with its name and the seconds of its epochs after
/// [`midnight`], and opens them. Each file lies 0.0005 deg north of the one before.
pub(super) fn open_files(app: &mut App, made: &[(&str, &[f64])]) {
    open_files_apart(app, made, 0.0005);
}

/// [`open_files`] with each file `north` degrees north of the one before.
fn open_files_apart(app: &mut App, made: &[(&str, &[f64])], north: f64) {
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let count = MADE.fetch_add(1, Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("time-{}-{count}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let paths = made
        .iter()
        .enumerate()
        .map(|(file, (name, epochs))| {
            let mut text = String::from(
                "% (lat/lon/height=WGS84/ellipsoidal,Q=1:fix,2:float,3:sbas,4:dgps,5:single,\
                 6:ppp,ns=# of satellites)\n\
                 %  GPST          latitude(deg) longitude(deg)  height(m)   Q  ns\n",
            );
            for (i, &second) in epochs.iter().enumerate() {
                let tow = 518_400.0 + second;
                let latitude = 35.0 + north * file as f64 + i as f64 * 2e-5;
                writeln!(text, "1316 {tow:.3} {latitude:.9} 139.0 60.0 1 9").expect("a line");
            }
            let path = folder.join(format!("{name}.pos"));
            std::fs::write(&path, text).expect("a file");
            path
        })
        .collect();
    app.open(paths);
    settle(&mut app.files, &app.ctx);
    std::fs::remove_dir_all(folder).expect("removed");
}

/// Connects the selected receiver, with `count` raw points one second apart, the first
/// one at `from` seconds after [`midnight`].
pub(super) fn live(app: &mut App, from: f64, count: usize) {
    app.entry_mut().model.connected = true;
    add_points(app, from, count);
}

fn add_points(app: &mut App, from: f64, count: usize) {
    let now = app.now();
    let id = app.receivers.selected().id();
    let tracks = &mut app.entry_mut().model.tracks;
    for i in 0..count {
        let second = from + i as f64;
        let place = Geodetic::from_raw([35.01_f64.to_radians(), 139.0_f64.to_radians(), 60.0]);
        let mut ecef = geodetic_to_ecef(&place).into_array();
        ecef[1] += i as f64 * 0.5;
        let point = TrackPoint::new(Some(midnight() + second), ecef, SolutionKind::Single);
        tracks.push(TrackOrigin::Raw(id), point, now);
    }
}

/// Draws one frame of `size` with `events`; the bar of an earlier frame is forgotten.
pub(super) fn frame_sized(
    app: &mut App,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> (String, Vec<egui::Shape>) {
    let shapes = frame_clipped(app, size, events);
    let shapes: Vec<egui::Shape> = shapes.into_iter().map(|c| c.shape).collect();
    let mut text = String::new();
    for shape in &shapes {
        collect_text(shape, &mut text);
    }
    (text, shapes)
}

/// [`frame_sized`] with the clip rect of each shape.
pub(super) fn frame_clipped(
    app: &mut App,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> Vec<egui::epaint::ClippedShape> {
    app.bar.slider = None;
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    output.shapes
}

/// Some frames of `size`; the last one is given.
pub(super) fn shown(app: &mut App, size: egui::Vec2) -> (String, Vec<egui::Shape>) {
    for _ in 0..3 {
        frame_sized(app, size, Vec::new());
    }
    frame_sized(app, size, Vec::new())
}

pub(super) fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Clicks at `pos`.
pub(super) fn click_at(app: &mut App, pos: egui::Pos2) {
    frame_sized(app, HIGH, vec![egui::Event::PointerMoved(pos)]);
    frame_sized(app, HIGH, vec![pointer_button(pos, true)]);
    frame_sized(app, HIGH, vec![pointer_button(pos, false)]);
    shown(app, HIGH);
}

/// Clicks the slider at the place `share` of its rail, 0 to 1.
pub(super) fn slide(app: &mut App, share: f32) {
    shown(app, HIGH);
    let rect = app.bar.slider.as_ref().expect("a slider").rect;
    let x = rect.left() + 7.0 + share * (rect.width() - 14.0);
    click_at(app, egui::pos2(x, rect.center().y - 3.0));
}

/// The time of the moment, in s after [`midnight`].
fn moment(app: &App) -> Option<f64> {
    app.cursor.at().map(|at| at - midnight())
}

/// The texts right of the left panel, each with its box.
pub(super) fn texts_on_map(shapes: &[egui::Shape]) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) if text.pos.x > 250.0 => out.push((
                text.galley.text().to_owned(),
                text.galley.rect.translate(text.pos.to_vec2()),
            )),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            _ => (),
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|shape| walk(shape, &mut out));
    out
}

/// The painted circles of the radius of a large mark.
fn large_circles(shapes: &[egui::Shape]) -> Vec<egui::Pos2> {
    circles_of(shapes, 6.0)
}

/// The middles of the painted circles of `radius`.
fn circles_of(shapes: &[egui::Shape], radius: f32) -> Vec<egui::Pos2> {
    fn walk(shape: &egui::Shape, radius: f32, out: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Circle(circle) if circle.radius == radius => out.push(circle.center),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, radius, out)),
            _ => (),
        }
    }
    let mut out = Vec::new();
    shapes
        .iter()
        .for_each(|shape| walk(shape, radius, &mut out));
    out
}

const TEN: [f64; 11] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];

fn map_app() -> App {
    let mut app = App::offline();
    app.view = View::Map;
    app
}

// The middle of the slider is the middle epoch, both files have their mark at it,
// and the plots have their line at the same time.
#[test]
fn the_slider_moves_the_marks_and_the_plots_to_one_epoch() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN), ("b", &TEN)]);
    app.view = View::Map;
    let (text, _) = shown(&mut app, HIGH);
    assert_eq!(moment(&app), None, "untouched");
    assert!(text.contains("00:00:10.0 GPST"), "{text}");
    assert!(app.map.large.iter().all(Option::is_none));
    slide(&mut app, 0.5);
    assert_eq!(moment(&app), Some(5.0));
    let (text, _) = shown(&mut app, HIGH);
    assert!(text.contains("00:00:05.0 GPST"), "{text}");
    assert!(!text.contains("not live"), "no live track: {text}");
    assert_eq!(app.map.large.len(), 2);
    let marks: Vec<egui::Pos2> = app.map.large.iter().copied().flatten().collect();
    assert_eq!(marks.len(), 2, "{:?}", app.map.large);
    // Each mark stands where the epoch of 5 s of its file lies.
    let camera = app.map.camera.expect("a camera");
    let projection = Projection::new(camera, app.map.rect().expect("a map"));
    for (file, mark) in marks.iter().enumerate() {
        let latitude = 35.0 + 0.0005 * file as f64 + 5.0 * 2e-5;
        let place = Geodetic::from_raw([latitude.to_radians(), 139.0_f64.to_radians(), 60.0]);
        let ecef = geodetic_to_ecef(&place).into_array();
        let ground = TrackPoint::new(None, ecef, SolutionKind::Fix).ground();
        let wanted = projection.to_screen(ground).expect("seen");
        assert!(mark.distance(wanted) < 0.5, "{mark:?} {wanted:?}");
    }
    // Each mark has the name of its file beside it.
    let (_, shapes) = shown(&mut app, HIGH);
    for (name, mark) in ["a.pos", "b.pos"].into_iter().zip(marks) {
        let beside = texts_on_map(&shapes)
            .iter()
            .any(|(text, at)| text == name && at.distance_to_pos(mark) < 60.0);
        assert!(beside, "{name} at {mark:?}");
    }
    app.view = View::Plots;
    let (text, _) = shown(&mut app, HIGH);
    assert!(text.contains("2005-04-02 00:00:05.0 GPST"), "{text}");
}

// A kept moment stays while new epochs come in, and `Live` goes back to the newest.
#[test]
fn a_live_receiver_shows_the_past_until_live() {
    let mut app = map_app();
    live(&mut app, 0.0, 21);
    let (text, _) = shown(&mut app, HIGH);
    assert!(!text.contains("not live"), "{text}");
    slide(&mut app, 0.5);
    let kept = moment(&app).expect("a moment");
    assert_eq!(kept, 10.0);
    add_points(&mut app, 21.0, 5);
    let (text, shapes) = shown(&mut app, HIGH);
    assert_eq!(moment(&app), Some(kept));
    assert!(text.contains("Shows 00:00:10.0, not live"), "{text}");
    let mark = app.map.large[0].expect("a mark");
    assert_eq!(
        large_circles(&shapes),
        [mark],
        "the newest mark is not drawn"
    );
    let live = place_of(&mut app, "Live");
    click_at(&mut app, live);
    let (text, shapes) = shown(&mut app, HIGH);
    assert_eq!(moment(&app), None);
    assert!(!text.contains("not live"), "{text}");
    assert_eq!(large_circles(&shapes).len(), 1);
    assert!(app.map.large[0].is_some());
}

// A double click near the large mark of a moment brings the view there, also for the
// track of a file.
#[test]
fn a_double_click_on_the_mark_of_a_moment_goes_to_it() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN)]);
    app.view = View::Map;
    slide(&mut app, 0.0);
    let mark = app.map.large[0].expect("a mark");
    let before = app.map.camera.expect("a camera");
    let double = |app: &mut App| {
        let event = |pressed| pointer_button(mark, pressed);
        // Time passes, so that the click on the slider is no part of this one.
        for _ in 0..60 {
            frame_sized(app, HIGH, Vec::new());
        }
        frame_sized(app, HIGH, vec![egui::Event::PointerMoved(mark)]);
        for pressed in [true, false, true, false] {
            frame_sized(app, HIGH, vec![event(pressed)]);
        }
        for _ in 0..60 {
            frame_sized(app, HIGH, Vec::new());
        }
    };
    double(&mut app);
    let after = app.map.camera.expect("a camera");
    assert_ne!(
        (after.lat, after.lon),
        (before.lat, before.lon),
        "the view moved"
    );
    assert!((after.lat.to_degrees() - 35.0).abs() < 1e-6, "{after:?}");
}

// A moment of a file that is hidden moves to an epoch of the others, and with no
// layer there is no bar and no moment.
#[test]
fn a_hidden_file_takes_its_moment_along() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &[0.0, 1.0, 2.0]), ("b", &[100.0, 101.0])]);
    app.view = View::Map;
    slide(&mut app, 1.0);
    assert_eq!(moment(&app), Some(101.0));
    let numbers: Vec<u64> = app.files.rows().map(|row| row.number()).collect();
    app.layers.hide(TrackOrigin::File(numbers[1]));
    let (_, shapes) = shown(&mut app, HIGH);
    assert_eq!(moment(&app), Some(2.0));
    let texts = texts_on_map(&shapes);
    let named = |wanted: &str| texts.iter().any(|(text, _)| text == wanted);
    assert!(named("a.pos") && !named("b.pos"), "{texts:?}");
    app.layers.hide(TrackOrigin::File(numbers[0]));
    shown(&mut app, HIGH);
    assert_eq!(moment(&app), None);
    assert!(app.bar.slider.is_none());
}

/// The middle of the East plot, the first area that the plots drew.
pub(super) fn east_plot(app: &mut App) -> egui::Pos2 {
    let ctx = app.ctx.clone();
    let id = egui::Id::unique("time_plot_areas");
    ctx.data_mut(|data| data.remove::<Vec<egui::Rect>>(id));
    frame_sized(app, HIGH, Vec::new());
    let areas = ctx.data(|data| data.get_temp::<Vec<egui::Rect>>(id));
    areas.expect("plots")[0].center()
}

// The pointer over a plot moves the moment inside the plots only; a click keeps it.
#[test]
fn a_click_in_a_plot_keeps_the_moment_for_the_map() {
    let mut app = App::offline();
    open_files(&mut app, &[("a", &TEN)]);
    app.view = View::Plots;
    shown(&mut app, HIGH);
    let plot = east_plot(&mut app);
    frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(plot)]);
    shown(&mut app, HIGH);
    let pointed = moment(&app).expect("under the pointer");
    app.view = View::Map;
    shown(&mut app, HIGH);
    assert_eq!(moment(&app), None, "the view is left");
    app.view = View::Plots;
    shown(&mut app, HIGH);
    click_at(&mut app, plot);
    app.view = View::Map;
    shown(&mut app, HIGH);
    assert_eq!(moment(&app), Some(pointed));
}

// A file of another day stays reachable beside a live track, and a track
// without an epoch at the moment has no mark and no name there.
#[test]
fn a_file_of_another_day_and_a_live_track_are_both_reachable() {
    let mut app = map_app();
    live(&mut app, 200_000.0, 11);
    open_files(&mut app, &[("old", &TEN)]);
    app.view = View::Map;
    slide(&mut app, 0.0);
    assert_eq!(moment(&app), Some(0.0));
    let (text, _) = shown(&mut app, HIGH);
    assert_eq!(
        app.map.large.iter().flatten().count(),
        1,
        "{:?}",
        app.map.large
    );
    assert!(app.map.large[0].is_none(), "the receiver has no epoch then");
    assert!(text.contains("2005-04-02 00:00:00.0 GPST"), "{text}");
    slide(&mut app, 1.0);
    assert_eq!(moment(&app), Some(200_010.0));
    shown(&mut app, HIGH);
    assert!(app.map.large[0].is_some() && app.map.large[1].is_none());
}

// A track without an epoch of the moment has no name on the map either.
#[test]
fn a_track_without_an_epoch_of_the_moment_has_no_name() {
    let later: Vec<f64> = TEN.iter().map(|second| second + 100.0).collect();
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN), ("b", &later)]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    app.cursor.keep(midnight() + 5.0);
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(app.map.large[0].is_some() && app.map.large[1].is_none());
    let texts = texts_on_map(&shapes);
    let named = |wanted: &str| texts.iter().any(|(text, _)| text == wanted);
    assert!(named("a.pos") && !named("b.pos"), "{texts:?}");
}

// There is no step past the ends.
#[test]
fn the_steps_stop_at_the_ends() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN)]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    let (back, on) = (place_of(&mut app, "<"), place_of(&mut app, ">"));
    click_at(&mut app, on);
    assert_eq!(moment(&app), None, "no epoch after the newest one");
    click_at(&mut app, back);
    assert_eq!(moment(&app), Some(9.0));
    click_at(&mut app, on);
    assert_eq!(moment(&app), Some(10.0));
    click_at(&mut app, on);
    assert_eq!(moment(&app), Some(10.0));
    slide(&mut app, 0.0);
    click_at(&mut app, back);
    assert_eq!(moment(&app), Some(0.0));
}

// The arrow keys of the slider that has the focus step as the buttons do, and they do
// not turn the map.
#[test]
fn the_arrow_keys_of_the_slider_step_through_the_epochs() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN)]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    let id = app.bar.slider.as_ref().expect("a slider").id;
    app.ctx.memory_mut(|memory| memory.request_focus(id));
    shown(&mut app, HIGH);
    let camera = app.map.camera;
    let key = |key, pressed| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for (pressed, moved) in [(egui::Key::ArrowLeft, 9.0), (egui::Key::ArrowRight, 10.0)] {
        frame_sized(&mut app, HIGH, vec![key(pressed, true)]);
        frame_sized(&mut app, HIGH, vec![key(pressed, false)]);
        shown(&mut app, HIGH);
        assert_eq!(moment(&app), Some(moved));
    }
    assert_eq!(app.map.camera, camera);
}

// The bar stands only in the views Map and Plots, and only with two moments.
#[test]
fn other_views_and_one_moment_have_no_bar() {
    let mut app = map_app();
    shown(&mut app, HIGH);
    assert!(app.bar.slider.is_none(), "no layer");
    open_files(&mut app, &[("one", &[3.0])]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    assert!(app.bar.slider.is_none(), "one epoch");
    open_files(&mut app, &[("a", &TEN)]);
    for (view, _) in View::ALL.into_iter().chain([(View::Start, "Start")]) {
        app.view = view;
        shown(&mut app, HIGH);
        let barred = matches!(view, View::Map | View::Plots);
        assert_eq!(app.bar.slider.is_some(), barred, "{view:?}");
    }
}

// In a small window with eight files the bar, the status line and the map fit and
// the time stands whole in the window.
#[test]
fn the_bar_fits_a_small_window() {
    let mut app = map_app();
    let names = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let made: Vec<(&str, &[f64])> = names.iter().map(|&name| (name, &TEN[..])).collect();
    open_files(&mut app, &made);
    app.view = View::Map;
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        app.ctx.set_theme(theme);
        let (text, shapes) = shown(&mut app, LOW);
        let slider = app.bar.slider.as_ref().expect("a slider").rect;
        let map = app.map.rect().expect("a map");
        assert!(
            map.height() > 100.0 && map.bottom() <= slider.top(),
            "{map:?} {slider:?}"
        );
        assert!(slider.width() > 200.0, "{slider:?}");
        assert!(text.contains("00:00:10.0 GPST"), "{text}");
        let time = texts_of(&shapes, "00:00:10.0 GPST").expect("the time");
        // The status line stands below the bar, inside the window.
        for text in ["Not connected", "8 files, 88 points"] {
            let status = texts_of(&shapes, text).expect("the status line");
            let inside = egui::Rect::from_min_size(egui::Pos2::ZERO, LOW);
            assert!(
                inside.contains_rect(status) && status.top() >= slider.bottom(),
                "{status:?} {slider:?}"
            );
        }
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, LOW);
        assert!(
            window.contains_rect(time) && time.left() > slider.right(),
            "{time:?}"
        );
    }
    // The list of the speeds opens whole inside the window.
    let (_, shapes) = shown(&mut app, LOW);
    let list = texts_of(&shapes, "10x").expect("the speed").center();
    frame_sized(&mut app, LOW, vec![egui::Event::PointerMoved(list)]);
    for pressed in [true, false] {
        frame_sized(&mut app, LOW, vec![pointer_button(list, pressed)]);
    }
    let (_, shapes) = shown(&mut app, LOW);
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, LOW);
    for speed in ["1x", "60x", "600x"] {
        let at = texts_of(&shapes, speed).expect(speed);
        assert!(window.contains_rect(at), "{speed}: {at:?}");
    }
}

/// The box of the first drawn text that equals `wanted`.
pub(super) fn texts_of(shapes: &[egui::Shape], wanted: &str) -> Option<egui::Rect> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Text(text) if text.galley.text() == wanted => {
            Some(text.galley.rect.translate(text.pos.to_vec2()))
        }
        egui::Shape::Vec(shapes) => texts_of(shapes, wanted),
        _ => None,
    })
}

// A strip of a track that grows is made once a second at most.
#[test]
fn a_growing_track_gets_one_strip_a_second() {
    let mut app = map_app();
    live(&mut app, 0.0, 1_000_000);
    shown(&mut app, HIGH);
    app.bar.made = 0;
    app.bar = TimeBar::default();
    for i in 0..10 {
        add_points(&mut app, 1_000_000.0 + f64::from(i), 1);
        frame_sized(&mut app, HIGH, Vec::new());
    }
    assert_eq!(app.bar.made, 1);
    app.set_now = Some(test_now() + Duration::from_secs(2));
    frame_sized(&mut app, HIGH, Vec::new());
    assert_eq!(app.bar.made, 2);
}

// A file beside a live receiver: new epochs move the end of the slider, and the
// strip of the file is still made once a second only.
#[test]
fn the_strip_of_a_file_beside_a_live_track_is_made_once_a_second() {
    let mut app = map_app();
    live(&mut app, 100.0, 11);
    open_files(&mut app, &[("a", &TEN)]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    app.bar = TimeBar::default();
    for i in 0..10 {
        add_points(&mut app, 111.0 + f64::from(i), 1);
        frame_sized(&mut app, HIGH, Vec::new());
    }
    assert_eq!(app.bar.made, 1);
    app.set_now = Some(test_now() + Duration::from_secs(2));
    frame_sized(&mut app, HIGH, Vec::new());
    assert_eq!(app.bar.made, 2);
}

pub(super) fn key(key: egui::Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Presses and releases `pressed`, and draws some frames.
pub(super) fn hit(app: &mut App, pressed: egui::Key) {
    frame_sized(app, HIGH, vec![key(pressed, true)]);
    frame_sized(app, HIGH, vec![key(pressed, false)]);
    shown(app, HIGH);
}

/// Lets `seconds` of the clock of the program pass, in frames of 0.1 s.
pub(super) fn pass(app: &mut App, tenths: u32) {
    for _ in 0..tenths {
        app.set_now = Some(app.now() + Duration::from_millis(100));
        frame_sized(app, HIGH, Vec::new());
    }
}

fn hundred() -> Vec<f64> {
    (0..=100).map(f64::from).collect()
}

/// Connects the selected receiver with `count` points one second and 1 km apart.
fn live_far_apart(app: &mut App, count: usize) {
    app.entry_mut().model.connected = true;
    let now = app.now();
    let origin = TrackOrigin::Raw(app.receivers.selected().id());
    for i in 0..count {
        let lat = (35.0 + 0.009 * i as f64).to_radians();
        let place = Geodetic::from_raw([lat, 139.0_f64.to_radians(), 0.0]);
        let ecef = geodetic_to_ecef(&place).into_array();
        let time = Some(midnight() + i as f64);
        let point = TrackPoint::new(time, ecef, SolutionKind::Single);
        app.entry_mut().model.tracks.push(origin, point, now);
    }
}

/// The latitude of the target of the map (deg).
pub(super) fn target_lat(app: &App) -> f64 {
    app.map.camera.expect("a camera").lat.to_degrees()
}

// The button starts Play and becomes Pause; the running time is that of the frames.
#[test]
fn play_and_pause_move_the_moment_at_the_chosen_speed() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &hundred())]);
    app.view = View::Map;
    let (text, _) = shown(&mut app, HIGH);
    assert!(text.contains("Play") && text.contains("10x"), "{text}");
    let play = place_of(&mut app, "Play");
    click_at(&mut app, play);
    assert_eq!(moment(&app), Some(0.0));
    pass(&mut app, 10);
    assert_eq!(moment(&app), Some(10.0));
    let (text, _) = shown(&mut app, HIGH);
    assert!(text.contains("Pause"), "{text}");
    let pause = place_of(&mut app, "Pause");
    click_at(&mut app, pause);
    pass(&mut app, 10);
    assert_eq!(moment(&app), Some(10.0));
    let list = place_of(&mut app, "10x");
    click_at(&mut app, list);
    let fast = place_of(&mut app, "60x");
    click_at(&mut app, fast);
    hit(&mut app, egui::Key::Space);
    pass(&mut app, 5);
    assert_eq!(moment(&app), Some(40.0));
    pass(&mut app, 20);
    assert_eq!(moment(&app), Some(100.0), "the end");
    let (text, _) = shown(&mut app, HIGH);
    assert!(text.contains("Play") && !text.contains("Pause"), "{text}");
}

#[test]
fn play_to_the_end_of_a_live_track_shows_the_newest_data_again() {
    let mut app = map_app();
    live(&mut app, 0.0, 5);
    shown(&mut app, HIGH);
    hit(&mut app, egui::Key::Space);
    assert_eq!(moment(&app), Some(0.0));
    pass(&mut app, 10);
    let (text, _) = shown(&mut app, HIGH);
    assert_eq!(moment(&app), None);
    assert!(
        !app.cursor.playing() && !text.contains("not live"),
        "{text}"
    );
}

#[test]
fn the_keys_play_and_step_in_the_map_and_the_plots_only() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &hundred())]);
    for view in [View::Map, View::Plots] {
        app.view = view;
        app.cursor.live();
        shown(&mut app, HIGH);
        hit(&mut app, egui::Key::Period);
        assert_eq!(moment(&app), None, "{view:?}: no epoch after the newest");
        hit(&mut app, egui::Key::Comma);
        assert_eq!(moment(&app), Some(99.0), "{view:?}");
        hit(&mut app, egui::Key::Period);
        assert_eq!(moment(&app), Some(100.0), "{view:?}");
        hit(&mut app, egui::Key::Space);
        assert!(app.cursor.playing(), "{view:?}");
        hit(&mut app, egui::Key::Space);
        assert!(!app.cursor.playing(), "{view:?}");
    }
    app.view = View::Receiver;
    shown(&mut app, HIGH);
    app.cursor.keep(midnight() + 5.0);
    for pressed in [egui::Key::Space, egui::Key::Comma, egui::Key::Period] {
        hit(&mut app, pressed);
    }
    assert!(!app.cursor.playing());
    assert_eq!(moment(&app), Some(5.0));
}

// Nothing runs that is not seen.
#[test]
fn play_pauses_when_the_views_of_the_bar_are_left() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &hundred())]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    hit(&mut app, egui::Key::Space);
    app.view = View::Plots;
    shown(&mut app, HIGH);
    assert!(app.cursor.playing(), "the plots have the bar too");
    app.view = View::Receiver;
    shown(&mut app, HIGH);
    assert!(!app.cursor.playing());
}

// A space that is typed into a field, or a key while the window of the RINEX files is
// open, starts nothing.
#[test]
fn a_key_that_a_field_or_a_window_takes_does_not_play() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN)]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    let baud = rtklib2_stream::serial::SerialSettings::default().baud_rate;
    let field = place_of(&mut app, &baud.to_string());
    click_at(&mut app, field);
    assert!(app.ctx.text_edit_focused());
    let typed = egui::Event::Text(" ".to_owned());
    frame_sized(&mut app, HIGH, vec![key(egui::Key::Space, true), typed]);
    frame_sized(&mut app, HIGH, vec![key(egui::Key::Space, false)]);
    let (text, _) = shown(&mut app, HIGH);
    assert!(!app.cursor.playing());
    let with_space = |line: &str| line.contains(' ') && line.replace(' ', "") == baud.to_string();
    assert!(text.lines().any(with_space), "{text}");
    app.ctx.memory_mut(egui::Memory::stop_text_input);
    app.rinex.open(std::path::Path::new("made-up.ubx"));
    shown(&mut app, HIGH);
    hit(&mut app, egui::Key::Space);
    assert!(!app.cursor.playing());
}

// The space bar on the focused button clicks it: Play starts once and does not stop in
// the same press.
#[test]
fn a_space_on_the_focused_play_button_plays_once() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &hundred())]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    let play = place_of(&mut app, "Play");
    let focused_on_play = |app: &App| {
        let focused = app.ctx.memory(|memory| memory.focused());
        let response = focused.and_then(|id| app.ctx.read_response(id));
        response.is_some_and(|response| response.rect.contains(play))
    };
    for _ in 0..200 {
        if focused_on_play(&app) {
            break;
        }
        hit(&mut app, egui::Key::Tab);
    }
    assert!(focused_on_play(&app));
    hit(&mut app, egui::Key::Space);
    assert!(app.cursor.playing());
    hit(&mut app, egui::Key::Space);
    assert!(!app.cursor.playing());
}

// With one moment there is no bar, so a kept moment would have no way back: it goes,
// and the keys do nothing.
#[test]
fn a_kept_moment_goes_when_one_moment_is_left() {
    let mut app = map_app();
    live(&mut app, 100.0, 1);
    open_files(&mut app, &[("a", &TEN)]);
    app.view = View::Map;
    slide(&mut app, 0.0);
    let (text, _) = shown(&mut app, HIGH);
    assert!(text.contains("not live"), "{text}");
    let number = app.files.rows().next().expect("a row").number();
    app.layers.hide(TrackOrigin::File(number));
    let (text, _) = shown(&mut app, HIGH);
    assert!(app.bar.slider.is_none());
    assert_eq!(moment(&app), None);
    assert!(!text.contains("not live"), "{text}");
    for pressed in [egui::Key::Space, egui::Key::Comma, egui::Key::Period] {
        hit(&mut app, pressed);
    }
    assert!(!app.cursor.playing());
    assert_eq!(moment(&app), None);
}

// Under the pointer of a plot the moment stays that of Play; a click there counts.
#[test]
fn the_pointer_over_a_plot_does_not_stop_play() {
    let mut app = App::offline();
    open_files(&mut app, &[("a", &hundred())]);
    app.view = View::Plots;
    shown(&mut app, HIGH);
    let plot = east_plot(&mut app);
    hit(&mut app, egui::Key::Space);
    frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(plot)]);
    pass(&mut app, 10);
    assert_eq!(moment(&app), Some(10.0));
    click_at(&mut app, plot);
    let kept = moment(&app).expect("a moment");
    assert!((40.0..60.0).contains(&kept), "{kept}");
    pass(&mut app, 2);
    assert_eq!(moment(&app), Some(kept + 2.0));
}

// The file that Play is in is hidden: Play goes on in the one that is left.
#[test]
fn play_goes_on_when_the_file_that_it_is_in_is_hidden() {
    let later: Vec<f64> = TEN.iter().map(|second| second + 1_000.0).collect();
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN), ("b", &later)]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    app.cursor.keep(midnight() + 5.0);
    hit(&mut app, egui::Key::Space);
    assert_eq!(moment(&app), Some(5.0));
    let number = app.files.rows().next().expect("a row").number();
    app.layers.hide(TrackOrigin::File(number));
    pass(&mut app, 1);
    assert_eq!(moment(&app), Some(1_001.0));
}

/// Leaves the pointer on the East plot of the layers of `app`, files or a recording,
/// clicks there and gives the place of the pointer and the moment that the click kept.
fn rest_on_a_plot(app: &mut App) -> (egui::Pos2, f64) {
    app.view = View::Plots;
    shown(app, HIGH);
    let plot = east_plot(app);
    click_at(app, plot);
    (plot, moment(app).expect("a moment"))
}

// A pointer that rests on a plot does not take back what the keys do.
#[test]
fn the_keys_hold_while_the_pointer_rests_on_a_plot() {
    let mut app = App::offline();
    open_files(&mut app, &[("a", &hundred())]);
    keys_hold_on_a_resting_pointer(&mut app, 100.0);
}

/// The steps, Pause and the end of Play in the view Plots, with the pointer on a plot
/// all the time; `end` is the last moment, in s after [`midnight`]. The moments of the
/// data are one second apart.
pub(super) fn keys_hold_on_a_resting_pointer(app: &mut App, end: f64) {
    let (plot, kept) = rest_on_a_plot(app);
    let is_at = |app: &App, second: f64| {
        let moment = moment(app).expect("a moment");
        assert!((moment - second).abs() < 0.01, "{moment} for {second}");
    };
    hit(app, egui::Key::Period);
    hit(app, egui::Key::Period);
    is_at(app, kept + 2.0);
    hit(app, egui::Key::Comma);
    is_at(app, kept + 1.0);
    hit(app, egui::Key::Space);
    pass(app, 10);
    hit(app, egui::Key::Space);
    is_at(app, kept + 11.0);
    // A pointer that moves while Play runs and then rests does not take the pause.
    hit(app, egui::Key::Space);
    let to = plot + egui::vec2(40.0, 0.0);
    frame_sized(app, HIGH, vec![egui::Event::PointerMoved(to)]);
    pass(app, 10);
    hit(app, egui::Key::Space);
    is_at(app, kept + 21.0);
    hit(app, egui::Key::Space);
    pass(app, 300);
    assert!(!app.cursor.playing());
    is_at(app, end);
}

// A double click in a plot shows all times again and keeps no moment, as on the map.
#[test]
fn a_double_click_in_a_plot_keeps_the_moment_of_before() {
    let mut app = App::offline();
    open_files(&mut app, &[("a", &hundred())]);
    app.view = View::Plots;
    for before in [None, Some(8.0)] {
        app.cursor.live();
        if let Some(second) = before {
            app.cursor.keep(midnight() + second);
        }
        shown(&mut app, HIGH);
        rest(&mut app);
        let plot = east_plot(&mut app);
        frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(plot)]);
        for pressed in [true, false, true, false] {
            frame_sized(&mut app, HIGH, vec![pointer_button(plot, pressed)]);
        }
        shown(&mut app, HIGH);
        assert_eq!(moment(&app), before);
    }
}

// The text at the top keeps its width while Play goes through the times.
#[test]
fn the_text_of_a_moment_keeps_its_width_while_play_runs() {
    let mut app = map_app();
    live(&mut app, 0.0, 601);
    shown(&mut app, HIGH);
    hit(&mut app, egui::Key::Space);
    let mut widths = Vec::new();
    for _ in 0..25 {
        app.set_now = Some(app.now() + Duration::from_millis(700));
        let (_, shapes) = frame_sized(&mut app, HIGH, Vec::new());
        let texts = texts_on_map(&shapes);
        let found = texts.iter().find(|(text, _)| text.starts_with("Shows "));
        let (_, rect) = found.expect("the text in every frame");
        widths.push(rect.width());
    }
    assert!(app.cursor.playing());
    widths.dedup();
    assert_eq!(widths.len(), 1, "{widths:?}");
}

// Follow and Go to receiver look at the place of the moment.
#[test]
fn follow_stays_with_the_position_of_the_moment_while_play_runs() {
    let mut app = map_app();
    live_far_apart(&mut app, 60);
    shown(&mut app, HIGH);
    let follow = place_of(&mut app, "Follow");
    click_at(&mut app, follow);
    assert!(
        (target_lat(&app) - (35.0 + 0.009 * 59.0)).abs() < 1e-6,
        "the newest"
    );
    hit(&mut app, egui::Key::Space);
    assert!(app.map.follows());
    for second in [10.0, 20.0] {
        pass(&mut app, 10);
        shown(&mut app, HIGH);
        assert_eq!(moment(&app), Some(second));
        let lat = target_lat(&app);
        assert!(
            (lat - (35.0 + 0.009 * second)).abs() < 1e-6,
            "{lat} at {second}"
        );
    }
    hit(&mut app, egui::Key::Space);
    app.cursor.keep(midnight() + 3.0);
    let off = place_of(&mut app, "Follow");
    click_at(&mut app, off);
    let go = place_of(&mut app, "Go to receiver");
    click_at(&mut app, go);
    assert!(
        (target_lat(&app) - 35.027).abs() < 1e-6,
        "{}",
        target_lat(&app)
    );
}

#[test]
fn go_to_receiver_is_off_at_a_moment_without_a_position() {
    let mut app = map_app();
    live(&mut app, 200_000.0, 11);
    open_files(&mut app, &[("old", &TEN)]);
    app.view = View::Map;
    slide(&mut app, 0.0);
    let camera = app.map.camera;
    hit(&mut app, egui::Key::F);
    assert_eq!(app.map.camera, camera);
    let go = place_of(&mut app, "Go to receiver");
    frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(go)]);
    rest(&mut app);
    let (text, _) = frame_sized(&mut app, HIGH, Vec::new());
    assert!(
        text.contains("No position of the receiver at this moment."),
        "{text}"
    );
}

/// The mark number `index` of the track of the file at `row`.
fn mark_of(app: &App, row: usize, index: usize) -> egui::Pos2 {
    let number = app.files.rows().nth(row).expect("a row").number();
    app.map.marks_of(TrackOrigin::File(number))[index]
}

/// Lets time pass, so that the next click is no part of the one before.
fn rest(app: &mut App) {
    for _ in 0..60 {
        frame_sized(app, HIGH, Vec::new());
    }
}

// A click near a mark keeps the time of its point; a click beside all marks does not.
#[test]
fn a_click_near_a_mark_keeps_its_time() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN), ("b", &TEN)]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    let mark = mark_of(&app, 1, 3);
    let apart = mark.distance(mark_of(&app, 1, 4));
    assert!(apart > 12.0, "marks apart: {apart}");
    click_at(&mut app, mark + egui::vec2(5.0, 0.0));
    assert_eq!(moment(&app), Some(3.0));
    rest(&mut app);
    let other = mark_of(&app, 1, 6);
    click_at(&mut app, other + egui::vec2(30.0, 0.0));
    assert_eq!(moment(&app), Some(3.0));
}

// Of two files with other times, the click takes the time of the file of the mark.
#[test]
fn a_click_takes_the_time_of_the_track_of_the_mark() {
    let later: Vec<f64> = TEN.iter().map(|second| second + 100.0).collect();
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN), ("b", &later)]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    for (row, wanted) in [(1, 103.0), (0, 3.0)] {
        app.cursor.live();
        rest(&mut app);
        let mark = mark_of(&app, row, 3);
        click_at(&mut app, mark);
        assert_eq!(moment(&app), Some(wanted), "row {row}");
    }
}

// Two files at the same places: the mark of the top row of the list wins.
#[test]
fn of_two_marks_as_near_the_top_row_wins() {
    let later: Vec<f64> = TEN.iter().map(|second| second + 100.0).collect();
    let mut app = map_app();
    open_files_apart(&mut app, &[("a", &TEN), ("b", &later)], 0.0);
    app.view = View::Map;
    shown(&mut app, HIGH);
    let mark = mark_of(&app, 1, 3);
    assert_eq!(mark, mark_of(&app, 0, 3), "one place");
    click_at(&mut app, mark);
    assert_eq!(moment(&app), Some(3.0));
}

// The pointer on a mark tells the name, the time and the type.
#[test]
fn the_pointer_on_a_mark_tells_its_track_time_and_type() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN)]);
    app.view = View::Map;
    shown(&mut app, HIGH);
    let mark = mark_of(&app, 0, 3);
    frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(mark)]);
    pass(&mut app, 30);
    let (text, _) = frame_sized(&mut app, HIGH, Vec::new());
    assert!(text.contains("2005-04-02 00:00:03.0 GPST"), "{text}");
    assert!(text.contains("fix"), "{text}");
}

// A double click zooms as before and gives back the moment of before, whether the first
// click kept another one or not.
#[test]
fn a_double_click_on_a_mark_zooms_and_keeps_the_moment() {
    let mut app = map_app();
    open_files(&mut app, &[("a", &TEN)]);
    app.view = View::Map;
    for before in [None, Some(8.0)] {
        app.cursor.live();
        if let Some(second) = before {
            app.cursor.keep(midnight() + second);
        }
        shown(&mut app, HIGH);
        rest(&mut app);
        let mark = mark_of(&app, 0, 3);
        let width = app.map.camera.expect("a camera").width_m;
        frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(mark)]);
        for pressed in [true, false, true, false] {
            frame_sized(&mut app, HIGH, vec![pointer_button(mark, pressed)]);
        }
        shown(&mut app, HIGH);
        assert_eq!(moment(&app), before);
        let zoomed = app.map.camera.expect("a camera").width_m;
        assert!((zoomed - width / 2.0).abs() < 1e-6, "{width} {zoomed}");
    }
}

// The oldest points leave after the marks were drawn: the click still finds the time of
// the point of the mark.
#[test]
fn a_click_finds_the_right_time_when_old_points_have_left() {
    let mut app = map_app();
    app.entry_mut().model.connected = true;
    let now = app.now();
    let origin = TrackOrigin::Raw(app.receivers.selected().id());
    let block = crate::track::BLOCK_POINTS;
    for i in 0..3 * block {
        // Each block stands at a place of its own, 20 m apart.
        let lat = (35.0 + 0.00018 * (i / block) as f64).to_radians();
        let place = Geodetic::from_raw([lat, 139.0_f64.to_radians(), 0.0]);
        let ecef = geodetic_to_ecef(&place).into_array();
        let time = Some(midnight() + i as f64);
        let point = TrackPoint::new(time, ecef, SolutionKind::Single);
        app.entry_mut().model.tracks.push(origin, point, now);
    }
    shown(&mut app, HIGH);
    let mark = app.map.marks_of(origin)[1];
    app.entry_mut().model.tracks.limit_to(2 * block);
    click_at(&mut app, mark);
    assert_eq!(moment(&app), Some(block as f64));
}

/// The files `slow`, from 0 to 10 s each second, and `fast`, the same time each 0.1 s,
/// `slow` first in the list and south of `fast`.
fn two_rates(app: &mut App, slow: &[f64]) {
    let fast: Vec<f64> = (0..=100).map(|i| f64::from(i) / 10.0).collect();
    open_files(app, &[("slow", slow), ("fast", &fast)]);
    app.view = View::Map;
}

/// The names of the track of `slow` on the map.
fn slow_names(shapes: &[egui::Shape]) -> Vec<String> {
    let texts = texts_on_map(shapes).into_iter().map(|(text, _)| text);
    texts.filter(|text| text.starts_with("slow.pos")).collect()
}

/// Where the point of epoch `index` of the file at `row` is seen.
pub(super) fn seen(app: &App, row: usize, index: usize) -> egui::Pos2 {
    let number = app.files.rows().nth(row).expect("a row").number();
    let file = app.files.open_file(number).expect("open");
    let point = file
        .track()
        .expect("a track")
        .epochs()
        .get(index)
        .expect("an epoch");
    let camera = app.map.camera.expect("a camera");
    let projection = Projection::new(camera, app.map.rect().expect("a map"));
    seen_at(&projection, point.ground()).expect("seen")
}

/// The middles of the inner shapes of the hollow marks of the first look.
fn hollow(shapes: &[egui::Shape]) -> Vec<egui::Pos2> {
    circles_of(shapes, 3.0)
}

/// Sets the speed of Play to one.
fn play_at_one(app: &mut App) {
    let list = place_of(app, "10x");
    click_at(app, list);
    let one = place_of(app, "1x");
    click_at(app, one);
}

// A file of 1 Hz keeps its mark and its name in every frame of Play.
#[test]
fn a_slow_file_keeps_its_mark_while_play_runs_over_a_faster_one() {
    let mut app = map_app();
    two_rates(&mut app, &TEN);
    shown(&mut app, HIGH);
    play_at_one(&mut app);
    app.cursor.keep(midnight());
    hit(&mut app, egui::Key::Space);
    for _ in 0..50 {
        app.set_now = Some(app.now() + Duration::from_millis(100));
        let (_, shapes) = frame_sized(&mut app, HIGH, Vec::new());
        let now = moment(&app).expect("a moment");
        let index = (now + 1e-6).floor() as usize;
        let mark = app.map.large[0].unwrap_or_else(|| panic!("no mark at {now}"));
        assert!(mark.distance(seen(&app, 0, index)) < 0.01, "at {now}");
        assert_eq!(slow_names(&shapes), ["slow.pos"], "{now}");
        assert!(hollow(&shapes).is_empty(), "{now}");
    }
    assert!(app.cursor.playing());
    assert!(moment(&app).expect("a moment") > 4.0);
}

// A gap takes the mark and the name away at one step after the last epoch.
#[test]
fn a_gap_takes_the_mark_of_a_slow_file_away() {
    let mut app = map_app();
    two_rates(
        &mut app,
        &[0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 8.0, 9.0, 10.0],
    );
    for (second, marked) in [(5.9, true), (6.0, false), (7.0, true)] {
        app.cursor.keep(midnight() + second);
        let (_, shapes) = shown(&mut app, HIGH);
        assert_eq!(app.map.large[0].is_some(), marked, "{second}");
        assert_eq!(!slow_names(&shapes).is_empty(), marked, "{second}");
        assert!(app.map.large[1].is_some());
    }
}

// Go to receiver and Follow take the held mark of a receiver beside a faster file.
#[test]
fn a_held_mark_is_one_to_go_to_and_to_follow() {
    let mut app = map_app();
    live_far_apart(&mut app, 20);
    two_rates(&mut app, &TEN);
    shown(&mut app, HIGH);
    play_at_one(&mut app);
    app.cursor.keep(midnight() + 3.3);
    shown(&mut app, HIGH);
    hit(&mut app, egui::Key::F);
    let lat = |second: f64| 35.0 + 0.009 * second;
    assert!(
        (target_lat(&app) - lat(3.0)).abs() < 1e-6,
        "{}",
        target_lat(&app)
    );
    let follow = place_of(&mut app, "Follow");
    click_at(&mut app, follow);
    hit(&mut app, egui::Key::Space);
    assert!(app.cursor.playing());
    for _ in 0..30 {
        app.set_now = Some(app.now() + Duration::from_millis(100));
        frame_sized(&mut app, HIGH, Vec::new());
        assert!(app.map.follows());
        let second = (moment(&app).expect("a moment") + 1e-6).floor();
        assert!((target_lat(&app) - lat(second)).abs() < 1e-6, "{second}");
        assert!(app.map.large[0].is_some(), "{second}");
    }
}

// The click takes the time of the point that it hit, not the moment.
#[test]
fn a_click_on_a_held_mark_keeps_the_time_of_its_point() {
    let mut app = map_app();
    two_rates(&mut app, &TEN);
    app.cursor.keep(midnight() + 3.3);
    shown(&mut app, HIGH);
    let mark = app.map.large[0].expect("a mark");
    click_at(&mut app, mark);
    assert_eq!(moment(&app), Some(3.0));
}

// When the time stands a held mark is hollow and its name says its age.
#[test]
fn a_held_mark_says_its_age_when_the_time_stands() {
    let mut app = map_app();
    two_rates(&mut app, &TEN);
    shown(&mut app, HIGH);
    play_at_one(&mut app);
    app.cursor.keep(midnight());
    hit(&mut app, egui::Key::Space);
    pass(&mut app, 30);
    while moment(&app).expect("a moment") < 3.25 {
        pass(&mut app, 1);
    }
    hit(&mut app, egui::Key::Space);
    assert!(!app.cursor.playing());
    app.cursor.keep(midnight() + 3.3);
    let (text, shapes) = shown(&mut app, HIGH);
    assert_eq!(slow_names(&shapes), ["slow.pos, 0.3 s before"]);
    assert_eq!(hollow(&shapes), [app.map.large[0].expect("a mark")]);
    assert!(text.lines().any(|line| line == "fast.pos"), "{text}");
    app.cursor.keep(midnight() + 4.0);
    let (_, shapes) = shown(&mut app, HIGH);
    assert_eq!(slow_names(&shapes), ["slow.pos"]);
    assert!(hollow(&shapes).is_empty());
    assert!(app.map.large[0].is_some());
}
