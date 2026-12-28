//! The connection to the receiver: one I/O thread per connection.
//!
//! The logic has no thread and no port, so tests drive it:
//!
//! - [`SessionCore`] turns bytes into decoded messages, keeps the send queue of UBX
//!   frames and the [`AckWaiter`] that matches each CFG frame with its answer;
//! - [`FastEmptyReads`] finds a port that gives no data and does not wait;
//! - [`Session`] runs the loop over any [`ByteLink`] and sends [`Event`]s;
//! - [`SessionHandle`] owns the thread and the channels of the program.
//!
//! Read contract of the port (`SerialPort::read`): `Ok(0)` only means "no data yet";
//! any `Err` means the port is gone, so the session stops at the first `Err`. A failed
//! write is not sent again.
//!
//! Every UBX frame that the session writes is made by [`request_frame`] from one typed
//! [`Request`] and goes through the queue of [`SessionCore`]: the next frame goes out
//! only when the waiter is ready and no VALGET poll is open, so a CFG frame blocks the
//! frames behind it until its UBX-ACK-ACK, its UBX-ACK-NAK or the timeout. Each request
//! gets exactly one [`RequestReport`] with its [`Tag`]. On disconnect the queue and the
//! waiter are dropped with the session; a new connection starts with an empty queue.
//!
//! Safety rule: a frame that writes the BBR or Flash layer, deletes configuration or
//! resets the receiver can be made only from [`UserRequest`], which the screen model
//! builds only from a button or a confirm dialog.

use std::collections::VecDeque;
use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rtklib2_formats::rtcm3::Rtcm3Frame;
use rtklib2_formats::ubx::cfg::{
    self, AckOutcome, AckWaiter, DEFAULT_ACK_TIMEOUT, KeyId, KeyInfo, Layer, Layers, RawValue,
    ResetMode, ValGetPoll, ValGetResult, keys,
};
use rtklib2_formats::ubx::mon::MonVer;
use rtklib2_formats::ubx::{Frame, Message, ReaderStats};
use rtklib2_stream::Error;
use rtklib2_stream::serial::{SerialPort, SerialSettings};

use crate::intake::Intake;
use crate::live_spp::{SppRun, SppUpdate};
use crate::message::Decoded;
use crate::recorder::{Recorder, corrections_name};

/// Slots of the channel from the I/O thread to the user interface (start value,
/// `untested`). When the channel is full, an event is dropped and counted.
pub(crate) const EVENT_CHANNEL_SIZE: usize = 1024;

/// After this many fast empty reads in a row the port is taken as gone (start value,
/// `untested`).
pub(crate) const MAX_FAST_EMPTY_READS: u32 = 100;

/// Size of the buffer of one read of the port.
const READ_BUFFER_SIZE: usize = 4096;

/// Text of the disconnect after [`MAX_FAST_EMPTY_READS`] fast empty reads.
const NO_DATA_TEXT: &str =
    "Disconnected: the port gives no data and does not wait (receiver removed?)";

/// Name of the I/O thread.
const THREAD_NAME: &str = "rtklib2-io";

/// Messages of a caster are written to the port in one step until this many bytes are
/// written (start value, `untested`; about 0.5 s at 38400 baud).
pub(crate) const FORWARD_STEP_BYTES: usize = 2048;

/// Most bytes of messages of a caster that wait for the port; the oldest ones above it
/// are dropped (start value, `untested`; about 4 s at 38400 baud).
pub(crate) const FORWARD_BACKLOG_BYTES: usize = 16_384;

/// The value of a `CFG-MSGOUT` item that turns a message on: it is sent once for every
/// navigation solution (UBX-22008968 R01, 6.9.11: "output rate of the message", 1
/// means every epoch).
pub(crate) const MSGOUT_ON: f64 = 1.0;

/// The `CFG-MSGOUT-*_USB` items that the panels need: NAV-PVT, NAV-HPPOSLLH, NAV-DOP,
/// NAV-SAT and NAV-SIG, and MON-RF for the device panel (3.14.9: MON-RF is periodic or
/// polled, 6.9.11: the value 1 gives one message for each navigation solution).
pub(crate) const GUI_MESSAGE_ITEMS: [KeyInfo; 6] = [
    keys::MSGOUT_UBX_NAV_PVT_USB,
    keys::MSGOUT_UBX_NAV_HPPOSLLH_USB,
    keys::MSGOUT_UBX_NAV_DOP_USB,
    keys::MSGOUT_UBX_NAV_SAT_USB,
    keys::MSGOUT_UBX_NAV_SIG_USB,
    keys::MSGOUT_UBX_MON_RF_USB,
];

/// The `CFG-MSGOUT-*_USB` items of the raw measurements: RXM-RAWX and
/// RXM-SFRBX.
pub(crate) const RAW_MESSAGE_ITEMS: [KeyInfo; 2] = [
    keys::MSGOUT_UBX_RXM_RAWX_USB,
    keys::MSGOUT_UBX_RXM_SFRBX_USB,
];

/// The `CFG-MSGOUT-*_USB` item of the progress of a survey: NAV-SVIN. The program
/// turns it on only while the card of a base that measures its point is shown.
pub(crate) const SURVEY_MESSAGE_ITEMS: [KeyInfo; 1] = [keys::MSGOUT_UBX_NAV_SVIN_USB];

/// The value of a `CFG-MSGOUT` item that turns a message off (6.9.11).
const MSGOUT_OFF: f64 = 0.0;

/// The position of every VALGET poll of the program: the answer starts at the first
/// pair (3.10.25.1). A key list of at most [`cfg::MAX_ITEMS`] keys needs no other.
const READ_POSITION: u16 = 0;

/// Names a request in a [`RequestReport`]; the model gives each request a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct Tag(u64);

/// Gives each request of a connection its own [`Tag`].
#[derive(Clone, Debug, Default)]
pub(crate) struct TagIssuer {
    next: u64,
}

impl Tag {
    /// A tag with this number, for tests.
    #[cfg(test)]
    pub(crate) fn test(number: u64) -> Tag {
        Tag(number)
    }
}

impl TagIssuer {
    /// A new tag, different from every tag of this issuer.
    pub(crate) fn issue(&mut self) -> Tag {
        let tag = Tag(self.next);
        self.next += 1;
        tag
    }
}

/// The messages that the program turns on in RAM without a user action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MessageSet {
    /// The messages of the panels ([`GUI_MESSAGE_ITEMS`]).
    Gui,
    /// RXM-RAWX and RXM-SFRBX ([`RAW_MESSAGE_ITEMS`]).
    Raw,
    /// NAV-SVIN ([`SURVEY_MESSAGE_ITEMS`]).
    Survey,
}

impl MessageSet {
    /// The items of the set.
    fn items(self) -> &'static [KeyInfo] {
        match self {
            MessageSet::Gui => &GUI_MESSAGE_ITEMS,
            MessageSet::Raw => &RAW_MESSAGE_ITEMS,
            MessageSet::Survey => &SURVEY_MESSAGE_ITEMS,
        }
    }
}

/// A poll of the values of some keys in one layer (3.10.25).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReadRequest {
    /// The layer to read.
    pub(crate) layer: Layer,
    /// The keys, at most [`cfg::MAX_ITEMS`].
    pub(crate) keys: Vec<KeyId>,
}

/// The kinds of reset that the screen offers (3.10.19).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResetKind {
    /// Hot start of the GNSS part (`navBbrMask` 0x0000, `resetMode` 0x02).
    Hot,
    /// Warm start of the GNSS part (`navBbrMask` 0x0001, `resetMode` 0x02).
    Warm,
    /// Cold start of the GNSS part (`navBbrMask` 0xffff, `resetMode` 0x02).
    Cold,
    /// Controlled software reset that keeps the navigation data of BBR (`navBbrMask`
    /// 0x0000, `resetMode` 0x01).
    Restart,
}

impl ResetKind {
    /// The `navBbrMask` and the reset mode of the kind (3.10.19).
    pub(crate) fn parameters(self) -> (u16, ResetMode) {
        match self {
            ResetKind::Hot => (cfg::HOT_START, ResetMode::SoftwareGnssOnly),
            ResetKind::Warm => (cfg::WARM_START, ResetMode::SoftwareGnssOnly),
            ResetKind::Cold => (cfg::COLD_START, ResetMode::SoftwareGnssOnly),
            ResetKind::Restart => (cfg::HOT_START, ResetMode::Software),
        }
    }
}

/// A request that exists only after a user action (a button or a confirm dialog). It
/// is the only way to write the BBR or Flash layer, to delete configuration and to
/// reset the receiver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum UserRequest {
    /// UBX-CFG-VALSET; the RAM layer is always set (3.10.26: the receiver checks a
    /// configuration only when RAM is written).
    Write {
        /// Also write the BBR layer.
        also_bbr: bool,
        /// Also write the Flash layer.
        also_flash: bool,
        /// The items, 1 to [`cfg::MAX_ITEMS`].
        items: Vec<(KeyId, RawValue)>,
    },
    /// UBX-CFG-VALDEL; never the RAM layer (3.10.24).
    Delete {
        /// Delete from the BBR layer.
        bbr: bool,
        /// Delete from the Flash layer.
        flash: bool,
        /// The keys, 1 to [`cfg::MAX_ITEMS`].
        keys: Vec<KeyId>,
    },
    /// UBX-CFG-RST.
    Reset(ResetKind),
}

/// Everything that the program can ask the session to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    /// The poll of UBX-MON-VER (3.14.15).
    VersionPoll,
    /// A VALSET to the RAM layer only, that turns on the messages of the set.
    MessagesOn(MessageSet),
    /// A VALSET to the RAM layer only, that turns off the messages of the set. The
    /// program sends it only for messages that it turned on itself.
    MessagesOff(MessageSet),
    /// A VALGET poll; it changes nothing in the receiver.
    Read(ReadRequest),
    /// A request that needs a user action.
    User(UserRequest),
}

/// One UBX-CFG-VALSET to the RAM layer only, that sets every item to `value`.
/// The program never writes BBR or Flash on its own.
fn msgout_frame(items: &[KeyInfo], value: f64) -> Result<Frame, rtklib2_formats::Error> {
    let mut values = Vec::with_capacity(items.len());
    for item in items {
        values.push((item.id, item.raw_from_number(value)?));
    }
    let ram_only = Layers {
        ram: true,
        bbr: false,
        flash: false,
    };
    cfg::valset(ram_only, &values)
}

/// The poll of UBX-MON-VER (`B5 62 0A 04 00 00 0E 34`, 3.14.15).
fn mon_ver_poll() -> Frame {
    Frame::poll(MonVer::CLASS, MonVer::ID)
}

/// The frame of a request of a user action.
fn user_frame(request: &UserRequest) -> Result<Frame, rtklib2_formats::Error> {
    match request {
        UserRequest::Write {
            also_bbr,
            also_flash,
            items,
        } => cfg::valset(
            Layers {
                ram: true,
                bbr: *also_bbr,
                flash: *also_flash,
            },
            items,
        ),
        UserRequest::Delete { bbr, flash, keys } => cfg::valdel(
            Layers {
                ram: false,
                bbr: *bbr,
                flash: *flash,
            },
            keys,
        ),
        UserRequest::Reset(kind) => {
            let (mask, mode) = kind.parameters();
            Ok(cfg::reset(mask, mode))
        }
    }
}

/// The frame of a request. This is the only function that makes a frame for the link.
pub(crate) fn request_frame(request: &Request) -> Result<Frame, rtklib2_formats::Error> {
    match request {
        Request::VersionPoll => Ok(mon_ver_poll()),
        Request::MessagesOn(set) => msgout_frame(set.items(), MSGOUT_ON),
        Request::MessagesOff(set) => msgout_frame(set.items(), MSGOUT_OFF),
        Request::Read(read) => cfg::valget(read.layer, READ_POSITION, &read.keys),
        Request::User(user) => user_frame(user),
    }
}

/// Counts the fast empty reads in a row.
///
/// A fast empty read gives no data after less than half of the read timeout. On
/// Windows a removed USB receiver may give such reads for ever and never an error.
#[derive(Clone, Debug, Default)]
pub(crate) struct FastEmptyReads {
    count: u32,
}

impl FastEmptyReads {
    /// Notes one read: `bytes` is the number of bytes that it gave, `elapsed` the
    /// measured time of the read and `read_timeout` the timeout of the open port.
    /// Returns `true` when the port must be taken as gone.
    pub(crate) fn observe(
        &mut self,
        bytes: usize,
        elapsed: Duration,
        read_timeout: Duration,
    ) -> bool {
        if bytes == 0 && elapsed < read_timeout / 2 {
            self.count += 1;
        } else {
            self.count = 0;
        }
        self.count >= MAX_FAST_EMPTY_READS
    }

    /// The number of fast empty reads in a row.
    #[cfg(test)]
    pub(crate) fn count(&self) -> u32 {
        self.count
    }
}

/// Counters of the byte stream, sent to the user interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StreamStats {
    /// Bytes read from the port.
    pub(crate) bytes_read: u64,
    /// Counters of the frame reader.
    pub(crate) reader: ReaderStats,
    /// Events that were dropped because the channel was full.
    pub(crate) dropped_events: u64,
    /// Bytes written to the recording file (0 when nothing is recorded).
    pub(crate) recorded_bytes: u64,
}

/// Added to the status text of an answer that may belong to an earlier message of the
/// same kind (a VALGET is a read, so the text says "message").
pub(crate) const UNCERTAIN_CLAUSE: &str =
    " (not certain: an earlier message of the same kind had no answer)";

/// How the session ended a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RequestOutcome {
    /// The frame was written. Only for a frame that does not wait for an answer: the
    /// version poll and CFG-RST ("Do not expect this message to be acknowledged",
    /// 3.10.19).
    Sent,
    /// The answer of the receiver to a VALSET or VALDEL: UBX-ACK-ACK, UBX-ACK-NAK or
    /// the timeout.
    Ack(AckOutcome),
    /// The end of a VALGET poll (answer and ACK).
    Read(ValGetResult),
    /// The frame was not written. The text says why.
    NotSent(String),
}

/// The one report of a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RequestReport {
    /// The tag of the request.
    pub(crate) tag: Tag,
    /// Class and id of the frame; `None` only for [`RequestOutcome::NotSent`] of a
    /// request whose frame could not be made. The library does not export the ids of
    /// VALSET, VALDEL and CFG-RST and the program may not spell them, so there is
    /// nothing to name. Nothing is lost: such a request writes no frame, so it can
    /// have no answer and never enters the uncertainty rule, which the core keeps by
    /// the class and id of the frame that it made and sent.
    pub(crate) class_id: Option<(u8, u8)>,
    /// How the request ended.
    pub(crate) outcome: RequestOutcome,
    /// The outcome is `Acked`, `Rejected` or an answer, but an earlier frame of the same
    /// class and id of this session had no answer. An UBX-ACK names only class and id
    /// (3.9), so it may be the late answer of the earlier frame: the outcome is not
    /// certain.
    pub(crate) uncertain: bool,
}

/// What the port thread tells about the corrections of a caster.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PortCorrections {
    /// The first bytes of a caster went to this file.
    FileStarted(PathBuf),
    /// The file of the corrections is closed; it holds this many bytes.
    FileStopped {
        /// The file.
        path: PathBuf,
        /// Bytes written.
        bytes: u64,
    },
    /// The file of the corrections could not be made or written; the recording of the
    /// receiver goes on.
    FileFailed(String),
    /// New counters. It can be dropped; the next change sends new ones.
    Counts(PortCounts),
}

/// What the port thread has done with the corrections of a caster since the connect of
/// the port.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PortCounts {
    /// Messages written to the receiver.
    pub(crate) written: u64,
    /// Messages dropped because too much waited.
    pub(crate) left_out: u64,
    /// Messages that wait for the port now.
    pub(crate) waiting: u64,
    /// Bytes of the file of the corrections (0 when there is none).
    pub(crate) file_bytes: u64,
}

/// What the I/O thread tells the user interface.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Event {
    /// The port is open and the startup requests are queued.
    Opened,
    /// A frame came in, at the given time.
    Message(Decoded, Instant),
    /// New counters.
    Stats(StreamStats),
    /// The end of a request: written, answered, read or not sent.
    Report(RequestReport),
    /// A queued frame could not be sent; it stays first in the queue.
    SendFailed(String),
    /// The recording to this file started.
    RecordingStarted(PathBuf),
    /// The recording stopped; the file holds this many bytes.
    RecordingStopped {
        /// The file.
        path: PathBuf,
        /// Bytes written.
        bytes: u64,
    },
    /// The recording failed and stopped; the connection goes on.
    RecordingFailed(String),
    /// The live rtklib2 SPP session gave events or changed its counters. At most one for
    /// each read, sent after the reports and before the counters of the stream. It is no
    /// message: it does not count in the message counts.
    Spp(SppUpdate),
    /// The corrections of a caster: their file.
    Corrections(PortCorrections),
    /// The connection ended. The text says why. This is the last event.
    Disconnected(String),
}

/// What one read of a caster gave, on its way to the port thread.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Corrections {
    /// The bytes as read. They go only to a file, never to the port.
    pub(crate) bytes: Vec<u8>,
    /// The good messages that are complete with these bytes.
    pub(crate) frames: Vec<Rtcm3Frame>,
    /// Write the messages to the receiver.
    pub(crate) forward: bool,
    /// The number of the caster connection, greater for a later one; 0 for a message of
    /// the window itself, which has no data.
    pub(crate) connection: u32,
}

/// Sizes only: the bytes hold the position of a base station.
impl fmt::Debug for Corrections {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Corrections")
            .field("bytes", &self.bytes.len())
            .field("frames", &self.frames.len())
            .field("forward", &self.forward)
            .field("connection", &self.connection)
            .finish()
    }
}

/// What the program tells the I/O thread. The port gets only the frames of
/// [`request_frame`] and, of a caster, [`Rtcm3Frame::to_bytes`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    /// Put this request at the end of the send queue.
    Queue(Tag, Request),
    /// Record every byte that is read to this file.
    StartRecording(PathBuf),
    /// Stop the recording and flush the file.
    StopRecording,
    /// Start the live SPP session of this run. It only reads the frames; it writes
    /// nothing. A running session is dropped first.
    StartSpp(SppRun),
    /// Drop the live SPP session.
    StopSpp,
    /// The live SPP session goes on as this run, with its options; it keeps its
    /// navigation data. Without a session, or with a stopped one, a new session starts.
    ChangeSpp(SppRun),
    /// What a caster sent.
    Corrections(Corrections),
    /// End the connection.
    Disconnect,
}

/// A byte source and sink: the port, or a fake in a test.
pub(crate) trait ByteLink {
    /// Reads bytes; the contract of `SerialPort::read`.
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error>;
    /// Writes all of `bytes`.
    fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error>;
}

impl ByteLink for SerialPort {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        SerialPort::read(self, buffer)
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        SerialPort::write_all(self, bytes)
    }
}

/// What one chunk of bytes gave.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Received {
    /// The frames that are complete now, decoded.
    pub(crate) decoded: Vec<Decoded>,
    /// The requests that these bytes ended.
    pub(crate) reports: Vec<RequestReport>,
}

/// A frame in the send queue.
struct Queued {
    tag: Tag,
    frame: Frame,
    /// The layer of a VALGET poll; `None` for every other frame.
    read_layer: Option<Layer>,
}

/// The frame that the waiter waits for.
#[derive(Clone, Copy)]
struct Waiting {
    tag: Tag,
    class: u8,
    id: u8,
}

/// The open VALGET poll and the tag of its request.
struct OpenPoll {
    tag: Tag,
    poll: ValGetPoll,
}

/// A frame that the caller writes now.
#[derive(Debug)]
pub(crate) struct Outgoing {
    /// The frame to write.
    pub(crate) frame: Frame,
    /// The tag of a frame that does not wait for an answer; the caller reports it as
    /// [`RequestOutcome::Sent`] after the write. `None` for a frame that waits.
    pub(crate) sent_tag: Option<Tag>,
}

/// Class and id of UBX-CFG-VALGET, the frame of a poll (3.10.25).
const VALGET_KIND: (u8, u8) = (cfg::ValGet::CLASS, cfg::ValGet::ID);

/// The part of the session that needs no port and no thread.
pub(crate) struct SessionCore {
    /// Frames, decoded messages and the live SPP session.
    intake: Intake,
    fast_empty: FastEmptyReads,
    waiter: AckWaiter,
    queue: VecDeque<Queued>,
    /// The frame that the waiter waits for.
    waiting: Option<Waiting>,
    /// The open VALGET poll. While it is open no frame goes out.
    open_poll: Option<OpenPoll>,
    /// Class and id of every frame of this session whose wait ended with `NoAnswer`, or
    /// whose VALGET poll ended without its answer.
    ///
    /// A VALGET has two things that can come late: its answer frame and its ACK. Both
    /// go into the one entry `(0x06, 0x8b)`, they are not tracked apart. This is safe:
    /// the joined entry marks more later VALGET reports as not certain, never fewer, so
    /// a late answer or a late ACK of an earlier poll can never be taken as certain.
    unanswered: Vec<(u8, u8)>,
}

impl SessionCore {
    /// A new core with no data and an empty queue.
    pub(crate) fn new() -> SessionCore {
        SessionCore {
            intake: Intake::new(),
            fast_empty: FastEmptyReads::default(),
            waiter: AckWaiter::new(DEFAULT_ACK_TIMEOUT),
            queue: VecDeque::new(),
            waiting: None,
            open_poll: None,
            unanswered: Vec::new(),
        }
    }

    /// Starts the live SPP session of `run` with an empty store; a running one is dropped.
    pub(crate) fn start_spp(&mut self, run: SppRun) {
        self.intake.start_spp(run);
    }

    /// The live SPP session goes on as `run` and keeps its navigation data. Without a
    /// session, or with a stopped one, a new session starts.
    pub(crate) fn change_spp(&mut self, run: SppRun) {
        self.intake.change_spp(run);
    }

    /// Gives the messages of a caster connection to the live SPP session. An update
    /// goes out with the next read of the port.
    pub(crate) fn push_base(&mut self, connection: u32, frames: &[Rtcm3Frame]) {
        self.intake.push_base(connection, frames);
    }

    /// Drops the live SPP session.
    pub(crate) fn stop_spp(&mut self) {
        self.intake.stop_spp();
    }

    /// The update of the live SPP session for the frames since the last call, or `None`
    /// when there is no session, no event and no change of the counters. `arrived` is
    /// the time of the read.
    pub(crate) fn take_spp_update(&mut self, arrived: Instant) -> Option<SppUpdate> {
        self.intake.take_spp_update(arrived)
    }

    /// Makes the frame of `request` and puts it at the end of the send queue. Returns
    /// the error of [`request_frame`]; then nothing is queued.
    pub(crate) fn queue_request(
        &mut self,
        tag: Tag,
        request: &Request,
    ) -> Result<(), rtklib2_formats::Error> {
        let frame = request_frame(request)?;
        let read_layer = match request {
            Request::Read(read) => Some(read.layer),
            _ => None,
        };
        self.queue.push_back(Queued {
            tag,
            frame,
            read_layer,
        });
        Ok(())
    }

    /// The number of frames in the queue.
    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Notes that a frame of `kind` had no answer: a later answer of this kind is not
    /// certain.
    fn note_unanswered(&mut self, kind: (u8, u8)) {
        if !self.unanswered.contains(&kind) {
            self.unanswered.push(kind);
        }
    }

    /// The outcome of the waiter: the frame that waited ends its wait. A VALGET goes to
    /// its open poll and gives a report only when the poll is complete.
    fn on_outcome(&mut self, outcome: AckOutcome) -> Option<RequestReport> {
        let waiting = self.waiting.take()?;
        if let Some(open) = self.open_poll.as_mut()
            && open.tag == waiting.tag
        {
            open.poll.on_outcome(outcome);
            return None;
        }
        let kind = (waiting.class, waiting.id);
        let uncertain = match outcome {
            AckOutcome::NoAnswer => {
                self.note_unanswered(kind);
                false
            }
            AckOutcome::Acked | AckOutcome::Rejected => self.unanswered.contains(&kind),
        };
        Some(RequestReport {
            tag: waiting.tag,
            class_id: Some(kind),
            outcome: RequestOutcome::Ack(outcome),
            uncertain,
        })
    }

    /// The report of the open poll when it is complete at `now`; the poll is closed.
    fn finish_poll(&mut self, now: Duration) -> Option<RequestReport> {
        let result = self.open_poll.as_ref()?.poll.result(now)?;
        let open = self.open_poll.take()?;
        let uncertain = match result.outcome {
            AckOutcome::NoAnswer => false,
            AckOutcome::Acked | AckOutcome::Rejected => self.unanswered.contains(&VALGET_KIND),
        };
        // A poll that ends without its answer may still get it later: every later
        // VALGET report of the session is then not certain.
        let lost_answer = match result.outcome {
            AckOutcome::NoAnswer => true,
            AckOutcome::Acked => result.answer.is_none(),
            AckOutcome::Rejected => false,
        };
        if lost_answer {
            self.note_unanswered(VALGET_KIND);
        }
        Some(RequestReport {
            tag: open.tag,
            class_id: Some(VALGET_KIND),
            outcome: RequestOutcome::Read(result),
            uncertain,
        })
    }

    /// Takes bytes from the port that arrived at `now` (time since the connect) and
    /// returns the frames that are complete now. The intake decodes each frame; the
    /// frame then goes to the open poll and to the waiter (step (a)).
    pub(crate) fn push_bytes(&mut self, bytes: &[u8], now: Duration) -> Received {
        self.intake.push(bytes);
        let mut received = Received {
            decoded: Vec::new(),
            reports: Vec::new(),
        };
        while let Some((frame, decoded)) = self.intake.next() {
            if let Some(open) = self.open_poll.as_mut() {
                open.poll.on_frame(&frame);
            }
            if let Some(outcome) = self.waiter.on_frame(&frame, now) {
                received.reports.extend(self.on_outcome(outcome));
            }
            received.reports.extend(self.finish_poll(now));
            received.decoded.push(decoded);
        }
        received
    }

    /// Step (b): ends the wait when the timeout has come, and the poll when its
    /// deadline has come.
    pub(crate) fn poll(&mut self, now: Duration) -> Vec<RequestReport> {
        let mut reports = Vec::new();
        if let Some(outcome) = self.waiter.poll(now) {
            reports.extend(self.on_outcome(outcome));
        }
        reports.extend(self.finish_poll(now));
        reports
    }

    /// Step (c): gives the first frame of the queue when the waiter is ready and no
    /// poll is open, and tells the waiter that it is sent. The caller writes the frame.
    /// Returns `Ok(None)` when the queue is empty or nothing may go out. When the waiter
    /// refuses the frame, it stays first in the queue; this cannot happen after `ready`
    /// was true.
    pub(crate) fn next_to_send(
        &mut self,
        now: Duration,
    ) -> Result<Option<Outgoing>, rtklib2_formats::Error> {
        if self.open_poll.is_some() || !self.waiter.ready(now) {
            return Ok(None);
        }
        let Some(front) = self.queue.front() else {
            return Ok(None);
        };
        self.waiter.sent(&front.frame, now)?;
        // `ready` was true before `sent`, so it is false now only when the frame waits.
        let waits = !self.waiter.ready(now);
        let Some(queued) = self.queue.pop_front() else {
            return Ok(None);
        };
        if waits {
            self.waiting = Some(Waiting {
                tag: queued.tag,
                class: queued.frame.class(),
                id: queued.frame.id(),
            });
            if let Some(layer) = queued.read_layer {
                self.open_poll = Some(OpenPoll {
                    tag: queued.tag,
                    poll: ValGetPoll::new(layer, READ_POSITION, now, DEFAULT_ACK_TIMEOUT),
                });
            }
        }
        Ok(Some(Outgoing {
            frame: queued.frame,
            sent_tag: (!waits).then_some(queued.tag),
        }))
    }

    /// Notes the result of one read; returns the reason to disconnect, if any.
    pub(crate) fn note_read(
        &mut self,
        bytes: usize,
        elapsed: Duration,
        read_timeout: Duration,
    ) -> Option<&'static str> {
        self.fast_empty
            .observe(bytes, elapsed, read_timeout)
            .then_some(NO_DATA_TEXT)
    }

    /// The counters of the stream; the caller adds the other fields.
    pub(crate) fn counters(&self) -> (u64, ReaderStats) {
        self.intake.counters()
    }
}

/// Sends events to the user interface through a bounded channel. No call waits while
/// the receiver or the recorder runs; only [`EventSink::send_last`] does.
pub(crate) struct EventSink {
    sender: SyncSender<Event>,
    dropped: u64,
    repaint: Box<dyn Fn() + Send>,
    /// Events that must arrive and found no room, oldest first. The queue stays small:
    /// it holds at most one report for each request of the user, the events of the
    /// recording and one terminal SPP update.
    pending: VecDeque<Event>,
}

impl EventSink {
    /// A sink; `repaint` wakes the user interface after an event.
    pub(crate) fn new(sender: SyncSender<Event>, repaint: Box<dyn Fn() + Send>) -> EventSink {
        EventSink {
            sender,
            dropped: 0,
            repaint,
            pending: VecDeque::new(),
        }
    }

    /// Events dropped so far.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Sends an event; when the channel is full or older events still wait, drops it and
    /// counts it, and returns `false`. It does not tell whether the user interface is
    /// gone: the loop ends when the command channel closes, and only `Session::start`
    /// checks the result of `send_reliable`.
    pub(crate) fn send_lossy(&mut self, event: Event) -> bool {
        self.flush_pending();
        if !self.pending.is_empty() {
            self.dropped += 1;
            (self.repaint)();
            return false;
        }
        let sent = self.sender.try_send(event);
        if let Err(TrySendError::Full(_)) = sent {
            self.dropped += 1;
        }
        (self.repaint)();
        sent.is_ok()
    }

    fn send_spp(&mut self, update: SppUpdate) {
        if update.is_terminal() {
            self.send_reliable(Event::Spp(update));
        } else {
            self.send_lossy(Event::Spp(update));
        }
    }

    /// Drops the SPP updates that still wait; all other events stay.
    fn forget_spp(&mut self) {
        self.pending.retain(|event| !matches!(event, Event::Spp(_)));
    }

    /// Sends the waiting events while there is room. Never waits. Returns `false` when
    /// the user interface is gone.
    fn flush_pending(&mut self) -> bool {
        if self.pending.is_empty() {
            return true;
        }
        let mut open = true;
        while let Some(event) = self.pending.pop_front() {
            match self.sender.try_send(event) {
                Ok(()) => (),
                Err(TrySendError::Full(event)) => {
                    self.pending.push_front(event);
                    break;
                }
                // Nobody will read: nothing is worth keeping.
                Err(TrySendError::Disconnected(_)) => {
                    self.pending.clear();
                    open = false;
                }
            }
        }
        (self.repaint)();
        open
    }

    /// Sends an event that must arrive, in order and without a wait: it stays in a queue
    /// until there is room. Returns `false` when the user interface is gone.
    pub(crate) fn send_reliable(&mut self, event: Event) -> bool {
        self.pending.push_back(event);
        self.flush_pending()
    }

    /// Sends the waiting events and then `last`, and waits while the channel is full.
    /// Only for the end of the connection, when the port and the files are closed.
    fn send_last(&mut self, last: Event) {
        self.pending.push_back(last);
        while let Some(event) = self.pending.pop_front() {
            match self.sender.try_send(event) {
                Ok(()) => (),
                Err(TrySendError::Full(event)) => {
                    // Wake the user interface first, so that it drains the channel.
                    (self.repaint)();
                    if self.sender.send(event).is_err() {
                        self.pending.clear();
                    }
                }
                Err(TrySendError::Disconnected(_)) => self.pending.clear(),
            }
            (self.repaint)();
        }
    }
}

/// The second file of a recording: the bytes of the caster.
#[derive(Default)]
struct CorrectionsFile {
    /// The name of the file of the running recording, until the file is made or has
    /// failed. The first bytes make it, so there is no empty file.
    name: Option<PathBuf>,
    file: Option<Recorder>,
}

impl CorrectionsFile {
    /// Writes the bytes, when a recording runs.
    fn write(&mut self, bytes: &[u8], sink: &mut EventSink) {
        if bytes.is_empty() {
            return;
        }
        if let Some(path) = self.name.take() {
            match Recorder::create(&path) {
                Ok(file) => {
                    self.file = Some(file);
                    sink.send_reliable(Event::Corrections(PortCorrections::FileStarted(path)));
                }
                Err(error) => {
                    let text = format!("Cannot create {}: {error}", path.display());
                    sink.send_reliable(Event::Corrections(PortCorrections::FileFailed(text)));
                }
            }
        }
        if let Some(file) = self.file.as_mut()
            && let Err(error) = file.write(bytes)
        {
            let text = format!("Cannot write {}: {error}", file.path().display());
            self.file = None;
            sink.send_reliable(Event::Corrections(PortCorrections::FileFailed(text)));
        }
    }

    /// Flushes and closes the file, if there is one.
    fn stop(&mut self, sink: &mut EventSink) {
        self.name = None;
        let Some(file) = self.file.take() else {
            return;
        };
        let path = file.path().to_path_buf();
        let event = match file.finish() {
            Ok(bytes) => PortCorrections::FileStopped { path, bytes },
            Err(error) => {
                PortCorrections::FileFailed(format!("Cannot write {}: {error}", path.display()))
            }
        };
        sink.send_reliable(Event::Corrections(event));
    }
}

/// The messages of a caster that wait for the port, oldest first.
#[derive(Default)]
struct ForwardQueue {
    frames: VecDeque<Vec<u8>>,
    /// Bytes of `frames`.
    bytes: usize,
    written: u64,
    left_out: u64,
}

impl ForwardQueue {
    /// Puts the messages at the end and drops the oldest ones above
    /// [`FORWARD_BACKLOG_BYTES`].
    fn push(&mut self, frames: &[Rtcm3Frame]) {
        for frame in frames {
            let bytes = frame.to_bytes();
            self.bytes += bytes.len();
            self.frames.push_back(bytes);
            while self.bytes > FORWARD_BACKLOG_BYTES && self.pop().is_some() {
                self.left_out += 1;
            }
        }
    }

    /// Takes the oldest message.
    fn pop(&mut self) -> Option<Vec<u8>> {
        let frame = self.frames.pop_front()?;
        self.bytes -= frame.len();
        Some(frame)
    }

    /// Forgets the waiting messages; they are not counted as dropped.
    fn clear(&mut self) {
        self.frames.clear();
        self.bytes = 0;
    }
}

/// Result of one step of the loop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Flow {
    /// Go on.
    Continue,
    /// The connection ends, for this reason.
    Stop(String),
}

/// The loop over a link: commands in, bytes in, events out.
pub(crate) struct Session<L: ByteLink> {
    link: L,
    core: SessionCore,
    sink: EventSink,
    recorder: Option<Recorder>,
    /// The file of the corrections of the running recording.
    corrections: CorrectionsFile,
    forward: ForwardQueue,
    /// The counters that the user interface has got.
    told_counts: PortCounts,
    commands: Receiver<Command>,
    read_timeout: Duration,
    /// The time of the connect: the clock of the waiter counts from here.
    started: Instant,
    /// The requests that go out first, in this order.
    startup: Vec<(Tag, Request)>,
}

impl<L: ByteLink> Session<L> {
    /// A session over `link`; `read_timeout` is the read timeout of the open port.
    /// `startup` requests are queued first, in order.
    pub(crate) fn new(
        link: L,
        sink: EventSink,
        commands: Receiver<Command>,
        read_timeout: Duration,
        startup: Vec<(Tag, Request)>,
    ) -> Session<L> {
        Session {
            link,
            core: SessionCore::new(),
            sink,
            recorder: None,
            corrections: CorrectionsFile::default(),
            forward: ForwardQueue::default(),
            told_counts: PortCounts::default(),
            commands,
            read_timeout,
            started: Instant::now(),
            startup,
        }
    }

    /// Queues the startup requests, sends what the queue lets out and tells the user
    /// interface that the port is open.
    pub(crate) fn start(&mut self) -> Flow {
        let started = self.started;
        self.start_with(&|| started.elapsed())
    }

    fn start_with(&mut self, clock: &dyn Fn() -> Duration) -> Flow {
        // `Opened` comes first, so that no report of a startup request is overwritten by
        // its status text.
        if !self.sink.send_reliable(Event::Opened) {
            return Flow::Stop("Disconnected: the program closed the connection".to_owned());
        }
        for (tag, request) in std::mem::take(&mut self.startup) {
            self.queue_request(tag, &request);
        }
        self.send_queued(clock())
    }

    /// Makes the frame of a request and queues it. When the frame cannot be made, the
    /// request gets a report with the error and nothing is queued.
    fn queue_request(&mut self, tag: Tag, request: &Request) {
        if let Err(error) = self.core.queue_request(tag, request) {
            self.sink.send_reliable(Event::Report(RequestReport {
                tag,
                class_id: None,
                outcome: RequestOutcome::NotSent(error.to_string()),
                uncertain: false,
            }));
        }
    }

    /// Step (c): writes the frames that the queue lets out.
    fn send_queued(&mut self, now: Duration) -> Flow {
        loop {
            match self.core.next_to_send(now) {
                Ok(Some(outgoing)) => {
                    if let Err(error) = self.link.write_all(&outgoing.frame.to_bytes()) {
                        return Flow::Stop(format!("Disconnected: the write failed: {error}"));
                    }
                    if let Some(tag) = outgoing.sent_tag {
                        self.sink.send_reliable(Event::Report(RequestReport {
                            tag,
                            class_id: Some((outgoing.frame.class(), outgoing.frame.id())),
                            outcome: RequestOutcome::Sent,
                            uncertain: false,
                        }));
                    }
                }
                Ok(None) => return Flow::Continue,
                Err(error) => {
                    self.sink
                        .send_reliable(Event::SendFailed(error.to_string()));
                    return Flow::Continue;
                }
            }
        }
    }

    /// Writes waiting messages of a caster, whole ones, until [`FORWARD_STEP_BYTES`] are
    /// written or none waits.
    fn write_corrections(&mut self) -> Flow {
        let mut written = 0;
        while written < FORWARD_STEP_BYTES {
            let Some(frame) = self.forward.pop() else {
                break;
            };
            if let Err(error) = self.link.write_all(&frame) {
                return Flow::Stop(format!("Disconnected: the write failed: {error}"));
            }
            written += frame.len();
            self.forward.written += 1;
        }
        Flow::Continue
    }

    /// Tells the counters of the corrections when they have changed.
    fn send_counts(&mut self) {
        let counts = PortCounts {
            written: self.forward.written,
            left_out: self.forward.left_out,
            waiting: self.forward.frames.len() as u64,
            file_bytes: self
                .corrections
                .file
                .as_ref()
                .map_or(0, Recorder::bytes_written),
        };
        if counts != self.told_counts
            && self
                .sink
                .send_lossy(Event::Corrections(PortCorrections::Counts(counts)))
        {
            self.told_counts = counts;
        }
    }

    /// Handles the waiting commands, then one read, then the steps (a), (b) and (c), then
    /// the messages of a caster.
    pub(crate) fn step(&mut self) -> Flow {
        let started = self.started;
        self.step_with(&|| started.elapsed())
    }

    fn step_with(&mut self, clock: &dyn Fn() -> Duration) -> Flow {
        loop {
            match self.commands.try_recv() {
                Ok(command) => {
                    if let Flow::Stop(reason) = self.handle_command(command) {
                        return Flow::Stop(reason);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Flow::Stop(
                        "Disconnected: the program closed the connection".to_owned(),
                    );
                }
            }
        }
        self.sink.flush_pending();
        let mut buffer = [0u8; READ_BUFFER_SIZE];
        let started = Instant::now();
        let result = self.link.read(&mut buffer);
        let elapsed = started.elapsed();
        match result {
            Ok(count) => {
                let now = clock();
                if count > 0 {
                    self.handle_data(&buffer[..count], now);
                }
                for report in self.core.poll(now) {
                    self.sink.send_reliable(Event::Report(report));
                }
                if let Flow::Stop(reason) = self.send_queued(now) {
                    return Flow::Stop(reason);
                }
                // The requests of the user go first; a message is written whole.
                if let Flow::Stop(reason) = self.write_corrections() {
                    return Flow::Stop(reason);
                }
                self.send_counts();
                self.sink.flush_pending();
                match self.core.note_read(count, elapsed, self.read_timeout) {
                    Some(reason) => Flow::Stop(reason.to_owned()),
                    None => Flow::Continue,
                }
            }
            Err(error) => Flow::Stop(format!("Disconnected: {error}")),
        }
    }

    /// Stops the recording, closes the link and then tells the user interface why the
    /// connection ended. `Disconnected` is the last event, so the user interface can
    /// join the thread at once.
    pub(crate) fn finish(mut self, reason: String) {
        self.stop_recording();
        let Session {
            link,
            mut sink,
            commands,
            ..
        } = self;
        drop(link);
        // No command is read any more: what a caster gives must not pile up.
        drop(commands);
        // Input and recording have ended: now the thread may wait for the window.
        sink.send_last(Event::Disconnected(reason));
    }

    /// Runs until the connection ends.
    pub(crate) fn run(mut self) {
        let mut flow = self.start();
        while flow == Flow::Continue {
            flow = self.step();
        }
        if let Flow::Stop(reason) = flow {
            self.finish(reason);
        }
    }

    fn handle_command(&mut self, command: Command) -> Flow {
        match command {
            Command::Queue(tag, request) => self.queue_request(tag, &request),
            Command::StartRecording(path) => {
                self.stop_recording();
                match Recorder::create(&path) {
                    Ok(recorder) => {
                        self.recorder = Some(recorder);
                        self.corrections.name = Some(corrections_name(&path));
                        self.sink.send_reliable(Event::RecordingStarted(path));
                    }
                    Err(error) => {
                        let text = format!("Cannot create {}: {error}", path.display());
                        self.sink.send_reliable(Event::RecordingFailed(text));
                    }
                }
            }
            Command::StopRecording => self.stop_recording(),
            Command::StartSpp(run) => {
                self.sink.forget_spp();
                self.core.start_spp(run);
            }
            Command::StopSpp => {
                self.sink.forget_spp();
                self.core.stop_spp();
            }
            Command::ChangeSpp(run) => {
                self.sink.forget_spp();
                self.core.change_spp(run);
            }
            Command::Corrections(corrections) => {
                self.corrections.write(&corrections.bytes, &mut self.sink);
                // Also without forwarding: the live position may use them.
                self.core
                    .push_base(corrections.connection, &corrections.frames);
                if corrections.forward {
                    self.forward.push(&corrections.frames);
                } else {
                    self.forward.clear();
                }
            }
            Command::Disconnect => return Flow::Stop(DISCONNECTED_TEXT.to_owned()),
        }
        Flow::Continue
    }

    /// Flushes and closes the recording and the file of the corrections, if there are
    /// any.
    fn stop_recording(&mut self) {
        self.stop_receiver_file();
        self.corrections.stop(&mut self.sink);
    }

    fn stop_receiver_file(&mut self) {
        let Some(recorder) = self.recorder.take() else {
            return;
        };
        let path = recorder.path().to_path_buf();
        match recorder.finish() {
            Ok(bytes) => self
                .sink
                .send_reliable(Event::RecordingStopped { path, bytes }),
            Err(error) => self.sink.send_reliable(Event::RecordingFailed(format!(
                "Cannot write {}: {error}",
                path.display()
            ))),
        };
    }

    /// Records the bytes, decodes the frames and sends the events. `now` is the time
    /// since the connect.
    fn handle_data(&mut self, bytes: &[u8], now: Duration) {
        // The recording comes first and never depends on the event channel.
        if let Some(recorder) = self.recorder.as_mut()
            && let Err(error) = recorder.write(bytes)
        {
            let path = recorder.path().display().to_string();
            self.recorder = None;
            self.sink.send_reliable(Event::RecordingFailed(format!(
                "Cannot write {path}: {error}"
            )));
            self.corrections.stop(&mut self.sink);
        }
        let arrived = Instant::now();
        let received = self.core.push_bytes(bytes, now);
        for decoded in received.decoded {
            self.sink.send_lossy(Event::Message(decoded, arrived));
        }
        // The end of a request must arrive, and after the message that gave it.
        for report in received.reports {
            self.sink.send_reliable(Event::Report(report));
        }
        // Ordinary updates stay lossy, at most one per read. Keep one terminal update
        // for nonblocking retry, including idle reads; recording never waits for it.
        if let Some(update) = self.core.take_spp_update(arrived) {
            self.sink.send_spp(update);
        }
        let (bytes_read, reader) = self.core.counters();
        let stats = StreamStats {
            bytes_read,
            reader,
            dropped_events: self.sink.dropped(),
            recorded_bytes: self.recorder.as_ref().map_or(0, Recorder::bytes_written),
        };
        self.sink.send_lossy(Event::Stats(stats));
    }
}

/// Why a connection ended that the user closed.
pub(crate) const DISCONNECTED_TEXT: &str = "Disconnected";

/// The thread of one connection and the ends of its channels.
pub(crate) struct SessionHandle {
    commands: Sender<Command>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
}

impl SessionHandle {
    /// A handle with no I/O thread and no port, for tests: the receiver gives the
    /// commands that the program sends.
    #[cfg(test)]
    pub(crate) fn without_thread() -> (SessionHandle, Receiver<Command>) {
        let (handle, commands, _) = SessionHandle::fed();
        (handle, commands)
    }

    /// A handle like [`SessionHandle::without_thread`] that a test feeds with events
    /// through the sender. Drop the sender before the handle: the drop of the handle
    /// reads events until the channel is closed.
    #[cfg(test)]
    pub(crate) fn fed() -> (SessionHandle, Receiver<Command>, SyncSender<Event>) {
        SessionHandle::fed_with(EVENT_CHANNEL_SIZE)
    }

    /// [`SessionHandle::fed`] with room for `slots` events.
    #[cfg(test)]
    pub(crate) fn fed_with(slots: usize) -> (SessionHandle, Receiver<Command>, SyncSender<Event>) {
        let (commands, command_receiver) = mpsc::channel();
        let (sender, events) = mpsc::sync_channel(slots);
        let handle = SessionHandle {
            commands,
            events,
            thread: None,
        };
        (handle, command_receiver, sender)
    }

    /// A handle whose thread runs a session over `link`, a made-up port.
    #[cfg(test)]
    pub(crate) fn over_link(
        link: impl ByteLink + Send + 'static,
        read_timeout: Duration,
    ) -> SessionHandle {
        let (command_sender, command_receiver) = mpsc::channel();
        let (event_sender, event_receiver) = mpsc::sync_channel(EVENT_CHANNEL_SIZE);
        let thread = std::thread::spawn(move || {
            let sink = EventSink::new(event_sender, Box::new(|| {}));
            Session::new(link, sink, command_receiver, read_timeout, Vec::new()).run();
        });
        SessionHandle {
            commands: command_sender,
            events: event_receiver,
            thread: Some(thread),
        }
    }

    /// A handle whose thread runs `body` with its ends of the channels.
    #[cfg(test)]
    pub(crate) fn over_thread(
        body: impl FnOnce(Receiver<Command>, SyncSender<Event>) + Send + 'static,
    ) -> SessionHandle {
        let (commands, command_receiver) = mpsc::channel();
        let (sender, events) = mpsc::sync_channel(EVENT_CHANNEL_SIZE);
        let thread = std::thread::spawn(move || body(command_receiver, sender));
        SessionHandle {
            commands,
            events,
            thread: Some(thread),
        }
    }

    /// Starts the I/O thread. The thread opens the port at `path`, so the caller does
    /// not wait for the port. The `startup` requests go out first, in order.
    /// `repaint` wakes the user interface.
    pub(crate) fn spawn(
        path: String,
        baud_rate: u32,
        startup: Vec<(Tag, Request)>,
        repaint: Box<dyn Fn() + Send>,
    ) -> std::io::Result<SessionHandle> {
        let (command_sender, command_receiver) = mpsc::channel();
        let (event_sender, event_receiver) = mpsc::sync_channel(EVENT_CHANNEL_SIZE);
        let thread = std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                let sink = EventSink::new(event_sender, repaint);
                io_thread(&path, baud_rate, startup, sink, command_receiver);
            })?;
        Ok(SessionHandle {
            commands: command_sender,
            events: event_receiver,
            thread: Some(thread),
        })
    }

    /// Sends a command. Returns `false` when the thread has ended.
    pub(crate) fn send(&self, command: Command) -> bool {
        self.commands.send(command).is_ok()
    }

    /// A sender of commands for the thread of a caster. It does not keep the port
    /// thread alive: that one ends at [`Command::Disconnect`].
    pub(crate) fn commands(&self) -> Sender<Command> {
        self.commands.clone()
    }

    /// Takes the next event, if there is one. Does not block.
    pub(crate) fn try_recv(&self) -> Result<Event, TryRecvError> {
        self.events.try_recv()
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        // Ask the thread to stop, then read the events until it has dropped its end of
        // the channel (it may wait to send an event), then join it.
        let _ = self.commands.send(Command::Disconnect);
        while self.events.recv().is_ok() {}
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The body of the I/O thread.
fn io_thread(
    path: &str,
    baud_rate: u32,
    startup: Vec<(Tag, Request)>,
    mut sink: EventSink,
    commands: Receiver<Command>,
) {
    let mut settings = SerialSettings::default();
    settings.baud_rate = baud_rate;
    let read_timeout = settings.read_timeout;
    match SerialPort::open(path, &settings) {
        Ok(port) => Session::new(port, sink, commands, read_timeout, startup).run(),
        Err(error) => {
            sink.send_last(Event::Disconnected(format!("Cannot open {path}: {error}")));
        }
    }
}

#[cfg(test)]
mod tests;
