// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Tide displacement of a station: how far the ground under a mark has moved from its
//! mean position at a time.
//!
//! [`TideOptions`] says which parts are computed, and [`TideOptions::displacement`] gives
//! their sum in Earth-fixed axes. Add it to the position of the mark.
//!
//! # License
//!
//! The sources of the modules of the solid tide and of ocean loading (with its table of
//! constituents) are derived
//! works of software of the IERS Conventions Center, under the IERS Conventions Software
//! License, not only the BSD 2-Clause license: see the file `LICENSE`. They are not IERS
//! Conventions software, and the Center has neither distributed nor endorsed them.
//!
//! # Parts
//!
//! * Solid earth tide: the deformation by the sun and the moon (IERS Conventions 2010,
//!   section 7.1.1). The permanent part of the tide is not put back: the result is that of
//!   the tide-free system of the IERS Conventions.
//! * Ocean tide loading: the deformation by the weight of the ocean tides, from the
//!   [`OceanLoading`] values of the station, 342 constituents (IERS Conventions 2010,
//!   section 7.1.2).
//! * Pole tide: the deformation by the motion of the pole of the Earth away from its
//!   secular path (IERS Conventions 2010, equation 7.26).
//!
//! # Known differences from RTKLIB-EX
//!
//! * KD-TD1: there is no pole tide without Earth orientation records. RTKLIB-EX then takes
//!   a pole of 0 and moves the station by the distance of its secular pole from 0, up to
//!   14 mm in height in 2026.
//! * KD-TD3: no value of the ocean loading computation is kept from one call for the next.
//!   RTKLIB-EX keeps the arguments of the time for each thread and uses them again for a
//!   time within 1 ms; its first call near 1970-01-01 takes arguments of 0.
//! * KD-TD2: a station exactly on the axis of the Earth gets the solid tide of longitude
//!   0. RTKLIB-EX divides 0 by 0 there and gives values that are not numbers.
//!
//! # Kept as in RTKLIB-EX
//!
//! * The hour of day of the diurnal terms of the solid tide is that of UTC.
//! * The bits of `pos1-tidecorr` above 4 do nothing: there is no option here for them.
//! * Earth orientation records serve dates far outside their own too: the pole goes on
//!   with the last rates, with no limit. See [`EarthOrientationTable::at`].

mod constituents;
mod ocean;
mod pole;
mod solid;
#[cfg(test)]
mod tests;

use crate::coord::{EcefPosition, EcefVector, EnuVector, ecef_to_geodetic, enu_to_ecef, norm};
use crate::earth::{EarthOrientationTable, sun_moon_positions};
use crate::time::Time;

/// Number of tide constituents of the ocean loading values: M2, S2, N2, K2, K1, O1, P1,
/// Q1, Mf, Mm and Ssa, in this order (BLQ format of the ocean loading service).
pub const CONSTITUENTS: usize = 11;

/// Ocean tide loading of one station. The first index is the constituent, in the order of
/// [`CONSTITUENTS`]; the second the component: radial, west, south.
#[derive(Clone, Debug, PartialEq)]
pub struct OceanLoading {
    /// Amplitudes (m).
    pub amplitudes_m: [[f64; 3]; CONSTITUENTS],
    /// Phases (degrees), negative for a lag. A BLQ file holds them with the other sign.
    pub phases_deg: [[f64; 3]; CONSTITUENTS],
}

/// The tides that move a station. By default none.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TideOptions {
    /// The solid earth tide. RTKLIB-EX option `pos1-tidecorr`, bit 1.
    pub solid: bool,
    /// Ocean tide loading. It needs the [`OceanLoading`] of the station. RTKLIB-EX option
    /// `pos1-tidecorr`, bit 2.
    pub ocean: bool,
    /// The pole tide. It needs records in [`TideOptions::earth_orientation`]: without one
    /// there is none (KD-TD1). RTKLIB-EX option `pos1-tidecorr`, bit 4.
    pub pole: bool,
    /// The Earth orientation values: the pole and UT1-UTC. When it is empty, UT1-UTC is 0
    /// and there is no pole tide.
    /// RTKLIB-EX option `file-eopfile`.
    pub earth_orientation: EarthOrientationTable,
}

impl TideOptions {
    /// The displacement of the station at `position` (ECEF, m) at `time` (GPS time):
    /// the sum of the parts that are on, in ECEF axes (m). Add it to the position of the
    /// mark.
    ///
    /// `ocean` holds the ocean loading values of the station; without them there is no
    /// ocean part.
    ///
    /// The result is zero for the position at the centre of the Earth. It is zero, too,
    /// when a value of the result would not be finite: for a position, a time or loading
    /// values far outside any real station.
    ///
    /// ```
    /// use rtklib2_core::coord::EcefPosition;
    /// use rtklib2_core::tides::TideOptions;
    /// use rtklib2_core::time::Time;
    ///
    /// let mut tides = TideOptions::default();
    /// tides.solid = true;
    /// let position = EcefPosition::from_raw([-3957198.431, 3310198.621, 3737713.474]);
    /// let time = Time::from_mjd(55354.0)?;
    /// let moved = tides.displacement(time, position, None).into_array();
    /// assert!(moved.iter().all(|m| m.abs() < 0.5));
    /// # Ok::<(), rtklib2_core::Error>(())
    /// ```
    pub fn displacement(
        &self,
        time: Time,
        position: EcefPosition,
        ocean: Option<&OceanLoading>,
    ) -> EcefVector {
        let mut sum = [0.0; 3];
        if norm(position.as_array()) <= 0.0 {
            return EcefVector::from_raw(sum);
        }
        let utc = time.gps_to_utc();
        // `None` for a table with no record.
        let record = self.earth_orientation.at(utc.utc_to_gps());
        let orientation = record.unwrap_or_default();
        if self.solid {
            let bodies = sun_moon_positions(utc, &orientation);
            let part = solid::displacement(
                utc,
                position.into_array(),
                bodies.sun.into_array(),
                bodies.moon.into_array(),
            );
            add(&mut sum, EcefVector::from_raw(part));
        }
        if let (true, Some(loading)) = (self.ocean, ocean) {
            let [up, west, south] = ocean::displacement(utc + orientation.ut1_utc, loading);
            let geodetic = ecef_to_geodetic(&position);
            let local = EnuVector::from_raw([-west, -south, up]);
            add(&mut sum, enu_to_ecef(&geodetic, &local));
        }
        if self.pole && record.is_some() {
            let geodetic = ecef_to_geodetic(&position);
            let local = pole::displacement(utc, &geodetic, &orientation);
            add(&mut sum, enu_to_ecef(&geodetic, &local));
        }
        if sum.iter().all(|v| v.is_finite()) {
            EcefVector::from_raw(sum)
        } else {
            EcefVector::from_raw([0.0; 3])
        }
    }
}

/// Adds the vector `part` to `sum`.
fn add(sum: &mut [f64; 3], part: EcefVector) {
    for (out, value) in sum.iter_mut().zip(part.into_array()) {
        *out += value;
    }
}

/// The GPS time of J2000.0 (2000-01-01 12:00 terrestrial time): 11:59:08.816.
fn j2000_gps() -> Time {
    // The parts are in the range of `from_parts`.
    Time::from_parts(946_727_948, 8.816 - 8.0).unwrap_or(Time::J2000)
}
