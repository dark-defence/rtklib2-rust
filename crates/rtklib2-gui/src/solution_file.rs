//! A `.pos` solution file read into points, values and spread. It has no drawing code. The
//! program keeps the name of the file only, never its path, and positions go into no
//! text, log or file name.

use std::cell::Cell;
use std::cmp::Ordering;
use std::fs::File;
use std::io::{self, BufRead, Read};
use std::path::{Component, Path};
use std::sync::Arc;

use rtklib2_core::coord::{EcefPosition, Geodetic, geodetic_to_ecef};
use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::pos::{PosPosition, PosReader, PosRecord};

use crate::compare;
use crate::estimate::Estimate;
use crate::job::Progress;
use crate::track::{Points, SolutionKind, TrackPoint};

#[cfg(test)]
mod tests;

/// The most points of all open files together: eight days of 5 points a second.
pub(crate) const POINTS_MAX: usize = 4_000_000;

/// The bad lines after which a file with no point is given up (start value, `untested`).
const BAD_LINES_MAX: usize = 1_000;

/// The line numbers that the text about bad lines names.
const BAD_LINES_NAMED: usize = 5;

/// A place on Earth is farther than this from the middle of the Earth (m): the poles are
/// 6,356,752 m away and the deepest sea floor lies 11 km below the surface.
const EARTH_NEAREST_M: f64 = 6_300_000.0;

/// Digits between two commas of a written number.
const DIGIT_GROUP: usize = 3;

const REASON_NOT_ON_EARTH: &str = "position is not near the Earth";
const REASON_OTHER_FORM: &str = "position has another form than the first one";

/// End of the line of a time mark that has no position: the events file of `rnx2rtkp` has
/// such lines. RTKLIB-EX value.
pub(crate) const NO_POSITION_MARK: &[u8] = b"Q=0, Time mark is not valid";

/// The blanks and line end bytes that may follow [`NO_POSITION_MARK`].
const MARK_BLANKS_MAX: usize = 8;

/// The text for a file that holds no point.
pub(crate) const NO_LINES_TEXT: &str = "No solution lines.";

/// The name of a row for a path that has none.
const NO_NAME: &str = "(no name)";

/// The text for a file whose lines that were not read are all such time marks.
const MARKS_ONLY_TEXT: &str = "The file holds time marks with no position, and no solution.";

/// The most points that may be open, and the points that are.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub(crate) points: usize,
    pub(crate) open: usize,
}

impl Limits {
    /// The limit of the program, with `open` points open.
    #[cfg(test)]
    pub(crate) fn of_program(open: usize) -> Limits {
        Limits {
            points: POINTS_MAX,
            open,
        }
    }

    /// What is said of a file that would pass the limit.
    pub(crate) fn too_many(self) -> Failure {
        message(format!(
            "Too many points: the limit for all open files is {}.",
            grouped(self.points)
        ))
    }
}

/// The lines that were not read.
#[derive(Debug, Default)]
pub(crate) struct BadLines {
    pub(crate) count: usize,
    /// The numbers of the first ones.
    pub(crate) first: Vec<usize>,
    /// Why the first one was not read.
    reason: &'static str,
}

impl BadLines {
    fn add(&mut self, line: usize, reason: &'static str) {
        if self.count == 0 {
            self.reason = reason;
        }
        if self.first.len() < BAD_LINES_NAMED {
            self.first.push(line);
        }
        self.count += 1;
    }

    /// What to say about them; `None` when every line was read.
    pub(crate) fn text(&self) -> Option<String> {
        let numbers: Vec<String> = self.first.iter().map(usize::to_string).collect();
        match self.count {
            0 => None,
            1 => Some(format!("1 line not read: line {}", numbers.join(", "))),
            count => Some(format!(
                "{} lines not read, first: lines {}",
                grouped(count),
                numbers.join(", ")
            )),
        }
    }
}

/// `number` with a comma before each group of three digits.
pub(crate) fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(DIGIT_GROUP) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Why a file was not read.
#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    /// The owner told the work to stop: there is nothing to say.
    Cancelled,
    /// The text for the user. It holds no path and no content of a line.
    Message(String),
}

pub(crate) fn message(text: impl Into<String>) -> Failure {
    Failure::Message(text.into())
}

/// The text of a failed look at the file or of a failed read. A cancelled read fails too,
/// and then there is nothing to say.
pub(crate) fn unreadable(error: &io::Error, progress: &Progress) -> Failure {
    if progress.is_cancelled() {
        Failure::Cancelled
    } else {
        message(format!("Cannot read the file: {error}"))
    }
}

/// What the heights of the points are measured from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Heights {
    Ellipsoid,
    Geoid,
}

/// East, north and up (m) from a base station that the file does not name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LocalPoint {
    pub(crate) time: Time,
    pub(crate) vector: [f64; 3],
    pub(crate) kind: SolutionKind,
}

/// Where the points of a file are.
#[derive(Clone, Debug)]
pub(crate) enum Places {
    /// Places on Earth. With [`Heights::Geoid`] the positions are not exact in height.
    Earth {
        points: Arc<Points>,
        heights: Heights,
    },
    /// Vectors from a base station that the file does not name.
    FromBase(Arc<Vec<LocalPoint>>),
}

impl Places {
    /// The number of points.
    pub(crate) fn len(&self) -> usize {
        match self {
            Places::Earth { points, .. } => points.len(),
            Places::FromBase(points) => points.len(),
        }
    }

    /// The points of each kind, in the order of [`SolutionKind::ALL`].
    pub(crate) fn kind_counts(&self) -> [usize; SolutionKind::ALL.len()] {
        match self {
            Places::Earth { points, .. } => SolutionKind::ALL.map(|kind| points.count(kind)),
            Places::FromBase(points) => {
                SolutionKind::ALL.map(|kind| points.iter().filter(|p| p.kind == kind).count())
            }
        }
    }

    /// The times of the points, in their order.
    pub(crate) fn times(&self) -> Box<dyn Iterator<Item = Time> + '_> {
        match self {
            // Every point of a file has a time.
            Places::Earth { points, .. } => Box::new(points.points().filter_map(TrackPoint::time)),
            Places::FromBase(points) => Box::new(points.iter().map(|point| point.time)),
        }
    }
}

/// The other values of a point. NaN: the file does not have it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Values {
    pub(crate) satellites: f32,
    pub(crate) age_s: f32,
    pub(crate) ratio: f32,
}

impl Values {
    /// No value at all.
    pub(crate) const NONE: Values = Values {
        satellites: f32::NAN,
        age_s: f32::NAN,
        ratio: f32::NAN,
    };

    fn of(record: &PosRecord) -> Values {
        Values {
            satellites: record.satellites.map_or(f32::NAN, |n| n as f32),
            age_s: record.age.map_or(f32::NAN, |age| age as f32),
            ratio: record.ratio.map_or(f32::NAN, |ratio| ratio as f32),
        }
    }
}

/// One solution file: its points in the order of their time, and the values of each.
#[derive(Debug)]
pub(crate) struct SolutionFile {
    /// The name of the file, without its folder.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the list has a name of its own")
    )]
    pub(crate) name: String,
    pub(crate) places: Places,
    /// One for each point, in the same order.
    pub(crate) values: Vec<Values>,
    /// The base station, when the file names it.
    pub(crate) base: Option<EcefPosition>,
    /// The median time step (s); `None` for fewer than two points.
    pub(crate) step_s: Option<f64>,
    /// [`compare::horizontal_95`] of places on Earth.
    pub(crate) spread_m: Option<f64>,
    pub(crate) bad: BadLines,
    /// The first part of the header that could not be read; no point is lost by it.
    pub(crate) note: Option<String>,
}

/// The place of a record, and which form it has.
#[derive(Clone, Copy, Debug)]
enum Place {
    Earth([f64; 3], Heights),
    FromBase([f64; 3]),
}

impl Place {
    /// Whether the numbers can be a position: finite, and near the surface of the Earth or
    /// above it.
    fn is_possible(&self) -> bool {
        match self {
            Place::Earth(ecef, _) => {
                let distance = ecef.iter().map(|v| v * v).sum::<f64>().sqrt();
                distance.is_finite() && distance >= EARTH_NEAREST_M
            }
            Place::FromBase(vector) => vector.iter().all(|v| v.is_finite()),
        }
    }
}

/// The place of a position; a height above the geoid is used as the ellipsoidal one.
fn place(position: &PosPosition) -> Place {
    match (position.to_ecef(), *position) {
        (Some(ecef), _) => Place::Earth(ecef.into_array(), Heights::Ellipsoid),
        (
            None,
            PosPosition::AboveGeoid {
                latitude_rad,
                longitude_rad,
                height_m,
            },
        ) => {
            let place = Geodetic::from_raw([latitude_rad, longitude_rad, height_m]);
            Place::Earth(geodetic_to_ecef(&place).into_array(), Heights::Geoid)
        }
        (None, PosPosition::Baseline { vector, .. }) => Place::FromBase(vector.into_array()),
        // The other forms always have a place.
        (None, _) => Place::FromBase([f64::NAN; 3]),
    }
}

/// The points that are read, before they are a file.
struct Collected {
    places: Option<Places>,
    values: Vec<Values>,
    last: Option<Time>,
    sorted: bool,
}

impl Collected {
    /// Adds a point; `false` when its form is not that of the first one.
    fn push(
        &mut self,
        place: Place,
        time: Time,
        kind: SolutionKind,
        estimate: Estimate,
        values: Values,
    ) -> bool {
        let places = self.places.get_or_insert_with(|| match place {
            Place::Earth(_, heights) => Places::Earth {
                points: Arc::default(),
                heights,
            },
            Place::FromBase(_) => Places::FromBase(Arc::default()),
        });
        match (places, place) {
            (Places::Earth { points, heights }, Place::Earth(ecef, of)) if *heights == of => {
                let point = TrackPoint::new(Some(time), ecef, kind).with_estimate(estimate);
                Arc::make_mut(points).push(point);
            }
            (Places::FromBase(points), Place::FromBase(vector)) => {
                Arc::make_mut(points).push(LocalPoint { time, vector, kind });
            }
            _ => return false,
        }
        self.sorted &= self.last.is_none_or(|last| time >= last);
        self.last = Some(time);
        self.values.push(values);
        true
    }

    /// Puts the points in the order of their time; points of one time keep their order.
    fn sort(&mut self) {
        let Some(places) = self.places.as_mut().filter(|_| !self.sorted) else {
            return;
        };
        let by_time = |a: Time, b: Time| a.partial_cmp(&b).unwrap_or(Ordering::Equal);
        match places {
            Places::Earth { points, .. } => {
                let mut all: Vec<(TrackPoint, Values)> = points
                    .points()
                    .copied()
                    .zip(self.values.iter().copied())
                    .collect();
                all.sort_by(|a, b| {
                    a.0.time()
                        .partial_cmp(&b.0.time())
                        .unwrap_or(Ordering::Equal)
                });
                let mut sorted = Points::default();
                self.values.clear();
                for (point, values) in all {
                    sorted.push(point);
                    self.values.push(values);
                }
                *points = Arc::new(sorted);
            }
            Places::FromBase(points) => {
                let points = Arc::make_mut(points);
                let mut all: Vec<(LocalPoint, Values)> =
                    points.drain(..).zip(self.values.drain(..)).collect();
                all.sort_by(|a, b| by_time(a.0.time, b.0.time));
                (*points, self.values) = all.into_iter().unzip();
            }
        }
    }
}

/// The median of the time steps (s), of an even number the smaller middle one.
pub(crate) fn median_step(times: impl Iterator<Item = Time>) -> Option<f64> {
    let times: Vec<Time> = times.collect();
    let mut steps: Vec<f64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    compare::rank_value(&mut steps, 1, 2)
}

/// Counts the lines that the reader took, to name the line of a record, and those of them
/// that are time marks with no position.
struct LineCount<'a, R> {
    inner: R,
    lines: &'a Cell<usize>,
    marks: &'a Cell<usize>,
    /// The last bytes of the line that is taken.
    tail: Vec<u8>,
}

impl<R: BufRead> Read for LineCount<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let taken = self.inner.fill_buf()?.read(out)?;
        self.consume(taken);
        Ok(taken)
    }
}

impl<R: BufRead> BufRead for LineCount<'_, R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.inner.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        let kept = NO_POSITION_MARK.len() + MARK_BLANKS_MAX;
        // The bytes are still in the buffer, so this reads nothing.
        if let Ok(chunk) = self.inner.fill_buf() {
            let taken = &chunk[..amount.min(chunk.len())];
            for piece in taken.split_inclusive(|&b| b == b'\n') {
                let from = piece.len().saturating_sub(kept);
                self.tail.extend_from_slice(&piece[from..]);
                self.tail.drain(..self.tail.len().saturating_sub(kept));
                if piece.ends_with(b"\n") {
                    self.lines.set(self.lines.get() + 1);
                    if self.tail.trim_ascii_end().ends_with(NO_POSITION_MARK) {
                        self.marks.set(self.marks.get() + 1);
                    }
                    self.tail.clear();
                }
            }
        }
        self.inner.consume(amount);
    }
}

/// Counts the bytes of a file for [`Progress`], and fails when the work shall stop.
pub(crate) struct Counting<'a, R> {
    pub(crate) inner: R,
    pub(crate) progress: &'a Progress,
}

impl<R: Read> Read for Counting<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.progress.is_cancelled() {
            return Err(io::Error::other("stopped"));
        }
        let read = self.inner.read(out)?;
        self.progress.add_done(read as u64);
        Ok(read)
    }
}

/// The name of the file at `path`, without its folder. A path that ends in `.` or `..`
/// gives that part, and one with no part to show gives [`NO_NAME`].
pub(crate) fn file_name(path: &Path) -> String {
    let last = path.file_name().or(match path.components().next_back() {
        Some(part @ (Component::CurDir | Component::ParentDir)) => Some(part.as_os_str()),
        _ => None,
    });
    last.map_or_else(
        || NO_NAME.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Opens the file at `path` for a reader, when it is a regular one, and tells `progress`
/// its size.
pub(crate) fn regular_file(path: &Path, progress: &Progress) -> Result<File, Failure> {
    let failed = |error: io::Error| unreadable(&error, progress);
    let metadata = std::fs::metadata(path).map_err(failed)?;
    if !metadata.is_file() {
        return Err(message("Not a regular file."));
    }
    progress.set_total(metadata.len());
    File::open(path).map_err(failed)
}

/// Reads the `.pos` file at `path`. The path goes into no text of the result.
#[cfg(test)]
pub(crate) fn open(
    path: &Path,
    limits: Limits,
    progress: &Progress,
) -> Result<SolutionFile, Failure> {
    let file = regular_file(path, progress)?;
    let input = io::BufReader::new(Counting {
        inner: file,
        progress,
    });
    read(file_name(path), input, limits, progress)
}

/// Reads the `.pos` text `input` of the file `name`.
pub(crate) fn read(
    name: String,
    input: impl BufRead,
    limits: Limits,
    progress: &Progress,
) -> Result<SolutionFile, Failure> {
    let failed = |error: Error| match error {
        Error::Io(error) => unreadable(&error, progress),
        other => message(format!("Cannot read the file: {other}")),
    };
    let (lines, marks) = (Cell::new(0), Cell::new(0));
    let counted = LineCount {
        inner: input,
        lines: &lines,
        marks: &marks,
        tail: Vec::new(),
    };
    let mut reader = PosReader::new(counted).map_err(failed)?;
    let mut base = reader.base_position();
    let mut collected = Collected {
        places: None,
        values: Vec::new(),
        last: None,
        sorted: true,
    };
    let mut bad = BadLines::default();
    let mut note = None;
    while let Some(item) = reader.next() {
        if progress.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        match item {
            Ok(record) => {
                let place = place(&record.position);
                if !place.is_possible() {
                    bad.add(lines.get(), REASON_NOT_ON_EARTH);
                } else {
                    let kind = record
                        .status()
                        .map_or(SolutionKind::Other, SolutionKind::of);
                    let values = Values::of(&record);
                    let estimate = match place {
                        Place::Earth(ecef, _) => {
                            Estimate::of_line(&record.position, ecef, record.deviations)
                        }
                        Place::FromBase(_) => Estimate::None,
                    };
                    if !collected.push(place, record.time, kind, estimate, values) {
                        bad.add(lines.get(), REASON_OTHER_FORM);
                    }
                    if collected.values.len() + limits.open > limits.points {
                        return Err(limits.too_many());
                    }
                }
            }
            Err(Error::Record { line, reason }) => bad.add(line, reason),
            Err(Error::Header { line, reason }) => {
                note.get_or_insert_with(|| format!("Line {line}: {reason}"));
            }
            Err(error) => return Err(failed(error)),
        }
        if base.is_none() {
            base = reader.base_position();
        }
        if bad.count >= BAD_LINES_MAX && collected.values.is_empty() {
            break;
        }
    }
    collected.sort();
    let Some(mut places) = collected.places else {
        return Err(match bad.first.first() {
            Some(_) if marks.get() == bad.count => message(MARKS_ONLY_TEXT),
            Some(line) => message(format!("Not a solution file. Line {line}: {}", bad.reason)),
            None => message(NO_LINES_TEXT),
        });
    };
    let spread_m = match &places {
        Places::Earth { points, .. } => {
            let ecef: Vec<[f64; 3]> = points.points().map(TrackPoint::ecef).collect();
            compare::horizontal_95(&ecef)
        }
        Places::FromBase(_) => None,
    };
    // The points of a file have the usual step of all their times.
    let step_s = median_step(places.times());
    if let Places::Earth { points, .. } = &mut places {
        Arc::make_mut(points).set_step(step_s);
    }
    Ok(SolutionFile {
        name,
        step_s,
        places,
        values: collected.values,
        base,
        spread_m,
        bad,
        note,
    })
}
