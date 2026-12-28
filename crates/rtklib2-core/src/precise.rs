// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Precise satellite orbits and clocks.
//!
//! The records of one file go to a store with one call of `add`: [`PreciseOrbits`] holds
//! the records of orbit files (SP3). Positions are those of the centre of mass of the
//! satellite in the Earth-fixed frame of the file (m), clocks are clock biases (s)
//! without the relativity term, and times are GPS time. A value of exactly 0 stands for
//! a missing one, also in the input of `add`.
//!
//! When two records of one satellite have the same time (they differ by less than
//! 1 ns), the record that was added later wins, with all its values, as in RTKLIB-EX:
//! a later record with a position and no clock removes the clock of the earlier one. A
//! later record with no position and no clock changes nothing.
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

mod store;

use crate::Error;
use crate::coord::EcefPosition;
use crate::sat::Satellite;
use crate::time::Time;
use alloc::vec::Vec;
use store::Store;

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

/// The values that the store keeps for a satellite and a time; 0 is missing.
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

#[cfg(test)]
mod tests;
