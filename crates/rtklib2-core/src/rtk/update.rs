// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The time update of the states of the RTK engine. C: `udpos`, `udbias` and `udstate`,
//! `src/rtkpos.c:483-569`, `805-928` and `930-959`.
//!
//! [`update_position`] moves the position, velocity and acceleration states to the new
//! epoch (or sets them from the single point solution). [`update_biases`] detects the
//! cycle slips (the module `slip`), adds the process noise to the phase biases, resets
//! them after a slip, an outlier or an outage, corrects the common offset of the biases
//! and starts the biases of new satellites. [`update_states`] calls them in the C order, with
//! the ionosphere update (C `udion`) and the troposphere update (C `udtrop`) of `atmosphere`
//! between them when the ionosphere or the troposphere is estimated.
//!
//! Not ported here: the fixed mode (`src/rtkpos.c:491-494`) and the moving base; the
//! receiver bias of GLONASS (`udrcvbias`, `src/rtkpos.c:952-954`), the instantaneous
//! ambiguity resolution and `icbias` (`src/rtkpos.c:846-848`, `873-875`).
//!
//! With the ionosphere-free combination ([`RtkIonosphere::IonoFree`]) `udbias` has one
//! frequency (C `NF`), a slip of the second slot of the combination resets the bias
//! (`src/rtkpos.c:865-868`), and the approximate bias is made from both slots, in m
//! (891-905); the noise and the start variance of a bias are the options in cycles times the
//! length of one cycle of the combination (KD-RK16 of the module documentation of
//! `rtklib2_core::rtk`).
//!
//! # Structural changes with equal results
//!
//! These are no known differences: the results are equal to C. The reasons:
//!
//! * C loops over all satellites (842-858). The port loops over the existing tracks
//!   ([`Tracks`]). A held bias always has a track, because a bias starts only in
//!   `update_biases` for a common satellite and its track is made first. A satellite
//!   without a track has the counters that `Tracks::track_mut` gives when the track is
//!   made, the same as C has for a satellite that never had a bias.
//! * C adds the offset to every state `x[IB]!=0.0` of a frequency (912-916). The port
//!   loops over the held keys of the frequency with a value that is not 0.0: the same
//!   states. A state with the value 0.0 keeps its variance in the store, so the code
//!   tests the value where C tests `x[j]!=0.0`.
//! * The transition (550-559) writes back only the entries that touch a position state.
//!   The other entries are sums of one term `1*P` and terms `0*P` in C, equal to the input
//!   for a finite `P`.

use super::atmosphere::{update_ionosphere, update_troposphere};
use super::slip::{
    IonoFreeCombination, LLI_HALFC, LLI_SLIP, bias_noise_scale, bias_start_variance,
    detect_code_change, detect_doppler, detect_geometry_free, detect_loss_of_lock,
    single_difference, slip_slots, slot_flag, slot_frequency, state_frequencies, track_for,
};
use super::state::{ObsRecord, StateKey, States, Tracks};
use super::{RtkEvent, RtkIonosphere, RtkMode, RtkOptions, RtkTroposphere};
use crate::consts::{CLIGHT, RE_WGS84};
use crate::coord::{EcefPosition, covariance_to_ecef, ecef_to_geodetic, norm, sum_products};
use crate::ephemeris::Navigation;
use crate::sat::Satellite;
use alloc::vec::Vec;

/// A position with a norm up to this value (m) is not set: half of the earth radius. C:
/// `RE_WGS84/2` in `udpos` (`src/rtkpos.c:496`, `norm(rtk->x, 3) <= RE_WGS84 / 2`) and in
/// `zdres` (`src/rtkpos.c:1036`, `norm(rr, 3) <= RE_WGS84/2`).
pub(super) const MIN_POSITION_NORM: f64 = RE_WGS84 / 2.0;
/// Initial variance of the receiver position (m^2). C: `VAR_POS`, `src/rtkpos.c:66`.
const VAR_POS: f64 = 30.0 * 30.0;
/// Initial variance of the receiver velocity ((m/s)^2). C: `VAR_VEL`, `src/rtkpos.c:68`.
const VAR_VEL: f64 = 10.0 * 10.0;
/// Initial variance of the receiver acceleration ((m/s^2)^2). C: `VAR_ACC`,
/// `src/rtkpos.c:69`.
const VAR_ACC: f64 = 10.0 * 10.0;
/// Initial value of the acceleration (m/s^2). C: `1E-6`, `src/rtkpos.c:501` and `520`.
const INITIAL_ACCELERATION: f64 = 1E-6;
/// Number of the position states (C `i<3`), of the velocity states ends at 6 and of the
/// acceleration states at 9 (`src/rtkpos.c:498-501`).
pub(super) const POSITION_STATES: usize = 3;
const VELOCITY_END: usize = 6;
const ACCELERATION_END: usize = 9;
/// The mean variance of the position is the sum of 3 variances divided by 3.0. C:
/// `var/=3.0`, `src/rtkpos.c:514`.
const POSITION_VARIANCE_COUNT: f64 = 3.0;
/// Clears `LLI_SLIP` and `LLI_HALFC` and keeps the saved LLI bits. C: `&=0xFC`,
/// `src/rtkpos.c:815`.
const CLEAR_SLIP_MASK: u8 = !(LLI_SLIP | LLI_HALFC);
/// A phase bias is reset after a slip or after this number of rejected double differences.
/// C: `rejc<2`, `src/rtkpos.c:869`.
const MAX_REJECTS: u32 = 2;

/// The inputs of the time update of one epoch (C `udstate`, `src/rtkpos.c:930`).
pub(super) struct TimeUpdate<'a> {
    /// Time since the last epoch (s), negative in a backward run. C: `rtk->tt`.
    pub(super) tt: f64,
    /// The single point solution of the rover, position then velocity (ECEF). C: `sol.rr`.
    pub(super) solution: &'a [f64; 6],
    /// The base position (ECEF). C: `rtk->rb`.
    pub(super) base_position: &'a EcefPosition,
    /// The observation records of the rover and the base. C: `obs`.
    pub(super) obs: &'a [ObsRecord],
    /// The index in `obs` of the rover record of each common satellite. C: `iu`.
    pub(super) rover: &'a [usize],
    /// The index in `obs` of the base record of each common satellite, in the same order.
    /// C: `ir`.
    pub(super) base: &'a [usize],
    /// The navigation data (the GLONASS channels). C: `nav`.
    pub(super) nav: &'a Navigation,
    /// The options. C: `rtk->opt`.
    pub(super) options: &'a RtkOptions,
}

impl TimeUpdate<'_> {
    /// The satellite of the rover record of each common satellite, in order. C: the list
    /// `sat` of `udstate` (`src/rtkpos.c:930-959`).
    pub(super) fn satellites(&self) -> Vec<Satellite> {
        self.rover.iter().map(|&u| self.obs[u].satellite).collect()
    }
}

/// The key of the phase bias of a frequency and a satellite. C: `IB(s,f)`,
/// `src/rtkpos.c:92`.
fn bias_key(frequency: usize, satellite: Satellite) -> StateKey {
    StateKey::Bias(frequency, satellite)
}

/// The position states. C: `rtk->x[0..2]`.
pub(super) fn position(states: &States) -> [f64; 3] {
    [0, 1, 2].map(|i| states.value(StateKey::Position(i)))
}

/// The baseline vector from the base position to the position states (m): rover minus base.
/// C: the loop of `baseline`, `src/rtkpos.c:452`, and the loop of `constbl`, 1128-1131
/// (`b[i]=x[i]-xb[i]`).
pub(super) fn baseline_vector(states: &States, base_position: &EcefPosition) -> [f64; 3] {
    let mut diff = [0.0; 3];
    for (out, (x, rb)) in diff
        .iter_mut()
        .zip(position(states).iter().zip(base_position.as_array()))
    {
        *out = x - rb; // 451
    }
    diff
}

/// The length of the baseline from the position states to the base position (m). C:
/// `baseline`, `src/rtkpos.c:449-454`.
pub(super) fn baseline_length(states: &States, base_position: &EcefPosition) -> f64 {
    norm(&baseline_vector(states, base_position)) // 453
}

/// Sets the position from the single point solution. C: `initx(...,sol.rr[i],VAR_POS,i)`
/// for `i<3`, `src/rtkpos.c:498`, `509`, `518`.
fn set_position(states: &mut States, solution: &[f64; 6]) {
    for (i, value) in solution.iter().enumerate().take(POSITION_STATES) {
        states.init(StateKey::Position(i), *value, VAR_POS);
    }
}

/// Sets the velocity from the single point solution and the acceleration to 1E-6. C:
/// `src/rtkpos.c:500-501` and `519-520`.
fn set_motion(states: &mut States, solution: &[f64; 6]) {
    for (i, value) in solution.iter().enumerate().skip(POSITION_STATES) {
        states.init(StateKey::Position(i), *value, VAR_VEL);
    }
    for i in VELOCITY_END..ACCELERATION_END {
        states.init(StateKey::Position(i), INITIAL_ACCELERATION, VAR_ACC);
    }
}

/// The columns of the row `key` of the transition matrix `F`, in the order of the columns:
/// `F[i,i]=1`, `F[i,i+3]=tt` for `i<6`, `F[i,i+6]=a` for `i<3` with the acceleration term.
/// C: `eye(nx)` (531), `F[i,i+3]=tt` (533-535), `F[i,i+6]=a` (537-541). Only these entries
/// are listed. The other entries of `F` are exactly 0.0, and the port skips their terms
/// in the sums: for a finite `P` and `x` such a term is `0.0*p`, which is +0.0 or -0.0 and
/// does not change a sum that starts at +0.0, so the bits of the result are equal to C.
fn transition_row(key: StateKey, tt: f64, acceleration_term: Option<f64>) -> Vec<(StateKey, f64)> {
    let mut row = alloc::vec![(key, 1.0)];
    if let StateKey::Position(i) = key {
        if i < VELOCITY_END {
            row.push((StateKey::Position(i + POSITION_STATES), tt)); // 533-535
        }
        if let Some(a) = acceleration_term.filter(|_| i < POSITION_STATES) {
            row.push((StateKey::Position(i + VELOCITY_END), a)); // 537-541
        }
    }
    row
}

/// Time update of the position, velocity and acceleration. C: `udpos` (`src/rtkpos.c:483`)
/// without the fixed mode.
///
/// With the first call (the norm of the position state is at most half of the earth radius,
/// 496) the position is set from `solution` with the variance `VAR_POS`, and with dynamics
/// the velocity and the acceleration too. A static solution returns then (505); a kinematic
/// one without dynamics sets the position again at every call (508-511). With dynamics the
/// states are reset when the mean variance of the position is above `VAR_POS` (516-523;
/// event `PositionReset`), else the transition `x=F*x`, `P=F*P*F'` runs with the added
/// process noise of the acceleration (550-567).
pub(super) fn update_position(
    states: &mut States,
    tt: f64,
    solution: &[f64; 6],
    options: &RtkOptions,
    events: &mut Vec<RtkEvent>,
) {
    // initialize the position for the first epoch, 496-503
    if norm(&position(states)) <= MIN_POSITION_NORM {
        set_position(states, solution);
        if options.dynamics {
            set_motion(states, solution);
        }
    }
    // static mode, 505
    if options.mode == RtkMode::Static {
        return;
    }
    // kinematic mode without dynamics, 508-511
    if !options.dynamics {
        set_position(states, solution);
        return;
    }
    // check the variance of the estimated position, 513-514
    let mut var = 0.0;
    for i in 0..POSITION_STATES {
        var += states.variance(StateKey::Position(i));
    }
    var /= POSITION_VARIANCE_COUNT;
    if var > VAR_POS {
        // reset the position with a large variance, 516-523
        set_position(states, solution);
        set_motion(states, solution);
        events.push(RtkEvent::PositionReset { variance: var });
        return;
    }
    // the valid states, 525-529; the keys are in the C index order
    let keys = states.transition_keys(ACCELERATION_END);
    // the acceleration term only when the filter is converged, 537-541; C order:
    // (tt>=0?1:-1)*SQR(tt)/2.0
    let acceleration_term = (var < options.acceleration_variance_limit).then(|| {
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
    // x=F*x (550): xp[i] = sum_k F[i,k]*x[k]
    let xp: Vec<f64> = rows
        .iter()
        .map(|row| sum_products(row.iter().map(|(k, c)| c * x[*k])))
        .collect();
    // FP=F*P (551): FP[i,j] = sum_k F[i,k]*P[k,j]; for the position rows this is
    // ((1*P[i,j])+tt*P[i+3,j])+a*P[i+6,j] in the C order of the terms
    let p = |a: usize, b: usize| states.covariance(keys[a], keys[b]);
    let fp: Vec<f64> = (0..n * n)
        .map(|ij| {
            let (i, j) = (ij / n, ij % n);
            sum_products(rows[i].iter().map(|(k, c)| c * p(*k, j)))
        })
        .collect();
    // P=FP*F' (552): P[i,j] = sum_k FP[i,k]*F[j,k], the same order of the terms
    let pn: Vec<f64> = (0..n * n)
        .map(|ij| {
            let (i, j) = (ij / n, ij % n);
            sum_products(rows[j].iter().map(|(k, c)| fp[i * n + *k] * c))
        })
        .collect();
    // write back (553-559). A row and column outside the position states is the identity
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
    // process noise added to only the acceleration, P=P+Q, 560-567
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

/// Time update of the phase biases and the cycle slip detection. C: `udbias`
/// (`src/rtkpos.c:805`) without the ambiguity resolution.
///
/// The cleared slip slots (815) and the detectors use [`slip_slots`]: the used frequencies
/// (C `opt.nf`) and, with the ionosphere-free combination, also its second slot (KD-RK5 of
/// the module documentation of `rtklib2_core::rtk`). The slot of `seliflc` uses the number
/// of used frequencies. The half-cycle flags (835) and the frequency loop (840) use
/// [`state_frequencies`] (C `NF`), which is 1 with [`RtkIonosphere::IonoFree`].
///
/// For every common satellite the slip bits 0-1 are cleared (813-816) and the detectors run
/// (819-838). Then, for each frequency: the outage counter of every satellite grows and a
/// held bias is removed above `max_outage` (event `OutageReset`, 842-858); the process noise
/// is added to the bias of every common satellite and the bias is reset after a slip or two
/// rejected double differences (861-876); with the ionosphere-free combination a slip of the
/// second slot resets it too (865-868); an approximate bias from phase minus code is
/// estimated for each common satellite (880-905), in cycles, or in m with the
/// ionosphere-free combination from both slots, with the frequencies of the rover record
/// (891-905); the held biases are moved by the mean offset (906-916); a new bias is started
/// where there is none (918-925). At its end the call counter of the tracks grows by 1.
///
/// The noise and the start variance of a bias (862, 920) use the options `bias_noise` and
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
    // C uses `opt.nf` at 815, 866, 892 and in the detectors, and `NF(opt)` at 835 and 840
    let nf = state_frequencies(options);
    let iono_free = options.ionosphere == RtkIonosphere::IonoFree;
    let tt = input.tt;
    let pairs: Vec<(&ObsRecord, &ObsRecord)> = input
        .rover
        .iter()
        .zip(input.base)
        .map(|(u, r)| (&input.obs[*u], &input.obs[*r]))
        .collect();
    let satellites = input.satellites();
    // clear the cycle slips, 813-816 (`opt.nf`, 815; with the combination also its second
    // slot, KD-RK5 of the module documentation of `rtklib2_core::rtk`)
    for satellite in &satellites {
        let track = track_for(tracks, *satellite, options);
        for f in slip_slots(options, satellite.system()) {
            track.slip[f] &= CLEAR_SLIP_MASK;
        }
    }
    // detect a cycle slip by the Doppler and the phase difference, 819-820
    detect_doppler(tracks, input.obs, input.rover, options, events);
    detect_doppler(tracks, input.obs, input.base, options, events);
    for (rover, base) in &pairs {
        let track = track_for(tracks, rover.satellite, options);
        // by the code change, 824-825
        detect_code_change(track, rover, options, events);
        detect_code_change(track, base, options, events);
        // by the loss of lock indicator, 828-829
        detect_loss_of_lock(track, rover, tt, options, events);
        detect_loss_of_lock(track, base, tt, options, events);
        // by the geometry-free phase jump, 832
        detect_geometry_free(track, rover, base, input.nav, options, events);
        // update the half-cycle valid flag, 835-838 (`NF(opt)`)
        for (k, half) in track.half.iter_mut().enumerate().take(nf) {
            *half = (rover.lli[k] | base.lli[k]) & LLI_HALFC == 0;
        }
    }
    // 840: `NF(opt)`
    for k in 0..nf {
        // expire the outage counter, 842-858 (no instantaneous AR of 846-848)
        for (satellite, track) in tracks.iter_mut() {
            track.outage[k] = track.outage[k].wrapping_add(1);
            let reset = track.outage[k] > options.max_outage; // 844
            let key = bias_key(k, *satellite);
            if reset && states.value(key) != 0.0 {
                states.init(key, 0.0, 0.0);
                events.push(RtkEvent::OutageReset {
                    satellite: *satellite,
                    frequency: k,
                    count: track.outage[k],
                });
                track.outage[k] = 0;
            }
            if reset {
                track.lock[k] = options.min_lock.saturating_neg(); // 855-857
            }
        }
        // update the phase bias noise and check for cycle slips, 860-877
        for (satellite, (rover, _)) in satellites.iter().zip(&pairs) {
            let key = bias_key(k, *satellite);
            let track = track_for(tracks, *satellite, options);
            // C order: prn[0]*prn[0]*fabs(tt), 862; the option is in cycles, times the length
            // of one cycle with the combination, kept by the track for a record without one
            // (KD-RK16 of the module documentation of `rtklib2_core::rtk`)
            let noise = options.bias_noise * bias_noise_scale(track, rover, options, input.nav);
            states.add_variance(key, noise * noise * tt.abs());
            // a slip of the second slot of the combination counts too (865-868)
            let slip = slot_flag(options, satellite.system(), k, LLI_SLIP, |slot| {
                track.slip[slot]
            });
            if !slip && track.reject_count[k] < MAX_REJECTS {
                continue; // 869
            }
            // reset the bias after a slip or an outlier: the value is 0.0, the variance stays
            states.set_zero(key); // 871
            track.reject_count[k] = 0;
            track.lock[k] = options.min_lock.saturating_neg();
            // C clears `icbias` here for a satellite that is not GLONASS (873-875)
        }
        // estimate the approximate phase bias by the phase difference minus the code
        // difference, 879-905
        let mut bias = alloc::vec![0.0_f64; pairs.len()];
        let mut offset = 0.0;
        let mut j = 0_u32;
        for (b, (rover, base)) in bias.iter_mut().zip(&pairs) {
            if iono_free {
                // 891-905: both slots, the frequencies of the rover record, the bias in m
                let Some(combination) = IonoFreeCombination::for_record(rover, options, input.nav)
                else {
                    continue; // 899: a frequency is not above 0.0
                };
                let slot = combination.slot();
                let cp1 = single_difference(rover.phase[0], base.phase[0]); // 893
                let cp2 = single_difference(rover.phase[slot], base.phase[slot]); // 894
                let pr1 = single_difference(rover.pseudorange[0], base.pseudorange[0]); // 895
                let pr2 = single_difference(rover.pseudorange[slot], base.pseudorange[slot]); // 896
                if cp1 == 0.0 || cp2 == 0.0 || pr1 == 0.0 || pr2 == 0.0 {
                    continue; // 899
                }
                // estimate the bias in m, 904
                *b = combination.combine_cycles(cp1, cp2) - combination.combine(pr1, pr2);
            } else {
                // phase difference between rover and base in cycles, 883
                let cp = single_difference(rover.phase[k], base.phase[k]);
                // pseudorange difference between rover and base in m, 885
                let pr = single_difference(rover.pseudorange[k], base.pseudorange[k]);
                let Some(freqi) = slot_frequency(rover, k, input.nav) else {
                    continue; // 887: the frequency is 0.0
                };
                if cp == 0.0 || pr == 0.0 {
                    continue;
                }
                // estimate the bias in cycles: cp-pr*freqi/CLIGHT, 889
                *b = cp - pr * freqi / CLIGHT;
            }
            let x = states.value(bias_key(k, rover.satellite));
            if x != 0.0 {
                offset += *b - x; // 907
                j += 1;
            }
        }
        // correct the offset of the phase biases to keep the phase-code coherency, 911-916;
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
                states.add_value(key, offset / f64::from(j)); // 914
            }
        }
        // set the initial states of the phase biases, 917-925
        for ((rover, _), b) in pairs.iter().zip(&bias) {
            let key = bias_key(k, rover.satellite);
            if *b == 0.0 || states.value(key) != 0.0 {
                continue; // 919
            }
            states.init(key, *b, bias_start_variance(rover, options, input.nav)); // 920
            track_for(tracks, rover.satellite, options).lock[k] = options.min_lock.saturating_neg();
        }
    }
    tracks.add_call();
}

/// Time update of the states. C: `udstate` (`src/rtkpos.c:930-959`): the position, then,
/// with an estimated ionosphere, the ionosphere (943-945), then, with an estimated
/// troposphere, the troposphere (947-949), then the phase biases (`mode>PMODE_DGPS` always
/// holds in the RTK engine, 956).
pub(super) fn update_states(
    states: &mut States,
    tracks: &mut Tracks,
    input: &TimeUpdate,
    events: &mut Vec<RtkEvent>,
) {
    // temporal update of the position, velocity and acceleration, 936-939
    update_position(states, input.tt, input.solution, input.options, events);
    // the update of the ionosphere (`udion`, 943-945) with the baseline `bl` of 942, which
    // C computes after `udpos` from the position states and the base position; then the
    // update of the troposphere (`udtrop`, 947-949), which does not read `bl` (603). The
    // update of the receiver bias of GLONASS (`udrcvbias`, 952-954) is not ported.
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
    update_biases(states, tracks, input, events);
}

#[cfg(test)]
mod tests;
