//! A `.pos` solution file read into points, values and spread. It has no drawing code. The
//! program keeps the name of the file only, never its path, and positions go into no
//! text, log or file name.

use std::cmp::Ordering;
use std::io::BufRead;

use rtklib2_core::coord::{EcefPosition, Geodetic, geodetic_to_ecef};
use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::pos::{PosPosition, PosReader, PosRecord};

use crate::compare;
use crate::job::Progress;
use crate::track::{Points, SolutionKind, TrackPoint};

#[cfg(test)]
mod tests;

/// Why a file was not read.
#[derive(Debug, PartialEq)]
pub(crate) enum Failure {
    /// The owner told the work to stop: there is nothing to say.
    Cancelled,
    /// The text for the user. It holds no path and no content of a line.
    Message(String),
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
#[derive(Debug)]
pub(crate) enum Places {
    /// Places on Earth. With [`Heights::Geoid`] the positions are not exact in height.
    Earth { points: Points, heights: Heights },
    /// Vectors from a base station that the file does not name.
    FromBase(Vec<LocalPoint>),
}

impl Places {
    /// The number of points.
    pub(crate) fn len(&self) -> usize {
        match self {
            Places::Earth { points, .. } => points.len(),
            Places::FromBase(points) => points.len(),
        }
    }

    /// The times of the points, in their order.
    fn times(&self) -> Box<dyn Iterator<Item = Time> + '_> {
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
}

/// The place of a record, and which form it has.
#[derive(Clone, Copy, Debug)]
enum Place {
    Earth([f64; 3], Heights),
    FromBase([f64; 3]),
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
    fn push(&mut self, place: Place, time: Time, kind: SolutionKind, values: Values) -> bool {
        let places = self.places.get_or_insert_with(|| match place {
            Place::Earth(_, heights) => Places::Earth {
                points: Points::default(),
                heights,
            },
            Place::FromBase(_) => Places::FromBase(Vec::new()),
        });
        match (places, place) {
            (Places::Earth { points, heights }, Place::Earth(ecef, of)) if *heights == of => {
                points.push(TrackPoint::new(Some(time), ecef, kind));
            }
            (Places::FromBase(points), Place::FromBase(vector)) => {
                points.push(LocalPoint { time, vector, kind });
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
                *points = Points::default();
                self.values.clear();
                for (point, values) in all {
                    points.push(point);
                    self.values.push(values);
                }
            }
            Places::FromBase(points) => {
                let mut all: Vec<(LocalPoint, Values)> =
                    points.drain(..).zip(self.values.drain(..)).collect();
                all.sort_by(|a, b| by_time(a.0.time, b.0.time));
                (*points, self.values) = all.into_iter().unzip();
            }
        }
    }
}

/// The median of the time steps (s), of an even number the smaller middle one.
fn median_step(times: impl Iterator<Item = Time>) -> Option<f64> {
    let times: Vec<Time> = times.collect();
    let mut steps: Vec<f64> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
    let middle = steps.len().checked_sub(1)? / 2;
    let (_, step, _) = steps.select_nth_unstable_by(middle, f64::total_cmp);
    Some(*step)
}

/// Reads the `.pos` text `input` of the file `name`.
pub(crate) fn read(
    name: String,
    input: impl BufRead,
    progress: &Progress,
) -> Result<SolutionFile, Failure> {
    let failed = |error: Error| Failure::Message(format!("Cannot read the file: {error}"));
    let mut reader = PosReader::new(input).map_err(failed)?;
    let mut base = reader.base_position();
    let mut collected = Collected {
        places: None,
        values: Vec::new(),
        last: None,
        sorted: true,
    };
    while let Some(item) = reader.next() {
        if progress.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        match item {
            Ok(record) => {
                let kind = record
                    .status()
                    .map_or(SolutionKind::Other, SolutionKind::of);
                let values = Values::of(&record);
                collected.push(place(&record.position), record.time, kind, values);
            }
            Err(error @ Error::Io(_)) => return Err(failed(error)),
            Err(_) => {}
        }
        if base.is_none() {
            base = reader.base_position();
        }
    }
    collected.sort();
    let Some(places) = collected.places else {
        return Err(Failure::Message("No solution lines.".to_owned()));
    };
    let spread_m = match &places {
        Places::Earth { points, .. } => {
            let ecef: Vec<[f64; 3]> = points.points().map(TrackPoint::ecef).collect();
            compare::horizontal_95(&ecef)
        }
        Places::FromBase(_) => None,
    };
    Ok(SolutionFile {
        name,
        step_s: median_step(places.times()),
        places,
        values: collected.values,
        base,
        spread_m,
    })
}
