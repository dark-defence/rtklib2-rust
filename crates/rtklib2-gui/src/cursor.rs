//! The moment that the user looks at, one for the map and the plots, with Play, and the
//! epoch of each layer that is of that moment. A layer is a list of epochs: a solution
//! file or a track. The moment is always the time of an epoch. It has no drawing code.

use std::cmp::Ordering;
use std::time::{Duration, Instant};

use rtklib2_core::time::Time;

use crate::compare;
use crate::series::difference::LONGEST_APART_S;
use crate::time_scale::TimeScale;

#[cfg(test)]
mod tests;

/// The moment that the user looks at: the one that is kept, and above it the one that is
/// under the pointer. No moment is the newest one. Play moves the kept moment on.
#[derive(Default)]
pub(crate) struct TimeCursor {
    at: Option<Time>,
    hover: Option<Time>,
    /// `Some` while Play runs.
    run: Option<Run>,
    /// The kept moment and the running time before the last click on a mark.
    before_click: Option<(Option<Time>, Option<Time>)>,
}

/// Play: its own running time, of which the kept moment is the nearest epoch.
#[derive(Clone, Copy)]
struct Run {
    time: Time,
    /// The frame that moved the time last.
    frame: Instant,
}

/// The most time of the clock that one frame of Play covers, so that a window that was
/// hidden does not leap.
const PLAY_STEP_MOST: Duration = Duration::from_secs(1);

/// The shortest and the longest time until Play asks for its next frame. The longest is
/// below [`PLAY_STEP_MOST`], so that a wake-up that comes late loses no time.
const PLAY_WAIT_LEAST: Duration = Duration::from_millis(16);
const PLAY_WAIT_MOST: Duration = Duration::from_millis(500);

impl TimeCursor {
    pub(crate) fn at(&self) -> Option<Time> {
        self.hover.or(self.at)
    }

    /// Keeps the time of an epoch and forgets the one under the pointer; true when the
    /// moment is another one than before.
    pub(crate) fn keep(&mut self, epoch: Time) -> bool {
        let before = self.at();
        (self.at, self.hover) = (Some(epoch), None);
        if let Some(run) = &mut self.run {
            run.time = epoch;
        }
        before != self.at()
    }

    /// Takes the time of the epoch under the pointer, above the kept one; true when the
    /// moment is another one than before. While Play runs the pointer does not count.
    pub(crate) fn point(&mut self, epoch: Time) -> bool {
        if self.playing() {
            return false;
        }
        let before = self.at();
        self.hover = Some(epoch);
        before != self.at()
    }

    /// The pointer is gone: the kept moment holds again.
    pub(crate) fn leave(&mut self) {
        self.hover = None;
    }

    /// Makes the moment fit the shown `layers`: a time at which no layer has an epoch
    /// becomes the nearest epoch of them, and no layer leaves no moment.
    pub(crate) fn settle(&mut self, layers: &[&dyn Epochs]) {
        let settled = |at: Time| {
            let has = layers.iter().any(|layer| {
                let near = layer.nearest(at);
                near.is_some_and(|near| (near.time - at).abs() <= same_time_s())
            });
            if has { Some(at) } else { snap(layers, at) }
        };
        let before = self.at;
        self.at = self.at.and_then(settled);
        // Play goes on from where the moment went: it does not walk through a time at
        // which its layer was.
        if self.at != before
            && let (Some(run), Some(at)) = (&mut self.run, self.at)
        {
            run.time = at;
        }
        self.hover = self.hover.and_then(settled);
    }

    /// Forgets the kept moment and the one under the pointer, and ends Play.
    pub(crate) fn live(&mut self) {
        *self = Self::default();
    }

    /// Forgets the kept moment and ends Play, for layers that have nothing to choose.
    pub(crate) fn forget(&mut self) {
        (self.at, self.run, self.before_click) = (None, None, None);
    }

    /// A click on the map: keeps the time of `mark`, when it hit one with a time. True
    /// when the moment is another one than before.
    pub(crate) fn click(&mut self, mark: Option<Time>) -> bool {
        self.before_click = None;
        let Some(epoch) = mark else {
            return false;
        };
        self.before_click = Some((self.at, self.run.map(|run| run.time)));
        self.keep(epoch)
    }

    /// The click before was the first of a double one: the moment of before is back.
    /// True when that changes the moment.
    pub(crate) fn take_back(&mut self) -> bool {
        let Some((at, time)) = self.before_click.take() else {
            return false;
        };
        let before = self.at();
        self.at = at;
        if let (Some(run), Some(time)) = (&mut self.run, time) {
            run.time = time;
        }
        before != self.at()
    }

    /// Whether Play runs.
    pub(crate) fn playing(&self) -> bool {
        self.run.is_some()
    }

    /// Starts Play at the moment of [`TimeCursor::at`], or at the beginning of `scale`
    /// when there is none, it lies before the beginning or it is not before the end.
    /// `now` is the time of this frame.
    pub(crate) fn play(&mut self, layers: &[&dyn Epochs], scale: &TimeScale, now: Instant) {
        let pieces = scale.pieces();
        let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
            return;
        };
        let at = self
            .at()
            .filter(|&at| at - first.span[0] > -same_time_s() && last.span[1] - at > same_time_s());
        let time = at.unwrap_or(first.span[0]);
        self.hover = None;
        self.at = snap(layers, time);
        self.run = Some(Run { time, frame: now });
    }

    /// Ends Play; the kept moment stays.
    pub(crate) fn pause(&mut self) {
        self.run = None;
    }

    /// Moves a running Play on by the time since its last frame times `speed`, at most
    /// [`PLAY_STEP_MOST`] of it, and returns when its next frame is due. Empty time that
    /// `scale` draws short is jumped over. At the end Play stops: then the moment is the
    /// newest one for `live` layers, else the last epoch.
    pub(crate) fn advance(
        &mut self,
        layers: &[&dyn Epochs],
        scale: &TimeScale,
        speed: f64,
        now: Instant,
        live: bool,
    ) -> Option<Duration> {
        let run = self.run.as_mut()?;
        let passed = now.saturating_duration_since(run.frame);
        run.frame = now;
        let step = passed.min(PLAY_STEP_MOST).as_secs_f64() * speed;
        run.time = moved(scale, run.time, step);
        let time = run.time;
        let end = scale.pieces().last()?.span[1];
        if end - time <= same_time_s() {
            self.run = None;
            self.at = if live { None } else { snap(layers, end) };
            return None;
        }
        self.at = snap(layers, time);
        Some(wait(layers, scale, time, self.at?, speed))
    }
}

/// The index of the piece that `time` lies in, or else of the next one after it; a time
/// at the end of a piece belongs to the next one.
fn piece_ahead(scale: &TimeScale, time: Time) -> usize {
    let slack = same_time_s();
    scale
        .pieces()
        .partition_point(|piece| piece.span[1] - time <= slack)
}

/// The running time `step` seconds after `time`: at most the end of its piece, and from
/// there over an empty time that is drawn short at once. A time before the first piece
/// goes to its start at once.
fn moved(scale: &TimeScale, time: Time, step: f64) -> Time {
    let index = piece_ahead(scale, time);
    let Some(piece) = scale.pieces().get(index) else {
        return time;
    };
    if (index == 0 || piece.cut_before) && piece.span[0] - time > same_time_s() {
        return piece.span[0];
    }
    let next = time + step;
    if next - piece.span[1] > 0.0 {
        piece.span[1]
    } else {
        next
    }
}

/// The time of the clock until Play, at the running time `time` with the epoch `shown`,
/// has something new to show: the middle to the next epoch, or the end of the piece.
fn wait(
    layers: &[&dyn Epochs],
    scale: &TimeScale,
    time: Time,
    shown: Time,
    speed: f64,
) -> Duration {
    let piece = scale.pieces().get(piece_ahead(scale, time));
    let end = piece
        .filter(|piece| !(piece.cut_before && piece.span[0] - time > same_time_s()))
        .map_or(time, |piece| piece.span[1]);
    let next = layers.iter().filter_map(|layer| layer.beside(shown, true));
    let middle = next
        .min_by(in_time)
        .map(|next| shown + (next - shown) / 2.0);
    let target = middle.filter(|&middle| end - middle > 0.0).unwrap_or(end);
    let seconds = ((target - time) / speed)
        .clamp(PLAY_WAIT_LEAST.as_secs_f64(), PLAY_WAIT_MOST.as_secs_f64());
    Duration::from_secs_f64(seconds)
}

/// Tracks whose newest epochs are at most this far apart end at one moment, in s. The
/// value is not tested with users.
const NEWEST_APART_S: f64 = 3.0;

/// The epochs of one layer. In a layer whose times are not in rising order, or lack, a
/// search may miss an epoch; an epoch that it returns is at the time returned with it.
pub(crate) trait Epochs {
    /// The epoch nearest to `at`, the earlier one of two at one distance.
    fn nearest(&self, at: Time) -> Option<Near>;

    /// The earliest and the latest time.
    fn span(&self) -> Option<[Time; 2]>;

    /// The usual time between two epochs, in s; `None` for one epoch.
    fn step_s(&self) -> Option<f64>;

    /// The time of the first epoch after `at`, or of the last one before it.
    fn beside(&self, at: Time, forward: bool) -> Option<Time>;
}

/// An epoch of a layer: its index and its time.
pub(crate) struct Near {
    pub(crate) index: usize,
    pub(crate) time: Time,
}

/// A moment and the epoch of each layer that is of it. `epochs` has one entry for each
/// layer, in the given order: the index of the epoch, or `None` for no epoch.
pub(crate) struct Moment {
    pub(crate) time: Time,
    pub(crate) epochs: Vec<Option<usize>>,
}

/// The layer of a file: its midnight, its times from there (s, rising order) and its
/// usual step.
pub(crate) struct FileEpochs<'a> {
    pub(crate) midnight: Time,
    pub(crate) times: &'a [f64],
    pub(crate) step_s: Option<f64>,
}

impl Epochs for FileEpochs<'_> {
    fn nearest(&self, at: Time) -> Option<Near> {
        let index = nearest(self.times, at - self.midnight)?;
        let time = self.midnight + self.times[index];
        Some(Near { index, time })
    }

    fn span(&self) -> Option<[Time; 2]> {
        let (first, last) = (self.times.first()?, self.times.last()?);
        Some([self.midnight + *first, self.midnight + *last])
    }

    fn step_s(&self) -> Option<f64> {
        self.step_s
    }

    fn beside(&self, at: Time, forward: bool) -> Option<Time> {
        let at = at - self.midnight;
        let slack = same_time_s();
        let index = if forward {
            self.times.partition_point(|&t| t - at <= slack)
        } else {
            self.times
                .partition_point(|&t| t - at < -slack)
                .checked_sub(1)?
        };
        self.times.get(index).map(|&t| self.midnight + t)
    }
}

/// Two times that are at most this far apart are one time, in s.
pub(crate) fn same_time_s() -> f64 {
    compare::longest_apart(None, None, 0.0)
}

fn in_time(a: &Time, b: &Time) -> Ordering {
    (*a - *b).total_cmp(&0.0)
}

/// The moment `at` and the epoch of each layer that is of it; `None` when `at` is outside
/// the times of all layers. The owner of the moment is the first layer with an epoch at
/// `at`. A layer has the moment when its nearest epoch is at most half of the shorter
/// usual step of the layer and the owner away, and at most [`LONGEST_APART_S`]. Without an
/// owner the step of the layer alone counts.
pub(crate) fn moment(layers: &[&dyn Epochs], at: Time) -> Option<Moment> {
    let slack = same_time_s();
    let inside = layers.iter().any(|layer| {
        layer
            .span()
            .is_some_and(|[first, last]| at - first >= -slack && at - last <= slack)
    });
    if !inside {
        return None;
    }
    let nearest: Vec<Option<(usize, f64)>> = layers
        .iter()
        .map(|layer| {
            let near = layer.nearest(at)?;
            Some((near.index, (near.time - at).abs()))
        })
        .collect();
    let owner = nearest
        .iter()
        .position(|found| found.is_some_and(|(_, apart)| apart <= slack));
    let owner_step = owner.map(|owner| layers[owner].step_s());
    let epochs = nearest
        .iter()
        .zip(layers)
        .map(|(found, layer)| {
            let step = layer.step_s();
            let other = owner_step.unwrap_or(step);
            let longest = compare::longest_apart(step, other, LONGEST_APART_S);
            found
                .filter(|&(_, apart)| apart <= longest)
                .map(|(index, _)| index)
        })
        .collect();
    Some(Moment { time: at, epochs })
}

/// How many usual steps of its layer the last epoch before a moment may be old, so that
/// its large mark is held: up to one step nothing is missing, and at a whole step the
/// next epoch is.
const HELD_STEPS: f64 = 1.0;

/// The epoch of a layer that has its large mark at a moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Held {
    /// The index of the epoch.
    pub(crate) index: usize,
    /// The time of the epoch.
    pub(crate) time: Time,
    /// `None` for an epoch of the moment; else how long before the moment it is, in s.
    pub(crate) age_s: Option<f64>,
}

/// The large mark of each layer at the moment `at`, in the order of `layers`: its epoch of
/// the moment by [`moment`], else its last epoch before `at` while that is less than
/// [`HELD_STEPS`] usual steps of the layer old. Never an epoch after the moment, but for
/// one of the moment.
pub(crate) fn marks(layers: &[&dyn Epochs], at: Time) -> Vec<Option<Held>> {
    let found = moment(layers, at);
    let of_moment = |number: usize, layer: &dyn Epochs| {
        let index = found.as_ref()?.epochs[number]?;
        // The nearest epoch is the one that `moment` took.
        let near = layer.nearest(at)?;
        Some(Held {
            index,
            time: near.time,
            age_s: None,
        })
    };
    let held = |layer: &dyn Epochs| {
        let longest = HELD_STEPS * layer.step_s()?;
        let last = last_before(layer, at)?;
        (last.age_s? < longest - same_time_s()).then_some(last)
    };
    let layers = layers.iter().enumerate();
    layers
        .map(|(number, &layer)| of_moment(number, layer).or_else(|| held(layer)))
        .collect()
}

/// The epochs of two layers that are compared for their large marks: those of [`moment`]
/// at the earlier of the times of the marks, so that a held mark is never compared with
/// an epoch of another time. `None` when the two have no such moment.
pub(crate) fn pair(layers: [&dyn Epochs; 2], marks: [Held; 2]) -> Option<[usize; 2]> {
    let [first, second] = marks.map(|mark| mark.time);
    let time = if second - first < 0.0 { second } else { first };
    let found = moment(&layers, time)?;
    Some([found.epochs[0]?, found.epochs[1]?])
}

/// The last epoch of `layer` before `at`, with how long before it is, however long.
pub(crate) fn last_before(layer: &dyn Epochs, at: Time) -> Option<Held> {
    let time = layer.beside(at, false)?;
    let index = layer.nearest(time)?.index;
    Some(Held {
        index,
        time,
        age_s: Some(at - time),
    })
}

/// The newest moment that the layers have in common: of the layers that end at most
/// [`NEWEST_APART_S`] before the latest end, the earliest end. `None` for no epoch.
pub(crate) fn newest(layers: &[&dyn Epochs]) -> Option<Time> {
    let ends = || layers.iter().filter_map(|layer| Some(layer.span()?[1]));
    let latest = ends().max_by(in_time)?;
    let longest = compare::longest_apart(None, None, NEWEST_APART_S);
    ends()
        .filter(|&end| latest - end <= longest)
        .min_by(in_time)
}

/// The time of the next epoch after `at`, or of the last one before it: of the first layer
/// with an epoch at `at`, and when it has none there, of all layers.
pub(crate) fn step(layers: &[&dyn Epochs], at: Time, forward: bool) -> Option<Time> {
    let slack = same_time_s();
    let owner = layers.iter().find(|layer| {
        let near = layer.nearest(at);
        near.is_some_and(|near| (near.time - at).abs() <= slack)
    });
    owner
        .and_then(|owner| owner.beside(at, forward))
        .or_else(|| {
            let all = layers.iter().filter_map(|layer| layer.beside(at, forward));
            if forward {
                all.min_by(in_time)
            } else {
                all.max_by(in_time)
            }
        })
}

/// The index of the time in `times` (s, rising order) that is nearest to `at`, the
/// earlier one of two at one distance; `None` for no time.
pub(crate) fn nearest(times: &[f64], at: f64) -> Option<usize> {
    let after = times.partition_point(|&t| t < at);
    let before = after.checked_sub(1);
    let next = (after < times.len()).then_some(after);
    match (before, next) {
        (Some(before), Some(next)) if at - times[before] <= times[next] - at => Some(before),
        (before, next) => next.or(before),
    }
}

/// The time of the epoch of all `layers` that is nearest to `at`, the earlier one of two
/// at one distance. So in a gap of all layers it is the epoch at an edge of the gap.
pub(crate) fn snap(layers: &[&dyn Epochs], at: Time) -> Option<Time> {
    layers
        .iter()
        .filter_map(|layer| Some(layer.nearest(at)?.time))
        .min_by(|a, b| {
            let (one, other) = ((*a - at).abs(), (*b - at).abs());
            one.total_cmp(&other).then_with(|| in_time(a, b))
        })
}
