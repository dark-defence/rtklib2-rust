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
        use std::io::Write;
        assert!(!folder.is_empty(), "export folder must be nonempty");
        let folder = std::path::Path::new(&folder);
        assert!(folder.is_dir(), "export folder must exist");
        let mut output = std::fs::File::create_new(folder.join("choice.rtcm3")).unwrap();
        output.write_all(&choice_input()).unwrap();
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

mod rtk_harness;

// C rnx2rtkp and Rust read the same quantized fields. Raw slot choice remains from
// the independent raw decode; no C selection is copied into the raw epoch.
fn quantized(mut raw: ObsEpoch, rounded: &ObsEpoch) -> ObsEpoch {
    assert_eq!(raw.time, rounded.time);
    for satellite in &mut raw.satellites {
        let c_sat = rounded
            .satellites
            .iter()
            .find(|s| s.satellite == satellite.satellite)
            .unwrap();
        for signal in &mut satellite.signals {
            let values = c_sat
                .signals
                .iter()
                .find(|s| s.code == signal.code)
                .unwrap();
            let slot = signal.source_slot;
            *signal = values.clone();
            signal.source_slot = slot;
        }
    }
    raw
}

#[test]
fn decoder_quantized_spp_and_position_text_equal_c() {
    use rtklib2_core::spp::{Spp, SppOptions};
    use rtklib2_formats::rinex::read_obs_file;
    let rounded = read_obs_file(common::testdata("reference/GMSD7_20121014_bdt_304.obs"))
        .unwrap()
        .epochs;
    assert!(
        rounded
            .iter()
            .flat_map(|e| &e.satellites)
            .flat_map(|s| &s.signals)
            .all(|s| s.source_slot.is_none())
    );
    let nav = common::gmsd7_navigation();
    for (case, text, count) in [
        ("default", "", 242),
        ("code_options", "-GL2X -RL1P", 242),
        ("absent_code", "-GL1W", 0),
    ] {
        let conf = std::fs::read_to_string(common::testdata(&format!(
            "reference/decoder_slots/{case}/options.conf"
        )))
        .unwrap();
        let conf = common::conf_entries(&conf);
        assert_eq!(common::conf_value(&conf, "misc-rnxopt1").trim(), text);
        let mut options = SppOptions::default();
        options.systems = rtk_harness::navsys_systems(
            common::conf_value(&conf, "pos1-navsys")
                .trim()
                .parse()
                .unwrap(),
        );
        let mut engine = Spp::new(options.clone());
        let mut ordinary = Spp::new(options);
        let c_text = std::fs::read_to_string(common::testdata(&format!(
            "reference/decoder_slots/{case}/output.pos"
        )))
        .unwrap();
        let expected = common::parse_pos_lines(&c_text);
        assert_eq!(expected.len(), count);
        let raw = epochs(&common::read_bytes("rtcm/GMSD7_20121014_bdt.rtcm3"), text);
        assert_eq!(raw.len(), rounded.len());
        assert_eq!(raw.len(), 257);
        let mut solved = Vec::new();
        let mut ordinary_count = 0;
        let mut largest = common::Largest::default();
        for (index, (epoch, rounded)) in raw.into_iter().zip(&rounded).enumerate() {
            let epoch = quantized(epoch, rounded);
            if let Ok(solution) = engine.solve(&epoch, &nav) {
                common::assert_pos_line(
                    case,
                    index,
                    &solution,
                    &expected[solved.len()],
                    &mut largest,
                );
                solved.push(solution);
            }
            // Ordinary RINEX reader has header selection, unchanged by raw provenance.
            if case == "default"
                && let Ok(solution) = ordinary.solve(rounded, &nav)
            {
                common::assert_pos_line(
                    case,
                    index,
                    &solution,
                    &expected[ordinary_count],
                    &mut largest,
                );
                ordinary_count += 1;
            }
        }
        assert_eq!(solved.len(), count);
        if case == "default" {
            assert_eq!(ordinary_count, count);
        }
        let written = if solved.is_empty() {
            Vec::new()
        } else {
            rtk_harness::pos_solution_lines(&solved.iter().collect::<Vec<_>>())
        };
        let c_lines = rtk_harness::pos_solution_text_lines(&c_text);
        assert_eq!(written.len(), c_lines.len());
        let mut whole_equal = 0;
        for (line, c_line) in written.iter().zip(&c_lines) {
            let fields: Vec<_> = line.split_whitespace().collect();
            let c_fields: Vec<_> = c_line.split_whitespace().collect();
            assert_eq!(fields.len(), 15);
            assert_eq!(fields[..7], c_fields[..7], "exact time/coordinates/Q/ns");
            assert_eq!(fields[13..], c_fields[13..], "exact age/ratio");
            assert_eq!(
                line.bytes()
                    .map(|b| b.is_ascii_whitespace())
                    .collect::<Vec<_>>(),
                c_line
                    .bytes()
                    .map(|b| b.is_ascii_whitespace())
                    .collect::<Vec<_>>(),
                "spacing and CRLF"
            );
            whole_equal += usize::from(line == c_line);
        }
        println!(
            "{case}: whole C solution lines {whole_equal}/{count}; deviations use existing print bound"
        );
        common::print_largest(&largest);
    }
}

// Source-invariant property, separate from recorded C expected values above.
#[test]
fn decoder_full_and_primary_epochs_give_identical_spp() {
    use rtklib2_core::spp::{Spp, SppOptions};
    let nav = common::gmsd7_navigation();
    for (text, successes, changed) in [("", 242, 0), ("-GL2X -RL1P", 242, 242), ("-GL1W", 0, 242)] {
        let mut options = SppOptions::default();
        options.systems = rtk_harness::navsys_systems(61);
        let mut full = Spp::new(options.clone());
        let mut primary = Spp::new(options.clone());
        let mut best = Spp::new(options);
        let mut count = 0;
        let mut best_changes = 0;
        let mut best_successes = 0;
        for epoch in epochs(&common::read_bytes("rtcm/GMSD7_20121014_bdt.rtcm3"), text) {
            let mut projected = epoch.clone();
            for satellite in &mut projected.satellites {
                satellite
                    .signals
                    .retain(|s| s.source_slot.is_some_and(|slot| slot < 4));
            }
            let result = full.solve(&epoch, &nav);
            assert_eq!(result, primary.solve(&projected, &nav));
            count += usize::from(result.is_ok());
            let mut explicit_best = epoch;
            explicit_best.code_selection = None;
            let best_result = best.solve(&explicit_best, &nav);
            best_successes += usize::from(best_result.is_ok());
            best_changes += usize::from(
                result.as_ref().map(|s| s.position) != best_result.as_ref().map(|s| s.position),
            );
        }
        assert_eq!(count, successes);
        assert_eq!(best_successes, 242);
        assert_eq!(best_changes, changed);
    }
}

// Public decoder -> rover/base engine. Same observation stream used for both receivers;
// source-invariant guard, no RTK coordinate-truth claim or baseline-quality claim.
#[test]
fn decoder_rtcm_epochs_reach_rover_base_rtk() {
    use rtklib2_core::rtk::{Rtk, RtkOptions};
    let nav = common::gmsd7_navigation();
    let base_position = [-3607663.3754, 4147857.5879, 3223732.0526]; // Recorded C native header.
    for text in ["", "-GL2X -RL1P", "-GL1W"] {
        let mut options = RtkOptions::default();
        options.systems = rtk_harness::navsys_systems(61);
        let mut full = Rtk::new(options).unwrap();
        let mut primary = full.clone();
        let mut successes = 0;
        let mut relative_steps = 0;
        for epoch in epochs(&common::read_bytes("rtcm/GMSD7_20121014_bdt.rtcm3"), text)
            .into_iter()
            .take(32)
        {
            let mut projected = epoch.clone();
            for satellite in &mut projected.satellites {
                satellite
                    .signals
                    .retain(|signal| signal.source_slot.is_some_and(|slot| slot < 4));
            }
            let result = full.solve(&epoch, &epoch, &base_position, &nav);
            assert_eq!(
                result,
                primary.solve(&projected, &projected, &base_position, &nav)
            );
            assert_eq!(full.events(), primary.events());
            assert_eq!(full.double_differences(), primary.double_differences());
            assert_eq!(full.baseline_residuals(), primary.baseline_residuals());
            assert_eq!(full.states(), primary.states());
            assert_eq!(full.satellites(), primary.satellites());
            successes += usize::from(result.is_ok());
            relative_steps += usize::from(!full.double_differences().is_empty());
        }
        if text == "-GL1W" {
            assert_eq!(successes, 0);
        } else {
            assert!(successes > 0);
            assert!(relative_steps > 0, "base reaches relative positioning");
        }
    }
}
