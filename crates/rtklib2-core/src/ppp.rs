// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Precise point positioning (PPP) with one receiver: float solutions.
//!
//! [`Ppp`] takes the observations of one receiver and navigation data and gives a position
//! from the pseudoranges and the carrier phases, as the PPP modes of RTKLIB-EX do. The
//! position can move ([`PppMode::Kinematic`]), stand ([`PppMode::Static`]) or be given
//! ([`PppMode::Fixed`]). The engine takes the ionosphere-free combination of two frequency
//! slots, broadcast orbits and clocks, and the troposphere models and estimates of
//! [`PppTroposphere`]. The phase ambiguities stay float: RTKLIB-EX does not fix them
//! either. With broadcast orbits and clocks the position is good to about a metre.
//!
//! In this version the engine is made and its options are checked; it does not yet solve.

use crate::antenna::ReceiverAntenna;
use crate::coord::EcefPosition;
use crate::ephemeris::EphemerisSource;
use crate::error::Error;
use crate::rtk::ResidualKind;
use crate::rtk::RtkOptions;
use crate::rtk::state::MAX_FREQUENCIES;
use crate::sat::{Satellite, System};
use crate::spp::{SnrMask, SppIonosphere, SppOptions};
use crate::tides::{OceanLoading, TideOptions};
use alloc::vec::Vec;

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
    /// One vertical delay state for each satellite (`est-stec`). [`Ppp::new`] refuses it.
    Estimate,
    /// The broadcast model (`brdc`), the default. [`Ppp::new`] refuses it.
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
    /// Orbits and clocks. [`Ppp::new`] takes [`EphemerisSource::Broadcast`] only.
    pub ephemeris: EphemerisSource,
    /// Antenna of the receiver. [`Ppp::new`] takes the default (none) only.
    pub antenna_rover: ReceiverAntenna,
    /// Antenna phase center variation. [`Ppp::new`] takes `false` only.
    pub antenna_variation: bool,
    /// Tides. [`Ppp::new`] takes no tide only.
    pub tides: TideOptions,
    /// Ocean loading of the station. [`Ppp::new`] takes `None` only.
    pub ocean_loading_rover: Option<OceanLoading>,
    /// Process noise of the position in the static mode (m per square root of s).
    /// Default: 0.
    pub position_noise: f64,
    /// Start every phase bias again in each epoch (the value `instantaneous` of the
    /// RTKLIB-EX option `pos2-armode`). Default: off.
    pub instantaneous: bool,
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
            instantaneous: false,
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
            && self.elevation_mask.is_finite()
            && self.snr_max.is_finite();
        let position = match self.mode {
            PppMode::Fixed(position) => Some(position.into_array()),
            _ => None,
        };
        let position_ok = position.is_none_or(|p| p.iter().all(|v| v.is_finite()));
        // what the engine does not have
        let supported = self.ionosphere == PppIonosphere::IonoFree
            && self.ephemeris == EphemerisSource::Broadcast
            && self.antenna_rover == ReceiverAntenna::default()
            && !self.antenna_variation
            && !(self.tides.solid || self.tides.ocean || self.tides.pole)
            && self.ocean_loading_rover.is_none();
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
    /// Each of the 8 rounds left an outlier: the epoch has no result.
    IterationLimit,
    /// The epoch gave a value that is not finite: the engine keeps the state of before the
    /// call.
    NotFinite,
    /// The code of the receiver jumped against its phase; all phase biases moved with it.
    PhaseCodeJump {
        /// The number of satellites that the mean is from.
        satellites: usize,
        /// The jump (m).
        jump: f64,
    },
}

/// The PPP engine of one receiver.
///
/// Make it with [`Ppp::new`].
#[derive(Clone, Debug)]
pub struct Ppp {
    options: PppOptions,
}

impl Ppp {
    /// Makes an engine.
    ///
    /// Gives [`Error::InvalidOptions`] when the number of frequencies is not 1 to 4, a number
    /// is not finite, a noise, ratio, factor, limit or threshold is below 0, the fixed
    /// position is not finite, or an option asks for what the engine does not have: an
    /// ionosphere other than [`PppIonosphere::IonoFree`], orbits other than
    /// [`EphemerisSource::Broadcast`], a receiver antenna, its variation, a tide or ocean
    /// loading. Gives [`Error::RoverPositionUnknown`] when the fixed position is three zeros.
    pub fn new(options: PppOptions) -> Result<Ppp, Error> {
        options.validate()?;
        Ok(Ppp { options })
    }

    /// The options of the engine, as given to [`Ppp::new`].
    pub fn options(&self) -> &PppOptions {
        &self.options
    }
}

mod residuals;
mod slip;
mod track;
mod update;

#[cfg(test)]
mod tests;
