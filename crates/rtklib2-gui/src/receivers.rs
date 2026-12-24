//! The receivers of the program. Data, connection and calculation of one receiver are
//! one value; the program holds a list of them, and one of them is selected.

use std::sync::mpsc::TryRecvError;
use std::time::Instant;

use crate::app::{DeviceOptions, request_after_event, wants_idle_repaint};
use crate::live_spp::{SppSwitch, SwitchStep, spp_outputs_request};
use crate::model::Model;
use crate::panels::config::ConfigButton;
use crate::position::RECEIVER_NAME;
use crate::session::{Command, Event, Request, SessionHandle, Tag};

/// The number of an entry of the list. A counter gives it, so that it is never used
/// twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ReceiverId(u64);

impl ReceiverId {
    /// The id of the entry that a new list starts with.
    pub(crate) const FIRST: ReceiverId = ReceiverId(0);
    /// The id of the second entry of a list.
    #[cfg(test)]
    pub(crate) const SECOND: ReceiverId = ReceiverId(1);
}

/// One receiver: what the program knows of it and the connection to it.
pub(crate) struct Receiver {
    id: ReceiverId,
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "only the tests read a name: no view shows it")
    )]
    name: String,
    /// The data of the connection.
    pub(crate) model: Model,
    /// The connection; `None` while no port is open. Only [`Receiver::send`] writes
    /// to it.
    session: Option<SessionHandle>,
    /// The switch "rtklib2 SPP". It stays across connections.
    pub(crate) spp_switch: SppSwitch,
}

impl Receiver {
    fn new(id: ReceiverId) -> Receiver {
        Receiver {
            id,
            name: RECEIVER_NAME.to_owned(),
            model: Model::of(id),
            session: None,
            spp_switch: SppSwitch::new(),
        }
    }

    /// True while a connection thread is kept.
    pub(crate) fn has_session(&self) -> bool {
        self.session.is_some()
    }

    /// Takes the connection whose thread has started, and starts the calculation when
    /// its switch is on.
    pub(crate) fn attach(&mut self, session: SessionHandle) {
        self.session = Some(session);
        let steps = self.spp_switch.on_connect();
        self.do_spp_steps(steps);
    }

    /// Takes `session` as the connection, with no step of its own.
    #[cfg(test)]
    pub(crate) fn set_session(&mut self, session: SessionHandle) {
        self.session = Some(session);
    }

    /// Sends a command. Without a session nothing is sent.
    pub(crate) fn send(&mut self, command: Command) {
        if let Some(session) = &self.session
            && !session.send(command)
        {
            self.model.status = "The connection thread has ended".to_owned();
        }
    }

    /// Queues requests that the model made, in order.
    fn queue_all(&mut self, requests: Vec<(Tag, Request)>) {
        for (tag, request) in requests {
            self.send(Command::Queue(tag, request));
        }
    }

    /// Queues a request of the program itself (not of a user action) and notes what it
    /// is for.
    fn queue_automatic(&mut self, request: Request) {
        if self.session.is_some() {
            let tag = self.model.issue_tag();
            self.model.note_request(tag, &request);
            self.send(Command::Queue(tag, request));
        }
    }

    /// Does the steps of the SPP switch. `RawOutputsOn` is the one request that the SPP
    /// code makes (the RAM-only VALSET of the two message outputs).
    pub(crate) fn do_spp_steps(&mut self, steps: Vec<SwitchStep>) {
        for step in steps {
            match step {
                SwitchStep::Start(run) => {
                    self.model.start_spp(run);
                    self.send(Command::StartSpp(run));
                }
                SwitchStep::Stop => {
                    self.model.spp.stop();
                    self.send(Command::StopSpp);
                }
                SwitchStep::RawOutputsOn => self.queue_automatic(spp_outputs_request()),
                SwitchStep::Change(run) => {
                    self.model.change_spp(run, Instant::now());
                    self.send(Command::ChangeSpp(run));
                }
            }
        }
    }

    /// A button of the configuration screen that needs tags. The model builds the
    /// requests; only these three buttons can, with the confirm of a dialog.
    pub(crate) fn do_config_button(&mut self, button: ConfigButton) {
        if self.session.is_none() {
            return;
        }
        let model = &mut self.model;
        let requests = match button {
            ConfigButton::Read => model.config.press_read(&mut model.tags),
            ConfigButton::Write => model.config.press_write(&mut model.tags),
            ConfigButton::ConfirmOk => model.config.confirm_ok(&mut model.tags),
        };
        self.queue_all(requests);
    }

    /// The events that wait, and whether the thread has ended.
    fn drain(&self) -> (Vec<Event>, bool) {
        let mut events = Vec::new();
        if let Some(session) = &self.session {
            loop {
                match session.try_recv() {
                    Ok(event) => events.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return (events, true),
                }
            }
        }
        (events, false)
    }

    /// Takes `events` in order, each with the requests that follow it. `thread_gone`:
    /// the connection thread has ended.
    fn take(&mut self, events: Vec<Event>, thread_gone: bool, options: DeviceOptions) {
        let mut ended = false;
        for event in events {
            let automatic = request_after_event(&event, options);
            ended |= self.model.apply(event);
            if let Some(request) = automatic {
                self.queue_automatic(request);
            }
            let follow_up = self.model.take_outbox();
            self.queue_all(follow_up);
        }
        if thread_gone {
            if self.model.connected {
                self.model.thread_ended();
            }
            ended = true;
        }
        if ended {
            self.model.mark_ended(Instant::now());
            self.session = None;
        }
    }

    /// Takes what the connection has to give. True when the window must be painted
    /// again without input.
    pub(crate) fn poll(&mut self, options: DeviceOptions, now: Instant) -> bool {
        let (events, thread_gone) = self.drain();
        self.take(events, thread_gone, options);
        wants_idle_repaint(self.session.is_some(), &self.model.live, now)
            || self.model.spp.any_fresh(now)
    }
}

#[cfg(all(test, debug_assertions))]
impl Receivers {
    /// Adds an entry, selects it and gives its id.
    pub(crate) fn add_selected(&mut self) -> ReceiverId {
        self.selected = self.add();
        self.selected
    }

    pub(crate) fn select(&mut self, id: ReceiverId) {
        self.selected = id;
    }
}

/// The list of receivers. There is always one entry, and one is selected.
pub(crate) struct Receivers {
    list: Vec<Receiver>,
    selected: ReceiverId,
    next: u64,
}

impl Receivers {
    /// One entry, selected.
    pub(crate) fn new() -> Receivers {
        let mut receivers = Receivers {
            list: Vec::new(),
            selected: ReceiverId::FIRST,
            next: 0,
        };
        receivers.selected = receivers.add();
        receivers
    }

    /// Adds an entry at the end and gives its id. The selection stays.
    fn add(&mut self) -> ReceiverId {
        let id = ReceiverId(self.next);
        self.next += 1;
        self.list.push(Receiver::new(id));
        id
    }

    /// Takes the entry with `id` out; the last one stays.
    #[cfg(test)]
    fn remove(&mut self, id: ReceiverId) {
        if self.list.len() > 1 {
            self.list.retain(|one| one.id != id);
        }
    }

    /// The place of the selected entry.
    fn selected_place(&self) -> usize {
        let place = self.list.iter().position(|one| one.id == self.selected);
        place.unwrap_or(0)
    }

    /// The selected entry.
    pub(crate) fn selected(&self) -> &Receiver {
        &self.list[self.selected_place()]
    }

    /// The entry with `id`.
    pub(crate) fn get(&self, id: ReceiverId) -> Option<&Receiver> {
        self.list.iter().find(|one| one.id == id)
    }

    /// The selected entry, to change it.
    pub(crate) fn selected_mut(&mut self) -> &mut Receiver {
        let place = self.selected_place();
        &mut self.list[place]
    }

    /// Takes what each connection has to give. True when the window must be painted
    /// again without input for one of them.
    pub(crate) fn poll(&mut self, options: DeviceOptions, now: Instant) -> bool {
        let polled = self.list.iter_mut().map(|one| one.poll(options, now));
        polled.fold(false, |any, this| any | this)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::mpsc;

    use rtklib2_formats::ubx::Frame;
    use rtklib2_formats::ubx::cfg::{AckOutcome, ValGetResult};
    use rtklib2_formats::ubx::nav::{UtcDate, UtcTime};

    use super::*;
    use crate::live_spp::tests::{ecef, pvt, solved, update};
    use crate::live_spp::{RecordsCopy, SppRun};
    use crate::message::Decoded;
    use crate::model::tests::{hp, track_lengths, ver_decoded};
    use crate::satellites::tests::{at_clock, day_records};
    use crate::satellites::{Entry, SatelliteKey};
    use crate::session::{RequestOutcome, RequestReport, TagIssuer};
    use crate::track::{SolutionKind, TrackOrigin, TrackPoint};

    /// A list with the two entries A and B, and their ids; B is selected.
    fn two() -> (Receivers, ReceiverId, ReceiverId) {
        let mut receivers = Receivers::new();
        let a = receivers.selected().id;
        let b = receivers.add();
        receivers.selected = b;
        (receivers, a, b)
    }

    fn entry(receivers: &mut Receivers, id: ReceiverId) -> &mut Receiver {
        let found = receivers.list.iter_mut().find(|one| one.id == id);
        found.expect("an entry")
    }

    /// The ends of a connection with no thread, as the test holds them. Without the
    /// sender of the events the thread counts as gone.
    type Ends = (mpsc::Receiver<Command>, mpsc::SyncSender<Event>);

    /// Gives `receiver` such a connection and a model that is connected. A test keeps
    /// the ends in a value that is declared after the list, so that the sender is
    /// dropped before the handle.
    fn connect(receiver: &mut Receiver) -> Ends {
        let (session, commands, events) = SessionHandle::fed();
        receiver.set_session(session);
        receiver
            .model
            .begin_connect("/dev/x", TagIssuer::default(), &[]);
        (commands, events)
    }

    /// NAV-PVT, NAV-HPPOSLLH, a solution of rtklib2 with broadcast records, and MON-VER
    /// of one epoch.
    fn epoch(at: Instant) -> Vec<Event> {
        // With date and time: the time is 1 s of its week, before the stored records.
        let mut fix = pvt(1000, true, Some(0.0));
        fix.utc_date = Some(UtcDate {
            year: 2026,
            month: 10,
            day: 27,
        });
        fix.utc_time = Some(UtcTime {
            hour: 0,
            minute: 0,
            second: 0,
            fraction_s: 0.0,
        });
        let mut computed = update(1, vec![solved(1.0, ecef(1e-5, 0.0, 10.0))], at);
        computed.records = Some(RecordsCopy(Box::new(day_records())));
        vec![
            Event::Message(Decoded::NavPvt(Box::new(fix)), at),
            Event::Message(Decoded::NavHpPosLlh(hp(1000, 0.0)), at),
            Event::Spp(computed),
            Event::Message(ver_decoded(), at),
        ]
    }

    /// Whether the records of `one` give Galileo satellite 23 a place in the first hour
    /// of the stored day.
    fn has_records(one: &Receiver) -> bool {
        let key = SatelliteKey {
            gnss_id: 2,
            sv_id: 23,
        };
        let satellite = Entry {
            key,
            satellite: rtklib2_formats::ubx::ids::satellite(key.gnss_id, key.sv_id),
            cno_dbhz: 40,
            used: true,
            angles: None,
        };
        let time = Some(at_clock(0, 30, 0.0));
        one.model.satellites.place(&satellite, None, time).is_some()
    }

    /// Messages, epochs, differences, tracks, whether the version came, whether there
    /// are records and whether there is a time of the receiver.
    fn data(one: &Receiver, now: Instant) -> (u64, usize, usize, usize, bool, bool, bool) {
        let model = &one.model;
        (
            model.counts.total(),
            model.history.epochs(now).count(),
            model.history.differences(now).count(),
            model.tracks.tracks().len(),
            model.mon_ver.is_some(),
            has_records(one),
            model.satellites.time(now).is_some(),
        )
    }

    #[test]
    fn r1_the_data_of_one_receiver_do_not_reach_another() {
        let now = Instant::now();
        let (mut receivers, a, b) = two();
        let mut alone = Receivers::new();
        let _ends = [entry(&mut receivers, a), alone.selected_mut()].map(|one| {
            let ends = connect(one);
            one.model.start_spp(SppRun::test(1));
            for event in epoch(now) {
                ends.1.send(event).expect("room");
            }
            ends
        });
        receivers.poll(DeviceOptions::default(), now);
        alone.poll(DeviceOptions::default(), now);
        let one = data(alone.selected(), now);
        assert_eq!(one, (3, 1, 1, 2, true, true, true), "r1 one receiver");
        assert_eq!(data(entry(&mut receivers, a), now), one, "r1 A");
        let none = (0, 0, 0, 0, false, false, false);
        assert_eq!(data(entry(&mut receivers, b), now), none, "r1 B");
        let of_a = [(TrackOrigin::Raw(a), 1), (TrackOrigin::Processed(a), 1)];
        assert_eq!(track_lengths(&entry(&mut receivers, a).model), of_a, "r1");
    }

    /// A short name for each command.
    fn kind(command: &Command) -> &'static str {
        match command {
            Command::Queue(..) => "queue",
            Command::StartRecording(_) => "record",
            Command::StopRecording => "stop recording",
            Command::StartSpp(_) => "start",
            Command::StopSpp => "stop",
            Command::ChangeSpp(_) => "weight",
            Command::Disconnect => "disconnect",
        }
    }

    /// Every command that the program has for one receiver.
    fn each_command(one: &mut Receiver) {
        one.send(Command::StartRecording(PathBuf::from("a.ubx")));
        one.send(Command::StopRecording);
        let steps = one.spp_switch.set(true, true);
        one.do_spp_steps(steps);
        let weighted = !one.spp_switch.is_weighted();
        let steps = one.spp_switch.set_weight(weighted, true);
        one.do_spp_steps(steps);
        let steps = one.spp_switch.set(false, true);
        one.do_spp_steps(steps);
        one.do_config_button(ConfigButton::Read);
        one.send(Command::Disconnect);
    }

    #[test]
    fn r2_each_command_goes_to_the_connection_of_its_own_receiver() {
        let (mut receivers, a, b) = two();
        let (of_a, _events_a) = connect(entry(&mut receivers, a));
        let (of_b, _events_b) = connect(entry(&mut receivers, b));
        each_command(entry(&mut receivers, a));
        let sent: Vec<&str> = of_a.try_iter().map(|command| kind(&command)).collect();
        // One request for the raw outputs and the reads of four layers.
        let expected = [
            "record",
            "stop recording",
            "start",
            "queue",
            "weight",
            "stop",
            "queue",
            "queue",
            "queue",
            "queue",
            "disconnect",
        ];
        assert_eq!(sent, expected, "r2 A");
        assert_eq!(of_b.try_iter().count(), 0, "r2 B");
    }

    /// The report of a read with no answer.
    fn no_answer(tag: Tag) -> Event {
        Event::Report(RequestReport {
            tag,
            class_id: None,
            outcome: RequestOutcome::Read(ValGetResult {
                answer: None,
                outcome: AckOutcome::NoAnswer,
            }),
            uncertain: false,
        })
    }

    #[test]
    fn r3_a_report_reaches_only_the_receiver_that_asked() {
        let (mut receivers, a, b) = two();
        let mut tags = Vec::new();
        let ends = [a, b].map(|id| {
            let (commands, events) = connect(entry(&mut receivers, id));
            entry(&mut receivers, id).do_config_button(ConfigButton::Read);
            let asked = commands.try_iter().filter_map(|command| match command {
                Command::Queue(tag, _) => Some(tag),
                _ => None,
            });
            tags.push(asked.collect::<Vec<_>>());
            (commands, events)
        });
        assert_eq!(tags[0], tags[1], "r3 both have the same tag numbers");
        let status = entry(&mut receivers, b).model.status.clone();
        for &tag in &tags[0] {
            ends[0].1.send(no_answer(tag)).expect("room");
        }
        receivers.poll(DeviceOptions::default(), Instant::now());
        assert!(!entry(&mut receivers, a).model.config.busy(), "r3 A");
        assert!(entry(&mut receivers, b).model.config.busy(), "r3 B");
        assert_eq!(entry(&mut receivers, b).model.status, status, "r3 B");
    }

    // A third entry is selected, so that what goes to the selected one instead of its
    // own receiver is seen.
    #[test]
    fn r4_the_end_of_one_receiver_leaves_the_other_as_it_is() {
        let (mut receivers, a, b) = two();
        receivers.selected = receivers.add();
        let (_of_b, events_b) = connect(entry(&mut receivers, b));
        let status = entry(&mut receivers, b).model.status.clone();
        let other_stays = |receivers: &mut Receivers| {
            let other = entry(receivers, b);
            assert!(other.has_session() && other.model.connected, "r4 B");
            assert_eq!(other.model.status, status, "r4 B");
        };
        // An event of B waits while A ends.
        let waits = Event::Message(ver_decoded(), Instant::now());
        events_b.send(waits).expect("room");
        // The last event of A, then the end of its channel.
        let (_of_a, events) = connect(entry(&mut receivers, a));
        let last = Event::Disconnected("Disconnected: gone".to_owned());
        events.send(last).expect("room");
        drop(events);
        receivers.poll(DeviceOptions::default(), Instant::now());
        let ended = entry(&mut receivers, a);
        assert!(!ended.has_session() && ended.model.has_ended(), "r4 A");
        assert_eq!(ended.model.status, "Disconnected: gone", "r4 A");
        other_stays(&mut receivers);
        assert_eq!(entry(&mut receivers, b).model.counts.total(), 1, "r4 B");
        // Again A, now with a thread that is gone with no last event.
        drop(connect(entry(&mut receivers, a)).1);
        receivers.poll(DeviceOptions::default(), Instant::now());
        let ended = entry(&mut receivers, a);
        assert!(!ended.has_session() && ended.model.has_ended(), "r4 A");
        let gone = "Disconnected: the connection thread ended";
        assert_eq!(ended.model.status, gone, "r4 A");
        other_stays(&mut receivers);
    }

    #[test]
    fn r5_a_full_channel_of_one_receiver_does_not_hold_back_another() {
        let now = Instant::now();
        let (mut receivers, a, b) = two();
        let (_of_a, events_a) = connect(entry(&mut receivers, a));
        let (_of_b, events_b) = connect(entry(&mut receivers, b));
        let message = || Event::Message(ver_decoded(), now);
        // The channel of a session holds 1,024 events.
        for _ in 0..1024 {
            events_a.try_send(message()).expect("room");
        }
        assert!(events_a.try_send(message()).is_err(), "r5 A is full");
        events_b.send(message()).expect("room");
        receivers.poll(DeviceOptions::default(), now);
        assert_eq!(entry(&mut receivers, b).model.counts.total(), 1, "r5 B");
        assert_eq!(entry(&mut receivers, a).model.counts.total(), 1024, "r5 A");
    }

    // Both threads are gone: the poll of the second one comes after the end of the
    // first one.
    #[test]
    fn r4_one_poll_takes_every_receiver_also_after_one_has_ended() {
        let (mut receivers, a, b) = two();
        // The senders of the events are dropped here.
        drop(connect(entry(&mut receivers, a)).1);
        drop(connect(entry(&mut receivers, b)).1);
        receivers.poll(DeviceOptions::default(), Instant::now());
        for id in [a, b] {
            assert!(entry(&mut receivers, id).model.has_ended(), "r4 {id:?}");
        }
    }

    // A value of one receiver that is not stale asks for the next frame; the others are
    // polled all the same.
    #[test]
    fn a_fresh_value_of_any_receiver_asks_for_a_new_frame() {
        let now = Instant::now();
        for fresh in [0, 1] {
            let (mut receivers, a, b) = two();
            let ids = [a, b];
            let dop = Frame::new(0x01, 0x04, vec![0u8; 18]).expect("a frame");
            let message = Event::Message(Decoded::from_frame(&dop), now);
            entry(&mut receivers, ids[fresh]).model.apply(message);
            drop(connect(entry(&mut receivers, ids[1 - fresh])).1);
            assert!(receivers.poll(DeviceOptions::default(), now), "{fresh}");
            let other = entry(&mut receivers, ids[1 - fresh]);
            assert!(other.model.has_ended(), "{fresh}");
        }
        assert!(!Receivers::new().poll(DeviceOptions::default(), now));
    }

    #[test]
    fn r6_an_id_is_never_used_again() {
        let (mut receivers, a, b) = two();
        assert_eq!(entry(&mut receivers, b).name, "Receiver");
        let point = TrackPoint::new(None, [6_378_137.0, 0.0, 0.0], SolutionKind::Single);
        let model = &mut entry(&mut receivers, b).model;
        model
            .tracks
            .push(TrackOrigin::Raw(b), point, Instant::now());
        receivers.remove(b);
        let new = receivers.add();
        assert!(new != a && new != b, "r6 {new:?}");
        assert!(receivers.get(b).is_none(), "r6 the removed one");
        let tracks = entry(&mut receivers, new).model.tracks.tracks();
        assert!(
            tracks
                .iter()
                .all(|track| track.origin().receiver() != Some(b))
        );
    }

    #[test]
    fn r7_a_receiver_without_a_connection_sends_nothing() {
        let mut receivers = Receivers::new();
        let one = receivers.selected_mut();
        let status = one.model.status.clone();
        each_command(one);
        one.queue_automatic(spp_outputs_request());
        one.do_config_button(ConfigButton::Write);
        one.do_config_button(ConfigButton::ConfirmOk);
        assert!(!one.has_session() && !one.model.config.busy(), "r7");
        assert_eq!(one.model.status, status, "r7");
        assert_eq!(one.model.issue_tag(), Tag::test(0), "r7 no tag was used");
    }
}
