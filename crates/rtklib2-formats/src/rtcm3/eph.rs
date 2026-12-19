// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The broadcast ephemerides of RTCM 3: the types 1019 (GPS), 1020 (GLONASS), 1042
//! (BeiDou), 1044 (QZSS), 1045 (Galileo F/NAV) and 1046 (Galileo I/NAV).
//!
//! The decoders port `decode_type1019` (`src/rtcm3.c:808-882`), `decode_type1020`
//! (884-961), `decode_type1042` (1461-1533), `decode_type1044` (1227-1299),
//! `decode_type1045` (1301-1378) and `decode_type1046` (1380-1459). A decoded record is a
//! [`NavEvent`] in [`Rtcm3Output::Navigation`], as C returns 2. The decoder keeps the last
//! record of each satellite, as C keeps `nav.eph` and `nav.geph` (the Galileo F/NAV records
//! in their own table, `nav.eph[sat-1+MAXSAT]`). A record that equals the stored one in the
//! fields that C compares gives [`Rtcm3Output::NoData`], as C returns 0 (`src/rtcm3.c:876`,
//! `954-955`, `1292-1293`, `1372`, `1453`, `1525-1527`). The receiver options of
//! [`Rtcm3Options`](super::Rtcm3Options) change this: `all_ephemerides` (C `-EPHALL`)
//! skips the test, so every frame gives a record that replaces the stored one;
//! `galileo_inav_only` (`-GALINAV`) makes 1045 give no data and `galileo_fnav_only`
//! (`-GALFNAV`) makes 1046 give no data, before any other check.
//!
//! Two fields of a frame do not reach the record. In 1020 the day number `NT` is skipped:
//! the record has no field for it, as C `geph_t` has none (`src/rtklib.h:679-693`; KD-RE6).
//! In 1042 the field AODE is read over (`src/rtcm3.c:1473`), and `iode` is made from the
//! time of clock (`src/rtcm3.c:1515`), as in C.
//!
//! The field `ttr` of a record is the time of the decoder at the frame, as C sets
//! `eph.ttr=rtcm->time` (`src/rtcm3.c:873`, `1288`, `1366`, `1447`, `1522`). These decoders
//! only read that time. C writes it here only from the clock of the computer, when it has
//! none (`867`, `941`, `1282`, `1360`, `1441`, `1516`; KD-RC5 of [`Rtcm3Decoder`]).
//!
//! Known differences from C:
//!
//! - Known difference KD-RE1: the 10-bit GPS week of 1019 is completed from the time of the
//!   decoder, with the rule of C `adjgpsweek` (`src/rtkcmn.c:2029-2035`), not from the clock
//!   of the computer (`src/rtkcmn.c:2032`; call at `src/rtcm3.c:866`).
//! - Known difference KD-RE2: the 13-bit BeiDou week of 1042 is completed from the time of
//!   the decoder, with the rule of C `adjbdtweek` (`src/rtcm3.c:211-217`), not from the
//!   clock of the computer (call at `src/rtcm3.c:1514`).
//! - Known difference KD-RE3: the 10-bit week of 1044 is completed as for 1019 (C takes the
//!   clock of the computer, `src/rtcm3.c:1281`).
//! - Known difference KD-RE5: the GLONASS table starts empty, so the first 1020 record of a
//!   slot is always new. C starts each slot with `toe` 0 (1970-01-01 00:00:00) and the
//!   health 0 (`geph0={0,-1}`, `src/rtcm.c:128-129`), so it drops a first record with the
//!   health 0 whose `toe` is less than 1 s from that time. Only a time of the decoder near
//!   1970-01-01 gives such a `toe`.
//! - Known difference KD-RE6: in 1020 the 2 bits `M` (bits 7 and 8 of `flags`) are read from
//!   their own field, after the 11 bits of the day number `NT`, in the field order of RTCM
//!   10403 (`FT`, `NT`, `M`), the order that the C encoder also writes
//!   (`src/rtcm3e.c:967-969`). C reads the 2 bits right after `FT` (`src/rtcm3.c:924`): the
//!   top bits of `NT`, so its `M` is `NT` divided by 512 (0, 1 or 2). The status flags of a
//!   GLONASS record in a RINEX 3.05 or later navigation file and the `M` of a 1020 frame
//!   written from a decoded record show the difference.
//! - A message that needs the time gives [`Error::Rtcm3`] when the decoder has none (see
//!   [`Rtcm3Decoder`]).
//!
//! A 1019 record with a PRN of 40 or more is an SBAS satellite (PRN + 80), as in C
//! (`src/rtcm3.c:851-852`).
//!
//! The code uses `core` and `alloc` only. The decoders multiply integers by constants, so
//! `libm` has no effect.

use super::decoder::{Rtcm3Decoder, Rtcm3Output, time_error};
use super::frame::{BODY_POS, Rtcm3Frame, length_error};
use crate::Error;
use crate::navmsg::NavEvent;
use crate::navmsg::bits::{
    Cursor, P2_5, P2_6, P2_11, P2_19, P2_20, P2_29, P2_30, P2_31, P2_32, P2_33, P2_34, P2_40,
    P2_43, P2_46, P2_50, P2_55, P2_59, P2_66_RTCM3, SC2RAD,
};
use crate::navmsg::galileo_inav::{GST_WEEK_OFFSET, inav_health};
use crate::navmsg::gps_lnav::full_week;
use alloc::collections::BTreeMap;
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris, GroupDelay};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

/// Message numbers of the ephemeris messages.
pub(super) const TYPE_1019: u16 = 1019;
pub(super) const TYPE_1020: u16 = 1020;
pub(super) const TYPE_1042: u16 = 1042;
pub(super) const TYPE_1044: u16 = 1044;
pub(super) const TYPE_1045: u16 = 1045;
pub(super) const TYPE_1046: u16 = 1046;

/// Draft number of the BeiDou ephemeris message: C decodes it as a 1042
/// (`src/rtcm3.c:2778`).
pub(super) const TYPE_1042_DRAFT: u16 = 63;

/// Half a week (s) (`302400.0`, `src/rtcm3.c:869-870`).
const HALF_WEEK: f64 = 302_400.0;

/// Two records have the same `toe` when they differ by less than this (s) (`<1.0`,
/// `src/rtcm3.c:954`, `1525`).
const SAME_TOE_S: f64 = 1.0;

/// The reason of an error for a satellite number that does not exist
/// (`satno` gives 0, `src/rtcm3.c:862`, `927`, `1277`, `1352`, `1433`, `1510`).
const REASON_SATELLITE: &str = "satellite number error";

/// The IODE and IODC of a slot of the C table that holds no record yet: `eph0={0,-1,-1}`
/// (`src/rtcm.c:70`, `120`). No message has the IODE or IODC -1, so a first record is new.
const NO_IOD: i32 = -1;

/// Bits of a 1019 body after the number: the smallest size (`i+476<=rtcm->len*8`,
/// `src/rtcm3.c:815`).
pub(super) const BODY_1019_BITS: usize = 476;

/// First PRN of 1019 that is an SBAS satellite (`prn>=40`, `src/rtcm3.c:851-852`), and the
/// number that C adds (`prn+=80`).
const SBAS_FIRST_PRN_1019: u32 = 40;
const SBAS_PRN_OFFSET_1019: u32 = 80;

/// Bits of a 1044 body after the number (`i+473<=rtcm->len*8`, `src/rtcm3.c:1234`).
pub(super) const BODY_1044_BITS: usize = 473;

/// Number that C adds to the 4-bit PRN of 1044 (`getbitu(...)+192`, `src/rtcm3.c:1235`).
pub(super) const QZSS_PRN_OFFSET: u32 = 192;

/// Bits of a 1045 body after the number (`i+484<=rtcm->len*8`, `src/rtcm3.c:1310`).
pub(super) const BODY_1045_BITS: usize = 484;

/// Bits of a 1046 body after the number (`i+492<=rtcm->len*8`, `src/rtcm3.c:1389`).
pub(super) const BODY_1046_BITS: usize = 492;

/// Unit of `toc` and `toes` of the Galileo messages in s (`*60.0`, `src/rtcm3.c:1316`).
pub(super) const TIME_UNIT_60: f64 = 60.0;

/// The data sources of a 1045 record: F/NAV and the clock for E5a/E1 (`(1<<1)+(1<<8)`,
/// `src/rtcm3.c:1369`).
pub(super) const FNAV_CODE: i32 = (1 << 1) + (1 << 8);

/// The data sources of a 1046 record: I/NAV, E1 and E5b (`(1<<0)+(1<<2)+(1<<9)`,
/// `src/rtcm3.c:1450`).
const INAV_CODE: i32 = (1 << 0) + (1 << 2) + (1 << 9);

/// Bits of a 1042 body after the number (`i+499<=rtcm->len*8`, `src/rtcm3.c:1468`).
pub(super) const BODY_1042_BITS: usize = 499;

/// Unit of `toc` and `toes` of 1042 in s (`*8.0`, `src/rtcm3.c:1474`).
pub(super) const TIME_UNIT_8: f64 = 8.0;

/// Unit of the group delays of 1042 in s (`*1E-10`, `src/rtcm3.c:1494-1495`).
pub(super) const TGD_UNIT_1042: f64 = 1E-10;

/// Bits of the AODE field of 1042 that C skips (`i+= 5`, `src/rtcm3.c:1473`).
const AODE_BITS: usize = 5;

/// The IODE of a BeiDou record is `toc` in units of this many seconds, modulo `IODE_MODULO`
/// (`((int)(toc/720.0))%240`, `src/rtcm3.c:1515`).
const IODE_UNIT_S: f64 = 720.0;
const IODE_MODULO: i32 = 240;

/// The BeiDou week number field has 13 bits: C completes it in steps of 8192 weeks and adds
/// 4095 first to round (`src/rtcm3.c:216`); it takes the week 1 for a time before
/// 2006-01-01 (`src/rtcm3.c:215`).
pub(super) const BDT_WEEK_MODULO: i64 = 8192;
const BDT_WEEK_ROUND: i64 = 4095;
const BDT_WEEK_MIN: i64 = 1;

/// Bits of a 1020 body after the number (`i+348 > rtcm->len*8` is an error,
/// `src/rtcm3.c:891`).
pub(super) const BODY_1020_BITS: usize = 348;

/// Bits of the day number `NT` of 1020, between `FT` and `M` (RTCM 10403 DF129;
/// `setbitu(...,11,NT)` of the C encoder, `src/rtcm3e.c:968`).
const NT_BITS: usize = 11;

/// Metres in a kilometre: the GLONASS position, velocity and acceleration fields are in km,
/// km/s and km/s^2 (`*1E3`, `src/rtcm3.c:906-914`).
pub(super) const KM_TO_M: f64 = 1E3;

/// Seconds of a half minute: the field `tk_s` of 1020 is 0 or 1 half minute
/// (`getbitu(...)*30.0`, `src/rtcm3.c:902`).
pub(super) const TK_SECONDS_UNIT: f64 = 30.0;

/// Seconds of an hour and of a minute (`tk_h*3600.0+tk_m*60.0`, `src/rtcm3.c:944`).
pub(super) const HOUR_S: f64 = 3600.0;
pub(super) const MINUTE_S: f64 = 60.0;

/// Unit of the time of ephemeris `tb` in s: 15 minutes (`tb*900.0`, `src/rtcm3.c:948`).
pub(super) const TB_UNIT_S: f64 = 900.0;

/// Seconds that GLONASS time is ahead of UTC: 3 hours (`10800.0`, `src/rtcm3.c:944`, `948`).
pub(super) const GLONASS_AHEAD_UTC_S: f64 = 10_800.0;

/// Seconds of a day and of half a day (`86400.0`, `43200.0`, `src/rtcm3.c:943-950`).
pub(super) const DAY_S: f64 = 86_400.0;
const HALF_DAY_S: f64 = 43_200.0;

/// The IODE of a GLONASS record is the 7 low bits of `tb` (`tb&0x7F`, `src/rtcm3.c:940`).
const TB_MASK: u32 = 0x7F;

/// The frequency channel of 1020 is the field minus 7 (`getbitu(...)-7`, `src/rtcm3.c:896`).
pub(super) const CHANNEL_OFFSET: i32 = 7;

/// Fit interval of 1044 in hours for the fit flag 0 and 1 (`getbitu(...)?4:2`,
/// `src/rtcm3.c:1263`).
pub(super) const FIT_1044_H: [f64; 2] = [2.0, 4.0];

/// The L2 P data flag of a QZSS record (`eph.flag=1`, `src/rtcm3.c:1290`).
const QZSS_FLAG: i32 = 1;

/// Fit interval of 1019 in hours for the fit flag 0 and 1 (`getbitu(...)?6:4`,
/// `src/rtcm3.c:845`).
pub(super) const FIT_1019_H: [f64; 2] = [4.0, 6.0];

/// Unit of `toc` and `toes` of 1019 and 1044 in s (`*16.0`, `src/rtcm3.c:822`, `834`).
pub(super) const TIME_UNIT_16: f64 = 16.0;

/// The last record of each satellite that the decoder has decoded: C `nav.eph` and
/// `nav.geph`, which the "unchanged" tests read.
#[derive(Clone, Debug, Default)]
pub(super) struct EphemerisTables {
    /// C `nav.eph[sat-1]`.
    kepler: BTreeMap<Satellite, Ephemeris>,
    /// C `nav.eph[sat-1+MAXSAT]`: the Galileo F/NAV records.
    fnav: BTreeMap<Satellite, Ephemeris>,
    /// C `nav.geph[prn-1]`, by the slot number.
    glonass: BTreeMap<u8, GlonassEphemeris>,
}

impl EphemerisTables {
    /// Stores a Kepler record in its table, the F/NAV one for `fnav` (C
    /// `nav.eph[sat-1+MAXSAT*set]`).
    pub(super) fn put_kepler(&mut self, eph: Ephemeris, fnav: bool) {
        let table = if fnav {
            &mut self.fnav
        } else {
            &mut self.kepler
        };
        table.insert(eph.satellite, eph);
    }

    /// The stored Kepler record of `satellite`, from the F/NAV table for `fnav`.
    pub(super) fn kepler_of(&self, satellite: Satellite, fnav: bool) -> Option<&Ephemeris> {
        let table = if fnav { &self.fnav } else { &self.kepler };
        table.get(&satellite)
    }

    /// Stores a GLONASS record in the slot of its satellite (C `nav.geph[prn-1]`).
    pub(super) fn put_glonass(&mut self, eph: GlonassEphemeris) {
        self.glonass.insert(eph.satellite.prn(), eph);
    }

    /// The stored GLONASS record of `satellite`: C gives no frame when the slot holds
    /// another satellite (`geph->sat!=rtcm->ephsat`, `src/rtcm3e.c:899`).
    pub(super) fn glonass_of(&self, satellite: Satellite) -> Option<&GlonassEphemeris> {
        self.glonass
            .get(&satellite.prn())
            .filter(|stored| stored.satellite == satellite)
    }
}

/// Reads the fields of a message at their C bit positions; a field that is not inside the
/// frame is a length error.
struct Fields<'a> {
    cursor: Cursor<'a>,
    number: u16,
}

impl<'a> Fields<'a> {
    /// A reader at the first field after the message number.
    fn new(frame: &'a Rtcm3Frame) -> Fields<'a> {
        Fields {
            cursor: Cursor::at(frame.buff(), BODY_POS),
            number: frame.number(),
        }
    }

    /// `getbitu` of `len` bits.
    fn unsigned(&mut self, len: usize) -> Result<u32, Error> {
        self.cursor
            .unsigned(len)
            .ok_or_else(|| length_error(self.number))
    }

    /// `getbitu` of `len` bits as a number.
    fn real(&mut self, len: usize) -> Result<f64, Error> {
        self.unsigned(len).map(f64::from)
    }

    /// `getbitg` of `len` bits: sign and magnitude.
    fn sign_magnitude(&mut self, len: usize) -> Result<f64, Error> {
        self.cursor
            .sign_magnitude(len)
            .ok_or_else(|| length_error(self.number))
    }

    /// Skips `len` bits.
    fn skip(&mut self, len: usize) {
        self.cursor.skip(len);
    }

    /// `getbits` of `len` bits as a number.
    fn signed(&mut self, len: usize) -> Result<f64, Error> {
        self.cursor
            .signed(len)
            .map(f64::from)
            .ok_or_else(|| length_error(self.number))
    }
}

/// The length error of a frame that has fewer than `body` bits after the number.
fn check_length(frame: &Rtcm3Frame, body: usize) -> Result<(), Error> {
    if BODY_POS + body <= frame.bit_len() {
        Ok(())
    } else {
        Err(length_error(frame.number()))
    }
}

/// C `satno` for a number read from a message.
fn satellite(system: System, prn: u32, number: u16) -> Result<Satellite, Error> {
    u8::try_from(prn)
        .ok()
        .and_then(|prn| Satellite::new(system, prn).ok())
        .ok_or(Error::Rtcm3 {
            number,
            reason: REASON_SATELLITE,
        })
}

/// A record with the values that C leaves 0 in `eph={0}`.
fn blank(satellite: Satellite, times: [Time; 3], group_delay: GroupDelay) -> Ephemeris {
    let [toe, toc, ttr] = times;
    Ephemeris {
        satellite,
        iode: 0,
        iodc: 0,
        sva: 0,
        svh: 0,
        week: 0,
        code: 0,
        flag: 0,
        toe,
        toc,
        ttr,
        a: 0.0,
        e: 0.0,
        i0: 0.0,
        omg0: 0.0,
        omg: 0.0,
        m0: 0.0,
        deln: 0.0,
        omgd: 0.0,
        idot: 0.0,
        crc: 0.0,
        crs: 0.0,
        cuc: 0.0,
        cus: 0.0,
        cic: 0.0,
        cis: 0.0,
        toes: 0.0,
        fit: 0.0,
        f0: 0.0,
        f1: 0.0,
        f2: 0.0,
        group_delay,
    }
}

/// The week of a record whose `toe` is `tt` s after the time of the decoder: `week` plus 1
/// when `tt` is below minus half a week, `week` minus 1 when it is half a week or more (C
/// `src/rtcm3.c:869-870`, `1284-1285`, `1362-1363`, `1443-1444`, `1518-1519`).
fn moved_week(week: i32, tt: f64) -> i32 {
    if tt < -HALF_WEEK {
        week + 1
    } else if tt >= HALF_WEEK {
        week - 1
    } else {
        week
    }
}

impl Rtcm3Decoder {
    /// The week of a GPS-like record whose week is `week` and whose time of ephemeris in
    /// the week is `toes` (s), moved by `moved_week` to the time of the decoder
    /// (`src/rtcm3.c:868-870`).
    fn week_near_time(&mut self, week: i32, toes: f64, number: u16) -> Result<i32, Error> {
        let time = self.time_for(number)?;
        let toe = Time::from_gps_week(week, toes).map_err(|_| time_error(number))?;
        Ok(moved_week(week, toe - time))
    }

    /// The table of Kepler records: the Galileo F/NAV records have their own.
    fn table(&self, fnav: bool) -> &BTreeMap<Satellite, Ephemeris> {
        if fnav {
            &self.ephemerides.fnav
        } else {
            &self.ephemerides.kepler
        }
    }

    /// Stores a Kepler record and makes the output: C returns 2.
    fn store_kepler(&mut self, eph: Ephemeris, fnav: bool) -> Rtcm3Output {
        let table = if fnav {
            &mut self.ephemerides.fnav
        } else {
            &mut self.ephemerides.kepler
        };
        table.insert(eph.satellite, eph.clone());
        Rtcm3Output::Navigation(NavEvent::Ephemeris(eph))
    }

    /// The `iode` of the stored record of `satellite`, `NO_IOD` when there is none.
    fn stored_iode(&self, satellite: Satellite, fnav: bool) -> i32 {
        self.table(fnav)
            .get(&satellite)
            .map_or(NO_IOD, |eph| eph.iode)
    }

    /// Decodes a 1019 message: C `decode_type1019` (`src/rtcm3.c:808-882`).
    pub(super) fn decode_1019(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        check_length(frame, BODY_1019_BITS)?;
        let number = frame.number();
        let mut f = Fields::new(frame);
        let mut prn = f.unsigned(6)?;
        let week = f.unsigned(10)?;
        let sva = f.unsigned(4)?;
        let code = f.unsigned(2)?;
        let idot = f.signed(14)? * P2_43 * SC2RAD;
        let iode = f.unsigned(8)?;
        let toc = f.real(16)? * TIME_UNIT_16;
        let f2 = f.signed(8)? * P2_55;
        let f1 = f.signed(16)? * P2_43;
        let f0 = f.signed(22)? * P2_31;
        let iodc = f.unsigned(10)?;
        let crs = f.signed(16)? * P2_5;
        let deln = f.signed(16)? * P2_43 * SC2RAD;
        let m0 = f.signed(32)? * P2_31 * SC2RAD;
        let cuc = f.signed(16)? * P2_29;
        let e = f.real(32)? * P2_33;
        let cus = f.signed(16)? * P2_29;
        let sqrt_a = f.real(32)? * P2_19;
        let toes = f.real(16)? * TIME_UNIT_16;
        let cic = f.signed(16)? * P2_29;
        let omg0 = f.signed(32)? * P2_31 * SC2RAD;
        let cis = f.signed(16)? * P2_29;
        let i0 = f.signed(32)? * P2_31 * SC2RAD;
        let crc = f.signed(16)? * P2_5;
        let omg = f.signed(32)? * P2_31 * SC2RAD;
        let omgd = f.signed(24)? * P2_43 * SC2RAD;
        let tgd = f.signed(8)? * P2_31;
        let svh = f.unsigned(6)?;
        let flag = f.unsigned(1)?;
        let fit = FIT_1019_H[f.unsigned(1)? as usize];
        let mut system = System::Gps;
        if prn >= SBAS_FIRST_PRN_1019 {
            system = System::Sbas;
            prn += SBAS_PRN_OFFSET_1019;
        }
        let satellite = satellite(system, prn, number)?;
        // The 10-bit week is completed from the time, then moved by half a week rules.
        let time = self.time_for(number)?;
        let week = i32::try_from(full_week(week, time)).map_err(|_| time_error(number))?;
        let week = self.week_near_time(week, toes, number)?;
        let toe = Time::from_gps_week(week, toes).map_err(|_| time_error(number))?;
        let toc = Time::from_gps_week(week, toc).map_err(|_| time_error(number))?;
        let a = sqrt_a * sqrt_a;
        let eph = Ephemeris {
            iode: iode as i32,
            iodc: iodc as i32,
            sva: sva as u8,
            svh,
            week,
            code: code as i32,
            flag: flag as i32,
            a,
            e,
            i0,
            omg0,
            omg,
            m0,
            deln,
            omgd,
            idot,
            crc,
            crs,
            cuc,
            cus,
            cic,
            cis,
            toes,
            fit,
            f0,
            f1,
            f2,
            ..blank(satellite, [toe, toc, time], GroupDelay::Tgd(tgd))
        };
        // unchanged (`src/rtcm3.c:875-876`; `-EPHALL` skips the test)
        if !self.options.all_ephemerides && eph.iode == self.stored_iode(satellite, false) {
            return Ok(Rtcm3Output::NoData);
        }
        Ok(self.store_kepler(eph, false))
    }

    /// Decodes a 1044 message: C `decode_type1044` (`src/rtcm3.c:1227-1299`).
    pub(super) fn decode_1044(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        check_length(frame, BODY_1044_BITS)?;
        let number = frame.number();
        let mut f = Fields::new(frame);
        let prn = f.unsigned(4)? + QZSS_PRN_OFFSET;
        let toc = f.real(16)? * TIME_UNIT_16;
        let f2 = f.signed(8)? * P2_55;
        let f1 = f.signed(16)? * P2_43;
        let f0 = f.signed(22)? * P2_31;
        let iode = f.unsigned(8)?;
        let crs = f.signed(16)? * P2_5;
        let deln = f.signed(16)? * P2_43 * SC2RAD;
        let m0 = f.signed(32)? * P2_31 * SC2RAD;
        let cuc = f.signed(16)? * P2_29;
        let e = f.real(32)? * P2_33;
        let cus = f.signed(16)? * P2_29;
        let sqrt_a = f.real(32)? * P2_19;
        let toes = f.real(16)? * TIME_UNIT_16;
        let cic = f.signed(16)? * P2_29;
        let omg0 = f.signed(32)? * P2_31 * SC2RAD;
        let cis = f.signed(16)? * P2_29;
        let i0 = f.signed(32)? * P2_31 * SC2RAD;
        let crc = f.signed(16)? * P2_5;
        let omg = f.signed(32)? * P2_31 * SC2RAD;
        let omgd = f.signed(24)? * P2_43 * SC2RAD;
        let idot = f.signed(14)? * P2_43 * SC2RAD;
        let code = f.unsigned(2)?;
        let week = f.unsigned(10)?;
        let sva = f.unsigned(4)?;
        let svh = f.unsigned(6)?;
        let tgd = f.signed(8)? * P2_31;
        let iodc = f.unsigned(10)?;
        let fit = FIT_1044_H[f.unsigned(1)? as usize];
        let satellite = satellite(System::Qzss, prn, number)?;
        let time = self.time_for(number)?;
        let week = i32::try_from(full_week(week, time)).map_err(|_| time_error(number))?;
        let week = self.week_near_time(week, toes, number)?;
        let toe = Time::from_gps_week(week, toes).map_err(|_| time_error(number))?;
        let toc = Time::from_gps_week(week, toc).map_err(|_| time_error(number))?;
        let eph = Ephemeris {
            iode: iode as i32,
            iodc: iodc as i32,
            sva: sva as u8,
            svh,
            week,
            code: code as i32,
            flag: QZSS_FLAG,
            a: sqrt_a * sqrt_a,
            e,
            i0,
            omg0,
            omg,
            m0,
            deln,
            omgd,
            idot,
            crc,
            crs,
            cuc,
            cus,
            cic,
            cis,
            toes,
            fit,
            f0,
            f1,
            f2,
            ..blank(satellite, [toe, toc, time], GroupDelay::Tgd(tgd))
        };
        // unchanged (`src/rtcm3.c:1291-1293`; `-EPHALL` skips the test)
        let unchanged = !self.options.all_ephemerides
            && self
                .table(false)
                .get(&satellite)
                .map_or((NO_IOD, NO_IOD), |stored| (stored.iode, stored.iodc))
                == (eph.iode, eph.iodc);
        if unchanged {
            return Ok(Rtcm3Output::NoData);
        }
        Ok(self.store_kepler(eph, false))
    }

    /// Decodes a 1045 message: C `decode_type1045` (`src/rtcm3.c:1301-1378`). With the
    /// option `-GALINAV` the message gives no data at once, before the length check (C
    /// 1308; the second test at 1355 is never reached).
    pub(super) fn decode_1045(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        if self.options.galileo_inav_only {
            return Ok(Rtcm3Output::NoData);
        }
        self.decode_galileo(frame, true)
    }

    /// Decodes a 1046 message: C `decode_type1046` (`src/rtcm3.c:1380-1459`). With the
    /// option `-GALFNAV` the message gives no data at once, before the length check (C
    /// 1387; the second test at 1436 is never reached).
    pub(super) fn decode_1046(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        if self.options.galileo_fnav_only {
            return Ok(Rtcm3Output::NoData);
        }
        self.decode_galileo(frame, false)
    }

    /// The decoder of 1045 (`fnav`) and 1046: the fields up to the group delay are the
    /// same, the rest differs.
    fn decode_galileo(&mut self, frame: &Rtcm3Frame, fnav: bool) -> Result<Rtcm3Output, Error> {
        check_length(frame, if fnav { BODY_1045_BITS } else { BODY_1046_BITS })?;
        let number = frame.number();
        let mut f = Fields::new(frame);
        let prn = f.unsigned(6)?;
        let week = f.unsigned(12)?;
        let iode = f.unsigned(10)?;
        let sva = f.unsigned(8)?;
        let idot = f.signed(14)? * P2_43 * SC2RAD;
        let toc = f.real(14)? * TIME_UNIT_60;
        let f2 = f.signed(6)? * P2_59;
        let f1 = f.signed(21)? * P2_46;
        let f0 = f.signed(31)? * P2_34;
        let crs = f.signed(16)? * P2_5;
        let deln = f.signed(16)? * P2_43 * SC2RAD;
        let m0 = f.signed(32)? * P2_31 * SC2RAD;
        let cuc = f.signed(16)? * P2_29;
        let e = f.real(32)? * P2_33;
        let cus = f.signed(16)? * P2_29;
        let sqrt_a = f.real(32)? * P2_19;
        let toes = f.real(14)? * TIME_UNIT_60;
        let cic = f.signed(16)? * P2_29;
        let omg0 = f.signed(32)? * P2_31 * SC2RAD;
        let cis = f.signed(16)? * P2_29;
        let i0 = f.signed(32)? * P2_31 * SC2RAD;
        let crc = f.signed(16)? * P2_5;
        let omg = f.signed(32)? * P2_31 * SC2RAD;
        let omgd = f.signed(24)? * P2_43 * SC2RAD;
        let bgd_e5a = f.signed(10)? * P2_32;
        let (svh, code, bgd_e5b) = if fnav {
            // E5a health and data validity; the 7 reserved bits are not used.
            let hs = f.unsigned(2)?;
            let dvs = f.unsigned(1)?;
            (((hs << 4) + (dvs << 3)), FNAV_CODE, 0.0)
        } else {
            let bgd_e5b = f.signed(10)? * P2_32;
            let e5b_hs = f.unsigned(2)?;
            let e5b_dvs = f.unsigned(1)?;
            let e1_hs = f.unsigned(2)?;
            let e1_dvs = f.unsigned(1)?;
            (
                inav_health(e5b_hs, e5b_dvs, e1_hs, e1_dvs),
                INAV_CODE,
                bgd_e5b,
            )
        };
        let satellite = satellite(System::Galileo, prn, number)?;
        let time = self.time_for(number)?;
        let week = self.week_near_time(week as i32 + GST_WEEK_OFFSET, toes, number)?;
        let toe = Time::from_gps_week(week, toes).map_err(|_| time_error(number))?;
        let toc = Time::from_gps_week(week, toc).map_err(|_| time_error(number))?;
        let eph = Ephemeris {
            iode: iode as i32,
            iodc: iode as i32,
            sva: sva as u8,
            svh,
            week,
            code,
            a: sqrt_a * sqrt_a,
            e,
            i0,
            omg0,
            omg,
            m0,
            deln,
            omgd,
            idot,
            crc,
            crs,
            cuc,
            cus,
            cic,
            cis,
            toes,
            f0,
            f1,
            f2,
            ..blank(
                satellite,
                [toe, toc, time],
                GroupDelay::Galileo {
                    e1_e5a: bgd_e5a,
                    e1_e5b: bgd_e5b,
                },
            )
        };
        // unchanged (`src/rtcm3.c:1371-1372`, `1452-1453`; `-EPHALL` skips the test)
        if !self.options.all_ephemerides && eph.iode == self.stored_iode(satellite, fnav) {
            return Ok(Rtcm3Output::NoData);
        }
        Ok(self.store_kepler(eph, fnav))
    }

    /// The BeiDou week of `week` (13 bits) with the BeiDou week of the time of the decoder,
    /// at least 1. C: `adjbdtweek`, `src/rtcm3.c:211-217`: `week+(w-week+4095)/8192*8192`
    /// with the integer division of C (toward zero).
    fn full_beidou_week(week: u32, time: Time, number: u16) -> Result<i32, Error> {
        let w = i64::from(time.gps_to_bdt().to_bdt_week().0).max(BDT_WEEK_MIN);
        let week = i64::from(week);
        i32::try_from(week + (w - week + BDT_WEEK_ROUND) / BDT_WEEK_MODULO * BDT_WEEK_MODULO)
            .map_err(|_| time_error(number))
    }

    /// Decodes a 1042 message, or one with the draft number 63 (C `case 63`,
    /// `src/rtcm3.c:2778`): C `decode_type1042` (`src/rtcm3.c:1461-1533`). An error carries
    /// the number of the frame.
    pub(super) fn decode_1042(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        check_length(frame, BODY_1042_BITS)?;
        let number = frame.number();
        let mut f = Fields::new(frame);
        let prn = f.unsigned(6)?;
        let week = f.unsigned(13)?;
        let sva = f.unsigned(4)?;
        let idot = f.signed(14)? * P2_43 * SC2RAD;
        f.skip(AODE_BITS);
        let toc = f.real(17)? * TIME_UNIT_8;
        let f2 = f.signed(11)? * P2_66_RTCM3;
        let f1 = f.signed(22)? * P2_50;
        let f0 = f.signed(24)? * P2_33;
        let iodc = f.unsigned(5)?;
        let crs = f.signed(18)? * P2_6;
        let deln = f.signed(16)? * P2_43 * SC2RAD;
        let m0 = f.signed(32)? * P2_31 * SC2RAD;
        let cuc = f.signed(18)? * P2_31;
        let e = f.real(32)? * P2_33;
        let cus = f.signed(18)? * P2_31;
        let sqrt_a = f.real(32)? * P2_19;
        let toes = f.real(17)? * TIME_UNIT_8;
        let cic = f.signed(18)? * P2_31;
        let omg0 = f.signed(32)? * P2_31 * SC2RAD;
        let cis = f.signed(18)? * P2_31;
        let i0 = f.signed(32)? * P2_31 * SC2RAD;
        let crc = f.signed(18)? * P2_6;
        let omg = f.signed(32)? * P2_31 * SC2RAD;
        let omgd = f.signed(24)? * P2_43 * SC2RAD;
        let tgd1 = f.signed(10)? * TGD_UNIT_1042;
        let tgd2 = f.signed(10)? * TGD_UNIT_1042;
        let svh = f.unsigned(1)?;
        let satellite = satellite(System::BeiDou, prn, number)?;
        let time = self.time_for(number)?;
        let week = Rtcm3Decoder::full_beidou_week(week, time, number)?;
        let iode = ((toc / IODE_UNIT_S) as i32) % IODE_MODULO;
        let bdt_toe = |week: i32| {
            Time::from_bdt_week(week, toes)
                .map(Time::bdt_to_gps)
                .map_err(|_| time_error(number))
        };
        // moved to the time of the decoder (`src/rtcm3.c:1517-1519`)
        let week = moved_week(week, bdt_toe(week)? - time);
        let toe = bdt_toe(week)?;
        let toc = Time::from_bdt_week(week, toc)
            .map(Time::bdt_to_gps)
            .map_err(|_| time_error(number))?;
        let eph = Ephemeris {
            iode,
            iodc: iodc as i32,
            sva: sva as u8,
            svh,
            week,
            a: sqrt_a * sqrt_a,
            e,
            i0,
            omg0,
            omg,
            m0,
            deln,
            omgd,
            idot,
            crc,
            crs,
            cuc,
            cus,
            cic,
            cis,
            toes,
            f0,
            f1,
            f2,
            ..blank(
                satellite,
                [toe, toc, time],
                GroupDelay::BeiDou { tgd1, tgd2 },
            )
        };
        // unchanged (`src/rtcm3.c:1524-1527`; `-EPHALL` skips the test)
        let unchanged = !self.options.all_ephemerides
            && self.table(false).get(&satellite).is_some_and(|stored| {
                (stored.toe - eph.toe).abs() < SAME_TOE_S
                    && stored.iode == eph.iode
                    && stored.iodc == eph.iodc
            });
        if unchanged {
            return Ok(Rtcm3Output::NoData);
        }
        Ok(self.store_kepler(eph, false))
    }

    /// The stored GLONASS record of the slot `slot`, C `nav.geph[slot-1]`.
    pub(crate) fn glonass_ephemeris(&self, slot: u8) -> Option<&GlonassEphemeris> {
        self.ephemerides.glonass.get(&slot)
    }

    /// Decodes a 1020 message: C `decode_type1020` (`src/rtcm3.c:884-961`).
    pub(super) fn decode_1020(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        check_length(frame, BODY_1020_BITS)?;
        let number = frame.number();
        let mut f = Fields::new(frame);
        let prn = f.unsigned(6)?;
        let channel = f.unsigned(5)? as i32 - CHANNEL_OFFSET;
        let cn = f.unsigned(1)?;
        let cn_a = f.unsigned(1)?;
        let p1 = f.unsigned(2)?;
        let tk_h = f.real(5)?;
        let tk_m = f.real(6)?;
        let tk_s = f.real(1)? * TK_SECONDS_UNIT;
        let bn = f.unsigned(1)?;
        let p2 = f.unsigned(1)?;
        let tb = f.unsigned(7)?;
        let mut velocity = [0.0; 3];
        let mut position = [0.0; 3];
        let mut acceleration = [0.0; 3];
        for axis in 0..3 {
            velocity[axis] = f.sign_magnitude(24)? * P2_20 * KM_TO_M;
            position[axis] = f.sign_magnitude(27)? * P2_11 * KM_TO_M;
            acceleration[axis] = f.sign_magnitude(5)? * P2_30 * KM_TO_M;
        }
        let p3 = f.unsigned(1)?;
        let gamn = f.sign_magnitude(11)? * P2_40;
        let p = f.unsigned(2)?;
        let ln = f.unsigned(1)?;
        let taun = f.sign_magnitude(22)? * P2_30;
        let dtaun = f.sign_magnitude(5)? * P2_30;
        let age = f.unsigned(5)?;
        let p4 = f.unsigned(1)?;
        let sva = f.unsigned(4)?;
        // KD-RE6: M follows the 11 bits NT; C reads it right after FT.
        f.skip(NT_BITS);
        let m = f.unsigned(2)?;
        let satellite = satellite(System::Glonass, prn, number)?;
        let svh = (ln << 3) | (cn_a << 2) | (cn << 1) | bn;
        let flags = (m << 7) | (p4 << 6) | (p3 << 5) | (p2 << 4) | (p1 << 2) | p;
        let time = self.time_for(number)?;
        let (week, tow) = time.gps_to_utc().to_gps_week();
        let tod = tow % DAY_S;
        let tow = tow - tod;
        let day_time = |seconds: f64| -> Result<Time, Error> {
            // lt -> utc, then the nearest day to the time of the decoder
            let mut seconds = seconds - GLONASS_AHEAD_UTC_S;
            if seconds < tod - HALF_DAY_S {
                seconds += DAY_S;
            } else if seconds > tod + HALF_DAY_S {
                seconds -= DAY_S;
            }
            Time::from_gps_week(week, tow + seconds)
                .map(Time::utc_to_gps)
                .map_err(|_| time_error(number))
        };
        let tof = day_time(tk_h * HOUR_S + tk_m * MINUTE_S + tk_s)?;
        let toe = day_time(f64::from(tb) * TB_UNIT_S)?;
        let eph = GlonassEphemeris {
            satellite,
            iode: (tb & TB_MASK) as i32,
            channel,
            svh,
            sva: Some(sva as i32),
            age: age as i32,
            flags: Some(flags as i32),
            toe,
            tof,
            position,
            velocity,
            acceleration,
            taun,
            gamn,
            dtaun: Some(dtaun),
        };
        // unchanged (`src/rtcm3.c:953-955`; `-EPHALL` skips the test)
        let unchanged = !self.options.all_ephemerides
            && self
                .ephemerides
                .glonass
                .get(&satellite.prn())
                .is_some_and(|stored| {
                    (eph.toe - stored.toe).abs() < SAME_TOE_S && eph.svh == stored.svh
                });
        if unchanged {
            return Ok(Rtcm3Output::NoData);
        }
        self.ephemerides
            .glonass
            .insert(satellite.prn(), eph.clone());
        Ok(Rtcm3Output::Navigation(NavEvent::GlonassEphemeris(eph)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::decoder::REASON_NO_TIME;
    use super::super::frame::{NUMBER_BITS, REASON_LENGTH};
    use super::super::options::Rtcm3Options;
    use super::*;
    use crate::navmsg::bits::set_bitu;
    use crate::navmsg::bits::test_support::{C_P2_66_RTCM3, scaled, scaled_by, semicircles};

    /// The time of the decoder of the tests: GPS week 2000, time of week 100000 s.
    fn decoder_time() -> Time {
        Time::from_gps_week(2000, 100_000.0).unwrap()
    }

    /// A decoder with the time of the tests.
    fn decoder() -> Rtcm3Decoder {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(decoder_time());
        decoder
    }

    /// A frame of message `number` whose fields `(width, value)` follow the number. A value
    /// is cut to its width (two's complement for a negative one). The payload holds
    /// `body_bits` bits after the number, so a field list that is shorter is padded with 0.
    fn frame(number: u16, fields: &[(usize, i64)], body_bits: usize) -> Rtcm3Frame {
        let mut payload = vec![0_u8; (NUMBER_BITS + body_bits).div_ceil(8)];
        set_bitu(&mut payload, 0, NUMBER_BITS, u32::from(number)).unwrap();
        let mut pos = NUMBER_BITS;
        for &(width, value) in fields {
            let mask = (1_i64 << width) - 1;
            set_bitu(&mut payload, pos, width, (value & mask) as u32).unwrap();
            pos += width;
        }
        Rtcm3Frame::from_payload(&payload).unwrap()
    }

    /// The ephemeris of an output that must be one.
    fn kepler(output: Result<Rtcm3Output, Error>) -> Ephemeris {
        match output {
            Ok(Rtcm3Output::Navigation(NavEvent::Ephemeris(eph))) => eph,
            other => panic!("expected an ephemeris, got {other:?}"),
        }
    }

    /// The fields of a 1019 message with the widths and the values of the tests; `iode` and
    /// `prn` are the arguments.
    fn fields_1019(prn: i64, iode: i64) -> Vec<(usize, i64)> {
        vec![
            (6, prn),
            (10, 976),
            (4, 3),
            (2, 1),
            (14, -1234),
            (8, iode),
            (16, 6251),
            (8, -5),
            (16, -300),
            (22, -100_000),
            (10, 333),
            (16, -2000),
            (16, 1500),
            (32, -123_456_789),
            (16, 700),
            (32, 2_271_560_481),
            (16, -800),
            (32, 2_684_354_560),
            (16, 6250),
            (16, -900),
            (32, 987_654_321),
            (16, 1100),
            (32, 1_000_000_000),
            (16, -3000),
            (32, -2_000_000_000),
            (24, -4000),
            (8, -13),
            (6, 9),
            (1, 1),
            (1, 1),
        ]
    }

    /// 1019: every field at its C bit position, scale and rule. The week 976 of the message
    /// is week 2000 with the time of the decoder; the expected values are the raw integers
    /// times the C scale literals of the C lines (`src/rtcm3.c:816-845`).
    #[test]
    fn decodes_1019_with_the_c_scales() {
        let mut decoder = decoder();
        let eph = kepler(decoder.decode_frame(&frame(1019, &fields_1019(5, 77), BODY_1019_BITS)));
        let toe = Time::from_gps_week(2000, 100_000.0).unwrap();
        let toc = Time::from_gps_week(2000, 100_016.0).unwrap();
        let expected = Ephemeris {
            iode: 77,
            iodc: 333,
            sva: 3,
            svh: 9,
            week: 2000,
            code: 1,
            flag: 1,
            a: 5120.0 * 5120.0,
            e: scaled(2_271_560_481, -33),
            i0: semicircles(1_000_000_000, -31),
            omg0: semicircles(987_654_321, -31),
            omg: semicircles(-2_000_000_000, -31),
            m0: semicircles(-123_456_789, -31),
            deln: semicircles(1500, -43),
            omgd: semicircles(-4000, -43),
            idot: semicircles(-1234, -43),
            crc: scaled(-3000, -5),
            crs: scaled(-2000, -5),
            cuc: scaled(700, -29),
            cus: scaled(-800, -29),
            cic: scaled(-900, -29),
            cis: scaled(1100, -29),
            toes: 100_000.0,
            fit: 6.0,
            f0: scaled(-100_000, -31),
            f1: scaled(-300, -43),
            f2: scaled(-5, -55),
            ..blank(
                satellite(System::Gps, 5, 1019).unwrap(),
                [toe, toc, decoder_time()],
                GroupDelay::Tgd(scaled(-13, -31)),
            )
        };
        assert_eq!(eph, expected);
    }

    /// A record with the IODE of the stored one is not new (`src/rtcm3.c:876`); a new IODE is.
    #[test]
    fn unchanged_1019_gives_no_data() {
        let mut decoder = decoder();
        let first = frame(1019, &fields_1019(5, 77), BODY_1019_BITS);
        kepler(decoder.decode_frame(&first));
        assert!(matches!(
            decoder.decode_frame(&first),
            Ok(Rtcm3Output::NoData)
        ));
        // another satellite with the same IODE is new
        kepler(decoder.decode_frame(&frame(1019, &fields_1019(6, 77), BODY_1019_BITS)));
        let eph = kepler(decoder.decode_frame(&frame(1019, &fields_1019(5, 78), BODY_1019_BITS)));
        assert_eq!(eph.iode, 78);
    }

    /// The C table starts with the IODE and IODC -1 (`eph0={0,-1,-1}`, `src/rtcm.c:70`,
    /// `120`), so a first record with the IODE 0 is new (`src/rtcm3.c:876`, `1292-1293`,
    /// `1372`, `1453`); the same frame again gives no data.
    #[test]
    fn first_record_with_iode_zero_is_new() {
        let mut decoder = decoder();
        let mut fnav = fields_galileo(7, 0);
        fnav.extend([(2, 0), (1, 0), (7, 0)]);
        let mut inav = fields_galileo(7, 0);
        inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
        let frames = [
            frame(1019, &fields_1019(5, 0), BODY_1019_BITS),
            frame(1044, &fields_1044(1, 0, 0), BODY_1044_BITS),
            frame(1045, &fnav, BODY_1045_BITS),
            frame(1046, &inav, BODY_1046_BITS),
        ];
        for first in &frames {
            assert_eq!(kepler(decoder.decode_frame(first)).iode, 0);
            assert!(matches!(
                decoder.decode_frame(first),
                Ok(Rtcm3Output::NoData)
            ));
        }
    }

    /// A PRN of 40 or more is an SBAS satellite with the PRN plus 80 (`src/rtcm3.c:851-852`); a
    /// GPS PRN above 32 and below 40 does not exist.
    #[test]
    fn prn_of_1019_picks_the_system() {
        let mut decoder = decoder();
        let sbas = kepler(decoder.decode_frame(&frame(1019, &fields_1019(40, 1), BODY_1019_BITS)));
        assert_eq!(sbas.satellite, satellite(System::Sbas, 120, 1019).unwrap());
        let bad = decoder.decode_frame(&frame(1019, &fields_1019(33, 1), BODY_1019_BITS));
        assert!(matches!(
            bad,
            Err(Error::Rtcm3 {
                number: 1019,
                reason: REASON_SATELLITE
            })
        ));
    }

    /// A frame with fewer than 476 bits after the number is a length error; a decoder with no
    /// time gives an error.
    #[test]
    fn short_frame_and_missing_time_are_errors() {
        let mut decoder = decoder();
        let full = frame(1019, &fields_1019(5, 77), BODY_1019_BITS);
        let payload = full.payload();
        let short = Rtcm3Frame::from_payload(&payload[..payload.len() - 1]).unwrap();
        assert!(matches!(
            decoder.decode_frame(&short),
            Err(Error::Rtcm3 {
                reason: REASON_LENGTH,
                ..
            })
        ));
        assert!(matches!(
            Rtcm3Decoder::new().decode_frame(&full),
            Err(Error::Rtcm3 {
                reason: REASON_NO_TIME,
                ..
            })
        ));
    }

    /// The week moves by one when `toe` is more than half a week from the time
    /// (`src/rtcm3.c:868-870`): the time of the decoder is just after the week start, `toe`
    /// is at the end of the week before it.
    #[test]
    fn week_of_1019_follows_the_time() {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(2000, 1000.0).unwrap());
        let mut fields = fields_1019(5, 77);
        // toes raw 37000 * 16 = 592000 s
        fields[18].1 = 37_000;
        let eph = kepler(decoder.decode_frame(&frame(1019, &fields, BODY_1019_BITS)));
        assert_eq!(eph.week, 1999);
        assert_eq!(eph.toe, Time::from_gps_week(1999, 592_000.0).unwrap());
    }

    /// `tt` of minus half a week and of 302399.5 s keeps the week; -302400.5 s adds one
    /// week and half a week takes one off (`tt<-302400.0`, `tt>=302400.0`,
    /// `src/rtcm3.c:869-870`).
    #[test]
    fn moved_week_has_its_bounds_at_the_c_values() {
        assert_eq!(moved_week(2000, -302_400.5), 2001);
        assert_eq!(moved_week(2000, -302_400.0), 2000);
        assert_eq!(moved_week(2000, 302_399.5), 2000);
        assert_eq!(moved_week(2000, 302_400.0), 1999);
    }

    /// The L2 P data flag and the fit flag of 1019 are two fields (`src/rtcm3.c:844-845`):
    /// the flag 1 with the fit flag 0 gives the flag 1 and the fit 4 h.
    #[test]
    fn flag_and_fit_of_1019_are_two_fields() {
        let mut fields = fields_1019(5, 77);
        fields[29].1 = 0;
        let eph = kepler(decoder().decode_frame(&frame(1019, &fields, BODY_1019_BITS)));
        assert_eq!((eph.flag, eph.fit), (1, 4.0));
    }

    /// The fields of a 1044 message; `prn` is the number after the offset 192.
    fn fields_1044(prn: i64, iode: i64, iodc: i64) -> Vec<(usize, i64)> {
        vec![
            (4, prn),
            (16, 6251),
            (8, -5),
            (16, -300),
            (22, -100_000),
            (8, iode),
            (16, -2000),
            (16, 1500),
            (32, -123_456_789),
            (16, 700),
            (32, 2_271_560_481),
            (16, -800),
            (32, 2_684_354_560),
            (16, 6250),
            (16, -900),
            (32, 987_654_321),
            (16, 1100),
            (32, 1_000_000_000),
            (16, -3000),
            (32, -2_000_000_000),
            (24, -4000),
            (14, -1234),
            (2, 2),
            (10, 976),
            (4, 3),
            (6, 9),
            (8, -13),
            (10, iodc),
            (1, 1),
        ]
    }

    /// 1044: the layout of `src/rtcm3.c:1235-1263`: the same values as the 1019 test, in the
    /// order of 1044, the flag fixed to 1 and the fit of 4 h for the fit flag 1.
    #[test]
    fn decodes_1044_with_the_c_scales() {
        let mut decoder = decoder();
        let eph =
            kepler(decoder.decode_frame(&frame(1044, &fields_1044(1, 77, 333), BODY_1044_BITS)));
        let toe = Time::from_gps_week(2000, 100_000.0).unwrap();
        let toc = Time::from_gps_week(2000, 100_016.0).unwrap();
        let expected = Ephemeris {
            iode: 77,
            iodc: 333,
            sva: 3,
            svh: 9,
            week: 2000,
            code: 2,
            flag: 1,
            a: 5120.0 * 5120.0,
            e: scaled(2_271_560_481, -33),
            i0: semicircles(1_000_000_000, -31),
            omg0: semicircles(987_654_321, -31),
            omg: semicircles(-2_000_000_000, -31),
            m0: semicircles(-123_456_789, -31),
            deln: semicircles(1500, -43),
            omgd: semicircles(-4000, -43),
            idot: semicircles(-1234, -43),
            crc: scaled(-3000, -5),
            crs: scaled(-2000, -5),
            cuc: scaled(700, -29),
            cus: scaled(-800, -29),
            cic: scaled(-900, -29),
            cis: scaled(1100, -29),
            toes: 100_000.0,
            fit: 4.0,
            f0: scaled(-100_000, -31),
            f1: scaled(-300, -43),
            f2: scaled(-5, -55),
            ..blank(
                satellite(System::Qzss, 193, 1044).unwrap(),
                [toe, toc, decoder_time()],
                GroupDelay::Tgd(scaled(-13, -31)),
            )
        };
        assert_eq!(eph, expected);
    }

    /// 1044 is unchanged only when IODE and IODC are both equal (`src/rtcm3.c:1292-1293`);
    /// the PRN 0 of the message is the number 192, which is no QZSS satellite.
    #[test]
    fn unchanged_1044_compares_iode_and_iodc() {
        let mut decoder = decoder();
        let first = frame(1044, &fields_1044(1, 77, 333), BODY_1044_BITS);
        kepler(decoder.decode_frame(&first));
        assert!(matches!(
            decoder.decode_frame(&first),
            Ok(Rtcm3Output::NoData)
        ));
        let other_iodc = frame(1044, &fields_1044(1, 77, 334), BODY_1044_BITS);
        assert_eq!(kepler(decoder.decode_frame(&other_iodc)).iodc, 334);
        let zero = frame(1044, &fields_1044(0, 77, 333), BODY_1044_BITS);
        assert!(matches!(
            decoder.decode_frame(&zero),
            Err(Error::Rtcm3 {
                reason: REASON_SATELLITE,
                ..
            })
        ));
    }

    /// The week of 1044 moves as the one of 1019 (`src/rtcm3.c:1283-1285`): the time of the
    /// decoder is GPS week 2000, 1000 s, and `toes` 37000 * 16 = 592000 s of week 2000 is
    /// half a week or more after it, so the week is 1999. `toc` is 37001 * 16 = 592016 s.
    /// Both 16-bit fields have the top bit set and no sign (`getbitu`, `src/rtcm3.c:1236`,
    /// `1248`).
    #[test]
    fn week_of_1044_follows_the_time() {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(2000, 1000.0).unwrap());
        let mut fields = fields_1044(1, 77, 333);
        fields[1].1 = 37_001;
        fields[13].1 = 37_000;
        let eph = kepler(decoder.decode_frame(&frame(1044, &fields, BODY_1044_BITS)));
        assert_eq!(eph.week, 1999);
        assert_eq!(eph.toe, Time::from_gps_week(1999, 592_000.0).unwrap());
        assert_eq!(eph.toc, Time::from_gps_week(1999, 592_016.0).unwrap());
    }

    /// The fit flag 0 of 1044 gives 2 h (`getbitu(...)?4:2`, `src/rtcm3.c:1263`).
    #[test]
    fn fit_flag_0_of_1044_gives_2_hours() {
        let mut fields = fields_1044(1, 77, 333);
        fields[28].1 = 0;
        let eph = kepler(decoder().decode_frame(&frame(1044, &fields, BODY_1044_BITS)));
        assert_eq!(eph.fit, 2.0);
    }

    /// The fields of 1045 and 1046 up to the group delay E5a/E1.
    fn fields_galileo(prn: i64, iode: i64) -> Vec<(usize, i64)> {
        vec![
            (6, prn),
            (12, 976),
            (10, iode),
            (8, 100),
            (14, -1234),
            (14, 1667),
            (6, -5),
            (21, -300),
            (31, -100_000),
            (16, -2000),
            (16, 1500),
            (32, -123_456_789),
            (16, 700),
            (32, 2_271_560_481),
            (16, -800),
            (32, 2_684_354_560),
            (14, 1666),
            (16, -900),
            (32, 987_654_321),
            (16, 1100),
            (32, 1_000_000_000),
            (16, -3000),
            (32, -2_000_000_000),
            (24, -4000),
            (10, -123),
        ]
    }

    /// The record that the Galileo fields of the tests give, without the data source, the
    /// health and the group delay: the integers times the C scale literals of
    /// `src/rtcm3.c:1311-1338`. `toes` is 1666 times 60 s and `toc` 1667 times 60 s.
    fn galileo_expected(group_delay: GroupDelay) -> Ephemeris {
        let toe = Time::from_gps_week(2000, 99_960.0).unwrap();
        let toc = Time::from_gps_week(2000, 100_020.0).unwrap();
        Ephemeris {
            iode: 513,
            iodc: 513,
            sva: 100,
            week: 2000,
            a: 5120.0 * 5120.0,
            e: scaled(2_271_560_481, -33),
            i0: semicircles(1_000_000_000, -31),
            omg0: semicircles(987_654_321, -31),
            omg: semicircles(-2_000_000_000, -31),
            m0: semicircles(-123_456_789, -31),
            deln: semicircles(1500, -43),
            omgd: semicircles(-4000, -43),
            idot: semicircles(-1234, -43),
            crc: scaled(-3000, -5),
            crs: scaled(-2000, -5),
            cuc: scaled(700, -29),
            cus: scaled(-800, -29),
            cic: scaled(-900, -29),
            cis: scaled(1100, -29),
            toes: 99_960.0,
            f0: scaled(-100_000, -34),
            f1: scaled(-300, -46),
            f2: scaled(-5, -59),
            ..blank(
                satellite(System::Galileo, 7, 1045).unwrap(),
                [toe, toc, decoder_time()],
                group_delay,
            )
        }
    }

    /// 1045 (F/NAV): the layout of `src/rtcm3.c:1311-1338`; the health is `(hs<<4)+(dvs<<3)`
    /// and the data source bits 1 and 8 (`src/rtcm3.c:1368-1369`); the group delay E5b/E1 is 0.
    #[test]
    fn decodes_1045_with_the_c_scales() {
        let mut decoder = decoder();
        let mut fields = fields_galileo(7, 513);
        fields.extend([(2, 1), (1, 1), (7, 0x55)]);
        let eph = kepler(decoder.decode_frame(&frame(1045, &fields, BODY_1045_BITS)));
        let expected = Ephemeris {
            svh: (1 << 4) + (1 << 3),
            code: (1 << 1) + (1 << 8),
            ..galileo_expected(GroupDelay::Galileo {
                e1_e5a: scaled(-123, -32),
                e1_e5b: 0.0,
            })
        };
        assert_eq!(eph, expected);
    }

    /// 1046 (I/NAV): the layout of `src/rtcm3.c:1390-1419`; the health is
    /// `(e5b_hs<<7)+(e5b_dvs<<6)+(e1_hs<<1)+e1_dvs` and the data source bits 0, 2 and 9
    /// (`src/rtcm3.c:1449-1450`).
    #[test]
    fn decodes_1046_with_the_c_scales() {
        let mut decoder = decoder();
        let mut fields = fields_galileo(7, 513);
        fields.extend([(10, 77), (2, 2), (1, 1), (2, 3), (1, 1)]);
        let eph = kepler(decoder.decode_frame(&frame(1046, &fields, BODY_1046_BITS)));
        let expected = Ephemeris {
            svh: (2 << 7) + (1 << 6) + (3 << 1) + 1,
            code: (1 << 0) + (1 << 2) + (1 << 9),
            ..galileo_expected(GroupDelay::Galileo {
                e1_e5a: scaled(-123, -32),
                e1_e5b: scaled(77, -32),
            })
        };
        assert_eq!(eph, expected);
    }

    /// A 1045 and a 1046 record of one satellite do not replace each other: C keeps them in
    /// two tables (`src/rtcm3.c:1372`, `1374`, `1453`, `1455`).
    #[test]
    fn fnav_and_inav_records_are_kept_apart() {
        let mut decoder = decoder();
        let mut fnav = fields_galileo(7, 513);
        fnav.extend([(2, 0), (1, 0), (7, 0)]);
        let mut inav = fields_galileo(7, 513);
        inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
        let fnav = frame(1045, &fnav, BODY_1045_BITS);
        let inav = frame(1046, &inav, BODY_1046_BITS);
        kepler(decoder.decode_frame(&fnav));
        kepler(decoder.decode_frame(&inav));
        assert!(matches!(
            decoder.decode_frame(&fnav),
            Ok(Rtcm3Output::NoData)
        ));
        assert!(matches!(
            decoder.decode_frame(&inav),
            Ok(Rtcm3Output::NoData)
        ));
    }

    /// The two tables are read by their own record (`src/rtcm3.c:1372`, `1453`): an I/NAV
    /// record with the IODE 513 does not make an F/NAV record with 513 old, and an F/NAV 513
    /// stays old when an I/NAV record with 514 came between.
    #[test]
    fn unchanged_test_reads_the_table_of_its_own_message() {
        let mut decoder = decoder();
        let mut fnav = fields_galileo(7, 513);
        fnav.extend([(2, 0), (1, 0), (7, 0)]);
        let mut inav = fields_galileo(7, 513);
        inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
        let mut inav_514 = fields_galileo(7, 514);
        inav_514.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
        let fnav = frame(1045, &fnav, BODY_1045_BITS);
        let inav = frame(1046, &inav, BODY_1046_BITS);
        let inav_514 = frame(1046, &inav_514, BODY_1046_BITS);
        kepler(decoder.decode_frame(&inav));
        assert_eq!(kepler(decoder.decode_frame(&fnav)).iode, 513);
        kepler(decoder.decode_frame(&inav_514));
        assert!(matches!(
            decoder.decode_frame(&fnav),
            Ok(Rtcm3Output::NoData)
        ));
    }

    /// The week of a Galileo record moves as the one of 1019 (`src/rtcm3.c:1442-1444`): the
    /// week 976 of the message is GPS week 2000 (`week+1024`), and `toes`
    /// 9000 * 60 = 540000 s is half a week or more after the time of the decoder (GPS week
    /// 2000, 1000 s), so the week is 1999. `toc` is 9001 * 60 = 540060 s. Both 14-bit
    /// fields have the top bit set and no sign (`getbitu`, `src/rtcm3.c:1395`, `1406`).
    #[test]
    fn week_of_galileo_follows_the_time() {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(2000, 1000.0).unwrap());
        let mut fields = fields_galileo(7, 513);
        fields[5].1 = 9001;
        fields[16].1 = 9000;
        fields.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
        let eph = kepler(decoder.decode_frame(&frame(1046, &fields, BODY_1046_BITS)));
        assert_eq!(eph.week, 1999);
        assert_eq!(eph.toe, Time::from_gps_week(1999, 540_000.0).unwrap());
        assert_eq!(eph.toc, Time::from_gps_week(1999, 540_060.0).unwrap());
    }

    /// 1045 with the health 2 and the data validity 0 (`src/rtcm3.c:1336-1337`) has the
    /// health `(2<<4)+(0<<3)` = 32 (`src/rtcm3.c:1368`); the two fields the other way round
    /// give 16.
    #[test]
    fn health_of_1045_takes_its_c_bits() {
        let mut fields = fields_galileo(7, 513);
        fields.extend([(2, 2), (1, 0), (7, 0)]);
        let eph = kepler(decoder().decode_frame(&frame(1045, &fields, BODY_1045_BITS)));
        assert_eq!(eph.svh, 32);
    }

    /// 1046 with the E5b health 1, the E5b data validity 0, the E1 health 2 and the E1 data
    /// validity 1 (`src/rtcm3.c:1416-1419`) has the health `(1<<7)+(0<<6)+(2<<1)+1` = 133
    /// (`src/rtcm3.c:1449`).
    #[test]
    fn health_of_1046_takes_its_c_bits() {
        let mut fields = fields_galileo(7, 513);
        fields.extend([(10, 0), (2, 1), (1, 0), (2, 2), (1, 1)]);
        let eph = kepler(decoder().decode_frame(&frame(1046, &fields, BODY_1046_BITS)));
        assert_eq!(eph.svh, 133);
    }

    /// The fields of a 1042 message.
    fn fields_1042(prn: i64, iode_seed: i64, iodc: i64) -> Vec<(usize, i64)> {
        vec![
            (6, prn),
            (13, 644),
            (4, 3),
            (14, -1234),
            (5, iode_seed),
            (17, 12600),
            (11, -5),
            (22, -300),
            (24, -100_000),
            (5, iodc),
            (18, -2000),
            (16, 1500),
            (32, -123_456_789),
            (18, 700),
            (32, 2_271_560_481),
            (18, -800),
            (32, 2_684_354_560),
            (17, 12500),
            (18, -900),
            (32, 987_654_321),
            (18, 1100),
            (32, 1_000_000_000),
            (18, -3000),
            (32, -2_000_000_000),
            (24, -4000),
            (10, -123),
            (10, 77),
            (1, 1),
        ]
    }

    /// 1042: the layout of `src/rtcm3.c:1469-1496`. The time of the decoder is BeiDou week
    /// 644, time of week 99986 s; `toe` 12500 * 8 s = 100000 s of the BeiDou week is GPS time
    /// of week 100014 s of week 2000. The IODE is `(toc/720)%240` (`src/rtcm3.c:1515`) with
    /// `toc` 12600 * 8 = 100800: 140, where `toes` would give 138 (the 5 bits of AODE are
    /// skipped, the IODC is the AODC).
    #[test]
    fn decodes_1042_with_the_c_scales() {
        let mut decoder = decoder();
        let eph =
            kepler(decoder.decode_frame(&frame(1042, &fields_1042(3, 9, 17), BODY_1042_BITS)));
        let toe = Time::from_gps_week(2000, 100_014.0).unwrap();
        let toc = Time::from_gps_week(2000, 100_814.0).unwrap();
        let expected = Ephemeris {
            iode: 140,
            iodc: 17,
            sva: 3,
            svh: 1,
            week: 644,
            a: 5120.0 * 5120.0,
            e: scaled(2_271_560_481, -33),
            i0: semicircles(1_000_000_000, -31),
            omg0: semicircles(987_654_321, -31),
            omg: semicircles(-2_000_000_000, -31),
            m0: semicircles(-123_456_789, -31),
            deln: semicircles(1500, -43),
            omgd: semicircles(-4000, -43),
            idot: semicircles(-1234, -43),
            crc: scaled(-3000, -6),
            crs: scaled(-2000, -6),
            cuc: scaled(700, -31),
            cus: scaled(-800, -31),
            cic: scaled(-900, -31),
            cis: scaled(1100, -31),
            toes: 100_000.0,
            f0: scaled(-100_000, -33),
            f1: scaled(-300, -50),
            f2: scaled_by(-5, C_P2_66_RTCM3),
            ..blank(
                satellite(System::BeiDou, 3, 1042).unwrap(),
                [toe, toc, decoder_time()],
                GroupDelay::BeiDou {
                    tgd1: -123.0 * 1e-10,
                    tgd2: 77.0 * 1e-10,
                },
            )
        };
        assert_eq!(eph, expected);
    }

    /// 1042 is unchanged only when `toe` (within 1 s), IODE and IODC are equal
    /// (`src/rtcm3.c:1525-1527`); the AODE is not part of the record.
    #[test]
    fn unchanged_1042_compares_toe_iode_and_iodc() {
        let mut decoder = decoder();
        let first = frame(1042, &fields_1042(3, 9, 17), BODY_1042_BITS);
        kepler(decoder.decode_frame(&first));
        let other_aode = frame(1042, &fields_1042(3, 10, 17), BODY_1042_BITS);
        assert!(matches!(
            decoder.decode_frame(&other_aode),
            Ok(Rtcm3Output::NoData)
        ));
        let other_iodc = frame(1042, &fields_1042(3, 9, 18), BODY_1042_BITS);
        assert_eq!(kepler(decoder.decode_frame(&other_iodc)).iodc, 18);
    }

    /// `adjbdtweek` (`src/rtcm3.c:211-217`): the 13-bit week 808 with a time in the BeiDou week
    /// 9000 is the week 9000 (808 + 8192); a time before the BeiDou origin counts as week 1.
    #[test]
    fn beidou_week_is_completed_from_the_time() {
        let late = Time::from_bdt_week(9000, 1000.0).unwrap().bdt_to_gps();
        assert_eq!(
            Rtcm3Decoder::full_beidou_week(808, late, 1042).unwrap(),
            9000
        );
        let early = Time::from_gps_week(1000, 0.0).unwrap();
        assert_eq!(Rtcm3Decoder::full_beidou_week(5, early, 1042).unwrap(), 5);
    }

    /// `adjbdtweek` (`src/rtcm3.c:211-217`) for the 13-bit week 808 and the time of the decoder
    /// in the BeiDou week `w`: `808 + (w - 808 + 4095) / 8192 * 8192` with the division of C
    /// toward zero. `w - 808` of 1000 gives 5095 / 8192 = 0, so 808; 4096 gives 8191 / 8192 =
    /// 0, so 808; 4097 gives 8192 / 8192 = 1, so 9000 (the bound); 4100 is on the same side.
    #[test]
    fn beidou_week_has_its_bounds_at_the_c_values() {
        let week_of = |w: i32, tow: f64| {
            let time = Time::from_bdt_week(w, tow).unwrap().bdt_to_gps();
            Rtcm3Decoder::full_beidou_week(808, time, 1042).unwrap()
        };
        assert_eq!(week_of(1808, 0.0), 808);
        assert_eq!(week_of(4904, 0.0), 808);
        assert_eq!(week_of(4905, 0.0), 9000);
        assert_eq!(week_of(4908, 0.0), 9000);
        // A negative `w - week + 4095` is cut toward zero: week 5000 with `w` 1 is
        // (1 - 5000 + 4095) / 8192 = 0, so 5000.
        let early = Time::from_bdt_week(1, 0.0).unwrap().bdt_to_gps();
        assert_eq!(
            Rtcm3Decoder::full_beidou_week(5000, early, 1042).unwrap(),
            5000
        );
    }

    /// The BeiDou week of the time of the decoder is made from BeiDou time (`gpst2bdt`): the
    /// time is 10 s before the end of BeiDou week 4904, which is 4 s into the next week when
    /// read as GPS time (+14 s). So the week is 4904; week 4905 would give 9000 for the
    /// week 808.
    #[test]
    fn beidou_week_of_the_time_uses_beidou_time() {
        let time = Time::from_bdt_week(4904, 604_790.0).unwrap().bdt_to_gps();
        assert_eq!(
            Rtcm3Decoder::full_beidou_week(808, time, 1042).unwrap(),
            808
        );
    }

    /// `w` is at least 1 (`if (w<1) w=1`, `src/rtcm3.c:215`): a time 3000 GPS weeks before the
    /// GPS origin has BeiDou week about -4356; the week 8191 would give
    /// (-4356 - 8191 + 4095) / 8192 = -1, so -1; with `w` 1 it is (1 - 8191 + 4095) / 8192 = 0,
    /// so 8191.
    #[test]
    fn beidou_week_of_a_very_early_time_counts_as_week_1() {
        let time = Time::from_gps_week(-3000, 0.0).unwrap();
        assert_eq!(
            Rtcm3Decoder::full_beidou_week(8191, time, 1042).unwrap(),
            8191
        );
    }

    /// 1042 is a new record when only `toe` differs by 8 s (`fabs(timediff(...))<1.0`,
    /// `src/rtcm3.c:1525`): `toes` 12501 instead of 12500, the same IODE and IODC.
    #[test]
    fn changed_toe_of_1042_gives_a_new_record() {
        let mut decoder = decoder();
        let first = fields_1042(3, 9, 17);
        kepler(decoder.decode_frame(&frame(1042, &first, BODY_1042_BITS)));
        let mut later = first;
        later[17] = (17, 12501);
        let eph = kepler(decoder.decode_frame(&frame(1042, &later, BODY_1042_BITS)));
        assert_eq!(eph.toes, 100_008.0);
    }

    /// The week of 1042 moves by the same rule in BeiDou time (`src/rtcm3.c:1517-1519`):
    /// the time of the decoder is GPS week 2000, 1014 s, which is BeiDou week 644, 1000 s,
    /// and `toes` 70000 * 8 = 560000 s of BeiDou week 644 is half a week or more after it,
    /// so the week is 643 and `toe` is GPS week 1999, 560014 s. `toc` 70002 * 8 = 560016 s
    /// is GPS time of week 560030 s. Both 17-bit fields have the top bit set and no sign
    /// (`getbitu`, `src/rtcm3.c:1474`, `1486`).
    #[test]
    fn week_of_1042_follows_the_time() {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(2000, 1014.0).unwrap());
        let mut fields = fields_1042(3, 9, 17);
        fields[5].1 = 70_002;
        fields[17].1 = 70_000;
        let eph = kepler(decoder.decode_frame(&frame(1042, &fields, BODY_1042_BITS)));
        assert_eq!(eph.week, 643);
        assert_eq!(eph.toe, Time::from_gps_week(1999, 560_014.0).unwrap());
        assert_eq!(eph.toc, Time::from_gps_week(1999, 560_030.0).unwrap());
    }

    /// The health of 1042 is its last bit (`src/rtcm3.c:1496`): 0 gives 0.
    #[test]
    fn health_0_of_1042_gives_0() {
        let mut fields = fields_1042(3, 9, 17);
        fields[27].1 = 0;
        let eph = kepler(decoder().decode_frame(&frame(1042, &fields, BODY_1042_BITS)));
        assert_eq!(eph.svh, 0);
    }

    /// C decodes the draft number 63 as a 1042 (`src/rtcm3.c:2778`): the payload of a 1042
    /// gives the same record.
    #[test]
    fn draft_number_63_decodes_as_1042() {
        let fields = fields_1042(3, 9, 17);
        let standard = kepler(decoder().decode_frame(&frame(1042, &fields, BODY_1042_BITS)));
        let draft = kepler(decoder().decode_frame(&frame(63, &fields, BODY_1042_BITS)));
        assert_eq!(draft, standard);
    }

    /// A sign-magnitude field of `width` bits: the first bit is the sign, the rest is the size.
    fn sign_magnitude(width: usize, value: i64) -> (usize, i64) {
        let sign = if value < 0 { 1_i64 << (width - 1) } else { 0 };
        (width, sign | value.abs())
    }

    /// The fields of a 1020 message; `tb` is the time of ephemeris in units of 15 minutes.
    fn fields_1020(prn: i64, tb: i64, bn: i64) -> Vec<(usize, i64)> {
        vec![
            (6, prn),
            (5, 12),
            (1, 1),
            (1, 0),
            (2, 2),
            (5, 6),
            (6, 46),
            (1, 1),
            (1, bn),
            (1, 1),
            (7, tb),
            sign_magnitude(24, -1_000_000),
            sign_magnitude(27, 12_345_678),
            sign_magnitude(5, -3),
            sign_magnitude(24, 777),
            sign_magnitude(27, -2_345_678),
            sign_magnitude(5, 15),
            sign_magnitude(24, 555_555),
            sign_magnitude(27, 3_000_000),
            sign_magnitude(5, -15),
            (1, 1),
            sign_magnitude(11, -300),
            (2, 3),
            (1, 1),
            sign_magnitude(22, -123_456),
            sign_magnitude(5, 7),
            (5, 9),
            (1, 1),
            (4, 6),
            // NT, then M
            (11, 1400),
            (2, 2),
        ]
    }

    /// The record of a 1020 test frame.
    fn glonass(output: Result<Rtcm3Output, Error>) -> GlonassEphemeris {
        match output {
            Ok(Rtcm3Output::Navigation(NavEvent::GlonassEphemeris(eph))) => eph,
            other => panic!("expected a GLONASS ephemeris, got {other:?}"),
        }
    }

    /// 1020: the layout of `src/rtcm3.c:895-923` and the rules of `src/rtcm3.c:938-951`. The
    /// time of the decoder is GPS week 2000, time of week 100000 s, which is UTC time of week
    /// 99982 s (18 leap seconds), the UTC day starts at 86400 s and the time of day is 13582 s.
    /// `tk` 6:46:30 GLONASS time is 13590 s of the UTC day, so `tof` is GPS time of week
    /// 86400 + 13590 + 18 = 100008 s. `tb` 27 is 24300 s, UTC 13500 s of the day, GPS time
    /// of week 99918 s. `M` comes after the 11 bits `NT` (KD-RE6), not at `src/rtcm3.c:924`.
    #[test]
    fn decodes_1020_with_the_c_scales() {
        let mut decoder = decoder();
        let eph =
            glonass(decoder.decode_frame(&frame(1020, &fields_1020(8, 27, 1), BODY_1020_BITS)));
        let expected = GlonassEphemeris {
            satellite: satellite(System::Glonass, 8, 1020).unwrap(),
            iode: 27,
            channel: 5,
            svh: 8 + 2 + 1,
            sva: Some(6),
            age: 9,
            flags: Some((2 << 7) + (1 << 6) + (1 << 5) + (1 << 4) + (2 << 2) + 3),
            toe: Time::from_gps_week(2000, 99_918.0).unwrap(),
            tof: Time::from_gps_week(2000, 100_008.0).unwrap(),
            position: [
                scaled(12_345_678, -11) * 1e3,
                scaled(-2_345_678, -11) * 1e3,
                scaled(3_000_000, -11) * 1e3,
            ],
            velocity: [
                scaled(-1_000_000, -20) * 1e3,
                scaled(777, -20) * 1e3,
                scaled(555_555, -20) * 1e3,
            ],
            acceleration: [
                scaled(-3, -30) * 1e3,
                scaled(15, -30) * 1e3,
                scaled(-15, -30) * 1e3,
            ],
            taun: scaled(-123_456, -30),
            gamn: scaled(-300, -40),
            dtaun: Some(scaled(7, -30)),
        };
        assert_eq!(eph, expected);
    }

    /// A `tb` that is more than half a day after the time of day moves back one day
    /// (`src/rtcm3.c:948-951`): `tb` 127 is 114300 s, 103500 s in UTC, which is 17100 s of the
    /// next day.
    #[test]
    fn time_of_ephemeris_of_1020_moves_by_a_day() {
        let mut decoder = decoder();
        let eph =
            glonass(decoder.decode_frame(&frame(1020, &fields_1020(8, 127, 1), BODY_1020_BITS)));
        assert_eq!(eph.toe, Time::from_gps_week(2000, 103_518.0).unwrap());
    }

    /// 1020 is unchanged when `toe` is within 1 s and the health is equal
    /// (`src/rtcm3.c:954-955`); the table is by slot.
    #[test]
    fn unchanged_1020_compares_toe_and_health() {
        let mut decoder = decoder();
        let first = frame(1020, &fields_1020(8, 27, 1), BODY_1020_BITS);
        glonass(decoder.decode_frame(&first));
        assert!(matches!(
            decoder.decode_frame(&first),
            Ok(Rtcm3Output::NoData)
        ));
        let other_health = frame(1020, &fields_1020(8, 27, 0), BODY_1020_BITS);
        assert_eq!(glonass(decoder.decode_frame(&other_health)).svh, 10);
        let other_toe = frame(1020, &fields_1020(8, 28, 0), BODY_1020_BITS);
        assert_eq!(glonass(decoder.decode_frame(&other_toe)).iode, 28);
        assert_eq!(decoder.glonass_ephemeris(8).map(|eph| eph.iode), Some(28));
        assert!(decoder.glonass_ephemeris(9).is_none());
        let slot_28 = frame(1020, &fields_1020(28, 27, 0), BODY_1020_BITS);
        assert!(decoder.decode_frame(&slot_28).is_err());
    }

    /// UTC and GPS time lie on different days (`gpst2utc`, `src/rtcm3.c:942`): GPS time of
    /// week 36009 s is UTC 35991 s. `tb` 100 is 90000 s, 79200 s of the UTC day. That is
    /// 79200 - 35991 = 43209 s after the decoder, more than half a day, so it moves back one
    /// day to -7200 s UTC, GPS time of week -7182 s (week 1999, 597618 s). With GPS time in
    /// place of UTC the time would be 79200 s, which is 43191 s after, no move. The IODE is
    /// `tb & 0x7F`, so 100 (`src/rtcm3.c:940`).
    #[test]
    fn time_of_ephemeris_of_1020_uses_utc_of_the_decoder() {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(2000, 36_009.0).unwrap());
        let eph =
            glonass(decoder.decode_frame(&frame(1020, &fields_1020(8, 100, 1), BODY_1020_BITS)));
        assert_eq!(eph.toe, Time::from_gps_week(1999, 597_618.0).unwrap());
        assert_eq!(eph.iode, 100);
    }

    /// The health and the status flags of 1020 take the bits of `src/rtcm3.c:938-939`, and
    /// `tk` hours of 16 or more have no sign (`getbitu`, `src/rtcm3.c:900`). Frame B:
    /// `ln` 0, `Cn_a` 1, `Cn` 1 and `Bn` 0 give the health 6; `M` 1 from its own field
    /// (KD-RE6), `P4` 0, `P3` 1, `P2` 0, `P1` 1 and `P` 0 give the flags 164; `tk` 16:46:00
    /// of Moscow time is 49560 s of the UTC day (`src/rtcm3.c:944`), GPS time of week
    /// 86400 + 49560 + 18 = 135978 s. Frame C: `Bn` 1 alone gives the health 1; `M` 0, `P4`
    /// 1, `P3` 0, `P2` 0, `P1` 3 and `P` 1 give the flags 77; `tk` 6:46:00 gives 99978 s.
    #[test]
    fn health_and_flags_of_1020_take_their_c_bits() {
        let mut b = fields_1020(8, 27, 0);
        for (index, value) in [
            (3, 1),
            (4, 1),
            (5, 16),
            (7, 0),
            (9, 0),
            (22, 0),
            (23, 0),
            (27, 0),
            (30, 1),
        ] {
            b[index].1 = value;
        }
        let mut c = fields_1020(8, 27, 1);
        for (index, value) in [
            (2, 0),
            (4, 3),
            (7, 0),
            (9, 0),
            (20, 0),
            (22, 1),
            (23, 0),
            (30, 0),
        ] {
            c[index].1 = value;
        }
        let tof = |tow: f64| Time::from_gps_week(2000, tow).unwrap();
        for (fields, svh, flags, tow) in [(b, 6, 164, 135_978.0), (c, 1, 77, 99_978.0)] {
            let eph = glonass(decoder().decode_frame(&frame(1020, &fields, BODY_1020_BITS)));
            assert_eq!((eph.svh, eph.flags, eph.tof), (svh, Some(flags), tof(tow)));
        }
    }

    /// `M` of 1020 comes from its own field after the 11 bits `NT` (KD-RE6). `NT` 1400 has
    /// the top 2 bits 2 (1400 >> 9), and `M` 1 gives the flags bits 7 and 8 equal to 1; C
    /// reads 2. `NT` 100 has the top bits 0, and `M` 3 gives 3; C reads 0.
    #[test]
    fn m_of_1020_comes_from_its_own_field() {
        for (nt, m) in [(1400, 1), (100, 3)] {
            let mut fields = fields_1020(8, 27, 1);
            fields[29].1 = nt;
            fields[30].1 = m;
            let eph = glonass(decoder().decode_frame(&frame(1020, &fields, BODY_1020_BITS)));
            assert_eq!((eph.flags.unwrap() >> 7) & 3, m as i32);
        }
    }

    /// A decoder with the time of the tests and the given options.
    fn decoder_with(options: Rtcm3Options) -> Rtcm3Decoder {
        let mut decoder = decoder();
        decoder.set_options(options);
        decoder
    }

    /// The frame without the last payload byte.
    fn one_byte_short(full: &Rtcm3Frame) -> Rtcm3Frame {
        let payload = full.payload();
        Rtcm3Frame::from_payload(&payload[..payload.len() - 1]).unwrap()
    }

    /// With `-EPHALL` the same frame gives its record again, for every message type; the
    /// frame without the option gives no data the second time.
    #[test]
    fn all_ephemerides_gives_a_repeated_record() {
        let mut fnav = fields_galileo(7, 513);
        fnav.extend([(2, 0), (1, 0), (7, 0)]);
        let mut inav = fields_galileo(7, 513);
        inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
        let frames = [
            frame(1019, &fields_1019(5, 77), BODY_1019_BITS),
            frame(1020, &fields_1020(8, 27, 1), BODY_1020_BITS),
            frame(1042, &fields_1042(3, 9, 17), BODY_1042_BITS),
            frame(1044, &fields_1044(1, 77, 333), BODY_1044_BITS),
            frame(1045, &fnav, BODY_1045_BITS),
            frame(1046, &inav, BODY_1046_BITS),
        ];
        let all = Rtcm3Options {
            all_ephemerides: true,
            ..Rtcm3Options::default()
        };
        for frame in &frames {
            let mut decoder = decoder_with(all);
            let first = decoder.decode_frame(frame).unwrap();
            assert!(
                matches!(first, Rtcm3Output::Navigation(_)),
                "{}",
                frame.number()
            );
            assert_eq!(
                decoder.decode_frame(frame).unwrap(),
                first,
                "{}",
                frame.number()
            );
            let mut plain = self::decoder();
            plain.decode_frame(frame).unwrap();
            assert_eq!(plain.decode_frame(frame).unwrap(), Rtcm3Output::NoData);
        }
    }

    /// `-GALINAV` gives no data for 1045 before the length check (`src/rtcm3.c:1308`),
    /// nothing is stored, and 1046 still decodes. `-GALFNAV` is the mirror (1387).
    #[test]
    fn galileo_options_drop_one_message_type() {
        let mut fnav = fields_galileo(7, 513);
        fnav.extend([(2, 0), (1, 0), (7, 0)]);
        let mut inav = fields_galileo(7, 513);
        inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
        let full_1045 = frame(1045, &fnav, BODY_1045_BITS);
        let short_1045 = one_byte_short(&full_1045);
        let full_1046 = frame(1046, &inav, BODY_1046_BITS);
        let short_1046 = one_byte_short(&full_1046);
        // the short frames are errors without an option
        assert!(self::decoder().decode_frame(&short_1045).is_err());
        assert!(self::decoder().decode_frame(&short_1046).is_err());
        let inav_only = Rtcm3Options {
            galileo_inav_only: true,
            ..Rtcm3Options::default()
        };
        let mut decoder = decoder_with(inav_only);
        for dropped in [&full_1045, &short_1045] {
            assert_eq!(decoder.decode_frame(dropped).unwrap(), Rtcm3Output::NoData);
        }
        kepler(decoder.decode_frame(&full_1046));
        // nothing was stored by 1045: with default options the frame is new
        decoder.set_options(Rtcm3Options::default());
        kepler(decoder.decode_frame(&full_1045));
        let fnav_only = Rtcm3Options {
            galileo_fnav_only: true,
            ..Rtcm3Options::default()
        };
        let mut decoder = decoder_with(fnav_only);
        for dropped in [&full_1046, &short_1046] {
            assert_eq!(decoder.decode_frame(dropped).unwrap(), Rtcm3Output::NoData);
        }
        kepler(decoder.decode_frame(&full_1045));
        decoder.set_options(Rtcm3Options::default());
        kepler(decoder.decode_frame(&full_1046));
        // both options: no Galileo record
        let both = Rtcm3Options {
            galileo_inav_only: true,
            galileo_fnav_only: true,
            ..Rtcm3Options::default()
        };
        let mut decoder = decoder_with(both);
        for dropped in [&full_1045, &full_1046] {
            assert_eq!(decoder.decode_frame(dropped).unwrap(), Rtcm3Output::NoData);
        }
    }
}
