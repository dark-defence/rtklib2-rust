// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

use crate::coord::{EcefPosition, EcefVector, covariance_to_enu, ecef_to_enu, ecef_to_geodetic};
use crate::geometry::sqrt_or_zero;
use crate::math;
use crate::sat::{Satellite, System};
use crate::time::Time;
use alloc::vec::Vec;

/// The status of a solution. [`Spp`](crate::spp::Spp) produces `Single`.
/// [`Rtk`](crate::rtk::Rtk) produces `Float`, `Dgps` or, with its fallback option, `Single`.
/// Other codes can be stored by callers. Engine support stays limited to the cases above.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SolutionStatus {
    /// Fixed ambiguities.
    Fix,
    /// Float ambiguities.
    Float,
    /// SBAS corrections.
    Sbas,
    /// Differential GPS.
    Dgps,
    /// Single point positioning.
    Single,
    /// Precise point positioning.
    Ppp,
}

impl SolutionStatus {
    /// The quality number Q of RTKLIB-EX and of the `.pos` file: 1 for `Fix` to 6 for
    /// `Ppp`.
    pub fn q(self) -> u8 {
        match self {
            SolutionStatus::Fix => 1,
            SolutionStatus::Float => 2,
            SolutionStatus::Sbas => 3,
            SolutionStatus::Dgps => 4,
            SolutionStatus::Single => 5,
            SolutionStatus::Ppp => 6,
        }
    }

    /// The status of the quality number `q`, the reverse of [`SolutionStatus::q`].
    /// `None` for a number with no status (0, or above 6).
    ///
    /// ```
    /// use rtklib2_core::spp::SolutionStatus;
    /// assert_eq!(SolutionStatus::from_q(1), Some(SolutionStatus::Fix));
    /// assert_eq!(SolutionStatus::from_q(0), None);
    /// ```
    pub fn from_q(q: u8) -> Option<SolutionStatus> {
        match q {
            1 => Some(SolutionStatus::Fix),
            2 => Some(SolutionStatus::Float),
            3 => Some(SolutionStatus::Sbas),
            4 => Some(SolutionStatus::Dgps),
            5 => Some(SolutionStatus::Single),
            6 => Some(SolutionStatus::Ppp),
            _ => None,
        }
    }
}

/// The clock value of a system other than GPS and SBAS, from [`Solution::time_offsets`]: its
/// offset from the clock of GPS, or, without a used GPS or SBAS satellite in any iteration,
/// its whole receiver clock bias.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeOffset {
    /// The system.
    pub system: System,
    /// The value (s). The residual of a satellite of this system takes
    /// [`Solution::clock_bias`] plus this value, so the value is the offset of the system
    /// from GPS. When no GPS or SBAS satellite is used in any iteration, `clock_bias` is 0.0
    /// and this value is the whole receiver clock bias of the system.
    pub offset: f64,
}

/// The receiver velocity of one epoch, with the clock drift when it comes from the Doppler
/// measurements.
///
/// Two writers make a velocity. The single point position gives it from the Doppler
/// measurements, with a clock drift (see [`Solution::velocity`] for when it exists). The
/// RTK filter ([`Rtk`](crate::rtk::Rtk)) gives the velocity state of its filter, with no
/// clock drift; the engine gives it with dynamics when its relative step reached the float
/// solution.
///
/// Known difference K10 extended: RTKLIB-EX stores the covariance as `float`; this value is
/// `f64`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Velocity {
    /// Receiver velocity in ECEF (m/s).
    pub ecef: [f64; 3],
    /// Covariance of the velocity in ECEF (m2/s2). Row and column order: x, y, z. For the
    /// velocity of the RTK filter this is the block of the filter covariance that belongs to
    /// the velocity states.
    pub covariance: [[f64; 3]; 3],
    /// Receiver clock drift (s/s): the fourth state of the velocity estimate (in m/s)
    /// divided by the speed of light. RTKLIB-EX does not output it. `None` for a velocity of
    /// the RTK filter, which has no clock drift state.
    pub clock_drift: Option<f64>,
}

/// A position solution of one epoch.
///
/// Geodetic coordinates cannot replace its ECEF position.
///
/// ```compile_fail,E0308
/// use rtklib2_core::{coord::Geodetic, spp::Solution};
/// fn replace(solution: &mut Solution, geodetic: Geodetic) {
///     solution.position = geodetic;
/// }
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    /// Time of the solution: the observation time minus `clock_bias`, so it is the
    /// observation time when no GPS or SBAS satellite is used in any iteration.
    ///
    /// The RTK engine ([`Rtk::solve`](crate::rtk::Rtk::solve)) gives the observation time
    /// when its single point position did not converge or was skipped.
    pub time: Time,
    /// Receiver position in ECEF (m).
    /// The type keeps raw components and carries no datum or epoch.
    pub position: EcefPosition,
    /// Covariance of the position in ECEF (m2). Row and column order: x, y, z.
    ///
    /// Known difference K10 from C: C stores the covariance as `float`; this field is `f64`.
    ///
    /// The RTK engine gives the covariance of its filter when its relative step reached the
    /// float solution, and with [`SolutionStatus::Fix`] the covariance with the fixed
    /// integers, which the filter does not keep. Else it is the covariance that the single
    /// point position of this call left, or, when that step failed or was skipped, the one
    /// that an earlier call left (which can be the filter's).
    pub covariance: [[f64; 3]; 3],
    /// Receiver clock bias (s): the clock of GPS and SBAS. It is 0.0 when no GPS or SBAS
    /// satellite was used in any iteration: then the clock of GPS is not estimated and the
    /// whole receiver clock bias of each other system is in [`Solution::time_offsets`].
    pub clock_bias: f64,
    /// Clock values of the systems other than GPS and SBAS that have a used satellite at
    /// convergence, in the order GLONASS, Galileo, BeiDou, NavIC, QZSS. RTKLIB-EX also gives
    /// the value of a system without a satellite, which is not meaningful and is not listed
    /// here. With a used GPS or SBAS satellite each value is the offset from `clock_bias`;
    /// without one in any iteration, `clock_bias` is 0.0 and each value is the whole
    /// receiver clock bias of its system (see [`TimeOffset`]).
    pub time_offsets: Vec<TimeOffset>,
    /// The status of the solution.
    pub status: SolutionStatus,
    /// Number of satellites that the solution used.
    pub satellites: usize,
    /// Age of the differential correction (s); `None` for single point positioning (C prints
    /// 0). The RTK engine ([`Rtk`](crate::rtk::Rtk)) gives `Some`: the rover time minus the
    /// base time (with [`interpolate_base`](crate::rtk::RtkOptions::interpolate_base) the
    /// value that the interpolation gives), stored as a 32-bit value as RTKLIB-EX does and
    /// widened to `f64`. It is also `Some` for a `Single` solution of the RTK engine. After
    /// an end of the engine before its age test (no base record, base position error) it is
    /// 0.0 or the value of an earlier epoch.
    pub age: Option<f64>,
    /// Ambiguity ratio of the integer search of the RTK engine, `Fix` or not; `None` for
    /// single point positioning (C prints 0) and when no ratio test ran.
    pub ratio: Option<f64>,
    /// The satellite of the record that RAIM left out, `None` when RAIM did not run.
    ///
    /// The accepted trial drops one record, not one satellite: the satellite can have
    /// another record in the used list (a duplicated pair is dropped by `rescode` only when
    /// both stand side by side), and the dropped record can be one that the first solve did
    /// not use (no satellite state, below the elevation mask). The other values of the
    /// solution are those of the accepted trial: `time`, `position`, `covariance`,
    /// `clock_bias`, `time_offsets`, `satellites` and `velocity`.
    pub raim_excluded: Option<Satellite>,
    /// The receiver velocity and clock drift from the Doppler measurements, or `None` when
    /// there is no estimate.
    ///
    /// The solution of the RTK engine ([`Rtk::solve`](crate::rtk::Rtk::solve)) has the
    /// velocity of its filter instead when the engine runs with dynamics and its relative
    /// step reached the float solution; with [`SolutionStatus::Fix`] it is the velocity with
    /// the fixed integers. Both have `clock_drift` `None`. After an earlier end of the step
    /// it is the single point velocity or the last one written. The rest of this text is
    /// about the single point velocity.
    ///
    /// The estimate runs after a valid position, also after a kept RAIM trial. It uses the
    /// records that the position of this solution used (for a kept RAIM trial the records of
    /// that trial) with their look angles of the last iteration. A record counts when it has
    /// a Doppler that is not 0.0 (see [`SatObs::doppler`](crate::obs::SatObs::doppler)), a
    /// carrier frequency for the code of its pseudorange, and a satellite velocity that is
    /// not 0. The value is `None` when fewer than 4 records count, when the normal matrix
    /// cannot be inverted or its inverse is not finite, or when the iteration does not
    /// converge in 10 iterations, which a Doppler that is not finite in a counted record
    /// causes. It is also `None` when the epoch has no Doppler at all.
    ///
    /// Known difference D5: C prints a velocity 0 and the standard deviations of the
    /// velocity covariance that C still holds: the one of the last epoch with a velocity, or
    /// 0 after a kept RAIM trial. A user cannot tell that from a result.
    pub velocity: Option<Velocity>,
}

/// The standard deviations of a solution in the local frame as the `.pos` file of
/// RTKLIB prints them, from [`Solution::enu_deviations`] (position, in m) and
/// [`Solution::velocity_enu_deviations`] (velocity, in m/s).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnuDeviations {
    /// Standard deviation of the north component (m, or m/s for the velocity).
    pub north: f64,
    /// Standard deviation of the east component (m, or m/s for the velocity).
    pub east: f64,
    /// Standard deviation of the up component (m, or m/s for the velocity).
    pub up: f64,
    /// Signed root of the north-east covariance (m, or m/s for the velocity).
    pub north_east: f64,
    /// Signed root of the east-up covariance (m, or m/s for the velocity).
    pub east_up: f64,
    /// Signed root of the up-north covariance (m, or m/s for the velocity).
    pub up_north: f64,
}

/// Signed square root: the root of the absolute value with the sign of the number.
pub(super) fn signed_sqrt(covar: f64) -> f64 {
    if covar < 0.0 {
        -math::sqrt(-covar)
    } else {
        math::sqrt(covar)
    }
}

impl Solution {
    /// The six values of the `.pos` file of RTKLIB (columns `sdn`, `sde`, `sdu`,
    /// `sdne`, `sdeu`, `sdun`) in the local frame of the solution position, in m.
    ///
    /// The covariance is turned to east, north, up at the geodetic position of the solution
    /// ([`covariance_to_enu`]). The three standard deviations are the root of a diagonal
    /// element, 0.0 for a negative number or NaN. The other three are the signed roots of the
    /// off-diagonal elements, that is north-east, up-east and up-north.
    pub fn enu_deviations(&self) -> EnuDeviations {
        enu_deviations_of(&self.position, &self.covariance)
    }

    /// The receiver velocity in the local frame of the solution position: east, north, up
    /// (m/s). `None` when [`Solution::velocity`] is `None`.
    pub fn velocity_enu(&self) -> Option<[f64; 3]> {
        let velocity = self.velocity?;
        let pos = ecef_to_geodetic(&self.position);
        Some(ecef_to_enu(&pos, &EcefVector::from_raw(velocity.ecef)).into_array())
    }

    /// The six standard deviations of the velocity in the local frame of the solution
    /// position, as the velocity columns of the `.pos` file of RTKLIB, in m/s. `None` when
    /// [`Solution::velocity`] is `None`. The values are built as in
    /// [`Solution::enu_deviations`], from the velocity covariance.
    pub fn velocity_enu_deviations(&self) -> Option<EnuDeviations> {
        let velocity = self.velocity?;
        Some(enu_deviations_of(&self.position, &velocity.covariance))
    }
}

/// The ENU standard deviations of a covariance at a position, for [`Solution::enu_deviations`]
/// and [`Solution::velocity_enu_deviations`] (one owner).
fn enu_deviations_of(position: &EcefPosition, covariance: &[[f64; 3]; 3]) -> EnuDeviations {
    let pos = ecef_to_geodetic(position);
    let q = covariance_to_enu(&pos, covariance);
    EnuDeviations {
        north: sqrt_or_zero(q[1][1]),
        east: sqrt_or_zero(q[0][0]),
        up: sqrt_or_zero(q[2][2]),
        north_east: signed_sqrt(q[1][0]),
        east_up: signed_sqrt(q[2][0]),
        up_north: signed_sqrt(q[2][1]),
    }
}
