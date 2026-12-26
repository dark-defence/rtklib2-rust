//! The files are built here from made-up places and read by the reader of the program.
//! Expected values come from distances on the WGS84 ellipsoid and counts of pieces by
//! hand.

use crate::map::path::LINES_HERE;
use eframe::egui::{Rect, Vec2};

use super::*;
use crate::kml::read;
use crate::kmz::Unpacked;
use crate::map::projection::Camera;
use crate::solution_file::Limits;

/// The size of the made-up view in points.
const SIZE: Vec2 = Vec2::new(1000.0, 620.0);

/// The degrees of longitude of 2,000 m on the equator: 2,000 / 6,378,137 rad. In a view
/// 20 km wide and 1,000 points wide a point is 20 m, so this is 100 points.
const EAST_2_KM: f64 = 0.017_966_305_6;

const COLOURS: Colours = Colours {
    own: Color32::from_rgb(1, 2, 3),
    own_area: Color32::from_rgb(4, 5, 6),
    edge: Color32::from_rgb(7, 8, 9),
};

/// The view over `[longitude, latitude]` of `width_m`.
fn view([lon, lat]: [f64; 2], width_m: f64) -> Projection {
    let camera = Camera {
        lat: lat.to_radians(),
        lon: lon.to_radians(),
        width_m,
    };
    Projection::new(camera, Rect::from_min_size(Pos2::ZERO, SIZE))
}

/// The usual view: over (0, 0), 20 km wide, its middle at (500, 310).
fn near() -> Projection {
    view([0.0, 0.0], 20_000.0)
}

/// All sets of a file.
fn everything(prepared: &Prepared) -> Vec<Wanted<'_>> {
    let groups = prepared.groups.iter();
    let tracks = prepared.tracks.iter().map(|t| &t.shapes);
    groups
        .flat_map(|g| [&g.areas, &g.lines, &g.places])
        .chain(tracks)
        .map(|shapes| Wanted {
            shapes,
            named: true,
            unnamed: None,
        })
        .collect()
}

fn drawn(projection: &Projection, prepared: &Prepared) -> Drawing {
    draw(projection, &everything(prepared), COLOURS)
}

/// The points and the stroke of each line.
fn paths(shapes: &[Shape]) -> Vec<(&[Pos2], f32, Color32)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) => match path.stroke.color {
                eframe::egui::epaint::ColorMode::Solid(colour) => {
                    Some((path.points.as_slice(), path.stroke.width, colour))
                }
                eframe::egui::epaint::ColorMode::UV(_) => None,
            },
            _ => None,
        })
        .collect()
}

fn meshes(shapes: &[Shape]) -> Vec<&Mesh> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Mesh(mesh) => Some(mesh.as_ref()),
            _ => None,
        })
        .collect()
}

/// How many triangles of the meshes hold the place.
fn covering(meshes: &[&Mesh], at: Pos2) -> usize {
    let holds = |mesh: &Mesh, triangle: &[u32]| {
        let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize].pos);
        let side = |p: Pos2, q: Pos2| (q.x - p.x) * (at.y - p.y) - (q.y - p.y) * (at.x - p.x);
        let sides = [side(a, b), side(b, c), side(c, a)];
        sides.iter().all(|s| *s > 0.0) || sides.iter().all(|s| *s < 0.0)
    };
    meshes
        .iter()
        .map(|mesh| mesh.indices.chunks(3).filter(|t| holds(mesh, t)).count())
        .sum()
}

fn assert_at(point: Pos2, [x, y]: [f32; 2]) {
    assert!(point.distance(Pos2::new(x, y)) < 0.01, "{point:?} {x} {y}");
}

/// A rectangle around the middle of the view, its sides `width` and `height` points.
fn rectangle(width: f64, height: f64) -> [[f64; 2]; 4] {
    // A degree of latitude on the equator is 110,574 m (WGS 84).
    let x = width / 2.0 * 20.0 / 111_319.49;
    let y = height / 2.0 * 20.0 / 110_574.0;
    [[-x, -y], [x, -y], [x, y], [-x, y]]
}

/// The made-up file with `body` inside its root.
fn kml_file(body: &str) -> KmlFile {
    let text = format!(
        "<kml xmlns=\"http://www.opengis.net/kml/2.2\" \
         xmlns:gx=\"http://www.google.com/kml/ext/2.2\">{body}</kml>"
    );
    let unpacked = Unpacked {
        text: text.into_bytes(),
        more: 0,
    };
    match read(unpacked, Limits::of_program(0), &Progress::default()) {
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

// A track with times is drawn as a track, not as a shape: no line is made of it. Made,
// these 100 steps of 170 degrees would be some 1.9 million points.
#[test]
fn no_line_is_made_of_a_track_with_times() {
    let places: Vec<_> = (0..=100)
        .map(|i| [if i % 2 == 0 { 0.0 } else { 170.0 }, 0.0])
        .collect();
    let whens: String = (0..places.len())
        .map(|i| format!("<when>2026-05-03T10:{:02}:{:02}Z</when>", i / 60, i % 60))
        .collect();
    let coords: String = places
        .iter()
        .map(|[x, y]| format!("<gx:coord>{x} {y}</gx:coord>"))
        .collect();
    let body = placemark(&format!("<gx:Track>{whens}{coords}</gx:Track>"));
    let before = LINES_HERE.get();
    let prepared = prepared(&body);
    assert_eq!(LINES_HERE.get(), before);
    assert_eq!(prepared.tracks.len(), 1);
    assert!(prepared.tracks[0].timed.is_some());
    assert_eq!(prepared.tracks[0].shapes.len(), 0);
    assert!(!prepared.notes.iter().any(|note| note == LONG_LINES_TEXT));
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
    // One place, two of the line and four of the square.
    assert_eq!(prepared.coordinates, 7);
    assert!(!group.hidden);
    let short = format!("{}...", "n".repeat(40));
    assert_eq!(group.places.items[0].name.as_deref(), Some(short.as_str()));
}

#[test]
fn a_track_past_twenty_is_a_line_and_one_of_one_place_a_dot() {
    let twenty = placemark(&track(&[[0.0, 0.0], [0.001, 0.0]])).repeat(20);
    let two = placemark(&format!(
        "<name>walk</name>{}",
        track(&[[0.0, 0.0], [0.001, 0.0]])
    ));
    let one = placemark(&format!(
        "<visibility>0</visibility>{}",
        track(&[[1.0, 2.0]])
    ));
    let prepared = prepared(&format!("{twenty}{two}{one}"));
    assert!(prepared.groups.is_empty());
    let tracks = &prepared.tracks;
    assert_eq!(tracks.len(), 22);
    for track in &tracks[..20] {
        assert!(track.timed.is_some() && track.shapes.len() == 0);
    }
    let rest = &tracks[20..];
    assert!(rest.iter().all(|track| track.timed.is_none()));
    assert_eq!((rest[0].points, rest[1].points), (2, 1));
    assert_eq!((rest[0].hidden, rest[1].hidden), (false, true));
    assert_eq!((&*rest[0].name, &*rest[1].name), ("walk", "Track 22"));
    assert!(matches!(rest[0].shapes.items[0].form, Form::Line(_)));
    assert!(matches!(rest[1].shapes.items[0].form, Form::Dot(_)));
    assert_eq!(prepared.notes, ["2 more tracks are shown as lines."]);
}

#[test]
fn a_line_has_its_edge_under_it() {
    let prepared = prepared(&placemark(&line_string(&[[0.0, 0.0], [EAST_2_KM, 0.0]])));
    let drawing = drawn(&near(), &prepared);
    let paths = paths(&drawing.lines);
    let strokes: Vec<_> = paths
        .iter()
        .map(|(_, width, colour)| (*width, *colour))
        .collect();
    assert_eq!(strokes, [(3.5, COLOURS.edge), (1.5, COLOURS.own)]);
    for (points, _, _) in paths {
        assert_at(points[0], [500.0, 310.0]);
        assert_at(*points.last().expect("an end"), [600.0, 310.0]);
        assert!(points.iter().all(|p| p.x >= 499.99 && p.x <= 600.01));
    }
}

// 1,000 km to each side of the view: one part, cut 10 points outside of it.
#[test]
fn a_line_through_the_view_is_cut_at_its_edges() {
    let far = EAST_2_KM * 500.0;
    let prepared = prepared(&placemark(&line_string(&[[-far, 0.0], [far, 0.0]])));
    let drawing = drawn(&near(), &prepared);
    let paths = paths(&drawing.lines);
    assert_eq!(paths.len(), 2);
    for (points, _, _) in paths {
        assert_at(points[0], [-10.0, 310.0]);
        assert_at(*points.last().expect("an end"), [1010.0, 310.0]);
    }
}

// The view over the date line, 20 km wide: each end of the line is 0.01 degrees, which
// is 1,113.2 m or 55.66 points, from its middle.
#[test]
fn a_line_over_the_date_line_goes_the_short_way() {
    for east in [-179.99, 180.01] {
        let prepared = prepared(&placemark(&line_string(&[[179.99, 0.0], [east, 0.0]])));
        let drawing = drawn(&view([180.0, 0.0], 20_000.0), &prepared);
        let paths = paths(&drawing.lines);
        assert_at(paths[0].0[0], [444.34, 310.0]);
        assert_at(*paths[0].0.last().expect("an end"), [555.66, 310.0]);
    }
}

#[test]
fn a_linear_ring_alone_draws_each_side_once() {
    let ring = "<LinearRing><coordinates>0,0 0.01,0 0.01,0.01</coordinates></LinearRing>";
    let drawing = drawn(&near(), &prepared(&placemark(ring)));
    let paths = paths(&drawing.lines);
    assert_eq!(paths.len(), 2);
    let points = paths[1].0;
    assert_at(points[0], [500.0, 310.0]);
    assert_at(*points.last().expect("an end"), [500.0, 310.0]);
    // The sides in points: 55.66 east, 55.29 north and their diagonal.
    let length: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
    assert!((length - 189.4).abs() < 0.1, "{length}");
}

// The area is 100 by 100 points and the hole 40 by 40 about the middle of the view.
#[test]
fn an_area_with_a_hole_is_filled_around_it() {
    let area = polygon(&rectangle(100.0, 100.0), &[&rectangle(40.0, 40.0)]);
    let drawing = drawn(&near(), &prepared(&placemark(&area)));
    let meshes = meshes(&drawing.areas);
    for (at, times) in [
        ([460.0, 311.0], 1),
        ([540.0, 290.0], 1),
        ([501.0, 345.0], 1),
        ([501.0, 311.0], 0),
        ([560.0, 311.0], 0),
    ] {
        assert_eq!(covering(&meshes, at.into()), times, "{at:?}");
    }
    assert_eq!(paths(&drawing.areas).len(), 2);
}

/// The counts of meshes and of lines of a shape with a style.
fn counts(style: &str, shape: &str) -> (usize, usize, usize) {
    let prepared = prepared(&placemark(&format!("<Style>{style}</Style>{shape}")));
    let drawing = drawn(&near(), &prepared);
    (
        meshes(&drawing.areas).len(),
        paths(&drawing.areas).len(),
        paths(&drawing.lines).len(),
    )
}

#[test]
fn what_a_file_switches_off_is_not_drawn() {
    let square = polygon(&rectangle(100.0, 100.0), &[]);
    let line = line_string(&[[0.0, 0.0], [EAST_2_KM, 0.0]]);
    let no_fill = "<PolyStyle><fill>0</fill></PolyStyle>";
    let no_outline = "<PolyStyle><outline>0</outline></PolyStyle>";
    let neither = "<PolyStyle><fill>0</fill><outline>0</outline></PolyStyle>";
    let unseen = "<LineStyle><color>00ffffff</color></LineStyle>";
    assert_eq!(counts(no_fill, &square), (0, 1, 0));
    assert_eq!(counts(no_outline, &square), (1, 0, 0));
    assert_eq!(counts(neither, &square), (0, 0, 0));
    assert_eq!(counts(unseen, &line), (0, 0, 0));
    assert_eq!(counts(unseen, &square), (1, 0, 0));
    // A set that is not wanted is not drawn, and the other ones are.
    let prepared = prepared(&format!("{}{}", placemark(&square), placemark(&line)));
    let group = &prepared.groups[0];
    let wanted = [Wanted {
        shapes: &group.lines,
        named: true,
        unnamed: None,
    }];
    let drawing = draw(&near(), &wanted, COLOURS);
    assert_eq!((drawing.areas.len(), drawing.lines.len()), (0, 2));
}

// Behind the Earth nothing is seen.
#[test]
fn shapes_on_the_other_side_of_the_earth_are_not_drawn() {
    let line = line_string(&[[180.0, 0.0], [180.0 - EAST_2_KM, 0.0]]);
    let square = polygon(&[[179.0, -1.0], [180.0, -1.0], [180.0, 1.0]], &[]);
    let prepared = prepared(&format!("{}{}", placemark(&line), placemark(&square)));
    let drawing = drawn(&near(), &prepared);
    assert!(drawing.lines.is_empty() && drawing.areas.is_empty());
}

// The border of the area from 170 W to 170 E lies behind the Earth, or far beside the
// view: the whole view is inside.
#[test]
fn an_area_around_the_earth_fills_a_near_view() {
    let ring = [
        [-170.0, -80.0],
        [0.0, -80.0],
        [170.0, -80.0],
        [170.0, 80.0],
        [0.0, 80.0],
        [-170.0, 80.0],
    ];
    let drawing = drawn(&near(), &prepared(&placemark(&polygon(&ring, &[]))));
    let meshes = meshes(&drawing.areas);
    for at in [[1.0, 1.0], [501.0, 311.0], [999.0, 619.0]] {
        assert_eq!(covering(&meshes, at.into()), 1, "{at:?}");
    }
}

/// The middles and radii of the circles.
fn circles(shapes: &[Shape]) -> Vec<(Pos2, f32, Color32)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Circle(c) => Some((c.center, c.radius, c.fill)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_place_is_a_dot_on_its_edge() {
    let drawing = drawn(&near(), &prepared(&placemark(&point([EAST_2_KM, 0.0]))));
    let circles = circles(&drawing.dots);
    let looks: Vec<_> = circles.iter().map(|c| (c.1, c.2)).collect();
    assert_eq!(looks, [(5.0, COLOURS.edge), (3.6, COLOURS.own)]);
    for (middle, _, _) in circles {
        assert_at(middle, [600.0, 310.0]);
    }
    let behind = drawn(
        &near(),
        &prepared(&placemark(&point([180.0 - EAST_2_KM, 0.0]))),
    );
    assert!(behind.dots.is_empty());
}

// The diameter of the ball of a square is its diagonal: 2.9 and 3.1 points.
#[test]
fn an_area_under_3_points_is_a_small_dot() {
    for (diagonal, small) in [(2.9, true), (3.1, false)] {
        let side = diagonal / std::f64::consts::SQRT_2;
        let area = polygon(&rectangle(side, side), &[]);
        let drawing = drawn(&near(), &prepared(&placemark(&area)));
        let circles = circles(&drawing.dots);
        assert_eq!(circles.len(), usize::from(small), "{diagonal}");
        assert_eq!(drawing.areas.is_empty(), small, "{diagonal}");
        if small {
            assert_eq!((circles[0].1, circles[0].2), (2.0, COLOURS.own));
            assert_at(circles[0].0, [500.0, 310.0]);
        }
    }
}

// The line from (0, 0) to (180, 0) has two parts of one point each; the one behind the
// Earth is not seen.
#[test]
fn a_line_between_opposite_places_is_two_small_dots() {
    let line = line_string(&[[0.0, 0.0], [180.0, 0.0]]);
    let drawing = drawn(&near(), &prepared(&placemark(&line)));
    let circles = circles(&drawing.dots);
    assert_eq!(circles.len(), 1);
    assert_at(circles[0].0, [500.0, 310.0]);
}

/// `count` places in rows of 60, the columns and rows 10 points apart.
fn grid(count: u32) -> Prepared {
    let body: String = (0..count)
        .map(|i| {
            let [x, y] = [i % 60, i / 60].map(f64::from);
            let lon = (x - 30.0) * 10.0 * 20.0 / 111_319.49;
            let lat = (y - 25.0) * 10.0 * 20.0 / 110_574.0;
            placemark(&point([lon, lat]))
        })
        .collect();
    prepared(&body)
}

#[test]
fn many_places_are_squares_in_one_mesh() {
    let drawing = drawn(&near(), &grid(1_500));
    assert_eq!(circles(&drawing.dots).len(), 3_000);
    let drawing = drawn(&near(), &grid(1_501));
    assert!(circles(&drawing.dots).is_empty());
    let drawing = drawn(&near(), &grid(3_000));
    let meshes = meshes(&drawing.dots);
    assert_eq!(meshes.len(), 1);
    assert_eq!(meshes[0].vertices.len(), 3_000 * 8);
}

/// The middles of the squares of the fill in a mesh of dots: the second half.
fn squares(mesh: &Mesh) -> Vec<(Pos2, Color32)> {
    let fills = &mesh.vertices[mesh.vertices.len() / 2..];
    fills
        .chunks(4)
        .map(|c| (c[0].pos.lerp(c[3].pos, 0.5), c[0].color))
        .collect()
}

// 86,400 places along 900 points of the equator, green but for one near the middle of
// the file, which shares its cell with green places over it, after it in the file.
#[test]
fn one_dot_of_another_colour_is_not_lost() {
    let style =
        |colour: &str| format!("<Style><IconStyle><color>{colour}</color></IconStyle></Style>");
    let body: String = (0..86_400)
        .map(|i| {
            let colour = if i == 43_296 { "ff0080ff" } else { "ff008800" };
            let lon = (f64::from(i) / 86_400.0 - 0.5) * 9.0 * EAST_2_KM;
            placemark(&format!("{}{}", style(colour), point([lon, 0.0])))
        })
        .collect();
    let drawing = drawn(&near(), &prepared(&body));
    let circles = circles(&drawing.dots);
    let dots = &circles[circles.len() / 2..];
    let orange = Color32::from_rgb(255, 128, 0);
    assert_eq!(dots.iter().filter(|d| d.2 == orange).count(), 1);
    assert!(dots.len() <= 1_000, "{}", dots.len());
}

/// `count` places all over the view, in rows of `columns`: the screen place of each.
fn spread(count: u32, columns: u32, rows: u32) -> impl Fn(u32) -> Pos2 {
    move |i| {
        assert!(i < count);
        let x = f64::from(i % columns) * 999.0 / f64::from(columns - 1);
        let y = f64::from(i / columns) * 619.0 / f64::from(rows - 1);
        Pos2::new(x as f32, y as f32)
    }
}

/// The file of `count` places at their screen places of the usual view, each with the
/// text that `style` gives for it.
fn placed(count: u32, place: impl Fn(u32) -> Pos2, style: impl Fn(u32) -> String) -> Prepared {
    let projection = near();
    let body: String = (0..count)
        .map(|i| {
            let at = projection.ground_at(place(i)).expect("on the ground");
            let at = [at.longitude_rad(), at.latitude_rad()].map(f64::to_degrees);
            placemark(&format!("{}{}", style(i), point(at)))
        })
        .collect();
    prepared(&body)
}

/// Asserts that each of the `count` places lies within 12 points of a dot: the diagonal
/// of a cell of 8 points is 11.3.
fn assert_each_near(count: u32, place: impl Fn(u32) -> Pos2, dots: &[(Pos2, Color32)]) {
    let cell = |at: Pos2| ((at.x / 16.0) as i32, (at.y / 16.0) as i32);
    let mut cells = std::collections::HashMap::<_, Vec<Pos2>>::new();
    for (at, _) in dots {
        cells.entry(cell(*at)).or_default().push(*at);
    }
    for i in 0..count {
        let at = place(i);
        let (x, y) = cell(at);
        let near = (x - 1..=x + 1)
            .flat_map(|x| (y - 1..=y + 1).map(move |y| (x, y)))
            .filter_map(|key| cells.get(&key))
            .flatten()
            .any(|dot| dot.distance(at) <= 12.0);
        assert!(near, "{at:?}");
    }
}

// 200 by 150 places, 5 by 4.15 points apart: cells of 4 points still have over 20,000
// of them, cells of 8 points under 10,000.
#[test]
fn too_many_dots_share_larger_cells() {
    let place = spread(30_000, 200, 150);
    let drawing = drawn(&near(), &placed(30_000, &place, |_| String::new()));
    let meshes = meshes(&drawing.dots);
    assert!(meshes[0].vertices.len() <= 20_000 * 8);
    assert_each_near(30_000, place, &squares(meshes[0]));
}

/// An own colour for each number, as a style of a file.
fn own_colour(kind: &str, i: u32) -> String {
    format!(
        "<Style><{kind}><color>ff{:06x}</color></{kind}></Style>",
        i + 1
    )
}

#[test]
fn dots_of_over_20000_colours_on_one_spot_are_one_dot() {
    let middle = |_| Pos2::new(500.0, 310.0);
    let style = |i| own_colour("IconStyle", i);
    let drawing = drawn(&near(), &placed(20_000, middle, style));
    assert_eq!(meshes(&drawing.dots)[0].vertices.len(), 20_000 * 8);
    let drawing = drawn(&near(), &placed(20_001, middle, style));
    let dots = circles(&drawing.dots);
    assert_eq!(dots.len(), 2);
    // The last place has the colour ff004e21: red 0x21, green 0x4e.
    assert_eq!(dots[1].2, Color32::from_rgb(0x21, 0x4e, 0x00));
}

// 20,001 places of 167 columns and 120 rows. A view of 1,000 by 620 points with its
// margin has 128 by 80 cells of 8 points.
#[test]
fn dots_of_over_20000_colours_all_over_the_view_stay_near_their_places() {
    let place = spread(20_001, 167, 120);
    let style = |i| own_colour("IconStyle", i);
    let drawing = drawn(&near(), &placed(20_001, &place, style));
    let dots = squares(meshes(&drawing.dots)[0]);
    assert!(dots.len() <= 10_240, "{}", dots.len());
    assert_each_near(20_001, place, &dots);
}

// Each line is 2 points long, so it is a small dot.
#[test]
fn small_dots_of_over_20000_colours_are_one_dot() {
    let projection = near();
    let ends = [[500.0, 310.0], [502.0, 310.0]].map(|at| ground(&projection, at));
    let body: String = (0..20_001)
        .map(|i| {
            let line = line_string(&ends);
            placemark(&format!("{}{line}", own_colour("LineStyle", i)))
        })
        .collect();
    let drawing = drawn(&projection, &prepared(&body));
    assert_eq!(circles(&drawing.dots).len(), 1);
}

// With the margin of 5 points: 1,010 by 630 points have 128 by 80 cells of 8, and
// 254 by 159 of 4, over 20,000. 1,930 by 1,090 have 122 by 70 of 16; 3,850 by 2,170
// have 122 by 69 of 32.
#[test]
fn the_largest_cell_follows_the_size_of_the_view() {
    for (width, height, side) in [
        (1000.0, 620.0, 8.0),
        (1920.0, 1080.0, 16.0),
        (3840.0, 2160.0, 32.0),
    ] {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, height));
        assert_eq!(largest_cell(rect), side, "{width}");
    }
}

/// The place on the ground under a point of the screen of the view.
fn ground(projection: &Projection, at: [f64; 2]) -> [f64; 2] {
    let at = Pos2::new(at[0] as f32, at[1] as f32);
    let ground = projection.ground_at(at).expect("on the ground");
    [ground.longitude_rad(), ground.latitude_rad()].map(f64::to_degrees)
}

#[test]
fn a_long_line_is_thinned_until_it_fits() {
    let projection = near();
    let places: Vec<_> = (0..500_000)
        .map(|i| {
            let x = 100.0 + 800.0 * f64::from(i) / 499_999.0;
            ground(&projection, [x, if i % 2 == 0 { 300.0 } else { 310.0 }])
        })
        .collect();
    let drawing = drawn(&projection, &prepared(&placemark(&line_string(&places))));
    assert_eq!(drawing.missing, 0);
    let paths = paths(&drawing.lines);
    let points = paths[1].0;
    assert!(points.len() <= 20_000, "{}", points.len());
    assert_at(points[0], [100.0, 300.0]);
    assert_at(*points.last().expect("an end"), [900.0, 310.0]);
}

/// The number of vertices of the meshes.
fn vertices(shapes: &[Shape]) -> usize {
    meshes(shapes).iter().map(|mesh| mesh.vertices.len()).sum()
}

// Two points each: 10,000 lines fill the limit of 20,000 points.
#[test]
fn lines_past_the_limit_are_small_dots_and_counted() {
    let projection = near();
    let body: String = (0..30_000)
        .map(|i| {
            let [x, y] = [
                f64::from(i % 150) * 6.0 + 20.0,
                f64::from(i / 150) * 3.0 + 5.0,
            ];
            let ends = [x, x + 5.0].map(|x| ground(&projection, [x, y]));
            placemark(&line_string(&ends))
        })
        .collect();
    let drawing = drawn(&projection, &prepared(&body));
    assert_eq!(paths(&drawing.lines).len(), 2 * 10_000);
    assert_eq!(drawing.missing, 20_000);
    assert_eq!(vertices(&drawing.dots), 20_000 * 4);
}

// A rectangle of 8 by 6 points has a diameter of 10, so its step stays 1.5 points and
// its corners stay.
#[test]
fn areas_past_the_limit_are_small_dots_and_the_others_keep_their_corners() {
    let projection = near();
    let body: String = (0..5_000)
        .map(|i| {
            let [x, y] = [
                f64::from(i % 100) * 10.0 + 1.0,
                f64::from(i / 100) * 12.0 + 7.0,
            ];
            let corners = [[x, y], [x + 8.0, y], [x + 8.0, y + 6.0], [x, y + 6.0]];
            let corners = corners.map(|at| ground(&projection, at));
            placemark(&polygon(&corners, &[]))
        })
        .collect();
    let drawing = drawn(&projection, &prepared(&body));
    let drawn = meshes(&drawing.areas).len();
    let outlines = paths(&drawing.areas);
    assert_eq!(outlines.len(), drawn);
    assert!(outlines.iter().all(|(points, _, _)| points.len() == 5));
    let points: usize = outlines.iter().map(|(points, _, _)| points.len()).sum();
    assert!(vertices(&drawing.areas) / 4 + points <= 20_000);
    assert!(drawn > 2_000, "{drawn}");
    assert_eq!(drawn + drawing.missing, 5_000);
    assert_eq!(vertices(&drawing.dots), drawing.missing * 4);
}

// A star of 2,001 points drawn in one line crosses itself millions of times, more than
// the fill takes on. It lies over a square, so it takes from the budget first. Its
// outline is drawn though the file switches it off, and the square is filled.
#[test]
fn a_tangled_area_keeps_its_outline_and_the_next_one_is_filled() {
    let projection = view([0.0, 0.0], 2_000.0);
    let star: Vec<_> = (0..2_001)
        .map(|i| {
            let angle = std::f64::consts::TAU * f64::from(i * 1_000 % 2_001) / 2_001.0;
            ground(
                &projection,
                [500.0 + 450.0 * angle.cos(), 310.0 + 300.0 * angle.sin()],
            )
        })
        .collect();
    let square = [[20.0, 20.0], [60.0, 20.0], [60.0, 60.0], [20.0, 60.0]];
    let square = square.map(|at| ground(&projection, at));
    let no_outline = "<Style><PolyStyle><outline>0</outline></PolyStyle></Style>";
    let body = format!(
        "{}{}",
        placemark(&polygon(&square, &[])),
        placemark(&format!("{no_outline}{}", polygon(&star, &[]))),
    );
    let drawing = drawn(&projection, &prepared(&body));
    assert_eq!(drawing.missing, 1);
    let meshes = meshes(&drawing.areas);
    assert_eq!(meshes.len(), 1);
    assert_eq!(covering(&meshes, Pos2::new(41.0, 33.0)), 1);
    let outlines = paths(&drawing.areas);
    assert_eq!(outlines.len(), 2);
    assert!(outlines[1].0.len() > 2_000, "{}", outlines[1].0.len());
}

/// `count` places, each with its number as name, in rows of 30.
fn named_places(count: u32) -> Prepared {
    let body: String = (0..count)
        .map(|i| {
            let [x, y] = [i % 30, i / 30].map(f64::from);
            let at = [(x - 15.0) * 0.002, (y - 5.0) * 0.002];
            placemark(&format!("<name>{i}</name>{}", point(at)))
        })
        .collect();
    prepared(&body)
}

// The last place of the file lies on top. A place 3 points beside the view has a dot
// that reaches into it, and no name.
#[test]
fn the_top_200_places_have_names() {
    let projection = near();
    let prepared = named_places(300);
    let drawing = drawn(&projection, &prepared);
    let names: Vec<_> = drawing.names.iter().map(|n| n.text.to_string()).collect();
    let expected: Vec<_> = (100..300).rev().map(|i| i.to_string()).collect();
    assert_eq!(names, expected);
    let dots = circles(&drawing.dots);
    assert_eq!(Some(drawing.names[0].at), dots.last().map(|d| d.0));
    let beside = ground(&projection, [0.0, 310.0]);
    // 3 points are 60 m, west of the first point of the view.
    let beside = [beside[0] - 60.0 / 111_319.49, beside[1]];
    let body = placemark(&format!("<name>out</name>{}", point(beside)));
    let outside = drawn(&projection, &self::prepared(&body));
    let dots = circles(&outside.dots);
    assert_eq!(dots.len(), 2);
    assert_at(dots[0].0, [-3.0, 310.0]);
    assert!(outside.names.is_empty());
    let wanted = [Wanted {
        shapes: &prepared.groups[0].places,
        named: false,
        unnamed: None,
    }];
    assert!(draw(&projection, &wanted, COLOURS).names.is_empty());
}

#[test]
fn the_colours_of_the_program_follow_the_map() {
    let yellow = Color32::from_rgb(0xe3, 0xcb, 0x6e);
    let dark = Colours::of(true);
    assert_eq!(
        (dark.own, dark.edge),
        (yellow, Color32::from_black_alpha(217))
    );
    let light = Colours::of(false);
    let gold = Color32::from_rgb(0x8a, 0x6a, 0x00);
    assert_eq!(
        (light.own, light.edge),
        (gold, Color32::from_white_alpha(230))
    );
    for colours in [dark, light] {
        let [r, g, b, _] = colours.own.to_array();
        assert_eq!(
            colours.own_area,
            Color32::from_rgba_unmultiplied(r, g, b, 18)
        );
    }
}

// Colours of a file are alpha, blue, green, red: `80ff0000` is blue at half opacity.
#[test]
fn a_shape_has_the_colour_of_the_file_or_of_the_program() {
    let style = "<Style><LineStyle><color>80ff0000</color></LineStyle>\
                 <PolyStyle><color>800000ff</color></PolyStyle>\
                 <IconStyle><color>ff00ff00</color></IconStyle></Style>";
    let square = polygon(&rectangle(100.0, 100.0), &[]);
    let shapes = [
        line_string(&[[0.0, 0.0], [EAST_2_KM, 0.0]]),
        square,
        point([0.0, 0.0]),
    ];
    let blue = Color32::from_rgba_unmultiplied(0, 0, 255, 128);
    let red = Color32::from_rgba_unmultiplied(255, 0, 0, 128);
    let green = Color32::from_rgb(0, 255, 0);
    for (style, [line, area, dot]) in [
        (style, [blue, red, green]),
        ("", [COLOURS.own, COLOURS.own_area, COLOURS.own]),
    ] {
        let body: String = shapes
            .iter()
            .map(|shape| placemark(&format!("{style}{shape}")))
            .collect();
        let drawing = drawn(&near(), &prepared(&body));
        assert_eq!(paths(&drawing.lines)[1].2, line);
        assert_eq!(paths(&drawing.areas)[0].2, line);
        assert_eq!(meshes(&drawing.areas)[0].vertices[0].color, area);
        assert_eq!(circles(&drawing.dots)[1].2, dot);
    }
}

// Two lines and two places: edges first, then what is in them.
#[test]
fn edges_lie_under_lines_and_under_dots() {
    let line = |y: f64| placemark(&line_string(&[[0.0, y], [EAST_2_KM, y]]));
    let body = format!(
        "{}{}{}{}",
        line(0.0),
        line(0.01),
        placemark(&point([0.02, 0.0])),
        placemark(&point([0.03, 0.0])),
    );
    let drawing = drawn(&near(), &prepared(&body));
    let widths: Vec<_> = paths(&drawing.lines).iter().map(|p| p.1).collect();
    assert_eq!(widths, [3.5, 3.5, 1.5, 1.5]);
    let radii: Vec<_> = circles(&drawing.dots).iter().map(|c| c.1).collect();
    assert_eq!(radii, [5.0, 5.0, 3.6, 3.6]);
}

// Two folders with a place on one spot: the second set lies on top.
#[test]
fn of_two_dots_on_one_spot_the_upper_one_wins() {
    let folder = |name: &str, colour: &str| {
        let style = format!("<Style><IconStyle><color>{colour}</color></IconStyle></Style>");
        let named = format!("<name>{name}</name>{style}{}", point([0.0, 0.0]));
        format!("<Folder>{}</Folder>", placemark(&named))
    };
    let one = format!("{}{}", folder("A", "ff008800"), folder("B", "ff008800"));
    let drawing = drawn(&near(), &prepared(&one));
    assert_eq!(circles(&drawing.dots).len(), 2);
    let names: Vec<_> = drawing.names.iter().map(|n| n.text.as_ref()).collect();
    assert_eq!(names, ["B"]);
    let two = format!("{}{}", folder("A", "ff008800"), folder("B", "ff0000ff"));
    let drawing = drawn(&near(), &prepared(&two));
    let colours: Vec<_> = circles(&drawing.dots).iter().map(|c| c.2).collect();
    let green = Color32::from_rgb(0, 0x88, 0);
    let red = Color32::from_rgb(0xff, 0, 0);
    assert_eq!(colours, [COLOURS.edge, COLOURS.edge, green, red]);
}

// The upper place has no name, the lower one on the same spot has one.
#[test]
fn a_dot_without_a_name_takes_the_one_under_it() {
    let folder = |inside: &str| format!("<Folder>{}</Folder>", placemark(inside));
    let under = folder(&format!("<name>low</name>{}", point([0.0, 0.0])));
    let prepared = prepared(&format!("{under}{}", folder(&point([0.0, 0.0]))));
    let drawing = drawn(&near(), &prepared);
    assert_eq!(circles(&drawing.dots).len(), 2);
    let names: Vec<_> = drawing.names.iter().map(|n| n.text.as_ref()).collect();
    assert_eq!(names, ["low"]);
    let wanted: Vec<_> = prepared
        .groups
        .iter()
        .enumerate()
        .map(|(i, group)| Wanted {
            shapes: &group.places,
            named: i > 0,
            unnamed: None,
        })
        .collect();
    assert!(draw(&near(), &wanted, COLOURS).names.is_empty());
}
