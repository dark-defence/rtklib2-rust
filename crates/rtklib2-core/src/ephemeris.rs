// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Broadcast ephemerides, the navigation data container and satellite states.
//!
//! [`Ephemeris`] serves the systems with a Kepler orbit: GPS, Galileo, BeiDou, QZSS and NavIC.
//! [`GlonassEphemeris`] serves GLONASS, whose orbit is found by numerical integration.
//! [`SbasEphemeris`] is the SBAS record of message type 9 or of a RINEX file; the container
//! keeps it ([`Navigation::insert_sbas`]), and its position and clock come from
//! [`SbasEphemeris::position`] and [`SbasEphemeris::clock_bias`]. The container keeps the C
//! rules for sorting, choosing a record (`cmpeph`, `seleph`, `cmpgeph`, `selgeph`, `cmpseph`,
//! `selseph`) and for the group delay and the channel of a satellite (`gettgd`, `sat2freq`).
//! It removes duplicates by one key rule for each kind of record (known difference D11, see
//! [`Navigation::new`], [`Navigation::insert_glonass`] and [`Navigation::insert_sbas`]).

mod glonass;
mod live;
mod sbas;

pub use glonass::GlonassEphemeris;
pub use live::{LiveNavigation, LiveNavigationError};
pub use sbas::SbasEphemeris;

use crate::atmos::Klobuchar;
use crate::consts::{CLIGHT, OMGE};
use crate::coord::EcefPosition;
use crate::math;
use crate::sat::{Satellite, System};
use crate::time::Time;
use alloc::collections::BTreeSet;
use alloc::vec::Vec;
use core::cmp::Ordering;

/// Gravitational constant of GPS (m^3/s^2). C: `MU_GPS`, `src/ephemeris.c:81`. It is
/// also used for QZSS and NavIC (the default branch of `eph2pos`, `src/ephemeris.c:241`).
const MU_GPS: f64 = 3.9860050E14;

/// Gravitational constant of Galileo (m^3/s^2). C: `MU_GAL`, `src/ephemeris.c:83`.
const MU_GAL: f64 = 3.986004418E14;

/// Gravitational constant of BeiDou (m^3/s^2). C: `MU_CMP`, `src/ephemeris.c:84`.
const MU_CMP: f64 = 3.986004418E14;

/// Earth angular velocity of Galileo (rad/s). C: `OMGE_GAL`, `src/ephemeris.c:88`.
const OMGE_GAL: f64 = 7.2921151467E-5;

/// Earth angular velocity of BeiDou (rad/s). C: `OMGE_CMP`, `src/ephemeris.c:89`.
const OMGE_CMP: f64 = 7.292115E-5;

/// Sine of the angle -5 degrees. C: `SIN_5`, `src/ephemeris.c:91`.
const SIN_5: f64 = -0.0871557427476582;

/// Cosine of the angle -5 degrees. C: `COS_5`, `src/ephemeris.c:92`.
const COS_5: f64 = 0.9961946980917456;

/// Step of the difference that gives the satellite velocity and the clock drift (s).
/// C: `tt=1E-3`, `src/ephemeris.c:554`.
const VELOCITY_STEP: f64 = 1E-3;

/// Standard deviation of the Galileo SISA when no accurate prediction is available
/// (m). C: `STD_GAL_NAPA`, `src/ephemeris.c:104`.
const STD_GAL_NAPA: f64 = 500.0;

/// Largest index of the first SISA range (0 to 49). C: `ura<= 49`,
/// `src/ephemeris.c:121`.
const SISA_LAST_INDEX_1: u8 = 49;

/// Largest index of the second SISA range (50 to 74). C: `ura<= 74`,
/// `src/ephemeris.c:122`.
const SISA_LAST_INDEX_2: u8 = 74;

/// Largest index of the third SISA range (75 to 99). C: `ura<= 99`,
/// `src/ephemeris.c:123`.
const SISA_LAST_INDEX_3: u8 = 99;

/// Largest index of the fourth SISA range (100 to 125). C: `ura<=125`,
/// `src/ephemeris.c:124`.
const SISA_LAST_INDEX_4: u8 = 125;

/// Step (m) of the first SISA range. C: `sisa*0.01`, `src/rinex.c:219`.
const SISA_STEP_1: f64 = 0.01;

/// Start (m) and step (m) of the second SISA range. C: `0.5+(sisa- 50)*0.02`,
/// `src/rinex.c:220`.
const SISA_START_2: f64 = 0.5;
const SISA_STEP_2: f64 = 0.02;

/// Start (m) and step (m) of the third SISA range. C: `1.0+(sisa- 75)*0.04`,
/// `src/rinex.c:221`.
const SISA_START_3: f64 = 1.0;
const SISA_STEP_3: f64 = 0.04;

/// Start (m) and step (m) of the fourth SISA range. C: `2.0+(sisa-100)*0.16`,
/// `src/rinex.c:222`.
const SISA_START_4: f64 = 2.0;
const SISA_STEP_4: f64 = 0.16;

/// Largest SISA value (m) of the first, second and third range of `sisa_index`. C:
/// `value<=0.49`, `value<=0.98`, `value<=1.96`, `src/rinex.c:237-239`.
const SISA_LIMIT_1: f64 = 0.49;
const SISA_LIMIT_2: f64 = 0.98;
const SISA_LIMIT_3: f64 = 1.96;

/// Largest SISA value (m) that has an index; a larger value gives the unknown index.
/// C: `value>6.0`, `src/rinex.c:236`.
const SISA_MAX_VALUE: f64 = 6.0;

/// Value of the SISA index that means unknown or "no accurate prediction available".
/// C: `return 255`, `src/rinex.c:236`.
const SISA_UNKNOWN: u8 = 255;

/// Fraction at which the rounding of `sisa_index` goes up (half away from zero). C:
/// `round`, `src/rinex.c:237-240`.
const ROUND_HALF: f64 = 0.5;

/// Bits of the Galileo data source (`code`) that mark the F/NAV set of a record. C:
/// `((1 << 8) | (1 << 1))`, `src/rtkcmn.c:2965`.
const GALILEO_FNAV_BITS: i32 = (1 << 8) | (1 << 1);

/// Largest time difference between `toe` and the time for a QZSS ephemeris (s). C:
/// `MAXDTOE_QZS`, `src/rtklib.h:263`.
const MAXDTOE_QZS: f64 = 7200.0;

/// Largest time difference between `toe` and the time for a Galileo ephemeris (s). C:
/// `MAXDTOE_GAL`, `src/rtklib.h:264`.
const MAXDTOE_GAL: f64 = 14400.0;

/// Largest time difference between `toe` and the time for a BeiDou ephemeris (s). C:
/// `MAXDTOE_CMP`, `src/rtklib.h:265`.
const MAXDTOE_CMP: f64 = 21600.0;

/// Largest time difference between `toe` and the time for a NavIC ephemeris (s). C:
/// `MAXDTOE_IRN`, `src/rtklib.h:267`.
const MAXDTOE_IRN: f64 = 7200.0;

/// Largest time difference between `toe` and the time for a GLONASS ephemeris (s). C:
/// `MAXDTOE_GLO`, `src/rtklib.h:266`. `selgeph` adds no margin (`src/ephemeris.c:475`).
const MAXDTOE_GLO: f64 = 1800.0;

/// Largest time difference between `toe` and the time for an SBAS ephemeris (s). C:
/// `MAXDTOE_SBS`, `src/rtklib.h:268`.
const MAXDTOE_SBS: f64 = 360.0;

/// Largest `|taun|` of a GLONASS record that gives a clock; a record with a larger value
/// gives no state. C: `fabs(geph->taun) > 1`, `src/ephemeris.c:536`.
const MAX_GLONASS_TAUN: f64 = 1.0;

/// The part of the limit that `seleph` adds for every system but Galileo (s). C:
/// `MAXDTOE+1.0`, `src/ephemeris.c:442`.
const MAXDTOE_MARGIN: f64 = 1.0;

/// Relative tolerance of the Kepler iteration. C: `RTOL_KEPLER`, `src/ephemeris.c:96`.
const RTOL_KEPLER: f64 = 1E-13;

/// Largest number of Kepler iterations. C: `MAX_ITER_KEPLER`, `src/ephemeris.c:106`.
/// C only writes a trace line when the limit is reached and goes on with the last
/// value; so does this code.
const MAX_ITER_KEPLER: usize = 30;

/// Number of iterations of the clock polynomial. C: `for (i=0;i<2;i++)`,
/// `src/ephemeris.c:201`.
const CLOCK_ITERATIONS: usize = 2;

/// Largest time difference between `toe` and the time for a GPS ephemeris (s). C:
/// `MAXDTOE`, `src/rtklib.h:262`.
const MAXDTOE: f64 = 7200.0;

/// URA values (m) of the GPS URA index 0 to 14 (IS-GPS-200 20.3.3.3.1.1). C: `ura_eph`
/// (`src/rinex.c:141`) and `ura_value` (`src/ephemeris.c:116`); both tables hold the
/// same 15 values.
const URA_VALUES: [f64; 15] = [
    2.4, 3.4, 4.85, 6.85, 9.65, 13.65, 24.0, 48.0, 96.0, 192.0, 384.0, 768.0, 1536.0, 3072.0,
    6144.0,
];

/// Value of the URA index for an unknown or too large URA: the number of table values.
/// C: the loop end `i<15` of `uraindex`, `src/rinex.c:212`.
const URA_UNKNOWN: u8 = 15;

/// URA value (m) that is used for a URA index above 14. C: `SQR(6144.0)`,
/// `src/ephemeris.c:128`.
const URA_MAX_VALUE: f64 = 6144.0;

/// Group delay of a satellite as the broadcast message gives it (s).
///
/// For the Kepler systems C keeps these values in the array `tgd[]` of `eph_t`, and the
/// meaning of each slot depends on the system (`decode_eph`, `src/rinex.c:1197`). GLONASS
/// has its own field `dtaun` in `geph_t` (`decode_geph`, `src/rinex.c:1354`). This type
/// names the values by their meaning. A variant is chosen by the system of the record.
///
/// More variants can be added, so a `match` on this type needs a wildcard arm.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GroupDelay {
    /// TGD (s) of GPS, QZSS and NavIC. C: `tgd[0]`. The state of an SBAS satellite has
    /// `Tgd(0.0)`: no group delay.
    Tgd(f64),
    /// Galileo broadcast group delays (s).
    Galileo {
        /// BGD E5a/E1. C: `tgd[0]`.
        e1_e5a: f64,
        /// BGD E5b/E1. C: `tgd[1]`.
        e1_e5b: f64,
    },
    /// BeiDou broadcast group delays (s).
    BeiDou {
        /// TGD1 B1/B3. C: `tgd[0]`.
        tgd1: f64,
        /// TGD2 B2/B3. C: `tgd[1]`.
        tgd2: f64,
    },
    /// GLONASS group delay.
    Glonass {
        /// The value `dtaun` of the record (s): the time difference between the L2 and
        /// the L1 signal. C takes the negative of `dtaun` times the speed of light as
        /// the group delay (`gettgd`, `src/pntpos.c:86`). `None` when the record has no
        /// known value (older file or RINEX 3.05 unknown marker). Single-frequency
        /// calculation then uses 0. `Some(0.0)` is a known zero delay.
        dtaun: Option<f64>,
    },
}

impl GroupDelay {
    /// The values of the C array `tgd` of `eph_t` that a Kepler record fills:
    /// `[tgd[0], tgd[1]]`. A value that the kind has not is 0, as in C, where a record
    /// starts with zeros (`eph0`, `src/rtcm.c:70`). The GLONASS kind gives `[0.0, 0.0]`:
    /// its `dtaun` is a field of `geph_t` in C, not `tgd`.
    pub fn to_tgd(self) -> [f64; 2] {
        match self {
            GroupDelay::Tgd(tgd) => [tgd, 0.0],
            GroupDelay::Galileo { e1_e5a, e1_e5b } => [e1_e5a, e1_e5b],
            GroupDelay::BeiDou { tgd1, tgd2 } => [tgd1, tgd2],
            GroupDelay::Glonass { .. } => [0.0, 0.0],
        }
    }
}

/// A broadcast ephemeris record with a Kepler orbit: GPS, Galileo, BeiDou, QZSS or NavIC.
/// A record decoded from an RTCM 3 message 1019 with a PRN of 40 or more is of an SBAS
/// satellite, as in C (`src/rtcm3.c:851-852`); its fields have the meaning of GPS.
///
/// This is the C type `eph_t` (`src/rtklib.h`), limited to the fields of these
/// systems. `a` is the semi-major axis (m, the square of the broadcast square root of
/// `a`). All fields of the type `Time` are GPS time, also for BeiDou: the decoder
/// converts the BeiDou times (BDT, 14 s behind GPS time) when it fills the record, as
/// C `decode_eph` does (`src/rinex.c:1272-1280`).
///
/// A field has the meaning that C `decode_eph` gives it (`src/rinex.c:1197-1305`) for
/// the system of the satellite.
#[derive(Clone, Debug, PartialEq)]
pub struct Ephemeris {
    /// Satellite. A record of GLONASS or SBAS gives no results.
    pub satellite: Satellite,
    /// Issue of data of the ephemeris. GPS and QZSS: IODE. Galileo: IODnav. BeiDou: AODE
    /// from a RINEX file (C `decode_eph`, `src/rinex.c:1273`); a record decoded from the
    /// subframes of the D1 or D2 message has `(toc / 720) mod 240` with `toc` in seconds of
    /// the BeiDou week, as in C (`src/rcvraw.c:613` and `793`). A record decoded from RTCM 3
    /// has the IODE of the message for GPS (1019) and QZSS (1044), the IODnav for Galileo
    /// (1045, 1046) and the same `(toc / 720) mod 240` for BeiDou (1042; C
    /// `src/rtcm3.c:1515`). NavIC: IODEC.
    pub iode: i32,
    /// Issue of data of the clock. GPS and QZSS: IODC. BeiDou: AODC. Galileo: not used (0),
    /// except in a record decoded from RTCM 3 (1045, 1046), which has the IODnav, as C sets
    /// `eph.iodc=eph.iode` (`src/rtcm3.c:1370`, `1451`). NavIC: not used (0).
    pub iodc: i32,
    /// Accuracy index. GPS, QZSS, BeiDou and NavIC: the URA index, 0 to 14 (15:
    /// unknown), see [`ura_index`]. Galileo: the SISA index, 0 to 125 (255: unknown or
    /// no accurate prediction), see [`sisa_index`].
    pub sva: u8,
    /// Satellite health of the navigation message; 0 is healthy. The bits depend on the
    /// system; the value is the one of the message.
    pub svh: u32,
    /// Week retained or resolved by the input source. GPS, QZSS, Galileo and NavIC use the
    /// GPS week. BeiDou uses the BDT week, while all [`Time`] fields use GPST. RINEX
    /// retains the record week and adjusts `toe` and `ttr` separately near the record
    /// clock time (C `src/rinex.c:1228-1231`, `1248-1251`, `1272-1280`, `1291-1293`). GPS
    /// and QZSS LNAV, Galileo I/NAV and BeiDou D1/D2 shift the week so `toe` is nearest
    /// the message time, then use that same week for `toc`. Exactly half a week keeps the
    /// message week. Their `ttr` keeps the original message week, so it can differ from
    /// this field. BeiDou uses this nearest-week rule instead of the opposite C rule
    /// (`src/rcvraw.c:614-618`, `802-806`, known difference KB1 of
    /// `rtklib2_formats::navmsg::beidou`). RTCM 3 shifts the week for `toe` near the
    /// decoder time and uses it for `toc` too. A `toe` exactly half a week ahead moves to
    /// the earlier week, while one exactly half a week behind stays in that week (C
    /// `src/rtcm3.c:868-870`).
    pub week: i32,
    /// GPS and QZSS: codes on the L2 channel. Galileo: the data sources (bit 0: I/NAV
    /// E1-B, bit 1: F/NAV E5a-I, bit 2: I/NAV E5b-I, bit 8: the clock is for E5a/E1,
    /// bit 9: the clock is for E5b/E1). A Galileo record decoded from the I/NAV pages of
    /// a u-blox receiver has bits 0 and 9 (C `src/rcvraw.c:336` and `src/rcv/ublox.c:979`).
    /// A record decoded from RTCM 3 has bits 1 and 8 for message 1045 (F/NAV, E5a; C
    /// `src/rtcm3.c:1369`) and bits 0, 2 and 9 for message 1046 (I/NAV, E1 and E5b; C
    /// `src/rtcm3.c:1450`). A GPS (1019) or QZSS (1044) record of RTCM 3 has the 2 bits of
    /// the message. BeiDou: the data source (0: unknown, 1: B1I, 2: B1Q, 3: B2I, 4: B2Q, 5:
    /// B3I, 6: B3Q); a record read from a RINEX file or decoded from the subframes of the D1
    /// or D2 message has 0 (C `src/rinex.c:1200`, `src/rcvraw.c:619` and `807`). NavIC: no
    /// meaning. The meanings are those of C `src/rtklib.h:659-661`.
    pub code: i32,
    /// L2 P data flag (GPS and QZSS). BeiDou: 0 from a RINEX file (the RINEX reader of C
    /// sets it only for GPS and QZSS, `src/rinex.c:1225-1236`), 1 for a record decoded from
    /// the subframes of the D1 message (IGSO and MEO, `src/rcvraw.c:620`) and 2 for one from
    /// the subframes of the D2 message (GEO, `src/rcvraw.c:808`). Other systems: no meaning
    /// (C `src/rtklib.h:662-663`). A record decoded from RTCM 3 has the L2 P data flag of the
    /// message for GPS (1019), always 1 for QZSS (1044; C `src/rtcm3.c:1290`) and 0 for BeiDou
    /// (1042) and Galileo (1045, 1046).
    pub flag: i32,
    /// Time of ephemeris (GPS time).
    pub toe: Time,
    /// Time of clock (GPS time).
    pub toc: Time,
    /// Message time in GPST. Raw navigation messages use the transmission time from the
    /// original message week. RINEX uses the record value adjusted near its clock time.
    /// RTCM 3 uses the decoder time at the frame (C `src/rtcm3.c:873`, `1288`, `1366`,
    /// `1447`, `1522`), which need not be the satellite's transmission time. Its week need
    /// not equal [`Ephemeris::week`].
    pub ttr: Time,
    /// Semi-major axis (m).
    pub a: f64,
    /// Eccentricity.
    pub e: f64,
    /// Inclination at `toe` (rad).
    pub i0: f64,
    /// Longitude of the ascending node at the weekly epoch (rad).
    pub omg0: f64,
    /// Argument of perigee (rad).
    pub omg: f64,
    /// Mean anomaly at `toe` (rad).
    pub m0: f64,
    /// Mean motion difference (rad/s).
    pub deln: f64,
    /// Rate of right ascension (rad/s).
    pub omgd: f64,
    /// Rate of inclination (rad/s).
    pub idot: f64,
    /// Cosine correction to the orbit radius (m).
    pub crc: f64,
    /// Sine correction to the orbit radius (m).
    pub crs: f64,
    /// Cosine correction to the argument of latitude (rad).
    pub cuc: f64,
    /// Sine correction to the argument of latitude (rad).
    pub cus: f64,
    /// Cosine correction to the inclination (rad).
    pub cic: f64,
    /// Sine correction to the inclination (rad).
    pub cis: f64,
    /// Time of ephemeris in the week of the system (s). For BeiDou this is the time of
    /// week in BDT, as the message has it.
    pub toes: f64,
    /// Fit interval (h).
    pub fit: f64,
    /// Clock bias (s).
    pub f0: f64,
    /// Clock drift (s/s).
    pub f1: f64,
    /// Clock drift rate (s/s^2).
    pub f2: f64,
    /// Group delay of the satellite. See [`GroupDelay`].
    pub group_delay: GroupDelay,
}

/// Satellite position and clock from one ephemeris record at one time.
///
/// Raw algorithm coordinates keep source frame, datum and epoch convention.
///
/// ```
/// use rtklib2_core::{coord::EcefPosition, ephemeris::SatPosition};
/// let state = SatPosition {
///     position: EcefPosition::from_raw([1.0, 2.0, 3.0]),
///     clock_bias: 0.0,
///     variance: 0.0,
/// };
/// assert_eq!(state.position.into_array(), [1.0, 2.0, 3.0]);
/// ```
///
/// An ECEF vector cannot replace an ECEF position.
///
/// ```compile_fail,E0308
/// use rtklib2_core::{coord::EcefVector, ephemeris::SatPosition};
/// fn replace(state: &mut SatPosition, vector: EcefVector) {
///     state.position = vector;
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SatPosition {
    /// Satellite position in ECEF (m), in source frame and epoch convention.
    /// Raw output, including non-finite values. No datum conversion or validity check.
    pub position: EcefPosition,
    /// Satellite clock bias without the group delay (s). A Kepler record includes the
    /// relativity correction; a GLONASS or an SBAS record has none (C `geph2pos`,
    /// `src/ephemeris.c:369`; `seph2pos`, `:427`).
    pub clock_bias: f64,
    /// Variance of the position and clock error (m^2).
    pub variance: f64,
}

/// The gravitational constant and the earth angular velocity that C `eph2pos` uses for
/// the system of the record (`src/ephemeris.c:238-242`), or `None` for a system that
/// has no Kepler record.
fn kepler_constants(system: System) -> Option<(f64, f64)> {
    match system {
        System::Galileo => Some((MU_GAL, OMGE_GAL)),
        System::BeiDou => Some((MU_CMP, OMGE_CMP)),
        // C: the default branch gives the GPS values to GPS, QZSS and NavIC.
        System::Gps | System::Qzss | System::Navic => Some((MU_GPS, OMGE)),
        _ => None,
    }
}

impl Ephemeris {
    /// Whether this is a Galileo F/NAV record: bit 1 or bit 8 of `code` is set.
    /// Records of other systems return `false`. C uses this set in `cmpeph` and
    /// `uniqeph` (`src/rtkcmn.c:2964-2966`, `2988-2991`).
    pub fn is_galileo_fnav(&self) -> bool {
        self.satellite.system() == System::Galileo && self.code & GALILEO_FNAV_BITS != 0
    }

    /// Satellite clock bias (s) at `time`, without the relativity correction and
    /// without the group delay. `time` is the time by the satellite clock (GPS time).
    ///
    /// C: `eph2clk`, `src/ephemeris.c:191`. The order of the operations is the one of
    /// C. The function uses the same formula for a record of any system, as C
    /// `eph2clk` does (it has no test of the system, `src/ephemeris.c:191-207`).
    /// A value that is not finite in `time` or in the clock terms gives a result
    /// that is not finite; the function does not panic.
    pub fn clock_bias(&self, time: Time) -> f64 {
        let ts = time - self.toc;
        let mut t = ts;
        for _ in 0..CLOCK_ITERATIONS {
            t = ts - (self.f0 + self.f1 * t + self.f2 * t * t);
        }
        self.f0 + self.f1 * t + self.f2 * t * t
    }

    /// Satellite position, clock bias and variance at `time` (GPS time).
    ///
    /// C: `eph2pos`, `src/ephemeris.c:222`. The order of the floating-point
    /// operations is the one of C. The constants depend on the system: Galileo
    /// (`MU_GAL`, `OMGE_GAL`), BeiDou (`MU_CMP`, `OMGE_CMP`), and GPS, QZSS and NavIC
    /// (`MU_GPS`, `OMGE`, the default branch of C). A BeiDou GEO satellite (PRN 5 or
    /// less, or 59 or more) uses its own rotation (`src/ephemeris.c:264-275`).
    /// The clock bias includes the relativity correction and no group delay. The
    /// variance is [`sisa_variance`] of `sva` for Galileo and [`ura_variance`] of
    /// `sva` for the other systems.
    ///
    /// Gives `None` when `a <= 0` (C writes zeros to the outputs, `src/ephemeris.c:232`)
    /// and for a record of GLONASS or SBAS (these have no Kepler orbit). When `a` is
    /// NaN, C goes on and so does this function: the result then holds NaN. When the
    /// Kepler iteration does not converge in `MAX_ITER_KEPLER` (30) steps, the function
    /// goes on with the last value, as C does (`src/ephemeris.c:245-250`). A NaN or
    /// infinite input gives a result with NaN or infinite values; the function never
    /// panics and always ends.
    pub fn position(&self, time: Time) -> Option<SatPosition> {
        let system = self.satellite.system();
        let (mu, omge) = kepler_constants(system)?;
        if self.a <= 0.0 {
            return None;
        }
        let tk = time - self.toe;
        let m = self.m0 + (math::sqrt(mu / (self.a * self.a * self.a)) + self.deln) * tk;

        let mut ea = m;
        let mut ek = 0.0;
        let mut n = 0;
        while (ea - ek).abs() > RTOL_KEPLER && n < MAX_ITER_KEPLER {
            ek = ea;
            ea -= (ea - self.e * math::sin(ea) - m) / (1.0 - self.e * math::cos(ea));
            n += 1;
        }
        let sin_e = math::sin(ea);
        let cos_e = math::cos(ea);

        let mut u =
            math::atan2(math::sqrt(1.0 - self.e * self.e) * sin_e, cos_e - self.e) + self.omg;
        let mut r = self.a * (1.0 - self.e * cos_e);
        let mut i = self.i0 + self.idot * tk;
        let sin2u = math::sin(2.0 * u);
        let cos2u = math::cos(2.0 * u);
        u += self.cus * sin2u + self.cuc * cos2u;
        r += self.crs * sin2u + self.crc * cos2u;
        i += self.cis * sin2u + self.cic * cos2u;
        let x = r * math::cos(u);
        let y = r * math::sin(u);
        let cosi = math::cos(i);

        let position = if self.satellite.is_beidou_geo() {
            // BeiDou GEO satellite: the orbit is in a frame that is turned by -5 degrees
            let o = self.omg0 + self.omgd * tk - omge * self.toes;
            let sin_o = math::sin(o);
            let cos_o = math::cos(o);
            let xg = x * cos_o - y * cosi * sin_o;
            let yg = x * sin_o + y * cosi * cos_o;
            let zg = y * math::sin(i);
            let sino = math::sin(omge * tk);
            let coso = math::cos(omge * tk);
            [
                xg * coso + yg * sino * COS_5 + zg * sino * SIN_5,
                -xg * sino + yg * coso * COS_5 + zg * coso * SIN_5,
                -yg * SIN_5 + zg * COS_5,
            ]
        } else {
            let o = self.omg0 + (self.omgd - omge) * tk - omge * self.toes;
            let sin_o = math::sin(o);
            let cos_o = math::cos(o);
            [
                x * cos_o - y * cosi * sin_o,
                x * sin_o + y * cosi * cos_o,
                y * math::sin(i),
            ]
        };

        let tk = time - self.toc;
        let mut clock_bias = self.f0 + self.f1 * tk + self.f2 * tk * tk;
        // relativity correction
        clock_bias -= 2.0 * math::sqrt(mu * self.a) * self.e * sin_e / (CLIGHT * CLIGHT);

        let variance = if system == System::Galileo {
            sisa_variance(self.sva)
        } else {
            ura_variance(self.sva)
        };
        Some(SatPosition {
            position: EcefPosition::from_raw(position),
            clock_bias,
            variance,
        })
    }
}

/// Largest time difference between `toe` and the time for a record of `system` (s),
/// without the margin that `select` adds. C: the `MAXDTOE*` constants of
/// `src/rtklib.h:262-268`; the converter picks them in `convnav`,
/// `src/convrnx.c:1113-1121`.
pub fn max_toe_difference(system: System) -> f64 {
    match system {
        System::Gps => MAXDTOE,
        System::Glonass => MAXDTOE_GLO,
        System::Galileo => MAXDTOE_GAL,
        System::Qzss => MAXDTOE_QZS,
        System::BeiDou => MAXDTOE_CMP,
        System::Navic => MAXDTOE_IRN,
        System::Sbas => MAXDTOE_SBS,
    }
}

/// Converts a URA value (m) to the URA index: the first index of the table whose
/// value is not below `ura`, and 15 when there is none (also for NaN).
///
/// C: `uraindex`, `src/rinex.c:209`, with the table `ura_eph` (`src/rinex.c:141`).
/// The table `[2.4, 3.4, 4.85, 6.85, 9.65, 13.65, 24, 48, 96, 192, 384, 768, 1536,
/// 3072, 6144]` is owned here.
pub fn ura_index(ura: f64) -> u8 {
    URA_VALUES
        .iter()
        .position(|&value| value >= ura)
        .and_then(|index| u8::try_from(index).ok())
        .unwrap_or(URA_UNKNOWN)
}

/// Variance (m^2) of the URA index `sva` of GPS, QZSS, BeiDou, NavIC and SBAS: the square
/// of the table value for 0 to 14 and the square of 6144 for a larger index.
///
/// C: `var_uraeph`, `src/ephemeris.c:114`, for every system but Galileo
/// (`src/ephemeris.c:127-128`).
pub fn ura_variance(sva: u8) -> f64 {
    let value = URA_VALUES
        .get(usize::from(sva))
        .copied()
        .unwrap_or(URA_MAX_VALUE);
    value * value
}

/// Rounds half away from zero, as the C function `round` does. The difference
/// `a - floor(a)` is exact for the values of this module.
fn round_half_away(x: f64) -> f64 {
    let a = x.abs();
    let whole = math::floor(a);
    let rounded = if a - whole >= ROUND_HALF {
        whole + 1.0
    } else {
        whole
    };
    if x < 0.0 { -rounded } else { rounded }
}

/// Converts a Galileo SISA value (m) to the SISA index: 255 (unknown or no accurate
/// prediction) for a value below 0 or above 6.0 and for NaN, else the index of the range
/// that holds the value, rounded to the nearest index.
///
/// C: `sisa_index`, `src/rinex.c:226-241`. A NaN gives 255 here; C casts the rounded NaN
/// to `int`, which is not defined.
pub fn sisa_index(sisa: f64) -> u8 {
    // The range test is false for NaN, so NaN gives the unknown index.
    if !(0.0..=SISA_MAX_VALUE).contains(&sisa) {
        return SISA_UNKNOWN;
    }
    let index = if sisa <= SISA_LIMIT_1 {
        round_half_away(sisa / SISA_STEP_1)
    } else if sisa <= SISA_LIMIT_2 {
        round_half_away((sisa - SISA_START_2) / SISA_STEP_2) + f64::from(SISA_LAST_INDEX_1 + 1)
    } else if sisa <= SISA_LIMIT_3 {
        round_half_away((sisa - SISA_START_3) / SISA_STEP_3) + f64::from(SISA_LAST_INDEX_2 + 1)
    } else {
        round_half_away((sisa - SISA_START_4) / SISA_STEP_4) + f64::from(SISA_LAST_INDEX_3 + 1)
    };
    // The index is at most 125 (6.0 gives 125), so the conversion keeps the value.
    index as u8
}

/// SISA value (m) of a Galileo SISA index: the value of its range for 0 to 125, `None`
/// for a larger index (unknown, or no accurate prediction).
///
/// C: `sisa_value`, `src/rinex.c:216-224`; C gives -1.0 where this gives `None`. The
/// index is `u8`, so the C case `sisa<0` (line 218) has no input here. Same ranges:
/// `var_uraeph`, `src/ephemeris.c:120-125`.
pub fn sisa_value(index: u8) -> Option<f64> {
    let step = |first: u8, start: f64, size: f64| start + f64::from(index - first) * size;
    if index <= SISA_LAST_INDEX_1 {
        Some(f64::from(index) * SISA_STEP_1)
    } else if index <= SISA_LAST_INDEX_2 {
        Some(step(SISA_LAST_INDEX_1 + 1, SISA_START_2, SISA_STEP_2))
    } else if index <= SISA_LAST_INDEX_3 {
        Some(step(SISA_LAST_INDEX_2 + 1, SISA_START_3, SISA_STEP_3))
    } else if index <= SISA_LAST_INDEX_4 {
        Some(step(SISA_LAST_INDEX_3 + 1, SISA_START_4, SISA_STEP_4))
    } else {
        None
    }
}

/// Variance (m^2) of the Galileo SISA index: the square of the SISA value of the index
/// for 0 to 125 and the square of 500 m (no accurate prediction) for a larger index.
///
/// C: `var_uraeph`, `src/ephemeris.c:114`, for a Galileo satellite.
pub fn sisa_variance(index: u8) -> f64 {
    let value = sisa_value(index).unwrap_or(STD_GAL_NAPA);
    value * value
}

/// Navigation data: the broadcast ephemeris records and the ionosphere parameters.
///
/// [`Navigation::new`] sorts the records and removes duplicates (see there for the
/// known difference D11 from C `uniqeph`); [`Navigation::insert`] and
/// [`Navigation::merge`] add records with the same rules.
/// [`Navigation::replace_ephemerides`] keeps a decoder snapshot in its given order;
/// the next [`Navigation::insert`] or merge restores the sorted, unique list.
/// [`Navigation::select`] chooses the record for a satellite and a time as C
/// `seleph` does, and [`Navigation::satellite_state`] gives the satellite position
/// and clock at the signal transmission time as C `satposs` does.
///
/// GLONASS records are a second list, [`GlonassEphemeris`], with the same kind of rules
/// (C `cmpgeph`, `uniqgeph`, `selgeph`): [`Navigation::insert_glonass`],
/// [`Navigation::glonass_ephemerides`], [`Navigation::select_glonass`] and
/// [`Navigation::glonass_channel`].
///
/// SBAS records are a third list, [`SbasEphemeris`], with the order of C `cmpseph` and the
/// duplicate key of C `uniqseph`: [`Navigation::insert_sbas`] and
/// [`Navigation::sbas_ephemerides`]. [`Navigation::select_sbas`] chooses an SBAS record for a
/// time. A store that a decoder fills takes its SBAS list in the order of the decoder with
/// [`Navigation::replace_sbas`].
///
/// The example builds the record of GPS satellite 3 from the navigation file
/// `testdata/rinex/07590920.05n` (lines 21 to 28) and gets the satellite state for
/// the epoch 2005/04/02 00:00:00 with a pseudorange of 24767686.375 m. The expected
/// values are the line `4 satposs: 3,...` of `testdata/reference/spp_gps_0759_trace.txt`.
///
/// ```
/// use rtklib2_core::ephemeris::{Ephemeris, GroupDelay, Navigation};
/// use rtklib2_core::sat::{Satellite, System};
/// use rtklib2_core::time::{CalendarFields, Time};
///
/// let toc = Time::from_calendar(CalendarFields::from_raw([2005.0, 4.0, 2.0, 0.0, 0.0, 0.0]))?;
/// let sqrt_a = 5.153730749130E+03;
/// let eph = Ephemeris {
///     satellite: Satellite::new(System::Gps, 3)?,
///     iode: 83,
///     iodc: 595,
///     sva: 0,
///     svh: 0,
///     week: 1316,
///     code: 1,
///     flag: 0,
///     toe: Time::from_gps_week(1316, 5.184000000000E+05)?.adjust_week(toc),
///     toc,
///     ttr: Time::from_gps_week(1316, 5.112180000000E+05)?.adjust_week(toc),
///     a: sqrt_a * sqrt_a,
///     e: 6.735791102980E-03,
///     i0: 9.274337998890E-01,
///     omg0: 5.354931929380E-01,
///     omg: 6.038989687590E-01,
///     m0: 2.471116819930E+00,
///     deln: 5.376652456590E-09,
///     omgd: -8.278916219240E-09,
///     idot: -1.525063547670E-10,
///     crc: 2.158750000000E+02,
///     crs: 1.968750000000E+01,
///     cuc: 1.018866896630E-06,
///     cus: 7.564201951030E-06,
///     cic: -1.005828380580E-07,
///     cis: -6.519258022310E-08,
///     toes: 5.184000000000E+05,
///     fit: 0.0,
///     f0: 9.673088788990E-05,
///     f1: 3.069544618480E-12,
///     f2: 0.0,
///     group_delay: GroupDelay::Tgd(-4.190951585770E-09),
/// };
/// let nav = Navigation::new(vec![eph], None);
///
/// let epoch = Time::from_calendar(CalendarFields::from_raw([2005.0, 4.0, 2.0, 0.0, 0.0, 0.0]))?;
/// let state = nav
///     .satellite_state(Satellite::new(System::Gps, 3)?, epoch, 24767686.375)
///     .expect("an ephemeris for G03");
/// // trace line 4: rs=-24595184.341 -10320589.582 1244218.674
/// assert!((state.position.x_m() - -24595184.341).abs() < 1e-3);
/// assert!((state.position.y_m() - -10320589.582).abs() < 1e-3);
/// assert!((state.position.z_m() - 1244218.674).abs() < 1e-3);
/// // trace line 4: dts=96721.355 (ns), var=5.760
/// assert!((state.clock_bias * 1e9 - 96721.355).abs() < 1e-3);
/// assert!((state.variance - 5.76).abs() < 1e-3);
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
#[derive(Clone, Debug)]
pub struct Navigation {
    ephemerides: Vec<Ephemeris>,
    ephemerides_sorted: bool,
    glonass: Vec<GlonassEphemeris>,
    sbas: Vec<SbasEphemeris>,
    klobuchar: Option<Klobuchar>,
    index: Option<NavigationIndex>,
}

/// Source indices in satellite order, then source order. Only live stores build it.
#[derive(Clone, Debug, Default)]
struct NavigationIndex {
    ephemerides: Vec<usize>,
    glonass: Vec<usize>,
    sbas: Vec<usize>,
}

/// All records for ordinary storage; one satellite's source indices for live storage.
fn records_for<'a, T>(
    records: &'a [T],
    index: Option<&'a [usize]>,
    satellite: Satellite,
    key: impl Fn(&T) -> Satellite,
) -> impl Iterator<Item = &'a T> {
    let (all, selected) = match index {
        None => (records, &[][..]),
        Some(index) => (&[][..], satellite_indices(records, index, satellite, key)),
    };
    all.iter().chain(selected.iter().map(|&i| &records[i]))
}

fn satellite_indices<'a, T>(
    records: &[T],
    index: &'a [usize],
    satellite: Satellite,
    key: impl Fn(&T) -> Satellite,
) -> &'a [usize] {
    let start = index.partition_point(|&i| key(&records[i]) < satellite);
    let end = index.partition_point(|&i| key(&records[i]) <= satellite);
    &index[start..end]
}

/// Kepler selection windows. Shared by selection and live retention.
fn kepler_limit(system: System) -> Option<f64> {
    match system {
        System::Gps => Some(MAXDTOE + MAXDTOE_MARGIN),
        System::Galileo => Some(MAXDTOE_GAL),
        System::Qzss => Some(MAXDTOE_QZS + MAXDTOE_MARGIN),
        System::BeiDou => Some(MAXDTOE_CMP + MAXDTOE_MARGIN),
        System::Navic => Some(MAXDTOE_IRN + MAXDTOE_MARGIN),
        _ => None,
    }
}

impl PartialEq for Navigation {
    fn eq(&self, other: &Self) -> bool {
        self.ephemerides == other.ephemerides
            && self.glonass == other.glonass
            && self.sbas == other.sbas
            && self.klobuchar == other.klobuchar
    }
}

/// Satellite state at the signal transmission time, from [`Navigation::satellite_state`].
///
/// Geodetic fields cannot replace ECEF position.
///
/// ```compile_fail,E0308
/// use rtklib2_core::{coord::Geodetic, ephemeris::SatState};
/// fn replace(state: &mut SatState, geodetic: Geodetic) {
///     state.position = geodetic;
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SatState {
    /// Signal transmission time by the satellite clock corrected for the clock bias
    /// (GPS time).
    pub transmit_time: Time,
    /// Satellite position in ECEF at transmission time (m), in source frame convention.
    /// Raw output. Source datum and epoch stay intact. No validity check here.
    pub position: EcefPosition,
    /// Satellite velocity in ECEF (m/s). It is the difference of the positions at the
    /// transmission time and 1 ms later, divided by 1 ms, as in C `ephpos`
    /// (`src/ephemeris.c:587-588`).
    pub velocity: [f64; 3],
    /// Satellite clock bias without the group delay (s). A Kepler record includes the
    /// relativity correction; a GLONASS or an SBAS record has none (C `geph2pos`,
    /// `src/ephemeris.c:369`; `seph2pos`, `:427`).
    pub clock_bias: f64,
    /// Satellite clock drift (s/s). It is the difference of the clock biases at the
    /// transmission time and 1 ms later, divided by 1 ms, as in C `ephpos`
    /// (`src/ephemeris.c:589`).
    pub clock_drift: f64,
    /// Variance of the position and clock error (m^2).
    pub variance: f64,
    /// Satellite health of the selected record; 0 is healthy.
    pub health: u32,
    /// Group delay of the first record of the satellite in the order of the store
    /// (earliest `ttr` in sorted mode; given order for a decoder snapshot; for GLONASS
    /// earliest `tof`), as C `gettgd` takes it (`src/pntpos.c:78-94`). It is not the group
    /// delay of the record that [`Navigation::select`] (for GLONASS
    /// [`Navigation::select_glonass`]) chose for the time.
    ///
    /// For a store that grows during a live session (see [`Navigation::insert`]) it is
    /// the earliest record that the store holds at the time of the call.
    ///
    /// For a GLONASS satellite it is [`GroupDelay::Glonass`] with the `dtaun` of the first
    /// GLONASS record of the satellite (see [`Navigation::insert_glonass`]), as C `gettgd`
    /// does (`src/pntpos.c:82-86`).
    ///
    /// For an SBAS satellite it is `GroupDelay::Tgd(0.0)`: C `prange` reads no group delay for
    /// SBAS (`src/pntpos.c:190`).
    pub group_delay: GroupDelay,
}

/// Order of two records as C `cmpeph` (`src/rtkcmn.c:2958`): whole seconds of `ttr`,
/// then of `toe`, then the satellite, then for Galileo the set of the data source.
fn compare_ephemeris(a: &Ephemeris, b: &Ephemeris) -> Ordering {
    a.ttr
        .secs()
        .cmp(&b.ttr.secs())
        .then_with(|| a.toe.secs().cmp(&b.toe.secs()))
        .then_with(|| a.satellite.cmp(&b.satellite))
        .then_with(|| a.is_galileo_fnav().cmp(&b.is_galileo_fnav()))
}

/// The key that makes two records duplicates (known difference D11): the satellite, the
/// whole seconds of `toe`, `iode` and the Galileo set.
fn duplicate_key(eph: &Ephemeris) -> (Satellite, i64, i32, bool) {
    (
        eph.satellite,
        eph.toe.secs(),
        eph.iode,
        eph.is_galileo_fnav(),
    )
}

/// Order of two GLONASS records as C `cmpgeph` (`src/rtkcmn.c:3008-3013`): whole seconds
/// of `tof`, then of `toe`, then the satellite.
fn compare_glonass(a: &GlonassEphemeris, b: &GlonassEphemeris) -> Ordering {
    a.tof
        .secs()
        .cmp(&b.tof.secs())
        .then_with(|| a.toe.secs().cmp(&b.toe.secs()))
        .then_with(|| a.satellite.cmp(&b.satellite))
}

/// The key that makes two GLONASS records duplicates (known difference D11): the
/// satellite, the whole seconds of `toe` and `svh`. C: `src/rtkcmn.c:3027-3029`.
fn glonass_duplicate_key(eph: &GlonassEphemeris) -> (Satellite, i64, u32) {
    (eph.satellite, eph.toe.secs(), eph.svh)
}

/// Order of two SBAS records as C `cmpseph` (`src/rtkcmn.c:3046-3051`): whole seconds
/// of `tof`, then of `t0`, then the satellite.
fn compare_sbas(a: &SbasEphemeris, b: &SbasEphemeris) -> Ordering {
    a.tof
        .secs()
        .cmp(&b.tof.secs())
        .then_with(|| a.t0.secs().cmp(&b.t0.secs()))
        .then_with(|| a.satellite.cmp(&b.satellite))
}

/// The key that makes two SBAS records duplicates (known difference D11): the satellite
/// and the whole seconds of `t0`. C: `src/rtkcmn.c:3065-3066`.
fn sbas_duplicate_key(eph: &SbasEphemeris) -> (Satellite, i64) {
    (eph.satellite, eph.t0.secs())
}

/// Sorts `records` with `compare` (a stable sort) and removes every record whose `key`
/// a record before it has. Used for every kind of record.
fn sort_unique<T, K: Ord>(
    records: &mut Vec<T>,
    compare: impl Fn(&T, &T) -> Ordering,
    key: impl Fn(&T) -> K,
) {
    records.sort_by(&compare);
    let mut seen = BTreeSet::new();
    records.retain(|record| seen.insert(key(record)));
}

/// Adds `record` to the sorted and unique list `records`: it goes after the records with
/// an equal sort key. When the list holds a record with the same `key`, the one that
/// sorts first stays, and for equal sort keys the one that was held.
fn insert_unique<T, K: PartialEq>(
    records: &mut Vec<T>,
    record: T,
    compare: impl Fn(&T, &T) -> Ordering,
    key: impl Fn(&T) -> K,
) -> bool {
    let record_key = key(&record);
    if let Some(index) = records.iter().position(|held| key(held) == record_key) {
        if compare(&records[index], &record) != Ordering::Greater {
            return false;
        }
        records.remove(index);
    }
    let place = records.partition_point(|held| compare(held, &record) != Ordering::Greater);
    records.insert(place, record);
    true
}

/// The satellite state from the position and clock at the transmission time and 1 ms
/// later: velocity and clock drift are the differences divided by 1 ms (C `ephpos`,
/// `src/ephemeris.c:587-589`).
fn difference_state(
    transmit_time: Time,
    state: SatPosition,
    later: SatPosition,
    health: u32,
    group_delay: GroupDelay,
) -> SatState {
    let mut velocity = [0.0; 3];
    for ((v, now), next) in velocity
        .iter_mut()
        .zip(state.position.as_array())
        .zip(later.position.as_array())
    {
        *v = (next - now) / VELOCITY_STEP;
    }
    SatState {
        transmit_time,
        position: state.position,
        velocity,
        clock_bias: state.clock_bias,
        clock_drift: (later.clock_bias - state.clock_bias) / VELOCITY_STEP,
        variance: state.variance,
        health,
        group_delay,
    }
}

/// The record of `satellite` whose time (`key` gives the satellite and the time of a
/// record) is nearest to `time`, at most `tmax` away. The search of C `selgeph` with
/// `iode=-1` and of `selseph` (`src/ephemeris.c:481-487`, `505-509`): `tmin` starts at
/// `tmax + 1.0` (`475`, `499`) and a record at a distance of at most `tmin` takes the
/// place of the one before (`t<=tmin`), so on a tie the later record of the list wins. A
/// NaN distance finds nothing.
fn select_nearest<'a, T>(
    records: impl Iterator<Item = &'a T>,
    satellite: Satellite,
    time: Time,
    tmax: f64,
    key: impl Fn(&T) -> (Satellite, Time),
) -> Option<&'a T> {
    let mut tmin = tmax + 1.0;
    let mut selected = None;
    for record in records {
        let (held, reference) = key(record);
        if held != satellite {
            continue;
        }
        let t = (reference - time).abs();
        if t > tmax {
            continue;
        }
        if t <= tmin {
            selected = Some(record);
            tmin = t;
        }
    }
    selected
}

impl Navigation {
    /// Makes the container from the records and the ionosphere parameters.
    ///
    /// C: `cmpeph` and `uniqeph`, `src/rtkcmn.c:2958-3006`. The records are sorted
    /// (stable sort) by the whole seconds of `ttr`, then of `toe`, then by satellite,
    /// then, for Galileo, by the set (a `code` with bit 1 or bit 8 set is the F/NAV set 1,
    /// else the I/NAV set 0). A record is a duplicate of another when both have the
    /// same satellite, the same whole seconds of `toe`, the same `iode` and, for
    /// Galileo, the same set. Of two duplicates the one that sorts first stays: the one
    /// with the earlier `ttr`.
    ///
    /// An empty list is allowed. The container made here holds no GLONASS and no SBAS
    /// record; they are added with [`Navigation::insert_glonass`] and
    /// [`Navigation::insert_sbas`].
    ///
    /// Known difference D11 from C. C `uniqeph` sorts all records of all satellites in
    /// one list and compares each record only with the last record that it kept
    /// (`src/rtkcmn.c:2980-2993`). Two duplicates with any record between them in the
    /// sorted list that C kept (a record of another satellite, or of the same satellite
    /// with another `toe`, `iode` or set) both stay in C. This code removes the later
    /// one. So the list does not depend on the order in which records are added with
    /// [`Navigation::insert`] and [`Navigation::merge`], with the exception named
    /// below. On the STR1 navigation file
    /// C keeps 3010 records and this code keeps 3002; the 8 more removed records are
    /// the later twins of Galileo I/NAV pairs, they have the same clock, orbit, SISA and
    /// health as the record that stays, and they do not change the satellite state.
    ///
    /// Known difference K9 from C. C `cmpeph` casts the difference of the seconds to
    /// `int` (`src/rtkcmn.c:2961-2962`), which wraps for a difference of
    /// 2^31 s or more (about 68 years); this code compares the seconds exactly. C `uniqeph`
    /// sorts with `qsort` (`src/rtkcmn.c:2978`), which is not stable; this sort is,
    /// so records with equal sort keys keep the order of the input. The Galileo set is
    /// part of the key (`src/rtkcmn.c:2964-2968`).
    ///
    /// Dependence on the order of the input: only records with equal sort keys. They keep
    /// the order in which they were given, and when two of them are duplicates the one
    /// given first stays. [`Navigation::insert`] and [`Navigation::merge`] follow the
    /// same order (the records of `self` come first).
    pub fn new(mut ephemerides: Vec<Ephemeris>, klobuchar: Option<Klobuchar>) -> Navigation {
        sort_unique(&mut ephemerides, compare_ephemeris, duplicate_key);
        Navigation {
            ephemerides,
            ephemerides_sorted: true,
            glonass: Vec::new(),
            sbas: Vec::new(),
            klobuchar,
            index: None,
        }
    }

    /// Adds one record. It goes to its place in the order of [`Navigation::new`] (after
    /// the records with an equal sort key). When the store holds a duplicate of it (the
    /// rule of [`Navigation::new`], known difference D11), the record that sorts
    /// first stays and the other one is dropped; for two duplicates with equal sort keys
    /// the one that was added first stays.
    ///
    /// The list of a chain of `insert` calls is the list that [`Navigation::new`]
    /// makes from the same records in the same order; see there for the dependence on
    /// the order. The function is meant for a live decoder
    /// that adds a record when a message is complete. It needs time linear in the number
    /// of records.
    pub fn insert(&mut self, ephemeris: Ephemeris) {
        self.index = None;
        if !self.ephemerides_sorted {
            sort_unique(&mut self.ephemerides, compare_ephemeris, duplicate_key);
            self.ephemerides_sorted = true;
        }
        insert_unique(
            &mut self.ephemerides,
            ephemeris,
            compare_ephemeris,
            duplicate_key,
        );
    }

    /// Adds one GLONASS record. It goes to its place in the order of C `cmpgeph`
    /// (`src/rtkcmn.c:3008-3013`): whole seconds of `tof`, then of `toe`, then the
    /// satellite; the order is stable and the seconds are compared exactly (known
    /// difference K9, as in [`Navigation::new`]). A record goes after the records with an
    /// equal sort key.
    ///
    /// Known difference K9 from C. C `cmpgeph` casts the difference of the seconds of `tof`
    /// (and of `toe`) to `int` (`src/rtkcmn.c:3010-3011`), which wraps for a difference of
    /// 2^31 s or more, and C sorts with `qsort`, which is not stable
    /// (`src/rtkcmn.c:3024`). This code compares the seconds exactly and keeps the order of
    /// the input for equal sort keys.
    ///
    /// A record is a duplicate of a held record when both have the same satellite, the
    /// same whole seconds of `toe` and the same `svh`; of the two, the one that sorts
    /// first stays (the one with the earlier `tof`), and for equal sort keys the one that
    /// was added first. This is known difference D11 of [`Navigation::new`] with the key
    /// of C `uniqgeph`. C `uniqgeph` compares each record only with the last record that
    /// it kept (`src/rtkcmn.c:3026-3031`); two duplicates with any record between them
    /// that C kept both stay in C, and only the earlier one stays here. So the list does
    /// not depend on the order in which the records are added, with the exception of
    /// records that have equal sort keys: see [`Navigation::new`].
    ///
    /// [`Navigation::new`] takes no GLONASS records; a decoder adds them with this
    /// function, and [`Navigation::merge`] joins two containers with the same rule.
    pub fn insert_glonass(&mut self, ephemeris: GlonassEphemeris) {
        self.index = None;
        insert_unique(
            &mut self.glonass,
            ephemeris,
            compare_glonass,
            glonass_duplicate_key,
        );
    }

    /// Adds one SBAS record. It goes to its place in the order of C `cmpseph`
    /// (`src/rtkcmn.c:3046-3051`): whole seconds of `tof`, then of `t0`, then the
    /// satellite. A record goes after the records with an equal sort key.
    ///
    /// Known difference K9 from C. C `cmpseph` casts the difference of the seconds of `tof`
    /// (and of `t0`) to `int` (`src/rtkcmn.c:3048-3049`), which wraps for a difference of
    /// 2^31 s or more, and C sorts with `qsort`, which is not stable
    /// (`src/rtkcmn.c:3062`). This code compares the seconds exactly and keeps the order of
    /// the input for equal sort keys.
    ///
    /// A record is a duplicate of a held record when both have the same satellite and the
    /// same whole seconds of `t0`; of the two, the one that sorts first stays (the one with
    /// the earlier `tof`), and for equal sort keys the one that was added first. This is
    /// known difference D11 of [`Navigation::new`] with the key of C `uniqseph`. C
    /// `uniqseph` compares each record only with the last record that it kept
    /// (`src/rtkcmn.c:3064-3069`); two duplicates with any record between them that C kept
    /// both stay in C, and only the earlier one stays here.
    ///
    /// [`Navigation::select_sbas`] reads the list in this order: of two records at the same
    /// distance from the time, the later one wins. So D11 can change the record of a time:
    /// when C keeps two duplicates (see above) with the same `t0` that differ in other
    /// values, `selseph` takes the later one, and only the earlier one stays here.
    pub fn insert_sbas(&mut self, ephemeris: SbasEphemeris) {
        self.index = None;
        insert_unique(&mut self.sbas, ephemeris, compare_sbas, sbas_duplicate_key);
    }

    /// Adds all records of `other` with the rules of [`Navigation::new`]: the result is
    /// the list that `new` makes from the records of `self` followed by those of `other`.
    /// The GLONASS and the SBAS records are joined the same way, with the rules of
    /// [`Navigation::insert_glonass`] and [`Navigation::insert_sbas`]. When `other` has no
    /// SBAS record, the SBAS list of `self` stays as it is, also in the order that
    /// [`Navigation::replace_sbas`] gave. The Klobuchar parameters of `other` replace those of
    /// `self` when `other` has some; otherwise `self` keeps its own.
    ///
    /// C reads the navigation files one after the other (`readobsnav`,
    /// `src/postpos.c:749-770`, calls `readrnxt`, `src/rinex.c:1782-1809`) and each
    /// header with ionosphere parameters overwrites `ion_gps` (`decode_navh`,
    /// `src/rinex.c:530-553`), so the last file that has them wins. C writes the four
    /// alpha values and the four beta values apart; this container holds one set of
    /// both, so a set of `other` replaces the whole set of `self`.
    pub fn merge(&mut self, other: Navigation) {
        self.index = None;
        let mut all = core::mem::take(&mut self.ephemerides);
        all.extend(other.ephemerides);
        sort_unique(&mut all, compare_ephemeris, duplicate_key);
        self.ephemerides = all;
        self.ephemerides_sorted = true;
        let mut all = core::mem::take(&mut self.glonass);
        all.extend(other.glonass);
        sort_unique(&mut all, compare_glonass, glonass_duplicate_key);
        self.glonass = all;
        if !other.sbas.is_empty() {
            let mut all = core::mem::take(&mut self.sbas);
            all.extend(other.sbas);
            sort_unique(&mut all, compare_sbas, sbas_duplicate_key);
            self.sbas = all;
        }
        if other.klobuchar.is_some() {
            self.klobuchar = other.klobuchar;
        }
    }

    /// Kepler records: sorted and unique, or in decoder order after
    /// [`Navigation::replace_ephemerides`].
    pub fn ephemerides(&self) -> &[Ephemeris] {
        &self.ephemerides
    }

    /// The GLONASS records after sorting and removal of duplicates.
    pub fn glonass_ephemerides(&self) -> &[GlonassEphemeris] {
        &self.glonass
    }

    /// The SBAS records: after sorting and removal of duplicates, or in the order that
    /// [`Navigation::replace_sbas`] gave.
    pub fn sbas_ephemerides(&self) -> &[SbasEphemeris] {
        &self.sbas
    }

    /// The Klobuchar ionosphere parameters, when known.
    pub fn klobuchar(&self) -> Option<&Klobuchar> {
        self.klobuchar.as_ref()
    }

    /// Selects the ephemeris of `satellite` for `time`.
    ///
    /// C: `seleph` with `iode=-1`, `src/ephemeris.c:432`. A record is a candidate
    /// when `|toe - time|` is at most the limit of the system: GPS 7201 s, QZSS 7201 s,
    /// BeiDou 21601 s and NavIC 7201 s (the limit of the system plus 1 s), and Galileo 14400 s
    /// (`MAXDTOE_GAL`, no `+1.0`). A Galileo record is only a candidate when its `toe`
    /// is before `time` (C skips a record with `timediff(nav->eph[i].toe,time)>=0.0`,
    /// `src/ephemeris.c:458`).
    /// The candidate with the smallest difference wins; on a tie the later record of the
    /// list wins, including decoder snapshot order. C `seleph` can choose between Galileo
    /// I/NAV and F/NAV records (`getseleph`); `rnx2rtkp` never sets this choice, and here
    /// it is fixed to "any record" (`0`). Gives `None` when there is no candidate, when
    /// `time` is NaN, and for GLONASS and SBAS ([`Navigation::select_glonass`] and
    /// [`Navigation::select_sbas`] serve them).
    pub fn select(&self, satellite: Satellite, time: Time) -> Option<&Ephemeris> {
        let system = satellite.system();
        let tmax = kepler_limit(system)?;
        // C: `tmin=tmax+1.0`, `src/ephemeris.c:449`
        let mut tmin = tmax + 1.0;
        let mut selected = None;
        for eph in self.kepler_records(satellite) {
            if eph.satellite != satellite {
                continue;
            }
            if system == System::Galileo && eph.toe - time >= 0.0 {
                continue;
            }
            let t = (eph.toe - time).abs();
            if t > tmax {
                continue;
            }
            if t <= tmin {
                selected = Some(eph);
                tmin = t;
            }
        }
        selected
    }

    /// Selects the GLONASS record of `satellite` for `time`.
    ///
    /// C: `selgeph` with `iode=-1`, `src/ephemeris.c:473-495`. A record is a candidate
    /// when `|toe - time|` is at most 1800 s (`MAXDTOE_GLO`, `src/rtklib.h:266`, no
    /// `+1.0`). The candidate with the smallest difference wins; on a tie the later
    /// record of the sorted list wins (`t<=tmin`, `src/ephemeris.c:486`). Gives `None` when
    /// there is no candidate, when `time` is NaN, and for a satellite that is not a
    /// GLONASS satellite.
    pub fn select_glonass(&self, satellite: Satellite, time: Time) -> Option<&GlonassEphemeris> {
        if satellite.system() != System::Glonass {
            return None;
        }
        select_nearest(
            self.glonass_records(satellite),
            satellite,
            time,
            MAXDTOE_GLO,
            |eph| (eph.satellite, eph.toe),
        )
    }

    /// Selects the SBAS record of `satellite` for `time`.
    ///
    /// C: `selseph`, `src/ephemeris.c:497-515`. A record is a candidate when `|t0 - time|`
    /// is at most 360 s (`MAXDTOE_SBS`, `src/rtklib.h:268`, no `+1.0`). The candidate with
    /// the smallest difference wins; on a tie the later record of the list wins
    /// (`t<=tmin`, `src/ephemeris.c:508`), so the order of the list decides a tie: the
    /// order of C `cmpseph` for [`Navigation::insert_sbas`], the given order for
    /// [`Navigation::replace_sbas`]. Gives `None` when there is no candidate, when `time`
    /// is NaN, and for a satellite that is not an SBAS satellite.
    pub fn select_sbas(&self, satellite: Satellite, time: Time) -> Option<&SbasEphemeris> {
        if satellite.system() != System::Sbas {
            return None;
        }
        let records = records_for(
            &self.sbas,
            self.index.as_ref().map(|index| index.sbas.as_slice()),
            satellite,
            |eph| eph.satellite,
        );
        select_nearest(records, satellite, time, MAXDTOE_SBS, |eph| {
            (eph.satellite, eph.t0)
        })
    }

    /// Replaces the SBAS list with `records`, in the given order, with no sort and no
    /// removal of duplicates.
    ///
    /// For the store of a decoder that keeps the SBAS records as C keeps them in
    /// `nav->seph`: the current record of each PRN 120 to 158, then the previous ones
    /// (`src/rcvraw.c:1347-1360`, `src/sbas.c:263-264`). C selects from that array with
    /// `selseph`, where on a tie the later record of the array wins (see
    /// [`Navigation::select_sbas`]); [`Navigation::insert_sbas`] sorts by `cmpseph` and can
    /// give the other record on a tie. [`Navigation::merge`] with a store that has SBAS
    /// records sorts the list again; a merge with a store that has none keeps it.
    pub fn replace_sbas(&mut self, records: Vec<SbasEphemeris>) {
        self.index = None;
        self.sbas = records;
    }

    /// Replaces Kepler records in given order, without sorting or removing duplicates.
    ///
    /// A decoder snapshot follows C `nav.eph`: primary records in satellite order,
    /// then Galileo F/NAV records (`src/rtcm3.c:1374`, `1455`). A tie in
    /// [`Navigation::select`] uses the later record; first-record group delay uses
    /// the first (`src/ephemeris.c:451-462`, `src/pntpos.c:89-92`).
    /// [`Navigation::insert`] normalizes this list once before adding a record;
    /// [`Navigation::merge`] also restores the sorted, unique contract of `new`.
    /// Cloning keeps the given order and mode.
    pub fn replace_ephemerides(&mut self, records: Vec<Ephemeris>) {
        self.index = None;
        self.ephemerides = records;
        self.ephemerides_sorted = false;
    }

    /// The frequency channel number of a GLONASS satellite: the channel of the first
    /// record of the satellite in the order of the store (the earliest `tof`), as C
    /// `sat2freq` takes it (`src/rtkcmn.c:772-779`). It is not the channel of the record
    /// that [`Navigation::select_glonass`] chooses for a time.
    ///
    /// Gives `None` for a satellite of another system, also when a record with that
    /// satellite was inserted (C tests the system, `src/rtkcmn.c:772`): it has no channel.
    /// Gives `None` for a GLONASS satellite that has no record. C then uses the channel of
    /// the header line `GLONASS SLOT / FRQ #` (`src/rtkcmn.c:780-782`); the container does
    /// not hold it.
    pub fn glonass_channel(&self, satellite: Satellite) -> Option<i32> {
        if satellite.system() != System::Glonass {
            return None;
        }
        self.glonass_records(satellite)
            .find(|held| held.satellite == satellite)
            .map(|held| held.channel)
    }

    /// Satellite state at the signal transmission time for one observation.
    ///
    /// C: `satposs`, `src/ephemeris.c:781`, for one satellite and broadcast
    /// ephemeris, with `ephpos` (`src/ephemeris.c:548`). `time` is the observation time; it is
    /// also the time `teph` that selects the record. [`Navigation::satellite_state_at`] takes
    /// the time that selects the record apart. `pseudorange` is a pseudorange (m). The steps
    /// are those of C: the transmission time `t = time - pseudorange / CLIGHT`; the clock bias
    /// `dt` of [`Ephemeris::clock_bias`] at `t`; `t = t - dt`; then [`Ephemeris::position`] at
    /// `t` and 1 ms later, which give the velocity and the clock drift (this is the path of a
    /// Kepler record; GLONASS and SBAS are below). One selection serves all steps; C selects
    /// several times with the same arguments and gets the same record.
    ///
    /// The group delay is the one of the first record of the satellite in the order of
    /// the store, as C `gettgd` takes it, and none for SBAS; see [`SatState::group_delay`].
    ///
    /// A GLONASS satellite uses [`Navigation::select_glonass`], the clock
    /// [`GlonassEphemeris::clock_bias`] for the transmission time and
    /// [`GlonassEphemeris::position`] for the position (C `ephclk` and `ephpos`,
    /// `src/ephemeris.c:534-538` and `571-577`); its `variance` is 25 m^2. A GLONASS record
    /// whose absolute `taun` is above 1 gives no state (`src/ephemeris.c:536`). The GLONASS
    /// list is searched for a GLONASS satellite only; a [`GlonassEphemeris`] that holds
    /// another satellite is never used, and the Kepler list is not searched for GLONASS.
    ///
    /// An SBAS satellite uses [`Navigation::select_sbas`], the clock
    /// [`SbasEphemeris::clock_bias`] for the transmission time and [`SbasEphemeris::position`]
    /// for the position (C `ephclk` and `ephpos`, `src/ephemeris.c:539-542` and `578-584`);
    /// its `variance` is that of the URA index of the record. The SBAS list is searched for an
    /// SBAS satellite only; a Kepler record of an SBAS satellite is never used.
    ///
    /// Gives `None` when [`Navigation::select`] (for a GLONASS satellite
    /// [`Navigation::select_glonass`], for an SBAS satellite [`Navigation::select_sbas`])
    /// finds no record, when a GLONASS record has an absolute `taun` above 1 and when a Kepler
    /// record has `a <= 0`. A pseudorange that is NaN or infinite gives a state with NaN
    /// values; the function does not panic.
    ///
    /// C `satposs` takes the first non-zero pseudorange of the satellite and gives no
    /// state for a satellite that has none (`src/ephemeris.c:797-801`). This function
    /// computes a state for any value: with 0.0 it gives the state at `time`. The
    /// caller chooses the pseudorange (for example with
    /// [`SatObs::transmission_pseudorange`](crate::obs::SatObs::transmission_pseudorange), the
    /// rule of C)
    /// and skips a satellite that has none.
    ///
    /// Known difference K2 from C: C recomputes the clock with the broadcast clock
    /// when the clock bias from the position step is exactly 0.0, and then writes the
    /// variance `STD_BRDCCLK^2` to the first element `var[0]` instead of the element
    /// of the satellite (`src/ephemeris.c:833-837`). That branch is not ported. For a
    /// record with `a <= 0` C gives a zero position and takes the same branch; this
    /// function gives `None`. A GLONASS record takes the same branch in C when its clock bias
    /// `-taun + gamn * t` is exactly 0.0; it is not ported either. An SBAS record takes the
    /// same branch in C when its clock bias `af0 + af1 * t` is exactly 0.0 (for example a
    /// record with `af0` and `af1` both 0); it is not ported either.
    pub fn satellite_state(
        &self,
        satellite: Satellite,
        time: Time,
        pseudorange: f64,
    ) -> Option<SatState> {
        self.satellite_state_at(satellite, time, time, pseudorange)
    }

    /// Satellite state as [`Navigation::satellite_state`], with a separate time that
    /// selects the record.
    ///
    /// C: `satposs` (`src/ephemeris.c:781-843`) selects the record with `teph`
    /// (`ephclk(time[i],teph,..)` at 818 and `satpos(time[i],teph,..)` at 825) and takes the
    /// transmission time from each observation. `selection_time` is `teph`; `time` and
    /// `pseudorange` give the transmission time as in [`Navigation::satellite_state`].
    /// For the rover and the base of `relpos`, `selection_time` is the time of the first
    /// rover observation (`src/rtkpos.c:1981`, `2009`). The rules, the known differences
    /// and the `None` cases are those of [`Navigation::satellite_state`].
    pub fn satellite_state_at(
        &self,
        satellite: Satellite,
        selection_time: Time,
        time: Time,
        pseudorange: f64,
    ) -> Option<SatState> {
        let t = time + (-pseudorange / CLIGHT);
        if satellite.system() == System::Glonass {
            let eph = self.select_glonass(satellite, selection_time)?;
            if eph.taun.abs() > MAX_GLONASS_TAUN {
                return None;
            }
            let transmit_time = t + (-eph.clock_bias(t));
            let state = eph.position(transmit_time);
            let later = eph.position(transmit_time + VELOCITY_STEP);
            let first = self
                .glonass_records(satellite)
                .find(|held| held.satellite == satellite)
                .unwrap_or(eph);
            let group_delay = GroupDelay::Glonass { dtaun: first.dtaun };
            return Some(difference_state(
                transmit_time,
                state,
                later,
                eph.svh,
                group_delay,
            ));
        }
        if satellite.system() == System::Sbas {
            let eph = self.select_sbas(satellite, selection_time)?;
            let transmit_time = t + (-eph.clock_bias(t));
            let state = eph.position(transmit_time);
            let later = eph.position(transmit_time + VELOCITY_STEP);
            return Some(difference_state(
                transmit_time,
                state,
                later,
                eph.svh,
                GroupDelay::Tgd(0.0),
            ));
        }
        let eph = self.select(satellite, selection_time)?;
        let dt = eph.clock_bias(t);
        let transmit_time = t + (-dt);
        let state = eph.position(transmit_time)?;
        let later = eph.position(transmit_time + VELOCITY_STEP)?;
        let first = self
            .kepler_records(satellite)
            .find(|held| held.satellite == satellite)
            .unwrap_or(eph);
        Some(difference_state(
            transmit_time,
            state,
            later,
            eph.svh,
            first.group_delay,
        ))
    }

    fn kepler_records(&self, satellite: Satellite) -> impl Iterator<Item = &Ephemeris> {
        records_for(
            &self.ephemerides,
            self.index
                .as_ref()
                .map(|index| index.ephemerides.as_slice()),
            satellite,
            |eph| eph.satellite,
        )
    }

    fn glonass_records(&self, satellite: Satellite) -> impl Iterator<Item = &GlonassEphemeris> {
        records_for(
            &self.glonass,
            self.index.as_ref().map(|index| index.glonass.as_slice()),
            satellite,
            |eph| eph.satellite,
        )
    }
}

#[cfg(test)]
mod str1_data;

#[cfg(test)]
mod tests;
