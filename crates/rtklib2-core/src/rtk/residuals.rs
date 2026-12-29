// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The residuals of the RTK engine: the zero-difference residuals of one receiver, the
//! satellites that rover and base have in common, the double differences with their
//! variances, and the covariance of the double differences. They serve the float
//! solution with the model or the estimated troposphere, and with or without the estimated
//! ionosphere, or with the ionosphere-free combination (variance factor: known difference
//! KD-RK11 of the module documentation of `rtklib2_core::rtk`; and the bias term of the
//! double differences).
//!
//! The baseline length constraint is a row and a group of its own after the double
//! differences: see [`double_differences`]. Each range gets the antenna correction of its
//! receiver ([`RtkOptions::antenna_rover`], [`RtkOptions::antenna_base`]), and the position
//! of each receiver is moved by the tides of [`RtkOptions::tides`]. The satellites excluded
//! by the options are dropped by the caller before the records come here.
//!
//! # Look angles
//!
//! * A record without a satellite state, or whose satellite is at the receiver, has no
//!   [`Look`] and no residual.
//! * A satellite without look angles has the elevation 0.0 in [`common_satellites`].

use super::atmosphere::{
    TroposphereFactors, add_ionosphere_terms, add_troposphere_terms, ionosphere_factors,
    troposphere_factors,
};
use super::filter::Measurement;
use super::slip::{
    IonoFreeCombination, LLI_HALFC, LLI_SLIP, bias_start_variance, slot_flag, slot_frequency,
    state_frequencies, track_for,
};
use super::state::{MAX_FREQUENCIES, ObsRecord, StateKey, States, Tracks};
use super::update::{MIN_POSITION_NORM, baseline_length, baseline_vector};
use super::{
    BaselineResidual, DoubleDifference, DoubleDifferencePass, GlonassAmbiguity, Receiver,
    ResidualKind, RtkEvent, RtkIonosphere, RtkMode, RtkOptions,
};
use crate::atmos::{niell_mapping, saastamoinen_delay};
use crate::consts::{CLIGHT, DFRQ1_GLO, DFRQ2_GLO};
use crate::coord::{EcefPosition, Geodetic, ecef_to_geodetic, norm};
use crate::ephemeris::{Navigation, SatState};
use crate::error::Error;
use crate::geometry::{azimuth_elevation, geometric_distance};
use crate::math;
use crate::sat::{Satellite, System};
use crate::spp::{error_factor, is_excluded, snr_power_term};
use crate::tides::{OceanLoading, TideOptions};
use crate::time::Time;
use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::PI;

/// Degrees to radians.
const D2R: f64 = PI / 180.0;
/// The elevation of the zenith (rad), for the hydrostatic delay.
const ZENITH_ELEVATION: f64 = 90.0 * D2R;
/// The humidity for the hydrostatic delay.
const DRY_HUMIDITY: f64 = 0.0;
/// The frequency that is written for the ionosphere-free combination. RTKLIB-EX value.
const IONO_FREE_FREQUENCY: f64 = 1.0;
/// The variance factor of a satellite without the ionosphere-free combination (not read).
const UNIT_VARIANCE_FACTOR: f64 = 1.0;
/// The coefficient of a phase bias in m.
const IONO_FREE_BIAS_COEFFICIENT: f64 = 1.0;
/// Number of system groups of the double differences: GPS with SBAS, GLONASS, Galileo,
/// BeiDou, QZSS, NavIC.
const SYSTEM_GROUPS: usize = 6;
/// The frequencies of GLONASS that have a bias for each channel: the first two. A third one
/// has one carrier for all satellites.
pub(super) const GLONASS_BIAS_FREQUENCIES: usize = 2;
/// Factor of the phase standard deviation in the receiver error term: the deviation in
/// cycles is used as this much of a value of the code unit. RTKLIB-EX value.
const PHASE_DEVIATION_FACTOR: f64 = 0.2;
/// Variance (m^2) added for a half-cycle flag. RTKLIB-EX value.
const HALF_CYCLE_VARIANCE: f64 = 0.01;
/// Factor of the outlier limit when a phase bias was just set. RTKLIB-EX value.
const NEW_BIAS_LIMIT_FACTOR: f64 = 10.0;
/// Factor of the outlier limit otherwise.
const NORMAL_LIMIT_FACTOR: f64 = 1.0;
/// Variance factor of a difference of two receivers.
const DIFFERENCE_FACTOR: f64 = 2.0;
/// Baseline length unit of the baseline term (m); the start and noise terms of the
/// ionosphere state use the same unit. RTKLIB-EX value.
pub(super) const BASELINE_UNIT: f64 = 1e4;

/// The look angles of a satellite from a receiver.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    /// The unit vector from the receiver to the satellite (ECEF).
    pub(crate) unit: [f64; 3],
    /// The azimuth (rad).
    pub(crate) azimuth: f64,
    /// The elevation (rad).
    pub(crate) elevation: f64,
}

/// The zero-difference result of one observation record. A residual that is exactly 0.0 is
/// `None`: it counts as missing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ZeroDifference {
    /// The look angles (also for a record below the mask); `None` when the record is skipped
    /// before they are made (no satellite state, distance not above 0).
    pub(crate) look: Option<Look>,
    /// The phase residual of each slot (m).
    pub(crate) phase: [Option<f64>; MAX_FREQUENCIES],
    /// The code residual of each slot (m).
    pub(crate) code: [Option<f64>; MAX_FREQUENCIES],
    /// The carrier frequency of each slot (Hz); `None` is 0.0. With the ionosphere-free
    /// combination only slot 0 can have a value, 1.0, and the residuals of slot 0 are the
    /// combined ones.
    pub(crate) frequency: [Option<f64>; MAX_FREQUENCIES],
}

impl ZeroDifference {
    /// The residual of a slot: code or phase. `None` for a slot that does not exist.
    fn residual(&self, code: bool, slot: usize) -> Option<f64> {
        let list = if code { &self.code } else { &self.phase };
        list.get(slot).copied().flatten()
    }
}

/// A residual that is exactly 0.0 is missing.
pub(crate) fn nonzero(value: f64) -> Option<f64> {
    (value != 0.0).then_some(value)
}

/// The zero-difference residuals of the records of one receiver.
///
/// With [`RtkIonosphere::IonoFree`] a record gets one combined phase residual and one combined
/// code residual in slot 0, from slot 0 and the second slot of the combination: see
/// [`IonoFreeCombination`]. A record with no carrier frequency in one of the two slots gets
/// no residual and no `frequency`; a phase or a pseudorange of one of the two slots that is
/// missing or 0.0 leaves that residual out, and `frequency[0]` is 1.0. The antenna term
/// `dant` of a slot is that of
/// [`ReceiverAntenna::range_corrections`](crate::antenna::ReceiverAntenna::range_corrections)
/// for the antenna of `receiver`; the combined residuals take the combination of the two
/// slot values.
///
/// `states[i]` is the satellite state of `records[i]` (`None` when the satellite has none);
/// `position` is the receiver position (ECEF, m) of the mark. With a tide of
/// [`RtkOptions::tides`] on, everything below takes the position plus the displacement of
/// [`TideOptions::displacement`] at the time of the first record, with the ocean loading of
/// `receiver`; the test of the norm takes the position itself. `receiver` names the receiver in the
/// error. `nav` gives the GLONASS channel for the carrier frequency.
///
/// Gives [`Error::RoverPositionUnknown`] or [`Error::BasePositionUnknown`] when the norm of
/// `position` is not above half the earth radius. For each record, the function skips in this
/// order, and the record keeps no residual: no state or the geometric distance is not above 0
/// (no look angles either); the elevation is below the mask (look angles are set); the
/// satellite is excluded ([`is_excluded`], look angles are set), unless it is in
/// [`RtkOptions::included_satellites`]. The range is
/// `distance - CLIGHT*clock_bias + mapfh*zhd` with the Saastamoinen delay of the zenith and
/// the dry Niell mapping. Without the ionosphere-free combination, for each slot below
/// `frequencies` with a carrier frequency, the phase residual is `L*CLIGHT/freq-r-dant` and
/// the code residual `P-r-dant`, with the operations in this order.
///
/// With the switch of `receiver` on ([`RtkOptions::snr_mask`]), a slot whose signal strength
/// is below the level of the elevation gets no residual, and keeps its frequency. With the
/// ionosphere-free combination a masked slot 0 or second slot leaves the record without
/// residual and frequency. A record without signal strength counts as 0.0.
///
/// The system test is not made here: the caller drops the records of systems that are not
/// used and of excluded satellites before it calls this function, as `rnx2rtkp` does; the
/// engine does it. The test of [`is_excluded`] here is the health and variance test only.
pub(crate) fn zero_difference(
    receiver: Receiver,
    records: &[ObsRecord],
    states: &[Option<SatState>],
    position: &EcefPosition,
    options: &RtkOptions,
    nav: &Navigation,
) -> Result<Vec<ZeroDifference>, Error> {
    if norm(position.as_array()) <= MIN_POSITION_NORM {
        return Err(match receiver {
            Receiver::Rover => Error::RoverPositionUnknown,
            Receiver::Base => Error::BasePositionUnknown,
        });
    }
    let position = &moved_by_tides(records, position, &options.tides, {
        match receiver {
            Receiver::Rover => options.ocean_loading_rover.as_ref(),
            Receiver::Base => options.ocean_loading_base.as_ref(),
        }
    });
    let geodetic = ecef_to_geodetic(position);
    // The value is the same for each satellite.
    let zhd = saastamoinen_delay(&geodetic, ZENITH_ELEVATION, DRY_HUMIDITY);
    let states = states.iter().copied().chain(core::iter::repeat(None));
    Ok(records
        .iter()
        .zip(states)
        .map(|(record, state)| {
            let site = Site {
                receiver,
                position,
                geodetic: &geodetic,
                zhd,
            };
            record_difference(record, state.as_ref(), &site, options, nav)
        })
        .collect())
}

/// The position of the receiver with the tides of the time of its first record, or the
/// position of the mark when no tide is on or there is no record.
fn moved_by_tides(
    records: &[ObsRecord],
    position: &EcefPosition,
    tides: &TideOptions,
    loading: Option<&OceanLoading>,
) -> EcefPosition {
    let on = tides.solid || tides.ocean || tides.pole;
    let (true, Some(first)) = (on, records.first()) else {
        return *position;
    };
    let mut moved = position.into_array();
    let displacement = tides.displacement(first.time, *position, loading);
    for (value, add) in moved.iter_mut().zip(displacement.into_array()) {
        *value += add;
    }
    EcefPosition::from_raw(moved)
}

/// What the residual computation knows about the receiver.
struct Site<'a> {
    receiver: Receiver,
    position: &'a EcefPosition,
    geodetic: &'a Geodetic,
    zhd: f64,
}

/// Whether the SNR mask removes the slot `slot` of a record of `receiver`.
fn masked(
    options: &RtkOptions,
    receiver: Receiver,
    record: &ObsRecord,
    slot: usize,
    elevation: f64,
) -> bool {
    let on = match receiver {
        Receiver::Rover => options.snr_mask_rover,
        Receiver::Base => options.snr_mask_base,
    };
    let snr = record.snr[slot].map_or(0.0, f64::from);
    on && options.snr_mask.rejects(slot, elevation, snr)
}

/// The residuals of one record.
fn record_difference(
    record: &ObsRecord,
    state: Option<&SatState>,
    site: &Site,
    options: &RtkOptions,
    nav: &Navigation,
) -> ZeroDifference {
    let mut out = ZeroDifference::default();
    let Some(state) = state else { return out };
    let Some((distance, unit)) = geometric_distance(&state.position, site.position) else {
        return out;
    };
    if distance <= 0.0 {
        return out;
    }
    let (azimuth, elevation) = azimuth_elevation(site.geodetic, &unit);
    out.look = Some(Look {
        unit: unit.into_array(),
        azimuth,
        elevation,
    });
    if elevation < options.elevation_mask {
        return out;
    }
    // an included satellite skips the health and variance tests
    if !options.included_satellites.contains(&record.satellite)
        && is_excluded(record.satellite.system(), state)
    {
        return out;
    }
    let mut r = distance;
    r += -CLIGHT * state.clock_bias;
    let (mapfh, _) = niell_mapping(record.time, site.geodetic, elevation);
    r += mapfh * site.zhd;
    let antenna = match site.receiver {
        Receiver::Rover => &options.antenna_rover,
        Receiver::Base => &options.antenna_base,
    };
    let dant = antenna.range_corrections(azimuth, elevation, options.antenna_variation);
    if options.ionosphere == RtkIonosphere::IonoFree {
        // One combined phase and code residual in slot 0.
        let Some(combination) = IonoFreeCombination::for_record(record, options, nav) else {
            return out;
        };
        let slot = combination.slot();
        if [0, slot]
            .into_iter()
            .any(|slot| masked(options, site.receiver, record, slot, elevation))
        {
            return out;
        }
        let dant_if = combination.combine(dant[0], dant[slot]);
        // Both values of the two slots, not 0.0.
        let both = |values: &[Option<f64>; MAX_FREQUENCIES]| match (values[0], values[slot]) {
            (Some(a), Some(b)) if a != 0.0 && b != 0.0 => Some((a, b)),
            _ => None,
        };
        if let Some((l0, l2)) = both(&record.phase) {
            out.phase[0] = nonzero(combination.combine_cycles(l0, l2) - r - dant_if);
        }
        if let Some((p0, p2)) = both(&record.pseudorange) {
            out.code[0] = nonzero(combination.combine(p0, p2) - r - dant_if);
        }
        out.frequency[0] = Some(IONO_FREE_FREQUENCY);
        return out;
    }
    let slots = state_frequencies(options);
    let values = record.phase.iter().zip(&record.pseudorange);
    for (slot, (phase, pseudorange)) in values.enumerate().take(slots) {
        let Some(frequency) = slot_frequency(record, slot, nav) else {
            continue;
        };
        out.frequency[slot] = Some(frequency);
        if masked(options, site.receiver, record, slot, elevation) {
            continue;
        }
        if let Some(l) = phase.filter(|l| *l != 0.0) {
            // Order of the operations: L*CLIGHT/freq-r-dant
            out.phase[slot] = nonzero(l * CLIGHT / frequency - r - dant[slot]);
        }
        if let Some(p) = pseudorange.filter(|p| *p != 0.0) {
            out.code[slot] = nonzero(p - r - dant[slot]);
        }
    }
    out
}

/// The satellites that the rover and the base have in common, as pairs of the index of the
/// rover record and of the base record.
///
/// Both lists are sorted by satellite number. A satellite is common when the elevation at the
/// base is not below the mask. `base_differences` is the result of [`zero_difference`] for
/// the base records; a record without look angles has the elevation 0.0.
pub(crate) fn common_satellites(
    rover: &[ObsRecord],
    base: &[ObsRecord],
    base_differences: &[ZeroDifference],
    elevation_mask: f64,
) -> Vec<(usize, usize)> {
    let (mut i, mut j) = (0, 0);
    let mut pairs = Vec::new();
    while let (Some(u), Some(r)) = (rover.get(i), base.get(j)) {
        if u.satellite < r.satellite {
            i += 1;
        } else if u.satellite > r.satellite {
            j += 1;
        } else {
            let elevation = base_differences
                .get(j)
                .and_then(|d| d.look)
                .map_or(0.0, |look| look.elevation);
            if elevation >= elevation_mask {
                pairs.push((i, j));
            }
            i += 1;
            j += 1;
        }
    }
    pairs
}

/// The group of a system in the loop of the double differences. GPS and SBAS share the
/// group 0.
pub(super) fn system_group(system: System) -> usize {
    match system {
        System::Gps | System::Sbas => 0,
        System::Glonass => 1,
        System::Galileo => 2,
        System::BeiDou => 3,
        System::Qzss => 4,
        System::Navic => 5,
    }
}

/// The inputs of [`measurement_variance`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct VarianceTerms {
    /// The system of the satellite.
    pub(crate) system: System,
    /// The elevation at the rover (rad).
    pub(crate) elevation: f64,
    /// The SNR at the rover (dB-Hz), a 32-bit value.
    pub(crate) snr_rover: f32,
    /// The SNR at the base (dB-Hz), a 32-bit value.
    pub(crate) snr_base: f32,
    /// The standard deviation of this measurement in the record of the rover, a 32-bit
    /// value: of the pseudorange (m) for code, of the phase (cycles) else; 0.0 is none.
    pub(crate) rover_std: f32,
    /// The baseline length (m).
    pub(crate) baseline: f64,
    /// The time difference of base and rover (s).
    pub(crate) dt: f64,
    /// The frequency index; below 4.
    pub(crate) frequency: usize,
    /// A code measurement, else a phase one.
    pub(crate) code: bool,
    /// With [`RtkIonosphere::IonoFree`], `C1*C1+C2*C2` of the two frequencies of the
    /// satellite ([`IonoFreeCombination::variance_factor`]); not read without it.
    pub(crate) iono_free_factor: f64,
}

/// The variance of the single difference (rover minus base) of one satellite and one
/// measurement (m^2): the factor 2.0 and the two SNR terms (rover and base) count both
/// receivers. With [`RtkOptions::receiver_error`] above 0 the term of the deviation of the
/// rover record is added: `(receiver_error*std)^2` for code and `(receiver_error*std*0.2)^2`
/// for phase. With [`RtkIonosphere::IonoFree`] the variance is multiplied by
/// `iono_free_factor` as the last step. RTKLIB-EX multiplies by 9 for every satellite: known
/// difference KD-RK11 of the module documentation of `rtklib2_core::rtk`.
///
/// The factor `fact` is the code error ratio of the frequency for code, and for phase the
/// ratio of the frequency to the ratio of the first frequency. The options check
/// does not reject an error ratio of 0: then RTKLIB-EX divides by it and so does this
/// function, and it reports no error. With `e0 = error_ratio[0]` and
/// `ef = error_ratio[frequency]`:
///
/// * Phase with `e0 = 0`: `fact` is `0/0 = NaN` when `ef = 0` (so for the first frequency),
///   and `ef/0 = +inf` when `ef > 0`. A NaN `fact` gives a NaN variance whatever the error
///   terms are (`NaN*0` is NaN). An infinite `fact` gives `a = inf*phase_error` and
///   `b = inf*phase_error_elevation`: the variance is `+inf` when both options are above 0,
///   and NaN when one of them is 0 (`inf*0` is NaN, and the NaN is in the sum of the terms).
/// * Code with `ef = 0`, and phase with `ef = 0` and `e0 > 0`: `fact` is 0, so `a` and `b`
///   are 0 and the variance is `2.0*(c*c)+d*d` when the sine of the elevation is not 0 (at
///   the elevation 0, `b*b/sinel/sinel` is `0/0`, NaN). The SNR term (`e=fact*snr_error`) is
///   0 too, so it adds 0.0 only while the sum of the two power terms is finite (`0*inf` is
///   NaN). Code with `ef > 0` and `e0 = 0` is not affected: code does not divide.
/// * An `snr_error` of 0 skips the SNR term.
///
/// The SNR enters as a 32-bit value converted to `f64`. The order of the operations is
/// `2.0*(a*a+b*b/sinel/sinel+c*c)+d*d`.
pub(crate) fn measurement_variance(options: &RtkOptions, terms: &VarianceTerms) -> f64 {
    let sinel = math::sin(terms.elevation);
    let ratio = options.error_ratio[terms.frequency];
    let mut fact = if terms.code {
        ratio
    } else {
        ratio / options.error_ratio[0]
    };
    fact *= error_factor(terms.system);
    let a = fact * options.phase_error;
    let b = fact * options.phase_error_elevation;
    let c = options.phase_error_baseline * terms.baseline / BASELINE_UNIT;
    let d = CLIGHT * options.clock_stability * terms.dt;
    let mut var = DIFFERENCE_FACTOR * (a * a + b * b / sinel / sinel + c * c) + d * d;
    if options.snr_error > 0.0 {
        let e = fact * options.snr_error;
        let term = |snr: f32| snr_power_term(options.snr_max, snr);
        var += e * e * (term(terms.snr_rover) + term(terms.snr_base));
    }
    if options.receiver_error > 0.0 {
        let mut e = options.receiver_error * f64::from(terms.rover_std);
        if !terms.code {
            e *= PHASE_DEVIATION_FACTOR;
        }
        var += e * e;
    }
    if options.ionosphere == RtkIonosphere::IonoFree {
        var *= terms.iono_free_factor;
    }
    var
}

/// The covariance of the double differences, `nv x nv` with the element `(a, b)` at
/// `a + b*nv`.
///
/// `group_sizes` are the numbers of the double differences of each group, `ri` and
/// `rj` the variances of the first and the second satellite of each double difference;
/// `nv` is `ri.len()`. In a group the element `(k+i, k+j)` is `ri[k+i]`, plus `rj[k+i]` when
/// `i == j`. Everything outside the groups is 0.0. The sum of the group sizes must not be
/// above `nv`, and `rj` has the length of `ri`.
pub(crate) fn double_difference_covariance(
    group_sizes: &[usize],
    ri: &[f64],
    rj: &[f64],
) -> Vec<f64> {
    let nv = ri.len();
    let mut r = vec![0.0; nv * nv];
    let mut k = 0;
    for &size in group_sizes {
        for i in 0..size {
            for j in 0..size {
                r[k + i + (k + j) * nv] = ri[k + i] + if i == j { rj[k + i] } else { 0.0 };
            }
        }
        k += size;
    }
    r
}

/// The variance of the reference part of the baseline length row: the row has no reference
/// satellite.
pub(super) const BASELINE_REFERENCE_VARIANCE: f64 = 0.0;

/// The inputs of [`double_differences`].
pub(crate) struct DoubleDifferenceInput<'a> {
    /// The rover records.
    pub(crate) records: &'a [ObsRecord],
    /// The base records, indexed by the second element of `pairs`.
    pub(crate) base_records: &'a [ObsRecord],
    /// The zero differences of the rover records, from the current rover position.
    pub(crate) rover: &'a [ZeroDifference],
    /// The zero differences of the base records.
    pub(crate) base: &'a [ZeroDifference],
    /// The common satellites, as the pairs of [`common_satellites`].
    pub(crate) pairs: &'a [(usize, usize)],
    /// The states of this pass: the position, the ionosphere, the troposphere, the phase
    /// biases and their variances.
    pub(crate) states: &'a States,
    /// The base position.
    pub(crate) base_position: &'a EcefPosition,
    /// The solution time, which is the time of the troposphere mapping. It is not the time of
    /// the records.
    pub(crate) time: Time,
    /// The time difference of base and rover (s). With [`RtkOptions::interpolate_base`] it is
    /// the value that the interpolation gives (see `interpolation`), else the plain
    /// difference of the two times.
    pub(crate) dt: f64,
    /// The options.
    pub(crate) options: &'a RtkOptions,
    /// The navigation data: the frequencies of the codes (GLONASS channels) for the variance
    /// factor of the ionosphere-free combination.
    pub(crate) nav: &'a Navigation,
}

/// The result of [`double_differences`].
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DoubleDifferences {
    /// The rows of the measurement update: the residual and the coefficients, one for each
    /// row, the baseline row last. Empty when the caller does not ask for rows.
    pub(crate) rows: Vec<Measurement>,
    /// The number of rows of each group, one for each `(system, frequency, kind)` that has a
    /// reference satellite; a group can be 0. The baseline row is a group of its own, the
    /// last one.
    pub(crate) group_sizes: Vec<usize>,
    /// The variances of the reference satellites, one for each row; 0.0 for the baseline
    /// row.
    pub(crate) reference_variances: Vec<f64>,
    /// The variances of the other satellites, one for each row; the square of the
    /// sigma of the options for the baseline row.
    pub(crate) satellite_variances: Vec<f64>,
    /// One entry for each double difference, also in a pass without rows (the trace line
    /// and the input of the position validation). It has no entry for the baseline row.
    pub(crate) trace: Vec<DoubleDifference>,
    /// The baseline length row, also in a pass without rows; `None` without a
    /// constraint, with a length of 0, or when the position states equal the base position
    /// (KD-RK13 of the module documentation of `rtklib2_core::rtk`).
    pub(crate) baseline: Option<BaselineResidual>,
}

/// The step of the GLONASS frequency (Hz for each channel number) of the frequency `frq` (0
/// or 1), phase and code alike: it divides the frequency difference of a pair into the
/// difference of the channel numbers (known difference KD-RK20 of the module documentation of
/// `rtklib2_core::rtk`; GLONASS ICD L1, L2).
fn glonass_channel_step(frq: usize) -> f64 {
    if frq == 0 { DFRQ1_GLO } else { DFRQ2_GLO }
}

/// Whether the pair of a reference and another satellite of these systems takes its channel
/// biases at the frequency `frq`: a pair of GLONASS satellites on the first two frequencies,
/// a GPS reference with an SBAS satellite on every one.
fn has_channel_bias(systems: (System, System), frq: usize) -> bool {
    match systems {
        (System::Glonass, System::Glonass) => frq < GLONASS_BIAS_FREQUENCIES,
        (reference, satellite) => reference == System::Gps && satellite == System::Sbas,
    }
}

/// The double differences of the residuals, and the baseline length row after them. The
/// ionosphere terms of the estimated ionosphere and the troposphere terms of the estimated
/// troposphere are in.
///
/// It writes the tracks of the satellites: first all `code_residual` and `phase_residual`
/// become `None`; then the residual of each satellite that is the second one of
/// a double difference (before the outlier test); `valid` and `reject_count` follow the
/// outlier test and the valid flags. `valid` is not cleared here: the relative step clears
/// it. An outlier pushes [`RtkEvent::OutlierRejected`].
///
/// With `pass` [`DoubleDifferencePass::PostFit`] (the pass after the update) or
/// [`DoubleDifferencePass::Fixed`] (the pass with the fixed states) no row of the
/// measurement update is made; the rest, with the outlier test and the counters, is the same.
/// Every trace row carries `pass`.
///
/// The systems form groups in the order GPS with SBAS, GLONASS, Galileo, BeiDou, QZSS, NavIC;
/// in each group, the phase of the frequencies comes first, then the code of the frequencies.
/// The reference satellite of a group is the valid satellite, not SBAS, with the highest
/// rover elevation and no slip flag; when every valid satellite has a slip flag, the highest
/// valid one; a later satellite with the same elevation replaces it (see [`reference_index`],
/// known differences KD-RK7 and KD-RK8 of the module documentation of `rtklib2_core::rtk`). A
/// group without a reference makes no entry in `group_sizes`.
///
/// With [`RtkIonosphere::IonoFree`] there is one frequency: a phase group and
/// a code group, both of slot 0, and the phase row has the biases in m.
///
/// With [`RtkOptions::baseline`] set and a length above 0, the baseline row
/// comes after all groups, in every pass: its entries are the last of `rows`
/// (only in a pass with rows), `reference_variances`, `satellite_variances` and `group_sizes`
/// (a group of 1), and it is given as `baseline`. It counts as a row for the caller. See
/// [`baseline_constraint`].
///
/// For the position states the coefficient is `-e_i+e_j` of the rover unit vectors; a phase
/// row has also the two phase biases, with `CLIGHT/freq`, or 1.0 and -1.0 with the
/// ionosphere-free combination, and a code row has none. The residual is reduced by the bias
/// terms with the values of `states`. The limit of the outlier test is the innovation limit
/// of the options times a factor, which is 10 when the variance of one of the two bias states
/// is exactly the start variance of its satellite: the square of `bias_std`, computed as
/// `bias_std*bias_std`; with the ionosphere-free combination `bias_std` times the length of
/// one cycle of the combination (`bias_start_variance`, KD-RK16 of the module documentation
/// of `rtklib2_core::rtk`).
///
/// Note: with a `bias_std` of 0 and a bias state with the variance 0.0 (also a state that is not
/// held and has no kept variance), the variance is equal to the square.
///
/// The two geodetic positions (the rover position of `states` and the base
/// position) are made once in each call and given to [`ionosphere_factors`] and
/// [`troposphere_factors`]; this is done also when the atmosphere is not estimated.
///
/// With an estimated ionosphere each row, code or phase, has the ionosphere terms after the
/// position coefficients and before the troposphere terms: see [`add_ionosphere_terms`]. The
/// mapping factors are made once for all common satellites from the rover position of
/// `states` and the base position: see [`ionosphere_factors`].
///
/// With an estimated troposphere each row, code or phase, has the troposphere terms after the
/// position coefficients: see [`add_troposphere_terms`]. The factors are made once
/// for all common satellites with the time of the input, the solution time.
///
/// The variances of the two satellites of a row come from [`measurement_variance`] with the
/// rover elevation and, with the ionosphere-free combination, the variance factor of the
/// rover record of each satellite (known difference KD-RK11 of the module documentation of
/// `rtklib2_core::rtk`); a phase row adds 0.01 to the variance of the first satellite for
/// each receiver, rover and base, whose record of the first satellite has the half-cycle flag
/// in the slot, with the ionosphere-free combination in slot 0 or in its second slot; the
/// same for the second satellite. RTKLIB-EX reads only the rover record and the slot: known
/// differences KD-RK9 and KD-RK10 of the module documentation of `rtklib2_core::rtk`.
///
/// The record `input.records[iu]` is the one of the pair `(iu, ir)`; an index out of range
/// is a bug of the caller and panics.
pub(crate) fn double_differences(
    input: &DoubleDifferenceInput,
    tracks: &mut Tracks,
    events: &mut Vec<RtkEvent>,
    pass: DoubleDifferencePass,
) -> DoubleDifferences {
    let options = input.options;
    let slots = state_frequencies(options);
    let baseline = baseline_length(input.states, input.base_position);
    // The geodetic positions of the rover (the states of the pass) and of the base, made in
    // every call, with or without an estimated atmosphere.
    let geodetic = (
        ecef_to_geodetic(&EcefPosition::from_raw(super::update::position(
            input.states,
        ))),
        ecef_to_geodetic(input.base_position),
    );
    for (_, track) in tracks.iter_mut() {
        track.code_residual = [None; MAX_FREQUENCIES];
        track.phase_residual = [None; MAX_FREQUENCIES];
    }
    // The ionosphere factors; the list is empty unless the ionosphere is
    // estimated.
    let ionosphere = ionosphere_factors(input, (&geodetic.0, &geodetic.1));
    // The troposphere factors; the list is
    // empty with the model troposphere.
    let troposphere = troposphere_factors(input, (&geodetic.0, &geodetic.1));
    let mut out = DoubleDifferences::default();
    // the `Dgps` mode takes the code rows only: they come after the phase slots
    let first = if options.mode == RtkMode::Dgps {
        slots
    } else {
        0
    };
    for group in 0..SYSTEM_GROUPS {
        for f in first..slots * 2 {
            let (frq, code) = (f % slots, f >= slots);
            let Some(i) = reference_index(input, tracks, group, frq, code) else {
                continue;
            };
            let group_pass = Pass {
                pass,
                baseline,
                group,
                frq,
                code,
            };
            let mut count = 0;
            for j in 0..input.pairs.len() {
                if let Some(row) = pair_row(
                    input,
                    tracks,
                    events,
                    (&group_pass, &ionosphere, &troposphere),
                    (i, j),
                ) {
                    out.reference_variances.push(row.variances.0);
                    out.satellite_variances.push(row.variances.1);
                    out.trace.push(row.trace);
                    out.rows.extend(row.measurement);
                    count += 1;
                }
            }
            out.group_sizes.push(count);
        }
    }
    if let Some((residual, row)) = baseline_constraint(input, pass) {
        out.reference_variances.push(BASELINE_REFERENCE_VARIANCE);
        out.satellite_variances.push(residual.variance);
        out.group_sizes.push(1);
        out.rows.extend(row);
        out.baseline = Some(residual);
    }
    out
}

/// Whether a pass makes the rows of the measurement update. Only a pass of the iteration loop
/// does: the post-fit pass and the fixed pass make no row; the residuals and the variances
/// are made in every pass.
fn makes_rows(pass: DoubleDifferencePass) -> bool {
    matches!(pass, DoubleDifferencePass::Iteration(_))
}

/// The baseline length constraint, made after all groups when the length of the options is
/// above 0. The residual is the length of the options minus the length of the baseline from
/// the position states of the pass; the variance is the square of the sigma of the options.
/// The row, with the coefficients `b[i]/bb` of the three position states, is made only in a
/// pass of the iteration loop.
///
/// The check of the variance of the position is not made: the row is made at any variance.
/// When the position states equal the base position (`bb` = 0.0) there is no row and no
/// baseline residual: a zero vector has no direction for the coefficients. RTKLIB-EX divides
/// by `bb` there and makes NaN. KD-RK13 of the module documentation of `rtklib2_core::rtk`.
fn baseline_constraint(
    input: &DoubleDifferenceInput,
    pass: DoubleDifferencePass,
) -> Option<(BaselineResidual, Option<Measurement>)> {
    let constraint = input.options.baseline.filter(|c| c.length > 0.0)?;
    let b = baseline_vector(input.states, input.base_position);
    let bb = norm(&b);
    if bb == 0.0 {
        return None;
    }
    let residual = constraint.length - bb;
    let row = makes_rows(pass).then(|| Measurement {
        v: residual,
        h: b.iter()
            .enumerate()
            .map(|(i, x)| (StateKey::Position(i), x / bb))
            .collect(),
    });
    let baseline = BaselineResidual {
        pass,
        residual,
        variance: constraint.sigma * constraint.sigma,
    };
    Some((baseline, row))
}

/// The residuals of the pair `j` for the validity check: rover and base residual of the
/// slot, both not 0.0.
fn observed(input: &DoubleDifferenceInput, j: usize, frq: usize, code: bool) -> Option<(f64, f64)> {
    let &(iu, ir) = input.pairs.get(j)?;
    let rover = input.rover.get(iu)?.residual(code, frq)?;
    let base = input.base.get(ir)?.residual(code, frq)?;
    (rover != 0.0 && base != 0.0).then_some((rover, base))
}

/// The index in `pairs` of the reference satellite of a group, if any.
///
/// It is the highest valid satellite without a slip flag ([`slot_flag`]); when every valid
/// satellite has a slip flag, the highest valid one. A tie goes to the later satellite.
/// RTKLIB-EX keeps a satellite with a slip flag when it is the first valid one and no later
/// satellite without a slip is as high; this is a known difference, described in the entry
/// KD-RK8 of the module documentation of `rtklib2_core::rtk`.
fn reference_index(
    input: &DoubleDifferenceInput,
    tracks: &Tracks,
    group: usize,
    frq: usize,
    code: bool,
) -> Option<usize> {
    let elevation = |j: usize| {
        let (iu, _) = input.pairs[j];
        input.rover[iu].look.map_or(0.0, |look| look.elevation)
    };
    let higher = |best: Option<usize>, j: usize| {
        if best.is_none_or(|i| elevation(j) >= elevation(i)) {
            Some(j)
        } else {
            best
        }
    };
    let (mut unslipped, mut any): (Option<usize>, Option<usize>) = (None, None);
    for (j, &(iu, _)) in input.pairs.iter().enumerate() {
        let satellite = input.records[iu].satellite;
        let system = satellite.system();
        if system_group(system) != group || system == System::Sbas {
            continue;
        }
        if observed(input, j, frq, code).is_none() {
            continue;
        }
        let slipped = tracks.get(satellite).is_some_and(|track| {
            slot_flag(input.options, system, frq, LLI_SLIP, |slot| {
                track.slip[slot]
            })
        });
        any = higher(any, j);
        if !slipped {
            unslipped = higher(unslipped, j);
        }
    }
    unslipped.or(any)
}

/// The loop variables of one `(group, slot, kind)` of the double differences.
#[derive(Clone, Copy)]
struct Pass {
    pass: DoubleDifferencePass,
    baseline: f64,
    group: usize,
    frq: usize,
    code: bool,
}

/// One double difference as it comes out of [`pair_row`].
struct PairRow {
    measurement: Option<Measurement>,
    variances: (f64, f64),
    trace: DoubleDifference,
}

/// The body of the loop over `j` of the double differences for the reference
/// `i`, the other satellite `j`, the slot and kind, and the system group. `None` when the
/// satellite is skipped or the double difference is rejected.
fn pair_row(
    input: &DoubleDifferenceInput,
    tracks: &mut Tracks,
    events: &mut Vec<RtkEvent>,
    (pass, ionosphere, troposphere): (&Pass, &[f64], &[TroposphereFactors]),
    (i, j): (usize, usize),
) -> Option<PairRow> {
    let Pass {
        pass,
        baseline,
        group,
        frq,
        code,
    } = *pass;
    if i == j {
        return None;
    }
    let options = input.options;
    let ((iu_i, ir_i), (iu_j, ir_j)) = (input.pairs[i], input.pairs[j]);
    let (sat_i, sat_j) = (input.records[iu_i].satellite, input.records[iu_j].satellite);
    let (freq_i, freq_j) = (
        input.rover[iu_i].frequency[frq],
        input.rover[iu_j].frequency[frq],
    );
    let (Some(freq_i), Some(freq_j)) = (freq_i, freq_j) else {
        return None;
    };
    if freq_i <= 0.0 || freq_j <= 0.0 {
        return None;
    }
    if system_group(sat_j.system()) != group {
        return None;
    }
    // The variance factor of each satellite comes from the two frequencies of its rover
    // record. A satellite with a frequency here has a combination (the frequency 1.0 is
    // set only with one).
    let iono_free_factor = |index: usize| {
        if options.ionosphere == RtkIonosphere::IonoFree {
            IonoFreeCombination::for_record(&input.records[index], options, input.nav)
                .map(|combination| combination.variance_factor())
        } else {
            Some(UNIT_VARIANCE_FACTOR)
        }
    };
    let (Some(factor_i), Some(factor_j)) = (iono_free_factor(iu_i), iono_free_factor(iu_j)) else {
        return None;
    };
    let ((yu_i, yr_i), (yu_j, yr_j)) = (
        observed(input, i, frq, code)?,
        observed(input, j, frq, code)?,
    );
    let mut v = (yu_i - yr_i) - (yu_j - yr_j);
    let (unit_i, unit_j) = (
        input.rover[iu_i].look.map_or([0.0; 3], |look| look.unit),
        input.rover[iu_j].look.map_or([0.0; 3], |look| look.unit),
    );
    // The coefficients of the position
    let mut h: Vec<(StateKey, f64)> = unit_i
        .iter()
        .zip(&unit_j)
        .enumerate()
        .map(|(k, (ei, ej))| (StateKey::Position(k), -ei + ej))
        .collect();
    // The ionosphere terms: `ionosphere` has one entry for each pair, and none
    // unless the ionosphere is estimated.
    if let (Some(&im_i), Some(&im_j)) = (ionosphere.get(i), ionosphere.get(j)) {
        add_ionosphere_terms(
            (&mut v, &mut h),
            input.states,
            (sat_i, sat_j),
            (im_i, im_j),
            (freq_i, freq_j),
            code,
        );
    }
    // The troposphere terms, for code and phase rows: `troposphere` has one entry
    // for each pair, and none with the model troposphere.
    if let (Some(factor_i), Some(factor_j)) = (troposphere.get(i), troposphere.get(j)) {
        add_troposphere_terms((&mut v, &mut h), options, (factor_i, factor_j));
    }
    let (key_i, key_j) = (StateKey::Bias(frq, sat_i), StateKey::Bias(frq, sat_j));
    if !code {
        if options.ionosphere == RtkIonosphere::IonoFree {
            // The biases are in m
            v -= input.states.value(key_i) - input.states.value(key_j);
            h.push((key_i, IONO_FREE_BIAS_COEFFICIENT));
            h.push((key_j, -IONO_FREE_BIAS_COEFFICIENT));
        } else {
            v -= CLIGHT / freq_i * input.states.value(key_i)
                - CLIGHT / freq_j * input.states.value(key_j);
            h.push((key_i, CLIGHT / freq_i));
            h.push((key_j, -CLIGHT / freq_j));
        }
    }
    if options.ambiguity.glonass == GlonassAmbiguity::AutoCalibration
        && (sat_i.system(), sat_j.system()) == (System::Glonass, System::Glonass)
        && frq < GLONASS_BIAS_FREQUENCIES
    {
        let key = StateKey::GlonassBias(frq);
        let df = (freq_i - freq_j) / glonass_channel_step(frq);
        v -= df * input.states.value(key);
        h.push((key, df));
    }
    if options.ambiguity.glonass == GlonassAmbiguity::FixAndHold
        && has_channel_bias((sat_i.system(), sat_j.system()), frq)
    {
        let bias = |satellite: Satellite| {
            tracks
                .get(satellite)
                .map_or(0.0, |track| track.channel_bias[frq])
        };
        v -= bias(sat_i) * CLIGHT / freq_i - bias(sat_j) * CLIGHT / freq_j;
    }
    let kind = if code {
        ResidualKind::Code
    } else {
        ResidualKind::Phase
    };
    {
        let track = track_for(tracks, sat_j, options);
        let slot = if code {
            &mut track.code_residual
        } else {
            &mut track.phase_residual
        };
        slot[frq] = nonzero(v);
    }
    // The start variance of the bias of each satellite: the square of `bias_std` (KD-RK16)
    let start_variance =
        |index: usize| bias_start_variance(&input.records[index], options, input.nav);
    // no wider limit without bias states (the `Dgps` mode): there a missing state has the
    // variance 0, which is the start variance when `bias_std` is 0
    let dgps = options.mode == RtkMode::Dgps;
    let new_bias = !dgps
        && (input.states.variance(key_i) == start_variance(iu_i)
            || input.states.variance(key_j) == start_variance(iu_j));
    let factor = if new_bias {
        NEW_BIAS_LIMIT_FACTOR
    } else {
        NORMAL_LIMIT_FACTOR
    };
    let limit = if code {
        options.max_innovation_code
    } else {
        options.max_innovation_phase
    };
    if v.abs() > limit * factor {
        let track = track_for(tracks, sat_j, options);
        track.valid[frq] = false;
        track.reject_count[frq] = track.reject_count[frq].wrapping_add(1);
        events.push(RtkEvent::OutlierRejected {
            reference: sat_i,
            satellite: sat_j,
            kind,
            frequency: frq,
            residual: v,
        });
        return None;
    }
    let (rover_i, rover_j) = (&input.records[iu_i], &input.records[iu_j]);
    let terms = |satellite: Satellite, index: usize, factor: f64, tracks: &Tracks| {
        let track = tracks.get(satellite);
        VarianceTerms {
            system: satellite.system(),
            elevation: input.rover[index].look.map_or(0.0, |look| look.elevation),
            snr_rover: track.map_or(0.0, |t| t.snr_rover[frq]),
            snr_base: track.map_or(0.0, |t| t.snr_base[frq]),
            // RTKLIB-EX reads the deviation of the rover record for both satellites
            rover_std: if code {
                input.records[index].pseudorange_std[frq]
            } else {
                input.records[index].phase_std[frq]
            },
            baseline,
            dt: input.dt,
            frequency: frq,
            code,
            iono_free_factor: factor,
        }
    };
    let mut ri = measurement_variance(options, &terms(sat_i, iu_i, factor_i, tracks));
    let mut rj = measurement_variance(options, &terms(sat_j, iu_j, factor_j, tracks));
    if !code {
        // Each receiver with the flag adds the half-cycle variance, also for the second slot
        // of the combination (KD-RK9; see the module documentation of `rtklib2_core::rtk`).
        // KD-RK10 of the module documentation of `rtklib2_core::rtk`: the flag of the base
        // record counts too.
        let flagged = |satellite: Satellite, record: Option<&ObsRecord>| {
            record.is_some_and(|record| {
                slot_flag(options, satellite.system(), frq, LLI_HALFC, |slot| {
                    record.lli[slot]
                })
            })
        };
        for (variance, satellite, rover, base) in [
            (&mut ri, sat_i, rover_i, input.base_records.get(ir_i)),
            (&mut rj, sat_j, rover_j, input.base_records.get(ir_j)),
        ] {
            if flagged(satellite, Some(rover)) {
                *variance += HALF_CYCLE_VARIANCE;
            }
            if flagged(satellite, base) {
                *variance += HALF_CYCLE_VARIANCE;
            }
        }
    }
    if !code || dgps {
        // Valid with phase data; in the `Dgps` mode, with code data
        for satellite in [sat_i, sat_j] {
            track_for(tracks, satellite, options).valid[frq] = true;
        }
    }
    let lock = tracks.get(sat_j).map_or(0, |track| track.lock[frq]);
    let trace = DoubleDifference {
        pass,
        reference: sat_i,
        satellite: sat_j,
        kind,
        frequency: frq,
        residual: v,
        reference_variance: ri,
        satellite_variance: rj,
        lock,
        bias: nonzero(input.states.value(key_j)),
        bias_variance: nonzero(input.states.variance(key_j)),
    };
    Some(PairRow {
        measurement: makes_rows(pass).then_some(Measurement { v, h }),
        variances: (ri, rj),
        trace,
    })
}

#[cfg(test)]
mod tests;
