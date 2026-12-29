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

use rtcm3_encoding::{field_bytes, fields, legacy_fields, put_bits, unsigned, update_crc};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::Error;
use rtklib2_formats::convert::options::InputFormat;
use rtklib2_formats::rtcm3::{
    ConverterStats, Rtcm3ConvertConfig, Rtcm3Converter, Rtcm3Decoder, Rtcm3Encoder, Rtcm3Frame,
    Rtcm3Options, Rtcm3Output, StationInfo,
};

/// C positive-read block size; cycles run once after each block.
const BLOCK: usize = 32768;
/// Serialized field positions; message ln=230, M=279..280 (RTCM 10403).
const LN: usize = 24 + 230;
const M: usize = 24 + 279;

fn anchor(second: f64) -> Time {
    // Independent launch UTC + 18 s, pinned leap table; never read expected output.
    Time::from_calendar(CalendarFields::from_raw([
        2026.0, 12.0, 19.0, 15.0, 38.0, second,
    ]))
    .unwrap()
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
    station.position = EcefPosition::from_raw([-3869297.51385, 3436571.33456, 3717369.3702]);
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

    // Distinguish metadata transfer from active-ID reset: rejected B has zero XYZ. C
    // checks the station id before station writes.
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
    station.position = EcefPosition::from_raw([-3869297.51385, 3436571.33456, 3717369.3702]);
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

/// Known difference KD-RW11 of `rtklib2_formats::rtcm3::Rtcm3Encoder`: a source slot
/// with no phase gives the invalid fine phase (-8388608), where RTKLIB-EX writes a
/// phase from the retained offset, and the later phases (315, -1585460) follow the
/// history. Expected values follow the rule of rtklib2; the epochs with all phases
/// equal the stored C bytes.
#[test]
fn conversion_missing_phase_preserves_next_measurement() {
    // Controlled STR1 derivative from "MSM encoder reference runs". Only middle
    // G02/1C phase becomes missing. First residual gives 712 L1 cycles of offset;
    // one MSM7 phase unit is 299792.458 m times 2^-31. Round residual minus offset:
    // 970855 gives 315; -614920 gives -1585460. Missing input has no phase value.
    let mut source = rtcm3_encoding::controls(7);
    let original = common::read_bytes("reference/msm_cells63_history_7.rtcm3");
    let source_bytes: Vec<_> = source.iter().flat_map(field_bytes).collect();
    assert_eq!(
        source_bytes, original,
        "source identity before controlled change"
    );
    for (index, (phase, lock)) in [(970_855, 0), (866_641, 346), (-614_920, 378)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            source[index].cells[&(2, 2)][1..3],
            [Some(phase), Some(lock)],
            "source phase and lock assumptions"
        );
        assert_eq!(
            source[index].signals,
            [2, 10, 16, 23],
            "source signal layout"
        );
        assert_eq!(
            source[index].satellites.len(),
            16,
            "source satellite layout"
        );
        assert_eq!(source[index].cells.len(), 63, "source active cells");
    }
    let before = frames(&original);
    // 24 framing + 169 MSM header + 64 cell mask + 16*36 satellite bits +
    // 63*20 fine P bits + 3*24 preceding phase bits = bit 2165 (zero based).
    const PHASE_AT: usize = 2165;
    assert_eq!(
        unsigned(&before[1].to_bytes(), PHASE_AT, 24),
        866_641,
        "target phase bit location"
    );
    source[1].cells.get_mut(&(2, 2)).unwrap()[1] = Some(-8_388_608);
    let changed = source.iter().flat_map(field_bytes).collect::<Vec<_>>();
    let mut patched = before[1].to_bytes();
    put_bits(&mut patched, PHASE_AT, 24, 1 << 23);
    update_crc(&mut patched);
    assert_eq!(
        frames(&changed)[1].to_bytes(),
        patched,
        "only target phase bits and CRC changed"
    );
    let now = anchor(56.118627);
    let (control, control_stats) = run(
        config(InputFormat::Rtcm3, "1077", Some(611)),
        &original,
        now,
        37,
    );
    let (output, stats) = run(
        config(InputFormat::Rtcm3, "1077", Some(611)),
        &changed,
        now,
        37,
    );
    assert_eq!(control.len(), 3, "fully measured control epochs");
    assert_eq!(output.len(), 3, "changed input epochs");
    assert_eq!(
        stats, control_stats,
        "phase presence preserves converter accounting"
    );
    assert_eq!(
        (
            stats.input_bytes,
            stats.generated_frames,
            stats.generated_bytes
        ),
        (2214, 3, bytes(&output).len() as u64),
        "complete conversion accounting"
    );
    assert_eq!(
        (
            stats.bad_frames,
            stats.bad_messages,
            stats.encoding_failures
        ),
        (0, 0, 0),
        "no framing, decode or encode failures"
    );
    assert_eq!(
        fields(&control[1]).cells[&(2, 2)][1],
        Some(-103_899),
        "measured control retains middle phase"
    );
    for (index, expected) in [315, -8_388_608, -1_585_460].into_iter().enumerate() {
        let actual = fields(&output[index]);
        assert_eq!(
            actual.cells[&(2, 2)][1],
            Some(expected),
            "phase derived from source and presence"
        );
        assert_eq!(
            actual.cells[&(2, 2)][2],
            Some([0, 346, 378][index]),
            "lock continues through absent phase"
        );
        let mut expected = fields(&control[index]);
        if index == 1 {
            expected.cells.get_mut(&(2, 2)).unwrap()[1] = Some(-8_388_608);
        }
        assert_eq!(
            output[index].to_bytes(),
            field_bytes(&expected),
            "all other bytes and following measured epoch unchanged"
        );
    }
    let decode = |input: &[Rtcm3Frame]| {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(now);
        input
            .iter()
            .map(|frame| {
                let Rtcm3Output::Epoch(epoch) = decoder.decode_frame(frame).unwrap() else {
                    panic!("one complete observation epoch per frame");
                };
                epoch
            })
            .collect::<Vec<_>>()
    };
    let original_epochs = decode(&before);
    let changed_epochs = decode(&frames(&changed));
    let control_epochs = decode(&control);
    let output_epochs = decode(&frames(&bytes(&output)));
    for index in 0..3 {
        for (complete, revised) in [
            (&original_epochs, &changed_epochs),
            (&control_epochs, &output_epochs),
        ] {
            let mut expected = complete[index].clone();
            let signal = expected
                .satellites
                .iter_mut()
                .find(|sat| sat.satellite.to_string() == "G02")
                .unwrap()
                .signals
                .iter_mut()
                .find(|signal| signal.code == rtklib2_core::signal::Code::L1C)
                .unwrap();
            assert!(
                signal.pseudorange.is_some() && signal.phase.is_some(),
                "real source pseudorange and measured phase"
            );
            assert_eq!(signal.lli & 1, u8::from(index == 0), "first slip only");
            if index == 1 {
                signal.phase = None;
            }
            assert_eq!(
                revised[index], expected,
                "public readback preserves all observations except absent middle phase"
            );
        }
    }
}

/// The 63-cell input equals the stored C bytes. Known difference KD-RW9 of
/// `rtklib2_formats::rtcm3::Rtcm3Encoder` for the 64-cell input: RTKLIB-EX skips cell
/// 64 and this encoder keeps it, so the expected bytes are the C bytes with the cell
/// (1,2) inserted as a copy of the cell (2,2). Expected values follow the rule of
/// rtklib2 for that cell.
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

/// Header-only 1001, source field layout, no satellites.
fn empty_epoch(tow_ms: u32) -> Vec<u8> {
    let mut frame = payload(1001, 8).to_bytes();
    put_bits(&mut frame, 36, 12, 611);
    put_bits(&mut frame, 48, 30, tow_ms);
    update_crc(&mut frame);
    frame
}

/// The message list and the schedule. Known difference KD-CV1 of
/// `rtklib2_formats::rtcm3` for the lists that give an error: RTKLIB-EX skips a bad
/// entry and stops after 32 entries, so no C value exists for those lists. The
/// time-interval and cycle cases equal RTKLIB-EX. Expected values for the error lists
/// follow the rule of rtklib2.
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
    invalid_station.position = EcefPosition::from_raw([f64::NAN, 0.0, 0.0]);
    assert!(Rtcm3ConvertConfig::new(InputFormat::Ubx, "1005", None, "", invalid_station).is_err());

    // C time-interval test, tolerance 0.025 s; input time changes, injected tick
    // stays fixed. Week extension rounds 99975 ms below lower boundary.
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
    // C tick rules; literal inputs, no wall-clock bound.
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

/// Known difference KD-RC5 of `rtklib2_formats::rtcm3::Rtcm3Decoder`: a message that
/// needs the time gives an error while the decoder has no time, where RTKLIB-EX takes
/// the clock of the computer; the converter supplies the time at its first actual
/// use. Expected values for the decoder errors follow the rule of rtklib2.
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

/// An encoding failure gives an error with the frames written before it: known
/// difference KD-CV2 of `rtklib2_formats::rtcm3` (RTKLIB-EX skips a failed write with
/// no message). The failure is a legacy ambiguity outside the 32-bit integer, which
/// is KD-RW10 of `rtklib2_formats::rtcm3::Rtcm3Encoder` (RTKLIB-EX casts it with an
/// undefined result). The frames before the failure equal the stored C bytes; the
/// counters follow the rule of rtklib2.
#[test]
fn conversion_prefix_and_failure_accounting() {
    // RXM-RAW interface fields: one GPS record with ambiguity outside C legacy int.
    let bad = common::legacy_ambiguity_overflow_ubx();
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

/// Known difference KD-RW9 of `rtklib2_formats::rtcm3::Rtcm3Encoder`: the expected
/// frame is the stored C frame with cell 64 inserted (RTKLIB-EX skips it). Expected
/// values follow the rule of rtklib2 for that cell; the split and the sync flags are
/// made-up data.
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

/// A damaged frame is counted and decoding goes on (KD-CV2 of
/// `rtklib2_formats::rtcm3`); the counters and the debug text follow the rule of
/// rtklib2, made-up data.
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
    station.position = EcefPosition::from_raw([12345.25, 54321.125, -4321.75]);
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

/// Source-only time rules: C headers read current time, locks read record time. No
/// new C capture.
fn header_time(number: u16, gpst_ms: u32) -> u32 {
    // Pinned leap table has GPST-UTC=18 s; GLONASS is UTC+3 h. BDT=GPST-14 s.
    const WEEK_MS: u32 = 604_800_000;
    const DAY_MS: u32 = 86_400_000;
    let glonass = (gpst_ms + 10_800_000 - 18_000) % WEEK_MS;
    match number {
        1009..=1012 => glonass % DAY_MS,
        1081..=1087 => ((glonass / DAY_MS) << 27) | (glonass % DAY_MS),
        1121..=1127 => (gpst_ms + WEEK_MS - 14_000) % WEEK_MS,
        _ => gpst_ms,
    }
}

fn assert_current_headers(output: &[Rtcm3Frame], gpst_ms: u32) {
    for (index, frame) in output.iter().enumerate() {
        let (time, sync, station) = if frame.number() <= 1012 {
            let view = legacy_fields(frame);
            (view.time, view.sync, view.station)
        } else {
            let view = fields(frame);
            (view.time, view.sync, view.station)
        };
        assert_eq!(
            time,
            header_time(frame.number(), gpst_ms),
            "current header time, kind {}",
            frame.number()
        );
        assert_eq!(
            sync,
            index + 1 < output.len(),
            "requested order and outer sync"
        );
        assert_eq!(station, 0, "source station ID");
    }
}

fn legacy_completion(number: u16, gpst_ms: u32, count: u32) -> Rtcm3Frame {
    let mut value = payload(number, 8).to_bytes();
    let glonass = number >= 1009;
    let width = if glonass { 27 } else { 30 };
    put_bits(&mut value, 48, width, header_time(number, gpst_ms));
    put_bits(&mut value, 48 + width + 1, 5, count);
    update_crc(&mut value);
    frames(&value).remove(0)
}

fn msm_completion(number: u16, gpst_ms: u32, short_body: bool) -> Rtcm3Frame {
    // Number/ID/time/sync/IODS/flags plus 64/32 masks: 169 payload bits. Short body
    // has one declared cell.
    let mut value = payload(number, 22).to_bytes();
    put_bits(&mut value, 48, 30, header_time(number, gpst_ms));
    if short_body {
        put_bits(&mut value, 97, 1, 1);
        put_bits(&mut value, 162, 1, 1);
        put_bits(&mut value, 193, 1, 1);
    }
    update_crc(&mut value);
    frames(&value).remove(0)
}

/// Known difference KD-RW9 of `rtklib2_formats::rtcm3::Rtcm3Encoder` for the 64 cells
/// in the dense frame and in both split pieces: RTKLIB-EX skips cell 64. The other
/// asserts (times, lock codes, record history) are made-up data with no C value;
/// their expected values follow the rule of rtklib2.
#[test]
fn conversion_current_header_time_keeps_record_history() {
    // Dynamic public source selection. No result or clock comes from expected output.
    const T0: u32 = 515_220_000;
    const T1: u32 = T0 + 17_000;
    const T2: u32 = T0 + 35_000;
    let source = frames(&common::read_bytes("rtcm/testglo.rtcm3"))
        .into_iter()
        .find(|f| f.number() == 1004 && legacy_fields(f).sync)
        .unwrap();
    let original = legacy_fields(&source);
    assert_eq!((original.station, original.time), (0, T0));
    let incoming = original.records.iter().find(|r| r.prn == 3).unwrap();
    assert_eq!(
        incoming.lock, 127,
        "positive source lock distinguishes retained record time"
    );
    assert_ne!(incoming.phase, -(1 << 19), "valid source phase");
    let now = anchor(47.420572);
    let t0 = Time::from_calendar(CalendarFields::from_raw([
        2026.0, 12.0, 18.0, 23.0, 7.0, 0.0,
    ]))
    .unwrap();
    let ending = legacy_completion(1001, T1, 0);
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(now);
    assert!(matches!(
        decoder.decode_frame(&source),
        Ok(Rtcm3Output::NoData)
    ));
    assert_eq!(decoder.time(), Some(t0));
    let Rtcm3Output::Epoch(retained) = decoder.decode_frame(&ending).unwrap() else {
        panic!("completed retained epoch");
    };
    assert_eq!(decoder.time(), Some(t0 + 17.0), "current decoder time");
    assert_eq!(retained.time, t0, "first record time stays unchanged");
    assert_eq!(retained.satellites.len(), original.records.len());
    let g03 = retained
        .satellites
        .iter()
        .find(|r| r.satellite.to_string() == "G03")
        .unwrap();
    let signal = g03.source_signal(0).unwrap();
    assert!(signal.phase.is_some());
    assert_eq!(
        signal.lli & 1,
        0,
        "positive incoming lock causes no target slip"
    );

    let mut follow = source.to_bytes();
    put_bits(&mut follow, 48, 30, T2);
    put_bits(&mut follow, 78, 1, 0);
    update_crc(&mut follow);
    assert_eq!(legacy_fields(&frames(&follow)[0]).records, original.records);
    let Rtcm3Output::Epoch(new_epoch) = decoder.decode_frame(&frames(&follow)[0]).unwrap() else {
        panic!("populated new epoch");
    };
    assert_eq!(
        new_epoch.time,
        t0 + 35.0,
        "populated frame resets retained records"
    );
    assert_eq!(
        new_epoch
            .satellites
            .iter()
            .find(|r| r.satellite.to_string() == "G03")
            .unwrap()
            .source_signal(0)
            .unwrap()
            .lli
            & 1,
        0
    );

    let mut converter = Rtcm3Converter::new(config(InputFormat::Rtcm3, "1004,1074,1077", None), 0);
    let mut output = Vec::new();
    converter
        .push(&source.to_bytes(), now, 0, &mut output)
        .unwrap();
    assert!(output.is_empty(), "partial source gives no epoch output");
    converter
        .push(&ending.to_bytes(), now, 0, &mut output)
        .unwrap();
    assert_eq!(
        output.iter().map(Rtcm3Frame::number).collect::<Vec<_>>(),
        [1004, 1074, 1077]
    );
    assert_current_headers(&output, T1);
    converter.push(&follow, now, 0, &mut output).unwrap();
    assert_eq!(output.len(), 6);
    assert_current_headers(&output[3..], T2);
    let first = legacy_fields(&output[0]);
    let last = legacy_fields(&output[3]);
    let first_g03 = first.records.iter().find(|r| r.prn == 3).unwrap();
    let last_g03 = last.records.iter().find(|r| r.prn == 3).unwrap();
    // Legacy lock code of 35: (35+24)/2=29; MSM lock code of 35: 11; extended MSM
    // lock code of 35: (35000+327680)/1024=354 (the lock tables of C).
    assert_eq!(
        last_g03.lock, 29,
        "record-time legacy lock; header-time substitution gives 18"
    );
    assert_eq!(first_g03.phase, last_g03.phase);
    assert_eq!(first_g03.cnr, last_g03.cnr);
    for (first_index, last_index, lock) in [(1, 4, 11), (2, 5, 354)] {
        let first = fields(&output[first_index]);
        let last = fields(&output[last_index]);
        assert_eq!(
            last.cells[&(3, 2)][2],
            Some(lock),
            "record-time MSM lock; header-time substitution gives 10 or 323"
        );
        let mut old = first.cells[&(3, 2)].clone();
        let mut new = last.cells[&(3, 2)].clone();
        old[2] = None;
        new[2] = None;
        assert_eq!(
            new, old,
            "phase, half-cycle, CNR and remaining cell values stay intact"
        );
    }

    let same_time = legacy_completion(1001, T0, 0);
    let mut same_decoder = Rtcm3Decoder::new();
    same_decoder.set_time(now);
    same_decoder.decode_frame(&source).unwrap();
    let Rtcm3Output::Epoch(same_records) = same_decoder.decode_frame(&same_time).unwrap() else {
        panic!("same-time completion");
    };
    assert_eq!(retained, same_records, "only current decoder time changes");
    let mut direct = Rtcm3Encoder::new();
    direct.set_observations(retained.clone()).unwrap();
    assert_current_headers(
        &[
            direct.encode(1004, true).unwrap(),
            direct.encode(1074, true).unwrap(),
            direct.encode_msm(1077, false).unwrap().remove(0),
        ],
        T0,
    );

    let list = "1004,1012,1077,1087,1097,1117,1127";
    let mut endings: Vec<_> = [1001, 1002, 1003, 1004, 1009, 1010, 1011, 1012]
        .into_iter()
        .map(|number| legacy_completion(number, T1, 0))
        .collect();
    endings.extend(
        [1002, 1004, 1010, 1012]
            .into_iter()
            .map(|number| legacy_completion(number, T1, 1)),
    );
    for kind in 1..=3 {
        let mut value = frames(&common::read_bytes(&format!(
            "reference/msm_ubx_{kind}.rtcm3"
        )))[0]
            .to_bytes();
        put_bits(&mut value, 36, 12, 0);
        put_bits(&mut value, 48, 30, T1);
        put_bits(&mut value, 78, 1, 0);
        update_crc(&mut value);
        endings.push(frames(&value).remove(0));
    }
    for base in [1070, 1080, 1090, 1110, 1120] {
        for kind in 1..=7 {
            endings.push(msm_completion(base + kind, T1, false));
        }
        for kind in 4..=7 {
            endings.push(msm_completion(base + kind, T1, true));
        }
    }
    for ending in endings {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(now);
        decoder.decode_frame(&source).unwrap();
        let Rtcm3Output::Epoch(epoch) = decoder.decode_frame(&ending).unwrap() else {
            panic!("retained completion kind {}", ending.number());
        };
        assert_eq!(decoder.time(), Some(t0 + 17.0));
        assert_eq!(
            epoch,
            retained,
            "same retained record values/slots, kind {}",
            ending.number()
        );
        let (output, stats) = run(
            config(InputFormat::Rtcm3, list, None),
            &[source.to_bytes(), ending.to_bytes()].concat(),
            now,
            BLOCK,
        );
        assert_eq!(
            output.iter().map(Rtcm3Frame::number).collect::<Vec<_>>(),
            [1004, 1012, 1077, 1087, 1097, 1117, 1127]
        );
        assert_current_headers(&output, T1);
        assert_eq!(
            stats.bad_messages, 0,
            "header-accepted completion is ordinary data"
        );
    }
    let (skipped, _) = run(
        config(InputFormat::Rtcm3, "1004(10),1077(10)", None),
        &[source.to_bytes(), ending.to_bytes()].concat(),
        now,
        BLOCK,
    );
    assert!(skipped.is_empty(), "T0 is due, current T1 is not due");
    let (due, _) = run(
        config(InputFormat::Rtcm3, "1004(10),1077(10)", None),
        &[source.to_bytes(), same_time.to_bytes()].concat(),
        now,
        BLOCK,
    );
    assert_eq!(due.len(), 2, "same-time supporting control is due");
    assert_current_headers(&due, T0);
    let (empty, _) = run(
        config(InputFormat::Rtcm3, list, None),
        &ending.to_bytes(),
        now,
        BLOCK,
    );
    assert_eq!(
        empty.len(),
        7,
        "truly empty epoch writes empty family headers"
    );
    assert_current_headers(&empty, T1);
    assert!(legacy_fields(&empty[0]).records.is_empty());
    assert!(empty[2..].iter().all(|f| fields(f).cells.is_empty()));

    // Two partial GPS pieces retain 32 records, requiring two output split pieces.
    // Shift only second input satellite mask; numeric/metadata body stays unchanged.
    let history = frames(&common::read_bytes("rtcm/convert_cells64_history.rtcm3"));
    let dense = fields(&history[0]);
    assert_eq!(
        dense.satellites.keys().copied().collect::<Vec<_>>(),
        (1..=16).collect::<Vec<_>>()
    );
    assert_eq!(dense.cells.len(), 64);
    let mut first = history[0].to_bytes();
    put_bits(&mut first, 36, 12, 0);
    put_bits(&mut first, 78, 1, 1);
    update_crc(&mut first);
    let mut second = first.clone();
    for bit in 0..64 {
        put_bits(&mut second, 97 + bit, 1, u32::from((16..32).contains(&bit)));
    }
    update_crc(&mut second);
    let close = msm_completion(1071, dense.time + 17_000, false).to_bytes();
    let (split, _) = run(
        config(InputFormat::Rtcm3, "1077,1087", None),
        &[first, second, close].concat(),
        anchor(56.118627),
        BLOCK,
    );
    assert_eq!(
        split.iter().map(Rtcm3Frame::number).collect::<Vec<_>>(),
        [1077, 1077, 1087]
    );
    assert_current_headers(&split, dense.time + 17_000);
    assert_eq!(fields(&split[0]).cells.len(), 64);
    assert_eq!(fields(&split[1]).cells.len(), 64);
    assert_eq!(
        fields(&split[0])
            .satellites
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        (1..=16).collect::<Vec<_>>()
    );
    assert_eq!(
        fields(&split[1])
            .satellites
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        (17..=32).collect::<Vec<_>>()
    );

    // Valid empty RXM-RAW keeps its own time, independent of supplied RTCM clock.
    let mut raw = vec![0; 8];
    raw[..4].copy_from_slice(&(T1 as i32).to_le_bytes());
    raw[4..6].copy_from_slice(&2400_i16.to_le_bytes());
    let raw = rtklib2_formats::ubx::Frame::new(2, 0x10, raw)
        .unwrap()
        .to_bytes();
    let (empty_raw, _) = run(config(InputFormat::Ubx, list, None), &raw, now, BLOCK);
    assert_eq!(empty_raw.len(), 7);
    assert_current_headers(&empty_raw, T1);
    assert!(legacy_fields(&empty_raw[0]).records.is_empty());
    assert!(empty_raw[2..].iter().all(|f| fields(f).cells.is_empty()));
}

/// State space messages give no output frame and do not count as bad messages.
#[test]
fn corrections_are_no_bad_messages() {
    let input = common::read_bytes("rtcm/ssr_kinds.rtcm3");
    let settings = config(InputFormat::Rtcm3, "1019", None);
    let now = Time::from_gps_week(2442, 174_600.0).unwrap();
    let (output, stats) = run(settings, &input, now, BLOCK);
    assert!(output.is_empty());
    assert_eq!(stats.input_bytes, input.len() as u64);
    assert_eq!((stats.bad_frames, stats.bad_messages), (0, 0));
}
