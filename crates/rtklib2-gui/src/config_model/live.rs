//! The point of a base beside the position that the receiver reports now. It only
//! edits fields of the card; nothing is written.

use super::ConfigModel;
use crate::config_base::{self, CORRECTIONS, Form, KNOWN, Point, SURVEY};
use rtklib2_formats::ubx::cfg::keys;

/// A point typed farther than this from the live position gets a warning, m
/// (UBX-18010802 R12, 3.1.5.5.2 names this as the low end of the range).
const FAR_M: f64 = 50.0;

/// Said of an accuracy limit of zero: no estimate is that good.
pub(crate) const NO_END_TEXT: &str = "The accuracy to reach is 0, so the survey never ends.";

/// Said of a shortest time of zero: only the accuracy limit is left.
pub(crate) const NO_TIME_TEXT: &str =
    "The shortest time is 0, so the survey ends as soon as the accuracy is reached.";

/// The place of the antenna as the receiver reports it now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    pub(crate) lat_deg: f64,
    pub(crate) lon_deg: f64,
    /// Above the ellipsoid, m.
    pub(crate) height_m: f64,
    /// Estimated 3D accuracy, m.
    pub(crate) accuracy_m: f64,
}

impl Place {
    /// The point in `form`.
    fn point(&self, form: Form) -> Point {
        let numbers = [self.lat_deg, self.lon_deg, self.height_m];
        let mut value = [0; 3];
        for (axis, id) in Form::Llh.keys().into_iter().enumerate() {
            value[axis] = config_base::to_steps(id, numbers[axis]);
        }
        let point = Point {
            form: Form::Llh,
            value,
        };
        config_base::convert(point, form)
    }
}

impl ConfigModel {
    /// The button "Take the position of now": the base gets a known point, and the
    /// fields of the card get the place and its accuracy, as if they were typed.
    pub(crate) fn take_position(&mut self, place: &Place) {
        if self.mode() != Some(KNOWN) {
            self.set_mode(KNOWN);
        }
        let form = self.form();
        let point = place.point(form);
        for (id, value) in form.keys().into_iter().zip(point.value) {
            self.set_field(id, &config_base::field_text(id, value));
        }
        let accuracy = keys::TMODE_FIXED_POS_ACC.id;
        let value = config_base::to_steps(accuracy, place.accuracy_m);
        self.set_field(accuracy, &config_base::field_text(accuracy, value));
    }

    /// True when the card holds a changed known point that lies more than [`FAR_M`]
    /// from `place`. A receiver that works with a known point reports that point, so
    /// it says nothing then.
    pub(crate) fn point_is_far(&self, place: &Place) -> bool {
        let form = self.form();
        if self.ram_mode() == Some(KNOWN)
            || self.mode() != Some(KNOWN)
            || !form.keys().into_iter().any(|id| self.is_changed(id))
        {
            return false;
        }
        let mut value = [0; 3];
        for (value, id) in value.iter_mut().zip(form.keys()) {
            let Ok(number) = config_base::parse(id, &self.field_text(id)) else {
                return false;
            };
            *value = number;
        }
        let typed = config_base::convert(Point { form, value }, Form::Ecef);
        let live = place.point(Form::Ecef);
        let length = keys::TMODE_ECEF_X.id;
        let square: f64 = typed
            .value
            .iter()
            .zip(live.value)
            .map(|(one, other)| config_base::to_number(length, *one - other).powi(2))
            .sum();
        square.sqrt() > FAR_M
    }

    /// What is wrong with a zero that the receiver holds as a limit of its survey
    /// and that the user has not edited. It does not stop a write. A zero that the
    /// user brings in has the error of its field.
    pub(crate) fn survey_warning(&self) -> Option<&'static str> {
        if self.mode() != Some(SURVEY) {
            return None;
        }
        let held_zero = |id| {
            let zero = self.current_value(id).is_some_and(|raw| raw.bits() == 0);
            zero && self.field_error(id).is_none()
        };
        if held_zero(keys::TMODE_SVIN_ACC_LIMIT.id) {
            Some(NO_END_TEXT)
        } else {
            held_zero(keys::TMODE_SVIN_MIN_DUR.id).then_some(NO_TIME_TEXT)
        }
    }

    /// True when a correction message is on and the USB port is set to send none.
    pub(crate) fn usb_sends_no_corrections(&self) -> bool {
        let bits = |id| self.current_value(id).map(|raw| raw.bits());
        bits(keys::USBOUTPROT_RTCM3X.id) == Some(0)
            && CORRECTIONS
                .iter()
                .any(|key| bits(key.id).is_some_and(|value| value != 0))
    }
}

#[cfg(test)]
mod tests;
