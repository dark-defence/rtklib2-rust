//! A recording at a moment. The pass that reads a recording keeps states of the data at
//! places of the file; a moment is made from the nearest state before it and the bytes
//! of the file up to it, in a thread of its own. The newest wish for a moment counts:
//! the ones before it are not worked out. The file is only read, and it has no drawing
//! code.

use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use rtklib2_core::time::Time;
use rtklib2_formats::ubx::Frame;

use crate::compare::usual_step;
use crate::cursor::FileEpochs;
use crate::intake::{Intake, frame_len};
use crate::job::{Job, Polled, Progress};
use crate::live_spp::PAIR_GAP;
use crate::message::Decoded;
use crate::model::Model;
use crate::recording::{BLOCK_BYTES, Stretch};
use crate::recording_clock::{RecordingClock, Step};
use crate::session::{Event, StreamStats};
use crate::solution_file;

#[cfg(test)]
pub(crate) mod tests;

/// The fewest bytes of the file between two kept states (start value, `untested`).
const SPACING_LEAST: u64 = 256 * 1024;

/// A large file has at most this many kept states after its first one (start value,
/// `untested`).
const STATES_AFTER_FIRST_MOST: u64 = 200;

/// The bytes between two kept states of a file of `len` bytes.
pub(crate) fn spacing(len: u64) -> u64 {
    len.div_ceil(STATES_AFTER_FIRST_MOST).max(SPACING_LEAST)
}

/// All that is needed to go on from one place of a recording.
pub(crate) struct State {
    pub(crate) stretch: Stretch,
    pub(crate) intake: Intake,
    /// A frame that was cut from the bytes and is not part of the data.
    pub(crate) held: Option<Frame>,
}

impl State {
    /// A state to keep, at a frame border.
    pub(crate) fn kept(stretch: &Stretch, intake: &Intake) -> State {
        State {
            stretch: stretch.brief(),
            intake: intake.cut(),
            held: None,
        }
    }

    /// A copy of a kept state, which holds no byte of the file.
    fn copy(&self) -> State {
        State {
            stretch: self.stretch.brief(),
            intake: self.intake.cut(),
            held: self.held.clone(),
        }
    }

    /// The time of the newest message; `None` before the first full time.
    fn time(&self) -> Option<Time> {
        self.stretch.clock.time()
    }

    /// Takes the frames up to the time `to`, with those of the same epoch, and stops
    /// before the first later one. `input` gives the bytes of the file from
    /// [`Intake::pushed`] on. `None` when the file is not read.
    fn go(
        &mut self,
        input: &mut impl Read,
        to: Time,
        base: Instant,
        progress: &Progress,
    ) -> Option<()> {
        let gap_s = PAIR_GAP.as_secs_f64();
        let mut block = vec![0u8; BLOCK_BYTES];
        loop {
            let frame = match self.held.take().or_else(|| self.intake.next_frame()) {
                Some(frame) => frame,
                None => {
                    if progress.is_cancelled() {
                        return None;
                    }
                    match input.read(&mut block) {
                        Ok(0) => return Some(()),
                        Ok(read) => self.intake.push(&block[..read]),
                        Err(error) if error.kind() == ErrorKind::Interrupted => {}
                        Err(_) => return None,
                    }
                    continue;
                }
            };
            let decoded = Decoded::from_frame(&frame);
            let tick = RecordingClock::tick(&frame, &decoded);
            let clock = &mut self.stretch.clock;
            let later = clock.time_of(tick).is_some_and(|time| time - to > gap_s);
            // A time that jumps ends the stretch that is shown.
            if later || clock.on(tick) == Step::NewStretch {
                self.held = Some(frame);
                return Some(());
            }
            self.intake.feed(&frame);
            self.stretch.take(decoded, &mut self.intake, base);
        }
    }

    /// The data that the views read, with the counters of the frames that are part of
    /// it.
    fn seen(&self) -> Box<Model> {
        let mut seen = Box::new(self.stretch.model.seen());
        let (_, mut reader) = self.intake.counters();
        let mut bytes_read = self.intake.place();
        if let Some(held) = &self.held {
            bytes_read -= frame_len(held);
            reader.frames -= 1;
        }
        seen.apply(Event::Stats(StreamStats {
            bytes_read,
            reader,
            dropped_events: 0,
            recorded_bytes: 0,
        }));
        seen
    }
}

/// The file of a recording as it was when it was read.
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    pub(crate) len: u64,
    pub(crate) changed: Option<SystemTime>,
    /// The instant that stands for `start`.
    pub(crate) base: Instant,
    /// The first time of what is shown.
    pub(crate) start: Time,
}

impl Source {
    /// The file, when it can still be the one that was read.
    pub(crate) fn open(&self, progress: &Progress) -> Option<File> {
        let file = solution_file::regular_file(&self.path, progress).ok()?;
        let now = file.metadata().ok()?;
        let same = now.len() >= self.len && now.modified().ok() == self.changed;
        same.then_some(file)
    }

    /// The instant of the values at the time `to`.
    fn instant(&self, to: Time) -> Instant {
        self.base + Duration::try_from_secs_f64(to - self.start).unwrap_or_default()
    }
}

/// The data of a moment.
pub(crate) struct Moment {
    pub(crate) seen: Box<Model>,
    /// The time at which the values are seen.
    pub(crate) at: Instant,
}

/// Goes on from `state` to the time `to`; `None` when the file of `source` changed or
/// is not read.
fn jump(source: &Source, mut state: State, to: Time, progress: &Progress) -> Option<Jumped> {
    let mut file = source.open(progress)?;
    let from = state.intake.pushed();
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut input = file.take(source.len.saturating_sub(from));
    state.go(&mut input, to, source.base, progress)?;
    let seen = state.seen();
    // The samples of the views over time are those of the whole recording.
    state.stretch = state.stretch.brief();
    let at = source.instant(to).max(state.stretch.end_at);
    Some((Box::new(state), Moment { seen, at }))
}

type Jumped = (Box<State>, Moment);

/// The times of the epochs of a recording, as the time bar takes them.
#[derive(Clone)]
pub(crate) struct Timeline {
    origin: Time,
    /// Seconds from `origin`, in rising order.
    times: Arc<[f64]>,
    step_s: Option<f64>,
}

impl Timeline {
    /// Whether there are two or more epochs, so that the bar has something to choose.
    pub(crate) fn has_choice(&self) -> bool {
        self.times.len() > 1
    }

    fn new(origin: Time, epochs: &[Time]) -> Timeline {
        let times: Arc<[f64]> = epochs.iter().map(|&epoch| epoch - origin).collect();
        let step_s = usual_step(&times);
        Timeline {
            origin,
            times,
            step_s,
        }
    }

    /// The layer of the moments of the recording.
    pub(crate) fn layer(&self) -> FileEpochs<'_> {
        FileEpochs {
            midnight: self.origin,
            times: &self.times,
            step_s: self.step_s,
        }
    }
}

struct Running {
    to: Time,
    job: Job<Option<Jumped>>,
}

/// What wakes the window when a moment is there.
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

/// The moments of one recording.
pub(crate) struct Replay {
    source: Arc<Source>,
    /// The kept states, the first one of the stretch at the start, in the order of
    /// their places.
    states: Vec<State>,
    timeline: Timeline,
    /// The data of the views at the end of the recording.
    end: Box<Model>,
    /// The state of the last moment, with its time.
    last: Option<(Time, Box<State>)>,
    running: Option<Running>,
    /// The newest wish that waits for the running job.
    wish: Option<Time>,
    /// Whether a job was ended for a wish that went forward, since the last moment.
    ran_past: bool,
    /// The time and the instant of the moment that the views hold; `None` at the end.
    shown: Option<(Time, Instant)>,
    /// The file was changed or removed: no more moments are made.
    changed: bool,
    wake: Wake,
    /// A test locks this to hold the jobs back.
    #[cfg(test)]
    pub(crate) hold: Arc<std::sync::Mutex<()>>,
    /// The times of the jobs that were started.
    #[cfg(test)]
    pub(crate) started: Vec<Time>,
}

impl Replay {
    /// The moments of the recording of `source`, read with the kept `states`, whose
    /// epochs are at `epochs` and whose data at the end is that of `end`.
    pub(crate) fn new(source: Source, states: Vec<State>, epochs: &[Time], end: &Model) -> Replay {
        Replay {
            timeline: Timeline::new(source.start, epochs),
            source: Arc::new(source),
            states,
            end: Box::new(end.seen()),
            last: None,
            running: None,
            wish: None,
            ran_past: false,
            shown: None,
            changed: false,
            wake: Arc::new(|| {}),
            #[cfg(test)]
            hold: Arc::default(),
            #[cfg(test)]
            started: Vec::new(),
        }
    }

    /// The file as it was when it was read.
    pub(crate) fn source(&self) -> &Arc<Source> {
        &self.source
    }

    pub(crate) fn timeline(&self) -> &Timeline {
        &self.timeline
    }

    /// The time and the instant of the moment in the views; `None` at the end.
    pub(crate) fn shown(&self) -> Option<(Time, Instant)> {
        self.shown
    }

    pub(crate) fn changed(&self) -> bool {
        self.changed
    }

    /// Whether rtklib2 had an epoch anywhere in the recording.
    pub(crate) fn has_epochs(&self) -> bool {
        let spp = &self.end.spp;
        // A calculation that stopped keeps no newest epoch.
        spp.newest().is_some() || spp.stopped().is_some()
    }

    /// True while a moment is worked out.
    #[cfg(test)]
    pub(crate) fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Wishes the views of `model` to show the moment `to`; `None`: the end.
    pub(crate) fn wish(&mut self, to: Option<Time>, model: &mut Model, wake: Wake) {
        self.wake = wake;
        self.wish = None;
        let Some(to) = to else {
            self.running = None;
            self.ran_past = false;
            if self.shown.take().is_some() {
                model.see(self.end.seen());
            }
            return;
        };
        let shown = self.shown.map(|(time, _)| time);
        if self.changed {
            return;
        }
        match &self.running {
            None if shown == Some(to) => {}
            None => self.start(to),
            Some(running) if running.to == to => {}
            Some(_) if shown == Some(to) => self.running = None,
            // A job that goes past the wish is not worth its end.
            Some(running) if to < running.to => self.start(to),
            // Nor one with a kept state between its end and the wish. But a time
            // that runs fast passes such states all the time: the next job is then
            // left to end, so that there is a moment to see.
            Some(running) if !self.ran_past && self.has_state_between(running.to, to) => {
                self.ran_past = true;
                self.start(to);
            }
            Some(_) => self.wish = Some(to),
        }
    }

    fn has_state_between(&self, after: Time, to: Time) -> bool {
        let times = self.states.iter().filter_map(State::time);
        times.into_iter().any(|time| time > after && time <= to)
    }

    /// The state to go on from to `to`: that of the last moment when it lies before
    /// `to` and is nearer than the last kept state before it, else a copy of that.
    fn start_state(&mut self, to: Time) -> State {
        let kept = self
            .states
            .iter()
            .rposition(|state| state.time().is_none_or(|time| time <= to));
        let kept = &self.states[kept.unwrap_or(0)];
        let nearer = self.last.as_ref().is_some_and(|(at, state)| {
            *at <= to && kept.time().is_none_or(|kept| state.time() >= Some(kept))
        });
        match self.last.take() {
            Some((_, state)) if nearer => *state,
            last => {
                self.last = last;
                kept.copy()
            }
        }
    }

    fn start(&mut self, to: Time) {
        #[cfg(test)]
        self.started.push(to);
        let state = self.start_state(to);
        let (source, wake) = (Arc::clone(&self.source), Arc::clone(&self.wake));
        #[cfg(test)]
        let hold = Arc::clone(&self.hold);
        let job = Job::start(
            "replay-moment",
            move |progress| {
                #[cfg(test)]
                drop(hold.lock());
                jump(&source, state, to, progress)
            },
            move || wake(),
        );
        self.running = Some(Running { to, job });
    }

    /// Puts a moment that is there into the views of `model`, and starts the one that
    /// was wished meanwhile. It never waits.
    pub(crate) fn poll(&mut self, model: &mut Model) {
        let Some(running) = &mut self.running else {
            return;
        };
        match running.job.poll() {
            Polled::Running => return,
            Polled::Done(Some((state, moment))) => {
                self.ran_past = false;
                model.see(*moment.seen);
                self.shown = Some((running.to, moment.at));
                self.last = Some((running.to, state));
            }
            Polled::Done(None) | Polled::Failed => self.changed = true,
        }
        self.running = None;
        if let Some(to) = self.wish.take()
            && !self.changed
            && self.shown.map(|(time, _)| time) != Some(to)
        {
            self.start(to);
        }
    }
}
