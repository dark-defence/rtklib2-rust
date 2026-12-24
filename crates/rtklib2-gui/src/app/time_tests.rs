//! Tests of the time bar and the moment in the window. A frame runs through
//! `egui::Context::run_ui`, as in the program. All data is made up.

use std::fmt::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};
use rtklib2_core::time::Time;

use super::draw_tests::{collect_text, place_of};
use super::*;
use crate::open::tests::settle;
use crate::track::{SolutionKind, TrackPoint};

/// The size of the small window of the checks.
const LOW: egui::Vec2 = egui::vec2(800.0, 500.0);
const HIGH: egui::Vec2 = egui::vec2(1280.0, 800.0);

/// Midnight of the first day of the made-up files.
fn midnight() -> Time {
    Time::from_gps_week(1316, 518_400.0).expect("a time")
}

/// Writes solution files, each with its name and the seconds of its epochs after
/// [`midnight`], and opens them. Each file lies 0.0005 deg north of the one before.
fn open_files(app: &mut App, made: &[(&str, &[f64])]) {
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
                let latitude = 35.0 + 0.0005 * file as f64 + i as f64 * 2e-5;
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
fn live(app: &mut App, from: f64, count: usize) {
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
fn frame_sized(
    app: &mut App,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> (String, Vec<egui::Shape>) {
    app.bar.slider = None;
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let mut text = String::new();
    let shapes: Vec<egui::Shape> = output.shapes.iter().map(|c| c.shape.clone()).collect();
    for shape in &shapes {
        collect_text(shape, &mut text);
    }
    (text, shapes)
}

/// Some frames of `size`; the last one is given.
fn shown(app: &mut App, size: egui::Vec2) -> (String, Vec<egui::Shape>) {
    for _ in 0..3 {
        frame_sized(app, size, Vec::new());
    }
    frame_sized(app, size, Vec::new())
}

fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Clicks at `pos`.
fn click_at(app: &mut App, pos: egui::Pos2) {
    frame_sized(app, HIGH, vec![egui::Event::PointerMoved(pos)]);
    frame_sized(app, HIGH, vec![pointer_button(pos, true)]);
    frame_sized(app, HIGH, vec![pointer_button(pos, false)]);
    shown(app, HIGH);
}

/// Clicks the slider at the place `share` of its rail, 0 to 1.
fn slide(app: &mut App, share: f32) {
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
fn texts_on_map(shapes: &[egui::Shape]) -> Vec<(String, egui::Rect)> {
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
    fn walk(shape: &egui::Shape, out: &mut Vec<egui::Pos2>) {
        match shape {
            egui::Shape::Circle(circle) if circle.radius == 6.0 => out.push(circle.center),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            _ => (),
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|shape| walk(shape, &mut out));
    out
}

const TEN: [f64; 11] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];

fn map_app() -> App {
    let mut app = App::offline();
    app.view = View::Map;
    app
}

// B1: the middle of the slider is the middle epoch, both files have their mark at it,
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

// B2: a kept moment stays while new epochs come in, and `Live` goes back to the newest.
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
