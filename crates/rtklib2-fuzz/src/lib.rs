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
//! | `timetag` | The same bytes as a time-tag header and as one record (both position sizes). |
//!
//! The functions live in this library so that the replay test can call them on a
//! stable compiler without libFuzzer (build with `--no-default-features`). The
//! fuzz binaries in `fuzz_targets` only call one function each. To fuzz one
//! target on a nightly compiler with `cargo-fuzz`, in the root folder of the
//! repository:
//!
//! ```text
//! cargo +nightly fuzz run --fuzz-dir crates/rtklib2-fuzz -s none -a <target> \
//!     -- -max_len=65536
//! ```
//!
//! The lock file of this crate holds the versions of `rtklib2-core`,
//! `rtklib2-formats` and their dependencies. When one of them changes, a command
//! with `--locked` fails until this command, in the root folder of the
//! repository, updates the lock file:
//!
//! ```text
//! cargo update --manifest-path crates/rtklib2-fuzz/Cargo.toml \
//!     -p rtklib2-core -p rtklib2-formats
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Frame, Rtcm3Reader};
use rtklib2_formats::timetag::{self, PositionSize};
use rtklib2_formats::ubx::ack::{AckAck, AckNak};
use rtklib2_formats::ubx::cfg::ValGet;
use rtklib2_formats::ubx::decoder::UbxDecoder;
use rtklib2_formats::ubx::mon::{MonRf, MonVer};
use rtklib2_formats::ubx::nav::{NavDop, NavHpPosLlh, NavPvt};
use rtklib2_formats::ubx::nav_sat::{NavSat, NavSig};
use rtklib2_formats::ubx::nav_time::{NavSol, NavTimeGps};
use rtklib2_formats::ubx::rawx::Rawx;
use rtklib2_formats::ubx::rxm_raw::RxmRaw;
use rtklib2_formats::ubx::rxm_sfrb::RxmSfrb;
use rtklib2_formats::ubx::sfrbx::Sfrbx;
use rtklib2_formats::ubx::{Frame, FrameReader, Message};
use rtklib2_formats::{ntrip, rinex};

/// Largest fuzzer input in bytes, a limit of this crate, not of libFuzzer. A
/// stored input in `testdata/fuzz` is at most this long, and the commands of
/// this crate give it to libFuzzer as `-max_len`, which cuts a longer input.
pub const MAX_INPUT_LEN: usize = 65536;

/// GPS week of `testdata/rtcm/GMSD7_20121014.rtcm3` (2012-10-14). The decoders
/// need a time to place the messages of a week or a day.
const RTCM_START_WEEK: i32 = 1710;

/// Chunk sizes of the stream targets are 1 to this number of bytes.
const CHUNK_SIZES: usize = 64;

/// A payload of a packed RTCM 3 frame is shorter than this number of bytes: the
/// frame header holds the payload length in 10 bits (C `src/rtcm.c:291`).
const RTCM_PAYLOAD_LIMIT: usize = 1024;

/// Number of UBX message types that the library decodes.
const UBX_TYPES: usize = 16;

/// A row of the list of UBX types: the class and the id of the message.
const UBX_ROWS: [(u8, u8); UBX_TYPES] = [
    (AckAck::CLASS, AckAck::ID),
    (AckNak::CLASS, AckNak::ID),
    (ValGet::CLASS, ValGet::ID),
    (MonVer::CLASS, MonVer::ID),
    (MonRf::CLASS, MonRf::ID),
    (NavPvt::CLASS, NavPvt::ID),
    (NavHpPosLlh::CLASS, NavHpPosLlh::ID),
    (NavDop::CLASS, NavDop::ID),
    (NavSat::CLASS, NavSat::ID),
    (NavSig::CLASS, NavSig::ID),
    (Rawx::CLASS, Rawx::ID),
    (Sfrbx::CLASS, Sfrbx::ID),
    (RxmRaw::CLASS, RxmRaw::ID),
    (RxmSfrb::CLASS, RxmSfrb::ID),
    (NavSol::CLASS, NavSol::ID),
    (NavTimeGps::CLASS, NavTimeGps::ID),
];

/// A harness function: takes the bytes of one fuzzer input.
pub type Target = fn(&[u8]);

/// Name and function of every target, sorted by name.
pub const TARGETS: [(&str, Target); 8] = [
    ("ntrip", ntrip),
    ("rinex_nav", rinex_nav),
    ("rinex_obs", rinex_obs),
    ("rtcm3_messages", rtcm3_messages),
    ("rtcm3_stream", rtcm3_stream),
    ("timetag", timetag),
    ("ubx_messages", ubx_messages),
    ("ubx_stream", ubx_stream),
];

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

/// Feeds one frame to the UBX decoder and to the decoder of every message type.
fn ubx_frame(decoder: &mut UbxDecoder, frame: &Frame) {
    let mut events = Vec::new();
    decoder.push_frame(frame, &mut events);
    let _ = frame.decode::<AckAck>();
    let _ = frame.decode::<AckNak>();
    let _ = frame.decode::<ValGet>();
    let _ = frame.decode::<MonVer>();
    let _ = frame.decode::<MonRf>();
    let _ = frame.decode::<NavPvt>();
    let _ = frame.decode::<NavHpPosLlh>();
    let _ = frame.decode::<NavDop>();
    let _ = frame.decode::<NavSat>();
    let _ = frame.decode::<NavSig>();
    let _ = frame.decode::<Rawx>();
    let _ = frame.decode::<Sfrbx>();
    let _ = frame.decode::<RxmRaw>();
    let _ = frame.decode::<RxmSfrb>();
    let _ = frame.decode::<NavSol>();
    let _ = frame.decode::<NavTimeGps>();
}

/// UBX reader and decoders on a byte stream. The first byte sets the chunk size.
pub fn ubx_stream(data: &[u8]) {
    let mut cursor = Cursor::new(data);
    let Some(first) = cursor.byte() else {
        return;
    };
    let chunk = usize::from(first) % CHUNK_SIZES + 1;
    let mut reader = FrameReader::new();
    let mut decoder = UbxDecoder::new();
    while !cursor.rest.is_empty() {
        reader.push(cursor.take(chunk));
        while let Some(frame) = reader.next_frame() {
            ubx_frame(&mut decoder, &frame);
        }
    }
}

/// UBX decoders on frames with a valid checksum. A selector byte picks one of the
/// 16 known types (class and id from the list), or, for the other values, class
/// and id are the next two bytes. A 16 bit length (little endian) follows.
pub fn ubx_messages(data: &[u8]) {
    let mut cursor = Cursor::new(data);
    let mut decoder = UbxDecoder::new();
    while let Some(selector) = cursor.byte() {
        let row = usize::from(selector) % (UBX_TYPES + 1);
        let (class, id) = match UBX_ROWS.get(row) {
            Some(&known) => known,
            None => {
                let (Some(class), Some(id)) = (cursor.byte(), cursor.byte()) else {
                    return;
                };
                (class, id)
            }
        };
        let Some(length) = cursor.u16_le() else {
            return;
        };
        let payload = cursor.take(usize::from(length)).to_vec();
        if let Ok(frame) = Frame::new(class, id, payload) {
            ubx_frame(&mut decoder, &frame);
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
