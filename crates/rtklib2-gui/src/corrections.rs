//! What the window knows about the corrections of a caster: the fields, the list of
//! mountpoints, the connection, what came from it and what the port thread did with it.
//!
//! One value for each receiver. It stays across the connections of the receiver and of
//! the caster. The position of a base station and the satellites that it observed are
//! kept here, so these types have no `Debug` text.

use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::{Sender, TryRecvError};
use std::time::Instant;

use rtklib2_formats::ntrip::SourceTableEntry;
use rtklib2_formats::rtcm3::{ReaderStats, StationInfo};
use rtklib2_stream::ntrip::{NtripSettings, source_table};

use crate::job::{Job, Polled};
use crate::map::path::on_ellipsoid;
use crate::map::projection::on_ground;
use crate::message::{Counts, LiveData, STALE_LIMIT, is_stale};
use crate::ntrip_session::{
    BaseSatellites, CONNECT_TIMEOUT, CasterCommand, CasterData, CasterEvent, CasterHandle, gga_fix,
};
use crate::panels::shown_text;
use crate::session::{self, Command, EVENT_CHANNEL_SIZE, PortCorrections, PortCounts};

use self::history::StreamHistory;

pub(crate) mod history;
#[cfg(test)]
pub(crate) mod tests;

/// The most characters of the reason of a failure that a view shows (start value,
/// `untested`).
const REASON_CHARS: usize = 200;

/// Name of the thread that reads a list of mountpoints.
const LIST_THREAD_NAME: &str = "rtklib2-ntrip-list";

/// What the status bar says before the reason of the end of a connection.
pub(crate) const ENDED_STATUS: &str = "The corrections ended: ";

/// Said when the thread of a connection ends with no reason.
const THREAD_ENDED_TEXT: &str = "the connection thread ended";

/// The position of a base station in ECEF (m); `None` while no message gave one.
pub(crate) fn station_position(station: &StationInfo) -> Option<[f64; 3]> {
    let position = station.position.into_array();
    let given = position != [0.0; 3] && position.iter().all(|value| value.is_finite());
    given.then_some(position)
}

/// The order of the list is made again when the receiver has moved this far (m).
const ORDER_STEP_M: f64 = 100.0;

/// A row of the list in the order of the view: its place in the table and the
/// distance from the receiver (m), when both have a place.
pub(crate) type Row = (usize, Option<f64>);

/// The distance between two points in ECEF (m), a straight line.
pub(crate) fn distance_m(a: [f64; 3], b: [f64; 3]) -> f64 {
    let apart: [f64; 3] = std::array::from_fn(|i| a[i] - b[i]);
    apart[0].hypot(apart[1]).hypot(apart[2])
}

/// Longitude and latitude of the ECEF point `ecef` in degrees.
pub(crate) fn lon_lat_deg(ecef: [f64; 3]) -> [f64; 2] {
    let place = on_ground(ecef);
    [place.longitude_rad(), place.latitude_rad()].map(f64::to_degrees)
}

/// The point on the ellipsoid below `ecef`.
pub(crate) fn on_ground_below(ecef: [f64; 3]) -> [f64; 3] {
    on_ellipsoid(lon_lat_deg(ecef))
}

/// The place of a station of the list on the ground; `None` without a usable one.
fn place_of(entry: &SourceTableEntry) -> Option<[f64; 3]> {
    let (lat, lon) = (entry.latitude?, entry.longitude?);
    let usable = (-90.0..=90.0).contains(&lat) && (-180.0..=360.0).contains(&lon);
    usable.then(|| on_ellipsoid([lon, lat]))
}

/// The rows of `entries`: the nearest to `receiver` first and those without a place
/// last; without a receiver the order of the table. Both points are taken at height 0.
pub(crate) fn rows_in_order(entries: &[SourceTableEntry], receiver: Option<[f64; 3]>) -> Vec<Row> {
    let receiver = receiver.map(on_ground_below);
    let mut rows: Vec<Row> = entries
        .iter()
        .enumerate()
        .map(|(row, entry)| {
            let away = receiver.zip(place_of(entry));
            (row, away.map(|(from, to)| distance_m(from, to)))
        })
        .collect();
    if receiver.is_some() {
        rows.sort_by(|a, b| {
            let key = |row: &Row| row.1.unwrap_or(f64::INFINITY);
            key(a).total_cmp(&key(b))
        });
    }
    rows
}

/// A text that no `Debug` output and no log may hold.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Secret(pub(crate) String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(hidden)")
    }
}

/// The fields as the user typed them. It holds the user name and the password, so it
/// has no `Debug` text.
pub(crate) struct Form {
    pub(crate) caster: String,
    pub(crate) port: String,
    pub(crate) user: String,
    pub(crate) password: Secret,
    pub(crate) mountpoint: String,
}

impl Default for Form {
    fn default() -> Form {
        Form {
            caster: String::new(),
            port: NtripSettings::new("", "").port.to_string(),
            user: String::new(),
            password: Secret::default(),
            mountpoint: String::new(),
        }
    }
}

impl Form {
    /// The settings of a request to `mountpoint`, or what is wrong with the fields.
    fn settings(&self, mountpoint: &str) -> Result<NtripSettings, String> {
        let caster = self.caster.trim();
        if caster.is_empty() {
            return Err("Enter the caster.".to_owned());
        }
        let port = self
            .port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|&port| port > 0);
        let Some(port) = port else {
            return Err(format!("Wrong port: \"{}\"", self.port));
        };
        let mut settings = NtripSettings::new(caster, mountpoint);
        settings.port = port;
        settings.user.clone_from(&self.user);
        settings.password.clone_from(&self.password.0);
        Ok(settings)
    }
}

/// The list of mountpoints of a caster, or the work that reads it.
#[derive(Default)]
pub(crate) enum Table {
    #[default]
    None,
    Reading(Job<Result<Vec<SourceTableEntry>, String>>),
    Rows(Vec<SourceTableEntry>),
    Failed(String),
}

/// The state of the connection to the caster.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum State {
    #[default]
    Idle,
    Connecting,
    Connected,
    /// Why, as the view shows it.
    Ended(String),
}

/// The second file of the recording of the receiver.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum FileState {
    #[default]
    None,
    Recording {
        path: PathBuf,
        bytes: u64,
    },
    Saved {
        path: PathBuf,
        bytes: u64,
    },
    Failed(String),
}

/// What the port thread wrote for this connection of the caster. The port counts from
/// its own connect, and a receiver can connect again while the caster stays.
#[derive(Default)]
struct Forwarded {
    /// The newest counters of the port.
    latest: PortCounts,
    /// The counters of the port at the connect of the caster.
    base: PortCounts,
    /// Messages written and left out by earlier connections of the port.
    past: (u64, u64),
}

impl Forwarded {
    fn written(&self) -> u64 {
        self.past.0 + self.latest.written.saturating_sub(self.base.written)
    }

    fn left_out(&self) -> u64 {
        self.past.1 + self.latest.left_out.saturating_sub(self.base.left_out)
    }

    fn new_port(&mut self) {
        self.past = (self.written(), self.left_out());
        self.latest = PortCounts::default();
        self.base = PortCounts::default();
    }

    fn new_caster(&mut self) {
        self.base = self.latest;
        self.past = (0, 0);
    }
}

/// What came from the caster in the connection of now, or in the last one.
#[derive(Default)]
pub(crate) struct Received {
    /// When the caster took the request.
    pub(crate) connected_at: Option<Instant>,
    /// When the connection ended; the values stand still from then on.
    pub(crate) ended_at: Option<Instant>,
    /// The bytes and arrivals of the plots.
    pub(crate) history: Option<StreamHistory>,
    pub(crate) counts: Counts<u16>,
    pub(crate) bytes: u64,
    pub(crate) reader: ReaderStats,
    pub(crate) station: Option<StationInfo>,
    pub(crate) satellites: Option<BaseSatellites>,
    pub(crate) last_data: Option<Instant>,
}

impl Received {
    /// The time at which the values are seen at `now`.
    pub(crate) fn seen_at(&self, now: Instant) -> Instant {
        self.ended_at.unwrap_or(now)
    }

    fn take(&mut self, data: CasterData) {
        for (number, older) in data.older {
            self.counts.add_earlier(number, older.count, older.last);
        }
        for (at, number) in data.messages {
            self.counts.record(number, at);
            if let Some(history) = &mut self.history {
                history.add_message(at, number);
            }
        }
        for (at, bytes) in data.reads {
            self.last_data = Some(at);
            if let Some(history) = &mut self.history {
                history.add_bytes(at, bytes);
            }
        }
        self.bytes = data.bytes;
        self.reader = data.reader;
        self.station = data.station.or(self.station.take());
        self.satellites = data.satellites.or(self.satellites.take());
    }
}

/// The corrections of one receiver.
pub(crate) struct Corrections {
    pub(crate) form: Form,
    /// What is wrong with the fields, until the next request.
    pub(crate) input_error: Option<String>,
    pub(crate) table: Table,
    /// The rows of `table` in the order of the view, and the receiver point that
    /// they were ordered for.
    order: Option<(Option<[f64; 3]>, Vec<Row>)>,
    /// The caster and port of `table`.
    table_of: (String, String),
    pub(crate) state: State,
    /// The connection; dropping it disconnects.
    handle: Option<CasterHandle>,
    /// The port thread of the receiver.
    port: Option<Sender<Command>>,
    pub(crate) received: Received,
    /// The box that sends the position of the receiver to the caster.
    gga: bool,
    /// The box that sends the corrections to the receiver.
    forward: bool,
    /// The box of the base station on the map.
    pub(crate) show_base: bool,
    /// The plots show the longer time.
    pub(crate) long_range: bool,
    /// When the last GGA sentence went out.
    pub(crate) gga_sent: Option<Instant>,
    /// The arrival time of the newest fix that the thread has.
    fix_sent: Option<Instant>,
    forwarded: Forwarded,
    pub(crate) file: FileState,
}

impl Default for Corrections {
    fn default() -> Corrections {
        Corrections {
            form: Form::default(),
            input_error: None,
            table: Table::None,
            order: None,
            table_of: Default::default(),
            state: State::Idle,
            handle: None,
            port: None,
            received: Received::default(),
            gga: false,
            forward: false,
            show_base: true,
            long_range: false,
            gga_sent: None,
            fix_sent: None,
            forwarded: Forwarded::default(),
            file: FileState::None,
        }
    }
}

impl Corrections {
    /// The place of the base station in ECEF (m), once a message gave it.
    pub(crate) fn base(&self) -> Option<[f64; 3]> {
        self.received.station.as_ref().and_then(station_position)
    }

    /// A connection to the caster exists, or is being made.
    pub(crate) fn is_open(&self) -> bool {
        self.handle.is_some()
    }

    /// The fields cannot change now.
    pub(crate) fn is_busy(&self) -> bool {
        self.is_open() || matches!(self.table, Table::Reading(_))
    }

    /// The window must be painted again without input: a thread works, or a value is
    /// not grey yet.
    pub(crate) fn wants_repaint(&self, now: Instant) -> bool {
        let fresh = self.received.last_data;
        self.is_busy() || fresh.is_some_and(|at| !is_stale(at, now, STALE_LIMIT))
    }

    /// Reads the list of mountpoints of the caster.
    pub(crate) fn get_list(&mut self, wake: impl FnOnce() + Send + 'static) {
        if self.is_busy() {
            return;
        }
        match self.form.settings("") {
            Ok(settings) => {
                let work = move || {
                    source_table(&settings, CONNECT_TIMEOUT).map_err(|error| error.to_string())
                };
                self.read_list(Job::start(LIST_THREAD_NAME, move |_| work(), wake));
            }
            Err(text) => self.input_error = Some(text),
        }
    }

    /// Takes the work that reads the list.
    pub(crate) fn read_list(&mut self, job: Job<Result<Vec<SourceTableEntry>, String>>) {
        self.input_error = None;
        self.order = None;
        self.table_of = (self.form.caster.clone(), self.form.port.clone());
        self.table = Table::Reading(job);
    }

    /// Forgets the list of another caster or port.
    pub(crate) fn follow_form(&mut self) {
        if self.table_of != (self.form.caster.clone(), self.form.port.clone()) {
            self.table = Table::None;
        }
    }

    /// The rows of the list in the order of the view, for the receiver at `receiver`.
    /// Empty without a list.
    pub(crate) fn rows(&mut self, receiver: Option<[f64; 3]>) -> &[Row] {
        let Table::Rows(entries) = &self.table else {
            return &[];
        };
        let moved = |from: &Option<[f64; 3]>| match (from, receiver) {
            (Some(from), Some(to)) => distance_m(*from, to) > ORDER_STEP_M,
            (None, None) => false,
            _ => true,
        };
        if self.order.as_ref().is_none_or(|(from, _)| moved(from)) {
            self.order = Some((receiver, rows_in_order(entries, receiver)));
        }
        self.order.as_ref().map_or(&[], |(_, rows)| rows)
    }

    /// Sets the mountpoint of `row` of the list, and whether its station wants the
    /// position.
    pub(crate) fn pick(&mut self, row: usize) {
        let Table::Rows(rows) = &self.table else {
            return;
        };
        let Some(entry) = rows.get(row) else {
            return;
        };
        let wants = entry.nmea == Some(1);
        self.form.mountpoint.clone_from(&entry.mountpoint);
        self.set_gga(wants);
    }

    /// Connects to the mountpoint of the fields. `time` is the time now in GPST and
    /// `wake` wakes the window.
    pub(crate) fn connect(
        &mut self,
        time: Option<rtklib2_core::time::Time>,
        wake: Box<dyn Fn() + Send>,
    ) {
        if self.is_busy() {
            return;
        }
        if self.form.mountpoint.is_empty() {
            let text = "Enter a mountpoint, or pick one from the list.";
            self.input_error = Some(text.to_owned());
            return;
        }
        let settings = match self.form.settings(&self.form.mountpoint) {
            Ok(settings) => settings,
            Err(text) => {
                self.input_error = Some(text);
                return;
            }
        };
        match CasterHandle::spawn(settings, time, wake) {
            Ok(handle) => self.open(handle),
            Err(error) => self.state = State::Ended(reason_text(&error.to_string())),
        }
    }

    /// Takes the thread of a new connection. Nothing of the one before stays.
    pub(crate) fn open(&mut self, handle: CasterHandle) {
        self.input_error = None;
        self.received = Received::default();
        self.gga_sent = None;
        self.fix_sent = None;
        self.forwarded.new_caster();
        self.state = State::Connecting;
        handle.send(CasterCommand::Port(self.port.clone()));
        handle.send(CasterCommand::Forward(self.forward));
        handle.send(CasterCommand::Gga(self.gga));
        self.handle = Some(handle);
    }

    /// The **Disconnect** of the user at `now`; it also ends the reading of the list.
    pub(crate) fn disconnect(&mut self, now: Instant) {
        if matches!(self.table, Table::Reading(_)) {
            self.table = Table::None;
        }
        if self.handle.take().is_some() {
            self.stop(now);
            self.state = State::Idle;
        }
    }

    fn stop(&mut self, at: Instant) {
        self.received.ended_at = Some(at);
        if let Some(history) = &mut self.received.history {
            history.stop(at);
        }
    }

    pub(crate) fn gga(&self) -> bool {
        self.gga
    }

    pub(crate) fn set_gga(&mut self, on: bool) {
        self.gga = on;
        // The newest fix goes again, so that a sentence leaves at once.
        self.fix_sent = None;
        self.send(CasterCommand::Gga(on));
    }

    pub(crate) fn forward(&self) -> bool {
        self.forward
    }

    pub(crate) fn set_forward(&mut self, on: bool) {
        self.forward = on;
        self.send(CasterCommand::Forward(on));
        // Straight to the port thread too: its queue can still hold messages after
        // the caster is gone.
        if !on && let Some(port) = &self.port {
            let off = session::Corrections {
                bytes: Vec::new(),
                frames: Vec::new(),
                forward: false,
                connection: 0,
            };
            // A port thread that has ended has no queue any more.
            let _ = port.send(Command::Corrections(off));
        }
    }

    fn send(&self, command: CasterCommand) {
        if let Some(handle) = &self.handle {
            handle.send(command);
        }
    }

    /// The receiver has a new connection with the port thread `port`, or none.
    pub(crate) fn set_port(&mut self, port: Option<Sender<Command>>) {
        if port.is_some() {
            self.forwarded.new_port();
        } else {
            self.forwarded.latest.waiting = 0;
            if matches!(self.file, FileState::Recording { .. }) {
                self.file = FileState::None;
            }
        }
        self.port.clone_from(&port);
        self.send(CasterCommand::Port(port));
    }

    pub(crate) fn has_port(&self) -> bool {
        self.port.is_some()
    }

    /// Messages written to the receiver, waiting and left out, of this connection of
    /// the caster.
    pub(crate) fn forwarded(&self) -> (u64, u64, u64) {
        let waiting = self.forwarded.latest.waiting;
        (self.forwarded.written(), waiting, self.forwarded.left_out())
    }

    /// Takes what the port thread tells about the corrections.
    pub(crate) fn port_event(&mut self, event: &PortCorrections) {
        match event {
            PortCorrections::FileStarted(path) => {
                self.file = FileState::Recording {
                    path: path.clone(),
                    bytes: 0,
                };
            }
            PortCorrections::FileStopped { path, bytes } => {
                self.file = FileState::Saved {
                    path: path.clone(),
                    bytes: *bytes,
                };
            }
            PortCorrections::FileFailed(text) => {
                let text = format!("{text}. The recording of the receiver goes on.");
                self.file = FileState::Failed(text);
            }
            PortCorrections::Counts(counts) => {
                self.forwarded.latest = *counts;
                // The port tells 0 after it has closed the file.
                if let FileState::Recording { bytes, .. } = &mut self.file
                    && counts.file_bytes > 0
                {
                    *bytes = counts.file_bytes;
                }
            }
        }
    }

    /// Hands the newest fix of the receiver to the thread of the caster, while the
    /// position is sent.
    pub(crate) fn follow_fix(&mut self, live: &LiveData, now: Instant) {
        let Some(at) = live.pvt.as_ref().map(|pvt| pvt.at) else {
            return;
        };
        if !self.gga || self.state != State::Connected || self.fix_sent == Some(at) {
            return;
        }
        if let Some(fix) = gga_fix(live, now) {
            self.fix_sent = Some(at);
            self.send(CasterCommand::Fix(fix, at));
        }
    }

    /// Takes what the threads have to give. Returns the text for the status bar when
    /// the connection ended with a reason.
    pub(crate) fn poll(&mut self, now: Instant) -> Option<String> {
        self.poll_list();
        let mut ended = None;
        for _ in 0..EVENT_CHANNEL_SIZE {
            let Some(handle) = &self.handle else {
                break;
            };
            match handle.try_recv() {
                Ok(event) => ended = self.take(event).or(ended),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    ended = Some(self.end(THREAD_ENDED_TEXT, now));
                }
            }
        }
        ended
    }

    fn poll_list(&mut self) {
        let Table::Reading(job) = &mut self.table else {
            return;
        };
        self.order = None;
        self.table = match job.poll() {
            Polled::Running => return,
            Polled::Done(Ok(rows)) => Table::Rows(rows),
            Polled::Done(Err(reason)) => {
                Table::Failed(format!("No list: {}", reason_text(&reason)))
            }
            Polled::Failed => Table::Failed("No list: the work ended.".to_owned()),
        };
    }

    /// Takes one event of the thread of the caster.
    pub(crate) fn take(&mut self, event: CasterEvent) -> Option<String> {
        match event {
            CasterEvent::Connected(at) => {
                self.state = State::Connected;
                self.received.connected_at = Some(at);
                self.received.history = Some(StreamHistory::new(at));
            }
            CasterEvent::Data(data) => self.received.take(*data),
            CasterEvent::GgaSent(at) => self.gga_sent = Some(at),
            CasterEvent::Ended { reason, at } => return Some(self.end(&reason, at)),
        }
        None
    }

    fn end(&mut self, reason: &str, at: Instant) -> String {
        self.handle = None;
        self.stop(at);
        let reason = reason_text(reason);
        let status = format!("{ENDED_STATUS}{reason}");
        self.state = State::Ended(reason);
        status
    }
}

/// The reason of a failure as a view shows it: it can hold text of the caster.
fn reason_text(reason: &str) -> String {
    shown_text(reason, REASON_CHARS)
}
