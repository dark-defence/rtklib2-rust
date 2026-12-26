use super::*;
use crate::coord::EcefPosition;
use crate::rtk::Receiver;
use crate::rtk::atmosphere::tests::c_start_variance;
use crate::rtk::slip::tests::{c_cycle_length, c_iono_free};
use crate::rtk::state::SatTrack;
use crate::sat::System;
use crate::signal::Code;
use crate::time::Time;

// Expected values are worked out from the formulas of RTKLIB-EX (source read) with exact
// binary numbers, or with a dense matrix product that has the loops of its matrix product.

const GPS_L1: f64 = 1.57542E9; // `Code::L1C` of GPS (IS-GPS-200)
const GPS_L2: f64 = 1.2276E9; // `Code::L2W` of GPS (IS-GPS-200)

fn gps(prn: u8) -> Satellite {
    Satellite::new(System::Gps, prn).unwrap()
}

fn pos(i: usize) -> StateKey {
    StateKey::Position(i)
}

/// A rover position with a norm above half of the earth radius.
const START: [f64; 6] = [4.0e6, 3.0e6, 2.0e6, 1.0, 2.0, 3.0];
/// A base position that is not `START` and not the origin (m).
const BASE: [f64; 3] = [4.0e6 + 100.0, 3.0e6 - 200.0, 2.0e6 + 50.0];

/// The value and variance of the state `i` after the first set: the position
/// with `VAR_POS`, the velocity with `VAR_VEL`, the acceleration 1E-6 with `VAR_ACC`.
fn initial_state(solution: &[f64; 6], i: usize) -> (f64, f64) {
    match i {
        0..=2 => (solution[i], 900.0),
        3..=5 => (solution[i], 100.0),
        _ => (1E-6, 100.0),
    }
}

/// Sets the 9 states as the position update does at its first call, with the given
/// position.
fn nine_states(position: [f64; 3]) -> States {
    let mut states = States::new();
    let solution = [position[0], position[1], position[2], 1.0, 2.0, 3.0];
    set_position(&mut states, &solution);
    set_motion(&mut states, &solution);
    states
}

fn no_noise() -> RtkOptions {
    RtkOptions {
        acceleration_noise_horizontal: 0.0,
        acceleration_noise_vertical: 0.0,
        ..RtkOptions::default()
    }
}

/// The first call sets the position (3 values, `VAR_POS`), with dynamics the
/// velocity (`VAR_VEL`) and the acceleration 1E-6 (`VAR_ACC`); with `tt=0` the transition
/// that follows does not change them (`F` is the identity, `Q` is 0).
#[test]
fn the_first_call_sets_nine_states_with_the_c_variances() {
    let mut states = States::new();
    let mut events = Vec::new();
    update_position(
        &mut states,
        0.0,
        &START,
        RtkMode::Kinematic,
        &RtkOptions::default(),
        &mut events,
    );
    assert_eq!(states.keys().len(), 9);
    for i in 0..9 {
        assert_eq!(
            (states.value(pos(i)), states.variance(pos(i))),
            initial_state(&START, i)
        );
    }
    assert_eq!(states.covariance(pos(0), pos(3)), 0.0);
    assert!(events.is_empty());
}

/// Kinematic without dynamics has 3 states and sets them again at every call.
#[test]
fn without_dynamics_the_position_is_set_at_every_call() {
    let options = RtkOptions {
        dynamics: false,
        ..RtkOptions::default()
    };
    let mut states = States::new();
    let mut events = Vec::new();
    update_position(
        &mut states,
        30.0,
        &START,
        options.mode,
        &options,
        &mut events,
    );
    assert_eq!(states.keys().len(), 3);
    let second = [4.0e6 + 8.0, 3.0e6 + 4.0, 2.0e6 + 2.0, 0.0, 0.0, 0.0];
    states.set_covariance(pos(0), pos(1), 5.0);
    update_position(
        &mut states,
        30.0,
        &second,
        options.mode,
        &options,
        &mut events,
    );
    assert_eq!(states.keys().len(), 3);
    for (i, value) in second.iter().enumerate().take(3) {
        assert_eq!(
            (states.value(pos(i)), states.variance(pos(i))),
            (*value, 900.0)
        );
    }
    // the start clears the row and the column
    assert_eq!(states.covariance(pos(0), pos(1)), 0.0);
    assert!(events.is_empty());
}

/// Static mode sets the states at the first call and returns; later calls change
/// nothing, also not by the transition (the velocity would move the position).
#[test]
fn static_mode_returns_after_the_first_set() {
    let options = RtkOptions {
        mode: RtkMode::Static,
        ..RtkOptions::default()
    };
    let mut states = States::new();
    let mut events = Vec::new();
    update_position(
        &mut states,
        30.0,
        &START,
        options.mode,
        &options,
        &mut events,
    );
    assert_eq!(states.keys().len(), 9);
    assert_eq!(states.value(pos(0)), 4.0e6);
    let before = states.clone();
    let other = [5.0e6, 3.0e6, 2.0e6, 0.0, 0.0, 0.0];
    update_position(
        &mut states,
        30.0,
        &other,
        options.mode,
        &options,
        &mut events,
    );
    assert_eq!(states, before);
    // static without dynamics: 3 states
    let options = RtkOptions {
        dynamics: false,
        ..options
    };
    let mut states = States::new();
    update_position(
        &mut states,
        30.0,
        &START,
        options.mode,
        &options,
        &mut events,
    );
    assert_eq!(states.keys().len(), 3);
    assert!(events.is_empty());
}

/// In the fixed mode each call sets the three position states to the given rover
/// position with the variance (1e-4 m)^2, also when the single point position is far
/// away, and no velocity or acceleration state, also with dynamics. Source: the
/// RTKLIB-EX rule (source read).
#[test]
fn the_fixed_mode_sets_the_given_position_at_every_call() {
    let known = [4.0e6 + 5.0, 3.0e6 + 6.0, 2.0e6 + 7.0];
    for dynamics in [false, true] {
        let options = RtkOptions {
            mode: RtkMode::Fixed,
            rover_position: Some(EcefPosition::from_raw(known)),
            dynamics,
            ..RtkOptions::default()
        };
        let mut states = States::new();
        let mut events = Vec::new();
        for solution in [START, [5.0e6, 1.0e6, 1.0e6, 1.0, 1.0, 1.0]] {
            update_position(
                &mut states,
                30.0,
                &solution,
                options.mode,
                &options,
                &mut events,
            );
            assert_eq!(states.keys().len(), 3);
            for (i, value) in known.iter().enumerate() {
                assert_eq!(
                    (states.value(pos(i)), states.variance(pos(i))),
                    (*value, 1e-8)
                );
            }
            assert_eq!(states.covariance(pos(0), pos(1)), 0.0);
            // the filter moves the position and its variance: the next call sets both
            // again
            states.init(pos(0), 1.0, 4.0);
            states.set_covariance(pos(0), pos(1), 3.0);
        }
        assert!(events.is_empty());
    }
}

/// The states with the variance `variance` for the three position states.
fn states_with_variance(variance: f64) -> States {
    let mut states = nine_states([4.0e6, 3.0e6, 2.0e6]);
    for (i, value) in START.iter().enumerate().take(3) {
        states.init(pos(i), *value, variance);
    }
    states
}

/// The mean variance 900.0 (`VAR_POS`) does not reset (`var>VAR_POS`); the next
/// value up does, gives one `PositionReset` with `var`, and sets the 9 states from the
/// solution without a transition.
#[test]
fn a_mean_variance_above_the_limit_resets_the_position() {
    let options = RtkOptions::default();
    let other = [5.0e6, 3.0e6, 2.0e6, 4.0, 5.0, 6.0];
    // 900.0: no reset; the transition runs and moves the position by the velocity
    let mut states = states_with_variance(900.0);
    let mut events = Vec::new();
    update_position(
        &mut states,
        30.0,
        &other,
        options.mode,
        &options,
        &mut events,
    );
    assert!(events.is_empty());
    assert_eq!(states.value(pos(0)), 4.0e6 + 30.0 * 1.0);
    // the next value up (the same sum and division as the engine)
    let above = 900.0_f64.next_up();
    let var = ((0.0 + above) + above + above) / 3.0;
    assert!(var > 900.0);
    let mut states = states_with_variance(above);
    update_position(
        &mut states,
        30.0,
        &other,
        options.mode,
        &options,
        &mut events,
    );
    assert_eq!(events, [RtkEvent::PositionReset { variance: var }]);
    for i in 0..9 {
        assert_eq!(
            (states.value(pos(i)), states.variance(pos(i))),
            initial_state(&other, i)
        );
    }
}

/// With `var` below the limit the acceleration term `a=tt*tt/2` is used;
/// `x'=((1*x)+tt*v)+a*acc`. Position 4e6, velocity 1, acceleration 0.5 and `tt=30` give
/// 4000000+30+450*0.5 = 4000255; with `var` equal to the limit (0.25) the term is not
/// used (`<`): 4000030; with `tt=-30` the term is -450 and `F[i,i+3]` is -30:
/// 4000000 - 30 - 225 = 3999745.
#[test]
fn the_acceleration_term_follows_the_limit_and_the_sign_of_tt() {
    let options = no_noise();
    let run = |variance: f64, tt: f64| {
        let mut states = nine_states([4.0e6, 3.0e6, 2.0e6]);
        for (i, value) in START.iter().enumerate().take(3) {
            states.init(pos(i), *value, variance);
        }
        for i in 6..9 {
            states.init(pos(i), 0.5, 100.0);
        }
        let mut events = Vec::new();
        update_position(&mut states, tt, &START, options.mode, &options, &mut events);
        (
            states.value(pos(0)),
            states.value(pos(3)),
            states.value(pos(6)),
        )
    };
    assert_eq!(run(0.0625, 30.0), (4000255.0, 1.0 + 30.0 * 0.5, 0.5));
    assert_eq!(run(0.25, 30.0), (4000030.0, 1.0 + 30.0 * 0.5, 0.5));
    // 4e6 + (-30)*1 + (-450)*0.5 = 3999745
    assert_eq!(run(0.0625, -30.0), (3999745.0, 1.0 - 30.0 * 0.5, 0.5));
}

/// The position, velocity and acceleration of the 10 states of the dense test, and a
/// phase bias of the satellite 5 with the value 7.0.
fn dense_states() -> (States, Vec<StateKey>) {
    let mut states = States::new();
    let mut keys: Vec<StateKey> = (0..9).map(pos).collect();
    keys.push(StateKey::Bias(0, gps(5)));
    let values = [4.0e6, 3.0e6, 2.0e6, 1.0, 2.0, 3.0, 0.5, 0.25, 0.125, 7.0];
    for (key, value) in keys.iter().zip(values) {
        states.init(*key, value, 1.0);
    }
    for (i, a) in keys.iter().enumerate() {
        for (j, b) in keys.iter().enumerate() {
            // a symmetric matrix with numbers that are not exact in binary
            let p = ((i + j + 1) as f64 + (i * j) as f64 * 0.1) / 14.6;
            states.set_covariance(*a, *b, p);
        }
    }
    (states, keys)
}

/// `A*B` with the loops of the matrix product of RTKLIB-EX: the sum starts at 0.0 and runs
/// over all `k` in order, also over the terms that are 0.
fn matmul_nn(a: &[Vec<f64>], b: &[Vec<f64>]) -> Vec<Vec<f64>> {
    a.iter()
        .map(|row| {
            (0..b[0].len())
                .map(|j| sum_products(row.iter().zip(b).map(|(x, b_row)| x * b_row[j])))
                .collect()
        })
        .collect()
}

/// `A*B'` with the loops of the matrix product of RTKLIB-EX.
fn matmul_nt(a: &[Vec<f64>], b: &[Vec<f64>]) -> Vec<Vec<f64>> {
    a.iter()
        .map(|row| {
            b.iter()
                .map(|b_row| sum_products(row.iter().zip(b_row).map(|(x, y)| x * y)))
                .collect()
        })
        .collect()
}

/// The dense matrix `F` of 10 states: the identity matrix, `F[i,i+3]=tt` for `i<6`,
/// `F[i,i+6]=a` for `i<3` when `a` is given.
fn dense_f(tt: f64, a: Option<f64>) -> Vec<Vec<f64>> {
    let mut f: Vec<Vec<f64>> = (0..10)
        .map(|i| (0..10).map(|j| f64::from(u8::from(i == j))).collect())
        .collect();
    for (i, row) in f.iter_mut().enumerate().take(6) {
        row[i + 3] = tt;
    }
    if let Some(a) = a {
        for (i, row) in f.iter_mut().enumerate().take(3) {
            row[i + 6] = a;
        }
    }
    f
}

/// `x=F*x`, `P=F*P*F'` with the order of the terms of RTKLIB-EX, for 9 states and a held
/// bias (value 7.0, which is not changed but has covariance with the position). The
/// reference is the dense product (`matmul_nn`, then `matmul_nt`) of the whole `F`; the
/// result must be equal bit by bit, with and without the acceleration term.
#[test]
fn the_transition_equals_f_p_f_transposed_in_the_c_order() {
    for (limit, tt, a) in [
        (0.25, 30.0, Some(450.0)),
        (0.1, 30.0, None),
        (0.25, -30.0, Some(-450.0)),
    ] {
        let (mut states, keys) = dense_states();
        // the diagonal of the three position states: the mean is 0.1333, above 0.1
        // and below 0.25
        for i in 0..3 {
            let variance = 0.2_f64 * (i + 1) as f64 / 3.0;
            states.set_covariance(pos(i), pos(i), variance);
        }
        let var = (0..3).fold(0.0, |s, i| s + states.variance(pos(i))) / 3.0;
        assert!(var < 0.25 && (var < limit) == a.is_some());
        let p: Vec<Vec<f64>> = keys
            .iter()
            .map(|a| keys.iter().map(|b| states.covariance(*a, *b)).collect())
            .collect();
        let x: Vec<Vec<f64>> = keys.iter().map(|k| vec![states.value(*k)]).collect();
        let f = dense_f(tt, a);
        let fp = matmul_nn(&f, &p);
        let expected_p = matmul_nt(&fp, &f);
        let expected_x = matmul_nn(&f, &x);
        let options = RtkOptions {
            position_variance_limit: limit,
            ..no_noise()
        };
        let mut events = Vec::new();
        update_position(&mut states, tt, &START, options.mode, &options, &mut events);
        for (i, a) in keys.iter().enumerate() {
            assert_eq!(states.value(*a), expected_x[i][0], "x {i}");
            for (j, b) in keys.iter().enumerate() {
                assert_eq!(states.covariance(*a, *b), expected_p[i][j], "P {i} {j}");
            }
        }
        // the bias keeps its value (its row of `F` is the identity)
        assert_eq!(states.value(keys[9]), 7.0);
        assert!(events.is_empty());
    }
}

/// A held bias with the value 0.0 (a reset bias that keeps its variance) is
/// not in the transition: its value, variance and covariance do not change.
#[test]
fn a_bias_with_the_value_zero_is_not_transformed() {
    let mut states = nine_states([4.0e6, 3.0e6, 2.0e6]);
    let key = StateKey::Bias(0, gps(5));
    states.init(key, 0.0, 4.0);
    // covariance with the position and the velocity, in both directions; inside the
    // transition P[pos0,key] would be (1*2)+30*3 = 92
    for (other, value) in [(pos(0), 2.0), (pos(3), 3.0)] {
        states.set_covariance(key, other, value);
        states.set_covariance(other, key, value);
    }
    assert!(states.contains(key) && states.variance(key) == 4.0);
    let mut events = Vec::new();
    update_position(
        &mut states,
        30.0,
        &START,
        RtkMode::Kinematic,
        &no_noise(),
        &mut events,
    );
    assert_eq!(
        (
            states.value(key),
            states.variance(key),
            states.covariance(key, pos(0)),
            states.covariance(pos(0), key),
            states.covariance(key, pos(3)),
            states.covariance(pos(3), key),
        ),
        (0.0, 4.0, 2.0, 2.0, 3.0, 3.0)
    );
    // the position states moved: the transition ran
    assert_eq!(states.value(pos(0)), 4.0e6 + 30.0);
}

/// The noise `Q=diag(h^2*|tt|, h^2*|tt|, v^2*|tt|)` (east, north, up), with `h` and `v`
/// the options `acceleration_noise_horizontal` and `acceleration_noise_vertical`, is
/// transformed by `covariance_to_ecef` at the position after the transition (read after
/// the write-back of the transition) and added to the acceleration block. The rover moves
/// along the y axis with 1000 m/s and `tt=-30`: the position after the transition is
/// (RE+1000, 0+(-30)*1000, 0) = (RE+1000, -30000, 0), by hand. All 9 entries of the block
/// are compared with `covariance_to_ecef` at that position; at the old position the
/// result differs. The compare is exact on the `std` and the `libm` path: the test and
/// the code call the same functions of `crate::math`.
#[test]
fn the_acceleration_noise_is_added_in_ecef() {
    let mut states = States::new();
    let height = 6378137.0 + 1000.0;
    let solution = [height, 0.0, 0.0, 0.0, 1000.0, 0.0];
    set_position(&mut states, &solution);
    set_motion(&mut states, &solution);
    let mut events = Vec::new();
    update_position(
        &mut states,
        -30.0,
        &solution,
        RtkMode::Kinematic,
        &RtkOptions::default(),
        &mut events,
    );
    assert_eq!(states.value(pos(0)), height);
    assert_eq!(states.value(pos(1)), -30000.0);
    assert_eq!(states.value(pos(2)), 0.0);
    let horizontal = (0.1 * 0.1) * 30.0;
    let vertical = (0.01 * 0.01) * 30.0;
    let q = [
        [horizontal, 0.0, 0.0],
        [0.0, horizontal, 0.0],
        [0.0, 0.0, vertical],
    ];
    let moved = covariance_to_ecef(
        &ecef_to_geodetic(&EcefPosition::from_raw([height, -30000.0, 0.0])),
        &q,
    );
    let old = covariance_to_ecef(
        &ecef_to_geodetic(&EcefPosition::from_raw([height, 0.0, 0.0])),
        &q,
    );
    assert_ne!(moved, old);
    for (i, row) in moved.iter().enumerate() {
        for (j, noise) in row.iter().enumerate() {
            // the acceleration block is 100 on the diagonal and 0 elsewhere before
            let before = if i == j { 100.0 } else { 0.0 };
            assert_eq!(
                states.covariance(pos(6 + i), pos(6 + j)),
                before + noise,
                "{i} {j}"
            );
        }
    }
    assert!(events.is_empty());
}

/// A first call with dynamics and `tt=30` sets the 9 states and goes on into the
/// transition (the first-call block does not return). Position variance 900, velocity
/// variance 100: `var=900` is not above `VAR_POS` and not below 0.25, so there is no
/// acceleration term. By hand: `x'=x+30*v` (4000030, 3000060, 2000090), `v'=v+30*acc`
/// (row 3 of `F` has `tt` in the column 6), `P[0,0]=900+30*(30*100)=90900`,
/// `P[0,3]=30*100=3000`, `P[3,3]=100+30*(30*100)=90100`; the acceleration states keep
/// 1E-6 and 100 (the noise is 0 here).
#[test]
fn a_first_call_with_dynamics_goes_on_into_the_transition() {
    let mut states = States::new();
    let mut events = Vec::new();
    update_position(
        &mut states,
        30.0,
        &START,
        RtkMode::Kinematic,
        &no_noise(),
        &mut events,
    );
    let moved = [
        4000030.0,
        3000060.0,
        2000090.0,
        1.0 + 30.0 * 1E-6,
        2.0 + 30.0 * 1E-6,
        3.0 + 30.0 * 1E-6,
        1E-6,
        1E-6,
        1E-6,
    ];
    for (i, value) in moved.iter().enumerate() {
        assert_eq!(states.value(pos(i)), *value, "x {i}");
    }
    assert_eq!(states.variance(pos(0)), 90900.0);
    assert_eq!(states.covariance(pos(0), pos(3)), 3000.0);
    assert_eq!(states.covariance(pos(3), pos(0)), 3000.0);
    assert_eq!(states.variance(pos(3)), 90100.0);
    assert_eq!(states.variance(pos(6)), 100.0);
    assert!(events.is_empty());
}

// ---- update_biases ----

fn nav() -> Navigation {
    Navigation::new(Vec::new(), None)
}

/// The rover and the base record of one satellite with the codes L1C and L2W.
fn pair(prn: u8) -> (ObsRecord, ObsRecord) {
    let t = Time::from_gps_week(2000, 100.0).unwrap();
    let make = |receiver, shift: f64| ObsRecord {
        satellite: gps(prn),
        receiver,
        time: t,
        code: [Some(Code::L1C), Some(Code::L2W), None, None],
        phase: [
            Some(100000.25 + 1000.0 * f64::from(prn) + shift),
            Some(80000.5 + 1000.0 * f64::from(prn) + shift),
            None,
            None,
        ],
        pseudorange: [
            Some(21000000.0 + 100.0 * f64::from(prn) + 4.0 * shift),
            Some(21000050.0 + 100.0 * f64::from(prn) + 4.0 * shift),
            None,
            None,
        ],
        doppler: [None; 4],
        snr: [None; 4],
        pseudorange_std: [0.0; 4],
        phase_std: [0.0; 4],
        lli: [0; 4],
    };
    (make(Receiver::Rover, 0.0), make(Receiver::Base, 3.0))
}

/// The expected bias of a phase and code difference.
fn bias_of(rover: &ObsRecord, base: &ObsRecord, k: usize, freq: f64) -> f64 {
    let cp = rover.phase[k].unwrap() - base.phase[k].unwrap();
    let pr = rover.pseudorange[k].unwrap() - base.pseudorange[k].unwrap();
    cp - pr * freq / CLIGHT
}

struct Setup {
    states: States,
    tracks: Tracks,
    events: Vec<RtkEvent>,
    options: RtkOptions,
}

impl Setup {
    fn new() -> Setup {
        Setup {
            states: States::new(),
            tracks: Tracks::new(),
            events: Vec::new(),
            options: RtkOptions::default(),
        }
    }

    /// One call of `update_biases` with the pairs of the given records.
    fn call(&mut self, tt: f64, pairs: &[(ObsRecord, ObsRecord)]) {
        let obs: Vec<ObsRecord> = pairs
            .iter()
            .map(|p| p.0.clone())
            .chain(pairs.iter().map(|p| p.1.clone()))
            .collect();
        let rover: Vec<usize> = (0..pairs.len()).collect();
        let base: Vec<usize> = (pairs.len()..2 * pairs.len()).collect();
        let nav = nav();
        let input = TimeUpdate {
            tt,
            solution: &START,
            mode: RtkMode::Kinematic,
            base_position: &EcefPosition::from_raw(BASE),
            obs: &obs,
            rover: &rover,
            base: &base,
            nav: &nav,
            options: &self.options,
            fixed_glonass_bias: None,
        };
        update_biases(&mut self.states, &mut self.tracks, &input, &mut self.events);
    }

    fn key(&self, k: usize, prn: u8) -> StateKey {
        StateKey::Bias(k, gps(prn))
    }

    fn track(&mut self, prn: u8) -> &mut SatTrack {
        self.tracks.track_mut(gps(prn), 2, 20, 0)
    }
}

/// The first call starts a bias per satellite and frequency with `cp - pr*freqi/CLIGHT`
/// (cycles; `cp` and `pr` are the single differences of phase and pseudorange) and the
/// variance `bias_std` squared; `lock` becomes `-min_lock`. A missing phase or
/// pseudorange on either side, or a slot without a code, gives no bias.
#[test]
fn a_new_bias_has_the_estimate_and_the_start_variance() {
    let mut s = Setup::new();
    s.options.min_lock = 7;
    let (r1, b1) = pair(1);
    let (mut r2, b2) = pair(2);
    let (r3, mut b3) = pair(3);
    let (mut r4, b4) = pair(4);
    r2.pseudorange[1] = None; // no code on L2 of the rover
    b3.phase[0] = None; // no phase on L1 of the base
    r4.code[1] = None; // no frequency on L2
    s.call(
        30.0,
        &[(r1.clone(), b1.clone()), (r2, b2), (r3, b3), (r4, b4)],
    );
    let expected = |k: usize, freq: f64| bias_of(&r1, &b1, k, freq);
    assert_eq!(s.states.value(s.key(0, 1)), expected(0, GPS_L1));
    assert_eq!(s.states.value(s.key(1, 1)), expected(1, GPS_L2));
    assert_eq!(s.states.variance(s.key(0, 1)), 900.0);
    let held: Vec<StateKey> = s.states.keys().to_vec();
    assert_eq!(
        held,
        [
            s.key(0, 1),
            s.key(0, 2),
            s.key(0, 4),
            s.key(1, 1),
            s.key(1, 3),
        ]
    );
    assert_eq!(s.track(1).lock, [-7, -7, 0, 0]);
    assert_eq!(s.track(2).lock, [-7, 0, 0, 0]);
    // the call counter grew by 1 (the end of the bias update)
    assert_eq!(s.tracks.calls(), 1);
}

/// Only the bits 0-1 of `slip` are cleared, in the slots of the used frequencies and for
/// the satellites of the epoch; the noise `bias_noise^2*|tt|` is added also to a key
/// without a value (here no bias can be estimated); a slot above them and a satellite
/// that is not common stay.
#[test]
fn the_slip_bits_are_cleared_and_the_noise_is_added_to_a_key_without_value() {
    let mut s = Setup::new();
    s.track(1).slip = [0xFF; 4];
    s.track(2).slip = [0xFF; 4];
    let (mut r1, mut b1) = pair(1);
    for r in [&mut r1, &mut b1] {
        r.phase = [None; 4]; // nothing to detect, no bias
        r.pseudorange = [None; 4];
    }
    s.call(-30.0, &[(r1, b1)]);
    assert_eq!(s.track(1).slip, [0xFC, 0xFC, 0xFF, 0xFF]);
    assert_eq!(s.track(2).slip, [0xFF; 4]);
    // the two codes of the first record are stored: no slip
    let noise = (1e-4 * 1e-4) * 30.0;
    assert_eq!(s.states.variance(s.key(0, 1)), noise);
    assert_eq!(s.states.variance(s.key(1, 1)), noise);
    assert_eq!(s.states.value(s.key(0, 1)), 0.0);
    assert!(!s.states.contains(s.key(0, 1)));
    // the next call (no phase and no pseudorange again, so no bias starts) adds the noise
    // to the kept variance: the sum is exact
    let (mut r1, mut b1) = pair(1);
    for r in [&mut r1, &mut b1] {
        r.phase = [None; 4];
        r.pseudorange = [None; 4];
    }
    s.call(-30.0, &[(r1, b1)]);
    assert_eq!(s.states.variance(s.key(0, 1)), noise + noise);
    assert!(!s.states.contains(s.key(0, 1)));
}

/// A satellite that is not common for `max_outage+1` calls loses its bias: the
/// state is removed, one `OutageReset` with the count `max_outage+1` is pushed for each
/// frequency, the counter is 0 and `lock` is `-min_lock`. Before that the bias stays.
#[test]
fn an_outage_removes_a_held_bias() {
    let mut s = Setup::new();
    s.options.max_outage = 2;
    s.options.min_lock = 5;
    s.call(30.0, &[pair(1)]);
    assert!(s.states.contains(s.key(0, 1)) && s.states.contains(s.key(1, 1)));
    // the engine sets the outage counter to 0 for a satellite that was used
    s.track(1).outage = [0; 4];
    // a lock count that only the reset can change to `-min_lock`
    s.track(1).lock = [11; 4];
    s.call(30.0, &[]);
    s.call(30.0, &[]);
    assert_eq!(s.track(1).outage[..2], [2, 2]);
    assert_eq!(s.track(1).lock[..2], [11, 11]);
    assert!(s.states.contains(s.key(0, 1)) && s.events.is_empty());
    s.call(30.0, &[]);
    assert!(!s.states.contains(s.key(0, 1)) && !s.states.contains(s.key(1, 1)));
    assert_eq!(s.states.value(s.key(0, 1)), 0.0);
    assert_eq!(s.track(1).outage[..2], [0, 0]);
    assert_eq!(s.track(1).lock[..2], [-5, -5]);
    let reset = |frequency| RtkEvent::OutageReset {
        satellite: gps(1),
        frequency,
        count: 3,
    };
    assert_eq!(s.events, [reset(0), reset(1)]);
}

/// A satellite that has no track is made as RTKLIB-EX has it: after `N` calls its
/// counter is `N` before the call (`N+1` after it), and `lock` is `-min_lock` when the
/// counter is above `max_outage`.
#[test]
fn a_satellite_first_seen_after_n_calls_has_the_counter_n() {
    let mut s = Setup::new();
    s.options.max_outage = 2;
    s.options.min_lock = 5;
    for _ in 0..4 {
        s.call(30.0, &[]);
    }
    s.call(30.0, &[pair(9)]);
    // 4 calls before, then the increment of this call
    assert_eq!(s.track(9).outage[..2], [5, 5]);
    assert_eq!(s.track(9).lock[..2], [-5, -5]);
    // and a bias is started: it is not removed (the counter is above the limit, but the
    // bias did not exist when the counter was checked)
    assert!(s.states.contains(s.key(0, 9)));
    let mut s = Setup::new();
    for _ in 0..2 {
        s.call(30.0, &[]);
    }
    s.call(30.0, &[pair(9)]);
    assert_eq!(s.track(9).outage[..2], [3, 3]);
    assert_eq!(s.track(9).lock[..2], [0, 0]);
}

/// After a slip the value is 0.0 and the variance stays (old variance plus the
/// noise); the reject count is 0 and `lock` is `-min_lock`. A bias is not started again
/// without a pseudorange. With 2 rejects the reset is the same, with 1 there is none.
#[test]
fn a_slip_or_two_rejects_reset_the_bias_and_keep_the_variance() {
    let noise = (1e-4 * 1e-4) * 30.0;
    // a slip by the LLI of the rover; no pseudorange, so no new bias
    let mut s = Setup::new();
    s.options.min_lock = 3;
    s.states.init(s.key(0, 1), 5.0, 4.0);
    s.track(1).reject_count[0] = 1;
    let (mut r1, b1) = pair(1);
    r1.lli[0] = 1;
    r1.pseudorange = [None; 4];
    s.call(30.0, &[(r1, b1)]);
    assert_eq!(s.states.value(s.key(0, 1)), 0.0);
    assert_eq!(s.states.variance(s.key(0, 1)), 4.0 + noise);
    assert_eq!(s.track(1).reject_count[0], 0);
    assert_eq!(s.track(1).lock[0], -3);
    // the next call without a slip and without a pseudorange: the noise is added to the
    // kept variance; no bias starts and the value stays 0.0
    let (mut r1, b1) = pair(1);
    r1.pseudorange = [None; 4];
    s.call(30.0, &[(r1, b1)]);
    assert_eq!(s.states.value(s.key(0, 1)), 0.0);
    assert_eq!(s.states.variance(s.key(0, 1)), (4.0 + noise) + noise);
    // two rejects reset; one reject does not
    for (rejects, reset) in [(2, true), (1, false)] {
        let mut s = Setup::new();
        s.states.init(s.key(0, 1), 5.0, 4.0);
        s.track(1).reject_count[0] = rejects;
        s.track(1).lock[0] = 11;
        let (mut r1, b1) = pair(1);
        r1.pseudorange = [None; 4];
        s.call(30.0, &[(r1, b1)]);
        assert_eq!(s.states.value(s.key(0, 1)) == 0.0, reset);
        assert_eq!(s.track(1).reject_count[0], if reset { 0 } else { rejects });
        assert_eq!(s.track(1).lock[0], if reset { 0 } else { 11 });
        assert_eq!(s.states.variance(s.key(0, 1)), 4.0 + noise);
    }
}

/// The mode instantaneous: a held bias starts new from phase minus code of the epoch,
/// with the start variance, although there is no slip and no reject. A slip and two
/// rejected rows reset nothing more, and no lock count is set: a least lock count of 5
/// changes nothing.
#[test]
fn an_instantaneous_search_starts_each_bias_new() {
    for min_lock in [0, 5] {
        let mut s = Setup::new();
        s.options.ambiguity.mode = AmbiguityMode::Instantaneous;
        s.options.min_lock = min_lock;
        s.options.max_outage = 2;
        for _ in 0..4 {
            s.call(30.0, &[]);
        }
        // a new track after more calls than the outage limit
        s.call(30.0, &[pair(1)]);
        assert_eq!(s.track(1).lock, [0; 4], "{min_lock}");
        s.states.init(s.key(0, 1), 5.0, 4.0);
        (s.track(1).lock, s.track(1).reject_count) = ([11; 4], [2; 4]);
        let (mut r1, b1) = pair(1);
        r1.lli[0] = 1;
        s.call(30.0, &[(r1.clone(), b1.clone())]);
        assert_eq!(s.states.value(s.key(0, 1)), bias_of(&r1, &b1, 0, GPS_L1));
        assert_eq!(s.states.variance(s.key(0, 1)), 900.0);
        assert_eq!(s.track(1).lock[..2], [11, 11], "{min_lock}");
        assert_eq!(s.track(1).reject_count[..2], [2, 2]);
        // an outage past the limit: the bias goes with no event, the counter goes on
        for _ in 0..3 {
            s.call(30.0, &[]);
        }
        assert!(!s.states.contains(s.key(0, 1)));
        assert_eq!(s.track(1).lock[..2], [11, 11], "{min_lock}");
        let outage = |e: &RtkEvent| matches!(e, RtkEvent::OutageReset { .. });
        assert!(!s.events.iter().any(outage));
    }
}

/// After a slip with a valid pseudorange the bias is started again with the new estimate
/// and the variance `bias_std` squared (the old variance is cleared by the start).
#[test]
fn a_bias_is_started_again_after_a_slip_with_a_valid_code() {
    let mut s = Setup::new();
    s.states.init(s.key(0, 1), 5.0, 4.0);
    let (mut r1, b1) = pair(1);
    r1.lli[0] = 1;
    s.call(30.0, &[(r1.clone(), b1.clone())]);
    // the offset correction does not apply: the held bias was reset first
    assert_eq!(s.states.value(s.key(0, 1)), bias_of(&r1, &b1, 0, GPS_L1));
    assert_eq!(s.states.variance(s.key(0, 1)), 900.0);
    assert_eq!(s.track(1).lock[0], 0);
}

/// `offset=sum(bias-x)` over the common held biases and `j` their number; every
/// held bias of the frequency moves by `offset/j`, also one of a satellite that is not
/// common now. A held key with the value 0.0 is not counted and not moved.
#[test]
fn the_offset_correction_moves_every_held_bias_of_the_frequency() {
    let mut s = Setup::new();
    s.options.frequencies = 1;
    let (r1, b1) = pair(1);
    let (r2, b2) = pair(2);
    let (r3, b3) = pair(3);
    s.states.init(s.key(0, 1), 100.0, 4.0);
    s.states.init(s.key(0, 2), 200.0, 5.0);
    s.states.init(s.key(0, 8), 300.0, 6.0); // not common
    s.states.init(s.key(0, 9), 0.0, 7.0); // value 0.0: not held as a bias in use
    s.states.init(s.key(1, 8), 400.0, 8.0); // another frequency
    let e1 = bias_of(&r1, &b1, 0, GPS_L1);
    let e2 = bias_of(&r2, &b2, 0, GPS_L1);
    let e3 = bias_of(&r3, &b3, 0, GPS_L1);
    s.call(30.0, &[(r1, b1), (r2, b2), (r3, b3)]);
    // offset += bias-x for the satellites 1 and 2, j=2
    let mut offset = 0.0;
    offset += e1 - 100.0;
    offset += e2 - 200.0;
    let correction = offset / 2.0;
    assert_eq!(s.states.value(s.key(0, 1)), 100.0 + correction);
    assert_eq!(s.states.value(s.key(0, 2)), 200.0 + correction);
    assert_eq!(s.states.value(s.key(0, 8)), 300.0 + correction);
    assert_eq!(s.states.value(s.key(0, 9)), 0.0);
    assert_eq!(s.states.value(s.key(1, 8)), 400.0);
    // the satellite 3 has no bias yet: it starts with its estimate, not corrected
    assert_eq!(s.states.value(s.key(0, 3)), e3);
    assert_eq!(s.states.variance(s.key(0, 3)), 900.0);
    // the variance of a held bias is not changed except by the noise
    assert_eq!(s.states.variance(s.key(0, 1)), 4.0 + (1e-4 * 1e-4) * 30.0);
}

/// `update_states` runs the position update, then the bias update; with the model
/// troposphere and without an ionosphere option no other state is made.
#[test]
fn update_states_sets_the_position_and_the_biases_only() {
    let mut s = Setup::new();
    let (r1, b1) = pair(1);
    let obs = [r1.clone(), b1.clone()];
    let nav = nav();
    let input = TimeUpdate {
        tt: 0.0,
        solution: &START,
        mode: RtkMode::Kinematic,
        base_position: &EcefPosition::from_raw(BASE),
        obs: &obs,
        rover: &[0],
        base: &[1],
        nav: &nav,
        options: &s.options,
        fixed_glonass_bias: None,
    };
    update_states(&mut s.states, &mut s.tracks, &input, &mut s.events);
    let mut expected: Vec<StateKey> = (0..9).map(pos).collect();
    expected.extend([s.key(0, 1), s.key(1, 1)]);
    assert_eq!(s.states.keys(), expected);
    assert_eq!(s.states.value(pos(0)), START[0]);
    assert_eq!(s.states.value(s.key(1, 1)), bias_of(&r1, &b1, 1, GPS_L2));
    assert_eq!(s.tracks.calls(), 1);
    assert!(s.events.is_empty());
}

/// In the `Dgps` mode no bias update runs: no bias state, no call count, and so no outage
/// or lock count. Source: the RTKLIB-EX rule (source read).
#[test]
fn dgps_makes_no_bias_state_and_counts_no_outage() {
    let mut s = Setup::new();
    s.options.mode = RtkMode::Dgps;
    s.options.dynamics = false;
    let (r1, b1) = pair(1);
    let obs = [r1, b1];
    let nav = nav();
    let input = TimeUpdate {
        tt: 30.0,
        solution: &START,
        mode: RtkMode::Dgps,
        base_position: &EcefPosition::from_raw(BASE),
        obs: &obs,
        rover: &[0],
        base: &[1],
        nav: &nav,
        options: &s.options,
        fixed_glonass_bias: None,
    };
    update_states(&mut s.states, &mut s.tracks, &input, &mut s.events);
    update_states(&mut s.states, &mut s.tracks, &input, &mut s.events);
    let expected: Vec<StateKey> = (0..3).map(pos).collect();
    assert_eq!(s.states.keys(), expected);
    assert_eq!(s.tracks.calls(), 0);
    let track = s.track(1);
    assert_eq!((track.outage[0], track.lock[0]), (0, 0));
    assert_eq!(s.events, []);
}

/// With an estimated troposphere `update_states` runs the position update, then the
/// troposphere update (both zenith wet delays start with `INIT_ZWD` 0.15, with the square
/// of the start deviation; the gradients with `EstimateGradient`), then the bias update;
/// with `Model` no troposphere key is held.
#[test]
fn update_states_starts_the_troposphere_only_with_an_estimate() {
    let (r1, b1) = pair(1);
    let obs = [r1.clone(), b1.clone()];
    let nav = nav();
    let run = |troposphere: RtkTroposphere| {
        let mut s = Setup::new();
        s.options.troposphere = troposphere;
        let input = TimeUpdate {
            tt: 0.0,
            solution: &START,
            mode: RtkMode::Kinematic,
            base_position: &EcefPosition::from_raw(BASE),
            obs: &obs,
            rover: &[0],
            base: &[1],
            nav: &nav,
            options: &s.options,
            fixed_glonass_bias: None,
        };
        update_states(&mut s.states, &mut s.tracks, &input, &mut s.events);
        s.states
    };
    let held = |states: &States| -> Vec<StateKey> {
        states
            .keys()
            .iter()
            .copied()
            .filter(|key| matches!(key, StateKey::Troposphere(..)))
            .collect()
    };
    let states = run(RtkTroposphere::Model);
    assert!(held(&states).is_empty());
    let states = run(RtkTroposphere::Estimate);
    let zenith = |receiver| StateKey::Troposphere(receiver, 0);
    assert_eq!(
        held(&states),
        [zenith(Receiver::Rover), zenith(Receiver::Base)]
    );
    for receiver in [Receiver::Rover, Receiver::Base] {
        assert_eq!(states.value(zenith(receiver)), 0.15);
        assert_eq!(states.variance(zenith(receiver)), 0.3 * 0.3);
    }
    let states = run(RtkTroposphere::EstimateGradient);
    assert_eq!(held(&states).len(), 6);
    // the position block and the bias are made as without the troposphere
    assert!((0..9).all(|k| states.contains(pos(k))));
    assert!(states.contains(StateKey::Bias(1, r1.satellite)));
}

/// With `Estimate` the first call of `update_states` runs the position update, then the
/// ionosphere update: the common satellite gets the value 1E-6 and the variance is the
/// square of `ionosphere_std*bl/1E4`, `bl` being the norm of the position after the
/// position update minus the base position; then the bias update. The keys are in the
/// index order. With `Off` no ionosphere key is held.
#[test]
fn update_states_starts_the_ionosphere_only_with_an_estimate() {
    let (r1, b1) = pair(1);
    let obs = [r1.clone(), b1.clone()];
    let nav = nav();
    let run = |ionosphere: RtkIonosphere| {
        let mut s = Setup::new();
        s.options.ionosphere = ionosphere;
        let input = TimeUpdate {
            tt: 0.0,
            solution: &START,
            mode: RtkMode::Kinematic,
            base_position: &EcefPosition::from_raw(BASE),
            obs: &obs,
            rover: &[0],
            base: &[1],
            nav: &nav,
            options: &s.options,
            fixed_glonass_bias: None,
        };
        update_states(&mut s.states, &mut s.tracks, &input, &mut s.events);
        s.states
    };
    let states = run(RtkIonosphere::Estimate);
    let ionosphere = StateKey::Ionosphere(r1.satellite);
    let mut expected: Vec<StateKey> = (0..9).map(pos).collect();
    expected.extend([
        ionosphere,
        StateKey::Bias(0, r1.satellite),
        StateKey::Bias(1, r1.satellite),
    ]);
    assert_eq!(states.keys(), expected);
    // the baseline of the position after the position update (the single point solution)
    // and the base position
    let diff: [f64; 3] = core::array::from_fn(|k| START[k] - BASE[k]);
    let bl = norm(&diff);
    assert_eq!(states.value(ionosphere), 1e-6);
    assert_eq!(states.variance(ionosphere), c_start_variance(0.03, bl));
    let states = run(RtkIonosphere::Off);
    assert!(
        !states
            .keys()
            .iter()
            .any(|key| matches!(key, StateKey::Ionosphere(_)))
    );
}

// ---- the ionosphere-free combination ----

const GPS_L5: f64 = 1.17645E9; // `Code::L5Q` of GPS (IS-GPS-705)

fn iono_free_setup(frequencies: usize) -> Setup {
    let mut s = Setup::new();
    s.options.ionosphere = RtkIonosphere::IonoFree;
    s.options.frequencies = frequencies;
    s
}

/// The pair of `pair` with the code L5Q, a phase and a pseudorange in slot 2.
fn pair_with_l5(prn: u8) -> (ObsRecord, ObsRecord) {
    let (mut rover, mut base) = pair(prn);
    for (record, shift) in [(&mut rover, 0.0), (&mut base, 3.0)] {
        record.code[2] = Some(Code::L5Q);
        record.phase[2] = Some(60000.75 + 1000.0 * f64::from(prn) + shift);
        record.pseudorange[2] = Some(21000070.0 + 100.0 * f64::from(prn) + 4.0 * shift);
    }
    (rover, base)
}

/// The expected bias in m of two slots: the single differences of the phases and
/// the pseudoranges through the formulas of `c_iono_free`.
fn iono_free_bias(rover: &ObsRecord, base: &ObsRecord, (slot, freq2): (usize, f64)) -> f64 {
    let diff = |a: Option<f64>, b: Option<f64>| a.unwrap() - b.unwrap();
    let cp = (
        diff(rover.phase[0], base.phase[0]),
        diff(rover.phase[slot], base.phase[slot]),
    );
    let pr = (
        diff(rover.pseudorange[0], base.pseudorange[0]),
        diff(rover.pseudorange[slot], base.pseudorange[slot]),
    );
    c_iono_free(GPS_L1, freq2, cp, true) - c_iono_free(GPS_L1, freq2, pr, false)
}

/// The expected variance of a new bias with the combination: `(30 * length)^2`, with
/// `bias_std` 30 cycles and the second carrier `freq2`; equal to the engine value within
/// the rounding of the two forms of the length.
fn close_to_start_variance(got: f64, freq2: f64) -> bool {
    let std = 30.0 * c_cycle_length(GPS_L1, freq2);
    (got - std * std).abs() <= 1e-12 * got
}

/// With the ionosphere-free combination one call starts one bias per satellite, in slot
/// 0, with the bias in m of both slots and the variance `(bias_std * length)^2` with
/// `bias_std` 30 cycles and the length of one cycle; only the outage counter of slot 0
/// grows.
///
/// Source: known difference KD-RK16 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
#[test]
fn update_biases_starts_the_ionosphere_free_bias_in_metres() {
    let mut s = iono_free_setup(2);
    let pairs = [pair(1), pair(2)];
    s.call(30.0, &pairs);
    assert_eq!(s.states.keys().to_vec(), [s.key(0, 1), s.key(0, 2)]);
    for (rover, base) in &pairs {
        let key = s.key(0, rover.satellite.prn());
        assert_eq!(
            s.states.value(key),
            iono_free_bias(rover, base, (1, GPS_L2))
        );
        assert!(close_to_start_variance(s.states.variance(key), GPS_L2));
    }
    assert_eq!(s.track(1).outage, [1, 0, 0, 0]);
    // with 3 frequencies the second slot is 2
    let mut s = iono_free_setup(3);
    let (rover, base) = pair_with_l5(1);
    s.call(30.0, &[(rover.clone(), base.clone())]);
    assert_eq!(
        s.states.value(s.key(0, 1)),
        iono_free_bias(&rover, &base, (2, GPS_L5))
    );
    assert!(close_to_start_variance(
        s.states.variance(s.key(0, 1)),
        GPS_L5
    ));
}

/// Without the combination the options are used as they are, also for a record whose slots
/// 0 and 1 would make one (2 frequencies): the start variance is 900 (30 squared) and the
/// noise of a held bias is `1e-4 * 1e-4 * abs(tt)`, the numbers of RTKLIB-EX.
///
/// Source: known difference KD-RK16 of the module documentation of `rtklib2_core::rtk` (a
/// case where it gives the result of RTKLIB-EX); the expected values follow the RTKLIB-EX
/// rule.
#[test]
fn update_biases_without_the_combination_keeps_the_option_values() {
    let mut s = Setup::new();
    s.options.frequencies = 2;
    s.call(30.0, &[pair(1)]);
    let key = s.key(0, 1);
    assert_eq!(s.states.variance(key), 900.0);
    s.call(30.0, &[pair(1)]);
    assert_eq!(s.states.variance(key), 900.0 + (1e-4 * 1e-4) * 30.0);
}

/// This is known difference KD-RK16 of the module documentation of `rtklib2_core::rtk`:
/// in a call where the rover record of a satellite has no combination (slot 1 without a
/// code and a pseudorange, as the RINEX reader of RTKLIB-EX gives a slot without a
/// pseudorange), the noise of its held bias uses the length of the combination of its
/// last record with one: `(1e-4 * length)^2 * 30` on the variance 4.0, with the closed
/// form of the length for GPS L1/L2. A satellite that has had no combination holds no
/// bias, and its variance gets the noise `1e-4 * 1e-4 * 30` of RTKLIB-EX.
///
/// Source: known difference KD-RK16 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
#[test]
fn update_biases_keeps_the_cycle_length_for_a_record_without_the_combination() {
    let mut s = iono_free_setup(2);
    s.call(30.0, &[pair(1)]);
    let key = s.key(0, 1);
    s.states.init(key, s.states.value(key), 4.0);
    let without = |prn: u8| {
        let (mut rover, base) = pair(prn);
        rover.code[1] = None;
        rover.pseudorange[1] = None;
        (rover, base)
    };
    s.call(30.0, &[without(1), without(2)]);
    let std = 1e-4 * c_cycle_length(GPS_L1, GPS_L2);
    let wanted = 4.0 + std * std * 30.0;
    let got = s.states.variance(key);
    assert!((got - wanted).abs() <= 1e-12 * wanted, "{got} {wanted}");
    assert!(!s.states.contains(s.key(0, 2)));
    assert_eq!(s.states.variance(s.key(0, 2)), (1e-4 * 1e-4) * 30.0);
}

/// A slip of the second slot resets the bias with 2 frequencies (slot 1); with 3
/// frequencies the second slot is 2, so a slip in slot 1 does not reset and a slip in
/// slot 2 does. A reset bias starts again with the start variance (30 cycles times the
/// length of one cycle, squared); a bias that is not reset keeps its variance plus the
/// noise. Call 3, without a slip after the variance is set to 4.0 again, never resets:
/// the clear of the slip bits (the used slots, also with the combination, where the
/// number of state frequencies is 1) removed the bit of the slot of call 2, so that bit
/// does not stay for call 3.
///
/// Source: known difference KD-RK16 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
#[test]
fn update_biases_resets_the_ionosphere_free_bias_after_a_slip_of_the_second_slot() {
    // the bias noise of one call in m2: (1e-4 cycles * length)^2 * 30 s
    let noise = |freq2: f64| {
        let std = 1e-4 * c_cycle_length(GPS_L1, freq2);
        std * std * 30.0
    };
    let close = |got: f64, wanted: f64| (got - wanted).abs() <= 1e-12 * wanted;
    let cases = [(2, 1, true), (3, 1, false), (3, 2, true), (2, 0, true)];
    for (frequencies, slot, reset) in cases {
        let freq2 = if frequencies == 3 { GPS_L5 } else { GPS_L2 };
        let mut s = iono_free_setup(frequencies);
        let make = if frequencies == 3 { pair_with_l5 } else { pair };
        s.call(30.0, &[make(1)]);
        let key = s.key(0, 1);
        s.states.init(key, s.states.value(key), 4.0);
        let (mut rover, base) = make(1);
        rover.lli[slot] = LLI_SLIP;
        s.call(30.0, &[(rover, base)]);
        let got = s.states.variance(key);
        if reset {
            assert!(close_to_start_variance(got, freq2), "{frequencies} {slot}");
        } else {
            assert!(close(got, 4.0 + noise(freq2)), "{frequencies} {slot}");
        }
        // call 3 without a slip: no reset, the variance is 4.0 plus the noise
        s.states.init(key, s.states.value(key), 4.0);
        s.call(30.0, &[make(1)]);
        assert!(
            close(s.states.variance(key), 4.0 + noise(freq2)),
            "call 3: {frequencies} {slot}"
        );
    }
    // a call without a slip does not reset
    let mut s = iono_free_setup(2);
    s.call(30.0, &[pair(1)]);
    let key = s.key(0, 1);
    s.states.init(key, s.states.value(key), 4.0);
    s.call(30.0, &[pair(1)]);
    assert!(close(s.states.variance(key), 4.0 + noise(GPS_L2)));
}

/// With one frequency and the combination: the second slot of GPS is slot 2. An LLI flag
/// on it resets the bias (the start variance: `(30 * length)^2` with `bias_std` 30 cycles
/// and the length of one cycle of the combination). The slip of call 2 is cleared before
/// call 3, which has no flag: the bias keeps its variance 4.0 plus the noise. RTKLIB-EX
/// reads no flag on slot 2 with one frequency (known difference KD-RK5).
///
/// Source: known differences KD-RK5 and KD-RK16 of the module documentation of
/// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
#[test]
fn update_biases_clears_the_slip_of_slot_2_with_one_frequency() {
    let std = 1e-4 * c_cycle_length(GPS_L1, GPS_L5);
    let noise = std * std * 30.0;
    let close = |got: f64, wanted: f64| (got - wanted).abs() <= 1e-12 * wanted;
    let mut s = iono_free_setup(1);
    s.call(30.0, &[pair_with_l5(1)]);
    let key = s.key(0, 1);
    s.states.init(key, s.states.value(key), 4.0);
    let (mut rover, base) = pair_with_l5(1);
    rover.lli[2] = LLI_SLIP;
    s.call(30.0, &[(rover, base)]);
    assert!(close_to_start_variance(s.states.variance(key), GPS_L5));
    assert_eq!(s.track(1).slip[2] & LLI_SLIP, LLI_SLIP);
    s.states.init(key, s.states.value(key), 4.0);
    s.call(30.0, &[pair_with_l5(1)]);
    assert!(close(s.states.variance(key), 4.0 + noise));
    assert_eq!(s.track(1).slip[2] & LLI_SLIP, 0);
}

/// The half-cycle flag is set for slot 0 only with the ionosphere-free
/// combination; the detector of the loss of lock sets slot 1 from the base record (true:
/// no flag), and the loop then gives slot 0 false (a rover flag in slots 0 and 1).
/// Without it the loop sets both slots to false.
///
/// Source: the RTKLIB-EX rule (source read); no known difference is checked here.
#[test]
fn update_biases_sets_the_half_cycle_flag_of_slot_0_only() {
    for (ionosphere, expected) in [
        (RtkIonosphere::IonoFree, [false, true, false, false]),
        (RtkIonosphere::Off, [false, false, false, false]),
    ] {
        let mut s = iono_free_setup(2);
        s.options.ionosphere = ionosphere;
        let (mut rover, base) = pair(1);
        rover.lli[0] = LLI_HALFC;
        rover.lli[1] = LLI_HALFC;
        s.call(30.0, &[(rover, base)]);
        assert_eq!(s.track(1).half, expected, "{ionosphere:?}");
    }
}

/// With a phase or a pseudorange of one of the two slots missing, or no code
/// in slot 1 (no frequency), no bias starts.
#[test]
fn the_ionosphere_free_bias_needs_both_slots() {
    let breaks: [fn(&mut ObsRecord); 5] = [
        |r| r.phase[0] = None,
        |r| r.phase[1] = None,
        |r| r.pseudorange[0] = None,
        |r| r.pseudorange[1] = None,
        |r| r.code[1] = None,
    ];
    for (n, change) in breaks.into_iter().enumerate() {
        let mut s = iono_free_setup(2);
        let (mut rover, base) = pair(1);
        change(&mut rover);
        s.call(30.0, &[(rover, base)]);
        assert!(!s.states.contains(s.key(0, 1)), "case {n}");
    }
    // the unchanged pair starts a bias
    let mut s = iono_free_setup(2);
    s.call(30.0, &[pair(1)]);
    assert!(s.states.contains(s.key(0, 1)));
}

/// The vector is the position states minus the base position, and the length is
/// its norm, bit for bit. The expected vector is (-100, 200, -50) m, worked out by hand
/// from `START` and `BASE`; the expected length is the norm loop of RTKLIB-EX (the sum of
/// the squares from the last axis to the first, then the square root).
#[test]
fn the_baseline_length_is_the_norm_of_the_baseline_vector() {
    let states = nine_states([START[0], START[1], START[2]]);
    let vector = baseline_vector(&states, &EcefPosition::from_raw(BASE));
    assert_eq!(vector, [-100.0, 200.0, -50.0]);
    let mut sum = 0.0;
    for value in vector.iter().rev() {
        sum += value * value;
    }
    let expected = crate::math::sqrt(sum);
    assert_eq!(
        baseline_length(&states, &EcefPosition::from_raw(BASE)).to_bits(),
        expected.to_bits()
    );
}

/// A reset after a slip sets the channel bias of an SBAS satellite to 0 and keeps that
/// of a GLONASS satellite; without a slip both stay.
#[test]
fn a_slip_clears_the_channel_bias_of_sbas_and_keeps_that_of_glonass() {
    let sbas = Satellite::new(System::Sbas, 129).unwrap();
    let glonass = Satellite::new(System::Glonass, 1).unwrap();
    for (satellite, after_slip) in [(sbas, 0.0), (glonass, 0.25)] {
        for (lli, wanted) in [(1, after_slip), (0, 0.25)] {
            let mut s = Setup::new();
            s.tracks.track_mut(satellite, 2, 20, 0).channel_bias = [0.25; 4];
            let (mut rover, mut base) = pair(1);
            (rover.satellite, base.satellite) = (satellite, satellite);
            rover.lli[0] = lli;
            rover.pseudorange = [None; 4];
            s.call(30.0, &[(rover, base)]);
            let track = s.tracks.track_mut(satellite, 2, 20, 0);
            assert_eq!(track.channel_bias[0], wanted, "{satellite:?} {lli}");
        }
    }
}

// ---- the receiver bias of GLONASS ----

/// One call of `update_states` of auto calibration with the pair of G01, after `change`.
fn bias_call(s: &mut Setup, tt: f64, fixed: Option<[(f64, f64); 2]>) {
    let (r1, b1) = pair(1);
    let obs = [r1, b1];
    let nav = nav();
    let input = TimeUpdate {
        tt,
        solution: &START,
        mode: RtkMode::Kinematic,
        base_position: &EcefPosition::from_raw(BASE),
        obs: &obs,
        rover: &[0],
        base: &[1],
        nav: &nav,
        options: &s.options,
        fixed_glonass_bias: fixed,
    };
    update_states(&mut s.states, &mut s.tracks, &input, &mut s.events);
}

/// The value and variance of the bias states of the two frequencies.
fn glonass_states(states: &States) -> [(f64, f64); 2] {
    [0, 1].map(|f| {
        let key = StateKey::GlonassBias(f);
        (states.value(key), states.variance(key))
    })
}

/// A new bias starts at the value of the options plus 0.000001 with the variance of the
/// options; later its variance grows by `noise^2 * |tt|`, or the value and variance of the
/// last fix are taken. Both frequencies have a state, also with one frequency. The mode of
/// the integer search does not matter.
#[test]
fn the_glonass_bias_starts_grows_and_takes_the_fixed_value() {
    for mode in [AmbiguityMode::Off, AmbiguityMode::Continuous] {
        let mut s = Setup::new();
        s.options.frequencies = 1;
        s.options.systems = vec![System::Gps, System::Glonass];
        s.options.ambiguity.mode = mode;
        s.options.ambiguity.glonass = GlonassAmbiguity::AutoCalibration;
        s.options.ambiguity.glonass_bias = 0.25;
        s.options.ambiguity.glonass_bias_variance = 0.5;
        s.options.ambiguity.glonass_bias_noise = 0.125;
        bias_call(&mut s, 0.0, None);
        assert_eq!(glonass_states(&s.states), [(0.25 + 1e-6, 0.5); 2]);
        bias_call(&mut s, -32.0, None);
        assert_eq!(glonass_states(&s.states), [(0.25 + 1e-6, 1.0); 2]);
        bias_call(&mut s, 30.0, Some([(0.75, 0.125), (-0.5, 0.0625)]));
        assert_eq!(glonass_states(&s.states), [(0.75, 0.125), (-0.5, 0.0625)]);
    }
}

/// Without the mode auto calibration, and without GLONASS in the systems, there is no
/// state.
#[test]
fn the_glonass_bias_needs_auto_calibration_and_glonass() {
    use GlonassAmbiguity::{AutoCalibration, FixAndHold, Off, On};
    let with = vec![System::Gps, System::Glonass];
    for (glonass, systems) in [
        (Off, with.clone()),
        (On, with.clone()),
        (FixAndHold, with),
        (AutoCalibration, vec![System::Gps]),
    ] {
        let mut s = Setup::new();
        s.options.ambiguity.glonass = glonass;
        s.options.systems = systems;
        bias_call(&mut s, 0.0, None);
        assert_eq!(glonass_states(&s.states), [(0.0, 0.0); 2], "{glonass:?}");
    }
}
