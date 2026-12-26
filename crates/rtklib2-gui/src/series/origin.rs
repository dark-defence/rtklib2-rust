//! East, north and up of the points of a file about an origin that the user picks: its
//! own mean, the mean, an end or the straight line of a reference file, the base station,
//! or the known point. It changes no reference frame and has no drawing code.

use rtklib2_core::coord::{EcefPosition, Geodetic, ecef_to_geodetic};
use rtklib2_core::time::Time;

use crate::compare;
use crate::history::GeoPoint;
use crate::job::Progress;
use crate::solution_file::{Heights, Places, SolutionFile};
use crate::track::TrackPoint;

#[cfg(test)]
mod tests;

/// The points after which the work looks whether it shall stop.
const CANCEL_STEP: usize = 4_096;

/// What an origin needs from one file. The points are shared with the thread that reads
/// them.
#[derive(Clone)]
pub(crate) struct Input {
    pub(crate) places: Places,
    /// The base station, when the file names it.
    pub(crate) base: Option<EcefPosition>,
}

impl Input {
    /// The input of `file`.
    pub(crate) fn of(file: &SolutionFile) -> Input {
        Input {
            places: file.places.clone(),
            base: file.base,
        }
    }
}

/// A place that the user gave: latitude and longitude in degrees and the height above
/// the ellipsoid in m, when it is known. It has no `Debug`: it goes into no text.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct TypedPlace {
    pub(crate) latitude_deg: f64,
    pub(crate) longitude_deg: f64,
    pub(crate) height_m: Option<f64>,
}

impl TypedPlace {
    /// East, north and up of the position `at` (ECEF, m) from this place. Without a
    /// height of the place the height of `at` stands for it, so that East and North
    /// hold; Up is then of no use and the caller shows none.
    pub(crate) fn difference(&self, at: &[f64; 3]) -> compare::Difference {
        let height_m = self
            .height_m
            .unwrap_or_else(|| ecef_to_geodetic(&EcefPosition::from_raw(*at)).height_m());
        let place = GeoPoint {
            lat_deg: self.latitude_deg,
            lon_deg: self.longitude_deg,
            height_m,
        };
        compare::difference(at, place)
    }
}

/// What positions are relative to.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Origin {
    /// Each file about the mean of its own points.
    EachMean,
    /// The mean of the reference file.
    ReferenceMean,
    /// The first point of the reference file.
    FirstPoint,
    /// The last point of the reference file.
    LastPoint,
    /// The least squares straight line of the reference file over time.
    Line,
    /// The base station that the header of the reference file names.
    BaseStation,
    /// The known point of the program; `None` while there is none.
    Typed(Option<TypedPlace>),
}

/// What keeps Up out of a result: heights above the geoid, or a place without one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoUp {
    File,
    Reference,
    /// The known point has no height.
    Point,
}

/// Why a file has nothing about an origin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Missing {
    /// The file, the reference or both name no base station, so their place is unknown.
    Unplaced { file: bool, reference: bool },
    /// The reference file names no base station.
    NoBaseStation,
    /// There is no known point.
    Untyped,
}

/// East, north and up of each point of a file about an origin (m); Up is NaN when there
/// is none.
pub(crate) enum About {
    Offsets {
        values: [Vec<f64>; 3],
        no_up: Option<NoUp>,
    },
    Nothing(Missing),
}

/// The least squares straight line through positions over time, all with the same weight.
pub(crate) struct Line {
    start: Time,
    /// Mean of the times from `start` (s).
    middle: f64,
    mean: [f64; 3],
    /// Metres for each second.
    slope: [f64; 3],
}

impl Line {
    /// The line of `points`, which are read twice; `None` for no point. One point, or all
    /// at one time, give slope 0.
    pub(crate) fn fit<I>(points: impl Fn() -> I) -> Option<Line>
    where
        I: Iterator<Item = (Time, [f64; 3])>,
    {
        let (start, first) = points().next()?;
        // Differences to the first point keep the digits of positions of 6e6 m.
        let (mut n, mut times, mut sum) = (0_usize, 0.0, [0.0; 3]);
        for (time, place) in points() {
            n += 1;
            times += time - start;
            for axis in 0..3 {
                sum[axis] += place[axis] - first[axis];
            }
        }
        let middle = times / n as f64;
        let mean: [f64; 3] = std::array::from_fn(|axis| first[axis] + sum[axis] / n as f64);
        let (mut square, mut product) = (0.0, [0.0; 3]);
        for (time, place) in points() {
            let dt = time - start - middle;
            square += dt * dt;
            for axis in 0..3 {
                product[axis] += dt * (place[axis] - mean[axis]);
            }
        }
        let slope = product.map(|p| if square > 0.0 { p / square } else { 0.0 });
        Some(Line {
            start,
            middle,
            mean,
            slope,
        })
    }

    /// The position of the line at `time`.
    pub(crate) fn at(&self, time: Time) -> [f64; 3] {
        let dt = time - self.start - self.middle;
        std::array::from_fn(|axis| self.mean[axis] + self.slope[axis] * dt)
    }
}

/// The origin in the form that the points are taken about.
enum Frame {
    Place([f64; 3], Geodetic),
    Line(Line),
    Vector([f64; 3]),
    VectorLine(Line),
    /// The known point, about which each position is taken by itself.
    Known(TypedPlace),
}

impl Frame {
    fn place(ecef: [f64; 3]) -> Frame {
        Frame::Place(ecef, ecef_to_geodetic(&EcefPosition::from_raw(ecef)))
    }

    /// East, north and up of a point at `at` (ECEF m, or a vector from a base station) of
    /// the time `time`.
    fn offset(&self, time: Time, at: [f64; 3]) -> [f64; 3] {
        let less = |other: [f64; 3]| std::array::from_fn(|axis| at[axis] - other[axis]);
        match self {
            Frame::Place(origin, geodetic) => compare::enu_offset(&at, origin, geodetic),
            Frame::Line(line) => {
                let origin = line.at(time);
                let geodetic = ecef_to_geodetic(&EcefPosition::from_raw(origin));
                compare::enu_offset(&at, &origin, &geodetic)
            }
            Frame::Vector(origin) => less(*origin),
            Frame::VectorLine(line) => less(line.at(time)),
            Frame::Known(place) => {
                let found = place.difference(&at);
                [found.east, found.north, found.up]
            }
        }
    }
}

/// The times and positions of the points of a file, in their order.
pub(super) fn positions(places: &Places) -> Box<dyn Iterator<Item = (Time, [f64; 3])> + '_> {
    match places {
        // Every point of a file has a time.
        Places::Earth { points, .. } => Box::new(
            points
                .points()
                .filter_map(|p| Some((TrackPoint::time(p)?, p.ecef()))),
        ),
        Places::FromBase(points) => Box::new(points.iter().map(|p| (p.time, p.vector))),
    }
}

/// The mean position of the points; `None` for no point.
fn mean_of(places: &Places) -> Option<[f64; 3]> {
    let all: Vec<[f64; 3]> = positions(places).map(|(_, at)| at).collect();
    compare::statistics(&all).map(|statistics| statistics.mean)
}

/// The frame of `origin` for `file`, with the file that keeps Up out. `same` says that
/// `file` is the reference file.
fn frame_of(
    origin: Origin,
    file: &Input,
    reference: &Input,
    same: bool,
) -> Result<(Frame, Option<NoUp>), Missing> {
    let reference_local = matches!(reference.places, Places::FromBase(_));
    let file_local = matches!(file.places, Places::FromBase(_));
    let lost = |reference| Missing::Unplaced {
        file: file_local,
        reference,
    };
    let heights = |input: &Input| match input.places {
        Places::Earth { heights, .. } => heights,
        Places::FromBase(_) => Heights::Ellipsoid,
    };
    // An origin from the header or from the user is a height above the ellipsoid.
    let no_up_from_ellipsoid = (heights(file) == Heights::Geoid).then_some(NoUp::File);
    let of_reference = || match (heights(file), heights(reference)) {
        (a, b) if a == b => None,
        (Heights::Geoid, _) => Some(NoUp::File),
        _ => Some(NoUp::Reference),
    };
    let own = |input: &Input| {
        let mean = mean_of(&input.places).unwrap_or([f64::NAN; 3]);
        match input.places {
            Places::Earth { .. } => Frame::place(mean),
            Places::FromBase(_) => Frame::Vector(mean),
        }
    };
    match origin {
        Origin::EachMean => Ok((own(file), None)),
        Origin::Typed(_) if file_local => Err(lost(false)),
        Origin::Typed(None) => Err(Missing::Untyped),
        Origin::Typed(Some(typed)) => {
            let no_height = typed.height_m.is_none().then_some(NoUp::Point);
            Ok((Frame::Known(typed), no_up_from_ellipsoid.or(no_height)))
        }
        Origin::BaseStation if reference_local && same => Ok((Frame::Vector([0.0; 3]), None)),
        Origin::BaseStation if reference_local => Err(lost(true)),
        Origin::BaseStation => match reference.base {
            None => Err(Missing::NoBaseStation),
            Some(_) if file_local => Err(lost(false)),
            Some(base) => Ok((Frame::place(base.into_array()), no_up_from_ellipsoid)),
        },
        _ if reference_local && !same => Err(lost(true)),
        _ if !reference_local && file_local => Err(lost(false)),
        _ => {
            let at = |point: Option<(Time, [f64; 3])>| {
                point.map_or([f64::NAN; 3], |(_, position)| position)
            };
            let frame = match origin {
                Origin::Line => match Line::fit(|| positions(&reference.places)) {
                    Some(line) if reference_local => Frame::VectorLine(line),
                    Some(line) => Frame::Line(line),
                    None => own(reference),
                },
                Origin::FirstPoint | Origin::LastPoint => {
                    let point = if origin == Origin::FirstPoint {
                        positions(&reference.places).next()
                    } else {
                        positions(&reference.places).last()
                    };
                    if reference_local {
                        Frame::Vector(at(point))
                    } else {
                        Frame::place(at(point))
                    }
                }
                // The mean of the reference file; the other origins have their own arms.
                _ => own(reference),
            };
            Ok((frame, of_reference()))
        }
    }
}

/// East, north and up of the points of `file` about `origin`, taken from `reference`; the
/// result is not complete when `progress` says to stop.
pub(crate) fn about(
    origin: Origin,
    file: &Input,
    reference: &Input,
    same: bool,
    progress: &Progress,
) -> About {
    let (frame, no_up) = match frame_of(origin, file, reference, same) {
        Ok(found) => found,
        Err(missing) => return About::Nothing(missing),
    };
    let mut values: [Vec<f64>; 3] = Default::default();
    for (i, (time, at)) in positions(&file.places).enumerate() {
        if i % CANCEL_STEP == 0 && progress.is_cancelled() {
            break;
        }
        let mut offset = frame.offset(time, at);
        if no_up.is_some() {
            offset[2] = f64::NAN;
        }
        for (column, value) in values.iter_mut().zip(offset) {
            column.push(value);
        }
    }
    About::Offsets { values, no_up }
}
