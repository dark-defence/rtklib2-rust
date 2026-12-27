//! The data of one receiver as the views show it: the model takes each event of the
//! connection. It has no thread and no port and reads no clock: times come with the
//! events or as an argument.

mod age_limit;
mod survey;

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

#[cfg(test)]
pub(crate) use age_limit::AGE_LIMIT_PERIOD;
use rtklib2_formats::ubx::cfg::{AckOutcome, DEFAULT_ACK_TIMEOUT};
use rtklib2_formats::ubx::mon::MonVer;

use crate::config_model::ConfigModel;
use crate::history::History;
use crate::live_spp::{NewPair, SppModel, SppRun};
use crate::message::{Counts, Decoded, LiveData};
use crate::position::{Calculation, States, processed_state, raw_state};
use crate::receivers::ReceiverId;
use crate::recording_clock::time_of_week;
use crate::satellites::Satellites;
use crate::satellites::past::Past;
use crate::session::{
    Event, MessageSet, Request, RequestOutcome, RequestReport, StreamStats, Tag, TagIssuer,
    UNCERTAIN_CLAUSE,
};
use crate::track::{TrackOrigin, TrackStore, receiver_point, receiver_time, solution_points};

/// Text of the status bar while no receiver is connected.
pub(crate) const STATUS_NOT_CONNECTED: &str = "Not connected";

/// Text of the status bar once the port of the receiver is open.
pub(crate) const STATUS_CONNECTED: &str = "Connected";

/// What the status bar calls the write of the messages of the panels.
const PURPOSE_GUI_MESSAGES: &str = "GUI messages in RAM";

/// What the status bar calls the write of the raw measurements.
const PURPOSE_RAW_MEASUREMENTS: &str = "Raw measurements in RAM";

/// What the status bar calls the write of the output of the survey progress.
const PURPOSE_SURVEY_PROGRESS: &str = "Survey progress in RAM";

/// What the status bar calls the poll of the version. It has no status text of its own.
const PURPOSE_VERSION_POLL: &str = "Version poll";

/// What the status bar calls the read of the message outputs at connect.
const PURPOSE_CONNECT_READ: &str = "Read at connect";

/// What the window shows. It has no thread and no port, so tests drive it.
pub(crate) struct Model {
    /// The entry of the list that this is the data of; its tracks carry it.
    id: ReceiverId,
    /// A connection thread exists.
    pub(crate) connected: bool,
    /// Text of the status bar.
    pub(crate) status: String,
    /// The answer to the version poll.
    pub(crate) mon_ver: Option<MonVer>,
    /// Counts of the messages.
    pub(crate) counts: Counts<(u8, u8)>,
    /// The last counters of the stream.
    pub(crate) stats: Option<StreamStats>,
    /// The file that is recorded now.
    pub(crate) recording: Option<PathBuf>,
    /// Bytes written to the recording file.
    pub(crate) recorded_bytes: u64,
    /// The newest messages that the fix, sky, signal and device panels show; the
    /// dashboard reads the history, which `apply` fills from them.
    pub(crate) live: LiveData,
    /// The samples that the dashboard plots; one history for each connection.
    pub(crate) history: History,
    /// Every position of the connection, of the receiver and of rtklib2.
    pub(crate) tracks: TrackStore,
    /// The live rtklib2 SPP solution and its pairs with NAV-PVT.
    pub(crate) spp: SppModel,
    /// The time of the receiver and the broadcast records of the session, for the
    /// places of the satellites.
    pub(crate) satellites: Satellites,
    /// The satellites that a live receiver saw during the last day.
    pub(crate) past: Past,
    /// When the connection ended; `None` while it lives or before the first one.
    ended_at: Option<Instant>,
    /// The tags of this connection.
    pub(crate) tags: TagIssuer,
    /// What each request of the program itself is for, by tag. The configuration model
    /// keeps the tags of its own requests.
    purposes: HashMap<Tag, &'static str>,
    /// The configuration screen.
    pub(crate) config: ConfigModel,
    /// Requests that a report asked for (the read-backs); the program queues them.
    outbox: Vec<(Tag, Request)>,
    /// The output of the survey progress.
    survey: survey::SurveyOutput,
    /// What is known of the age limit of the receiver for corrections.
    age_limit: age_limit::AgeLimit,
}

impl Model {
    /// The data of the first receiver before its first connection.
    #[cfg(test)]
    pub(crate) fn new() -> Model {
        Model::of(ReceiverId::FIRST)
    }

    /// The state of the receiver `id` before its first connection.
    pub(crate) fn of(id: ReceiverId) -> Model {
        Model {
            id,
            connected: false,
            status: STATUS_NOT_CONNECTED.to_owned(),
            mon_ver: None,
            counts: Counts::default(),
            stats: None,
            recording: None,
            recorded_bytes: 0,
            live: LiveData::default(),
            history: History::default(),
            tracks: TrackStore::default(),
            spp: SppModel::new(),
            satellites: Satellites::new(),
            past: Past::new(),
            ended_at: None,
            tags: TagIssuer::default(),
            purposes: HashMap::new(),
            config: ConfigModel::new(),
            outbox: Vec::new(),
            survey: survey::SurveyOutput::default(),
            age_limit: age_limit::AgeLimit::default(),
        }
    }

    /// What the views of one moment of a recording read, besides the tracks and the
    /// history: a model of the same entry with only that.
    pub(crate) fn seen(&self) -> Model {
        Model {
            counts: self.counts.clone(),
            stats: self.stats,
            live: self.live.clone(),
            spp: self.spp.clone(),
            satellites: self.satellites.clone(),
            past: self.past.emptied(),
            ..Model::of(self.id)
        }
    }

    /// Takes what [`Model::seen`] gave in place of its own.
    pub(crate) fn see(&mut self, seen: Model) {
        self.counts = seen.counts;
        self.stats = seen.stats;
        self.live = seen.live;
        self.spp = seen.spp;
        self.satellites.replace(seen.satellites);
    }

    /// Notes what a request of the program itself is for. It does not take a read: the
    /// read at connect is noted only by [`Model::begin_connect`]. A request of a user
    /// action is never made here: the configuration model makes its own tags.
    pub(crate) fn note_request(&mut self, tag: Tag, request: &Request) {
        match request {
            Request::VersionPoll => {
                self.purposes.insert(tag, PURPOSE_VERSION_POLL);
            }
            Request::MessagesOn(MessageSet::Gui) => {
                self.purposes.insert(tag, PURPOSE_GUI_MESSAGES);
            }
            Request::MessagesOn(MessageSet::Raw) => {
                self.purposes.insert(tag, PURPOSE_RAW_MEASUREMENTS);
            }
            Request::MessagesOn(MessageSet::Survey) | Request::MessagesOff(_) => {
                self.purposes.insert(tag, PURPOSE_SURVEY_PROGRESS);
            }
            // A read is the read at connect only through `begin_connect`: a later read
            // of the program or the screen has its own owner and is never taken for it.
            Request::Read(_) | Request::User(_) => (),
        }
    }

    /// A new tag for a request of the program itself.
    pub(crate) fn issue_tag(&mut self) -> Tag {
        self.tags.issue()
    }

    /// Takes the requests that reports asked for.
    pub(crate) fn take_outbox(&mut self) -> Vec<(Tag, Request)> {
        std::mem::take(&mut self.outbox)
    }

    /// Takes the report of a request: the status text, and the data of the
    /// configuration screen.
    fn on_report(&mut self, report: &RequestReport) {
        if self.on_age_limit_read(report) || self.on_survey_read(report) {
            return;
        }
        if let Some(effect) = self.config.on_report(&mut self.tags, report) {
            self.outbox.extend(effect.follow_up);
            self.status = report_status(&effect.what, report);
            return;
        }
        let purpose = self.purposes.remove(&report.tag);
        // A write of the frame is no news; the version poll has no other report.
        if report.outcome == RequestOutcome::Sent || purpose == Some(PURPOSE_VERSION_POLL) {
            return;
        }
        let what = purpose.map_or_else(
            || match report.class_id {
                Some((class, id)) => format!("Message 0x{class:02x} 0x{id:02x}"),
                None => "Message".to_owned(),
            },
            str::to_owned,
        );
        self.status = report_status(&what, report);
    }

    /// Clears the data of the last connection and shows that a port is opening.
    /// `tags` is the issuer that made the tags of the `startup` requests.
    pub(crate) fn begin_connect(
        &mut self,
        path: &str,
        tags: TagIssuer,
        startup: &[(Tag, Request)],
    ) {
        *self = Model::of(self.id);
        self.tags = tags;
        for (tag, request) in startup {
            match request {
                // The read at connect: its report fills the data of the preset
                // `MessagesBeforeConnect`. This is the only place that gives a read this
                // identity.
                Request::Read(read) => {
                    self.purposes.insert(*tag, PURPOSE_CONNECT_READ);
                    self.config.expect_connect_read(*tag, read.keys.clone());
                }
                _ => self.note_request(*tag, request),
            }
        }
        self.connected = true;
        self.status = format!("Opening {path} ...");
    }

    /// Notes that the connection ended at `at`.
    pub(crate) fn mark_ended(&mut self, at: Instant) {
        self.ended_at = Some(at);
    }

    /// True after the connection has ended.
    pub(crate) fn has_ended(&self) -> bool {
        self.ended_at.is_some()
    }

    /// The time that the panels show: the time of the disconnect after a disconnect, so
    /// that the values stop there, else `now`.
    pub(crate) fn view_time(&self, now: Instant) -> Instant {
        self.ended_at.unwrap_or(now)
    }

    /// The connection thread ended without a last event.
    pub(crate) fn thread_ended(&mut self) {
        self.config.on_disconnect(&mut self.tags);
        self.connected = false;
        self.recording = None;
        self.status = "Disconnected: the connection thread ended".to_owned();
    }

    /// Starts `run` of rtklib2: its data, its track and its differences of an earlier
    /// run go.
    pub(crate) fn start_spp(&mut self, run: SppRun) {
        self.restart_spp(run);
        self.history.clear_differences();
    }

    /// Goes on with `run`, which has another method, after a change at `at`: the data
    /// and the track of the run before go, its differences stay and get a mark.
    pub(crate) fn change_spp(&mut self, run: SppRun, at: Instant) {
        let before = self.spp.run().map(SppRun::method);
        self.restart_spp(run);
        if let Some(before) = before {
            self.history.mark_run(at, before, run.method());
        }
    }

    /// What every new run clears: its data and its track.
    fn restart_spp(&mut self, run: SppRun) {
        self.spp.start(run);
        self.tracks.clear(TrackOrigin::Processed(self.id));
    }

    /// Takes the samples of the newest messages: the history, and the track of the
    /// receiver.
    fn observe(&mut self, at: Instant) {
        if let Some(position) = self.history.observe(&self.live)
            && let Some(pvt) = &self.live.pvt
        {
            let point = receiver_point(&pvt.value, position);
            self.tracks.push(TrackOrigin::Raw(self.id), point, at);
        }
    }

    /// Puts the differences of new pairs into the history.
    fn push_pairs(&mut self, pairs: Vec<NewPair>) {
        for pair in pairs {
            self.history.push_difference(pair.at, pair.difference);
        }
    }

    /// The states of the two positions of the receiver at `now`; `calculating`: the
    /// calculation of rtklib2 is on.
    pub(crate) fn position_states(&self, calculating: bool, now: Instant) -> States {
        let newest = |origin| {
            let track = self.tracks.tracks().iter().find(|t| t.origin() == origin)?;
            let base = track.points().next_back()?.is_base();
            Some((track.newest_at()?, base))
        };
        let pvt = self.live.pvt.as_ref();
        let no_fix = pvt.is_some_and(|pvt| !pvt.is_stale(now) && !pvt.value.gnss_fix_ok);
        let calculation = Calculation {
            solution: self.spp.state(calculating, self.connected),
            solved: self.spp.counts().with_solution > 0,
            fresh: self.spp.any_fresh(now),
        };
        let processed = newest(TrackOrigin::Processed(self.id)).map(|(at, _)| at);
        States {
            raw: raw_state(
                self.connected,
                no_fix,
                newest(TrackOrigin::Raw(self.id)),
                now,
            ),
            processed: processed_state(calculation, self.connected, processed, now),
        }
    }

    /// Takes one event of the I/O thread. Returns `true` when it was the last one.
    pub(crate) fn apply(&mut self, event: Event) -> bool {
        match event {
            Event::Opened => self.status = STATUS_CONNECTED.to_owned(),
            Event::Message(decoded, at) => {
                self.counts.record(decoded.class_id(), at);
                // Without a valid date and time the last time of the receiver stays.
                if let Decoded::NavPvt(pvt) = &decoded
                    && let Some(time) = receiver_time(pvt)
                {
                    self.satellites.on_time(time, at);
                }
                // A list is taken only while the newest NAV-PVT has a valid date and time:
                // else the `iTOW` of the satellites is not to be trusted either.
                if let Decoded::NavSat(sat) = &decoded
                    && let Some(pvt) = &self.live.pvt
                    && let Some(near) = receiver_time(&pvt.value)
                    && let Some(time) = time_of_week(sat.itow_ms, near)
                {
                    self.past.add(time, sat);
                }
                let Some(decoded) = self.live.take(decoded, at) else {
                    self.observe(at);
                    let pairs = self.spp.observe_fix(&self.live);
                    self.push_pairs(pairs);
                    return false;
                };
                match decoded {
                    Decoded::MonVer(ver) => self.mon_ver = Some(ver),
                    // The refusal of the silent read of the age limit is no news.
                    Decoded::AckNak(nak) if !self.refuses_age_limit_read(nak.class, nak.id) => {
                        self.status = format!(
                            "The receiver rejected message 0x{:02x} 0x{:02x}",
                            nak.class, nak.id
                        );
                    }
                    _ => (),
                }
            }
            Event::Report(report) => self.on_report(&report),
            // The SPP path makes no status text: no position and no difference
            // ever goes into `status`.
            Event::Spp(mut update) => {
                // Records are what the receiver sent, with RTK also what the base
                // sent: they count for every run.
                if let Some(records) = update.records.take() {
                    self.satellites.on_records(*records.0);
                }
                // The same rule as `SppModel::on_update`: only the current run, and
                // nothing after its stop.
                if self.spp.run() == Some(update.run) && self.spp.stopped().is_none() {
                    for point in solution_points(&update) {
                        self.tracks
                            .push(TrackOrigin::Processed(self.id), point, update.arrived);
                    }
                }
                let pairs = self.spp.on_update(update);
                self.push_pairs(pairs);
            }
            Event::SendFailed(text) => self.status = format!("Cannot send a frame: {text}"),
            Event::Stats(stats) => {
                self.recorded_bytes = stats.recorded_bytes;
                self.stats = Some(stats);
            }
            Event::RecordingStarted(path) => {
                self.status = format!("Recording to {}", path.display());
                self.recording = Some(path);
                self.recorded_bytes = 0;
            }
            Event::RecordingStopped { path, bytes } => {
                self.status = format!("Recording stopped: {} holds {bytes} bytes", path.display());
                self.recording = None;
                self.recorded_bytes = bytes;
            }
            Event::RecordingFailed(text) => {
                self.status = text;
                self.recording = None;
            }
            Event::Disconnected(text) => {
                self.config.on_disconnect(&mut self.tags);
                self.status = text;
                self.connected = false;
                self.recording = None;
                return true;
            }
            // The state of the caster connection takes these events.
            Event::Corrections(_) => (),
        }
        false
    }
}

/// The status text of the end of a request. An answer that may belong to an earlier
/// message of the same kind (`uncertain`, see `RequestReport`) gets a clause that says
/// so. "No answer" says only that no answer came in time.
pub(crate) fn report_status(what: &str, report: &RequestReport) -> String {
    let clause = if report.uncertain {
        UNCERTAIN_CLAUSE
    } else {
        ""
    };
    let ended = |outcome: AckOutcome| match outcome {
        AckOutcome::Acked => format!("acknowledged by the receiver{clause}"),
        AckOutcome::Rejected => format!("rejected by the receiver{clause}"),
        AckOutcome::NoAnswer => format!(
            "no answer from the receiver within {} s",
            DEFAULT_ACK_TIMEOUT.as_secs()
        ),
    };
    match &report.outcome {
        RequestOutcome::Sent => format!("{what}: sent"),
        RequestOutcome::Ack(outcome) => format!("{what}: {}", ended(*outcome)),
        RequestOutcome::Read(result) => {
            let no_values = result.outcome == AckOutcome::Acked && result.answer.is_none();
            let tail = if no_values { " (no values came)" } else { "" };
            format!("{what}: {}{tail}", ended(result.outcome))
        }
        RequestOutcome::NotSent(reason) => format!("{what}: not sent: {reason}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::app::tag_requests;
    use crate::app::{DeviceOptions, connect_read_keys, request_after_event, startup_requests};
    use crate::live_spp::RecordsCopy;
    use crate::map::projection::{Camera, Projection};
    use crate::map::thin::{Drawing, Kept, Limits};
    use crate::message::version_text;
    use crate::satellites::tests::{at_clock, day_records, nav_sat};
    use crate::satellites::{Entry, SatelliteKey};
    use crate::session::ReadRequest;
    use crate::track::{SolutionKind, Track, TrackPoint};
    use eframe::egui;
    use rtklib2_core::consts::RE_WGS84;
    use rtklib2_core::coord::{EnuVector, Geodetic, enu_to_ecef, geodetic_to_ecef};
    use rtklib2_core::ephemeris::{Ephemeris, Navigation};
    use rtklib2_formats::ubx::ack::AckNak;
    use rtklib2_formats::ubx::cfg::{Layer, ValGetResult};
    use rtklib2_formats::ubx::nav::{HpPosition, NavHpPosLlh, NavPvt, UtcDate, UtcTime};
    use rtklib2_formats::ubx::{Frame, Message, ReaderStats};
    use std::time::Duration;

    /// A made-up NAV-HPPOSLLH: longitude 0, height 10 m.
    pub(crate) fn hp(itow: u32, lat_deg: f64) -> NavHpPosLlh {
        // 3.15.7: 36 bytes.
        let mut hp = NavHpPosLlh::from_payload(&[0u8; 36]).expect("36 zero bytes decode");
        hp.itow_ms = itow;
        hp.position = Some(HpPosition {
            lon_deg: 0.0,
            lat_deg,
            height_m: 10.0,
            hmsl_m: 10.0,
        });
        hp
    }

    pub(crate) fn ver_decoded() -> Decoded {
        // 40 fixed bytes and two extensions of 30 bytes (UBX-22008968 R01, 3.14.15).
        let mut payload = vec![0u8; 100];
        payload[40..54].copy_from_slice(b"FWVER=HPG 1.32");
        payload[70..81].copy_from_slice(b"MOD=ZED-F9P");
        let frame = Frame::new(
            rtklib2_formats::ubx::mon::MonVer::CLASS,
            rtklib2_formats::ubx::mon::MonVer::ID,
            payload,
        )
        .unwrap();
        Decoded::from_frame(&frame)
    }

    // Times come from outside, so that a recording can keep its own times.
    #[test]
    fn the_model_reads_no_clock() {
        let source = include_str!("model.rs");
        let (product, _) = source
            .split_once("\npub(crate) mod tests {")
            .expect("tests");
        assert!(
            product.contains("fn apply("),
            "the text is that of the model"
        );
        assert!(!product.contains("Instant::now"), "the model reads a clock");
    }

    /// A NAV-PVT of 12:00:00 GPST on Tuesday 2026-10-27: 216,000 s of its week, and
    /// 18 s more than UTC.
    fn pvt_of_noon() -> NavPvt {
        let mut pvt = crate::live_spp::tests::pvt(216_000_000, true, None);
        pvt.utc_date = Some(UtcDate {
            year: 2026,
            month: 10,
            day: 27,
        });
        pvt.utc_time = Some(UtcTime {
            hour: 11,
            minute: 59,
            second: 42,
            fraction_s: 0.0,
        });
        pvt
    }

    /// An update with these broadcast records.
    fn records_event(records: Vec<Ephemeris>) -> Event {
        let mut update = crate::live_spp::tests::update(1, Vec::new(), Instant::now());
        update.records = Some(RecordsCopy(Box::new(Navigation::new(records, None))));
        Event::Spp(update)
    }

    // Records that are more than 32 h older than the time of the receiver go when the
    // next records come; no run of rtklib2 is needed for either. A recording keeps 8 h.
    #[test]
    fn the_time_of_the_receiver_lets_old_records_go() {
        let now = Instant::now();
        let noon = at_clock(12, 0, 0.0);
        let day = day_records();
        let first = day.ephemerides()[0].clone();
        let other = day
            .ephemerides()
            .iter()
            .find(|r| r.satellite != first.satellite);
        let other = other.expect("two satellites").clone();
        let holds = |model: &Model, record: &Ephemeris| {
            let satellite = Entry {
                key: SatelliteKey {
                    gnss_id: 0,
                    sv_id: record.satellite.prn(),
                },
                satellite: Some(record.satellite),
                cno_dbhz: 40,
                used: true,
                angles: None,
            };
            let place = model.satellites.place(&satellite, None, Some(record.toe));
            place.is_some()
        };
        for (hours, recording) in [(32.0, false), (8.0, true)] {
            let (mut old, mut young) = (first.clone(), other.clone());
            old.toe = noon - (hours * 3600.0 + 60.0);
            young.toe = noon - (hours * 3600.0 - 60.0);
            let mut model = Model::new();
            if recording {
                model.satellites.keep_records_of_a_recording();
            }
            model.apply(records_event(vec![old.clone(), young.clone()]));
            assert!(
                holds(&model, &old) && holds(&model, &young),
                "before a time {hours}"
            );
            let fix = Decoded::NavPvt(Box::new(pvt_of_noon()));
            model.apply(Event::Message(fix, now));
            model.apply(records_event(Vec::new()));
            assert!(!holds(&model, &old), "the old record {hours}");
            assert!(holds(&model, &young), "the younger record {hours}");
            assert_eq!(model.satellites.time(now), Some(noon), "the time");
        }
    }

    // A message of satellites before the first valid time starts no list.
    #[test]
    fn satellites_before_the_first_time_are_not_kept() {
        let now = Instant::now();
        let sat = || {
            let mut sat = nav_sat(&[(0, 5, 40, true)]);
            sat.itow_ms = 216_000_000;
            Event::Message(Decoded::NavSat(sat), now)
        };
        let held = |model: &Model| model.past.len() > 0;
        let mut model = Model::new();
        model.apply(sat());
        assert!(!held(&model), "before a time");
        let fix = Decoded::NavPvt(Box::new(pvt_of_noon()));
        model.apply(Event::Message(fix, now));
        model.apply(sat());
        assert!(held(&model), "after a time");
        assert!(!held(&model.seen()), "a copy for a recording");
    }

    // While the newest NAV-PVT has no valid time, no list comes and none goes.
    #[test]
    fn a_nav_pvt_without_a_valid_time_leaves_the_lists() {
        const ITOW_MS: u32 = 216_000_000;
        let now = Instant::now();
        let sat = |model: &mut Model, itow_ms| {
            let mut sat = nav_sat(&[(0, 5, 40, true)]);
            sat.itow_ms = itow_ms;
            model.apply(Event::Message(Decoded::NavSat(sat), now));
            model.past.len()
        };
        let fix = |model: &mut Model, pvt| {
            model.apply(Event::Message(Decoded::NavPvt(Box::new(pvt)), now));
        };
        let mut model = Model::new();
        fix(&mut model, pvt_of_noon());
        sat(&mut model, ITOW_MS);
        assert_eq!(sat(&mut model, ITOW_MS + 10_000), 2, "bench");
        let mut invalid = pvt_of_noon();
        invalid.utc_time = None;
        fix(&mut model, invalid);
        assert_eq!(sat(&mut model, ITOW_MS + 60_000), 2, "60 s on");
        assert_eq!(sat(&mut model, ITOW_MS - 4 * 3_600_000), 2, "hours back");
        fix(&mut model, pvt_of_noon());
        assert_eq!(sat(&mut model, ITOW_MS + 60_000), 3, "valid again");
    }

    // The first messages of a new week have no NAV-PVT of that week before them.
    #[test]
    fn the_lists_go_on_over_the_end_of_the_week() {
        let now = Instant::now();
        let mut fix = pvt_of_noon();
        fix.itow_ms = 604_795_000;
        fix.utc_date = Some(UtcDate {
            year: 2026,
            month: 10,
            day: 31,
        });
        fix.utc_time = Some(UtcTime {
            hour: 23,
            minute: 59,
            second: 37,
            fraction_s: 0.0,
        });
        let mut model = Model::new();
        model.apply(Event::Message(Decoded::NavPvt(Box::new(fix)), now));
        for itow_ms in [604_795_000, 5_000] {
            let mut sat = nav_sat(&[(0, 5, 40, true)]);
            sat.itow_ms = itow_ms;
            model.apply(Event::Message(Decoded::NavSat(sat), now));
        }
        assert_eq!(model.past.len(), 2, "both lists");
    }

    // `validDate` or `validTime` not set: the decoder gives no date or no time.
    #[test]
    fn a_nav_pvt_without_a_valid_time_changes_no_time() {
        let start = Instant::now();
        let later = start + Duration::from_secs(1);
        let mut no_date = pvt_of_noon();
        no_date.utc_date = None;
        no_date.itow_ms += 5_000;
        let mut no_time = pvt_of_noon();
        no_time.utc_time = None;
        no_time.itow_ms += 5_000;
        for bad in [no_date, no_time] {
            let mut model = Model::new();
            let message = |pvt, at| Event::Message(Decoded::NavPvt(Box::new(pvt)), at);
            model.apply(message(bad.clone(), start));
            assert_eq!(model.satellites.time(start), None, "no time before");
            model.apply(message(pvt_of_noon(), start));
            model.apply(message(bad, later));
            let time = model.satellites.time(later);
            assert_eq!(time, Some(at_clock(12, 0, 1.0)), "the first time runs on");
        }
    }

    #[test]
    fn events_update_the_model() {
        let mut model = Model::new();
        assert_eq!(model.status, STATUS_NOT_CONNECTED);
        model.begin_connect("/dev/x", TagIssuer::default(), &[]);
        assert!(model.connected);
        assert!(!model.apply(Event::Opened));
        assert_eq!(model.status, "Connected");
        let now = Instant::now();
        model.apply(Event::Message(ver_decoded(), now));
        assert_eq!(
            model.mon_ver.as_ref().map(version_text).as_deref(),
            Some("ZED-F9P, HPG 1.32")
        );
        assert_eq!(model.counts.total(), 1);
        model.apply(Event::Message(
            Decoded::AckNak(AckNak { class: 6, id: 0x8a }),
            now,
        ));
        assert_eq!(model.status, "The receiver rejected message 0x06 0x8a");
        assert_eq!(model.counts.total(), 2);
        model.apply(Event::RecordingStarted(PathBuf::from("a.ubx")));
        assert_eq!(model.recording, Some(PathBuf::from("a.ubx")));
        model.apply(Event::Stats(StreamStats {
            bytes_read: 10,
            reader: ReaderStats::default(),
            dropped_events: 0,
            recorded_bytes: 7,
        }));
        assert_eq!(model.recorded_bytes, 7);
        model.apply(Event::RecordingStopped {
            path: PathBuf::from("a.ubx"),
            bytes: 9,
        });
        assert_eq!(model.recording, None);
        assert_eq!(model.recorded_bytes, 9);
        assert!(model.apply(Event::Disconnected("Disconnected: gone".to_owned())));
        assert!(!model.connected);
        assert_eq!(model.status, "Disconnected: gone");
    }

    #[test]
    fn recording_failure_shows_in_the_status() {
        let mut model = Model::new();
        model.apply(Event::RecordingStarted(PathBuf::from("a.ubx")));
        model.apply(Event::RecordingFailed(
            "Cannot write a.ubx: full".to_owned(),
        ));
        assert_eq!(model.recording, None);
        assert_eq!(model.status, "Cannot write a.ubx: full");
    }

    /// A model that is connected, with the startup requests of `requests` (tags 0, 1, ..).
    pub(crate) fn connected_model(requests: Vec<Request>) -> Model {
        let (issuer, startup) = tag_requests(requests);
        let mut model = Model::new();
        model.begin_connect("/dev/x", issuer, &startup);
        model
    }

    fn ack_event(tag: u64, outcome: AckOutcome, uncertain: bool) -> Event {
        Event::Report(RequestReport {
            tag: Tag::test(tag),
            class_id: Some((0x06, 0x8a)),
            outcome: RequestOutcome::Ack(outcome),
            uncertain,
        })
    }

    // The report of a request takes the purpose of its tag, not the place in a queue. A
    // report of an unknown tag still gets a text.
    #[test]
    fn report_events_give_the_status_of_the_request_with_that_tag() {
        let mut model = connected_model(vec![
            Request::MessagesOn(MessageSet::Gui),
            Request::MessagesOn(MessageSet::Raw),
        ]);
        // The second request is answered first: the text follows the tag.
        model.apply(ack_event(1, AckOutcome::Acked, false));
        assert_eq!(
            model.status,
            "Raw measurements in RAM: acknowledged by the receiver"
        );
        model.apply(ack_event(0, AckOutcome::Rejected, false));
        assert_eq!(
            model.status,
            "GUI messages in RAM: rejected by the receiver"
        );
        model.apply(ack_event(9, AckOutcome::NoAnswer, false));
        assert_eq!(
            model.status,
            "Message 0x06 0x8a: no answer from the receiver within 2 s"
        );
        model.apply(Event::SendFailed("busy".to_owned()));
        assert_eq!(model.status, "Cannot send a frame: busy");
    }

    // The NAK message and the report come in this order from the session; the report
    // gives the last status text.
    #[test]
    fn the_report_text_follows_the_nak_message() {
        let mut model = connected_model(vec![Request::MessagesOn(MessageSet::Gui)]);
        model.apply(Event::Message(
            Decoded::AckNak(AckNak { class: 6, id: 0x8a }),
            Instant::now(),
        ));
        model.apply(ack_event(0, AckOutcome::Rejected, false));
        assert_eq!(
            model.status,
            "GUI messages in RAM: rejected by the receiver"
        );
    }

    // The version poll gives no status text of its own, and the write of a frame that
    // does not wait is no news; a request that was not sent says why.
    #[test]
    fn sent_and_version_poll_reports_do_not_change_the_status_and_not_sent_does() {
        let mut model = connected_model(vec![
            Request::VersionPoll,
            Request::MessagesOn(MessageSet::Gui),
        ]);
        model.status = "before".to_owned();
        model.apply(Event::Report(RequestReport {
            tag: Tag::test(0),
            class_id: Some((0x0a, 0x04)),
            outcome: RequestOutcome::Sent,
            uncertain: false,
        }));
        assert_eq!(model.status, "before");
        model.apply(Event::Report(RequestReport {
            tag: Tag::test(1),
            class_id: None,
            outcome: RequestOutcome::NotSent("more than 64 items".to_owned()),
            uncertain: false,
        }));
        assert_eq!(
            model.status,
            "GUI messages in RAM: not sent: more than 64 items"
        );
    }

    #[test]
    fn live_messages_are_kept_and_counted() {
        let mut model = Model::new();
        let dop = Frame::new(0x01, 0x04, vec![0u8; 18]).unwrap();
        let now = Instant::now();
        model.apply(Event::Message(Decoded::from_frame(&dop), now));
        assert!(model.live.dop.is_some());
        assert_eq!(model.counts.total(), 1);
        model.begin_connect("/dev/x", TagIssuer::default(), &[]);
        assert!(model.live.dop.is_none(), "a new connection clears the data");
    }

    // An uncertain answer says so; "no answer" has no clause. The clause names a message,
    // not a write (a VALGET is a read).
    #[test]
    fn an_uncertain_answer_has_the_clause() {
        let mut model = connected_model(vec![
            Request::MessagesOn(MessageSet::Raw),
            Request::MessagesOn(MessageSet::Raw),
        ]);
        model.apply(ack_event(0, AckOutcome::Acked, true));
        assert_eq!(
            model.status,
            "Raw measurements in RAM: acknowledged by the receiver (not certain: an earlier message of the same kind had no answer)"
        );
        model.apply(ack_event(1, AckOutcome::Rejected, true));
        assert_eq!(
            model.status,
            "Raw measurements in RAM: rejected by the receiver (not certain: an earlier message of the same kind had no answer)"
        );
    }

    /// The number of points of each track.
    pub(crate) fn track_lengths(model: &Model) -> Vec<(TrackOrigin, usize)> {
        let tracks = model.tracks.tracks();
        tracks.iter().map(|t| (t.origin(), t.len())).collect()
    }

    /// One epoch of the receiver: NAV-PVT and NAV-HPPOSLLH with this `iTOW`.
    pub(crate) fn receiver_epoch(model: &mut Model, itow_ms: u32, fix_ok: bool) {
        let now = Instant::now();
        let pvt = crate::live_spp::tests::pvt(itow_ms, fix_ok, Some(1.0));
        model.apply(Event::Message(Decoded::NavPvt(Box::new(pvt)), now));
        model.apply(Event::Message(Decoded::NavHpPosLlh(hp(itow_ms, 1.0)), now));
    }

    /// An update of `run` with these events.
    fn spp_event(run: u32, events: Vec<rtklib2_stream::session::SessionEvent>) -> Event {
        Event::Spp(crate::live_spp::tests::update(run, events, Instant::now()))
    }

    pub(crate) fn solved_epoch() -> rtklib2_stream::session::SessionEvent {
        crate::live_spp::tests::solved(1.0, [RE_WGS84, 0.0, 0.0])
    }

    // An epoch without a fix, a solution of another run, a failed epoch and a solution
    // after the stop give no point; a solution before the stop in the same update does.
    #[test]
    fn the_tracks_take_each_position_of_the_current_run() {
        use crate::live_spp::tests::failed;
        use rtklib2_core::Error;
        use rtklib2_core::ephemeris::LiveNavigationError;
        use rtklib2_stream::session::SessionEvent;
        let mut model = connected_model(Vec::new());
        receiver_epoch(&mut model, 1000, false);
        model.apply(spp_event(1, vec![solved_epoch()]));
        assert_eq!(track_lengths(&model), []);
        receiver_epoch(&mut model, 2000, true);
        model.start_spp(SppRun::test(1));
        model.apply(spp_event(1, vec![solved_epoch(), solved_epoch()]));
        model.apply(spp_event(2, vec![solved_epoch()]));
        model.apply(spp_event(1, vec![failed(2.0, Error::NoObservations)]));
        let both = [(TrackOrigin::RAW, 1), (TrackOrigin::PROCESSED, 2)];
        assert_eq!(track_lengths(&model), both);
        let satellite = "G01".parse().expect("a satellite");
        let error = LiveNavigationError::HistoryFull { satellite };
        model.apply(spp_event(
            1,
            vec![solved_epoch(), SessionEvent::Stopped { error }],
        ));
        model.apply(spp_event(1, vec![solved_epoch()]));
        assert_eq!(
            track_lengths(&model),
            [(TrackOrigin::RAW, 1), (TrackOrigin::PROCESSED, 3)]
        );
    }

    // No two tracks of one run of the program have the same number: not those of two
    // connections and not those of a new run of rtklib2.
    #[test]
    fn every_new_track_has_its_own_number() {
        let mut model = Model::new();
        let mut seen = Vec::new();
        for round in 0..3 {
            match round {
                0 => (),
                1 => {
                    model.start_spp(SppRun::test(2));
                    model.tracks.clear(TrackOrigin::RAW);
                }
                _ => model.begin_connect("/dev/x", TagIssuer::default(), &[]),
            }
            for origin in [TrackOrigin::RAW, TrackOrigin::PROCESSED] {
                let point = TrackPoint::new(None, [6_378_137.0, 0.0, 0.0], SolutionKind::Single);
                model.tracks.push(origin, point, Instant::now());
            }
            seen.extend(model.tracks.tracks().iter().map(Track::id));
        }
        let count = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!((count, seen.len()), (6, 6));
    }

    /// The made-up places of the runs that must not mix: 40 m apart.
    const RUN_PLACES_M: [f64; 2] = [0.0, -40.0];

    /// Adds `count` points to the track of `origin`, 0.5 m apart to the east, `north`
    /// metres from latitude -10, longitude -20.
    fn push_run(model: &mut Model, origin: TrackOrigin, count: u8, north: f64) {
        let place = Geodetic::from_raw([-10f64.to_radians(), -20f64.to_radians(), 0.0]);
        let start = geodetic_to_ecef(&place).into_array();
        for i in 0..count {
            let east = 0.5 * f64::from(i) - 25.0;
            let offset = enu_to_ecef(&place, &EnuVector::from_raw([east, north, 0.0]));
            let offset = offset.into_array();
            let ecef = std::array::from_fn(|k| start[k] + offset[k]);
            let point = TrackPoint::new(None, ecef, SolutionKind::Single);
            model.tracks.push(origin, point, Instant::now());
        }
    }

    // A new run of rtklib2 and a new connection give new tracks: nothing of the drawing of
    // the old track stays, with more, as many or fewer points than before.
    #[test]
    fn a_new_track_is_drawn_from_its_own_points_only() {
        let camera = Camera {
            lat: -10f64.to_radians(),
            lon: -20f64.to_radians(),
            width_m: 200.0,
        };
        let size = egui::vec2(1000.0, 620.0);
        let projection = Projection::new(camera, egui::Rect::from_min_size(egui::Pos2::ZERO, size));
        let [a, b] = RUN_PLACES_M;
        for origin in [TrackOrigin::PROCESSED, TrackOrigin::RAW] {
            for count in [120, 50, 30] {
                let mut model = Model::new();
                let mut slot = None;
                model.start_spp(SppRun::test(1));
                push_run(&mut model, origin, 50, a);
                let track = &model.tracks.tracks()[0];
                let limits = Limits::shared(1);
                let old = Kept::update(&mut slot, camera, &projection, track, limits).clone();
                assert_eq!(old.marks.len(), 50);
                if origin == TrackOrigin::PROCESSED {
                    model.start_spp(SppRun::test(2));
                } else {
                    model.begin_connect("/dev/x", TagIssuer::default(), &[]);
                }
                push_run(&mut model, origin, count, b);
                let track = &model.tracks.tracks()[0];
                let kept = Kept::update(&mut slot, camera, &projection, track, limits);
                let fresh = Drawing::new(&projection, track, limits).thinned();
                assert_eq!(*kept, fresh, "{origin:?} {count}");
                // 40 m are 200 points of the view, 100 points are far from both places.
                assert!(kept.marks.iter().all(|m| m.y - old.marks[0].y > 100.0));
                for point in track.points() {
                    let at = projection.to_screen(point.ground()).expect("seen");
                    assert!(kept.marks.iter().any(|m| m.distance(at) <= 2.0));
                }
                assert_eq!(kept.marks.len(), usize::from(count), "{origin:?}");
            }
        }
    }

    // The life of the tracks: a new run starts a new track of rtklib2; a switch off, a
    // disconnect and the end of the thread keep both; a connection starts anew.
    #[test]
    fn the_tracks_stay_until_the_next_connection() {
        let mut model = connected_model(Vec::new());
        let filled = |model: &mut Model| {
            receiver_epoch(model, 1000, true);
            model.start_spp(SppRun::test(1));
            model.apply(spp_event(1, vec![solved_epoch()]));
        };
        let both = [(TrackOrigin::RAW, 1), (TrackOrigin::PROCESSED, 1)];
        filled(&mut model);
        model.spp.stop();
        assert_eq!(track_lengths(&model), both, "switch off");
        model.start_spp(SppRun::test(2));
        assert_eq!(track_lengths(&model), [(TrackOrigin::RAW, 1)], "new run");
        model.apply(spp_event(2, vec![solved_epoch()]));
        model.apply(Event::Disconnected("Disconnected: gone".to_owned()));
        assert_eq!(track_lengths(&model), both, "disconnect");
        model.thread_ended();
        assert_eq!(track_lengths(&model), both, "thread ended");
        model.begin_connect("/dev/x", TagIssuer::default(), &[]);
        assert_eq!(track_lengths(&model), [], "connect");
    }

    // The connect read has its own identity: a screen read and a later read that the
    // program makes are not taken for it, and each report reaches its own owner.
    #[test]
    fn the_connect_read_and_a_screen_read_each_reach_their_own_owner() {
        let (issuer, startup) = tag_requests(startup_requests(DeviceOptions::default()));
        let connect_tag = startup[0].0;
        assert!(matches!(startup[0].1, Request::Read(_)));
        let mut model = Model::new();
        model.begin_connect("/dev/x", issuer, &startup);
        // The screen reads all four layers while the connect read is still open.
        let screen = model.config.press_read(&mut model.tags);
        let ram_tag = screen[0].0;
        let eight: Vec<_> = connect_read_keys();
        let pairs: Vec<_> = eight
            .iter()
            .map(|id| {
                (
                    *id,
                    rtklib2_formats::ubx::cfg::RawValue::new(
                        rtklib2_formats::ubx::cfg::ValueSize::One,
                        1,
                    )
                    .unwrap(),
                )
            })
            .collect();
        let answer = |layer, items| {
            RequestOutcome::Read(ValGetResult {
                answer: Some(rtklib2_formats::ubx::cfg::ValGet {
                    layer,
                    position: 0,
                    items,
                }),
                outcome: AckOutcome::Acked,
            })
        };
        let report = |tag, outcome| {
            Event::Report(RequestReport {
                tag,
                class_id: None,
                outcome,
                uncertain: false,
            })
        };
        // The screen's RAM answer first: it is not the connect read.
        model.apply(report(ram_tag, answer(Layer::Ram, pairs.clone())));
        assert_eq!(
            model.status,
            "Reading the settings: acknowledged by the receiver"
        );
        assert!(model.config.has_ram_read());
        assert!(
            !model
                .config
                .preset_active(crate::config_model::Preset::MessagesBeforeConnect)
        );
        // Now the connect read: it fills `MessagesBeforeConnect` and has
        // its own status text.
        model.apply(report(connect_tag, answer(Layer::Ram, pairs)));
        assert_eq!(
            model.status,
            "Read at connect: acknowledged by the receiver"
        );
        assert!(
            model
                .config
                .preset_active(crate::config_model::Preset::MessagesBeforeConnect)
        );
        // A later read that the program makes is not the connect read: no owner takes
        // it, and the data of `MessagesBeforeConnect` do not change.
        let later = model.issue_tag();
        model.note_request(
            later,
            &Request::Read(ReadRequest {
                layer: Layer::Ram,
                keys: eight,
            }),
        );
        model.apply(report(later, read_failed()));
        assert_eq!(
            model.status,
            "Message: no answer from the receiver within 2 s"
        );
        assert!(
            model
                .config
                .preset_active(crate::config_model::Preset::MessagesBeforeConnect)
        );
    }

    fn read_failed() -> RequestOutcome {
        RequestOutcome::Read(ValGetResult {
            answer: None,
            outcome: AckOutcome::NoAnswer,
        })
    }

    // What the user sees when a startup request gets `NotSent`: "Connected" from
    // `Opened`, then the text of the report replaces it (the session sends `Opened`
    // first).
    #[test]
    fn a_startup_request_that_was_not_sent_shows_its_reason_after_connected() {
        let mut model = connected_model(vec![Request::MessagesOn(MessageSet::Gui)]);
        model.apply(Event::Opened);
        assert_eq!(model.status, "Connected");
        model.apply(Event::Report(RequestReport {
            tag: Tag::test(0),
            class_id: None,
            outcome: RequestOutcome::NotSent("more than 64 items".to_owned()),
            uncertain: false,
        }));
        assert_eq!(
            model.status,
            "GUI messages in RAM: not sent: more than 64 items"
        );
    }

    // The configuration screen waits while a request has no report. A disconnect, and a
    // thread that ends without the last event, both give every such request its
    // `NotSent`, so the screen is not blocked for ever.
    #[test]
    fn the_busy_state_ends_at_a_disconnect_and_at_the_end_of_the_thread() {
        for last in [
            Some(Event::Disconnected("Disconnected: gone".to_owned())),
            None,
        ] {
            let mut model = connected_model(vec![Request::VersionPoll]);
            let requests = model.config.press_read(&mut model.tags);
            assert_eq!(requests.len(), 4);
            assert!(model.config.busy());
            match last {
                Some(event) => {
                    model.apply(event);
                }
                None => model.thread_ended(),
            }
            assert!(!model.config.busy());
        }
    }

    // The model sends only polls after a report: a read-back is a `Read` by its type, and
    // a connect read of the program has no follow-up.
    #[test]
    fn the_model_follow_ups_after_a_report_are_reads_only() {
        let mut model = connected_model(startup_requests(DeviceOptions::default()));
        model.apply(Event::Report(RequestReport {
            tag: Tag::test(0),
            class_id: Some((0x06, 0x8b)),
            outcome: RequestOutcome::Read(ValGetResult {
                answer: None,
                outcome: AckOutcome::NoAnswer,
            }),
            uncertain: false,
        }));
        assert!(model.take_outbox().is_empty());
        assert_eq!(
            model.status,
            "Read at connect: no answer from the receiver within 2 s"
        );
    }

    // The view time is the time of the disconnect once the connection has ended.
    #[test]
    fn the_view_time_stops_at_the_disconnect() {
        let t0 = Instant::now();
        let mut model = Model::new();
        assert_eq!(model.view_time(t0), t0, "no disconnect: now");
        assert!(!model.has_ended());
        let at = |s: u64| t0 + Duration::from_secs(s);
        model.apply(Event::Message(
            Decoded::from_frame(&Frame::new(0x01, 0x04, vec![0u8; 18]).unwrap()),
            t0 - Duration::from_secs(1),
        ));
        let rows_before = model.counts.rows(t0);
        model.mark_ended(t0);
        assert!(model.has_ended());
        assert_eq!(model.view_time(at(10)), t0);
        // A message at t0 - 1 s shows "since last" 1.0 s also at t0 + 10 s.
        let rows_later = model.counts.rows(model.view_time(at(10)));
        assert_eq!(rows_later, rows_before);
        assert_eq!(rows_later[0].since_last, Duration::from_secs(1));
    }

    #[test]
    fn a_new_connection_clears_the_end_the_history_and_the_version() {
        let now = Instant::now();
        let mut model = Model::new();
        model.apply(Event::Message(ver_decoded(), now));
        model.apply(Event::Message(pvt_decoded(1000), now));
        model.mark_ended(now);
        assert!(model.mon_ver.is_some());
        assert_eq!(model.history.epochs(now).count(), 1);
        model.begin_connect("/dev/x", TagIssuer::default(), &[]);
        assert!(!model.has_ended());
        assert!(model.mon_ver.is_none());
        assert_eq!(model.history.epochs(now).count(), 0);
    }

    /// A NAV-PVT with this `iTOW` (3.15.13: 92 bytes, `iTOW` is the first U4).
    fn pvt_decoded(itow: u32) -> Decoded {
        let mut payload = vec![0u8; 92];
        payload[..4].copy_from_slice(&itow.to_le_bytes());
        Decoded::from_frame(&Frame::new(0x01, 0x07, payload).unwrap())
    }

    // Two different `iTOW` values give two epoch samples; the same one twice gives one.
    #[test]
    fn nav_pvt_events_fill_the_history_once_for_each_itow() {
        let now = Instant::now();
        let mut model = Model::new();
        model.apply(Event::Message(pvt_decoded(1000), now));
        assert_eq!(model.history.epochs(now).count(), 1);
        model.apply(Event::Message(pvt_decoded(1000), now));
        assert_eq!(model.history.epochs(now).count(), 1);
        model.apply(Event::Message(pvt_decoded(2000), now));
        assert_eq!(model.history.epochs(now).count(), 2);
    }

    // An SPP update of the current run and a NAV-PVT of the same epoch give one difference
    // sample in the history, in both orders of arrival; an update of another run gives none;
    // the status text does not change and no request follows the event.
    #[test]
    fn spp_events_reach_the_model_and_pairs_reach_the_history() {
        use crate::live_spp::SppRun;
        use crate::live_spp::tests::{ecef, pvt as fix, solved, update};
        let now = Instant::now();
        let fix_message = |itow| Decoded::NavPvt(Box::new(fix(itow, true, Some(0.0))));
        let spp_event =
            |run| Event::Spp(update(run, vec![solved(1.0, ecef(1e-5, 0.0, 10.0))], now));
        // The NAV-PVT first.
        let mut model = connected_model(Vec::new());
        model.spp.start(SppRun::test(1));
        let status = model.status.clone();
        model.apply(Event::Message(fix_message(1000), now));
        assert_eq!(model.history.differences(now).count(), 0);
        let event = spp_event(1);
        assert_eq!(request_after_event(&event, DeviceOptions::default()), None);
        assert!(!model.apply(event));
        let samples: Vec<_> = model.history.differences(now).collect();
        assert_eq!(samples.len(), 1);
        // The point is 1e-5 deg north of the fix: 1.1057 m (test
        // `difference_of_a_point_north_at_the_equator` of `compare.rs`).
        assert!((samples[0].1.north - 1.1057).abs() < 1e-3, "{samples:?}");
        assert_eq!(model.status, status);
        // The solution first.
        let mut model = connected_model(Vec::new());
        model.spp.start(SppRun::test(1));
        model.apply(spp_event(1));
        assert_eq!(model.history.differences(now).count(), 0);
        model.apply(Event::Message(fix_message(1000), now));
        assert_eq!(model.history.differences(now).count(), 1);
        assert_eq!(model.status, status);
        // Another run: nothing.
        let mut model = connected_model(Vec::new());
        model.spp.start(SppRun::test(2));
        model.apply(Event::Message(fix_message(1000), now));
        model.apply(spp_event(1));
        assert_eq!(model.history.differences(now).count(), 0);
        assert!(model.spp.newest().is_none());
        assert!(model.take_outbox().is_empty());
    }

    #[test]
    fn terminal_spp_events_leave_the_receiver_model_running_without_current_pairs() {
        use crate::live_spp::SppRun;
        use crate::live_spp::tests::{ecef, pvt as fix, solved, update};
        use rtklib2_core::ephemeris::LiveNavigationError;
        use rtklib2_stream::session::SessionEvent;
        let now = Instant::now();
        let error = LiveNavigationError::HistoryFull {
            satellite: "G01".parse().unwrap(),
        };
        let mut model = connected_model(Vec::new());
        model.spp.start(SppRun::test(1));
        model.apply(Event::Spp(update(
            1,
            vec![solved(1.0, ecef(1e-5, 0.0, 10.0))],
            now,
        )));
        let status = model.status.clone();
        let terminal = Event::Spp(update(1, vec![SessionEvent::Stopped { error }], now));
        assert_eq!(
            request_after_event(&terminal, DeviceOptions::default()),
            None
        );
        assert!(!model.apply(terminal));
        model.apply(Event::Message(
            Decoded::NavPvt(Box::new(fix(1000, true, Some(0.0)))),
            now,
        ));
        assert!(
            model.live.pvt.is_some(),
            "receiver messages still reach the model"
        );
        assert_eq!(model.history.differences(now).count(), 0);
        assert!(model.spp.newest().is_none());
        assert_eq!(model.spp.stopped(), Some(error));
        assert_eq!(model.status, status);
        assert!(model.take_outbox().is_empty());
    }

    // The status text of the old test: the version comes from the kept MON-VER.
    #[test]
    fn the_status_bar_text_comes_from_the_kept_version() {
        let mut model = Model::new();
        model.apply(Event::Message(ver_decoded(), Instant::now()));
        let ver = model.mon_ver.as_ref().unwrap();
        assert_eq!(version_text(ver), "ZED-F9P, HPG 1.32");
    }

    #[test]
    fn thread_end_without_event_is_shown() {
        let mut model = Model::new();
        model.begin_connect("/dev/x", TagIssuer::default(), &[]);
        model.thread_ended();
        assert!(!model.connected);
        assert!(model.status.starts_with("Disconnected"));
    }
}
