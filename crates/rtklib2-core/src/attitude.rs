// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Attitude of a satellite and the phase wind-up.
//!
//! A carrier phase turns with the angle between the antennas of the satellite and of the
//! receiver. [`phase_windup`] gives this turn for a satellite with the nominal yaw
//! attitude and a receiver antenna whose first axis points to the north. No engine of
//! this crate applies it: add the cycles to the phases of a method that needs them, such
//! as precise point positioning.
//!
//! The x and y axes of the satellite are normal to the direction of the Earth. The
//! nominal yaw angle turns them in that plane, from the direction of motion, by the
//! place of the sun. The x axis comes out on the side away from the sun. This is
//! opposite to the body axes of
//! [`SatelliteAntenna`](crate::precise::SatelliteAntenna), whose x axis is on the side
//! of the sun. The difference is half a cycle for every satellite at every time, so it
//! leaves differences between satellites unchanged.
//!
//! # Kept as in RTKLIB-EX
//!
//! - One nominal yaw attitude serves all satellite types: there are no rules by block,
//!   no limit of the yaw rate and no orbit-normal mode.
//! - The sun is the one of [`sun_moon_positions`] with UT1-UTC and pole zero.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-WU1: two angles of the attitude are arc cosines of the product of two unit
//!   vectors, which rounding can put just above 1 or below -1. RTKLIB-EX then gets a
//!   wind-up that is not a number. The orbit angle is so for a satellite in the direction
//!   of the sun within its orbit plane. The angle of the sun above the orbit plane is so
//!   for a sun along the normal of that plane; the orbits of navigation satellites do not
//!   reach this (their inclination plus 23.4 degrees is below 90). rtklib2 takes the
//!   value at 1 or -1.
//!
//! ```
//! use rtklib2_core::attitude::phase_windup;
//! use rtklib2_core::coord::EcefPosition;
//! use rtklib2_core::time::Time;
//!
//! let time = Time::from_gps_week(2442, 172_800.0)?;
//! let satellite = EcefPosition::try_new(26_560_000.0, 0.0, 0.0)?;
//! let receiver = EcefPosition::try_new(6_378_137.0, 0.0, 0.0)?;
//! // Each call takes the result of the one before, so that the cycles stay whole.
//! let mut cycles = 0.0;
//! if let Some(next) = phase_windup(time, satellite, [0.0, 0.0, 3000.0], receiver, cycles) {
//!     cycles = next;
//! }
//! assert!(cycles.abs() <= 0.5);
//! # Ok::<(), rtklib2_core::Error>(())
//! ```

use crate::consts::OMGE;
use crate::coord::{EcefPosition, ecef_to_geodetic, enu_rotation, norm};
use crate::earth::{EarthOrientation, sun_moon_positions};
use crate::math;
use crate::time::Time;
use core::f64::consts::{FRAC_PI_2, PI};

/// Below this size (rad) both angles of the yaw count as zero.
const YAW_ZERO_RAD: f64 = 1e-12;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The unit vector of `a`; `None` for a vector of length 0.
fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let length = norm(&a);
    (length > 0.0).then(|| a.map(|v| v / length))
}

/// The angle between two unit vectors (rad). Rounding can put their product outside -1
/// to 1; the value at the limit then counts (KD-WU1).
fn angle_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    math::acos(dot(a, b).clamp(-1.0, 1.0))
}

/// The yaw angle of the nominal attitude (rad) for the angle `beta` of the sun above the
/// orbit plane and the orbit angle `mu` from the point opposite to the sun (rad).
fn nominal_yaw(beta: f64, mu: f64) -> f64 {
    if beta.abs() < YAW_ZERO_RAD && mu.abs() < YAW_ZERO_RAD {
        return PI;
    }
    math::atan2(-math::tan(beta), math::sin(mu)) + PI
}

/// The x and y axes of a satellite in the Earth-fixed frame. `None` for a position or an
/// inertial velocity of length 0 and for a satellite whose orbit plane is normal to the
/// direction of the sun.
fn satellite_axes(
    time: Time,
    position: [f64; 3],
    velocity: [f64; 3],
) -> Option<([f64; 3], [f64; 3])> {
    let sun = sun_moon_positions(time.gps_to_utc(), &EarthOrientation::default())
        .sun
        .into_array();
    // The velocity in a frame that does not turn with the Earth.
    let [x, y, _] = position;
    let [vx, vy, vz] = velocity;
    let inertial = [vx - OMGE * y, vy + OMGE * x, vz];
    let normal = cross(position, inertial);
    let node = cross(sun, normal);
    let (satellite, sun, normal, node) = (unit(position)?, unit(sun)?, unit(normal)?, unit(node)?);
    let beta = FRAC_PI_2 - angle_between(sun, normal);
    let angle = angle_between(satellite, node);
    let mut mu = FRAC_PI_2
        + if dot(satellite, sun) <= 0.0 {
            -angle
        } else {
            angle
        };
    if mu < -FRAC_PI_2 {
        mu += 2.0 * PI;
    } else if mu >= FRAC_PI_2 {
        mu -= 2.0 * PI;
    }
    let yaw = nominal_yaw(beta, mu);
    let along = cross(normal, satellite);
    let (cosine, sine) = (math::cos(yaw), math::sin(yaw));
    let x = [0, 1, 2].map(|i| -sine * normal[i] + cosine * along[i]);
    let y = [0, 1, 2].map(|i| -cosine * normal[i] - sine * along[i]);
    Some((x, y))
}

/// The phase wind-up (cycles) of the signal of a satellite at a receiver.
///
/// `satellite` and `velocity` (m, m/s) are the position and the velocity of the
/// satellite, and `receiver` is the position of the receiver, all Earth-fixed at the
/// receive time `time` (GPS time). The result is the value of the angle that is nearest to
/// `previous`, the result of the epoch before (0 at the start).
///
/// `None`: there is no attitude or no direction. This is so for a satellite at the centre
/// of the Earth or at the receiver, for one with no velocity in a frame that does not turn
/// with the Earth, and whenever the result would not be a finite number, also for a
/// `previous` or a velocity that is not finite. See the [module documentation](self).
pub fn phase_windup(
    time: Time,
    satellite: EcefPosition,
    velocity: [f64; 3],
    receiver: EcefPosition,
    previous: f64,
) -> Option<f64> {
    let (position, station) = (satellite.into_array(), receiver.into_array());
    let (satellite_x, satellite_y) = satellite_axes(time, position, velocity)?;
    let line = unit([0, 1, 2].map(|i| station[i] - position[i]))?;
    // The receiver antenna: x to the north, y to the west.
    let [east, north, _] = enu_rotation(&ecef_to_geodetic(&receiver));
    let west = east.map(|v| -v);
    let turned_satellite = cross(line, satellite_y);
    let turned_receiver = cross(line, west);
    let (along_satellite, along_receiver) = (dot(line, satellite_x), dot(line, north));
    let dipole_satellite =
        [0, 1, 2].map(|i| satellite_x[i] - line[i] * along_satellite - turned_satellite[i]);
    let dipole_receiver =
        [0, 1, 2].map(|i| north[i] - line[i] * along_receiver + turned_receiver[i]);
    let cosine =
        dot(dipole_satellite, dipole_receiver) / norm(&dipole_satellite) / norm(&dipole_receiver);
    let mut cycles = math::acos(cosine.clamp(-1.0, 1.0)) / 2.0 / PI;
    if dot(line, cross(dipole_satellite, dipole_receiver)) < 0.0 {
        cycles = -cycles;
    }
    let result = cycles + math::floor(previous - cycles + 0.5);
    result.is_finite().then_some(result)
}

#[cfg(test)]
mod tests;
