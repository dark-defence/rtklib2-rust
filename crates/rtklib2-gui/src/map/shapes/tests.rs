//! The files are built here from made-up places and read by the reader of the program.
//! Expected values come from distances on the WGS84 ellipsoid and counts of pieces by
//! hand.

use super::*;
use crate::kml::{COORDINATES_MAX, read};

/// The made-up file with `body` inside its root.
fn kml_file(body: &str) -> KmlFile {
    let text = format!(
        "<kml xmlns=\"http://www.opengis.net/kml/2.2\" \
         xmlns:gx=\"http://www.google.com/kml/ext/2.2\">{body}</kml>"
    );
    match read(text.into_bytes(), COORDINATES_MAX, &Progress::default()) {
        Ok(file) => file,
        Err(failure) => panic!("not read: {failure:?}"),
    }
}

fn prepared(body: &str) -> Prepared {
    match prepare(kml_file(body), &Progress::default()) {
        Ok(prepared) => prepared,
        Err(failure) => panic!("not prepared: {failure:?}"),
    }
}

fn placemark(inside: &str) -> String {
    format!("<Placemark>{inside}</Placemark>")
}

fn tuples(places: &[[f64; 2]]) -> String {
    let tuples: Vec<_> = places.iter().map(|[x, y]| format!("{x},{y}")).collect();
    tuples.join(" ")
}

fn point(at: [f64; 2]) -> String {
    format!(
        "<Point><coordinates>{}</coordinates></Point>",
        tuples(&[at])
    )
}

fn line_string(places: &[[f64; 2]]) -> String {
    format!(
        "<LineString><coordinates>{}</coordinates></LineString>",
        tuples(places)
    )
}

fn boundary(kind: &str, places: &[[f64; 2]]) -> String {
    let places = tuples(places);
    format!(
        "<{kind}BoundaryIs><LinearRing><coordinates>{places}</coordinates></LinearRing></{kind}BoundaryIs>"
    )
}

fn polygon(outer: &[[f64; 2]], holes: &[&[[f64; 2]]]) -> String {
    let holes: String = holes.iter().map(|h| boundary("inner", h)).collect();
    format!("<Polygon>{}{holes}</Polygon>", boundary("outer", outer))
}

/// A `gx:Track` of the places, a second apart.
fn track(places: &[[f64; 2]]) -> String {
    let whens: String = (0..places.len())
        .map(|i| format!("<when>2026-05-03T10:00:{i:02}Z</when>"))
        .collect();
    let coords: String = places
        .iter()
        .map(|[x, y]| format!("<gx:coord>{x} {y}</gx:coord>"))
        .collect();
    format!("<gx:Track>{whens}{coords}</gx:Track>")
}

/// All points that are made of the lines and areas of a file.
fn made(prepared: &Prepared) -> usize {
    let groups = prepared.groups.iter();
    groups
        .flat_map(|g| [&g.places, &g.lines, &g.areas])
        .flat_map(|shapes| &shapes.items)
        .map(|item| item.form.points().count())
        .sum()
}

/// `count` lines around the equator, each of three arcs of 120 degrees.
fn long_lines(count: usize) -> String {
    let around = [[0.0, 0.0], [120.0, 0.0], [240.0, 0.0], [360.0, 0.0]];
    placemark(&line_string(&around)).repeat(count)
}

// An arc of 120 degrees is 13,358.3 km long. At 1 km 60 lines have 2,404,680 points,
// so the piece is 4 km: 60 times 1 and 3 times 3,340 points. 120 lines need 8 km:
// 120 times 1 and 3 times 1,670.
#[test]
fn long_lines_get_longer_pieces_and_a_note_above_4_km() {
    for (count, points, noted) in [(60, 601_260, false), (120, 601_320, true)] {
        let prepared = prepared(&long_lines(count));
        assert_eq!(made(&prepared), points, "{count}");
        assert_eq!(
            prepared.notes.iter().any(|n| n == LONG_LINES_TEXT),
            noted,
            "{count}"
        );
    }
}

/// A ring whose longitude goes to and fro between 90 W and 90 E, its latitude by
/// steps of 0.0005 degrees.
fn zigzag_ring(places: u32) -> String {
    let ring: Vec<_> = (0..places)
        .map(|i| {
            [
                if i % 2 == 0 { -90.0 } else { 90.0 },
                f64::from(i) / 2_000.0,
            ]
        })
        .collect();
    placemark(&polygon(&ring, &[]))
}

// A side of 180 degrees of longitude has 180 points at any length of a piece. 5,500
// sides are 990,000 points, at pieces of 128 km; 5,556 sides are 1,000,080.
#[test]
fn a_file_that_needs_pieces_over_128_km_is_refused() {
    let prepared = prepared(&zigzag_ring(5_500));
    assert_eq!(made(&prepared), 990_000);
    for places in [5_556, 100_000] {
        let result = prepare(kml_file(&zigzag_ring(places)), &Progress::default());
        assert_eq!(result.err(), Some(message(TOO_LONG_TEXT)), "{places}");
    }
}

#[test]
fn a_cancelled_file_is_not_prepared() {
    let progress = Progress::default();
    progress.cancel();
    let result = prepare(kml_file(&placemark(&point([1.0, 2.0]))), &progress);
    assert_eq!(result.err(), Some(Failure::Cancelled));
}

#[test]
fn the_shapes_beside_folders_are_told_from_a_folder_without_name() {
    let inside = placemark(&point([1.0, 2.0]));
    let prepared = prepared(&format!(
        "<Folder>{inside}<Folder>{inside}</Folder><Folder><name>b</name>{inside}</Folder></Folder>"
    ));
    let beside: Vec<_> = prepared
        .groups
        .iter()
        .map(|g| (g.beside, g.name.as_deref()))
        .collect();
    assert_eq!(beside, [(true, None), (false, None), (false, Some("b"))]);
}

// The kinds of a group stand apart, and each knows where its points are: the place at
// (0, 0) is at the equatorial radius on the x axis.
#[test]
fn each_kind_of_shape_is_apart_with_its_corners() {
    let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let name = "n".repeat(60);
    let prepared = prepared(&format!(
        "{}{}{}",
        placemark(&format!("<name>{name}</name>{}", point([0.0, 0.0]))),
        placemark(&line_string(&[[0.0, 0.0], [1.0, 0.0]])),
        placemark(&polygon(&square, &[])),
    ));
    let group = &prepared.groups[0];
    let lengths = [&group.places, &group.lines, &group.areas].map(Shapes::len);
    assert_eq!(lengths, [1, 1, 1]);
    let corners = group.places.corners().expect("one place");
    assert_eq!(corners, [[RE_WGS84, 0.0, 0.0]; 2]);
    let short = format!("{}...", "n".repeat(40));
    assert_eq!(group.places.items[0].name.as_deref(), Some(short.as_str()));
}

#[test]
fn a_track_is_a_line_and_a_track_of_one_place_a_dot() {
    let two = placemark(&format!(
        "<name>walk</name>{}",
        track(&[[0.0, 0.0], [0.001, 0.0]])
    ));
    let one = placemark(&format!(
        "<visibility>0</visibility>{}",
        track(&[[1.0, 2.0]])
    ));
    let prepared = prepared(&format!("{two}{one}"));
    assert!(prepared.groups.is_empty());
    let tracks = &prepared.tracks;
    assert_eq!(tracks.len(), 2);
    assert_eq!((tracks[0].points, tracks[1].points), (2, 1));
    assert_eq!((tracks[0].hidden, tracks[1].hidden), (false, true));
    assert_eq!(tracks[0].name.as_deref(), Some("walk"));
    assert!(matches!(tracks[0].shapes.items[0].form, Form::Line(_)));
    assert!(matches!(tracks[1].shapes.items[0].form, Form::Dot(_)));
}
