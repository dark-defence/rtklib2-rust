// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Precise satellite orbits and clocks.
//!
//! The records of one file go to a store with one call of `add`: [`PreciseOrbits`] holds
//! the records of orbit files (SP3), [`PreciseClocks`] those of RINEX clock files.
//! Positions are those of the centre of mass of the
//! satellite in the Earth-fixed frame of the file (m), clocks are clock biases (s)
//! without the relativity term, and times are GPS time. A value of exactly 0 stands for
//! a missing one, also in the input of `add`.
//!
//! When two records of one satellite have the same time (they differ by less than
//! 1 ns), the record that was added later wins, with all its values, as in RTKLIB-EX:
//! a later record with a position and no clock removes the clock of the earlier one. A
//! later record with no position and no clock changes nothing. Of clock records, a later
//! one with a clock bias of 0 changes nothing.
//!
//! A clock file may give a standard deviation at some times only. After each `add` of
//! [`PreciseClocks`] the missing ones are filled, over all records of each satellite:
//! before the first given one with its value, after the last one with its value, and
//! between two with a variance that is linear in time. A record with no clock bias gets
//! none. A filled value counts as a given one at the next `add`, as in RTKLIB-EX, so the
//! standard deviations of records that have none in their file can depend on the order of
//! the files.
//!
//! [`PreciseProducts`] holds both stores and gives the values at a time. An orbit is a
//! polynomial through the 11 epochs around the time, at most 900 s outside the records.
//! [`SatelliteAntenna`] gives the offset of the antenna of a satellite from its centre of
//! mass and the variation of its phase center.
//!
//! # Kept as in RTKLIB-EX
//!
//! - The clock files have no test of gaps: the clock between two records is linear
//!   however far apart they are, and its variance grows with the distance (1.4 m per
//!   hour).
//! - Near the ends of the orbit records the polynomial is less exact (4 cm at 150 s
//!   outside, 0.84 m at 750 s for one tested orbit): add the files of the days before
//!   and after.
//! - [`PreciseProducts::state`] gives no clock for a satellite that has none in the
//!   clock files on one of their epochs or outside them, also when the orbit file has
//!   one; [`PreciseProducts::clock`] gives that one.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-PE1: RTKLIB-EX has no test of gaps between orbit epochs: the 11 epochs of the
//!   polynomial may span a hole of hours, and the position can then be thousands of
//!   kilometres off with a variance of metres. In rtklib2 a step above 3600 s ends a run
//!   of epochs, and the orbit, its variance and its clock come from one run alone: the
//!   one that holds the time or ends within 900 s of it. A run of fewer than 11 epochs
//!   gives no orbit.
//! - KD-PE2: the drift is a difference over 1 ms. RTKLIB-EX takes it also when the clock
//!   1 ms later is missing or comes from the other kind of file, and the drift is then
//!   nonsense. rtklib2 takes the change per second of the two records around the time,
//!   0 when one of them has no clock.
//! - KD-PE3: RTKLIB-EX computes the factors of the GLONASS combination of the antenna
//!   offset from the channel of the satellite. A satellite with no known channel gets
//!   factors, a position and a clock that are not a number, also with offsets of zero.
//!   rtklib2 uses the constants 81/32 and -49/32, which are equal for all channels.
//! - KD-PE4: RTKLIB-EX fills the standard deviations of clock files before it sorts the
//!   records by time, so a file of an earlier day that is read after a later one can get
//!   deviations that are not a number. rtklib2 fills after the sort.
//!
//! ```
//! use rtklib2_core::coord::EcefPosition;
//! use rtklib2_core::precise::{OrbitEpoch, OrbitRecord, PreciseOrbits};
//! use rtklib2_core::sat::{Satellite, System};
//! use rtklib2_core::time::Time;
//!
//! let record = OrbitRecord {
//!     satellite: Satellite::new(System::Gps, 5)?,
//!     position: Some(EcefPosition::try_new(-25_251_856.884, 1_285_343.331, -8_289_755.668)?),
//!     position_std: [0.0; 3],
//!     clock: Some(-1.0679384e-5),
//!     clock_std: 0.0,
//! };
//! let time = Time::from_gps_week(1590, 345_600.0)?;
//! let mut orbits = PreciseOrbits::default();
//! orbits.add(vec![OrbitEpoch { time, records: vec![record] }])?;
//! assert_eq!(orbits.times(), [time]);
//! # Ok::<(), rtklib2_core::Error>(())
//! ```

mod antenna;
mod state;
mod store;

use crate::Error;
use crate::coord::EcefPosition;
use crate::math;
use crate::sat::Satellite;
use crate::time::Time;
use alloc::vec::Vec;
use store::Store;

pub use antenna::SatelliteAntenna;
pub(crate) use antenna::{cross, unit};
pub use state::PreciseState;

/// Values of one satellite at one time of an orbit file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitRecord {
    /// The satellite.
    pub satellite: Satellite,
    /// Position of the centre of mass (m), Earth-fixed. `None` when the file has none.
    pub position: Option<EcefPosition>,
    /// Standard deviations of x, y and z (m); 0 is unknown.
    pub position_std: [f32; 3],
    /// Clock bias (s). `None` when the file has none.
    pub clock: Option<f64>,
    /// Standard deviation of the clock bias (s); 0 is unknown.
    pub clock_std: f32,
}

/// The records of one time of an orbit file.
#[derive(Clone, Debug, PartialEq)]
pub struct OrbitEpoch {
    /// Time of the records (GPS time).
    pub time: Time,
    /// Records, at most one for each satellite (a later one of a satellite replaces an
    /// earlier one).
    pub records: Vec<OrbitRecord>,
}

/// Clock bias of one satellite at one time of a clock file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClockRecord {
    /// The satellite.
    pub satellite: Satellite,
    /// Clock bias (s); 0 is missing.
    pub bias: f64,
    /// Standard deviation of the clock bias (s); 0 is unknown.
    pub std: f32,
}

/// The records of one time of a clock file.
#[derive(Clone, Debug, PartialEq)]
pub struct ClockEpoch {
    /// Time of the records (GPS time).
    pub time: Time,
    /// Records, at most one for each satellite (a later one of a satellite replaces an
    /// earlier one).
    pub records: Vec<ClockRecord>,
}

/// The values that the orbit store keeps for a satellite and a time; 0 is missing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct OrbitValue {
    position: [f64; 3],
    clock: f64,
    position_std: [f32; 3],
    clock_std: f32,
}

impl OrbitValue {
    fn new(record: &OrbitRecord) -> Result<Self, Error> {
        let value = Self {
            position: record.position.map_or([0.0; 3], EcefPosition::into_array),
            clock: record.clock.unwrap_or(0.0),
            position_std: record.position_std,
            clock_std: record.clock_std,
        };
        let finite = value.position.iter().all(|v| v.is_finite())
            && value.clock.is_finite()
            && value.position_std.iter().all(|v| v.is_finite())
            && value.clock_std.is_finite();
        if finite {
            Ok(value)
        } else {
            Err(Error::NotFinite)
        }
    }

    /// Whether the record replaces an earlier one of its satellite and time.
    fn replaces(&self) -> bool {
        self.position.iter().any(|&v| v != 0.0) || self.clock != 0.0
    }
}

/// Precise orbit records in the order of their times. See the
/// [module documentation](self).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreciseOrbits {
    store: Store<OrbitValue>,
}

impl PreciseOrbits {
    /// Adds the epochs of one file. Call it once for each file, in the order of the
    /// files.
    ///
    /// # Errors
    ///
    /// [`Error::NotFinite`] when a value is not finite. Nothing changes then.
    pub fn add(&mut self, epochs: Vec<OrbitEpoch>) -> Result<(), Error> {
        let mut new = Vec::with_capacity(epochs.len());
        for epoch in &epochs {
            let mut values = Vec::with_capacity(epoch.records.len());
            for record in &epoch.records {
                values.push((record.satellite, OrbitValue::new(record)?));
            }
            new.push((epoch.time, values));
        }
        self.store.add(new, OrbitValue::replaces);
        Ok(())
    }

    /// Whether the store has no epoch.
    pub fn is_empty(&self) -> bool {
        self.store.times().is_empty()
    }

    /// The times of the epochs (GPS time), in ascending order.
    pub fn times(&self) -> &[Time] {
        self.store.times()
    }
}

/// The values that the clock store keeps; a bias of 0 is missing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ClockValue {
    bias: f64,
    std: f32,
}

/// Precise clock records in the order of their times. See the
/// [module documentation](self).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreciseClocks {
    store: Store<ClockValue>,
}

impl PreciseClocks {
    /// Adds the epochs of one file. Call it once for each file, in the order of the
    /// files.
    ///
    /// # Errors
    ///
    /// [`Error::NotFinite`] when a value is not finite. Nothing changes then.
    pub fn add(&mut self, epochs: Vec<ClockEpoch>) -> Result<(), Error> {
        let mut new = Vec::with_capacity(epochs.len());
        for epoch in &epochs {
            let mut values = Vec::with_capacity(epoch.records.len());
            for &ClockRecord {
                satellite,
                bias,
                std,
            } in &epoch.records
            {
                if !(bias.is_finite() && std.is_finite()) {
                    return Err(Error::NotFinite);
                }
                values.push((satellite, ClockValue { bias, std }));
            }
            new.push((epoch.time, values));
        }
        self.store.add(new, |value| value.bias != 0.0);
        self.store.for_each_run(fill_sigmas);
        Ok(())
    }

    /// Whether the store has no epoch.
    pub fn is_empty(&self) -> bool {
        self.store.times().is_empty()
    }

    /// The times of the epochs (GPS time), in ascending order.
    pub fn times(&self) -> &[Time] {
        self.store.times()
    }
}

/// Fills the missing standard deviations of the values of one satellite (see the
/// [module documentation](self)).
fn fill_sigmas(times: &[Time], run: &mut [ClockValue]) {
    // Index and standard deviation of the last record that has one.
    let mut last: Option<(usize, f32)> = None;
    for i in 0..run.len() {
        let Some(std) = run.get(i).map(|v| v.std).filter(|&s| s > 0.0) else {
            continue;
        };
        let gap = last.map_or(0, |(l, _)| l + 1)..i;
        for (value, &time) in run.iter_mut().zip(times).take(gap.end).skip(gap.start) {
            if value.bias == 0.0 {
                continue;
            }
            value.std = match (last, times.get(i)) {
                (Some((l, before)), Some(&end)) => {
                    let (std, before) = (f64::from(std), f64::from(before));
                    let t0 = times.get(l).map_or(0.0, |&start| time - start);
                    let t1 = time - end;
                    let variance = (std * std * t0 - before * before * t1) / (t0 - t1);
                    math::sqrt(variance) as f32
                }
                _ => std,
            };
        }
        last = Some((i, std));
    }
    if let Some((l, std)) = last {
        for value in run.iter_mut().skip(l + 1).filter(|v| v.bias != 0.0) {
            value.std = std;
        }
    }
}

/// Precise orbits and clocks, and their values at a time.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreciseProducts {
    /// Records of orbit files.
    pub orbits: PreciseOrbits,
    /// Records of clock files.
    pub clocks: PreciseClocks,
    /// Antennas of the satellites, at most one for each.
    pub antennas: Vec<(Satellite, SatelliteAntenna)>,
}

impl PreciseProducts {
    /// The first antenna of `satellite` in [`PreciseProducts::antennas`].
    pub(crate) fn antenna(&self, satellite: Satellite) -> Option<&SatelliteAntenna> {
        self.antennas
            .iter()
            .find(|(held, _)| *held == satellite)
            .map(|(_, antenna)| antenna)
    }
}

#[cfg(test)]
mod tests;
