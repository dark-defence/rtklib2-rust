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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navmsg::bits::set_bitu;

    /// Writes the fields of a payload in order, most significant bit first. The bit
    /// positions are the ones of the standard (the payload starts with the message number).
    pub(super) struct Payload {
        bytes: Vec<u8>,
        pos: usize,
    }

    impl Payload {
        pub(super) fn new(size: usize, number: u16) -> Payload {
            let mut payload = Payload {
                bytes: vec![0; size],
                pos: 0,
            };
            payload.put(NUMBER_BITS, u32::from(number));
            payload
        }

        /// Adds an unsigned field; a negative value is written as two's complement.
        pub(super) fn put(&mut self, len: usize, value: u32) {
            set_bitu(&mut self.bytes, self.pos, len, value).unwrap();
            self.pos += len;
        }

        pub(super) fn frame(&self) -> Rtcm3Frame {
            Rtcm3Frame::from_payload(&self.bytes).unwrap()
        }

        /// The frame of the first `size` payload bytes only.
        pub(super) fn frame_of(&self, size: usize) -> Rtcm3Frame {
            Rtcm3Frame::from_payload(&self.bytes[..size]).unwrap()
        }
    }

    /// A header of 1001 to 1004: station, time of week in ms, sync flag, satellite count.
    pub(super) fn gps_header(size: usize, number: u16, tow_ms: u32, sync: u32, n: u32) -> Payload {
        let mut payload = Payload::new(size, number);
        payload.put(STATION_ID_BITS, 611);
        payload.put(30, tow_ms);
        payload.put(1, sync);
        payload.put(COUNT_BITS, n);
        payload
    }

    /// A header of 1009 to 1012: station, time of day in ms, sync flag, satellite count.
    pub(super) fn glonass_header(
        size: usize,
        number: u16,
        tod_ms: u32,
        sync: u32,
        n: u32,
    ) -> Payload {
        let mut payload = Payload::new(size, number);
        payload.put(STATION_ID_BITS, 611);
        payload.put(27, tod_ms);
        payload.put(1, sync);
        payload.put(COUNT_BITS, n);
        payload
    }

    pub(super) fn gps_decoder() -> Rtcm3Decoder {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(1562, 515_220.0).unwrap());
        decoder
    }

    /// The header-only messages 1001 and 1003 (C returns `sync?0:1`, `src/rtcm3.c:336-342`):
    /// 515220000 ms is 515220 s, an epoch of no records with the time of week, or no data
    /// while more messages follow.
    #[test]
    fn gps_header_only_messages_end_the_epoch_by_the_sync_flag() {
        for number in [TYPE_1001, TYPE_1003] {
            let mut decoder = gps_decoder();
            let last = gps_header(8, number, 515_220_000, 0, 0).frame();
            let Ok(Rtcm3Output::Epoch(epoch)) = decoder.decode_frame(&last) else {
                panic!("no epoch");
            };
            assert!(epoch.satellites.is_empty());
            assert_eq!(epoch.time.to_gps_week(), (1562, 515_220.0));
            assert!(decoder.obs_complete);
            let more = gps_header(8, number, 515_221_000, 1, 0).frame();
            assert_eq!(decoder.decode_frame(&more).unwrap(), Rtcm3Output::NoData);
            // the finished epoch was cleared by this header, and the flag is 0 again
            assert!(!decoder.obs_complete);
            assert_eq!(decoder.time().unwrap().to_gps_week(), (1562, 515_221.0));
        }
    }

    /// 1009 and 1011: the time of day 7600000 ms is 7600 s of GLONASS time, so with the
    /// decoder at GPS 2009-12-18 23:07:00 (GLONASS 02:06:45 on 12-19) the time is
    /// GLONASS 02:06:40, GPS 23:06:55 (the hand values of the test of `adjday_glot`).
    #[test]
    fn glonass_header_only_messages_complete_the_time_of_day() {
        for number in [TYPE_1009, TYPE_1011] {
            let mut decoder = Rtcm3Decoder::new();
            decoder.set_time(Time::from_calendar([2009.0, 12.0, 18.0, 23.0, 7.0, 0.0]).unwrap());
            let frame = glonass_header(8, number, 7_600_000, 0, 0).frame();
            let Ok(Rtcm3Output::Epoch(epoch)) = decoder.decode_frame(&frame) else {
                panic!("no epoch");
            };
            assert_eq!(
                epoch.time.to_calendar(),
                [2009.0, 12.0, 18.0, 23.0, 6.0, 55.0]
            );
        }
    }

    /// The size check (`i+52<=len*8`, `src/rtcm3.c:311`; `i+49`, `617`): the length of C
    /// counts the 3 header bytes, so a GPS header needs 36 + 52 = 88 bits and a GLONASS
    /// header 36 + 49 = 85 bits, both 8 payload bytes (24 + 7 * 8 = 80 bits is too short).
    /// A short message is an error and changes neither the time nor the flag.
    #[test]
    fn short_header_is_a_length_error() {
        let mut decoder = gps_decoder();
        let short = gps_header(8, TYPE_1001, 515_220_000, 0, 0).frame_of(7);
        assert!(matches!(
            decoder.decode_frame(&short),
            Err(Error::Rtcm3 { number: 1001, .. })
        ));
        let short = glonass_header(8, TYPE_1009, 7_600_000, 0, 0).frame_of(7);
        assert!(matches!(
            decoder.decode_frame(&short),
            Err(Error::Rtcm3 { number: 1009, .. })
        ));
        assert_eq!(decoder.time().unwrap().to_gps_week(), (1562, 515_220.0));
        assert!(!decoder.obs_complete);
    }

    /// Without a time the message is an error (C takes the clock, `src/rtcm3.c:204`).
    #[test]
    fn header_without_time_is_an_error() {
        let mut decoder = Rtcm3Decoder::new();
        let frame = gps_header(8, TYPE_1001, 515_220_000, 0, 0).frame();
        assert!(matches!(
            decoder.decode_frame(&frame),
            Err(Error::Rtcm3 { number: 1001, .. })
        ));
    }

    /// `test_staid` (`src/rtcm3.c:290-297`): a second station id is an error.
    #[test]
    fn other_station_in_an_epoch_is_an_error() {
        let mut decoder = gps_decoder();
        let first = gps_header(8, TYPE_1001, 515_220_000, 1, 0).frame();
        assert!(decoder.decode_frame(&first).is_ok());
        let mut other = Payload::new(8, TYPE_1001);
        other.put(STATION_ID_BITS, 612);
        other.put(30, 515_220_000);
        let other = other.frame();
        assert!(matches!(
            decoder.decode_frame(&other),
            Err(Error::Rtcm3 { number: 1001, .. })
        ));
        assert_eq!(decoder.station_id, 0);
    }
}
