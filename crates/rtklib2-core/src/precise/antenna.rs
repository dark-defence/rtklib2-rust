// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Antenna phase center offset and variation of a satellite.

use crate::antenna::{VARIATION_STEP_DEG, VARIATION_VALUES, interpolate};
use crate::consts::{FREQ1_CMP, FREQ2_CMP, FREQE5B, FREQL1, FREQL2, FREQL5, FREQS};
use crate::coord::{EcefPosition, EcefVector, norm};
use crate::earth::{EarthOrientation, sun_moon_positions};
use crate::math;
use crate::rtk::MAX_FREQUENCIES;
use crate::sat::{Satellite, System};
use crate::time::Time;
use alloc::string::String;

/// Factors of the ionosphere-free combination of the G1 and G2 values of GLONASS (KD-PE3):
/// the frequencies of each channel have the ratio 9/7.
const GLONASS_FACTORS: (f64, f64) = (81.0 / 32.0, -49.0 / 32.0);

/// The antenna of a satellite: the offsets of its phase center from the centre of mass
/// and the variation of the phase center with the nadir angle.
///
/// The body axes of the satellite are those of the yaw attitude of RTKLIB-EX: z points to
/// the centre of the Earth, y is normal to z and to the direction of the sun (z cross the
/// direction to the sun), and x is y cross z. The offsets have no dependence on the
/// direction from the satellite. The variation depends on the nadir angle only: there
/// are no values that depend on the azimuth. [`offset`](Self::offset) moves the position
/// of the satellite; the engines do it. No engine adds the variation: a caller that wants
/// it adds [`range_corrections`](Self::range_corrections) to its ranges.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SatelliteAntenna {
    /// Offsets x, y and z (m) of the two frequencies of the combination of the system:
    /// L1 and L2 (GPS, QZSS), G1 and G2 (GLONASS), E1 and E5b (Galileo), B1I and B2I
    /// (BeiDou), L5 and S (NavIC).
    pub offsets: [[f64; 3]; 2],
    /// Variation of the phase center (m) at the nadir angles 0, 1, ... 18 degrees, one
    /// row for each frequency slot as in [`ObsEpoch`](crate::obs::ObsEpoch). A row of
    /// zeros is a slot with no calibration.
    pub variations: [[f64; VARIATION_VALUES]; MAX_FREQUENCIES],
    /// The type of the satellite, such as `BLOCK IIA`; empty when unknown.
    pub satellite_type: String,
}

/// The two factors of the ionosphere-free combination of a system; `None` for SBAS,
/// which has no offset.
fn factors(system: System) -> Option<(f64, f64)> {
    let (first, second) = match system {
        System::Gps | System::Qzss => (FREQL1, FREQL2),
        System::Glonass => return Some(GLONASS_FACTORS),
        System::Galileo => (FREQL1, FREQE5B),
        System::BeiDou => (FREQ1_CMP, FREQ2_CMP),
        System::Navic => (FREQL5, FREQS),
        System::Sbas => return None,
    };
    let (f1, f2) = (first * first, second * second);
    Some((f1 / (f1 - f2), -f2 / (f1 - f2)))
}

/// The unit vector of `a`; `None` for a vector of length 0.
pub(crate) fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let length = norm(&a);
    (length > 0.0).then(|| a.map(|v| v / length))
}

pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The body axes x, y and z of a satellite in the Earth-fixed frame. `None` for a
/// satellite at the centre of the Earth or on the line from it to the sun.
fn body_axes(position: [f64; 3], sun: [f64; 3]) -> Option<[[f64; 3]; 3]> {
    let z = unit(position.map(|v| -v))?;
    let to_sun = unit([0, 1, 2].map(|i| sun[i] - position[i]))?;
    let y = unit(cross(z, to_sun))?;
    Some([cross(y, z), y, z])
}

impl SatelliteAntenna {
    /// An antenna with the offsets of its two frequencies, see
    /// [`offsets`](Self::offsets), with no variation and no type.
    pub fn new(offsets: [[f64; 3]; 2]) -> Self {
        Self {
            offsets,
            ..Self::default()
        }
    }

    /// The range correction of each frequency slot (m) from the variation of the phase
    /// center, four values for the slots 0 to 3, for a satellite whose centre of mass
    /// is at `satellite` and a receiver at `receiver`. Add it to the computed range.
    ///
    /// The nadir angle is the angle at the satellite between the directions to the
    /// receiver and to the centre of the Earth. The variation is linear between the
    /// values of 1 degree; from 18 degrees on the last value holds. The offsets are not
    /// part of it. The result is zero when the receiver is at the satellite or the
    /// satellite at the centre of the Earth. Variations that are not finite can give a
    /// result that is not finite.
    pub fn range_corrections(
        &self,
        satellite: EcefPosition,
        receiver: EcefPosition,
    ) -> [f64; MAX_FREQUENCIES] {
        let (satellite, receiver) = (satellite.into_array(), receiver.into_array());
        let to_receiver = unit([0, 1, 2].map(|i| receiver[i] - satellite[i]));
        let to_earth = unit(satellite.map(|v| -v));
        let (Some(u), Some(z)) = (to_receiver, to_earth) else {
            return [0.0; MAX_FREQUENCIES];
        };
        let cosine = u[0] * z[0] + u[1] * z[1] + u[2] * z[2];
        let nadir_deg = math::acos(cosine.clamp(-1.0, 1.0)).to_degrees();
        // The values stand every degree: the angle counts as one of the grid of the
        // receiver antennas, with its step of 5 degrees.
        let angle = nadir_deg * VARIATION_STEP_DEG;
        self.variations
            .map(|variation| interpolate(angle, &variation))
    }

    /// The ionosphere-free offset (m) in the Earth-fixed frame of a satellite whose
    /// centre of mass is at `position` at `time` (GPS time). Add it to the position of
    /// the centre of mass.
    ///
    /// The result is zero for SBAS, for a position at the centre of the Earth and for one
    /// on the line from it to the sun. The factors of GLONASS are the same for all
    /// channels (KD-PE3 of [`crate::precise`]). The position of the sun is the one of
    /// [`sun_moon_positions`] with UT1-UTC and pole zero. Offsets that are not finite
    /// give a result that is not finite.
    pub fn offset(&self, satellite: Satellite, time: Time, position: EcefPosition) -> EcefVector {
        let zero = EcefVector::from_raw([0.0; 3]);
        let Some((c1, c2)) = factors(satellite.system()) else {
            return zero;
        };
        let sun = sun_moon_positions(time.gps_to_utc(), &EarthOrientation::default()).sun;
        let Some([x, y, z]) = body_axes(position.into_array(), sun.into_array()) else {
            return zero;
        };
        let [first, second] = self.offsets;
        EcefVector::from_raw([0, 1, 2].map(|i| {
            let along = |o: [f64; 3]| o[0] * x[i] + o[1] * y[i] + o[2] * z[i];
            c1 * along(first) + c2 * along(second)
        }))
    }
}
