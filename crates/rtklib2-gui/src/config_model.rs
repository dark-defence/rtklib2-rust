//! The model of the configuration screen: what it reads, what the user edits, what is
//! written and what the receiver kept. It has no `egui` type, no thread and no port, so
//! tests drive it.
//!
//! Safety rule: a request that writes BBR or Flash, deletes configuration or resets the
//! receiver (a [`UserRequest`]) is built only by [`ConfigModel::press_write`] (a button,
//! RAM and BBR only) and by [`ConfigModel::confirm_ok`] (a confirm dialog). Reports,
//! edits, presets and dialogs that only open never build one. The follow-up requests of
//! a report are [`Request::Read`] polls, which change nothing in the receiver.

use std::collections::HashMap;

use rtklib2_formats::ubx::cfg::{
    AckOutcome, KeyId, KeyInfo, Layer, MAX_ITEMS, RawValue, ValGetResult, ValueKind, ValueSize,
    keys,
};

use crate::history::SHORTEST_MEASUREMENT_PERIOD;
use crate::panels::not_listed_text;
use crate::session::{
    GUI_MESSAGE_ITEMS, MSGOUT_ON, RAW_MESSAGE_ITEMS, ReadRequest, Request, RequestOutcome,
    RequestReport, ResetKind, Tag, TagIssuer, UNCERTAIN_CLAUSE, UserRequest,
};

/// The smallest `CFG-RATE-NAV` (6.9.18: "minimum 1").
pub(crate) const RATE_NAV_MIN: u64 = 1;

/// The largest `CFG-RATE-NAV` (6.9.18: "maximum 127").
pub(crate) const RATE_NAV_MAX: u64 = 127;

/// The raw unit of `CFG-RATE-MEAS` in milliseconds (6.9.18: raw unit 1 ms), so the raw
/// value of the shortest period is the number of its milliseconds.
const RATE_MEAS_RAW_MS: u128 = 1;

/// Said in a cell when the layer holds no value for the key.
pub(crate) const NOT_SET_TEXT: &str = "not set";

/// Said in a column when the receiver rejected the poll of the layer (ACK-NAK).
pub(crate) const POLL_REJECTED_TEXT: &str = "poll rejected";

/// Said in a column or an item when no answer came in time.
pub(crate) const NO_ANSWER_TEXT: &str = "no answer";

/// Said on a preset that is off because no RAM read gave values.
pub(crate) const PRESET_NEEDS_READ_TEXT: &str =
    "Press Read all layers first: a preset needs the RAM values.";

/// Said on preset P4 when the read at connect did not give all eight message outputs.
pub(crate) const PRESET_NO_CONNECT_READ_TEXT: &str = "The read at connect did not give all eight message outputs, so their old values are not known.";

/// The reason of a request that was not sent because the connection ended.
pub(crate) const DISCONNECTED_REASON: &str = "disconnected";

/// Said of a write or a delete that has no answer when the connection ends: its frame
/// may have been written, so the receiver may hold the change (never "not sent").
pub(crate) const INTERRUPTED_TEXT: &str = "disconnected before the answer: the receiver may hold the change; read all layers after the next connect";

/// The layers that the screen reads, in the order of the columns (RAM, BBR, Flash,
/// Default; 6.3).
pub(crate) const LAYERS: [Layer; 4] = [Layer::Ram, Layer::Bbr, Layer::Flash, Layer::Default];

/// The note while the layers are read.
const READING_NOTE: &str = "Reading all layers";

/// The name of a layer for the screen.
pub(crate) fn layer_name(layer: Layer) -> &'static str {
    match layer {
        Layer::Ram => "RAM",
        Layer::Bbr => "BBR",
        Layer::Flash => "Flash",
        Layer::Default => "Default",
        Layer::Other(_) => "other layer",
    }
}

/// The groups of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    /// Measurement and navigation rate.
    Rate,
    /// The constellations and their signals.
    Systems,
    /// Navigation settings.
    Navigation,
    /// The RTK setting.
    Rtk,
    /// The time mode.
    TimeMode,
    /// The interference monitor.
    Monitors,
    /// The protocols of the USB port.
    UsbProtocols,
    /// The message outputs on USB.
    MessageOutput,
}

impl Group {
    /// Every group, in the order of the screen.
    pub(crate) const ALL: [Group; 8] = [
        Group::Rate,
        Group::Systems,
        Group::Navigation,
        Group::Rtk,
        Group::TimeMode,
        Group::Monitors,
        Group::UsbProtocols,
        Group::MessageOutput,
    ];

    /// The title of the group.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Group::Rate => "Rate",
            Group::Systems => "Systems and signals",
            Group::Navigation => "Navigation",
            Group::Rtk => "RTK",
            Group::TimeMode => "Time mode",
            Group::Monitors => "Monitors",
            Group::UsbProtocols => "USB protocols",
            Group::MessageOutput => "Message output on USB",
        }
    }

    /// The group of a key: the groups of the Key IDs (bits 23 to 16, 6.2) of one
    /// representative key of each configuration group.
    fn of(id: KeyId) -> Option<Group> {
        let group = id.group();
        if group == keys::RATE_MEAS.id.group() {
            Some(Group::Rate)
        } else if group == keys::SIGNAL_GPS_ENA.id.group() {
            Some(Group::Systems)
        } else if group == keys::NAVSPG_DYNMODEL.id.group() {
            Some(Group::Navigation)
        } else if group == keys::NAVHPG_DGNSSMODE.id.group() {
            Some(Group::Rtk)
        } else if group == keys::TMODE_MODE.id.group() {
            Some(Group::TimeMode)
        } else if group == keys::ITFM_ENABLE.id.group() {
            Some(Group::Monitors)
        } else if group == keys::USBINPROT_UBX.id.group()
            || group == keys::USBOUTPROT_UBX.id.group()
        {
            Some(Group::UsbProtocols)
        } else if group == keys::MSGOUT_UBX_NAV_PVT_USB.id.group() {
            Some(Group::MessageOutput)
        } else {
            None
        }
    }
}

/// One row of a group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ItemRow {
    /// The key.
    pub(crate) info: KeyInfo,
    /// The row is a signal under its constellation row.
    pub(crate) indented: bool,
}

/// Keys of the library that the screen has no row for, so it does not read or delete
/// them either. Without this list the base point would show as raw numbers, and
/// "Back to defaults" would delete a stored base point.
const KEYS_WITHOUT_ROW: [KeyId; 22] = [
    keys::TMODE_POS_TYPE.id,
    keys::TMODE_ECEF_X.id,
    keys::TMODE_ECEF_Y.id,
    keys::TMODE_ECEF_Z.id,
    keys::TMODE_ECEF_X_HP.id,
    keys::TMODE_ECEF_Y_HP.id,
    keys::TMODE_ECEF_Z_HP.id,
    keys::TMODE_LAT.id,
    keys::TMODE_LON.id,
    keys::TMODE_HEIGHT.id,
    keys::TMODE_LAT_HP.id,
    keys::TMODE_LON_HP.id,
    keys::TMODE_HEIGHT_HP.id,
    keys::TMODE_FIXED_POS_ACC.id,
    keys::TMODE_SVIN_MIN_DUR.id,
    keys::TMODE_SVIN_ACC_LIMIT.id,
    keys::MSGOUT_RTCM_3X_TYPE1005_USB.id,
    keys::MSGOUT_RTCM_3X_TYPE1074_USB.id,
    keys::MSGOUT_RTCM_3X_TYPE1084_USB.id,
    keys::MSGOUT_RTCM_3X_TYPE1094_USB.id,
    keys::MSGOUT_RTCM_3X_TYPE1124_USB.id,
    keys::MSGOUT_RTCM_3X_TYPE1230_USB.id,
];

/// True when the screen has a row for the key.
fn has_row(id: KeyId) -> bool {
    !KEYS_WITHOUT_ROW.contains(&id)
}

/// The rows of a group, in the order of the screen. The signals of the group `Systems`
/// stand under their constellation (6.9.23).
pub(crate) fn group_rows(group: Group) -> Vec<ItemRow> {
    let in_group: Vec<KeyInfo> = keys::ALL
        .iter()
        .copied()
        .filter(|info| Group::of(info.id) == Some(group) && has_row(info.id))
        .collect();
    if group != Group::Systems {
        return in_group
            .into_iter()
            .map(|info| ItemRow {
                info,
                indented: false,
            })
            .collect();
    }
    let mut rows = Vec::new();
    for constellation in in_group
        .iter()
        .filter(|info| keys::constellation_enable(info.id).is_none())
    {
        rows.push(ItemRow {
            info: *constellation,
            indented: false,
        });
        for signal in in_group
            .iter()
            .filter(|info| keys::constellation_enable(info.id) == Some(constellation.id))
        {
            rows.push(ItemRow {
                info: *signal,
                indented: true,
            });
        }
    }
    rows
}

/// The keys that the screen reads and deletes: the keys of the library that have a
/// row (see [`KEYS_WITHOUT_ROW`]).
fn screen_keys() -> Vec<KeyId> {
    keys::ALL
        .iter()
        .map(|info| info.id)
        .filter(|id| has_row(*id))
        .collect()
}

/// The info of a key of the library (see [`keys::info`]).
fn info_of(id: KeyId) -> Option<KeyInfo> {
    keys::info(id).copied()
}

/// The most decimals of a number on the screen. The smallest scale of an item with a
/// row is 0.001 (CFG-RATE-MEAS, 6.9.18), so 6 decimals show every value without
/// rounding.
const NUMBER_DECIMALS: usize = 6;

/// A number without trailing zeros: at most [`NUMBER_DECIMALS`] decimals.
fn trim_number(number: f64) -> String {
    let text = format!("{number:.NUMBER_DECIMALS$}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// A rate in Hz as text, for example `10 Hz` or `2.5 Hz`.
pub(crate) fn hz_text(hz: f64) -> String {
    format!("{} Hz", trim_number(hz))
}

/// The text of a value. A listed value of an E1 key shows its name, an unlisted one
/// "not listed (n)", a boolean "true" or "false", a number its unit.
pub(crate) fn value_text(info: &KeyInfo, raw: RawValue) -> String {
    match info.kind {
        ValueKind::L => info
            .to_bool(raw)
            .map_or_else(|_| "invalid".to_owned(), |flag| flag.to_string()),
        ValueKind::E1 => match keys::value_name(info.id, raw.bits()) {
            Some(name) => name.to_owned(),
            None if keys::value_names(info.id).is_empty() => raw.bits().to_string(),
            None => {
                u8::try_from(raw.bits()).map_or_else(|_| raw.bits().to_string(), not_listed_text)
            }
        },
        _ => match info.to_number(raw) {
            Ok(number) => match info.unit {
                Some(unit) => format!("{} {unit}", trim_number(number)),
                None => trim_number(number),
            },
            Err(_) => "invalid".to_owned(),
        },
    }
}

/// The text of a value in a confirm text: a listed name also shows its number, for
/// example `STAT (2)`.
fn confirm_value_text(info: &KeyInfo, raw: RawValue) -> String {
    match keys::value_name(info.id, raw.bits()) {
        Some(name) => format!("{name} ({})", raw.bits()),
        None => value_text(info, raw),
    }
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
        /// The value that the layer holds, or "not set".
        read: String,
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
    /// The text of the status.
    pub(crate) fn text(&self) -> String {
        let mut text = match &self.state {
            ItemState::Pending => "pending".to_owned(),
            ItemState::Acknowledged => "acknowledged".to_owned(),
            ItemState::Confirmed => "confirmed".to_owned(),
            ItemState::Rejected => "rejected".to_owned(),
            ItemState::NoAnswer => NO_ANSWER_TEXT.to_owned(),
            ItemState::Differs { layer, read } => {
                format!("differs: {} holds {read}", layer_name(*layer))
            }
            ItemState::NotSent(reason) => format!("not sent: {reason}"),
            ItemState::Interrupted => INTERRUPTED_TEXT.to_owned(),
        };
        if let Some(note) = self.answer_note {
            if self.state == ItemState::Rejected {
                // "rejected, not certain" says more than "rejected".
                text = note.to_owned();
            } else if text != note {
                text.push_str(&format!("; {note}"));
            }
        }
        if self.readback_failed {
            text.push_str("; read-back failed");
        }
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
    Differs(String),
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
            Some(Verdict::Differs(read)) => Some((*layer, read.clone())),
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
    /// P5: time mode off (rover).
    TimeModeOff,
}

impl Preset {
    /// Every preset, in the order of the screen.
    pub(crate) const ALL: [Preset; 5] = [
        Preset::GuiMessages,
        Preset::RawForRecording,
        Preset::NoNmeaOnUsb,
        Preset::MessagesBeforeConnect,
        Preset::TimeModeOff,
    ];

    /// The name of the preset.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Preset::GuiMessages => "GUI messages",
            Preset::RawForRecording => "Raw for recording",
            Preset::NoNmeaOnUsb => "No NMEA on USB",
            Preset::MessagesBeforeConnect => "Message outputs before the connect",
            Preset::TimeModeOff => "Time mode off (rover)",
        }
    }
}

/// An open dialog. Only `confirm_ok` turns it into requests.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Confirm {
    /// A write that includes Flash: the exact list.
    Write {
        /// Also BBR.
        also_bbr: bool,
        /// Also Flash.
        also_flash: bool,
        /// The items, in the order they go out.
        items: Vec<(KeyId, RawValue)>,
    },
    /// Back to defaults: the layers to delete the saved values from.
    Defaults {
        /// Delete from BBR.
        bbr: bool,
        /// Delete from Flash.
        flash: bool,
    },
    /// A reset.
    Reset(ResetKind),
}

/// A word list with "and": `A`, `A and B`, `A, B and C`.
fn and_list(words: &[&str]) -> String {
    match words {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// "1 item" or "n items".
fn count_text(count: usize) -> String {
    if count == 1 {
        "1 item".to_owned()
    } else {
        format!("{count} items")
    }
}

/// The names of the layers of a write: RAM always, then the chosen ones.
fn write_layer_names(also_bbr: bool, also_flash: bool) -> Vec<&'static str> {
    let mut names = vec![layer_name(Layer::Ram)];
    if also_bbr {
        names.push(layer_name(Layer::Bbr));
    }
    if also_flash {
        names.push(layer_name(Layer::Flash));
    }
    names
}

/// The names of the layers of a delete.
fn delete_layer_names(bbr: bool, flash: bool) -> Vec<&'static str> {
    let mut names = Vec::new();
    if bbr {
        names.push(layer_name(Layer::Bbr));
    }
    if flash {
        names.push(layer_name(Layer::Flash));
    }
    names
}

/// The text of a reset kind for the buttons and the dialog.
pub(crate) fn reset_name(kind: ResetKind) -> &'static str {
    match kind {
        ResetKind::Hot => "Hot start",
        ResetKind::Warm => "Warm start",
        ResetKind::Cold => "Cold start",
        ResetKind::Restart => "Restart",
    }
}

/// The text of a confirm dialog: the action, the layers, the items, the new values.
pub(crate) fn confirm_text(confirm: &Confirm) -> String {
    match confirm {
        Confirm::Write {
            also_bbr,
            also_flash,
            items,
        } => {
            let list: Vec<String> = items
                .iter()
                .map(|(id, raw)| match info_of(*id) {
                    Some(info) => format!("{} = {}", info.name, confirm_value_text(&info, *raw)),
                    None => format!("0x{:08x} = {}", id.value(), raw.bits()),
                })
                .collect();
            format!(
                "Write {} to {}: {}.",
                count_text(items.len()),
                and_list(&write_layer_names(*also_bbr, *also_flash)),
                list.join(", ")
            )
        }
        Confirm::Defaults { bbr, flash } => {
            let names: Vec<&str> = screen_keys()
                .iter()
                .filter_map(|id| info_of(*id).map(|info| info.name))
                .collect();
            let layers = delete_layer_names(*bbr, *flash);
            if layers.is_empty() {
                "Choose BBR, Flash or both. Nothing is deleted until you press Delete.".to_owned()
            } else {
                format!(
                    "Delete {} from {}: {}. The defaults act after a restart.",
                    count_text(names.len()),
                    and_list(&layers),
                    names.join(", ")
                )
            }
        }
        Confirm::Reset(kind) => {
            let (mask, mode) = kind.parameters();
            let parameters = format!("navBbrMask 0x{mask:04x}, resetMode 0x{:02x}.", mode.value());
            match kind {
                ResetKind::Restart => format!(
                    "Restart the receiver: {parameters} The port closes. Values only in RAM are lost. Connect again after the restart."
                ),
                ResetKind::Hot | ResetKind::Warm | ResetKind::Cold => format!(
                    "{} of the GNSS part: {parameters} The port may close; this is not checked yet.",
                    reset_name(*kind)
                ),
            }
        }
    }
}

/// What a report of this model gives the caller.
#[derive(Debug, PartialEq)]
pub(crate) struct ReportEffect {
    /// Requests to queue now. They are polls of kind [`Request::Read`] only.
    pub(crate) follow_up: Vec<(Tag, Request)>,
    /// What the request was, for the status text.
    pub(crate) what: String,
}

/// The kinds of input of an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InputKind {
    /// A check box.
    Bool,
    /// A combo box with the listed names.
    Named,
    /// A number in the unit of the key.
    Number,
}

/// The kind of input of a key.
pub(crate) fn input_kind(info: &KeyInfo) -> InputKind {
    if info.kind == ValueKind::L {
        InputKind::Bool
    } else if !keys::value_names(info.id).is_empty() {
        InputKind::Named
    } else {
        InputKind::Number
    }
}

/// The model of the configuration screen.
#[derive(Debug, Default)]
pub(crate) struct ConfigModel {
    columns: [Column; 4],
    builds: HashMap<usize, ColumnBuild>,
    edited: HashMap<KeyId, RawValue>,
    refused: HashMap<KeyId, String>,
    jobs: HashMap<Tag, Job>,
    writes: Vec<WriteJob>,
    item_job: HashMap<KeyId, usize>,
    connect: ConnectRead,
    confirm: Option<Confirm>,
    choose_bbr: bool,
    choose_flash: bool,
    note: String,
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
        let mut requests = Vec::new();
        for layer in LAYERS {
            requests.extend(self.start_column_read(tags, layer, &screen_keys()));
        }
        self.note = READING_NOTE.to_owned();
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
        let mut requests = Vec::new();
        for chunk in read_keys.chunks(MAX_ITEMS) {
            let tag = tags.issue();
            self.jobs.insert(
                tag,
                Job::Read {
                    layer,
                    keys: chunk.to_vec(),
                    purpose: ReadPurpose::Column,
                },
            );
            requests.push((
                tag,
                Request::Read(ReadRequest {
                    layer,
                    keys: chunk.to_vec(),
                }),
            ));
        }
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

    /// The text of a cell: the value of the key in the layer, or why there is none.
    pub(crate) fn cell_text(&self, layer: Layer, info: &KeyInfo) -> String {
        match self.column(layer) {
            Column::Unread => String::new(),
            Column::Waiting => "reading".to_owned(),
            Column::Values { values, .. } => values
                .get(&info.id)
                .map_or_else(|| NOT_SET_TEXT.to_owned(), |raw| value_text(info, *raw)),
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
                self.on_read(layer, &asked, purpose, report);
                match purpose {
                    ReadPurpose::Column => format!("Read of {}", layer_name(layer)),
                    ReadPurpose::ReadBack(_) => format!("Read-back of {}", layer_name(layer)),
                }
            }
            Job::Write(index) => {
                follow_up = self.on_write_report(tags, index, report);
                self.write_name(index)
            }
            Job::Delete(layer) => {
                follow_up = self.on_delete_report(tags, layer, report);
                format!("Delete from {}", layer_name(layer))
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
        // Every request has its report, so nothing is read now. A newer note stays.
        if self.note == READING_NOTE && !self.busy() {
            self.note.clear();
        }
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
                Some(Job::Delete(layer)) => {
                    let name = layer_name(*layer);
                    self.note = format!("Delete from {name}: {INTERRUPTED_TEXT}");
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

    fn on_read(
        &mut self,
        layer: Layer,
        asked: &[KeyId],
        purpose: ReadPurpose,
        report: &RequestReport,
    ) {
        let Some(index) = column_index(layer) else {
            return;
        };
        match purpose {
            ReadPurpose::Column => {
                let Some(mut build) = self.builds.remove(&index) else {
                    return;
                };
                match (&report.outcome, Self::answered(report)) {
                    (RequestOutcome::NotSent(reason), _) => {
                        build.not_sent = Some(reason.clone());
                    }
                    (_, Some(values)) => build.values.extend(values),
                    (RequestOutcome::Read(result), None) => {
                        if result.outcome == AckOutcome::Rejected {
                            build.rejected = true;
                        } else {
                            build.no_answer = true;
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
                    return;
                };
                job.readback_uncertain |= report.uncertain;
                for (id, written) in &job.items {
                    let verdict = match &answer {
                        None => Verdict::Failed,
                        Some(values) => match values.get(id) {
                            Some(read) if read == written => Verdict::Matches,
                            Some(read) => Verdict::Differs(info_of(*id).map_or_else(
                                || read.bits().to_string(),
                                |info| value_text(&info, *read),
                            )),
                            None => Verdict::Differs(NOT_SET_TEXT.to_owned()),
                        },
                    };
                    job.verdicts.insert((*id, layer.value()), verdict);
                }
            }
        }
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
        let name = layer_name(layer);
        match &report.outcome {
            RequestOutcome::Ack(AckOutcome::Acked) => {
                self.note =
                    format!("Delete from {name} acknowledged. The defaults act after a restart.");
                if report.uncertain {
                    self.note.push_str(UNCERTAIN_CLAUSE);
                }
                self.restart_hint = true;
                self.start_column_read(tags, layer, &screen_keys())
            }
            // A certain rejection is final. An uncertain one can be the late answer of an
            // earlier message, and no answer says nothing: the read of the layer decides.
            RequestOutcome::Ack(AckOutcome::Rejected) if !report.uncertain => {
                self.note = format!("Delete from {name} rejected by the receiver");
                Vec::new()
            }
            RequestOutcome::Ack(AckOutcome::Rejected) => {
                self.note = format!("Delete from {name}: rejected, not certain{UNCERTAIN_CLAUSE}");
                self.start_column_read(tags, layer, &screen_keys())
            }
            RequestOutcome::NotSent(reason) => {
                self.note = format!("Delete from {name} was not sent: {reason}");
                Vec::new()
            }
            _ => {
                self.note = format!("Delete from {name}: no answer from the receiver");
                self.start_column_read(tags, layer, &screen_keys())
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
    pub(crate) fn is_changed(&self, id: KeyId) -> bool {
        match (self.edited.get(&id), self.ram_value(id)) {
            (Some(edited), Some(ram)) => *edited != ram,
            _ => false,
        }
    }

    /// The reason that the last edit of an item was refused.
    pub(crate) fn refused(&self, id: KeyId) -> Option<&str> {
        self.refused.get(&id).map(String::as_str)
    }

    /// Checks that the item may be edited now.
    fn check_editable(&mut self, id: KeyId) -> Result<KeyInfo, String> {
        let Some(info) = info_of(id) else {
            return Err("unknown key".to_owned());
        };
        if !self.is_editable(id) {
            let reason = "this item cannot be edited now".to_owned();
            self.refused.insert(id, reason.clone());
            return Err(reason);
        }
        Ok(info)
    }

    /// Takes a refusal or a value for an item.
    fn take_edit(&mut self, id: KeyId, result: Result<RawValue, String>) -> Result<(), String> {
        match result {
            Ok(raw) => {
                self.edited.insert(id, raw);
                self.refused.remove(&id);
                Ok(())
            }
            Err(reason) => {
                // A refused text leaves no older accepted value for the next write.
                self.edited.remove(&id);
                self.refused.insert(id, reason.clone());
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
        let result = info
            .raw_from_number(number)
            .map_err(|error| error.to_string())
            .and_then(|raw| check_limits(&info, raw).map(|()| raw));
        self.take_edit(id, result)
    }

    /// Sets the edited value from the text of an input field.
    pub(crate) fn set_number_text(&mut self, id: KeyId, text: &str) -> Result<(), String> {
        match text.trim().parse::<f64>() {
            Ok(number) => self.set_number(id, number),
            Err(_) => {
                let reason = "this is not a number".to_owned();
                self.edited.remove(&id);
                self.refused.insert(id, reason.clone());
                Err(reason)
            }
        }
    }

    /// The number of an item as the input field shows it, without the unit.
    pub(crate) fn edit_text(&self, info: &KeyInfo) -> String {
        self.current_value(info.id)
            .and_then(|raw| info.to_number(raw).ok())
            .map(trim_number)
            .unwrap_or_default()
    }

    /// The text of the rate of an item: for `CFG-RATE-MEAS` the measurement rate, for
    /// `CFG-RATE-NAV` the navigation rate (measurement rate / `CFG-RATE-NAV`, 6.9.18).
    pub(crate) fn rate_text(&self, id: KeyId) -> Option<String> {
        let measurement = self
            .current_value(keys::RATE_MEAS.id)
            .and_then(|raw| keys::RATE_MEAS.to_number(raw).ok())
            .filter(|seconds| *seconds > 0.0)
            .map(|seconds| 1.0 / seconds)?;
        if id == keys::RATE_MEAS.id {
            return Some(hz_text(measurement));
        }
        if id == keys::RATE_NAV.id {
            let divisor = self.current_value(keys::RATE_NAV.id)?.bits();
            if divisor == 0 {
                return None;
            }
            return Some(hz_text(measurement / divisor as f64));
        }
        None
    }

    /// The items that a write would send: edited items with a RAM value that they
    /// differ from, in the order of the key list. A signal whose constellation is off
    /// is left out (6.9.23).
    pub(crate) fn changes(&self) -> Vec<(KeyId, RawValue)> {
        keys::ALL
            .iter()
            .filter_map(|info| {
                let edited = *self.edited.get(&info.id)?;
                let ram = self.ram_value(info.id)?;
                (edited != ram && !self.gated_off(info.id)).then_some((info.id, edited))
            })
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
    /// editable items, except `CFG-TMODE-MODE` for P5. It builds no request and writes
    /// nothing: the user still presses Write.
    pub(crate) fn apply_preset(&mut self, preset: Preset) -> usize {
        if !self.preset_active(preset) {
            return 0;
        }
        let mut set = 0;
        for (id, raw) in self.preset_values(preset) {
            // P5 may set the time mode, which no edit can set.
            let time_mode = id == keys::TMODE_MODE.id
                && preset == Preset::TimeModeOff
                && self.ram_value(id).is_some();
            let allowed = time_mode || self.is_editable(id);
            if allowed {
                self.edited.insert(id, raw);
                self.refused.remove(&id);
                set += 1;
            }
        }
        self.note = format!(
            "Preset {}: {} set. Press Write to send.",
            preset.name(),
            count_text(set)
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
            Preset::TimeModeOff => {
                // Table 52 (6.9.28): the listed value named DISABLED.
                keys::value_names(keys::TMODE_MODE.id)
                    .iter()
                    .find(|(_, name)| *name == "DISABLED")
                    .and_then(|(bits, _)| RawValue::new(ValueSize::One, *bits).ok())
                    .map(|raw| vec![(keys::TMODE_MODE.id, raw)])
                    .unwrap_or_default()
            }
        }
    }

    // ---- buttons and dialogs ---------------------------------------------------------

    /// The choice "also write BBR".
    pub(crate) fn choose_bbr(&mut self, value: bool) {
        self.choose_bbr = value;
    }

    /// The choice "also write Flash".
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

    /// The last note of the screen.
    pub(crate) fn note(&self) -> &str {
        &self.note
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
        let names: Vec<&str> = job.layers.iter().map(|layer| layer_name(*layer)).collect();
        format!(
            "Write {} to {}",
            count_text(job.items.len()),
            and_list(&names)
        )
    }

    /// USER ACTION: the button Write changes. Builds the VALSET requests for RAM and the
    /// chosen BBR when Flash is not chosen. With Flash chosen it builds nothing and opens
    /// the confirm dialog; [`ConfigModel::confirm_ok`] builds the requests. The choices
    /// of BBR and Flash are off again after the button.
    pub(crate) fn press_write(&mut self, tags: &mut TagIssuer) -> Vec<(Tag, Request)> {
        let (also_bbr, also_flash) = self.chosen_layers();
        // The choices are off after every press, also when nothing is written.
        self.choose_bbr = false;
        self.choose_flash = false;
        if self.busy() {
            self.note = "Wait: an earlier request has no report yet".to_owned();
            return Vec::new();
        }
        let items = self.changes();
        if items.is_empty() {
            self.note = "No changes".to_owned();
            return Vec::new();
        }
        if also_flash {
            self.confirm = Some(Confirm::Write {
                also_bbr,
                also_flash,
                items,
            });
            return Vec::new();
        }
        self.write_requests(tags, also_bbr, also_flash, items)
    }

    /// Makes the VALSET requests of a write, in lists of at most [`MAX_ITEMS`].
    fn write_requests(
        &mut self,
        tags: &mut TagIssuer,
        also_bbr: bool,
        also_flash: bool,
        items: Vec<(KeyId, RawValue)>,
    ) -> Vec<(Tag, Request)> {
        let mut layers = vec![Layer::Ram];
        if also_bbr {
            layers.push(Layer::Bbr);
        }
        if also_flash {
            layers.push(Layer::Flash);
        }
        let mut requests = Vec::new();
        for chunk in items.chunks(MAX_ITEMS) {
            let tag = tags.issue();
            let index = self.writes.len();
            self.writes.push(WriteJob {
                items: chunk.to_vec(),
                layers: layers.clone(),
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
                    also_bbr,
                    also_flash,
                    items: chunk.to_vec(),
                }),
            ));
        }
        self.note = format!("Writing {}", count_text(items.len()));
        requests
    }

    /// The button Back to defaults: opens the dialog with both layers off.
    pub(crate) fn ask_defaults(&mut self) {
        if !self.busy() {
            self.confirm = Some(Confirm::Defaults {
                bbr: false,
                flash: false,
            });
        }
    }

    /// The check boxes of the dialog Back to defaults.
    pub(crate) fn set_defaults_layers(&mut self, bbr: bool, flash: bool) {
        if let Some(Confirm::Defaults { .. }) = self.confirm {
            self.confirm = Some(Confirm::Defaults { bbr, flash });
        }
    }

    /// The buttons Hot, Warm, Cold and Restart: open the confirm dialog. They build
    /// nothing.
    pub(crate) fn ask_reset(&mut self, kind: ResetKind) {
        self.confirm = Some(Confirm::Reset(kind));
    }

    /// The Cancel of a dialog: nothing is sent.
    pub(crate) fn confirm_cancel(&mut self) {
        self.confirm = None;
        self.choose_bbr = false;
        self.choose_flash = false;
    }

    /// True when the OK of the open dialog can build a request: the dialog Back to
    /// defaults needs a layer.
    pub(crate) fn confirm_ready(&self) -> bool {
        match &self.confirm {
            Some(Confirm::Defaults { bbr, flash }) => *bbr || *flash,
            Some(_) => true,
            None => false,
        }
    }

    /// USER ACTION: the OK of the open dialog. This builds the requests that the dialog
    /// names: the Flash write, one delete for each chosen layer, or the reset.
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
            } => self.write_requests(tags, also_bbr, also_flash, items),
            Confirm::Defaults { bbr, flash } => {
                let mut requests = Vec::new();
                for (chosen, layer) in [(bbr, Layer::Bbr), (flash, Layer::Flash)] {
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
                            keys: screen_keys(),
                        }),
                    ));
                }
                self.note = "Deleting the saved values".to_owned();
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

/// The limits of the document (6.9.18) for a raw value, as text of the refusal.
fn check_limits(info: &KeyInfo, raw: RawValue) -> Result<(), String> {
    if info.id == keys::RATE_MEAS.id {
        let shortest = SHORTEST_MEASUREMENT_PERIOD.as_millis() / RATE_MEAS_RAW_MS;
        if u128::from(raw.bits()) < shortest {
            return Err(format!(
                "the measurement period must be at least {} ms",
                shortest
            ));
        }
    } else if info.id == keys::RATE_NAV.id && !(RATE_NAV_MIN..=RATE_NAV_MAX).contains(&raw.bits()) {
        return Err(format!(
            "the navigation ratio must be from {RATE_NAV_MIN} to {RATE_NAV_MAX}"
        ));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
