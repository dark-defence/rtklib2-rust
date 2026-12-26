//! A recording as an entry of the list of receivers. The file is read once, as a whole,
//! into the data that a connection fills: the model takes the same events. The times are
//! those of the messages, moved so that the first one stands at an instant that the
//! caller gives; the views show the moment of the time bar, and the end of the recording
//! while none is picked. A log whose time jumps is read as stretches of time, and the
//! one with the most epochs is shown. The file is only read, and nothing goes to a
//! receiver. It has no drawing code.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;

use rtklib2_core::time::Time;
use rtklib2_formats::ubx::Frame;

use crate::intake::Intake;
use crate::job::{Job, Polled, Progress};
use crate::live_spp::{SppRun, SppSwitch, SppUpdate, SwitchStep, WEIGHT_AT_START};
use crate::message::Decoded;
use crate::model::Model;
use crate::open::OpenFile;
use crate::receivers::ReceiverId;
use crate::recording_clock::{RecordingClock, Step, Tick};
use crate::replay::{self, Replay, State as Kept, Wake};
use crate::satellites::past::Past;
use crate::session::{Event, StreamStats};
use crate::solution_file::{self, Failure};
use crate::track::{TrackOrigin, TrackStore};

mod again;
pub(crate) use again::Again;

#[cfg(test)]
pub(crate) mod tests;

/// The bytes that are read at a time.
pub(crate) const BLOCK_BYTES: usize = 64 * 1024;

/// The status of an entry of a recording.
pub(crate) const NOTHING_SENT_TEXT: &str = "Nothing is sent to a receiver";

/// Said of a recording whose file is not the one that was read.
pub(crate) const CHANGED_TEXT: &str =
    "The file was changed, removed or cannot be read. Open it again.";

/// Said of a recording whose reading ended without a result.
const FAILED_TEXT: &str = "The file was not read: an error in the program.";

/// Said of a recording whose messages hold no time.
pub(crate) const NO_TIME_TEXT: &str = "No time in this recording, so it cannot be shown.";

/// Why a recording gives no data.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Unread {
    /// No message holds a full time.
    NoTime,
    /// The file was not read: why.
    Text(String),
}

/// What is known of a recording that was read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Facts {
    /// The first and the last time of what is shown.
    pub(crate) start: Time,
    pub(crate) end: Time,
    /// The bytes of the file that were read.
    pub(crate) bytes: u64,
    /// The positions of the longer of the two tracks.
    pub(crate) positions: usize,
    /// The time jumps: the epochs of the stretches that are not shown.
    pub(crate) left_out: Option<usize>,
}

/// The result of one pass over a recording.
pub(crate) struct Pass {
    /// The data as the views show it, with its end as the view time.
    pub(crate) model: Box<Model>,
    pub(crate) facts: Facts,
    /// The tracks as the plots take them, with no name of the entry.
    pub(crate) plots: Vec<Plot>,
    /// What shows the recording at a moment.
    pub(crate) replay: Replay,
}

/// The first number of the files that stand for tracks in the plots: no open file ever
/// gets so large a number. The low [`u32::BITS`] bits of such a number say which track
/// it stands for; the bits between count how often its file was made again. The plots
/// keep their results by number, so a file with other points has another number.
const PLOT_NUMBER_FIRST: u64 = 1 << 63;
/// What is added to the number of a file that is made again.
const PLOT_NUMBER_AGAIN: u64 = 1 << u32::BITS;

/// True when the files with the numbers `a` and `b` stand for the same thing: one open
/// file, or one track of a recording, made again or not.
pub(crate) fn same_file(a: u64, b: u64) -> bool {
    let track = a >= PLOT_NUMBER_FIRST && b >= PLOT_NUMBER_FIRST;
    a == b || track && (a ^ b).is_multiple_of(PLOT_NUMBER_AGAIN)
}

/// One track of a recording as the view Plots takes it: as a file.
pub(crate) struct Plot {
    pub(crate) origin: TrackOrigin,
    /// The revision of the track that the file was made of.
    revision: u64,
    pub(crate) file: OpenFile,
}

/// The ends of the names that the plots give to the tracks of a recording: a name that
/// is cut keeps them whole.
pub(crate) const TRACK_TAILS: [&str; 3] = [RAW_TAIL, PROCESSED_TAIL, UNWEIGHTED_TAIL];
const RAW_TAIL: &str = ", raw";
const PROCESSED_TAIL: &str = ", processed";
pub(crate) const UNWEIGHTED_TAIL: &str = ", no weight";

/// What the plots call the track of `origin` of the entry `name`.
fn plot_name(name: &str, origin: TrackOrigin) -> String {
    let tail = match origin {
        TrackOrigin::Raw(_) => RAW_TAIL,
        TrackOrigin::Processed(_) => PROCESSED_TAIL,
        TrackOrigin::Unweighted(_) => UNWEIGHTED_TAIL,
        // A track of a file is already called by the name of its file.
        TrackOrigin::File(_) | TrackOrigin::Part { .. } => "",
    };
    format!("{name}{tail}")
}

/// Makes `plots` follow the tracks of the entry `id` with the name `name`: a file is
/// made again only when its track changed.
pub(crate) fn follow_plots(plots: &mut Vec<Plot>, tracks: &TrackStore, id: ReceiverId, name: &str) {
    let mut old = std::mem::take(plots);
    let origins = [
        TrackOrigin::Raw(id),
        TrackOrigin::Processed(id),
        TrackOrigin::Unweighted(id),
    ];
    let numbers = (PLOT_NUMBER_FIRST + origins.len() as u64 * id.number() as u64)..;
    for (number, origin) in numbers.zip(origins) {
        let Some(track) = tracks.tracks().iter().find(|t| t.origin() == origin) else {
            continue;
        };
        let kept = old.iter().position(|plot| plot.origin == origin);
        let kept = kept.map(|at| old.swap_remove(at));
        let title = plot_name(name, origin);
        let number = match kept {
            Some(mut plot) if plot.revision == track.revision() => {
                plot.file.rename(title);
                plots.push(plot);
                continue;
            }
            Some(plot) => plot.file.number() + PLOT_NUMBER_AGAIN,
            None => number,
        };
        plots.extend(OpenFile::of_track(number, title, track).map(|file| Plot {
            origin,
            revision: track.revision(),
            file,
        }));
    }
}

/// The data of one stretch of time, as far as it is read.
pub(crate) struct Stretch {
    pub(crate) model: Box<Model>,
    pub(crate) clock: RecordingClock,
    /// The instant of the newest message.
    pub(crate) end_at: Instant,
}

impl Stretch {
    fn new(id: ReceiverId, run: SppRun, base: Instant) -> Stretch {
        let mut model = Box::new(Model::of(id));
        model.history = crate::history::History::whole();
        model.past = Past::none();
        model.satellites.keep_records_of_a_recording();
        model.start_spp(run);
        Stretch {
            model,
            clock: RecordingClock::default(),
            end_at: base,
        }
    }

    /// The data that the views read and the time of the clock, without the samples,
    /// the tracks and the lists of epochs.
    pub(crate) fn brief(&self) -> Stretch {
        Stretch {
            model: Box::new(self.model.seen()),
            clock: self.clock.brief(),
            end_at: self.end_at,
        }
    }

    /// Takes one message and what rtklib2 says after it, at the time of the clock.
    pub(crate) fn take(&mut self, decoded: Decoded, intake: &mut Intake, base: Instant) {
        self.end_at = self.clock.at(base);
        self.model.apply(Event::Message(decoded, self.end_at));
        if let Some(update) = intake.take_spp_update(self.end_at) {
            self.apply_update(update);
        }
    }

    fn apply_update(&mut self, update: SppUpdate) {
        self.model.apply(Event::Spp(update));
    }

    fn epochs(&self) -> usize {
        self.clock.epochs().len()
    }
}

/// What a pass over a recording keeps of one stretch of time.
pub(crate) trait Gather {
    /// Takes the next tick of the log.
    fn on(&mut self, tick: Tick) -> Step;
    /// Takes one message and what rtklib2 says after it.
    fn take(&mut self, decoded: Decoded, intake: &mut Intake);
    /// The epochs of the stretch so far.
    fn epochs(&self) -> usize;
}

/// The longest stretch of a recording, and what the pass read beside it.
pub(crate) struct Longest<G> {
    pub(crate) best: G,
    /// The epochs of all stretches.
    all_epochs: usize,
    jumped: bool,
}

/// Reads `input` from its start as stretches of time: `intake` cuts and decodes its
/// bytes and runs rtklib2 as `run`. The first stretch goes into `first`; `next` makes
/// the one that begins with a frame. The longest stretch is given, of equal ones the
/// first.
pub(crate) fn longest_stretch<G: Gather>(
    mut input: impl Read,
    progress: &Progress,
    intake: &mut Intake,
    run: SppRun,
    first: G,
    mut next: impl FnMut(&Intake, &Frame) -> G,
) -> Result<Longest<G>, Failure> {
    let mut current = first;
    let mut best = None;
    let (mut all_epochs, mut jumped) = (0, false);
    let mut block = vec![0u8; BLOCK_BYTES];
    loop {
        if progress.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let read = match input.read(&mut block) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(solution_file::unreadable(&error, progress)),
        };
        progress.add_done(read as u64);
        intake.push(&block[..read]);
        while let Some((frame, decoded)) = intake.next() {
            let tick = RecordingClock::tick(&frame, &decoded);
            if current.on(tick) == Step::NewStretch {
                all_epochs += current.epochs();
                jumped = true;
                keep_longer(&mut best, current);
                current = next(intake, &frame);
                restart(intake, run, &frame);
                // A new clock takes any tick as part of its stretch.
                current.on(tick);
            }
            current.take(decoded, intake);
        }
    }
    all_epochs += current.epochs();
    keep_longer(&mut best, current);
    let best = best.expect("the last stretch was kept or a longer one");
    Ok(Longest {
        best,
        all_epochs,
        jumped,
    })
}

/// A stretch as the pass reads it, with its states for the moments.
struct Reading {
    stretch: Stretch,
    states: Vec<Kept>,
    /// The place of the last kept state.
    kept_at: u64,
    /// The instant that stands for the first time of the messages.
    base: Instant,
    /// The bytes between two kept states.
    spacing: u64,
}

impl Gather for Reading {
    fn on(&mut self, tick: Tick) -> Step {
        self.stretch.clock.on(tick)
    }

    fn take(&mut self, decoded: Decoded, intake: &mut Intake) {
        self.stretch.take(decoded, intake, self.base);
        self.keep(intake);
    }

    fn epochs(&self) -> usize {
        self.stretch.epochs()
    }
}

impl Reading {
    /// The stretch that begins here: its first state goes on from `intake`, with
    /// `held` as its first frame.
    fn new(
        stretch: Stretch,
        intake: Intake,
        held: Option<Frame>,
        base: Instant,
        spacing: u64,
    ) -> Reading {
        let kept_at = intake.place();
        let mut first = Kept::kept(&stretch, &intake);
        first.held = held;
        Reading {
            stretch,
            states: vec![first],
            kept_at,
            base,
            spacing,
        }
    }

    /// Keeps a state when the spacing of bytes came since the last one.
    fn keep(&mut self, intake: &Intake) {
        if intake.place() - self.kept_at >= self.spacing {
            self.kept_at = intake.place();
            self.states.push(Kept::kept(&self.stretch, intake));
        }
    }
}

/// Keeps `next` when it has more epochs than the best one so far: of equal ones the
/// earlier stays.
fn keep_longer<G: Gather>(best: &mut Option<G>, next: G) {
    if best
        .as_ref()
        .is_none_or(|best| next.epochs() > best.epochs())
    {
        *best = Some(next);
    }
}

/// A run of rtklib2 of a recording, with the weight by signal strength as `weighted`
/// says.
pub(crate) fn run_of(weighted: bool) -> SppRun {
    let mut switch = SppSwitch::new();
    // A switch that is off keeps the weight and starts nothing.
    switch.set_weight(weighted, false);
    let steps = switch.set(true, true);
    let run = steps.into_iter().find_map(|step| match step {
        SwitchStep::Start(run) => Some(run),
        _ => None,
    });
    run.expect("a switch that goes on starts a run")
}

fn unread(failure: Failure) -> Unread {
    match failure {
        Failure::Message(text) => Unread::Text(text),
        // Only an entry that is gone cancels the work, so nobody reads this.
        Failure::Cancelled => Unread::Text(String::new()),
    }
}

/// The run of the first pass: with the weight as the program starts.
fn first_run() -> SppRun {
    run_of(WEIGHT_AT_START)
}

/// Reads the recording at `path` for the entry `id`. `base` stands for the first time of
/// its messages.
pub(crate) fn read(
    path: &Path,
    id: ReceiverId,
    base: Instant,
    progress: &Progress,
) -> Result<Pass, Unread> {
    read_spaced(path, id, base, progress, replay::spacing)
}

/// [`read`] with `spacing`, which gives the bytes between two kept states of a file.
pub(crate) fn read_spaced(
    path: &Path,
    id: ReceiverId,
    base: Instant,
    progress: &Progress,
    spacing: fn(u64) -> u64,
) -> Result<Pass, Unread> {
    let file = solution_file::regular_file(path, progress).map_err(unread)?;
    let changed = file.metadata().ok().and_then(|data| data.modified().ok());
    let spacing = spacing(progress.total());
    // The length at the start: a file that grows is read as it was.
    let input = file.take(progress.total());
    let run = first_run();
    let mut intake = Intake::new();
    intake.start_spp(run);
    let first = Stretch::new(id, run, base);
    let first = Reading::new(first, intake.cut(), None, base, spacing);
    let next = |intake: &Intake, frame: &Frame| {
        let stretch = Stretch::new(id, run, base);
        let mut here = intake.cut();
        here.start_spp(run);
        Reading::new(stretch, here, Some(frame.clone()), base, spacing)
    };
    let longest =
        longest_stretch(input, progress, &mut intake, run, first, next).map_err(unread)?;
    let Longest {
        best,
        all_epochs,
        jumped,
    } = longest;
    let Reading {
        stretch, states, ..
    } = best;
    let (Some(start), Some(end)) = (stretch.clock.start(), stretch.clock.time()) else {
        return Err(Unread::NoTime);
    };
    let left_out = jumped.then(|| all_epochs - stretch.epochs());
    let mut model = stretch.model;
    let (bytes_read, reader) = intake.counters();
    model.apply(Event::Stats(StreamStats {
        bytes_read,
        reader,
        dropped_events: 0,
        recorded_bytes: 0,
    }));
    model.mark_ended(stretch.end_at);
    // After the last message: an old answer in the log writes a status.
    NOTHING_SENT_TEXT.clone_into(&mut model.status);
    let lengths = [TrackOrigin::Raw(id), TrackOrigin::Processed(id)].map(|origin| {
        let track = model.tracks.tracks().iter().find(|t| t.origin() == origin);
        track.map_or(0, |track| track.len())
    });
    let facts = Facts {
        start,
        end,
        bytes: bytes_read,
        positions: lengths[0].max(lengths[1]),
        left_out,
    };
    let mut plots = Vec::new();
    follow_plots(&mut plots, &model.tracks, id, "");
    let source = replay::Source {
        path: path.to_owned(),
        len: bytes_read,
        changed,
        base,
        start,
    };
    let replay = Replay::new(source, states, stretch.clock.epochs(), &model);
    Ok(Pass {
        model,
        facts,
        plots,
        replay,
    })
}

/// Starts rtklib2 again for a new stretch, with the frame that began it: the session of
/// the stretch before had it already.
fn restart(intake: &mut Intake, run: SppRun, frame: &Frame) {
    intake.start_spp(run);
    if let Some(feed) = intake.spp.as_mut() {
        feed.push_frame(frame);
    }
}

/// The file of a recording and how far the program got with it.
pub(crate) struct Recording {
    path: PathBuf,
    /// The instant that stands for the first time of the messages.
    base: Instant,
    pub(crate) state: State,
    /// The moments of a recording that was read.
    pub(crate) replay: Option<Box<Replay>>,
    /// The computation without the weight.
    pub(crate) again: Again,
}

/// Where the reading of a recording stands.
pub(crate) enum State {
    Waiting,
    Reading(Job<Result<Pass, Unread>>),
    Ready(Facts),
    Failed(Unread),
}

impl Recording {
    /// The recording at `path`, which waits to be read.
    pub(crate) fn new(path: PathBuf, base: Instant) -> Recording {
        Recording {
            path,
            base,
            state: State::Waiting,
            replay: None,
            again: Again::Idle,
        }
    }

    pub(crate) fn is_waiting(&self) -> bool {
        matches!(self.state, State::Waiting)
    }

    pub(crate) fn is_reading(&self) -> bool {
        matches!(self.state, State::Reading(_))
    }

    /// Wishes the views of `model` to show the recording at `to`; `None`: its end.
    pub(crate) fn wish(&mut self, to: Option<Time>, model: &mut Model, wake: Wake) {
        if let Some(replay) = &mut self.replay {
            replay.wish(to, model, wake);
        }
    }

    /// The facts of a recording that was read.
    pub(crate) fn facts(&self) -> Option<&Facts> {
        match &self.state {
            State::Ready(facts) => Some(facts),
            _ => None,
        }
    }

    /// The path of the file.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Starts to read a recording that waits, for the entry `id`.
    pub(crate) fn start(&mut self, id: ReceiverId) {
        if !self.is_waiting() {
            return;
        }
        let (path, base) = (self.path.clone(), self.base);
        let job = Job::start(
            "open-recording",
            move |progress| read(&path, id, base, progress),
            // The window is painted again after a while as long as a recording is read.
            || {},
        );
        self.state = State::Reading(job);
    }

    /// Takes the result of the reading when it is there: the data of the entry and its
    /// tracks for the plots. It never waits.
    pub(crate) fn poll(&mut self) -> Option<(Box<Model>, Vec<Plot>)> {
        let State::Reading(job) = &mut self.state else {
            return None;
        };
        let (state, data) = match job.poll() {
            Polled::Running => return None,
            Polled::Done(Ok(pass)) => {
                self.replay = Some(Box::new(pass.replay));
                (State::Ready(pass.facts), Some((pass.model, pass.plots)))
            }
            Polled::Done(Err(unread)) => (State::Failed(unread), None),
            Polled::Failed => (State::Failed(Unread::Text(FAILED_TEXT.to_owned())), None),
        };
        self.state = state;
        data
    }
}
