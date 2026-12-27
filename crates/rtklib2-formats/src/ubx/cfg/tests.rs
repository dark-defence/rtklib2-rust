use super::*;

/// Both layer sets of the tests: RAM only (`layers` 0x01) and RAM, BBR and Flash
/// (`layers` 0x07, 3.10.26.1).
const RAM: Layers = Layers {
    ram: true,
    bbr: false,
    flash: false,
};
const ALL_LAYERS: Layers = Layers {
    ram: true,
    bbr: true,
    flash: true,
};

fn raw(size: ValueSize, bits: u64) -> RawValue {
    RawValue::new(size, bits).unwrap()
}

fn is_ubx_error<T: core::fmt::Debug>(result: Result<T, Error>, id: u8) -> bool {
    matches!(result, Err(Error::Ubx { class: 0x06, id: got, .. }) if got == id)
}

// Source of the keys of the next tests: the tables of 6.9 (the keys are from `keys`
// or, for the sizes that `keys` does not hold, from 6.9.2 and 6.9.19):
//   bit    CFG-SIGNAL-GPS_ENA        0x1031001f L   = 1
//   1 byte CFG-NAVSPG-DYNMODEL       0x20110021 E1  = 4 (AUTOMOT, Table 27)
//   2 byte CFG-RATE-MEAS             0x30210001 U2  = 200
//   4 byte CFG-GEOFENCE-FENCE1_RAD   0x40240023 U4  = 1000      (6.9.2, page 229)
//   8 byte CFG-RINV-CHUNK0           0x50c70004 X8  = 0x0102030405060708 (6.9.19, page 262)
// The frames are made by hand from 3.2 (frame), 3.10.26.1 (payload: version 0,
// layers, 2 reserved bytes, then key U4 and value, no padding, 6.5) and 3.4 (checksum
// over class, id, length and payload). The checksum was added up with the algorithm
// of 3.4 in a separate script, which also gives `98 C1` for the ACK-ACK of 3.9.1
// that `frame.rs` checks by hand.
fn valset_cases() -> Vec<(KeyId, RawValue, Vec<u8>, Vec<u8>)> {
    let bit = KeyId::new(0x1031_001f);
    let one = KeyId::new(0x2011_0021);
    let two = KeyId::new(0x3021_0001);
    let four = KeyId::new(0x4024_0023);
    let eight = KeyId::new(0x50c7_0004);
    vec![
        (
            bit,
            raw(ValueSize::Bit, 1),
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x01, 0x00, 0x00, 0x1f, 0x00, 0x31, 0x10,
                0x01, 0xfb, 0x80,
            ],
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x07, 0x00, 0x00, 0x1f, 0x00, 0x31, 0x10,
                0x01, 0x01, 0xb0,
            ],
        ),
        (
            one,
            raw(ValueSize::One, 4),
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x01, 0x00, 0x00, 0x21, 0x00, 0x11, 0x20,
                0x04, 0xf0, 0x4d,
            ],
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x09, 0x00, 0x00, 0x07, 0x00, 0x00, 0x21, 0x00, 0x11, 0x20,
                0x04, 0xf6, 0x7d,
            ],
        ),
        (
            two,
            raw(ValueSize::Two, 200),
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x0a, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
                0xc8, 0x00, 0xb5, 0x81,
            ],
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x0a, 0x00, 0x00, 0x07, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
                0xc8, 0x00, 0xbb, 0xb7,
            ],
        ),
        (
            four,
            raw(ValueSize::Four, 1000),
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x0c, 0x00, 0x00, 0x01, 0x00, 0x00, 0x23, 0x00, 0x24, 0x40,
                0xe8, 0x03, 0x00, 0x00, 0x0f, 0x02,
            ],
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x0c, 0x00, 0x00, 0x07, 0x00, 0x00, 0x23, 0x00, 0x24, 0x40,
                0xe8, 0x03, 0x00, 0x00, 0x15, 0x44,
            ],
        ),
        (
            eight,
            raw(ValueSize::Eight, 0x0102_0304_0506_0708),
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x10, 0x00, 0x00, 0x01, 0x00, 0x00, 0x04, 0x00, 0xc7, 0x50,
                0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, 0xe0, 0x77,
            ],
            vec![
                0xb5, 0x62, 0x06, 0x8a, 0x10, 0x00, 0x00, 0x07, 0x00, 0x00, 0x04, 0x00, 0xc7, 0x50,
                0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01, 0xe6, 0xd1,
            ],
        ),
    ]
}

#[test]
fn valset_one_key_of_each_size() {
    for (key, value, ram_bytes, all_bytes) in valset_cases() {
        let frame = valset(RAM, &[(key, value)]).unwrap();
        assert_eq!(frame.to_bytes(), ram_bytes, "{key:?} to RAM");
        let frame = valset(ALL_LAYERS, &[(key, value)]).unwrap();
        assert_eq!(frame.to_bytes(), all_bytes, "{key:?} to RAM, BBR and Flash");
    }
}

// Source: 3.10.26.1 and 6.5: pairs follow each other with no padding. Keys and
// values of the cases 1 byte, 2 bytes and 4 bytes above, in this order; length 23
// (4 + 5 + 6 + 8), checksum as above.
#[test]
fn valset_pairs_have_no_padding() {
    let items = [
        (KeyId::new(0x2011_0021), raw(ValueSize::One, 4)),
        (KeyId::new(0x3021_0001), raw(ValueSize::Two, 200)),
        (KeyId::new(0x4024_0023), raw(ValueSize::Four, 1000)),
    ];
    assert_eq!(
        valset(RAM, &items).unwrap().to_bytes(),
        [
            0xb5, 0x62, 0x06, 0x8a, 0x17, 0x00, 0x00, 0x01, 0x00, 0x00, 0x21, 0x00, 0x11, 0x20,
            0x04, 0x01, 0x00, 0x21, 0x30, 0xc8, 0x00, 0x23, 0x00, 0x24, 0x40, 0xe8, 0x03, 0x00,
            0x00, 0x8a, 0x1e,
        ]
    );
}

// Source: 3.10.25.1 (payload: version 0, layer U1, position U2, keys U4), layer 7 is
// the Default layer; checksum by 3.4. Keys CFG-RATE-MEAS and CFG-RATE-NAV, position 3.
#[test]
fn valget_poll_from_the_default_layer() {
    let frame = valget(Layer::Default, 3, &[keys::RATE_MEAS.id, keys::RATE_NAV.id]).unwrap();
    assert_eq!(
        frame.to_bytes(),
        [
            0xb5, 0x62, 0x06, 0x8b, 0x0c, 0x00, 0x00, 0x07, 0x03, 0x00, 0x01, 0x00, 0x21, 0x30,
            0x02, 0x00, 0x21, 0x30, 0x4c, 0xd0,
        ]
    );
}

// Source: 3.10.25.1: layer 2 is Flash; position U2 little-endian (0x0100 is `00 01`);
// the group wild-card `2011ffff` (valid group, item 0xffff) is passed unchanged.
#[test]
fn valget_poll_with_a_wildcard_key_and_a_position() {
    let frame = valget(Layer::Flash, 0x0100, &[KeyId::new(0x2011_ffff)]).unwrap();
    assert_eq!(
        frame.to_bytes(),
        [
            0xb5, 0x62, 0x06, 0x8b, 0x08, 0x00, 0x00, 0x02, 0x00, 0x01, 0xff, 0xff, 0x11, 0x20,
            0xcb, 0xdf,
        ]
    );
}

// Source: 3.10.24.1 (payload: version 0, layers X1 with bit 1 BBR and bit 2 Flash,
// 2 reserved bytes, keys U4); BBR and Flash give 0x06, BBR alone 0x02; checksum by 3.4.
#[test]
fn valdel_from_bbr_and_flash() {
    let both = Layers {
        ram: false,
        bbr: true,
        flash: true,
    };
    let frame = valdel(both, &[keys::RATE_MEAS.id, keys::SIGNAL_GPS_ENA.id]).unwrap();
    assert_eq!(
        frame.to_bytes(),
        [
            0xb5, 0x62, 0x06, 0x8c, 0x0c, 0x00, 0x00, 0x06, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
            0x1f, 0x00, 0x31, 0x10, 0x56, 0x2a,
        ]
    );
    let bbr = Layers {
        ram: false,
        bbr: true,
        flash: false,
    };
    assert_eq!(
        valdel(bbr, &[keys::RATE_MEAS.id]).unwrap().to_bytes(),
        [
            0xb5, 0x62, 0x06, 0x8c, 0x08, 0x00, 0x00, 0x02, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30,
            0xee, 0x20,
        ]
    );
}

// Source: 3.10.19 (length 4: navBbrMask X2, resetMode U1, reserved U1; hot 0x0000,
// warm 0x0001, cold 0xFFFF; resetMode 0x02 = controlled software reset, GNSS only);
// checksum by 3.4.
#[test]
fn reset_hot_warm_and_cold_gnss_only() {
    let cases = [
        (HOT_START, [0x10, 0x68], [0x00, 0x00]),
        (WARM_START, [0x11, 0x6c], [0x01, 0x00]),
        (COLD_START, [0x0e, 0x61], [0xff, 0xff]),
    ];
    for (mask, ck, mask_bytes) in cases {
        let mut want = vec![0xb5, 0x62, 0x06, 0x04, 0x04, 0x00];
        want.extend_from_slice(&mask_bytes);
        want.extend_from_slice(&[0x02, 0x00]);
        want.extend_from_slice(&ck);
        assert_eq!(
            reset(mask, ResetMode::SoftwareGnssOnly).to_bytes(),
            want,
            "mask {mask:#06x}"
        );
    }
    assert_eq!((HOT_START, WARM_START, COLD_START), (0, 1, 0xffff));
}

// Source: 3.10.19 resetMode list: 0x00, 0x01, 0x02, 0x04, 0x08, 0x09. Frames with
// navBbrMask 0; checksum by 3.4.
#[test]
fn reset_modes() {
    let cases = [
        (ResetMode::HardwareImmediate, 0x00, [0x0e, 0x64]),
        (ResetMode::Software, 0x01, [0x0f, 0x66]),
        (ResetMode::SoftwareGnssOnly, 0x02, [0x10, 0x68]),
        (ResetMode::HardwareAfterShutdown, 0x04, [0x12, 0x6c]),
        (ResetMode::GnssStop, 0x08, [0x16, 0x74]),
        (ResetMode::GnssStart, 0x09, [0x17, 0x76]),
    ];
    for (mode, value, ck) in cases {
        let mut want = vec![0xb5, 0x62, 0x06, 0x04, 0x04, 0x00, 0x00, 0x00, value, 0x00];
        want.extend_from_slice(&ck);
        assert_eq!(reset(HOT_START, mode).to_bytes(), want);
    }
}

// Source: 3.10.25.2 (payload: version 1, layer, position U2, then cfgData) and 6.5.
// cfgData: DYNMODEL (1 byte) = 4, RATE-MEAS (2 bytes) = 0x03e8, GPS_ENA (bit) = 1,
// GEOFENCE-FENCE1_RAD (4 bytes) = 115200 (0x0001c200), RINV-CHUNK0 (8 bytes).
#[test]
fn valget_answer_with_mixed_sizes() {
    let payload = [
        0x01, 0x02, 0x40, 0x00, 0x21, 0x00, 0x11, 0x20, 0x04, 0x01, 0x00, 0x21, 0x30, 0xe8, 0x03,
        0x1f, 0x00, 0x31, 0x10, 0x01, 0x23, 0x00, 0x24, 0x40, 0x00, 0xc2, 0x01, 0x00, 0x04, 0x00,
        0xc7, 0x50, 0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01,
    ];
    let frame = Frame::new(0x06, 0x8b, payload.to_vec()).unwrap();
    let answer = frame.decode::<ValGet>().unwrap().unwrap();
    assert_eq!(answer.layer, Layer::Flash);
    assert_eq!(answer.position, 0x0040);
    assert_eq!(
        answer.items,
        [
            (KeyId::new(0x2011_0021), raw(ValueSize::One, 4)),
            (KeyId::new(0x3021_0001), raw(ValueSize::Two, 0x03e8)),
            (KeyId::new(0x1031_001f), raw(ValueSize::Bit, 1)),
            (KeyId::new(0x4024_0023), raw(ValueSize::Four, 115_200)),
            (
                KeyId::new(0x50c7_0004),
                raw(ValueSize::Eight, 0x0102_0304_0506_0708)
            ),
        ]
    );
}

// Source: 3.10.25.2 (4 header bytes, then N pairs, N may be 0).
#[test]
fn valget_answer_without_pairs() {
    let answer = ValGet::from_payload(&[0x01, 0x07, 0x00, 0x00]).unwrap();
    assert_eq!(answer.layer, Layer::Default);
    assert!(answer.items.is_empty());
}

// Source: 6.2 (bit L is stored in one byte, only the least significant bit is used).
#[test]
fn valget_answer_bit_uses_the_least_significant_bit() {
    let answer =
        ValGet::from_payload(&[0x01, 0x00, 0x00, 0x00, 0x1f, 0x00, 0x31, 0x10, 0x02]).unwrap();
    assert_eq!(answer.items[0].1, raw(ValueSize::Bit, 0));
}

// Source: 6.5 (key and value without padding) and 6.2 (size bits 1 to 5): bad
// cfgData is an error, never a panic.
#[test]
fn valget_answer_errors() {
    let head = [0x01, 0x00, 0x00, 0x00];
    let cases: [(&str, Vec<u8>); 7] = [
        ("empty payload", vec![]),
        ("short header", vec![0x01, 0x00, 0x00]),
        ("version 0 (the poll)", vec![0x00, 0x00, 0x00, 0x00]),
        (
            "ends inside a key",
            [&head[..], &[0x21, 0x00, 0x11]].concat(),
        ),
        (
            "ends inside a value of 2 bytes",
            [&head[..], &[0x01, 0x00, 0x21, 0x30, 0xc8]].concat(),
        ),
        (
            "ends inside a value of 8 bytes",
            [&head[..], &[0x04, 0x00, 0xc7, 0x50, 1, 2, 3, 4, 5, 6, 7]].concat(),
        ),
        (
            "size bits 6",
            [&head[..], &[0x01, 0x00, 0x21, 0x60, 0x00]].concat(),
        ),
    ];
    for (name, payload) in cases {
        assert!(is_ubx_error(ValGet::from_payload(&payload), 0x8b), "{name}");
    }
    // Size bits 0 and 7 are not defined either, and a good pair before the bad one
    // does not rescue the message.
    for key in [[0x01, 0x00, 0x21, 0x00], [0x01, 0x00, 0x21, 0x70]] {
        let payload = [&head[..], &[0x21, 0x00, 0x11, 0x20, 0x04], &key[..], &[0]].concat();
        assert!(is_ubx_error(ValGet::from_payload(&payload), 0x8b));
    }
}

// Source: 3.10.25 (field `layer`, U1: 0 RAM, 1 BBR, 2 Flash, 7 Default; other values
// are not listed). The values 3 and 255 are kept, the items are read as usual.
#[test]
fn valget_answer_layers() {
    for (byte, layer) in [
        (0u8, Layer::Ram),
        (1, Layer::Bbr),
        (2, Layer::Flash),
        (7, Layer::Default),
        (3, Layer::Other(3)),
        (255, Layer::Other(255)),
    ] {
        let payload = [0x01, byte, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30, 0xe8, 0x03];
        let answer = ValGet::from_payload(&payload).unwrap();
        assert_eq!(answer.layer, layer, "{byte}");
        assert_eq!(
            answer.items,
            [(KeyId::new(0x3021_0001), raw(ValueSize::Two, 0x03e8))],
            "{byte}"
        );
    }
}

// Source: 3.10.25 (field `layer` is a U1; the listed values are 0, 1, 2 and 7).
#[test]
fn layer_value_round_trip() {
    for v in 0..=255u8 {
        assert_eq!(Layer::from_value(v).value(), v);
        if let Layer::Other(raw) = Layer::from_value(v) {
            assert!(![0, 1, 2, 7].contains(&raw), "{v}");
        }
    }
    assert_eq!(Layer::Ram.value(), 0);
    assert_eq!(Layer::Bbr.value(), 1);
    assert_eq!(Layer::Flash.value(), 2);
    assert_eq!(Layer::Default.value(), 7);
}

// Source: 3.10.25 (the layer byte is at payload offset 1; the receiver judges the
// value, so the poll sends it unchanged).
#[test]
fn valget_sends_an_unlisted_layer_unchanged() {
    let frame = valget(Layer::Other(3), 0, &[keys::RATE_MEAS.id]).unwrap();
    assert_eq!(frame.payload()[1], 3);
}

// Source: 6.2 (a number without a scale is the raw value): a scale-free key keeps
// the tolerance of a millionth of a raw unit at any size. 2^49 + 0.5 and
// -(2^49) - 0.5 are exact in an `f64` (hand-written).
#[test]
fn raw_from_number_without_scale_has_no_relative_tolerance() {
    let info = |kind| KeyInfo {
        name: "TEST",
        id: KeyId::new(0x5000_0001),
        kind,
        scale: None,
        unit: None,
    };
    let base = (1u64 << 49) as f64;
    let u8 = info(ValueKind::U8);
    assert!(matches!(
        u8.raw_from_number(base + 0.5),
        Err(Error::Ubx { .. })
    ));
    assert_eq!(
        u8.raw_from_number(base + 1.0).unwrap().bits(),
        (1 << 49) + 1
    );
    let i8 = info(ValueKind::I8);
    assert!(matches!(
        i8.raw_from_number(-base - 0.5),
        Err(Error::Ubx { .. })
    ));
}

// Source: 3.10.26.1 (64 pairs at most), 3.10.25.1 (64 keys), 3.10.24.1 (64 keys).
#[test]
fn counts_are_limited_to_64() {
    let key = keys::RATE_MEAS.id;
    let value = raw(ValueSize::Two, 1000);
    let both = Layers {
        ram: false,
        bbr: true,
        flash: true,
    };
    assert!(valset(RAM, &[(key, value); 64]).is_ok());
    assert!(is_ubx_error(valset(RAM, &[(key, value); 65]), 0x8a));
    assert!(is_ubx_error(valset(RAM, &[]), 0x8a));
    assert!(valget(Layer::Ram, 0, &[key; 64]).is_ok());
    assert!(is_ubx_error(valget(Layer::Ram, 0, &[key; 65]), 0x8b));
    assert!(is_ubx_error(valget(Layer::Ram, 0, &[]), 0x8b));
    assert!(valdel(both, &[key; 64]).is_ok());
    assert!(is_ubx_error(valdel(both, &[key; 65]), 0x8c));
    assert!(is_ubx_error(valdel(both, &[]), 0x8c));
}

// Source: 3.10.24.1 (layers has only the bits BBR and Flash; a request with no layer
// gets a NAK) and 3.10.26.1 (the same for no layer).
#[test]
fn layer_rules() {
    let key = keys::RATE_MEAS.id;
    let value = raw(ValueSize::Two, 1000);
    let none = Layers::default();
    assert!(is_ubx_error(valset(none, &[(key, value)]), 0x8a));
    assert!(is_ubx_error(valdel(none, &[key]), 0x8c));
    assert!(is_ubx_error(valdel(RAM, &[key]), 0x8c));
    assert!(is_ubx_error(valdel(ALL_LAYERS, &[key]), 0x8c));
}

// Source: 6.2 (the value has the size of the key): RATE-MEAS is 2 bytes; a key
// without valid size bits (0 and 6) has no size.
#[test]
fn value_size_must_match_the_key() {
    let key = keys::RATE_MEAS.id;
    for size in [
        ValueSize::Bit,
        ValueSize::One,
        ValueSize::Four,
        ValueSize::Eight,
    ] {
        assert!(
            is_ubx_error(valset(RAM, &[(key, raw(size, 1))]), 0x8a),
            "{size:?}"
        );
    }
    for bad in [0x0021_0001, 0x6021_0001, 0x7021_0001] {
        let result = valset(RAM, &[(KeyId::new(bad), raw(ValueSize::Two, 1))]);
        assert!(is_ubx_error(result, 0x8a), "{bad:#x}");
    }
}

// Source: 6.2: a bit holds 0 or 1, other sizes hold their width.
#[test]
fn raw_value_must_fit_its_size() {
    assert!(RawValue::new(ValueSize::Bit, 1).is_ok());
    assert!(is_ubx_error(RawValue::new(ValueSize::Bit, 2), 0x8a));
    assert!(RawValue::new(ValueSize::One, 255).is_ok());
    assert!(is_ubx_error(RawValue::new(ValueSize::One, 256), 0x8a));
    assert!(RawValue::new(ValueSize::Two, 65_535).is_ok());
    assert!(is_ubx_error(RawValue::new(ValueSize::Two, 65_536), 0x8a));
    assert!(RawValue::new(ValueSize::Four, u64::from(u32::MAX)).is_ok());
    assert!(is_ubx_error(
        RawValue::new(ValueSize::Four, u64::from(u32::MAX) + 1),
        0x8a
    ));
    assert!(RawValue::new(ValueSize::Eight, u64::MAX).is_ok());
}

// Source: 6.2 (bits 30..28 size, 23..16 group, 11..0 item). Key 0x20110021: size 2,
// group 0x11, item 0x021. Key 0x1031001f: size 1, group 0x31, item 0x01f.
#[test]
fn key_id_fields() {
    let key = KeyId::new(0x2011_0021);
    assert_eq!(key.value(), 0x2011_0021);
    assert_eq!(key.size(), Some(ValueSize::One));
    assert_eq!((key.group(), key.item()), (0x11, 0x021));
    let key = KeyId::new(0x1031_001f);
    assert_eq!(key.size(), Some(ValueSize::Bit));
    assert_eq!((key.group(), key.item()), (0x31, 0x01f));
    let sizes = [
        (0x1000_0000, ValueSize::Bit, 1),
        (0x2000_0000, ValueSize::One, 1),
        (0x3000_0000, ValueSize::Two, 2),
        (0x4000_0000, ValueSize::Four, 4),
        (0x5000_0000, ValueSize::Eight, 8),
    ];
    for (id, size, bytes) in sizes {
        assert_eq!(KeyId::new(id).size(), Some(size));
        assert_eq!(size.bytes(), bytes);
    }
    for id in [0x0000_0000, 0x6000_0000, 0x7000_0000] {
        assert_eq!(KeyId::new(id).size(), None);
    }
    // Bit 31 and the unused bits 27..24 and 15..12 do not change the size, group or item.
    let key = KeyId::new(0xAF11_F021);
    assert_eq!(key.size(), Some(ValueSize::One));
    assert_eq!((key.group(), key.item()), (0x11, 0x021));
}

// Source: 6.2 (each size code has a storage width) against the type list of 6.2 (L is
// one bit, U1 I1 E1 X1 one byte, U2 I2 E2 X2 two, U4 I4 E4 X4 R4 four, U8 I8 X8 R8
// eight). The table is the doc text, the check is every key of `keys`.
#[test]
fn every_key_has_size_bits_that_fit_its_kind() {
    assert_eq!(keys::ALL.len(), 63);
    // One message of a poll, write or delete holds them all.
    assert!(keys::ALL.len() <= MAX_ITEMS);
    for info in keys::ALL {
        assert_eq!(info.id.size(), Some(info.kind.size()), "{}", info.name);
    }
}

// Source: 6.2 (the entire 32-bit value is the unique Key ID).
// The names and the Key IDs are all different.
#[test]
fn keys_are_unique() {
    for (i, a) in keys::ALL.iter().enumerate() {
        for b in &keys::ALL[i + 1..] {
            assert_ne!(a.id, b.id, "{} and {}", a.name, b.name);
            assert_ne!(a.name, b.name);
        }
    }
}

// Source of these five keys, for a comparison with UBX-22008968 R01 (page of the PDF
// as printed in its footer "Page N of 305"):
//   CFG-RATE-MEAS            0x30210001 U2  scale 0.001 s   6.9.18, page 261
//   CFG-NAVSPG-DYNMODEL      0x20110021 E1                  6.9.14, page 256
//   CFG-SIGNAL-GPS_ENA       0x1031001f L                   6.9.23, page 265
//   CFG-USBOUTPROT-UBX       0x10780001 L                   6.9.39, page 274
//   CFG-MSGOUT-UBX_NAV_PVT_USB 0x20910009 U1                6.9.11, page 250
#[test]
fn five_keys_as_in_the_document() {
    let table = [
        (keys::RATE_MEAS, "CFG-RATE-MEAS", 0x3021_0001, ValueKind::U2),
        (
            keys::NAVSPG_DYNMODEL,
            "CFG-NAVSPG-DYNMODEL",
            0x2011_0021,
            ValueKind::E1,
        ),
        (
            keys::SIGNAL_GPS_ENA,
            "CFG-SIGNAL-GPS_ENA",
            0x1031_001f,
            ValueKind::L,
        ),
        (
            keys::USBOUTPROT_UBX,
            "CFG-USBOUTPROT-UBX",
            0x1078_0001,
            ValueKind::L,
        ),
        (
            keys::MSGOUT_UBX_NAV_PVT_USB,
            "CFG-MSGOUT-UBX_NAV_PVT_USB",
            0x2091_0009,
            ValueKind::U1,
        ),
    ];
    for (info, name, id, kind) in table {
        assert_eq!((info.name, info.id.value(), info.kind), (name, id, kind));
    }
    assert_eq!(keys::RATE_MEAS.scale, Some(0.001));
    assert_eq!(keys::RATE_MEAS.unit, Some("s"));
    assert_eq!(keys::NAVSPG_INFIL_MINELEV.kind, ValueKind::I1);
    assert_eq!(keys::NAVSPG_INFIL_MINELEV.unit, Some("deg"));
}

// Source of the Key ID and the type: the key list of the SparkFun u-blox GNSS library
// version 3 (`u-blox_config_keys.h`) and of the PX4 GPS drivers (`ubx.h`). The size and
// the group follow 6.2: one byte, and the group of the other CFG-NAVSPG keys.
#[test]
fn the_age_limit_of_corrections_stands_beside_the_list() {
    let key = keys::NAVSPG_CONSTR_DGNSSTO;
    assert_eq!(
        (key.name, key.id.value(), key.kind),
        ("CFG-NAVSPG-CONSTR_DGNSSTO", 0x2011_00c4, ValueKind::U1)
    );
    assert_eq!((key.scale, key.unit), (None, Some("s")));
    assert_eq!(key.id.size(), Some(key.kind.size()));
    assert_eq!(key.id.group(), keys::NAVSPG_DYNMODEL.id.group());
    assert_eq!(keys::info(key.id), None);
}

// Source, typed by hand from UBX-22008968 R01, page as printed in the footer:
// Table 51 of 6.9.28 (pages 267 and 268) for CFG-TMODE, and 6.9.11 (pages 239 and
// 240) for CFG-MSGOUT, whose items have no scale and no unit.
#[test]
fn base_and_correction_keys_as_in_the_document() {
    type Row = (
        KeyInfo,
        &'static str,
        u32,
        ValueKind,
        Option<f64>,
        Option<&'static str>,
    );
    let table: [Row; 22] = [
        (
            keys::TMODE_POS_TYPE,
            "CFG-TMODE-POS_TYPE",
            0x2003_0002,
            ValueKind::E1,
            None,
            None,
        ),
        (
            keys::TMODE_ECEF_X,
            "CFG-TMODE-ECEF_X",
            0x4003_0003,
            ValueKind::I4,
            None,
            Some("cm"),
        ),
        (
            keys::TMODE_ECEF_Y,
            "CFG-TMODE-ECEF_Y",
            0x4003_0004,
            ValueKind::I4,
            None,
            Some("cm"),
        ),
        (
            keys::TMODE_ECEF_Z,
            "CFG-TMODE-ECEF_Z",
            0x4003_0005,
            ValueKind::I4,
            None,
            Some("cm"),
        ),
        (
            keys::TMODE_ECEF_X_HP,
            "CFG-TMODE-ECEF_X_HP",
            0x2003_0006,
            ValueKind::I1,
            Some(0.1),
            Some("mm"),
        ),
        (
            keys::TMODE_ECEF_Y_HP,
            "CFG-TMODE-ECEF_Y_HP",
            0x2003_0007,
            ValueKind::I1,
            Some(0.1),
            Some("mm"),
        ),
        (
            keys::TMODE_ECEF_Z_HP,
            "CFG-TMODE-ECEF_Z_HP",
            0x2003_0008,
            ValueKind::I1,
            Some(0.1),
            Some("mm"),
        ),
        (
            keys::TMODE_LAT,
            "CFG-TMODE-LAT",
            0x4003_0009,
            ValueKind::I4,
            Some(1e-7),
            Some("deg"),
        ),
        (
            keys::TMODE_LON,
            "CFG-TMODE-LON",
            0x4003_000a,
            ValueKind::I4,
            Some(1e-7),
            Some("deg"),
        ),
        (
            keys::TMODE_HEIGHT,
            "CFG-TMODE-HEIGHT",
            0x4003_000b,
            ValueKind::I4,
            None,
            Some("cm"),
        ),
        (
            keys::TMODE_LAT_HP,
            "CFG-TMODE-LAT_HP",
            0x2003_000c,
            ValueKind::I1,
            Some(1e-9),
            Some("deg"),
        ),
        (
            keys::TMODE_LON_HP,
            "CFG-TMODE-LON_HP",
            0x2003_000d,
            ValueKind::I1,
            Some(1e-9),
            Some("deg"),
        ),
        (
            keys::TMODE_HEIGHT_HP,
            "CFG-TMODE-HEIGHT_HP",
            0x2003_000e,
            ValueKind::I1,
            Some(0.1),
            Some("mm"),
        ),
        (
            keys::TMODE_FIXED_POS_ACC,
            "CFG-TMODE-FIXED_POS_ACC",
            0x4003_000f,
            ValueKind::U4,
            Some(0.1),
            Some("mm"),
        ),
        (
            keys::TMODE_SVIN_MIN_DUR,
            "CFG-TMODE-SVIN_MIN_DUR",
            0x4003_0010,
            ValueKind::U4,
            None,
            Some("s"),
        ),
        (
            keys::TMODE_SVIN_ACC_LIMIT,
            "CFG-TMODE-SVIN_ACC_LIMIT",
            0x4003_0011,
            ValueKind::U4,
            Some(0.1),
            Some("mm"),
        ),
        (
            keys::MSGOUT_RTCM_3X_TYPE1005_USB,
            "CFG-MSGOUT-RTCM_3X_TYPE1005_USB",
            0x2091_02c0,
            ValueKind::U1,
            None,
            None,
        ),
        (
            keys::MSGOUT_RTCM_3X_TYPE1074_USB,
            "CFG-MSGOUT-RTCM_3X_TYPE1074_USB",
            0x2091_0361,
            ValueKind::U1,
            None,
            None,
        ),
        (
            keys::MSGOUT_RTCM_3X_TYPE1084_USB,
            "CFG-MSGOUT-RTCM_3X_TYPE1084_USB",
            0x2091_0366,
            ValueKind::U1,
            None,
            None,
        ),
        (
            keys::MSGOUT_RTCM_3X_TYPE1094_USB,
            "CFG-MSGOUT-RTCM_3X_TYPE1094_USB",
            0x2091_036b,
            ValueKind::U1,
            None,
            None,
        ),
        (
            keys::MSGOUT_RTCM_3X_TYPE1124_USB,
            "CFG-MSGOUT-RTCM_3X_TYPE1124_USB",
            0x2091_0370,
            ValueKind::U1,
            None,
            None,
        ),
        (
            keys::MSGOUT_RTCM_3X_TYPE1230_USB,
            "CFG-MSGOUT-RTCM_3X_TYPE1230_USB",
            0x2091_0306,
            ValueKind::U1,
            None,
            None,
        ),
    ];
    for (info, name, id, kind, scale, unit) in table {
        assert_eq!(
            (info.name, info.id.value(), info.kind, info.scale, info.unit),
            (name, id, kind, scale, unit)
        );
        assert!(keys::ALL.contains(&info), "{name}");
    }
}

// Source: Table 53 of 6.9.28 (page 268), typed by hand.
#[test]
fn value_names_of_the_position_type() {
    let id = keys::TMODE_POS_TYPE.id;
    assert_eq!(keys::value_names(id), [(0, "ECEF"), (1, "LLH")]);
    assert_eq!(keys::value_name(id, 1), Some("LLH"));
    assert_eq!(keys::value_name(id, 2), None);
}

// Source: the scale of CFG-RATE-MEAS is 0.001 and its type U2 (6.9.18). 0.3 s is 300:
// 0.3 / 0.001 is 299.99999999999994 in floating point, so a cut instead of a round
// gives 299.
#[test]
fn number_to_raw_with_a_scale() {
    let info = keys::RATE_MEAS;
    assert_eq!(info.raw_from_number(0.3).unwrap().bits(), 300);
    assert_eq!(info.raw_from_number(0.2).unwrap().bits(), 200);
    assert_eq!(info.raw_from_number(65.535).unwrap().bits(), 65_535);
    // Not a multiple of the scale, too large, negative, not finite.
    assert!(info.raw_from_number(0.0255).is_err());
    assert!(is_ubx_error(info.raw_from_number(65.536), 0x8a));
    assert!(info.raw_from_number(-0.001).is_err());
    assert!(info.raw_from_number(f64::NAN).is_err());
    assert!(info.raw_from_number(f64::INFINITY).is_err());
    let raw = raw(ValueSize::Two, 1000);
    assert!((info.to_number(raw).unwrap() - 1.0).abs() < 1e-12);
    assert!(info.to_number(self::raw(ValueSize::One, 1)).is_err());
}

// Source: CFG-NAVSPG-INFIL_MINELEV is I1 (6.9.14): -128 to 127, two's complement.
// -5 is 0xfb. CFG-NAVSPG-INFIL_MINCNO is U1: 0 to 255.
#[test]
fn signed_and_unsigned_one_byte_numbers() {
    let elev = keys::NAVSPG_INFIL_MINELEV;
    assert_eq!(elev.raw_from_number(-5.0).unwrap().bits(), 0xfb);
    assert_eq!(elev.raw_from_number(10.0).unwrap().bits(), 10);
    assert_eq!(elev.raw_from_number(-128.0).unwrap().bits(), 0x80);
    assert_eq!(elev.raw_from_number(127.0).unwrap().bits(), 0x7f);
    assert!(elev.raw_from_number(-129.0).is_err());
    assert!(elev.raw_from_number(128.0).is_err());
    assert_eq!(elev.to_number(raw(ValueSize::One, 0xfb)).unwrap(), -5.0);
    assert_eq!(elev.to_number(raw(ValueSize::One, 0x7f)).unwrap(), 127.0);
    let cno = keys::NAVSPG_INFIL_MINCNO;
    assert_eq!(cno.raw_from_number(255.0).unwrap().bits(), 255);
    assert!(cno.raw_from_number(256.0).is_err());
    assert!(cno.raw_from_number(-1.0).is_err());
    assert_eq!(cno.to_number(raw(ValueSize::One, 0xfb)).unwrap(), 251.0);
}

// Source: 6.2 (I2: signed little-endian 16-bit, two's complement): raw 0x8000 is
// -32768 and 0x7fff is 32767 (hand-written). A tie x.5 is refused in both signs (it
// is not a multiple of the scale). 2^52 + 1 is exact in an `f64` (hand-written) and
// must not change.
#[test]
fn i2_sign_extension_ties_and_wide_values() {
    let info = |kind| KeyInfo {
        name: "TEST",
        id: KeyId::new(0x3000_0001),
        kind,
        scale: None,
        unit: None,
    };
    let i2 = info(ValueKind::I2);
    assert_eq!(i2.to_number(raw(ValueSize::Two, 0x8000)).unwrap(), -32768.0);
    assert_eq!(i2.to_number(raw(ValueSize::Two, 0x7fff)).unwrap(), 32767.0);
    // A tie is not a multiple of the scale: refused in both signs, never a panic.
    assert!(i2.raw_from_number(2.5).is_err());
    assert!(i2.raw_from_number(-2.5).is_err());
    let u8 = info(ValueKind::U8);
    let odd = 4_503_599_627_370_497u64; // 2^52 + 1
    assert_eq!(u8.raw_from_number(odd as f64).unwrap().bits(), odd);
    let i8 = info(ValueKind::I8);
    assert_eq!(
        i8.raw_from_number(-(odd as f64)).unwrap().bits(),
        odd.wrapping_neg()
    );
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(u8.raw_from_number(bad), Err(Error::Ubx { .. })));
    }
    assert!(matches!(u8.raw_from_number(1e300), Err(Error::Ubx { .. })));
}

// Source: 6.2 (I4, R4, R8 and the wide types are stored little-endian; R4 and R8 are
// IEEE 754). Synthetic keys of the sizes that `keys` does not hold.
#[test]
fn four_and_eight_byte_numbers() {
    let info = |kind| KeyInfo {
        name: "TEST",
        id: KeyId::new(0x4000_0001),
        kind,
        scale: None,
        unit: None,
    };
    let i4 = info(ValueKind::I4);
    assert_eq!(i4.raw_from_number(-2.0).unwrap().bits(), 0xffff_fffe);
    assert_eq!(
        i4.to_number(raw(ValueSize::Four, 0xffff_fffe)).unwrap(),
        -2.0
    );
    assert!(i4.raw_from_number(2_147_483_648.0).is_err());
    assert!(i4.raw_from_number(-2_147_483_649.0).is_err());
    let r4 = info(ValueKind::R4);
    // 1.5 is 0x3fc00000 as an IEEE 754 single.
    assert_eq!(r4.raw_from_number(1.5).unwrap().bits(), 0x3fc0_0000);
    assert_eq!(
        r4.to_number(raw(ValueSize::Four, 0x3fc0_0000)).unwrap(),
        1.5
    );
    assert!(r4.raw_from_number(1e300).is_err());
    let r8 = info(ValueKind::R8);
    // 1.5 is 0x3ff8000000000000 as an IEEE 754 double.
    assert_eq!(
        r8.raw_from_number(1.5).unwrap().bits(),
        0x3ff8_0000_0000_0000
    );
    assert_eq!(
        r8.to_number(raw(ValueSize::Eight, 0x3ff8_0000_0000_0000))
            .unwrap(),
        1.5
    );
    let i8 = info(ValueKind::I8);
    assert_eq!(i8.raw_from_number(-1.0).unwrap().bits(), u64::MAX);
    assert_eq!(i8.to_number(raw(ValueSize::Eight, u64::MAX)).unwrap(), -1.0);
    let u8 = info(ValueKind::U8);
    assert!(u8.raw_from_number(TWO_POW_64).is_err());
    assert_eq!(u8.raw_from_number(4_294_967_296.0).unwrap().bits(), 1 << 32);
}

// Source: 6.2 (type L: a single-bit boolean, stored as U1).
#[test]
fn booleans() {
    let info = keys::SIGNAL_GPS_ENA;
    assert_eq!(info.raw_from_bool(true).unwrap(), raw(ValueSize::Bit, 1));
    assert_eq!(info.raw_from_bool(false).unwrap(), raw(ValueSize::Bit, 0));
    assert!(info.to_bool(raw(ValueSize::Bit, 1)).unwrap());
    assert!(!info.to_bool(raw(ValueSize::Bit, 0)).unwrap());
    // A bool for a key that is not L, and a number for an L key, are errors.
    assert!(keys::RATE_MEAS.raw_from_bool(true).is_err());
    assert!(keys::RATE_MEAS.to_bool(raw(ValueSize::Two, 1)).is_err());
    assert!(info.to_bool(raw(ValueSize::One, 1)).is_err());
    // An L key with a value of another size is refused for its own reason.
    let wrong_size = info.to_bool(raw(ValueSize::One, 1)).unwrap_err();
    assert!(wrong_size.to_string().contains("another size"));
    assert!(info.raw_from_number(1.0).is_err());
    assert!(info.to_number(raw(ValueSize::Bit, 1)).is_err());
}

// Source of the sequence tests: 3.5.1 (the receiver answers a CFG message with an
// ACK-ACK or ACK-NAK), 3.9 (the ACK names class and id), 3.10.19 (CFG-RST is not
// acknowledged), 6.9.23 (after the ACK of a CFG-SIGNAL write wait 0.5 s). The time is
// a number of milliseconds since a fixed start.
const TIMEOUT: Duration = Duration::from_millis(2000);

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn ack(class: u8, id: u8) -> Frame {
    Frame::new(0x05, 0x01, vec![class, id]).unwrap()
}

fn nak(class: u8, id: u8) -> Frame {
    Frame::new(0x05, 0x00, vec![class, id]).unwrap()
}

fn rate_write() -> Frame {
    valset(RAM, &[(keys::RATE_MEAS.id, raw(ValueSize::Two, 200))]).unwrap()
}

fn signal_write(layers: Layers) -> Frame {
    let off = keys::SIGNAL_GPS_ENA.raw_from_bool(false).unwrap();
    valset(layers, &[(keys::SIGNAL_GPS_ENA.id, off)]).unwrap()
}

#[test]
fn ack_gives_acked() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    waiter.sent(&rate_write(), ms(100)).unwrap();
    assert!(!waiter.ready(ms(100)));
    assert_eq!(
        waiter.on_frame(&ack(0x06, 0x8a), ms(150)),
        Some(AckOutcome::Acked)
    );
    assert!(waiter.ready(ms(150)));
    // The wait is over: a second ACK is ignored, and there is no timeout later.
    assert_eq!(waiter.on_frame(&ack(0x06, 0x8a), ms(160)), None);
    assert_eq!(waiter.poll(ms(9000)), None);
}

#[test]
fn nak_gives_rejected() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    waiter.sent(&rate_write(), ms(0)).unwrap();
    assert_eq!(
        waiter.on_frame(&nak(0x06, 0x8a), ms(10)),
        Some(AckOutcome::Rejected)
    );
    assert!(waiter.ready(ms(10)));
}

// An ACK of another class or id is not the answer. The waiting message is VALSET
// (0x06 0x8a); the others are VALGET (same class, other id), a CFG-RST ACK and a
// class that is not CFG (0x0a 0x8a), as an ACK-ACK and as an ACK-NAK. Frames that are
// not an ACK are ignored too.
#[test]
fn ack_of_another_message_is_ignored() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    waiter.sent(&rate_write(), ms(0)).unwrap();
    for (class, id) in [(0x06, 0x8b), (0x06, 0x04), (0x0a, 0x8a), (0x8a, 0x06)] {
        assert_eq!(waiter.on_frame(&ack(class, id), ms(10)), None);
        assert_eq!(waiter.on_frame(&nak(class, id), ms(10)), None);
    }
    let other = Frame::new(0x06, 0x8b, vec![0x01, 0x00, 0x00, 0x00]).unwrap();
    assert_eq!(waiter.on_frame(&other, ms(10)), None);
    let short = Frame::new(0x05, 0x01, vec![0x06]).unwrap();
    assert_eq!(waiter.on_frame(&short, ms(10)), None);
    assert!(!waiter.ready(ms(10)));
    assert_eq!(
        waiter.on_frame(&ack(0x06, 0x8a), ms(20)),
        Some(AckOutcome::Acked)
    );
}

#[test]
fn no_answer_after_the_timeout_and_not_before() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    waiter.sent(&rate_write(), ms(1000)).unwrap();
    // Sent at 1000 ms, timeout 2000 ms: due at 3000 ms.
    assert_eq!(waiter.poll(ms(1000)), None);
    assert_eq!(waiter.poll(ms(2999)), None);
    assert!(!waiter.ready(ms(2999)));
    assert_eq!(waiter.poll(ms(3000)), Some(AckOutcome::NoAnswer));
    // Reported once; then the waiter is free.
    assert_eq!(waiter.poll(ms(3001)), None);
    assert!(waiter.ready(ms(3001)));
    // A late ACK is not an answer to anything now.
    assert_eq!(waiter.on_frame(&ack(0x06, 0x8a), ms(3002)), None);
}

#[test]
fn sent_while_waiting_is_an_error() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    waiter.sent(&rate_write(), ms(0)).unwrap();
    let again = waiter.sent(&rate_write(), ms(5));
    assert!(matches!(
        again,
        Err(Error::Ubx {
            class: 0x06,
            id: 0x8a,
            ..
        })
    ));
    // Even a CFG-RST is refused while the waiter holds a message.
    assert!(
        waiter
            .sent(&reset(HOT_START, ResetMode::Software), ms(5))
            .is_err()
    );
    // The first message still waits.
    assert_eq!(
        waiter.on_frame(&ack(0x06, 0x8a), ms(6)),
        Some(AckOutcome::Acked)
    );
    assert!(waiter.sent(&rate_write(), ms(7)).is_ok());
}

#[test]
fn cfg_rst_and_other_classes_do_not_wait() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    waiter
        .sent(&reset(COLD_START, ResetMode::SoftwareGnssOnly), ms(0))
        .unwrap();
    assert!(waiter.ready(ms(0)));
    assert_eq!(waiter.poll(ms(5000)), None);
    // A poll of UBX-MON-VER (class 0x0a) is not a CFG message.
    waiter.sent(&Frame::poll(0x0a, 0x04), ms(0)).unwrap();
    assert!(waiter.ready(ms(0)));
    // A VALGET poll is a CFG message and waits.
    let get = valget(Layer::Ram, 0, &[keys::RATE_MEAS.id]).unwrap();
    waiter.sent(&get, ms(0)).unwrap();
    assert!(!waiter.ready(ms(0)));
    assert_eq!(
        waiter.on_frame(&ack(0x06, 0x8b), ms(1)),
        Some(AckOutcome::Acked)
    );
}

#[test]
fn signal_write_holds_for_half_a_second_after_the_ack() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    waiter.sent(&signal_write(RAM), ms(100)).unwrap();
    // The ACK comes at 300 ms: hold until 800 ms.
    assert_eq!(
        waiter.on_frame(&ack(0x06, 0x8a), ms(300)),
        Some(AckOutcome::Acked)
    );
    assert!(!waiter.ready(ms(300)));
    assert!(!waiter.ready(ms(799)));
    assert!(waiter.ready(ms(800)));
    assert!(waiter.ready(ms(801)));
}

// The 0.5 s is counted from the ACK, not from the send: the send is 1500 ms before.
#[test]
fn signal_hold_starts_at_the_ack() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    waiter.sent(&signal_write(ALL_LAYERS), ms(0)).unwrap();
    waiter.on_frame(&ack(0x06, 0x8a), ms(1500));
    assert!(!waiter.ready(ms(1999)));
    assert!(waiter.ready(ms(2000)));
}

// A NAK applies nothing, a write of another group needs no hold, and a message that
// has a CFG-SIGNAL key behind a key of another group does hold.
#[test]
fn hold_only_after_an_ack_of_a_signal_write() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    waiter.sent(&signal_write(RAM), ms(0)).unwrap();
    waiter.on_frame(&nak(0x06, 0x8a), ms(10));
    assert!(waiter.ready(ms(10)));

    waiter.sent(&rate_write(), ms(20)).unwrap();
    waiter.on_frame(&ack(0x06, 0x8a), ms(30));
    assert!(waiter.ready(ms(30)));

    let two = valset(
        RAM,
        &[
            (keys::RATE_MEAS.id, raw(ValueSize::Two, 200)),
            (keys::SIGNAL_GPS_ENA.id, raw(ValueSize::Bit, 1)),
        ],
    )
    .unwrap();
    waiter.sent(&two, ms(40)).unwrap();
    waiter.on_frame(&ack(0x06, 0x8a), ms(50));
    assert!(!waiter.ready(ms(549)));
    assert!(waiter.ready(ms(550)));
}

// A VALDEL or VALGET with a CFG-SIGNAL key changes no running signal setting.
#[test]
fn signal_key_in_delete_or_get_needs_no_hold() {
    let mut waiter = AckWaiter::new(TIMEOUT);
    let bbr = Layers {
        ram: false,
        bbr: true,
        flash: false,
    };
    let del = valdel(bbr, &[keys::SIGNAL_GPS_ENA.id]).unwrap();
    waiter.sent(&del, ms(0)).unwrap();
    waiter.on_frame(&ack(0x06, 0x8c), ms(10));
    assert!(waiter.ready(ms(10)));
    let get = valget(Layer::Ram, 0, &[keys::SIGNAL_GPS_ENA.id]).unwrap();
    waiter.sent(&get, ms(20)).unwrap();
    waiter.on_frame(&ack(0x06, 0x8b), ms(30));
    assert!(waiter.ready(ms(30)));
}

// Source: 3.2 (frame layout) and 3.4 (checksum) read by the `FrameReader` of
// `frame.rs`.
#[test]
fn frame_bytes_survive_a_reader() {
    // The frames of this module are good frames for the reader of the module.
    let mut reader = super::super::FrameReader::new();
    reader.push(&rate_write().to_bytes());
    reader.push(&reset(WARM_START, ResetMode::Software).to_bytes());
    assert_eq!(reader.next_frame().unwrap(), rate_write());
    assert_eq!(reader.next_frame().unwrap().id(), 0x04);
    assert_eq!(reader.stats().bad_checksums, 0);
}

// Source of the key tests: UBX-22008968 R01, 6.9.28 Table 51 (page 267): CFG-TMODE-MODE
// 0x20030001 E1; 6.9.8 Table 16 (page 232): CFG-ITFM-ENABLE 0x1041000d L.
#[test]
fn time_mode_and_jamming_monitor_keys() {
    assert_eq!(keys::TMODE_MODE.name, "CFG-TMODE-MODE");
    assert_eq!(keys::TMODE_MODE.id, KeyId::new(0x2003_0001));
    assert_eq!(keys::TMODE_MODE.kind, ValueKind::E1);
    assert_eq!(keys::ITFM_ENABLE.name, "CFG-ITFM-ENABLE");
    assert_eq!(keys::ITFM_ENABLE.id, KeyId::new(0x1041_000d));
    assert_eq!(keys::ITFM_ENABLE.kind, ValueKind::L);
    assert!(keys::ALL.contains(&keys::TMODE_MODE));
    assert!(keys::ALL.contains(&keys::ITFM_ENABLE));
}

// Source of the value names: the Constant and Value columns of Table 23 (DGNSSMODE,
// 6.9.13, page 256), Table 25 (FIXMODE, 6.9.14, page 258), Table 27 (DYNMODEL,
// 6.9.14, page 258) and Table 52 (TMODE-MODE, 6.9.28, page 268), written by hand.
// The page is the number in the footer "Page N of 305", which is also the number of
// the page in the PDF file.
type ValueName = (u64, &'static str);

#[test]
fn value_names_of_the_four_keys() {
    let tables: [(KeyInfo, &[ValueName], u64); 4] = [
        (
            keys::NAVHPG_DGNSSMODE,
            &[(2, "RTK_FLOAT"), (3, "RTK_FIXED")],
            0,
        ),
        (
            keys::NAVSPG_FIXMODE,
            &[(1, "2DONLY"), (2, "3DONLY"), (3, "AUTO")],
            0,
        ),
        (
            keys::NAVSPG_DYNMODEL,
            &[
                (0, "PORT"),
                (2, "STAT"),
                (3, "PED"),
                (4, "AUTOMOT"),
                (5, "SEA"),
                (6, "AIR1"),
                (7, "AIR2"),
                (8, "AIR4"),
                (9, "WRIST"),
                (10, "BIKE"),
                (11, "MOWER"),
                (12, "ESCOOTER"),
            ],
            1,
        ),
        (
            keys::TMODE_MODE,
            &[(0, "DISABLED"), (1, "SURVEY_IN"), (2, "FIXED")],
            3,
        ),
    ];
    for (info, pairs, unlisted) in tables {
        assert_eq!(keys::value_names(info.id), pairs, "{}", info.name);
        for (value, name) in pairs {
            assert_eq!(
                keys::value_name(info.id, *value),
                Some(*name),
                "{}",
                info.name
            );
        }
        assert_eq!(keys::value_name(info.id, unlisted), None, "{}", info.name);
    }
    assert!(keys::value_names(keys::RATE_MEAS.id).is_empty());
    assert_eq!(keys::value_name(keys::RATE_MEAS.id, 0), None);
    assert_eq!(keys::value_name(keys::SIGNAL_GPS_ENA.id, 1), None);
}

// Source: 6.9.23 (page 265: the signal enable items are governed by their
// constellation enable item) and Table 45 (page 265: the Key IDs), written by hand.
#[test]
fn constellation_of_each_signal_key() {
    let pairs: [(u32, u32); 12] = [
        (0x1031_0001, 0x1031_001f), // GPS_L1CA_ENA, GPS_ENA
        (0x1031_0003, 0x1031_001f), // GPS_L2C_ENA, GPS_ENA
        (0x1031_0005, 0x1031_0020), // SBAS_L1CA_ENA, SBAS_ENA
        (0x1031_0007, 0x1031_0021), // GAL_E1_ENA, GAL_ENA
        (0x1031_000a, 0x1031_0021), // GAL_E5B_ENA, GAL_ENA
        (0x1031_000d, 0x1031_0022), // BDS_B1_ENA, BDS_ENA
        (0x1031_000e, 0x1031_0022), // BDS_B2_ENA, BDS_ENA
        (0x1031_0012, 0x1031_0024), // QZSS_L1CA_ENA, QZSS_ENA
        (0x1031_0014, 0x1031_0024), // QZSS_L1S_ENA, QZSS_ENA
        (0x1031_0015, 0x1031_0024), // QZSS_L2C_ENA, QZSS_ENA
        (0x1031_0018, 0x1031_0025), // GLO_L1_ENA, GLO_ENA
        (0x1031_001a, 0x1031_0025), // GLO_L2_ENA, GLO_ENA
    ];
    for (signal, constellation) in pairs {
        assert_eq!(
            keys::constellation_enable(KeyId::new(signal)),
            Some(KeyId::new(constellation)),
            "{signal:#x}"
        );
    }
    for id in [
        0x1031_001f,
        0x1031_0020,
        0x1031_0021,
        0x1031_0022,
        0x1031_0024,
        0x1031_0025,
    ] {
        assert_eq!(keys::constellation_enable(KeyId::new(id)), None, "{id:#x}");
    }
    assert_eq!(keys::constellation_enable(keys::RATE_MEAS.id), None);
}

// Source of the poll tests: 3.10.25.2 (page 96; answer payload: version 1, layer U1,
// position U2, then cfgData, 6.5), 3.9.1 (page 62, ACK-ACK) and 3.9.2 (page 63,
// ACK-NAK) and the rule of the poll type. The answer holds
// CFG-TMODE-MODE (0x20030001, E1) = `mode`; the polls ask for RAM at position 0
// unless a test says otherwise, so that layer (byte) and position differ per case.
fn answer(layer: u8, position: u16, mode: u8) -> Frame {
    let [low, high] = position.to_le_bytes();
    let payload = vec![0x01, layer, low, high, 0x01, 0x00, 0x03, 0x20, mode];
    Frame::new(0x06, 0x8b, payload).unwrap()
}

fn ram_poll() -> ValGetPoll {
    // Sent at 100 ms with the timeout of 2000 ms: the deadline is 2100 ms.
    ValGetPoll::new(Layer::Ram, 0, ms(100), TIMEOUT)
}

fn mode_answer(layer: Layer, position: u16, mode: u64) -> ValGet {
    ValGet {
        layer,
        position,
        items: vec![(keys::TMODE_MODE.id, raw(ValueSize::One, mode))],
    }
}

#[test]
fn poll_answer_then_ack() {
    let mut poll = ram_poll();
    assert!(poll.on_frame(&answer(0, 0, 2)));
    assert_eq!(poll.result(ms(150)), None);
    poll.on_outcome(AckOutcome::Acked);
    assert_eq!(
        poll.result(ms(150)),
        Some(ValGetResult {
            answer: Some(mode_answer(Layer::Ram, 0, 2)),
            outcome: AckOutcome::Acked,
        })
    );
}

#[test]
fn poll_ack_then_answer() {
    let mut poll = ram_poll();
    poll.on_outcome(AckOutcome::Acked);
    // The ACK came first: the poll stays open before the deadline.
    assert_eq!(poll.result(ms(150)), None);
    assert!(poll.on_frame(&answer(0, 0, 1)));
    assert_eq!(
        poll.result(ms(160)),
        Some(ValGetResult {
            answer: Some(mode_answer(Layer::Ram, 0, 1)),
            outcome: AckOutcome::Acked,
        })
    );
}

#[test]
fn poll_nak_ends_the_poll() {
    let mut poll = ram_poll();
    poll.on_outcome(AckOutcome::Rejected);
    assert_eq!(
        poll.result(ms(120)),
        Some(ValGetResult {
            answer: None,
            outcome: AckOutcome::Rejected
        })
    );
}

#[test]
fn poll_no_answer_with_and_without_an_answer() {
    let mut poll = ram_poll();
    assert!(poll.on_frame(&answer(0, 0, 2)));
    poll.on_outcome(AckOutcome::NoAnswer);
    assert_eq!(
        poll.result(ms(2100)),
        Some(ValGetResult {
            answer: Some(mode_answer(Layer::Ram, 0, 2)),
            outcome: AckOutcome::NoAnswer,
        })
    );
    let mut poll = ram_poll();
    assert_eq!(poll.result(ms(2100)), None);
    poll.on_outcome(AckOutcome::NoAnswer);
    assert_eq!(
        poll.result(ms(2100)),
        Some(ValGetResult {
            answer: None,
            outcome: AckOutcome::NoAnswer
        })
    );
}

#[test]
fn poll_ignores_an_answer_of_another_layer_or_position() {
    let mut poll = ram_poll();
    assert!(!poll.on_frame(&answer(1, 0, 1))); // BBR, not RAM
    assert!(!poll.on_frame(&answer(0, 1, 2))); // position 1, not 0
    poll.on_outcome(AckOutcome::Acked);
    assert_eq!(poll.result(ms(2099)), None);
    // The poll with a position takes only that position.
    let mut poll = ValGetPoll::new(Layer::Flash, 7, ms(0), TIMEOUT);
    assert!(!poll.on_frame(&answer(0, 7, 1)));
    assert!(!poll.on_frame(&answer(2, 0, 1)));
    assert!(poll.on_frame(&answer(2, 7, 1)));
}

// The deadline rule: an ACK-ACK with no answer completes the poll at the deadline.
#[test]
fn poll_ack_without_answer_ends_at_the_deadline() {
    let mut poll = ram_poll();
    poll.on_outcome(AckOutcome::Acked);
    assert_eq!(poll.result(ms(2099)), None);
    let want = ValGetResult {
        answer: None,
        outcome: AckOutcome::Acked,
    };
    assert_eq!(poll.result(ms(2100)), Some(want.clone()));
    assert_eq!(poll.result(ms(2101)), Some(want));
}

#[test]
fn poll_ignores_other_frames_and_a_second_answer() {
    let mut poll = ram_poll();
    // The poll itself (version 0), a payload that ends inside the value (CFG-RATE-MEAS,
    // 0x30210001, has 2 bytes and 1 follows), a frame of another id and an ACK are not
    // answers.
    let own = valget(Layer::Ram, 0, &[keys::TMODE_MODE.id]).unwrap();
    assert!(!poll.on_frame(&own));
    let cut = Frame::new(
        0x06,
        0x8b,
        vec![0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x21, 0x30, 0xc8],
    )
    .unwrap();
    assert!(!poll.on_frame(&cut));
    assert!(!poll.on_frame(&ack(0x06, 0x8b)));
    assert!(!poll.on_frame(&Frame::new(0x06, 0x8a, vec![0x01, 0x00, 0x00, 0x00]).unwrap()));
    assert!(poll.on_frame(&answer(0, 0, 1)));
    assert!(!poll.on_frame(&answer(0, 0, 2)));
    poll.on_outcome(AckOutcome::Acked);
    assert_eq!(
        poll.result(ms(200)).and_then(|result| result.answer),
        Some(mode_answer(Layer::Ram, 0, 1))
    );
}

// 6.9.11 of UBX-22008968 R01: CFG-MSGOUT-UBX_NAV_SVIN_USB is 0x2091008b, U1.
#[test]
fn the_survey_output_key_is_as_in_the_document() {
    let key = keys::MSGOUT_UBX_NAV_SVIN_USB;
    assert_eq!(key.name, "CFG-MSGOUT-UBX_NAV_SVIN_USB");
    assert_eq!(key.id, KeyId::new(0x2091_008b));
    assert_eq!(key.kind, ValueKind::U1);
    assert_eq!((key.scale, key.unit), (None, None));
    assert!(keys::info(key.id).is_none());
}
