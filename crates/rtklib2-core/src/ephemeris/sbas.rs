// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The SBAS broadcast ephemeris record (the GEO navigation message).

use super::{SatPosition, ura_variance};
use crate::coord::EcefPosition;
use crate::sat::Satellite;
use crate::time::Time;

/// Number of iterations of the clock polynomial. C: `for (int i = 0; i < 2; i++)`,
/// `src/ephemeris.c:398`.
const CLOCK_ITERATIONS: usize = 2;

/// An SBAS broadcast ephemeris record (the GEO navigation message, message type 9).
///
/// This is the C type `seph_t` (`src/rtklib.h:713-723`), with the values that C
/// `decode_sbstype9` (`src/sbas.c:226-268`) sets, or for a RINEX file C `decode_seph`
/// (`src/rinex.c:1367-1398`). Times are GPS time. Position is in m, velocity in m/s and
/// acceleration in m/s^2, in the ECEF frame of the message.
///
/// Geodetic fields cannot replace the broadcast ECEF position.
///
/// ```compile_fail,E0308
/// use rtklib2_core::{coord::Geodetic, ephemeris::SbasEphemeris};
/// fn replace(record: &mut SbasEphemeris, geodetic: Geodetic) {
///     record.position = geodetic;
/// }
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct SbasEphemeris {
    /// Satellite.
    pub satellite: Satellite,
    /// Reference time of the ephemeris (C `t0`).
    pub t0: Time,
    /// Time of the message frame (C `tof`).
    pub tof: Time,
    /// URA index of the message, 0 to 15 (C `sva`).
    pub sva: u8,
    /// Health. Message type 9: 1 for the URA index 15, else 0 (`src/sbas.c:244`). RINEX
    /// file: value 6 of the record (`src/rinex.c:1394`).
    pub svh: u32,
    /// Raw position at `t0` (m) in broadcast ECEF frame, including non-finite values.
    pub position: EcefPosition,
    /// Velocity at `t0` (m/s).
    pub velocity: [f64; 3],
    /// Acceleration at `t0` (m/s^2).
    pub acceleration: [f64; 3],
    /// Clock offset at `t0` (s).
    pub af0: f64,
    /// Clock drift (s/s).
    pub af1: f64,
}

impl SbasEphemeris {
    /// Satellite clock bias (s) at `time` (GPS time): `af0 + af1 * t` with `t` the time
    /// since `t0`, where `t` is first corrected by the clock bias in two iterations.
    ///
    /// C: `seph2clk`, `src/ephemeris.c:391-402`.
    pub fn clock_bias(&self, time: Time) -> f64 {
        let ts = time - self.t0;
        let mut t = ts;
        for _ in 0..CLOCK_ITERATIONS {
            t = ts - (self.af0 + self.af1 * t);
        }
        self.af0 + self.af1 * t
    }

    /// Satellite position (ECEF, m), clock bias (s) and variance (m^2) at `time` (GPS
    /// time). With `t` the time since `t0`: `position + velocity * t + acceleration * t *
    /// t / 2` on each axis, the clock bias `af0 + af1 * t`, and the variance of the URA
    /// index `sva` ([`ura_variance`]).
    ///
    /// C: `seph2pos`, `src/ephemeris.c:413-430`.
    pub fn position(&self, time: Time) -> SatPosition {
        let t = time - self.t0;
        let mut position = [0.0; 3];
        for (((out, p), v), a) in position
            .iter_mut()
            .zip(self.position.as_array())
            .zip(&self.velocity)
            .zip(&self.acceleration)
        {
            *out = p + v * t + a * t * t / 2.0; // src/ephemeris.c:425
        }
        SatPosition {
            position: EcefPosition::from_raw(position),
            clock_bias: self.af0 + self.af1 * t,
            variance: ura_variance(self.sva),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ephemeris::{GroupDelay, Navigation};
    use crate::sat::System;

    fn sbas(prn: u8) -> Satellite {
        Satellite::new(System::Sbas, prn).unwrap()
    }

    /// A GPS time of week 1481.
    fn at(tow: f64) -> Time {
        Time::from_gps_week(1481, tow).unwrap()
    }

    /// A record of `prn` with the times `t0` and `tof`; every other value 0.
    fn record(prn: u8, t0: Time, tof: Time) -> SbasEphemeris {
        SbasEphemeris {
            satellite: sbas(prn),
            t0,
            tof,
            sva: 0,
            svh: 0,
            position: EcefPosition::from_raw([0.0; 3]),
            velocity: [0.0; 3],
            acceleration: [0.0; 3],
            af0: 0.0,
            af1: 0.0,
        }
    }

    /// A store whose SBAS list is `records` in this order.
    fn store(records: Vec<SbasEphemeris>) -> Navigation {
        let mut nav = Navigation::new(Vec::new(), None);
        nav.replace_sbas(records);
        nav
    }

    /// Source: `seph2clk`, `src/ephemeris.c:396-401`, by hand: ts = 10, t = 10 - (0.5 +
    /// 0.25 times 10) = 7, t = 10 - (0.5 + 0.25 times 7) = 7.75, bias 0.5 + 0.25 times 7.75
    /// = 2.4375. `seph2pos` has no iteration (`:427`): 0.5 + 0.25 times 10 = 3. All values
    /// are exact in binary floating point.
    #[test]
    fn clock_follows_seph2clk_and_seph2pos() {
        let t0 = at(100_000.0);
        let mut eph = record(120, t0, t0);
        eph.af0 = 0.5;
        eph.af1 = 0.25;
        assert_eq!(eph.clock_bias(t0 + 10.0), 2.4375);
        assert_eq!(eph.position(t0 + 10.0).clock_bias, 3.0);
    }

    /// Source: `seph2pos`, `src/ephemeris.c:424-429`, by hand with t = 10 and t = -10; URA
    /// index 6 gives 24 m, variance 576 (`var_uraeph`, `src/ephemeris.c:117-118`, `128`).
    #[test]
    fn position_follows_seph2pos() {
        let t0 = at(100_000.0);
        let mut eph = record(120, t0, t0);
        eph.position = EcefPosition::from_raw([1.0, 2.0, 3.0]);
        eph.velocity = [0.5, 0.0, -1.0];
        eph.acceleration = [0.25, 1.0, 0.0];
        eph.sva = 6;
        let found = eph.position(t0 + 10.0);
        assert_eq!(found.position.into_array(), [18.5, 52.0, -7.0]);
        assert_eq!(found.variance, 576.0);
        assert_eq!(
            eph.position(t0 + (-10.0)).position.into_array(),
            [8.5, 52.0, 13.0]
        );
    }

    /// Source: `selseph`, `src/ephemeris.c:505-509`: the nearer record wins in either
    /// order; of two records at the same distance the later one of the list wins; 360 s
    /// away is a candidate, 360.5 s is not; another satellite or a record that holds a
    /// satellite of another system gives nothing.
    #[test]
    fn selection_follows_selseph() {
        let t0 = at(100_000.0);
        let early = record(120, t0, t0);
        let late = record(120, t0 + 256.0, t0 + 256.0);
        let both = Vec::from([early.clone(), late.clone()]);
        let reversed = Vec::from([late.clone(), early.clone()]);
        assert_eq!(
            store(both.clone()).select_sbas(sbas(120), t0 + 100.0),
            Some(&early)
        );
        assert_eq!(
            store(reversed.clone()).select_sbas(sbas(120), t0 + 100.0),
            Some(&early)
        );
        assert_eq!(store(both).select_sbas(sbas(120), t0 + 128.0), Some(&late));
        assert_eq!(
            store(reversed).select_sbas(sbas(120), t0 + 128.0),
            Some(&early)
        );
        let nav = store(Vec::from([early.clone()]));
        assert_eq!(nav.select_sbas(sbas(120), t0 + 360.0), Some(&early));
        assert_eq!(nav.select_sbas(sbas(120), t0 + (-360.0)), Some(&early));
        assert_eq!(nav.select_sbas(sbas(120), t0 + 360.5), None);
        assert_eq!(nav.select_sbas(sbas(121), t0), None);
        let mut gps = early;
        gps.satellite = Satellite::new(System::Gps, 1).unwrap();
        let satellite = gps.satellite;
        assert_eq!(store(Vec::from([gps])).select_sbas(satellite, t0), None);
    }

    /// A merge with a store that has no SBAS record keeps the order of `replace_sbas`; a
    /// merge with SBAS records sorts as C `cmpseph` (`src/rtkcmn.c:3046-3051`: `tof`,
    /// `t0`, satellite).
    #[test]
    fn merge_without_sbas_keeps_the_order_of_replace_sbas() {
        let t0 = at(100_000.0);
        let early = record(120, t0, t0);
        let late = record(120, t0 + 256.0, t0 + 256.0);
        let mut nav = store(Vec::from([late.clone(), early.clone()]));
        nav.merge(Navigation::new(Vec::new(), None));
        assert_eq!(
            nav.sbas_ephemerides().to_vec(),
            Vec::from([late.clone(), early.clone()])
        );
        let other_record = record(121, t0, t0);
        let mut other = Navigation::new(Vec::new(), None);
        other.insert_sbas(other_record.clone());
        nav.merge(other);
        assert_eq!(
            nav.sbas_ephemerides().to_vec(),
            Vec::from([early, other_record, late])
        );
    }

    /// Source: `ephpos`, `src/ephemeris.c:578-584`: the state has the health of the
    /// record and the variance of its URA index (15 gives 6144^2, `src/ephemeris.c:128`); a
    /// record with no velocity and no clock keeps its position. C `prange` reads no group
    /// delay for SBAS (`src/pntpos.c:190`).
    #[test]
    fn state_has_the_values_of_the_record() {
        let t0 = at(100_000.0);
        let mut eph = record(129, t0, t0);
        eph.position = EcefPosition::from_raw([4.2e7, 0.0, 0.0]);
        eph.svh = 1;
        eph.sva = 15;
        let state = store(Vec::from([eph]))
            .satellite_state(sbas(129), t0 + 10.0, 3.6e7)
            .unwrap();
        assert_eq!(state.health, 1);
        assert_eq!(state.variance, 6144.0 * 6144.0);
        assert_eq!(state.group_delay, GroupDelay::Tgd(0.0));
        assert_eq!(state.position.into_array(), [4.2e7, 0.0, 0.0]);
        assert_eq!(state.velocity, [0.0; 3]);
    }

    /// Source: `satposs`, `src/ephemeris.c:818` and `825`: `ephclk` and `satpos` select the
    /// record with `teph`, the selection time, not with the time of the observation. By
    /// hand: the selection time t0 + 10 is 10 s from the early record (t0) and 246 s from
    /// the late one (t0 + 256), so the early record wins; the observation time t0 + 250 is
    /// 250 s from the early one and 6 s from the late one, so a selection with it would
    /// give the late record. The records differ in the x position (1 and 2 m), which has no
    /// velocity and no clock, so the state holds the position of the record that was
    /// chosen.
    #[test]
    fn state_selects_with_the_selection_time() {
        let t0 = at(100_000.0);
        let mut early = record(129, t0, t0);
        early.position = EcefPosition::from_raw([1.0, 0.0, 0.0]);
        let mut late = record(129, t0 + 256.0, t0 + 256.0);
        late.position = EcefPosition::from_raw([2.0, 0.0, 0.0]);
        let nav = store(Vec::from([early, late]));
        let state = nav
            .satellite_state_at(sbas(129), t0 + 10.0, t0 + 250.0, 0.0)
            .unwrap();
        assert_eq!(state.position.into_array(), [1.0, 0.0, 0.0]);
    }
}
