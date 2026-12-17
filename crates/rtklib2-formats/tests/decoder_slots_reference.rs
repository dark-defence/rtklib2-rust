//! Decoder positioning slots against recorded C output. Expected files and commands:
//! `testdata/reference/commands.txt`, "Decoder slots and positioning".

mod common;

use rtklib2_core::obs::ObsEpoch;
use rtklib2_core::signal::Code;
use rtklib2_formats::rtcm3::{Rtcm3Frame, Rtcm3Output, Rtcm3Reader};

fn epochs(bytes: &[u8], options: &str) -> Vec<ObsEpoch> {
    let mut decoder = common::gmsd7_decoder(options);
    let (frames, _) = common::read_rtcm3_frames(bytes, bytes.len());
    frames
        .iter()
        .filter_map(|frame| match decoder.decode_frame(frame).unwrap() {
            Rtcm3Output::Epoch(epoch) if !epoch.satellites.is_empty() => Some(epoch),
            _ => None,
        })
        .collect()
}

// Original GPS/GLO measurements. Clear only continuation bit 54 of each payload;
// existing frame encoder writes CRC. Each system message completes one epoch.
fn choice_input() -> Vec<u8> {
    let mut reader = Rtcm3Reader::new();
    reader.push(&common::read_bytes("rtcm/GMSD7_20121014_bdt.rtcm3"));
    let mut bytes = Vec::new();
    while let Some(frame) = reader.next_frame() {
        if matches!(frame.number(), 1077 | 1087) {
            let mut payload = frame.payload().to_vec();
            const CONTINUATION: usize = 54;
            payload[CONTINUATION / 8] &= !(1 << (7 - CONTINUATION % 8));
            bytes.extend(Rtcm3Frame::from_payload(&payload).unwrap().to_bytes());
        }
    }
    assert_eq!(bytes.len(), 155445, "documented derivative length");
    bytes
}

// C code indicators: encode_type1004, encode_type1012 and to_code1/to_code2,
// src/rtcm3e.c. Legacy output distinguishes code classes, not every MSM code.
fn code_class(code: Code, index: usize) -> u8 {
    match (index, code) {
        (0, Code::L1P | Code::L1W | Code::L1Y | Code::L1N) => 1,
        (1, Code::L2P | Code::L2Y) => 1,
        (1, Code::L2D) => 2,
        (1, Code::L2W | Code::L2N) => 3,
        _ => 0,
    }
}

fn assert_primary_choice(case: &str, options: &str) {
    let raw = epochs(&choice_input(), options);
    let legacy_bytes = common::read_bytes(&format!("reference/decoder_slots/{case}/legacy.rtcm3"));
    let (frames, reader) = common::read_rtcm3_frames(&legacy_bytes, legacy_bytes.len());
    assert_eq!(frames.len(), 1028);
    assert_eq!(reader.stats().bad_crc, 0);
    assert_eq!(reader.stats().short_frames, 0);
    let legacy = epochs(&legacy_bytes, "");
    assert_eq!(raw.len(), 514);
    assert_eq!(legacy.len(), raw.len());
    let mut records = 0;
    for (raw, legacy) in raw.iter().zip(&legacy) {
        assert_eq!(raw.satellites.len(), legacy.satellites.len());
        for (sat, c_sat) in raw.satellites.iter().zip(&legacy.satellites) {
            records += 1;
            assert_eq!(sat.satellite, c_sat.satellite);
            for index in 0..2 {
                // Legacy P1 is differential to P0; absent P0 proves no P1 absence.
                if index == 1
                    && c_sat
                        .signals
                        .iter()
                        .find(|signal| {
                            signal.code.frequency_index(c_sat.satellite.system()) == Some(0)
                        })
                        .and_then(|signal| signal.pseudorange)
                        .is_none()
                {
                    continue;
                }
                let got = sat.pseudorange(index, raw.code_selection.as_ref());
                let c_signal = c_sat.signals.iter().find(|signal| {
                    signal.code.frequency_index(c_sat.satellite.system()) == Some(index)
                });
                let expected = c_signal
                    .and_then(|signal| signal.pseudorange.map(|value| (signal.code, value)));
                match (got, expected) {
                    (None, None) => {}
                    (Some((code, value)), Some((c_code, c_value))) => {
                        // C legacy range step .02 m; reconstruction subtraction rounds.
                        assert!(
                            (value - c_value).abs() <= 0.01 + 4.0 * f64::EPSILON * c_value.abs(),
                            "{case}: primary range {index} of {}",
                            sat.satellite
                        );
                        assert_eq!(
                            code_class(code, index),
                            code_class(c_code, index),
                            "{case}: code indicator"
                        );
                    }
                    _ => panic!(
                        "{case}: C primary presence differs at {index} of {}",
                        sat.satellite
                    ),
                }
                let snr = sat
                    .snr(index, raw.code_selection.as_ref())
                    .map_or(0.0, |(_, value)| value);
                let c_snr = c_signal.and_then(|signal| signal.snr).unwrap_or(0.0);
                assert!((snr - c_snr).abs() <= 0.125, "C legacy SNR step .25 dB-Hz");
            }
        }
    }
    assert_eq!(records, 4626);
}

#[test]
fn decoder_default_primary_choice_equals_c() {
    if let Some(folder) = std::env::var_os("RTKLIB2_SLOT_EXPORT") {
        std::fs::write(
            std::path::Path::new(&folder).join("choice.rtcm3"),
            choice_input(),
        )
        .unwrap();
    }
    assert_primary_choice("default", "");
}

#[test]
fn decoder_option_primary_choice_equals_c() {
    assert_primary_choice("code_options", "-GL2X -RL1P");
}

#[test]
fn decoder_absent_primary_choice_equals_c() {
    assert_primary_choice("absent_code", "-GL1W");
}
