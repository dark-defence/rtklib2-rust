//! Tests of the tracks with times of a KML file in the window. The files are made up.

use rtklib2_core::time::Time;

use super::*;
use crate::layers::Shown;
use crate::map::shapes::Prepared;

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

fn parts(app: &App) -> Vec<(String, crate::layers::Mark)> {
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
