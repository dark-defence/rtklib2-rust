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

use super::residuals::system_group;
use super::slip::{LLI_HALFC, state_frequencies};
use super::state::{MAX_FREQUENCIES, SatTrack, StateKey, States, Tracks};
use super::{RtkEvent, RtkOptions};
use crate::error::Error;
use crate::sat::{Satellite, System};
use alloc::vec::Vec;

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
/// RTKLIB-EX default of the number of fixed epochs before the integers are held.
const DEFAULT_MIN_FIXED_EPOCHS: u32 = 20;
/// The largest ratio that a solution shows (no unit). RTKLIB-EX value.
const RATIO_CAP: f64 = 999.9;
/// A threshold below this turns the search off: the second best candidate is never better
/// than the best one.
const SMALLEST_RATIO_THRESHOLD: f64 = 1.0;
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
/// The number of the best candidates that the search gives.
const CANDIDATES: usize = 2;
/// The number of groups of systems, see `system_group`.
const SYSTEM_GROUPS: usize = 6;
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
}

impl AmbiguityUse {
    /// The meaning of a flag of the tracks.
    pub(super) fn from_flag(flag: u8) -> AmbiguityUse {
        match flag {
            NOT_USED => AmbiguityUse::NotUsed,
            LEFT_OUT => AmbiguityUse::LeftOut,
            _ => AmbiguityUse::Used,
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
    /// The ratio test passed.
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
    /// No search: the solution stays float. This is the default.
    #[default]
    Off,
    /// A search in every epoch, on the float ambiguities that the filter carries from epoch
    /// to epoch.
    Continuous,
}

/// Whether GLONASS satellites take part in the search (RTKLIB-EX option `pos2-gloarmode`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlonassAmbiguity {
    /// GLONASS satellites stay float.
    Off,
    /// GLONASS satellites are searched. This is the default.
    ///
    /// No bias between the GLONASS channels is estimated, as RTKLIB-EX. This is right only
    /// when the rover and the base receiver have the same bias, as two receivers of one
    /// type mostly have.
    #[default]
    On,
}

/// The options of the integer ambiguity resolution. The defaults are those of `rnx2rtkp`,
/// except that [`AmbiguityOptions::mode`] is off.
///
/// Each field names its RTKLIB-EX option key and its default.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct AmbiguityOptions {
    /// The search mode. RTKLIB-EX option `pos2-armode`, default off here.
    pub mode: AmbiguityMode,
    /// GLONASS. RTKLIB-EX option `pos2-gloarmode`, default on.
    pub glonass: GlonassAmbiguity,
    /// Whether BeiDou satellites are searched. RTKLIB-EX option `pos2-bdsarmode`, default
    /// off: BeiDou satellites stay float until this is switched on.
    pub beidou: bool,
    /// Whether satellites that are new in the search are left out again and the search is
    /// repeated, when the ratio is much worse than before. RTKLIB-EX option
    /// `pos2-arfilter`, default on.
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
    /// Least number of pairs of the last search after which one satellite is left out in
    /// turn, when that search failed. RTKLIB-EX option `pos2-mindropsats`, default 10.
    pub min_drop_pairs: u32,
    /// Number of fixed epochs in a row after which the integers count as held. RTKLIB-EX
    /// option `pos2-arminfix`, default 20.
    pub min_fixed_epochs: u32,
}

impl Default for AmbiguityOptions {
    fn default() -> AmbiguityOptions {
        AmbiguityOptions {
            mode: AmbiguityMode::Off,
            glonass: GlonassAmbiguity::On,
            beidou: false,
            filter_new_satellites: true,
            ratio_threshold: DEFAULT_RATIO_THRESHOLD,
            ratio_threshold_min: DEFAULT_RATIO_THRESHOLD,
            ratio_threshold_max: DEFAULT_RATIO_THRESHOLD,
            elevation_mask: DEFAULT_ELEVATION_MASK,
            min_fixed_satellites: DEFAULT_MIN_FIXED_SATELLITES,
            min_drop_pairs: DEFAULT_MIN_DROP_PAIRS,
            min_fixed_epochs: DEFAULT_MIN_FIXED_EPOCHS,
        }
    }
}

/// The engine parts that one epoch of the search reads and writes.
pub(super) struct Search<'a> {
    pub(super) options: &'a RtkOptions,
    /// The float states after the update.
    pub(super) states: &'a States,
    pub(super) tracks: &'a mut Tracks,
    pub(super) events: &'a mut Vec<RtkEvent>,
    pub(super) attempts: &'a mut Vec<AmbiguityAttempt>,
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
