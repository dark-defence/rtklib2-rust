use std::collections::VecDeque;
use std::sync::mpsc;
use std::time::Duration;

use rtklib2_formats::ubx::mon::MonVer;
use rtklib2_formats::ubx::nav::{NavHpPosLlh, NavPvt};
use rtklib2_formats::ubx::rxm_raw::RxmRaw;
use rtklib2_formats::ubx::{FrameReader, Message};
use rtklib2_stream::session::UbxSppSession;

use super::*;
use crate::intake::tests::{LOG, LOG_EPOCHS, Link};
use crate::live_spp::{WEIGHT_AT_START, spp_options};
use crate::satellites::{Entry, SatelliteKey};
use crate::session::{Command, EventSink, Flow, Session};
use crate::track::{TrackPoint, solution_points};

/// GPS time less UTC in 2008, in seconds (IERS Bulletin C).
const LEAP_S: f64 = 14.0;

/// The place of the made-up positions, in steps of 1e-7 deg: near that of the public
/// log, so that both tracks of a picture lie together.
const LAT_E7: i32 = 358_729_000;
const LON_E7: i32 = 1_383_898_000;

/// A made-up NAV-PVT with a fix, of the time of week `itow_ms` of the GPS week `week`,
/// with its date and time in UTC. Offsets: UBX-22008968 R01, 3.15.13.
pub(crate) fn dated_pvt(week: i32, itow_ms: u32) -> Vec<u8> {
    let time = Time::from_gps_week(week, f64::from(itow_ms) / 1000.0 - LEAP_S).unwrap();
    let [year, month, day, hour, minute, second] = time.to_calendar().into_array();
    let mut payload = vec![0u8; 92];
    payload[..4].copy_from_slice(&itow_ms.to_le_bytes());
    payload[4..6].copy_from_slice(&(year as u16).to_le_bytes());
    let fields = [month, day, hour, minute, second.floor()].map(|v| v as u8);
    payload[6..11].copy_from_slice(&fields);
    // Date and time are valid, a 3D fix that is good.
    payload[11] = 0x03;
    payload[20] = 3;
    payload[21] = 0x01;
    payload[23] = 8;
    payload[24..28].copy_from_slice(&LON_E7.to_le_bytes());
    payload[28..32].copy_from_slice(&LAT_E7.to_le_bytes());
    payload[40..44].copy_from_slice(&1500u32.to_le_bytes());
    payload[44..48].copy_from_slice(&2500u32.to_le_bytes());
    Frame::new(NavPvt::CLASS, NavPvt::ID, payload)
        .unwrap()
        .to_bytes()
}

/// A made-up NAV-HPPOSLLH (3.15.7) of the epoch `itow_ms`, `step` steps of 1e-6 deg
/// north of the place of [`dated_pvt`], at a height of 1,000 m.
pub(crate) fn position(itow_ms: u32, step: i32) -> Vec<u8> {
    let mut payload = vec![0u8; 36];
    payload[4..8].copy_from_slice(&itow_ms.to_le_bytes());
    payload[8..12].copy_from_slice(&LON_E7.to_le_bytes());
    payload[12..16].copy_from_slice(&(LAT_E7 + 10 * step).to_le_bytes());
    payload[16..20].copy_from_slice(&1_000_000i32.to_le_bytes());
    Frame::new(NavHpPosLlh::CLASS, NavHpPosLlh::ID, payload)
        .unwrap()
        .to_bytes()
}

/// The public log, and after each epoch of it a made-up position of the receiver of the
/// same time.
pub(crate) fn mixed_dated() -> Vec<u8> {
    let mut reader = FrameReader::new();
    reader.push(LOG);
    let (mut bytes, mut step) = (Vec::new(), 0);
    while let Some(frame) = reader.next_frame() {
        bytes.extend(frame.to_bytes());
        if let Some(raw) = frame.decode::<RxmRaw>() {
            let raw = raw.unwrap();
            step += 1;
            bytes.extend(dated_pvt(i32::from(raw.week), raw.itow_ms));
            bytes.extend(position(raw.itow_ms, step));
        }
    }
    bytes
}

/// A folder of one test with the file `log.ubx`.
pub(crate) struct LogFile(pub(crate) PathBuf);

impl LogFile {
    pub(crate) fn new(test: &str, bytes: &[u8]) -> LogFile {
        let folder = format!("rtklib2-gui-open-{test}-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        std::fs::write(folder.join("log.ubx"), bytes).expect("a recording");
        LogFile(folder)
    }

    pub(crate) fn path(&self) -> PathBuf {
        self.0.join("log.ubx")
    }
}

impl Drop for LogFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The result of a pass over `bytes`, in a folder of the test `test`.
fn pass(test: &str, bytes: &[u8]) -> Result<Pass, Unread> {
    let file = LogFile::new(test, bytes);
    let progress = Progress::default();
    read(&file.path(), ReceiverId::FIRST, Instant::now(), &progress)
}

/// The same bytes through a connection, in reads of 512 bytes, into a model.
pub(crate) fn live(bytes: &[u8]) -> Box<Model> {
    let reads: VecDeque<Vec<u8>> = bytes.chunks(512).map(<[u8]>::to_vec).collect();
    let steps = reads.len();
    let (event_sender, events) = mpsc::sync_channel(4096);
    let (commands, receiver) = mpsc::channel();
    let sink = EventSink::new(event_sender, Box::new(|| {}));
    let timeout = Duration::from_secs(10);
    let mut session = Session::new(Link(reads), sink, receiver, timeout, Vec::new());
    let run = first_run();
    commands.send(Command::StartSpp(run)).unwrap();
    let mut model = Box::new(Model::of(ReceiverId::FIRST));
    model.history = crate::history::History::whole();
    model.start_spp(run);
    for _ in 0..steps {
        assert_eq!(session.step(), Flow::Continue);
        for event in events.try_iter() {
            model.apply(event);
        }
    }
    model
}

pub(crate) type Points = Vec<(Option<Time>, [u64; 3], crate::track::SolutionKind)>;

pub(crate) fn points(model: &Model, origin: TrackOrigin) -> Points {
    let track = model.tracks.tracks().iter().find(|t| t.origin() == origin);
    let points = track.into_iter().flat_map(|track| track.points());
    points.map(point_of).collect()
}

fn point_of(point: &TrackPoint) -> (Option<Time>, [u64; 3], crate::track::SolutionKind) {
    (point.time(), point.ecef().map(f64::to_bits), point.kind())
}

/// What the plots over time take, without the instants.
pub(crate) fn history(model: &Model) -> String {
    let history = &model.history;
    let view = Instant::now() + Duration::from_secs(1);
    let view = model.view_time(view);
    let epochs: Vec<_> = history.epochs(view).map(|s| s.1).collect();
    let strengths: Vec<_> = history.strengths(view).map(|s| s.1).collect();
    let positions: Vec<_> = history.positions(view).map(|s| s.1).collect();
    let differences: Vec<_> = history.differences(view).map(|s| s.1).collect();
    format!("{epochs:?}\n{strengths:?}\n{positions:?}\n{differences:?}")
}

/// The places of the GPS satellites at five times, from the records of the model.
pub(crate) fn places(model: &Model, start: Time) -> String {
    let mut all = String::new();
    for minutes in 0..5 {
        for sv_id in 1..=32 {
            let entry = Entry {
                key: SatelliteKey { gnss_id: 0, sv_id },
                satellite: rtklib2_formats::ubx::ids::satellite(0, sv_id),
                cno_dbhz: 40,
                used: true,
                angles: None,
            };
            let time = Some(start + f64::from(minutes) * 60.0);
            let place = model.satellites.place(&entry, None, time);
            all += &format!("{place:?}\n");
        }
    }
    all
}

// A recording and a connection that gets the same bytes hold the same data.
#[test]
fn a_recording_holds_what_a_connection_of_the_same_bytes_holds() {
    let bytes = mixed_dated();
    let recorded = pass("same", &bytes).expect("read");
    let live = live(&bytes);
    let id = ReceiverId::FIRST;
    for origin in [TrackOrigin::Raw(id), TrackOrigin::Processed(id)] {
        let of_live = points(&live, origin);
        assert!(of_live.len() > 200, "{origin:?}: {}", of_live.len());
        assert!(points(&recorded.model, origin) == of_live, "{origin:?}");
    }
    assert_eq!(history(&recorded.model), history(&live));
    assert!(
        recorded
            .model
            .history
            .differences(recorded.model.view_time(Instant::now()))
            .count()
            > 200
    );
    // The plots over time lie as far apart as the messages were sent.
    let view = recorded.model.view_time(Instant::now());
    let instants: Vec<Instant> = recorded
        .model
        .history
        .positions(view)
        .map(|s| s.0)
        .collect();
    let (first, last) = (instants[0], instants[instants.len() - 1]);
    let seconds = recorded.facts.end - recorded.facts.start;
    let apart = (last - first).as_secs_f64();
    assert!((apart - seconds).abs() < 2.0, "{apart} and {seconds}");
    assert_eq!(last, view);
    let start = recorded.facts.start;
    let of_live = places(&live, start);
    assert!(of_live.contains("Some"), "no satellite has a place");
    assert_eq!(places(&recorded.model, start), of_live);
    assert_eq!(recorded.model.counts.total(), live.counts.total());
    assert_eq!(
        recorded.facts.positions,
        points(&live, TrackOrigin::Raw(id)).len()
    );
    assert_eq!(recorded.facts.bytes, bytes.len() as u64);
    assert_eq!(recorded.facts.left_out, None);
    assert_eq!(recorded.model.status, NOTHING_SENT_TEXT);
    assert!(recorded.model.has_ended() && !recorded.model.connected);
    let names: Vec<&str> = recorded.plots.iter().map(|plot| plot.file.name()).collect();
    assert_eq!(names, [", raw", ", processed"]);
}

// The public log alone: 242 epochs, and the positions of the library alone with the
// options of the program.
#[test]
fn the_public_log_gives_the_positions_of_the_library() {
    let recorded = pass("public", LOG).expect("read");
    let mut session = UbxSppSession::new(spp_options(WEIGHT_AT_START));
    let mut events = Vec::new();
    session.push_bytes(LOG, &mut events);
    let update = crate::live_spp::tests::update(1, events, Instant::now());
    let expected: Points = solution_points(&update).map(|p| point_of(&p)).collect();
    let id = ReceiverId::FIRST;
    assert_eq!(
        recorded.model.spp.run().map(SppRun::is_weighted),
        Some(true)
    );
    assert_eq!(
        recorded.model.spp.counts().with_solution as usize,
        expected.len()
    );
    assert!(points(&recorded.model, TrackOrigin::Processed(id)) == expected);
    assert!(points(&recorded.model, TrackOrigin::Raw(id)).is_empty());
    let epochs = recorded.facts.end - recorded.facts.start;
    assert!(epochs >= (LOG_EPOCHS - 1) as f64, "{epochs}");
    assert_eq!(recorded.facts.positions, expected.len());
}

/// Positions of the receiver at 1 Hz, `count` of them from the time of week `from_s` of
/// week 2399.
pub(crate) fn stretch(from_s: u32, count: u32) -> Vec<u8> {
    let epochs = (from_s..from_s + count).map(|s| {
        let itow = s * 1000;
        [dated_pvt(2399, itow), position(itow, 1)].concat()
    });
    epochs.collect::<Vec<_>>().concat()
}

// The longest stretch of a log whose time jumps is shown, wherever it stands; the
// epochs of the others are counted. Of two equal ones the first is shown.
#[test]
fn a_log_whose_time_jumps_shows_its_longest_stretch() {
    let week = |s: u32| Time::from_gps_week(2399, f64::from(s)).unwrap();
    for (name, first, second, from, count, left_out) in [
        ("late", (100, 5), (200_000, 8), 200_000, 8, 5),
        ("early", (200_000, 8), (100, 5), 200_000, 8, 5),
        ("equal", (100, 5), (200_000, 5), 100, 5, 5),
    ] {
        let bytes = [stretch(first.0, first.1), stretch(second.0, second.1)].concat();
        let shown = pass(name, &bytes).expect("read");
        assert_eq!(shown.facts.start, week(from), "{name}");
        assert_eq!(shown.facts.end, week(from + count - 1), "{name}");
        assert_eq!(shown.facts.left_out, Some(left_out), "{name}");
        assert_eq!(shown.facts.positions, count as usize, "{name}");
        assert_eq!(shown.model.counts.total(), u64::from(count) * 2, "{name}");
    }
}

// Messages with no time of a week say nothing about when they were sent.
#[test]
fn a_recording_without_a_time_is_not_shown() {
    let poll = Frame::poll(MonVer::CLASS, MonVer::ID).to_bytes();
    for (name, bytes) in [("poll", poll.repeat(20)), ("empty", Vec::new())] {
        assert_eq!(pass(name, &bytes).err(), Some(Unread::NoTime), "{name}");
    }
    // A message that is cut at the end is left out.
    let mut cut = stretch(100, 3);
    cut.truncate(cut.len() - 5);
    let shown = pass("cut", &cut).expect("read");
    assert_eq!(shown.facts.positions, 2);
}

#[test]
fn a_file_that_cannot_be_read_says_why_without_its_folder() {
    let folder = LogFile::new("secretfolder", b"");
    for path in [folder.0.join("gone.ubx"), folder.0.clone()] {
        let progress = Progress::default();
        let failed = read(&path, ReceiverId::FIRST, Instant::now(), &progress);
        let Err(Unread::Text(text)) = failed else {
            panic!("a text for {path:?}");
        };
        assert!(!text.is_empty() && !text.contains("secretfolder"), "{text}");
    }
}

#[test]
fn a_cancelled_pass_gives_no_data() {
    let file = LogFile::new("cancel", LOG);
    let progress = Progress::default();
    progress.cancel();
    let result = read(&file.path(), ReceiverId::FIRST, Instant::now(), &progress);
    assert!(result.is_err());
}

// An answer of the receiver to an old request says nothing of the program's own.
#[test]
fn the_status_of_a_recording_is_not_that_of_an_old_answer() {
    let ack = Frame::new(0x05, 0x01, vec![0x06, 0x8a]).unwrap().to_bytes();
    let bytes = [stretch(100, 3), ack].concat();
    let shown = pass("ack", &bytes).expect("read");
    assert_eq!(shown.model.counts.total(), 7);
    assert_eq!(shown.model.status, NOTHING_SENT_TEXT);
}
