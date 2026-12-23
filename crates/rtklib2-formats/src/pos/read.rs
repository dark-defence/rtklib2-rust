// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use rtklib2_core::coord::{EcefPosition, EnuVector, Geodetic};
use rtklib2_core::spp::SolutionStatus;
use rtklib2_core::time::Time;

/// One solution line of a `.pos` file: the values that the file holds, in the form of the
/// file. A part that the line does not have is `None`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosRecord {
    /// Time of the solution (GPS time).
    pub time: Time,
    /// The position.
    pub position: PosPosition,
    /// The quality number `Q` as the file has it.
    pub quality: Option<u8>,
    /// Number of satellites (`ns`).
    pub satellites: Option<usize>,
    /// Standard deviations of the position (m).
    pub deviations: Option<PosDeviations>,
    /// Age of the differential data (s).
    pub age: Option<f64>,
    /// Ratio of the ambiguity test.
    pub ratio: Option<f64>,
    /// Velocity (m/s).
    pub velocity: Option<PosVelocity>,
}

impl PosRecord {
    /// The status of [`PosRecord::quality`] 1 to 6; `None` for another number or when the
    /// line has none.
    pub fn status(&self) -> Option<SolutionStatus> {
        self.quality.and_then(SolutionStatus::from_q)
    }
}

/// The position of a record, in the form that the file holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PosPosition {
    /// Latitude, longitude (radians) and ellipsoidal height (m), WGS84.
    Geodetic(Geodetic),
    /// The same, with the height above the geoid.
    AboveGeoid {
        /// Latitude (radians).
        latitude_rad: f64,
        /// Longitude (radians).
        longitude_rad: f64,
        /// Height above the geoid (m).
        height_m: f64,
    },
    /// Position in the Earth-fixed frame (m).
    Ecef(EcefPosition),
    /// East, north and up from the base station (m).
    Baseline {
        /// The vector from the base station to the rover.
        vector: EnuVector,
        /// The base station, when the file names it.
        base: Option<EcefPosition>,
    },
}

/// Standard deviations of three axes, in the unit of their value. The axes are x, y, z
/// for [`PosPosition::Ecef`], else east, north, up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosDeviations {
    /// Standard deviation of each axis.
    pub axes: [f64; 3],
    /// Signed roots of the covariances of the axes 1 and 2, 2 and 3, 3 and 1. `None`: the
    /// line has no such fields.
    pub cross: Option<[f64; 3]>,
}

/// Velocity of a record (m/s).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PosVelocity {
    /// The components. The axes are x, y, z for [`PosPosition::Ecef`], else east, north,
    /// up.
    pub components: [f64; 3],
    /// Standard deviations of the components.
    pub deviations: Option<PosDeviations>,
}
