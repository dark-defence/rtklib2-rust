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
use rtklib2_core::coord::EcefPosition;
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
            position: EcefPosition::from_raw(position),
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
mod tests;
