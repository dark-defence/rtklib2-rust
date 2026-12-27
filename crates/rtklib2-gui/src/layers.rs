//! The rows of the left panel: the positions of each receiver, each with its mark,
//! its name and how much its points spread, and under "Layers" the open files: a
//! solution file with its name, its mark and the shares of its solution types, a KML
//! file with a row for each of its boxes.

mod kml_rows;

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use eframe::egui;
use rtklib2_core::coord::{EcefPosition, ecef_to_geodetic};

use self::kml_rows::Chosen;
use crate::against::{Listed, Told};
use crate::compare::horizontal_95;
use crate::live_spp::{SppModel, SppState};
use crate::map::shapes::{self, Shapes};
use crate::open::{Files, OpenFile, OpenKml, Row};
use crate::panels::distance_text;
use crate::panels::plots::PlotFile;
use crate::position::{Names, PositionState, States};
use crate::receivers::ReceiverId;
use crate::recording::TRACK_TAILS;
use crate::solution_file::{Heights, Places};
use crate::track::{BLOCK_POINTS, SolutionKind, Track, TrackOrigin, TrackPoint, TrackStore};

/// The heading of the list.
const HEADING: &str = "Layers";

/// Said while there is no track and no file.
const EMPTY_TEXT: &str = "Open a file, or connect a receiver.";

/// Said while there is no file, but a receiver with rows.
const NO_FILE_TEXT: &str = "Open a file to see it here.";

/// The button that opens the dialog of the system.
pub(crate) const OPEN_TEXT: &str = "Open files...";

/// The words of the rows of files that are not open.
const WAITING_FILE: &str = "waiting";
const COMPUTING_FILE: &str = "computing";
const CANCEL_TEXT: &str = "Cancel";
const REMOVE_TEXT: &str = "Remove";

/// What a file says below its row.
const NO_PLACE_NOTE: &str = "No place on the map: the file names no base station.";
const GEOID_NOTE: &str = "Heights above the geoid.";

/// Why **Go to** of a file without a place is off.
const NO_PLACE_HOVER: &str = "The file names no base station, so its place is not known.";

/// Put in place of the middle of a name that is too wide.
const CUT_MARK: &str = "...";

/// What the two rows are.
const WORDS_NOTE: &str = "Raw: position that the receiver reports. Processed: position that rtklib2 \
                          computes from the measurements of the receiver.";

/// The hover text of the row of the receiver.
const RAW_HOVER: &str = "The position that the receiver itself computes and reports. These are \
                         not the raw measurements.";

/// The name of the row of the track without the weight, and its hover text.
pub(crate) const UNWEIGHTED_WORD: &str = "No weight";
const UNWEIGHTED_HOVER: &str = "The position that rtklib2 computes from the recording without \
                                the weight by signal strength.";

/// What the row and the map say of a point that the receiver holds as a base.
const BASE_NUMBER: &str = "base point";
const BASE_NOTE: &str = "stored in the receiver, not measured";
const BASE_HOVER: &str = "The receiver is in base mode: it holds a fixed point and computes only \
                          the time (fix type \"time only\").";

/// The second lines of the row of rtklib2 before its first solution.
const STARTS_NOTE: &str = "starts with Connect";
const MEASUREMENTS_NOTE: &str = "for raw measurements";
const ORBITS_NOTE: &str = "for satellite orbits, about a minute";
const BASE_DATA_NOTE: &str = "for base data";
const BASE_POSITION_NOTE: &str = "for the position of the base";

/// The hover text of the box of rtklib2 while its calculation is off.
const BOX_HOVER: &str = "Starts the calculation of rtklib2. It turns on raw measurements in the \
                         RAM of the receiver.";

/// What the row of rtklib2 says when its calculation has stopped.
const STOPPED_NUMBER: &str = "stopped";
const STOPPED_NOTE: &str = "reason in view rtklib2";

/// The number of a row whose calculation is off, of a row that waits for its first point
/// and of one without a point and without a connection.
const OFF_NUMBER: &str = "off";
const WAITING_NUMBER: &str = "waiting";
const NOT_CONNECTED_NUMBER: &str = "not connected";
/// And of one without a point in a recording.
const NO_POSITION_NUMBER: &str = "no position";

/// What the numbers of the rows mean.
const SPREAD_NOTE: &str = "95% of the points are at most this horizontal distance away from the mean \
                           place of the track.";

/// Said in a row whose track lost its oldest points.
const DROPPED_NOTE: &str = "oldest points removed";

/// The shortest time between two calculations of the spread of a track that grows, for
/// each started [`SPREAD_STEP_POINTS`] points (start values, `untested`).
const SPREAD_PERIOD: Duration = Duration::from_secs(1);

/// See [`SPREAD_PERIOD`].
const SPREAD_STEP_POINTS: usize = 100_000;

/// Radius of the mark of a row, in points.
const MARK_RADIUS: f32 = 5.0;

/// The shape of the mark of a track. The name stands beside it, so colour and shape say
/// nothing alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// A filled circle.
    Circle,
    /// A filled square that stands on a corner.
    Diamond,
    /// A filled triangle that points up.
    TriangleUp,
    /// A filled square.
    Square,
    /// A filled triangle that points down.
    TriangleDown,
    /// Two thick lines across each other.
    Cross,
}

impl Mark {
    /// How much larger the radius of the mark under this one is, so that the edge it
    /// leaves is one point wide for each point that is asked for.
    pub(crate) fn rim_factor(self) -> f32 {
        match self {
            Mark::Circle => 1.0,
            Mark::Diamond | Mark::Cross => std::f32::consts::SQRT_2,
            // The sides of a triangle lie half a radius from its middle.
            Mark::TriangleUp | Mark::TriangleDown => 2.0,
            Mark::Square => 1.25,
        }
    }
}

/// A look that a track can have: a shape and a colour for the dark and the light theme.
/// Shape and colour go together, so that tracks differ also without colour.
struct Slot {
    mark: Mark,
    name: &'static str,
    dark: (u8, u8, u8),
    light: (u8, u8, u8),
}

/// The colours of the first three slots were checked for people who do not see all
/// colours; those of the others are start values, `untested`.
const SLOTS: [Slot; 6] = [
    Slot {
        mark: Mark::Circle,
        name: "blue circle",
        dark: (0x33, 0x8c, 0xed),
        light: (0x25, 0x7d, 0xe0),
    },
    Slot {
        mark: Mark::Diamond,
        name: "orange diamond",
        dark: (0xe7, 0x66, 0x24),
        light: (0xf4, 0x72, 0x30),
    },
    Slot {
        mark: Mark::TriangleUp,
        name: "green triangle up",
        dark: (0x00, 0xa8, 0x88),
        light: (0x00, 0xb8, 0x94),
    },
    Slot {
        mark: Mark::Square,
        name: "magenta square",
        dark: (0xd5, 0x5b, 0xb5),
        light: (0xb8, 0x39, 0x8f),
    },
    Slot {
        mark: Mark::TriangleDown,
        name: "violet triangle down",
        dark: (0x9a, 0x7b, 0xea),
        light: (0x73, 0x50, 0xd0),
    },
    Slot {
        mark: Mark::Cross,
        name: "yellow cross",
        dark: (0xd9, 0xc0, 0x2a),
        light: (0x8f, 0x7a, 0x00),
    },
];

/// The mark and the colour of a slot, for a dark or a light theme.
fn style(slot: usize, dark: bool) -> (Mark, egui::Color32) {
    let slot = &SLOTS[slot];
    let (r, g, b) = if dark { slot.dark } else { slot.light };
    (slot.mark, egui::Color32::from_rgb(r, g, b))
}

/// The name of the row of `origin`. A row of a file has the name of the file instead.
fn word_of(origin: TrackOrigin) -> &'static str {
    match origin {
        TrackOrigin::Raw(_) => "Raw",
        TrackOrigin::Processed(_) => "Processed",
        TrackOrigin::Unweighted(_) => UNWEIGHTED_WORD,
        TrackOrigin::File(_) | TrackOrigin::Part { .. } => "",
    }
}

/// A track that the map shows, with its look.
pub(crate) struct Shown<'a> {
    pub(crate) track: &'a Track,
    pub(crate) name: &'a str,
    /// The name of its receiver; of a file, its own name.
    pub(crate) head: &'a str,
    /// The track is of the selected receiver.
    pub(crate) selected: bool,
    pub(crate) mark: Mark,
    pub(crate) color: egui::Color32,
    /// Where the position stands; `None` for a track of a file.
    pub(crate) state: Option<PositionState>,
}

/// Paints a mark of `radius` points at `center`.
pub(crate) fn paint_mark(
    painter: &egui::Painter,
    center: egui::Pos2,
    radius: f32,
    mark: Mark,
    color: egui::Color32,
) {
    match mark {
        Mark::Circle => {
            painter.circle_filled(center, radius, color);
        }
        Mark::Diamond => {
            let corners = [(0.0, -radius), (radius, 0.0), (0.0, radius), (-radius, 0.0)];
            polygon(painter, center, &corners, color);
        }
        Mark::TriangleUp | Mark::TriangleDown => {
            let up = if mark == Mark::TriangleUp { 1.0 } else { -1.0 };
            // The corners of an equal-sided triangle on a circle of `radius`.
            let (side, base) = (0.866 * radius, 0.5 * radius * up);
            let corners = [(0.0, -radius * up), (side, base), (-side, base)];
            polygon(painter, center, &corners, color);
        }
        Mark::Square => {
            let side = egui::Vec2::splat(1.6 * radius);
            let square = egui::Rect::from_center_size(center, side);
            painter.rect_filled(square, 0.0, color);
        }
        Mark::Cross => {
            let stroke = egui::Stroke::new(0.6 * radius, color);
            for reach in [egui::vec2(0.7, 0.7), egui::vec2(0.7, -0.7)] {
                let reach = reach * radius;
                painter.line_segment([center - reach, center + reach], stroke);
            }
        }
    }
}

/// A filled convex shape with its corners around `center`.
fn polygon(
    painter: &egui::Painter,
    center: egui::Pos2,
    corners: &[(f32, f32)],
    color: egui::Color32,
) {
    let corners = corners.iter().map(|&(x, y)| center + egui::vec2(x, y));
    painter.add(egui::Shape::convex_polygon(
        corners.collect(),
        color,
        egui::Stroke::NONE,
    ));
}

/// The texts of one row.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowTexts {
    /// The name of the row.
    pub(crate) name: &'static str,
    /// The spread; `None` for fewer than two points and before it is calculated.
    pub(crate) number: Option<String>,
    /// The second line.
    pub(crate) note: Option<String>,
    /// The text that shows when the pointer is on the row.
    pub(crate) hover: String,
}

/// The name of a kind of solution.
pub(crate) fn kind_name(kind: SolutionKind) -> &'static str {
    match kind {
        SolutionKind::Fix => "fix",
        SolutionKind::Float => "float",
        SolutionKind::Corrected => "corrected",
        SolutionKind::Single => "single",
        SolutionKind::Other => "other",
    }
}

/// The texts of the row of `track`; `spread` is its 95% distance in m.
pub(crate) fn row_texts(track: &Track, spread: Option<f64>) -> RowTexts {
    let name = word_of(track.origin());
    let points = if track.len() == 1 { "point" } else { "points" };
    let mut lines = vec![format!("{} {points}", track.len())];
    let first = track.points().find_map(TrackPoint::time);
    let last = track.points().rev().find_map(TrackPoint::time);
    if let (Some(first), Some(last)) = (first, last) {
        lines.push(format!("{} to {} GPST", first.format(0), last.format(0)));
    }
    let kinds: Vec<String> = SolutionKind::ALL
        .into_iter()
        .filter(|&kind| track.count(kind) > 0)
        .map(|kind| format!("{} {}", kind_name(kind), track.count(kind)))
        .collect();
    lines.push(kinds.join(", "));
    if track.dropped() > 0 {
        let mut removed = format!("{} {DROPPED_NOTE}", track.dropped());
        // Points leave in whole blocks. After its share has grown, a track holds
        // fewer points than the limit, and the limit is not named.
        if track.len() + BLOCK_POINTS > track.limit() {
            removed += &format!(", limit {} points", track.limit());
        }
        lines.push(removed);
    }
    RowTexts {
        name,
        number: spread.map(distance_text),
        note: (track.dropped() > 0).then(|| DROPPED_NOTE.to_owned()),
        hover: lines.join("\n"),
    }
}

impl RowTexts {
    /// The texts of a row before the first point of its track.
    fn without_points(origin: TrackOrigin, connected: bool) -> RowTexts {
        let number = if connected {
            WAITING_NUMBER
        } else {
            NOT_CONNECTED_NUMBER
        };
        RowTexts {
            name: word_of(origin),
            number: Some(number.to_owned()),
            note: None,
            hover: String::new(),
        }
    }
}

/// The latitude and longitude of the newest point of `track` in degrees, as text for the
/// clipboard: 9 decimals are 0.1 mm. `None` without a point.
pub(crate) fn place_to_copy(track: &Track) -> Option<String> {
    let point = track.points().next_back()?;
    let place = ecef_to_geodetic(&EcefPosition::from_raw(point.ecef()));
    Some(format!(
        "{:.9}, {:.9}",
        place.latitude_rad().to_degrees(),
        place.longitude_rad().to_degrees()
    ))
}

/// True when the newest point of `track` is one that the receiver holds as a base.
fn is_base(track: &Track) -> bool {
    track.points().next_back().is_some_and(TrackPoint::is_base)
}

/// The name of the track on the map, with what its newest point is; `unweighted` is that
/// of the track without the weight.
fn map_name<'a>(track: &Track, names: &'a Names, unweighted: &'a str) -> &'a str {
    let of_origin = match track.origin() {
        TrackOrigin::Unweighted(_) => return unweighted,
        TrackOrigin::Processed(_) => &names.processed,
        TrackOrigin::Raw(_) | TrackOrigin::File(_) | TrackOrigin::Part { .. } => &names.raw,
    };
    if is_base(track) {
        &names.base
    } else {
        of_origin
    }
}

/// What the map gets of one receiver.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) id: ReceiverId,
    pub(crate) names: &'a Names,
    /// The name of the track without the weight by signal strength.
    pub(crate) unweighted: &'a str,
    pub(crate) tracks: &'a TrackStore,
    /// The calculation of rtklib2 is on.
    pub(crate) calculating: bool,
    /// A port of the receiver is open.
    pub(crate) connected: bool,
    pub(crate) selected: bool,
}

/// One of the two positions of a receiver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Position {
    Raw,
    Processed,
}

impl Position {
    fn origin(self, id: ReceiverId) -> TrackOrigin {
        match self {
            Position::Raw => TrackOrigin::Raw(id),
            Position::Processed => TrackOrigin::Processed(id),
        }
    }
}

/// How the box of a position of all receivers stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AllBox {
    Off,
    /// Some rows are on and some are not.
    Mixed,
    On,
}

/// The two boxes of all receivers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AllBoxes {
    pub(crate) raw: AllBox,
    pub(crate) processed: AllBox,
    /// A receiver has its rows on the screen, so the boxes can do something.
    pub(crate) rows: bool,
    /// The connected receivers whose calculation a click on `processed` would start.
    pub(crate) starts: usize,
    /// A receiver that is not connected would get the calculation switched on.
    pub(crate) later: bool,
}

/// The texts of the row of `origin`: of its `track` when there is one, and of what the
/// position waits for or is.
fn row_of(
    origin: TrackOrigin,
    track: Option<&Track>,
    spread: Option<f64>,
    state: ListState<'_>,
) -> RowTexts {
    if state.recording && track.is_none() {
        return RowTexts {
            name: word_of(origin),
            number: Some(NO_POSITION_NUMBER.to_owned()),
            note: None,
            hover: String::new(),
        };
    }
    let mut texts = track.map_or_else(
        || RowTexts::without_points(origin, state.connected),
        |track| row_texts(track, spread),
    );
    match origin {
        TrackOrigin::Raw(_) => {
            let base = track.is_some_and(is_base);
            let mut hover = Vec::new();
            if base {
                texts.number = Some(BASE_NUMBER.to_owned());
                texts.note = Some(BASE_NOTE.to_owned());
                hover.push(BASE_HOVER.to_owned());
            }
            hover.push(RAW_HOVER.to_owned());
            hover.extend((!texts.hover.is_empty()).then(|| texts.hover.clone()));
            texts.hover = hover.join("\n");
        }
        TrackOrigin::Processed(_) => {
            let spp = state.spp;
            let waits = |note: &str| (WAITING_NUMBER, Some(note.to_owned()));
            let said = match spp.state(state.calculating, state.connected) {
                SppState::Off => Some((OFF_NUMBER, None)),
                SppState::Stopped => Some((STOPPED_NUMBER, Some(STOPPED_NOTE.to_owned()))),
                SppState::NotStarted if track.is_none() => Some(waits(STARTS_NOTE)),
                SppState::WaitsForMeasurements => Some(waits(MEASUREMENTS_NOTE)),
                SppState::WaitsForOrbits => Some(waits(ORBITS_NOTE)),
                SppState::WaitsForBase => Some(waits(BASE_DATA_NOTE)),
                SppState::WaitsForBasePosition => Some(waits(BASE_POSITION_NOTE)),
                SppState::BaseTooOld if spp.counts().with_solution == 0 => {
                    Some(waits(BASE_DATA_NOTE))
                }
                // Orbits come one by one: no solution before the first one is a start.
                SppState::NoSolution if spp.counts().with_solution == 0 => {
                    Some(waits(&format!("satellite orbits so far: {}", spp.orbits())))
                }
                SppState::NotStarted
                | SppState::Solution
                | SppState::BaseTooOld
                | SppState::NoSolution
                | SppState::NoBaseSolution => None,
            };
            if let Some((number, note)) = said {
                texts.number = Some(number.to_owned());
                texts.note = note;
            }
        }
        TrackOrigin::Unweighted(_) => {
            texts.hover = [UNWEIGHTED_HOVER, &texts.hover].join("\n");
        }
        TrackOrigin::File(_) | TrackOrigin::Part { .. } => (),
    }
    texts
}

/// Puts the number of the comparison in the place of the spread of a row. A row with no
/// number of the comparison keeps a word that it says, and loses its spread. The word
/// of a base point, which the number takes, moves to the second line.
fn compared(texts: &mut RowTexts, spread: Option<f64>, told: Option<&Told>) {
    let Some(told) = told else {
        if spread.map(distance_text) == texts.number {
            texts.number = None;
        }
        return;
    };
    if told.number.is_some() && texts.number.as_deref() == Some(BASE_NUMBER) {
        texts.note = Some(format!("{BASE_NUMBER}, {BASE_NOTE}"));
    }
    texts.number.clone_from(&told.number);
    texts.hover = hover_with(&told.hover, &texts.hover);
}

/// The hover text of the comparison above the one of a row.
fn hover_with(told: &str, own: &str) -> String {
    let parts = [told, own].into_iter().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join("\n")
}

/// The spread of a track as it was calculated last.
#[derive(Clone, Copy, Debug)]
struct Spread {
    value: Option<f64>,
    id: u64,
    revision: u64,
    at: Instant,
}

/// The state of the connection and of the calculation, as the list needs it.
#[derive(Clone, Copy)]
pub(crate) struct ListState<'a> {
    /// A connection is open.
    pub(crate) connected: bool,
    /// A port was asked for once: the rows stay, also without a track.
    pub(crate) listed: bool,
    /// The entry is a recording: a position with no point stays without one.
    pub(crate) recording: bool,
    /// The calculation of rtklib2 is on.
    pub(crate) calculating: bool,
    /// What is known about the live solution.
    pub(crate) spp: &'a SppModel,
}

impl ListState<'_> {
    /// True when nothing can be shown for `origin`: its calculation is off.
    fn off(self, origin: TrackOrigin) -> bool {
        matches!(origin, TrackOrigin::Processed(_)) && !self.calculating
    }
}

/// The look of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// One of the [`SLOTS`].
    Slot(usize),
    /// Every look is taken: a grey circle, until the user picks one.
    Grey,
}

/// The mark and the colour of a look, for a dark or a light theme.
fn look_style(look: Look, dark: bool) -> (Mark, egui::Color32) {
    match look {
        Look::Slot(slot) => style(slot, dark),
        Look::Grey => (Mark::Circle, egui::Color32::GRAY),
    }
}

/// How the list and the map show one row.
#[derive(Clone, Copy)]
struct RowState {
    shown: bool,
    /// `None` for a file that is not open.
    look: Option<Look>,
}

/// What a row asks the program to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LayerAction {
    /// Show the track on the view Map.
    GoTo(TrackOrigin),
    /// Show shapes of the KML file with this number on the view Map: those of the row at
    /// this place below its name, or all that are on.
    GoToKml(u64, Option<usize>),
    /// Start the calculation of rtklib2, as its box in the view of rtklib2 does.
    StartCalculation,
    /// Put [`place_to_copy`] of the track on the clipboard.
    Copy(TrackOrigin),
    /// Take the file with this number out: stop one that waits or is read, or remove it.
    Remove(u64),
    /// Open the dialog of the system.
    OpenFiles,
    /// Take the track without the weight of the recording away.
    DropUnweighted(ReceiverId),
}

/// What the user did with a row.
#[derive(Clone, Copy)]
enum RowChange {
    Show(bool),
    GoTo,
    Copy,
    Colour(usize),
    Up,
    Down,
    Remove,
}

/// The most tracks of one receiver: the one that it reports, that of rtklib2 and that
/// without the weight.
const RECEIVER_ORIGINS: usize = 3;

/// The place of the spread of a track of a receiver, by its origin; `None` for a file.
fn receiver_index(origin: TrackOrigin) -> Option<usize> {
    let variant = match origin {
        TrackOrigin::Raw(_) => 0,
        TrackOrigin::Processed(_) => 1,
        TrackOrigin::Unweighted(_) => 2,
        TrackOrigin::File(_) | TrackOrigin::Part { .. } => return None,
    };
    Some(RECEIVER_ORIGINS * origin.receiver()?.number() + variant)
}

/// The state of the rows. It stays when a connection starts or ends; it is not stored.
pub(crate) struct LayerList {
    /// One place for each origin of each receiver, see [`receiver_index`].
    spreads: Vec<Option<Spread>>,
    /// The rows whose spread is due, each with the first frame that found it so.
    waiting: BTreeMap<TrackOrigin, u64>,
    /// The last frame that calculated a spread.
    spread_frame: Option<u64>,
    /// The row of each calculation, in order.
    #[cfg(test)]
    calculated: Vec<TrackOrigin>,
    /// The rows of each receiver, one for each file of the list and one for each track
    /// with times of a KML file, which holds its look: its box is one of `kml`.
    rows: Vec<(TrackOrigin, RowState)>,
    /// The boxes of each open KML file, as [`kml_rows::start_boxes`] lays them out.
    kml: BTreeMap<u64, Vec<bool>>,
    /// The receivers whose rows are on the screen, so their looks are taken.
    listed: BTreeSet<ReceiverId>,
    /// The states of the two positions of each receiver in this frame.
    states: BTreeMap<ReceiverId, States>,
    /// The entries of recordings: their positions have no state.
    recordings: BTreeSet<ReceiverId>,
    /// The numbers of the comparison, while it is on.
    numbers: Option<Listed>,
}

impl Default for LayerList {
    fn default() -> LayerList {
        let mut list = LayerList {
            spreads: vec![None; RECEIVER_ORIGINS],
            waiting: BTreeMap::new(),
            spread_frame: None,
            #[cfg(test)]
            calculated: Vec::new(),
            rows: Vec::new(),
            kml: BTreeMap::new(),
            listed: BTreeSet::new(),
            states: BTreeMap::new(),
            recordings: BTreeSet::new(),
            numbers: None,
        };
        list.add_receiver(ReceiverId::FIRST);
        list
    }
}

impl LayerList {
    /// The state of the row of `origin`.
    fn state(&self, origin: TrackOrigin) -> Option<RowState> {
        let found = self.rows.iter().find(|(of, _)| *of == origin);
        found.map(|&(_, state)| state)
    }

    /// Whether the row of `origin` is on the screen.
    fn listed(&self, origin: TrackOrigin) -> bool {
        origin.receiver().is_none_or(|id| self.listed.contains(&id))
    }

    /// The first look that no row on the screen besides `origin` has.
    fn free_look(&self, origin: TrackOrigin) -> Look {
        let taken = |slot| {
            self.rows.iter().any(|&(of, state)| {
                of != origin && self.listed(of) && state.look == Some(Look::Slot(slot))
            })
        };
        (0..SLOTS.len())
            .find(|&slot| !taken(slot))
            .map_or(Look::Grey, Look::Slot)
    }

    /// Adds the two rows of the receiver `id`, each with the look that the fewest rows
    /// of receivers have, then the fewest rows of files.
    fn add_receiver(&mut self, id: ReceiverId) {
        for origin in [TrackOrigin::Raw(id), TrackOrigin::Processed(id)] {
            let uses = |slot, of_receiver: bool| {
                let look = Some(Look::Slot(slot));
                let rows = self.rows.iter();
                rows.filter(|(of, state)| {
                    of.receiver().is_some() == of_receiver && state.look == look
                })
                .count()
            };
            let slot = (0..SLOTS.len()).min_by_key(|&slot| (uses(slot, true), uses(slot, false)));
            let look = Some(slot.map_or(Look::Grey, Look::Slot));
            self.rows.push((origin, RowState { shown: true, look }));
        }
    }

    /// Makes the rows follow the receivers and the files. `receivers`: each one with
    /// whether its rows are on the screen.
    pub(crate) fn follow(&mut self, files: &Files, receivers: &[(ReceiverId, bool)]) {
        let kept = |id| receivers.iter().any(|&(one, _)| one == id);
        self.rows.retain(|(of, _)| of.receiver().is_none_or(kept));
        self.listed.retain(|&id| kept(id));
        self.states.retain(|&id, _| kept(id));
        for &(id, _) in receivers {
            if self.state(TrackOrigin::Raw(id)).is_none() {
                self.add_receiver(id);
            }
        }
        let listed: Vec<ReceiverId> = receivers
            .iter()
            .filter(|one| one.1)
            .map(|one| one.0)
            .collect();
        self.sync_files(files, &listed);
    }

    /// Makes the rows follow the files: a new file gets a row at the end, a removed one
    /// loses its row, and a file that is open gets the first free look. A look stays
    /// when other rows come or go. `listed`: the rows of the first receiver are on the
    /// screen.
    #[cfg(test)]
    pub(crate) fn sync(&mut self, files: &Files, listed: bool) {
        let first: &[ReceiverId] = if listed { &[ReceiverId::FIRST] } else { &[] };
        self.sync_files(files, first);
    }

    fn sync_files(&mut self, files: &Files, listed: &[ReceiverId]) {
        let numbers: Vec<u64> = files.rows().map(|row| row.number()).collect();
        self.rows.retain(|&(origin, _)| match origin {
            TrackOrigin::File(number) | TrackOrigin::Part { file: number, .. } => {
                numbers.contains(&number)
            }
            TrackOrigin::Raw(_) | TrackOrigin::Processed(_) | TrackOrigin::Unweighted(_) => true,
        });
        self.kml.retain(|number, _| numbers.contains(number));
        for open in files.kml_files() {
            let boxes = || kml_rows::start_boxes(open.prepared());
            self.kml.entry(open.number()).or_insert_with(boxes);
        }
        let tracks = files.kml_files().flat_map(OpenKml::tracks);
        let origins = numbers.iter().map(|&number| TrackOrigin::File(number));
        for origin in origins.chain(tracks.map(Track::origin)) {
            if self.state(origin).is_none() {
                let state = RowState {
                    shown: true,
                    look: None,
                };
                self.rows.push((origin, state));
            }
        }
        // The receivers come first, so that they keep their own looks.
        for &id in listed {
            if !self.listed.contains(&id) {
                self.list_receiver(id);
            }
        }
        // Each solution file and each track of a KML file, in the order of the list.
        let wants_look = files.rows().flat_map(|row| match row {
            Row::Open(open) => vec![TrackOrigin::File(open.number())],
            Row::Kml(open) => open.tracks().iter().map(Track::origin).collect(),
            _ => Vec::new(),
        });
        for origin in wants_look {
            if self.state(origin).is_some_and(|state| state.look.is_none()) {
                let look = self.free_look(origin);
                if let Some(state) = self.state_mut(origin) {
                    state.look = Some(look);
                }
            }
        }
    }

    /// The rows of the receiver `id` come to the screen: a look that a file holds goes.
    fn list_receiver(&mut self, id: ReceiverId) {
        self.listed.insert(id);
        for origin in [TrackOrigin::Raw(id), TrackOrigin::Processed(id)] {
            let Some(look) = self.state(origin).and_then(|state| state.look) else {
                continue;
            };
            let taken = self
                .rows
                .iter()
                .any(|&(of, state)| of.receiver().is_none() && state.look == Some(look));
            if taken {
                let free = self.free_look(origin);
                if let Some(state) = self.state_mut(origin) {
                    state.look = Some(free);
                }
            }
        }
    }

    /// Adds the row of the track without the weight of the entry `id` when `present`,
    /// else takes it away.
    pub(crate) fn note_unweighted(&mut self, id: ReceiverId, present: bool) {
        let origin = TrackOrigin::Unweighted(id);
        if !present {
            self.rows.retain(|&(of, _)| of != origin);
        } else if self.state(origin).is_none() {
            let look = Some(self.unweighted_look(id));
            self.rows.push((origin, RowState { shown: true, look }));
        }
    }

    /// The look of the row without the weight of the entry `id`: the first free one,
    /// but never with the mark of another row of that entry.
    fn unweighted_look(&self, id: ReceiverId) -> Look {
        let rows = [TrackOrigin::Raw(id), TrackOrigin::Processed(id)];
        let own: Vec<Mark> = rows
            .into_iter()
            .filter_map(|origin| self.state(origin)?.look)
            .map(|look| look_style(look, true).0)
            .collect();
        let new = |slot: usize| !own.contains(&SLOTS[slot].mark);
        match self.free_look(TrackOrigin::Unweighted(id)) {
            Look::Slot(slot) if new(slot) => Look::Slot(slot),
            free => (0..SLOTS.len())
                .find(|&slot| new(slot))
                .map_or(free, Look::Slot),
        }
    }

    /// Takes the states of the positions of the receiver `id`, for the list and the
    /// map.
    pub(crate) fn note_states(&mut self, id: ReceiverId, states: States) {
        self.states.insert(id, states);
    }

    /// Notes that the entry `id` is a recording: its positions are neither live nor old.
    pub(crate) fn note_recording(&mut self, id: ReceiverId) {
        self.recordings.insert(id);
    }

    /// Takes the numbers of the comparison for the rows; `None` while it is off.
    pub(crate) fn note_numbers(&mut self, numbers: Option<Listed>) {
        self.numbers = numbers;
    }

    fn states_of(&self, id: ReceiverId) -> States {
        self.states.get(&id).copied().unwrap_or_default()
    }

    /// The open files whose box is on, with their looks, in the order of the list.
    pub(crate) fn plot_files<'a>(&self, files: &'a Files, dark: bool) -> Vec<PlotFile<'a>> {
        self.rows
            .iter()
            .filter_map(|&(origin, state)| {
                let TrackOrigin::File(number) = origin else {
                    return None;
                };
                let file = files.open_file(number).filter(|_| state.shown)?;
                let (mark, color) = look_style(state.look.unwrap_or(Look::Grey), dark);
                Some(PlotFile { file, mark, color })
            })
            .collect()
    }

    /// The track of a recording as the view Plots takes it, `file`; `None` while the
    /// box of the row of `origin` is off.
    pub(crate) fn plot_of<'a>(
        &self,
        origin: TrackOrigin,
        file: &'a OpenFile,
        dark: bool,
    ) -> Option<PlotFile<'a>> {
        let state = self.state(origin).filter(|state| state.shown)?;
        let (mark, color) = look_style(state.look.unwrap_or(Look::Grey), dark);
        Some(PlotFile { file, mark, color })
    }

    fn state_mut(&mut self, origin: TrackOrigin) -> Option<&mut RowState> {
        let found = self.rows.iter_mut().find(|(of, _)| *of == origin);
        found.map(|(_, state)| state)
    }

    /// The spread that was calculated last for `track`; `None` for a base point.
    fn spread_of(&self, track: &Track) -> Option<f64> {
        let index = receiver_index(track.origin())?;
        let spread = self.spreads.get(index).copied().flatten()?;
        let kept = spread.id == track.id() && !is_base(track);
        spread.value.filter(|_| kept)
    }

    /// True when the spread of `track` is to be calculated again. A sort of all points
    /// costs time, so a track that grows while `connected` gets a new value only after
    /// [`SPREAD_PERIOD`] for each started [`SPREAD_STEP_POINTS`] points, and a track
    /// with more than that many points gets none while the user is `busy` with the
    /// pointer or the wheel. The first value is due at once. A base point has no spread.
    fn spread_is_due(&self, track: &Track, connected: bool, busy: bool, now: Instant) -> bool {
        let Some(index) = receiver_index(track.origin()) else {
            return false;
        };
        let old = self.spreads.get(index).copied().flatten();
        !is_base(track)
            && old.is_none_or(|old| {
                let steps = track.len().div_ceil(SPREAD_STEP_POINTS) as u32;
                old.id != track.id()
                    || old.revision != track.revision()
                        && !(busy && track.len() > SPREAD_STEP_POINTS)
                        && (!connected
                            || old.value.is_none()
                            || now.saturating_duration_since(old.at) >= SPREAD_PERIOD * steps)
            })
    }

    /// Calculates the spread of `track` when it is due, and gives it.
    fn spread(&mut self, track: &Track, connected: bool, busy: bool, now: Instant) -> Option<f64> {
        let index = receiver_index(track.origin())?;
        if index >= self.spreads.len() {
            self.spreads.resize(index + 1, None);
        }
        // A row of a base point has no spread, and base points never count in one.
        if is_base(track) {
            self.spreads[index] = None;
        }
        if self.spread_is_due(track, connected, busy, now) {
            let measured = track.points().filter(|point| !point.is_base());
            let points: Vec<[f64; 3]> = measured.map(TrackPoint::ecef).collect();
            self.spreads[index] = Some(Spread {
                value: horizontal_95(&points),
                id: track.id(),
                revision: track.revision(),
                at: now,
            });
            #[cfg(test)]
            self.calculated.push(track.origin());
        }
        self.spread_of(track)
    }

    /// The boxes of all receivers; `None` with one receiver. A box stands for the rows
    /// that are on the screen.
    pub(crate) fn all_boxes(&self, sources: &[Source<'_>]) -> Option<AllBoxes> {
        if sources.len() < 2 {
            return None;
        }
        let listed: Vec<&Source<'_>> = sources
            .iter()
            .filter(|source| self.listed.contains(&source.id))
            .collect();
        let of = |position: Position| {
            let on = listed.iter().filter(|source| {
                let state = self.state(position.origin(source.id));
                let off = position == Position::Processed && !source.calculating;
                state.is_some_and(|state| state.shown) && !off
            });
            match on.count() {
                0 => AllBox::Off,
                all if all == listed.len() => AllBox::On,
                _ => AllBox::Mixed,
            }
        };
        let starts = listed
            .iter()
            .filter(|source| source.connected && !source.calculating);
        Some(AllBoxes {
            raw: of(Position::Raw),
            processed: of(Position::Processed),
            rows: !listed.is_empty(),
            starts: starts.count(),
            later: listed
                .iter()
                .any(|source| !source.connected && !source.calculating),
        })
    }

    /// Shows or hides the rows of `position` of every receiver on the screen. Returns
    /// the receivers whose calculation is to start.
    pub(crate) fn set_all(&mut self, position: Position, on: bool) -> Vec<ReceiverId> {
        let listed: Vec<ReceiverId> = self.listed.iter().copied().collect();
        for &id in &listed {
            if let Some(state) = self.state_mut(position.origin(id)) {
                state.shown = on;
            }
        }
        if on && position == Position::Processed {
            listed
        } else {
            Vec::new()
        }
    }

    /// Calculates at most one spread in the frame `frame`: of the rows that are due, the
    /// one that waits longest. `stores`: the tracks of each receiver, each with whether
    /// it is connected. True when another row still waits for its turn.
    pub(crate) fn update_spreads<'a>(
        &mut self,
        stores: impl Iterator<Item = (&'a TrackStore, bool)>,
        busy: bool,
        now: Instant,
        frame: u64,
    ) -> bool {
        let mut due = Vec::new();
        for (store, connected) in stores {
            for track in store.tracks() {
                let origin = track.origin();
                if is_base(track) {
                    // Calculates nothing and takes the old number away.
                    self.spread(track, connected, busy, now);
                }
                if self.spread_is_due(track, connected, busy, now) {
                    let since = *self.waiting.entry(origin).or_insert(frame);
                    due.push((since, origin, track, connected));
                }
            }
        }
        self.waiting
            .retain(|origin, _| due.iter().any(|one| one.1 == *origin));
        // A frame that is drawn twice calculates once.
        if self.spread_frame != Some(frame)
            && let Some(&(_, origin, track, connected)) =
                due.iter().min_by_key(|one| (one.0, one.1))
        {
            self.spread_frame = Some(frame);
            self.spread(track, connected, busy, now);
            self.waiting.remove(&origin);
        }
        !self.waiting.is_empty()
    }

    /// [`LayerList::shown_all`] with the first receiver alone, which is selected.
    #[cfg(test)]
    pub(crate) fn shown<'a>(
        &self,
        tracks: &'a TrackStore,
        files: &'a Files,
        dark: bool,
        calculating: bool,
    ) -> Vec<Shown<'a>> {
        static NAMES: std::sync::LazyLock<Names> =
            std::sync::LazyLock::new(|| Names::new("Receiver 1".to_owned()));
        let first = Source {
            id: ReceiverId::FIRST,
            names: &NAMES,
            unweighted: "Receiver 1, no weight",
            tracks,
            calculating,
            connected: true,
            selected: true,
        };
        self.shown_all(&[first], files, dark)
    }

    /// The tracks that the map shows, the first one on top: the receivers in the order
    /// of `sources`, then the files in the order of their list. Without `calculating`
    /// the track of rtklib2 of a receiver is not among them.
    pub(crate) fn shown_all<'a>(
        &self,
        sources: &[Source<'a>],
        files: &'a Files,
        dark: bool,
    ) -> Vec<Shown<'a>> {
        let look = |state: &RowState| look_style(state.look.unwrap_or(Look::Grey), dark);
        let mut shown = Vec::new();
        for source in sources {
            let rows = self.rows.iter();
            for &(origin, state) in rows.filter(|(of, _)| of.receiver() == Some(source.id)) {
                let processed = matches!(origin, TrackOrigin::Processed(_));
                if !state.shown || processed && !source.calculating {
                    continue;
                }
                let mut tracks = source.tracks.tracks().iter();
                let Some(track) = tracks.find(|t| t.origin() == origin) else {
                    continue;
                };
                let states = self.states_of(source.id);
                let (mark, color) = look(&state);
                shown.push(Shown {
                    track,
                    name: map_name(track, source.names, source.unweighted),
                    head: &source.names.head,
                    selected: source.selected,
                    mark,
                    color,
                    state: (!self.recordings.contains(&source.id)).then_some(if processed {
                        states.processed
                    } else {
                        states.raw
                    }),
                });
            }
        }
        for &(origin, state) in &self.rows {
            let TrackOrigin::File(number) = origin else {
                continue;
            };
            if !state.shown {
                continue;
            }
            let solution = files.open_file(number);
            let solution = solution.and_then(|open| Some((open.track()?, open.name())));
            let kml = self.tracks_on(files, number);
            for (track, name) in solution.into_iter().chain(kml) {
                let Some(state) = self.state(track.origin()) else {
                    continue;
                };
                let (mark, color) = look(&state);
                shown.push(Shown {
                    track,
                    name,
                    head: name,
                    selected: false,
                    mark,
                    color,
                    state: None,
                });
            }
        }
        shown
    }

    /// The tracks with times of the KML file `number` whose boxes are on, with their
    /// names.
    fn tracks_on<'a>(&self, files: &'a Files, number: u64) -> Vec<(&'a Track, &'a str)> {
        let (Some(open), Some(boxes)) = (files.kml_file(number), self.kml.get(&number)) else {
            return Vec::new();
        };
        let prepared = open.prepared();
        let tracks = open.tracks().iter().zip(&prepared.tracks).enumerate();
        tracks
            .filter(|&(part, _)| boxes[kml_rows::track_box(prepared, part)])
            .map(|(_, (track, one))| (track, &*one.name))
            .collect()
    }

    /// Whether the box of the row of `origin` is on. A track with no row yet is shown.
    pub(crate) fn is_shown(&self, origin: TrackOrigin) -> bool {
        self.state(origin).is_none_or(|state| state.shown)
    }

    /// Hides the track of `origin`, as the box of its row does.
    #[cfg(all(test, debug_assertions))]
    pub(crate) fn hide(&mut self, origin: TrackOrigin) {
        if let Some(state) = self.state_mut(origin) {
            state.shown = false;
        }
    }

    /// Does what the user did with a row. `off`: the calculation of its track is off.
    fn apply(&mut self, origin: TrackOrigin, change: RowChange, off: bool) -> Option<LayerAction> {
        match change {
            RowChange::Show(on) => {
                if let Some(state) = self.state_mut(origin) {
                    state.shown = on;
                }
                // A box that is ticked starts the calculation. One that is unticked
                // only hides: the calculation goes on.
                return (on && off).then_some(LayerAction::StartCalculation);
            }
            RowChange::GoTo => {
                return Some(match origin {
                    TrackOrigin::File(number) if self.kml.contains_key(&number) => {
                        LayerAction::GoToKml(number, None)
                    }
                    _ => LayerAction::GoTo(origin),
                });
            }
            RowChange::Copy => return Some(LayerAction::Copy(origin)),
            RowChange::Colour(slot) => {
                // A look that is in use changes places with the first row that has it.
                let old = self.state(origin)?.look;
                let mut rows = self.rows.iter_mut();
                if let Some((_, state)) =
                    rows.find(|(_, state)| state.look == Some(Look::Slot(slot)))
                {
                    state.look = old;
                }
                self.state_mut(origin)?.look = Some(Look::Slot(slot));
            }
            RowChange::Remove => {
                if let TrackOrigin::File(number) = origin {
                    return Some(LayerAction::Remove(number));
                }
                if let TrackOrigin::Unweighted(id) = origin {
                    return Some(LayerAction::DropUnweighted(id));
                }
            }
            RowChange::Up => self.move_row(origin, -1),
            RowChange::Down => self.move_row(origin, 1),
        }
        None
    }

    /// The places of the rows on the screen that are of the same group as `origin`:
    /// the rows of its receiver, or the rows of the files. A track of a KML file is in
    /// no group: its row does not move.
    fn group(&self, origin: TrackOrigin) -> Vec<usize> {
        (0..self.rows.len())
            .filter(|&i| {
                let of = self.rows[i].0;
                let part = matches!(of, TrackOrigin::Part { .. });
                !part && of.receiver() == origin.receiver() && self.listed(of)
            })
            .collect()
    }

    /// Moves the row of `origin` by `step` places in its group; at an end it stays.
    fn move_row(&mut self, origin: TrackOrigin, step: isize) {
        let on_screen = self.group(origin);
        let Some(from) = on_screen.iter().position(|&i| self.rows[i].0 == origin) else {
            return;
        };
        if let Some(&to) = from
            .checked_add_signed(step)
            .and_then(|to| on_screen.get(to))
        {
            self.rows.swap(on_screen[from], to);
        }
    }

    /// The look of the row of `origin`, whose box says `shown`, at the place `place`
    /// of `group` rows.
    fn row_look(&self, origin: TrackOrigin, off: bool, dark: bool) -> Option<RowLook> {
        let row_state = self.state(origin)?;
        let look = row_state.look.unwrap_or(Look::Grey);
        let (mark, color) = look_style(look, dark);
        let group = self.group(origin);
        let place = group.iter().position(|&i| self.rows[i].0 == origin);
        Some(RowLook {
            mark,
            color,
            slot: match look {
                Look::Slot(slot) => Some(slot),
                Look::Grey => None,
            },
            on: row_state.shown && !off,
            off,
            has_point: false,
            file: false,
            removable: matches!(origin, TrackOrigin::Unweighted(_)),
            kml: false,
            part: false,
            bare: false,
            first: place == Some(0),
            last: place.is_some_and(|place| place + 1 == group.len()),
            told: self
                .numbers
                .as_ref()
                .and_then(|numbers| numbers.rows.get(&origin))
                .cloned(),
        })
    }

    /// Draws the rows of the receiver `id`. Returns what the user asks the program
    /// to do.
    pub(crate) fn receiver_rows(
        &mut self,
        ui: &mut egui::Ui,
        id: ReceiverId,
        tracks: &TrackStore,
        state: ListState<'_>,
    ) -> Option<LayerAction> {
        if !(state.listed || state.connected || !tracks.tracks().is_empty()) {
            return None;
        }
        let dark = ui.visuals().dark_mode;
        let group = self.group(TrackOrigin::Raw(id));
        let order: Vec<TrackOrigin> = group.iter().map(|&i| self.rows[i].0).collect();
        let states = self.states_of(id);
        let mut change = None;
        for origin in order {
            let track = tracks.tracks().iter().find(|t| t.origin() == origin);
            let spread = track.and_then(|t| self.spread_of(t));
            let Some(mut look) = self.row_look(origin, state.off(origin), dark) else {
                continue;
            };
            look.has_point = track.is_some();
            // Nothing of it will ever be shown, so it has no box.
            if state.recording && track.is_none() {
                look.bare = true;
                look.on = false;
            }
            let mut texts = row_of(origin, track, spread, state);
            if self.numbers.is_some() {
                compared(&mut texts, spread, look.told.as_ref());
            }
            if matches!(origin, TrackOrigin::Processed(_))
                && let Some(said) = states.own_processed()
            {
                texts.number = Some(said.text());
            }
            let chosen = ui.push_id(origin, |ui| row(ui, &texts, &look));
            if let Some(chosen) = chosen.inner {
                change = Some((origin, chosen));
            }
        }
        change.and_then(|(origin, chosen)| self.apply(origin, chosen, state.off(origin)))
    }

    /// What the numbers and the words of the rows of receivers mean. With the
    /// comparison on, the note on its numbers stands under the list of the files.
    pub(crate) fn notes(&self, ui: &mut egui::Ui) {
        if self.numbers.is_none() {
            ui.label(SPREAD_NOTE);
        }
        ui.label(WORDS_NOTE);
    }

    /// Draws the heading "Layers" with its button and the rows of the files.
    /// `receivers`: a receiver has rows. Returns what the user asks the program to do.
    pub(crate) fn show_files(
        &mut self,
        ui: &mut egui::Ui,
        files: &Files,
        receivers: bool,
    ) -> Option<LayerAction> {
        let mut asked = heading(ui, files);
        if files.rows().next().is_none() {
            ui.label(if receivers { NO_FILE_TEXT } else { EMPTY_TEXT });
            self.numbers_note(ui);
            return asked;
        }
        let dark = ui.visuals().dark_mode;
        let order: Vec<TrackOrigin> = self
            .rows
            .iter()
            .map(|&(origin, _)| origin)
            .filter(|origin| origin.receiver().is_none())
            .collect();
        let mut change = None;
        for origin in order {
            let TrackOrigin::File(number) = origin else {
                continue;
            };
            let Some(mut look) = self.row_look(origin, false, dark) else {
                continue;
            };
            look.file = true;
            let chosen = ui.push_id(origin, |ui| match files.kml_file(number) {
                Some(open) => {
                    let (chosen, action) = self.kml_rows(ui, open, &mut look);
                    asked = action.or(asked);
                    chosen
                }
                None => file_row(ui, files, number, &mut look),
            });
            if let Some(chosen) = chosen.inner {
                change = Some((origin, chosen));
            }
        }
        if let Some((origin, chosen)) = change {
            asked = self.apply(origin, chosen, false).or(asked);
        }
        self.numbers_note(ui);
        asked
    }

    /// What the numbers of the comparison are.
    fn numbers_note(&self, ui: &mut egui::Ui) {
        if let Some(numbers) = self.numbers.as_ref().filter(|n| !n.rows.is_empty()) {
            ui.label(&numbers.note);
        }
    }
}

impl LayerList {
    /// Draws the rows of a KML file and does what its boxes ask. Returns what is left
    /// for the list: a change of the file, and a place to show.
    fn kml_rows(
        &mut self,
        ui: &mut egui::Ui,
        open: &OpenKml,
        look: &mut RowLook,
    ) -> (Option<RowChange>, Option<LayerAction>) {
        let number = open.number();
        let dark = ui.visuals().dark_mode;
        let tracks: Vec<RowLook> = open
            .tracks()
            .iter()
            .filter_map(|track| {
                let mut one = self.row_look(track.origin(), false, dark)?;
                (one.part, one.has_point, one.on) = (true, true, look.on);
                Some(one)
            })
            .collect();
        let Some(boxes) = self.kml.get_mut(&number) else {
            return (None, None);
        };
        look.kml = true;
        // A box of a kind that the file does not hold has no shape to go to.
        look.has_point = (0..boxes.len())
            .filter(|&at| boxes[at])
            .any(|at| kml_rows::corners_of(open, at).next().is_some());
        // The menu of a track goes to it while its box and that of the file are on.
        let tracks: Vec<RowLook> = (0..)
            .zip(tracks)
            .map(|(part, mut one)| {
                one.on &= boxes[kml_rows::track_box(open.prepared(), part)];
                one
            })
            .collect();
        match kml_rows::show(ui, open, boxes, look, &tracks) {
            Some(Chosen::File(change)) => (Some(change), None),
            Some(Chosen::Boxes(which, on)) => {
                which.into_iter().for_each(|at| boxes[at] = on);
                (None, None)
            }
            Some(Chosen::GoTo(row)) => (None, Some(LayerAction::GoToKml(number, Some(row)))),
            Some(Chosen::Colour(part, slot)) => {
                if let Some(track) = open.tracks().get(part) {
                    self.apply(track.origin(), RowChange::Colour(slot), false);
                }
                (None, None)
            }
            None => (None, None),
        }
    }

    /// The open KML files whose box is on, in the order of the list, each with the
    /// shapes of its boxes that are on.
    pub(crate) fn kml_shown<'a>(&self, files: &'a Files) -> Vec<KmlShown<'a>> {
        self.rows
            .iter()
            .filter_map(|&(origin, state)| {
                let TrackOrigin::File(number) = origin else {
                    return None;
                };
                let open = files.kml_file(number).filter(|_| state.shown)?;
                let boxes = self.kml.get(&number)?;
                let on = (0..boxes.len()).filter(|&at| boxes[at]);
                let parts = on.flat_map(|at| kml_rows::shapes_of(open.prepared(), at));
                Some(KmlShown {
                    number,
                    name: open.name(),
                    boxes: boxes.clone(),
                    parts: parts.collect(),
                    tracks: self
                        .tracks_on(files, number)
                        .into_iter()
                        .map(|(track, _)| track)
                        .collect(),
                })
            })
            .collect()
    }

    /// The corners around what [`LayerAction::GoToKml`] shows; `None` when no box of
    /// it is on.
    pub(crate) fn kml_corners(
        &self,
        files: &Files,
        number: u64,
        row: Option<usize>,
    ) -> Option<[[f64; 3]; 2]> {
        let open = files.kml_file(number)?;
        let boxes = self.kml.get(&number)?;
        let which = match row {
            Some(row) => {
                let mut rows = kml_rows::rows(open.prepared(), boxes).into_iter();
                rows.nth(row)?.boxes
            }
            None => (0..boxes.len()).collect(),
        };
        let on = which.into_iter().filter(|&at| boxes[at]);
        around(on.flat_map(|at| kml_rows::corners_of(open, at)))
    }
}

/// The corners around all of `corners`.
pub(crate) fn around(corners: impl Iterator<Item = [[f64; 3]; 2]>) -> Option<[[f64; 3]; 2]> {
    corners.reduce(|[low, high], [a, b]| {
        [
            std::array::from_fn(|i| low[i].min(a[i])),
            std::array::from_fn(|i| high[i].max(b[i])),
        ]
    })
}

/// What the map shows of one KML file.
pub(crate) struct KmlShown<'a> {
    pub(crate) number: u64,
    pub(crate) name: &'a str,
    /// The state of each box of the file.
    pub(crate) boxes: Vec<bool>,
    /// The shapes of the boxes that are on: groups in their order, then tracks without
    /// times.
    pub(crate) parts: Vec<&'a Shapes>,
    /// The tracks with times whose boxes are on. The map draws them as tracks, and they
    /// belong to the file in its ring and its dot.
    pub(crate) tracks: Vec<&'a Track>,
}

impl KmlShown<'_> {
    /// Whether all that the file shows is one dot of a place.
    pub(crate) fn is_one_dot(&self) -> bool {
        self.tracks.is_empty() && shapes::is_one_dot(&self.parts)
    }
}

/// The heading of the list with the button that opens files, and below it what is said
/// when no dialog came.
fn heading(ui: &mut egui::Ui, files: &Files) -> Option<LayerAction> {
    let mut asked = None;
    ui.horizontal(|ui| {
        ui.heading(HEADING);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let button = egui::Button::new(OPEN_TEXT);
            if ui.add_enabled(!files.asking(), button).clicked() {
                asked = Some(LayerAction::OpenFiles);
            }
        });
    });
    if let Some(note) = files.note() {
        ui.label(egui::RichText::new(note).small());
    }
    asked
}

/// `name`, or its ends around [`CUT_MARK`] with as much of it as `fits` allows. A word
/// of [`TRACK_TAILS`] at the end stays whole: only what is before it is cut, and when
/// even the mark before it does not fit, the word is all that is left.
pub(crate) fn cut_middle(name: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(name) {
        return name.to_owned();
    }
    let parts = TRACK_TAILS
        .iter()
        .find_map(|&tail| Some((name.strip_suffix(tail)?, tail)));
    let Some((head, tail)) = parts else {
        return cut_any(name, fits);
    };
    let cut = cut_any(head, |text| fits(&format!("{text}{tail}")));
    let whole = format!("{cut}{tail}");
    if fits(&whole) {
        whole
    } else {
        tail.trim_start_matches(", ").to_owned()
    }
}

/// [`cut_middle`] of a text with no word to keep.
fn cut_any(name: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(name) {
        return name.to_owned();
    }
    let chars: Vec<char> = name.chars().collect();
    let kept = |count: usize| {
        let tail = count / 2;
        let head: String = chars[..count - tail].iter().collect();
        let tail: String = chars[chars.len() - tail..].iter().collect();
        format!("{head}{CUT_MARK}{tail}")
    };
    let (mut low, mut high) = (0, chars.len().saturating_sub(1));
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(&kept(middle)) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    kept(low)
}

/// The name of a file on a line of its own; the whole name shows on the pointer.
fn name_line(ui: &mut egui::Ui, name: &str, weak: bool) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = ui.available_width();
    let shown = cut_middle(name, |text| {
        let galley =
            ui.painter()
                .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::GRAY);
        galley.size().x <= width
    });
    let text = egui::RichText::new(&shown);
    let text = if weak { text.weak() } else { text };
    ui.add(egui::Label::new(text).selectable(false))
        .on_hover_text(name);
}

/// Draws the row of the file `number` and returns what the user did with it.
fn file_row(
    ui: &mut egui::Ui,
    files: &Files,
    number: u64,
    look: &mut RowLook,
) -> Option<RowChange> {
    let found = files.rows().find(|row| row.number() == number)?;
    match found {
        Row::Open(open) => {
            look.has_point = open.track().is_some();
            open_row(ui, open, look)
        }
        Row::Waiting { name, .. } => {
            name_line(ui, name, false);
            ui.horizontal(|ui| {
                ui.label(WAITING_FILE);
                ui.button(CANCEL_TEXT)
                    .clicked()
                    .then_some(RowChange::Remove)
            })
            .inner
        }
        Row::Reading {
            name, done, total, ..
        } => {
            name_line(ui, name, false);
            ui.horizontal(|ui| {
                let cancel = ui.button(CANCEL_TEXT).clicked();
                if total > 0 && done >= total {
                    ui.label(COMPUTING_FILE);
                } else {
                    let part = done as f32 / total.max(1) as f32;
                    ui.add(egui::ProgressBar::new(part).show_percentage());
                }
                cancel.then_some(RowChange::Remove)
            })
            .inner
        }
        // The list draws these rows itself.
        Row::Kml(_) => None,
        Row::Failed { name, text, .. } => {
            name_line(ui, name, false);
            ui.add(egui::Label::new(egui::RichText::new(text).small()).selectable(false));
            ui.button(REMOVE_TEXT)
                .clicked()
                .then_some(RowChange::Remove)
        }
    }
}

/// What a file says below its row.
fn file_notes(open: &OpenFile) -> Vec<String> {
    let file = open.file();
    let mut notes: Vec<String> = file.bad.text().into_iter().collect();
    notes.extend(file.note.iter().map(|note| format!("Header: {note}")));
    match &file.places {
        Places::FromBase(_) => notes.push(NO_PLACE_NOTE.to_owned()),
        Places::Earth {
            heights: Heights::Geoid,
            ..
        } => notes.push(GEOID_NOTE.to_owned()),
        Places::Earth { .. } => (),
    }
    notes
}

/// Draws the row of an open file: its name, then its box, mark, shares and menu, then
/// what there is to say about it.
fn open_row(ui: &mut egui::Ui, open: &OpenFile, look: &RowLook) -> Option<RowChange> {
    let mut change = None;
    let response = ui
        .vertical(|ui| {
            name_line(ui, open.name(), !look.on);
            ui.horizontal(|ui| {
                box_and_mark(ui, open.name(), look, &mut change);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    change = row_menu(ui, open.name(), look).or(change);
                    number_of(ui, look);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(row_label(open.kinds(), look.on).truncate());
                    });
                });
            });
            for note in file_notes(open) {
                let text = egui::RichText::new(note).small().weak();
                ui.add(egui::Label::new(text).selectable(false));
            }
        })
        .response;
    let response = response.interact(egui::Sense::click());
    if response.double_clicked() && look.on && look.has_point {
        change = Some(RowChange::GoTo);
    }
    let spread = open.file().spread_m.map(|spread| {
        format!(
            "95% of the points are at most a horizontal distance of {} away from the \
             mean place of the file.",
            distance_text(spread)
        )
    });
    let mut hover = spread.unwrap_or_default();
    if let Some(told) = &look.told {
        // The number takes room of the types, which the row then cuts.
        hover = hover_with(&told.hover, &hover_with(open.kinds(), &hover));
    }
    if !hover.is_empty() {
        response.on_hover_text(hover);
    }
    change
}

/// The number of the comparison of a row of a file.
fn number_of(ui: &mut egui::Ui, look: &RowLook) {
    if let Some(number) = look.told.as_ref().and_then(|told| told.number.as_deref()) {
        ui.add(row_label(number, look.on));
    }
}

/// How a row looks besides its texts.
struct RowLook {
    mark: Mark,
    color: egui::Color32,
    /// The slot of the look; `None` for the grey one.
    slot: Option<usize>,
    /// The box is on: the map shows the track.
    on: bool,
    has_point: bool,
    /// The calculation of the track is off.
    off: bool,
    /// The row of a file.
    file: bool,
    /// The row can be removed.
    removable: bool,
    /// The row of a KML file: it has no mark and no colour of its own.
    kml: bool,
    /// The row of a track of a KML file: its menu goes to it and changes its look.
    part: bool,
    /// The row has no box and no mark, only their room.
    bare: bool,
    first: bool,
    last: bool,
    /// What the comparison says of the track, while it is on.
    told: Option<Told>,
}

/// A text of a row, weak while its track is not shown.
fn row_label(text: &str, shown: bool) -> egui::Label {
    let text = egui::RichText::new(text);
    let text = if shown { text } else { text.weak() };
    egui::Label::new(text).selectable(false)
}

/// The room of a box and a mark, empty: what follows stands under the names of the rows.
pub(crate) fn blank_box_and_mark(ui: &mut egui::Ui) {
    let mut off = false;
    ui.add_visible(false, egui::Checkbox::without_text(&mut off));
    ui.allocate_exact_size(egui::Vec2::splat(2.0 * MARK_RADIUS), egui::Sense::hover());
}

/// Draws the box of the row `name` and its mark.
fn box_and_mark(ui: &mut egui::Ui, name: &str, look: &RowLook, change: &mut Option<RowChange>) {
    let mut on = look.on;
    if look.bare {
        blank_box_and_mark(ui);
        return;
    }
    let tick = ui.add(egui::Checkbox::without_text(&mut on));
    if tick.changed() {
        *change = Some(RowChange::Show(on));
    }
    let tick = if look.off {
        tick.on_hover_text(BOX_HOVER)
    } else {
        tick
    };
    let spoken = format!("Show {name}");
    tick.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &spoken));
    if look.kml {
        return;
    }
    let size = egui::Vec2::splat(2.0 * MARK_RADIUS);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    paint_mark(
        ui.painter(),
        rect.center(),
        MARK_RADIUS,
        look.mark,
        look.color,
    );
}

/// Draws one row of the receiver: the box, the mark, the name, the number and the menu.
/// Returns what the user did with it.
fn row(ui: &mut egui::Ui, texts: &RowTexts, look: &RowLook) -> Option<RowChange> {
    let mut change = None;
    let response = ui
        .vertical(|ui| {
            ui.horizontal(|ui| {
                box_and_mark(ui, texts.name, look, &mut change);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    change = row_menu(ui, texts.name, look).or(change);
                    if let Some(number) = &texts.number {
                        ui.add(row_label(number, look.on));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(row_label(texts.name, look.on).truncate());
                    });
                });
            });
            if let Some(note) = &texts.note {
                ui.add(egui::Label::new(egui::RichText::new(note).small()).selectable(false));
            }
        })
        .response;
    let response = response.interact(egui::Sense::click());
    if response.double_clicked() && look.on && look.has_point {
        change = Some(RowChange::GoTo);
    }
    if !texts.hover.is_empty() {
        response.on_hover_text(&texts.hover);
    }
    change
}

/// The menu of the row of the track `name`.
fn row_menu(ui: &mut egui::Ui, name: &str, look: &RowLook) -> Option<RowChange> {
    let mut change = None;
    let menu = ui.menu_button("...", |ui| {
        let item = |ui: &mut egui::Ui, enabled: bool, text: &str| {
            let clicked = ui.add_enabled(enabled, egui::Button::new(text)).clicked();
            if clicked {
                ui.close();
            }
            clicked
        };
        let go_to = ui.add_enabled(look.on && look.has_point, egui::Button::new("Go to"));
        let go_to = if look.file && !look.kml && !look.has_point {
            go_to.on_disabled_hover_text(NO_PLACE_HOVER)
        } else {
            go_to
        };
        if go_to.clicked() {
            ui.close();
            change = Some(RowChange::GoTo);
        }
        if !look.file && item(ui, look.has_point && !look.off, "Copy latitude, longitude") {
            change = Some(RowChange::Copy);
        }
        if !look.kml {
            ui.menu_button("Colour", |ui| {
                for (slot, choice) in SLOTS.iter().enumerate() {
                    if ui.radio(Some(slot) == look.slot, choice.name).clicked() {
                        change = Some(RowChange::Colour(slot));
                        ui.close();
                    }
                }
            });
        }
        if !look.part && item(ui, !look.first, "Move up") {
            change = Some(RowChange::Up);
        }
        if !look.part && item(ui, !look.last, "Move down") {
            change = Some(RowChange::Down);
        }
        if (look.file || look.removable) && item(ui, true, REMOVE_TEXT) {
            change = Some(RowChange::Remove);
        }
    });
    let spoken = format!("Menu of {name}");
    menu.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &spoken));
    change
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::LIVE_POINTS_MAX;
    use rtklib2_core::consts::RE_WGS84;
    use rtklib2_core::time::Time;

    use crate::open::tests::{opened, settle, stored};

    fn push(store: &mut TrackStore, y: f64, kind: SolutionKind, time: Option<Time>) {
        let point = TrackPoint::new(time, [RE_WGS84, y, 0.0], kind);
        store.push(TrackOrigin::RAW, point, Instant::now());
    }

    fn texts_of(store: &TrackStore) -> RowTexts {
        row_texts(&store.tracks()[0], None)
    }

    #[test]
    fn a_row_of_one_point_without_a_time() {
        let mut store = TrackStore::default();
        push(&mut store, 0.0, SolutionKind::Single, None);
        let texts = texts_of(&store);
        assert_eq!(texts.name, "Raw");
        assert_eq!(texts.number, None);
        assert_eq!(texts.note, None);
        assert_eq!(texts.hover, "1 point\nsingle 1");
    }

    // 388,818 s of week 2399 is Thursday 2026-01-01 12:00:18 GPST. Points without a time
    // do not count for the first and the last time.
    #[test]
    fn a_row_tells_the_times_and_the_kinds_in_order() {
        let time = |tow| Some(Time::from_gps_week(2399, tow).expect("a time"));
        let mut store = TrackStore::default();
        push(&mut store, 0.0, SolutionKind::Single, None);
        push(&mut store, 0.0, SolutionKind::Single, time(388_818.0));
        push(&mut store, 0.0, SolutionKind::Corrected, time(388_878.0));
        push(&mut store, 0.0, SolutionKind::Fix, None);
        let texts = row_texts(&store.tracks()[0], Some(1.314));
        assert_eq!(texts.number.as_deref(), Some("1.31 m"));
        assert_eq!(
            texts.hover,
            "4 points\n2026/01/01 12:00:18 to 2026/01/01 12:01:18 GPST\n\
             fix 1, corrected 1, single 2"
        );
    }

    // 1,000,001 points: one block of 256 left.
    #[test]
    fn a_row_tells_that_old_points_left() {
        let mut store = TrackStore::default();
        for _ in 0..=LIVE_POINTS_MAX {
            push(&mut store, 0.0, SolutionKind::Float, None);
        }
        let texts = texts_of(&store);
        assert_eq!(texts.note.as_deref(), Some("oldest points removed"));
        assert_eq!(
            texts.hover,
            "999745 points\nfloat 999745\n256 oldest points removed, limit 1000000 points"
        );
    }

    // 3,000 points and then room for 1,000: eight blocks of 256 leave. When the room
    // grows again, the track holds far fewer points than its limit.
    #[test]
    fn the_hover_text_names_the_limit_only_while_it_holds_the_track_back() {
        let mut store = TrackStore::default();
        for _ in 0..3_000 {
            push(&mut store, 0.0, SolutionKind::Float, None);
        }
        store.limit_to(1_000);
        let removed = |store: &TrackStore| {
            let hover = texts_of(store).hover;
            hover.lines().last().expect("lines").to_owned()
        };
        assert_eq!(
            removed(&store),
            "2048 oldest points removed, limit 1000 points"
        );
        store.limit_to(1_000_000);
        assert_eq!(removed(&store), "2048 oldest points removed");
    }

    /// A state with a port open and the calculation on.
    fn connected(spp: &SppModel) -> ListState<'_> {
        ListState {
            connected: true,
            listed: true,
            recording: false,
            calculating: true,
            spp,
        }
    }

    /// A point `y` metres along the second axis, one of a base when `base`.
    fn push_point(store: &mut TrackStore, y: f64, base: bool) {
        let point = TrackPoint::new(None, [RE_WGS84, y, 0.0], SolutionKind::Other);
        store.push(TrackOrigin::RAW, point.with_base(base), Instant::now());
    }

    /// The number and the second line of the row of the receiver with these points.
    fn raw_row(list: &mut LayerList, store: &TrackStore) -> RowTexts {
        let track = &store.tracks()[0];
        let spread = list.spread(track, false, false, Instant::now());
        row_of(
            TrackOrigin::RAW,
            Some(track),
            spread,
            connected(&SppModel::new()),
        )
    }

    #[test]
    fn a_row_of_a_base_point_says_so_and_has_no_spread() {
        let mut store = TrackStore::default();
        for y in [0.0, 1.0, -1.0] {
            push_point(&mut store, y, true);
        }
        let mut list = LayerList::default();
        let texts = raw_row(&mut list, &store);
        assert!(list.spreads[0].is_none());
        assert_eq!(texts.number.as_deref(), Some("base point"));
        assert_eq!(
            texts.note.as_deref(),
            Some("stored in the receiver, not measured")
        );
        assert!(
            texts.hover.starts_with(
                "The receiver is in base mode: it holds a fixed point and computes only the \
                 time (fix type \"time only\").\nThe position that the receiver"
            ),
            "{}",
            texts.hover
        );
        let files = Files::default();
        let shown = list.shown(&store, &files, true, true);
        assert_eq!(shown[0].name, "Receiver 1, base point");
    }

    // Three points of a base, then two measured points 2 m apart and 10 m away: their
    // 95% distance from their mean is 1 m. A base point after them takes the number
    // away.
    #[test]
    fn base_points_never_count_in_a_spread() {
        let mut store = TrackStore::default();
        for _ in 0..3 {
            push_point(&mut store, 0.0, true);
        }
        for y in [9.0, 11.0] {
            push_point(&mut store, y, false);
        }
        let mut list = LayerList::default();
        assert_eq!(raw_row(&mut list, &store).number.as_deref(), Some("1.00 m"));
        push_point(&mut store, 0.0, true);
        let texts = raw_row(&mut list, &store);
        assert_eq!(texts.number.as_deref(), Some("base point"));
    }

    #[test]
    fn a_base_point_stays_named_under_a_number_of_the_comparison() {
        let mut store = TrackStore::default();
        push_point(&mut store, 0.0, true);
        for number in ["0.96 m", "reference"] {
            let mut texts = raw_row(&mut LayerList::default(), &store);
            let told = Told {
                number: Some(number.to_owned()),
                hover: String::new(),
            };
            compared(&mut texts, None, Some(&told));
            assert_eq!(texts.number.as_deref(), Some(number));
            assert_eq!(
                texts.note.as_deref(),
                Some("base point, stored in the receiver, not measured")
            );
        }
    }

    // What the row of rtklib2 says before and after its first solution.
    #[test]
    fn the_row_of_rtklib2_says_what_it_waits_for() {
        use crate::live_spp::tests::{failed, solved, started, update};
        use rtklib2_core::Error;
        use rtklib2_core::sat::System;

        let row = |spp: &SppModel, track: Option<&Track>, spread| {
            let texts = row_of(TrackOrigin::PROCESSED, track, spread, connected(spp));
            (texts.number.unwrap_or_default(), texts.note)
        };
        let waits = |note: &str| ("waiting".to_owned(), Some(note.to_owned()));
        let at = Instant::now();
        let error = || failed(1.0, Error::TooFewSatellites { used: 3 });
        let mut spp = started();
        assert_eq!(row(&spp, None, None), waits("for raw measurements"));
        for (error, note) in [
            (Error::NoBaseObservations, "for base data"),
            (Error::BasePositionUnknown, "for the position of the base"),
        ] {
            spp.on_update(update(1, vec![failed(1.0, error)], at));
            assert_eq!(row(&spp, None, None), waits(note));
        }
        // Base data that are too old, before the first solution, with and without
        // orbits.
        let old = || failed(1.0, Error::AgeOfDifferential { age: 31.0 });
        spp.on_update(update(1, vec![old()], at));
        assert_eq!(row(&spp, None, None), waits("for base data"));
        let mut old_with_orbits = update(1, vec![old()], at);
        old_with_orbits.store.systems = vec![(System::Galileo, 4)];
        spp.on_update(old_with_orbits);
        assert_eq!(row(&spp, None, None), waits("for base data"));
        // No common satellite is no wait for orbits. The row has no note here: it draws
        // the words "no solution" of `position::PositionState` in place of this one.
        for error in [
            Error::NoCommonSatellites,
            Error::TooFewDoubleDifferences { count: 3 },
        ] {
            let mut none = update(1, vec![failed(1.0, error)], at);
            none.store.systems = vec![(System::Galileo, 4)];
            spp.on_update(none);
            assert_eq!(spp.state(true, true), SppState::NoBaseSolution);
            assert_eq!(row(&spp, None, None), ("waiting".to_owned(), None));
        }
        spp.on_update(update(1, vec![error()], at));
        assert_eq!(
            row(&spp, None, None),
            waits("for satellite orbits, about a minute")
        );
        let mut with_orbits = update(1, vec![error()], at);
        with_orbits.store.systems = vec![(System::Galileo, 4)];
        spp.on_update(with_orbits.clone());
        assert_eq!(row(&spp, None, None), waits("satellite orbits so far: 4"));
        let mut solved_update = with_orbits.clone();
        solved_update.events = vec![solved(2.0, [RE_WGS84, 0.0, 0.0])];
        spp.on_update(solved_update);
        spp.on_update(with_orbits);
        let mut store = TrackStore::default();
        for y in [1.0, -1.0] {
            push_point(&mut store, y, false);
        }
        let track = Some(&store.tracks()[0]);
        assert_eq!(row(&spp, track, Some(1.0)), ("1.00 m".to_owned(), None));
        let off = row_of(
            TrackOrigin::PROCESSED,
            None,
            None,
            ListState {
                connected: false,
                calculating: false,
                ..connected(&spp)
            },
        );
        assert_eq!(off.number.as_deref(), Some("off"));
        let before = row_of(
            TrackOrigin::PROCESSED,
            None,
            None,
            ListState {
                connected: false,
                ..connected(&SppModel::new())
            },
        );
        assert_eq!(before.note.as_deref(), Some("starts with Connect"));
        let error = rtklib2_core::ephemeris::LiveNavigationError::InvalidTime;
        let stop = rtklib2_stream::session::SessionEvent::Stopped { error };
        spp.on_update(update(1, vec![stop], at));
        let stopped = (
            "stopped".to_owned(),
            Some("reason in view rtklib2".to_owned()),
        );
        assert_eq!(row(&spp, None, None), stopped);
    }

    // Sixteen rows are due at once: each frame calculates one, and each row once. Then
    // the row that became due first goes first.
    #[test]
    fn one_frame_calculates_one_spread_and_the_longest_wait_goes_first() {
        let now = Instant::now();
        let mut list = LayerList::default();
        let mut stores: Vec<TrackStore> = (0..8).map(|_| TrackStore::default()).collect();
        let mut receivers = crate::receivers::Receivers::new();
        while receivers.len() < 8 {
            receivers.add_selected();
        }
        let ids: Vec<ReceiverId> = receivers.iter().map(|one| one.id()).collect();
        let add = |store: &mut TrackStore, origin| {
            let made = TrackPoint::new(None, [RE_WGS84, 1.0, 0.0], SolutionKind::Single);
            store.push(origin, made, now);
        };
        for (store, &id) in stores.iter_mut().zip(&ids) {
            add(store, TrackOrigin::Raw(id));
            add(store, TrackOrigin::Processed(id));
        }
        let frame = |list: &mut LayerList, stores: &[TrackStore], number| {
            let all = stores.iter().map(|store| (store, false));
            list.update_spreads(all, false, now, number)
        };
        for number in 1..=16 {
            let more = frame(&mut list, &stores, number);
            assert_eq!(list.calculated.len(), number as usize);
            assert_eq!(more, number < 16, "{number}");
            // The same frame again calculates nothing.
            frame(&mut list, &stores, number);
            assert_eq!(list.calculated.len(), number as usize);
        }
        let done: BTreeSet<TrackOrigin> = list.calculated.iter().copied().collect();
        assert_eq!(done.len(), 16);
        // The last raw row grows first, then the first one.
        add(&mut stores[7], TrackOrigin::Raw(ids[7]));
        add(&mut stores[6], TrackOrigin::Raw(ids[6]));
        frame(&mut list, &stores, 17);
        assert_eq!(list.calculated.last(), Some(&TrackOrigin::Raw(ids[6])));
        add(&mut stores[0], TrackOrigin::Raw(ids[0]));
        frame(&mut list, &stores, 18);
        assert_eq!(list.calculated.last(), Some(&TrackOrigin::Raw(ids[7])));
    }

    /// The spread that the list shows `ms` after `base`.
    fn spread_at(
        list: &mut LayerList,
        store: &TrackStore,
        connected: bool,
        base: Instant,
        ms: u64,
    ) -> Option<f64> {
        let now = base + Duration::from_millis(ms);
        let value = list.spread(&store.tracks()[0], connected, false, now);
        value.map(|m| (m * 1000.0).round() / 1000.0)
    }

    // Two points 1 m from their mean, then two more 10 m from it: the 95% distance goes
    // from 1 m to 10 m.
    #[test]
    fn the_spread_of_a_growing_track_is_calculated_once_a_second() {
        let base = Instant::now();
        let mut store = TrackStore::default();
        let mut list = LayerList::default();
        push(&mut store, 1.0, SolutionKind::Single, None);
        assert_eq!(spread_at(&mut list, &store, true, base, 0), None);
        // The first value comes at once.
        push(&mut store, -1.0, SolutionKind::Single, None);
        assert_eq!(spread_at(&mut list, &store, true, base, 10), Some(1.0));
        push(&mut store, 10.0, SolutionKind::Single, None);
        push(&mut store, -10.0, SolutionKind::Single, None);
        assert_eq!(spread_at(&mut list, &store, true, base, 510), Some(1.0));
        assert_eq!(spread_at(&mut list, &store, true, base, 1010), Some(10.0));
    }

    #[test]
    fn the_spread_is_new_at_once_without_a_connection_and_for_a_new_track() {
        let base = Instant::now();
        let mut store = TrackStore::default();
        let mut list = LayerList::default();
        for y in [1.0, -1.0] {
            push(&mut store, y, SolutionKind::Single, None);
        }
        assert_eq!(spread_at(&mut list, &store, true, base, 0), Some(1.0));
        for y in [10.0, -10.0] {
            push(&mut store, y, SolutionKind::Single, None);
        }
        assert_eq!(spread_at(&mut list, &store, false, base, 1), Some(10.0));
        let mut new = TrackStore::default();
        for y in [2.0, -2.0] {
            push(&mut new, y, SolutionKind::Single, None);
        }
        assert_eq!(spread_at(&mut list, &new, true, base, 2), Some(2.0));
    }

    // A new store has a new track of the same origin, with more points than the old one.
    #[test]
    fn the_spread_of_a_new_track_of_the_same_origin_comes_at_once() {
        let base = Instant::now();
        let mut list = LayerList::default();
        let track_of = |count: u8, metres: f64| {
            let mut store = TrackStore::default();
            for i in 0..count {
                let y = if i % 2 == 0 { metres } else { -metres };
                push(&mut store, y, SolutionKind::Single, None);
            }
            store
        };
        let old = track_of(4, 1.0);
        assert_eq!(spread_at(&mut list, &old, true, base, 0), Some(1.0));
        let new = track_of(10, 3.0);
        assert_eq!(spread_at(&mut list, &new, true, base, 100), Some(3.0));
    }

    // 100,001 points are two steps of 100,000, so the next value comes after 2 s.
    #[test]
    fn a_long_track_waits_longer_for_its_next_spread() {
        let base = Instant::now();
        let mut store = TrackStore::default();
        let mut list = LayerList::default();
        for _ in 0..=SPREAD_STEP_POINTS {
            push(&mut store, 0.0, SolutionKind::Single, None);
        }
        let revision_at = |list: &mut LayerList, store: &TrackStore, ms| {
            spread_at(list, store, true, base, ms);
            list.spreads[0].map(|spread| spread.revision)
        };
        assert_eq!(revision_at(&mut list, &store, 0), Some(100_001));
        push(&mut store, 0.0, SolutionKind::Single, None);
        assert_eq!(revision_at(&mut list, &store, 1_500), Some(100_001));
        assert_eq!(revision_at(&mut list, &store, 2_000), Some(100_002));
    }

    // A long track keeps its number while the user is busy with the pointer, and gets
    // the new one in the first frame without input. A short or a new track does not
    // wait.
    #[test]
    fn a_long_track_waits_for_its_spread_while_the_user_is_busy() {
        let base = Instant::now();
        let fill = |store: &mut TrackStore, count: usize| {
            for _ in 0..count {
                push(store, 0.0, SolutionKind::Single, None);
            }
        };
        let revision = |list: &mut LayerList, store: &TrackStore, busy, ms| {
            let now = base + Duration::from_millis(ms);
            list.spread(&store.tracks()[0], true, busy, now);
            list.spreads[0].map(|spread| spread.revision)
        };
        let mut store = TrackStore::default();
        let mut list = LayerList::default();
        fill(&mut store, SPREAD_STEP_POINTS + 1);
        assert_eq!(revision(&mut list, &store, false, 0), Some(100_001));
        fill(&mut store, 1);
        assert_eq!(revision(&mut list, &store, true, 2_000), Some(100_001));
        assert_eq!(revision(&mut list, &store, false, 2_000), Some(100_002));

        let mut store = TrackStore::default();
        fill(&mut store, SPREAD_STEP_POINTS - 1);
        assert_eq!(revision(&mut list, &store, true, 3_000), Some(99_999));
        fill(&mut store, 1);
        assert_eq!(revision(&mut list, &store, true, 4_000), Some(100_000));

        let mut store = TrackStore::default();
        fill(&mut store, SPREAD_STEP_POINTS + 2);
        assert_eq!(revision(&mut list, &store, true, 4_001), Some(100_002));
    }

    /// The names and marks of the tracks that the map gets, from the top.
    fn looks(list: &LayerList, store: &TrackStore) -> Vec<(String, Mark)> {
        shown_looks(list, store, &Files::default())
    }

    // A taken look is swapped, a move swaps the rows, a hidden track leaves the map.
    #[test]
    fn the_rows_swap_their_looks_and_places_and_hide() {
        let mut store = TrackStore::default();
        for origin in [TrackOrigin::RAW, TrackOrigin::PROCESSED] {
            let point = TrackPoint::new(None, [RE_WGS84, 0.0, 0.0], SolutionKind::Single);
            store.push(origin, point, Instant::now());
        }
        let receiver = |mark| ("Receiver 1, raw".to_owned(), mark);
        let rtklib2 = |mark| ("Receiver 1, processed".to_owned(), mark);
        let mut list = LayerList::default();
        list.sync(&Files::default(), true);
        assert_eq!(
            looks(&list, &store),
            [receiver(Mark::Circle), rtklib2(Mark::Diamond)]
        );
        list.apply(TrackOrigin::RAW, RowChange::Colour(1), false);
        assert_eq!(
            looks(&list, &store),
            [receiver(Mark::Diamond), rtklib2(Mark::Circle)]
        );
        list.apply(TrackOrigin::RAW, RowChange::Colour(5), false);
        assert_eq!(
            looks(&list, &store),
            [receiver(Mark::Cross), rtklib2(Mark::Circle)]
        );
        list.apply(TrackOrigin::PROCESSED, RowChange::Up, false);
        assert_eq!(
            looks(&list, &store),
            [rtklib2(Mark::Circle), receiver(Mark::Cross)]
        );
        list.apply(TrackOrigin::PROCESSED, RowChange::Down, false);
        list.apply(TrackOrigin::RAW, RowChange::Show(false), false);
        assert_eq!(looks(&list, &store), [rtklib2(Mark::Circle)]);
        assert_eq!(
            list.apply(TrackOrigin::RAW, RowChange::GoTo, false),
            Some(LayerAction::GoTo(TrackOrigin::RAW))
        );
    }

    fn receiver_tracks() -> TrackStore {
        let mut store = TrackStore::default();
        for origin in [TrackOrigin::RAW, TrackOrigin::PROCESSED] {
            let point = TrackPoint::new(None, [RE_WGS84, 0.0, 0.0], SolutionKind::Single);
            store.push(origin, point, Instant::now());
        }
        store
    }

    /// Seven stored files; the last one is the first file twice.
    const SEVEN: [&str; 7] = [
        "rtk_gps_age",
        "rtk_gps_ar_cont",
        "rtk_multi_ar_cont",
        "spp_multi_str1",
        "rtk_gps_kin",
        "pos_form_geoid",
        "rtk_gps_age",
    ];

    /// The name and the mark of each shown track, from the top.
    fn shown_looks(list: &LayerList, store: &TrackStore, files: &Files) -> Vec<(String, Mark)> {
        let shown = list.shown(store, files, true, true);
        shown.iter().map(|s| (s.name.to_owned(), s.mark)).collect()
    }

    fn marks(list: &LayerList, store: &TrackStore, files: &Files) -> Vec<Mark> {
        let shown = shown_looks(list, store, files);
        shown.into_iter().map(|(_, mark)| mark).collect()
    }

    const SIX: [Mark; 6] = [
        Mark::Circle,
        Mark::Diamond,
        Mark::TriangleUp,
        Mark::Square,
        Mark::TriangleDown,
        Mark::Cross,
    ];

    #[test]
    fn the_rows_of_a_second_receiver_take_the_next_two_looks() {
        let first = ReceiverId::FIRST;
        let second = ReceiverId::SECOND;
        let mut list = LayerList::default();
        list.add_receiver(second);
        let looks: Vec<_> = list
            .rows
            .iter()
            .map(|&(of, state)| (of, state.look))
            .collect();
        let slot = |slot| Some(Look::Slot(slot));
        let expected = [
            (TrackOrigin::Raw(first), slot(0)),
            (TrackOrigin::Processed(first), slot(1)),
            (TrackOrigin::Raw(second), slot(2)),
            (TrackOrigin::Processed(second), slot(3)),
        ];
        assert_eq!(looks, expected);
    }

    // Six looks, then grey. A removed file gives its look to the next one, and the other
    // files keep theirs.
    #[test]
    fn a_file_takes_the_first_free_look_and_keeps_it() {
        let (mut files, store) = (opened(&SEVEN), TrackStore::default());
        let mut list = LayerList::default();
        list.sync(&files, false);
        let grey = [Mark::Circle];
        assert_eq!(marks(&list, &store, &files), [&SIX[..], &grey].concat());
        let colors: Vec<_> = list
            .shown(&store, &files, true, true)
            .iter()
            .map(|s| s.color)
            .collect();
        assert_eq!(colors[6], egui::Color32::GRAY);
        assert!(
            colors[..6]
                .iter()
                .all(|&color| color != egui::Color32::GRAY)
        );

        let third = files.rows().nth(2).expect("a third row").number();
        files.stop(third);
        files.add(vec![stored("rtk_gps_mask")]);
        settle(&mut files, &egui::Context::default());
        list.sync(&files, false);
        let marks = marks(&list, &store, &files);
        let new = [Mark::TriangleUp];
        let expected = [&SIX[..2], &SIX[3..], &[Mark::Circle], &new].concat();
        assert_eq!(marks, expected);
    }

    // The rows of the receiver come to the screen after the files took their looks: they
    // take free ones, and the files keep theirs. A move, a taken look and a hidden box
    // act on the rows of both kinds.
    #[test]
    fn the_rows_of_the_receiver_and_of_files_move_and_swap_together() {
        let (files, store) = (opened(&SEVEN[..2]), receiver_tracks());
        let mut list = LayerList::default();
        list.sync(&files, false);
        list.sync(&files, true);
        let names = ["rtk_gps_age.pos", "rtk_gps_ar_cont.pos"];
        let [first, second] = names.map(str::to_owned);
        let row = |name: &str, mark| (name.to_owned(), mark);
        let raw = |mark| row("Receiver 1, raw", mark);
        let processed = |mark| row("Receiver 1, processed", mark);
        let start = [
            raw(Mark::TriangleUp),
            processed(Mark::Square),
            row(&first, Mark::Circle),
            row(&second, Mark::Diamond),
        ];
        assert_eq!(shown_looks(&list, &store, &files), start);

        let numbers: Vec<u64> = files.rows().map(|row| row.number()).collect();
        let [a, b] = [numbers[0], numbers[1]].map(TrackOrigin::File);
        list.apply(a, RowChange::Up, false);
        list.apply(b, RowChange::Colour(2), false);
        list.apply(TrackOrigin::PROCESSED, RowChange::Show(false), false);
        assert_eq!(
            shown_looks(&list, &store, &files),
            [
                raw(Mark::Diamond),
                row(&first, Mark::Circle),
                row(&second, Mark::TriangleUp),
            ]
        );
        list.apply(a, RowChange::Down, false);
        list.apply(TrackOrigin::RAW, RowChange::Down, false);
        list.apply(b, RowChange::Down, false);
        list.apply(TrackOrigin::RAW, RowChange::Up, false);
        assert_eq!(
            shown_looks(&list, &store, &files),
            [
                raw(Mark::Diamond),
                row(&first, Mark::Circle),
                row(&second, Mark::TriangleUp),
            ]
        );
        let plotted: Vec<_> = list
            .plot_files(&files, true)
            .iter()
            .map(|plotted| (plotted.file.name().to_owned(), plotted.mark))
            .collect();
        assert_eq!(
            plotted,
            [row(&first, Mark::Circle), row(&second, Mark::TriangleUp)]
        );
    }

    // A width of 11 letters keeps the first 4 and the last 4 around the mark.
    #[test]
    fn a_name_that_is_too_wide_is_cut_in_its_middle() {
        let fits = |text: &str| text.chars().count() <= 11;
        for (name, shown) in [
            ("short.pos", "short.pos"),
            ("abcdefghijkl.pos", "abcd....pos"),
            ("0123456789ab", "0123...89ab"),
        ] {
            assert_eq!(cut_middle(name, fits), shown, "{name}");
        }
        assert_eq!(cut_middle("abcdef", |_| false), CUT_MARK);
    }

    // The row without the weight takes a free look, but never the mark of a row beside
    // it: grey rows have the mark of the first slot.
    #[test]
    fn the_row_without_the_weight_has_its_own_mark() {
        let id = ReceiverId::FIRST;
        for (raw, processed, expected) in [
            (Look::Slot(0), Look::Slot(1), 2),
            (Look::Grey, Look::Grey, 1),
            (Look::Grey, Look::Slot(1), 2),
        ] {
            let mut list = LayerList::default();
            list.listed.insert(id);
            for (origin, look) in [TrackOrigin::Raw(id), TrackOrigin::Processed(id)]
                .into_iter()
                .zip([raw, processed])
            {
                list.state_mut(origin).expect("a row").look = Some(look);
            }
            list.note_unweighted(id, true);
            let origin = TrackOrigin::Unweighted(id);
            let look = list.state(origin).and_then(|state| state.look);
            assert_eq!(look, Some(Look::Slot(expected)), "{raw:?} {processed:?}");
            assert_eq!(
                list.apply(origin, RowChange::Remove, false),
                Some(LayerAction::DropUnweighted(id))
            );
            list.note_unweighted(id, false);
            assert!(list.state(origin).is_none());
        }
    }
}
