//! Tests of KML files in the window: their shapes on the map and the boxes of their
//! rows. The files are made up.

use std::path::PathBuf;

use eframe::egui::epaint::{ColorMode, Shape};
use eframe::egui::{Color32, Pos2};

mod states;
mod tracks;

use super::draw_tests::{SCREEN, click, frame, map_window, place_of, spoken};
use super::*;
use crate::map::ground::Base;
use crate::open::tests::settle;
use crate::track::{SolutionKind, TrackOrigin, TrackPoint};
use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};

/// The place in the middle of the view of the tests.
const LAT: f64 = 47.4;
const LON: f64 = 8.5;

/// The colours that the made-up files give their shapes, each as KML writes it and as
/// egui draws it.
const RED: (&str, Color32) = ("ff0000ff", Color32::from_rgb(255, 0, 0));
const GREEN: (&str, Color32) = ("ff00ff00", Color32::from_rgb(0, 255, 0));
const BLUE: (&str, Color32) = ("ffff0000", Color32::from_rgb(0, 0, 255));

/// The radius of the dot of a place (points).
const DOT_RADIUS: f32 = 3.6;

/// A folder of this run for the files of one test. It is removed with its files when
/// the value goes, also when the test fails.
pub(super) struct Folder(PathBuf);

impl Folder {
    pub(super) fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // A folder that cannot be removed stays; it does not fail the test.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A new folder of this run for the files of the test `case`.
pub(super) fn folder(case: &str) -> Folder {
    let name = format!("rtklib2-kml-{case}-{}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).expect("make the folder");
    Folder(folder)
}

/// A place east of the middle of the view by `east` thousandths of a degree.
pub(super) fn place(east: f64, (colour, _): (&str, Color32)) -> String {
    let lon = LON + east / 1000.0;
    format!(
        "<Placemark><Style><IconStyle><color>{colour}</color></IconStyle></Style>\
         <Point><coordinates>{lon},{LAT}</coordinates></Point></Placemark>"
    )
}

/// A line across the view, `north` thousandths of a degree from its middle, 5 wide.
fn line(north: f64, (colour, _): (&str, Color32)) -> String {
    let lat = LAT + north / 1000.0;
    format!(
        "<Placemark><Style><LineStyle><color>{colour}</color><width>5</width>\
         </LineStyle></Style><LineString><coordinates>8.499,{lat} 8.501,{lat}\
         </coordinates></LineString></Placemark>"
    )
}

fn area((colour, _): (&str, Color32)) -> String {
    format!(
        "<Placemark><Style><PolyStyle><color>{colour}</color></PolyStyle></Style>\
         <Polygon><outerBoundaryIs><LinearRing><coordinates>8.4995,47.3996 8.5005,47.3996 \
         8.5005,47.3999 8.4995,47.3996</coordinates></LinearRing></outerBoundaryIs>\
         </Polygon></Placemark>"
    )
}

/// Opens one KML file for each `(name, body)` in a window with the view Map on the
/// middle of the tests, over the built-in map.
pub(super) fn kml_app(case: &str, files: &[(&str, String)]) -> App {
    let mut app = map_window(LAT, LON, 1_000.0);
    app.ground.base = Base::World;
    add(&mut app, case, files);
    app
}

/// Opens further files and reads them; the view Map stays.
pub(super) fn add(app: &mut App, case: &str, files: &[(&str, String)]) {
    let folder = folder(case);
    let paths = files.iter().map(|(name, body)| {
        let path = folder.join(name);
        let text = format!("<kml><Document>{body}</Document></kml>");
        std::fs::write(&path, text).expect("write the file");
        path
    });
    app.open(paths.collect());
    settle(&mut app.files, &app.ctx);
    app.view = View::Map;
}

/// The shapes of one frame of the window, in their order.
pub(super) fn shapes(app: &mut App) -> Vec<Shape> {
    shapes_in(app, SCREEN)
}

/// The shapes of one frame in a window of `size` points, in their order.
pub(super) fn shapes_in(app: &mut App, size: egui::Vec2) -> Vec<Shape> {
    fn walk(shape: Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.into_iter().for_each(|one| walk(one, out)),
            shape => out.push(shape),
        }
    }
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, size)),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    let mut all = Vec::new();
    for clipped in output.shapes {
        walk(clipped.shape, &mut all);
    }
    all
}

/// The dots of places: the colour and the centre of each, in the order of drawing.
pub(super) fn dots(app: &mut App) -> Vec<(Color32, Pos2)> {
    let circles = shapes(app).into_iter().filter_map(|shape| match shape {
        Shape::Circle(circle) if circle.radius == DOT_RADIUS => Some((circle.fill, circle.center)),
        _ => None,
    });
    circles.collect()
}

/// The place in the order of drawing of the first shape of each sort that is looked for.
fn drawn_at(all: &[Shape], wanted: impl Fn(&Shape) -> bool) -> usize {
    all.iter().position(wanted).expect("the shape is drawn")
}

fn path_of(shape: &Shape, width: f32, colour: Color32) -> bool {
    matches!(shape, Shape::Path(path) if path.stroke.width == width
        && matches!(path.stroke.color, ColorMode::Solid(one) if one == colour))
}

fn mesh_in(shape: &Shape, colour: Color32) -> bool {
    matches!(shape, Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| v.color == colour))
}

fn circle_in(shape: &Shape, colour: Color32) -> bool {
    matches!(shape, Shape::Circle(c) if c.radius == DOT_RADIUS && c.fill == colour)
}

// Areas lie under lines, lines under dots, and all of them under the tracks.
#[test]
fn areas_lines_and_places_are_drawn_in_that_order_under_the_tracks() {
    let body = [place(0.0, RED), line(0.2, GREEN), area(BLUE)].concat();
    let mut app = kml_app("draw-order", &[("a.kml", body)]);
    let folder = folder("draw-order");
    let pos = folder.join("track.pos");
    let text = "%  GPST  latitude(deg) longitude(deg)  height(m)   Q  ns\n\
                2026/01/01 12:00:00.000 47.4002 8.4995 10.0 5 8\n\
                2026/01/01 12:00:01.000 47.4002 8.5005 10.0 5 8\n";
    std::fs::write(&pos, text).expect("write the file");
    app.open(vec![pos]);
    settle(&mut app.files, &app.ctx);
    app.view = View::Map;
    let all = shapes(&mut app);
    let area = drawn_at(&all, |shape| mesh_in(shape, BLUE.1));
    let line = drawn_at(&all, |shape| path_of(shape, 5.0, GREEN.1));
    let dot = drawn_at(&all, |shape| circle_in(shape, RED.1));
    // The edge under the line of a track is 4.5 wide.
    let track = drawn_at(
        &all,
        |shape| matches!(shape, Shape::Path(path) if path.stroke.width == 4.5),
    );
    assert!(area < line && line < dot && dot < track);
    // The place lies in the middle between the two ends of the line.
    let (Shape::Circle(circle), Shape::Path(path)) = (&all[dot], &all[line]) else {
        panic!("not a dot and a line");
    };
    let (first, last) = (path.points[0], path.points[path.points.len() - 1]);
    assert!((circle.center.x - (first.x + last.x) / 2.0).abs() < 1.0);
    assert!(
        circle.center.y > first.y,
        "the line runs north of the place"
    );
}

#[test]
fn the_first_file_of_the_list_lies_on_top() {
    let body = |colour| [place(0.0, colour), line(0.2, colour)].concat();
    let files = [("a.kml", body(RED)), ("b.kml", body(GREEN))];
    let mut app = kml_app("order", &files);
    let check = |app: &mut App, top: (&str, Color32), under: (&str, Color32)| {
        let all = shapes(app);
        let line = |colour| drawn_at(&all, |shape| path_of(shape, 5.0, colour));
        assert!(line(top.1) > line(under.1));
        // Of two places on one spot the upper one is drawn over the other.
        let colours: Vec<Color32> = dots(app).iter().map(|dot| dot.0).collect();
        assert_eq!(colours, [under.1, top.1]);
    };
    check(&mut app, RED, GREEN);
    let menu = spoken(&mut app, "Menu of b.kml");
    click(&mut app, menu);
    let up = place_of(&mut app, "Move up");
    click(&mut app, up);
    check(&mut app, GREEN, RED);
}

#[test]
fn the_shapes_are_made_again_only_when_something_changes() {
    let files = [("a.kml", place(0.0, RED) + &line(0.2, GREEN))];
    let mut app = kml_app("made-again", &files);
    let made = |app: &mut App| {
        for _ in 0..10 {
            shapes(app);
        }
        app.map.kml_made
    };
    assert_eq!(made(&mut app), 1);
    let tick = spoken(&mut app, "Show route of a.kml");
    click(&mut app, tick);
    assert_eq!(made(&mut app), 2);
    app.ctx.set_theme(egui::Theme::Light);
    let light = made(&mut app);
    app.ctx.set_theme(egui::Theme::Dark);
    assert_eq!(made(&mut app), light + 1);
    add(&mut app, "made-again", &[("b.kml", place(0.3, BLUE))]);
    let two = made(&mut app);
    assert_eq!(two, light + 2);
    // The other file takes the place of one with the same boxes, in one frame.
    let number = app.files.rows().nth(1).expect("the second file").number();
    app.files.stop(number);
    add(&mut app, "made-again", &[("c.kml", place(-0.3, GREEN))]);
    assert_eq!(made(&mut app), two + 1);
    let colours: Vec<Color32> = dots(&mut app).iter().map(|dot| dot.0).collect();
    assert_eq!(colours, [GREEN.1, RED.1]);
}

#[test]
fn a_box_takes_its_shapes_from_the_map_and_gives_them_back() {
    let body = [place(0.0, RED), place(0.3, RED), line(0.2, GREEN)].concat();
    let mut app = kml_app("boxes", &[("a.kml", body)]);
    let drawn = |app: &mut App| {
        let lines = shapes(app)
            .iter()
            .filter(|shape| path_of(shape, 5.0, GREEN.1))
            .count();
        (dots(app).len(), lines)
    };
    assert_eq!(drawn(&mut app), (2, 1));
    for (label, off) in [
        ("Show places of a.kml", (0, 1)),
        ("Show route of a.kml", (2, 0)),
        ("Show a.kml", (0, 0)),
    ] {
        let tick = spoken(&mut app, label);
        click(&mut app, tick);
        assert_eq!(drawn(&mut app), off, "{label}");
        click(&mut app, tick);
        assert_eq!(drawn(&mut app), (2, 1), "{label}");
    }
}

#[test]
fn boxes_stay_when_another_file_goes_and_a_new_file_starts_fresh() {
    let files = [("a.kml", place(0.0, RED)), ("b.kml", place(0.3, GREEN))];
    let mut app = kml_app("boxes-stay", &files);
    let tick = spoken(&mut app, "Show place of b.kml");
    click(&mut app, tick);
    let first = app.files.rows().next().expect("a row").number();
    app.files.stop(first);
    assert!(dots(&mut app).is_empty());
    let second = app.files.rows().next().expect("a row").number();
    app.files.stop(second);
    shapes(&mut app);
    add(&mut app, "boxes-stay", &files[1..]);
    assert_eq!(dots(&mut app).len(), 1);
}

#[test]
fn folders_past_thirty_are_on_the_map_and_go_with_their_one_box() {
    // 33 folders; the file hides the 32nd.
    let body: String = (1..=33)
        .map(|i| {
            let hidden = match i {
                32 => "<visibility>0</visibility>",
                _ => "",
            };
            let colour = match i {
                31.. => GREEN,
                _ => RED,
            };
            let east = f64::from(i) / 10.0 - 1.7;
            format!("<Folder>{hidden}{}</Folder>", place(east, colour))
        })
        .collect();
    let mut app = kml_app("more-folders", &[("a.kml", body)]);
    let green = |app: &mut App| {
        let dots = dots(app);
        let count = |colour| dots.iter().filter(|dot| dot.0 == colour).count();
        (count(RED.1), count(GREEN.1))
    };
    assert_eq!(green(&mut app), (30, 2));
    // The rows do not fit a window of the usual height.
    let tick = spoken_tall(&mut app, "Show 3 more folders, 1 off of a.kml");
    for on in [0, 3] {
        click_tall(&mut app, tick);
        assert_eq!(green(&mut app), (30, on));
    }
}

/// A window that holds all rows of a long list.
const TALL: egui::Vec2 = egui::vec2(SCREEN.x, 2_000.0);

pub(super) fn tall_frame(app: &mut App, events: Vec<egui::Event>) -> egui::FullOutput {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, TALL)),
        events,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    output
}

/// The centre of the widget that says `label` in the tall window.
pub(super) fn spoken_tall(app: &mut App, label: &str) -> Pos2 {
    app.ctx.enable_accesskit();
    tall_frame(app, Vec::new());
    let output = tall_frame(app, Vec::new());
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

pub(super) fn click_tall(app: &mut App, at: Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    tall_frame(app, vec![egui::Event::PointerMoved(at)]);
    tall_frame(app, vec![button(true)]);
    tall_frame(app, vec![button(false)]);
}

/// The text of one frame of the window.
pub(super) fn window_text(app: &mut App) -> String {
    let ctx = app.ctx.clone();
    frame(&ctx, Vec::new(), |ui| app.draw(ui)).text
}

/// The latitude and longitude of the middle of the view (degrees).
pub(super) fn middle(app: &App) -> (f64, f64) {
    let camera = app.map.camera.expect("a camera");
    (camera.lat.to_degrees(), camera.lon.to_degrees())
}

pub(super) fn near((lat, lon): (f64, f64), (other_lat, other_lon): (f64, f64)) -> bool {
    (lat - other_lat).abs() < 0.001 && (lon - other_lon).abs() < 0.001
}

pub(super) fn move_away(app: &mut App) {
    app.map.camera = map_window(10.0, 20.0, 50_000.0).map.camera;
}

#[test]
fn a_row_goes_to_its_shapes_and_not_when_it_is_off() {
    let body = [place(0.0, RED), line(20.0, GREEN)].concat();
    let mut app = kml_app("go", &[("a.kml", body)]);
    for (row, at) in [("place", LAT), ("route", LAT + 0.02)] {
        move_away(&mut app);
        double_click(&mut app, row);
        assert!(near(middle(&app), (at, LON)), "{row}: {:?}", middle(&app));
    }
    let tick = spoken(&mut app, "Show route of a.kml");
    click(&mut app, tick);
    move_away(&mut app);
    double_click(&mut app, "route");
    assert!(near(middle(&app), (10.0, 20.0)));
    // The menu of the file goes to what is on, from another view as well.
    let menu = spoken(&mut app, "Menu of a.kml");
    click(&mut app, menu);
    let go_to = place_of(&mut app, "Go to");
    click(&mut app, go_to);
    assert!(near(middle(&app), (LAT, LON)));
    app.view = View::Plots;
    move_away(&mut app);
    double_click(&mut app, "a.kml");
    assert!(app.view == View::Map && near(middle(&app), (LAT, LON)));
    let tick = spoken(&mut app, "Show a.kml");
    click(&mut app, tick);
    move_away(&mut app);
    double_click(&mut app, "a.kml");
    assert!(near(middle(&app), (10.0, 20.0)));
}

// A box of a kind that the file does not hold stays on; it gives nothing to go to.
#[test]
fn a_file_with_no_shape_left_on_has_nothing_to_go_to() {
    let body = [place(0.0, RED), place(0.3, BLUE)].concat();
    let mut app = kml_app("places-off", &[("a.kml", body)]);
    let tick = spoken(&mut app, "Show places of a.kml");
    click(&mut app, tick);
    app.view = View::Plots;
    double_click(&mut app, "a.kml");
    assert!(app.view == View::Plots);
}

pub(super) fn double_click(app: &mut App, text: &str) {
    // A click soon after another one would count with it.
    for _ in 0..30 {
        shapes(app);
    }
    let at = place_of(app, text);
    click(app, at);
    click(app, at);
    shapes(app);
}

#[test]
fn the_first_view_show_all_and_back_count_kml_files() {
    let mut app = kml_app("show-all", &[("a.kml", place(0.0, RED))]);
    app.map.camera = None;
    shapes(&mut app);
    assert!(near(middle(&app), (LAT, LON)));
    move_away(&mut app);
    let show_all = spoken(&mut app, "Show all");
    click(&mut app, show_all);
    assert!(near(middle(&app), (LAT, LON)));
    let back = spoken(&mut app, "Back");
    click(&mut app, back);
    assert!(near(middle(&app), (10.0, 20.0)));
}

/// The rings of the map: a circle of radius 9 with no filling.
pub(super) fn rings(app: &mut App) -> usize {
    let ringed = |shape: &&Shape| matches!(shape, Shape::Circle(c) if c.radius == 9.0 && c.fill == Color32::TRANSPARENT);
    shapes(app).iter().filter(ringed).count()
}

#[test]
fn a_file_that_is_small_on_the_screen_has_a_ring_with_its_name() {
    let files = [("plan.kml", place(0.0, RED) + &line(0.2, GREEN))];
    let mut app = kml_app("ring", &files);
    assert_eq!(rings(&mut app), 0);
    let near_names = window_text(&mut app).matches("plan.kml").count();
    app.map.camera = map_window(LAT, LON, 500_000.0).map.camera;
    assert_eq!(rings(&mut app), 1);
    let far_names = window_text(&mut app).matches("plan.kml").count();
    assert_eq!(far_names, near_names + 1);
}

#[test]
fn a_view_with_too_many_lines_says_that_some_are_missing() {
    let lines: String = (0..12_000)
        .map(|i| {
            let east = LON - 0.004 + f64::from(i % 120) * 0.000_07;
            let north = LAT - 0.002 + f64::from(i / 120) * 0.000_04;
            let end = east + 0.000_05;
            format!(
                "<Placemark><LineString><coordinates>{east},{north} {end},{north}\
                 </coordinates></LineString></Placemark>"
            )
        })
        .collect();
    let said = "Zoom in to see all lines and areas.";
    let mut app = kml_app("many-lines", &[("a.kml", lines)]);
    // The first frame moves to the file; the view is then set again.
    shapes(&mut app);
    app.map.camera = map_window(LAT, LON, 1_000.0).map.camera;
    assert!(window_text(&mut app).contains(said));
    // With one box off nothing is left out.
    let tick = spoken(&mut app, "Show routes of a.kml");
    click(&mut app, tick);
    assert!(!window_text(&mut app).contains(said));
}

/// A place with a name, `east` thousandths of a degree from the middle.
fn named(name: &str, east: f64) -> String {
    let lon = LON + east / 1000.0;
    format!(
        "<Placemark><name>{name}</name><Point><coordinates>{lon},{LAT}</coordinates>\
         </Point></Placemark>"
    )
}

/// The box of each drawn text that is `wanted`.
fn texts(app: &mut App, wanted: &str) -> Vec<egui::Rect> {
    let found = shapes(app).into_iter().filter_map(|shape| match shape {
        Shape::Text(text) if text.galley.text() == wanted => Some(text.visual_bounding_rect()),
        _ => None,
    });
    found.collect()
}

/// A second place far enough from the first, so that the file has no ring.
fn other() -> String {
    named("", 3.0)
}

#[test]
fn a_name_stands_right_of_its_dot_or_left_of_it_or_not_at_all() {
    let mut app = kml_app("name-side", &[("a.kml", named("Spring", 0.0) + &other())]);
    // The first frame moves to the file; the view is then set again.
    shapes(&mut app);
    app.map.camera = map_window(LAT, LON, 1_000.0).map.camera;
    let at = dots(&mut app)[0].1;
    let right = texts(&mut app, "Spring")[0];
    assert!(right.left() > at.x && (right.center().y - at.y).abs() < 2.0);
    // At the right edge of the view it stands left of the dot.
    app.map.camera = map_window(LAT, LON - 0.0065, 1_000.0).map.camera;
    let at = dots(&mut app)[0].1;
    let left = texts(&mut app, "Spring")[0];
    assert!(
        left.right() < at.x && (left.center().y - at.y).abs() < 2.0,
        "{at} {left}"
    );
}

#[test]
fn a_name_with_no_room_beside_its_dot_is_left_out() {
    // Dots left and right of the first one, nearer than its name is wide.
    let body = [
        named("A very long name of a place", 0.0),
        named("West", -0.3),
        named("East", 0.3),
    ]
    .concat();
    let mut app = kml_app("name-no-room", &[("a.kml", body)]);
    shapes(&mut app);
    app.map.camera = map_window(LAT, LON, 1_000.0).map.camera;
    assert_eq!(dots(&mut app).len(), 3);
    assert!(texts(&mut app, "A very long name of a place").is_empty());
}

#[test]
fn of_two_names_on_one_spot_that_of_the_upper_file_is_shown() {
    let files = [
        ("a.kml", named("First", 0.0) + &other()),
        ("b.kml", named("Second", 0.0) + &other()),
    ];
    let mut app = kml_app("names", &files);
    shapes(&mut app);
    app.map.camera = map_window(LAT, LON, 1_000.0).map.camera;
    let shown = |app: &mut App| (texts(app, "First").len(), texts(app, "Second").len());
    assert_eq!(shown(&mut app), (1, 0));
    let menu = spoken(&mut app, "Menu of b.kml");
    click(&mut app, menu);
    let up = place_of(&mut app, "Move up");
    click(&mut app, up);
    assert_eq!(shown(&mut app), (0, 1));
}

#[test]
fn a_file_with_a_ring_has_no_names_of_places() {
    let body = named("Spring", 0.0) + &named("Well", 0.2);
    let mut app = kml_app("ring-no-names", &[("a.kml", body)]);
    shapes(&mut app);
    app.map.camera = map_window(LAT, LON, 500_000.0).map.camera;
    assert_eq!(rings(&mut app), 1);
    assert!(texts(&mut app, "Spring").is_empty() && texts(&mut app, "Well").is_empty());
    app.map.camera = map_window(LAT, LON, 1_000.0).map.camera;
    assert_eq!(rings(&mut app), 0);
    assert_eq!(texts(&mut app, "Spring").len(), 1);
}

#[test]
fn a_file_of_one_place_has_no_ring_and_its_dot_carries_a_name() {
    for (case, body, name) in [
        ("one", named("Spring", 0.0), "Spring"),
        ("bare", place(0.0, RED), "a.kml"),
    ] {
        let mut app = kml_app(case, &[("a.kml", body)]);
        shapes(&mut app);
        for width in [500_000.0, 1_000.0] {
            app.map.camera = map_window(LAT, LON, width).map.camera;
            assert_eq!(rings(&mut app), 0, "{case} {width}");
            assert_eq!(dots(&mut app).len(), 1);
            let drawn = texts(&mut app, name);
            // The row of the file has its name too.
            assert_eq!(drawn.len(), 1 + usize::from(name == "a.kml"), "{case}");
        }
    }
}

#[test]
fn a_file_with_one_of_its_places_ticked_counts_as_one_place() {
    let body = format!(
        "<Folder><name>A</name>{}</Folder><Folder><name>B</name>{}</Folder>",
        named("Spring", 0.0),
        named("Well", 0.2)
    );
    let mut app = kml_app("one-ticked", &[("a.kml", body)]);
    shapes(&mut app);
    app.map.camera = map_window(LAT, LON, 500_000.0).map.camera;
    assert_eq!(rings(&mut app), 1);
    let tick = spoken(&mut app, "Show B of a.kml");
    click(&mut app, tick);
    assert_eq!(rings(&mut app), 0);
    assert_eq!(texts(&mut app, "Spring").len(), 1);
}

#[test]
fn of_two_files_of_one_place_each_the_name_of_the_upper_one_is_shown() {
    let files = [
        ("a.kml", named("First", 0.0)),
        ("b.kml", named("Second", 0.0)),
    ];
    let mut app = kml_app("two-ones", &files);
    shapes(&mut app);
    app.map.camera = map_window(LAT, LON, 1_000.0).map.camera;
    assert_eq!(rings(&mut app), 0);
    let shown = |app: &mut App| (texts(app, "First").len(), texts(app, "Second").len());
    assert_eq!(shown(&mut app), (1, 0));
    let menu = spoken(&mut app, "Menu of b.kml");
    click(&mut app, menu);
    let up = place_of(&mut app, "Move up");
    click(&mut app, up);
    assert_eq!(shown(&mut app), (0, 1));
}

#[test]
fn a_city_name_gives_way_to_the_name_of_a_place() {
    // The built-in map names this city at these degrees.
    let (lat, lon, city) = (47.38, 8.55, "Z\u{fc}rich");
    let place = format!(
        "<Placemark><name>A long name over the city</name><Point>\
         <coordinates>{lon},{lat}</coordinates></Point></Placemark>"
    );
    let other = "<Placemark><name>Far</name><Point><coordinates>9.4,47.4</coordinates>\
                 </Point></Placemark>";
    let mut app = kml_app("city", &[("a.kml", format!("{place}{other}"))]);
    shapes(&mut app);
    app.map.camera = map_window(lat, lon, 200_000.0).map.camera;
    assert!(texts(&mut app, city).is_empty());
    let tick = spoken(&mut app, "Show a.kml");
    click(&mut app, tick);
    assert_eq!(texts(&mut app, city).len(), 1);
}

#[test]
fn a_place_keeps_the_colour_of_a_dark_map_over_satellite_pictures() {
    let body = "<Placemark><Point><coordinates>8.5,47.4</coordinates></Point></Placemark>";
    let mut app = kml_app("own-colour", &[("a.kml", body.to_owned())]);
    app.ground.base = Base::Satellite;
    app.ctx.set_theme(egui::Theme::Light);
    let dark = crate::map::shapes::Colours::of(true).own;
    assert_eq!(dots(&mut app)[0].0, dark);
    app.ground.base = Base::World;
    assert_eq!(
        dots(&mut app)[0].0,
        crate::map::shapes::Colours::of(false).own
    );
}

#[test]
fn a_kml_name_shows_the_map_and_other_files_the_plots() {
    let folder = folder("first-view");
    let kml = folder.join("a.KML");
    let kmz = folder.join("a.kmz");
    let text = format!("<kml><Document>{}</Document></kml>", place(0.0, RED));
    std::fs::write(&kml, &text).expect("write the file");
    std::fs::write(&kmz, &text).expect("write the file");
    let pos = crate::open::tests::stored("rtk_gps_age");
    for (from, paths, shown) in [
        (View::Start, vec![kml.clone()], View::Map),
        (View::Start, vec![pos.clone()], View::Plots),
        (View::Start, vec![pos.clone(), kmz], View::Map),
        (View::Plots, vec![kml.clone()], View::Map),
        (View::Signals, vec![kml.clone()], View::Map),
        (View::Map, vec![pos.clone()], View::Map),
    ] {
        let mut app = App::offline();
        app.view = from;
        app.open(paths);
        assert!(app.view == shown);
    }
}

#[test]
fn a_kml_file_alone_has_no_plots_and_counts_in_the_status_bar() {
    let mut app = kml_app("plots", &[("a.kml", place(0.0, RED) + &line(0.2, GREEN))]);
    assert!(window_text(&mut app).contains("1 file, 3 points"));
    app.view = View::Plots;
    let text = window_text(&mut app);
    assert!(text.contains("A KML file has no plots; view Map shows it."));
    assert!(text.contains("Open files..."));
}

#[test]
fn the_start_view_names_the_kml_files() {
    let mut app = App::offline();
    let text = window_text(&mut app);
    assert!(text.contains(".kml .kmz") && text.contains("Places, routes and areas: map"));
}

/// Gives the receiver a track of one point in the middle of the view.
pub(super) fn with_receiver(app: &mut App) {
    let place = Geodetic::from_raw([LAT.to_radians(), LON.to_radians(), 0.0]);
    let place = geodetic_to_ecef(&place).into_array();
    let point = TrackPoint::new(None, place, SolutionKind::Single);
    let now = app.set_now.expect("a fixed clock");
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::RAW, point, now);
}

#[test]
fn a_receiver_and_a_kml_file_share_a_ring_and_the_name_of_the_receiver_stays() {
    let body = named("Spring", 0.0) + &named("Well", 3.0);
    let mut app = kml_app("ring-receiver", &[("plan.kml", body)]);
    with_receiver(&mut app);
    shapes(&mut app);
    app.map.camera = map_window(LAT, LON, 500_000.0).map.camera;
    assert_eq!(rings(&mut app), 1);
    let ring = shapes(&mut app).into_iter().any(|shape| {
        matches!(shape, Shape::Text(t) if t.galley.text().contains("Receiver 1")
            && t.galley.text().contains("plan.kml"))
    });
    assert!(ring);
    // Close by, the name of the place gives way to that of the receiver.
    app.map.camera = map_window(LAT, LON, 1_000.0).map.camera;
    let receiver = shapes(&mut app).into_iter().find_map(|shape| match shape {
        Shape::Text(t) if t.galley.text().starts_with("Receiver 1,") => {
            Some(t.visual_bounding_rect())
        }
        _ => None,
    });
    let receiver = receiver.expect("the name of the receiver");
    for place in texts(&mut app, "Spring") {
        assert!(!place.intersects(receiver), "{place} {receiver}");
    }
}
