// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The range corrections of the antennas in the PPP engine and the satellites in the
//! shadow of the Earth.

use super::{PppEvent, PppOptions};
use crate::consts::RE_WGS84;
use crate::coord::{EcefPosition, norm};
use crate::earth::{EarthOrientation, sun_moon_positions};
use crate::ephemeris::{Navigation, SatState};
use crate::math;
use crate::rtk::state::{MAX_FREQUENCIES, ObsRecord};
use crate::time::Time;
use alloc::vec::Vec;
use core::f64::consts::FRAC_PI_2;

/// Antenna type of the satellites whose attitude in the shadow is not known. RTKLIB-EX
/// value.
const UNKNOWN_ATTITUDE: &str = "BLOCK IIA";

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

/// Whether a satellite at `position` is in the shadow of the Earth: behind it as seen from
/// the sun in the direction `sun` (a unit vector), and closer to the line through the sun
/// and the Earth than the radius of the Earth.
fn in_shadow(position: [f64; 3], sun: [f64; 3]) -> bool {
    let radius = norm(&position);
    if radius <= 0.0 {
        return false;
    }
    let dot: f64 = position.iter().zip(sun).map(|(p, s)| p * s).sum();
    let angle = math::acos((dot / radius).clamp(-1.0, 1.0));
    angle >= FRAC_PI_2 && radius * math::sin(angle) <= RE_WGS84
}

/// Takes the state away from each satellite in the shadow of the Earth at `time` (GPS
/// time) whose antenna type is Block IIA or not known. The sun is that with UT1-UTC and
/// pole 0.
pub(super) fn exclude_eclipsed(
    time: Time,
    records: &[ObsRecord],
    satellites: &mut [Option<SatState>],
    nav: &Navigation,
    events: &mut Vec<PppEvent>,
) {
    let sun = sun_moon_positions(time.gps_to_utc(), &EarthOrientation::default()).sun;
    let sun = sun.into_array();
    let length = norm(&sun);
    let sun = sun.map(|v| v / length);
    for (record, satellite) in records.iter().zip(satellites) {
        let id = record.satellite;
        let antenna = nav.precise().and_then(|products| products.antenna(id));
        let kind = antenna.map_or("", |a| a.satellite_type.as_str());
        if !kind.is_empty() && !kind.contains(UNKNOWN_ATTITUDE) {
            continue;
        }
        let shadowed = satellite
            .as_ref()
            .is_some_and(|s| in_shadow(s.position.into_array(), sun));
        if shadowed {
            *satellite = None;
            events.push(PppEvent::Eclipsed { satellite: id });
        }
    }
}
