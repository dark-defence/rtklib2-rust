use std::collections::VecDeque;
use std::sync::mpsc;
use std::time::Duration;

use rtklib2_formats::ubx::mon::{MonRf, MonVer};
use rtklib2_formats::ubx::nav::{NavDop, NavHpPosLlh, NavPvt};
use rtklib2_formats::ubx::nav_sat::{NavSat, NavSig};
use rtklib2_formats::ubx::rxm_raw::RxmRaw;
use rtklib2_formats::ubx::{Message, ReaderStats};
use rtklib2_stream::Error;
use rtklib2_stream::session::{SessionEvent, SessionStats, UbxSppSession};

use super::*;
use crate::live_spp::spp_options;
use crate::session::{ByteLink, Command, Event, EventSink, Flow, Session};

/// The public UBX log of a receiver.
pub(crate) const LOG: &[u8] = include_bytes!("../../../../testdata/raw/ubx_20080526.ubx");

/// The epochs of the log: its RXM-RAW messages, counted in the stored run of
/// RTKLIB-EX.
pub(crate) const LOG_EPOCHS: usize = 242;

/// Text that is no frame, put between the frames of the mixed log.
const NO_FRAME: &[u8] = b"$GNGGA,1,2*5A\r\n";

/// A made-up message of `len` bytes of 0, but for the time of week at `itow_at` and
/// one more byte: the version of NAV-SAT.
fn made<M: Message>(len: usize, itow_at: Option<usize>, itow_ms: u32, version: u8) -> Frame {
    let mut payload = vec![0u8; len];
    if let Some(at) = itow_at {
        payload[at..at + 4].copy_from_slice(&itow_ms.to_le_bytes());
    }
    if version != 0 {
        payload[4] = version;
    }
    Frame::new(M::CLASS, M::ID, payload).unwrap()
}

/// The frames of the public log, and after each epoch six made-up messages of the
/// same time of week: NAV-PVT, NAV-HPPOSLLH, NAV-DOP, NAV-SAT, NAV-SIG, MON-RF.
/// Lengths and offsets: UBX-22008968 R01, 3.14 and 3.15.
fn mixed() -> (Vec<u8>, Vec<Frame>) {
    let mut reader = FrameReader::new();
    reader.push(LOG);
    let mut bytes = Vec::new();
    let mut frames = Vec::new();
    while let Some(frame) = reader.next_frame() {
        let epoch = frame.decode::<RxmRaw>().map(|raw| raw.unwrap().itow_ms);
        bytes.extend(frame.to_bytes());
        frames.push(frame);
        let Some(itow) = epoch else { continue };
        bytes.extend_from_slice(NO_FRAME);
        for frame in [
            made::<NavPvt>(92, Some(0), itow, 0),
            made::<NavHpPosLlh>(36, Some(4), itow, 0),
            made::<NavDop>(18, Some(0), itow, 0),
            made::<NavSat>(8, Some(0), itow, 1),
            made::<NavSig>(8, Some(0), itow, 0),
            made::<MonRf>(4, None, itow, 0),
        ] {
            bytes.extend(frame.to_bytes());
            frames.push(frame);
        }
    }
    (bytes, frames)
}

/// What one way through the bytes gave.
#[derive(Default)]
struct Outcome {
    decoded: Vec<Decoded>,
    events: Vec<SessionEvent>,
    bytes_read: u64,
    reader: ReaderStats,
    stats: SessionStats,
}

impl Outcome {
    fn take(&mut self, update: SppUpdate) {
        self.events.extend(update.events);
        self.stats = update.stats;
    }
}

/// A port that gives these reads and takes no write.
pub(crate) struct Link(pub(crate) VecDeque<Vec<u8>>);

impl ByteLink for Link {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        let Some(bytes) = self.0.pop_front() else {
            return Ok(0);
        };
        buffer[..bytes.len()].copy_from_slice(&bytes);
        Ok(bytes.len())
    }

    fn write_all(&mut self, _: &[u8]) -> Result<(), Error> {
        panic!("nothing is written");
    }
}

/// The live connection over the bytes, in reads of `piece` bytes.
fn through_session(bytes: &[u8], piece: usize) -> Outcome {
    let reads: VecDeque<Vec<u8>> = bytes.chunks(piece).map(<[u8]>::to_vec).collect();
    let steps = reads.len();
    let (event_sender, events) = mpsc::sync_channel(4096);
    let (commands, command_receiver) = mpsc::channel();
    let sink = EventSink::new(event_sender, Box::new(|| {}));
    let timeout = Duration::from_secs(10);
    let mut session = Session::new(Link(reads), sink, command_receiver, timeout, Vec::new());
    commands.send(Command::StartSpp(SppRun::test(1))).unwrap();
    let mut outcome = Outcome::default();
    for _ in 0..steps {
        assert_eq!(session.step(), Flow::Continue);
        for event in events.try_iter() {
            match event {
                Event::Message(decoded, _) => outcome.decoded.push(decoded),
                Event::Spp(update) => outcome.take(update),
                Event::Stats(stats) => {
                    assert_eq!(stats.dropped_events, 0);
                    outcome.bytes_read = stats.bytes_read;
                    outcome.reader = stats.reader;
                }
                other => panic!("{other:?}"),
            }
        }
    }
    outcome
}

/// The intake alone, in pieces of 64 KiB.
fn through_intake(bytes: &[u8]) -> Outcome {
    let mut intake = Intake::new();
    intake.start_spp(SppRun::test(1));
    let mut outcome = Outcome::default();
    for piece in bytes.chunks(64 * 1024) {
        intake.push(piece);
        while let Some((frame, decoded)) = intake.next() {
            assert_eq!(decoded, Decoded::from_frame(&frame));
            outcome.decoded.push(decoded);
        }
        if let Some(update) = intake.take_spp_update(Instant::now()) {
            outcome.take(update);
        }
    }
    (outcome.bytes_read, outcome.reader) = intake.counters();
    outcome
}

/// The events of the library alone over the same bytes.
fn library_events(bytes: &[u8]) -> Vec<SessionEvent> {
    let mut session = UbxSppSession::new(spp_options(false));
    let mut events = Vec::new();
    session.push_bytes(bytes, &mut events);
    events
}

fn epochs(events: &[SessionEvent]) -> usize {
    events
        .iter()
        .filter(|event| matches!(event, SessionEvent::Epoch { .. }))
        .count()
}

#[test]
fn a_connection_and_the_intake_alone_give_the_same() {
    let (bytes, frames) = mixed();
    let decoded: Vec<Decoded> = frames.iter().map(Decoded::from_frame).collect();
    // Each made-up message decodes as its kind, so none of them is `Other`.
    for class_id in [
        (NavPvt::CLASS, NavPvt::ID),
        (NavHpPosLlh::CLASS, NavHpPosLlh::ID),
        (NavDop::CLASS, NavDop::ID),
        (NavSat::CLASS, NavSat::ID),
        (NavSig::CLASS, NavSig::ID),
        (MonRf::CLASS, MonRf::ID),
    ] {
        let count = decoded
            .iter()
            .filter(|d| !matches!(d, Decoded::Other { .. }) && d.class_id() == class_id)
            .count();
        assert_eq!(count, LOG_EPOCHS, "{class_id:?}");
    }
    assert!(
        !decoded
            .iter()
            .any(|d| d.class_id() == (MonVer::CLASS, MonVer::ID))
    );
    let alone = through_intake(&bytes);
    assert_eq!(alone.decoded, decoded);
    assert_eq!(alone.events, library_events(&bytes));
    assert_eq!(epochs(&alone.events), LOG_EPOCHS);
    assert_eq!(alone.bytes_read, bytes.len() as u64);
    assert_eq!(
        alone.reader.skipped_bytes,
        (LOG_EPOCHS * NO_FRAME.len()) as u64
    );
    for piece in [1, 7, 512, 4096] {
        let live = through_session(&bytes, piece);
        assert_eq!(live.decoded, alone.decoded, "reads of {piece}");
        assert_eq!(live.events, alone.events, "reads of {piece}");
        assert_eq!(live.bytes_read, alone.bytes_read, "reads of {piece}");
        assert_eq!(live.reader, alone.reader, "reads of {piece}");
        assert_eq!(live.stats, alone.stats, "reads of {piece}");
    }
}

#[test]
fn the_public_log_alone_has_its_epochs() {
    let alone = through_intake(LOG);
    assert_eq!(epochs(&alone.events), LOG_EPOCHS);
    assert_eq!(alone.events, library_events(LOG));
}
