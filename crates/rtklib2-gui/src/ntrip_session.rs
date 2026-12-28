//! The connection to an NTRIP caster.
//!
//! [`CasterSession`] is one step after another over any [`ByteLink`], with the time
//! handed in: it takes commands, sends the position, reads once, hands what came to the
//! port thread of the receiver and tells the window. The window gets [`CasterEvent`]s
//! and never stops the step: while nobody reads, the events are joined.
//!
//! A caster that makes corrections for the place of the rover needs a GGA sentence of
//! that place. [`gga_fix`] makes its values from the newest UBX-NAV-PVT, and
//! [`GgaTimer`] says when to send them.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError};
use std::time::{Duration, Instant};

use rtklib2_core::sat::Satellite;
use rtklib2_core::spp::SolutionStatus;
use rtklib2_core::time::Time;
use rtklib2_formats::nmea::{GgaFix, gga, gga_quality};
use rtklib2_formats::rtcm3::{
    ReaderStats, Rtcm3Decoder, Rtcm3Frame, Rtcm3Output, Rtcm3Reader, StationInfo,
};
use rtklib2_stream::Error;
use rtklib2_stream::ntrip::{NtripClient, NtripSettings};

use crate::history::HISTORY_WINDOW;
use crate::message::{LiveData, STALE_LIMIT, is_stale};
use crate::session::{ByteLink, Command, Corrections, EVENT_CHANNEL_SIZE};
use crate::track::{SolutionKind, receiver_kind, receiver_time};

/// Time between two GGA sentences to the caster (start value, `untested`).
pub(crate) const GGA_PERIOD: Duration = Duration::from_secs(10);

/// Longest time of the connect and the wait for the answer of the caster (start value,
/// `untested`). The lookup of the host name has no limit.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Name of the thread of a caster connection.
const THREAD_NAME: &str = "rtklib2-ntrip";

/// Size of the buffer of one read of the caster.
const READ_BUFFER_SIZE: usize = 4096;

/// Most reads and most messages with their arrival times that wait for the window: a
/// bound of the memory, whatever a caster sends in [`HISTORY_WINDOW`].
const MOST_WAITING: usize = 100_000;

/// The numbers of the RTCM 3 messages that describe the base station: its place
/// (1005, 1006), its antenna (1007, 1008), its receiver (1033) and its GLONASS biases
/// (1230).
const STATION_MESSAGES: [u16; 6] = [1005, 1006, 1007, 1008, 1033, 1230];

/// What the program tells the thread of a caster. It can hold the position of the
/// antenna, so it has no `Debug` text.
pub(crate) enum CasterCommand {
    /// The port thread of the receiver, or `None` while there is none.
    Port(Option<Sender<Command>>),
    /// Send the corrections to the receiver.
    Forward(bool),
    /// Send the position of the receiver to the caster.
    Gga(bool),
    /// The newest fix and when its message arrived.
    Fix(GgaFix, Instant),
}

/// What the thread of a caster tells the window. It can hold the position of a base
/// station, so it has no `Debug` text.
pub(crate) enum CasterEvent {
    /// The caster took the request.
    Connected(Instant),
    /// What came from the caster. Boxed: it is much larger than the other arms.
    Data(Box<CasterData>),
    /// A GGA sentence went to the caster.
    GgaSent(Instant),
    /// The connection is gone. This is the last event.
    Ended {
        /// Why.
        reason: String,
        /// When.
        at: Instant,
    },
}

/// The messages of one number whose arrival times are gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Older {
    /// How many.
    pub(crate) count: u64,
    /// When the last of them arrived.
    pub(crate) last: Instant,
}

/// The satellites that the base station observed in one epoch.
#[derive(Clone)]
pub(crate) struct BaseSatellites {
    /// The satellites with at least one signal.
    pub(crate) satellites: Vec<Satellite>,
    /// When the last message of the epoch arrived.
    pub(crate) at: Instant,
}

/// What came from the caster since the event before that the window has taken.
#[derive(Default)]
pub(crate) struct CasterData {
    /// Time and size of each read that gave bytes, oldest first.
    pub(crate) reads: VecDeque<(Instant, usize)>,
    /// Arrival time and number of each good message, oldest first.
    pub(crate) messages: VecDeque<(Instant, u16)>,
    /// Messages that waited too long for the window: older than [`HISTORY_WINDOW`], or
    /// more than [`MOST_WAITING`].
    pub(crate) older: BTreeMap<u16, Older>,
    /// All bytes of the connection so far.
    pub(crate) bytes: u64,
    /// Counters of all messages of the connection so far.
    pub(crate) reader: ReaderStats,
    /// The base station as its newest message left it; `None` without a new message.
    pub(crate) station: Option<StationInfo>,
    /// The newest epoch of observations; `None` without a new one.
    pub(crate) satellites: Option<BaseSatellites>,
}

impl CasterData {
    /// Adds the data that came after this one. Counts and totals stay exact. An arrival
    /// time older than [`HISTORY_WINDOW`] before the newest read goes, and so does the
    /// oldest one above [`MOST_WAITING`]; the bytes of a read that goes then count to
    /// the next read.
    fn join(&mut self, newer: CasterData) {
        for (number, newer) in newer.older {
            let older = self.older.entry(number).or_insert(Older {
                count: 0,
                last: newer.last,
            });
            older.count += newer.count;
            older.last = older.last.max(newer.last);
        }
        self.reads.extend(newer.reads);
        self.messages.extend(newer.messages);
        self.bytes = newer.bytes;
        self.reader = newer.reader;
        self.station = newer.station.or(self.station.take());
        self.satellites = newer.satellites.or(self.satellites.take());
        let Some(&(newest, _)) = self.reads.back() else {
            return;
        };
        let gone = |at: Instant| newest.saturating_duration_since(at) > HISTORY_WINDOW;
        while self.reads.front().is_some_and(|&(at, _)| gone(at)) {
            self.reads.pop_front();
        }
        while self.reads.len() > MOST_WAITING {
            if let Some((_, bytes)) = self.reads.pop_front()
                && let Some(next) = self.reads.front_mut()
            {
                next.1 += bytes;
            }
        }
        while let Some(&(at, number)) = self.messages.front() {
            if !gone(at) && self.messages.len() <= MOST_WAITING {
                break;
            }
            self.messages.pop_front();
            let older = self
                .older
                .entry(number)
                .or_insert(Older { count: 0, last: at });
            older.count += 1;
            older.last = at;
        }
    }
}

/// A decoder that starts again for a new station id.
///
/// [`Rtcm3Decoder`] refuses the first message of another station than the one before.
/// Then a new decoder tries the message once, and takes the place of the old one when it
/// takes the message: no message of the new station is lost, and no text of the old one
/// stays.
#[derive(Default)]
struct Restarting {
    decoder: Rtcm3Decoder,
}

impl Restarting {
    /// The result of the message; `None` when no decoder takes it.
    fn decode(&mut self, frame: &Rtcm3Frame) -> Option<Rtcm3Output> {
        if let Ok(output) = self.decoder.decode_frame(frame) {
            return Some(output);
        }
        let mut fresh = Rtcm3Decoder::new();
        if let Some(time) = self.decoder.time() {
            fresh.set_time(time);
        }
        let output = fresh.decode_frame(frame).ok()?;
        self.decoder = fresh;
        Some(output)
    }
}

/// Sends the events to the window and never waits, except for the last one.
struct CasterSink {
    sender: SyncSender<CasterEvent>,
    repaint: Box<dyn Fn() + Send>,
    /// Events that found no room, oldest first: at most one of each kind.
    waiting: VecDeque<CasterEvent>,
}

impl CasterSink {
    /// Sends an event, or keeps it until there is room: new data joins the data that
    /// waits, and a newer time of a GGA sentence replaces the older one.
    fn send(&mut self, event: CasterEvent) {
        match event {
            CasterEvent::Data(newer) => {
                let waiting = self.waiting.iter_mut().find_map(|event| match event {
                    CasterEvent::Data(data) => Some(data),
                    _ => None,
                });
                match waiting {
                    Some(data) => data.join(*newer),
                    None => self.waiting.push_back(CasterEvent::Data(newer)),
                }
            }
            CasterEvent::GgaSent(at) => {
                self.waiting
                    .retain(|event| !matches!(event, CasterEvent::GgaSent(_)));
                self.waiting.push_back(CasterEvent::GgaSent(at));
            }
            event => self.waiting.push_back(event),
        }
        self.flush();
    }

    /// Sends what waits while there is room.
    fn flush(&mut self) {
        while let Some(event) = self.waiting.pop_front() {
            match self.sender.try_send(event) {
                Ok(()) => (self.repaint)(),
                Err(TrySendError::Full(event)) => {
                    self.waiting.push_front(event);
                    (self.repaint)();
                    return;
                }
                Err(TrySendError::Disconnected(_)) => self.waiting.clear(),
            }
        }
    }

    /// Sends what waits and then `last`, and waits while the channel is full. It ends
    /// when the window takes the events or drops its end.
    fn send_last(mut self, last: CasterEvent) {
        self.waiting.push_back(last);
        while let Some(event) = self.waiting.pop_front() {
            (self.repaint)();
            if self.sender.send(event).is_err() {
                return;
            }
            (self.repaint)();
        }
    }
}

impl ByteLink for NtripClient {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        NtripClient::read(self, buffer)
    }

    fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
        NtripClient::write_all(self, bytes)
    }
}

/// The number that the next caster connection gets. It counts for the whole program, so
/// that the port thread can tell the data of a new connection from those of an old one.
static NEXT_CONNECTION: AtomicU32 = AtomicU32::new(1);

/// How one step of a caster connection ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CasterFlow {
    /// Go on.
    Continue,
    /// The connection is gone, for this reason.
    Ended(String),
    /// The program dropped the connection: nothing is sent any more.
    Dropped,
}

/// One connection to a caster, after the answer of the caster.
pub(crate) struct CasterSession<L: ByteLink> {
    link: L,
    commands: Receiver<CasterCommand>,
    sink: CasterSink,
    port: Option<Sender<Command>>,
    forward: bool,
    gga: GgaTimer,
    reader: Rtcm3Reader,
    bytes: u64,
    /// The number of this connection.
    connection: u32,
    /// Takes the messages of the station only: the observations of a station with
    /// another id would reset its station again and again.
    station: Restarting,
    /// Takes all other messages, for the observations.
    observations: Restarting,
}

impl<L: ByteLink> CasterSession<L> {
    /// A session over `link`; `repaint` wakes the window after an event.
    ///
    /// `time` is the time now in GPST. An observation message holds only a part of its
    /// time, which is completed from this one; without it there are no satellites.
    pub(crate) fn new(
        link: L,
        commands: Receiver<CasterCommand>,
        events: SyncSender<CasterEvent>,
        repaint: Box<dyn Fn() + Send>,
        time: Option<Time>,
    ) -> CasterSession<L> {
        let mut observations = Restarting::default();
        if let Some(time) = time {
            observations.decoder.set_time(time);
        }
        CasterSession {
            link,
            commands,
            sink: CasterSink {
                sender: events,
                repaint,
                waiting: VecDeque::new(),
            },
            port: None,
            forward: false,
            gga: GgaTimer::default(),
            reader: Rtcm3Reader::new(),
            bytes: 0,
            connection: NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed),
            station: Restarting::default(),
            observations,
        }
    }

    /// Tells the window that the caster is connected, unless the program has dropped
    /// the connection while it was made.
    pub(crate) fn start(&mut self, now: Instant) -> CasterFlow {
        if self.take_commands() == CasterFlow::Dropped {
            return CasterFlow::Dropped;
        }
        self.sink.send(CasterEvent::Connected(now));
        CasterFlow::Continue
    }

    /// One step at `now`: the commands, the GGA sentence when it is due, one read, the
    /// hand-over to the port thread and the events.
    pub(crate) fn step(&mut self, now: Instant) -> CasterFlow {
        if self.take_commands() == CasterFlow::Dropped {
            return CasterFlow::Dropped;
        }
        self.sink.flush();
        if let Some(fix) = self.gga.take_due(now) {
            let sentence = gga(fix);
            if let Err(error) = self.link.write_all(sentence.as_bytes()) {
                return CasterFlow::Ended(error.to_string());
            }
            self.sink.send(CasterEvent::GgaSent(now));
        }
        let mut buffer = [0u8; READ_BUFFER_SIZE];
        match self.link.read(&mut buffer) {
            Ok(0) => CasterFlow::Continue,
            Ok(count) => {
                // The program may have dropped the connection or switched the box off
                // while the write or the read ran.
                if self.take_commands() == CasterFlow::Dropped {
                    return CasterFlow::Dropped;
                }
                self.take_bytes(&buffer[..count], now);
                CasterFlow::Continue
            }
            Err(error) => CasterFlow::Ended(error.to_string()),
        }
    }

    /// Runs until the connection ends. The link is closed before the last event.
    pub(crate) fn run(mut self) {
        let mut flow = self.start(Instant::now());
        while flow == CasterFlow::Continue {
            flow = self.step(Instant::now());
        }
        if let CasterFlow::Ended(reason) = flow {
            let CasterSession { link, sink, .. } = self;
            drop(link);
            sink.send_last(CasterEvent::Ended {
                reason,
                at: Instant::now(),
            });
        }
    }

    fn take_commands(&mut self) -> CasterFlow {
        loop {
            match self.commands.try_recv() {
                Ok(CasterCommand::Port(port)) => self.port = port,
                Ok(CasterCommand::Forward(forward)) => {
                    self.forward = forward;
                    // The port thread empties its queue at once, also without data.
                    if !forward {
                        self.hand_over(Vec::new(), Vec::new());
                    }
                }
                Ok(CasterCommand::Gga(on)) => self.gga.set_on(on),
                Ok(CasterCommand::Fix(fix, at)) => self.gga.set_fix(fix, at),
                Err(TryRecvError::Empty) => return CasterFlow::Continue,
                Err(TryRecvError::Disconnected) => return CasterFlow::Dropped,
            }
        }
    }

    /// Gives the bytes and their messages to the port thread; a port thread that has
    /// ended is forgotten.
    fn hand_over(&mut self, bytes: Vec<u8>, frames: Vec<Rtcm3Frame>) {
        let Some(port) = &self.port else {
            return;
        };
        let corrections = Corrections {
            bytes,
            frames,
            forward: self.forward,
            connection: self.connection,
        };
        if port.send(Command::Corrections(corrections)).is_err() {
            self.port = None;
        }
    }

    /// Cuts the messages out of the bytes of one read, hands them over and tells the
    /// window.
    fn take_bytes(&mut self, bytes: &[u8], now: Instant) {
        self.reader.push(bytes);
        let frames: Vec<Rtcm3Frame> = std::iter::from_fn(|| self.reader.next_frame()).collect();
        self.bytes += bytes.len() as u64;
        let mut data = CasterData {
            bytes: self.bytes,
            reader: self.reader.stats(),
            ..CasterData::default()
        };
        data.reads.push_back((now, bytes.len()));
        data.messages
            .extend(frames.iter().map(|frame| (now, frame.number())));
        for frame in &frames {
            if STATION_MESSAGES.contains(&frame.number()) {
                if let Some(Rtcm3Output::Station(station)) = self.station.decode(frame) {
                    data.station = Some(station);
                }
            } else if let Some(Rtcm3Output::Epoch(epoch)) = self.observations.decode(frame) {
                let satellites = epoch
                    .satellites
                    .iter()
                    .filter(|observed| !observed.signals.is_empty())
                    .map(|observed| observed.satellite)
                    .collect();
                data.satellites = Some(BaseSatellites {
                    satellites,
                    at: now,
                });
            }
        }
        // The port thread first: a slow window delays no corrections.
        self.hand_over(bytes.to_vec(), frames);
        self.sink.send(CasterEvent::Data(Box::new(data)));
    }
}

/// The thread of one caster connection and the ends of its channels.
///
/// Dropping the handle is the disconnect. Nobody joins the thread: it may sit in the
/// lookup of a host name, and it owns no file.
pub(crate) struct CasterHandle {
    commands: Sender<CasterCommand>,
    events: Receiver<CasterEvent>,
}

impl CasterHandle {
    /// Starts the thread, which connects to the caster of `settings`; the caller does
    /// not wait. `time` is the time now in GPST and `repaint` wakes the window.
    pub(crate) fn spawn(
        settings: NtripSettings,
        time: Option<Time>,
        repaint: Box<dyn Fn() + Send>,
    ) -> std::io::Result<CasterHandle> {
        CasterHandle::spawn_with(
            move || NtripClient::connect(&settings, CONNECT_TIMEOUT),
            time,
            repaint,
        )
    }

    /// [`CasterHandle::spawn`] with any way to make the link.
    pub(crate) fn spawn_with<L: ByteLink + 'static>(
        connect: impl FnOnce() -> Result<L, Error> + Send + 'static,
        time: Option<Time>,
        repaint: Box<dyn Fn() + Send>,
    ) -> std::io::Result<CasterHandle> {
        let (commands, command_receiver) = mpsc::channel();
        let (event_sender, events) = mpsc::sync_channel(EVENT_CHANNEL_SIZE);
        std::thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || match connect() {
                Ok(link) => {
                    CasterSession::new(link, command_receiver, event_sender, repaint, time).run();
                }
                Err(error) => {
                    let sink = CasterSink {
                        sender: event_sender,
                        repaint,
                        waiting: VecDeque::new(),
                    };
                    sink.send_last(CasterEvent::Ended {
                        reason: error.to_string(),
                        at: Instant::now(),
                    });
                }
            })?;
        Ok(CasterHandle { commands, events })
    }

    /// Sends a command. Returns `false` when the thread has ended.
    pub(crate) fn send(&self, command: CasterCommand) -> bool {
        self.commands.send(command).is_ok()
    }

    /// Takes the next event, if there is one. Does not block.
    pub(crate) fn try_recv(&self) -> Result<CasterEvent, TryRecvError> {
        self.events.try_recv()
    }

    /// Takes the next event and waits at most `timeout` for it.
    #[cfg(test)]
    pub(crate) fn recv_timeout(
        &self,
        timeout: Duration,
    ) -> Result<CasterEvent, mpsc::RecvTimeoutError> {
        self.events.recv_timeout(timeout)
    }
}

/// The values of the GGA sentence of the newest UBX-NAV-PVT, with the HDOP of
/// UBX-NAV-DOP when that is not stale at `now`. `None` when there is no position, no
/// date and time, or no valid fix of the antenna.
pub(crate) fn gga_fix(live: &LiveData, now: Instant) -> Option<GgaFix> {
    let pvt = &live.pvt.as_ref()?.value;
    let position = pvt.position?;
    if !pvt.gnss_fix_ok {
        return None;
    }
    let status = match receiver_kind(pvt) {
        SolutionKind::Fix => SolutionStatus::Fix,
        SolutionKind::Float => SolutionStatus::Float,
        SolutionKind::Corrected => SolutionStatus::Dgps,
        SolutionKind::Single => SolutionStatus::Single,
        SolutionKind::Other => return None,
    };
    // The time of the epoch, not the UTC fields: their fraction of a second can be
    // negative.
    let utc = receiver_time(pvt)?.gps_to_utc().to_calendar();
    let mut fix = GgaFix::new(
        utc,
        position.lat_deg,
        position.lon_deg,
        position.height_m,
        gga_quality(status),
        usize::from(pvt.num_sv),
    );
    fix.geoid_separation = Some(position.height_m - position.hmsl_m);
    fix.hdop = live
        .dop
        .as_ref()
        .filter(|dop| !dop.is_stale(now))
        .map(|dop| dop.value.hdop);
    Some(fix)
}

/// Says when a GGA sentence goes to the caster.
#[derive(Default)]
pub(crate) struct GgaTimer {
    on: bool,
    /// The newest fix and when its message arrived.
    fix: Option<(GgaFix, Instant)>,
    last_sent: Option<Instant>,
}

impl GgaTimer {
    /// Switches the sending on or off.
    pub(crate) fn set_on(&mut self, on: bool) {
        self.on = on;
    }

    /// Takes a fix whose message arrived at `at`.
    pub(crate) fn set_fix(&mut self, fix: GgaFix, at: Instant) {
        self.fix = Some((fix, at));
    }

    /// The fix to send at `now`, and notes it as sent: the sending is on, the fix is at
    /// most [`STALE_LIMIT`] old and [`GGA_PERIOD`] has passed since the last one.
    pub(crate) fn take_due(&mut self, now: Instant) -> Option<&GgaFix> {
        let (fix, at) = self.fix.as_ref()?;
        let waits = self
            .last_sent
            .is_some_and(|sent| now.saturating_duration_since(sent) < GGA_PERIOD);
        if !self.on || waits || is_stale(*at, now, STALE_LIMIT) {
            return None;
        }
        self.last_sent = Some(now);
        Some(fix)
    }
}

#[cfg(test)]
pub(crate) mod tests;
