//! The pictures of map tiles: which are kept, which are asked for and in what order,
//! and the threads that ask.
//!
//! Pictures live in memory only: nothing is written to disk, and only tiles that the
//! view asks for are fetched. No address leaves this module, as it tells which place
//! the user looks at.

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;

use super::source::{Source, TileId};
use crate::net::{self, Answer};

/// The most pictures that are kept, 96 MiB of texture (`untested`). More are kept only
/// while one frame shows more.
const PICTURES_MAX: usize = 384;

/// The most tiles without a picture that are remembered.
const MISSING_MAX: usize = 4_096;

/// How long a tile with an unusable picture is not asked again.
const BAD_TIME: Duration = Duration::from_secs(60);

/// The most arrived pictures that become textures in one frame, 2 MiB (`untested`).
const UPLOADS_PER_FRAME: usize = 8;

/// The threads that ask for pictures (`untested`).
const THREADS: u8 = 6;

/// While no coarser picture covers a tile, the tile this many levels up is asked first:
/// few pictures then cover the view at once.
const COARSE_LEVELS_UP: u8 = 3;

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
    /// A proxy is set that cannot be read, so nobody is asked.
    UnreadableProxy,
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

/// What is known about one tile.
enum Entry {
    Picture {
        texture: egui::TextureHandle,
        /// The last frame that showed it.
        used: u64,
    },
    Missing,
    Bad {
        until: Instant,
    },
}

/// The pictures and answers that are remembered.
#[derive(Default)]
struct Memory {
    entries: HashMap<Job, Entry>,
    frame: u64,
    missing: usize,
}

impl Memory {
    fn loaded(&self, job: Job) -> bool {
        matches!(self.entries.get(&job), Some(Entry::Picture { .. }))
    }

    /// Whether a picture of a coarser tile covers `job`.
    fn covered(&self, job: Job) -> bool {
        std::iter::successors(job.tile.parent(), |tile| tile.parent())
            .any(|tile| self.loaded(Job { tile, ..job }))
    }

    /// `job`, or the nearest coarser tile that is not known to lack a picture.
    fn present(&self, job: Job) -> Option<Job> {
        std::iter::successors(Some(job.tile), |tile| tile.parent())
            .map(|tile| Job { tile, ..job })
            .find(|job| !matches!(self.entries.get(job), Some(Entry::Missing)))
    }

    /// Whether `job` still has to be asked for.
    fn wanted(&self, job: Job, now: Instant) -> bool {
        match self.entries.get(&job) {
            None => true,
            Some(Entry::Bad { until }) => *until <= now,
            Some(Entry::Picture { .. } | Entry::Missing) => false,
        }
    }

    fn set_missing(&mut self, job: Job) {
        if self.missing == MISSING_MAX {
            self.entries
                .retain(|_, entry| !matches!(entry, Entry::Missing));
            self.missing = 0;
        }
        self.missing += 1;
        self.entries.insert(job, Entry::Missing);
    }

    /// Forgets the pictures that were not shown for the longest time, down to
    /// [`PICTURES_MAX`], and starts the next frame. One of this frame stays.
    fn end_frame(&mut self) {
        let mut old = Vec::new();
        let mut count = 0_usize;
        for (job, entry) in &self.entries {
            if let Entry::Picture { used, .. } = entry {
                count += 1;
                if *used < self.frame {
                    old.push((*used, *job));
                }
            }
        }
        old.sort_by_key(|&(used, _)| used);
        for (_, job) in old.into_iter().take(count.saturating_sub(PICTURES_MAX)) {
            self.entries.remove(&job);
        }
        self.frame += 1;
    }
}

/// What the threads share with the program.
#[derive(Default)]
struct State {
    queue: Queue,
    /// Answers that the program has not taken yet, with their times.
    arrived: VecDeque<(Job, Answer, Instant)>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The answer of `ask`. A panic in it, for example of a picture decoder, counts as
/// an unusable picture: the thread goes on and the job ends.
fn answer_of(ask: impl FnOnce() -> Answer) -> Answer {
    panic::catch_unwind(AssertUnwindSafe(ask)).unwrap_or(Answer::Bad)
}

/// Asks `ask` for one picture after the other until the queue is closed. No lock is
/// held while it runs.
fn work(shared: &Shared, ctx: &egui::Context, ask: impl Fn(&Source, TileId) -> Answer) {
    let mut state = shared.lock();
    loop {
        let now = Instant::now();
        state = match state.queue.next(now) {
            Next::Job(job) => {
                drop(state);
                let answer = answer_of(|| ask(job.source, job.tile));
                let at = Instant::now();
                let mut state = shared.lock();
                state.queue.report(job, &answer, at);
                state.arrived.push_back((job, answer, at));
                drop(state);
                // The end of a pause lets the other threads go on.
                shared.wake.notify_all();
                ctx.request_repaint();
                shared.lock()
            }
            Next::Wait(until) => {
                let time = until.saturating_duration_since(now);
                let waited = shared.wake.wait_timeout(state, time);
                waited.unwrap_or_else(PoisonError::into_inner).0
            }
            Next::Idle => {
                let waited = shared.wake.wait(state);
                waited.unwrap_or_else(PoisonError::into_inner)
            }
            Next::End => return,
        };
    }
}

/// The store of map pictures. When it is dropped, waiting requests go away, running
/// ones are cut, and the threads end; nothing waits for them.
pub(crate) struct Pictures {
    ctx: egui::Context,
    memory: Memory,
    revision: u64,
    shared: Arc<Shared>,
    /// The client of the threads; without one nobody is asked.
    client: Option<ureq::Agent>,
    /// There is no client because of the proxy setting.
    unreadable_proxy: bool,
    started: bool,
}

impl Pictures {
    /// A store that asks the services. Its threads start at the first wish.
    pub(crate) fn online(ctx: &egui::Context) -> Pictures {
        Pictures::with_client(ctx, net::client())
    }

    /// A store that asks with `client`; none stands for an unreadable proxy.
    pub(crate) fn with_client(ctx: &egui::Context, client: Option<ureq::Agent>) -> Pictures {
        let unreadable_proxy = client.is_none();
        let mut pictures = Pictures::new(ctx.clone(), client);
        pictures.unreadable_proxy = unreadable_proxy;
        pictures
    }

    /// A store that keeps wishes and asks nobody.
    #[cfg(test)]
    pub(crate) fn offline() -> Pictures {
        Pictures::offline_in(&egui::Context::default())
    }

    /// As [`Pictures::offline`], with textures in `ctx`, so that a frame of `ctx` can
    /// draw them.
    #[cfg(test)]
    pub(crate) fn offline_in(ctx: &egui::Context) -> Pictures {
        Pictures::new(ctx.clone(), None)
    }

    fn new(ctx: egui::Context, client: Option<ureq::Agent>) -> Pictures {
        Pictures {
            ctx,
            memory: Memory::default(),
            revision: 0,
            shared: Arc::default(),
            client,
            unreadable_proxy: false,
            started: false,
        }
    }

    /// Takes the answers that arrived, at most [`UPLOADS_PER_FRAME`] pictures, and asks
    /// for one more frame when some are left. Called once at the start of a frame.
    pub(crate) fn begin_frame(&mut self) {
        let mut taken = Vec::new();
        let left = {
            let mut state = self.shared.lock();
            let mut pictures = 0;
            while let Some((_, answer, _)) = state.arrived.front() {
                if matches!(answer, Answer::Picture(_)) {
                    if pictures == UPLOADS_PER_FRAME {
                        break;
                    }
                    pictures += 1;
                }
                taken.extend(state.arrived.pop_front());
            }
            !state.arrived.is_empty()
        };
        for (job, answer, at) in taken {
            self.revision += 1;
            match answer {
                Answer::Picture(picture) => {
                    let options = egui::TextureOptions::LINEAR;
                    let texture = self.ctx.load_texture("map picture", picture, options);
                    let used = self.memory.frame;
                    let entry = Entry::Picture { texture, used };
                    self.memory.entries.insert(job, entry);
                }
                Answer::Missing => self.memory.set_missing(job),
                Answer::Bad => {
                    let until = at + BAD_TIME;
                    self.memory.entries.insert(job, Entry::Bad { until });
                }
                // The queue holds the pause; the tile is asked again.
                Answer::Refused | Answer::Busy(_) | Answer::NoAnswer => {}
            }
        }
        self.memory.end_frame();
        if left {
            self.ctx.request_repaint();
        }
    }

    /// The picture of `tile`, or of the nearest coarser tile that has one. Called in
    /// every frame for each tile that is shown, also when its shapes are kept from the
    /// frame before: a picture that no frame asks for is forgotten first.
    pub(crate) fn best(
        &mut self,
        source: &'static Source,
        tile: TileId,
    ) -> Option<(TileId, egui::TextureId)> {
        let frame = self.memory.frame;
        for tile in std::iter::successors(Some(tile), |tile| tile.parent()) {
            let entry = self.memory.entries.get_mut(&Job { source, tile });
            if let Some(Entry::Picture { texture, used }) = entry {
                *used = frame;
                return Some((tile, texture.id()));
            }
        }
        None
    }

    /// Whether the service is known to have no picture one level finer than `picture`
    /// over `tile`.
    pub(crate) fn no_finer(&self, source: &'static Source, tile: TileId, picture: TileId) -> bool {
        let finer = std::iter::successors(Some(tile), |tile| tile.parent())
            .find(|tile| tile.z == picture.z + 1);
        finer.is_some_and(|tile| {
            let entry = self.memory.entries.get(&Job { source, tile });
            matches!(entry, Some(Entry::Missing))
        })
    }

    /// Takes what the view shows: the tiles of the base layer first, then those of each
    /// layer on it, each list from the middle outwards. Whatever waits from before and
    /// is not in it is dropped.
    pub(crate) fn wish(&mut self, layers: &[(&'static Source, Vec<TileId>)], now: Instant) {
        let mut coarse = Vec::new();
        let mut fine = Vec::new();
        for &(source, ref tiles) in layers {
            for &tile in tiles {
                let Some(job) = self.memory.present(Job { source, tile }) else {
                    continue;
                };
                if self.memory.loaded(job) {
                    continue;
                }
                if !self.memory.covered(job) {
                    let up = std::iter::successors(Some(job.tile), |tile| tile.parent())
                        .take(usize::from(COARSE_LEVELS_UP) + 1)
                        .last();
                    let up = up.and_then(|tile| self.memory.present(Job { tile, ..job }));
                    coarse.extend(up.filter(|&up| up != job));
                }
                fine.push(job);
            }
        }
        let mut state = self.shared.lock();
        let mut seen: HashSet<Job> = state.arrived.iter().map(|&(job, ..)| job).collect();
        let jobs: Vec<Job> = coarse
            .into_iter()
            .chain(fine)
            .filter(|&job| self.memory.wanted(job, now) && seen.insert(job))
            .collect();
        let some = !jobs.is_empty();
        state.queue.replace(jobs);
        drop(state);
        if some {
            self.start();
        }
        self.shared.wake.notify_all();
    }

    /// Drops all that waits. Running requests end as usual.
    pub(crate) fn stop_wishes(&mut self) {
        self.shared.lock().queue.replace(Vec::new());
    }

    pub(crate) fn state(&self, source: &'static Source, now: Instant) -> SourceState {
        if self.unreadable_proxy {
            return SourceState::UnreadableProxy;
        }
        self.shared.lock().queue.state(source, now)
    }

    /// Whether a picture of `source` waits, is asked for, or arrived and is not taken
    /// yet.
    pub(crate) fn waits(&self, source: &'static Source) -> bool {
        let state = self.shared.lock();
        let queued = state.queue.waiting.iter().chain(&state.queue.running);
        let arrived = state.arrived.iter().map(|(job, ..)| job);
        queued.chain(arrived).any(|job| job.source == source)
    }

    /// Does what a thread does, without one: takes the next picture that may be asked
    /// at `now`, and lets `answer` answer for it.
    #[cfg(test)]
    pub(crate) fn serve(
        &self,
        now: Instant,
        answer: impl FnOnce(&'static Source, TileId) -> Answer,
    ) -> Option<(&'static Source, TileId)> {
        let Next::Job(job) = self.shared.lock().queue.next(now) else {
            return None;
        };
        let answer = answer(job.source, job.tile);
        let mut state = self.shared.lock();
        state.queue.report(job, &answer, now);
        state.arrived.push_back((job, answer, now));
        Some((job.source, job.tile))
    }

    /// What waits to be asked for, in order.
    #[cfg(test)]
    pub(crate) fn wishes(&self) -> Vec<(&'static Source, TileId)> {
        let state = self.shared.lock();
        let jobs = state.queue.waiting.iter();
        jobs.map(|job| (job.source, job.tile)).collect()
    }

    /// A number that grows with each answer that was taken.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    fn start(&mut self) {
        let Some(client) = &self.client else { return };
        if std::mem::replace(&mut self.started, true) {
            return;
        }
        for number in 1..=THREADS {
            let (shared, client, ctx) = (self.shared.clone(), client.clone(), self.ctx.clone());
            let thread = thread::Builder::new().name(format!("map {number}"));
            let ask = move |source: &Source, tile| net::fetch(&client, &source.address_of(tile));
            // Without a thread the built-in map stays.
            drop(thread.spawn(move || work(&shared, &ctx, ask)));
        }
    }
}

impl Drop for Pictures {
    fn drop(&mut self) {
        self.shared.lock().queue.close();
        self.shared.wake.notify_all();
        if let Some(client) = &self.client {
            client.clone().shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::map::source::Detail;
    use crate::net::test_server::{self, Reply};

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

    fn picture() -> Answer {
        Answer::Picture(egui::ColorImage::filled([1, 1], egui::Color32::WHITE))
    }

    /// Puts an answer where a thread would put it.
    fn arrive(pictures: &Pictures, job: Job, answer: Answer, at: Instant) {
        pictures.shared.lock().arrived.push_back((job, answer, at));
    }

    fn waiting(pictures: &Pictures) -> Vec<(&'static str, u8, u32)> {
        let state = pictures.shared.lock();
        let jobs = state.queue.waiting.iter();
        jobs.map(|j| (j.source.address, j.tile.z, j.tile.x))
            .collect()
    }

    fn textures(pictures: &Pictures) -> usize {
        let entries = pictures.memory.entries.values();
        entries
            .filter(|e| matches!(e, Entry::Picture { .. }))
            .count()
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

    #[test]
    fn coarse_pictures_are_asked_first_then_the_base_then_the_layers_on_it() {
        let base = silent("base");
        let over = silent("over");
        let now = Instant::now();
        let mut pictures = Pictures::offline();
        let tiles = vec![tile(9, 64), tile(9, 65), tile(9, 72)];
        pictures.wish(&[(base, tiles), (over, vec![tile(9, 64)])], now);
        let (b, o) = (base.address, over.address);
        let expected = [
            (b, 6, 8),
            (b, 6, 9),
            (o, 6, 8),
            (b, 9, 64),
            (b, 9, 65),
            (b, 9, 72),
            (o, 9, 64),
        ];
        assert_eq!(waiting(&pictures), expected);
        // A new list drops what waits; what runs or has arrived is not asked again.
        let running = taken(&mut pictures.shared.lock().queue, now);
        assert_eq!(running, job(base, 6, 8));
        arrive(&pictures, job(base, 9, 65), picture(), now);
        pictures.wish(&[(base, vec![tile(9, 64), tile(9, 65)])], now);
        assert_eq!(waiting(&pictures), [(b, 9, 64)]);
        pictures.stop_wishes();
        assert_eq!(waiting(&pictures), []);
        // Asking nobody, this store starts no thread.
        assert_eq!(Arc::strong_count(&pictures.shared), 1);
    }

    #[test]
    fn a_tile_without_a_picture_gives_way_to_the_coarser_one() {
        let source = silent("a");
        let address = source.address;
        let now = Instant::now();
        let mut pictures = Pictures::offline();
        let view = [(source, vec![tile(17, 80)])];
        arrive(&pictures, job(source, 17, 80), Answer::Missing, now);
        pictures.begin_frame();
        pictures.wish(&view, now);
        assert_eq!(waiting(&pictures), [(address, 13, 5), (address, 16, 40)]);
        assert_eq!(pictures.best(source, tile(17, 80)), None);
        arrive(&pictures, job(source, 16, 40), picture(), now);
        pictures.begin_frame();
        pictures.wish(&view, now);
        assert_eq!(waiting(&pictures), []);
        let found = pictures.best(source, tile(17, 80)).map(|(tile, _)| tile);
        assert_eq!(found, Some(tile(16, 40)));
        assert_eq!(pictures.revision(), 2);

        // An unusable picture is asked for again after a minute.
        let bad = job(source, 2, 1);
        arrive(&pictures, bad, Answer::Bad, now);
        pictures.begin_frame();
        let view = [(source, vec![bad.tile])];
        pictures.wish(&view, now + seconds(59));
        assert_eq!(waiting(&pictures), [(address, 0, 0)]);
        pictures.wish(&view, now + seconds(60));
        assert_eq!(waiting(&pictures), [(address, 0, 0), (address, 2, 1)]);
        // A failure of the source is not remembered for the tile.
        arrive(&pictures, job(source, 2, 2), Answer::NoAnswer, now);
        pictures.begin_frame();
        assert!(pictures.memory.wanted(job(source, 2, 2), now));
    }

    #[test]
    fn a_source_waits_until_its_answer_is_taken() {
        let (source, other) = (silent("a"), silent("b"));
        let now = Instant::now();
        let mut pictures = Pictures::offline();
        let view = [(source, vec![tile(0, 0)])];
        let waits = |pictures: &Pictures| {
            assert!(!pictures.waits(other));
            pictures.waits(source)
        };
        assert!(!waits(&pictures));
        pictures.wish(&view, now);
        assert_eq!(pictures.wishes(), [(source, tile(0, 0))]);
        assert!(waits(&pictures));
        // The answer is made while the picture is asked for.
        let served = pictures.serve(now, |asked, asked_tile| {
            assert_eq!((asked, asked_tile), (source, tile(0, 0)));
            assert!(waits(&pictures));
            picture()
        });
        assert_eq!(served, Some((source, tile(0, 0))));
        assert_eq!(pictures.serve(now, |_, _| picture()), None);
        assert!(waits(&pictures));
        pictures.begin_frame();
        assert!(!waits(&pictures));
        // A tile without a picture, with the coarser one there, waits for nothing.
        let fine = job(source, 1, 0);
        arrive(&pictures, fine, Answer::Missing, now);
        pictures.begin_frame();
        pictures.wish(&[(source, vec![fine.tile])], now);
        assert!(!waits(&pictures));
    }

    #[test]
    fn without_a_readable_proxy_every_source_says_so() {
        let (source, other) = (silent("a"), silent("b"));
        let now = Instant::now();
        let ctx = egui::Context::default();
        let stores = [
            (
                Pictures::with_client(&ctx, None),
                SourceState::UnreadableProxy,
            ),
            (Pictures::offline(), SourceState::Working),
        ];
        for (mut pictures, state) in stores {
            pictures.wish(&[(source, vec![tile(0, 0)])], now);
            assert_eq!(pictures.state(source, now), state);
            assert_eq!(pictures.state(other, now), state);
            assert!(pictures.waits(source));
            // No thread holds the queue.
            assert_eq!(Arc::strong_count(&pictures.shared), 1);
        }
    }

    #[test]
    fn a_busy_source_is_busy_until_a_picture_comes() {
        let source = silent("a");
        let now = Instant::now();
        let mut pictures = Pictures::offline();
        let view = [(source, vec![tile(0, 0)])];
        pictures.wish(&view, now);
        pictures.serve(now, |_, _| Answer::Busy(None));
        pictures.begin_frame();
        pictures.wish(&view, now);
        assert_eq!(pictures.state(source, now), SourceState::Busy);
        assert_eq!(pictures.serve(now, |_, _| picture()), None);
        let later = now + PAUSE_FIRST;
        assert!(pictures.serve(later, |_, _| picture()).is_some());
        assert_eq!(pictures.state(source, later), SourceState::Working);
    }

    #[test]
    fn a_panic_while_asking_gives_a_bad_picture_and_the_thread_goes_on() {
        let (source, other) = (silent("a"), silent("b"));
        let now = Instant::now();
        let shared = Arc::new(Shared::default());
        {
            let mut state = shared.lock();
            // A pause that ran out: the job of `source` is its one probe.
            let pause = Pause {
                kind: SourceState::NoAnswer,
                step: PAUSE_FIRST,
                until: now,
                probe: None,
            };
            state.queue.pauses.insert(source, pause);
            state
                .queue
                .replace(vec![job(source, 4, 1), job(other, 4, 2)]);
        }
        let thread = thread::spawn({
            let shared = shared.clone();
            move || {
                work(&shared, &egui::Context::default(), |_, tile| {
                    assert!(tile.x != 1, "made-up panic");
                    picture()
                });
            }
        });
        while shared.lock().arrived.len() < 2 {
            assert!(now.elapsed() < seconds(5), "the thread is gone");
            thread::sleep(Duration::from_millis(5));
        }
        let mut state = shared.lock();
        let answers: Vec<(Job, bool)> = state
            .arrived
            .iter()
            .map(|(job, answer, _)| (*job, *answer == Answer::Bad))
            .collect();
        assert_eq!(
            answers,
            [(job(source, 4, 1), true), (job(other, 4, 2), false)]
        );
        assert!(state.queue.running.is_empty());
        // The pause goes on, and a new probe follows it.
        let until = state.queue.pauses[source].until;
        state.queue.replace(vec![job(source, 4, 3)]);
        assert_eq!(taken(&mut state.queue, until), job(source, 4, 3));
        state.queue.close();
        drop(state);
        shared.wake.notify_all();
        thread.join().expect("the thread");
    }

    #[test]
    fn pictures_that_are_left_ask_for_one_more_frame() {
        let source = silent("a");
        for (arrived, frames) in [(8, 0), (9, 1)] {
            let mut pictures = Pictures::offline();
            let asked = Arc::new(AtomicUsize::new(0));
            let counted = asked.clone();
            pictures.ctx.set_request_repaint_callback(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
            });
            for x in 0..arrived {
                arrive(&pictures, job(source, 23, x), picture(), Instant::now());
            }
            pictures.begin_frame();
            assert_eq!(textures(&pictures), 8);
            assert_eq!(asked.load(Ordering::SeqCst), frames, "{arrived}");
            pictures.begin_frame();
            assert_eq!(textures(&pictures), arrived as usize);
        }
    }

    #[test]
    fn the_list_of_missing_tiles_starts_again_when_it_is_full() {
        let source = silent("a");
        let mut memory = Memory::default();
        for x in 0..=MISSING_MAX as u32 {
            memory.set_missing(job(source, 23, x));
        }
        assert_eq!((memory.entries.len(), memory.missing), (1, 1));
    }

    /// A store with `count` pictures, the first ones from the oldest frames.
    fn filled(source: &'static Source, count: u32) -> Pictures {
        let mut pictures = Pictures::offline();
        for x in 0..count {
            arrive(&pictures, job(source, 23, x), picture(), Instant::now());
            pictures.begin_frame();
        }
        pictures
    }

    #[test]
    fn the_pictures_not_shown_for_longest_go() {
        let source = silent("a");
        let pictures = filled(source, 400);
        assert_eq!(textures(&pictures), 384);
        for x in 0..400 {
            assert_eq!(pictures.memory.loaded(job(source, 23, x)), x >= 16, "{x}");
        }
    }

    #[test]
    fn a_frame_keeps_all_the_pictures_that_it_shows() {
        let source = silent("a");
        let mut pictures = Pictures::offline();
        for x in 0..400 {
            arrive(&pictures, job(source, 23, x), picture(), Instant::now());
            pictures.begin_frame();
            for shown in 0..=x {
                assert!(pictures.best(source, tile(23, shown)).is_some(), "{x}");
            }
        }
        // The frame before showed all of them.
        pictures.begin_frame();
        assert_eq!(textures(&pictures), 400);
        // Now one passes that showed none.
        pictures.begin_frame();
        assert_eq!(textures(&pictures), 384);
    }

    /// A server that keeps connections open and answers each request with a picture
    /// after `delay`. It counts connections and requests.
    struct Server {
        port: u16,
        connections: Arc<AtomicUsize>,
        requests: Arc<AtomicUsize>,
    }

    impl Server {
        fn start(delay: Duration) -> Server {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            let port = listener.local_addr().expect("address").port();
            let connections = Arc::new(AtomicUsize::new(0));
            let requests = Arc::new(AtomicUsize::new(0));
            let (counted, asked) = (connections.clone(), requests.clone());
            let mut png = Cursor::new(Vec::new());
            image::RgbImage::new(256, 256)
                .write_to(&mut png, image::ImageFormat::Png)
                .expect("encode");
            let png = png.into_inner();
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
                png.len()
            );
            let answer = [head.as_bytes(), &png].concat();
            thread::spawn(move || {
                for mut stream in listener.incoming().map_while(Result::ok) {
                    counted.fetch_add(1, Ordering::SeqCst);
                    let (asked, answer) = (asked.clone(), answer.clone());
                    thread::spawn(move || {
                        let mut head = Vec::new();
                        let mut byte = [0];
                        while stream.read_exact(&mut byte).is_ok() {
                            head.push(byte[0]);
                            if head.ends_with(b"\r\n\r\n") {
                                head.clear();
                                asked.fetch_add(1, Ordering::SeqCst);
                                thread::sleep(delay);
                                if stream.write_all(&answer).is_err() {
                                    break;
                                }
                            }
                        }
                    });
                }
            });
            Server {
                port,
                connections,
                requests,
            }
        }

        fn source(&self) -> &'static Source {
            source(format!("http://127.0.0.1:{}/{{z}}/{{y}}/{{x}}", self.port))
        }
    }

    /// Waits until `done`, at most 10 seconds.
    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < seconds(10), "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn online() -> Pictures {
        let client = test_server::client(seconds(20));
        Pictures::new(egui::Context::default(), Some(client))
    }

    #[test]
    fn wished_pictures_arrive_over_few_connections() {
        let server = Server::start(Duration::ZERO);
        let source = server.source();
        // The twenty tiles below one tile of level 2, which is asked first.
        let tiles: Vec<TileId> = (0..20).map(|x| tile(5, x)).collect();
        let mut pictures = online();
        pictures.wish(&[(source, tiles.clone())], Instant::now());
        // Tiles 0 to 7, 8 to 15 and 16 to 19 have three tiles of level 2 above them.
        let all = tiles.len() + 3;
        wait_until("answers", || pictures.shared.lock().arrived.len() == all);
        for expected in [8, 16, all] {
            pictures.begin_frame();
            assert_eq!(textures(&pictures), expected);
        }
        for &tile in &tiles {
            assert_eq!(pictures.best(source, tile).map(|(t, _)| t), Some(tile));
        }
        assert_eq!(server.requests.load(Ordering::SeqCst), all);
        let connections = server.connections.load(Ordering::SeqCst);
        assert!(connections <= usize::from(THREADS), "{connections}");
        assert_eq!(pictures.state(source, Instant::now()), SourceState::Working);
    }

    #[test]
    fn stopped_wishes_send_no_more_requests() {
        let server = Server::start(Duration::from_millis(100));
        let source = server.source();
        let tiles = (0..60).map(|x| tile(8, x)).collect();
        let mut pictures = online();
        pictures.wish(&[(source, tiles)], Instant::now());
        let requests = || server.requests.load(Ordering::SeqCst);
        wait_until("a request", || requests() > 0);
        pictures.stop_wishes();
        let before = requests();
        thread::sleep(Duration::from_millis(500));
        let after = requests() - before;
        assert!(after <= usize::from(THREADS), "{after}");
    }

    #[test]
    fn a_store_without_a_wish_has_no_thread() {
        let mut pictures = Pictures::online(&egui::Context::default());
        pictures.begin_frame();
        pictures.wish(&[], Instant::now());
        assert_eq!(Arc::strong_count(&pictures.shared), 1);
        drop(pictures);
    }

    #[test]
    fn a_drop_cuts_running_requests_and_ends_the_threads() {
        let server = test_server::Server::start(Reply::Silence);
        let source = source(server.address("/{z}/{y}/{x}"));
        let mut pictures = online();
        let tiles = (0..10).map(|x| tile(4, x)).collect();
        pictures.wish(&[(source, tiles)], Instant::now());
        wait_until("a request", || !server.heads().is_empty());
        thread::sleep(Duration::from_millis(200));
        let shared = Arc::downgrade(&pictures.shared);
        assert_eq!(shared.strong_count(), 1 + usize::from(THREADS));
        let start = Instant::now();
        drop(pictures);
        assert!(start.elapsed() < seconds(1));
        wait_until("the end of the threads", || shared.strong_count() == 0);
        assert!(start.elapsed() < seconds(5));
    }

    // Two sources name the same tile: a source shows its own picture of the tile or of
    // a coarser one, and never that of the other.
    #[test]
    fn a_source_shows_no_picture_of_another_source() {
        let (one, two) = (silent("one"), silent("two"));
        let mut pictures = Pictures::offline();
        let (coarse, fine) = (tile(3, 0), tile(4, 0));
        let load = |pictures: &mut Pictures, source, z| {
            arrive(pictures, job(source, z, 0), picture(), Instant::now());
            pictures.begin_frame();
        };
        load(&mut pictures, one, 4);
        let (shown, first) = pictures.best(one, fine).expect("loaded");
        assert_eq!(shown, fine);
        assert_eq!(pictures.best(two, fine), None);
        load(&mut pictures, two, 3);
        let (shown, parent) = pictures.best(two, fine).expect("its own parent");
        assert_eq!(shown, coarse);
        assert_ne!(parent, first);
        load(&mut pictures, two, 4);
        let (shown, second) = pictures.best(two, fine).expect("loaded");
        assert_eq!(shown, fine);
        assert_ne!(second, first);
        assert_eq!(pictures.best(one, fine), Some((fine, first)));
    }
}
