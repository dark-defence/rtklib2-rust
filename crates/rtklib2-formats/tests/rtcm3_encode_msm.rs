//! MSM encoder against pinned C str2str/rnx2rtcm outputs. Source and commands:
//! "MSM encoder reference runs" in `testdata/reference/commands.txt`.
//!
//! Ordered bytes, including masks, time, IODS, padding and CRC, match C except
//! missing source phase under KD-RW11 of `rtklib2_formats::rtcm3::Rtcm3Encoder`.
//! Named STR1 source cases change only fine phase and CRC; original C files stay.
//! STR1 adapter uses source header slots; UBX uses retained decoder slots.
//! Each assert message starts with id of its check; search id in this file to find check.

mod common;
mod convbin;
pub mod rtcm3_encoding;

use rtcm3_encoding::{STR1, check_str1_frame, rinex_epochs, seed_str1_channels, ubx_epochs};
use rtklib2_formats::rtcm3::Rtcm3Encoder;

#[test]
fn ubx_frames_equal_c_str2str() {
    let epochs = ubx_epochs();
    assert_eq!(epochs.len(), 242, "MU source epochs");
    for kind in 1..=7 {
        let (expected, _) = common::read_rtcm3_frames(
            &common::read_bytes(&format!("reference/msm_ubx_{kind}.rtcm3")),
            37,
        );
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_station_id(611).unwrap();
        assert_eq!(expected.len(), epochs.len(), "MU C frames kind {kind}");
        for (index, (epoch, expected)) in epochs.iter().zip(&expected).enumerate() {
            encoder.set_observations(epoch.clone()).unwrap();
            let frame = encoder.encode(1070 + kind, false).unwrap();
            assert_eq!(
                frame.to_bytes(),
                expected.to_bytes(),
                "MU C bytes kind {kind} epoch {index}"
            );
            assert_eq!(
                encoder.encode_msm(1070 + kind, false).unwrap()[0].to_bytes(),
                expected.to_bytes(),
                "MU split C bytes kind {kind} epoch {index}"
            );
        }
    }
}

#[test]
fn str1_frames_equal_c_rnx2rtcm() {
    let epochs = rinex_epochs(STR1);
    assert_eq!(epochs.len(), 120, "MR source epochs");
    for kind in 1..=7 {
        let (expected, _) = common::read_rtcm3_frames(
            &common::read_bytes(&format!("reference/msm_str1_{kind}.rtcm3")),
            41,
        );
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_station_id(611).unwrap();
        seed_str1_channels(&mut encoder);
        let mut frames = Vec::new();
        for (i, epoch) in epochs.iter().enumerate() {
            encoder.set_observations(epoch.clone()).unwrap();
            encoder.set_issue_of_data_station((i + 1) as u8);
            for (j, base) in [1070, 1080, 1090, 1110, 1120].iter().enumerate() {
                frames.extend(
                    encoder
                        .encode_msm(base + kind, j != 4)
                        .unwrap()
                        .into_iter()
                        .map(|frame| (i, frame)),
                );
            }
        }
        assert_eq!(frames.len(), expected.len(), "MR C count kind {kind}");
        let (mut changed_cells, mut changed_frames) = (0, 0);
        for (i, ((epoch, actual), expected)) in frames.iter().zip(&expected).enumerate() {
            let count = check_str1_frame(
                actual,
                expected,
                *epoch,
                &epochs[*epoch],
                &format!("MR C bytes kind {kind} frame {i}"),
            );
            changed_cells += count;
            changed_frames += usize::from(count != 0);
        }
        assert_eq!(
            (changed_cells, changed_frames),
            if kind == 1 { (0, 0) } else { (107, 81) },
            "MR exact missing-source census kind {kind}"
        );
    }
}

use rtcm3_encoding::{MsmFields, controls, fields};

/// Valid 63-cell C controls supply every integer/metadata field. For full epochs,
/// omitted G01 copies identical G02: source values, slots and flags equal, no 1C
/// offset reset (source proof in "MSM encoder reference runs"). No full-64 C golden.
fn compare_control(actual: &MsmFields, compact: &MsmFields, extended: &MsmFields, full: bool) {
    let kind = actual.number % 10;
    assert_eq!(actual.station, compact.station, "MC C station");
    assert_eq!(actual.time, compact.time, "MC C time");
    assert_eq!(actual.issue, compact.issue, "MC C IODS");
    assert_eq!(actual.sync, compact.sync, "MC C sync");
    assert_eq!(
        actual.flags, compact.flags,
        "MC C reserved clocks smoothing"
    );
    assert_eq!(actual.signals, compact.signals, "MC C signal mask");
    assert_eq!(
        actual.satellites.keys().collect::<Vec<_>>(),
        compact.satellites.keys().collect::<Vec<_>>(),
        "MC C satellite mask"
    );
    assert_eq!(
        actual.cells.len(),
        if full { 64 } else { 63 },
        "MC active cells"
    );
    for (&sat, actual) in &actual.satellites {
        for (i, value) in actual.iter().enumerate() {
            let expected = if i == 1 || i == 3 {
                &extended.satellites[&sat]
            } else {
                &compact.satellites[&sat]
            };
            if value.is_some() {
                assert_eq!(
                    *value, expected[i],
                    "MC C satellite field sat {sat} field {i}"
                );
            }
        }
    }
    for (&(sat, sig), actual) in &actual.cells {
        let sat_control = if full && sat == 1 { 2 } else { sat };
        let compact = &compact.cells[&(sat_control, sig)];
        let extended = &extended.cells[&(sat_control, sig)];
        for (i, value) in actual.iter().enumerate() {
            let expected = if kind >= 6 || i == 5 {
                extended
            } else {
                compact
            };
            if value.is_some() {
                assert_eq!(
                    *value, expected[i],
                    "MC C cell sat {sat} sig {sig} field {i} kind {kind}"
                );
            }
        }
    }
}

fn history_encoder() -> Rtcm3Encoder {
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_station_id(611).unwrap();
    encoder
}

/// This is known difference KD-RW9 of `rtklib2_formats::rtcm3::Rtcm3Encoder`: all 64
/// cells keep their measurements; RTKLIB-EX skips cell 64. Expected values: the
/// 63-cell frames of the stored runs for every field they hold ("MSM encoder reference
/// runs" in `testdata/reference/commands.txt`); no stored result has 64 active cells,
/// so the values of cell 64 follow the rule of rtklib2.
#[test]
fn sixty_four_active_cells_keep_all_measurements() {
    let epochs = rinex_epochs("reference/msm_cells64_history.rnx");
    let compact = controls(4);
    let extended = controls(7);
    for kind in 1..=7 {
        let mut encoder = history_encoder();
        encoder.set_observations(epochs[0].clone()).unwrap();
        encoder.set_issue_of_data_station(1);
        compare_control(
            &fields(&encoder.encode(1070 + kind, false).unwrap()),
            &compact[0],
            &extended[0],
            true,
        );
        assert_eq!(
            encoder.encode_msm(1070 + kind, false).unwrap().len(),
            1,
            "MC no split at active 64"
        );
    }
}

/// KD-RW9: cell 64 keeps its metadata and its phase and lock history in the next epoch.
/// Expected values as in the test above: the 63-cell frames of the stored runs, and the
/// rule of rtklib2 for cell 64.
#[test]
fn cell_sixty_four_keeps_metadata_and_next_epoch_history() {
    let epochs = rinex_epochs("reference/msm_cells64_history.rnx");
    let compact = controls(4);
    let extended = controls(7);
    let target: rtklib2_core::sat::Satellite = "G16".parse().unwrap();
    for epoch in &epochs {
        assert_eq!(
            epoch
                .satellites
                .iter()
                .find(|r| r.satellite == target)
                .unwrap()
                .source_signal(2)
                .unwrap()
                .code,
            rtklib2_core::signal::Code::L5Q,
            "MH target keeps original slot 2"
        );
    }
    for kind in 1..=7 {
        let mut encoder = history_encoder();
        for (i, epoch) in epochs.iter().enumerate() {
            encoder.set_observations(epoch.clone()).unwrap();
            encoder.set_issue_of_data_station((i + 1) as u8);
            let actual = fields(&encoder.encode(1070 + kind, false).unwrap());
            compare_control(&actual, &compact[i], &extended[i], i != 1);
        }
    }
}

/// KD-RW9: an MSM1 frame with 64 active cells updates the history that a later MSM7 frame
/// uses. Expected values as in the test above.
#[test]
fn msm_one_cell_sixty_four_updates_later_msm_seven() {
    let epochs = rinex_epochs("reference/msm_cells64_history.rnx");
    let compact = controls(4);
    let extended = controls(7);
    let mut encoder = history_encoder();
    for (i, epoch) in epochs.iter().enumerate() {
        encoder.set_observations(epoch.clone()).unwrap();
        encoder.set_issue_of_data_station((i + 1) as u8);
        let actual = fields(
            &encoder
                .encode(if i == 0 { 1071 } else { 1077 }, false)
                .unwrap(),
        );
        compare_control(&actual, &compact[i], &extended[i], i != 1);
    }
}

#[test]
fn sparse_width_sixty_four_keeps_all_cells() {
    let epochs = rinex_epochs("reference/msm_cells63_history.rnx");
    for kind in [1, 4, 7] {
        let (expected, _) = common::read_rtcm3_frames(
            &common::read_bytes(&format!("reference/msm_cells63_history_{kind}.rtcm3")),
            17,
        );
        let mut encoder = history_encoder();
        for (i, epoch) in epochs.iter().enumerate() {
            encoder.set_observations(epoch.clone()).unwrap();
            encoder.set_issue_of_data_station((i + 1) as u8);
            let frames = encoder.encode_msm(1070 + kind, false).unwrap();
            assert_eq!(frames.len(), 1, "MS C one sparse width-64 frame");
            assert_eq!(
                frames[0].to_bytes(),
                expected[i].to_bytes(),
                "MS C sparse bytes kind {kind} epoch {i}"
            );
            assert_eq!(fields(&frames[0]).cells.len(), 63, "MS 63 active cells");
        }
    }
}

use rtklib2_core::obs::{CodeSelection, ObsEpoch, SignalObs};
use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::Error;

/// Made-up field rules, from the C MSM encoder. Rough grid is 70 ms; P residual 100 m
/// and phase residual 10 m are inside C bounds, away from zero.
fn rule_epoch() -> ObsEpoch {
    const RANGE_MS: f64 = 299_792.458;
    let rough = RANGE_MS * 70.0;
    let signal = SignalObs {
        code: Code::L1C,
        source_slot: Some(0),
        pseudorange: Some(rough + 100.0),
        phase: Some((rough + 10.0) / (299_792_458.0 / 1_575_420_000.0)),
        doppler: Some(-100.0),
        snr: Some(42.0),
        lli: 0,
        ..SignalObs::new(Code::L1C)
    };
    ObsEpoch {
        time: Time::from_gps_week(2400, 1000.0).unwrap(),
        satellites: vec![convbin::sat_obs(System::Gps, 1, vec![signal])],
        code_selection: None,
    }
}

/// Errors of the encoder interface for an epoch with a missing or invalid source
/// slot. RTKLIB-EX has no source slots and reports a failed encoding by its return
/// value, with no error kind; the typed errors are the rule of rtklib2 (no C
/// value) for `Rtcm3Encoder::set_observations`.
#[test]
fn nonempty_epoch_without_source_slots_is_an_error() {
    let mut epoch = rule_epoch();
    let mut encoder = Rtcm3Encoder::default();
    encoder.set_observations(epoch.clone()).unwrap();
    let before = encoder.encode(1077, false).unwrap().to_bytes();
    epoch.satellites[0].signals[0].source_slot = None;
    assert!(
        matches!(
            encoder.set_observations(epoch.clone()),
            Err(Error::Rtcm3 {
                number: 0,
                reason: "observations need final source slots"
            })
        ),
        "MA missing source slots"
    );
    epoch.satellites[0].signals[0].source_slot = Some(7);
    assert!(
        matches!(
            encoder.set_observations(epoch),
            Err(Error::Rtcm3 { number: 0, .. })
        ),
        "MA invalid source slot"
    );
    assert_eq!(
        encoder.encode(1077, false).unwrap().to_bytes(),
        before,
        "MA invalid input keeps old observation/history"
    );
}

/// The encoder built outside the crate, the empty epoch and the typed errors of the
/// encoder interface. RTKLIB-EX reports a failed encoding by its return value, with no
/// error kind; the typed errors are the rule of rtklib2 (no C value) for
/// `Rtcm3Encoder`.
#[test]
fn external_construction_empty_epoch_and_typed_errors() {
    let mut encoder = Rtcm3Encoder::new();
    assert!(
        matches!(
            encoder.encode(1071, false),
            Err(Error::Rtcm3 {
                number: 1071,
                reason: "no current observation input"
            })
        ),
        "MA absent input"
    );
    for number in [1070, 1078, 1101, 1107, 1131, 1137, 9999] {
        assert!(
            matches!(encoder.encode_msm(number, false), Err(Error::Rtcm3 { number: found, .. }) if found == number),
            "MA unsupported MSM number"
        );
        assert!(
            encoder.encode(number, false).is_err(),
            "MA unsupported one frame"
        );
    }
    let mut epoch = rule_epoch();
    epoch.satellites.clear();
    encoder.set_observations(epoch).unwrap();
    encoder.set_issue_of_data_station(255);
    for number in [1071, 1082, 1093, 1114, 1125, 1076, 1077] {
        let empty = fields(&encoder.encode(number, true).unwrap());
        assert!(
            empty.cells.is_empty() && empty.satellites.is_empty(),
            "MA valid empty masks"
        );
        assert!(empty.sync, "MA outer sync true");
        assert_eq!(empty.issue, 7, "MA IODS low three bits");
        assert_eq!(
            encoder.encode_msm(number, false).unwrap().len(),
            1,
            "MA empty system emits one frame"
        );
    }
}

#[test]
fn positioning_choice_raw_records_and_final_claims_do_not_filter_input() {
    let epoch = rinex_epochs("reference/msm_cells64_history.rnx").remove(0);
    let mut first = history_encoder();
    first.set_observations(epoch.clone()).unwrap();
    let expected = first.encode(1077, false).unwrap().to_bytes();
    for selection in [
        None,
        Some(CodeSelection::default()),
        Some(CodeSelection::decoder_slots()),
    ] {
        let mut input = epoch.clone();
        input.code_selection = selection;
        let mut raw = input.satellites[0].signals[0].clone();
        raw.source_slot = None;
        raw.pseudorange = Some(1.0);
        input.satellites[0].signals.push(raw.clone());
        let final_claim = input.satellites[0].signals[0].clone();
        raw.source_slot = final_claim.source_slot;
        input.satellites[0].signals.insert(0, raw);
        let mut encoder = history_encoder();
        encoder.set_observations(input).unwrap();
        assert_eq!(
            encoder.encode(1077, false).unwrap().to_bytes(),
            expected,
            "MP raw-only and overwritten records ignored, positioning choice ignored"
        );
    }
}

/// The refusals here (a sparse width above 64 in the low-level encode, more than 96
/// source records in `encode_msm`) are the rule of rtklib2, with no label of a known
/// difference: RTKLIB-EX gives no cell number above 64 and its caller stops at 96
/// records, both with no message. The split cases equal RTKLIB-EX.
#[test]
fn epoch_split_keeps_cells_and_sync() {
    // Derived sparse 13-by-5 rectangle: 17 active cells. Source G01 last, so pieces
    // have different masks. C splits by original code count, never active count. No
    // receiver occurrence claim.
    let source = rinex_epochs("reference/msm_cells64_history.rnx").remove(0);
    let mut epoch = source.clone();
    epoch.satellites.truncate(13);
    for record in epoch.satellites.iter_mut().skip(1) {
        record.signals.truncate(1);
    }
    let mut fifth = epoch.satellites[0].signals[0].clone();
    fifth.code = Code::L1P;
    fifth.source_slot = Some(6);
    epoch.satellites[0].signals.push(fifth);
    epoch.satellites.rotate_left(1);
    let mut encoder = history_encoder();
    encoder.set_observations(epoch).unwrap();
    let mut before_error = encoder.clone();
    assert!(
        matches!(
            encoder.encode(1077, false),
            Err(Error::Rtcm3 {
                number: 1077,
                reason: "too many satellites and signals"
            })
        ),
        "MB sparse width 65 must reject low-level encode"
    );
    for outer in [false, true] {
        let actual = encoder.encode_msm(1077, outer).unwrap();
        let expected = before_error.encode_msm(1077, outer).unwrap();
        assert_eq!(
            actual.iter().map(|f| f.to_bytes()).collect::<Vec<_>>(),
            expected.iter().map(|f| f.to_bytes()).collect::<Vec<_>>(),
            "MB failed call keeps history"
        );
        assert_eq!(
            actual.len(),
            2,
            "MB C rectangle split despite only 17 active cells"
        );
        let first = fields(&actual[0]);
        let last = fields(&actual[1]);
        assert_eq!(
            first.satellites.keys().copied().collect::<Vec<_>>(),
            (2..=13).collect::<Vec<_>>(),
            "MB C source-order piece"
        );
        assert_eq!(
            last.satellites.keys().copied().collect::<Vec<_>>(),
            vec![1],
            "MB C final source piece"
        );
        assert_eq!(
            (first.signals.len(), last.signals.len()),
            (1, 5),
            "MB piece-specific signal masks"
        );
        assert_eq!(
            first.cells.len() + last.cells.len(),
            17,
            "MB all source cells once"
        );
        assert!(first.sync, "MB nonfinal sync true");
        assert_eq!(last.sync, outer, "MB final inherits outer sync");
    }
    let mut too_many = source;
    too_many.satellites = vec![too_many.satellites[0].clone(); 97];
    encoder.set_observations(too_many).unwrap();
    assert!(
        matches!(
            encoder.encode_msm(1077, false),
            Err(Error::Rtcm3 { number: 1077, .. })
        ),
        "MB no silent truncation above 96 source records"
    );
    assert!(
        encoder.encode(1077, false).is_ok(),
        "MB low-level API has no caller MAXOBS cap"
    );
}

#[test]
fn aliases_unmapped_codes_and_first_table_match_keep_c_split() {
    let mut epoch = rule_epoch();
    let original = epoch.satellites[0].signals[0].clone();
    epoch.satellites = (1..=17)
        .map(|prn| {
            let signals = [Code::L1P, Code::L1Y, Code::L1M, Code::L3I]
                .iter()
                .enumerate()
                .map(|(slot, &code)| {
                    let mut signal = original.clone();
                    signal.code = code;
                    signal.source_slot = Some(slot);
                    signal
                })
                .collect();
            convbin::sat_obs(System::Gps, prn, signals)
        })
        .collect();
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch).unwrap();
    let single = fields(&encoder.encode(1077, false).unwrap());
    assert_eq!(
        single.signals,
        vec![3],
        "MX GPS aliases map to first 1P id; unmapped 3I omitted"
    );
    assert_eq!(
        single.cells.len(),
        17,
        "MX alias collisions form one cell per satellite"
    );
    let split = encoder.encode_msm(1077, false).unwrap();
    assert_eq!(
        split.len(),
        2,
        "MX all four original codes count for C split"
    );
    assert_eq!(
        fields(&split[0]).satellites.len(),
        16,
        "MX C first piece 64/4"
    );
    assert_eq!(
        fields(&split[1])
            .satellites
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![17],
        "MX source-order tail"
    );
    let mut qzss = rule_epoch();
    qzss.satellites[0].satellite = convbin::satellite(System::Qzss, 193);
    qzss.satellites[0].signals[0].code = Code::L1E;
    encoder.set_observations(qzss).unwrap();
    let qzss = fields(&encoder.encode(1117, false).unwrap());
    assert_eq!(
        qzss.signals,
        vec![3],
        "MX duplicate QZSS 1E table entry uses first id"
    );
    assert!(qzss.satellites.contains_key(&1), "MX QZSS PRN offset");
}

#[test]
fn source_slots_keep_history() {
    // Made-up C rule: slot 0 starts with offset 0; extra slot 6 has explicit slip and
    // phase residual 1000 m. C round(1000 / lambda_L2) * lambda_L2 is
    // 1000.040823973607 m. Fine phase MSM7 is -292. Code replacement keeps that
    // original slot offset; compact-index or code-keyed history gives a different
    // phase.
    let mut epoch = phase_offset_epoch();
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch.clone()).unwrap();
    let first = fields(&encoder.encode(1077, false).unwrap());
    assert_eq!(
        first.cells[&(1, 9)][1],
        Some(-292),
        "MH C integer-cycle offset in extra slot"
    );
    assert_eq!(first.cells[&(1, 9)][2], Some(0), "MH first-use lock");
    assert_eq!(first.cells[&(1, 9)][3], Some(1), "MH original half flag");
    let mut independent = encoder.clone();
    epoch.time = epoch.time + 30.0;
    epoch.satellites[0].signals.remove(0);
    epoch.satellites[0].signals[0].lli = 2;
    epoch.satellites[0].signals[0].code = Code::L5Q;
    epoch.satellites[0].signals[0].phase =
        Some((299_792.458 * 70.0 + 1000.0) / (299_792_458.0 / 1_176_450_000.0));
    encoder.set_observations(epoch.clone()).unwrap();
    encoder.set_station_id(611).unwrap();
    let second = fields(&encoder.encode(1077, false).unwrap());
    assert_eq!(
        second.cells[&(1, 23)][1],
        Some(-292),
        "MH hole/code replacement retains slot 6 offset"
    );
    assert_eq!(
        second.cells[&(1, 23)][2],
        Some(346),
        "MH C 30-second extended lock"
    );
    assert_eq!(
        encoder.encode(1077, false).unwrap().to_bytes(),
        encoder.encode(1077, false).unwrap().to_bytes(),
        "MH repeated kind stable"
    );
    let mut empty = epoch.clone();
    empty.satellites.clear();
    encoder.set_observations(empty).unwrap();
    encoder.encode(1071, false).unwrap();
    epoch.time = epoch.time + 30.0;
    encoder.set_observations(epoch.clone()).unwrap();
    let third = fields(&encoder.encode(1077, false).unwrap());
    assert_eq!(
        third.cells[&(1, 23)][2],
        Some(378),
        "MH disappears then returns with 60-second lock"
    );
    epoch.satellites[0].signals[0].phase = None;
    encoder.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        fields(&encoder.encode(1077, false).unwrap()).cells[&(1, 23)][1],
        Some(-8_388_608),
        "MH missing source phase stays invalid with retained offset"
    );
    epoch.time = epoch.time - 61.0;
    encoder.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        fields(&encoder.encode(1077, false).unwrap()).cells[&(1, 23)][2],
        Some(0),
        "MH reversed time lock indicator"
    );
    epoch.satellites[0].signals[0].lli = 3;
    independent.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        fields(&independent.encode(1077, false).unwrap()).cells[&(1, 23)][2],
        Some(0),
        "MH explicit slip resets cloned lock"
    );
    epoch.time = epoch.time + 91.0;
    epoch.satellites[0].signals[0].lli = 2;
    epoch.satellites[0].signals[0].phase =
        Some((299_792.458 * 70.0 + 1000.0) / (299_792_458.0 / 1_176_450_000.0));
    encoder.set_observations(epoch.clone()).unwrap();
    independent.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        fields(&encoder.encode(1077, false).unwrap()).cells[&(1, 23)][1..4],
        [Some(-292), Some(395), Some(1)],
        "MH real phase proves original offset and lock retained after cloned reset"
    );
    assert_eq!(
        fields(&independent.encode(1077, false).unwrap()).cells[&(1, 23)][1..4],
        [Some(7_163_234), Some(396), Some(1)],
        "MH real phase proves cloned offset reset without changing original"
    );
    let mut fresh = Rtcm3Encoder::new();
    fresh.set_observations(epoch).unwrap();
    assert_eq!(
        fields(&fresh.encode(1077, false).unwrap()).cells[&(1, 23)][1..4],
        [Some(7_163_234), Some(0), Some(1)],
        "MH real phase proves new encoder has zero offset and fresh lock"
    );
}

/// MV checks missing contributors and retained history. L2 offset is 4095 whole
/// cycles, 1000.040823973607 m; phase unit is RANGE_MS times 2^-29 or 2^-31. Signed
/// missing fields have only sign bit set.
fn phase_offset_epoch() -> ObsEpoch {
    let mut epoch = rule_epoch();
    let mut extra = epoch.satellites[0].signals[0].clone();
    extra.code = Code::L2P;
    extra.source_slot = Some(6);
    extra.phase = Some((299_792.458 * 70.0 + 1000.0) / (299_792_458.0 / 1_227_600_000.0));
    extra.lli = 3;
    epoch.satellites[0].signals.push(extra);
    epoch
}

fn check_missing_phase_with_offset(kinds: &[u16]) {
    for &kind in kinds {
        for absent in [
            None,
            Some(0.0),
            Some(-0.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
        ] {
            for gap_slip in [false, true] {
                let mut epoch = phase_offset_epoch();
                let mut encoder = Rtcm3Encoder::new();
                encoder.set_observations(epoch.clone()).unwrap();
                let first = fields(&encoder.encode(1070 + kind, false).unwrap());
                let initial = match kind {
                    1 => None,
                    2..=5 => Some(-73),
                    _ => Some(-292),
                };
                assert_eq!(
                    first.cells[&(1, 9)][1],
                    initial,
                    "MV initial nonzero offset kind {kind}"
                );
                let mut measured = encoder.clone();
                epoch.time = epoch.time + 30.0;
                epoch.satellites[0].signals[1].lli = 2 | u8::from(gap_slip);
                measured.set_observations(epoch.clone()).unwrap();
                let mut expected = fields(&measured.encode(1070 + kind, false).unwrap());
                let invalid = match kind {
                    1 => None,
                    2..=5 => Some(-(1 << 21)),
                    _ => Some(-(1 << 23)),
                };
                expected.cells.get_mut(&(1, 9)).unwrap()[1] = invalid;
                epoch.satellites[0].signals[1].phase = absent;
                encoder.set_observations(epoch.clone()).unwrap();
                let frame = encoder.encode(1070 + kind, false).unwrap();
                assert_eq!(
                    fields(&frame).cells[&(1, 9)][1],
                    invalid,
                    "MV absent phase kind {kind}, slip {gap_slip}"
                );
                assert_eq!(
                    frame.to_bytes(),
                    rtcm3_encoding::field_bytes(&expected),
                    "MV only missing phase and CRC change kind {kind}"
                );
                assert_eq!(
                    encoder.encode_msm(1070 + kind, false).unwrap()[0].to_bytes(),
                    frame.to_bytes(),
                    "MV repeated public split call preserves absence"
                );
                epoch.time = epoch.time + 30.0;
                epoch.satellites[0].signals[1].phase =
                    phase_offset_epoch().satellites[0].signals[1].phase;
                epoch.satellites[0].signals[1].lli = 2;
                measured.set_observations(epoch.clone()).unwrap();
                let mut expected = fields(&measured.encode(1077, false).unwrap());
                expected.cells.get_mut(&(1, 9)).unwrap()[1] =
                    Some(if gap_slip { 7_163_234 } else { -292 });
                encoder.set_observations(epoch).unwrap();
                let next = encoder.encode(1077, false).unwrap();
                assert_eq!(
                    fields(&next).cells[&(1, 9)][2],
                    Some(if gap_slip { 346 } else { 378 }),
                    "MV next measured lock kind {kind}"
                );
                assert_eq!(
                    next.to_bytes(),
                    rtcm3_encoding::field_bytes(&expected),
                    "MV next real measurement proves offset retained or reset kind {kind}"
                );
            }
        }
    }
}

/// KD-RW11 of `rtklib2_formats::rtcm3::Rtcm3Encoder` for MSM2 to MSM5: a source slot with
/// no usable carrier phase writes no fine phase. Expected values: by hand from the rule,
/// made-up data; they follow the rule of rtklib2.
#[test]
fn missing_phase_with_offset_in_compact_msm() {
    check_missing_phase_with_offset(&[2, 3, 4, 5]);
}

/// KD-RW11 for MSM6 and MSM7. Expected values as in the test above.
#[test]
fn missing_phase_with_offset_in_extended_msm() {
    check_missing_phase_with_offset(&[6, 7]);
}

/// KD-RW11 for MSM1: the history still updates on a missing phase, so a later real phase
/// resets the offset and the lock. Expected values follow the rule of rtklib2.
#[test]
fn missing_phase_in_msm_one_keeps_history_updates() {
    check_missing_phase_with_offset(&[1]);
    let mut epoch = phase_offset_epoch();
    epoch.satellites[0].signals[1].phase =
        Some((299_792.458 * 70.0 + 2000.0) / (299_792_458.0 / 1_227_600_000.0));
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch.clone()).unwrap();
    encoder.encode(1071, false).unwrap();
    epoch.time = epoch.time + 30.0;
    epoch.satellites[0].signals[1].phase = None;
    epoch.satellites[0].signals[1].lli = 2;
    encoder.set_observations(epoch.clone()).unwrap();
    encoder.encode(1071, false).unwrap();
    epoch.time = epoch.time + 30.0;
    epoch.satellites[0].signals[1].phase = phase_offset_epoch().satellites[0].signals[1].phase;
    encoder.set_observations(epoch).unwrap();
    assert_eq!(
        fields(&encoder.encode(1077, false).unwrap()).cells[&(1, 9)][1..4],
        [Some(7_163_234), Some(346), Some(1)],
        "MV missing MSM1 input resets offset above 1171 m and lock"
    );
}

/// A measured carrier phase with a zero residual still subtracts the retained offset, and
/// a zero final value still writes the invalid phase; both equal RTKLIB-EX. Only the
/// missing-phase cases differ (KD-RW11).
#[test]
fn measured_zero_residual_keeps_retained_offset_and_final_zero_rule() {
    let mut epoch = phase_offset_epoch();
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch.clone()).unwrap();
    encoder.encode(1077, false).unwrap();
    epoch.time = epoch.time + 30.0;
    let lambda = 299_792_458.0 / 1_227_600_000.0;
    let rough = 299_792.458 * 70.0;
    epoch.satellites[0].signals[1].phase = Some(rough / lambda);
    epoch.satellites[0].signals[1].lli = 2;
    assert_eq!(
        epoch.satellites[0].signals[1].phase.unwrap() * lambda - rough,
        0.0,
        "MV real carrier has exact zero pre-offset residual"
    );
    encoder.set_observations(epoch.clone()).unwrap();
    assert_eq!(
        fields(&encoder.encode(1077, false).unwrap()).cells[&(1, 9)][1],
        Some(-7_163_527),
        "MV measured zero residual still subtracts retained offset"
    );
    let mut fresh = Rtcm3Encoder::new();
    fresh.set_observations(epoch).unwrap();
    assert_eq!(
        fields(&fresh.encode(1077, false).unwrap()).cells[&(1, 9)][1],
        Some(-8_388_608),
        "MV measured final zero keeps existing sentinel"
    );
}

/// KD-RW11: a source slot with no phase, mapped to the same cell as a slot with a phase,
/// does not replace the valid phase, in either source order. Expected values follow the
/// rule of rtklib2.
#[test]
fn absent_alias_cannot_replace_valid_phase_contributor() {
    for missing_last in [true, false] {
        let mut epoch = phase_offset_epoch();
        let lambda = 299_792_458.0 / 1_227_600_000.0;
        epoch.satellites[0].signals[0].code = Code::L2P;
        epoch.satellites[0].signals[1].code = Code::L2Y;
        let absent_slot = usize::from(missing_last);
        let valid_slot = 1 - absent_slot;
        epoch.satellites[0].signals[absent_slot].phase =
            Some((299_792.458 * 70.0 + 1000.0) / lambda);
        epoch.satellites[0].signals[absent_slot].lli = 3;
        epoch.satellites[0].signals[valid_slot].phase = Some((299_792.458 * 70.0 + 10.0) / lambda);
        epoch.satellites[0].signals[valid_slot].lli = 0;
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_observations(epoch.clone()).unwrap();
        encoder.encode(1077, false).unwrap();
        epoch.time = epoch.time + 30.0;
        epoch.satellites[0].signals[absent_slot].phase = None;
        epoch.satellites[0].signals[absent_slot].lli = 2;
        encoder.set_observations(epoch.clone()).unwrap();
        let valid = fields(&encoder.encode(1077, false).unwrap());
        assert_eq!(valid.cells.len(), 1, "MV aliases share one cell");
        assert_eq!(
            valid.cells[&(1, 9)][1],
            Some(71_632),
            "MV absent alias preserves actual phase in either source order"
        );
        epoch.satellites[0].signals[valid_slot].phase = None;
        encoder.set_observations(epoch).unwrap();
        assert_eq!(
            fields(&encoder.encode(1077, false).unwrap()).cells[&(1, 9)][1],
            Some(-8_388_608),
            "MV aliases with no phase contributor stay invalid"
        );
    }
}

/// KD-RW11: a source slot with no usable wavelength (GLONASS with no channel) contributes
/// no fine phase, and the later real phase shows whether the offset was kept or reset.
/// Expected values follow the rule of rtklib2.
#[test]
fn unavailable_carrier_keeps_missing_phase_and_reset_history() {
    for gap_slip in [false, true] {
        let mut epoch = rule_epoch();
        let satellite = convbin::satellite(System::Glonass, 1);
        epoch.satellites[0].satellite = satellite;
        epoch.satellites[0].signals[0].phase =
            Some((299_792.458 * 70.0 + 1000.0) / (299_792_458.0 / 1_602_000_000.0));
        epoch.satellites[0].signals[0].lli = 3;
        let measured = epoch.satellites[0].signals[0].phase;
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_glonass_channel(satellite, 0).unwrap();
        encoder.set_observations(epoch.clone()).unwrap();
        assert_eq!(
            fields(&encoder.encode(1087, false).unwrap()).cells[&(1, 2)][1],
            Some(-406),
            "MV GLONASS measured offset"
        );
        encoder.set_glonass_channel(satellite, 7).unwrap();
        epoch.time = epoch.time + 30.0;
        epoch.satellites[0].signals[0].lli = 2 | u8::from(gap_slip);
        encoder.set_observations(epoch.clone()).unwrap();
        let gap = fields(&encoder.encode(1087, false).unwrap());
        assert_eq!(
            gap.satellites[&1][1],
            Some(14),
            "MV unavailable carrier keeps channel metadata"
        );
        assert_eq!(
            gap.cells[&(1, 2)][1],
            Some(-8_388_608),
            "MV no wavelength cannot contribute phase"
        );
        encoder.set_glonass_channel(satellite, 0).unwrap();
        epoch.time = epoch.time + 30.0;
        epoch.satellites[0].signals[0].phase = measured;
        epoch.satellites[0].signals[0].lli = 2;
        encoder.set_observations(epoch).unwrap();
        assert_eq!(
            fields(&encoder.encode(1087, false).unwrap()).cells[&(1, 2)][1..4],
            [
                Some(if gap_slip { 7_163_234 } else { -406 }),
                Some(if gap_slip { 346 } else { 378 }),
                Some(1)
            ],
            "MV next real phase proves unavailable-carrier state retained or reset"
        );
    }
}

#[test]
fn c_float_boundaries_and_rough_zero_choose_later_slot() {
    let mut epoch = rule_epoch();
    epoch.satellites[0].signals[0].snr = Some(31.499_999_99);
    epoch.satellites[0].signals[0].doppler = Some(-100_000.123_456_789);
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch.clone()).unwrap();
    let actual = fields(&encoder.encode(1075, false).unwrap());
    // C single-precision D=-100000.125, rough=19029 (invalid 14-bit field), fine=3911.
    // Without the single-precision conversion fine=3908. SNR single-precision=31.5;
    // floor(x+0.5)=32.
    assert_eq!(
        actual.satellites[&1][3],
        Some(-8192),
        "MF C rough rate overflow"
    );
    assert_eq!(
        actual.cells[&(1, 2)][5],
        Some(3911),
        "MF C float Doppler witness"
    );
    assert_eq!(actual.cells[&(1, 2)][4], Some(32), "MF C float SNR witness");
    let mut later = epoch.satellites[0].signals[0].clone();
    later.source_slot = Some(6);
    later.code = Code::L2P;
    later.pseudorange = Some(299_792.458 * 71.0 + 100.0);
    later.doppler = Some(-9.0);
    epoch.satellites[0].signals[0].pseudorange = Some(0.01);
    epoch.satellites[0].signals[0].doppler = Some(-0.01);
    epoch.satellites[0].signals.push(later);
    encoder.set_observations(epoch.clone()).unwrap();
    let actual = fields(&encoder.encode(1077, false).unwrap());
    assert_eq!(
        actual.satellites[&1][0],
        Some(71),
        "MF rounded-zero rough P permits later extra slot"
    );
    assert_eq!(
        actual.satellites[&1][3],
        Some(2),
        "MF rounded-zero rough rate permits later extra slot"
    );
    epoch.satellites[0].signals[0].pseudorange = Some(299_792.458 * 70.0);
    encoder.set_observations(epoch).unwrap();
    assert_eq!(
        fields(&encoder.encode(1077, false).unwrap()).satellites[&1][0],
        Some(70),
        "MF first nonzero rough P wins"
    );
}

/// GLONASS channel table and fixed-carrier cases; the values equal RTKLIB-EX. The
/// refusals of `Rtcm3Encoder::set_glonass_channel` (a satellite that is not GLONASS, a
/// channel whose table offset overflows) are the rule of rtklib2: RTKLIB-EX has no
/// such setter (its table holds the channel plus 8, filled by the decoder) and no
/// refusal.
#[test]
fn glonass_ephemeris_table_unknown_and_fixed_carrier() {
    let mut epoch = rule_epoch();
    let nav =
        rtklib2_formats::rinex::read_nav_file(common::testdata(rtcm3_encoding::STR1_NAV)).unwrap();
    let mut ephemeris = nav.glonass_ephemerides()[0].clone();
    ephemeris.channel = 2;
    epoch.satellites[0].satellite = ephemeris.satellite;
    let sat = ephemeris.satellite;
    epoch.satellites[0].signals[0].lli = 1;
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch.clone()).unwrap();
    let unknown = fields(&encoder.encode(1087, false).unwrap());
    assert_eq!(
        unknown.satellites[&sat.prn()][1],
        Some(15),
        "MG unknown FDMA info"
    );
    assert_eq!(
        unknown.cells[&(sat.prn(), 2)][1],
        Some(-8_388_608),
        "MG unknown FDMA phase invalid"
    );
    encoder.set_glonass_channel(sat, -4).unwrap();
    assert_eq!(
        fields(&encoder.encode(1087, false).unwrap()).satellites[&sat.prn()][1],
        Some(3),
        "MG table fallback channel plus 7"
    );
    encoder.set_glonass_ephemeris(ephemeris);
    let last = encoder.encode(1020, false).unwrap().to_bytes();
    encoder.set_glonass_channel(sat, -7).unwrap();
    assert_eq!(
        fields(&encoder.encode(1087, false).unwrap()).satellites[&sat.prn()][1],
        Some(9),
        "MG ephemeris wins table conflict"
    );
    assert_eq!(
        encoder.encode(1020, false).unwrap().to_bytes(),
        last,
        "MG channel setter keeps last ephemeris satellite"
    );
    assert!(
        matches!(
            encoder.set_glonass_channel(convbin::satellite(System::Gps, 1), 0),
            Err(Error::Rtcm3 { number: 0, .. })
        ),
        "MG wrong channel system"
    );
    assert!(
        encoder.set_glonass_channel(sat, i32::MAX).is_err(),
        "MG undefined C table addition rejected"
    );
    let mut table = Rtcm3Encoder::new();
    table.set_glonass_channel(sat, 24).unwrap();
    table.set_observations(epoch.clone()).unwrap();
    let invalid = fields(&table.encode(1087, false).unwrap());
    assert_eq!(
        invalid.satellites[&sat.prn()][1],
        Some(15),
        "MG legacy channel 24 retains low four FCN bits"
    );
    assert_eq!(
        invalid.cells[&(sat.prn(), 2)][1],
        Some(-8_388_608),
        "MG no frequency outside physical FDMA range"
    );
    epoch.satellites[0].signals[0].code = Code::L3I;
    epoch.satellites[0].signals[0].lli = 0;
    epoch.satellites[0].signals[0].phase =
        Some((299_792.458 * 70.0 + 10.0) / (299_792_458.0 / 1_202_025_000.0));
    let mut fixed = Rtcm3Encoder::new();
    fixed.set_observations(epoch).unwrap();
    let fixed = fields(&fixed.encode(1087, false).unwrap());
    assert_eq!(fixed.satellites[&sat.prn()][1], Some(15), "MG G3 no FCN");
    assert_eq!(
        fixed.cells[&(sat.prn(), 14)][1],
        Some(71632),
        "MG C fixed G3 carrier works without FCN"
    );
}

#[test]
fn ubx_msm_readback_matches_c_tokens_and_sourced_resolution() {
    use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Output};
    let source = ubx_epochs();
    let original = convbin::read_obs_304(&common::testdata("reference/ubx_20080526_304.obs"));
    let (station_frames, _) =
        common::read_rtcm3_frames(&common::read_bytes("rtcm/testglo.rtcm3"), 23);
    let station = station_frames
        .iter()
        .find(|frame| frame.number() == 1005)
        .unwrap();
    for kind in [4, 7] {
        let c_text = convbin::read_obs_304(&common::testdata(&format!(
            "reference/msm_ubx_{kind}_304.obs"
        )));
        let (c_frames, _) = common::read_rtcm3_frames(
            &common::read_bytes(&format!("reference/msm_ubx_station0_{kind}.rtcm3")),
            31,
        );
        let mut encoder = Rtcm3Encoder::new();
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(
            Time::from_calendar(CalendarFields::from_raw([
                2008.0, 5.0, 26.0, 5.0, 59.0, 24.0,
            ]))
            .unwrap(),
        );
        decoder.decode_frame(station).unwrap();
        assert_eq!(decoder.station_id(), 0, "MR matched public 1005 station");
        let mut decoded = Vec::new();
        for (i, epoch) in source.iter().enumerate() {
            encoder.set_observations(epoch.clone()).unwrap();
            let frame = encoder.encode(1070 + kind, false).unwrap();
            assert_eq!(
                frame.to_bytes(),
                c_frames[i].to_bytes(),
                "MR station-0 C bytes epoch {i} kind {kind}"
            );
            if let Rtcm3Output::Epoch(epoch) = decoder.decode_frame(&frame).unwrap() {
                decoded.push(epoch);
            }
        }
        let scanned = convbin::scanned_types_304(&decoded);
        let (written, _) = convbin::written_epochs_304(&decoded, &c_text.types);
        assert_eq!(
            written.len(),
            c_text.epochs.len(),
            "MR all C readback epochs"
        );
        convbin::compare_observations_304(&written, &c_text, &scanned);
        let mut tokens = 0;
        for (epoch, expected) in written.iter().zip(&c_text.epochs) {
            for (record, expected_fields) in epoch.satellites.iter().zip(&expected.fields) {
                let codes = convbin::slot_codes(&record.slots);
                for (name, expected) in c_text.types_of(System::Gps).iter().zip(expected_fields) {
                    let signal =
                        convbin::rinex3_slot(&codes, name).and_then(|j| record.slots[j].as_ref());
                    let value = signal.and_then(|signal| {
                        convbin::signal_kind_value(signal, name.chars().next().unwrap())
                    });
                    assert_eq!(
                        value.map(|v| format!("{v:.3}")),
                        expected.value.map(|v| format!("{v:.3}")),
                        "MR exact C F14.3 token kind {kind} field {name}"
                    );
                    tokens += 1;
                }
            }
        }
        assert_eq!(
            tokens,
            if kind == 4 { 6534 } else { 8712 },
            "MR C field-token count"
        );
        assert_eq!(
            c_text.epochs.len(),
            original.epochs.len(),
            "MR source/readback epoch count"
        );
        const LAMBDA: f64 = 299_792_458.0 / 1_575_420_000.0;
        let (p_step, l_step) = if kind == 4 {
            (299_792.458 * 2_f64.powi(-24), 299_792.458 * 2_f64.powi(-29))
        } else {
            (299_792.458 * 2_f64.powi(-29), 299_792.458 * 2_f64.powi(-31))
        };
        let mut missing_phase = 0;
        let mut whole_cycle_shift = false;
        for (actual, source) in c_text.epochs.iter().zip(&original.epochs) {
            for (&sat, actual_fields) in actual.satellites.iter().zip(&actual.fields) {
                let source_at = source.satellites.iter().position(|&s| s == sat).unwrap();
                let source_fields = &source.fields[source_at];
                for (name, actual) in c_text.types_of(System::Gps).iter().zip(actual_fields) {
                    let source_at = original
                        .types_of(System::Gps)
                        .iter()
                        .position(|s| s == name)
                        .unwrap();
                    let source = &source_fields[source_at];
                    assert_eq!(
                        actual.value.is_none(),
                        source.value.is_none(),
                        "MR source missingness {name}"
                    );
                    match (name.as_str(), actual.value, source.value) {
                        ("C1C", Some(actual), Some(source)) => assert!(
                            (actual - source).abs() <= p_step / 2.0 + 0.001,
                            "MR sourced P resolution plus two print errors"
                        ),
                        ("L1C", Some(actual), Some(source)) => {
                            let cycles = actual - source;
                            whole_cycle_shift |= cycles.abs() >= 1.0;
                            assert!(
                                (cycles - cycles.round()).abs() <= l_step / 2.0 / LAMBDA + 0.001,
                                "MR sourced phase resolution modulo one plus two print errors"
                            );
                        }
                        ("L1C", None, None) => missing_phase += 1,
                        ("S1C", Some(actual), Some(source)) => {
                            assert_eq!(actual, source, "MR exact source SNR")
                        }
                        ("D1C", Some(actual), Some(source)) => {
                            let float = source.abs() as f32;
                            let half_ulp =
                                f64::from(f32::from_bits(float.to_bits() + 1) - float) / 2.0;
                            assert!(
                                (actual - source).abs() <= 0.0001 / 2.0 / LAMBDA + half_ulp + 0.001,
                                "MR sourced rate, float and two print errors"
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
        assert_eq!(missing_phase, 2, "MR both missing source phases kept");
        assert!(
            whole_cycle_shift,
            "MR phase check accounts for integer-cycle offsets"
        );
        assert_eq!(
            c_text
                .types_of(System::Gps)
                .iter()
                .any(|name| name == "D1C"),
            kind == 7,
            "MR MSM4 has no Doppler"
        );
    }
}

/// Known difference KD-RW10 of `rtklib2_formats::rtcm3::Rtcm3Encoder` for the nonfinite
/// observation values, which are missing; RTKLIB-EX casts them with an undefined result,
/// so no C value exists. The error for a nonfinite epoch time, with no change of history,
/// is a rule of rtklib2 with no label (RTKLIB-EX casts the time with an undefined result
/// too). Expected values: by hand from the field widths, made-up data; they follow the
/// rule of rtklib2.
#[test]
fn undefined_numeric_inputs_are_missing_without_history_or_output_leaks() {
    let mut epoch = rule_epoch();
    let signal = &mut epoch.satellites[0].signals[0];
    signal.pseudorange = Some(f64::INFINITY);
    signal.phase = Some(f64::NAN);
    signal.doppler = Some(f64::NEG_INFINITY);
    signal.snr = Some(f64::MAX);
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch.clone()).unwrap();
    let actual = fields(&encoder.encode(1077, false).unwrap());
    assert_eq!(
        actual.satellites[&1],
        vec![Some(255), Some(0), Some(0), Some(0)],
        "MN undefined source has missing rough range"
    );
    assert_eq!(
        actual.cells[&(1, 2)],
        vec![
            Some(-524288),
            Some(-8388608),
            Some(0),
            Some(0),
            Some(0),
            Some(-16384)
        ],
        "MN all nonfinite measurements missing, code keeps cell"
    );
    let mut valid = rule_epoch();
    valid.satellites[0].signals[0].snr = Some(127.5);
    encoder.set_observations(valid.clone()).unwrap();
    assert_eq!(
        fields(&encoder.encode(1074, false).unwrap()).cells[&(1, 2)][4],
        Some(63),
        "MN CNR above the field is the largest value (KD-RW13)"
    );
    valid.time = valid.time + f64::NAN;
    encoder.set_observations(valid).unwrap();
    let mut untouched = encoder.clone();
    assert!(
        matches!(
            encoder.encode_msm(1077, false),
            Err(Error::Rtcm3 { number: 1077, .. })
        ),
        "MN nonfinite time typed error"
    );
    let valid = rule_epoch();
    encoder.set_observations(valid.clone()).unwrap();
    untouched.set_observations(valid).unwrap();
    assert_eq!(
        encoder.encode(1077, false).unwrap().to_bytes(),
        untouched.encode(1077, false).unwrap().to_bytes(),
        "MN failed call commits no history"
    );
}

#[test]
fn original_msm_reencoding_has_named_field_differences() {
    use rtklib2_formats::rtcm3::{Rtcm3Frame, Rtcm3Output};
    use std::collections::BTreeMap;
    let (frames, _) =
        common::read_rtcm3_frames(&common::read_bytes("rtcm/GMSD7_20121014.rtcm3"), 73);
    let mut decoder = common::gmsd7_decoder("");
    let mut encoder = Rtcm3Encoder::new();
    let mut differences: BTreeMap<String, usize> = BTreeMap::new();
    let mut compared = 0;
    for original in frames
        .iter()
        .filter(|frame| matches!(frame.number(), 1077 | 1087 | 1097 | 1117 | 1127))
    {
        // Observe one original frame at a time. Only multiple-message bit is cleared;
        // source values/clock/IODS/lock fields and fixed historical anchor stay intact.
        let mut payload = original.payload().to_vec();
        const SYNC_PAYLOAD_BIT: usize = 12 + 12 + 30;
        payload[SYNC_PAYLOAD_BIT / 8] &= !(1 << (7 - SYNC_PAYLOAD_BIT % 8));
        let one = Rtcm3Frame::from_payload(&payload).unwrap();
        let Rtcm3Output::Epoch(epoch) = decoder.decode_frame(&one).unwrap() else {
            panic!("MO original frame epoch")
        };
        let original = fields(&one);
        encoder.set_station_id(original.station as u16).unwrap();
        for record in &epoch.satellites {
            if let Some(channel) =
                rtklib2_formats::raw::RawDecoder::glonass_channel(&decoder, record.satellite)
            {
                encoder
                    .set_glonass_channel(record.satellite, channel)
                    .unwrap();
            }
        }
        encoder.set_observations(epoch).unwrap();
        let actual = fields(&encoder.encode(original.number, false).unwrap());
        assert_eq!(actual.time, original.time, "MO historical time is retained");
        assert_eq!(actual.signals, original.signals, "MO original signal mask");
        assert_eq!(
            actual.satellites.keys().collect::<Vec<_>>(),
            original.satellites.keys().collect::<Vec<_>>(),
            "MO original satellite mask"
        );
        assert_eq!(
            actual.cells.keys().collect::<Vec<_>>(),
            original.cells.keys().collect::<Vec<_>>(),
            "MO original cell mask"
        );
        if actual.issue != original.issue {
            *differences.entry("IODS".into()).or_default() += 1;
        }
        for (name, shift, mask) in [
            ("reserved", 8, 127),
            ("clock steering", 6, 3),
            ("external clock", 4, 3),
            ("smoothing", 3, 1),
            ("smoothing interval", 0, 7),
        ] {
            if (actual.flags >> shift) & mask != (original.flags >> shift) & mask {
                *differences.entry(name.into()).or_default() += 1;
            }
        }
        for (sat, value) in &actual.satellites {
            for (i, (actual, original)) in value.iter().zip(&original.satellites[sat]).enumerate() {
                if actual != original {
                    *differences.entry(format!("satellite-{i}")).or_default() += 1;
                }
            }
        }
        for (key, value) in &actual.cells {
            // C chooses nearest rough grid from first retained nonzero P, not original
            // receiver rough field. Any changed fine P must cancel rough-grid change
            // exactly, in 2^-29 ms integer units.
            let old = &original.cells[key];
            if value[0] != Some(-524288) && old[0] != Some(-524288) {
                let a = &actual.satellites[&key.0];
                let b = &original.satellites[&key.0];
                let units = |sat: &[Option<i32>], p: Option<i32>| {
                    ((i64::from(sat[0].unwrap()) << 10) + i64::from(sat[2].unwrap())) * (1 << 19)
                        + i64::from(p.unwrap())
                };
                assert_eq!(
                    units(a, value[0]),
                    units(b, old[0]),
                    "MO rough-grid rebasing keeps exact P"
                );
            }
            for (i, (actual, original)) in value.iter().zip(&original.cells[key]).enumerate() {
                if actual != original {
                    *differences.entry(format!("cell-{i}")).or_default() += 1;
                }
            }
        }
        compared += 1;
    }
    assert_eq!(compared, 1028, "MO all complete original MSM7 frames");
    // Phase integer-cycle offsets and regenerated lock follow C history rules. Header
    // clock fields are reset. Rate fields cross C single-precision D; this input has
    // no changed rate integer.
    let allowed = [
        "IODS",
        "reserved",
        "clock steering",
        "external clock",
        "smoothing",
        "smoothing interval",
        "satellite-2",
        "cell-0",
        "cell-1",
        "cell-2",
        "satellite-3",
        "cell-5",
    ];
    assert!(
        differences
            .keys()
            .all(|name| allowed.contains(&name.as_str())),
        "MO every changed field has cited C rule"
    );
    println!("MO original-field differences {differences:?}");
}

#[test]
fn str1_caller_float_fields_equal_c() {
    // Same public source, final slots and C oracle. Keep caller's original RINEX f64
    // D/SNR here: encoder owns cast to C single precision. Main RINEX adapter
    // separately checks already-projected C observation input. This gives real source
    // values for float guard.
    let mut epochs = rinex_epochs(STR1);
    let raw = rtklib2_formats::rinex::read_obs_file(common::testdata(STR1)).unwrap();
    let mut changed = 0;
    for (epoch, raw) in epochs.iter_mut().zip(&raw.epochs) {
        for record in &mut epoch.satellites {
            let raw = raw
                .satellites
                .iter()
                .find(|raw| raw.satellite == record.satellite)
                .unwrap();
            for signal in &mut record.signals {
                let raw = raw
                    .signals
                    .iter()
                    .find(|raw| raw.code == signal.code)
                    .unwrap();
                changed +=
                    usize::from(signal.doppler != raw.doppler) + usize::from(signal.snr != raw.snr);
                signal.doppler = raw.doppler;
                signal.snr = raw.snr;
            }
        }
    }
    assert!(changed > 0, "MF public source has f64-to-float witnesses");
    let (expected, _) =
        common::read_rtcm3_frames(&common::read_bytes("reference/msm_str1_7.rtcm3"), 19);
    let mut encoder = history_encoder();
    seed_str1_channels(&mut encoder);
    let mut index = 0;
    let (mut changed_cells, mut changed_frames) = (0, 0);
    for (i, epoch) in epochs.iter().enumerate() {
        encoder.set_observations(epoch.clone()).unwrap();
        encoder.set_issue_of_data_station((i + 1) as u8);
        for (j, number) in [1077, 1087, 1097, 1117, 1127].into_iter().enumerate() {
            for actual in encoder.encode_msm(number, j != 4).unwrap() {
                let count = check_str1_frame(
                    &actual,
                    &expected[index],
                    i,
                    epoch,
                    &format!("MF C bytes with public f64 caller D/SNR frame {index}"),
                );
                changed_cells += count;
                changed_frames += usize::from(count != 0);
                index += 1;
            }
        }
    }
    assert_eq!(index, expected.len(), "MF all C float-input frames");
    assert_eq!(
        (changed_cells, changed_frames),
        (107, 81),
        "MF exact missing-source census with f64 D/SNR"
    );
    println!("MF source float conversions {changed}; C frames {index}");
}

#[test]
fn phase_offset_threshold_and_zero_residual_keep_c_rules() {
    // C offset reset only above 1171 m. Expected field integers from that rule and the
    // C literal for 2^-31; no stored C claim for derivatives.
    for (residual, expected) in [(1170.99999, 8388147), (1171.00001, -482)] {
        let mut epoch = rule_epoch();
        epoch.satellites[0].signals[0].phase =
            Some((299_792.458 * 70.0 + residual) / (299_792_458.0 / 1_575_420_000.0));
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_observations(epoch).unwrap();
        assert_eq!(
            fields(&encoder.encode(1077, false).unwrap()).cells[&(1, 2)][1],
            Some(expected),
            "MT C phase offset threshold {residual}"
        );
    }
    let mut epoch = rule_epoch();
    epoch.satellites[0].signals[0].pseudorange = Some(299_792.458 * 70.0);
    epoch.satellites[0].signals[0].phase = None;
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch).unwrap();
    let actual = fields(&encoder.encode(1077, false).unwrap());
    assert_eq!(
        actual.cells[&(1, 2)][0],
        Some(-524288),
        "MT zero P residual is C sentinel"
    );
    assert_eq!(
        actual.cells[&(1, 2)][1],
        Some(-8388608),
        "MT zero phase residual is C sentinel"
    );
}

/// The error for a split that cannot be made is the rule of rtklib2, with no label of a
/// known difference; RTKLIB-EX reports a failed encoding by its return value only.
#[test]
fn impossible_original_code_split_returns_no_partial_frames() {
    // Deliberate caller input: every known code in source slots, including unmapped
    // codes. C caller refuses more than 64 signals.
    let mut epoch = rule_epoch();
    let original = epoch.satellites[0].signals[0].clone();
    let codes: Vec<_> = ('1'..='9')
        .flat_map(|band| {
            ('A'..='Z').filter_map(move |code| Code::from_rinex(&format!("{band}{code}")))
        })
        .collect();
    assert!(
        codes.len() > 64,
        "MB source original code count exceeds split capacity"
    );
    epoch.satellites = codes
        .chunks(7)
        .map(|piece| {
            convbin::sat_obs(
                System::Gps,
                1,
                piece
                    .iter()
                    .enumerate()
                    .map(|(slot, &code)| {
                        let mut signal = original.clone();
                        signal.code = code;
                        signal.source_slot = Some(slot);
                        signal
                    })
                    .collect(),
            )
        })
        .collect();
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_observations(epoch).unwrap();
    assert!(
        matches!(
            encoder.encode_msm(1077, false),
            Err(Error::Rtcm3 {
                number: 1077,
                reason: "too many original signal codes for MSM split"
            })
        ),
        "MB impossible split is typed error"
    );
}

/// Fine rate field is 15 bit two's complement; -16384 is the invalid mark, as the MSM
/// decoder of this crate and RTKLIB-EX read it, so the largest sizes are +-16383 units
/// of 0.0001 m/s. Rough rate of the satellite is the whole m/s of the first signal, 100
/// here. Second signal L2P has range rate r2, so its fine rate is r2 - 100 =
/// +-1.63838 m/s, which is +-16384 units rounded: the field holds +-16383 and the
/// decoded range rate is within 1 unit of r2.
#[test]
fn fine_rate_edges_write_field_limits() {
    const LIGHT: f64 = 299_792_458.0;
    const L1: f64 = 1_575_420_000.0;
    const L2: f64 = 1_227_600_000.0;
    for (second, expected) in [(101.63838, 16383), (98.36162, -16383)] {
        for number in [1075, 1077] {
            let mut epoch = rule_epoch();
            epoch.satellites[0].signals[0].doppler = Some(-100.0 * L1 / LIGHT);
            let mut extra = epoch.satellites[0].signals[0].clone();
            extra.code = Code::L2P;
            extra.source_slot = Some(6);
            extra.phase = None;
            extra.doppler = Some(-second * L2 / LIGHT);
            epoch.satellites[0].signals.push(extra);
            let mut encoder = Rtcm3Encoder::new();
            encoder.set_observations(epoch).unwrap();
            let actual = fields(&encoder.encode(number, false).unwrap());
            assert_eq!(
                actual.satellites[&1][3],
                Some(100),
                "MQ {number} rough rate {second}"
            );
            let fine = actual.cells[&(1, 9)][5];
            assert_eq!(fine, Some(expected), "MQ {number} fine rate {second}");
            let decoded = 100.0 + f64::from(fine.unwrap()) * 1.0e-4;
            assert!(
                (decoded - second).abs() <= 1.0e-4 + 1.0e-9,
                "MQ {number} decoded rate {decoded} for {second}"
            );
        }
    }
}

/// Signal strength field of MSM4 and MSM5 is 6 bit with a step of 1 dB-Hz, of MSM6 and
/// MSM7 10 bit with a step of 0.0625 dB-Hz, as the decoders of this crate and RTKLIB-EX
/// read them; 0 means not computed. The values are exact in `f32`; each expected field is
/// worked out by hand from the width and the step: 63.5 / 1 rounds to 64 and 63.96875 /
/// 0.0625 rounds to 1024, one above the largest field value.
#[test]
fn signal_strength_edges_write_field_limits() {
    for (snr, compact, fine) in [
        (63.0, 63, 1008),
        (63.25, 63, 1012),
        (63.5, 63, 1016),
        (63.9375, 63, 1023),
        (63.96875, 63, 1023),
        (64.0, 63, 1023),
        (65.0, 63, 1023),
        (127.5, 63, 1023),
        (0.25, 0, 4),
        (-0.5, 0, 0),
        (-0.75, 0, 0),
        (-1.0, 0, 0),
    ] {
        let mut epoch = rule_epoch();
        epoch.satellites[0].signals[0].snr = Some(snr);
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_observations(epoch).unwrap();
        for (number, expected) in [(1074, compact), (1077, fine)] {
            let actual = fields(&encoder.encode(number, false).unwrap());
            assert_eq!(
                actual.cells[&(1, 2)][4],
                Some(expected),
                "MN CNR field {number} for {snr} dB-Hz (KD-RW13)"
            );
        }
    }
}

/// A strength of 64 dB-Hz is written as the largest value, so the decoder reads 63 dB-Hz
/// (6 bit) or 63.9375 dB-Hz (10 bit), not 0 (not computed). A strength below zero reads
/// back as the same frame with no strength.
#[test]
fn signal_strength_above_field_reads_back_as_largest_value() {
    use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Output};
    fn decode(number: u16, snr: Option<f64>) -> Option<f64> {
        let mut epoch = rule_epoch();
        epoch.satellites[0].signals[0].snr = snr;
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_observations(epoch).unwrap();
        let frame = encoder.encode(number, false).unwrap();
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(2400, 1000.0).unwrap());
        match decoder.decode_frame(&frame).unwrap() {
            Rtcm3Output::Epoch(epoch) => epoch.satellites[0].signals[0].snr,
            _ => panic!("MN expected an epoch"),
        }
    }
    assert_eq!(decode(1074, Some(64.0)), Some(63.0), "MN 6 bit readback");
    assert_eq!(
        decode(1077, Some(64.0)),
        Some(63.9375),
        "MN 10 bit readback"
    );
    for number in [1074, 1077] {
        assert_eq!(
            decode(number, Some(-1.0)),
            decode(number, None),
            "MN negative strength reads as absent in {number}"
        );
    }
}
