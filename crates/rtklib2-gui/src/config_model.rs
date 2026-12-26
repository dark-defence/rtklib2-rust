//! The model of the configuration screen: what it reads, what the user edits, what is
//! written and what the receiver kept. It has no `egui` type, no thread and no port, so
//! tests drive it.
//!
//! Safety rule: a request that writes BBR or Flash, deletes configuration or resets the
//! receiver (a [`UserRequest`]) is built only by [`ConfigModel::press_write`] (a button,
//! RAM and BBR only) and by [`ConfigModel::confirm_ok`] (a confirm dialog). Reports,
//! edits, presets and dialogs that only open never build one. The follow-up requests of
//! a report are [`Request::Read`] polls, which change nothing in the receiver.

use std::collections::{HashMap, HashSet};

use rtklib2_formats::ubx::cfg::{
    AckOutcome, KeyId, KeyInfo, Layer, MAX_ITEMS, RawValue, ValGetResult, keys,
};

use crate::config_base;
use crate::config_text::{self, Entry, Group, reset_name};
use crate::session::{
    GUI_MESSAGE_ITEMS, MSGOUT_ON, RAW_MESSAGE_ITEMS, ReadRequest, Request, RequestOutcome,
    RequestReport, ResetKind, Tag, TagIssuer, UNCERTAIN_CLAUSE, UserRequest,
};

/// Said of a layer that holds no value for the key.
pub(crate) const NOT_SET_TEXT: &str = "nothing stored";

/// Said of a layer whose poll the receiver rejected (ACK-NAK).
pub(crate) const POLL_REJECTED_TEXT: &str = "cannot be read";

/// Said in a column or an item when no answer came in time.
pub(crate) const NO_ANSWER_TEXT: &str = "no answer";

/// Said on a preset that is off because no RAM read gave values.
pub(crate) const PRESET_NEEDS_READ_TEXT: &str =
    "Press Read again first: a preset needs the values of the receiver.";

/// Said on preset P4 when the read at connect did not give all eight message outputs.
pub(crate) const PRESET_NO_CONNECT_READ_TEXT: &str = "The read at connect did not give all eight message outputs, so their old values are not known.";

/// The reason of a request that was not sent because the connection ended.
pub(crate) const DISCONNECTED_REASON: &str = "disconnected";

/// Said of a write or a delete that has no answer when the connection ends: its frame
/// may have been written, so the receiver may hold the change (never "not sent").
pub(crate) const INTERRUPTED_TEXT: &str = "Connection ended. Read again to see the values.";

/// The layers that the screen reads, in the order of the columns (RAM, BBR, Flash,
/// Default; 6.3).
pub(crate) const LAYERS: [Layer; 4] = [Layer::Ram, Layer::Bbr, Layer::Flash, Layer::Default];

/// The note while the layers are read.
const READING_NOTE: &str = "Reading the settings";

/// The rows of a group, in the order of the screen. The group `Receiver` is the card.
pub(crate) fn group_rows(group: Group) -> Vec<&'static Entry> {
    config_text::ENTRIES
        .iter()
        .filter(|entry| entry.group == group)
        .collect()
}

/// The keys that the screen reads and deletes: every key of the library.
fn screen_keys() -> Vec<KeyId> {
    keys::ALL.iter().map(|info| info.id).collect()
}

/// The number of settings among keys: a value of two parts is one setting.
fn fields_of(ids: impl Iterator<Item = KeyId>) -> usize {
    ids.filter(|id| config_base::main_of(*id) == *id).count()
}

/// The info of a key of the library (see [`keys::info`]).
fn info_of(id: KeyId) -> Option<KeyInfo> {
    keys::info(id).copied()
}

/// The state of a column (the values of one layer).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Column {
    /// No read yet.
    #[default]
    Unread,
    /// The polls are out.
    Waiting,
    /// The values of the layer; a key that is not in the map is not set.
    Values {
        /// The values.
        values: HashMap<KeyId, RawValue>,
        /// An answer of this read is not certain (see [`RequestReport::uncertain`]).
        uncertain: bool,
    },
    /// The receiver rejected a poll.
    PollRejected,
    /// No answer came.
    NoAnswer,
    /// A poll was not sent; the text says why.
    NotSent(String),
}

/// The state of one item after a write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ItemState {
    /// The write is queued or sent; no answer yet.
    Pending,
    /// The receiver sent UBX-ACK-ACK; the read-back is not done.
    Acknowledged,
    /// Every read-back holds the written value.
    Confirmed,
    /// The receiver sent UBX-ACK-NAK.
    Rejected,
    /// No answer came in time.
    NoAnswer,
    /// A read-back does not hold the written value.
    Differs {
        /// The layer that was read.
        layer: Layer,
        /// The value that the layer holds; `None` when it holds none.
        read: Option<RawValue>,
    },
    /// The write was not sent.
    NotSent(String),
    /// The connection ended before the answer; the receiver may hold the change.
    Interrupted,
}

/// The state of an item with its notes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ItemStatus {
    /// The state.
    pub(crate) state: ItemState,
    /// The answer of the write is not certain.
    pub(crate) uncertain: bool,
    /// A read-back failed (rejected, no answer or no answer frame).
    pub(crate) readback_failed: bool,
    /// What the answer of the write was, when the state is decided by a read-back.
    pub(crate) answer_note: Option<&'static str>,
}

impl ItemStatus {
    /// What the row of the setting `key` says about the write. It is empty when every
    /// read-back holds the written value.
    pub(crate) fn text(&self, key: &KeyInfo) -> String {
        let waits = !self.readback_failed;
        let mut text = match &self.state {
            ItemState::Pending => "writing ...".to_owned(),
            ItemState::Acknowledged | ItemState::NoAnswer if waits => "writing ...".to_owned(),
            ItemState::Acknowledged => {
                "Written, but not read back. Read again to see the value.".to_owned()
            }
            ItemState::NoAnswer => "No answer. Read again to see the value.".to_owned(),
            ItemState::Confirmed => String::new(),
            ItemState::Rejected if self.answer_note.is_some() => {
                "The receiver refused this.".to_owned()
            }
            ItemState::Rejected => "The receiver refused this. Nothing was written.".to_owned(),
            ItemState::Differs { layer, read } if read.is_none() && *layer != Layer::Ram => {
                "The receiver stored nothing for after power off.".to_owned()
            }
            ItemState::Differs { layer, read } => {
                let read = read.map_or_else(
                    || NOT_SET_TEXT.to_owned(),
                    |raw| config_text::plain(key, raw),
                );
                let place = match layer {
                    Layer::Ram => "",
                    _ => " for after power off",
                };
                format!("The receiver kept {read}{place}.")
            }
            ItemState::NotSent(reason) => format!("Not sent: {reason}. Nothing was written."),
            ItemState::Interrupted => "Connection ended. Read again to see the value.".to_owned(),
        };
        if self.uncertain {
            text.push_str(UNCERTAIN_CLAUSE);
        }
        text
    }
}

/// The answer of a write, as the reports gave it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum WriteEnd {
    Pending,
    Acked,
    NoAnswer,
    Rejected,
    NotSent(String),
    /// The connection ended before the answer; the frame may have been written.
    Interrupted,
}

/// What one read-back found for one key in one layer.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Verdict {
    Matches,
    Differs(Option<RawValue>),
    Failed,
}

/// One VALSET of the user and what is known about it.
#[derive(Clone, Debug)]
struct WriteJob {
    items: Vec<(KeyId, RawValue)>,
    /// The layers that were written: RAM first.
    layers: Vec<Layer>,
    answer: WriteEnd,
    uncertain: bool,
    /// A read-back report of this job was not certain: a state that rests on it
    /// shows the clause.
    readback_uncertain: bool,
    /// By key and the value of the layer (`Layer` has no hash).
    verdicts: HashMap<(KeyId, u8), Verdict>,
}

impl WriteJob {
    /// The state of an item: a pure function of the reports of the job.
    fn status(&self, key: KeyId) -> ItemStatus {
        let mut status = ItemStatus {
            state: ItemState::Pending,
            uncertain: self.uncertain,
            readback_failed: false,
            answer_note: None,
        };
        let base = match &self.answer {
            WriteEnd::Pending => return status,
            WriteEnd::NotSent(reason) => {
                status.state = ItemState::NotSent(reason.clone());
                return status;
            }
            WriteEnd::Interrupted => {
                status.state = ItemState::Interrupted;
                return status;
            }
            WriteEnd::Rejected if !self.uncertain => {
                status.state = ItemState::Rejected;
                return status;
            }
            WriteEnd::Rejected => {
                status.answer_note = Some("rejected, not certain");
                ItemState::Rejected
            }
            WriteEnd::NoAnswer => {
                status.answer_note = Some(NO_ANSWER_TEXT);
                ItemState::NoAnswer
            }
            WriteEnd::Acked => ItemState::Acknowledged,
        };
        let verdicts: Vec<(Layer, Option<&Verdict>)> = self
            .layers
            .iter()
            .map(|layer| (*layer, self.verdicts.get(&(key, layer.value()))))
            .collect();
        status.uncertain |= self.readback_uncertain;
        status.readback_failed = verdicts
            .iter()
            .any(|(_, verdict)| matches!(verdict, Some(Verdict::Failed)));
        let differs = verdicts.iter().find_map(|(layer, verdict)| match verdict {
            Some(Verdict::Differs(read)) => Some((*layer, *read)),
            _ => None,
        });
        status.state = if let Some((layer, read)) = differs {
            ItemState::Differs { layer, read }
        } else if verdicts
            .iter()
            .all(|(_, verdict)| matches!(verdict, Some(Verdict::Matches)))
        {
            ItemState::Confirmed
        } else {
            base
        };
        status
    }
}

/// Why a read was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReadPurpose {
    /// A column of the screen (also after a delete): the layer is read as a whole.
    Column,
    /// The read-back of the write job with this index.
    ReadBack(usize),
}

/// What a tag of this model stands for.
#[derive(Clone, Debug)]
enum Job {
    Read {
        layer: Layer,
        keys: Vec<KeyId>,
        purpose: ReadPurpose,
    },
    Write(usize),
    Delete(Layer),
    Reset(ResetKind),
    ConnectRead(Vec<KeyId>),
}

/// The polls of one column that are not complete.
#[derive(Clone, Debug, Default)]
struct ColumnBuild {
    remaining: usize,
    values: HashMap<KeyId, RawValue>,
    rejected: bool,
    no_answer: bool,
    not_sent: Option<String>,
    uncertain: bool,
}

/// What the read at connect gave (for preset P4).
#[derive(Clone, Debug, Default, PartialEq)]
enum ConnectRead {
    /// No such read was made, or it is not complete.
    #[default]
    Unknown,
    /// The values of the keys; a key that is not in the map is not set.
    Values(HashMap<KeyId, RawValue>),
    /// The read failed.
    Failed,
}

/// The presets. A preset only sets edited values; the user presses Write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Preset {
    /// P1: the messages of the panels.
    GuiMessages,
    /// P2: RXM-RAWX and RXM-SFRBX.
    RawForRecording,
    /// P3: no NMEA output on USB.
    NoNmeaOnUsb,
    /// P4: the message outputs as they were before the program connected.
    MessagesBeforeConnect,
}

impl Preset {
    /// Every preset, in the order of the screen.
    pub(crate) const ALL: [Preset; 4] = [
        Preset::GuiMessages,
        Preset::RawForRecording,
        Preset::NoNmeaOnUsb,
        Preset::MessagesBeforeConnect,
    ];

    /// The name of the preset.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Preset::GuiMessages => "What this program needs",
            Preset::RawForRecording => "Raw data for recording",
            Preset::NoNmeaOnUsb => "No text (NMEA)",
            Preset::MessagesBeforeConnect => "As before Connect",
        }
    }
}

/// Where a write keeps the values (6.3): RAM, RAM and BBR, or RAM, BBR and Flash.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Keep {
    /// Until power off.
    #[default]
    PowerOff,
    /// With the backup battery.
    Battery,
    /// For good.
    ForGood,
}

/// The choice "Keep" of a write with these layers besides RAM.
fn keep_of(also_bbr: bool, also_flash: bool) -> Keep {
    match (also_bbr, also_flash) {
        (_, true) => Keep::ForGood,
        (true, false) => Keep::Battery,
        (false, false) => Keep::PowerOff,
    }
}

/// An open dialog. Only `confirm_ok` turns it into requests.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Confirm {
    /// A write that asks first: the exact list.
    Write {
        /// Also BBR.
        also_bbr: bool,
        /// Also Flash.
        also_flash: bool,
        /// The items, in the order they go out.
        items: Vec<(KeyId, RawValue)>,
        /// The items among them that are no change: the point or the survey of a
        /// base, kept with it.
        with_base: WithBase,
    },
    /// Back to defaults: the layers to delete the saved values from.
    Defaults {
        /// Delete from BBR.
        bbr: bool,
        /// Delete from Flash.
        flash: bool,
        /// Also the base point.
        point: bool,
        /// What each memory would lose.
        lists: FactoryLists,
    },
    /// Keep for good the values of now that would be lost at power off.
    KeepForGood {
        /// Also BBR.
        also_bbr: bool,
        /// The items, in the order they go out.
        items: Vec<(KeyId, RawValue)>,
    },
    /// A reset.
    Reset(ResetKind),
}

/// What a report of this model gives the caller.
#[derive(Debug, PartialEq)]
pub(crate) struct ReportEffect {
    /// Requests to queue now. They are polls of kind [`Request::Read`] only.
    pub(crate) follow_up: Vec<(Tag, Request)>,
    /// What the request was, for the status text.
    pub(crate) what: String,
}

/// The typed text of a number field.
#[derive(Clone, Debug)]
struct Draft {
    text: String,
    error: Option<String>,
}

pub(crate) use live::Place;
#[cfg(all(test, debug_assertions))]
pub(crate) use live::{NO_END_TEXT, NO_TIME_TEXT};

/// The model of the configuration screen.
#[derive(Debug, Default)]
pub(crate) struct ConfigModel {
    columns: [Column; 4],
    builds: HashMap<usize, ColumnBuild>,
    edited: HashMap<KeyId, RawValue>,
    /// The typed text of each number field, with the reason when it is wrong.
    drafts: HashMap<KeyId, Draft>,
    /// Lists whose "Other..." is chosen, so that the field shows.
    other: HashSet<KeyId>,
    /// Settings whose details are open.
    details: HashSet<KeyId>,
    jobs: HashMap<Tag, Job>,
    writes: Vec<WriteJob>,
    item_job: HashMap<KeyId, usize>,
    connect: ConnectRead,
    confirm: Option<Confirm>,
    choose_bbr: bool,
    choose_flash: bool,
    /// The choice of the list "Keep"; `None` when the two flags were set one by one.
    keep: Option<Keep>,
    /// The values that the open write dialog replaces, in the order of its items.
    confirm_was: Vec<RawValue>,
    /// The open write dialog is one for good without a readable BBR.
    confirm_without_bbr: bool,
    /// The dialog has not been drawn yet.
    confirm_fresh: bool,
    /// The write jobs and items of the last press of Write.
    last_write: Option<(usize, usize)>,
    auto_read_done: bool,
    /// Keys that the receiver refused to read one by one.
    unknown: HashSet<KeyId>,
    /// Columns that were read again without the unknown keys.
    reread: [bool; 4],
    /// What the card of the receiver type keeps.
    card: base::Card,
    /// The typed search of the view.
    search: String,
    /// Only changed or only lost settings are shown.
    only: bool,
    note: String,
    /// What is under way, a read or a write; empty for nothing. It shows while `note` is
    /// empty and ends when no request is open.
    progress: String,
    restart_hint: bool,
}

/// The index of a layer in [`LAYERS`].
fn column_index(layer: Layer) -> Option<usize> {
    LAYERS.iter().position(|candidate| *candidate == layer)
}

impl ConfigModel {
    /// A model with no data.
    pub(crate) fn new() -> ConfigModel {
        ConfigModel::default()
    }

    // ---- reading -------------------------------------------------------------------

    /// Notes the read at connect: `tag` is its request, `keys` its keys. The
    /// report of the tag fills the data of preset P4.
    pub(crate) fn expect_connect_read(&mut self, tag: Tag, keys: Vec<KeyId>) {
        self.jobs.insert(tag, Job::ConnectRead(keys));
    }

    /// The button Read: one poll per layer and 64 keys, in the order RAM, BBR, Flash,
    /// Default. Only polls: nothing is written.
    pub(crate) fn press_read(&mut self, tags: &mut TagIssuer) -> Vec<(Tag, Request)> {
        self.auto_read_done = true;
        self.last_write = None;
        // The read shows what became of an earlier write; an open write keeps its state.
        if !self.busy() {
            self.item_job.clear();
        }
        self.unknown.clear();
        self.reread = [false; 4];
        let mut requests = Vec::new();
        for layer in LAYERS {
            requests.extend(self.start_column_read(tags, layer, &screen_keys()));
        }
        self.start_progress(READING_NOTE.to_owned());
        requests
    }

    /// Starts the read of a whole column; the keys are split into lists of at most
    /// [`MAX_ITEMS`].
    fn start_column_read(
        &mut self,
        tags: &mut TagIssuer,
        layer: Layer,
        read_keys: &[KeyId],
    ) -> Vec<(Tag, Request)> {
        let Some(index) = column_index(layer) else {
            return Vec::new();
        };
        let requests: Vec<(Tag, Request)> = read_keys
            .chunks(MAX_ITEMS)
            .map(|chunk| self.poll(tags, layer, chunk, ReadPurpose::Column))
            .collect();
        self.columns[index] = Column::Waiting;
        self.builds.insert(
            index,
            ColumnBuild {
                remaining: requests.len(),
                ..ColumnBuild::default()
            },
        );
        requests
    }

    /// The column of a layer.
    pub(crate) fn column(&self, layer: Layer) -> &Column {
        match column_index(layer) {
            Some(index) => &self.columns[index],
            None => &Column::Unread,
        }
    }

    /// The text of the value of a key in a layer, or why there is none.
    pub(crate) fn cell_text(&self, layer: Layer, info: &KeyInfo) -> String {
        if config_base::fine_of(info.id).is_some()
            && let Column::Values { values, .. } = self.column(layer)
        {
            return config_base::steps(info.id, |id| values.get(&id).copied()).map_or_else(
                || NOT_SET_TEXT.to_owned(),
                |steps| config_base::plain(info.id, steps),
            );
        }
        match self.column(layer) {
            Column::Unread => String::new(),
            Column::Waiting => "reading".to_owned(),
            Column::Values { values, .. } => values.get(&info.id).map_or_else(
                || NOT_SET_TEXT.to_owned(),
                |raw| config_text::plain(info, *raw),
            ),
            Column::PollRejected => POLL_REJECTED_TEXT.to_owned(),
            Column::NoAnswer => NO_ANSWER_TEXT.to_owned(),
            Column::NotSent(reason) => format!("not sent: {reason}"),
        }
    }

    /// The note of a column: the clause of an answer that is not certain.
    pub(crate) fn column_note(&self, layer: Layer) -> Option<&'static str> {
        match self.column(layer) {
            Column::Values {
                uncertain: true, ..
            } => Some(UNCERTAIN_CLAUSE),
            _ => None,
        }
    }

    /// The value of a key in the RAM column.
    pub(crate) fn ram_value(&self, id: KeyId) -> Option<RawValue> {
        match &self.columns[0] {
            Column::Values { values, .. } => values.get(&id).copied(),
            _ => None,
        }
    }

    /// True after a read of RAM that gave values.
    pub(crate) fn has_ram_read(&self) -> bool {
        matches!(self.columns[0], Column::Values { .. })
    }

    // ---- reports -------------------------------------------------------------------

    /// True while a request of this model has no report. A write or a delete does not
    /// start then.
    pub(crate) fn busy(&self) -> bool {
        self.jobs.values().any(|job| !matches!(job, Job::Reset(_)))
    }

    /// Takes the report of a request of this model. Returns `None` for a tag that this
    /// model does not own. The follow-ups are polls only.
    pub(crate) fn on_report(
        &mut self,
        tags: &mut TagIssuer,
        report: &RequestReport,
    ) -> Option<ReportEffect> {
        let job = self.jobs.remove(&report.tag)?;
        let mut follow_up = Vec::new();
        let what = match job {
            Job::Read {
                layer,
                keys: asked,
                purpose,
            } => {
                follow_up = self.on_read(tags, layer, &asked, purpose, report);
                follow_up.extend(self.reread_refused(tags));
                match purpose {
                    ReadPurpose::Column => "Reading the settings",
                    ReadPurpose::ReadBack(_) => "Checking what the receiver kept",
                }
                .to_owned()
            }
            Job::Write(index) => {
                follow_up = self.on_write_report(tags, index, report);
                self.write_name(index)
            }
            Job::Delete(layer) => {
                follow_up = self.on_delete_report(tags, layer, report);
                format!("Deleting {}", config_text::kept_text(layer))
            }
            Job::Reset(kind) => {
                self.note = match &report.outcome {
                    RequestOutcome::NotSent(reason) => {
                        format!("{} was not sent: {reason}", reset_name(kind))
                    }
                    _ => format!("{} was sent", reset_name(kind)),
                };
                reset_name(kind).to_owned()
            }
            Job::ConnectRead(asked) => {
                self.on_connect_read(&asked, report);
                "Read at connect".to_owned()
            }
        };
        self.end_progress();
        Some(ReportEffect { follow_up, what })
    }

    /// The connection ended. No follow-up is made. A request without a report gets
    /// `NotSent` ("disconnected"), except a write and a delete: their frame may have
    /// been written already, so they say [`INTERRUPTED_TEXT`], never "not sent".
    pub(crate) fn on_disconnect(&mut self, tags: &mut TagIssuer) {
        let mut open: Vec<Tag> = self.jobs.keys().copied().collect();
        open.sort();
        for tag in open {
            match self.jobs.get(&tag) {
                Some(Job::Write(index)) => {
                    let index = *index;
                    self.jobs.remove(&tag);
                    if let Some(job) = self.writes.get_mut(index) {
                        job.answer = WriteEnd::Interrupted;
                    }
                    continue;
                }
                Some(Job::Delete(_)) => {
                    self.note = INTERRUPTED_TEXT.to_owned();
                    self.jobs.remove(&tag);
                    continue;
                }
                _ => {}
            }
            let report = RequestReport {
                tag,
                class_id: None,
                outcome: RequestOutcome::NotSent(DISCONNECTED_REASON.to_owned()),
                uncertain: false,
            };
            self.on_report(tags, &report);
        }
        // Writes are ended above without a report.
        self.end_progress();
    }

    /// Says what is under way, in the place of the note.
    fn start_progress(&mut self, text: String) {
        self.note.clear();
        self.progress = text;
    }

    /// Ends what is under way once every request has its report. A newer note stays.
    fn end_progress(&mut self) {
        if !self.busy() {
            self.progress.clear();
        }
    }

    /// The values of a poll that gave an answer; `None` for any other end.
    fn answered(report: &RequestReport) -> Option<HashMap<KeyId, RawValue>> {
        let RequestOutcome::Read(ValGetResult {
            answer: Some(answer),
            outcome: AckOutcome::Acked,
        }) = &report.outcome
        else {
            return None;
        };
        Some(answer.items.iter().copied().collect())
    }

    /// Takes the answer of a poll. Returns the polls that follow a refused one.
    fn on_read(
        &mut self,
        tags: &mut TagIssuer,
        layer: Layer,
        asked: &[KeyId],
        purpose: ReadPurpose,
        report: &RequestReport,
    ) -> Vec<(Tag, Request)> {
        let mut requests = Vec::new();
        let Some(index) = column_index(layer) else {
            return requests;
        };
        match purpose {
            ReadPurpose::Column => {
                let Some(mut build) = self.builds.remove(&index) else {
                    return requests;
                };
                match (&report.outcome, Self::answered(report)) {
                    (RequestOutcome::NotSent(reason), _) => {
                        build.not_sent = Some(reason.clone());
                    }
                    (_, Some(values)) => build.values.extend(values),
                    (RequestOutcome::Read(result), None) => {
                        if result.outcome != AckOutcome::Rejected {
                            build.no_answer = true;
                        } else if layer != Layer::Ram {
                            build.rejected = true;
                        } else if !build.no_answer && build.not_sent.is_none() {
                            // The first poll without an answer ends the search.
                            requests = self.split_refused(tags, asked);
                            build.remaining += requests.len();
                        }
                    }
                    _ => build.no_answer = true,
                }
                build.uncertain |= report.uncertain;
                build.remaining = build.remaining.saturating_sub(1);
                if build.remaining == 0 {
                    self.columns[index] = if let Some(reason) = build.not_sent {
                        Column::NotSent(reason)
                    } else if build.rejected {
                        Column::PollRejected
                    } else if build.no_answer {
                        Column::NoAnswer
                    } else {
                        Column::Values {
                            values: build.values,
                            uncertain: build.uncertain,
                        }
                    };
                } else {
                    self.builds.insert(index, build);
                }
            }
            ReadPurpose::ReadBack(job_index) => {
                let answer = Self::answered(report);
                if let Column::Values { uncertain, .. } = &mut self.columns[index] {
                    *uncertain |= report.uncertain;
                }
                if let Some(values) = &answer
                    && let Column::Values { values: column, .. } = &mut self.columns[index]
                {
                    for id in asked {
                        match values.get(id) {
                            Some(raw) => {
                                column.insert(*id, *raw);
                            }
                            None => {
                                column.remove(id);
                            }
                        }
                    }
                }
                let Some(job) = self.writes.get_mut(job_index) else {
                    return requests;
                };
                job.readback_uncertain |= report.uncertain;
                for (id, written) in &job.items {
                    let verdict = match &answer {
                        None => Verdict::Failed,
                        Some(values) => match values.get(id) {
                            Some(read) if read == written => Verdict::Matches,
                            Some(read) => Verdict::Differs(Some(*read)),
                            None => Verdict::Differs(None),
                        },
                    };
                    job.verdicts.insert((*id, layer.value()), verdict);
                }
            }
        }
        requests
    }

    fn on_write_report(
        &mut self,
        tags: &mut TagIssuer,
        index: usize,
        report: &RequestReport,
    ) -> Vec<(Tag, Request)> {
        let Some(job) = self.writes.get_mut(index) else {
            return Vec::new();
        };
        job.uncertain = report.uncertain;
        job.answer = match &report.outcome {
            RequestOutcome::Ack(AckOutcome::Acked) => WriteEnd::Acked,
            RequestOutcome::Ack(AckOutcome::Rejected) => WriteEnd::Rejected,
            RequestOutcome::NotSent(reason) => WriteEnd::NotSent(reason.clone()),
            _ => WriteEnd::NoAnswer,
        };
        // A certain rejection is final: nothing was applied (3.10.26). Every other end
        // is decided by reading back each written layer.
        let read_back = match job.answer {
            WriteEnd::Acked | WriteEnd::NoAnswer => true,
            WriteEnd::Rejected => job.uncertain,
            WriteEnd::Pending | WriteEnd::NotSent(_) | WriteEnd::Interrupted => false,
        };
        if !read_back {
            return Vec::new();
        }
        let layers = job.layers.clone();
        let item_keys: Vec<KeyId> = job.items.iter().map(|(id, _)| *id).collect();
        let mut requests = Vec::new();
        for layer in layers {
            let tag = tags.issue();
            self.jobs.insert(
                tag,
                Job::Read {
                    layer,
                    keys: item_keys.clone(),
                    purpose: ReadPurpose::ReadBack(index),
                },
            );
            requests.push((
                tag,
                Request::Read(ReadRequest {
                    layer,
                    keys: item_keys.clone(),
                }),
            ));
        }
        requests
    }

    fn on_delete_report(
        &mut self,
        tags: &mut TagIssuer,
        layer: Layer,
        report: &RequestReport,
    ) -> Vec<(Tag, Request)> {
        let kept = config_text::kept_text(layer);
        match &report.outcome {
            RequestOutcome::Ack(AckOutcome::Acked) => {
                self.note = format!("Deleted {kept}. The change acts after a restart.");
                if report.uncertain {
                    self.note.push_str(UNCERTAIN_CLAUSE);
                }
                self.restart_hint = true;
                self.start_column_read(tags, layer, &self.known_keys())
            }
            // A certain rejection is final. An uncertain one can be the late answer of an
            // earlier message, and no answer says nothing: the read of the layer decides.
            RequestOutcome::Ack(AckOutcome::Rejected) if !report.uncertain => {
                self.note = format!("The receiver refused to delete {kept}.");
                Vec::new()
            }
            RequestOutcome::Ack(AckOutcome::Rejected) => {
                self.note = format!("The receiver refused to delete {kept}.{UNCERTAIN_CLAUSE}");
                self.start_column_read(tags, layer, &self.known_keys())
            }
            RequestOutcome::NotSent(reason) => {
                self.note = format!("Deleting {kept} was not sent: {reason}");
                Vec::new()
            }
            _ => {
                self.note = format!("Deleting {kept}: no answer from the receiver");
                self.start_column_read(tags, layer, &self.known_keys())
            }
        }
    }

    fn on_connect_read(&mut self, asked: &[KeyId], report: &RequestReport) {
        self.connect = match Self::answered(report) {
            Some(values) if asked.iter().all(|id| values.contains_key(id)) => {
                ConnectRead::Values(values)
            }
            _ => ConnectRead::Failed,
        };
    }

    /// The state of an item that was written, if it was.
    pub(crate) fn item_status(&self, id: KeyId) -> Option<ItemStatus> {
        let index = *self.item_job.get(&id)?;
        self.writes.get(index).map(|job| job.status(id))
    }

    // ---- editing -------------------------------------------------------------------

    /// True when the user may edit the item: its RAM column holds a value, it is not
    /// one of the three never-editable items, and a signal's constellation is on.
    pub(crate) fn is_editable(&self, id: KeyId) -> bool {
        let never = [
            keys::USBINPROT_UBX.id,
            keys::USBOUTPROT_UBX.id,
            keys::TMODE_MODE.id,
        ];
        if never.contains(&id) || self.ram_value(id).is_none() {
            return false;
        }
        !self.gated_off(id)
    }

    /// True when the key is a signal whose constellation is off.
    fn gated_off(&self, id: KeyId) -> bool {
        let Some(constellation) = keys::constellation_enable(id) else {
            return false;
        };
        let value = self
            .edited
            .get(&constellation)
            .or_else(|| match &self.columns[0] {
                Column::Values { values, .. } => values.get(&constellation),
                _ => None,
            });
        let on = value.is_some_and(|raw| raw.bits() != 0);
        !on
    }

    /// The value that the screen shows: the edited value, else the RAM value.
    pub(crate) fn current_value(&self, id: KeyId) -> Option<RawValue> {
        self.edited.get(&id).copied().or_else(|| self.ram_value(id))
    }

    /// True when the edited value of the item differs from its RAM value.
    /// A value of two parts is changed, both of its keys, when one of them is. A
    /// setting that the card does not show is not changed.
    pub(crate) fn is_changed(&self, id: KeyId) -> bool {
        let differs = |id| {
            matches!(
                (self.edited.get(&id), self.ram_value(id)),
                (Some(edited), Some(ram)) if *edited != ram
            )
        };
        !self.hidden(id) && (differs(id) || config_base::partner(id).is_some_and(differs))
    }

    /// The reason that the last edit of an item was refused.
    pub(crate) fn refused(&self, id: KeyId) -> Option<&str> {
        self.drafts.get(&id)?.error.as_deref()
    }

    /// Keeps the text of an item with the reason that it is wrong.
    fn refuse(&mut self, id: KeyId, reason: String) {
        let text = self.drafts.remove(&id).map(|draft| draft.text);
        let text = text.unwrap_or_else(|| self.ram_text(id));
        self.edited.remove(&id);
        self.item_job.remove(&id);
        self.last_write = None;
        self.drafts.insert(
            id,
            Draft {
                text,
                error: Some(reason),
            },
        );
    }

    /// A new value of an item: the state of an earlier write is over.
    fn accept(&mut self, id: KeyId, raw: RawValue) {
        self.card.made.remove(&id);
        self.edited.insert(id, raw);
        self.item_job.remove(&id);
        self.last_write = None;
        if let Some(draft) = self.drafts.get_mut(&id) {
            draft.error = None;
        }
    }

    /// Checks that the item may be edited now.
    fn check_editable(&mut self, id: KeyId) -> Result<KeyInfo, String> {
        let Some(info) = info_of(id) else {
            return Err("unknown key".to_owned());
        };
        if !self.is_editable(id) {
            let reason = "This setting cannot be changed now.".to_owned();
            self.refuse(id, reason.clone());
            return Err(reason);
        }
        Ok(info)
    }

    /// Takes a refusal or a value for an item.
    fn take_edit(&mut self, id: KeyId, result: Result<RawValue, String>) -> Result<(), String> {
        match result {
            Ok(raw) => {
                self.accept(id, raw);
                Ok(())
            }
            Err(reason) => {
                // A refused text leaves no older accepted value for the next write.
                self.refuse(id, reason.clone());
                Err(reason)
            }
        }
    }

    /// Sets the edited value of a boolean item.
    pub(crate) fn set_bool(&mut self, id: KeyId, value: bool) -> Result<(), String> {
        let info = self.check_editable(id)?;
        let result = info.raw_from_bool(value).map_err(|error| error.to_string());
        self.take_edit(id, result)
    }

    /// Sets the edited value of an item with listed names to a listed value.
    pub(crate) fn set_named(&mut self, id: KeyId, bits: u64) -> Result<(), String> {
        let info = self.check_editable(id)?;
        let result = if keys::value_name(id, bits).is_some() {
            RawValue::new(info.kind.size(), bits).map_err(|error| error.to_string())
        } else {
            Err("this value is not listed".to_owned())
        };
        self.take_edit(id, result)
    }

    /// Sets the edited value of a number item, in the unit of the key. A value that
    /// the type cannot hold, or a limit of the document, refuses it.
    pub(crate) fn set_number(&mut self, id: KeyId, number: f64) -> Result<(), String> {
        let info = self.check_editable(id)?;
        let result = if !number.is_finite() {
            Err(config_text::NOT_A_NUMBER_TEXT.to_owned())
        } else if let Some(reason) = config_text::limit_text(&info, number) {
            Err(reason)
        } else {
            info.raw_from_number(number)
                .map_err(|_| config_text::step_text(&info))
        };
        self.take_edit(id, result)
    }

    /// Sets the edited value from the text of an input field. The text is kept until
    /// [`ConfigModel::leave_field`] or [`ConfigModel::undo`].
    pub(crate) fn set_number_text(&mut self, id: KeyId, text: &str) -> Result<(), String> {
        self.drafts.insert(
            id,
            Draft {
                text: text.to_owned(),
                error: None,
            },
        );
        if text.contains(',') {
            return self.take_edit(id, Err(config_text::COMMA_TEXT.to_owned()));
        }
        match text.trim().parse::<f64>() {
            Ok(number) => self.set_number(id, number),
            Err(_) => self.take_edit(id, Err(config_text::NOT_A_NUMBER_TEXT.to_owned())),
        }
    }

    /// The field lost the focus: a right text gives way to the value.
    pub(crate) fn leave_field(&mut self, id: KeyId) {
        if self.refused(id).is_none() {
            self.drafts.remove(&id);
        }
    }

    /// Takes back every edit of an item: its value, text and state.
    pub(crate) fn undo(&mut self, id: KeyId) {
        if id == keys::TMODE_MODE.id {
            if let Some(mode) = self.ram_mode() {
                self.set_mode(mode);
            }
            return;
        }
        if base::of_card(id) {
            self.undo_field(id);
            return;
        }
        self.card.made.remove(&id);
        self.edited.remove(&id);
        self.drafts.remove(&id);
        self.other.remove(&id);
        self.item_job.remove(&id);
        self.last_write = None;
    }

    /// The number of an item as the input field shows it, without the unit: the typed
    /// text, or the value.
    pub(crate) fn edit_text(&self, info: &KeyInfo) -> String {
        match self.drafts.get(&info.id) {
            Some(draft) => draft.text.clone(),
            None => self
                .current_value(info.id)
                .and_then(|raw| info.to_number(raw).ok())
                .map(config_text::trim_number)
                .unwrap_or_default(),
        }
    }

    /// The text of the RAM value of an item in the unit of the key.
    fn ram_text(&self, id: KeyId) -> String {
        info_of(id)
            .zip(self.ram_value(id))
            .and_then(|(info, raw)| info.to_number(raw).ok())
            .map(config_text::trim_number)
            .unwrap_or_default()
    }

    /// How many positions come each second, after the number of `CFG-RATE-NAV`: the
    /// navigation rate is the measurement rate / `CFG-RATE-NAV` (6.9.18).
    pub(crate) fn positions_text(&self) -> Option<String> {
        let period = self
            .current_value(keys::RATE_MEAS.id)
            .and_then(|raw| keys::RATE_MEAS.to_number(raw).ok())?;
        let divisor = self.current_value(keys::RATE_NAV.id)?.bits();
        let interval = period * divisor as f64;
        if interval <= 0.0 {
            return None;
        }
        Some(if interval > 1.0 {
            format!(
                "= 1 position every {} s",
                config_text::trim_number(interval)
            )
        } else {
            let rate = config_text::trim_number(1.0 / interval);
            let word = if rate == "1" { "position" } else { "positions" };
            format!("= {rate} {word} per second")
        })
    }

    /// The items that a write would send: edited items with a RAM value that they
    /// differ from, in the order of the key list. A signal whose constellation is off
    /// is left out (6.9.23).
    pub(crate) fn changes(&self) -> Vec<(KeyId, RawValue)> {
        keys::ALL
            .iter()
            .filter(|info| self.is_changed(info.id) && !self.gated_off(info.id))
            .filter_map(|info| Some((info.id, self.current_value(info.id)?)))
            .collect()
    }

    // ---- presets -------------------------------------------------------------------

    /// True when the preset can be applied: a RAM read gave values and, for P4, the
    /// read at connect gave all its keys.
    pub(crate) fn preset_active(&self, preset: Preset) -> bool {
        self.has_ram_read()
            && match preset {
                Preset::MessagesBeforeConnect => matches!(self.connect, ConnectRead::Values(_)),
                _ => true,
            }
    }

    /// Why a preset cannot be applied now, as the user reads it, or `None` when it can.
    pub(crate) fn inactive_reason(&self, preset: Preset) -> Option<&'static str> {
        if !self.has_ram_read() {
            Some(PRESET_NEEDS_READ_TEXT)
        } else if preset == Preset::MessagesBeforeConnect
            && !matches!(self.connect, ConnectRead::Values(_))
        {
            Some(PRESET_NO_CONNECT_READ_TEXT)
        } else {
            None
        }
    }

    /// Sets the edited values of a preset. Returns the number of items set. It sets only
    /// editable items. It builds no request and writes nothing: the user still presses
    /// Write.
    pub(crate) fn apply_preset(&mut self, preset: Preset) -> usize {
        if !self.preset_active(preset) {
            return 0;
        }
        let mut set = 0;
        for (id, raw) in self.preset_values(preset) {
            if self.is_editable(id) {
                self.drafts.remove(&id);
                self.accept(id, raw);
                set += 1;
            }
        }
        let them = if set == 1 { "it" } else { "them" };
        self.note = format!(
            "{}: {} changed. Press Write to send {them}.",
            preset.name(),
            config_text::settings_text(set)
        );
        set
    }

    /// The values of a preset.
    fn preset_values(&self, preset: Preset) -> Vec<(KeyId, RawValue)> {
        let on = |items: &[KeyInfo]| -> Vec<(KeyId, RawValue)> {
            items
                .iter()
                .filter_map(|info| Some((info.id, info.raw_from_number(MSGOUT_ON).ok()?)))
                .collect()
        };
        match preset {
            Preset::GuiMessages => on(&GUI_MESSAGE_ITEMS),
            Preset::RawForRecording => on(&RAW_MESSAGE_ITEMS),
            Preset::NoNmeaOnUsb => keys::USBOUTPROT_NMEA
                .raw_from_bool(false)
                .map(|raw| vec![(keys::USBOUTPROT_NMEA.id, raw)])
                .unwrap_or_default(),
            Preset::MessagesBeforeConnect => match &self.connect {
                ConnectRead::Values(values) => GUI_MESSAGE_ITEMS
                    .iter()
                    .chain(RAW_MESSAGE_ITEMS.iter())
                    .filter_map(|info| Some((info.id, *values.get(&info.id)?)))
                    .collect(),
                _ => Vec::new(),
            },
        }
    }

    // ---- buttons and dialogs ---------------------------------------------------------

    /// The choice "also write BBR".
    #[cfg(test)]
    pub(crate) fn choose_bbr(&mut self, value: bool) {
        self.choose_bbr = value;
    }

    /// The choice "also write Flash".
    #[cfg(test)]
    pub(crate) fn choose_flash(&mut self, value: bool) {
        self.choose_flash = value;
    }

    /// The layers chosen for the next write: BBR and Flash.
    pub(crate) fn chosen_layers(&self) -> (bool, bool) {
        (self.choose_bbr, self.choose_flash)
    }

    /// The dialog that is open.
    pub(crate) fn confirm(&self) -> Option<&Confirm> {
        self.confirm.as_ref()
    }

    /// The last note of the screen; without one, what is under way.
    pub(crate) fn note(&self) -> &str {
        match self.note.is_empty() {
            true => &self.progress,
            false => &self.note,
        }
    }

    /// True after a delete was acknowledged: the screen shows the Restart button.
    pub(crate) fn restart_hint(&self) -> bool {
        self.restart_hint
    }

    /// The name of a write job for the status.
    fn write_name(&self, index: usize) -> String {
        let Some(job) = self.writes.get(index) else {
            return "Write".to_owned();
        };
        let bbr = job.layers.contains(&Layer::Bbr);
        let keep = keep_of(bbr, job.layers.contains(&Layer::Flash));
        let count = fields_of(job.items.iter().map(|(id, _)| *id));
        config_text::writing_text(count, keep)
    }

    /// USER ACTION: the button Write changes. Builds the VALSET requests for RAM and the
    /// chosen BBR when no question is needed. With Flash chosen, or with a change of the
    /// receiver type, it builds nothing and opens the confirm dialog;
    /// [`ConfigModel::confirm_ok`] builds the requests. The choice of "Keep" stays until
    /// a write goes out; layers set one by one are off again after the button.
    pub(crate) fn press_write(&mut self, tags: &mut TagIssuer) -> Vec<(Tag, Request)> {
        let kept = self.keep;
        let (also_bbr, also_flash) = match kept {
            Some(keep) => self.layers_of(keep),
            None => self.chosen_layers(),
        };
        self.drop_single_layers();
        if self.busy() {
            self.note = "Wait: an earlier request has no report yet".to_owned();
            return Vec::new();
        }
        if self.wrong_count() > 0 {
            self.note = "Correct the wrong value first.".to_owned();
            return Vec::new();
        }
        if kept == Some(Keep::Battery) && !self.bbr_readable() {
            self.note = BBR_UNREADABLE_TEXT.to_owned();
            return Vec::new();
        }
        let mut items = self.changes();
        if items.is_empty() {
            self.note = "No changes".to_owned();
            return Vec::new();
        }
        // A base that is kept beyond power off keeps its point.
        let with_base = self.kept_with(also_bbr, also_flash, &items);
        items.extend(
            with_base
                .keys
                .iter()
                .filter_map(|id| Some((*id, self.current_value(*id)?))),
        );
        items.sort_by_key(|item| keys::ALL.iter().position(|info| info.id == item.0));
        if also_flash || items.iter().any(|(id, _)| asks_first(*id)) {
            self.confirm_was = items
                .iter()
                .map(|(id, raw)| self.ram_value(*id).unwrap_or(*raw))
                .collect();
            self.confirm_without_bbr = also_flash && !also_bbr && !self.bbr_readable();
            self.open_dialog(Confirm::Write {
                also_bbr,
                also_flash,
                items,
                with_base,
            });
            return Vec::new();
        }
        self.write_requests(tags, also_bbr, also_flash, items, &WithBase::default())
    }

    /// Makes the VALSET requests of a write, in lists of at most [`MAX_ITEMS`].
    fn write_requests(
        &mut self,
        tags: &mut TagIssuer,
        also_bbr: bool,
        also_flash: bool,
        items: Vec<(KeyId, RawValue)>,
        with_base: &WithBase,
    ) -> Vec<(Tag, Request)> {
        // The write goes out: "Keep" is back to "Until power off".
        self.forget_keep();
        let mut requests = Vec::new();
        // The count of changes leaves out what is only kept with them.
        let changes = items
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| !with_base.keys.contains(id));
        let count = fields_of(changes);
        self.last_write = Some((self.writes.len(), count));
        // A memory that is no base gets the changes only, in a request of its own.
        let apart = !with_base.keys.is_empty()
            && (with_base.bbr, with_base.flash) != (also_bbr, also_flash);
        let (kept, items): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|(id, _)| apart && with_base.keys.contains(id));
        let changed = items.chunks(MAX_ITEMS);
        let changed = changed.map(|chunk| (chunk, also_bbr, also_flash));
        let kept = kept.chunks(MAX_ITEMS);
        let kept = kept.map(|chunk| (chunk, with_base.bbr, with_base.flash));
        for (chunk, bbr, flash) in changed.chain(kept) {
            let mut layers = vec![Layer::Ram];
            if bbr {
                layers.push(Layer::Bbr);
            }
            if flash {
                layers.push(Layer::Flash);
            }
            let tag = tags.issue();
            let index = self.writes.len();
            self.writes.push(WriteJob {
                items: chunk.to_vec(),
                layers,
                answer: WriteEnd::Pending,
                uncertain: false,
                readback_uncertain: false,
                verdicts: HashMap::new(),
            });
            for (id, _) in chunk {
                self.item_job.insert(*id, index);
            }
            self.jobs.insert(tag, Job::Write(index));
            requests.push((
                tag,
                Request::User(UserRequest::Write {
                    also_bbr: bbr,
                    also_flash: flash,
                    items: chunk.to_vec(),
                }),
            ));
        }
        let keep = keep_of(also_bbr, also_flash);
        self.start_progress(config_text::writing_text(count, keep));
        requests
    }

    /// The buttons Hot, Warm, Cold and Restart: open the confirm dialog. They build
    /// nothing.
    pub(crate) fn ask_reset(&mut self, kind: ResetKind) {
        self.open_dialog(Confirm::Reset(kind));
    }

    fn open_dialog(&mut self, confirm: Confirm) {
        self.confirm = Some(confirm);
        self.confirm_fresh = true;
    }

    /// The Cancel of a dialog: nothing is sent and the choice of "Keep" stays.
    pub(crate) fn confirm_cancel(&mut self) {
        self.confirm = None;
        self.drop_single_layers();
    }

    /// "Keep" is back to "Until power off".
    pub(crate) fn forget_keep(&mut self) {
        self.keep = None;
        self.drop_single_layers();
    }

    /// Layers that were set one by one hold for one press only.
    fn drop_single_layers(&mut self) {
        if self.keep.is_none() {
            self.choose_bbr = false;
            self.choose_flash = false;
        }
    }

    /// True when the OK of the open dialog can build a request: the dialog Back to
    /// defaults needs a layer.
    pub(crate) fn confirm_ready(&self) -> bool {
        match &self.confirm {
            Some(Confirm::Defaults { bbr, flash, .. }) => *bbr || *flash,
            Some(_) => true,
            None => false,
        }
    }

    /// USER ACTION: the OK of the open dialog. This builds the requests that the dialog
    /// names: the write, one delete for each chosen layer, or the reset.
    pub(crate) fn confirm_ok(&mut self, tags: &mut TagIssuer) -> Vec<(Tag, Request)> {
        if !self.confirm_ready() {
            return Vec::new();
        }
        let Some(confirm) = self.confirm.take() else {
            return Vec::new();
        };
        match confirm {
            Confirm::Write {
                also_bbr,
                also_flash,
                items,
                with_base,
            } => self.write_requests(tags, also_bbr, also_flash, items, &with_base),
            Confirm::KeepForGood { also_bbr, items } => {
                self.write_requests(tags, also_bbr, true, items, &WithBase::default())
            }
            Confirm::Defaults {
                bbr,
                flash,
                point,
                lists,
            } => {
                let mut requests = Vec::new();
                for (chosen, layer, keys) in [
                    (bbr, Layer::Bbr, lists.keys(Layer::Bbr, point)),
                    (flash, Layer::Flash, lists.keys(Layer::Flash, point)),
                ] {
                    if !chosen {
                        continue;
                    }
                    let tag = tags.issue();
                    self.jobs.insert(tag, Job::Delete(layer));
                    requests.push((
                        tag,
                        Request::User(UserRequest::Delete {
                            bbr: layer == Layer::Bbr,
                            flash: layer == Layer::Flash,
                            keys,
                        }),
                    ));
                }
                self.note = "Deleting the kept settings".to_owned();
                requests
            }
            Confirm::Reset(kind) => {
                let tag = tags.issue();
                self.jobs.insert(tag, Job::Reset(kind));
                self.note = format!("Sending: {}", reset_name(kind));
                vec![(tag, Request::User(UserRequest::Reset(kind)))]
            }
        }
    }
}

/// The keys whose write asks first also in RAM: the time mode, the point and the
/// survey (6.9.28) and the correction messages.
fn asks_first(id: KeyId) -> bool {
    base::of_card(id) || config_base::CORRECTIONS.iter().any(|key| key.id == id)
}

mod base;
mod live;
#[cfg(test)]
pub(crate) use base::tests as card_tests;
mod factory;
mod missing;
mod screen;

pub(crate) use base::WithBase;
pub(crate) use factory::FactoryLists;
pub(crate) use screen::{BBR_UNREADABLE_TEXT, RowState, hit};

#[cfg(test)]
pub(crate) mod tests;
