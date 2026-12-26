//! Draw tests of the satellites at a moment in the past. The orbits and the angles are
//! stored public data and the stored output of RTKLIB-EX; the signals, the use, the
//! tracks and the gaps are made up.
//!
//! Each assert message starts with the id of its check; search the id in this file to
//! find the check.

use super::*;
use crate::satellites::tests::nav_sat as made_nav_sat;

/// 00:57:30 of the day of the stored data, after the epoch of [`ITOW_MS`] (s).
const LATER_S: u32 = 3000;

/// The first and the later epoch.
fn first() -> Time {
    at_clock(0, 7, 30.0)
}

fn later() -> Time {
    first() + f64::from(LATER_S)
}

/// A place of the receiver some thousand kilometres west of the stored one.
fn west() -> [f64; 3] {
    let place = Geodetic::from_raw([(-32.0_f64).to_radians(), 116.0_f64.to_radians(), 0.0]);
    geodetic_to_ecef(&place).into_array()
}

/// The satellites of the later message: G05 and four that the first one does not have.
fn later_keys() -> Vec<SatelliteKey> {
    let early = stored_keys();
    let mut others: Vec<SatelliteKey> = traced("00:57:30")
        .into_keys()
        .filter(|key| !early.contains(key) && key.gnss_id != 6)
        .collect();
    others.sort_by_key(|&key| satellite_of(key).to_string());
    let others = others.into_iter().step_by(3).take(4);
    std::iter::once(key_of("G05")).chain(others).collect()
}

fn later_nav_sat() -> NavSat {
    let made: Vec<_> = later_keys()
        .into_iter()
        .enumerate()
        .map(|(place, key)| (key.gnss_id, key.sv_id, 50, place < 2))
        .collect();
    made_nav_sat(&made)
}

/// The time and the satellites `sat`, `after_s` after the first epoch.
fn feed_at(app: &mut App, after_s: u32, mut sat: NavSat) {
    sat.itow_ms = ITOW_MS + 1000 * after_s;
    let model = &mut app.entry_mut().model;
    model.apply(Event::Message(time_message(after_s), test_now()));
    model.apply(Event::Message(Decoded::NavSat(sat), test_now()));
}

/// A point of the track `origin` at `time`.
fn point(app: &mut App, origin: TrackOrigin, time: Time, ecef: [f64; 3]) {
    let point = TrackPoint::new(Some(time), ecef, SolutionKind::Single);
    let tracks = &mut app.entry_mut().model.tracks;
    tracks.push(origin, point, test_now());
}

/// A window on the view Map with a connected receiver that saw the stored satellites at
/// 00:07:30 and five others at 00:57:30, far from where it was before.
fn past_bench() -> App {
    let mut app = App::offline();
    app.view = View::Map;
    app.entry_mut().model.connected = true;
    point(&mut app, TrackOrigin::RAW, first(), receiver());
    point(&mut app, TrackOrigin::RAW, later(), west());
    feed_at(&mut app, 0, nav_sat(&stored_keys()));
    feed_at(&mut app, LATER_S, later_nav_sat());
    feed_records(&mut app, day_records());
    app
}

/// Where the ground point of `ecef` is seen.
fn ground_seen(app: &App, ecef: [f64; 3]) -> Pos2 {
    let ground = geodetic_to_ecef(&on_ground(ecef)).into_array();
    projection(app).to_screen(ground).expect("seen")
}

/// The marks stand at the places of RTKLIB-EX of `clock` for `keys`, and the signal
/// lines start at `from`.
fn assert_stands(app: &mut App, clock: &str, keys: &[SatelliteKey], from: [f64; 3], id: &str) {
    let shapes = drawn(app, WIDE);
    let marks = marks(app, &shapes);
    assert_eq!(marks.len(), keys.len(), "{id} count");
    let trace = traced(clock);
    let projection = projection(app);
    for key in keys {
        let at = projection.to_screen(trace[key].rs).expect("seen");
        assert!(mark_near(&marks, at).is_some(), "{id} {key:?}");
    }
    let start = ground_seen(app, from);
    let starts = lines(&shapes);
    assert!(!starts.is_empty(), "{id} lines");
    let all = starts.iter().all(|line| line.0.distance(start) < 0.5);
    assert!(all, "{id} start of the lines");
}

/// Clicks the first text `label` of the whole window.
fn click_text(app: &mut App, label: &str) {
    let found = texts(&drawn(app, WIDE));
    let found = found.iter().find(|(text, _)| text == label);
    let (_, rect) = found.unwrap_or_else(|| panic!("no text {label}"));
    let at = rect.center();
    single_click(app, at);
    drawn(app, WIDE);
}

#[test]
fn p12_at_a_moment_the_satellites_and_the_lines_are_those_of_then() {
    let mut app = past_bench();
    app.cursor.keep(first());
    press(&mut app, WIDE, "Satellites");
    assert_stands(&mut app, "00:07:30", &stored_keys(), receiver(), "P12");
    assert!(words(&drawn(&mut app, WIDE)).contains("Shows "), "P12 line");
    click_text(&mut app, "Live");
    assert_eq!(app.cursor.at(), None, "P12 live");
    press(&mut app, WIDE, "Satellites");
    assert_stands(&mut app, "00:57:30", &later_keys(), west(), "P12");
}

#[test]
fn p13_the_card_tells_the_distance_of_the_moment() {
    let mut app = past_bench();
    app.cursor.keep(first());
    press(&mut app, WIDE, "Satellites");
    choose(&mut app, "G05");
    let apart = |clock, from| distance(traced(clock)[&key_of("G05")].rs, from) / 1000.0;
    let then = apart("00:07:30", receiver());
    let now = apart("00:57:30", west());
    assert!((then - now).abs() > 20.0, "P13 bench {then} {now}");
    let card = |app: &mut App| kilometres(&value_of(app, "Distance").expect("P13 row"));
    let shown = card(&mut app);
    assert!((shown - then).abs() < 10.0, "P13 then {shown} {then}");
    app.cursor.live();
    let shown = card(&mut app);
    assert!((shown - now).abs() < 10.0, "P13 now {shown} {now}");
}

/// Opens a made-up solution file with an epoch at each of these seconds of the week of
/// the stored data.
fn open_at(app: &mut App, test: &str, seconds: &[f64]) {
    let mut text = String::from(
        "% (lat/lon/height=WGS84/ellipsoidal,Q=1:fix,2:float,3:sbas,4:dgps,5:single,\
         6:ppp,ns=# of satellites)\n\
         %  GPST          latitude(deg) longitude(deg)  height(m)   Q  ns\n",
    );
    for second in seconds {
        text += &format!("2442 {second:.3} -35.000000000 149.000000000 600.0 1 9\n");
    }
    let folder = std::env::temp_dir().join(format!("past-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let path = folder.join("made.pos");
    std::fs::write(&path, text).expect("a file");
    app.open(vec![path]);
    crate::open::tests::settle(&mut app.files, &app.ctx);
    std::fs::remove_dir_all(folder).expect("removed");
}

/// The texts of the row of buttons over the map with their left edges.
fn button_row(app: &mut App) -> Vec<(String, f32)> {
    let all = texts(&drawn(app, WIDE));
    let map = app.map.rect().expect("a map");
    let row = all.into_iter().filter(|(_, rect)| {
        rect.left() >= map.left() && rect.bottom() <= map.top() && rect.top() > 20.0
    });
    row.map(|(text, rect)| (text, rect.left())).collect()
}

#[test]
fn p15_before_the_first_data_there_are_no_satellites() {
    let mut app = past_bench();
    open_at(&mut app, "p15", &[172_000.0, 172_001.0]);
    app.cursor.keep(first());
    press(&mut app, WIDE, "Satellites");
    let with = button_row(&mut app);
    app.cursor
        .keep(Time::from_gps_week(2442, 172_000.0).expect("a time"));
    let shapes = drawn(&mut app, WIDE);
    assert!(marks(&app, &shapes).is_empty(), "P15 marks");
    assert!(lines(&shapes).is_empty(), "P15 lines");
    assert!(!has_receiver_mark(&shapes), "P15 receiver");
    assert_eq!(button_row(&mut app), with, "P15 row");
    let text = words(&shapes);
    assert!(!text.contains("satellites seen"), "P15 status {text}");
    assert!(!text.contains(" of 33"), "P15 number {text}");
    assert!(!text.contains("Signal line:"), "P15 key {text}");
    let camera = app.map.camera;
    let all = texts(&shapes);
    let map = app.map.rect().expect("a map");
    let button = all
        .iter()
        .find(|(t, r)| t == "Satellites" && r.left() >= map.left());
    let at = button.expect("P15 button").1.center();
    let hover = words(&rest_at(&mut app, at));
    assert!(
        hover.contains("No satellite with a place at this moment."),
        "P15 {hover}"
    );
    single_click(&mut app, at);
    assert_eq!(app.map.camera, camera, "P15 off");
}

/// A receiver with a message of the stored satellites at each of these seconds after
/// the first epoch, and a position each second of `raw`.
fn seconds_bench(messages: impl Iterator<Item = u32>, raw: impl Iterator<Item = u32>) -> App {
    let mut app = App::offline();
    app.view = View::Map;
    app.entry_mut().model.connected = true;
    for second in raw {
        let time = first() + f64::from(second);
        point(&mut app, TrackOrigin::RAW, time, receiver());
    }
    for second in messages {
        feed_at(&mut app, second, nav_sat(&stored_keys()));
    }
    feed_records(&mut app, day_records());
    app
}

#[test]
fn p16_in_a_gap_the_satellites_are_grey_and_stand_still() {
    let mut app = seconds_bench((0..=5).chain([60]), 0..=60);
    app.cursor.keep(first() + 5.0);
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    let before = marks(&app, &shapes);
    assert!(before.iter().all(|mark| !mark.grey), "P16 before the gap");
    let mut in_gap = Vec::new();
    for second in [20.0, 50.0] {
        app.cursor.keep(first() + second);
        let shapes = drawn(&mut app, WIDE);
        let found = marks(&app, &shapes);
        assert_eq!(found.len(), 33, "P16 {second}");
        assert!(found.iter().all(|mark| mark.grey), "P16 grey {second}");
        in_gap.push(found);
    }
    for mark in &in_gap[0] {
        let moved = mark_near(&in_gap[1], mark.at).map(|other| other.at.distance(mark.at));
        assert!(moved.is_some_and(|away| away < 0.01), "P16 still {moved:?}");
    }
}

#[test]
fn p17_one_lost_position_keeps_the_lines() {
    let mut app = seconds_bench(0..=40, (0..=9).chain(31..=40));
    for second in 0..=40 {
        let time = first() + f64::from(second);
        point(&mut app, TrackOrigin::PROCESSED, time, west());
    }
    // A file gives the bar an epoch inside the gap.
    open_at(&mut app, "p17", &[173_275.0, 173_276.0]);
    app.cursor.keep(first() + 25.0);
    press(&mut app, WIDE, "Satellites");
    assert_eq!(app.cursor.at(), Some(first() + 25.0), "P17 bench");
    assert_stands_lines(&mut app, receiver());
}

fn assert_stands_lines(app: &mut App, from: [f64; 3]) {
    let shapes = drawn(app, WIDE);
    let start = ground_seen(app, from);
    let found = lines(&shapes);
    assert_eq!(found.len(), 33, "P17 lines");
    let all = found.iter().all(|line| line.0.distance(start) < 0.5);
    assert!(all, "P17 start");
}
