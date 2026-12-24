//! What the view asks the model for: the state beside a setting, the line of the bar,
//! the values after power off, the choice "Keep" and the words of the open dialog.

use rtklib2_formats::ubx::cfg::{KeyId, KeyInfo, Layer, RawValue, keys};

use super::{Column, ConfigModel, Confirm, ItemState, Keep, info_of, screen_keys};
use crate::config_text::{self, Group};
use crate::session::ResetKind;

/// Said when "With backup battery" cannot be chosen.
pub(crate) const BBR_UNREADABLE_TEXT: &str =
    "The receiver does not show the values of its backup battery.";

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
}

/// The words of a dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Dialog {
    pub(crate) title: String,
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

    /// What stands beside the setting.
    pub(crate) fn row_state(&self, info: &KeyInfo) -> RowState {
        let id = info.id;
        if let Some(reason) = self.refused(id)
            && self.is_editable(id)
        {
            return RowState::Wrong(reason.to_owned());
        }
        if let Some(status) = self.item_status(id)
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
        if self.is_changed(id)
            && let Some(was) = self.ram_value(id)
        {
            return RowState::Changed(config_text::plain(info, was));
        }
        match (self.after_power_off(id), self.ram_value(id)) {
            (Some(later), Some(now)) if later != now => {
                RowState::AfterPowerOff(config_text::plain(info, later))
            }
            _ => RowState::Nothing,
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

    /// The number of settings that lose their value at power off. The messages to
    /// this computer do not count: the program sets them at each Connect.
    pub(crate) fn lost_count(&self) -> usize {
        screen_keys()
            .into_iter()
            .filter(|id| {
                config_text::entry_of(*id).is_some_and(|entry| entry.group != Group::Messages)
            })
            .filter(|id| {
                matches!(
                    (self.after_power_off(*id), self.ram_value(*id)),
                    (Some(later), Some(now)) if later != now
                )
            })
            .count()
    }

    /// The number of fields that hold a wrong text.
    pub(crate) fn wrong_count(&self) -> usize {
        screen_keys()
            .into_iter()
            .filter(|id| self.refused(*id).is_some() && self.is_editable(*id))
            .count()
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
        let changes = self.changes().len() + wrong;
        let text = if self.busy() {
            "Waiting for the receiver.".to_owned()
        } else if wrong > 0 {
            format!("{}, {wrong} wrong", many(changes, "change"))
        } else if changes > 0 {
            format!("{} not written", many(changes, "change"))
        } else if let Some(count) = self.written_count() {
            format!("{} written and read back", many(count, "change"))
        } else {
            match self.lost_count() {
                0 => "Nothing changed".to_owned(),
                1 => "1 setting is lost at power off".to_owned(),
                count => format!("{count} settings are lost at power off"),
            }
        };
        Bar {
            text,
            wrong: wrong > 0,
            edits: changes > 0,
        }
    }

    // ---- edits ------------------------------------------------------------------

    /// Takes back every edit.
    pub(crate) fn undo_all(&mut self) {
        for id in screen_keys() {
            if self.is_changed(id) || self.drafts.contains_key(&id) {
                self.undo(id);
            }
        }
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

    // ---- dialogs ----------------------------------------------------------------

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
            } => self.write_dialog(*also_bbr, *also_flash, items),
            Confirm::Defaults { bbr, flash } => defaults_dialog(*bbr || *flash),
            Confirm::Reset(kind) => reset_dialog(*kind),
        })
    }

    fn write_dialog(&self, bbr: bool, flash: bool, items: &[(KeyId, RawValue)]) -> Dialog {
        let mode = keys::TMODE_MODE.id;
        let to_rover = items
            .iter()
            .zip(&self.confirm_was)
            .any(|((id, raw), was)| *id == mode && raw.bits() == 0 && was.bits() != 0);
        let rows = items
            .iter()
            .zip(&self.confirm_was)
            .map(|((id, raw), was)| {
                let text = |raw: RawValue| {
                    info_of(*id).map_or_else(
                        || raw.bits().to_string(),
                        |info| config_text::plain(&info, raw),
                    )
                };
                [
                    config_text::name_of(*id),
                    text(*raw),
                    format!("was {}", text(*was)),
                ]
            })
            .collect();
        let kept = if flash {
            "Kept: for good. After a restart the receiver starts with these values."
        } else if bbr {
            "Kept: with backup battery. After a restart the receiver starts with these values while the battery lasts."
        } else {
            "Kept: until power off. After power off the receiver works as before."
        };
        let mut lines = vec![kept.to_owned()];
        if self.confirm_without_bbr {
            lines.push(format!(
                "{BBR_UNREADABLE_TEXT} An older value there would win after a restart."
            ));
        }
        let (title, points, ok) = if to_rover {
            (
                "Change from base to rover?",
                vec![
                    "The receiver stops sending its base point. Rovers that use this base lose their RTK result.",
                ],
                "Change to rover",
            )
        } else {
            ("Write to the receiver?", Vec::new(), "Write")
        };
        Dialog {
            title: title.to_owned(),
            rows,
            points,
            lines,
            ok: ok.to_owned(),
        }
    }
}

/// The dialog of "Back to factory settings"; `chosen` when a layer is ticked.
fn defaults_dialog(chosen: bool) -> Dialog {
    let lines = if chosen {
        let names: Vec<String> = screen_keys()
            .into_iter()
            .map(config_text::name_of)
            .collect();
        vec![
            "These settings get their factory value at the next restart:".to_owned(),
            format!("{}.", names.join(", ")),
            "The base point stays in the receiver. This cannot be undone.".to_owned(),
        ]
    } else {
        vec!["Choose what to delete. Nothing is deleted until you press Delete.".to_owned()]
    };
    Dialog {
        title: "Back to factory settings?".to_owned(),
        lines,
        ok: "Delete".to_owned(),
        ..Dialog::default()
    }
}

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
