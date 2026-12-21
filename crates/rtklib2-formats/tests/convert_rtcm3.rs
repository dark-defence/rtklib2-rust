//! RTCM converter and raw adapter against stored C outputs. Sources and changed
//! public inputs: `commands.txt`, "Converter RTCM input, time reference and station events".

mod common;
mod convbin;

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::convert::options::InputFormat;
use rtklib2_formats::raw::{RawDecoder, RawEvent};
use rtklib2_formats::rinex::NavFileKind;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Output};

/// Reference time of the public legacy runs in `commands.txt`.
fn legacy_time() -> Time {
    Time::from_calendar(CalendarFields::from_raw([
        2009.0, 12.0, 18.0, 23.0, 7.0, 0.0,
    ]))
    .unwrap()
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
    for (case, input_case, interval) in [
        ("screened", None, Some(3.0)),
        ("empty", Some("empty"), None),
        ("late", Some("late"), None),
    ] {
        let mut options = convbin::run_options(304);
        options.rtcm_time = Some(legacy_time());
        options.interval = interval;
        let stored = convbin::stored_text(&format!("station_handover_{case}_304.obs"));
        let bytes = input_case
            .map(convbin::rtcm_station_case)
            .map(convbin::Bytes);
        let source: &dyn rtklib2_formats::convert::options::ConvertInput =
            bytes.as_ref().map_or(&input as _, |bytes| bytes as _);
        let result = convbin::written_files_of(&[source], InputFormat::Rtcm3, &options, &[], false);
        let expected = if input_case.is_some() {
            convbin::with_input_comments(&stored, &[source.name()])
        } else {
            stored
        };
        convbin::assert_same_text(case, &result.observation, &expected);
    }
}

#[test]
fn station_option_groups_equal_c() {
    let blocks = convbin::stored_text("station_handover_header_cases.txt");
    for block in blocks.split("case ").skip(1) {
        let (name, rest) = block.split_once('\n').unwrap();
        let expected = rest.strip_suffix("end\n").unwrap();
        let fixture = match name {
            "zero_position_hp" => "equipment_zero",
            "bias_only" => "bias",
            _ => "equipment",
        };
        let source = convbin::Bytes(convbin::rtcm_station_case(fixture));
        let mut options = convbin::run_options(304);
        options.rtcm_time = Some(legacy_time());
        let fields = &mut options.header;
        match name {
            "all_empty" | "station_height" | "bias_only" => {}
            "marker_name" => fields.marker_name = "CUSTOM".into(),
            "marker_number" => fields.marker_number = "NUMBER".into(),
            "marker_type" => fields.marker_type = "GEODETIC".into(),
            "observer" => fields.observer = "OBSERVER".into(),
            "observer_agency" => {
                fields.observer = "OBSERVER".into();
                fields.agency = "AGENCY".into();
            }
            "receiver_serial" => fields.receiver[0] = "SERIAL".into(),
            "receiver_all" => fields.receiver = ["SERIAL", "TYPE", "VERSION"].map(String::from),
            "antenna_serial" => fields.antenna[0] = "SERIAL".into(),
            "antenna_third" => fields.antenna = ["SERIAL", "TYPE", "7"].map(String::from),
            "antenna_repeat" => fields.antenna = ["REPLACED", "TYPE", "7"].map(String::from),
            "station_over_hp" | "zero_position_hp" => {
                fields.approx_position = Some(EcefPosition::from_raw([1.0, 2.0, 3.0]))
            }
            "option_delta" => fields.antenna_delta = [1.0, 2.0, 3.0],
            _ => panic!("unknown stored station option case"),
        }
        let result =
            convbin::written_files_of(&[&source], InputFormat::Rtcm3, &options, &[], false);
        assert_eq!(
            convbin::rtcm_station_extract(&result.observation),
            expected,
            "{name}: exact C header/event fields"
        );
    }
}

/// Rule of the comparison helper `public_rtcm_obs_file_difference`, no result of
/// RTKLIB-EX: a position that comes straight from a 1005 message is compared exactly, so
/// a change of one printed step (4 decimals) or of the field layout in any of the 3
/// values is found. Source: the stored C files `testglo_304.obs` and `testglo_211.obs`
/// (sections 20 and 30 of `commands.txt`), changed by the test.
#[test]
fn direct_station_comparison_rejects_printed_steps() {
    let mut differences = Vec::new();
    for version in [211, 304] {
        let stored = convbin::stored_text(&format!("testglo_{version}.obs"));
        assert_eq!(
            convbin::public_rtcm_obs_file_difference("testglo", &stored, &stored),
            None
        );
        let position = stored
            .lines()
            .find(|line| {
                line.get(convbin::LABEL_AT..)
                    .is_some_and(|label| label.starts_with(convbin::APPROX_POSITION_LABEL))
            })
            .unwrap();
        // Stored C files from the public 1005 input; the position has 4 decimals in 14
        // columns.
        let fields = [" -3869297.5138", "  3436571.3345", "  3717369.3757"];
        assert!(position.starts_with(&fields.concat()));
        let start = stored.find(position).unwrap();
        for (axis, steps) in [
            [" -3869297.5139", " -3869297.5137", "-03869297.5138"],
            ["  3436571.3344", "  3436571.3346", " 03436571.3345"],
            ["  3717369.3756", "  3717369.3758", " 03717369.3757"],
        ]
        .into_iter()
        .enumerate()
        {
            for (case, field) in steps.into_iter().enumerate() {
                assert_eq!(field.len(), fields[axis].len(), "fixed C field width");
                if case == 2 {
                    assert_eq!(
                        field.trim().parse::<f64>(),
                        fields[axis].trim().parse::<f64>()
                    );
                }
                let offset = start
                    + fields[..axis]
                        .iter()
                        .map(|field| field.len())
                        .sum::<usize>();
                let mut changed = stored.clone();
                changed.replace_range(offset..offset + field.len(), field);
                assert_eq!(changed.len(), stored.len(), "fixed C file length");
                differences.push((
                    version,
                    axis,
                    case,
                    convbin::public_rtcm_obs_file_difference("testglo", &changed, &stored),
                ));
            }
        }
        let body = convbin::observation_body(&stored).unwrap();
        assert!(!body.is_empty(), "C observation body present");
        let mut changed = stored.clone();
        let start = stored.len() - body.len();
        changed.replace_range(start..start + 1, "X");
        assert!(
            convbin::public_rtcm_obs_file_difference("testglo", &changed, &stored).is_some(),
            "direct case observation body stays exact"
        );
    }
    assert!(
        differences
            .iter()
            .all(|(_, _, _, difference)| difference.is_some()),
        "direct position must stay exact: {differences:?}"
    );
}

/// Rule of the comparison helpers `header_difference` and `obs_file_difference`, no
/// result of RTKLIB-EX: a triplet of zeros, which RTKLIB-EX keeps after a failed single
/// point solution, is compared exactly on every host; a change of one printed step is
/// found. Source: the stored files named in the test (public and made-up changes).
#[test]
fn retained_zero_positions_compare_exactly() {
    type Compare = fn(&str, &str) -> Option<(usize, &'static str)>;
    // RTKLIB-EX keeps this triplet after a failed single point solution; the position
    // has 4 decimals in 14 columns.
    let fields = ["        0.0000"; 3];
    let mut admitted = Vec::new();
    for reference in [
        "GMSD7_20121014_304.obs",
        "GMSD7_20121014_211.obs",
        "GMSD7_20121014_bdt_head_invprr_304.obs",
        "GMSD7_20121014_bdt_head_211.obs",
        "GMSD7_20121014_bdt_head_codes_211.obs",
        "decoder_slots/absent_code/native-header.txt",
        "ubx_20080526_tm2_304.obs",
        "ubx_20080526_tm2_211.obs",
        "ubx_20080526_tm2_ti.obs",
        "ubx_20080526_tm2_sort.obs",
    ] {
        let stored = convbin::stored_text(reference);
        let position = convbin::header_value(&stored, convbin::APPROX_POSITION_LABEL).unwrap();
        assert!(
            position.starts_with(&fields.concat()),
            "{reference}: C zeros"
        );
        let start = stored.find(position).unwrap();
        let mut count = 0;
        for compare in [
            convbin::header_difference as Compare,
            convbin::obs_file_difference,
        ] {
            assert_eq!(
                compare(&stored, &stored),
                None,
                "{reference}: equal control"
            );
            for (axis, original) in fields.iter().enumerate() {
                for field in ["       -0.0001", "        0.0001", "       00.0000"] {
                    assert_eq!(field.len(), original.len(), "fixed C field width");
                    let mut changed = stored.clone();
                    let offset = start + axis * original.len();
                    changed.replace_range(offset..offset + original.len(), field);
                    assert_eq!(changed.len(), stored.len(), "fixed C file length");
                    count += usize::from(compare(&changed, &stored).is_none());
                }
            }
        }
        admitted.push((reference, count));
    }
    assert!(
        admitted.iter().all(|(_, count)| *count == 0),
        "retained zero fields must stay exact: {admitted:?}"
    );
}

/// Rule of the comparison helper `public_rtcm_obs_file_difference`, no result of
/// RTKLIB-EX: a position that comes from a single point solution may differ by one
/// printed step (4 decimals) off the host of the stored output or in a debug build
/// (the math library differs in the last bits), and exactly on that host in a release
/// build. Made-up changes of one stored file of the public input.
#[test]
fn public_rtcm_spp_comparison_keeps_bound() {
    // One printed unit of the position field (4 decimals).
    const PRINT_STEP: f64 = 0.0001;
    let fixture = "GMSD7_20121014_bdt";
    let stored = convbin::stored_text(&format!("{fixture}_304.obs"));
    let position = convbin::header_value(&stored, convbin::APPROX_POSITION_LABEL).unwrap();
    let start = stored.find(position).unwrap();
    let zero_field = "        0.0000";
    // Made-up single-zero references keep the other computed C coordinates.
    for zero_axis in [None, Some(0), Some(1), Some(2)] {
        let mut reference = stored.clone();
        if let Some(axis) = zero_axis {
            let offset = start + axis * zero_field.len();
            reference.replace_range(offset..offset + zero_field.len(), zero_field);
        }
        let position = convbin::header_value(&reference, convbin::APPROX_POSITION_LABEL).unwrap();
        let changed_axis = usize::from(zero_axis == Some(0));
        let first = position.split_whitespace().nth(changed_axis).unwrap();
        let value = first.parse::<f64>().unwrap() + PRINT_STEP;
        let changed_position = position.replacen(first, &format!("{value:.4}"), 1);
        assert_eq!(changed_position.len(), position.len(), "fixed C columns");
        let changed = reference.replacen(position, &changed_position, 1);
        assert_eq!(changed.len(), reference.len(), "fixed C file length");
        assert_eq!(
            convbin::public_rtcm_obs_file_difference(fixture, &reference, &reference),
            None
        );
        let difference = convbin::public_rtcm_obs_file_difference(fixture, &changed, &reference);
        assert_eq!(
            difference.is_some(),
            convbin::EXACT,
            "{zero_axis:?}: SPP bound"
        );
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
            Time::from_calendar(CalendarFields::from_raw(common::GMSD7_START_TIME)).unwrap(),
        ),
        (
            "GMSD7_20121014",
            211,
            Time::from_calendar(CalendarFields::from_raw(common::GMSD7_START_TIME)).unwrap(),
        ),
        (
            "GMSD7_20121014_bdt",
            304,
            Time::from_calendar(CalendarFields::from_raw(common::GMSD7_START_TIME)).unwrap(),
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
            convbin::public_rtcm_obs_file_difference(name, &result.observation, &stored),
            None,
            "{name} {version}"
        );
        let inventory = convbin::rtcm_reference_entry(&format!("{name}_{version}.obs"));
        assert_eq!(inventory["present"], "1", "C retains observation output");
        if inventory["records"] != "0" {
            assert_eq!(
                result.counts.observation,
                inventory["records"].parse::<usize>().unwrap(),
                "C epoch inventory"
            );
        }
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
            let inventory = convbin::rtcm_reference_entry(&format!("{name}_{version}.{extension}"));
            assert_eq!(
                result.counts.navigation[index],
                inventory["records"].parse::<usize>().unwrap(),
                "C navigation inventory"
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
            vec![(13, 0), (14, 0), (15, 0), (17, 0), (18, 0), (24, 0)],
        ),
    ] {
        let relative = format!("rtcm/{name}.rtcm3");
        let input = convbin::FileInput {
            name: format!("testdata/{relative}"),
            path: common::testdata(&relative),
        };
        let mut options = convbin::run_options(304);
        options.rtcm_time = Some(if name.starts_with("GMSD") {
            Time::from_calendar(CalendarFields::from_raw(common::GMSD7_START_TIME)).unwrap()
        } else {
            legacy_time()
        });
        options.glonass_channels = slots;
        let result = convbin::written_files_of(&[&input], InputFormat::Rtcm3, &options, &[], false);
        let stored = convbin::stored_text(&format!("{name}_304.obs"));
        convbin::assert_same_text(name, &result.observation, &stored);
    }
}

/// Known difference KD-C1 of `rtklib2_formats::convert::write`: with channel 0 given for
/// the GLONASS slots 1 to 9, RTKLIB-EX rewrites a shorter header at close and leaves 81
/// stale bytes (a second `END OF HEADER` line) before the observations
/// (`testglo_header_shrink_raw_304.obs`); the library writes one clean header and equals
/// the control run `testglo_header_shrink_control_304.obs`. The test also checks that the
/// two C bodies differ only by that span. Source: the files named, section "Converter
/// RTCM input, time reference and station events" of `commands.txt`.
#[test]
fn header_rewrite_difference_is_bounded() {
    let input = convbin::FileInput {
        name: "testdata/rtcm/testglo_head_no1020.rtcm3".into(),
        path: common::testdata("rtcm/testglo_head_no1020.rtcm3"),
    };
    let mut options = convbin::run_options(304);
    options.rtcm_time = Some(legacy_time());
    options.glonass_channels = (1..=9).map(|slot| (slot, 0)).collect();
    let result = convbin::written_files_of(&[&input], InputFormat::Rtcm3, &options, &[], false);
    let clean = convbin::stored_text("testglo_header_shrink_control_304.obs");
    let raw = convbin::stored_text("testglo_header_shrink_raw_304.obs");
    convbin::assert_same_text("clean final header", &result.observation, &clean);
    let body = convbin::observation_body(&clean).unwrap();
    let broken = convbin::observation_body(&raw).unwrap();
    assert_eq!(clean.len() - body.len(), 2025, "measured C header end");
    assert_eq!(&broken[..81], format!("{:60}END OF HEADER{:7}\n", "", ""));
    assert_eq!(
        &broken[81..],
        body,
        "full C bodies equal after precise stale span"
    );
}

#[test]
fn slot_provenance_reaches_rinex_and_slips() {
    let input = convbin::FileInput {
        name: "testdata/rtcm/GMSD7_20121014_bdt.rtcm3".into(),
        path: common::testdata("rtcm/GMSD7_20121014_bdt.rtcm3"),
    };
    for (version, receiver, stored) in [
        (211, "", "GMSD7_20121014_bdt_head_211.obs"),
        (211, "-GL2X -RL1P", "GMSD7_20121014_bdt_head_codes_211.obs"),
        (304, "-INVPRR", "GMSD7_20121014_bdt_head_invprr_304.obs"),
    ] {
        let mut options = convbin::run_options(version);
        options.rtcm_time =
            Some(Time::from_calendar(CalendarFields::from_raw(common::GMSD7_START_TIME)).unwrap());
        options.end = Some(options.rtcm_time.unwrap() + 9.0);
        options.receiver_options = receiver.into();
        let result = convbin::written_files_of(&[&input], InputFormat::Rtcm3, &options, &[], false);
        assert_eq!(
            convbin::obs_file_difference(&result.observation, &convbin::stored_text(stored)),
            None,
            "{receiver}"
        );
    }
    for (case, receiver) in [
        ("default", ""),
        ("code_options", "-GL2X -RL1P"),
        ("absent_code", "-GL1W"),
    ] {
        let input = convbin::FileInput {
            name: "input.rtcm3".into(),
            path: input.path.clone(),
        };
        let mut options = convbin::run_options(304);
        options.rtcm_time =
            Some(Time::from_calendar(CalendarFields::from_raw(common::GMSD7_START_TIME)).unwrap());
        options.receiver_options = receiver.into();
        let scan =
            rtklib2_formats::convert::scan::scan(&[&input], InputFormat::Rtcm3, &options).unwrap();
        let mut written = String::new();
        rtklib2_formats::rinex::write_obs_header(&mut written, &scan.obs_header).unwrap();
        convbin::assert_c_header(
            case,
            &written,
            &convbin::stored_text(&format!("decoder_slots/{case}/native-header.txt")),
        );
    }
}

/// Check against RTKLIB-EX of each row of kind `rule` of `rtcm3_input_call_cases.tsv`
/// (section 30 of `commands.txt`). A row gives the first stream time, the observation body
/// and the inputs opened in pass 2. The row `cross_file_bad_crc` (kind `information`) is
/// skipped: its CRC
/// recovery spans two files, where known difference KD-RC1 of
/// `rtklib2_formats::rtcm3::Rtcm3Reader` makes no claim to equal RTKLIB-EX.
#[test]
fn input_call_boundaries_equal_c() {
    for row in convbin::rtcm_case_rows("rtcm3_input_call_cases.tsv") {
        if row["kind"] != "rule" {
            continue;
        }
        struct Input(String, Vec<u8>);
        impl rtklib2_formats::convert::options::ConvertInput for Input {
            fn name(&self) -> &str {
                &self.0
            }
            fn open(&self) -> std::io::Result<Box<dyn std::io::Read + '_>> {
                Ok(Box::new(self.1.as_slice()))
            }
        }
        let values: Vec<_> = convbin::rtcm_input_call_inputs(&row["case"])
            .into_iter()
            .map(|(name, bytes)| Input(name, bytes))
            .collect();
        let inputs: Vec<&dyn rtklib2_formats::convert::options::ConvertInput> =
            values.iter().map(|value| value as _).collect();
        let mut options = convbin::run_options(304);
        options.rtcm_time = Some(convbin::rtcm_case_time("2009/12/18 23:06:30"));
        let scan =
            rtklib2_formats::convert::scan::scan(&inputs, InputFormat::Rtcm3, &options).unwrap();
        assert_eq!(
            scan.first_time(),
            Some(convbin::rtcm_case_time(&row["first_stream_gpst"])),
            "{}: C first call",
            row["case"]
        );
        let result = convbin::written_files_of(&inputs, InputFormat::Rtcm3, &options, &[], false);
        if row["present"] == "0" {
            assert_eq!(result.counts.observation, 0);
            continue;
        }
        assert_eq!(
            convbin::observation_body(&result.observation).unwrap(),
            convbin::rtcm_case_body(&row["body_sha256"]),
            "{}: exact C body",
            row["case"]
        );
        let comments: Vec<_> = scan
            .obs_header
            .comments
            .iter()
            .filter_map(|line| line.strip_prefix("log: "))
            .collect();
        assert_eq!(
            comments.join(","),
            row["replay_open"],
            "{}: C mask",
            row["case"]
        );
    }
}

/// Known difference KD-CS1 of `rtklib2_formats::convert::scan`: RTKLIB-EX skips an input
/// that it cannot open; the library gives `Error::Io`. Known difference KD-RC5 of
/// `rtklib2_formats::rtcm3::Rtcm3Decoder`: with no reference, start or end time,
/// RTKLIB-EX takes the clock of the computer for a message that needs the time. The
/// library follows the documented rule of `ConvertOptions::rtcm_time`: it reads no file
/// time or clock, so the scan stops before it opens an input. Expected values follow the
/// rule of rtklib2; they have no result of RTKLIB-EX.
#[test]
fn missing_reference_is_rejected_before_input_open() {
    use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions};
    struct Closed(std::cell::Cell<usize>);
    impl ConvertInput for Closed {
        fn name(&self) -> &str {
            "closed.rtcm3"
        }
        fn open(&self) -> std::io::Result<Box<dyn std::io::Read + '_>> {
            self.0.set(self.0.get() + 1);
            Err(std::io::Error::other("test open error"))
        }
    }
    let input = Closed(std::cell::Cell::new(0));
    let mut options = ConvertOptions::default();
    let error =
        rtklib2_formats::convert::scan::scan(&[&input], InputFormat::Rtcm3, &options).unwrap_err();
    assert!(matches!(
        error,
        rtklib2_formats::Error::Rtcm3 {
            number: 0,
            reason: "no time for RTCM 3 data: give -tr"
        }
    ));
    assert_eq!(input.0.get(), 0);
    options.rtcm_time = Some(legacy_time());
    assert!(matches!(
        rtklib2_formats::convert::scan::scan(&[&input], InputFormat::Rtcm3, &options),
        Err(rtklib2_formats::Error::Io(_))
    ));
    assert_eq!(input.0.get(), 1);
}

/// Rule of the test helper `parse_rtcm_case_bodies`, no result of RTKLIB-EX: the stored
/// pack of case bodies is read only when its sizes and keys are exact. Made-up packs.
#[test]
fn stored_body_pack_has_checked_bounds_and_unique_keys() {
    let key = "a".repeat(64);
    let valid = format!("body_sha256\tbytes\n{key}\t7\nsample\n");
    assert_eq!(
        convbin::parse_rtcm_case_bodies(&valid).unwrap()[key.as_str()],
        "sample\n"
    );
    for broken in [
        valid[..valid.len() - 1].to_owned(),
        format!("{valid}{key}\t7\nsample\n"),
        format!("{valid}tail"),
        format!("body_sha256\tbytes\n{key}\t999999999999999999999999999\n"),
    ] {
        assert!(convbin::parse_rtcm_case_bodies(&broken).is_none());
    }
}

/// Rule of the stored inventory, no result of RTKLIB-EX: every artifact of the table of
/// the converter RTCM cases (46 rows) is present with its size or absent with zero
/// values. Source: the table `convert_rtcm3_manifest.tsv` under `testdata/reference`
/// and "Converter RTCM input, time reference and station events" in `commands.txt`.
#[test]
fn canonical_rtcm_inventory_keeps_present_and_absent_artifacts() {
    let rows = convbin::rtcm_case_rows("convert_rtcm3_manifest.tsv");
    assert_eq!(rows.len(), 46, "canonical C inventory");
    let root = common::testdata("").parent().unwrap().to_path_buf();
    let mut keys = std::collections::BTreeSet::new();
    let mut absent = 0;
    for row in rows {
        assert!(keys.insert((
            row["case"].clone(),
            row["kind"].clone(),
            row["path"].clone()
        )));
        let file = root.join(&row["path"]);
        if row["present"] == "0" {
            absent += 1;
            assert!(!file.exists());
            assert_eq!(
                (&row["bytes"], &row["sha256"], &row["records"]),
                (&"0".into(), &"-".into(), &"0".into())
            );
        } else {
            assert_eq!(row["present"], "1");
            assert_eq!(
                std::fs::metadata(file).unwrap().len(),
                row["bytes"].parse::<u64>().unwrap(),
                "C artifact byte size"
            );
            assert_eq!(row["sha256"].len(), 64);
        }
    }
    assert_eq!(absent, 1, "unreached C station fallback stays absent");
}
