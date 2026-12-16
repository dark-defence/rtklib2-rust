// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! UBX-TIM-TM2 as C reads it: a time mark of the receiver (an external event).
//!
//! Class 0x0d, id 0x03, payload of 28 bytes: UBX-22008968 R01, 3.19.1; the u-blox 6 and
//! u-blox M8 protocol descriptions have the same layout. C reads the same offsets
//! (`decode_timtm2`, `src/rcv/ublox.c:1314-1364` at the reference commit; id
//! `ID_TIMTM2`, `src/rcv/ublox.c:97`). [`TimTm2::time_mark`] gives the [`TimeMark`] that
//! C keeps in `raw->obs`.
//!
//! # Layout (little-endian)
//!
//! `ch` U1 at 0, `flags` X1 at 1, `count` U2 at 2, `wnR` U2 at 4, `wnF` U2 at 6,
//! `towMsR` U4 at 8, `towSubMsR` U4 at 12, `towMsF` U4 at 16, `towSubMsF` U4 at 20 (ns),
//! `accEst` U4 at 24. C uses `flags`, `wnF`, `towMsF` and `towSubMsF`; the rising edge,
//! `ch` and `accEst` go only to its trace, `count` only to `rtkrcv`.
//!
//! # Rules
//!
//! - Bit 2 of `flags`, a new falling edge (`src/rcv/ublox.c:1341`): the mark time is
//!   `gpst2time(wnF,towMsF*1E-3+towSubMsF*1E-9)` (`1348`); with the time base (bits 3
//!   and 4, `1342`) 2, UTC, it goes to GPS time
//!   ([`Time::utc_to_gps`](rtklib2_core::time::Time::utc_to_gps), C `utc2gpst`,
//!   `1349-1350`). Bit 6 (`1343`) says that the time is valid.
//! - Without bit 2 the message has no mark: C sets the event flag to 0 (`1357`).
//!
//! # Known differences from C
//!
//! - KD-TM1. A payload below 28 bytes is an error ([`Error::Ubx`]; the decoder counts it
//!   in `bad_messages`). C has no length test and reads the bytes of its buffer after
//!   the payload (`src/rcv/ublox.c:1329-1338`). A longer payload is accepted.
//!
//! ```
//! use rtklib2_formats::ubx::Message;
//! use rtklib2_formats::ubx::tim::TimTm2;
//!
//! // Flags 0x4C: new falling edge, time base 1, time valid. Week 1481, towMsF 107966000.
//! let mut payload = [0_u8; 28];
//! payload[1] = 0x4C;
//! payload[6..8].copy_from_slice(&1481_u16.to_le_bytes());
//! payload[16..20].copy_from_slice(&107_966_000_u32.to_le_bytes());
//! let mark = TimTm2::from_payload(&payload).unwrap().time_mark();
//! let (week, tow) = mark.falling_edge.unwrap().to_gps_week();
//! assert_eq!((week, tow), (1481, 107_966.0));
//! assert!(mark.time_valid);
//! ```

use super::Message;
use super::frame::Fields;
use super::nav_time::gps_time;
use crate::Error;
use crate::raw::TimeMark;

/// Class of UBX-TIM.
const CLASS_TIM: u8 = 0x0d;

/// Id of UBX-TIM-TM2. C: `ID_TIMTM2 0x0D03`, `src/rcv/ublox.c:97`.
const ID_TIM_TM2: u8 = 0x03;

/// Length of the payload: UBX-22008968 R01, 3.19.1.1; C reads all of it
/// (`src/rcv/ublox.c:1329-1338`).
const PAYLOAD_LEN: usize = 28;

/// Byte offset of `flags`: C `*(p+1)` (`src/rcv/ublox.c:1330`).
const FLAGS_AT: usize = 1;

/// Byte offset of `wnF`, the week of the falling edge: C `U2(p+6)` (`1333`).
const WEEK_FALLING_AT: usize = 6;

/// Byte offset of `towMsF`, the time of week of the falling edge (ms): C `U4(p+16)`
/// (`src/rcv/ublox.c:1336`).
const TOW_MS_FALLING_AT: usize = 16;

/// Byte offset of `towSubMsF`, the sub-millisecond part (ns): C `U4(p+20)` (`1337`).
const TOW_SUB_MS_FALLING_AT: usize = 20;

/// Bit of `flags`: a new falling edge. C `(flags >> 2) & 0x01`
/// (`src/rcv/ublox.c:1341`).
const FLAG_NEW_FALLING_EDGE: u8 = 0x04;

/// Shift of the time base in `flags` (bits 3 and 4): C `(flags>>3)&0x03` (`1342`).
const TIME_BASE_SHIFT: u32 = 3;

/// Mask of the time base after the shift (`src/rcv/ublox.c:1342`).
const TIME_BASE_MASK: u8 = 0x03;

/// Time base 2, UTC: C converts it to GPS time (`src/rcv/ublox.c:1349-1350`).
const TIME_BASE_UTC: u8 = 2;

/// Bit of `flags`: the time is valid. C `(flags >> 6) & 0x01`
/// (`src/rcv/ublox.c:1343`).
const FLAG_TIME_VALID: u8 = 0x40;

/// UBX-TIM-TM2: the fields that C reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TimTm2 {
    /// `flags`: bit 2 new falling edge, bits 3 and 4 time base, bit 6 time valid.
    pub flags: u8,
    /// `wnF`: GPS week of the falling edge.
    pub week_falling: u16,
    /// `towMsF`: time of week of the falling edge (ms).
    pub tow_ms_falling: u32,
    /// `towSubMsF`: sub-millisecond part of the falling edge (ns).
    pub tow_sub_ms_falling: u32,
}

impl Message for TimTm2 {
    const CLASS: u8 = CLASS_TIM;
    const ID: u8 = ID_TIM_TM2;
    const NAME: &'static str = "TIM-TM2";

    /// Reads the message. A payload below 28 bytes gives [`Error::Ubx`] (KD-TM1).
    fn from_payload(payload: &[u8]) -> Result<TimTm2, Error> {
        let fields = Fields::new(CLASS_TIM, ID_TIM_TM2, payload);
        fields.expect_min_len(PAYLOAD_LEN)?;
        Ok(TimTm2 {
            flags: fields.u1(FLAGS_AT)?,
            week_falling: fields.u2(WEEK_FALLING_AT)?,
            tow_ms_falling: fields.u4(TOW_MS_FALLING_AT)?,
            tow_sub_ms_falling: fields.u4(TOW_SUB_MS_FALLING_AT)?,
        })
    }
}

impl TimTm2 {
    /// The time mark of the message: the GPS time of the falling edge when bit 2 of
    /// `flags` is set, else none (`src/rcv/ublox.c:1341-1357`).
    pub fn time_mark(&self) -> TimeMark {
        let falling_edge = if self.flags & FLAG_NEW_FALLING_EDGE != 0 {
            let time = gps_time(
                self.week_falling,
                self.tow_ms_falling,
                f64::from(self.tow_sub_ms_falling),
            );
            let time_base = (self.flags >> TIME_BASE_SHIFT) & TIME_BASE_MASK;
            if time_base == TIME_BASE_UTC {
                time.map(|t| t.utc_to_gps())
            } else {
                time
            }
        } else {
            None
        };
        TimeMark::new(falling_edge, self.flags & FLAG_TIME_VALID != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::time::Time;

    // Sources of the expected values: the C lines of `decode_timtm2` that each test
    // names (`src/rcv/ublox.c:1314-1364` at the reference commit) and the layout of
    // UBX-22008968 R01, 3.19.1.1.

    /// A payload of 28 bytes with these fields; the rising edge, `ch`, `count` and
    /// `accEst` are zero.
    fn payload(flags: u8, week: u16, tow_ms: u32, sub_ns: u32) -> Vec<u8> {
        let mut bytes = vec![0_u8; PAYLOAD_LEN];
        bytes[FLAGS_AT] = flags;
        bytes[WEEK_FALLING_AT..WEEK_FALLING_AT + 2].copy_from_slice(&week.to_le_bytes());
        bytes[TOW_MS_FALLING_AT..TOW_MS_FALLING_AT + 4].copy_from_slice(&tow_ms.to_le_bytes());
        bytes[TOW_SUB_MS_FALLING_AT..TOW_SUB_MS_FALLING_AT + 4]
            .copy_from_slice(&sub_ns.to_le_bytes());
        bytes
    }

    fn mark(flags: u8, sub_ns: u32) -> TimeMark {
        TimTm2::from_payload(&payload(flags, 1481, 107_966_000, sub_ns))
            .unwrap()
            .time_mark()
    }

    fn time_of_week(tow: f64) -> Time {
        Time::from_gps_week(1481, tow).unwrap()
    }

    /// `newFallingEdge = ((flags >> 2) & 0x01)` (`src/rcv/ublox.c:1341`) and
    /// `if (newFallingEdge)` (`1346`): without bit 2 there is no mark.
    #[test]
    fn no_new_falling_edge_gives_no_mark() {
        for flags in [0x00, 0x40, 0xC8, 0xFB] {
            assert_eq!(mark(flags, 0).falling_edge, None, "flags {flags:#04x}");
        }
        assert!(mark(0x04, 0).falling_edge.is_some());
    }

    /// `if (timeBase==2)` and `utc2gpst` (`src/rcv/ublox.c:1349-1350`): the time base 2
    /// goes to GPS time (a 14 s step in 2008).
    #[test]
    fn time_base_utc_goes_to_gps_time() {
        let time = time_of_week(107_966.0);
        // Flags 0x14: bit 2 and time base 2 (bits 3 and 4 = 0b10).
        assert_eq!(mark(0x14, 0).falling_edge, Some(time.utc_to_gps()));
        assert!((time.utc_to_gps() - time - 14.0).abs() < 1e-9);
    }

    /// Time base 3 is not a value of the u-blox interface descriptions (0 receiver time,
    /// 1 GNSS time, 2 UTC); C converts only 2 (src/rcv/ublox.c:1349).
    #[test]
    fn other_time_bases_keep_the_time() {
        let time = time_of_week(107_966.0);
        // Flags: bit 2 and the time base 0, 1 or 3 in bits 3 and 4.
        for flags in [0x04, 0x0C, 0x1C] {
            assert_eq!(
                mark(flags, 0).falling_edge,
                Some(time),
                "flags {flags:#04x}"
            );
        }
    }

    /// `time = ((flags >> 6) & 0x01)` (`src/rcv/ublox.c:1343`), kept as `timevalid`
    /// (`1355`).
    #[test]
    fn bit_6_says_the_time_is_valid() {
        assert!(mark(0x44, 0).time_valid);
        assert!(!mark(0x04, 0).time_valid);
        assert!(mark(0x40, 0).time_valid);
    }

    /// `towSubMsF*1E-9` (`src/rcv/ublox.c:1348`): 123456 ns add 0.000123456 s.
    #[test]
    fn sub_millisecond_part_adds_nanoseconds() {
        let expected = time_of_week(107_966.000_123_456);
        let time = mark(0x04, 123_456).falling_edge.unwrap();
        assert!((time - expected).abs() < 1e-9);
    }

    /// KD-TM1: C has no length test; this reader needs the 28 bytes it reads.
    #[test]
    fn short_payload_is_an_error() {
        let bytes = payload(0x4C, 1481, 107_966_000, 0);
        assert!(matches!(
            TimTm2::from_payload(&bytes[..27]),
            Err(Error::Ubx { .. })
        ));
        assert!(TimTm2::from_payload(&bytes).is_ok());
    }
}
