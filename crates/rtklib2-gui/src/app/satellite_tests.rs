//! Draw tests of the satellites on the view Map. The satellites, their angles and their
//! places come from stored public data and from the stored output of RTKLIB-EX; the
//! signal strengths and the use are made up.
//!
//! Each assert message starts with the id of its check; search the id in this file to
//! find the check.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Pos2, Rect, Shape, pos2, vec2};
use rtklib2_core::coord::{EcefPosition, Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::sat::System;
use rtklib2_core::time::Time;
use rtklib2_formats::ubx::nav::{UtcDate, UtcTime};
use rtklib2_formats::ubx::nav_sat::{NavSat, NavSig};
use rtklib2_formats::ubx::{Frame, Message};

mod past;

use super::draw_tests::collect_text;
use super::*;
use crate::live_spp::RecordsCopy;
use crate::live_spp::tests::{pvt, update};
use crate::map::ground::Base;
use crate::map::orbits;
use crate::map::projection::{Camera, Projection, on_ground};
use crate::map::world;
use crate::message::Decoded;
use crate::panels::satellites::Choice;
use crate::panels::{STALE_COLOR, satellite_label, system_color, system_of};
use crate::satellites::tests::{
    at_clock, c_angles, day_records, distance, nav_sat as nav_sat_with, receiver, satellite_of,
    traced,
};
use crate::satellites::{Entry, PlaceFrom, SatelliteKey, Satellites, entries, mean_radius};
use crate::session::{SessionHandle, TagIssuer};
use crate::track::{SolutionKind, TrackPoint};

/// Time of week of 00:07:30 of 2026-10-27, a Tuesday (ms).
const ITOW_MS: u32 = 173_250_000;

/// The size of the made-up window of most tests, and of a low and of a high one (points).
const WIDE: egui::Vec2 = vec2(1280.0, 800.0);
const LOW: egui::Vec2 = vec2(800.0, 500.0);
const HIGH: egui::Vec2 = vec2(800.0, 1050.0);

/// A window so high that the left panel shows the whole key without a scroll.
const TALL: egui::Vec2 = vec2(1280.0, 1600.0);

/// The widths of the signal lines from the weakest to the strongest (points).
const WIDTHS: [f32; 4] = [0.7, 1.1, 1.8, 2.8];

/// The satellites of the made-up NAV-SAT: the 33 with angles in the stored output,
/// in the order of their names. The first 20 are used.
fn stored_keys() -> Vec<SatelliteKey> {
    let mut keys: Vec<SatelliteKey> = c_angles().into_keys().collect();
    keys.sort_by_key(|&key| satellite_of(key).to_string());
    assert_eq!(keys.len(), 33, "bench count");
    keys
}

/// The made-up signal strength of the satellite at `place` of the list (dB-Hz).
fn signal(place: usize) -> u8 {
    20 + u8::try_from(place * 7 % 35).expect("small")
}

/// The payload of the NAV-SAT of `keys` for the epoch `itow_ms`, with the angles of
/// RTKLIB-EX.
fn sat_payload(keys: &[SatelliteKey], itow_ms: u32) -> Vec<u8> {
    let angles = c_angles();
    let count = u8::try_from(keys.len()).expect("few");
    let mut payload = itow_ms.to_le_bytes().to_vec();
    payload.extend([1, count, 0, 0]);
    for (place, key) in keys.iter().enumerate() {
        let (azimuth, elevation) = angles[key];
        let elevation = elevation.round() as i8;
        payload.extend([key.gnss_id, key.sv_id, signal(place)]);
        payload.extend(elevation.to_le_bytes());
        payload.extend((azimuth.round() as i16).to_le_bytes());
        payload.extend([0, 0]);
        payload.extend((u32::from(place < 20) << 3).to_le_bytes());
    }
    payload
}

/// A NAV-SAT of the satellites of `keys` with the angles of the stored output as whole
/// degrees.
fn nav_sat(keys: &[SatelliteKey]) -> NavSat {
    NavSat::from_payload(&sat_payload(keys, 0)).expect("made-up message")
}

/// The NAV-PVT of the epoch of the stored data, `after_s` later.
fn time_message(after_s: u32) -> Decoded {
    let mut fix = pvt(ITOW_MS + 1000 * after_s, true, None);
    fix.utc_date = Some(UtcDate {
        year: 2026,
        month: 10,
        day: 27,
    });
    // GPS time is 18 s ahead of UTC.
    let second = 7 * 60 + 12 + after_s;
    fix.utc_time = Some(UtcTime {
        hour: u8::try_from(second / 3600).expect("hour"),
        minute: u8::try_from(second / 60 % 60).expect("minute"),
        second: u8::try_from(second % 60).expect("second"),
        fraction_s: 0.0,
    });
    Decoded::NavPvt(Box::new(fix))
}

/// The time and the satellites of `keys`, arrived at `at`.
fn feed(app: &mut App, keys: &[SatelliteKey], at: Instant) {
    let model = &mut app.entry_mut().model;
    model.apply(Event::Message(time_message(0), at));
    model.apply(Event::Message(Decoded::NavSat(nav_sat(keys)), at));
}

fn feed_records(app: &mut App, records: Navigation) {
    let mut computed = update(1, Vec::new(), test_now());
    computed.records = Some(RecordsCopy(Box::new(records)));
    app.entry_mut().model.apply(Event::Spp(computed));
}

/// The position of the receiver of the stored data as the newest point of its track.
fn feed_position(app: &mut App) {
    let id = app.entry().model.tracks.tracks().len();
    assert_eq!(id, 0, "bench: one position");
    let point = TrackPoint::new(None, receiver(), SolutionKind::Single);
    let origin = TrackOrigin::RAW;
    let tracks = &mut app.entry_mut().model.tracks;
    tracks.push(origin, point, test_now());
}

/// A window on the view Map with the stored satellites; `records`: with their orbits.
fn bench(records: bool) -> App {
    let mut app = App::offline();
    app.view = View::Map;
    feed(&mut app, &stored_keys(), test_now());
    feed_position(&mut app);
    if records {
        feed_records(&mut app, day_records());
    }
    app
}

/// One frame of `app` in a window of `size`.
fn one(app: &mut App, size: egui::Vec2, events: Vec<egui::Event>) -> Vec<Shape> {
    let ctx = app.ctx.clone();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    output.textures_delta.clear();
    output.shapes.into_iter().map(|one| one.shape).collect()
}

/// The shapes after two frames without input.
fn drawn(app: &mut App, size: egui::Vec2) -> Vec<Shape> {
    one(app, size, Vec::new());
    one(app, size, Vec::new())
}

/// The texts of a frame in a window of [`TALL`], with the whole key.
fn all_words(app: &mut App) -> String {
    words(&drawn(app, TALL))
}

fn words(shapes: &[Shape]) -> String {
    let mut text = String::new();
    for shape in shapes {
        collect_text(shape, &mut text);
    }
    text
}

fn flat<'a>(shapes: &'a [Shape], out: &mut Vec<&'a Shape>) {
    for shape in shapes {
        match shape {
            Shape::Vec(inner) => flat(inner, out),
            other => out.push(other),
        }
    }
}

/// The texts with their boxes.
fn texts(shapes: &[Shape]) -> Vec<(String, Rect)> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    all.into_iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) => Some((text.galley.text().to_owned(), text.visual_bounding_rect())),
            _ => None,
        })
        .collect()
}

fn click_at(app: &mut App, size: egui::Vec2, at: Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    one(app, size, vec![egui::Event::PointerMoved(at)]);
    one(app, size, vec![button(true)]);
    one(app, size, vec![button(false)]);
    one(app, size, vec![egui::Event::PointerGone]);
}

/// Clicks the button `label` of the row over the map: the text beside the left panel.
fn press(app: &mut App, size: egui::Vec2, label: &str) {
    let shapes = drawn(app, size);
    let map = app.map.rect().expect("a map");
    let found = texts(&shapes);
    let (_, rect) = found
        .iter()
        .find(|(text, rect)| text == label && rect.left() >= map.left())
        .unwrap_or_else(|| panic!("no button {label}"));
    let at = rect.center();
    click_at(app, size, at);
    drawn(app, size);
}

// While the satellites are drawn the tracks have no marks, so there is no colour to
// name.
#[test]
fn the_legend_of_the_solution_types_goes_while_satellites_are_drawn() {
    let mut app = bench(true);
    press(&mut app, WIDE, "by track");
    press(&mut app, WIDE, "by solution type");
    assert!(app.map.legend.is_some(), "a track with a legend");
    press(&mut app, WIDE, "Satellites");
    assert_eq!(app.map.legend, None);
}

// While the satellites are drawn a click is theirs: it keeps no moment of a track.
#[test]
fn a_click_on_a_track_keeps_no_moment_while_satellites_are_drawn() {
    let mut app = App::offline();
    app.view = View::Map;
    feed(&mut app, &stored_keys(), test_now());
    let start = Time::from_gps_week(2399, 1000.0).expect("a time");
    let origin = TrackOrigin::RAW;
    for i in 0..3 {
        let point = TrackPoint::new(Some(start + f64::from(i)), receiver(), SolutionKind::Single);
        let tracks = &mut app.entry_mut().model.tracks;
        tracks.push(origin, point, test_now());
    }
    feed_records(&mut app, day_records());
    press(&mut app, WIDE, "Satellites");
    drawn(&mut app, WIDE);
    let mark = app.map.marks_of(origin)[0];
    click_at(&mut app, WIDE, mark);
    drawn(&mut app, WIDE);
    assert_eq!(app.cursor.at(), None);
    app.satellites.shown = false;
    drawn(&mut app, WIDE);
    let mark = app.map.marks_of(origin)[0];
    click_at(&mut app, WIDE, mark);
    assert!(app.cursor.at().is_some(), "without satellites it does");
}

// A double click while the satellites are drawn does not go to the mark of a click of
// before, which was made while they were not.
#[test]
fn a_double_click_among_satellites_forgets_the_mark_of_an_older_click() {
    let mut app = App::offline();
    app.view = View::Map;
    feed(&mut app, &stored_keys(), test_now());
    let start = Time::from_gps_week(2399, 1000.0).expect("a time");
    // Two epochs: with one the moment is not kept.
    for i in 0..2 {
        let point = TrackPoint::new(Some(start + f64::from(i)), receiver(), SolutionKind::Single);
        let tracks = &mut app.entry_mut().model.tracks;
        tracks.push(TrackOrigin::RAW, point, test_now());
    }
    feed_records(&mut app, day_records());
    drawn(&mut app, WIDE);
    let mark = app.map.marks_of(TrackOrigin::RAW)[0];
    click_at(&mut app, WIDE, mark);
    assert!(app.cursor.at().is_some(), "a click on the mark");
    press(&mut app, WIDE, "Satellites");
    for _ in 0..60 {
        drawn(&mut app, WIDE);
    }
    let beside = receiver_seen(&app) + vec2(20.0, 20.0);
    let width = app.map.camera.expect("a camera").width_m;
    let button = |pressed| egui::Event::PointerButton {
        pos: beside,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    one(&mut app, WIDE, vec![egui::Event::PointerMoved(beside)]);
    for pressed in [true, false, true, false] {
        one(&mut app, WIDE, vec![button(pressed)]);
    }
    drawn(&mut app, WIDE);
    let after = app.map.camera.expect("a camera").width_m;
    assert!(
        (after - width / 2.0).abs() < 1e-6 * width,
        "{width} {after}"
    );
}

/// One mark of a satellite as drawn.
#[derive(Clone, Copy, Debug)]
struct Mark {
    system: System,
    at: Pos2,
    filled: bool,
    /// 0 for a circle.
    corners: usize,
    /// A corner stands straight above the middle.
    upright: bool,
    grey: bool,
}

const SYSTEMS: [System; 7] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::BeiDou,
    System::Qzss,
    System::Sbas,
    System::Navic,
];

fn middle(points: &[Pos2]) -> Pos2 {
    let sum = points
        .iter()
        .fold(vec2(0.0, 0.0), |sum, p| sum + p.to_vec2());
    (sum / points.len() as f32).to_pos2()
}

/// The marks on the map. The colour of a mark is that of its system, or grey.
fn marks(app: &App, shapes: &[Shape]) -> Vec<Mark> {
    let map = app.map.rect().expect("a map");
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let mut found = Vec::new();
    for shape in all {
        let mut upright = false;
        let (at, corners, fill, stroke, width) = match shape {
            Shape::Circle(c) if c.radius == 5.0 => {
                (c.center, 0, c.fill, c.stroke.color, c.stroke.width)
            }
            Shape::Path(p) if p.closed => {
                let egui::epaint::ColorMode::Solid(stroke) = p.stroke.color else {
                    continue;
                };
                let at = middle(&p.points);
                let above = |q: &Pos2| (q.x - at.x).abs() < 0.1 && q.y < at.y;
                upright = p.points.iter().any(above);
                (at, p.points.len(), p.fill, stroke, p.stroke.width)
            }
            _ => continue,
        };
        let filled = fill != Color32::TRANSPARENT;
        let colour = if filled { fill } else { stroke };
        if !filled && width != 2.0 || !map.contains(at) {
            continue;
        }
        // Grey is the colour of an old NAV-SAT, whatever the system.
        let system = SYSTEMS
            .into_iter()
            .find(|&s| system_color(Some(s)) == colour);
        if system.is_none() && colour != STALE_COLOR {
            continue;
        }
        found.push(Mark {
            system: system.unwrap_or(System::Gps),
            at,
            filled,
            corners,
            upright,
            grey: system.is_none(),
        });
    }
    found
}

/// The signal lines in the order of the drawing: the start, the end, the width, whether
/// it is dashed and the colour.
fn lines(shapes: &[Shape]) -> Vec<(Pos2, Pos2, f32, bool, Color32)> {
    let mut found = Vec::new();
    for shape in shapes {
        let Shape::Vec(inner) = shape else {
            continue;
        };
        for line in inner {
            match line {
                Shape::Path(p) if !p.closed && WIDTHS.contains(&p.stroke.width) => {
                    let (first, last) = (p.points[0], p.points[p.points.len() - 1]);
                    let egui::epaint::ColorMode::Solid(colour) = p.stroke.color else {
                        continue;
                    };
                    found.push((first, last, p.stroke.width, false, colour));
                }
                Shape::Vec(dashes) => {
                    let ends: Vec<(Pos2, Pos2, f32, Color32)> = dashes
                        .iter()
                        .filter_map(|dash| match dash {
                            Shape::LineSegment { points, stroke } => {
                                Some((points[0], points[1], stroke.width, stroke.color))
                            }
                            _ => None,
                        })
                        .collect();
                    if let (Some(first), Some(last)) = (ends.first(), ends.last())
                        && WIDTHS.contains(&first.2)
                    {
                        found.push((first.0, last.1, first.2, true, first.3));
                    }
                }
                _ => {}
            }
        }
        found.extend(lines(inner));
    }
    found
}

fn projection(app: &App) -> Projection {
    let camera = app.map.camera.expect("a frame was drawn");
    Projection::new(camera, app.map.rect().expect("a map"))
}

/// Where the ground point of the receiver is seen.
fn receiver_seen(app: &App) -> Pos2 {
    let ground = geodetic_to_ecef(&on_ground(receiver())).into_array();
    projection(app).to_screen(ground).expect("seen")
}

/// Whether the mark of the receiver is drawn: the ring of radius 8.
fn has_receiver_mark(shapes: &[Shape]) -> bool {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    all.iter()
        .any(|shape| matches!(shape, Shape::Circle(c) if c.radius == 8.0))
}

/// The places of the stored output of the satellites on the screen.
fn stored_places(app: &App) -> HashMap<SatelliteKey, Pos2> {
    let projection = projection(app);
    let all = traced("00:07:30");
    let seen = stored_keys().into_iter().map(|key| {
        let pos = projection.to_screen(all[&key].rs).expect("beside the eye");
        (key, pos)
    });
    seen.collect()
}

/// The mark that lies within a point of `at`.
fn mark_near(marks: &[Mark], at: Pos2) -> Option<Mark> {
    marks.iter().copied().find(|m| m.at.distance(at) <= 1.0)
}

#[test]
fn w1_the_button_shows_each_satellite_at_its_stored_place() {
    let mut app = bench(true);
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    let marks = marks(&app, &shapes);
    assert_eq!(marks.len(), 33, "w1 marks");
    let angles = stored_keys();
    for (key, at) in stored_places(&app) {
        let place = angles.iter().position(|&k| k == key).expect("w1");
        let mark = mark_near(&marks, at).unwrap_or_else(|| panic!("w1 {key:?}"));
        assert_eq!(mark.filled, place < 20, "w1 used {key:?}");
        assert!(!mark.grey, "w1");
        let system = system_of(None, key.gnss_id).expect("w1");
        assert_eq!(mark.system, system, "w1 {key:?}");
        let corners = match system {
            System::Gps => 0,
            System::Galileo => 3,
            System::Qzss => 5,
            _ => 4,
        };
        assert_eq!(mark.corners, corners, "w1 {key:?}");
        // The diamond of GLONASS stands on a corner, the square of BeiDou on a side.
        if corners == 4 {
            let diamond = system == System::Glonass;
            assert_eq!(mark.upright, diamond, "w1 {key:?}");
        }
    }
    let shapes_of = |system| marks.iter().filter(|m| m.system == system).count();
    let counts = [
        System::Gps,
        System::Glonass,
        System::Galileo,
        System::BeiDou,
        System::Qzss,
    ]
    .map(shapes_of);
    assert_eq!(counts, [8, 6, 4, 12, 3], "w1 systems");
    let filled = marks.iter().filter(|m| m.filled).count();
    assert_eq!(filled, 20, "w1 filled");
    let text = words(&shapes);
    assert!(text.contains("33 satellites seen, 20 used"), "w1 {text}");
    assert!(!text.contains("behind the Earth"), "w1 {text}");
    assert!(text.contains("20 of 33"), "w1 row {text}");
    assert!(text.contains(" km at the Earth"), "w1 scale {text}");
    assert!(app.satellites.lines && text.contains("signal lines"), "w1");
    // The used ones are the first 20 by name: all of BeiDou (12) and Galileo (4) and 4
    // of the 8 of GPS; none of QZSS (3) and GLONASS (6).
    let key = [
        ("GPS", "4 of 8"),
        ("GLONASS", "0 of 6"),
        ("Galileo", "4 of 4"),
        ("BeiDou", "12 of 12"),
        ("QZSS", "0 of 3"),
    ];
    let shapes = drawn(&mut app, TALL);
    let all = texts(&shapes);
    let mut above = 0.0;
    for (system, count) in key {
        let found = all.iter().find(|(t, r)| t == system && r.right() < 300.0);
        let (_, row) = found.unwrap_or_else(|| panic!("w1 key {system}"));
        assert!(row.top() > above, "w1 order {system}");
        above = row.top();
        let beside = all
            .iter()
            .find(|(t, r)| t == count && (r.center().y - row.center().y).abs() < 4.0);
        assert!(beside.is_some(), "w1 key {system} {count}");
    }
    let systems = "systems: [(Some(Gps), 4, 8), (Some(Glonass), 0, 6), \
                   (Some(Galileo), 4, 4), (Some(BeiDou), 12, 12), (Some(Qzss), 0, 3)]";
    let counts = format!("{:?}", app.satellites.counts);
    assert!(counts.contains(systems), "w1 {counts}");
}

#[test]
fn w2_a_signal_line_goes_to_each_satellite() {
    let mut app = bench(true);
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    let found = lines(&shapes);
    assert_eq!(found.len(), 33, "w2 lines");
    let start = receiver_seen(&app);
    let places = stored_places(&app);
    let step = |place| [25, 35, 45].iter().filter(|&&s| signal(place) >= s).count();
    for (place, key) in stored_keys().into_iter().enumerate() {
        // A dashed line can end with a gap.
        let dashed = place >= 20;
        let reach = if dashed { 10.0 } else { 1.0 };
        let ends_there = found
            .iter()
            .filter(|line| line.3 == dashed && line.1.distance(places[&key]) <= reach);
        let widths: Vec<f32> = ends_there.map(|line| line.2).collect();
        assert!(
            widths.contains(&WIDTHS[step(place)]),
            "w2 {key:?} {widths:?}"
        );
    }
    assert!(found.iter().all(|l| l.0.distance(start) < 0.5), "w2 start");
    assert_eq!(found.iter().filter(|l| l.3).count(), 13, "w2 dashed");
    let of_width = WIDTHS.map(|w| found.iter().filter(|l| l.2 == w).count());
    let expected = WIDTHS.map(|w| (0..33).filter(|&place| WIDTHS[step(place)] == w).count());
    assert_eq!(of_width, expected, "w2 widths");
    assert!(found.is_sorted_by(|a, b| a.2 <= b.2), "w2 weak first");
    assert_opacities(&found, ink_of(&app), "w2");
    // The box of the lines: off, no line; the marks stay.
    press(&mut app, WIDE, "signal lines");
    let shapes = drawn(&mut app, WIDE);
    assert_eq!(lines(&shapes).len(), 0, "w2 off");
    assert_eq!(marks(&app, &shapes).len(), 33, "w2 marks stay");
}

/// The opacities of the signal lines from the weakest to the strongest.
const OPACITIES: [f32; 4] = [0.27, 0.40, 0.54, 0.70];

fn ink_of(app: &App) -> Color32 {
    app.ctx.global_style().visuals.text_color()
}

/// Each line has `colour` at the opacity of its width.
fn assert_opacities(lines: &[(Pos2, Pos2, f32, bool, Color32)], colour: Color32, id: &str) {
    for line in lines {
        let step = WIDTHS.iter().position(|&w| w == line.2).expect("a width");
        let expected = colour.gamma_multiply(OPACITIES[step]);
        assert_eq!(line.4, expected, "{id} opacity of width {}", line.2);
    }
}

/// The camera over `lat`, `lon` (deg) whose eye is `eye_m` from the middle of the Earth
/// in the map of `app`.
fn look_from(app: &mut App, size: egui::Vec2, lat: f64, lon: f64, eye_m: f64) {
    app.map.stay();
    let (mut narrow, mut wide): (f64, f64) = (1_000.0, 250_000_000.0);
    for _ in 0..3 {
        drawn(app, size);
        let rect = app.map.rect().expect("a map");
        for _ in 0..60 {
            let width_m = (narrow * wide).sqrt();
            let camera = Camera {
                lat: lat.to_radians(),
                lon: lon.to_radians(),
                width_m,
            };
            let eye = distance(Projection::new(camera, rect).eye(), [0.0; 3]);
            if eye < eye_m {
                narrow = width_m;
            } else {
                wide = width_m;
            }
        }
        app.map.camera = Some(Camera {
            lat: lat.to_radians(),
            lon: lon.to_radians(),
            width_m: wide,
        });
        (narrow, wide) = (1_000.0, 250_000_000.0);
    }
}

#[test]
fn w3_the_earth_hides_the_satellites_behind_it() {
    let mut app = bench(true);
    look_from(&mut app, WIDE, 35.0, -31.0, 102_377_000.0);
    let eye = distance(projection(&app).eye(), [0.0; 3]);
    assert!((eye - 102_377_000.0).abs() < 1_000.0, "w3 eye {eye}");
    let shapes = drawn(&mut app, WIDE);
    let marks = marks(&app, &shapes);
    assert_eq!(marks.len(), 29, "w3 marks");
    let mut hidden: Vec<String> = stored_places(&app)
        .into_iter()
        .filter(|&(_, at)| mark_near(&marks, at).is_none())
        .map(|(key, _)| satellite_of(key).to_string())
        .collect();
    hidden.sort();
    assert_eq!(hidden, ["E23", "G25", "J02", "R15"], "w3");
    assert!(!has_receiver_mark(&shapes), "w3 receiver");
    let text = words(&shapes);
    assert!(text.contains("4 behind the Earth"), "w3 {text}");
}

const FARTHER: &str = "Satellites are farther than the eye. Zoom out to see them.";

#[test]
fn w4_the_whole_earth_says_that_satellites_are_farther() {
    for size in [WIDE, LOW] {
        let mut app = bench(true);
        press(&mut app, size, "Whole Earth");
        let shapes = drawn(&mut app, size);
        assert!(words(&shapes).contains(FARTHER), "w4 {size:?}");
        assert!(marks(&app, &shapes).is_empty(), "w4 {size:?}");
        let text = words(&shapes);
        for part in ["used in position", "satellites seen", "at the Earth"] {
            assert!(!text.contains(part), "w4 {size:?}: {part}");
        }
        assert!(app.satellites.counts.is_none(), "w4 {size:?} key");
        app.map.camera = map_window_camera(1_000_000.0);
        let shapes = drawn(&mut app, size);
        let text = words(&shapes);
        assert!(!text.contains("Satellites are"), "w4 near {size:?}");
        assert!(marks(&app, &shapes).is_empty(), "w4 near {size:?}");
    }
}

fn map_window_camera(width_m: f64) -> Option<Camera> {
    super::draw_tests::map_window(0.0, 0.0, width_m).map.camera
}

#[test]
fn w5_the_box_switches_the_layer_off_and_the_button_on() {
    let mut app = bench(true);
    press(&mut app, WIDE, "Satellites");
    let tick = spoken_at(&mut app, "Show Satellites");
    click_at(&mut app, WIDE, tick);
    assert!(!app.satellites.shown, "w5 off");
    let shapes = drawn(&mut app, WIDE);
    assert!(marks(&app, &shapes).is_empty(), "w5");
    let text = all_words(&mut app);
    for part in ["used in position", "satellites seen", "signal lines"] {
        assert!(!text.contains(part), "w5 {part}");
    }
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    assert!(app.satellites.shown, "w5 on");
    assert_eq!(marks(&app, &shapes).len(), 33, "w5 again");
}

fn spoken_at(app: &mut App, label: &str) -> Pos2 {
    super::draw_tests::spoken(app, label)
}

const BY_ANGLES: &str = "33 without orbit data yet: placed by receiver angles, no path.";
const SWITCH_ON: &str = "Exact orbits: switch on rtklib2.";

#[test]
fn w6_without_records_the_angles_place_the_satellites() {
    for calculating in [false, true] {
        let mut app = bench(false);
        app.entry_mut().spp_switch.set(calculating, false);
        press(&mut app, WIDE, "Satellites");
        let shapes = drawn(&mut app, WIDE);
        assert_eq!(marks(&app, &shapes).len(), 33, "w6");
        let text = all_words(&mut app);
        assert!(text.contains(BY_ANGLES), "w6 {text}");
        assert_eq!(text.contains(SWITCH_ON), !calculating, "w6 {calculating}");
    }
}

#[test]
fn w7_without_a_receiver_position_only_orbits_give_places() {
    for records in [true, false] {
        let mut app = App::offline();
        app.view = View::Map;
        feed(&mut app, &stored_keys(), test_now());
        if records {
            feed_records(&mut app, day_records());
            press(&mut app, WIDE, "Satellites");
            let shapes = drawn(&mut app, WIDE);
            assert!(!marks(&app, &shapes).is_empty(), "w7");
            assert!(words(&shapes).contains("33 satellites seen"), "w7");
            assert!(lines(&shapes).is_empty(), "w7 lines");
            assert!(!has_receiver_mark(&shapes), "w7 receiver");
        } else {
            // The row is there while a connection is.
            app.entry_mut().model.connected = true;
            app.map.camera = map_window_camera(100_000_000.0);
            app.map.stay();
            let shapes = drawn(&mut app, WIDE);
            assert!(marks(&app, &shapes).is_empty(), "w7 none");
            let text = all_words(&mut app);
            assert!(text.contains("33 without a place yet."), "w7 {text}");
            let before = app.map.camera;
            press(&mut app, WIDE, "Satellites");
            assert_eq!(app.map.camera, before, "w7 button off");
        }
    }
}

#[test]
fn w8_orbits_stay_at_a_new_run_and_go_with_a_new_connection() {
    let mut app = bench(true);
    app.entry_mut().spp_switch.set(true, false);
    press(&mut app, WIDE, "Satellites");
    let weighted = !app.entry().spp_switch.is_weighted();
    let steps = app.entry_mut().spp_switch.set_weight(weighted, true);
    app.entry_mut().do_spp_steps_at(steps, test_now());
    let check = |app: &mut App, step: &str| {
        let shapes = drawn(app, WIDE);
        let marks = marks(app, &shapes);
        for (key, at) in stored_places(app) {
            assert!(mark_near(&marks, at).is_some(), "w8 {step} {key:?}");
        }
        assert!(!all_words(app).contains("without orbit data"), "w8 {step}");
    };
    check(&mut app, "weight");
    let steps = app.entry_mut().spp_switch.set(false, true);
    app.entry_mut().do_spp_steps_at(steps, test_now());
    check(&mut app, "off");
    let model = &mut app.entry_mut().model;
    model.begin_connect("/dev/x", TagIssuer::default(), &[]);
    let shapes = drawn(&mut app, WIDE);
    assert!(marks(&app, &shapes).is_empty(), "w8 new");
    feed(&mut app, &stored_keys(), test_now());
    feed_position(&mut app);
    assert!(
        all_words(&mut app).contains(BY_ANGLES),
        "w8 records are gone"
    );
}

#[test]
fn w9_the_satellites_are_those_of_the_selected_receiver() {
    let mut app = bench(true);
    press(&mut app, WIDE, "Satellites");
    let first = app.entry().model.tracks.tracks()[0].origin().receiver();
    let first = first.expect("w9");
    let other = app.receivers.add_selected();
    let few: Vec<SatelliteKey> = stored_keys().into_iter().step_by(7).collect();
    assert_eq!(few.len(), 5, "w9");
    feed(&mut app, &few, test_now());
    feed_records(&mut app, day_records());
    // A place of its own, some thousand kilometres west of the stored one.
    let west = Geodetic::from_raw([(-32.0_f64).to_radians(), 116.0_f64.to_radians(), 0.0]);
    let west = geodetic_to_ecef(&west).into_array();
    let stored = geodetic_to_ecef(&on_ground(receiver())).into_array();
    let point = TrackPoint::new(None, west, SolutionKind::Single);
    let tracks = &mut app.receivers.selected_mut().model.tracks;
    tracks.push(TrackOrigin::Raw(other), point, test_now());
    let check = |app: &mut App, expected: &[SatelliteKey], [own, others]: [[f64; 3]; 2]| {
        let shapes = drawn(app, WIDE);
        let marks = marks(app, &shapes);
        assert_eq!(marks.len(), expected.len(), "w9");
        let places = stored_places(app);
        for key in expected {
            assert!(mark_near(&marks, places[key]).is_some(), "w9 {key:?}");
        }
        let rows = texts(&shapes);
        let rows = rows
            .iter()
            .filter(|(t, r)| t == "Satellites" && r.right() < 300.0);
        assert_eq!(rows.count(), 1, "w9 one row");
        // The signal lines start at the selected receiver; the other one has a dot.
        let projection = projection(app);
        let seen = |ecef| projection.to_screen(ecef).expect("w9 seen");
        let starts = lines(&shapes);
        assert!(!starts.is_empty(), "w9 lines");
        assert!(
            starts.iter().all(|line| line.0.distance(seen(own)) < 0.5),
            "w9 start"
        );
        let mut all = Vec::new();
        flat(&shapes, &mut all);
        let dots = all.into_iter().filter(|shape| {
            matches!(shape, Shape::Circle(dot)
                if dot.radius == 3.0 && dot.center.distance(seen(others)) < 0.5)
        });
        assert_eq!(dots.count(), 1, "w9 dot");
    };
    check(&mut app, &few, [west, stored]);
    app.receivers.select(first);
    check(&mut app, &stored_keys(), [stored, west]);
}

#[test]
fn w10_after_a_loss_of_data_the_satellites_are_grey_and_stand_still() {
    let now = test_now();
    let ago = |ms: u64| now.checked_sub(Duration::from_millis(ms)).expect("a clock");
    let mut found: Vec<Vec<Mark>> = Vec::new();
    let cases = [(3_100, None), (60_000, None), (60_000, Some(60))];
    for (age_ms, time_goes_on) in cases {
        let mut app = App::offline();
        app.view = View::Map;
        feed(&mut app, &stored_keys(), ago(age_ms));
        feed_records(&mut app, day_records());
        feed_position(&mut app);
        if let Some(after) = time_goes_on {
            // The time of the receiver goes on, only NAV-SAT is lost.
            app.entry_mut()
                .model
                .apply(Event::Message(time_message(after), now));
        }
        press(&mut app, WIDE, "Satellites");
        let shapes = drawn(&mut app, WIDE);
        let marks = marks(&app, &shapes);
        assert_eq!(marks.len(), 33, "w10 {age_ms}");
        assert!(marks.iter().all(|m| m.grey), "w10 grey {age_ms}");
        let grey = lines(&shapes);
        assert_eq!(grey.len(), 33, "w10 lines {age_ms}");
        assert_opacities(&grey, STALE_COLOR, "w10");
        let text = all_words(&mut app);
        assert!(!text.contains("without orbit data"), "w10 {age_ms}");
        found.push(marks);
    }
    for (case, other) in found.iter().enumerate().skip(1) {
        for mark in &found[0] {
            let away = other.iter().map(|m| m.at.distance(mark.at));
            let away = away.fold(f32::INFINITY, f32::min);
            assert!(away < 0.01, "w10 moved {away} {case}");
        }
    }
}

#[test]
fn w11_a_satellite_without_a_record_is_placed_by_its_angles() {
    let g05 = stored_keys()
        .into_iter()
        .find(|&key| satellite_of(key).to_string() == "G05")
        .expect("w11 G05 is among them");
    let all = day_records();
    let others = all.ephemerides().iter();
    let others = others.filter(|r| r.satellite != satellite_of(g05));
    let mut records = Navigation::new(others.cloned().collect(), None);
    for record in all.glonass_ephemerides() {
        records.insert_glonass(record.clone());
    }
    let mut app = bench(false);
    feed_records(&mut app, records);
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    let text = all_words(&mut app);
    assert!(text.contains("1 without orbit data yet"), "w11 {text}");
    assert_eq!(marks(&app, &shapes).len(), 33, "w11");
    let one = entries(&nav_sat(&stored_keys()))
        .into_iter()
        .find(|one: &Entry| one.key == g05)
        .expect("w11");
    let satellites = &app.entry().model.satellites;
    let time = satellites.time(test_now());
    let place = satellites.place(&one, Some(receiver()), time).expect("w11");
    let away = distance(place.ecef, traced("00:07:30")[&g05].rs);
    assert!((1.0..700_000.0).contains(&away), "w11 {away}");
}

#[test]
fn w12_every_state_draws_in_both_themes_and_sizes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for size in [WIDE, LOW] {
            for records in [true, false] {
                let mut app = bench(records);
                app.ctx.set_theme(theme);
                app.ctx.enable_accesskit();
                press(&mut app, size, "Satellites");
                for state in ["layer", "far", "off", "near"] {
                    match state {
                        "far" => press(&mut app, size, "Whole Earth"),
                        "off" => app.satellites.shown = false,
                        "near" => app.map.camera = map_window_camera(100.0),
                        _ => (),
                    }
                    let shapes = drawn(&mut app, size);
                    let text = words(&shapes);
                    for clash in ["Double use of", "First use of", "Second use of"] {
                        assert!(!text.contains(clash), "w12 {state} {size:?}");
                    }
                    assert!(!app.entry().has_session(), "w12");
                    assert!(app.entry_mut().model.take_outbox().is_empty(), "w12");
                }
                // The end of the key is reached by the wheel in the left panel.
                app.satellites.shown = true;
                press(&mut app, size, "Satellites");
                let at = pos2(100.0, 250.0);
                let in_view = |rect: &Rect| rect.bottom() <= size.y && rect.top() >= 0.0;
                let mut reached = false;
                let mut last = None;
                for _ in 0..40 {
                    let wheel = egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(0.0, -100.0),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: egui::Modifiers::NONE,
                    };
                    one(&mut app, size, vec![egui::Event::PointerMoved(at), wheel]);
                    let shapes = drawn(&mut app, size);
                    let end = texts(&shapes);
                    let end = end.iter().find(|(t, _)| t.starts_with("Signal line:"));
                    last = end.map(|&(_, rect)| rect).or(last);
                    reached = end.is_some_and(|(_, rect)| in_view(rect));
                    if reached {
                        break;
                    }
                }
                assert!(
                    reached,
                    "w12 the key never comes into view {size:?} {last:?}"
                );
            }
        }
    }
}

#[test]
fn w13_no_id_covers_another_one_or_a_mark_or_a_text() {
    let mut app = bench(true);
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    let labels: Vec<String> = stored_keys()
        .into_iter()
        .map(|key| satellite_label(Some(satellite_of(key)), key.gnss_id, key.sv_id))
        .collect();
    let all = texts(&shapes);
    let map = app.map.rect().expect("a map");
    let ids: Vec<(&String, Rect)> = all
        .iter()
        .filter(|(text, rect)| labels.contains(text) && map.contains(rect.center()))
        .map(|(text, rect)| (text, *rect))
        .collect();
    assert!(ids.len() > 20, "w13 {}", ids.len());
    let marks = marks(&app, &shapes);
    let others = all.iter().filter(|(t, _)| {
        t.ends_with("at the Earth") || t.starts_with("Made with") || t.starts_with("Powered")
    });
    let others: Vec<Rect> = others.map(|(_, rect)| *rect).collect();
    assert_eq!(others.len(), 2, "w13 texts");
    for (i, (id, rect)) in ids.iter().enumerate() {
        for (other, taken) in &ids[i + 1..] {
            assert!(!rect.intersects(*taken), "w13 {id} {other}");
        }
        for mark in &marks {
            let square = Rect::from_center_size(mark.at, vec2(10.0, 10.0));
            assert!(!rect.intersects(square), "w13 {id} mark");
        }
        for taken in &others {
            assert!(!rect.intersects(*taken), "w13 {id} text");
        }
    }
    // The strongest satellite has its id.
    let strongest = (0..33).max_by_key(|&place| signal(place)).expect("w13");
    let strongest = &labels[strongest];
    assert!(ids.iter().any(|(id, _)| *id == strongest), "w13 strongest");
}

#[test]
fn w14_nothing_is_sent_to_the_receiver() {
    let mut app = bench(true);
    let (session, commands, _events) = SessionHandle::fed();
    app.entry_mut().set_session(session);
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    assert_eq!(marks(&app, &shapes).len(), 33, "w14");
    assert_eq!(commands.try_iter().count(), 0, "w14");
}

#[test]
fn w15_no_text_of_the_program_tells_where_a_satellite_is() {
    let mut app = bench(true);
    app.satellites.chosen.set(stored_keys()[0]);
    let debug = format!("{:?}", app.satellites);
    assert!(debug.contains("Choice(set)"), "w15 {debug}");
    assert!(!debug.contains("sv_id"), "w15 {debug}");
    let mut said = vec![app.satellites.status().join(" ")];
    for label in ["Satellites", "Whole Earth"] {
        press(&mut app, WIDE, label);
        said.push(app.satellites.status().join(" "));
        said.push(format!("{:?}", app.satellites));
    }
    assert!(said.iter().any(|text| text.contains("33")), "w15 counts");
    for text in &said {
        assert!(!text.contains('.'), "w15 a fraction: {text}");
        for key in stored_keys() {
            let label = satellite_of(key).to_string();
            assert!(!text.contains(&label), "w15 {text}");
        }
    }
}

/// The names of the cities of the built-in map that are drawn.
fn city_names(app: &App, shapes: &[Shape]) -> Vec<String> {
    let map = app.map.rect().expect("a map");
    let world = world::built_in().expect("the built-in map");
    let known: Vec<&str> = world.cities.iter().map(|city| city.name.as_str()).collect();
    let on_map = texts(shapes).into_iter();
    let on_map = on_map.filter(|(_, rect)| map.contains(rect.center()));
    let names = on_map.map(|(text, _)| text);
    names
        .filter(|text| known.contains(&text.as_str()))
        .collect()
}

/// The fills of the circles of the frame.
fn fills(shapes: &[Shape]) -> Vec<Color32> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let fills = all.into_iter().filter_map(|shape| match shape {
        Shape::Circle(circle) => Some(circle.fill),
        _ => None,
    });
    fills.collect()
}

/// The widths and colours of the lines of the frame.
fn strokes(shapes: &[Shape]) -> Vec<(f32, Color32)> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let strokes = all.into_iter().filter_map(|shape| match shape {
        Shape::Path(p) => match p.stroke.color {
            egui::epaint::ColorMode::Solid(colour) => Some((p.stroke.width, colour)),
            egui::epaint::ColorMode::UV(_) => None,
        },
        Shape::LineSegment { stroke, .. } => Some((stroke.width, stroke.color)),
        _ => None,
    });
    strokes.collect()
}

/// The points of the lines and the centres of the circles of the frame.
fn spots(shapes: &[Shape]) -> Vec<Pos2> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let spots = all.into_iter().flat_map(|shape| match shape {
        Shape::Path(p) => p.points.clone(),
        Shape::LineSegment { points, .. } => points.to_vec(),
        Shape::Circle(c) => vec![c.center],
        _ => Vec::new(),
    });
    spots.collect()
}

/// Opens a made-up solution file of two points, 5 degrees apart, for each name, so that
/// its track has a line on a view of the whole Earth.
fn open_lines(app: &mut App, places: &[(&str, f64, f64)]) {
    let folder = std::env::temp_dir().join(format!("rtklib2-lines-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("make the folder");
    let paths = places.iter().map(|&(name, lat, lon)| {
        let path = folder.join(name);
        let to = lat + 5.0;
        let text = format!(
            "%  GPST  latitude(deg) longitude(deg)  height(m)   Q  ns\n\
             2026/01/01 12:00:00.000 {lat:.9} {lon:.9} 10.0000 5 8\n\
             2026/01/01 12:00:01.000 {to:.9} {lon:.9} 10.0000 5 8\n"
        );
        std::fs::write(&path, text).expect("write the file");
        path
    });
    app.open(paths.collect());
    app.view = View::Map;
    crate::open::tests::settle(&mut app.files, &app.ctx);
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

/// The window of [`HIGH`] after **Go to receiver** and **Whole Earth**.
fn high_and_whole(app: &mut App) -> Vec<Shape> {
    press(app, HIGH, "Go to receiver");
    press(app, HIGH, "Whole Earth");
    drawn(app, HIGH)
}

#[test]
fn w16_a_high_window_says_that_the_satellites_are_beside_the_view() {
    let mut app = bench(true);
    app.ground.base = Base::World;
    let shapes = high_and_whole(&mut app);
    let eye = distance(projection(&app).eye(), [0.0; 3]);
    assert!((34e6..43e6).contains(&eye), "w16 eye {eye}");
    assert!(marks(&app, &shapes).is_empty(), "w16 marks");
    let text = words(&shapes);
    for part in [
        "Satellites are outside the view. Zoom out to see them.",
        "used in position",
        "33 satellites seen, 20 used",
    ] {
        assert!(text.contains(part), "w16 {part}: {text}");
    }
    let map = app.map.rect().expect("a map");
    for key in stored_keys() {
        let label = satellite_of(key).to_string();
        let id = texts(&shapes)
            .into_iter()
            .any(|(t, r)| t == label && map.contains(r.center()));
        assert!(!id, "w16 id {label}");
    }
    let found = lines(&shapes);
    assert_eq!(found.len(), 24, "w16 lines");
    for line in &found {
        assert!(!map.contains(line.1), "w16 {line:?}");
    }
    let day_orbit = stored_keys()
        .into_iter()
        .filter(|&key| mean_radius(key) == Some(42_164_000.0));
    assert_eq!(day_orbit.count(), 9, "w16 day orbits");
    // With the box off the same view has city names; with the layer it has none.
    app.satellites.shown = false;
    let without = drawn(&mut app, HIGH);
    let cities = city_names(&app, &without);
    assert!(!cities.is_empty(), "w16 the view has cities");
    let found: Vec<&String> = cities
        .iter()
        .filter(|c| text.contains(c.as_str()))
        .collect();
    assert!(found.is_empty(), "w16 cities {found:?}");
}

#[test]
fn w17_the_button_shows_them_all_in_a_high_window() {
    let mut app = bench(true);
    high_and_whole(&mut app);
    press(&mut app, HIGH, "Satellites");
    let shapes = drawn(&mut app, HIGH);
    assert_eq!(marks(&app, &shapes).len(), 33, "w17");
    let text = words(&shapes);
    assert!(!text.contains("Satellites are"), "w17 {text}");
}

#[test]
fn w18_without_a_drawn_layer_the_map_is_as_before() {
    let places = [("london.pos", 51.5, -0.1), ("cairo.pos", 30.0, 31.2)];
    let mut shown = Vec::new();
    for layer in [true, false] {
        let mut app = App::offline();
        app.view = View::Map;
        app.ground.base = Base::World;
        app.satellites.shown = layer;
        open_lines(&mut app, &places);
        press(&mut app, HIGH, "Whole Earth");
        let shapes = drawn(&mut app, HIGH);
        assert!(!city_names(&app, &shapes).is_empty(), "w18 cities");
        let drawn = strokes(&shapes);
        assert!(drawn.iter().any(|&(width, _)| width == 1.5), "w18 lines");
        shown.push((words(&shapes), fills(&shapes), drawn, spots(&shapes)));
    }
    assert_eq!(shown[0], shown[1], "w18 no receiver");
    // A receiver with the box off: the same as above, but its own row.
    let mut app = bench(true);
    app.ground.base = Base::World;
    app.satellites.shown = false;
    let shapes = high_and_whole(&mut app);
    assert!(marks(&app, &shapes).is_empty(), "w18");
    assert!(lines(&shapes).is_empty(), "w18");
    let text = words(&shapes) + &all_words(&mut app);
    for part in ["Satellites are", "satellites seen", "used in position"] {
        assert!(!text.contains(part), "w18 {part}");
    }
}

/// The key of the satellite of this name among [`stored_keys`].
fn key_of(name: &str) -> SatelliteKey {
    let mut keys = stored_keys().into_iter();
    let found = keys.find(|&key| satellite_of(key).to_string() == name);
    found.unwrap_or_else(|| panic!("no {name}"))
}

/// The broadcast records of the satellite of this name alone, so that every path on the
/// map is its path.
fn records_of(name: &str) -> Navigation {
    let satellite = satellite_of(key_of(name));
    let all = day_records();
    let own = all.ephemerides().iter();
    let own = own.filter(|r| r.satellite == satellite);
    Navigation::new(own.cloned().collect(), None)
}

/// The window with the orbit of G05 alone, after the button **Satellites**.
fn g05_bench(after_s: u32) -> App {
    let mut app = bench(false);
    let time = Event::Message(time_message(after_s), test_now());
    app.entry_mut().model.apply(time);
    feed_records(&mut app, records_of("G05"));
    press(&mut app, WIDE, "Satellites");
    app
}

/// The width of the line of the past hour and the radius of a dot of the next one
/// (points).
const PAST_WIDTH: f32 = 2.0;
const DOT: f32 = 0.75;

/// The points of the parts of the lines of the past hour, in the order of the drawing:
/// the newest part is the last one.
fn past_lines(shapes: &[Shape]) -> Vec<Vec<Pos2>> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let lines = all.into_iter().filter_map(|shape| match shape {
        Shape::Path(p) if !p.closed && p.stroke.width == PAST_WIDTH => Some(p.points.clone()),
        _ => None,
    });
    lines.collect()
}

/// The dots of the next hour, in the order of the drawing.
fn dots(shapes: &[Shape]) -> Vec<Pos2> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let dots = all.into_iter().filter_map(|shape| match shape {
        Shape::Circle(c) if c.radius == DOT => Some(c.center),
        _ => None,
    });
    dots.collect()
}

/// The distance of `p` from the line from `a` to `b`, between its ends.
fn off_line(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let along = b - a;
    let share = ((p - a).dot(along) / along.length_sq()).clamp(0.0, 1.0);
    p.distance(a + share * along)
}

/// Where the stored output of RTKLIB-EX has the satellite at 00:57:30.
fn later_place(app: &App, name: &str) -> Pos2 {
    let rs = traced("00:57:30")[&key_of(name)].rs;
    let projection = projection(app);
    assert!(!projection.hides(rs), "behind the Earth");
    projection.to_screen(rs).expect("beside the eye")
}

#[test]
fn x1_the_dots_pass_the_later_place() {
    let mut app = g05_bench(0);
    let shapes = drawn(&mut app, WIDE);
    let expected = later_place(&app, "G05");
    let dots = dots(&shapes);
    let near = dots
        .windows(2)
        .filter(|pair| pair[0].distance(pair[1]) < 7.0);
    let off = near.map(|pair| off_line(expected, pair[0], pair[1]));
    let off = off.fold(f32::INFINITY, f32::min);
    assert!(off < 1.0, "x1 {off} {}", dots.len());
}

#[test]
fn x2_the_line_behind_passes_the_earlier_place() {
    // 50 minutes after 00:57:30.
    let mut app = g05_bench(6_000);
    let shapes = drawn(&mut app, WIDE);
    let expected = later_place(&app, "G05");
    let lines = past_lines(&shapes);
    assert_eq!(lines.len(), 6, "x2 parts");
    let segments = lines.iter().flat_map(|line| line.windows(2));
    let off = segments.map(|pair| off_line(expected, pair[0], pair[1]));
    let off = off.fold(f32::INFINITY, f32::min);
    assert!(off < 1.0, "x2 {off}");
}

#[test]
fn x2_the_paths_of_a_lost_receiver_are_grey_and_fade_with_age() {
    let mut app = g05_bench(6_000);
    let lost = test_now().checked_sub(Duration::from_millis(3_100));
    feed(&mut app, &stored_keys(), lost.expect("a clock"));
    // Only NAV-SAT is lost: the time of the receiver goes on.
    let time = Event::Message(time_message(6_000), test_now());
    app.entry_mut().model.apply(time);
    let shapes = drawn(&mut app, WIDE);
    // From the oldest part, drawn first, to the one at the satellite.
    let opacities = [0.13, 0.264, 0.398, 0.532, 0.666, 0.8];
    let expected: Vec<(f32, Color32)> = opacities
        .iter()
        .map(|&o| (PAST_WIDTH, STALE_COLOR.gamma_multiply(o)))
        .collect();
    let mut all = Vec::new();
    flat(&shapes, &mut all);
    let past = all.into_iter().filter_map(|shape| match shape {
        Shape::Path(p) if !p.closed && p.stroke.width == PAST_WIDTH => match p.stroke.color {
            egui::epaint::ColorMode::Solid(colour) => Some((p.stroke.width, colour)),
            egui::epaint::ColorMode::UV(_) => None,
        },
        _ => None,
    });
    let past: Vec<(f32, Color32)> = past.collect();
    assert_eq!(past, expected, "x2 stale");
}

// The record of R15 with the time of ephemeris 00:15 UTC holds 1,800 s on both sides.
// From 00:20:00 it holds 34 minutes back (17 steps of 2 minutes) and 24 minutes ahead.
#[test]
fn x3_a_path_ends_where_the_record_ends() {
    let toe = at_clock(0, 15, 18.0);
    let r15 = SatelliteKey {
        gnss_id: 6,
        sv_id: 15,
    };
    let all = day_records();
    let mut records = Navigation::new(Vec::new(), None);
    let found = all
        .glonass_ephemerides()
        .iter()
        .find(|r| r.satellite == satellite_of(r15) && r.toe == toe);
    records.insert_glonass(found.expect("x3 record").clone());
    let mut satellites = Satellites::new();
    satellites.on_records(records);
    let entry = entries(&nav_sat(&[r15])).remove(0);
    let time = at_clock(0, 20, 0.0);
    let place = satellites.place(&entry, None, Some(time)).expect("x3");
    let path = satellites.path(&entry, time).clone();
    let object = orbits::Object {
        label: String::new(),
        system: Some(System::Glonass),
        place: place.ecef,
        from: place.from,
        entry,
        path: Some(path),
        chosen: false,
    };
    let lines = orbits::path_lines(&object).expect("x3");
    let parts: Vec<usize> = lines.past.iter().map(Vec::len).collect();
    // The place and 18 points; each part starts at the end of the one before it.
    assert_eq!(parts, [7, 6, 6, 3], "x3 behind");
    assert_eq!(lines.ahead.len(), 13, "x3 ahead");
}

#[test]
fn x4_a_satellite_placed_by_its_angles_has_no_path() {
    let mut app = bench(false);
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    assert!(past_lines(&shapes).is_empty(), "x4 past");
    assert!(dots(&shapes).is_empty(), "x4 ahead");
    let text = all_words(&mut app);
    assert!(text.contains(BY_ANGLES), "x4 {text}");
    feed_records(&mut app, day_records());
    let shapes = drawn(&mut app, WIDE);
    assert!(!dots(&shapes).is_empty(), "x4 with records");
    // The button of the paths.
    press(&mut app, WIDE, "paths, 1 hour");
    let shapes = drawn(&mut app, WIDE);
    assert!(!app.satellites.paths, "x4 off");
    assert!(
        past_lines(&shapes).is_empty() && dots(&shapes).is_empty(),
        "x4 off"
    );
}

/// The drawn place of G05, and the first two points of its line behind.
fn start_of_path(app: &mut App) -> (Pos2, Pos2, Pos2) {
    let shapes = drawn(app, WIDE);
    let marks = marks(app, &shapes);
    let lines = past_lines(&shapes);
    let newest = lines.last().expect("a line");
    let ahead = dots(&shapes)[0];
    let marked = marks.iter().map(|m| m.at);
    let mark = marked.min_by(|a, b| a.distance(newest[0]).total_cmp(&b.distance(newest[0])));
    let mark = mark.expect("a mark");
    assert!(mark.distance(newest[0]) < 0.01, "x5 behind starts at mark");
    assert!(mark.distance(ahead) < 0.01, "x5 ahead starts at mark");
    (mark, newest[0], newest[1])
}

#[test]
fn x5_a_path_is_made_again_for_new_records_only() {
    let mut app = g05_bench(0);
    let (first, _, step) = start_of_path(&mut app);
    for _ in 0..3 {
        drawn(&mut app, WIDE);
    }
    // 20 s later, in the same minute: the satellite has moved, the path is the same.
    let later = Event::Message(time_message(20), test_now());
    app.entry_mut().model.apply(later);
    let (moved, _, same) = start_of_path(&mut app);
    assert!(moved.distance(first) > 0.3, "x5 moved {first:?} {moved:?}");
    assert_eq!(same, step, "x5 kept");
    feed_records(&mut app, records_of("G05"));
    let (_, start, again) = start_of_path(&mut app);
    assert!(
        again.distance(start) < 0.01,
        "x5 made again {start:?} {again:?}"
    );
}

#[test]
fn x6_each_receiver_has_its_own_paths() {
    let mut app = g05_bench(0);
    let first = app.entry().model.tracks.tracks()[0].origin().receiver();
    let first = first.expect("x6");
    // The second receiver is there from the start: its boxes in the row of buttons make
    // the map lower.
    let other = app.receivers.add_selected();
    app.receivers.select(first);
    let (_, _, own) = start_of_path(&mut app);
    app.receivers.select(other);
    feed(&mut app, &stored_keys(), test_now());
    let records = records_of("G05");
    let moved = records.ephemerides().iter().map(|record| {
        let mut record = record.clone();
        record.toe = record.toe + -1_800.0;
        record
    });
    feed_records(&mut app, Navigation::new(moved.collect(), None));
    let point = TrackPoint::new(None, receiver(), SolutionKind::Single);
    let tracks = &mut app.receivers.selected_mut().model.tracks;
    tracks.push(TrackOrigin::Raw(other), point, test_now());
    let (_, _, second) = start_of_path(&mut app);
    assert!(second.distance(own) > 1.0, "x6 {own:?} {second:?}");
    app.receivers.select(first);
    let (_, _, back) = start_of_path(&mut app);
    assert!(back.distance(own) < 0.01, "x6 back {own:?} {back:?}");
}

/// The texts of the row of buttons with their boxes.
fn row_of(app: &mut App, size: egui::Vec2) -> Vec<(String, Rect)> {
    let shapes = one(app, size, Vec::new());
    let map = app.map.rect().expect("a map");
    let above = texts(&shapes).into_iter();
    let above = above.filter(|(_, r)| r.left() >= map.left() && r.bottom() <= map.top());
    above.collect()
}

#[test]
fn x14_the_row_of_buttons_does_not_change_with_the_range() {
    let size = vec2(720.0, 600.0);
    let mut app = bench(true);
    drawn(&mut app, size);
    app.map.stay();
    let limit = 1.12 * 25_510_000.0;
    let mut rows = Vec::new();
    for (eye, lines_after) in [(0.99 * limit, true), (1.01 * limit, false)] {
        look_from(&mut app, size, 0.0, 0.0, eye);
        drawn(&mut app, size);
        let row = row_of(&mut app, size);
        assert_eq!(row_of(&mut app, size), row, "x14 frames {eye}");
        assert!(row.iter().any(|(t, _)| t == "paths, 1 hour"), "x14 {row:?}");
        rows.push(row);
        // Off while the eye is too near: a click does nothing.
        press(&mut app, size, "signal lines");
        assert_eq!(app.satellites.lines, lines_after, "x14 {eye}");
    }
    // The left panel may be a fraction of a point wider with its key.
    assert_eq!(rows[0].len(), rows[1].len(), "x14 range");
    for ((text, near), (other, far)) in rows[0].iter().zip(&rows[1]) {
        assert_eq!(text, other, "x14 range");
        assert!(near.min.distance(far.min) < 1.0, "x14 range {text}");
    }
}

/// An object of the satellite of this name at `place`.
fn object_at(name: &str, place: [f64; 3]) -> orbits::Object {
    let key = key_of(name);
    orbits::Object {
        label: name.to_owned(),
        system: system_of(None, key.gnss_id),
        place,
        from: PlaceFrom::Orbit,
        entry: entries(&nav_sat(&[key])).remove(0),
        path: None,
        chosen: false,
    }
}

#[test]
fn x7_the_nearest_satellite_within_twelve_points_is_hit() {
    let mut app = bench(true);
    press(&mut app, WIDE, "Satellites");
    let projection = projection(&app);
    let first = traced("00:07:30")[&key_of("G05")].rs;
    let seen = |p: [f64; 3]| projection.to_screen(p).expect("x7 seen");
    let shift = 1_000_000.0;
    let along = |metres: f64| [first[0], first[1], first[2] + metres];
    let step = seen(along(shift)) - seen(first);
    // The second satellite stands 14 points from the first one.
    let second = along(shift * f64::from(14.0 / step.length()));
    let objects = [object_at("G05", first), object_at("G25", second)];
    let toward = (seen(second) - seen(first)).normalized();
    let hit = |away: f32| {
        let pos = seen(first) + away * toward;
        orbits::hit(&projection, &objects, pos).map(|one| one.label.as_str())
    };
    assert_eq!(hit(5.0), Some("G05"), "x7 first");
    assert_eq!(hit(9.0), Some("G25"), "x7 second");
    assert_eq!(hit(-13.0), None, "x7 none");
    assert_eq!(hit(-11.0), Some("G05"), "x7 reach");
}

/// Where the mark of the satellite of this name is drawn.
fn mark_of(app: &App, name: &str) -> Pos2 {
    stored_places(app)[&key_of(name)]
}

/// Frames with the pointer at `at`, long enough for a tooltip.
fn rest_at(app: &mut App, at: Pos2) -> Vec<Shape> {
    // No tooltip follows a click that is nearer than a tenth of a second to the move.
    for _ in 0..30 {
        one(app, WIDE, Vec::new());
    }
    one(app, WIDE, vec![egui::Event::PointerMoved(at)]);
    let mut shapes = Vec::new();
    for _ in 0..90 {
        shapes = one(app, WIDE, Vec::new());
    }
    shapes
}

#[test]
fn x7_the_pointer_tells_signal_and_direction() {
    let mut app = bench(true);
    press(&mut app, WIDE, "Satellites");
    // The eye stands over G05, so the ground lies under its mark and a place could be
    // told there.
    let g05 = EcefPosition::from_raw(traced("00:07:30")[&key_of("G05")].rs);
    let under = ecef_to_geodetic(&g05);
    let (lat, lon) = (under.latitude_rad(), under.longitude_rad());
    look_from(&mut app, WIDE, lat.to_degrees(), lon.to_degrees(), 1.0e8);
    let place = stored_keys().iter().position(|&k| k == key_of("G05"));
    let cno = signal(place.expect("x7"));
    let (azimuth, elevation) = c_angles()[&key_of("G05")];
    let at = mark_of(&app, "G05");
    let ground = at + vec2(0.0, 40.0);
    for point in [at, ground] {
        assert!(projection(&app).ground_at(point).is_some(), "x7 ground");
    }
    let shapes = rest_at(&mut app, at);
    let text = words(&shapes);
    assert!(!text.contains(PLACE_PART), "x7 place {text}");
    let first = format!("G05, {cno} dB-Hz\n");
    let second = format!(
        "elevation {} deg, azimuth {} deg",
        elevation.round(),
        azimuth.round()
    );
    assert!(text.contains(&(first + &second)), "x7 {text}");
    // The place under the pointer is not told over a satellite.
    let beside = rest_at(&mut app, ground);
    let text = words(&beside);
    assert!(!text.contains("G05, "), "x7 beside");
    assert!(text.contains(PLACE_PART), "x7 beside place {text}");
}

/// A part of the text of a place on the ground.
const PLACE_PART: &str = " deg, lon ";

/// A click at `at`, long after the click before.
fn single_click(app: &mut App, at: Pos2) {
    single_click_in(app, WIDE, at);
}

/// [`single_click`] in a window of `size`.
fn single_click_in(app: &mut App, size: egui::Vec2, at: Pos2) {
    for _ in 0..30 {
        one(app, size, Vec::new());
    }
    click_at(app, size, at);
}

fn button_at(at: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Two clicks at `at`, one right after the other.
fn double_click(app: &mut App, at: Pos2) {
    for _ in 0..30 {
        one(app, WIDE, Vec::new());
    }
    one(app, WIDE, vec![egui::Event::PointerMoved(at)]);
    for pressed in [true, false, true, false] {
        one(app, WIDE, vec![button_at(at, pressed)]);
    }
    one(app, WIDE, vec![egui::Event::PointerGone]);
}

#[test]
fn x8_a_click_chooses_and_a_second_one_ends_it() {
    let mut app = bench(true);
    press(&mut app, WIDE, "Satellites");
    let g05 = key_of("G05");
    let at = mark_of(&app, "G05");
    let map = app.map.rect().expect("a map");
    let shapes = drawn(&mut app, WIDE);
    let near = marks(&app, &shapes);
    // A place of the map that is far from every mark and from the card.
    let beside = (1..30)
        .map(|i| map.left_top() + vec2(30.0, 20.0 * i as f32))
        .find(|&p| near.iter().all(|m| m.at.distance(p) > 20.0))
        .expect("x8");
    let chosen = |app: &App| app.satellites.chosen.holds(g05);
    let none = |app: &App| app.satellites.chosen == Choice::default();
    single_click(&mut app, at);
    assert!(chosen(&app), "x8 click");
    single_click(&mut app, at);
    assert!(none(&app), "x8 again");
    single_click(&mut app, at);
    single_click(&mut app, beside);
    assert!(none(&app), "x8 beside");
    // A drag from the satellite turns the globe and chooses nothing.
    let before = app.map.camera;
    one(&mut app, WIDE, vec![egui::Event::PointerMoved(at)]);
    one(&mut app, WIDE, vec![button_at(at, true)]);
    let far = at + vec2(60.0, 0.0);
    one(&mut app, WIDE, vec![egui::Event::PointerMoved(far)]);
    one(&mut app, WIDE, vec![button_at(far, false)]);
    assert!(none(&app) && app.map.camera != before, "x8 drag");
    press(&mut app, WIDE, "Satellites");
    let at = mark_of(&app, "G05");
    let camera = app.map.camera;
    for round in ["first", "of a chosen one"] {
        double_click(&mut app, at);
        assert!(chosen(&app), "x8 double {round}");
        assert_eq!(app.map.camera, camera, "x8 view {round}");
    }
    // The ring stands around the chosen one, and its id comes first.
    let shapes = drawn(&mut app, WIDE);
    let mut all = Vec::new();
    flat(&shapes, &mut all);
    let rings = all.iter().filter_map(|shape| match shape {
        Shape::Circle(c) if c.radius == 11.0 => Some(c.center),
        _ => None,
    });
    let rings: Vec<Pos2> = rings.collect();
    assert_eq!(rings.len(), 1, "x8 ring");
    assert!(rings[0].distance(at) <= 1.0, "x8 ring place");
    // A map with no satellite drawn keeps the choice.
    app.satellites.shown = false;
    single_click(&mut app, beside);
    assert!(chosen(&app), "x8 box off");
}

/// Chooses the satellite of this name by a click on its mark, and draws the card.
fn choose(app: &mut App, name: &str) -> String {
    let at = mark_of(app, name);
    single_click(app, at);
    let shapes = drawn(app, WIDE);
    words(&shapes)
}

/// The value beside `name` on the card: the next text of the same line.
fn value_of(app: &mut App, name: &str) -> Option<String> {
    let shapes = drawn(app, WIDE);
    let all = texts(&shapes);
    let (_, row) = all.iter().find(|(text, _)| text == name)?;
    let beside = all
        .iter()
        .filter(|(_, r)| r.left() > row.right() && (r.center().y - row.center().y).abs() < 4.0);
    let first = beside.min_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    first.map(|(text, _)| text.clone())
}

/// The number of kilometres of a text of the card.
fn kilometres(text: &str) -> f64 {
    let number = text.trim_start_matches("about ").trim_end_matches(" km");
    number.parse().expect("kilometres")
}

#[test]
fn x9_the_card_tells_direction_height_and_distance() {
    let mut app = bench(true);
    press(&mut app, WIDE, "Satellites");
    let text = choose(&mut app, "G05");
    assert!(text.contains("G05, GPS"), "x9 {text}");
    // 21624.6 km and 20207.3 km, worked out from the stored record by IS-GPS-200, to
    // 10 km.
    let value = |app: &mut App, name| value_of(app, name).expect("x9 row");
    assert_eq!(value(&mut app, "Distance"), "21620 km", "x9 tens");
    assert_eq!(value(&mut app, "Height"), "20210 km", "x9 tens");
    let (azimuth, elevation) = c_angles()[&key_of("G05")];
    let deg = |angle: f64| format!("{} deg", angle.round());
    assert_eq!(value(&mut app, "Elevation"), deg(elevation), "x9");
    assert_eq!(value(&mut app, "Azimuth"), deg(azimuth), "x9");
    let rs = traced("00:07:30")[&key_of("G05")].rs;
    let apart = distance(rs, receiver()) / 1000.0;
    let far = kilometres(&value(&mut app, "Distance"));
    assert!((far - apart).abs() < 10.0, "x9 {far} {apart}");
    let height = ecef_to_geodetic(&EcefPosition::from_raw(rs)).height_m() / 1000.0;
    let high = kilometres(&value(&mut app, "Height"));
    assert!((high - height).abs() < 10.0, "x9 {high} {height}");
    assert_eq!(value(&mut app, "Position from"), "broadcast orbit", "x9");
    assert_eq!(value(&mut app, "Used by receiver"), "yes", "x9");
    assert!(text.contains(PATH_NOTE), "x9 {text}");
    press(&mut app, WIDE, "paths, 1 hour");
    let shapes = drawn(&mut app, WIDE);
    assert!(!words(&shapes).contains(PATH_NOTE), "x9 paths off");
}

const PATH_NOTE: &str = "Line behind: past hour. Dots: next hour.";
const ANGLES_NOTE: &str = "No orbit data: direction from the receiver, mean distance, no path.";

#[test]
fn x10_the_card_follows_what_is_known() {
    let mut app = bench(false);
    press(&mut app, WIDE, "Satellites");
    let text = choose(&mut app, "G05");
    assert!(text.contains(ANGLES_NOTE), "x10 {text}");
    for name in ["Height", "Distance"] {
        let value = value_of(&mut app, name).expect("x10 row");
        assert!(value.starts_with("about "), "x10 {name} {value}");
    }
    let from = value_of(&mut app, "Position from");
    assert_eq!(from.as_deref(), Some("receiver angles"), "x10");
    // Lost: no card, and the choice stays for the time it comes back.
    let without: Vec<SatelliteKey> = stored_keys()
        .into_iter()
        .filter(|&key| key != key_of("G05"))
        .collect();
    let lost = Event::Message(Decoded::NavSat(nav_sat(&without)), test_now());
    app.entry_mut().model.apply(lost);
    let shapes = drawn(&mut app, WIDE);
    assert!(!words(&shapes).contains("Position from"), "x10 lost");
    assert!(app.satellites.chosen.holds(key_of("G05")), "x10 kept");
    feed(&mut app, &stored_keys(), test_now());
    let shapes = drawn(&mut app, WIDE);
    assert!(words(&shapes).contains("Position from"), "x10 back");

    // Without angles, with an orbit; without a receiver position.
    let mut app = App::offline();
    app.view = View::Map;
    feed(&mut app, &stored_keys(), test_now());
    feed_records(&mut app, day_records());
    let mut blind = nav_sat(&stored_keys());
    for info in &mut blind.satellites {
        (info.azimuth_deg, info.elevation_deg) = (None, None);
    }
    let message = Event::Message(Decoded::NavSat(blind), test_now());
    app.entry_mut().model.apply(message);
    press(&mut app, WIDE, "Satellites");
    choose(&mut app, "G05");
    for name in ["Elevation", "Azimuth"] {
        let value = value_of(&mut app, name);
        assert_eq!(value.as_deref(), Some("unknown"), "x10 {name}");
    }
    assert_eq!(value_of(&mut app, "Distance"), None, "x10 no receiver");
    assert!(value_of(&mut app, "Height").is_some(), "x10 height");
}

#[test]
fn x13_the_card_stands_whole_in_the_window() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for size in [WIDE, LOW] {
            let mut app = bench(true);
            app.ctx.set_theme(theme);
            app.ctx.enable_accesskit();
            press(&mut app, size, "Satellites");
            app.satellites.chosen.set(key_of("G05"));
            let shapes = drawn(&mut app, size);
            let text = words(&shapes);
            for clash in ["Double use of", "First use of", "Second use of"] {
                assert!(!text.contains(clash), "x13 {size:?}");
            }
            let map = app.map.rect().expect("a map");
            let all = texts(&shapes);
            let ends = [PATH_NOTE, "Signal", "broadcast orbit"].map(|part| {
                let found = all.iter().find(|(t, _)| t == part);
                found.unwrap_or_else(|| panic!("x13 {part}")).1
            });
            for rect in ends {
                assert!(map.contains_rect(rect), "x13 {size:?} {rect:?} {map:?}");
            }
            // A click on the card is not a click on the map beside all satellites.
            let at = ends[1].center();
            single_click_in(&mut app, size, at);
            assert!(app.satellites.chosen.holds(key_of("G05")), "x13 click");
            assert!(!app.entry().has_session(), "x13");
            assert!(app.entry_mut().model.take_outbox().is_empty(), "x13");
        }
    }
}

#[test]
fn x11_the_chosen_satellite_has_the_colour_of_the_theme() {
    let dark = Color32::from_rgb(0x7f, 0xd0, 0xff);
    let light = Color32::from_rgb(0x00, 0x73, 0xad);
    for (theme, colour) in [(egui::Theme::Dark, dark), (egui::Theme::Light, light)] {
        let mut app = bench(true);
        app.ctx.set_theme(theme);
        // A ground that follows the theme: a satellite picture is dark in both.
        app.ground.base = Base::World;
        press(&mut app, WIDE, "Satellites");
        app.satellites.chosen.set(key_of("G05"));
        let shapes = drawn(&mut app, WIDE);
        assert_eq!(ring_colours(&shapes, 11.0), [colour], "x11 {theme:?} ring");
        let chosen = strokes(&shapes).into_iter().filter(|&(_, c)| c == colour);
        let widths: Vec<f32> = chosen.map(|(width, _)| width).collect();
        // The signal line is wider by a quarter than the widths of the other ones.
        let signal = |w: &&f32| WIDTHS.iter().any(|&other| **w == other * 1.25);
        assert_eq!(
            widths.iter().filter(signal).count(),
            1,
            "x11 {theme:?} line"
        );
        app.view = View::Receiver;
        let shapes = drawn(&mut app, TALL);
        assert_eq!(ring_colours(&shapes, 10.0), [colour], "x11 {theme:?} sky");
    }
}

/// The colours of the rings of this radius.
fn ring_colours(shapes: &[Shape], radius: f32) -> Vec<Color32> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let rings = all.into_iter().filter_map(|shape| match shape {
        Shape::Circle(c) if c.radius == radius => Some(c.stroke.color),
        _ => None,
    });
    rings.collect()
}

/// A NAV-SIG with one signal of each satellite of `keys`, all used, from
/// [`SIGNAL_DBHZ`].
fn nav_sig(keys: &[SatelliteKey]) -> NavSig {
    let count = u8::try_from(keys.len()).expect("few");
    let mut payload = vec![0, 0, 0, 0, 0, count, 0, 0];
    for key in keys {
        payload.extend([key.gnss_id, key.sv_id, 0, 0, 0, 0, SIGNAL_DBHZ, 4]);
        // prUsed is bit 3 of the flags.
        payload.extend([0, 0, 8, 0, 0, 0, 0, 0]);
    }
    NavSig::from_payload(&payload).expect("made-up message")
}

const SIGNAL_DBHZ: u8 = 40;

/// The middles of the rings of this radius.
fn rings(shapes: &[Shape], radius: f32) -> Vec<Pos2> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let rings = all.into_iter().filter_map(|shape| match shape {
        Shape::Circle(c) if c.radius == radius => Some(c.center),
        _ => None,
    });
    rings.collect()
}

/// The bars of the chart: their boxes and the widths of their outlines.
fn bars(shapes: &[Shape]) -> Vec<(Rect, Color32, f32)> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let gps = system_color(Some(System::Gps));
    let found = all.into_iter().filter_map(|shape| match shape {
        Shape::Rect(r) if r.fill == gps => Some((r.rect, r.stroke.color, r.stroke.width)),
        _ => None,
    });
    found.collect()
}

/// The backgrounds of the selection in a frame.
fn selections(app: &App, shapes: &[Shape]) -> Vec<Rect> {
    let selection = app.ctx.global_style().visuals.selection.bg_fill;
    let mut all = Vec::new();
    flat(shapes, &mut all);
    let rows = all.into_iter().filter_map(|shape| match shape {
        Shape::Rect(r) if r.fill == selection => Some(r.rect),
        _ => None,
    });
    rows.collect()
}

fn selected_rows(app: &App, shapes: &[Shape]) -> usize {
    // The tab of the open view has the same background.
    selections(app, shapes).len() - 1
}

/// Whether the text of this id in the table lies on the background of the selection.
fn is_marked(app: &App, shapes: &[Shape], name: &str) -> bool {
    let all = texts(shapes);
    let at = all.iter().find(|(t, _)| t == name).expect("in the table").1;
    let rows = selections(app, shapes);
    rows.iter().any(|row| row.y_range().contains(at.center().y))
}

#[test]
fn x11_one_choice_holds_in_the_three_views() {
    let g05 = key_of("G05");
    let keys = [g05, key_of("E23"), key_of("C19")];
    let mut app = App::offline();
    feed(&mut app, &keys, test_now());
    feed_position(&mut app);
    let message = Event::Message(Decoded::NavSig(nav_sig(&keys)), test_now());
    app.entry_mut().model.apply(message);
    // The sky view: a click on the mark of G05.
    app.view = View::Receiver;
    let mark_in_sky = |app: &mut App| {
        let shapes = drawn(app, TALL);
        let all = texts(&shapes);
        let (_, label) = all.iter().find(|(t, _)| t == "G05").expect("x11 label");
        let beside = rings(&shapes, 6.0).into_iter();
        let corner = label.left_bottom();
        let near = beside.min_by(|a, b| a.distance(corner).total_cmp(&b.distance(corner)));
        near.expect("x11 mark")
    };
    let at = mark_in_sky(&mut app);
    single_click_in(&mut app, TALL, at);
    assert!(app.satellites.chosen.holds(g05), "x11 sky");
    let shapes = drawn(&mut app, TALL);
    let ring = rings(&shapes, 10.0);
    assert!(
        ring.len() == 1 && ring[0].distance(at) < 0.5,
        "x11 {ring:?}"
    );
    // A second click on the mark ends the choice, a third one makes it again.
    single_click_in(&mut app, TALL, at);
    assert_eq!(app.satellites.chosen, Choice::default(), "x11 sky ends");
    single_click_in(&mut app, TALL, at);
    assert!(app.satellites.chosen.holds(g05), "x11 sky again");
    // Signals: the row and the bar of G05 are marked; the row ends the choice.
    app.view = View::Signals;
    let shapes = drawn(&mut app, TALL);
    assert_eq!(selected_rows(&app, &shapes), 1, "x11 row");
    let marked = ["G05", "E23", "C19"].map(|name| is_marked(&app, &shapes, name));
    assert_eq!(marked, [true, false, false], "x11 which row");
    let bar = bars(&shapes);
    assert_eq!(bar.len(), 1, "x11 one GPS bar");
    assert_eq!(bar[0].2, 2.0, "x11 outline");
    let all = texts(&shapes);
    let row = all.iter().find(|(t, _)| t == "G05").expect("x11 row").1;
    single_click_in(&mut app, TALL, row.center());
    assert_eq!(app.satellites.chosen, Choice::default(), "x11 row ends");
    let shapes = drawn(&mut app, TALL);
    assert_eq!(selected_rows(&app, &shapes), 0, "x11 no row");
    assert_eq!(bars(&shapes)[0].2, 1.0, "x11 no outline");
    // The bar chooses again.
    single_click_in(&mut app, TALL, bar[0].0.center());
    assert!(app.satellites.chosen.holds(g05), "x11 bar");
    // The map has the ring around G05.
    app.view = View::Map;
    feed_records(&mut app, day_records());
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    let ring = rings(&shapes, 11.0);
    let expected = stored_places(&app)[&g05];
    assert!(
        ring.len() == 1 && ring[0].distance(expected) <= 1.0,
        "x11 map"
    );
}

// 40 satellites by orbit data: each path has a drawn place and 30 steps each way.
#[test]
fn x12_the_lines_of_forty_satellites_stay_few() {
    let mut keys: Vec<SatelliteKey> = traced("00:57:30").into_keys().collect();
    keys.sort_by_key(|&key| satellite_of(key).to_string());
    let mut satellites = Satellites::new();
    satellites.on_records(day_records());
    let used: Vec<_> = keys
        .iter()
        .map(|k| (k.gnss_id, k.sv_id, 40, true))
        .collect();
    let time = at_clock(0, 57, 30.0);
    let placed = entries(&nav_sat_with(&used)).into_iter();
    let placed: Vec<_> = placed
        .map(|one| (one, satellites.place(&one, None, Some(time))))
        .filter(|(_, place)| place.is_some())
        .take(40)
        .collect();
    assert_eq!(placed.len(), 40, "x12 count");
    let mut objects = crate::panels::satellites::objects(&placed);
    for object in &mut objects {
        object.path = Some(satellites.path(&object.entry, time).clone());
    }
    let points = objects.iter().map(|object| {
        let lines = orbits::path_lines(object).expect("x12 path");
        let behind: usize = lines.past.iter().map(Vec::len).sum();
        // The signal line has two points.
        behind + lines.ahead.len() + 2
    });
    let points: usize = points.sum();
    assert!((2_000..=5_000).contains(&points), "x12 {points}");
}

#[test]
fn a_chosen_satellite_shows_no_numbers_of_another_receiver() {
    let mut app = bench(true);
    let keys = stored_keys();
    let chosen = keys[0];
    press(&mut app, WIDE, "Satellites");
    app.satellites.chosen.set(chosen);
    let first = app.entry().id();
    assert!(all_words(&mut app).contains("Used by receiver"));
    // The second receiver sees every satellite but the chosen one.
    let second = app.receivers.add_selected();
    feed(&mut app, &keys[1..], test_now());
    feed_records(&mut app, day_records());
    let words = all_words(&mut app);
    assert!(!words.contains("Used by receiver"), "{words}");
    assert!(app.satellites.chosen.holds(chosen));
    app.receivers.select(first);
    assert!(all_words(&mut app).contains("Used by receiver"));
    app.receivers.select(second);
    assert!(!all_words(&mut app).contains("Used by receiver"));
}

#[test]
fn a_button_of_the_layer_that_is_off_says_why() {
    for label in ["signal lines", "paths, 1 hour"] {
        let mut app = bench(true);
        app.ctx.all_styles_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        app.map.camera = map_window_camera(1_000_000.0);
        app.map.stay();
        let shapes = drawn(&mut app, WIDE);
        let map = app.map.rect().expect("a map");
        let found = texts(&shapes);
        let button = found
            .iter()
            .find(|(text, rect)| text == label && rect.left() >= map.left());
        let at = button.expect("the button").1.center();
        one(&mut app, WIDE, vec![egui::Event::PointerMoved(at)]);
        let shapes = drawn(&mut app, WIDE);
        let why = "Zoom out or press Satellites to see them.";
        assert!(words(&shapes).contains(why), "{label}: {}", words(&shapes));
    }
}

/// MON-VER of a receiver with three extensions (UBX-22008968 R01, 3.14.15: 30 bytes of
/// software, 10 of hardware, 30 for each extension).
fn version_event() -> Event {
    let mut payload = vec![0u8; 40];
    payload[..4].copy_from_slice(b"SW 1");
    for text in ["MOD=ZED-F9P", "FWVER=HPG 1.32", "PROTVER=27.31"] {
        let mut extension = [0u8; 30];
        extension[..text.len()].copy_from_slice(text.as_bytes());
        payload.extend_from_slice(&extension);
    }
    let frame = Frame::new(0x0a, 0x04, payload).expect("a frame");
    Event::Message(Decoded::from_frame(&frame), test_now())
}

/// The shapes of the texts in the status bar of a window of `size`.
fn bar_texts(shapes: &[Shape], size: egui::Vec2) -> Vec<(String, Rect)> {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    all.into_iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) => Some((text.galley.text().to_owned(), text.visual_bounding_rect())),
            _ => None,
        })
        .filter(|(_, rect)| rect.top() > size.y - 30.0)
        .collect()
}

#[test]
fn a_narrow_status_bar_cuts_the_name_and_keeps_the_counts() {
    let name = "W".repeat(24);
    let mut app = bench(true);
    app.receivers.add_selected();
    let first = app.receivers.iter().next().expect("a receiver").id();
    app.receivers.select(first);
    app.receivers.rename(first, &name);
    app.entry_mut().model.apply(version_event());
    app.files = crate::open::tests::opened(&["spp_multi_str1"]);
    let small = egui::vec2(800.0, 500.0);
    for (size, version) in [(small, false), (egui::vec2(1600.0, 800.0), true)] {
        look_from(&mut app, size, 35.0, -31.0, 102_377_000.0);
        let bar = bar_texts(&drawn(&mut app, size), size);
        let part = |wanted: &str| bar.iter().find(|(text, ..)| text.contains(wanted));
        assert_eq!(part("ZED-F9P").is_some(), version, "{size}: {bar:?}");
        for wanted in ["satellites seen", "behind the Earth", "1 file"] {
            let (_, rect) = part(wanted).unwrap_or_else(|| panic!("{wanted}: {bar:?}"));
            assert!(rect.right() <= size.x, "{size} {wanted}: {bar:?}");
        }
        let (text, rect) = part(": ").expect("the status");
        assert_eq!(!text.starts_with(&name), !version, "{size}: {bar:?}");
        if !version {
            assert!(
                text.starts_with("WW") && text.contains('\u{2026}'),
                "{text}"
            );
            app.ctx.all_styles_mut(|style| {
                style.interaction.tooltip_delay = 0.0;
                style.interaction.show_tooltips_only_when_still = false;
            });
            let at = pos2(rect.left() + 10.0, rect.center().y);
            one(&mut app, size, vec![egui::Event::PointerMoved(at)]);
            let shown = words(&one(&mut app, size, Vec::new()));
            assert!(shown.matches(&name).count() > 1, "{shown}");
        }
    }
}

#[test]
fn a_long_message_is_cut_and_keeps_the_counts_of_satellites() {
    let small = egui::vec2(800.0, 500.0);
    let long = "a message of many words ".repeat(8);
    for (receivers, notice) in [(1, true), (1, false), (2, true), (2, false)] {
        let mut app = bench(true);
        if receivers == 2 {
            app.receivers.add_selected();
            let first = app.receivers.iter().next().expect("a receiver").id();
            app.receivers.select(first);
            app.receivers.rename(first, &"W".repeat(24));
        }
        app.files = crate::open::tests::opened(&["spp_multi_str1"]);
        look_from(&mut app, small, 35.0, -31.0, 102_377_000.0);
        if notice {
            app.notice = Some((long.clone(), test_now() + Duration::from_secs(5)));
        } else {
            app.entry_mut().model.status = long.clone();
        }
        let case = format!("{receivers} receivers, notice {notice}");
        let bar = bar_texts(&drawn(&mut app, small), small);
        let part = |wanted: &str| bar.iter().find(|(text, _)| text.contains(wanted));
        for wanted in ["satellites seen", "behind the Earth", "1 file"] {
            let (_, rect) = part(wanted).unwrap_or_else(|| panic!("{case}: {bar:?}"));
            assert!(rect.right() <= small.x, "{case} {wanted}: {bar:?}");
        }
        let (text, rect) = part("\u{2026}").unwrap_or_else(|| panic!("{case}: {bar:?}"));
        assert!(!text.contains(&long), "{case}: {text}");
        app.ctx.all_styles_mut(|style| {
            style.interaction.tooltip_delay = 0.0;
            style.interaction.show_tooltips_only_when_still = false;
        });
        let at = pos2(rect.left() + 10.0, rect.center().y);
        one(&mut app, small, vec![egui::Event::PointerMoved(at)]);
        let shown = words(&one(&mut app, small, Vec::new()));
        assert!(shown.contains(&long), "{case}: {shown}");
    }
}

#[test]
fn a_click_on_the_sky_takes_the_nearest_of_two_close_marks() {
    let keys = [key_of("G05"), key_of("G12")];
    let mut payload = vec![0, 0, 0, 0, 1, 2, 0, 0];
    for (key, azimuth) in keys.into_iter().zip([90_i16, 94]) {
        payload.extend([key.gnss_id, key.sv_id, 40, 45]);
        payload.extend(azimuth.to_le_bytes());
        payload.extend([0, 0, 8, 0, 0, 0]);
    }
    let sat = NavSat::from_payload(&payload).expect("made-up message");
    let mut app = App::offline();
    let message = Event::Message(Decoded::NavSat(sat), test_now());
    app.entry_mut().model.apply(message);
    app.view = View::Receiver;
    let marks = rings(&drawn(&mut app, TALL), 6.0);
    let apart = marks[0].distance(marks[1]);
    assert!(marks.len() == 2 && apart > 4.0 && apart < 10.0, "{marks:?}");
    // The first mark of the message is the upper one.
    let first = if marks[0].y < marks[1].y {
        marks[0]
    } else {
        marks[1]
    };
    single_click_in(&mut app, TALL, first);
    assert!(app.satellites.chosen.holds(keys[0]), "{marks:?}");
}

#[test]
fn a_click_between_the_texts_of_a_signal_row_chooses_its_satellite() {
    let keys = [key_of("G05"), key_of("E23")];
    let mut app = App::offline();
    let message = Event::Message(Decoded::NavSig(nav_sig(&keys)), test_now());
    app.entry_mut().model.apply(message);
    app.view = View::Signals;
    let shapes = drawn(&mut app, TALL);
    let all = texts(&shapes);
    let title = all.iter().find(|(t, _)| t == "Signal").expect("a title").1;
    let row = all.iter().find(|(t, _)| t == "G05").expect("a row").1;
    // Just left of the second column, where no text stands.
    let free = pos2(title.left() - 3.0, row.center().y);
    assert!(free.x > row.right(), "{free:?} {row:?}");
    single_click_in(&mut app, TALL, free);
    assert!(app.satellites.chosen.holds(keys[0]));
    single_click_in(&mut app, TALL, free);
    assert_eq!(app.satellites.chosen, Choice::default());
}

#[test]
fn the_card_of_the_comparison_goes_while_satellites_are_drawn() {
    let mut app = bench(false);
    app.map.compare.on = true;
    drawn(&mut app, WIDE);
    assert!(app.map.card.is_some(), "K11 before");
    press(&mut app, WIDE, "Satellites");
    drawn(&mut app, WIDE);
    assert!(app.satellites.counts.is_some(), "K11 drawn");
    assert!(app.map.card.is_none(), "K11");
}

// Satellites that are drawn leave no ground to click: a pick that waits ends, and the
// window offers none, from the view Plots too.
#[test]
fn a_pick_ends_when_the_satellites_are_drawn() {
    let mut app = bench(true);
    drawn(&mut app, WIDE);
    app.known.open();
    app.known.start_pick();
    let pick = "Click the map to set the known point. Esc stops.";
    assert!(words(&drawn(&mut app, WIDE)).contains(pick));
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    assert!(!app.known.picking(), "the pick ends");
    assert!(!words(&shapes).contains(pick));
    let middle = app.map.rect().expect("drawn").center();
    click_at(&mut app, WIDE, middle);
    assert!(app.known.point().is_none(), "a click gives no point");
    app.view = View::Plots;
    drawn(&mut app, WIDE);
    press(&mut app, WIDE, "Pick on the map");
    drawn(&mut app, WIDE);
    assert!(
        !app.known.picking() && app.view == View::Plots,
        "the button is off"
    );
}

// The satellites are drawn over the globe from far away: the ring of the known point
// goes with the marks of the tracks.
#[test]
fn the_known_point_has_no_ring_while_the_satellites_are_drawn() {
    // The circles of the size of the ring, without and with satellites.
    let rings = |with_point: bool| {
        let mut app = bench(true);
        if with_point {
            let place = ecef_to_geodetic(&EcefPosition::from_raw(receiver()));
            let lat = place.latitude_rad().to_degrees().to_string();
            let lon = place.longitude_rad().to_degrees().to_string();
            app.known.open();
            app.known.fill([&lat, &lon, ""]);
            app.known.use_fields_of_window();
        }
        let count = |shapes: &[Shape]| {
            let mut all = Vec::new();
            flat(shapes, &mut all);
            let ring = |one: &&&Shape| matches!(one, Shape::Circle(c) if c.radius == 9.0 && c.fill == Color32::TRANSPARENT);
            all.iter().filter(ring).count()
        };
        let before = count(&drawn(&mut app, WIDE));
        press(&mut app, WIDE, "Satellites");
        [before, count(&drawn(&mut app, WIDE))]
    };
    let ([before, after], [with_before, with_after]) = (rings(false), rings(true));
    // The ring and its rim.
    assert_eq!(with_before, before + 2, "a ring on the map");
    assert_eq!(with_after, after, "no ring with the satellites");
}
