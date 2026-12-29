// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Satellite states of a broadcast record and the corrections of orbit and clock of a
//! [`Corrections`](crate::corrections::Corrections) store.

use super::{
    Ephemeris, GroupDelay, MAX_GLONASS_TAUN, MAXDTOE_GLO, Navigation, SatState, VELOCITY_STEP,
    difference_state, kepler_limit,
};
use crate::consts::CLIGHT;
use crate::coord::{EcefPosition, norm};
use crate::corrections::{RangeAccuracy, SatelliteCorrections, Validity};
use crate::precise::{cross, unit};
use crate::sat::{Satellite, System};
use crate::time::Time;

/// Oldest orbit or clock correction that is used (s). RTKLIB-EX value.
const MAX_AGE: f64 = 90.0;

/// The high-rate clock correction is added when its age is below this value (s).
/// RTKLIB-EX value.
const MAX_HIGH_RATE_AGE: f64 = 10.0;

/// Smallest update interval (s) with a time of reference in the middle of the interval.
/// RTKLIB-EX value.
const MIDDLE_INTERVAL: f64 = 1.0;

/// Largest length of an orbit offset (m). RTKLIB-EX value.
const MAX_OFFSET: f64 = 10.0;

/// Largest size of a clock correction (m): 1 us. RTKLIB-EX value.
const MAX_CLOCK: f64 = 1E-6 * CLIGHT;

/// The corrections of one satellite at one time.
struct Correction {
    /// Issue of the broadcast record that the orbit offset belongs to.
    issue: i32,
    /// Radial, along-track and cross-track offset (m).
    offset: [f64; 3],
    /// Range (m) that is added to the broadcast clock.
    clock: f64,
}

/// The age of a correction at `time` (s), and the age from its time of reference.
fn ages(validity: Validity, time: Time) -> (f64, f64) {
    let age = time - validity.time;
    let from_reference = if validity.interval >= MIDDLE_INTERVAL {
        age - validity.interval / 2.0
    } else {
        age
    };
    (age, from_reference)
}

/// The corrections of a satellite at the transmission time `time`; `None` when the orbit
/// or the clock is missing, too old, too large or not finite, or their issues differ.
fn correction_at(entry: &SatelliteCorrections, time: Time) -> Option<Correction> {
    let orbit = entry.orbit.as_ref()?;
    let clock = entry.clock.as_ref()?;
    if orbit.validity.issue != clock.validity.issue {
        return None;
    }
    let (orbit_age, t1) = ages(orbit.validity, time);
    let (clock_age, t2) = ages(clock.validity, time);
    if orbit_age.abs() > MAX_AGE || clock_age.abs() > MAX_AGE {
        return None;
    }
    let offset = [0, 1, 2].map(|i| orbit.offset[i] + orbit.rate[i] * t1);
    let [c0, c1, c2] = clock.polynomial;
    let mut range = c0 + c1 * t2 + c2 * t2 * t2;
    if let Some(high) = &entry.high_rate_clock
        && high.validity.issue == orbit.validity.issue
        && (time - high.validity.time).abs() < MAX_HIGH_RATE_AGE
    {
        range += high.offset;
    }
    // Both comparisons are false for NaN, so a value that is not finite is not usable.
    let usable = norm(&offset) <= MAX_OFFSET && range.abs() <= MAX_CLOCK;
    usable.then_some(Correction {
        issue: orbit.ephemeris_issue,
        offset,
        clock: range,
    })
}

/// The number of a broadcast record that a correction names: the issue of the record,
/// for BeiDou `(toc / 720) mod 240` with `toc` in seconds of the BeiDou week (KD-RS6).
fn issue_of(eph: &Ephemeris) -> i32 {
    if eph.satellite.system() != System::BeiDou {
        return eph.iode;
    }
    let (_, seconds) = eph.toc.gps_to_bdt().to_bdt_week();
    (seconds / 720.0) as i32 % 240
}

impl Navigation {
    /// The transmission time and the group delay as the broadcast source gives them: the
    /// clock of the record that is nearest to `selection_time`, with no corrections.
    fn broadcast_transmission(
        &self,
        satellite: Satellite,
        selection_time: Time,
        t: Time,
    ) -> Option<(Time, GroupDelay)> {
        match satellite.system() {
            System::Glonass => {
                let eph = self.select_glonass(satellite, selection_time)?;
                if eph.taun.abs() > MAX_GLONASS_TAUN {
                    return None;
                }
                let first = self
                    .glonass_records(satellite)
                    .find(|held| held.satellite == satellite)
                    .unwrap_or(eph);
                let delay = GroupDelay::Glonass { dtaun: first.dtaun };
                Some((t + (-eph.clock_bias(t)), delay))
            }
            System::Sbas => {
                let eph = self.select_sbas(satellite, selection_time)?;
                Some((t + (-eph.clock_bias(t)), GroupDelay::Tgd(0.0)))
            }
            _ => {
                let eph = self.select(satellite, selection_time)?;
                let first = self
                    .kepler_records(satellite)
                    .find(|held| held.satellite == satellite)
                    .unwrap_or(eph);
                Some((t + (-eph.clock_bias(t)), first.group_delay))
            }
        }
    }

    /// The first record in the order of the store with the number `issue` inside the time
    /// limit of its system; a Galileo record also has its `toe` before `time`.
    fn record_of_issue(&self, satellite: Satellite, issue: i32, time: Time) -> Option<&Ephemeris> {
        let system = satellite.system();
        let limit = kepler_limit(system)?;
        self.kepler_records(satellite).find(|eph| {
            eph.satellite == satellite
                && issue_of(eph) == issue
                && (system != System::Galileo || eph.toe - time < 0.0)
                && (eph.toe - time).abs() <= limit
        })
    }

    /// The state at `transmit_time` from the broadcast record that the corrections name.
    /// SBAS takes the record nearest to the time, whatever the number.
    fn state_of_issue(
        &self,
        satellite: Satellite,
        issue: i32,
        selection_time: Time,
        transmit_time: Time,
        group_delay: GroupDelay,
    ) -> Option<SatState> {
        let later = transmit_time + VELOCITY_STEP;
        match satellite.system() {
            System::Glonass => {
                let eph = self.glonass_records(satellite).find(|eph| {
                    eph.satellite == satellite
                        && eph.iode == issue
                        && (eph.toe - selection_time).abs() <= MAXDTOE_GLO
                })?;
                Some(difference_state(
                    transmit_time,
                    eph.position(transmit_time),
                    eph.position(later),
                    eph.svh,
                    group_delay,
                ))
            }
            System::Sbas => {
                let eph = self.select_sbas(satellite, selection_time)?;
                Some(difference_state(
                    transmit_time,
                    eph.position(transmit_time),
                    eph.position(later),
                    eph.svh,
                    group_delay,
                ))
            }
            system => {
                let eph = self.record_of_issue(satellite, issue, selection_time)?;
                let mut state = difference_state(
                    transmit_time,
                    eph.position(transmit_time)?,
                    eph.position(later)?,
                    eph.svh,
                    group_delay,
                );
                if system != System::Navic {
                    // The clock of the parameters, with the relativity term of the
                    // position and velocity of the record.
                    let tk = transmit_time - eph.toc;
                    let [x, y, z] = state.position.into_array();
                    let [u, v, w] = state.velocity;
                    state.clock_bias = eph.f0 + eph.f1 * tk + eph.f2 * tk * tk;
                    state.clock_drift = eph.f1 + 2.0 * eph.f2 * tk;
                    state.clock_bias -= 2.0 * (x * u + y * v + z * w) / CLIGHT / CLIGHT;
                }
                Some(state)
            }
        }
    }

    /// [`Navigation::satellite_state_from`] of the two sources with corrections.
    pub(super) fn corrected_state(
        &self,
        satellite: Satellite,
        selection_time: Time,
        time: Time,
        pseudorange: f64,
        centre_of_mass: bool,
    ) -> Option<SatState> {
        let entry = self.corrections.as_ref()?.satellite(satellite)?;
        let t = time + (-pseudorange / CLIGHT);
        let (transmit_time, group_delay) =
            self.broadcast_transmission(satellite, selection_time, t)?;
        let correction = correction_at(entry, transmit_time)?;
        let mut state = self.state_of_issue(
            satellite,
            correction.issue,
            selection_time,
            transmit_time,
            group_delay,
        )?;

        // Radial, along-track and cross-track axes from the Earth-fixed velocity.
        let broadcast = state.position.into_array();
        let along = unit(state.velocity)?;
        let across = unit(cross(broadcast, state.velocity))?;
        let radial = cross(along, across);
        let antenna = self
            .precise
            .as_ref()
            .filter(|_| centre_of_mass)
            .and_then(|products| products.antenna(satellite))
            .map_or([0.0; 3], |antenna| {
                antenna
                    .offset(satellite, transmit_time, state.position)
                    .into_array()
            });
        if !antenna.iter().all(|v| v.is_finite()) {
            return None;
        }
        let [dr, da, dc] = correction.offset;
        state.position = EcefPosition::from_raw([0, 1, 2].map(|i| {
            broadcast[i] + (-(radial[i] * dr + along[i] * da + across[i] * dc) + antenna[i])
        }));
        state.clock_bias += correction.clock / CLIGHT;
        // No accuracy value counts as the index 0.
        let unknown = RangeAccuracy::new(Validity::new(t, 0.0, 0), 0);
        state.variance = entry.accuracy.as_ref().unwrap_or(&unknown).variance();
        Some(state)
    }
}
