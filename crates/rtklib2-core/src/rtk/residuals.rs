// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The residuals of the RTK engine: the zero-difference residuals of one receiver, the
//! satellites that rover and base have in common, the double differences with their
//! variances, and the covariance of the double differences. C: `zdres`, `zdres_sat`,
//! `selsat`, `validobs`, `ddres`, `varerr` and `ddcov` of `src/rtkpos.c`, for the float
//! solution with the model or the estimated troposphere, and with or without the estimated
//! ionosphere, or with the ionosphere-free combination (`zdres_sat` 968-989, `varerr` 445 with
//! known difference KD-RK11 of the module documentation of `rtklib2_core::rtk`, and the bias
//! term of `ddres` 1326-1331).
//!
//! The baseline length constraint (`constbl`, 1118-1156, called at the end of `ddres`,
//! 1430-1434) is a row and a group of its own after the double differences: see
//! [`double_differences`]. Not ported here: the antenna correction (`antmodel` gives 0 without
//! antenna data), the SNR mask (`testsnr`), the excluded satellites of the options (`exsats`),
//! the receiver standard deviation term of `varerr` (`err[7]`), the `icbias` terms of GLONASS
//! and SBAS, and the earth tide (`tidecorr`).
//!
//! # Notes on the C arrays
//!
//! * `zdres` writes the unit vector `e` through `geodist` (`src/rtkcmn.c:3599-3609`). `geodist`
//!   returns -1.0 at line 3604, before it writes `e`, when the norm of the satellite position
//!   is below `RE_WGS84`; `satposs` sets the position of a record without a satellite state
//!   to 0.0 (`src/ephemeris.c:792`), so such a record has no `e` in C (the array holds old
//!   memory) and no look angles, as here. `e` is written (3605-3607) and the record is still
//!   skipped at line 1053 only when the norm is not below `RE_WGS84` and the distance is not
//!   above 0 (the satellite is at the receiver). Then C has `e` but no `azel`; here the
//!   record has no [`Look`]. Nobody reads `e` of a record without residuals.
//! * A satellite without look angles has the elevation 0.0 in [`common_satellites`]: this is
//!   the C behaviour, the array `azel` starts with zeros (`src/rtkpos.c:1996`).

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
    BaselineResidual, DoubleDifference, DoubleDifferencePass, Receiver, ResidualKind, RtkEvent,
    RtkIonosphere, RtkOptions,
};
use crate::atmos::{niell_mapping, saastamoinen_delay};
use crate::consts::CLIGHT;
use crate::coord::{EcefPosition, Geodetic, ecef_to_geodetic, norm};
use crate::ephemeris::{Navigation, SatState};
use crate::error::Error;
use crate::geometry::{azimuth_elevation, geometric_distance};
use crate::math;
use crate::sat::{Satellite, System};
use crate::spp::{error_factor, is_excluded};
use crate::time::Time;
use alloc::vec;
use alloc::vec::Vec;
use core::f64::consts::PI;

/// Degrees to radians. C: `D2R`, `src/rtklib.h:87`.
const D2R: f64 = PI / 180.0;
/// The elevation of the zenith (rad), for the hydrostatic delay. C: `zazel[]={0.0,90.0*D2R}`,
/// `src/rtkpos.c:1028`.
const ZENITH_ELEVATION: f64 = 90.0 * D2R;
/// The humidity for the hydrostatic delay. C: `tropmodel(...,0.0)`, `src/rtkpos.c:1063`.
const DRY_HUMIDITY: f64 = 0.0;
/// The antenna correction: C `antmodel` gives 0 without antenna data (the real
/// correction is not ported yet), `src/rtkpos.c:1067-1069` and `dant[NFREQ]={0}`,
/// line 1027.
const NO_ANTENNA_CORRECTION: f64 = 0.0;
/// The frequency that C writes for the ionosphere-free combination. C: `freq[0]=1.0`,
/// `src/rtkpos.c:988`.
const IONO_FREE_FREQUENCY: f64 = 1.0;
/// The variance factor of a satellite without the ionosphere-free combination (not read).
const UNIT_VARIANCE_FACTOR: f64 = 1.0;
/// The coefficient of a phase bias in m. C: `Hi[ii]= 1.0`, `src/rtkpos.c:1329-1330`.
const IONO_FREE_BIAS_COEFFICIENT: f64 = 1.0;
/// Number of system groups of the double differences: GPS with SBAS, GLONASS, Galileo,
/// BeiDou, QZSS, NavIC. C: `m=0..5`, `src/rtkpos.c:1251`.
const SYSTEM_GROUPS: usize = 6;
/// Variance (m^2) added for a half-cycle flag. C: `src/rtkpos.c:1393-1394`.
const HALF_CYCLE_VARIANCE: f64 = 0.01;
/// Factor of the outlier limit when a phase bias was just set. C: `threshadj=10`,
/// `src/rtkpos.c:1372`.
const NEW_BIAS_LIMIT_FACTOR: f64 = 10.0;
/// Factor of the outlier limit otherwise. C: `threshadj = 1`, `src/rtkpos.c:1365`.
const NORMAL_LIMIT_FACTOR: f64 = 1.0;
/// Variance factor of a difference of two receivers. C: `2.0*(...)`, `src/rtkpos.c:434`.
const DIFFERENCE_FACTOR: f64 = 2.0;
/// Baseline length unit of the baseline term (m). C: `err[3]*bl/1E4`, `src/rtkpos.c:431`;
/// the same unit is in `std[1]*bl/1E4` and `prn[1]*bl/1E4` of `udion` (590, 596).
pub(super) const BASELINE_UNIT: f64 = 1e4;
/// Base of the SNR term. C: `pow(10,0.1*...)`, `src/rtkpos.c:437-438`.
const SNR_BASE: f64 = 10.0;
/// Exponent factor of the SNR term (per dB). C: `pow(10,0.1*...)`, `src/rtkpos.c:437-438`.
const SNR_EXPONENT: f64 = 0.1;

/// The look angles of a satellite from a receiver. C: `e` and `azel` of `zdres`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    /// The unit vector from the receiver to the satellite (ECEF). C: `e+i*3`.
    pub(crate) unit: [f64; 3],
    /// The azimuth (rad). C: `azel[0+i*2]`.
    pub(crate) azimuth: f64,
    /// The elevation (rad). C: `azel[1+i*2]`.
    pub(crate) elevation: f64,
}

/// The zero-difference result of one observation record. C: the part of `y`, `e`, `azel`
/// and `freq` of `zdres` that belongs to one record. A residual that is exactly 0.0 is
/// `None`, as C treats it as missing (`validobs`, `src/rtkpos.c:1091`).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ZeroDifference {
    /// The look angles. C: written at lines 1053-1054 (also for a record below the mask);
    /// `None` when `zdres` skips the record before (no satellite state, distance not above 0).
    pub(crate) look: Option<Look>,
    /// The phase residual of each slot (m). C: `y[f+i*nf*2]`, `f` below `nf`.
    pub(crate) phase: [Option<f64>; MAX_FREQUENCIES],
    /// The code residual of each slot (m). C: `y[f+i*nf*2]`, `f` from `nf`.
    pub(crate) code: [Option<f64>; MAX_FREQUENCIES],
    /// The carrier frequency of each slot (Hz). C: `freq[i]`, `None` is 0.0. With the
    /// ionosphere-free combination only slot 0 can have a value, 1.0 (988), and the residuals
    /// of slot 0 are the combined ones.
    pub(crate) frequency: [Option<f64>; MAX_FREQUENCIES],
}

impl ZeroDifference {
    /// The residual of a slot: code or phase. `None` for a slot that does not exist.
    fn residual(&self, code: bool, slot: usize) -> Option<f64> {
        let list = if code { &self.code } else { &self.phase };
        list.get(slot).copied().flatten()
    }
}

/// A residual that is exactly 0.0 is missing. C: `y[..]!=0.0`, `src/rtkpos.c:1091`.
pub(super) fn nonzero(value: f64) -> Option<f64> {
    (value != 0.0).then_some(value)
}

/// The zero-difference residuals of the records of one receiver. C: `zdres`
/// (`src/rtkpos.c:1022-1086`) with `zdres_sat` (`961-1005`).
///
/// With [`RtkIonosphere::IonoFree`] a record gets one combined phase residual and one combined
/// code residual in slot 0, from slot 0 and the slot of `seliflc` (968-989): see
/// [`IonoFreeCombination`]. A record with no carrier frequency in one of the two slots gets
/// no residual and no `frequency` (973); a phase or a pseudorange of one of the two slots
/// that is missing or 0.0 leaves that residual out (982, 985), and `frequency[0]` is 1.0
/// (988). The SNR mask of 975-976 and the antenna term `dant` (980) are not ported; `dant`
/// is 0.0.
///
/// `states[i]` is the satellite state of `records[i]` (`None` when the satellite has none);
/// `position` is the receiver position (ECEF, m); `receiver` names the receiver in the
/// error (C `base`). `nav` gives the GLONASS channel for the carrier frequency.
///
/// Gives [`Error::RoverPositionUnknown`] or [`Error::BasePositionUnknown`] when the norm of
/// `position` is not above half the earth radius (C line 1036, return 0). For each record,
/// C skips in this order, and the record keeps no residual: no state or the geometric
/// distance is not above 0 (1053, no look angles either); the elevation is below the mask
/// (1054, look angles are set); the satellite is excluded (1057, [`is_excluded`], look
/// angles are set). The range is `r - CLIGHT*dts + mapfh*zhd` (1060-1065) with the
/// Saastamoinen delay of the zenith and the dry Niell mapping. Without the ionosphere-free
/// combination, for each slot below `frequencies` with a carrier frequency, the phase
/// residual is `L*CLIGHT/freq-r-dant` and the code residual `P-r-dant` (999-1000); the
/// order of the operations is the C one.
///
/// The system test of C `satexclude` (`if (!(sys&opt->navsys)) return 1;`,
/// `src/rtkcmn.c:540`) is not made here: the caller drops the records of systems that are not
/// used before it calls this function, as C `procpos` does (`if ((satsys(obs_ptr[i].sat,NULL)
/// &popt->navsys)&&...`, `src/postpos.c:457-461`); the engine does it. The test of
/// [`is_excluded`] here is the health and variance test only.
pub(crate) fn zero_difference(
    receiver: Receiver,
    records: &[ObsRecord],
    states: &[Option<SatState>],
    position: &[f64; 3],
    options: &RtkOptions,
    nav: &Navigation,
) -> Result<Vec<ZeroDifference>, Error> {
    if norm(position) <= MIN_POSITION_NORM {
        return Err(match receiver {
            Receiver::Rover => Error::RoverPositionUnknown,
            Receiver::Base => Error::BasePositionUnknown,
        });
    }
    let position = EcefPosition::from_raw(*position);
    let geodetic = ecef_to_geodetic(&position);
    // C computes it for each satellite; the value does not change
    let zhd = saastamoinen_delay(&geodetic, ZENITH_ELEVATION, DRY_HUMIDITY);
    let states = states.iter().copied().chain(core::iter::repeat(None));
    Ok(records
        .iter()
        .zip(states)
        .map(|(record, state)| {
            let site = Site {
                position: &position,
                geodetic: &geodetic,
                zhd,
            };
            record_difference(record, state.as_ref(), &site, options, nav)
        })
        .collect())
}

/// What `zdres` knows about the receiver.
struct Site<'a> {
    position: &'a EcefPosition,
    geodetic: &'a Geodetic,
    zhd: f64,
}

/// The body of the loop of `zdres` (`src/rtkpos.c:1051-1074`) for one record.
fn record_difference(
    record: &ObsRecord,
    state: Option<&SatState>,
    site: &Site,
    options: &RtkOptions,
    nav: &Navigation,
) -> ZeroDifference {
    let mut out = ZeroDifference::default();
    let Some(state) = state else { return out };
    let Some((distance, unit)) =
        geometric_distance(&EcefPosition::from_raw(state.position), site.position)
    else {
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
    if elevation < options.elevation_mask || is_excluded(record.satellite.system(), state) {
        return out;
    }
    let mut r = distance;
    r += -CLIGHT * state.clock_bias; // 1060
    let (mapfh, _) = niell_mapping(record.time, site.geodetic, elevation); // 1064
    r += mapfh * site.zhd; // 1065
    let dant = NO_ANTENNA_CORRECTION; // 1067-1069
    if options.ionosphere == RtkIonosphere::IonoFree {
        // zdres_sat, 968-989: one combined phase and code residual in slot 0
        let Some(combination) = IonoFreeCombination::for_record(record, options, nav) else {
            return out; // 973
        };
        // 975-976: no SNR mask of the two slots
        let dant_if = combination.combine(dant, dant); // 980
        let slot = combination.slot();
        // both values of the two slots, not 0.0 (982, 985)
        let both = |values: &[Option<f64>; MAX_FREQUENCIES]| match (values[0], values[slot]) {
            (Some(a), Some(b)) if a != 0.0 && b != 0.0 => Some((a, b)),
            _ => None,
        };
        if let Some((l0, l2)) = both(&record.phase) {
            out.phase[0] = nonzero(combination.combine_cycles(l0, l2) - r - dant_if); // 983
        }
        if let Some((p0, p2)) = both(&record.pseudorange) {
            out.code[0] = nonzero(combination.combine(p0, p2) - r - dant_if); // 986
        }
        out.frequency[0] = Some(IONO_FREE_FREQUENCY); // 988
        return out;
    }
    // C `NF(opt)` (`src/rtkpos.c:79`, line 1029)
    let slots = state_frequencies(options);
    // zdres_sat, 991-1003; no SNR mask (995-997)
    let values = record.phase.iter().zip(&record.pseudorange);
    for (slot, (phase, pseudorange)) in values.enumerate().take(slots) {
        let Some(frequency) = slot_frequency(record, slot, nav) else {
            continue; // 992
        };
        out.frequency[slot] = Some(frequency);
        if let Some(l) = phase.filter(|l| *l != 0.0) {
            // C order: L*CLIGHT/freq-r-dant
            out.phase[slot] = nonzero(l * CLIGHT / frequency - r - dant);
        }
        if let Some(p) = pseudorange.filter(|p| *p != 0.0) {
            out.code[slot] = nonzero(p - r - dant);
        }
    }
    out
}

/// The satellites that the rover and the base have in common, as pairs of the index of the
/// rover record and of the base record. C: `selsat`, `src/rtkpos.c:465-481`.
///
/// Both lists are sorted by satellite number. A satellite is common when the elevation at
/// the base is not below the mask (475). `base_differences` is the result of
/// [`zero_difference`] for the base records; a record without look angles has the elevation
/// 0.0, as the C array `azel` that starts with zeros (`src/rtkpos.c:1996`).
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

/// The group of a system in the loop of `ddres`: the position of the one `m` for which C
/// `test_sys` is true, `src/rtkpos.c:1183-1195`. GPS and SBAS share the group 0.
fn system_group(system: System) -> usize {
    match system {
        System::Gps | System::Sbas => 0,
        System::Glonass => 1,
        System::Galileo => 2,
        System::BeiDou => 3,
        System::Qzss => 4,
        System::Navic => 5,
    }
}

/// The inputs of [`measurement_variance`]. C: the arguments of `varerr`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VarianceTerms {
    /// The system of the satellite. C: `sys`.
    pub(crate) system: System,
    /// The elevation at the rover (rad). C: `el`.
    pub(crate) elevation: f64,
    /// The SNR at the rover (dB-Hz), a C `float`. C: `snr_rover`.
    pub(crate) snr_rover: f32,
    /// The SNR at the base (dB-Hz), a C `float`. C: `snr_base`.
    pub(crate) snr_base: f32,
    /// The baseline length (m). C: `bl`.
    pub(crate) baseline: f64,
    /// The time difference of base and rover (s). C: `dt`.
    pub(crate) dt: f64,
    /// The frequency index. C: `frq=f%nf`, line 411; below 4.
    pub(crate) frequency: usize,
    /// A code measurement, else a phase one. C: `code=f<nf?0:1`, line 411.
    pub(crate) code: bool,
    /// With [`RtkIonosphere::IonoFree`], `C1*C1+C2*C2` of the two frequencies of the
    /// satellite ([`IonoFreeCombination::variance_factor`]); not read without it.
    pub(crate) iono_free_factor: f64,
}

/// The variance of the single difference (rover minus base) of one satellite and one
/// measurement (m^2). C: `varerr`, `src/rtkpos.c:401-447`: the factor 2.0 of line 434 and the
/// two SNR terms of lines 437-438 (rover and base) count both receivers. It is without
/// the receiver standard deviation term (440-443, `err[7]`). With [`RtkIonosphere::IonoFree`]
/// the variance is multiplied by `iono_free_factor` as the last step. C multiplies by 9 for
/// every satellite (445): known difference KD-RK11 of the module documentation of
/// `rtklib2_core::rtk`.
///
/// The factor `fact` is the code error ratio of the frequency for code, and for phase the
/// ratio of the frequency to the ratio of the first frequency (413-415). The options check
/// does not reject an error ratio of 0: then C divides by it and so does this function, and
/// it reports no error. With `e0 = error_ratio[0]` and `ef = error_ratio[frequency]`:
///
/// * Phase with `e0 = 0`: `fact` is `0/0 = NaN` when `ef = 0` (so for the first frequency),
///   and `ef/0 = +inf` when `ef > 0`. A NaN `fact` gives a NaN variance whatever the error
///   terms are (`NaN*0` is NaN). An infinite `fact` gives `a = inf*phase_error` and
///   `b = inf*phase_error_elevation` (lines 429-430): the variance is `+inf` when both
///   options are above 0, and NaN when one of them is 0 (`inf*0` is NaN, and the NaN is in
///   the sum of line 434).
/// * Code with `ef = 0`, and phase with `ef = 0` and `e0 > 0`: `fact` is 0, so `a` and `b`
///   are 0 and the variance is `2.0*(c*c)+d*d` when the sine of the elevation is not 0 (at
///   the elevation 0, `b*b/sinel/sinel` is `0/0`, NaN). The SNR term (line 436,
///   `e=fact*err[6]`) is 0 too, so it adds 0.0 only while the sum of the two power terms is
///   finite (`0*inf` is NaN). Code with `ef > 0` and `e0 = 0` is not affected: code does not
///   divide (line 413).
/// * An `snr_error` of 0 skips the SNR term (line 435, `err[6]>0`).
///
/// The SNR enters as the C `float` converted to `double`. The order of the operations is the
/// one of C: `2.0*(a*a+b*b/sinel/sinel+c*c)+d*d`.
pub(crate) fn measurement_variance(options: &RtkOptions, terms: &VarianceTerms) -> f64 {
    let sinel = math::sin(terms.elevation);
    let ratio = options.error_ratio[terms.frequency];
    let mut fact = if terms.code {
        ratio // 413
    } else {
        ratio / options.error_ratio[0] // 415
    };
    fact *= error_factor(terms.system); // 418-427
    let a = fact * options.phase_error;
    let b = fact * options.phase_error_elevation;
    let c = options.phase_error_baseline * terms.baseline / BASELINE_UNIT;
    let d = CLIGHT * options.clock_stability * terms.dt;
    let mut var = DIFFERENCE_FACTOR * (a * a + b * b / sinel / sinel + c * c) + d * d;
    if options.snr_error > 0.0 {
        let e = fact * options.snr_error;
        let term = |snr: f32| {
            math::powf(
                SNR_BASE,
                SNR_EXPONENT * max_or_zero(options.snr_max - f64::from(snr)),
            )
        };
        var += e * e * (term(terms.snr_rover) + term(terms.snr_base));
    }
    if options.ionosphere == RtkIonosphere::IonoFree {
        var *= terms.iono_free_factor; // 445
    }
    var
}

/// C: `MAX(x,0)`, `src/rtkpos.c:63` (`(x)>=(y)?(x):(y)`); NaN gives 0.
fn max_or_zero(x: f64) -> f64 {
    if x >= 0.0 { x } else { 0.0 }
}

/// The covariance of the double differences, `nv x nv` with the element `(a, b)` at
/// `a + b*nv`. C: `ddcov`, `src/rtkpos.c:1101-1116`.
///
/// `group_sizes` are the numbers of the double differences of each group (C `nb`), `ri` and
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

/// The variance of the reference part of the baseline length row (C `Ri[index]` of `constbl`,
/// `src/rtkpos.c:1150`): the row has no reference satellite.
pub(super) const BASELINE_REFERENCE_VARIANCE: f64 = 0.0;

/// The inputs of [`double_differences`]. C: the arguments of `ddres` that the float path
/// reads.
pub(crate) struct DoubleDifferenceInput<'a> {
    /// The rover records (C `obs[0..nu]`).
    pub(crate) records: &'a [ObsRecord],
    /// The base records (C `obs[nu..]`), indexed by the second element of `pairs`.
    pub(crate) base_records: &'a [ObsRecord],
    /// The zero differences of the rover records, from the current rover position (C `y`,
    /// `e`, `azel`, `freq` of the rover).
    pub(crate) rover: &'a [ZeroDifference],
    /// The zero differences of the base records (C `y` and `azel` of the base).
    pub(crate) base: &'a [ZeroDifference],
    /// The common satellites, as the pairs of [`common_satellites`] (C `iu`, `ir`, `sat`).
    pub(crate) pairs: &'a [(usize, usize)],
    /// The states of this pass: the position, the ionosphere, the troposphere, the phase
    /// biases and their variances (C `x`, `P`).
    pub(crate) states: &'a States,
    /// The base position (C `rtk->rb`).
    pub(crate) base_position: &'a [f64; 3],
    /// The solution time (C `rtk->sol.time`), the time of the troposphere mapping (C
    /// `prectrop(rtk->sol.time,...)`, `src/rtkpos.c:1246-1247`). It is not the time of the
    /// records.
    pub(crate) time: Time,
    /// The time difference of base and rover (s) (C `dt`). With
    /// [`RtkOptions::interpolate_base`] it is the value that `intpres` gives (see
    /// `interpolation`), else the plain difference of the two times.
    pub(crate) dt: f64,
    /// The options.
    pub(crate) options: &'a RtkOptions,
    /// The navigation data: the frequencies of the codes (GLONASS channels) for the variance
    /// factor of the ionosphere-free combination.
    pub(crate) nav: &'a Navigation,
}

/// The result of [`double_differences`]. C: `v`, `H`, `R`, `Ri`, `Rj`, `nb` and `nv` of
/// `ddres`.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct DoubleDifferences {
    /// The rows of the measurement update: the residual and the coefficients, one for each
    /// row of C `v`, the baseline row last. Empty when the caller does not ask for rows (C `H`
    /// is NULL).
    pub(crate) rows: Vec<Measurement>,
    /// The number of rows of each group, one for each `(system, frequency, kind)` that has a
    /// reference satellite (C `nb`, with `b` groups); a group can be 0. The baseline row is a
    /// group of its own, the last one (1433).
    pub(crate) group_sizes: Vec<usize>,
    /// The variances of the reference satellites, one for each row of C `v` (C `Ri`); 0.0 for
    /// the baseline row (1150).
    pub(crate) reference_variances: Vec<f64>,
    /// The variances of the other satellites, one for each row (C `Rj`); the square of the
    /// sigma of the options for the baseline row (1151).
    pub(crate) satellite_variances: Vec<f64>,
    /// One entry for each double difference, also in a pass without rows (the trace line
    /// of C and the input of `valpos`). It has no entry for the baseline row.
    pub(crate) trace: Vec<DoubleDifference>,
    /// The baseline length row (C `constbl`), also in a pass without rows; `None` without a
    /// constraint, with a length of 0, or when the position states equal the base position
    /// (KD-RK13 of the module documentation of `rtklib2_core::rtk`).
    pub(crate) baseline: Option<BaselineResidual>,
}

/// The double differences of the residuals, and the baseline length row after them. C:
/// `ddres`, `src/rtkpos.c:1213-1444`; the ionosphere terms of the estimated ionosphere
/// (1241-1244 and 1294-1303) and the troposphere terms of the estimated troposphere
/// (1245-1248 and 1304-1312) are in.
///
/// It writes the tracks of the satellites: first all `code_residual` and `phase_residual`
/// become `None` (1235-1237); then the residual of each satellite that is the second one of
/// a double difference (1361-1362, before the outlier test); `valid` and `reject_count` as
/// the outlier test and the valid flags of C (1375-1403). `valid` is not cleared here: C
/// clears `vsat` in `relpos` (2003). An outlier pushes [`RtkEvent::OutlierRejected`].
///
/// With `pass` [`DoubleDifferencePass::PostFit`] (C `H` is NULL, the pass after the update,
/// 2118) no row of the measurement update is made; the rest, with the outlier test and the
/// counters, is the same. Every trace row carries `pass`.
///
/// The systems form groups in the order GPS with SBAS, GLONASS, Galileo, BeiDou, QZSS,
/// NavIC (1251, 1183-1195); in each group, the phase of the frequencies comes first, then
/// the code of the frequencies (1254). The reference satellite of a group is the valid
/// satellite, not SBAS, with the highest rover elevation and no slip flag; when every valid
/// satellite has a slip flag, the highest valid one; a later satellite with the same
/// elevation replaces it (1258-1266; see [`reference_index`], known differences KD-RK7 and
/// KD-RK8 of the module documentation of `rtklib2_core::rtk`). A group without a reference
/// makes no entry in `group_sizes`.
///
/// With [`RtkIonosphere::IonoFree`] there is one frequency (C `NF`, 1221): a phase group and
/// a code group, both of slot 0, and the phase row has the biases in m (1326-1331).
///
/// With [`RtkOptions::baseline`] set and a length above 0, the baseline row of C `constbl`
/// (1430-1434) comes after all groups, in both passes: its entries are the last of `rows`
/// (only in a pass with rows), `reference_variances`, `satellite_variances` and `group_sizes`
/// (a group of 1), and it is given as `baseline`. It counts as a row for the caller, as `nv`
/// does in C. See [`baseline_constraint`].
///
/// For the position states the coefficient is `-e_i+e_j` of the rover unit vectors (1291); a
/// phase row has also the two phase biases, with `CLIGHT/freq` (1313-1325), or 1.0 and -1.0 with
/// the ionosphere-free combination (1329-1330), and a code row has none. The residual is reduced
/// by the bias terms with the values of `states`. The limit of the outlier test is
/// `maxinno*threshadj`, with `threshadj` 10 when the variance of one of the two bias states is
/// exactly the start variance of its satellite (1365-1373): the square of `bias_std`, computed
/// as C does, `std*std`; with the ionosphere-free combination `bias_std` times the length of
/// one cycle of the combination (`bias_start_variance`, KD-RK16 of the module documentation
/// of `rtklib2_core::rtk`).
///
/// Note: with a `bias_std` of 0 and a bias state with the variance 0.0 (also a state that is not
/// held and has no kept variance), the variance is equal to the square, as in C.
///
/// The two geodetic positions of C 1229 (the rover position of `states` and the base
/// position) are made once in each call, as C does, and given to [`ionosphere_factors`] and
/// [`troposphere_factors`]; this is done also when the atmosphere is not estimated.
///
/// With an estimated ionosphere each row, code or phase, has the ionosphere terms after the
/// position coefficients and before the troposphere terms (1294-1303): see
/// [`add_ionosphere_terms`]. The mapping factors are made once for all common satellites
/// (1241-1244) from the rover position of `states` and the base position: see
/// [`ionosphere_factors`].
///
/// With an estimated troposphere each row, code or phase, has the troposphere terms after the
/// position coefficients (1304-1312): see [`add_troposphere_terms`]. The factors are made once
/// for all common satellites (1245-1248) with the time of the input, the solution time.
///
/// `Ri` and `Rj` come from [`measurement_variance`] with the rover elevation (1384-1391) and,
/// with the ionosphere-free combination, the variance factor of the rover record of each
/// satellite (known difference KD-RK11 of the module documentation of `rtklib2_core::rtk`);
/// a phase row adds 0.01 to `Ri` for each receiver, rover and base, whose record of the first
/// satellite has the half-cycle flag in the slot, with the ionosphere-free combination in slot
/// 0 or in its second slot; the same for `Rj` and the second satellite. C reads only the rover
/// record and the slot (1393-1394): known differences KD-RK9 and KD-RK10 of the module
/// documentation of `rtklib2_core::rtk`.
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
    // C `NF(opt)` (`src/rtkpos.c:79`, line 1221)
    let slots = state_frequencies(options);
    let baseline = baseline_length(input.states, input.base_position); // 1227
    // The geodetic positions of the rover (the states of the pass) and of the base (1229). C
    // converts them in every call, with or without an estimated atmosphere.
    let geodetic = (
        ecef_to_geodetic(&EcefPosition::from_raw(super::update::position(
            input.states,
        ))),
        ecef_to_geodetic(&EcefPosition::from_raw(*input.base_position)),
    );
    for (_, track) in tracks.iter_mut() {
        track.code_residual = [None; MAX_FREQUENCIES]; // 1235-1237
        track.phase_residual = [None; MAX_FREQUENCIES];
    }
    // The ionosphere factors `im` (1241-1244); the list is empty unless the ionosphere is
    // estimated.
    let ionosphere = ionosphere_factors(input, (&geodetic.0, &geodetic.1));
    // The troposphere factors `tropu`, `tropr`, `dtdxu`, `dtdxr` (1245-1248); the list is
    // empty with the model troposphere.
    let troposphere = troposphere_factors(input, (&geodetic.0, &geodetic.1));
    let mut out = DoubleDifferences::default();
    for group in 0..SYSTEM_GROUPS {
        for f in 0..slots * 2 {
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
            out.group_sizes.push(count); // 1424 and 1426
        }
    }
    if let Some((residual, row)) = baseline_constraint(input, pass) {
        out.reference_variances.push(BASELINE_REFERENCE_VARIANCE); // 1150
        out.satellite_variances.push(residual.variance);
        out.group_sizes.push(1); // 1432-1433
        out.rows.extend(row);
        out.baseline = Some(residual);
    }
    out
}

/// Whether a pass makes the rows of the measurement update. Only a pass of the iteration loop
/// does: in the post-fit call C passes `H` as NULL (`src/rtkpos.c:2118`) and every row of `H`
/// is written under `if (H)` (for example 1147 in `constbl`, 1299 in `ddres`); the residuals
/// and the variances are made in both.
fn makes_rows(pass: DoubleDifferencePass) -> bool {
    matches!(pass, DoubleDifferencePass::Iteration(_))
}

/// The baseline length constraint. C: `constbl`, `src/rtkpos.c:1118-1156`, called after all
/// groups when `baseline[0]>0.0` (1431). The residual is the length of the options minus the
/// length of the baseline from the position states of the pass (1146); the variance is the
/// square of the sigma of the options (1151). The row, with the coefficients `b[i]/bb` of
/// the three position states (1147-1149), is made only in a pass of the iteration loop (C
/// `H` is NULL in the post-fit pass).
///
/// The check of the variance of the position (1135-1144) only writes a trace line in C (the
/// `return 0` is commented out), so it is not ported: the row is made at any variance. When
/// the position states equal the base position (`bb` = 0.0) there is no row and no baseline
/// residual: a zero vector has no direction for the coefficients. C divides by `bb` there
/// and makes NaN (1146-1148). KD-RK13 of the module documentation of `rtklib2_core::rtk`.
fn baseline_constraint(
    input: &DoubleDifferenceInput,
    pass: DoubleDifferencePass,
) -> Option<(BaselineResidual, Option<Measurement>)> {
    let constraint = input.options.baseline.filter(|c| c.length > 0.0)?; // 1431
    let b = baseline_vector(input.states, input.base_position); // 1128-1131
    let bb = norm(&b); // 1132
    if bb == 0.0 {
        return None;
    }
    let residual = constraint.length - bb; // 1146
    let row = makes_rows(pass).then(|| Measurement {
        v: residual,
        h: b.iter()
            .enumerate()
            .map(|(i, x)| (StateKey::Position(i), x / bb)) // 1148
            .collect(),
    });
    let baseline = BaselineResidual {
        pass,
        residual,
        variance: constraint.sigma * constraint.sigma, // 1151
    };
    Some((baseline, row))
}

/// The satellite of the pair `j` for the check `validobs`: rover and base residual of the
/// slot, both not 0.0. C: `validobs`, `src/rtkpos.c:1088-1092`.
fn observed(input: &DoubleDifferenceInput, j: usize, frq: usize, code: bool) -> Option<(f64, f64)> {
    let &(iu, ir) = input.pairs.get(j)?;
    let rover = input.rover.get(iu)?.residual(code, frq)?;
    let base = input.base.get(ir)?.residual(code, frq)?;
    (rover != 0.0 && base != 0.0).then_some((rover, base))
}

/// The index in `pairs` of the reference satellite of a group, if any. C: `src/rtkpos.c:1258-1266`.
///
/// It is the highest valid satellite without a slip flag ([`slot_flag`]); when every valid
/// satellite has a slip flag, the highest valid one. A tie goes to the later satellite (C
/// `>=`, 1264). C keeps a satellite with a slip flag when it is the first valid one and no
/// later satellite without a slip is as high, against its comment of 1262. Known difference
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
            Some(j) // 1264
        } else {
            best
        }
    };
    let (mut unslipped, mut any): (Option<usize>, Option<usize>) = (None, None);
    for (j, &(iu, _)) in input.pairs.iter().enumerate() {
        let satellite = input.records[iu].satellite;
        let system = satellite.system();
        if system_group(system) != group || system == System::Sbas {
            continue; // 1260
        }
        if observed(input, j, frq, code).is_none() {
            continue; // 1261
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

/// The loop variables of one `(group, slot, kind)` of `ddres`.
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

/// The body of the loop over `j` of `ddres` (`src/rtkpos.c:1269-1425`) for the reference
/// `i`, the other satellite `j`, the slot and kind, and the system group. `None` when C
/// skips the satellite or rejects the double difference.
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
        return None; // 1270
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
        return None; // 1275
    }
    if system_group(sat_j.system()) != group {
        return None; // 1276
    }
    // The variance factor of each satellite comes from the two frequencies of its rover
    // record (`varerr` gets the rover record, 1387 and 1391). A satellite with a frequency here
    // has a combination (`zdres_sat` sets the frequency 1.0 only with one, 973-988).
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
        observed(input, j, frq, code)?, // 1277
    );
    // 1285-1286
    let mut v = (yu_i - yr_i) - (yu_j - yr_j);
    let (unit_i, unit_j) = (
        input.rover[iu_i].look.map_or([0.0; 3], |look| look.unit),
        input.rover[iu_j].look.map_or([0.0; 3], |look| look.unit),
    );
    // 1291: the coefficients of the position
    let mut h: Vec<(StateKey, f64)> = unit_i
        .iter()
        .zip(&unit_j)
        .enumerate()
        .map(|(k, (ei, ej))| (StateKey::Position(k), -ei + ej))
        .collect();
    // The ionosphere terms (1294-1303): `ionosphere` has one entry for each pair, and none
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
    // The troposphere terms (1304-1312), for code and phase rows: `troposphere` has one entry
    // for each pair, and none with the model troposphere.
    if let (Some(factor_i), Some(factor_j)) = (troposphere.get(i), troposphere.get(j)) {
        add_troposphere_terms((&mut v, &mut h), options, (factor_i, factor_j));
    }
    let (key_i, key_j) = (StateKey::Bias(frq, sat_i), StateKey::Bias(frq, sat_j));
    if !code {
        if options.ionosphere == RtkIonosphere::IonoFree {
            // 1326-1331: the biases are in m
            v -= input.states.value(key_i) - input.states.value(key_j);
            h.push((key_i, IONO_FREE_BIAS_COEFFICIENT));
            h.push((key_j, -IONO_FREE_BIAS_COEFFICIENT));
        } else {
            // 1313-1325
            v -= CLIGHT / freq_i * input.states.value(key_i)
                - CLIGHT / freq_j * input.states.value(key_j);
            h.push((key_i, CLIGHT / freq_i));
            h.push((key_j, -CLIGHT / freq_j));
        }
    }
    // 1336-1358: the GLONASS and SBAS terms subtract icbias terms that are 0.0 here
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
        slot[frq] = nonzero(v); // 1361-1362
    }
    // SQR(std[0]) of each satellite: the start variance of its bias (KD-RK16)
    let start_variance =
        |index: usize| bias_start_variance(&input.records[index], options, input.nav);
    let new_bias = input.states.variance(key_i) == start_variance(iu_i)
        || input.states.variance(key_j) == start_variance(iu_j);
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
        track.valid[frq] = false; // 1376
        track.reject_count[frq] = track.reject_count[frq].wrapping_add(1); // 1377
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
        // 1393-1394 read only the rover record and the slot `frq`: here each receiver with
        // the flag adds the variance, also for the second slot of the combination (KD-RK9 and
        // KD-RK10 of the module documentation of `rtklib2_core::rtk`)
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
    if !code {
        // 1397-1400: valid only with phase data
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
