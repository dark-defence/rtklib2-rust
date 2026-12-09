// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The legacy observation messages of RTCM 3: 1001 to 1004 (GPS) and 1009 to 1012
//! (GLONASS).
//!
//! The decoders port `decode_type1001` to `decode_type1004` (`src/rtcm3.c:301-453`) and
//! `decode_type1009` to `decode_type1012` (`607-757`). The messages 1001, 1003, 1009 and
//! 1011 have no observation fields in C ("not supported", `src/rtcm3.c:2742-2753`): they
//! read the header only, so their epoch holds the records of the messages before. The
//! GPS time of week and the GLONASS time of day are completed with the time of the decoder
//! ([`Rtcm3Decoder::set_time`]); the records are kept in [`Rtcm3Decoder`] until the
//! last message of the epoch (flag "more messages follow" 0) gives
//! [`Rtcm3Output::Epoch`].

use super::decoder::{Rtcm3Decoder, Rtcm3Output};
use super::frame::{NUMBER_BITS, NUMBER_POS, Rtcm3Frame};
use crate::Error;
use crate::navmsg::bits::Cursor;
use rtklib2_core::time::Time;

/// Message numbers (`src/rtcm3.c:2742-2753`).
pub(super) const TYPE_1001: u16 = 1001;
pub(super) const TYPE_1002: u16 = 1002;
pub(super) const TYPE_1003: u16 = 1003;
pub(super) const TYPE_1004: u16 = 1004;
pub(super) const TYPE_1009: u16 = 1009;
pub(super) const TYPE_1010: u16 = 1010;
pub(super) const TYPE_1011: u16 = 1011;
pub(super) const TYPE_1012: u16 = 1012;

/// Bit position of the first field after the message number (`i=24`, then `i+=12`,
/// `src/rtcm3.c:305`, `309`).
const BODY_POS: usize = NUMBER_POS + NUMBER_BITS;

/// Width of the station id (`src/rtcm3.c:312`).
const STATION_ID_BITS: usize = 12;

/// Width of the satellite count (`src/rtcm3.c:315`).
const COUNT_BITS: usize = 5;

/// Step of the time of week and of the time of day in s (`*0.001`, `src/rtcm3.c:313`,
/// `619`).
const TIME_STEP: f64 = 0.001;

/// The reason of an error for a message that is too short.
const REASON_LENGTH: &str = "length error";

/// The reason of an error for a message of another station.
const REASON_STATION: &str = "station id invalid";

/// What differs between the GPS and the GLONASS messages.
struct Layout {
    /// Bits of the header after the number (`i+52`, `src/rtcm3.c:311`; `i+49`, `617`).
    head_bits: usize,
    /// Width of the time field (30 or 27 bits, `src/rtcm3.c:313`, `619`).
    time_bits: usize,
    /// The time field is the time of day in GLONASS time, not the time of week.
    glonass: bool,
}

/// The layout of 1001 to 1004.
const GPS: Layout = Layout {
    head_bits: 52,
    time_bits: 30,
    glonass: false,
};

/// The layout of 1009 to 1012.
const GLONASS: Layout = Layout {
    head_bits: 49,
    time_bits: 27,
    glonass: true,
};

/// The fields of a header (`decode_head1001`, `decode_head1009`).
struct Head {
    /// Number of satellites (`nsat`).
    satellites: usize,
    /// The flag "more messages of this epoch follow" (`sync`).
    sync: bool,
    /// The time of the decoder after the header.
    time: Time,
}

/// The length error of message `number`.
fn length_error(number: u16) -> Error {
    Error::Rtcm3 {
        number,
        reason: REASON_LENGTH,
    }
}

impl Rtcm3Decoder {
    /// Decodes a message 1001 to 1004 or 1009 to 1012 (`src/rtcm3.c:2742-2753`). The result
    /// is [`Rtcm3Output::Epoch`] when C returns 1 (the epoch is complete) and
    /// [`Rtcm3Output::NoData`] when it returns 0 (more messages follow).
    pub(super) fn decode_legacy(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        let number = frame.number();
        let complete = match number {
            TYPE_1001 | TYPE_1003 => self.decode_head_only(frame, &GPS)?,
            TYPE_1009 | TYPE_1011 => self.decode_head_only(frame, &GLONASS)?,
            _ => return Ok(Rtcm3Output::NoData),
        };
        if complete {
            Ok(Rtcm3Output::Epoch(self.obs_epoch(number)?))
        } else {
            Ok(Rtcm3Output::NoData)
        }
    }

    /// The header: `decode_head1001` (`src/rtcm3.c:301-334`) and `decode_head1009`
    /// (`607-640`). A finished epoch is cleared first (`307`, `613`). The size is checked
    /// before the station id; the time is completed last (`adjweek`, `adjday_glot`).
    fn decode_head(&mut self, frame: &Rtcm3Frame, layout: &Layout) -> Result<Head, Error> {
        let number = frame.number();
        if self.obs_complete {
            self.clear_obs();
        }
        if BODY_POS + layout.head_bits > frame.bit_len() {
            return Err(length_error(number));
        }
        let mut cursor = Cursor::at(frame.buff(), BODY_POS);
        let fields = (
            cursor.unsigned(STATION_ID_BITS),
            cursor.unsigned(layout.time_bits),
            cursor.unsigned(1),
            cursor.unsigned(COUNT_BITS),
        );
        let (Some(id), Some(raw_time), Some(sync), Some(count)) = fields else {
            return Err(length_error(number));
        };
        // 12 bits: the value fits in a u16.
        if !self.test_station_id(id as u16) {
            return Err(Error::Rtcm3 {
                number,
                reason: REASON_STATION,
            });
        }
        let time = f64::from(raw_time) * TIME_STEP;
        let time = if layout.glonass {
            self.adjday_glot(time, number)?
        } else {
            self.adjweek(time, number)?
        };
        Ok(Head {
            satellites: count as usize,
            sync: sync == 1,
            time,
        })
    }

    /// 1001, 1003, 1009 and 1011 (`decode_type1001`, `336-342`, and the same in `386-392`,
    /// `642-648`, `691-697`): the header, then the flag of a complete epoch. Returns
    /// `!sync`.
    fn decode_head_only(&mut self, frame: &Rtcm3Frame, layout: &Layout) -> Result<bool, Error> {
        let head = self.decode_head(frame, layout)?;
        self.obs_complete = !head.sync;
        Ok(!head.sync)
    }
}
