//! Tests of the names on the map: the rings of far things, the names at the newest points
//! of the receiver and the states that they say. The places are made up.

use super::*;
use crate::open::tests::settle;
use crate::panels::STALE_COLOR;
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
        .push(TrackOrigin::RAW, point, at);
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
fn files_in_two_cities_have_two_rings_and_two_names() {
    let mut app = map_over(4.0, 2.0, 19_500_000.0);
    open_places(&mut app, "two-cities", &[LISBON, CAPE_TOWN]);
    assert_eq!(rings(&mut app), 2);
    assert_eq!(words_with(&mut app, ".pos"), ["lisbon.pos", "cape.pos"]);
}

#[test]
fn six_things_at_one_place_share_a_ring() {
    let mut app = map_over(38.7, -9.1, 2_000_000.0);
    let names = ["a.pos", "b.pos", "c.pos", "d.pos", "e.pos", "f.pos"];
    open_places(
        &mut app,
        "shared-ring",
        &names.map(|name| (name, 38.7, -9.1)),
    );
    assert_eq!(rings(&mut app), 1);
    let said = words_with(&mut app, ".pos");
    assert_eq!(said, ["a.pos\nb.pos\nc.pos\n+ 3 more"]);
}

#[test]
fn a_thing_behind_the_earth_or_out_of_view_has_no_ring() {
    for (lat, lon, width_m) in [(-38.7, 170.9, 19_500_000.0), (0.0, 0.0, 20_000.0)] {
        let mut app = map_over(lat, lon, width_m);
        open_places(&mut app, "no-ring", &[LISBON]);
        assert_eq!(rings(&mut app), 0, "{width_m}");
        assert!(words_with(&mut app, ".pos").is_empty(), "{width_m}");
    }
}

// Two points 10 m apart: under 12 points of the screen they are in a ring, above that the
// newest point has its name. In each view there is one name, never two and never none.
#[test]
fn the_ring_gives_way_to_the_name_in_the_same_frame() {
    let mut app = map_over(0.0, 0.0, 2_000.0);
    app.view = View::Map;
    push_at(&mut app, 0.0, 0.0, test_now());
    push_at(&mut app, 0.0, 0.00009, test_now());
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
fn no_fix_wins_over_the_age_of_the_last_point() {
    let mut app = map_over(0.0, 0.0, 100.0);
    app.view = View::Map;
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    let now = test_now();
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
    assert_eq!(words_with(&mut app, "Receiver"), ["Receiver 1, no fix"]);
}

// The newest point lies 30 points left of the name of London: its mark does not reach the
// name of the city, its own name does. London gives way, Paris stays.
#[test]
fn a_city_under_a_name_is_not_drawn() {
    let cities = |app: &mut App| {
        ["London", "Paris"].map(|city| words_with(app, city).iter().any(|word| word == city))
    };
    let mut app = map_over(51.5, -0.1, 3_000_000.0);
    assert_eq!(cities(&mut app), [true, true]);
    let london = box_of(&texts_with(&mut app, &[]), "London");
    let near = egui::pos2(london.left() - 30.0, london.center().y);
    let (lat, lon) = place_at(&mut app, near);
    push_at(&mut app, 50.0, -0.6, test_now());
    push_at(&mut app, lat, lon, test_now());
    assert_eq!(rings(&mut app), 0);
    assert_eq!(cities(&mut app), [false, true]);
}

#[test]
fn a_name_on_satellite_pictures_is_light_on_a_dark_plate() {
    let mut app = map_over(0.0, 0.0, 100.0);
    app.view = View::Map;
    app.ctx.set_theme(egui::Theme::Light);
    app.ground.base = Base::Satellite;
    push_at(&mut app, 0.0, 0.0, test_now());
    let shapes = map_shapes(&mut app);
    let name = shapes.iter().find_map(|shape| match shape {
        egui::Shape::Text(text) if text.galley.text().starts_with("Receiver 1, ") => Some(text),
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
fn the_name_and_the_state_show_at_every_width() {
    for (theme, size) in [
        (egui::Theme::Light, SCREEN),
        (egui::Theme::Dark, egui::vec2(800.0, 500.0)),
        (egui::Theme::Light, egui::vec2(800.0, 500.0)),
        (egui::Theme::Dark, SCREEN),
    ] {
        for (fix, age_s, word) in [
            (true, 0, ""),
            (false, 0, ", no fix"),
            (true, 600, ", no data for 10 min"),
        ] {
            let now = test_now();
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
                // From far the ring has the name of the receiver, near the point its own.
                let exact = [
                    format!("Receiver 1{word}"),
                    format!("Receiver 1, raw{word}"),
                ];
                assert!(exact.contains(&names[0].0), "{width_m}: {}", names[0].0);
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
    let old = test_now().checked_sub(Duration::from_secs(600));
    app.entry_mut().model.tracks.clear(TrackOrigin::PROCESSED);
    let place = ecef(0.0, 0.0, 10.0);
    let point = TrackPoint::new(None, place, SolutionKind::Single);
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::PROCESSED, point, old.expect("a clock"));
    assert_eq!(said(&mut app, "live"), 1);
    assert_eq!(said(&mut app, "no data for 10 min"), 1);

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
fn names_and_rings_stay_within_their_vertices() {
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
    open_places(&mut app, "nine-names", &places);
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

/// The latitude and longitude (deg) that the view of `app` shows at `at`.
fn place_at(app: &mut App, at: egui::Pos2) -> (f64, f64) {
    let place = map_projection(app).ground_at(at).expect("on the Earth");
    (
        place.latitude_rad().to_degrees(),
        place.longitude_rad().to_degrees(),
    )
}

/// The texts on the map of one frame of `app` with `events`, each with its box.
fn texts_with(app: &mut App, events: &[egui::Event]) -> Vec<(String, egui::Rect)> {
    clipped_of(app, SCREEN, events.to_vec());
    let texts = placed_texts(&clipped_of(app, SCREEN, events.to_vec()));
    let map = map_projection(app).rect();
    texts
        .into_iter()
        .filter(|(_, rect, _)| map.contains(rect.center()))
        .map(|(text, rect, _)| (text, rect))
        .collect()
}

/// The box of the first text of `texts` that holds `part`.
fn box_of(texts: &[(String, egui::Rect)], part: &str) -> egui::Rect {
    let found = texts.iter().find(|(text, _)| text.contains(part));
    found.unwrap_or_else(|| panic!("no {part}: {texts:?}")).1
}

/// Opens a file whose point is at `at` on the screen, where its name would stand on
/// `target` if `target` were free, and asserts that the name is drawn beside it.
fn gives_way(app: &mut App, at: egui::Pos2, target: egui::Rect, events: &[egui::Event]) {
    let (lat, lon) = place_at(app, at);
    let case = format!("way-{:.0}-{:.0}", at.x, at.y);
    open_places(app, &case, &[("a.pos", lat, lon)]);
    let name = box_of(&texts_with(app, events), "a.pos");
    assert!(!name.intersects(target), "{name:?} {target:?}");
}

/// The same for a point left of `target`, level with its middle.
fn gives_way_left_of(app: &mut App, target: egui::Rect, events: &[egui::Event]) {
    let at = egui::pos2(target.left() - 4.0, target.center().y);
    gives_way(app, at, target, events);
}

/// A window on the view Map, `width_m` wide around latitude and longitude 0, after a
/// first frame.
fn drawn_map(width_m: f64) -> App {
    let mut app = map_over(0.0, 0.0, width_m);
    map_frame(&mut app, Vec::new());
    app
}

#[test]
fn a_name_gives_way_to_the_scale_bar() {
    let mut app = drawn_map(6_000_000.0);
    let map = map_projection(&app).rect();
    let texts = texts_with(&mut app, &[]);
    let scale = texts.iter().find(|(text, rect)| {
        text.ends_with(" km")
            && rect.right() < map.center().x
            && rect.bottom() > map.bottom() - 40.0
    });
    let scale = scale.expect("the scale").1;
    gives_way_left_of(&mut app, scale, &[]);
}

#[test]
fn a_name_gives_way_to_the_source_of_the_built_in_map() {
    let mut app = drawn_map(6_000_000.0);
    let source = box_of(&texts_with(&mut app, &[]), "Natural Earth");
    gives_way_left_of(&mut app, source, &[]);
}

#[test]
fn a_name_gives_way_to_the_attribution() {
    let mut app = drawn_map(200_000.0);
    app.ground.base = Base::Satellite;
    fill_app(&mut app, SCREEN);
    let link = box_of(&texts_with(&mut app, &[]), "Powered by");
    gives_way_left_of(&mut app, link, &[]);
}

#[test]
fn a_name_gives_way_to_the_line_about_the_map_service() {
    let mut app = drawn_map(2_000_000.0);
    app.ground.base = Base::Satellite;
    map_frame(&mut app, Vec::new());
    let none = |_: &_, _| Answer::NoAnswer;
    while app.pictures.serve(Instant::now(), none).is_some() {}
    let line = box_of(&texts_with(&mut app, &[]), "map service");
    gives_way_left_of(&mut app, line, &[]);
}

#[test]
fn a_name_gives_way_to_the_place_of_the_pointer() {
    let mut app = drawn_map(6_000_000.0);
    let without = texts_with(&mut app, &[]);
    let pointer = map_projection(&app).rect().center();
    let events = [egui::Event::PointerMoved(pointer)];
    let mut texts = texts_with(&mut app, &events);
    texts.retain(|(text, _)| !without.iter().any(|(other, _)| other == text));
    assert_eq!(texts.len(), 1, "{texts:?}");
    // A little over the line, so that the name stays clear of the source under it.
    let line = texts[0].1;
    let at = egui::pos2(line.left() - 4.0, line.top() - 4.0);
    gives_way(&mut app, at, line, &events);
}

// The receiver has two points far apart, so the newest one has a mark and a name. A
// file left of the mark would put its name on it.
#[test]
fn a_name_gives_way_to_the_newest_mark() {
    let mut app = drawn_map(100.0);
    let mark = map_projection(&app).rect().center();
    for at in [mark - egui::vec2(0.0, 120.0), mark] {
        let (lat, lon) = place_at(&mut app, at);
        push_at(&mut app, lat, lon, test_now());
    }
    let target = egui::Rect::from_center_size(mark, egui::Vec2::splat(18.0));
    gives_way(&mut app, mark - egui::vec2(44.0, 0.0), target, &[]);
}

// Two files 40 points apart: the name of the first one would stand on the ring of the
// second one.
#[test]
fn a_name_gives_way_to_the_ring_of_another_thing() {
    let mut app = drawn_map(2_000_000.0);
    let first = map_projection(&app).rect().center();
    let second = first + egui::vec2(40.0, 0.0);
    let places = [first, second].map(|at| place_at(&mut app, at));
    let files = [
        ("a.pos", places[0].0, places[0].1),
        ("b.pos", places[1].0, places[1].1),
    ];
    open_places(&mut app, "ring", &files);
    assert_eq!(rings(&mut app), 2);
    let ring = egui::Rect::from_center_size(second, egui::Vec2::splat(18.0));
    let name = box_of(&texts_with(&mut app, &[]), "a.pos");
    assert!(!name.intersects(ring), "{name:?}");
}

// Two files 15 points apart share a ring: it stands at the first one, and the mark of
// the first one is drawn over that of the second.
#[test]
fn the_ring_of_a_group_stands_at_its_first_thing() {
    let mut app = drawn_map(2_000_000.0);
    let first = map_projection(&app).rect().center();
    let second = first + egui::vec2(15.0, 0.0);
    let places = [first, second].map(|at| place_at(&mut app, at));
    let files = [
        ("a.pos", places[0].0, places[0].1),
        ("b.pos", places[1].0, places[1].1),
    ];
    open_places(&mut app, "group", &files);
    let shapes = map_shapes(&mut app);
    let ring = shapes.iter().find_map(|shape| match shape {
        egui::Shape::Circle(circle) if circle.radius == 9.0 => Some(circle.center),
        _ => None,
    });
    let ring = ring.expect("a ring");
    assert!(ring.distance(first) < 1.0, "{ring:?} {first:?}");
    let last_at = |at: egui::Pos2| {
        shapes.iter().rposition(|shape| {
            let area = shape.visual_bounding_rect();
            !matches!(shape, egui::Shape::Text(_))
                && area.width() < 16.0
                && area.center().distance(at) < 1.0
        })
    };
    let (over, under) = (last_at(first), last_at(second));
    assert!(under.is_some() && over > under, "{over:?} {under:?}");
}

// The receiver is named before the files and the files in the order of the list, so the
// count of the rest drops the last files.
#[test]
fn a_ring_names_the_receiver_first_and_the_files_in_list_order() {
    let mut app = map_over(0.0, 0.0, 100.0);
    push_at(&mut app, 0.0, 0.0, test_now());
    let files = ["a.pos", "b.pos", "c.pos", "d.pos"].map(|name| (name, 0.0, 0.0));
    open_places(&mut app, "order", &files);
    assert_eq!(
        words_with(&mut app, ".pos"),
        ["Receiver 1, not connected\na.pos\nb.pos\n+ 2 more"]
    );
}

// Without a connection both positions say so. Their marks are far apart, so each has
// its own name with its state.
#[test]
fn each_of_two_names_says_its_state() {
    let mut app = map_over(0.0, 0.0, 100.0);
    push_at(&mut app, 0.0, 0.0, test_now());
    let point = TrackPoint::new(None, ecef(0.0, 3e-4, 0.0), SolutionKind::Single);
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::PROCESSED, point, test_now());
    let mut names = words_with(&mut app, "Receiver 1, ");
    names.sort();
    assert_eq!(
        names,
        [
            "Receiver 1, processed, not connected",
            "Receiver 1, raw, not connected"
        ]
    );
    // Raw is at the middle, Processed 33 m east of it: each name stands at its mark.
    let texts = map_texts_at(&mut app, SCREEN, 100.0);
    let left_of = |of: &str| {
        let name = format!("Receiver 1, {of}, not connected");
        let found = texts.iter().find(|(text, _)| *text == name);
        found.expect("a name").1.left()
    };
    assert!(left_of("raw") < left_of("processed"));

    // At one place the mark of Raw lies over that of Processed.
    let mut app = map_over(0.0, 0.0, 100.0);
    push_at(&mut app, 0.0, 0.0, test_now());
    let point = TrackPoint::new(None, ecef(0.0, 0.0, 0.0), SolutionKind::Single);
    app.entry_mut()
        .model
        .tracks
        .push(TrackOrigin::PROCESSED, point, test_now());
    let shapes = map_shapes(&mut app);
    let circle = shapes
        .iter()
        .rposition(|shape| matches!(shape, egui::Shape::Circle(c) if c.fill == STALE_COLOR));
    let diamond = shapes.iter().rposition(|shape| {
        matches!(shape, egui::Shape::Path(p) if p.fill == STALE_COLOR && p.points.len() == 4)
    });
    assert!(circle.expect("a circle") > diamond.expect("a diamond"));
}

/// A window with an open port and one point of the receiver that arrived `age_s` ago.
fn connected_with_point(age_s: u64) -> App {
    let mut app = map_over(0.0, 0.0, 100.0);
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    let at = test_now().checked_sub(Duration::from_secs(age_s));
    push_at(&mut app, 0.0, 0.0, at.expect("a clock"));
    app
}

/// A NAV-PVT without a fix that arrived at `at`.
fn lost_fix(at: Instant) -> Event {
    let mut lost = pvt(3000, 0.0);
    lost.gnss_fix_ok = false;
    Event::Message(Decoded::NavPvt(Box::new(lost)), at)
}

/// The word at the right of the head "Receiver" over the rows of the list.
fn head_word(app: &mut App) -> String {
    let texts = map_texts_at(app, SCREEN, 100.0);
    let head = texts.iter().find(|(text, _)| text == "Receiver 1");
    let head = head.expect("the head").1;
    let beside = |(text, rect): &&(String, egui::Rect)| {
        let level = (rect.center().y - head.center().y).abs() < 4.0;
        level && text != "Receiver 1" && rect.left() > head.right() && rect.left() < 237.0
    };
    let word = texts.iter().find(beside);
    word.expect("a word beside the head").0.clone()
}

#[test]
fn the_head_over_the_rows_says_why_the_receiver_is_not_live() {
    let mut app = connected_with_point(600);
    assert_eq!(head_word(&mut app), "no data for 10 min");
    app.entry_mut().model.apply(lost_fix(test_now()));
    assert_eq!(head_word(&mut app), "no fix");

    let mut app = map_over(0.0, 0.0, 100.0);
    app.entry_mut()
        .model
        .begin_connect("/dev/x", TagIssuer::default(), &[]);
    app.entry_mut().model.apply(Event::Opened);
    assert_eq!(head_word(&mut app), "waiting");
}

#[test]
fn an_old_nav_pvt_without_a_fix_says_nothing() {
    let mut app = connected_with_point(0);
    let now = test_now();
    let old = now.checked_sub(Duration::from_secs(10)).expect("a clock");
    app.entry_mut().model.apply(lost_fix(old));
    assert_eq!(
        app.entry().model.position_states(false, now).raw,
        PositionState::Live
    );
    app.entry_mut().model.apply(lost_fix(now));
    assert_eq!(
        app.entry().model.position_states(false, now).raw,
        PositionState::NoFix
    );
}

// The receiver stays live while rtklib2 has no solution, then its session stops.
#[test]
fn the_row_of_rtklib2_says_no_solution_and_stopped() {
    let mut app = window_with_two_tracks();
    app.view = View::Map;
    let mut lost = update(
        1,
        vec![failed(
            3.0,
            rtklib2_core::Error::TooFewSatellites { used: 3 },
        )],
        test_now(),
    );
    lost.store = gps_store();
    app.entry_mut().model.apply(Event::Spp(lost));
    assert_eq!(said(&mut app, "no solution"), 1);
    let error = rtklib2_core::ephemeris::LiveNavigationError::InvalidTime;
    let stopped = vec![rtklib2_stream::session::SessionEvent::Stopped { error }];
    app.entry_mut()
        .model
        .apply(Event::Spp(update(1, stopped, test_now())));
    assert_eq!(said(&mut app, "stopped"), 1);
}

/// A second receiver with one reported position at each of the two cities; the first
/// one is selected.
fn two_cities() -> App {
    let mut app = map_over(4.0, 2.0, 19_500_000.0);
    let first = app.entry().id();
    let second = app.receivers.add_selected();
    app.receivers.select(first);
    for (id, (_, lat, lon)) in [(first, LISBON), (second, CAPE_TOWN)] {
        let place = Geodetic::from_raw([lat.to_radians(), lon.to_radians(), 0.0]);
        let place = geodetic_to_ecef(&place).into_array();
        let point = TrackPoint::new(None, place, SolutionKind::Single);
        app.receivers.select(id);
        let tracks = &mut app.entry_mut().model.tracks;
        tracks.push(TrackOrigin::Raw(id), point, test_now());
    }
    app.receivers.select(first);
    app
}

#[test]
fn two_receivers_have_two_rings_and_their_own_names() {
    let mut app = two_cities();
    assert_eq!(rings(&mut app), 2);
    assert_eq!(
        words_with(&mut app, "Receiver"),
        ["Receiver 1, not connected", "Receiver 2, not connected"]
    );
}

#[test]
fn go_to_receiver_and_follow_take_the_selected_one() {
    let mut app = two_cities();
    let first = app.entry().id();
    let second = app.receivers.iter().nth(1).expect("two").id();
    let at = |app: &App, (_, lat, lon): (&str, f64, f64)| {
        let camera = camera_of(app);
        (camera.lat.to_degrees() - lat).abs() < 1e-6 && (camera.lon.to_degrees() - lon).abs() < 1e-6
    };
    app.receivers.select(second);
    map_frame(&mut app, Vec::new());
    press(&mut app, "Go to receiver");
    assert!(at(&app, CAPE_TOWN), "{:?}", camera_of(&app));
    press(&mut app, "Follow");
    app.receivers.select(first);
    map_frame(&mut app, Vec::new());
    map_frame(&mut app, Vec::new());
    assert!(at(&app, LISBON), "{:?}", camera_of(&app));
}

#[test]
fn the_selected_receiver_has_the_first_name_of_its_ring() {
    let mut app = map_over(38.7, -9.1, 2_000_000.0);
    let mut ids = vec![app.entry().id()];
    for _ in 0..4 {
        ids.push(app.receivers.add_selected());
    }
    let (_, lat, lon) = LISBON;
    let place = Geodetic::from_raw([lat.to_radians(), lon.to_radians(), 0.0]);
    let place = geodetic_to_ecef(&place).into_array();
    for &id in &ids {
        let point = TrackPoint::new(None, place, SolutionKind::Single);
        app.receivers.select(id);
        let tracks = &mut app.entry_mut().model.tracks;
        tracks.push(TrackOrigin::Raw(id), point, test_now());
    }
    assert_eq!(rings(&mut app), 1);
    let said = [5, 1, 2].map(|number| format!("Receiver {number}, not connected"));
    let said = format!("{}\n+ 2 more", said.join("\n"));
    assert_eq!(words_with(&mut app, "Receiver"), [said]);
}
