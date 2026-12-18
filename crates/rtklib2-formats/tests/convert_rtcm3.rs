//! RTCM converter and raw adapter against stored C outputs. Sources and changed
//! public inputs: `commands.txt`, "Converter RTCM input, time reference and station events".

mod common;
mod convbin;

use rtklib2_core::time::Time;
use rtklib2_formats::convert::options::InputFormat;
use rtklib2_formats::raw::{RawDecoder, RawEvent};
use rtklib2_formats::rinex::NavFileKind;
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

#[test]
fn station_segments_equal_c() {
    let input = convbin::FileInput {
        name: "testdata/rtcm/station_handover.rtcm3".to_owned(),
        path: common::testdata("rtcm/station_handover.rtcm3"),
    };
    for version in [211, 304] {
        let mut options = convbin::run_options(version);
        options.rtcm_time = Some(legacy_time());
        let result = convbin::written_files_of(&[&input], InputFormat::Rtcm3, &options, &[], false);
        let stored = convbin::stored_text(&format!("station_handover_{version}.obs"));
        convbin::assert_same_text("station segments", &result.observation, &stored);
        assert_eq!(result.counts.observation, 6, "C complete epochs");
    }
}

#[test]
fn public_rtcm_files_equal_c() {
    for (name, version, reference) in [
        ("testglo", 304, legacy_time()),
        ("testglo", 211, legacy_time()),
        (
            "GMSD7_20121014",
            304,
            Time::from_calendar(common::GMSD7_START_TIME).unwrap(),
        ),
        (
            "GMSD7_20121014",
            211,
            Time::from_calendar(common::GMSD7_START_TIME).unwrap(),
        ),
        (
            "GMSD7_20121014_bdt",
            304,
            Time::from_calendar(common::GMSD7_START_TIME).unwrap(),
        ),
    ] {
        let relative = format!("rtcm/{name}.rtcm3");
        let input = convbin::FileInput {
            name: format!("testdata/{relative}"),
            path: common::testdata(&relative),
        };
        let mut options = convbin::run_options(version);
        options.rtcm_time = Some(reference);
        let kinds = if version == 211 {
            vec![NavFileKind::Mixed, NavFileKind::Glonass]
        } else {
            vec![NavFileKind::Mixed]
        };
        let result =
            convbin::written_files_of(&[&input], InputFormat::Rtcm3, &options, &kinds, false);
        let stored = convbin::stored_text(&format!("{name}_{version}.obs"));
        assert_eq!(
            convbin::obs_file_difference(&result.observation, &stored),
            None,
            "{name} {version}"
        );
        for (index, extension) in if version == 211 {
            vec!["nav", "gnav"]
        } else {
            vec!["nav"]
        }
        .into_iter()
        .enumerate()
        {
            let stored = convbin::stored_text(&format!("{name}_{version}.{extension}"));
            assert_eq!(
                convbin::nav_file_difference(&result.navigation[index], &stored),
                None,
                "{name} {version} {extension}"
            );
        }
        if name == "GMSD7_20121014" && version == 211 {
            assert!(
                stored
                    .lines()
                    .last()
                    .unwrap()
                    .ends_with("END OF HEADER       "),
                "C header-only output ends at header"
            );
            assert_eq!(
                convbin::header_value(&result.observation, "# / TYPES OF OBSERV")
                    .unwrap()
                    .trim(),
                "0",
                "C zero observation types"
            );
            assert_eq!(
                result.counts.observation, 257,
                "C reported O count differs from serialized records"
            );
        }
    }
}

#[test]
fn channel_sources_equal_c() {
    for (name, slots) in [
        ("testglo_head_no1020", vec![]),
        ("testglo_head_with1020", vec![(8, 0)]),
        (
            "GMSD7_bdt_head_no_fcn",
            vec![(13, 0), (14, 0), (15, 0), (17, 0), (18, 0), (23, 0)],
        ),
    ] {
        let relative = format!("rtcm/{name}.rtcm3");
        let input = convbin::FileInput {
            name: format!("testdata/{relative}"),
            path: common::testdata(&relative),
        };
        let mut options = convbin::run_options(304);
        options.rtcm_time = Some(if name.starts_with("GMSD") {
            Time::from_calendar(common::GMSD7_START_TIME).unwrap()
        } else {
            legacy_time()
        });
        options.glonass_channels = slots;
        let result = convbin::written_files_of(&[&input], InputFormat::Rtcm3, &options, &[], false);
        let stored = convbin::stored_text(&format!("{name}_304.obs"));
        convbin::assert_same_text(name, &result.observation, &stored);
    }
}
