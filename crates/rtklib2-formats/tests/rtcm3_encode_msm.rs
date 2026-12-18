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
