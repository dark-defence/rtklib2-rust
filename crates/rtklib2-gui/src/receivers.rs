//! The receivers of the program. Data, connection and calculation of one receiver are
//! one value; the program holds a list of them, and one of them is selected.

use std::path::{Path, PathBuf};
use std::sync::mpsc::TryRecvError;
use std::time::Instant;

use rtklib2_core::time::Time;
use rtklib2_formats::ubx::nav_sat::NavSat;

use crate::app::{DeviceOptions, request_after_event, wants_idle_repaint};
use crate::corrections::{Corrections, ENDED_STATUS, State};
use crate::layers::Source;
use crate::live_spp::{SppSwitch, SwitchStep, spp_outputs_request};
use crate::message::Latest;
use crate::model::{Model, STATUS_CONNECTED, STATUS_NOT_CONNECTED};
use crate::open::OpenFile;
use crate::panels::config::ConfigButton;
use crate::position::{Names, RECEIVER_NAME};
use crate::recording::{self, Again, NOTHING_SENT_TEXT, Plot, Recording, UNWEIGHTED_TAIL};
use crate::replay::{Replay, Timeline, Wake};
use crate::satellites::Satellites;
use crate::satellites::past::Past;
use crate::session::{
    Command, DISCONNECTED_TEXT, EVENT_CHANNEL_SIZE, Event, Request, SessionHandle, Tag,
};
use crate::solution_file;
use crate::track::{LIVE_POINTS_ALL, TrackOrigin, live_limit};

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

    /// The number of the entry, from 0.
    pub(crate) fn number(self) -> usize {
        usize::try_from(self.0).unwrap_or(usize::MAX)
    }
}

/// At most this many receivers and recordings are in the list (start value,
/// `untested`).
pub(crate) const RECEIVERS_MAX: usize = 8;

/// Said when a recording finds no room in the list.
pub(crate) const FULL_TEXT: &str = "8 receivers and recordings are open. Close one first.";

/// Said when something shall be sent to the entry of a recording.
const NOT_SENT_TEXT: &str = "Not sent: a recording has no receiver.";

/// The most characters of a name that the user types.
const NAME_CHARS_MAX: usize = 24;

/// The name that `typed` gives: without control characters, line breaks and spaces at
/// its ends, and at most [`NAME_CHARS_MAX`] characters. `None` for an empty one.
fn cleaned_name(typed: &str) -> Option<String> {
    let kept: String = typed
        .chars()
        .filter(|&c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'))
        .collect();
    let cut: String = kept.trim().chars().take(NAME_CHARS_MAX).collect();
    let name = cut.trim_end().to_owned();
    (!name.is_empty()).then_some(name)
}

/// `name`, or `name` with the first number from 2 on that no name of `others` has.
fn unused_name(name: String, others: &[&str]) -> String {
    if !others.contains(&name.as_str()) {
        return name;
    }
    let mut numbered = (2u32..).map(|number| format!("{name} ({number})"));
    let free = numbered.find(|one| !others.contains(&one.as_str()));
    free.unwrap_or(name)
}

/// How the paths of one port can differ on a system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PortSystem {
    /// A link names the same device.
    Linux,
    /// `/dev/tty.` and `/dev/cu.` name the same device.
    MacOs,
    /// Upper and lower case and the prefix `\\.\` name the same port.
    Windows,
    /// Only an equal path is the same port.
    Other,
}

impl PortSystem {
    /// The system that the program runs on.
    pub(crate) const HERE: PortSystem = if cfg!(target_os = "macos") {
        PortSystem::MacOs
    } else if cfg!(target_os = "linux") {
        PortSystem::Linux
    } else if cfg!(windows) {
        PortSystem::Windows
    } else {
        PortSystem::Other
    };

    /// The one form of the paths of the port at `path`.
    fn port_of(self, path: &str) -> String {
        match self {
            PortSystem::Linux => std::fs::canonicalize(path).map_or_else(
                |_| path.to_owned(),
                |real| real.to_string_lossy().into_owned(),
            ),
            PortSystem::MacOs => path
                .strip_prefix("/dev/tty.")
                .map_or_else(|| path.to_owned(), |device| format!("/dev/cu.{device}")),
            PortSystem::Windows => {
                let name = path.strip_prefix(r"\\.\").unwrap_or(path);
                name.to_ascii_lowercase()
            }
            PortSystem::Other => path.to_owned(),
        }
    }

    /// True when `a` and `b` name one port.
    pub(crate) fn same_port(self, a: &str, b: &str) -> bool {
        a == b || self.port_of(a) == self.port_of(b)
    }
}

/// The name of the track without the weight of the receiver `head`.
fn unweighted_name(head: &str) -> String {
    format!("{head}{UNWEIGHTED_TAIL}")
}

/// A recording that has ended.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Recorded {
    /// The absolute path of the file.
    pub(crate) path: PathBuf,
    pub(crate) bytes: u64,
}

impl Recorded {
    /// The recording at `path`; `None` for a file with no bytes. The path is made
    /// absolute now, so that a later change of the working folder does not matter.
    fn of(path: &Path, bytes: u64) -> Option<Recorded> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        (bytes > 0).then_some(Recorded { path, bytes })
    }

    /// The recording at `path` that ended with no count of its bytes: the file
    /// system says how large it is.
    fn on_disk(path: &Path) -> Option<Recorded> {
        Recorded::of(path, std::fs::metadata(path).ok()?.len())
    }
}

/// Where the data of an entry comes from. Only a port can be written to.
enum Link {
    None,
    /// The open port: the connection, and its path.
    Port {
        session: SessionHandle,
        path: String,
    },
    /// A file that is only read.
    Recording(Recording),
}

/// One receiver: what the program knows of it and the connection to it.
pub(crate) struct Receiver {
    id: ReceiverId,
    names: Names,
    /// The name of the track without the weight by signal strength.
    unweighted_name: String,
    /// The text of the failure that ended the last connection, until the next one.
    error: Option<String>,
    /// The connection or the recording. Only [`Receiver::send`] writes to a connection.
    link: Link,
    /// The tracks of a recording as the plots take them.
    plots: Vec<Plot>,
    /// The data of the connection or of the recording.
    pub(crate) model: Model,
    /// The boxes of the view rtklib2. They stay across connections.
    pub(crate) spp_switch: SppSwitch,
    /// The newest recording that has ended with bytes. It stays across connections.
    last_recording: Option<Recorded>,
    /// The connection to a caster and its data. It stays across connections.
    pub(crate) corrections: Corrections,
}

impl Receiver {
    fn new(id: ReceiverId, name: String) -> Receiver {
        Receiver {
            id,
            unweighted_name: unweighted_name(&name),
            names: Names::new(name),
            error: None,
            link: Link::None,
            plots: Vec::new(),
            model: Model::of(id),
            spp_switch: SppSwitch::new(),
            last_recording: None,
            corrections: Corrections::default(),
        }
    }

    pub(crate) fn id(&self) -> ReceiverId {
        self.id
    }

    #[cfg(all(test, debug_assertions))]
    pub(crate) fn names(&self) -> &Names {
        &self.names
    }

    pub(crate) fn name(&self) -> &str {
        &self.names.head
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The newest recording of the receiver that has ended with bytes.
    pub(crate) fn last_recording(&self) -> Option<&Recorded> {
        self.last_recording.as_ref()
    }

    /// Takes the recording that `event` ends, when the file holds bytes. Call it before
    /// the model takes the event: a failure names no file, and the model forgets it.
    fn note_recording(&mut self, event: &Event) {
        let ended = match event {
            Event::RecordingStopped { path, bytes } => Recorded::of(path, *bytes),
            Event::RecordingFailed(_) => self.cut_recording(),
            _ => None,
        };
        if ended.is_some() {
            self.last_recording = ended;
        }
    }

    /// The recording that is written now, as far as it got.
    fn cut_recording(&self) -> Option<Recorded> {
        Recorded::on_disk(self.model.recording.as_deref()?)
    }

    /// The recording of the entry; `None` for a receiver.
    pub(crate) fn recording(&self) -> Option<&Recording> {
        match &self.link {
            Link::Recording(recording) => Some(recording),
            Link::None | Link::Port { .. } => None,
        }
    }

    /// The time of the values that the views show, and the time at which they
    /// are seen, at `now` of the program. A recording is seen at its moment, or at its
    /// end, so that nothing of it is old only because it was recorded long ago.
    pub(crate) fn times(&self, now: Instant) -> (Instant, Instant) {
        let view_time = self.model.view_time(now);
        match self.link {
            Link::Recording(_) => {
                let shown = self.replay().and_then(Replay::shown);
                let at = shown.map_or(view_time, |(_, at)| at);
                (at, at)
            }
            Link::None | Link::Port { .. } => (view_time, now),
        }
    }

    /// The moments of a recording that was read.
    pub(crate) fn replay(&self) -> Option<&Replay> {
        self.recording()?.replay.as_deref()
    }

    /// The epochs over which the time bar goes while this entry is selected; `None`
    /// for a receiver, for a recording that was not read and for one that has no two
    /// epochs to choose from.
    pub(crate) fn timeline(&self) -> Option<Timeline> {
        let timeline = self.replay().map(Replay::timeline);
        timeline.filter(|timeline| timeline.has_choice()).cloned()
    }

    /// Wishes the views of a recording to show it at `to`; `None`: at its end.
    pub(crate) fn show_moment(&mut self, to: Option<Time>, wake: Wake) {
        // Without a bar of its own a recording is shown at its end.
        let to = to.filter(|_| self.timeline().is_some());
        if let Link::Recording(recording) = &mut self.link {
            recording.wish(to, &mut self.model, wake);
        }
    }

    /// The tracks of a recording for the plots; a receiver has none.
    pub(crate) fn plots(&self) -> impl Iterator<Item = (TrackOrigin, &OpenFile)> {
        self.plots.iter().map(|plot| (plot.origin, &plot.file))
    }

    fn follow_plots(&mut self) {
        if self.recording().is_some() {
            let name = &self.names.head;
            recording::follow_plots(&mut self.plots, &self.model.tracks, self.id, name);
        }
    }

    /// Whether **Compute without weight** can be asked for: a recording with a position
    /// of rtklib2 that has no track without the weight, and with a file that is not
    /// known to have changed.
    pub(crate) fn offers_again(&self) -> bool {
        let Some(recording) = self.recording() else {
            return false;
        };
        let tracks = &self.model.tracks;
        matches!(recording.again, Again::Idle | Again::Failed(_))
            && tracks.has(TrackOrigin::Processed(self.id))
            && !tracks.has(TrackOrigin::Unweighted(self.id))
            && !recording
                .replay
                .as_ref()
                .is_some_and(|replay| replay.changed())
    }

    /// True while a connection thread is kept.
    pub(crate) fn has_session(&self) -> bool {
        matches!(self.link, Link::Port { .. })
    }

    /// Takes the connection whose thread has started, and starts the calculation when
    /// its switch is on.
    pub(crate) fn attach(&mut self, session: SessionHandle, path: &str) {
        let path = path.to_owned();
        self.corrections.set_port(Some(session.commands()));
        self.link = Link::Port { session, path };
        self.error = None;
        let steps = self.spp_switch.on_connect();
        self.do_spp_steps(steps);
    }

    /// The thread of a connection did not start.
    pub(crate) fn fail(&mut self, text: String) {
        self.error = Some(text.clone());
        self.model.status = text;
    }

    /// Takes `session` as the connection, with no step of its own.
    #[cfg(test)]
    pub(crate) fn set_session(&mut self, session: SessionHandle) {
        let path = String::new();
        self.corrections.set_port(Some(session.commands()));
        self.link = Link::Port { session, path };
    }

    /// Sends a command. Without a session nothing is sent.
    pub(crate) fn send(&mut self, command: Command) {
        match &self.link {
            Link::Port { session, .. } => {
                if !session.send(command) {
                    self.model.status = "The connection thread has ended".to_owned();
                }
            }
            Link::None => {}
            Link::Recording(_) => NOT_SENT_TEXT.clone_into(&mut self.model.status),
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
        if self.has_session() {
            let tag = self.model.issue_tag();
            self.model.note_request(tag, &request);
            self.send(Command::Queue(tag, request));
        }
    }

    /// Does the steps of the SPP switch. `RawOutputsOn` is the one request that the SPP
    /// code makes (the RAM-only VALSET of the two message outputs).
    pub(crate) fn do_spp_steps(&mut self, steps: Vec<SwitchStep>) {
        self.do_spp_steps_at(steps, Instant::now());
    }

    /// [`Receiver::do_spp_steps`] at the time `now` of the program.
    pub(crate) fn do_spp_steps_at(&mut self, steps: Vec<SwitchStep>, now: Instant) {
        // The position of a recording was computed when it was read; a step would
        // clear it.
        match self.link {
            Link::None | Link::Port { .. } => {}
            Link::Recording(_) => return,
        }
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
                    self.model.change_spp(run, now);
                    self.send(Command::ChangeSpp(run));
                }
            }
        }
    }

    /// A button of the configuration screen that needs tags. The model builds the
    /// requests; only these three buttons can, with the confirm of a dialog.
    pub(crate) fn do_config_button(&mut self, button: ConfigButton) {
        if !self.has_session() {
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

    /// The events that wait, at most [`EVENT_CHANNEL_SIZE`] so that a fast
    /// connection does not hold back the others, and whether the thread has ended.
    fn drain(&self) -> (Vec<Event>, bool) {
        let mut events = Vec::new();
        match &self.link {
            Link::Port { session, .. } => {
                while events.len() < EVENT_CHANNEL_SIZE {
                    match session.try_recv() {
                        Ok(event) => events.push(event),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => return (events, true),
                    }
                }
            }
            Link::None | Link::Recording(_) => {}
        }
        (events, false)
    }

    /// Takes `events` in order, each with the requests that follow it. `thread_gone`:
    /// the connection thread has ended.
    fn take(
        &mut self,
        events: Vec<Event>,
        thread_gone: bool,
        options: DeviceOptions,
        now: Instant,
    ) {
        let mut ended = false;
        for event in events {
            let automatic = request_after_event(&event, options);
            // The user's own Disconnect is no failure.
            if let Event::Disconnected(reason) = &event
                && reason != DISCONNECTED_TEXT
            {
                self.error = Some(reason.clone());
            }
            self.note_recording(&event);
            if let Event::Corrections(corrections) = &event {
                self.corrections.port_event(corrections);
            }
            ended |= self.model.apply(event);
            if let Some(request) = automatic {
                self.queue_automatic(request);
            }
            let follow_up = self.model.take_outbox();
            self.queue_all(follow_up);
        }
        if thread_gone {
            if let Some(cut) = self.cut_recording() {
                self.last_recording = Some(cut);
            }
            if self.model.connected {
                self.model.thread_ended();
                self.error = Some(self.model.status.clone());
            }
            ended = true;
        }
        if ended {
            self.model.mark_ended(now);
            self.link = Link::None;
            self.corrections.set_port(None);
        }
    }

    /// Takes what the connection or the reading of the recording has to give.
    pub(crate) fn poll(&mut self, options: DeviceOptions, now: Instant) -> Polled {
        if let Link::Recording(recording) = &mut self.link {
            let read = recording.poll();
            let new = read.is_some();
            if let Some((model, plots)) = read {
                self.model = *model;
                self.plots = plots;
            }
            if let Some(replay) = &mut recording.replay {
                replay.poll(&mut self.model);
            }
            let second = recording.poll_again();
            let second_new = second.is_some();
            if let Some(track) = second {
                self.model.tracks.take_in(track);
            }
            if new || second_new {
                self.follow_plots();
            }
            // Only the progress of a reading moves; the job of a moment wakes the
            // window by itself.
            let idle = self.recording().is_some_and(|recording| {
                recording.is_waiting()
                    || recording.is_reading()
                    || matches!(recording.again, Again::Waiting | Again::Running(_))
            });
            return Polled { idle, more: false };
        }
        // The card of a survey was drawn, or not, since the last call. Before the
        // events, so that an answer counts for the card of now.
        let survey = self.model.follow_survey_card();
        self.queue_all(survey.into_iter().collect());
        let forward = self.corrections.forward();
        let age_limit = self.model.follow_age_limit(forward, now);
        self.queue_all(age_limit.into_iter().collect());
        let (events, thread_gone) = self.drain();
        let more = events.len() == EVENT_CHANNEL_SIZE;
        self.take(events, thread_gone, options, now);
        if let Some(status) = self.corrections.poll(now) {
            self.model.status = status;
        }
        // The end of an earlier connection is old news while the caster is connected.
        if self.corrections.state == State::Connected && self.model.status.starts_with(ENDED_STATUS)
        {
            // What holds for the port of the receiver takes its place.
            let port = if self.model.connected {
                STATUS_CONNECTED
            } else {
                STATUS_NOT_CONNECTED
            };
            self.model.status = port.to_owned();
        }
        self.corrections.follow_fix(&self.model.live, now);
        let idle = wants_idle_repaint(self.has_session(), &self.model.live, now)
            || self.model.spp.any_fresh(now)
            || self.corrections.wants_repaint(now);
        Polled { idle, more }
    }
}

/// What one look at the connections leaves to do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Polled {
    /// The window must be painted again after a while without input.
    pub(crate) idle: bool,
    /// Events still wait, so the window must be painted again at once.
    pub(crate) more: bool,
}

/// What the map takes of the selected receiver besides its tracks.
pub(crate) struct SkyOf<'a> {
    pub(crate) satellites: &'a mut Satellites,
    pub(crate) past: &'a Past,
    pub(crate) sat: Option<&'a Latest<NavSat>>,
}

/// The list of receivers. There is always one entry, and one is selected.
pub(crate) struct Receivers {
    list: Vec<Receiver>,
    selected: ReceiverId,
    next: u64,
    /// The receivers that got a name with a number.
    named: u64,
    /// The most points of the tracks of all entries together.
    points_all: usize,
}

impl Receivers {
    /// One entry, selected.
    pub(crate) fn new() -> Receivers {
        let mut receivers = Receivers {
            list: Vec::new(),
            selected: ReceiverId::FIRST,
            next: 0,
            named: 0,
            points_all: LIVE_POINTS_ALL,
        };
        receivers.selected = receivers.add();
        receivers
    }

    /// Adds an entry of a receiver at the end and gives its id. The selection stays.
    /// The name has the next number; a number is not used again.
    fn add(&mut self) -> ReceiverId {
        self.named += 1;
        let name = format!("{RECEIVER_NAME} {}", self.named);
        self.push(name)
    }

    /// Adds an entry with `name`, or with a number behind it, at the end.
    fn push(&mut self, name: String) -> ReceiverId {
        let id = ReceiverId(self.next);
        self.next += 1;
        let name = unused_name(name, &self.names_but(id));
        self.list.push(Receiver::new(id, name));
        id
    }

    /// Adds an entry for the recording at `path`, selects it and gives its id;
    /// `base` stands for the first time of its messages. It is read in
    /// [`Receivers::poll`], one recording at a time. `None` when the list is
    /// full. An entry of a receiver is never used, also not an empty one.
    pub(crate) fn open_recording(&mut self, path: PathBuf, base: Instant) -> Option<ReceiverId> {
        if self.list.len() >= RECEIVERS_MAX {
            return None;
        }
        let id = self.push(solution_file::file_name(&path));
        self.select(id);
        let one = self.selected_mut();
        one.link = Link::Recording(Recording::new(path, base));
        NOTHING_SENT_TEXT.clone_into(&mut one.model.status);
        // The rows of its computed position are there.
        let _ = one.spp_switch.set(true, false);
        Some(id)
    }

    /// Adds an entry, selects it and gives its id. It takes the boxes of rtklib2 of
    /// the entry that was selected. A full list stays as it is.
    pub(crate) fn add_selected(&mut self) -> ReceiverId {
        if self.list.len() >= RECEIVERS_MAX {
            return self.selected;
        }
        // A recording has no boxes to take.
        let old = self.selected();
        let boxes = old.recording().is_none().then(|| {
            let switch = &old.spp_switch;
            (switch.is_on(), switch.is_rtk(), switch.is_weighted())
        });
        self.selected_mut().model.config.forget_keep();
        self.selected = self.add();
        // Without a connection a box makes no step.
        if let Some((on, rtk, weighted)) = boxes {
            let switch = &mut self.selected_mut().spp_switch;
            let _ = switch.set(on, false);
            let _ = switch.set_method(rtk, false);
            let _ = switch.set_weight(weighted, false);
        }
        self.selected
    }

    pub(crate) fn select(&mut self, id: ReceiverId) {
        if self.get(id).is_some() {
            if id != self.selected {
                self.selected_mut().model.config.forget_keep();
            }
            self.selected = id;
        }
    }

    /// The names of the entries besides `id`.
    fn names_but(&self, id: ReceiverId) -> Vec<&str> {
        let others = self.list.iter().filter(|one| one.id != id);
        others.map(Receiver::name).collect()
    }

    /// Sets the box of the base station of the entry `id`.
    pub(crate) fn show_base(&mut self, id: ReceiverId, on: bool) {
        if let Some(one) = self.list.iter_mut().find(|one| one.id == id) {
            one.corrections.show_base = on;
        }
    }

    /// Gives the entry `id` the name that `typed` gives. An empty one changes
    /// nothing; a name in use gets a number.
    pub(crate) fn rename(&mut self, id: ReceiverId, typed: &str) {
        let Some(name) = cleaned_name(typed) else {
            return;
        };
        let name = unused_name(name, &self.names_but(id));
        if let Some(one) = self.list.iter_mut().find(|one| one.id == id) {
            one.unweighted_name = unweighted_name(&name);
            one.names = Names::new(name);
            one.follow_plots();
        }
    }

    /// True when the entry `id` can go: a recording always, a receiver when it has no
    /// connection, to a port or to a caster, and is not the last one.
    pub(crate) fn can_remove(&self, id: ReceiverId) -> bool {
        self.get(id).is_some_and(|one| match one.link {
            Link::Port { .. } => false,
            Link::None => self.list.len() > 1 && !one.corrections.is_open(),
            Link::Recording(_) => true,
        })
    }

    /// Takes the entry `id` out with its data, when [`Receivers::can_remove`] says so.
    /// When it was selected, the one below is selected, else the one above. The reading
    /// of a recording stops. After the last entry an empty receiver is there.
    pub(crate) fn remove(&mut self, id: ReceiverId) {
        if !self.can_remove(id) {
            return;
        }
        if self.list.len() == 1 {
            self.add();
        }
        let Some(place) = self.list.iter().position(|one| one.id == id) else {
            return;
        };
        self.list.remove(place);
        if self.selected == id {
            self.selected = self.list[place.min(self.list.len() - 1)].id;
        }
    }

    /// Moves the entry `id` by `step` places; at an end it stays.
    pub(crate) fn move_by(&mut self, id: ReceiverId, step: isize) {
        let Some(from) = self.list.iter().position(|one| one.id == id) else {
            return;
        };
        if let Some(to) = from.checked_add_signed(step)
            && to < self.list.len()
        {
            self.list.swap(from, to);
        }
    }

    /// The name of the entry whose connection has the port at `path`.
    pub(crate) fn port_user(&self, path: &str, system: PortSystem) -> Option<&str> {
        let user = self.list.iter().find(|one| match &one.link {
            Link::Port { path: port, .. } => system.same_port(port, path),
            Link::None | Link::Recording(_) => false,
        });
        user.map(Receiver::name)
    }

    /// The ports that have a connection, each with the name of its receiver.
    pub(crate) fn ports_in_use(&self) -> Vec<(String, String)> {
        let used = self.list.iter().filter_map(|one| match &one.link {
            Link::Port { path, .. } => Some((path.clone(), one.name().to_owned())),
            Link::None | Link::Recording(_) => None,
        });
        used.collect()
    }

    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }

    /// The entries in the order of the list.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Receiver> {
        self.list.iter()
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

    /// What the map shows: every entry, and the satellites of the selected one.
    pub(crate) fn for_map(&mut self) -> (Vec<Source<'_>>, SkyOf<'_>) {
        let place = self.selected_place();
        let mut sources = Vec::new();
        let mut sky = None;
        for (at, one) in self.list.iter_mut().enumerate() {
            let selected = at == place;
            sources.push(Source {
                id: one.id,
                names: &one.names,
                unweighted: &one.unweighted_name,
                tracks: &one.model.tracks,
                calculating: one.spp_switch.is_on(),
                connected: one.model.connected,
                selected,
            });
            if selected {
                sky = Some(SkyOf {
                    satellites: &mut one.model.satellites,
                    past: &one.model.past,
                    sat: one.model.live.sat.as_ref(),
                });
            }
        }
        // There is always an entry at the selected place.
        (sources, sky.expect("a selected entry"))
    }

    /// Starts the calculation of rtklib2 of the entry `id`, as its box does.
    pub(crate) fn start_calculation(&mut self, id: ReceiverId) {
        let found = self.list.iter_mut().find(|one| one.id == id);
        // The position of a recording is computed already.
        if let Some(one) = found.filter(|one| one.recording().is_none()) {
            let steps = one.spp_switch.set(true, one.has_session());
            one.do_spp_steps(steps);
        }
    }

    /// Takes what each connection has to give.
    pub(crate) fn poll(&mut self, options: DeviceOptions, now: Instant) -> Polled {
        let polled = self.list.iter_mut().map(|one| one.poll(options, now));
        let all = polled.fold(Polled::default(), |all, one| Polled {
            idle: all.idle | one.idle,
            more: all.more | one.more,
        });
        self.share_points();
        self.start_reading();
        all
    }

    /// Asks for the computation without the weight of the recording `id`.
    pub(crate) fn compute_again(&mut self, id: ReceiverId) {
        let found = self.list.iter_mut().find(|one| one.id == id);
        let Some(one) = found.filter(|one| one.offers_again()) else {
            return;
        };
        if let Link::Recording(recording) = &mut one.link {
            recording.compute_again();
        }
    }

    /// Takes the track without the weight of the recording `id` away, and ends the
    /// computation that makes it.
    pub(crate) fn drop_again(&mut self, id: ReceiverId) {
        let Some(one) = self.list.iter_mut().find(|one| one.id == id) else {
            return;
        };
        if let Link::Recording(recording) = &mut one.link {
            recording.drop_again();
            one.model.tracks.clear(TrackOrigin::Unweighted(id));
            one.follow_plots();
        }
    }

    /// Starts to read the first recording that waits, when none is read, else the first
    /// computation without the weight that waits.
    fn start_reading(&mut self) {
        let recordings = self.list.iter_mut().filter_map(|one| match &mut one.link {
            Link::Recording(recording) => Some((one.id, recording)),
            Link::None | Link::Port { .. } => None,
        });
        let (mut waiting, mut second) = (None, None);
        for (id, recording) in recordings {
            if recording.is_reading() || matches!(recording.again, Again::Running(_)) {
                return;
            }
            if waiting.is_none() && recording.is_waiting() {
                waiting = Some((id, recording));
            } else if second.is_none() && matches!(recording.again, Again::Waiting) {
                second = Some((id, recording));
            }
        }
        if let Some((id, recording)) = waiting {
            recording.start(id);
        } else if let Some((id, recording)) = second {
            recording.start_again(id);
        }
    }

    /// Gives every live track its share of [`Receivers::points_all`].
    fn share_points(&mut self) {
        let stores = self.list.iter().map(|one| one.model.tracks.tracks().len());
        let limit = live_limit(self.points_all, stores.sum());
        for one in &mut self.list {
            one.model.tracks.limit_to(limit);
            one.follow_plots();
        }
    }
}

impl Drop for Receivers {
    /// Asks every connection to end before the first one is joined, so that their
    /// times do not add up. The entries join their threads as they are dropped; each
    /// thread closes its recording and its port.
    fn drop(&mut self) {
        for one in &mut self.list {
            if one.has_session() {
                one.send(Command::Disconnect);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    use rtklib2_formats::ubx::Frame;
    use rtklib2_formats::ubx::ack::AckNak;
    use rtklib2_formats::ubx::cfg::{
        AckOutcome, KeyId, Layer, RawValue, ValGet, ValGetResult, keys,
    };
    use rtklib2_formats::ubx::nav::{UtcDate, UtcTime};
    use rtklib2_stream::Error;

    use super::*;
    use crate::config_base::{KNOWN, ROVER, SURVEY};
    use crate::config_model::tests::read_with_mode;
    use crate::live_spp::tests::{ecef, pvt, solved, update};
    use crate::live_spp::{RecordsCopy, SppRun};
    use crate::message::Decoded;
    use crate::model::AGE_LIMIT_PERIOD;
    use crate::model::tests::{hp, track_lengths, ver_decoded};
    use crate::satellites::tests::{at_clock, day_records};
    use crate::satellites::{Entry, SatelliteKey};
    use crate::session::{
        ByteLink, MessageSet, ReadRequest, RequestOutcome, RequestReport, TagIssuer,
    };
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
    fn the_data_of_one_receiver_do_not_reach_another() {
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
        assert_eq!(one, (3, 1, 1, 2, true, true, true), "one receiver");
        assert_eq!(data(entry(&mut receivers, a), now), one, "receiver A");
        let none = (0, 0, 0, 0, false, false, false);
        assert_eq!(data(entry(&mut receivers, b), now), none, "receiver B");
        let of_a = [(TrackOrigin::Raw(a), 1), (TrackOrigin::Processed(a), 1)];
        assert_eq!(
            track_lengths(&entry(&mut receivers, a).model),
            of_a,
            "tracks of A"
        );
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
            Command::Corrections(_) => "corrections",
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
    fn each_command_goes_to_the_connection_of_its_own_receiver() {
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
        assert_eq!(sent, expected, "receiver A");
        assert_eq!(of_b.try_iter().count(), 0, "receiver B");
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
    fn a_report_reaches_only_the_receiver_that_asked() {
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
        assert_eq!(tags[0], tags[1], "both have the same tag numbers");
        let status = entry(&mut receivers, b).model.status.clone();
        for &tag in &tags[0] {
            ends[0].1.send(no_answer(tag)).expect("room");
        }
        receivers.poll(DeviceOptions::default(), Instant::now());
        assert!(!entry(&mut receivers, a).model.config.busy(), "receiver A");
        assert!(entry(&mut receivers, b).model.config.busy(), "receiver B");
        assert_eq!(entry(&mut receivers, b).model.status, status, "receiver B");
    }

    // A third entry is selected, so that what goes to the selected one instead of its
    // own receiver is seen.
    #[test]
    fn the_end_of_one_receiver_leaves_the_other_as_it_is() {
        let (mut receivers, a, b) = two();
        receivers.selected = receivers.add();
        let (_of_b, events_b) = connect(entry(&mut receivers, b));
        let status = entry(&mut receivers, b).model.status.clone();
        let other_stays = |receivers: &mut Receivers| {
            let other = entry(receivers, b);
            assert!(other.has_session() && other.model.connected, "receiver B");
            assert_eq!(other.model.status, status, "receiver B");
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
        assert!(
            !ended.has_session() && ended.model.has_ended(),
            "receiver A"
        );
        assert_eq!(ended.model.status, "Disconnected: gone", "receiver A");
        other_stays(&mut receivers);
        assert_eq!(
            entry(&mut receivers, b).model.counts.total(),
            1,
            "receiver B"
        );
        // Again A, now with a thread that is gone with no last event.
        drop(connect(entry(&mut receivers, a)).1);
        receivers.poll(DeviceOptions::default(), Instant::now());
        let ended = entry(&mut receivers, a);
        assert!(
            !ended.has_session() && ended.model.has_ended(),
            "receiver A"
        );
        let gone = "Disconnected: the connection thread ended";
        assert_eq!(ended.model.status, gone, "receiver A");
        other_stays(&mut receivers);
    }

    #[test]
    fn a_full_channel_of_one_receiver_does_not_hold_back_another() {
        let now = Instant::now();
        let (mut receivers, a, b) = two();
        let (_of_a, events_a) = connect(entry(&mut receivers, a));
        let (_of_b, events_b) = connect(entry(&mut receivers, b));
        let message = || Event::Message(ver_decoded(), now);
        // The channel of a session holds 1,024 events.
        for _ in 0..1024 {
            events_a.try_send(message()).expect("room");
        }
        assert!(
            events_a.try_send(message()).is_err(),
            "the queue of A is full"
        );
        events_b.send(message()).expect("room");
        receivers.poll(DeviceOptions::default(), now);
        assert_eq!(
            entry(&mut receivers, b).model.counts.total(),
            1,
            "receiver B"
        );
        assert_eq!(
            entry(&mut receivers, a).model.counts.total(),
            1024,
            "receiver A"
        );
    }

    // Both threads are gone: the poll of the second one comes after the end of the
    // first one.
    #[test]
    fn one_poll_takes_every_receiver_also_after_one_has_ended() {
        let (mut receivers, a, b) = two();
        // The senders of the events are dropped here.
        drop(connect(entry(&mut receivers, a)).1);
        drop(connect(entry(&mut receivers, b)).1);
        receivers.poll(DeviceOptions::default(), Instant::now());
        for id in [a, b] {
            assert!(entry(&mut receivers, id).model.has_ended(), "{id:?}");
        }
    }

    // 3,000 events wait in A and one in B: A gives 1,024 in each of two frames and the
    // rest in the third, and B is taken in the first one.
    #[test]
    fn one_frame_takes_at_most_one_channel_of_events_of_each_receiver() {
        let now = Instant::now();
        let (mut receivers, a, b) = two();
        let _ends = [(a, 3_000), (b, 1)].map(|(id, count)| {
            let (session, commands, events) = SessionHandle::fed_with(4_000);
            let receiver = entry(&mut receivers, id);
            receiver.set_session(session);
            receiver
                .model
                .begin_connect("/dev/x", TagIssuer::default(), &[]);
            for _ in 0..count {
                let event = Event::Message(ver_decoded(), now);
                events.send(event).expect("room");
            }
            (commands, events)
        });
        for (taken, more) in [(1_024, true), (2_048, true), (3_000, false)] {
            let polled = receivers.poll(DeviceOptions::default(), now);
            assert_eq!(messages(&receivers, a), taken);
            assert_eq!(messages(&receivers, b), 1);
            assert_eq!(polled.more, more, "{taken}");
        }
    }

    // Each of three connections ends only when all three were asked to. A list that
    // asks and joins one after another leaves the first one waiting until it gives up.
    #[test]
    fn every_connection_is_asked_to_end_before_the_first_is_joined() {
        const GIVE_UP: Duration = Duration::from_secs(10);
        let asked = Arc::new(AtomicUsize::new(0));
        let saw = Arc::new(Mutex::new(Vec::new()));
        let mut receivers = Receivers::new();
        for number in 0..3 {
            if number > 0 {
                receivers.add_selected();
            }
            let (asked, saw) = (Arc::clone(&asked), Arc::clone(&saw));
            let session = SessionHandle::over_thread(move |commands, events| {
                while let Ok(command) = commands.recv() {
                    if command == Command::Disconnect {
                        break;
                    }
                }
                asked.fetch_add(1, Ordering::SeqCst);
                let since = Instant::now();
                while asked.load(Ordering::SeqCst) < 3 && since.elapsed() < GIVE_UP {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let seen = asked.load(Ordering::SeqCst);
                saw.lock().expect("not poisoned").push(seen);
                drop(events);
            });
            receivers.selected_mut().set_session(session);
        }
        drop(receivers);
        assert_eq!(*saw.lock().expect("not poisoned"), [3, 3, 3]);
    }

    // Add takes the method of the selected receiver to the new one.
    #[test]
    fn an_added_receiver_takes_the_method() {
        let mut receivers = Receivers::new();
        for rtk in [true, false] {
            let _ = receivers.selected_mut().spp_switch.set_method(rtk, false);
            let id = receivers.add_selected();
            assert_eq!(receivers.selected().id(), id);
            assert_eq!(receivers.selected().spp_switch.is_rtk(), rtk);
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
            assert!(
                receivers.poll(DeviceOptions::default(), now).idle,
                "{fresh}"
            );
            let other = entry(&mut receivers, ids[1 - fresh]);
            assert!(other.model.has_ended(), "{fresh}");
        }
        assert!(!Receivers::new().poll(DeviceOptions::default(), now).idle);
    }

    // Sixteen tracks of 8 receivers share a small number of points in place of
    // [`LIVE_POINTS_ALL`]: together they hold no more, also without a connection.
    #[test]
    fn the_tracks_of_all_receivers_share_the_points() {
        let mut receivers = Receivers::new();
        while receivers.len() < RECEIVERS_MAX {
            receivers.add_selected();
        }
        receivers.points_all = 16_000;
        let now = Instant::now();
        for round in 0..2 {
            for one in &mut receivers.list {
                for origin in [TrackOrigin::Raw(one.id), TrackOrigin::Processed(one.id)] {
                    for i in 0..2_000 {
                        let made =
                            TrackPoint::new(None, [f64::from(i), 0.0, 0.0], SolutionKind::Fix);
                        one.model.tracks.push(origin, made, now);
                    }
                }
            }
            receivers.poll(DeviceOptions::default(), now);
            let tracks = receivers.iter().flat_map(|one| one.model.tracks.tracks());
            let lengths: Vec<usize> = tracks.map(|track| track.points().count()).collect();
            assert_eq!(lengths.len(), 16);
            assert!(lengths.iter().all(|&n| n <= 1_000), "{round}: {lengths:?}");
            assert!(lengths.iter().sum::<usize>() <= 16_000, "{round}");
        }
    }

    #[test]
    fn an_id_is_never_used_again() {
        let (mut receivers, a, b) = two();
        assert_eq!(entry(&mut receivers, b).name(), "Receiver 2");
        let point = TrackPoint::new(None, [6_378_137.0, 0.0, 0.0], SolutionKind::Single);
        let model = &mut entry(&mut receivers, b).model;
        model
            .tracks
            .push(TrackOrigin::Raw(b), point, Instant::now());
        receivers.remove(b);
        let new = receivers.add();
        assert!(new != a && new != b, "{new:?}");
        assert!(receivers.get(b).is_none(), "the removed one");
        let tracks = entry(&mut receivers, new).model.tracks.tracks();
        assert!(
            tracks
                .iter()
                .all(|track| track.origin().receiver() != Some(b))
        );
    }

    /// Gives `receiver` a connection whose RAM was read: the time mode `mode`.
    fn connect_with_mode(receiver: &mut Receiver, mode: u64) -> Ends {
        let ends = connect(receiver);
        receiver.model.config = read_with_mode(mode);
        ends
    }

    /// The requests that were queued since the last call.
    fn queued(ends: &Ends) -> Vec<(Tag, Request)> {
        std::iter::from_fn(|| ends.0.try_recv().ok())
            .filter_map(|command| match command {
                Command::Queue(tag, request) => Some((tag, request)),
                _ => None,
            })
            .collect()
    }

    /// The read of the survey output answers with `value`.
    fn answer_survey_read(ends: &Ends, tag: Tag, value: u64) {
        let key = keys::MSGOUT_UBX_NAV_SVIN_USB;
        let raw = RawValue::new(key.kind.size(), value).expect("fits");
        let report = RequestReport {
            tag,
            class_id: None,
            outcome: RequestOutcome::Read(ValGetResult {
                answer: Some(ValGet {
                    layer: Layer::Ram,
                    position: 0,
                    items: vec![(key.id, raw)],
                }),
                outcome: AckOutcome::Acked,
            }),
            uncertain: false,
        };
        ends.1.send(Event::Report(report)).expect("room");
    }

    /// One frame of the view Configuration and the look of the program after it.
    fn frame_and_poll(receivers: &mut Receivers, now: Instant) {
        receivers.selected_mut().model.note_configuration_drawn();
        receivers.poll(DeviceOptions::default(), now);
    }

    fn read_of_the_output() -> Request {
        Request::Read(ReadRequest {
            layer: Layer::Ram,
            keys: vec![keys::MSGOUT_UBX_NAV_SVIN_USB.id],
        })
    }

    #[test]
    fn the_survey_message_is_on_only_while_the_card_of_a_survey_is_shown() {
        let now = Instant::now();
        let mut receivers = Receivers::new();
        let ends = connect_with_mode(receivers.selected_mut(), SURVEY);
        frame_and_poll(&mut receivers, now);
        let asked = queued(&ends);
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].1, read_of_the_output());
        frame_and_poll(&mut receivers, now);
        assert!(queued(&ends).is_empty(), "asked once");
        answer_survey_read(&ends, asked[0].0, 0);
        frame_and_poll(&mut receivers, now);
        let on: Vec<Request> = queued(&ends).into_iter().map(|one| one.1).collect();
        assert_eq!(on, [Request::MessagesOn(MessageSet::Survey)]);
        // A poll with no frame of the view: the card went.
        receivers.poll(DeviceOptions::default(), now);
        let off: Vec<Request> = queued(&ends).into_iter().map(|one| one.1).collect();
        assert_eq!(off, [Request::MessagesOff(MessageSet::Survey)]);
        receivers.poll(DeviceOptions::default(), now);
        assert!(queued(&ends).is_empty(), "off once");
    }

    #[test]
    fn a_recording_selected_over_the_card_of_a_survey_turns_the_output_off() {
        let now = Instant::now();
        let mut receivers = Receivers::new();
        let ends = connect_with_mode(receivers.selected_mut(), SURVEY);
        frame_and_poll(&mut receivers, now);
        let tag = queued(&ends)[0].0;
        answer_survey_read(&ends, tag, 0);
        frame_and_poll(&mut receivers, now);
        let on: Vec<Request> = queued(&ends).into_iter().map(|one| one.1).collect();
        assert_eq!(on, [Request::MessagesOn(MessageSet::Survey)]);
        // The view Configuration goes on to be drawn, now for the recording.
        let id = receivers.open_recording(PathBuf::from("none.ubx"), now);
        assert_eq!(id, Some(receivers.selected().id()));
        frame_and_poll(&mut receivers, now);
        frame_and_poll(&mut receivers, now);
        let off: Vec<Request> = queued(&ends).into_iter().map(|one| one.1).collect();
        assert_eq!(off, [Request::MessagesOff(MessageSet::Survey)]);
        let recording = receivers.selected();
        assert!(!recording.has_session());
        assert_ne!(recording.model.status, NOT_SENT_TEXT, "nothing was tried");
    }

    #[test]
    fn an_output_that_was_on_or_did_not_answer_stays_as_it_is() {
        let now = Instant::now();
        for value in [Some(1), None] {
            let mut receivers = Receivers::new();
            let ends = connect_with_mode(receivers.selected_mut(), SURVEY);
            frame_and_poll(&mut receivers, now);
            let tag = queued(&ends)[0].0;
            match value {
                Some(value) => answer_survey_read(&ends, tag, value),
                None => {
                    let report = RequestReport {
                        tag,
                        class_id: None,
                        outcome: RequestOutcome::Read(ValGetResult {
                            answer: None,
                            outcome: AckOutcome::NoAnswer,
                        }),
                        uncertain: false,
                    };
                    ends.1.send(Event::Report(report)).expect("room");
                }
            }
            frame_and_poll(&mut receivers, now);
            receivers.poll(DeviceOptions::default(), now);
            assert!(queued(&ends).is_empty(), "{value:?}");
        }
    }

    #[test]
    fn a_card_gone_before_the_answer_turns_nothing_on() {
        let now = Instant::now();
        let mut receivers = Receivers::new();
        let ends = connect_with_mode(receivers.selected_mut(), SURVEY);
        frame_and_poll(&mut receivers, now);
        let tag = queued(&ends)[0].0;
        answer_survey_read(&ends, tag, 0);
        receivers.poll(DeviceOptions::default(), now);
        assert!(queued(&ends).is_empty());
    }

    #[test]
    fn a_card_with_no_survey_and_no_connection_ask_nothing() {
        let now = Instant::now();
        for mode in [ROVER, KNOWN] {
            let mut receivers = Receivers::new();
            let ends = connect_with_mode(receivers.selected_mut(), mode);
            frame_and_poll(&mut receivers, now);
            assert!(queued(&ends).is_empty(), "mode {mode}");
        }
        let mut receivers = Receivers::new();
        let ends = connect_with_mode(receivers.selected_mut(), SURVEY);
        receivers.selected_mut().model.connected = false;
        frame_and_poll(&mut receivers, now);
        assert!(queued(&ends).is_empty(), "not connected");
    }

    /// [`connect`] with the corrections going to the receiver.
    fn connect_forwarding(receiver: &mut Receiver) -> Ends {
        let ends = connect(receiver);
        receiver.corrections.set_forward(true);
        ends
    }

    fn read_of_the_age_limit() -> Request {
        Request::Read(ReadRequest {
            layer: Layer::Ram,
            keys: vec![keys::NAVSPG_CONSTR_DGNSSTO.id],
        })
    }

    /// An acknowledged read with these values.
    fn values(items: Vec<(KeyId, RawValue)>) -> RequestOutcome {
        RequestOutcome::Read(ValGetResult {
            answer: Some(ValGet {
                layer: Layer::Ram,
                position: 0,
                items,
            }),
            outcome: AckOutcome::Acked,
        })
    }

    fn age_limit_of(seconds: u64) -> RequestOutcome {
        let key = keys::NAVSPG_CONSTR_DGNSSTO;
        let raw = RawValue::new(key.kind.size(), seconds).expect("fits");
        values(vec![(key.id, raw)])
    }

    /// The ends of a read that give no value: refused, no answer, an ACK with no
    /// values, and an answer without the key.
    fn ends_without_a_value() -> [RequestOutcome; 4] {
        let read = |outcome| {
            RequestOutcome::Read(ValGetResult {
                answer: None,
                outcome,
            })
        };
        let other = keys::MSGOUT_UBX_NAV_SVIN_USB;
        let raw = RawValue::new(other.kind.size(), 0).expect("fits");
        [
            read(AckOutcome::Rejected),
            read(AckOutcome::NoAnswer),
            read(AckOutcome::Acked),
            values(vec![(other.id, raw)]),
        ]
    }

    fn report(ends: &Ends, tag: Tag, outcome: RequestOutcome) {
        let report = RequestReport {
            tag,
            class_id: Some((0x06, 0x8b)),
            outcome,
            uncertain: false,
        };
        ends.1.send(Event::Report(report)).expect("room");
    }

    /// The UBX-ACK-NAK of the message `class` `id`.
    fn nak(ends: &Ends, class: u8, id: u8, at: Instant) {
        let message = Decoded::AckNak(AckNak { class, id });
        ends.1.send(Event::Message(message, at)).expect("room");
    }

    fn look(receivers: &mut Receivers, now: Instant) {
        receivers.poll(DeviceOptions::default(), now);
    }

    /// Looks, and gives the tag of the one read of the age limit that was queued.
    fn asked(receivers: &mut Receivers, ends: &Ends, now: Instant) -> Tag {
        look(receivers, now);
        let queued = queued(ends);
        assert_eq!(queued.len(), 1, "{queued:?}");
        assert_eq!(queued[0].1, read_of_the_age_limit());
        queued[0].0
    }

    /// Looks, and asserts that nothing was queued.
    fn silent(receivers: &mut Receivers, ends: &Ends, now: Instant) {
        look(receivers, now);
        let queued = queued(ends);
        assert!(queued.is_empty(), "{queued:?}");
    }

    fn warns(receivers: &Receivers) -> bool {
        receivers.selected().model.age_limit_is_zero()
    }

    #[test]
    fn the_age_limit_is_read_only_while_the_corrections_go_to_the_receiver() {
        let now = Instant::now();
        let early = AGE_LIMIT_PERIOD - Duration::from_millis(1);
        let mut receivers = Receivers::new();
        let ends = connect(receivers.selected_mut());
        silent(&mut receivers, &ends, now);
        receivers.selected_mut().corrections.set_forward(true);
        receivers.selected_mut().model.connected = false;
        silent(&mut receivers, &ends, now);
        receivers.selected_mut().model.connected = true;
        let tag = asked(&mut receivers, &ends, now);
        silent(&mut receivers, &ends, now + AGE_LIMIT_PERIOD);
        report(&ends, tag, age_limit_of(60));
        silent(&mut receivers, &ends, now);
        silent(&mut receivers, &ends, now + early);
        asked(&mut receivers, &ends, now + AGE_LIMIT_PERIOD);
    }

    #[test]
    fn only_the_age_limit_0_warns() {
        let now = Instant::now();
        for (value, expected) in [(0, true), (1, false), (60, false)] {
            let mut receivers = Receivers::new();
            let ends = connect_forwarding(receivers.selected_mut());
            let tag = asked(&mut receivers, &ends, now);
            assert!(!warns(&receivers), "no value yet");
            report(&ends, tag, age_limit_of(value));
            look(&mut receivers, now);
            assert_eq!(warns(&receivers), expected, "{value}");
            // The value stays while the next read is under way.
            asked(&mut receivers, &ends, now + AGE_LIMIT_PERIOD);
            assert_eq!(warns(&receivers), expected, "{value}");
        }
        for end_the_connection in [false, true] {
            let mut receivers = Receivers::new();
            let ends = connect_forwarding(receivers.selected_mut());
            let tag = asked(&mut receivers, &ends, now);
            report(&ends, tag, age_limit_of(0));
            look(&mut receivers, now);
            assert!(warns(&receivers));
            if end_the_connection {
                let event = Event::Disconnected("made-up end".to_owned());
                ends.1.send(event).expect("room");
                // The handle of a connection that ended waits for the end of its
                // events.
                drop(ends);
            } else {
                receivers.selected_mut().corrections.set_forward(false);
            }
            look(&mut receivers, now);
            assert!(!warns(&receivers), "{end_the_connection}");
        }
    }

    #[test]
    fn a_read_without_a_value_stops_the_reads_until_the_box_or_the_connection_is_new() {
        let now = Instant::now();
        for outcome in ends_without_a_value() {
            for warned_before in [false, true] {
                let mut receivers = Receivers::new();
                let ends = connect_forwarding(receivers.selected_mut());
                let mut at = now;
                if warned_before {
                    let tag = asked(&mut receivers, &ends, at);
                    report(&ends, tag, age_limit_of(0));
                    look(&mut receivers, at);
                    assert!(warns(&receivers));
                    at += AGE_LIMIT_PERIOD;
                }
                let tag = asked(&mut receivers, &ends, at);
                report(&ends, tag, outcome.clone());
                look(&mut receivers, at);
                assert!(!warns(&receivers), "{outcome:?}");
                silent(&mut receivers, &ends, at + AGE_LIMIT_PERIOD);
                silent(&mut receivers, &ends, at + 10 * AGE_LIMIT_PERIOD);
                receivers.selected_mut().corrections.set_forward(false);
                silent(&mut receivers, &ends, at);
                receivers.selected_mut().corrections.set_forward(true);
                let tag = asked(&mut receivers, &ends, at);
                report(&ends, tag, outcome.clone());
                look(&mut receivers, at);
                // The old connection ends first: its handle waits for its sender.
                drop(ends);
                let new = connect(receivers.selected_mut());
                asked(&mut receivers, &new, at);
                silent(&mut receivers, &new, at);
            }
        }
    }

    #[test]
    fn the_read_of_the_age_limit_never_touches_the_status() {
        const STATUS: &str = "made-up status";
        const REJECTED: &str = "The receiver rejected message 0x06 0x8b";
        let now = Instant::now();
        let outcomes = ends_without_a_value()
            .into_iter()
            .chain([age_limit_of(0), age_limit_of(60)]);
        for outcome in outcomes {
            for box_off_first in [false, true] {
                let mut receivers = Receivers::new();
                let ends = connect_forwarding(receivers.selected_mut());
                STATUS.clone_into(&mut receivers.selected_mut().model.status);
                let tag = asked(&mut receivers, &ends, now);
                if box_off_first {
                    receivers.selected_mut().corrections.set_forward(false);
                    look(&mut receivers, now);
                }
                let refused = matches!(
                    &outcome,
                    RequestOutcome::Read(result) if result.outcome == AckOutcome::Rejected
                );
                if refused {
                    nak(&ends, 0x06, 0x8b, now);
                }
                report(&ends, tag, outcome.clone());
                look(&mut receivers, now);
                let status = &receivers.selected().model.status;
                assert_eq!(status, STATUS, "{outcome:?} {box_off_first}");
            }
        }
        // With no such read under way a refusal is told, and so is one of another
        // message while the read is under way.
        let mut receivers = Receivers::new();
        let ends = connect(receivers.selected_mut());
        nak(&ends, 0x06, 0x8b, now);
        look(&mut receivers, now);
        assert_eq!(receivers.selected().model.status, REJECTED);
        receivers.selected_mut().corrections.set_forward(true);
        let tag = asked(&mut receivers, &ends, now);
        nak(&ends, 0x06, 0x8a, now);
        look(&mut receivers, now);
        let status = &receivers.selected().model.status;
        assert_eq!(status, "The receiver rejected message 0x06 0x8a");
        report(&ends, tag, age_limit_of(60));
        look(&mut receivers, now);
        STATUS.clone_into(&mut receivers.selected_mut().model.status);
        nak(&ends, 0x06, 0x8b, now);
        look(&mut receivers, now);
        assert_eq!(receivers.selected().model.status, REJECTED);
    }

    #[test]
    fn the_read_of_the_age_limit_waits_for_the_configuration_and_leaves_it() {
        let now = Instant::now();
        let mut receivers = Receivers::new();
        let ends = connect_forwarding(receivers.selected_mut());
        receivers
            .selected_mut()
            .do_config_button(ConfigButton::Read);
        let mut open = queued(&ends);
        assert!(!open.is_empty());
        silent(&mut receivers, &ends, now);
        while let Some((tag, _)) = open.pop() {
            assert!(receivers.selected().model.config.busy());
            report(&ends, tag, ends_without_a_value()[1].clone());
            look(&mut receivers, now);
            // The look comes before the report, so no read of the age limit is here.
            let follow_up = queued(&ends);
            assert!(
                follow_up.iter().all(|one| one.1 != read_of_the_age_limit()),
                "{follow_up:?}"
            );
            open.extend(follow_up);
        }
        assert!(!receivers.selected().model.config.busy());
        let tag = asked(&mut receivers, &ends, now);
        let before = format!("{:?}", receivers.selected().model.config);
        report(&ends, tag, age_limit_of(0));
        look(&mut receivers, now);
        assert!(warns(&receivers));
        assert_eq!(format!("{:?}", receivers.selected().model.config), before);
    }

    #[test]
    fn a_receiver_without_a_connection_sends_nothing() {
        let mut receivers = Receivers::new();
        let one = receivers.selected_mut();
        let status = one.model.status.clone();
        each_command(one);
        one.queue_automatic(spp_outputs_request());
        one.do_config_button(ConfigButton::Write);
        one.do_config_button(ConfigButton::ConfirmOk);
        assert!(
            !one.has_session() && !one.model.config.busy(),
            "nothing was done"
        );
        assert_eq!(one.model.status, status, "nothing was done");
        assert_eq!(one.model.issue_tag(), Tag::test(0), "no tag was used");
    }

    /// The stored public log of a receiver.
    const LOG: &[u8] = include_bytes!("../../../testdata/raw/ubx_20080526.ubx");

    /// Pieces of the log that the test lets a link give between two polls, so that the
    /// channel of the events never fills.
    const GRANT: usize = 8;

    /// The longest time that a test waits for a link.
    const WAIT: Duration = Duration::from_secs(120);

    /// What a test and its link share.
    #[derive(Default)]
    struct Shared {
        /// Pieces that the link may still give.
        allowed: AtomicUsize,
        /// The link was asked for bytes after the last one.
        done: AtomicBool,
        /// The bytes that the program wrote.
        written: AtomicUsize,
    }

    /// A port that gives the log in pieces of 1 to 512 bytes.
    struct MadeUp {
        shared: Arc<Shared>,
        /// The bytes that are given.
        place: usize,
        piece: usize,
        /// The read after this many bytes fails.
        fails_after: usize,
        /// Each read takes this long.
        slow: Duration,
    }

    impl ByteLink for MadeUp {
        fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
            std::thread::sleep(self.slow);
            if self.place >= self.fails_after {
                return Err(Error::Io(std::io::Error::other("made-up failure")));
            }
            if self.place == LOG.len() {
                self.shared.done.store(true, Ordering::SeqCst);
            }
            let allowed = self.shared.allowed.load(Ordering::SeqCst);
            if self.place == LOG.len() || allowed == 0 {
                std::thread::sleep(IDLE);
                return Ok(0);
            }
            self.shared.allowed.fetch_sub(1, Ordering::SeqCst);
            self.piece += 1;
            let size = 1 + self.piece * 197 % 512;
            let count = size.min(buffer.len()).min(LOG.len() - self.place);
            buffer[..count].copy_from_slice(&LOG[self.place..self.place + count]);
            self.place += count;
            Ok(count)
        }

        fn write_all(&mut self, bytes: &[u8]) -> Result<(), Error> {
            self.shared.written.fetch_add(bytes.len(), Ordering::SeqCst);
            Ok(())
        }
    }

    /// The wait of a link that has nothing to give, and its read timeout: longer than
    /// the timeout, so that the reads do not count as fast empty ones.
    const IDLE: Duration = Duration::from_millis(5);
    const TIMEOUT: Duration = Duration::from_millis(2);

    /// Gives the entry `id` a thread over a made-up port.
    fn link(
        receivers: &mut Receivers,
        id: ReceiverId,
        path: &str,
        fails_after: usize,
        slow: Duration,
    ) -> Arc<Shared> {
        let shared = Arc::new(Shared::default());
        let made = MadeUp {
            shared: Arc::clone(&shared),
            place: 0,
            piece: 0,
            fails_after,
            slow,
        };
        let receiver = entry(receivers, id);
        receiver.attach(SessionHandle::over_link(made, TIMEOUT), path);
        receiver
            .model
            .begin_connect(path, TagIssuer::default(), &[]);
        shared
    }

    /// Polls, and lets each link go on, until `ready` says so.
    fn run_until(
        receivers: &mut Receivers,
        links: &[&Arc<Shared>],
        ready: impl Fn(&Receivers) -> bool,
    ) {
        let started = Instant::now();
        while !ready(receivers) {
            assert!(started.elapsed() < WAIT, "the links do not end");
            for shared in links {
                if shared.allowed.load(Ordering::SeqCst) == 0 {
                    shared.allowed.store(GRANT, Ordering::SeqCst);
                }
            }
            receivers.poll(DeviceOptions::default(), Instant::now());
            std::thread::sleep(Duration::from_millis(1));
        }
        receivers.poll(DeviceOptions::default(), Instant::now());
    }

    fn done(shared: &Shared) -> bool {
        shared.done.load(Ordering::SeqCst)
    }

    fn messages(receivers: &Receivers, id: ReceiverId) -> u64 {
        receivers.get(id).expect("an entry").model.counts.total()
    }

    /// The messages that one connection alone counts in the whole log.
    fn messages_alone() -> u64 {
        let mut receivers = Receivers::new();
        let id = receivers.selected().id;
        let shared = link(&mut receivers, id, "/dev/a", usize::MAX, Duration::ZERO);
        run_until(&mut receivers, &[&shared], |_| done(&shared));
        messages(&receivers, id)
    }

    #[test]
    fn the_failure_of_one_connection_leaves_the_other() {
        let alone = messages_alone();
        assert!(alone > 0);
        let (mut receivers, a, b) = two();
        let first = link(&mut receivers, a, "/dev/a", usize::MAX, Duration::ZERO);
        let second = link(&mut receivers, b, "/dev/b", LOG.len() / 2, Duration::ZERO);
        let links = [&first, &second];
        run_until(&mut receivers, &links, |receivers| {
            done(&first) && !receivers.get(b).expect("B").has_session()
        });
        assert_eq!(messages(&receivers, a), alone);
        let other = receivers.get(b).expect("B");
        assert!(messages(&receivers, b) < alone);
        assert_eq!(
            other.error(),
            Some("Disconnected: input or output error: made-up failure")
        );
        assert_eq!(receivers.get(a).expect("A").error(), None);
        let before = first.written.load(Ordering::SeqCst);
        let kept = entry(&mut receivers, a);
        assert!(kept.has_session());
        kept.queue_automatic(spp_outputs_request());
        run_until(&mut receivers, &[&first], |_| {
            first.written.load(Ordering::SeqCst) > before
        });
    }

    #[test]
    fn a_slow_connection_holds_no_other_back() {
        let alone = messages_alone();
        let (mut receivers, a, b) = two();
        let first = link(&mut receivers, a, "/dev/a", usize::MAX, Duration::ZERO);
        let slow = Duration::from_millis(200);
        let second = link(&mut receivers, b, "/dev/b", usize::MAX, slow);
        run_until(&mut receivers, &[&first, &second], |_| done(&first));
        assert_eq!(messages(&receivers, a), alone);
    }

    /// Gives `receiver` the events and looks at its connection once.
    fn take(receiver: &mut Receiver, events: Vec<Event>) {
        receiver.take(events, false, DeviceOptions::default(), Instant::now());
    }

    /// The name and the size of the last recording of `receiver`.
    fn last(receiver: &Receiver) -> Option<(String, u64)> {
        let last = receiver.last_recording()?;
        assert!(last.path.is_absolute(), "the path is absolute");
        let name = last.path.file_name()?.to_string_lossy().into_owned();
        Some((name, last.bytes))
    }

    fn stopped(path: &str, bytes: u64) -> Event {
        let path = PathBuf::from(path);
        Event::RecordingStopped { path, bytes }
    }

    fn named(name: &str, bytes: u64) -> Option<(String, u64)> {
        Some((name.to_owned(), bytes))
    }

    #[test]
    fn the_last_recording_stays_until_the_next_one_ends_with_bytes() {
        let (mut receivers, a, b) = two();
        let ends = connect(entry(&mut receivers, a));
        let one = entry(&mut receivers, a);
        take(one, vec![stopped("first.ubx", 10)]);
        assert_eq!(last(one), named("first.ubx", 10), "stopped");
        let started = Event::RecordingStarted(PathBuf::from("second.ubx"));
        take(one, vec![started.clone()]);
        assert_eq!(last(one), named("first.ubx", 10), "a new one runs");
        take(one, vec![stopped("second.ubx", 0)]);
        assert_eq!(last(one), named("first.ubx", 10), "no bytes");
        let gone = Event::Disconnected("Disconnected: gone".to_owned());
        // The handle of a connection that ended waits for the end of its events.
        drop(ends);
        take(one, vec![gone]);
        let (_of_a, _events) = connect(one);
        assert_eq!(last(one), named("first.ubx", 10), "a new connection");
        // A failure before a recording has begun changes nothing.
        take(one, vec![Event::RecordingFailed("no".to_owned())]);
        assert_eq!(last(one), named("first.ubx", 10), "never began");
        assert_eq!(last(entry(&mut receivers, b)), None, "the other one");
    }

    #[test]
    fn a_recording_that_fails_or_loses_its_thread_counts_what_the_disk_holds() {
        let folder = format!("rtklib2-gui-cut-{}", std::process::id());
        let folder = std::env::temp_dir().join(folder);
        std::fs::create_dir_all(&folder).expect("a folder");
        let start = |name: &str, bytes: usize| {
            let path = folder.join(name);
            std::fs::write(&path, vec![0; bytes]).expect("a file");
            Event::RecordingStarted(path)
        };
        let (mut receivers, a, _) = two();
        let ends = connect(entry(&mut receivers, a));
        let one = entry(&mut receivers, a);
        let failed = Event::RecordingFailed("full".to_owned());
        take(one, vec![start("cut.ubx", 7), failed.clone()]);
        assert_eq!(last(one), named("cut.ubx", 7), "failed");
        take(one, vec![start("empty.ubx", 0), failed]);
        assert_eq!(last(one), named("cut.ubx", 7), "failed with no bytes");
        take(one, vec![start("lost.ubx", 3)]);
        // The handle of a thread that is gone waits for the end of its events.
        drop(ends);
        one.take(Vec::new(), true, DeviceOptions::default(), Instant::now());
        assert_eq!(last(one), named("lost.ubx", 3), "thread gone");
        std::fs::remove_dir_all(&folder).expect("removed");
    }
}
