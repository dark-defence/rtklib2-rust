//! The RTCM 3 frame reader and the station messages against the C program
//! `convbin` at the reference commit, on the two public files of `testdata/rtcm/`.
//!
//! Checks: `frames_equal_c_trace` (the frames equal the frame list of the C trace);
//! `station_equals_c_header` (the station of the decoder equals the station lines of the
//! 3.04 observation header of `convbin`); `types_build_outside_the_crate` (the public
//! types build outside the crate). The runs, the files and the line formats are in
//! section 20 of `testdata/reference/commands.txt`.

mod common;
mod convbin;

use convbin::{header_value, print_bound};
use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Frame, Rtcm3Output, Rtcm3Reader, StationInfo};
use std::collections::BTreeMap;

/// Bytes that the C frame length `rtcm->len` has on top of the payload: the 3 header
/// bytes (`src/rtcm.c:291`; the trace prints `len` at `src/rtcm3.c:2731`).
const C_LEN_EXTRA: usize = 3;

/// Width of the numbers of the header lines `APPROX POSITION XYZ` and
/// `ANTENNA: DELTA H/E/N`: `%14.4f` (`src/rinex.c:2324-2327`).
const HEADER_NUMBER_WIDTH: usize = 14;

/// Decimals of those numbers.
const HEADER_DECIMALS: usize = 4;

/// Width of a field of the header line `REC # / TYPE / VERS` (`%-20.20s`,
/// `src/rinex.c:2316-2317`).
const HEADER_TEXT_WIDTH: usize = 20;

/// One public file with its C output.
struct Case {
    /// File under `testdata/rtcm/`.
    file: &'static str,
    /// Stored frame list of the C trace (run f1 or f2).
    frames: &'static str,
    /// Stored 3.04 observation file of the C run (t1 or g1).
    header: &'static str,
    /// The time of the option `-tr` of the run: year, month, day, hour, minute, second.
    time: [f64; 6],
}

const CASES: [Case; 2] = [
    Case {
        file: "rtcm/testglo.rtcm3",
        frames: "reference/testglo_rtcm3_frames.txt",
        header: "reference/testglo_304.obs",
        time: [2009.0, 12.0, 18.0, 23.0, 7.0, 0.0],
    },
    Case {
        file: "rtcm/GMSD7_20121014.rtcm3",
        frames: "reference/GMSD7_20121014_rtcm3_frames.txt",
        header: "reference/GMSD7_20121014_304.obs",
        time: [2012.0, 10.0, 13.0, 23.0, 59.0, 44.0],
    },
];

/// The bytes of a test file.
fn read_bytes(relative: &str) -> Vec<u8> {
    std::fs::read(common::testdata(relative)).expect("test file")
}

/// The text of a test file.
fn read_text(relative: &str) -> String {
    std::fs::read_to_string(common::testdata(relative)).expect("test file")
}

/// All frames of a byte stream, pushed in pieces of `piece` bytes, and the reader.
fn read_frames(bytes: &[u8], piece: usize) -> (Vec<Rtcm3Frame>, Rtcm3Reader) {
    let mut reader = Rtcm3Reader::new();
    let mut frames = Vec::new();
    for chunk in bytes.chunks(piece) {
        reader.push(chunk);
        while let Some(frame) = reader.next_frame() {
            frames.push(frame);
        }
    }
    (frames, reader)
}

/// The list `(number, payload length + 3)` equals the list of the C trace, for pushes of 1
/// byte and of 4096 bytes, and the CRC never fails (C trace: 0 `parity error`).
#[test]
fn frames_equal_c_trace() {
    for case in &CASES {
        let bytes = read_bytes(case.file);
        let expected: Vec<(u16, usize)> = read_text(case.frames)
            .lines()
            .map(|line| {
                let (number, len) = line.split_once(' ').expect("number and length");
                (
                    number.parse().expect("number"),
                    len.parse().expect("length"),
                )
            })
            .collect();
        for piece in [1, 4096] {
            let (frames, reader) = read_frames(&bytes, piece);
            let list: Vec<(u16, usize)> = frames
                .iter()
                .map(|f| (f.number(), f.payload().len() + C_LEN_EXTRA))
                .collect();
            assert_eq!(list, expected, "{} piece {piece}", case.file);
            let stats = reader.stats();
            assert_eq!(stats.bad_crc, 0, "{}", case.file);
            if piece == 4096 {
                let mut counts = BTreeMap::new();
                for frame in &frames {
                    *counts.entry(frame.number()).or_insert(0_usize) += 1;
                }
                println!("{}: frames per number {counts:?}", case.file);
                println!(
                    "{}: skipped_bytes {} short_frames {}",
                    case.file, stats.skipped_bytes, stats.short_frames
                );
            }
        }
    }
}

/// The numbers of the three decimal fields of a header line value, as the `%14.4f` fields.
fn header_numbers(value: &str) -> [f64; 3] {
    let mut numbers = [0.0; 3];
    for (k, number) in numbers.iter_mut().enumerate() {
        let field = &value[k * HEADER_NUMBER_WIDTH..(k + 1) * HEADER_NUMBER_WIDTH];
        *number = field.trim().parse().expect("header number");
    }
    numbers
}

/// The fields that C writes for message `number` (`src/rtcm3.c:487-494` for 1005,
/// `526-533` for 1006, `563-566` for 1007, `600-603` for 1008, `1110-1116` for 1033), as a
/// comparable value: the station id first, then the fields of the message.
fn written_fields(number: u16, s: &StationInfo) -> String {
    let reference_point = format!(
        "{:?} {:?} {:?} {:?} {:?} {:?}",
        s.station_id, s.delta_type, s.position, s.delta, s.antenna_height, s.itrf
    );
    let antenna = format!(
        "{:?} {:?} {:?} {:?}",
        s.station_id, s.antenna_descriptor, s.antenna_setup, s.antenna_serial
    );
    match number {
        1005 | 1006 => reference_point,
        1007 | 1008 => antenna,
        _ => format!(
            "{antenna} {:?} {:?} {:?}",
            s.receiver_type, s.receiver_version, s.receiver_serial
        ),
    }
}

/// Every frame 1005, 1006, 1007, 1008 and 1033 gives `Ok(Station(s))`. After all frames,
/// the fields that C writes for the number of each `s` (`written_fields`) equal the same
/// fields of the final `decoder.station()`, the first message of a number included. C
/// prints the state after the last station message: `update_stainf` copies `*str->sta` into
/// the station list at each type 5 (`src/convrnx.c:624-628`, call at `815`) and
/// `setopt_sta` takes that copy (`541-548`). Premise: the values are constant in each file
/// and the antenna serial is empty in both, so the clear by 1007 (`src/rtcm3.c:566`) equals
/// what 1008 and 1033 write. The final `station()` equals the station lines of the 3.04
/// observation header of the C run. The station id of each station message and of the final
/// station equals the `MARKER NAME` of the C header (`sta.name`, `%04d`: `src/rtcm3.c:487`,
/// `526`, `563`, `600`, `1110`; `src/rinex.c:2308`).
#[test]
fn station_equals_c_header() {
    let station_numbers = [1005, 1006, 1007, 1008, 1033];
    for case in &CASES {
        let bytes = read_bytes(case.file);
        let (frames, _) = read_frames(&bytes, 4096);
        let header = read_text(case.header);
        let value = |label: &str| header_value(&header, label).expect(label);
        let marker = value("MARKER NAME").trim();
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_calendar(case.time).expect("time"));
        let mut outputs: Vec<(u16, StationInfo)> = Vec::new();
        for frame in &frames {
            let result = decoder.decode_frame(frame);
            if !station_numbers.contains(&frame.number()) {
                continue;
            }
            let Ok(Rtcm3Output::Station(station)) = result else {
                panic!("{}: message {} gave {result:?}", case.file, frame.number());
            };
            outputs.push((frame.number(), station));
        }
        for (number, station) in &outputs {
            assert_eq!(
                station.station_id.map(|id| format!("{id:04}")).as_deref(),
                Some(marker),
                "{} message {number}: station id",
                case.file
            );
            assert_eq!(
                written_fields(*number, station),
                written_fields(*number, decoder.station()),
                "{} message {number}",
                case.file
            );
        }
        let station = decoder.station();
        assert_eq!(
            station.station_id.map(|id| format!("{id:04}")).as_deref(),
            Some(marker),
            "{}: final station id",
            case.file
        );
        let rec = value("REC # / TYPE / VERS");
        let field = |k: usize| rec[k * HEADER_TEXT_WIDTH..(k + 1) * HEADER_TEXT_WIDTH].trim();
        assert_eq!(field(0), station.receiver_serial);
        assert_eq!(field(1), station.receiver_type);
        assert_eq!(field(2), station.receiver_version);
        // The antenna texts are empty in both files. The C header writer changes the
        // descriptor with `igsanttype` (`src/rinex.c:2319`); this decoder does not.
        let ant = value("ANT # / TYPE");
        assert_eq!(station.antenna_descriptor, "");
        assert_eq!(station.antenna_serial, "");
        assert_eq!(ant[..HEADER_TEXT_WIDTH].trim(), station.antenna_serial);
        assert_eq!(
            ant[HEADER_TEXT_WIDTH..2 * HEADER_TEXT_WIDTH].trim(),
            station.antenna_descriptor
        );
        let bound = print_bound(HEADER_DECIMALS);
        let position = header_numbers(value("APPROX POSITION XYZ"));
        for (printed, decoded) in position.iter().zip(&station.position) {
            assert!((printed - decoded).abs() <= bound, "{}", case.file);
        }
        // Delta 0: C writes H = hgt, E = N = 0 (`src/convrnx.c:601-604`).
        let delta = header_numbers(value("ANTENNA: DELTA H/E/N"));
        assert!((delta[0] - station.antenna_height).abs() <= bound);
        assert_eq!(delta[1..], [0.0, 0.0]);
        println!("{}: station {station:?}", case.file);
    }
}

/// A caller outside the crate builds a `StationInfo` with `default()` and field
/// assignment, a frame with `from_payload`, and gets the length error of C `466`.
#[test]
fn types_build_outside_the_crate() {
    let mut station = StationInfo::default();
    station.station_id = Some(611);
    station.antenna_height = 1.5;
    assert_eq!(station.station_id, Some(611));
    assert_eq!(station.antenna_height, 1.5);
    assert_eq!(station.position, [0.0; 3]);

    let frame = Rtcm3Frame::from_payload(&[0x3E, 0xD0]).expect("frame");
    assert_eq!(frame.number(), 1005);
    let result = Rtcm3Decoder::new().decode_frame(&frame);
    assert!(matches!(result, Err(Error::Rtcm3 { number: 1005, .. })));
}
