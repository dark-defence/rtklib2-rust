//! Tests of the harness functions on stored public files.
//!
//! Expected values come from outside the harness: the stored files and their
//! records in `testdata/reference/commands.txt` (C programs read or wrote them),
//! the C rules that a test cites, and the list of UBX types of
//! `rtklib2_formats::ubx::message_name`. A count above 0 shows that a target
//! reaches its decoder. Frame and epoch counts come from the file records; the
//! count 1 of `ntrip` and of the RINEX targets comes from the cited C rules. The
//! input of `timetag` is made by the library encoder; its count 3 comes from the
//! docs of the time-tag decoders.

use std::fs;
use std::path::Path;

use rtklib2_formats::timetag::TagHeader;
use rtklib2_formats::ubx::message_name;

use super::*;

/// Station id of `testdata/rtcm/str2str_station_a.rtcm3` (`-sta 1234` of its
/// command in `testdata/reference/commands.txt`).
const STATION_A_ID: u16 = 1234;

/// Number of frames of `testdata/rtcm/str2str_station_a.rtcm3`: 1005, 1006,
/// 1007, 1008 and 1033 (`testdata/reference/commands.txt`).
const STATION_A_FRAMES: usize = 5;

/// Mountpoint of the request of `testdata/reference/str2str_ntrip_request_a.txt`.
const MOUNTPOINT_A: &[u8] = b"MOUNT";

/// Epochs that C `convbin` writes from `testdata/raw/ubx_20080526.ubx`: the
/// epoch lines of `testdata/reference/ubx_20080526_304.obs` (run u1 of
/// `testdata/reference/commands.txt`).
const U1_EPOCHS: usize = 242;

/// Count of the UBX targets for one RXM-RAW frame with an epoch: its own type
/// decodes it, and each of the two decoders gives one epoch event.
const COUNT_PER_EPOCH: usize = 3;

/// Solution lines of `testdata/reference/pos_form_xyz.pos`, written by C
/// `rnx2rtkp` (`testdata/reference/commands.txt`).
const XYZ_SOLUTIONS: usize = 10;

/// Antennas of `testdata/antenna/igs14_cut.atx`: 6 receiver antennas and one
/// satellite entry (`testdata/reference/commands.txt`).
const ANTEX_ENTRIES: usize = 7;

/// Antennas of `testdata/antenna/ngs_abs_cut.pcv`: the entries of two antenna
/// types with four radomes each (`testdata/reference/commands.txt`).
const NGS_ANTENNAS: usize = 8;

/// A file of `testdata` of the repository.
fn testdata(path: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(path);
    fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

/// The payloads of the RTCM 3 frames of `bytes`, packed for `rtcm3_messages`.
fn packed_rtcm(bytes: &[u8]) -> Vec<u8> {
    let mut reader = Rtcm3Reader::new();
    reader.push(bytes);
    let mut packed = Vec::new();
    while let Some(frame) = reader.next_frame() {
        let length = u16::try_from(frame.payload().len()).unwrap_or(u16::MAX);
        packed.extend(length.to_le_bytes());
        packed.extend(frame.payload());
    }
    packed
}

/// The RXM-RAW frames of `bytes`, as one byte stream.
fn rxm_raw_stream(bytes: &[u8]) -> Vec<u8> {
    let mut reader = FrameReader::new();
    reader.push(bytes);
    let mut stream = Vec::new();
    while let Some(frame) = reader.next_frame() {
        if (frame.class(), frame.id()) == (RxmRaw::CLASS, RxmRaw::ID) {
            stream.extend(frame.to_bytes());
        }
    }
    stream
}

/// The UBX frames of `bytes`, packed for `ubx_messages` with the selector that
/// takes class and id from the next two bytes.
fn packed_ubx(bytes: &[u8]) -> Vec<u8> {
    let mut reader = FrameReader::new();
    reader.push(bytes);
    let mut packed = Vec::new();
    while let Some(frame) = reader.next_frame() {
        let length = u16::try_from(frame.payload().len()).unwrap_or(u16::MAX);
        packed.extend([UBX_TYPES as u8, frame.class(), frame.id()]);
        packed.extend(length.to_le_bytes());
        packed.extend(frame.payload());
    }
    packed
}

#[test]
fn ubx_rows_are_the_types_of_the_library() {
    for class in 0..=u8::MAX {
        for id in 0..=u8::MAX {
            assert_eq!(
                UBX_ROWS.contains(&(class, id)),
                message_name(class, id).is_some(),
                "class {class:#04x}, id {id:#04x}"
            );
        }
    }
}

#[test]
fn each_target_reaches_its_decoder() {
    let station = testdata("rtcm/str2str_station_a.rtcm3");
    let ubx = testdata("raw/ubx_20080526.ubx");
    // A caster with no password accepts a request for its mountpoint. The
    // request is the one of the `str2str` program of RTKLIB-EX.
    let mut request = testdata("reference/str2str_ntrip_request_a.txt");
    request.push(0);
    request.extend(MOUNTPOINT_A);
    let week = Time::from_gps_week(RTCM_START_WEEK, 0.0);
    let start = week.unwrap_or_else(|e| panic!("time: {e}"));
    let header = timetag::encode_header(&TagHeader::new(String::new(), 0, start));
    for (name, run) in TARGETS {
        let (input, expected) = match name {
            "antex" => (testdata("antenna/igs14_cut.atx"), Some(ANTEX_ENTRIES)),
            // Run u1 of commands.txt: C convbin writes RINEX from this log.
            "convbin" => (ubx.clone(), None),
            "ntrip" => (request.clone(), Some(1)),
            // An option file of a program of RTKLIB-EX.
            "options" => (testdata("options/rtknavi_example.conf"), None),
            "pos" => (testdata("reference/pos_form_xyz.pos"), Some(XYZ_SOLUTIONS)),
            // C rnx2rtkp reads these files (commands.txt).
            "rinex_nav" => (testdata("rinex/07590920.05n"), Some(1)),
            "rinex_obs" => (testdata("rinex/30400920_60s.05o"), Some(1)),
            "rtcm3_messages" => (packed_rtcm(&station), Some(STATION_A_FRAMES)),
            "rtcm3_stream" => (station.clone(), Some(STATION_A_FRAMES)),
            // A header and two records, read from the same 76 bytes.
            "timetag" => (header.to_vec(), Some(3)),
            "ubx_messages" => (packed_ubx(&ubx), None),
            "ubx_stream" => (ubx.clone(), None),
            _ => panic!("no input for target {name}"),
        };
        let results = run(&input);
        match expected {
            Some(count) => assert_eq!(results, count, "target {name}"),
            None => assert!(results > 0, "target {name} reached no decoder"),
        }
    }
}

// Each frame of the file of state space messages is one that the decoder takes: 84
// messages (`testdata/reference/commands.txt`, section 74).
#[test]
fn rtcm3_targets_take_state_space_messages() {
    let messages = testdata("rtcm/ssr_kinds.rtcm3");
    assert_eq!(rtcm3_stream(&messages), 84);
    assert_eq!(rtcm3_messages(&packed_rtcm(&messages)), 84);
}

// The target `rinex_nav` reads with the SP3 reader and the clock reader too: the two
// stored files have 8 orbit records and more than 100 clock records.
#[test]
fn rinex_nav_target_reaches_the_precise_readers() {
    assert!(precise_files(&testdata("precise/gps.sp3")) >= 8);
    assert!(precise_files(&testdata("precise/esa15253.clk")) > 100);
    assert_eq!(rinex_nav(&testdata("precise/gps.sp3")), 0);
}

// The target reads with both antenna readers; an NGS file has no ANTEX label.
#[test]
fn antex_target_reads_an_ngs_file() {
    assert_eq!(antex(&testdata("antenna/ngs_abs_cut.pcv")), NGS_ANTENNAS);
}

// The defaults of RTKLIB-EX are a mask of 15 degrees and broadcast ephemerides,
// and no run of this library takes precise ephemerides: two values differ from
// the defaults and one of them is in the list of the values that cannot be done.
#[test]
fn options_target_reaches_the_list_of_unsupported_values() {
    assert_eq!(options(b"pos1-elmask =10\npos1-sateph =precise\n"), 2 + 1);
}

// RTKLIB-EX drops the messages of a station other than the one of `-STA=`.
#[test]
fn control_bytes_set_the_station_option() {
    let station = testdata("rtcm/str2str_station_a.rtcm3");
    for (id, expected) in [(STATION_A_ID, STATION_A_FRAMES), (STATION_A_ID + 1, 0)] {
        let mut control = [0; CONTROL_LEN];
        control[FLAG_BYTE] = RTCM_STATION;
        control[STATION_BYTE..STATION_BYTE + 2].copy_from_slice(&id.to_le_bytes());
        let input = [&CONTROL_MARK[..], &control, &station].concat();
        assert_eq!(rtcm3_stream(&input), expected, "-STA={id}");
    }
}

// Each RXM-RAW frame with an epoch gives one epoch event in a UBX decoder (doc
// of `rtklib2_formats::ubx::decoder`), and C convbin writes one epoch for each
// such frame. A harness with one decoder, or with no push of the frames, gives
// at most 2 counts for each frame.
#[test]
fn both_ubx_decoders_take_each_frame() {
    let stream = rxm_raw_stream(&testdata("raw/ubx_20080526.ubx"));
    let least = COUNT_PER_EPOCH * U1_EPOCHS;
    for (name, count) in [
        ("ubx_stream", ubx_stream(&stream)),
        ("ubx_messages", ubx_messages(&packed_ubx(&stream))),
    ] {
        println!("target {name}: count {count}, least {least}");
        assert!(
            count >= least,
            "target {name}: count {count}, less than {least}"
        );
    }
}
