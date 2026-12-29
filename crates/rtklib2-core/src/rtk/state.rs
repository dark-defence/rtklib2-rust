// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The state store of the RTK engine: the states and their covariance, the satellite tracks
//! and the observation records.
//!
//! RTKLIB-EX keeps all possible states and a dense `nx x nx` covariance and
//! treats a state with the value 0.0 as not in use. This store keeps only the states in
//! use, in the index order of RTKLIB-EX: a sum over them has the same term order.
//!
//! A state that is set to 0.0 without [`States::init`] keeps only its variance: every reader
//! of such a state in the engine reads the diagonal only, the filter and the position
//! time update skip it, and `init` clears its row and column before it is used again.

use super::Receiver;
use crate::sat::{Satellite, System};
use crate::signal::Code;
use crate::time::Time;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

/// Number of frequency slots of the RTKLIB-EX reference build (commands.txt section 2).
pub(crate) const MAX_FREQUENCIES: usize = 4;

/// The key of a state. The derived order is the index order of RTKLIB-EX for the states of
/// the RTK engine (the two keys of the PPP engine are not used there):
/// position block, ionosphere by satellite, troposphere of the rover then the
/// base, receiver bias of GLONASS by frequency, phase bias by frequency then satellite.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StateKey {
    /// Position 0 to 2, velocity 3 to 5, acceleration 6 to 8 (ECEF).
    Position(usize),
    /// Receiver clock of a system of `rtklib2_core::ppp` (m), by index.
    Clock(usize),
    /// Ionosphere delay of a satellite.
    Ionosphere(Satellite),
    /// Troposphere of a receiver: zenith wet delay (0) and the two gradients (1, 2).
    Troposphere(Receiver, usize),
    /// Receiver bias between the GLONASS channels of a frequency (index 0 or 1), in m for
    /// each step of the channel number.
    GlonassBias(usize),
    /// Code delay of the third frequency slot against the combination of the first two
    /// (m), in `rtklib2_core::ppp`.
    CodeDelay,
    /// Phase bias of a frequency (index from 0) and a satellite.
    Bias(usize, Satellite),
}

/// The states in use with their values and covariance. A key is held from [`States::init`]
/// until a call of `init` with the value 0.0 and the variance 0.0 removes it; a key that is not
/// held has the value 0.0 and may have a kept variance.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct States {
    keys: Vec<StateKey>,           // the held keys in key order
    values: Vec<f64>,              // the values of the held keys
    covariance: Vec<f64>,          // the covariance of the held keys, row after row
    kept: BTreeMap<StateKey, f64>, // the variance of keys that are not held
}

impl States {
    /// An empty store: every state has the value 0.0 and the variance 0.0.
    pub(crate) fn new() -> States {
        States::default()
    }

    pub(crate) fn keys(&self) -> &[StateKey] {
        &self.keys
    }

    /// Whether every value, covariance element and kept variance is finite (known difference
    /// D20 of `rtklib2_core::rtk`).
    pub(crate) fn is_finite(&self) -> bool {
        self.values
            .iter()
            .chain(&self.covariance)
            .chain(self.kept.values())
            .all(|v| v.is_finite())
    }

    /// Whether the key is held (see [`States::init`]).
    pub(crate) fn contains(&self, key: StateKey) -> bool {
        self.keys.binary_search(&key).is_ok()
    }

    /// The value; 0.0 when the key is not held.
    pub(crate) fn value(&self, key: StateKey) -> f64 {
        self.keys
            .binary_search(&key)
            .map_or(0.0, |i| self.values[i])
    }

    /// The variance: of the held key, else the kept one, else 0.0.
    pub(crate) fn variance(&self, key: StateKey) -> f64 {
        match self.keys.binary_search(&key) {
            Ok(i) => self.covariance[i * self.keys.len() + i],
            Err(_) => self.kept.get(&key).copied().unwrap_or(0.0),
        }
    }

    /// The covariance; 0.0 when a key is not held, the variance for equal keys.
    pub(crate) fn covariance(&self, a: StateKey, b: StateKey) -> f64 {
        if a == b {
            return self.variance(a);
        }
        match (self.keys.binary_search(&a), self.keys.binary_search(&b)) {
            (Ok(i), Ok(j)) => self.covariance[i * self.keys.len() + j],
            _ => 0.0,
        }
    }

    /// Sets a state and clears its row and column. `init(key, 0.0, 0.0)` removes the key and
    /// its kept variance: it is the same as a state that is not held.
    pub(crate) fn init(&mut self, key: StateKey, value: f64, variance: f64) {
        self.kept.remove(&key);
        if value == 0.0 && variance == 0.0 {
            if let Ok(i) = self.keys.binary_search(&key) {
                self.remove_at(i);
            }
            return;
        }
        let i = self.keys.binary_search(&key).unwrap_or_else(|i| {
            self.insert_at(i, key);
            i
        });
        let n = self.keys.len();
        self.covariance[i * n..(i + 1) * n].fill(0.0);
        self.covariance
            .iter_mut()
            .skip(i)
            .step_by(n)
            .for_each(|v| *v = 0.0);
        self.covariance[i * n + i] = variance;
        self.values[i] = value;
    }

    /// Sets the value to 0.0 without [`States::init`]: the value is 0.0 and only the
    /// variance stays (the key is no more held, so not in [`States::filter_keys`]). Does
    /// nothing for a key that is not held.
    pub(crate) fn set_zero(&mut self, key: StateKey) {
        if let Ok(i) = self.keys.binary_search(&key) {
            let variance = self.variance(key);
            self.remove_at(i);
            if variance != 0.0 {
                self.kept.insert(key, variance);
            }
        }
    }

    /// Adds `delta` to the value of a held key and returns true; false for a key that is
    /// not held. It acts on every held key, also one with the value 0.0. RTKLIB-EX adds to a
    /// state only when its value is not 0.0: the caller tests `value(key) != 0.0`.
    pub(crate) fn add_value(&mut self, key: StateKey, delta: f64) -> bool {
        self.keys
            .binary_search(&key)
            .map(|i| self.values[i] += delta)
            .is_ok()
    }

    /// Adds `delta` to the variance; also for a key that is not held,
    /// as RTKLIB-EX adds to the diagonal of any state.
    pub(crate) fn add_variance(&mut self, key: StateKey, delta: f64) {
        if let Ok(i) = self.keys.binary_search(&key) {
            let n = self.keys.len();
            self.covariance[i * n + i] += delta;
        } else {
            let entry = self.kept.entry(key).or_insert(0.0);
            *entry += delta;
            if *entry == 0.0 {
                self.kept.remove(&key);
            }
        }
    }

    /// Writes the value of a held key and returns true; false for a key that is not held.
    pub(crate) fn set_value(&mut self, key: StateKey, value: f64) -> bool {
        self.keys
            .binary_search(&key)
            .map(|i| self.values[i] = value)
            .is_ok()
    }

    /// Writes `P[a,b]` (not the symmetric entry) of two held keys and returns true; false
    /// when a key is not held.
    pub(crate) fn set_covariance(&mut self, a: StateKey, b: StateKey, value: f64) -> bool {
        match (self.keys.binary_search(&a), self.keys.binary_search(&b)) {
            (Ok(i), Ok(j)) => {
                let n = self.keys.len();
                self.covariance[i * n + j] = value;
                true
            }
            _ => false,
        }
    }

    /// The states of the measurement update: held keys with a value that is not 0.0 and a
    /// variance above 0.0, in key order.
    pub(crate) fn filter_keys(&self) -> Vec<StateKey> {
        self.transition_keys(0)
    }

    /// The states of the time update: the held position keys below `position_states` (3 or
    /// 9), also with the value 0.0, and the [`States::filter_keys`] of the other keys. A
    /// position key that is not held has the value 0.0 and the variance 0.0 and is not
    /// listed. RTKLIB-EX lists the 9 position states whether they are held or not; the
    /// difference cannot be reached: the transition runs only with dynamics, and before any
    /// transition all 9 states are set with a variance above 0.
    pub(crate) fn transition_keys(&self, position_states: usize) -> Vec<StateKey> {
        let used = |key: &StateKey| match key {
            StateKey::Position(i) if *i < position_states => true,
            _ => self.value(*key) != 0.0 && self.variance(*key) > 0.0,
        };
        self.keys.iter().copied().filter(used).collect()
    }

    /// Adds a zero row and column for `key` at `pos`.
    fn insert_at(&mut self, pos: usize, key: StateKey) {
        let n = self.keys.len();
        let old = |k: usize| (k != pos).then(|| if k < pos { k } else { k - 1 });
        // The exact capacity: `collect` on a `flat_map` grows the vector by doubling.
        let mut covariance = Vec::with_capacity((n + 1) * (n + 1));
        for i in 0..=n {
            for j in 0..=n {
                covariance.push(match (old(i), old(j)) {
                    (Some(a), Some(b)) => self.covariance[a * n + b],
                    _ => 0.0,
                });
            }
        }
        self.covariance = covariance;
        self.keys.insert(pos, key);
        self.values.insert(pos, 0.0);
    }

    /// Removes the row and the column at `pos`.
    fn remove_at(&mut self, pos: usize) {
        let n = self.keys.len();
        let old = |k: usize| if k < pos { k } else { k + 1 };
        // The exact capacity, as in `insert_at`.
        let mut covariance = Vec::with_capacity((n - 1) * (n - 1));
        for i in 0..n - 1 {
            for j in 0..n - 1 {
                covariance.push(self.covariance[old(i) * n + old(j)]);
            }
        }
        self.covariance = covariance;
        self.keys.remove(pos);
        self.values.remove(pos);
    }
}

/// The status of a satellite, without the MW combination and the phase windup of PPP; one
/// array entry for each frequency slot. The saved loss of lock indicator of the rover is
/// in the bits 7-6 of `slip` and the one of the base in the bits 5-4.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SatTrack {
    pub(crate) system: System,
    pub(crate) spp_valid: bool, // used by the single point position
    /// Azimuth and elevation (rad). `None` where the single point position did not compute
    /// the angles (RTKLIB-EX holds 0, 0).
    pub(crate) azel: Option<[f64; 2]>,
    pub(crate) code_residual: [Option<f64>; MAX_FREQUENCIES], // (m); `None`: 0.0 in RTKLIB-EX
    pub(crate) phase_residual: [Option<f64>; MAX_FREQUENCIES], // (m); `None`: 0.0 in RTKLIB-EX
    pub(crate) valid: [bool; MAX_FREQUENCIES],                // used in the last update
    pub(crate) snr_rover: [f32; MAX_FREQUENCIES],             // (dB-Hz)
    pub(crate) snr_base: [f32; MAX_FREQUENCIES],              // (dB-Hz)
    pub(crate) fix: [u8; MAX_FREQUENCIES],                    // flags of the integer search
    pub(crate) slip: [u8; MAX_FREQUENCIES], // with the saved LLI in bits 7-6 and 5-4
    pub(crate) half: [bool; MAX_FREQUENCIES], // the half-cycle flag is valid
    pub(crate) lock: [i32; MAX_FREQUENCIES], // lock count of the phase
    /// The channel bias (cycles) that the holds learned, 0.0 without one: of GLONASS and SBAS
    /// satellites with [`GlonassAmbiguity::FixAndHold`](super::GlonassAmbiguity::FixAndHold).
    pub(crate) channel_bias: [f64; MAX_FREQUENCIES],
    pub(crate) outage: [u32; MAX_FREQUENCIES],     // wraps
    pub(crate) slip_count: [u32; MAX_FREQUENCIES], // wraps
    pub(crate) reject_count: [u32; MAX_FREQUENCIES], // wraps
    pub(crate) gf: [f64; MAX_FREQUENCIES - 1],     // geometry-free phase (m)
    pub(crate) phase_time: [[Option<Time>; MAX_FREQUENCIES]; 2], // [rover, base]
    pub(crate) phase: [[f64; MAX_FREQUENCIES]; 2], // (cycles): [rover, base]
    pub(crate) code: [[Option<Code>; 2]; MAX_FREQUENCIES], // per slot: [rover, base]
    /// The length of one cycle of the ionosphere-free combination of the last rover record of
    /// the satellite that had one (m); `None` before the first. One value: with the
    /// combination the bias has slot 0 only. Not in RTKLIB-EX: the factor of the bias noise
    /// in a call where the record has no combination (`bias_noise_scale`, known difference
    /// KD-RK16 of the module documentation of `rtklib2_core::rtk`).
    pub(crate) cycle_length: Option<f64>,
}

impl SatTrack {
    /// Whether every float of the track is finite.
    fn is_finite(&self) -> bool {
        let floats = self
            .azel
            .iter()
            .flatten()
            .chain(self.code_residual.iter().flatten())
            .chain(self.phase_residual.iter().flatten())
            .chain(&self.gf)
            .chain(&self.channel_bias)
            .chain(self.phase.iter().flatten())
            .chain(self.cycle_length.iter());
        let mut times = self.phase_time.iter().flatten().flatten();
        floats.copied().all(f64::is_finite)
            && self
                .snr_rover
                .iter()
                .chain(&self.snr_base)
                .all(|v| v.is_finite())
            && times.all(|t| t.frac().is_finite())
    }

    /// A track as it is after the start: zero everywhere.
    fn new(system: System) -> SatTrack {
        SatTrack {
            system,
            spp_valid: false,
            azel: None,
            code_residual: [None; MAX_FREQUENCIES],
            phase_residual: [None; MAX_FREQUENCIES],
            valid: [false; MAX_FREQUENCIES],
            snr_rover: [0.0; MAX_FREQUENCIES],
            snr_base: [0.0; MAX_FREQUENCIES],
            fix: [0; MAX_FREQUENCIES],
            slip: [0; MAX_FREQUENCIES],
            half: [false; MAX_FREQUENCIES],
            lock: [0; MAX_FREQUENCIES],
            channel_bias: [0.0; MAX_FREQUENCIES],
            outage: [0; MAX_FREQUENCIES],
            slip_count: [0; MAX_FREQUENCIES],
            reject_count: [0; MAX_FREQUENCIES],
            gf: [0.0; MAX_FREQUENCIES - 1],
            phase_time: [[None; MAX_FREQUENCIES]; 2],
            phase: [[0.0; MAX_FREQUENCIES]; 2],
            code: [[None; 2]; MAX_FREQUENCIES],
            cycle_length: None,
        }
    }
}

/// The tracks of the satellites, made on first use. The bias update of RTKLIB-EX adds 1 to
/// the outage counter of every satellite in each call and sets the lock count to minus the
/// minimum lock count once the counter is above the maximum outage, so the counters of a
/// satellite that never had a bias state follow from the number of calls;
/// [`Tracks::track_mut`] makes a missing track so.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Tracks {
    tracks: BTreeMap<Satellite, SatTrack>,
    calls: u32,
}

impl Tracks {
    pub(crate) fn new() -> Tracks {
        Tracks::default()
    }

    /// The number of calls of the bias update so far (wraps).
    #[cfg(test)]
    pub(crate) fn calls(&self) -> u32 {
        self.calls
    }

    /// Counts one call of the bias update (at its end).
    pub(crate) fn add_call(&mut self) {
        self.calls = self.calls.wrapping_add(1);
    }

    /// Whether every float of every track is finite.
    pub(crate) fn is_finite(&self) -> bool {
        self.tracks.values().all(SatTrack::is_finite)
    }

    /// The track of a satellite, if it has one.
    pub(crate) fn get(&self, satellite: Satellite) -> Option<&SatTrack> {
        self.tracks.get(&satellite)
    }

    /// The tracks in satellite order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&Satellite, &SatTrack)> {
        self.tracks.iter()
    }

    /// The tracks in satellite order, for change.
    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = (&Satellite, &mut SatTrack)> {
        self.tracks.iter_mut()
    }

    /// The track of a satellite. A missing track is made with the values that a satellite
    /// without a bias state has: for each frequency below `frequencies`, the outage
    /// counter is the number of calls so far and the lock count is `-min_lock` when that
    /// number is above `max_outage`, else 0. All other values are as after the start.
    pub(crate) fn track_mut(
        &mut self,
        satellite: Satellite,
        frequencies: usize,
        max_outage: u32,
        min_lock: i32,
    ) -> &mut SatTrack {
        let calls = self.calls;
        self.tracks.entry(satellite).or_insert_with(|| {
            let mut track = SatTrack::new(satellite.system());
            let used = frequencies.min(MAX_FREQUENCIES);
            track.outage[..used].fill(calls);
            if calls > max_outage {
                track.lock[..used].fill(min_lock.saturating_neg());
            }
            track
        })
    }
}

/// One observation record in the slot layout of RTKLIB-EX. A value
/// that RTKLIB-EX stores as 0.0 when missing is `None`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ObsRecord {
    pub(crate) satellite: Satellite,
    pub(crate) receiver: Receiver,
    pub(crate) time: Time,
    pub(crate) code: [Option<Code>; MAX_FREQUENCIES], // `None` is no code
    pub(crate) phase: [Option<f64>; MAX_FREQUENCIES], // (cycles)
    pub(crate) pseudorange: [Option<f64>; MAX_FREQUENCIES], // (m)
    pub(crate) doppler: [Option<f32>; MAX_FREQUENCIES], // (Hz)
    pub(crate) snr: [Option<f32>; MAX_FREQUENCIES],   // (dB-Hz)
    pub(crate) pseudorange_std: [f32; MAX_FREQUENCIES], // (m), 0.0 is none
    pub(crate) phase_std: [f32; MAX_FREQUENCIES],     // (cycles), 0.0 is none
    pub(crate) lli: [u8; MAX_FREQUENCIES],            // bits 0-1
}

impl ObsRecord {
    /// Whether the time, the phases, the pseudoranges, the Dopplers, the SNRs and the
    /// standard deviations are finite.
    pub(crate) fn is_finite(&self) -> bool {
        self.time.frac().is_finite()
            && self
                .phase
                .iter()
                .chain(&self.pseudorange)
                .flatten()
                .all(|v| v.is_finite())
            && self
                .doppler
                .iter()
                .chain(&self.snr)
                .flatten()
                .chain(&self.pseudorange_std)
                .chain(&self.phase_std)
                .all(|v| v.is_finite())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values are worked out by hand from the rules of RTKLIB-EX (source read), with
    // exact binary numbers; a test of a known difference takes the rule of its label, and a
    // test of a rule that only this crate has (memory, keys, input length) takes the rule of
    // its documentation.

    fn sat(system: System, prn: u8) -> Satellite {
        Satellite::new(system, prn).unwrap()
    }

    fn g01() -> Satellite {
        sat(System::Gps, 1)
    }

    /// Three held position keys: P = [[4, 1, 2], [1, 5, 3], [2, 3, 6]], values 1, 2, 3.
    fn three() -> (States, [StateKey; 3]) {
        let keys = [0, 1, 2].map(StateKey::Position);
        let mut s = States::new();
        for (key, value) in keys.iter().zip([1.0, 2.0, 3.0]) {
            s.init(*key, value, 1.0);
        }
        let p = [[4.0, 1.0, 2.0], [1.0, 5.0, 3.0], [2.0, 3.0, 6.0]];
        for (a, row) in keys.iter().zip(p) {
            for (b, v) in keys.iter().zip(row) {
                assert!(s.set_covariance(*a, *b, v));
            }
        }
        (s, keys)
    }

    /// The order of the keys is the index order: position 0 to 8, ionosphere G01 < R01 < E01
    /// < J01 < C01, troposphere rover 0 to 2 then base 0 to 2, bias by frequency first then
    /// satellite, and the blocks in this order.
    #[test]
    fn the_order_of_the_keys_is_the_c_index_order() {
        let ascending = |keys: Vec<StateKey>| assert!(keys.windows(2).all(|w| w[0] < w[1]));
        ascending((0..9).map(StateKey::Position).collect());
        let systems = [(System::Gps, 1), (System::Glonass, 1), (System::Galileo, 1)];
        let others = [(System::Qzss, 193), (System::BeiDou, 1)];
        ascending(
            systems
                .iter()
                .chain(&others)
                .map(|(s, p)| StateKey::Ionosphere(sat(*s, *p)))
                .collect(),
        );
        ascending(
            [Receiver::Rover, Receiver::Base]
                .into_iter()
                .flat_map(|r| (0..3).map(move |i| StateKey::Troposphere(r, i)))
                .collect(),
        );
        let last = sat(System::Sbas, 158);
        ascending(vec![
            StateKey::Position(8),
            StateKey::Ionosphere(last),
            StateKey::Troposphere(Receiver::Base, 2),
            StateKey::Bias(0, g01()),
            StateKey::Bias(0, last),
            StateKey::Bias(1, g01()),
        ]);
    }

    /// `init` clears the row and the column of the key and keeps
    /// the other entries.
    #[test]
    fn init_clears_the_row_and_the_column() {
        let (mut s, [a, b, c]) = three();
        s.init(b, 7.0, 9.0);
        assert_eq!((s.value(b), s.variance(b)), (7.0, 9.0));
        for (x, y) in [(a, b), (b, a), (b, c), (c, b)] {
            assert_eq!(s.covariance(x, y), 0.0);
        }
        assert_eq!((s.covariance(a, c), s.covariance(c, a)), (2.0, 2.0));
        assert_eq!((s.variance(a), s.variance(c), s.value(a)), (4.0, 6.0, 1.0));
    }

    /// The covariance has the exact capacity after an insert and after a remove. `collect` on
    /// a `flat_map` gives the capacity 16 for 9 values (doubling from a lower size hint of 0).
    #[test]
    fn the_covariance_has_the_exact_capacity() {
        let (mut s, [a, b, c]) = three();
        assert_eq!((s.covariance.len(), s.covariance.capacity()), (9, 9));
        let extra = StateKey::Position(3);
        s.init(extra, 4.0, 1.0);
        assert_eq!((s.covariance.len(), s.covariance.capacity()), (16, 16));
        s.init(extra, 0.0, 0.0);
        assert_eq!((s.covariance.len(), s.covariance.capacity()), (9, 9));
        assert_eq!(s.keys(), [a, b, c]);
    }

    /// A new key goes to its place in the key order and keeps the other entries.
    #[test]
    fn a_new_key_goes_to_its_place_in_the_order() {
        let (mut s, [a, _, c]) = three();
        let (ion, bias) = (StateKey::Ionosphere(g01()), StateKey::Bias(0, g01()));
        s.init(bias, 6.0, 3.0);
        s.init(ion, 5.0, 2.0);
        s.init(StateKey::Position(3), 8.0, 4.0);
        assert_eq!(s.keys()[3..], [StateKey::Position(3), ion, bias]);
        assert_eq!((s.covariance(a, c), s.variance(ion)), (2.0, 2.0));
    }

    /// `init(key, 0.0, 0.0)` removes the key and a kept variance.
    #[test]
    fn init_with_zero_value_and_variance_removes_the_key() {
        let (mut s, [a, b, c]) = three();
        s.init(b, 0.0, 0.0);
        assert!(!s.contains(b));
        assert_eq!(
            (s.value(b), s.variance(b), s.covariance(a, c)),
            (0.0, 0.0, 2.0)
        );
        let bias = StateKey::Bias(1, g01());
        s.add_variance(bias, 0.5);
        s.init(bias, 0.0, 0.0);
        assert_eq!(s.variance(bias), 0.0);
    }

    /// `set_zero` keeps only the variance and the key leaves `filter_keys`.
    #[test]
    fn set_zero_keeps_only_the_variance() {
        let (mut s, [a, b, c]) = three();
        s.set_zero(b);
        assert_eq!(
            (s.value(b), s.variance(b), s.covariance(a, b)),
            (0.0, 5.0, 0.0)
        );
        assert_eq!(s.filter_keys(), vec![a, c]);
        s.add_variance(b, 0.25); // noise is added to the diagonal
        assert_eq!(s.variance(b), 5.25);
        s.init(b, 3.0, 2.0);
        assert_eq!((s.variance(b), s.covariance(b, c)), (2.0, 0.0));
        s.set_zero(StateKey::Position(7)); // not held: nothing happens
        assert_eq!(s.variance(StateKey::Position(7)), 0.0);
    }

    /// `add_variance` on a key that is not held makes `variance` return the sum.
    #[test]
    fn add_variance_works_for_a_key_that_is_not_held() {
        let (mut s, [a, ..]) = three();
        s.add_variance(a, 0.5);
        assert_eq!(s.variance(a), 4.5);
        let bias = StateKey::Bias(1, g01());
        s.add_variance(bias, 0.25);
        s.add_variance(bias, 0.5);
        assert_eq!((s.variance(bias), s.contains(bias)), (0.75, false));
        s.add_variance(bias, -0.75);
        assert_eq!(s.variance(bias), 0.0);
    }

    /// The writers work for held keys only.
    #[test]
    fn the_writers_need_held_keys() {
        let (mut s, [a, b, _]) = three();
        let other = StateKey::Position(8);
        assert!(s.add_value(a, 0.5) && s.set_value(b, -2.0) && s.set_covariance(a, b, 0.5));
        assert_eq!((s.value(a), s.value(b)), (1.5, -2.0));
        assert_eq!((s.covariance(a, b), s.covariance(b, a)), (0.5, 1.0));
        assert!(!s.add_value(other, 0.5) && !s.set_value(other, 1.0));
        assert!(!s.set_covariance(a, other, 1.0));
        assert_eq!(s.value(other), 0.0);
    }

    /// A held key with the value 0.0 or the variance 0.0 is not in `filter_keys`, a position
    /// key below `position_states` stays in `transition_keys`, and the keys come in key
    /// order, not in the order of `init`.
    #[test]
    fn a_held_zero_value_is_not_filtered_but_a_position_key_is_transitioned() {
        let mut s = States::new();
        let bias = |f| StateKey::Bias(f, g01());
        let (p0, p3, ion) = (
            StateKey::Position(0),
            StateKey::Position(3),
            StateKey::Ionosphere(g01()),
        );
        s.init(bias(1), 5.0, 0.0);
        s.init(bias(0), 5.0, 1.0);
        s.init(ion, 0.0, 2.0);
        s.init(p3, 0.0, 9.0);
        s.init(p0, 1.0, 4.0);
        assert_eq!(s.filter_keys(), vec![p0, bias(0)]);
        assert_eq!(s.transition_keys(9), vec![p0, p3, bias(0)]);
        assert_eq!(s.transition_keys(3), vec![p0, bias(0)]);
    }

    /// A track first needed after 3 calls, with `max_outage` 2 and `min_lock` 5, has the
    /// outage 3 below `frequencies` and 0 above, and the lock -5; a track that exists is not
    /// made again; with 2 calls there is no reset (strict `>`).
    #[test]
    fn a_new_track_has_the_counters_of_a_satellite_without_a_bias_state() {
        let mut tracks = Tracks::new();
        tracks.add_call();
        tracks.add_call();
        assert_eq!(
            tracks.track_mut(sat(System::Glonass, 1), 9, 2, 5).lock,
            [0; 4]
        );
        tracks.add_call();
        let track = tracks.track_mut(g01(), 2, 2, 5);
        assert_eq!((track.outage, track.lock), ([3, 3, 0, 0], [-5, -5, 0, 0]));
        assert_eq!(
            (track.system, track.slip, track.code),
            (System::Gps, [0; 4], [[None; 2]; 4])
        );
        track.outage[0] = 9;
        tracks.add_call();
        assert_eq!(tracks.track_mut(g01(), 2, 2, 5).outage, [9, 3, 0, 0]);
        assert_eq!(tracks.calls(), 4);
    }

    /// Known difference D20: the store check reads the values, the covariance and the kept
    /// variances.
    ///
    /// Source: known difference D20 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn the_store_check_reads_values_covariance_and_kept_variances() {
        let (s, [a, b, _]) = three();
        assert!(States::new().is_finite() && s.is_finite());
        let mut value = s.clone();
        value.init(a, f64::NAN, 1.0);
        assert!(!value.is_finite());
        let mut covariance = s.clone();
        assert!(covariance.set_covariance(a, b, f64::INFINITY));
        assert!(!covariance.is_finite());
        let mut kept = s;
        kept.add_variance(StateKey::Position(8), f64::NAN);
        assert!(!kept.is_finite());
    }

    /// Known difference D20: the track check reads every float of the track.
    ///
    /// Source: known difference D20 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn the_track_check_reads_every_float() {
        let bad = f64::NAN;
        let mut track = SatTrack::new(System::Gps);
        assert!(track.is_finite());
        let changes: [fn(&mut SatTrack, f64); 8] = [
            |t, v| t.azel = Some([v, 0.0]),
            |t, v| t.code_residual[3] = Some(v),
            |t, v| t.phase_residual[1] = Some(v),
            |t, v| t.snr_rover[2] = v as f32,
            |t, v| t.snr_base[0] = v as f32,
            |t, v| t.gf[2] = v,
            |t, v| t.phase[1][3] = v,
            |t, v| t.phase_time[1][2] = Some(Time::from_gps_week(2000, 100.0).unwrap() + v),
        ];
        for change in changes {
            change(&mut track, bad);
            assert!(!track.is_finite());
            track = SatTrack::new(System::Gps);
        }
        let mut tracks = Tracks::new();
        assert!(tracks.is_finite());
        tracks.track_mut(g01(), 2, 20, 0).gf[0] = f64::INFINITY;
        assert!(!tracks.is_finite());
    }

    /// Known difference D20: the record check reads the time and every measured value.
    ///
    /// Source: known difference D20 of the module documentation of
    /// `rtklib2_core::rtk`; the expected values follow the rule of rtklib2.
    #[test]
    fn the_record_check_reads_every_value() {
        let record = ObsRecord {
            satellite: g01(),
            receiver: Receiver::Rover,
            time: Time::from_gps_week(2000, 100.0).unwrap(),
            code: [None; MAX_FREQUENCIES],
            phase: [Some(1.0); MAX_FREQUENCIES],
            pseudorange: [Some(2.0e7); MAX_FREQUENCIES],
            doppler: [Some(3.0); MAX_FREQUENCIES],
            snr: [Some(40.0); MAX_FREQUENCIES],
            pseudorange_std: [0.5; MAX_FREQUENCIES],
            phase_std: [0.02; MAX_FREQUENCIES],
            lli: [0; MAX_FREQUENCIES],
        };
        assert!(record.is_finite());
        let changes: [fn(&mut ObsRecord); 7] = [
            |r| r.phase[1] = Some(f64::NAN),
            |r| r.pseudorange[2] = Some(f64::INFINITY),
            |r| r.doppler[0] = Some(f32::NEG_INFINITY),
            |r| r.snr[3] = Some(f32::NAN),
            |r| r.pseudorange_std[1] = f32::INFINITY,
            |r| r.phase_std[2] = f32::NAN,
            |r| r.time = r.time + f64::NAN,
        ];
        for change in changes {
            let mut bad = record.clone();
            change(&mut bad);
            assert!(!bad.is_finite());
        }
    }
}
