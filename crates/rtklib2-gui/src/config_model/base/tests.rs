//! Tests of the card of the receiver type. Keys and bytes are typed by hand.

use std::collections::HashMap;

use rtklib2_formats::ubx::cfg::{
    AckOutcome, KeyId, KeyInfo, Layer, RawValue, ValGet, ValGetResult, keys,
};

use super::super::tests::{loaded_with, ram_fixture};
use super::*;
use crate::session::{
    Request, RequestOutcome, RequestReport, TagIssuer, UserRequest, request_frame,
};

/// The values of a receiver: its RAM.
pub(crate) type Ram = HashMap<KeyId, RawValue>;

fn value(key: &KeyInfo, number: i64) -> (KeyId, RawValue) {
    (key.id, config_base::raw(key, number).expect("fits the key"))
}

/// The stored point of the receiver: latitude -10.123456789 deg, longitude
/// -20.000000005 deg, height 20.1234 m, accuracy 0.02 m. The parts are typed by
/// hand (main part and fine part of 100 steps).
fn point() -> [(KeyId, RawValue); 8] {
    [
        value(&keys::TMODE_POS_TYPE, 1),
        value(&keys::TMODE_LAT, -101_234_567),
        value(&keys::TMODE_LAT_HP, -89),
        value(&keys::TMODE_LON, -200_000_000),
        value(&keys::TMODE_LON_HP, -5),
        value(&keys::TMODE_HEIGHT, 2012),
        value(&keys::TMODE_HEIGHT_HP, 34),
        value(&keys::TMODE_FIXED_POS_ACC, 200),
    ]
}

/// A receiver of the type `mode` with the movement `moving`, with no correction
/// message on. With `stored` it holds the point, else every number of the time
/// mode is 0.
pub(crate) fn ram(mode: i64, moving: i64, stored: bool) -> Ram {
    let mut ram: Ram = ram_fixture().into_iter().collect();
    for key in keys::ALL {
        if key.name.starts_with("CFG-TMODE-") {
            ram.extend([value(key, 0)]);
        }
    }
    ram.extend([value(&keys::TMODE_MODE, mode)]);
    ram.extend([value(&keys::TMODE_POS_TYPE, 1)]);
    ram.extend([value(&keys::NAVSPG_DYNMODEL, moving)]);
    if stored {
        ram.extend(point());
    }
    ram
}

/// A model that has read `ram`; the other memories hold nothing.
pub(crate) fn read(ram: &Ram) -> (ConfigModel, TagIssuer) {
    loaded_with(|layer| {
        if layer == Layer::Ram {
            ram.iter().map(|(id, raw)| (*id, *raw)).collect()
        } else {
            Vec::new()
        }
    })
}

/// Presses Write and, when a dialog opens, its OK. Returns the requests.
fn press(model: &mut ConfigModel, tags: &mut TagIssuer) -> Vec<Request> {
    let mut requests = model.press_write(tags);
    requests.extend(model.confirm_ok(tags));
    requests.into_iter().map(|(_, request)| request).collect()
}

/// The keys that the write requests name.
fn written(requests: &[Request]) -> Vec<(KeyId, RawValue)> {
    requests
        .iter()
        .flat_map(|request| match request {
            Request::User(UserRequest::Write { items, .. }) => items.clone(),
            other => panic!("not a write: {other:?}"),
        })
        .collect()
}

fn names(items: &[(KeyId, RawValue)]) -> Vec<&'static str> {
    items
        .iter()
        .map(|(id, _)| keys::info(*id).expect("a key").name)
        .collect()
}

fn fields(model: &ConfigModel) -> [String; 3] {
    model.form().keys().map(|id| model.field_text(id))
}

const STORED_TEXTS: [&str; 3] = ["-10.123456789", "-20.000000005", "20.1234"];

/// The VALSET of the switch to rover, RAM only, by hand: CFG-TMODE-MODE = 0.
const TO_ROVER: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x03, 0x20, 0x00, 0xbe,
    0x7f,
];
/// The same with CFG-NAVSPG-DYNMODEL = 0 before it, in the order of the keys.
const TO_ROVER_AND_MOVING: [u8; 22] = [
    0xb5, 0x62, 0x06, 0x8a, 0x0e, 0x00, 0x00, 0x01, 0x00, 0x00, 0x21, 0x00, 0x11, 0x20, 0x00, 0x01,
    0x00, 0x03, 0x20, 0x00, 0x15, 0x83,
];

#[test]
fn to_rover_writes_only_mode_and_movement() {
    // Not moving (2) goes to general use; a car (4) stays.
    for (moving, bytes) in [
        (2, TO_ROVER_AND_MOVING.as_slice()),
        (4, TO_ROVER.as_slice()),
    ] {
        let mut receiver = ram(2, moving, true);
        receiver.extend(CORRECTIONS.map(|key| value(&key, 1)));
        let (mut model, mut tags) = read(&receiver);
        model.set_mode(ROVER);
        let requests = press(&mut model, &mut tags);
        assert_eq!(requests.len(), 1);
        assert_eq!(request_frame(&requests[0]).unwrap().to_bytes(), bytes);
        let layers = matches!(
            requests[0],
            Request::User(UserRequest::Write {
                also_bbr: false,
                also_flash: false,
                ..
            })
        );
        assert!(layers);
    }
}

#[test]
fn rover_and_back_gives_the_stored_point_again() {
    let mut receiver = ram(2, 2, true);
    let (mut model, mut tags) = read(&receiver);
    model.set_mode(ROVER);
    receiver.extend(written(&press(&mut model, &mut tags)));
    let (mut model, mut tags) = read(&receiver);
    assert_eq!(model.mode(), Some(ROVER));
    assert!(model.point_stored());
    assert_eq!(model.base_mode(), KNOWN);
    model.set_mode(model.base_mode());
    assert_eq!(fields(&model), STORED_TEXTS);
    let items = written(&press(&mut model, &mut tags));
    assert!(
        names(&items)
            .iter()
            .all(|name| !name.starts_with("CFG-TMODE-") || *name == "CFG-TMODE-MODE")
    );
    assert!(items.contains(&value(&keys::TMODE_MODE, 2)));
}

#[test]
fn the_switch_back_drops_only_its_own_edits() {
    let (mut model, _) = read(&ram(0, 4, false));
    let record = keys::MSGOUT_RTCM_3X_TYPE1005_USB;
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    model.set_mode(SURVEY);
    // By hand after the switch: a movement and one message.
    model.set_named(keys::NAVSPG_DYNMODEL.id, 3).unwrap();
    model.set_number(record.id, 2.0).unwrap();
    model.set_mode(ROVER);
    assert_eq!(
        model.changes(),
        [
            value(&keys::RATE_MEAS, 200),
            value(&keys::NAVSPG_DYNMODEL, 3),
            value(&record, 2),
        ]
    );
    // An edit from before the switch comes back.
    let (mut model, _) = read(&ram(0, 0, false));
    model.set_named(keys::NAVSPG_DYNMODEL.id, 4).unwrap();
    model.set_mode(SURVEY);
    model.undo(keys::TMODE_MODE.id);
    assert_eq!(model.changes(), [value(&keys::NAVSPG_DYNMODEL, 4)]);
}

#[test]
fn a_survey_starts_with_60_s_and_5_m_when_nothing_is_set() {
    let (mut model, _) = read(&ram(0, 0, false));
    assert_eq!(model.base_mode(), SURVEY);
    model.set_mode(SURVEY);
    assert_eq!(model.field_text(keys::TMODE_SVIN_MIN_DUR.id), "60");
    assert_eq!(model.field_text(keys::TMODE_SVIN_ACC_LIMIT.id), "5");
    let items = model.changes();
    assert!(items.contains(&value(&keys::TMODE_SVIN_MIN_DUR, 60)));
    assert!(items.contains(&value(&keys::TMODE_SVIN_ACC_LIMIT, 50_000)));
    // Numbers that are set stay.
    let mut receiver = ram(0, 0, false);
    receiver.extend([value(&keys::TMODE_SVIN_MIN_DUR, 300)]);
    let (mut model, _) = read(&receiver);
    model.set_mode(SURVEY);
    assert_eq!(model.field_text(keys::TMODE_SVIN_MIN_DUR.id), "300");
}

#[test]
fn zero_time_zero_accuracy_and_an_empty_point_are_errors() {
    let (mut model, mut tags) = read(&ram(0, 0, false));
    model.set_mode(SURVEY);
    for key in [keys::TMODE_SVIN_MIN_DUR, keys::TMODE_SVIN_ACC_LIMIT] {
        model.set_field(key.id, "0");
        assert_eq!(
            model.field_error(key.id).as_deref(),
            Some("Must be more than 0.")
        );
        assert_eq!(model.wrong_count(), 1);
        assert!(press(&mut model, &mut tags).is_empty());
        model.undo(key.id);
        model.set_mode(ROVER);
        model.set_mode(SURVEY);
    }
    model.set_mode(KNOWN);
    assert_eq!(model.point_error(), Some(config_base::NO_POINT_TEXT));
    let accuracy = keys::TMODE_FIXED_POS_ACC.id;
    assert_eq!(
        model.field_error(accuracy).as_deref(),
        Some("Must be more than 0.")
    );
    assert_eq!(model.wrong_count(), 2);
    assert!(press(&mut model, &mut tags).is_empty());
    model.set_field(keys::TMODE_LON.id, "-20");
    model.set_field(accuracy, "0.02");
    assert_eq!(model.wrong_count(), 0);
    assert!(!press(&mut model, &mut tags).is_empty());
}

#[test]
fn main_and_fine_part_are_written_together() {
    let (mut model, mut tags) = read(&ram(2, 2, true));
    // Only the main part of the latitude is another one.
    model.set_field(keys::TMODE_LAT.id, "-10.123456889");
    assert!(model.is_changed(keys::TMODE_LAT.id));
    assert!(model.is_changed(keys::TMODE_LAT_HP.id));
    assert_eq!(model.bar().text, "1 change not written");
    let items = written(&press(&mut model, &mut tags));
    assert_eq!(
        items,
        [
            value(&keys::TMODE_LAT, -101_234_568),
            value(&keys::TMODE_LAT_HP, -89),
        ]
    );
}

#[test]
fn hidden_fields_are_not_written() {
    let (mut model, mut tags) = read(&ram(2, 2, true));
    model.set_field(keys::TMODE_LAT.id, "-11");
    model.set_field(keys::TMODE_LON.id, "north");
    // A survey has no point, a known point no time, a rover neither.
    model.set_mode(SURVEY);
    assert_eq!(model.wrong_count(), 0);
    assert_eq!(
        names(&written(&press(&mut model, &mut tags))),
        [
            "CFG-TMODE-MODE",
            "CFG-TMODE-SVIN_MIN_DUR",
            "CFG-TMODE-SVIN_ACC_LIMIT"
        ]
    );
    let (mut model, mut tags) = read(&ram(0, 0, false));
    model.set_mode(SURVEY);
    model.set_field(keys::TMODE_SVIN_MIN_DUR.id, "90");
    model.set_mode(KNOWN);
    model.set_field(keys::TMODE_LON.id, "-20");
    model.set_field(keys::TMODE_FIXED_POS_ACC.id, "1");
    let items = written(&press(&mut model, &mut tags));
    assert!(names(&items).iter().all(|name| !name.contains("SVIN")));
    model.set_mode(ROVER);
    assert!(
        names(&model.changes())
            .iter()
            .all(|name| !name.starts_with("CFG-TMODE-"))
    );
}

#[test]
fn changing_the_form_keeps_the_point() {
    let (mut model, _) = read(&ram(2, 2, true));
    model.set_form(Form::Ecef);
    let changed = names(&model.changes());
    assert_eq!(changed.len(), 7, "the form and both parts of X, Y, Z");
    assert!(changed.contains(&"CFG-TMODE-ECEF_Z_HP"));
    model.set_form(Form::Llh);
    assert_eq!(fields(&model), STORED_TEXTS);
    assert!(model.changes().is_empty());
    // A typed point keeps its text on the way there and back.
    model.set_field(keys::TMODE_LON.id, "-20.000000007");
    model.set_form(Form::Ecef);
    model.set_form(Form::Llh);
    assert_eq!(fields(&model)[1], "-20.000000007");
    // A number typed in the other form starts from the converted point.
    model.set_form(Form::Ecef);
    let other = fields(&model);
    model.set_field(keys::TMODE_ECEF_X.id, &other[0]);
    assert_eq!(fields(&model), other);
    model.undo_all();
    assert_eq!(fields(&model), STORED_TEXTS);
}

#[test]
fn undo_of_a_field_brings_back_the_stored_number() {
    let (mut model, _) = read(&ram(2, 2, true));
    model.set_field(keys::TMODE_LAT.id, "-11");
    model.set_field(keys::TMODE_LON.id, "-21");
    // The field loses the focus: its text gives way to the number.
    model.leave_field(keys::TMODE_LON.id);
    model.undo(keys::TMODE_LAT.id);
    assert_eq!(fields(&model)[0], STORED_TEXTS[0]);
    assert_eq!(fields(&model)[1], "-21.000000000");
    model.undo(keys::TMODE_LON.id);
    assert!(model.changes().is_empty());
}
