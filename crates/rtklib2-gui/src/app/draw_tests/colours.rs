//! Tests of the list **Colour** of the view Map: the colours of the marks by solution
//! type and the legend of the types. The made-up tracks lie near latitude 0, longitude 0.

use eframe::egui::{Color32, Pos2, Rect, Shape};

use super::*;
use crate::layers::kind_name;
use crate::panels::{STALE_COLOR, kind_color};

/// The radius of the mark of a point and of the newest point (points).
const MARK_RADIUS: f32 = 3.5;
const NEWEST_RADIUS: f32 = 6.0;

/// The metres of one degree of longitude and of latitude at the equator of WGS 84.
const EAST_DEG_M: f64 = 111_319.49;
const NORTH_DEG_M: f64 = 110_574.0;

const LOW: egui::Vec2 = egui::vec2(800.0, 500.0);

/// The points of a made-up track: metres east and north, and the solution type.
type Points = [(f64, f64, SolutionKind)];

fn push(app: &mut App, origin: TrackOrigin, points: &Points, at: Instant) {
    for &(east, north, kind) in points {
        let place = Geodetic::from_raw([
            (north / NORTH_DEG_M).to_radians(),
            (east / EAST_DEG_M).to_radians(),
            0.0,
        ]);
        let point = TrackPoint::new(None, geodetic_to_ecef(&place).into_array(), kind);
        app.entry_mut().model.tracks.push(origin, point, at);
    }
}

/// The view Map, 1 km wide, over the tracks of a connected receiver with these points
/// and no others.
fn map_of(tracks: &[(TrackOrigin, &Points)]) -> App {
    let mut app = window_with_two_tracks();
    app.view = View::Map;
    app.ctx.set_theme(egui::Theme::Dark);
    for origin in [TrackOrigin::RAW, TrackOrigin::PROCESSED] {
        app.entry_mut().model.tracks.clear(origin);
    }
    for &(origin, points) in tracks {
        push(&mut app, origin, points, test_now());
    }
    app.map.camera = map_window(0.0, 0.0, 1_000.0).map.camera;
    app.map.stay();
    map_frame(&mut app, Vec::new());
    app
}

/// A stretch of five fixed and five float points, 20 m apart, the newest one float.
fn fix_then_float() -> Vec<(f64, f64, SolutionKind)> {
    (0..10)
        .map(|i| {
            let kind = if i < 5 {
                SolutionKind::Fix
            } else {
                SolutionKind::Float
            };
            (f64::from(i) * 20.0 - 100.0, 0.0, kind)
        })
        .collect()
}

/// Chooses in the list **Colour**, which says `old`, the choice `new`.
fn choose(app: &mut App, old: &str, new: &str) {
    press(app, old);
    press(app, new);
}

fn by_type(app: &mut App) {
    choose(app, "by track", "by solution type");
}

/// The shapes of one frame in a window of `size` points, after some frames that settle
/// the row of the buttons.
fn shapes_at(app: &mut App, size: egui::Vec2) -> Vec<Shape> {
    fn walk(shape: Shape, out: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.into_iter().for_each(|one| walk(one, out)),
            shape => out.push(shape),
        }
    }
    let mut all = Vec::new();
    for _ in 0..3 {
        let ctx = app.ctx.clone();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..egui::RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| app.draw(ui));
        output.textures_delta.clear();
        all.clear();
        for clipped in output.shapes {
            walk(clipped.shape, &mut all);
        }
    }
    all
}

/// The colours of the round marks of this radius in the map.
fn circles(app: &mut App, radius: f32) -> Vec<Color32> {
    let shapes = shapes_at(app, SCREEN);
    let map = app.map.rect().expect("drawn");
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Circle(c) if c.radius == radius && map.contains(c.center) => Some(c.fill),
            _ => None,
        })
        .collect()
}

/// The colours of the filled shapes with corners in the map: the marks of the second
/// position of a receiver among them.
fn corners(app: &mut App) -> Vec<Color32> {
    let shapes = shapes_at(app, SCREEN);
    let map = app.map.rect().expect("drawn");
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(p) if p.closed && map.contains(p.points[0]) => Some(p.fill),
            _ => None,
        })
        .collect()
}

/// The words of the legend, from the top.
fn legend_words(app: &mut App) -> Vec<String> {
    let shapes = shapes_at(app, SCREEN);
    let Some(legend) = app.map.legend else {
        return Vec::new();
    };
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Text(t) if legend.contains(t.pos) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

/// The colours of the circles left of the map: the marks of the list.
fn list_symbols(app: &mut App) -> Vec<Color32> {
    let shapes = shapes_at(app, SCREEN);
    let left = app.map.rect().expect("drawn").left();
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Circle(c) if c.center.x < left => Some(c.fill),
            _ => None,
        })
        .collect()
}

#[test]
fn by_type_every_mark_has_the_colour_of_its_type_and_by_track_that_of_its_track() {
    let points = fix_then_float();
    let mut app = map_of(&[(TrackOrigin::RAW, &points)]);
    let track = circles(&mut app, NEWEST_RADIUS)[0];
    let marks = circles(&mut app, MARK_RADIUS);
    let symbols = list_symbols(&mut app);
    assert_eq!(marks.iter().filter(|&&c| c == track).count(), 10);
    assert_eq!(app.map.legend, None);

    by_type(&mut app);
    let [fix, float] = [SolutionKind::Fix, SolutionKind::Float].map(|k| kind_color(k, true));
    let marks = circles(&mut app, MARK_RADIUS);
    let of = |colour| marks.iter().filter(|&&c| c == colour).count();
    assert_eq!((of(fix), of(float), of(track)), (5, 5, 0), "{marks:?}");
    // The worse type is drawn over the better one.
    let last = |colour| marks.iter().rposition(|&c| c == colour);
    assert!(last(float) > last(fix), "{marks:?}");
    assert_eq!(circles(&mut app, NEWEST_RADIUS), [float]);
    assert_eq!(list_symbols(&mut app), symbols);
    // The line between the marks is thin and grey.
    let lines: Vec<_> = shapes_at(&mut app, SCREEN)
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Path(p) if !p.closed && p.stroke.width == 1.0 => Some(p.stroke.color),
            _ => None,
        })
        .collect();
    let grey = eframe::egui::epaint::ColorMode::Solid(Color32::from_gray(200));
    assert!(lines.contains(&grey), "{lines:?}");

    choose(&mut app, "by solution type", "by track");
    let marks = circles(&mut app, MARK_RADIUS);
    assert_eq!(marks.iter().filter(|&&c| c == track).count(), 10);
    assert_eq!(app.map.legend, None);
}

#[test]
fn very_many_marks_are_squares_in_the_colours_of_their_types() {
    // 4 m apart, more than one mark for each of 1,500 points.
    let points: Vec<_> = (0..2_000)
        .map(|i| {
            let kind = if i % 100 == 0 {
                SolutionKind::Single
            } else {
                SolutionKind::Fix
            };
            (
                f64::from(i % 100) * 4.0 - 200.0,
                f64::from(i / 100) * 4.0 - 40.0,
                kind,
            )
        })
        .collect();
    let mut app = map_of(&[(TrackOrigin::RAW, &points)]);
    by_type(&mut app);
    let meshes: Vec<Color32> = shapes_at(&mut app, SCREEN)
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) => mesh.vertices.first().map(|v| v.color),
            _ => None,
        })
        .collect();
    let [fix, single] = [SolutionKind::Fix, SolutionKind::Single].map(|k| kind_color(k, true));
    let place = |colour| meshes.iter().position(|&c| c == colour).expect("a mesh");
    assert!(place(fix) < place(single), "{meshes:?}");
}

#[test]
fn two_tracks_of_one_type_differ_by_their_shapes_and_a_hidden_type_leaves_the_legend() {
    let fixed = [(-100.0, 50.0, SolutionKind::Fix); 1];
    let single = [(100.0, -50.0, SolutionKind::Single); 1];
    let mut app = map_of(&[
        (TrackOrigin::RAW, &fixed),
        (TrackOrigin::PROCESSED, &single),
    ]);
    by_type(&mut app);
    assert_eq!(legend_words(&mut app), ["fix", "single"]);
    let at = spoken(&mut app, "Show Processed");
    click(&mut app, at);
    assert_eq!(legend_words(&mut app), ["fix"]);

    let other = [(100.0, -50.0, SolutionKind::Fix); 1];
    let mut app = map_of(&[(TrackOrigin::RAW, &fixed), (TrackOrigin::PROCESSED, &other)]);
    by_type(&mut app);
    let fix = kind_color(SolutionKind::Fix, true);
    assert!(circles(&mut app, NEWEST_RADIUS).contains(&fix));
    assert!(corners(&mut app).contains(&fix), "the second shape");
}

#[test]
fn the_newest_mark_of_a_receiver_that_is_not_live_stays_grey() {
    let points = fix_then_float();
    let mut app = map_of(&[(TrackOrigin::RAW, &points)]);
    by_type(&mut app);
    app.entry_mut()
        .model
        .apply(Event::Disconnected("Disconnected: gone".to_owned()));
    assert_eq!(circles(&mut app, NEWEST_RADIUS), [STALE_COLOR]);
}

#[test]
fn the_colours_follow_the_look_of_the_ground_and_not_only_the_theme() {
    let points = fix_then_float();
    for (theme, base, dark) in [
        (egui::Theme::Light, Base::Satellite, true),
        (egui::Theme::Light, Base::World, false),
        (egui::Theme::Dark, Base::World, true),
    ] {
        let mut app = map_of(&[(TrackOrigin::RAW, &points)]);
        app.ctx.set_theme(theme);
        app.ground.base = base;
        by_type(&mut app);
        let fix = kind_color(SolutionKind::Fix, dark);
        assert!(
            circles(&mut app, MARK_RADIUS).contains(&fix),
            "{theme:?} {base:?}"
        );
        let shapes = shapes_at(&mut app, SCREEN);
        let legend = app.map.legend.expect("a legend");
        let fills = |colour| {
            shapes.iter().any(|shape| {
                matches!(shape, Shape::Rect(r) if r.fill == colour && legend.contains_rect(r.rect))
            })
        };
        assert!(fills(fix), "the sample: {theme:?} {base:?}");
        // The words have a contrast of at least 4.5 to 1 on the plate.
        let visuals = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        assert!(fills(visuals.panel_fill));
        let (ink, plate) = (visuals.text_color(), visuals.panel_fill);
        assert!(contrast(ink, plate) >= 4.5, "{}", contrast(ink, plate));
    }
}

/// The contrast of two opaque colours (WCAG 2.1, definition of contrast ratio).
fn contrast(a: Color32, b: Color32) -> f64 {
    let luminance = |c: Color32| {
        let linear = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    };
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

/// Writes a made-up solution file with a line at each of `points`, with the quality
/// numbers of the format: 1 fix, 2 float, 4 corrected, 5 single, 6 corrected.
fn solution_file(path: &std::path::Path, north: f64) {
    let mut text = "%  GPST  latitude(deg) longitude(deg)  height(m)   Q  ns\n".to_owned();
    for (i, q) in [1, 1, 2, 4, 5].iter().enumerate() {
        let lat = north / NORTH_DEG_M;
        let lon = (i as f64 * 60.0 - 120.0) / EAST_DEG_M;
        text += &format!("2026/01/01 12:00:0{i}.000 {lat:.9} {lon:.9} 0.0 {q} 8\n");
    }
    std::fs::write(path, text).expect("write the file");
}

#[test]
fn a_low_window_with_eight_layers_keeps_the_legend_apart_and_the_row_whole() {
    let fixed = fix_then_float();
    let other = [(0.0, 30.0, SolutionKind::Other); 1];
    let mut app = map_of(&[(TrackOrigin::RAW, &fixed), (TrackOrigin::PROCESSED, &other)]);
    let folder = crate::app::kml_tests::folder("colours");
    let paths = (0..6).map(|i| {
        let path = folder.join(&format!("file{i}.pos"));
        solution_file(&path, f64::from(i) * 30.0 - 90.0);
        path
    });
    app.open(paths.collect());
    crate::open::tests::settle(&mut app.files, &app.ctx);
    app.view = View::Map;
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        app.ctx.set_theme(theme);
        for size in [SCREEN, LOW] {
            app.map.colour = Default::default();
            let _ = shapes_at(&mut app, size);
            choose_at(&mut app, size);
            let shapes = shapes_at(&mut app, size);
            let legend = app.map.legend.expect("a legend");
            let map = app.map.rect().expect("drawn");
            assert!(map.contains_rect(legend), "{size:?}: {legend:?} {map:?}");
            let texts: Vec<(String, Rect)> = shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Text(t) => Some((
                        t.galley.text().to_owned(),
                        t.galley.rect.translate(t.pos.to_vec2()),
                    )),
                    _ => None,
                })
                .filter(|(text, _)| !text.is_empty())
                .collect();
            let words: Vec<&str> = SolutionKind::ALL.map(kind_name).to_vec();
            let inside = |rect: &Rect| legend.contains_rect(*rect);
            let named: Vec<&str> = texts
                .iter()
                .filter(|(_, rect)| inside(rect))
                .map(|(text, _)| text.as_str())
                .collect();
            assert_eq!(named, words, "{size:?}");
            // The scale bar and the names on the map are clear of the legend.
            for (text, rect) in texts.iter().filter(|(_, rect)| !inside(rect)) {
                assert!(
                    !legend.intersects(*rect),
                    "{size:?}: {text} {rect:?} {legend:?}"
                );
            }
            // The row of buttons is whole and above the map.
            for wanted in [
                "Go to receiver",
                "Show all",
                "+",
                "-",
                "Colour",
                "by solution type",
            ] {
                let (_, rect) = texts
                    .iter()
                    .find(|(text, _)| text == wanted)
                    .unwrap_or_else(|| panic!("{size:?}: no {wanted}"));
                assert!(
                    rect.right() <= size.x && rect.bottom() <= map.top(),
                    "{wanted} {rect:?}"
                );
            }
        }
    }
}

/// [`by_type`] in a window of `size` points.
fn choose_at(app: &mut App, size: egui::Vec2) {
    for label in ["by track", "by solution type"] {
        let shapes = shapes_at(app, size);
        let at = shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(t) if t.galley.text() == label => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {label}"));
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
        ] {
            let ctx = app.ctx.clone();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                events,
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| app.draw(ui));
            output.textures_delta.clear();
        }
    }
}
