//! Unit tests of the integer search. The expected values are worked out by hand from the
//! rules of RTKLIB-EX (source read): what no stored C run holds.

use super::*;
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
    state: AmbiguityState,
    events: Vec<RtkEvent>,
    attempts: Vec<AmbiguityAttempt>,
}

impl Parts {
    /// One frequency, the mode continuous, at least 3 satellites, a position of variance 0.01 and one valid
    /// satellite for each bias (cycles) of variance 0.01, without covariances.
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
            state: AmbiguityState::default(),
            events: Vec::new(),
            attempts: Vec::new(),
        }
    }

    fn track(&mut self, satellite: Satellite) -> &mut SatTrack {
        self.tracks.track_mut(satellite, 1, 20, 0)
    }

    fn resolve(&mut self) -> Resolution {
        resolve(&mut Search {
            options: &self.options,
            states: &self.states,
            tracks: &mut self.tracks,
            state: &mut self.state,
            events: &mut self.events,
            attempts: &mut self.attempts,
        })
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

/// The ratio of a solution is at most 999.9.
#[test]
fn the_ratio_is_at_most_999_9() {
    let mut parts = near_integers();
    let resolution = parts.resolve();
    assert_eq!(resolution.ratio, Some(999.9_f32));
    let norms = parts.attempts[0].squared_norms.unwrap();
    assert!(norms[1] / norms[0] > 1000.0, "{norms:?}");
}
