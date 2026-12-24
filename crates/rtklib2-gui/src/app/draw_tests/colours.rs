//! Tests of the list **Colour** of the view Map: the colours of the marks by solution type
//! and the legend of the types. The made-up tracks lie near latitude 0, longitude 0.

use eframe::egui::{Color32, Pos2, Rect, Shape};

use super::*;
use crate::panels::{STALE_COLOR, kind_color};

/// The radius of the mark of the newest point (points).
const NEWEST_RADIUS: f32 = 6.0;

/// The metres of one degree of longitude and of latitude at the equator of WGS 84.
const EAST_DEG_M: f64 = 111_319.49;
const NORTH_DEG_M: f64 = 110_574.0;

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
fn the_newest_mark_of_a_receiver_that_is_not_live_stays_grey() {
    let points = fix_then_float();
    let mut app = map_of(&[(TrackOrigin::RAW, &points)]);
    by_type(&mut app);
    app.entry_mut()
        .model
        .apply(Event::Disconnected("Disconnected: gone".to_owned()));
    assert_eq!(circles(&mut app, NEWEST_RADIUS), [STALE_COLOR]);
}
