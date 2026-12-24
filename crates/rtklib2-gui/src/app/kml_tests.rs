//! Tests of KML files in the window: their shapes on the map and the boxes of their
//! rows. The files are made up.

use std::path::PathBuf;

use eframe::egui::epaint::{ColorMode, Shape};
use eframe::egui::{Color32, Pos2};

use super::draw_tests::{SCREEN, click, map_window, place_of, spoken};
use super::*;
use crate::map::ground::Base;
use crate::open::tests::settle;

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

/// A new folder of this run for the files of the test `case`.
pub(super) fn folder(case: &str) -> PathBuf {
    let name = format!("rtklib2-kml-{case}-{}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir_all(&folder).expect("make the folder");
    folder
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
    fn walk(shape: Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.into_iter().for_each(|one| walk(one, out)),
            shape => out.push(shape),
        }
    }
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, SCREEN)),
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
    let mut app = kml_app("m1", &[("a.kml", body)]);
    let pos = folder("m1").join("track.pos");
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
