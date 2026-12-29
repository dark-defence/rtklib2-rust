// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Corrections of satellite orbit and clock in the state space form (SSR), of code and
//! phase biases and of the ionosphere.

use alloc::vec::Vec;

use crate::signal::Code;
use crate::time::Time;

/// Number of degrees and of orders of a layer: 0 to 16.
const COEFFICIENTS: usize = 17;

/// Accuracy (m) of a correction with the accuracy index 0. RTKLIB-EX value.
const DEFAULT_ACCURACY: f64 = 0.15;

/// The accuracy index that stands for the largest value or above.
const LARGEST_INDEX: u8 = 63;

/// Accuracy (m) of [`LARGEST_INDEX`] and above. RTKLIB-EX value.
const LARGEST_ACCURACY: f64 = 5.4665;

/// The time of a correction.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Validity {
    /// GPS time of the epoch of the correction.
    pub time: Time,
    /// Update interval (s).
    pub interval: f64,
    /// Issue number of the set of corrections, 0 to 15.
    pub issue: u8,
}

impl Validity {
    /// Makes the time of a correction.
    pub const fn new(time: Time, interval: f64, issue: u8) -> Validity {
        Validity {
            time,
            interval,
            issue,
        }
    }
}

/// The correction of an orbit.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct OrbitCorrection {
    /// The time of the correction.
    pub validity: Validity,
    /// Issue of the broadcast ephemeris that the correction belongs to.
    pub ephemeris_issue: i32,
    /// Check value of that ephemeris (BeiDou and SBAS), else 0.
    pub ephemeris_crc: u32,
    /// The correction refers to a regional datum, not to the global one.
    pub regional_datum: bool,
    /// Radial, along-track and cross-track offset (m). Subtract it from the broadcast
    /// position.
    pub offset: [f64; 3],
    /// Rate of [`offset`](OrbitCorrection::offset) (m/s).
    pub rate: [f64; 3],
}

impl OrbitCorrection {
    /// Makes an orbit correction of the global datum with no check value.
    pub const fn new(
        validity: Validity,
        ephemeris_issue: i32,
        offset: [f64; 3],
        rate: [f64; 3],
    ) -> OrbitCorrection {
        OrbitCorrection {
            validity,
            ephemeris_issue,
            ephemeris_crc: 0,
            regional_datum: false,
            offset,
            rate,
        }
    }
}

/// The correction of a satellite clock.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ClockCorrection {
    /// The time of the correction.
    pub validity: Validity,
    /// Constant (m), rate (m/s) and acceleration (m/s^2) of the range that is added to the
    /// broadcast clock.
    pub polynomial: [f64; 3],
}

impl ClockCorrection {
    /// Makes a clock correction.
    pub const fn new(validity: Validity, polynomial: [f64; 3]) -> ClockCorrection {
        ClockCorrection {
            validity,
            polynomial,
        }
    }
}

/// The high-rate part of a clock correction.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct HighRateClock {
    /// The time of the correction.
    pub validity: Validity,
    /// Range (m) that is added to the clock correction.
    pub offset: f64,
}

impl HighRateClock {
    /// Makes a high-rate clock correction.
    pub const fn new(validity: Validity, offset: f64) -> HighRateClock {
        HighRateClock { validity, offset }
    }
}

/// The accuracy of the corrections of a satellite (user range accuracy).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct RangeAccuracy {
    /// The time of the value.
    pub validity: Validity,
    /// The accuracy index, 0 to 63.
    pub index: u8,
}

impl RangeAccuracy {
    /// Makes an accuracy value.
    pub const fn new(validity: Validity, index: u8) -> RangeAccuracy {
        RangeAccuracy { validity, index }
    }

    /// The variance of the range (m^2). The index 0 (not known) stands for 0.15 m, the
    /// index 63 and above for 5.4665 m; between them the standard deviation is
    /// `3^(index / 8) * (1 + (index % 8) / 4) - 1` mm.
    pub fn variance(&self) -> f64 {
        let deviation = match self.index {
            0 => DEFAULT_ACCURACY,
            LARGEST_INDEX.. => LARGEST_ACCURACY,
            index => {
                let power = f64::from(3_u32.pow(u32::from(index >> 3)));
                (power * (1.0 + f64::from(index & 7) / 4.0) - 1.0) * 1e-3
            }
        };
        deviation * deviation
    }
}

/// The code biases of a satellite.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct CodeBiases {
    /// The time of the values.
    pub validity: Validity,
    /// The bias (m) of each code that the source gives. A decoder gives one value for a
    /// code, in the order of [`Code`].
    pub values: Vec<(Code, f64)>,
}

impl CodeBiases {
    /// Makes the code biases.
    pub const fn new(validity: Validity, values: Vec<(Code, f64)>) -> CodeBiases {
        CodeBiases { validity, values }
    }
}

/// The phase biases of a satellite.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PhaseBiases {
    /// The time of the values.
    pub validity: Validity,
    /// The bias (m) of each code, as [`CodeBiases::values`].
    pub values: Vec<(Code, f64)>,
    /// Yaw angle of the satellite (rad).
    pub yaw_angle: f64,
    /// Rate of the yaw angle (rad/s).
    pub yaw_rate: f64,
}

impl PhaseBiases {
    /// Makes the phase biases with a yaw angle and rate of 0.
    pub const fn new(validity: Validity, values: Vec<(Code, f64)>) -> PhaseBiases {
        PhaseBiases {
            validity,
            values,
            yaw_angle: 0.0,
            yaw_rate: 0.0,
        }
    }
}

/// One layer of an ionosphere correction: a spherical harmonic expansion of the vertical
/// total electron content.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct IonosphereLayer {
    /// Height of the layer (m).
    pub height: f64,
    /// Largest degree of the expansion, at most 16.
    pub degree: u8,
    /// Largest order of the expansion, at most 16.
    pub order: u8,
    /// Cosine coefficients (TECU) as `[degree][order]`.
    pub cosine: [[f64; COEFFICIENTS]; COEFFICIENTS],
    /// Sine coefficients (TECU) as `[degree][order]`.
    pub sine: [[f64; COEFFICIENTS]; COEFFICIENTS],
}

impl IonosphereLayer {
    /// Makes a layer with all coefficients 0.
    pub const fn new(height: f64, degree: u8, order: u8) -> IonosphereLayer {
        IonosphereLayer {
            height,
            degree,
            order,
            cosine: [[0.0; COEFFICIENTS]; COEFFICIENTS],
            sine: [[0.0; COEFFICIENTS]; COEFFICIENTS],
        }
    }
}

/// The correction of the ionosphere (vertical total electron content).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct IonosphereCorrection {
    /// The time of the correction.
    pub validity: Validity,
    /// Quality value (TECU).
    pub quality: f64,
    /// The layers.
    pub layers: Vec<IonosphereLayer>,
}

impl IonosphereCorrection {
    /// Makes an ionosphere correction.
    pub const fn new(
        validity: Validity,
        quality: f64,
        layers: Vec<IonosphereLayer>,
    ) -> IonosphereCorrection {
        IonosphereCorrection {
            validity,
            quality,
            layers,
        }
    }
}

/// One correction of one satellite.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum CorrectionPart {
    /// An orbit correction.
    Orbit(OrbitCorrection),
    /// A clock correction.
    Clock(ClockCorrection),
    /// A high-rate clock correction.
    HighRateClock(HighRateClock),
    /// The accuracy of the corrections.
    Accuracy(RangeAccuracy),
    /// All code biases of the satellite.
    CodeBiases(CodeBiases),
    /// All phase biases of the satellite.
    PhaseBiases(PhaseBiases),
}

#[cfg(test)]
mod tests;
