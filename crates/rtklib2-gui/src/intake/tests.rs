use rtklib2_formats::ubx::ReaderStats;
use rtklib2_stream::session::{SessionEvent, SessionStats, UbxSppSession};

use super::*;
use crate::live_spp::spp_options;

/// The public UBX log of a receiver.
const LOG: &[u8] = include_bytes!("../../../../testdata/raw/ubx_20080526.ubx");

/// The epochs of the log: its RXM-RAW messages, counted in the stored run of
/// RTKLIB-EX.
const LOG_EPOCHS: usize = 242;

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
fn l1_the_public_log_alone_has_its_epochs() {
    let alone = through_intake(LOG);
    assert_eq!(epochs(&alone.events), LOG_EPOCHS);
    assert_eq!(alone.events, library_events(LOG));
}
