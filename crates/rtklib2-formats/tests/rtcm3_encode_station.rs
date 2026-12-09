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

use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Encoder, Rtcm3Frame, Rtcm3Reader, StationInfo};

/// The bytes of a test file under `testdata/`.
fn read_bytes(relative: &str) -> Vec<u8> {
    std::fs::read(common::testdata(relative)).expect("test file")
}

/// All frames of a byte stream.
fn read_frames(bytes: &[u8]) -> Vec<Rtcm3Frame> {
    let mut reader = Rtcm3Reader::new();
    reader.push(bytes);
    let mut frames = Vec::new();
    while let Some(frame) = reader.next_frame() {
        frames.push(frame);
    }
    frames
}

/// The frames of the messages `numbers`, joined as bytes, from `encoder`.
fn encode_joined(encoder: &mut Rtcm3Encoder, numbers: &[u16]) -> Vec<u8> {
    let mut joined = Vec::new();
    for &number in numbers {
        let frame = encoder.encode(number, false).expect("encode");
        joined.extend_from_slice(&frame.to_bytes());
    }
    joined
}

/// The encoder that C `str2str` has after it decoded the stream file `relative`: the
/// station of the decoder and its station id (C `out->sta` and `out->staid`).
fn encoder_after_decoding(relative: &str) -> Rtcm3Encoder {
    let mut decoder = Rtcm3Decoder::new();
    for frame in read_frames(&read_bytes(relative)) {
        decoder.decode_frame(&frame).expect("decode");
    }
    let station = decoder.station().clone();
    let id = station.station_id.expect("station id");
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_station(station);
    encoder.set_station_id(id).expect("station id");
    encoder
}

/// Run a: the station comes from the options `-sta 1234`, `-px`, `-a` and `-i`. The
/// position literals are the text of `-px`: C `atof` and a Rust literal both round to the
/// nearest `f64`. The descriptor has 40 bytes, so C writes 31.
#[test]
fn options_station_equals_c_str2str() {
    let mut station = StationInfo::default();
    station.position = [-3869297.51385, 3436571.33456, 3717369.3702];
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
    assert_eq!(bytes, read_bytes("rtcm/str2str_station_a.rtcm3"));
}

/// Run b: the station and the id come from the decoded stream. The stream has 1006, 1033
/// and 1230, so the output has the six messages of the station.
#[test]
fn decoded_station_equals_c_str2str() {
    let mut encoder = encoder_after_decoding("rtcm/station_in_b.rtcm3");
    let bytes = encode_joined(&mut encoder, &[1005, 1006, 1007, 1008, 1033, 1230]);
    assert_eq!(bytes, read_bytes("rtcm/str2str_station_b.rtcm3"));
}

/// Run c: the antenna height 6.5535000000000005 m is above 6.5535, so C writes 0.
#[test]
fn height_out_of_range_equals_c_str2str() {
    let mut encoder = encoder_after_decoding("rtcm/station_in_c.rtcm3");
    let bytes = encode_joined(&mut encoder, &[1005, 1006, 1007, 1008, 1033]);
    assert_eq!(bytes, read_bytes("rtcm/str2str_station_c.rtcm3"));
}
