//! Unit tests of the integer search. The expected values are worked out by hand from the
//! rules of RTKLIB-EX (source read): what no stored C run holds. The tests call the search
//! itself. It gives no error by its type, so a failed search cannot make `solve` fail.

use super::super::residuals::{DoubleDifferenceInput, Look, ZeroDifference, double_differences};
use super::super::state::ObsRecord;
use super::super::{DoubleDifferencePass, Receiver, Rtk, RtkIonosphere, RtkMode};
use super::*;
use crate::coord::EcefPosition;
use crate::ephemeris::{Ephemeris, GroupDelay, Navigation};
use crate::obs::{ObsEpoch, SatObs, SignalObs};
use crate::signal::Code;
use crate::spp::{Solution, SolutionStatus};
use crate::time::Time;
use alloc::vec;

/// The variance of each state of the made-up engines, but of the biases of a test.
const VARIANCE: f64 = 0.01;

fn gps(prn: u8) -> Satellite {
    Satellite::new(System::Gps, prn).unwrap()
}

/// The parts of an engine that a search reads and writes.
struct Parts {
    options: RtkOptions,
    states: States,
    tracks: Tracks,
    satellites: Vec<Satellite>,
    state: AmbiguityState,
    events: Vec<RtkEvent>,
    attempts: Vec<AmbiguityAttempt>,
}

impl Parts {
    /// One frequency, the mode continuous, at least 3 satellites, a position of variance
    /// 0.01 and one valid satellite for each bias (cycles) of variance 0.01, without
    /// covariances.
    fn new(systems: &[System], biases: &[(Satellite, f64)]) -> Parts {
        // two pairs of three satellites are enough
        let ambiguity = AmbiguityOptions {
            mode: AmbiguityMode::Continuous,
            min_fixed_satellites: 3,
            ..AmbiguityOptions::default()
        };
        let options = RtkOptions {
            frequencies: 1,
            systems: systems.to_vec(),
            ambiguity,
            ..RtkOptions::default()
        };
        let mut states = States::new();
        for i in 0..3 {
            states.init(StateKey::Position(i), 1.0e6, VARIANCE);
        }
        let mut tracks = Tracks::new();
        for &(satellite, bias) in biases {
            states.init(StateKey::Bias(0, satellite), bias, VARIANCE);
            let track = tracks.track_mut(satellite, 1, 20, 0);
            track.valid[0] = true;
            track.azel = Some([0.0, 1.0]);
        }
        Parts {
            options,
            states,
            tracks,
            satellites: biases.iter().map(|&(satellite, _)| satellite).collect(),
            state: AmbiguityState::default(),
            events: Vec::new(),
            attempts: Vec::new(),
        }
    }

    fn track(&mut self, satellite: Satellite) -> &mut SatTrack {
        self.tracks.track_mut(satellite, 1, 20, 0)
    }

    fn search(&mut self) -> Search<'_> {
        Search {
            options: &self.options,
            states: &self.states,
            tracks: &mut self.tracks,
            satellites: &self.satellites,
            state: &mut self.state,
            events: &mut self.events,
            attempts: &mut self.attempts,
        }
    }

    fn resolve(&mut self) -> Resolution {
        resolve(&mut self.search())
    }

    /// The other satellite of each pair of the one search.
    fn others(&self) -> Vec<Satellite> {
        assert_eq!(self.attempts.len(), 1);
        self.attempts[0].pairs.iter().map(|p| p.satellite).collect()
    }
}

/// Three satellites whose double differences are 3.001 and 5 cycles from the reference.
fn near_integers() -> Parts {
    let biases = [(gps(1), 10.0), (gps(2), 6.999), (gps(3), 5.0)];
    Parts::new(&[System::Gps], &biases)
}

/// The mode off: no event, no search and no ratio.
#[test]
fn the_mode_off_does_nothing() {
    let mut parts = near_integers();
    parts.options.ambiguity.mode = AmbiguityMode::Off;
    let resolution = parts.resolve();
    assert_eq!(resolution.ratio, None);
    assert!(resolution.fixed.is_none());
    assert_eq!(parts.events, []);
    assert_eq!(parts.attempts, []);
}

/// A threshold below 1 and a position variance above the limit skip the search; a variance
/// at the limit does not.
#[test]
fn the_search_is_skipped_by_the_threshold_and_the_position_variance() {
    let mut parts = near_integers();
    parts.options.ambiguity.ratio_threshold = 0.99;
    assert_eq!(parts.resolve().ratio, None);
    parts.options.ambiguity.ratio_threshold = 3.0;
    parts.options.position_variance_limit = 0.005;
    assert_eq!(parts.resolve().ratio, None);
    let skipped = RtkEvent::AmbiguitySearchSkipped {
        position_variance: f64::from(VARIANCE as f32),
    };
    assert_eq!(parts.events, [skipped.clone(), skipped]);
    assert_eq!(parts.attempts, []);
    parts.options.position_variance_limit = f64::from(VARIANCE as f32);
    assert!(parts.resolve().fixed.is_some());
}

/// A half cycle that is not resolved leaves a satellite out, also as reference; so does a
/// negative lock count.
#[test]
fn a_half_cycle_flag_and_a_negative_lock_leave_a_satellite_out() {
    let biases = [(gps(1), 9.0), (gps(2), 10.0), (gps(3), 7.0), (gps(4), 5.0)];
    let mut parts = Parts::new(&[System::Gps], &biases);
    parts.track(gps(1)).slip[0] = LLI_HALFC;
    parts.track(gps(3)).lock[0] = -1;
    parts.resolve();
    assert_eq!(parts.others(), [gps(4)]);
    assert_eq!(parts.attempts[0].pairs[0].reference, gps(2));
    let flags = [1, 2, 3, 4].map(|prn| parts.track(gps(prn)).fix[0]);
    assert_eq!(flags, [LEFT_OUT, USED, LEFT_OUT, USED]);
}

/// An SBAS satellite follows the GLONASS switch when GLONASS is a system, else it is in the
/// search when SBAS is a system.
#[test]
fn an_sbas_satellite_follows_the_glonass_switch() {
    let sbas = Satellite::new(System::Sbas, 129).unwrap();
    let biases = [(gps(1), 10.0), (gps(2), 7.0), (sbas, 5.0)];
    let with_glonass = [System::Gps, System::Sbas, System::Glonass];
    let cases = [
        (&with_glonass[..], GlonassAmbiguity::On, vec![gps(2), sbas]),
        (&with_glonass[..], GlonassAmbiguity::Off, vec![gps(2)]),
        (
            &with_glonass[..2],
            GlonassAmbiguity::Off,
            vec![gps(2), sbas],
        ),
    ];
    for (systems, glonass, others) in cases {
        let mut parts = Parts::new(systems, &biases);
        parts.options.ambiguity.glonass = glonass;
        parts.resolve();
        assert_eq!(parts.others(), others, "{systems:?} {glonass:?}");
    }
}

fn glonass(prn: u8) -> Satellite {
    Satellite::new(System::Glonass, prn).unwrap()
}

/// Two GPS, two GLONASS and one SBAS satellite of all three systems, the GLONASS mode
/// fix-and-hold; `gps2` is the bias (cycles) of the second GPS satellite, `hold` says
/// whether the engine has held integers.
fn learning_parts(gps2: f64, hold: bool) -> Parts {
    let sbas = Satellite::new(System::Sbas, 129).unwrap();
    let systems = [System::Gps, System::Glonass, System::Sbas];
    let biases = [
        (gps(1), 10.0),
        (gps(2), gps2),
        (sbas, 5.0),
        (glonass(1), 4.0),
        (glonass(2), 1.0),
    ];
    let mut parts = Parts::new(&systems, &biases);
    parts.options.ambiguity.glonass = GlonassAmbiguity::FixAndHold;
    parts.state.held = hold;
    parts
}

/// Before the first hold neither GLONASS nor SBAS takes part, so there is one search of the
/// GPS pair. After it both take part.
#[test]
fn glonass_waits_for_the_first_hold() {
    let sbas = Satellite::new(System::Sbas, 129).unwrap();
    for (hold, others) in [
        (false, vec![gps(2)]),
        (true, vec![gps(2), sbas, glonass(2)]),
    ] {
        // near integers, not on them: a best squared norm of 0 would give the ratio 0
        let mut parts = learning_parts(6.999, hold);
        parts.resolve();
        assert_eq!(parts.attempts.len(), 1, "{hold}");
        assert_eq!(parts.others(), others, "{hold}");
    }
}

/// A search with GLONASS that fails its ratio test is followed by one without GLONASS and
/// without SBAS. The bias of the second GPS satellite is half a cycle from an integer, so
/// both searches fail.
#[test]
fn a_failed_search_with_glonass_is_repeated_without_it() {
    let mut parts = learning_parts(7.5, true);
    parts.resolve();
    let pairs: Vec<Vec<Satellite>> = parts
        .attempts
        .iter()
        .map(|attempt| attempt.pairs.iter().map(|pair| pair.satellite).collect())
        .collect();
    let sbas = Satellite::new(System::Sbas, 129).unwrap();
    assert_eq!(pairs, [vec![gps(2), sbas, glonass(2)], vec![gps(2)]]);
}

/// The ratio of a solution is at most 999.9.
#[test]
fn the_ratio_is_at_most_999_9() {
    let mut parts = near_integers();
    let resolution = parts.resolve();
    assert_eq!(resolution.ratio, Some(999.9_f32));
    let norms = parts.attempts[0].squared_norms.unwrap();
    assert!(norms[1] / norms[0] > 1000.0, "{norms:?}");
}

/// Exact integers give the best squared norm 0: the search passes with the ratio 0.
#[test]
fn a_best_squared_norm_of_zero_passes_with_the_ratio_zero() {
    let biases = [(gps(1), 10.0), (gps(2), 7.0), (gps(3), 5.0)];
    let mut parts = Parts::new(&[System::Gps], &biases);
    let resolution = parts.resolve();
    assert_eq!(parts.attempts[0].squared_norms.unwrap()[0], 0.0);
    assert_eq!(resolution.ratio, Some(0.0));
    assert!(resolution.fixed.is_some());
    assert_eq!(parts.attempts[0].outcome, AmbiguityOutcome::Fixed);
}

/// One pair alone passes the test and gives fixed states, but the epoch stays float.
#[test]
fn one_pair_alone_stays_float() {
    let mut parts = Parts::new(&[System::Gps], &[(gps(1), 10.0), (gps(2), 6.999)]);
    parts.options.ambiguity.min_fixed_satellites = 2;
    let resolution = parts.resolve();
    assert!(resolution.ratio.is_some());
    assert!(resolution.fixed.is_none());
    assert_eq!(parts.attempts[0].outcome, AmbiguityOutcome::Fixed);
    assert_eq!(parts.state.fixed.len(), 3);
}

/// Fewer pairs than the least number of satellites minus 1: no step of integers.
#[test]
fn too_few_pairs_end_the_search() {
    let mut parts = Parts::new(&[System::Gps], &[(gps(1), 10.0), (gps(2), 7.0)]);
    let resolution = parts.resolve();
    assert_eq!(resolution.ratio, None);
    assert_eq!(parts.events, [RtkEvent::TooFewAmbiguities { count: 1 }]);
    assert_eq!(parts.attempts[0].outcome, AmbiguityOutcome::TooFewPairs);
}

/// With a least number of 0 or 1 satellites no pair reaches the integer step, which refuses
/// an empty input.
#[test]
fn no_pair_with_a_low_minimum_gives_a_search_error() {
    for minimum in [0, 1] {
        let mut parts = Parts::new(&[System::Gps], &[(gps(1), 10.0)]);
        parts.options.ambiguity.min_fixed_satellites = minimum;
        assert!(parts.resolve().fixed.is_none());
        let error = Error::InvalidSize;
        assert_eq!(
            parts.events,
            [RtkEvent::AmbiguitySearchFailed {
                error: error.clone()
            }]
        );
        let outcome = AmbiguityOutcome::SearchFailed(error);
        assert_eq!(parts.attempts[0].outcome, outcome, "{minimum}");
    }
}

/// A covariance of the pairs that is not positive definite: the integer step fails, the
/// epoch stays float.
#[test]
fn a_failed_integer_step_leaves_the_epoch_float() {
    let mut parts = near_integers();
    for (a, b) in [(1, 2), (2, 1)] {
        let (a, b) = (StateKey::Bias(0, gps(a)), StateKey::Bias(0, gps(b)));
        parts.states.set_covariance(a, b, VARIANCE);
    }
    let resolution = parts.resolve();
    assert_eq!(resolution.ratio, None);
    assert!(resolution.fixed.is_none());
    let error = Error::NotPositiveDefinite;
    assert_eq!(
        parts.events,
        [RtkEvent::AmbiguitySearchFailed {
            error: error.clone()
        }]
    );
    assert_eq!(
        parts.attempts[0].outcome,
        AmbiguityOutcome::SearchFailed(error)
    );
    assert!(parts.state.fixed.is_empty());
}

/// The integer step reads the part below the diagonal only, the inverse reads all: with a
/// full matrix [2 4; 1 2] the step passes and the inverse fails. The epoch stays float, the
/// ratio stays and the fixed states hold the float values.
#[test]
fn a_covariance_without_an_inverse_leaves_the_epoch_float() {
    let mut parts = near_integers();
    for (prn, variance) in [(1, 1.0), (2, 1.0), (3, 1.0)] {
        let value = parts.states.value(StateKey::Bias(0, gps(prn)));
        parts
            .states
            .init(StateKey::Bias(0, gps(prn)), value, variance);
    }
    let (second, third) = (StateKey::Bias(0, gps(2)), StateKey::Bias(0, gps(3)));
    parts.states.set_covariance(second, third, 3.0);
    let resolution = parts.resolve();
    assert!(resolution.ratio.is_some());
    assert!(resolution.fixed.is_none());
    assert_eq!(parts.attempts[0].outcome, AmbiguityOutcome::NotInvertible);
    let error = Error::SingularMatrix;
    assert_eq!(parts.events, [RtkEvent::AmbiguitySearchFailed { error }]);
    assert_eq!(parts.state.value(StateKey::Position(0)), Some(1.0e6));
}

/// The pass with the fixed states writes the valid flags of the tracks and makes no row of
/// the filter: a phase row inside the limit sets the flag, one outside clears it.
#[test]
fn the_fixed_pass_writes_the_valid_flags() {
    let time = Time::from_gps_week(2000, 0.0).unwrap();
    let record = |satellite| ObsRecord {
        satellite,
        receiver: Receiver::Rover,
        time,
        code: [None; MAX_FREQUENCIES],
        phase: [None; MAX_FREQUENCIES],
        pseudorange: [None; MAX_FREQUENCIES],
        doppler: [None; MAX_FREQUENCIES],
        snr: [None; MAX_FREQUENCIES],
        pseudorange_std: [0.0; MAX_FREQUENCIES],
        phase_std: [0.0; MAX_FREQUENCIES],
        lli: [0; MAX_FREQUENCIES],
    };
    let difference = |phase, elevation| {
        let mut out = ZeroDifference::default();
        out.phase[0] = Some(phase);
        out.frequency[0] = Some(1.57542e9);
        out.look = Some(Look {
            unit: [0.0, 0.0, 1.0],
            azimuth: 0.0,
            elevation,
        });
        out
    };
    let records = [record(gps(1)), record(gps(2))];
    let base_position = EcefPosition::from_raw([6.4e6, 0.0, 0.0]);
    let nav = Navigation::new(Vec::new(), None);
    let mut parts = near_integers();
    // residual of the pair: the phase of the reference minus that of the other (m)
    for (other, valid) in [(1.0, true), (-1000.0, false)] {
        let rover = [difference(1.5, 1.0), difference(other, 0.5)];
        let base = [difference(1.0, 1.0), difference(1.0, 0.5)];
        let rows = double_differences(
            &DoubleDifferenceInput {
                records: &records,
                base_records: &records,
                rover: &rover,
                base: &base,
                pairs: &[(0, 0), (1, 1)],
                states: &parts.states,
                base_position: &base_position,
                time,
                dt: 0.0,
                options: &parts.options,
                nav: &nav,
            },
            &mut parts.tracks,
            &mut parts.events,
            DoubleDifferencePass::Fixed,
        );
        assert!(rows.rows.is_empty());
        assert_eq!(parts.track(gps(2)).valid[0], valid, "{other}");
    }
    assert_eq!(parts.track(gps(2)).reject_count[0], 1);
}

/// Five satellites whose ratio test fails.
fn poor_integers() -> Parts {
    let biases = [(1, 10.0), (2, 6.5), (3, 4.6), (4, 2.45), (5, 0.55)];
    Parts::new(&[System::Gps], &biases.map(|(prn, bias)| (gps(prn), bias)))
}

/// The satellite that is left out in turn, after `before`, with the pairs and the ratio of
/// the epoch before.
fn left_out_after(before: Option<u8>, pair_count: u32, last_ratio: f32) -> Option<Satellite> {
    let mut parts = poor_integers();
    parts.options.elevation_mask = 0.5;
    // satellite 1 is below the elevation mask of the run
    parts.track(gps(1)).azel = Some([0.0, 0.1]);
    parts.state.left_out = before.map(gps);
    (parts.state.pair_count, parts.state.last_ratio) = (pair_count, last_ratio);
    leave_one_out(&mut parts.search()).map(|(satellite, _)| satellite)
}

/// One satellite is left out in turn after a failed ratio test with enough pairs: the next
/// one above the elevation mask of the run, the first one again after the last.
#[test]
fn one_satellite_is_left_out_in_turn() {
    assert_eq!(left_out_after(None, 10, 1.0), Some(gps(2)));
    assert_eq!(left_out_after(Some(2), 10, 1.0), Some(gps(3)));
    assert_eq!(left_out_after(Some(5), 10, 1.0), Some(gps(2)));
    assert_eq!(left_out_after(None, 9, 1.0), None);
    assert_eq!(left_out_after(None, 10, 3.0), None);
}

/// A left-out satellite comes back below the threshold and below 1.5 times the ratio of the
/// epoch before.
#[test]
fn a_left_out_satellite_comes_back_below_one_and_a_half_times_the_ratio() {
    for (ratio, back) in [(1.49, true), (1.5, false), (3.0, false)] {
        let mut parts = poor_integers();
        parts.state.last_ratio = 1.0;
        parts.track(gps(2)).lock[0] = -12;
        let locks = [7; MAX_FREQUENCIES];
        give_back(&mut parts.search(), gps(2), locks, ratio);
        let lock = parts.track(gps(2)).lock[0];
        assert_eq!(lock, if back { 7 } else { -12 }, "{ratio}");
        assert_eq!(parts.events.len(), usize::from(back), "{ratio}");
    }
}

/// The new satellites wait 2, 4, 6 and so on epochs more than the least lock count, and the
/// search runs again. A first search with too few pairs starts no second one.
#[test]
fn new_satellites_wait_when_the_ratio_becomes_much_worse() {
    let mut parts = poor_integers();
    parts.options.min_lock = 1;
    parts.state.last_ratio = 5.0;
    parts.resolve();
    let locks = [1, 2, 3, 4, 5].map(|prn| parts.track(gps(prn)).lock[0]);
    assert_eq!(locks, [-3, -5, -7, -9, -11]);
    assert_eq!(parts.attempts.len(), 2);
    let mut parts = poor_integers();
    parts.options.ambiguity.min_fixed_satellites = 6;
    parts.state.last_ratio = 5.0;
    parts.resolve();
    assert_eq!(parts.attempts.len(), 1);
    assert_eq!(parts.events, [RtkEvent::TooFewAmbiguities { count: 4 }]);
}

/// A skipped epoch forgets the ratios and the number of pairs of the epoch before.
#[test]
fn a_skipped_epoch_forgets_the_ratios() {
    let mut parts = poor_integers();
    (parts.state.first_ratio, parts.state.last_ratio) = (4.0, 5.0);
    parts.state.pair_count = 20;
    parts.options.position_variance_limit = 0.005;
    parts.resolve();
    let state = &parts.state;
    let kept = (state.first_ratio, state.last_ratio, state.pair_count);
    assert_eq!(kept, (0.0, 0.0, 0));
}

/// The ionosphere-free combination: no search, no event and no ratio.
#[test]
fn the_ionosphere_free_combination_searches_nothing() {
    let mut parts = near_integers();
    parts.options.ionosphere = RtkIonosphere::IonoFree;
    assert_eq!(parts.resolve().ratio, None);
    assert_eq!(parts.events, []);
    assert_eq!(parts.attempts, []);
}

/// The number of fixed epochs in a row grows with a fixed epoch and is 0 after a float one.
/// No output shows the number, so the state is read here.
#[test]
fn a_float_epoch_sets_the_count_of_fixed_epochs_to_zero() {
    let mut state = AmbiguityState::default();
    state.count_epoch(true);
    state.count_epoch(true);
    assert_eq!(state.fixed_epochs, 2);
    state.count_epoch(false);
    assert_eq!(state.fixed_epochs, 0);
}

/// Made-up states of one frequency for a hold: each satellite has the flag used, the
/// elevation 1 rad and a bias (cycles) of variance 0.25, without covariances.
fn held_parts(biases: &[(Satellite, f64)]) -> Parts {
    let mut parts = Parts::new(&[System::Gps, System::Galileo], biases);
    parts.options.ambiguity.min_hold_pairs = 1;
    parts.options.ambiguity.hold_variance = 0.5;
    for &(satellite, bias) in biases {
        parts.states.init(StateKey::Bias(0, satellite), bias, 0.25);
        parts.track(satellite).fix[0] = USED;
    }
    parts
}

impl Parts {
    /// A hold with the fixed biases `fixed` (cycles).
    fn hold(&mut self, fixed: &[(Satellite, f64)]) {
        let biases: Vec<(StateKey, f64)> = fixed
            .iter()
            .map(|&(satellite, value)| (StateKey::Bias(0, satellite), value))
            .collect();
        hold(
            &self.options,
            &mut self.states,
            &mut self.tracks,
            &biases,
            &mut self.state,
            &mut self.events,
        );
    }

    fn bias(&self, satellite: Satellite) -> f64 {
        self.states.value(StateKey::Bias(0, satellite))
    }

    /// The variance of the difference of the biases of two satellites.
    fn difference_variance(&self, a: Satellite, b: Satellite) -> f64 {
        let (a, b) = (StateKey::Bias(0, a), StateKey::Bias(0, b));
        let p = |x, y| self.states.covariance(x, y);
        p(a, a) - p(a, b) - p(b, a) + p(b, b)
    }

    fn flags(&mut self, satellites: &[Satellite]) -> Vec<u8> {
        satellites.iter().map(|&s| self.track(s).fix[0]).collect()
    }
}

/// One pair is one direct measurement of the double difference. Its variance is
/// P = 0.25 + 0.25 and that of the measurement R = 0.5: the difference 2.5 moves by
/// P / (P + R) = 1/2 of its distance to the integer 3, to 2.75, and its variance is
/// P R / (P + R) = 0.25. Source: the Kalman gain of one direct measurement.
#[test]
fn a_hold_of_one_pair_moves_it_by_the_gain_of_one_measurement() {
    let mut parts = held_parts(&[(gps(1), 10.0), (gps(2), 7.5)]);
    parts.hold(&[(gps(1), 10.0), (gps(2), 7.0)]);
    assert_eq!(parts.events, [RtkEvent::AmbiguitiesHeld { count: 1 }]);
    assert_eq!(parts.bias(gps(1)) - parts.bias(gps(2)), 2.75);
    assert_eq!(parts.difference_variance(gps(1), gps(2)), 0.25);
    assert!(parts.state.held);
    assert_eq!(parts.flags(&[gps(1), gps(2)]), [HELD, HELD]);
}

/// Below the mask of the hold a satellite keeps the flag used, and the first satellite
/// above it is the reference: G01 is below, so the one pair is G02 and G03. Their fixed
/// difference is 6 - 4 = 2, the float one 2.5, so it moves to 2.25.
#[test]
fn a_satellite_below_the_mask_of_the_hold_is_not_held() {
    let satellites = [gps(1), gps(2), gps(3)];
    let mut parts = held_parts(&[(gps(1), 10.0), (gps(2), 6.5), (gps(3), 4.0)]);
    parts.options.ambiguity.hold_elevation_mask = 0.5;
    parts.track(gps(1)).azel = Some([0.0, 0.25]);
    parts.hold(&[(gps(2), 6.0), (gps(3), 4.0)]);
    assert_eq!(parts.events, [RtkEvent::AmbiguitiesHeld { count: 1 }]);
    assert_eq!(parts.flags(&satellites), [USED, HELD, HELD]);
    assert_eq!(parts.bias(gps(1)), 10.0);
    assert_eq!(parts.bias(gps(2)) - parts.bias(gps(3)), 2.25);
}

/// Each group of systems has its own reference: two GPS and two Galileo satellites give two
/// pairs, not three. A satellite that the search left out has no part.
#[test]
fn each_group_of_systems_has_its_own_reference() {
    let galileo = |prn| Satellite::new(System::Galileo, prn).unwrap();
    let satellites = [gps(1), gps(2), gps(3), galileo(1), galileo(2)];
    let biases = satellites.map(|satellite| (satellite, 5.0));
    let mut parts = held_parts(&biases);
    parts.track(gps(3)).fix[0] = LEFT_OUT;
    parts.hold(&[]);
    assert_eq!(parts.events, [RtkEvent::AmbiguitiesHeld { count: 2 }]);
    assert_eq!(parts.flags(&satellites), [HELD, HELD, LEFT_OUT, HELD, HELD]);
}

/// With fewer pairs than the least number only the flags change.
#[test]
fn too_few_pairs_change_the_flags_only() {
    let mut parts = held_parts(&[(gps(1), 10.0), (gps(2), 7.5)]);
    parts.options.ambiguity.min_hold_pairs = 2;
    let before = parts.states.clone();
    parts.hold(&[(gps(1), 10.0), (gps(2), 7.0)]);
    assert_eq!(parts.events, [RtkEvent::TooFewToHold { count: 1 }]);
    assert_eq!(parts.states, before);
    assert!(!parts.state.held);
    assert_eq!(parts.flags(&[gps(1), gps(2)]), [HELD, HELD]);
}

/// A hold in the GLONASS mode fix-and-hold with fixed biases equal to the float ones, so
/// the filter step moves nothing. Against the reference the other satellite of GLONASS and
/// the SBAS satellite have the fraction 0.3 of a cycle, of which the gain 0.01 moves 0.003
/// cycles from the phase bias to the channel bias. The second GPS satellite, the references
/// and a satellite that is not valid or has a negative lock count do not move. No C check:
/// no stored run has SBAS satellites.
#[test]
fn a_hold_moves_a_part_of_the_fraction_into_the_channel_bias() {
    let sbas = Satellite::new(System::Sbas, 129).unwrap();
    let biases = [
        (gps(1), 10.0),
        (gps(2), 7.3),
        (sbas, 12.3),
        (glonass(1), 4.0),
        (glonass(2), 6.3),
        (glonass(3), 8.3),
        (glonass(4), 9.3),
    ];
    for mode in [GlonassAmbiguity::FixAndHold, GlonassAmbiguity::On] {
        let mut parts = held_parts(&biases);
        parts.options.ambiguity.glonass = mode;
        parts.track(glonass(3)).valid[0] = false;
        parts.track(glonass(4)).lock[0] = -1;
        parts.hold(&[]);
        let learns = mode == GlonassAmbiguity::FixAndHold;
        for (satellite, bias) in biases {
            let moves = learns && (satellite == sbas || satellite == glonass(2));
            let moved = if moves { 0.003 } else { 0.0 };
            let what = format!("{mode:?} {satellite:?}");
            assert!(
                (parts.bias(satellite) - (bias - moved)).abs() < 1e-12,
                "{what}"
            );
            let channel = parts.track(satellite).channel_bias[0];
            assert!((channel - moved).abs() < 1e-12, "{what}: {channel}");
        }
    }
}

/// Known difference KD-RK19: at a third frequency the fraction of a GLONASS bias stays
/// where it is, that of an SBAS bias moves as at the other frequencies.
#[test]
fn a_third_glonass_frequency_keeps_its_fraction() {
    let sbas = Satellite::new(System::Sbas, 129).unwrap();
    let satellites = [gps(1), sbas, glonass(1), glonass(2)];
    let biases = [10.0, 12.3, 4.0, 6.3];
    let mut parts = held_parts(&[(gps(1), 10.0)]);
    parts.options.frequencies = 3;
    parts.options.ambiguity.glonass = GlonassAmbiguity::FixAndHold;
    for (satellite, bias) in satellites.into_iter().zip(biases) {
        let track = parts.track(satellite);
        (track.valid, track.fix) = ([true; MAX_FREQUENCIES], [USED; MAX_FREQUENCIES]);
        for f in 0..3 {
            parts.states.init(StateKey::Bias(f, satellite), bias, 0.25);
        }
    }
    parts.hold(&[]);
    for f in 0..3 {
        let moved = |satellite| parts.tracks.get(satellite).unwrap().channel_bias[f];
        let glonass_moved = if f < 2 { 0.003 } else { 0.0 };
        assert!(
            (moved(glonass(2)) - glonass_moved).abs() < 1e-12,
            "L{}",
            f + 1
        );
        assert!((moved(sbas) - 0.003).abs() < 1e-12, "L{}", f + 1);
        let left = parts.states.value(StateKey::Bias(f, glonass(2)));
        assert!((left - (6.3 - glonass_moved)).abs() < 1e-12, "L{}", f + 1);
    }
}

/// A fraction of a difference above 2^31 cycles has a defined value: at 1e10 + 0.25 the
/// nearest integer is 1e10, so the gain 0.01 moves 0.0025 cycles.
#[test]
fn a_hold_rounds_a_large_difference() {
    let mut parts = held_parts(&[(glonass(1), 1.0), (glonass(2), 1e10 + 1.25)]);
    parts.options.ambiguity.glonass = GlonassAmbiguity::FixAndHold;
    parts.hold(&[]);
    let channel = parts.track(glonass(2)).channel_bias[0];
    assert!((channel - 0.0025).abs() < 1e-6, "{channel}");
}

/// Known difference D20: a channel bias that is not finite makes the tracks not finite, so
/// the engine refuses the call that wrote it.
#[test]
fn a_channel_bias_that_is_not_finite_is_seen() {
    let mut tracks = Tracks::new();
    tracks.track_mut(glonass(1), 1, 20, 0).channel_bias[1] = 0.5;
    assert!(tracks.is_finite());
    tracks.track_mut(glonass(1), 1, 20, 0).channel_bias[1] = f64::NAN;
    assert!(!tracks.is_finite());
}

/// Made-up circular GPS orbits and ranges of one time, GPS L1, those of the example of the
/// module documentation of `rtklib2_core::rtk`, with integer ambiguities: an engine with
/// the static mode fixes each epoch.
struct Scene {
    rover: ObsEpoch,
    base: ObsEpoch,
    nav: Navigation,
}

impl Scene {
    fn new() -> Scene {
        let time = Time::from_gps_week(2300, 0.0).unwrap();
        // ascending node (rad), mean anomaly (rad), base range (m), rover range (m)
        let inputs = [
            (0.0, -1.0, 23729004.071619, 23729013.123425),
            (0.0, 1.0, 23728865.363996, 23728856.312326),
            (-0.9, -0.5, 25100746.988286, 25100758.100586),
            (-0.9, 0.5, 22193453.682535, 22193457.568590),
            (0.9, -0.5, 22193441.582558, 22193437.696777),
            (0.9, 0.5, 25100636.637409, 25100625.525183),
            (0.0, 0.0, 20181986.000304, 20181986.000431),
            (0.5, 0.0, 21184611.715012, 21184605.704349),
        ];
        let empty = ObsEpoch {
            time,
            satellites: Vec::new(),
            code_selection: None,
        };
        let (mut rover, mut base) = (empty.clone(), empty);
        let mut records = Vec::new();
        let wavelength = 299_792_458.0 / 1_575_420_000.0;
        for (index, (node, anomaly, base_range, rover_range)) in inputs.into_iter().enumerate() {
            let satellite = gps((index + 1) as u8);
            records.push(Ephemeris {
                satellite,
                iode: 1,
                iodc: 1,
                sva: 0,
                svh: 0,
                week: 2300,
                code: 0,
                flag: 0,
                toe: time,
                toc: time,
                ttr: time,
                a: 26_560_000.0,
                e: 0.0,
                i0: 1.0,
                omg0: node,
                omg: 0.0,
                m0: anomaly,
                deln: 0.0,
                omgd: 0.0,
                idot: 0.0,
                crc: 0.0,
                crs: 0.0,
                cuc: 0.0,
                cus: 0.0,
                cic: 0.0,
                cis: 0.0,
                toes: 0.0,
                fit: 0.0,
                f0: 0.0,
                f1: 0.0,
                f2: 0.0,
                group_delay: GroupDelay::Tgd(0.0),
            });
            for (epoch, range) in [(&mut base, base_range), (&mut rover, rover_range)] {
                epoch.satellites.push(SatObs {
                    satellite,
                    signals: vec![SignalObs {
                        pseudorange: Some(range),
                        phase: Some(range / wavelength + 100.0 + index as f64),
                        snr: Some(45.0),
                        ..SignalObs::new(Code::L1C)
                    }],
                });
            }
        }
        Scene {
            rover,
            base,
            nav: Navigation::new(records, None),
        }
    }

    /// An engine with `mode` whose hold starts at the third fixed epoch in a row.
    fn engine(mode: AmbiguityMode) -> Rtk {
        let mut options = RtkOptions {
            frequencies: 1,
            mode: RtkMode::Static,
            dynamics: false,
            // one epoch of one frequency is above the default limit
            position_variance_limit: 100.0,
            ..RtkOptions::default()
        };
        options.ambiguity.mode = mode;
        options.ambiguity.min_fixed_epochs = 3;
        Rtk::new(options).unwrap()
    }

    fn solve(&self, rtk: &mut Rtk) -> Result<Solution, Error> {
        let base_position = EcefPosition::from_raw([6_378_137.0, 0.0, 0.0]);
        rtk.solve(&self.rover, &self.base, &base_position, &self.nav)
    }

    /// Solves one epoch and gives its status and whether a hold ran in it.
    fn step(&self, rtk: &mut Rtk) -> (SolutionStatus, bool) {
        let status = self.solve(rtk).unwrap().status;
        let held = rtk.events().iter().any(is_held);
        (status, held)
    }
}

fn is_held(event: &RtkEvent) -> bool {
    matches!(event, RtkEvent::AmbiguitiesHeld { .. })
}

/// The hold starts at the third fixed epoch in a row, and a float epoch starts the count
/// again. The float epoch comes from a ratio threshold below 1, which turns the search off.
#[test]
fn the_hold_waits_for_the_fixed_epochs_in_a_row() {
    let scene = Scene::new();
    let mut rtk = Scene::engine(AmbiguityMode::FixAndHold);
    let fix = SolutionStatus::Fix;
    assert_eq!(scene.step(&mut rtk), (fix, false));
    assert_eq!(scene.step(&mut rtk), (fix, false));
    assert!(!rtk.ambiguity.held);
    assert_eq!(scene.step(&mut rtk), (fix, true));
    assert!(rtk.ambiguity.held);
    rtk.options.ambiguity.ratio_threshold = 0.5;
    assert_eq!(scene.step(&mut rtk), (SolutionStatus::Float, false));
    rtk.options.ambiguity.ratio_threshold = 3.0;
    assert_eq!(scene.step(&mut rtk), (fix, false));
    assert_eq!(scene.step(&mut rtk), (fix, false));
    assert_eq!(scene.step(&mut rtk), (fix, true));
}

/// The mode continuous holds nothing.
#[test]
fn the_mode_continuous_holds_nothing() {
    let scene = Scene::new();
    let mut rtk = Scene::engine(AmbiguityMode::Continuous);
    for _ in 0..5 {
        assert_eq!(scene.step(&mut rtk), (SolutionStatus::Fix, false));
    }
    assert!(!rtk.ambiguity.held);
    let held = rtk.satellites().iter().any(|satellite| {
        let uses = &satellite.frequencies;
        uses.iter().any(|f| f.ambiguity == AmbiguityUse::Held)
    });
    assert!(!held);
}

/// A hold does not change the solution of its epoch: it equals that of the same epoch of an
/// engine in the mode continuous, whose earlier epochs were the same. The states after the
/// hold differ.
#[test]
fn a_hold_leaves_the_solution_of_its_epoch() {
    let scene = Scene::new();
    let mut hold = Scene::engine(AmbiguityMode::FixAndHold);
    let mut continuous = Scene::engine(AmbiguityMode::Continuous);
    for _ in 0..3 {
        assert_eq!(scene.solve(&mut hold), scene.solve(&mut continuous));
    }
    assert!(hold.events().iter().any(is_held));
    assert_ne!(hold.states, continuous.states);
}

/// A filter step of the hold that fails gives the event, and the epoch stays fixed. The
/// failure comes from a variance below 0, which [`Rtk::new`] refuses.
#[test]
fn a_hold_whose_filter_step_fails_keeps_the_fix() {
    let scene = Scene::new();
    let mut rtk = Scene::engine(AmbiguityMode::FixAndHold);
    rtk.options.ambiguity.hold_variance = -1e9;
    scene.step(&mut rtk);
    scene.step(&mut rtk);
    assert_eq!(scene.step(&mut rtk), (SolutionStatus::Fix, false));
    assert!(rtk.events().contains(&RtkEvent::FilterError));
    assert!(rtk.ambiguity.held);
}

/// Known difference D20: a call that ends with a value that is not finite gives back the
/// state of before it, the hold flag too. The same call without that value holds.
#[test]
fn a_refused_call_takes_the_hold_back() {
    let scene = Scene::new();
    let mut rtk = Scene::engine(AmbiguityMode::FixAndHold);
    scene.step(&mut rtk);
    scene.step(&mut rtk);
    assert!(scene.step(&mut rtk.clone()).1);
    // a variance that no step of this run reads
    let unused = StateKey::Ionosphere(gps(32));
    rtk.states.init(unused, 1.0, f64::INFINITY);
    rtk.states.set_zero(unused);
    let before = rtk.clone();
    assert_eq!(scene.solve(&mut rtk), Err(Error::NotFinite));
    assert_eq!(rtk.events(), [RtkEvent::NotFinite]);
    assert!(!rtk.ambiguity.held);
    assert_eq!(rtk.states, before.states);
    assert_eq!(rtk.ambiguity, before.ambiguity);
}

/// From [`AmbiguityOptions::min_fixed_epochs`] fixed epochs in a row on, the GLONASS bias
/// takes the value and variance of the last fix; before that its variance grows. No
/// measurement of the GPS scene reads the state.
#[test]
fn the_glonass_bias_takes_the_fix_after_enough_fixed_epochs() {
    let scene = Scene::new();
    let mut rtk = Scene::engine(AmbiguityMode::Continuous);
    rtk.options.ambiguity.glonass = GlonassAmbiguity::AutoCalibration;
    scene.step(&mut rtk);
    let minimum = rtk.options.ambiguity.min_fixed_epochs;
    let key = StateKey::GlonassBias(0);
    for (fixed_epochs, taken) in [(minimum - 1, false), (minimum, true)] {
        let mut rtk = rtk.clone();
        rtk.ambiguity.fixed_epochs = fixed_epochs;
        rtk.ambiguity.fixed = alloc::vec![(key, 0.5)];
        rtk.ambiguity.fixed_glonass_variance = [0.25, 0.25];
        scene.step(&mut rtk);
        let wanted = if taken { (0.5, 0.25) } else { (1e-6, 1e-9) };
        assert_eq!(rtk.states.value(key), wanted.0, "{fixed_epochs}");
        let difference = rtk.states.variance(key) - wanted.1;
        assert!(difference.abs() < 1e-9, "{fixed_epochs}: {difference}");
    }
}

/// Known difference D20: a refused call gives back the GLONASS bias states, their fixed
/// values and variances.
#[test]
fn a_refused_call_takes_the_glonass_bias_back() {
    let scene = Scene::new();
    let mut rtk = Scene::engine(AmbiguityMode::Continuous);
    rtk.options.ambiguity.glonass = GlonassAmbiguity::AutoCalibration;
    scene.step(&mut rtk);
    scene.step(&mut rtk);
    rtk.ambiguity.fixed_epochs = rtk.options.ambiguity.min_fixed_epochs;
    let unused = StateKey::Ionosphere(gps(32));
    rtk.states.init(unused, 1.0, f64::INFINITY);
    rtk.states.set_zero(unused);
    let before = rtk.clone();
    assert_eq!(scene.solve(&mut rtk), Err(Error::NotFinite));
    assert_eq!(rtk.states, before.states);
    assert_eq!(rtk.ambiguity, before.ambiguity);
}
