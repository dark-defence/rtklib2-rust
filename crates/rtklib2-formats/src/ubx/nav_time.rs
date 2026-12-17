// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! UBX-NAV-SOL and UBX-NAV-TIMEGPS as C reads them: the GPS time of the receiver.
//!
//! C reads only the first 12 bytes of each message (`decode_navsol`,
//! `src/rcv/ublox.c:549-566`; `decode_navtime`, `src/rcv/ublox.c:568-585` at the
//! reference commit). The ids and the names come from C (`ID_NAVSOL`, `ID_NAVTIME`,
//! `src/rcv/ublox.c:88-89`; comments `src/rcv/ublox.c:548`, `567`). The decoder of a
//! log, [`UbxDecoder`](super::decoder::UbxDecoder), takes the time of a message as the
//! time of the later messages, as C sets `raw->time`.
//!
//! # Layout (C offsets, little-endian)
//!
//! `iTOW` U4 at 0 (ms), `fTOW` I4 at 4 (ns), `week` U2 at 8, byte 11: `flags` of
//! NAV-SOL, `valid` of NAV-TIMEGPS. C does not read byte 10 and the bytes after 11.
//!
//! # Rules
//!
//! - NAV-SOL gives a time when both bits of the mask 0x0C of `flags` are set
//!   (`src/rcv/ublox.c:562`), NAV-TIMEGPS when both bits of the mask 0x03 of `valid`
//!   are set (`src/rcv/ublox.c:581`).
//! - The time is `gpst2time(week,itow*1E-3+ftow*1E-9)` (`src/rcv/ublox.c:563`, `582`):
//!   [`Time::from_gps_week`] with `week` and `iTOW` * 1e-3 + `fTOW` * 1e-9 s.
//!
//! # Known differences from C
//!
//! - KD-NT1. A payload below 12 bytes is an error ([`Error::Ubx`]; the decoder counts it
//!   in `bad_messages`). C has no length test and reads the bytes of its buffer after
//!   the payload (`src/rcv/ublox.c:559-562`, `578-581`). A longer payload is accepted;
//!   the bytes after byte 11 are ignored.
//! - KD-NT2. `iTOW` stays an unsigned value. C keeps it in an `int`
//!   (`src/rcv/ublox.c:552`, `570`), so a value of 2^31 ms or more, far above one week,
//!   gives a negative time in C.
//!
//! ```
//! use rtklib2_formats::ubx::Message;
//! use rtklib2_formats::ubx::nav_time::NavTimeGps;
//!
//! // iTOW 107966000 ms, fTOW 400000 ns, week 1481, leap seconds 14, valid 0x03, tAcc 0.
//! let mut payload = Vec::from(107_966_000_u32.to_le_bytes());
//! payload.extend(400_000_i32.to_le_bytes());
//! payload.extend(1481_u16.to_le_bytes());
//! payload.extend([14, 0x03, 0, 0, 0, 0]);
//! let message = NavTimeGps::from_payload(&payload).unwrap();
//! let (week, tow) = message.time().unwrap().to_gps_week();
//! assert_eq!(week, 1481);
//! assert!((tow - 107_966.0004).abs() < 1e-9);
//! ```

use super::Message;
use super::frame::Fields;
use crate::Error;
use rtklib2_core::time::Time;

/// Class of UBX-NAV.
const CLASS_NAV: u8 = 0x01;

/// Id of UBX-NAV-SOL. C: `ID_NAVSOL 0x0106`, `src/rcv/ublox.c:88`.
const ID_NAV_SOL: u8 = 0x06;

/// Id of UBX-NAV-TIMEGPS. C: `ID_NAVTIME 0x0120`, `src/rcv/ublox.c:89`.
const ID_NAV_TIMEGPS: u8 = 0x20;

/// Bytes that C reads: `itow`, `ftow`, `week`, `flags` (`src/rcv/ublox.c:559-562`).
const PAYLOAD_LEN: usize = 12;

/// Byte offset of `iTOW` (ms): C `U4(p)` (`src/rcv/ublox.c:559`).
const ITOW_AT: usize = 0;

/// Byte offset of `fTOW` (ns): C `I4(p+4)` (`src/rcv/ublox.c:560`).
const FTOW_AT: usize = 4;

/// Byte offset of `week`: C `U2(p+8)` (`src/rcv/ublox.c:561`).
const WEEK_AT: usize = 8;

/// Byte offset of `flags` or `valid`: C `U1(p+11)` (`src/rcv/ublox.c:562`, `581`).
const FLAGS_AT: usize = 11;

/// Bits of `flags` of NAV-SOL that C tests: `(U1(p+11)&0x0C)==0x0C` (`src/rcv/ublox.c:562`).
const SOL_TIME_MASK: u8 = 0x0C;

/// Bits of `valid` of NAV-TIMEGPS that C tests: `(U1(p+11)&0x03)==0x03`
/// (`src/rcv/ublox.c:581`).
const TIMEGPS_TIME_MASK: u8 = 0x03;

/// Scale of `iTOW`: C `itow*1E-3` (`src/rcv/ublox.c:563`, `582`, `1348`).
const MS_TO_S: f64 = 1e-3;

/// Scale of `fTOW`: C `ftow*1E-9` (`src/rcv/ublox.c:563`, `582`, `1348`).
const NS_TO_S: f64 = 1e-9;

/// The time of the fields: C `gpst2time(week,itow*1E-3+ftow*1E-9)`
/// (`src/rcv/ublox.c:563`, `582`) and `gpst2time(wnF,towMsF*1E-3+towSubMsF*1E-9)`
/// (`1348`); `ns` is the signed `fTOW` or the unsigned `towSubMsF`. It cannot fail for
/// these fields: the time of week is at most 4294967.295 + 4.295 s, and
/// `Time::from_gps_week` fails only above 1e9 s or for a value that is not finite.
pub(super) fn gps_time(week: u16, ms: u32, ns: f64) -> Option<Time> {
    let tow = f64::from(ms) * MS_TO_S + ns * NS_TO_S;
    Time::from_gps_week(i32::from(week), tow).ok()
}

/// UBX-NAV-SOL: the fields that C reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct NavSol {
    /// `iTOW`: time of week of the solution (ms).
    pub itow: u32,
    /// `fTOW`: fraction of the time of week (ns).
    pub ftow: i32,
    /// `week`: GPS week.
    pub week: u16,
    /// `flags`: bit 2 and bit 3 (mask 0x0C) say that the time is valid.
    pub flags: u8,
}

impl Message for NavSol {
    const CLASS: u8 = CLASS_NAV;
    const ID: u8 = ID_NAV_SOL;
    const NAME: &'static str = "NAV-SOL";

    /// Reads the message. A payload below 12 bytes gives [`Error::Ubx`] (KD-NT1).
    fn from_payload(payload: &[u8]) -> Result<NavSol, Error> {
        let fields = Fields::new(CLASS_NAV, ID_NAV_SOL, payload);
        fields.expect_min_len(PAYLOAD_LEN)?;
        Ok(NavSol {
            itow: fields.u4(ITOW_AT)?,
            ftow: fields.i4(FTOW_AT)?,
            week: fields.u2(WEEK_AT)?,
            flags: fields.u1(FLAGS_AT)?,
        })
    }
}

impl NavSol {
    /// The GPS time of the message, when both bits of the mask 0x0C of `flags` are set
    /// (`src/rcv/ublox.c:562-563`), else `None` (C keeps `raw->time`).
    pub fn time(&self) -> Option<Time> {
        if self.flags & SOL_TIME_MASK != SOL_TIME_MASK {
            return None;
        }
        gps_time(self.week, self.itow, f64::from(self.ftow))
    }
}

/// UBX-NAV-TIMEGPS: the fields that C reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct NavTimeGps {
    /// `iTOW`: time of week (ms).
    pub itow: u32,
    /// `fTOW`: fraction of the time of week (ns).
    pub ftow: i32,
    /// `week`: GPS week.
    pub week: u16,
    /// `valid`: bit 0 and bit 1 (mask 0x03) say that the time is valid.
    pub valid: u8,
}

impl Message for NavTimeGps {
    const CLASS: u8 = CLASS_NAV;
    const ID: u8 = ID_NAV_TIMEGPS;
    const NAME: &'static str = "NAV-TIMEGPS";

    /// Reads the message. A payload below 12 bytes gives [`Error::Ubx`] (KD-NT1).
    fn from_payload(payload: &[u8]) -> Result<NavTimeGps, Error> {
        let fields = Fields::new(CLASS_NAV, ID_NAV_TIMEGPS, payload);
        fields.expect_min_len(PAYLOAD_LEN)?;
        Ok(NavTimeGps {
            itow: fields.u4(ITOW_AT)?,
            ftow: fields.i4(FTOW_AT)?,
            week: fields.u2(WEEK_AT)?,
            valid: fields.u1(FLAGS_AT)?,
        })
    }
}

impl NavTimeGps {
    /// The GPS time of the message, when both bits of the mask 0x03 of `valid` are set
    /// (`src/rcv/ublox.c:581-582`), else `None` (C keeps `raw->time`).
    pub fn time(&self) -> Option<Time> {
        if self.valid & TIMEGPS_TIME_MASK != TIMEGPS_TIME_MASK {
            return None;
        }
        gps_time(self.week, self.itow, f64::from(self.ftow))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Sources of the expected values: the C lines of `decode_navsol` and `decode_navtime`
    // that each test names (`src/rcv/ublox.c:549-585` at the reference commit).

    /// The 12 bytes that C reads, byte 10 zero, then zeros up to `len` bytes in all.
    pub(crate) fn payload(itow: u32, ftow: i32, week: u16, flags: u8, len: usize) -> Vec<u8> {
        let mut bytes = Vec::from(itow.to_le_bytes());
        bytes.extend(ftow.to_le_bytes());
        bytes.extend(week.to_le_bytes());
        bytes.extend([0, flags]);
        bytes.resize(len, 0);
        bytes
    }

    fn sol(flags: u8) -> NavSol {
        NavSol::from_payload(&payload(107_966_000, 0, 1481, flags, 52)).unwrap()
    }

    fn timegps(valid: u8) -> NavTimeGps {
        NavTimeGps::from_payload(&payload(107_966_000, 0, 1481, valid, 16)).unwrap()
    }

    /// `(U1(p+11)&0x0C)==0x0C` (`src/rcv/ublox.c:562`).
    #[test]
    fn nav_sol_time_needs_both_bits() {
        for flags in [0x0C, 0x0D, 0xFF] {
            assert!(sol(flags).time().is_some(), "flags {flags:#04x}");
        }
        for flags in [0x04, 0x08, 0x00] {
            assert!(sol(flags).time().is_none(), "flags {flags:#04x}");
        }
    }

    /// `(U1(p+11)&0x03)==0x03` (`src/rcv/ublox.c:581`).
    #[test]
    fn nav_timegps_time_needs_both_bits() {
        for valid in [0x03, 0x07] {
            assert!(timegps(valid).time().is_some(), "valid {valid:#04x}");
        }
        for valid in [0x01, 0x02, 0x00] {
            assert!(timegps(valid).time().is_none(), "valid {valid:#04x}");
        }
    }

    /// `gpst2time(week,itow*1E-3+ftow*1E-9)` (`src/rcv/ublox.c:563`, `582`): 107966000 ms
    /// less 400000 ns is 107965.9996 s.
    #[test]
    fn time_of_the_fields() {
        let bytes = payload(107_966_000, -400_000, 1481, 0x0C, 52);
        let expected = Time::from_gps_week(1481, 107_965.999_6).unwrap();
        let time = NavSol::from_payload(&bytes).unwrap().time().unwrap();
        assert!((time - expected).abs() < 1e-9);
        let bytes = payload(107_966_000, -400_000, 1481, 0x03, 16);
        let time = NavTimeGps::from_payload(&bytes).unwrap().time().unwrap();
        assert!((time - expected).abs() < 1e-9);
    }

    /// KD-NT1: C has no length test; this reader needs the 12 bytes it reads.
    #[test]
    fn short_payload_is_an_error() {
        let bytes = payload(1, 2, 3, 0x0C, 12);
        assert!(matches!(
            NavSol::from_payload(&bytes[..11]),
            Err(Error::Ubx { .. })
        ));
        assert!(matches!(
            NavTimeGps::from_payload(&bytes[..11]),
            Err(Error::Ubx { .. })
        ));
        assert!(NavSol::from_payload(&bytes).is_ok());
        assert!(NavTimeGps::from_payload(&bytes).is_ok());
    }
}
