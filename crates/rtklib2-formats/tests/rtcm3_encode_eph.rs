//! The RTCM 3 ephemeris encoder against the C program `rnx2rtcm` at the reference commit.
//!
//! The stored file `testdata/reference/rnx2rtcm_eph.rtcm3` holds the frames that C wrote for
//! the messages 1019, 1020, 1042, 1044, 1045 and 1046 from the public RINEX files of station
//! STR1. The check `eph_frames_equal_c_rnx2rtcm` gives the encoder the records of the same
//! RINEX navigation file, one at a time, and compares its frames with the C frames. The
//! build of `rnx2rtcm`, the run and the rules of the check are in the section "Build of
//! rnx2rtcm and run for the RTCM 3 ephemeris encoders" of `testdata/reference/commands.txt`.

mod common;

use rtklib2_formats::Error;
use rtklib2_formats::rinex::read_nav;
use rtklib2_formats::rtcm3::Rtcm3Encoder;
use std::collections::BTreeMap;

/// The navigation file of the C run.
const NAV_FILE: &str = "rinex/STR100AUS_R_20263000000_01D_MN.rnx";

/// The label that ends the header of a RINEX file.
const END_OF_HEADER: &str = "END OF HEADER";

/// First column (0-based) of the label of a header line.
const LABEL_COLUMN: usize = 60;

/// Records of the file: GPS 185, GLONASS 450, Galileo 2230, BeiDou 458, QZSS 132, NavIC 12.
const RECORDS: usize = 3467;

/// The messages that C asks for a Kepler record: the list of `-typ` without 1020 (C
/// `is_nav`, `util/rnx2rtcm/rnx2rtcm.c:33-36`, loop at `145-149`).
const KEPLER_NUMBERS: [u16; 5] = [1019, 1042, 1044, 1045, 1046];

/// The message that C asks for a GLONASS record (`is_gnav`, `38`, loop at `162-166`).
const GLONASS_NUMBER: u16 = 1020;

/// The frames that C wrote, per message number: the count that C prints (`281-288`).
const C_FRAMES: [(u16, usize); 6] = [
    (1019, 185),
    (1020, 450),
    (1042, 458),
    (1044, 132),
    (1045, 1059),
    (1046, 1164),
];

/// Frames of the test that C does not write: before it writes, C drops 7 of the 3017 records
/// of the other systems as duplicates (`uniqnav`, `util/rnx2rtcm/rnx2rtcm.c:362`). They are
/// Galileo I/NAV records, so the 7 frames are of message 1046.
const LEFT_OVER: usize = 7;

/// The message of the left-over frames.
const LEFT_OVER_NUMBER: u16 = 1046;

/// Bit of a frame (header of 24 bits, then the message) that holds `ln` of 1020: the
/// message bit 230 (RTCM 10403 field order, `src/rtcm3e.c:938-962`).
const LN_FRAME_BIT: usize = 24 + 230;

/// Bytes of the CRC at the end of a frame.
const CRC_BYTES: usize = 3;

/// C frames of 1020 that have `ln` 1, as measured: the 11 records with the health 4.
const C_LN_FRAMES: usize = 11;

/// The header text and the text of each record of the navigation file.
fn split_nav(text: &str) -> (String, Vec<String>) {
    let mut header = String::new();
    let mut records: Vec<String> = Vec::new();
    let mut in_header = true;
    for line in text.split_inclusive('\n') {
        if in_header {
            header.push_str(line);
            in_header = !line
                .get(LABEL_COLUMN..)
                .is_some_and(|label| label.starts_with(END_OF_HEADER));
        } else if line.as_bytes().first().is_some_and(u8::is_ascii_uppercase) {
            records.push(line.to_string());
        } else {
            records.last_mut().expect("record").push_str(line);
        }
    }
    (header, records)
}

/// The frames of the messages `numbers` that a new encoder writes for the record `text`, as
/// `(number, bytes)`. An error that says "no frame" for its own message is no frame.
fn frames_of_record(index: usize, header: &str, text: &str) -> Vec<(u16, Vec<u8>)> {
    let nav = read_nav(format!("{header}{text}").as_bytes()).expect("record");
    assert_eq!(
        nav.ephemerides().len() + nav.glonass_ephemerides().len(),
        1,
        "record {index}: one record"
    );
    let mut encoder = Rtcm3Encoder::new();
    let numbers: &[u16] = if let Some(eph) = nav.ephemerides().first() {
        encoder.set_ephemeris(eph.clone());
        &KEPLER_NUMBERS
    } else {
        let glonass = &nav.glonass_ephemerides()[0];
        // RINEX 3.04 has no status flags, accuracy or `dtaun`: C reads them only from 3.05
        // on (`src/rinex.c:1352-1356`) and holds 0. The health bit 0 (`Bn`) and `age` are 0
        // in every record of the file.
        assert!(
            glonass.flags.is_none() && glonass.sva.is_none() && glonass.dtaun.is_none(),
            "record {index}: RINEX 3.04 GLONASS record"
        );
        assert!(
            glonass.svh & 1 == 0 && glonass.age == 0,
            "record {index}: health bit 0 and age 0"
        );
        // The bit 3 of the health is `ln`: with it 0 the port writes `ln` 0.
        assert!(glonass.svh < 8, "record {index}: health below 8");
        encoder.set_glonass_ephemeris(glonass.clone());
        &[GLONASS_NUMBER]
    };
    let mut frames = Vec::new();
    for &number in numbers {
        match encoder.encode(number, false) {
            Ok(frame) => frames.push((number, frame.to_bytes())),
            Err(Error::Rtcm3 { number: found, .. }) if found == number => {}
            other => panic!("record {index}, message {number}: {other:?}"),
        }
    }
    frames
}

/// The bytes that the compare uses: a 1020 frame without its CRC and with `ln` 0, the value
/// that the port writes for the health of every record of the file (KD-RW8 of
/// `Rtcm3Encoder`); another frame as it is. The frames of the port pass the CRC check in
/// `eph_frames_equal_c_rnx2rtcm`.
fn compared_bytes(number: u16, bytes: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    if number == GLONASS_NUMBER {
        bytes.truncate(bytes.len() - CRC_BYTES);
        bytes[LN_FRAME_BIT / 8] &= !(0x80 >> (LN_FRAME_BIT % 8));
    }
    bytes
}

/// Each C frame equals one frame of the encoder, and the encoder has 7 more, all of message
/// 1046. Every other bit equals C. For 1020 the compare leaves out the CRC and sets `ln` to 0
/// in the C frame: the port writes `ln` from the bit 3 of the health, which is 0 in every
/// record of the file, and C writes `Cn_a` there (KD-RW8 of `Rtcm3Encoder`). The 1020
/// frames of the port pass the CRC check, and 11 C frames have `ln` 1.
#[test]
fn eph_frames_equal_c_rnx2rtcm() {
    let text = std::fs::read_to_string(common::testdata(NAV_FILE)).expect("navigation file");
    let (header, records) = split_nav(&text);
    assert_eq!(records.len(), RECORDS);
    let bytes = common::read_bytes("reference/rnx2rtcm_eph.rtcm3");
    let (c_frames, reader) = common::read_rtcm3_frames(&bytes, bytes.len());
    assert_eq!(reader.stats().bad_crc, 0, "the C output has no bad frame");
    for (number, count) in C_FRAMES {
        let found = c_frames
            .iter()
            .filter(|frame| frame.number() == number)
            .count();
        assert_eq!(found, count, "C frames of message {number}");
    }
    let mut test_frames: BTreeMap<(u16, Vec<u8>), usize> = BTreeMap::new();
    let mut test_count = BTreeMap::new();
    let mut port_glonass: Vec<u8> = Vec::new();
    for (index, record) in records.iter().enumerate() {
        for (number, frame) in frames_of_record(index, &header, record) {
            *test_count.entry(number).or_insert(0_usize) += 1;
            if number == GLONASS_NUMBER {
                port_glonass.extend_from_slice(&frame);
            }
            *test_frames
                .entry((number, compared_bytes(number, &frame)))
                .or_insert(0) += 1;
        }
    }
    for (index, frame) in c_frames.iter().enumerate() {
        let key = (
            frame.number(),
            compared_bytes(frame.number(), &frame.to_bytes()),
        );
        match test_frames.get_mut(&key) {
            Some(left) if *left > 0 => *left -= 1,
            _ => panic!(
                "frame {index}, message {}: no record gives the C bytes",
                frame.number()
            ),
        }
    }
    for (number, count) in C_FRAMES {
        println!(
            "message {number}: C {count} frames, test {} frames",
            test_count.get(&number).copied().unwrap_or(0)
        );
    }
    let (port_frames, port_reader) = common::read_rtcm3_frames(&port_glonass, port_glonass.len());
    assert_eq!(
        port_reader.stats().bad_crc,
        0,
        "port 1020 frames pass the CRC"
    );
    assert_eq!(port_frames.len(), 450, "port 1020 frames");
    let c_ln = c_frames
        .iter()
        .filter(|frame| {
            frame.number() == GLONASS_NUMBER && common::bit_of(&frame.to_bytes(), LN_FRAME_BIT) == 1
        })
        .count();
    println!("C 1020 frames with ln 1: {c_ln}");
    assert_eq!(c_ln, C_LN_FRAMES, "C 1020 frames with ln 1");
    let left: Vec<u16> = test_frames
        .iter()
        .flat_map(|((number, _), count)| std::iter::repeat_n(*number, *count))
        .collect();
    println!("left over: {}", left.len());
    assert_eq!(left, vec![LEFT_OVER_NUMBER; LEFT_OVER], "left-over frames");
}
