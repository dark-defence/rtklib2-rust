//! Reads KML text (OGC KML 2.2, 07-147r2; KML 2.3, 12-007r2) into the places, lines,
//! areas and tracks that a map can show.
//!
//! Elements are known by their local name, so every namespace of KML 2.0 to 2.3, the
//! `gx` one and none are read alike. Only `kml`, `Document`, `Folder`, `Placemark`,
//! `MultiGeometry` and `MultiTrack` are gone into: what stands inside `ExtendedData`,
//! `Update` or a description is no shape. An element that a `Schema` with the parent
//! `Placemark` names counts as a `Placemark`. Nothing that the text names is opened.
//!
//! The text is a claim of a file. No error and no note holds a name, a place or an
//! address of it, only numbers of lines and counts.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

use roxmltree::{Document, Node};
use rtklib2_core::time::{CalendarFields, Time};

use crate::job::Progress;
use crate::kmz::Unpacked;
use crate::solution_file::{Failure, Limits, grouped, message};
use crate::xml_limits;

mod style;

use style::Styles;
pub(crate) use style::{Look, WIDTH_DEFAULT};

#[cfg(test)]
mod tests;

/// The most coordinates of one file (start value, `untested`).
pub(crate) const COORDINATES_MAX: usize = 1_000_000;

/// The text for a file with more coordinates than may come.
pub(crate) const TOO_MANY_COORDINATES_TEXT: &str = "The file has more than 1,000,000 coordinates.";

const UTF16_TEXT: &str = "The KML text is in UTF-16; save it as UTF-8.";
const NOT_KML_TEXT: &str = "The file is not a KML file.";
const NOTHING_TEXT: &str = "The KML file holds nothing that the map can show.";

/// The note for a file with heights that are meant to lift a shape off the ground.
pub(crate) const HEIGHTS_TEXT: &str = "Heights are not shown: the map is flat.";

/// The note for text with bytes that are not UTF-8.
pub(crate) const LETTERS_TEXT: &str = "Some letters cannot be read.";

/// The note for places that only commas part.
const COMMAS_TEXT: &str = "Some coordinates have no blanks between the places: every three numbers are read as one place.";

/// The elements that are not shown: their names, and the words for one and for more.
const LEFT_OUT: [(&[&str], &str, &str); 6] = [
    (
        &["NetworkLink", "NetworkLinkControl"],
        "network link",
        "network links",
    ),
    (
        &["GroundOverlay"],
        "picture over the ground",
        "pictures over the ground",
    ),
    (
        &["ScreenOverlay"],
        "picture over the screen",
        "pictures over the screen",
    ),
    (&["PhotoOverlay"], "photo", "photos"),
    (&["Model"], "3D model", "3D models"),
    (&["Tour"], "tour", "tours"),
];

/// The lines of bad shapes that the note names.
const BAD_LINES_NAMED: usize = 5;

/// The days of each month of a year that is not a leap year.
const DAYS_IN_MONTH: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
const FEBRUARY: u32 = 2;
const HOURS_PER_DAY: u32 = 24;
const MINUTES_PER_HOUR: u32 = 60;
const SECONDS_PER_MINUTE: u32 = 60;
/// The farthest zone from UTC (XML Schema part 2, 3.2.7.3: `dateTime`), in hours.
const ZONE_HOURS_MAX: u32 = 14;

/// The most characters of a name; a longer one ends in `...`.
const NAME_CHARS_MAX: usize = 200;

/// The elements, or the groups of them, after which the flag to stop is looked at.
const LOOK_EVERY_ELEMENTS: usize = 1_000;

/// The blanks of KML between numbers and tuples.
const BLANKS: [char; 4] = [' ', '\t', '\r', '\n'];
/// The numbers of a place with a height.
const NUMBERS_MAX: usize = 3;

/// The largest latitude, north or south (degrees).
const LATITUDE_MAX: f64 = 90.0;
/// The largest longitude, east or west (degrees): a whole turn, for files that count the
/// longitude from 0 to 360.
const LONGITUDE_MAX: f64 = 360.0;

/// The different places that a ring has at least.
const RING_PLACES_MIN: usize = 3;
/// The places that a line has at least (KML 2.3, 10.7.3).
const LINE_PLACES_MIN: usize = 2;

/// Longitude and latitude in degrees, as the file gives them.
pub(crate) type LonLat = [f64; 2];

/// What a KML text holds. No type here has `Debug`: names and places are content of the
/// file.
pub(crate) struct KmlFile {
    /// The shapes, in the groups that a list shows. No group is empty.
    pub(crate) groups: Vec<Group>,
    /// The tracks with usable times. They are in no group.
    pub(crate) tracks: Vec<KmlTrack>,
    /// What a user is told about the parts that are not shown as the file has them.
    pub(crate) notes: Vec<String>,
    /// The coordinates that were read.
    pub(crate) coordinates: usize,
}

/// The shapes of one folder, or the ones beside the folders.
pub(crate) struct Group {
    /// The name of the folder; `None` without one and for the shapes beside folders.
    pub(crate) name: Option<Arc<str>>,
    /// The group holds the shapes beside the folders, not the ones of a folder.
    pub(crate) beside: bool,
    /// The file hides every shape of the group.
    pub(crate) hidden: bool,
    /// The shapes, in the order of the file.
    pub(crate) shapes: Vec<Shape>,
}

/// One place, line or area.
pub(crate) struct Shape {
    /// The name of its `Placemark`, shared by all pieces of it.
    pub(crate) name: Option<Arc<str>>,
    /// Where it is.
    pub(crate) geometry: Geometry,
    /// How the file wants it drawn.
    pub(crate) look: Look,
}

/// The places of a shape.
#[derive(PartialEq)]
pub(crate) enum Geometry {
    /// One place.
    Place(LonLat),
    /// Two or more places. A ring that is a line ends with its first place.
    Line(Vec<LonLat>),
    /// Borders of an area. The first place of a ring is not repeated at its end.
    Area {
        outer: Vec<LonLat>,
        holes: Vec<Vec<LonLat>>,
    },
}

/// A track with a time for each place.
pub(crate) struct KmlTrack {
    /// The name of its `Placemark`.
    pub(crate) name: Option<Arc<str>>,
    /// The file hides it.
    pub(crate) hidden: bool,
    /// The colour of its line: red, green, blue, alpha.
    pub(crate) line: Option<[u8; 4]>,
    /// GPS time and place; the time does not go back. One or more.
    pub(crate) points: Vec<(Time, LonLat)>,
}

/// Reads the KML text of `unpacked`. A file may hold [`COORDINATES_MAX`] coordinates,
/// and no more than the open points of `limits` leave free.
pub(crate) fn read(
    unpacked: Unpacked,
    limits: Limits,
    progress: &Progress,
) -> Result<KmlFile, Failure> {
    let Unpacked { text, more } = unpacked;
    let more_files = counted_note(
        more,
        "more KML file in the archive is not opened.",
        "more KML files in the archive are not opened.",
    );
    if text.starts_with(&[0xff, 0xfe]) || text.starts_with(&[0xfe, 0xff]) {
        return Err(message(UTF16_TEXT));
    }
    // Numbers are ASCII, so bytes that are not UTF-8 move no place.
    let (text, replaced) = match String::from_utf8(text) {
        Ok(text) => (text, false),
        Err(error) => (String::from_utf8_lossy(error.as_bytes()).into_owned(), true),
    };
    xml_limits::check(&text, progress)?;
    let document = Document::parse(&text).map_err(|error| damaged(&text, &error))?;
    let root = document.root_element();
    if root.tag_name().name() != "kml" {
        return Err(message(NOT_KML_TEXT));
    }
    let mut reader = Reader {
        document: &document,
        progress,
        limits,
        coordinates: 0,
        elements: 0,
        styles: Styles::default(),
        placemarks: HashSet::new(),
        tracks: Vec::new(),
        tally: Tally::default(),
    };
    reader.look()?;
    for node in document.descendants() {
        reader.look()?;
        reader.styles.add(node);
        reader.placemarks.extend(placemark_name(node));
    }
    let mut top = Folder::default();
    reader.container(root, false, &mut top)?;
    let (groups, hidden_shapes) = groups(top);
    let mut tally = reader.tally;
    let missing_styles = reader.styles.missing();
    let not_shown = tally.not_shown(missing_styles);
    let no_track = reader.tracks.is_empty();
    if groups.is_empty() && no_track {
        // A full stop parts the list of what is not shown from the next sentence.
        let not_shown = not_shown.map(|list| match more_files {
            Some(_) => list + ".",
            None => list,
        });
        let parts = [Some(NOTHING_TEXT.to_owned()), not_shown, more_files];
        return Err(message(
            parts.into_iter().flatten().collect::<Vec<_>>().join(" "),
        ));
    }
    let mut notes = Vec::from_iter(not_shown);
    notes.extend(tally.heights.then(|| HEIGHTS_TEXT.to_owned()));
    notes.extend(tally.commas.then(|| COMMAS_TEXT.to_owned()));
    notes.extend(replaced.then(|| LETTERS_TEXT.to_owned()));
    notes.extend(more_files);
    notes.extend(counted_note(
        hidden_shapes,
        "shape that the file hides is shown.",
        "shapes that the file hides are shown.",
    ));
    notes.extend(counted_note(
        tally.untimed,
        "track has no usable times and is shown as a line.",
        "tracks have no usable times and are shown as lines.",
    ));
    Ok(KmlFile {
        groups,
        tracks: reader.tracks,
        notes,
        coordinates: reader.coordinates,
    })
}

/// The text for XML that cannot be read. It names the line and nothing of the text; the
/// error of the XML reader holds names of elements and is not shown.
fn damaged(text: &str, error: &roxmltree::Error) -> Failure {
    use roxmltree::Error;
    let line = match error {
        // These have no place: the text ends too early.
        Error::NoRootNode | Error::UnclosedRootNode | Error::UnexpectedEndOfStream => {
            text.lines().count().max(1)
        }
        _ => error.pos().row as usize,
    };
    message(format!("The KML file is damaged at line {line}."))
}

/// The shapes of one container while it is read, each with whether the file hides it.
#[derive(Default)]
struct Folder {
    name: Option<Arc<str>>,
    shapes: Vec<(Shape, bool)>,
    folders: Vec<Folder>,
}

/// The groups of the file, and how many hidden shapes are in groups that are shown.
///
/// A container with exactly one container below and no shape of its own is walked
/// through. Then each container right below is a group with all shapes inside it, and the
/// shapes beside them form a group without a name, the first one.
fn groups(top: Folder) -> (Vec<Group>, usize) {
    let mut at = top;
    while at.shapes.is_empty() && at.folders.len() == 1 {
        let Some(below) = at.folders.pop() else {
            break;
        };
        at = below;
    }
    let beside = Folder {
        shapes: at.shapes,
        ..Folder::default()
    };
    let mut groups = Vec::new();
    let mut hidden_shapes = 0;
    for (at, folder) in std::iter::once(beside).chain(at.folders).enumerate() {
        let name = folder.name.clone();
        let mut shapes = Vec::new();
        folder.collect(&mut shapes);
        if shapes.is_empty() {
            continue;
        }
        let off = shapes.iter().filter(|(_, off)| *off).count();
        let hidden = off == shapes.len();
        if !hidden {
            hidden_shapes += off;
        }
        let shapes = shapes.into_iter().map(|(shape, _)| shape).collect();
        groups.push(Group {
            name,
            beside: at == 0,
            hidden,
            shapes,
        });
    }
    (groups, hidden_shapes)
}

impl Folder {
    /// All shapes of the folder and of the folders inside it.
    fn collect(self, into: &mut Vec<(Shape, bool)>) {
        into.extend(self.shapes);
        for folder in self.folders {
            folder.collect(into);
        }
    }
}

/// What is counted for the notes.
#[derive(Default)]
struct Tally {
    /// Elements that are not shown, in the order of [`LEFT_OUT`].
    left_out: [usize; LEFT_OUT.len()],
    bad_shapes: usize,
    /// The lines of the first bad shapes.
    bad_lines: Vec<u32>,
    heights: bool,
    /// Some places are apart by commas only.
    commas: bool,
    /// Lines that stand for a track without usable times.
    untimed: usize,
}

impl Tally {
    /// The line that counts what is not shown; `None` when there is nothing to count.
    fn not_shown(&mut self, missing_styles: usize) -> Option<String> {
        let mut parts: Vec<String> = LEFT_OUT
            .iter()
            .zip(self.left_out)
            .filter_map(|((_, one, more), count)| counted_note(count, one, more))
            .collect();
        if let Some(mut part) = counted_note(
            self.bad_shapes,
            "shape with bad coordinates",
            "shapes with bad coordinates",
        ) {
            let lines: Vec<String> = self.bad_lines.iter().map(u32::to_string).collect();
            let lead = if self.bad_shapes == 1 {
                "line"
            } else {
                "first: lines"
            };
            part.push_str(&format!(" ({lead} {})", lines.join(", ")));
            parts.push(part);
        }
        parts.extend(counted_note(
            missing_styles,
            "style that is not in the file",
            "styles that are not in the file",
        ));
        (!parts.is_empty()).then(|| format!("Not shown: {}", parts.join(", ")))
    }
}

/// The count with its words; `None` for a count of 0.
fn counted_note(count: usize, one: &str, more: &str) -> Option<String> {
    let words = if count == 1 { one } else { more };
    (count > 0).then(|| format!("{} {words}", grouped(count)))
}

/// Why a shape is left out, or why the whole file is.
enum Fault<'a, 'input> {
    /// Bad coordinates; the node whose line is named.
    Bad(Node<'a, 'input>),
    File(Failure),
}

impl From<Failure> for Fault<'_, '_> {
    fn from(failure: Failure) -> Self {
        Fault::File(failure)
    }
}

/// What all pieces of a `Placemark` share.
struct Placemark {
    name: Option<Arc<str>>,
    hidden: bool,
    look: Look,
}

/// The numbers of one place while they are read: longitude, latitude, height.
#[derive(Default)]
struct Tuple {
    numbers: [f64; NUMBERS_MAX],
    count: usize,
}

impl Tuple {
    /// Takes the next number. `false` for a fourth one and for text that is no finite
    /// number.
    fn push(&mut self, word: &str) -> bool {
        let number = word.parse::<f64>().ok().filter(|n| n.is_finite());
        match (self.numbers.get_mut(self.count), number) {
            (Some(slot), Some(number)) => {
                *slot = number;
                self.count += 1;
                true
            }
            _ => false,
        }
    }

    /// The place, and whether it has a height that is not 0. `None` for one number and
    /// for a place that is not on the globe.
    fn place(&self) -> Option<(LonLat, bool)> {
        let [longitude, latitude, height] = self.numbers;
        let on_globe = longitude.abs() <= LONGITUDE_MAX && latitude.abs() <= LATITUDE_MAX;
        (self.count >= 2 && on_globe).then_some(([longitude, latitude], height != 0.0))
    }
}

/// The walk through the tree.
struct Reader<'a, 'input> {
    document: &'a Document<'input>,
    progress: &'a Progress,
    limits: Limits,
    coordinates: usize,
    elements: usize,
    styles: Styles<'a>,
    /// The element names that stand for `Placemark` in this file.
    placemarks: HashSet<&'a str>,
    tracks: Vec<KmlTrack>,
    tally: Tally,
}

impl<'a, 'input> Reader<'a, 'input> {
    /// Looks at the flag to stop, at the first element and then every so many.
    fn look(&mut self) -> Result<(), Failure> {
        if self.elements.is_multiple_of(LOOK_EVERY_ELEMENTS) && self.progress.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        self.elements += 1;
        Ok(())
    }

    /// Reads what a `kml`, `Document` or `Folder` holds. The limit of the depth of the
    /// text bounds the calls inside calls.
    fn container(
        &mut self,
        node: Node<'a, 'input>,
        hidden: bool,
        into: &mut Folder,
    ) -> Result<(), Failure> {
        for element in node.children().filter(Node::is_element) {
            self.look()?;
            let hidden = hidden || is_off(element);
            match element.tag_name().name() {
                "Document" | "Folder" => {
                    let mut folder = Folder {
                        name: name_of(element),
                        ..Folder::default()
                    };
                    self.container(element, hidden, &mut folder)?;
                    into.folders.push(folder);
                }
                "Placemark" => self.placemark(element, hidden, &mut into.shapes)?,
                other if self.placemarks.contains(other) && left_out(other).is_none() => {
                    self.placemark(element, hidden, &mut into.shapes)?;
                }
                other => self.leave_out(other),
            }
        }
        Ok(())
    }

    /// Counts an element that is not shown.
    fn leave_out(&mut self, name: &str) {
        if let Some(count) = left_out(name).and_then(|kind| self.tally.left_out.get_mut(kind)) {
            *count += 1;
        }
    }

    fn placemark(
        &mut self,
        node: Node<'a, 'input>,
        hidden: bool,
        shapes: &mut Vec<(Shape, bool)>,
    ) -> Result<(), Failure> {
        let placemark = Placemark {
            name: name_of(node),
            hidden,
            look: self.styles.look(node),
        };
        for element in node.children().filter(Node::is_element) {
            self.geometry(element, &placemark, shapes)?;
        }
        Ok(())
    }

    /// Reads one element of a `Placemark` or of a `MultiGeometry`.
    fn geometry(
        &mut self,
        node: Node<'a, 'input>,
        placemark: &Placemark,
        shapes: &mut Vec<(Shape, bool)>,
    ) -> Result<(), Failure> {
        self.look()?;
        let geometry = match node.tag_name().name() {
            "Point" => self.point(node),
            "LineString" => self.line(node),
            "LinearRing" => self.ring(node, is_raised(node)).map(|mut places| {
                places.extend(places.first().copied());
                Geometry::Line(places)
            }),
            "Polygon" => self.polygon(node),
            "MultiGeometry" => {
                for element in node.children().filter(Node::is_element) {
                    self.geometry(element, placemark, shapes)?;
                }
                return Ok(());
            }
            "Track" | "MultiTrack" => return self.track(node, placemark, shapes),
            other => {
                self.leave_out(other);
                return Ok(());
            }
        };
        match geometry {
            Ok(geometry) => shapes.push((shape(placemark, geometry), placemark.hidden)),
            Err(Fault::Bad(node)) => self.bad(node),
            Err(Fault::File(failure)) => return Err(failure),
        }
        Ok(())
    }

    /// Counts a shape that is left out, and keeps the line of the first ones.
    fn bad(&mut self, node: Node<'a, 'input>) {
        self.tally.bad_shapes += 1;
        // The line is found by a count from the start of the text: only for these.
        if self.tally.bad_lines.len() < BAD_LINES_NAMED {
            let line = self.document.text_pos_at(node.range().start).row;
            self.tally.bad_lines.push(line);
        }
    }

    /// Takes one more coordinate, or refuses the file.
    fn take(&mut self, height: bool, raised: bool) -> Result<(), Failure> {
        if self.coordinates >= COORDINATES_MAX {
            return Err(message(TOO_MANY_COORDINATES_TEXT));
        }
        if self.coordinates >= self.limits.points.saturating_sub(self.limits.open) {
            return Err(self.limits.too_many());
        }
        self.coordinates += 1;
        self.tally.heights |= height && raised;
        Ok(())
    }

    /// The `coordinates` element of `node` and its places. Tuples are apart by blanks,
    /// numbers by a comma (KML 2.2, 16.9); blanks beside a comma belong to the tuple.
    ///
    /// Some files hold no blank between places, and every three numbers are one place
    /// then. A run of numbers that commas join is read so when it has 6, 9, 12 and so
    /// on; with another count above three it is bad.
    fn places(
        &mut self,
        node: Node<'a, 'input>,
        raised: bool,
    ) -> Result<(Node<'a, 'input>, Vec<LonLat>), Fault<'a, 'input>> {
        let element = child(node, "coordinates").ok_or(Fault::Bad(node))?;
        let text = text_of(element);
        let mut places = Vec::new();
        let mut tuple = Tuple::default();
        // Whether the run of the tuple was parted, and whether any run was.
        let (mut parted, mut commas) = (false, false);
        let mut finish = |reader: &mut Self, tuple: &Tuple, parted: bool| {
            if tuple.count == 0 {
                return Ok(());
            }
            if parted && tuple.count != NUMBERS_MAX {
                return Err(Fault::Bad(element));
            }
            let (place, height) = tuple.place().ok_or(Fault::Bad(element))?;
            reader.take(height, raised)?;
            places.push(place);
            Ok::<(), Fault>(())
        };
        for (at, part) in text.split(',').enumerate() {
            let mut words = part.split(BLANKS).filter(|w| !w.is_empty()).peekable();
            // No number before the first comma, between two or behind the last one.
            if words.peek().is_none() && (at > 0 || part.len() < text.len()) {
                return Err(Fault::Bad(element));
            }
            for (word_at, word) in words.enumerate() {
                // The first word behind a comma goes on with the tuple before it.
                if at == 0 || word_at > 0 {
                    finish(self, &tuple, parted)?;
                    (tuple, parted) = (Tuple::default(), false);
                } else if tuple.count == NUMBERS_MAX {
                    finish(self, &tuple, parted)?;
                    (tuple, parted, commas) = (Tuple::default(), true, true);
                }
                if !tuple.push(word) {
                    return Err(Fault::Bad(element));
                }
            }
        }
        finish(self, &tuple, parted)?;
        self.tally.commas |= commas;
        Ok((element, places))
    }

    fn point(&mut self, node: Node<'a, 'input>) -> Result<Geometry, Fault<'a, 'input>> {
        let (element, places) = self.places(node, is_raised(node))?;
        match places.as_slice() {
            &[place] => Ok(Geometry::Place(place)),
            _ => Err(Fault::Bad(element)),
        }
    }

    fn line(&mut self, node: Node<'a, 'input>) -> Result<Geometry, Fault<'a, 'input>> {
        let (element, places) = self.places(node, is_raised(node))?;
        if places.len() < LINE_PLACES_MIN {
            return Err(Fault::Bad(element));
        }
        Ok(Geometry::Line(places))
    }

    /// The places of a ring without the repeat of the first one at the end; a ring that
    /// the file leaves open counts as closed.
    fn ring(
        &mut self,
        node: Node<'a, 'input>,
        raised: bool,
    ) -> Result<Vec<LonLat>, Fault<'a, 'input>> {
        let (element, mut places) = self.places(node, raised)?;
        if places.len() > 1 && places.first() == places.last() {
            places.pop();
        }
        if !has_ring_places(&places) {
            return Err(Fault::Bad(element));
        }
        Ok(places)
    }

    /// One outer ring and its holes. A bad ring leaves out the whole polygon: a hole
    /// that is left out would be filled.
    fn polygon(&mut self, node: Node<'a, 'input>) -> Result<Geometry, Fault<'a, 'input>> {
        let raised = is_raised(node);
        let mut outer = None;
        let mut holes = Vec::new();
        for boundary in node.children().filter(Node::is_element) {
            let is_outer = match boundary.tag_name().name() {
                "outerBoundaryIs" => true,
                "innerBoundaryIs" => false,
                _ => continue,
            };
            let mut rings = 0;
            for ring in boundary.children().filter(Node::is_element) {
                if ring.tag_name().name() != "LinearRing" {
                    continue;
                }
                self.look()?;
                rings += 1;
                let places = self.ring(ring, raised)?;
                if !is_outer {
                    holes.push(places);
                } else if outer.replace(places).is_some() {
                    return Err(Fault::Bad(boundary));
                }
            }
            if rings == 0 {
                return Err(Fault::Bad(boundary));
            }
        }
        let outer = outer.ok_or(Fault::Bad(node))?;
        Ok(Geometry::Area { outer, holes })
    }

    /// A `Track` or `MultiTrack` (KML 2.3, 10.15 and 10.16). With usable times in all
    /// parts it is one track; else each part is a line.
    fn track(
        &mut self,
        node: Node<'a, 'input>,
        placemark: &Placemark,
        shapes: &mut Vec<(Shape, bool)>,
    ) -> Result<(), Failure> {
        let parts = match self.track_parts(node) {
            Ok(parts) => parts,
            Err(Fault::Bad(node)) => {
                self.bad(node);
                return Ok(());
            }
            Err(Fault::File(failure)) => return Err(failure),
        };
        if times_are_usable(&parts) {
            let points: Vec<(Time, LonLat)> = parts
                .iter()
                .flat_map(|part| part.times.iter().zip(&part.places))
                .filter_map(|(time, place)| Some(((*time)?, (*place)?)))
                .collect();
            if points.is_empty() {
                self.bad(node);
            } else {
                self.tracks.push(KmlTrack {
                    name: placemark.name.clone(),
                    hidden: placemark.hidden,
                    line: placemark.look.line,
                    points,
                });
            }
            return Ok(());
        }
        for part in parts {
            let places: Vec<LonLat> = part.places.into_iter().flatten().collect();
            if places.len() < LINE_PLACES_MIN {
                self.bad(part.node);
                continue;
            }
            shapes.push((shape(placemark, Geometry::Line(places)), placemark.hidden));
            self.tally.untimed += 1;
        }
        Ok(())
    }

    /// The `when` and `coord` elements of a `Track`, or of each `Track` of a
    /// `MultiTrack`. They pair by their order; an empty `coord` is a missing place.
    fn track_parts(
        &mut self,
        node: Node<'a, 'input>,
    ) -> Result<Vec<TrackPart<'a, 'input>>, Fault<'a, 'input>> {
        let tracks: Vec<Node> = if node.tag_name().name() == "Track" {
            vec![node]
        } else {
            node.children()
                .filter(|child| child.tag_name().name() == "Track")
                .collect()
        };
        let mut parts = Vec::with_capacity(tracks.len());
        // Once: a look into the parent for each part would cost the parts squared.
        let all_raised = is_raised(node);
        for track in tracks {
            let own = child(track, "altitudeMode");
            let raised = own.map_or(all_raised, |_| is_raised(track));
            let mut part = TrackPart {
                node: track,
                times: Vec::new(),
                places: Vec::new(),
            };
            for element in track.children().filter(Node::is_element) {
                self.look()?;
                match element.tag_name().name() {
                    "when" => part.times.push(moment(&text_of(element))),
                    "coord" => part.places.push(self.coord(element, raised)?),
                    _ => {}
                }
            }
            parts.push(part);
        }
        Ok(parts)
    }

    /// The place of a `coord` element, numbers apart by blanks; `None` when it is empty.
    fn coord(
        &mut self,
        element: Node<'a, 'input>,
        raised: bool,
    ) -> Result<Option<LonLat>, Fault<'a, 'input>> {
        let text = text_of(element);
        let mut tuple = Tuple::default();
        for word in text.split(BLANKS).filter(|w| !w.is_empty()) {
            if !tuple.push(word) {
                return Err(Fault::Bad(element));
            }
        }
        if tuple.count == 0 {
            return Ok(None);
        }
        let (place, height) = tuple.place().ok_or(Fault::Bad(element))?;
        self.take(height, raised)?;
        Ok(Some(place))
    }
}

/// What one `Track` element holds, in its order.
struct TrackPart<'a, 'input> {
    node: Node<'a, 'input>,
    times: Vec<Option<Time>>,
    places: Vec<Option<LonLat>>,
}

/// Each part has as many moments as places, and no moment is before the one before it,
/// also from one part to the next.
fn times_are_usable(parts: &[TrackPart]) -> bool {
    let mut last = None;
    parts.iter().all(|part| {
        part.times.len() == part.places.len()
            && part.times.iter().all(|time| {
                let goes_on = time.is_some_and(|time| last.is_none_or(|last| time >= last));
                last = *time;
                goes_on
            })
    })
}

/// The GPS time of a `when` value with a full date and time of day (KML 2.2, 15.3.3.1):
/// `Z`, an offset such as `+03:00`, or no zone, which counts as UTC. `None` for a date
/// alone, for a month or a year alone and for any other text.
fn moment(text: &str) -> Option<Time> {
    let (date, clock) = text.trim().split_once('T')?;
    let (clock, offset_s) = match clock.find(['Z', '+', '-']) {
        None => (clock, 0),
        Some(at) => {
            let (clock, zone) = clock.split_at_checked(at)?;
            (clock, zone_seconds(zone)?)
        }
    };
    let [year, month, day] = fields(date, '-', [4, 2, 2])?;
    let (clock, fraction) = match clock.split_once('.') {
        Some((clock, fraction)) => (clock, Some(fraction)),
        None => (clock, None),
    };
    let [hour, minute, second] = fields(clock, ':', [2, 2, 2])?;
    let fraction = match fraction {
        Some(digits) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            format!("0.{digits}").parse::<f64>().ok()?
        }
        Some(_) => return None,
        None => 0.0,
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let index = usize::try_from(month.checked_sub(1)?).ok()?;
    let days = DAYS_IN_MONTH.get(index)? + u32::from(leap && month == FEBRUARY);
    let clock_is_good =
        hour < HOURS_PER_DAY && minute < MINUTES_PER_HOUR && second < SECONDS_PER_MINUTE;
    if day == 0 || day > days || !clock_is_good {
        return None;
    }
    let calendar = [year, month, day, hour, minute, second].map(f64::from);
    let utc = Time::from_calendar(CalendarFields::from_raw(calendar)).ok()?;
    Some((utc + (fraction - f64::from(offset_s))).utc_to_gps())
}

/// The seconds that a zone is ahead of UTC.
fn zone_seconds(zone: &str) -> Option<i32> {
    if zone == "Z" {
        return Some(0);
    }
    let (sign, clock) = match zone.split_at_checked(1)? {
        ("+", clock) => (1, clock),
        ("-", clock) => (-1, clock),
        _ => return None,
    };
    let [hour, minute] = fields(clock, ':', [2, 2])?;
    if hour > ZONE_HOURS_MAX || minute >= MINUTES_PER_HOUR {
        return None;
    }
    let seconds = (hour * MINUTES_PER_HOUR + minute) * SECONDS_PER_MINUTE;
    Some(sign * i32::try_from(seconds).ok()?)
}

/// The numbers of `text`, apart by `mark`, each with exactly its count of digits.
fn fields<const N: usize>(text: &str, mark: char, widths: [usize; N]) -> Option<[u32; N]> {
    let mut parts = text.split(mark);
    let mut numbers = [0; N];
    for (number, width) in numbers.iter_mut().zip(widths) {
        let part = parts.next()?;
        if part.len() != width || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}

/// Whether the ring has enough different places to hold an area.
fn has_ring_places(places: &[LonLat]) -> bool {
    let mut found: Vec<LonLat> = Vec::with_capacity(RING_PLACES_MIN);
    for place in places {
        if !found.contains(place) {
            found.push(*place);
        }
        if found.len() == RING_PLACES_MIN {
            return true;
        }
    }
    false
}

fn shape(placemark: &Placemark, geometry: Geometry) -> Shape {
    Shape {
        name: placemark.name.clone(),
        geometry,
        look: placemark.look,
    }
}

/// The place of `name` in [`LEFT_OUT`].
fn left_out(name: &str) -> Option<usize> {
    LEFT_OUT
        .iter()
        .position(|(names, ..)| names.contains(&name))
}

/// The element name that a `Schema` with the parent `Placemark` gives to its places, as
/// Google Earth Pro 5.1 wrote it.
fn placemark_name<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let schema =
        node.tag_name().name() == "Schema" && node.attribute("parent") == Some("Placemark");
    node.attribute("name").filter(|_| schema)
}

/// The first element with the local name `name` right inside `node`.
fn child<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == name)
}

/// The text right inside `node`, also when a comment cuts it in parts.
fn text_of<'a>(node: Node<'a, '_>) -> Cow<'a, str> {
    let mut parts = node
        .children()
        .filter(Node::is_text)
        .filter_map(|part| part.text());
    let first = parts.next().unwrap_or_default();
    match parts.next() {
        None => Cow::Borrowed(first),
        Some(second) => Cow::Owned([first, second].into_iter().chain(parts).collect()),
    }
}

/// Whether the file switches the feature off (KML 2.2, 9.1.3.2).
fn is_off(node: Node) -> bool {
    child(node, "visibility").is_some_and(|v| matches!(text_of(v).trim(), "0" | "false"))
}

/// Whether the heights of the shape are meant to lift it off the ground.
fn is_raised(node: Node) -> bool {
    child(node, "altitudeMode")
        .is_some_and(|mode| !matches!(text_of(mode).trim(), "clampToGround" | "clampToSeaFloor"))
}

/// The name of a feature: blanks joined, no control characters, and not too long.
fn name_of(node: Node) -> Option<Arc<str>> {
    let text = text_of(child(node, "name")?);
    let mut characters = text
        .split_whitespace()
        .flat_map(|word| std::iter::once(' ').chain(word.chars()))
        .skip(1)
        .filter(|c| !c.is_control());
    let mut name: String = characters.by_ref().take(NAME_CHARS_MAX).collect();
    if characters.next().is_some() {
        name.push_str("...");
    }
    (!name.is_empty()).then(|| name.into())
}
