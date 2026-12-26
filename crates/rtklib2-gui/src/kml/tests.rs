//! The texts are built here and hold made-up names and places. Expected values come from
//! the clauses of OGC KML 2.2 (07-147r2) and KML 2.3 (12-007r2), and GPS times from a
//! count of days and leap seconds by hand.

use super::*;
use crate::kmz::Unpacked;
use crate::kmz::tests::Numbers;

mod real;

/// A KML text with `body` inside the root; the root stands on the first line of the body.
fn kml(body: &str) -> String {
    format!("<kml xmlns=\"http://www.opengis.net/kml/2.2\">{body}</kml>")
}

/// Reads `bytes` as a plain file, with room for `most` points.
fn read_text(bytes: Vec<u8>, most: usize, progress: &Progress) -> Result<KmlFile, Failure> {
    let limits = Limits {
        points: most,
        open: 0,
    };
    read(
        Unpacked {
            text: bytes,
            more: 0,
        },
        limits,
        progress,
    )
}

fn outcome(text: &str) -> Result<KmlFile, Failure> {
    read_text(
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

fn said(result: Result<KmlFile, Failure>) -> String {
    match result {
        Err(Failure::Message(text)) => text,
        Err(Failure::Cancelled) => panic!("cancelled"),
        Ok(_) => panic!("the text was read"),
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

#[test]
fn a_bad_tuple_leaves_out_its_shape_and_names_the_line() {
    for bad in [
        "NaN,1",
        "inf,1",
        "1,90.001",
        "1,-90.001",
        "361,1",
        "-361,1",
        "8.5",
        "1,2,3,4",
        "a,b",
        "",
        "1,2,",
        ",1,2",
        "1,,2",
        "1,2 3",
    ] {
        let body = format!(
            "{}\n<Placemark><Point>\n<coordinates>{bad}</coordinates></Point></Placemark>",
            place("1,2")
        );
        let file = file(&body);
        assert!(
            geometries(&file) == [&Geometry::Place([1.0, 2.0])],
            "{bad:?}"
        );
        assert_eq!(
            file.notes,
            ["Not shown: 1 shape with bad coordinates (line 3)"],
            "{bad:?}"
        );
    }
}

#[test]
fn places_at_the_edges_of_the_globe_are_read() {
    let file = file(&format!("{}{}", place("360,90"), place("-360,-90")));
    assert_eq!(shapes(&file).len(), 2);
}

#[test]
fn a_shape_with_the_wrong_number_of_places_is_bad() {
    for bad in [
        point("1,2 3,4"),
        line_string("1,2"),
        "<Point/>".to_owned(),
        "<Polygon/>".to_owned(),
    ] {
        let file = file(&format!("{}{}", place("1,2"), placemark(&bad)));
        assert_eq!(shapes(&file).len(), 1, "{bad}");
        assert_eq!(file.notes.len(), 1, "{bad}");
    }
}

#[test]
fn the_first_five_lines_of_bad_shapes_are_named() {
    let bad = format!("\n{}", place("x"));
    let file = file(&format!("{}{}", place("1,2"), bad.repeat(7)));
    assert_eq!(
        file.notes,
        ["Not shown: 7 shapes with bad coordinates (first: lines 2, 3, 4, 5, 6)"]
    );
}

fn ring(coordinates: &str) -> String {
    format!("<LinearRing><coordinates>{coordinates}</coordinates></LinearRing>")
}

fn polygon(outer: &str, holes: &[&str]) -> String {
    let holes: String = holes
        .iter()
        .map(|h| format!("<innerBoundaryIs>{}</innerBoundaryIs>", ring(h)))
        .collect();
    format!(
        "<Polygon><outerBoundaryIs>{}</outerBoundaryIs>{holes}</Polygon>",
        ring(outer)
    )
}

const SQUARE: &str = "0,0 10,0 10,10 0,10 0,0";
const HOLE: &str = "2,2 4,2 4,4 2,2";

fn square_area() -> Geometry {
    Geometry::Area {
        outer: vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
        holes: vec![vec![[2.0, 2.0], [4.0, 2.0], [4.0, 4.0]]],
    }
}

#[test]
fn every_kind_of_shape_is_read_in_the_order_of_the_file() {
    let multi = format!(
        "<name>M</name><MultiGeometry>{}<MultiGeometry>{}</MultiGeometry></MultiGeometry>",
        point("5,5"),
        point("6,6")
    );
    let body = [
        place("1,2"),
        placemark(&line_string("1,2 3,4")),
        placemark(&ring("0,0 1,0 1,1 0,0")),
        placemark(&polygon(SQUARE, &[HOLE])),
        placemark(&multi),
    ]
    .concat();
    let file = file(&body);
    let closed = Geometry::Line(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0]]);
    assert!(
        geometries(&file)
            == [
                &Geometry::Place([1.0, 2.0]),
                &Geometry::Line(vec![[1.0, 2.0], [3.0, 4.0]]),
                &closed,
                &square_area(),
                &Geometry::Place([5.0, 5.0]),
                &Geometry::Place([6.0, 6.0]),
            ]
    );
    let names: Vec<_> = shapes(&file).iter().map(|s| s.name.as_deref()).collect();
    assert_eq!(names, [None, None, None, None, Some("M"), Some("M")]);
}

#[test]
fn a_bad_hole_leaves_out_the_whole_polygon() {
    let file = file(&format!(
        "{}{}",
        place("1,2"),
        placemark(&polygon(SQUARE, &["2,2 4,2 2,2"]))
    ));
    assert!(geometries(&file) == [&Geometry::Place([1.0, 2.0])]);
}

#[test]
fn a_polygon_needs_one_outer_ring_and_a_ring_in_each_boundary() {
    let outer = format!("<outerBoundaryIs>{}</outerBoundaryIs>", ring(SQUARE));
    for bad in [
        format!(
            "<Polygon><innerBoundaryIs>{}</innerBoundaryIs></Polygon>",
            ring(HOLE)
        ),
        format!("<Polygon>{outer}{outer}</Polygon>"),
        format!("<Polygon>{outer}<innerBoundaryIs/></Polygon>"),
    ] {
        let file = file(&format!("{}{}", place("1,2"), placemark(&bad)));
        assert_eq!(shapes(&file).len(), 1, "{bad}");
    }
}

#[test]
fn an_open_ring_is_closed_and_needs_three_places() {
    let open = file(&placemark(&polygon("0,0 10,0 10,10 0,10", &[HOLE])));
    assert!(geometries(&open) == [&square_area()]);
    let three = file(&placemark(&ring("0,0 1,0 1,1")));
    let closed = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0]];
    assert!(geometries(&three) == [&Geometry::Line(closed)]);
    for two in ["0,0 1,0", "0,0 1,0 0,0 1,0"] {
        let file = file(&format!("{}{}", place("1,2"), placemark(&ring(two))));
        assert_eq!(shapes(&file).len(), 1, "{two}");
    }
}

fn folder(name: &str, inside: &str) -> String {
    format!("<Folder><name>{name}</name>{inside}</Folder>")
}

fn group_names(file: &KmlFile) -> Vec<Option<&str>> {
    file.groups.iter().map(|g| g.name.as_deref()).collect()
}

#[test]
fn folders_below_the_first_fork_are_the_groups() {
    let three = [
        folder("a", &place("1,1")),
        folder("b", &folder("deep", &place("2,2"))),
        folder("c", &place("3,3")),
    ]
    .concat();
    let nested = format!("<Document><Folder>{three}</Folder></Document>");
    assert_eq!(
        group_names(&file(&nested)),
        [Some("a"), Some("b"), Some("c")]
    );
    let beside = format!("<Document>{three}{}<Folder/></Document>", place("4,4"));
    let file = file(&beside);
    assert_eq!(group_names(&file), [None, Some("a"), Some("b"), Some("c")]);
    let marks: Vec<_> = file.groups.iter().map(|g| g.beside).collect();
    assert_eq!(marks, [true, false, false, false]);
    assert!(file.groups[0].shapes[0].geometry == Geometry::Place([4.0, 4.0]));
}

#[test]
fn a_name_has_joined_blanks_no_control_characters_and_a_limit() {
    let named = |name: &str| format!("<name>{name}</name>{}", point("1,2"));
    let short = file(&placemark(&named("  two\n\t words\u{80} ")));
    assert_eq!(shapes(&short)[0].name.as_deref(), Some("two words"));
    let long = file(&placemark(&named(&"n".repeat(NAME_CHARS_MAX + 1))));
    let expected = format!("{}...", "n".repeat(NAME_CHARS_MAX));
    assert_eq!(shapes(&long)[0].name.as_deref(), Some(expected.as_str()));
    let just = file(&placemark(&named(&"n".repeat(NAME_CHARS_MAX))));
    assert_eq!(
        shapes(&just)[0].name.as_deref().map(str::len),
        Some(NAME_CHARS_MAX)
    );
    let blank = file(&placemark(&named("  ")));
    assert!(shapes(&blank)[0].name.is_none());
}

fn styled(inside: &str) -> String {
    placemark(&format!("{inside}{}", point("1,2")))
}

fn line_style(color: &str, width: &str) -> String {
    format!("<LineStyle><color>{color}</color><width>{width}</width></LineStyle>")
}

fn line_color(file: &KmlFile) -> Option<[u8; 4]> {
    shapes(file)[0].look.line
}

#[test]
fn a_color_is_alpha_blue_green_red() {
    for (text, color) in [
        ("7f00aaff", Some([255, 170, 0, 127])),
        ("ff008800", Some([0, 136, 0, 255])),
        ("7fff0000", Some([0, 0, 255, 127])),
        (" 7FFF0000 ", Some([0, 0, 255, 127])),
        ("#fff", None),
        ("fff0000", None),
        ("+fff0000", None),
        ("7fff00000", None),
    ] {
        let style = format!("<Style>{}</Style>", line_style(text, "2"));
        assert_eq!(line_color(&file(&styled(&style))), color, "{text}");
    }
}

#[test]
fn a_style_gives_each_property_and_has_the_values_of_the_standard() {
    let plain = file(&styled(""));
    assert!(
        shapes(&plain)[0].look
            == Look {
                icon: None,
                line: None,
                area: None,
                width: 1.5,
                fill: true,
                outline: true
            }
    );
    let all = "<Style><IconStyle><color>ff0000ff</color></IconStyle>\
        <LineStyle><width>25</width></LineStyle><PolyStyle><color>ff00ff00</color>\
        <colorMode>random</colorMode><fill>0</fill><outline>false</outline></PolyStyle></Style>";
    let look = shapes(&file(&styled(all)))[0].look;
    assert_eq!(look.icon, Some([255, 0, 0, 255]));
    assert_eq!(look.area, Some([0, 255, 0, 255]));
    assert!(look.width == 10.0 && !look.fill && !look.outline);
    let thin = "<Style><IconStyle><color>ffffffff</color></IconStyle>\
        <LineStyle><color>ffffffff</color><width>0</width></LineStyle></Style>";
    let look = shapes(&file(&styled(thin)))[0].look;
    assert!(look.icon.is_none() && look.width == 1.0);
    assert_eq!(look.line, Some([255; 4]));
    for width in ["NaN", "inf", "wide"] {
        let style = format!("<Style>{}</Style>", line_style("ff000000", width));
        assert!(
            shapes(&file(&styled(&style)))[0].look.width == 1.5,
            "{width}"
        );
    }
}

/// A style map whose `normal` pair goes on to `url`.
fn map_to(id: &str, url: &str) -> String {
    format!(
        "<StyleMap id=\"{id}\"><Pair><key>highlight</key><styleUrl>#red</styleUrl></Pair>\
         <Pair><key>normal</key><styleUrl>{url}</styleUrl></Pair></StyleMap>"
    )
}

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn shared_style(id: &str, color: &str) -> String {
    format!("<Style id=\"{id}\">{}</Style>", line_style(color, "4"))
}

fn by_url(url: &str, inline: &str) -> String {
    styled(&format!("<styleUrl>{url}</styleUrl>{inline}"))
}

/// A file with the styles, behind the places that use them, and a place for each address.
fn urls(styles: &str, addresses: &[&str]) -> KmlFile {
    let places: String = addresses.iter().map(|url| by_url(url, "")).collect();
    file(&format!("<Document>{places}{styles}</Document>"))
}

#[test]
fn a_shared_style_is_found_by_its_id_and_through_maps() {
    let styles = [
        shared_style("red", "ff0000ff"),
        shared_style("red", "ffff0000"),
        map_to("map", "#red"),
        map_to("twice", "#map"),
        format!(
            "<StyleMap id=\"inside\"><Pair><key>normal</key><Style>{}</Style></Pair></StyleMap>",
            line_style("ffff0000", "4")
        ),
    ]
    .concat();
    let file = urls(&styles, &["#red", "#map", " #twice ", "#inside"]);
    let colors: Vec<_> = shapes(&file).iter().map(|s| s.look.line).collect();
    assert_eq!(colors, [Some(RED), Some(RED), Some(RED), Some(BLUE)]);
    assert!(file.notes.is_empty());
}

#[test]
fn an_inline_style_wins_property_by_property() {
    let inline = "<Style><LineStyle><color>ffff0000</color></LineStyle></Style>";
    let body = format!(
        "<Document>{}{}</Document>",
        shared_style("red", "ff0000ff"),
        by_url("#red", inline)
    );
    let look = shapes(&file(&body))[0].look;
    assert_eq!(look.line, Some(BLUE));
    assert!(look.width == 4.0);
    let inline_map = format!(
        "<Document>{}{}</Document>",
        shared_style("red", "ff0000ff"),
        { styled("<StyleMap><Pair><key>normal</key><styleUrl>#red</styleUrl></Pair></StyleMap>") }
    );
    assert_eq!(line_color(&file(&inline_map)), Some(RED));
}

#[test]
fn an_address_that_leads_to_no_style_is_counted_once() {
    let styles = [
        shared_style("red", "ff0000ff"),
        map_to("a", "#b"),
        map_to("b", "#a"),
        "<StyleMap id=\"odd\"><Pair><key>highlight</key></Pair></StyleMap>".to_owned(),
    ]
    .concat();
    let one = urls(&styles, &["#none", "#none"]);
    assert_eq!(one.notes, ["Not shown: 1 style that is not in the file"]);
    let file = urls(
        &styles,
        &["http://x/y.kml#red", "#none", "#a", "#odd", "red"],
    );
    assert_eq!(file.notes, ["Not shown: 5 styles that are not in the file"]);
    assert!(shapes(&file).iter().all(|s| s.look.line.is_none()));
}

#[test]
fn a_way_through_maps_ends_after_the_most_steps() {
    // `m1` leads to `m2` and so on; the last map leads to the style.
    let chain = |maps: usize| {
        let mut styles = shared_style("red", "ff0000ff");
        for at in 1..=maps {
            let next = if at == maps {
                "#red".to_owned()
            } else {
                format!("#m{}", at + 1)
            };
            styles.push_str(&map_to(&format!("m{at}"), &next));
        }
        line_color(&urls(&styles, &["#m1"]))
    };
    assert_eq!(chain(STEPS_MAX_TESTED - 1), Some(RED));
    assert_eq!(chain(STEPS_MAX_TESTED), None);
}

#[test]
fn an_address_longer_than_the_limit_is_not_looked_up() {
    // The limit counts `#` and the id.
    for (length, color) in [(999, Some(RED)), (1_000, None)] {
        let id = "i".repeat(length);
        let styles = [
            shared_style(&id, "ff0000ff"),
            map_to("map", &format!("#{id}")),
        ]
        .concat();
        let file = urls(&styles, &["#map"]);
        assert_eq!(line_color(&file), color, "{length}");
    }
}

/// The styles of one way: maps and the style at their end.
const STEPS_MAX_TESTED: usize = 8;

fn track(whens: &[&str], coords: &[&str]) -> String {
    let whens: String = whens.iter().map(|w| format!("<when>{w}</when>")).collect();
    let coords: String = coords
        .iter()
        .map(|c| format!("<gx:coord>{c}</gx:coord>"))
        .collect();
    format!("<gx:Track>{whens}{coords}</gx:Track>")
}

/// A file whose root declares `gx`.
fn tracked(body: &str) -> KmlFile {
    let text = format!(
        "<kml xmlns=\"http://www.opengis.net/kml/2.2\" \
         xmlns:gx=\"http://www.google.com/kml/ext/2.2\">{body}</kml>"
    );
    match outcome(&text) {
        Ok(file) => file,
        Err(failure) => panic!("not read: {failure:?}"),
    }
}

fn times(file: &KmlFile) -> Vec<(i32, f64)> {
    file.tracks
        .iter()
        .flat_map(|t| &t.points)
        .map(|(time, _)| time.to_gps_week())
        .collect()
}

const THREE: [&str; 3] = ["1 2 0", "3 4 0", "5 6 0"];

#[test]
fn a_track_has_gps_times_from_utc_and_offsets() {
    // 1997-07-16 is day 6,401 after 1980-01-06: week 914 and 3 days; GPS is 12 s ahead.
    for first in [
        "1997-07-16T07:30:15Z",
        "1997-07-16T10:30:15+03:00",
        "1997-07-16T02:00:15-05:30",
        "1997-07-16T07:30:15",
    ] {
        let file = tracked(&placemark(&track(&[first], &THREE[..1])));
        assert_eq!(times(&file), [(914, 286_227.0)], "{first}");
    }
}

#[test]
fn a_track_keeps_its_places_name_and_line_color() {
    // Day 11,100 (week 1585, 5 days) with 15 s; day 16,919 (week 2417) with 18 s.
    let inside = format!(
        "<name>T</name><Style>{}</Style>{}",
        line_style("ff0000ff", "2"),
        track(
            &["2010-05-28T02:02:09Z", "2026-05-03T10:00:00.25Z"],
            &THREE[..2]
        )
    );
    let file = tracked(&placemark(&inside));
    assert_eq!(times(&file), [(1585, 439_344.0), (2417, 36_018.25)]);
    let track = &file.tracks[0];
    assert_eq!(track.name.as_deref(), Some("T"));
    assert_eq!(track.line, Some(RED));
    assert!(!track.hidden && file.groups.is_empty() && file.notes.is_empty());
    let places: Vec<LonLat> = track.points.iter().map(|p| p.1).collect();
    assert!(places == [[1.0, 2.0], [3.0, 4.0]]);
    assert_eq!(file.coordinates, 2);
}

const WHENS: [&str; 3] = [
    "2020-01-01T00:00:00Z",
    "2020-01-01T00:00:01Z",
    "2020-01-01T00:00:01Z",
];

#[test]
fn a_track_without_usable_times_is_a_line() {
    let back = [WHENS[1], WHENS[0], WHENS[2]];
    let day = [WHENS[0], "2020-01-02", WHENS[2]];
    let none = [WHENS[0], "2020-01-01T24:00:00Z", WHENS[2]];
    let line = Geometry::Line(vec![[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]]);
    for whens in [&WHENS[..2], &back[..], &day[..], &none[..], &[]] {
        let file = tracked(&placemark(&track(whens, &THREE)));
        assert!(file.tracks.is_empty(), "{whens:?}");
        assert!(geometries(&file) == [&line], "{whens:?}");
        assert_eq!(
            file.notes,
            ["1 track has no usable times and is shown as a line."]
        );
    }
}

#[test]
fn text_that_is_no_moment_is_refused() {
    for text in [
        "2020",
        "2020-01",
        "2020-02-30T00:00:00Z",
        "2021-02-29T00:00:00Z",
        "2100-02-29T00:00:00Z",
        "2020-13-01T00:00:00Z",
        "2020-01-00T00:00:00Z",
        "2020-01-01T00:60:00Z",
        "2020-01-01T00:00:60Z",
        "2020-01-01T00:00Z",
        "2020-01-01T00:00:00.Z",
        "2020-01-01T00:00:00.1e3Z",
        "2020-01-01T00:00:00+3",
        "2020-01-01T00:00:00+03:60",
        "2020-01-01T00:00:00+15:00",
        "2020-01-01T00:00:00Zx",
        "20-01-01T00:00:00Z",
        "+020-01-01T00:00:00Z",
    ] {
        assert!(moment(text).is_none(), "{text}");
    }
    assert!(moment("2020-02-29T23:59:59.999Z").is_some());
    assert!(moment(" 2000-02-29T00:00:00Z ").is_some());
}

#[test]
fn a_hidden_folder_hides_its_track() {
    let inside = placemark(&track(&WHENS[..1], &THREE[..1]));
    let file = tracked(&format!(
        "<Folder><visibility>0</visibility>{inside}</Folder>"
    ));
    assert!(file.tracks[0].hidden);
}

#[test]
fn an_empty_coord_takes_its_when_and_gives_no_point() {
    let inside = track(&WHENS, &[THREE[0], "", THREE[2]]);
    let file = tracked(&placemark(&inside));
    assert_eq!(file.tracks[0].points.len(), 2);
    assert!(file.tracks[0].points[1].1 == [5.0, 6.0]);
    assert!(file.notes.is_empty());
}

#[test]
fn a_multitrack_is_one_track_or_a_line_for_each_part() {
    let multi = |second: &[&str]| {
        let parts = [track(&WHENS[..2], &THREE[..2]), track(second, &THREE[..2])].concat();
        tracked(&placemark(&format!(
            "<gx:MultiTrack>{parts}</gx:MultiTrack>"
        )))
    };
    let good = multi(&["2020-01-01T00:00:05Z", "2020-01-01T00:00:06Z"]);
    assert_eq!(good.tracks.len(), 1);
    assert_eq!(good.tracks[0].points.len(), 4);
    // The second part starts before the end of the first one.
    let back = multi(&WHENS[..2]);
    assert!(back.tracks.is_empty());
    assert_eq!(shapes(&back).len(), 2);
    assert_eq!(
        back.notes,
        ["2 tracks have no usable times and are shown as lines."]
    );
}

#[test]
fn a_bad_coord_leaves_out_the_whole_track() {
    for bad in ["1 91 0", "1", "1 2 3 4", "a b"] {
        let inside = track(&WHENS[..2], &[THREE[0], bad]);
        let file = tracked(&format!("{}{}", place("1,2"), placemark(&inside)));
        assert!(file.tracks.is_empty() && shapes(&file).len() == 1, "{bad}");
        assert_eq!(file.notes.len(), 1, "{bad}");
    }
}

#[test]
fn a_track_with_no_place_is_bad() {
    for inside in [track(&[], &[]), track(&WHENS[..1], &[""])] {
        let file = tracked(&format!("{}{}", place("1,2"), placemark(&inside)));
        assert!(file.tracks.is_empty() && shapes(&file).len() == 1);
        assert_eq!(file.notes.len(), 1);
    }
}

#[test]
fn a_hidden_group_is_off_and_hidden_shapes_of_others_are_counted() {
    const OFF: &str = "<visibility>0</visibility>";
    let off_place = placemark(&format!("{OFF}{}", point("1,2")));
    let one = file(&off_place);
    assert!(one.groups[0].hidden && one.notes.is_empty());
    for body in [
        folder("f", &format!("{OFF}{}", folder("g", &place("1,2")))),
        format!("<Document>{OFF}{}</Document>", folder("g", &place("1,2"))),
    ] {
        assert!(file(&body).groups[0].hidden, "{body}");
    }
    let mixed = file(&format!("{off_place}{}", place("3,4")));
    assert!(!mixed.groups[0].hidden);
    assert_eq!(mixed.notes, ["1 shape that the file hides is shown."]);
    let both = file(&format!("{off_place}{off_place}{}", place("3,4")));
    assert_eq!(both.notes, ["2 shapes that the file hides are shown."]);
    let shown = file(&placemark(&format!(
        "<visibility>1</visibility>{}",
        point("1,2")
    )));
    assert!(!shown.groups[0].hidden);
}

#[test]
fn what_is_not_shown_is_counted_and_named() {
    for (element, one, more) in [
        ("NetworkLink", "network link", "network links"),
        ("NetworkLinkControl", "network link", "network links"),
        (
            "GroundOverlay",
            "picture over the ground",
            "pictures over the ground",
        ),
        (
            "ScreenOverlay",
            "picture over the screen",
            "pictures over the screen",
        ),
        ("PhotoOverlay", "photo", "photos"),
        ("Model", "3D model", "3D models"),
        ("Tour", "tour", "tours"),
    ] {
        let left = format!("<{element}>{}</{element}>", place("9,9"));
        for (count, words) in [(1, one), (2, more)] {
            let body = format!("{}{}", place("1,2"), left.repeat(count));
            let file = file(&body);
            assert_eq!(shapes(&file).len(), 1, "{element}");
            assert_eq!(file.notes, [format!("Not shown: {count} {words}")]);
        }
    }
    let inside = folder("f", &format!("<Tour/><NetworkLink/>{}", place("1,2")));
    let multi = placemark("<MultiGeometry><Model/><Model/></MultiGeometry>");
    let file = file(&format!("{inside}{multi}"));
    assert_eq!(
        file.notes,
        ["Not shown: 1 network link, 2 3D models, 1 tour"]
    );
}

#[test]
fn the_notes_stand_in_their_order() {
    let body = format!(
        "<NetworkLink/>{}{}",
        placemark(
            "<visibility>0</visibility><Point><altitudeMode>absolute</altitudeMode>\
             <coordinates>1,2,3</coordinates></Point>"
        ),
        place("3,4")
    );
    let mut text = kml(&body).into_bytes();
    let at = text.len() - "</kml>".len();
    text.splice(at..at, *b"<name>\xe9</name>");
    let Ok(file) = read_text(text, COORDINATES_MAX, &Progress::default()) else {
        panic!("not read");
    };
    assert_eq!(
        file.notes,
        [
            "Not shown: 1 network link",
            HEIGHTS_TEXT,
            LETTERS_TEXT,
            "1 shape that the file hides is shown.",
        ]
    );
}

#[test]
fn heights_are_named_only_for_shapes_that_lift_them() {
    for (mode, height, noted) in [
        ("absolute", "3", true),
        ("relativeToGround", "-3", true),
        ("absolute", "0", false),
        ("clampToGround", "3", false),
        ("clampToSeaFloor", "3", false),
        ("", "3", false),
    ] {
        let mode = match mode {
            "" => String::new(),
            mode => format!("<altitudeMode>{mode}</altitudeMode>"),
        };
        let shape = format!("<Point>{mode}<coordinates>1,2,{height}</coordinates></Point>");
        let polygon = format!(
            "<Polygon>{mode}<outerBoundaryIs>{}</outerBoundaryIs></Polygon>",
            ring(&format!("0,0 1,0,{height} 1,1"))
        );
        let inside = format!("{mode}<coord>1 2 {height}</coord><coord>3 4</coord>");
        for shape in [
            shape,
            polygon,
            format!("<Track>{inside}</Track>"),
            format!(
                "<MultiTrack>{mode}<Track><coord>1 2 {height}</coord><coord>3 4</coord></Track></MultiTrack>"
            ),
        ] {
            let file = file(&placemark(&shape));
            let found = file.notes.iter().any(|note| note == HEIGHTS_TEXT);
            assert_eq!(found, noted, "{shape}");
        }
    }
}

#[test]
fn a_file_with_nothing_to_show_says_why() {
    assert_eq!(
        said(outcome(&kml("<NetworkLink/>"))),
        "The KML file holds nothing that the map can show. Not shown: 1 network link"
    );
    assert_eq!(
        said(outcome(&kml("<Document/>"))),
        "The KML file holds nothing that the map can show."
    );
}

#[test]
fn more_coordinates_than_may_come_refuse_the_file() {
    let places = |count: usize| kml(&place("1,2").repeat(count)).into_bytes();
    let progress = Progress::default();
    let Ok(file) = read_text(places(1_000), 1_000, &progress) else {
        panic!("not read");
    };
    assert_eq!(file.coordinates, 1_000);
    assert_eq!(
        said(read_text(places(1_001), 1_000, &progress)),
        "Too many points: the limit for all open files is 1,000."
    );
    // The limit of one file holds also when there is more room.
    let tuples = "1,2 ".repeat(COORDINATES_MAX + 1);
    let text = kml(&placemark(&line_string(&tuples))).into_bytes();
    assert_eq!(
        said(read_text(text, 4 * COORDINATES_MAX, &progress)),
        TOO_MANY_COORDINATES_TEXT
    );
    // A shape that is left out counts, and so does a place of a track.
    for body in [
        placemark(&line_string("1,2 3,4 x")),
        placemark("<Track><coord>1 2</coord><coord>3 4</coord><coord>5 6</coord></Track>"),
    ] {
        let text = kml(&body).into_bytes();
        let limit = "Too many points: the limit for all open files is 1.";
        assert_eq!(said(read_text(text, 1, &progress)), limit);
    }
}

#[test]
fn text_that_cannot_be_read_names_the_line() {
    for body in [
        "\n\n<name>&nbsp;Secret</name>",
        "\n<Placemark>\n",
        "\n\n<gx:Secret/>",
    ] {
        assert_eq!(
            said(outcome(&kml(body))),
            "The KML file is damaged at line 3.",
            "{body:?}"
        );
    }
    // The text ends too early: the last line.
    assert_eq!(
        said(outcome("<kml>\n<Document>\n")),
        "The KML file is damaged at line 2."
    );
    assert_eq!(said(outcome("")), "The KML file is damaged at line 1.");
}

#[test]
fn utf16_and_another_root_are_refused() {
    for mark in [[0xff, 0xfe], [0xfe, 0xff]] {
        let text = [&mark[..], b"<\0"].concat();
        let result = read_text(text, COORDINATES_MAX, &Progress::default());
        assert_eq!(said(result), "The KML text is in UTF-16; save it as UTF-8.");
    }
    assert_eq!(said(outcome("<gpx/>")), "The file is not a KML file.");
}

#[test]
fn bytes_that_are_not_utf8_keep_the_places() {
    let mut text =
        b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><kml><Placemark><name>".to_vec();
    text.push(0xe9);
    text.extend(b"</name><Point><coordinates>8.5,47.4</coordinates></Point></Placemark></kml>");
    let Ok(file) = read_text(text, COORDINATES_MAX, &Progress::default()) else {
        panic!("not read");
    };
    assert!(geometries(&file) == [&Geometry::Place([8.5, 47.4])]);
    assert_eq!(file.notes, [LETTERS_TEXT]);
}

#[test]
fn descriptions_and_extended_data_hold_no_shapes_and_count_for_the_depth() {
    let data = format!("<ExtendedData>{}</ExtendedData>", place("9,9"));
    let text = format!("<description>{}</description>", point("9,9"));
    let body = format!(
        "<Update>{}</Update>{data}{text}{}",
        place("9,9"),
        place("1,2")
    );
    assert!(geometries(&file(&body)) == [&Geometry::Place([1.0, 2.0])]);
    let deep = format!("{}{}", "<div>".repeat(61), "</div>".repeat(61));
    let body = placemark(&format!("<description>{deep}</description>"));
    assert_eq!(
        said(outcome(&kml(&format!("<Document>{body}</Document>")))),
        "The KML file is nested deeper than 64 levels."
    );
}

#[test]
fn work_that_is_told_to_stop_is_cancelled() {
    let progress = Progress::default();
    progress.cancel();
    let text = kml(&place("1,2")).into_bytes();
    let result = read_text(text, COORDINATES_MAX, &progress);
    assert!(matches!(result, Err(Failure::Cancelled)));
    // The walk looks at the flag by itself, at the first element and then every so many.
    let document = Document::parse("<kml/>").unwrap();
    let mut reader = Reader {
        document: &document,
        progress: &progress,
        limits: Limits::of_program(0),
        coordinates: 0,
        elements: 0,
        styles: Styles::default(),
        placemarks: HashSet::new(),
        tracks: Vec::new(),
        tally: Tally::default(),
    };
    assert!(matches!(reader.look(), Err(Failure::Cancelled)));
    reader.elements = LOOK_EVERY_ELEMENTS - 1;
    assert!(reader.look().is_ok());
    assert!(matches!(reader.look(), Err(Failure::Cancelled)));
}

#[test]
fn no_text_about_a_failure_holds_content_of_the_file() {
    let secret = "<name>Secret</name><styleUrl>http://secret.example/a#s</styleUrl>";
    let named = |shape: &str| placemark(&format!("{secret}{shape}"));
    for text in [
        kml(&named("<Secret>")),
        kml(&named("&Secret;")),
        kml(&named(&point("77.125,95"))),
        kml(&format!(
            "{secret}<NetworkLink><href>Secret</href></NetworkLink>"
        )),
        format!("<Secret>{}</Secret>", named(&point("77.125,8"))),
        kml(&named("<Secret a=\"1\" a=\"2\"/>")),
        kml(&named("<Secret:x/>")),
        kml(&named("</Secret>")),
        format!("<!DOCTYPE Secret>{}", kml("")),
    ] {
        let said = said(outcome(&text));
        for content in ["Secret", "secret", "77.125", "95", "http"] {
            assert!(!said.contains(content), "{content} in {said:?}");
        }
    }
}

#[test]
fn changed_bytes_give_a_refusal_or_numbers_in_range() {
    let wholes = [
        kml(&[
            place("1,2"),
            placemark(&line_string("1,2 3,4")),
            placemark(&polygon(SQUARE, &[HOLE])),
        ]
        .concat()),
        kml(&format!(
            "<Document>{}{}{}</Document>",
            shared_style("red", "ff0000ff"),
            map_to("map", "#red"),
            by_url(
                "#map",
                "<Style><LineStyle><width>3</width></LineStyle></Style>"
            )
        )),
        kml(&placemark(&format!(
            "<Track><when>{}</when><when>{}</when><coord>1 2 0</coord><coord>3 4 0</coord></Track>",
            WHENS[0], WHENS[1]
        ))),
    ];
    let in_range = |place: &LonLat| place[0].abs() <= 360.0 && place[1].abs() <= 90.0;
    let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15);
    let mut read_count = 0;
    for copy in 0..2_000 {
        let mut bytes = wholes[copy % wholes.len()].clone().into_bytes();
        for _ in 0..1 + numbers.below(6) {
            let at = numbers.below(bytes.len());
            bytes[at] ^= 1 + numbers.below(255) as u8;
        }
        let Ok(file) = read_text(bytes, COORDINATES_MAX, &Progress::default()) else {
            continue;
        };
        read_count += 1;
        for shape in shapes(&file) {
            let width = shape.look.width;
            assert!((1.0..=10.0).contains(&width), "copy {copy}");
            let good = match &shape.geometry {
                Geometry::Place(place) => in_range(place),
                Geometry::Line(places) => places.len() >= 2 && places.iter().all(in_range),
                Geometry::Area { outer, holes } => holes
                    .iter()
                    .chain([outer])
                    .all(|ring| ring.len() >= 3 && ring.iter().all(in_range)),
            };
            assert!(good, "copy {copy}");
        }
        for track in &file.tracks {
            assert!(track.points.iter().all(|p| in_range(&p.1)), "copy {copy}");
            assert!(track.points.is_sorted_by(|a, b| a.0 <= b.0), "copy {copy}");
        }
    }
    // The test says nothing when every copy is refused.
    assert!(read_count > 0, "no copy was read");
}

#[test]
fn further_files_of_an_archive_are_named_after_the_letters() {
    let read_with = |body: &str, more| {
        let unpacked = Unpacked {
            text: kml(body).into_bytes(),
            more,
        };
        read(unpacked, Limits::of_program(0), &Progress::default())
    };
    let body = format!("<NetworkLink/>{}", place("1,2"));
    for (more, line) in [
        (1, "1 more KML file in the archive is not opened."),
        (2, "2 more KML files in the archive are not opened."),
    ] {
        let Ok(file) = read_with(&body, more) else {
            panic!("not read");
        };
        assert_eq!(file.notes, ["Not shown: 1 network link", line]);
    }
    assert_eq!(
        said(read_with("<NetworkLink/>", 2)),
        "The KML file holds nothing that the map can show. Not shown: 1 network link. \
         2 more KML files in the archive are not opened."
    );
}

const COMMAS: &str = "Some coordinates have no blanks between the places: every three numbers are read as one place.";

#[test]
fn places_that_only_commas_part_are_read_by_threes() {
    for (coordinates, places) in [
        ("1,2,0,3,4,0", 2),
        ("1,2,0, 3,4,0", 2),
        ("1,2,0,3,4,0 5,6", 3),
        ("1,2,0,3,4,0,5,6,0", 3),
    ] {
        let file = file(&placemark(&line_string(coordinates)));
        let expected = [[1.0, 2.0], [3.0, 4.0], [5.0, 6.0]][..places].to_vec();
        assert!(
            geometries(&file) == [&Geometry::Line(expected)],
            "{coordinates}"
        );
        assert_eq!(file.coordinates, places, "{coordinates}");
        assert_eq!(file.notes, [COMMAS], "{coordinates}");
    }
}

#[test]
fn other_runs_of_commas_leave_out_their_shape() {
    for bad in [
        line_string("1,2,0,3"),
        line_string("1,2,0,3,4"),
        line_string("1,2,0,3,4,0,5"),
        line_string("1,2,0,3,4,0,5,6"),
        line_string("1,2,0,3,91,0"),
        point("1,2,0,3,4,0"),
    ] {
        let file = file(&format!("{}{}", place("1,2"), placemark(&bad)));
        assert_eq!(shapes(&file).len(), 1, "{bad}");
        assert!(
            file.notes[0].starts_with("Not shown: 1 shape with bad coordinates"),
            "{bad}"
        );
    }
}

#[test]
fn each_place_of_a_run_counts_for_the_limit() {
    let text = kml(&placemark(&line_string("1,2,0,3,4,0"))).into_bytes();
    let progress = Progress::default();
    assert!(read_text(text.clone(), 2, &progress).is_ok());
    let limit = "Too many points: the limit for all open files is 1.";
    assert_eq!(said(read_text(text, 1, &progress)), limit);
}

/// An element of the name `S` with a place, hidden and in a style.
const NAMED: &str = "<S><name>a</name><visibility>0</visibility><styleUrl>#c</styleUrl>\
                     <Point><coordinates>1,2</coordinates></Point></S>";

#[test]
fn an_element_that_a_schema_names_is_a_placemark() {
    let schema = r#"<Schema parent="Placemark" name="S"/>"#;
    let style = shared_style("c", "ff0000ff");
    for body in [
        format!("{style}{schema}{NAMED}"),
        format!("{style}<Folder>{NAMED}</Folder>{schema}"),
    ] {
        let file = file(&body);
        assert!(
            geometries(&file) == [&Geometry::Place([1.0, 2.0])],
            "{body}"
        );
        assert_eq!(shapes(&file)[0].name.as_deref(), Some("a"));
        assert_eq!(shapes(&file)[0].look.line, Some([255, 0, 0, 255]));
        assert!(file.groups[0].hidden);
        assert!(file.notes.is_empty());
    }
}

#[test]
fn a_schema_of_another_parent_or_with_a_name_of_kml_changes_nothing() {
    for schema in [
        r#"<Schema parent="Folder" name="S"/>"#,
        r#"<Schema name="S"/>"#,
        r#"<Schema parent="Placemark"/>"#,
    ] {
        let file = file(&format!("{}{schema}{NAMED}", place("3,4")));
        assert_eq!(shapes(&file).len(), 1, "{schema}");
    }
    // A folder stays a folder, and a picture stays a picture that is left out.
    let body = format!(
        "<Schema parent=\"Placemark\" name=\"Folder\"/>\
         <Schema parent=\"Placemark\" name=\"GroundOverlay\"/>{}{}<GroundOverlay>{}</GroundOverlay>",
        folder("f", &place("1,2")),
        folder("g", &place("3,4")),
        point("5,6"),
    );
    let read = file(&body);
    assert_eq!(group_names(&read), [Some("f"), Some("g")]);
    assert_eq!(read.notes, ["Not shown: 1 picture over the ground"]);
    let schema = r#"<Schema parent="Placemark" name="S"/>"#;
    let inside = format!("<description>{NAMED}</description>");
    let read = file(&format!("{schema}{}{inside}", place("3,4")));
    assert_eq!(shapes(&read).len(), 1);
}
