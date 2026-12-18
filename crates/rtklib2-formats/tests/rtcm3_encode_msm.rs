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
