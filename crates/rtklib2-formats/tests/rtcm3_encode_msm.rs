//! MSM encoder against pinned C str2str/rnx2rtcm outputs. Source and commands:
//! "MSM encoder reference runs" in `testdata/reference/commands.txt`.
//! All ordered bytes, including masks, time, IODS, padding and CRC, must match.
//! STR1 adapter uses source header slots; UBX uses retained decoder slots.
//! Each assert message starts with id of its check; search id in this file to find check.

mod common;
mod convbin;
mod rtcm3_encoding;

use rtcm3_encoding::{STR1, rinex_epochs, seed_str1_channels, ubx_epochs};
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
                frames.extend(encoder.encode_msm(base + kind, j != 4).unwrap());
            }
        }
        assert_eq!(frames.len(), expected.len(), "MR C count kind {kind}");
        for (i, (actual, expected)) in frames.iter().zip(&expected).enumerate() {
            assert_eq!(
                actual.to_bytes(),
                expected.to_bytes(),
                "MR C bytes kind {kind} frame {i}"
            );
        }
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
use rtklib2_core::time::Time;
use rtklib2_formats::Error;

/// Made-up field rules, C `src/rtcm3e.c:2051-2055,2093-2112`. Rough grid is 70 ms;
/// P residual 100 m and phase residual 10 m are inside C bounds, away from zero.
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
    };
    ObsEpoch {
        time: Time::from_gps_week(2400, 1000.0).unwrap(),
        satellites: vec![convbin::sat_obs(System::Gps, 1, vec![signal])],
        code_selection: None,
    }
}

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
