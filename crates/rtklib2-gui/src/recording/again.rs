//! The second computation of a recording, without the weight by signal strength. It
//! reads the file once more, as the first pass does, and keeps the positions of
//! rtklib2 alone. The file is only read, nothing goes to a receiver, and it has no
//! drawing code.

use std::io::Read;
use std::sync::Arc;
use std::time::Instant;

use rtklib2_formats::ubx::Frame;

use super::{CHANGED_TEXT, FAILED_TEXT, Gather, Recording, longest_stretch, run_of};
use crate::intake::Intake;
use crate::job::{Job, Polled, Progress};
use crate::message::Decoded;
use crate::receivers::ReceiverId;
use crate::recording_clock::{RecordingClock, Step, Tick};
use crate::replay::Source;
use crate::solution_file::Failure;
use crate::track::{TrackOrigin, TrackStore, solution_points};

/// Where the second computation of a recording stands. When it is done, its track is in
/// the data of the entry and this is [`Again::Idle`] again.
pub(crate) enum Again {
    /// Nothing runs.
    Idle,
    /// It waits for the reading that runs now.
    Waiting,
    Running(Job<Result<TrackStore, String>>),
    /// It gave no track: why.
    Failed(String),
}

/// What the second pass keeps of a stretch.
struct Positions {
    id: ReceiverId,
    clock: RecordingClock,
    /// The instant that stands for the first time of the messages.
    base: Instant,
    tracks: TrackStore,
}

impl Positions {
    fn new(id: ReceiverId, base: Instant) -> Positions {
        Positions {
            id,
            clock: RecordingClock::default(),
            base,
            tracks: TrackStore::default(),
        }
    }
}

impl Gather for Positions {
    fn on(&mut self, tick: Tick) -> Step {
        self.clock.on(tick)
    }

    fn take(&mut self, _: Decoded, intake: &mut Intake) {
        let at = self.clock.at(self.base);
        if let Some(update) = intake.take_spp_update(at) {
            for point in solution_points(&update) {
                let origin = TrackOrigin::Unweighted(self.id);
                self.tracks.push(origin, point, update.arrived);
            }
        }
    }

    fn epochs(&self) -> usize {
        self.clock.epochs().len()
    }
}

/// What the row says when the second computation gives no position.
const NO_POSITION_TEXT: &str = "Without the weight there is no position in this recording.";

/// The track of the recording of `source` without the weight, for the entry `id`. The
/// stretch of time is the one that the first pass shows. `read` runs between the reading
/// and the check that the file is still the same.
fn compute(
    source: &Source,
    id: ReceiverId,
    progress: &Progress,
    read: impl FnOnce(),
) -> Result<TrackStore, String> {
    let gone = || CHANGED_TEXT.to_owned();
    let file = source.open(progress).ok_or_else(gone)?;
    progress.set_total(source.len);
    let run = run_of(false);
    let mut intake = Intake::new();
    intake.start_spp(run);
    let new = || Positions::new(id, source.base);
    let input = file.take(source.len);
    let longest = longest_stretch(
        input,
        progress,
        &mut intake,
        run,
        new(),
        |_: &Intake, _: &Frame| new(),
    );
    let best = longest.map_err(|failure| match failure {
        Failure::Message(text) => text,
        Failure::Cancelled => String::new(),
    })?;
    read();
    // A file that was written meanwhile is not the one of the first track.
    source.open(progress).ok_or_else(gone)?;
    let tracks = best.best.tracks;
    if tracks.tracks().is_empty() {
        return Err(NO_POSITION_TEXT.to_owned());
    }
    Ok(tracks)
}

impl Recording {
    /// Asks for the second computation of a recording that was read.
    pub(crate) fn compute_again(&mut self) {
        if self.replay.is_some() && matches!(self.again, Again::Idle | Again::Failed(_)) {
            self.again = Again::Waiting;
        }
    }

    /// Ends the second computation; a job that runs is told to stop.
    pub(crate) fn drop_again(&mut self) {
        self.again = Again::Idle;
    }

    /// Starts the second computation that waits, for the entry `id`.
    pub(crate) fn start_again(&mut self, id: ReceiverId) {
        let (Again::Waiting, Some(replay)) = (&self.again, &self.replay) else {
            return;
        };
        let source = Arc::clone(replay.source());
        let job = Job::start(
            "recording-again",
            move |progress| compute(&source, id, progress, || {}),
            // The window is painted again after a while as long as this runs.
            || {},
        );
        self.again = Again::Running(job);
    }

    /// Takes the track of the second computation when it is there. It never waits.
    pub(crate) fn poll_again(&mut self) -> Option<TrackStore> {
        let Again::Running(job) = &mut self.again else {
            return None;
        };
        let (again, track) = match job.poll() {
            Polled::Running => return None,
            Polled::Done(Ok(track)) => (Again::Idle, Some(track)),
            Polled::Done(Err(text)) => (Again::Failed(text), None),
            Polled::Failed => (Again::Failed(FAILED_TEXT.to_owned()), None),
        };
        self.again = again;
        track
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rtklib2_core::time::Time;

    use super::*;
    use crate::intake::tests::LOG;
    use crate::recording::tests::{LogFile, stretch};

    /// The file of `log` as it is now, as a recording that was read keeps it.
    fn source(log: &LogFile) -> Source {
        let data = std::fs::metadata(log.path()).expect("the file");
        Source {
            path: log.path(),
            len: data.len(),
            changed: data.modified().ok(),
            base: Instant::now(),
            start: Time::from_gps_week(1316, 0.0).expect("a time"),
        }
    }

    fn run(source: &Source, read: impl FnOnce()) -> Result<TrackStore, String> {
        compute(source, ReceiverId::FIRST, &Progress::default(), read)
    }

    #[test]
    fn a_file_that_changes_while_it_is_read_gives_no_track() {
        let log = LogFile::new("again-while", LOG);
        let source = source(&log);
        assert!(run(&source, || {}).is_ok());
        let changed = run(&source, || {
            std::thread::sleep(Duration::from_millis(20));
            std::fs::write(log.path(), LOG).expect("written again");
        });
        assert_eq!(changed.err().as_deref(), Some(CHANGED_TEXT));
    }

    #[test]
    fn a_run_with_no_position_says_so() {
        let log = LogFile::new("again-empty", &stretch(100, 8));
        let found = run(&source(&log), || {});
        assert_eq!(found.err().as_deref(), Some(NO_POSITION_TEXT));
    }
}
