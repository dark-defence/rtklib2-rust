// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The satellite antennas of an ANTEX file.

use rtklib2_core::precise::SatelliteAntenna;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use super::AntennaFile;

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

impl SatelliteAntennaEntry {
    /// Whether the entry holds at `time` (GPS time).
    fn holds(&self, time: Time) -> bool {
        self.valid_from.is_none_or(|from| time - from >= 0.0)
            && self.valid_until.is_none_or(|until| until - time >= 0.0)
    }
}

impl AntennaFile {
    /// The antenna of each satellite at `time` (GPS time), for the field `antennas` of
    /// [`PreciseProducts`](rtklib2_core::precise::PreciseProducts).
    ///
    /// Of the entries of a satellite that hold at `time`, the first one in the file
    /// counts; the start and the end of an entry are part of its time. A satellite with
    /// no such entry is not in the result. The programs of RTKLIB-EX choose once for a
    /// run, at the time of the first rover epoch.
    ///
    /// ```
    /// use rtklib2_core::time::Time;
    /// use rtklib2_formats::antex::read_antex;
    ///
    /// let line = |text: &str, label: &str| format!("{text:<60}{label}\n");
    /// let text = [
    ///     line("", "START OF ANTENNA"),
    ///     line("BLOCK IIF           G05", "TYPE / SERIAL NO"),
    ///     line("  2015     1     1     0     0    0.0000000", "VALID FROM"),
    ///     line("", "END OF ANTENNA"),
    /// ].concat();
    /// let file = read_antex(text.as_bytes())?;
    /// let later = Time::from_gps_week(2000, 0.0)?;
    /// let earlier = Time::from_gps_week(1000, 0.0)?;
    /// assert_eq!(file.satellite_antennas(later).len(), 1);
    /// assert!(file.satellite_antennas(earlier).is_empty());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn satellite_antennas(&self, time: Time) -> Vec<(Satellite, SatelliteAntenna)> {
        let mut chosen: Vec<(Satellite, SatelliteAntenna)> = Vec::new();
        for entry in self.satellites.iter().filter(|entry| entry.holds(time)) {
            if !chosen.iter().any(|(held, _)| *held == entry.satellite) {
                chosen.push((entry.satellite, entry.antenna.clone()));
            }
        }
        chosen
    }
}

/// The slot of the frequency number of a satellite of a system, `None` for a number
/// that is not used (KD-AN5 of the [module documentation](super)). The numbers stand
/// in the order of the slots of the observations: the slot is that of the carrier.
pub(super) fn satellite_slot(system: System, frequency: u32) -> Option<usize> {
    let slots: &[u32] = match system {
        System::Gps => &[1, 2, 5],
        System::Glonass => &[1, 2, 3],
        System::Galileo => &[1, 7, 5, 6],
        System::Qzss => &[1, 2, 5, 6],
        System::BeiDou => &[2, 7, 5, 6],
        System::Navic => &[5, 9, 1],
        System::Sbas => &[1, 5],
        _ => &[],
    };
    slots.iter().position(|&f| f == frequency)
}
