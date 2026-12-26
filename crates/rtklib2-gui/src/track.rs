//! Tracks: every position of the receiver and of rtklib2 of a connection, and the
//! points of each open solution file, kept in blocks. It has no drawing code. A position
//! is drawn only: it goes into no status text, log or file name.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use rtklib2_core::coord::{EcefPosition, Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_core::spp::SolutionStatus;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::ubx::nav::{CarrierSolution, FixType, NavPvt};
use rtklib2_stream::session::SessionEvent;

use crate::cursor::{Epochs, Near, same_time_s};
use crate::estimate::Estimate;
use crate::history::GeoPoint;
use crate::live_spp::SppUpdate;
use crate::receivers::ReceiverId;
use crate::solution_file::median_step;

#[cfg(test)]
mod search_tests;

/// Points of one block. Old points leave a track one whole block at a time.
pub(crate) const BLOCK_POINTS: usize = 256;

/// The newest time steps that give the usual step of a track that grows (start value,
/// `untested`).
const STEPS_COUNTED: usize = 1_000;

/// The most points of a track (start value, `untested`): almost 28 hours at 10 points a
/// second.
pub(crate) const LIVE_POINTS_MAX: usize = 1_000_000;

/// The most points of all live tracks together (start value, `untested`): about 384 MB
/// at 96 bytes a point.
pub(crate) const LIVE_POINTS_ALL: usize = 4_000_000;

/// The most points of each live track when `tracks` of them share `all` points.
pub(crate) fn live_limit(all: usize, tracks: usize) -> usize {
    LIVE_POINTS_MAX.min(all / tracks.max(1))
}

/// Where the points of a track come from. The list shows the receiver first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum TrackOrigin {
    /// The position that this receiver sends.
    Raw(ReceiverId),
    /// The position that rtklib2 computes from the measurements of this receiver.
    Processed(ReceiverId),
    /// The same from a recording, without the weight by signal strength.
    Unweighted(ReceiverId),
    /// The solution file with this number. The track is not in a [`TrackStore`].
    File(u64),
    /// A track with times of a KML file: the number of the file and the place of the
    /// track among its tracks. The track is not in a [`TrackStore`].
    Part { file: u64, part: u32 },
}

impl TrackOrigin {
    /// The receiver of the position; `None` for a track of a file.
    pub(crate) fn receiver(self) -> Option<ReceiverId> {
        match self {
            TrackOrigin::Raw(id) | TrackOrigin::Processed(id) | TrackOrigin::Unweighted(id) => {
                Some(id)
            }
            TrackOrigin::File(_) | TrackOrigin::Part { .. } => None,
        }
    }
}

/// The two origins of the first receiver.
#[cfg(test)]
impl TrackOrigin {
    pub(crate) const RAW: TrackOrigin = TrackOrigin::Raw(ReceiverId::FIRST);
    pub(crate) const PROCESSED: TrackOrigin = TrackOrigin::Processed(ReceiverId::FIRST);
}

/// The kind of the solution of a point, in the order of the lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SolutionKind {
    /// Fixed carrier phase ambiguities.
    Fix,
    /// Float carrier phase ambiguities.
    Float,
    /// Code solution with corrections.
    Corrected,
    /// Single point solution.
    Single,
    /// No position fix of these kinds.
    Other,
}

impl SolutionKind {
    /// Every kind, in the order of the lists.
    pub(crate) const ALL: [SolutionKind; 5] = [
        SolutionKind::Fix,
        SolutionKind::Float,
        SolutionKind::Corrected,
        SolutionKind::Single,
        SolutionKind::Other,
    ];

    /// The kind of a solution with `status`.
    pub(crate) fn of(status: SolutionStatus) -> SolutionKind {
        match status {
            SolutionStatus::Fix => SolutionKind::Fix,
            SolutionStatus::Float => SolutionKind::Float,
            SolutionStatus::Single => SolutionKind::Single,
            SolutionStatus::Sbas | SolutionStatus::Dgps | SolutionStatus::Ppp => {
                SolutionKind::Corrected
            }
            // `SolutionStatus` is `#[non_exhaustive]`.
            _ => SolutionKind::Other,
        }
    }
}

/// The number that the next track gets. It counts for the whole program, so that no two
/// tracks of one run ever have the same number.
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// One position of a track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TrackPoint {
    time: Option<Time>,
    ecef: [f64; 3],
    ground: [f64; 3],
    kind: SolutionKind,
    base: bool,
    estimate: Estimate,
}

impl TrackPoint {
    /// The point at `ecef` (m) with its time and the kind of its solution.
    pub(crate) fn new(time: Option<Time>, ecef: [f64; 3], kind: SolutionKind) -> TrackPoint {
        let place = ecef_to_geodetic(&EcefPosition::from_raw(ecef));
        let flat = Geodetic::from_raw([place.latitude_rad(), place.longitude_rad(), 0.0]);
        TrackPoint {
            time,
            ecef,
            ground: geodetic_to_ecef(&flat).into_array(),
            kind,
            base: false,
            estimate: Estimate::None,
        }
    }

    /// The point with what its source says about its error.
    pub(crate) fn with_estimate(mut self, estimate: Estimate) -> TrackPoint {
        self.estimate = estimate;
        self
    }

    /// What the source of the point says about its error.
    pub(crate) fn estimate(&self) -> Estimate {
        self.estimate
    }

    /// The point as one that the receiver holds as a base, when `base` is true.
    pub(crate) fn with_base(mut self, base: bool) -> TrackPoint {
        self.base = base;
        self
    }

    /// True for a point that the receiver holds as a base and does not measure. A
    /// receiver in time mode is a stationary base station in a fixed position and
    /// estimates only the time (integration manual of the ZED-F9P, UBX-18010802 R12,
    /// 3.1.5.5), and its NAV-PVT then has `fixType` 5, "time only fix" (UBX-22008968
    /// R01, 3.15.13).
    pub(crate) fn is_base(&self) -> bool {
        self.base
    }

    /// The kind of the solution of the point.
    pub(crate) fn kind(&self) -> SolutionKind {
        self.kind
    }

    /// Time in GPST; `None` when the source gave no valid date.
    pub(crate) fn time(&self) -> Option<Time> {
        self.time
    }

    /// Position in ECEF (m).
    pub(crate) fn ecef(&self) -> [f64; 3] {
        self.ecef
    }

    /// The point of the ellipsoid at the latitude and longitude of the position (ECEF,
    /// m). The map draws this one: a point at the height of an antenna would lie above
    /// the eye of a near view.
    pub(crate) fn ground(&self) -> [f64; 3] {
        self.ground
    }
}

/// The points of one block, the box of their ground points and the times that they span.
#[derive(Debug)]
pub(crate) struct Block {
    points: Vec<TrackPoint>,
    low: [f64; 3],
    high: [f64; 3],
    /// The earliest and the latest time of the points; `None` when none has a time.
    times: Option<[Time; 2]>,
}

/// The copy has room for a full block, as the block that it copies.
impl Clone for Block {
    fn clone(&self) -> Block {
        let mut points = Vec::with_capacity(BLOCK_POINTS);
        points.extend_from_slice(&self.points);
        Block { points, ..*self }
    }
}

impl Block {
    fn new(point: TrackPoint) -> Block {
        let mut points = Vec::with_capacity(BLOCK_POINTS);
        points.push(point);
        Block {
            points,
            low: point.ground,
            high: point.ground,
            times: point.time.map(|time| [time; 2]),
        }
    }

    fn push(&mut self, point: TrackPoint) {
        for (i, v) in point.ground.into_iter().enumerate() {
            self.low[i] = self.low[i].min(v);
            self.high[i] = self.high[i].max(v);
        }
        if let Some(time) = point.time {
            let [first, last] = self.times.unwrap_or([time; 2]);
            let earlier = if time - first < 0.0 { time } else { first };
            let later = if time - last > 0.0 { time } else { last };
            self.times = Some([earlier, later]);
        }
        self.points.push(point);
    }

    /// The time from `at` to the times that the block spans, in s; 0 inside them.
    fn off(&self, at: Time) -> Option<f64> {
        let [first, last] = self.times?;
        Some((first - at).max(at - last).max(0.0))
    }

    /// The points, oldest first; never empty.
    pub(crate) fn points(&self) -> &[TrackPoint] {
        &self.points
    }

    /// The smallest and the largest ECEF coordinates of the ground points (m).
    pub(crate) fn corners(&self) -> [[f64; 3]; 2] {
        [self.low, self.high]
    }
}

/// The kind of a NAV-PVT solution.
pub(crate) fn receiver_kind(pvt: &NavPvt) -> SolutionKind {
    match pvt.fix_type {
        FixType::NoFix | FixType::DeadReckoning | FixType::TimeOnly | FixType::Other(_) => {
            SolutionKind::Other
        }
        _ => match pvt.carrier_solution {
            CarrierSolution::Fixed => SolutionKind::Fix,
            CarrierSolution::Float => SolutionKind::Float,
            _ if pvt.diff_soln => SolutionKind::Corrected,
            _ => SolutionKind::Single,
        },
    }
}

/// Milliseconds of one second, for `iTOW`.
const MS_PER_SECOND: f64 = 1000.0;

/// The GPST of a NAV-PVT: `iTOW` gives the moment, the UTC date and time give only the
/// week. `None` when one of them is missing or wrong.
pub(crate) fn receiver_time(pvt: &NavPvt) -> Option<Time> {
    let (date, clock) = (pvt.utc_date?, pvt.utc_time?);
    let utc = Time::from_calendar(CalendarFields::from_raw([
        f64::from(date.year),
        f64::from(date.month),
        f64::from(date.day),
        f64::from(clock.hour),
        f64::from(clock.minute),
        f64::from(clock.second) + clock.fraction_s,
    ]))
    .ok()?;
    let near = utc.utc_to_gps();
    let (week, _) = near.to_gps_week();
    let time = Time::from_gps_week(week, f64::from(pvt.itow_ms) / MS_PER_SECOND).ok()?;
    Some(time.adjust_week(near))
}

/// The point of a position of the receiver. `position` is the one of NAV-HPPOSLLH of the
/// same epoch as `pvt`; the reported accuracy is the one of `pvt`. A base position is
/// not measured, so it has no estimate.
pub(crate) fn receiver_point(pvt: &NavPvt, position: GeoPoint) -> TrackPoint {
    let point = TrackPoint::new(receiver_time(pvt), position.ecef(), receiver_kind(pvt));
    let base = pvt.fix_type == FixType::TimeOnly;
    let estimate = if base {
        Estimate::None
    } else {
        Estimate::reported(pvt.h_acc_m)
    };
    point.with_base(base).with_estimate(estimate)
}

/// The points of the solutions of an update, up to the first stop of the calculation.
pub(crate) fn solution_points(update: &SppUpdate) -> impl Iterator<Item = TrackPoint> {
    update
        .events
        .iter()
        .take_while(|event| !matches!(event, SessionEvent::Stopped { .. }))
        .filter_map(|event| match event {
            SessionEvent::Epoch {
                result: Ok(solution),
                ..
            } => {
                let deviations = solution.enu_deviations();
                let point = TrackPoint::new(
                    Some(solution.time),
                    solution.position.into_array(),
                    SolutionKind::of(solution.status),
                );
                Some(point.with_estimate(Estimate::ellipse(
                    deviations.east,
                    deviations.north,
                    deviations.north_east,
                )))
            }
            _ => None,
        })
}

/// A time step longer than this many times the step before is a gap, and no line crosses
/// it (start value, `untested`).
const GAP_STEPS: f64 = 5.5;

/// The shortest step before that counts for a gap (s).
const STEP_MIN_S: f64 = 0.05;

/// The gap rule of lines, over points in the order of their time. The map and the plots
/// use it.
#[derive(Debug, Default)]
pub(crate) struct Gaps {
    /// The time of the point before, and the last time step (s).
    time: Option<Time>,
    step: Option<f64>,
}

impl Gaps {
    /// Takes the time of the next point; `false` when no line may lead to it from the
    /// point before.
    pub(crate) fn follows(&mut self, time: Option<Time>) -> bool {
        let joined = match (self.time, time) {
            (Some(before), Some(now)) => {
                let step = now - before;
                let longest = self.step.map(|s| GAP_STEPS * s.max(STEP_MIN_S));
                self.step = Some(step);
                longest.is_none_or(|longest| step <= longest)
            }
            (None, None) => true,
            _ => false,
        };
        self.time = time;
        joined
    }
}

/// Points in blocks, oldest first: of a track that grows, or of a file.
#[derive(Clone, Debug, Default)]
pub(crate) struct Points {
    /// A copy of the points shares the blocks; a point that is added to a shared block
    /// copies that block first.
    blocks: VecDeque<Arc<Block>>,
    len: usize,
    /// Points of each kind, in the order of [`SolutionKind::ALL`].
    kinds: [usize; SolutionKind::ALL.len()],
    /// The usual time between two points, in s. While points are added it is the median
    /// of the newest [`STEPS_COUNTED`] steps, counted again each time a block is full,
    /// and in the first block at 2, 4, 8 and so on points.
    step_s: Option<f64>,
}

impl Points {
    /// Adds a point at the end.
    pub(crate) fn push(&mut self, point: TrackPoint) {
        match self.blocks.back_mut() {
            Some(block) if block.points.len() < BLOCK_POINTS => Arc::make_mut(block).push(point),
            _ => self.blocks.push_back(Arc::new(Block::new(point))),
        }
        self.len += 1;
        self.kinds[point.kind as usize] += 1;
        let newest = self.blocks.back().map_or(0, |block| block.points.len());
        if newest == BLOCK_POINTS || (self.blocks.len() == 1 && newest.is_power_of_two()) {
            self.count_step();
        }
    }

    fn count_step(&mut self) {
        let newest = self.points().rev().filter_map(TrackPoint::time);
        let mut times: Vec<Time> = newest.take(STEPS_COUNTED + 1).collect();
        times.reverse();
        self.step_s = median_step(times.into_iter());
    }

    /// Sets the usual step of points to which no more are added.
    pub(crate) fn set_step(&mut self, step_s: Option<f64>) {
        self.step_s = step_s;
    }

    /// Removes the oldest block and gives the number of its points.
    fn drop_oldest_block(&mut self) -> usize {
        let Some(old) = self.blocks.pop_front() else {
            return 0;
        };
        self.len -= old.points.len();
        for point in &old.points {
            self.kinds[point.kind as usize] -= 1;
        }
        old.points.len()
    }

    /// The number of points.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The points, oldest first.
    pub(crate) fn points(&self) -> impl DoubleEndedIterator<Item = &TrackPoint> {
        self.blocks().flat_map(|block| &block.points)
    }

    /// The blocks, oldest first. Every block but the newest is full.
    pub(crate) fn blocks(&self) -> impl DoubleEndedIterator<Item = &Block> + ExactSizeIterator {
        self.blocks.iter().map(|block| &**block)
    }

    /// The point `index` from the first point that is kept. Every block but the newest
    /// is full.
    pub(crate) fn get(&self, index: usize) -> Option<&TrackPoint> {
        let block = self.blocks.get(index / BLOCK_POINTS)?;
        block.points.get(index % BLOCK_POINTS)
    }

    /// The number of points of `kind`.
    pub(crate) fn count(&self, kind: SolutionKind) -> usize {
        self.kinds[kind as usize]
    }
}

/// Whether the epoch `one` is nearer to `at` than `other`: at one distance the earlier
/// one, and at one time the lower index.
fn nearer(one: &Near, other: &Near, at: Time) -> bool {
    let (off, other_off) = ((one.time - at).abs(), (other.time - at).abs());
    off.total_cmp(&other_off)
        .then_with(|| (one.time - other.time).total_cmp(&0.0))
        .then_with(|| one.index.cmp(&other.index))
        .is_lt()
}

/// The times of a track that grows may lack or go back, so a search looks at every block
/// whose times allow a better epoch than the best one found. With overlapping or equal
/// times that can be every block, and then all points are read.
impl Epochs for Points {
    fn nearest(&self, at: Time) -> Option<Near> {
        // The block that is nearest in time first: its best point rules out most others.
        let offs = self.blocks().enumerate();
        let offs = offs.filter_map(|(number, block)| Some((number, block.off(at)?)));
        let (first, _) = offs.min_by(|a, b| a.1.total_cmp(&b.1))?;
        let others = (0..self.blocks.len()).filter(|&number| number != first);
        let mut best: Option<Near> = None;
        for number in std::iter::once(first).chain(others) {
            let block = &self.blocks[number];
            let too_far = |off| {
                best.as_ref()
                    .is_some_and(|best| off > (best.time - at).abs())
            };
            if block.off(at).is_none_or(too_far) {
                continue;
            }
            for (place, point) in block.points.iter().enumerate() {
                let Some(time) = point.time else { continue };
                let index = number * BLOCK_POINTS + place;
                let found = Near { index, time };
                if best.as_ref().is_none_or(|best| nearer(&found, best, at)) {
                    best = Some(found);
                }
            }
        }
        best
    }

    fn span(&self) -> Option<[Time; 2]> {
        let spans = self.blocks().filter_map(|block| block.times);
        spans.reduce(|[first, last], [from, to]| {
            [
                if from - first < 0.0 { from } else { first },
                if to - last > 0.0 { to } else { last },
            ]
        })
    }

    fn step_s(&self) -> Option<f64> {
        self.step_s
    }

    fn beside(&self, at: Time, forward: bool) -> Option<Time> {
        let slack = same_time_s();
        // How far a time lies from `at` in the asked direction, in s.
        let ahead = |time: Time| if forward { time - at } else { at - time };
        let mut best: Option<(f64, Time)> = None;
        let look = |block: &Block| {
            let Some([first, last]) = block.times else {
                return;
            };
            let (near, far) = if forward {
                (first, last)
            } else {
                (last, first)
            };
            if ahead(far) <= slack || best.is_some_and(|(off, _)| ahead(near) >= off) {
                return;
            }
            for time in block.points.iter().filter_map(TrackPoint::time) {
                let off = ahead(time);
                if off > slack && best.is_none_or(|(best, _)| off < best) {
                    best = Some((off, time));
                }
            }
        };
        if forward {
            self.blocks().for_each(look);
        } else {
            self.blocks().rev().for_each(look);
        }
        best.map(|(_, time)| time)
    }
}

/// The points of one origin, oldest first. A live track grows; a track of a file does
/// not.
#[derive(Debug)]
pub(crate) struct Track {
    origin: TrackOrigin,
    id: u64,
    points: Arc<Points>,
    revision: u64,
    dropped: u64,
    /// The most points that the track was last allowed to hold.
    limit: usize,
    /// `None` for a track of a file.
    newest_at: Option<Instant>,
}

impl Track {
    fn new(origin: TrackOrigin, at: Instant) -> Track {
        Track {
            origin,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            points: Arc::default(),
            revision: 0,
            dropped: 0,
            limit: LIVE_POINTS_MAX,
            newest_at: Some(at),
        }
    }

    /// The points as a layer of epochs.
    pub(crate) fn epochs(&self) -> &Points {
        &self.points
    }

    /// A handle on the points that does not keep them.
    pub(crate) fn weak_points(&self) -> std::sync::Weak<Points> {
        Arc::downgrade(&self.points)
    }

    /// A track of a file: it takes `points` as they are and never grows, so the limit of
    /// a live track does not apply.
    pub(crate) fn of_points(origin: TrackOrigin, points: Arc<Points>) -> Track {
        Track {
            origin,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            points,
            revision: 0,
            dropped: 0,
            limit: LIVE_POINTS_MAX,
            newest_at: None,
        }
    }

    /// Adds a point. When the track then holds more than `limit` points, the oldest
    /// whole blocks leave.
    fn push(&mut self, point: TrackPoint, at: Instant, limit: usize) {
        // With a handle on the points elsewhere this copies the list of blocks and the
        // newest block at most; else it copies nothing.
        Arc::make_mut(&mut self.points).push(point);
        self.newest_at = Some(at);
        self.revision += 1;
        self.keep(limit);
    }

    /// Lets the oldest whole blocks leave until at most `limit` points stay. The newest
    /// block always stays.
    fn keep(&mut self, limit: usize) {
        self.limit = limit;
        if self.points.len() <= limit {
            return;
        }
        let points = Arc::make_mut(&mut self.points);
        while points.len() > limit && points.blocks().len() > 1 {
            self.dropped += points.drop_oldest_block() as u64;
        }
    }

    /// The most points that the track holds now.
    pub(crate) fn limit(&self) -> usize {
        self.limit
    }

    /// Where the points come from.
    pub(crate) fn origin(&self) -> TrackOrigin {
        self.origin
    }

    /// The number of this track. It stays while points are added and old points leave;
    /// a new track gets another one. It is for the program only.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// The number of points that the track holds.
    pub(crate) fn len(&self) -> usize {
        self.points.len()
    }

    /// The points, oldest first.
    pub(crate) fn points(&self) -> impl DoubleEndedIterator<Item = &TrackPoint> {
        self.points.points()
    }

    /// The blocks, oldest first. Every block but the newest is full.
    pub(crate) fn blocks(&self) -> impl ExactSizeIterator<Item = &Block> {
        self.points.blocks()
    }

    /// When the newest point arrived; `None` for a track of a file.
    pub(crate) fn newest_at(&self) -> Option<Instant> {
        self.newest_at
    }

    /// The number of points of `kind`.
    pub(crate) fn count(&self, kind: SolutionKind) -> usize {
        self.points.count(kind)
    }

    /// Grows with each point and when old points leave, so that a reader knows that
    /// the track changed. Compare it only between two looks at a track with the same
    /// [`Self::id`].
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The number of old points that left the track.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }
}

/// The tracks of one connection.
#[derive(Debug)]
pub(crate) struct TrackStore {
    /// In the order of [`TrackOrigin`]; no track is empty.
    tracks: Vec<Track>,
    /// The most points of each track.
    limit: usize,
}

impl Default for TrackStore {
    fn default() -> TrackStore {
        TrackStore {
            tracks: Vec::new(),
            limit: LIVE_POINTS_MAX,
        }
    }
}

impl TrackStore {
    /// Adds a point that arrived at `at` to the track of `origin`, which starts with its
    /// first point.
    pub(crate) fn push(&mut self, origin: TrackOrigin, point: TrackPoint, at: Instant) {
        let index = match self.tracks.binary_search_by_key(&origin, Track::origin) {
            Ok(index) => index,
            Err(index) => {
                self.tracks.insert(index, Track::new(origin, at));
                index
            }
        };
        self.tracks[index].push(point, at, self.limit);
    }

    /// Sets the most points of each track. A track that holds more loses its oldest
    /// blocks at once, also one that gets no points any more.
    pub(crate) fn limit_to(&mut self, limit: usize) {
        self.limit = limit;
        for track in &mut self.tracks {
            let dropped = track.dropped;
            track.keep(limit);
            // Points that left without a new one change the track too.
            track.revision += u64::from(track.dropped != dropped);
        }
    }

    /// Takes the tracks of `other`, each in place of one of the same origin.
    pub(crate) fn take_in(&mut self, other: TrackStore) {
        for track in other.tracks {
            self.clear(track.origin);
            let at = self.tracks.partition_point(|one| one.origin < track.origin);
            self.tracks.insert(at, track);
        }
    }

    /// Whether there is a track of `origin`.
    pub(crate) fn has(&self, origin: TrackOrigin) -> bool {
        self.tracks.iter().any(|track| track.origin == origin)
    }

    /// Removes the track of `origin`.
    pub(crate) fn clear(&mut self, origin: TrackOrigin) {
        self.tracks.retain(|track| track.origin != origin);
    }

    /// The tracks: the receiver first, then rtklib2, then that without the weight.
    pub(crate) fn tracks(&self) -> &[Track] {
        &self.tracks
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::live_spp::tests::{failed, pvt, solution, update};
    use rtklib2_core::Error;
    use rtklib2_core::ephemeris::LiveNavigationError;
    use rtklib2_formats::ubx::nav::{UtcDate, UtcTime};

    /// A made-up point without a time.
    pub(crate) fn point(x: f64, kind: SolutionKind) -> TrackPoint {
        TrackPoint::new(None, [x, 0.0, 0.0], kind)
    }

    // 1,000,001 points: the 256 oldest leave, so 999,745 stay and point 256 (from 0) is
    // the first one. The first 300 points are of the kind Fix, so 44 of them stay.
    #[test]
    fn a_full_track_drops_its_oldest_block() {
        let mut store = TrackStore::default();
        store.push(
            TrackOrigin::RAW,
            point(0.0, SolutionKind::Fix),
            Instant::now(),
        );
        let first_id = store.tracks()[0].id();
        for i in 1..1_000_001u32 {
            let kind = if i < 300 {
                SolutionKind::Fix
            } else {
                SolutionKind::Single
            };
            store.push(TrackOrigin::RAW, point(f64::from(i), kind), Instant::now());
        }
        let track = &store.tracks()[0];
        assert_eq!(track.id(), first_id);
        assert_eq!(track.len(), 999_745);
        assert_eq!(track.dropped(), 256);
        assert_eq!(track.revision(), 1_000_001);
        assert_eq!(track.points().next().map(|p| p.ecef[0]), Some(256.0));
        assert_eq!(track.points().count(), 999_745);
        assert_eq!(track.count(SolutionKind::Fix), 44);
        let sum: usize = SolutionKind::ALL.iter().map(|&k| track.count(k)).sum();
        assert_eq!(sum, track.len());
    }

    /// Pushes points whose x is their number, from `from` up to `to`.
    fn numbered(store: &mut TrackStore, from: u32, to: u32) {
        for i in from..to {
            let made = point(f64::from(i), SolutionKind::Single);
            store.push(TrackOrigin::RAW, made, Instant::now());
        }
    }

    #[test]
    fn an_index_counts_from_the_first_point_that_is_kept() {
        let mut store = TrackStore::default();
        numbered(&mut store, 0, 1_000);
        let x = |store: &TrackStore, i| store.tracks[0].points.get(i).map(|p| p.ecef[0]);
        assert_eq!(x(&store, 300), Some(300.0));
        assert_eq!(x(&store, 1_000), None);
        // The blocks of the first 512 points leave.
        store.limit_to(600);
        assert_eq!(x(&store, 0), Some(512.0));
        assert_eq!(x(&store, 300), Some(812.0));
        assert_eq!(x(&store, 488), None);
        // A limit that grows brings no point back.
        store.limit_to(LIVE_POINTS_MAX);
        assert_eq!(x(&store, 0), Some(512.0));
    }

    #[test]
    fn a_handle_keeps_its_points_and_shares_the_full_blocks() {
        let mut store = TrackStore::default();
        numbered(&mut store, 0, 600);
        let handle = Arc::clone(&store.tracks[0].points);
        numbered(&mut store, 600, 900);
        let now = &store.tracks[0].points;
        assert_eq!((handle.len(), now.len()), (600, 900));
        let last = handle.points().next_back().map(|p| p.ecef[0]);
        assert_eq!(last, Some(599.0));
        for i in 0..2 {
            assert!(Arc::ptr_eq(&handle.blocks[i], &now.blocks[i]), "{i}");
        }
        // The newest block of the handle was copied, with room for a full block.
        assert!(!Arc::ptr_eq(&handle.blocks[2], &now.blocks[2]));
        assert_eq!(now.blocks[2].points.capacity(), BLOCK_POINTS);
    }

    #[test]
    fn the_limit_of_each_track_is_its_share() {
        for (tracks, limit) in [
            (1, 1_000_000),
            (4, 1_000_000),
            (5, 800_000),
            (6, 666_666),
            (16, 250_000),
        ] {
            assert_eq!(live_limit(LIVE_POINTS_ALL, tracks), limit, "{tracks}");
        }
    }

    // Blocks of 256 leave whole, so at most 255 points under the limit are lost.
    #[test]
    fn a_lower_limit_takes_the_oldest_blocks() {
        let mut store = TrackStore::default();
        let push = |store: &mut TrackStore, i: u32| {
            let made = point(f64::from(i), SolutionKind::Single);
            store.push(TrackOrigin::RAW, made, Instant::now());
        };
        (0..3_000).for_each(|i| push(&mut store, i));
        let before = store.tracks()[0].revision();
        store.limit_to(1_000);
        assert!(store.tracks()[0].revision() > before);
        push(&mut store, 3_000);
        let track = &store.tracks()[0];
        assert!(track.len() <= 1_000 && track.len() > 1_000 - 256);
        assert_eq!(track.dropped() as usize + track.len(), 3_001);
        assert_eq!(track.points().next_back().map(|p| p.ecef[0]), Some(3_000.0));
        assert_eq!(track.limit(), 1_000);
    }

    #[test]
    fn the_receiver_track_comes_first_and_each_track_clears_alone() {
        let mut store = TrackStore::default();
        store.push(
            TrackOrigin::PROCESSED,
            point(1.0, SolutionKind::Single),
            Instant::now(),
        );
        store.push(
            TrackOrigin::RAW,
            point(2.0, SolutionKind::Fix),
            Instant::now(),
        );
        store.push(
            TrackOrigin::PROCESSED,
            point(3.0, SolutionKind::Float),
            Instant::now(),
        );
        let of = |store: &TrackStore| -> Vec<(TrackOrigin, usize, u64)> {
            store
                .tracks()
                .iter()
                .map(|t| (t.origin(), t.len(), t.revision()))
                .collect()
        };
        assert_eq!(
            of(&store),
            [(TrackOrigin::RAW, 1, 1), (TrackOrigin::PROCESSED, 2, 2)]
        );
        store.clear(TrackOrigin::PROCESSED);
        assert_eq!(of(&store), [(TrackOrigin::RAW, 1, 1)]);
    }

    // fixType 5 is the time only fix of a base (UBX-22008968 R01, 3.15.13).
    #[test]
    fn only_a_time_only_fix_is_a_base_point() {
        for fix in [
            FixType::NoFix,
            FixType::DeadReckoning,
            FixType::Fix2D,
            FixType::Fix3D,
            FixType::GnssDeadReckoning,
            FixType::TimeOnly,
            FixType::Other(9),
        ] {
            let mut pvt = pvt(0, true, None);
            pvt.fix_type = fix;
            let position = GeoPoint {
                lat_deg: 0.0,
                lon_deg: 0.0,
                height_m: 0.0,
            };
            let point = receiver_point(&pvt, position);
            assert_eq!(point.is_base(), fix == FixType::TimeOnly, "{fix:?}");
            if fix == FixType::TimeOnly {
                assert_eq!(point.kind, SolutionKind::Other);
            }
        }
    }

    // The accuracy of NAV-PVT is a radius. A base position is not measured.
    #[test]
    fn a_receiver_point_keeps_the_reported_radius_unless_it_is_a_base() {
        let position = GeoPoint {
            lat_deg: 0.0,
            lon_deg: 0.0,
            height_m: 0.0,
        };
        let estimate = |fix_type, h_acc_m| {
            let mut pvt = pvt(0, true, None);
            (pvt.fix_type, pvt.h_acc_m) = (fix_type, h_acc_m);
            receiver_point(&pvt, position).estimate()
        };
        assert_eq!(estimate(FixType::Fix3D, 1.5), Estimate::Reported(1.5));
        assert_eq!(estimate(FixType::TimeOnly, 1.5), Estimate::None);
        assert_eq!(estimate(FixType::Fix3D, 0.0), Estimate::None);
        assert_eq!(estimate(FixType::Fix3D, f64::NAN), Estimate::None);
    }

    // At latitude 0 and longitude 0 east is the Earth-fixed y axis, north is z and up
    // is x. So east has 2 m, north 1 m, and their covariance is the term zy, 1 m^2.
    #[test]
    fn a_solution_point_has_the_ellipse_of_its_horizontal_covariance() {
        let time = Time::from_gps_week(2399, 1.0).expect("a time");
        let mut made = solution(time, [6_378_137.0, 0.0, 0.0]);
        made.covariance = [[9.0, 0.0, 0.0], [0.0, 4.0, 1.0], [0.0, 1.0, 1.0]];
        let events = vec![SessionEvent::Epoch {
            time,
            result: Ok(made),
        }];
        let points: Vec<TrackPoint> = solution_points(&update(1, events, Instant::now())).collect();
        let Estimate::Ellipse { east, north, cross } = points[0].estimate() else {
            panic!("no ellipse");
        };
        let off = [east - 2.0, north - 1.0, cross - 1.0];
        assert!(off.iter().all(|v| v.abs() < 1e-6), "{off:?}");
    }

    // The rows of the table: the fix types without a position fix, then the carrier
    // solution, then the flag of corrections.
    #[test]
    fn the_kind_of_a_receiver_point() {
        use CarrierSolution as Carrier;
        use SolutionKind as Kind;
        for fix in [
            FixType::NoFix,
            FixType::DeadReckoning,
            FixType::TimeOnly,
            FixType::Other(9),
        ] {
            let mut pvt = pvt(0, true, None);
            pvt.fix_type = fix;
            pvt.carrier_solution = Carrier::Fixed;
            assert_eq!(receiver_kind(&pvt), Kind::Other, "{fix:?}");
        }
        for fix in [FixType::Fix2D, FixType::Fix3D, FixType::GnssDeadReckoning] {
            for (carrier, diff, kind) in [
                (Carrier::Fixed, true, Kind::Fix),
                (Carrier::Float, true, Kind::Float),
                (Carrier::None, true, Kind::Corrected),
                (Carrier::None, false, Kind::Single),
                (Carrier::Other(3), true, Kind::Corrected),
                (Carrier::Other(3), false, Kind::Single),
            ] {
                let mut pvt = pvt(0, true, None);
                pvt.fix_type = fix;
                pvt.carrier_solution = carrier;
                pvt.diff_soln = diff;
                assert_eq!(receiver_kind(&pvt), kind, "{fix:?} {carrier:?} {diff}");
            }
        }
    }

    /// A NAV-PVT with this `iTOW` and UTC date and time.
    fn timed(itow_ms: u32, day: u8, clock: (u8, u8, u8), fraction_s: f64) -> NavPvt {
        let mut pvt = pvt(itow_ms, true, None);
        pvt.utc_date = Some(UtcDate {
            year: 2026,
            month: 1,
            day,
        });
        pvt.utc_time = Some(UtcTime {
            hour: clock.0,
            minute: clock.1,
            second: clock.2,
            fraction_s,
        });
        pvt
    }

    // 2026-01-01 is day 16,797 = 2399 x 7 + 4 after 1980-01-06, and GPST is 18 s ahead
    // of UTC (IERS): 12:00:00 UTC is week 2399, 4 x 86,400 + 43,218 = 388,818 s.
    #[test]
    fn the_time_of_a_receiver_point_comes_from_itow() {
        let pvt = timed(388_818_000, 1, (12, 0, 0), 0.0);
        let time = receiver_time(&pvt).expect("a date and a time");
        assert_eq!(time.to_gps_week(), (2399, 388_818.0));
    }

    // Saturday 2026-01-03 23:59:41.9999 UTC is 23:59:59.9999 GPST, still week 2399;
    // `iTOW` 0 is the start of week 2400.
    #[test]
    fn the_week_of_a_receiver_point_follows_itow_over_the_week_edge() {
        let pvt = timed(0, 3, (23, 59, 41), 0.9999);
        let time = receiver_time(&pvt).expect("a date and a time");
        assert_eq!(time.to_gps_week(), (2400, 0.0));
    }

    #[test]
    fn a_receiver_point_without_date_or_time_has_no_time() {
        let mut no_date = timed(0, 3, (1, 0, 0), 0.0);
        no_date.utc_date = None;
        assert_eq!(receiver_time(&no_date), None);
        let mut no_time = timed(0, 3, (1, 0, 0), 0.0);
        no_time.utc_time = None;
        assert_eq!(receiver_time(&no_time), None);
    }

    // The height of the point goes, latitude and longitude stay.
    #[test]
    fn the_ground_point_lies_on_the_ellipsoid_below_the_position() {
        let place = [-10f64.to_radians(), -20f64.to_radians(), 200.0];
        let ecef = geodetic_to_ecef(&Geodetic::from_raw(place)).into_array();
        let point = TrackPoint::new(None, ecef, SolutionKind::Single);
        assert_eq!(point.ecef(), ecef);
        let ground = ecef_to_geodetic(&EcefPosition::from_raw(point.ground()));
        assert!(ground.height_m().abs() < 0.001, "{ground:?}");
        assert!((ground.latitude_rad() - place[0]).abs() < 1e-10);
        assert!((ground.longitude_rad() - place[1]).abs() < 1e-10);
    }

    // Each status of the library, a failed epoch and a solution after the stop.
    #[test]
    fn the_points_of_an_update_are_the_solutions_before_the_stop() {
        let time = Time::from_gps_week(2399, 1.0).expect("a time");
        let epoch = |status, x| {
            let mut made = solution(time, [x, 0.0, 0.0]);
            made.status = status;
            SessionEvent::Epoch {
                time,
                result: Ok(made),
            }
        };
        let satellite = "G01".parse().expect("a satellite");
        let events = vec![
            epoch(SolutionStatus::Fix, 1.0),
            epoch(SolutionStatus::Float, 2.0),
            epoch(SolutionStatus::Sbas, 3.0),
            failed(2.0, Error::NoObservations),
            epoch(SolutionStatus::Dgps, 4.0),
            epoch(SolutionStatus::Ppp, 5.0),
            epoch(SolutionStatus::Single, 6.0),
            SessionEvent::Stopped {
                error: LiveNavigationError::HistoryFull { satellite },
            },
            epoch(SolutionStatus::Single, 7.0),
        ];
        let made: Vec<TrackPoint> = solution_points(&update(1, events, Instant::now())).collect();
        use SolutionKind as Kind;
        let kinds = [
            Kind::Fix,
            Kind::Float,
            Kind::Corrected,
            Kind::Corrected,
            Kind::Corrected,
            Kind::Single,
        ];
        assert_eq!(made.iter().map(|p| p.kind).collect::<Vec<_>>(), kinds);
        let x: Vec<f64> = made.iter().map(|p| p.ecef[0]).collect();
        assert_eq!(x, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert!(made.iter().all(|p| p.time == Some(time)));
    }
}
