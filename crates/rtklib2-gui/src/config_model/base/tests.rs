//! Tests of the card of the receiver type. Keys and bytes are typed by hand.

use std::collections::HashMap;

use rtklib2_formats::ubx::cfg::{
    AckOutcome, KeyId, KeyInfo, Layer, RawValue, ValGet, ValGetResult, keys,
};

use super::super::tests::{loaded_with, ram_fixture};
use super::*;
use crate::config_model::{Keep, fields_of};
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
fn a_hand_edit_stays_when_the_receiver_holds_what_the_switch_sets() {
    // The receiver does not move; the user sets a car and tries the base.
    let (mut model, _) = read(&ram(0, 2, false));
    model.set_named(keys::NAVSPG_DYNMODEL.id, 4).unwrap();
    model.set_mode(SURVEY);
    model.set_mode(ROVER);
    assert_eq!(model.changes(), [value(&keys::NAVSPG_DYNMODEL, 4)]);
}

#[test]
fn corrections_that_the_user_turned_off_stay_off_after_the_switch_back() {
    // The receiver sends the corrections; the user turns them off and tries the base.
    let mut receiver = ram(0, 2, false);
    receiver.extend(CORRECTIONS.map(|key| value(&key, 1)));
    let (mut model, _) = read(&receiver);
    model.set_corrections(false);
    model.set_mode(SURVEY);
    model.set_mode(ROVER);
    let off = CORRECTIONS.map(|key| value(&key, 0));
    assert_eq!(model.changes().len(), off.len());
    assert!(off.iter().all(|item| model.changes().contains(item)));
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
    // No point is stored: every field of one is empty and asks for its number.
    model.set_mode(KNOWN);
    let [lat, lon, height] = model.form().keys();
    let accuracy = keys::TMODE_FIXED_POS_ACC.id;
    for id in [lat, lon, height, accuracy] {
        assert_eq!(model.field_text(id), "");
        assert_eq!(model.field_error(id).as_deref(), Some("Enter a number."));
    }
    assert_eq!(model.wrong_count(), 4);
    assert!(press(&mut model, &mut tags).is_empty());
    // A typed 0 is a number; an accuracy of 0 is not enough.
    model.set_field(lat, "0");
    model.set_field(lon, "0");
    model.set_field(height, "0");
    model.set_field(accuracy, "0");
    assert_eq!(model.point_error(), Some(config_base::NO_POINT_TEXT));
    assert_eq!(
        model.field_error(accuracy).as_deref(),
        Some("Must be more than 0.")
    );
    assert!(press(&mut model, &mut tags).is_empty());
    model.set_field(lon, "-20");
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
    let [lat, lon, height] = model.form().keys();
    for (id, text) in [(lat, "-10"), (lon, "-20"), (height, "20")] {
        model.set_field(id, text);
    }
    model.set_field(keys::TMODE_FIXED_POS_ACC.id, "1");
    let items = written(&press(&mut model, &mut tags));
    assert!(names(&items).contains(&"CFG-TMODE-LON"));
    assert!(names(&items).iter().all(|name| !name.contains("SVIN")));
    model.set_mode(ROVER);
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    let changed = names(&model.changes());
    assert!(changed.contains(&"CFG-RATE-MEAS"));
    assert!(changed.iter().all(|name| !name.starts_with("CFG-TMODE-")));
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

#[test]
fn every_change_of_the_card_asks_also_for_ram() {
    let edits: [fn(&mut ConfigModel); 4] = [
        |model| model.set_mode(SURVEY),
        |model| model.set_field(keys::TMODE_LAT.id, "-11"),
        |model| model.set_form(Form::Ecef),
        |model| model.set_corrections(true),
    ];
    for edit in edits {
        let (mut model, mut tags) = read(&ram(2, 2, true));
        edit(&mut model);
        assert!(model.press_write(&mut tags).is_empty());
        assert!(model.confirm().is_some());
    }
}

#[test]
fn the_dialog_lists_old_and_new_and_the_three_points() {
    let mut receiver = ram(2, 2, true);
    receiver.extend(CORRECTIONS.map(|key| value(&key, 1)));
    let (mut model, mut tags) = read(&receiver);
    model.set_mode(ROVER);
    model.press_write(&mut tags);
    let dialog = model.dialog().unwrap();
    assert_eq!(dialog.title, "Change from base to rover?");
    assert_eq!(dialog.ok, "Change to rover");
    assert_eq!(
        dialog.rows,
        [
            ["Kind of movement", "General use", "was Not moving"],
            ["Receiver type", "Rover", "was Base at a known point"],
        ]
    );
    assert_eq!(
        dialog.points,
        [
            "The receiver stops sending its base point. Rovers that use this base lose their RTK result.",
            "The stored base point stays in the receiver. Switch back to Base to use it again.",
            "The other correction messages on USB stay on. You can switch them off under Corrections for rovers.",
        ]
    );
    // To a base that measures its point: the six messages are one line.
    let (mut model, mut tags) = read(&ram(0, 0, false));
    model.set_mode(SURVEY);
    model.press_write(&mut tags);
    let dialog = model.dialog().unwrap();
    assert_eq!(dialog.title, "Change from rover to base?");
    assert_eq!(dialog.ok, "Change to base");
    assert_eq!(dialog.rows.len(), 5);
    assert!(
        dialog
            .rows
            .contains(&["Shortest time", "60 s", "was not set"].map(str::to_owned))
    );
    assert_eq!(
        dialog.rows[4],
        ["Corrections for rovers", "6 messages on", ""]
    );
    assert_eq!(
        dialog.points,
        ["The survey starts at once. The receiver sends its base point when the survey has ended."]
    );
}

#[test]
fn cancel_writes_nothing_and_keeps_the_edits() {
    let (mut model, mut tags) = read(&ram(0, 0, true));
    model.set_mode(KNOWN);
    let before = model.changes();
    model.press_write(&mut tags);
    model.confirm_cancel();
    assert!(model.confirm_ok(&mut tags).is_empty());
    assert!(!model.busy());
    assert_eq!(model.changes(), before);
}

#[test]
fn corrections_go_on_with_the_base_when_all_were_off() {
    let sent = |model: &ConfigModel| {
        names(&model.changes())
            .into_iter()
            .filter(|name| name.starts_with("CFG-MSGOUT-RTCM"))
            .count()
    };
    let (mut model, _) = read(&ram(0, 0, false));
    model.set_mode(SURVEY);
    assert_eq!(sent(&model), 6);
    assert!(model.corrections_are(true));
    // One is on by hand: the switch leaves all six alone.
    let mut receiver = ram(0, 0, false);
    receiver.extend([value(&keys::MSGOUT_RTCM_3X_TYPE1074_USB, 1)]);
    let (mut model, _) = read(&receiver);
    model.set_mode(SURVEY);
    assert_eq!(sent(&model), 0);
    model.set_corrections(true);
    assert_eq!(sent(&model), 5);
    model.undo_corrections();
    assert_eq!(sent(&model), 0);
}

#[test]
fn keep_for_good_on_a_base_takes_its_point() {
    let receiver = ram(2, 2, true);
    let factory = ram(0, 0, false);
    // RAM holds the base, both memories hold the factory values.
    let load = || {
        loaded_with(|layer| {
            let values = match layer {
                Layer::Ram => &receiver,
                _ => &factory,
            };
            values.iter().map(|(id, raw)| (*id, *raw)).collect()
        })
    };
    let kept = [
        "CFG-NAVSPG-DYNMODEL",
        "CFG-TMODE-MODE",
        "CFG-TMODE-POS_TYPE",
        "CFG-TMODE-LAT",
        "CFG-TMODE-LON",
        "CFG-TMODE-HEIGHT",
        "CFG-TMODE-LAT_HP",
        "CFG-TMODE-LON_HP",
        "CFG-TMODE-HEIGHT_HP",
        "CFG-TMODE-FIXED_POS_ACC",
    ];
    // Also from the details of the receiver type alone, but for the movement.
    for (one, expected) in [(Some(keys::TMODE_MODE.id), &kept[1..]), (None, &kept[..])] {
        let (mut model, mut tags) = load();
        model.ask_keep(one);
        let requests: Vec<Request> = model
            .confirm_ok(&mut tags)
            .into_iter()
            .map(|(_, request)| request)
            .collect();
        assert_eq!(names(&written(&requests)), expected);
    }
    let (mut model, _) = load();
    model.ask_keep(None);
    let dialog = model.dialog().unwrap();
    let rows: Vec<&str> = dialog.rows.iter().map(|row| row[0].as_str()).collect();
    assert_eq!(
        rows,
        [
            "Kind of movement",
            "Receiver type",
            "Coordinates as",
            "Latitude",
            "Longitude",
            "Height",
            "Accuracy of the point",
        ]
    );
    assert_eq!(dialog.rows[3][1], "-10.123456789 deg");
    assert_eq!(dialog.ok, "Keep 7 settings");
}

#[test]
fn keep_for_good_on_a_base_that_surveys_takes_the_survey() {
    let mut receiver = ram(1, 0, true);
    receiver.extend([
        value(&keys::TMODE_SVIN_MIN_DUR, 60),
        value(&keys::TMODE_SVIN_ACC_LIMIT, 50_000),
    ]);
    let factory = ram(0, 0, false);
    let (mut model, mut tags) = loaded_with(|layer| {
        let values = match layer {
            Layer::Ram => &receiver,
            _ => &factory,
        };
        values.iter().map(|(id, raw)| (*id, *raw)).collect()
    });
    model.ask_keep(None);
    let requests: Vec<Request> = model
        .confirm_ok(&mut tags)
        .into_iter()
        .map(|(_, request)| request)
        .collect();
    assert_eq!(
        names(&written(&requests)),
        [
            "CFG-TMODE-MODE",
            "CFG-TMODE-SVIN_MIN_DUR",
            "CFG-TMODE-SVIN_ACC_LIMIT"
        ]
    );
}

fn answered(layer: Layer, items: &Ram) -> RequestOutcome {
    RequestOutcome::Read(ValGetResult {
        answer: Some(ValGet {
            layer,
            position: 0,
            items: items.iter().map(|(id, raw)| (*id, *raw)).collect(),
        }),
        outcome: AckOutcome::Acked,
    })
}

#[test]
fn a_switch_is_read_back_and_counted_by_setting() {
    let (mut model, mut tags) = read(&ram(2, 2, true));
    model.set_field(keys::TMODE_LAT.id, "-11");
    model.leave_field(keys::TMODE_LAT.id);
    model.press_write(&mut tags);
    let sent = model.confirm_ok(&mut tags);
    let ack = RequestReport {
        tag: sent[0].0,
        class_id: None,
        outcome: RequestOutcome::Ack(AckOutcome::Acked),
        uncertain: false,
    };
    let back = model.on_report(&mut tags, &ack).unwrap().follow_up;
    let held: Ram = [
        value(&keys::TMODE_LAT, -110_000_000),
        value(&keys::TMODE_LAT_HP, 0),
    ]
    .into();
    let report = RequestReport {
        tag: back[0].0,
        class_id: None,
        outcome: answered(Layer::Ram, &held),
        uncertain: false,
    };
    model.on_report(&mut tags, &report);
    assert_eq!(model.bar().text, "1 change written and read back");
    assert_eq!(fields(&model)[0], "-11.000000000");
}

#[test]
fn the_factory_box_of_the_base_point_is_off_at_each_opening() {
    let receiver = ram(2, 2, true);
    let (mut model, mut tags) = loaded_with(|layer| {
        if matches!(layer, Layer::Ram | Layer::Flash) {
            receiver.iter().map(|(id, raw)| (*id, *raw)).collect()
        } else {
            Vec::new()
        }
    });
    model.ask_defaults();
    let all = keys::ALL.len();
    assert_eq!(model.factory_point(), Some((false, true)));
    assert_eq!(
        model.dialog().unwrap().ok,
        format!("Delete {} settings", all - 14)
    );
    assert!(model.dialog().unwrap().lines[0].starts_with("The stored base point stays"));
    model.set_factory_point(true);
    let dialog = model.dialog().unwrap();
    // 14 keys in 8 settings: the form, six numbers and the accuracy.
    assert_eq!(dialog.ok, format!("Delete {} settings", all - 6));
    assert_eq!(dialog.lines, ["Deleted settings cannot be brought back."]);
    assert_eq!(
        dialog.rows.last().unwrap(),
        &["Stored base point", "deleted", ""]
    );
    assert!(
        dialog
            .rows
            .iter()
            .all(|row| !row.concat().contains("10.12"))
    );
    model.confirm_cancel();
    model.ask_defaults();
    assert_eq!(model.factory_point(), Some((false, true)));
    model.set_factory_point(true);
    let requests = model.confirm_ok(&mut tags);
    let Request::User(UserRequest::Delete { keys: deleted, .. }) = &requests[0].1 else {
        panic!("a delete");
    };
    assert!(deleted.contains(&keys::TMODE_LAT_HP.id));
}

#[test]
fn a_key_that_another_memory_holds_keeps_that_value() {
    let receiver = ram(0, 4, false);
    let held = |moving| -> Vec<(KeyId, RawValue)> { vec![value(&keys::NAVSPG_DYNMODEL, moving)] };
    let (mut model, _) = loaded_with(|layer| match layer {
        Layer::Ram => receiver.iter().map(|(id, raw)| (*id, *raw)).collect(),
        Layer::Bbr => held(3),
        Layer::Flash => held(4),
        _ => held(0),
    });
    model.ask_defaults();
    let row = |model: &ConfigModel| model.dialog().unwrap().rows[0].clone();
    assert_eq!(row(&model), ["Kind of movement", "General use", "now Car"]);
    model.set_defaults_layers(false, true);
    let battery = "stays Walking: the backup battery holds it";
    assert_eq!(row(&model), ["Kind of movement", battery, ""]);
    model.set_defaults_layers(true, false);
    let kept = "stays Car: the memory kept for good holds it";
    assert_eq!(row(&model), ["Kind of movement", kept, ""]);
}

#[test]
fn what_the_switch_set_is_not_taken_back_after_a_write() {
    let mut receiver = ram(0, 0, false);
    let (mut model, mut tags) = read(&receiver);
    model.set_named(keys::NAVSPG_DYNMODEL.id, 4).unwrap();
    model.set_mode(SURVEY);
    receiver.extend(written(&press(&mut model, &mut tags)));
    let (mut fresh, _) = read(&receiver);
    std::mem::swap(&mut model.columns, &mut fresh.columns);
    model.jobs.clear();
    model.set_mode(ROVER);
    // The car of before the switch does not come back.
    assert_eq!(
        model.changes(),
        [
            value(&keys::NAVSPG_DYNMODEL, 0),
            value(&keys::TMODE_MODE, 0)
        ]
    );
}

#[test]
fn a_point_that_an_unticked_memory_holds_is_not_said_to_be_deleted() {
    let receiver = ram(2, 2, true);
    let (mut model, _) = loaded_with(|_| receiver.iter().map(|(id, raw)| (*id, *raw)).collect());
    model.ask_defaults();
    model.set_factory_point(true);
    let last = |model: &ConfigModel| model.dialog().unwrap().rows.pop().unwrap();
    assert_eq!(last(&model), ["Stored base point", "deleted", ""]);
    model.set_defaults_layers(false, true);
    assert_eq!(
        last(&model),
        [
            "Stored base point",
            "stays: the backup battery holds it",
            ""
        ]
    );
}

#[test]
fn a_choice_between_the_two_bases_keeps_what_was_set_by_hand() {
    let record = keys::MSGOUT_RTCM_3X_TYPE1005_USB;
    let edits: [fn(&mut ConfigModel); 3] = [
        |model| model.set_corrections(false),
        |model| {
            model
                .set_number(keys::MSGOUT_RTCM_3X_TYPE1005_USB.id, 0.0)
                .unwrap();
        },
        |model| model.set_named(keys::NAVSPG_DYNMODEL.id, 4).unwrap(),
    ];
    let hand = |model: &ConfigModel| {
        [
            keys::NAVSPG_DYNMODEL,
            record,
            keys::MSGOUT_RTCM_3X_TYPE1074_USB,
        ]
        .map(|key| model.current_value(key.id))
    };
    for edit in edits {
        let (mut model, _) = read(&ram(0, 0, false));
        model.set_mode(SURVEY);
        edit(&mut model);
        let set = hand(&model);
        for mode in [KNOWN, SURVEY, KNOWN] {
            model.set_mode(mode);
            assert_eq!(hand(&model), set, "{mode}");
        }
    }
}

/// Main part and fine part of the stored point and the form and accuracy, as a VALSET
/// holds them: the key, then the value, both little-endian (6.9.28).
const POINT_ITEMS: [&[u8]; 8] = [
    &[0x02, 0x00, 0x03, 0x20, 0x01],
    &[0x09, 0x00, 0x03, 0x40, 0x79, 0x48, 0xf7, 0xf9],
    &[0x0a, 0x00, 0x03, 0x40, 0x00, 0x3e, 0x14, 0xf4],
    &[0x0b, 0x00, 0x03, 0x40, 0xdc, 0x07, 0x00, 0x00],
    &[0x0c, 0x00, 0x03, 0x20, 0xa7],
    &[0x0d, 0x00, 0x03, 0x20, 0xfb],
    &[0x0e, 0x00, 0x03, 0x20, 0x22],
    &[0x0f, 0x00, 0x03, 0x40, 0xc8, 0x00, 0x00, 0x00],
];

/// A write for good after `edit`, on `receiver`, with memories that hold what
/// `held` gives and cannot be read where it gives nothing. The dialog is open.
fn asked_for_good(
    receiver: &Ram,
    held: impl Fn(Layer) -> Option<Ram>,
    edit: impl Fn(&mut ConfigModel),
) -> (ConfigModel, TagIssuer) {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    for (tag, request) in model.press_read(&mut tags) {
        let Request::Read(read) = request else {
            panic!("a read is a poll");
        };
        let outcome = match read.layer {
            Layer::Ram => answered(read.layer, receiver),
            layer => match held(layer) {
                Some(values) => answered(layer, &values),
                None => RequestOutcome::Read(ValGetResult {
                    answer: None,
                    outcome: AckOutcome::Rejected,
                }),
            },
        };
        let report = RequestReport {
            tag,
            class_id: None,
            outcome,
            uncertain: false,
        };
        model.on_report(&mut tags, &report);
    }
    edit(&mut model);
    model.set_keep(Keep::ForGood);
    model.press_write(&mut tags);
    (model, tags)
}

/// [`asked_for_good`] with its OK: the rows of the dialog and the requests.
fn for_good(
    receiver: &Ram,
    held: impl Fn(Layer) -> Option<Ram>,
    edit: impl Fn(&mut ConfigModel),
) -> (Vec<[String; 3]>, Vec<Request>) {
    let (mut model, mut tags) = asked_for_good(receiver, held, edit);
    let rows = model.dialog().map_or_else(Vec::new, |dialog| dialog.rows);
    let requests = model.confirm_ok(&mut tags);
    (rows, requests.into_iter().map(|one| one.1).collect())
}

/// The switch from rover to the base at the stored point, written for good.
fn base_for_good(receiver: &Ram, held: impl Fn(Layer) -> Option<Ram>) -> Vec<Request> {
    for_good(receiver, held, |model| model.set_mode(KNOWN)).1
}

/// The write of the measurement rate 200 ms to RAM, the backup battery and the
/// memory kept for good, by hand (CFG-RATE-MEAS, 6.9.18).
const RATE_FOR_GOOD: [u8; 18] = [
    0xb5, 0x62, 0x06, 0x8a, 0x0a, 0x00, 0x00, 0x07, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30, 0xc8, 0x00,
    0xbb, 0xb7,
];

fn faster(model: &mut ConfigModel) {
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
}

fn names_the_point(rows: &[[String; 3]]) -> bool {
    rows.iter().any(|row| row[0] == "Base point")
}

/// The byte of a VALSET that names its memories.
fn memories(request: &Request) -> u8 {
    request_frame(request).unwrap().to_bytes()[7]
}

#[test]
fn a_memory_that_stays_a_rover_gets_no_point() {
    let receiver = ram(2, 2, true);
    let rover = |layer| match layer {
        Layer::Bbr => Some(Ram::new()),
        _ => Some(ram(0, 0, false)),
    };
    let (rows, requests) = for_good(&receiver, rover, faster);
    assert!(!rows.is_empty() && !names_the_point(&rows));
    assert_eq!(requests.len(), 1);
    let bytes = request_frame(&requests[0]).unwrap().to_bytes();
    assert_eq!(bytes, RATE_FOR_GOOD);
}

#[test]
fn a_memory_that_is_a_base_or_is_not_known_gets_the_point() {
    let receiver = ram(2, 2, true);
    // A base at another point.
    let mut other = ram(2, 2, true);
    other.extend([value(&keys::TMODE_LAT, 0), value(&keys::TMODE_LAT_HP, 0)]);
    for flash in [Some(other), None] {
        let held = |layer| match layer {
            Layer::Flash => flash.clone(),
            _ => Some(Ram::new()),
        };
        let (rows, requests) = for_good(&receiver, held, faster);
        assert!(names_the_point(&rows));
        assert!(holds(&requests, POINT_ITEMS[1]), "the latitude");
        assert_eq!(requests.len(), 1);
        assert_eq!(memories(&requests[0]), 0x07);
    }
}

#[test]
fn the_point_of_one_base_memory_does_not_go_into_a_rover_memory() {
    let receiver = ram(2, 2, true);
    let held = |layer| match layer {
        Layer::Bbr => Some(ram(2, 2, false)),
        _ => Some(ram(0, 0, false)),
    };
    let (rows, requests) = for_good(&receiver, held, faster);
    assert!(names_the_point(&rows));
    assert_eq!(requests.len(), 2);
    // The rate goes to all three; the point to RAM and the backup battery only.
    let bytes = request_frame(&requests[0]).unwrap().to_bytes();
    assert_eq!(bytes, RATE_FOR_GOOD);
    assert_eq!(memories(&requests[1]), 0x03);
    assert!(holds(&requests[1..], POINT_ITEMS[1]));
}

/// Every memory is a rover with no point.
fn rover_flash(layer: Layer) -> Option<Ram> {
    match layer {
        Layer::Bbr => Some(Ram::new()),
        _ => Some(ram(0, 0, false)),
    }
}

/// What each memory besides RAM holds.
type Memories = fn(Layer) -> Option<Ram>;

/// The places in [`POINT_ITEMS`] that `requests` hold.
fn point_items(requests: &[Request]) -> Vec<usize> {
    (0..POINT_ITEMS.len())
        .filter(|at| holds(requests, POINT_ITEMS[*at]))
        .collect()
}

#[test]
fn a_changed_height_takes_the_whole_point_into_each_memory() {
    let receiver = ram(2, 2, true);
    let base_in_bbr = |layer| match layer {
        Layer::Bbr => Some(ram(2, 2, false)),
        _ => Some(ram(0, 0, false)),
    };
    let height = |model: &mut ConfigModel| model.set_field(keys::TMODE_HEIGHT.id, "21");
    // With an empty backup battery the form is written too; where both memories
    // hold it, it is left out.
    let cases: [(Memories, &[usize]); 2] = [
        (rover_flash, &[0, 1, 2, 4, 5, 7]),
        (base_in_bbr, &[1, 2, 4, 5, 7]),
    ];
    for (held, expected) in cases {
        let (rows, requests) = for_good(&receiver, held, height);
        assert!(names_the_point(&rows));
        assert_eq!(requests.len(), 1);
        assert_eq!(memories(&requests[0]), 0x07);
        // All but the two parts of the old height, which the new ones replace.
        assert_eq!(point_items(&requests), expected);
        assert!(names(&written(&requests)).contains(&"CFG-TMODE-HEIGHT"));
    }
}

#[test]
fn a_changed_accuracy_takes_the_whole_point_into_each_memory() {
    let receiver = ram(2, 2, true);
    let accuracy = |model: &mut ConfigModel| model.set_field(keys::TMODE_FIXED_POS_ACC.id, "1");
    let (rows, requests) = for_good(&receiver, rover_flash, accuracy);
    assert!(names_the_point(&rows));
    assert_eq!(memories(&requests[0]), 0x07);
    assert_eq!(point_items(&requests), [0, 1, 2, 3, 4, 5, 6]);
}

#[test]
fn a_changed_form_takes_the_accuracy_into_each_memory() {
    // Stored in degrees, written as ECEF.
    let receiver = ram(2, 2, true);
    let ecef = |model: &mut ConfigModel| model.set_form(Form::Ecef);
    let (_, requests) = for_good(&receiver, rover_flash, ecef);
    assert_eq!(memories(&requests[0]), 0x07);
    assert!(holds(&requests, POINT_ITEMS[7]), "the accuracy");
    // Stored as ECEF, written in degrees.
    let mut receiver = ram(2, 2, false);
    receiver.extend([
        value(&keys::TMODE_POS_TYPE, 0),
        value(&keys::TMODE_ECEF_Y, 637_813_700),
        value(&keys::TMODE_FIXED_POS_ACC, 200),
    ]);
    let degrees = |model: &mut ConfigModel| model.set_form(Form::Llh);
    let (_, requests) = for_good(&receiver, rover_flash, degrees);
    assert_eq!(memories(&requests[0]), 0x07);
    assert!(holds(&requests, POINT_ITEMS[7]), "the accuracy");
}

#[test]
fn a_changed_survey_number_takes_the_whole_survey_into_each_memory() {
    let mut receiver = ram(1, 2, false);
    receiver.extend([
        value(&keys::TMODE_SVIN_MIN_DUR, 60),
        value(&keys::TMODE_SVIN_ACC_LIMIT, 50_000),
    ]);
    let time = |model: &mut ConfigModel| model.set_field(keys::TMODE_SVIN_MIN_DUR.id, "90");
    let (rows, requests) = for_good(&receiver, rover_flash, time);
    assert!(rows.iter().any(|row| row[0] == "Settings of the survey"));
    assert_eq!(requests.len(), 1);
    assert_eq!(memories(&requests[0]), 0x07);
    assert_eq!(
        names(&written(&requests)),
        ["CFG-TMODE-SVIN_MIN_DUR", "CFG-TMODE-SVIN_ACC_LIMIT"]
    );
}

#[test]
fn a_point_of_zeros_with_an_accuracy_is_no_point() {
    let mut receiver = ram(0, 0, false);
    receiver.extend([value(&keys::TMODE_FIXED_POS_ACC, 200)]);
    let (mut model, mut tags) = read(&receiver);
    model.set_mode(KNOWN);
    let [_, lon, _] = model.form().keys();
    model.set_field(lon, "-20");
    assert_eq!(model.wrong_count(), 2, "latitude and height");
    assert!(model.press_write(&mut tags).is_empty() && model.dialog().is_none());
    assert_ne!(model.field_text(keys::TMODE_FIXED_POS_ACC.id), "");
}

#[test]
fn a_refused_write_of_a_base_leaves_the_switch_back_clean() {
    let (mut model, mut tags) = read(&ram(0, 0, false));
    model.set_mode(SURVEY);
    model.press_write(&mut tags);
    for (tag, _) in model.confirm_ok(&mut tags) {
        let report = RequestReport {
            tag,
            class_id: None,
            outcome: RequestOutcome::Ack(AckOutcome::Rejected),
            uncertain: false,
        };
        model.on_report(&mut tags, &report);
    }
    assert!(!model.changes().is_empty());
    model.set_mode(ROVER);
    assert_eq!(model.changes(), []);
}

#[test]
fn a_rover_memory_of_a_base_with_a_new_point_is_said_in_the_dialog() {
    const SAID: &str = "After a restart the receiver is a rover: its type is kept until power \
        off only. To keep the type too, use \"Keep for good...\" in the details of Receiver \
        type.";
    let receiver = ram(2, 2, true);
    let says = |receiver: &Ram, held: fn(Layer) -> Option<Ram>, edit: fn(&mut ConfigModel)| {
        let (model, _) = asked_for_good(receiver, held, edit);
        let lines = model.dialog().expect("a dialog").lines;
        lines.iter().any(|line| line.contains(SAID))
    };
    let height: fn(&mut ConfigModel) = |model| model.set_field(keys::TMODE_HEIGHT.id, "21");
    assert!(says(&receiver, rover_flash, height));
    // A kept memory is a base: the type stays.
    assert!(!says(&receiver, |_| Some(ram(2, 2, false)), height));
    // No change of the point.
    assert!(!says(&receiver, rover_flash, faster));
    // The type is in the write.
    let base: fn(&mut ConfigModel) = |model| model.set_mode(KNOWN);
    assert!(!says(&ram(0, 0, true), rover_flash, base));
}

fn holds(requests: &[Request], item: &[u8]) -> bool {
    requests.iter().any(|request| {
        let bytes = request_frame(request).unwrap().to_bytes();
        bytes.windows(item.len()).any(|part| part == item)
    })
}

#[test]
fn a_write_beyond_power_off_takes_the_point_of_the_base() {
    let receiver = ram(0, 0, true);
    let requests = base_for_good(&receiver, |_| Some(Ram::new()));
    for item in POINT_ITEMS {
        assert!(holds(&requests, item), "{item:02x?}");
    }
    // Both memories hold the point already: it is not written again.
    let requests = base_for_good(&receiver, |_| Some(receiver.clone()));
    assert!(!requests.is_empty());
    assert!(!POINT_ITEMS.iter().any(|item| holds(&requests, item)));
    // A memory that cannot be read is not known to hold it.
    let requests = base_for_good(&receiver, |layer| {
        (layer == Layer::Bbr).then(|| receiver.clone())
    });
    assert!(POINT_ITEMS.iter().all(|item| holds(&requests, item)));
}

#[test]
fn the_dialog_names_the_kept_point_in_one_line_and_counts_the_changes_only() {
    let receiver = ram(0, 0, true);
    let (mut model, mut tags) = read(&receiver);
    model.set_mode(KNOWN);
    model.set_keep(Keep::ForGood);
    model.press_write(&mut tags);
    let rows = model.dialog().unwrap().rows;
    assert_eq!(rows.last().unwrap(), &["Base point", "kept with it", ""]);
    assert!(rows.iter().all(|row| !row.concat().contains("10.12")));
    model.confirm_cancel();
    let changes = fields_of(model.changes().into_iter().map(|(id, _)| id));
    model.press_write(&mut tags);
    model.confirm_ok(&mut tags);
    assert_eq!(model.last_write.map(|(_, count)| count), Some(changes));
    // A base that measures: the survey goes with it.
    let (mut model, mut tags) = read(&ram(1, 2, false));
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    model.set_keep(Keep::ForGood);
    model.press_write(&mut tags);
    let rows = model.dialog().unwrap().rows;
    assert_eq!(
        rows.last().unwrap(),
        &["Settings of the survey", "kept with it", ""]
    );
}

#[test]
fn a_rover_never_takes_a_point_with_a_write_for_good() {
    let (mut model, mut tags) = read(&ram(2, 2, true));
    model.set_mode(ROVER);
    model.set_keep(Keep::ForGood);
    let items = written(&press(&mut model, &mut tags));
    assert!(items.contains(&value(&keys::TMODE_MODE, 0)));
    assert!(
        names(&items)
            .iter()
            .all(|name| !name.starts_with("CFG-TMODE-") || *name == "CFG-TMODE-MODE")
    );
}

#[test]
fn without_a_stored_point_each_field_of_the_point_must_be_typed() {
    let (mut model, mut tags) = read(&ram(0, 0, false));
    model.set_mode(KNOWN);
    let [lat, lon, height] = model.form().keys();
    let accuracy = keys::TMODE_FIXED_POS_ACC.id;
    model.set_field(lon, "-20");
    model.set_field(accuracy, "0.02");
    assert_eq!(model.wrong_count(), 2);
    assert!(press(&mut model, &mut tags).is_empty());
    model.set_field(lat, "0");
    model.leave_field(lat);
    assert_eq!(model.field_text(lat), "0.000000000");
    assert_eq!(model.wrong_count(), 1);
    model.undo(lon);
    assert_eq!(model.field_text(lon), "");
    // The other form cannot convert a part of a point: the fields are empty again.
    model.set_form(Form::Ecef);
    assert_eq!(
        model.form().keys().map(|id| model.field_text(id)),
        ["", "", ""]
    );
    model.set_form(Form::Llh);
    model.set_field(lat, "0");
    model.set_field(lon, "-20");
    model.set_field(height, "0");
    assert_eq!(model.wrong_count(), 0);
    assert!(!press(&mut model, &mut tags).is_empty());
}

#[test]
fn a_wrong_number_of_a_point_blocks_the_write() {
    let (mut model, mut tags) = read(&ram(2, 2, true));
    model.set_field(keys::TMODE_LON.id, "-21");
    model.set_field(keys::TMODE_LAT.id, "95");
    assert_eq!(model.wrong_count(), 1);
    assert!(press(&mut model, &mut tags).is_empty());
    assert!(model.confirm().is_none());
}

#[test]
fn a_correction_that_is_taken_out_is_not_in_the_write() {
    let (mut model, mut tags) = read(&ram(0, 0, false));
    model.set_mode(SURVEY);
    model.undo(keys::MSGOUT_RTCM_3X_TYPE1230_USB.id);
    let requests = press(&mut model, &mut tags);
    // CFG-MSGOUT-RTCM_3X_TYPE1230_USB and TYPE1005_USB, on (6.9.11).
    assert!(!holds(&requests, &[0x06, 0x03, 0x91, 0x20]));
    assert!(holds(&requests, &[0xc0, 0x02, 0x91, 0x20, 0x01]));
}
