//! Draw tests of the satellites at a moment in the past. The orbits and the angles are
//! stored public data and the stored output of RTKLIB-EX; the signals, the use, the
//! tracks and the gaps are made up.
//!
//! Each assert message starts with the id of its check; search the id in this file to
//! find the check.

use super::*;
use crate::app::file_tests::open_and_read;
use crate::app::replay_tests::settle;
use crate::layers::Position;
use crate::recording::tests::{LogFile, dated_pvt};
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

/// Plays at `speed` from 00:07:30 and counts the paths that each frame makes.
fn play_paths(app: &mut App, speed: &str) {
    app.cursor.keep(first());
    press(app, WIDE, "Satellites");
    click_text(app, "10x");
    click_text(app, speed);
    let paths = || crate::satellites::tests::PATHS_MADE.get();
    let minute = |at: Time| (at.to_gps_week().1 / 60.0).floor();
    hit_space(app);
    let mut last = app.cursor.at().map(minute);
    let (mut made, mut frames) = (0, 0);
    let start = app.cursor.at().expect("P18 a moment");
    while app.cursor.at().is_some_and(|at| at - start < 1500.0) {
        frames += 1;
        assert!(frames < 2000, "P18 Play goes on");
        app.set_now = Some(app.now() + Duration::from_millis(100));
        let before = paths();
        one(app, WIDE, Vec::new());
        let now = app.cursor.at().map(minute);
        let new = paths() - before;
        if now == last {
            assert_eq!(new, 0, "P18 {speed} same minute");
        }
        assert!(new <= 33, "P18 {speed} {new}");
        made += new;
        last = now;
        assert!(!app.entry().has_session(), "P18 session");
        assert!(app.entry().recording().is_none(), "P18 job");
        assert!(
            app.entry_mut().model.take_outbox().is_empty(),
            "P18 request"
        );
    }
    assert!(made > 33, "P18 {speed} paths of new minutes {made}");
    hit_space(app);
}

fn hit_space(app: &mut App) {
    for pressed in [true, false] {
        let key = egui::Event::Key {
            key: egui::Key::Space,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        one(app, WIDE, vec![key]);
    }
}

#[test]
fn p18_play_makes_paths_only_for_a_new_minute() {
    for speed in ["600x", "60x"] {
        let mut app = seconds_bench(0..=1800, 0..=1800);
        play_paths(&mut app, speed);
    }
}

#[test]
fn p19_row_key_and_status_tell_the_moment_and_other_views_the_newest() {
    let mut app = past_bench();
    app.cursor.keep(first());
    press(&mut app, WIDE, "Satellites");
    let text = all_words(&mut app);
    for part in ["20 of 33", "33 satellites seen, 20 used", "4 of 8"] {
        assert!(text.contains(part), "P19 {part}: {text}");
    }
    app.view = View::Receiver;
    let text = all_words(&mut app);
    assert!(text.contains("2 of 5"), "P19 newest row {text}");
    assert!(!text.contains("of 33"), "P19 row {text}");
    let later = later_keys();
    let gone = stored_keys().into_iter().find(|key| !later.contains(key));
    let gone = satellite_of(gone.expect("P19 bench")).to_string();
    assert!(!text.contains(&gone), "P19 view {text}");
    assert_eq!(app.cursor.at(), Some(first()), "P19 the moment stays");
}

#[test]
fn p20_satellites_alone_offer_live() {
    let mut app = past_bench();
    open_at(&mut app, "p20", &[173_250.0, 173_251.0]);
    drawn(&mut app, WIDE);
    for position in [Position::Raw, Position::Processed] {
        app.layers.set_all(position, false);
    }
    app.cursor.keep(first());
    press(&mut app, WIDE, "Satellites");
    let text = words(&drawn(&mut app, WIDE));
    assert!(text.contains("Shows "), "P20 line {text}");
    click_text(&mut app, "Live");
    assert_eq!(app.cursor.at(), None, "P20 live");
    let shapes = drawn(&mut app, WIDE);
    assert_eq!(marks(&app, &shapes).len(), 5, "P20 newest");
    app.satellites.shown = false;
    app.cursor.keep(first());
    let text = words(&drawn(&mut app, WIDE));
    assert!(!text.contains("Shows "), "P20 box off {text}");
    assert!(!text.contains("\nLive\n"), "P20 no button {text}");
}

#[test]
fn p21_at_a_moment_the_satellites_are_those_of_the_selected_receiver() {
    let mut app = past_bench();
    let first_id = app.entry().id();
    let other = app.receivers.add_selected();
    let few: Vec<SatelliteKey> = stored_keys().into_iter().step_by(7).collect();
    app.entry_mut().model.connected = true;
    point(&mut app, TrackOrigin::Raw(other), first(), west());
    point(&mut app, TrackOrigin::Raw(other), later(), west());
    feed_at(&mut app, 0, nav_sat(&few));
    feed_records(&mut app, day_records());
    app.cursor.keep(first());
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    assert_eq!(marks(&app, &shapes).len(), 5, "P21 second");
    app.receivers.select(first_id);
    press(&mut app, WIDE, "Satellites");
    let shapes = drawn(&mut app, WIDE);
    assert_eq!(marks(&app, &shapes).len(), 33, "P21 first");
}

#[test]
fn p22_a_new_connection_empties_the_lists_and_a_new_weight_keeps_them() {
    let mut app = past_bench();
    let lists = |app: &App| app.entry().model.past.len();
    assert_eq!(lists(&app), 2, "P22 bench");
    let model = &mut app.entry_mut().model;
    model.start_spp(crate::live_spp::SppRun::test(1));
    model.change_spp(crate::live_spp::SppRun::test_with(2, false), test_now());
    assert_eq!(lists(&app), 2, "P22 weight");
    let model = &mut app.entry_mut().model;
    model.begin_connect("/dev/x", TagIssuer::default(), &[]);
    assert_eq!(lists(&app), 0, "P22 connection");
}

#[test]
fn p24_a_moment_draws_in_both_themes_and_sizes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        for size in [WIDE, LOW] {
            let mut app = past_bench();
            app.ctx.set_theme(theme);
            app.ctx.enable_accesskit();
            app.cursor.keep(first());
            press(&mut app, size, "Satellites");
            let shapes = drawn(&mut app, size);
            let text = words(&shapes);
            for clash in ["Double use of", "First use of", "Second use of"] {
                assert!(!text.contains(clash), "P24 {size:?}");
            }
            assert!(text.contains("Shows "), "P24 {size:?}");
            let map = app.map.rect().expect("a map");
            let screen = Rect::from_min_size(Pos2::ZERO, size);
            for (text, rect) in texts(&shapes) {
                let on_map = rect.left() >= map.left() && map.y_range().contains(rect.center().y);
                assert!(
                    !on_map || screen.contains_rect(rect),
                    "P24 {text:?} {rect:?}"
                );
            }
        }
    }
}

/// A NAV-HPPOSLLH (u-blox interface description, 3.15.7) of the epoch `itow_ms` at the
/// place of `ecef`, on the ground.
fn position_of(itow_ms: u32, ecef: [f64; 3]) -> Vec<u8> {
    let ground = on_ground(ecef);
    let e7 = |rad: f64| (rad.to_degrees() * 1e7).round() as i32;
    let mut payload = vec![0u8; 36];
    payload[4..8].copy_from_slice(&itow_ms.to_le_bytes());
    payload[8..12].copy_from_slice(&e7(ground.longitude_rad()).to_le_bytes());
    payload[12..16].copy_from_slice(&e7(ground.latitude_rad()).to_le_bytes());
    let frame = Frame::new(0x01, 0x14, payload).expect("a frame");
    frame.to_bytes()
}

/// A recording with the stored satellites by their angles: three epochs from 00:07:30
/// at the stored place, and three from 00:57:30 far from it.
fn moving_log() -> Vec<u8> {
    let mut bytes = Vec::new();
    for (start, place) in [(0, receiver()), (LATER_S, west())] {
        for second in start..start + 3 {
            let itow = ITOW_MS + 1000 * second;
            let mut sat = nav_sat(&stored_keys());
            sat.itow_ms = itow;
            let count = u8::try_from(sat.satellites.len()).expect("few");
            let mut payload = itow.to_le_bytes().to_vec();
            payload.extend([1, count, 0, 0]);
            for one in &sat.satellites {
                let angles = (one.elevation_deg, one.azimuth_deg);
                let (elevation, azimuth) = (angles.0.expect("an angle"), angles.1.expect("one"));
                payload.extend([one.gnss_id, one.sv_id, one.cno_dbhz]);
                payload.extend(elevation.to_le_bytes());
                payload.extend(azimuth.to_le_bytes());
                payload.extend([0, 0]);
                payload.extend((u32::from(one.used) << 3).to_le_bytes());
            }
            bytes.extend(dated_pvt(2442, itow));
            let frame = Frame::new(NavSat::CLASS, NavSat::ID, payload).expect("a frame");
            bytes.extend(frame.to_bytes());
            bytes.extend(position_of(itow, place));
        }
    }
    bytes
}

/// The target of the camera that **Satellites** gives for a receiver at `ecef`: 58 deg
/// east of it, at half of its latitude.
fn assert_looks_past(app: &App, ecef: [f64; 3], id: &str) {
    let camera = app.map.camera.expect("a camera");
    let ground = on_ground(ecef);
    let east = ground.longitude_rad() + 58.0_f64.to_radians();
    let turn = std::f64::consts::TAU;
    let off = (camera.lon - east).rem_euclid(turn);
    assert!(off.min(turn - off) < 0.01, "{id} longitude {off}");
    let half = ground.latitude_rad() / 2.0;
    assert!((camera.lat - half).abs() < 0.01, "{id} latitude");
}

#[test]
fn p14_a_recording_shows_its_receiver_where_it_was_at_the_moment() {
    let log = LogFile::new("p14", &moving_log());
    for shown in [true, false] {
        let mut app = App::offline();
        open_and_read(&mut app, vec![log.path()]);
        app.view = View::Map;
        for (clock, moment, place) in [
            ("00:07:30", first(), receiver()),
            ("00:57:30", later(), west()),
        ] {
            app.satellites.shown = shown;
            app.cursor.keep(moment);
            settle(&mut app);
            press(&mut app, WIDE, "Satellites");
            settle(&mut app);
            assert_looks_past(&app, place, "P14");
            feed_records(&mut app, day_records());
            let shapes = drawn(&mut app, WIDE);
            assert!(
                has_receiver_mark_at(&shapes, ground_seen(&app, place)),
                "P14"
            );
            // A line to a satellite below the horizon comes out of the Earth elsewhere:
            // the others start at the receiver.
            let found = lines(&shapes);
            let from = |place| {
                let start = ground_seen(&app, place);
                found
                    .iter()
                    .filter(|line| line.0.distance(start) < 0.5)
                    .count()
            };
            let other = if place == west() { receiver() } else { west() };
            assert!(from(place) > 10, "P14 start {clock} {}", from(place));
            assert_eq!(from(other), 0, "P14 not from the other place");
            app.satellites.chosen.set(key_of("G05"));
            let expected = distance(traced(clock)[&key_of("G05")].rs, place) / 1000.0;
            let far = kilometres(&value_of(&mut app, "Distance").expect("P14 row"));
            assert!((far - expected).abs() < 10.0, "P14 {far} {expected}");
            app.satellites.chosen.clear();
        }
    }
}

/// Whether the outer ring of the mark of the receiver is at `at`.
fn has_receiver_mark_at(shapes: &[Shape], at: Pos2) -> bool {
    let mut all = Vec::new();
    flat(shapes, &mut all);
    all.into_iter().any(
        |shape| matches!(shape, Shape::Circle(c) if c.radius == 8.0 && c.center.distance(at) < 0.5),
    )
}
