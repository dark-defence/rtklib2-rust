//! The numbers of a base: the fields of its point and of its survey, their texts and
//! the two forms of a point (UBX-22008968 R01, 3.10.21.1 and 6.9.28). It has no state.
//!
//! A field holds one whole number in its smallest step: 1e-9 deg for latitude and
//! longitude, 0.1 mm for lengths, 1 s for the time. A point value has two keys, a main
//! part and a fine part of [`FINE_STEPS`] steps to one step of the main part.

use rtklib2_core::coord::{EcefPosition, Geodetic, ecef_to_geodetic, geodetic_to_ecef};
use rtklib2_formats::ubx::cfg::{KeyId, KeyInfo, RawValue, ValueKind, keys};

use crate::config_text::{COMMA_TEXT, NOT_A_NUMBER_TEXT, trim_number};

/// Steps of the fine part in one step of the main part (3.10.21.1).
const FINE_STEPS: i64 = 100;

/// Steps of an angle in one degree, and of a length in one metre.
const ANGLE_STEPS: f64 = 1e9;
const LENGTH_STEPS: f64 = 1e4;

/// The lowest and highest height of a base point, m.
const HEIGHT_RANGE_M: (f64, f64) = (-1000.0, 10_000.0);

/// The values of the receiver type that matter here (table 52).
pub(crate) const ROVER: u64 = 0;
pub(crate) const SURVEY: u64 = 1;
pub(crate) const KNOWN: u64 = 2;

/// What a survey starts with when nothing is set: 60 s and 5 m
/// (UBX-18010802 R12, appendix C.1).
pub(crate) const SURVEY_TIME: i64 = 60;
pub(crate) const SURVEY_ACCURACY: i64 = 50_000;

/// Said of a field with no number.
pub(crate) const EMPTY_TEXT: &str = "Enter a number.";

/// Said of a time or an accuracy of zero.
pub(crate) const ZERO_TEXT: &str = "Must be more than 0.";

/// Said of a point of zeros.
pub(crate) const NO_POINT_TEXT: &str = "Enter the coordinates of the base.";

/// Said of a point whose height no base has.
pub(crate) const HEIGHT_TEXT: &str = "The height of this point must be from -1000 to 10000 m.";

/// The form of a point (table 53).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    /// Latitude, longitude, height.
    Llh,
    /// X, Y, Z from the center of the Earth.
    Ecef,
}

impl Form {
    /// The form of a value of `CFG-TMODE-POS_TYPE`.
    pub(crate) fn of(bits: u64) -> Form {
        if bits == 0 { Form::Ecef } else { Form::Llh }
    }

    /// The value of `CFG-TMODE-POS_TYPE`.
    pub(crate) fn bits(self) -> u64 {
        match self {
            Form::Llh => 1,
            Form::Ecef => 0,
        }
    }

    /// The main keys of the three numbers.
    pub(crate) fn keys(self) -> [KeyId; 3] {
        match self {
            Form::Llh => [
                keys::TMODE_LAT.id,
                keys::TMODE_LON.id,
                keys::TMODE_HEIGHT.id,
            ],
            Form::Ecef => [
                keys::TMODE_ECEF_X.id,
                keys::TMODE_ECEF_Y.id,
                keys::TMODE_ECEF_Z.id,
            ],
        }
    }
}

/// A point: its form and its three numbers in steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Point {
    pub(crate) form: Form,
    pub(crate) value: [i64; 3],
}

/// The main key and the fine key of each value of a point.
const PAIRS: [(KeyInfo, KeyInfo); 6] = [
    (keys::TMODE_LAT, keys::TMODE_LAT_HP),
    (keys::TMODE_LON, keys::TMODE_LON_HP),
    (keys::TMODE_HEIGHT, keys::TMODE_HEIGHT_HP),
    (keys::TMODE_ECEF_X, keys::TMODE_ECEF_X_HP),
    (keys::TMODE_ECEF_Y, keys::TMODE_ECEF_Y_HP),
    (keys::TMODE_ECEF_Z, keys::TMODE_ECEF_Z_HP),
];

/// The six messages that a rover needs, on USB.
pub(crate) const CORRECTIONS: [KeyInfo; 6] = [
    keys::MSGOUT_RTCM_3X_TYPE1005_USB,
    keys::MSGOUT_RTCM_3X_TYPE1074_USB,
    keys::MSGOUT_RTCM_3X_TYPE1084_USB,
    keys::MSGOUT_RTCM_3X_TYPE1094_USB,
    keys::MSGOUT_RTCM_3X_TYPE1124_USB,
    keys::MSGOUT_RTCM_3X_TYPE1230_USB,
];

/// The fine key of a main key.
pub(crate) fn fine_of(id: KeyId) -> Option<KeyInfo> {
    PAIRS
        .iter()
        .find(|(main, _)| main.id == id)
        .map(|(_, fine)| *fine)
}

/// The main key of a fine key; any other key is its own.
pub(crate) fn main_of(id: KeyId) -> KeyId {
    PAIRS
        .iter()
        .find(|(_, fine)| fine.id == id)
        .map_or(id, |(main, _)| main.id)
}

/// The other key of a pair.
pub(crate) fn partner(id: KeyId) -> Option<KeyId> {
    fine_of(id)
        .map(|fine| fine.id)
        .or_else(|| (main_of(id) != id).then(|| main_of(id)))
}

/// True for a key of the point, of the survey or of its form: every key of the time
/// mode but the mode itself.
pub(crate) fn of_time_mode(id: KeyId) -> bool {
    id != keys::TMODE_MODE.id
        && keys::info(id).is_some_and(|key| key.name.starts_with("CFG-TMODE-"))
}

/// The fields that the card shows for a receiver type and a form, in its order.
pub(crate) fn fields(mode: u64, form: Form) -> Vec<KeyId> {
    match mode {
        SURVEY => vec![keys::TMODE_SVIN_MIN_DUR.id, keys::TMODE_SVIN_ACC_LIMIT.id],
        KNOWN => {
            let mut list = vec![keys::TMODE_POS_TYPE.id];
            list.extend(form.keys());
            list.push(keys::TMODE_FIXED_POS_ACC.id);
            list
        }
        _ => Vec::new(),
    }
}

/// The unit of a field and the number of decimals of its step.
pub(crate) fn unit(id: KeyId) -> (&'static str, usize) {
    let id = main_of(id);
    if id == keys::TMODE_LAT.id || id == keys::TMODE_LON.id {
        ("deg", 9)
    } else if id == keys::TMODE_SVIN_MIN_DUR.id {
        ("s", 0)
    } else {
        ("m", 4)
    }
}

/// The lowest and highest number of steps of a field.
fn range(id: KeyId) -> (i64, i64) {
    let steps = |number: f64, scale: f64| (number * scale) as i64;
    if id == keys::TMODE_LAT.id {
        (steps(-90.0, ANGLE_STEPS), steps(90.0, ANGLE_STEPS))
    } else if id == keys::TMODE_LON.id {
        (steps(-180.0, ANGLE_STEPS), steps(180.0, ANGLE_STEPS))
    } else if id == keys::TMODE_HEIGHT.id {
        let (low, high) = HEIGHT_RANGE_M;
        (steps(low, LENGTH_STEPS), steps(high, LENGTH_STEPS))
    } else if Form::Ecef.keys().contains(&id) {
        // The main part is a signed number of 4 bytes.
        let high = i64::from(i32::MAX) * FINE_STEPS;
        (-high, high)
    } else {
        (1, i64::from(u32::MAX))
    }
}

/// Steps of a field in one unit.
fn scale(id: KeyId) -> f64 {
    10_f64.powi(unit(id).1 as i32)
}

/// A number of the unit of a field as whole steps of that field.
pub(crate) fn to_steps(id: KeyId, number: f64) -> i64 {
    (number * scale(id)).round() as i64
}

/// Steps of a field as a number of its unit.
pub(crate) fn to_number(id: KeyId, steps: i64) -> f64 {
    steps as f64 / scale(id)
}

/// A number of steps as text, with every decimal of the step.
pub(crate) fn text(id: KeyId, steps: i64) -> String {
    let decimals = unit(id).1;
    let scale = 10_u64.pow(decimals as u32);
    let sign = if steps < 0 { "-" } else { "" };
    let size = steps.unsigned_abs();
    if decimals == 0 {
        return format!("{sign}{size}");
    }
    format!("{sign}{}.{:0decimals$}", size / scale, size % scale)
}

/// The text of a field: the numbers of a survey without trailing zeros.
pub(crate) fn field_text(id: KeyId, steps: i64) -> String {
    let plain = text(id, steps);
    let survey = id == keys::TMODE_SVIN_ACC_LIMIT.id || id == keys::TMODE_SVIN_MIN_DUR.id;
    if survey && plain.contains('.') {
        plain.trim_end_matches('0').trim_end_matches('.').to_owned()
    } else {
        plain
    }
}

/// The value of a field with its unit; a time or an accuracy of zero is "not set".
pub(crate) fn plain(id: KeyId, steps: i64) -> String {
    if steps == 0 && range(main_of(id)).0 > 0 {
        return "not set".to_owned();
    }
    format!("{} {}", field_text(main_of(id), steps), unit(id).0)
}

/// The number of steps of a typed text, rounded once to a whole step.
pub(crate) fn parse(id: KeyId, typed: &str) -> Result<i64, String> {
    if typed.trim().is_empty() {
        return Err(EMPTY_TEXT.to_owned());
    }
    if typed.contains(',') {
        return Err(COMMA_TEXT.to_owned());
    }
    let number: f64 = typed
        .trim()
        .parse()
        .ok()
        .filter(|number: &f64| number.is_finite())
        .ok_or_else(|| NOT_A_NUMBER_TEXT.to_owned())?;
    let steps = to_steps(id, number);
    let (low, high) = range(id);
    if (low..=high).contains(&steps) {
        Ok(steps)
    } else if low == 1 && steps <= 0 {
        Err(ZERO_TEXT.to_owned())
    } else {
        let shown = |limit: i64| trim_number(to_number(id, limit));
        let name = unit(id).0;
        Err(format!("From {} to {} {name}.", shown(low), shown(high)))
    }
}

/// The number that a raw value holds.
fn number(key: &KeyInfo, raw: RawValue) -> i64 {
    match key.kind {
        ValueKind::I1 => i64::from(raw.bits() as u8 as i8),
        ValueKind::I4 => i64::from(raw.bits() as u32 as i32),
        _ => raw.bits() as i64,
    }
}

/// The raw value of a number that fits the key.
pub(crate) fn raw(key: &KeyInfo, number: i64) -> Option<RawValue> {
    let bits = match key.kind {
        ValueKind::I1 => u64::from(number as i8 as u8),
        ValueKind::I4 => u64::from(number as i32 as u32),
        _ => number as u64,
    };
    RawValue::new(key.kind.size(), bits).ok()
}

/// The steps of a field from the values of its keys.
pub(crate) fn steps(id: KeyId, value: impl Fn(KeyId) -> Option<RawValue>) -> Option<i64> {
    let main = keys::info(main_of(id))?;
    let high = number(main, value(main.id)?);
    match fine_of(main.id) {
        Some(fine) => Some(high * FINE_STEPS + number(&fine, value(fine.id)?)),
        None => Some(high),
    }
}

/// The values of the keys of a field: both parts are cut toward zero, so they have
/// one sign (3.10.21.1).
pub(crate) fn split(id: KeyId, steps: i64) -> Vec<(KeyId, RawValue)> {
    let Some(main) = keys::info(id) else {
        return Vec::new();
    };
    let (high, low) = match fine_of(id) {
        Some(fine) => (steps / FINE_STEPS, Some((fine, steps % FINE_STEPS))),
        None => (steps, None),
    };
    let mut values = vec![(*main, high)];
    values.extend(low);
    values
        .into_iter()
        .filter_map(|(key, number)| Some((key.id, raw(&key, number)?)))
        .collect()
}

/// The point in the other form, or itself. A point of zeros stays zeros.
pub(crate) fn convert(point: Point, form: Form) -> Point {
    if point.form == form || point.value == [0; 3] {
        return Point { form, ..point };
    }
    let [a, b, c] = point.value.map(|steps| steps as f64);
    let value = match form {
        Form::Ecef => {
            let place = Geodetic::from_raw([
                (a / ANGLE_STEPS).to_radians(),
                (b / ANGLE_STEPS).to_radians(),
                c / LENGTH_STEPS,
            ]);
            geodetic_to_ecef(&place)
                .into_array()
                .map(|metres| (metres * LENGTH_STEPS).round() as i64)
        }
        Form::Llh => {
            let place = EcefPosition::from_raw([a, b, c].map(|steps| steps / LENGTH_STEPS));
            let place = ecef_to_geodetic(&place);
            [
                (place.latitude_rad().to_degrees() * ANGLE_STEPS).round() as i64,
                (place.longitude_rad().to_degrees() * ANGLE_STEPS).round() as i64,
                (place.height_m() * LENGTH_STEPS).round() as i64,
            ]
        }
    };
    Point { form, value }
}

/// Why no base can have this point.
pub(crate) fn point_error(point: Point) -> Option<&'static str> {
    if point.value == [0; 3] {
        return Some(NO_POINT_TEXT);
    }
    let height = convert(point, Form::Llh).value[2] as f64 / LENGTH_STEPS;
    let (low, high) = HEIGHT_RANGE_M;
    (!(low..=high).contains(&height)).then_some(HEIGHT_TEXT)
}

#[cfg(test)]
mod tests;
