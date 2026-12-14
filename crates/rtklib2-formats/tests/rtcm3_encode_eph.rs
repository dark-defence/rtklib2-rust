//! The RTCM 3 ephemeris encoder against the C program `rnx2rtcm` at the reference commit.
//!
//! The stored file `testdata/reference/rnx2rtcm_eph.rtcm3` holds the frames that C wrote for
//! the messages 1019, 1020, 1042, 1044, 1045 and 1046 from the public RINEX files of station
//! STR1. The check `eph_frames_equal_c_rnx2rtcm` decodes each frame, hands the record to the
//! encoder and compares the encoded bytes with the C frame. A frame that the decoder drops as
//! unchanged is counted and not encoded: C writes the frame of a record that came from a
//! RINEX file, and the decoder keeps only the first of equal records, as C does without the
//! option `-EPHALL`. The build of `rnx2rtcm` and the run are in the section "Build of
//! rnx2rtcm and run for the RTCM 3 ephemeris encoders" of `testdata/reference/commands.txt`.

mod common;

use rtklib2_core::time::Time;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Encoder, Rtcm3Output};

/// The message numbers that the C run wrote.
const NUMBERS: [u16; 6] = [1019, 1020, 1042, 1044, 1045, 1046];

/// The time of the decoder: noon of the day of the RINEX data, 2026-10-27 (day 300). The
/// decoder puts the time of day of a GLONASS record on the day nearest to its time
/// (`src/rtcm3.c:943-950`), so noon gives every record of the day its own day, which `NT`
/// of the frame holds.
const DATA_TIME: [f64; 6] = [2026.0, 10.0, 27.0, 12.0, 0.0, 0.0];

/// Bits of the frame header before the payload.
const HEADER_BITS: usize = 24;

/// Start (in payload bits) and width of the 2 bits `M` of message 1020. The message number
/// takes 12 bits and the fields before `M` take 267 more (`src/rtcm3e.c:938-968`: 36 for the
/// first fields, 3 times 56 for the axes, then 1, 11, 2, 1, 22, 5, 5, 1, 4 and 11).
const M_1020: (usize, usize) = (12 + 267, 2);

/// Place of `M` in the status flags of a GLONASS record: bits 7 and 8 (`src/rtcm3e.c:931`).
const M_FLAGS_SHIFT: u32 = 7;

/// Start (in payload bits) and width of the field `iode` of message 1042: the number 12,
/// the PRN 6, the week 13, `sva` 4 and `idot` 14 come first (`src/rtcm3e.c:1336-1341`).
const IODE_1042: (usize, usize) = (12 + 6 + 13 + 4 + 14, 5);

/// The unsigned field `(start, width)` of a frame, from its bytes.
fn field_of_frame(bytes: &[u8], (start, width): (usize, usize)) -> u32 {
    (HEADER_BITS + start..HEADER_BITS + start + width).fold(0, |value, bit| {
        (value << 1) | u32::from((bytes[bit / 8] >> (7 - bit % 8)) & 1)
    })
}

/// The record that C had, when the decoder cannot give it back. C reads 2 bits at the place of
/// the top bits of `NT` instead of `M` (`src/rtcm3.c:924`) and skips the 5 bits `iode` of
/// message 1042 (`src/rtcm3.c:1473`), so these two values do not survive the decoder. The
/// check takes them from the C frame and sets them in the record before it encodes.
fn restore_c_fields(number: u16, bytes: &[u8], event: &mut NavEvent) {
    match event {
        NavEvent::GlonassEphemeris(eph) => {
            let m = field_of_frame(bytes, M_1020) as i32;
            let flags = eph.flags.expect("flags") & !(3 << M_FLAGS_SHIFT);
            eph.flags = Some(flags | (m << M_FLAGS_SHIFT));
        }
        NavEvent::Ephemeris(eph) if number == 1042 => {
            eph.iode = field_of_frame(bytes, IODE_1042) as i32;
        }
        _ => {}
    }
}

/// Every frame of the C output, decoded and encoded again, gives the C bytes.
#[test]
fn eph_frames_equal_c_rnx2rtcm() {
    let bytes = common::read_bytes("reference/rnx2rtcm_eph.rtcm3");
    let (frames, reader) = common::read_rtcm3_frames(&bytes, bytes.len());
    assert_eq!(reader.stats().bad_crc, 0, "the C output has no bad frame");
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(DATA_TIME).expect("time"));
    let mut encoder = Rtcm3Encoder::new();
    let mut encoded = [0_usize; NUMBERS.len()];
    let mut unchanged = [0_usize; NUMBERS.len()];
    for (index, frame) in frames.iter().enumerate() {
        let number = frame.number();
        let slot = NUMBERS
            .iter()
            .position(|&known| known == number)
            .unwrap_or_else(|| panic!("frame {index}: number {number} was not asked from C"));
        match decoder.decode_frame(frame) {
            Ok(Rtcm3Output::Navigation(mut event)) => {
                restore_c_fields(number, &frame.to_bytes(), &mut event);
                match event {
                    NavEvent::Ephemeris(eph) => encoder.set_ephemeris(eph),
                    NavEvent::GlonassEphemeris(eph) => encoder.set_glonass_ephemeris(eph),
                    other => panic!("frame {index}, message {number}: {other:?}"),
                }
            }
            Ok(Rtcm3Output::NoData) => {
                unchanged[slot] += 1;
                continue;
            }
            other => panic!("frame {index}, message {number}: {other:?}"),
        }
        let written = encoder
            .encode(number, false)
            .unwrap_or_else(|error| panic!("frame {index}, message {number}: {error:?}"));
        assert_eq!(
            written.to_bytes(),
            frame.to_bytes(),
            "frame {index}, message {number}: bytes differ from C"
        );
        encoded[slot] += 1;
    }
    for (slot, number) in NUMBERS.iter().enumerate() {
        println!(
            "message {number}: {} frames, {} encoded, {} unchanged",
            encoded[slot] + unchanged[slot],
            encoded[slot],
            unchanged[slot]
        );
        assert!(encoded[slot] > 0, "message {number} has no encoded frame");
    }
    let (total_encoded, total_unchanged) = (
        encoded.iter().sum::<usize>(),
        unchanged.iter().sum::<usize>(),
    );
    println!(
        "frames {}, encoded {total_encoded}, unchanged {total_unchanged}",
        frames.len()
    );
    assert_eq!(total_encoded + total_unchanged, frames.len());
}
