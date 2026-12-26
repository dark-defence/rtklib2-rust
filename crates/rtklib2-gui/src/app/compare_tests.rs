//! Draw tests of the card of the comparison and of what it draws on the map. A frame runs
//! through `egui::Context::run_ui`, as in the program. The tracks are made up, but for
//! the two stored output files of RTKLIB-EX.
//!
//! Each assert message starts with the id of its check; search the id in this file to
//! find the check.

use std::fmt::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rtklib2_core::coord::{
    EcefPosition, EnuVector, Geodetic, ecef_to_geodetic, enu_to_ecef, geodetic_to_ecef,
};
use rtklib2_core::time::Time;

use super::time_tests::{
    HIGH, LOW, click_at, frame_sized, hit, live, midnight, pass, pointer_button, seen, shown,
    texts_on_map,
};
use super::*;
use crate::estimate::Estimate;
use crate::map::projection::Camera;
use crate::open::tests::settle;
use crate::panels::map::{Chosen, Colouring, Distance, Lines};
use crate::track::{SolutionKind, TrackPoint};

/// 35 deg north, 139 deg east, 60 m: where the made-up tracks start.
fn start() -> Geodetic {
    Geodetic::from_raw([35.0_f64.to_radians(), 139.0_f64.to_radians(), 60.0])
}

/// A file: its name, whether its heights are above the geoid, and the seconds after
/// [`midnight`] with the place east, north and up of [`start`] (m).
pub(super) type Made<'a> = (&'a str, bool, Vec<(f64, [f64; 3])>);

pub(super) fn open_made(app: &mut App, made: &[Made<'_>]) {
    open_with(app, made, "", |_| "1 9".to_owned());
}

/// [`open_made`] with the names of more columns in `head` and, for the file at a place,
/// what follows the position in each of its lines.
fn open_with(app: &mut App, made: &[Made<'_>], head: &str, fields: impl Fn(usize) -> String) {
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let count = MADE.fetch_add(1, Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("compare-{}-{count}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let paths = made
        .iter()
        .enumerate()
        .map(|(number, (name, geoid, epochs))| {
            let height = if *geoid { "geodetic" } else { "ellipsoidal" };
            let mut text = format!(
                "% (lat/lon/height=WGS84/{height},Q=1:fix,2:float,3:sbas,4:dgps,5:single,\
                 6:ppp,ns=# of satellites)\n\
                 %  GPST          latitude(deg) longitude(deg)  height(m)   Q  ns{head}\n"
            );
            for &(second, enu) in epochs {
                let from = geodetic_to_ecef(&start()).into_array();
                let offset = enu_to_ecef(&start(), &EnuVector::from_raw(enu)).into_array();
                let at = std::array::from_fn(|i| from[i] + offset[i]);
                let place = ecef_to_geodetic(&EcefPosition::from_raw(at));
                let (tow, lat) = (518_400.0 + second, place.latitude_rad().to_degrees());
                let (lon, height) = (place.longitude_rad().to_degrees(), place.height_m());
                writeln!(
                    text,
                    "1316 {tow:.3} {lat:.9} {lon:.9} {height:.4} {}",
                    fields(number)
                )
                .expect("a line");
            }
            let path = folder.join(format!("{name}.pos"));
            std::fs::write(&path, text).expect("a file");
            path
        })
        .collect();
    open(app, paths);
    std::fs::remove_dir_all(folder).expect("removed");
}

fn open(app: &mut App, paths: Vec<PathBuf>) {
    app.open(paths);
    settle(&mut app.files, &app.ctx);
    app.view = View::Map;
}

/// 1 m north each 0.1 s from 0 to 10 s.
pub(super) fn fast() -> Made<'static> {
    let at = |i: i32| (f64::from(i) / 10.0, [0.0, f64::from(i), 0.0]);
    ("fast", false, (0..=100).map(at).collect())
}

/// The place of [`fast`] at each whole second, 5 m east, 2 m north and 1 m up of it.
pub(super) fn slow() -> Made<'static> {
    let at = |i: i32| (f64::from(i), [5.0, f64::from(10 * i) + 2.0, 1.0]);
    ("slow", false, (0..=10).map(at).collect())
}

/// A map with the card of the comparison on, over `made`.
pub(super) fn compared(made: &[Made<'_>]) -> App {
    let mut app = App::offline();
    open_made(&mut app, made);
    app.map.compare.on = true;
    app
}

/// Each text of the card with its box.
pub(super) fn card_texts(app: &App, shapes: &[egui::Shape]) -> Vec<(String, egui::Rect)> {
    let area = app.map.card.as_ref().expect("a card").0;
    let mut out = texts_on_map(shapes);
    out.retain(|(_, rect)| area.contains(rect.center()));
    out
}

/// The texts of the card, one a line.
fn card_words(app: &App, shapes: &[egui::Shape]) -> String {
    let texts = card_texts(app, shapes).into_iter().map(|(text, _)| text);
    texts.collect::<Vec<_>>().join("\n")
}

/// The texts of the row of the card that starts with `name`, from left to right, without
/// the name.
fn row(app: &App, shapes: &[egui::Shape], name: &str) -> Vec<String> {
    let texts = card_texts(app, shapes);
    // The list of the reference names a track too; a row is the last place of a name.
    let found = texts.iter().rev().find(|(text, _)| text == name);
    let middle = found
        .unwrap_or_else(|| panic!("{name}: {texts:?}"))
        .1
        .center()
        .y;
    let mut line: Vec<_> = texts
        .iter()
        .filter(|(text, rect)| (rect.center().y - middle).abs() < 4.0 && text != name)
        .filter(|(text, _)| !text.is_empty())
        .collect();
    line.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    line.into_iter().map(|(text, _)| text.clone()).collect()
}

pub(super) fn keep(app: &mut App, second: f64) {
    app.cursor.keep(midnight() + second);
}

/// The ends of the lines of the comparison.
fn lines(shapes: &[egui::Shape]) -> Vec<[egui::Pos2; 2]> {
    fn walk(shape: &egui::Shape, out: &mut Vec<[egui::Pos2; 2]>) {
        match shape {
            egui::Shape::LineSegment { points, stroke } if stroke.width == 2.4 => {
                out.push(*points);
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            _ => (),
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|shape| walk(shape, &mut out));
    out
}

// Time stands at 3.3 s: the slow track has no epoch there, and its row is of the moment
// 3.0 s that both have, as is its line.
#[test]
fn a_row_of_a_slow_track_is_of_the_moment_that_both_have() {
    let mut app = compared(&[fast(), slow()]);
    keep(&mut app, 3.3);
    let (_, shapes) = shown(&mut app, HIGH);
    let got = row(&app, &shapes, "slow.pos, 0.3 s before");
    assert_eq!(
        got,
        ["5.000", "2.000", "1.000", "5.385", "fix", "none"],
        "K14"
    );
    let words = card_words(&app, &shapes);
    assert!(words.contains("Metres at this moment"), "K14 {words}");
    let reference = row(&app, &shapes, "fast.pos");
    assert_eq!(reference, ["reference", "fix", "none"], "K14");
    let ends = lines(&shapes);
    assert_eq!(ends.len(), 1, "K14 {ends:?}");
    for (end, wanted) in ends[0].iter().zip([seen(&app, 0, 30), seen(&app, 1, 3)]) {
        assert!(end.distance(wanted) < 0.1, "K14 {end:?} {wanted:?}");
    }
}

// While Play runs the row holds the same numbers in every frame, names no age, and the
// card keeps its width.
#[test]
fn a_row_holds_while_play_runs() {
    let mut app = compared(&[fast(), slow()]);
    keep(&mut app, 3.3);
    shown(&mut app, HIGH);
    hit(&mut app, egui::Key::Space);
    let mut widths = Vec::new();
    for _ in 0..20 {
        app.set_now = Some(app.now() + Duration::from_millis(10));
        let (_, shapes) = frame_sized(&mut app, HIGH, Vec::new());
        let got = row(&app, &shapes, "slow.pos");
        assert_eq!(
            got,
            ["5.000", "2.000", "1.000", "5.385", "fix", "none"],
            "K15"
        );
        let words = card_words(&app, &shapes);
        assert!(
            words.contains("Metres at the last common epoch"),
            "K15 {words}"
        );
        assert!(!words.contains("before"), "K15 {words}");
        assert!(!words.contains("no position"), "K15 {words}");
        widths.push(app.map.card.as_ref().expect("a card").0.width());
    }
    assert!(app.cursor.playing(), "K15");
    widths.dedup();
    assert_eq!(widths.len(), 1, "K15 {widths:?}");
}

/// East, north, up and horizontal of the row that is not the reference, within 1e-6 m
/// of `wanted`.
fn near_table(app: &App, wanted: [f64; 4]) {
    let table = app.map.card.as_ref().and_then(|card| card.1.as_ref());
    let rows = &table.expect("a table").rows;
    let offset = rows.iter().find_map(|row| match row.distance {
        Distance::Of { offset, .. } => Some(offset),
        _ => None,
    });
    let offset = offset.expect("a distance");
    let flat = offset.east.hypot(offset.north);
    let got = [offset.east, offset.north, offset.up, flat];
    for (got, wanted) in got.into_iter().zip(wanted) {
        assert!((got - wanted).abs() < 1e-6, "K2 {got} {wanted}");
    }
}

// The two stored output files of RTKLIB-EX at 174570 s: single point minus relative.
#[test]
fn the_stored_files_give_the_distance_of_the_table() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/reference");
    let paths = ["rtk_multi_ar_cont", "spp_multi_str1"]
        .map(|name| PathBuf::from(format!("{folder}/{name}.pos")));
    let mut app = App::offline();
    open(&mut app, paths.to_vec());
    app.map.compare.on = true;
    app.cursor
        .keep(Time::from_gps_week(2442, 174_570.0).expect("a time"));
    let (_, shapes) = shown(&mut app, HIGH);
    let got = row(&app, &shapes, "spp_multi_str1.pos");
    assert_eq!(
        got[..5],
        ["0.844", "-0.446", "-1.756", "0.955", "single"],
        "K1"
    );
    let reference = row(&app, &shapes, "rtk_multi_ar_cont.pos");
    assert_eq!(reference[..2], ["reference", "fix"], "K1");
    near_table(&app, [0.843994858, -0.446060418, -1.756200070, 0.954618886]);
    // The first epoch of the single point solution: its own estimate.
    app.cursor
        .keep(Time::from_gps_week(2442, 172_800.0).expect("a time"));
    let (_, shapes) = shown(&mut app, HIGH);
    let got = row(&app, &shapes, "spp_multi_str1.pos");
    assert_eq!(got.last().expect("cells"), "4.20 m x 3.86 m (95%)", "K8");
    near_table(&app, [0.200994466, -0.518739389, -1.708500030, 0.556317651]);
}

// A reference of another day: its text, types without distances and no line. A file of
// heights above the geoid has no Up against one above the ellipsoid.
#[test]
fn a_reference_without_a_position_and_heights_of_other_kinds_say_so() {
    let other = (
        "other",
        false,
        vec![(50_000.0, [0.0; 3]), (50_001.0, [0.0; 3])],
    );
    let mut app = compared(&[other, fast(), slow()]);
    keep(&mut app, 3.0);
    let (_, shapes) = shown(&mut app, HIGH);
    let words = card_words(&app, &shapes);
    assert!(
        words.contains("other.pos has no position at this moment."),
        "K4 {words}"
    );
    assert_eq!(row(&app, &shapes, "slow.pos"), ["fix", "none"], "K4");
    assert_eq!(row(&app, &shapes, "other.pos"), ["reference"], "K4");
    assert!(lines(&shapes).is_empty(), "K4");
    let geoid = ("geoid", true, slow().2);
    let mut app = compared(&[fast(), geoid]);
    keep(&mut app, 3.0);
    let (_, shapes) = shown(&mut app, HIGH);
    let got = row(&app, &shapes, "geoid.pos");
    assert_eq!(got[..4], ["5.000", "2.000", "none", "5.385"], "K6");
    let part = TrackOrigin::Part { file: 1, part: 0 };
    assert_eq!(heights_of(part, &app.files), None, "K6 KML");
}

// The first solution file is the reference; the choice holds while it is shown and comes
// back with its track.
#[test]
fn the_reference_of_the_user_holds_while_it_is_shown() {
    let mut app = compared(&[fast(), slow()]);
    live_one(&mut app);
    keep(&mut app, 3.0);
    let (_, shapes) = shown(&mut app, HIGH);
    assert_eq!(row(&app, &shapes, "fast.pos")[0], "reference", "K7 default");
    let number = app.files.rows().nth(1).expect("a row").number();
    let slow = TrackOrigin::File(number);
    app.map.compare.reference = Some(Chosen::Track(slow));
    let (_, shapes) = shown(&mut app, HIGH);
    assert_eq!(row(&app, &shapes, "slow.pos")[0], "reference", "K7 choice");
    app.layers.hide(slow);
    let (_, shapes) = shown(&mut app, HIGH);
    assert_eq!(row(&app, &shapes, "fast.pos")[0], "reference", "K7 hidden");
    assert_eq!(
        app.map.compare.reference,
        Some(Chosen::Track(slow)),
        "K7 kept"
    );
    // The box of its row in the left panel shows it again. The window is high, so that
    // the row stands above the box of the ground map.
    let tall = egui::vec2(1280.0, 1000.0);
    let (_, shapes) = shown(&mut app, tall);
    let name = painted(&shapes).into_iter().find_map(|shape| match shape {
        egui::Shape::Text(text) if text.pos.x < 250.0 && text.galley.text() == "slow.pos" => {
            Some(text.visual_bounding_rect().center())
        }
        _ => None,
    });
    let at = egui::pos2(18.0, name.expect("K7 the name of the row").y + 21.0);
    frame_sized(&mut app, tall, vec![egui::Event::PointerMoved(at)]);
    frame_sized(&mut app, tall, vec![pointer_button(at, true)]);
    frame_sized(&mut app, tall, vec![pointer_button(at, false)]);
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(app.layers.is_shown(slow), "K7 shown");
    assert_eq!(row(&app, &shapes, "slow.pos")[0], "reference", "K7 again");
}

/// A raw position of a receiver at the first moments.
fn live_one(app: &mut App) {
    live(app, 0.0, 11);
}

// One track has nothing to compare with.
#[test]
fn one_track_gives_the_text_of_one_track_and_no_line() {
    let mut app = compared(&[fast()]);
    keep(&mut app, 3.0);
    let (_, shapes) = shown(&mut app, HIGH);
    let words = card_words(&app, &shapes);
    assert_eq!(
        words, "Show two tracks to compare them.\nKnown point...",
        "K12"
    );
    assert!(lines(&shapes).is_empty(), "K12");
}

/// Eight files beside each other.
pub(super) fn eight() -> Vec<Made<'static>> {
    let names = ["f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8"];
    let file = |(i, name): (usize, &'static str)| {
        let at = |second: i32| (f64::from(second), [3.0 * i as f64, f64::from(second), 0.0]);
        (name, false, (0..=5).map(at).collect())
    };
    names.into_iter().enumerate().map(file).collect()
}

// A small window: the card is at most 60 % of the height of the map and inside of it, its
// columns are Horizontal, Up and Type, and a scroll reaches the last row. A large one
// shows all rows.
#[test]
fn the_card_of_eight_tracks_fits_the_map() {
    for dark in [true, false] {
        let mut app = compared(&eight());
        app.ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        keep(&mut app, 3.0);
        let (_, shapes) = shown(&mut app, LOW);
        let area = app.map.card.as_ref().expect("a card").0;
        let map = app.map.rect().expect("a map");
        assert!(
            area.height() <= 0.6 * map.height() + 1.0,
            "K10 {area:?} {map:?}"
        );
        assert!(map.contains_rect(area), "K10 {area:?} {map:?}");
        let words = card_words(&app, &shapes);
        for wanted in ["Metres", "Horizontal", "Up", "Type", "f1.pos"] {
            assert!(
                words.lines().any(|line| line == wanted),
                "K10 {wanted}: {words}"
            );
        }
        assert!(
            !words.contains("East") && !words.contains("Own estimate"),
            "K10 {words}"
        );
        assert!(!words.lines().any(|line| line == "f8.pos"), "K10 {words}");
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        let over = egui::Event::PointerMoved(area.center());
        frame_sized(&mut app, LOW, vec![over, wheel]);
        pass(&mut app, 0);
        let camera = app.map.camera;
        let mut last = Vec::new();
        for _ in 0..40 {
            last = frame_sized(&mut app, LOW, Vec::new()).1;
        }
        let words = card_words(&app, &last);
        assert!(
            words.lines().any(|line| line == "f8.pos"),
            "K10 scroll {words}"
        );
        assert_eq!(app.map.camera, camera, "K10: the map stays");
        let (_, shapes) = shown(&mut app, HIGH);
        let words = card_words(&app, &shapes);
        for name in ["f1.pos", "f8.pos", "East", "Own estimate"] {
            assert!(
                words.lines().any(|line| line == name),
                "K10 {name}: {words}"
            );
        }
    }
}

// Without Compare the map is as before: no card, no ellipse and no line, and the same
// shapes after it was on.
#[test]
fn compare_off_leaves_the_map_as_it_was() {
    let mut app = compared(&[fast(), slow()]);
    app.map.compare.on = false;
    keep(&mut app, 3.3);
    let (_, before) = shown(&mut app, HIGH);
    assert!(app.map.card.is_none(), "K13");
    assert!(lines(&before).is_empty(), "K13");
    let button = super::draw_tests::place_of(&mut app, "Compare");
    click_at(&mut app, button);
    let (_, on) = shown(&mut app, HIGH);
    assert!(app.map.card.is_some(), "K13 on");
    assert_eq!(lines(&on).len(), 1, "K13 on");
    let button = super::draw_tests::place_of(&mut app, "Compare");
    click_at(&mut app, button);
    frame_sized(&mut app, HIGH, vec![egui::Event::PointerGone]);
    let (_, after) = shown(&mut app, HIGH);
    assert!(app.map.card.is_none(), "K13 off");
    assert_eq!(after.len(), before.len(), "K13");
}

// Without a moment the head names the last common epoch.
#[test]
fn without_a_moment_the_head_names_the_last_common_epoch() {
    let mut app = compared(&[fast(), slow()]);
    let (_, shapes) = shown(&mut app, HIGH);
    let words = card_words(&app, &shapes);
    assert!(
        words.contains("Metres at the last common epoch"),
        "K5 {words}"
    );
}

/// The shapes in the order in which they are painted.
fn painted(shapes: &[egui::Shape]) -> Vec<&egui::Shape> {
    fn walk<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            _ => out.push(shape),
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|shape| walk(shape, &mut out));
    out
}

/// The filled ellipses: place in the order of painting, middle, half width and the width
/// of the edge.
fn ellipses(shapes: &[egui::Shape]) -> Vec<(usize, egui::Pos2, f32, f32)> {
    let all = painted(shapes).into_iter().enumerate();
    all.filter_map(|(order, shape)| match shape {
        egui::Shape::Path(path) if path.closed && path.points.len() == 64 => {
            let bounds = egui::Rect::from_points(&path.points);
            let half = bounds.width() / 2.0;
            Some((order, bounds.center(), half, path.stroke.width))
        }
        _ => None,
    })
    .collect()
}

/// The dashes of the circle of the radius `radius` around `middle`.
fn dashes(shapes: &[egui::Shape], middle: egui::Pos2, radius: f32) -> usize {
    let on_circle = |shape: &&&egui::Shape| match shape {
        egui::Shape::LineSegment { points, stroke } => {
            stroke.width == 1.5 && (points[0].distance(middle) - radius).abs() < 1.0
        }
        _ => false,
    };
    painted(shapes).iter().filter(on_circle).count()
}

// A file with deviations has a filled ellipse with an edge around its large mark, a
// receiver with a reported radius a dashed circle; both lie under the marks. The boxes
// take the ellipses and the lines away.
#[test]
fn the_estimates_are_drawn_around_the_large_marks() {
    let mut app = App::offline();
    let head = "  sdn(m)  sde(m)  sdu(m)  sdne(m)  sdeu(m)  sdun(m)";
    let file = (
        "file",
        false,
        vec![(2.0, [0.0; 3]), (3.0, [0.0; 3]), (4.0, [0.0; 3])],
    );
    open_with(&mut app, &[file], head, |_| {
        "1 9 2.5 2.5 2.5 0 0 0".to_owned()
    });
    app.entry_mut().model.connected = true;
    let id = app.receivers.selected().id();
    let now = app.now();
    for second in [2.0, 3.0, 4.0] {
        let offset = EnuVector::from_raw([-15.0, 0.0, 0.0]);
        let from = geodetic_to_ecef(&start()).into_array();
        let offset = enu_to_ecef(&start(), &offset).into_array();
        let at = std::array::from_fn(|i| from[i] + offset[i]);
        let point = TrackPoint::new(Some(midnight() + second), at, SolutionKind::Single)
            .with_estimate(Estimate::Reported(4.0));
        let tracks = &mut app.entry_mut().model.tracks;
        tracks.push(TrackOrigin::Raw(id), point, now);
    }
    app.map.compare.on = true;
    app.map.camera = Some(Camera {
        lat: start().latitude_rad(),
        lon: start().longitude_rad(),
        width_m: 80.0,
    });
    app.map.stay();
    keep(&mut app, 3.0);
    let (_, shapes) = shown(&mut app, HIGH);
    let marks: Vec<egui::Pos2> = app.map.large.iter().copied().flatten().collect();
    assert_eq!(marks.len(), 2, "T1 {marks:?}");
    let drawn = ellipses(&shapes);
    assert_eq!(drawn.len(), 2, "T1 {drawn:?}");
    let all = painted(&shapes);
    let mut edged = Vec::new();
    for mark in &marks {
        let found = drawn.iter().find(|one| one.1.distance(*mark) < 1.0);
        let &(order, middle, radius, edge) = found.expect("T1 an ellipse at each mark");
        let above = all.iter().skip(order + 1).any(|shape| {
            let bounds = shape.visual_bounding_rect();
            bounds.width() < 24.0 && bounds.center().distance(*mark) < 1.0
        });
        assert!(above, "T1 under the mark {mark:?}");
        let dashed = dashes(&shapes, middle, radius) > 4;
        assert_ne!(edge > 0.0, dashed, "T1 edge {edge}");
        edged.push(edge > 0.0);
    }
    edged.sort_unstable();
    assert_eq!(edged, [false, true], "T1 one of each kind");
    assert_eq!(lines(&shapes).len(), 1, "T1 lines");
    let words = card_words(&app, &shapes);
    app.map.compare.ellipses = false;
    let (_, off) = shown(&mut app, HIGH);
    assert!(ellipses(&off).is_empty(), "T1 ellipses off");
    assert_eq!(lines(&off).len(), 1, "T1 ellipses off");
    app.map.compare.ellipses = true;
    app.map.compare.lines = Lines::Off;
    let (_, off) = shown(&mut app, HIGH);
    assert_eq!(ellipses(&off).len(), 2, "T1 lines off");
    assert!(lines(&off).is_empty(), "T1 lines off");
    // From far away the ellipses are under the marks; the card says the same.
    app.map.camera.as_mut().expect("a camera").width_m = 100_000.0;
    app.map.compare.lines = Lines::Moment;
    let (_, far) = shown(&mut app, HIGH);
    assert!(ellipses(&far).is_empty(), "K9 far");
    assert_eq!(card_words(&app, &far), words, "K9 same text");
}

// On a narrow map East, North and the own estimate stand in the hover of the whole row,
// also with the pointer on a number.
#[test]
fn the_row_of_a_narrow_card_tells_the_rest_in_its_hover() {
    let mut app = compared(&[fast(), slow()]);
    app.ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
    });
    keep(&mut app, 3.0);
    let (_, shapes) = shown(&mut app, LOW);
    let texts = card_texts(&app, &shapes);
    let number = texts.iter().find(|(text, _)| text == "5.385");
    let at = number.expect("L2 a number").1.center();
    frame_sized(&mut app, LOW, vec![egui::Event::PointerMoved(at)]);
    let (_, shapes) = shown(&mut app, LOW);
    let words: Vec<String> = texts_on_map(&shapes).into_iter().map(|one| one.0).collect();
    let words = words.join("\n");
    assert!(words.contains("East 5.000, North 2.000"), "L2 {words}");
    assert!(words.contains("Own estimate none"), "L2 {words}");
}

// A row of a narrow map that has nothing more to tell shows no tip; a row of a position
// does.
#[test]
fn a_row_of_a_narrow_card_without_a_position_has_no_tip() {
    let other = (
        "other",
        false,
        vec![(50_000.0, [0.0; 3]), (50_001.0, [0.0; 3])],
    );
    let mut app = compared(&[fast(), other]);
    app.ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
    });
    keep(&mut app, 3.0);
    for (name, tip) in [("other.pos", false), ("fast.pos", true)] {
        let (_, shapes) = shown(&mut app, LOW);
        let texts = card_texts(&app, &shapes);
        // The list of the reference names a track too; a row is the last place of a name.
        let found = texts.iter().rev().find(|(text, _)| text == name);
        let at = found.expect("L5 a row").1.center();
        frame_sized(&mut app, LOW, vec![egui::Event::PointerMoved(at)]);
        shown(&mut app, LOW);
        let shows = app.ctx.memory(|memory| {
            let mut layers = memory.areas().visible_layer_ids().into_iter();
            layers.any(|layer| layer.order == egui::Order::Tooltip)
        });
        assert_eq!(shows, tip, "L5 {name}");
        frame_sized(&mut app, LOW, vec![egui::Event::PointerGone]);
    }
}

/// The text of a solution file with an epoch each second from 0 to `end`, at the place
/// `enu` gives (m from [`start`]). The last epoch is a float one with a standard
/// deviation of 2 m when `last_differs`, all others are fixed ones with 1 m.
fn file_to(end: u8, last_differs: bool, enu: impl Fn(f64) -> [f64; 3]) -> String {
    let mut text = String::from(
        "% (lat/lon/height=WGS84/ellipsoidal,Q=1:fix,2:float,3:sbas,4:dgps,5:single,6:ppp,\
         ns=# of satellites)\n%  GPST          latitude(deg) longitude(deg)  height(m)   Q  \
         ns   sdn(m)   sde(m)   sdu(m)  sdne(m)  sdeu(m)  sdun(m)\n",
    );
    for second in 0..=end {
        let from = geodetic_to_ecef(&start()).into_array();
        let offset = EnuVector::from_raw(enu(f64::from(second)));
        let offset = enu_to_ecef(&start(), &offset).into_array();
        let at = std::array::from_fn(|i| from[i] + offset[i]);
        let place = ecef_to_geodetic(&EcefPosition::from_raw(at));
        let (q, sd) = match last_differs && second == end {
            true => (2, 2.0),
            false => (1, 1.0),
        };
        writeln!(
            text,
            "1316 {:.3} {:.9} {:.9} {:.4} {q} 9 {sd} {sd} {sd} 0 0 0",
            518_400.0 + f64::from(second),
            place.latitude_rad().to_degrees(),
            place.longitude_rad().to_degrees(),
            place.height_m(),
        )
        .expect("a line");
    }
    text
}

// Without a moment the rows are of the last epoch that the tracks have in common. Here it
// is 8 s: one track ends then, the reference at 9 s, one at 10 s. A track that ended at
// 2 s has no position there.
#[test]
fn without_a_moment_the_rows_are_of_the_last_common_epoch() {
    let folder = std::env::temp_dir().join(format!("compare-{}-common", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let files = [
        ("reference", file_to(9, true, |t| [0.0, t, 0.0])),
        ("common", file_to(8, false, |t| [6.0, t, 0.0])),
        ("long", file_to(10, false, |t| [3.0, 2.0 * t - 4.0, 0.0])),
        ("short", file_to(2, false, |t| [0.0, t, 0.0])),
    ];
    let paths = files.map(|(name, text)| {
        let path = folder.join(format!("{name}.pos"));
        std::fs::write(&path, text).expect("a file");
        path
    });
    let mut app = App::offline();
    open(&mut app, paths.to_vec());
    std::fs::remove_dir_all(folder).expect("removed");
    app.map.compare.on = true;
    let (_, shapes) = shown(&mut app, HIGH);
    let words = card_words(&app, &shapes);
    assert!(
        words.contains("Metres at the last common epoch"),
        "L6 {words}"
    );
    let short = row(&app, &shapes, "short.pos");
    assert_eq!(short, ["no position at this moment"], "L6");
    // East 3, north 2 x 8 - 4 - 8 = 4, so 5 on the ground.
    let long = row(&app, &shapes, "long.pos");
    assert_eq!(long[..5], ["3.000", "4.000", "0.000", "5.000", "fix"], "L6");
    let common = row(&app, &shapes, "common.pos");
    assert_eq!(common[..4], ["6.000", "0.000", "0.000", "6.000"], "L6");
    // The estimate of 8 s, a circle of sqrt(-2 ln 0.05) = 2.45 times 1 m.
    let reference = row(&app, &shapes, "reference.pos");
    assert_eq!(
        reference,
        ["reference", "fix", "2.45 m x 2.45 m (95%)"],
        "L6"
    );
}

// The reference has no epoch near the held mark of the other track: it has a gap there,
// and an epoch at the moment itself.
#[test]
fn a_row_of_tracks_with_no_moment_in_common_says_so() {
    let at = |seconds: f64| (seconds, [0.0; 3]);
    // 10 Hz from 0 to 10 s without the second from 3.0 to 3.9 s.
    let fast = (0..=100).filter(|i| !(30..40).contains(i));
    let fast = fast.map(|i| at(f64::from(i) / 10.0)).collect();
    let slow = [0.3, 1.3, 2.3, 3.3, 5.3].map(at).to_vec();
    let mut app = compared(&[("fast", false, fast), ("slow", false, slow)]);
    keep(&mut app, 4.0);
    let (_, shapes) = shown(&mut app, HIGH);
    let got = row(&app, &shapes, "slow.pos");
    assert_eq!(got, ["no common moment", "fix", "none"], "L7");
    assert!(lines(&shapes).is_empty(), "L7");
}

// The word `none` under Up tells why on the pointer.
#[test]
fn the_pointer_on_a_missing_up_says_why() {
    let geoid = ("geoid", true, slow().2);
    let mut app = compared(&[fast(), geoid]);
    app.ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
    });
    keep(&mut app, 3.0);
    let (_, shapes) = shown(&mut app, HIGH);
    let texts = card_texts(&app, &shapes);
    let found = texts.iter().rev().find(|(text, _)| text == "geoid.pos");
    let middle = found.expect("L8 a row").1.center().y;
    // Up is the first `none` of the row from the left.
    let cells = texts
        .iter()
        .filter(|(text, rect)| text == "none" && (rect.center().y - middle).abs() < 4.0);
    let up = cells.min_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    let up = up.expect("L8 Up").1.center();
    frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(up)]);
    let (_, shapes) = shown(&mut app, HIGH);
    let words: Vec<String> = texts_on_map(&shapes).into_iter().map(|one| one.0).collect();
    let words = words.join("\n").replace('\n', " ");
    assert!(
        words.contains("The two heights are of different kinds, or one is missing."),
        "L8 {words}"
    );
}

// Colour by solution type, five types and eight rows on a small map with a line at the
// top: the card reaches the place of the legend, and the legend stays inside of the map.
#[test]
fn the_legend_stays_inside_the_map_under_a_high_card() {
    let mut made = eight();
    made[0].0 = "a_reference_file_with_a_very_long_name";
    let mut app = App::offline();
    let types = [1, 2, 4, 5, 0];
    open_with(&mut app, &made, "", |i| {
        format!("{} 9", types[i % types.len()])
    });
    // A live receiver at an older moment puts a line at the top, so the card is lower.
    live_one(&mut app);
    app.map.compare.on = true;
    app.map.colour = Colouring::Kind;
    keep(&mut app, 3.0);
    let (_, _) = shown(&mut app, LOW);
    let legend = app.map.legend.expect("L4 a legend");
    let card = app.map.card.as_ref().expect("a card").0;
    let map = app.map.rect().expect("a map");
    // The legend has five rows.
    assert!(legend.height() > 5.0 * 14.0, "L4 five types {legend:?}");
    assert!(card.intersects(legend), "L4 the case {legend:?} {card:?}");
    assert!(map.contains_rect(legend), "L4 {legend:?} {map:?}");
}

/// The texts of the left panel of one frame, each with its box.
pub(super) fn left_texts(shapes: &[egui::Shape]) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) if text.pos.x < 250.0 => out.push((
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

fn left_words(shapes: &[egui::Shape]) -> String {
    let texts = left_texts(shapes).into_iter().map(|one| one.0);
    texts.collect::<Vec<_>>().join("\n")
}

/// Frames of `size` until the list says no `computing`; the last one is given.
pub(super) fn numbered(app: &mut App, size: egui::Vec2) -> Vec<egui::Shape> {
    for _ in 0..1_000 {
        let (_, shapes) = shown(app, size);
        if !left_words(&shapes).contains("computing") {
            return shapes;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("the numbers do not come");
}

/// The stored output files of RTKLIB-EX with these names, opened in this order.
fn stored(names: &[&str]) -> App {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/reference");
    let paths = names
        .iter()
        .map(|name| PathBuf::from(format!("{folder}/{name}.pos")));
    let mut app = App::offline();
    open(&mut app, paths.collect());
    app
}

/// Shows the tip of the text `of` of the left panel at once and gives the frame.
fn tip_of(app: &mut App, of: &str) -> String {
    app.ctx.global_style_mut(|style| {
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let shapes = numbered(app, HIGH);
    let found = left_texts(&shapes).into_iter().find(|one| one.0 == of);
    let at = found
        .unwrap_or_else(|| panic!("{of}: {}", left_words(&shapes)))
        .1
        .center();
    frame_sized(app, HIGH, vec![egui::Event::PointerMoved(at)]);
    let (words, _) = shown(app, HIGH);
    words
}

// The two stored files: the single point solution is 1.11 m from the relative one.
#[test]
fn the_list_says_how_far_each_track_is_from_the_reference() {
    let mut app = stored(&["rtk_multi_ar_cont", "spp_multi_str1"]);
    app.map.compare.on = true;
    let shapes = numbered(&mut app, HIGH);
    let words = left_words(&shapes);
    assert!(words.lines().any(|line| line == "1.11 m"), "{words}");
    assert!(words.lines().any(|line| line == "reference"), "{words}");
    assert!(
        words.replace('\n', " ").contains(
            "Numbers: 95% of the horizontal distances to rtk_multi_ar_cont.pos, at the same"
        ),
        "{words}"
    );
    let values = app.against.horizontal_95();
    assert_eq!(values.len(), 1, "{values:?}");
    assert!((values[0] - 1.109908).abs() < 1e-6, "{values:?}");
    let tip = tip_of(&mut app, "1.11 m");
    for wanted in [
        "120 moments",
        "Mean: East 0.780 m, North -0.521 m, Up -1.796 m",
        "RMS: East",
        "Longest time between the two epochs of a moment:",
        "also while the time stands at a moment",
    ] {
        assert!(tip.contains(wanted), "{wanted}: {tip}");
    }
}

// A file whose epochs are at no time of the reference.
#[test]
fn a_track_with_no_moment_of_the_reference_says_so_in_the_list() {
    let mut app = stored(&["rtk_multi_ar_cont", "rtk_gps_age"]);
    app.map.compare.on = true;
    let shapes = numbered(&mut app, HIGH);
    let words = left_words(&shapes);
    assert!(
        words.lines().any(|line| line == "no common moment"),
        "{words}"
    );
}

// Off again, the list is that of before.
#[test]
fn the_list_without_the_comparison_is_as_it_was() {
    let mut app = stored(&["rtk_multi_ar_cont", "spp_multi_str1"]);
    live(&mut app, 0.0, 20);
    let before = left_words(&shown(&mut app, HIGH).1);
    app.map.compare.on = true;
    let on = left_words(&numbered(&mut app, HIGH));
    assert_ne!(on, before);
    assert!(!on.contains("95% of the points are"), "{on}");
    app.map.compare.on = false;
    let after = left_words(&shown(&mut app, HIGH).1);
    assert_eq!(after, before);
    assert!(!after.contains("Numbers:"), "{after}");
}

// The widest numbers and words end inside the list, over no other text of their row.
#[test]
fn the_numbers_fit_the_list_of_a_small_window() {
    let far = |name, east: f64| {
        let at = move |i: i32| (f64::from(i), [east, f64::from(i), 0.0]);
        (name, false, (0..5).map(at).collect::<Vec<_>>())
    };
    let other_day = (
        "day",
        false,
        vec![(50_000.0, [0.0; 3]), (50_001.0, [0.0; 3])],
    );
    let mut app = compared(&[far("a", 0.0), far("b", 999.9), far("c", 1_105.9), other_day]);
    live(&mut app, 90_000.0, 3);
    // As narrow as the smallest window, and high enough that no row is out of view.
    let shapes = numbered(&mut app, egui::vec2(LOW.x, 1_400.0));
    let texts = left_texts(&shapes);
    for wanted in ["999.9 m", "1.1 km", "no common moment", "reference"] {
        let (_, number) = texts
            .iter()
            .find(|one| one.0 == wanted)
            .unwrap_or_else(|| panic!("{wanted}: {}", left_words(&shapes)));
        assert!(number.right() < 240.0, "{wanted} {number:?}");
        let met: Vec<_> = texts
            .iter()
            .filter(|one| one.0 != wanted && one.1.shrink(1.0).intersects(*number))
            .collect();
        assert!(met.is_empty(), "{wanted}: {met:?}");
    }
}

/// The line segments of the width of the lines every N seconds.
pub(super) fn thin_lines(shapes: &[egui::Shape]) -> usize {
    fn walk(shape: &egui::Shape) -> usize {
        match shape {
            egui::Shape::LineSegment { stroke, .. } => usize::from(stroke.width == 1.0),
            egui::Shape::Vec(shapes) => shapes.iter().map(walk).sum(),
            _ => 0,
        }
    }
    shapes.iter().map(walk).sum()
}

// The list of the lines of the card names N, and that choice draws a line at each of the
// 11 whole seconds beside the line of the moment.
#[test]
fn lines_every_n_seconds_are_chosen_in_the_card() {
    let mut app = compared(&[fast(), slow()]);
    keep(&mut app, 3.0);
    let (_, before) = shown(&mut app, HIGH);
    let pick = |app: &mut App, shapes: &[egui::Shape], text: &str| {
        let found = texts_on_map(shapes).into_iter().find(|one| one.0 == text);
        let at = found.unwrap_or_else(|| panic!("{text}")).1.center();
        click_at(app, at);
        shown(app, HIGH).1
    };
    let open = pick(&mut app, &before, "Lines: this moment");
    let after = pick(&mut app, &open, "Lines: every 1 s");
    assert_eq!(app.map.compare.lines, Lines::Every);
    assert_eq!(thin_lines(&after) - thin_lines(&before), 11);
    assert_eq!(lines(&after).len(), 1);
    assert!(card_words(&app, &after).contains("Lines: every 1 s"));
}

// Tracks 500 m apart: the lines of the other moments are too long for the map, the line
// of the moment of the card stays.
#[test]
fn a_long_line_of_the_moment_stays() {
    let at = |east: f64| move |i: i32| (f64::from(i), [east, 0.0, 0.0]);
    let near = ("near", false, (0..5).map(at(0.0)).collect::<Vec<_>>());
    let far = ("far", false, (0..5).map(at(500.0)).collect::<Vec<_>>());
    let mut app = compared(&[near, far]);
    app.map.compare.ellipses = false;
    keep(&mut app, 3.0);
    shown(&mut app, HIGH);
    let (_, before) = shown(&mut app, HIGH);
    app.map.compare.lines = Lines::Every;
    let (_, shapes) = shown(&mut app, HIGH);
    assert_eq!(thin_lines(&shapes), thin_lines(&before));
    let [[from, to]] = lines(&shapes)[..] else {
        panic!("{:?}", lines(&shapes));
    };
    assert!(from.distance(to) > 0.5 * HIGH.y, "{from:?} {to:?}");
}
