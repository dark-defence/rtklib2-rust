// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause
// license, see LICENSE.

//! Integer ambiguity resolution of the RTK engine: its options, what one search tells and
//! the search itself.
//!
//! After a float update the phase biases of two satellites of one system and frequency
//! differ by an integer number of cycles. The search finds the integers of these double
//! differences ([`crate::lambda`]) and accepts them when the second best candidate is much
//! worse than the best one. The fixed values then replace the position, velocity and
//! atmosphere states of this epoch only: the next epoch starts from the float states.
//! With [`AmbiguityMode::FixAndHold`] the integers can also go back into the filter, as
//! measurements of the double differences (hold), and so reach the later epochs.

use super::filter::{self, Measurement};
use super::residuals::{GLONASS_BIAS_FREQUENCIES, system_group};
use super::slip::{LLI_HALFC, state_frequencies};
use super::state::{MAX_FREQUENCIES, SatTrack, StateKey, States, Tracks};
use super::{RtkEvent, RtkIonosphere, RtkOptions};
use crate::coord::sum_products;
use crate::error::Error;
use crate::geometry::invert_finite;
use crate::lambda::integer_least_squares;
use crate::math;
use crate::sat::{Satellite, System};
use alloc::vec::Vec;
use core::array;

/// RTKLIB-EX default of the ratio that the second best candidate must reach over the best one,
/// also of its lowest and highest value (no unit).
const DEFAULT_RATIO_THRESHOLD: f64 = 3.0;
/// RTKLIB-EX default of the elevation below which a satellite gets no integer (rad).
const DEFAULT_ELEVATION_MASK: f64 = 0.0;
/// RTKLIB-EX default of the least number of satellites of a fix.
const DEFAULT_MIN_FIXED_SATELLITES: u32 = 4;
/// RTKLIB-EX default of the least number of pairs of a search after which one satellite is
/// left out.
const DEFAULT_MIN_DROP_PAIRS: u32 = 10;
/// RTKLIB-EX default of the fixed epochs in a row that end a static start and start the hold.
const DEFAULT_MIN_FIXED_EPOCHS: u32 = 20;
/// The largest ratio that a solution shows (no unit). RTKLIB-EX value.
const RATIO_CAP: f64 = 999.9;
/// A threshold below this turns the search off: the second best candidate is never better
/// than the best one.
const SMALLEST_RATIO_THRESHOLD: f64 = 1.0;
/// RTKLIB-EX default of the variance of one held integer (cycles^2).
const DEFAULT_HOLD_VARIANCE: f64 = 0.1;
/// RTKLIB-EX default of the part of a fraction that a hold moves into a channel bias.
const DEFAULT_HOLD_GAIN: f64 = 0.01;
/// RTKLIB-EX default of the least number of pairs of a hold.
const DEFAULT_MIN_HOLD_PAIRS: u32 = 5;
/// RTKLIB-EX default of the elevation below which a satellite is not held (rad).
const DEFAULT_HOLD_ELEVATION_MASK: f64 = 0.0;
/// The default of [`AmbiguityOptions::glonass_bias`] (m for each step of the channel number),
/// RTKLIB-EX value.
const DEFAULT_GLONASS_BIAS: f64 = 0.0;
/// The default of [`AmbiguityOptions::glonass_bias_variance`] (m^2), RTKLIB-EX value.
const DEFAULT_GLONASS_BIAS_VARIANCE: f64 = 1e-9;
/// The default of [`AmbiguityOptions::glonass_bias_noise`] (m for each root second),
/// RTKLIB-EX value.
const DEFAULT_GLONASS_BIAS_NOISE: f64 = 1e-5;
/// The number of pairs above which the ratio threshold stays the same. RTKLIB-EX value.
const THRESHOLD_PAIRS_LIMIT: usize = 50;
/// The three rows of the ratio threshold that depends on the number of pairs: each row is a
/// polynomial in [`AmbiguityOptions::ratio_threshold`], the highest power first. RTKLIB-EX
/// values.
#[rustfmt::skip]
const THRESHOLD_POLYNOMIALS: [[f64; 5]; 3] = [
    [-1.94058448e-01, -7.79023476e+00, 1.24231120e+02, -4.03126050e+02, 3.50413202e+02],
    [6.42237302e-01, -8.39813962e+00, 2.92107285e+01, -2.37577308e+01, -1.14307128e+00],
    [-2.22600390e-02, 3.23169103e-01, -1.39837429e+00, 2.19282996e+00, -5.34583971e-02],
];
/// Epochs that the first delayed satellite and frequency waits above the least lock count,
/// and the step by which each next one waits longer. RTKLIB-EX value.
const DELAY_STEP: i32 = 2;
/// A ratio below this many times the ratio threshold and below half of the ratio of the
/// epoch before counts as much worse (no unit). RTKLIB-EX value.
const LOW_RATIO_FACTOR: f64 = 1.1;
/// A left-out satellite comes back when the ratio stays below this many times the ratio of
/// the epoch before (no unit). RTKLIB-EX value.
const GIVE_BACK_FACTOR: f64 = 1.5;
/// The number of the best candidates that the search gives.
const CANDIDATES: usize = 2;
/// The number of groups of systems, see `system_group`.
const SYSTEM_GROUPS: usize = 6;
/// The group of GPS and SBAS.
const GPS_GROUP: usize = 0;
/// The group of GLONASS.
const GLONASS_GROUP: usize = 1;
/// The group of BeiDou.
const BEIDOU_GROUP: usize = 3;
/// Flag of a satellite and frequency in the tracks: the last search did not look at it.
const NOT_USED: u8 = 0;
/// Flag: the last search looked at it and left it out.
const LEFT_OUT: u8 = 1;
/// Flag: the last search used it.
pub(super) const USED: u8 = 2;
/// Flag: the last search used it, and a hold then took it.
pub(super) const HELD: u8 = 3;

/// What the last search did with a satellite and frequency.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmbiguityUse {
    /// No search looked at it, for example because it was not valid.
    NotUsed,
    /// The search looked at it and left it out: its lock count is negative, it is below the
    /// elevation mask, its half cycle is not resolved, its system is off or it has no partner.
    LeftOut,
    /// It is the reference or the other satellite of a pair.
    Used,
    /// As [`AmbiguityUse::Used`], and the hold of [`AmbiguityMode::FixAndHold`] then took
    /// it: it is at or above [`AmbiguityOptions::hold_elevation_mask`]. Also when the hold
    /// had too few pairs and changed nothing.
    Held,
}

impl AmbiguityUse {
    /// The meaning of a flag of the tracks.
    pub(super) fn from_flag(flag: u8) -> AmbiguityUse {
        match flag {
            NOT_USED => AmbiguityUse::NotUsed,
            LEFT_OUT => AmbiguityUse::LeftOut,
            USED => AmbiguityUse::Used,
            _ => AmbiguityUse::Held,
        }
    }
}

/// One pair of the search: the double difference of the phase biases of two satellites.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct AmbiguityPair {
    /// The reference satellite of the system and frequency.
    pub reference: Satellite,
    /// The other satellite.
    pub satellite: Satellite,
    /// The frequency index from 0.
    pub frequency: usize,
    /// The float bias of the reference minus that of the satellite (cycles).
    pub value: f64,
    /// The variance of that value (cycles^2).
    pub variance: f64,
    /// The best integer (cycles); it can differ from an integer by a rounding error. `None`
    /// when the search gave no candidate.
    pub integer: Option<f64>,
}

/// How a search ended.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum AmbiguityOutcome {
    /// The ratio test passed. The epoch is fixed when the search had more than one pair;
    /// with one pair alone it stays float, as in RTKLIB-EX.
    Fixed,
    /// The ratio is below the threshold.
    RatioTooLow,
    /// Fewer pairs than [`AmbiguityOptions::min_fixed_satellites`] minus 1.
    TooFewPairs,
    /// The integer least squares step gave this error.
    SearchFailed(Error),
    /// The ratio test passed, but the covariance of the pairs cannot be inverted.
    NotInvertible,
}

/// One search of integers.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct AmbiguityAttempt {
    /// The pairs of the search.
    pub pairs: Vec<AmbiguityPair>,
    /// The squared norm of the second best candidate over that of the best one, in single
    /// precision and at most 999.9; 0 when the best squared norm is not above 0. `None` when
    /// the search gave no candidates.
    pub ratio: Option<f64>,
    /// The threshold of the ratio. `None` when the search gave no candidates.
    pub threshold: Option<f64>,
    /// The squared norms of the best and of the second best candidate (no unit).
    pub squared_norms: Option<[f64; 2]>,
    /// How it ended.
    pub outcome: AmbiguityOutcome,
}

/// How the engine searches integers (RTKLIB-EX option `pos2-armode`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AmbiguityMode {
    /// No search: the solution stays float.
    Off,
    /// A search in every epoch, on the float ambiguities that the filter carries from epoch
    /// to epoch.
    ///
    /// With [`RtkIonosphere::IonoFree`](super::RtkIonosphere::IonoFree) no search runs and
    /// the run stays float (known difference KD-RK17 of the module documentation of
    /// `rtklib2_core::rtk`).
    Continuous,
    /// A search in every epoch, on the float ambiguities of this epoch alone: each phase
    /// bias starts new from phase minus code. A cycle slip, a rejected double difference and
    /// an outage then reset no lock count, so
    /// [`RtkOptions::min_lock`](super::RtkOptions::min_lock) acts only through
    /// [`AmbiguityOptions::filter_new_satellites`].
    ///
    /// With [`RtkIonosphere::IonoFree`](super::RtkIonosphere::IonoFree) no search runs
    /// (known difference KD-RK17 of the module documentation of `rtklib2_core::rtk`), but
    /// the phase biases still start new in each epoch.
    Instantaneous,
    /// As [`AmbiguityMode::Continuous`], and hold: from
    /// [`AmbiguityOptions::min_fixed_epochs`] fixed epochs in a row on, each fixed epoch
    /// gives its integers back to the filter as measurements of the double differences,
    /// with [`AmbiguityOptions::hold_variance`]. The float ambiguities of the later epochs
    /// are then close to the integers. A wrong integer is held in the same way: a fixed
    /// solution is not proof that the integers are right.
    ///
    /// The hold is a step of the filter after the solution of its epoch: that solution does
    /// not change, [`Rtk::states`](super::Rtk::states) gives the states after the hold. When
    /// the step fails, the epoch stays `Fix` with the event
    /// [`RtkEvent::FilterError`](super::RtkEvent::FilterError).
    ///
    /// With [`RtkIonosphere::IonoFree`](super::RtkIonosphere::IonoFree) no search and so no
    /// hold runs (known difference KD-RK17 of the module documentation of
    /// `rtklib2_core::rtk`).
    ///
    /// This is the default, as in RTKLIB-EX: the epochs whose integers pass the ratio test
    /// are `Fix`, so code that takes only `Float` solutions must take `Fix` ones too.
    /// [`AmbiguityMode::Off`] keeps every solution float.
    #[default]
    FixAndHold,
}

/// Whether GLONASS satellites take part in the search (RTKLIB-EX option `pos2-gloarmode`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlonassAmbiguity {
    /// GLONASS satellites stay float.
    Off,
    /// GLONASS satellites are searched.
    ///
    /// No bias between the GLONASS channels is estimated, as RTKLIB-EX. This is right only
    /// when the rover and the base receiver have the same bias, as two receivers of one
    /// type mostly have; for receivers of different types see
    /// [`GlonassAmbiguity::AutoCalibration`] and [`GlonassAmbiguity::FixAndHold`].
    On,
    /// Auto calibration: GLONASS satellites are searched, and the filter estimates one bias
    /// between the GLONASS channels for each of the first two frequencies (m for each step of
    /// the channel number), for a rover and a base receiver of different types. The residuals
    /// of phase and code of a pair of GLONASS satellites use it, and
    /// [`RtkStates::glonass_bias`](super::RtkStates::glonass_bias) shows it. It is
    /// estimated in every [`AmbiguityMode`], also off. With
    /// [`RtkIonosphere::IonoFree`](super::RtkIonosphere::IonoFree) it changes no result and
    /// keeps its start value, as in RTKLIB-EX.
    ///
    /// The start value is [`AmbiguityOptions::glonass_bias`], the start variance
    /// [`AmbiguityOptions::glonass_bias_variance`], and from
    /// [`AmbiguityOptions::min_fixed_epochs`] fixed epochs in a row on, each epoch starts from
    /// the value of the last fix. The default start variance is small: the bias of the
    /// default moves by less than 0.001 m in one hour, and that of two receivers of different
    /// types was about 0.006 m in a trial run. A user who knows the bias sets the start value
    /// and a start variance that lets it move. A very large one (0.01 m^2 in a trial run) lets
    /// the code measurements pull the bias far off, and then no epoch is fixed.
    AutoCalibration,
    /// GLONASS satellites are searched after a first hold, for a rover and a base receiver
    /// of different types.
    ///
    /// Until the engine has held integers once, the search leaves GLONASS and, with GLONASS
    /// in [`RtkOptions::systems`](super::RtkOptions::systems), SBAS satellites out. So
    /// without [`AmbiguityMode::FixAndHold`] GLONASS never takes part. When a search with
    /// them fails its ratio test, one more search without them follows.
    ///
    /// Each hold moves a part ([`AmbiguityOptions::hold_gain`]) of the fraction of the phase
    /// bias of each GLONASS satellite into its channel bias
    /// ([`FrequencyStatus::channel_bias`](super::FrequencyStatus::channel_bias)), and the
    /// residuals of phase and code use it. SBAS satellites are treated in the same way,
    /// against GPS.
    ///
    /// This is the default, as in RTKLIB-EX without a key `pos2-gloarmode` in an option file.
    #[default]
    FixAndHold,
}

/// The options of the integer ambiguity resolution. The defaults are those of RTKLIB-EX:
/// the search runs and the integers are held ([`AmbiguityMode::FixAndHold`]), GLONASS with
/// [`GlonassAmbiguity::FixAndHold`]. The program `rnx2rtkp` without an option file takes
/// [`GlonassAmbiguity::On`].
///
/// Each field names its RTKLIB-EX option key and its default.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct AmbiguityOptions {
    /// The search mode. RTKLIB-EX option `pos2-armode`, default fix-and-hold.
    pub mode: AmbiguityMode,
    /// GLONASS. RTKLIB-EX option `pos2-gloarmode`, default fix-and-hold.
    pub glonass: GlonassAmbiguity,
    /// Whether BeiDou satellites are searched. RTKLIB-EX option `pos2-bdsarmode`, default
    /// off: BeiDou satellites stay float until this is switched on.
    pub beidou: bool,
    /// Whether satellites that are new in the search (lock count 0) are left out again and
    /// the search is repeated, when the ratio test passed in the epoch before and the ratio
    /// now is below the threshold, or below 1.1 times
    /// [`AmbiguityOptions::ratio_threshold`] and half of the ratio before. Each of them
    /// waits [`RtkOptions::min_lock`](super::RtkOptions::min_lock) epochs and 2, 4, 6 and so
    /// on more. RTKLIB-EX option `pos2-arfilter`, default on.
    pub filter_new_satellites: bool,
    /// The ratio of the second best candidate over the best one that accepts a fix (no
    /// unit). Below 1 no search runs. RTKLIB-EX option `pos2-arthres`, default 3.
    pub ratio_threshold: f64,
    /// Lowest ratio threshold (no unit). When it differs from
    /// [`AmbiguityOptions::ratio_threshold_max`], the threshold depends on the number of
    /// pairs. RTKLIB-EX option `pos2-arthresmin`, default 3.
    pub ratio_threshold_min: f64,
    /// Highest ratio threshold (no unit). With a lowest value above it, the threshold is
    /// this value. RTKLIB-EX option `pos2-arthresmax`, default 3.
    pub ratio_threshold_max: f64,
    /// Elevation below which a satellite gets no integer (rad; the RTKLIB-EX option is in
    /// degrees). May be negative. RTKLIB-EX option `pos2-arelmask`, default 0.
    pub elevation_mask: f64,
    /// Least number of satellites of a fix: a search needs this number minus 1 pairs.
    /// RTKLIB-EX option `pos2-minfixsats`, default 4.
    pub min_fixed_satellites: u32,
    /// When the ratio test failed in the epoch before and its last search had at least this
    /// number of pairs (not satellites), one satellite is left out of the search, in turn.
    /// It stays out for as many epochs as there were pairs, or comes back at once when the
    /// new ratio is below the threshold and below 1.5 times the old one. RTKLIB-EX option
    /// `pos2-mindropsats`, default 10.
    pub min_drop_pairs: u32,
    /// The number of fixed epochs in a row after which
    /// [`RtkMode::StaticStart`](super::RtkMode::StaticStart) changes to kinematic and the
    /// hold of [`AmbiguityMode::FixAndHold`] starts; with 0 or 1 the first fixed epoch does
    /// it. A float epoch starts the count again. RTKLIB-EX option `pos2-arminfix`,
    /// default 20.
    pub min_fixed_epochs: u32,
    /// The variance of one held integer (cycles^2): the smaller it is, the closer the float
    /// ambiguities come to the integers. Not below 0. RTKLIB-EX option `pos2-varholdamb`,
    /// default 0.1.
    pub hold_variance: f64,
    /// The part of the fraction of a bias that each hold moves into the channel bias of a
    /// GLONASS or SBAS satellite, with [`GlonassAmbiguity::FixAndHold`] (no unit). Not below
    /// 0. RTKLIB-EX option `pos2-gainholdamb`, default 0.01.
    pub hold_gain: f64,
    /// Least number of pairs of a hold. It counts pairs of one reference and one other
    /// satellite on one frequency, not satellites. With fewer pairs the filter does not
    /// change and [`RtkEvent::TooFewToHold`](super::RtkEvent::TooFewToHold) is given.
    /// RTKLIB-EX option `pos2-minholdsats`, default 5.
    pub min_hold_pairs: u32,
    /// Elevation below which a satellite is not held (rad; the RTKLIB-EX option is in
    /// degrees). May be negative. RTKLIB-EX option `pos2-elmaskhold`, default 0.
    pub hold_elevation_mask: f64,
    /// Start value of the bias between the GLONASS channels, with
    /// [`GlonassAmbiguity::AutoCalibration`] (m for each step of the channel number). May be
    /// negative. The engine adds 0.000001 m to it, so that the state is in use.
    /// RTKLIB-EX option `pos2-arthres2`, default 0.
    pub glonass_bias: f64,
    /// Start variance of that bias (m^2). Not below 0. With 0 here and in
    /// [`AmbiguityOptions::glonass_bias_noise`] the filter does not change the bias.
    /// RTKLIB-EX option `pos2-arthres3`, default 1e-9.
    pub glonass_bias_variance: f64,
    /// Process noise of that bias (m for each root second). Not below 0. RTKLIB-EX option
    /// `pos2-arthres4`, default 1e-5.
    pub glonass_bias_noise: f64,
}

impl Default for AmbiguityOptions {
    fn default() -> AmbiguityOptions {
        AmbiguityOptions {
            mode: AmbiguityMode::FixAndHold,
            glonass: GlonassAmbiguity::FixAndHold,
            beidou: false,
            filter_new_satellites: true,
            ratio_threshold: DEFAULT_RATIO_THRESHOLD,
            ratio_threshold_min: DEFAULT_RATIO_THRESHOLD,
            ratio_threshold_max: DEFAULT_RATIO_THRESHOLD,
            elevation_mask: DEFAULT_ELEVATION_MASK,
            min_fixed_satellites: DEFAULT_MIN_FIXED_SATELLITES,
            min_drop_pairs: DEFAULT_MIN_DROP_PAIRS,
            min_fixed_epochs: DEFAULT_MIN_FIXED_EPOCHS,
            hold_variance: DEFAULT_HOLD_VARIANCE,
            hold_gain: DEFAULT_HOLD_GAIN,
            min_hold_pairs: DEFAULT_MIN_HOLD_PAIRS,
            hold_elevation_mask: DEFAULT_HOLD_ELEVATION_MASK,
            glonass_bias: DEFAULT_GLONASS_BIAS,
            glonass_bias_variance: DEFAULT_GLONASS_BIAS_VARIANCE,
            glonass_bias_noise: DEFAULT_GLONASS_BIAS_NOISE,
        }
    }
}

/// What the search keeps between the epochs.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct AmbiguityState {
    /// The number of epochs in a row with a fixed solution.
    pub(super) fixed_epochs: u32,
    /// Whether the engine has held integers since it was made. It is set before the filter
    /// step of the hold and stays set, also when that step fails.
    pub(super) held: bool,
    /// The position, velocity, acceleration and atmosphere states of the last search that
    /// passed the ratio test (the float values when its covariance could not be inverted).
    pub(super) fixed: Vec<(StateKey, f64)>,
    /// The variances of the GLONASS bias states of the same search (m^2), for the first two
    /// frequencies; 0 before the first one.
    pub(super) fixed_glonass_variance: [f64; GLONASS_BIAS_FREQUENCIES],
    /// The ratio of the first search of the epoch before, or its last ratio when the first
    /// one had none; 0 after an epoch without search.
    first_ratio: f32,
    /// The ratio of the last search of the epoch before; 0 after an epoch without search.
    last_ratio: f32,
    /// The threshold of the last search that gave candidates; `None` before the first one.
    threshold: Option<f32>,
    /// The number of pairs of the last search; 0 when it had too few and after an epoch
    /// without search.
    pair_count: u32,
    /// The satellite that was last left out in turn.
    left_out: Option<Satellite>,
}

impl AmbiguityState {
    /// Counts the epoch after its search: the number of fixed epochs in a row is one more for
    /// a fixed epoch and 0 for a float one.
    pub(super) fn count_epoch(&mut self, fixed: bool) {
        self.fixed_epochs = if fixed {
            self.fixed_epochs.saturating_add(1)
        } else {
            0
        };
    }

    /// Whether every value is finite.
    pub(super) fn is_finite(&self) -> bool {
        self.first_ratio.is_finite()
            && self.last_ratio.is_finite()
            && self.fixed.iter().all(|(_, value)| value.is_finite())
            && self.fixed_glonass_variance.iter().all(|v| v.is_finite())
    }

    /// The value of a state of [`AmbiguityState::fixed`].
    pub(super) fn value(&self, key: StateKey) -> Option<f64> {
        self.fixed
            .iter()
            .find(|(held, _)| *held == key)
            .map(|&(_, value)| value)
    }
}

/// The engine parts that one epoch of the search reads and writes.
pub(super) struct Search<'a> {
    pub(super) options: &'a RtkOptions,
    /// The float states after the update.
    pub(super) states: &'a States,
    pub(super) tracks: &'a mut Tracks,
    /// The satellites that both receivers have, in the order of their numbers.
    pub(super) satellites: &'a [Satellite],
    pub(super) state: &'a mut AmbiguityState,
    pub(super) events: &'a mut Vec<RtkEvent>,
    pub(super) attempts: &'a mut Vec<AmbiguityAttempt>,
}

/// The result of the search of an epoch.
#[derive(Debug, Default)]
pub(super) struct Resolution {
    /// The ratio of the solution; `None` when no ratio test ran.
    pub(super) ratio: Option<f32>,
    /// The fixed values of the epoch; `None` when the epoch stays float.
    pub(super) fixed: Option<Fixed>,
}

/// The fixed values of an epoch: the states with the fixed integers.
#[derive(Debug)]
pub(super) struct Fixed {
    /// The phase biases that follow from the integers: that of the reference satellite stays
    /// float, the others are the reference minus the integer.
    pub(super) biases: Vec<(StateKey, f64)>,
    /// The states before the biases, in the order of the rows of `qab` and `qq`.
    keys: Vec<StateKey>,
    /// The covariance of `keys` with the pairs, `keys.len()` rows of one value a pair.
    qab: Vec<f64>,
    /// `qab` times the inverse of the covariance of the pairs, the same shape.
    qq: Vec<f64>,
    /// The number of pairs.
    pairs: usize,
}

impl Fixed {
    /// The covariance of the fixed states `a` and `b`: the float one minus what the integers
    /// explain.
    pub(super) fn covariance(&self, states: &States, a: StateKey, b: StateKey) -> f64 {
        let float = states.covariance(a, b);
        let row = |key: StateKey| self.keys.iter().position(|held| *held == key);
        let (Some(i), Some(j)) = (row(a), row(b)) else {
            return float;
        };
        let n = self.pairs;
        let (qq, qab) = (&self.qq[i * n..(i + 1) * n], &self.qab[j * n..(j + 1) * n]);
        float - sum_products(qq.iter().zip(qab).map(|(x, y)| x * y))
    }
}

/// The searches of one epoch with a float solution: one satellite can be left out in turn,
/// and the search can be repeated without the new satellites. It writes the flags and lock
/// counts of the tracks, the attempts, the events and the fixed states.
pub(super) fn resolve(search: &mut Search) -> Resolution {
    let options = search.options;
    let ambiguity = &options.ambiguity;
    // KD-RK17: the biases of the combination are not cycles, so their integers mean nothing
    if ambiguity.mode == AmbiguityMode::Off || options.ionosphere == RtkIonosphere::IonoFree {
        return Resolution::default();
    }
    // the mean variance of the position, summed in single precision
    let mut sum = 0.0_f32;
    for i in 0..3 {
        let key = StateKey::Position(i);
        sum = (f64::from(sum) + search.states.variance(key)) as f32;
    }
    let position_variance = f64::from((f64::from(sum) / 3.0) as f32);
    if ambiguity.ratio_threshold < SMALLEST_RATIO_THRESHOLD
        || position_variance > options.position_variance_limit
    {
        search
            .events
            .push(RtkEvent::AmbiguitySearchSkipped { position_variance });
        (search.state.first_ratio, search.state.last_ratio) = (0.0, 0.0);
        search.state.pair_count = 0;
        return Resolution::default();
    }
    // in the mode that learns the channel biases, GLONASS waits for the first hold
    let learns = ambiguity.glonass == GlonassAmbiguity::FixAndHold;
    let glonass = options.systems.contains(&System::Glonass)
        && ambiguity.glonass != GlonassAmbiguity::Off
        && (!learns || search.state.held);
    let sbas = if options.systems.contains(&System::Glonass) {
        glonass
    } else {
        options.systems.contains(&System::Sbas)
    };
    let systems = Systems { glonass, sbas };
    let left_out = leave_one_out(search);
    let mut resolution = attempt(search, systems);
    let first = resolution.ratio.unwrap_or(0.0);
    if ambiguity.filter_new_satellites && much_worse(search, first) && delay_new(search) {
        resolution = attempt(search, systems);
    }
    // a failed search with GLONASS: one more without GLONASS and SBAS
    if glonass && learns && resolution.ratio.unwrap_or(0.0) < last_threshold(search) {
        let without = Systems {
            glonass: false,
            sbas: false,
        };
        resolution = attempt(search, without);
    }
    let last = resolution.ratio.unwrap_or(0.0);
    if let Some((satellite, locks)) = left_out {
        give_back(search, satellite, locks, last);
    }
    search.state.first_ratio = if first > 0.0 { first } else { last };
    search.state.last_ratio = last;
    resolution
}

/// The threshold that the ratios of the epoch before are read against: that of the last
/// search with candidates.
fn last_threshold(search: &Search) -> f32 {
    let option = search.options.ambiguity.ratio_threshold as f32;
    search.state.threshold.unwrap_or(option)
}

/// The hold of a fixed epoch: the integers go back into the filter. Each satellite and
/// frequency that the search used, at or above the elevation mask of the hold, gets the
/// flag held. In each group of systems and each frequency the first of them by number is the
/// reference, and each other one gives one measurement: the fixed double difference of
/// `biases` minus the float one, with [`AmbiguityOptions::hold_variance`]. With fewer
/// measurements than [`AmbiguityOptions::min_hold_pairs`] only the flags change. With
/// [`GlonassAmbiguity::FixAndHold`] the hold then moves a part of the fractions of the phase
/// biases into the channel biases, also when the filter step failed: see [`move_fractions`].
pub(super) fn hold(
    options: &RtkOptions,
    states: &mut States,
    tracks: &mut Tracks,
    biases: &[(StateKey, f64)],
    state: &mut AmbiguityState,
    events: &mut Vec<RtkEvent>,
) {
    let ambiguity = &options.ambiguity;
    // the fixed value of a bias: the float one when no pair gave it another
    let fixed = |key: StateKey| {
        biases
            .iter()
            .find(|(held, _)| *held == key)
            .map_or_else(|| states.value(key), |&(_, value)| value)
    };
    let mut rows = Vec::new();
    for group in 0..SYSTEM_GROUPS {
        for f in 0..state_frequencies(options) {
            let mut reference = None;
            for (&satellite, track) in tracks.iter_mut() {
                let elevation = track.azel.map_or(0.0, |azel| azel[1]);
                if system_group(satellite.system()) != group
                    || track.fix[f] != USED
                    || elevation < ambiguity.hold_elevation_mask
                {
                    continue;
                }
                track.fix[f] = HELD;
                let key = StateKey::Bias(f, satellite);
                let Some(first) = reference else {
                    reference = Some(key);
                    continue;
                };
                rows.push(Measurement {
                    v: (fixed(first) - fixed(key)) - (states.value(first) - states.value(key)),
                    h: alloc::vec![(first, 1.0), (key, -1.0)],
                });
            }
        }
    }
    let count = rows.len();
    if (count as u64) < u64::from(ambiguity.min_hold_pairs) {
        events.push(RtkEvent::TooFewToHold { count });
        return;
    }
    state.held = true;
    let mut r = alloc::vec![0.0; count * count];
    r.iter_mut()
        .step_by(count + 1)
        .for_each(|variance| *variance = ambiguity.hold_variance);
    events.push(match filter::update(states, &rows, &r) {
        Ok(()) => RtkEvent::AmbiguitiesHeld { count },
        Err(_) => RtkEvent::FilterError,
    });
    if ambiguity.glonass == GlonassAmbiguity::FixAndHold {
        move_fractions(options, states, tracks);
    }
}

/// For each of the first two frequencies the channel biases of GLONASS against the first
/// usable GLONASS satellite (known difference KD-RK19 of the module documentation of
/// `rtklib2_core::rtk`), then for each frequency those of SBAS against the first usable
/// satellite of GPS and SBAS; the satellites are in the order of their numbers. Usable:
/// valid in the last pass of the double differences and a lock count of 0 or more.
fn move_fractions(options: &RtkOptions, states: &mut States, tracks: &mut Tracks) {
    let gain = options.ambiguity.hold_gain;
    for group in [GLONASS_GROUP, GPS_GROUP] {
        // KD-RK19: a third frequency of GLONASS has no channel bias
        let limit = if group == GLONASS_GROUP {
            GLONASS_BIAS_FREQUENCIES
        } else {
            MAX_FREQUENCIES
        };
        for f in 0..state_frequencies(options).min(limit) {
            let mut reference = None;
            for (&satellite, track) in tracks.iter_mut() {
                if system_group(satellite.system()) != group || !track.valid[f] || track.lock[f] < 0
                {
                    continue;
                }
                let key = StateKey::Bias(f, satellite);
                let Some(first) = reference else {
                    reference = Some(key);
                    continue;
                };
                // GPS satellites have no channel bias
                if group == GPS_GROUP && satellite.system() != System::Sbas {
                    continue;
                }
                let difference = states.value(key) - states.value(first);
                // the part of the fraction: the nearest integer, halves up, stays
                let moved = gain * (difference - math::floor(difference + 0.5));
                states.set_value(key, states.value(key) - moved);
                track.channel_bias[f] += moved;
            }
        }
    }
}

/// The track of a satellite of the search.
fn track_of(tracks: &mut Tracks, satellite: Satellite) -> Option<&mut SatTrack> {
    tracks
        .iter_mut()
        .find(|(held, _)| **held == satellite)
        .map(|(_, track)| track)
}

/// When the ratio test of the epoch before failed with enough pairs: leaves out the next
/// satellite after the one left out last, by giving it a negative lock count. Gives it with
/// its lock counts of before.
fn leave_one_out(search: &mut Search) -> Option<(Satellite, [i32; MAX_FREQUENCIES])> {
    let options = search.options;
    let pair_count = search.state.pair_count;
    if search.state.last_ratio >= last_threshold(search)
        || pair_count < options.ambiguity.min_drop_pairs
    {
        return None;
    }
    let count = state_frequencies(options);
    let satellites = search.satellites;
    // the next satellite, the first one again after the last
    let next = search
        .state
        .left_out
        .and_then(|last| satellites.iter().position(|&s| s == last))
        .map_or(0, |at| (at + 1) % satellites.len());
    let tracks = &search.tracks;
    let found = satellites.iter().skip(next).copied().find(|&satellite| {
        tracks.get(satellite).is_some_and(|track| {
            let elevation = track.azel.map_or(0.0, |azel| azel[1]);
            (0..count).any(|f| {
                track.valid[f] && track.lock[f] >= 0 && elevation >= options.elevation_mask
            })
        })
    });
    search.state.left_out = found;
    let satellite = found?;
    let lock = i32::try_from(pair_count).map_or(i32::MIN, |count| -count);
    let track = track_of(search.tracks, satellite)?;
    let before = track.lock;
    for value in track.lock.iter_mut().take(count) {
        *value = lock;
    }
    search
        .events
        .push(RtkEvent::AmbiguityExcluded { satellite });
    Some((satellite, before))
}

/// Whether the first search of the epoch, with enough pairs, gave a ratio much worse than
/// the epoch before.
fn much_worse(search: &Search, ratio: f32) -> bool {
    let enough = search
        .attempts
        .last()
        .is_some_and(|attempt| attempt.outcome != AmbiguityOutcome::TooFewPairs);
    let threshold = last_threshold(search);
    let low = f64::from(ratio) < search.options.ambiguity.ratio_threshold * LOW_RATIO_FACTOR
        && f64::from(ratio) < f64::from(search.state.first_ratio) / 2.0;
    enough && search.state.last_ratio >= threshold && (ratio < threshold || low)
}

/// Delays each satellite and frequency of the last search that has the lock count 0, each
/// one longer than the one before. Whether it delayed any.
fn delay_new(search: &mut Search) -> bool {
    let options = search.options;
    let count = state_frequencies(options);
    let mut delay = 0_i32;
    for &satellite in search.satellites {
        let Some(track) = track_of(search.tracks, satellite) else {
            continue;
        };
        for f in 0..count {
            if track.fix[f] == USED && track.lock[f] == 0 {
                delay = delay.saturating_add(DELAY_STEP);
                track.lock[f] = options.min_lock.saturating_neg().saturating_sub(delay);
                search.events.push(RtkEvent::AmbiguityDelayed {
                    satellite,
                    frequency: f,
                });
            }
        }
    }
    delay > 0
}

/// Gives a left-out satellite its lock counts back when the ratio did not rise enough.
fn give_back(search: &mut Search, satellite: Satellite, locks: [i32; MAX_FREQUENCIES], ratio: f32) {
    let limit = GIVE_BACK_FACTOR * f64::from(search.state.last_ratio);
    if ratio >= last_threshold(search) || f64::from(ratio) >= limit {
        return;
    }
    if let Some(track) = track_of(search.tracks, satellite) {
        track.lock = locks;
        search
            .events
            .push(RtkEvent::AmbiguityRestored { satellite });
    }
}

/// The systems of one search besides the others: GPS is always in it.
#[derive(Clone, Copy, Debug)]
struct Systems {
    glonass: bool,
    sbas: bool,
}

/// A pair of satellites: the frequency, the reference and the other one.
type Pair = (usize, Satellite, Satellite);

/// The pairs of the search, and the flags of the tracks: all flags are cleared first. In
/// each group of systems and each frequency the reference is the first usable satellite by
/// number.
fn pairs(search: &mut Search, systems: Systems) -> Vec<Pair> {
    let options = search.options;
    let ambiguity = &options.ambiguity;
    for (_, track) in search.tracks.iter_mut() {
        track.fix = [NOT_USED; MAX_FREQUENCIES];
    }
    let mut pairs = Vec::new();
    for group in 0..SYSTEM_GROUPS {
        let off = (group == GLONASS_GROUP && !systems.glonass)
            || (group == BEIDOU_GROUP && !ambiguity.beidou);
        for f in 0..state_frequencies(options) {
            let states = search.states;
            let usable = |track: &SatTrack| {
                !off && track.lock[f] >= 0
                    && track.slip[f] & LLI_HALFC == 0
                    && track.azel.map_or(0.0, |azel| azel[1]) >= ambiguity.elevation_mask
            };
            let members = search.tracks.iter_mut().filter(|(satellite, track)| {
                system_group(satellite.system()) == group
                    && states.value(StateKey::Bias(f, **satellite)) != 0.0
                    && track.valid[f]
            });
            let mut members: Vec<(Satellite, &mut SatTrack)> = members
                .map(|(&satellite, track)| (satellite, track))
                .collect();
            let mut reference = None;
            for (at, (satellite, track)) in members.iter_mut().enumerate() {
                if usable(track) {
                    track.fix[f] = USED;
                    reference = Some((at, *satellite));
                    break;
                }
                track.fix[f] = LEFT_OUT;
            }
            let Some((reference_at, reference)) = reference else {
                continue;
            };
            let before = pairs.len();
            for (at, (satellite, track)) in members.iter_mut().enumerate() {
                if at == reference_at || (!systems.sbas && satellite.system() == System::Sbas) {
                    continue;
                }
                if usable(track) {
                    pairs.push((f, reference, *satellite));
                    track.fix[f] = USED;
                } else {
                    track.fix[f] = LEFT_OUT;
                }
            }
            if pairs.len() == before {
                members[reference_at].1.fix[f] = LEFT_OUT;
            }
        }
    }
    pairs
}

/// One search: the pairs, the integer least squares step, the ratio test and the fixed values.
fn attempt(search: &mut Search, systems: Systems) -> Resolution {
    let ambiguity = &search.options.ambiguity;
    let list = pairs(search, systems);
    let n = list.len();
    let states = search.states;
    let p = |a: StateKey, b: StateKey| states.covariance(a, b);
    let ambiguity_keys: Vec<(StateKey, StateKey)> = list
        .iter()
        .map(|&(f, reference, satellite)| {
            (StateKey::Bias(f, reference), StateKey::Bias(f, satellite))
        })
        .collect();
    let values: Vec<f64> = ambiguity_keys
        .iter()
        .map(|&(r, s)| states.value(r) - states.value(s))
        .collect();
    // row after row; the order of the two subtractions gives the last bits of RTKLIB-EX
    let covariance: Vec<f64> = ambiguity_keys
        .iter()
        .flat_map(|&(ri, si)| {
            ambiguity_keys
                .iter()
                .map(move |&(rj, sj)| (p(ri, rj) - p(si, rj)) - (p(ri, sj) - p(si, sj)))
        })
        .collect();
    let mut report = AmbiguityAttempt {
        pairs: list
            .iter()
            .zip(&values)
            .enumerate()
            .map(|(i, (&(f, reference, satellite), &value))| AmbiguityPair {
                reference,
                satellite,
                frequency: f,
                value,
                variance: covariance[i * n + i],
                integer: None,
            })
            .collect(),
        ratio: None,
        threshold: None,
        squared_norms: None,
        outcome: AmbiguityOutcome::TooFewPairs,
    };
    // a count of 0 minimum satellites asks for -1 pairs
    search.state.pair_count = 0;
    if (n as u64) + 1 < u64::from(ambiguity.min_fixed_satellites) {
        search.events.push(RtkEvent::TooFewAmbiguities { count: n });
        search.attempts.push(report);
        return Resolution::default();
    }
    search.state.pair_count = u32::try_from(n).unwrap_or(u32::MAX);
    let found = match integer_least_squares(&values, &covariance, CANDIDATES) {
        Ok(found) => found,
        Err(error) => {
            search.events.push(RtkEvent::AmbiguitySearchFailed {
                error: error.clone(),
            });
            report.outcome = AmbiguityOutcome::SearchFailed(error);
            search.attempts.push(report);
            return Resolution::default();
        }
    };
    let (best, second) = (&found[0], &found[1]);
    for (pair, &integer) in report.pairs.iter_mut().zip(&best.ambiguities) {
        pair.integer = Some(integer);
    }
    let norms = [best.squared_norm, second.squared_norm];
    let ratio = solution_ratio(norms);
    let threshold = ratio_threshold(ambiguity, n);
    search.state.threshold = Some(threshold);
    report.ratio = Some(f64::from(ratio));
    report.threshold = Some(f64::from(threshold));
    report.squared_norms = Some(norms);
    let resolution = |fixed| Resolution {
        ratio: Some(ratio),
        fixed,
    };
    if !passes(norms, threshold) {
        search.events.push(RtkEvent::AmbiguityValidationFailed {
            pairs: n,
            ratio: f64::from(ratio),
            threshold: f64::from(threshold),
        });
        report.outcome = AmbiguityOutcome::RatioTooLow;
        search.attempts.push(report);
        return resolution(None);
    }
    let keys: Vec<StateKey> = states
        .keys()
        .iter()
        .copied()
        .filter(|key| !matches!(key, StateKey::Bias(..)))
        .collect();
    // the float values first: they stay when the covariance cannot be inverted
    search.state.fixed = keys.iter().map(|&key| (key, states.value(key))).collect();
    search.state.fixed_glonass_variance =
        array::from_fn(|f| states.variance(StateKey::GlonassBias(f)));
    let Some(inverse) = invert_finite(n, &covariance) else {
        search.events.push(RtkEvent::AmbiguitySearchFailed {
            error: Error::SingularMatrix,
        });
        report.outcome = AmbiguityOutcome::NotInvertible;
        search.attempts.push(report);
        return resolution(None);
    };
    let qab: Vec<f64> = keys
        .iter()
        .flat_map(|&key| {
            ambiguity_keys
                .iter()
                .map(move |&(r, s)| p(key, r) - p(key, s))
        })
        .collect();
    let residuals: Vec<f64> = values
        .iter()
        .zip(&best.ambiguities)
        .map(|(y, b)| y - b)
        .collect();
    let solved: Vec<f64> = inverse
        .chunks_exact(n)
        .map(|row| sum_products(row.iter().zip(&residuals).map(|(q, d)| q * d)))
        .collect();
    for ((_, value), row) in search.state.fixed.iter_mut().zip(qab.chunks_exact(n)) {
        *value -= sum_products(row.iter().zip(&solved).map(|(q, d)| q * d));
    }
    let qq: Vec<f64> = qab
        .chunks_exact(n)
        .flat_map(|row| {
            let inverse = &inverse;
            (0..n).map(move |j| {
                sum_products(
                    row.iter()
                        .zip(inverse.iter().skip(j).step_by(n))
                        .map(|(q, i)| q * i),
                )
            })
        })
        .collect();
    let fixed = Fixed {
        biases: Vec::new(),
        keys,
        qab,
        qq,
        pairs: n,
    };
    search.state.fixed_glonass_variance = array::from_fn(|f| {
        fixed.covariance(states, StateKey::GlonassBias(f), StateKey::GlonassBias(f))
    });
    let biases = ambiguity_keys
        .iter()
        .zip(&best.ambiguities)
        .flat_map(|(&(r, s), b)| {
            let reference = states.value(r);
            [(r, reference), (s, reference - b)]
        })
        .collect();
    report.outcome = AmbiguityOutcome::Fixed;
    search.attempts.push(report);
    // one pair alone passes the test, but the epoch stays float
    resolution((n > 1).then_some(Fixed { biases, ..fixed }))
}

/// The ratio that the solution shows, from the squared norms of the two candidates.
fn solution_ratio([best, second]: [f64; 2]) -> f32 {
    let ratio = if best > 0.0 {
        (second / best) as f32
    } else {
        0.0
    };
    if f64::from(ratio) > RATIO_CAP {
        RATIO_CAP as f32
    } else {
        ratio
    }
}

/// The ratio test, on the squared norms and not on the ratio that the solution shows. A best
/// squared norm of 0 passes.
fn passes([best, second]: [f64; 2], threshold: f32) -> bool {
    best <= 0.0 || second / best >= f64::from(threshold)
}

/// The threshold of the ratio for a search of `pairs` pairs, in single precision between
/// the steps.
fn ratio_threshold(options: &AmbiguityOptions, pairs: usize) -> f32 {
    let (min, max) = (options.ratio_threshold_min, options.ratio_threshold_max);
    if min == max {
        return options.ratio_threshold as f32;
    }
    let [first, rest @ ..] = THRESHOLD_POLYNOMIALS.map(|row| {
        let [leading, others @ ..] = row;
        others
            .iter()
            .fold(leading, |sum, c| sum * options.ratio_threshold + c)
    });
    let count = pairs.min(THRESHOLD_PAIRS_LIMIT) as f64 + 1.0;
    let value = rest.iter().fold(first as f32, |value, c| {
        (f64::from(value) / count + c) as f32
    });
    f64::from(value).max(min).min(max) as f32
}

#[cfg(test)]
mod tests;
