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
