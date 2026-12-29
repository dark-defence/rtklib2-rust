// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Antenna phase center offset of a satellite.

use crate::consts::{FREQ1_CMP, FREQ2_CMP, FREQE5B, FREQL1, FREQL2, FREQL5, FREQS};
use crate::coord::{EcefPosition, EcefVector, norm};
use crate::earth::{EarthOrientation, sun_moon_positions};
use crate::sat::{Satellite, System};
use crate::time::Time;

/// Factors of the ionosphere-free combination of the G1 and G2 values of GLONASS (KD-PE3):
/// the frequencies of each channel have the ratio 9/7.
const GLONASS_FACTORS: (f64, f64) = (81.0 / 32.0, -49.0 / 32.0);

/// Offsets of the antenna phase center of a satellite from its centre of mass.
///
/// The body axes of the satellite are those of the yaw attitude of RTKLIB-EX: z points to
/// the centre of the Earth, y is normal to z and to the direction of the sun (z cross the
/// direction to the sun), and x is y cross z. The offsets have no dependence on the
/// direction from the satellite.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SatelliteAntenna {
    /// Offsets x, y and z (m) of the two frequencies of the combination of the system:
    /// L1 and L2 (GPS, QZSS), G1 and G2 (GLONASS), E1 and E5b (Galileo), B1I and B2I
    /// (BeiDou), L5 and S (NavIC).
    pub offsets: [[f64; 3]; 2],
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
fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let length = norm(&a);
    (length > 0.0).then(|| a.map(|v| v / length))
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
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
    /// [`offsets`](Self::offsets).
    pub fn new(offsets: [[f64; 3]; 2]) -> Self {
        Self { offsets }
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
