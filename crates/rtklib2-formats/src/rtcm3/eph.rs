// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The broadcast ephemerides of RTCM 3: the types 1019 (GPS), 1020 (GLONASS), 1042
//! (BeiDou), 1044 (QZSS), 1045 (Galileo F/NAV) and 1046 (Galileo I/NAV).
//!
//! The code uses `core` and `alloc` only.

use super::decoder::{Rtcm3Decoder, Rtcm3Output, time_error};
use super::frame::{BODY_POS, Rtcm3Frame, length_error};
use crate::Error;
use crate::navmsg::NavEvent;
use crate::navmsg::bits::Cursor;
use alloc::collections::BTreeMap;
use rtklib2_core::ephemeris::{Ephemeris, GroupDelay};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

/// Half a week (s) (`302400.0`, `src/rtcm3.c:869-870`).
const HALF_WEEK: f64 = 302_400.0;

/// The reason of an error for a satellite number that does not exist
/// (`satno` gives 0, `src/rtcm3.c:862`, `927`, `1277`, `1352`, `1433`, `1510`).
const REASON_SATELLITE: &str = "satellite number error";

/// The last record of each satellite that the decoder has decoded: C `nav.eph` and
/// `nav.geph`, which the "unchanged" tests read.
#[derive(Clone, Debug, Default)]
pub(super) struct EphemerisTables {
    /// C `nav.eph[sat-1]`.
    kepler: BTreeMap<Satellite, Ephemeris>,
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

impl Rtcm3Decoder {
    /// The week of a GPS-like record whose week is `week` and whose time of ephemeris in
    /// the week is `toes` (s): `week` plus 1 when `toe` is more than half a week before the
    /// time of the decoder, `week` minus 1 when it is half a week or more after it
    /// (`src/rtcm3.c:868-870`).
    fn week_near_time(&self, week: i32, toes: f64, number: u16) -> Result<i32, Error> {
        let time = self.time_for(number)?;
        let toe = Time::from_gps_week(week, toes).map_err(|_| time_error(number))?;
        let tt = toe - time;
        Ok(if tt < -HALF_WEEK {
            week + 1
        } else if tt >= HALF_WEEK {
            week - 1
        } else {
            week
        })
    }

    /// Stores a Kepler record and makes the output: C returns 2.
    fn store_kepler(&mut self, eph: Ephemeris) -> Rtcm3Output {
        self.ephemerides.kepler.insert(eph.satellite, eph.clone());
        Rtcm3Output::Navigation(NavEvent::Ephemeris(eph))
    }

    /// The `iode` of the stored record of `satellite`, 0 when there is none (the C table
    /// starts as zeros).
    fn stored_iode(&self, satellite: Satellite) -> i32 {
        self.ephemerides
            .kepler
            .get(&satellite)
            .map_or(0, |eph| eph.iode)
    }
}
