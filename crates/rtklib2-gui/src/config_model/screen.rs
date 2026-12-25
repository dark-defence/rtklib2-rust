//! What the view asks the model for: the state beside a setting, the line of the bar,
//! the values after power off, the choice "Keep" and the words of the open dialog.

use rtklib2_formats::ubx::cfg::{KeyId, KeyInfo, Layer, RawValue, keys};

use super::{Column, ConfigModel, Confirm, ItemState, Keep, base, fields_of, info_of, screen_keys};
use crate::config_base::{self, ROVER, SURVEY};
use crate::config_text::{self, Entry, Group};
use crate::session::ResetKind;

/// Said when "With backup battery" cannot be chosen.
pub(crate) const BBR_UNREADABLE_TEXT: &str =
    "The receiver does not show the values of its backup battery.";

/// Said when the backup battery cannot be read and is left as it is.
pub(super) fn bbr_wins_line() -> String {
    format!("{BBR_UNREADABLE_TEXT} An older value there would win after a restart.")
}

/// The place of `query` in `text`, without regard to case. The texts of the view and
/// the u-blox names are ASCII.
pub(crate) fn hit(text: &str, query: &str) -> Option<std::ops::Range<usize>> {
    let query = query.trim().to_ascii_lowercase();
    if query.is_empty() {
        return None;
    }
    let start = text.to_ascii_lowercase().find(&query)?;
    Some(start..start + query.len())
}

/// What stands beside a setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowState {
    Nothing,
    /// The typed text is wrong.
    Wrong(String),
    /// The write is under way.
    Writing(String),
    /// The write ended in another way than asked.
    Problem(String),
    /// Changed and not written; the value that was read.
    Changed(String),
    /// The value after power off differs from the value of now.
    AfterPowerOff(String),
}

/// The line of the bar at the bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Bar {
    pub(crate) text: String,
    /// A wrong value waits.
    pub(crate) wrong: bool,
    /// There are edits, so "Undo all", "Keep" and "Write" are of use.
    pub(crate) edits: bool,
    /// The line says how many settings are lost at power off.
    pub(crate) lost: bool,
}

/// The words of a dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Dialog {
    pub(crate) title: String,
    /// The line above the rows.
    pub(crate) intro: Option<String>,
    /// Name, new value and old value.
    pub(crate) rows: Vec<[String; 3]>,
    pub(crate) points: Vec<&'static str>,
    pub(crate) lines: Vec<String>,
    /// The button that does it.
    pub(crate) ok: String,
}

/// "1 change" or "2 changes".
fn many(count: usize, one: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {one}s")
    }
}

/// The signals that are used together, or neither (UBX-18010802 R12, 3.1.4.3).
const PAIRS: [(KeyId, KeyId); 4] = [
    (keys::SIGNAL_GPS_L1CA_ENA.id, keys::SIGNAL_GPS_L2C_ENA.id),
    (keys::SIGNAL_GAL_E1_ENA.id, keys::SIGNAL_GAL_E5B_ENA.id),
    (keys::SIGNAL_GLO_L1_ENA.id, keys::SIGNAL_GLO_L2_ENA.id),
    (keys::SIGNAL_QZSS_L1CA_ENA.id, keys::SIGNAL_QZSS_L2C_ENA.id),
];

impl ConfigModel {
    // ---- states ----------------------------------------------------------------

    /// What stands beside the setting. A value of two parts has one state.
    pub(crate) fn row_state(&self, info: &KeyInfo) -> RowState {
        let id = info.id;
        if let Some(reason) = self.field_error(id) {
            return RowState::Wrong(reason);
        }
        if let Some(reason) = self.refused(id)
            && self.is_editable(id)
        {
            return RowState::Wrong(reason.to_owned());
        }
        let fine = config_base::fine_of(id).map(|fine| fine.id);
        for part in [Some(id), fine].into_iter().flatten() {
            if let Some(status) = self.item_status(part)
                && status.state != ItemState::Confirmed
            {
                let waits = !status.readback_failed
                    && matches!(
                        status.state,
                        ItemState::Pending | ItemState::Acknowledged | ItemState::NoAnswer
                    );
                let text = status.text(info);
                return if waits {
                    RowState::Writing(text)
                } else {
                    RowState::Problem(text)
                };
            }
        }
        if self.is_changed(id)
            && let Some(was) = self.value_in_words(info, |id| self.ram_value(id))
        {
            return RowState::Changed(was);
        }
        let later = self.value_in_words(info, |id| self.after_power_off(id));
        let now = self.value_in_words(info, |id| self.ram_value(id));
        match (later, now) {
            (Some(later), Some(now)) if later != now && !self.hidden(id) => {
                RowState::AfterPowerOff(later)
            }
            _ => RowState::Nothing,
        }
    }

    /// The value of a setting in words, from the values of its keys.
    fn value_in_words(
        &self,
        info: &KeyInfo,
        value: impl Fn(KeyId) -> Option<RawValue>,
    ) -> Option<String> {
        if config_base::fine_of(info.id).is_some() {
            config_base::steps(info.id, value).map(|steps| config_base::plain(info.id, steps))
        } else {
            value(info.id).map(|raw| config_text::plain(info, raw))
        }
    }

    /// The words of a setting that its constellation or its partner signal asks for.
    pub(crate) fn hint(&self, id: KeyId) -> Option<String> {
        let on = |id| self.current_value(id).is_some_and(|raw| raw.bits() != 0);
        if let Some(constellation) = keys::constellation_enable(id)
            && self.current_value(constellation).is_some()
            && !on(constellation)
        {
            return Some(format!(
                "Switch {} on first.",
                config_text::name_of(constellation)
            ));
        }
        if id == keys::SIGNAL_BDS_B2_ENA.id && on(id) && !on(keys::SIGNAL_BDS_B1_ENA.id) {
            return Some("Works only together with B1.".to_owned());
        }
        let partner = PAIRS.iter().find_map(|&(first, second)| match id {
            _ if id == first => Some(second),
            _ if id == second => Some(first),
            _ => None,
        })?;
        self.current_value(partner)?;
        (self.current_value(id).is_some() && on(id) != on(partner))
            .then(|| format!("Needs the same as {}.", config_text::name_of(partner)))
    }

    /// The value that the receiver has after power off: that of the backup battery,
    /// else of Flash, else the factory one (6.3). A layer that was not read is left
    /// out.
    pub(crate) fn after_power_off(&self, id: KeyId) -> Option<RawValue> {
        [Layer::Bbr, Layer::Flash, Layer::Default]
            .into_iter()
            .find_map(|layer| self.layer_value(layer, id))
    }

    /// The value of a key in a layer that was read.
    fn layer_value(&self, layer: Layer, id: KeyId) -> Option<RawValue> {
        match self.column(layer) {
            Column::Values { values, .. } => values.get(&id).copied(),
            _ => None,
        }
    }

    /// The keys whose value is lost at power off, in the order of the key list: both
    /// keys of a value of two parts. The messages to this computer do not count: the
    /// program sets them at each Connect.
    pub(crate) fn lost_keys(&self) -> Vec<KeyId> {
        screen_keys()
            .into_iter()
            .filter(|id| self.is_lost(*id))
            .collect()
    }

    /// True when the setting is one of [`ConfigModel::lost_keys`]. A point or a
    /// survey that the type of the receiver does not use is not lost.
    pub(crate) fn is_lost(&self, id: KeyId) -> bool {
        let differs = |id| {
            matches!(
                (self.after_power_off(id), self.ram_value(id)),
                (Some(later), Some(now)) if later != now
            )
        };
        config_text::entry_of(id).is_some_and(|entry| entry.group != Group::Messages)
            && (!config_base::of_time_mode(id) || self.keys_of_read_base().contains(&id))
            && (differs(id) || config_base::partner(id).is_some_and(differs))
    }

    /// The number of fields that hold a wrong text, and the point when no base can
    /// have it.
    pub(crate) fn wrong_count(&self) -> usize {
        let texts = screen_keys()
            .into_iter()
            .filter(|id| {
                if base::of_card(*id) {
                    self.field_error(*id).is_some()
                } else {
                    self.refused(*id).is_some() && self.is_editable(*id)
                }
            })
            .count();
        texts + usize::from(self.point_error().is_some())
    }

    /// The number of settings of a group that are changed or wrong.
    pub(crate) fn changed_in(&self, group: Group) -> usize {
        super::group_rows(group)
            .into_iter()
            .filter(|entry| self.is_changed(entry.key.id) || self.refused(entry.key.id).is_some())
            .count()
    }

    /// The number of settings of the last press of Write, when every one of them was
    /// read back with its value.
    fn written_count(&self) -> Option<usize> {
        let (first, count) = self.last_write?;
        let jobs = self.writes.get(first..)?;
        jobs.iter()
            .all(|job| {
                job.items
                    .iter()
                    .all(|(id, _)| job.status(*id).state == ItemState::Confirmed)
            })
            .then_some(count)
    }

    /// The line of the bar at the bottom.
    pub(crate) fn bar(&self) -> Bar {
        let wrong = self.wrong_count();
        let changed = fields_of(self.changes().into_iter().map(|(id, _)| id));
        let changes = changed + wrong;
        let mut lost = false;
        let text = if self.busy() {
            "Waiting for the receiver.".to_owned()
        } else if wrong > 0 {
            format!("{}, {wrong} wrong", many(changes, "change"))
        } else if changes > 0 {
            format!("{} not written", many(changes, "change"))
        } else if let Some(count) = self.written_count() {
            format!("{} written and read back", many(count, "change"))
        } else {
            let count = fields_of(self.lost_keys().into_iter());
            lost = count > 0;
            match count {
                0 => "Nothing changed".to_owned(),
                1 => "1 setting is lost at power off".to_owned(),
                count => format!("{count} settings are lost at power off"),
            }
        };
        Bar {
            text,
            wrong: wrong > 0,
            edits: changes > 0,
            lost,
        }
    }

    // ---- edits ------------------------------------------------------------------

    /// Takes back every edit.
    pub(crate) fn undo_all(&mut self) {
        let ids: Vec<KeyId> = self
            .edited
            .keys()
            .chain(self.drafts.keys())
            .copied()
            .collect();
        for id in ids {
            self.item_job.remove(&id);
        }
        self.edited.clear();
        self.drafts.clear();
        self.other.clear();
        self.forget_card();
        self.last_write = None;
    }

    /// Sets the factory value of a setting as an edit.
    pub(crate) fn use_factory(&mut self, id: KeyId) {
        if let Some(raw) = self.factory_value(id) {
            self.drafts.remove(&id);
            self.other.remove(&id);
            self.accept(id, raw);
        }
    }

    /// The factory value, when the setting can take it and has another one.
    pub(crate) fn factory_value(&self, id: KeyId) -> Option<RawValue> {
        let raw = self.layer_value(Layer::Default, id)?;
        (self.is_editable(id) && self.current_value(id) != Some(raw)).then_some(raw)
    }

    // ---- the view ---------------------------------------------------------------

    /// True once for each connection, when nothing was read yet and nothing runs: the
    /// view then reads by itself. It asks for polls only.
    pub(crate) fn auto_read(&mut self, connected: bool) -> bool {
        let nothing = self.columns.iter().all(|column| *column == Column::Unread);
        if !connected || self.auto_read_done || self.busy() || !nothing {
            return false;
        }
        self.auto_read_done = true;
        true
    }

    pub(crate) fn details_open(&self, id: KeyId) -> bool {
        self.details.contains(&id)
    }

    pub(crate) fn toggle_details(&mut self, id: KeyId) {
        if !self.details.remove(&id) {
            self.details.insert(id);
        }
    }

    /// "Other..." of a list is chosen: its field shows.
    pub(crate) fn other_chosen(&self, id: KeyId) -> bool {
        self.other.contains(&id)
    }

    pub(crate) fn choose_other(&mut self, id: KeyId, other: bool) {
        if other {
            self.other.insert(id);
        } else {
            self.other.remove(&id);
            self.drafts.remove(&id);
        }
    }

    // ---- keep -------------------------------------------------------------------

    /// The backup battery layer was read, so that a write there can be checked.
    pub(crate) fn bbr_readable(&self) -> bool {
        matches!(self.column(Layer::Bbr), Column::Values { .. })
    }

    /// The choice of the list "Keep".
    pub(crate) fn keep(&self) -> Keep {
        match (self.keep, self.choose_bbr, self.choose_flash) {
            (Some(keep), _, _) => keep,
            (None, _, true) => Keep::ForGood,
            (None, true, false) => Keep::Battery,
            (None, false, false) => Keep::PowerOff,
        }
    }

    pub(crate) fn set_keep(&mut self, keep: Keep) {
        if keep == Keep::Battery && !self.bbr_readable() {
            return;
        }
        self.keep = Some(keep);
        (self.choose_bbr, self.choose_flash) = self.layers_of(keep);
    }

    /// "Also BBR" and "also Flash" of a choice. For good takes the backup battery
    /// too, for an older value there would win over Flash at the next start.
    pub(super) fn layers_of(&self, keep: Keep) -> (bool, bool) {
        match keep {
            Keep::PowerOff => (false, false),
            Keep::Battery => (self.bbr_readable(), false),
            Keep::ForGood => (self.bbr_readable(), true),
        }
    }

    // ---- search and "Show" ------------------------------------------------------

    /// The typed search.
    pub(crate) fn search(&self) -> &str {
        &self.search
    }

    pub(crate) fn set_search(&mut self, search: String) {
        self.search = search;
    }

    /// Only the changed settings are shown, or else only the lost ones.
    pub(crate) fn only(&self) -> bool {
        self.only
    }

    pub(crate) fn set_only(&mut self, only: bool) {
        self.only = only;
    }

    /// True when a search or "Show" leaves settings out.
    pub(crate) fn filtered(&self) -> bool {
        self.only || !self.search.trim().is_empty()
    }

    /// "Show" ends when the bar has nothing that it could show and no field holds a
    /// text.
    pub(crate) fn end_empty_show(&mut self) {
        let bar = self.bar();
        self.only &= bar.edits || bar.lost || !self.drafts.is_empty();
    }

    /// True when the view shows the setting: the search is in its name, its help
    /// line or its u-blox name, and "Show" lists it.
    pub(crate) fn shows(&self, entry: &Entry) -> bool {
        let query = self.search.trim();
        let found = query.is_empty()
            || [entry.name, entry.help, entry.key.name]
                .iter()
                .any(|text| hit(text, query).is_some());
        let id = entry.key.id;
        // A field with a text stays while the user types, also at the value of now.
        let listed = !self.only
            || self.drafts.contains_key(&id)
            || if self.bar().edits {
                self.is_changed(id)
                    || self.refused(id).is_some() && self.is_editable(id)
                    // A field of the card that stops the write.
                    || self.field_error(id).is_some()
            } else {
                self.is_lost(id)
            };
        found && listed
    }

    // ---- dialogs ----------------------------------------------------------------

    /// The button "Keep for good...": asks to keep the values of now of the settings
    /// that would be lost, or of `one` of them. A base keeps its type only together
    /// with its point or its survey. It writes nothing itself.
    pub(crate) fn ask_keep(&mut self, one: Option<KeyId>) {
        if self.busy() {
            return;
        }
        let mut ids = self.lost_keys();
        if let Some(one) = one {
            ids.retain(|id| config_base::main_of(*id) == one);
        }
        if ids.iter().any(|id| base::of_card(*id))
            && self.ram_mode().is_some_and(|mode| mode != ROVER)
        {
            ids.extend(self.keys_of_read_base());
        }
        let items: Vec<(KeyId, RawValue)> = screen_keys()
            .into_iter()
            .filter(|id| ids.contains(id))
            .filter_map(|id| Some((id, self.ram_value(id)?)))
            .collect();
        if items.is_empty() {
            return;
        }
        let also_bbr = self.bbr_readable();
        self.confirm_without_bbr = !also_bbr;
        self.open_dialog(Confirm::KeepForGood { also_bbr, items });
    }

    fn keep_dialog(&self, items: &[(KeyId, RawValue)]) -> Dialog {
        let value = |wanted| {
            items
                .iter()
                .find(|(id, _)| *id == wanted)
                .map(|(_, raw)| *raw)
        };
        let rows: Vec<[String; 3]> = items
            .iter()
            .filter(|(id, _)| config_base::main_of(*id) == *id)
            .filter_map(|(id, _)| {
                let info = info_of(*id)?;
                let now = self.value_in_words(&info, value)?;
                let later = self
                    .value_in_words(&info, |id| self.after_power_off(id))
                    .filter(|later| *later != now)
                    .map(|later| format!("else {later} after power off"));
                Some([config_text::name_of(*id), now, later.unwrap_or_default()])
            })
            .collect();
        let mut lines = vec![
            "The receiver keeps the values that it has now and starts with them after a restart."
                .to_owned(),
        ];
        lines.extend(self.without_bbr_line());
        let ok = format!("Keep {}", config_text::settings_text(rows.len()));
        Dialog {
            title: "Keep these settings for good?".to_owned(),
            intro: None,
            rows,
            points: Vec::new(),
            lines,
            ok,
        }
    }

    /// The line of a write for good that leaves the backup battery out.
    fn without_bbr_line(&self) -> Option<String> {
        self.confirm_without_bbr.then(bbr_wins_line)
    }

    /// True once after a dialog was opened.
    pub(crate) fn take_fresh_dialog(&mut self) -> bool {
        std::mem::take(&mut self.confirm_fresh)
    }

    /// The words of the open dialog.
    pub(crate) fn dialog(&self) -> Option<Dialog> {
        Some(match self.confirm.as_ref()? {
            Confirm::Write {
                also_bbr,
                also_flash,
                items,
                with_base,
            } => self.write_dialog(*also_bbr, *also_flash, items, &with_base.keys),
            Confirm::Defaults {
                bbr,
                flash,
                point,
                lists,
            } => self.factory_dialog(*bbr, *flash, *point, lists),
            Confirm::KeepForGood { items, .. } => self.keep_dialog(items),
            Confirm::Reset(kind) => reset_dialog(*kind),
        })
    }

    fn write_dialog(
        &self,
        bbr: bool,
        flash: bool,
        items: &[(KeyId, RawValue)],
        with_base: &[KeyId],
    ) -> Dialog {
        let mode = keys::TMODE_MODE.id;
        let bits = |wanted| {
            items
                .iter()
                .zip(&self.confirm_was)
                .find(|((id, _), _)| *id == wanted)
                .map(|((_, raw), was)| (raw.bits(), was.bits()))
        };
        let to_rover = matches!(bits(mode), Some((ROVER, was)) if was != ROVER);
        let to_base = matches!(bits(mode), Some((new, ROVER)) if new != ROVER);
        // A switch to base shows the messages that it turns on in one line.
        let turned_on = |id| {
            to_base
                && config_base::CORRECTIONS.iter().any(|key| key.id == id)
                && matches!(bits(id), Some((new, 0)) if new != 0)
        };
        let new = |id| items.iter().find(|item| item.0 == id).map(|item| item.1);
        let was = |id| {
            items
                .iter()
                .position(|item| item.0 == id)
                .and_then(|index| self.confirm_was.get(index).copied())
        };
        let mut rows: Vec<[String; 3]> = items
            .iter()
            .filter(|(id, _)| config_base::main_of(*id) == *id && !turned_on(*id))
            .filter(|(id, _)| !with_base.contains(id))
            .filter_map(|(id, _)| {
                let info = info_of(*id)?;
                let now = self.value_in_words(&info, new)?;
                let before = self.value_in_words(&info, was)?;
                Some([config_text::name_of(*id), now, format!("was {before}")])
            })
            .collect();
        let on = items.iter().filter(|(id, _)| turned_on(*id)).count();
        if on > 0 {
            rows.push([
                "Corrections for rovers".to_owned(),
                format!("{} on", many(on, "message")),
                String::new(),
            ]);
        }
        // What is kept with the base is named in one line, without its numbers.
        if !with_base.is_empty() {
            let what = if self.mode() == Some(SURVEY) {
                "Settings of the survey"
            } else {
                "Base point"
            };
            rows.push([what, "kept with it", ""].map(str::to_owned));
        }
        let kept = if flash {
            "Kept: for good. After a restart the receiver starts with these values."
        } else if bbr {
            "Kept: with backup battery. After a restart the receiver starts with these values while the battery lasts."
        } else {
            "Kept: until power off. After power off the receiver works as before."
        };
        // A memory gets a new point of a base and keeps the type of a rover.
        let new_point = items
            .iter()
            .any(|(id, _)| config_base::of_time_mode(*id) && !with_base.contains(id));
        let stays_rover = (bbr || flash)
            && new_point
            && bits(mode).is_none()
            && self.mode() != Some(ROVER)
            && self
                .after_power_off(mode)
                .is_some_and(|raw| raw.bits() == ROVER);
        let kept = if stays_rover {
            let prefix = if flash {
                "Kept: for good."
            } else {
                "Kept: with backup battery."
            };
            format!("{prefix} {ROVER_AFTER_RESTART}")
        } else {
            kept.to_owned()
        };
        let mut lines = vec![kept];
        lines.extend(self.without_bbr_line());
        let (title, points, ok) = if to_rover {
            let mut points = vec![
                "The receiver stops sending its base point. Rovers that use this base lose their RTK result.",
            ];
            if self.point_stored() {
                points.push(
                    "The stored base point stays in the receiver. Switch back to Base to use it again.",
                );
            }
            let others_on = config_base::CORRECTIONS[1..].iter().any(|key| {
                self.current_value(key.id)
                    .is_some_and(|raw| raw.bits() != 0)
            });
            if others_on {
                points.push(
                    "The other correction messages on USB stay on. You can switch them off under Corrections for rovers.",
                );
            }
            ("Change from base to rover?", points, "Change to rover")
        } else if to_base {
            let point = if bits(mode).is_some_and(|(new, _)| new == SURVEY) {
                "The survey starts at once. The receiver sends its base point when the survey has ended."
            } else {
                "Check the numbers: an error of the point goes into every rover position."
            };
            ("Change from rover to base?", vec![point], "Change to base")
        } else {
            ("Write to the receiver?", Vec::new(), "Write")
        };
        Dialog {
            title: title.to_owned(),
            intro: None,
            rows,
            points,
            lines,
            ok: ok.to_owned(),
        }
    }
}

/// In place of "After a restart the receiver starts with these values", when the
/// point is kept and the type of a base is not.
const ROVER_AFTER_RESTART: &str = "After a restart the receiver is a rover: its type is kept until \
power off only. To keep the type too, use \"Keep for good...\" in the details of Receiver type.";

fn reset_dialog(kind: ResetKind) -> Dialog {
    let (title, line, ok) = match kind {
        ResetKind::Hot => (
            "Start again and keep all data?",
            "The position is gone for some seconds.",
            "Start again",
        ),
        ResetKind::Warm => (
            "Start again and forget the orbits?",
            "The next position takes longer.",
            "Start again",
        ),
        ResetKind::Cold => (
            "Start again and forget all?",
            "The next position takes longer.",
            "Start again",
        ),
        ResetKind::Restart => (
            "Restart the receiver?",
            "Changes that are not kept are lost. If the receiver sends nothing after it, take its USB cable out and put it back.",
            "Restart",
        ),
    };
    Dialog {
        title: title.to_owned(),
        lines: vec![line.to_owned()],
        ok: ok.to_owned(),
        ..Dialog::default()
    }
}
