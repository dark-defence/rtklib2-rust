//! Legacy encoder against pinned C output. See `testdata/reference/commands.txt`,
//! "Legacy encoder reference runs". Ordered whole bytes include headers, source
//! slots, fields, padding and CRC. Each assert message starts with id of its check;
//! search id in this file to find check.
//! Mixed MSM fields follow KD-RW11 of `rtklib2_formats::rtcm3::Rtcm3Encoder` for
//! missing source phase; every legacy byte and unaffected MSM byte still equals C.

mod common;
mod convbin;
pub mod rtcm3_encoding;

use rtcm3_encoding::{
    STR1, check_str1_frame, fields, legacy_fields, rinex_epochs, rinex_epochs_with_options,
    seed_str1_channels, ubx_epochs,
};
use rtklib2_core::obs::{ObsEpoch, SignalObs};
use rtklib2_core::sat::System;
use rtklib2_core::signal::{Code, CodeOptions};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::Error;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Encoder, Rtcm3Frame, Rtcm3Output};

const NUMBERS: [u16; 8] = [1001, 1002, 1003, 1004, 1009, 1010, 1011, 1012];

fn encoder(station: u16) -> Rtcm3Encoder {
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_station_id(station).unwrap();
    encoder
}

fn assert_stream(actual: &[Rtcm3Frame], file: &str, tag: &str) {
    assert_stream_with(actual, file, tag, |i, actual, expected| {
        assert_eq!(
            actual.to_bytes(),
            expected.to_bytes(),
            "{tag} C bytes frame {i}"
        );
    });
}

fn assert_stream_with(
    actual: &[Rtcm3Frame],
    file: &str,
    tag: &str,
    mut compare: impl FnMut(usize, &Rtcm3Frame, &Rtcm3Frame),
) {
    let (expected, reader) = common::read_rtcm3_frames(&common::read_bytes(file), 37);
    assert_eq!(reader.stats().bad_crc, 0, "{tag} C CRC");
    assert_eq!(actual.len(), expected.len(), "{tag} C frame count");
    for (i, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
        compare(i, actual, expected);
        if NUMBERS.contains(&actual.number()) {
            let fields = legacy_fields(actual);
            assert_eq!(fields.number, actual.number(), "{tag} number");
        }
    }
}

/// Made-up source-slot rule values, not received data. Phase residual: 10 cycles. C
/// fields and units. No expected encoder byte supplies input.
fn rule_epoch(seconds: f64) -> ObsEpoch {
    let p = 299_792.458 * 70.0 + 100.0;
    let signals = [
        (Code::L1C, 0, 1_575_420_000.0),
        (Code::L2W, 1, 1_227_600_000.0),
    ]
    .into_iter()
    .map(|(code, slot, frequency)| SignalObs {
        code,
        source_slot: Some(slot),
        pseudorange: Some(p + slot as f64),
        phase: Some(p / (299_792_458.0 / frequency) + 10.0),
        doppler: Some(-100.0),
        snr: Some(42.0),
        lli: 0,
        ..SignalObs::new(code)
    })
    .collect();
    ObsEpoch {
        time: Time::from_gps_week(2400, seconds).unwrap(),
        satellites: vec![convbin::sat_obs(System::Gps, 1, signals)],
        code_selection: None,
    }
}

/// Errors and sync of the legacy encoder interface. RTKLIB-EX reports a failed
/// encoding by its return value, with no error kind; the typed errors are the rule
/// of rtklib2 (no C value) for `Rtcm3Encoder::encode`.
#[test]
fn public_encoder_builds_legacy_messages() {
    let mut encoder = Rtcm3Encoder::default();
    for number in NUMBERS {
        assert!(
            matches!(encoder.encode(number, false), Err(Error::Rtcm3 { number: found, .. }) if found == number),
            "LA absent input"
        );
    }
    let epoch = rule_epoch(1000.0);
    encoder.set_observations(epoch.clone()).unwrap();
    let before = encoder.encode(1004, false).unwrap().to_bytes();
    let mut invalid = epoch.clone();
    for signal in &mut invalid.satellites[0].signals {
        signal.source_slot = None;
    }
    assert!(
        matches!(
            encoder.set_observations(invalid.clone()),
            Err(Error::Rtcm3 { number: 0, .. })
        ),
        "LA missing provenance"
    );
    invalid.satellites[0].signals[0].source_slot = Some(7);
    assert!(
        matches!(
            encoder.set_observations(invalid),
            Err(Error::Rtcm3 { number: 0, .. })
        ),
        "LA invalid slot"
    );
    assert_eq!(
        encoder.encode(1004, false).unwrap().to_bytes(),
        before,
        "LA bad assignment keeps input/history"
    );
    for number in NUMBERS {
        let frame = encoder.encode(number, true).unwrap();
        let fields = legacy_fields(&frame);
        assert_eq!(fields.number, number, "LA requested kind");
        assert!(fields.sync, "LA supplied sync");
        assert_eq!(
            fields.records.len(),
            usize::from(number < 1009),
            "LA eligible system"
        );
    }
    let mut empty = epoch;
    empty.satellites.clear();
    encoder.set_observations(empty).unwrap();
    for number in NUMBERS {
        assert!(
            legacy_fields(&encoder.encode(number, false).unwrap())
                .records
                .is_empty(),
            "LA stored empty epoch"
        );
    }
}

#[test]
fn ubx_legacy_frames_equal_c_str2str() {
    let epochs = ubx_epochs();
    assert_eq!(epochs.len(), 242, "LU source epochs");
    for number in [1001, 1002, 1003, 1004] {
        let mut encoder = encoder(611);
        let actual: Vec<_> = epochs
            .iter()
            .map(|epoch| {
                encoder.set_observations(epoch.clone()).unwrap();
                encoder.encode(number, false).unwrap()
            })
            .collect();
        assert_stream(
            &actual,
            &format!("reference/legacy_ubx_{number}.rtcm3"),
            "LU",
        );
    }
}

#[test]
fn str1_legacy_frames_equal_c_rnx2rtcm() {
    let epochs = rinex_epochs(STR1);
    assert_eq!(epochs.len(), 120, "LR source epochs");
    for number in NUMBERS {
        let mut encoder = encoder(611);
        seed_str1_channels(&mut encoder);
        let actual: Vec<_> = epochs
            .iter()
            .map(|epoch| {
                encoder.set_observations(epoch.clone()).unwrap();
                encoder.encode(number, false).unwrap()
            })
            .collect();
        assert_stream(
            &actual,
            &format!("reference/legacy_str1_{number}.rtcm3"),
            "LR",
        );
    }
}

#[test]
fn legacy_chain_keeps_sync_and_order() {
    let epochs = rinex_epochs(STR1);
    let mut encoder = encoder(611);
    seed_str1_channels(&mut encoder);
    let mut actual = Vec::new();
    for epoch in epochs {
        encoder.set_observations(epoch).unwrap();
        for (i, number) in NUMBERS.into_iter().enumerate() {
            actual.push(encoder.encode(number, i + 1 < NUMBERS.len()).unwrap());
        }
    }
    assert_stream(&actual, "reference/legacy_str1_chain.rtcm3", "LC");
}

#[test]
fn str1_code_priority_overrides_equal_c() {
    for (system, code, number, name) in [
        (System::Gps, Code::L1W, 1004, "gl1w"),
        (System::Glonass, Code::L2P, 1012, "rl2p"),
    ] {
        let mut options = CodeOptions::default();
        assert!(options.choose(system, code), "LO explicit code priority");
        let epochs = rinex_epochs_with_options(STR1, &options);
        assert_eq!(
            epochs
                .iter()
                .flat_map(|epoch| &epoch.satellites)
                .filter(|record| record.signals.is_empty())
                .count(),
            if system == System::Gps { 24 } else { 15 },
            "LO all-rejected C slots keep satellite"
        );
        assert!(
            epochs
                .iter()
                .flat_map(|epoch| &epoch.satellites)
                .filter(|record| record.signals.is_empty())
                .all(|record| record.satellite.system() == system),
            "LO no other system loses signals"
        );
        let mut encoder = encoder(611);
        seed_str1_channels(&mut encoder);
        let actual: Vec<_> = epochs
            .into_iter()
            .map(|epoch| {
                encoder.set_observations(epoch).unwrap();
                encoder.encode(number, false).unwrap()
            })
            .collect();
        assert_stream(
            &actual,
            &format!("reference/legacy_str1_{name}_{number}.rtcm3"),
            "LO",
        );
    }
}

#[test]
fn msm_and_legacy_share_c_history() {
    let mut encoder = encoder(611);
    seed_str1_channels(&mut encoder);
    let mut actual = Vec::new();
    let epochs = rinex_epochs(STR1);
    let (standalone, _) =
        common::read_rtcm3_frames(&common::read_bytes("reference/msm_str1_7.rtcm3"), 37);
    let standalone_phases: std::collections::BTreeMap<_, _> = standalone
        .iter()
        .flat_map(|frame| {
            let view = fields(frame);
            view.cells
                .into_iter()
                .map(move |(key, cell)| ((view.number, view.time, key), cell[1]))
        })
        .collect();
    let mut source_indexes = Vec::new();
    let list = [1077, 1001, 1004, 1077, 1087, 1009, 1012, 1087];
    for (i, epoch) in epochs.iter().enumerate() {
        encoder.set_observations(epoch.clone()).unwrap();
        encoder.set_issue_of_data_station((i + 1) as u8);
        for (j, number) in list.into_iter().enumerate() {
            if number >= 1070 {
                actual.extend(encoder.encode_msm(number, j + 1 < list.len()).unwrap());
            } else {
                actual.push(encoder.encode(number, true).unwrap());
            }
            source_indexes.resize(actual.len(), i);
        }
    }
    let (mut changed_cells, mut changed_frames, mut legacy, mut unchanged_msm) = (0, 0, 0, 0);
    assert_stream_with(
        &actual,
        "reference/legacy_str1_mixed.rtcm3",
        "LH",
        |i, actual, expected| {
            if NUMBERS.contains(&expected.number()) {
                assert_eq!(
                    actual.to_bytes(),
                    expected.to_bytes(),
                    "LH C bytes frame {i}"
                );
                legacy += 1;
            } else {
                let original = fields(expected);
                for (&key, cell) in &original.cells {
                    assert_eq!(
                        cell[1],
                        standalone_phases[&(original.number, original.time, key)],
                        "LH original mixed phase equals standalone C field"
                    );
                }
                let index = source_indexes[i];
                let count = check_str1_frame(
                    actual,
                    expected,
                    index,
                    &epochs[index],
                    &format!("LH C bytes frame {i}"),
                );
                changed_cells += count;
                changed_frames += usize::from(count != 0);
                unchanged_msm += usize::from(count == 0);
            }
        },
    );
    assert_eq!(
        (changed_cells, changed_frames),
        (86, 76),
        "LH exact missing-source census across repeated MSM calls"
    );
    assert_eq!(
        (legacy, unchanged_msm),
        (480, 598),
        "LH legacy and unaffected MSM stay directly equal to C"
    );
}

#[test]
fn delayed_legacy_lock_uses_prior_msm_epochs() {
    let mut encoder = encoder(611);
    let mut actual = Vec::new();
    for epoch in ubx_epochs() {
        // C stream interval, tolerance .025 s.
        let scheduled = (epoch.time.to_gps_week().1 + 0.025) % 10.0 <= 0.05;
        encoder.set_observations(epoch).unwrap();
        actual.extend(encoder.encode_msm(1077, scheduled).unwrap());
        if scheduled {
            actual.push(encoder.encode(1004, false).unwrap());
        }
    }
    assert_stream(&actual, "reference/legacy_ubx_mixed.rtcm3", "LH");
    let first = legacy_fields(&actual[6]);
    assert_eq!(first.records[0].prn, 18, "LH C delayed G18");
    assert_eq!(
        first.records[0].lock, 5,
        "LH C positive lock before first legacy call"
    );
}

/// This is known difference KD-RW10 of `rtklib2_formats::rtcm3::Rtcm3Encoder`: a legacy
/// value outside the 32-bit integer gives an error, no frame and no change of history.
/// RTKLIB-EX casts it with an undefined result, so no C value exists. Expected values
/// follow the rule of rtklib2.
#[test]
fn undefined_legacy_cast_is_typed_and_history_atomic() {
    let mut encoder = encoder(611);
    let mut initial = rule_epoch(1000.0);
    let second = convbin::sat_obs(System::Gps, 2, initial.satellites[0].signals.clone());
    initial.satellites.push(second);
    encoder.set_observations(initial.clone()).unwrap();
    encoder.encode(1077, false).unwrap();
    let mut control = encoder.clone();
    let mut bad = initial.clone();
    bad.time = bad.time + 5.0;
    bad.satellites[0].signals[0].lli = 1;
    bad.satellites[1].signals[0].pseudorange = Some(1e300);
    encoder.set_observations(bad).unwrap();
    assert!(
        matches!(
            encoder.encode(1004, false),
            Err(Error::Rtcm3 { number: 1004, .. })
        ),
        "LA undefined C cast"
    );
    initial.time = initial.time + 10.0;
    encoder.set_observations(initial.clone()).unwrap();
    control.set_observations(initial).unwrap();
    assert_eq!(
        encoder.encode(1077, false).unwrap().to_bytes(),
        control.encode(1077, false).unwrap().to_bytes(),
        "LA failed legacy call keeps shared phase/lock history"
    );
}

/// No C binary in tests. Fresh opt-in files let the same generated bytes reach C
/// convbin under the recorded public commands; create_new prevents an overwrite.
fn export_stream(name: &str, frames: &[Rtcm3Frame]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(folder) = std::env::var_os("RTKLIB2_LEGACY_EXPORT") {
        assert!(!folder.is_empty(), "LB nonempty export folder");
        let folder = std::path::Path::new(&folder);
        assert!(folder.is_dir(), "LB existing export folder");
        let file = std::fs::File::create_new(folder.join(name))?;
        let mut writer = std::io::BufWriter::new(file);
        for frame in frames {
            writer.write_all(&frame.to_bytes())?;
        }
        writer.flush()?;
    }
    Ok(())
}

fn check_readback(frames: &[Rtcm3Frame], file: &str, start: [f64; 6], count: usize) {
    let c = convbin::read_obs_304(&common::testdata(file));
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(CalendarFields::from_raw(start)).unwrap());
    let mut epochs = Vec::new();
    for frame in frames {
        if let Rtcm3Output::Epoch(mut epoch) = decoder.decode_frame(frame).unwrap() {
            // Same explicit SBAS exclusion as recorded C convbin -y S.
            epoch
                .satellites
                .retain(|record| record.satellite.system() != System::Sbas);
            epochs.push(epoch);
        }
    }
    let scanned = convbin::scanned_types_304(&epochs);
    let (written, shared) = convbin::written_epochs_304(&epochs, &c.types);
    assert_eq!(shared, 0, "LB one signal per final slot");
    assert_eq!(written.len(), c.epochs.len(), "LB all C epochs");
    convbin::compare_observations_304(&written, &c, &scanned);
    let mut tokens = 0;
    for (epoch, expected) in written.iter().zip(&c.epochs) {
        for (record, fields) in epoch.satellites.iter().zip(&expected.fields) {
            let codes = convbin::slot_codes(&record.slots);
            for (name, expected) in c.types_of(record.satellite.system()).iter().zip(fields) {
                let signal =
                    convbin::rinex3_slot(&codes, name).and_then(|j| record.slots[j].as_ref());
                let value = signal.and_then(|signal| {
                    convbin::signal_kind_value(signal, name.chars().next().unwrap())
                });
                assert_eq!(
                    value.map(|v| format!("{v:.3}")),
                    expected.value.map(|v| format!("{v:.3}")),
                    "LB exact C numeric/blank token {name}"
                );
                tokens += 1;
            }
        }
    }
    assert_eq!(tokens, count, "LB exact C token count");
}

#[test]
fn legacy_public_readback_matches_c() -> std::io::Result<()> {
    let (original, _) = common::read_rtcm3_frames(&common::read_bytes("rtcm/testglo.rtcm3"), 23);
    let station = original
        .iter()
        .find(|frame| frame.number() == 1005)
        .unwrap()
        .clone();
    let mut ubx = vec![station];
    let mut encoder = encoder(0);
    for epoch in ubx_epochs() {
        encoder.set_observations(epoch).unwrap();
        ubx.push(encoder.encode(1004, false).unwrap());
    }
    assert_stream(&ubx[1..], "reference/legacy_ubx_station0_1004.rtcm3", "LB");
    check_readback(
        &ubx,
        "reference/legacy_ubx_1004_304.obs",
        [2008.0, 5.0, 26.0, 5.0, 59.0, 24.0],
        6534,
    );
    let mut encoder = self::encoder(611);
    seed_str1_channels(&mut encoder);
    let mut str1 = vec![encoder.encode(1005, false).unwrap()];
    for epoch in rinex_epochs(STR1) {
        encoder.set_observations(epoch).unwrap();
        str1.push(encoder.encode(1004, true).unwrap());
        str1.push(encoder.encode(1012, false).unwrap());
    }
    assert_stream(&str1, "reference/legacy_str1_dual.rtcm3", "LB");
    check_readback(
        &str1,
        "reference/legacy_str1_dual_304.obs",
        [2026.0, 10.0, 27.0, 0.0, 0.0, 0.0],
        14832,
    );
    export_stream("legacy_ubx_input.rtcm3", &ubx)?;
    export_stream("legacy_str1_input.rtcm3", &str1)
}

/// C updates both lock-time slots even when their fields are not written.
/// Assertions observe public frames only.
#[test]
fn hidden_l2_and_slot_history_survive_input_and_kind_changes() {
    let mut encoder = encoder(611);
    let mut epoch = rule_epoch(1000.0);
    encoder.set_observations(epoch.clone()).unwrap();
    encoder.encode(1001, false).unwrap();
    epoch.time = epoch.time + 5.0;
    epoch.satellites[0].signals[1].code = Code::L2P;
    encoder.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        legacy_fields(&encoder.encode(1004, false).unwrap()).records[0]
            .l2
            .as_ref()
            .unwrap()
            .lock,
        5,
        "LH L1-only call started L2; replacement code keeps same slot"
    );
    epoch.time = epoch.time + 5.0;
    let mut hidden = epoch.clone();
    hidden.satellites[0].signals[1].pseudorange = None;
    hidden.satellites[0].signals[1].phase = None;
    hidden.satellites[0].signals[1].lli = 1;
    encoder.set_observations(hidden).unwrap();
    encoder.encode(1001, false).unwrap();
    epoch.time = epoch.time + 3.0;
    encoder.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        legacy_fields(&encoder.encode(1004, false).unwrap()).records[0]
            .l2
            .as_ref()
            .unwrap()
            .lock,
        3,
        "LH hidden missing-measurement L2 slip resets shared slot"
    );
    let mut hole = epoch.clone();
    hole.time = hole.time + 2.0;
    hole.satellites[0].signals[1].source_slot = None;
    encoder.set_observations(hole).unwrap();
    encoder.encode(1001, false).unwrap();
    epoch.time = epoch.time + 7.0;
    encoder.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        legacy_fields(&encoder.encode(1004, false).unwrap()).records[0]
            .l2
            .as_ref()
            .unwrap()
            .lock,
        10,
        "LH hole does not clear lock start"
    );
    let mut empty = epoch.clone();
    empty.satellites.clear();
    empty.time = empty.time + 5.0;
    encoder.set_observations(empty).unwrap();
    encoder.encode(1001, false).unwrap();
    epoch.time = epoch.time + 10.0;
    encoder.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        legacy_fields(&encoder.encode(1004, false).unwrap()).records[0]
            .l2
            .as_ref()
            .unwrap()
            .lock,
        20,
        "LH reappearing satellite keeps start"
    );
    let mut reversed = epoch.clone();
    reversed.time = reversed.time - 21.0;
    encoder.set_observations(reversed).unwrap();
    assert_eq!(
        legacy_fields(&encoder.encode(1004, false).unwrap()).records[0]
            .l2
            .as_ref()
            .unwrap()
            .lock,
        0,
        "LH reversed time gives zero indicator"
    );
    epoch.time = epoch.time + 1.0;
    encoder.set_observations(epoch.clone()).unwrap();
    encoder.set_station_id(42).unwrap();
    for number in [1004, 1003, 1004] {
        assert_eq!(
            legacy_fields(&encoder.encode(number, false).unwrap()).records[0]
                .l2
                .as_ref()
                .unwrap()
                .lock,
            21,
            "LH repeated kinds/station/reverse do not reset start"
        );
    }
    let mut clone = encoder.clone();
    let mut slipped = epoch.clone();
    slipped.time = slipped.time + 9.0;
    slipped.satellites[0].signals[1].lli = 1;
    encoder.set_observations(slipped).unwrap();
    encoder.encode(1001, false).unwrap();
    epoch.time = epoch.time + 1.0;
    clone.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        legacy_fields(&clone.encode(1004, false).unwrap()).records[0]
            .l2
            .as_ref()
            .unwrap()
            .lock,
        22,
        "LH clone has independent owned history"
    );
    let mut fresh = self::encoder(42);
    fresh.set_observations(epoch).unwrap();
    assert_eq!(
        legacy_fields(&fresh.encode(1004, false).unwrap()).records[0]
            .l2
            .as_ref()
            .unwrap()
            .lock,
        0,
        "LH new resets history"
    );
}

#[test]
fn legacy_calls_keep_later_msm_phase_offsets_for_both_systems() {
    for system in [System::Gps, System::Glonass] {
        let mut epoch = rule_epoch(1000.0);
        epoch.satellites[0].satellite = convbin::satellite(system, 1);
        for signal in &mut epoch.satellites[0].signals {
            signal.lli = 1;
        }
        let mut encoder = encoder(611);
        if system == System::Glonass {
            encoder
                .set_glonass_channel(epoch.satellites[0].satellite, 0)
                .unwrap();
        }
        encoder.set_observations(epoch.clone()).unwrap();
        let msm = if system == System::Gps { 1077 } else { 1087 };
        encoder.encode(msm, false).unwrap();
        let mut control = encoder.clone();
        for signal in &mut epoch.satellites[0].signals {
            signal.lli = 0;
        }
        encoder.set_observations(epoch.clone()).unwrap();
        control.set_observations(epoch.clone()).unwrap();
        for number in if system == System::Gps {
            [1001, 1004]
        } else {
            [1009, 1012]
        } {
            encoder.encode(number, true).unwrap();
        }
        epoch.time = epoch.time + 1.0;
        encoder.set_observations(epoch.clone()).unwrap();
        control.set_observations(epoch).unwrap();
        assert_eq!(
            encoder.encode(msm, false).unwrap().to_bytes(),
            control.encode(msm, false).unwrap().to_bytes(),
            "LH legacy leaves later public MSM phase/lock unchanged"
        );
    }
}

/// Legacy calls after an epoch with 64 active cells (KD-RW9 of
/// `rtklib2_formats::rtcm3::Rtcm3Encoder`) leave the MSM history of the 63-cell cells
/// unchanged; the compared cell lies in the 63-cell control of the stored runs.
#[test]
fn legacy_keeps_active_sixty_four_msm_slot_history() {
    let expected = rtcm3_encoding::controls(7);
    let mut encoder = encoder(611);
    for (i, epoch) in rinex_epochs("reference/msm_cells64_history.rnx")
        .into_iter()
        .enumerate()
    {
        encoder.set_observations(epoch).unwrap();
        encoder.set_issue_of_data_station((i + 1) as u8);
        let frame = encoder
            .encode(if i == 0 { 1071 } else { 1077 }, false)
            .unwrap();
        let actual = rtcm3_encoding::fields(&frame);
        if i != 0 {
            assert_eq!(
                actual.cells[&(16, 23)],
                expected[i].cells[&(16, 23)],
                "LH C control for slot 2 metadata/phase after active 64 and legacy calls"
            );
        }
        encoder.encode(1001, true).unwrap();
        encoder.encode(1004, false).unwrap();
    }
}

#[test]
fn source_order_cap_sbas_and_empty_family_follow_c() {
    let mut epoch = rule_epoch(1000.0);
    let record = epoch.satellites[0].clone();
    epoch.satellites = vec![convbin::sat_obs(System::Galileo, 1, record.signals.clone()); 100];
    for prn in (1..=32).rev() {
        epoch
            .satellites
            .push(convbin::sat_obs(System::Gps, prn, record.signals.clone()));
    }
    epoch.satellites.last_mut().unwrap().signals[0].pseudorange = Some(1e300);
    let mut encoder = encoder(611);
    encoder.set_observations(epoch).unwrap();
    let fields = legacy_fields(&encoder.encode(1004, true).unwrap());
    assert_eq!(
        fields
            .records
            .iter()
            .map(|record| record.prn)
            .collect::<Vec<_>>(),
        (2..=32).rev().collect::<Vec<_>>(),
        "LS first 31 after filtering; no MAXOBS or sort, ignored bad record beyond cap"
    );
    assert!(fields.sync, "LS supplied chain bit retained");
    let empty = legacy_fields(&encoder.encode(1012, false).unwrap());
    assert!(
        empty.records.is_empty() && !empty.sync,
        "LS final requested empty family has sync 0"
    );
    let mut epoch = rule_epoch(1000.0);
    epoch.satellites = vec![
        convbin::sat_obs(System::Gps, 4, record.signals.clone()),
        convbin::sat_obs(System::Sbas, 129, record.signals.clone()),
        convbin::sat_obs(System::Gps, 7, record.signals),
    ];
    encoder.set_observations(epoch).unwrap();
    assert_eq!(
        legacy_fields(&encoder.encode(1001, false).unwrap())
            .records
            .iter()
            .map(|record| record.prn)
            .collect::<Vec<_>>(),
        [4, 49, 7],
        "LS source order and SBAS PRN minus 80"
    );
}

#[test]
fn glonass_channel_lookup_filters_before_cap_and_history() {
    let mut epoch = rule_epoch(1000.0);
    let signals = epoch.satellites[0].signals.clone();
    let known = convbin::satellite(System::Glonass, 1);
    let unknown = convbin::satellite(System::Glonass, 2);
    epoch.satellites = vec![convbin::sat_obs(System::Glonass, 2, signals.clone())];
    epoch.satellites[0].signals[0].pseudorange = Some(1e300);
    epoch.satellites.extend(vec![
        convbin::sat_obs(System::Glonass, 1, signals.clone());
        32
    ]);
    epoch.satellites.last_mut().unwrap().signals[0].pseudorange = Some(1e300);
    let mut encoder = encoder(611);
    encoder.set_glonass_channel(known, 7).unwrap();
    encoder.set_observations(epoch).unwrap();
    let fields = legacy_fields(&encoder.encode(1012, false).unwrap());
    assert_eq!(
        fields.records.len(),
        31,
        "LG unknown channel excluded before count/cap"
    );
    assert!(
        fields
            .records
            .iter()
            .all(|record| record.prn == 1 && record.fcn == Some(14) && record.phase != -524_288),
        "LG legacy affine wavelength accepts positive channel above 6"
    );
    // Channel 7: frequencies 1605937500/1249062500 Hz, about 373.35507515 units per
    // cycle on the first band. The first fold is about -1725.1795 cycles, below the
    // field, so it gets one rollover: floor((-1725.1795 + 1500) * 373.35507515 + 0.5)
    // = -84072 (`KD-RW14` of `Rtcm3Encoder`). The second word -418661 fits and stays.
    // Derived rule values.
    assert_eq!(
        (
            fields.records[0].phase,
            fields.records[0].l2.as_ref().unwrap().phase
        ),
        (-84_072, -418_661),
        "LG exact affine wavelengths and one rollover above physical channel range"
    );
    let mut epoch = rule_epoch(1010.0);
    epoch.satellites = vec![
        convbin::sat_obs(System::Glonass, 2, signals.clone()),
        convbin::sat_obs(System::Glonass, 1, signals.clone()),
    ];
    encoder.set_glonass_channel(unknown, 0).unwrap();
    encoder.set_observations(epoch).unwrap();
    let fields = legacy_fields(&encoder.encode(1012, false).unwrap());
    assert_eq!(
        fields.records[0].lock, 0,
        "LG unknown record did not start lock history"
    );
    assert_eq!(fields.records[1].lock, 10, "LG known history retained");
    let navigation = common::gmsd7_navigation();
    let ephemeris = navigation.glonass_ephemerides()[0].clone();
    let sat = ephemeris.satellite;
    let channel = ephemeris.channel;
    encoder.set_glonass_ephemeris(ephemeris);
    let ephemeris_frame = encoder.encode(1020, false).unwrap().to_bytes();
    encoder.set_glonass_channel(sat, 7).unwrap();
    let mut epoch = rule_epoch(1020.0);
    epoch.satellites[0].satellite = sat;
    encoder.set_observations(epoch).unwrap();
    assert_eq!(
        legacy_fields(&encoder.encode(1012, false).unwrap()).records[0].fcn,
        Some((channel + 7) as u32),
        "LG ephemeris wins table conflict"
    );
    assert_eq!(
        encoder.encode(1020, false).unwrap().to_bytes(),
        ephemeris_frame,
        "LG legacy encode preserves ephemeris state"
    );
}

#[test]
fn exact_source_slots_ignore_selection_band_and_raw_fallback() {
    let mut epoch = rule_epoch(1000.0);
    let mut extra = epoch.satellites[0].signals[0].clone();
    extra.source_slot = Some(4);
    extra.pseudorange = Some(41_000_000.0);
    epoch.satellites[0].signals[0].source_slot = None;
    epoch.satellites[0].signals.push(extra);
    for selection in [
        None,
        Some(rtklib2_core::obs::CodeSelection::default()),
        Some(rtklib2_core::obs::CodeSelection::decoder_slots()),
    ] {
        epoch.code_selection = selection;
        let mut encoder = encoder(611);
        encoder.set_observations(epoch.clone()).unwrap();
        let fields = legacy_fields(&encoder.encode(1004, false).unwrap());
        assert_eq!(
            fields.records[0].pseudorange, 0,
            "LS raw/extra value cannot fill primary hole"
        );
        assert_eq!(
            fields.records[0].l2.as_ref().unwrap().difference,
            -8192,
            "LS P1 invalid without primary P0"
        );
    }
    let mut epoch = rule_epoch(1000.0);
    epoch.satellites[0].signals[0].code = Code::L5Q;
    epoch.satellites[0].signals[0].pseudorange = Some(0.01);
    epoch.satellites[0].signals[0].phase = Some(1.0);
    let mut final_claim = epoch.clone();
    epoch.satellites[0].signals.reverse();
    let mut earlier = epoch.satellites[0].signals[1].clone();
    earlier.pseudorange = Some(3.0);
    epoch.satellites[0].signals.insert(0, earlier);
    let mut encoder = encoder(611);
    let mut control = self::encoder(611);
    encoder.set_observations(epoch).unwrap();
    control.set_observations(final_claim.clone()).unwrap();
    assert_eq!(
        encoder.encode(1004, false).unwrap().to_bytes(),
        control.encode(1004, false).unwrap().to_bytes(),
        "LS vector order is not slot, last duplicate claimant wins"
    );
    let fields = legacy_fields(&control.encode(1004, false).unwrap());
    assert_eq!(
        fields.records[0].phase, 341,
        "LS original slot uses GPS L1 wavelength despite L5 code"
    );
    final_claim.satellites[0].signals[0].snr = Some(64.0);
    final_claim.satellites[0].signals[0].phase = Some(-1700.0);
    final_claim.satellites[0].signals[0].pseudorange = Some(0.001);
    control.set_observations(final_claim).unwrap();
    let fields = legacy_fields(&control.encode(1004, false).unwrap());
    assert_eq!(
        fields.records[0].cnr,
        Some(255),
        "LS CNR above the field is the largest value (KD-RW13)"
    );
    // The fold gives -1700 cycles, below the field. One rollover more gives -200 cycles:
    // floor(-200 * 380.58734559673 + 0.5) = -76117 (`KD-RW14` of `Rtcm3Encoder`).
    assert_eq!(
        fields.records[0].phase, -76_117,
        "LS phase below the field moves by 1500 cycles (KD-RW14)"
    );
}

#[test]
fn decoder_slot_controls_keep_legacy_primary_values() {
    let source = rtcm3_encoding::choice_input();
    let (source_frames, _) = common::read_rtcm3_frames(&source, 31);
    for (case, options) in [
        ("default", ""),
        ("code_options", "-GL2X -RL1P"),
        ("absent_code", "-GL1W"),
    ] {
        let (expected, _) = common::read_rtcm3_frames(
            &common::read_bytes(&format!("reference/decoder_slots/{case}/legacy.rtcm3")),
            29,
        );
        let expected: Vec<_> = expected
            .iter()
            .map(legacy_fields)
            .filter(|frame| !frame.records.is_empty())
            .collect();
        let mut decoder = common::gmsd7_decoder(options);
        let mut encoder = encoder(0);
        let mut count = 0;
        for frame in &source_frames {
            if let Rtcm3Output::Epoch(epoch) = decoder.decode_frame(frame).unwrap() {
                if epoch.satellites.is_empty() {
                    continue;
                }
                let number = if epoch.satellites[0].satellite.system() == System::Gps {
                    1004
                } else {
                    1012
                };
                for record in &epoch.satellites {
                    if let Some(channel) = decoder.glonass_channel(record.satellite) {
                        encoder
                            .set_glonass_channel(record.satellite, channel)
                            .unwrap();
                    }
                }
                encoder.set_station_id(decoder.station_id()).unwrap();
                encoder
                    .set_observations(epoch)
                    .unwrap_or_else(|error| panic!("LD source {case} epoch {count}: {error:?}"));
                let actual = legacy_fields(&encoder.encode(number, false).unwrap());
                let c = &expected[count];
                assert_eq!(actual.number, c.number, "LD C family order");
                assert_eq!(actual.station, c.station, "LD C source station");
                assert_eq!(
                    actual.records.len(),
                    c.records.len(),
                    "LD C satellite count"
                );
                // Section's C clock was unseeded. Compare stable source field controls,
                // not headers, lock elapsed or phase history under unmatched clock.
                for (actual, c) in actual.records.iter().zip(&c.records) {
                    assert_eq!(
                        (
                            actual.prn,
                            actual.code,
                            actual.fcn,
                            actual.pseudorange,
                            actual.ambiguity,
                            actual.cnr
                        ),
                        (c.prn, c.code, c.fcn, c.pseudorange, c.ambiguity, c.cnr),
                        "LD C primary P/code/CNR fields"
                    );
                    let a = actual.l2.as_ref().unwrap();
                    let b = c.l2.as_ref().unwrap();
                    assert_eq!(
                        (a.code, a.difference, a.cnr),
                        (b.code, b.difference, b.cnr),
                        "LD C L2 fields including invalid P1 when P0 absent"
                    );
                }
                count += 1;
            }
        }
        assert_eq!(count, 514, "LD all nonempty C field controls");
    }
}

/// Expected wavelength, with GLO channel or fixed GPS/SBAS frequencies (the C rule
/// and its constants).
fn expected_wavelength(slot: usize, channel: Option<f64>) -> f64 {
    let frequency = if let Some(channel) = channel {
        if slot == 0 {
            1_602_000_000.0 + 562_500.0 * channel
        } else {
            1_246_000_000.0 + 437_500.0 * channel
        }
    } else if slot == 0 {
        1_575_420_000.0
    } else {
        1_227_600_000.0
    };
    299_792_458.0 / frequency
}

/// Section's source-preservation bounds, separate from exact C bit/token checks.
/// gamma(n)=n*EPSILON/(1-n*EPSILON); counts bound both reconstruction paths.
fn source_preservation(
    file: &str,
    source: &[ObsEpoch],
    print_count: u32,
    tag: &str,
) -> (f64, f64, f64) {
    let c = convbin::read_obs_304(&common::testdata(file));
    let channels: std::collections::BTreeMap<_, _> = rtcm3_encoding::str1_glonass_ephemerides()
        .into_iter()
        .map(|ephemeris| (ephemeris.satellite, ephemeris.channel))
        .collect();
    assert_eq!(source.len(), c.epochs.len(), "{tag} source epoch count");
    let print_terms = f64::from(print_count) * 0.0005;
    let time_print_terms = f64::from(print_count) * 0.000_000_05;
    let mut maximum = (0_f64, 0_f64, 0_f64);
    let mut invalid_l2_due_to_p0 = 0;
    for (source, c_epoch) in source.iter().zip(&c.epochs) {
        let (source_week, source_tow) = source.time.to_gps_week();
        let c_time = Time::from_calendar(CalendarFields::from_raw(c_epoch.calendar)).unwrap();
        let (c_week, c_tow) = c_time.to_gps_week();
        assert_eq!(source_week, c_week, "{tag} exact source week");
        assert_eq!(
            (source_tow * 1000.0).round() as i64,
            (c_tow * 1000.0).round() as i64,
            "{tag} exact integer millisecond source grid"
        );
        assert!(
            (source.time - c_time).abs() <= 0.0005 + time_print_terms,
            "{tag} source time within half millisecond plus seven-decimal print terms"
        );
        for (&satellite, c_fields) in c_epoch.satellites.iter().zip(&c_epoch.fields) {
            let record = source
                .satellites
                .iter()
                .find(|r| r.satellite == satellite)
                .unwrap();
            let p0 = record
                .source_signal(0)
                .and_then(|s| s.pseudorange)
                .filter(|p| *p != 0.0);
            for (name, c_field) in c.types_of(satellite.system()).iter().zip(c_fields) {
                let slot = usize::from(name.as_bytes()[1] != b'1');
                let signal = record.source_signal(slot);
                let source_value = signal
                    .and_then(|s| convbin::signal_kind_value(s, name.chars().next().unwrap()));
                let kind = name.as_bytes()[0];
                let valid = source_value.is_some() && (kind == b'S' || p0.is_some());
                assert_eq!(
                    c_field.value.is_some(),
                    valid,
                    "{tag} explicit source presence {satellite} {name}"
                );
                if source_value.is_some() && !valid {
                    assert!(
                        slot == 1 && p0.is_none(),
                        "{tag} missing P0 alone explains invalid L2 field"
                    );
                    invalid_l2_due_to_p0 += 1;
                }
                let (Some(actual), Some(original)) = (c_field.value, source_value) else {
                    continue;
                };
                assert!(
                    actual.is_finite()
                        && original.is_finite()
                        && actual.abs() < 1e9
                        && original.abs() < 1e9,
                    "{tag} ordinary finite printed field domain"
                );
                let glonass = satellite.system() == System::Glonass;
                let channel = glonass.then(|| f64::from(channels[&satellite]));
                let lambda = expected_wavelength(slot, channel);
                let unit = if glonass { 599_584.916 } else { 299_792.458 };
                // Quantized P0c differs by at most .01 m; this magnitude also bounds it.
                let p0c_magnitude = p0.unwrap_or(0.0).abs() + 0.01;
                let gamma = |n: f64| n * f64::EPSILON / (1.0 - n * f64::EPSILON);
                let mut error = (actual - original).abs();
                let bound = match kind {
                    b'C' => {
                        maximum.0 = maximum.0.max(error);
                        0.01 + print_terms
                            + gamma(32.0) * (original.abs() + p0c_magnitude + unit + 1.0)
                    }
                    b'L' => {
                        error = (error - (error / 1500.0).round() * 1500.0).abs();
                        maximum.1 = maximum.1.max(error);
                        0.00025 / lambda
                            + print_terms
                            + gamma(64.0) * (original.abs() + p0c_magnitude / lambda + 1501.0)
                    }
                    b'S' => {
                        maximum.2 = maximum.2.max(error);
                        0.125 + print_terms
                    }
                    _ => panic!("LP only legacy P/L/SNR fields"),
                };
                assert!(
                    error <= bound,
                    "{tag} sourced resolution {satellite} {name}: {error} > {bound}"
                );
            }
        }
    }
    assert_eq!(
        invalid_l2_due_to_p0,
        if file.contains("str1") { 44 } else { 0 },
        "{tag} every invalid L2 source pair classified"
    );
    maximum
}

#[test]
fn legacy_readback_preserves_source_with_stated_bounds() {
    let binary = source_preservation("reference/legacy_ubx_1004_304.obs", &ubx_epochs(), 1, "LP");
    let u1 = source_preservation(
        "reference/legacy_ubx_1004_304.obs",
        &rinex_epochs("reference/ubx_20080526_304.obs"),
        2,
        "LP",
    );
    let str1 = source_preservation(
        "reference/legacy_str1_dual_304.obs",
        &rinex_epochs(STR1),
        2,
        "LP",
    );
    println!(
        "LP maxima P (m), phase modulo 1500 (cycle), SNR (dB-Hz): binary={binary:?} u1={u1:?} STR1={str1:?}"
    );
}

/// Inverse intervals of the C indicator table. This checks elapsed seconds against
/// the wire interval, rather than calling encoder helpers.
fn lock_interval(indicator: u32) -> (i32, i32) {
    let i = indicator as i32;
    match indicator {
        0..24 => (i, i + 1),
        24..48 => (2 * i - 24, 2 * i - 22),
        48..72 => (4 * i - 120, 4 * i - 116),
        72..96 => (8 * i - 408, 8 * i - 400),
        96..120 => (16 * i - 1176, 16 * i - 1160),
        120..127 => (32 * i - 3096, 32 * i - 3064),
        127 => (937, i32::MAX),
        _ => panic!("LT lock outside field"),
    }
}

#[test]
fn testglo_reencoding_has_only_explained_field_changes() {
    use rtklib2_formats::navmsg::NavEvent;
    use std::collections::BTreeMap;
    let (frames, _) = common::read_rtcm3_frames(&common::read_bytes("rtcm/testglo.rtcm3"), 17);
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(
        Time::from_calendar(CalendarFields::from_raw([
            2009.0, 12.0, 18.0, 23.0, 7.0, 0.0,
        ]))
        .unwrap(),
    );
    let mut encoder = encoder(0);
    let mut pending = Vec::new();
    let mut starts = BTreeMap::new();
    let mut changes = BTreeMap::<&str, usize>::new();
    let mut compared = 0;
    for frame in frames {
        let output = decoder.decode_frame(&frame).unwrap();
        if matches!(frame.number(), 1004 | 1012) {
            pending.push(frame);
        }
        match output {
            Rtcm3Output::Navigation(NavEvent::GlonassEphemeris(eph)) => {
                encoder.set_glonass_ephemeris(eph)
            }
            Rtcm3Output::Navigation(NavEvent::Ephemeris(eph)) => encoder.set_ephemeris(eph),
            Rtcm3Output::Epoch(epoch) => {
                encoder.set_station_id(decoder.station_id()).unwrap();
                for record in &epoch.satellites {
                    if let Some(channel) = decoder.glonass_channel(record.satellite) {
                        encoder
                            .set_glonass_channel(record.satellite, channel)
                            .unwrap();
                    }
                }
                encoder.set_observations(epoch.clone()).unwrap();
                for frame in pending.drain(..) {
                    let original = legacy_fields(&frame);
                    let actual =
                        legacy_fields(&encoder.encode(original.number, original.sync).unwrap());
                    assert_eq!(
                        (
                            actual.number,
                            actual.station,
                            actual.time,
                            actual.sync,
                            actual.records.len()
                        ),
                        (
                            original.number,
                            original.station,
                            original.time,
                            original.sync,
                            original.records.len()
                        ),
                        "LT original header count/order/time retained"
                    );
                    assert_eq!(
                        (actual.smoothing, actual.interval),
                        (0, 0),
                        "LT C encode_head clears smoothing fields"
                    );
                    if (original.smoothing, original.interval) != (0, 0) {
                        *changes.entry("smoothing").or_default() += 1;
                    }
                    for (actual, original) in actual.records.iter().zip(&original.records) {
                        assert_eq!(
                            (
                                actual.prn,
                                actual.code,
                                actual.fcn,
                                actual.pseudorange,
                                actual.ambiguity,
                                actual.cnr
                            ),
                            (
                                original.prn,
                                original.code,
                                original.fcn,
                                original.pseudorange,
                                original.ambiguity,
                                original.cnr
                            ),
                            "LT original primary P/code/CNR retained"
                        );
                        let system = if actual.fcn.is_some() {
                            System::Glonass
                        } else if actual.prn >= 40 {
                            System::Sbas
                        } else {
                            System::Gps
                        };
                        let prn = if system == System::Sbas {
                            actual.prn + 80
                        } else {
                            actual.prn
                        };
                        let satellite = convbin::satellite(system, prn as u8);
                        let source = epoch
                            .satellites
                            .iter()
                            .find(|record| record.satellite == satellite)
                            .unwrap();
                        let p0 = source
                            .source_signal(0)
                            .and_then(|s| s.pseudorange)
                            .filter(|p| *p != 0.0);
                        for slot in 0..2 {
                            let signal = source.source_signal(slot);
                            let start = starts.entry((satellite, slot)).or_insert(epoch.time);
                            if signal.is_some_and(|s| s.lli & 1 != 0) {
                                *start = epoch.time;
                            }
                            let seconds = (epoch.time - *start).trunc() as i32;
                            let (phase, lock, old_phase, old_lock) = if slot == 0 {
                                (actual.phase, actual.lock, original.phase, original.lock)
                            } else {
                                let a = actual.l2.as_ref().unwrap();
                                let b = original.l2.as_ref().unwrap();
                                (a.phase, a.lock, b.phase, b.lock)
                            };
                            let (min, max) = lock_interval(lock);
                            assert!(
                                (min..max).contains(&seconds),
                                "LT regenerated lock follows decoded LLI/new start"
                            );
                            if lock != old_lock {
                                *changes.entry("lock").or_default() += 1;
                            }
                            let valid = p0.is_some()
                                && signal.and_then(|s| s.phase).is_some_and(|p| p != 0.0);
                            assert_eq!(
                                phase != -524_288,
                                valid,
                                "LT C phase guard follows source P0/phase"
                            );
                            if !valid {
                                continue;
                            }
                            let channel = actual.fcn.map(|fcn| f64::from(fcn) - 7.0);
                            let lambda = expected_wavelength(slot, channel);
                            let delta = f64::from(phase - old_phase) * 0.0005 / lambda;
                            let circular = (delta - (delta / 1500.0).round() * 1500.0).abs();
                            let l = signal.and_then(|s| s.phase).unwrap();
                            let gamma = 64.0 * f64::EPSILON / (1.0 - 64.0 * f64::EPSILON);
                            assert!(
                                circular
                                    <= 0.00025 / lambda
                                        + gamma * (l.abs() + p0.unwrap() / lambda + 1501.0),
                                "LT phase change only 1500-cycle normalization/requantization: {circular}"
                            );
                            if phase != old_phase {
                                *changes
                                    .entry(if delta.abs() > 1.0 {
                                        "phase wrap"
                                    } else {
                                        "phase rounding"
                                    })
                                    .or_default() += 1;
                            }
                        }
                        let a = actual.l2.as_ref().unwrap();
                        let b = original.l2.as_ref().unwrap();
                        let code = if system == System::Glonass {
                            u32::from(b.code != 0)
                        } else {
                            b.code
                        };
                        assert_eq!(
                            (a.code, a.cnr),
                            (code, b.cnr),
                            "LT original L2 code normalization/CNR"
                        );
                        let p1 = source
                            .source_signal(1)
                            .and_then(|s| s.pseudorange)
                            .filter(|p| *p != 0.0);
                        let valid = p0.zip(p1).is_some_and(|(p0, p1)| (p1 - p0).abs() <= 163.82);
                        assert_eq!(
                            a.difference,
                            if valid { b.difference } else { -8192 },
                            "LT source guard explains differential P1"
                        );
                        if a.difference != b.difference {
                            *changes.entry("P1 guard").or_default() += 1;
                        }
                        compared += 1;
                    }
                }
            }
            _ => {}
        }
    }
    assert!(
        pending.is_empty(),
        "LT every original observation group encoded"
    );
    assert_eq!(
        compared, 3146,
        "LT every original satellite record compared"
    );
    println!(
        "LT compared {compared} original satellite records; explained field changes {changes:?}"
    );
}

/// Signal strength field of 1002, 1004, 1010 and 1012 is 8 bit with a step of 0.25
/// dB-Hz, as the decoders of this crate and RTKLIB-EX read it; 0 means not computed. The
/// values are exact in `f32`; each expected field is worked out by hand: 63.875 / 0.25
/// is 255.5 and rounds to 256, one above the largest field value.
#[test]
fn signal_strength_edges_write_field_limits() {
    for (snr, expected) in [
        (63.75, 255),
        (63.875, 255),
        (64.0, 255),
        (64.25, 255),
        (127.5, 255),
        (-0.125, 0),
        (-0.25, 0),
        (42.125, 169),
    ] {
        for (system, number) in [(System::Gps, 1004), (System::Glonass, 1012)] {
            let mut epoch = rule_epoch(1000.0);
            let satellite = convbin::satellite(system, 1);
            epoch.satellites[0].satellite = satellite;
            for signal in &mut epoch.satellites[0].signals {
                signal.snr = Some(snr);
            }
            let mut encoder = encoder(611);
            if system == System::Glonass {
                encoder.set_glonass_channel(satellite, 0).unwrap();
            }
            encoder.set_observations(epoch).unwrap();
            let fields = legacy_fields(&encoder.encode(number, false).unwrap());
            assert_eq!(
                (
                    fields.records[0].cnr,
                    fields.records[0].l2.as_ref().unwrap().cnr
                ),
                (Some(expected), Some(expected)),
                "LS CNR fields {number} for {snr} dB-Hz (KD-RW13)"
            );
        }
    }
}

/// A strength of 64 dB-Hz is written as the largest value, so the decoder reads 63.75
/// dB-Hz, not 0 (not computed).
#[test]
fn signal_strength_above_field_reads_back_as_largest_value() {
    let mut epoch = rule_epoch(1000.0);
    epoch.satellites[0].signals[0].snr = Some(64.0);
    let mut encoder = encoder(611);
    encoder.set_observations(epoch).unwrap();
    let frame = encoder.encode(1004, false).unwrap();
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_gps_week(2400, 1000.0).unwrap());
    match decoder.decode_frame(&frame).unwrap() {
        Rtcm3Output::Epoch(epoch) => assert_eq!(
            epoch.satellites[0].signals[0].snr,
            Some(63.75),
            "LS readback of 64 dB-Hz"
        ),
        _ => panic!("LS expected an epoch"),
    }
}

/// A made-up epoch with the values of satellite G03 in the public GSI station file
/// `testdata/rinex/07590920.05o` (2005-04-02 00:00:00, phase not aligned to the range).
/// The L2 phase minus the L1 range folds to -1147.1193 cycles, which is below the
/// 20-bit field of the message (`KD-RW14` of `Rtcm3Encoder`). Hand values: P0
/// ambiguity 82, L2 difference -78, L1 phase field -360881, L2 phase field
/// floor(-1147.1193 * 488.42042684914 + 1500 * 488.42042684914 + 0.5) = 172354.
#[test]
fn phase_beyond_the_field_reads_back_in_whole_rollovers() {
    let signal = |code, slot, pseudorange, phase| SignalObs {
        code,
        source_slot: Some(slot),
        pseudorange: Some(pseudorange),
        phase: Some(phase),
        doppler: None,
        snr: Some(40.0),
        lli: 0,
        ..SignalObs::new(code)
    };
    let start =
        Time::from_calendar(CalendarFields::from_raw([2005.0, 4.0, 2.0, 0.0, 0.0, 0.0])).unwrap();
    let epoch = ObsEpoch {
        time: start,
        satellites: vec![convbin::sat_obs(
            System::Gps,
            3,
            vec![
                signal(Code::L1C, 0, 24_767_686.375, 55_923_622.160),
                signal(Code::L2P, 1, 24_767_684.822, 43_647_388.242),
            ],
        )],
        code_selection: None,
    };
    let mut encoder = encoder(0);
    encoder.set_observations(epoch).unwrap();
    let frame = encoder.encode(1004, false).unwrap();
    let fields = legacy_fields(&frame);
    let record = &fields.records[0];
    assert_eq!(record.ambiguity, Some(82), "LK P0 ambiguity");
    assert_eq!(record.phase, -360_881, "LK L1 phase field");
    let l2 = record.l2.as_ref().unwrap();
    assert_eq!(l2.difference, -78, "LK L2 range difference");
    assert_eq!(l2.phase, 172_354, "LK L2 phase field after one rollover");
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(start);
    let Rtcm3Output::Epoch(decoded) = decoder.decode_frame(&frame).unwrap() else {
        panic!("LK expected an epoch");
    };
    for (index, input, steps) in [(0, 55_923_622.160, 49_487.0), (1, 43_647_388.242, 38_515.0)] {
        let difference = decoded.satellites[0].signals[index].phase.unwrap() - input;
        let n = (difference / 1500.0).round();
        assert_eq!(n, steps, "LK whole 1500-cycle steps of signal {index}");
        assert!(
            (difference - n * 1500.0).abs() <= 0.002,
            "LK remainder of signal {index} is {}",
            difference - n * 1500.0
        );
    }
}
