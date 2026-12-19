//! Byte conversion against pinned C `str2str` controls. Sources, independent launch
//! GPST anchors, cycle order and complete-field census: "Stream RTCM conversion" in
//! `testdata/reference/commands.txt`. Integer, basic float, sqrt and time-table paths
//! only; complete byte comparisons hold on every target and build.
//!
//! See KD-RE6 in module documentation of `rtcm3/eph.rs`, and KD-RW8 of
//! `rtklib2_formats::rtcm3::Rtcm3Encoder`. Correct only expected 1020 M/ln from source
//! bits, then recalculate expected CRC. Stored C bytes stay unchanged.

mod common;
pub mod rtcm3_encoding;

use rtcm3_encoding::{field_bytes, fields, put_bits, unsigned, update_crc};
use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::convert::options::InputFormat;
use rtklib2_formats::rtcm3::{
    ConverterStats, Rtcm3ConvertConfig, Rtcm3Converter, Rtcm3Decoder, Rtcm3Frame, Rtcm3Options,
    Rtcm3Output, StationInfo,
};

/// C positive-read block size; cycles run once after each block.
const BLOCK: usize = 32768;
/// Serialized field positions; message ln=230, M=279..280 (RTCM 10403).
const LN: usize = 24 + 230;
const M: usize = 24 + 279;

fn anchor(second: f64) -> Time {
    // Independent launch UTC + 18 s, pinned leap table; never read expected output.
    Time::from_calendar([2026.0, 12.0, 19.0, 15.0, 38.0, second]).unwrap()
}

fn config(input: InputFormat, messages: &str, station: Option<u16>) -> Rtcm3ConvertConfig {
    Rtcm3ConvertConfig::new(input, messages, station, "", StationInfo::default()).unwrap()
}

fn frames(bytes: &[u8]) -> Vec<Rtcm3Frame> {
    let (frames, reader) = common::read_rtcm3_frames(bytes, 19);
    assert_eq!(reader.stats().bad_crc, 0, "stored/generated CRC");
    frames
}

fn bytes(frames: &[Rtcm3Frame]) -> Vec<u8> {
    frames.iter().flat_map(Rtcm3Frame::to_bytes).collect()
}

fn run(
    settings: Rtcm3ConvertConfig,
    input: &[u8],
    now: Time,
    piece: usize,
) -> (Vec<Rtcm3Frame>, ConverterStats) {
    let mut converter = Rtcm3Converter::new(settings, 0);
    let mut output = Vec::new();
    for block in input.chunks(piece) {
        converter.push(block, now, 0, &mut output).unwrap();
    }
    (output, converter.stats())
}

/// First assertions compare complete C frame count/bytes, including empty null output.
fn equals_c(actual: &[Rtcm3Frame], expected: &[u8]) {
    let expected_frames = frames(expected);
    assert_eq!(
        actual.len(),
        expected_frames.len(),
        "complete stored C frame count"
    );
    for (index, (actual, expected)) in actual.iter().zip(&expected_frames).enumerate() {
        assert_eq!(
            actual.to_bytes(),
            expected.to_bytes(),
            "complete stored C frame {index}"
        );
    }
    assert_eq!(
        bytes(actual),
        expected,
        "all C bytes, lengths, padding and CRC"
    );
}

/// Derive each correction from original input, in source order or cyclic PRN order.
/// Only two accepted fields change; NT and every other bit remain C's original value.
fn corrected(input: &[u8], expected: &[u8], cyclic: bool) -> Vec<u8> {
    let sources: Vec<_> = frames(input)
        .into_iter()
        .filter(|frame| frame.number() == 1020)
        .collect();
    let mut source_index = 0;
    let mut result = Vec::new();
    let expected_frames = frames(expected);
    assert_eq!(
        bytes(&expected_frames),
        expected,
        "stored wire bytes preserved before corrections"
    );
    for frame in expected_frames {
        let mut target = frame.to_bytes();
        if frame.number() == 1020 {
            let source = if cyclic {
                sources
                    .iter()
                    .find(|source| unsigned(&source.to_bytes(), 36, 6) == unsigned(&target, 36, 6))
                    .unwrap()
            } else {
                let source = &sources[source_index];
                source_index += 1;
                source
            };
            let source = source.to_bytes();
            put_bits(&mut target, LN, 1, unsigned(&source, LN, 1));
            put_bits(&mut target, M, 2, unsigned(&source, M, 2));
            update_crc(&mut target);
        }
        result.extend(target);
    }
    result
}

#[test]
fn conversion_ubx_frames_equal_c() {
    let input = common::read_bytes("raw/ubx_20080526.ubx");
    for (messages, station, oracle, count) in [
        ("1004,1019", None, "ubx", 314),
        ("1077,1004(10),1019", Some(611), "ubx_mixed", 338),
    ] {
        let expected = common::read_bytes(&format!("reference/str2str_convert_{oracle}.rtcm3"));
        for piece in [BLOCK, 97, 1] {
            let (output, stats) = run(
                config(InputFormat::Ubx, messages, station),
                &input,
                anchor(44.454681),
                piece,
            );
            equals_c(&output, &expected);
            assert_eq!(output.len(), count);
            assert_eq!(stats.input_bytes, input.len() as u64);
            assert_eq!(stats.generated_bytes, expected.len() as u64);
            assert_eq!(stats.generated_frames, count as u64);
            assert_eq!(
                (
                    stats.bad_frames,
                    stats.bad_messages,
                    stats.encoding_failures
                ),
                (0, 0, 0)
            );
        }
    }
}

#[test]
fn conversion_rtcm_frames_equal_c() {
    for (source, messages, oracle, second, count) in [
        ("testglo", "1004,1012,1019,1020", "testglo", 47.420572, 410),
        (
            "GMSD7_20121014_bdt",
            "1077,1087,1097,1117,1127,1019,1020",
            "gmsd",
            48.890343,
            1316,
        ),
    ] {
        let input = common::read_bytes(&format!("rtcm/{source}.rtcm3"));
        let expected = corrected(
            &input,
            &common::read_bytes(&format!("reference/str2str_convert_{oracle}.rtcm3")),
            false,
        );
        for piece in [BLOCK, 101, 1] {
            let (output, stats) = run(
                config(InputFormat::Rtcm3, messages, None),
                &input,
                anchor(second),
                piece,
            );
            equals_c(&output, &expected);
            assert_eq!(output.len(), count);
            assert_eq!(stats.input_bytes, input.len() as u64);
            assert_eq!(stats.generated_bytes, expected.len() as u64);
            assert_eq!(
                (
                    stats.bad_frames,
                    stats.bad_messages,
                    stats.encoding_failures
                ),
                (0, 0, 0)
            );
        }
    }
}

#[test]
fn conversion_active_id_is_not_name() {
    for (name, count, second) in [
        ("id_1230", 1, 50.381400),
        ("id_observation", 1, 51.800656),
        ("station_ids", 3, 53.251944),
    ] {
        let input = common::read_bytes(&format!("rtcm/convert_{name}.rtcm3"));
        let expected = common::read_bytes(&format!("reference/str2str_convert_{name}.rtcm3"));
        let (output, _) = run(
            config(InputFormat::Rtcm3, "1005(0.0001)", None),
            &input,
            anchor(second),
            BLOCK,
        );
        equals_c(&output, &expected);
        assert_eq!(output.len(), count);
    }
    // Local metadata and ID override survive same remote ID/error sequence.
    let input = common::read_bytes("rtcm/convert_station_ids.rtcm3");
    let mut station = StationInfo::default();
    station.position = [-3869297.51385, 3436571.33456, 3717369.3702];
    station.antenna_descriptor = "ANTENNA DESCRIPTOR WITH 40 BYTES OF TEXT".into();
    station.antenna_serial = "ANT-SN-0042".into();
    station.antenna_setup = 7;
    station.receiver_type = "RECEIVER TYPE TEXT".into();
    station.receiver_version = "1.2.3".into();
    station.receiver_serial = "RX-SN-0007".into();
    station.delta = [1.0, 2.0, 3.0];
    let list = "1005(0.0001),1006(0.0001),1007(0.0001),1008(0.0001),1033(0.0001)";
    let settings =
        Rtcm3ConvertConfig::new(InputFormat::Rtcm3, list, Some(1234), "", station).unwrap();
    let (output, stats) = run(settings, &input, anchor(53.251944), BLOCK);
    let expected = common::read_bytes("rtcm/str2str_station_a.rtcm3");
    equals_c(&output, &expected.repeat(3));
    assert_eq!(stats.bad_messages, 1);
    let (output, _) = run(
        config(InputFormat::Rtcm3, "1005(0.0001)", Some(0)),
        &input,
        anchor(53.251944),
        BLOCK,
    );
    assert_eq!(output.len(), 3);
    assert!(output.iter().all(|f| unsigned(&f.to_bytes(), 36, 12) == 0));

    // Distinguish metadata transfer from active-ID reset: rejected B has zero XYZ.
    // C test_staid precedes station writes (`src/rtcm3.c:524-542`).
    let mut changed = input;
    for offset in [BLOCK, 2 * BLOCK] {
        let frame = &mut changed[offset..offset + 27];
        for field in [58, 98, 138] {
            for bit in field..field + 38 {
                put_bits(frame, bit, 1, 0);
            }
        }
        update_crc(frame);
    }
    let (output, _) = run(
        config(InputFormat::Rtcm3, "1005(0.0001)", None),
        &changed,
        anchor(53.251944),
        BLOCK,
    );
    let c = frames(&common::read_bytes(
        "reference/str2str_convert_station_ids.rtcm3",
    ));
    let mut zero = common::read_bytes("reference/str2str_convert_id_1230.rtcm3");
    put_bits(&mut zero, 36, 12, 612);
    update_crc(&mut zero);
    equals_c(&output, &[c[0].to_bytes(), c[1].to_bytes(), zero].concat());

    // Partial observation installs ID without station metadata. Malformed message
    // then mismatch reset it before a same-ID station frame can be accepted.
    let mut converter = Rtcm3Converter::new(config(InputFormat::Rtcm3, "1005(0.0001)", None), 0);
    let mut output = Vec::new();
    let partial = common::read_bytes("rtcm/convert_id_observation.rtcm3");
    let mut other = payload(1005, 19).to_bytes();
    put_bits(&mut other, 36, 12, 612);
    update_crc(&mut other);
    converter
        .push(&partial, anchor(51.800656), 0, &mut output)
        .unwrap();
    converter
        .push(
            &[payload(1005, 2).to_bytes(), other.clone()].concat(),
            anchor(51.800656),
            0,
            &mut output,
        )
        .unwrap();
    converter
        .push(&other, anchor(51.800656), 0, &mut output)
        .unwrap();
    let base = common::read_bytes("reference/str2str_convert_id_1230.rtcm3");
    let expected: Vec<_> = [611, 0, 612]
        .into_iter()
        .flat_map(|id| {
            let mut frame = base.clone();
            put_bits(&mut frame, 36, 12, id);
            update_crc(&mut frame);
            frame
        })
        .collect();
    equals_c(&output, &expected);
    assert_eq!(converter.stats().bad_messages, 2);
}

#[test]
fn conversion_repeated_navigation_is_not_suppressed() {
    let input = common::read_bytes("raw/ubx_20080526.ubx");
    let expected = common::read_bytes("reference/ubx_all_ephemerides_1019.rtcm3");
    for options in ["", "-EPHALL", "-EPHALL -EPHALL", "-MULTICODE -EPHALL"] {
        let settings = Rtcm3ConvertConfig::new(
            InputFormat::Ubx,
            "1019",
            None,
            options,
            StationInfo::default(),
        )
        .unwrap();
        let (output, _) = run(settings, &input, anchor(44.454681), BLOCK);
        equals_c(&output, &expected);
    }
    let input = common::read_bytes("rtcm/convert_navigation_replay.rtcm3");
    for options in ["", "-EPHALL"] {
        let settings = Rtcm3ConvertConfig::new(
            InputFormat::Rtcm3,
            "1019",
            None,
            options,
            StationInfo::default(),
        )
        .unwrap();
        let (output, _) = run(settings, &input, anchor(54.674011), BLOCK);
        equals_c(
            &output,
            &common::read_bytes("reference/str2str_convert_navigation_replay.rtcm3"),
        );
    }
}

#[test]
fn conversion_navigation_keeps_c_selection() {
    let input = common::read_bytes("rtcm/convert_cycle_blocks.rtcm3");
    let mut station = StationInfo::default();
    station.position = [-3869297.51385, 3436571.33456, 3717369.3702];
    let list = "1019(0.0001),1020(0.0001),1042(0.0001),1044(0.0001),1045(0.0001),1046(0.0001),1005(0.0001)";
    let settings =
        Rtcm3ConvertConfig::new(InputFormat::Rtcm3, list, Some(611), "", station).unwrap();
    let (output, _) = run(settings, &input, anchor(58.985274), BLOCK);
    let expected = corrected(
        &input,
        &common::read_bytes("reference/str2str_convert_cycles.rtcm3"),
        true,
    );
    equals_c(&output, &expected);
    assert_eq!(output.len(), 25);

    let replay = common::read_bytes("rtcm/convert_navigation_replay.rtcm3");
    let (output, _) = run(
        config(InputFormat::Rtcm3, "1019", None),
        &replay,
        anchor(54.674011),
        BLOCK,
    );
    equals_c(
        &output,
        &common::read_bytes("reference/str2str_convert_navigation_replay.rtcm3"),
    );
    let sbas = frames(&replay)[2].to_bytes();
    let (output, _) = run(
        config(InputFormat::Rtcm3, "1019", None),
        &sbas,
        anchor(54.674011),
        BLOCK,
    );
    assert!(
        output.is_empty(),
        "SBAS first keeps absent output satellite"
    );
}

#[test]
fn conversion_preserves_encoder_state() {
    for (list, oracle, second) in [
        ("1077", "7", 56.118627),
        ("1071,1077(60)", "mixed", 57.556654),
    ] {
        let c = common::read_bytes(&format!(
            "reference/str2str_convert_cells63_history_{oracle}.rtcm3"
        ));
        let input63 = common::read_bytes("rtcm/convert_cells63_history.rtcm3");
        let (output, _) = run(
            config(InputFormat::Rtcm3, list, Some(611)),
            &input63,
            anchor(second),
            37,
        );
        equals_c(&output, &c);
        let input64 = common::read_bytes("rtcm/convert_cells64_history.rtcm3");
        let (output, _) = run(
            config(InputFormat::Rtcm3, list, Some(611)),
            &input64,
            anchor(second),
            37,
        );
        let mut expected = Vec::new();
        for frame in frames(&c) {
            let mut value = fields(&frame);
            assert_eq!(
                field_bytes(&value),
                frame.to_bytes(),
                "independent field serialization preserves all C bytes"
            );
            if value.time != 172_860_000 {
                let copied = value.cells[&(2, 2)].clone();
                assert!(value.cells.insert((1, 2), copied).is_none());
            }
            expected.extend(field_bytes(&value));
        }
        equals_c(&output, &expected);
        // Full path restarts from clean decoder/history with cloned settings.
        let settings = config(InputFormat::Rtcm3, list, Some(611));
        let (fresh, _) = run(settings.clone(), &input64, anchor(second), BLOCK);
        let (again, _) = run(settings, &input64, anchor(second), 1);
        assert_eq!(bytes(&fresh), expected);
        assert_eq!(bytes(&again), expected);
    }
}

fn payload(number: u16, length: usize) -> Rtcm3Frame {
    let mut payload = vec![0; length];
    put_bits(&mut payload, 0, 12, u32::from(number));
    Rtcm3Frame::from_payload(&payload).unwrap()
}

/// Header-only 1001, source field layout `src/rtcm3.c:309-329`, no satellites.
fn empty_epoch(tow_ms: u32) -> Vec<u8> {
    let mut frame = payload(1001, 8).to_bytes();
    put_bits(&mut frame, 36, 12, 611);
    put_bits(&mut frame, 48, 30, tow_ms);
    update_crc(&mut frame);
    frame
}

#[test]
fn conversion_message_schedule_matches_c_rules() {
    let valid = [
        "1004,1019",
        " 1005 ( 10 ) ,1077",
        "1005(0)",
        "1005(-1)",
        "1005(0.0001)",
        "1019(-1e100)",
        "1004(1e100)",
        "1005(2147483.6479)",
        "1005(-2147483.6489)",
    ];
    for list in valid {
        assert!(
            Rtcm3ConvertConfig::new(InputFormat::Ubx, list, None, "", StationInfo::default())
                .is_ok(),
            "valid list"
        );
    }
    for (list, ordinal) in [
        ("", 1),
        (" ", 1),
        (",1004", 1),
        ("1004,", 2),
        ("1004,,1019", 2),
        ("x", 1),
        ("1005(1)x", 1),
        ("1005(1", 1),
        ("1005()", 1),
        ("1005(NaN)", 1),
        ("1005(inf)", 1),
        ("1005(-inf)", 1),
        ("1005(2147483.648)", 1),
        ("1005(-2147483.649)", 1),
        ("1019(1e100)", 1),
        ("1041", 1),
        ("1107", 1),
        ("1013", 1),
        ("1137", 1),
        ("63", 1),
        ("1077,9999", 2),
        ("65536", 1),
    ] {
        let error =
            Rtcm3ConvertConfig::new(InputFormat::Ubx, list, None, "", StationInfo::default())
                .unwrap_err();
        assert!(matches!(error, Error::ConversionMessage { entry, .. } if entry == ordinal));
        assert!(
            error
                .to_string()
                .starts_with(&format!("RTCM conversion message entry {ordinal}: "))
        );
        assert!(std::error::Error::source(&error).is_none());
    }
    let full = ["1004"; 32].join(",");
    assert!(
        Rtcm3ConvertConfig::new(InputFormat::Ubx, &full, None, "", StationInfo::default()).is_ok()
    );
    let error = Rtcm3ConvertConfig::new(
        InputFormat::Ubx,
        &(full + ",1004"),
        None,
        "",
        StationInfo::default(),
    )
    .unwrap_err();
    assert!(matches!(error, Error::ConversionMessage { entry: 33, .. }));
    for options in [
        "private-value",
        "-EPHALLprivate-value",
        "-MULTICODEprivate-value",
        "-STA=private-value",
        "-INVCP",
    ] {
        for input in [InputFormat::Ubx, InputFormat::Rtcm3] {
            let error =
                Rtcm3ConvertConfig::new(input, "1004", None, options, StationInfo::default())
                    .unwrap_err();
            assert!(matches!(
                error,
                Error::Rtcm3 {
                    number: 0,
                    reason: "invalid conversion receiver options"
                }
            ));
            assert!(!format!("{error} {error:?}").contains("private-value"));
        }
    }
    assert!(InputFormat::Ubx.check_receiver_options("-EPHALL").is_err());
    assert!(
        Rtcm3ConvertConfig::new(
            InputFormat::Ubx,
            "1005",
            Some(4096),
            "",
            StationInfo::default()
        )
        .is_err()
    );
    let mut invalid_station = StationInfo::default();
    invalid_station.position[0] = f64::NAN;
    assert!(Rtcm3ConvertConfig::new(InputFormat::Ubx, "1005", None, "", invalid_station).is_err());

    // C is_tint, DTTOL=0.025; input time changes, injected tick stays fixed.
    // Week extension rounds 99975 ms below lower boundary (`src/rtcm3.c:206-208`).
    for (tow, due) in [
        (99_974, false),
        (99_975, false),
        (99_976, true),
        (100_024, true),
        (100_025, false),
        (100_026, false),
        (604_799_980, true),
        (0, true),
    ] {
        let (output, _) = run(
            config(InputFormat::Rtcm3, "1004(10)", None),
            &empty_epoch(tow),
            anchor(47.420572),
            BLOCK,
        );
        assert_eq!(output.len(), usize::from(due), "GPST interval at {tow}");
    }
    for list in ["1004", "1004(0)", "1004(-1)"] {
        let (output, _) = run(
            config(InputFormat::Rtcm3, list, None),
            &empty_epoch(123_456),
            anchor(47.420572),
            BLOCK,
        );
        assert_eq!(output.len(), 1);
    }
    // Last requested due family remains sync target even when it has zero records.
    let (output, _) = run(
        config(InputFormat::Rtcm3, "1004,1004,1087", None),
        &empty_epoch(100_000),
        anchor(47.420572),
        BLOCK,
    );
    assert_eq!(
        output.iter().map(Rtcm3Frame::number).collect::<Vec<_>>(),
        [1004, 1004, 1087]
    );
    assert!(
        output[..2]
            .iter()
            .all(|f| unsigned(&f.to_bytes(), 78, 1) == 1)
    );
    assert!(!fields(&output[2]).sync);
    assert!(fields(&output[2]).cells.is_empty());
}

#[test]
fn conversion_tick_cycles_use_initial_tick_and_signed_wrapping_difference() {
    // C tick rules, `src/streamsvr.c:365-422`; literal inputs, no wall-clock bound.
    for (initial, tick, count) in [
        (100, 30_099, 0),
        (100, 30_100, 1),
        (100, 300_100, 1),
        (u32::MAX - 20_000, 9_999, 1),
        (100, 99, 0),
        (0, i32::MAX as u32 + 1, 0),
    ] {
        let mut converter = Rtcm3Converter::new(config(InputFormat::Ubx, "1005", None), initial);
        let mut output = Vec::new();
        converter
            .push(&[0], anchor(44.454681), tick, &mut output)
            .unwrap();
        assert_eq!(output.len(), count, "initial {initial} tick {tick}");
    }
    for (list, ticks, counts) in [
        (
            "1005(1),1005(2)",
            [999, 1000, 1999, 2000, 10_000],
            [0, 1, 1, 3, 5],
        ),
        ("1005(-1)", [0, 0, 1, 1, 2], [1, 2, 3, 4, 5]),
        ("1005(0.0001)", [0, 0, 1, 1, 2], [1, 2, 3, 4, 5]),
    ] {
        let mut converter = Rtcm3Converter::new(config(InputFormat::Ubx, list, None), 0);
        let mut output = Vec::new();
        for (tick, count) in ticks.into_iter().zip(counts) {
            converter
                .push(&[], anchor(44.454681), tick, &mut output)
                .unwrap();
            assert_eq!(output.len(), count, "explicit empty caller cycle");
        }
    }
    for (period, tick, count) in [
        ("2147483.647", i32::MAX as u32 - 1, 0),
        ("2147483.647", i32::MAX as u32, 1),
        ("-1", 1001, 1),
        ("-1", 999, 0),
    ] {
        let initial = if period == "-1" { 2001 } else { 0 };
        let mut converter = Rtcm3Converter::new(
            config(InputFormat::Ubx, &format!("1005({period})"), None),
            initial,
        );
        let mut output = Vec::new();
        converter
            .push(&[], anchor(44.454681), tick, &mut output)
            .unwrap();
        assert_eq!(output.len(), count);
    }
    // Data time alone cannot replace tick; one late call never catches up.
    let mut converter = Rtcm3Converter::new(config(InputFormat::Rtcm3, "1005(1)", None), 0);
    let mut output = Vec::new();
    converter
        .push(&empty_epoch(100_000), anchor(47.420572), 0, &mut output)
        .unwrap();
    converter
        .push(&empty_epoch(200_000), anchor(47.420572), 0, &mut output)
        .unwrap();
    assert!(output.is_empty());
    converter
        .push(&[0], anchor(47.420572), 100_000, &mut output)
        .unwrap();
    assert_eq!(output.len(), 1);
}

#[test]
fn conversion_time_fallback_is_lazy() {
    let input = common::read_bytes("rtcm/convert_cycle_blocks.rtcm3");
    let input_frames = frames(&input);
    let glonass = input_frames.iter().find(|f| f.number() == 1020).unwrap();
    let galileo = input_frames.iter().find(|f| f.number() == 1045).unwrap();
    let settings = Rtcm3ConvertConfig::new(
        InputFormat::Rtcm3,
        "1020",
        None,
        "-GALINAV",
        StationInfo::default(),
    )
    .unwrap();
    let mut converter = Rtcm3Converter::new(settings, 0);
    let mut output = Vec::new();
    for ignored in [
        payload(1005, 19),
        payload(1013, 2),
        payload(1020, 2),
        galileo.clone(),
    ] {
        converter
            .push(
                &ignored.to_bytes(),
                anchor(58.985274) - 86_400.0,
                0,
                &mut output,
            )
            .unwrap();
    }
    converter
        .push(&glonass.to_bytes(), anchor(58.985274), 0, &mut output)
        .unwrap();
    let c = frames(&common::read_bytes(
        "reference/str2str_convert_cycles.rtcm3",
    ));
    let c = c.iter().find(|f| f.number() == 1020).unwrap().to_bytes();
    equals_c(&output, &corrected(&glonass.to_bytes(), &c, false));
    assert_eq!(converter.stats().bad_messages, 1);

    let mut decoder = Rtcm3Decoder::new();
    decoder.set_options(Rtcm3Options::from_options("-GALINAV").unwrap());
    assert!(matches!(
        decoder.decode_frame(galileo),
        Ok(Rtcm3Output::NoData)
    ));
    assert!(decoder.time().is_none());
    assert!(decoder.decode_frame(glonass).is_err());
    assert!(decoder.time().is_none());
    let seed = anchor(58.985274) - 86_400.0;
    decoder.set_time(seed);
    assert!(decoder.decode_frame(glonass).is_ok());
    assert_eq!(decoder.time(), Some(seed));
}

#[test]
fn conversion_prefix_and_failure_accounting() {
    // RXM-RAW interface fields: one GPS record with ambiguity outside C legacy int.
    let mut payload = vec![0; 8 + 24];
    payload[..4].copy_from_slice(&100_000_i32.to_le_bytes());
    payload[4..6].copy_from_slice(&2400_i16.to_le_bytes());
    payload[6] = 1;
    payload[8..16].copy_from_slice(&100_f64.to_le_bytes());
    payload[16..24].copy_from_slice(&1e15_f64.to_le_bytes());
    payload[28] = 1;
    payload[30] = 45;
    let bad = rtklib2_formats::ubx::Frame::new(2, 0x10, payload)
        .unwrap()
        .to_bytes();
    let source = common::read_bytes("raw/ubx_20080526.ubx");
    let expected = common::read_bytes("reference/str2str_convert_ubx.rtcm3");
    let mut input = source.clone();
    input.extend(&bad);
    input.extend([0; 17]);
    let mut converter = Rtcm3Converter::new(config(InputFormat::Ubx, "1004,1019", None), 0);
    let mut output = Vec::new();
    let error = converter
        .push(&input, anchor(44.454681), 0, &mut output)
        .unwrap_err();
    equals_c(&output, &expected);
    assert!(matches!(error, Error::Rtcm3 { number: 1004, .. }));
    let stats = converter.stats();
    assert_eq!(stats.input_bytes, (source.len() + bad.len()) as u64);
    assert_eq!(stats.generated_bytes, expected.len() as u64);
    assert_eq!(stats.generated_frames, 314);
    assert_eq!(stats.encoding_failures, 1);
}

#[test]
fn conversion_cursor_edges_and_previous_cyclic_satellite() {
    let replay = common::read_bytes("rtcm/convert_navigation_replay.rtcm3");
    let source = frames(&replay);
    let expected = frames(&common::read_bytes(
        "reference/str2str_convert_navigation_replay.rtcm3",
    ))[0]
        .to_bytes();
    let now = anchor(54.674011);
    let mut converter = Rtcm3Converter::new(config(InputFormat::Rtcm3, "1019(1)", None), 0);
    let mut output = Vec::new();
    converter
        .push(&source[0].to_bytes(), now, 0, &mut output)
        .unwrap();
    converter.push(&[0], now, 1000, &mut output).unwrap();
    assert!(
        output.is_empty(),
        "first cursor tries missing G01, not available G05"
    );
    converter.push(&[0], now, 2000, &mut output).unwrap();
    equals_c(&output, &expected);
    converter.push(&[0], now, 3000, &mut output).unwrap();
    equals_c(&output, &expected);
    // Missing table consumes tick and initial minimum cursor before any record arrives.
    let mut missing = Rtcm3Converter::new(config(InputFormat::Rtcm3, "1019(1)", None), 0);
    missing.push(&[0], now, 1000, &mut Vec::new()).unwrap();
    missing
        .push(&source[0].to_bytes(), now, 1500, &mut Vec::new())
        .unwrap();
    let mut found = Vec::new();
    missing.push(&[0], now, 1999, &mut found).unwrap();
    assert!(found.is_empty());
    missing.push(&[0], now, 2000, &mut found).unwrap();
    equals_c(&found, &expected);

    let block = common::read_bytes("rtcm/convert_cycle_blocks.rtcm3");
    let c = common::read_bytes("reference/str2str_convert_cycles.rtcm3");
    let gps: Vec<_> = frames(&c)
        .into_iter()
        .filter(|f| f.number() == 1019)
        .collect();
    let mut converter =
        Rtcm3Converter::new(config(InputFormat::Rtcm3, "1019,1019(1)", Some(611)), 0);
    let mut output = Vec::new();
    converter
        .push(&block[..BLOCK], anchor(58.985274), 0, &mut output)
        .unwrap();
    equals_c(&output, &bytes(&gps[..2]));
    converter
        .push(&[0], anchor(58.985274), 1000, &mut output)
        .unwrap();
    converter
        .push(&source[2].to_bytes(), anchor(58.985274), 1000, &mut output)
        .unwrap();
    equals_c(
        &output,
        &bytes(&[
            gps[0].clone(),
            gps[1].clone(),
            gps[0].clone(),
            gps[0].clone(),
        ]),
    );

    let mut independent =
        Rtcm3Converter::new(config(InputFormat::Rtcm3, "1019(1),1019(2)", Some(611)), 0);
    let mut output = Vec::new();
    independent
        .push(&block[..BLOCK], anchor(58.985274), 0, &mut output)
        .unwrap();
    independent
        .push(&[0], anchor(58.985274), 1000, &mut output)
        .unwrap();
    independent
        .push(&[0], anchor(58.985274), 2000, &mut output)
        .unwrap();
    independent
        .push(&[0], anchor(58.985274), 4000, &mut output)
        .unwrap();
    equals_c(
        &output,
        &bytes(&[
            gps[0].clone(),
            gps[1].clone(),
            gps[0].clone(),
            gps[0].clone(),
            gps[1].clone(),
        ]),
    );
}

#[test]
fn conversion_complete_split_and_outer_sync() {
    let input = common::read_bytes("rtcm/convert_cells64_history.rtcm3");
    let mut first = fields(&frames(&input)[0]);
    first.sync = true;
    let mut second = first.clone();
    second.sync = false;
    second.satellites = second
        .satellites
        .into_iter()
        .map(|(sat, value)| (sat + 16, value))
        .collect();
    second.cells = second
        .cells
        .into_iter()
        .map(|((sat, signal), value)| ((sat + 16, signal), value))
        .collect();
    let wide = [field_bytes(&first), field_bytes(&second)].concat();
    let (output, _) = run(
        config(InputFormat::Rtcm3, "1077,1087", Some(611)),
        &wide,
        anchor(56.118627),
        13,
    );
    let c = common::read_bytes("reference/str2str_convert_cells63_history_7.rtcm3");
    let mut expected = fields(&frames(&c)[0]);
    expected.sync = true;
    let copied = expected.cells[&(2, 2)].clone();
    expected.cells.insert((1, 2), copied);
    let mut shifted = expected.clone();
    shifted.satellites = shifted
        .satellites
        .into_iter()
        .map(|(sat, value)| (sat + 16, value))
        .collect();
    shifted.cells = shifted
        .cells
        .into_iter()
        .map(|((sat, signal), value)| ((sat + 16, signal), value))
        .collect();
    assert_eq!(
        output.len(),
        3,
        "two complete source-order GPS splits plus empty last family"
    );
    equals_c(
        &output[..2],
        &[field_bytes(&expected), field_bytes(&shifted)].concat(),
    );
    let last = fields(&output[2]);
    assert_eq!(last.number, 1087);
    assert!(!last.sync);
    assert!(last.cells.is_empty());
}

#[test]
fn conversion_damage_counts_and_safe_debug() {
    let input = common::read_bytes("rtcm/convert_id_1230.rtcm3");
    let mut damaged = input.clone();
    *damaged.last_mut().unwrap() ^= 1;
    let mut combined = damaged;
    combined.extend(payload(1005, 2).to_bytes());
    combined.extend(&input);
    let mut station = StationInfo::default();
    station.antenna_descriptor = "hidden station text".into();
    station.position = [12345.25, 54321.125, -4321.75];
    let settings =
        Rtcm3ConvertConfig::new(InputFormat::Rtcm3, "1005(0.0001)", None, "", station).unwrap();
    let debug = format!("{settings:?}");
    assert!(!debug.contains("hidden") && !debug.contains("12345.25"));
    let mut converter = Rtcm3Converter::new(settings, 0);
    let mut output = Vec::new();
    converter
        .push(&combined, anchor(50.381400), 0, &mut output)
        .unwrap();
    assert_eq!(output.len(), 1);
    let stats = converter.stats();
    assert_eq!(stats.input_bytes, combined.len() as u64);
    assert_eq!(
        (
            stats.bad_frames,
            stats.bad_messages,
            stats.encoding_failures
        ),
        (1, 1, 0)
    );
    let debug = format!("{converter:?}");
    assert!(!debug.contains("hidden") && !debug.contains("12345.25"));
}
