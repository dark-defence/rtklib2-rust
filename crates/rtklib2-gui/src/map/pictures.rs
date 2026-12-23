//! The pictures of map tiles: which are kept, which are asked for and in what order,
//! and the threads that ask.
//!
//! Pictures live in memory only: nothing is written to disk, and only tiles that the
//! view asks for are fetched. No address leaves this module, as it tells which place
//! the user looks at.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use super::source::{Source, TileId};
use crate::net::Answer;

/// The first pause of a source that gives no answer or is busy, and the longest.
const PAUSE_FIRST: Duration = Duration::from_secs(2);
const PAUSE_MAX: Duration = Duration::from_secs(60);

/// The first pause of a source that refuses the program, and the longest.
const REFUSED_PAUSE_FIRST: Duration = Duration::from_secs(60);
const REFUSED_PAUSE_MAX: Duration = Duration::from_secs(600);

/// The longest pause that a busy service can ask for.
const ASKED_PAUSE_MAX: Duration = Duration::from_secs(600);

/// One picture to ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Job {
    source: &'static Source,
    tile: TileId,
}

/// How a source answers at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceState {
    Working,
    Busy,
    NoAnswer,
    Refused,
}

/// A source that failed is left alone for a time, then asked for one picture.
struct Pause {
    kind: SourceState,
    /// The own length of this pause, which the next one doubles.
    step: Duration,
    until: Instant,
    /// The picture that is asked for after the pause.
    probe: Option<TileId>,
}

/// What a thread does next.
#[derive(Debug, PartialEq)]
enum Next {
    Job(Job),
    /// Waits, at most until the end of a pause.
    Wait(Instant),
    /// Waits for a change.
    Idle,
    End,
}

/// The pictures that wait to be asked for, and the pauses of the sources. It has no
/// thread and no clock: the time comes in.
#[derive(Default)]
struct Queue {
    waiting: VecDeque<Job>,
    running: HashSet<Job>,
    pauses: HashMap<&'static Source, Pause>,
    closed: bool,
}

impl Queue {
    /// Puts `jobs` in place of all that wait. A running one is not asked again.
    fn replace(&mut self, jobs: Vec<Job>) {
        self.waiting = jobs
            .into_iter()
            .filter(|job| !self.running.contains(job))
            .collect();
    }

    /// The first waiting job whose source may be asked at `now`.
    fn next(&mut self, now: Instant) -> Next {
        if self.closed {
            return Next::End;
        }
        let mut wake: Option<Instant> = None;
        let mut found = None;
        for (index, job) in self.waiting.iter().enumerate() {
            match self.pauses.get_mut(job.source) {
                Some(pause) if pause.until > now => {
                    wake = Some(wake.map_or(pause.until, |wake| wake.min(pause.until)));
                    continue;
                }
                // The answer of the one picture after the pause decides.
                Some(pause) if pause.probe.is_some() => continue,
                Some(pause) => pause.probe = Some(job.tile),
                None => {}
            }
            found = Some(index);
            break;
        }
        match found.and_then(|index| self.waiting.remove(index)) {
            Some(job) => {
                self.running.insert(job);
                Next::Job(job)
            }
            None => wake.map_or(Next::Idle, Next::Wait),
        }
    }

    /// Takes the answer for `job` into the pause of its source.
    fn report(&mut self, job: Job, answer: &Answer, now: Instant) {
        self.running.remove(&job);
        let pause = self.pauses.get(job.source);
        let probe = pause.is_some_and(|pause| pause.probe == Some(job.tile));
        let (kind, asked) = match answer {
            Answer::Picture(_) | Answer::Missing => {
                if probe {
                    self.pauses.remove(job.source);
                }
                return;
            }
            // An unusable picture is no failure of the source, but it ends no pause.
            Answer::Bad => match pause {
                Some(pause) if probe => (pause.kind, None),
                _ => return,
            },
            Answer::Busy(asked) => (SourceState::Busy, *asked),
            Answer::NoAnswer => (SourceState::NoAnswer, None),
            Answer::Refused => (SourceState::Refused, None),
        };
        // Requests that ran at the first failure do not make the pause longer.
        if pause.is_some() && !probe {
            return;
        }
        let (first, longest) = match kind {
            SourceState::Refused => (REFUSED_PAUSE_FIRST, REFUSED_PAUSE_MAX),
            _ => (PAUSE_FIRST, PAUSE_MAX),
        };
        let step = pause.map_or(first, |pause| (pause.step * 2).clamp(first, longest));
        let length = asked.map_or(step, |asked| asked.min(ASKED_PAUSE_MAX).max(step));
        let pause = Pause {
            kind,
            step,
            until: now + length,
            probe: None,
        };
        self.pauses.insert(job.source, pause);
    }

    /// The failure of `source`, while it is paused or still has to be asked again.
    fn state(&self, source: &Source, now: Instant) -> SourceState {
        let asked = self.waiting.iter().any(|job| job.source == source);
        match self.pauses.get(source) {
            Some(pause) if now < pause.until || pause.probe.is_some() || asked => pause.kind,
            _ => SourceState::Working,
        }
    }

    fn close(&mut self) {
        self.closed = true;
        self.waiting.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::source::Detail;

    /// A made-up source; its address names a port of this computer.
    fn source(address: String) -> &'static Source {
        Box::leak(Box::new(Source {
            name: "test",
            service: "test",
            provider: "test",
            address: address.leak(),
            level_max: 23,
            attribution: "",
            detail: Detail::Pixels,
            dark: false,
        }))
    }

    /// A source that nobody asks.
    fn silent(name: &str) -> &'static Source {
        source(format!("http://127.0.0.1:1/{name}/{{z}}/{{y}}/{{x}}"))
    }

    fn tile(z: u8, x: u32) -> TileId {
        TileId { z, x, y: 0 }
    }

    fn job(source: &'static Source, z: u8, x: u32) -> Job {
        Job {
            source,
            tile: tile(z, x),
        }
    }

    fn seconds(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    /// Asks the queue for its next job at `now`, which must be there.
    fn taken(queue: &mut Queue, now: Instant) -> Job {
        match queue.next(now) {
            Next::Job(job) => job,
            other => panic!("no job: {other:?}"),
        }
    }

    #[test]
    fn jobs_go_out_in_order_and_a_new_list_drops_the_waiting_ones() {
        let source = silent("a");
        let [a, b, c] = [1, 2, 3].map(|x| job(source, 4, x));
        let now = Instant::now();
        let mut queue = Queue::default();
        assert_eq!(queue.next(now), Next::Idle);
        queue.replace(vec![a, b]);
        assert_eq!(taken(&mut queue, now), a);
        queue.replace(vec![a, c]);
        assert_eq!(taken(&mut queue, now), c);
        assert_eq!(queue.next(now), Next::Idle);
        queue.close();
        queue.replace(vec![b]);
        assert_eq!(queue.next(now), Next::End);
    }

    /// Takes one job of `queue` and gives it `answer`. Returns the pause that follows.
    fn failed(queue: &mut Queue, job: Job, answer: Answer, now: &mut Instant) -> u64 {
        queue.replace(vec![job]);
        assert_eq!(taken(queue, *now), job);
        queue.report(job, &answer, *now);
        queue.replace(vec![job]);
        let Next::Wait(until) = queue.next(*now) else {
            panic!("no pause");
        };
        let length = until - *now;
        *now = until;
        length.as_secs()
    }

    #[test]
    fn a_pause_doubles_up_to_its_limit() {
        let job = job(silent("a"), 4, 1);
        let mut now = Instant::now();
        let mut queue = Queue::default();
        let lengths: Vec<u64> = (0..7)
            .map(|_| failed(&mut queue, job, Answer::NoAnswer, &mut now))
            .collect();
        assert_eq!(lengths, [2, 4, 8, 16, 32, 60, 60]);

        let mut queue = Queue::default();
        let asked = Answer::Busy(Some(seconds(7)));
        assert_eq!(failed(&mut queue, job, asked, &mut now), 7);
        assert_eq!(failed(&mut queue, job, Answer::Busy(None), &mut now), 4);
        let long = Answer::Busy(Some(seconds(3600)));
        assert_eq!(failed(&mut queue, job, long, &mut now), 600);
        // An unusable picture after the pause does not end it.
        assert_eq!(failed(&mut queue, job, Answer::Bad, &mut now), 16);

        let mut queue = Queue::default();
        let lengths: Vec<u64> = (0..5)
            .map(|_| failed(&mut queue, job, Answer::Refused, &mut now))
            .collect();
        assert_eq!(lengths, [60, 120, 240, 480, 600]);
    }

    #[test]
    fn after_a_pause_one_picture_decides() {
        let source = silent("a");
        let other = silent("b");
        let jobs: Vec<Job> = (0..8).map(|x| job(source, 4, x)).collect();
        let now = Instant::now();
        let mut queue = Queue::default();
        queue.replace(jobs.clone());
        let running: Vec<Job> = (0..6).map(|_| taken(&mut queue, now)).collect();
        // Six failures of requests that ran together are one step.
        for job in &running {
            queue.report(*job, &Answer::NoAnswer, now);
        }
        assert_eq!(queue.state(source, now), SourceState::NoAnswer);
        assert_eq!(queue.next(now), Next::Wait(now + PAUSE_FIRST));
        // Another source goes on.
        queue.replace(vec![jobs[0], jobs[1], job(other, 4, 0)]);
        assert_eq!(taken(&mut queue, now), job(other, 4, 0));
        let later = now + PAUSE_FIRST;
        assert_eq!(taken(&mut queue, later), jobs[0]);
        assert_eq!(queue.next(later), Next::Idle);
        assert_eq!(queue.state(source, later), SourceState::NoAnswer);
        queue.report(jobs[0], &Answer::Missing, later);
        assert_eq!(queue.state(source, later), SourceState::Working);
        queue.replace(jobs[1..4].to_vec());
        for job in &jobs[1..4] {
            assert_eq!(taken(&mut queue, later), *job);
        }
        // With nothing to ask, a pause that ran out says nothing.
        queue.report(jobs[1], &Answer::Refused, later);
        assert_eq!(queue.state(source, later), SourceState::Refused);
        let end = later + REFUSED_PAUSE_FIRST;
        assert_eq!(queue.state(source, end), SourceState::Working);
    }
}
