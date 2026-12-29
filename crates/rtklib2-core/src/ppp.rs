// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Precise point positioning (PPP) with one receiver: float solutions.
//!
//! [`Ppp`] takes the observations of one receiver and [`Navigation`] and gives a position
//! from the pseudoranges and the carrier phases, as the PPP modes of RTKLIB-EX do. The
//! position can move ([`PppMode::Kinematic`]), stand ([`PppMode::Static`]) or be given
//! ([`PppMode::Fixed`]). The engine takes the ionosphere-free combination of two frequency
//! slots, or each slot on its own with an estimated or the broadcast ionosphere
//! ([`PppIonosphere`]), broadcast or precise orbits and clocks, and the troposphere models
//! and estimates of [`PppTroposphere`]. The phase ambiguities stay float: RTKLIB-EX does not
//! fix them either. With broadcast orbits and clocks the position is about 1 m from the header
//! position on a stored hour of one station.
//!
//! In this version [`Ppp::new`] refuses the corrected orbits. The default options are those
//! of RTKLIB-EX, with the broadcast ionosphere:
//!
//! ```
//! use rtklib2_core::ephemeris::Navigation;
//! use rtklib2_core::obs::ObsEpoch;
//! use rtklib2_core::ppp::{Ppp, PppMode, PppOptions};
//! use rtklib2_core::time::Time;
//! use rtklib2_core::Error;
//!
//! let mut options = PppOptions::default();
//! options.mode = PppMode::Static;
//! let mut ppp = Ppp::new(options)?;
//! // an epoch without records: no solution
//! let time = Time::from_gps_week(2300, 0.0)?;
//! let epoch = ObsEpoch { time, satellites: Vec::new(), code_selection: None };
//! let nav = Navigation::new(Vec::new(), None);
//! assert_eq!(ppp.solve(&epoch, &nav), Err(Error::NoObservations));
//! # Ok::<(), Error>(())
//! ```
//!
//! # Precise products and antennas
//!
//! With [`EphemerisSource::Precise`] the orbits and clocks are those of
//! [`Navigation::precise`]. The standard deviations of the products enter the variance of
//! every phase and code, as in RTKLIB-EX. A clock file that gives large values (of the order
//! of 1 m) makes the phases of little use: the position then converges slowly.
//!
//! The corrections are the offsets and the variations of the receiver antenna
//! ([`PppOptions::antenna_rover`], [`PppOptions::antenna_variation`]), the offsets of the
//! satellite antennas of the products (they move the satellite positions), their variation
//! ([`PppOptions::satellite_variation`]) and the phase wind-up
//! ([`PppOptions::phase_windup`]).
//!
//! The tides ([`PppOptions::tides`]) move the receiver.
//! [`PppOptions::exclude_eclipsed`] leaves out satellites in the shadow of the Earth, and
//! [`PppOptions::day_boundary_reset`] starts the phase biases again at the start of a day.
//!
//! # One epoch
//!
//! The single point position of the receiver (with the broadcast ionosphere and the
//! Saastamoinen model), then the time update of the states, the satellite positions, the
//! eclipse test, the tides of the predicted position, and up to 8 rounds of: residuals of
//! the predicted states, measurement update, residuals of the new states. A round ends the
//! epoch when no residual of the new states is above 4 times its standard deviation; else
//! the satellite with the largest one is left out for the rest of the epoch. Without a
//! result the states keep the prediction.
//!
//! The states are the position (with [`PppOptions::dynamics`] also velocity and
//! acceleration), one receiver clock for GPS (with QZSS and SBAS), GLONASS, Galileo, BeiDou
//! and NavIC that starts new in each epoch, the zenith delay of the troposphere with two
//! gradients when they are estimated, a code delay with 3 or more frequencies and one phase
//! bias (m) for each satellite, without the combination one for each frequency slot. A phase
//! bias starts again after a cycle slip (loss of lock flag, jump of the geometry-free phase
//! or of the wide-lane combination) or an outage.
//!
//! # Ionosphere
//!
//! With [`PppIonosphere::Estimate`] and [`PppIonosphere::Broadcast`] each frequency slot
//! has its own phase row and code row, also with 1 frequency. The delay of a row is the
//! L1 delay times the square of the ratio of the L1 wavelength to that of the slot,
//! negative for a phase. The third slot of GPS and QZSS has 10 times the error.
//!
//! `Estimate` has a state for the vertical L1 delay of each satellite, mapped to the slant
//! with the single layer at 350 km. It starts from the difference of the pseudoranges of
//! the two slots of the combination (so it needs both, also with 1 frequency), takes the
//! process noise [`PppOptions::ionosphere_noise`], larger at low elevation, and is removed
//! after [`PppOptions::ionosphere_gap`] updates without a used phase. `Broadcast` takes the
//! Klobuchar values of GPS, with a standard deviation of half the delay.
//!
//! The ionosphere-free combination uses slot 0 and slot 1 with 2 frequencies and for
//! GLONASS, else slot 2. So with 1 frequency no system has a combination and there is no
//! solution with it, as in RTKLIB-EX. The variance of the combination is 9 times that of
//! one measurement, as in RTKLIB-EX.
//!
//! The rules for the input are those of [`crate::rtk`]: an epoch without a record of the
//! systems changes no state (known difference D15), of two records of one satellite the
//! first one counts, a value that is not finite is refused and no state that is not finite is
//! stored (known differences D19, D20 and K11). The measurement update is that of
//! [`crate::rtk`] (known difference KD-RK18).
//!
//! # Known differences from C
//!
//! KD-PV6: a slip of the second slot of the ionosphere-free combination starts the phase
//! bias again. RTKLIB-EX looks at slot 2 also for GLONASS when there are 3 or more
//! frequencies, while the combination of GLONASS takes slot 1.
//!
//! KD-PV7: a loss of lock flag marks a slip since the epoch before it in time. A run back in
//! time tests each phase with the flags of the last record with a phase, which is the next
//! one in time. RTKLIB-EX tests the flags of the current record in both directions.
//!
//! KD-PV5: the residual of a third slot code after the measurement update takes the code
//! delay after the update. RTKLIB-EX takes that of before it, so a receiver delay of some
//! metres makes good codes look like outliers.
//!
//! KD-PV1: the MOPS troposphere model ([`PppTroposphere::Mops`] and the start of an
//! estimated zenith delay) takes the time and the place of each call. RTKLIB-EX keeps the
//! zenith delay of the last place and computes it again only when the place moves by more
//! than 1E-7 rad or 1 m; the season is then that of the first call. The difference of the
//! zenith delay is at most 4E-5 m in one hour and 1E-3 m in one day.
//!
//! KD-PV2: a satellite without an ionosphere delay gets one at any time. RTKLIB-EX tests
//! there the outage count of another satellite, the one whose number is the place of the
//! satellite in the epoch, so after 120 epochs many new satellites are not used.
//!
//! KD-PV4: each receiver clock starts with the offset of its system from the single point
//! position, with precise products as with broadcast ones. RTKLIB-EX starts every clock at
//! that of GPS with precise products; without a GPS satellite that is 0.
//!
//! KD-PV8: the signal strength mask of the rover tests each frequency slot of the
//! ionosphere-free combination with the levels of that slot. RTKLIB-EX tests every slot
//! with the levels of the first frequency.

use crate::antenna::ReceiverAntenna;
use crate::consts::CLIGHT;
use crate::coord::EcefPosition;
use crate::ephemeris::{EphemerisSource, Navigation};
use crate::error::Error;
use crate::obs::ObsEpoch;
use crate::rtk::filter;
use crate::rtk::relative::{prepare, records, satellite_states};
use crate::rtk::residuals::nonzero;
use crate::rtk::state::{MAX_FREQUENCIES, ObsRecord, StateKey, States};
use crate::rtk::{
    AmbiguityUse, FrequencyStatus, Receiver, ResidualKind, RtkOptions, SatelliteStatus,
    antenna_is_valid, loading_is_valid,
};
use crate::sat::{Satellite, System};
use crate::spp::{
    SnrMask, Solution, SolutionStatus, Spp, SppIonosphere, SppOptions, TimeOffset, Velocity,
};
use crate::tides::{OceanLoading, TideOptions};
use crate::time::Time;
use alloc::vec::Vec;
use core::array;
use corrections::exclude_eclipsed;
use ionosphere::update_ionosphere;
use residuals::{EpochData, Pass, residuals};
use slip::update_biases;
use track::Tracks;
use update::{
    clock_index, position, troposphere_key, update_clocks, update_code_delay, update_position,
    update_troposphere,
};

/// Rounds of residuals and measurement update of an epoch. RTKLIB-EX value.
const ROUNDS: usize = 8;
/// The least number of satellites with a used phase of a PPP solution. RTKLIB-EX value.
const MIN_SATELLITES: usize = 4;

/// Position mode (RTKLIB-EX values `ppp-kine`, `ppp-static` and `ppp-fixed` of the option
/// `pos1-posmode`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PppMode {
    /// The receiver moves. This is the default.
    Kinematic,
    /// The receiver stands: the position state is set once. Its variance grows by
    /// [`PppOptions::position_noise`].
    Static,
    /// The receiver stands at this position (ECEF, m), which the engine takes as known.
    Fixed(EcefPosition),
}

/// How the ionosphere delay is treated (RTKLIB-EX option `pos1-ionoopt`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PppIonosphere {
    /// The ionosphere-free combination of two frequency slots (RTKLIB-EX value
    /// `dual-freq`).
    IonoFree,
    /// One vertical delay state (m, at L1) for each satellite, with each frequency slot on
    /// its own (`est-stec`). The start of a delay needs the codes of slot 0 and of the second
    /// slot of the combination (slot index 2 with 1 or with 3 and more frequencies, slot 1
    /// for GLONASS and with 2 frequencies), so L1/L2 data needs
    /// [`PppOptions::frequencies`] 2, as in RTKLIB-EX.
    Estimate,
    /// The broadcast model of GPS (`brdc`), the default: each frequency slot on its own,
    /// also with 1 frequency.
    Broadcast,
}

/// How the troposphere delay is treated (RTKLIB-EX option `pos1-tropopt`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PppTroposphere {
    /// The Saastamoinen model with 70 % relative humidity (`saas`), the default.
    Saastamoinen,
    /// The MOPS model (`sbas`), see [`crate::atmos::mops_delay`].
    Mops,
    /// A zenith delay state (`est-ztd`), with the hydrostatic delay of the model and the
    /// mapping functions of Niell.
    EstimateZenith,
    /// As [`PppTroposphere::EstimateZenith`] with two gradient states (`est-ztdgrad`).
    EstimateZenithAndGradient,
}

/// The options of [`Ppp`]. The default values are those of RTKLIB-EX.
///
/// A field with the name of a field of [`RtkOptions`] has its meaning.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PppOptions {
    /// Position mode. Default: kinematic.
    pub mode: PppMode,
    /// Number of frequency slots, 1 to 4. Default: 2.
    pub frequencies: usize,
    /// The systems that are used.
    pub systems: Vec<System>,
    /// Elevation mask (rad).
    pub elevation_mask: f64,
    /// Velocity and acceleration states in the kinematic mode. Default: on.
    pub dynamics: bool,
    /// The ionosphere. Default: [`PppIonosphere::Broadcast`].
    pub ionosphere: PppIonosphere,
    /// The troposphere. Default: [`PppTroposphere::Saastamoinen`].
    pub troposphere: PppTroposphere,
    /// RAIM of the single point position.
    pub raim: bool,
    /// Epochs without a phase of a satellite after which its phase bias starts again.
    pub max_outage: u32,
    /// Limit of the jump of the geometry-free phase (m); `None` or 0 switches the test off.
    pub slip_threshold_gf: Option<f64>,
    /// Limit of a phase residual before the update (m); 0 switches the test off. In the
    /// first round of an epoch the limit is 1000 times larger.
    pub max_innovation_phase: f64,
    /// As [`PppOptions::max_innovation_phase`] for a code residual.
    pub max_innovation_code: f64,
    /// Give the single point position when the PPP step has no result.
    pub output_single: bool,
    /// Ratio of the code error to the phase error, for each frequency slot.
    pub error_ratio: [f64; 4],
    /// Constant part of the phase error (m).
    pub phase_error: f64,
    /// Elevation part of the phase error (m).
    pub phase_error_elevation: f64,
    /// Signal strength at which the signal strength part of the error is smallest (dB-Hz).
    pub snr_max: f64,
    /// Signal strength part of the error (m); 0 switches it off.
    pub snr_error: f64,
    /// Factor of the deviations of the receiver in the error; 0 switches it off.
    pub receiver_error: f64,
    /// Signal strength limits by elevation.
    pub snr_mask: SnrMask,
    /// Whether the mask is used.
    pub snr_mask_rover: bool,
    /// Satellites that are not used.
    pub excluded_satellites: Vec<Satellite>,
    /// Satellites that are used also when their ephemeris says that they are not healthy.
    pub included_satellites: Vec<Satellite>,
    /// Process noise of a phase bias (m per square root of s).
    pub bias_noise: f64,
    /// Process noise of an ionosphere delay (m per square root of s). The ionosphere-free
    /// combination has no ionosphere state and does not read it.
    pub ionosphere_noise: f64,
    /// Process noise of the zenith delay (m per square root of s); the gradients take a
    /// tenth of it.
    pub troposphere_noise: f64,
    /// Process noise of the horizontal acceleration.
    pub acceleration_noise_horizontal: f64,
    /// Process noise of the vertical acceleration.
    pub acceleration_noise_vertical: f64,
    /// Limit of the mean position variance (m^2) below which the time update has the
    /// acceleration term.
    pub position_variance_limit: f64,
    /// Orbits and clocks. [`Ppp::new`] takes [`EphemerisSource::Broadcast`] and
    /// [`EphemerisSource::Precise`]. Precise orbits and clocks come from
    /// [`Navigation::precise`]; with the antennas of the satellites there, the positions are
    /// those of the antenna phase centers.
    pub ephemeris: EphemerisSource,
    /// Antenna of the receiver: its delta and the offsets of its phase centers. Default:
    /// none.
    pub antenna_rover: ReceiverAntenna,
    /// Apply the phase center variation of the receiver antenna.
    pub antenna_variation: bool,
    /// The tides that move the receiver. The residuals take its position with the
    /// displacement of the time of the first observation; the position of the solution
    /// stays that of the mark without tides. Default: none. The Earth orientation values are
    /// those of [`TideOptions::earth_orientation`]. RTKLIB-EX options `pos1-tidecorr` and
    /// `file-eopfile`.
    pub tides: TideOptions,
    /// Ocean tide loading of the station, for [`TideOptions::ocean`]. `None`: no ocean
    /// part.
    pub ocean_loading_rover: Option<OceanLoading>,
    /// Process noise of the position in the static mode (m per square root of s).
    /// Default: 0.
    pub position_noise: f64,
    /// Apply the phase center variation of the satellite antennas of
    /// [`Navigation::precise`]. Their offsets apply to precise orbits also without it.
    /// Default: off.
    pub satellite_variation: bool,
    /// Correct the phases for the wind-up of the satellite antennas
    /// ([`crate::attitude::phase_windup`]). Default: off.
    pub phase_windup: bool,
    /// Start every phase bias again in each epoch (the value `instantaneous` of the
    /// RTKLIB-EX option `pos2-armode`). Default: off.
    pub instantaneous: bool,
    /// Do not use a satellite in the shadow of the Earth when its antenna type, in the
    /// antennas of [`Navigation::precise`], is `BLOCK IIA` or not known: the attitude of
    /// these satellites is not known there. A satellite without an antenna counts as not
    /// known. RTKLIB-EX option `pos1-posopt4`. Default: off.
    pub exclude_eclipsed: bool,
    /// Start every phase bias again at the first observation of a day (GPS time, to
    /// 0.1 s), for products whose clocks jump at the day boundary. RTKLIB-EX option
    /// `pos1-posopt6`. Default: off.
    pub day_boundary_reset: bool,
    /// With [`PppIonosphere::Estimate`]: bias updates without a used phase of slot 0 after
    /// which the delay of a satellite is removed. Default: 120. RTKLIB-EX option
    /// `misc-pppopt`, value `-GAP_RESION`.
    pub ionosphere_gap: u32,
}

impl Default for PppOptions {
    fn default() -> PppOptions {
        let rtk = RtkOptions::default();
        PppOptions {
            mode: PppMode::Kinematic,
            frequencies: rtk.frequencies,
            systems: rtk.systems,
            elevation_mask: rtk.elevation_mask,
            dynamics: rtk.dynamics,
            ionosphere: PppIonosphere::Broadcast,
            troposphere: PppTroposphere::Saastamoinen,
            raim: rtk.raim,
            max_outage: rtk.max_outage,
            slip_threshold_gf: rtk.slip_threshold_gf,
            max_innovation_phase: rtk.max_innovation_phase,
            max_innovation_code: rtk.max_innovation_code,
            output_single: rtk.output_single,
            error_ratio: rtk.error_ratio,
            phase_error: rtk.phase_error,
            phase_error_elevation: rtk.phase_error_elevation,
            snr_max: rtk.snr_max,
            snr_error: rtk.snr_error,
            receiver_error: rtk.receiver_error,
            snr_mask: rtk.snr_mask,
            snr_mask_rover: rtk.snr_mask_rover,
            excluded_satellites: rtk.excluded_satellites,
            included_satellites: rtk.included_satellites,
            bias_noise: rtk.bias_noise,
            ionosphere_noise: rtk.ionosphere_noise,
            troposphere_noise: rtk.troposphere_noise,
            acceleration_noise_horizontal: rtk.acceleration_noise_horizontal,
            acceleration_noise_vertical: rtk.acceleration_noise_vertical,
            position_variance_limit: rtk.position_variance_limit,
            ephemeris: rtk.ephemeris,
            antenna_rover: rtk.antenna_rover,
            antenna_variation: rtk.antenna_variation,
            tides: rtk.tides,
            ocean_loading_rover: rtk.ocean_loading_rover,
            position_noise: 0.0,
            satellite_variation: false,
            phase_windup: false,
            instantaneous: false,
            exclude_eclipsed: false,
            day_boundary_reset: false,
            ionosphere_gap: 120,
        }
    }
}

impl PppOptions {
    /// The options of the single point position of each epoch: the broadcast ionosphere of
    /// GPS and the Saastamoinen model, as in RTKLIB-EX, and the values of these options that
    /// it shares.
    pub fn single_point_options(&self) -> SppOptions {
        SppOptions {
            elevation_mask: self.elevation_mask,
            systems: self.systems.clone(),
            raim: self.raim,
            phase_error: self.phase_error,
            phase_error_elevation: self.phase_error_elevation,
            error_ratio: self.error_ratio[0],
            snr_max: self.snr_max,
            snr_error: self.snr_error,
            snr_mask: self.snr_mask_rover.then(|| self.snr_mask.clone()),
            excluded_satellites: self.excluded_satellites.clone(),
            included_satellites: self.included_satellites.clone(),
            receiver_error: self.receiver_error,
            doppler_error: SppOptions::default().doppler_error,
            ionosphere: SppIonosphere::Broadcast,
            ephemeris: self.ephemeris,
        }
    }

    /// Checks the options; see [`Ppp::new`].
    fn validate(&self) -> Result<(), Error> {
        let non_negative = [
            self.max_innovation_phase,
            self.max_innovation_code,
            self.phase_error,
            self.phase_error_elevation,
            self.snr_error,
            self.receiver_error,
            self.bias_noise,
            self.ionosphere_noise,
            self.troposphere_noise,
            self.acceleration_noise_horizontal,
            self.acceleration_noise_vertical,
            self.position_variance_limit,
            self.position_noise,
        ];
        let numbers_ok = non_negative
            .into_iter()
            .chain(self.error_ratio)
            .chain(self.slip_threshold_gf)
            .all(|v| v.is_finite() && v >= 0.0)
            && antenna_is_valid(&self.antenna_rover)
            && loading_is_valid(self.ocean_loading_rover.as_ref())
            && self.elevation_mask.is_finite()
            && self.snr_max.is_finite();
        let position = match self.mode {
            PppMode::Fixed(position) => Some(position.into_array()),
            _ => None,
        };
        let position_ok = position.is_none_or(|p| p.iter().all(|v| v.is_finite()));
        // what the engine does not have
        let supported = matches!(
            self.ephemeris,
            EphemerisSource::Broadcast | EphemerisSource::Precise
        );
        let frequencies_ok = (1..=MAX_FREQUENCIES).contains(&self.frequencies);
        if !(numbers_ok && position_ok && supported && frequencies_ok) {
            return Err(Error::InvalidOptions);
        }
        // three zeros are a position that is not set
        if position.is_some_and(|p| p.iter().all(|v| *v == 0.0)) {
            return Err(Error::RoverPositionUnknown);
        }
        Ok(())
    }
}

/// What happened in the last call of the engine besides the solution.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum PppEvent {
    /// The position states were set again from the single point position: their mean
    /// variance (m^2) was above the limit.
    PositionReset {
        /// The mean variance (m^2).
        variance: f64,
    },
    /// The loss of lock or half cycle flag of a phase.
    SlipLossOfLock {
        /// The satellite.
        satellite: Satellite,
        /// The frequency slot.
        frequency: usize,
    },
    /// A jump of the geometry-free phase of slot 0 and `frequency`.
    SlipGeometryFree {
        /// The satellite.
        satellite: Satellite,
        /// The second frequency slot.
        frequency: usize,
        /// The change since the last value (m).
        jump: f64,
    },
    /// A jump of the Melbourne-Wubbena combination of slot 0 and `frequency`.
    SlipWideLane {
        /// The satellite.
        satellite: Satellite,
        /// The second frequency slot.
        frequency: usize,
        /// The change since the last value (m).
        jump: f64,
    },
    /// The single point position of the epoch failed.
    PointPositionFailed {
        /// Why.
        error: Error,
    },
    /// A residual above its limit. The satellite stays out for the rest of the epoch.
    OutlierRejected {
        /// The round of the measurement update, from 0.
        round: usize,
        /// The residual is of the states after the measurement update of the round.
        after_update: bool,
        /// The satellite.
        satellite: Satellite,
        /// The frequency slot of the row; 0 with [`PppIonosphere::IonoFree`].
        frequency: usize,
        /// Phase or code.
        kind: ResidualKind,
        /// The residual (m).
        residual: f64,
    },
    /// A round had no residual: no satellite can be used.
    NoValidRows {
        /// The round, from 0.
        round: usize,
    },
    /// The measurement update failed.
    FilterFailed {
        /// The round, from 0.
        round: usize,
        /// Why.
        error: Error,
    },
    /// A satellite in the shadow of the Earth, left out by
    /// [`PppOptions::exclude_eclipsed`].
    Eclipsed {
        /// The satellite.
        satellite: Satellite,
    },
    /// Each of the 8 rounds left an outlier: the epoch has no result.
    IterationLimit,
    /// The epoch gave a value that is not finite: the engine keeps the state of before the
    /// call.
    NotFinite,
    /// The code of the receiver jumped against its phase; all phase biases moved with it.
    PhaseCodeJump {
        /// The frequency slot of the biases.
        frequency: usize,
        /// The number of satellites that the mean is from.
        satellites: usize,
        /// The jump (m).
        jump: f64,
    },
}

/// A state and its variance.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StateValue {
    /// The value.
    pub value: f64,
    /// Its variance.
    pub variance: f64,
}

/// The states of the engine after the last call of [`Ppp::solve`], without the phase biases
/// (see [`Ppp::satellites`]).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct PppStates {
    /// The position (ECEF, m); three zeros before the first time update.
    pub position: [f64; 3],
    /// The velocity (ECEF, m/s), with [`PppOptions::dynamics`] outside the fixed mode.
    pub velocity: Option<[f64; 3]>,
    /// The acceleration (ECEF, m/s^2), as the velocity.
    pub acceleration: Option<[f64; 3]>,
    /// The receiver clocks (m) of GPS (with QZSS and SBAS), GLONASS, Galileo, BeiDou and
    /// NavIC.
    pub clocks: [Option<StateValue>; 5],
    /// The estimated zenith delay of the troposphere (m).
    pub zenith_delay: Option<StateValue>,
    /// The north and east gradients of the troposphere.
    pub gradients: Option<[StateValue; 2]>,
    /// The code delay of the third frequency slot (m).
    pub code_delay: Option<StateValue>,
    /// The vertical ionosphere delays (m, at L1) with [`PppIonosphere::Estimate`], in the
    /// order of [`Satellite`].
    pub ionosphere_delays: Vec<(Satellite, StateValue)>,
}

/// The fields of the solution that the engine keeps between the epochs, as RTKLIB-EX does:
/// the single point position writes some, the PPP step the others, and a later epoch reads
/// what an earlier one left.
#[derive(Clone, Debug, Default, PartialEq)]
struct Kept {
    time: Option<Time>,
    /// Position and velocity (ECEF).
    rr: [f64; 6],
    covariance: [[f64; 3]; 3],
    velocity: Option<Velocity>,
    clock_bias: f64,
    time_offsets: Vec<TimeOffset>,
    satellites: usize,
    raim_excluded: Option<Satellite>,
}

impl Kept {
    fn is_finite(&self) -> bool {
        let velocity = self.velocity.iter().all(|v| {
            v.ecef
                .iter()
                .chain(v.covariance.iter().flatten())
                .all(|x| x.is_finite())
                && v.clock_drift.is_none_or(f64::is_finite)
        });
        self.time.is_none_or(|t| t.frac().is_finite())
            && self
                .rr
                .iter()
                .chain(self.covariance.iter().flatten())
                .all(|v| v.is_finite())
            && self.clock_bias.is_finite()
            && self.time_offsets.iter().all(|t| t.offset.is_finite())
            && velocity
    }

    /// The offset of the clock of a system against GPS (s); 0 where there is none.
    fn offset(&self, system: System) -> f64 {
        self.time_offsets
            .iter()
            .find(|t| t.system == system)
            .map_or(0.0, |t| t.offset)
    }
}

/// The PPP engine of one receiver.
///
/// Make it with [`Ppp::new`] and call [`Ppp::solve`] once for each epoch, in time order or
/// from the last epoch to the first. A clone goes on as the original.
#[derive(Clone, Debug)]
pub struct Ppp {
    options: PppOptions,
    /// The single point position.
    spp: Spp,
    states: States,
    tracks: Tracks,
    kept: Kept,
    /// The time since the last epoch (s).
    tt: f64,
    events: Vec<PppEvent>,
    processed: Option<Time>,
}

impl Ppp {
    /// Makes an engine.
    ///
    /// Gives [`Error::InvalidOptions`] when the number of frequencies is not 1 to 4, a number
    /// is not finite, a noise, ratio, factor, limit or threshold is below 0, the fixed
    /// position is not finite, the ocean loading has a value that is not finite, or a
    /// receiver antenna has a value that is not finite or a slot that does not exist. It gives
    /// the same error when an option asks for what the engine does not have: orbits with
    /// corrections ([`EphemerisSource::CorrectedAntenna`],
    /// [`EphemerisSource::CorrectedMass`]). Gives [`Error::RoverPositionUnknown`] when the
    /// fixed position is three zeros.
    pub fn new(options: PppOptions) -> Result<Ppp, Error> {
        options.validate()?;
        let spp = Spp::new(options.single_point_options());
        Ok(Ppp {
            options,
            spp,
            states: States::new(),
            tracks: Tracks::default(),
            kept: Kept::default(),
            tt: 0.0,
            events: Vec::new(),
            processed: None,
        })
    }

    /// The options of the engine, as given to [`Ppp::new`].
    pub fn options(&self) -> &PppOptions {
        &self.options
    }

    /// The time of the last call that ran the PPP step: that of its solution.
    pub fn processed_time(&self) -> Option<Time> {
        self.processed
    }

    /// What happened in the last call of [`Ppp::solve`].
    pub fn events(&self) -> &[PppEvent] {
        &self.events
    }

    /// Takes one epoch of the receiver and gives its solution.
    ///
    /// The status is [`SolutionStatus::Ppp`]; when the PPP step has no result and
    /// [`PppOptions::output_single`] is set, the single point solution with
    /// [`SolutionStatus::Single`]. An error means that the epoch has no solution:
    /// [`Error::NoObservations`] for an epoch without a record of the systems (no state
    /// changes), [`Error::NotFinite`] for a value that is not finite (no state changes),
    /// [`Error::TooFewSatellites`] when fewer than 4 satellites are used,
    /// [`Error::NotConverged`] when each round leaves an outlier, the error of the
    /// measurement update, or the error of the single point position. After those the
    /// states keep their time update.
    pub fn solve(&mut self, rover: &ObsEpoch, nav: &Navigation) -> Result<Solution, Error> {
        self.events.clear();
        self.processed = None;
        let options = &self.options;
        let rover = prepare(rover, &options.systems, &options.excluded_satellites);
        if rover.satellites.is_empty() {
            return Err(Error::NoObservations);
        }
        let records = records(&rover, Receiver::Rover);
        if !records.iter().all(ObsRecord::is_finite) {
            self.events.push(PppEvent::NotFinite);
            return Err(Error::NotFinite);
        }
        let start = self.clone();
        let result = self.epoch(&rover, &records, nav);
        let finite = self.states.is_finite()
            && self.tracks.is_finite()
            && self.kept.is_finite()
            && self.tt.is_finite();
        if !finite {
            *self = start;
            self.events.clear();
            self.events.push(PppEvent::NotFinite);
            return Err(Error::NotFinite);
        }
        result
    }

    /// The steps of one epoch.
    fn epoch(
        &mut self,
        rover: &ObsEpoch,
        records: &[ObsRecord],
        nav: &Navigation,
    ) -> Result<Solution, Error> {
        let previous = self.kept.time;
        let point = self.single_point(rover, records, nav);
        if let Err(error) = &point {
            self.events.push(PppEvent::PointPositionFailed {
                error: error.clone(),
            });
            if !self.options.dynamics {
                return Err(error.clone());
            }
        }
        self.processed = self.kept.time;
        if let (Some(previous), Some(time)) = (previous, self.kept.time) {
            self.tt = time - previous;
        }
        let mut status =
            (point.is_ok() && self.options.output_single).then_some(SolutionStatus::Single);
        let mut failure = point.err();
        self.time_update(rover, records, nav);
        match self.measurement_update(rover, records, nav) {
            Ok(()) => {
                let used = self.store_result(records);
                status = (used >= MIN_SATELLITES).then_some(SolutionStatus::Ppp);
                if status.is_none() {
                    failure = Some(Error::TooFewSatellites { used });
                }
            }
            Err(error) => failure = Some(error),
        }
        let kept = &self.kept;
        match (status, kept.time) {
            (Some(status), Some(time)) => Ok(Solution {
                time,
                position: EcefPosition::from_raw([kept.rr[0], kept.rr[1], kept.rr[2]]),
                covariance: kept.covariance,
                clock_bias: kept.clock_bias,
                time_offsets: kept.time_offsets.clone(),
                status,
                satellites: kept.satellites,
                age: None,
                ratio: None,
                raim_excluded: kept.raim_excluded,
                velocity: kept.velocity,
            }),
            _ => Err(failure.unwrap_or(Error::NoObservations)),
        }
    }

    /// The single point position, and its writes into the kept solution and the tracks.
    fn single_point(
        &mut self,
        rover: &ObsEpoch,
        records: &[ObsRecord],
        nav: &Navigation,
    ) -> Result<(), Error> {
        let kept = &mut self.kept;
        let start = [kept.rr[0], kept.rr[1], kept.rr[2]];
        let result = self.spp.solve_for_rtk(start, rover, nav);
        kept.time = Some(result.time);
        kept.raim_excluded = None;
        if let Some(estimate) = &result.estimate {
            // the position at convergence, also when the validation rejects it
            let [x, y, z] = estimate.position.into_array();
            kept.rr = [x, y, z, 0.0, 0.0, 0.0];
            kept.covariance = estimate.covariance;
            kept.clock_bias = estimate.clock_bias;
            kept.time_offsets = estimate.time_offsets.clone();
            kept.satellites = estimate.satellites;
            kept.velocity = None;
        }
        self.tracks.start_epoch();
        for record in records {
            let track = self.tracks.track_mut(record.satellite);
            track.snr = record.snr.map(|snr| snr.unwrap_or(0.0));
        }
        for record in &result.records {
            let track = self.tracks.track_mut(record.satellite);
            track.azel = record.azel.map(|(azimuth, elevation)| [azimuth, elevation]);
            if record.used {
                track.spp_valid = true;
                track.code_residual[0] = nonzero(record.residual);
            }
        }
        let single = result.result?;
        kept.raim_excluded = single.raim_excluded;
        if let Some(velocity) = single.velocity {
            kept.rr[3..].copy_from_slice(&velocity.ecef);
            kept.velocity = Some(velocity);
        }
        Ok(())
    }

    /// The time update of all states, with the slip tests.
    fn time_update(&mut self, rover: &ObsEpoch, records: &[ObsRecord], nav: &Navigation) {
        let Ppp {
            options,
            states,
            tracks,
            kept,
            tt,
            events,
            ..
        } = self;
        update_position(states, options, *tt, &kept.rr, events);
        let systems = [
            System::Glonass,
            System::Galileo,
            System::BeiDou,
            System::Navic,
        ];
        let offsets = systems.map(|s| kept.offset(s));
        update_clocks(states, kept.clock_bias, offsets);
        if matches!(
            options.troposphere,
            PppTroposphere::EstimateZenith | PppTroposphere::EstimateZenithAndGradient
        ) {
            let time = kept.time.unwrap_or(rover.time);
            let place = [kept.rr[0], kept.rr[1], kept.rr[2]];
            update_troposphere(states, options, *tt, time, place);
        }
        if options.ionosphere == PppIonosphere::Estimate {
            let place = [kept.rr[0], kept.rr[1], kept.rr[2]];
            update_ionosphere(states, tracks, records, options, place, nav, *tt);
        }
        update_code_delay(states, options);
        update_biases(states, tracks, records, options, nav, *tt, events);
    }

    /// Up to [`ROUNDS`] rounds of residuals, measurement update and outlier test. The new
    /// states are stored only when a round ends without an outlier.
    fn measurement_update(
        &mut self,
        rover: &ObsEpoch,
        records: &[ObsRecord],
        nav: &Navigation,
    ) -> Result<(), Error> {
        // the records of the ephemeris are those of the time of the first observation
        let mut satellites = satellite_states(rover, rover.time, nav, self.options.ephemeris);
        if self.options.exclude_eclipsed {
            exclude_eclipsed(rover.time, records, &mut satellites, nav, &mut self.events);
        }
        // the tides of the predicted position, the same for all rounds
        let tide = self.options.tides.displacement(
            rover.time,
            EcefPosition::from_raw(position(&self.states)),
            self.options.ocean_loading_rover.as_ref(),
        );
        let data = EpochData {
            tide: tide.into_array(),
            time: self.kept.time.unwrap_or(rover.time),
            records,
            satellites: &satellites,
            options: &self.options,
            nav,
        };
        let mut excluded = alloc::vec![false; records.len()];
        for round in 0..ROUNDS {
            let predicted = residuals(
                &data,
                Pass::Predicted(round),
                &self.states,
                &mut self.tracks,
                &mut excluded,
                &mut self.events,
            );
            let m = predicted.rows.len();
            if m == 0 {
                self.events.push(PppEvent::NoValidRows { round });
                return Err(Error::TooFewSatellites { used: 0 });
            }
            let mut r = alloc::vec![0.0; m * m];
            for (i, variance) in predicted.variances.iter().enumerate() {
                r[i + i * m] = *variance;
            }
            let mut trial = self.states.clone();
            if let Err(error) = filter::update(&mut trial, &predicted.rows, &r) {
                self.events.push(PppEvent::FilterFailed {
                    round,
                    error: error.clone(),
                });
                return Err(error);
            }
            let updated = residuals(
                &data,
                Pass::Updated(round),
                &trial,
                &mut self.tracks,
                &mut excluded,
                &mut self.events,
            );
            if updated.accepted {
                self.states = trial;
                return Ok(());
            }
        }
        self.events.push(PppEvent::IterationLimit);
        Err(Error::NotConverged)
    }

    /// Writes the states of a round that was accepted into the kept solution and counts the
    /// satellites whose phase was used.
    fn store_result(&mut self, records: &[ObsRecord]) -> usize {
        let Ppp {
            options,
            states,
            tracks,
            kept,
            ..
        } = self;
        let mut used = 0;
        for record in records {
            let track = tracks.track_mut(record.satellite);
            for f in 0..options.frequencies {
                if track.valid[f] {
                    track.lock[f] = track.lock[f].wrapping_add(1);
                    track.outage[f] = 0;
                }
            }
            used += usize::from(track.valid[0]);
        }
        kept.satellites = used;
        kept.rr[..3].copy_from_slice(&position(states));
        kept.covariance = block(states, 0);
        if options.dynamics {
            for (i, value) in kept.rr.iter_mut().enumerate().skip(3) {
                *value = states.value(StateKey::Position(i));
            }
            kept.velocity = states.contains(StateKey::Position(3)).then(|| Velocity {
                ecef: [kept.rr[3], kept.rr[4], kept.rr[5]],
                covariance: block(states, 3),
                clock_drift: None,
            });
        }
        let clock = |i| states.value(StateKey::Clock(i));
        kept.clock_bias = clock(0) / CLIGHT;
        let filtered = [System::Glonass, System::Galileo, System::BeiDou];
        let mut offsets: Vec<TimeOffset> = filtered
            .into_iter()
            .filter(|system| options.systems.contains(system))
            .map(|system| TimeOffset {
                system,
                offset: (clock(clock_index(system)) - clock(0)) / CLIGHT,
            })
            .collect();
        // RTKLIB-EX keeps those of NavIC and QZSS of the single point position
        offsets.extend(
            kept.time_offsets
                .iter()
                .filter(|t| !filtered.contains(&t.system)),
        );
        kept.time_offsets = offsets;
        for (_, track) in tracks.iter_mut() {
            for (count, slip) in track.slip_count.iter_mut().zip(track.slip) {
                *count = count.wrapping_add(u32::from(slip));
            }
        }
        used
    }

    /// The states after the last call of [`Ppp::solve`].
    pub fn states(&self) -> PppStates {
        let states = &self.states;
        let held = |key| {
            states.contains(key).then(|| StateValue {
                value: states.value(key),
                variance: states.variance(key),
            })
        };
        let vector = |first: usize| {
            states
                .contains(StateKey::Position(first))
                .then(|| [0, 1, 2].map(|i| states.value(StateKey::Position(first + i))))
        };
        PppStates {
            position: position(states),
            velocity: vector(3),
            acceleration: vector(6),
            clocks: array::from_fn(|i| held(StateKey::Clock(i))),
            zenith_delay: held(troposphere_key(0)),
            gradients: held(troposphere_key(1))
                .zip(held(troposphere_key(2)))
                .map(|(north, east)| [north, east]),
            code_delay: held(StateKey::CodeDelay),
            ionosphere_delays: self
                .tracks
                .iter()
                .filter_map(|(&satellite, _)| {
                    let delay = held(StateKey::Ionosphere(satellite))?;
                    Some((satellite, delay))
                })
                .collect(),
        }
    }

    /// The satellites that the engine has seen, in the order of [`Satellite`], with the
    /// values of the last call of [`Ppp::solve`].
    ///
    /// Each has one entry for each frequency of [`PppOptions::frequencies`]. With
    /// [`PppIonosphere::IonoFree`] the residuals, the use, the lock count, the outage count
    /// and the phase bias (m) are those of the combination and stand in the first entry. The
    /// rejected residuals are counted as in RTKLIB-EX (see
    /// [`PppEvent::OutlierRejected`]): a code residual after the update counts in the second
    /// entry. The residuals of the entries after the first keep their last value, as in
    /// RTKLIB-EX. The azimuth and elevation are those of the single point position.
    pub fn satellites(&self) -> Vec<SatelliteStatus> {
        self.tracks
            .iter()
            .map(|(&satellite, track)| {
                let frequencies = (0..self.options.frequencies)
                    .map(|f| {
                        let bias = StateKey::Bias(f, satellite);
                        FrequencyStatus {
                            code_residual: track.code_residual[f],
                            phase_residual: track.phase_residual[f],
                            valid: track.valid[f],
                            snr_rover: nonzero(f64::from(track.snr[f])),
                            slip: u8::from(track.slip[f]),
                            lock: track.lock[f],
                            channel_bias: None,
                            ambiguity: AmbiguityUse::NotUsed,
                            outage: track.outage[f],
                            slip_count: track.slip_count[f],
                            reject_count: track.reject_count[f],
                            bias: nonzero(self.states.value(bias)),
                            bias_variance: nonzero(self.states.variance(bias)),
                        }
                    })
                    .collect();
                SatelliteStatus {
                    satellite,
                    spp_valid: track.spp_valid,
                    azimuth: track.azel.map(|azel| azel[0]),
                    elevation: track.azel.map(|azel| azel[1]),
                    frequencies,
                    ionosphere: nonzero(self.states.value(StateKey::Ionosphere(satellite))),
                    fixed_ionosphere: None,
                }
            })
            .collect()
    }
}

/// The covariance of the three position states from `first`: the variances and, on both
/// sides, the elements (1,0), (2,1) and (2,0) of the block, as RTKLIB-EX gives them.
fn block(states: &States, first: usize) -> [[f64; 3]; 3] {
    let p = |a, b| states.covariance(StateKey::Position(first + a), StateKey::Position(first + b));
    let (xy, yz, zx) = (p(1, 0), p(2, 1), p(2, 0));
    [[p(0, 0), xy, zx], [xy, p(1, 1), yz], [zx, yz, p(2, 2)]]
}

mod corrections;
mod ionosphere;
mod residuals;
mod slip;
mod track;
mod update;

#[cfg(test)]
mod ionosphere_tests;
#[cfg(test)]
mod tests;
