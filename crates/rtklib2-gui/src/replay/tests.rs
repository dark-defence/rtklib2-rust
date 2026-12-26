//! Tests of the moments of a recording. All data is made up or the public log, but for
//! the ignored test of local recordings, whose output names no file and no value.

use std::collections::VecDeque;
use std::path::Path;

use rtklib2_formats::ubx::mon::MonRf;
use rtklib2_formats::ubx::nav::NavDop;
use rtklib2_formats::ubx::nav_sat::{NavSat, NavSig};
use rtklib2_formats::ubx::rxm_raw::RxmRaw;
use rtklib2_formats::ubx::{FrameReader, Message};

use rtklib2_stream::session::{LiveNavigationError, SessionEvent};

use super::*;
use crate::history::HISTORY_WINDOW;
use crate::live_spp::tests::update;
use crate::live_spp::{SppModel, SppRun};
use crate::receivers::ReceiverId;
use crate::recording::tests::{
    LogFile, dated_pvt, history, live, places, points, position, stretch,
};
use crate::recording::{Pass, Unread, read_spaced};
use crate::track::TrackOrigin;

/// Kept states of the tests, every few epochs.
const NEAR: fn(u64) -> u64 = |_| 4096;

/// Text that is no frame, between the frames of the mixed log.
const NO_FRAME: &[u8] = b"$GNGGA,1,2*5A\r\n";

/// A made-up message of `len` bytes with the time of week at `itow_at`; the other
/// bytes are 0, but for those of `set`.
fn made<M: Message>(len: usize, itow_at: Option<usize>, itow: u32, set: &[(usize, u8)]) -> Vec<u8> {
    let mut payload = vec![0u8; len];
    if let Some(at) = itow_at {
        payload[at..at + 4].copy_from_slice(&itow.to_le_bytes());
    }
    for &(at, byte) in set {
        payload[at] = byte;
    }
    Frame::new(M::CLASS, M::ID, payload).unwrap().to_bytes()
}

/// The public log, and after each epoch of it text that is no frame and made-up
/// messages of the same time of week.
pub(crate) fn mixed() -> Vec<u8> {
    let mut reader = FrameReader::new();
    reader.push(crate::intake::tests::LOG);
    let (mut bytes, mut step) = (Vec::new(), 0);
    while let Some(frame) = reader.next_frame() {
        bytes.extend(frame.to_bytes());
        let Some(raw) = frame.decode::<RxmRaw>() else {
            continue;
        };
        let raw = raw.unwrap();
        let itow = raw.itow_ms;
        step += 1;
        bytes.extend_from_slice(NO_FRAME);
        bytes.extend(dated_pvt(i32::from(raw.week), itow));
        bytes.extend(position(itow, step));
        bytes.extend(made::<NavDop>(18, Some(0), itow, &[]));
        // One satellite: version 1, its number and a signal strength that changes.
        let sat = [(4, 1), (5, 1), (9, 5), (10, (step % 50) as u8)];
        bytes.extend(made::<NavSat>(20, Some(0), itow, &sat));
        bytes.extend(made::<NavSig>(8, Some(0), itow, &[]));
        bytes.extend(made::<MonRf>(4, None, itow, &[]));
    }
    bytes
}

/// A recording of `bytes` that was read, with kept states of `spacing`.
fn read(file: &Path, base: Instant, spacing: fn(u64) -> u64) -> Result<Pass, Unread> {
    let progress = Progress::default();
    read_spaced(file, ReceiverId::FIRST, base, &progress, spacing)
}

/// Waits until no job runs, with the moments put into `model`.
fn settle(replay: &mut Replay, model: &mut Model) {
    while replay.is_running() {
        std::thread::sleep(Duration::from_millis(1));
        replay.poll(model);
    }
}

fn wish(replay: &mut Replay, model: &mut Model, to: Time) {
    replay.wish(Some(to), model, Arc::new(|| {}));
}

/// The moment `to`, when it is there.
fn show(replay: &mut Replay, model: &mut Model, to: Time) {
    wish(replay, model, to);
    settle(replay, model);
    assert!(!replay.changed());
    // The times stay out of the text: they can be those of a local recording.
    let there = replay.shown().is_some_and(|(time, _)| time == to);
    assert!(there, "another moment is shown");
}

/// All that the views read of `seen` at `at`, with the samples of `whole`.
fn data(seen: &Model, whole: &Model, at: Instant, start: Time) -> [String; 6] {
    let counts: Vec<_> = seen.counts.rows(at);
    [
        format!("{:?}", seen.live),
        format!("{counts:?} {:?}", seen.stats),
        crate::panels::rtklib2::recorded_text(&seen.spp, at),
        format!("{:?} {:?}", seen.spp.counts(), seen.spp.store()),
        places(seen, start) + &format!("{:?}", seen.satellites.time(at)),
        history_at(whole, at),
    ]
}

fn history_at(model: &Model, at: Instant) -> String {
    let history = &model.history;
    let epochs: Vec<_> = history.epochs(at).map(|s| s.1).collect();
    let positions: Vec<_> = history.positions(at).map(|s| s.1).collect();
    let differences: Vec<_> = history.differences(at).map(|s| s.1).collect();
    format!("{epochs:?}\n{positions:?}\n{differences:?}")
}

/// The data of one run from the first byte of `file` to `to`.
fn one_run(replay: &Replay, to: Time) -> (Box<Model>, Instant) {
    let source = &replay.source;
    let first = replay.states[0].copy();
    let (state, moment) = jump(source, first, to, &Progress::default()).expect("read");
    drop(state);
    (moment.seen, moment.at)
}

/// The length of `bytes` up to the first frame that is later than `to` by more than
/// the messages of one epoch (12.5 ms).
fn cut_at(bytes: &[u8], to: Time) -> usize {
    let mut reader = FrameReader::new();
    reader.push(bytes);
    let mut clock = RecordingClock::default();
    let mut end = 0;
    while let Some(frame) = reader.next_frame() {
        let whole = frame.to_bytes();
        let found = bytes[end..].windows(whole.len()).position(|w| w == whole);
        let at = end + found.expect("the frame is in the bytes");
        let tick = RecordingClock::tick(&frame, &Decoded::from_frame(&frame));
        if clock.time_of(tick).is_some_and(|time| time - to > 0.0125) {
            return at;
        }
        clock.on(tick);
        end = at + whole.len();
    }
    bytes.len()
}

struct Opened {
    test: &'static str,
    replay: Box<Replay>,
    model: Box<Model>,
    whole: Box<Model>,
    base: Instant,
    start: Time,
    end: Time,
    bytes: Vec<u8>,
    _file: LogFile,
}

fn opened(test: &'static str, spacing: fn(u64) -> u64) -> Opened {
    let bytes = mixed();
    let file = LogFile::new(test, &bytes);
    let base = Instant::now();
    let pass = read(&file.path(), base, spacing).expect("read");
    let whole = read(&file.path(), base, spacing).expect("read").model;
    Opened {
        test,
        replay: Box::new(pass.replay),
        model: pass.model,
        whole,
        base,
        start: pass.facts.start,
        end: pass.facts.end,
        bytes,
        _file: file,
    }
}

impl Opened {
    /// The moment `to` is what one run from the first byte to `to` gives.
    fn check(&mut self, to: Time) {
        show(&mut self.replay, &mut self.model, to);
        let at = self.replay.shown().expect("a moment").1;
        let (seen, of_run) = one_run(&self.replay, to);
        assert_eq!(at, of_run, "{:?}", to - self.start);
        let moment = data(&self.model, &self.whole, at, self.start);
        let run = data(&seen, &self.whole, at, self.start);
        assert!(moment == run, "{} s", to - self.start);
    }

    /// The moment `to` is what a file that ends there gives.
    fn check_cut(&mut self, to: Time) {
        show(&mut self.replay, &mut self.model, to);
        let at = self.replay.shown().expect("a moment").1;
        let name = format!("short-{}", self.test);
        let cut = LogFile::new(&name, &self.bytes[..cut_at(&self.bytes, to)]);
        let short = read(&cut.path(), self.base, NEAR).expect("read").model;
        let moment = data(&self.model, &self.whole, at, self.start);
        let of_cut = data(&short, &short, at, self.start);
        for (part, (a, b)) in moment.iter().zip(&of_cut).enumerate() {
            assert!(a == b, "part {part} at {} s: {a}\n{b}", to - self.start);
        }
    }
}

#[test]
fn a_moment_is_what_one_run_up_to_it_gives() {
    let mut opened = opened("one-run", NEAR);
    assert!(opened.replay.states.len() > 20);
    assert_eq!(opened.replay.states[0].intake.place(), 0);
    assert!(opened.replay.states[0].time().is_none());
    let length = opened.end - opened.start;
    let epochs: Vec<Time> = {
        let layer = opened.replay.timeline().layer();
        layer.times.iter().map(|&t| layer.midnight + t).collect()
    };
    // A fixed mixed order: each step of 37 of the 50 places.
    for i in 0..50 {
        let share = f64::from((i * 37) % 50) / 50.0;
        opened.check(opened.start + share * length + 0.001);
    }
    for i in [3, 200, 40, 40, 120] {
        opened.check(epochs[i]);
    }
    for to in [-100.0, -1.0, -0.02] {
        opened.check(opened.start + to);
    }
    for after in [100.0, 1.0] {
        opened.check(opened.end + after);
    }
    for i in [150, 7, 201, 0, 241] {
        opened.check_cut(epochs[i]);
    }
}

#[test]
fn steps_of_play_give_the_same_moments() {
    let mut opened = opened("steps", NEAR);
    for (step, first) in [(0.016, 10.0), (0.16, 60.0), (1.0, 30.0), (10.0, 0.0)] {
        for i in 0..20 {
            let to = opened.start + first + f64::from(i) * step;
            opened.check(to);
        }
    }
}

// The text that is no frame stands around each kept state: the bytes and the skipped
// bytes of the counters come out as in one run.
#[test]
fn a_kept_state_goes_on_at_its_place_in_the_file() {
    let mut opened = opened("kept-place", NEAR);
    let times: Vec<Time> = opened
        .replay
        .states
        .iter()
        .filter_map(State::time)
        .collect();
    // Backwards, so that each moment starts from a kept state.
    for &time in times.iter().rev() {
        opened.check(time + 1.0);
        opened.check(time);
    }
    opened.check_cut(times[3] + 2.0);
}

#[test]
fn the_count_of_kept_states_has_a_limit() {
    for len in [1_000, 1_000_000, 250_000_000, 10_000_000_000] {
        let step = spacing(len);
        assert!(step >= 256 * 1024, "{len}");
        // The first state, and one after each spacing.
        assert!(len / step < 201, "{len}");
    }
    assert_eq!(spacing(1_000_000), 256 * 1024);
    assert_eq!(spacing(250_000_000), 1_250_000);
    let opened = opened("kept-count", spacing);
    assert_eq!(opened.replay.states.len(), 1);
}

#[test]
fn the_newest_wish_counts() {
    // One kept state: no wish goes over another.
    let mut opened = opened("newest-wish", spacing);
    let at = |s: f64| opened.start + s;
    let [one, two, three] = [at(20.0), at(40.0), at(60.0)];
    let replay = &mut opened.replay;
    let model = &mut opened.model;
    let hold = Arc::clone(&replay.hold);
    let held = hold.lock().unwrap();
    for to in [one, two, three] {
        wish(replay, model, to);
    }
    assert_eq!(replay.started, [one]);
    drop(held);
    while replay.started.len() < 2 {
        replay.poll(model);
        // The shown time never goes past the newest wish.
        assert!(replay.shown().is_none_or(|(time, _)| time <= three));
    }
    settle(replay, model);
    assert_eq!(replay.started, [one, three]);
    assert_eq!(replay.shown().expect("a moment").0, three);
    // A wish that goes back starts at once.
    replay.started.clear();
    let held = hold.lock().unwrap();
    wish(replay, model, at(80.0));
    wish(replay, model, one);
    assert_eq!(replay.started, [at(80.0), one]);
    drop(held);
    settle(replay, model);
    assert_eq!(replay.shown().expect("a moment").0, one);
}

#[test]
fn a_wish_over_a_kept_state_starts_at_once_and_the_end_comes_back() {
    let mut opened = opened("over-kept", NEAR);
    let (near, far) = (opened.start + 1.0, opened.start + 200.0);
    let hold = Arc::clone(&opened.replay.hold);
    let held = hold.lock().unwrap();
    wish(&mut opened.replay, &mut opened.model, near);
    wish(&mut opened.replay, &mut opened.model, far);
    assert_eq!(opened.replay.started, [near, far]);
    drop(held);
    settle(&mut opened.replay, &mut opened.model);
    let at_end = format!("{:?}", opened.whole.live);
    assert!(format!("{:?}", opened.model.live) != at_end);
    opened.replay.wish(None, &mut opened.model, Arc::new(|| {}));
    assert!(opened.replay.shown().is_none());
    assert!(format!("{:?}", opened.model.live) == at_end);
}

#[test]
fn a_file_that_changed_gives_no_more_moments() {
    type Change = fn(&Path, &[u8]);
    let changes: [(&str, Change); 3] = [
        ("cut", |path, bytes| {
            std::fs::write(path, &bytes[..bytes.len() / 2]).unwrap();
        }),
        ("replaced", |path, bytes| {
            let file = std::fs::File::create(path).unwrap();
            std::io::Write::write_all(&mut &file, bytes).unwrap();
            let then = SystemTime::now() - Duration::from_secs(3600);
            file.set_modified(then).unwrap();
        }),
        ("removed", |path, _| std::fs::remove_file(path).unwrap()),
    ];
    for (name, change) in changes {
        let mut opened = opened(name, NEAR);
        let start = opened.start;
        show(&mut opened.replay, &mut opened.model, start + 30.0);
        let before = format!("{:?}", opened.model.live);
        change(&opened._file.path(), &opened.bytes);
        wish(&mut opened.replay, &mut opened.model, start + 60.0);
        settle(&mut opened.replay, &mut opened.model);
        assert!(opened.replay.changed(), "{name}");
        assert_eq!(opened.replay.shown().unwrap().0, start + 30.0, "{name}");
        assert!(format!("{:?}", opened.model.live) == before, "{name}");
        let jobs = opened.replay.started.len();
        wish(&mut opened.replay, &mut opened.model, start + 90.0);
        assert_eq!(opened.replay.started.len(), jobs, "{name}");
    }
}

/// The files with the ending `.ubx` below `folder`, sorted.
fn logs(folder: &Path, found: &mut Vec<PathBuf>) {
    let mut entries: VecDeque<PathBuf> = std::fs::read_dir(folder)
        .expect("the folder is read")
        .map(|entry| entry.expect("an entry").path())
        .collect();
    entries.make_contiguous().sort();
    for path in entries {
        if path.is_dir() {
            logs(&path, found);
        } else if path.extension().is_some_and(|ending| ending == "ubx") {
            found.push(path);
        }
    }
}

/// How many moments of each local recording are compared.
const LOCAL_MOMENTS: u32 = 8;

/// The rules that the recordings below `folder` break, each as the number of the file
/// and the words of the rule: "not as a connection", a recording holds other data
/// than a connection that gets its bytes; "not as one run", a moment is not what one
/// run up to it gives. A file without a time is left out, and one whose time jumps
/// for the first rule.
fn broken_rules(folder: &Path) -> (usize, Vec<(usize, &'static str)>) {
    let mut files = Vec::new();
    logs(folder, &mut files);
    let mut broken = Vec::new();
    for (number, path) in files.iter().enumerate() {
        let base = Instant::now();
        let Ok(pass) = read(path, base, spacing) else {
            continue;
        };
        let mut model = pass.model;
        let id = ReceiverId::FIRST;
        if pass.facts.left_out.is_none() {
            let connected = live(&std::fs::read(path).expect("the file is read"));
            let same = [TrackOrigin::Raw(id), TrackOrigin::Processed(id)]
                .iter()
                .all(|&origin| points(&model, origin) == points(&connected, origin));
            if !same || history(&model) != history(&connected) {
                broken.push((number, "not as a connection"));
            }
        }
        let mut replay = pass.replay;
        let (start, length) = (pass.facts.start, pass.facts.end - pass.facts.start);
        for i in (0..LOCAL_MOMENTS).rev().chain(0..LOCAL_MOMENTS) {
            let to = start + length * f64::from(i) / f64::from(LOCAL_MOMENTS);
            show(&mut replay, &mut model, to);
            let at = replay.shown().expect("a moment").1;
            let (seen, _) = one_run(&replay, to);
            if data(&model, &model, at, start)[..5] != data(&seen, &seen, at, start)[..5] {
                broken.push((number, "not as one run"));
                break;
            }
        }
    }
    (files.len(), broken)
}

#[test]
fn the_rules_of_local_recordings_hold_for_the_public_log() {
    let file = LogFile::new("folder", &mixed());
    assert_eq!(broken_rules(&file.0), (1, Vec::new()));
}

// A log that is longer than the window of the views over time: every sample counts, not
// those of the last window only.
#[test]
fn the_rules_of_local_recordings_hold_for_a_log_longer_than_the_window() {
    let seconds = 100 + u32::try_from(HISTORY_WINDOW.as_secs()).expect("short");
    let file = LogFile::new("long", &stretch(100, seconds));
    assert_eq!(broken_rules(&file.0), (1, Vec::new()));
}

#[test]
#[ignore = "local data"]
fn local_recordings_give_the_same_moments() {
    let folder = std::env::var_os("RTKLIB2_LOCAL_TESTDATA")
        .expect("RTKLIB2_LOCAL_TESTDATA names the folder");
    let (files, broken) = broken_rules(Path::new(&folder));
    assert!(files > 0, "no recording in the folder");
    assert!(broken.is_empty(), "file number and rule: {broken:?}");
}

// A log whose time jumps before and after its longest stretch: a moment of that stretch
// is that of the stretch alone.
#[test]
fn a_moment_of_a_log_whose_time_jumps_is_of_the_shown_stretch() {
    let alone = opened("alone", NEAR);
    let bytes = [stretch(100, 3), mixed(), stretch(200, 3)].concat();
    let file = LogFile::new("jumps", &bytes);
    let pass = read(&file.path(), alone.base, NEAR).expect("read");
    assert_eq!(pass.facts.left_out, Some(6));
    assert_eq!((pass.facts.start, pass.facts.end), (alone.start, alone.end));
    let (mut alone, mut replay, mut model) = (alone, pass.replay, pass.model);
    let shown = |model: &Model, at: Instant| {
        let [live, _, view, counts, ..] = data(model, model, at, alone.start);
        [live, view, counts]
    };
    for seconds in [-5.0, 0.0, 30.0, 100.0, 200.0, 2.0, 500.0] {
        let to = alone.start + seconds;
        show(&mut replay, &mut model, to);
        let at = replay.shown().expect("a moment").1;
        let of_jumps = shown(&model, at);
        show(&mut alone.replay, &mut alone.model, to);
        let at_alone = alone.replay.shown().expect("a moment").1;
        assert_eq!(at, at_alone, "{seconds}");
        assert!(of_jumps == shown(&alone.model, at), "{seconds}");
    }
}

#[test]
fn a_recording_whose_calculation_stopped_has_epochs() {
    let mut opened = opened("stopped", NEAR);
    let mut spp = SppModel::new();
    spp.start(SppRun::test(1));
    let error = LiveNavigationError::InvalidTime;
    let events = vec![SessionEvent::Stopped { error }];
    spp.on_update(update(1, events, opened.base));
    opened.replay.end.spp = spp;
    assert!(opened.replay.has_epochs());
}

// A wish that goes forward over kept states ends a job at most once before a moment is
// there, so that views move while the time runs fast.
#[test]
fn a_time_that_runs_fast_over_kept_states_still_gives_moments() {
    let mut opened = opened("fast", NEAR);
    let start = opened.start;
    let [one, two, three] = [1.0, 100.0, 200.0].map(|s| start + s);
    let hold = Arc::clone(&opened.replay.hold);
    let held = hold.lock().unwrap();
    for to in [one, two, three] {
        wish(&mut opened.replay, &mut opened.model, to);
    }
    assert_eq!(opened.replay.started, [one, two]);
    drop(held);
    settle(&mut opened.replay, &mut opened.model);
    assert_eq!(opened.replay.started, [one, two, three]);
    // After a moment a wish over a kept state ends a job again.
    opened.replay.started.clear();
    let back = start + 1.0;
    show(&mut opened.replay, &mut opened.model, back);
    opened.replay.started.clear();
    let held = hold.lock().unwrap();
    for to in [two, three] {
        wish(&mut opened.replay, &mut opened.model, to);
    }
    assert_eq!(opened.replay.started, [two, three]);
    drop(held);
    settle(&mut opened.replay, &mut opened.model);
}

// The thread of a job that nobody waits for ends.
#[test]
fn a_recording_that_is_closed_while_a_job_runs_leaves_no_thread() {
    let mut opened = opened("closed", NEAR);
    let to = opened.start + 100.0;
    let source = Arc::downgrade(&opened.replay.source);
    let hold = Arc::clone(&opened.replay.hold);
    let held = hold.lock().unwrap();
    wish(&mut opened.replay, &mut opened.model, to);
    drop(opened.replay);
    drop(held);
    let end = Instant::now() + Duration::from_secs(60);
    while source.upgrade().is_some() {
        assert!(Instant::now() < end, "the thread ends");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Epochs of one second, 100 before the end of a week and 100 after it.
fn over_a_week() -> Vec<u8> {
    const WEEK_S: u32 = 604_800;
    let epochs = (0..200).map(|i| {
        let tow = WEEK_S - 100 + i;
        let (week, tow) = (2399 + (tow / WEEK_S) as i32, tow % WEEK_S);
        let itow = tow * 1000;
        [dated_pvt(week, itow), position(itow, i as i32)].concat()
    });
    epochs.collect::<Vec<_>>().concat()
}

#[test]
fn a_moment_after_a_week_change_is_one_run_up_to_it() {
    let base = Instant::now();
    let file = LogFile::new("week", &over_a_week());
    let pass = read(&file.path(), base, NEAR).expect("read");
    let (mut replay, mut model) = (pass.replay, pass.model);
    let (start, end) = (pass.facts.start, pass.facts.end);
    assert_eq!(end - start, 199.0);
    let week = |time: Time| time.to_gps_week().0;
    assert_eq!(week(end), week(start) + 1);
    // A kept state before the change of the week is there.
    let kept = replay.states.iter().filter_map(State::time);
    assert!(kept.into_iter().any(|time| week(time) == week(start)));
    for seconds in [150.0, 99.0, 100.0, 101.0] {
        let to = start + seconds;
        show(&mut replay, &mut model, to);
        let at = replay.shown().expect("a moment").1;
        let (seen, of_run) = one_run(&replay, to);
        assert_eq!(at, of_run);
        assert!(
            format!("{:?}", model.live) == format!("{:?}", seen.live),
            "{seconds}"
        );
        assert_eq!(model.counts.total(), seen.counts.total());
    }
}

#[test]
fn the_kept_states_of_a_recording_keep_no_list_of_satellites() {
    let opened = opened("no-lists", NEAR);
    let states = &opened.replay.states;
    assert!(states.len() > 20, "bench");
    for state in states {
        assert_eq!(state.copy().stretch.model.past.len(), 0, "a copy");
        assert_eq!(state.stretch.model.past.len(), 0, "a kept state");
        // Orbit records of a recording stay 8 hours.
        let age_s = state.stretch.model.satellites.record_age_s();
        assert_eq!(age_s, 8.0 * 3600.0, "age of the records");
    }
}
