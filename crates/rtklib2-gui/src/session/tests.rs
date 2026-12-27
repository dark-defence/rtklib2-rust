use std::cell::Cell;
use std::collections::VecDeque;
use std::io::ErrorKind;
use std::sync::{Arc, Mutex};

use super::*;
use crate::recorder::{Recorder, test_support::SharedSink};
use rtklib2_formats::rtcm3::Rtcm3Frame;
use rtklib2_formats::ubx::ack::AckAck;
use rtklib2_formats::ubx::cfg::MAX_ITEMS;
use rtklib2_formats::ubx::rawx::Rawx;
use rtklib2_formats::ubx::sfrbx::Sfrbx;
use rtklib2_stream::rtk_session::{RtkSession, RtkSessionEvent, RtkSessionOptions};
use rtklib2_stream::session::{SessionEvent, UbxSppSession};

use crate::live_rtk::tests::{Pair, public_pair};
use crate::live_spp::{SppRun, spp_options};

/// Long timeout, so that a fake read that returns at once is a fast empty read
/// whatever the load of the machine.
const LONG_TIMEOUT: Duration = Duration::from_secs(10);

/// A fake port: a list of read results, and the bytes written.
struct FakeLink {
    reads: VecDeque<Result<Vec<u8>, ErrorKind>>,
    written: Arc<Mutex<Vec<u8>>>,
    fail_writes: bool,
    /// Gets "link dropped" when the link is dropped.
    log: Arc<Mutex<Vec<&'static str>>>,
}

impl Drop for FakeLink {
    fn drop(&mut self) {
        self.log.lock().unwrap().push("link dropped");
    }
}

impl FakeLink {
    fn new(reads: Vec<Result<Vec<u8>, ErrorKind>>) -> (FakeLink, Arc<Mutex<Vec<u8>>>) {
        let written = Arc::new(Mutex::new(Vec::new()));
        let link = FakeLink {
            reads: reads.into(),
            written: Arc::clone(&written),
            fail_writes: false,
            log: Arc::default(),
        };
        (link, written)
    }
}

impl ByteLink for FakeLink {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        match self.reads.pop_front() {
            Some(Ok(bytes)) => {
                buffer[..bytes.len()].copy_from_slice(&bytes);
                Ok(bytes.len())
            }
            Some(Err(kind)) => Err(Error::Io(std::io::Error::from(kind))),
            // Out of script: behave like a quiet port.
            None => Ok(0),
        }
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.fail_writes {
            return Err(Error::Io(std::io::Error::from(ErrorKind::BrokenPipe)));
        }
        self.written.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }
}

fn make_session(
    link: FakeLink,
    capacity: usize,
) -> (Session<FakeLink>, Receiver<Event>, Sender<Command>) {
    make_session_with(link, capacity, Vec::new())
}

fn make_session_with(
    link: FakeLink,
    capacity: usize,
    startup: Vec<(Tag, Request)>,
) -> (Session<FakeLink>, Receiver<Event>, Sender<Command>) {
    let (event_sender, event_receiver) = mpsc::sync_channel(capacity);
    let (command_sender, command_receiver) = mpsc::channel();
    let sink = EventSink::new(event_sender, Box::new(|| {}));
    (
        Session::new(link, sink, command_receiver, LONG_TIMEOUT, startup),
        event_receiver,
        command_sender,
    )
}

/// Frames of the library: an ACK-ACK, a frame of another kind, a second ACK-ACK.
fn frame_bytes() -> (Vec<u8>, Vec<Decoded>) {
    let ack1 = Frame::new(0x05, 0x01, vec![0x06, 0x8a]).unwrap();
    let other = Frame::new(0x01, 0x07, vec![0u8; 5]).unwrap();
    let ack2 = Frame::new(0x05, 0x01, vec![0x06, 0x01]).unwrap();
    let mut bytes = ack1.to_bytes();
    bytes.extend(other.to_bytes());
    bytes.extend(ack2.to_bytes());
    let expected = vec![
        Decoded::AckAck(AckAck {
            class: 0x06,
            id: 0x8a,
        }),
        Decoded::Other {
            class: 0x01,
            id: 0x07,
        },
        Decoded::AckAck(AckAck {
            class: 0x06,
            id: 0x01,
        }),
    ];
    (bytes, expected)
}

#[test]
fn pieces_give_the_same_events_in_order() {
    let (bytes, expected) = frame_bytes();
    for piece_len in [1, 2, 3, 5, 7, bytes.len()] {
        let mut core = SessionCore::new();
        let mut decoded = Vec::new();
        for piece in bytes.chunks(piece_len) {
            decoded.extend(core.push_bytes(piece, Duration::ZERO).decoded);
        }
        assert_eq!(decoded, expected, "piece length {piece_len}");
        let (bytes_read, reader) = core.counters();
        assert_eq!(bytes_read, bytes.len() as u64);
        assert_eq!(reader.frames, 3);
        assert_eq!(reader.skipped_bytes, 0);
    }
}

// NMEA text between frames is skipped and counted: 15 and 17 bytes below.
#[test]
fn nmea_between_frames_raises_the_skipped_count() {
    let (bytes, expected) = frame_bytes();
    let nmea_a = b"$GNGGA,1,2*5A\r\n";
    let nmea_b = b"$GNRMC,3,4,5*5B\r\n";
    assert_eq!((nmea_a.len(), nmea_b.len()), (15, 17));
    let ack_len = Frame::new(0x05, 0x01, vec![0x06, 0x8a])
        .unwrap()
        .to_bytes()
        .len();
    let mut stream = Vec::new();
    stream.extend_from_slice(nmea_a);
    stream.extend_from_slice(&bytes[..ack_len]);
    stream.extend_from_slice(nmea_b);
    stream.extend_from_slice(&bytes[ack_len..]);
    let mut core = SessionCore::new();
    let decoded = core.push_bytes(&stream, Duration::ZERO).decoded;
    assert_eq!(decoded, expected);
    let (_, reader) = core.counters();
    assert_eq!(reader.skipped_bytes, (nmea_a.len() + nmea_b.len()) as u64);
}

// Source: UBX-22008968 R01 3.14.15 and a poll that a u-blox receiver answered.
#[test]
fn connect_bytes_are_the_mon_ver_poll() {
    assert_eq!(
        mon_ver_poll().to_bytes(),
        [0xb5, 0x62, 0x0a, 0x04, 0x00, 0x00, 0x0e, 0x34]
    );
}

#[test]
fn start_writes_the_poll_and_sends_opened() {
    let (link, written) = FakeLink::new(vec![]);
    let (mut session, events, _commands) =
        make_session_with(link, 8, vec![(Tag(0), Request::VersionPoll)]);
    assert_eq!(session.start(), Flow::Continue);
    assert_eq!(
        *written.lock().unwrap(),
        [0xb5, 0x62, 0x0a, 0x04, 0x00, 0x00, 0x0e, 0x34]
    );
    assert_eq!(events.try_recv().unwrap(), Event::Opened);
}

#[test]
fn failed_poll_write_stops_the_session() {
    let (mut link, _) = FakeLink::new(vec![]);
    link.fail_writes = true;
    let (mut session, _events, _commands) =
        make_session_with(link, 8, vec![(Tag(0), Request::VersionPoll)]);
    assert!(matches!(session.start(), Flow::Stop(_)));
}

// Ok(n), Ok(0) and Err; only the first Err ends the session. Each Ok(0) below is a
// fast empty read; there are far fewer than MAX_FAST_EMPTY_READS of them.
#[test]
fn disconnect_on_the_first_error_only() {
    let (bytes, _) = frame_bytes();
    let (link, _) = FakeLink::new(vec![
        Ok(bytes),
        Ok(Vec::new()),
        Ok(Vec::new()),
        Err(ErrorKind::UnexpectedEof),
        Ok(vec![1, 2, 3]),
    ]);
    let (mut session, _events, _commands) = make_session(link, 64);
    assert_eq!(session.step(), Flow::Continue);
    assert_eq!(session.step(), Flow::Continue);
    assert_eq!(session.step(), Flow::Continue);
    match session.step() {
        Flow::Stop(text) => assert!(text.starts_with("Disconnected: "), "{text}"),
        Flow::Continue => panic!("the error must end the session"),
    }
}

// The 100th fast empty read ends it.
#[test]
fn hundred_fast_empty_reads_end_the_session() {
    let (link, _) = FakeLink::new(vec![]);
    let (mut session, _events, _commands) = make_session(link, 8);
    for _ in 0..(MAX_FAST_EMPTY_READS - 1) {
        assert_eq!(session.step(), Flow::Continue);
    }
    match session.step() {
        Flow::Stop(text) => assert_eq!(text, NO_DATA_TEXT),
        Flow::Continue => panic!("the 100th fast empty read must end the session"),
    }
}

#[test]
fn fast_empty_counter_rules() {
    let timeout = Duration::from_millis(50);
    let fast = Duration::from_millis(24);
    let slow = Duration::from_millis(25);
    let mut counter = FastEmptyReads::default();
    for _ in 0..(MAX_FAST_EMPTY_READS - 1) {
        assert!(!counter.observe(0, fast, timeout));
    }
    assert_eq!(counter.count(), MAX_FAST_EMPTY_READS - 1);
    assert!(counter.observe(0, fast, timeout));
    // A slow empty read (half of the timeout or more) sets the count to 0.
    let mut counter = FastEmptyReads::default();
    for _ in 0..(MAX_FAST_EMPTY_READS - 1) {
        counter.observe(0, fast, timeout);
    }
    assert!(!counter.observe(0, slow, timeout));
    assert_eq!(counter.count(), 0);
    // A read with data sets the count to 0, however fast.
    for _ in 0..(MAX_FAST_EMPTY_READS - 1) {
        counter.observe(0, fast, timeout);
    }
    assert!(!counter.observe(3, Duration::ZERO, timeout));
    assert_eq!(counter.count(), 0);
    // After the reset it takes 100 reads again.
    for _ in 0..(MAX_FAST_EMPTY_READS - 1) {
        assert!(!counter.observe(0, fast, timeout));
    }
    assert!(counter.observe(0, fast, timeout));
}

#[test]
fn disconnect_command_and_a_gone_user_interface_stop() {
    let (link, _) = FakeLink::new(vec![]);
    let (mut session, _events, commands) = make_session(link, 8);
    commands.send(Command::Disconnect).unwrap();
    assert_eq!(session.step(), Flow::Stop("Disconnected".to_owned()));
    let (link, _) = FakeLink::new(vec![]);
    let (mut session, _events, commands) = make_session(link, 8);
    drop(commands);
    assert!(matches!(session.step(), Flow::Stop(_)));
}

// A channel with room for 2 events: the oldest 2 stay, the others are dropped and
// counted, and the recorder still gets every byte.
#[test]
fn full_channel_drops_and_counts_but_recording_gets_every_byte() {
    let (bytes, _) = frame_bytes();
    let mut reads = Vec::new();
    let mut all = Vec::new();
    for _ in 0..5 {
        reads.push(Ok(bytes.clone()));
        all.extend_from_slice(&bytes);
    }
    let (link, _) = FakeLink::new(reads);
    let (mut session, events, _commands) = make_session(link, 2);
    let sink = SharedSink::default();
    session.recorder = Some(Recorder::from_writer(
        Box::new(sink.clone()),
        PathBuf::from("test.ubx"),
    ));
    for _ in 0..5 {
        assert_eq!(session.step(), Flow::Continue);
    }
    // 5 reads send 3 messages and 1 stats each: 20 events; 2 fit.
    assert_eq!(session.sink.dropped(), 18);
    assert_eq!(*sink.0.lock().unwrap(), all);
    assert_eq!(
        session.recorder.as_ref().unwrap().bytes_written(),
        all.len() as u64
    );
    let first = events.try_recv().unwrap();
    let second = events.try_recv().unwrap();
    assert!(matches!(first, Event::Message(Decoded::AckAck(_), _)));
    assert!(matches!(second, Event::Message(Decoded::Other { .. }, _)));
    assert!(events.try_recv().is_err());
}

// Stats show the dropped count and the recorded bytes.
#[test]
fn stats_event_has_the_counters() {
    let (bytes, _) = frame_bytes();
    let (link, _) = FakeLink::new(vec![Ok(bytes.clone())]);
    let (mut session, events, _commands) = make_session(link, 16);
    session.step();
    let mut last = None;
    while let Ok(event) = events.try_recv() {
        if let Event::Stats(stats) = event {
            last = Some(stats);
        }
    }
    let stats = last.unwrap();
    assert_eq!(stats.bytes_read, bytes.len() as u64);
    assert_eq!(stats.reader.frames, 3);
    assert_eq!(stats.dropped_events, 0);
    assert_eq!(stats.recorded_bytes, 0);
}

#[test]
fn recording_commands_write_a_file_with_the_bytes() {
    let (bytes, _) = frame_bytes();
    let (link, _) = FakeLink::new(vec![Ok(bytes.clone()), Ok(vec![0xaa, 0xbb])]);
    let (mut session, events, commands) = make_session(link, 64);
    let path = std::env::temp_dir().join(format!(
        "rtklib2_gui_session_test_{}.ubx",
        std::process::id()
    ));
    commands
        .send(Command::StartRecording(path.clone()))
        .unwrap();
    session.step();
    session.step();
    commands.send(Command::StopRecording).unwrap();
    session.step();
    let mut expected = bytes;
    expected.extend_from_slice(&[0xaa, 0xbb]);
    let content = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(content, expected);
    let mut started = false;
    let mut stopped = None;
    while let Ok(event) = events.try_recv() {
        match event {
            Event::RecordingStarted(p) => started = p == path,
            Event::RecordingStopped { bytes, .. } => stopped = Some(bytes),
            _ => (),
        }
    }
    assert!(started);
    assert_eq!(stopped, Some(expected.len() as u64));
}

#[test]
fn recording_to_a_missing_folder_reports_a_failure() {
    let (link, _) = FakeLink::new(vec![]);
    let (mut session, events, commands) = make_session(link, 8);
    let path = std::env::temp_dir()
        .join("rtklib2_gui_missing_folder_for_test")
        .join("x.ubx");
    commands.send(Command::StartRecording(path)).unwrap();
    assert_eq!(session.step(), Flow::Continue);
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::RecordingFailed(_)
    ));
}

#[test]
fn finish_flushes_the_recording_and_sends_disconnected_last() {
    let (link, _) = FakeLink::new(vec![]);
    let (mut session, events, _commands) = make_session(link, 8);
    let sink = SharedSink::default();
    session.recorder = Some(Recorder::from_writer(
        Box::new(sink),
        PathBuf::from("test.ubx"),
    ));
    session.finish("gone".to_owned());
    assert!(matches!(
        events.try_recv().unwrap(),
        Event::RecordingStopped { bytes: 0, .. }
    ));
    assert_eq!(
        events.try_recv().unwrap(),
        Event::Disconnected("gone".to_owned())
    );
}

// The log gets "link dropped" when the link is dropped and "repaint" after each
// event that is sent. With no recording, `finish` sends one event, so the link
// must be dropped before the first "repaint".
#[test]
fn finish_drops_the_link_before_it_sends_disconnected() {
    let (link, _) = FakeLink::new(vec![]);
    let log = Arc::clone(&link.log);
    let (event_sender, events) = mpsc::sync_channel(8);
    let (_command_sender, command_receiver) = mpsc::channel();
    let repaint_log = Arc::clone(&log);
    let sink = EventSink::new(
        event_sender,
        Box::new(move || repaint_log.lock().unwrap().push("repaint")),
    );
    let session = Session::new(link, sink, command_receiver, LONG_TIMEOUT, Vec::new());
    session.finish("gone".to_owned());
    assert_eq!(*log.lock().unwrap(), ["link dropped", "repaint"]);
    assert_eq!(
        events.try_recv().unwrap(),
        Event::Disconnected("gone".to_owned())
    );
}

/// The bytes of an UBX-ACK-ACK (`ack`) or UBX-ACK-NAK of the message `class`, `id`
/// (UBX-22008968 R01, 3.9: ACK-NAK is 0x05 0x00, ACK-ACK is 0x05 0x01).
fn ack_bytes(ack: bool, class: u8, id: u8) -> Vec<u8> {
    let ack_id = if ack { 0x01 } else { 0x00 };
    Frame::new(0x05, ack_id, vec![class, id])
        .unwrap()
        .to_bytes()
}

/// Class and id of UBX-CFG-VALSET (3.10.26).
const VALSET: (u8, u8) = (0x06, 0x8a);

/// Class and id of UBX-CFG-VALGET (3.10.25).
const VALGET: (u8, u8) = (0x06, 0x8b);

/// All the events that are waiting, in order.
fn drain(events: &Receiver<Event>) -> Vec<Event> {
    std::iter::from_fn(|| events.try_recv().ok()).collect()
}

/// The reports among some events, in order.
fn reports_of(events: Vec<Event>) -> Vec<RequestReport> {
    events
        .into_iter()
        .filter_map(|event| match event {
            Event::Report(report) => Some(report),
            _ => None,
        })
        .collect()
}

/// The request of the GUI messages and its frame.
fn gui_request() -> Request {
    Request::MessagesOn(MessageSet::Gui)
}

fn gui_frame() -> Frame {
    request_frame(&gui_request()).unwrap()
}

fn raw_request() -> Request {
    Request::MessagesOn(MessageSet::Raw)
}

/// A VALGET poll of RAM for two keys.
fn read_request() -> Request {
    Request::Read(ReadRequest {
        layer: Layer::Ram,
        keys: vec![keys::NAVSPG_DYNMODEL.id, keys::RATE_MEAS.id],
    })
}

/// An UBX-CFG-VALGET answer of the RAM layer, position 0, with CFG-NAVSPG-DYNMODEL = 0
/// and CFG-RATE-MEAS = 1000, written by hand (3.10.25.2: version 1, layer U1,
/// position U2, then key U4 and value; 3.4: frame and checksum). The checksum 37 30
/// of the document's Fletcher sum was worked out with a separate script.
const VALGET_ANSWER_BYTES: [u8; 23] = [
    0xb5, 0x62, 0x06, 0x8b, 0x0f, 0x00, // header, class, id, length 15
    0x01, 0x00, 0x00, 0x00, // version 1, layer RAM, position 0
    0x21, 0x00, 0x11, 0x20, 0x00, // CFG-NAVSPG-DYNMODEL = 0
    0x01, 0x00, 0x21, 0x30, 0xe8, 0x03, // CFG-RATE-MEAS = 1000
    0x30, 0x37, // checksum
];

fn ack_valget() -> Vec<u8> {
    ack_bytes(true, VALGET.0, VALGET.1)
}

/// Runs one step at time `ms` milliseconds.
fn step_at(session: &mut Session<FakeLink>, now: &Cell<Duration>, ms: u64) {
    now.set(Duration::from_millis(ms));
    session.step_with(&|| now.get());
}

/// A started session with its events, its commands, the written bytes and the clock.
type Started = (
    Session<FakeLink>,
    Receiver<Event>,
    Sender<Command>,
    Arc<Mutex<Vec<u8>>>,
    Cell<Duration>,
);

/// A session with a fake link whose reads are `reads`, started at time 0 with the
/// startup requests, tags 0, 1, ...
fn started_session(reads: Vec<Result<Vec<u8>, ErrorKind>>, startup: Vec<Request>) -> Started {
    let (link, written) = FakeLink::new(reads);
    let tagged = startup
        .into_iter()
        .enumerate()
        .map(|(n, request)| (Tag(n as u64), request))
        .collect();
    let (mut session, events, commands) = make_session_with(link, 64, tagged);
    let now = Cell::new(Duration::ZERO);
    session.start_with(&|| now.get());
    (session, events, commands, written, now)
}

// Key IDs and names: UBX-22008968 R01, 6.9.11 (pages 250 and later). The value
// of each item is 1 (U1). The payload of VALSET (3.10.26.1) is: version 0, layers
// 0x01 (RAM), two reserved bytes, then each key (U4, little endian) and its value.
fn expected_valset(keys: &[u32]) -> Vec<u8> {
    let mut payload = vec![0x00, 0x01, 0x00, 0x00];
    for key in keys {
        payload.extend_from_slice(&key.to_le_bytes());
        payload.push(1);
    }
    payload
}

#[test]
fn the_two_valset_frames_are_the_library_valset_of_the_listed_keys_in_ram() {
    // CFG-MSGOUT-UBX_NAV_PVT_USB, _NAV_HPPOSLLH_USB, _NAV_DOP_USB, _NAV_SAT_USB,
    // _NAV_SIG_USB, _MON_RF_USB.
    let gui = [
        0x2091_0009,
        0x2091_0036,
        0x2091_003b,
        0x2091_0018,
        0x2091_0348,
        0x2091_035c,
    ];
    // CFG-MSGOUT-UBX_RXM_RAWX_USB and _RXM_SFRBX_USB.
    let raw = [0x2091_02a7, 0x2091_0234];
    let ram = cfg::Layers {
        ram: true,
        bbr: false,
        flash: false,
    };
    for (frame, keys) in [
        (gui_frame(), &gui[..]),
        (request_frame(&raw_request()).unwrap(), &raw[..]),
    ] {
        let items: Vec<_> = keys
            .iter()
            .map(|&key| {
                let value = cfg::RawValue::new(cfg::ValueSize::One, 1).unwrap();
                (cfg::KeyId::new(key), value)
            })
            .collect();
        assert_eq!(frame, cfg::valset(ram, &items).unwrap());
        assert_eq!((frame.class(), frame.id()), VALSET);
        assert_eq!(frame.payload(), expected_valset(keys));
    }
}

// The bytes of the six-key GUI VALSET, written by hand from UBX-22008968 R01:
// 3.10.26.1 (payload: version 0, layers 0x01, two reserved bytes, then key U4 and
// value U1 for each item), 6.9.11 (key IDs), 3.4 (frame: B5 62, class, id, length
// U2, payload, Fletcher checksum over class to payload end). Payload 4 + 5 * 6 = 34
// (0x22) bytes. The checksum bytes 1b b8 come from the 8-bit Fletcher sum of the
// document (3.4), worked out with a separate script, not with the program.
const GUI_VALSET_BYTES: [u8; 42] = [
    0xb5, 0x62, 0x06, 0x8a, 0x22, 0x00, // header, class, id, length
    0x00, 0x01, 0x00, 0x00, // version, layers RAM, reserved
    0x09, 0x00, 0x91, 0x20, 0x01, // NAV_PVT_USB
    0x36, 0x00, 0x91, 0x20, 0x01, // NAV_HPPOSLLH_USB
    0x3b, 0x00, 0x91, 0x20, 0x01, // NAV_DOP_USB
    0x18, 0x00, 0x91, 0x20, 0x01, // NAV_SAT_USB
    0x48, 0x03, 0x91, 0x20, 0x01, // NAV_SIG_USB
    0x5c, 0x03, 0x91, 0x20, 0x01, // MON_RF_USB
    0x1b, 0xb8, // checksum
];

#[test]
fn the_gui_valset_bytes_are_the_hand_written_frame() {
    assert_eq!(gui_frame().to_bytes(), GUI_VALSET_BYTES);
}

// S1, part 1: the hand-written bytes of every kind of request. Sources: the frame
// layout of 3.4; the payloads of 3.10.19 (CFG-RST: navBbrMask U2, resetMode U1,
// reserved U1), 3.10.24.1 (VALDEL: version 0, layers bit 1 BBR and bit 2 Flash, two
// reserved bytes, keys U4), 3.10.25.1 (VALGET: version 0, layer, position U2, keys
// U4), 3.10.26.1 (VALSET: version 0, layers bit 0 RAM, bit 1 BBR, bit 2 Flash, two
// reserved bytes, key U4 and value); the Key IDs of 6.9.11 (MSGOUT), 6.9.14
// (CFG-NAVSPG-DYNMODEL 0x20110021) and 6.9.28 (CFG-TMODE-MODE 0x20030001). Every
// checksum was worked out with a separate script and is checked below by a loop.
const MON_VER_BYTES: [u8; 8] = [0xb5, 0x62, 0x0a, 0x04, 0x00, 0x00, 0x0e, 0x34];
const RAW_VALSET_BYTES: [u8; 22] = [
    0xb5, 0x62, 0x06, 0x8a, 0x0e, 0x00, // header
    0x00, 0x01, 0x00, 0x00, // version 0, RAM, reserved
    0xa7, 0x02, 0x91, 0x20, 0x01, // RXM_RAWX_USB = 1
    0x34, 0x02, 0x91, 0x20, 0x01, // RXM_SFRBX_USB = 1
    0xe2, 0x89, // checksum
];
/// Poll of RAM for the eight message outputs: the six of the GUI, then RAWX, SFRBX.
const READ_RAM_MSGOUT_BYTES: [u8; 44] = [
    0xb5, 0x62, 0x06, 0x8b, 0x24, 0x00, // header, length 36
    0x00, 0x00, 0x00, 0x00, // version 0, layer RAM, position 0
    0x09, 0x00, 0x91, 0x20, // NAV_PVT_USB
    0x36, 0x00, 0x91, 0x20, // NAV_HPPOSLLH_USB
    0x3b, 0x00, 0x91, 0x20, // NAV_DOP_USB
    0x18, 0x00, 0x91, 0x20, // NAV_SAT_USB
    0x48, 0x03, 0x91, 0x20, // NAV_SIG_USB
    0x5c, 0x03, 0x91, 0x20, // MON_RF_USB
    0xa7, 0x02, 0x91, 0x20, // RXM_RAWX_USB
    0x34, 0x02, 0x91, 0x20, // RXM_SFRBX_USB
    0x58, 0x9f, // checksum
];
const READ_BBR_DYNMODEL_BYTES: [u8; 16] = [
    0xb5, 0x62, 0x06, 0x8b, 0x08, 0x00, // header
    0x00, 0x01, 0x00, 0x00, // version 0, layer BBR (1), position 0
    0x21, 0x00, 0x11, 0x20, // CFG-NAVSPG-DYNMODEL
    0xec, 0x5e, // checksum
];
/// The polls of CFG-NAVSPG-DYNMODEL for Flash (layer 2) and Default (layer 7), as
/// 3.10.25 of UBX-22008968 R01 numbers the layers. The sums come from a separate
/// script and agree with sums made by hand.
const READ_FLASH_DYNMODEL_BYTES: [u8; 16] = [
    0xb5, 0x62, 0x06, 0x8b, 0x08, 0x00, // header
    0x00, 0x02, 0x00, 0x00, // version 0, layer Flash (2), position 0
    0x21, 0x00, 0x11, 0x20, // CFG-NAVSPG-DYNMODEL
    0xed, 0x65, // checksum
];
const READ_DEFAULT_DYNMODEL_BYTES: [u8; 16] = [
    0xb5, 0x62, 0x06, 0x8b, 0x08, 0x00, // header
    0x00, 0x07, 0x00, 0x00, // version 0, layer Default (7), position 0
    0x21, 0x00, 0x11, 0x20, // CFG-NAVSPG-DYNMODEL
    0xf2, 0x88, // checksum
];
const WRITE_RAM_BBR_DYNMODEL_BYTES: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, // header
    0x00, 0x03, 0x00, 0x00, // version 0, layers RAM and BBR (0x03), reserved
    0x21, 0x00, 0x11, 0x20, 0x02, // CFG-NAVSPG-DYNMODEL = 2
    0xf0, 0x5b, // checksum
];
const WRITE_RAM_TMODE_BYTES: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, // header
    0x00, 0x01, 0x00, 0x00, // version 0, layers RAM (0x01), reserved
    0x01, 0x00, 0x03, 0x20, 0x00, // CFG-TMODE-MODE = 0
    0xbe, 0x7f, // checksum
];
const DELETE_BBR_DYNMODEL_BYTES: [u8; 16] = [
    0xb5, 0x62, 0x06, 0x8c, 0x08, 0x00, // header
    0x00, 0x02, 0x00, 0x00, // version 0, layers BBR (0x02), reserved
    0x21, 0x00, 0x11, 0x20, // CFG-NAVSPG-DYNMODEL
    0xee, 0x70, // checksum
];
const RESET_HOT_BYTES: [u8; 12] = [
    0xb5, 0x62, 0x06, 0x04, 0x04, 0x00, // header
    0x00, 0x00, 0x02, 0x00, // navBbrMask 0x0000, resetMode 0x02, reserved
    0x10, 0x68, // checksum
];
const RESET_WARM_BYTES: [u8; 12] = [
    0xb5, 0x62, 0x06, 0x04, 0x04, 0x00, // header
    0x01, 0x00, 0x02, 0x00, // navBbrMask 0x0001, resetMode 0x02, reserved
    0x11, 0x6c, // checksum
];
const RESET_COLD_BYTES: [u8; 12] = [
    0xb5, 0x62, 0x06, 0x04, 0x04, 0x00, // header
    0xff, 0xff, 0x02, 0x00, // navBbrMask 0xffff, resetMode 0x02, reserved
    0x0e, 0x61, // checksum
];
const RESET_RESTART_BYTES: [u8; 12] = [
    0xb5, 0x62, 0x06, 0x04, 0x04, 0x00, // header
    0x00, 0x00, 0x01, 0x00, // navBbrMask 0x0000, resetMode 0x01, reserved
    0x0f, 0x66, // checksum
];

// Layers of VALSET version 0 (3.10.26.1, page 97 of UBX-22008968 R01): byte 1 is the
// X1 field `layers`, bit 0 RAM, bit 1 BBR, bit 2 Flash; bytes 2 and 3 are reserved0.
// Version 0 has no transaction byte: that byte exists only in version 1 (3.10.26.2,
// pages 97 and 98, "U1 transaction" at byte offset 2), which the program never
// sends. So RAM + Flash is 0x05 and RAM + BBR + Flash is 0x07. The sums below were
// worked out with a separate python script, not with the program.
const WRITE_RAM_FLASH_DYNMODEL_BYTES: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, // header
    0x00, 0x05, 0x00, 0x00, // version 0, layers RAM and Flash (0x05), reserved
    0x21, 0x00, 0x11, 0x20, 0x02, // CFG-NAVSPG-DYNMODEL = 2
    0xf2, 0x6b, // checksum
];
const WRITE_RAM_BBR_FLASH_DYNMODEL_BYTES: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, // header
    0x00, 0x07, 0x00, 0x00, // version 0, layers RAM, BBR and Flash (0x07), reserved
    0x21, 0x00, 0x11, 0x20, 0x02, // CFG-NAVSPG-DYNMODEL = 2
    0xf4, 0x7b, // checksum
];
/// Two items of different sizes in the order of the list: CFG-RATE-MEAS (U2, Key ID
/// 0x30210001, 6.9.18) = 200, then CFG-NAVSPG-DYNMODEL (E1) = 2. Payload 4 + (4 + 2)
/// + (4 + 1) = 15 bytes.
const WRITE_RAM_TWO_ITEMS_BYTES: [u8; 23] = [
    0xb5, 0x62, 0x06, 0x8a, 0x0f, 0x00, // header, length 15
    0x00, 0x01, 0x00, 0x00, // version 0, RAM, reserved
    0x01, 0x00, 0x21, 0x30, 0xc8, 0x00, // CFG-RATE-MEAS = 200 (U2, little endian)
    0x21, 0x00, 0x11, 0x20, 0x02, // CFG-NAVSPG-DYNMODEL = 2 (E1)
    0x0e, 0x79, // checksum
];
// Layers of VALDEL version 0 (3.10.24.1, page 93): byte 1 is the X1 field `layers`,
// bit 1 BBR, bit 2 Flash (no RAM bit); bytes 2 and 3 are reserved0; then the keys U4.
const DELETE_FLASH_DYNMODEL_BYTES: [u8; 16] = [
    0xb5, 0x62, 0x06, 0x8c, 0x08, 0x00, // header
    0x00, 0x04, 0x00, 0x00, // version 0, layers Flash (0x04), reserved
    0x21, 0x00, 0x11, 0x20, // CFG-NAVSPG-DYNMODEL
    0xf0, 0x7e, // checksum
];
/// Two keys in the order of the list: CFG-RATE-MEAS, then CFG-NAVSPG-DYNMODEL.
const DELETE_BBR_TWO_KEYS_BYTES: [u8; 20] = [
    0xb5, 0x62, 0x06, 0x8c, 0x0c, 0x00, // header, length 12
    0x00, 0x02, 0x00, 0x00, // version 0, layers BBR (0x02), reserved
    0x01, 0x00, 0x21, 0x30, // CFG-RATE-MEAS
    0x21, 0x00, 0x11, 0x20, // CFG-NAVSPG-DYNMODEL
    0x44, 0xd6, // checksum
];
/// The 41 Key IDs that the screen reads and deletes, in the order of the screen
/// (6.9.18, 6.9.23, 6.9.14, 6.9.13, 6.9.38, 6.9.39, 6.9.11, 6.9.28, 6.9.8), typed by
/// hand.
const SCREEN_KEY_IDS: [u32; 41] = [
    0x3021_0001,
    0x3021_0002,
    0x1031_001f,
    0x1031_0001,
    0x1031_0003,
    0x1031_0020,
    0x1031_0005,
    0x1031_0021,
    0x1031_0007,
    0x1031_000a,
    0x1031_0022,
    0x1031_000d,
    0x1031_000e,
    0x1031_0024,
    0x1031_0012,
    0x1031_0014,
    0x1031_0015,
    0x1031_0025,
    0x1031_0018,
    0x1031_001a,
    0x2011_0021,
    0x2011_0011,
    0x2011_00a4,
    0x2011_00a3,
    0x2014_0011,
    0x1077_0001,
    0x1077_0002,
    0x1077_0004,
    0x1078_0001,
    0x1078_0002,
    0x1078_0004,
    0x2091_0009,
    0x2091_0036,
    0x2091_003b,
    0x2091_0018,
    0x2091_0348,
    0x2091_035c,
    0x2091_02a7,
    0x2091_0234,
    0x2003_0001,
    0x1041_000d,
];
/// The VALDEL of the screen: all 41 keys in one layer (`layers_byte` 0x02 BBR or 0x04
/// Flash). Payload 4 + 41 * 4 = 168 (0xa8) bytes. `checksum` was worked out with a
/// separate python script.
fn screen_delete_bytes(layers_byte: u8, checksum: [u8; 2]) -> Vec<u8> {
    let mut bytes = vec![
        0xb5,
        0x62,
        0x06,
        0x8c,
        0xa8,
        0x00,
        0x00,
        layers_byte,
        0x00,
        0x00,
    ];
    for id in SCREEN_KEY_IDS {
        bytes.extend_from_slice(&id.to_le_bytes());
    }
    bytes.extend_from_slice(&checksum);
    bytes
}

/// The 22 Key IDs of the library that the screen leaves out, after those of the screen
/// in the order of the list (6.9.28 and 6.9.11), typed by hand.
const OTHER_KEY_IDS: [u32; 22] = [
    0x2003_0002,
    0x4003_0003,
    0x4003_0004,
    0x4003_0005,
    0x2003_0006,
    0x2003_0007,
    0x2003_0008,
    0x4003_0009,
    0x4003_000a,
    0x4003_000b,
    0x2003_000c,
    0x2003_000d,
    0x2003_000e,
    0x4003_000f,
    0x4003_0010,
    0x4003_0011,
    0x2091_02c0,
    0x2091_0361,
    0x2091_0366,
    0x2091_036b,
    0x2091_0370,
    0x2091_0306,
];

/// A VALDEL of all 63 keys of the library, the most that one test sends: payload
/// 4 + 63 * 4 = 256 (0x0100) bytes. `checksum` was worked out with a separate python
/// script.
fn all_delete_bytes(layers_byte: u8, checksum: [u8; 2]) -> Vec<u8> {
    let mut bytes = vec![
        0xb5,
        0x62,
        0x06,
        0x8c,
        0x00,
        0x01,
        0x00,
        layers_byte,
        0x00,
        0x00,
    ];
    for id in SCREEN_KEY_IDS.iter().chain(&OTHER_KEY_IDS) {
        bytes.extend_from_slice(&id.to_le_bytes());
    }
    bytes.extend_from_slice(&checksum);
    bytes
}

/// The hand-written bytes of a request of the test cases. Every `match` over a kind
/// has no catch-all arm, so a new kind does not compile until this test knows it. A
/// value that no test case uses panics: the test then has no bytes for it.
fn hand_written_bytes(request: &Request) -> Vec<u8> {
    match request {
        Request::VersionPoll => MON_VER_BYTES.to_vec(),
        Request::MessagesOn(set) => match set {
            MessageSet::Gui => GUI_VALSET_BYTES.to_vec(),
            MessageSet::Raw => RAW_VALSET_BYTES.to_vec(),
            MessageSet::Survey => panic!("the survey progress has a test of its own"),
        },
        Request::MessagesOff(_) => panic!("the survey progress has a test of its own"),
        Request::Read(read) => match read.layer {
            Layer::Ram => READ_RAM_MSGOUT_BYTES.to_vec(),
            Layer::Bbr => READ_BBR_DYNMODEL_BYTES.to_vec(),
            Layer::Flash => READ_FLASH_DYNMODEL_BYTES.to_vec(),
            Layer::Default => READ_DEFAULT_DYNMODEL_BYTES.to_vec(),
            Layer::Other(_) => panic!("no test case reads this layer"),
        },
        Request::User(user) => match user {
            UserRequest::Write {
                also_bbr,
                also_flash,
                items,
            } => match (*also_bbr, *also_flash, items.len(), items[0].0) {
                (false, false, 1, id) if id == keys::TMODE_MODE.id => {
                    WRITE_RAM_TMODE_BYTES.to_vec()
                }
                (true, false, 1, _) => WRITE_RAM_BBR_DYNMODEL_BYTES.to_vec(),
                (false, true, 1, _) => WRITE_RAM_FLASH_DYNMODEL_BYTES.to_vec(),
                (true, true, 1, _) => WRITE_RAM_BBR_FLASH_DYNMODEL_BYTES.to_vec(),
                (false, false, 2, _) => WRITE_RAM_TWO_ITEMS_BYTES.to_vec(),
                other => panic!("no hand-written bytes for the write {other:?}"),
            },
            UserRequest::Delete { bbr, flash, keys } => match (*bbr, *flash, keys.len()) {
                (true, false, 1) => DELETE_BBR_DYNMODEL_BYTES.to_vec(),
                (false, true, 1) => DELETE_FLASH_DYNMODEL_BYTES.to_vec(),
                (true, false, 2) => DELETE_BBR_TWO_KEYS_BYTES.to_vec(),
                (true, false, 41) => screen_delete_bytes(0x02, [0xc2, 0x12]),
                (false, true, 41) => screen_delete_bytes(0x04, [0xc4, 0x60]),
                (true, false, 63) => all_delete_bytes(0x02, [0xa2, 0x1e]),
                (false, true, 63) => all_delete_bytes(0x04, [0xa4, 0x1c]),
                other => panic!("no hand-written bytes for the delete {other:?}"),
            },
            UserRequest::Reset(kind) => match kind {
                ResetKind::Hot => RESET_HOT_BYTES.to_vec(),
                ResetKind::Warm => RESET_WARM_BYTES.to_vec(),
                ResetKind::Cold => RESET_COLD_BYTES.to_vec(),
                ResetKind::Restart => RESET_RESTART_BYTES.to_vec(),
            },
        },
    }
}

/// Every test case for the hand-written bytes above: one value of each kind.
fn s1_cases() -> Vec<Request> {
    let dynmodel = keys::NAVSPG_DYNMODEL.id;
    let two = cfg::RawValue::new(cfg::ValueSize::One, 2).unwrap();
    let disabled = cfg::RawValue::new(cfg::ValueSize::One, 0).unwrap();
    let msgout = [
        keys::MSGOUT_UBX_NAV_PVT_USB,
        keys::MSGOUT_UBX_NAV_HPPOSLLH_USB,
        keys::MSGOUT_UBX_NAV_DOP_USB,
        keys::MSGOUT_UBX_NAV_SAT_USB,
        keys::MSGOUT_UBX_NAV_SIG_USB,
        keys::MSGOUT_UBX_MON_RF_USB,
        keys::MSGOUT_UBX_RXM_RAWX_USB,
        keys::MSGOUT_UBX_RXM_SFRBX_USB,
    ];
    vec![
        Request::VersionPoll,
        gui_request(),
        raw_request(),
        Request::Read(ReadRequest {
            layer: Layer::Ram,
            keys: msgout.iter().map(|info| info.id).collect(),
        }),
        Request::Read(ReadRequest {
            layer: Layer::Bbr,
            keys: vec![dynmodel],
        }),
        Request::Read(ReadRequest {
            layer: Layer::Flash,
            keys: vec![dynmodel],
        }),
        Request::Read(ReadRequest {
            layer: Layer::Default,
            keys: vec![dynmodel],
        }),
        Request::User(UserRequest::Write {
            also_bbr: true,
            also_flash: false,
            items: vec![(dynmodel, two)],
        }),
        Request::User(UserRequest::Write {
            also_bbr: false,
            also_flash: false,
            items: vec![(keys::TMODE_MODE.id, disabled)],
        }),
        Request::User(UserRequest::Write {
            also_bbr: false,
            also_flash: true,
            items: vec![(dynmodel, two)],
        }),
        Request::User(UserRequest::Write {
            also_bbr: true,
            also_flash: true,
            items: vec![(dynmodel, two)],
        }),
        Request::User(UserRequest::Write {
            also_bbr: false,
            also_flash: false,
            items: vec![
                (
                    keys::RATE_MEAS.id,
                    cfg::RawValue::new(cfg::ValueSize::Two, 200).unwrap(),
                ),
                (dynmodel, two),
            ],
        }),
        Request::User(UserRequest::Delete {
            bbr: true,
            flash: false,
            keys: vec![dynmodel],
        }),
        Request::User(UserRequest::Delete {
            bbr: false,
            flash: true,
            keys: vec![dynmodel],
        }),
        Request::User(UserRequest::Delete {
            bbr: true,
            flash: false,
            keys: vec![keys::RATE_MEAS.id, dynmodel],
        }),
        Request::User(UserRequest::Delete {
            bbr: true,
            flash: false,
            keys: SCREEN_KEY_IDS.map(KeyId::new).to_vec(),
        }),
        Request::User(UserRequest::Delete {
            bbr: false,
            flash: true,
            keys: SCREEN_KEY_IDS.map(KeyId::new).to_vec(),
        }),
        Request::User(UserRequest::Delete {
            bbr: true,
            flash: false,
            keys: keys::ALL.iter().map(|info| info.id).collect(),
        }),
        Request::User(UserRequest::Delete {
            bbr: false,
            flash: true,
            keys: keys::ALL.iter().map(|info| info.id).collect(),
        }),
        Request::User(UserRequest::Reset(ResetKind::Hot)),
        Request::User(UserRequest::Reset(ResetKind::Warm)),
        Request::User(UserRequest::Reset(ResetKind::Cold)),
        Request::User(UserRequest::Reset(ResetKind::Restart)),
    ]
}

/// The 8-bit Fletcher checksum of 3.4 over class, id, length and payload.
fn fletcher(body: &[u8]) -> [u8; 2] {
    let (mut a, mut b) = (0u8, 0u8);
    for byte in body {
        a = a.wrapping_add(*byte);
        b = b.wrapping_add(a);
    }
    [a, b]
}

#[test]
fn s1_every_request_gives_its_hand_written_bytes_and_checksum() {
    let cases = s1_cases();
    assert_eq!(cases.len(), 23);
    for request in &cases {
        let expected = hand_written_bytes(request);
        let frame = request_frame(request).unwrap();
        assert_eq!(frame.to_bytes(), expected, "{request:?}");
        // The checksum of the hand-written bytes, by this test's own loop.
        let length = expected.len();
        assert_eq!(
            fletcher(&expected[2..length - 2]),
            expected[length - 2..],
            "{request:?}"
        );
        // The sync bytes and the length field.
        assert_eq!(expected[..2], [0xb5, 0x62]);
        let payload_len = usize::from(expected[4]) | usize::from(expected[5]) << 8;
        assert_eq!(length, 6 + payload_len + 2);
    }
}

// S1, part 2: which kinds can write BBR or Flash, delete or reset. By the bytes of
// the hand-written cases: only a frame of a user request has a VALSET layers byte
// other than RAM only, a VALDEL, or a CFG-RST (class 0x06, id 0x04).
#[test]
fn s1_only_user_requests_make_frames_that_reach_bbr_or_flash_or_reset() {
    for request in s1_cases() {
        let bytes = hand_written_bytes(&request);
        let (class, id) = (bytes[2], bytes[3]);
        let writes_more_than_ram = (class, id) == VALSET && bytes[7] != 0x01;
        let deletes = (class, id) == (0x06, 0x8c);
        let resets = (class, id) == (0x06, 0x04);
        if writes_more_than_ram || deletes || resets {
            assert!(matches!(request, Request::User(_)), "{request:?}");
        }
        if !matches!(request, Request::User(_)) {
            // A request that is not of a user action is a poll, a VALGET, or a
            // VALSET of RAM only whose items are all CFG-MSGOUT-*_USB.
            if (class, id) == VALSET {
                assert_eq!(bytes[7], 0x01, "RAM layer only");
                for item in bytes[10..bytes.len() - 2].chunks(5) {
                    assert_eq!(item[2..4], [0x91, 0x20], "a MSGOUT key");
                    assert_eq!(item[4], 1);
                }
            } else {
                assert!([(0x0a, 0x04), VALGET].contains(&(class, id)));
            }
        }
    }
}

// UBX-CFG-VALSET (3.10.26) of CFG-MSGOUT-UBX_NAV_SVIN_USB (0x2091008b, 6.9.11),
// version 0, layers RAM only (0x01). The checksums (3.4) were worked out with a
// separate script.
#[test]
fn the_survey_progress_is_turned_on_and_off_in_ram_only() {
    for (request, value, checksum) in [
        (Request::MessagesOn(MessageSet::Survey), 1, [0xd7, 0xdc]),
        (Request::MessagesOff(MessageSet::Survey), 0, [0xd6, 0xdb]),
    ] {
        let mut expected = vec![0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x01, 0x00, 0x00];
        expected.extend([0x8b, 0x00, 0x91, 0x20, value]);
        expected.extend(checksum);
        assert_eq!(request_frame(&request).unwrap().to_bytes(), expected);
    }
}

#[test]
fn a_request_that_cannot_make_a_frame_gives_the_library_error() {
    let ones: Vec<_> = (0..=MAX_ITEMS as u32)
        .map(|n| {
            (
                KeyId::new(0x2091_0000 + n),
                cfg::RawValue::new(cfg::ValueSize::One, 1).unwrap(),
            )
        })
        .collect();
    let request = Request::User(UserRequest::Write {
        also_bbr: false,
        also_flash: false,
        items: ones,
    });
    assert!(request_frame(&request).is_err());
}

// The MON-RF frame that comes after the startup requests writes nothing: the
// written bytes stay the VALSET and the MON-VER poll, and the event is MonRf.
// Source of the MON-RF frame: 3.14.9.1 (version 0, no block).
#[test]
fn a_mon_rf_frame_is_decoded_and_writes_nothing() {
    let rf = Frame::new(0x0a, 0x38, vec![0, 0, 0, 0]).unwrap().to_bytes();
    let (mut session, events, _commands, written, now) = started_session(
        vec![
            Ok(Vec::new()),
            Ok(ack_bytes(true, VALSET.0, VALSET.1)),
            Ok(rf),
        ],
        vec![gui_request(), Request::VersionPoll],
    );
    for ms in [100, 200, 300] {
        step_at(&mut session, &now, ms);
    }
    let mut expected = GUI_VALSET_BYTES.to_vec();
    expected.extend_from_slice(&MON_VER_BYTES);
    assert_eq!(*written.lock().unwrap(), expected);
    let got_rf = drain(&events)
        .iter()
        .any(|e| matches!(e, Event::Message(Decoded::MonRf(_), _)));
    assert!(got_rf);
}

// The VALSET goes out first; the poll that was queued after it goes out only after
// the ACK-ACK, in the turn of the ACK; the report has the class and id of the
// VALSET and the tag of the request.
#[test]
fn the_valset_goes_out_first_and_the_poll_after_the_ack() {
    let (mut session, events, _commands, written, now) = started_session(
        vec![Ok(Vec::new()), Ok(ack_bytes(true, VALSET.0, VALSET.1))],
        vec![gui_request(), Request::VersionPoll],
    );
    assert_eq!(*written.lock().unwrap(), GUI_VALSET_BYTES);
    step_at(&mut session, &now, 500);
    assert_eq!(
        *written.lock().unwrap(),
        GUI_VALSET_BYTES,
        "the poll waits for the ACK"
    );
    step_at(&mut session, &now, 900);
    let mut both = GUI_VALSET_BYTES.to_vec();
    both.extend_from_slice(&MON_VER_BYTES);
    assert_eq!(*written.lock().unwrap(), both);
    let events = drain(&events);
    assert_eq!(events[0], Event::Opened);
    let reports = reports_of(events);
    assert!(reports.contains(&RequestReport {
        tag: Tag(0),
        class_id: Some(VALSET),
        outcome: RequestOutcome::Ack(AckOutcome::Acked),
        uncertain: false,
    }));
    // The version poll does not wait: it is reported as sent, after the write.
    assert!(reports.contains(&RequestReport {
        tag: Tag(1),
        class_id: Some((0x0a, 0x04)),
        outcome: RequestOutcome::Sent,
        uncertain: false,
    }));
    assert_eq!(reports.len(), 2);
}

fn ack_report(tag: u64, outcome: AckOutcome, uncertain: bool) -> RequestReport {
    RequestReport {
        tag: Tag(tag),
        class_id: Some(VALSET),
        outcome: RequestOutcome::Ack(outcome),
        uncertain,
    }
}

#[test]
fn a_nak_gives_a_rejected_report_and_the_queue_goes_on() {
    let (mut session, events, _commands, written, now) = started_session(
        vec![Ok(ack_bytes(false, VALSET.0, VALSET.1))],
        vec![gui_request(), Request::VersionPoll],
    );
    step_at(&mut session, &now, 100);
    assert!(reports_of(drain(&events)).contains(&ack_report(0, AckOutcome::Rejected, false)));
    let mut both = GUI_VALSET_BYTES.to_vec();
    both.extend_from_slice(&MON_VER_BYTES);
    assert_eq!(*written.lock().unwrap(), both);
}

// With no answer, `NoAnswer` comes at the timeout (2 s), not before, and the next
// frame goes out in the same turn.
#[test]
fn no_answer_comes_at_the_timeout_and_the_next_frame_goes_out_in_that_turn() {
    let (mut session, events, _commands, written, now) =
        started_session(vec![], vec![gui_request(), Request::VersionPoll]);
    now.set(DEFAULT_ACK_TIMEOUT - Duration::from_millis(1));
    session.step_with(&|| now.get());
    assert_eq!(*written.lock().unwrap(), GUI_VALSET_BYTES);
    assert!(reports_of(drain(&events)).is_empty());
    now.set(DEFAULT_ACK_TIMEOUT);
    session.step_with(&|| now.get());
    let mut both = GUI_VALSET_BYTES.to_vec();
    both.extend_from_slice(&MON_VER_BYTES);
    assert_eq!(*written.lock().unwrap(), both);
    assert!(reports_of(drain(&events)).contains(&ack_report(0, AckOutcome::NoAnswer, false)));
}

// An ACK that is read in the turn of the deadline still counts: step (a) runs
// before step (b).
#[test]
fn an_ack_in_the_turn_of_the_deadline_is_an_answer() {
    let (mut session, events, _commands, _written, now) = started_session(
        vec![Ok(ack_bytes(true, VALSET.0, VALSET.1))],
        vec![gui_request()],
    );
    now.set(DEFAULT_ACK_TIMEOUT);
    session.step_with(&|| now.get());
    let outcomes: Vec<_> = reports_of(drain(&events))
        .into_iter()
        .map(|report| report.outcome)
        .collect();
    assert_eq!(outcomes, [RequestOutcome::Ack(AckOutcome::Acked)]);
}

// The version poll goes out in order with other requests and does not hold the
// queue; CFG-RST does not wait either (3.10.19). Each is reported `Sent`.
#[test]
fn requests_that_do_not_wait_are_sent_in_order_and_reported_sent() {
    for kind in [
        ResetKind::Hot,
        ResetKind::Warm,
        ResetKind::Cold,
        ResetKind::Restart,
    ] {
        let (mut session, events, commands, written, now) =
            started_session(vec![], vec![Request::VersionPoll]);
        commands
            .send(Command::Queue(
                Tag(1),
                Request::User(UserRequest::Reset(kind)),
            ))
            .unwrap();
        commands
            .send(Command::Queue(Tag(2), Request::VersionPoll))
            .unwrap();
        step_at(&mut session, &now, 0);
        let reset = hand_written_bytes(&Request::User(UserRequest::Reset(kind)));
        let mut expected = MON_VER_BYTES.to_vec();
        expected.extend_from_slice(&reset);
        expected.extend_from_slice(&MON_VER_BYTES);
        assert_eq!(*written.lock().unwrap(), expected, "{kind:?}");
        let reports = reports_of(drain(&events));
        assert_eq!(reports.len(), 3, "{kind:?}");
        for (n, report) in reports.iter().enumerate() {
            assert_eq!(report.tag, Tag(n as u64));
            assert_eq!(report.outcome, RequestOutcome::Sent);
        }
    }
}

/// The bytes of the reads in the tests: the poll of `read_request`.
fn read_bytes() -> Vec<u8> {
    request_frame(&read_request()).unwrap().to_bytes()
}

fn read_report(tag: u64, answer: bool, outcome: AckOutcome, uncertain: bool) -> RequestReport {
    let answer = answer.then(|| {
        Frame::new(0x06, 0x8b, VALGET_ANSWER_BYTES[6..21].to_vec())
            .unwrap()
            .decode::<cfg::ValGet>()
            .unwrap()
            .unwrap()
    });
    RequestReport {
        tag: Tag(tag),
        class_id: Some(VALGET),
        outcome: RequestOutcome::Read(ValGetResult { answer, outcome }),
        uncertain,
    }
}

// The answer then the ACK-ACK, and the ACK-ACK then the answer, each give one Read
// report with the answer.
#[test]
fn a_read_gets_one_report_with_the_answer_in_either_order() {
    for answer_first in [true, false] {
        let mut reads = vec![Ok(VALGET_ANSWER_BYTES.to_vec()), Ok(ack_valget())];
        if !answer_first {
            reads.reverse();
        }
        let (mut session, events, _commands, _written, now) =
            started_session(reads, vec![read_request()]);
        step_at(&mut session, &now, 100);
        let after_first = reports_of(drain(&events));
        assert!(after_first.is_empty(), "answer_first {answer_first}");
        step_at(&mut session, &now, 200);
        assert_eq!(
            reports_of(drain(&events)),
            [read_report(0, true, AckOutcome::Acked, false)],
            "answer_first {answer_first}"
        );
    }
}

// No frame is written while a poll is open, also after its ACK-ACK.
#[test]
fn no_frame_goes_out_while_a_poll_is_open_also_after_its_ack() {
    let (mut session, events, _commands, written, now) = started_session(
        vec![
            Ok(ack_valget()),
            Ok(Vec::new()),
            Ok(VALGET_ANSWER_BYTES.to_vec()),
        ],
        vec![read_request(), Request::VersionPoll],
    );
    assert_eq!(*written.lock().unwrap(), read_bytes());
    step_at(&mut session, &now, 100);
    step_at(&mut session, &now, 1_900);
    assert_eq!(*written.lock().unwrap(), read_bytes(), "the poll is open");
    assert!(reports_of(drain(&events)).is_empty());
    step_at(&mut session, &now, 1_950);
    let mut expected = read_bytes();
    expected.extend_from_slice(&MON_VER_BYTES);
    assert_eq!(
        *written.lock().unwrap(),
        expected,
        "the answer closes the poll"
    );
}

// ACK-ACK and no answer give Read { answer: None, Acked } at 2 s
// (DEFAULT_ACK_TIMEOUT, counted from the write), and not 1 ms before.
#[test]
fn an_acked_poll_without_an_answer_ends_at_the_timeout() {
    let (mut session, events, _commands, _written, now) =
        started_session(vec![Ok(ack_valget())], vec![read_request()]);
    step_at(&mut session, &now, 100);
    now.set(DEFAULT_ACK_TIMEOUT - Duration::from_millis(1));
    session.step_with(&|| now.get());
    assert!(reports_of(drain(&events)).is_empty());
    now.set(DEFAULT_ACK_TIMEOUT);
    session.step_with(&|| now.get());
    assert_eq!(
        reports_of(drain(&events)),
        [read_report(0, false, AckOutcome::Acked, false)]
    );
}

// A VALGET with no ACK at all ends with NoAnswer at the timeout; an ACK-NAK ends it
// as Rejected, with no answer.
#[test]
fn a_poll_without_ack_and_a_rejected_poll_end() {
    let (mut session, events, _commands, _written, now) =
        started_session(vec![], vec![read_request()]);
    now.set(DEFAULT_ACK_TIMEOUT);
    session.step_with(&|| now.get());
    assert_eq!(
        reports_of(drain(&events)),
        [read_report(0, false, AckOutcome::NoAnswer, false)]
    );
    let (mut session, events, _commands, _written, now) = started_session(
        vec![Ok(ack_bytes(false, VALGET.0, VALGET.1))],
        vec![read_request()],
    );
    step_at(&mut session, &now, 100);
    assert_eq!(
        reports_of(drain(&events)),
        [read_report(0, false, AckOutcome::Rejected, false)]
    );
}

// After the ACK-ACK of a VALSET with a CFG-SIGNAL key the next frame waits 500 ms
// (SIGNAL_SETTLE, 6.9.23).
#[test]
fn the_next_frame_waits_half_a_second_after_a_signal_write() {
    let gps = keys::SIGNAL_GPS_ENA;
    let write = Request::User(UserRequest::Write {
        also_bbr: false,
        also_flash: false,
        items: vec![(gps.id, gps.raw_from_bool(false).unwrap())],
    });
    let (mut session, _events, _commands, written, now) = started_session(
        vec![Ok(ack_bytes(true, VALSET.0, VALSET.1))],
        vec![write.clone(), Request::VersionPoll],
    );
    let valset_len = request_frame(&write).unwrap().to_bytes().len();
    step_at(&mut session, &now, 100);
    step_at(&mut session, &now, 599);
    assert_eq!(written.lock().unwrap().len(), valset_len, "499 ms: held");
    step_at(&mut session, &now, 600);
    assert_eq!(
        written.lock().unwrap().len(),
        valset_len + MON_VER_BYTES.len(),
        "500 ms: the next frame goes out"
    );
}

// After a VALGET whose poll ended without its answer, the next Read report is not
// certain, whichever way the first poll ended; a VALSET stays certain (another
// kind).
#[test]
fn a_read_after_a_poll_without_its_answer_is_not_certain() {
    // The first poll gets no ACK at all.
    let (mut session, events, _commands, _written, now) =
        started_session(vec![], vec![read_request(), read_request(), gui_request()]);
    now.set(DEFAULT_ACK_TIMEOUT);
    session.step_with(&|| now.get());
    // The second poll goes out in that turn; its ACK and answer come later.
    let mut link_reads = VecDeque::new();
    link_reads.push_back(Ok(ack_valget()));
    link_reads.push_back(Ok(VALGET_ANSWER_BYTES.to_vec()));
    link_reads.push_back(Ok(ack_bytes(true, VALSET.0, VALSET.1)));
    session.link.reads = link_reads;
    now.set(DEFAULT_ACK_TIMEOUT + Duration::from_millis(100));
    session.step_with(&|| now.get());
    now.set(DEFAULT_ACK_TIMEOUT + Duration::from_millis(200));
    session.step_with(&|| now.get());
    now.set(DEFAULT_ACK_TIMEOUT + Duration::from_millis(300));
    session.step_with(&|| now.get());
    assert_eq!(
        reports_of(drain(&events)),
        [
            read_report(0, false, AckOutcome::NoAnswer, false),
            read_report(1, true, AckOutcome::Acked, true),
            ack_report(2, AckOutcome::Acked, false),
        ]
    );
    // The first poll ended with an ACK and no answer at the deadline.
    let (mut session, events, _commands, _written, now) =
        started_session(vec![Ok(ack_valget())], vec![read_request(), read_request()]);
    step_at(&mut session, &now, 100);
    now.set(DEFAULT_ACK_TIMEOUT);
    session.step_with(&|| now.get());
    session.link.reads = VecDeque::from([Ok(VALGET_ANSWER_BYTES.to_vec()), Ok(ack_valget())]);
    now.set(DEFAULT_ACK_TIMEOUT + Duration::from_millis(100));
    session.step_with(&|| now.get());
    now.set(DEFAULT_ACK_TIMEOUT + Duration::from_millis(200));
    session.step_with(&|| now.get());
    assert_eq!(
        reports_of(drain(&events)),
        [
            read_report(0, false, AckOutcome::Acked, false),
            read_report(1, true, AckOutcome::Acked, true),
        ]
    );
}

// A rejected poll is an answer: it does not make a later read uncertain.
#[test]
fn a_read_after_a_rejected_poll_is_certain() {
    let (mut session, events, _commands, _written, now) = started_session(
        vec![
            Ok(ack_bytes(false, VALGET.0, VALGET.1)),
            Ok(VALGET_ANSWER_BYTES.to_vec()),
            Ok(ack_valget()),
        ],
        vec![read_request(), read_request()],
    );
    for ms in [100, 200, 300] {
        step_at(&mut session, &now, ms);
    }
    assert_eq!(
        reports_of(drain(&events)),
        [
            read_report(0, false, AckOutcome::Rejected, false),
            read_report(1, true, AckOutcome::Acked, false),
        ]
    );
}

// A request that could not make a frame writes nothing, so it never enters the
// uncertainty rule: the answer to the next VALSET is certain.
#[test]
fn a_not_sent_request_does_not_make_a_later_answer_uncertain() {
    let (mut session, events, commands, _written, now) = started_session(
        vec![Ok(Vec::new()), Ok(ack_bytes(true, VALSET.0, VALSET.1))],
        vec![],
    );
    let items: Vec<_> = (0..=MAX_ITEMS as u32)
        .map(|n| {
            (
                KeyId::new(0x2091_0000 + n),
                cfg::RawValue::new(cfg::ValueSize::One, 1).unwrap(),
            )
        })
        .collect();
    let too_long = Request::User(UserRequest::Write {
        also_bbr: false,
        also_flash: false,
        items,
    });
    commands.send(Command::Queue(Tag(7), too_long)).unwrap();
    commands
        .send(Command::Queue(Tag(8), gui_request()))
        .unwrap();
    step_at(&mut session, &now, 100);
    step_at(&mut session, &now, 200);
    let reports = reports_of(drain(&events));
    assert_eq!(reports.len(), 2);
    assert!(matches!(reports[0].outcome, RequestOutcome::NotSent(_)));
    assert_eq!(reports[0].class_id, None);
    assert_eq!(reports[1], ack_report(8, AckOutcome::Acked, false));
}

// The connect request that cannot be made is reported after `Opened`: the user sees
// "Connected" first and then the reason.
#[test]
fn opened_comes_before_the_report_of_a_startup_request_that_cannot_be_made() {
    let items: Vec<_> = (0..=MAX_ITEMS as u32)
        .map(|n| {
            (
                KeyId::new(0x2091_0000 + n),
                cfg::RawValue::new(cfg::ValueSize::One, 1).unwrap(),
            )
        })
        .collect();
    let too_long = Request::User(UserRequest::Write {
        also_bbr: false,
        also_flash: false,
        items,
    });
    let (_session, events, _commands, written, _now) = started_session(vec![], vec![too_long]);
    let events = drain(&events);
    assert_eq!(events[0], Event::Opened);
    assert!(matches!(
        &events[1],
        Event::Report(RequestReport {
            outcome: RequestOutcome::NotSent(_),
            ..
        })
    ));
    assert_eq!(events.len(), 2);
    assert!(written.lock().unwrap().is_empty());
}

// A request that cannot make a frame gets one NotSent report and nothing is
// written; every other request gets exactly one report with its own tag.
#[test]
fn a_write_with_65_items_gets_not_sent_and_nothing_is_written() {
    let (mut session, events, commands, written, now) = started_session(vec![], vec![]);
    let items: Vec<_> = (0..=MAX_ITEMS as u32)
        .map(|n| {
            (
                KeyId::new(0x2091_0000 + n),
                cfg::RawValue::new(cfg::ValueSize::One, 1).unwrap(),
            )
        })
        .collect();
    assert_eq!(items.len(), 65);
    let request = Request::User(UserRequest::Write {
        also_bbr: false,
        also_flash: false,
        items,
    });
    commands.send(Command::Queue(Tag(7), request)).unwrap();
    step_at(&mut session, &now, 0);
    let reports = reports_of(drain(&events));
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].tag, Tag(7));
    assert!(matches!(&reports[0].outcome, RequestOutcome::NotSent(text) if !text.is_empty()));
    assert!(written.lock().unwrap().is_empty());
    assert_eq!(session.core.queued(), 0);
}

// S3: with the startup requests of the program (GUI messages on) the session
// writes exactly the VALGET bytes `READ_RAM_MSGOUT_BYTES`, then (after the
// ACK-ACK and the answer) the 42 bytes of the GUI VALSET, then (after its
// ACK-ACK) the 8 bytes of the MON-VER poll, and nothing else.
#[test]
fn s3_the_connect_writes_exactly_the_read_the_gui_valset_and_the_version_poll() {
    let options = crate::app::DeviceOptions {
        gui_messages: true,
        raw_measurements: true,
    };
    let (issuer, startup) = crate::app::tag_requests(crate::app::startup_requests(options));
    assert_eq!(issuer.clone().issue(), Tag(3));
    let (link, written) = FakeLink::new(vec![
        Ok(ack_valget()),
        Ok(VALGET_ANSWER_BYTES.to_vec()),
        Ok(ack_bytes(true, VALSET.0, VALSET.1)),
        Ok(Vec::new()),
        Ok(Vec::new()),
    ]);
    let (mut session, _events, _commands) = make_session_with(link, 64, startup);
    let now = Cell::new(Duration::ZERO);
    session.start_with(&|| now.get());
    assert_eq!(
        *written.lock().unwrap(),
        READ_RAM_MSGOUT_BYTES,
        "the read first"
    );
    let mut expected = READ_RAM_MSGOUT_BYTES.to_vec();
    step_at(&mut session, &now, 100);
    assert_eq!(
        *written.lock().unwrap(),
        expected,
        "ACK only: the poll is open"
    );
    step_at(&mut session, &now, 200);
    expected.extend_from_slice(&GUI_VALSET_BYTES);
    assert_eq!(
        *written.lock().unwrap(),
        expected,
        "answer: the VALSET follows"
    );
    step_at(&mut session, &now, 300);
    expected.extend_from_slice(&MON_VER_BYTES);
    assert_eq!(*written.lock().unwrap(), expected, "ACK: the version poll");
    for ms in [400, 500, 3_000] {
        step_at(&mut session, &now, ms);
    }
    assert_eq!(*written.lock().unwrap(), expected, "nothing else");
    assert_eq!(expected.len(), 44 + 42 + 8);
}

// The queue and the waiter belong to the session: a finished session sends no
// queued frame, and a new session starts with an empty queue.
#[test]
fn finish_does_not_send_the_queue() {
    let (mut session, _events, _commands, written, _now) =
        started_session(vec![], vec![gui_request()]);
    let before = written.lock().unwrap().len();
    session
        .core
        .queue_request(Tag(9), &Request::VersionPoll)
        .unwrap();
    session.finish("gone".to_owned());
    assert_eq!(written.lock().unwrap().len(), before);
    assert_eq!(SessionCore::new().queued(), 0);
}

/// Runs two CFG requests after each other: `first` gets no answer (timeout), then
/// `second` goes out and gets an UBX-ACK-ACK (`ack`) or UBX-ACK-NAK of its own
/// class and id. Returns the reports of both.
fn two_writes(first: Request, second: Request, ack: bool) -> Vec<RequestReport> {
    let second_frame = request_frame(&second).unwrap();
    let answer = ack_bytes(ack, second_frame.class(), second_frame.id());
    let (mut session, events, commands, _written, now) = started_session(
        vec![Ok(Vec::new()), Ok(Vec::new()), Ok(answer)],
        vec![first],
    );
    // The timeout ends the wait of `first`.
    now.set(DEFAULT_ACK_TIMEOUT);
    session.step_with(&|| now.get());
    // `second` goes out in the next turn, then its answer comes.
    commands.send(Command::Queue(Tag(1), second)).unwrap();
    now.set(DEFAULT_ACK_TIMEOUT + Duration::from_millis(100));
    session.step_with(&|| now.get());
    now.set(DEFAULT_ACK_TIMEOUT + Duration::from_millis(200));
    session.step_with(&|| now.get());
    reports_of(drain(&events))
}

// After `NoAnswer` of a VALSET, an ACK-ACK of the next VALSET may be the late answer
// of the first (an ACK names only class and id, 3.9): the report is uncertain.
#[test]
fn an_ack_after_a_missed_answer_of_the_same_kind_is_uncertain() {
    let reports = two_writes(gui_request(), raw_request(), true);
    assert_eq!(
        reports,
        [
            ack_report(0, AckOutcome::NoAnswer, false),
            ack_report(1, AckOutcome::Acked, true),
        ]
    );
}

#[test]
fn a_nak_after_a_missed_answer_of_the_same_kind_is_uncertain() {
    let reports = two_writes(gui_request(), raw_request(), false);
    assert_eq!(
        reports,
        [
            ack_report(0, AckOutcome::NoAnswer, false),
            ack_report(1, AckOutcome::Rejected, true),
        ]
    );
}

// A missed answer of CFG-VALGET (0x06 0x8b, 3.10.25) does not make a VALSET
// (0x06 0x8a) uncertain: the class and id differ.
#[test]
fn a_missed_answer_of_another_kind_does_not_make_a_write_uncertain() {
    let reports = two_writes(read_request(), gui_request(), true);
    assert_eq!(
        reports,
        [
            read_report(0, false, AckOutcome::NoAnswer, false),
            ack_report(1, AckOutcome::Acked, false),
        ]
    );
}

// Without an earlier `NoAnswer` the answer is certain.
#[test]
fn a_plain_answer_is_certain() {
    let (mut session, events, _commands, _written, now) = started_session(
        vec![Ok(ack_bytes(true, VALSET.0, VALSET.1))],
        vec![gui_request()],
    );
    step_at(&mut session, &now, 50);
    assert!(reports_of(drain(&events)).contains(&ack_report(0, AckOutcome::Acked, false)));
}

// A failed write of a queued frame inside `step` (not in `start`) ends the session
// with the write error, and the queue keeps its order (the poll before the VALSET).
#[test]
fn a_failed_write_of_a_queued_frame_in_step_ends_the_session() {
    let (mut session, _events, commands, _written, now) = started_session(vec![], vec![]);
    session.link.fail_writes = true;
    commands
        .send(Command::Queue(Tag(0), Request::VersionPoll))
        .unwrap();
    match session.step_with(&|| now.get()) {
        Flow::Stop(text) => assert!(
            text.starts_with("Disconnected: the write failed: "),
            "{text}"
        ),
        Flow::Continue => panic!("the failed write must end the session"),
    }
}

#[test]
fn queued_commands_go_out_in_the_order_of_the_queue() {
    let (mut session, _events, commands, written, now) =
        started_session(vec![], vec![Request::VersionPoll]);
    commands
        .send(Command::Queue(Tag(1), gui_request()))
        .unwrap();
    commands
        .send(Command::Queue(Tag(2), Request::VersionPoll))
        .unwrap();
    step_at(&mut session, &now, 0);
    let mut expected = MON_VER_BYTES.to_vec();
    expected.extend_from_slice(&GUI_VALSET_BYTES);
    assert_eq!(
        *written.lock().unwrap(),
        expected,
        "the poll waits for the ACK"
    );
    assert_eq!(session.core.queued(), 1);
}

// A path that is not a device: the thread reports one `Disconnected` event that
// says the port cannot be opened, and dropping the handle returns.
#[test]
fn spawn_with_a_missing_port_reports_and_can_be_dropped() {
    let path = std::env::temp_dir()
        .join("rtklib2_gui_no_such_port_folder")
        .join("port");
    let handle = SessionHandle::spawn(
        path.to_string_lossy().into_owned(),
        38_400,
        Vec::new(),
        Box::new(|| {}),
    )
    .unwrap();
    let wait = Duration::from_secs(10);
    match handle.events.recv_timeout(wait) {
        Ok(Event::Disconnected(text)) => {
            assert!(text.starts_with("Cannot open "), "{text}");
        }
        other => panic!("unexpected {other:?}"),
    }
    // No other event follows: the thread has dropped its end of the channel.
    assert!(matches!(
        handle.events.recv_timeout(wait),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    let (done_sender, done) = mpsc::channel();
    std::thread::spawn(move || {
        drop(handle);
        let _ = done_sender.send(());
    });
    assert!(done.recv_timeout(wait).is_ok(), "dropping the handle hangs");
}

// ---- the live SPP session --------------------------------------------------------

/// Size of the RAWX header: rcvTow (8), week (2), leapS (1), numMeas (1), recStat (1),
/// version (1), reserved (2) (UBX-22008968 R01, 3.17.6).
const RAWX_HEADER_LEN: usize = 16;
/// Byte offset of `week` in the RAWX payload (3.17.6).
const RAWX_WEEK_AT: usize = 8;
/// Size of the SFRBX header before the words (3.17.9.1).
const SFRBX_HEADER_LEN: usize = 8;
/// Byte offset of `numWords` in the SFRBX payload (3.17.9.1).
const SFRBX_NUM_WORDS_AT: usize = 4;
/// GPS words of one subframe (10 words).
const SUBFRAME_WORDS: usize = 10;
/// A GPS week and a time of week of the made-up RAWX messages.
const SPP_TEST_WEEK: u16 = 1 << 10;
const SPP_TEST_TOW: f64 = 1e3;

/// A made-up RAWX message with no measurement.
fn rawx_frame(week: u16, tow: f64) -> Frame {
    let mut payload = vec![0u8; RAWX_HEADER_LEN];
    payload[..RAWX_WEEK_AT].copy_from_slice(&tow.to_le_bytes());
    payload[RAWX_WEEK_AT..RAWX_WEEK_AT + 2].copy_from_slice(&week.to_le_bytes());
    Frame::new(Rawx::CLASS, Rawx::ID, payload).unwrap()
}

/// A made-up SFRBX message of GPS (`gnssId` 0, `svId` 1) with this many words.
fn sfrbx_frame(words: usize) -> Frame {
    let mut payload = vec![0u8; SFRBX_HEADER_LEN + 4 * words];
    payload[1] = 1;
    payload[SFRBX_NUM_WORDS_AT] = u8::try_from(words).unwrap();
    Frame::new(Sfrbx::CLASS, Sfrbx::ID, payload).unwrap()
}

/// The made-up stream of the SPP tests: three bytes that are no frame, an SFRBX message
/// before the first epoch, a RAWX message with week 0 (no epoch), two epochs with no
/// measurement, a RAWX message with a broken payload, an SFRBX message and a frame of
/// another kind.
fn spp_stream() -> Vec<u8> {
    let broken = Frame::new(Rawx::CLASS, Rawx::ID, vec![0u8; 4]).unwrap();
    let other = Frame::new(0x01, 0x00, vec![0u8; 4]).unwrap();
    let frames = [
        sfrbx_frame(SUBFRAME_WORDS),
        rawx_frame(0, SPP_TEST_TOW),
        rawx_frame(SPP_TEST_WEEK, SPP_TEST_TOW),
        broken,
        sfrbx_frame(SUBFRAME_WORDS - 1),
        other,
        rawx_frame(SPP_TEST_WEEK, SPP_TEST_TOW + 1.0),
    ];
    let mut bytes = vec![1u8, 2, 3];
    for frame in frames {
        bytes.extend_from_slice(&frame.to_bytes());
    }
    bytes
}

/// The only frame that the SPP switch can cause is the RAM-only VALSET of the two
/// message outputs. The expected bytes are the hand-written frame `RAW_VALSET_BYTES`
/// (the layers byte 0x01 is RAM only; the keys 0x209102a7 and 0x20910234 are
/// CFG-MSGOUT-UBX_RXM_RAWX_USB and CFG-MSGOUT-UBX_RXM_SFRBX_USB, 6.9.11).
#[test]
fn the_spp_switch_writes_only_the_raw_message_outputs_in_ram() {
    let request = crate::live_spp::spp_outputs_request();
    let bytes = request_frame(&request).unwrap().to_bytes();
    assert_eq!(bytes, RAW_VALSET_BYTES);
    assert_eq!(bytes.len(), 22);
    // 6 bytes of header, then the payload: version, layers, 2 reserved, the items.
    assert_eq!(bytes[6], 0, "version 0");
    assert_eq!(bytes[7], 0x01, "the RAM layer only: no BBR, no Flash");
    let items: Vec<(u32, u8)> = bytes[10..20]
        .chunks(5)
        .map(|item| {
            (
                u32::from_le_bytes([item[0], item[1], item[2], item[3]]),
                item[4],
            )
        })
        .collect();
    assert_eq!(items, [(0x2091_02a7, 1), (0x2091_0234, 1)]);
    for (id, _) in items {
        let info = keys::info(KeyId::new(id)).expect("a listed key");
        assert!(info.name.starts_with("CFG-MSGOUT-"), "{}", info.name);
    }
}

/// The kinds of the events of a read, in order: "message", "spp", "stats", "other".
fn kinds_of(events: &[Event]) -> Vec<&'static str> {
    events
        .iter()
        .map(|event| match event {
            Event::Message(..) => "message",
            Event::Spp(_) => "spp",
            Event::Stats(_) => "stats",
            _ => "other",
        })
        .collect()
}

/// With SPP on and a made-up stream, the session writes nothing, sends one update of
/// the run after the messages and before the stats, and after `StopSpp` no more.
#[test]
fn spp_on_writes_nothing_to_the_port() {
    let stream = spp_stream();
    let extra = rawx_frame(SPP_TEST_WEEK, SPP_TEST_TOW + 2.0).to_bytes();
    let last = rawx_frame(SPP_TEST_WEEK, SPP_TEST_TOW + 3.0).to_bytes();
    let (link, written) = FakeLink::new(vec![Ok(stream), Ok(extra), Ok(last)]);
    let (mut session, events, commands) = make_session(link, 64);
    let run = SppRun::test(5);
    commands.send(Command::StartSpp(run)).unwrap();
    assert_eq!(session.step(), Flow::Continue);
    let first = drain(&events);
    let kinds = kinds_of(&first);
    let spp_at = kinds.iter().position(|k| *k == "spp").expect("an update");
    assert_eq!(
        kinds.iter().filter(|k| **k == "spp").count(),
        1,
        "one per read"
    );
    assert!(kinds[..spp_at].iter().all(|k| *k == "message"));
    assert_eq!(&kinds[spp_at + 1..], ["stats"], "the stats come after it");
    let Event::Spp(update) = &first[spp_at] else {
        panic!("not an update");
    };
    assert_eq!(update.run, run);
    let epochs = update
        .events
        .iter()
        .filter(|e| matches!(e, SessionEvent::Epoch { .. }))
        .count();
    assert_eq!(epochs, 2);
    assert!(written.lock().unwrap().is_empty(), "SPP wrote to the port");
    commands
        .send(Command::ChangeSpp(SppRun::test_with(6, true)))
        .unwrap();
    assert_eq!(session.step(), Flow::Continue);
    let changed = drain(&events);
    let update = changed.iter().find_map(|event| match event {
        Event::Spp(update) => Some(update),
        _ => None,
    });
    assert!(update.expect("an update").run.is_weighted());
    assert!(written.lock().unwrap().is_empty(), "SPP wrote to the port");
    commands.send(Command::StopSpp).unwrap();
    assert_eq!(session.step(), Flow::Continue);
    let second = drain(&events);
    assert_eq!(
        kinds_of(&second),
        ["message", "stats"],
        "no update after StopSpp"
    );
    assert!(written.lock().unwrap().is_empty(), "SPP wrote to the port");
}

/// The events of all updates of a run, joined, are the events of
/// `UbxSppSession::push_bytes` on the whole stream, for every split of the stream into
/// two pieces; the counters of the last update are those of that session except
/// `reader`. With SPP off the received data is the same and there is no update.
#[test]
fn the_spp_feed_gives_the_events_of_the_library() {
    for weighted in [false, true] {
        feed_gives_the_events_of_the_library(weighted);
    }
}

fn feed_gives_the_events_of_the_library(weighted: bool) {
    let bytes = spp_stream();
    let mut oracle = UbxSppSession::new(spp_options(weighted));
    let mut expected = Vec::new();
    oracle.push_bytes(&bytes, &mut expected);
    let mut want_stats = oracle.stats();
    assert!(want_stats.bad_messages >= 1, "premise: a bad message");
    assert_eq!(want_stats.rawx_without_epoch, 1, "premise: week 0");
    assert_eq!(expected.len(), 2, "premise: the two epochs");
    // The feed cuts the frames itself: the counters of the reader are zero.
    want_stats.reader = ReaderStats::default();
    let run = SppRun::test_with(7, weighted);
    let arrived = Instant::now();
    for split in 0..=bytes.len() {
        let mut core = SessionCore::new();
        core.start_spp(run);
        let mut events = Vec::new();
        let mut last = None;
        for piece in [&bytes[..split], &bytes[split..]] {
            core.push_bytes(piece, Duration::ZERO);
            if let Some(update) = core.take_spp_update(arrived) {
                assert_eq!(update.run, run);
                events.extend(update.events);
                last = Some(update.stats);
            }
        }
        assert_eq!(events, expected, "split at {split}");
        assert_eq!(last, Some(want_stats), "split at {split}");
    }
    let mut off = SessionCore::new();
    let mut on = SessionCore::new();
    on.start_spp(run);
    assert_eq!(
        off.push_bytes(&bytes, Duration::ZERO),
        on.push_bytes(&bytes, Duration::ZERO)
    );
    assert!(off.take_spp_update(arrived).is_none());
    // Stopped again: no update.
    on.stop_spp();
    assert!(on.take_spp_update(arrived).is_none());
}

/// The epochs of the stream have no measurement, so they cannot show the weight.
/// The `Debug` text of a session holds its options: the session of the feed is a new
/// session of the options of the run, after a start and after a change.
#[test]
fn the_spp_feed_takes_the_options_of_the_run() {
    let debug = |session: &UbxSppSession| format!("{session:?}");
    let new = |weighted| debug(&UbxSppSession::new(spp_options(weighted)));
    assert_ne!(new(false), new(true), "premise");
    for weighted in [false, true] {
        let mut core = SessionCore::new();
        core.start_spp(SppRun::test_with(1, weighted));
        assert_eq!(
            debug(core.intake.spp.as_ref().unwrap().session()),
            new(weighted)
        );
        core.change_spp(SppRun::test_with(2, !weighted));
        assert_eq!(
            debug(core.intake.spp.as_ref().unwrap().session()),
            new(!weighted)
        );
    }
}

/// A change keeps the navigation data of the session and gives the new run; events of
/// the old run that were not taken go. The frames are those of the public UBX log of
/// `testdata/raw`, which holds ephemerides.
#[test]
fn a_change_keeps_the_store_and_starts_a_run() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/raw/ubx_20080526.ubx");
    let bytes = std::fs::read(path).expect("the public log");
    let arrived = Instant::now();
    let mut core = SessionCore::new();
    core.start_spp(SppRun::test(1));
    core.push_bytes(&bytes, Duration::ZERO);
    let before = core.take_spp_update(arrived).expect("an update");
    assert!(!before.store.systems.is_empty(), "premise: ephemerides");
    // Events of the old run that wait.
    core.push_bytes(&bytes, Duration::ZERO);
    // Without a change the same two pushes give events to the second update.
    let mut twin = SessionCore::new();
    twin.start_spp(SppRun::test(1));
    twin.push_bytes(&bytes, Duration::ZERO);
    twin.take_spp_update(arrived).expect("an update");
    twin.push_bytes(&bytes, Duration::ZERO);
    let waiting = twin.take_spp_update(arrived).expect("an update");
    assert!(!waiting.events.is_empty(), "premise: events that wait");
    let run = SppRun::test_with(2, true);
    core.change_spp(run);
    assert!(
        core.take_spp_update(arrived)
            .is_none_or(|update| update.run == run && update.events.is_empty())
    );
    // The frame goes to the feed itself: the log ends inside a frame, so the reader
    // would wait for its rest. The week is after the week of the log.
    let epoch = rawx_frame(2 * SPP_TEST_WEEK, SPP_TEST_TOW);
    core.intake.spp.as_mut().unwrap().push_frame(&epoch);
    let after = core.take_spp_update(arrived).expect("an update");
    assert_eq!(after.run, run);
    assert_eq!(after.store, before.store);
    assert!(!after.events.is_empty());
}

/// A change without a session starts one; a change of a stopped session replaces it.
#[test]
fn a_change_starts_a_session_when_none_runs() {
    let epoch = rawx_frame(SPP_TEST_WEEK, SPP_TEST_TOW).to_bytes();
    let arrived = Instant::now();
    let mut core = SessionCore::new();
    core.change_spp(SppRun::test(1));
    core.push_bytes(&epoch, Duration::ZERO);
    let update = core.take_spp_update(arrived).expect("an update");
    assert_eq!(update.run, SppRun::test(1));
    core.intake.spp.as_mut().unwrap().stop_for_test();
    core.change_spp(SppRun::test(2));
    assert!(
        !core.intake.spp.as_ref().unwrap().is_stopped(),
        "a new session"
    );
    core.push_bytes(&epoch, Duration::ZERO);
    let update = core.take_spp_update(arrived).expect("an update");
    assert_eq!(update.run, SppRun::test(2));
}

/// A full channel drops the update and counts it; the recording gets every byte. A
/// channel with room for 2 events holds the first two messages of the first read;
/// everything else is dropped, also each update.
#[test]
fn a_full_channel_drops_an_spp_update_and_the_recording_gets_every_byte() {
    let stream = spp_stream();
    let frames = {
        let mut core = SessionCore::new();
        core.push_bytes(&stream, Duration::ZERO).decoded.len()
    };
    let reads = 5;
    let mut all = Vec::new();
    let mut script = Vec::new();
    for _ in 0..reads {
        script.push(Ok(stream.clone()));
        all.extend_from_slice(&stream);
    }
    let (link, _) = FakeLink::new(script);
    let (mut session, events, commands) = make_session(link, 2);
    let sink = SharedSink::default();
    session.recorder = Some(Recorder::from_writer(
        Box::new(sink.clone()),
        PathBuf::from("test.ubx"),
    ));
    commands.send(Command::StartSpp(SppRun::test(1))).unwrap();
    for _ in 0..reads {
        assert_eq!(session.step(), Flow::Continue);
    }
    // Each read sends the messages, one update and one stats event.
    assert_eq!(session.sink.dropped(), (reads * (frames + 2) - 2) as u64);
    assert_eq!(*sink.0.lock().unwrap(), all);
    assert_eq!(
        session.recorder.as_ref().unwrap().bytes_written(),
        all.len() as u64
    );
    let kept = drain(&events);
    assert_eq!(kinds_of(&kept), ["message", "message"]);
}

/// A terminal update waits in the queue. Reads and recording go on under pressure;
/// after room is made, an idle step delivers it without another input byte.
#[test]
fn a_terminal_spp_update_survives_pressure_and_arrives_on_idle() {
    use crate::live_spp::tests::update;
    use rtklib2_core::ephemeris::LiveNavigationError;
    let (link, written) = FakeLink::new(vec![Ok(vec![1, 2]), Ok(vec![3])]);
    let (mut session, events, _commands) = make_session(link, 1);
    let sink = SharedSink::default();
    session.recorder = Some(Recorder::from_writer(
        Box::new(sink.clone()),
        PathBuf::from("test.ubx"),
    ));
    let error = LiveNavigationError::MissingHistory {
        satellite: "G01".parse().unwrap(),
    };
    session.sink.send_lossy(Event::Opened);
    session.sink.send_spp(update(
        1,
        vec![SessionEvent::Stopped { error }],
        Instant::now(),
    ));
    assert!(!session.sink.pending.is_empty());
    assert_eq!(
        session.sink.dropped(),
        0,
        "the terminal update was retained"
    );
    for _ in 0..2 {
        assert_eq!(session.step(), Flow::Continue);
        assert!(!session.sink.pending.is_empty());
    }
    assert_eq!(
        session.sink.dropped(),
        2,
        "only the ordinary stats were dropped"
    );
    assert_eq!(*sink.0.lock().unwrap(), [1, 2, 3]);
    assert_eq!(session.recorder.as_ref().unwrap().bytes_written(), 3);
    assert!(written.lock().unwrap().is_empty());
    assert!(matches!(drain(&events).as_slice(), [Event::Opened]));
    assert_eq!(session.step(), Flow::Continue);
    assert!(session.sink.pending.is_empty());
    let kept = drain(&events);
    let [Event::Spp(update)] = kept.as_slice() else {
        panic!("one terminal update arrives before any ordinary event");
    };
    assert_eq!(update.events, [SessionEvent::Stopped { error }]);
    assert_eq!(session.step(), Flow::Continue);
    assert!(drain(&events).is_empty(), "the stop is delivered only once");
    assert!(session.recorder.is_some());
}

/// Nobody reads and the channel of one slot is full: the steps go on, the recording
/// gets every byte and no report is lost. The test has its own time limit, so a send
/// that waits for room fails it and does not hang it.
#[test]
fn a_silent_window_stops_neither_reads_nor_recording_and_loses_no_report() {
    const STEPS: u64 = 50;
    let (done_sender, done) = mpsc::channel();
    std::thread::spawn(move || {
        let reads = (0..STEPS).map(|i| Ok(vec![i as u8])).collect();
        let (link, _) = FakeLink::new(reads);
        let (mut session, events, commands) = make_session(link, 1);
        let sink = SharedSink::default();
        session.recorder = Some(Recorder::from_writer(
            Box::new(sink.clone()),
            PathBuf::from("test.ubx"),
        ));
        for tag in 0..STEPS {
            commands
                .send(Command::Queue(Tag(tag), Request::VersionPoll))
                .unwrap();
            commands.send(messages_of_caster(&[message(0)])).unwrap();
            assert_eq!(session.step(), Flow::Continue);
        }
        assert_eq!(session.forward.written, STEPS);
        let recorded = sink.0.lock().unwrap().clone();
        let mut reports = Vec::new();
        loop {
            let arrived = drain(&events);
            if arrived.is_empty() {
                break;
            }
            reports.extend(reports_of(arrived));
            session.sink.flush_pending();
        }
        done_sender.send((recorded, reports)).unwrap();
    });
    let (recorded, reports) = done
        .recv_timeout(Duration::from_secs(10))
        .expect("a step waits for the window");
    assert_eq!(recorded, (0..STEPS).map(|i| i as u8).collect::<Vec<_>>());
    assert_eq!(
        reports.iter().map(|r| r.tag).collect::<Vec<_>>(),
        (0..STEPS).map(Tag).collect::<Vec<_>>()
    );
}

#[test]
fn off_and_new_runs_clear_a_pending_terminal_update() {
    use crate::live_spp::tests::update;
    use rtklib2_core::ephemeris::LiveNavigationError;
    for command in [
        Command::StopSpp,
        Command::StartSpp(SppRun::test(2)),
        Command::ChangeSpp(SppRun::test_with(2, true)),
    ] {
        let (link, written) = FakeLink::new(Vec::new());
        let (mut session, events, _commands) = make_session(link, 1);
        session.sink.send_lossy(Event::Opened);
        session.sink.send_spp(update(
            1,
            vec![SessionEvent::Stopped {
                error: LiveNavigationError::HistoryFull {
                    satellite: "G01".parse().unwrap(),
                },
            }],
            Instant::now(),
        ));
        assert!(!session.sink.pending.is_empty());
        assert_eq!(session.handle_command(command), Flow::Continue);
        assert!(session.sink.pending.is_empty());
        drain(&events);
        assert_eq!(session.step(), Flow::Continue);
        assert!(drain(&events).is_empty());
        assert!(written.lock().unwrap().is_empty());
    }
}

#[test]
fn a_pending_terminal_update_precedes_the_final_disconnect() {
    use crate::live_spp::tests::update;
    use rtklib2_core::ephemeris::LiveNavigationError;
    let (link, _) = FakeLink::new(Vec::new());
    let (mut session, events, _commands) = make_session(link, 2);
    session.sink.send_lossy(Event::Opened);
    session.sink.send_lossy(Event::Opened);
    session.sink.send_spp(update(
        1,
        vec![SessionEvent::Stopped {
            error: LiveNavigationError::InvalidTime,
        }],
        Instant::now(),
    ));
    assert!(!session.sink.pending.is_empty());
    drain(&events);
    session.finish("gone".to_owned());
    assert!(matches!(
        drain(&events).as_slice(),
        [Event::Spp(_), Event::Disconnected(_)]
    ));
}

// ---- the corrections of a caster -------------------------------------------------

/// What a caster gave: these bytes, with no message and nothing for the port.
fn bytes_of_caster(bytes: &[u8]) -> Command {
    Command::Corrections(Corrections {
        bytes: bytes.to_vec(),
        frames: Vec::new(),
        forward: false,
        connection: 1,
    })
}

/// A folder of this test, removed when it is dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!(
            "rtklib2_gui_corrections_{name}_{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The events about the file of the corrections.
fn file_events(events: &[Event]) -> Vec<PortCorrections> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Corrections(PortCorrections::Counts(_)) => None,
            Event::Corrections(event) => Some(event.clone()),
            _ => None,
        })
        .collect()
}

// The names are written by hand. The file of the caster takes all bytes between the
// start and the stop, also those of no message, and a caster that connects again goes
// on in the same file.
#[test]
fn the_bytes_of_a_caster_go_to_a_second_file() {
    for (recording, corrections) in [
        (
            "ubx_20260101_120000_Rover.ubx",
            "rtcm_20260101_120000_Rover.rtcm3",
        ),
        ("mine.ubx", "mine.rtcm3"),
        ("plain", "plain.rtcm3"),
    ] {
        let folder = Folder::new(recording);
        let (recording, corrections) = (folder.0.join(recording), folder.0.join(corrections));
        let (link, written) = FakeLink::new(vec![]);
        let (mut session, events, commands) = make_session(link, 64);
        commands.send(bytes_of_caster(b"before")).unwrap();
        commands
            .send(Command::StartRecording(recording.clone()))
            .unwrap();
        commands.send(bytes_of_caster(b"")).unwrap();
        session.step();
        assert!(!corrections.exists(), "no data, no file");
        commands.send(bytes_of_caster(b"\xd3\x00one")).unwrap();
        session.step();
        commands.send(bytes_of_caster(b"again")).unwrap();
        commands.send(Command::StopRecording).unwrap();
        commands.send(bytes_of_caster(b"after")).unwrap();
        session.step();
        assert_eq!(std::fs::read(&corrections).unwrap(), b"\xd3\x00oneagain");
        assert_eq!(std::fs::read(&recording).unwrap(), b"");
        assert_eq!(
            file_events(&drain(&events)),
            [
                PortCorrections::FileStarted(corrections.clone()),
                PortCorrections::FileStopped {
                    path: corrections,
                    bytes: 10
                },
            ]
        );
        assert!(written.lock().unwrap().is_empty());
    }
}

#[test]
fn a_recording_without_a_caster_makes_one_file() {
    let folder = Folder::new("none");
    let (link, _) = FakeLink::new(vec![Ok(vec![1])]);
    let (mut session, events, commands) = make_session(link, 64);
    commands
        .send(Command::StartRecording(folder.0.join("ubx_a.ubx")))
        .unwrap();
    session.step();
    session.finish("gone".to_owned());
    assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
    assert!(file_events(&drain(&events)).is_empty());
}

#[test]
fn an_existing_file_stays_and_the_recording_goes_on() {
    let folder = Folder::new("existing");
    let (recording, corrections) = (folder.0.join("ubx_a.ubx"), folder.0.join("rtcm_a.rtcm3"));
    std::fs::write(&corrections, b"old").unwrap();
    let (link, _) = FakeLink::new(vec![Ok(vec![1]), Ok(vec![2])]);
    let (mut session, events, commands) = make_session(link, 64);
    commands
        .send(Command::StartRecording(recording.clone()))
        .unwrap();
    for _ in 0..2 {
        commands.send(bytes_of_caster(b"new")).unwrap();
        session.step();
    }
    session.finish("gone".to_owned());
    assert_eq!(std::fs::read(&corrections).unwrap(), b"old");
    assert_eq!(std::fs::read(&recording).unwrap(), [1, 2]);
    let events = file_events(&drain(&events));
    let [PortCorrections::FileFailed(text)] = events.as_slice() else {
        panic!("one error: {events:?}");
    };
    let expected = format!("Cannot create {}: ", corrections.display());
    assert!(text.starts_with(&expected), "{text}");
}

#[test]
fn a_write_error_closes_only_the_file_of_the_caster() {
    struct Full;
    impl std::io::Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from(ErrorKind::StorageFull))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (link, _) = FakeLink::new(vec![Ok(vec![1])]);
    let (mut session, events, commands) = make_session(link, 64);
    let sink = SharedSink::default();
    session.recorder = Some(Recorder::from_writer(
        Box::new(sink.clone()),
        PathBuf::from("a.ubx"),
    ));
    session.corrections.file = Some(Recorder::from_writer(
        Box::new(Full),
        PathBuf::from("a.rtcm3"),
    ));
    commands.send(bytes_of_caster(b"x")).unwrap();
    commands.send(bytes_of_caster(b"y")).unwrap();
    session.step();
    assert_eq!(*sink.0.lock().unwrap(), [1]);
    let events = file_events(&drain(&events));
    let [PortCorrections::FileFailed(text)] = events.as_slice() else {
        panic!("one error: {events:?}");
    };
    assert!(text.starts_with("Cannot write a.rtcm3: "), "{text}");
}

// The file of the receiver fails: the file of the caster is closed too.
#[test]
fn a_failed_recording_closes_the_file_of_the_caster() {
    let folder = Folder::new("failed");
    let (link, _) = FakeLink::new(vec![Ok(Vec::new()), Ok(vec![1])]);
    let (mut session, events, commands) = make_session(link, 64);
    commands
        .send(Command::StartRecording(folder.0.join("ubx_a.ubx")))
        .unwrap();
    commands.send(bytes_of_caster(b"abc")).unwrap();
    session.step();
    struct Broken;
    impl std::io::Write for Broken {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from(ErrorKind::BrokenPipe))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    session.recorder = Some(Recorder::from_writer(
        Box::new(Broken),
        PathBuf::from("a.ubx"),
    ));
    session.step();
    assert!(session.corrections.file.is_none() && session.corrections.name.is_none());
    assert_eq!(
        std::fs::read(folder.0.join("rtcm_a.rtcm3")).unwrap(),
        b"abc"
    );
    assert!(
        file_events(&drain(&events)).contains(&PortCorrections::FileStopped {
            path: folder.0.join("rtcm_a.rtcm3"),
            bytes: 3
        })
    );
}

/// A message of 1,000 bytes: 3 of header, 994 of payload and 3 of check sum (RTCM
/// 10403.3, 4: frame structure). `id` stands in the third byte of the payload.
fn message(id: u8) -> Rtcm3Frame {
    let mut payload = vec![0u8; 994];
    payload[2] = id;
    Rtcm3Frame::from_payload(&payload).unwrap()
}

/// What a caster gave: these messages, for the receiver.
fn messages_of_caster(messages: &[Rtcm3Frame]) -> Command {
    Command::Corrections(Corrections {
        bytes: Vec::new(),
        frames: messages.to_vec(),
        forward: true,
        connection: 1,
    })
}

/// A port that notes each call and keeps what each write gave.
#[derive(Default)]
struct LoggedLink {
    /// `None` for a read, the bytes for a write.
    calls: Arc<Mutex<Vec<Option<Vec<u8>>>>>,
}

impl ByteLink for LoggedLink {
    fn read(&mut self, _: &mut [u8]) -> Result<usize, Error> {
        self.calls.lock().unwrap().push(None);
        Ok(0)
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.calls.lock().unwrap().push(Some(bytes.to_vec()));
        Ok(())
    }
}

// 100 messages of 1,000 bytes at once: 16 fit into 16,384 bytes, so the 84 oldest are
// dropped. Each step writes until 2,048 bytes are written: 3 messages, after one read.
#[test]
fn too_much_drops_the_oldest_messages_and_each_step_reads_between() {
    let link = LoggedLink::default();
    let calls = Arc::clone(&link.calls);
    let (sender, events) = mpsc::sync_channel(64);
    let (commands, command_receiver) = mpsc::channel();
    let sink = EventSink::new(sender, Box::new(|| {}));
    let mut session = Session::new(link, sink, command_receiver, Duration::ZERO, Vec::new());
    let messages: Vec<Rtcm3Frame> = (0..100).map(message).collect();
    commands.send(messages_of_caster(&messages)).unwrap();
    let mut counts = Vec::new();
    for _ in 0..8 {
        assert_eq!(session.step(), Flow::Continue);
        for event in drain(&events) {
            if let Event::Corrections(PortCorrections::Counts(told)) = event {
                assert_eq!(told.written + told.left_out + told.waiting, 100);
                assert!(session.forward.bytes <= FORWARD_BACKLOG_BYTES);
                counts.push((told.written, told.left_out, told.waiting));
            }
        }
    }
    // Nothing changes after the sixth step, so nothing more is told.
    assert_eq!(
        counts,
        [
            (3, 84, 13),
            (6, 84, 10),
            (9, 84, 7),
            (12, 84, 4),
            (15, 84, 1),
            (16, 84, 0)
        ]
    );
    let calls = calls.lock().unwrap();
    let written: Vec<Vec<u8>> = calls.iter().flatten().cloned().collect();
    let newest: Vec<Vec<u8>> = messages[84..].iter().map(Rtcm3Frame::to_bytes).collect();
    assert_eq!(written, newest);
    let pattern: String = calls
        .iter()
        .map(|call| if call.is_some() { 'w' } else { 'r' })
        .collect();
    assert_eq!(pattern, "rwwwrwwwrwwwrwwwrwwwrwrr");
}

#[test]
fn a_request_stands_whole_between_the_messages() {
    let (link, written) = FakeLink::new(vec![]);
    let (mut session, _events, commands) = make_session(link, 64);
    let messages: Vec<Rtcm3Frame> = (0..6).map(message).collect();
    commands.send(messages_of_caster(&messages)).unwrap();
    session.step();
    commands
        .send(Command::Queue(Tag(0), Request::VersionPoll))
        .unwrap();
    session.step();
    let bytes = |range: std::ops::Range<usize>| -> Vec<u8> {
        messages[range]
            .iter()
            .flat_map(Rtcm3Frame::to_bytes)
            .collect()
    };
    let mut expected = bytes(0..3);
    expected.extend_from_slice(&MON_VER_BYTES);
    expected.extend(bytes(3..6));
    assert_eq!(*written.lock().unwrap(), expected);
}

#[test]
fn the_switch_off_forgets_the_waiting_messages_without_a_count() {
    let (link, written) = FakeLink::new(vec![]);
    let (mut session, _events, commands) = make_session(link, 64);
    let messages: Vec<Rtcm3Frame> = (0..8).map(message).collect();
    commands.send(messages_of_caster(&messages)).unwrap();
    session.step();
    commands
        .send(Command::Corrections(Corrections {
            bytes: Vec::new(),
            frames: messages.clone(),
            forward: false,
            connection: 1,
        }))
        .unwrap();
    session.step();
    session.step();
    assert_eq!(written.lock().unwrap().len(), 3000);
    assert_eq!((session.forward.written, session.forward.left_out), (3, 0));
    assert!(session.forward.frames.is_empty());
}

#[test]
fn a_failed_write_of_a_message_ends_the_connection() {
    let (mut link, _) = FakeLink::new(vec![]);
    link.fail_writes = true;
    let (mut session, _events, commands) = make_session(link, 64);
    commands.send(messages_of_caster(&[message(0)])).unwrap();
    match session.step() {
        Flow::Stop(text) => assert!(
            text.starts_with("Disconnected: the write failed: "),
            "{text}"
        ),
        Flow::Continue => panic!("the failed write must end the session"),
    }
}

// The window takes nothing, so the last event waits. A command then has no reader, and
// the caster forgets the port in place of filling a queue.
#[test]
fn the_end_of_a_session_takes_no_more_commands() {
    let (link, _) = FakeLink::new(vec![]);
    let (mut session, events, commands) = make_session(link, 1);
    assert!(
        session
            .sink
            .send_reliable(Event::SendFailed("made-up".to_owned()))
    );
    let thread = std::thread::spawn(move || session.finish("gone".to_owned()));
    let start = Instant::now();
    while commands.send(bytes_of_caster(b"x")).is_ok() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "commands are still taken"
        );
        std::thread::yield_now();
    }
    // The last event waits still: the channel of one slot was full.
    assert!(!thread.is_finished());
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::Disconnected(_)))
    );
    thread.join().expect("the thread");
}

/// What a direct `RtkSession` gives for the epochs of the pair, as texts that hold
/// every digit.
fn direct_rtk_epochs(pair: &Pair) -> Vec<String> {
    let mut session = RtkSession::new(RtkSessionOptions::default()).expect("options");
    let mut events = Vec::new();
    for (base, rover) in &pair.epochs {
        for frame in base {
            session.push_base_frame(frame, &mut events);
        }
        session.push_rover_frame(rover, &mut events);
    }
    events
        .iter()
        .filter_map(|event| match event {
            RtkSessionEvent::Epoch { time, result, .. } => Some(format!("{time:?} {result:?}")),
            _ => None,
        })
        .collect()
}

/// The epochs of the updates of a `Session` that gets the base as corrections of a
/// caster and the rover as bytes of the port, and the bytes written to the port.
fn session_rtk_epochs(pair: &Pair, forward: bool) -> (Vec<String>, Vec<u8>) {
    let reads = pair.epochs.iter().map(|(_, rover)| Ok(rover.to_bytes()));
    let (link, written) = FakeLink::new(reads.collect());
    let (mut session, events, commands) = make_session(link, 1 << 14);
    commands
        .send(Command::StartSpp(SppRun::test_rtk(1)))
        .unwrap();
    let mut epochs = Vec::new();
    for (base, _) in &pair.epochs {
        commands
            .send(Command::Corrections(Corrections {
                bytes: Vec::new(),
                frames: base.clone(),
                forward,
                connection: 7,
            }))
            .unwrap();
        assert_eq!(session.step(), Flow::Continue);
        for event in drain(&events) {
            let Event::Spp(update) = event else {
                continue;
            };
            assert!(update.base.is_some(), "the facts of the base");
            epochs.extend(update.events.iter().filter_map(|event| match event {
                SessionEvent::Epoch { time, result } => Some(format!("{time:?} {result:?}")),
                _ => None,
            }));
        }
    }
    let written = written.lock().unwrap().clone();
    (epochs, written)
}

/// The live RTK position of a `Session` is that of a direct `RtkSession` with the same
/// frames, bit for bit, with and without the corrections going to the receiver.
#[test]
fn the_live_rtk_position_is_that_of_the_library_session() {
    let count = if cfg!(debug_assertions) { 20 } else { 45 };
    let pair = public_pair(count);
    let expected = direct_rtk_epochs(&pair);
    assert_eq!(expected.len(), count);
    let solved = |status: &str| expected.iter().any(|text| text.contains(status));
    assert!(solved("status: Fix") || solved("status: Float"));
    for forward in [false, true] {
        let (epochs, written) = session_rtk_epochs(&pair, forward);
        assert_eq!(epochs, expected, "forward {forward}");
        assert_eq!(written.is_empty(), !forward, "forward {forward}");
    }
}

/// A change to RTK and back in a running session goes on with the method of the new
/// run. The rover has no orbits of its own, so only RTK, with those of the base, gives
/// a solution.
#[test]
fn a_change_of_the_method_gives_the_results_of_the_new_one() {
    let pair = public_pair(6);
    let reads = pair.epochs.iter().map(|(_, rover)| Ok(rover.to_bytes()));
    let (link, _) = FakeLink::new(reads.collect());
    let (mut session, events, commands) = make_session(link, 1 << 14);
    commands.send(Command::StartSpp(SppRun::test(1))).unwrap();
    // For each read: whether the update has facts of a base, and a solution.
    let mut seen = Vec::new();
    for (index, (base, _)) in pair.epochs.iter().enumerate() {
        match index {
            1 => commands.send(Command::ChangeSpp(SppRun::test_rtk(2))),
            5 => commands.send(Command::ChangeSpp(SppRun::test(3))),
            _ => Ok(()),
        }
        .unwrap();
        let frames = pair.head.iter().chain(base).cloned().collect();
        commands
            .send(Command::Corrections(Corrections {
                bytes: Vec::new(),
                frames,
                forward: false,
                connection: 7,
            }))
            .unwrap();
        assert_eq!(session.step(), Flow::Continue);
        for event in drain(&events) {
            let Event::Spp(update) = event else {
                continue;
            };
            let solved = update
                .events
                .iter()
                .any(|event| matches!(event, SessionEvent::Epoch { result: Ok(_), .. }));
            seen.push((update.base.is_some(), solved));
        }
    }
    assert_eq!(seen.len(), 6, "an update for each read");
    assert_eq!(seen[0], (false, false), "single point");
    assert!(seen[1..5].iter().all(|&(base, _)| base), "RTK");
    assert_eq!(seen[4], (true, true), "a solution of RTK");
    assert_eq!(seen[5], (false, false), "single point again");
}
