// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Time-tag file (`<file>.tag`) of RTKLIB: header and records as bytes.
//!
//! C writes header at open (`openfile_`, `src/stream.c:591`, lines 656-662), one record
//! per block (`writefile`, `src/stream.c:888`, lines 931-941). Reads them in `openfile_`
//! (lines 641-646) and `readfile` (`src/stream.c:817`, lines 854-864). `get_filetime`
//! (`app/consapp/convbin/convbin.c:379`, lines 391-398) reads start time.
//!
//! File layout (all numbers little endian):
//!
//! | bytes | content |
//! | --- | --- |
//! | 0..60 | text `TIMETAG RTKLIB <program>`, zero filled |
//! | 60..64 | `tick_f`, start tick (`u32`) |
//! | 64..68 | start time `time.time` (`u32`) |
//! | 68..76 | start time `time.sec` (`f64`) |
//! | 76.. | records: tick (`u32`), file position (`u32` or `u64`) |
//!
//! Takes and gives byte slices. Only `core` and `alloc`; no clock, no file.
//!
//! Known differences from C:
//!
//! - KD-T1: numbers always little endian. C writes the byte order of the computer. Tag
//!   file of a big-endian computer is not read.
//! - KD-T2: `position` that does not fit 4 bytes with [`PositionSize::Four`] is an error.
//!   C cuts it to 4 bytes (`src/stream.c:935`).
//! - KD-T3: [`decode_header`] needs 76 bytes and the 14 bytes `TIMETAG RTKLIB`; else
//!   error. C `openfile_` on a failed read sets `tick_f` 0 and goes on
//!   (`src/stream.c:641-651`). `get_filetime` checks 7 bytes and reads 68
//!   (`app/consapp/convbin/convbin.c:393-394`). Also `time.sec` not finite or not in
//!   `0.0..=1.0` is an error (`Time::from_parts`). C takes any value (`src/stream.c:646`).
//!
//! `time.time` is written as `u32`, cut to 32 bits: same as C cast `(uint32_t)`
//! (`src/stream.c:658`).

use alloc::string::String;
use alloc::vec::Vec;

use rtklib2_core::time::Time;

use crate::Error;

/// Header length in bytes, C `TIMETAGH_LEN` (`src/stream.c:103`).
pub const HEADER_LEN: usize = 64;

/// Bytes of the start time after the header block: `time.time` (4) and `time.sec` (8).
const START_TIME_LEN: usize = 12;

/// Length of the encoded header: header block and start time.
pub const ENCODED_HEADER_LEN: usize = HEADER_LEN + START_TIME_LEN;

/// Prefix read by C `get_filetime`: header block and whole seconds only
/// (`app/consapp/convbin/convbin.c:393-396`).
pub const FILE_TIME_HEADER_LEN: usize = HEADER_LEN + TIME_TIME_LEN;

/// Bytes of `tick_f` at the end of the header block (`src/stream.c:657`).
const TICK_LEN: usize = 4;

/// Bytes of `time.time` in the start time (`src/stream.c:658`, `661`).
const TIME_TIME_LEN: usize = 4;

/// Text bytes of the header: the bytes before `tick_f` (`src/stream.c:664`, `HEADER(60)`).
const TEXT_LEN: usize = HEADER_LEN - TICK_LEN;

/// Start of the text of every tag file (`src/stream.c:656`).
const TEXT_PREFIX: &str = "TIMETAG RTKLIB";

/// Bytes of a record position with [`PositionSize::Four`] (`src/stream.c:936`).
const POSITION_LEN_FOUR: usize = 4;

/// Bytes of a record position with [`PositionSize::Eight`] (`src/stream.c:940`).
const POSITION_LEN_EIGHT: usize = 8;

/// Bytes of the tick of a record (`src/stream.c:933`).
const RECORD_TICK_LEN: usize = 4;

/// Header of a tag file.
///
/// Text is `TIMETAG RTKLIB <program>`. C writes `EX` as program (`VER_RTKLIB`,
/// `src/rtklib.h:79`). Text is at most 59 bytes: longer program is cut at a character
/// boundary. Zero byte in program ends the text. Build with [`TagHeader::new`].
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct TagHeader {
    /// Text after `TIMETAG RTKLIB ` (the blank after the prefix is not part of it).
    pub program: String,
    /// Start tick of log in ms, C `tick_f` (`src/stream.c:157`;
    /// ms: `src/stream.c:870-872`).
    pub start_tick: u32,
    /// Start time of the log, C `file->time`: GPST in `gtime_t` form (C writes
    /// `utc2gpst(timeget())`, `src/stream.c:602`).
    pub start: Time,
}

impl TagHeader {
    /// Builds a header from its three fields.
    pub fn new(program: String, start_tick: u32, start: Time) -> TagHeader {
        TagHeader {
            program,
            start_tick,
            start,
        }
    }
}

/// Size of the file position in a record.
///
/// C reads `::P=<n>` with `%d` and takes every value other than 4 as 8 bytes
/// (`src/stream.c:710`, `855`, `934-941`). This type has the two sizes; the mapping of
/// other numbers belongs to the path parser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionSize {
    /// 4 byte position (`u32`), the C default.
    Four,
    /// 8 byte position (`u64`).
    Eight,
}

impl PositionSize {
    /// Bytes of the position.
    pub const fn position_len(self) -> usize {
        match self {
            PositionSize::Four => POSITION_LEN_FOUR,
            PositionSize::Eight => POSITION_LEN_EIGHT,
        }
    }

    /// Bytes of one record: tick and position.
    pub const fn record_len(self) -> usize {
        RECORD_TICK_LEN + self.position_len()
    }
}

/// One record of a tag file: tick and file position after one block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TagRecord {
    /// Tick in ms, relative to the start tick (`src/stream.c:932-933`).
    pub tick: u32,
    /// File position after the block: C `ftell` after `fwrite` (`src/stream.c:921-922`).
    /// Reader reads the log up to it (`src/stream.c:874`).
    pub position: u64,
}

/// Longest prefix of `text`: at most `max` bytes, ends at char boundary, before first
/// zero byte.
fn cut_text(text: &str, max: usize) -> &str {
    let text = text.split('\0').next().unwrap_or("");
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Encodes the header: 76 bytes (`src/stream.c:656-662`).
///
/// Text is `TIMETAG RTKLIB <program>`, cut to 59 bytes, zero filled up to byte 59.
/// `time.time` is cut to 32 bits as C does.
pub fn encode_header(header: &TagHeader) -> [u8; ENCODED_HEADER_LEN] {
    let mut text = String::from(TEXT_PREFIX);
    text.push(' ');
    text.push_str(&header.program);
    let text = cut_text(&text, TEXT_LEN - 1);
    let mut out = [0u8; ENCODED_HEADER_LEN];
    out[..text.len()].copy_from_slice(text.as_bytes());
    out[TEXT_LEN..HEADER_LEN].copy_from_slice(&header.start_tick.to_le_bytes());
    // Same as C: `(uint32_t)` cast of `time.time` (`src/stream.c:658`).
    let time_time = header.start.secs() as u32;
    let time_end = HEADER_LEN + TIME_TIME_LEN;
    out[HEADER_LEN..time_end].copy_from_slice(&time_time.to_le_bytes());
    out[time_end..].copy_from_slice(&header.start.frac().to_le_bytes());
    out
}

/// Reads `N` bytes at `at`. The caller has checked the length.
fn take<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(&bytes[at..at + N]);
    out
}

/// Reads whole seconds and checks the supplied fraction after the length check.
fn decode_start_time(bytes: &[u8], fraction: f64) -> Result<Time, Error> {
    let seconds = u32::from_le_bytes(take(bytes, HEADER_LEN));
    Time::from_parts(i64::from(seconds), fraction).map_err(|_| Error::TimeTag {
        reason: "start time fraction is not in 0.0..=1.0",
    })
}

/// Decodes the header from the first 76 bytes of a tag file.
///
/// Errors (KD-T3): fewer than 76 bytes; text not starting with `TIMETAG RTKLIB`;
/// `time.sec` not finite or not in `0.0..=1.0`. C goes on after a failed read of the
/// header (`src/stream.c:641-651`). Bytes after the first zero byte of the text and
/// bytes after byte 76 are ignored. Invalid UTF-8 in the program text is replaced.
pub fn decode_header(bytes: &[u8]) -> Result<TagHeader, Error> {
    if bytes.len() < ENCODED_HEADER_LEN {
        return Err(Error::TimeTag {
            reason: "header is shorter than 76 bytes",
        });
    }
    let text_bytes = &bytes[..TEXT_LEN];
    let text_end = text_bytes.iter().position(|&b| b == 0).unwrap_or(TEXT_LEN);
    let text = &text_bytes[..text_end];
    let Some(rest) = text.strip_prefix(TEXT_PREFIX.as_bytes()) else {
        return Err(Error::TimeTag {
            reason: "text does not start with TIMETAG RTKLIB",
        });
    };
    let rest = rest.strip_prefix(b" ").unwrap_or(rest);
    let program = String::from_utf8_lossy(rest).into_owned();
    let start_tick = u32::from_le_bytes(take(bytes, TEXT_LEN));
    let time_sec = f64::from_le_bytes(take(bytes, HEADER_LEN + TIME_TIME_LEN));
    let start = decode_start_time(bytes, time_sec)?;
    Ok(TagHeader {
        program,
        start_tick,
        start,
    })
}

/// Converter file reference time from first 68 bytes of a tag file.
///
/// C `get_filetime` checks only seven bytes `TIMETAG`, then reads little-endian
/// `u32` at 64..68 as GPST whole seconds (`app/consapp/convbin/convbin.c:393-398`).
/// Bytes after 68, including fraction, are ignored. Zero is structurally valid;
/// caller decides whether it supplies a usable seed. Strict replay uses
/// [`decode_header`] instead.
///
/// # Errors
///
/// [`Error::TimeTag`] for fewer than 68 bytes or a different prefix.
pub fn decode_file_time(bytes: &[u8]) -> Result<Time, Error> {
    if bytes.len() < FILE_TIME_HEADER_LEN {
        return Err(Error::TimeTag {
            reason: "file-time prefix is shorter than 68 bytes",
        });
    }
    if !bytes.starts_with(b"TIMETAG") {
        return Err(Error::TimeTag {
            reason: "text does not start with TIMETAG",
        });
    }
    decode_start_time(bytes, 0.0)
}

/// Appends one record to `out`: tick and position, little endian (`src/stream.c:933-941`).
///
/// Error (KD-T2): `position` does not fit 4 bytes and `size` is [`PositionSize::Four`];
/// nothing is appended then.
pub fn encode_record(
    record: TagRecord,
    size: PositionSize,
    out: &mut Vec<u8>,
) -> Result<(), Error> {
    match size {
        PositionSize::Four => {
            let position = u32::try_from(record.position).map_err(|_| Error::TimeTag {
                reason: "position does not fit 4 bytes",
            })?;
            out.extend_from_slice(&record.tick.to_le_bytes());
            out.extend_from_slice(&position.to_le_bytes());
        }
        PositionSize::Eight => {
            out.extend_from_slice(&record.tick.to_le_bytes());
            out.extend_from_slice(&record.position.to_le_bytes());
        }
    }
    Ok(())
}

/// Decodes the record at the start of `bytes` (`src/stream.c:854-856`, `864`).
///
/// Error: `bytes` is shorter than [`PositionSize::record_len`]. Later bytes are ignored.
pub fn decode_record(bytes: &[u8], size: PositionSize) -> Result<TagRecord, Error> {
    if bytes.len() < size.record_len() {
        return Err(Error::TimeTag {
            reason: "record is cut",
        });
    }
    let tick = u32::from_le_bytes(take(bytes, 0));
    let position = match size {
        PositionSize::Four => u64::from(u32::from_le_bytes(take(bytes, RECORD_TICK_LEN))),
        PositionSize::Eight => u64::from_le_bytes(take(bytes, RECORD_TICK_LEN)),
    };
    Ok(TagRecord { tick, position })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::time::CalendarFields;

    /// Time 2023-11-14 22:13:20 = 1700000000 s = 0x6553F100.
    fn start_time(frac: f64) -> Time {
        Time::from_calendar(CalendarFields::from_raw([
            2023.0,
            11.0,
            14.0,
            22.0,
            13.0,
            20.0 + frac,
        ]))
        .unwrap()
    }

    /// Bytes that C lines 656-662 write for program `EX`, tick 0x01020304, time
    /// 1700000000 and sec 0.5. Layout from the C code: text, zero fill to byte 59,
    /// `tick_f` at 60..64, `uint32 time` at 64..68, `double sec` at 68..76, little
    /// endian. The values were written by hand, not by the code under test.
    fn c_header_bytes() -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"TIMETAG RTKLIB EX"); // 0..17
        v.extend_from_slice(&[0u8; 43]); // 17..60
        v.extend_from_slice(&[0x04, 0x03, 0x02, 0x01]); // tick_f
        v.extend_from_slice(&[0x00, 0xF1, 0x53, 0x65]); // time.time 0x6553F100
        v.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0xE0, 0x3F]); // 0.5 = 0x3FE0000000000000
        v
    }

    #[test]
    fn header_bytes_equal_c_layout() {
        let header = TagHeader::new(String::from("EX"), 0x0102_0304, start_time(0.5));
        let bytes = encode_header(&header);
        let expected = c_header_bytes();
        assert_eq!(bytes.len(), 76);
        assert_eq!(&bytes[..17], &expected[..17]);
        assert!(bytes[17..60].iter().all(|&b| b == 0));
        assert_eq!(&bytes[60..64], &expected[60..64]);
        assert_eq!(bytes.as_slice(), expected.as_slice());
    }

    #[test]
    fn header_decodes_c_bytes() {
        let header = decode_header(&c_header_bytes()).unwrap();
        assert_eq!(header.program, "EX");
        assert_eq!(header.start_tick, 0x0102_0304);
        assert_eq!(header.start.secs(), 1_700_000_000);
        assert_eq!(header.start.frac(), 0.5);
        assert_eq!(
            header,
            TagHeader::new(String::from("EX"), 0x0102_0304, start_time(0.5))
        );
    }

    #[test]
    fn long_program_is_cut_to_59_bytes() {
        let program = "x".repeat(100);
        let header = TagHeader::new(program, 1, start_time(0.0));
        let bytes = encode_header(&header);
        // 15 bytes prefix and blank, 44 bytes program, byte 59 stays zero.
        assert_eq!(&bytes[..15], b"TIMETAG RTKLIB ");
        assert!(bytes[15..59].iter().all(|&b| b == b'x'));
        assert_eq!(bytes[59], 0);
        let back = decode_header(&bytes).unwrap();
        assert_eq!(back.program.len(), 44);
    }

    #[test]
    fn cut_keeps_character_boundary() {
        // Prefix and blank are 15 bytes; 44 bytes are left. 43 ASCII bytes and one
        // 2-byte character would end at byte 60 (limit 59), so the character is dropped.
        let program = alloc::format!("{}{}", "a".repeat(43), '\u{e9}');
        let header = TagHeader::new(program, 0, start_time(0.0));
        let bytes = encode_header(&header);
        assert_eq!(bytes[57], b'a');
        assert_eq!(bytes[58], 0);
        assert_eq!(bytes[59], 0);
        assert_eq!(decode_header(&bytes).unwrap().program, "a".repeat(43));
    }

    #[test]
    fn short_header_is_error() {
        let bytes = c_header_bytes();
        assert!(decode_header(&bytes[..75]).is_err());
        assert!(decode_header(&[]).is_err());
    }

    #[test]
    fn wrong_text_is_error() {
        let mut bytes = c_header_bytes();
        bytes[0] = b'X';
        assert!(decode_header(&bytes).is_err());
        let mut bytes = c_header_bytes();
        bytes[13] = b'C'; // `TIMETAG RTKLIB` has 14 bytes; the last one is checked
        assert!(decode_header(&bytes).is_err());
    }

    #[test]
    fn time_top_bit_is_kept() {
        // `time.time` is `uint32_t` (`src/stream.c:595`): bytes 64..68 = 0x80000000.
        let mut bytes = c_header_bytes();
        bytes[64..68].copy_from_slice(&[0x00, 0x00, 0x00, 0x80]);
        let header = decode_header(&bytes).unwrap();
        assert_eq!(header.start.secs(), 0x8000_0000);
        assert_eq!(&encode_header(&header)[64..68], &[0x00, 0x00, 0x00, 0x80]);
    }

    #[test]
    fn zero_byte_ends_program() {
        let header = TagHeader::new(String::from("ab\0cd"), 0, start_time(0.0));
        let bytes = encode_header(&header);
        assert_eq!(&bytes[..17], b"TIMETAG RTKLIB ab");
        assert!(bytes[17..60].iter().all(|&b| b == 0));
        assert_eq!(decode_header(&bytes).unwrap().program, "ab");
    }

    #[test]
    fn bad_fraction_is_error() {
        let mut bytes = c_header_bytes();
        bytes[68..76].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(decode_header(&bytes).is_err());
        bytes[68..76].copy_from_slice(&2.0f64.to_le_bytes());
        assert!(decode_header(&bytes).is_err());
    }

    #[test]
    fn record_four_equals_c_layout() {
        // `writefile` lines 933-936: tick `uint32`, position `uint32`, little endian.
        let mut out = Vec::new();
        let record = TagRecord {
            tick: 0x0A0B_0C0D,
            position: 0x1122_3344,
        };
        encode_record(record, PositionSize::Four, &mut out).unwrap();
        assert_eq!(out, [0x0D, 0x0C, 0x0B, 0x0A, 0x44, 0x33, 0x22, 0x11]);
        assert_eq!(decode_record(&out, PositionSize::Four).unwrap(), record);
    }

    #[test]
    fn record_eight_equals_c_layout() {
        // `writefile` lines 933 and 939-940: position `uint64`.
        let mut out = Vec::new();
        let record = TagRecord {
            tick: 1,
            position: 0x0000_0001_1122_3344,
        };
        encode_record(record, PositionSize::Eight, &mut out).unwrap();
        assert_eq!(out, [1, 0, 0, 0, 0x44, 0x33, 0x22, 0x11, 1, 0, 0, 0]);
        assert_eq!(decode_record(&out, PositionSize::Eight).unwrap(), record);
    }

    #[test]
    fn position_over_four_bytes_is_error() {
        let mut out = Vec::new();
        let record = TagRecord {
            tick: 1,
            position: u64::from(u32::MAX) + 1,
        };
        assert!(encode_record(record, PositionSize::Four, &mut out).is_err());
        assert!(out.is_empty());
        let ok = TagRecord {
            tick: 1,
            position: u64::from(u32::MAX),
        };
        encode_record(ok, PositionSize::Four, &mut out).unwrap();
        assert_eq!(decode_record(&out, PositionSize::Four).unwrap(), ok);
    }

    #[test]
    fn cut_record_is_error() {
        let bytes = [0u8; 12];
        assert!(decode_record(&bytes[..7], PositionSize::Four).is_err());
        assert!(decode_record(&bytes[..8], PositionSize::Four).is_ok());
        assert!(decode_record(&bytes[..11], PositionSize::Eight).is_err());
        assert!(decode_record(&bytes[..12], PositionSize::Eight).is_ok());
    }

    #[test]
    fn records_follow_header_in_one_buffer() {
        let header = TagHeader::new(String::from("rtklib2 0.1.0"), 7, start_time(0.25));
        let mut file = encode_header(&header).to_vec();
        let first = TagRecord {
            tick: 0,
            position: 0,
        };
        let second = TagRecord {
            tick: 100,
            position: 4096,
        };
        encode_record(first, PositionSize::Eight, &mut file).unwrap();
        encode_record(second, PositionSize::Eight, &mut file).unwrap();
        assert_eq!(decode_header(&file).unwrap(), header);
        let step = PositionSize::Eight.record_len();
        assert_eq!(
            decode_record(&file[76..], PositionSize::Eight).unwrap(),
            first
        );
        assert_eq!(
            decode_record(&file[76 + step..], PositionSize::Eight).unwrap(),
            second
        );
    }
}
