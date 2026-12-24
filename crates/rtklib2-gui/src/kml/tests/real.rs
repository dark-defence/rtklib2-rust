//! Tests on files that other programs wrote: ten of `libkml` and one of `pos2kml`, under
//! `testdata/kml/` (`testdata/reference/commands.txt`, section 56). Expected values come
//! from the text of the files, and for `pos2kml` from the solution file that it read.

use std::io::Cursor;

use super::*;
use crate::kmz::{TEXT_BYTES_MAX, main_file};

const GE_POINT: &[u8] = include_bytes!("../../../../../testdata/kml/libkml/ge-point.kml");
const GNIS: &[u8] = include_bytes!("../../../../../testdata/kml/libkml/gnis-ak-first-101.kml");
const SAMPLES: &[u8] = include_bytes!("../../../../../testdata/kml/libkml/kmlsamples.kml");
const BAD_COORDINATES: &[u8] = include_bytes!("../../../../../testdata/kml/libkml/badcoords.kml");
const OLD_SCHEMA: &[u8] =
    include_bytes!("../../../../../testdata/kml/libkml/old_schema_example.kml");
const BILLION: &[u8] = include_bytes!("../../../../../testdata/kml/libkml/billion.kml");
const NESTED: &[u8] = include_bytes!("../../../../../testdata/kml/libkml/100_nested_folders.kml");
const BAD_PK: &[u8] = include_bytes!("../../../../../testdata/kml/libkml/bad-pk-data.kmz");
const MULTI: &[u8] = include_bytes!("../../../../../testdata/kml/libkml/multikml-nodoc.kmz");
const NO_KML: &[u8] = include_bytes!("../../../../../testdata/kml/libkml/nokml.kmz");
const POS2KML: &[u8] = include_bytes!("../../../../../testdata/kml/pos_form_llh.kml");
const SOLUTION: &str = include_str!("../../../../../testdata/reference/pos_form_llh.pos");

fn whole(bytes: &[u8]) -> KmlFile {
    let read = read_text(bytes.to_vec(), COORDINATES_MAX, &Progress::default());
    read.unwrap_or_else(|failure| panic!("not read: {failure:?}"))
}

fn unpacked(bytes: &[u8]) -> Result<Unpacked, Failure> {
    let mut source = Cursor::new(bytes);
    main_file(&mut source, TEXT_BYTES_MAX, &Progress::default())
}

/// Name, whether it holds the shapes beside folders, number of shapes, hidden.
fn groups_of(file: &KmlFile) -> Vec<(Option<&str>, bool, usize, bool)> {
    file.groups
        .iter()
        .map(|g| (g.name.as_deref(), g.beside, g.shapes.len(), g.hidden))
        .collect()
}

#[test]
fn a_place_saved_by_google_earth() {
    let file = whole(GE_POINT);
    assert_eq!(groups_of(&file), [(None, true, 1, false)]);
    let shape = shapes(&file)[0];
    assert!(shape.geometry == Geometry::Place([12.487995, 47.969918]));
    assert_eq!(shape.name.as_deref(), Some("Point"));
    assert_eq!(shape.look.icon, None);
    assert!(file.notes.is_empty());
}

#[test]
fn many_places_with_shared_styles() {
    let file = whole(GNIS);
    let shapes = shapes(&file);
    assert_eq!((file.groups.len(), shapes.len()), (1, 101));
    assert!(file.notes.is_empty());
    assert!(shapes.iter().all(|s| s.name.is_some()));
    let mut colors: Vec<_> = shapes.iter().map(|s| s.look.icon).collect();
    colors.sort_unstable();
    colors.dedup();
    assert_eq!(colors.len(), 23);
    let (first, last) = (shapes[0], shapes[100]);
    assert_eq!(first.name.as_deref(), Some("Pacific Ocean"));
    assert_eq!(first.look.icon, Some([127, 0, 143, 255]));
    assert!(first.geometry == Geometry::Place([-123.8447222, 39.3102778]));
    assert_eq!(last.name.as_deref(), Some("North Fork Bonanza Creek"));
    assert!(last.geometry == Geometry::Place([-150.6655556, 66.6622222]));
    let purple = shapes
        .iter()
        .filter(|s| s.look.icon == Some([111, 0, 159, 255]));
    assert_eq!(purple.count(), 16);
}

#[test]
fn folders_hidden_shapes_and_pictures_of_the_samples() {
    let file = whole(SAMPLES);
    assert_eq!(
        groups_of(&file),
        [
            (Some("Placemarks"), false, 3, false),
            (Some("Styles and Markup"), false, 1, true),
            (Some("Paths"), false, 6, true),
            (Some("Polygons"), false, 9, true),
        ]
    );
    assert_eq!(
        file.notes,
        [
            "Not shown: 1 picture over the ground, 7 pictures over the screen",
            HEIGHTS_TEXT,
            "2 shapes that the file hides are shown.",
        ]
    );
    assert_eq!(file.coordinates, 182);
}

#[test]
fn lines_and_areas_of_the_samples() {
    let file = whole(SAMPLES);
    let lines: Vec<(usize, Look)> = shapes(&file)
        .iter()
        .filter_map(|s| match &s.geometry {
            Geometry::Line(places) => Some((places.len(), s.look)),
            _ => None,
        })
        .collect();
    let counts: Vec<usize> = lines.iter().map(|line| line.0).collect();
    assert_eq!(counts, [2, 2, 11, 11, 11, 11]);
    for (at, color, width) in [
        (2, [255, 0, 255, 127], 4.0),
        (4, [0, 0, 0, 135], 10.0),
        (5, [255, 0, 0, 255], 1.5),
    ] {
        let look = lines[at].1;
        assert_eq!((look.line, look.width), (Some(color), width), "line {at}");
    }
    let areas: Vec<(&Shape, usize, Vec<usize>)> = shapes(&file)
        .into_iter()
        .filter_map(|s| match &s.geometry {
            Geometry::Area { outer, holes } => {
                Some((s, outer.len(), holes.iter().map(Vec::len).collect()))
            }
            _ => None,
        })
        .collect();
    let outer: Vec<usize> = areas.iter().map(|area| area.1).collect();
    assert_eq!(outer, [21, 18, 23, 24, 5, 4, 4, 8, 8]);
    for (shape, _, holes) in &areas {
        let pentagon = shape.name.as_deref() == Some("The Pentagon");
        assert_eq!(holes, if pentagon { &[5][..] } else { &[] });
    }
    let of = |name| areas.iter().find(|a| a.0.name.as_deref() == Some(name));
    assert!(of("The Pentagon").is_some());
    let building = of("Building 40").expect("Building 40").0;
    assert_eq!(building.look.area, Some([255, 0, 0, 125]));
}

#[test]
fn places_without_blanks_and_a_place_that_a_schema_names() {
    let file = whole(BAD_COORDINATES);
    let line = Geometry::Line(vec![
        [-55.8097, -60.700099],
        [-55.0666, -60.7630997],
        [-54.308998, -60.9776],
        [-54.300701, -61.5102],
    ]);
    assert!(geometries(&file) == [&line]);
    assert_eq!(
        file.notes,
        [
            "Some coordinates have no blanks between the places: every three numbers are read \
             as one place."
        ]
    );
    let file = whole(OLD_SCHEMA);
    assert!(geometries(&file) == [&Geometry::Place([-122.0, 37.0])]);
    assert_eq!(shapes(&file)[0].name.as_deref(), Some("1"));
    assert!(file.notes.is_empty());
}

#[test]
fn a_whole_archive_with_sizes_in_the_extra_field() {
    let found = unpacked(BAD_PK).expect("a KML file");
    assert_eq!((found.text.len(), found.more), (511, 0));
    let file = whole(&found.text);
    let place = [-99.63552068120194, 41.40431737532013];
    assert!(geometries(&file) == [&Geometry::Place(place)]);
    assert_eq!(
        shapes(&file)[0].name.as_deref(),
        Some("Broken Bow Nebraska")
    );
    assert_eq!(file.notes, ["Not shown: 1 style that is not in the file"]);
}

#[test]
fn files_that_are_refused_say_why() {
    let refusal = |bytes: &[u8]| {
        said(read_text(
            bytes.to_vec(),
            COORDINATES_MAX,
            &Progress::default(),
        ))
    };
    assert_eq!(
        refusal(BILLION),
        "The KML file has a document type (DTD), which the program does not read."
    );
    assert_eq!(
        refusal(NESTED),
        "The KML file is nested deeper than 64 levels."
    );
    let found = unpacked(MULTI).expect("a first KML entry");
    assert_eq!((found.text.len(), found.more), (42, 2));
    assert_eq!(refusal(&found.text), "The file is not a KML file.");
    match unpacked(NO_KML) {
        Err(Failure::Message(text)) => assert_eq!(text, "The KMZ file holds no KML file."),
        other => panic!("not refused: {other:?}"),
    }
}

#[test]
fn the_places_of_pos2kml_are_those_of_its_solution_file() {
    // Columns 3, 4 and 6 of each solution line: latitude, longitude, quality.
    let solution: Vec<(LonLat, &str)> = SOLUTION
        .lines()
        .filter(|line| !line.starts_with('%'))
        .map(|line| {
            let column: Vec<&str> = line.split_whitespace().collect();
            let number = |at: usize| column[at].parse().expect("a number");
            ([number(3), number(2)], column[5])
        })
        .collect();
    assert_eq!(solution.len(), 10);
    let file = whole(POS2KML);
    assert!(file.notes.is_empty());
    assert_eq!(
        groups_of(&file),
        [
            (None, true, 2, false),
            (Some("Rover Position"), false, 10, false)
        ]
    );
    let track = &file.groups[0].shapes[0];
    assert_eq!(track.name.as_deref(), Some("Rover Track"));
    assert!(track.geometry == Geometry::Line(solution.iter().map(|s| s.0).collect()));
    assert_eq!(track.look.line, Some([255, 255, 0, 255]));
    let base = &file.groups[0].shapes[1];
    assert_eq!(base.name.as_deref(), Some("Reference Position"));
    assert!(base.geometry == Geometry::Place([139.624302130, 35.132066140]));
    assert_eq!(base.look.icon, None);
    let places = file.groups[1].shapes.iter().zip(&solution);
    for (at, (shape, (place, quality))) in places.enumerate() {
        assert!(shape.geometry == Geometry::Place(*place), "place {at}");
        assert_eq!(shape.name, None);
        // Quality 1 is a fixed solution, the third line only; 2 is a float one.
        assert_eq!(*quality, if at == 2 { "1" } else { "2" });
        let color = if at == 2 {
            [0, 136, 0, 255]
        } else {
            [255, 170, 0, 255]
        };
        assert_eq!(shape.look.icon, Some(color), "place {at}");
    }
}
