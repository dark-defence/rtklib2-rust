// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The encoders of the ephemeris messages 1019, 1020, 1042, 1044, 1045 and 1046.
//!
//! The encoders port `encode_type1019` (`src/rtcm3e.c:817-885`), `encode_type1020`
//! (887-979), `encode_type1044` (1087-1154), `encode_type1045` (1156-1224),
//! `encode_type1046` (1226-1298) and `encode_type1042` (1300-1367). They write the record
//! that the encoder holds for its last satellite, as C writes `rtcm->nav.eph[ephsat-1]`
//! and `rtcm->nav.geph[prn-1]`. Each field is the record value divided by the scale of
//! the message and rounded with C `ROUND` (`floor(x+0.5)`, `src/rtcm3e.c:62`).
//!
//! A scale is the value of its C literal (the scale constants of `navmsg::bits`, each with
//! its C line); the encoders divide by them as C does, so a field is the one of C for every
//! value. The decoders multiply by the same constants.
//!
//! A record that is not there, one of another satellite system and a table slot of another
//! satellite give an error, where C gives no frame (`src/rtcm3e.c:826-828`, `897-899`,
//! `1096-1098`, `1165-1167`, `1235-1237`, `1309-1311`).
//!
//! A field value that is NaN or infinite, or whose rounded value does not fit the 32-bit
//! integer of C, gives an error (KD-RW7 of [`Rtcm3Encoder`]).
//!
//! A time of clock before the origin of its week count (1980-01-06 for GPS, QZSS and
//! Galileo, 2006-01-01 for BeiDou) and a GLONASS time before 1970 give other fields than
//! C: known difference K4 of `rtklib2_core::time::Time` (`to_gps_week`, `to_bdt_week`,
//! `to_calendar`).
//!
//! The 1020 encoder writes the leap-year day number `NT` (11 bits) before the 2 bits `M`
//! (`src/rtcm3e.c:968-969`) and the bit `ln` from the bit 3 of the health, where the
//! decoder puts it (KD-RW8 of [`Rtcm3Encoder`]).

use super::encoder::{REASON_EPHEMERIS, Rtcm3Encoder, floor_i64, round_i64};
use super::eph::{
    BDT_WEEK_MODULO, CHANNEL_OFFSET, DAY_S, FIT_1019_H, FIT_1044_H, GLONASS_AHEAD_UTC_S, HOUR_S,
    KM_TO_M, MINUTE_S, QZSS_PRN_OFFSET, TB_UNIT_S, TGD_UNIT_1042, TIME_UNIT_8, TIME_UNIT_16,
    TIME_UNIT_60, TK_SECONDS_UNIT, TYPE_1019, TYPE_1020, TYPE_1042, TYPE_1044, TYPE_1045,
    TYPE_1046,
};
use super::frame::NUMBER_BITS;
use crate::Error;
use crate::navmsg::bits::{
    BitWriter, P2_5, P2_6, P2_11, P2_19, P2_20, P2_29, P2_30, P2_31, P2_32, P2_33, P2_34, P2_40,
    P2_43, P2_46, P2_50, P2_55, P2_59, P2_66_RTCM3, SC2RAD,
};
use crate::navmsg::galileo_inav::GST_WEEK_OFFSET;
use crate::navmsg::gps_lnav::WEEK_MODULO;
use rtklib2_core::ephemeris::Ephemeris;
use rtklib2_core::sat::System;
use rtklib2_core::time::{CalendarFields, Time};

/// The Galileo week field has 12 bits (`(eph->week-1024)%4096`, `src/rtcm3e.c:1168`, `1238`).
const GALILEO_WEEK_MODULO: i32 = 4096;

/// Years of the leap cycle: the day number `NT` counts from January 1 of the last leap year
/// (`floor(ep[0]/4.0)*4.0`, `src/rtcm3e.c:910`).
const LEAP_CYCLE_YEARS: f64 = 4.0;

/// The bit of the health `svh` that holds `ln` of 1020: the bit where the decoder puts it
/// (`ln << 3`, `src/rtcm3.c:938`).
const LN_BIT: u32 = 3;

/// The reason of the error for a value that is not finite or whose rounded value does not fit
/// a 32-bit integer (KD-RW7).
const REASON_FIELD: &str = "ephemeris value is not finite or does not fit a 32-bit integer";

/// C `setbitg` (`src/rtcm3e.c:90-94`): a sign bit, 1 for a negative value, then the
/// magnitude in `len - 1` bits.
pub(super) fn set_bitg(writer: &mut BitWriter, len: usize, value: i32) {
    writer.unsigned(1, u32::from(value < 0));
    writer.unsigned(len - 1, value.unsigned_abs());
}

/// C `sqrt` of the semi-major axis (`src/rtcm3e.c:832`). IEEE 754 rounds a square root
/// exactly, so the result is the same on every platform. This is the one place that needs
/// `std`; a build without it changes only this function.
fn sqrt(x: f64) -> f64 {
    x.sqrt()
}

/// C `ROUND` and `ROUND_U` (`src/rtcm3e.c:62-63`) of the fields of one message.
struct Rounder {
    number: u16,
}

impl Rounder {
    fn error(&self) -> Error {
        Error::Rtcm3 {
            number: self.number,
            reason: REASON_FIELD,
        }
    }

    /// `(int)floor(x+0.5)`.
    fn round(&self, x: f64) -> Result<i32, Error> {
        round_i64(x)
            .and_then(|value| i32::try_from(value).ok())
            .ok_or_else(|| self.error())
    }

    /// `(uint32_t)floor(x+0.5)`.
    fn round_u(&self, x: f64) -> Result<u32, Error> {
        round_i64(x)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| self.error())
    }
}

/// The scales of the fields that differ between the systems.
struct Scales {
    /// Of `crs` and `crc`.
    radius: f64,
    /// Of `cus`, `cuc`, `cis` and `cic`.
    harmonic: f64,
    /// Of the clock terms `f0`, `f1` and `f2`.
    clock: [f64; 3],
}

/// GPS and QZSS (`src/rtcm3e.c:841-849`).
const GPS_SCALES: Scales = Scales {
    radius: P2_5,
    harmonic: P2_29,
    clock: [P2_31, P2_43, P2_55],
};

/// Galileo (`src/rtcm3e.c:1180-1188`).
const GALILEO_SCALES: Scales = Scales {
    radius: P2_5,
    harmonic: P2_29,
    clock: [P2_34, P2_46, P2_59],
};

/// BeiDou (`src/rtcm3e.c:1324-1332`).
const BEIDOU_SCALES: Scales = Scales {
    radius: P2_6,
    harmonic: P2_31,
    clock: [P2_33, P2_50, P2_66_RTCM3],
};

/// The rounded fields that every Kepler message holds (`src/rtcm3e.c:832-849`).
struct Kepler {
    sqrt_a: u32,
    e: u32,
    i0: i32,
    omg0: i32,
    omg: i32,
    m0: i32,
    deln: i32,
    idot: i32,
    omgd: i32,
    crs: i32,
    crc: i32,
    cus: i32,
    cuc: i32,
    cis: i32,
    cic: i32,
    /// `f0`, `f1` and `f2`.
    clock: [i32; 3],
}

impl Kepler {
    fn new(r: &Rounder, eph: &Ephemeris, scales: &Scales) -> Result<Kepler, Error> {
        let [f0, f1, f2] = scales.clock;
        Ok(Kepler {
            sqrt_a: r.round_u(sqrt(eph.a) / P2_19)?,
            e: r.round_u(eph.e / P2_33)?,
            i0: r.round(eph.i0 / P2_31 / SC2RAD)?,
            omg0: r.round(eph.omg0 / P2_31 / SC2RAD)?,
            omg: r.round(eph.omg / P2_31 / SC2RAD)?,
            m0: r.round(eph.m0 / P2_31 / SC2RAD)?,
            deln: r.round(eph.deln / P2_43 / SC2RAD)?,
            idot: r.round(eph.idot / P2_43 / SC2RAD)?,
            omgd: r.round(eph.omgd / P2_43 / SC2RAD)?,
            crs: r.round(eph.crs / scales.radius)?,
            crc: r.round(eph.crc / scales.radius)?,
            cus: r.round(eph.cus / scales.harmonic)?,
            cuc: r.round(eph.cuc / scales.harmonic)?,
            cis: r.round(eph.cis / scales.harmonic)?,
            cic: r.round(eph.cic / scales.harmonic)?,
            clock: [
                r.round(eph.f0 / f0)?,
                r.round(eph.f1 / f1)?,
                r.round(eph.f2 / f2)?,
            ],
        })
    }
}

impl Rtcm3Encoder {
    /// The record of the last satellite, which must be of `system`: C `satsys(ephsat)`, the
    /// table slot and the check `eph->sat!=rtcm->ephsat` (`src/rtcm3e.c:826-828`).
    fn stored_kepler(&self, number: u16, system: System, fnav: bool) -> Result<&Ephemeris, Error> {
        self.ephemeris_satellite
            .filter(|satellite| satellite.system() == system)
            .and_then(|satellite| self.ephemerides.kepler_of(satellite, fnav))
            .ok_or(Error::Rtcm3 {
                number,
                reason: REASON_EPHEMERIS,
            })
    }
}

/// The time of week of a GPS time `time` in s (C `time2gpst`, `src/rtkcmn.c:1687`).
fn gps_tow(time: Time) -> f64 {
    time.to_gps_week().1
}

impl Rtcm3Encoder {
    /// Message 1019: the GPS ephemeris (C `encode_type1019`, `src/rtcm3e.c:817-885`).
    pub(super) fn encode_1019(&self, writer: &mut BitWriter) -> Result<(), Error> {
        let eph = self.stored_kepler(TYPE_1019, System::Gps, false)?;
        let r = Rounder { number: TYPE_1019 };
        let k = Kepler::new(&r, eph, &GPS_SCALES)?;
        let toe = r.round(eph.toes / TIME_UNIT_16)?;
        let toc = r.round(gps_tow(eph.toc) / TIME_UNIT_16)?;
        let tgd = r.round(eph.group_delay.to_tgd()[0] / P2_31)?;
        writer.unsigned(NUMBER_BITS, u32::from(TYPE_1019));
        writer.unsigned(6, u32::from(eph.satellite.prn()));
        writer.unsigned(10, (i64::from(eph.week) % WEEK_MODULO) as u32);
        writer.unsigned(4, u32::from(eph.sva));
        writer.unsigned(2, eph.code as u32);
        writer.signed(14, k.idot);
        writer.unsigned(8, eph.iode as u32);
        writer.unsigned(16, toc as u32);
        writer.signed(8, k.clock[2]);
        writer.signed(16, k.clock[1]);
        writer.signed(22, k.clock[0]);
        writer.unsigned(10, eph.iodc as u32);
        writer.signed(16, k.crs);
        write_orbit(writer, &k, toe, 16);
        writer.signed(8, tgd);
        writer.unsigned(6, eph.svh);
        writer.unsigned(1, eph.flag as u32);
        writer.unsigned(1, u32::from(eph.fit > FIT_1019_H[0]));
        Ok(())
    }
}

impl Rtcm3Encoder {
    /// Message 1044: the QZSS ephemeris (C `encode_type1044`, `src/rtcm3e.c:1087-1154`).
    pub(super) fn encode_1044(&self, writer: &mut BitWriter) -> Result<(), Error> {
        let eph = self.stored_kepler(TYPE_1044, System::Qzss, false)?;
        let r = Rounder { number: TYPE_1044 };
        let k = Kepler::new(&r, eph, &GPS_SCALES)?;
        let toe = r.round(eph.toes / TIME_UNIT_16)?;
        let toc = r.round(gps_tow(eph.toc) / TIME_UNIT_16)?;
        let tgd = r.round(eph.group_delay.to_tgd()[0] / P2_31)?;
        writer.unsigned(NUMBER_BITS, u32::from(TYPE_1044));
        writer.unsigned(4, u32::from(eph.satellite.prn()) - QZSS_PRN_OFFSET);
        writer.unsigned(16, toc as u32);
        writer.signed(8, k.clock[2]);
        writer.signed(16, k.clock[1]);
        writer.signed(22, k.clock[0]);
        writer.unsigned(8, eph.iode as u32);
        writer.signed(16, k.crs);
        write_orbit(writer, &k, toe, 16);
        writer.signed(14, k.idot);
        writer.unsigned(2, eph.code as u32);
        writer.unsigned(10, (i64::from(eph.week) % WEEK_MODULO) as u32);
        writer.unsigned(4, u32::from(eph.sva));
        writer.unsigned(6, eph.svh);
        writer.signed(8, tgd);
        writer.unsigned(10, eph.iodc as u32);
        writer.unsigned(1, u32::from(eph.fit > FIT_1044_H[0]));
        Ok(())
    }
}

impl Rtcm3Encoder {
    /// Message 1045: the Galileo F/NAV ephemeris (C `encode_type1045`,
    /// `src/rtcm3e.c:1156-1224`).
    pub(super) fn encode_1045(&self, writer: &mut BitWriter) -> Result<(), Error> {
        let (eph, bgd) = self.write_galileo(writer, TYPE_1045, true)?;
        writer.signed(10, bgd[0]);
        // E5a health and data validity (`src/rtcm3e.c:1191-1192`).
        writer.unsigned(2, (eph.svh >> 4) & 3);
        writer.unsigned(1, (eph.svh >> 3) & 1);
        // Reserved (`src/rtcm3e.c:1221`).
        writer.unsigned(7, 0);
        Ok(())
    }

    /// Message 1046: the Galileo I/NAV ephemeris (C `encode_type1046`,
    /// `src/rtcm3e.c:1226-1298`).
    pub(super) fn encode_1046(&self, writer: &mut BitWriter) -> Result<(), Error> {
        let (eph, bgd) = self.write_galileo(writer, TYPE_1046, false)?;
        writer.signed(10, bgd[0]);
        writer.signed(10, bgd[1]);
        // E5b and E1 health and data validity (`src/rtcm3e.c:1261-1264`).
        writer.unsigned(2, (eph.svh >> 7) & 3);
        writer.unsigned(1, (eph.svh >> 6) & 1);
        writer.unsigned(2, (eph.svh >> 1) & 3);
        writer.unsigned(1, eph.svh & 1);
        Ok(())
    }

    /// Writes the fields of 1045 and 1046 up to the rate of the ascending node, which are
    /// the same (`src/rtcm3e.c:1193-1217`, `1265-1289`). Gives the record and the rounded
    /// group delays `bgd1` and `bgd2` (`1189-1190`, `1259-1260`).
    fn write_galileo(
        &self,
        writer: &mut BitWriter,
        number: u16,
        fnav: bool,
    ) -> Result<(&Ephemeris, [i32; 2]), Error> {
        let eph = self.stored_kepler(number, System::Galileo, fnav)?;
        let r = Rounder { number };
        let k = Kepler::new(&r, eph, &GALILEO_SCALES)?;
        let toe = r.round(eph.toes / TIME_UNIT_60)?;
        let toc = r.round(gps_tow(eph.toc) / TIME_UNIT_60)?;
        let [bgd1, bgd2] = eph.group_delay.to_tgd();
        let bgd = [r.round(bgd1 / P2_32)?, r.round(bgd2 / P2_32)?];
        writer.unsigned(NUMBER_BITS, u32::from(number));
        writer.unsigned(6, u32::from(eph.satellite.prn()));
        // "gst-week = gal-week - 1024" (`src/rtcm3e.c:1168`).
        writer.unsigned(
            12,
            (eph.week.wrapping_sub(GST_WEEK_OFFSET) % GALILEO_WEEK_MODULO) as u32,
        );
        writer.unsigned(10, eph.iode as u32);
        writer.unsigned(8, u32::from(eph.sva));
        writer.signed(14, k.idot);
        writer.unsigned(14, toc as u32);
        writer.signed(6, k.clock[2]);
        writer.signed(21, k.clock[1]);
        writer.signed(31, k.clock[0]);
        writer.signed(16, k.crs);
        write_orbit(writer, &k, toe, 14);
        Ok((eph, bgd))
    }
}

impl Rtcm3Encoder {
    /// Message 1042: the BeiDou ephemeris (C `encode_type1042`, `src/rtcm3e.c:1300-1367`).
    pub(super) fn encode_1042(&self, writer: &mut BitWriter) -> Result<(), Error> {
        let eph = self.stored_kepler(TYPE_1042, System::BeiDou, false)?;
        let r = Rounder { number: TYPE_1042 };
        let k = Kepler::new(&r, eph, &BEIDOU_SCALES)?;
        let week = (i64::from(eph.week) % BDT_WEEK_MODULO) as u32;
        let toe = r.round(eph.toes / TIME_UNIT_8)?;
        // C `time2bdt(gpst2bdt(eph->toc),NULL)` (`src/rtcm3e.c:1314`).
        let toc = r.round(eph.toc.gps_to_bdt().to_bdt_week().1 / TIME_UNIT_8)?;
        let [tgd1, tgd2] = eph.group_delay.to_tgd();
        writer.unsigned(NUMBER_BITS, u32::from(TYPE_1042));
        writer.unsigned(6, u32::from(eph.satellite.prn()));
        writer.unsigned(13, week);
        writer.unsigned(4, u32::from(eph.sva));
        writer.signed(14, k.idot);
        writer.unsigned(5, eph.iode as u32);
        writer.unsigned(17, toc as u32);
        writer.signed(11, k.clock[2]);
        writer.signed(22, k.clock[1]);
        writer.signed(24, k.clock[0]);
        writer.unsigned(5, eph.iodc as u32);
        writer.signed(18, k.crs);
        writer.signed(16, k.deln);
        writer.signed(32, k.m0);
        writer.signed(18, k.cuc);
        writer.unsigned(32, k.e);
        writer.signed(18, k.cus);
        writer.unsigned(32, k.sqrt_a);
        writer.unsigned(17, toe as u32);
        writer.signed(18, k.cic);
        writer.signed(32, k.omg0);
        writer.signed(18, k.cis);
        writer.signed(32, k.i0);
        writer.signed(18, k.crc);
        writer.signed(32, k.omg);
        writer.signed(24, k.omgd);
        writer.signed(10, r.round(tgd1 / TGD_UNIT_1042)?);
        writer.signed(10, r.round(tgd2 / TGD_UNIT_1042)?);
        writer.unsigned(1, eph.svh);
        Ok(())
    }
}

impl Rtcm3Encoder {
    /// Message 1020: the GLONASS ephemeris (C `encode_type1020`, `src/rtcm3e.c:887-979`).
    pub(super) fn encode_1020(&self, writer: &mut BitWriter) -> Result<(), Error> {
        let eph = self
            .ephemeris_satellite
            .filter(|satellite| satellite.system() == System::Glonass)
            .and_then(|satellite| self.ephemerides.glonass_of(satellite))
            .ok_or(Error::Rtcm3 {
                number: TYPE_1020,
                reason: REASON_EPHEMERIS,
            })?;
        let r = Rounder { number: TYPE_1020 };
        let fcn = eph.channel.wrapping_add(CHANNEL_OFFSET);
        // Time of frame within the day (UTC(SU) = UTC + 3 h) and the day number `NT`.
        let frame_time = eph.tof.gps_to_utc() + GLONASS_AHEAD_UTC_S;
        let ep = frame_time.to_calendar();
        let tk_s = r.round(ep.second() / TK_SECONDS_UNIT)?;
        // Day number since January 1 of the leap year (`src/rtcm3e.c:909-912`).
        let leap_year = floor_i64(ep.year() / LEAP_CYCLE_YEARS).ok_or_else(|| r.error())? as f64
            * LEAP_CYCLE_YEARS;
        // C `epoch2time` gives the time 0 (1970-01-01 00:00:00) for a year outside 1970 to
        // 2099 (`src/rtkcmn.c:1626`): `NT` of a frame time in 1970, 1971 or from 2100 on
        // counts from 1970. `Time::from_parts(0, 0.0)` is `Ok`.
        let leap_start = Time::from_calendar(CalendarFields::from_raw([
            leap_year, 1.0, 1.0, 0.0, 0.0, 0.0,
        ]))
        .or_else(|_| Time::from_parts(0, 0.0))
        .map_err(|_| r.error())?;
        let nt = floor_i64((frame_time - leap_start) / DAY_S + 1.0)
            .and_then(|days| i32::try_from(days).ok())
            .ok_or_else(|| r.error())?;
        // Index of the time interval within the day (`src/rtcm3e.c:915-917`).
        let ep_toe = (eph.toe.gps_to_utc() + GLONASS_AHEAD_UTC_S).to_calendar();
        let tb = r.round(
            (ep_toe.hour() * HOUR_S + ep_toe.minute() * MINUTE_S + ep_toe.second()) / TB_UNIT_S,
        )?;
        let mut pos = [0; 3];
        let mut vel = [0; 3];
        let mut acc = [0; 3];
        for j in 0..3 {
            pos[j] = r.round(eph.position.as_array()[j] / P2_11 / KM_TO_M)?;
            vel[j] = r.round(eph.velocity[j] / P2_20 / KM_TO_M)?;
            acc[j] = r.round(eph.acceleration[j] / P2_30 / KM_TO_M)?;
        }
        let gamn = r.round(eph.gamn / P2_40)?;
        let taun = r.round(eph.taun / P2_30)?;
        let dtaun = r.round(eph.dtaun.unwrap_or(0.0) / P2_30)?;
        let flags = eph.flags.unwrap_or(0) as u32;
        writer.unsigned(NUMBER_BITS, u32::from(TYPE_1020));
        writer.unsigned(6, u32::from(eph.satellite.prn()));
        writer.unsigned(5, fcn as u32);
        writer.unsigned(1, (eph.svh >> 1) & 1);
        writer.unsigned(1, (eph.svh >> 2) & 1);
        writer.unsigned(2, (flags >> 2) & 3);
        writer.unsigned(5, ep.hour() as u32);
        writer.unsigned(6, ep.minute() as u32);
        writer.unsigned(1, tk_s as u32);
        writer.unsigned(1, eph.svh & 1);
        writer.unsigned(1, (flags >> 4) & 1);
        writer.unsigned(7, tb as u32);
        for j in 0..3 {
            set_bitg(writer, 24, vel[j]);
            set_bitg(writer, 27, pos[j]);
            set_bitg(writer, 5, acc[j]);
        }
        writer.unsigned(1, (flags >> 5) & 1);
        set_bitg(writer, 11, gamn);
        writer.unsigned(2, flags & 3);
        // KD-RW8: `ln` is the bit 3 of the health; C takes the bit 2, as `Cn_a`.
        writer.unsigned(1, (eph.svh >> LN_BIT) & 1);
        set_bitg(writer, 22, taun);
        set_bitg(writer, 5, dtaun);
        writer.unsigned(5, eph.age as u32);
        writer.unsigned(1, (flags >> 6) & 1);
        writer.unsigned(4, eph.sva.unwrap_or(0) as u32);
        writer.unsigned(11, nt as u32);
        writer.unsigned(2, (flags >> 7) & 3);
        // The additional data flag, `NA`, `tauc`, `N4`, `taugps`, `ln` and 7 reserved bits
        // are 0 (`src/rtcm3e.c:970-976`).
        writer.unsigned(1, 0);
        writer.unsigned(11, 0);
        writer.unsigned(32, 0);
        writer.unsigned(5, 0);
        writer.unsigned(22, 0);
        writer.unsigned(1, 0);
        writer.unsigned(7, 0);
        Ok(())
    }
}

/// Writes the fields that follow `crs` in 1019, 1044, 1045 and 1046, from `deln` to the
/// rate of the ascending node `omgd` (`src/rtcm3e.c:865-878`, `1130-1143`, `1204-1217`,
/// `1275-1288`). The time of ephemeris `toe` has `toe_bits` bits.
fn write_orbit(writer: &mut BitWriter, k: &Kepler, toe: i32, toe_bits: usize) {
    writer.signed(16, k.deln);
    writer.signed(32, k.m0);
    writer.signed(16, k.cuc);
    writer.unsigned(32, k.e);
    writer.signed(16, k.cus);
    writer.unsigned(32, k.sqrt_a);
    writer.unsigned(toe_bits, toe as u32);
    writer.signed(16, k.cic);
    writer.signed(32, k.omg0);
    writer.signed(16, k.cis);
    writer.signed(32, k.i0);
    writer.signed(16, k.crc);
    writer.signed(32, k.omg);
    writer.signed(24, k.omgd);
}

#[cfg(test)]
mod tests {
    use super::super::decoder::{Rtcm3Decoder, Rtcm3Output};
    use super::super::eph::{
        BODY_1019_BITS, BODY_1020_BITS, BODY_1042_BITS, BODY_1044_BITS, BODY_1045_BITS,
        BODY_1046_BITS, FNAV_CODE,
    };
    use super::*;
    use crate::navmsg::NavEvent;
    use crate::navmsg::bits::get_bitu;
    use rtklib2_core::coord::EcefPosition;
    use rtklib2_core::ephemeris::{GlonassEphemeris, GroupDelay};
    use rtklib2_core::sat::Satellite;

    /// C `setbitg` (`src/rtcm3e.c:92-93`): the sign bit, then the magnitude. Worked out by
    /// hand: -5 in 8 bits is 1 then 0000101 (0x85); 5 is 0x05; 100 in 11 bits is 0 then
    /// 0001100100, padded to 0x0C 0x80.
    #[test]
    fn set_bitg_writes_sign_and_magnitude() {
        for (len, value, bytes) in [
            (8, -5, vec![0x85]),
            (8, 5, vec![0x05]),
            (8, 0, vec![0x00]),
            (8, -127, vec![0xFF]),
            (11, 100, vec![0x0C, 0x80]),
            (11, -100, vec![0x8C, 0x80]),
        ] {
            let mut writer = BitWriter::new();
            set_bitg(&mut writer, len, value);
            assert_eq!(writer.into_bytes(), bytes, "{len} bits, {value}");
        }
    }

    /// The magnitude is cut to its width, as `setbitu` does: 129 in 8 bits keeps 7 bits.
    #[test]
    fn set_bitg_cuts_the_magnitude() {
        let mut writer = BitWriter::new();
        set_bitg(&mut writer, 8, 129);
        assert_eq!(writer.into_bytes(), vec![0x01]);
    }

    /// A record of `system` with every field 0.
    fn record(system: System, prn: u8) -> Ephemeris {
        let time = Time::from_gps_week(2000, 0.0).unwrap();
        Ephemeris {
            satellite: Satellite::new(system, prn).unwrap(),
            iode: 0,
            iodc: 0,
            sva: 0,
            svh: 0,
            week: 2000,
            code: 0,
            flag: 0,
            toe: time,
            toc: time,
            ttr: time,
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
            group_delay: GroupDelay::Tgd(0.0),
        }
    }

    /// A GLONASS record of the slot 5 with every field 0 and the channel 1.
    fn glonass_record() -> GlonassEphemeris {
        let time = Time::from_gps_week(2000, 0.0).unwrap();
        GlonassEphemeris {
            satellite: Satellite::new(System::Glonass, 5).unwrap(),
            iode: 0,
            channel: 1,
            svh: 0,
            sva: Some(0),
            age: 0,
            flags: Some(0),
            toe: time,
            tof: time,
            position: EcefPosition::from_raw([0.0; 3]),
            velocity: [0.0; 3],
            acceleration: [0.0; 3],
            taun: 0.0,
            gamn: 0.0,
            dtaun: Some(0.0),
        }
    }

    /// The unsigned field of `len` bits at the C index `pos` of a frame: the frame bytes
    /// hold the 24 header bits first, as the C buffer `rtcm->buff`.
    fn field(bytes: &[u8], pos: usize, len: usize) -> u32 {
        get_bitu(bytes, pos, len).unwrap()
    }

    /// A new encoder that holds a Kepler record.
    fn encoder_with(eph: Ephemeris) -> Rtcm3Encoder {
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_ephemeris(eph);
        encoder
    }

    /// The frame bytes of message `number` of a stored Kepler record.
    fn bytes_of(eph: Ephemeris, number: u16) -> Vec<u8> {
        encoder_with(eph).encode(number, false).unwrap().to_bytes()
    }

    /// Values off the grid of the field: C `(int)floor(x/literal+0.5)` gives the asserted
    /// field, and the exact power gives the number in brackets. The fields are worked out by
    /// hand from the cited C lines, outside this code. `pos/len` is the C index and width.
    #[test]
    fn off_grid_values_round_as_c() {
        let mut gps = record(System::Gps, 5);
        gps.e = 1.2950663222E-4;
        gps.f1 = 2.8182398637E-9;
        gps.f2 = 4.1633363423443364E-17;
        let bytes = bytes_of(gps, TYPE_1019);
        // `src/rtcm3e.c:868`: e 232/32 = 1112454 (exact power 1112453).
        assert_eq!(field(&bytes, 232, 32), 1_112_454);
        // 861: f1 104/16 = 24790 (24789).
        assert_eq!(field(&bytes, 104, 16), 24_790);
        // 860: f2 96/8 = 2 (1).
        assert_eq!(field(&bytes, 96, 8), 2);
        let mut galileo = record(System::Galileo, 7);
        galileo.code = FNAV_CODE;
        galileo.f0 = 9.7997544799E-6;
        galileo.f1 = 9.47500922166E-9;
        galileo.f2 = 2.6020852139652106E-18;
        galileo.group_delay = GroupDelay::Galileo {
            e1_e5a: 3.492459654808044E-10,
            e1_e5b: 0.0,
        };
        let bytes = bytes_of(galileo, TYPE_1045);
        // 1202: af0 127/31 = 168359 (168358). 1201: af1 106/21 = 666745 (666744).
        assert_eq!(field(&bytes, 127, 31), 168_359);
        assert_eq!(field(&bytes, 106, 21), 666_745);
        // 1200: af2 100/6 = 1 (2). 1218: bgd1 500/10 = 2 (1).
        assert_eq!(field(&bytes, 100, 6), 1);
        assert_eq!(field(&bytes, 500, 10), 2);
        let mut beidou = record(System::BeiDou, 5);
        beidou.f2 = 8.666841116306E-18;
        let bytes = bytes_of(beidou, TYPE_1042);
        // 1343: af2 95/11 = 640 (639).
        assert_eq!(field(&bytes, 95, 11), 640);
        let mut glonass = glonass_record();
        glonass.gamn = 1.3642420526593922E-12;
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_glonass_ephemeris(glonass);
        let bytes = encoder.encode(TYPE_1020, false).unwrap().to_bytes();
        // 960: gamn 241/11, sign then magnitude: 2 (1).
        assert_eq!(field(&bytes, 241, 11), 2);
    }

    /// A week or a channel so near the `i32` limits that the `int` arithmetic of C overflows
    /// (undefined in C) keeps the low bits of the exact result, and does not panic in debug.
    /// By hand: `i32::MIN - 1024` is 2^31 - 1024 modulo 2^32, and that modulo 4096 is 3072;
    /// `i32::MAX + 7` is `i32::MIN + 6`, whose low 5 bits are 6. The field positions are
    /// the C indices of `src/rtcm3e.c:1193-1195` and `938-940`.
    #[test]
    fn int_overflow_keeps_the_low_bits() {
        let mut galileo = record(System::Galileo, 7);
        galileo.code = FNAV_CODE;
        galileo.week = i32::MIN;
        let bytes = bytes_of(galileo, TYPE_1045);
        assert_eq!(field(&bytes, 42, 12), 3072);
        let mut glonass = glonass_record();
        glonass.channel = i32::MAX;
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_glonass_ephemeris(glonass);
        let bytes = encoder.encode(TYPE_1020, false).unwrap().to_bytes();
        assert_eq!(field(&bytes, 42, 5), 6);
        let mut beidou = record(System::BeiDou, 5);
        beidou.toc = Time::from_parts(i64::MIN, 0.0).unwrap();
        assert!(encoder_with(beidou).encode(TYPE_1042, false).is_ok());
    }

    /// A GLONASS frame time in 2100 gives the day number of C: `epoch2time` gives the time 0
    /// for the year 2100 (`src/rtkcmn.c:1626`), so `NT` counts from 1970-01-01. By hand: the
    /// GPS time 4102434018 s minus 18 s leap seconds plus 10800 s is 2100-01-01 00:00:00,
    /// 4102444800 s after 1970; 4102444800 / 86400 + 1 = 47483, whose low 11 bits are 379.
    #[test]
    fn glonass_frame_time_after_2099_counts_from_1970() {
        let mut glonass = glonass_record();
        let time = Time::from_parts(4_102_434_018, 0.0).unwrap();
        glonass.tof = time;
        glonass.toe = time;
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_glonass_ephemeris(glonass);
        let bytes = encoder.encode(TYPE_1020, false).unwrap().to_bytes();
        assert_eq!(field(&bytes, 51, 5), 0, "tk_h");
        assert_eq!(field(&bytes, 56, 6), 0, "tk_m");
        assert_eq!(field(&bytes, 292, 11), 379, "NT");
    }

    /// A Kepler record with values that the RINEX file of the C run never varies: the `week`
    /// of the argument, `toes` 590400 s, `e` 0.3, `deln` -4.0e-9 and `toc` at `toc_tow` of
    /// GPS week 2100. The expected fields of the tests are worked out by hand from the cited
    /// C lines, outside this code: `e` = 0.3 / `P2_33` = 2576980378, `deln` = -4.0e-9 /
    /// `P2_43` / `SC2RAD` = -11200, which a 16-bit field holds as 65536 - 11200 = 54336.
    fn varied_record(system: System, prn: u8, week: i32, toc_tow: f64) -> Ephemeris {
        let mut eph = record(system, prn);
        eph.week = week;
        eph.toes = 590_400.0;
        eph.e = 0.3;
        eph.deln = -4.0e-9;
        eph.toc = Time::from_gps_week(2100, toc_tow).unwrap();
        eph
    }

    /// Checks the fields `(name, pos, len, value)` of a frame.
    fn assert_fields(bytes: &[u8], fields: &[(&str, usize, usize, u32)]) {
        for &(name, pos, len, value) in fields {
            assert_eq!(field(bytes, pos, len), value, "{name} at {pos}/{len}");
        }
    }

    /// Values that the C run never varies, for the GPS and QZSS messages. The positions are
    /// the C indices of `src/rtcm3e.c:852-882` (1019) and `1122-1151` (1044). `fit` 6 is
    /// above 4 and 4 is above 2, so the fit flags are 1; `f2` = 2^-49 / `P2_55` = 64; week
    /// 2100 modulo 1024 is 52; `toc` 532800 / 16 = 33300 and `toes` 590400 / 16 = 36900.
    #[test]
    fn fields_that_the_c_run_never_varies_gps_and_qzss() {
        let mut gps = varied_record(System::Gps, 5, 2100, 532_800.0);
        (gps.sva, gps.code, gps.flag, gps.fit) = (9, 2, 1, 6.0);
        gps.f2 = 1.7763568394002505E-15;
        let bytes = bytes_of(gps, TYPE_1019);
        assert_fields(
            &bytes,
            &[
                ("week", 42, 10, 52),
                ("sva", 52, 4, 9),
                ("code", 56, 2, 2),
                ("toc", 80, 16, 33_300),
                ("af2", 96, 8, 64),
                ("deln", 168, 16, 54_336),
                ("e", 232, 32, 2_576_980_378),
                ("toe", 312, 16, 36_900),
                ("flag", 510, 1, 1),
                ("fit", 511, 1, 1),
            ],
        );
        let mut qzss = varied_record(System::Qzss, 195, 2100, 532_800.0);
        (qzss.sva, qzss.code, qzss.fit) = (9, 2, 4.0);
        qzss.f2 = 1.7763568394002505E-15;
        let bytes = bytes_of(qzss, TYPE_1044);
        assert_fields(
            &bytes,
            &[
                ("toc", 40, 16, 33_300),
                ("af2", 56, 8, 64),
                ("deln", 126, 16, 54_336),
                ("e", 190, 32, 2_576_980_378),
                ("toe", 270, 16, 36_900),
                ("code", 468, 2, 2),
                ("week", 470, 10, 52),
                ("sva", 480, 4, 9),
                ("fit", 508, 1, 1),
            ],
        );
    }

    /// Values that the C run never varies, for the Galileo and BeiDou messages. The
    /// positions are the C indices of `src/rtcm3e.c:1193-1221` (1045), `1265-1295` (1046)
    /// and `1336-1364` (1042). Galileo week 2100 - 1024 = 1076; `toc` 532800 / 60 = 8880
    /// and `toes` 590400 / 60 = 9840. The `svh` 40 has E5a health (40 >> 4) & 3 = 2 and
    /// validity (40 >> 3) & 1 = 1. The `svh` 322 has E5b health (322 >> 7) & 3 = 2,
    /// validity (322 >> 6) & 1 = 1, E1 health (322 >> 1) & 3 = 1 and validity 322 & 1 = 0.
    /// BeiDou: the `toc` 532814 GPS is 532800 BDT, / 8 = 66600; `toes` / 8 = 73800; `f2` =
    /// 2^-60 / `P2_66` = 64.
    #[test]
    fn fields_that_the_c_run_never_varies_galileo_and_beidou() {
        let mut fnav = varied_record(System::Galileo, 7, 2100, 532_800.0);
        (fnav.code, fnav.iode, fnav.sva, fnav.svh) = (FNAV_CODE, 600, 200, 40);
        let bytes = bytes_of(fnav, TYPE_1045);
        assert_fields(
            &bytes,
            &[
                ("week", 42, 12, 1076),
                ("IODnav", 54, 10, 600),
                ("SISA", 64, 8, 200),
                ("toc", 86, 14, 8880),
                ("deln", 174, 16, 54_336),
                ("e", 238, 32, 2_576_980_378),
                ("toe", 318, 14, 9840),
                ("E5a health", 510, 2, 2),
                ("E5a validity", 512, 1, 1),
            ],
        );
        let mut inav = varied_record(System::Galileo, 7, 2100, 532_800.0);
        (inav.code, inav.iode, inav.sva, inav.svh) = (1, 600, 200, 322);
        let bytes = bytes_of(inav, TYPE_1046);
        assert_fields(
            &bytes,
            &[
                ("week", 42, 12, 1076),
                ("IODnav", 54, 10, 600),
                ("SISA", 64, 8, 200),
                ("toc", 86, 14, 8880),
                ("deln", 174, 16, 54_336),
                ("e", 238, 32, 2_576_980_378),
                ("toe", 318, 14, 9840),
                ("E5b health", 520, 2, 2),
                ("E5b validity", 522, 1, 1),
                ("E1 health", 523, 2, 1),
                ("E1 validity", 525, 1, 0),
            ],
        );
        let mut beidou = varied_record(System::BeiDou, 5, 1100, 532_814.0);
        (beidou.sva, beidou.iode, beidou.iodc, beidou.svh) = (9, 17, 30, 1);
        beidou.f2 = 8.673617379884035E-19;
        let bytes = bytes_of(beidou, TYPE_1042);
        assert_fields(
            &bytes,
            &[
                ("week", 42, 13, 1100),
                ("sva", 55, 4, 9),
                ("AODE", 73, 5, 17),
                ("toc", 78, 17, 66_600),
                ("af2", 95, 11, 64),
                ("AODC", 152, 5, 30),
                ("deln", 175, 16, 54_336),
                ("e", 241, 32, 2_576_980_378),
                ("toe", 323, 17, 73_800),
                ("health", 534, 1, 1),
            ],
        );
    }

    /// Values that the C run never varies, for message 1020. The positions are the C
    /// indices of `src/rtcm3e.c:938-976`. The `flags` 505 are 0b111111001: `M` (505 >> 7) &
    /// 3 = 3, `P4` 1, `P3` 1, `P2` 1, `P1` (505 >> 2) & 3 = 2, `P` 505 & 3 = 1. The `svh` 1
    /// has `Bn` 1. The `dtaun` -3 * 2^-30 is sign 1 and magnitude 3: 10011 = 19 in 5 bits.
    #[test]
    fn fields_that_the_c_run_never_varies_glonass() {
        let mut glonass = glonass_record();
        glonass.svh = 1;
        glonass.age = 31;
        glonass.flags = Some(505);
        glonass.sva = Some(9);
        glonass.dtaun = Some(-2.7939677238464355E-9);
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_glonass_ephemeris(glonass);
        let bytes = encoder.encode(TYPE_1020, false).unwrap().to_bytes();
        assert_fields(
            &bytes,
            &[
                ("P1", 49, 2, 2),
                ("Bn", 63, 1, 1),
                ("P2", 64, 1, 1),
                ("P3", 240, 1, 1),
                ("P", 252, 2, 1),
                ("dtaun", 277, 5, 19),
                ("age", 282, 5, 31),
                ("P4", 287, 1, 1),
                ("sva", 288, 4, 9),
                ("M", 303, 2, 3),
            ],
        );
    }

    /// `ln` of 1020 is the bit 3 of the health (KD-RW8). The frame bytes start with 24 bits
    /// of header, and the message bits count from its number: `Cn_a` is the message bit 24
    /// and `ln` the message bit 230 (RTCM 10403 field order; `src/rtcm3e.c:938-962`), so the
    /// bits 48 and 254 of the frame. The `svh` 8 has `ln` 1 and `Cn_a` 0; C writes 0 and 0.
    /// The `svh` 4 has `ln` 0 and `Cn_a` 1; C writes 1 and 1. A decoded frame has the same
    /// bits 0 to 3 of `svh` and the same `M` 0 (bits 7 and 8 of `flags`); its `NT` 857 has
    /// the top 2 bits 1, which C reads as `M`.
    #[test]
    fn ln_of_1020_is_bit_3_of_the_health() {
        const CN_A_BIT: usize = 48;
        const LN_FRAME_BIT: usize = 254;
        let bit = |bytes: &[u8], index: usize| (bytes[index / 8] >> (7 - index % 8)) & 1;
        for (svh, cn_a, ln) in [(8, 0, 1), (4, 1, 0)] {
            let mut glonass = glonass_record();
            glonass.svh = svh;
            let mut encoder = Rtcm3Encoder::new();
            encoder.set_glonass_ephemeris(glonass);
            let frame = encoder.encode(TYPE_1020, false).unwrap();
            let bytes = frame.to_bytes();
            assert_eq!(
                (bit(&bytes, CN_A_BIT), bit(&bytes, LN_FRAME_BIT)),
                (cn_a, ln)
            );
            let mut decoder = Rtcm3Decoder::new();
            decoder.set_time(Time::from_gps_week(2000, 100_000.0).unwrap());
            let Ok(Rtcm3Output::Navigation(NavEvent::GlonassEphemeris(back))) =
                decoder.decode_frame(&frame)
            else {
                panic!("expected a GLONASS ephemeris");
            };
            assert_eq!(back.svh & 0xF, svh);
            assert_eq!(back.flags.map(|flags| (flags >> 7) & 3), Some(0), "M");
        }
    }

    /// The messages that give a frame for the last stored record, among the six.
    fn written(encoder: &mut Rtcm3Encoder) -> Vec<u16> {
        [
            TYPE_1019, TYPE_1020, TYPE_1042, TYPE_1044, TYPE_1045, TYPE_1046,
        ]
        .into_iter()
        .filter(|&number| encoder.encode(number, false).is_ok())
        .collect()
    }

    /// An encoder with no record gives no frame, as C with no satellite (`src/rtcm3e.c:826`).
    #[test]
    fn no_record_gives_an_error() {
        let mut encoder = Rtcm3Encoder::new();
        assert!(written(&mut encoder).is_empty());
        match encoder.encode(TYPE_1019, false) {
            Err(Error::Rtcm3 { number, reason }) => {
                assert_eq!(number, TYPE_1019);
                assert_eq!(reason, REASON_EPHEMERIS);
            }
            other => panic!("{other:?}"),
        }
    }

    /// Each record gives the one message of its system and no other (`src/rtcm3e.c:826`,
    /// `897`, `1096`, `1165`, `1235`, `1309`). The last stored satellite decides: after a
    /// QZSS record the GPS record that was stored before gives no 1019.
    #[test]
    fn a_record_gives_only_the_message_of_its_system() {
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_ephemeris(record(System::Gps, 5));
        assert_eq!(written(&mut encoder), vec![TYPE_1019]);
        encoder.set_ephemeris(record(System::Qzss, 195));
        assert_eq!(written(&mut encoder), vec![TYPE_1044]);
        encoder.set_ephemeris(record(System::BeiDou, 5));
        assert_eq!(written(&mut encoder), vec![TYPE_1042]);
        encoder.set_ephemeris(record(System::Sbas, 120));
        assert!(written(&mut encoder).is_empty());
    }

    /// A Galileo record goes to the table of 1045 when its `code` has the F/NAV bit 1 or
    /// bit 8, else to the table of 1046 (`util/rnx2rtcm/rnx2rtcm.c:136`).
    #[test]
    fn galileo_code_selects_the_message() {
        for (code, expected) in [
            (1 << 1, TYPE_1045),
            (1 << 8, TYPE_1045),
            ((1 << 1) | (1 << 9), TYPE_1045),
            (1 << 0, TYPE_1046),
            ((1 << 0) | (1 << 2) | (1 << 9), TYPE_1046),
            (0, TYPE_1046),
        ] {
            let mut encoder = Rtcm3Encoder::new();
            let mut galileo = record(System::Galileo, 7);
            galileo.code = code;
            encoder.set_ephemeris(galileo);
            assert_eq!(written(&mut encoder), vec![expected], "code {code}");
        }
    }

    /// The payload of each message has the number and the bits of its body, then zero bits
    /// up to a whole byte. Its byte count is the one of the size that the decoders check
    /// (`src/rtcm3.c:815`, `1234`, `1310`, `1389`, `1468`): 1042 has 12 + 499 = 511 bits (1
    /// bit of padding), 1044 has 12 + 473 = 485 bits (3 bits), and 1046 writes 12 + 490 bits
    /// (`src/rtcm3e.c:1265-1295`) where the decoder checks 492, both 63 bytes.
    #[test]
    fn payload_has_the_bits_of_the_body() {
        for (number, system, prn, body, code) in [
            (TYPE_1019, System::Gps, 5, BODY_1019_BITS, 0),
            (TYPE_1042, System::BeiDou, 5, BODY_1042_BITS, 0),
            (TYPE_1044, System::Qzss, 195, BODY_1044_BITS, 0),
            (TYPE_1045, System::Galileo, 7, BODY_1045_BITS, FNAV_CODE),
            (TYPE_1046, System::Galileo, 7, BODY_1046_BITS, 0),
        ] {
            let mut encoder = Rtcm3Encoder::new();
            let mut eph = record(system, prn);
            eph.code = code;
            encoder.set_ephemeris(eph);
            let bytes = encoder.encode(number, false).unwrap().to_bytes();
            let payload = (NUMBER_BITS + body).div_ceil(8);
            assert_eq!(bytes.len(), 3 + payload + 3, "message {number}");
        }
    }

    /// A GLONASS record gives 1020 only, and a record of a GPS satellite is not stored there.
    #[test]
    fn glonass_record_gives_1020() {
        let mut encoder = Rtcm3Encoder::new();
        let glonass = glonass_record();
        encoder.set_glonass_ephemeris(glonass.clone());
        assert_eq!(written(&mut encoder), vec![TYPE_1020]);
        let bytes = encoder.encode(TYPE_1020, false).unwrap().to_bytes();
        assert_eq!(bytes.len(), 3 + (NUMBER_BITS + BODY_1020_BITS) / 8 + 3);
        encoder.set_ephemeris(record(System::Gps, 5));
        assert_eq!(written(&mut encoder), vec![TYPE_1019]);
        let mut other = glonass;
        other.satellite = Satellite::new(System::Gps, 6).unwrap();
        encoder.set_glonass_ephemeris(other);
        assert_eq!(written(&mut encoder), vec![TYPE_1019]);
    }

    /// A value that is NaN or does not fit the 32-bit integer is an error with the reason of
    /// the value, and no frame (KD-RW7 of `Rtcm3Encoder`). C has no value there (the cast is
    /// undefined). With `e = 1.0` the field is 1.0 / `P2_33`, about 2^33, above `u32::MAX`.
    #[test]
    fn value_not_finite_or_above_32_bits_is_an_error() {
        for e in [f64::NAN, 1.0] {
            let mut encoder = Rtcm3Encoder::new();
            let mut gps = record(System::Gps, 5);
            gps.e = e;
            encoder.set_ephemeris(gps);
            match encoder.encode(TYPE_1019, false) {
                Err(Error::Rtcm3 { number, reason }) => {
                    assert_eq!(number, TYPE_1019, "e {e}");
                    assert_eq!(
                        reason,
                        "ephemeris value is not finite or does not fit a 32-bit integer"
                    );
                }
                other => panic!("e {e}: {other:?}"),
            }
        }
    }
}
