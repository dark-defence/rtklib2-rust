//! "Back to factory settings": which keys are deleted from which memory, and the words
//! of its dialog. Only keys that a memory holds are deleted.

use std::collections::HashMap;

use rtklib2_formats::ubx::cfg::{KeyId, Layer, RawValue, keys};

use super::screen::Dialog;
use super::{Column, ConfigModel, Confirm, NOT_SET_TEXT, POLL_REJECTED_TEXT, info_of};
use crate::config_text;

/// The keys of the base point: its form, its numbers and its accuracy (6.9.28).
const BASE_POINT_KEYS: [KeyId; 14] = [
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
];

/// The keys that "Back to factory settings" deletes from one memory: the `known` keys
/// that it holds, or all of them when it could not be read. The keys of the base point
/// stay unless `base_point` is set. The order is that of the key list.
pub(crate) fn factory_keys(
    stored: Option<&HashMap<KeyId, RawValue>>,
    known: &[KeyId],
    base_point: bool,
) -> Vec<KeyId> {
    keys::ALL
        .iter()
        .map(|info| info.id)
        .filter(|id| known.contains(id))
        .filter(|id| stored.is_none_or(|values| values.contains_key(id)))
        .filter(|id| base_point || !BASE_POINT_KEYS.contains(id))
        .collect()
}

/// What the dialog would delete, fixed when it opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FactoryLists {
    /// The keys for the backup battery.
    pub(crate) bbr: Vec<KeyId>,
    /// The keys for Flash.
    pub(crate) flash: Vec<KeyId>,
    /// The memory was read.
    pub(crate) bbr_read: bool,
    pub(crate) flash_read: bool,
}

/// One box of the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FactoryBox {
    pub(crate) layer: Layer,
    pub(crate) label: String,
    pub(crate) checked: bool,
    pub(crate) enabled: bool,
}

fn label(layer: Layer, keys: &[KeyId], read: bool) -> String {
    let state = if !read {
        POLL_REJECTED_TEXT.to_owned()
    } else if keys.is_empty() {
        NOT_SET_TEXT.to_owned()
    } else {
        keys.len().to_string()
    };
    format!("Delete {}: {state}", config_text::kept_text(layer))
}

impl ConfigModel {
    /// The button Back to factory settings: opens its dialog. A memory that holds
    /// keys is ticked; one that could not be read is not.
    pub(crate) fn ask_defaults(&mut self) {
        if self.busy() {
            return;
        }
        let known = self.known_keys();
        let stored = |layer| match self.column(layer) {
            Column::Values { values, .. } => Some(values),
            _ => None,
        };
        let (bbr, flash) = (stored(Layer::Bbr), stored(Layer::Flash));
        let lists = FactoryLists {
            bbr: factory_keys(bbr, &known, false),
            flash: factory_keys(flash, &known, false),
            bbr_read: bbr.is_some(),
            flash_read: flash.is_some(),
        };
        self.open_dialog(Confirm::Defaults {
            bbr: lists.bbr_read && !lists.bbr.is_empty(),
            flash: lists.flash_read && !lists.flash.is_empty(),
            lists,
        });
    }

    /// The check boxes of the dialog. A memory without keys cannot be ticked.
    pub(crate) fn set_defaults_layers(&mut self, bbr: bool, flash: bool) {
        if let Some(Confirm::Defaults {
            bbr: now_bbr,
            flash: now_flash,
            lists,
        }) = &mut self.confirm
        {
            *now_bbr = bbr && !lists.bbr.is_empty();
            *now_flash = flash && !lists.flash.is_empty();
        }
    }

    /// The boxes of the open dialog, Flash first; `None` for another dialog.
    pub(crate) fn factory_boxes(&self) -> Option<[FactoryBox; 2]> {
        let Some(Confirm::Defaults { bbr, flash, lists }) = &self.confirm else {
            return None;
        };
        let one = |layer, keys: &Vec<KeyId>, read, checked| FactoryBox {
            layer,
            label: label(layer, keys, read),
            checked,
            enabled: !keys.is_empty(),
        };
        Some([
            one(Layer::Flash, &lists.flash, lists.flash_read, *flash),
            one(Layer::Bbr, &lists.bbr, lists.bbr_read, *bbr),
        ])
    }

    /// The words of the dialog for the ticked memories.
    pub(super) fn factory_dialog(&self, bbr: bool, flash: bool, lists: &FactoryLists) -> Dialog {
        let ids: Vec<KeyId> = keys::ALL
            .iter()
            .map(|info| info.id)
            .filter(|id| bbr && lists.bbr.contains(id) || flash && lists.flash.contains(id))
            .collect();
        let mut dialog = Dialog {
            title: "Back to factory settings?".to_owned(),
            ok: "Delete".to_owned(),
            ..Dialog::default()
        };
        if ids.is_empty() {
            let line = if lists.bbr.is_empty() && lists.flash.is_empty() {
                "The receiver holds no kept settings."
            } else {
                "Choose what to delete. Nothing is deleted until you press Delete."
            };
            dialog.lines.push(line.to_owned());
            return dialog;
        }
        dialog.intro =
            Some("These settings get their factory value at the next restart:".to_owned());
        dialog.rows = ids
            .iter()
            .filter_map(|id| info_of(*id))
            .map(|info| {
                [
                    config_text::name_of(info.id),
                    self.cell_text(Layer::Default, &info),
                    format!("now {}", self.cell_text(Layer::Ram, &info)),
                ]
            })
            .collect();
        dialog
            .lines
            .push("The base point stays in the receiver. This cannot be undone.".to_owned());
        dialog.ok = format!("Delete {}", config_text::settings_text(ids.len()));
        dialog
    }
}
