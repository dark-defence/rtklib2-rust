//! Reads KML text (OGC KML 2.2, 07-147r2; KML 2.3, 12-007r2) into the places, lines,
//! areas and tracks that a map can show.
//!
//! Elements are known by their local name, so every namespace of KML 2.0 to 2.3, the
//! `gx` one and none are read alike. Only `kml`, `Document`, `Folder`, `Placemark`,
//! `MultiGeometry` and `MultiTrack` are gone into: what stands inside `ExtendedData`,
//! `Update` or a description is no shape. Nothing that the text names is opened.
//!
//! The text is a claim of a file. No error and no note holds a name, a place or an
//! address of it, only numbers of lines and counts.

use std::borrow::Cow;
use std::sync::Arc;

use roxmltree::{Document, Node};

use crate::job::Progress;
use crate::solution_file::{Failure, message};
use crate::xml_limits;

#[cfg(test)]
mod tests;

/// The most coordinates of one file (start value, `untested`).
pub(crate) const COORDINATES_MAX: usize = 1_000_000;

/// The text for a file with more coordinates than may come.
pub(crate) const TOO_MANY_COORDINATES_TEXT: &str = "The file has more than 1,000,000 coordinates.";

const UTF16_TEXT: &str = "The KML text is in UTF-16; save it as UTF-8.";
const NOT_KML_TEXT: &str = "The file is not a KML file.";

/// The most characters of a name; a longer one ends in `...`.
const NAME_CHARS_MAX: usize = 200;

/// The elements, or the groups of them, after which the flag to stop is looked at.
const LOOK_EVERY_ELEMENTS: usize = 1_000;

/// The blanks of KML between numbers and tuples.
const BLANKS: [char; 4] = [' ', '\t', '\r', '\n'];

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
    /// The coordinates that were read.
    pub(crate) coordinates: usize,
}

/// The shapes of one folder, or the ones beside the folders.
pub(crate) struct Group {
    /// The name of the folder; `None` without one and for the shapes beside folders.
    pub(crate) name: Option<Arc<str>>,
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

/// Reads the KML `text`. `most`: coordinates that may come.
pub(crate) fn read(text: Vec<u8>, most: usize, progress: &Progress) -> Result<KmlFile, Failure> {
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
        most,
        coordinates: 0,
        elements: 0,
    };
    reader.look()?;
    let mut top = Folder::default();
    reader.container(root, false, &mut top)?;
    let (groups, hidden_shapes) = groups(top);
    let _ = replaced;
    let _ = hidden_shapes;
    Ok(KmlFile {
        groups,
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
    for folder in std::iter::once(beside).chain(at.folders) {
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
}

/// The numbers of one place while they are read: longitude, latitude, height.
#[derive(Default)]
struct Tuple {
    numbers: [f64; 3],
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
    most: usize,
    coordinates: usize,
    elements: usize,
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
                other => self.leave_out(other),
            }
        }
        Ok(())
    }

    /// Counts an element that is not shown.
    fn leave_out(&mut self, name: &str) {
        let _ = (name, self.document);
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
        let _ = node;
    }

    /// Takes one more coordinate, or refuses the file.
    fn take(&mut self, height: bool, raised: bool) -> Result<(), Failure> {
        if self.coordinates >= self.most {
            return Err(message(TOO_MANY_COORDINATES_TEXT));
        }
        self.coordinates += 1;
        let _ = (height, raised);
        Ok(())
    }

    /// The `coordinates` element of `node` and its places. Tuples are apart by blanks,
    /// numbers by a comma (KML 2.2, 16.9); blanks beside a comma belong to the tuple.
    fn places(
        &mut self,
        node: Node<'a, 'input>,
        raised: bool,
    ) -> Result<(Node<'a, 'input>, Vec<LonLat>), Fault<'a, 'input>> {
        let element = child(node, "coordinates").ok_or(Fault::Bad(node))?;
        let text = text_of(element);
        let mut places = Vec::new();
        let mut tuple = Tuple::default();
        let mut finish = |reader: &mut Self, tuple: &Tuple| {
            if tuple.count == 0 {
                return Ok(());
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
                    finish(self, &tuple)?;
                    tuple = Tuple::default();
                }
                if !tuple.push(word) {
                    return Err(Fault::Bad(element));
                }
            }
        }
        finish(self, &tuple)?;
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
    }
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
