//! The tracks of a connection: every position of the receiver and of rtklib2, kept in
//! blocks. It has no drawing code. A position is drawn only: it goes into no status text,
//! log or file name.

use std::collections::VecDeque;

use rtklib2_core::time::Time;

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
