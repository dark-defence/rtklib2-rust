// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Single point positioning (SPP) with the pseudoranges of all satellite systems.
//!
//! The engine follows the C functions `pntpos`, `estpos`, `rescode`, `valsol`, `raim_fde`,
//! `estvel` and `resdop` (`src/pntpos.c`) for the default options of `rnx2rtkp`: the first
//! frequency pseudorange, the broadcast ionosphere model, the Saastamoinen troposphere model
//! and the broadcast ephemeris. Which systems are used is the option [`SppOptions::systems`].
//! The SNR mask and code bias files are not ported.
//!
//! The states are the receiver position and clock values in m. C estimates nine states: the
//! position, the clock of GPS and SBAS, and one clock offset for each of GLONASS, Galileo,
//! BeiDou, NavIC and QZSS (`src/pntpos.c:34-36`). A group of systems that has no used
//! satellite is tied by a constraint row that touches no other state (`src/pntpos.c:361-367`).
//! This engine solves only the position and the clock values of the groups that have a used
//! satellite: the same least squares problem without the constraint rows. The clock of a
//! system other than GPS and SBAS is the clock of GPS plus the time offset of the system
//! ([`Solution::time_offsets`]).
//!
//! The group delay of a satellite is the one of the first record of the satellite in
//! the navigation data, as in C; an SBAS satellite has none (see
//! [`SatState::group_delay`](crate::ephemeris::SatState::group_delay)).
//!
//! The pseudorange of a satellite is the one of the code selection of the epoch
//! ([`ObsEpoch::code_selection`]); an epoch without a selection takes the best code of the
//! first frequency ([`SatObs::pseudorange`]).
//!
//! After a valid position the engine estimates the receiver velocity and the clock drift
//! from the Doppler measurements ([`Solution::velocity`]).
//!
//! Known differences from C: K10 (the covariances of the position and of the velocity are
//! kept as `f64`, see [`Solution::covariance`] and [`Velocity::covariance`]), K11 (the
//! reduced system in place of the nine states, and the four states of the velocity; the
//! inverse is C `matinv`, and a value of it that is not finite is an error, where C goes
//! on; the last bits can differ there), K13 (two records of one satellite side by side in a
//! RAIM trial, also for the velocity, see [`Spp::solve`]), K14 (the satellite velocity is a
//! difference over 1 ms, see [`Spp::solve`]) and D5 (no velocity where C prints 0, see
//! [`Solution::velocity`]).
//! The other differences are named at the items: [`Spp::solve`] and [`dops`].
//!
//! NavIC follows the rules of the C functions `prange`, `varerr` and `satexclude`. The
//! checks against the output of the C program have no NavIC satellite: the stored runs leave
//! NavIC out.
//!
//! [`ObsEpoch::code_selection`]: crate::obs::ObsEpoch::code_selection
//! [`SatObs::pseudorange`]: crate::obs::SatObs::pseudorange
//!
//! ```
//! use rtklib2_core::ephemeris::Navigation;
//! use rtklib2_core::obs::ObsEpoch;
//! use rtklib2_core::spp::{Spp, SppOptions};
//! use rtklib2_core::time::Time;
//! use rtklib2_core::Error;
//!
//! // One solver for one run: it keeps the last position as the start of the next epoch.
//! let mut spp = Spp::new(SppOptions::default());
//! let nav = Navigation::new(Vec::new(), None);
//! let epoch = ObsEpoch {
//!     time: Time::from_calendar([2005.0, 4.0, 2.0, 0.0, 0.0, 0.0])?,
//!     satellites: Vec::new(),
//!     code_selection: None,
//! };
//! assert_eq!(spp.solve(&epoch, &nav), Err(Error::NoObservations));
//! # Ok::<(), Error>(())
//! ```

use crate::atmos::{Klobuchar, klobuchar_delay, saastamoinen_delay};
use crate::consts::{CLIGHT, FREQ1_GLO, FREQ2_GLO, FREQL1, FREQL5, FREQS, OMGE};
use crate::coord::{
    covariance_to_enu, ecef_to_enu, ecef_to_geodetic, enu_rotation, norm, sum_products,
};
use crate::ephemeris::{GroupDelay, Navigation, SatState};
use crate::error::Error;
use crate::geometry::{azimuth_elevation, dops, geometric_distance, invert_finite, sqrt_or_zero};
use crate::math;
use crate::obs::ObsEpoch;
use crate::sat::{Satellite, System};
use crate::signal::Code;
use crate::time::Time;
use alloc::vec;
use alloc::vec::Vec;

/// Number of states of the C least squares problem: the position, the clock of GPS and SBAS
/// and five clock offsets of other systems. C: `NX` is `4+5` with `QZSDT`,
/// `src/pntpos.c:34-36`. The state array has this layout (as `x` in C): 0 to 2 position, 3
/// the clock of group 0, `3 + g` the clock of group `g`.
const NX: usize = 9;

/// Number of clock groups: GPS with SBAS, GLONASS, Galileo, BeiDou, NavIC and QZSS. C:
/// `NX-3`, the size of `mask`, `src/pntpos.c:285`.
const CLOCK_GROUPS: usize = NX - 3;

/// Number of position states.
const POSITION_STATES: usize = 3;

/// The systems of the clock groups 1 to 5, in the order of C `dtr[1]` to `dtr[5]`
/// (`src/pntpos.c:443-448`): GLONASS, Galileo, BeiDou, NavIC, QZSS.
const OFFSET_SYSTEMS: [System; CLOCK_GROUPS - 1] = [
    System::Glonass,
    System::Galileo,
    System::BeiDou,
    System::Navic,
    System::Qzss,
];

/// Maximum number of iterations. C: `MAXITR`, `src/pntpos.c:40`.
const MAX_ITERATIONS: usize = 10;

/// The iteration has converged when the norm of the update is below this value (m).
/// C: `1E-4`, `src/pntpos.c:439`.
const CONVERGENCE_LIMIT: f64 = 1e-4;

/// Standard deviation of the Doppler measurement (Hz). C: `opt->err[4]`, 1.0 in
/// `src/rtkcmn.c:214`, read by `estvel` in `src/pntpos.c:603`. The option `stats-errdoppler`
/// is not ported, so the branch `err<=0.0` (`src/pntpos.c:584`) cannot run.
const DOPPLER_ERROR_HZ: f64 = 1.0;

/// The velocity iteration has converged when the norm of the update is below this value
/// (m/s). C: `1E-6`, `src/pntpos.c:619`.
const VELOCITY_CONVERGENCE_LIMIT: f64 = 1e-6;

/// Number of states of the velocity estimate: the velocity and the clock drift. C: `x[4]`,
/// `src/pntpos.c:602`; fewer rows than this end the estimate (`src/pntpos.c:611`).
const VELOCITY_STATES: usize = 4;

/// Largest GDOP of a valid solution. C: `MAX_GDOP`, `src/pntpos.c:48`.
const MAX_GDOP: f64 = 30.0;

/// RAIM runs only for an epoch with at least this number of records. C: `n>=6`,
/// `src/pntpos.c:689`.
const RAIM_MIN_RECORDS: usize = 6;

/// A RAIM trial needs at least this number of used satellites. C: `nvsat<5`,
/// `src/pntpos.c:511`.
const RAIM_MIN_SATELLITES: usize = 5;

/// The rms (m) that a RAIM trial must not exceed at the start. C: `rms=100.0`,
/// `src/pntpos.c:480`.
const RAIM_START_RMS: f64 = 100.0;

/// Standard deviation of the Saastamoinen model error (m). C: `ERR_SAAS`,
/// `src/pntpos.c:43`.
const ERR_SAAS: f64 = 0.3;

/// Error factor of the broadcast ionosphere model. C: `ERR_BRDCI`, `src/pntpos.c:44`.
const ERR_BRDCI: f64 = 0.5;

/// Standard deviation of the code bias (m). C: `ERR_CBIAS`, `src/pntpos.c:45`.
const ERR_CBIAS: f64 = 0.3;

/// Relative humidity of the Saastamoinen model. C: `REL_HUMI`, `src/pntpos.c:46`.
const REL_HUMI: f64 = 0.7;

/// Offset in the denominator of the troposphere variance. C: `0.1`,
/// `src/pntpos.c:263`.
const TROP_VAR_SIN_OFFSET: f64 = 0.1;

/// Smallest elevation for the measurement error: 5 degrees. C: `MIN_EL`,
/// `src/pntpos.c:47`.
const MIN_ELEVATION_DEG: f64 = 5.0;

/// Largest variance of a broadcast ephemeris that is used (m2): 300 m squared.
/// C: `MAX_VAR_EPH`, `src/rtkcmn.c:165`.
const MAX_VAR_EPH: f64 = 300.0 * 300.0;

/// Default elevation mask: 15 degrees. C: `prcopt_default.elmin`, `src/rtkcmn.c:207`.
const DEFAULT_ELEVATION_MASK_DEG: f64 = 15.0;

/// Constant term of the pseudorange error (m). C: `prcopt_default.err[1]`,
/// `src/rtkcmn.c:215`.
const ERR_BASE: f64 = 0.003;

/// Elevation term of the pseudorange error (m). C: `prcopt_default.err[2]`,
/// `src/rtkcmn.c:215`.
const ERR_ELEVATION: f64 = 0.003;

/// Code error ratio. C: `prcopt_default.eratio[0]`, `src/rtkcmn.c:214`.
const CODE_ERROR_RATIO: f64 = 300.0;

/// Error factor of GPS. C: `EFACT_GPS`, `src/rtklib.h:121`.
const ERROR_FACTOR_GPS: f64 = 1.0;

/// Error factor of Galileo. C: `EFACT_GAL`, `src/rtklib.h:123`; the RTK `varerr` has the case
/// (`src/rtkpos.c:421`). The SPP `varerr` has no Galileo case and takes `EFACT_GPS` in its
/// default case (`src/pntpos.c:62`); the two values are equal (1.0).
const ERROR_FACTOR_GALILEO: f64 = 1.0;

/// Error factor of GLONASS. C: `EFACT_GLO`, `src/rtklib.h:122`.
const ERROR_FACTOR_GLONASS: f64 = 1.5;

/// Error factor of SBAS. C: `EFACT_SBS`, `src/rtklib.h:127`.
const ERROR_FACTOR_SBAS: f64 = 3.0;

/// Error factor of BeiDou. C: `EFACT_CMP`, `src/rtklib.h:125`.
const ERROR_FACTOR_BEIDOU: f64 = 1.0;

/// Error factor of QZSS. C: `EFACT_QZS`, `src/rtklib.h:124`.
const ERROR_FACTOR_QZSS: f64 = 1.0;

/// Error factor of NavIC. C: `EFACT_IRN`, `src/rtklib.h:126`.
const ERROR_FACTOR_NAVIC: f64 = 1.5;

/// The error factor of a system, the one table of the SPP and the RTK variance. C: the cases
/// of `varerr`, `src/pntpos.c:55-63` and `src/rtkpos.c:418-427`, with the values of
/// `src/rtklib.h:121-127`. C `pntpos` has no Galileo case and takes `EFACT_GPS`
/// (`src/pntpos.c:62`); `EFACT_GAL` has the same value, so one table serves both.
pub(crate) fn error_factor(system: System) -> f64 {
    match system {
        System::Gps => ERROR_FACTOR_GPS,
        System::Glonass => ERROR_FACTOR_GLONASS,
        System::Galileo => ERROR_FACTOR_GALILEO,
        System::Qzss => ERROR_FACTOR_QZSS,
        System::BeiDou => ERROR_FACTOR_BEIDOU,
        System::Navic => ERROR_FACTOR_NAVIC,
        System::Sbas => ERROR_FACTOR_SBAS,
    }
}

/// The health bits of QZSS that are kept: `svh&=0xFE` masks bit 0 (the LEX health). C:
/// `src/rtkcmn.c:542`.
const QZSS_HEALTH_MASK: u32 = 0xFE;

/// Health bits of GLONASS that make a satellite unhealthy at once. C: `svh & 9`,
/// `src/rtkcmn.c:544`.
const GLONASS_UNHEALTHY_BITS: u32 = 9;

/// Health bits of GLONASS that are compared with [`GLONASS_BAD_VALUE`]. C: `svh & 6`,
/// `src/rtkcmn.c:544`.
const GLONASS_VALUE_BITS: u32 = 6;

/// The value of [`GLONASS_VALUE_BITS`] that makes a GLONASS satellite unhealthy. C:
/// `(svh & 6) == 4`, `src/rtkcmn.c:544`.
const GLONASS_BAD_VALUE: u32 = 4;

/// Options of the single point positioning.
///
/// The struct is `non_exhaustive`: start from [`SppOptions::default`] and set the
/// fields.
///
/// ```
/// use rtklib2_core::sat::System;
/// use rtklib2_core::spp::SppOptions;
///
/// let mut options = SppOptions::default();
/// options.elevation_mask = 10.0_f64.to_radians();
/// options.systems = vec![System::Gps, System::Galileo];
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SppOptions {
    /// Elevation mask (rad): satellites below it are not used. Default: 15 degrees.
    pub elevation_mask: f64,
    /// The systems whose satellites are used. Default: GPS, GLONASS, Galileo and BeiDou.
    ///
    /// C: the option `navsys` of `postpos` drops the records of other systems before
    /// `pntpos` (`src/postpos.c:457-461`); the default of `rnx2rtkp` is
    /// `SYS_GPS|SYS_GLO|SYS_GAL|SYS_CMP` (`app/consapp/rnx2rtkp/rnx2rtkp.c:195-197`). The
    /// order and repeated entries have no meaning. With `System::Sbas` an SBAS satellite is used
    /// when the store holds an SBAS record for its time (see [`Navigation::select_sbas`]): its
    /// pseudorange has no group delay (C `prange`, `src/pntpos.c:190`) and it uses the receiver
    /// clock of GPS (C `rescode`, `src/pntpos.c:351`). Without GPS in the list the clock of GPS
    /// is not estimated: see [`Solution::time_offsets`].
    pub systems: Vec<System>,
    /// Receiver autonomous integrity monitoring, fault detection and exclusion (the C option
    /// `pos1-posopt5`, `posopt[4]`). Default: `false`, as in C.
    ///
    /// It runs only when the first solve of an epoch fails and the epoch has 6 or more
    /// records of [`SppOptions::systems`] (records without a satellite state count): see
    /// [`Spp::solve`]. A large chi-square value does not start it (C: the fork only writes
    /// a warning, `src/pntpos.c:382-385`).
    pub raim: bool,
}

impl Default for SppOptions {
    /// The defaults of `rnx2rtkp`: an elevation mask of 15 degrees
    /// (C: `prcopt_default`, `src/rtkcmn.c:207`, `15.0*D2R`) and the systems GPS,
    /// GLONASS, Galileo and BeiDou, with RAIM off (`prcopt_default` sets no `posopt`,
    /// `src/rtkcmn.c:204-226`).
    fn default() -> SppOptions {
        SppOptions {
            elevation_mask: DEFAULT_ELEVATION_MASK_DEG.to_radians(),
            systems: vec![
                System::Gps,
                System::Glonass,
                System::Galileo,
                System::BeiDou,
            ],
            raim: false,
        }
    }
}

/// The status of a solution. C: `SOLQ_FIX` and the next ones, `src/rtklib.h:408-414`.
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
    /// The quality number Q of the C library and of the `.pos` file: 1 for `Fix` to 6
    /// for `Ppp`. C: `SOLQ_FIX` to `SOLQ_PPP`, `src/rtklib.h:409-414`.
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
}

/// The clock value of a system other than GPS and SBAS, from [`Solution::time_offsets`]: its
/// offset from the clock of GPS, or, without a used GPS or SBAS satellite in any iteration,
/// its whole receiver clock bias.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeOffset {
    /// The system.
    pub system: System,
    /// The value (s). C: `dtr[1]` to `dtr[5]`, `src/pntpos.c:443-448`. The residual of a
    /// satellite of this system takes [`Solution::clock_bias`] plus this value, so the value
    /// is the offset of the system from GPS. When no GPS or SBAS satellite is used in any
    /// iteration, `clock_bias` is 0.0 and this value is the whole receiver clock bias of the
    /// system.
    pub offset: f64,
}

/// The receiver velocity of one epoch, with the clock drift when it comes from the Doppler
/// measurements.
///
/// Two writers make a velocity. The single point position gives it from the Doppler
/// measurements, with a clock drift (C: `estvel`, `src/pntpos.c:598-630`; see
/// [`Solution::velocity`] for when it exists). The RTK filter ([`Rtk`](crate::rtk::Rtk)) gives
/// the velocity state of its filter, with no clock drift (C: `relpos`, `src/rtkpos.c:2201-2209`);
/// the engine gives it with dynamics when its relative step reached the float solution.
///
/// Known difference K10 extended: C stores the covariance as `float` (`src/pntpos.c:622-627`);
/// this value is `f64`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Velocity {
    /// Receiver velocity in ECEF (m/s). C: `sol->rr[3]` to `sol->rr[5]`, `src/pntpos.c:621` for
    /// the Doppler velocity and `src/rtkpos.c:2203` for the velocity of the RTK filter.
    pub ecef: [f64; 3],
    /// Covariance of the velocity in ECEF (m2/s2). Row and column order: x, y, z. C: `qv`,
    /// `src/pntpos.c:622-627` (xx, yy, zz, xy, yz, zx) for the Doppler velocity; for the velocity
    /// of the RTK filter `src/rtkpos.c:2204-2208`, the same elements of the filter covariance.
    pub covariance: [[f64; 3]; 3],
    /// Receiver clock drift (s/s): the fourth state `x[3]` of C (`src/pntpos.c:602`, in m/s)
    /// divided by the speed of light. C does not output it. `None` for a velocity of the RTK
    /// filter, which has no clock drift state (C `relpos` writes only `rr[3..5]` and `qv`,
    /// `src/rtkpos.c:2201-2209`).
    pub clock_drift: Option<f64>,
}

/// A position solution of one epoch.
#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    /// Time of the solution: the observation time minus `clock_bias`, so it is the
    /// observation time when no GPS or SBAS satellite is used in any iteration.
    ///
    /// The RTK engine ([`Rtk::solve`](crate::rtk::Rtk::solve)) gives the observation time
    /// when its single point position did not converge or was skipped.
    pub time: Time,
    /// Receiver position in ECEF (m).
    pub position: [f64; 3],
    /// Covariance of the position in ECEF (m2). Row and column order: x, y, z.
    ///
    /// Known difference K10 from C: C stores the covariance as `float`
    /// (`src/pntpos.c:451-454`); this field is `f64`.
    ///
    /// The RTK engine gives the covariance of its filter (`src/rtkpos.c:2195-2199`) when its
    /// relative step reached the float solution. Else it is the covariance that the single
    /// point position of this call left, or, when that step failed or was skipped, the one
    /// that an earlier call left (which can be the filter's).
    pub covariance: [[f64; 3]; 3],
    /// Receiver clock bias (s): the clock of GPS and SBAS. C: `dtr[0]`,
    /// `src/pntpos.c:442`. It is 0.0 when no GPS or SBAS satellite was used in any
    /// iteration: then the clock of GPS is not estimated and the whole receiver clock bias
    /// of each other system is in [`Solution::time_offsets`].
    pub clock_bias: f64,
    /// Clock values of the systems other than GPS and SBAS that have a used satellite at
    /// convergence, in the order GLONASS, Galileo, BeiDou, NavIC, QZSS. C: `dtr[1]` to
    /// `dtr[5]`, `src/pntpos.c:443-448`; C also gives the value of a system without a
    /// satellite, which is not meaningful and is not listed here. With a used GPS or SBAS
    /// satellite each value is the offset from `clock_bias`; without one in any iteration,
    /// `clock_bias` is 0.0 and each value is the whole receiver clock bias of its system (see
    /// [`TimeOffset`]).
    pub time_offsets: Vec<TimeOffset>,
    /// The status of the solution.
    pub status: SolutionStatus,
    /// Number of satellites that the solution used.
    pub satellites: usize,
    /// Age of the differential correction (s); `None` for single point positioning
    /// (C prints 0). The RTK engine ([`Rtk`](crate::rtk::Rtk)) gives `Some`: the rover time
    /// minus the base time (with [`interpolate_base`](crate::rtk::RtkOptions::interpolate_base)
    /// the value that the interpolation gives), stored as a 32-bit value as C does (`float age`,
    /// `src/rtklib.h:934`) and widened to `f64`. It is also `Some` for a `Single` solution of
    /// the RTK engine. After an end of the engine before its age test (no base record, base
    /// position error) it is 0.0 or the value of an earlier epoch.
    pub age: Option<f64>,
    /// Ambiguity ratio; `None` for single point positioning (C prints 0) and for a float RTK
    /// solution, which has no ambiguity resolution.
    pub ratio: Option<f64>,
    /// The satellite of the record that RAIM left out, `None` when RAIM did not run.
    ///
    /// C: `sat=obs[i].sat`, `src/pntpos.c:532`, the line "excluded by raim". The accepted
    /// trial drops one record, not one satellite: the satellite can have another record in
    /// the used list (a duplicated pair is dropped by `rescode` only when both stand side
    /// by side), and the dropped record can be one that the first solve did not use (no
    /// satellite state, below the elevation mask). The other values of the solution are
    /// those of the accepted trial: `time`, `position`, `covariance`, `clock_bias`,
    /// `time_offsets`, `satellites` and `velocity`.
    pub raim_excluded: Option<Satellite>,
    /// The receiver velocity and clock drift from the Doppler measurements, or `None` when
    /// there is no estimate.
    ///
    /// The solution of the RTK engine ([`Rtk::solve`](crate::rtk::Rtk::solve)) has the
    /// velocity of its filter instead when the engine runs with dynamics and its relative
    /// step reached the float solution; that velocity has `clock_drift` `None`. After an
    /// earlier end of the step it is the single point velocity or the last one written. The
    /// rest of this text is about the single point velocity.
    ///
    /// C: `estvel`, `src/pntpos.c:693-695`, called after a valid position, also after a
    /// kept RAIM trial. It uses the records that the position of this solution used (for a
    /// kept RAIM trial the records of that trial) with their look angles of the last
    /// iteration. A record counts when it has a Doppler that is not 0.0 (see
    /// [`SatObs::doppler`](crate::obs::SatObs::doppler)), a carrier frequency for the code of
    /// its pseudorange, and a satellite velocity that is not 0 (`src/pntpos.c:565-567`).
    /// The value is `None` when fewer than 4 records count, when the normal matrix cannot be
    /// inverted or its inverse is not finite, or when the iteration does not converge in 10
    /// iterations, which a Doppler that is not finite in a counted record causes. It is also
    /// `None` when the epoch has no Doppler at all.
    ///
    /// Known difference D5: C prints a velocity 0 and the standard deviations of the `qv`
    /// that C still holds: the one of the last epoch with a velocity (`src/rtkpos.c:2374`,
    /// `src/pntpos.c:450`, `622-627`), or 0 after a kept RAIM trial (`src/pntpos.c:478`,
    /// `531`). A user cannot tell that from a result.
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
/// C: `sqvar`, `src/solution.c:132`.
fn signed_sqrt(covar: f64) -> f64 {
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
    /// C: `outpos`, `src/solution.c:1243` and `1259-1263`, called by `outsols`. The
    /// covariance is turned to east, north, up at the geodetic position of the solution
    /// ([`covariance_to_enu`]). The three standard deviations are the root of a
    /// diagonal element, 0.0 for a negative number or NaN (macro `SQRT`,
    /// `src/solution.c:63`). The other three are the signed roots (`sqvar`,
    /// `src/solution.c:132`) of the elements `Q[1]`, `Q[2]` and `Q[5]` of the C matrix
    /// `Q` (column by column), that is north-east, up-east and up-north.
    pub fn enu_deviations(&self) -> EnuDeviations {
        enu_deviations_of(&self.position, &self.covariance)
    }

    /// The receiver velocity in the local frame of the solution position: east, north, up
    /// (m/s). `None` when [`Solution::velocity`] is `None`.
    ///
    /// C: `outpos`, `ecef2pos(sol->rr,pos)` (`src/solution.c:1243`) and
    /// `ecef2enu(pos,sol->rr+3,vel)` (`src/solution.c:1267`).
    pub fn velocity_enu(&self) -> Option<[f64; 3]> {
        let velocity = self.velocity?;
        let pos = ecef_to_geodetic(&self.position);
        Some(ecef_to_enu(&pos, &velocity.ecef))
    }

    /// The six standard deviations of the velocity in the local frame of the solution
    /// position, as the velocity columns of the `.pos` file of RTKLIB, in m/s. `None` when
    /// [`Solution::velocity`] is `None`. The values are built as in
    /// [`Solution::enu_deviations`], from the velocity covariance.
    ///
    /// C: `outpos`, `src/solution.c:1243` and `1268-1273`.
    pub fn velocity_enu_deviations(&self) -> Option<EnuDeviations> {
        let velocity = self.velocity?;
        Some(enu_deviations_of(&self.position, &velocity.covariance))
    }
}

/// The ENU standard deviations of a covariance at a position, for [`Solution::enu_deviations`]
/// and [`Solution::velocity_enu_deviations`] (one owner). C: `covenu` and the columns of
/// `outpos`, `src/solution.c:1245`, `1259-1263`, `1268`, `1271-1273`.
fn enu_deviations_of(position: &[f64; 3], covariance: &[[f64; 3]; 3]) -> EnuDeviations {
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

/// A single point positioning engine. It keeps the position of the last converged
/// epoch, which is the start of the next epoch (C: `sol->rr`, `src/pntpos.c:413`).
///
/// Use one value for one run over the epochs in time order. The value holds no
/// global state; two values can run in two threads.
///
/// ```
/// use rtklib2_core::spp::{Spp, SppOptions};
///
/// let spp = Spp::new(SppOptions::default());
/// let _copy = spp.clone();
/// ```
#[derive(Clone, Debug)]
pub struct Spp {
    options: SppOptions,
    position: [f64; 3],
}

/// One record of an epoch, with the data that `satposs` and `prange` give.
struct SatData {
    satellite: Satellite,
    /// `None`: no pseudorange or no ephemeris (C: `rs` is 0, the satellite is skipped
    /// by `geodist`).
    state: Option<SatState>,
    /// Code and pseudorange of the first frequency (C: `code[0]` and `P[0]`).
    observation: Option<(Code, f64)>,
    /// The channel of a GLONASS satellite (C: `sat2freq`, `src/rtkcmn.c:772-779`).
    channel: Option<i32>,
    /// The Doppler (Hz) of the first frequency, as stored (C: `D[0]`, `src/pntpos.c:565`),
    /// from [`SatObs::doppler`](crate::obs::SatObs::doppler).
    doppler: Option<f64>,
}

/// One row of the least squares problem, from [`rescode_with_looks`].
struct Row {
    /// Residual (m).
    v: f64,
    /// Design matrix row with the columns of C (`H` in `rescode`): the column 3 is 1.0
    /// for every row (`src/pntpos.c:340-342`); the column of the group of the row is 1.0
    /// too, when the group is not GPS and SBAS.
    h: [f64; NX],
    /// Variance of the residual (m2).
    var: f64,
    /// The clock group of the satellite, see [`clock_group`].
    group: usize,
    /// The index of the record in the list of the records (C: `i` in `rescode`).
    record: usize,
}

/// A used record of the last iteration: its index in the list of the records and its look
/// angles (azimuth, elevation, rad). C: `vsat[i]` and `azel[i*2]`, `azel[1+i*2]`
/// (`src/pntpos.c:294`, `353`).
#[derive(Clone, Copy)]
struct UsedRecord {
    record: usize,
    azel: (f64, f64),
}

/// What C keeps in `sol`, `azel`, `vsat` and `resp` after an estimate, also a failed one.
#[derive(Default)]
struct Kept {
    /// The solution that C writes at convergence, before `valsol` (`src/pntpos.c:440-456`).
    estimate: Option<Solution>,
    /// The look angles of the last `rescode` pass, one for each record.
    looks: Vec<Option<(f64, f64)>>,
    /// The used records of the last `rescode` pass with their residuals.
    rows: Vec<(usize, f64)>,
}

/// What the RTK engine reads from the SPP of its rover (C: `pntpos` with `sol`, `azel_`,
/// `vsat` and `resp`, `src/pntpos.c:646-715`). The start of the C code is `sol->rr`.
pub(crate) struct SppForRtk {
    /// What [`Spp::solve`] returns for the same epoch and start.
    pub result: Result<Solution, Error>,
    /// C `sol->time` after `pntpos`: the observation time (`src/pntpos.c:663`), or the time
    /// of the converged estimate that C keeps (`src/pntpos.c:441`). For an epoch without
    /// records C returns before line 663 (`src/pntpos.c:659-662`) and keeps the old time;
    /// here it is `epoch.time` (known difference D15 of `rtklib2_core::rtk`, the empty
    /// rover epoch).
    pub time: Time,
    /// The converged estimate that C keeps in `sol`, also when its validation failed (C
    /// writes before `valsol`, `src/pntpos.c:440-459`): the first estimate or a kept RAIM
    /// trial. `None` when none converged. The status is `Single` and the velocity `None`.
    /// `raim_excluded` is `None` here also after a kept RAIM trial (C `sol_e` has no such
    /// field); `result` has it.
    pub estimate: Option<Solution>,
    /// One entry for each record of the systems of the options, in the input order.
    pub records: Vec<RecordForRtk>,
}

/// The look angles, the use and the residual of one record, see [`SppForRtk`].
///
/// Known difference K13: when a kept RAIM trial has two records of one satellite side by
/// side, `rescode` never writes the slot of the second one (`src/pntpos.c:300-305`; `:294`
/// clears only the record that the loop reaches), and C still copies that slot
/// (`src/pntpos.c:523-528`): the angles hold 0 (`azel_e=zeros`, `:486`) or the value of an
/// earlier trial; `vsat` and `resp` hold the value of an earlier trial or memory that was
/// never set (`:487`). Here that record gives `None`, `false` and 0.0, and so does
/// the second record of such a pair when no trial is kept.
pub(crate) struct RecordForRtk {
    pub satellite: Satellite,
    /// C `azel_`: set when the record reached `satazel` in the last iteration of the
    /// estimate that C keeps (also below the mask); `None` is C 0. After a kept RAIM trial
    /// the record that the trial drops keeps the value it had before that trial: the one of
    /// the first estimate, or of an earlier kept trial (`src/pntpos.c:523-528`: a later kept
    /// trial replaces the earlier one, `:520`).
    pub azel: Option<(f64, f64)>,
    /// C `vsat`.
    pub used: bool,
    /// C `resp` of a used record, else 0.0.
    pub residual: f64,
}

/// Least squares by the normal equation. `rows` holds the design row (`n` values) and the
/// residual of each equation. Gives the update `dx` and the inverse `q` of the normal
/// matrix (rows one after the other), or `None` when the normal matrix cannot be inverted or
/// its inverse is not finite. The caller checks that there are at least `n` rows.
///
/// C: `lsq`, `src/rtkcmn.c:1428-1441`: `Ay=A*y`, `Q=A*A'`, `matinv`, `x=Q*Ay`
/// (`src/rtkcmn.c:1436-1438`). The sums keep the order of the C `matmul`. One owner for the
/// position and the velocity.
fn least_squares(rows: &[(Vec<f64>, f64)], n: usize) -> Option<(Vec<f64>, Vec<f64>)> {
    let mut ay = vec![0.0; n];
    for (i, out) in ay.iter_mut().enumerate() {
        *out = sum_products(rows.iter().map(|(h, v)| h[i] * v));
    }
    let mut normal = vec![0.0; n * n];
    for (i, normal_row) in normal.chunks_exact_mut(n).enumerate() {
        for (j, out) in normal_row.iter_mut().enumerate() {
            *out = sum_products(rows.iter().map(|(h, _)| h[i] * h[j]));
        }
    }
    let q = invert_finite(n, &normal)?;
    let mut dx = vec![0.0; n];
    for (out, q_row) in dx.iter_mut().zip(q.chunks_exact(n)) {
        *out = sum_products(q_row.iter().zip(&ay).map(|(a, b)| a * b));
    }
    Some((dx, q))
}

/// Square. C: `SQR`, `src/pntpos.c:31`.
fn sqr(x: f64) -> f64 {
    x * x
}

/// Tests if the rms of a RAIM trial is accepted: it is not above the best rms so far, so an
/// equal value replaces the earlier trial. C: `if (rms_e>rms) continue;`, `src/pntpos.c:520`.
/// A NaN is accepted, as in C.
fn is_not_worse(rms: f64, best: f64) -> bool {
    rms.partial_cmp(&best) != Some(core::cmp::Ordering::Greater)
}

/// The clock group of a system: 0 for GPS and SBAS, 1 GLONASS, 2 Galileo, 3 BeiDou, 4 NavIC,
/// 5 QZSS. C: the chain of `if` that writes `mask`, `src/pntpos.c:344-351`; the group of the
/// last `else` is 0. The order is the one of [`OFFSET_SYSTEMS`] (one owner).
fn clock_group(system: System) -> usize {
    OFFSET_SYSTEMS
        .iter()
        .position(|&offset_system| offset_system == system)
        .map_or(0, |index| index + 1)
}

/// Variance of the pseudorange error from the elevation (m2).
///
/// C: `varerr`, `src/pntpos.c:51-76`, with the default options. An elevation
/// below 5 degrees counts as 5 degrees. Note `/sin(el)`: C does not divide by the
/// square of the sine (`src/pntpos.c:66`). The error factor depends on the system
/// (`src/pntpos.c:55-63`, see [`error_factor`]); Galileo takes the default case, the factor of GPS.
fn pseudorange_variance(elevation: f64, system: System) -> f64 {
    let fact = error_factor(system);
    let min_el = MIN_ELEVATION_DEG.to_radians();
    let mut el = elevation;
    if el < min_el {
        el = min_el;
    }
    let mut varr = sqr(ERR_BASE) + sqr(ERR_ELEVATION) / math::sin(el);
    varr *= sqr(CODE_ERROR_RATIO);
    sqr(fact) * varr
}

/// Tests if the satellite is excluded by its health or the variance of its ephemeris.
///
/// C: `satexclude`, `src/rtkcmn.c:531`, without the system test (540) and without the lists
/// of the options. The caller chooses the systems: SPP uses only the records of
/// [`SppOptions::systems`]; the RTK engine drops the records outside `RtkOptions::systems`
/// before the residuals (C `src/postpos.c:457-460`). QZSS ignores the bit 0 of the health
/// (542). GLONASS is unhealthy when `(svh & 9) != 0 || (svh & 6) == 4` (543-547); every
/// other system when the health is not 0 (548-551). A variance above 300^2 excludes (552).
pub(crate) fn is_excluded(system: System, state: &SatState) -> bool {
    let mut svh = state.health;
    if system == System::Qzss {
        svh &= QZSS_HEALTH_MASK;
    }
    let unhealthy = if system == System::Glonass {
        svh & GLONASS_UNHEALTHY_BITS != 0 || svh & GLONASS_VALUE_BITS == GLONASS_BAD_VALUE
    } else {
        svh != 0
    };
    unhealthy || state.variance > MAX_VAR_EPH
}

/// The first frequency pseudorange (m) with the group delay of the satellite.
///
/// C: `prange` without the iono-free option, `src/pntpos.c:161-190`. `p1` is the
/// pseudorange and `code` the code of the slot 0 (`code[0]`). A group delay of a variant
/// that does not fit the system gives no correction.
///
/// * GPS and QZSS: `P1-b1` with the TGD (164-166).
/// * GLONASS: `P1-b1/(gamma-1.0)` with `b1` the negative `dtaun` times the speed of light
///   (the group delay of `gettgd`, 82-87) and `gamma` the square of `FREQ1_GLO/FREQ2_GLO`
///   (168-171); no `dtaun` counts as 0 (the record has no value).
/// * Galileo: `P1-b1` with the BGD E5b/E1 (173-176), because `rnx2rtkp` never selects
///   F/NAV (`getseleph` is 0).
/// * BeiDou: `P1-b1` with TGD1 for the code `L2I` (179). For another code C takes `tgd[2]`
///   (`L1P`, 180) or `tgd[2]+tgd[4]` (181), which the navigation records of this crate do
///   not have, so there is no correction (the codes `L2Q` and `L2X` of RINEX 3 get none).
/// * NavIC: `P1-gamma*b1` with `gamma` the square of `FREQs/FREQL5` (184-187).
/// * SBAS: `P1` (190).
fn corrected_pseudorange(system: System, code: Code, group_delay: GroupDelay, p1: f64) -> f64 {
    match (system, group_delay) {
        (System::Gps | System::Qzss, GroupDelay::Tgd(delay)) => p1 - delay * CLIGHT,
        (System::Glonass, GroupDelay::Glonass { dtaun }) => {
            let gamma = sqr(FREQ1_GLO / FREQ2_GLO);
            let b1 = -dtaun.unwrap_or(0.0) * CLIGHT;
            p1 - b1 / (gamma - 1.0)
        }
        (System::Galileo, GroupDelay::Galileo { e1_e5b, .. }) => p1 - e1_e5b * CLIGHT,
        (System::BeiDou, GroupDelay::BeiDou { tgd1, .. }) if code == Code::L2I => {
            p1 - tgd1 * CLIGHT
        }
        (System::Navic, GroupDelay::Tgd(delay)) => {
            let gamma = sqr(FREQS / FREQL5);
            p1 - gamma * (delay * CLIGHT)
        }
        _ => p1,
    }
}

/// The carrier frequency (Hz) of the code of a record. C: `sat2freq`,
/// `src/rtkcmn.c:766-785`: a GLONASS satellite takes the channel of its first record
/// (see [`SatData::channel`]); `None` replaces the C result 0.0. The rule is
/// [`Code::carrier_frequency`].
fn carrier_frequency(sat: &SatData, code: Code) -> Option<f64> {
    code.carrier_frequency(sat.satellite.system(), sat.channel)
}

/// [`rescode_with_looks`] without the look angles of the other records.
#[cfg(test)]
fn rescode(
    iteration: usize,
    sats: &[SatData],
    x: &[f64; NX],
    time: Time,
    klobuchar: Option<&Klobuchar>,
    elevation_mask: f64,
) -> (Vec<Row>, Vec<(f64, f64)>) {
    let mut looks = vec![None; sats.len()];
    rescode_with_looks(
        iteration,
        sats,
        x,
        time,
        klobuchar,
        elevation_mask,
        &mut looks,
    )
}

/// The rows of one iteration and the look angles of the used satellites.
///
/// C: `rescode`, `src/pntpos.c:277-369`. `x` is the state (the position and the clock
/// values in m, as `x` in C). `time` is the observation time. In the iteration 0 the
/// atmosphere terms and their variances are 0 (C: `iter>0`, `src/pntpos.c:313`). The
/// constraint rows of C (`src/pntpos.c:362-367`) are not built: they only fix the states
/// of groups without a used satellite.
///
/// It also gives the look angles of every record that reached `satazel` in this pass
/// (C: `azel`, set at `src/pntpos.c:311`, also for a record below the mask and for one that
/// a later test skips). `looks` has one place for each record, or is empty when the caller
/// does not want them. C clears the entry of each record that its loop reaches
/// (`src/pntpos.c:294`); here every place starts as `None` (C: 0), and the second record
/// of a side-by-side pair of one satellite is not reached (`:300-305`) and stays `None`.
fn rescode_with_looks(
    iteration: usize,
    sats: &[SatData],
    x: &[f64; NX],
    time: Time,
    klobuchar: Option<&Klobuchar>,
    elevation_mask: f64,
    looks: &mut [Option<(f64, f64)>],
) -> (Vec<Row>, Vec<(f64, f64)>) {
    looks.fill(None);
    let rr = [x[0], x[1], x[2]];
    let dtr = x[3];
    let pos = ecef_to_geodetic(&rr);
    let mut rows = Vec::new();
    let mut azels = Vec::new();
    let mut i = 0;
    while i < sats.len() {
        let sat = &sats[i];
        // Reject duplicated observation data: when the next record has the same
        // satellite, both are skipped (C: `i++` and the loop `i++`, `src/pntpos.c:300`).
        if sats
            .get(i + 1)
            .is_some_and(|next| next.satellite == sat.satellite)
        {
            i += 2;
            continue;
        }
        let record = i;
        i += 1;
        let system = sat.satellite.system();
        let Some(state) = &sat.state else {
            continue;
        };
        if is_excluded(system, state) {
            continue;
        }
        // geometric distance and elevation mask
        let Some((r, e)) = geometric_distance(&state.position, &rr) else {
            continue;
        };
        if r <= 0.0 {
            continue;
        }
        let (az, el) = azimuth_elevation(&pos, &e);
        if let Some(look) = looks.get_mut(record) {
            *look = Some((az, el));
        }
        if el < elevation_mask {
            continue;
        }
        let (mut dion, mut dtrp, mut vion, mut vtrp) = (0.0, 0.0, 0.0, 0.0);
        if iteration > 0 {
            // ionospheric correction, `ionocorr` with the broadcast model of GPS for every
            // system (`src/pntpos.c:231-234`), scaled to the frequency of the code
            dion = klobuchar_delay(time, klobuchar, &pos, az, el);
            vion = sqr(dion * ERR_BRDCI);
            let Some(freq) = sat
                .observation
                .and_then(|(code, _)| carrier_frequency(sat, code))
            else {
                continue;
            };
            dion *= sqr(FREQL1 / freq);
            vion *= sqr(sqr(FREQL1 / freq));
            // tropospheric correction, `tropcorr` (`src/pntpos.c:261-264`)
            dtrp = saastamoinen_delay(&pos, el, REL_HUMI);
            vtrp = sqr(ERR_SAAS / (math::sin(el) + TROP_VAR_SIN_OFFSET));
        }
        // pseudorange with the group delay (C: `prange`, `src/pntpos.c:110-191`)
        let Some((code, pr)) = sat.observation else {
            continue;
        };
        if pr == 0.0 {
            continue;
        }
        let p = corrected_pseudorange(system, code, state.group_delay, pr);
        if p == 0.0 {
            continue;
        }
        let vmeas = sqr(ERR_CBIAS);
        let mut v = p - (r + dtr - CLIGHT * state.clock_bias + dion + dtrp);
        // design matrix and time system offset (C: `src/pntpos.c:340-350`)
        let mut h = [0.0; NX];
        for (out, e) in h.iter_mut().zip(&e) {
            *out = -e;
        }
        h[POSITION_STATES] = 1.0;
        let group = clock_group(system);
        if group > 0 {
            let column = POSITION_STATES + group;
            v -= x[column];
            h[column] = 1.0;
        }
        let mut var = state.variance + vmeas + vion + vtrp;
        var += pseudorange_variance(el, system);
        rows.push(Row {
            v,
            h,
            var,
            group,
            record,
        });
        azels.push((az, el));
    }
    (rows, azels)
}

/// The rows of one iteration of the velocity estimate: the design row and the residual of
/// each record that counts, both divided by the standard deviation of the range rate.
///
/// C: `resdop`, `src/pntpos.c:549-596`. `position` is `rr`, `enu` the matrix `E` of
/// `xyz2enu` at `rr` (rows east, north, up) and `x` the velocity and the clock drift (m/s).
fn range_rate_rows(
    sats: &[SatData],
    used: &[UsedRecord],
    position: &[f64; 3],
    enu: &[[f64; 3]; 3],
    x: &[f64; VELOCITY_STATES],
) -> Vec<(Vec<f64>, f64)> {
    let mut rows = Vec::new();
    for record in used {
        let Some(sat) = sats.get(record.record) else {
            continue;
        };
        // C: `freq=sat2freq(obs[i].sat,obs[i].code[0],nav)`, `src/pntpos.c:563`.
        let freq = sat
            .observation
            .and_then(|(code, _)| carrier_frequency(sat, code));
        let (Some(doppler), Some(freq), Some(state)) = (sat.doppler, freq, &sat.state) else {
            continue;
        };
        // C: `obs[i].D[0]==0.0||...||norm(rs+3+i*6,3)<=0.0`, `src/pntpos.c:565-567`.
        if doppler == 0.0 || norm(&state.velocity) <= 0.0 {
            continue;
        }
        // line of sight in ECEF: `a` (`src/pntpos.c:569-572`), `E'*a` (`matmul("TN",...)`,
        // `src/pntpos.c:573`)
        let (az, el) = record.azel;
        let cosel = math::cos(el);
        let a = [math::sin(az) * cosel, math::cos(az) * cosel, math::sin(el)];
        let mut e = [0.0; 3];
        for (i, out) in e.iter_mut().enumerate() {
            *out = sum_products(enu.iter().zip(&a).map(|(row, a)| row[i] * a));
        }
        // satellite velocity relative to the receiver (`src/pntpos.c:576-578`)
        let sv = &state.velocity;
        let vs = [sv[0] - x[0], sv[1] - x[1], sv[2] - x[2]];
        // range rate with the Earth rotation correction (`src/pntpos.c:580-581`)
        let sp = &state.position;
        let rate = vs[0] * e[0]
            + vs[1] * e[1]
            + vs[2] * e[2]
            + OMGE / CLIGHT
                * (sv[1] * position[0] + sp[1] * x[0] - sv[0] * position[1] - sp[0] * x[1]);
        // `sig=(err<=0.0)?1.0:err*CLIGHT/freq`, `src/pntpos.c:584`
        let sig = DOPPLER_ERROR_HZ * CLIGHT / freq;
        // range rate residual (`src/pntpos.c:587`) and design row (`src/pntpos.c:590-592`)
        let v = (-doppler * CLIGHT / freq - (rate + x[3] - CLIGHT * state.clock_drift)) / sig;
        let h = e.iter().map(|e| -e / sig).chain([1.0 / sig]).collect();
        rows.push((h, v));
    }
    rows
}

/// The receiver velocity and clock drift from the Doppler of the used records.
///
/// C: `estvel`, `src/pntpos.c:598-630`. `position` is the position of the solution (C:
/// `sol->rr`), `used` the used records of the solution with their look angles. `None` where C
/// leaves the velocity unset: fewer than 4 rows (`src/pntpos.c:611`), a failed least squares
/// (`src/pntpos.c:615`), no convergence in `MAX_ITERATIONS` iterations (`src/pntpos.c:608`).
fn estimate_velocity(
    position: &[f64; 3],
    sats: &[SatData],
    used: &[UsedRecord],
) -> Option<Velocity> {
    let enu = enu_rotation(&ecef_to_geodetic(position));
    let mut x = [0.0; VELOCITY_STATES];
    for _ in 0..MAX_ITERATIONS {
        let rows = range_rate_rows(sats, used, position, &enu, &x);
        if rows.len() < VELOCITY_STATES {
            return None;
        }
        let (dx, q) = least_squares(&rows, VELOCITY_STATES)?;
        for (state, update) in x.iter_mut().zip(&dx) {
            *state += update;
        }
        if norm(&dx) < VELOCITY_CONVERGENCE_LIMIT {
            let n = VELOCITY_STATES;
            return Some(Velocity {
                ecef: [x[0], x[1], x[2]],
                // C: `qv` from `Q[0]`, `Q[5]`, `Q[10]`, `Q[1]`, `Q[6]`, `Q[2]`,
                // `src/pntpos.c:622-627`.
                covariance: [
                    [q[0], q[n], q[2 * n]],
                    [q[n], q[n + 1], q[2 * n + 1]],
                    [q[2 * n], q[2 * n + 1], q[2 * n + 2]],
                ],
                clock_drift: Some(x[3] / CLIGHT),
            });
        }
    }
    None
}

impl Spp {
    /// Makes an engine. The start position is (0, 0, 0), as in C.
    pub fn new(options: SppOptions) -> Spp {
        Spp {
            options,
            position: [0.0; 3],
        }
    }

    /// Computes the position of one epoch from the first frequency pseudoranges of the
    /// satellites of [`SppOptions::systems`].
    ///
    /// C: `pntpos`, `src/pntpos.c:646`, with `estpos` (line 401), `rescode` and
    /// `valsol` (371). Records of other systems are dropped first (C: `postpos`,
    /// `src/postpos.c:457-461`), also before the rule for duplicated records. The satellite
    /// states come from [`Navigation::satellite_state`] at the observation time with the
    /// transmission pseudorange (C: `satposs`, `src/ephemeris.c:781`).
    ///
    /// The pseudorange of a satellite and its code are those of the slot 0, and the
    /// transmission time uses the first slot that has a value: with a code selection of the
    /// epoch ([`ObsEpoch::code_selection`], decoder slots or a RINEX header) the
    /// selected code of the first frequency ([`SatObs::pseudorange`]) and
    /// [`SatObs::transmission_pseudorange`]; a satellite whose selected code has no value is
    /// not used, even when another code of the frequency has one (C: `prange`,
    /// `src/pntpos.c:123`). Without a selection (older RINEX files or explicit caller
    /// choice) the best code of the first frequency is used (see [`CodeSelection`]).
    ///
    /// The first solve of the epoch starts at the engine position (0 at the start; the
    /// position of the last converged solve, also of one with a bad geometry, or of the last
    /// accepted RAIM trial). The clock values start at 0 in each call and are kept over the
    /// iterations. It ends with the update below 1e-4 m, after at most 10 iterations. At
    /// convergence the engine position is set before the geometry is checked, so a solution
    /// with a bad geometry still moves the start of the next epoch (C: `src/pntpos.c:450`).
    ///
    /// RAIM ([`SppOptions::raim`], C: `raim_fde`, `src/pntpos.c:471-547`) runs only when the
    /// first solve fails with any error and the epoch has 6 or more records of the systems of
    /// the options (C: `src/pntpos.c:689`). The records without a satellite state count; the
    /// number 6 changes no result, because a trial has one record less and needs 5 used
    /// satellites (C: `src/pntpos.c:511`). Trial `i` solves again without the record `i`
    /// (one record, not one satellite), in the order of the records, with the same satellite
    /// states and clock values 0. The first trial starts at (0, 0, 0), and each later trial
    /// at the position of the last trial that converged, also one that was then rejected for
    /// its geometry or its number of satellites (C: `sol_e` is zero once per call,
    /// `src/pntpos.c:478`). A trial that fails with an error is skipped. A trial with fewer
    /// than 5 used satellites is skipped. Of the other trials, the one with the smallest rms
    /// of the residuals is kept: the rms is the root of the mean of the squares of the
    /// residuals after the clock values, without weights, of the used records of the last
    /// iteration of the trial, and it must not be above the best so far (100 m at the start),
    /// so an equal rms of a later trial wins (C: `src/pntpos.c:506-520`; for two records of
    /// one satellite side by side see K13 below). A trial with as many
    /// used satellites as states has residuals of about 0 and wins over every other trial (C
    /// does the same). The solution of the kept trial is returned with
    /// [`Solution::raim_excluded`] set, and the engine position is the position of that
    /// trial. When no trial is kept, the error of the first solve is returned and the engine
    /// position stays as the first solve left it (C: `msg` keeps the message of the first
    /// `estpos`, `src/pntpos.c:535`, which `rtkpos` writes, `src/rtkpos.c:2374-2375`). A
    /// solve that succeeds at first does not run RAIM, so with a valid first solution RAIM
    /// changes nothing, also when the residuals are large.
    ///
    /// The velocity ([`Solution::velocity`]) is estimated after a valid position, also after a
    /// kept RAIM trial, from the Doppler of the used records of that solution (C: `estvel`,
    /// `src/pntpos.c:598-630`, called at 693-695): four states, the velocity and the clock
    /// drift, by least squares with the standard deviation of 1 Hz for each Doppler. The
    /// Doppler of a record is [`SatObs::doppler`] of the first frequency index, and its
    /// frequency is the one of the code of the pseudorange. After a kept trial the records and
    /// look angles are those of the trial, mapped back to the list of the records (C:
    /// `src/pntpos.c:523-528`).
    ///
    /// Each iteration estimates the position, the clock of GPS and SBAS when a satellite of
    /// one of them is used, and the clock value of each other group that has a used
    /// satellite. The residual of a satellite takes the clock of GPS and SBAS and the value of
    /// its group (C: `src/pntpos.c:335` and `344-350`). When no GPS or SBAS satellite is
    /// used in any iteration, the clock of GPS is not estimated: `clock_bias` is 0.0, the
    /// time of the solution is the observation time, and each value of
    /// [`Solution::time_offsets`] is the whole receiver clock bias of its system.
    ///
    /// Errors: [`Error::NoObservations`] when no record of the epoch belongs to a system of
    /// the options (C: `n<=0`, `src/pntpos.c:659`); [`Error::TooFewSatellites`] when an
    /// iteration has fewer used satellites than 3 plus the number of groups with a used
    /// satellite (C: `nv<NX`, `src/pntpos.c:421`, where the constraint rows count);
    /// [`Error::SingularMatrix`] (C: `lsq error`, line 432); [`Error::NotConverged`]
    /// (C: line 466); [`Error::BadGeometry`] when the GDOP of the used satellites is
    /// not above 0 or is above 30 (C: `valsol`, `src/pntpos.c:393-397`).
    ///
    /// The group delay of a satellite is the one of `SatState::group_delay` (the first
    /// record, C `gettgd`); see the module text for the rules of each system. The
    /// ionosphere model is the one of GPS for every system, scaled by the frequency of the
    /// code (the GLONASS channel is the one of the first record, C `sat2freq`). NavIC is
    /// not checked against the output of the C program.
    ///
    /// Differences from C, besides K10 and K11 (K13 is the last bullet; K14 is the one before):
    ///
    /// * D6: C reads only the first 96 observations (`MAXOBS`, `src/pntpos.c:293`; the
    ///   velocity estimate too, `resdop`, `src/pntpos.c:561`); this function has no limit.
    /// * The chi-square test of `valsol` (`src/pntpos.c:382-385`) only writes a warning
    ///   in C and is not ported.
    /// * The normal matrix is inverted as in C `matinv`, but with the reduced system
    ///   of the states (K11); the last bits can differ there. A normal matrix or an inverse
    ///   with a value that is not finite gives [`Error::SingularMatrix`]; C goes on.
    /// * D5: [`Solution::velocity`] is `None` where C has no velocity result (fewer than 4
    ///   rows, `src/pntpos.c:611`; a failed least squares, 615; no convergence, 608-630). C
    ///   prints a velocity 0 and the standard deviations of the `qv` that C still holds: the
    ///   one of the last epoch with a velocity, or 0 after a kept RAIM trial
    ///   (`src/pntpos.c:450`, `478`, `531`, `622-627`).
    /// * K14: the satellite velocity and clock drift are the difference of two states 1 ms
    ///   apart, as in C (`src/ephemeris.c:554`, `588`, `589`). A difference in the last bits
    ///   of a satellite position is divided by that 1 ms in the velocity, so the receiver
    ///   velocity can differ from C by more than the last bits. The reference test compares
    ///   it within one print step of the `.pos` file.
    /// * K13: in a RAIM trial with two records of one satellite side by side, C also reads
    ///   the slot of the second record for `nvsat`, the rms, the GDOP and the velocity
    ///   (`estvel` takes `vsat` and `azel` of the kept trial, `src/pntpos.c:523-528`).
    ///   `rescode` does not write that slot (`src/pntpos.c:300-305`), so `vsat_e` and `resp_e`
    ///   hold the values of an earlier trial or were never set (`src/pntpos.c:487`,
    ///   `506-510`), and `azel_e` holds zero or the values of an earlier trial (`src/pntpos.c:486`,
    ///   `387-393`). This function uses only the rows of the trial.
    ///
    /// The satellites are taken in the order of `epoch.satellites`. C sorts the
    /// observations by time and satellite and removes duplicates before `pntpos`
    /// (`sortobs`, `src/rtkcmn.c:3110`, called by `readobsnav` in `src/postpos.c:782`); the
    /// RINEX reader of `rtklib2-formats` gives epochs in that order. The duplicate rule
    /// of `rescode` only sees records that stand side by side.
    ///
    /// Input that is not finite (NaN or infinity in a pseudorange or an ephemeris value)
    /// never panics and never gives a value that is not finite: the epoch gives an error, or
    /// with [`SppOptions::raim`] the solution of a trial without that record
    /// ([`Solution::raim_excluded`]). The start of the next epoch moves only at convergence
    /// (`src/pntpos.c:450`), which needs a finite step. A Doppler that is not finite does not
    /// change the position. In a record that the velocity uses (see [`Solution::velocity`])
    /// it gives `velocity` `None`.
    ///
    /// [`ObsEpoch::code_selection`]: crate::obs::ObsEpoch::code_selection
    /// [`SatObs::pseudorange`]: crate::obs::SatObs::pseudorange
    /// [`SatObs::doppler`]: crate::obs::SatObs::doppler
    /// [`SatObs::transmission_pseudorange`]: crate::obs::SatObs::transmission_pseudorange
    /// [`CodeSelection`]: crate::obs::CodeSelection
    pub fn solve(&mut self, epoch: &ObsEpoch, nav: &Navigation) -> Result<Solution, Error> {
        let sats = self.records(epoch, nav);
        if sats.is_empty() {
            return Err(Error::NoObservations);
        }
        self.solve_records(epoch.time, sats, nav.klobuchar())
    }

    /// The records of the systems of the options with the data that `satposs` and `prange`
    /// give, in the order of the epoch.
    fn records(&self, epoch: &ObsEpoch, nav: &Navigation) -> Vec<SatData> {
        let selection = epoch.code_selection.as_ref();
        let mut sats = Vec::new();
        for obs in &epoch.satellites {
            if !self.options.systems.contains(&obs.satellite.system()) {
                continue;
            }
            let state = obs
                .transmission_pseudorange(selection)
                .and_then(|pr| nav.satellite_state(obs.satellite, epoch.time, pr));
            sats.push(SatData {
                satellite: obs.satellite,
                state,
                observation: obs.pseudorange(0, selection),
                channel: nav.glonass_channel(obs.satellite),
                doppler: obs.doppler(0, selection).map(|(_, doppler)| doppler),
            });
        }
        sats
    }

    /// [`Spp::solve`] for the RTK engine: it sets the start position (C: `sol->rr`), runs the
    /// same solve and also gives what C keeps in `sol`, `azel_`, `vsat` and `resp` (see
    /// [`SppForRtk`]). An epoch without records of the systems gives
    /// [`Error::NoObservations`] and no records.
    pub(crate) fn solve_for_rtk(
        &mut self,
        start: [f64; 3],
        epoch: &ObsEpoch,
        nav: &Navigation,
    ) -> SppForRtk {
        self.position = start;
        let sats = self.records(epoch, nav);
        if sats.is_empty() {
            return Self::for_rtk(
                epoch.time,
                &sats,
                Err(Error::NoObservations),
                Kept::default(),
            );
        }
        self.solve_detail(epoch.time, sats, nav.klobuchar())
    }

    /// [`Spp::solve_kept`] with the data that C keeps, for [`Spp::solve_for_rtk`] (see
    /// [`SppForRtk`]).
    fn solve_detail(
        &mut self,
        time: Time,
        mut sats: Vec<SatData>,
        klobuchar: Option<&Klobuchar>,
    ) -> SppForRtk {
        let mut kept = Kept::default();
        let result = self.solve_kept(time, &mut sats, klobuchar, Some(&mut kept));
        Self::for_rtk(time, &sats, result, kept)
    }

    /// The first solve of an epoch and, when it fails and [`SppOptions::raim`] is set, the
    /// RAIM trials; see [`Spp::solve`]. `sats` are the records of the epoch in the order of
    /// the observations.
    ///
    /// C: `pntpos`, `src/pntpos.c:686-691`: `estpos`, then `raim_fde` when `estpos` failed.
    fn solve_records(
        &mut self,
        time: Time,
        mut sats: Vec<SatData>,
        klobuchar: Option<&Klobuchar>,
    ) -> Result<Solution, Error> {
        self.solve_kept(time, &mut sats, klobuchar, None)
    }

    /// [`Spp::solve_records`]. With `kept`, it also stores what C keeps in `sol`, `azel`,
    /// `vsat` and `resp` (see [`SppForRtk`]); without it nothing of that is built. After a
    /// kept RAIM trial the look angles of every record but the dropped one, and the used
    /// records, are those of the trial; the dropped record keeps the angles it had before
    /// that trial (C: `src/pntpos.c:523-534`). `sats` is the same after the call.
    fn solve_kept(
        &mut self,
        time: Time,
        sats: &mut Vec<SatData>,
        klobuchar: Option<&Klobuchar>,
        mut kept: Option<&mut Kept>,
    ) -> Result<Solution, Error> {
        let mask = self.options.elevation_mask;
        let first = Self::estimate_into(
            &mut self.position,
            mask,
            time,
            sats,
            klobuchar,
            kept.as_deref_mut(),
        );
        let error = match first {
            Ok((mut solution, _, used)) => {
                // C: `estvel` after a valid `estpos`, `src/pntpos.c:693-695`.
                solution.velocity = estimate_velocity(&solution.position, sats, &used);
                return Ok(solution);
            }
            Err(error) => error,
        };
        if !(self.options.raim && sats.len() >= RAIM_MIN_RECORDS) {
            return Err(error);
        }
        // C: `raim_fde`, `src/pntpos.c:471-547`. `sol_e` is zero once per call
        // (`src/pntpos.c:478`): the first trial starts at (0, 0, 0) and a later trial at the
        // position of the last trial that converged.
        let mut chain = [0.0; POSITION_STATES];
        let mut best: Option<(Solution, Vec<UsedRecord>)> = None;
        let mut best_rms = RAIM_START_RMS;
        for i in 0..sats.len() {
            // The trial drops the record i (`src/pntpos.c:489-499`).
            let dropped = sats.remove(i);
            let mut trial_kept = kept.is_some().then(Kept::default);
            let trial =
                Self::estimate_into(&mut chain, mask, time, sats, klobuchar, trial_kept.as_mut());
            sats.insert(i, dropped);
            let Ok((mut solution, residuals, mut used)) = trial else {
                continue;
            };
            if solution.satellites < RAIM_MIN_SATELLITES {
                continue;
            }
            // C: `rms_e` is the sum of the squares in record order, then the root of the mean
            // (`src/pntpos.c:506-516`).
            let mut sum = 0.0;
            for residual in &residuals {
                sum += sqr(*residual);
            }
            let rms = math::sqrt(sum / solution.satellites as f64);
            if !is_not_worse(rms, best_rms) {
                continue;
            }
            solution.raim_excluded = Some(sats[i].satellite);
            self.position = solution.position;
            best_rms = rms;
            // The trial list lacks the record i: the records from i on move back by one
            // place (C: the copy of `vsat_e` and `azel_e` to every record except `i`,
            // `src/pntpos.c:523-528`).
            for record in &mut used {
                if record.record >= i {
                    record.record += 1;
                }
            }
            if let (Some(kept), Some(trial_kept)) = (kept.as_deref_mut(), trial_kept) {
                kept.estimate = trial_kept.estimate;
                // C copies `azel` of every record but `i`; the record `i` keeps its angles.
                let places = (0..sats.len()).filter(|&j| j != i);
                for (place, look) in places.zip(trial_kept.looks) {
                    kept.looks[place] = look;
                }
                kept.rows = used
                    .iter()
                    .zip(&residuals)
                    .map(|(record, &residual)| (record.record, residual))
                    .collect();
            }
            best = Some((solution, used));
        }
        // C: `estvel` after the kept trial, `src/pntpos.c:693-695`.
        let (mut solution, used) = best.ok_or(error)?;
        solution.velocity = estimate_velocity(&solution.position, sats, &used);
        Ok(solution)
    }

    /// Joins the result and the kept data to the output of [`Spp::solve_for_rtk`].
    fn for_rtk(
        time: Time,
        sats: &[SatData],
        result: Result<Solution, Error>,
        kept: Kept,
    ) -> SppForRtk {
        let records = sats
            .iter()
            .zip(&kept.looks)
            .enumerate()
            .map(|(i, (sat, &azel))| {
                let row = kept.rows.iter().find(|(record, _)| *record == i);
                RecordForRtk {
                    satellite: sat.satellite,
                    azel,
                    used: row.is_some(),
                    residual: row.map_or(0.0, |&(_, residual)| residual),
                }
            });
        SppForRtk {
            result,
            time: kept
                .estimate
                .as_ref()
                .map_or(time, |solution| solution.time),
            records: records.collect(),
            estimate: kept.estimate,
        }
    }

    /// [`Spp::estimate_into`] without the data of C `sol`, `azel`, `vsat` and `resp`.
    #[cfg(test)]
    fn estimate(
        position: &mut [f64; POSITION_STATES],
        elevation_mask: f64,
        time: Time,
        sats: &[SatData],
        klobuchar: Option<&Klobuchar>,
    ) -> Result<(Solution, Vec<f64>, Vec<UsedRecord>), Error> {
        Self::estimate_into(position, elevation_mask, time, sats, klobuchar, None)
    }

    /// The iteration of C `estpos` (`src/pntpos.c:401-470`) and the check of `valsol` for the
    /// records of one epoch; see [`Spp::solve`].
    ///
    /// `position` is the start and, at convergence, the end position (C: `sol->rr`,
    /// `src/pntpos.c:413` and `450`). The second value is the residual of each used record
    /// of the last iteration, in record order (C: `resp`, `src/pntpos.c:353`). The third
    /// value lists the used records of the last iteration with their look angles, in record
    /// order (C: `vsat` and `azel`, `src/pntpos.c:294` and `353`); the velocity estimate
    /// needs them. The velocity of the returned solution is `None`.
    ///
    /// With `kept` it also stores the data that C keeps in `sol`, `azel`, `vsat` and `resp`,
    /// also when the estimate fails (see [`Kept`]); without it nothing is built for them.
    fn estimate_into(
        position: &mut [f64; POSITION_STATES],
        elevation_mask: f64,
        time: Time,
        sats: &[SatData],
        klobuchar: Option<&Klobuchar>,
        mut kept: Option<&mut Kept>,
    ) -> Result<(Solution, Vec<f64>, Vec<UsedRecord>), Error> {
        if let Some(kept) = kept.as_deref_mut() {
            *kept = Kept {
                looks: vec![None; sats.len()],
                ..Kept::default()
            };
        }
        let mut x = [0.0; NX];
        x[..POSITION_STATES].copy_from_slice(position);
        for iteration in 0..MAX_ITERATIONS {
            let (rows, azels) = rescode_with_looks(
                iteration,
                sats,
                &x,
                time,
                klobuchar,
                elevation_mask,
                kept.as_deref_mut()
                    .map_or(&mut [][..], |k| &mut k.looks[..]),
            );
            if let Some(kept) = kept.as_deref_mut() {
                kept.rows = rows.iter().map(|row| (row.record, row.v)).collect();
            }
            let mut used_groups = [false; CLOCK_GROUPS];
            for row in &rows {
                used_groups[row.group] = true;
            }
            let group_count = used_groups.iter().filter(|used| **used).count();
            if rows.len() < POSITION_STATES + group_count {
                return Err(Error::TooFewSatellites { used: rows.len() });
            }
            // The states of this iteration: the position and the clock of each group with a
            // used satellite, in the order of the columns of C.
            let mut columns: Vec<usize> = (0..POSITION_STATES).collect();
            for (group, used) in used_groups.iter().enumerate() {
                if *used {
                    columns.push(POSITION_STATES + group);
                }
            }
            let n = columns.len();
            // weight by the standard deviation (C: `src/pntpos.c:427-430`)
            let weighted: Vec<(Vec<f64>, f64)> = rows
                .iter()
                .map(|row| {
                    let sig = math::sqrt(row.var);
                    (
                        columns.iter().map(|&c| row.h[c] / sig).collect(),
                        row.v / sig,
                    )
                })
                .collect();
            let (dx, q) = least_squares(&weighted, n).ok_or(Error::SingularMatrix)?;
            for (&column, update) in columns.iter().zip(&dx) {
                x[column] += update;
            }
            if norm(&dx) < CONVERGENCE_LIMIT {
                // C sets the position before it validates the solution (`src/pntpos.c:450`).
                *position = [x[0], x[1], x[2]];
                let gdop = dops(&azels, elevation_mask).map(|d| d.gdop);
                let geometry_ok = matches!(gdop, Some(g) if g > 0.0 && g <= MAX_GDOP);
                // Without `kept` nothing reads the `Solution` on this path, so the test comes
                // first and nothing is built.
                if kept.is_none() && !geometry_ok {
                    return Err(Error::BadGeometry { gdop });
                }
                let time_offsets = OFFSET_SYSTEMS
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| used_groups[index + 1])
                    .map(|(index, &system)| TimeOffset {
                        system,
                        offset: x[POSITION_STATES + 1 + index] / CLIGHT,
                    })
                    .collect();
                let solution = Solution {
                    time: time + (-x[3] / CLIGHT),
                    position: *position,
                    // C: `qr[3]=Q[1]`, `qr[4]=Q[2+NX]`, `qr[5]=Q[2]`, `src/pntpos.c:451-454`.
                    covariance: [
                        [q[0], q[n], q[2 * n]],
                        [q[n], q[n + 1], q[2 * n + 1]],
                        [q[2 * n], q[2 * n + 1], q[2 * n + 2]],
                    ],
                    clock_bias: x[3] / CLIGHT,
                    time_offsets,
                    status: SolutionStatus::Single,
                    satellites: rows.len(),
                    age: None,
                    ratio: None,
                    raim_excluded: None,
                    velocity: None,
                };
                // C writes `sol` before `valsol` (`src/pntpos.c:440-456`).
                if let Some(kept) = kept.as_deref_mut() {
                    kept.estimate = Some(solution.clone());
                }
                if !geometry_ok {
                    return Err(Error::BadGeometry { gdop });
                }
                let residuals = rows.iter().map(|row| row.v).collect();
                let used = rows
                    .iter()
                    .zip(&azels)
                    .map(|(row, &azel)| UsedRecord {
                        record: row.record,
                        azel,
                    })
                    .collect();
                return Ok((solution, residuals, used));
            }
        }
        Err(Error::NotConverged)
    }
}

#[cfg(test)]
mod tests;
