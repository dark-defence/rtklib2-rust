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
//!   and 4, `1342`) 2, UTC, it goes to GPS time ([`Time::utc_to_gps`], C `utc2gpst`,
//!   `1349-1350`). Bit 6 (`1343`) says that the time is valid.
//! - Without bit 2 the message has no mark: C sets the event flag to 0 (`1357`).
//!
//! # Known differences from C
//!
//! - KD-TM1. A payload below 28 bytes is an error ([`Error::Ubx`]; the decoder counts it
//!   in `bad_messages`). C has no length test and reads the bytes of its buffer after
//!   the payload (`src/rcv/ublox.c:1329-1338`). A longer payload is accepted.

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

/// Byte offset of `flags`: C `U1(p+1)` (`src/rcv/ublox.c:1330`).
const FLAGS_AT: usize = 1;

/// Byte offset of `wnF`, the week of the falling edge: C `U2(p+6)` (`1332`).
const WEEK_FALLING_AT: usize = 6;

/// Byte offset of `towMsF`, the time of week of the falling edge (ms): C `U4(p+16)`
/// (`src/rcv/ublox.c:1334`).
const TOW_MS_FALLING_AT: usize = 16;

/// Byte offset of `towSubMsF`, the sub-millisecond part (ns): C `U4(p+20)` (`1335`).
const TOW_SUB_MS_FALLING_AT: usize = 20;

/// Bit of `flags`: a new falling edge. C `flags&0x04` (`src/rcv/ublox.c:1341`).
const FLAG_NEW_FALLING_EDGE: u8 = 0x04;

/// Shift of the time base in `flags` (bits 3 and 4): C `(flags>>3)&0x03` (`1342`).
const TIME_BASE_SHIFT: u32 = 3;

/// Mask of the time base after the shift (`src/rcv/ublox.c:1342`).
const TIME_BASE_MASK: u8 = 0x03;

/// Time base 2, UTC: C converts it to GPS time (`src/rcv/ublox.c:1349-1350`).
const TIME_BASE_UTC: u8 = 2;

/// Bit of `flags`: the time is valid. C `flags&0x40` (`src/rcv/ublox.c:1343`).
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
