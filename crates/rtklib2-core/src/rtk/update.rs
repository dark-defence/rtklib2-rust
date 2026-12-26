// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The time update of the states of the RTK engine: the position, the phase biases and the
//! whole state set.
//!
//! [`update_position`] moves the position, velocity and acceleration states to the new
//! epoch (or sets them from the single point solution). [`update_biases`] detects the
//! cycle slips (the module `slip`), adds the process noise to the phase biases, resets
//! them after a slip, an outlier or an outage, corrects the common offset of the biases
//! and starts the biases of new satellites. [`update_states`] calls them in the order of
//! RTKLIB-EX, with the ionosphere update and the troposphere update of `atmosphere`
//! between them when the ionosphere or the troposphere is estimated.
//!
//! With [`AmbiguityMode::Instantaneous`] every held phase bias is removed before each
//! epoch and a slip or two rejected double differences reset nothing. No lock count is set
//! here then.
//!
//! In the mode `Dgps` the bias update does not run; in the mode `Fixed` the position update
//! sets the known rover position. Not part of the engine: the moving base.
//!
//! With the ionosphere-free combination ([`RtkIonosphere::IonoFree`]) the bias update has one
//! frequency, a slip of the second slot of the combination resets the bias, and the
//! approximate bias is made from both slots, in m; the noise and the start variance of a
//! bias are the options in cycles times the length of one cycle of the combination (KD-RK16
//! of the module documentation of `rtklib2_core::rtk`).
//!
//! # Structural changes with equal results
//!
//! These are no known differences: the results are equal to C. The reasons:
//!
//! * C loops over all satellites for the outage counters. The port loops over the existing
//!   tracks ([`Tracks`]). A held bias always has a track, because a bias starts only in
//!   `update_biases` for a common satellite and its track is made first. A satellite
//!   without a track has the counters that `Tracks::track_mut` gives when the track is
//!   made, the same as C has for a satellite that never had a bias.
//! * C adds the offset to every state of a frequency with a value that is not 0.0. The port
//!   loops over the held keys of the frequency with a value that is not 0.0: the same
//!   states. A state with the value 0.0 keeps its variance in the store, so the code
//!   tests the value where C tests it.
//! * The transition writes back only the entries that touch a position state.
//!   The other entries are sums of one term `1*P` and terms `0*P` in C, equal to the input
//!   for a finite `P`.

use super::atmosphere::{update_ionosphere, update_troposphere};
use super::residuals::GLONASS_BIAS_FREQUENCIES;
use super::slip::{
    IonoFreeCombination, LLI_HALFC, LLI_SLIP, bias_noise_scale, bias_start_variance,
    detect_code_change, detect_doppler, detect_geometry_free, detect_loss_of_lock,
    single_difference, slip_slots, slot_flag, slot_frequency, state_frequencies, track_for,
};
use super::state::{ObsRecord, StateKey, States, Tracks};
use super::{
    AmbiguityMode, GlonassAmbiguity, RtkEvent, RtkIonosphere, RtkMode, RtkOptions, RtkTroposphere,
};
use crate::consts::{CLIGHT, RE_WGS84};
use crate::coord::{EcefPosition, covariance_to_ecef, ecef_to_geodetic, norm, sum_products};
use crate::ephemeris::Navigation;
use crate::sat::{Satellite, System};
use alloc::vec::Vec;

/// A position with a norm up to this value (m) is not set: half of the earth radius. It is
/// used in the position update and in the zero differences. RTKLIB-EX value.
pub(super) const MIN_POSITION_NORM: f64 = RE_WGS84 / 2.0;
/// Initial variance of the receiver position (m^2). RTKLIB-EX value.
const VAR_POS: f64 = 30.0 * 30.0;
/// Variance of the known receiver position of the fixed mode (m^2): (0.1 mm)^2.
/// RTKLIB-EX value.
const VAR_POS_FIX: f64 = 1E-4 * 1E-4;
/// Initial variance of the receiver velocity ((m/s)^2). RTKLIB-EX value.
const VAR_VEL: f64 = 10.0 * 10.0;
/// Initial variance of the receiver acceleration ((m/s^2)^2). RTKLIB-EX value.
const VAR_ACC: f64 = 10.0 * 10.0;
/// Initial value of the acceleration (m/s^2). RTKLIB-EX value.
const INITIAL_ACCELERATION: f64 = 1E-6;
/// Value of the velocity at the restart of a static start (m/s). RTKLIB-EX value.
const INITIAL_VELOCITY: f64 = 1E-6;
/// Number of the position states, of the velocity states ends at 6 and of the
/// acceleration states at 9.
pub(super) const POSITION_STATES: usize = 3;
const VELOCITY_END: usize = 6;
const ACCELERATION_END: usize = 9;
/// The mean variance of the position is the sum of 3 variances divided by 3.0. RTKLIB-EX value.
const POSITION_VARIANCE_COUNT: f64 = 3.0;
/// Clears `LLI_SLIP` and `LLI_HALFC` and keeps the saved LLI bits (mask 0xFC).
const CLEAR_SLIP_MASK: u8 = !(LLI_SLIP | LLI_HALFC);
/// A phase bias is reset after a slip or after this number of rejected double differences.
/// RTKLIB-EX value.
const MAX_REJECTS: u32 = 2;

/// The inputs of the time update of one epoch.
pub(super) struct TimeUpdate<'a> {
    /// Time since the last epoch (s), negative in a backward run.
    pub(super) tt: f64,
    /// The single point solution of the rover, position then velocity (ECEF).
    pub(super) solution: &'a [f64; 6],
    /// The mode in use.
    pub(super) mode: RtkMode,
    /// The base position (ECEF).
    pub(super) base_position: &'a EcefPosition,
    /// The observation records of the rover and the base.
    pub(super) obs: &'a [ObsRecord],
    /// The index in `obs` of the rover record of each common satellite.
    pub(super) rover: &'a [usize],
    /// The index in `obs` of the base record of each common satellite, in the same order.
    pub(super) base: &'a [usize],
    /// The navigation data (the GLONASS channels).
    pub(super) nav: &'a Navigation,
    /// The options.
    pub(super) options: &'a RtkOptions,
    /// The value and the variance of the GLONASS bias states of the last fix, for the first
    /// two frequencies, when the engine holds them: after
    /// [`AmbiguityOptions::min_fixed_epochs`](super::AmbiguityOptions::min_fixed_epochs)
    /// fixed epochs in a row.
    pub(super) fixed_glonass_bias: Option<[(f64, f64); GLONASS_BIAS_FREQUENCIES]>,
}

impl TimeUpdate<'_> {
    /// The satellite of the rover record of each common satellite, in order.
    pub(super) fn satellites(&self) -> Vec<Satellite> {
        self.rover.iter().map(|&u| self.obs[u].satellite).collect()
    }
}

/// Added to the start value of a GLONASS bias (m for each step of the channel number): a
/// state with the value 0 is not in use, RTKLIB-EX value.
const GLONASS_BIAS_OFFSET: f64 = 1e-6;

/// The key of the phase bias of a frequency and a satellite.
fn bias_key(frequency: usize, satellite: Satellite) -> StateKey {
    StateKey::Bias(frequency, satellite)
}

/// The position states.
pub(super) fn position(states: &States) -> [f64; 3] {
    [0, 1, 2].map(|i| states.value(StateKey::Position(i)))
}

/// The baseline vector from the base position to the position states (m): rover minus base.
pub(super) fn baseline_vector(states: &States, base_position: &EcefPosition) -> [f64; 3] {
    let mut diff = [0.0; 3];
    for (out, (x, rb)) in diff
        .iter_mut()
        .zip(position(states).iter().zip(base_position.as_array()))
    {
        *out = x - rb;
    }
    diff
}

/// The length of the baseline from the position states to the base position (m).
pub(super) fn baseline_length(states: &States, base_position: &EcefPosition) -> f64 {
    norm(&baseline_vector(states, base_position))
}

/// Sets the position from the single point solution, with the variance `VAR_POS`.
fn set_position(states: &mut States, solution: &[f64; 6]) {
    for (i, value) in solution.iter().enumerate().take(POSITION_STATES) {
        states.init(StateKey::Position(i), *value, VAR_POS);
    }
}

/// Sets the velocity from the single point solution and the acceleration to 1E-6.
fn set_motion(states: &mut States, solution: &[f64; 6]) {
    for (i, value) in solution.iter().enumerate().skip(POSITION_STATES) {
        states.init(StateKey::Position(i), *value, VAR_VEL);
    }
    set_acceleration(states);
}

/// Sets the acceleration to 1E-6.
fn set_acceleration(states: &mut States) {
    for i in VELOCITY_END..ACCELERATION_END {
        states.init(StateKey::Position(i), INITIAL_ACCELERATION, VAR_ACC);
    }
}

/// Starts the states again for the static phase of a static start: the position from the
/// single point solution and, with dynamics, a velocity and an acceleration of 1E-6, not the
/// velocity of the single point solution.
pub(super) fn restart_static_states(states: &mut States, solution: &[f64; 6], dynamics: bool) {
    set_position(states, solution);
    if !dynamics {
        return;
    }
    for i in POSITION_STATES..VELOCITY_END {
        states.init(StateKey::Position(i), INITIAL_VELOCITY, VAR_VEL);
    }
    set_acceleration(states);
}

/// The columns of the row `key` of the transition matrix `F`, in the order of the columns:
/// `F[i,i]=1`, `F[i,i+3]=tt` for `i<6`, `F[i,i+6]=a` for `i<3` with the acceleration term.
/// Only these entries are listed. The other entries of `F` are exactly 0.0, and the port
/// skips their terms in the sums: for a finite `P` and `x` such a term is `0.0*p`, which is
/// +0.0 or -0.0 and does not change a sum that starts at +0.0, so the bits of the result
/// are equal to C. A `P` or `x` that is not finite is the known difference D20 of the
/// module documentation of `rtklib2_core::rtk`.
fn transition_row(key: StateKey, tt: f64, acceleration_term: Option<f64>) -> Vec<(StateKey, f64)> {
    let mut row = alloc::vec![(key, 1.0)];
    if let StateKey::Position(i) = key {
        if i < VELOCITY_END {
            row.push((StateKey::Position(i + POSITION_STATES), tt));
        }
        if let Some(a) = acceleration_term.filter(|_| i < POSITION_STATES) {
            row.push((StateKey::Position(i + VELOCITY_END), a));
        }
    }
    row
}

/// Time update of the position, velocity and acceleration.
///
/// In the mode `Fixed` each call sets the three position states to
/// [`RtkOptions::rover_position`](super::RtkOptions::rover_position) with the variance
/// `VAR_POS_FIX` and does nothing else; the engine refuses that mode without the position.
/// In the other modes, with the first call (the norm of the position state is at most half
/// of the earth radius) the position is set from `solution` with the variance `VAR_POS`,
/// and with dynamics the velocity and the acceleration too. A static solution (also the
/// static phase of a
/// static start: `mode` is the mode in use) returns then; a kinematic one without
/// dynamics sets the position again at every call. With dynamics the states are reset when
/// the mean variance of the position is above `VAR_POS` (event `PositionReset`), else the
/// transition `x=F*x`, `P=F*P*F'` runs with the added process noise of the acceleration.
pub(super) fn update_position(
    states: &mut States,
    tt: f64,
    solution: &[f64; 6],
    mode: RtkMode,
    options: &RtkOptions,
    events: &mut Vec<RtkEvent>,
) {
    if mode == RtkMode::Fixed {
        if let Some(known) = &options.rover_position {
            for (i, value) in known.as_array().iter().enumerate() {
                states.init(StateKey::Position(i), *value, VAR_POS_FIX);
            }
        }
        return;
    }
    // initialize the position for the first epoch
    if norm(&position(states)) <= MIN_POSITION_NORM {
        set_position(states, solution);
        if options.dynamics {
            set_motion(states, solution);
        }
    }
    // static mode
    if matches!(mode, RtkMode::Static | RtkMode::StaticStart) {
        return;
    }
    // kinematic mode without dynamics
    if !options.dynamics {
        set_position(states, solution);
        return;
    }
    // check the variance of the estimated position
    let mut var = 0.0;
    for i in 0..POSITION_STATES {
        var += states.variance(StateKey::Position(i));
    }
    var /= POSITION_VARIANCE_COUNT;
    if var > VAR_POS {
        // reset the position with a large variance
        set_position(states, solution);
        set_motion(states, solution);
        events.push(RtkEvent::PositionReset { variance: var });
        return;
    }
    // the valid states; the keys are in the index order of RTKLIB-EX
    let keys = states.transition_keys(ACCELERATION_END);
    // the acceleration term only when the filter is converged; order of the operations:
    // sign(tt) * tt * tt / 2, with the sign +1 for tt >= 0 and -1 else
    let acceleration_term = (var < options.position_variance_limit).then(|| {
        let sign = if tt >= 0.0 { 1.0 } else { -1.0 };
        sign * (tt * tt) / 2.0
    });
    // the rows of F as terms with the index of the column in `keys`
    let rows: Vec<Vec<(usize, f64)>> = keys
        .iter()
        .map(|key| {
            transition_row(*key, tt, acceleration_term)
                .into_iter()
                .filter_map(|(k, c)| keys.binary_search(&k).ok().map(|col| (col, c)))
                .collect()
        })
        .collect();
    let n = keys.len();
    let x: Vec<f64> = keys.iter().map(|k| states.value(*k)).collect();
    // x = F x: xp[i] = sum_k F[i,k]*x[k]
    let xp: Vec<f64> = rows
        .iter()
        .map(|row| sum_products(row.iter().map(|(k, c)| c * x[*k])))
        .collect();
    // FP = F P: FP[i,j] = sum_k F[i,k]*P[k,j]; for the position rows this is
    // ((1*P[i,j])+tt*P[i+3,j])+a*P[i+6,j] in the order of the terms of RTKLIB-EX
    let p = |a: usize, b: usize| states.covariance(keys[a], keys[b]);
    let fp: Vec<f64> = (0..n * n)
        .map(|ij| {
            let (i, j) = (ij / n, ij % n);
            sum_products(rows[i].iter().map(|(k, c)| c * p(*k, j)))
        })
        .collect();
    // P = FP F': P[i,j] = sum_k FP[i,k]*F[j,k], the same order of the terms
    let pn: Vec<f64> = (0..n * n)
        .map(|ij| {
            let (i, j) = (ij / n, ij % n);
            sum_products(rows[j].iter().map(|(k, c)| fp[i * n + *k] * c))
        })
        .collect();
    // write back. A row and column outside the position states is the identity
    // in F and does not change: only entries that touch a position state are written.
    let is_position = |key: &StateKey| matches!(key, StateKey::Position(_));
    for (i, key_i) in keys.iter().enumerate() {
        if is_position(key_i) {
            states.set_value(*key_i, xp[i]);
        }
        for (j, key_j) in keys.iter().enumerate() {
            if is_position(key_i) || is_position(key_j) {
                states.set_covariance(*key_i, *key_j, pn[i * n + j]);
            }
        }
    }
    // process noise added to only the acceleration, P = P + Q
    let q_horizontal =
        options.acceleration_noise_horizontal * options.acceleration_noise_horizontal * tt.abs();
    let q_vertical =
        options.acceleration_noise_vertical * options.acceleration_noise_vertical * tt.abs();
    let q = [
        [q_horizontal, 0.0, 0.0],
        [0.0, q_horizontal, 0.0],
        [0.0, 0.0, q_vertical],
    ];
    let pos = ecef_to_geodetic(&EcefPosition::from_raw(position(states)));
    let qv = covariance_to_ecef(&pos, &q);
    for (i, row) in qv.iter().enumerate() {
        for (j, noise) in row.iter().enumerate() {
            let a = StateKey::Position(VELOCITY_END + i);
            let b = StateKey::Position(VELOCITY_END + j);
            states.set_covariance(a, b, states.covariance(a, b) + noise);
        }
    }
}

/// Time update of the phase biases and the cycle slip detection.
///
/// With [`AmbiguityMode::Instantaneous`] the steps below change: every held bias is removed
/// (no event, the outage counter goes on), no slip and no rejected row resets one, and no
/// lock count is set.
///
/// The cleared slip slots and the detectors use [`slip_slots`]: the used frequencies
/// and, with the ionosphere-free combination, also its second slot (KD-RK5 of
/// the module documentation of `rtklib2_core::rtk`). The second slot uses the number
/// of used frequencies. The half-cycle flags and the frequency loop use
/// [`state_frequencies`], which is 1 with [`RtkIonosphere::IonoFree`].
///
/// For every common satellite the slip bits 0-1 are cleared and the detectors run. Then,
/// for each frequency: the outage counter of every satellite grows and a held bias is
/// removed above `max_outage` (event `OutageReset`); the process noise is added to the bias
/// of every common satellite and the bias is reset after a slip or two rejected double
/// differences; with the ionosphere-free combination a slip of the second slot resets it
/// too; an approximate bias from phase minus code is estimated for each common satellite,
/// in cycles, or in m with the ionosphere-free combination from both slots, with the
/// frequencies of the rover record; the held biases are moved by the mean offset; a new
/// bias is started where there is none. At its end the call counter of the tracks grows by
/// one.
///
/// The noise and the start variance of a bias use the options `bias_noise` and
/// `bias_std` in cycles; with the ionosphere-free combination they are multiplied by the
/// length of one cycle of the combination (`bias_noise_scale`, `bias_start_variance`). For the
/// noise of a satellite whose rover record has no combination, the length is the one that its
/// track kept from the last record with one. Known difference KD-RK16 of the module
/// documentation of `rtklib2_core::rtk`.
pub(super) fn update_biases(
    states: &mut States,
    tracks: &mut Tracks,
    input: &TimeUpdate,
    events: &mut Vec<RtkEvent>,
) {
    let options = input.options;
    // the used frequencies in the slip tests, the state frequencies in the loops of the biases
    let nf = state_frequencies(options);
    let iono_free = options.ionosphere == RtkIonosphere::IonoFree;
    let instantaneous = options.ambiguity.mode == AmbiguityMode::Instantaneous;
    let tt = input.tt;
    let pairs: Vec<(&ObsRecord, &ObsRecord)> = input
        .rover
        .iter()
        .zip(input.base)
        .map(|(u, r)| (&input.obs[*u], &input.obs[*r]))
        .collect();
    let satellites = input.satellites();
    // clear the cycle slips (the used slots; with the combination also its second
    // slot, KD-RK5 of the module documentation of `rtklib2_core::rtk`)
    for satellite in &satellites {
        let track = track_for(tracks, *satellite, options);
        for f in slip_slots(options, satellite.system()) {
            track.slip[f] &= CLEAR_SLIP_MASK;
        }
    }
    // detect a cycle slip by the Doppler and the phase difference
    detect_doppler(tracks, input.obs, input.rover, options, events);
    detect_doppler(tracks, input.obs, input.base, options, events);
    for (rover, base) in &pairs {
        let track = track_for(tracks, rover.satellite, options);
        // by the code change
        detect_code_change(track, rover, options, events);
        detect_code_change(track, base, options, events);
        // by the loss of lock indicator
        detect_loss_of_lock(track, rover, tt, options, events);
        detect_loss_of_lock(track, base, tt, options, events);
        // by the geometry-free phase jump
        detect_geometry_free(track, rover, base, input.nav, options, events);
        // update the half-cycle valid flag
        for (k, half) in track.half.iter_mut().enumerate().take(nf) {
            *half = (rover.lli[k] | base.lli[k]) & LLI_HALFC == 0;
        }
    }
    // the state frequencies
    for k in 0..nf {
        // expire the outage counter
        for (satellite, track) in tracks.iter_mut() {
            track.outage[k] = track.outage[k].wrapping_add(1);
            let reset = track.outage[k] > options.max_outage;
            let key = bias_key(k, *satellite);
            if instantaneous && states.value(key) != 0.0 {
                states.init(key, 0.0, 0.0);
            } else if reset && states.value(key) != 0.0 {
                states.init(key, 0.0, 0.0);
                events.push(RtkEvent::OutageReset {
                    satellite: *satellite,
                    frequency: k,
                    count: track.outage[k],
                });
                track.outage[k] = 0;
            }
            if reset && !instantaneous {
                track.lock[k] = options.min_lock.saturating_neg();
            }
        }
        // update the phase bias noise and check for cycle slips
        for (satellite, (rover, _)) in satellites.iter().zip(&pairs) {
            let key = bias_key(k, *satellite);
            let track = track_for(tracks, *satellite, options);
            // the option is in cycles, times the length of one cycle with the combination,
            // kept by the track for a record without one (KD-RK16 of the module
            // documentation of `rtklib2_core::rtk`)
            let noise = options.bias_noise * bias_noise_scale(track, rover, options, input.nav);
            states.add_variance(key, noise * noise * tt.abs());
            // a slip of the second slot of the combination counts too
            let slip = slot_flag(options, satellite.system(), k, LLI_SLIP, |slot| {
                track.slip[slot]
            });
            if instantaneous || (!slip && track.reject_count[k] < MAX_REJECTS) {
                continue;
            }
            // reset the bias after a slip or an outlier: the value is 0.0, the variance stays
            states.set_zero(key);
            track.reject_count[k] = 0;
            track.lock[k] = options.min_lock.saturating_neg();
            // the channel bias of GLONASS stays, that of SBAS starts again
            if satellite.system() != System::Glonass {
                track.channel_bias[k] = 0.0;
            }
        }
        // estimate the approximate phase bias by the phase difference minus the code
        // difference
        let mut bias = alloc::vec![0.0_f64; pairs.len()];
        let mut offset = 0.0;
        let mut j = 0_u32;
        for (b, (rover, base)) in bias.iter_mut().zip(&pairs) {
            if iono_free {
                // both slots, the frequencies of the rover record, the bias in m
                let Some(combination) = IonoFreeCombination::for_record(rover, options, input.nav)
                else {
                    continue; // a frequency is not above 0.0
                };
                let slot = combination.slot();
                let cp1 = single_difference(rover.phase[0], base.phase[0]);
                let cp2 = single_difference(rover.phase[slot], base.phase[slot]);
                let pr1 = single_difference(rover.pseudorange[0], base.pseudorange[0]);
                let pr2 = single_difference(rover.pseudorange[slot], base.pseudorange[slot]);
                if cp1 == 0.0 || cp2 == 0.0 || pr1 == 0.0 || pr2 == 0.0 {
                    continue;
                }
                // estimate the bias in m
                *b = combination.combine_cycles(cp1, cp2) - combination.combine(pr1, pr2);
            } else {
                // phase difference between rover and base in cycles
                let cp = single_difference(rover.phase[k], base.phase[k]);
                // pseudorange difference between rover and base in m
                let pr = single_difference(rover.pseudorange[k], base.pseudorange[k]);
                let Some(freqi) = slot_frequency(rover, k, input.nav) else {
                    continue; // no frequency
                };
                if cp == 0.0 || pr == 0.0 {
                    continue;
                }
                // estimate the bias in cycles: cp-pr*freqi/CLIGHT
                *b = cp - pr * freqi / CLIGHT;
            }
            let x = states.value(bias_key(k, rover.satellite));
            if x != 0.0 {
                offset += *b - x;
                j += 1;
            }
        }
        // correct the offset of the phase biases to keep the phase-code coherency;
        // this moves every held bias of the frequency, also of a satellite that is not common
        if j > 0 {
            let held: Vec<StateKey> = states
                .keys()
                .iter()
                .copied()
                .filter(|key| matches!(key, StateKey::Bias(f, _) if *f == k))
                .filter(|key| states.value(*key) != 0.0)
                .collect();
            for key in held {
                states.add_value(key, offset / f64::from(j));
            }
        }
        // set the initial states of the phase biases
        for ((rover, _), b) in pairs.iter().zip(&bias) {
            let key = bias_key(k, rover.satellite);
            if *b == 0.0 || states.value(key) != 0.0 {
                continue;
            }
            states.init(key, *b, bias_start_variance(rover, options, input.nav));
            if !instantaneous {
                let track = track_for(tracks, rover.satellite, options);
                track.lock[k] = options.min_lock.saturating_neg();
            }
        }
    }
    tracks.add_call();
}

/// Time update of the states: the position, then, with an estimated ionosphere, the
/// ionosphere, then, with an estimated troposphere, the troposphere, then, except in the
/// `Dgps` mode, the phase biases.
pub(super) fn update_states(
    states: &mut States,
    tracks: &mut Tracks,
    input: &TimeUpdate,
    events: &mut Vec<RtkEvent>,
) {
    // temporal update of the position, velocity and acceleration
    update_position(
        states,
        input.tt,
        input.solution,
        input.mode,
        input.options,
        events,
    );
    // the update of the ionosphere with the baseline length of the position states and the
    // base position; then the update of the troposphere, which does not read the baseline.
    // After them the receiver bias of GLONASS.
    if input.options.ionosphere == RtkIonosphere::Estimate {
        let baseline = baseline_length(states, input.base_position);
        update_ionosphere(
            states,
            tracks,
            &input.satellites(),
            input.tt,
            baseline,
            input.options,
        );
    }
    if input.options.troposphere != RtkTroposphere::Model {
        update_troposphere(states, input.tt, input.options);
    }
    if input.options.ambiguity.glonass == GlonassAmbiguity::AutoCalibration
        && input.options.systems.contains(&System::Glonass)
    {
        update_glonass_bias(states, input);
    }
    // the `Dgps` mode has no phase bias: no state, no slip test, no outage or lock count
    if input.mode != RtkMode::Dgps {
        update_biases(states, tracks, input, events);
    }
}

/// The time update of the receiver bias between the GLONASS channels, of both of the first two
/// frequencies, also with one frequency. A state with the value 0 starts at
/// [`AmbiguityOptions::glonass_bias`](super::AmbiguityOptions::glonass_bias) plus
/// [`GLONASS_BIAS_OFFSET`], else it takes the value and the variance of the last fix when
/// there are any, else its variance grows by the noise.
fn update_glonass_bias(states: &mut States, input: &TimeUpdate) {
    let ambiguity = &input.options.ambiguity;
    for f in 0..GLONASS_BIAS_FREQUENCIES {
        let key = StateKey::GlonassBias(f);
        if states.value(key) == 0.0 {
            let start = ambiguity.glonass_bias + GLONASS_BIAS_OFFSET;
            states.init(key, start, ambiguity.glonass_bias_variance);
        } else if let Some(fixed) = input.fixed_glonass_bias {
            let (value, variance) = fixed[f];
            states.init(key, value, variance);
        } else {
            let noise = ambiguity.glonass_bias_noise;
            states.add_variance(key, noise * noise * input.tt.abs());
        }
    }
}

#[cfg(test)]
mod tests;
