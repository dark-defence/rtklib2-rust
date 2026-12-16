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

use rtklib2_formats::timetag::{self, PositionSize};
use rtklib2_formats::{ntrip, rinex};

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
