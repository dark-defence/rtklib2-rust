//! The receivers of the program. Data, connection and calculation of one receiver are
//! one value; the program holds a list of them, and one of them is selected.

use std::sync::mpsc::TryRecvError;
use std::time::Instant;

use crate::app::{DeviceOptions, request_after_event, wants_idle_repaint};
use crate::live_spp::{SppSwitch, SwitchStep, spp_outputs_request};
use crate::model::Model;
use crate::panels::config::ConfigButton;
use crate::session::{Command, Event, Request, SessionHandle, Tag};

/// The number of an entry of the list. A counter gives it, so that it is never used
/// twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ReceiverId(u64);

impl ReceiverId {
    /// The id of the entry that a new list starts with.
    pub(crate) const FIRST: ReceiverId = ReceiverId(0);
}

/// One receiver: what the program knows of it and the connection to it.
pub(crate) struct Receiver {
    id: ReceiverId,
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
