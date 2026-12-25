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

use super::time_tests::{HIGH, LOW, click_at, frame_sized, hit, midnight, pass, shown};
use super::*;
use crate::map::moves::seen_at;
use crate::map::projection::Projection;
use crate::open::tests::settle;
use crate::panels::map::Distance;

/// 35 deg north, 139 deg east, 60 m: where the made-up tracks start.
fn start() -> Geodetic {
    Geodetic::from_raw([35.0_f64.to_radians(), 139.0_f64.to_radians(), 60.0])
}

/// A file: its name, whether its heights are above the geoid, and the seconds after
/// [`midnight`] with the place east, north and up of [`start`] (m).
type Made<'a> = (&'a str, bool, Vec<(f64, [f64; 3])>);

fn open_made(app: &mut App, made: &[Made<'_>]) {
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let count = MADE.fetch_add(1, Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("compare-{}-{count}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let paths = made
        .iter()
        .map(|(name, geoid, epochs)| {
            let height = if *geoid { "geodetic" } else { "ellipsoidal" };
            let mut text = format!(
                "% (lat/lon/height=WGS84/{height},Q=1:fix,2:float,3:sbas,4:dgps,5:single,\
                 6:ppp,ns=# of satellites)\n\
                 %  GPST          latitude(deg) longitude(deg)  height(m)   Q  ns\n"
            );
            for &(second, enu) in epochs {
                let from = geodetic_to_ecef(&start()).into_array();
                let offset = enu_to_ecef(&start(), &EnuVector::from_raw(enu)).into_array();
                let at = std::array::from_fn(|i| from[i] + offset[i]);
                let place = ecef_to_geodetic(&EcefPosition::from_raw(at));
                let (tow, lat) = (518_400.0 + second, place.latitude_rad().to_degrees());
                let (lon, height) = (place.longitude_rad().to_degrees(), place.height_m());
                writeln!(text, "1316 {tow:.3} {lat:.9} {lon:.9} {height:.4} 1 9").expect("a line");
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
fn fast() -> Made<'static> {
    let at = |i: i32| (f64::from(i) / 10.0, [0.0, f64::from(i), 0.0]);
    ("fast", false, (0..=100).map(at).collect())
}

/// The place of [`fast`] at each whole second, 5 m east, 2 m north and 1 m up of it.
fn slow() -> Made<'static> {
    let at = |i: i32| (f64::from(i), [5.0, f64::from(10 * i) + 2.0, 1.0]);
    ("slow", false, (0..=10).map(at).collect())
}

/// A map with the card of the comparison on, over `made`.
fn compared(made: &[Made<'_>]) -> App {
    let mut app = App::offline();
    open_made(&mut app, made);
    app.map.compare.on = true;
    app
}

/// Each text of the card with its box.
fn card_texts(app: &App, shapes: &[egui::Shape]) -> Vec<(String, egui::Rect)> {
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => out.push((
                text.galley.text().to_owned(),
                text.galley.rect.translate(text.pos.to_vec2()),
            )),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, out)),
            _ => (),
        }
    }
    let area = app.map.card.as_ref().expect("a card").0;
    let mut out = Vec::new();
    shapes.iter().for_each(|shape| walk(shape, &mut out));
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

fn keep(app: &mut App, second: f64) {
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
    let camera = app.map.camera.expect("a camera");
    let projection = Projection::new(camera, app.map.rect().expect("a map"));
    let seen = |file: usize, index: usize| {
        let number = app.files.rows().nth(file).expect("a row").number();
        let file = app.files.open_file(number).expect("open");
        let points = file.track().expect("a track").epochs();
        let point = points.get(index).expect("an epoch");
        seen_at(&projection, point.ground()).expect("seen")
    };
    let ends = lines(&shapes);
    assert_eq!(ends.len(), 1, "K14 {ends:?}");
    for (end, wanted) in ends[0].iter().zip([seen(0, 30), seen(1, 3)]) {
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
    app.map.compare.reference = Some(slow);
    let (_, shapes) = shown(&mut app, HIGH);
    assert_eq!(row(&app, &shapes, "slow.pos")[0], "reference", "K7 choice");
    app.layers.hide(slow);
    let (_, shapes) = shown(&mut app, HIGH);
    assert_eq!(row(&app, &shapes, "fast.pos")[0], "reference", "K7 hidden");
    assert_eq!(app.map.compare.reference, Some(slow), "K7 kept");
}

/// A raw position of a receiver at the first moments.
fn live_one(app: &mut App) {
    super::time_tests::live(app, 0.0, 11);
}

// One track has nothing to compare with.
#[test]
fn one_track_gives_the_text_of_one_track_and_no_line() {
    let mut app = compared(&[fast()]);
    keep(&mut app, 3.0);
    let (_, shapes) = shown(&mut app, HIGH);
    let words = card_words(&app, &shapes);
    assert_eq!(words, "Show two tracks to compare them.", "K12");
    assert!(lines(&shapes).is_empty(), "K12");
}

/// Eight files beside each other.
fn eight() -> Vec<Made<'static>> {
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
