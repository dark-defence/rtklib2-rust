//! The live rtklib2 SPP solution of the program. The names `Spp...` mean the live
//! position of rtklib2, by either method: single point or RTK.
//!
//! The I/O thread gives each UBX frame also to a [`SppFeed`], which holds one
//! `UbxSppSession` of `rtklib2-stream` or the RTK session of [`crate::live_rtk`]. The
//! feed collects what the session says and the thread sends it to the window as one
//! [`SppUpdate`] for each read. The window keeps the newest epoch and pairs each
//! solution with the UBX-NAV-PVT of the same epoch ([`SppModel`]), so that the panel can
//! show the difference of the two.
//!
//! The file holds:
//!
//! - [`SppRun`], [`spp_options`], [`WEIGHT_SNR_ERROR`] and [`spp_outputs_request`];
//! - [`SppFeed`], [`SppUpdate`] and [`StoreSummary`]: the part of the I/O thread;
//! - [`SppSwitch`] and [`SwitchStep`]: the check boxes of the view and what they cause;
//! - [`SppModel`]: what the window knows about the live solution, and in [`SppState`]
//!   where it stands.
//!
//! Receiver rule. The only frame that the SPP switch can cause is the UBX-CFG-VALSET
//! that turns on RXM-RAWX and RXM-SFRBX on USB, in the RAM layer only. It is the request
//! [`spp_outputs_request`]; [`crate::session::request_frame`] makes its frame.
//! `UbxSppSession` has no output. Switching SPP off writes nothing, and a change of the
//! signal strength weight causes no frame.
//!
//! Privacy rule. The positions that this module handles are live data: nothing here
//! prints or logs a value, and no value goes into the status text.

use std::collections::{BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use rtklib2_core::Error;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::{LiveNavigationError, Navigation};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::spp::{Solution, SolutionStatus, SppOptions};
use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::Rtcm3Frame;
use rtklib2_formats::ubx::Frame;
use rtklib2_formats::ubx::nav::FixType;
use rtklib2_stream::session::{SessionEvent, SessionStats, UbxSppSession};

use crate::compare::{Difference, difference};
use crate::history::{GeoPoint, SHORTEST_MEASUREMENT_PERIOD};
use crate::live_rtk::{BaseFacts, RtkEngine, rtk_options};
use crate::message::{LiveData, STALE_LIMIT, is_stale};
use crate::session::{MessageSet, Request};
use crate::track::{SolutionKind, receiver_kind};

/// The longest time without a copy of the broadcast records in an update. The window
/// drops updates while it does not run, so a record that it missed comes again.
const RECORDS_PERIOD: Duration = Duration::from_secs(60);

/// The most NAV-PVT fixes that wait for a solution (start value, `untested`).
pub(crate) const FIX_BUFFER: usize = 16;

/// The most solutions that wait for a NAV-PVT fix (start value, `untested`).
pub(crate) const OPEN_BUFFER: usize = 16;

/// The largest time difference of a solution and a fix that make a pair: half of the
/// shortest period of the measurements (25 ms, UBX-22008968 R01, 6.9.18), so that a fix
/// of another epoch is never nearer than the fix of the same epoch. That the real offset
/// on a receiver is below it is `untested`. Half of 25000 us is 12500 us.
pub(crate) const PAIR_GAP: Duration =
    Duration::from_micros((SHORTEST_MEASUREMENT_PERIOD.as_micros() / 2) as u64);

/// How a run computes the position of rtklib2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    /// The single point solution of this receiver.
    Single {
        /// The weight by signal strength is on.
        weighted: bool,
    },
    /// RTK with the base data of a caster.
    Rtk,
}

/// A run of rtklib2: a number and the method. Each start and each change of the method
/// has a new number, so that the window can drop an event of an earlier run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SppRun {
    number: u32,
    method: Method,
}

impl SppRun {
    /// The method of the run.
    pub(crate) fn method(self) -> Method {
        self.method
    }

    /// True when both runs use the same kind of session.
    fn same_kind(self, other: SppRun) -> bool {
        (self.method == Method::Rtk) == (other.method == Method::Rtk)
    }

    /// True when the run weights by signal strength.
    pub(crate) fn is_weighted(self) -> bool {
        self.method == Method::Single { weighted: true }
    }

    /// A run with this number and no signal strength weight, for tests.
    #[cfg(test)]
    pub(crate) fn test(number: u32) -> SppRun {
        SppRun::test_with(number, false)
    }

    /// An RTK run with this number, for tests.
    #[cfg(test)]
    pub(crate) fn test_rtk(number: u32) -> SppRun {
        let method = Method::Rtk;
        SppRun { number, method }
    }

    /// A run with this number and this weight, for tests.
    #[cfg(test)]
    pub(crate) fn test_with(number: u32, weighted: bool) -> SppRun {
        let method = Method::Single { weighted };
        SppRun { number, method }
    }
}

/// The signal strength term of the weight when it is on: `SppOptions::snr_error` in m,
/// the option `stats-errsnr` of RTKLIB-EX. The default of the library is 0 (off).
pub(crate) const WEIGHT_SNR_ERROR: f64 = 0.01;

/// The state of the signal strength weight when the program starts: on. RTKLIB-EX and the
/// library have the term off by default.
pub(crate) const WEIGHT_AT_START: bool = true;

/// The systems of the live SPP, in the order of `System`: the five systems of the option
/// `-sys G,R,E,J,C` of `rnx2rtkp -p 0`.
const LIVE_SYSTEMS: [System; 5] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
];

/// The options of the live SPP: the defaults of the library with the five systems of
/// `LIVE_SYSTEMS` and, when `weighted`, `snr_error` of [`WEIGHT_SNR_ERROR`]. The user
/// chooses one of these two fixed lists, each checked by a stored run of RTKLIB-EX. The
/// elevation mask of 15 degrees and RAIM off stay as the library gives them.
///
/// A system without records does not block the others. In RTKLIB-EX the position of a
/// satellite without a record stays 0; the clock lookup finds no record, so there is no
/// broadcast clock and the position step goes on. The residual step skips the satellite
/// (its distance gives -1), and a clock group without a used satellite only gets a
/// constraint row. The library does the same; the test
/// `a_system_without_ephemerides_does_not_block_the_others` checks it.
pub(crate) fn spp_options(weighted: bool) -> SppOptions {
    let mut options = SppOptions::default();
    options.systems = LIVE_SYSTEMS.to_vec();
    if weighted {
        options.snr_error = WEIGHT_SNR_ERROR;
    }
    options
}

/// The one request that the SPP code makes: the RAM-only VALSET that turns on RXM-RAWX
/// and RXM-SFRBX on USB (the receiver rule in the module documentation).
pub(crate) fn spp_outputs_request() -> Request {
    Request::MessagesOn(MessageSet::Raw)
}

/// The navigation data that the session holds, as the panel shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StoreSummary {
    /// For each system with a record: the number of different satellites that have a
    /// record. In the order of `System`.
    pub(crate) systems: Vec<(System, usize)>,
    /// The Klobuchar parameters are known.
    pub(crate) klobuchar: bool,
}

impl StoreSummary {
    /// The summary of the store of a session.
    fn of(navigation: &Navigation) -> StoreSummary {
        let mut satellites: BTreeSet<Satellite> = BTreeSet::new();
        satellites.extend(navigation.ephemerides().iter().map(|e| e.satellite));
        satellites.extend(navigation.glonass_ephemerides().iter().map(|e| e.satellite));
        let mut systems: Vec<(System, usize)> = Vec::new();
        // The set is sorted by system first, so equal systems are next to each other.
        for satellite in satellites {
            let system = satellite.system();
            match systems.last_mut() {
                Some((last, count)) if *last == system => *count += 1,
                _ => systems.push((system, 1)),
            }
        }
        StoreSummary {
            systems,
            klobuchar: navigation.klobuchar().is_some(),
        }
    }

    /// The number of satellites of `system` that have a record.
    pub(crate) fn count(&self, system: System) -> usize {
        self.systems
            .iter()
            .find(|(s, _)| *s == system)
            .map_or(0, |(_, count)| *count)
    }
}

/// A copy of the broadcast records of the session. `Debug` prints only how many records
/// it holds: the satellites and times of records say roughly where a receiver is.
#[derive(Clone, PartialEq)]
pub(crate) struct RecordsCopy(pub(crate) Box<Navigation>);

impl std::fmt::Debug for RecordsCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let records = self.0.ephemerides().len()
            + self.0.glonass_ephemerides().len()
            + self.0.sbas_ephemerides().len();
        write!(f, "RecordsCopy({records} records)")
    }
}

/// What the I/O thread tells the window about the SPP session after one read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SppUpdate {
    /// The run that made it.
    pub(crate) run: SppRun,
    /// The events of the session, as the library gave them, in order.
    pub(crate) events: Vec<SessionEvent>,
    /// The store after the events.
    pub(crate) store: StoreSummary,
    /// The counters of the session. The field `reader` is zero: the feed cuts the frames
    /// itself and uses `push_frame`.
    pub(crate) stats: SessionStats,
    /// What is known of the base; `None` for a single point run.
    pub(crate) base: Option<BaseFacts>,
    /// When the bytes of this update arrived.
    pub(crate) arrived: Instant,
    /// A copy of the broadcast records of the session: in the first update, after a new
    /// record and once in [`RECORDS_PERIOD`].
    pub(crate) records: Option<RecordsCopy>,
}

impl SppUpdate {
    /// A terminal update must survive a full event channel.
    pub(crate) fn is_terminal(&self) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, SessionEvent::Stopped { .. }))
    }
}

/// The session of the method of a run.
#[derive(Clone)]
enum Engine {
    Single(Box<UbxSppSession>),
    Rtk(Box<RtkEngine>),
}

impl Engine {
    fn new(method: Method) -> Engine {
        match method {
            Method::Single { weighted } => {
                Engine::Single(Box::new(UbxSppSession::new(spp_options(weighted))))
            }
            Method::Rtk => Engine::Rtk(Box::new(RtkEngine::new())),
        }
    }

    fn stats(&self) -> SessionStats {
        match self {
            Engine::Single(session) => session.stats(),
            Engine::Rtk(engine) => engine.stats(),
        }
    }

    fn base(&self) -> Option<BaseFacts> {
        match self {
            Engine::Single(_) => None,
            Engine::Rtk(engine) => Some(engine.facts()),
        }
    }

    fn navigation(&self) -> &Navigation {
        match self {
            Engine::Single(session) => session.navigation(),
            Engine::Rtk(engine) => engine.navigation(),
        }
    }
}

/// The session of the I/O thread and the events that it has not sent yet.
#[derive(Clone)]
pub(crate) struct SppFeed {
    run: SppRun,
    engine: Engine,
    events: Vec<SessionEvent>,
    /// The counters of the last update that was taken.
    last_stats: SessionStats,
    /// The facts of the base of the last update that was taken.
    last_base: Option<BaseFacts>,
    /// When the last copy of the records went into an update.
    copied: Option<Instant>,
    /// A record came, and its event went before a copy was made.
    record_dropped: bool,
    #[cfg(test)]
    stopped_by_test: bool,
}

impl SppFeed {
    /// A feed with a new session and an empty store.
    pub(crate) fn new(run: SppRun) -> SppFeed {
        let engine = Engine::new(run.method());
        SppFeed {
            run,
            last_base: engine.base(),
            engine,
            events: Vec::new(),
            last_stats: SessionStats::default(),
            copied: None,
            record_dropped: false,
            #[cfg(test)]
            stopped_by_test: false,
        }
    }

    /// True when the feed can go on as `run`: its session is of the same kind.
    pub(crate) fn keeps(&self, run: SppRun) -> bool {
        self.run.same_kind(run)
    }

    /// Goes on as `run`, of the same kind: the next epochs use its options. The
    /// navigation data stays; events that were not taken go.
    pub(crate) fn change(&mut self, run: SppRun) {
        self.run = run;
        self.record_dropped |= self.has_record_event();
        self.events.clear();
        // An RTK run has no option that can change.
        if let Engine::Single(session) = &mut self.engine {
            session.set_options(spp_options(run.is_weighted()));
        }
    }

    /// True when an event that was not taken tells of a new record.
    fn has_record_event(&self) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, SessionEvent::Ephemeris { .. }))
    }

    /// True when the calculation of the session has stopped.
    pub(crate) fn is_stopped(&self) -> bool {
        #[cfg(test)]
        if self.stopped_by_test {
            return true;
        }
        match &self.engine {
            Engine::Single(session) => session.stopped().is_some(),
            Engine::Rtk(engine) => engine.is_stopped(),
        }
    }

    /// The single point session, for tests.
    #[cfg(test)]
    pub(crate) fn session(&self) -> &UbxSppSession {
        match &self.engine {
            Engine::Single(session) => session,
            Engine::Rtk(_) => panic!("an RTK feed"),
        }
    }

    /// Makes [`SppFeed::is_stopped`] true, for tests. The stop of the session itself is
    /// checked by the tests of `rtklib2-stream`.
    #[cfg(test)]
    pub(crate) fn stop_for_test(&mut self) {
        self.stopped_by_test = true;
    }

    /// Gives one frame to the session. The session does no input or output.
    pub(crate) fn push_frame(&mut self, frame: &Frame) {
        match &mut self.engine {
            Engine::Single(session) => session.push_frame(frame, &mut self.events),
            Engine::Rtk(engine) => engine.push_rover(frame, &mut self.events),
        }
    }

    /// Gives the messages of the caster connection `connection` to the RTK session. A
    /// single point feed takes no base data.
    pub(crate) fn push_base(&mut self, connection: u32, frames: &[Rtcm3Frame]) {
        if let Engine::Rtk(engine) = &mut self.engine {
            engine.push_base(connection, frames, &mut self.events);
        }
    }

    /// The update of the frames since the last call, or `None` when they gave no event
    /// and no counter or fact of the base changed. `arrived` is the time of the read.
    pub(crate) fn take_update(&mut self, arrived: Instant) -> Option<SppUpdate> {
        let stats = self.engine.stats();
        let base = self.engine.base();
        if self.events.is_empty() && stats == self.last_stats && base == self.last_base {
            return None;
        }
        self.last_stats = stats;
        self.last_base = base;
        let records = (self.record_dropped
            || self.has_record_event()
            || self
                .copied
                .is_none_or(|at| arrived.saturating_duration_since(at) >= RECORDS_PERIOD))
        .then(|| {
            self.copied = Some(arrived);
            self.record_dropped = false;
            RecordsCopy(Box::new(self.engine.navigation().clone()))
        });
        Some(SppUpdate {
            run: self.run,
            events: std::mem::take(&mut self.events),
            store: StoreSummary::of(self.engine.navigation()),
            stats,
            base,
            arrived,
            records,
        })
    }
}

/// One thing that the program does after a change of the switch or a connect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SwitchStep {
    /// Start the SPP session of the I/O thread and the model with this run.
    Start(SppRun),
    /// Stop the SPP session and the model.
    Stop,
    /// The options changed: the session goes on as this run, and the model starts with it.
    Change(SppRun),
    /// Queue [`spp_outputs_request`].
    RawOutputsOn,
}

/// The check boxes of the view: their states and the runs that they gave. The states stay
/// across connections.
#[derive(Clone, Debug)]
pub(crate) struct SppSwitch {
    on: bool,
    /// RTK is chosen. The weight box keeps its state while it is.
    rtk: bool,
    weighted: bool,
    last_run: u32,
}

impl SppSwitch {
    /// The switch is off; the weight is as [`WEIGHT_AT_START`] says.
    pub(crate) fn new() -> SppSwitch {
        SppSwitch {
            on: false,
            rtk: false,
            weighted: WEIGHT_AT_START,
            last_run: 0,
        }
    }

    /// The method that the boxes give the next run.
    pub(crate) fn method(&self) -> Method {
        if self.rtk {
            Method::Rtk
        } else {
            Method::Single {
                weighted: self.weighted,
            }
        }
    }

    /// True when RTK is chosen.
    pub(crate) fn is_rtk(&self) -> bool {
        self.rtk
    }

    /// True when the box of the weight by signal strength is on.
    pub(crate) fn is_weighted(&self) -> bool {
        self.weighted
    }

    /// True when the switch is on.
    pub(crate) fn is_on(&self) -> bool {
        self.on
    }

    /// The next run. The number grows with each start; it would wrap only after 2^32
    /// starts.
    fn next_run(&mut self) -> SppRun {
        self.last_run = self.last_run.wrapping_add(1);
        SppRun {
            number: self.last_run,
            method: self.method(),
        }
    }

    /// The user chooses RTK (`rtk`) or single point. With the switch on and a port open
    /// a new run starts. No request goes to the receiver.
    pub(crate) fn set_method(&mut self, rtk: bool, has_session: bool) -> Vec<SwitchStep> {
        if rtk == self.rtk {
            return Vec::new();
        }
        self.rtk = rtk;
        self.change_steps(has_session)
    }

    /// The user sets the weight by signal strength to `on`. With the switch on, single
    /// point chosen and a port open the running session gets the new options. With RTK
    /// only the value is kept. No request goes to the receiver.
    pub(crate) fn set_weight(&mut self, on: bool, has_session: bool) -> Vec<SwitchStep> {
        if on == self.weighted {
            return Vec::new();
        }
        self.weighted = on;
        if self.rtk {
            return Vec::new();
        }
        self.change_steps(has_session)
    }

    /// The step of a change of the options while a run exists.
    fn change_steps(&mut self, has_session: bool) -> Vec<SwitchStep> {
        if self.on && has_session {
            vec![SwitchStep::Change(self.next_run())]
        } else {
            Vec::new()
        }
    }

    /// The steps of the start: the run and the raw message outputs.
    fn start_steps(&mut self) -> Vec<SwitchStep> {
        vec![SwitchStep::Start(self.next_run()), SwitchStep::RawOutputsOn]
    }

    /// The user sets the switch to `on`; `has_session` tells whether a port is open.
    /// Without a session nothing starts now: [`SppSwitch::on_connect`] does it.
    pub(crate) fn set(&mut self, on: bool, has_session: bool) -> Vec<SwitchStep> {
        if on == self.on {
            return Vec::new();
        }
        self.on = on;
        if !has_session {
            return Vec::new();
        }
        if on {
            self.start_steps()
        } else {
            vec![SwitchStep::Stop]
        }
    }

    /// A session was opened: with the switch on, start again.
    pub(crate) fn on_connect(&mut self) -> Vec<SwitchStep> {
        if self.on {
            self.start_steps()
        } else {
            Vec::new()
        }
    }
}

/// A NAV-PVT fix that waits for a solution.
#[derive(Clone, Copy, Debug)]
struct StoredFix {
    itow_ms: u32,
    fix_type: FixType,
    kind: SolutionKind,
    point: GeoPoint,
    arrived: Instant,
}

/// A solution that waits for a fix.
#[derive(Clone, Copy, Debug)]
struct OpenSolution {
    seq: u64,
    time: Time,
    position: EcefPosition,
    arrived: Instant,
}

/// The seconds from the fix to the solution: the time of the solution minus the time of
/// the fix. The fix has a time of week only, so its week is the one of the solution and
/// then `adjust_week` moves it by one week when that is nearer. `None` when
/// the time of week of the fix is not valid.
fn fix_dt(solution_time: Time, itow_ms: u32) -> Option<f64> {
    let (week, _) = solution_time.to_gps_week();
    let tow = Duration::from_millis(u64::from(itow_ms)).as_secs_f64();
    let fix_time = Time::from_gps_week(week, tow)
        .ok()?
        .adjust_week(solution_time);
    Some(solution_time - fix_time)
}

/// A pair of a solution and a fix, as the panel shows it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PairView {
    /// The fix type of the NAV-PVT.
    pub(crate) fix_type: FixType,
    /// The kind of the receiver's solution: fix, float, with corrections or other.
    pub(crate) kind: SolutionKind,
    /// The position of the NAV-PVT.
    pub(crate) receiver: GeoPoint,
    /// The time of the solution minus the time of the fix, in s.
    pub(crate) dt_s: f64,
    /// The solution minus the receiver.
    pub(crate) difference: Difference,
}

/// The newest epoch of the run.
#[derive(Clone, Debug)]
pub(crate) struct Newest {
    seq: u64,
    /// The time of the epoch (the receiver time of the RAWX message).
    pub(crate) time: Time,
    /// The solution, or the reason why there is none.
    pub(crate) result: Result<Solution, Error>,
    /// When the bytes of the epoch arrived.
    pub(crate) arrived: Instant,
    /// The pair of the solution; `None` while no fix is within the gap, and for an error.
    pub(crate) pair: Option<PairView>,
}

/// The counts of the epochs of the run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EpochCounts {
    /// Epochs with a solution.
    pub(crate) with_solution: u64,
    /// Those of them whose solution is a fix.
    pub(crate) fixed: u64,
    /// Epochs without a solution.
    pub(crate) without_solution: u64,
    /// Solutions that have a pair.
    pub(crate) paired: u64,
}

/// A new pair: the sample for the history of the differences.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NewPair {
    /// The later arrival time of the two messages.
    pub(crate) at: Instant,
    /// The difference of the pair.
    pub(crate) difference: Difference,
}

/// Where the live solution stands: what it waits for, or what it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SppState {
    /// The switch is off.
    Off,
    /// A fatal error stopped the calculation of the run.
    Stopped,
    /// No port is open, or no run exists.
    NotStarted,
    /// The run has no epoch yet.
    WaitsForMeasurements,
    /// The newest epoch has a solution.
    Solution,
    /// RTK: the newest epoch had no base data.
    WaitsForBase,
    /// RTK: the newest epoch had no position of the base.
    WaitsForBasePosition,
    /// RTK: the newest epoch had base data too old to use.
    BaseTooOld,
    /// The newest epoch has no solution and no orbit of a used system is known.
    WaitsForOrbits,
    /// RTK: orbits are known, and the rover and the base data gave no solution.
    NoBaseSolution,
    /// The newest epoch has no solution though orbits are known.
    NoSolution,
}

/// What the window knows about the live solution.
#[derive(Clone)]
pub(crate) struct SppModel {
    /// The current run; `None` while the switch is off.
    run: Option<SppRun>,
    stopped: Option<LiveNavigationError>,
    store: StoreSummary,
    stats: Option<SessionStats>,
    base: Option<BaseFacts>,
    newest: Option<Newest>,
    counts: EpochCounts,
    /// The last [`FIX_BUFFER`] fixes, in order of arrival.
    fixes: VecDeque<StoredFix>,
    /// The last [`OPEN_BUFFER`] solutions without a pair.
    open: VecDeque<OpenSolution>,
    /// The `iTOW` of the last fix that was stored.
    last_itow: Option<u32>,
    next_seq: u64,
}

impl SppModel {
    /// A model that is stopped and holds nothing.
    pub(crate) fn new() -> SppModel {
        SppModel {
            run: None,
            stopped: None,
            store: StoreSummary::default(),
            stats: None,
            base: None,
            newest: None,
            counts: EpochCounts::default(),
            fixes: VecDeque::new(),
            open: VecDeque::new(),
            last_itow: None,
            next_seq: 0,
        }
    }

    /// Starts `run`: the data of an earlier run goes.
    pub(crate) fn start(&mut self, run: SppRun) {
        *self = SppModel::new();
        self.run = Some(run);
    }

    /// Stops: the model holds nothing and takes no update.
    pub(crate) fn stop(&mut self) {
        *self = SppModel::new();
    }

    /// The current run.
    pub(crate) fn run(&self) -> Option<SppRun> {
        self.run
    }

    /// Fatal calculation error of this run. Off and on starts a fresh run.
    pub(crate) fn stopped(&self) -> Option<LiveNavigationError> {
        self.stopped
    }

    /// The store as the newest update gave it.
    pub(crate) fn store(&self) -> &StoreSummary {
        &self.store
    }

    /// The counters of the session.
    pub(crate) fn stats(&self) -> Option<SessionStats> {
        self.stats
    }

    /// What is known of the base; `None` for a single point run.
    pub(crate) fn base(&self) -> Option<BaseFacts> {
        self.base
    }

    /// The number of satellites of the systems of the method that have an orbit.
    pub(crate) fn orbits(&self) -> usize {
        let count = |systems: &[System]| systems.iter().map(|&s| self.store.count(s)).sum();
        match self.run.map(SppRun::method) {
            Some(Method::Rtk) => count(&rtk_options().rtk.systems),
            _ => count(&LIVE_SYSTEMS),
        }
    }

    /// Where the solution stands with the switch `switch_on` and a port open
    /// (`connected`). The first line that fits wins, in the order of [`SppState`].
    pub(crate) fn state(&self, switch_on: bool, connected: bool) -> SppState {
        if !switch_on {
            return SppState::Off;
        }
        if self.stopped.is_some() {
            return SppState::Stopped;
        }
        if !connected || self.run.is_none() {
            return SppState::NotStarted;
        }
        match &self.newest {
            None => SppState::WaitsForMeasurements,
            Some(Newest { result: Ok(_), .. }) => SppState::Solution,
            // Only an RTK session gives the errors of the base. This is the one place
            // that says which cause the view and the list show.
            Some(Newest {
                result: Err(Error::NoBaseObservations),
                ..
            }) => SppState::WaitsForBase,
            Some(Newest {
                result: Err(Error::BasePositionUnknown),
                ..
            }) => SppState::WaitsForBasePosition,
            Some(Newest {
                result: Err(Error::AgeOfDifferential { .. }),
                ..
            }) => SppState::BaseTooOld,
            Some(_) if self.orbits() == 0 => SppState::WaitsForOrbits,
            Some(Newest {
                result: Err(Error::NoCommonSatellites | Error::TooFewDoubleDifferences { .. }),
                ..
            }) => SppState::NoBaseSolution,
            Some(_) => SppState::NoSolution,
        }
    }

    /// The newest epoch.
    pub(crate) fn newest(&self) -> Option<&Newest> {
        self.newest.as_ref()
    }

    /// The counts of the epochs.
    pub(crate) fn counts(&self) -> EpochCounts {
        self.counts
    }

    /// True when the newest epoch is older than the stale limit at `now`. Without an
    /// epoch nothing is grey.
    pub(crate) fn is_grey(&self, now: Instant) -> bool {
        self.newest
            .as_ref()
            .is_some_and(|n| is_stale(n.arrived, now, STALE_LIMIT))
    }

    /// True when there is a newest epoch and it is not stale yet: only then the view can
    /// change by itself (a value turns grey).
    pub(crate) fn any_fresh(&self, now: Instant) -> bool {
        self.newest
            .as_ref()
            .is_some_and(|n| !is_stale(n.arrived, now, STALE_LIMIT))
    }

    /// Takes an update. An update of another run, and every update while stopped, change
    /// nothing. Returns the pairs that the update made.
    pub(crate) fn on_update(&mut self, update: SppUpdate) -> Vec<NewPair> {
        if self.run != Some(update.run) || self.stopped.is_some() {
            return Vec::new();
        }
        self.store = update.store;
        self.stats = Some(update.stats);
        self.base = update.base;
        let mut pairs = Vec::new();
        for event in update.events {
            match event {
                SessionEvent::Epoch { time, result } => {
                    pairs.extend(self.on_epoch(time, result, update.arrived));
                }
                SessionEvent::Stopped { error } => {
                    self.stopped = Some(error);
                    self.base = None;
                    self.newest = None;
                    self.fixes.clear();
                    self.open.clear();
                    self.last_itow = None;
                    pairs.clear();
                    break;
                }
                // The store summary of this update already shows these two.
                SessionEvent::Ephemeris { .. } | SessionEvent::Klobuchar => {}
                // `SessionEvent` is `#[non_exhaustive]` and lives in another crate: an
                // event of a kind that this program does not know changes nothing in the
                // view, and the counters of the update still show its effect.
                _ => {}
            }
        }
        pairs
    }

    /// Takes the epoch of the session.
    fn on_epoch(
        &mut self,
        time: Time,
        result: Result<Solution, Error>,
        arrived: Instant,
    ) -> Option<NewPair> {
        let seq = self.next_seq;
        self.next_seq += 1;
        let mut newest = Newest {
            seq,
            time,
            result,
            arrived,
            pair: None,
        };
        let mut new_pair = None;
        match &newest.result {
            Err(_) => self.counts.without_solution += 1,
            Ok(solution) => {
                self.counts.with_solution += 1;
                self.counts.fixed += u64::from(solution.status == SolutionStatus::Fix);
                match self.nearest_fix(solution.time) {
                    Some((index, dt_s)) => {
                        let fix = self.fixes[index];
                        let pair = pair_of(&solution.position, &fix, dt_s);
                        self.counts.paired += 1;
                        new_pair = Some(NewPair {
                            at: arrived.max(fix.arrived),
                            difference: pair.difference,
                        });
                        newest.pair = Some(pair);
                    }
                    None => {
                        self.open.push_back(OpenSolution {
                            seq,
                            time: solution.time,
                            position: solution.position,
                            arrived,
                        });
                        while self.open.len() > OPEN_BUFFER {
                            self.open.pop_front();
                        }
                    }
                }
            }
        }
        self.newest = Some(newest);
        new_pair
    }

    /// The stored fix that is nearest to `time` within [`PAIR_GAP`], with its `dt`. On
    /// equal distance the fix that came first wins.
    fn nearest_fix(&self, time: Time) -> Option<(usize, f64)> {
        let gap = PAIR_GAP.as_secs_f64();
        let mut best: Option<(usize, f64)> = None;
        for (index, fix) in self.fixes.iter().enumerate() {
            let Some(dt) = fix_dt(time, fix.itow_ms) else {
                continue;
            };
            if dt.abs() <= gap && best.is_none_or(|(_, b)| dt.abs() < b.abs()) {
                best = Some((index, dt));
            }
        }
        best
    }

    /// Takes the newest NAV-PVT of `live`: only a fix with `gnssFixOK` and a position, once
    /// for each `iTOW`, and only while a run exists. Returns the pairs that it made with
    /// the solutions that waited.
    pub(crate) fn observe_fix(&mut self, live: &LiveData) -> Vec<NewPair> {
        if self.run.is_none() || self.stopped.is_some() {
            return Vec::new();
        }
        let Some(pvt) = &live.pvt else {
            return Vec::new();
        };
        let value = &pvt.value;
        let Some(position) = value.position else {
            return Vec::new();
        };
        if !value.gnss_fix_ok || self.last_itow == Some(value.itow_ms) {
            return Vec::new();
        }
        let tow = Duration::from_millis(u64::from(value.itow_ms)).as_secs_f64();
        if Time::from_gps_week(0, tow).is_err() {
            return Vec::new();
        }
        self.last_itow = Some(value.itow_ms);
        let fix = StoredFix {
            itow_ms: value.itow_ms,
            fix_type: value.fix_type,
            kind: receiver_kind(value),
            point: GeoPoint {
                lat_deg: position.lat_deg,
                lon_deg: position.lon_deg,
                height_m: position.height_m,
            },
            arrived: pvt.at,
        };
        self.fixes.push_back(fix);
        while self.fixes.len() > FIX_BUFFER {
            self.fixes.pop_front();
        }
        self.pair_open_solutions(&fix)
    }

    /// Pairs each open solution that has `fix` within the gap with it.
    fn pair_open_solutions(&mut self, fix: &StoredFix) -> Vec<NewPair> {
        let gap = PAIR_GAP.as_secs_f64();
        let mut pairs = Vec::new();
        let waiting = std::mem::take(&mut self.open);
        for open in waiting {
            match fix_dt(open.time, fix.itow_ms) {
                Some(dt) if dt.abs() <= gap => {
                    let pair = pair_of(&open.position, fix, dt);
                    self.counts.paired += 1;
                    pairs.push(NewPair {
                        at: open.arrived.max(fix.arrived),
                        difference: pair.difference,
                    });
                    if let Some(newest) = self.newest.as_mut()
                        && newest.seq == open.seq
                    {
                        newest.pair = Some(pair);
                    }
                }
                _ => self.open.push_back(open),
            }
        }
        pairs
    }
}

/// The pair of a solution position and a fix.
fn pair_of(position: &EcefPosition, fix: &StoredFix, dt_s: f64) -> PairView {
    PairView {
        fix_type: fix.fix_type,
        kind: fix.kind,
        receiver: fix.point,
        dt_s,
        difference: difference(position.as_array(), fix.point),
    }
}

/// Made-up data for the tests of this module and of the panel, the model and the draw
/// tests. No value of a real receiver.
/// An assert message that starts with an id names its check; search the id in this file
/// to find the check.
#[cfg(test)]
pub(crate) mod tests {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use rtklib2_core::obs::ObsEpoch;
    use rtklib2_core::spp::{SolutionStatus, Spp, TimeOffset};
    use rtklib2_formats::rinex::{read_nav_file, read_obs_file};
    use rtklib2_formats::ubx::Message;
    use rtklib2_formats::ubx::nav::{NavPvt, Position};

    use super::*;
    use crate::message::Latest;

    /// The week of the made-up epochs.
    pub(crate) const TEST_WEEK: i32 = 1024;

    /// The time of a made-up epoch: `TEST_WEEK` and this time of week.
    pub(crate) fn epoch_time(tow: f64) -> Time {
        Time::from_gps_week(TEST_WEEK, tow).unwrap()
    }

    /// A made-up solution of the given time and position (ECEF in m). The covariance is
    /// diagonal: x 7.84, y 0.81, z 1.44 m2, so at latitude 0 and longitude 0 (up is x,
    /// east is y, north is z) the deviations are east 0.9, north 1.2 and up 2.8 m.
    pub(crate) fn solution(time: Time, position: [f64; 3]) -> Solution {
        Solution {
            time,
            position: EcefPosition::from_raw(position),
            covariance: [[7.84, 0.0, 0.0], [0.0, 0.81, 0.0], [0.0, 0.0, 1.44]],
            clock_bias: 0.0,
            time_offsets: Vec::new(),
            status: SolutionStatus::Single,
            satellites: 9,
            age: None,
            ratio: None,
            raim_excluded: None,
            velocity: None,
        }
    }

    /// The ECEF position of a made-up point.
    pub(crate) fn ecef(lat_deg: f64, lon_deg: f64, height_m: f64) -> [f64; 3] {
        GeoPoint {
            lat_deg,
            lon_deg,
            height_m,
        }
        .ecef()
    }

    /// An update of `run` with these events, made-up counters and an empty store.
    pub(crate) fn update(run: u32, events: Vec<SessionEvent>, arrived: Instant) -> SppUpdate {
        SppUpdate {
            run: SppRun::test(run),
            events,
            store: StoreSummary::default(),
            stats: SessionStats::default(),
            base: None,
            arrived,
            records: None,
        }
    }

    /// An epoch event with a solution.
    pub(crate) fn solved(tow: f64, position: [f64; 3]) -> SessionEvent {
        solved_with_offsets(tow, position, &[])
    }

    /// An epoch event with a solution whose `time_offsets` hold these systems, in the
    /// given order, each with a made-up offset. Made-up data.
    pub(crate) fn solved_with_offsets(
        tow: f64,
        position: [f64; 3],
        systems: &[System],
    ) -> SessionEvent {
        let time = epoch_time(tow);
        let mut made = solution(time, position);
        made.time_offsets = systems
            .iter()
            .map(|&system| TimeOffset {
                system,
                offset: 1e-7,
            })
            .collect();
        SessionEvent::Epoch {
            time,
            result: Ok(made),
        }
    }

    /// An epoch event without a solution.
    pub(crate) fn failed(tow: f64, error: Error) -> SessionEvent {
        SessionEvent::Epoch {
            time: epoch_time(tow),
            result: Err(error),
        }
    }

    /// A made-up NAV-PVT with this `iTOW` and position (latitude only; longitude 0,
    /// height 10 m).
    pub(crate) fn pvt(itow_ms: u32, fix_ok: bool, position: Option<f64>) -> NavPvt {
        // 3.15.13: 92 bytes.
        let mut pvt = NavPvt::from_payload(&[0u8; 92]).expect("92 zero bytes decode");
        pvt.itow_ms = itow_ms;
        pvt.gnss_fix_ok = fix_ok;
        pvt.position = position.map(|lat_deg| Position {
            lon_deg: 0.0,
            lat_deg,
            height_m: 10.0,
            hmsl_m: 10.0,
        });
        pvt
    }

    /// Live data that holds this NAV-PVT, arrived at `at`.
    pub(crate) fn live(pvt: NavPvt, at: Instant) -> LiveData {
        LiveData {
            pvt: Some(Latest { value: pvt, at }),
            ..LiveData::default()
        }
    }

    /// A started model (run 1).
    pub(crate) fn started() -> SppModel {
        let mut model = SppModel::new();
        model.start(SppRun::test(1));
        model
    }

    // The feed gets made-up events; the content of the copy is that of the session. Each
    // assert message of this test starts with C1.
    #[test]
    fn c1_the_records_come_at_first_after_a_new_one_and_once_in_a_minute() {
        let mut feed = SppFeed::new(SppRun::test(1));
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let other = || SessionEvent::Klobuchar;
        let record = || SessionEvent::Ephemeris {
            satellite: Satellite::new(System::Gps, 1).unwrap(),
        };
        let mut copy_at = |event, seconds| {
            feed.events.push(event);
            let update = feed.take_update(at(seconds)).expect("C1 update");
            update.records.is_some()
        };
        assert!(copy_at(other(), 0), "C1 first");
        assert!(!copy_at(other(), 1), "C1 nothing new");
        assert!(copy_at(record(), 2), "C1 new record");
        assert!(!copy_at(other(), 61), "C1 after 59 s");
        assert!(copy_at(other(), 62), "C1 after 60 s");
        feed.events.push(record());
        feed.change(SppRun::test(2));
        assert!(feed.take_update(at(63)).is_none(), "C1 nothing to tell");
        feed.events.push(other());
        let update = feed.take_update(at(64)).expect("C1 update");
        assert!(update.records.is_some(), "C1 record before the change");
        feed.events.push(other());
        let update = feed.take_update(at(65)).expect("C1 update");
        assert!(update.records.is_none(), "C1 only once");
    }

    // One record of each of two stored public lists. Each assert message of this test
    // starts with C1.
    #[test]
    fn c1_the_debug_text_of_an_update_holds_only_the_number_of_records() {
        let nav = read_nav_file(testdata("rinex").join("STR100AUS_R_20263000000_01D_MN.rnx"))
            .expect("stored navigation file");
        let mut two = Navigation::new(vec![nav.ephemerides()[0].clone()], None);
        two.insert_glonass(nav.glonass_ephemerides()[0].clone());
        let mut update = update(1, Vec::new(), Instant::now());
        update.records = Some(RecordsCopy(Box::new(two)));
        let text = format!("{update:?}");
        assert!(
            text.ends_with("records: Some(RecordsCopy(2 records)) }"),
            "C1 {text}"
        );
    }

    // One case for each state, and a stopped run without a port stays stopped.
    #[test]
    fn the_state_names_what_the_solution_waits_for() {
        let at = Instant::now();
        let mut model = SppModel::new();
        assert_eq!(model.state(false, true), SppState::Off);
        assert_eq!(model.state(true, true), SppState::NotStarted);
        model.start(SppRun::test(1));
        assert_eq!(model.state(true, false), SppState::NotStarted);
        assert_eq!(model.state(true, true), SppState::WaitsForMeasurements);
        let error = |used| failed(1.0, Error::TooFewSatellites { used });
        model.on_update(update(1, vec![error(0)], at));
        assert_eq!(model.state(true, true), SppState::WaitsForOrbits);
        let mut with_orbits = update(1, vec![error(3)], at);
        with_orbits.store.systems = vec![(System::Galileo, 4)];
        model.on_update(with_orbits);
        assert_eq!(
            (model.state(true, true), model.orbits()),
            (SppState::NoSolution, 4)
        );
        model.on_update(update(1, vec![solved(2.0, north_point())], at));
        assert_eq!(model.state(true, true), SppState::Solution);
        assert_eq!(model.state(true, false), SppState::NotStarted);
        let error = LiveNavigationError::InvalidTime;
        model.on_update(update(1, vec![SessionEvent::Stopped { error }], at));
        assert_eq!(model.state(true, false), SppState::Stopped);
        assert_eq!(model.state(false, false), SppState::Off);
    }

    /// A made-up solution at latitude 1e-5 deg, as `solved` takes.
    fn north_point() -> [f64; 3] {
        ecef(1e-5, 0.0, 10.0)
    }

    /// The `dt` of the pair of the newest epoch.
    fn newest_dt(model: &SppModel) -> Option<f64> {
        model.newest().and_then(|n| n.pair).map(|p| p.dt_s)
    }

    const MS: f64 = 1e-3;

    // RTK: what it waits for, the fixes among its solutions and the facts of the base.
    // A stop keeps no facts and no solution.
    #[test]
    fn an_rtk_run_waits_for_the_base_and_counts_its_fixes() {
        let at = Instant::now();
        let mut model = SppModel::new();
        model.start(SppRun::test_rtk(1));
        let mut give = |events: Vec<SessionEvent>, facts| {
            let mut update = update(1, events, at);
            update.run = SppRun::test_rtk(1);
            update.base = Some(facts);
            model.on_update(update);
            (model.state(true, true), model.counts(), model.base())
        };
        let none = BaseFacts::default();
        let (state, ..) = give(vec![failed(1.0, Error::NoBaseObservations)], none);
        assert_eq!(state, SppState::WaitsForBase);
        let (state, ..) = give(vec![failed(2.0, Error::BasePositionUnknown)], none);
        assert_eq!(state, SppState::WaitsForBasePosition);
        let mut fix = solution(epoch_time(3.0), north_point());
        fix.status = SolutionStatus::Fix;
        let fix = SessionEvent::Epoch {
            time: fix.time,
            result: Ok(fix),
        };
        let facts = BaseFacts {
            satellites: Some(9),
            ..none
        };
        let (state, counts, base) = give(vec![fix, solved(4.0, north_point())], facts);
        assert_eq!(state, SppState::Solution);
        assert_eq!((counts.with_solution, counts.fixed), (2, 1));
        assert_eq!(base, Some(facts));
        let error = LiveNavigationError::InvalidTime;
        let (state, _, base) = give(vec![SessionEvent::Stopped { error }], facts);
        assert_eq!((state, base), (SppState::Stopped, None));
        assert!(model.newest().is_none());
    }

    // The orbits are those of the systems of the method: QZSS is not one of RTK.
    #[test]
    fn the_orbits_are_those_of_the_systems_of_the_method() {
        for (run, orbits) in [(SppRun::test(1), 3), (SppRun::test_rtk(1), 2)] {
            let mut model = SppModel::new();
            model.start(run);
            let mut update = update(1, Vec::new(), Instant::now());
            update.run = run;
            update.store.systems = vec![(System::Gps, 2), (System::Qzss, 1)];
            model.on_update(update);
            assert_eq!(model.orbits(), orbits);
        }
    }

    // ---- the switch and the receiver rule -------------------------------------------

    /// The actions: the user sets the switch, the weight or the method (to on or off,
    /// with or without a session), or a session opens.
    #[derive(Clone, Copy, Debug)]
    enum Action {
        Set(bool, bool),
        Weight(bool, bool),
        Method(bool, bool),
        Connect,
    }

    const ACTIONS: [Action; 13] = [
        Action::Set(true, true),
        Action::Set(true, false),
        Action::Set(false, true),
        Action::Set(false, false),
        Action::Weight(true, true),
        Action::Weight(true, false),
        Action::Weight(false, true),
        Action::Weight(false, false),
        Action::Method(true, true),
        Action::Method(true, false),
        Action::Method(false, true),
        Action::Method(false, false),
        Action::Connect,
    ];

    fn sequences(length: usize) -> Vec<Vec<Action>> {
        let mut all: Vec<Vec<Action>> = vec![Vec::new()];
        for _ in 0..length {
            all = all
                .into_iter()
                .flat_map(|prefix| {
                    ACTIONS.iter().map(move |action| {
                        let mut next = prefix.clone();
                        next.push(*action);
                        next
                    })
                })
                .collect();
        }
        all
    }

    // Every sequence of up to 4 actions: the expected steps are written by hand in the
    // asserts below. The only request of the SPP code is the RAM-only raw message
    // request.
    #[test]
    fn the_switch_makes_only_the_raw_output_request() {
        assert_eq!(spp_outputs_request(), Request::MessagesOn(MessageSet::Raw));
        let mut checked = 0;
        for length in 1..=4 {
            for sequence in sequences(length) {
                let mut switch = SppSwitch::new();
                let mut last_run = 0;
                for action in sequence {
                    let was_on = switch.is_on();
                    let steps = match action {
                        Action::Set(on, has_session) => {
                            let steps = switch.set(on, has_session);
                            if on == was_on || !has_session {
                                assert!(steps.is_empty(), "{action:?}");
                            }
                            if on && !was_on && has_session {
                                assert_eq!(steps.len(), 2, "{action:?}");
                            }
                            if !on {
                                assert!(!steps.contains(&SwitchStep::RawOutputsOn));
                            }
                            if !on && was_on && has_session {
                                assert_eq!(steps, [SwitchStep::Stop]);
                            }
                            assert_eq!(switch.is_on(), on);
                            steps
                        }
                        Action::Weight(on, has_session) => {
                            let changes = on != switch.is_weighted()
                                && !switch.is_rtk()
                                && was_on
                                && has_session;
                            let steps = switch.set_weight(on, has_session);
                            if changes {
                                assert!(matches!(steps[..], [SwitchStep::Change(_)]), "{steps:?}");
                            } else {
                                assert!(steps.is_empty(), "{action:?}");
                            }
                            assert_eq!(switch.is_weighted(), on);
                            assert_eq!(switch.is_on(), was_on);
                            steps
                        }
                        Action::Method(rtk, has_session) => {
                            let changes = rtk != switch.is_rtk() && was_on && has_session;
                            let steps = switch.set_method(rtk, has_session);
                            if changes {
                                assert!(matches!(steps[..], [SwitchStep::Change(_)]), "{steps:?}");
                            } else {
                                assert!(steps.is_empty(), "{action:?}");
                            }
                            assert_eq!(switch.is_rtk(), rtk);
                            assert_eq!(switch.is_on(), was_on);
                            steps
                        }
                        Action::Connect => {
                            let steps = switch.on_connect();
                            assert_eq!(steps.is_empty(), !was_on, "{action:?}");
                            if was_on {
                                // Two steps: one start and one write of the raw outputs.
                                assert!(
                                    matches!(
                                        steps[..],
                                        [SwitchStep::Start(_), SwitchStep::RawOutputsOn]
                                    ),
                                    "{steps:?}"
                                );
                            }
                            assert_eq!(switch.is_on(), was_on);
                            steps
                        }
                    };
                    let weight = switch.is_weighted() && !switch.is_rtk();
                    for (index, step) in steps.iter().enumerate() {
                        match step {
                            SwitchStep::Change(run) => {
                                assert!(run.number > last_run, "the runs grow");
                                assert_eq!(run.is_weighted(), weight);
                                assert_eq!(run.method == Method::Rtk, switch.is_rtk());
                                last_run = run.number;
                            }
                            SwitchStep::Start(run) => {
                                assert!(run.number > last_run, "the runs grow");
                                assert_eq!(run.is_weighted(), weight);
                                assert_eq!(run.method == Method::Rtk, switch.is_rtk());
                                last_run = run.number;
                                assert_eq!(steps.get(index + 1), Some(&SwitchStep::RawOutputsOn));
                            }
                            SwitchStep::RawOutputsOn => {
                                assert!(index > 0);
                                assert!(matches!(steps[index - 1], SwitchStep::Start(_)));
                            }
                            SwitchStep::Stop => assert!(!switch.is_on()),
                        }
                    }
                    checked += 1;
                }
            }
        }
        // 13 + 169 + 2197 + 28561 sequences, with 1, 2, 3 and 4 actions each.
        assert_eq!(checked, 13 + 2 * 169 + 3 * 2197 + 4 * 28561);
    }

    // The weight stays when a port opens and when the switch goes off and on.
    #[test]
    fn the_weight_stays_over_connections_and_the_switch() {
        for weighted in [true, false] {
            let mut switch = SppSwitch::new();
            switch.set_weight(weighted, false);
            let mut starts = switch.set(true, true);
            starts.extend(switch.on_connect());
            switch.set(false, true);
            starts.extend(switch.set(true, true));
            let runs: Vec<bool> = starts
                .iter()
                .filter_map(|step| match step {
                    SwitchStep::Start(run) => Some(run.is_weighted()),
                    _ => None,
                })
                .collect();
            assert_eq!(runs, [weighted; 3]);
        }
    }

    // The box of the weight keeps its state over a visit to RTK.
    #[test]
    fn the_weight_survives_a_visit_to_rtk() {
        let mut switch = SppSwitch::new();
        let _ = switch.set(true, true);
        let _ = switch.set_method(true, true);
        assert!(
            switch.set_weight(false, true).is_empty(),
            "RTK has no weight"
        );
        let steps = switch.set_method(false, true);
        let [SwitchStep::Change(run)] = steps[..] else {
            panic!("{steps:?}");
        };
        assert_eq!(run.method, Method::Single { weighted: false });
    }

    // ---- the pairing ----------------------------------------------------------------

    // (a) The same time: a pair with dt 0, and the difference of the two positions.
    #[test]
    fn a_fix_and_a_solution_of_the_same_time_make_a_pair() {
        let now = Instant::now();
        let mut model = started();
        assert!(
            model
                .observe_fix(&live(pvt(1000, true, Some(0.0)), now))
                .is_empty()
        );
        let pairs = model.on_update(update(1, vec![solved(1.0, north_point())], now));
        assert_eq!(pairs.len(), 1);
        assert!(newest_dt(&model).unwrap().abs() < 1e-9);
        // The point is 1e-5 deg north of the fix: 1.1057428 m (test
        // `difference_of_a_point_north_at_the_equator` of `compare.rs`).
        assert!(
            (pairs[0].difference.north - 1.1057428).abs() < 1e-5,
            "{pairs:?}"
        );
        assert_eq!(model.counts().paired, 1);
        assert_eq!(model.counts().with_solution, 1);
    }

    // (b) The gap is 12.5 ms: +12 ms and -12 ms pair, +13 ms and -13 ms do not.
    #[test]
    fn the_gap_is_twelve_and_a_half_milliseconds() {
        let now = Instant::now();
        for (offset_ms, paired) in [(12, true), (-12, true), (13, false), (-13, false)] {
            let mut model = started();
            model.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
            let tow = 1.0 + f64::from(offset_ms) * MS;
            model.on_update(update(1, vec![solved(tow, north_point())], now));
            assert_eq!(newest_dt(&model).is_some(), paired, "offset {offset_ms} ms");
            if paired {
                // dt is the solution minus the fix.
                let dt = newest_dt(&model).unwrap();
                assert!((dt - f64::from(offset_ms) * MS).abs() < 1e-9, "{dt}");
            }
            assert_eq!(model.counts().paired, u64::from(paired));
        }
    }

    // (c) Fix first or solution first: the same pair and the same dt.
    #[test]
    fn the_order_of_arrival_does_not_change_the_pair() {
        let now = Instant::now();
        let later = now + Duration::from_millis(5);
        let mut fix_first = started();
        fix_first.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
        let first_pairs = fix_first.on_update(update(1, vec![solved(1.004, north_point())], later));
        let mut solution_first = started();
        let no_pairs = solution_first.on_update(update(1, vec![solved(1.004, north_point())], now));
        assert!(no_pairs.is_empty());
        assert_eq!(newest_dt(&solution_first), None, "no fix yet");
        let second_pairs = solution_first.observe_fix(&live(pvt(1000, true, Some(0.0)), later));
        assert_eq!(first_pairs, second_pairs);
        assert_eq!(first_pairs[0].at, later, "the later arrival of the two");
        let (a, b) = (
            newest_dt(&fix_first).unwrap(),
            newest_dt(&solution_first).unwrap(),
        );
        assert!((a - b).abs() < 1e-12 && (a - 0.004).abs() < 1e-9, "{a} {b}");
        assert_eq!(solution_first.counts().paired, 1);
    }

    // (d) A week change between the messages: the solution at 604799.995 s of week 1024
    // and the fix with iTOW 0 (the start of week 1025): dt = -0.005 s.
    #[test]
    fn a_week_change_between_the_two_messages_still_pairs() {
        let now = Instant::now();
        let mut model = started();
        model.observe_fix(&live(pvt(0, true, Some(0.0)), now));
        model.on_update(update(1, vec![solved(604_799.995, north_point())], now));
        let dt = newest_dt(&model).expect("a pair");
        assert!((dt + 0.005).abs() < 1e-9, "{dt}");
        // The same with the fix at the end of the week and the solution after it.
        let mut model = started();
        model.observe_fix(&live(pvt(604_799_995, true, Some(0.0)), now));
        model.on_update(update(
            1,
            vec![SessionEvent::Epoch {
                time: Time::from_gps_week(TEST_WEEK + 1, 0.0).unwrap(),
                result: Ok(solution(
                    Time::from_gps_week(TEST_WEEK + 1, 0.0).unwrap(),
                    north_point(),
                )),
            }],
            now,
        ));
        let dt = newest_dt(&model).expect("a pair");
        assert!((dt - 0.005).abs() < 1e-9, "{dt}");
    }

    // (e) The nearest fix wins, whichever came first: fixes at 1.000 s and 1.010 s, the
    // solution at 1.006 s gives the fix at 1.010 s (dt -4 ms; the other gives +6 ms), the
    // solution at 1.002 s gives the fix at 1.000 s (dt +2 ms; the other gives -8 ms).
    // Both fixes are within the gap each time.
    #[test]
    fn the_nearest_fix_wins() {
        let now = Instant::now();
        let mut model = started();
        model.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
        model.observe_fix(&live(pvt(1010, true, Some(0.0)), now));
        model.on_update(update(1, vec![solved(1.006, north_point())], now));
        let dt = newest_dt(&model).unwrap();
        assert!((dt + 0.004).abs() < 1e-9, "{dt}");
        model.on_update(update(1, vec![solved(1.002, north_point())], now));
        let dt = newest_dt(&model).unwrap();
        assert!((dt - 0.002).abs() < 1e-9, "{dt}");
    }

    // A tie. Two fixes 10 ms apart; the solution time is the first fix time plus half of
    // the distance, made with `Time` arithmetic. The first fix time has the fraction 0.0
    // and the distance is a fraction `d`; half of `d` is exact in f64, so the two distances
    // are `d / 2` and `d / 2 - d = -d / 2`, bit equal. The first fix (in order of arrival)
    // wins: dt is positive.
    #[test]
    fn on_a_tie_the_first_fix_wins() {
        let now = Instant::now();
        let seconds = |ms: u64| Duration::from_millis(ms).as_secs_f64();
        let first = Time::from_gps_week(TEST_WEEK, seconds(1000)).unwrap();
        let second = Time::from_gps_week(TEST_WEEK, seconds(1010)).unwrap();
        let time = first + (second - first) / 2.0;
        assert_eq!(
            (time - first).to_bits(),
            (second - time).to_bits(),
            "premise: bit-equal distances"
        );
        let event = SessionEvent::Epoch {
            time,
            result: Ok(solution(time, north_point())),
        };
        let mut model = started();
        model.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
        model.observe_fix(&live(pvt(1010, true, Some(0.0)), now));
        model.on_update(update(1, vec![event.clone()], now));
        let dt = newest_dt(&model).expect("a pair");
        assert_eq!(dt, time - first, "the first fix wins");
        assert!(dt > 0.0);
        // The same with the fixes in the other order of arrival: the fix that came
        // first wins, so this is the fix at 1010 ms (dt negative).
        let mut model = started();
        model.observe_fix(&live(pvt(1010, true, Some(0.0)), now));
        model.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
        model.on_update(update(1, vec![event], now));
        assert!(newest_dt(&model).unwrap() < 0.0);
    }

    // (f) A fix without gnssFixOK, or without a position, is never used.
    #[test]
    fn a_fix_without_fix_ok_or_a_position_is_never_used() {
        let now = Instant::now();
        let mut model = started();
        model.observe_fix(&live(pvt(1000, false, Some(0.0)), now));
        model.observe_fix(&live(pvt(1000, true, None), now));
        model.on_update(update(1, vec![solved(1.0, north_point())], now));
        assert_eq!(newest_dt(&model), None);
        assert_eq!(model.counts().paired, 0);
        // A good fix of the same iTOW still pairs: the bad ones did not use the iTOW.
        let pairs = model.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
        assert_eq!(pairs.len(), 1);
    }

    // (g) A second NAV-PVT with the same iTOW adds nothing.
    #[test]
    fn a_second_nav_pvt_with_the_same_itow_adds_nothing() {
        let now = Instant::now();
        let mut model = started();
        model.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
        model.observe_fix(&live(pvt(1000, true, Some(1.0)), now));
        assert_eq!(model.fixes.len(), 1);
        assert_eq!(model.fixes[0].point.lat_deg, 0.0, "the first one stays");
    }

    // (h) An update of another run, and every update while stopped, change nothing.
    #[test]
    fn an_update_of_another_run_or_after_stop_changes_nothing() {
        let now = Instant::now();
        let mut model = started();
        model.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
        let pairs = model.on_update(update(2, vec![solved(1.0, north_point())], now));
        assert!(pairs.is_empty());
        assert!(model.newest().is_none());
        assert_eq!(model.counts(), EpochCounts::default());
        model.on_update(update(1, vec![solved(1.0, north_point())], now));
        assert_eq!(model.counts().with_solution, 1);
        model.stop();
        assert_eq!(model.run(), None);
        let pairs = model.on_update(update(1, vec![solved(2.0, north_point())], now));
        assert!(pairs.is_empty());
        assert!(model.newest().is_none());
        assert!(
            model
                .observe_fix(&live(pvt(2000, true, Some(0.0)), now))
                .is_empty()
        );
        assert!(model.fixes.is_empty(), "a stopped model keeps no fix");
        // A new start clears the data of the old run.
        model.start(SppRun::test(3));
        assert_eq!(model.counts(), EpochCounts::default());
        assert!(
            model
                .on_update(update(1, vec![solved(1.0, north_point())], now))
                .is_empty()
        );
        assert!(model.newest().is_none());
    }

    #[test]
    fn a_terminal_stop_clears_current_and_pending_pairs_until_a_new_run() {
        let now = Instant::now();
        for error in [
            LiveNavigationError::MissingHistory {
                satellite: "G01".parse().unwrap(),
            },
            LiveNavigationError::HistoryFull {
                satellite: "E01".parse().unwrap(),
            },
        ] {
            let mut model = started();
            model.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
            model.on_update(update(1, vec![solved(1.0, north_point())], now));
            model.on_update(update(1, vec![solved(2.0, north_point())], now));
            assert!(model.newest().is_some());
            assert!(!model.fixes.is_empty());
            assert!(!model.open.is_empty());
            let pairs = model.on_update(update(
                1,
                vec![SessionEvent::Stopped { error }, solved(3.0, north_point())],
                now,
            ));
            assert!(pairs.is_empty());
            assert_eq!(model.stopped(), Some(error));
            assert_eq!(model.run(), Some(SppRun::test(1)));
            assert!(model.newest().is_none());
            assert!(model.fixes.is_empty());
            assert!(model.open.is_empty());
            let counts = model.counts();
            assert!(
                model
                    .observe_fix(&live(pvt(2000, true, Some(0.0)), now))
                    .is_empty()
            );
            model.on_update(update(1, vec![solved(2.0, north_point())], now));
            assert!(model.newest().is_none());
            assert_eq!(model.counts(), counts);
            assert!(model.fixes.is_empty());
            model.stop();
            model.start(SppRun::test(2));
            model.on_update(update(1, vec![SessionEvent::Stopped { error }], now));
            assert_eq!(model.stopped(), None);
            assert_eq!(model.counts(), EpochCounts::default());
            model.observe_fix(&live(pvt(2000, true, Some(0.0)), now));
            let pairs = model.on_update(update(2, vec![solved(2.0, north_point())], now));
            assert_eq!(pairs.len(), 1);
            assert!(model.newest().is_some());
        }
    }

    // (i) An epoch with an error is never paired and counts as "without".
    #[test]
    fn an_epoch_with_an_error_is_never_paired() {
        let now = Instant::now();
        let mut model = started();
        model.observe_fix(&live(pvt(1000, true, Some(0.0)), now));
        let pairs = model.on_update(update(
            1,
            vec![failed(1.0, Error::TooFewSatellites { used: 3 })],
            now,
        ));
        assert!(pairs.is_empty());
        assert_eq!(model.counts().without_solution, 1);
        assert_eq!(model.counts().paired, 0);
        assert!(model.newest().unwrap().result.is_err());
        assert!(model.open.is_empty(), "an error does not wait for a fix");
    }

    // ---- grey -----------------------------------------------------------------------

    // 3 s is not grey, 3 s + 1 ms is grey, as `is_stale`; `any_fresh` is the opposite
    // while there is an epoch.
    #[test]
    fn the_newest_epoch_turns_grey_after_the_stale_limit() {
        let base = Instant::now();
        let mut model = started();
        assert!(!model.is_grey(base), "no epoch: not grey");
        assert!(!model.any_fresh(base), "no epoch: nothing is fresh");
        model.on_update(update(1, vec![solved(1.0, north_point())], base));
        let at = |ms: u64| base + Duration::from_millis(ms);
        assert!(!model.is_grey(at(3000)));
        assert!(model.any_fresh(at(3000)));
        assert!(model.is_grey(at(3001)));
        assert!(!model.any_fresh(at(3001)));
    }

    // ---- the bounds -----------------------------------------------------------------

    // 100 fixes and 100 solutions without a pair leave 16 in each buffer.
    #[test]
    fn the_buffers_hold_at_most_sixteen_entries() {
        let now = Instant::now();
        let mut model = started();
        // Fixes at 0, 1, .. 99 s (the buffer keeps 84 to 99 s). The solutions below are at
        // 1000.5 s and later, far from every stored fix, so none pairs.
        for n in 0..100u32 {
            model.observe_fix(&live(pvt(n * 1000, true, Some(0.0)), now));
        }
        assert_eq!(model.fixes.len(), FIX_BUFFER);
        assert_eq!(model.fixes[0].itow_ms, (100 - 16) * 1000, "the oldest went");
        for n in 0..100u32 {
            let tow = f64::from(n) + 0.5 + 1000.0;
            model.on_update(update(1, vec![solved(tow, north_point())], now));
        }
        assert_eq!(model.open.len(), OPEN_BUFFER);
        assert_eq!(model.counts().paired, 0);
        assert_eq!(model.counts().with_solution, 100);
        assert_eq!(FIX_BUFFER, 16);
        assert_eq!(OPEN_BUFFER, 16);
    }

    // The gap is half of the shortest period, 25 ms.
    #[test]
    fn the_pair_gap_is_half_of_the_shortest_period() {
        assert_eq!(PAIR_GAP, Duration::from_micros(12_500));
    }

    // The weight is on when the program starts.
    #[test]
    fn the_weight_is_on_at_the_start() {
        assert!(SppSwitch::new().is_weighted());
    }

    // With the weight the options are those of the stored run `spp_live_weight_str1`,
    // and only `snr_error` differs from the options without it.
    #[test]
    fn the_weighted_options_are_those_of_the_stored_run() {
        let text = std::fs::read_to_string(testdata("reference").join("spp_live_weight.conf"))
            .expect("the option file of the run");
        let mut of_file = spp_options(false);
        for line in text.lines() {
            let (key, value) = line.split_once('=').expect("key=value");
            match key.trim() {
                // The time format of the output only.
                "out-timeform" => {}
                "stats-snrmax" => of_file.snr_max = value.parse().expect("a number"),
                "stats-errsnr" => of_file.snr_error = value.parse().expect("a number"),
                other => panic!("unknown key {other:?}"),
            }
        }
        let weighted = spp_options(true);
        assert_eq!(weighted, of_file);
        assert_ne!(weighted, spp_options(false));
        let mut without = weighted;
        without.snr_error = spp_options(false).snr_error;
        assert_eq!(without, spp_options(false));
    }

    // The options of the live SPP without the weight: the defaults of the library with
    // the five systems of `-sys G,R,E,J,C`, 15 deg, RAIM off.
    #[test]
    fn the_options_are_the_five_systems_with_the_library_defaults() {
        let options = spp_options(false);
        let defaults = SppOptions::default();
        assert_eq!(
            options.systems,
            [
                System::Gps,
                System::Glonass,
                System::Galileo,
                System::Qzss,
                System::BeiDou
            ]
        );
        let mut five = defaults.clone();
        five.systems = options.systems.clone();
        assert_eq!(options, five);
        assert!((options.elevation_mask.to_degrees() - 15.0).abs() < 1e-9);
        assert!(!options.raim);
    }

    /// The folder `testdata/<folder>` of the workspace.
    fn testdata(folder: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata")
            .join(folder)
    }

    /// A copy of the store with the records of the listed systems only (the pattern of
    /// `changed_nav` in `crates/rtklib2-formats/tests/spp_multi_reference.rs`).
    fn store_of(nav: &Navigation, systems: &[System]) -> Navigation {
        let records = nav
            .ephemerides()
            .iter()
            .filter(|record| systems.contains(&record.satellite.system()))
            .cloned()
            .collect();
        let mut store = Navigation::new(records, nav.klobuchar().cloned());
        if systems.contains(&System::Glonass) {
            for record in nav.glonass_ephemerides() {
                store.insert_glonass(record.clone());
            }
        }
        store
    }

    /// The options of the live SPP with another list of systems.
    fn options_with(systems: &[System]) -> SppOptions {
        let mut options = spp_options(false);
        options.systems = systems.to_vec();
        options
    }

    /// One `Spp` over the epochs in order.
    fn run(
        options: SppOptions,
        epochs: &[ObsEpoch],
        nav: &Navigation,
    ) -> Vec<Result<Solution, Error>> {
        let mut spp = Spp::new(options);
        epochs.iter().map(|epoch| spp.solve(epoch, nav)).collect()
    }

    // A system without records does not block the others. Public data: the station STR1
    // (`testdata/rinex`). The expected result of the run with the five systems of the
    // GUI and a store of the subset S is the run with only the systems of S: a satellite
    // without a record has position 0 and no broadcast clock, the residual step skips
    // it (its distance gives -1), and an empty clock group only gets a constraint row.
    // A system that is not listed is not read. For S2 that run is the one that
    // `four_systems_without_gps_agree_with_the_c_program` checks against the C output
    // `testdata/reference/spp_nogps_str1.pos`.
    #[test]
    fn a_system_without_ephemerides_does_not_block_the_others() {
        let epochs =
            read_obs_file(testdata("rinex").join("STR100AUS_R_20263000000_01H_30S_MO.rnx"))
                .expect("stored observation file")
                .epochs;
        let nav = read_nav_file(testdata("rinex").join("STR100AUS_R_20263000000_01D_MN.rnx"))
            .expect("stored navigation file");
        assert!(!epochs.is_empty(), "AS6A: the epochs are empty");
        let subsets: [(&str, &[System]); 2] = [
            ("S1 [Gps]", &[System::Gps]),
            (
                "S2 [Glonass, Galileo, Qzss, BeiDou]",
                &[
                    System::Glonass,
                    System::Galileo,
                    System::Qzss,
                    System::BeiDou,
                ],
            ),
        ];
        for (name, subset) in subsets {
            let store = store_of(&nav, subset);
            assert!(
                !store.ephemerides().is_empty() || !store.glonass_ephemerides().is_empty(),
                "AS6A {name}: the store has no record"
            );
            let listed = spp_options(false).systems;
            assert!(
                epochs
                    .iter()
                    .any(|epoch| epoch.satellites.iter().any(|obs| {
                        let system = obs.satellite.system();
                        listed.contains(&system) && !subset.contains(&system)
                    })),
                "AS6A {name}: no satellite without a record in the epochs"
            );
            let a = run(spp_options(false), &epochs, &store);
            let b = run(options_with(subset), &epochs, &store);
            let c = run(options_with(subset), &epochs, &nav);
            assert_eq!(a.len(), epochs.len(), "AS6B {name}: length of a");
            assert_eq!(b.len(), epochs.len(), "AS6B {name}: length of b");
            assert_eq!(c.len(), epochs.len(), "AS6B {name}: length of c");
            for k in 0..epochs.len() {
                assert_eq!(a[k], b[k], "AS6B {name} k={k}: five systems against subset");
                assert_eq!(
                    b[k], c[k],
                    "AS6C {name} k={k}: subset store against full store"
                );
            }
            let solutions: Vec<&Solution> = a.iter().filter_map(|r| r.as_ref().ok()).collect();
            assert!(
                !solutions.is_empty(),
                "AS6D {name}: no epoch has a solution"
            );
            for (k, solution) in a.iter().enumerate() {
                if let Ok(solution) = solution {
                    // S1 has no other system; S2 has at least one.
                    assert_eq!(
                        solution.time_offsets.is_empty(),
                        subset == [System::Gps],
                        "AS6E {name} k={k}: the other systems of the solution"
                    );
                }
            }
        }
    }
}
