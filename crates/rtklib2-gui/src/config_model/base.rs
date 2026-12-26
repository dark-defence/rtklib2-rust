//! The card of the receiver type: rover or base, the survey, the known point and the
//! messages with corrections. It only edits; the bar writes.

use std::collections::HashMap;

use rtklib2_formats::ubx::cfg::{KeyId, Layer, RawValue, keys};

use super::{Column, ConfigModel, info_of};
use crate::config_base::{self, CORRECTIONS, Form, KNOWN, Point, ROVER, SURVEY};

/// `CFG-NAVSPG-DYNMODEL`: general use and not moving (UBX-18010802 R12, table 14).
const GENERAL_USE: u64 = 0;
const NOT_MOVING: u64 = 2;

/// The keys of the point or the survey of a type of receiver, with both parts of
/// each value. A rover has none.
fn keys_of_base(mode: u64, form: Form) -> Vec<KeyId> {
    config_base::fields(mode, form)
        .into_iter()
        .flat_map(|id| {
            let fine = config_base::fine_of(id).map(|fine| fine.id);
            [Some(id), fine].into_iter().flatten()
        })
        .collect()
}

/// What a write takes with a base besides its changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct WithBase {
    /// The keys of the point or the survey.
    pub(crate) keys: Vec<KeyId>,
    /// The backup battery gets them.
    pub(crate) bbr: bool,
    /// The memory kept for good gets them.
    pub(crate) flash: bool,
}

/// What the card keeps beside the edits of the model.
#[derive(Debug, Default)]
pub(super) struct Card {
    /// The chosen form of the point.
    shown: Option<Form>,
    /// The point as it was typed, in the form in which it was typed.
    typed: Option<Point>,
    /// The coordinates that were typed, by their place in the point. It counts for a
    /// receiver that holds no point: the other fields are empty.
    entered: [bool; 3],
    /// The keys that the switch of the receiver type edited, each with the edit
    /// that was there before.
    pub(super) made: HashMap<KeyId, Option<RawValue>>,
    /// The long words of the corrections switch are shown.
    pub(super) corrections_info: bool,
}

/// True when the mode or a key of the time mode is one of the settings of the card.
pub(super) fn of_card(id: KeyId) -> bool {
    id == keys::TMODE_MODE.id || config_base::of_time_mode(id)
}

impl ConfigModel {
    // ---- what the card shows -----------------------------------------------------

    /// The receiver type of now, with the edit. `None` before a read and for a
    /// receiver without a time mode.
    pub(crate) fn mode(&self) -> Option<u64> {
        self.current_value(keys::TMODE_MODE.id)
            .map(|raw| raw.bits())
    }

    /// The receiver type that was read.
    pub(crate) fn ram_mode(&self) -> Option<u64> {
        self.ram_value(keys::TMODE_MODE.id).map(|raw| raw.bits())
    }

    /// The point that was read, in the form that the receiver uses.
    fn stored_point(&self) -> Option<Point> {
        let form = Form::of(self.ram_value(keys::TMODE_POS_TYPE.id)?.bits());
        let mut value = [0; 3];
        for (value, id) in value.iter_mut().zip(form.keys()) {
            *value = config_base::steps(id, |key| self.ram_value(key))?;
        }
        Some(Point { form, value })
    }

    /// True when the receiver holds a point that is not all zeros.
    pub(crate) fn point_stored(&self) -> bool {
        self.stored_point()
            .is_some_and(|point| point.value != [0; 3])
    }

    /// True when the receiver holds no point: every coordinate of it is zero. The
    /// fields of a point then start empty.
    fn no_point(&self) -> bool {
        self.stored_point()
            .is_some_and(|point| point.value == [0; 3])
    }

    /// True for a field of the point that nobody has given a number.
    fn is_empty_field(&self, id: KeyId) -> bool {
        if !self.no_point() {
            return false;
        }
        if id == keys::TMODE_FIXED_POS_ACC.id {
            let zero = self.ram_value(id).is_some_and(|raw| raw.bits() == 0);
            return zero && !self.edited.contains_key(&id);
        }
        let axis = self.form().keys().iter().position(|key| *key == id);
        axis.is_some_and(|axis| !self.card.entered[axis])
    }

    /// The form of the point that the card shows.
    pub(crate) fn form(&self) -> Form {
        let stored = self.stored_point().map(|point| point.form);
        let typed = self.card.typed.map(|point| point.form);
        self.card.shown.or(typed).or(stored).unwrap_or(Form::Llh)
    }

    /// The point that the card shows.
    fn point(&self) -> Option<Point> {
        let point = self.card.typed.or_else(|| self.stored_point())?;
        Some(config_base::convert(point, self.form()))
    }

    /// The fields of the card, in its order.
    pub(crate) fn card_fields(&self) -> Vec<KeyId> {
        self.mode()
            .map_or_else(Vec::new, |mode| config_base::fields(mode, self.form()))
    }

    /// True for a key of the time mode that the card does not show now: it is not
    /// written, and its edit does not count.
    pub(super) fn hidden(&self, id: KeyId) -> bool {
        config_base::of_time_mode(id) && !self.card_fields().contains(&config_base::main_of(id))
    }

    // ---- the switches ------------------------------------------------------------

    /// What the button "Base" chooses: the type that was read when it is a base,
    /// else a known point when one is stored, else a survey.
    pub(crate) fn base_mode(&self) -> u64 {
        match self.ram_mode() {
            Some(mode) if mode != ROVER => mode,
            _ if self.point_stored() => KNOWN,
            _ => SURVEY,
        }
    }

    /// Chooses the receiver type. At a change between rover and base the switch makes
    /// its further edits, once, and takes back those of the change before. A choice
    /// between the two bases changes the type only. An edit that the user made by hand
    /// stays.
    pub(crate) fn set_mode(&mut self, mode: u64) {
        let (Some(ram), Some(was)) = (self.ram_mode(), self.mode()) else {
            return;
        };
        let changes_side = (was == ROVER) != (mode == ROVER);
        if changes_side {
            if (ram == ROVER) == (was == ROVER) {
                // The receiver is on the side that is left: the switch to it was
                // written.
                self.card.made.clear();
            } else {
                self.take_back_switch();
            }
        }
        let id = keys::TMODE_MODE.id;
        self.card.made.remove(&id);
        self.edited.remove(&id);
        self.item_job.remove(&id);
        self.last_write = None;
        if mode != ram {
            self.switch_to(id, mode);
        }
        if changes_side && (ram == ROVER) != (mode == ROVER) {
            self.make_side_edits(mode);
        }
        if mode == SURVEY && ram != SURVEY {
            self.fill_survey();
        }
    }

    /// What changes with the type: the movement, and for a base the corrections when
    /// all of them are off.
    fn make_side_edits(&mut self, mode: u64) {
        let movement = keys::NAVSPG_DYNMODEL.id;
        let moving = self.current_value(movement).map(|raw| raw.bits());
        if mode == ROVER {
            if moving == Some(NOT_MOVING) {
                self.switch_to(movement, GENERAL_USE);
            }
            return;
        }
        if moving != Some(NOT_MOVING) {
            self.switch_to(movement, NOT_MOVING);
        }
        if self.corrections_are(false) {
            for key in CORRECTIONS {
                self.switch_to(key.id, 1);
            }
        }
    }

    /// The start values of a survey, for the numbers that are zero and that the user
    /// has not set.
    fn fill_survey(&mut self) {
        for (key, start) in [
            (keys::TMODE_SVIN_MIN_DUR, config_base::SURVEY_TIME),
            (keys::TMODE_SVIN_ACC_LIMIT, config_base::SURVEY_ACCURACY),
        ] {
            let typed = self.edited.contains_key(&key.id) || self.drafts.contains_key(&key.id);
            let zero = self
                .current_value(key.id)
                .is_some_and(|raw| raw.bits() == 0);
            if zero && !typed {
                self.switch_to(key.id, start as u64);
            }
        }
    }

    /// Removes the edits that the switch made and brings back what was there.
    fn take_back_switch(&mut self) {
        for (id, before) in std::mem::take(&mut self.card.made) {
            self.drafts.remove(&id);
            self.item_job.remove(&id);
            match before {
                Some(before) => self.edited.insert(id, before),
                None => self.edited.remove(&id),
            };
        }
    }

    /// An edit of the switch, of a setting that the receiver has.
    fn switch_to(&mut self, id: KeyId, bits: u64) {
        let Some(raw) = info_of(id).and_then(|key| RawValue::new(key.kind.size(), bits).ok())
        else {
            return;
        };
        if self.ram_value(id).is_none() {
            return;
        }
        let before = self.edited.get(&id).copied();
        self.drafts.remove(&id);
        self.accept(id, raw);
        self.card.made.insert(id, before);
    }

    /// The correction messages that the receiver has.
    fn corrections(&self) -> impl Iterator<Item = KeyId> + '_ {
        CORRECTIONS
            .iter()
            .map(|key| key.id)
            .filter(|id| self.ram_value(*id).is_some())
    }

    /// The number of correction messages that the receiver has.
    pub(crate) fn corrections_count(&self) -> usize {
        self.corrections().count()
    }

    /// True when every correction message is on, or with `on` false every one off.
    pub(crate) fn corrections_are(&self, on: bool) -> bool {
        self.corrections_count() > 0
            && self.corrections().all(|id| {
                self.current_value(id)
                    .is_some_and(|raw| (raw.bits() != 0) == on)
            })
    }

    /// True when a correction message is changed.
    pub(crate) fn corrections_changed(&self) -> bool {
        self.corrections().any(|id| self.is_changed(id))
    }

    /// True when every correction message that was read is on.
    pub(crate) fn corrections_were_on(&self) -> bool {
        self.corrections()
            .all(|id| self.ram_value(id).is_some_and(|raw| raw.bits() != 0))
    }

    /// The switch "Send corrections on USB": all messages with every position, or
    /// none.
    pub(crate) fn set_corrections(&mut self, on: bool) {
        for id in self.corrections().collect::<Vec<_>>() {
            if let Some(raw) =
                info_of(id).and_then(|key| RawValue::new(key.kind.size(), on.into()).ok())
            {
                self.accept(id, raw);
            }
        }
    }

    pub(crate) fn undo_corrections(&mut self) {
        for key in CORRECTIONS {
            self.undo(key.id);
        }
    }

    pub(crate) fn corrections_info(&self) -> bool {
        self.card.corrections_info
    }

    pub(crate) fn toggle_corrections_info(&mut self) {
        self.card.corrections_info = !self.card.corrections_info;
    }

    // ---- the fields --------------------------------------------------------------

    /// The text of a field: the typed text, or the number.
    pub(crate) fn field_text(&self, id: KeyId) -> String {
        if let Some(draft) = self.drafts.get(&id) {
            return draft.text.clone();
        }
        if self.is_empty_field(id) {
            return String::new();
        }
        let steps = match self.form().keys().iter().position(|key| *key == id) {
            Some(axis) => self.point().map(|point| point.value[axis]),
            None => config_base::steps(id, |key| self.current_value(key)),
        };
        steps.map_or_else(String::new, |steps| config_base::field_text(id, steps))
    }

    /// Takes the typed text of a field. A wrong text stays with its reason.
    pub(crate) fn set_field(&mut self, id: KeyId, text: &str) {
        let checked = config_base::parse(id, text);
        self.drafts.insert(
            id,
            super::Draft {
                text: text.to_owned(),
                error: checked.clone().err(),
            },
        );
        self.item_job.remove(&id);
        self.last_write = None;
        let Ok(steps) = checked else {
            return;
        };
        match self.form().keys().iter().position(|key| *key == id) {
            Some(axis) => {
                if let Some(mut point) = self.point() {
                    point.value[axis] = steps;
                    self.card.entered[axis] = true;
                    self.card.typed = Some(point);
                    self.put_point();
                }
            }
            None => {
                for (key, raw) in config_base::split(id, steps) {
                    self.card.made.remove(&key);
                    self.edited.insert(key, raw);
                }
            }
        }
    }

    /// Chooses the form of the point. The numbers are converted; nothing is lost on
    /// the way back.
    pub(crate) fn set_form(&mut self, form: Form) {
        for id in Form::Llh.keys().into_iter().chain(Form::Ecef.keys()) {
            self.drafts.remove(&id);
        }
        // A point with an empty field cannot be converted: it is typed again.
        if self.no_point() && self.card.entered != [true; 3] {
            (self.card.typed, self.card.entered) = (None, [false; 3]);
        }
        let stored = self.stored_point().map(|point| point.form);
        let back = self.card.typed.is_none() && stored == Some(form);
        self.card.shown = (!back).then_some(form);
        self.put_point();
    }

    /// Makes the edits of the point and its form from the point of the card. Both
    /// parts of a value come from one rounded number.
    fn put_point(&mut self) {
        let form = self.form();
        let kind = keys::TMODE_POS_TYPE.id;
        let all = Form::Llh.keys().into_iter().chain(Form::Ecef.keys());
        for id in all.chain([kind]) {
            let fine = config_base::fine_of(id).map(|fine| fine.id);
            for id in [Some(id), fine].into_iter().flatten() {
                self.edited.remove(&id);
                self.item_job.remove(&id);
            }
        }
        self.last_write = None;
        let stored = self.stored_point().map(|point| point.form);
        if self.card.typed.is_none() && stored == Some(form) {
            return;
        }
        if let Some(raw) = config_base::raw(&keys::TMODE_POS_TYPE, form.bits() as i64) {
            self.edited.insert(kind, raw);
        }
        if let Some(point) = self.point() {
            for (id, steps) in form.keys().into_iter().zip(point.value) {
                self.edited.extend(config_base::split(id, steps));
            }
        }
    }

    /// Takes back the edit of one field of the card.
    pub(super) fn undo_field(&mut self, id: KeyId) {
        self.drafts.remove(&id);
        self.item_job.remove(&id);
        self.last_write = None;
        if id == keys::TMODE_POS_TYPE.id {
            (self.card.shown, self.card.typed) = (None, None);
            self.card.entered = [false; 3];
            self.put_point();
        } else if let Some(axis) = self.form().keys().iter().position(|key| *key == id) {
            self.card.entered[axis] = false;
            let stored = self
                .stored_point()
                .map(|point| config_base::convert(point, self.form()));
            match (self.point(), stored) {
                (Some(mut point), Some(stored)) if self.card.typed.is_some() => {
                    point.value[axis] = stored.value[axis];
                    self.card.typed = (point != stored).then_some(point);
                }
                _ => (self.card.shown, self.card.typed) = (None, None),
            }
            self.put_point();
        } else {
            self.edited.remove(&id);
            self.card.made.remove(&id);
        }
    }

    /// Takes back every edit of the card state.
    pub(super) fn forget_card(&mut self) {
        self.card.shown = None;
        self.card.typed = None;
        self.card.entered = [false; 3];
        self.card.made.clear();
    }

    // ---- errors ------------------------------------------------------------------

    /// True when the write holds the receiver type or a part of the point.
    fn writes_point(&self) -> bool {
        self.mode() == Some(KNOWN)
            && std::iter::once(keys::TMODE_MODE.id)
                .chain(self.card_fields())
                .any(|id| self.is_changed(id))
    }

    /// Why the field of the card is wrong.
    pub(crate) fn field_error(&self, id: KeyId) -> Option<String> {
        if !self.card_fields().contains(&id) {
            return None;
        }
        if let Some(reason) = self.refused(id) {
            return Some(reason.to_owned());
        }
        if self.is_empty_field(id) && self.writes_point() {
            return Some(config_base::EMPTY_TEXT.to_owned());
        }
        let zero = self.current_value(id).is_some_and(|raw| raw.bits() == 0);
        let needed = if id == keys::TMODE_FIXED_POS_ACC.id {
            self.writes_point()
        } else {
            (id == keys::TMODE_SVIN_MIN_DUR.id || id == keys::TMODE_SVIN_ACC_LIMIT.id)
                && self.is_changed(keys::TMODE_MODE.id)
        };
        (zero && needed).then(|| config_base::ZERO_TEXT.to_owned())
    }

    /// Why the point as a whole cannot be written.
    pub(crate) fn point_error(&self) -> Option<&'static str> {
        // An empty field says it at its own place.
        let empty = self.form().keys().iter().any(|id| self.is_empty_field(*id));
        if !self.writes_point() || empty {
            return None;
        }
        config_base::point_error(self.point()?)
    }

    /// The keys of the card that "Keep for good" takes with a base: those of the
    /// type that was read, with both parts of each value.
    pub(super) fn keys_of_read_base(&self) -> Vec<KeyId> {
        let Some(mode) = self.ram_mode() else {
            return Vec::new();
        };
        let form = self.ram_value(keys::TMODE_POS_TYPE.id);
        let form = form.map_or(Form::Llh, |raw| Form::of(raw.bits()));
        keys_of_base(mode, form)
    }

    /// The point or the survey that a write beyond power off takes with a base
    /// besides its changes `items`, and the chosen memories that get it. A change of
    /// the point or the survey itself takes it whole into each chosen memory, also
    /// into one that stays a rover. Without such a change the memories that are a
    /// base after the write get it. A key goes only when one of them is not known to
    /// hold it with the value of after the write. A rover has none.
    pub(super) fn kept_with(
        &self,
        also_bbr: bool,
        also_flash: bool,
        items: &[(KeyId, RawValue)],
    ) -> WithBase {
        let Some(mode) = self.mode() else {
            return WithBase::default();
        };
        // A change of the card goes into every chosen memory, and the rest of the
        // point or the survey goes with it. Else the memory keeps its own type;
        // one that is not known counts as a base.
        let written = items.iter().any(|item| of_card(item.0));
        let base = |layer| {
            if written {
                mode != ROVER
            } else {
                self.memory_mode(layer) != Some(ROVER)
            }
        };
        let bbr = also_bbr && base(Layer::Bbr);
        let flash = also_flash && base(Layer::Flash);
        let held = |layer, id| match self.column(layer) {
            Column::Values {
                values,
                uncertain: false,
            } => values.get(&id).copied(),
            _ => None,
        };
        let chosen = [(bbr, Layer::Bbr), (flash, Layer::Flash)];
        let keys = keys_of_base(mode, self.form())
            .into_iter()
            .filter(|id| !items.iter().any(|item| item.0 == *id))
            .filter(|id| {
                let now = self.current_value(*id);
                now.is_some()
                    && chosen
                        .iter()
                        .any(|&(on, layer)| on && held(layer, *id) != now)
            })
            .collect();
        WithBase { keys, bbr, flash }
    }

    /// The type of receiver that a restart takes from a memory: its own value, else
    /// the one of the memory below it. `None` when that cannot be read.
    fn memory_mode(&self, layer: Layer) -> Option<u64> {
        let layers = [Layer::Bbr, Layer::Flash, Layer::Default];
        for layer in layers.into_iter().skip_while(|one| *one != layer) {
            let Column::Values {
                values,
                uncertain: false,
            } = self.column(layer)
            else {
                return None;
            };
            if let Some(mode) = values.get(&keys::TMODE_MODE.id) {
                return Some(mode.bits());
            }
        }
        None
    }
}

#[cfg(test)]
pub(crate) mod tests;
