//! The view Map: a globe that the user turns and zooms. It shows pictures of a map
//! service over the built-in world map, or that map alone, and a grid in metres near the
//! ground when nothing closer is to be seen. Each layer is drawn by a function of its
//! own, from the space behind the globe to the texts.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use rtklib2_core::consts::RE_WGS84;
use rtklib2_core::coord::{
    EcefVector, EnuVector, Geodetic, ecef_to_enu, enu_to_ecef, geodetic_to_ecef,
};
use rtklib2_core::time::Time;

#[cfg(all(test, debug_assertions))]
pub(crate) use self::compare::Distance;
#[cfg(all(test, debug_assertions))]
pub(crate) use self::compare::Lines;
pub(crate) use self::compare::{Chosen, Compare, Compared, Referred, metres_text, reference_of};
use self::compare::{card, draw};
pub(crate) use self::legend::Colouring;

use crate::corrections::distance_m;
use crate::cursor::Held;
use crate::known_point::{KnownPoint, Source as PointSource};
use crate::layers::{AllBox, AllBoxes, KmlShown, Position, Shown, kind_name, paint_mark};
use crate::map::ground::{self, Closer, Ground, Sheets};
use crate::map::labels::{self, Newest, Wish};
use crate::map::links::{self, Links};
use crate::map::moves::{self, GO_TO_MIN_M, Moves, seen_at};
use crate::map::orbits::{self, Colours, Object};
use crate::map::path;
use crate::map::pictures::Pictures;
use crate::map::projection::{Camera, FREE_TURN_WIDTH_M, Projection, on_ground};
use crate::map::shapes::Colours as ShapeColours;
use crate::map::shapes::{self, Drawing, Name, Shapes, Wanted};
use crate::map::source::Source;
use crate::map::thin::{Kept as KeptTrack, Limits, Thinned};
use crate::map::tiles;
use crate::map::world::{self, Ball, Block, Chain, Piece, World};
use crate::panels::satellites::{self, CardState, Choice, Counts, Sky, chosen_colour};
use crate::panels::time_bar;
use crate::panels::{STALE_COLOR, distance_text, keep_group, none_text, place_text};
use crate::position::{PositionState, with_age};
use crate::track::{SolutionKind, Track, TrackOrigin, TrackPoint};

mod compare;
mod legend;

/// The first target of the camera, latitude and longitude in degrees (start values,
/// `untested`).
const FIRST_TARGET_DEG: (f64, f64) = (20.0, 10.0);

/// The points of wheel travel that double or halve the width of the view (start value,
/// `untested`).
const WHEEL_DOUBLING_POINTS: f64 = 240.0;

/// A double click this near to the newest mark of a track goes to that position (points).
const MARK_REACH_POINTS: f32 = 12.0;

/// A pick this near to the dot of a place of a KML file takes that place (points).
const PICK_REACH_POINTS: f32 = 12.0;

/// The ring of the known point and the arms of its cross from its middle (points, start
/// values, `untested`).
const KNOWN_RING: f32 = 9.0;
const KNOWN_ARM: f32 = 13.0;

/// The width of the sides of the mark of a base station (points, start value,
/// `untested`).
const BASE_MARK_WIDTH: f32 = 2.0;

/// The width of the line to a base station, its dashes and the gaps between them
/// (points, start values, `untested`).
const BASE_LINE_WIDTH: f32 = 1.5;
const BASE_DASH: f32 = 6.0;
const BASE_GAP: f32 = 4.0;

/// What the top of the map says while a pick waits.
const PICK_TEXT: &str = "Click the map to set the known point. Esc stops.";

/// A click or the pointer this near to a mark of a track means that mark (points, start
/// value, `untested`).
const CLICK_REACH_POINTS: f32 = 8.0;

/// An arrow key turns the globe by this part of the view.
const TURN_PART: f32 = 1.0 / 8.0;

/// The factor of the buttons for the width of the view.
const BUTTON_FACTOR: f64 = 2.0;

/// The width of the view up to which the world map is drawn in full, and the width at
/// which it is gone (m). Between the two it fades.
const WORLD_FULL_WIDTH_M: f64 = 100_000.0;
const WORLD_GONE_WIDTH_M: f64 = 30_000.0;

/// Rivers are drawn below this width of the view (m, start value, `untested`).
const RIVER_WIDTH_M: f64 = 6_000_000.0;

/// The points of the circle of the edge of the globe.
const EDGE_POINTS: usize = 360;

/// The radius of the glow around the globe and of the light middle of the sea, as parts
/// of the radius of the edge (start values, `untested`).
const GLOW_RADIUS: f32 = 1.04;
const SEA_MIDDLE_RADIUS: f32 = 0.7;

/// A point of a line that lies nearer than this to the last drawn one is left out
/// (points).
const LINE_STEP_POINTS: f32 = 1.5;

/// The width of the lines of the map (points).
const LINE_WIDTH: f32 = 1.0;

/// From this width of the view up the net of degrees has lines every 10 degrees, and
/// below it, down to [`WORLD_FULL_WIDTH_M`], every degree (m, start value, `untested`).
const NET_WIDE_WIDTH_M: f64 = 2_000_000.0;

/// The length of the arcs of the net that are kept or left out as a whole (deg).
const NET_ARC_DEG: f64 = 10.0;

/// The smallest step of the metre grid on the screen (points, start value, `untested`),
/// and the smallest step in metres.
const GRID_STEP_POINTS_MIN: f64 = 60.0;
const GRID_STEP_MIN_M: f64 = 0.001;

/// Above this width of the view a line of the metre grid is drawn in parts, so that it
/// follows the ground (m).
const GRID_CURVE_WIDTH_M: f64 = 5_000.0;

/// The parts of such a line.
const GRID_PARTS: u32 = 8;

/// The anchor of the metre grid is the target rounded to this step (deg).
const ANCHOR_STEP_DEG: f64 = 0.1;

/// The anchor moves when the target is farther than this from it (deg), so that the
/// grid does not swim.
const ANCHOR_REACH_DEG: f64 = 0.075;

/// City names are drawn below this width of the view (m), and above each of the next
/// two widths only those of the lowest ranks (start values, `untested`).
const CITY_WIDTH_M: f64 = 25_000_000.0;
const CITY_RANK_0_WIDTH_M: f64 = 9_000_000.0;
const CITY_RANK_1_WIDTH_M: f64 = 4_000_000.0;

/// The radius of the dot of a city and the gap to its name (points).
const CITY_DOT_RADIUS: f32 = 2.0;
const CITY_TEXT_GAP: f32 = 4.0;

/// The size of the texts on the map (points).
pub(crate) const TEXT_SIZE: f32 = 12.0;

/// The height of one line of such a text (points).
const LINE_HEIGHT: f32 = TEXT_SIZE * 1.25;

/// The plate behind a text over pictures: how far it reaches past the text, its corners
/// (points), and its opacity over a dark and a light map (start values, `untested`).
pub(crate) const PLATE_MARGIN: f32 = 3.0;
pub(crate) const PLATE_CORNER: f32 = 3.0;
const PLATE_DARK_ALPHA: u8 = 150;
const PLATE_LIGHT_ALPHA: u8 = 180;

/// The link that the service asks for beside the texts of its pictures.
const LINK_TEXT: &str = "Powered by Esri";
const LINK_URL: &str = "https://www.esri.com";

/// What a screen reader calls the texts of the sources.
const SOURCES_LABEL: &str = "Map sources";

/// The space between the link and the texts of the sources, and the widest window that
/// shows these texts whole (points).
const LINK_GAP: f32 = 4.0;
const SOURCES_WIDTH_MAX: f32 = 420.0;

/// What is said when the view holds more of KML files than is drawn.
const MISSING_TEXT: &str = "Zoom in to see all lines and areas.";

/// The box around the dot of a place that no name covers (points).
const PLACE_DOT_BOX: f32 = 10.0;

/// The distance between a dot of a place and its name (points).
const PLACE_NAME_KEEP: f32 = 9.0;

/// The source of the built-in map, and what is said when the program can not read it.
const BUILT_IN_SOURCE: &str = "Made with Natural Earth";
const UNREADABLE_TEXT: &str = "The built-in map cannot be read.";

/// The longest scale bar (points), the gap of the texts to the edge of the view and the
/// height of the end marks of the bar.
const SCALE_BAR_POINTS_MAX: f64 = 160.0;
const MARGIN: f32 = 10.0;
const SCALE_MARK: f32 = 4.0;

/// The space that keeps two texts of the map apart, one above the other (points).
const TEXT_GAP: f32 = 2.0;

/// The radius of the mark of a point of a track and of the newest point, and the width of
/// the edge that sets a mark or a line off the map (points).
const TRACK_MARK_RADIUS: f32 = 3.5;
const NEWEST_MARK_RADIUS: f32 = 6.0;
const TRACK_EDGE: f32 = 1.5;

/// The part of the radius of a large mark that a hollow one has in the colour of the edge
/// (start value, `untested`).
const HOLLOW_PART: f32 = 0.5;

/// The width of the line of a track (points, start value, `untested`).
const TRACK_LINE_WIDTH: f32 = 1.5;

/// Above this many marks of all shown tracks together they are drawn as squares of the
/// cell, without an edge (start value, `untested`).
const SHAPES_MAX: usize = 1_500;

/// A receiver or a file whose tracks are smaller than this on the screen gets a ring, so
/// that it is found from far (points, start value, `untested`).
const RING_BELOW_POINTS: f64 = 12.0;
const RING_RADIUS: f32 = 9.0;

/// While the satellites are drawn: the radius of the dot of a file, and half of the side
/// of the box that no text covers at the mark of the receiver (points).
const DOT_RADIUS: f32 = 3.0;
const RECEIVER_HALF: f32 = 8.0;

/// The distance between a newest point or the middle of a ring and the box of its name
/// (points, start value, `untested`).
const NAME_KEEP: f32 = 14.0;

/// Half of the side of the box that no name covers at a newest point: the mark with its
/// edge.
const MARK_HALF: f32 = NEWEST_MARK_RADIUS + 2.0 * TRACK_EDGE;

/// **Show all** makes the tracks take this part of the shorter side of the view
/// (start value, `untested`); no view is narrower than [`GO_TO_MIN_M`].
const GO_TO_FILL: f64 = 0.7;

/// Tracks whose ball has a radius above this part of the radius of the Earth lie on both
/// sides of it: the view then shows the whole Earth.
const GO_TO_WHOLE_EARTH_RADIUS: f64 = 0.9 * RE_WGS84;

/// The colours of the map in one theme (start values, `untested`).
#[derive(Clone, Copy)]
struct Palette {
    space: egui::Color32,
    sea_middle: egui::Color32,
    sea_edge: egui::Color32,
    land: egui::Color32,
    lake: egui::Color32,
    coast: egui::Color32,
    river: egui::Color32,
    glow: egui::Color32,
    ground_near: egui::Color32,
    net: egui::Color32,
    grid: egui::Color32,
}

impl Palette {
    fn of(dark: bool) -> Palette {
        let rgb = egui::Color32::from_rgb;
        if dark {
            Palette {
                space: rgb(11, 13, 16),
                sea_middle: rgb(23, 50, 74),
                sea_edge: rgb(12, 28, 43),
                land: rgb(58, 68, 60),
                lake: rgb(27, 58, 85),
                coast: rgb(111, 130, 114),
                river: rgb(52, 110, 150),
                glow: rgb(46, 111, 163),
                ground_near: rgb(21, 26, 31),
                net: egui::Color32::from_white_alpha(14),
                grid: egui::Color32::from_white_alpha(28),
            }
        } else {
            Palette {
                space: rgb(238, 241, 244),
                sea_middle: rgb(196, 220, 236),
                sea_edge: rgb(157, 189, 212),
                land: rgb(241, 239, 230),
                lake: rgb(185, 214, 233),
                coast: rgb(142, 156, 147),
                river: rgb(163, 198, 221),
                glow: rgb(214, 230, 242),
                ground_near: rgb(243, 242, 238),
                net: egui::Color32::from_rgba_unmultiplied(0, 30, 60, 22),
                grid: egui::Color32::from_rgba_unmultiplied(0, 30, 60, 44),
            }
        }
    }
}

/// What a row asks the view to show.
enum Target {
    Track(TrackOrigin),
    /// The box of these corners (ECEF, m).
    Corners([[f64; 3]; 2]),
}

/// What a click on the map says about the moment.
pub(crate) enum MarkClick {
    /// One click: the time of the mark that it hit, when it hit one with a time.
    One(Option<Time>),
    /// A double click, which goes to a place and does not choose a moment.
    Double,
}

/// A large mark that a double click goes to: its track and its ground point.
type LargeHit = (TrackOrigin, [f64; 3]);

/// The state of the view. It stays when the user changes the view and when a connection
/// starts or ends.
#[derive(Default)]
pub(crate) struct MapView {
    /// The camera; `None` until the first frame, which knows the size of the view.
    pub(crate) camera: Option<Camera>,
    /// The ground point under the pointer at the press, while it is dragged.
    grab: Option<[f64; 3]>,
    /// The shapes of the globe of the last frame.
    kept: Option<Kept>,
    /// The place where the metre grid is anchored: latitude and longitude (rad).
    anchor: Option<[f64; 2]>,
    /// What the colours of the tracks tell. It stays until the program ends.
    pub(crate) colour: Colouring,
    /// The comparison of the tracks. It stays until the program ends.
    pub(crate) compare: Compare,
    /// The lines every N seconds of the comparison.
    links: Links,
    /// The box of the card of the comparison and its rows in the last frame.
    #[cfg(all(test, debug_assertions))]
    pub(crate) card: Option<(egui::Rect, Option<compare::Table>)>,
    /// The box of the legend in the last frame.
    #[cfg(all(test, debug_assertions))]
    pub(crate) legend: Option<egui::Rect>,
    /// The drawing of each shown track, by its origin.
    drawn: BTreeMap<TrackOrigin, Option<KeptTrack>>,
    /// The view went to the tracks once, or the user moved it: it never moves by itself
    /// again.
    placed: bool,
    /// The views to go back to.
    moves: Moves,
    /// What a row of the list asked the view to go to.
    wanted: Option<Target>,
    /// What the view asks of the map service.
    sheets: Sheets,
    /// The shapes of the KML files of the last frame.
    kml: Option<KeptKml>,
    /// What the click of this frame says about the moment; the caller takes it.
    pub(crate) click: Option<MarkClick>,
    /// The large mark at the last single click, as the marks stood then: a double click
    /// goes there, though the first click may have moved the marks.
    first_click: Option<Option<LargeHit>>,
    /// The next click picks the known point; the caller sets it.
    pub(crate) picking: bool,
    /// The point that the click of this frame picked; the caller takes it.
    pub(crate) picked: Option<KnownPoint>,
    /// The button of the known point was pressed; the caller takes it.
    pub(crate) wants_point: bool,
    /// The satellites were drawn in the last frame, so a click is theirs.
    pub(crate) sky_drawn: bool,
    /// Where the large mark of each shown track was drawn in the last frame.
    #[cfg(all(test, debug_assertions))]
    pub(crate) large: Vec<Option<egui::Pos2>>,
    /// How often the shapes of the globe were made.
    #[cfg(test)]
    pub(crate) made: usize,
    /// How often the shapes of the KML files were made.
    #[cfg(all(test, debug_assertions))]
    pub(crate) kml_made: usize,
}

/// The ground under the tracks: what the user chose, the pictures and the look.
pub(crate) struct GroundMap<'a> {
    pub(crate) ground: Ground,
    pub(crate) pictures: &'a mut Pictures,
    /// The map looks dark.
    pub(crate) dark: bool,
}

/// How the texts on the map are drawn.
#[derive(Clone, Copy)]
struct Ink {
    colour: egui::Color32,
    /// What lies behind a text over pictures.
    plate: Option<egui::Color32>,
}

impl Ink {
    fn new(dark: bool, over_pictures: bool) -> Ink {
        let (visuals, plate) = if dark {
            let plate = egui::Color32::from_black_alpha(PLATE_DARK_ALPHA);
            (egui::Visuals::dark(), plate)
        } else {
            let plate = egui::Color32::from_white_alpha(PLATE_LIGHT_ALPHA);
            (egui::Visuals::light(), plate)
        };
        // Pictures can be white or black anywhere, so the weak colour of the theme is
        // too faint on the plate over them.
        let colour = match over_pictures {
            true => visuals.strong_text_color(),
            false => visuals.text_color(),
        };
        Ink {
            colour,
            plate: over_pictures.then_some(plate),
        }
    }

    /// As [`Ink::new`], with the plate also where there are no pictures.
    fn plated(dark: bool, over_pictures: bool) -> Ink {
        let plate = Ink::new(dark, true).plate;
        Ink {
            plate,
            ..Ink::new(dark, over_pictures)
        }
    }
}

/// The tracks that the map draws.
#[derive(Clone, Copy)]
pub(crate) struct Tracks<'a> {
    /// In the order of the list: the first one lies on top.
    pub(crate) shown: &'a [Shown<'a>],
    /// The KML files, in the order of the list: the first one lies on top.
    pub(crate) kml: &'a [KmlShown<'a>],
    /// The program holds a track, shown or not.
    pub(crate) known: bool,
    /// The time of this frame.
    pub(crate) now: Instant,
    /// The boxes of all receivers, with two receivers or more.
    pub(crate) all: Option<AllBoxes>,
    /// The moment that the user looks at: the large mark of each track of `shown`, in
    /// its order, and `None` for a track that has none. `None` shows the newest points.
    pub(crate) moment: Option<&'a [Option<Held>]>,
    /// Play runs: a held mark and its name look like the others, so that nothing comes
    /// and goes between two epochs.
    pub(crate) playing: bool,
    /// The text at the top that says that a moment of a live track is shown.
    pub(crate) shows: Option<&'a str>,
    /// What the comparison of the tracks needs beside them.
    pub(crate) compared: Compared<'a>,
    /// The base stations of the receivers whose box is on.
    pub(crate) bases: &'a [Base],
}

/// The base station of the corrections of a receiver. It has no `Debug` text: it holds
/// positions.
pub(crate) struct Base {
    /// The place of the station in ECEF (m).
    pub(crate) station: [f64; 3],
    /// The position of the receiver in ECEF (m), when it has one.
    pub(crate) receiver: Option<[f64; 3]>,
    /// The name of the receiver.
    pub(crate) name: String,
}

/// Longitude and latitude of the ECEF point `p` in degrees.
fn lon_lat_deg(p: [f64; 3]) -> [f64; 2] {
    let place = on_ground(p);
    [place.longitude_rad(), place.latitude_rad()].map(f64::to_degrees)
}

impl Base {
    /// The point on the ellipsoid below the station.
    fn ground(&self) -> [f64; 3] {
        path::on_ellipsoid(lon_lat_deg(self.station))
    }

    /// The name of the mark on the map, with the straight distance to the receiver.
    fn label(&self) -> String {
        let name = format!("Base of {}", self.name);
        match self.receiver {
            Some(receiver) => {
                let away = distance_text(distance_m(self.station, receiver));
                format!("{name}, {away}")
            }
            None => name,
        }
    }
}

/// The dashed line on the ground from the receiver to its base station, with a rim: the
/// parts of the great circle that the view shows, so a base behind the horizon or out
/// of view has a line to the edge.
pub(crate) fn base_line(
    projection: &Projection,
    base: &Base,
    color: egui::Color32,
    rim: egui::Color32,
) -> Vec<egui::Shape> {
    let Some(receiver) = base.receiver else {
        return Vec::new();
    };
    let ends = [lon_lat_deg(receiver), lon_lat_deg(base.station)];
    let step = f64::from(LINE_STEP_POINTS);
    let parts: Vec<Vec<egui::Pos2>> = path::line(&ends, path::PIECE_M)
        .iter()
        .flat_map(|part| path::visible(projection, part, false, step))
        .map(|part| part.into_iter().map(|at| projection.screen(at)).collect())
        .collect();
    let strokes = [
        egui::Stroke::new(BASE_LINE_WIDTH + 2.0 * TRACK_EDGE, rim),
        egui::Stroke::new(BASE_LINE_WIDTH, color),
    ];
    let dashed = |stroke| {
        let parts = parts.iter();
        parts.flat_map(move |part| egui::Shape::dashed_line(part, stroke, BASE_DASH, BASE_GAP))
    };
    strokes.into_iter().flat_map(dashed).collect()
}

/// The point of `one` that gets the large mark: with a moment, that of `mark`, else the
/// newest one of a track that grows.
fn large_point<'a>(one: &Shown<'a>, mark: Option<Option<Held>>) -> Option<&'a TrackPoint> {
    match mark {
        Some(mark) => one.track.epochs().get(mark?.index),
        None => {
            one.track.newest_at()?;
            one.track.points().next_back()
        }
    }
}

impl Tracks<'_> {
    /// The mark of the track at `index` of `shown`; `None` without a moment.
    fn mark(&self, index: usize) -> Option<Option<Held>> {
        let moment = self.moment?;
        Some(moment.get(index).copied().flatten())
    }

    /// How long before the moment the mark of the track at `index` is (s), when the map
    /// says so: a held one while the time stands.
    fn held_age(&self, index: usize) -> Option<f64> {
        let age = self.mark(index)??.age_s;
        age.filter(|_| !self.playing)
    }
}

/// The shapes of the KML files, with what they were made for.
struct KeptKml {
    camera: Camera,
    rect: egui::Rect,
    dark: bool,
    /// The number of each file and the state of its boxes.
    files: Vec<(u64, Vec<bool>)>,
    drawing: Drawing,
}

/// The shapes of the globe, with what they were made for.
struct Kept {
    camera: Camera,
    rect: egui::Rect,
    dark: bool,
    pixels_per_point: f32,
    ground: Ground,
    pictures: ground::Shown,
    globe: Globe,
}

/// The shapes of the globe.
#[derive(Clone)]
struct Globe {
    shapes: Vec<egui::Shape>,
    /// The services whose pictures are among the shapes.
    drawn: Vec<&'static Source>,
}

/// What the buttons ask for.
#[derive(Default)]
struct Buttons {
    go_to_receiver: bool,
    /// The button **Follow** was clicked.
    follow: bool,
    show_all: bool,
    whole_earth: bool,
    back: bool,
    closer: bool,
    farther: bool,
    satellites: bool,
    /// The button of the signal lines was clicked.
    lines: bool,
    /// The button of the paths was clicked.
    paths: bool,
    /// A box of all receivers was clicked: which one, and whether all go on.
    all: Option<(Position, bool)>,
    /// The turn of an arrow key, in parts of the view, as a drag of the globe.
    turn: egui::Vec2,
}

/// Adds what the keys ask to `asked`. They hold while no widget takes the keyboard, no
/// menu is open and no Ctrl, Cmd or Alt is held.
fn keys(ui: &egui::Ui, asked: &mut Buttons) {
    let ctx = ui.ctx();
    if ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
        return;
    }
    ui.input(|input| {
        let held = input.modifiers;
        if held.ctrl || held.command || held.alt {
            return;
        }
        let pressed = |key| input.key_pressed(key);
        asked.go_to_receiver |= pressed(egui::Key::F);
        asked.show_all |= pressed(egui::Key::A);
        asked.back |= pressed(egui::Key::Backspace);
        asked.closer |= pressed(egui::Key::Plus) || pressed(egui::Key::Equals);
        asked.farther |= pressed(egui::Key::Minus);
        // The view looks further the way of the arrow: the globe moves against it.
        for (key, turn) in [
            (egui::Key::ArrowLeft, egui::vec2(TURN_PART, 0.0)),
            (egui::Key::ArrowRight, egui::vec2(-TURN_PART, 0.0)),
            (egui::Key::ArrowUp, egui::vec2(0.0, TURN_PART)),
            (egui::Key::ArrowDown, egui::vec2(0.0, -TURN_PART)),
        ] {
            if pressed(key) {
                asked.turn += turn;
            }
        }
    });
}

/// What the buttons can do now.
struct Offer {
    /// A position of the receiver can be gone to: with a moment, one of it.
    receiver: bool,
    /// A position of the receiver is shown, at any time.
    positions: bool,
    /// The view follows the receiver.
    follow: bool,
    /// The program holds a track, shown or not.
    known: bool,
    /// A track is shown.
    any: bool,
    /// There is a view to go back to.
    back: bool,
    /// A satellite has a place.
    satellites: bool,
    /// The selected receiver is a recording.
    recording: bool,
    /// The satellites are those of a moment of a live receiver.
    past: bool,
    /// The buttons of the layer of the satellites, while it is on.
    layer: Option<Toggles>,
    all: Option<AllBoxes>,
}

/// The buttons of the layer of the satellites.
struct Toggles {
    /// The eye is far enough for the layer: else they are off.
    far_enough: bool,
    lines: bool,
    paths: bool,
}

/// Why the button **Satellites** is off at a moment of a live receiver.
const PAST_HOVER: &str = "No satellite with a place at this moment.";

/// Why the buttons of the layer of the satellites are off.
const NEAR_HOVER: &str = "Zoom out or press Satellites to see them.";

/// The word before the boxes of all receivers, and the words of the boxes.
const ALL_TEXT: &str = "All receivers:";
const ALL_RAW_TEXT: &str = "raw";
const ALL_PROCESSED_TEXT: &str = "processed";

/// What the box `processed` of all receivers would start: now for `count` connected
/// receivers, and with `later` for one that is not connected. `None` for nothing.
pub(crate) fn starts_text(count: usize, later: bool) -> Option<String> {
    let receivers = if count == 1 { "receiver" } else { "receivers" };
    let now = (count > 0).then(|| format!("Starts the calculation for {count} {receivers}."));
    let later = later.then(|| LATER_TEXT.to_owned());
    let lines: Vec<String> = now.into_iter().chain(later).collect();
    (!lines.is_empty()).then(|| lines.join(" "))
}

const LATER_TEXT: &str = "A receiver that is not connected starts at its next Connect.";

/// The word and the two boxes of all receivers. A click on a box that is off or mixed
/// asks for all on, on one that is on for all off.
fn all_boxes(ui: &mut egui::Ui, all: AllBoxes) -> Option<(Position, bool)> {
    let mut asked = None;
    keep_group(ui, "all receivers", |ui| {
        let word = ui.add(egui::Label::new(ALL_TEXT).selectable(false));
        let mut one = |ui: &mut egui::Ui, position, text, state| {
            let mut on = state == AllBox::On;
            let boxed = egui::Checkbox::new(&mut on, text).indeterminate(state == AllBox::Mixed);
            let response = ui.add_enabled(all.rows, boxed);
            if response.clicked() {
                asked = Some((position, state != AllBox::On));
            }
            response
        };
        let raw = one(ui, Position::Raw, ALL_RAW_TEXT, all.raw);
        let processed = one(ui, Position::Processed, ALL_PROCESSED_TEXT, all.processed);
        let starts = starts_text(all.starts, all.later);
        let processed = match starts.filter(|_| all.processed != AllBox::On) {
            Some(text) => processed.on_hover_text(text),
            None => processed,
        };
        [word, raw, processed]
    });
    asked
}

/// The row of buttons over the map. It wraps in a narrow window.
fn buttons(
    ui: &mut egui::Ui,
    offer: &Offer,
    colouring: &mut Colouring,
    compare: &mut Compare,
) -> Buttons {
    let plain = |ui: &mut egui::Ui, enabled: bool, text: &str, hover: &str| {
        let response = ui.add_enabled(enabled, egui::Button::new(text));
        response.on_hover_text(hover).clicked()
    };
    ui.horizontal_wrapped(|ui| {
        let why = if offer.positions {
            "No position of the receiver at this moment."
        } else if offer.known {
            "Switch on a position of the receiver."
        } else {
            "No position of the receiver."
        };
        let response = ui
            .add_enabled(offer.receiver, egui::Button::new("Go to receiver"))
            .on_disabled_hover_text(why);
        let go_to_receiver = response.on_hover_text("Go to receiver (F)").clicked();
        // A view that waits for a position can still be told to stop.
        let can_follow = offer.receiver || offer.follow;
        let button = egui::Button::selectable(offer.follow, "Follow");
        let response = ui
            .add_enabled(can_follow, button)
            .on_disabled_hover_text(why);
        let follow = response
            .on_hover_text("Keeps the receiver in view while it moves.")
            .clicked();
        ui.separator();
        let show_all = plain(ui, offer.any, "Show all", "Show all (A)");
        let response = ui
            .add_enabled(offer.satellites, egui::Button::new("Satellites"))
            .on_disabled_hover_text(if offer.past {
                PAST_HOVER.to_owned()
            } else {
                let none = none_text("satellite with a place", offer.recording);
                format!("{none}.")
            });
        let satellites = response
            .on_hover_text("Shows the Earth and all satellites of the receiver.")
            .clicked();
        let whole_earth = ui.button("Whole Earth").clicked();
        let back = plain(ui, offer.back, "Back", "Back (Backspace)");
        ui.separator();
        let closer = plain(ui, true, "+", "Zoom in (+)");
        let farther = plain(ui, true, "-", "Zoom out (-)");
        legend::list(ui, colouring);
        let button = egui::Button::selectable(compare.on, "Compare");
        let response = ui.add(button);
        if response
            .on_hover_text("Distances between the shown tracks.")
            .clicked()
        {
            compare.on = !compare.on;
        }
        let all = offer.all.and_then(|all| all_boxes(ui, all));
        let [lines, paths] = offer.layer.as_ref().map_or([false; 2], |layer| {
            let toggle = |ui: &mut egui::Ui, on, text| {
                let button = egui::Button::selectable(on, text);
                let response = ui.add_enabled(layer.far_enough, button);
                response.on_disabled_hover_text(NEAR_HOVER)
            };
            let mut lines = false;
            keep_group(ui, "show", |ui| {
                let word = ui.add(egui::Label::new("Show").selectable(false));
                let first = toggle(ui, layer.lines, "signal lines");
                lines = first.clicked();
                [word, first]
            });
            [lines, toggle(ui, layer.paths, "paths, 1 hour").clicked()]
        });
        Buttons {
            turn: egui::Vec2::ZERO,
            go_to_receiver,
            follow,
            show_all,
            whole_earth,
            back,
            closer,
            farther,
            satellites,
            lines,
            paths,
            all,
        }
    })
    .inner
}

/// The point that a pick at `pos` gives: the place of a KML file whose dot is within
/// [`PICK_REACH_POINTS`], of two as near that of the file that is first in the list,
/// else the ground there. `None` beside the globe.
fn pick_at(projection: &Projection, kml: &[KmlShown<'_>], pos: egui::Pos2) -> Option<KnownPoint> {
    let parts = kml.iter().flat_map(|file| &file.parts);
    let near = parts
        .flat_map(|shapes| shapes.places())
        .filter_map(|(place, name)| {
            let away = seen_inside(projection, place)?.distance(pos);
            (away <= PICK_REACH_POINTS).then_some((away, place, name))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, place, name)) = near {
        let source = PointSource::Place(name.cloned());
        return Some(KnownPoint::on_ground(place, source));
    }
    let ground = geodetic_to_ecef(&projection.ground_at(pos)?).into_array();
    Some(KnownPoint::on_ground(ground, PointSource::Picked))
}

/// An open triangle at a base station, over its rim.
fn base_mark(at: egui::Pos2, color: egui::Color32, rim: egui::Color32) -> Vec<egui::Shape> {
    // The corners of an equal-sided triangle on a circle of `KNOWN_RING`.
    let (side, low) = (0.866 * KNOWN_RING, 0.5 * KNOWN_RING);
    let corners = [(0.0, -KNOWN_RING), (side, low), (-side, low)];
    let points: Vec<_> = corners.map(|(x, y)| at + egui::vec2(x, y)).to_vec();
    [
        (rim, BASE_MARK_WIDTH + 2.0 * TRACK_EDGE),
        (color, BASE_MARK_WIDTH),
    ]
    .map(|(color, width)| egui::Shape::closed_line(points.clone(), egui::Stroke::new(width, color)))
    .to_vec()
}

/// The ring with a cross at the known point, over its rim.
fn known_ring(at: egui::Pos2, color: egui::Color32, rim: egui::Color32) -> Vec<egui::Shape> {
    let width = draw::LINE_WIDTH;
    let strokes = [
        egui::Stroke::new(width + 2.0 * TRACK_EDGE, rim),
        egui::Stroke::new(width, color),
    ];
    let mut out = Vec::new();
    for stroke in strokes {
        out.push(egui::Shape::circle_stroke(at, KNOWN_RING, stroke));
        for arm in [egui::vec2(KNOWN_ARM, 0.0), egui::vec2(0.0, KNOWN_ARM)] {
            out.push(egui::Shape::line_segment([at - arm, at + arm], stroke));
        }
    }
    out
}

/// The position that **Go to receiver** looks at: that of the selected receiver, else
/// that of rtklib2; with a moment its epoch, else its newest point.
fn receiver_place(tracks: Tracks<'_>) -> Option<(TrackOrigin, [f64; 3])> {
    let places = tracks.shown.iter().enumerate();
    let places = places.filter(|(_, one)| one.selected);
    let places = places.filter_map(|(index, one)| {
        let origin = one.track.origin();
        origin.receiver()?;
        let point = match tracks.mark(index) {
            Some(mark) => one.track.epochs().get(mark?.index)?,
            None => one.track.points().next_back()?,
        };
        Some((origin, point.ground()))
    });
    // The position that the receiver reports comes before the computed one.
    places.min_by_key(|&(origin, _)| origin)
}

impl MapView {
    /// The rectangle of the globe in the last frame.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn rect(&self) -> Option<egui::Rect> {
        self.kept.as_ref().map(|kept| kept.rect)
    }

    /// Keeps the camera where a test put it: the view does not go to the tracks by
    /// itself.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn stay(&mut self) {
        self.placed = true;
    }

    /// True while the view follows the receiver.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn follows(&self) -> bool {
        self.moves.follow
    }

    /// The marks of the track of `origin` as drawn in the last frame.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn marks_of(&self, origin: TrackOrigin) -> Vec<egui::Pos2> {
        let kept = self.drawn.get(&origin).and_then(Option::as_ref);
        kept.map_or_else(Vec::new, |kept| kept.marks().to_vec())
    }

    /// Makes the next frame show the track of `origin`.
    pub(crate) fn go_to(&mut self, origin: TrackOrigin) {
        self.wanted = Some(Target::Track(origin));
    }

    /// Makes the next frame show the box of `corners`.
    pub(crate) fn go_to_corners(&mut self, corners: [[f64; 3]; 2]) {
        self.wanted = Some(Target::Corners(corners));
    }

    /// The camera after the moves that the program makes: once to the tracks, and then
    /// the jumps that the user asks for.
    fn moves_of_program(
        &mut self,
        mut camera: Camera,
        buttons: &Buttons,
        tracks: Tracks<'_>,
        size: egui::Vec2,
    ) -> Camera {
        let (shown, kml) = (tracks.shown, tracks.kml);
        // The first move to the tracks is no jump: there is no view to go back to.
        let everything = || ball_of(track_points(shown).chain(kml_points(kml)));
        if !self.placed && (!shown.is_empty() || kml_points(kml).next().is_some()) {
            camera = camera_at(camera, everything(), size).unwrap_or(camera);
            self.placed = true;
        }
        // Another move of the user ends the follow.
        if buttons.show_all || buttons.whole_earth || buttons.back || self.wanted.is_some() {
            self.moves.follow = false;
        }
        if buttons.back
            && let Some(before) = self.moves.back()
        {
            self.placed = true;
            return before;
        }
        if buttons.show_all
            && let Some(to) = camera_at(camera, everything(), size)
        {
            camera = self.jump(camera, to);
        }
        if buttons.whole_earth {
            camera = self.jump(camera, Camera::whole_earth(camera.lat, camera.lon, size));
        }
        if buttons.go_to_receiver
            && let Some((_, place)) = receiver_place(tracks)
        {
            camera = self.jump(camera, moves::focus(camera, place));
        }
        let wanted = match self.wanted.take() {
            Some(Target::Track(origin)) => shown
                .iter()
                .position(|s| s.track.origin() == origin)
                .and_then(|one| camera_on(camera, &shown[one..=one], size)),
            Some(Target::Corners(corners)) => camera_at(camera, ball_of(corners.into_iter()), size),
            None => None,
        };
        if let Some(to) = wanted {
            camera = self.jump(camera, to);
        }
        camera
    }

    /// Keeps the camera `from` for **Back** and gives `to`.
    fn jump(&mut self, from: Camera, to: Camera) -> Camera {
        if to != from {
            self.moves.jump(from);
        }
        self.placed = true;
        to
    }

    /// Another view is open: nothing more is asked of the map service.
    pub(crate) fn leave(&mut self, pictures: &mut Pictures) {
        self.sheets.leave(pictures);
    }

    /// How often the lists of the tiles were made.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn listings(&self) -> usize {
        self.sheets.listings
    }

    /// Draws the view in the rest of `ui` and does what the user asks for. Returns the
    /// box of all receivers that the user clicked, which the caller does.
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        tracks: Tracks<'_>,
        map: GroundMap<'_>,
        mut sky: Option<Sky<'_>>,
    ) -> Option<(Position, bool)> {
        let any = sky
            .as_ref()
            .is_some_and(|sky| sky.placed().any(|(_, place)| place.is_some()));
        // Whether the eye was far enough in the frame before, which knew the size of the
        // view.
        let drew = self
            .camera
            .zip(self.kept.as_ref())
            .is_some_and(|(camera, kept)| orbits::in_range(&Projection::new(camera, kept.rect)));
        let offer = Offer {
            satellites: any,
            recording: sky.as_ref().is_some_and(|sky| sky.recording),
            past: tracks.moment.is_some() && sky.as_ref().is_some_and(|sky| !sky.recording),
            // They stand in the row by the box alone, so that the row does not change
            // with the range.
            layer: sky
                .as_ref()
                .filter(|sky| sky.view.shown && sky.known)
                .map(|sky| Toggles {
                    far_enough: drew,
                    lines: sky.view.lines,
                    paths: sky.view.paths,
                }),
            receiver: receiver_place(tracks).is_some(),
            positions: receiver_place(Tracks {
                moment: None,
                ..tracks
            })
            .is_some(),
            follow: self.moves.follow,
            known: tracks.known,
            any: !tracks.shown.is_empty() || kml_points(tracks.kml).next().is_some(),
            back: self.moves.can_go_back(),
            all: tracks.all,
        };
        let mut buttons = buttons(ui, &offer, &mut self.colour, &mut self.compare);
        keys(ui, &mut buttons);
        // A key does nothing while its button is off.
        buttons.show_all &= offer.any;
        buttons.back &= offer.back;
        if buttons.follow {
            self.moves.follow = !self.moves.follow;
            buttons.go_to_receiver |= self.moves.follow;
        }
        let selected = receiver_place(tracks).and_then(|(origin, _)| origin.receiver());
        buttons.go_to_receiver |= self.moves.selection(selected);
        if let Some(sky) = sky.as_mut() {
            sky.view.shown |= buttons.satellites;
            sky.view.lines ^= buttons.lines;
            sky.view.paths ^= buttons.paths;
        }
        let size = ui.available_size();
        if size.x < 1.0 || size.y < 1.0 {
            return buttons.all;
        }
        let (response, painter) = ui.allocate_painter(size, egui::Sense::click_and_drag());
        let rect = response.rect;
        let mut camera = self.camera.unwrap_or_else(|| {
            let (lat, lon) = FIRST_TARGET_DEG;
            Camera::whole_earth(lat.to_radians(), lon.to_radians(), rect.size())
        });
        camera = self.moves_of_program(camera, &buttons, tracks, rect.size());
        let placed: Vec<_> = sky
            .as_ref()
            .filter(|sky| sky.view.shown)
            .map(|sky| sky.placed().collect())
            .unwrap_or_default();
        let objects = satellites::objects(&placed);
        if buttons.satellites {
            let receiver = sky.as_ref().and_then(|sky| sky.receiver);
            let places: Vec<_> = objects.iter().map(|one| one.place).collect();
            self.moves.follow = false;
            if let Some(to) = orbits::camera(receiver, &places, camera, rect.size()) {
                camera = self.jump(camera, to);
            }
        }
        let before = camera;
        self.drag(ui, &response, &mut camera);
        // While the view follows the receiver, a zoom goes around it.
        let followed = receiver_place(tracks).filter(|_| self.moves.follow);
        let around = followed
            .and_then(|(_, place)| seen_at(&Projection::new(camera, rect), place))
            .filter(|&pos| rect.contains(pos));
        if buttons.turn != egui::Vec2::ZERO {
            self.moves.follow = false;
            camera.turn_by(buttons.turn * rect.size(), rect);
        }
        // A click is judged on the view that the user saw.
        let clicked = response.clicked().then(|| response.interact_pointer_pos());
        let mut on_satellite = false;
        let seen = Projection::new(before, rect);
        // While the satellites are drawn, a click is theirs.
        let sky_drawn = orbits::in_range(&seen) && !objects.is_empty();
        if let (Some(pos), Some(sky)) = (clicked.flatten(), sky.as_mut()) {
            let again = response.double_clicked();
            on_satellite = choose_at(&seen, &objects, &mut sky.view.chosen, pos, again);
        }
        self.click = None;
        self.sky_drawn = sky_drawn;
        self.picked = None;
        if let Some(pos) = clicked.flatten() {
            if self.picking && !sky_drawn {
                self.picked = pick_at(&seen, tracks.kml, pos);
                // A pick takes no moment, and a double click after it takes back none.
                self.click = self.picked.is_some().then_some(MarkClick::One(None));
                self.first_click = Some(None);
            } else if response.double_clicked() {
                self.click = (!sky_drawn).then_some(MarkClick::Double);
            } else {
                let mark = (!sky_drawn).then(|| self.mark_at(&seen, tracks, pos));
                self.click =
                    mark.map(|mark| MarkClick::One(mark.and_then(|(_, point)| point.time())));
                self.first_click = (!sky_drawn).then(|| large_near(&seen, tracks, pos));
            }
        }
        if response.double_clicked()
            && !on_satellite
            && self.picked.is_none()
            && let Some(pos) = response.interact_pointer_pos()
        {
            camera = self.double_click(camera, rect, pos, tracks, around);
        }
        if buttons.closer {
            camera.zoom(1.0 / BUTTON_FACTOR, around.unwrap_or(rect.center()), rect);
        }
        if buttons.farther {
            camera.zoom(BUTTON_FACTOR, around.unwrap_or(rect.center()), rect);
        }
        wheel(ui, &response, &mut camera, around);
        // What the user does with the view holds from now on.
        self.placed |= camera != before || buttons.closer || buttons.farther;
        if let Some((_, place)) = followed.filter(|_| self.moves.follow)
            && let Some(to) = moves::follow(camera, place, rect)
        {
            camera = to;
        }
        self.camera = Some(camera);
        let projection = Projection::new(camera, rect);
        let GroundMap {
            ground,
            pictures,
            dark,
        } = map;
        let pixels_per_point = ui.ctx().pixels_per_point();
        let (shown, after) = self.sheets.frame(
            camera,
            &projection,
            ground,
            pictures,
            pixels_per_point,
            tracks.now,
        );
        repaint_after(ui, after);
        let cover = shown.cover();
        let globe = self.globe(Kept {
            camera,
            rect,
            dark,
            pixels_per_point,
            ground,
            pictures: shown,
            globe: Globe {
                shapes: Vec::new(),
                drawn: Vec::new(),
            },
        });
        painter.extend(globe.shapes);
        let (missing, places) = self.draw_kml(&painter, camera, &projection, tracks.kml, dark);
        let over_pictures = !globe.drawn.is_empty();
        let ink = Ink::new(dark, over_pictures);
        let notice = orbits::notice(&projection, &objects);
        let layer = sky
            .as_mut()
            .and_then(|sky| layer_of(sky, objects, &projection, dark));
        if let Some(layer) = &layer {
            layer.draw_lines(&painter, &projection);
        }
        let hovered = layer.as_ref().and_then(|layer| {
            let pos = response.hover_pos().filter(|_| !response.dragged())?;
            orbits::hit(&projection, &layer.objects, pos)
        });
        let marks = layer.is_none();
        let (newest, under) = self.draw_tracks(&painter, camera, &projection, tracks, dark, marks);
        let table =
            (self.compare.on && marks).then(|| compare::table(tracks, self.compare.reference));
        let table = table.flatten();
        let (every_s, ends) = self.links_of(tracks, table.as_ref(), &projection);
        let known = tracks.compared.point.filter(|_| marks);
        let known = known.and_then(|point| {
            let at = seen_inside(&projection, point.ground())?;
            Some((at, point.label()))
        });
        let mut over_lines = Vec::new();
        let color = Ink::new(dark, false).colour;
        if self.compare.on && marks {
            let ink = draw::LineInk {
                color,
                rim: edge_colour(dark),
                rim_width: TRACK_EDGE,
            };
            let around = estimates_of(tracks, self.colour, dark);
            let every = links::shapes(&projection, &ends, ink.color, ink.rim);
            let table = table.as_ref();
            over_lines = draw::under(&projection, &self.compare, table, &around, every, ink);
        }
        if let Some((at, _)) = known {
            over_lines.extend(known_ring(at, color, edge_colour(dark)));
        }
        let mut bases = Vec::new();
        for base in tracks.bases.iter().filter(|_| marks) {
            let rim = edge_colour(dark);
            over_lines.extend(base_line(&projection, base, color, rim));
            if let Some(at) = seen_inside(&projection, base.ground()) {
                over_lines.extend(base_mark(at, color, edge_colour(dark)));
                bases.push((at, base.label()));
            }
        }
        painter.set(under, egui::Shape::Vec(over_lines));
        #[cfg(all(test, debug_assertions))]
        {
            self.large.clone_from(&newest);
        }
        let over_tracks = painter.add(egui::Shape::Noop);
        let note = grid_note(&projection, cover);
        let scale = scale_bar(&painter, &projection, note, ink);
        let (state, after) = self
            .sheets
            .state_text(ground, pictures, tracks.now, over_pictures);
        repaint_after(ui, after);
        // The text on what does not fit gives way to one on the pictures.
        let state = state.or_else(|| (missing > 0).then(|| MISSING_TEXT.to_owned()));
        let mut taken = vec![scale.area];
        // Names and the lines at the top have their plate without pictures too.
        let named = Ink::plated(dark, over_pictures);
        let pick = (self.picking && !self.sky_drawn).then(|| PICK_TEXT.to_owned());
        let top = top_texts(
            &painter,
            &projection,
            [pick, tracks.shows.map(str::to_owned), state],
            notice,
            named,
            ink,
        );
        // The card stands below the texts at the top.
        let below = top.iter().map(|text| text.bottom() + TEXT_GAP);
        let card_top = below.fold(rect.top() + MARGIN, f32::max);
        taken.extend(top);
        // Over a satellite the card of the satellite stands there.
        let corner = egui::pos2(rect.right() - MARGIN, card_top);
        #[cfg(all(test, debug_assertions))]
        {
            self.card = None;
        }
        if self.compare.on && marks {
            let card = card::Card {
                tracks,
                table: table.as_ref(),
                colouring: self.colour,
                dark,
                every_s,
            };
            let (area, wanted) = card::show(ui, rect, corner, &card, &mut self.compare);
            self.wants_point |= wanted;
            taken.push(area);
            #[cfg(all(test, debug_assertions))]
            {
                self.card = Some((area, table));
            }
        }
        let above = if over_pictures {
            let around = attribution(ui, &painter, &projection, &globe.drawn, scale, ink);
            taken.push(around);
            around.top() - TEXT_GAP - PLATE_MARGIN
        } else {
            taken.extend(built_in_source(&painter, &projection, ink));
            projection.rect().bottom() - MARGIN - LINE_HEIGHT - TEXT_GAP
        };
        // Over a satellite no place on the ground is told.
        if hovered.is_none() {
            taken.extend(pointer_place(&painter, &response, &projection, above, ink));
        }
        // Without marks there is no colour to name.
        let legend = (marks && self.colour == Colouring::Kind)
            .then(|| legend::draw(&painter, rect, scale.area, &taken, tracks.shown, dark))
            .flatten();
        taken.extend(legend);
        #[cfg(all(test, debug_assertions))]
        {
            self.legend = legend;
        }
        // The names of things give way to the texts above, and the cities to all.
        if let Some(layer) = &layer {
            let shapes = layer.shapes(&painter, &projection, tracks, &mut taken, named);
            painter.set(over_tracks, egui::Shape::Vec(shapes));
        }
        // The known point and then the base stations have their names at their marks.
        let known = known.map(|(at, label)| (at, label.to_owned()));
        let marked: Vec<_> = known.into_iter().chain(bases).collect();
        let used = names(&painter, &projection, tracks, &newest, marked, taken, named);
        let used = place_names(&painter, &projection, &places, used, named);
        if !over_pictures && layer.is_none() {
            cities(&painter, &projection, &used, ink.colour);
        }
        if let Some(one) = hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            let text = satellites::hover_text(one);
            response.clone().on_hover_ui_at_pointer(|ui| {
                ui.label(text);
            });
        }
        if marks && !response.dragged() {
            self.mark_hover(ui, &response, &projection, tracks);
        }
        if let Some(layer) = &layer
            && let Some(one) = layer.objects.iter().find(|object| object.chosen)
        {
            let state = CardState {
                receiver: layer.receiver,
                paths: layer.paths,
                stale: layer.colours.stale,
            };
            satellites::card(ui, rect, corner, one, state);
        }
        if let Some(sky) = sky {
            let counted = sky.view.shown && orbits::in_range(&projection) && !placed.is_empty();
            let counts = counted.then(|| Counts::of(&placed, &projection));
            if counts != sky.view.counts {
                sky.view.counts = counts;
                // The left panel and the status bar are drawn before this view.
                ui.ctx().request_repaint();
            }
        }
        buttons.all
    }

    /// The N of the lines every N seconds from the reference of `table`, and with that
    /// choice their ends.
    fn links_of(
        &mut self,
        tracks: Tracks<'_>,
        table: Option<&compare::Table>,
        projection: &Projection,
    ) -> (Option<f64>, Vec<[[f64; 3]; 2]>) {
        let Some(table) = table else {
            return (None, Vec::new());
        };
        // Lines at every N seconds are about a track alone.
        let compare::Referred::Track(of_reference) = table.reference else {
            return (None, Vec::new());
        };
        let Some(reference) = tracks.shown.get(of_reference) else {
            return (None, Vec::new());
        };
        let Some(newest) = reference.track.points().next_back() else {
            return (None, Vec::new());
        };
        let others = tracks.shown.iter().enumerate();
        let others = others.filter(|&(index, _)| index != of_reference);
        let others: Vec<_> = others.map(|(_, one)| links_layer(one.track)).collect();
        let mpp = projection.metres_per_point_at(newest.ground());
        let every_s = self
            .links
            .every_s(links_layer(reference.track), others.len(), mpp);
        let ends = every_s.filter(|_| self.compare.lines == compare::Lines::Every);
        let ends = ends.map_or_else(Vec::new, |every_s| {
            self.links
                .lines(links_layer(reference.track), &others, every_s)
        });
        (every_s, ends)
    }

    /// The shapes of the globe: made again only when something of `wanted` changed.
    fn globe(&mut self, mut wanted: Kept) -> Globe {
        let same = |kept: &Kept| {
            (kept.camera, kept.rect, kept.dark, kept.ground)
                == (wanted.camera, wanted.rect, wanted.dark, wanted.ground)
                && kept.pixels_per_point == wanted.pixels_per_point
                && kept.pictures == wanted.pictures
        };
        let kept = self.kept.take().filter(same).unwrap_or_else(|| {
            let camera = wanted.camera;
            let anchor = anchor_for(self.anchor, camera.lat, camera.lon);
            self.anchor = Some(anchor);
            #[cfg(test)]
            {
                self.made += 1;
            }
            let projection = Projection::new(camera, wanted.rect);
            wanted.globe = globe_shapes(
                &projection,
                Palette::of(wanted.dark),
                anchor,
                &wanted.pictures,
            );
            wanted
        });
        let globe = kept.globe.clone();
        self.kept = Some(kept);
        globe
    }

    /// Draws the shapes of the KML files: all areas, then all lines, then all dots. They
    /// are made again only when the view, the look of the map or a box changes. Returns
    /// how much does not fit, and the names of the places that are dots.
    fn draw_kml(
        &mut self,
        painter: &egui::Painter,
        camera: Camera,
        projection: &Projection,
        files: &[KmlShown<'_>],
        dark: bool,
    ) -> (usize, Vec<Name>) {
        if files.is_empty() {
            self.kml = None;
            return (0, Vec::new());
        }
        let rect = projection.rect();
        let same =
            |kept: &KeptKml| {
                (kept.camera, kept.rect, kept.dark) == (camera, rect, dark)
                    && kept.files.len() == files.len()
                    && kept.files.iter().zip(files).all(|((number, boxes), file)| {
                        (*number, boxes) == (file.number, &file.boxes)
                    })
            };
        let kept = self.kml.take().filter(same).unwrap_or_else(|| {
            #[cfg(all(test, debug_assertions))]
            {
                self.kml_made += 1;
            }
            let names: Vec<Arc<str>> = files.iter().map(|one| Arc::from(one.name)).collect();
            // The first file of the list lies on top, so it is drawn last.
            let wanted: Vec<Wanted<'_>> = files
                .iter()
                .zip(&names)
                .rev()
                .flat_map(|(file, name)| {
                    // A file that shows as a ring has no names of places. A file that is
                    // one dot never does: its dot carries a name.
                    let one_dot = file.is_one_dot();
                    let ball = ball_of(kml_points(std::slice::from_ref(file)));
                    let named = one_dot || small_ball(projection, ball).is_none();
                    let unnamed = one_dot.then_some(name);
                    file.parts.iter().map(move |&shapes| Wanted {
                        shapes,
                        named,
                        unnamed,
                    })
                })
                .collect();
            KeptKml {
                camera,
                rect,
                dark,
                files: files
                    .iter()
                    .map(|one| (one.number, one.boxes.clone()))
                    .collect(),
                drawing: shapes::draw(projection, &wanted, ShapeColours::of(dark)),
            }
        });
        let drawing = &kept.drawing;
        for shapes in [&drawing.areas, &drawing.lines, &drawing.dots] {
            painter.extend(shapes.iter().cloned());
        }
        let names = drawing.names.iter().map(|one| Name {
            at: one.at,
            text: Arc::clone(&one.text),
        });
        let told = (drawing.missing, names.collect());
        self.kml = Some(kept);
        told
    }

    /// Draws the shown tracks: the last one of the list first, then the large marks.
    /// Returns where the large mark of each shown track is drawn, when it is, and the
    /// place under the large marks for what the comparison draws.
    fn draw_tracks(
        &mut self,
        painter: &egui::Painter,
        camera: Camera,
        projection: &Projection,
        tracks: Tracks<'_>,
        dark: bool,
        marks: bool,
    ) -> (Vec<Option<egui::Pos2>>, egui::layers::ShapeIdx) {
        let visible = tracks.shown;
        let colouring = self.colour;
        self.drawn
            .retain(|origin, _| visible.iter().any(|s| s.track.origin() == *origin));
        let edge = edge_colour(dark);
        let limits = Limits::shared(visible.len());
        let shapes_max = SHAPES_MAX / visible.len().max(1);
        for shown in visible.iter().rev() {
            let slot = self.drawn.entry(shown.track.origin()).or_default();
            let thinned = KeptTrack::update(slot, camera, projection, shown.track, limits);
            let line = colouring.line(shown.color, TRACK_LINE_WIDTH, dark);
            track_lines(painter, thinned, line, edge);
            if marks {
                let ink = MarkInk {
                    colouring,
                    dark,
                    edge,
                };
                track_marks(painter, thinned, shown, ink, shapes_max);
            }
        }
        let under = painter.add(egui::Shape::Noop);
        let mut newest: Vec<_> = visible
            .iter()
            .enumerate()
            .rev()
            .map(|(index, shown)| {
                let ink = MarkInk {
                    colouring,
                    dark,
                    edge,
                };
                let mark = tracks.mark(index);
                let hollow = tracks.held_age(index).is_some();
                let large = || large_mark(painter, projection, shown, mark, ink);
                let at = marks.then(large)??;
                if hollow {
                    let inner = NEWEST_MARK_RADIUS * HOLLOW_PART;
                    paint_mark(painter, at, inner, shown.mark, edge);
                }
                Some(at)
            })
            .collect();
        newest.reverse();
        (newest, under)
    }

    /// The camera after a double click at `pos`: to the large mark of a track near
    /// there, else closer, around the followed place `around` or the pointer. Beside the
    /// globe nothing moves.
    fn double_click(
        &mut self,
        mut camera: Camera,
        rect: egui::Rect,
        pos: egui::Pos2,
        tracks: Tracks<'_>,
        around: Option<egui::Pos2>,
    ) -> Camera {
        let projection = Projection::new(camera, rect);
        let mark = self.first_click.take();
        let mark = mark.unwrap_or_else(|| large_near(&projection, tracks, pos));
        if let Some((origin, ground)) = mark {
            let followed = receiver_place(tracks).map(|(origin, _)| origin);
            self.moves.follow &= followed == Some(origin);
            camera = self.jump(camera, moves::focus(camera, ground));
        } else if projection.ground_at(pos).is_some() {
            camera.zoom(1.0 / BUTTON_FACTOR, around.unwrap_or(pos), rect);
            self.placed = true;
        }
        camera
    }

    /// The mark of a track within [`CLICK_REACH_POINTS`] of `pos`, as drawn last: the
    /// name of its track and its point. Of two marks as near, that of the track that is
    /// first in the list, which lies on top.
    fn mark_at<'a>(
        &self,
        projection: &Projection,
        tracks: Tracks<'a>,
        pos: egui::Pos2,
    ) -> Option<(&'a str, &'a TrackPoint)> {
        let mut best: Option<(f32, &'a str, &'a TrackPoint)> = None;
        let mut take = |at: egui::Pos2, name, point| {
            let away = at.distance(pos);
            if away <= CLICK_REACH_POINTS && best.is_none_or(|(best, ..)| away < best) {
                best = Some((away, name, point));
            }
        };
        for (index, one) in tracks.shown.iter().enumerate() {
            let large = large_point(one, tracks.mark(index));
            if let Some(point) = large
                && let Some(at) = seen_inside(projection, point.ground())
            {
                take(at, one.name, point);
            }
            let kept = self.drawn.get(&one.track.origin()).and_then(Option::as_ref);
            let Some(thinned) = kept.and_then(|kept| kept.drawn(one.track.id())) else {
                continue;
            };
            for (&at, &number) in thinned.marks.iter().zip(&thinned.points) {
                let point = number
                    .checked_sub(one.track.dropped())
                    .and_then(|index| one.track.epochs().get(usize::try_from(index).ok()?));
                if let Some(point) = point {
                    take(at, one.name, point);
                }
            }
        }
        best.map(|(_, name, point)| (name, point))
    }

    /// Tells the track, the time and the type of the mark under the pointer.
    fn mark_hover(
        &self,
        ui: &egui::Ui,
        response: &egui::Response,
        projection: &Projection,
        tracks: Tracks<'_>,
    ) {
        let Some(pos) = response.hover_pos() else {
            return;
        };
        let Some((name, point)) = self.mark_at(projection, tracks, pos) else {
            return;
        };
        if point.time().is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let time = point.time().map(time_bar::full_text);
        response.clone().on_hover_ui_at_pointer(|ui| {
            ui.label(name);
            if let Some(time) = time {
                ui.label(time);
            }
            ui.label(kind_name(point.kind()));
        });
    }

    /// Turns the globe while the pointer drags it: the ground point of the press stays
    /// under the pointer. A press beside the globe, or a very wide view, turns by angle.
    fn drag(&mut self, ui: &egui::Ui, response: &egui::Response, camera: &mut Camera) {
        let rect = response.rect;
        if response.drag_started_by(egui::PointerButton::Primary) {
            self.moves.follow = false;
            let press = ui.input(|i| i.pointer.press_origin());
            self.grab = press
                .filter(|_| camera.width_m <= FREE_TURN_WIDTH_M)
                .and_then(|pos| Projection::new(*camera, rect).ground_at(pos))
                .map(|place| geodetic_to_ecef(&place).into_array());
        }
        if response.dragged_by(egui::PointerButton::Primary) {
            match (self.grab, response.interact_pointer_pos()) {
                (Some(grab), Some(pos)) => camera.keep_under(grab, pos, rect),
                _ => camera.turn_by(response.drag_delta(), rect),
            }
        }
        if response.drag_stopped() {
            self.grab = None;
        }
    }
}

/// The large mark within [`MARK_REACH_POINTS`] of `pos`: of two as near, that of the
/// track that is first in the list, which lies on top.
fn large_near(projection: &Projection, tracks: Tracks<'_>, pos: egui::Pos2) -> Option<LargeHit> {
    tracks
        .shown
        .iter()
        .enumerate()
        .filter_map(|(index, one)| {
            let ground = large_point(one, tracks.mark(index))?.ground();
            let at = seen_inside(projection, ground)?;
            let away = at.distance(pos);
            (away <= MARK_REACH_POINTS).then_some((away, one.track.origin(), ground))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, origin, ground)| (origin, ground))
}

/// The satellites as they are drawn in one frame.
struct Layer {
    objects: Vec<Object>,
    receiver: Option<[f64; 3]>,
    lines: bool,
    paths: bool,
    colours: Colours,
}

/// The layer of the satellites, when it draws: its box is on, the eye is far enough and
/// at least one satellite has a place.
fn layer_of(
    sky: &mut Sky<'_>,
    mut objects: Vec<Object>,
    projection: &Projection,
    dark: bool,
) -> Option<Layer> {
    if !orbits::in_range(projection) {
        return None;
    }
    let colours = Colours {
        ink: Ink::new(dark, false).colour,
        bright: chosen_colour(dark),
        sky: Palette::of(dark).space,
        stale: sky.is_stale(),
    };
    satellites::mark_chosen(&mut objects, sky.view.chosen);
    if sky.view.paths {
        sky.add_paths(&mut objects);
    }
    (!objects.is_empty()).then_some(Layer {
        objects,
        receiver: sky.receiver,
        lines: sky.view.lines,
        paths: sky.view.paths,
        colours,
    })
}

impl Layer {
    /// The paths, and the signal lines over them.
    fn draw_lines(&self, painter: &egui::Painter, projection: &Projection) {
        painter.add(orbits::paths(projection, &self.objects, self.colours));
        if let Some(receiver) = self.receiver.filter(|_| self.lines) {
            let lines = orbits::signal_lines(projection, receiver, &self.objects, self.colours);
            painter.add(lines);
        }
    }

    /// The shapes over the tracks: a dot for each file, a KML file among them, and each
    /// other receiver, the mark of the selected receiver, the marks of the satellites
    /// and their ids. No id covers a box of `taken`, which gets the boxes of these
    /// shapes.
    fn shapes(
        &self,
        painter: &egui::Painter,
        projection: &Projection,
        tracks: Tracks<'_>,
        taken: &mut Vec<egui::Rect>,
        ink: Ink,
    ) -> Vec<egui::Shape> {
        let mut shapes = Vec::new();
        // The mark of the selected receiver is drawn below. A track of a KML file is
        // part of the dot of its file.
        let tracks_of_others = tracks
            .shown
            .iter()
            .filter(|one| !one.selected && !matches!(one.track.origin(), TrackOrigin::Part { .. }));
        let others = tracks_of_others.filter_map(|one| ball_around(std::iter::once(one)));
        let kml = tracks.kml.iter();
        let kml = kml.filter_map(|one| ball_of(kml_points(std::slice::from_ref(one))));
        for ball in others.chain(kml) {
            let middle = geodetic_to_ecef(&on_ground(ball.middle)).into_array();
            if let Some(at) = seen_inside(projection, middle) {
                shapes.push(egui::Shape::circle_filled(at, DOT_RADIUS, self.colours.ink));
            }
        }
        let receiver = self.receiver.and_then(|ecef| {
            let ground = geodetic_to_ecef(&on_ground(ecef)).into_array();
            seen_inside(projection, ground)
        });
        if let Some(at) = receiver {
            shapes.extend(orbits::receiver_mark(at, self.colours));
            let side = egui::Vec2::splat(2.0 * RECEIVER_HALF);
            taken.push(egui::Rect::from_center_size(at, side));
        }
        let (marks, boxes) = orbits::marks(projection, &self.objects, self.colours);
        shapes.extend(marks);
        taken.extend(boxes);
        if let Some(plate) = ink.plate {
            shapes.extend(orbits::ids(
                painter,
                projection,
                &self.objects,
                taken,
                ink.colour,
                plate,
            ));
        }
        shapes
    }
}

/// A click on the map at `pos` while the satellites are drawn: on a satellite it
/// chooses it or ends that, beside all of them it ends the choice. The second click of a
/// double one (`again`) keeps it chosen. Returns whether a satellite was hit.
fn choose_at(
    projection: &Projection,
    objects: &[Object],
    choice: &mut Choice,
    pos: egui::Pos2,
    again: bool,
) -> bool {
    if !orbits::in_range(projection) || objects.is_empty() {
        return false;
    }
    let Some(one) = orbits::hit(projection, objects, pos) else {
        choice.clear();
        return false;
    };
    if again {
        choice.set(one.entry.key);
    } else {
        choice.toggle(one.entry.key);
    }
    true
}

/// A track as the lines every N seconds take it.
fn links_layer(track: &Track) -> links::Layer<'_> {
    links::Layer {
        id: track.id(),
        points: track.epochs(),
    }
}

/// Zooms by the wheel or a pinch, when the pointer is over the view: around the pointer,
/// or around the place `around` when there is one.
fn wheel(
    ui: &egui::Ui,
    response: &egui::Response,
    camera: &mut Camera,
    around: Option<egui::Pos2>,
) {
    let Some(pos) = response.hover_pos() else {
        return;
    };
    let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
    let factor = 2f64.powf(-f64::from(scroll) / WHEEL_DOUBLING_POINTS) / f64::from(pinch);
    if factor != 1.0 {
        camera.zoom(factor, around.unwrap_or(pos), response.rect);
    }
}

/// The line pieces of a track, joined where one starts at the end of the one before:
/// first all edges, then all lines over them.
fn track_lines(
    painter: &egui::Painter,
    thinned: &Thinned,
    over: egui::Stroke,
    edge: egui::Color32,
) {
    let mut runs: Vec<Vec<egui::Pos2>> = Vec::new();
    for &[a, b] in &thinned.lines {
        match runs.last_mut() {
            Some(run) if run.last() == Some(&a) => run.push(b),
            _ => runs.push(vec![a, b]),
        }
    }
    let under = egui::Stroke::new(over.width + 2.0 * TRACK_EDGE, edge);
    for run in &runs {
        painter.add(egui::Shape::line(run.clone(), under));
    }
    for run in runs {
        painter.add(egui::Shape::line(run, over));
    }
}

/// How the marks of the tracks are painted in one frame.
#[derive(Clone, Copy)]
struct MarkInk {
    colouring: Colouring,
    /// The map looks dark.
    dark: bool,
    edge: egui::Color32,
}

/// The marks of a track: each in its shape with an edge, or when there are many, the
/// squares of their cells in one mesh. With the colours of the types, the marks of one
/// type are drawn together, the worse types over the better ones, so that no bad mark
/// lies under its neighbours.
fn track_marks(
    painter: &egui::Painter,
    thinned: &Thinned,
    shown: &Shown<'_>,
    ink: MarkInk,
    shapes_max: usize,
) {
    // All marks at once, or those of each type in turn.
    let groups: Vec<Option<SolutionKind>> = match ink.colouring {
        Colouring::Track => vec![None],
        Colouring::Kind => SolutionKind::ALL.into_iter().map(Some).collect(),
    };
    for group in groups {
        let color = group.map_or(shown.color, |kind| {
            ink.colouring.mark(shown.color, kind, ink.dark)
        });
        let marks = thinned.marks.iter().zip(&thinned.kinds);
        let marks = marks.filter(|&(_, &kind)| group.is_none_or(|one| one == kind));
        if thinned.marks.len() <= shapes_max {
            for (&pos, _) in marks {
                edged_mark(painter, pos, TRACK_MARK_RADIUS, shown, color, ink.edge);
            }
            continue;
        }
        let mut mesh = egui::Mesh::default();
        let side = egui::Vec2::splat(thinned.cell_pt);
        for (&pos, _) in marks {
            mesh.add_colored_rect(egui::Rect::from_center_size(pos, side), color);
        }
        if !mesh.is_empty() {
            painter.add(egui::Shape::mesh(mesh));
        }
    }
}

/// A mark of a track with its edge under it.
fn edged_mark(
    painter: &egui::Painter,
    pos: egui::Pos2,
    radius: f32,
    shown: &Shown<'_>,
    color: egui::Color32,
    edge: egui::Color32,
) {
    let under = radius + TRACK_EDGE * shown.mark.rim_factor();
    paint_mark(painter, pos, under, shown.mark, edge);
    paint_mark(painter, pos, radius, shown.mark, color);
}

/// The large mark of a track, at the point of [`large_point`]; the newest point is grey
/// when its position is not live. Returns its place on the screen, when it is drawn.
fn large_mark(
    painter: &egui::Painter,
    projection: &Projection,
    shown: &Shown<'_>,
    mark: Option<Option<Held>>,
    ink: MarkInk,
) -> Option<egui::Pos2> {
    let point = large_point(shown, mark)?;
    let pos = seen_inside(projection, point.ground())?;
    let color = large_colour(shown, mark, point, ink.colouring, ink.dark);
    edged_mark(painter, pos, NEWEST_MARK_RADIUS, shown, color, ink.edge);
    Some(pos)
}

/// The colour of the large mark of `shown` at `point`: the newest point is grey when its
/// position is not live.
fn large_colour(
    shown: &Shown<'_>,
    mark: Option<Option<Held>>,
    point: &TrackPoint,
    colouring: Colouring,
    dark: bool,
) -> egui::Color32 {
    let grey = mark.is_none() && shown.state.is_some_and(|state| !state.is_current());
    if grey {
        STALE_COLOR
    } else {
        colouring.mark(shown.color, point.kind(), dark)
    }
}

/// The edge around marks and lines on a map that looks `dark`.
fn edge_colour(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(11, 13, 16)
    } else {
        egui::Color32::WHITE
    }
}

/// The estimate of each large mark of the shown tracks, the last one of the list first.
fn estimates_of(tracks: Tracks<'_>, colouring: Colouring, dark: bool) -> Vec<draw::Around> {
    let shown = tracks.shown.iter().enumerate().rev();
    shown
        .filter_map(|(index, shown)| {
            let mark = tracks.mark(index);
            let point = large_point(shown, mark)?;
            Some(draw::Around {
                middle: point.ground(),
                estimate: point.estimate(),
                color: large_colour(shown, mark, point, colouring, dark),
            })
        })
        .collect()
}

/// Where `place` is seen in the view; `None` on the far side and outside of it.
fn seen_inside(projection: &Projection, place: [f64; 3]) -> Option<egui::Pos2> {
    let rect = projection.rect();
    seen_at(projection, place).filter(|&pos| rect.contains(pos))
}

/// The ground points around the shown tracks: the corners of their blocks.
fn track_points<'a>(
    shown: impl IntoIterator<Item = &'a Shown<'a>>,
) -> impl Iterator<Item = [f64; 3]> {
    let blocks = shown.into_iter().flat_map(|s| s.track.blocks());
    blocks.flat_map(|block| block.corners())
}

/// The corners around the shapes and the tracks of the KML files.
fn kml_points<'a>(files: &'a [KmlShown<'a>]) -> impl Iterator<Item = [f64; 3]> + 'a {
    let parts = files.iter().flat_map(|file| &file.parts);
    let shapes = parts.filter_map(|shapes| Shapes::corners(shapes));
    let tracks = files.iter().flat_map(|file| &file.tracks);
    let blocks = tracks.flat_map(|track| track.blocks().map(|block| block.corners()));
    shapes.chain(blocks).flatten()
}

/// The ball around the box of `points`; `None` without a point.
fn ball_of(mut points: impl Iterator<Item = [f64; 3]>) -> Option<Ball> {
    let first = points.next()?;
    let (low, high) = points.fold((first, first), |(low, high), p| {
        (
            [0, 1, 2].map(|i| low[i].min(p[i])),
            [0, 1, 2].map(|i| high[i].max(p[i])),
        )
    });
    Some(Ball::around([low, high].into_iter()))
}

/// The ball around the shown tracks.
fn ball_around<'a>(shown: impl Iterator<Item = &'a Shown<'a>>) -> Option<Ball> {
    ball_of(track_points(shown))
}

/// The camera that shows the tracks of `shown`, as [`camera_at`] does.
fn camera_on(camera: Camera, shown: &[Shown<'_>], size: egui::Vec2) -> Option<Camera> {
    camera_at(camera, ball_around(shown.iter()), size)
}

/// The camera that shows the things in `ball` in a view of `size` points, or `None`
/// without a thing. Things on both sides of the Earth give the whole Earth over the place
/// of `camera`.
fn camera_at(camera: Camera, ball: Option<Ball>, size: egui::Vec2) -> Option<Camera> {
    let ball = ball?;
    let whole = Camera::whole_earth(camera.lat, camera.lon, size);
    if ball.radius_m > GO_TO_WHOLE_EARTH_RADIUS {
        return Some(whole);
    }
    let place = on_ground(ball.middle);
    let across = f64::from(size.x) / f64::from(size.x.min(size.y));
    let width = 2.0 * ball.radius_m / GO_TO_FILL * across;
    Some(Camera {
        lat: place.latitude_rad(),
        lon: place.longitude_rad(),
        width_m: width.max(GO_TO_MIN_M).min(whole.width_m),
    })
}

/// The middle of the ball around the tracks of a thing, when it is small on the screen:
/// `Some(None)` when that middle is not in view. `None` for a thing that is not small,
/// or without a track.
fn small<'a>(
    projection: &Projection,
    thing: impl Iterator<Item = &'a Shown<'a>>,
) -> Option<Option<egui::Pos2>> {
    small_ball(projection, ball_around(thing))
}

/// [`small`] for the things in `ball`.
fn small_ball(projection: &Projection, ball: Option<Ball>) -> Option<Option<egui::Pos2>> {
    let ball = ball?;
    if 2.0 * ball.radius_m / projection.metres_per_point() >= RING_BELOW_POINTS {
        return None;
    }
    let middle = geodetic_to_ecef(&on_ground(ball.middle)).into_array();
    Some(seen_inside(projection, middle))
}

/// The large mark of `one` as it is drawn: `newest` holds the place for each track of
/// `shown`. A mark of a moment has no word of a state.
fn newest_of<'a>(
    tracks: Tracks<'_>,
    newest: &[Option<egui::Pos2>],
    one: Option<&Shown<'a>>,
) -> Option<Newest<'a>> {
    let one = one?;
    let shown = tracks.shown;
    let index = shown.iter().position(|s| s.track.id() == one.track.id())?;
    Some(Newest {
        at: newest[index]?,
        name: one.name,
        age_s: tracks.held_age(index),
        state: one
            .state
            .filter(|_| tracks.moment.is_none())
            .unwrap_or(PositionState::Live),
    })
}

/// The name at the newest point `second` of the track without the weight by signal
/// strength. It has none where the name of a point of `others` covers it, by the rule
/// for two points of [`labels::receiver_names`].
fn second_name(
    head: &str,
    others: [Option<Newest<'_>>; 2],
    second: Option<Newest<'_>>,
) -> Vec<(egui::Pos2, String)> {
    let shares = |one| labels::receiver_names(head, Some(one), second).len() == 1;
    if second.is_none() || others.into_iter().flatten().any(shares) {
        return Vec::new();
    }
    labels::receiver_names(head, None, second)
}

/// Draws the names of the things on the map: each receiver, with all its shown tracks,
/// and each file, a KML file among them. A thing that is small on the screen gets a
/// ring, one for all that are near, with their names beside it; a KML file that is one
/// place gets none, its dot carries a name. A receiver that is not small has names at its
/// newest points (`newest`, one for each track of `shown`). No name covers a mark, a
/// ring, another name or a box of `taken`; one that finds no place is left out. Returns
/// all boxes that are then taken.
fn names(
    painter: &egui::Painter,
    projection: &Projection,
    tracks: Tracks<'_>,
    newest: &[Option<egui::Pos2>],
    marked: Vec<(egui::Pos2, String)>,
    mut taken: Vec<egui::Rect>,
    ink: Ink,
) -> Vec<egui::Rect> {
    let shown = tracks.shown;
    let square = |at, half: f32| egui::Rect::from_center_size(at, egui::Vec2::splat(2.0 * half));
    let marks = newest.iter().flatten();
    taken.extend(marks.map(|&at| square(at, MARK_HALF)));

    let of_file = |one: &&Shown<'_>| matches!(one.track.origin(), TrackOrigin::File(_));
    let mut rings: Vec<(egui::Pos2, String)> = Vec::new();
    // The names at points, each with its point.
    let mut texts: Vec<(egui::Pos2, String)> = Vec::new();
    // Smaller than a ring with its cross, so that the name can stand beside it.
    for (at, label) in marked {
        taken.push(square(at, NAME_KEEP - labels::GAP));
        texts.push((at, label));
    }
    // The selected receiver first, the others in the order of their tracks, each with
    // its own ring or names.
    let mut ids: Vec<_> = shown
        .iter()
        .filter_map(|one| one.track.origin().receiver())
        .collect();
    ids.dedup();
    let selected = shown.iter().find(|one| one.selected);
    let selected = selected.and_then(|one| one.track.origin().receiver());
    ids.sort_by_key(|&id| Some(id) != selected);
    for id in ids {
        let receiver = || {
            shown
                .iter()
                .filter(|one| one.track.origin().receiver() == Some(id))
        };
        let raw = receiver().find(|one| matches!(one.track.origin(), TrackOrigin::Raw(_)));
        let processed =
            receiver().find(|one| matches!(one.track.origin(), TrackOrigin::Processed(_)));
        let unweighted =
            receiver().find(|one| matches!(one.track.origin(), TrackOrigin::Unweighted(_)));
        let Some(head) = raw.or(processed).or(unweighted) else {
            continue;
        };
        match small(projection, receiver()) {
            Some(middle) => {
                // A recording has no state.
                let name = head
                    .state
                    .map_or_else(|| head.head.to_owned(), |state| state.after_name(head.head));
                rings.extend(middle.map(|at| (at, name)));
            }
            None => {
                let [raw, processed, second] =
                    [raw, processed, unweighted].map(|one| newest_of(tracks, newest, one));
                texts.extend(labels::receiver_names(head.head, raw, processed));
                texts.extend(second_name(head.head, [raw, processed], second));
            }
        }
    }
    for file in shown.iter().filter(of_file) {
        let middle = small(projection, std::iter::once(file)).flatten();
        rings.extend(middle.map(|at| (at, file.name.to_owned())));
    }
    // With a moment, the mark of a track of a file has its name too.
    if tracks.moment.is_some() {
        let files = shown.iter().zip(newest).enumerate();
        let files = files.filter(|(_, (one, _))| one.track.origin().receiver().is_none());
        let large =
            files.filter(|(_, (one, _))| small(projection, std::iter::once(*one)).is_none());
        texts.extend(large.filter_map(|(index, (one, &at))| {
            let name = with_age(one.name.to_owned(), tracks.held_age(index));
            Some((at?, name))
        }));
    }
    let ringed = tracks.kml.iter().filter(|one| !one.is_one_dot());
    for file in ringed {
        let ball = ball_of(kml_points(std::slice::from_ref(file)));
        let middle = small_ball(projection, ball).flatten();
        rings.extend(middle.map(|at| (at, file.name.to_owned())));
    }

    let middles: Vec<egui::Pos2> = rings.iter().map(|(at, _)| *at).collect();
    let stroke = egui::Stroke::new(LINE_WIDTH, ink.colour);
    for group in labels::groups(&middles) {
        let at = middles[group[0]];
        painter.circle_stroke(at, RING_RADIUS, stroke);
        taken.push(square(at, RING_RADIUS + LINE_WIDTH));
        let names: Vec<&str> = group.iter().map(|&i| rings[i].1.as_str()).collect();
        texts.push((at, labels::ring_text(&names)));
    }

    let galleys: Vec<_> = texts
        .iter()
        .map(|(_, text)| layout(painter, text, ink))
        .collect();
    let wishes: Vec<Wish> = texts
        .iter()
        .zip(&galleys)
        .map(|(&(at, _), galley)| Wish {
            at,
            keep: NAME_KEEP,
            size: galley.size() + egui::Vec2::splat(2.0 * PLATE_MARGIN),
        })
        .collect();
    let places = labels::place(projection.rect(), &taken, &wishes);
    for ((wish, galley), placed) in wishes.iter().zip(galleys).zip(places) {
        let Some(placed) = placed else {
            continue;
        };
        if placed.moved {
            let end = if placed.rect.center().x > wish.at.x {
                placed.rect.left_center()
            } else {
                placed.rect.right_center()
            };
            painter.line_segment([wish.at, end], stroke);
        }
        let at = placed.rect.shrink(PLATE_MARGIN);
        plate(painter, at, ink);
        painter.galley(at.min, galley, ink.colour);
        taken.push(placed.rect);
    }
    taken
}

/// Draws the names of places beside their dots: right of a dot, else left of it, else
/// not at all. The names are never moved and cover no box of `taken`, no dot that has a
/// name and no other name; the first of `places` comes first. Returns all boxes that are
/// then taken.
fn place_names(
    painter: &egui::Painter,
    projection: &Projection,
    places: &[Name],
    mut taken: Vec<egui::Rect>,
    ink: Ink,
) -> Vec<egui::Rect> {
    let dot = egui::Vec2::splat(PLACE_DOT_BOX);
    taken.extend(
        places
            .iter()
            .map(|one| egui::Rect::from_center_size(one.at, dot)),
    );
    let galleys: Vec<_> = places
        .iter()
        .map(|one| layout(painter, &one.text, ink))
        .collect();
    let wishes: Vec<Wish> = places
        .iter()
        .zip(&galleys)
        .map(|(one, galley)| Wish {
            at: one.at,
            keep: PLACE_NAME_KEEP,
            size: galley.size() + egui::Vec2::splat(2.0 * PLATE_MARGIN),
        })
        .collect();
    let placed = labels::level(projection.rect(), &taken, &wishes);
    for (galley, placed) in galleys.into_iter().zip(placed) {
        let Some(placed) = placed else {
            continue;
        };
        let at = placed.rect.shrink(PLATE_MARGIN);
        plate(painter, at, ink);
        painter.galley(at.min, galley, ink.colour);
        taken.push(placed.rect);
    }
    taken
}

/// How much of the world map shows at this width of the view, from 0 to 1.
fn world_alpha(width_m: f64) -> f32 {
    let part = (width_m - WORLD_GONE_WIDTH_M) / (WORLD_FULL_WIDTH_M - WORLD_GONE_WIDTH_M);
    part.clamp(0.0, 1.0) as f32
}

/// The layers of the globe, from the space behind it to the metre grid. Pictures that
/// cover the view in full colour take the place of the land, lakes, rivers and coasts
/// under them.
fn globe_shapes(
    projection: &Projection,
    palette: Palette,
    anchor: [f64; 2],
    pictures: &ground::Shown,
) -> Globe {
    let alpha = world_alpha(projection.width_m());
    let cover = pictures.cover();
    let mut shapes = Vec::new();
    space(&mut shapes, projection, palette, alpha);
    if alpha > 0.0
        && let Ok(world) = world::built_in()
    {
        let fade = |colour: egui::Color32| colour.gamma_multiply(alpha);
        let edge = edge_on_screen(projection);
        glow(&mut shapes, edge.as_deref(), fade(palette.glow));
        sea(
            &mut shapes,
            projection,
            edge.as_deref(),
            fade(palette.sea_middle),
            fade(palette.sea_edge),
        );
        if cover.is_none_or(|(strength, _)| strength < 1.0) {
            area(&mut shapes, projection, &world.land, fade(palette.land));
            area(&mut shapes, projection, &world.lakes, fade(palette.lake));
            rivers(&mut shapes, projection, world, fade(palette.river));
            coasts(&mut shapes, projection, world, fade(palette.coast));
        }
    }
    let drawn = picture_shapes(&mut shapes, projection, pictures);
    net(&mut shapes, projection, palette.net);
    // The grid comes in as the base that covers the view fades out, and only where the
    // built-in map goes.
    let grid = (1.0 - alpha) * cover.map_or(1.0, |(strength, _)| 1.0 - strength);
    if grid > 0.0 {
        let colour = palette.grid.gamma_multiply(grid);
        metre_grid(&mut shapes, projection, anchor, colour);
    }
    Globe { shapes, drawn }
}

/// The pictures of the tiles, each layer over the one before and with its own colour.
/// Returns the services whose pictures are among the shapes.
fn picture_shapes(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    pictures: &ground::Shown,
) -> Vec<&'static Source> {
    let mut drawn = Vec::new();
    for sheet in &pictures.layers {
        // The cast keeps a part of 1 within a byte.
        let alpha = (sheet.strength * 255.0).round() as u8;
        if alpha == 0 {
            continue;
        }
        let before = shapes.len();
        for &(tile, picture, texture) in &sheet.found {
            let mesh = tiles::mesh(projection, tile, picture, texture, alpha);
            if !mesh.indices.is_empty() {
                shapes.push(egui::Shape::mesh(mesh));
            }
        }
        if shapes.len() > before {
            drawn.push(sheet.source);
        }
    }
    drawn
}

/// The space behind the globe, and near the ground the colour of the ground.
fn space(shapes: &mut Vec<egui::Shape>, projection: &Projection, palette: Palette, alpha: f32) {
    let rect = projection.rect();
    shapes.push(egui::Shape::rect_filled(rect, 0.0, palette.space));
    if alpha < 1.0 {
        let ground = palette.ground_near.gamma_multiply(1.0 - alpha);
        shapes.push(egui::Shape::rect_filled(rect, 0.0, ground));
    }
}

/// The edge of the globe on the screen, or `None` when the globe fills the view.
fn edge_on_screen(projection: &Projection) -> Option<Vec<egui::Pos2>> {
    let rect = projection.rect();
    let corners = [
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ];
    if corners.iter().all(|&c| projection.ground_at(c).is_some()) {
        return None;
    }
    let edge = projection.edge_of_globe(EDGE_POINTS);
    Some(
        edge.into_iter()
            .filter_map(|p| projection.to_screen(p))
            .collect(),
    )
}

/// Adds the band between two rings of the same count of points.
fn band(
    mesh: &mut egui::Mesh,
    inner: &[egui::Pos2],
    outer: &[egui::Pos2],
    colours: [egui::Color32; 2],
) {
    let first = mesh.vertices.len() as u32;
    let count = inner.len() as u32;
    for (&a, &b) in inner.iter().zip(outer) {
        mesh.colored_vertex(a, colours[0]);
        mesh.colored_vertex(b, colours[1]);
    }
    for i in 0..count {
        let (a, b) = (first + 2 * i, first + 2 * ((i + 1) % count));
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(b, a + 1, b + 1);
    }
}

/// The middle of a ring and the ring scaled around it.
fn scaled(ring: &[egui::Pos2], factor: f32) -> (egui::Pos2, Vec<egui::Pos2>) {
    let sum = ring
        .iter()
        .fold(egui::Vec2::ZERO, |sum, p| sum + p.to_vec2());
    let middle = (sum / ring.len().max(1) as f32).to_pos2();
    let ring = ring
        .iter()
        .map(|&p| middle + (p - middle) * factor)
        .collect();
    (middle, ring)
}

fn glow(shapes: &mut Vec<egui::Shape>, edge: Option<&[egui::Pos2]>, colour: egui::Color32) {
    let Some(edge) = edge else {
        return;
    };
    let (_, outer) = scaled(edge, GLOW_RADIUS);
    let mut mesh = egui::Mesh::default();
    band(
        &mut mesh,
        edge,
        &outer,
        [colour, egui::Color32::TRANSPARENT],
    );
    shapes.push(egui::Shape::mesh(mesh));
}

/// The sea: the disc of the globe, light in the middle and dark at its edge.
fn sea(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    edge: Option<&[egui::Pos2]>,
    middle_colour: egui::Color32,
    edge_colour: egui::Color32,
) {
    let Some(edge) = edge else {
        shapes.push(egui::Shape::rect_filled(
            projection.rect(),
            0.0,
            middle_colour,
        ));
        return;
    };
    let (middle, inner) = scaled(edge, SEA_MIDDLE_RADIUS);
    let mut mesh = egui::Mesh::default();
    band(&mut mesh, &inner, edge, [middle_colour, edge_colour]);
    let centre = mesh.vertices.len() as u32;
    mesh.colored_vertex(middle, middle_colour);
    let count = inner.len() as u32;
    for i in 0..count {
        // The inner ring is every second vertex of the band.
        mesh.add_triangle(centre, 2 * i, 2 * ((i + 1) % count));
    }
    shapes.push(egui::Shape::mesh(mesh));
}

/// The triangles of the land or of the lakes as one mesh. A triangle with corners on
/// both sides of the horizon is cut there.
fn area(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    blocks: &[Block],
    colour: egui::Color32,
) {
    let mut mesh = egui::Mesh::default();
    for block in blocks {
        if !projection.shows(block.ball.middle, block.ball.radius_m) {
            continue;
        }
        let horizon: Vec<f64> = block
            .places
            .iter()
            .map(|&p| projection.horizon(p))
            .collect();
        let mut vertex: Vec<Option<u32>> = vec![None; block.places.len()];
        let add = |mesh: &mut egui::Mesh, p: [f64; 3]| {
            projection.to_screen(p).map(|pos| {
                mesh.colored_vertex(pos, colour);
                mesh.vertices.len() as u32 - 1
            })
        };
        for triangle in &block.triangles {
            let corners = triangle.map(|i| i as usize);
            let (ring, len) = tiles::cut(
                corners.map(|i| block.places[i]),
                corners.map(|i| horizon[i]),
            );
            let mut made = [0; 4];
            let mut count = 0;
            for corner in &ring[..len] {
                // A corner of the triangle makes one vertex for all its triangles.
                let kept = corner.from == corner.to;
                let index = if kept {
                    let at = corners[corner.from];
                    vertex[at] = vertex[at].or_else(|| add(&mut mesh, corner.place));
                    vertex[at]
                } else {
                    add(&mut mesh, corner.place)
                };
                if let Some(index) = index {
                    made[count] = index;
                    count += 1;
                }
            }
            for k in 2..count {
                mesh.add_triangle(made[0], made[k - 1], made[k]);
            }
        }
    }
    shapes.push(egui::Shape::mesh(mesh));
}

/// The line through `places` on the ellipsoid: cut at the horizon, without points that
/// lie too near to each other.
fn line(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    places: impl Iterator<Item = [f64; 3]>,
    stroke: egui::Stroke,
) {
    let mut run: Vec<egui::Pos2> = Vec::new();
    // The last point that was left out, to end a run with it.
    let mut skipped = None;
    let mut before: Option<([f64; 3], f64)> = None;
    let mut end = |run: &mut Vec<egui::Pos2>, last: Option<egui::Pos2>| {
        run.extend(last);
        if run.len() > 1 {
            shapes.push(egui::Shape::line(std::mem::take(run), stroke));
        }
        run.clear();
    };
    for p in places {
        let h = projection.horizon(p);
        if let Some((q, g)) = before
            && (g > 0.0) != (h > 0.0)
        {
            let t = g / (g - h);
            let cut = std::array::from_fn(|i| q[i] + (p[i] - q[i]) * t);
            let cut = projection.to_screen(cut);
            if g > 0.0 {
                skipped = None;
                end(&mut run, cut);
            } else {
                run.extend(cut);
            }
        }
        before = Some((p, h));
        if h <= 0.0 {
            continue;
        }
        let Some(pos) = projection.to_screen(p) else {
            continue;
        };
        if run
            .last()
            .is_some_and(|last| last.distance(pos) < LINE_STEP_POINTS)
        {
            skipped = Some(pos);
        } else {
            run.push(pos);
            skipped = None;
        }
    }
    end(&mut run, skipped);
}

fn rivers(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    world: &World,
    colour: egui::Color32,
) {
    if projection.width_m() >= RIVER_WIDTH_M {
        return;
    }
    let stroke = egui::Stroke::new(LINE_WIDTH, colour);
    for Piece { places, ball } in &world.rivers {
        if projection.shows(ball.middle, ball.radius_m) {
            line(shapes, projection, places.iter().copied(), stroke);
        }
    }
}

fn coasts(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    world: &World,
    colour: egui::Color32,
) {
    let stroke = egui::Stroke::new(LINE_WIDTH, colour);
    for block in world.land.iter().chain(&world.lakes) {
        if !projection.shows(block.ball.middle, block.ball.radius_m) {
            continue;
        }
        for Chain { indices, ball } in &block.coast {
            if projection.shows(ball.middle, ball.radius_m) {
                let places = indices.iter().map(|&i| block.places[i as usize]);
                line(shapes, projection, places, stroke);
            }
        }
    }
}

/// The net of degrees, from [`WORLD_FULL_WIDTH_M`] up.
fn net(shapes: &mut Vec<egui::Shape>, projection: &Projection, colour: egui::Color32) {
    let width = projection.width_m();
    if width < WORLD_FULL_WIDTH_M {
        return;
    }
    // The step of the lines, of their points, and the latitude where meridians end.
    let (step, point, end) = if width >= NET_WIDE_WIDTH_M {
        (10.0, 2.5, 80.0)
    } else {
        (1.0, 0.25, 89.0)
    };
    let stroke = egui::Stroke::new(LINE_WIDTH, colour);
    let ecef = |lat: f64, lon: f64| {
        let place = Geodetic::from_raw([lat.to_radians(), lon.to_radians(), 0.0]);
        geodetic_to_ecef(&place).into_array()
    };
    // One arc from `from` to `to` degrees of a line.
    let mut arc = |place: &dyn Fn(f64) -> [f64; 3], from: f64, to: f64| {
        let middle = place((from + to) / 2.0);
        let radius = [from, to]
            .map(|v| distance(middle, place(v)))
            .into_iter()
            .fold(0.0, f64::max);
        if projection.shows(middle, radius) {
            let count = ((to - from) / point).ceil() as u32;
            let places = (0..=count).map(|i| place((from + f64::from(i) * point).min(to)));
            line(shapes, projection, places, stroke);
        }
    };
    let arcs = |from: f64, to: f64| {
        let count = ((to - from) / NET_ARC_DEG).ceil() as u32;
        (0..count).map(move |i| {
            let start = from + f64::from(i) * NET_ARC_DEG;
            (start, (start + NET_ARC_DEG).min(to))
        })
    };
    let lines = (360.0 / step) as u32;
    for i in 0..lines {
        let lon = f64::from(i) * step - 180.0;
        for (from, to) in arcs(-end, end) {
            arc(&|lat| ecef(lat, lon), from, to);
        }
    }
    let lines = (end / step) as i32;
    for i in -lines..=lines {
        let lat = f64::from(i) * step;
        for (from, to) in arcs(-180.0, 180.0) {
            arc(&|lon| ecef(lat, lon), from, to);
        }
    }
}

/// The distance between two ECEF places (m).
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = [0, 1, 2].map(|i| a[i] - b[i]);
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// The numbers 1, 2 and 5 times a power of ten, from [`GRID_STEP_MIN_M`] up.
fn round_steps() -> impl Iterator<Item = f64> {
    (-3..=9).flat_map(|power| [1.0, 2.0, 5.0].map(|n| n * 10f64.powi(power)))
}

/// The step of the metre grid: the smallest round number of metres that is at least
/// [`GRID_STEP_POINTS_MIN`] points wide.
fn grid_step(metres_per_point: f64) -> f64 {
    let least = (GRID_STEP_POINTS_MIN * metres_per_point).max(GRID_STEP_MIN_M);
    round_steps().find(|&step| step >= least).unwrap_or(least)
}

/// The length of the scale bar: the longest round number of metres that fits in
/// [`SCALE_BAR_POINTS_MAX`] points.
fn scale_length(metres_per_point: f64) -> f64 {
    let most = SCALE_BAR_POINTS_MAX * metres_per_point;
    let fitting = round_steps().take_while(|&length| length <= most);
    fitting.last().unwrap_or(GRID_STEP_MIN_M)
}

/// The anchor of the metre grid for a target at `lat`, `lon` (rad): `old` while the
/// target is near it, else the target rounded.
fn anchor_for(old: Option<[f64; 2]>, lat: f64, lon: f64) -> [f64; 2] {
    let reach = ANCHOR_REACH_DEG.to_radians();
    let near = |[a, b]: [f64; 2]| {
        let across = (lon - b).sin().atan2((lon - b).cos());
        (lat - a).abs() <= reach && across.abs() <= reach
    };
    let step = ANCHOR_STEP_DEG.to_radians();
    old.filter(|&anchor| near(anchor))
        .unwrap_or_else(|| [lat, lon].map(|v| (v / step).round() * step))
}

/// The ECEF place on the ground `east` and `north` metres from `anchor` in its plane.
fn grid_point(anchor: &Geodetic, east: f64, north: f64) -> [f64; 3] {
    let origin = geodetic_to_ecef(anchor).into_array();
    let offset = enu_to_ecef(anchor, &EnuVector::from_raw([east, north, 0.0])).into_array();
    let place = on_ground([0, 1, 2].map(|i| origin[i] + offset[i]));
    geodetic_to_ecef(&place).into_array()
}

/// The grid in metres around the target.
fn metre_grid(
    shapes: &mut Vec<egui::Shape>,
    projection: &Projection,
    anchor: [f64; 2],
    colour: egui::Color32,
) {
    let anchor = Geodetic::from_raw([anchor[0], anchor[1], 0.0]);
    let origin = geodetic_to_ecef(&anchor).into_array();
    let target = projection.target();
    let d = EcefVector::from_raw([0, 1, 2].map(|i| target[i] - origin[i]));
    let middle = ecef_to_enu(&anchor, &d);
    let middle = [middle.east(), middle.north()];
    let mpp = projection.metres_per_point();
    let size = projection.rect().size();
    let half = [f64::from(size.x), f64::from(size.y)].map(|v| v * mpp / 2.0);
    let step = grid_step(mpp);
    let parts = if projection.width_m() > GRID_CURVE_WIDTH_M {
        GRID_PARTS
    } else {
        1
    };
    let stroke = egui::Stroke::new(LINE_WIDTH, colour);
    // First the lines of one east offset, then those of one north offset.
    for axis in [0, 1] {
        let other = 1 - axis;
        let first = ((middle[axis] - half[axis]) / step).ceil() as i64;
        let last = ((middle[axis] + half[axis]) / step).floor() as i64;
        let (start, end) = (
            middle[other] - half[other] - step,
            middle[other] + half[other] + step,
        );
        for k in first..=last {
            let places = (0..=parts).map(|i| {
                let mut offset = [k as f64 * step; 2];
                offset[other] = start + (end - start) * f64::from(i) / f64::from(parts);
                grid_point(&anchor, offset[0], offset[1])
            });
            line(shapes, projection, places, stroke);
        }
    }
}

/// The highest scale rank of the city names at this width of the view, or `None` when no
/// name is drawn.
fn city_rank(width_m: f64) -> Option<u8> {
    match width_m {
        w if w >= CITY_WIDTH_M => None,
        w if w > CITY_RANK_0_WIDTH_M => Some(0),
        w if w > CITY_RANK_1_WIDTH_M => Some(1),
        _ => Some(2),
    }
}

/// The city names: the lowest rank first, then in the order of the file. A name is drawn
/// whole or not at all: the box of its dot and name lies inside the view, the right
/// middle of the box lies on the globe, and the box touches no box drawn before. The
/// boxes of `used` count as drawn before.
fn cities(
    painter: &egui::Painter,
    projection: &Projection,
    used: &[egui::Rect],
    colour: egui::Color32,
) {
    let alpha = world_alpha(projection.width_m());
    let (Some(rank_max), Ok(world)) = (city_rank(projection.width_m()), world::built_in()) else {
        return;
    };
    if alpha <= 0.0 {
        return;
    }
    let colour = colour.gamma_multiply(alpha);
    let rect = projection.rect();
    let mut boxes = used.to_vec();
    for rank in 0..=rank_max {
        for city in world.cities.iter().filter(|city| city.rank == rank) {
            if projection.horizon(city.place) <= 0.0 {
                continue;
            }
            let Some(pos) = projection.to_screen(city.place) else {
                continue;
            };
            let font = egui::FontId::proportional(TEXT_SIZE);
            let name = painter.layout_no_wrap(city.name.clone(), font, colour);
            let at = pos + egui::vec2(CITY_TEXT_GAP, -name.size().y / 2.0);
            let dot = egui::Rect::from_center_size(pos, egui::Vec2::splat(2.0 * CITY_DOT_RADIUS));
            let area = egui::Rect::from_min_size(at, name.size()).union(dot);
            if !rect.contains_rect(area)
                || projection.ground_at(area.right_center()).is_none()
                || boxes.iter().any(|other| other.intersects(area))
            {
                continue;
            }
            boxes.push(area);
            painter.circle_filled(pos, CITY_DOT_RADIUS, colour);
            painter.galley(at, name, colour);
        }
    }
}

/// The text of a round distance: that of [`distance_text`] without zeros after the
/// decimal point.
fn round_text(m: f64) -> String {
    let text = distance_text(m);
    match text.split_once(' ') {
        Some((number, unit)) if number.contains('.') => {
            let number = number.trim_end_matches('0').trim_end_matches('.');
            format!("{number} {unit}")
        }
        _ => text,
    }
}

/// The plate behind a text that takes `at`, when the ink has one. Returns the space
/// that text and plate take.
fn plate(painter: &egui::Painter, at: egui::Rect, ink: Ink) -> egui::Rect {
    let Some(fill) = ink.plate else {
        return at;
    };
    let around = at.expand(PLATE_MARGIN);
    painter.rect_filled(around, PLATE_CORNER, fill);
    around
}

fn layout(painter: &egui::Painter, text: impl ToString, ink: Ink) -> Arc<egui::Galley> {
    let font = egui::FontId::proportional(TEXT_SIZE);
    painter.layout_no_wrap(text.to_string(), font, ink.colour)
}

/// Draws `text` with its `anchor` point at `pos`, with its plate. Returns the space that
/// they take.
fn label(
    painter: &egui::Painter,
    pos: egui::Pos2,
    anchor: egui::Align2,
    text: impl ToString,
    ink: Ink,
) -> egui::Rect {
    let galley = layout(painter, text, ink);
    let at = anchor.anchor_size(pos, galley.size());
    let around = plate(painter, at, ink);
    painter.galley(at.min, galley, ink.colour);
    around
}

/// What is said beside the scale bar while the grid is drawn. `cover` is what
/// [`ground::Shown::cover`] gives.
fn grid_note(projection: &Projection, cover: Option<(f32, Closer)>) -> Option<String> {
    let alpha = world_alpha(projection.width_m());
    let why = match cover {
        Some((strength, _)) if strength >= 1.0 => return None,
        Some((_, Closer::Absent)) if alpha < 1.0 => " No closer picture here.",
        _ if alpha >= 1.0 => return None,
        _ if alpha > 0.0 => "",
        _ => " The built-in map has no detail here.",
    };
    let step = round_text(grid_step(projection.metres_per_point()));
    Some(format!("Grid {step}.{why}"))
}

/// The text over the scale bar. From so far that satellites are drawn, the bar is true at
/// the Earth and not at them.
fn scale_text(projection: &Projection, length_m: f64) -> String {
    let length = round_text(length_m);
    if orbits::in_range(projection) {
        format!("{length} at the Earth")
    } else {
        length
    }
}

/// The right ends of the texts of the scale bar: of the length above the bar, and of all.
#[derive(Clone, Copy)]
struct ScaleEnds {
    length: f32,
    all: f32,
    /// The box of the bar with its texts.
    area: egui::Rect,
}

/// The scale bar at the bottom left, true in the middle of the view, with `note` beside
/// it.
fn scale_bar(
    painter: &egui::Painter,
    projection: &Projection,
    note: Option<String>,
    ink: Ink,
) -> ScaleEnds {
    let mpp = projection.metres_per_point();
    let length = scale_length(mpp);
    let rect = projection.rect();
    let start = rect.left_bottom() + egui::vec2(MARGIN, -MARGIN);
    let end = start + egui::vec2((length / mpp) as f32, 0.0);
    let stroke = egui::Stroke::new(LINE_WIDTH, ink.colour);
    painter.line_segment([start, end], stroke);
    for x in [start, end] {
        painter.line_segment([x, x - egui::vec2(0.0, SCALE_MARK)], stroke);
    }
    let above = start - egui::vec2(0.0, SCALE_MARK);
    let length = label(
        painter,
        above,
        egui::Align2::LEFT_BOTTOM,
        scale_text(projection, length),
        ink,
    );
    let mut area = egui::Rect::from_two_pos(above, end).union(length);
    let length = length.right().max(end.x);
    let note = note.map(|note| {
        let beside = end + egui::vec2(MARGIN, 0.0);
        label(painter, beside, egui::Align2::LEFT_BOTTOM, note, ink)
    });
    area = note.map_or(area, |note| area.union(note));
    ScaleEnds {
        length,
        all: note.map_or(length, |note| note.right().max(length)),
        area,
    }
}

/// The lines at the top about the moment and the pictures of the map service, the
/// notice of the satellites and the message of a built-in map that can not be read.
/// Returns their boxes.
fn top_texts(
    painter: &egui::Painter,
    projection: &Projection,
    states: [Option<String>; 3],
    notice: Option<&str>,
    state_ink: Ink,
    ink: Ink,
) -> Vec<egui::Rect> {
    let mut boxes = Vec::new();
    let mut top = projection.rect().center_top() + egui::vec2(0.0, MARGIN);
    for state in states.into_iter().flatten() {
        let around = label(painter, top, egui::Align2::CENTER_TOP, state, state_ink);
        boxes.push(around);
        top.y += LINE_HEIGHT + 2.0 * PLATE_MARGIN + TEXT_GAP;
    }
    if let Some(notice) = notice {
        let around = label(painter, top, egui::Align2::CENTER_TOP, notice, state_ink);
        boxes.push(around);
        top.y += LINE_HEIGHT + 2.0 * PLATE_MARGIN + TEXT_GAP;
    }
    if world::built_in().is_err() {
        let around = label(painter, top, egui::Align2::CENTER_TOP, UNREADABLE_TEXT, ink);
        boxes.push(around);
    }
    boxes
}

/// The source of the built-in map at the bottom right, while it shows. Returns its box.
fn built_in_source(
    painter: &egui::Painter,
    projection: &Projection,
    ink: Ink,
) -> Option<egui::Rect> {
    let shows = world::built_in().is_ok() && world_alpha(projection.width_m()) > 0.0;
    shows.then(|| {
        let corner = projection.rect().right_bottom() - egui::vec2(MARGIN, MARGIN);
        let anchor = egui::Align2::RIGHT_BOTTOM;
        label(painter, corner, anchor, BUILT_IN_SOURCE, ink)
    })
}

/// The link and the texts of the services at the bottom right, on the line of the scale
/// bar, or one line above it when the link does not fit there. The texts are cut where
/// the room ends; a click on them shows them whole. Returns the box of the line.
fn attribution(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    projection: &Projection,
    drawn: &[&'static Source],
    scale: ScaleEnds,
    ink: Ink,
) -> egui::Rect {
    let rect = projection.rect();
    let link = layout(painter, LINK_TEXT, ink);
    let mut corner = rect.right_bottom() - egui::vec2(MARGIN, MARGIN);
    let mut free = corner.x - MARGIN - scale.all;
    if free < link.size().x {
        corner.y -= LINE_HEIGHT + 2.0 * PLATE_MARGIN + TEXT_GAP;
        free = corner.x - MARGIN - scale.length;
    }
    let texts: Vec<&str> = drawn.iter().map(|source| source.attribution).collect();
    let font = egui::FontId::proportional(TEXT_SIZE);
    let text = format!("| {}", texts.join(" | "));
    let mut job = egui::text::LayoutJob::simple_singleline(text, font, ink.colour);
    let room = (free - link.size().x - LINK_GAP).max(0.0);
    job.wrap = egui::text::TextWrapping::truncate_at_width(room);
    let texts = painter.layout_job(job);
    let texts_at = egui::Align2::RIGHT_BOTTOM.anchor_size(corner, texts.size());
    let link_corner = egui::pos2(texts_at.left() - LINK_GAP, corner.y);
    let link_at = egui::Align2::RIGHT_BOTTOM.anchor_size(link_corner, link.size());
    let around = plate(painter, link_at.union(texts_at), ink);
    painter.galley(link_at.min, link, ink.colour);
    painter.galley(texts_at.min, texts, ink.colour);
    link_part(ui, painter, link_at, ink);
    sources_part(ui, texts_at, drawn);
    around
}

/// Makes the words of the link at `at` open the page of the service.
fn link_part(ui: &mut egui::Ui, painter: &egui::Painter, at: egui::Rect, ink: Ink) {
    let link = ui.interact(at, ui.scope_id().with("map_link"), egui::Sense::click());
    link.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, LINK_TEXT));
    if link.hovered() || link.has_focus() {
        let under = egui::Stroke::new(LINE_WIDTH, ink.colour);
        painter.line_segment([at.left_bottom(), at.right_bottom()], under);
    }
    if link
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        ui.ctx().open_url(egui::OpenUrl::new_tab(LINK_URL));
    }
}

/// Makes a click on the texts at `at` show them whole.
fn sources_part(ui: &mut egui::Ui, at: egui::Rect, drawn: &[&'static Source]) {
    let part = ui.interact(at, ui.scope_id().with("map_sources"), egui::Sense::click());
    part.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, SOURCES_LABEL));
    let part = part.on_hover_cursor(egui::CursorIcon::PointingHand);
    egui::Popup::from_toggle_button_response(&part)
        .align(egui::RectAlign::TOP_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            // The frame of the window takes its margins from the widest width.
            let margins = egui::Frame::popup(ui.style()).total_margin().sum().x;
            ui.set_max_width(SOURCES_WIDTH_MAX - margins);
            for source in drawn {
                ui.strong(source.name);
                ui.add(egui::Label::new(source.attribution).wrap());
            }
        });
}

fn repaint_after(ui: &egui::Ui, after: Option<Duration>) {
    if let Some(after) = after {
        ui.ctx().request_repaint_after(after);
    }
}

/// The metres of one degree on the equator of WGS 84.
const METRES_PER_DEGREE: f64 = 111_320.0;

/// The most decimals of the place under the pointer.
const PLACE_DECIMALS_MAX: f64 = 9.0;

/// So many decimals that the last one is at most one point of the screen.
fn place_decimals(metres_per_point: f64) -> usize {
    let decimals = (METRES_PER_DEGREE / metres_per_point).log10().ceil();
    decimals.clamp(0.0, PLACE_DECIMALS_MAX) as usize
}

/// The place under the pointer, at the bottom right above the source of the map, its
/// text ending at `bottom`. Beside the globe there is none. Returns its box.
fn pointer_place(
    painter: &egui::Painter,
    response: &egui::Response,
    projection: &Projection,
    bottom: f32,
    ink: Ink,
) -> Option<egui::Rect> {
    let place = response
        .hover_pos()
        .and_then(|pos| projection.ground_at(pos))?;
    let text = place_text(
        place.latitude_rad().to_degrees(),
        place.longitude_rad().to_degrees(),
        place_decimals(projection.metres_per_point()),
    );
    let corner = egui::pos2(projection.rect().right() - MARGIN, bottom);
    let anchor = egui::Align2::RIGHT_BOTTOM;
    Some(label(painter, corner, anchor, text, ink))
}

#[cfg(test)]
mod tests {
    use rtklib2_core::coord::EcefPosition;

    use super::*;
    use crate::layers::LayerList;
    use crate::map::world::Ball;
    #[cfg(debug_assertions)]
    use crate::panels::config::tests::contrast;
    use crate::track::{SolutionKind, TrackPoint, TrackStore};

    // A picture can be of any colour under the plate, white and black at the ends.
    #[cfg(debug_assertions)]
    #[test]
    fn a_text_over_pictures_has_a_contrast_of_4_5_on_white_and_black() {
        for dark in [true, false] {
            for ink in [Ink::new(dark, true), Ink::plated(dark, true)] {
                let plate = ink.plate.expect("a plate");
                for ground in [egui::Color32::WHITE, egui::Color32::BLACK] {
                    let ratio = contrast(ink.colour, ground.blend(plate));
                    assert!(ratio >= 4.5, "dark {dark} on {ground:?}: {ratio}");
                }
            }
        }
    }

    // The 1, 2 and 5 steps that are at least 60 points wide, worked out by hand.
    #[test]
    fn the_grid_step_is_the_next_round_number() {
        for (metres_per_point, step) in [
            (0.000_01, 0.001),
            (0.000_5, 0.05),
            (0.02, 2.0),
            (0.2, 20.0),
            (8.4, 1_000.0),
            (105.0, 10_000.0),
        ] {
            let got = grid_step(metres_per_point);
            assert!(
                (got / step - 1.0).abs() < 1e-12,
                "{metres_per_point}: {got}"
            );
        }
        for (metres_per_point, length) in [(0.000_5, 0.05), (1.0, 100.0), (130.0, 20_000.0)] {
            let got = scale_length(metres_per_point);
            assert!(
                (got / length - 1.0).abs() < 1e-12,
                "{metres_per_point}: {got}"
            );
        }
    }

    #[test]
    fn a_round_distance_has_no_zeros_after_its_point() {
        for (m, text) in [
            (0.001, "1 mm"),
            (0.05, "50 mm"),
            (0.1, "0.1 m"),
            (1.0, "1 m"),
            (10.0, "10 m"),
            (500.0, "500 m"),
            (1_000.0, "1 km"),
            (20_000.0, "20 km"),
            (100_000.0, "100 km"),
            (5_000_000.0, "5000 km"),
        ] {
            assert_eq!(round_text(m), text, "{m}");
        }
    }

    #[test]
    fn the_anchor_stays_until_the_target_is_far_from_it() {
        let degrees = |lat: f64, lon: f64| (lat.to_radians(), lon.to_radians());
        let (lat, lon) = degrees(10.02, -179.99);
        let first = anchor_for(None, lat, lon);
        let expected = [10f64.to_radians(), -180f64.to_radians()];
        assert!((first[0] - expected[0]).abs() < 1e-12 && (first[1] - expected[1]).abs() < 1e-12);
        for (lat, lon) in [degrees(10.07, -180.0), degrees(10.0, 179.93)] {
            assert_eq!(anchor_for(Some(first), lat, lon), first);
        }
        let (lat, lon) = degrees(10.08, -180.0);
        assert_ne!(anchor_for(Some(first), lat, lon), first);
    }

    // A point of the plane of the anchor lies above the ground by about 9.5 m at 11 km.
    #[test]
    fn a_grid_point_lies_on_the_ground() {
        let anchor = Geodetic::from_raw([0.9, 0.2, 0.0]);
        let point = grid_point(&anchor, 11_000.0, 0.0);
        let height = rtklib2_core::coord::ecef_to_geodetic(&EcefPosition::from_raw(point));
        assert!(height.height_m().abs() < 0.001, "{}", height.height_m());
    }

    #[test]
    fn the_world_map_fades_between_a_hundred_and_thirty_kilometres() {
        for (width, alpha) in [
            (2_000_000.0, 1.0),
            (100_000.0, 1.0),
            (65_000.0, 0.5),
            (30_000.0, 0.0),
            (20.0, 0.0),
        ] {
            assert!((world_alpha(width) - alpha).abs() < 1e-6, "{width}");
        }
    }

    /// The ECEF place on the ground at `lat`, `lon` (deg).
    fn ground(lat: f64, lon: f64) -> [f64; 3] {
        let place = Geodetic::from_raw([lat.to_radians(), lon.to_radians(), 0.0]);
        geodetic_to_ecef(&place).into_array()
    }

    // From 17,000 km over 0 N 0 E the edge of the globe lies 282.55 points from the
    // middle of this view, at 73.97 degrees of longitude. The ball of the made-up block
    // reaches over the edge, so the cut at the horizon has to do the work.
    #[test]
    fn areas_and_lines_of_the_far_side_are_cut_at_the_horizon() {
        let camera = Camera {
            lat: 0.0,
            lon: 0.0,
            width_m: 17_000_000.0,
        };
        let size = egui::vec2(1000.0, 620.0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let projection = Projection::new(camera, rect);
        let right = |pos: egui::Pos2| pos.x - rect.center().x;
        let corners = |places: [(f64, f64); 3]| {
            let block = Block {
                places: places.map(|(lon, lat)| ground(lat, lon)).to_vec(),
                triangles: vec![[0, 1, 2]],
                coast: Vec::new(),
                ball: Ball {
                    middle: ground(0.0, 75.0),
                    radius_m: 2_000_000.0,
                },
            };
            let mut shapes = Vec::new();
            area(&mut shapes, &projection, &[block], egui::Color32::WHITE);
            let [egui::Shape::Mesh(mesh)] = shapes.as_slice() else {
                panic!("one mesh: {shapes:?}");
            };
            mesh.vertices
                .iter()
                .map(|v| right(v.pos))
                .collect::<Vec<_>>()
        };
        let hidden = corners([(80.0, 0.0), (84.0, -1.0), (84.0, 1.0)]);
        assert!(hidden.is_empty(), "{hidden:?}");
        // Uncut, a corner at 90 degrees would lie 271.6 points right of the middle.
        let cut = corners([(70.0, 0.0), (90.0, -1.0), (90.0, 1.0)]);
        assert_eq!(cut.len(), 3, "{cut:?}");
        assert!(cut.iter().all(|x| (279.0..283.0).contains(x)), "{cut:?}");

        let equator = |from: u8, to: u8| {
            let places = (from..=to).map(|lon| ground(0.0, f64::from(lon)));
            let mut shapes = Vec::new();
            let stroke = egui::Stroke::new(LINE_WIDTH, egui::Color32::WHITE);
            line(&mut shapes, &projection, places, stroke);
            shapes
        };
        assert!(equator(80, 90).is_empty());
        let shapes = equator(60, 90);
        let [egui::Shape::Path(path)] = shapes.as_slice() else {
            panic!("one line: {shapes:?}");
        };
        let end = right(*path.points.last().expect("a point"));
        assert!((end - 282.55).abs() < 0.2, "{end}");
    }

    /// The camera that **Show all** gives for receiver points at these places
    /// (latitude and longitude in degrees) in a view of 1000 x 620 points.
    fn camera_for(places: &[(f64, f64)]) -> Camera {
        let mut store = TrackStore::default();
        for &(lat, lon) in places {
            let point = TrackPoint::new(None, ground(lat, lon), SolutionKind::Single);
            store.push(TrackOrigin::RAW, point, Instant::now());
        }
        let files = crate::open::Files::default();
        let shown = LayerList::default().shown(&store, &files, true, true);
        let size = egui::vec2(1000.0, 620.0);
        let start = Camera {
            lat: 0.4,
            lon: 0.5,
            width_m: 100.0,
        };
        camera_on(start, &shown, size).expect("a track")
    }

    // Two points 100 m apart along the equator, where a degree of longitude is
    // 111,319.49 m: 100 m / 0.7 of the shorter side, 1000 / 620 across.
    #[test]
    fn the_view_goes_to_the_middle_of_the_tracks() {
        let degrees = 100.0 / 111_319.49;
        let two = camera_for(&[(0.0, 10.0), (0.0, 10.0 + degrees)]);
        assert!((two.width_m - 230.4).abs() < 0.1, "{two:?}");
        assert!((two.lon.to_degrees() - (10.0 + degrees / 2.0)).abs() < 1e-7);
        assert!(two.lat.abs() < 1e-7);
        assert_eq!(camera_for(&[(-10.0, -20.0)]).width_m, 20.0);
        let across = camera_for(&[(0.0, 179.999), (0.0, -179.999)]);
        assert!(
            (across.lon.to_degrees().abs() - 180.0).abs() < 1e-7,
            "{across:?}"
        );
        let both_sides = camera_for(&[(0.0, 0.0), (0.0, 180.0)]);
        assert_eq!((both_sides.lat, both_sides.lon), (0.4, 0.5));
        assert!(both_sides.width_m > 10_000_000.0, "{both_sides:?}");
    }

    // 1,000 points stand for the width of the view; 0.5 m give 8.35 decimals, taken up.
    #[test]
    fn the_place_has_a_decimal_for_each_point_of_the_screen() {
        for (width_m, decimals) in [(0.5, 9), (20.0, 7), (20_000_000.0, 1), (1e-9, 9)] {
            assert_eq!(place_decimals(width_m / 1000.0), decimals, "{width_m}");
        }
    }

    // The track without the weight has its own name only where no name of another point
    // covers it: apart from both, beside a base point, or with another age.
    #[test]
    fn the_second_name_stands_where_no_other_covers_it() {
        use crate::position::BASE_TEXT;

        fn at(x: f32, name: &str, age_s: Option<f64>) -> Newest<'_> {
            Newest {
                at: egui::pos2(x, 0.0),
                name,
                state: PositionState::Live,
                age_s,
            }
        }
        let texts = |others, second| {
            let found = second_name("R", others, second);
            found.into_iter().map(|(_, text)| text).collect::<Vec<_>>()
        };
        let second = |x| Some(at(x, "R, no weight", None));
        let others = [
            Some(at(0.0, "R, raw", None)),
            Some(at(100.0, "R, processed", None)),
        ];
        assert!(texts(others, second(10.0)).is_empty());
        assert!(texts(others, second(90.0)).is_empty());
        assert_eq!(texts(others, second(50.0)), ["R, no weight"]);
        assert_eq!(texts([None, None], second(0.0)), ["R, no weight"]);
        assert!(texts(others, None).is_empty());
        let base = format!("R, {BASE_TEXT}");
        let station = [Some(at(0.0, &base, None)), None];
        assert_eq!(texts(station, second(0.0)), ["R, no weight"]);
        let held = [Some(at(0.0, "R, raw", Some(5.0))), None];
        assert_eq!(texts(held, second(0.0)), ["R, no weight"]);
    }
}
