//! Draw tests of the known point: its window, the pick, the card, the list and the view
//! Plots. A frame runs through `egui::Context::run_ui`, as in the program. The points
//! are made up; the two stored output files of RTKLIB-EX give the numbers.

use std::path::PathBuf;
use std::time::Duration;

use rtklib2_core::time::Time;

use super::draw_tests::map_shapes;
use super::kml_tests::{kml_app, place};
use super::time_tests::{
    HIGH, LOW, frame_sized, hit, key, midnight, open_files, pointer_button, shown, texts_on_map,
};
use super::*;
use crate::known_point::Source;
use crate::map::projection::Projection;
use crate::open::tests::settle;
use crate::panels::config::tests::contrast;
use crate::panels::map::{Chosen, Lines};

/// The made-up point of the checks: latitude, longitude and height.
const V3: [&str; 3] = ["-35.3155258", "149.0100555", "799.84"];

/// The colour of the dot of the place of a KML file.
const PLACE: (&str, egui::Color32) = ("ff0000ff", egui::Color32::RED);

fn stored(names: &[&str]) -> App {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/reference");
    let paths = names
        .iter()
        .map(|name| PathBuf::from(format!("{folder}/{name}.pos")))
        .collect();
    let mut app = App::offline();
    app.open(paths);
    settle(&mut app.files, &app.ctx);
    app.view = View::Map;
    app
}

/// Every text of the frame with its box.
fn texts(shapes: &[egui::Shape]) -> Vec<(String, egui::Rect)> {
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
    let mut out = Vec::new();
    shapes.iter().for_each(|shape| walk(shape, &mut out));
    out
}

fn has(shapes: &[egui::Shape], wanted: &str) -> bool {
    texts(shapes).iter().any(|(text, _)| text == wanted)
}

fn words(shapes: &[egui::Shape]) -> String {
    let all: Vec<String> = texts(shapes).into_iter().map(|(text, _)| text).collect();
    all.join("\n")
}

/// The middle of the last drawn text `wanted`.
fn place_of(shapes: &[egui::Shape], wanted: &str) -> egui::Pos2 {
    let found = texts(shapes).into_iter().rev().find(|(t, _)| t == wanted);
    found
        .unwrap_or_else(|| panic!("no {wanted}: {}", words(shapes)))
        .1
        .center()
}

/// A click at `pos` in a window of `size`, and frames until the program is still.
fn click_in(app: &mut App, size: egui::Vec2, pos: egui::Pos2) -> Vec<egui::Shape> {
    frame_sized(app, size, vec![egui::Event::PointerMoved(pos)]);
    frame_sized(app, size, vec![pointer_button(pos, true)]);
    frame_sized(app, size, vec![pointer_button(pos, false)]);
    shown(app, size).1
}

fn click_on(app: &mut App, text: &str) -> Vec<egui::Shape> {
    let (_, shapes) = shown(app, HIGH);
    let pos = place_of(&shapes, text);
    click_in(app, HIGH, pos)
}

/// Opens the window, types `fields` and presses Use.
fn give(app: &mut App, fields: [&str; 3]) -> Vec<egui::Shape> {
    app.known.open();
    app.known.fill(fields);
    click_on(app, "Use")
}

/// The texts of the card of the comparison, row by row, from left to right.
fn row(app: &App, shapes: &[egui::Shape], name: &str) -> Vec<String> {
    let area = app.map.card.as_ref().expect("a card").0;
    let mut all = texts_on_map(shapes);
    all.retain(|(_, rect)| area.contains(rect.center()));
    let found = all.iter().rev().find(|(text, _)| text == name);
    let middle = found
        .unwrap_or_else(|| panic!("{name}: {all:?}"))
        .1
        .center()
        .y;
    let mut line: Vec<_> = all
        .iter()
        .filter(|(text, rect)| (rect.center().y - middle).abs() < 4.0 && text != name)
        .filter(|(text, _)| !text.is_empty())
        .collect();
    line.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    line.into_iter().map(|(text, _)| text.clone()).collect()
}

fn card_words(app: &App, shapes: &[egui::Shape]) -> String {
    let area = app.map.card.as_ref().expect("a card").0;
    let all = texts_on_map(shapes).into_iter();
    let inside = all.filter(|(_, rect)| area.contains(rect.center()));
    inside.map(|(text, _)| text).collect::<Vec<_>>().join("\n")
}

/// The first epoch of the single point solution.
fn first_epoch() -> Time {
    Time::from_gps_week(2442, 172_800.0).expect("a time")
}

/// Frames until the numbers of the list are there.
fn numbered(app: &mut App) -> Vec<egui::Shape> {
    for _ in 0..1_000 {
        let (_, shapes) = shown(app, HIGH);
        if !app.against.horizontal_95().is_empty() && !has(&shapes, "computing") {
            return shapes;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("no numbers");
}

// The point typed into the window: the row of the single point solution, and the number
// of the list over all its points.
#[test]
fn a_typed_point_gives_the_row_and_the_number_of_the_list() {
    let mut app = stored(&["spp_multi_str1"]);
    app.map.compare.on = true;
    app.cursor.keep(first_epoch());
    give(&mut app, V3);
    assert_eq!(app.map.compare.reference, Some(Chosen::Point));
    assert!(!app.known.is_open(), "Use closes the window");
    let shapes = numbered(&mut app);
    let got = row(&app, &shapes, "spp_multi_str1.pos");
    assert_eq!(
        got,
        [
            "0.652",
            "-0.553",
            "-1.570",
            "0.855",
            "single",
            "4.20 m x 3.86 m (95%)"
        ]
    );
    let found = app.against.horizontal_95();
    assert!((found[0] - 1.109_965).abs() < 1e-6, "{found:?}");
    assert!(has(&shapes, "1.11 m"), "{}", words(&shapes));
    assert!(has(
        &shapes,
        "Numbers: 95% of the horizontal distances to the known point."
    ));
    assert!(has(&shapes, "Known point"), "the name on the map");
    // The card with a known point names no error and no accuracy.
    let card = card_words(&app, &shapes).to_lowercase();
    assert!(card.contains("distances to the point that you gave."));
    assert!(
        !card.contains("error") && !card.contains("accuracy"),
        "{card}"
    );
    assert!(card.contains("relative to\nknown point"), "{card}");
}

// A point without a height gives no Up, in the card and in the view Plots.
#[test]
fn a_point_without_a_height_gives_no_up() {
    let mut app = stored(&["spp_multi_str1"]);
    app.map.compare.on = true;
    app.cursor.keep(first_epoch());
    give(&mut app, [V3[0], V3[1], ""]);
    let (_, shapes) = shown(&mut app, HIGH);
    let got = row(&app, &shapes, "spp_multi_str1.pos");
    assert_eq!(got[..4], ["0.652", "-0.553", "none", "0.855"]);
    app.view = View::Plots;
    app.plots.relative_to_known_point();
    for _ in 0..500 {
        let (text, _) = shown(&mut app, HIGH);
        if text.contains("The known point has no height, no Up here.") {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("no note");
}

#[test]
fn use_is_off_while_a_field_is_wrong_and_a_text_says_which() {
    let mut app = stored(&["spp_multi_str1"]);
    app.map.compare.on = true;
    app.known.open();
    for (fields, why) in [
        (
            ["91", V3[1], ""],
            "Latitude (deg): a number from -90 to 90.",
        ),
        (
            [V3[0], "abc", ""],
            "Longitude (deg): a number from -180 to 180.",
        ),
        (["", V3[1], ""], "Latitude (deg): a number from -90 to 90."),
    ] {
        app.known.fill(fields);
        let (_, shapes) = shown(&mut app, HIGH);
        assert!(has(&shapes, why), "{fields:?}");
        click_on(&mut app, "Use");
        assert!(
            app.known.is_open() && app.known.point().is_none(),
            "{fields:?}"
        );
    }
    app.known.fill(V3);
    click_on(&mut app, "Use");
    assert!(app.known.point().is_some(), "a good point is taken");
}

// Typing in the fields is the user's, and the keys of the time bar stay off.
#[test]
fn keys_in_a_field_change_no_moment() {
    let mut app = App::offline();
    app.view = View::Map;
    open_files(&mut app, &[("a", &[0.0, 1.0, 2.0])]);
    app.cursor.keep(midnight() + 1.0);
    app.known.open();
    let (_, shapes) = shown(&mut app, HIGH);
    let name = place_of(&shapes, "Latitude (deg)");
    click_in(&mut app, HIGH, name + egui::vec2(180.0, 0.0));
    let typed = egui::Event::Text(".".to_owned());
    frame_sized(&mut app, HIGH, vec![key(egui::Key::Period, true), typed]);
    hit(&mut app, egui::Key::Space);
    assert!(!app.cursor.playing());
    assert_eq!(app.cursor.at(), Some(midnight() + 1.0));
    assert!(app.known.fields()[0].contains('.'), "the field has it");
}

/// Presses `.` and Space: the next epoch, and Play.
fn step_and_play(app: &mut App) {
    frame_sized(app, HIGH, vec![key(egui::Key::Period, true)]);
    hit(app, egui::Key::Space);
}

// The window alone keeps the keys of the time bar off, with no field in use.
#[test]
fn keys_change_no_moment_while_the_window_is_open() {
    let mut app = App::offline();
    app.view = View::Map;
    open_files(&mut app, &[("a", &[0.0, 1.0, 2.0])]);
    app.cursor.keep(midnight() + 1.0);
    app.known.open();
    shown(&mut app, HIGH);
    step_and_play(&mut app);
    assert!(!app.cursor.playing());
    assert_eq!(app.cursor.at(), Some(midnight() + 1.0));
    // Without the window the same keys work.
    app.known.close();
    shown(&mut app, HIGH);
    step_and_play(&mut app);
    assert!(app.cursor.playing());
}

/// The window of one KML place in the middle of a map 200 m wide, ready to pick.
fn picking() -> App {
    let named = place(0.0, PLACE).replace("<Placemark>", "<Placemark><name>Mark 7</name>");
    let mut app = kml_app("pick", &[("a.kml", named)]);
    shown(&mut app, HIGH);
    let camera = app.map.camera.as_mut().expect("a camera");
    camera.width_m = 200.0;
    app.known.open();
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(has(&shapes, "Use"), "the window is there");
    click_on(&mut app, "Pick on the map");
    assert!(app.known.picking());
    app
}

fn projection(app: &App) -> Projection {
    let camera = app.map.camera.expect("a camera");
    Projection::new(camera, app.map.rect().expect("drawn"))
}

/// Where the KML place is drawn: the middle of the view.
fn dot(app: &App) -> egui::Pos2 {
    app.map.rect().expect("drawn").center()
}

#[test]
fn a_pick_near_a_kml_place_takes_its_place_and_farther_the_ground() {
    let mut app = picking();
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(has(
        &shapes,
        "Click the map to set the known point. Esc stops."
    ));
    assert!(
        !has(&shapes, "Use"),
        "the window is away while a pick waits"
    );
    let at = dot(&app) + egui::vec2(5.0, 0.0);
    let (lat, lon) = {
        let camera = app.map.camera.expect("a camera");
        (camera.lat.to_degrees(), camera.lon.to_degrees())
    };
    click_in(&mut app, HIGH, at);
    let point = app.known.point().expect("a point");
    assert_eq!(point.source, Source::Place(Some("Mark 7".into())));
    assert!((point.place.latitude_deg - lat).abs() < 1e-8);
    assert!((point.place.longitude_deg - lon).abs() < 1e-8);
    assert_eq!(point.place.height_m, None, "a place has no height");
    assert!(!app.known.picking() && app.known.is_open());
    assert_eq!(app.map.compare.reference, Some(Chosen::Point));
    // A height typed for the place keeps where the point comes from.
    let fields = app.known.fields().clone();
    app.known.fill([&fields[0], &fields[1], "12.5"]);
    click_on(&mut app, "Use");
    let point = app.known.point().expect("a point");
    assert_eq!(point.place.height_m, Some(12.5));
    assert_eq!(point.source, Source::Place(Some("Mark 7".into())));
    shown(&mut app, HIGH);
    // Another place is a typed one.
    app.known.open();
    app.known.fill([&fields[0], "0", "12.5"]);
    click_on(&mut app, "Use");
    assert_eq!(app.known.point().expect("a point").source, Source::Typed);

    // Without the file of the place, the ring still says its name.
    let mut app = picking();
    let at = dot(&app) + egui::vec2(5.0, 0.0);
    click_in(&mut app, HIGH, at);
    let number = app.files.rows().next().expect("a file").number();
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(has(&shapes, "Mark 7"));
    app.files.stop(number);
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(app.files.rows().next().is_none(), "the file is gone");
    assert!(has(&shapes, "Mark 7"), "{}", words(&shapes));

    let mut app = picking();
    let at = dot(&app) + egui::vec2(20.0, 0.0);
    let ground = projection(&app).ground_at(at).expect("on the globe");
    click_in(&mut app, HIGH, at);
    let point = app.known.point().expect("a point");
    assert_eq!(point.source, Source::Picked);
    assert!((point.place.latitude_deg - ground.latitude_rad().to_degrees()).abs() < 1e-8);
    assert!((point.place.longitude_deg - ground.longitude_rad().to_degrees()).abs() < 1e-8);
    assert_eq!(point.place.height_m, None);
    let off = "Picked on the map: can be metres off.";
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(has(&shapes, off));
    // A height keeps the text, and another latitude alone ends it.
    let fields = app.known.fields().clone();
    app.known.fill([&fields[0], &fields[1], "7"]);
    click_on(&mut app, "Use");
    app.known.open();
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(has(&shapes, off), "{}", words(&shapes));
    app.known.fill(["0", &fields[1], "7"]);
    click_on(&mut app, "Use");
    app.known.open();
    let (_, shapes) = shown(&mut app, HIGH);
    assert_eq!(app.known.point().expect("a point").source, Source::Typed);
    assert!(!has(&shapes, off), "{}", words(&shapes));
}

#[test]
fn esc_and_another_view_end_a_pick() {
    let mut app = picking();
    hit(&mut app, egui::Key::Escape);
    assert!(!app.known.picking() && app.known.point().is_none());
    let mut app = picking();
    app.view = View::Plots;
    shown(&mut app, HIGH);
    assert!(!app.known.picking());
}

// The pick takes the first click: a mark under it gives no moment, and a double click
// after it takes back no older one.
#[test]
fn a_pick_on_a_mark_takes_no_moment() {
    let mut app = App::offline();
    app.view = View::Map;
    open_files(&mut app, &[("a", &[0.0, 1.0, 2.0])]);
    shown(&mut app, HIGH);
    let number = app.files.rows().next().expect("a file").number();
    app.map.go_to(TrackOrigin::File(number));
    shown(&mut app, HIGH);
    let marks = app.map.marks_of(TrackOrigin::File(number));
    let mark = marks[0];
    click_in(&mut app, HIGH, mark);
    let before = app.cursor.at();
    assert_eq!(before, Some(midnight()), "a click on the mark keeps it");
    app.known.open();
    // Without a pick a click on another mark keeps its moment.
    for _ in 0..40 {
        frame_sized(&mut app, HIGH, Vec::new());
    }
    click_in(&mut app, HIGH, marks[2]);
    assert_ne!(app.cursor.at(), before);
    app.cursor.keep(before.expect("a moment"));
    app.known.open();
    shown(&mut app, HIGH);
    click_on(&mut app, "Pick on the map");
    let other = marks[2];
    frame_sized(&mut app, HIGH, vec![egui::Event::PointerMoved(other)]);
    // Time passes, so that the click on the button is not part of a double click.
    for _ in 0..40 {
        frame_sized(&mut app, HIGH, Vec::new());
    }
    // Two clicks, one right after the other: the second is that of a double one.
    for _ in 0..2 {
        let click = vec![pointer_button(other, true), pointer_button(other, false)];
        frame_sized(&mut app, HIGH, click);
    }
    shown(&mut app, HIGH);
    assert!(app.known.point().is_some());
    assert_eq!(app.cursor.at(), before);
}

#[test]
fn the_base_station_of_a_file_is_taken() {
    let mut app = stored(&["rtk_multi_ar_cont"]);
    app.known.open();
    click_on(&mut app, "Base station of a file...");
    click_on(&mut app, "rtk_multi_ar_cont.pos");
    let point = app.known.point().expect("a point");
    let height = point.place.height_m.expect("a height");
    assert!((point.place.latitude_deg + 35.316_153_519).abs() < 1e-9);
    assert!((point.place.longitude_deg - 149.010_157_631).abs() < 1e-9);
    assert!((height - 802.45).abs() < 5e-4);
    assert_eq!(app.known.fields()[0], "-35.316153519");
    assert_eq!(app.known.fields()[1], "149.010157631");
    assert_eq!(app.known.fields()[2], "802.450");
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(has(
        &shapes,
        "Base station of rtk_multi_ar_cont.pos, not the place of the rover."
    ));
    assert_eq!(app.map.compare.reference, Some(Chosen::Point));
    assert!(app.known.is_open(), "the window stays");
    // Use keeps the point as it is, with its source.
    click_on(&mut app, "Use");
    let point = app.known.point().expect("a point");
    assert!(matches!(point.source, Source::Base(_)));
}

// The list of the base stations is off without a file that names one, and holds only
// the files that name one.
#[test]
fn only_files_with_a_base_station_are_offered() {
    let mut app = stored(&["spp_multi_str1"]);
    app.known.open();
    click_on(&mut app, "Base station of a file...");
    shown(&mut app, HIGH);
    assert!(!egui::Popup::is_any_open(&app.ctx), "no list opens");
    assert!(app.known.point().is_none());
    let mut app = stored(&["rtk_multi_ar_cont", "spp_multi_str1"]);
    app.known.open();
    let closed = shown(&mut app, HIGH).1;
    let shapes = click_on(&mut app, "Base station of a file...");
    assert!(egui::Popup::is_any_open(&app.ctx), "a list opens");
    let count = |shapes: &[egui::Shape], name: &str| {
        texts(shapes).iter().filter(|one| one.0 == name).count()
    };
    let more = |name: &str| count(&shapes, name) - count(&closed, name);
    assert_eq!(more("rtk_multi_ar_cont.pos"), 1, "{}", words(&shapes));
    assert_eq!(more("spp_multi_str1.pos"), 0, "{}", words(&shapes));
}

// A card of one track offers the button, a removed point gives back the default, and
// lines of every N seconds are not offered about a point.
#[test]
fn the_card_opens_the_window_and_a_removed_point_gives_the_default_back() {
    let mut app = stored(&["spp_multi_str1"]);
    app.map.compare.on = true;
    app.map.compare.lines = Lines::Every;
    app.cursor.keep(first_epoch());
    click_on(&mut app, "Known point...");
    assert!(app.known.is_open());
    give(&mut app, V3);
    let (_, shapes) = shown(&mut app, HIGH);
    let card = card_words(&app, &shapes);
    assert!(card.contains("Lines: this moment"), "{card}");
    app.known.open();
    click_on(&mut app, "Remove");
    assert_eq!(app.map.compare.reference, None);
    assert!(app.known.point().is_none() && !app.known.is_open());
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(has(&shapes, "Show two tracks to compare them."));
}

#[test]
fn the_plots_open_the_window() {
    let mut app = stored(&["spp_multi_str1"]);
    app.view = View::Plots;
    app.plots.relative_to_known_point();
    click_on(&mut app, "Known point...");
    assert!(app.known.is_open());
    give(&mut app, V3);
    // The text stands below the table, so the window is high.
    let tall = egui::vec2(1280.0, 1600.0);
    for _ in 0..500 {
        let (_, shapes) = shown(&mut app, tall);
        if has(&shapes, "Relative to the known point.") {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the plots are not about the point");
}

// The place of the point is private: no status line, no text of a debug output.
#[test]
fn the_point_is_in_no_status_line_and_no_debug_text() {
    let mut app = stored(&["spp_multi_str1"]);
    app.map.compare.on = true;
    let fields = ["-35.3155258", "149.0100555", "4321.5"];
    give(&mut app, fields);
    let (_, shapes) = shown(&mut app, HIGH);
    let status: Vec<_> = texts(&shapes)
        .into_iter()
        .filter(|(_, rect)| rect.top() > HIGH.y - 25.0)
        .collect();
    assert!(!status.is_empty(), "there is a status line");
    let mut debug = format!("{:?}{:?}", app.known.point(), app.plots);
    for (text, _) in status {
        debug.push_str(&text);
    }
    let held = app.known.fields().join(" ");
    for part in ["35.315", "149.010", "4321"] {
        assert!(held.contains(part), "the panel has it: {held}");
        assert!(!debug.contains(part), "{debug}");
    }
}

#[test]
fn the_window_and_its_buttons_are_inside_a_small_window() {
    let mut app = stored(&["rtk_multi_ar_cont"]);
    app.map.compare.on = true;
    app.known.open();
    app.known.fill(V3);
    let (_, shapes) = shown(&mut app, LOW);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, LOW);
    for text in [
        "Known point",
        "Latitude (deg)",
        "Pick on the map",
        "Base station of a file...",
        "Use",
        "Remove",
    ] {
        let found = texts(&shapes).into_iter().rev().find(|(t, _)| t == text);
        let (_, rect) = found.unwrap_or_else(|| panic!("{text}"));
        assert!(screen.contains_rect(rect), "{text} {rect}");
    }
    let pos = place_of(&shapes, "Use");
    click_in(&mut app, LOW, pos);
    assert!(app.known.point().is_some(), "the button is reached");
}

// The ring with a cross is drawn at the point, with its name, also without the card.
#[test]
fn the_point_has_a_ring_and_a_name_on_the_map() {
    let mut app = stored(&["spp_multi_str1"]);
    give(&mut app, V3);
    let number = app.files.rows().next().expect("a file").number();
    app.map.go_to(TrackOrigin::File(number));
    shown(&mut app, HIGH);
    let at = app.known.point().expect("a point").ground();
    let seen = crate::map::moves::seen_at(&projection(&app), at).expect("in view");
    let ring = |shape: &egui::Shape| matches!(shape, egui::Shape::Circle(c) if c.radius == 9.0 && c.center.distance(seen) < 0.5);
    fn any(shape: &egui::Shape, ring: &dyn Fn(&egui::Shape) -> bool) -> bool {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().any(|one| any(one, ring)),
            _ => ring(shape),
        }
    }
    assert!(map_shapes(&mut app).iter().any(|shape| any(shape, &ring)));
    let (_, shapes) = shown(&mut app, HIGH);
    let name = place_of(&shapes, "Known point");
    assert!(
        (name.y - seen.y).abs() < 1.0,
        "beside the ring: {name} {seen}"
    );
}

// Nothing changes while the window is open: the program draws no frame after frame.
#[test]
fn an_open_window_asks_for_no_frames() {
    let mut app = App::offline();
    app.view = View::Map;
    app.ground.base = crate::map::ground::Base::World;
    app.known.open();
    for _ in 0..10 {
        shown(&mut app, HIGH);
    }
    let ctx = app.ctx.clone();
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| ());
    output.textures_delta.clear();
    let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert!(delay > Duration::ZERO, "{:?}", ctx.repaint_causes());
}

// The button of the card shows the window while a pick waits, and so ends the pick.
#[test]
fn the_button_of_the_card_ends_a_pick() {
    let mut app = stored(&["spp_multi_str1"]);
    app.map.compare.on = true;
    app.known.open();
    click_on(&mut app, "Pick on the map");
    assert!(app.known.picking());
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(!has(&shapes, "Use"));
    click_on(&mut app, "Known point...");
    assert!(!app.known.picking() && app.known.is_open());
    assert!(app.known.point().is_none());
    let (_, shapes) = shown(&mut app, HIGH);
    assert!(has(&shapes, "Use"));
}

// The line that says which field is wrong can be read in both themes.
#[test]
fn the_line_of_a_wrong_field_has_a_contrast_of_4_5() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut app = App::offline();
        app.view = View::Map;
        app.ctx.set_theme(theme);
        app.known.open();
        app.known.fill(["91", "0", ""]);
        let (_, shapes) = shown(&mut app, HIGH);
        let why = "Latitude (deg): a number from -90 to 90.";
        let ink = ink_of(&shapes, why).expect("the line");
        let back = app.ctx.global_style().visuals.window_fill;
        let ratio = contrast(ink, back);
        assert!(ratio >= 4.5, "{theme:?}: {ratio}");
    }
}

/// The colour of the drawn text `wanted`.
fn ink_of(shapes: &[egui::Shape], wanted: &str) -> Option<egui::Color32> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Text(text) if text.galley.text() == wanted => {
            let section = text.galley.job.sections.first()?.format.color;
            let plain = section == egui::Color32::PLACEHOLDER;
            let color = text.override_text_color;
            Some(color.unwrap_or(if plain { text.fallback_color } else { section }))
        }
        egui::Shape::Vec(shapes) => ink_of(shapes, wanted),
        _ => None,
    })
}

/// Whether the program itself asks for another frame after a click on the text
/// `wanted`.
fn asks_after_click(app: &mut App, wanted: &str) -> bool {
    let (_, shapes) = shown(app, HIGH);
    let pos = place_of(&shapes, wanted);
    frame_sized(app, HIGH, vec![egui::Event::PointerMoved(pos)]);
    frame_sized(app, HIGH, vec![pointer_button(pos, true)]);
    frame_sized(app, HIGH, vec![pointer_button(pos, false)]);
    let mut causes = Vec::new();
    let mut output = app.ctx.clone().run_ui(egui::RawInput::default(), |ui| {
        causes = ui.ctx().repaint_causes();
    });
    output.textures_delta.clear();
    causes.iter().any(|cause| cause.file.ends_with("app.rs"))
}

// The views are drawn before the window: a change of it, of the point or of a pick
// shows in one more frame, which the program asks for.
#[test]
fn a_change_of_the_window_the_point_or_the_pick_asks_for_a_frame() {
    let mut app = stored(&["spp_multi_str1"]);
    app.map.compare.on = true;
    assert!(asks_after_click(&mut app, "Known point..."), "the window");
    assert!(app.known.is_open());
    app.known.fill(V3);
    assert!(asks_after_click(&mut app, "Use"), "the point");
    assert!(app.known.point().is_some() && !app.known.is_open());
    app.known.open();
    assert!(asks_after_click(&mut app, "Pick on the map"), "the pick");
    assert!(app.known.picking());
}

/// One frame of `app`: its texts.
fn one_frame(app: &mut App) -> String {
    words(&frame_sized(app, HIGH, Vec::new()).1)
}

/// Frames until the view Plots shows the ground plot.
fn until_ground(app: &mut App) {
    for _ in 0..1_000 {
        if one_frame(app).contains("Ground, grid") {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("no ground plot");
}

// A file is hidden and the point changes while the view Plots is not there: back in it,
// no mark of before is painted, which were of files that are not all there.
#[test]
fn a_new_point_and_a_hidden_file_leave_no_old_ground_plot() {
    let mut app = stored(&["spp_multi_str1", "rtk_multi_ar_cont"]);
    app.view = View::Plots;
    app.plots.relative_to_known_point();
    give(&mut app, V3);
    until_ground(&mut app);
    assert!(app.plots.ground_files().contains(&1), "marks of both files");
    app.view = View::Map;
    let second = app.files.rows().nth(1).expect("a file").number();
    app.layers.hide(TrackOrigin::File(second));
    give(&mut app, ["-35.3145258", V3[1], V3[2]]);
    app.view = View::Plots;
    let first = one_frame(&mut app);
    assert!(!first.contains("Ground, grid"), "{first}");
    until_ground(&mut app);
    let marks = app.plots.ground_files();
    assert!(!marks.is_empty() && marks.iter().all(|&file| file == 0));
}
