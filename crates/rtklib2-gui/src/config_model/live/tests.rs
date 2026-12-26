//! Tests of the position of now. The points are made up, on the equator; the bytes
//! and texts are worked out by hand.

use super::*;
use crate::config_base::{KNOWN, ROVER, SURVEY};
use crate::config_model::card_tests::{ram, read};
use crate::config_model::tests::loaded_with;
use crate::session::{Request, UserRequest};
use rtklib2_formats::ubx::cfg::Layer;

/// 60 m and 40 m to the east on the equator, in degrees of longitude: the arc of
/// that length on the radius 6378137 m.
const EAST_60_M_DEG: f64 = 0.000_538_989_492;
const EAST_40_M_DEG: f64 = 0.000_359_326_328;

/// A place on the equator at the longitude 0, 10 m high, accuracy 0.5 m.
fn place() -> Place {
    Place {
        lat_deg: 0.0,
        lon_deg: 0.0,
        height_m: 10.0,
        accuracy_m: 0.5,
    }
}

fn texts(model: &ConfigModel) -> [String; 4] {
    let [a, b, c] = model.form().keys().map(|id| model.field_text(id));
    let accuracy = model.field_text(keys::TMODE_FIXED_POS_ACC.id);
    [a, b, c, accuracy]
}

#[test]
fn the_position_of_now_fills_the_card_and_writes_nothing() {
    // A base that surveys, with no stored point.
    let (mut model, mut tags) = read(&ram(1, 2, false));
    assert_eq!(model.mode(), Some(SURVEY));
    model.take_position(&place());
    assert_eq!(model.mode(), Some(KNOWN));
    assert_eq!(
        texts(&model),
        ["0.000000000", "0.000000000", "10.0000", "0.5000"]
    );
    assert!(model.bar().edits, "a change waits");
    assert_eq!(model.point_error(), None);
    assert!(!model.busy(), "no request was made");
    model.undo_all();
    assert!(!model.bar().edits);
    assert_eq!(model.mode(), Some(SURVEY));
    // Nothing is left for a write.
    assert!(model.press_write(&mut tags).is_empty());
}

#[test]
fn the_position_of_now_from_a_rover_makes_it_a_base_at_that_point() {
    let (mut model, mut tags) = read(&ram(0, 0, false));
    model.set_mode(KNOWN);
    model.take_position(&place());
    let mut requests = model.press_write(&mut tags);
    requests.extend(model.confirm_ok(&mut tags));
    let items: Vec<_> = requests
        .iter()
        .flat_map(|(_, request)| match request {
            Request::User(UserRequest::Write { items, .. }) => items.clone(),
            other => panic!("not a write: {other:?}"),
        })
        .collect();
    let value = |key: rtklib2_formats::ubx::cfg::KeyInfo| {
        let item = items.iter().find(|item| item.0 == key.id);
        item.map(|item| item.1.bits())
    };
    // Height 10 m is 1000 cm with no fine part; accuracy 0.5 m is 5000 steps.
    assert_eq!(value(keys::TMODE_MODE), Some(2));
    assert_eq!(value(keys::TMODE_HEIGHT), Some(1000));
    assert_eq!(value(keys::TMODE_FIXED_POS_ACC), Some(5000));
}

#[test]
fn the_position_of_now_keeps_the_form_of_the_receiver() {
    let mut values = ram(1, 2, false);
    let kind = keys::TMODE_POS_TYPE;
    let ecef = config_base::raw(&kind, 0).expect("fits");
    values.insert(kind.id, ecef);
    let mut model = read(&values).0;
    model.take_position(&place());
    // On the equator at longitude 0, X is the radius 6378137 m and 10 m of height.
    assert_eq!(
        texts(&model),
        ["6378147.0000", "0.0000", "0.0000", "0.5000"]
    );
}

#[test]
fn a_point_60_m_away_warns_and_one_40_m_away_does_not() {
    for (mode, east, far) in [
        (1, EAST_60_M_DEG, true),
        (1, EAST_40_M_DEG, false),
        (0, EAST_60_M_DEG, true),
    ] {
        let mut model = read(&ram(mode, 0, false)).0;
        model.set_mode(KNOWN);
        assert!(!model.point_is_far(&place()), "nothing typed");
        for (id, text) in Form::Llh.keys().into_iter().zip([
            "0".to_owned(),
            format!("{east:.9}"),
            "10".to_owned(),
        ]) {
            model.set_field(id, &text);
        }
        assert_eq!(model.point_is_far(&place()), far, "{east} from {mode}");
    }
}

#[test]
fn a_known_point_base_and_a_point_as_read_do_not_warn() {
    let far = Place {
        lon_deg: 1.0,
        ..place()
    };
    // The point of the receiver is far from `far`, but the receiver reports it.
    let mut base = read(&ram(2, 2, true)).0;
    base.set_field(Form::Llh.keys()[0], "1");
    assert!(!base.point_is_far(&far));
    // A rover that goes to its stored point without a change of the numbers.
    let mut rover = read(&ram(0, 0, true)).0;
    rover.set_mode(KNOWN);
    assert!(!rover.point_is_far(&far));
    rover.set_mode(ROVER);
    assert!(!rover.point_is_far(&far));
}

// The setting of the port is read with the rest; a port that sends nothing is said
// only while a correction message is on.
#[test]
fn the_words_of_the_port_need_a_message_and_a_port_that_is_off() {
    let port = keys::USBOUTPROT_RTCM3X;
    let message = keys::MSGOUT_RTCM_3X_TYPE1005_USB;
    for (port_value, message_value, said) in [
        (Some(0), 1, true),
        (Some(0), 0, false),
        (Some(1), 1, false),
        (None, 1, false),
    ] {
        let mut values = ram(2, 2, true);
        values.remove(&port.id);
        if let Some(value) = port_value {
            values.insert(port.id, config_base::raw(&port, value).expect("fits"));
        }
        let value = config_base::raw(&message, message_value).expect("fits");
        values.insert(message.id, value);
        let model = loaded_with(|layer| {
            if layer == Layer::Ram {
                values.iter().map(|(id, raw)| (*id, *raw)).collect()
            } else {
                Vec::new()
            }
        })
        .0;
        assert_eq!(model.usb_sends_no_corrections(), said, "{port_value:?}");
    }
}

// The position of now changes the point, so the whole point goes into each chosen
// memory, also the fine parts that are zero as they were read.
#[test]
fn the_position_of_now_goes_whole_into_each_chosen_memory() {
    let (mut model, mut tags) = read(&ram(1, 2, false));
    model.take_position(&place());
    model.choose_bbr(true);
    model.choose_flash(true);
    let mut requests = model.press_write(&mut tags);
    requests.extend(model.confirm_ok(&mut tags));
    let mut written = Vec::new();
    for (_, request) in requests {
        let Request::User(UserRequest::Write {
            also_bbr,
            also_flash,
            items,
        }) = request
        else {
            panic!("not a write");
        };
        assert!(also_bbr && also_flash);
        written.extend(items.into_iter().map(|item| item.0));
    }
    for key in [
        keys::TMODE_POS_TYPE,
        keys::TMODE_LAT,
        keys::TMODE_LAT_HP,
        keys::TMODE_LON,
        keys::TMODE_LON_HP,
        keys::TMODE_HEIGHT,
        keys::TMODE_HEIGHT_HP,
        keys::TMODE_FIXED_POS_ACC,
    ] {
        assert!(written.contains(&key.id), "{}", key.name);
    }
}

// No base takes a point with an accuracy of zero: the field says so.
#[test]
fn an_accuracy_of_zero_is_the_error_of_the_field_and_is_not_raised() {
    let (mut model, mut tags) = read(&ram(1, 2, false));
    model.take_position(&Place {
        accuracy_m: 0.0,
        ..place()
    });
    let accuracy = keys::TMODE_FIXED_POS_ACC.id;
    assert_eq!(model.field_text(accuracy), "0.0000");
    assert_eq!(
        model.field_error(accuracy).as_deref(),
        Some("Must be more than 0.")
    );
    assert!(model.bar().wrong);
    assert!(model.press_write(&mut tags).is_empty());
}
