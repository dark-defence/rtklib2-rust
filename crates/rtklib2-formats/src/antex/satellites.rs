// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The satellite antennas of an ANTEX file.

use rtklib2_core::precise::SatelliteAntenna;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

/// The frequency numbers of the slots 0, 1 and 2 of a satellite antenna.
const SATELLITE_FREQUENCIES: [u32; 3] = [1, 2, 5];

/// The frequency number of E5b, which takes the slot 1 of a Galileo satellite.
const GALILEO_E5B: u32 = 7;

/// One satellite antenna entry of an ANTEX file: an antenna and the time for which it
/// holds.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SatelliteAntennaEntry {
    /// The satellite.
    pub satellite: Satellite,
    /// The offsets, the variations and the type of the satellite.
    pub antenna: SatelliteAntenna,
    /// Start of the time for which the entry holds (GPS time). `None`: no start.
    pub valid_from: Option<Time>,
    /// End of the time for which the entry holds (GPS time), still part of it. `None`:
    /// no end.
    pub valid_until: Option<Time>,
}

/// The slot of the frequency number of a satellite of a system, `None` for a number
/// that is not used.
pub(super) fn satellite_slot(system: System, frequency: u32) -> Option<usize> {
    if system == System::Galileo && frequency == GALILEO_E5B {
        return Some(1);
    }
    SATELLITE_FREQUENCIES.iter().position(|&f| f == frequency)
}
