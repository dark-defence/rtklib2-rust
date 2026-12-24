//! Tests of the boxes and rows of a KML file. The files are built here and hold made-up
//! names.

use super::*;
use crate::job::Progress;
use crate::kml::read;
use crate::kmz::Unpacked;
use crate::map::shapes::prepare;
use crate::solution_file::Limits;

pub(crate) fn prepared(body: &str) -> Prepared {
    let text = format!(
        "<kml xmlns:gx=\"http://www.google.com/kml/ext/2.2\"><Document>{body}\
         </Document></kml>"
    );
    let unpacked = Unpacked {
        text: text.into_bytes(),
        more: 0,
    };
    let file = read(unpacked, Limits::of_program(0), &Progress::default());
    let file = file.unwrap_or_else(|failure| panic!("not read: {failure:?}"));
    prepare(file, &Progress::default()).unwrap_or_else(|failure| panic!("{failure:?}"))
}

fn place() -> &'static str {
    "<Placemark><Point><coordinates>8.5,47.4</coordinates></Point></Placemark>"
}

fn line() -> &'static str {
    "<Placemark><LineString><coordinates>8.5,47.4 8.6,47.4</coordinates></LineString>\
     </Placemark>"
}

fn area() -> &'static str {
    "<Placemark><Polygon><outerBoundaryIs><LinearRing><coordinates>\
     8.5,47.4 8.6,47.4 8.6,47.5 8.5,47.4</coordinates></LinearRing></outerBoundaryIs>\
     </Polygon></Placemark>"
}

fn folder(head: &str, body: &str) -> String {
    format!("<Folder>{head}{body}</Folder>")
}

fn folders(count: usize, hidden: &[usize]) -> String {
    let off = |i| match hidden.contains(&i) {
        true => "<visibility>0</visibility>",
        false => "",
    };
    (1..=count)
        .map(|i| folder(&format!("<name>f{i}</name>{}", off(i)), place()))
        .collect()
}

/// A track of as many places as `count` says, with a time each.
fn track(places: usize) -> String {
    let fix = |i| format!("<when>2026-01-01T00:00:{i:02}Z</when><gx:coord>8.{i} 47.4</gx:coord>");
    format!(
        "<gx:Track>{}</gx:Track>",
        (0..places).map(fix).collect::<String>()
    )
}

fn tracks(count: usize) -> String {
    format!("<Placemark>{}</Placemark>", track(2)).repeat(count)
}

/// The name, the number and the state of the box of each row of a new file.
fn rows_of(prepared: &Prepared) -> Vec<(String, String, bool)> {
    let boxes = start_boxes(prepared);
    let rows = rows(prepared, &boxes).into_iter();
    rows.map(|row| {
        let on = row.boxes.iter().any(|&at| boxes[at]);
        (row.name, row.count, on)
    })
    .collect()
}

fn row(name: &str, count: &str, on: bool) -> (String, String, bool) {
    (name.to_owned(), count.to_owned(), on)
}

#[test]
fn a_file_of_one_group_has_a_row_for_each_kind() {
    let body = format!("{}{}{}", place().repeat(3), line(), area());
    let expected = [
        row("places", "3", true),
        row("route", "1", true),
        row("area", "1", true),
    ];
    assert_eq!(rows_of(&prepared(&body)), expected);
    // A kind that is not there has no row.
    let body = format!("{}{}", area(), area());
    assert_eq!(rows_of(&prepared(&body)), [row("areas", "2", true)]);
    // One folder is one group, and its state holds for each kind.
    let body = folder(
        "<visibility>0</visibility>",
        &format!("{}{}", place(), line()),
    );
    let expected = [row("place", "1", false), row("route", "1", false)];
    assert_eq!(rows_of(&prepared(&body)), expected);
}

#[test]
fn folders_have_a_row_each_and_a_hidden_one_starts_off() {
    let body = [
        folder("<name>Town</name>", &format!("{}{}", place(), line())),
        folder("<name>Old</name><visibility>0</visibility>", area()),
        folder("", place()),
    ]
    .concat();
    let expected = [
        row("Town", "2", true),
        row("Old", "1", false),
        row("Folder 3", "1", true),
    ];
    assert_eq!(rows_of(&prepared(&body)), expected);
}

#[test]
fn shapes_beside_folders_have_a_row_and_folders_are_numbered_alone() {
    let body = [place(), &folder("", place()), &folder("", line())].concat();
    let expected = [
        row("Other shapes", "1", true),
        row("Folder 1", "1", true),
        row("Folder 2", "1", true),
    ];
    assert_eq!(rows_of(&prepared(&body)), expected);
}

#[test]
fn one_row_stands_for_the_folders_past_thirty() {
    for (count, last) in [(30, "f30"), (31, "1 more folder"), (40, "10 more folders")] {
        let rows = rows_of(&prepared(&folders(count, &[])));
        assert_eq!(rows.len(), count.min(31), "{count}");
        assert_eq!(rows.last().expect("a row").0, last, "{count}");
    }
}

#[test]
fn the_row_of_more_folders_counts_those_that_are_off() {
    let prepared = prepared(&folders(33, &[32]));
    let mut boxes = start_boxes(&prepared);
    let name = |boxes: &[bool]| {
        let row = rows(&prepared, boxes).pop().expect("a row");
        (row.name, row.boxes)
    };
    let (mixed, rest) = name(&boxes);
    assert_eq!(mixed, "3 more folders, 1 off");
    assert_eq!(rest, [30, 31, 32]);
    for on in [false, true] {
        rest.iter().for_each(|&at| boxes[at] = on);
        assert_eq!(name(&boxes).0, "3 more folders");
    }
}

#[test]
fn tracks_have_a_row_each_up_to_twenty() {
    let walk = format!("<Placemark><name>Walk</name>{}</Placemark>", track(1));
    let body = tracks(1) + &walk;
    let expected = [
        row("Track 1", "2 points", true),
        row("Walk", "1 point", true),
    ];
    assert_eq!(rows_of(&prepared(&body)), expected);
    for (count, rest) in [
        (20, None),
        (21, Some("1 more track")),
        (32, Some("12 more tracks")),
    ] {
        let rows = rows_of(&prepared(&tracks(count)));
        assert_eq!(rows.len(), count.min(21), "{count}");
        let last = rows.last().expect("a row").0.clone();
        assert_eq!(last, rest.unwrap_or("Track 20"), "{count}");
    }
}
