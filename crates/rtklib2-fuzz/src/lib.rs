//! Fuzz targets for the decoders of `rtklib2-formats`.
//!
//! Each target is a function that takes the bytes of one fuzzer input and feeds
//! them to a decoder. Results are dropped; nothing is written and no file is
//! opened. A panic, a hang or a very large allocation is the finding.
//!
//! | Target | Input form |
//! | --- | --- |
//! | `ntrip` | Bytes of a request or an answer, and the same bytes as a source table. |
//! | `rtcm3_stream` | A byte stream, pushed in chunks into the RTCM 3 reader and decoder. |
//! | `rtcm3_messages` | Payloads packed into valid RTCM 3 frames (CRC passes). |
//! | `ubx_stream` | A byte stream, pushed in chunks into the UBX reader and decoders. |
//! | `ubx_messages` | Class, id and payload packed into valid UBX frames (checksum passes). |
//! | `rinex_obs` | A RINEX observation file. |
//! | `rinex_nav` | A RINEX navigation file. |
//! | `timetag` | The header and one record of a time-tag file. |
//!
//! The functions live in this library so that the replay test can call them on a
//! stable compiler without libFuzzer (build with `--no-default-features`). The
//! fuzz binaries in `fuzz_targets` only call one function each. To fuzz one
//! target on a nightly compiler with `cargo-fuzz`:
//!
//! ```text
//! cargo +nightly fuzz run --fuzz-dir crates/rtklib2-fuzz -s none -a <target>
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Frame, Rtcm3Reader};
use rtklib2_formats::timetag::{self, PositionSize};
use rtklib2_formats::{ntrip, rinex};

/// GPS week of the stored RTCM 3 test stream (2012-10-14). The decoders need a
/// time to place the messages of a week or a day.
const RTCM_START_WEEK: i32 = 1710;

/// Chunk sizes of the stream targets are 1 to this number of bytes.
const CHUNK_SIZES: usize = 64;

/// A payload of a packed RTCM 3 frame is shorter than this number of bytes.
const RTCM_PAYLOAD_LIMIT: usize = 1024;

/// Reads the bytes of an input one value at a time. A value that is cut by the
/// end of the input is `None`.
struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Cursor<'a> {
        Cursor { rest: data }
    }

    /// The next byte.
    fn byte(&mut self) -> Option<u8> {
        let (first, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(*first)
    }

    /// The next two bytes as a little endian number.
    fn u16_le(&mut self) -> Option<u16> {
        let low = self.byte()?;
        let high = self.byte()?;
        Some(u16::from_le_bytes([low, high]))
    }

    /// The next `n` bytes, or all that is left when fewer remain.
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, rest) = self.rest.split_at(n.min(self.rest.len()));
        self.rest = rest;
        head
    }
}

/// An RTCM 3 decoder with a start time.
fn rtcm_decoder() -> Rtcm3Decoder {
    let mut decoder = Rtcm3Decoder::new();
    if let Ok(time) = Time::from_gps_week(RTCM_START_WEEK, 0.0) {
        decoder.set_time(time);
    }
    decoder
}

/// Request and answer parsing of the NTRIP caster and client.
pub fn ntrip(data: &[u8]) {
    let _ = ntrip::caster_decision(data, "MOUNT", "user", "pw");
    let _ = ntrip::caster_decision(data, "MOUNT", "", "");
    let _ = ntrip::client_answer(data, true);
    let _ = ntrip::client_answer(data, false);
    let _ = ntrip::server_answer(data);
    let _ = ntrip::source_table_complete(ntrip::source_table_body(data));
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = ntrip::parse_source_table(text);
        let _ = ntrip::source_table_skipped(text);
    }
}

/// RTCM 3 reader and decoder on a byte stream. The first byte sets the chunk size.
pub fn rtcm3_stream(data: &[u8]) {
    let mut cursor = Cursor::new(data);
    let Some(first) = cursor.byte() else {
        return;
    };
    let chunk = usize::from(first) % CHUNK_SIZES + 1;
    let mut reader = Rtcm3Reader::new();
    let mut decoder = rtcm_decoder();
    while !cursor.rest.is_empty() {
        reader.push(cursor.take(chunk));
        while let Some(frame) = reader.next_frame() {
            let _ = decoder.decode_frame(&frame);
        }
    }
}

/// RTCM 3 message decoders on payloads that are packed into valid frames. Each
/// payload follows a 16 bit length (little endian, below 1024).
pub fn rtcm3_messages(data: &[u8]) {
    let mut cursor = Cursor::new(data);
    let mut decoder = rtcm_decoder();
    while let Some(length) = cursor.u16_le() {
        let payload = cursor.take(usize::from(length) % RTCM_PAYLOAD_LIMIT);
        if let Ok(frame) = Rtcm3Frame::from_payload(payload) {
            let _ = decoder.decode_frame(&frame);
        }
    }
}

/// RINEX observation file reader.
pub fn rinex_obs(data: &[u8]) {
    let _ = rinex::read_obs(data);
}

/// RINEX navigation file reader.
pub fn rinex_nav(data: &[u8]) {
    let _ = rinex::read_nav(data);
}

/// Time-tag file header and record decoders (both position sizes).
pub fn timetag(data: &[u8]) {
    let _ = timetag::decode_header(data);
    let _ = timetag::decode_record(data, PositionSize::Four);
    let _ = timetag::decode_record(data, PositionSize::Eight);
}
