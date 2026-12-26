use super::*;
use crate::config_text;
use crate::session::request_frame;
use rtklib2_formats::ubx::cfg::{ValGet, ValueKind};

/// The clause of an answer that is not certain (written by hand).
const CLAUSE: &str = " (not certain: an earlier message of the same kind had no answer)";

/// The bytes of the write of CFG-NAVSPG-DYNMODEL = 2 to RAM and BBR, written by hand
/// (UBX-22008968 R01, 3.10.26.1 and 3.4; the Key ID is 0x20110021, 6.9.14). The
/// checksum f0 5b comes from a separate script.
const WRITE_RAM_BBR_DYNMODEL_BYTES: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x03, 0x00, 0x00, 0x21, 0x00, 0x11, 0x20, 0x02, 0xf0,
    0x5b,
];
/// The same write to RAM only (layers 0x01; checksum worked out by a separate script).
const WRITE_RAM_DYNMODEL_BYTES: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x01, 0x00, 0x00, 0x21, 0x00, 0x11, 0x20, 0x02, 0xee,
    0x4b,
];
/// The write of CFG-TMODE-MODE = 0 to RAM (3.10.26.1, Key ID 0x20030001, 6.9.28).
const WRITE_RAM_TMODE_BYTES: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x03, 0x20, 0x00, 0xbe,
    0x7f,
];
/// The write of CFG-NAVSPG-DYNMODEL = 2 to RAM and Flash (layers 0x05), and to RAM,
/// BBR and Flash (0x07): bit 0 RAM, bit 1 BBR, bit 2 Flash (3.10.26.1, page 97 of
/// UBX-22008968 R01). The sums were worked out with a separate python script.
const WRITE_RAM_FLASH_DYNMODEL_BYTES: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x05, 0x00, 0x00, 0x21, 0x00, 0x11, 0x20, 0x02, 0xf2,
    0x6b,
];
const WRITE_RAM_BBR_FLASH_DYNMODEL_BYTES: [u8; 17] = [
    0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x07, 0x00, 0x00, 0x21, 0x00, 0x11, 0x20, 0x02, 0xf4,
    0x7b,
];
/// CFG-RATE-MEAS (U2) = 200, then CFG-NAVSPG-DYNMODEL (E1) = 2, in the order of the
/// screen's key list.
const WRITE_RAM_TWO_ITEMS_BYTES: [u8; 23] = [
    0xb5, 0x62, 0x06, 0x8a, 0x0f, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30, 0xc8, 0x00,
    0x21, 0x00, 0x11, 0x20, 0x02, 0x0e, 0x79,
];
/// The VALDEL of the screen for Flash (layers 0x04, 3.10.24.1, page 93): header,
/// 200-byte payload (version, layers, 2 reserved bytes, 49 keys); the first 10 bytes.
const DELETE_FLASH_HEAD: [u8; 10] = [0xb5, 0x62, 0x06, 0x8c, 0xc8, 0x00, 0x00, 0x04, 0x00, 0x00];

const RESET_BYTES: [(ResetKind, [u8; 12]); 4] = [
    (
        ResetKind::Hot,
        [
            0xb5, 0x62, 0x06, 0x04, 0x04, 0x00, 0x00, 0x00, 0x02, 0x00, 0x10, 0x68,
        ],
    ),
    (
        ResetKind::Warm,
        [
            0xb5, 0x62, 0x06, 0x04, 0x04, 0x00, 0x01, 0x00, 0x02, 0x00, 0x11, 0x6c,
        ],
    ),
    (
        ResetKind::Cold,
        [
            0xb5, 0x62, 0x06, 0x04, 0x04, 0x00, 0xff, 0xff, 0x02, 0x00, 0x0e, 0x61,
        ],
    ),
    (
        ResetKind::Restart,
        [
            0xb5, 0x62, 0x06, 0x04, 0x04, 0x00, 0x00, 0x00, 0x01, 0x00, 0x0f, 0x66,
        ],
    ),
];

fn raw(info: &KeyInfo, bits: u64) -> RawValue {
    RawValue::new(info.kind.size(), bits).unwrap()
}

/// The RAM value of every key in the fixture. Values differ between keys, so a swap
/// of two keys changes a result: DYNMODEL 4 (AUTOMOT), FIXMODE 3 (AUTO),
/// DGNSSMODE 3 (RTK_FIXED), TMODE-MODE 1 (SURVEY_IN). GLONASS is off, everything
/// else on, ITFM off.
fn ram_fixture_value(info: &KeyInfo) -> RawValue {
    let bits = if info.id == keys::RATE_MEAS.id {
        1000
    } else if info.id == keys::RATE_NAV.id {
        1
    } else if info.id == keys::NAVSPG_DYNMODEL.id {
        4
    } else if info.id == keys::NAVSPG_FIXMODE.id {
        3
    } else if info.id == keys::NAVSPG_INFIL_MINELEV.id {
        10
    } else if info.id == keys::NAVSPG_INFIL_MINCNO.id {
        6
    } else if info.id == keys::NAVHPG_DGNSSMODE.id {
        3
    } else if info.id == keys::TMODE_MODE.id {
        1
    } else if info.id == keys::ITFM_ENABLE.id
        || info.id == keys::SIGNAL_GLO_ENA.id
        || info.kind != ValueKind::L && info.name.starts_with("CFG-MSGOUT-")
    {
        0
    } else {
        1
    };
    raw(info, bits)
}

pub(crate) fn ram_fixture() -> Vec<(KeyId, RawValue)> {
    keys::ALL
        .iter()
        .map(|info| (info.id, ram_fixture_value(info)))
        .collect()
}

fn answer(layer: Layer, items: Vec<(KeyId, RawValue)>) -> RequestOutcome {
    RequestOutcome::Read(ValGetResult {
        answer: Some(ValGet {
            layer,
            position: 0,
            items,
        }),
        outcome: AckOutcome::Acked,
    })
}

fn read_end(outcome: AckOutcome) -> RequestOutcome {
    RequestOutcome::Read(ValGetResult {
        answer: None,
        outcome,
    })
}

fn report(tag: Tag, outcome: RequestOutcome, uncertain: bool) -> RequestReport {
    RequestReport {
        tag,
        class_id: None,
        outcome,
        uncertain,
    }
}

/// The Key IDs of the base point, typed by hand: the form, the six main and fine
/// parts of each form and the accuracy (CFG-TMODE, 6.9.28).
const BASE_POINT_IDS: [u32; 14] = [
    0x2003_0002,
    0x4003_0003,
    0x4003_0004,
    0x4003_0005,
    0x2003_0006,
    0x2003_0007,
    0x2003_0008,
    0x4003_0009,
    0x4003_000a,
    0x4003_000b,
    0x2003_000c,
    0x2003_000d,
    0x2003_000e,
    0x4003_000f,
];

/// The keys that the screen reads: all of the library, in the order of the list.
fn screen_ids() -> Vec<KeyId> {
    keys::ALL.iter().map(|info| info.id).collect()
}

/// The keys that "Back to factory settings" deletes: all but those of the base
/// point.
fn deleted_ids() -> Vec<KeyId> {
    let mut ids = screen_ids();
    ids.retain(|id| !BASE_POINT_IDS.contains(&id.value()));
    ids
}

/// A model that has read all four layers: RAM holds the fixture, the others hold
/// nothing (an empty answer).
pub(crate) fn loaded() -> (ConfigModel, TagIssuer) {
    loaded_with(|layer| {
        if layer == Layer::Ram {
            ram_fixture()
        } else {
            Vec::new()
        }
    })
}

/// The fixture of a rover: a write beyond power off takes nothing of a base with it.
fn rover_fixture() -> Vec<(KeyId, RawValue)> {
    let mode = (keys::TMODE_MODE.id, raw(&keys::TMODE_MODE, 0));
    ram_fixture()
        .into_iter()
        .map(|item| if item.0 == mode.0 { mode } else { item })
        .collect()
}

/// [`loaded`] with the fixture of a rover.
fn loaded_rover() -> (ConfigModel, TagIssuer) {
    loaded_with(|layer| {
        if layer == Layer::Ram {
            rover_fixture()
        } else {
            Vec::new()
        }
    })
}

/// A model whose four layers hold the fixture, so that BBR and Flash hold every key.
fn stored_all() -> (ConfigModel, TagIssuer) {
    loaded_with(|_| ram_fixture())
}

/// A model that has read the fixture with the time mode `mode`.
pub(crate) fn read_with_mode(mode: u64) -> ConfigModel {
    let key = keys::TMODE_MODE;
    let value = (key.id, raw(&key, mode));
    let items: Vec<_> = ram_fixture()
        .into_iter()
        .map(|item| if item.0 == key.id { value } else { item })
        .collect();
    let layers = |layer| {
        if layer == Layer::Ram {
            items.clone()
        } else {
            Vec::new()
        }
    };
    loaded_with(layers).0
}

/// A model that has read all four layers; `items` gives the values of each layer.
pub(crate) fn loaded_with(
    items: impl Fn(Layer) -> Vec<(KeyId, RawValue)>,
) -> (ConfigModel, TagIssuer) {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    let requests = model.press_read(&mut tags);
    for (tag, request) in requests {
        let Request::Read(read) = request else {
            panic!("a read is a poll");
        };
        let outcome = answer(read.layer, items(read.layer));
        let effect = model
            .on_report(&mut tags, &report(tag, outcome, false))
            .unwrap();
        assert!(effect.follow_up.is_empty());
    }
    (model, tags)
}

// ---- groups ----------------------------------------------------------------------

#[test]
fn every_key_of_the_screen_is_in_exactly_one_row() {
    let mut seen = Vec::new();
    for group in all_groups() {
        for row in group_rows(group) {
            seen.push(row.key.id);
            // A value of two parts has one row.
            let fine = keys::ALL
                .iter()
                .find(|key| key.name == format!("{}_HP", row.key.name));
            seen.extend(fine.map(|key| key.id));
        }
    }
    assert_eq!(seen.len(), 63);
    for id in screen_ids() {
        assert_eq!(seen.iter().filter(|seen| **seen == id).count(), 1, "{id:?}");
    }
    // Group sizes of the screen design: card 11, then 9, 4, 12, 8, 6, 6, 1.
    let sizes: Vec<usize> = all_groups().map(|g| group_rows(g).len()).collect();
    assert_eq!(sizes, [11, 9, 4, 12, 8, 6, 6, 1]);
}

/// The card and the groups below it.
fn all_groups() -> impl Iterator<Item = Group> {
    std::iter::once(Group::Receiver).chain(Group::LISTED)
}

// A stored base point stays in the receiver: the view reads it, and "Back to factory
// settings" does not delete it.
#[test]
fn the_screen_reads_every_key_and_the_reset_keeps_the_base_point() {
    let (mut model, mut tags) = stored_all();
    model.ask_defaults();
    model.set_defaults_layers(true, true);
    let deleted: Vec<Vec<KeyId>> = model
        .confirm_ok(&mut tags)
        .into_iter()
        .map(|(_, request)| match request {
            Request::User(UserRequest::Delete { keys, .. }) => keys,
            other => panic!("not a delete: {other:?}"),
        })
        .collect();
    assert_eq!(deleted, [deleted_ids(), deleted_ids()]);
    assert_eq!(deleted_ids().len(), 49);
}

#[test]
fn signals_have_their_own_group_in_the_order_of_their_constellations() {
    let names: Vec<&str> = group_rows(Group::Signals)
        .iter()
        .map(|row| row.key.name)
        .collect();
    assert_eq!(names[0], "CFG-SIGNAL-GPS_L1CA_ENA");
    assert_eq!(names[1], "CFG-SIGNAL-GPS_L2C_ENA");
    assert_eq!(names[11], "CFG-SIGNAL-SBAS_L1CA_ENA");
}

// ---- read ------------------------------------------------------------------------

#[test]
fn read_gives_four_polls_with_all_keys_of_the_screen_in_the_order_of_the_layers() {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    let requests = model.press_read(&mut tags);
    assert_eq!(requests.len(), 4);
    let all = screen_ids();
    let layers: Vec<u8> = requests
        .iter()
        .map(|(_, request)| match request {
            Request::Read(read) => {
                assert_eq!(read.keys, all);
                read.layer.value()
            }
            other => panic!("not a poll: {other:?}"),
        })
        .collect();
    // 3.10.25: RAM 0, BBR 1, Flash 2, Default 7.
    assert_eq!(layers, [0, 1, 2, 7]);
    assert_eq!(model.column(Layer::Ram), &Column::Waiting);
}

#[test]
fn a_list_of_70_keys_splits_into_64_and_6() {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    let many: Vec<KeyId> = (0..70).map(|n| KeyId::new(0x2091_0000 + n)).collect();
    let requests = model.start_column_read(&mut tags, Layer::Ram, &many);
    let sizes: Vec<usize> = requests
        .iter()
        .map(|(_, request)| match request {
            Request::Read(read) => read.keys.len(),
            other => panic!("not a poll: {other:?}"),
        })
        .collect();
    assert_eq!(sizes, [64, 6]);
    // The column is complete only after both answers.
    let first = report(requests[0].0, answer(Layer::Ram, vec![]), false);
    model.on_report(&mut tags, &first);
    assert_eq!(model.column(Layer::Ram), &Column::Waiting);
    let second = report(requests[1].0, answer(Layer::Ram, vec![]), false);
    model.on_report(&mut tags, &second);
    assert!(matches!(model.column(Layer::Ram), Column::Values { .. }));
}

#[test]
fn a_key_that_is_not_in_the_answer_is_not_set() {
    let (model, _) = loaded();
    // The fixture has every key in RAM, the other layers have none.
    let dynmodel = keys::NAVSPG_DYNMODEL;
    assert_eq!(model.cell_text(Layer::Ram, &dynmodel), "Car");
    assert_eq!(model.cell_text(Layer::Bbr, &dynmodel), "nothing stored");
    assert_eq!(model.cell_text(Layer::Default, &dynmodel), "nothing stored");
}

fn column_after(outcome: RequestOutcome, uncertain: bool) -> ConfigModel {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    let requests = model.press_read(&mut tags);
    model.on_report(&mut tags, &report(requests[1].0, outcome, uncertain));
    model
}

#[test]
fn a_rejected_or_unanswered_poll_shows_its_text() {
    let rejected = column_after(read_end(AckOutcome::Rejected), false);
    assert_eq!(
        rejected.cell_text(Layer::Bbr, &keys::RATE_MEAS),
        "cannot be read"
    );
    let silent = column_after(read_end(AckOutcome::NoAnswer), false);
    assert_eq!(silent.cell_text(Layer::Bbr, &keys::RATE_MEAS), "no answer");
    // ACK-ACK without an answer frame is "no answer" too.
    let no_frame = column_after(read_end(AckOutcome::Acked), false);
    assert_eq!(
        no_frame.cell_text(Layer::Bbr, &keys::RATE_MEAS),
        "no answer"
    );
    let not_sent = column_after(RequestOutcome::NotSent("gone".to_owned()), false);
    assert_eq!(
        not_sent.cell_text(Layer::Bbr, &keys::RATE_MEAS),
        "not sent: gone"
    );
}

#[test]
fn an_uncertain_answer_adds_the_clause_to_its_column() {
    let certain = column_after(answer(Layer::Bbr, vec![]), false);
    assert_eq!(certain.column_note(Layer::Bbr), None);
    let uncertain = column_after(answer(Layer::Bbr, vec![]), true);
    assert_eq!(uncertain.column_note(Layer::Bbr), Some(CLAUSE));
}

#[test]
fn a_report_of_another_tag_is_not_taken() {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    let stranger = tags.issue();
    assert!(
        model
            .on_report(
                &mut tags,
                &report(stranger, read_end(AckOutcome::Acked), false)
            )
            .is_none()
    );
}

// ---- edit ------------------------------------------------------------------------

#[test]
fn nothing_is_editable_before_a_ram_read() {
    let mut model = ConfigModel::new();
    for info in keys::ALL {
        assert!(!model.is_editable(info.id), "{}", info.name);
    }
    assert!(model.set_bool(keys::SIGNAL_GPS_ENA.id, false).is_err());
    assert!(model.set_number(keys::RATE_MEAS.id, 0.2).is_err());
    assert!(!model.has_ram_read());
}

#[test]
fn a_ram_read_makes_the_items_editable_except_the_three_that_never_are() {
    let (model, _) = loaded();
    let never = [
        keys::USBINPROT_UBX.id,
        keys::USBOUTPROT_UBX.id,
        keys::TMODE_MODE.id,
    ];
    for info in keys::ALL {
        if never.contains(&info.id) || info.id == keys::SIGNAL_GLO_L1_ENA.id {
            continue;
        }
        if info.id == keys::SIGNAL_GLO_L2_ENA.id {
            continue;
        }
        assert!(model.is_editable(info.id), "{}", info.name);
    }
    for id in never {
        assert!(!model.is_editable(id));
    }
}

#[test]
fn a_signal_is_editable_only_while_its_constellation_is_on() {
    let (mut model, _) = loaded();
    // GPS is on in RAM: its signals can be edited. GLONASS is off in RAM.
    assert!(model.is_editable(keys::SIGNAL_GPS_L1CA_ENA.id));
    assert!(!model.is_editable(keys::SIGNAL_GLO_L1_ENA.id));
    // Turning GPS off by an edit takes its signals away; turning GLONASS on gives
    // its signals.
    model.set_bool(keys::SIGNAL_GPS_ENA.id, false).unwrap();
    assert!(!model.is_editable(keys::SIGNAL_GPS_L1CA_ENA.id));
    model.set_bool(keys::SIGNAL_GLO_ENA.id, true).unwrap();
    assert!(model.is_editable(keys::SIGNAL_GLO_L1_ENA.id));
    assert!(model.is_editable(keys::SIGNAL_GLO_L2_ENA.id));
    // GPS is off now, but QZSS stays on: another constellation does not matter.
    assert!(model.is_editable(keys::SIGNAL_QZSS_L1CA_ENA.id));
}

#[test]
fn an_edit_of_a_signal_whose_constellation_went_off_is_not_written() {
    let (mut model, _) = loaded();
    model.set_bool(keys::SIGNAL_GPS_L1CA_ENA.id, false).unwrap();
    assert_eq!(model.changes().len(), 1);
    model.set_bool(keys::SIGNAL_GPS_ENA.id, false).unwrap();
    // The GPS_ENA change stays, the signal change is left out (6.9.23).
    let ids: Vec<KeyId> = model.changes().iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [keys::SIGNAL_GPS_ENA.id]);
}

#[test]
fn the_three_items_refuse_every_edit() {
    let (mut model, _) = loaded();
    assert!(model.set_bool(keys::USBINPROT_UBX.id, false).is_err());
    assert!(model.set_bool(keys::USBOUTPROT_UBX.id, false).is_err());
    assert!(model.set_named(keys::TMODE_MODE.id, 0).is_err());
    assert!(model.set_number(keys::TMODE_MODE.id, 0.0).is_err());
    assert!(model.changes().is_empty());
    assert!(model.refused(keys::USBINPROT_UBX.id).is_some());
}

// 6.9.18: CFG-RATE-MEAS minimum 25 (raw unit 1 ms, scale 0.001 s).
#[test]
fn the_measurement_period_has_a_lower_limit_of_25_ms() {
    let (mut model, _) = loaded();
    let id = keys::RATE_MEAS.id;
    assert!(model.set_number(id, 0.024).is_err());
    assert_eq!(
        model.refused(id),
        Some("At least 0.025 s: 40 measurements per second.")
    );
    assert_eq!(model.current_value(id), Some(raw(&keys::RATE_MEAS, 1000)));
    model.set_number(id, 0.025).unwrap();
    assert_eq!(model.current_value(id), Some(raw(&keys::RATE_MEAS, 25)));
    assert_eq!(model.refused(id), None);
}

// 6.9.18: CFG-RATE-NAV minimum 1, maximum 127.
#[test]
fn the_navigation_ratio_is_from_1_to_127() {
    let (mut model, _) = loaded();
    let id = keys::RATE_NAV.id;
    assert!(model.set_number(id, 0.0).is_err());
    assert!(model.set_number(id, 128.0).is_err());
    model.set_number(id, 1.0).unwrap();
    model.set_number(id, 127.0).unwrap();
    assert_eq!(model.current_value(id), Some(raw(&keys::RATE_NAV, 127)));
    assert!(model.set_number(id, 128.0).is_err());
    assert_eq!(
        model.current_value(id),
        Some(raw(&keys::RATE_NAV, 1)),
        "a refused value takes the edit away: the RAM value shows again"
    );
}

// Typing 200 into the navigation ratio takes 2, 20 and then refuses 200. The
// refusal must not leave the 20 for the next write.
#[test]
fn a_wrong_text_stays_and_blocks_the_write() {
    let (mut model, mut tags) = loaded();
    let id = keys::RATE_NAV.id;
    model.set_number_text(id, "2").unwrap();
    model.set_number_text(id, "20").unwrap();
    assert_eq!(model.changes(), vec![(id, raw(&keys::RATE_NAV, 20))]);
    assert!(model.set_number_text(id, "200").is_err());
    assert!(model.refused(id).is_some());
    assert_eq!(model.edit_text(&keys::RATE_NAV), "200", "the text stays");
    assert!(!model.edited.contains_key(&id), "the item has no edit");
    assert!(model.changes().is_empty());
    assert!(
        model.press_write(&mut tags).is_empty(),
        "Write builds no request"
    );
    // Another right edit does not let the write through.
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    assert!(model.press_write(&mut tags).is_empty());
    assert!(model.confirm().is_none());
    assert_eq!(model.note(), "Correct the wrong value first.");
    model.undo(keys::NAVSPG_DYNMODEL.id);
    // A text that is not a number does the same.
    model.set_number_text(id, "3").unwrap();
    assert!(model.set_number_text(id, "3x").is_err());
    assert!(model.changes().is_empty());
    // And a value of the type that cannot hold it.
    model.set_number(id, 4.0).unwrap();
    assert!(model.set_number(id, 70000.0).is_err());
    assert!(model.changes().is_empty());
}

#[test]
fn a_value_that_the_type_cannot_hold_is_refused() {
    let (mut model, _) = loaded();
    // CFG-NAVSPG-INFIL_MINCNO: the field takes 0 to 60 dBHz.
    let id = keys::NAVSPG_INFIL_MINCNO.id;
    assert!(model.set_number(id, 61.0).is_err());
    assert!(model.set_number(id, 60.0).is_ok());
    assert!(model.set_number_text(id, "abc").is_err());
    assert!(model.set_number_text(id, " 20 ").is_ok());
    assert_eq!(
        model.current_value(id),
        Some(raw(&keys::NAVSPG_INFIL_MINCNO, 20))
    );
}

#[test]
fn the_rates_show_the_positions_that_come() {
    let (mut model, _) = loaded();
    // 1000 ms and ratio 1 in the fixture: rate = 1 / (period * ratio), by hand.
    let text = |model: &ConfigModel| model.positions_text().unwrap();
    assert_eq!(text(&model), "= 1 position per second");
    model.set_number(keys::RATE_MEAS.id, 0.1).unwrap();
    assert_eq!(text(&model), "= 10 positions per second");
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    model.set_number(keys::RATE_NAV.id, 2.0).unwrap();
    assert_eq!(text(&model), "= 2.5 positions per second");
    model.set_number(keys::RATE_MEAS.id, 1.0).unwrap();
    model.set_number(keys::RATE_NAV.id, 5.0).unwrap();
    assert_eq!(text(&model), "= 1 position every 5 s");
}

#[test]
fn listed_values_show_their_words_and_other_values_are_not_listed() {
    let shown = |info: &KeyInfo, bits| config_text::plain(info, raw(info, bits));
    let dynmodel = keys::NAVSPG_DYNMODEL;
    assert_eq!(shown(&dynmodel, 4), "Car");
    assert_eq!(shown(&dynmodel, 2), "Not moving");
    assert_eq!(shown(&dynmodel, 1), "unknown value (1)");
    assert_eq!(
        config_text::plain(
            &keys::SIGNAL_GPS_ENA,
            keys::SIGNAL_GPS_ENA.raw_from_bool(true).unwrap()
        ),
        "On"
    );
    assert_eq!(shown(&keys::RATE_MEAS, 200), "5 per second");
    assert_eq!(shown(&keys::RATE_MEAS, 300), "0.3 s");
    assert_eq!(shown(&keys::NAVSPG_INFIL_MINCNO, 6), "6 dBHz");
    assert_eq!(shown(&keys::MSGOUT_UBX_NAV_PVT_USB, 7), "Every 7 positions");
    let (mut model, _) = loaded();
    assert!(model.set_named(keys::NAVSPG_DYNMODEL.id, 1).is_err());
    assert!(model.set_named(keys::NAVSPG_DYNMODEL.id, 2).is_ok());
}

// ---- write -----------------------------------------------------------------------

/// Edits DYNMODEL to 2 (STAT) and presses Write with the choices given.
fn write_dynmodel(bbr: bool, flash: bool) -> (ConfigModel, TagIssuer, Vec<(Tag, Request)>) {
    let (mut model, mut tags) = loaded_rover();
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.choose_bbr(bbr);
    model.choose_flash(flash);
    let requests = model.press_write(&mut tags);
    (model, tags, requests)
}

#[test]
fn nothing_changed_means_no_request() {
    let (mut model, mut tags) = loaded();
    assert!(model.press_write(&mut tags).is_empty());
    assert_eq!(model.note(), "No changes");
    // An edit back to the RAM value is no change.
    model.set_named(keys::NAVSPG_DYNMODEL.id, 4).unwrap();
    assert!(model.changes().is_empty());
    assert!(model.press_write(&mut tags).is_empty());
}

#[test]
fn only_changed_items_are_written_and_ram_is_always_part() {
    let (mut model, mut tags) = loaded();
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.set_named(keys::NAVSPG_FIXMODE.id, 3).unwrap(); // the RAM value
    model.set_bool(keys::SIGNAL_GPS_L2C_ENA.id, true).unwrap(); // the RAM value
    let requests = model.press_write(&mut tags);
    assert_eq!(requests.len(), 1);
    let expected = Request::User(UserRequest::Write {
        also_bbr: false,
        also_flash: false,
        items: vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 2))],
    });
    assert_eq!(requests[0].1, expected);
    // RAM only: layers byte 0x01 in the bytes of the frame.
    let bytes = request_frame(&requests[0].1).unwrap().to_bytes();
    assert_eq!(bytes, WRITE_RAM_DYNMODEL_BYTES);
}

#[test]
fn bbr_is_part_of_the_write_only_when_chosen_and_the_choice_is_off_after_it() {
    let (mut model, _tags, requests) = write_dynmodel(true, false);
    assert_eq!(requests.len(), 1);
    let bytes = request_frame(&requests[0].1).unwrap().to_bytes();
    assert_eq!(bytes, WRITE_RAM_BBR_DYNMODEL_BYTES);
    assert_eq!(model.chosen_layers(), (false, false));
    assert!(model.confirm().is_none());
    let _ = &mut model;
}

#[test]
fn a_flash_choice_builds_nothing_until_the_confirm() {
    let (mut model, mut tags, requests) = write_dynmodel(false, true);
    assert!(requests.is_empty());
    assert_eq!(model.chosen_layers(), (false, false));
    let dialog = model.dialog().unwrap();
    assert_eq!(dialog.title, "Write to the receiver?");
    assert_eq!(dialog.rows, [["Kind of movement", "Not moving", "was Car"]]);
    assert_eq!(dialog.ok, "Write");
    // Cancel: still nothing.
    model.confirm_cancel();
    assert!(model.confirm().is_none());
    assert!(model.confirm_ok(&mut tags).is_empty());
    // Press again and confirm: the write with the Flash bit.
    model.choose_flash(true);
    assert!(model.press_write(&mut tags).is_empty());
    let requests = model.confirm_ok(&mut tags);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].1,
        Request::User(UserRequest::Write {
            also_bbr: false,
            also_flash: true,
            items: vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 2))],
        })
    );
    assert!(model.confirm().is_none());
}

// Every way to reach Flash: the confirm builds exactly the request with the Flash
// bit, with the bytes of the document, and the choices are off after the button.
#[test]
fn the_confirm_of_a_flash_write_builds_exactly_ram_and_flash_or_ram_bbr_and_flash() {
    for (bbr, expected_bytes) in [
        (false, WRITE_RAM_FLASH_DYNMODEL_BYTES),
        (true, WRITE_RAM_BBR_FLASH_DYNMODEL_BYTES),
    ] {
        let (mut model, mut tags, requests) = write_dynmodel(bbr, true);
        assert!(requests.is_empty(), "the button builds nothing with Flash");
        assert_eq!(
            model.chosen_layers(),
            (false, false),
            "off after the button"
        );
        let built = model.confirm_ok(&mut tags);
        assert_eq!(built.len(), 1);
        assert_eq!(
            built[0].1,
            Request::User(UserRequest::Write {
                also_bbr: bbr,
                also_flash: true,
                items: vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 2))],
            })
        );
        assert_eq!(
            request_frame(&built[0].1).unwrap().to_bytes(),
            expected_bytes
        );
        assert_eq!(
            model.chosen_layers(),
            (false, false),
            "off after the confirm"
        );
        assert!(model.confirm().is_none());
    }
}

#[test]
fn two_items_of_different_sizes_go_out_in_one_frame_in_the_order_of_the_keys() {
    let (mut model, mut tags) = loaded();
    // Edited in the opposite order: the list still follows the key list.
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    let requests = model.press_write(&mut tags);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        request_frame(&requests[0].1).unwrap().to_bytes(),
        WRITE_RAM_TWO_ITEMS_BYTES
    );
}

#[test]
fn back_to_defaults_with_flash_builds_exactly_the_flash_delete_and_its_read() {
    let (mut model, mut tags) = stored_all();
    let all = deleted_ids();
    let read = screen_ids();
    model.ask_defaults();
    model.set_defaults_layers(false, true);
    let requests = model.confirm_ok(&mut tags);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].1,
        Request::User(UserRequest::Delete {
            bbr: false,
            flash: true,
            keys: all.clone()
        })
    );
    let bytes = request_frame(&requests[0].1).unwrap().to_bytes();
    assert_eq!(bytes[..10], DELETE_FLASH_HEAD);
    assert_eq!(bytes.len(), 6 + 200 + 2);
    let effect = model
        .on_report(
            &mut tags,
            &report(requests[0].0, RequestOutcome::Ack(AckOutcome::Acked), false),
        )
        .unwrap();
    assert_eq!(
        effect
            .follow_up
            .iter()
            .map(|(_, r)| r.clone())
            .collect::<Vec<_>>(),
        [Request::Read(ReadRequest {
            layer: Layer::Flash,
            keys: read
        })]
    );
}

#[test]
fn the_write_dialog_names_values_and_how_long_they_are_kept() {
    let kept = |keep| {
        let (mut model, mut tags) = loaded_rover();
        model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
        model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
        model.set_keep(keep);
        assert!(model.press_write(&mut tags).is_empty(), "{keep:?}");
        model.dialog().unwrap()
    };
    let for_good = kept(Keep::ForGood);
    assert_eq!(
        for_good.rows,
        [
            ["Measurement rate", "5 per second", "was 1 per second"],
            ["Kind of movement", "Not moving", "was Car"],
        ]
    );
    assert_eq!(
        for_good.lines,
        ["Kept: for good. After a restart the receiver starts with these values."]
    );
}

/// Reports the write with the tag as acknowledged (or as `outcome`) and returns the
/// read-backs that follow.
fn answer_write(
    model: &mut ConfigModel,
    tags: &mut TagIssuer,
    tag: Tag,
    outcome: AckOutcome,
    uncertain: bool,
) -> Vec<(Tag, Request)> {
    let report = report(tag, RequestOutcome::Ack(outcome), uncertain);
    model.on_report(tags, &report).unwrap().follow_up
}

fn status_of(model: &ConfigModel) -> ItemStatus {
    model.item_status(keys::NAVSPG_DYNMODEL.id).unwrap()
}

/// What the row of DYNMODEL says about its write.
fn state_text(model: &ConfigModel) -> String {
    status_of(model).text(&keys::NAVSPG_DYNMODEL)
}

#[test]
fn state_pending_at_the_queue() {
    let (model, _tags, _requests) = write_dynmodel(false, false);
    assert_eq!(status_of(&model).state, ItemState::Pending);
    assert_eq!(state_text(&model), "writing ...");
}

#[test]
fn state_acknowledged_then_one_read_back_per_written_layer() {
    let (mut model, mut tags, requests) = write_dynmodel(true, false);
    let reads = answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Acked,
        false,
    );
    assert_eq!(status_of(&model).state, ItemState::Acknowledged);
    let shown: Vec<(u8, Vec<KeyId>)> = reads
        .iter()
        .map(|(_, request)| match request {
            Request::Read(read) => (read.layer.value(), read.keys.clone()),
            other => panic!("not a poll: {other:?}"),
        })
        .collect();
    assert_eq!(
        shown,
        [
            (0, vec![keys::NAVSPG_DYNMODEL.id]),
            (1, vec![keys::NAVSPG_DYNMODEL.id])
        ]
    );
}

#[test]
fn state_confirmed_when_every_read_back_holds_the_value() {
    let (mut model, mut tags, requests) = write_dynmodel(true, false);
    let reads = answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Acked,
        false,
    );
    let written = vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 2))];
    model.on_report(
        &mut tags,
        &report(reads[0].0, answer(Layer::Ram, written.clone()), false),
    );
    assert_eq!(
        status_of(&model).state,
        ItemState::Acknowledged,
        "one layer is not enough"
    );
    model.on_report(
        &mut tags,
        &report(reads[1].0, answer(Layer::Bbr, written), false),
    );
    assert_eq!(status_of(&model).state, ItemState::Confirmed);
    assert_eq!(state_text(&model), "");
    // The RAM column follows the read-back.
    assert_eq!(
        model.cell_text(Layer::Ram, &keys::NAVSPG_DYNMODEL),
        "Not moving"
    );
    assert!(!model.busy());
}

#[test]
fn state_differs_names_the_layer_and_the_value_that_it_holds() {
    let (mut model, mut tags, requests) = write_dynmodel(true, false);
    let reads = answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Acked,
        false,
    );
    let written = vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 2))];
    model.on_report(
        &mut tags,
        &report(reads[0].0, answer(Layer::Ram, written), false),
    );
    let other = vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 6))];
    model.on_report(
        &mut tags,
        &report(reads[1].0, answer(Layer::Bbr, other), false),
    );
    assert_eq!(
        status_of(&model).state,
        ItemState::Differs {
            layer: Layer::Bbr,
            read: Some(raw(&keys::NAVSPG_DYNMODEL, 6))
        }
    );
    assert_eq!(
        state_text(&model),
        "The receiver kept Aircraft, gentle flight for after power off."
    );
}

#[test]
fn state_differs_with_not_set_when_the_key_is_missing_in_the_answer() {
    let (mut model, mut tags, requests) = write_dynmodel(false, false);
    let reads = answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Acked,
        false,
    );
    model.on_report(
        &mut tags,
        &report(reads[0].0, answer(Layer::Ram, vec![]), false),
    );
    assert_eq!(
        status_of(&model).state,
        ItemState::Differs {
            layer: Layer::Ram,
            read: None
        }
    );
}

#[test]
fn state_rejected_is_final_and_starts_no_read_back() {
    let (mut model, mut tags, requests) = write_dynmodel(true, false);
    let reads = answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Rejected,
        false,
    );
    assert!(reads.is_empty());
    assert_eq!(status_of(&model).state, ItemState::Rejected);
    assert_eq!(
        state_text(&model),
        "The receiver refused this. Nothing was written."
    );
    assert!(!model.busy());
}

#[test]
fn a_rejected_list_marks_every_item_of_the_list() {
    let (mut model, mut tags) = loaded();
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    let requests = model.press_write(&mut tags);
    assert_eq!(requests.len(), 1, "one list");
    answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Rejected,
        false,
    );
    for id in [keys::NAVSPG_DYNMODEL.id, keys::RATE_MEAS.id] {
        assert_eq!(model.item_status(id).unwrap().state, ItemState::Rejected);
    }
    // An item that was not in the write has no state.
    assert_eq!(model.item_status(keys::NAVSPG_FIXMODE.id), None);
}

#[test]
fn no_answer_runs_the_read_back_and_it_decides() {
    let (mut model, mut tags, requests) = write_dynmodel(false, false);
    let reads = answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::NoAnswer,
        false,
    );
    assert_eq!(reads.len(), 1);
    assert_eq!(status_of(&model).state, ItemState::NoAnswer);
    assert_eq!(state_text(&model), "writing ...");
    let written = vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 2))];
    model.on_report(
        &mut tags,
        &report(reads[0].0, answer(Layer::Ram, written), false),
    );
    let status = status_of(&model);
    assert_eq!(status.state, ItemState::Confirmed);
    assert_eq!(status.text(&keys::NAVSPG_DYNMODEL), "");
}

#[test]
fn an_uncertain_rejection_runs_the_read_back_and_adds_the_clause() {
    let (mut model, mut tags, requests) = write_dynmodel(false, false);
    let reads = answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Rejected,
        true,
    );
    assert_eq!(reads.len(), 1, "an uncertain rejection is not final");
    assert_eq!(status_of(&model).state, ItemState::Rejected);
    assert_eq!(
        state_text(&model),
        format!("The receiver refused this.{CLAUSE}")
    );
    let written = vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 2))];
    model.on_report(
        &mut tags,
        &report(reads[0].0, answer(Layer::Ram, written), false),
    );
    assert_eq!(status_of(&model).state, ItemState::Confirmed);
    assert_eq!(state_text(&model), CLAUSE);
}

#[test]
fn an_uncertain_ack_adds_the_clause() {
    let (mut model, mut tags, requests) = write_dynmodel(false, false);
    answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Acked,
        true,
    );
    assert_eq!(state_text(&model), format!("writing ...{CLAUSE}"));
}

#[test]
fn a_failed_read_back_keeps_the_answer_state_and_says_so() {
    for failure in [
        read_end(AckOutcome::Rejected),
        read_end(AckOutcome::NoAnswer),
        read_end(AckOutcome::Acked),
    ] {
        let (mut model, mut tags, requests) = write_dynmodel(false, false);
        let reads = answer_write(
            &mut model,
            &mut tags,
            requests[0].0,
            AckOutcome::Acked,
            false,
        );
        model.on_report(&mut tags, &report(reads[0].0, failure.clone(), false));
        let status = status_of(&model);
        assert_eq!(status.state, ItemState::Acknowledged, "{failure:?}");
        assert_eq!(
            status.text(&keys::NAVSPG_DYNMODEL),
            "Written, but not read back. Read again to see the value."
        );
    }
}

/// The text of a write or a delete that has no answer at the disconnect, by hand.
const INTERRUPTED: &str = "Connection ended. Read again to see the value.";

// A write or a delete may have been written already, so it never says "not
// sent" at a disconnect; a read, which changes nothing, does.
#[test]
fn a_disconnect_gives_not_sent_to_a_read_and_the_interrupted_text_to_a_write() {
    let (mut model, mut tags, _requests) = write_dynmodel(false, false);
    assert!(model.busy());
    model.on_disconnect(&mut tags);
    let status = status_of(&model);
    assert_eq!(status.state, ItemState::Interrupted);
    assert_eq!(status.text(&keys::NAVSPG_DYNMODEL), INTERRUPTED);
    assert!(!model.busy());
    // A column that was being read says so too.
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    model.press_read(&mut tags);
    model.on_disconnect(&mut tags);
    assert_eq!(
        model.cell_text(Layer::Flash, &keys::RATE_MEAS),
        "not sent: disconnected"
    );
}

// A write whose frame was written (Flash, after the OK) has no answer when the
// connection ends. Nothing says "not sent".
#[test]
fn a_write_that_was_written_and_has_no_answer_at_the_disconnect_says_so() {
    let (mut model, mut tags, _) = write_dynmodel(false, true);
    let built = model.confirm_ok(&mut tags);
    assert_eq!(built.len(), 1);
    model.on_disconnect(&mut tags);
    let text = state_text(&model);
    assert_eq!(text, INTERRUPTED);
    assert!(!text.contains("not sent"));
    // A write that was acknowledged keeps "acknowledged": its read-backs end as
    // not sent, which says "read-back failed".
    let (mut model, mut tags, requests) = write_dynmodel(true, false);
    answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Acked,
        false,
    );
    model.on_disconnect(&mut tags);
    let text = state_text(&model);
    assert_eq!(
        text,
        "Written, but not read back. Read again to see the value."
    );
    // A delete that has no answer: the note says the same.
    let (mut model, mut tags) = stored_all();
    model.ask_defaults();
    model.set_defaults_layers(false, true);
    model.confirm_ok(&mut tags);
    model.on_disconnect(&mut tags);
    assert_eq!(model.note(), INTERRUPTED_TEXT);
    assert!(!model.note().contains("not sent"));
    assert!(!model.busy());
}

// The write was acknowledged with certainty, the read-back report is not
// certain: the clause shows on the item and on the RAM column.
#[test]
fn an_uncertain_read_back_shows_the_clause_on_the_item_and_on_the_ram_column() {
    let (mut model, mut tags, requests) = write_dynmodel(true, false);
    let reads = answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Acked,
        false,
    );
    let written = vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 2))];
    assert_eq!(model.column_note(Layer::Ram), None);
    model.on_report(
        &mut tags,
        &report(reads[0].0, answer(Layer::Ram, written.clone()), true),
    );
    assert_eq!(model.column_note(Layer::Ram), Some(CLAUSE));
    // The BBR read-back is certain, yet the item rests on an uncertain report.
    model.on_report(
        &mut tags,
        &report(reads[1].0, answer(Layer::Bbr, written), false),
    );
    let status = status_of(&model);
    assert_eq!(status.state, ItemState::Confirmed);
    assert_eq!(status.text(&keys::NAVSPG_DYNMODEL), CLAUSE);
    // A certain read-back stays without the clause.
    let (mut model, mut tags, requests) = write_dynmodel(false, false);
    let reads = answer_write(
        &mut model,
        &mut tags,
        requests[0].0,
        AckOutcome::Acked,
        false,
    );
    let written = vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 2))];
    model.on_report(
        &mut tags,
        &report(reads[0].0, answer(Layer::Ram, written), false),
    );
    assert_eq!(state_text(&model), "");
    assert_eq!(model.column_note(Layer::Ram), None);
}

// The choices of BBR and Flash are off after every press of Write.
#[test]
fn the_choices_are_off_after_every_press_of_write_also_when_nothing_is_written() {
    let (mut model, mut tags) = loaded();
    model.choose_bbr(true);
    model.choose_flash(true);
    assert!(model.press_write(&mut tags).is_empty());
    assert_eq!(model.note(), "No changes");
    assert_eq!(model.chosen_layers(), (false, false));
    // A cancelled dialog turns them off too.
    let (mut model, _tags, _) = write_dynmodel(true, true);
    assert!(model.confirm().is_some());
    model.confirm_cancel();
    assert_eq!(model.chosen_layers(), (false, false));
    // And a press while a request is open.
    let (mut model, mut tags, _) = write_dynmodel(false, false);
    model.choose_bbr(true);
    assert!(model.press_write(&mut tags).is_empty());
    assert!(model.note().starts_with("Wait"));
    assert_eq!(model.chosen_layers(), (false, false));
}

#[test]
fn a_write_that_could_not_be_made_is_not_sent() {
    let (mut model, mut tags, requests) = write_dynmodel(false, false);
    let outcome = RequestOutcome::NotSent("more than 64 items".to_owned());
    let effect = model
        .on_report(&mut tags, &report(requests[0].0, outcome, false))
        .unwrap();
    assert!(effect.follow_up.is_empty());
    assert_eq!(
        state_text(&model),
        "Not sent: more than 64 items. Nothing was written."
    );
}

#[test]
fn a_new_write_waits_while_a_request_has_no_report() {
    let (mut model, mut tags, _requests) = write_dynmodel(false, false);
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    assert!(model.press_write(&mut tags).is_empty());
    assert!(model.note().starts_with("Wait"));
}

// ---- defaults and resets -----------------------------------------------------------

#[test]
fn back_to_defaults_with_no_layer_builds_nothing() {
    let (mut model, mut tags) = stored_all();
    model.ask_defaults();
    model.set_defaults_layers(false, false);
    assert!(!model.confirm_ready());
    assert!(model.confirm_ok(&mut tags).is_empty());
    assert!(model.confirm().is_some(), "the dialog stays open");
    assert!(model.dialog().unwrap().lines[0].starts_with("Choose what to delete."));
}

#[test]
fn back_to_defaults_builds_one_delete_per_layer_with_the_keys_of_the_screen_and_then_reads_it() {
    let (mut model, mut tags) = stored_all();
    let all = deleted_ids();
    model.ask_defaults();
    model.set_defaults_layers(true, false);
    let requests = model.confirm_ok(&mut tags);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].1,
        Request::User(UserRequest::Delete {
            bbr: true,
            flash: false,
            keys: all.clone()
        })
    );
    // The delete is acknowledged: a poll of that layer with all keys follows.
    let read = screen_ids();
    let effect = model
        .on_report(
            &mut tags,
            &report(requests[0].0, RequestOutcome::Ack(AckOutcome::Acked), false),
        )
        .unwrap();
    assert_eq!(effect.follow_up.len(), 1);
    assert_eq!(
        effect.follow_up[0].1,
        Request::Read(ReadRequest {
            layer: Layer::Bbr,
            keys: read
        })
    );
    assert!(model.restart_hint());
    assert!(model.note().contains("after a restart"));
    // The read shows every key as not set (3.10.24).
    model.on_report(
        &mut tags,
        &report(effect.follow_up[0].0, answer(Layer::Bbr, vec![]), false),
    );
    assert_eq!(
        model.cell_text(Layer::Bbr, &keys::RATE_MEAS),
        "nothing stored"
    );
}

#[test]
fn back_to_defaults_for_bbr_and_flash_builds_two_deletes() {
    let (mut model, mut tags) = stored_all();
    model.ask_defaults();
    model.set_defaults_layers(true, true);
    let requests = model.confirm_ok(&mut tags);
    let layers: Vec<(bool, bool)> = requests
        .iter()
        .map(|(_, request)| match request {
            Request::User(UserRequest::Delete { bbr, flash, keys }) => {
                assert_eq!(keys.len(), 49);
                (*bbr, *flash)
            }
            other => panic!("not a delete: {other:?}"),
        })
        .collect();
    assert_eq!(layers, [(true, false), (false, true)]);
}

#[test]
fn a_rejected_delete_starts_no_read_and_says_so() {
    let (mut model, mut tags) = stored_all();
    model.ask_defaults();
    model.set_defaults_layers(false, true);
    let requests = model.confirm_ok(&mut tags);
    let effect = model
        .on_report(
            &mut tags,
            &report(
                requests[0].0,
                RequestOutcome::Ack(AckOutcome::Rejected),
                false,
            ),
        )
        .unwrap();
    assert!(effect.follow_up.is_empty());
    assert_eq!(
        model.note(),
        "The receiver refused to delete the settings kept for good."
    );
    assert!(!model.restart_hint());
}

// A delete with no answer or with an uncertain rejection is read back; a delete
// that was not sent, or a certain rejection, is not.
#[test]
fn the_delete_notes_and_follow_ups_after_every_end() {
    let all = screen_ids();
    let ack = |outcome| RequestOutcome::Ack(outcome);
    let cases: Vec<(RequestOutcome, bool, String, bool)> = vec![
        (
            ack(AckOutcome::NoAnswer),
            false,
            "Deleting the settings kept by the backup battery: no answer from the receiver"
                .to_owned(),
            true,
        ),
        (
            RequestOutcome::NotSent("gone".to_owned()),
            false,
            "Deleting the settings kept by the backup battery was not sent: gone".to_owned(),
            false,
        ),
        (
            ack(AckOutcome::Rejected),
            true,
            format!(
                "The receiver refused to delete the settings kept by the backup battery.{CLAUSE}"
            ),
            true,
        ),
        (
            ack(AckOutcome::Rejected),
            false,
            "The receiver refused to delete the settings kept by the backup battery.".to_owned(),
            false,
        ),
        (
            ack(AckOutcome::Acked),
            true,
            format!(
                "Deleted the settings kept by the backup battery. The change acts after a restart.{CLAUSE}"
            ),
            true,
        ),
    ];
    for (outcome, uncertain, note, reads) in cases {
        let (mut model, mut tags) = stored_all();
        model.ask_defaults();
        model.set_defaults_layers(true, false);
        let requests = model.confirm_ok(&mut tags);
        let effect = model
            .on_report(
                &mut tags,
                &report(requests[0].0, outcome.clone(), uncertain),
            )
            .unwrap();
        assert_eq!(model.note(), note, "{outcome:?} {uncertain}");
        if reads {
            assert_eq!(
                effect
                    .follow_up
                    .iter()
                    .map(|(_, r)| r.clone())
                    .collect::<Vec<_>>(),
                vec![Request::Read(ReadRequest {
                    layer: Layer::Bbr,
                    keys: all.clone()
                })],
                "{outcome:?} {uncertain}"
            );
        } else {
            assert!(effect.follow_up.is_empty(), "{outcome:?} {uncertain}");
        }
    }
}

#[test]
fn the_delete_dialog_names_the_settings() {
    let (mut model, _) = stored_all();
    model.ask_defaults();
    model.set_defaults_layers(true, true);
    let dialog = model.dialog().unwrap();
    assert_eq!(dialog.title, "Back to factory settings?");
    assert_eq!(dialog.ok, "Delete 49 settings");
    assert_eq!(
        dialog.intro.as_deref(),
        Some("Values after the next restart:")
    );
    assert_eq!(dialog.rows.len(), 49);
    assert_eq!(
        dialog.rows[0],
        ["Measurement rate", "1 per second", "now 1 per second"]
    );
    assert_eq!(
        dialog.lines,
        ["The stored base point stays in the receiver. Deleted settings cannot be brought back."]
    );
}

#[test]
fn a_reset_is_built_only_by_the_confirm_and_has_the_hand_written_bytes() {
    for (kind, bytes) in RESET_BYTES {
        let (mut model, mut tags) = loaded();
        model.ask_reset(kind);
        assert_eq!(model.confirm(), Some(&Confirm::Reset(kind)));
        let requests = model.confirm_ok(&mut tags);
        assert_eq!(requests.len(), 1, "{kind:?}");
        assert_eq!(requests[0].1, Request::User(UserRequest::Reset(kind)));
        assert_eq!(request_frame(&requests[0].1).unwrap().to_bytes(), bytes);
        // A second OK builds nothing: the dialog is closed.
        assert!(model.confirm_ok(&mut tags).is_empty());
        // The report `Sent` ends it.
        let effect = model
            .on_report(
                &mut tags,
                &report(requests[0].0, RequestOutcome::Sent, false),
            )
            .unwrap();
        assert!(effect.follow_up.is_empty());
        assert!(model.note().ends_with("was sent"), "{}", model.note());
    }
}

#[test]
fn a_cancelled_reset_builds_nothing() {
    let (mut model, mut tags) = loaded();
    model.ask_reset(ResetKind::Cold);
    model.confirm_cancel();
    assert!(model.confirm_ok(&mut tags).is_empty());
}

#[test]
fn the_reset_dialogs_say_what_happens() {
    let dialog = |kind| {
        let (mut model, _) = loaded();
        model.ask_reset(kind);
        let dialog = model.dialog().unwrap();
        (dialog.title, dialog.ok)
    };
    for (kind, title, ok) in [
        (ResetKind::Restart, "Restart the receiver?", "Restart"),
        (
            ResetKind::Hot,
            "Start again and keep all data?",
            "Start again",
        ),
        (
            ResetKind::Warm,
            "Start again and forget the orbits?",
            "Start again",
        ),
        (
            ResetKind::Cold,
            "Start again and forget all?",
            "Start again",
        ),
    ] {
        assert_eq!(dialog(kind), (title.to_owned(), ok.to_owned()), "{kind:?}");
    }
}

// ---- presets ---------------------------------------------------------------------

fn preset_edits(model: &ConfigModel) -> Vec<(KeyId, RawValue)> {
    keys::ALL
        .iter()
        .filter_map(|info| Some((info.id, *model.edited.get(&info.id)?)))
        .collect()
}

fn one(info: &KeyInfo) -> (KeyId, RawValue) {
    (info.id, raw(info, 1))
}

#[test]
fn a_preset_is_not_active_before_a_ram_read() {
    let mut model = ConfigModel::new();
    for preset in Preset::ALL {
        assert!(!model.preset_active(preset));
        assert_eq!(
            model.inactive_reason(preset),
            Some("Press Read again first: a preset needs the values of the receiver.")
        );
        assert_eq!(model.apply_preset(preset), 0);
    }
    assert!(preset_edits(&model).is_empty());
}

#[test]
fn p1_sets_the_six_gui_messages() {
    let (mut model, _) = loaded();
    assert_eq!(model.apply_preset(Preset::GuiMessages), 6);
    // CFG-MSGOUT-UBX_NAV_PVT_USB, _NAV_HPPOSLLH_USB, _NAV_DOP_USB, _NAV_SAT_USB,
    // _NAV_SIG_USB, _MON_RF_USB, each 1 (6.9.11).
    let expected = vec![
        one(&keys::MSGOUT_UBX_NAV_PVT_USB),
        one(&keys::MSGOUT_UBX_NAV_HPPOSLLH_USB),
        one(&keys::MSGOUT_UBX_NAV_DOP_USB),
        one(&keys::MSGOUT_UBX_NAV_SAT_USB),
        one(&keys::MSGOUT_UBX_NAV_SIG_USB),
        one(&keys::MSGOUT_UBX_MON_RF_USB),
    ];
    assert_eq!(preset_edits(&model), expected);
}

#[test]
fn p2_sets_the_two_raw_messages() {
    let (mut model, _) = loaded();
    assert_eq!(model.apply_preset(Preset::RawForRecording), 2);
    let expected = vec![
        one(&keys::MSGOUT_UBX_RXM_SFRBX_USB),
        one(&keys::MSGOUT_UBX_RXM_RAWX_USB),
    ];
    let mut edits = preset_edits(&model);
    let mut expected_sorted = expected;
    edits.sort_by_key(|(id, _)| id.value());
    expected_sorted.sort_by_key(|(id, _)| id.value());
    assert_eq!(edits, expected_sorted);
}

#[test]
fn p3_turns_nmea_off_on_usb() {
    let (mut model, _) = loaded();
    assert_eq!(model.apply_preset(Preset::NoNmeaOnUsb), 1);
    assert_eq!(
        preset_edits(&model),
        vec![(keys::USBOUTPROT_NMEA.id, raw(&keys::USBOUTPROT_NMEA, 0))]
    );
}

#[test]
fn p4_is_inactive_without_the_connect_read_and_uses_its_values() {
    let (mut model, mut tags) = loaded();
    assert!(!model.preset_active(Preset::MessagesBeforeConnect));
    assert_eq!(model.apply_preset(Preset::MessagesBeforeConnect), 0);
    // The read at connect: eight values, the first of the GUI set is 5, the RAWX is 7.
    let eight: Vec<KeyInfo> = GUI_MESSAGE_ITEMS
        .iter()
        .chain(RAW_MESSAGE_ITEMS.iter())
        .copied()
        .collect();
    let tag = tags.issue();
    model.expect_connect_read(tag, eight.iter().map(|i| i.id).collect());
    let items: Vec<(KeyId, RawValue)> = eight
        .iter()
        .enumerate()
        .map(|(n, info)| (info.id, raw(info, n as u64 + 3)))
        .collect();
    model.on_report(
        &mut tags,
        &report(tag, answer(Layer::Ram, items.clone()), false),
    );
    assert!(model.preset_active(Preset::MessagesBeforeConnect));
    assert_eq!(model.apply_preset(Preset::MessagesBeforeConnect), 8);
    assert_eq!(preset_edits(&model).len(), 8);
    for (id, value) in items {
        assert_eq!(model.edited.get(&id), Some(&value));
    }
}

#[test]
fn p4_stays_inactive_when_the_connect_read_failed_or_lacks_a_key() {
    for outcome in [
        read_end(AckOutcome::NoAnswer),
        read_end(AckOutcome::Rejected),
        answer(Layer::Ram, vec![one(&keys::MSGOUT_UBX_NAV_PVT_USB)]),
    ] {
        let (mut model, mut tags) = loaded();
        let tag = tags.issue();
        let eight: Vec<KeyId> = GUI_MESSAGE_ITEMS
            .iter()
            .chain(RAW_MESSAGE_ITEMS.iter())
            .map(|info| info.id)
            .collect();
        model.expect_connect_read(tag, eight);
        model.on_report(&mut tags, &report(tag, outcome, false));
        assert!(!model.preset_active(Preset::MessagesBeforeConnect));
        assert_eq!(
            model.inactive_reason(Preset::MessagesBeforeConnect),
            Some(
                "The read at connect did not give all eight message outputs, so their old values are not known."
            )
        );
        // The other presets are not touched by it.
        assert_eq!(model.inactive_reason(Preset::GuiMessages), None);
    }
}

#[test]
fn the_switch_sets_the_time_mode_to_disabled_although_no_edit_can() {
    let (mut model, _) = loaded();
    assert!(!model.is_editable(keys::TMODE_MODE.id));
    model.set_mode(0);
    assert_eq!(
        preset_edits(&model),
        vec![(keys::TMODE_MODE.id, raw(&keys::TMODE_MODE, 0))]
    );
    assert_eq!(
        model.changes(),
        vec![(keys::TMODE_MODE.id, raw(&keys::TMODE_MODE, 0))]
    );
}

#[test]
fn a_preset_sets_only_editable_items() {
    // RAM holds nothing for the message outputs: P1 sets none of them.
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    for (tag, request) in model.press_read(&mut tags) {
        let Request::Read(read) = request else {
            panic!("poll")
        };
        let items = if read.layer == Layer::Ram {
            ram_fixture()
                .into_iter()
                .filter(|(id, _)| {
                    config_text::entry_of(*id).is_none_or(|row| row.group != Group::Messages)
                })
                .collect()
        } else {
            Vec::new()
        };
        model.on_report(&mut tags, &report(tag, answer(read.layer, items), false));
    }
    assert!(model.has_ram_read());
    assert_eq!(model.apply_preset(Preset::GuiMessages), 0);
    assert!(preset_edits(&model).is_empty());
}

#[test]
fn a_switch_then_write_sends_the_time_mode_bytes() {
    let (mut model, mut tags) = loaded();
    model.set_mode(0);
    assert!(
        model.press_write(&mut tags).is_empty(),
        "a change of the receiver type asks first"
    );
    let requests = model.confirm_ok(&mut tags);
    assert_eq!(requests.len(), 1);
    assert_eq!(
        request_frame(&requests[0].1).unwrap().to_bytes(),
        WRITE_RAM_TMODE_BYTES
    );
}

// ---- S4 --------------------------------------------------------------------------

fn is_user(request: &Request) -> bool {
    matches!(request, Request::User(_))
}

// The model builds a request of a user action only for the button Write (RAM and
// BBR) and the OK of a dialog. Every other path gives polls only: a report of any
// kind, and the end of the connection, for every kind of open job.

/// The kinds of open jobs that the test opens, in the order of `open_job`.
const S4_KINDS: [&str; 7] = [
    "column read",
    "write",
    "read-back",
    "delete",
    "read after a delete",
    "reset",
    "connect read",
];

/// The user requests that the buttons of each kind build while the job is opened:
/// the Write button, the OK of the defaults dialog (two layers) and the OK of the
/// reset dialog.
const S4_USER_REQUESTS: [usize; 7] = [0, 1, 1, 2, 2, 1, 0];

/// The nine ends of a request that a report can carry.
fn all_outcomes() -> [RequestOutcome; 9] {
    [
        RequestOutcome::Sent,
        RequestOutcome::Ack(AckOutcome::Acked),
        RequestOutcome::Ack(AckOutcome::Rejected),
        RequestOutcome::Ack(AckOutcome::NoAnswer),
        read_end(AckOutcome::Acked),
        read_end(AckOutcome::Rejected),
        read_end(AckOutcome::NoAnswer),
        RequestOutcome::NotSent("x".to_owned()),
        answer(Layer::Ram, ram_fixture()),
    ]
}

/// A model with a job of the kind `kind` open, every request built to open it, and
/// the tags that have no report yet.
fn open_job(kind: usize) -> (ConfigModel, TagIssuer, Vec<(Tag, Request)>, Vec<Tag>) {
    let (mut model, mut tags) = if matches!(kind, 3 | 4) {
        stored_all()
    } else {
        loaded()
    };
    let mut built: Vec<(Tag, Request)>;
    let mut open: Vec<Tag>;
    match kind {
        0 => {
            built = model.press_read(&mut tags);
            open = built.iter().map(|(tag, _)| *tag).collect();
        }
        1 | 2 => {
            model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
            built = model.press_write(&mut tags);
            open = vec![built[0].0];
            if kind == 2 {
                let reads = answer_write(&mut model, &mut tags, open[0], AckOutcome::Acked, false);
                open = reads.iter().map(|(tag, _)| *tag).collect();
                built.extend(reads);
            }
        }
        3 | 4 => {
            model.ask_defaults();
            model.set_defaults_layers(true, true);
            built = model.confirm_ok(&mut tags);
            open = built.iter().map(|(tag, _)| *tag).collect();
            if kind == 4 {
                let mut reads = Vec::new();
                for tag in open {
                    let ack = report(tag, RequestOutcome::Ack(AckOutcome::Acked), false);
                    reads.extend(model.on_report(&mut tags, &ack).unwrap().follow_up);
                }
                open = reads.iter().map(|(tag, _)| *tag).collect();
                built.extend(reads);
            }
        }
        5 => {
            model.ask_reset(ResetKind::Restart);
            built = model.confirm_ok(&mut tags);
            open = vec![built[0].0];
        }
        _ => {
            let tag = tags.issue();
            let eight: Vec<KeyId> = GUI_MESSAGE_ITEMS
                .iter()
                .chain(RAW_MESSAGE_ITEMS.iter())
                .map(|info| info.id)
                .collect();
            model.expect_connect_read(tag, eight);
            built = Vec::new();
            open = vec![tag];
        }
    }
    (model, tags, built, open)
}

/// Gives every tag a report of `outcome` and returns the requests that follow, as
/// pairs of tag and request.
fn feed(
    model: &mut ConfigModel,
    tags: &mut TagIssuer,
    open: &[Tag],
    outcome: &RequestOutcome,
    uncertain: bool,
    fed: &mut usize,
) -> Vec<(Tag, Request)> {
    let mut follow_up = Vec::new();
    for tag in open {
        *fed += 1;
        let effect = model
            .on_report(tags, &report(*tag, outcome.clone(), uncertain))
            .expect("the tag is open");
        follow_up.extend(effect.follow_up);
    }
    follow_up
}

#[test]
fn s4_nothing_builds_a_user_request_except_the_write_button_and_the_confirm() {
    let outcomes = all_outcomes();
    assert_eq!(outcomes.len(), 9);
    let mut fed = 0;
    for (kind, name) in S4_KINDS.iter().enumerate() {
        // The setup: only the buttons build a user request, as many as expected.
        let (_, _, built, open) = open_job(kind);
        let users = built.iter().filter(|(_, request)| is_user(request)).count();
        assert_eq!(users, S4_USER_REQUESTS[kind], "setup of {name}");
        assert!(!open.is_empty(), "{name}");
        // The full product: two reports in a row, each of the 9 ends with
        // `uncertain` true and false. The follow-ups of each are polls only.
        for first in &outcomes {
            for first_uncertain in [false, true] {
                for second in &outcomes {
                    for second_uncertain in [false, true] {
                        let (mut model, mut tags, _, open) = open_job(kind);
                        let step1 = feed(
                            &mut model,
                            &mut tags,
                            &open,
                            first,
                            first_uncertain,
                            &mut fed,
                        );
                        let again: Vec<Tag> = step1.iter().map(|(tag, _)| *tag).collect();
                        let step2 = feed(
                            &mut model,
                            &mut tags,
                            &again,
                            second,
                            second_uncertain,
                            &mut fed,
                        );
                        for (_, request) in step1.iter().chain(step2.iter()) {
                            assert!(
                                matches!(request, Request::Read(_)),
                                "{name}: {first:?} {first_uncertain} then {second:?}: {request:?}"
                            );
                        }
                    }
                }
            }
        }
        // The end of the connection with the job open builds nothing and leaves no
        // job open.
        let (mut model, mut tags, _, _) = open_job(kind);
        model.on_disconnect(&mut tags);
        assert!(!model.busy(), "{name}");
    }
    // 7 kinds, 18 first reports, and the second reports of the follow-ups. The
    // count proves that the loops ran.
    assert!(fed >= S4_KINDS.len() * 18, "{fed}");
}

#[test]
fn s4_a_disconnect_with_jobs_of_every_kind_open_builds_nothing() {
    // The buttons do not allow a write and a delete together, so three models hold
    // the kinds that can be open at one time.
    let (mut model, mut tags) = loaded_rover();
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    let mut built = model.press_write(&mut tags);
    model.ask_reset(ResetKind::Hot);
    built.extend(model.confirm_ok(&mut tags));
    built.extend(model.press_read(&mut tags));
    let connect = tags.issue();
    model.expect_connect_read(connect, vec![keys::MSGOUT_UBX_NAV_PVT_USB.id]);
    assert_eq!(built.iter().filter(|(_, r)| is_user(r)).count(), 2);
    model.on_disconnect(&mut tags);
    assert!(!model.busy());
    assert_eq!(status_of(&model).state, ItemState::Interrupted);

    let (mut model, mut tags) = stored_all();
    model.ask_defaults();
    model.set_defaults_layers(true, true);
    let deletes = model.confirm_ok(&mut tags);
    assert_eq!(deletes.len(), 2);
    let _ = model.press_read(&mut tags);
    model.on_disconnect(&mut tags);
    assert!(!model.busy());
    assert_eq!(
        model.note(),
        "Connection ended. Read again to see the values."
    );

    // Read-backs and a reset open at the same time.
    let (mut model, mut tags) = loaded_rover();
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.choose_bbr(true);
    let write = model.press_write(&mut tags);
    let reads = answer_write(&mut model, &mut tags, write[0].0, AckOutcome::Acked, false);
    assert_eq!(reads.len(), 2);
    model.on_disconnect(&mut tags);
    assert!(!model.busy());
    let status = status_of(&model);
    assert_eq!(status.state, ItemState::Acknowledged);
    assert!(!status.text(&keys::NAVSPG_DYNMODEL).contains("not sent"));
}

// Edits and presets return counts and results, never a request. The dialogs open
// and are cancelled without a request.
#[test]
fn s4_edits_presets_and_dialogs_build_no_request() {
    let (mut model, mut tags) = loaded();
    for preset in Preset::ALL {
        model.apply_preset(preset);
    }
    for info in keys::ALL {
        let _ = model.set_bool(info.id, true);
        let _ = model.set_named(info.id, 1);
        let _ = model.set_number(info.id, 3.0);
    }
    model.ask_defaults();
    model.set_defaults_layers(true, true);
    model.ask_reset(ResetKind::Restart);
    model.confirm_cancel();
    assert!(model.confirm().is_none());
    assert!(!model.busy(), "nothing was built, so no job is open");
    assert!(model.confirm_ok(&mut tags).is_empty());
}

#[test]
fn the_reading_note_ends_with_the_last_layer() {
    let ends = [
        answer(Layer::Ram, ram_fixture()),
        read_end(AckOutcome::Rejected),
        read_end(AckOutcome::NoAnswer),
    ];
    for end in ends {
        let mut model = ConfigModel::new();
        let mut tags = TagIssuer::default();
        let requests = model.press_read(&mut tags);
        assert_eq!(requests.len(), 4);
        // A refused poll of RAM is followed by more polls.
        let mut queue = std::collections::VecDeque::from(requests);
        while let Some((tag, _)) = queue.pop_front() {
            assert_eq!(model.note(), "Reading the settings");
            let effect = model.on_report(&mut tags, &report(tag, end.clone(), false));
            queue.extend(effect.expect("the tag is open").follow_up);
        }
        assert_eq!(model.note(), "", "{end:?}");
    }
}

#[test]
fn a_disconnect_ends_the_reading_note() {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    model.press_read(&mut tags);
    model.on_disconnect(&mut tags);
    assert_eq!(model.note(), "");
}

/// Answers the requests and those that follow: each write with `write`, each poll with
/// the value `read_back` or, for `None`, with no answer. Before each answer the note
/// says that the write is under way.
fn drain(
    model: &mut ConfigModel,
    tags: &mut TagIssuer,
    requests: Vec<(Tag, Request)>,
    write: &RequestOutcome,
    read_back: Option<u64>,
) {
    let mut queue = std::collections::VecDeque::from(requests);
    while let Some((tag, request)) = queue.pop_front() {
        assert!(model.note().starts_with("Writing 1 setting"), "{request:?}");
        let outcome = match (&request, read_back) {
            (Request::Read(read), Some(value)) => {
                let value = raw(&keys::NAVSPG_DYNMODEL, value);
                answer(read.layer, vec![(keys::NAVSPG_DYNMODEL.id, value)])
            }
            (Request::Read(_), None) => read_end(AckOutcome::NoAnswer),
            _ => write.clone(),
        };
        let effect = model.on_report(tags, &report(tag, outcome, false));
        queue.extend(effect.expect("the tag is open").follow_up);
    }
}

#[test]
fn the_writing_note_ends_with_the_last_report() {
    let acked = RequestOutcome::Ack(AckOutcome::Acked);
    let ends = [
        ("written and read back", acked.clone(), Some(2)),
        ("another value kept", acked.clone(), Some(4)),
        ("no read back", acked, None),
        (
            "refused",
            RequestOutcome::Ack(AckOutcome::Rejected),
            Some(4),
        ),
        ("no answer", RequestOutcome::Ack(AckOutcome::NoAnswer), None),
        (
            "not sent",
            RequestOutcome::NotSent("closed".to_owned()),
            None,
        ),
    ];
    for (name, write, read_back) in ends {
        let (mut model, mut tags, requests) = write_dynmodel(false, false);
        drain(&mut model, &mut tags, requests, &write, read_back);
        assert!(!model.busy(), "{name}");
        assert_eq!(model.note(), "", "{name}");
    }
}

#[test]
fn a_disconnect_ends_the_writing_note() {
    let (mut model, mut tags, _requests) = write_dynmodel(false, false);
    model.on_disconnect(&mut tags);
    assert_eq!(model.note(), "", "during the write");
    let (mut model, mut tags, requests) = write_dynmodel(false, false);
    let tag = requests[0].0;
    answer_write(&mut model, &mut tags, tag, AckOutcome::Acked, false);
    model.on_disconnect(&mut tags);
    assert_eq!(model.note(), "", "during the read back");
}

#[test]
fn the_end_of_a_write_keeps_a_newer_note() {
    let (mut model, mut tags, requests) = write_dynmodel(false, false);
    assert!(model.press_write(&mut tags).is_empty());
    let note = model.note().to_owned();
    assert!(note.starts_with("Wait"), "{note}");
    let outcome = RequestOutcome::Ack(AckOutcome::NoAnswer);
    let effect = model.on_report(&mut tags, &report(requests[0].0, outcome, false));
    for (tag, _) in effect.expect("the tag is open").follow_up {
        let outcome = read_end(AckOutcome::NoAnswer);
        model.on_report(&mut tags, &report(tag, outcome, false));
    }
    assert!(!model.busy());
    assert_eq!(model.note(), note);
}

#[test]
fn the_end_of_a_read_keeps_a_newer_note() {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    let requests = model.press_read(&mut tags);
    let (ram, others) = requests.split_first().unwrap();
    let outcome = answer(Layer::Ram, ram_fixture());
    model.on_report(&mut tags, &report(ram.0, outcome, false));
    model.apply_preset(Preset::RawForRecording);
    let note = model.note().to_owned();
    assert!(note.starts_with("Raw data for recording: "), "{note}");
    for (tag, _) in others {
        let outcome = read_end(AckOutcome::Rejected);
        model.on_report(&mut tags, &report(*tag, outcome, false));
    }
    assert_eq!(model.note(), note);
}

#[test]
fn a_comma_is_refused_with_its_own_text() {
    let (mut model, _) = loaded();
    let id = keys::RATE_MEAS.id;
    let refused = model.set_number_text(id, "1,000");
    assert_eq!(refused, Err("Use a point, not a comma.".to_owned()));
    assert!(model.changes().is_empty());
    assert_eq!(model.edit_text(&keys::RATE_MEAS), "1,000");
}

#[test]
fn undo_brings_back_the_read_value_and_the_text() {
    let (mut model, _) = loaded();
    let id = keys::RATE_MEAS.id;
    model.set_number_text(id, "0.2").unwrap();
    assert!(model.set_number_text(id, "0.2x").is_err());
    model.undo(id);
    assert_eq!(model.current_value(id), Some(raw(&keys::RATE_MEAS, 1000)));
    assert_eq!(model.edit_text(&keys::RATE_MEAS), "1");
    assert_eq!(model.refused(id), None);
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.set_number_text(id, "x").unwrap_err();
    model.undo_all();
    assert!(model.changes().is_empty());
    assert_eq!(model.wrong_count(), 0);
}

// What the receiver has after power off: the backup battery, else Flash, else the
// factory value (UBX-18010802 R12, 3.1.1, the order of the layers).
#[test]
fn the_value_after_power_off_follows_bbr_then_flash_then_factory() {
    let dynmodel = keys::NAVSPG_DYNMODEL;
    for case in 0_u8..8 {
        let [bbr, flash, factory] = [case & 4 != 0, case & 2 != 0, case & 1 != 0];
        let (model, _) = loaded_with(|layer| {
            let (there, bits) = match layer {
                Layer::Bbr => (bbr, 2),
                Layer::Flash => (flash, 3),
                Layer::Default => (factory, 5),
                _ => (true, 4),
            };
            if there {
                vec![(dynmodel.id, raw(&dynmodel, bits))]
            } else {
                Vec::new()
            }
        });
        let expected = match (bbr, flash, factory) {
            (true, _, _) => Some(2),
            (false, true, _) => Some(3),
            (false, false, true) => Some(5),
            (false, false, false) => None,
        };
        assert_eq!(
            model.after_power_off(dynmodel.id),
            expected.map(|bits| raw(&dynmodel, bits)),
            "bbr {bbr}, flash {flash}, factory {factory}"
        );
    }
}

/// A model whose poll of BBR was rejected.
fn without_bbr() -> (ConfigModel, TagIssuer) {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    for (tag, request) in model.press_read(&mut tags) {
        let Request::Read(read) = request else {
            panic!("a read is a poll");
        };
        let outcome = match read.layer {
            Layer::Bbr => read_end(AckOutcome::Rejected),
            Layer::Ram => answer(read.layer, rover_fixture()),
            _ => answer(read.layer, Vec::new()),
        };
        model.on_report(&mut tags, &report(tag, outcome, false));
    }
    (model, tags)
}

#[test]
fn a_refused_bbr_column_is_left_out_and_named() {
    let (model, _) = without_bbr();
    let dynmodel = keys::NAVSPG_DYNMODEL;
    assert_eq!(model.after_power_off(dynmodel.id), None);
    assert_eq!(model.cell_text(Layer::Bbr, &dynmodel), "cannot be read");
    assert!(!model.bbr_readable());
}

#[test]
fn for_good_writes_ram_bbr_and_flash() {
    let (mut model, mut tags) = loaded_rover();
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.set_keep(Keep::ForGood);
    assert!(model.press_write(&mut tags).is_empty());
    let requests = model.confirm_ok(&mut tags);
    let bytes = request_frame(&requests[0].1).unwrap().to_bytes();
    assert_eq!(bytes, WRITE_RAM_BBR_FLASH_DYNMODEL_BYTES);
}

#[test]
fn for_good_without_a_readable_bbr_writes_ram_and_flash_and_says_so() {
    let (mut model, mut tags) = without_bbr();
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.set_keep(Keep::Battery);
    assert_eq!(model.keep(), Keep::PowerOff, "the choice is off");
    model.set_keep(Keep::ForGood);
    assert!(model.press_write(&mut tags).is_empty());
    let lines = model.dialog().unwrap().lines;
    assert_eq!(
        lines[1],
        "The receiver does not show the values of its backup battery. An older value there would win after a restart."
    );
    let requests = model.confirm_ok(&mut tags);
    let bytes = request_frame(&requests[0].1).unwrap().to_bytes();
    assert_eq!(bytes, WRITE_RAM_FLASH_DYNMODEL_BYTES);
}

#[test]
fn the_keep_choice_is_back_to_until_power_off_when_a_write_goes_out() {
    for keep in [Keep::PowerOff, Keep::Battery, Keep::ForGood] {
        let (mut model, mut tags) = loaded_rover();
        model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
        model.set_keep(keep);
        let mut sent = model.press_write(&mut tags);
        if keep == Keep::ForGood {
            assert!(sent.is_empty());
            assert_eq!(model.keep(), keep, "the dialog is open");
            sent = model.confirm_ok(&mut tags);
        }
        assert!(!sent.is_empty(), "{keep:?}");
        assert_eq!(model.keep(), Keep::PowerOff, "{keep:?}");
        assert_eq!(model.chosen_layers(), (false, false), "{keep:?}");
    }
}

#[test]
fn cancel_keeps_the_keep_choice() {
    let (mut model, mut tags) = loaded_rover();
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.set_keep(Keep::ForGood);
    assert!(model.press_write(&mut tags).is_empty());
    model.confirm_cancel();
    assert_eq!(model.keep(), Keep::ForGood);
    assert!(model.press_write(&mut tags).is_empty());
    let requests = model.confirm_ok(&mut tags);
    let bytes = request_frame(&requests[0].1).unwrap().to_bytes();
    assert_eq!(bytes, WRITE_RAM_BBR_FLASH_DYNMODEL_BYTES);
}

#[test]
fn a_press_that_writes_nothing_keeps_the_keep_choice() {
    let (mut model, mut tags) = loaded();
    model.set_keep(Keep::Battery);
    assert!(model.press_write(&mut tags).is_empty());
    assert_eq!(model.keep(), Keep::Battery);
}

#[test]
fn a_change_of_the_receiver_type_asks_first_also_until_power_off() {
    let (mut model, mut tags) = loaded();
    model.set_mode(0);
    assert!(model.press_write(&mut tags).is_empty());
    let dialog = model.dialog().unwrap();
    assert_eq!(dialog.title, "Change from base to rover?");
    assert_eq!(dialog.ok, "Change to rover");
    assert_eq!(
        dialog.rows,
        [["Receiver type", "Rover", "was Base that measures its point"]]
    );
}

#[test]
fn with_backup_battery_writes_ram_and_bbr() {
    let (mut model, mut tags) = loaded_rover();
    model.set_named(keys::NAVSPG_DYNMODEL.id, 2).unwrap();
    model.set_keep(Keep::Battery);
    let requests = model.press_write(&mut tags);
    let bytes = request_frame(&requests[0].1).unwrap().to_bytes();
    assert_eq!(bytes, WRITE_RAM_BBR_DYNMODEL_BYTES);
    assert_eq!(model.note(), "Writing 1 setting (with backup battery)");
}

// The words of a read-back that has no value.
#[test]
fn a_value_that_is_in_no_stored_layer_says_so() {
    let status = |layer| ItemStatus {
        state: ItemState::Differs { layer, read: None },
        uncertain: false,
        readback_failed: false,
        answer_note: None,
    };
    assert_eq!(
        status(Layer::Ram).text(&keys::RATE_MEAS),
        "The receiver kept nothing stored."
    );
    for layer in [Layer::Bbr, Layer::Flash] {
        assert_eq!(
            status(layer).text(&keys::RATE_MEAS),
            "The receiver stored nothing for after power off."
        );
    }
}

// The words of a read-back that differs, for RAM and for a stored layer.
#[test]
fn a_value_that_was_kept_says_where() {
    let status = |layer| ItemStatus {
        state: ItemState::Differs {
            layer,
            read: Some(raw(&keys::RATE_MEAS, 200)),
        },
        uncertain: false,
        readback_failed: false,
        answer_note: None,
    };
    assert_eq!(
        status(Layer::Ram).text(&keys::RATE_MEAS),
        "The receiver kept 5 per second."
    );
    for layer in [Layer::Bbr, Layer::Flash] {
        assert_eq!(
            status(layer).text(&keys::RATE_MEAS),
            "The receiver kept 5 per second for after power off."
        );
    }
}

// ---- search and "Show" -------------------------------------------------------------

fn entry(info: KeyInfo) -> &'static config_text::Entry {
    config_text::entry_of(info.id).expect("a setting of the view")
}

fn shown_names(model: &ConfigModel) -> Vec<&'static str> {
    all_groups()
        .flat_map(group_rows)
        .filter(|row| model.shows(row))
        .map(|row| row.name)
        .collect()
}

#[test]
fn the_search_finds_name_help_and_key_name() {
    let (mut model, _) = loaded();
    let mut found = |query: &str| {
        model.set_search(query.to_owned());
        shown_names(&model)
    };
    assert_eq!(found("sbas"), ["SBAS", "SBAS L1 C/A"]);
    // The name, the help line and the u-blox name, without regard to case.
    assert_eq!(found("MEASUREMENT RATE"), ["Measurement rate"]);
    assert_eq!(found("above the horizon"), ["Lowest satellite angle"]);
    assert_eq!(found("itfm-enable"), ["Watch for interference"]);
    assert!(found("no such words").is_empty());
    assert_eq!(found("  ").len(), 57);
    // The long text is not searched.
    assert!(found("reflections").is_empty());
}

#[test]
fn show_lists_only_changed_or_only_lost_settings() {
    let (mut model, _) = loaded_with(|layer| match layer {
        Layer::Ram => ram_fixture(),
        Layer::Flash => vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, 0))],
        _ => Vec::new(),
    });
    assert!(model.bar().lost);
    model.set_only(true);
    assert_eq!(shown_names(&model), ["Kind of movement"]);
    // With an edit, the changed and the wrong ones.
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    assert!(
        model
            .set_number_text(keys::NAVSPG_INFIL_MINCNO.id, "x")
            .is_err()
    );
    assert_eq!(
        shown_names(&model),
        ["Measurement rate", "Weakest signal to use"]
    );
    assert!(!model.bar().lost);
    // With nothing to show, "Show" ends.
    let (mut clean, _) = loaded();
    clean.set_only(true);
    clean.end_empty_show();
    assert!(!clean.only());
}

#[test]
fn a_change_outside_the_search_still_counts_in_the_bar() {
    let (mut model, _) = loaded();
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    model.set_search("sbas".to_owned());
    assert!(!model.shows(entry(keys::RATE_MEAS)));
    assert_eq!(model.bar().text, "1 change not written");
    assert_eq!(model.changes().len(), 1);
}

// ---- keep for good -----------------------------------------------------------------

/// RAM with a rate of 200 ms, a movement of 2 and no message NAV-PVT; Flash and
/// Default hold 1000 ms, 0 and 1, so all three differ after power off.
fn lost_values(layer: Layer, bbr: bool) -> Vec<(KeyId, RawValue)> {
    let pvt = keys::MSGOUT_UBX_NAV_PVT_USB;
    let (rate, movement, message) = match layer {
        Layer::Ram => (200, 2, 0),
        _ => (1000, 0, 1),
    };
    let values = vec![
        (keys::RATE_MEAS.id, raw(&keys::RATE_MEAS, rate)),
        (
            keys::NAVSPG_DYNMODEL.id,
            raw(&keys::NAVSPG_DYNMODEL, movement),
        ),
        (pvt.id, raw(&pvt, message)),
    ];
    match layer {
        Layer::Bbr if !bbr => Vec::new(),
        _ => values,
    }
}

/// [`lost_values`] in every layer; BBR is refused when `bbr` is false.
fn lost_model(bbr: bool) -> (ConfigModel, TagIssuer) {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    for (tag, request) in model.press_read(&mut tags) {
        let Request::Read(read) = request else {
            panic!("a poll");
        };
        let outcome = if read.layer == Layer::Bbr && !bbr {
            read_end(AckOutcome::Rejected)
        } else {
            answer(read.layer, lost_values(read.layer, true))
        };
        model.on_report(&mut tags, &report(tag, outcome, false));
    }
    (model, tags)
}

/// RATE_MEAS = 200 and NAVSPG_DYNMODEL = 2 to RAM, BBR and Flash (layers 0x07), and
/// to RAM and Flash (0x05); the sums were worked out with a separate script.
const KEEP_ALL_LAYERS_BYTES: [u8; 23] = [
    0xb5, 0x62, 0x06, 0x8a, 0x0f, 0x00, 0x00, 0x07, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30, 0xc8, 0x00,
    0x21, 0x00, 0x11, 0x20, 0x02, 0x14, 0xcd,
];
const KEEP_WITHOUT_BBR_BYTES: [u8; 23] = [
    0xb5, 0x62, 0x06, 0x8a, 0x0f, 0x00, 0x00, 0x05, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30, 0xc8, 0x00,
    0x21, 0x00, 0x11, 0x20, 0x02, 0x12, 0xb1,
];

/// The keys of the one write request.
fn written_keys(requests: &[(Tag, Request)]) -> Vec<u32> {
    match requests {
        [(_, Request::User(UserRequest::Write { items, .. }))] => {
            items.iter().map(|(id, _)| id.value()).collect()
        }
        other => panic!("not one write: {other:?}"),
    }
}

#[test]
fn keep_for_good_writes_the_values_of_now_and_asks_first() {
    let (mut model, mut tags) = lost_model(true);
    // An edit is no value of now.
    model.set_number(keys::RATE_MEAS.id, 0.5).unwrap();
    model.ask_keep(None);
    let dialog = model.dialog().unwrap();
    assert_eq!(dialog.title, "Keep these settings for good?");
    assert_eq!(dialog.ok, "Keep 2 settings");
    // The message of the program is not in the list.
    assert_eq!(
        dialog.rows,
        [
            [
                "Measurement rate",
                "5 per second",
                "else 1 per second after power off"
            ],
            [
                "Kind of movement",
                "Not moving",
                "else General use after power off"
            ],
        ]
    );
    assert_eq!(
        dialog.lines,
        ["The receiver keeps the values that it has now and starts with them after a restart."]
    );
    let requests = model.confirm_ok(&mut tags);
    // CFG-RATE-MEAS and CFG-NAVSPG-DYNMODEL.
    assert_eq!(written_keys(&requests), [0x3021_0001, 0x2011_0021]);
    assert_eq!(
        request_frame(&requests[0].1).unwrap().to_bytes(),
        KEEP_ALL_LAYERS_BYTES
    );
}

#[test]
fn keep_for_good_without_bbr_leaves_it_out_and_says_so() {
    let (mut model, mut tags) = lost_model(false);
    model.ask_keep(None);
    let dialog = model.dialog().unwrap();
    assert_eq!(
        dialog.lines[1],
        "The receiver does not show the values of its backup battery. An older value there would win after a restart."
    );
    let requests = model.confirm_ok(&mut tags);
    assert_eq!(
        request_frame(&requests[0].1).unwrap().to_bytes(),
        KEEP_WITHOUT_BBR_BYTES
    );
}

#[test]
fn keep_for_good_of_one_setting_writes_only_it() {
    let (mut model, mut tags) = lost_model(true);
    model.ask_keep(Some(keys::NAVSPG_DYNMODEL.id));
    assert_eq!(model.dialog().unwrap().ok, "Keep 1 setting");
    let requests = model.confirm_ok(&mut tags);
    assert_eq!(written_keys(&requests), [0x2011_0021]);
}

#[test]
fn keep_for_good_asks_nothing_when_nothing_is_lost_or_busy() {
    let (mut model, _) = loaded();
    model.ask_keep(None);
    assert!(model.confirm().is_none());
    let (mut model, mut tags) = lost_model(true);
    model.ask_keep(Some(keys::MSGOUT_UBX_NAV_PVT_USB.id));
    assert!(model.confirm().is_none(), "a message of the program");
    model.press_read(&mut tags);
    model.ask_keep(None);
    assert!(model.confirm().is_none(), "busy");
}

#[test]
fn cancel_of_keep_for_good_writes_nothing() {
    let (mut model, mut tags) = lost_model(true);
    model.ask_keep(None);
    model.confirm_cancel();
    assert!(model.confirm_ok(&mut tags).is_empty());
    assert!(!model.busy());
}

// ---- back to factory settings ------------------------------------------------------

fn stored(items: &[KeyInfo]) -> std::collections::HashMap<KeyId, RawValue> {
    items.iter().map(|info| (info.id, raw(info, 0))).collect()
}

#[test]
fn the_factory_list_holds_only_stored_known_keys() {
    let known = screen_ids();
    let held = stored(&[keys::NAVSPG_DYNMODEL, keys::RATE_MEAS]);
    assert_eq!(
        factory::factory_keys(Some(&held), &known, false),
        [keys::RATE_MEAS.id, keys::NAVSPG_DYNMODEL.id]
    );
    assert!(factory::factory_keys(Some(&stored(&[])), &known, false).is_empty());
    // A memory that cannot be read: all known keys but those of the base point.
    assert_eq!(factory::factory_keys(None, &known, false), deleted_ids());
}

#[test]
fn the_factory_reset_keeps_the_base_point_unless_the_box_is_on() {
    // The 14 keys of the base point of 6.9.28, typed by hand.
    let point: [u32; 14] = [
        0x2003_0002,
        0x4003_0003,
        0x4003_0004,
        0x4003_0005,
        0x2003_0006,
        0x2003_0007,
        0x2003_0008,
        0x4003_0009,
        0x4003_000a,
        0x4003_000b,
        0x2003_000c,
        0x2003_000d,
        0x2003_000e,
        0x4003_000f,
    ];
    let all: std::collections::HashMap<KeyId, RawValue> = keys::ALL
        .iter()
        .map(|info| (info.id, raw(info, 0)))
        .collect();
    let values = |list: Vec<KeyId>| list.into_iter().map(KeyId::value).collect::<Vec<_>>();
    let known: Vec<KeyId> = keys::ALL.iter().map(|info| info.id).collect();
    let kept = values(factory::factory_keys(Some(&all), &known, false));
    let deleted = values(factory::factory_keys(Some(&all), &known, true));
    assert!(deleted.contains(&keys::TMODE_LAT.id.value()));
    assert_eq!(deleted.len(), keys::ALL.len());
    assert_eq!(kept.len(), keys::ALL.len() - point.len());
    assert!(point.iter().all(|key| !kept.contains(key)));
    let lat = stored(&[keys::TMODE_LAT, keys::TMODE_MODE]);
    assert_eq!(
        factory::factory_keys(Some(&lat), &known, false),
        [keys::TMODE_MODE.id]
    );
}

#[test]
fn a_memory_that_holds_keys_is_ticked_and_one_that_cannot_be_read_is_not() {
    let (mut model, mut tags) = lost_model(false);
    model.ask_defaults();
    let boxes = model.factory_boxes().unwrap();
    assert_eq!(boxes[0].label, "Delete the settings kept for good: 3");
    assert!(boxes[0].checked && boxes[0].enabled);
    assert_eq!(
        boxes[1].label,
        "Delete the settings kept by the backup battery: cannot be read"
    );
    assert!(!boxes[1].checked && boxes[1].enabled);
    assert_eq!(model.dialog().unwrap().ok, "Delete 3 settings");
    // Ticked, the unread memory gets every key of the view.
    model.set_defaults_layers(true, true);
    assert_eq!(model.dialog().unwrap().ok, "Delete 49 settings");
    let sent: Vec<(bool, Vec<KeyId>)> = model
        .confirm_ok(&mut tags)
        .into_iter()
        .map(|(_, request)| match request {
            Request::User(UserRequest::Delete { bbr, keys, .. }) => (bbr, keys),
            other => panic!("not a delete: {other:?}"),
        })
        .collect();
    let held = vec![
        keys::RATE_MEAS.id,
        keys::NAVSPG_DYNMODEL.id,
        keys::MSGOUT_UBX_NAV_PVT_USB.id,
    ];
    assert_eq!(sent, [(true, deleted_ids()), (false, held)]);
}

#[test]
fn an_empty_memory_cannot_be_ticked() {
    let (mut model, mut tags) = loaded();
    model.ask_defaults();
    let boxes = model.factory_boxes().unwrap();
    assert_eq!(
        boxes[0].label,
        "Delete the settings kept for good: nothing stored"
    );
    assert!(boxes.iter().all(|part| !part.checked && !part.enabled));
    model.set_defaults_layers(true, true);
    assert!(model.confirm_ok(&mut tags).is_empty());
    assert_eq!(
        model.dialog().unwrap().lines,
        ["The receiver holds no kept settings."]
    );
}

#[test]
fn a_key_that_another_memory_holds_keeps_that_value() {
    let moving = |value| vec![(keys::NAVSPG_DYNMODEL.id, raw(&keys::NAVSPG_DYNMODEL, value))];
    let (mut model, _) = loaded_with(|layer| match layer {
        Layer::Ram => ram_fixture(),
        Layer::Bbr => moving(3),
        Layer::Flash => moving(4),
        _ => moving(0),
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
fn a_memory_that_cannot_be_read_and_stays_has_its_line() {
    let battery = "The receiver does not show the values of its backup battery. An older value there would win after a restart.";
    let good = "The receiver does not show the settings kept for good. A value there would act after a restart.";
    for (unread, line) in [(Layer::Bbr, battery), (Layer::Flash, good)] {
        let mut model = ConfigModel::new();
        let mut tags = TagIssuer::default();
        for (tag, request) in model.press_read(&mut tags) {
            let Request::Read(read) = request else {
                panic!("a poll");
            };
            let outcome = if read.layer == unread {
                read_end(AckOutcome::Rejected)
            } else {
                answer(read.layer, lost_values(read.layer, true))
            };
            model.on_report(&mut tags, &report(tag, outcome, false));
        }
        model.ask_defaults();
        let said = |model: &ConfigModel| model.dialog().unwrap().lines.iter().any(|l| l == line);
        // The unread memory has its box off, the other one is ticked.
        assert!(said(&model), "{line}");
        model.set_defaults_layers(true, true);
        assert!(!said(&model), "{line}");
    }
}

// ---- keys that the receiver does not have ------------------------------------------

/// A made-up receiver that refuses each poll with a key of `missing` (3.10.25) and
/// answers the others from the fixture. Returns the model and the polls per layer.
fn poll_receiver(missing: &[KeyId]) -> (ConfigModel, TagIssuer, Vec<Layer>) {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    let mut queue: std::collections::VecDeque<_> = model.press_read(&mut tags).into();
    let mut polls = Vec::new();
    while let Some((tag, request)) = queue.pop_front() {
        let Request::Read(read) = request else {
            panic!("only polls go out: {request:?}");
        };
        polls.push(read.layer);
        let outcome = if read.keys.iter().any(|id| missing.contains(id)) {
            read_end(AckOutcome::Rejected)
        } else {
            let mut items = ram_fixture();
            items.retain(|(id, _)| read.keys.contains(id));
            answer(read.layer, items)
        };
        let effect = model.on_report(&mut tags, &report(tag, outcome, false));
        queue.extend(effect.expect("the tag is open").follow_up);
    }
    (model, tags, polls)
}

#[test]
fn a_refused_read_is_split_until_the_unknown_key_is_found() {
    let all = screen_ids();
    let one = vec![keys::NAVSPG_DYNMODEL.id];
    let two = vec![keys::RATE_MEAS.id, keys::ITFM_ENABLE.id];
    for missing in [Vec::new(), one, two, all.clone()] {
        let (model, _, polls) = poll_receiver(&missing);
        assert!(!model.busy());
        let count = |layer| polls.iter().filter(|poll| **poll == layer).count();
        assert!(count(Layer::Ram) <= 2 * all.len(), "{}", missing.len());
        let known: Vec<KeyId> = all
            .iter()
            .copied()
            .filter(|id| !missing.contains(id))
            .collect();
        assert_eq!(model.known_keys(), known);
        for layer in LAYERS {
            // With no known key there is nothing to read again.
            if known.is_empty() && layer != Layer::Ram {
                continue;
            }
            let Column::Values { values, .. } = model.column(layer) else {
                panic!("{layer:?} of {}: {:?}", missing.len(), model.column(layer));
            };
            let mut read: Vec<KeyId> = values.keys().copied().collect();
            read.sort();
            let mut wanted = known.clone();
            wanted.sort();
            assert_eq!(read, wanted, "{layer:?}");
        }
        // Each other layer is read once, and once more after a refusal.
        let again = usize::from(!missing.is_empty() && !known.is_empty());
        for layer in [Layer::Bbr, Layer::Flash, Layer::Default] {
            if !known.is_empty() {
                assert_eq!(count(layer), 1 + again, "{layer:?}");
            }
        }
    }
}

#[test]
fn no_answer_ends_the_split() {
    let mut model = ConfigModel::new();
    let mut tags = TagIssuer::default();
    let requests = model.press_read(&mut tags);
    let ram = requests[0].0;
    let halves = model
        .on_report(
            &mut tags,
            &report(ram, read_end(AckOutcome::Rejected), false),
        )
        .unwrap()
        .follow_up;
    assert_eq!(halves.len(), 2);
    let silent = report(halves[0].0, read_end(AckOutcome::NoAnswer), false);
    assert!(
        model
            .on_report(&mut tags, &silent)
            .unwrap()
            .follow_up
            .is_empty()
    );
    let refused = report(halves[1].0, read_end(AckOutcome::Rejected), false);
    assert!(
        model
            .on_report(&mut tags, &refused)
            .unwrap()
            .follow_up
            .is_empty()
    );
    assert_eq!(model.cell_text(Layer::Ram, &keys::RATE_MEAS), "no answer");
}

#[test]
fn an_unknown_key_is_in_no_write_and_no_delete() {
    let unknown = keys::NAVSPG_DYNMODEL.id;
    let (mut model, mut tags, _) = poll_receiver(&[unknown]);
    assert!(model.set_named(unknown, 2).is_err());
    model.undo_all();
    model.set_number(keys::RATE_MEAS.id, 0.2).unwrap();
    let requests = model.press_write(&mut tags);
    assert_eq!(written_keys(&requests), [keys::RATE_MEAS.id.value()]);
    let (mut model, mut tags, _) = poll_receiver(&[unknown]);
    model.ask_defaults();
    let requests = model.confirm_ok(&mut tags);
    assert_eq!(requests.len(), 2);
    for (tag, request) in requests {
        let Request::User(UserRequest::Delete { keys: deleted, .. }) = request else {
            panic!("a delete");
        };
        assert_eq!(deleted.len(), 48);
        assert!(!deleted.contains(&unknown));
        // The read that follows does not ask for it either.
        let ack = report(tag, RequestOutcome::Ack(AckOutcome::Acked), false);
        let after = model.on_report(&mut tags, &ack).unwrap().follow_up;
        let Request::Read(read) = &after[0].1 else {
            panic!("a poll");
        };
        assert_eq!(read.keys.len(), 62);
    }
}

#[test]
fn a_new_read_ends_the_words_of_an_earlier_write() {
    let dynmodel = keys::NAVSPG_DYNMODEL;
    for (held, state) in [
        (2, RowState::Nothing),
        (4, RowState::Changed("Car".to_owned())),
    ] {
        let (mut model, mut tags, requests) = write_dynmodel(false, false);
        let none = AckOutcome::NoAnswer;
        let reads = answer_write(&mut model, &mut tags, requests[0].0, none, false);
        let silent = report(reads[0].0, read_end(none), false);
        model.on_report(&mut tags, &silent);
        assert_eq!(
            state_text(&model),
            "No answer. Read again to see the value."
        );
        for (tag, request) in model.press_read(&mut tags) {
            let Request::Read(read) = request else {
                panic!("a poll");
            };
            let mut items = Vec::new();
            if read.layer == Layer::Ram {
                items = ram_fixture();
                items.retain(|(id, _)| *id != dynmodel.id);
                items.push((dynmodel.id, raw(&dynmodel, held)));
            }
            model.on_report(&mut tags, &report(tag, answer(read.layer, items), false));
        }
        assert_eq!(model.row_state(&dynmodel), state, "{held}");
    }
}

#[test]
fn a_field_that_is_typed_in_stays_beside_another_change() {
    let (mut model, _) = loaded();
    let rate = keys::RATE_MEAS.id;
    model.set_number(rate, 0.2).unwrap();
    model.set_only(true);
    let angle = keys::NAVSPG_INFIL_MINELEV;
    // The text of the value of now, as on the way to a longer number.
    model.set_number_text(angle.id, "10").unwrap();
    assert!(!model.is_changed(angle.id));
    assert!(model.shows(entry(angle)));
    // "Show" stays on while the field holds its text, also with no change left.
    model.undo(rate);
    model.end_empty_show();
    assert!(model.only() && model.shows(entry(angle)));
    model.leave_field(angle.id);
    model.end_empty_show();
    assert!(!model.only());
}

#[test]
fn a_field_that_is_typed_in_stays_beside_the_lost_settings() {
    let (mut model, _) = loaded_with(|layer| match layer {
        Layer::Ram => ram_fixture(),
        Layer::Flash => vec![(keys::RATE_MEAS.id, raw(&keys::RATE_MEAS, 200))],
        _ => Vec::new(),
    });
    model.set_only(true);
    let angle = keys::NAVSPG_INFIL_MINELEV;
    model.set_number_text(angle.id, "10").unwrap();
    assert!(model.bar().lost);
    assert!(model.shows(entry(angle)));
    model.leave_field(angle.id);
    assert!(!model.shows(entry(angle)));
}

#[test]
fn a_new_read_ends_the_words_of_a_write_of_the_card() {
    let (mut model, mut tags) = super::card_tests::read(&super::card_tests::ram(2, 2, true));
    let id = keys::TMODE_LAT.id;
    model.set_field(id, "-11");
    assert!(
        model.press_write(&mut tags).is_empty(),
        "the card asks first"
    );
    let write = model.confirm_ok(&mut tags);
    let none = AckOutcome::NoAnswer;
    for (tag, _) in answer_write(&mut model, &mut tags, write[0].0, none, false) {
        model.on_report(&mut tags, &report(tag, read_end(none), false));
    }
    assert!(model.item_status(id).is_some());
    model.press_read(&mut tags);
    assert!(model.item_status(id).is_none());
}
