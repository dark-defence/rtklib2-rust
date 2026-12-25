//! "Back to factory settings": which keys are deleted from which memory, and the words
//! of its dialog. Only keys that a memory holds are deleted.

use std::collections::HashMap;

use rtklib2_formats::ubx::cfg::{KeyId, Layer, RawValue, keys};

use super::screen::{Dialog, bbr_wins_line};
use super::{Column, ConfigModel, Confirm, NOT_SET_TEXT, POLL_REJECTED_TEXT, fields_of, info_of};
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

/// Said when the settings kept for good cannot be read and stay.
const FLASH_HIDDEN_LINE: &str = "The receiver does not show the settings kept for good. A value \
    there would act after a restart.";

/// What the dialog would delete, fixed when it opens. The lists hold the keys of the
/// base point too; [`FactoryLists::keys`] leaves them out.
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

impl FactoryLists {
    /// The keys that go out for a memory, with the base point or without it.
    pub(crate) fn keys(&self, layer: Layer, point: bool) -> Vec<KeyId> {
        let keys = if layer == Layer::Bbr {
            &self.bbr
        } else {
            &self.flash
        };
        let mut keys = keys.clone();
        keys.retain(|id| point || !BASE_POINT_KEYS.contains(id));
        keys
    }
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
        fields_of(keys.iter().copied()).to_string()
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
            bbr: factory_keys(bbr, &known, true),
            flash: factory_keys(flash, &known, true),
            bbr_read: bbr.is_some(),
            flash_read: flash.is_some(),
        };
        self.open_dialog(Confirm::Defaults {
            bbr: lists.bbr_read && !lists.keys(Layer::Bbr, false).is_empty(),
            flash: lists.flash_read && !lists.keys(Layer::Flash, false).is_empty(),
            point: false,
            lists,
        });
    }

    /// The check boxes of the dialog. A memory without keys cannot be ticked.
    pub(crate) fn set_defaults_layers(&mut self, bbr: bool, flash: bool) {
        if let Some(Confirm::Defaults {
            bbr: now_bbr,
            flash: now_flash,
            point,
            lists,
        }) = &mut self.confirm
        {
            *now_bbr = bbr && !lists.keys(Layer::Bbr, *point).is_empty();
            *now_flash = flash && !lists.keys(Layer::Flash, *point).is_empty();
        }
    }

    /// The box "Delete the stored base point too". A memory that has nothing left
    /// to delete loses its tick.
    pub(crate) fn set_factory_point(&mut self, on: bool) {
        if let Some(Confirm::Defaults {
            bbr, flash, point, ..
        }) = &mut self.confirm
        {
            *point = on;
            let (bbr, flash) = (*bbr, *flash);
            self.set_defaults_layers(bbr, flash);
        }
    }

    /// The state of the box of the base point and whether a memory holds one, or
    /// could not be read; `None` for another dialog.
    pub(crate) fn factory_point(&self) -> Option<(bool, bool)> {
        let Some(Confirm::Defaults { point, lists, .. }) = &self.confirm else {
            return None;
        };
        let holds = |layer| lists.keys(layer, true) != lists.keys(layer, false);
        Some((*point, holds(Layer::Bbr) || holds(Layer::Flash)))
    }

    /// The boxes of the open dialog, Flash first; `None` for another dialog.
    pub(crate) fn factory_boxes(&self) -> Option<[FactoryBox; 2]> {
        let Some(Confirm::Defaults {
            bbr,
            flash,
            point,
            lists,
        }) = &self.confirm
        else {
            return None;
        };
        let one = |layer, read, checked| {
            let keys = lists.keys(layer, *point);
            FactoryBox {
                layer,
                label: label(layer, &keys, read),
                checked,
                enabled: !keys.is_empty(),
            }
        };
        Some([
            one(Layer::Flash, lists.flash_read, *flash),
            one(Layer::Bbr, lists.bbr_read, *bbr),
        ])
    }

    /// The words of the dialog for the ticked memories.
    pub(super) fn factory_dialog(
        &self,
        bbr: bool,
        flash: bool,
        point: bool,
        lists: &FactoryLists,
    ) -> Dialog {
        let of_bbr = lists.keys(Layer::Bbr, point);
        let of_flash = lists.keys(Layer::Flash, point);
        let ids: Vec<KeyId> = keys::ALL
            .iter()
            .map(|info| info.id)
            .filter(|id| bbr && of_bbr.contains(id) || flash && of_flash.contains(id))
            .collect();
        let mut dialog = Dialog {
            title: "Back to factory settings?".to_owned(),
            ok: "Delete".to_owned(),
            ..Dialog::default()
        };
        if ids.is_empty() {
            let line = if of_bbr.is_empty() && of_flash.is_empty() {
                "The receiver holds no kept settings."
            } else {
                "Choose what to delete. Nothing is deleted until you press Delete."
            };
            dialog.lines.push(line.to_owned());
            return dialog;
        }
        dialog.intro = Some("Values after the next restart:".to_owned());
        dialog.rows = ids
            .iter()
            .filter(|id| !BASE_POINT_KEYS.contains(id))
            .filter_map(|id| info_of(*id))
            .map(|info| {
                let name = config_text::name_of(info.id);
                match self.stays(info.id, bbr, flash) {
                    Some(stays) => [name, stays, String::new()],
                    None => [
                        name,
                        self.cell_text(Layer::Default, &info),
                        format!("now {}", self.cell_text(Layer::Ram, &info)),
                    ],
                }
            })
            .collect();
        // The numbers of the point are not named.
        let of_point: Vec<KeyId> = ids
            .iter()
            .copied()
            .filter(|id| BASE_POINT_KEYS.contains(id))
            .collect();
        if !of_point.is_empty() {
            let held = of_point.iter().find_map(|id| self.holder(*id, bbr, flash));
            let end = held.map_or_else(
                || "deleted".to_owned(),
                |(_, holds)| format!("stays: {holds}"),
            );
            dialog
                .rows
                .push(["Stored base point".to_owned(), end, String::new()]);
        }
        let mut line = "Deleted settings cannot be brought back.".to_owned();
        if !point {
            line = format!("The stored base point stays in the receiver. {line}");
        }
        dialog.lines.push(line);
        // A memory that cannot be read gets no row that could say what it holds.
        if flash && !bbr && !lists.bbr_read {
            dialog.lines.push(bbr_wins_line());
        }
        if bbr && !flash && !lists.flash_read {
            dialog.lines.push(FLASH_HIDDEN_LINE.to_owned());
        }
        let count = fields_of(ids.into_iter());
        dialog.ok = format!("Delete {}", config_text::settings_text(count));
        dialog
    }

    /// What a key keeps at the next restart when a memory that is not ticked holds
    /// it too.
    fn stays(&self, id: KeyId, bbr: bool, flash: bool) -> Option<String> {
        let (layer, holds) = self.holder(id, bbr, flash)?;
        let value = self.cell_text(layer, &info_of(id)?);
        Some(format!("stays {value}: {holds}"))
    }

    /// The memory that is not ticked and holds the key: the backup battery wins over
    /// Flash, Flash over the factory value.
    fn holder(&self, id: KeyId, bbr: bool, flash: bool) -> Option<(Layer, &'static str)> {
        [
            (bbr, Layer::Bbr, "the backup battery holds it"),
            (flash, Layer::Flash, "the memory kept for good holds it"),
        ]
        .into_iter()
        .find(|(ticked, layer, _)| {
            !ticked
                && matches!(
                    self.column(*layer),
                    Column::Values { values, .. } if values.contains_key(&id)
                )
        })
        .map(|(_, layer, holds)| (layer, holds))
    }
}
