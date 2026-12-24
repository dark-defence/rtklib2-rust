//! Tests of the names on the map: the rings of far things, the names at the newest points
//! of the receiver and the states that they say. The places are made up.

use super::*;
use crate::open::tests::settle;
use crate::position::PositionState;

/// A window on the view Map that looks at `lat`, `lon` (deg), `width_m` wide, and stays.
fn map_over(lat: f64, lon: f64, width_m: f64) -> App {
    let mut app = map_window(lat, lon, width_m);
    app.map.stay();
    app
}

/// Opens one made-up solution file of one point for each name, latitude and longitude
/// (deg).
pub(in crate::app) fn open_places(app: &mut App, case: &str, places: &[(&str, f64, f64)]) {
    let folder = std::env::temp_dir().join(format!("rtklib2-names-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("make the folder");
    let paths = places.iter().map(|&(name, lat, lon)| {
        let path = folder.join(name);
        let text = format!(
            "%  GPST  latitude(deg) longitude(deg)  height(m)   Q  ns\n\
             2026/01/01 12:00:00.000 {lat:.9} {lon:.9} 10.0000 5 8\n"
        );
        std::fs::write(&path, text).expect("write the file");
        path
    });
    app.open(paths.collect());
    app.view = View::Map;
    settle(&mut app.files, &app.ctx);
    std::fs::remove_dir_all(&folder).expect("remove the folder");
}

/// A new point of the receiver at `lat`, `lon` (deg) that arrived at `at`.
fn push_at(app: &mut App, lat: f64, lon: f64, at: Instant) {
    let place = Geodetic::from_raw([lat.to_radians(), lon.to_radians(), 0.0]);
    let place = geodetic_to_ecef(&place).into_array();
    let point = TrackPoint::new(None, place, SolutionKind::Single);
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::Receiver, point, at);
}

/// The texts on the map that hold `part`.
fn words_with(app: &mut App, part: &str) -> Vec<String> {
    let mut words = map_words(app);
    words.retain(|word| word.contains(part));
    words
}

const LISBON: (&str, f64, f64) = ("lisbon.pos", 38.7, -9.1);
const CAPE_TOWN: (&str, f64, f64) = ("cape.pos", -33.9, 18.4);

#[test]
fn g1_files_in_two_cities_have_two_rings_and_two_names() {
    let mut app = map_over(4.0, 2.0, 19_500_000.0);
    open_places(&mut app, "g1", &[LISBON, CAPE_TOWN]);
    assert_eq!(rings(&mut app), 2);
    assert_eq!(words_with(&mut app, ".pos"), ["lisbon.pos", "cape.pos"]);
}

#[test]
fn g2_six_things_at_one_place_share_a_ring() {
    let mut app = map_over(38.7, -9.1, 2_000_000.0);
    let names = ["a.pos", "b.pos", "c.pos", "d.pos", "e.pos", "f.pos"];
    open_places(&mut app, "g2", &names.map(|name| (name, 38.7, -9.1)));
    assert_eq!(rings(&mut app), 1);
    let said = words_with(&mut app, ".pos");
    assert_eq!(said, ["a.pos\nb.pos\nc.pos\n+ 3 more"]);
}

#[test]
fn g5_a_thing_behind_the_earth_or_out_of_view_has_no_ring() {
    for (lat, lon, width_m) in [(-38.7, 170.9, 19_500_000.0), (0.0, 0.0, 20_000.0)] {
        let mut app = map_over(lat, lon, width_m);
        open_places(&mut app, "g5", &[LISBON]);
        assert_eq!(rings(&mut app), 0, "{width_m}");
        assert!(words_with(&mut app, ".pos").is_empty(), "{width_m}");
    }
}

// Two points 10 m apart: under 12 points of the screen they are in a ring, above that the
// newest point has its name. In each view there is one name, never two and never none.
#[test]
fn g6_the_ring_gives_way_to_the_name_in_the_same_frame() {
    let mut app = map_over(0.0, 0.0, 2_000.0);
    app.view = View::Map;
    push_at(&mut app, 0.0, 0.0, Instant::now());
    push_at(&mut app, 0.0, 0.00009, Instant::now());
    let mut seen = Vec::new();
    for width_m in [2_000.0, 1_000.0, 800.0, 700.0, 600.0, 400.0, 100.0] {
        app.map.camera = map_window(0.0, 0.0, width_m).map.camera;
        assert_eq!(words_with(&mut app, "Receiver").len(), 1, "{width_m}");
        seen.push(rings(&mut app));
    }
    assert!(
        seen.first() == Some(&1) && seen.last() == Some(&0),
        "{seen:?}"
    );
    assert!(seen.is_sorted_by(|a, b| a >= b), "{seen:?}");
}

// NAV-PVT comes and says that there is no fix, while the last point is a minute old.
#[test]
fn s2_no_fix_wins_over_the_age_of_the_last_point() {
    let mut app = map_over(0.0, 0.0, 100.0);
    app.view = View::Map;
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    let now = Instant::now();
    let old = now.checked_sub(Duration::from_secs(60)).expect("a clock");
    push_at(&mut app, 0.0, 0.0, old);
    let state = |app: &App| app.entry().model.position_states(false, now).raw;
    let aged = PositionState::NoData(Duration::from_secs(60));
    assert_eq!(state(&app), aged);
    let mut lost = pvt(3000, 0.0);
    lost.gnss_fix_ok = false;
    app.entry_mut()
        .model
        .apply(Event::Message(Decoded::NavPvt(Box::new(lost)), now));
    assert_eq!(state(&app), PositionState::NoFix);
    assert_eq!(words_with(&mut app, "Receiver"), ["Receiver, no fix"]);
}

// A name at a point that lies left of London covers the name of the city, which gives
// way; Paris stays.
#[test]
fn m2_a_city_under_a_name_is_not_drawn() {
    let cities = |app: &mut App| {
        ["London", "Paris"].map(|city| words_with(app, city).iter().any(|word| word == city))
    };
    let view = || map_over(51.5, -0.1, 3_000_000.0);
    assert_eq!(cities(&mut view()), [true, true]);
    let mut app = view();
    push_at(&mut app, 50.0, -0.6, Instant::now());
    push_at(&mut app, 51.5, -0.6, Instant::now());
    assert_eq!(rings(&mut app), 0);
    assert_eq!(cities(&mut app), [false, true]);
}

#[test]
fn m3_a_name_on_satellite_pictures_is_light_on_a_dark_plate() {
    let mut app = map_over(0.0, 0.0, 100.0);
    app.view = View::Map;
    app.ctx.set_theme(egui::Theme::Light);
    app.ground.base = Base::Satellite;
    push_at(&mut app, 0.0, 0.0, Instant::now());
    let shapes = map_shapes(&mut app);
    let name = shapes.iter().find_map(|shape| match shape {
        egui::Shape::Text(text) if text.galley.text().starts_with("Receiver, ") => Some(text),
        _ => None,
    });
    let name = name.expect("a name on the map");
    let colour = name.galley.job.sections[0].format.color;
    assert_eq!(colour, egui::Visuals::dark().text_color());
    let plate = egui::Color32::from_black_alpha(150);
    let under = |shape: &egui::Shape| {
        matches!(shape, egui::Shape::Rect(rect) if rect.fill == plate
            && rect.rect.contains(name.pos + egui::vec2(1.0, 1.0)))
    };
    assert!(shapes.iter().any(under));
}

// Two points 100 m apart, the newest one in the middle: a ring from far, a name at the
// newest point near.
#[test]
fn m4_the_name_and_the_state_show_at_every_width() {
    for (theme, size) in [
        (egui::Theme::Light, SCREEN),
        (egui::Theme::Dark, egui::vec2(800.0, 500.0)),
        (egui::Theme::Light, egui::vec2(800.0, 500.0)),
        (egui::Theme::Dark, SCREEN),
    ] {
        for (fix, age_s, word) in [
            (true, 0, ""),
            (false, 0, ", no fix"),
            (true, 60, ", no data for "),
        ] {
            let now = Instant::now();
            let at = now
                .checked_sub(Duration::from_secs(age_s))
                .expect("a clock");
            let mut app = map_over(0.0, 0.0, 100.0);
            app.view = View::Map;
            app.ctx.set_theme(theme);
            app.entry_mut()
                .model
                .begin_connect("/dev/x", TagIssuer::default(), &[]);
            app.entry_mut().model.apply(Event::Opened);
            push_at(&mut app, 0.0, 0.0009, at);
            push_at(&mut app, 0.0, 0.0, at);
            let mut seen = pvt(3000, 0.0);
            seen.gnss_fix_ok = fix;
            app.entry_mut()
                .model
                .apply(Event::Message(Decoded::NavPvt(Box::new(seen)), now));
            for width_m in [17_000_000.0, 20_000.0, 100.0, 5.0] {
                let texts = map_texts_at(&mut app, size, width_m);
                let names: Vec<_> = texts
                    .iter()
                    .filter(|(text, rect)| text.starts_with("Receiver") && rect.left() > 237.0)
                    .collect();
                assert_eq!(names.len(), 1, "{size:?} {width_m} {word}: {names:?}");
                assert!(names[0].0.contains(word), "{width_m}: {}", names[0].0);
                assert_eq!(word.is_empty(), !names[0].0.contains(", no "));
            }
        }
    }
}

// Three rings 40 points apart in a row: the name of the middle one has no room beside it,
// so it moves and a line leads to it from its ring.
#[test]
fn a_moved_name_has_a_line_from_its_point() {
    let mut app = map_over(0.0, 0.0, 2_000_000.0);
    app.view = View::Map;
    map_frame(&mut app, Vec::new());
    let apart = 40.0 * map_projection(&app).metres_per_point() / 111_319.49;
    let places = [
        ("m.pos", 0.0, 0.0),
        ("l.pos", 0.0, -apart),
        ("r.pos", 0.0, apart),
    ];
    open_places(&mut app, "moved", &places);
    let middle = map_projection(&app).rect().center();
    let shapes = map_shapes(&mut app);
    assert_eq!(rings(&mut app), 3);
    let leads = |shape: &egui::Shape| {
        matches!(shape, egui::Shape::LineSegment { points, .. }
            if points[0].distance(middle) < 1.0 && (points[1].y - points[0].y).abs() > 1.0)
    };
    assert_eq!(shapes.iter().filter(|shape| leads(shape)).count(), 1);
}

/// How often one frame of `app` draws the text `wanted`.
fn said(app: &mut App, wanted: &str) -> usize {
    let texts = map_texts_at(app, SCREEN, 100.0);
    texts.iter().filter(|(text, _)| text == wanted).count()
}

// The head over the rows says the state of Raw; the row Processed says its own state in
// place of its number only when it differs.
#[test]
fn the_list_says_the_states_of_the_two_positions() {
    let mut app = window_with_two_tracks();
    app.view = View::Map;
    assert_eq!(said(&mut app, "live"), 1);
    assert_eq!(said(&mut app, "1.11 m"), 1);
    let old = Instant::now().checked_sub(Duration::from_secs(60));
    app.entry_mut().model.tracks.clear(TrackOrigin::Rtklib2);
    let place = ecef(0.0, 0.0, 10.0);
    let point = TrackPoint::new(None, place, SolutionKind::Single);
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::Rtklib2, point, old.expect("a clock"));
    assert_eq!(said(&mut app, "live"), 1);
    assert_eq!(said(&mut app, "no data for 60 s"), 1);

    let mut app = base_window();
    assert_eq!(said(&mut app, "live"), 1, "the row says base point");
    app.entry_mut()
        .model
        .apply(Event::Disconnected("Disconnected: gone".to_owned()));
    // The head alone: Processed waits for the next Connect.
    assert_eq!(said(&mut app, "not connected"), 1);
}

// Nine things apart from each other: nine rings with their names.
#[test]
fn m5_names_and_rings_stay_within_their_vertices() {
    let mut app = map_over(0.0, 0.0, 6_000_000.0);
    let names = [
        "a.pos", "b.pos", "c.pos", "d.pos", "e.pos", "f.pos", "g.pos", "h.pos", "i.pos",
    ];
    let places: Vec<_> = (0..9u8)
        .map(|i| {
            let (row, column) = (f64::from(i / 3) - 1.0, f64::from(i % 3) - 1.0);
            (names[usize::from(i)], 8.0 * row, 12.0 * column)
        })
        .collect();
    open_places(&mut app, "m5", &places);
    let plate = egui::Color32::from_black_alpha(150);
    let light = egui::Color32::from_white_alpha(180);
    let mut ours = clipped_of(&mut app, SCREEN, Vec::new());
    ours.retain(|one| match &one.shape {
        egui::Shape::Circle(circle) => circle.radius == 9.0,
        egui::Shape::Text(text) => text.galley.text().ends_with(".pos"),
        egui::Shape::Rect(rect) => rect.fill == plate || rect.fill == light,
        _ => false,
    });
    assert_eq!(rings(&mut app), 9);
    let pixels = app.ctx.pixels_per_point();
    let vertices: usize = app
        .ctx
        .tessellate(ours, pixels)
        .iter()
        .map(|one| match &one.primitive {
            egui::epaint::Primitive::Mesh(mesh) => mesh.vertices.len(),
            _ => 0,
        })
        .sum();
    assert!((100..=6_000).contains(&vertices), "{vertices}");
}
