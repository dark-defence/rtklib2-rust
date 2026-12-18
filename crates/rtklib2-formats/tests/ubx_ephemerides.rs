//! Public UBX navigation events against complete C `str2str -msg 1019` output.
//! Source, build, commands and ordered repeat census: "UBX all ephemerides" in
//! `testdata/reference/commands.txt`. C forces `-EPHALL` in `src/streamsvr.c:115`.
//! Compare every complete frame in event order, including unchanged records.

mod common;

use rtklib2_core::sat::System;
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::raw::{RawDecoder, RawEvent};
use rtklib2_formats::rtcm3::Rtcm3Encoder;
use rtklib2_formats::ubx::FrameReader;
use rtklib2_formats::ubx::decoder::UbxDecoder;

/// C command's selected message, GPS ephemeris (`src/rtcm3e.c:817`).
const GPS_EPHEMERIS: u16 = 1019;

fn encode_events(events: Vec<RawEvent>) -> Vec<u8> {
    let mut encoder = Rtcm3Encoder::new();
    let mut bytes = Vec::new();
    for event in events {
        match event {
            RawEvent::Navigation(NavEvent::Ephemeris(eph))
                if eph.satellite.system() == System::Gps =>
            {
                encoder.set_ephemeris(eph);
                bytes.extend(encoder.encode(GPS_EPHEMERIS, false).unwrap().to_bytes());
            }
            _ => {}
        }
    }
    bytes
}

#[test]
fn all_ephemerides_matches_c_1019() {
    let input = common::read_bytes("raw/ubx_20080526.ubx");
    let expected = common::read_bytes("reference/ubx_all_ephemerides_1019.rtcm3");
    // Chosen byte partitions, not protocol limits.
    for piece in [input.len(), 65536, 1] {
        let mut decoder = UbxDecoder::new();
        decoder.set_all_ephemerides(true);
        let mut events = Vec::new();
        for bytes in input.chunks(piece) {
            decoder.push_bytes(bytes, &mut events);
        }
        assert_eq!(
            encode_events(events),
            expected,
            "complete C bytes, piece {piece}"
        );
    }
    let mut reader = FrameReader::new();
    reader.push(&input);
    let mut decoder = UbxDecoder::new();
    decoder.set_all_ephemerides(true);
    let mut events = Vec::new();
    while let Some(frame) = reader.next_frame() {
        decoder.push_frame(&frame, &mut events);
    }
    assert_eq!(
        encode_events(events),
        expected,
        "complete C bytes, frame route"
    );

    // Independent stored C census; no Rust navigation state supplies expected values.
    let (frames, reader) = common::read_rtcm3_frames(&expected, 1);
    assert_eq!(expected.len(), 4824);
    assert_eq!(frames.len(), 72);
    assert_eq!(reader.stats().bad_crc, 0);
    assert_eq!(reader.stats().skipped_bytes, 0);
    assert!(frames.iter().all(|frame| frame.number() == GPS_EPHEMERIS));
    assert_eq!(
        frames
            .iter()
            .flat_map(|frame| frame.to_bytes())
            .collect::<Vec<_>>(),
        expected
    );
    let mut distinct = Vec::new();
    let order: Vec<_> = frames
        .iter()
        .map(|frame| {
            let bytes = frame.to_bytes();
            if let Some(index) = distinct.iter().position(|old| *old == bytes) {
                index + 1
            } else {
                distinct.push(bytes);
                distinct.len()
            }
        })
        .collect();
    let mut expected_order: Vec<_> = (1..=18).collect();
    for _ in 0..6 {
        expected_order.extend(10..=18);
    }
    assert_eq!(order, expected_order);
    assert_eq!(distinct.len(), 18);
    for id in 1..=18 {
        assert_eq!(
            order.iter().filter(|value| **value == id).count(),
            if id <= 9 { 1 } else { 7 }
        );
    }
}
