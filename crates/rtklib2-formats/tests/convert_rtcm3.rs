//! RTCM converter and raw adapter against stored C outputs. Sources and changed
//! public inputs: `commands.txt`, "Converter RTCM input, time reference and station events".

mod common;
mod convbin;

use rtklib2_core::time::Time;
use rtklib2_formats::raw::{RawDecoder, RawEvent};
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Output};

/// Reference time of the public legacy runs in `commands.txt`.
fn legacy_time() -> Time {
    Time::from_calendar([2009.0, 12.0, 18.0, 23.0, 7.0, 0.0]).unwrap()
}

#[test]
fn decoder_routes_in_input_order() {
    let bytes = common::read_bytes("rtcm/testglo.rtcm3");
    let (frames, _) = common::read_rtcm3_frames(&bytes, 4096);
    let trace = convbin::stored_text("testglo_rtcm3_frames.txt");
    assert_eq!(frames.len(), trace.lines().count(), "stored C frame list");
    let stored = convbin::stored_text("testglo_304.obs");
    let expected_epochs = convbin::parse_obs_304(&stored).unwrap();
    let mut direct = Rtcm3Decoder::new();
    direct.set_time(legacy_time());
    let expected: Vec<_> = frames
        .iter()
        .filter_map(|frame| match direct.decode_frame(frame).unwrap() {
            Rtcm3Output::Epoch(epoch) => Some(RawEvent::Epoch(epoch)),
            Rtcm3Output::Navigation(event) => Some(RawEvent::Navigation(event)),
            Rtcm3Output::Station(station) => Some(RawEvent::Station(station)),
            Rtcm3Output::NoData => None,
            _ => panic!("unexpected output"),
        })
        .collect();
    for piece in [1, 23, bytes.len()] {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(legacy_time());
        let sentinel = RawEvent::TimeMark(rtklib2_formats::raw::TimeMark::new(None, false));
        let mut events = vec![sentinel.clone()];
        for chunk in bytes.chunks(piece) {
            decoder.push_bytes(chunk, &mut events);
        }
        assert_eq!(events[0], sentinel, "append contract");
        assert_eq!(&events[1..], expected, "split/direct route property");
        let epochs: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                RawEvent::Epoch(epoch) => Some(epoch),
                _ => None,
            })
            .collect();
        assert_eq!(
            epochs.len(),
            expected_epochs.epochs.len(),
            "stored C epochs"
        );
        assert_eq!(epochs[0].satellites.len(), 17, "first C epoch count");
        assert_eq!(epochs[0].time, legacy_time(), "first C epoch time");
        let RawEvent::Station(station) = &events[1] else {
            panic!("C first frame is station 1005");
        };
        assert_eq!(
            format!("{:04}", station.station_id.unwrap()),
            convbin::header_value(&stored, "MARKER NAME")
                .unwrap()
                .trim(),
            "stored C station name"
        );
        assert!(matches!(events[2], RawEvent::Navigation(_)));
        assert!(matches!(events[3], RawEvent::Navigation(_)));
        assert!(matches!(events[4], RawEvent::Epoch(_)));
        assert_eq!(decoder.stats().reader.frames as usize, frames.len());
        assert_eq!(decoder.stats().bad_messages, 0);
    }
}
