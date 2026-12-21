//! The RTCM 3 station encoder against the C program `str2str` at the reference commit.
//!
//! Checks: `options_station_equals_c_str2str` (a station made from options),
//! `decoded_station_equals_c_str2str` (a station decoded from a stream, with a 1230),
//! `height_out_of_range_equals_c_str2str` (an antenna height that C writes as 0),
//! `public_frames_are_written_again`, `public_station_frames_encode_again` and
//! `encoder_builds_outside_the_crate`. The build of `str2str`, the made-up input files and
//! the runs are in the section "Build of str2str and runs for the RTCM 3 station encoder"
//! of `testdata/reference/commands.txt`.

mod common;

use rtklib2_core::coord::EcefPosition;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Encoder, Rtcm3Frame, StationInfo};

/// The frames of the messages `numbers`, joined as bytes, from `encoder`. A message that the
/// encoder cannot write leaves its frame out, so the compare with the C bytes fails there.
fn encode_joined(encoder: &mut Rtcm3Encoder, numbers: &[u16]) -> Vec<u8> {
    let mut joined = Vec::new();
    for &number in numbers {
        if let Ok(frame) = encoder.encode(number, false) {
            joined.extend_from_slice(&frame.to_bytes());
        }
    }
    joined
}

/// The encoder that C `str2str` has after it decoded the stream file `relative`: the
/// station of the decoder and its station id.
fn encoder_after_decoding(relative: &str) -> Rtcm3Encoder {
    let mut decoder = Rtcm3Decoder::new();
    let bytes = common::read_bytes(relative);
    for frame in common::read_rtcm3_frames(&bytes, bytes.len()).0 {
        decoder.decode_frame(&frame).expect("decode");
    }
    let station = decoder.station().clone();
    let id = station.station_id;
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_station(station);
    // C takes the station id of the output from the decoder: 0 until a message gives an
    // id. In runs b and c message 1006 comes first, so `station_id` holds the same id.
    if let Some(id) = id {
        encoder.set_station_id(id).expect("station id");
    }
    encoder
}

/// Run a: the station comes from the options `-sta 1234`, `-px`, `-a` and `-i`. The
/// position literals are the text of `-px`: the text-to-number function of C and a Rust
/// literal both round to the nearest `f64`. The descriptor has 40 bytes, so C writes 31.
#[test]
fn options_station_equals_c_str2str() {
    let mut station = StationInfo::default();
    station.position = EcefPosition::from_raw([-3869297.51385, 3436571.33456, 3717369.3702]);
    station.antenna_descriptor = "ANTENNA DESCRIPTOR WITH 40 BYTES OF TEXT".into();
    station.antenna_serial = "ANT-SN-0042".into();
    station.antenna_setup = 7;
    station.receiver_type = "RECEIVER TYPE TEXT".into();
    station.receiver_version = "1.2.3".into();
    station.receiver_serial = "RX-SN-0007".into();
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_station(station);
    encoder.set_station_id(1234).unwrap();
    let bytes = encode_joined(&mut encoder, &[1005, 1006, 1007, 1008, 1033]);
    assert_eq!(bytes, common::read_bytes("rtcm/str2str_station_a.rtcm3"));
}

/// Run b: the station and the id come from the decoded stream. The stream has 1006, 1033
/// and 1230, so the output has the six messages of the station.
#[test]
fn decoded_station_equals_c_str2str() {
    let mut encoder = encoder_after_decoding("rtcm/station_in_b.rtcm3");
    let bytes = encode_joined(&mut encoder, &[1005, 1006, 1007, 1008, 1033, 1230]);
    assert_eq!(bytes, common::read_bytes("rtcm/str2str_station_b.rtcm3"));
}

/// Run c: the antenna height 6.5535000000000005 m is above 6.5535, so C writes 0.
#[test]
fn height_out_of_range_equals_c_str2str() {
    let mut encoder = encoder_after_decoding("rtcm/station_in_c.rtcm3");
    let bytes = encode_joined(&mut encoder, &[1005, 1006, 1007, 1008, 1033]);
    assert_eq!(bytes, common::read_bytes("rtcm/str2str_station_c.rtcm3"));
}

/// A frame that the reader gives is written again with the same bytes: header and CRC-24Q
/// of every message of two public files (their frames are contiguous from the byte
/// `start`; the C bytes of the files are the expected value, not the encoder).
#[test]
fn public_frames_are_written_again() {
    for (file, start, end, count) in [
        ("rtcm/testglo.rtcm3", 58, None, 429),
        ("rtcm/GMSD7_20121014.rtcm3", 0, Some(261_842), 1143),
    ] {
        let bytes = common::read_bytes(file);
        let end = end.unwrap_or(bytes.len());
        let frames = common::read_rtcm3_frames(&bytes, bytes.len()).0;
        assert_eq!(frames.len(), count, "{file}");
        let joined: Vec<u8> = frames.iter().flat_map(Rtcm3Frame::to_bytes).collect();
        assert_eq!(joined, bytes[start..end], "{file}");
    }
}

/// Agreement only, no C result: the station messages of two public files go through the
/// decoder of this crate and the encoder, and come out as they went in. Message 1005 of
/// `testglo.rtcm3` has the GLONASS indicator and the oscillator indicator 0; C writes both
/// as 1, so these 2 bits differ.
#[test]
fn public_station_frames_encode_again() {
    let bytes = common::read_bytes("rtcm/GMSD7_20121014.rtcm3");
    let mut decoder = Rtcm3Decoder::new();
    let mut checked = 0;
    for frame in common::read_rtcm3_frames(&bytes, bytes.len()).0 {
        if ![1007, 1008, 1033].contains(&frame.number()) {
            continue;
        }
        decoder.decode_frame(&frame).expect("decode");
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_station(decoder.station().clone());
        encoder
            .set_station_id(decoder.station().station_id.expect("id"))
            .unwrap();
        let again = encoder.encode(frame.number(), false).unwrap();
        assert_eq!(again.to_bytes(), frame.to_bytes(), "{}", frame.number());
        checked += 1;
    }
    assert_eq!(checked, 84);
    let bytes = common::read_bytes("rtcm/testglo.rtcm3");
    let mut decoder = Rtcm3Decoder::new();
    let mut checked = 0;
    for frame in common::read_rtcm3_frames(&bytes, bytes.len()).0 {
        if frame.number() != 1005 {
            continue;
        }
        decoder.decode_frame(&frame).expect("decode");
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_station(decoder.station().clone());
        encoder
            .set_station_id(decoder.station().station_id.expect("id"))
            .unwrap();
        let again = encoder.encode(1005, false).unwrap();
        let differing: Vec<usize> = (0..frame.payload().len() * 8)
            .filter(|&bit| {
                common::bit_of(frame.payload(), bit) != common::bit_of(again.payload(), bit)
            })
            .collect();
        assert_eq!(differing, [31, 72]);
        assert_eq!(common::bit_of(frame.payload(), 31), 0);
        assert_eq!(common::bit_of(again.payload(), 31), 1);
        checked += 1;
    }
    assert_eq!(checked, 19);
}

/// The encoder and the station can be made and read outside the crate. A new encoder has
/// the default station and the id 0. Known difference KD-RW4 of
/// `rtklib2_formats::rtcm3::Rtcm3Encoder` for the GLONASS alignment flag (off) and the four
/// biases (0): RTKLIB-EX sets none of them. Expected values follow the rule of rtklib2.
#[test]
fn encoder_builds_outside_the_crate() {
    for encoder in [Rtcm3Encoder::new(), Rtcm3Encoder::default()] {
        assert_eq!(encoder.station_id(), 0);
        assert_eq!(*encoder.station(), StationInfo::default());
    }
    let mut station = StationInfo::default();
    station.position = EcefPosition::from_raw([1.0, 2.0, 3.0]);
    station.antenna_setup = 9;
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_station(station.clone());
    assert_eq!(*encoder.station(), station);
}
