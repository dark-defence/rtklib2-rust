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
