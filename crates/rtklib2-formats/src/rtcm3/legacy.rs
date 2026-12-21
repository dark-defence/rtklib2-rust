// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The legacy observation messages of RTCM 3: 1001 to 1004 (GPS) and 1009 to 1012
//! (GLONASS).
//!
//! The decoders port `decode_type1001` to `decode_type1004` (`src/rtcm3.c:301-453`) and
//! `decode_type1009` to `decode_type1012` (`607-757`). The messages 1001, 1003, 1009 and
//! 1011 have no observation fields in C decoders (`src/rtcm3.c:2742-2753`): they
//! read the header only, so their epoch holds the records of the messages before. The
//! GPS time of week and the GLONASS time of day are completed with the time of the decoder
//! ([`Rtcm3Decoder::set_time`]); the records are kept in [`Rtcm3Decoder`] until the
//! last message of the epoch (flag "more messages follow" 0) gives
//! [`Rtcm3Output::Epoch`].
//!
//! Values that C writes as 0 are `None`. C sets the flag of a complete epoch at the end
//! of 1004 and 1012 and in the header-only messages (`src/rtcm3.c:340`, `390`, `451`,
//! `646`, `695`, `755`), not in 1002 and 1010; a new header clears a finished epoch
//! (`307`, `613`), and a satellite of a new time clears the records of the old one (`370`,
//! `427`, `674`, `729`). The port does the same.

use super::decoder::{Rtcm3Decoder, Rtcm3Output};
use super::frame::{BODY_POS, Rtcm3Frame, length_error};
use crate::Error;
use crate::navmsg::bits::Cursor;
use rtklib2_core::consts::{CLIGHT, FREQL1, FREQL2};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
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

/// Width of the station id (`src/rtcm3.c:312`).
pub(super) const STATION_ID_BITS: usize = 12;

/// Width of the flag "more messages of this epoch follow" (`src/rtcm3.c:314`, `620`).
pub(super) const SYNC_BITS: usize = 1;

/// Width of the satellite count (`src/rtcm3.c:315`).
pub(super) const COUNT_BITS: usize = 5;

/// Step of the time of week and of the time of day in s (`*0.001`, `src/rtcm3.c:313`,
/// `619`).
pub(super) const TIME_STEP: f64 = 0.001;

/// Two times of an epoch are the same when they differ by at most this (s)
/// (`fabs(tt)>1E-9`, `src/rtcm3.c:370`).
const SAME_TIME: f64 = 1e-9;

/// Width of the satellite number (`src/rtcm3.c:352`).
pub(super) const PRN_BITS: usize = 6;

/// Width of a code flag (`src/rtcm3.c:353`).
pub(super) const CODE_BITS: usize = 1;

/// Width of the carrier-phase minus pseudorange field of the L1 phase and of the L2 phase
/// (`getbits(..,20)`, `src/rtcm3.c:355`).
pub(super) const PHASE_BITS: usize = 20;

/// Width of the lock time (`src/rtcm3.c:356`).
pub(super) const LOCK_BITS: usize = 7;

/// Width of the carrier to noise ratio (`src/rtcm3.c:358`).
pub(super) const CNR_BITS: usize = 8;

/// Largest value of the carrier to noise ratio field, 63.75 dB-Hz; 0 means not computed.
pub(super) const CNR_MAX: i32 = (1 << CNR_BITS) - 1;

/// Width of the GLONASS channel field, channel + 7 (`src/rtcm3.c:660`).
const FCN_BITS: usize = 5;

/// Offset of the GLONASS channel field (`fcn-7`, `src/rtcm3.c:671`).
pub(super) const FCN_OFFSET: i32 = 7;

/// Width of the L2 code field (`src/rtcm3.c:411`).
pub(super) const CODE2_BITS: usize = 2;

/// Width of the L2 pseudorange difference (`getbits(..,14)`, `src/rtcm3.c:412`).
pub(super) const PR_DIFF_BITS: usize = 14;

/// Bits of the L2 part of a satellite of 1004 and 1012 (`src/rtcm3.c:411-415`).
const BAND2_BITS: usize = CODE2_BITS + PR_DIFF_BITS + PHASE_BITS + LOCK_BITS + CNR_BITS;

/// Step of the pseudorange and of the pseudorange difference in m (`*0.02`,
/// `src/rtcm3.c:372`, `429`, `676`, `731`).
pub(super) const PR_STEP: f64 = 0.02;

/// Step of the carrier phase minus pseudorange in m (`*0.0005`, `src/rtcm3.c:376`).
pub(super) const PHASE_STEP: f64 = 0.0005;

/// Step of the carrier to noise ratio in dB-Hz (`*0.25`, `src/rtcm3.c:380`).
pub(super) const CNR_STEP: f64 = 0.25;

/// The phase value that means "not valid": `(int)0xFFF80000`, the smallest 20-bit number
/// (`src/rtcm3.c:375`).
pub(super) const PHASE_INVALID: i32 = -(1 << (PHASE_BITS - 1));

/// The L2 pseudorange difference that means "not valid": `(int)0xFFFFE000`, the smallest
/// 14-bit number (`src/rtcm3.c:440`).
pub(super) const PR_DIFF_INVALID: i32 = -(1 << (PR_DIFF_BITS - 1));

/// One ambiguity unit of GPS pseudoranges in m (`PRUNIT_GPS`, `src/rtcm3.c:55`).
const PRUNIT_GPS: f64 = 299_792.458;

/// One ambiguity unit of GLONASS pseudoranges in m (`PRUNIT_GLO`, `src/rtcm3.c:56`).
const PRUNIT_GLO: f64 = 599_584.916;

/// First PRN that is an SBAS satellite in 1002 and 1004: the PRN field of 40 to 63 is the
/// PRN 120 to 143 (`prn<40`, `prn+=80`, `src/rtcm3.c:359-364`).
const SBAS_FIRST_FIELD: u8 = 40;

/// The PRN of an SBAS satellite minus its PRN field in 1002 and 1004 (`prn+=80`,
/// `src/rtcm3.c:363`, `420`).
pub(super) const SBAS_PRN_OFFSET: u8 = 80;

/// The GPS L2 code of each value of the 2-bit code field of 1004 (`L2codes`,
/// `src/rtcm3.c:396`, `449`).
const GPS_L2_CODES: [Code; 4] = [Code::L2X, Code::L2P, Code::L2D, Code::L2W];

/// What differs between the GPS and the GLONASS messages.
pub(super) struct Layout {
    /// Bits of the header after the number (`i+52`, `src/rtcm3.c:311`; `i+49`, `617`).
    head_bits: usize,
    /// Width of the time field (30 or 27 bits, `src/rtcm3.c:313`, `619`).
    pub(super) time_bits: usize,
    /// The time field is the time of day in GLONASS time, not the time of week.
    pub(super) glonass: bool,
    /// Width of the channel field: 0 for GPS.
    pub(super) fcn_bits: usize,
    /// Width of the L1 pseudorange (`src/rtcm3.c:354`, `661`).
    pub(super) pr_bits: usize,
    /// Width of the ambiguity (`src/rtcm3.c:357`, `664`).
    pub(super) amb_bits: usize,
    /// The ambiguity unit in m.
    pub(super) pr_unit: f64,
}

impl Layout {
    /// Bits of one satellite, with the L2 part when `dual`: 74, 125, 79 and 130 for 1002,
    /// 1004, 1010 and 1012 (`i+74`, `i+125`, `src/rtcm3.c:351`, `403`, `657`, `707`).
    const fn satellite_bits(&self, dual: bool) -> usize {
        let l1 = PRN_BITS
            + CODE_BITS
            + self.fcn_bits
            + self.pr_bits
            + PHASE_BITS
            + LOCK_BITS
            + self.amb_bits
            + CNR_BITS;
        if dual { l1 + BAND2_BITS } else { l1 }
    }

    /// The satellite of a PRN field (`satno`, `src/rtcm3.c:359-365`, `666`).
    fn satellite(&self, prn: u8) -> Option<Satellite> {
        let satellite = if self.glonass {
            Satellite::new(System::Glonass, prn)
        } else if prn < SBAS_FIRST_FIELD {
            Satellite::new(System::Gps, prn)
        } else {
            Satellite::new(System::Sbas, prn + SBAS_PRN_OFFSET)
        };
        satellite.ok()
    }

    /// The code of the L2 signal of a code field (`L2codes[code2]`, `src/rtcm3.c:396`,
    /// `449`; `code2?CODE_L2P:CODE_L2C`, `src/rtcm3.c:753`).
    fn code2(&self, field: u32) -> Code {
        if self.glonass {
            if field == 0 { Code::L2C } else { Code::L2P }
        } else {
            GPS_L2_CODES[field as usize % GPS_L2_CODES.len()]
        }
    }

    /// The carrier frequency of band 0 (L1) or 1 (L2) in Hz. GLONASS has a frequency for
    /// each channel number: -7 to 6 (`code2freq`, `src/rtcm3.c:680`, `747`); C gives 0
    /// for another channel.
    fn frequency(&self, band: usize, channel: i32) -> f64 {
        if self.glonass {
            let code = if band == 0 { Code::L1C } else { Code::L2C };
            code.glonass_frequency(channel).unwrap_or(0.0)
        } else if band == 0 {
            FREQL1
        } else {
            FREQL2
        }
    }
}

/// The layout of 1001 to 1004.
pub(super) const GPS: Layout = Layout {
    head_bits: 52,
    time_bits: 30,
    glonass: false,
    fcn_bits: 0,
    pr_bits: 24,
    amb_bits: 8,
    pr_unit: PRUNIT_GPS,
};

/// The layout of 1009 to 1012.
pub(super) const GLONASS: Layout = Layout {
    head_bits: 49,
    time_bits: 27,
    glonass: true,
    fcn_bits: FCN_BITS,
    pr_bits: 25,
    amb_bits: 7,
    pr_unit: PRUNIT_GLO,
};

const _: () = assert!(
    GPS.satellite_bits(false) == 74
        && GPS.satellite_bits(true) == 125
        && GLONASS.satellite_bits(false) == 79
        && GLONASS.satellite_bits(true) == 130
);

/// The L1 fields of a satellite.
struct Band1 {
    prn: u8,
    code: u32,
    fcn: u32,
    pseudorange: u32,
    phase: i32,
    lock: u16,
    ambiguity: u32,
    cnr: u32,
}

/// The L2 fields of a satellite of 1004 or 1012.
struct Band2 {
    code: u32,
    pr_diff: i32,
    phase: i32,
    lock: u16,
    cnr: u32,
}

/// The fields of a header (`decode_head1001`, `decode_head1009`).
struct Head {
    /// Number of satellites (`nsat`).
    satellites: usize,
    /// The flag "more messages of this epoch follow" (`sync`).
    sync: bool,
    /// The time of the decoder after the header.
    time: Time,
}

/// The L1 fields and, when `dual`, the L2 fields of the satellite at `pos`
/// (`src/rtcm3.c:352-358`, `404-415`, `658-665`, `708-720`). `None` when they are not
/// inside the buffer.
fn read_satellite(
    buff: &[u8],
    pos: usize,
    layout: &Layout,
    dual: bool,
) -> Option<(Band1, Option<Band2>)> {
    let mut c = Cursor::at(buff, pos);
    let prn = c.unsigned(PRN_BITS)? as u8;
    let code = c.unsigned(CODE_BITS)?;
    let fcn = c.unsigned(layout.fcn_bits)?;
    let pseudorange = c.unsigned(layout.pr_bits)?;
    let phase = c.signed(PHASE_BITS)?;
    let lock = c.unsigned(LOCK_BITS)? as u16;
    let ambiguity = c.unsigned(layout.amb_bits)?;
    let cnr = c.unsigned(CNR_BITS)?;
    let band1 = Band1 {
        prn,
        code,
        fcn,
        pseudorange,
        phase,
        lock,
        ambiguity,
        cnr,
    };
    if !dual {
        return Some((band1, None));
    }
    let band2 = Band2 {
        code: c.unsigned(CODE2_BITS)?,
        pr_diff: c.signed(PR_DIFF_BITS)?,
        phase: c.signed(PHASE_BITS)?,
        lock: c.unsigned(LOCK_BITS)? as u16,
        cnr: c.unsigned(CNR_BITS)?,
    };
    Some((band1, Some(band2)))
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
            TYPE_1002 => self.decode_observations(frame, &GPS, false)?,
            TYPE_1004 => self.decode_observations(frame, &GPS, true)?,
            TYPE_1010 => self.decode_observations(frame, &GLONASS, false)?,
            TYPE_1012 => self.decode_observations(frame, &GLONASS, true)?,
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
            cursor.unsigned(SYNC_BITS),
            cursor.unsigned(COUNT_BITS),
        );
        let (Some(id), Some(raw_time), Some(sync), Some(count)) = fields else {
            return Err(length_error(number));
        };
        // 12 bits: the value fits in a u16.
        self.check_station(id as u16, number)?;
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

    /// 1002, 1004, 1010 and 1012 (`src/rtcm3.c:344-384`, `394-453`, `650-689`, `699-757`):
    /// the header and the satellites. A satellite that does not fit in the message ends the
    /// loop without an error (`i+74<=rtcm->len*8` in the loop condition, `351`). C sets the
    /// flag of a complete epoch for the dual messages only (`451`, `755`). Returns `!sync`.
    fn decode_observations(
        &mut self,
        frame: &Rtcm3Frame,
        layout: &Layout,
        dual: bool,
    ) -> Result<bool, Error> {
        let head = self.decode_head(frame, layout)?;
        let size = layout.satellite_bits(dual);
        let mut pos = BODY_POS + layout.head_bits;
        for _ in 0..head.satellites {
            if pos + size > frame.bit_len() {
                break;
            }
            let (band1, band2) = read_satellite(frame.buff(), pos, layout, dual)
                .ok_or_else(|| length_error(frame.number()))?;
            pos += size;
            self.store_satellite(layout, head.time, &band1, band2.as_ref());
        }
        if dual {
            self.obs_complete = !head.sync;
        }
        Ok(!head.sync)
    }

    /// The body of the satellite loop of the four decoders: the records of the satellite in
    /// the epoch under construction (`src/rtcm3.c:359-381`, `416-449`, `666-686`,
    /// `721-753`). A satellite with no number is skipped.
    fn store_satellite(
        &mut self,
        layout: &Layout,
        time: Time,
        band1: &Band1,
        band2: Option<&Band2>,
    ) {
        let Some(satellite) = layout.satellite(band1.prn) else {
            return;
        };
        let channel = band1.fcn as i32 - FCN_OFFSET;
        if layout.glonass {
            self.store_glonass_channel(band1.prn, channel);
        }
        // A new time starts a new epoch (`tt=timediff(rtcm->obs.data[0].time,rtcm->time)`).
        if self
            .first_obs_time()
            .is_some_and(|first| (first - time).abs() > SAME_TIME)
        {
            self.clear_obs();
        }
        let Some(index) = self.obsindex(time, satellite) else {
            return;
        };
        let pr1 =
            f64::from(band1.pseudorange) * PR_STEP + f64::from(band1.ambiguity) * layout.pr_unit;
        let phase1 = self.phase_of(layout, satellite, 0, channel, pr1, band1.phase);
        let lli1 = self.lossoflock(satellite, 0, band1.lock);
        let code1 = if band1.code == 0 {
            Code::L1C
        } else {
            Code::L1P
        };
        let snr1 = Rtcm3Decoder::snratio(f64::from(band1.cnr) * CNR_STEP);
        let record = self.obs_record(index);
        record.pseudorange[0] = pr1;
        if let Some(phase) = phase1 {
            record.phase[0] = phase;
        }
        record.lli[0] = lli1;
        record.snr[0] = snr1;
        record.code[0] = Some(code1);
        let Some(band2) = band2 else {
            return;
        };
        let phase2 = self.phase_of(layout, satellite, 1, channel, pr1, band2.phase);
        let lli2 = self.lossoflock(satellite, 1, band2.lock);
        let snr2 = Rtcm3Decoder::snratio(f64::from(band2.cnr) * CNR_STEP);
        let record = self.obs_record(index);
        if band2.pr_diff != PR_DIFF_INVALID {
            record.pseudorange[1] = pr1 + f64::from(band2.pr_diff) * PR_STEP;
        }
        if let Some(phase) = phase2 {
            record.phase[1] = phase;
        }
        record.lli[1] = lli2;
        record.snr[1] = snr2;
        record.code[1] = Some(layout.code2(band2.code));
    }

    /// The carrier phase of a band in cycles, or `None` when the field is not valid:
    /// `pr1*freq/CLIGHT+adjcp(ppr*0.0005*freq/CLIGHT)` (`src/rtcm3.c:375-378`, `432-435`,
    /// `443-446`, `679-683`, `734-738`, `746-750`).
    fn phase_of(
        &mut self,
        layout: &Layout,
        satellite: Satellite,
        band: usize,
        channel: i32,
        pr1: f64,
        raw: i32,
    ) -> Option<f64> {
        if raw == PHASE_INVALID {
            return None;
        }
        let freq = layout.frequency(band, channel);
        let cp = self.adjcp(satellite, band, f64::from(raw) * PHASE_STEP * freq / CLIGHT);
        Some(pr1 * freq / CLIGHT + cp)
    }
}

#[cfg(test)]
mod tests {
    use super::super::frame::NUMBER_BITS;
    use super::*;
    use crate::navmsg::bits::set_bitu;
    use rtklib2_core::time::CalendarFields;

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
            // more messages follow, so the flag of a complete epoch is 0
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
            decoder.set_time(
                Time::from_calendar(CalendarFields::from_raw([
                    2009.0, 12.0, 18.0, 23.0, 7.0, 0.0,
                ]))
                .unwrap(),
            );
            let frame = glonass_header(8, number, 7_600_000, 0, 0).frame();
            let Ok(Rtcm3Output::Epoch(epoch)) = decoder.decode_frame(&frame) else {
                panic!("no epoch");
            };
            assert_eq!(
                epoch.time.to_calendar().into_array(),
                [2009.0, 12.0, 18.0, 23.0, 6.0, 55.0]
            );
        }
    }

    /// The size check (`i+52<=len*8`, `src/rtcm3.c:311`; `i+49`, `617`): the length of C
    /// counts the 3 header bytes, so a GPS header needs 36 + 52 = 88 bits and a GLONASS
    /// header 36 + 49 = 85 bits, both 8 payload bytes (24 + 7 * 8 = 80 bits is too short).
    /// A short message is an error and does not change the time; a finished epoch is
    /// cleared first, as C does (`307` before `311`).
    #[test]
    fn short_header_is_a_length_error() {
        let mut decoder = gps_decoder();
        let finished = message(
            &GPS,
            TYPE_1004,
            515_220_000,
            (0, 1),
            &[(SAT5, Some(SAT5_L2))],
        );
        epoch_of(&mut decoder, &finished);
        assert!(decoder.obs_complete);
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
        assert!(decoder.first_obs_time().is_none());
    }

    /// A header clears a finished epoch (`src/rtcm3.c:307`): the second 1004 has the time
    /// of the first, so only the clear of the header removes the record of satellite 5.
    #[test]
    fn header_clears_a_finished_epoch_of_the_same_time() {
        let sat7 = L1 { prn: 7, ..SAT5 };
        let mut decoder = gps_decoder();
        let first = message(
            &GPS,
            TYPE_1004,
            515_220_000,
            (0, 1),
            &[(SAT5, Some(SAT5_L2))],
        );
        let epoch = epoch_of(&mut decoder, &first);
        assert_eq!(prns(&epoch), [5]);
        let second = message(
            &GPS,
            TYPE_1004,
            515_220_000,
            (0, 1),
            &[(sat7, Some(SAT5_L2))],
        );
        let epoch = epoch_of(&mut decoder, &second);
        assert_eq!(prns(&epoch), [7]);
    }

    /// The loop ends at the satellite count of the header (`j<nsat`, `src/rtcm3.c:403`):
    /// the message holds 2 satellites, the count is 1.
    #[test]
    fn satellite_count_ends_the_loop() {
        let sat7 = L1 { prn: 7, ..SAT5 };
        let sats = [(SAT5, Some(SAT5_L2)), (sat7, Some(SAT5_L2))];
        let frame = message(&GPS, TYPE_1004, 515_220_000, (0, 1), &sats);
        let epoch = epoch_of(&mut gps_decoder(), &frame);
        assert_eq!(prns(&epoch), [5]);
    }

    /// Unsigned fields with the top bit set (`getbitu`, `src/rtcm3.c:312-313`, `357`): the
    /// station id 3000; the time of week 600000000 ms, 10000 s after the time of the
    /// decoder (week 1562, 590000 s), so the week stays; the ambiguity 200, so the
    /// pseudorange is 1000000 * 0.02 + 200 * 299792.458 = 59978491.6 m.
    #[test]
    fn gps_fields_with_the_top_bit_set() {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(1562, 590_000.0).unwrap());
        let mut header = Payload::new(8, TYPE_1001);
        header.put(STATION_ID_BITS, 3000);
        header.put(GPS.time_bits, 600_000_000);
        header.put(SYNC_BITS, 0);
        header.put(COUNT_BITS, 0);
        let epoch = epoch_of(&mut decoder, &header.frame());
        assert_eq!(epoch.time.to_gps_week(), (1562, 600_000.0));
        assert_eq!(decoder.station_id, 3000);
        let big = L1 { amb: 200, ..SAT5 };
        let frame = message(&GPS, TYPE_1002, 515_220_000, (0, 1), &[(big, None)]);
        let epoch = epoch_of(&mut gps_decoder(), &frame);
        let pseudorange = epoch.satellites[0].signals[0].pseudorange.unwrap();
        assert!((pseudorange - 59_978_491.6).abs() < 1e-6);
    }

    /// The time of day 79180000 ms has the top bit of its 27 bits set (`getbitu`,
    /// `src/rtcm3.c:619`). The decoder at GPS 2009-12-18 19:00:00 is at UTC 18:59:45 (GPS
    /// minus UTC is 15 s, `src/rtkcmn.c:175`) and GLONASS 21:59:45, 79185 s of the day, so
    /// the time is GLONASS 21:59:40, GPS 18:59:55.
    #[test]
    fn glonass_time_of_day_with_the_top_bit_set() {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(
            Time::from_calendar(CalendarFields::from_raw([
                2009.0, 12.0, 18.0, 19.0, 0.0, 0.0,
            ]))
            .unwrap(),
        );
        let frame = glonass_header(8, TYPE_1009, 79_180_000, 0, 0).frame();
        let epoch = epoch_of(&mut decoder, &frame);
        assert_eq!(
            epoch.time.to_calendar().into_array(),
            [2009.0, 12.0, 18.0, 18.0, 59.0, 55.0]
        );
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

    /// The L1 fields of a satellite of a test message.
    #[derive(Clone, Copy)]
    struct L1 {
        prn: u32,
        code: u32,
        fcn: u32,
        pr: u32,
        ppr: i32,
        lock: u32,
        amb: u32,
        cnr: u32,
    }

    /// The L2 fields of a satellite of a test message.
    #[derive(Clone, Copy)]
    struct L2 {
        code: u32,
        pr_diff: i32,
        ppr: i32,
        lock: u32,
        cnr: u32,
    }

    /// A message of `layout` with the given time (ms), sync flag and satellites. The
    /// satellite count of the header is `count`.
    fn message(
        layout: &Layout,
        number: u16,
        time_ms: u32,
        (sync, count): (u32, u32),
        satellites: &[(L1, Option<L2>)],
    ) -> Rtcm3Frame {
        let dual = satellites.first().is_some_and(|(_, l2)| l2.is_some());
        let bits = 36 + layout.head_bits + satellites.len() * layout.satellite_bits(dual) - 24;
        let mut p = Payload::new(bits.div_ceil(8), number);
        p.put(STATION_ID_BITS, 611);
        p.put(layout.time_bits, time_ms);
        p.put(1, sync);
        p.put(COUNT_BITS, count);
        // the smoothing indicator (1 bit) and interval (3 bits) that C does not read
        p.put(4, 0);
        for (l1, l2) in satellites {
            p.put(PRN_BITS, l1.prn);
            p.put(CODE_BITS, l1.code);
            p.put(layout.fcn_bits, l1.fcn);
            p.put(layout.pr_bits, l1.pr);
            p.put(PHASE_BITS, l1.ppr as u32);
            p.put(LOCK_BITS, l1.lock);
            p.put(layout.amb_bits, l1.amb);
            p.put(CNR_BITS, l1.cnr);
            if let Some(l2) = l2 {
                p.put(CODE2_BITS, l2.code);
                p.put(PR_DIFF_BITS, l2.pr_diff as u32);
                p.put(PHASE_BITS, l2.ppr as u32);
                p.put(LOCK_BITS, l2.lock);
                p.put(CNR_BITS, l2.cnr);
            }
        }
        p.frame()
    }

    /// GPS satellite 5 of the tests. Values with hand math: pseudorange 1000000 * 0.02 +
    /// 70 * 299792.458 = 21005472.06 m; phase -1000 * 0.0005 = -0.5 m, which is
    /// -0.5 * 1575420000 / 299792458 = -2.6275177 cycles; carrier to noise 180 * 0.25 = 45.
    const SAT5: L1 = L1 {
        prn: 5,
        code: 1,
        fcn: 0,
        pr: 1_000_000,
        ppr: -1000,
        lock: 40,
        amb: 70,
        cnr: 180,
    };

    /// L2 of GPS satellite 5: code field 3 is L2W; pseudorange 21005472.06 - 500 * 0.02 =
    /// 21005462.06 m; phase 2000 * 0.0005 = 1 m; carrier to noise 140 * 0.25 = 35.
    const SAT5_L2: L2 = L2 {
        code: 3,
        pr_diff: -500,
        ppr: 2000,
        lock: 0,
        cnr: 140,
    };

    /// The PRNs of the satellites of an epoch, in order.
    fn prns(epoch: &rtklib2_core::obs::ObsEpoch) -> Vec<u8> {
        epoch.satellites.iter().map(|s| s.satellite.prn()).collect()
    }

    /// The epoch of a decoded message.
    fn epoch_of(decoder: &mut Rtcm3Decoder, frame: &Rtcm3Frame) -> rtklib2_core::obs::ObsEpoch {
        match decoder.decode_frame(frame) {
            Ok(Rtcm3Output::Epoch(epoch)) => epoch,
            other => panic!("no epoch: {other:?}"),
        }
    }

    /// Message 1004 (`src/rtcm3.c:394-453`) with two satellites and a satellite that has no
    /// number (GPS 33). Values by hand from the fields of `SAT5` and `SAT5_L2`:
    /// L1 phase = 21005472.06 * 1575420000 / 299792458 - 2.6275177 = 110384498.0818537
    /// cycles; L2 phase = 21005472.06 * 1227600000 / 299792458 + 1 * 1227600000 /
    /// 299792458 = 86013900.7514859 cycles (decimal arithmetic outside this code). The L2
    /// lock time 0 after 0 is a loss of lock (LLI 1); the L1 lock time 40 is not. SBAS: the
    /// field 45 is PRN 125; pseudorange 2000000 * 0.02 = 40000 m; phase -524288 and
    /// difference -8192 are "not valid".
    #[test]
    fn type_1004_gives_both_bands_and_skips_invalid_fields() {
        let sbas = L1 {
            prn: 45,
            code: 0,
            fcn: 0,
            pr: 2_000_000,
            ppr: -524_288,
            lock: 0,
            amb: 0,
            cnr: 0,
        };
        let sbas_l2 = L2 {
            code: 0,
            pr_diff: -8192,
            ppr: -524_288,
            lock: 5,
            cnr: 4,
        };
        let unknown = L1 { prn: 33, ..SAT5 };
        let sats = [
            (SAT5, Some(SAT5_L2)),
            (sbas, Some(sbas_l2)),
            (unknown, Some(SAT5_L2)),
        ];
        let frame = message(&GPS, TYPE_1004, 515_220_000, (0, 3), &sats);
        let mut decoder = gps_decoder();
        let epoch = epoch_of(&mut decoder, &frame);
        assert_eq!(epoch.satellites.len(), 2);
        assert_eq!(epoch.time.to_gps_week(), (1562, 515_220.0));
        let gps = &epoch.satellites[0];
        assert_eq!(gps.satellite, Satellite::new(System::Gps, 5).unwrap());
        let (l1, l2) = (&gps.signals[0], &gps.signals[1]);
        assert_eq!((l1.code, l2.code), (Code::L1P, Code::L2W));
        assert!((l1.pseudorange.unwrap() - 21_005_472.06).abs() < 1e-6);
        assert!((l2.pseudorange.unwrap() - 21_005_462.06).abs() < 1e-6);
        assert!((l1.phase.unwrap() - 110_384_498.081_853_68).abs() < 1e-6);
        assert!((l2.phase.unwrap() - 86_013_900.751_485_88).abs() < 1e-6);
        assert_eq!((l1.snr, l2.snr), (Some(45.0), Some(35.0)));
        assert_eq!((l1.lli, l2.lli), (0, 1));
        assert_eq!(l1.doppler, None);
        let sbas = &epoch.satellites[1];
        assert_eq!(sbas.satellite, Satellite::new(System::Sbas, 125).unwrap());
        let (l1, l2) = (&sbas.signals[0], &sbas.signals[1]);
        assert_eq!((l1.code, l2.code), (Code::L1C, Code::L2X));
        assert!((l1.pseudorange.unwrap() - 40_000.0).abs() < 1e-6);
        assert_eq!((l2.pseudorange, l1.phase, l2.phase), (None, None, None));
        assert_eq!((l1.snr, l2.snr), (None, Some(1.0)));
        // the flag of a complete epoch is set by 1004 (`src/rtcm3.c:451`)
        assert!(decoder.obs_complete);
    }

    /// Message 1002 (`src/rtcm3.c:344-384`): the L1 fields only, and no flag of a complete
    /// epoch (C does not set `obsflag` here). The L2 code field of 1004 is an L2 code table
    /// `L2X, L2P, L2D, L2W`.
    #[test]
    fn type_1002_gives_l1_only_and_leaves_the_flag() {
        let frame = message(&GPS, TYPE_1002, 515_220_000, (0, 1), &[(SAT5, None)]);
        let mut decoder = gps_decoder();
        let epoch = epoch_of(&mut decoder, &frame);
        assert_eq!(epoch.satellites[0].signals.len(), 1);
        assert!(
            (epoch.satellites[0].signals[0].phase.unwrap() - 110_384_498.081_853_68).abs() < 1e-6
        );
        assert!(!decoder.obs_complete);
        for (field, code) in [
            (0, Code::L2X),
            (1, Code::L2P),
            (2, Code::L2D),
            (3, Code::L2W),
        ] {
            let l2 = L2 {
                code: field,
                ..SAT5_L2
            };
            let frame = message(&GPS, TYPE_1004, 515_221_000, (0, 1), &[(SAT5, Some(l2))]);
            let epoch = epoch_of(&mut gps_decoder(), &frame);
            assert_eq!(epoch.satellites[0].signals[1].code, code);
        }
    }

    /// GLONASS satellite 3 of the tests: channel field 10 is channel 3; pseudorange
    /// 1500000 * 0.02 + 33 * 599584.916 = 19816302.228 m; phase 4000 * 0.0005 = 2 m.
    const GLO3: L1 = L1 {
        prn: 3,
        code: 0,
        fcn: 10,
        pr: 1_500_000,
        ppr: 4000,
        lock: 90,
        amb: 33,
        cnr: 200,
    };

    /// L2 of GLONASS satellite 3: code field 1 is L2P; pseudorange 19816302.228 - 300 *
    /// 0.02 = 19816296.228 m; phase -3000 * 0.0005 = -1.5 m.
    const GLO3_L2: L2 = L2 {
        code: 1,
        pr_diff: -300,
        ppr: -3000,
        lock: 20,
        cnr: 120,
    };

    /// Message 1012 (`src/rtcm3.c:699-757`). The decoder is at GPS 2009-12-18 23:07:00, and
    /// the time of day 7600 s gives GPS 23:06:55. Values by hand (decimal arithmetic
    /// outside this code): channel 3 gives L1 1602000000 + 562500 * 3 = 1603687500 Hz and L2
    /// 1246000000 + 437500 * 3 = 1247312500 Hz; L1 phase = 19816302.228 * 1603687500 /
    /// 299792458 + 2 * 1603687500 / 299792458 = 106003865.4696268 cycles; L2 phase =
    /// 19816302.228 * 1247312500 / 299792458 - 1.5 * 1247312500 / 299792458 =
    /// 82447436.3587676 cycles. The channel table holds channel 3.
    #[test]
    fn type_1012_gives_both_bands_and_the_channel() {
        let frame = message(
            &GLONASS,
            TYPE_1012,
            7_600_000,
            (0, 1),
            &[(GLO3, Some(GLO3_L2))],
        );
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(
            Time::from_calendar(CalendarFields::from_raw([
                2009.0, 12.0, 18.0, 23.0, 7.0, 0.0,
            ]))
            .unwrap(),
        );
        let epoch = epoch_of(&mut decoder, &frame);
        assert_eq!(
            epoch.time.to_calendar().into_array(),
            [2009.0, 12.0, 18.0, 23.0, 6.0, 55.0]
        );
        let glo = &epoch.satellites[0];
        assert_eq!(glo.satellite, Satellite::new(System::Glonass, 3).unwrap());
        let (l1, l2) = (&glo.signals[0], &glo.signals[1]);
        assert_eq!((l1.code, l2.code), (Code::L1C, Code::L2P));
        assert!((l1.pseudorange.unwrap() - 19_816_302.228).abs() < 1e-6);
        assert!((l2.pseudorange.unwrap() - 19_816_296.228).abs() < 1e-6);
        assert!((l1.phase.unwrap() - 106_003_865.469_626_8).abs() < 1e-6);
        assert!((l2.phase.unwrap() - 82_447_436.358_767_6).abs() < 1e-6);
        assert_eq!((l1.snr, l2.snr), (Some(50.0), Some(30.0)));
        assert_eq!((l1.lli, l2.lli), (0, 0));
        assert_eq!(
            decoder.glonass_channel(Satellite::new(System::Glonass, 3).unwrap()),
            Some(3)
        );
        assert!(decoder.obs_complete);
    }

    /// The code fields of 1012: the L1 bit gives `code1?CODE_L1P:CODE_L1C` (`src/rtcm3.c:741`)
    /// and every non-zero value of the 2-bit L2 field gives `code2?CODE_L2P:CODE_L2C`
    /// (`src/rtcm3.c:753`), so 2 and 3 are L2P like 1.
    #[test]
    fn type_1012_code_fields_follow_the_c_conditions() {
        for (field1, code1) in [(0, Code::L1C), (1, Code::L1P)] {
            for (field2, code2) in [
                (0, Code::L2C),
                (1, Code::L2P),
                (2, Code::L2P),
                (3, Code::L2P),
            ] {
                let l1 = L1 {
                    code: field1,
                    ..GLO3
                };
                let l2 = L2 {
                    code: field2,
                    ..GLO3_L2
                };
                let frame = message(&GLONASS, TYPE_1012, 7_600_000, (0, 1), &[(l1, Some(l2))]);
                let mut decoder = Rtcm3Decoder::new();
                decoder.set_time(
                    Time::from_calendar(CalendarFields::from_raw([
                        2009.0, 12.0, 18.0, 23.0, 7.0, 0.0,
                    ]))
                    .unwrap(),
                );
                let epoch = epoch_of(&mut decoder, &frame);
                let signals = &epoch.satellites[0].signals;
                assert_eq!((signals[0].code, signals[1].code), (code1, code2));
            }
        }
    }

    /// The L1 code bit of the L1-only messages: 1002 stores `code?CODE_L1P:CODE_L1C`
    /// (`src/rtcm3.c:381`) and 1010 the same (`src/rtcm3.c:686`).
    #[test]
    fn l1_only_messages_store_the_l1_code_bit() {
        for (field, code) in [(0, Code::L1C), (1, Code::L1P)] {
            let gps = L1 {
                code: field,
                ..SAT5
            };
            let frame = message(&GPS, TYPE_1002, 515_220_000, (0, 1), &[(gps, None)]);
            let epoch = epoch_of(&mut gps_decoder(), &frame);
            assert_eq!(epoch.satellites[0].signals[0].code, code);
            let glo = L1 {
                code: field,
                ..GLO3
            };
            let frame = message(&GLONASS, TYPE_1010, 7_600_000, (0, 1), &[(glo, None)]);
            let mut decoder = Rtcm3Decoder::new();
            decoder.set_time(
                Time::from_calendar(CalendarFields::from_raw([
                    2009.0, 12.0, 18.0, 23.0, 7.0, 0.0,
                ]))
                .unwrap(),
            );
            let epoch = epoch_of(&mut decoder, &frame);
            assert_eq!(epoch.satellites[0].signals[0].code, code);
        }
    }

    /// Message 1010 (`src/rtcm3.c:650-689`): the L1 fields only, no flag. The first channel
    /// stays in the table (`src/rtcm3.c:670-672`); a channel above 6 has no frequency in C
    /// (`code2freq_GLO`, `src/rtkcmn.c:629`), so the phase is 0 and the value is `None`,
    /// while the pseudorange stays. The slot number 28 is not a GLONASS satellite.
    #[test]
    fn type_1010_keeps_the_first_channel_and_drops_a_phase_without_frequency() {
        let high = L1 { fcn: 20, ..GLO3 };
        let frame = message(&GLONASS, TYPE_1010, 7_600_000, (0, 2), &[(high, None)]);
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(
            Time::from_calendar(CalendarFields::from_raw([
                2009.0, 12.0, 18.0, 23.0, 7.0, 0.0,
            ]))
            .unwrap(),
        );
        let epoch = epoch_of(&mut decoder, &frame);
        let signal = &epoch.satellites[0].signals[0];
        assert_eq!(epoch.satellites[0].signals.len(), 1);
        assert!(signal.pseudorange.is_some());
        assert_eq!(signal.phase, None);
        assert_eq!(
            decoder.glonass_channel(Satellite::new(System::Glonass, 3).unwrap()),
            Some(13)
        );
        assert!(!decoder.obs_complete);
        let later = message(&GLONASS, TYPE_1010, 7_601_000, (0, 1), &[(GLO3, None)]);
        decoder.decode_frame(&later).unwrap();
        assert_eq!(
            decoder.glonass_channel(Satellite::new(System::Glonass, 3).unwrap()),
            Some(13)
        );
        let none = L1 { prn: 28, ..GLO3 };
        let frame = message(&GLONASS, TYPE_1010, 7_602_000, (0, 1), &[(none, None)]);
        // the satellite is skipped before the new time is seen, so the epoch keeps the
        // record of the message before (`src/rtcm3.c:666-669` and `673-674`)
        let epoch = epoch_of(&mut decoder, &frame);
        assert_eq!(epoch.satellites.len(), 1);
        assert_eq!(epoch.time.to_calendar().into_array()[5], 56.0);
    }

    /// The satellites of an epoch from several messages: the first message has the flag
    /// "more follow" and gives no data, the last gives the epoch with both satellites.
    /// The next message of a later time starts a new epoch (a finished epoch is cleared by
    /// the header, `src/rtcm3.c:307`).
    #[test]
    fn epoch_collects_messages_until_the_sync_flag_is_0() {
        let sat7 = L1 { prn: 7, ..SAT5 };
        let mut decoder = gps_decoder();
        let first = message(
            &GPS,
            TYPE_1004,
            515_220_000,
            (1, 1),
            &[(SAT5, Some(SAT5_L2))],
        );
        assert_eq!(decoder.decode_frame(&first).unwrap(), Rtcm3Output::NoData);
        assert!(!decoder.obs_complete);
        let last = message(
            &GPS,
            TYPE_1004,
            515_220_000,
            (0, 1),
            &[(sat7, Some(SAT5_L2))],
        );
        let epoch = epoch_of(&mut decoder, &last);
        let prns: Vec<u8> = epoch.satellites.iter().map(|s| s.satellite.prn()).collect();
        assert_eq!(prns, [5, 7]);
        let next = message(
            &GPS,
            TYPE_1004,
            515_221_000,
            (0, 1),
            &[(sat7, Some(SAT5_L2))],
        );
        let epoch = epoch_of(&mut decoder, &next);
        assert_eq!(epoch.satellites.len(), 1);
        assert_eq!(epoch.time.to_gps_week(), (1562, 515_221.0));
    }

    /// 1002 does not set the flag of a complete epoch (`src/rtcm3.c:344-384`), so the
    /// records of the old epoch go when a satellite of a new time comes (`369-370`), and a
    /// satellite that is seen twice at one time keeps one record.
    #[test]
    fn type_1002_epochs_are_separated_by_the_time() {
        let sat7 = L1 { prn: 7, ..SAT5 };
        let mut decoder = gps_decoder();
        let a = message(&GPS, TYPE_1002, 515_220_000, (0, 1), &[(SAT5, None)]);
        assert_eq!(epoch_of(&mut decoder, &a).satellites.len(), 1);
        let b = message(
            &GPS,
            TYPE_1002,
            515_220_000,
            (0, 2),
            &[(SAT5, None), (sat7, None)],
        );
        assert_eq!(epoch_of(&mut decoder, &b).satellites.len(), 2);
        let c = message(&GPS, TYPE_1002, 515_221_000, (0, 1), &[(sat7, None)]);
        let epoch = epoch_of(&mut decoder, &c);
        assert_eq!(epoch.satellites.len(), 1);
        assert_eq!(epoch.time.to_gps_week(), (1562, 515_221.0));
    }

    /// The count says 3 satellites, the message holds 2: the loop ends at the end of the
    /// message with no error (`i+125<=rtcm->len*8`, `src/rtcm3.c:403`).
    #[test]
    fn missing_satellites_end_the_loop_without_an_error() {
        let sat7 = L1 { prn: 7, ..SAT5 };
        let sats = [(SAT5, Some(SAT5_L2)), (sat7, Some(SAT5_L2))];
        let frame = message(&GPS, TYPE_1004, 515_220_000, (0, 3), &sats);
        let epoch = epoch_of(&mut gps_decoder(), &frame);
        assert_eq!(epoch.satellites.len(), 2);
    }

    /// The lock time of the next epoch is smaller (40 then 10): LLI 1 (`lossoflock`). The
    /// L1 phase of 400000 * 0.0005 m is 1051.0070937 cycles and of -400000 it is
    /// -1051.0070937; that jump is more than 750 cycles, so `adjcp` adds 1500 and the phase
    /// is 1500 - 1051.0070937 = 448.9929063 cycles. The phase is the pseudorange of
    /// `SAT5` (21005472.06 m, 110384500.7093714 cycles) plus that value (decimal
    /// arithmetic outside this code): 110385551.7164651 and 110384949.7022777.
    #[test]
    fn lock_time_and_phase_rollover_follow_the_earlier_epochs() {
        let mut decoder = gps_decoder();
        let first = L1 {
            ppr: 400_000,
            ..SAT5
        };
        let a = message(&GPS, TYPE_1002, 515_220_000, (0, 1), &[(first, None)]);
        let signal = epoch_of(&mut decoder, &a).satellites[0].signals[0].clone();
        assert!((signal.phase.unwrap() - 110_385_551.716_465_13).abs() < 1e-6);
        assert_eq!(signal.lli, 0);
        let second = L1 {
            ppr: -400_000,
            lock: 10,
            ..SAT5
        };
        let b = message(&GPS, TYPE_1002, 515_221_000, (0, 1), &[(second, None)]);
        let signal = epoch_of(&mut decoder, &b).satellites[0].signals[0].clone();
        assert!((signal.phase.unwrap() - 110_384_949.702_277_7).abs() < 1e-6);
        assert_eq!(signal.lli, 1);
    }

    /// A frame with a good CRC and a payload of 1 byte whose number, read from the bits
    /// that run into the CRC as C does (`src/rtcm3.c:2729`), is 1004. The payload byte is
    /// 0x3E and the CRC starts with the nibble 0xC, so the 12 bits are 0x3EC = 1004. The 6
    /// reserved bits are 001101, which C does not read (`src/rtcm.c:291`); with them the CRC
    /// is 0xC8AF49 (CRC-24Q of `D3 34 01 3E`, computed outside this code).
    const SHORT_1004: [u8; 7] = [0xD3, 0x34, 0x01, 0x3E, 0xC8, 0xAF, 0x49];

    /// The decoder output of a byte stream.
    fn outputs(bytes: &[u8]) -> Vec<Rtcm3Output> {
        let mut reader = crate::rtcm3::Rtcm3Reader::new();
        let mut decoder = gps_decoder();
        reader.push(bytes);
        let mut out = Vec::new();
        while let Some(frame) = reader.next_frame() {
            out.push(decoder.decode_frame(&frame).unwrap());
        }
        out
    }

    /// A short frame that C reads as 1004 clears a finished epoch before its length check
    /// (`src/rtcm3.c:307`). The reader drops the frame, so the decoder keeps the finished
    /// epoch until the next observation message, whose header clears it the same way: the
    /// outputs equal those of the stream without the short frame.
    #[test]
    fn short_frame_with_a_1004_number_changes_no_output() {
        let sat7 = L1 { prn: 7, ..SAT5 };
        let epoch1 = message(
            &GPS,
            TYPE_1004,
            515_220_000,
            (0, 1),
            &[(SAT5, Some(SAT5_L2))],
        );
        let epoch2 = message(
            &GPS,
            TYPE_1004,
            515_221_000,
            (0, 1),
            &[(sat7, Some(SAT5_L2))],
        );
        let mut plain = epoch1.to_bytes();
        plain.extend(epoch2.to_bytes());
        let mut with_short = epoch1.to_bytes();
        with_short.extend(SHORT_1004);
        with_short.extend(epoch2.to_bytes());
        let expected = outputs(&plain);
        assert_eq!(expected.len(), 2);
        assert!(matches!(expected[0], Rtcm3Output::Epoch(_)));
        assert_eq!(outputs(&with_short), expected);
        let mut reader = crate::rtcm3::Rtcm3Reader::new();
        reader.push(&SHORT_1004);
        assert!(reader.next_frame().is_none());
        assert_eq!(reader.stats().short_frames, 1);
    }
}
