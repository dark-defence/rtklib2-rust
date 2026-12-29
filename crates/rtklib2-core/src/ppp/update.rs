// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The time update of the states of the PPP engine without the phase biases: position,
//! receiver clocks, troposphere and code delay.
//!
//! RTKLIB-EX loops over all states of a dense covariance. Here the transition of the
//! position states writes only the entries that touch a position state: the other entries
//! of `F P F'` are equal to `P`.

use super::{PppEvent, PppMode, PppOptions, PppTroposphere};
use crate::atmos::mops_delay;
use crate::consts::CLIGHT;
use crate::coord::{EcefPosition, covariance_to_ecef, ecef_to_geodetic, norm, sum_products};
use crate::rtk::state::{StateKey, States};
use crate::sat::System;
use crate::time::Time;
use alloc::vec::Vec;
use core::f64::consts::FRAC_PI_2;

/// Number of the receiver clock states.
pub(super) const CLOCKS: usize = 5;
/// Initial variance of the receiver position (m^2). This and the other values of this
/// module are RTKLIB-EX values.
const VAR_POS: f64 = 60.0 * 60.0;
/// Variance of the given position of the fixed mode (m^2).
const VAR_POS_FIX: f64 = 1E-8;
/// Initial variance of the velocity ((m/s)^2).
const VAR_VEL: f64 = 10.0 * 10.0;
/// Initial variance of the acceleration ((m/s^2)^2).
const VAR_ACC: f64 = 10.0 * 10.0;
/// Initial value of the acceleration (m/s^2).
const INITIAL_ACCELERATION: f64 = 1E-6;
/// Initial variance of a receiver clock (m^2).
const VAR_CLOCK: f64 = 60.0 * 60.0;
/// Initial value of a troposphere gradient.
const INITIAL_GRADIENT: f64 = 1E-6;
/// Initial variance of a troposphere gradient.
const VAR_GRADIENT: f64 = 0.01 * 0.01;
/// The process noise of a gradient is this factor times the one of the zenith delay.
const GRADIENT_NOISE_FACTOR: f64 = 0.1;
/// Initial value (m) and variance (m^2) of the code delay of the third frequency slot.
const INITIAL_CODE_DELAY: f64 = 1E-6;
const VAR_CODE_DELAY: f64 = 30.0 * 30.0;

/// The index of the receiver clock of a system: GPS, QZSS and SBAS share clock 0.
pub(super) fn clock_index(system: System) -> usize {
    match system {
        System::Glonass => 1,
        System::Galileo => 2,
        System::BeiDou => 3,
        System::Navic => 4,
        System::Gps | System::Qzss | System::Sbas => 0,
    }
}

/// The position states.
pub(super) fn position(states: &States) -> [f64; 3] {
    [0, 1, 2].map(|i| states.value(StateKey::Position(i)))
}

/// Sets the position from `solution` (position, then velocity).
fn set_position(states: &mut States, solution: &[f64; 6]) {
    for (i, value) in solution.iter().enumerate().take(3) {
        states.init(StateKey::Position(i), *value, VAR_POS);
    }
}

/// Sets the velocity from `solution` and the acceleration.
fn set_motion(states: &mut States, solution: &[f64; 6]) {
    for (i, value) in solution.iter().enumerate().skip(3) {
        states.init(StateKey::Position(i), *value, VAR_VEL);
    }
    for i in 6..9 {
        states.init(StateKey::Position(i), INITIAL_ACCELERATION, VAR_ACC);
    }
}

/// Time update of the position, velocity and acceleration over `tt` seconds; `solution` is
/// the position and velocity of the single point solution.
///
/// The fixed mode sets the given position. Else the first call sets the states from
/// `solution`. A static receiver adds its process noise; a kinematic one without dynamics
/// takes the single point position again. With dynamics the states move by `x = F x`, with
/// the term `tt^2/2` of the acceleration (also backward in time) when the position has
/// converged, and are set again when the mean position variance is above `VAR_POS`.
pub(super) fn update_position(
    states: &mut States,
    options: &PppOptions,
    tt: f64,
    solution: &[f64; 6],
    events: &mut Vec<PppEvent>,
) {
    if let PppMode::Fixed(known) = options.mode {
        for (i, value) in known.as_array().iter().enumerate() {
            states.init(StateKey::Position(i), *value, VAR_POS_FIX);
        }
        return;
    }
    if norm(&position(states)) <= 0.0 {
        set_position(states, solution);
        if options.dynamics {
            set_motion(states, solution);
        }
    }
    if options.mode == PppMode::Static {
        let noise = (options.position_noise * options.position_noise) * tt.abs();
        for i in 0..3 {
            states.add_variance(StateKey::Position(i), noise);
        }
        return;
    }
    if !options.dynamics {
        set_position(states, solution);
        return;
    }
    let mut variance = 0.0;
    for i in 0..3 {
        variance += states.variance(StateKey::Position(i));
    }
    variance /= 3.0;
    if variance > VAR_POS {
        set_position(states, solution);
        set_motion(states, solution);
        events.push(PppEvent::PositionReset { variance });
        return;
    }
    let converged = variance < options.position_variance_limit;
    transition(states, tt, converged.then_some((tt * tt) / 2.0));
    acceleration_noise(states, options, tt);
}

/// The columns and values of the row of a state in the transition matrix `F`.
fn transition_row(key: StateKey, tt: f64, acceleration: Option<f64>) -> Vec<(StateKey, f64)> {
    let mut row = alloc::vec![(key, 1.0)];
    if let StateKey::Position(i) = key {
        if i < 6 {
            row.push((StateKey::Position(i + 3), tt));
        }
        if let Some(a) = acceleration.filter(|_| i < 3) {
            row.push((StateKey::Position(i + 6), a));
        }
    }
    row
}

/// `x = F x`, `P = F P F'` of the states in use.
fn transition(states: &mut States, tt: f64, acceleration: Option<f64>) {
    let keys = states.transition_keys(9);
    let rows: Vec<Vec<(usize, f64)>> = keys
        .iter()
        .map(|key| {
            transition_row(*key, tt, acceleration)
                .into_iter()
                .filter_map(|(k, c)| keys.binary_search(&k).ok().map(|col| (col, c)))
                .collect()
        })
        .collect();
    let n = keys.len();
    let x: Vec<f64> = keys.iter().map(|k| states.value(*k)).collect();
    let xp: Vec<f64> = rows
        .iter()
        .map(|row| sum_products(row.iter().map(|(k, c)| c * x[*k])))
        .collect();
    let p = |a: usize, b: usize| states.covariance(keys[a], keys[b]);
    let fp: Vec<f64> = (0..n * n)
        .map(|ij| sum_products(rows[ij / n].iter().map(|(k, c)| c * p(*k, ij % n))))
        .collect();
    let pn: Vec<f64> = (0..n * n)
        .map(|ij| sum_products(rows[ij % n].iter().map(|(k, c)| fp[ij / n * n + *k] * c)))
        .collect();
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
}

/// Adds the process noise of the acceleration, horizontal and vertical at the new position.
fn acceleration_noise(states: &mut States, options: &PppOptions, tt: f64) {
    let h = options.acceleration_noise_horizontal * options.acceleration_noise_horizontal;
    let v = options.acceleration_noise_vertical * options.acceleration_noise_vertical;
    let q = [
        [h * tt.abs(), 0.0, 0.0],
        [0.0, h * tt.abs(), 0.0],
        [0.0, 0.0, v * tt.abs()],
    ];
    let geodetic = ecef_to_geodetic(&EcefPosition::from_raw(position(states)));
    for (i, row) in covariance_to_ecef(&geodetic, &q).iter().enumerate() {
        for (j, noise) in row.iter().enumerate() {
            let a = StateKey::Position(6 + i);
            let b = StateKey::Position(6 + j);
            states.set_covariance(a, b, states.covariance(a, b) + noise);
        }
    }
}

/// Starts the receiver clocks again (white noise): `bias` is the clock bias of the single
/// point solution (s) and `offsets` are the offsets of GLONASS, Galileo, BeiDou and NavIC
/// against it (s).
pub(super) fn update_clocks(states: &mut States, bias: f64, offsets: [f64; CLOCKS - 1]) {
    for i in 0..CLOCKS {
        let clock = i.checked_sub(1).map_or(bias, |k| bias + offsets[k]);
        states.init(StateKey::Clock(i), CLIGHT * clock, VAR_CLOCK);
    }
}

/// The key of a troposphere state: the zenith delay (0) or a gradient (1 north, 2 east).
pub(super) fn troposphere_key(index: usize) -> StateKey {
    StateKey::Troposphere(crate::rtk::Receiver::Rover, index)
}

/// Time update of the estimated zenith delay and gradients. Without a zenith state the
/// delay and its variance are those of the MOPS model at the zenith of the single point
/// position `rover` at `time`; no state is made where the model has no value.
pub(super) fn update_troposphere(
    states: &mut States,
    options: &PppOptions,
    tt: f64,
    time: Time,
    rover: [f64; 3],
) {
    let gradients = options.troposphere == PppTroposphere::EstimateZenithAndGradient;
    let zenith = troposphere_key(0);
    let noise = options.troposphere_noise;
    if states.value(zenith) == 0.0 {
        let geodetic = ecef_to_geodetic(&EcefPosition::from_raw(rover));
        let (delay, variance) = mops_delay(time, &geodetic, FRAC_PI_2).unwrap_or((0.0, 0.0));
        states.init(zenith, delay, variance);
        if gradients {
            for k in 1..3 {
                states.init(troposphere_key(k), INITIAL_GRADIENT, VAR_GRADIENT);
            }
        }
    } else {
        states.add_variance(zenith, (noise * noise) * tt.abs());
        if gradients {
            let noise = noise * GRADIENT_NOISE_FACTOR;
            for k in 1..3 {
                states.add_variance(troposphere_key(k), (noise * noise) * tt.abs());
            }
        }
    }
}

/// Starts the code delay of the third frequency slot, which has no process noise.
pub(super) fn update_code_delay(states: &mut States, options: &PppOptions) {
    if options.frequencies >= 3 && states.value(StateKey::CodeDelay) == 0.0 {
        states.init(StateKey::CodeDelay, INITIAL_CODE_DELAY, VAR_CODE_DELAY);
    }
}
