//! The texts are built here and hold made-up names and places. Expected values come from
//! the clauses of OGC KML 2.2 (07-147r2) and KML 2.3 (12-007r2), and GPS times from a
//! count of days and leap seconds by hand.

use super::*;

/// A KML text with `body` inside the root; the root stands on the first line of the body.
fn kml(body: &str) -> String {
    format!("<kml xmlns=\"http://www.opengis.net/kml/2.2\">{body}</kml>")
}

fn outcome(text: &str) -> Result<KmlFile, Failure> {
    read(
        text.as_bytes().to_vec(),
        COORDINATES_MAX,
        &Progress::default(),
    )
}

fn file(body: &str) -> KmlFile {
    match outcome(&kml(body)) {
        Ok(file) => file,
        Err(failure) => panic!("not read: {failure:?}"),
    }
}

fn shapes(file: &KmlFile) -> Vec<&Shape> {
    file.groups.iter().flat_map(|g| &g.shapes).collect()
}

fn geometries(file: &KmlFile) -> Vec<&Geometry> {
    shapes(file).iter().map(|s| &s.geometry).collect()
}

fn placemark(inside: &str) -> String {
    format!("<Placemark>{inside}</Placemark>")
}

fn point(coordinates: &str) -> String {
    format!("<Point><coordinates>{coordinates}</coordinates></Point>")
}

fn line_string(coordinates: &str) -> String {
    format!("<LineString><coordinates>{coordinates}</coordinates></LineString>")
}

fn place(coordinates: &str) -> String {
    placemark(&point(coordinates))
}

#[test]
fn one_place_with_a_name_is_read() {
    let file = file(&placemark(&format!(
        "<name>A</name>{}",
        point("8.5,47.4,0")
    )));
    assert_eq!(file.groups.len(), 1);
    assert_eq!(file.coordinates, 1);
    assert!(file.groups[0].name.is_none() && !file.groups[0].hidden);
    let shape = &file.groups[0].shapes[0];
    assert_eq!(shape.name.as_deref(), Some("A"));
    assert!(shape.geometry == Geometry::Place([8.5, 47.4]));
}

#[test]
fn every_namespace_of_kml_and_none_give_the_same_shape() {
    for root in [
        "<kml xmlns=\"http://earth.google.com/kml/2.0\">",
        "<kml xmlns=\"http://earth.google.com/kml/2.1\">",
        "<kml xmlns=\"http://www.opengis.net/kml/2.2\">",
        "<kml xmlns:gx=\"http://www.google.com/kml/ext/2.2\">",
        "<kml>",
    ] {
        let text = format!("{root}{}</kml>", place("8.5,47.4"));
        let Ok(file) = outcome(&text) else {
            panic!("not read with {root}");
        };
        assert!(geometries(&file) == [&Geometry::Place([8.5, 47.4])]);
    }
}

#[test]
fn a_tuple_has_two_or_three_numbers_and_may_hold_blanks_beside_its_commas() {
    // The last two are padded: blanks stand behind or before the commas.
    for tuple in [
        "8.5,47.4",
        "8.5,47.4,0",
        "\t8.5,47.4\t",
        "\r\n8.5,47.4\r\n",
        "  8.500000000, 47.400000000,0.000",
        "8.5 ,47.4 , 0",
    ] {
        let file = file(&place(tuple));
        assert!(
            geometries(&file) == [&Geometry::Place([8.5, 47.4])],
            "{tuple:?}"
        );
        assert_eq!(file.coordinates, 1, "{tuple:?}");
    }
}

#[test]
fn blanks_between_tuples_part_them() {
    let file = file(&placemark(&line_string("8.5, 47.4, 0 8.6, 47.5, 0")));
    assert!(geometries(&file) == [&Geometry::Line(vec![[8.5, 47.4], [8.6, 47.5]])]);
    assert_eq!(file.coordinates, 2);
}

#[test]
fn a_comment_inside_a_number_does_not_cut_the_coordinates() {
    let file = file(&place("8.<!-- x -->5,47.4"));
    assert!(geometries(&file) == [&Geometry::Place([8.5, 47.4])]);
}
