//! Tests of the tracks with times of a KML file in the window. The files are made up.

use rtklib2_core::time::Time;

use super::states::{assert_not_cut, placed};
use super::*;
use crate::layers::{Mark, Shown};
use crate::map::shapes::Prepared;
use crate::panels::kind_color;

/// The time of the first point of the made-up tracks, and the GPS week and second that
/// it is: GPS time was 15 s ahead of UTC on that day (IERS Bulletin C).
const START: (&str, i32, f64) = ("2010-05-28T02:02:09", 1585, 439_344.0);

/// A `Placemark` with a `gx:Track` named `name`: one point for each of `seconds` after
/// [`START`], on a way east at the latitude `lat`, one thousandth of a degree apart.
fn track_of(name: &str, lat: f64, seconds: &[u32]) -> String {
    let whens: String = seconds
        .iter()
        .map(|s| format!("<when>2010-05-28T02:02:{:02}Z</when>", 9 + s))
        .collect();
    let coords: String = (0..seconds.len())
        .map(|i| {
            let lon = LON - 0.0015 + i as f64 * 0.001;
            format!("<gx:coord>{lon:.9} {lat:.9} 100</gx:coord>")
        })
        .collect();
    let name = match name {
        "" => String::new(),
        name => format!("<name>{name}</name>"),
    };
    format!("<Placemark>{name}<gx:Track xmlns:gx=\"g\">{whens}{coords}</gx:Track></Placemark>")
}

/// `count` tracks without a name, one below the other.
fn many(count: usize) -> String {
    let lat = |i: usize| LAT - 0.001 + i as f64 * 0.000_05;
    (0..count).map(|i| track_of("", lat(i), &[0, 1])).collect()
}

/// The tracks that the map shows.
fn shown(app: &App) -> Vec<Shown<'_>> {
    let tracks = &app.entry().model.tracks;
    app.layers.shown(tracks, &app.files, true, true)
}

fn parts(app: &App) -> Vec<(String, Mark)> {
    let parts = shown(app)
        .into_iter()
        .filter(|one| matches!(one.track.origin(), TrackOrigin::Part { .. }));
    parts.map(|one| (one.name.to_owned(), one.mark)).collect()
}

fn prepared(app: &App) -> &Prepared {
    app.files.kml_files().next().expect("a file").prepared()
}

#[test]
fn a_track_keeps_its_times_and_lies_on_the_ellipsoid() {
    let body = track_of("walk", LAT, &[0, 1, 2, 3]);
    let app = kml_app("track-points", &[("a.kml", body)]);
    let file = app.files.kml_files().next().expect("a file");
    let [track] = file.tracks() else {
        panic!("one track");
    };
    assert_eq!(app.files.points(), 4);
    for (i, point) in track.points().enumerate() {
        let time = Time::from_gps_week(START.1, START.2 + i as f64).expect("a time");
        assert_eq!(point.time().expect("a time") - time, 0.0);
        let lon = LON - 0.0015 + i as f64 * 0.001;
        let place = Geodetic::from_raw([LAT.to_radians(), lon.to_radians(), 0.0]);
        let place = geodetic_to_ecef(&place).into_array();
        for (made, wanted) in point.ecef().into_iter().zip(place) {
            assert!((made - wanted).abs() < 1e-6, "{made} {wanted}");
        }
        assert_eq!(point.kind(), SolutionKind::Other);
    }
    assert_eq!(track.len(), 4);
}

/// The number of points of each line of a track that a frame draws, longest first.
fn lines(app: &mut App) -> Vec<usize> {
    let mut lines: Vec<usize> = shapes(app)
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if path.stroke.width == 4.5 => Some(path.points.len()),
            _ => None,
        })
        .collect();
    lines.sort_by_key(|&points| std::cmp::Reverse(points));
    lines
}

// A step longer than 5.5 times the one before breaks the line.
#[test]
fn a_long_stop_breaks_the_line_of_a_track() {
    for (seconds, wanted) in [([0, 1, 2, 8], [3]), ([0, 1, 2, 7], [4])] {
        let body = track_of("walk", LAT, &seconds);
        let mut app = kml_app("track-gap", &[("a.kml", body)]);
        assert_eq!(lines(&mut app), wanted, "{seconds:?}");
    }
}

#[test]
fn the_parts_of_a_multi_track_are_one_track_with_one_row() {
    let part = |second: u32| {
        format!(
            "<gx:Track><when>2010-05-28T02:02:{second:02}Z</when>\
             <gx:coord>8.5 47.4</gx:coord></gx:Track>"
        )
    };
    let body = format!(
        "<Placemark><name>two</name><gx:MultiTrack xmlns:gx=\"g\">{}{}\
         </gx:MultiTrack></Placemark>",
        part(10),
        part(11)
    );
    let mut app = kml_app("multi-track", &[("a.kml", body)]);
    let text = window_text(&mut app);
    assert!(text.contains("two") && text.contains("2 points"), "{text}");
    assert_eq!(parts(&app).len(), 1);
    assert_eq!(shown(&app)[0].track.len(), 2);
}

#[test]
fn twenty_tracks_get_rows_and_the_others_stay_lines() {
    let cases = [
        (20, None, None),
        (
            21,
            Some("1 more track"),
            Some("1 more track is shown as a line."),
        ),
        (
            32,
            Some("12 more tracks"),
            Some("12 more tracks are shown as lines."),
        ),
    ];
    for (count, row, note) in cases {
        let mut app = kml_app("twenty", &[("a.kml", many(count))]);
        let drawn = shapes(&mut app);
        assert_eq!(parts(&app).len(), 20, "{count}");
        let notes: Vec<&str> = prepared(&app).notes.iter().map(String::as_str).collect();
        assert_eq!(notes, note.into_iter().collect::<Vec<_>>());
        let edges = |width: f32| {
            let edge = |shape: &&Shape| matches!(shape, Shape::Path(p) if p.stroke.width == width);
            drawn.iter().filter(edge).count()
        };
        assert_eq!((edges(4.5), edges(3.5)), (20, count - 20), "{count}");
        app.ctx.enable_accesskit();
        tall_frame(&mut app, Vec::new());
        spoken_tall(&mut app, "Show Track 20 of a.kml");
        if let Some(row) = row {
            spoken_tall(&mut app, &format!("Show {row} of a.kml"));
        }
    }
}

#[test]
fn a_track_without_times_is_a_line_with_a_note() {
    let body = "<Placemark><name>path</name><gx:Track xmlns:gx=\"g\">\
                <gx:coord>8.4995 47.4</gx:coord><gx:coord>8.5005 47.4</gx:coord>\
                </gx:Track></Placemark>";
    let mut app = kml_app("untimed", &[("a.kml", body.to_owned())]);
    assert!(parts(&app).is_empty());
    assert_eq!(lines(&mut app), Vec::<usize>::new());
    let text = window_text(&mut app);
    assert!(
        text.contains("route") && text.contains("shown as a line."),
        "{text}"
    );
}

#[test]
fn the_box_of_a_track_and_that_of_its_file_take_it_from_the_map() {
    let body = track_of("north", LAT + 0.001, &[0, 1]) + &track_of("south", LAT, &[0, 1]);
    let mut app = kml_app("track-boxes", &[("a.kml", body)]);
    assert_eq!(lines(&mut app), [2, 2]);
    let tick = spoken(&mut app, "Show north of a.kml");
    click(&mut app, tick);
    assert_eq!(lines(&mut app), [2]);
    assert_eq!(parts(&app)[0].0, "south");
    let file = spoken(&mut app, "Show a.kml");
    click(&mut app, file);
    assert_eq!(lines(&mut app), Vec::<usize>::new());
    click(&mut app, file);
    assert_eq!(lines(&mut app), [2]);
}

/// A `.pos` file of `count` points at the height 0, one second apart, on a way east.
fn pos_file(app: &mut App, case: &str, count: usize, step: f64) {
    let folder = folder(case);
    let path = folder.join("way.pos");
    let lines: String = (0..count)
        .map(|i| {
            let (day, hour) = (2 + i / 86_400, i / 3_600 % 24);
            let (minute, second) = (i / 60 % 60, i % 60);
            let lon = LON - 0.0015 + i as f64 * step;
            format!(
                "2026/01/{day:02} {hour:02}:{minute:02}:{second:02}.000 {LAT:.9} {lon:.9} 0.0 5 8\n"
            )
        })
        .collect();
    let head = "%  GPST  latitude(deg) longitude(deg)  height(m)   Q  ns\n";
    std::fs::write(&path, head.to_owned() + &lines).expect("write the file");
    app.open(vec![path]);
    settle(&mut app.files, &app.ctx);
    app.view = View::Map;
}

#[test]
fn a_track_takes_a_free_look_and_leaves_that_of_the_receiver() {
    let mut app = map_window(LAT, LON, 1_000.0);
    app.ground.base = Base::World;
    with_receiver(&mut app);
    shapes(&mut app);
    let receiver = shown(&app)[0].mark;
    pos_file(&mut app, "looks", 2, 0.001);
    let body = track_of("north", LAT + 0.001, &[0, 1]) + &track_of("south", LAT - 0.001, &[0, 1]);
    add(&mut app, "looks", &[("a.kml", body)]);
    shapes(&mut app);
    let looks: Vec<Mark> = shown(&app).iter().map(|one| one.mark).collect();
    assert_eq!(looks.len(), 4);
    assert_eq!(looks[0], receiver);
    for (i, mark) in looks.iter().enumerate() {
        assert!(!looks[..i].contains(mark), "{looks:?}");
    }
    let tracks_before = parts(&app);
    let pos = app.files.open_files().next().expect("a file").number();
    app.files.stop(pos);
    shapes(&mut app);
    assert_eq!(parts(&app), tracks_before);
}

#[test]
fn a_removed_file_takes_its_tracks_and_their_drawings_with_it() {
    let body = track_of("walk", LAT, &[0, 1, 2]);
    let mut app = kml_app("remove-tracks", &[("a.kml", body)]);
    shapes(&mut app);
    let origin = shown(&app)[0].track.origin();
    assert_eq!(app.map.marks_of(origin).len(), 3);
    // The file of tracks alone has a place to go to.
    move_away(&mut app);
    double_click(&mut app, "a.kml");
    assert!(near(middle(&app), (LAT, LON)), "{:?}", middle(&app));
    let number = app.files.kml_files().next().expect("a file").number();
    app.files.stop(number);
    shapes(&mut app);
    assert!(shown(&app).is_empty() && app.map.marks_of(origin).is_empty());
    assert!(!window_text(&mut app).contains("walk"));
}

#[test]
fn the_menu_of_a_track_changes_its_look_and_goes_to_it() {
    let body = track_of("walk", LAT, &[0, 1]) + &place(40.0, RED);
    let mut app = kml_app("track-menu", &[("a.kml", body)]);
    let menu = spoken(&mut app, "Menu of walk");
    click(&mut app, menu);
    let text = window_text(&mut app);
    assert!(
        !text.contains("Move up") && !text.contains("Remove"),
        "{text}"
    );
    // The list **Colour** of the view has the same word; the menu is below it.
    let go_to = place_of(&mut app, "Go to");
    let entries = placed(&mut app, SCREEN, Vec::new());
    let colour = entries
        .iter()
        .find(|(text, rect, _)| text == "Colour" && rect.center().y > go_to.y)
        .expect("the entry Colour");
    click(&mut app, colour.1.center());
    shapes(&mut app);
    let cross = place_of(&mut app, "yellow cross");
    click(&mut app, cross);
    shapes(&mut app);
    assert_eq!(parts(&app), [("walk".to_owned(), Mark::Cross)]);
    move_away(&mut app);
    double_click(&mut app, "walk");
    assert!(near(middle(&app), (LAT, LON)), "{:?}", middle(&app));
    move_away(&mut app);
    let menu = spoken(&mut app, "Menu of walk");
    click(&mut app, menu);
    let go_to = place_of(&mut app, "Go to");
    click(&mut app, go_to);
    assert!(near(middle(&app), (LAT, LON)), "{:?}", middle(&app));
}

// The file is one thing: its places and its tracks share one ring and one name.
#[test]
fn a_small_file_with_tracks_has_one_ring_with_the_name_of_the_file() {
    let track = track_of("walk", LAT, &[0, 1]);
    for body in [track.clone(), place(0.3, RED) + &track] {
        let mut app = kml_app("track-ring", &[("plan.kml", body)]);
        shapes(&mut app);
        app.map.camera = map_window(LAT, LON, 500_000.0).map.camera;
        assert_eq!(rings(&mut app), 1);
        let names: Vec<String> = shapes(&mut app)
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Text(t) if t.pos.x > 250.0 => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(names.iter().any(|name| name == "plan.kml"), "{names:?}");
        assert!(!names.iter().any(|name| name.contains("walk")), "{names:?}");
    }
}

#[test]
fn by_solution_type_a_track_has_the_colour_of_other() {
    let body = track_of("walk", LAT, &[0, 1]);
    let mut app = kml_app("track-type", &[("a.kml", body)]);
    app.ctx.set_theme(egui::Theme::Dark);
    for choice in ["by track", "by solution type"] {
        let at = place_of(&mut app, choice);
        click(&mut app, at);
    }
    let other = kind_color(SolutionKind::Other, true);
    let drawn = shapes(&mut app);
    let marks = drawn
        .iter()
        .filter(|shape| matches!(shape, Shape::Circle(c) if c.radius == 3.5 && c.fill == other));
    assert_eq!(marks.count(), 2);
    assert!(app.map.legend.is_some());
    assert!(window_text(&mut app).contains("other"));
}

#[test]
fn twenty_rows_of_tracks_fit_the_small_window_and_the_list_scrolls() {
    let size = egui::vec2(800.0, 500.0);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let name = "a track with a very long name indeed, and then some";
        let body: String = (0..20)
            .map(|i| track_of(&format!("{i} {name}"), LAT, &[0, 1]))
            .collect();
        let mut app = kml_app("track-rows", &[("a.kml", body)]);
        app.ctx.set_theme(theme);
        for _ in 0..3 {
            placed(&mut app, size, Vec::new());
        }
        let mut seen = 0;
        for _ in 0..100 {
            let wheel = vec![
                egui::Event::PointerMoved(egui::pos2(100.0, 300.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -100.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: egui::Modifiers::NONE,
                },
            ];
            let texts = placed(&mut app, size, wheel);
            seen += texts
                .iter()
                .filter(|(text, rect, clip)| text.starts_with("19 ") && clip.contains_rect(*rect))
                .count();
            assert_not_cut(&mut app, size);
        }
        assert!(seen > 0, "{theme:?}");
    }
}

#[test]
fn a_long_track_is_thinned_as_that_of_a_pos_file() {
    const COUNT: usize = 100_000;
    const STEP: f64 = 2e-8;
    let marks = |app: &mut App| {
        shapes(app);
        let origin = shown(app)[0].track.origin();
        app.map.marks_of(origin)
    };
    let mut app = map_window(LAT, LON, 1_000.0);
    app.ground.base = Base::World;
    pos_file(&mut app, "long-pos", COUNT, STEP);
    let of_pos = marks(&mut app);
    let whens: String = (0..COUNT)
        .map(|i| {
            let (day, hour) = (2 + i / 86_400, i / 3_600 % 24);
            let (minute, second) = (i / 60 % 60, i % 60);
            format!("<when>2026-01-{day:02}T{hour:02}:{minute:02}:{second:02}Z</when>")
        })
        .collect();
    let coords: String = (0..COUNT)
        .map(|i| {
            let lon = LON - 0.0015 + i as f64 * STEP;
            format!("<gx:coord>{lon:.9} {LAT:.9}</gx:coord>")
        })
        .collect();
    let body =
        format!("<Placemark><gx:Track xmlns:gx=\"g\">{whens}{coords}</gx:Track></Placemark>");
    let mut app = kml_app("long-kml", &[("a.kml", body)]);
    let of_kml = marks(&mut app);
    assert!(!of_kml.is_empty() && of_kml.len() < COUNT / 10);
    assert_eq!(of_kml, of_pos);
}
