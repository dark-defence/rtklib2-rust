//! The tracks of a connection: every position of the receiver and of rtklib2, kept in
//! blocks. It has no drawing code. A position is drawn only: it goes into no status text,
//! log or file name.

use std::collections::VecDeque;

use rtklib2_core::spp::SolutionStatus;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::ubx::nav::{CarrierSolution, FixType, NavPvt};
use rtklib2_stream::session::SessionEvent;

use crate::history::GeoPoint;
use crate::live_spp::SppUpdate;

/// Points of one block. Old points leave a track one whole block at a time.
pub(crate) const BLOCK_POINTS: usize = 256;

/// The most points of a track (start value, `untested`): about 27 hours at 10 points a
/// second.
pub(crate) const LIVE_POINTS_MAX: usize = 1_000_000;

/// Where the points of a track come from, in the order of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum TrackOrigin {
    /// The position that the receiver sends.
    Receiver,
    /// The position that rtklib2 computes.
    Rtklib2,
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
}

/// One position of a track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TrackPoint {
    /// Time in GPST; `None` when the source gave no valid date.
    pub(crate) time: Option<Time>,
    /// Position in ECEF (m).
    pub(crate) ecef: [f64; 3],
    /// Kind of the solution.
    pub(crate) kind: SolutionKind,
}

/// The kind of a NAV-PVT solution.
fn receiver_kind(pvt: &NavPvt) -> SolutionKind {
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
fn receiver_time(pvt: &NavPvt) -> Option<Time> {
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
/// same epoch as `pvt`.
pub(crate) fn receiver_point(pvt: &NavPvt, position: GeoPoint) -> TrackPoint {
    TrackPoint {
        time: receiver_time(pvt),
        ecef: position.ecef(),
        kind: receiver_kind(pvt),
    }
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
            } => Some(TrackPoint {
                time: Some(solution.time),
                ecef: solution.position.into_array(),
                kind: match solution.status {
                    SolutionStatus::Fix => SolutionKind::Fix,
                    SolutionStatus::Float => SolutionKind::Float,
                    SolutionStatus::Single => SolutionKind::Single,
                    SolutionStatus::Sbas | SolutionStatus::Dgps | SolutionStatus::Ppp => {
                        SolutionKind::Corrected
                    }
                    // `SolutionStatus` is `#[non_exhaustive]`.
                    _ => SolutionKind::Other,
                },
            }),
            _ => None,
        })
}

/// The points of one origin, oldest first.
#[derive(Clone, Debug)]
pub(crate) struct Track {
    origin: TrackOrigin,
    blocks: VecDeque<Vec<TrackPoint>>,
    len: usize,
    /// Points of each kind, in the order of [`SolutionKind::ALL`].
    kinds: [usize; SolutionKind::ALL.len()],
    revision: u64,
    dropped: u64,
}

impl Track {
    fn new(origin: TrackOrigin) -> Track {
        Track {
            origin,
            blocks: VecDeque::new(),
            len: 0,
            kinds: [0; SolutionKind::ALL.len()],
            revision: 0,
            dropped: 0,
        }
    }

    /// Adds a point. When the track then holds more than [`LIVE_POINTS_MAX`] points, the
    /// oldest whole block leaves.
    fn push(&mut self, point: TrackPoint) {
        match self.blocks.back_mut() {
            Some(block) if block.len() < BLOCK_POINTS => block.push(point),
            _ => {
                let mut block = Vec::with_capacity(BLOCK_POINTS);
                block.push(point);
                self.blocks.push_back(block);
            }
        }
        self.len += 1;
        self.kinds[point.kind as usize] += 1;
        self.revision += 1;
        if self.len > LIVE_POINTS_MAX
            && let Some(old) = self.blocks.pop_front()
        {
            self.len -= old.len();
            self.dropped += old.len() as u64;
            for point in old {
                self.kinds[point.kind as usize] -= 1;
            }
        }
    }

    /// Where the points come from.
    pub(crate) fn origin(&self) -> TrackOrigin {
        self.origin
    }

    /// The number of points that the track holds.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The points, oldest first.
    pub(crate) fn points(&self) -> impl DoubleEndedIterator<Item = &TrackPoint> {
        self.blocks.iter().flatten()
    }

    /// The number of points of `kind`.
    pub(crate) fn count(&self, kind: SolutionKind) -> usize {
        self.kinds[kind as usize]
    }

    /// Grows by 1 with each point, so that a reader knows that the track changed.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The number of old points that left the track.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }
}

/// The tracks of one connection.
#[derive(Clone, Debug, Default)]
pub(crate) struct TrackStore {
    /// In the order of [`TrackOrigin`]; no track is empty.
    tracks: Vec<Track>,
}

impl TrackStore {
    /// Adds a point to the track of `origin`, which starts with its first point.
    pub(crate) fn push(&mut self, origin: TrackOrigin, point: TrackPoint) {
        let index = match self.tracks.binary_search_by_key(&origin, Track::origin) {
            Ok(index) => index,
            Err(index) => {
                self.tracks.insert(index, Track::new(origin));
                index
            }
        };
        self.tracks[index].push(point);
    }

    /// Removes the track of `origin`.
    pub(crate) fn clear(&mut self, origin: TrackOrigin) {
        self.tracks.retain(|track| track.origin != origin);
    }

    /// The tracks: the receiver first, then rtklib2.
    pub(crate) fn tracks(&self) -> &[Track] {
        &self.tracks
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A made-up point without a time.
    pub(crate) fn point(x: f64, kind: SolutionKind) -> TrackPoint {
        TrackPoint {
            time: None,
            ecef: [x, 0.0, 0.0],
            kind,
        }
    }

    // 1,000,001 points: the 256 oldest leave, so 999,745 stay and point 256 (from 0) is
    // the first one. The first 300 points are of the kind Fix, so 44 of them stay.
    #[test]
    fn a_full_track_drops_its_oldest_block() {
        let mut store = TrackStore::default();
        for i in 0..1_000_001u32 {
            let kind = if i < 300 {
                SolutionKind::Fix
            } else {
                SolutionKind::Single
            };
            store.push(TrackOrigin::Receiver, point(f64::from(i), kind));
        }
        let track = &store.tracks()[0];
        assert_eq!(track.len(), 999_745);
        assert_eq!(track.dropped(), 256);
        assert_eq!(track.revision(), 1_000_001);
        assert_eq!(track.points().next().map(|p| p.ecef[0]), Some(256.0));
        assert_eq!(track.points().count(), 999_745);
        assert_eq!(track.count(SolutionKind::Fix), 44);
        let sum: usize = SolutionKind::ALL.iter().map(|&k| track.count(k)).sum();
        assert_eq!(sum, track.len());
    }

    #[test]
    fn the_receiver_track_comes_first_and_each_track_clears_alone() {
        let mut store = TrackStore::default();
        store.push(TrackOrigin::Rtklib2, point(1.0, SolutionKind::Single));
        store.push(TrackOrigin::Receiver, point(2.0, SolutionKind::Fix));
        store.push(TrackOrigin::Rtklib2, point(3.0, SolutionKind::Float));
        let of = |store: &TrackStore| -> Vec<(TrackOrigin, usize, u64)> {
            store
                .tracks()
                .iter()
                .map(|t| (t.origin(), t.len(), t.revision()))
                .collect()
        };
        assert_eq!(
            of(&store),
            [(TrackOrigin::Receiver, 1, 1), (TrackOrigin::Rtklib2, 2, 2)]
        );
        store.clear(TrackOrigin::Rtklib2);
        assert_eq!(of(&store), [(TrackOrigin::Receiver, 1, 1)]);
    }
}
