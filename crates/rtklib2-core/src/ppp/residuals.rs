// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The residuals of the PPP engine: a phase row and a code row for each satellite, of the
//! ionosphere-free combination or of each frequency slot, their variances and the outlier
//! tests.

use super::corrections::corrections;
use super::ionosphere::slant;
use super::slip::{bias_slots, combination, slot_values};
use super::track::Tracks;
use super::update::{clock_index, position, troposphere_key};
use super::{PppEvent, PppIonosphere, PppOptions, PppTroposphere};
use crate::atmos::{mops_delay, niell_mapping, saastamoinen_delay};
use crate::attitude::phase_windup;
use crate::consts::{CLIGHT, FREQL1};
use crate::coord::{EcefPosition, Geodetic, ecef_to_geodetic};
use crate::ephemeris::{Navigation, SatState};
use crate::geometry::{azimuth_elevation, geometric_distance};
use crate::math;
use crate::rtk::ResidualKind;
use crate::rtk::filter::Measurement;
use crate::rtk::slip::slot_frequency;
use crate::rtk::state::{ObsRecord, StateKey, States};
use crate::sat::System;
use crate::spp::{error_factor, is_excluded, snr_power_term};
use crate::time::Time;
use alloc::vec::Vec;
use core::f64::consts::FRAC_PI_2;

/// Relative humidity of the Saastamoinen model. This and the other values of this module
/// are RTKLIB-EX values.
const HUMIDITY: f64 = 0.7;
/// Error of the Saastamoinen model (m).
const SAASTAMOINEN_ERROR: f64 = 0.3;
/// Error of the estimated troposphere (m).
const ESTIMATE_ERROR: f64 = 0.01;
/// The standard deviation of the phase of the receiver counts with this factor.
const PHASE_DEVIATION_FACTOR: f64 = 0.2;
/// The variance of the combination is this factor times the one of one measurement.
const COMBINATION_FACTOR: f64 = 3.0 * 3.0;
/// The error factor of the third frequency slot of GPS and QZSS.
const THIRD_SLOT_FACTOR: f64 = 10.0;
/// Added to the variance of a GLONASS code (m^2): the bias between the channels.
const GLONASS_CODE_VARIANCE: f64 = 0.6 * 0.6;
/// In the first round of an epoch the limit of a residual before the update is this much
/// larger.
const FIRST_ROUND_FACTOR: f64 = 1000.0;
/// A residual after the update above this many standard deviations is an outlier.
const POST_FIT_THRESHOLD: f64 = 4.0;

/// Which residuals are computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pass {
    /// Before the measurement update of a round; rounds count from 0.
    Predicted(usize),
    /// After the measurement update of a round.
    Updated(usize),
}

/// The data of one epoch that the rounds read.
pub(super) struct EpochData<'a> {
    /// The time of the single point position: that of the attitude of the satellites.
    pub(super) time: Time,
    pub(super) records: &'a [ObsRecord],
    /// The satellite state of each record.
    pub(super) satellites: &'a [Option<SatState>],
    pub(super) options: &'a PppOptions,
    pub(super) nav: &'a Navigation,
    /// The displacement of the station by the tides (m, ECEF): added to the position of
    /// the states.
    pub(super) tide: [f64; 3],
    /// The code delay (m) of the states before the first measurement update of the epoch.
    pub(super) code_delay: f64,
}

/// The rows of one pass.
#[derive(Debug, Default)]
pub(super) struct Residuals {
    pub(super) rows: Vec<Measurement>,
    /// The variance of each row (m^2).
    pub(super) variances: Vec<f64>,
    /// After the update: no residual is an outlier.
    pub(super) accepted: bool,
}

/// A large residual after the update.
struct Large {
    record: usize,
    slot: usize,
    kind: usize, // 0 phase, 1 code
    residual: f64,
}

/// The troposphere delay of a satellite: the delay (m), its variance and the coefficients
/// of the states.
struct Troposphere {
    delay: f64,
    variance: f64,
    partials: [Option<(StateKey, f64)>; 3],
}

fn troposphere(
    time: Time,
    geodetic: &Geodetic,
    azel: [f64; 2],
    states: &States,
    options: &PppOptions,
) -> Troposphere {
    let mut partials = [None; 3];
    let (delay, variance) = match options.troposphere {
        PppTroposphere::Saastamoinen => (
            saastamoinen_delay(geodetic, azel[1], HUMIDITY),
            SAASTAMOINEN_ERROR * SAASTAMOINEN_ERROR,
        ),
        PppTroposphere::Mops => mops_delay(time, geodetic, azel[1]).unwrap_or((0.0, 0.0)),
        PppTroposphere::EstimateZenith | PppTroposphere::EstimateZenithAndGradient => {
            let zenith = states.value(troposphere_key(0));
            let hydrostatic = saastamoinen_delay(geodetic, FRAC_PI_2, 0.0);
            let (dry, mut wet) = niell_mapping(time, geodetic, azel[1]);
            if options.troposphere == PppTroposphere::EstimateZenithAndGradient && azel[1] > 0.0 {
                let cot = 1.0 / math::tan(azel[1]);
                let north = wet * cot * math::cos(azel[0]);
                let east = wet * cot * math::sin(azel[0]);
                wet += north * states.value(troposphere_key(1))
                    + east * states.value(troposphere_key(2));
                partials[1] = Some((troposphere_key(1), north * (zenith - hydrostatic)));
                partials[2] = Some((troposphere_key(2), east * (zenith - hydrostatic)));
            }
            partials[0] = Some((troposphere_key(0), wet));
            (
                dry * hydrostatic + wet * (zenith - hydrostatic),
                ESTIMATE_ERROR * ESTIMATE_ERROR,
            )
        }
    };
    Troposphere {
        delay,
        variance,
        partials,
    }
}

/// The variance of a phase (`code` false) or code measurement of slot `f` (m^2).
pub(super) fn measurement_variance(
    options: &PppOptions,
    record: &ObsRecord,
    elevation: f64,
    f: usize,
    code: bool,
) -> f64 {
    let sine = math::sin(elevation);
    let mut factor = if code { options.error_ratio[f] } else { 1.0 };
    if factor <= 0.0 {
        factor = options.error_ratio[0];
    }
    let system = record.satellite.system();
    factor *= error_factor(system);
    if f == 2 && matches!(system, System::Gps | System::Qzss) {
        factor *= THIRD_SLOT_FACTOR;
    }
    let a = factor * options.phase_error;
    let b = factor * options.phase_error_elevation;
    let mut variance = a * a + b * b / sine / sine;
    if options.snr_error > 0.0 {
        let e = factor * options.snr_error;
        let snr = record.snr[f].unwrap_or(0.0);
        variance += e * e * snr_power_term(options.snr_max, snr);
    }
    if options.receiver_error > 0.0 {
        let deviation = if code {
            options.receiver_error * f64::from(record.pseudorange_std[f])
        } else {
            options.receiver_error * f64::from(record.phase_std[f]) * PHASE_DEVIATION_FACTOR
        };
        variance += deviation * deviation;
    }
    if options.ionosphere == PppIonosphere::IonoFree {
        variance * COMBINATION_FACTOR
    } else {
        variance
    }
}

/// The residuals of `states` for `pass`. A record that is out, or whose residual before the
/// update is too large, is set in `excluded` and stays out for the rest of the epoch; after
/// the update the record with the largest residual above the limit is set out too. The
/// residuals and the use of each satellite are written to its track.
pub(super) fn residuals(
    data: &EpochData,
    pass: Pass,
    states: &States,
    tracks: &mut Tracks,
    excluded: &mut [bool],
    events: &mut Vec<PppEvent>,
) -> Residuals {
    let options = data.options;
    for (_, track) in tracks.iter_mut() {
        track.valid = Default::default();
    }
    let mut out = Residuals {
        accepted: true,
        ..Residuals::default()
    };
    let mut large: Vec<Large> = Vec::new();
    let mut place = position(states);
    for (value, add) in place.iter_mut().zip(data.tide) {
        *value += add;
    }
    let place = EcefPosition::from_raw(place);
    let geodetic = ecef_to_geodetic(&place);
    let pairs = data
        .records
        .iter()
        .zip(data.satellites)
        .zip(excluded.iter_mut());
    for (index, ((record, satellite), excluded)) in pairs.enumerate() {
        let id = record.satellite;
        let look = satellite.as_ref().and_then(|state| {
            let (range, unit) = geometric_distance(&state.position, &place)?;
            let (azimuth, elevation) = azimuth_elevation(&geodetic, &unit);
            (elevation >= options.elevation_mask).then_some((
                state,
                range,
                unit,
                [azimuth, elevation],
            ))
        });
        let track = tracks.track_mut(id);
        let used = look.filter(|(state, ..)| {
            let unhealthy =
                !options.included_satellites.contains(&id) && is_excluded(id.system(), state);
            track.spp_valid && !unhealthy && !*excluded
        });
        let Some((state, range, unit, azel)) = used else {
            *excluded = true;
            continue;
        };
        let troposphere = troposphere(record.time, &geodetic, azel, states, options);
        let mut shift = corrections(record, state, place, azel, options, data.nav);
        if options.phase_windup {
            // without an attitude the satellite has no rows, and is not set out
            let velocity = state.velocity;
            let Some(cycles) =
                phase_windup(data.time, state.position, velocity, place, track.windup)
            else {
                continue;
            };
            track.windup = cycles;
            shift.windup = cycles;
        }
        let Some(ionosphere) = slant(id, record.time, data.nav, &geodetic, azel, states, options)
        else {
            continue;
        };
        let combined = options.ionosphere == PppIonosphere::IonoFree;
        let values = if combined {
            let (phase, code) = combination(record, options, data.nav, azel[1], &shift);
            let mut values = [[0.0; 2]; 4];
            values[0] = [phase, code];
            values
        } else {
            let slots = slot_values(record, options, data.nav, azel[1], &shift);
            core::array::from_fn(|f| [slots.phase[f], slots.code[f]])
        };
        let clock = StateKey::Clock(clock_index(id.system()));
        let rows = (0..bias_slots(options)).flat_map(|f| [(f, 0), (f, 1)]);
        for (f, kind) in rows {
            let measured = values[f][kind];
            if measured == 0.0 {
                continue;
            }
            // the factor of the slant L1 delay in this row
            let scale = match slot_frequency(record, f, data.nav) {
                _ if combined => 0.0,
                Some(frequency) if frequency != 0.0 => {
                    let ratio = FREQL1 / frequency;
                    ratio * ratio * [-1.0, 1.0][kind]
                }
                _ => continue,
            };
            let mut h: Vec<(StateKey, f64)> = unit
                .as_array()
                .iter()
                .enumerate()
                .map(|(i, e)| (StateKey::Position(i), -e))
                .collect();
            h.push((clock, 1.0));
            h.extend(troposphere.partials.iter().flatten());
            h.extend(ionosphere.partial.map(|(key, m)| (key, scale * m)));
            // the third slot has its own code delay
            let mut delay = 0.0;
            if !combined && f == 2 && kind == 1 {
                // RTKLIB-EX takes the delay of before the update, also after it
                delay = data.code_delay;
                h.push((StateKey::CodeDelay, 1.0));
            }
            let mut bias = 0.0;
            if kind == 0 {
                let key = StateKey::Bias(f, id);
                bias = states.value(key);
                if bias == 0.0 {
                    continue;
                }
                h.push((key, 1.0));
            }
            let model = range + states.value(clock) - CLIGHT * state.clock_bias
                + troposphere.delay
                + scale * ionosphere.delay
                + delay
                + bias;
            let residual = measured - model;
            let stored = if kind == 0 {
                &mut track.phase_residual[f]
            } else {
                &mut track.code_residual[f]
            };
            *stored = Some(residual);
            let elevation = azel[1];
            let mut variance = measurement_variance(options, record, elevation, f, kind == 1);
            variance += troposphere.variance + scale * scale * ionosphere.variance + state.variance;
            if id.system() == System::Glonass && kind == 1 {
                variance += GLONASS_CODE_VARIANCE;
            }
            let limit = [options.max_innovation_phase, options.max_innovation_code][kind];
            let kind_of_row = [ResidualKind::Phase, ResidualKind::Code][kind];
            if let Pass::Predicted(round) = pass {
                let factor = if round == 0 { FIRST_ROUND_FACTOR } else { 1.0 };
                if limit > 0.0 && residual.abs() > factor * limit {
                    *excluded = true;
                    track.reject_count[f] = track.reject_count[f].wrapping_add(1);
                    events.push(PppEvent::OutlierRejected {
                        round,
                        after_update: false,
                        satellite: id,
                        frequency: f,
                        kind: kind_of_row,
                        residual,
                    });
                    continue;
                }
            } else if residual.abs() > math::sqrt(variance) * POST_FIT_THRESHOLD {
                large.push(Large {
                    record: index,
                    slot: f,
                    kind,
                    residual,
                });
            }
            if kind == 0 {
                track.valid[f] = true;
            }
            out.rows.push(Measurement { v: residual, h });
            out.variances.push(variance);
        }
    }
    if let Pass::Updated(round) = pass {
        // the first of the largest residuals
        let worst = large.into_iter().reduce(|worst, next| {
            if next.residual.abs() > worst.residual.abs() {
                next
            } else {
                worst
            }
        });
        if let Some(worst) = worst {
            out.accepted = false;
            events.push(PppEvent::OutlierRejected {
                round,
                after_update: true,
                satellite: data.records[worst.record].satellite,
                frequency: worst.slot,
                kind: [ResidualKind::Phase, ResidualKind::Code][worst.kind],
                residual: worst.residual,
            });
            excluded[worst.record] = true;
            // RTKLIB-EX counts it under the row kind, not under the frequency slot
            let track = tracks.track_mut(data.records[worst.record].satellite);
            track.reject_count[worst.kind] = track.reject_count[worst.kind].wrapping_add(1);
        }
    }
    out
}
