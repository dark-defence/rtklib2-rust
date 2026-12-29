// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The range corrections of the antennas in the PPP engine.

use super::PppOptions;
use crate::coord::EcefPosition;
use crate::ephemeris::{Navigation, SatState};
use crate::rtk::state::{MAX_FREQUENCIES, ObsRecord};

/// The corrections of one record, by frequency slot.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Corrections {
    /// Added to the computed range of a phase or a code (m): the antenna of the satellite
    /// and that of the receiver.
    pub(super) range: [f64; MAX_FREQUENCIES],
    /// The wind-up of the phases (cycles).
    pub(super) windup: f64,
}

/// The corrections of the satellite `state` seen from `place` with the azimuth and
/// elevation `azel`.
///
/// The variation of the satellite antenna takes the antenna that the precise products hold
/// for the satellite; the offset of that antenna is in the position of the satellite
/// already. The receiver antenna is that of [`PppOptions::antenna_rover`]. A correction
/// that is not finite counts as 0.
pub(super) fn corrections(
    record: &ObsRecord,
    state: &SatState,
    place: EcefPosition,
    azel: [f64; 2],
    options: &PppOptions,
    nav: &Navigation,
) -> Corrections {
    let antenna = nav
        .precise()
        .filter(|_| options.satellite_variation)
        .and_then(|products| products.antenna(record.satellite));
    let satellite = antenna.map_or([0.0; MAX_FREQUENCIES], |a| {
        a.range_corrections(state.position, place)
    });
    let receiver =
        options
            .antenna_rover
            .range_corrections(azel[0], azel[1], options.antenna_variation);
    let finite = |v: f64| if v.is_finite() { v } else { 0.0 };
    let range = core::array::from_fn(|i| finite(finite(satellite[i]) + finite(receiver[i])));
    Corrections { range, windup: 0.0 }
}
