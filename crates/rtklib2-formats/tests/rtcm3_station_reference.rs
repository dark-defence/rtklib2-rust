//! The RTCM 3 frame reader and the station messages (task RR-38) against the C program
//! `convbin` at the reference commit, on the two public files of `testdata/rtcm/`.
//!
//! Rule ids: RS1 the frames equal the frame list of the C trace; RS2 the station of the
//! decoder equals the station lines of the 3.04 observation header of `convbin`; RS3 the
//! public types build outside the crate (E12). The runs, the files and the line formats are
//! in section 20 of `testdata/reference/commands.txt`.

mod common;

use rtklib2_formats::rtcm3::{Rtcm3Frame, Rtcm3Reader};
use std::collections::BTreeMap;

/// Length of the C frame length column: payload bytes + 3 header bytes (`rtcm->len`,
/// `src/rtcm3.c:2731`).
const C_LEN_EXTRA: usize = 3;

/// One public file with its C output.
struct Case {
    /// File under `testdata/rtcm/`.
    file: &'static str,
    /// Stored frame list of the C trace (run f1 or f2).
    frames: &'static str,
}

const CASES: [Case; 2] = [
    Case {
        file: "rtcm/testglo.rtcm3",
        frames: "reference/testglo_rtcm3_frames.txt",
    },
    Case {
        file: "rtcm/GMSD7_20121014.rtcm3",
        frames: "reference/GMSD7_20121014_rtcm3_frames.txt",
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

/// RS1: the list `(number, payload length + 3)` equals the list of the C trace, for
/// pushes of 1 byte and of 4096 bytes, and the CRC never fails (C trace: 0 `parity error`).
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
