// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Position, velocity and clock of a satellite at a time.

use super::{ClockValue, OrbitValue, PreciseProducts, SatelliteAntenna};
use crate::consts::{CLIGHT, OMGE};
use crate::coord::{EcefPosition, norm};
use crate::math;
use crate::sat::Satellite;
use crate::time::Time;
use core::ops::Range;

/// Epochs of the interpolation polynomial of an orbit (order 10).
const NODES: usize = 11;

/// Largest distance of a time from the ends of the orbit or clock records (s).
const MAX_EXTRAPOLATION_S: f64 = 900.0;

/// A step between two orbit epochs above this ends a run of epochs (s), KD-PE1.
const MAX_ORBIT_STEP_S: f64 = 3600.0;

/// Error of an extrapolated orbit: this value times half of the squared distance from the
/// records (m/s^2).
const ORBIT_EXTRAPOLATION_M_PER_S2: f64 = 5e-7;

/// Error of a clock away from a record: this value times the distance (m/s).
const CLOCK_EXTRAPOLATION_M_PER_S: f64 = 0.4e-3;

/// The velocity and the clock drift are differences over this time (s).
const RATE_STEP_S: f64 = 1e-3;

/// Position, velocity and clock of a satellite, from [`PreciseProducts::state`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreciseState {
    /// Position (m) in the Earth-fixed frame of the orbit files: of the antenna phase
    /// center when an antenna was given, else of the centre of mass.
    pub position: EcefPosition,
    /// Velocity of the centre of mass in the Earth-fixed frame (m/s): the difference of
    /// the positions at the time and 1 ms later, divided by 1 ms.
    pub velocity: [f64; 3],
    /// Clock bias (s), with the relativity term `-2 r.v/c^2` of the position and velocity
    /// above and without a group delay, and clock drift (s/s). `None` when there is no
    /// clock at the time.
    pub clock: Option<(f64, f64)>,
    /// Variance of the position and the clock (m^2).
    pub variance: f64,
}

/// Orbit and clock of an orbit file at a time.
struct Orbit {
    /// Position of the centre of mass (m).
    position: [f64; 3],
    /// Variance of the position (m^2).
    position_variance: f64,
    /// Clock bias (s), 0 when the file has none.
    clock: f64,
    /// Variance of the clock (m^2); the one of the position when the clock is missing.
    clock_variance: f64,
}

/// Where a clock bias comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ClockSource {
    ClockFiles,
    OrbitFiles,
}

/// Orbit and clock at a time, from both kinds of files.
struct Sample {
    orbit: Orbit,
    /// Clock bias (s), 0 when there is none.
    clock: f64,
    clock_variance: f64,
    source: ClockSource,
}

/// The clock of the clock files at a time.
enum FileClock {
    Found {
        bias: f64,
        variance: f64,
    },
    /// The record next to the time has no value. RTKLIB-EX then writes a clock of 0 over
    /// the one of the orbit file.
    Zero,
    /// No value, and the clock of the orbit file stays.
    NotFound,
}

/// The index of the last time before `time`, within the list (0 when there is none).
/// The list has one entry or more.
fn index_before(times: &[Time], time: Time) -> usize {
    let after = times.partition_point(|&t| t - time < 0.0);
    after.min(times.len().saturating_sub(1)).saturating_sub(1)
}

/// The epochs of the run that holds `time` or ends within the extrapolation limit of it
/// (KD-PE1), cut to the epochs that the interpolation at `time` can read.
fn run(times: &[Time], time: Time) -> Option<Range<usize>> {
    let after = times.partition_point(|&t| t - time < 0.0);
    let before = after.checked_sub(1).and_then(|k| times.get(k));
    let next = times.get(after);
    let near = if before.is_some_and(|&t| time - t <= MAX_EXTRAPOLATION_S) {
        after - 1
    } else if next.is_some_and(|&t| t - time <= MAX_EXTRAPOLATION_S)
        || before
            .zip(next)
            .is_some_and(|(&a, &b)| b - a <= MAX_ORBIT_STEP_S)
    {
        after
    } else {
        return None;
    };
    let joined = |k: usize| match (times.get(k), times.get(k + 1)) {
        (Some(&a), Some(&b)) => b - a <= MAX_ORBIT_STEP_S,
        _ => false,
    };
    // A window of the polynomial reaches at most `NODES` epochs from the nearest one.
    let (mut first, mut last) = (near, near);
    while first > 0 && near - first <= NODES && joined(first - 1) {
        first -= 1;
    }
    while last - near <= NODES && joined(last) {
        last += 1;
    }
    Some(first..last + 1)
}

/// Value at 0 of the polynomial through the points (x, y), by Neville's algorithm.
fn interpolate(x: &[f64; NODES], mut y: [f64; NODES]) -> f64 {
    for j in 1..NODES {
        for i in 0..NODES - j {
            y[i] = (x[i + j] * y[i] - x[i] * y[i + 1]) / (x[i + j] - x[i]);
        }
    }
    y[0]
}

impl PreciseProducts {
    /// Orbit and clock of the orbit files. `None` when the run of epochs at `time`
    /// (KD-PE1) has fewer than 11 epochs, or one of the 11 nearest ones has no position.
    fn orbit(&self, satellite: Satellite, time: Time) -> Option<Orbit> {
        let store = &self.orbits.store;
        let range = run(store.times(), time)?;
        let times = store.times().get(range.clone())?;
        let values: &[OrbitValue] = store.values(satellite)?.get(range)?;
        if times.len() < NODES {
            return None;
        }
        let index = index_before(times, time);
        let start = index.saturating_sub(NODES / 2).min(times.len() - NODES);

        let mut t = [0.0; NODES];
        let mut p = [[0.0; NODES]; 3];
        for (j, (&epoch, value)) in times[start..]
            .iter()
            .zip(&values[start..])
            .take(NODES)
            .enumerate()
        {
            t[j] = epoch - time;
            let [x, y, z] = value.position;
            if norm(&value.position) <= 0.0 {
                return None;
            }
            // The axes of the Earth turn until the time of the node.
            let angle = OMGE * t[j];
            let sinl = math::sin(angle);
            let cosl = math::cos(angle);
            p[0][j] = cosl * x - sinl * y;
            p[1][j] = sinl * x + cosl * y;
            p[2][j] = z;
        }
        let position = p.map(|axis| interpolate(&t, axis));

        let value = values.get(index)?;
        let mut std = norm(&value.position_std.map(f64::from));
        let extrapolation = |d: f64| ORBIT_EXTRAPOLATION_M_PER_S2 * (d * d) / 2.0;
        if t[0] > 0.0 {
            std += extrapolation(t[0]);
        } else if t[NODES - 1] < 0.0 {
            std += extrapolation(t[NODES - 1]);
        }
        let position_variance = std * std;

        // Linear clock between two records, constant outside the run.
        let next = values.get(index + 1)?;
        let t0 = time - *times.get(index)?;
        let t1 = time - *times.get(index + 1)?;
        let (c0, c1) = (value.clock, next.clock);
        let near = |value: &OrbitValue| f64::from(value.clock_std) * CLIGHT;
        let clock;
        if t0 <= 0.0 {
            clock = c0;
            if clock != 0.0 {
                std = near(value) - CLOCK_EXTRAPOLATION_M_PER_S * t0;
            }
        } else if t1 >= 0.0 {
            clock = c1;
            if clock != 0.0 {
                std = near(next) + CLOCK_EXTRAPOLATION_M_PER_S * t1;
            }
        } else if c0 != 0.0 && c1 != 0.0 {
            clock = (c1 * t0 - c0 * t1) / (t0 - t1);
            let (nearest, distance) = if t0 < -t1 { (value, t0) } else { (next, t1) };
            std = near(nearest) + CLOCK_EXTRAPOLATION_M_PER_S * distance.abs();
        } else {
            clock = 0.0;
        }
        Some(Orbit {
            position,
            position_variance,
            clock,
            clock_variance: std * std,
        })
    }

    /// The clock of the clock files at a time.
    fn file_clock(&self, satellite: Satellite, time: Time) -> FileClock {
        let store = &self.clocks.store;
        let times = store.times();
        let (Some(&first), Some(&last)) = (times.first(), times.last()) else {
            return FileClock::NotFound;
        };
        if times.len() < 2
            || time - first < -MAX_EXTRAPOLATION_S
            || time - last > MAX_EXTRAPOLATION_S
        {
            return FileClock::NotFound;
        }
        let index = index_before(times, time);
        let values = store.values(satellite).unwrap_or_default();
        let value = |k: usize| values.get(k).copied().unwrap_or_default();
        let (value0, value1): (ClockValue, ClockValue) = (value(index), value(index + 1));
        let (Some(&at0), Some(&at1)) = (times.get(index), times.get(index + 1)) else {
            return FileClock::NotFound;
        };
        let (t0, t1) = (time - at0, time - at1);
        let (c0, c1) = (value0.bias, value1.bias);
        let near = |value: ClockValue| f64::from(value.std) * CLIGHT;
        let (bias, std) = if t0 <= 0.0 {
            if c0 == 0.0 {
                return FileClock::Zero;
            }
            (c0, near(value0) - CLOCK_EXTRAPOLATION_M_PER_S * t0)
        } else if t1 >= 0.0 {
            if c1 == 0.0 {
                return FileClock::Zero;
            }
            (c1, near(value1) + CLOCK_EXTRAPOLATION_M_PER_S * t1)
        } else if c0 != 0.0 && c1 != 0.0 {
            let bias = (c1 * t0 - c0 * t1) / (t0 - t1);
            let (nearest, distance) = if t0 < -t1 { (value0, t0) } else { (value1, t1) };
            (
                bias,
                near(nearest) + CLOCK_EXTRAPOLATION_M_PER_S * distance.abs(),
            )
        } else {
            return FileClock::NotFound;
        };
        FileClock::Found {
            bias,
            variance: std * std,
        }
    }

    /// Orbit at a time with the clock that goes with it: the one of the clock files,
    /// else the one of the orbit files.
    fn sample(&self, satellite: Satellite, time: Time) -> Option<Sample> {
        let orbit = self.orbit(satellite, time)?;
        let (clock, clock_variance, source) = match self.file_clock(satellite, time) {
            FileClock::Found { bias, variance } => (bias, variance, ClockSource::ClockFiles),
            FileClock::Zero => (0.0, orbit.clock_variance, ClockSource::ClockFiles),
            FileClock::NotFound => (orbit.clock, orbit.clock_variance, ClockSource::OrbitFiles),
        };
        Some(Sample {
            orbit,
            clock,
            clock_variance,
            source,
        })
    }

    /// Change per second of the clock between the two records around `time`; 0 when one
    /// of them has no clock.
    fn clock_slope(&self, source: ClockSource, satellite: Satellite, time: Time) -> Option<f64> {
        let (times, pair) = match source {
            ClockSource::ClockFiles => {
                let times = self.clocks.store.times();
                let index = index_before(times, time);
                let values = self.clocks.store.values(satellite)?;
                let pair = [values.get(index)?.bias, values.get(index + 1)?.bias];
                (times.get(index..index + 2)?, pair)
            }
            ClockSource::OrbitFiles => {
                let store = &self.orbits.store;
                let range = run(store.times(), time)?;
                let times = store.times().get(range.clone())?;
                let index = index_before(times, time);
                let values = store.values(satellite)?.get(range)?;
                let pair = [values.get(index)?.clock, values.get(index + 1)?.clock];
                (times.get(index..index + 2)?, pair)
            }
        };
        let &[from, to] = times else {
            return None;
        };
        let [c0, c1] = pair;
        Some(if c0 != 0.0 && c1 != 0.0 {
            (c1 - c0) / (to - from)
        } else {
            0.0
        })
    }

    /// Position, velocity and clock of a satellite at `time` (GPS time). With `antenna`
    /// the position is the one of its antenna phase center, else of the centre of mass.
    ///
    /// The position is a polynomial through the 11 epochs around the time (KD-PE1 of
    /// [`crate::precise`]). The clock comes from the clock files, else from the orbit
    /// files; see [`clock`](Self::clock). The drift is the difference of the clock biases
    /// at the time and 1 ms later, divided by 1 ms (KD-PE2).
    ///
    /// Gives `None` when the orbit of the satellite is not known at the time or 1 ms
    /// later: the time is more than 900 s outside the records, the run of epochs is
    /// shorter than 11, or one of the 11 epochs has no position. Gives `None` also when
    /// the offset of `antenna` is not finite (known difference D20).
    pub fn state(
        &self,
        satellite: Satellite,
        time: Time,
        antenna: Option<&SatelliteAntenna>,
    ) -> Option<PreciseState> {
        let now = self.sample(satellite, time)?;
        let later = self.sample(satellite, time + RATE_STEP_S)?;
        let center = now.orbit.position;
        let offset = antenna.map_or([0.0; 3], |antenna| {
            let center = EcefPosition::from_raw(center);
            antenna.offset(satellite, time, center).into_array()
        });
        if !offset.iter().all(|v| v.is_finite()) {
            return None;
        }
        let position = [0, 1, 2].map(|i| center[i] + offset[i]);
        let velocity = [0, 1, 2].map(|i| (later.orbit.position[i] - center[i]) / RATE_STEP_S);
        let clock = (now.clock != 0.0).then(|| {
            let [x, y, z] = position;
            let [vx, vy, vz] = velocity;
            let bias = now.clock - 2.0 * (x * vx + y * vy + z * vz) / CLIGHT / CLIGHT;
            // KD-PE2: a later clock of another source, or none, gives no difference.
            let drift = if later.clock != 0.0 && later.source == now.source {
                (later.clock - now.clock) / RATE_STEP_S
            } else {
                self.clock_slope(now.source, satellite, time).unwrap_or(0.0)
            };
            (bias, drift)
        });
        Some(PreciseState {
            position: EcefPosition::from_raw(position),
            velocity,
            clock,
            variance: now.orbit.position_variance + now.clock_variance,
        })
    }

    /// Clock bias (s) of a satellite at a time and its variance (m^2): from the clock
    /// files, else from the orbit files. The bias has no relativity term and no group
    /// delay.
    ///
    /// A clock of the clock files is linear between two records and constant up to 900 s
    /// outside them, with no test of gaps inside. The one of an orbit file needs the
    /// orbit of the satellite at the time, as [`state`](Self::state) does.
    ///
    /// On an epoch of the clock files, and outside them, a satellite whose record there
    /// has no clock gets the one of the orbit file here, but no clock in
    /// [`state`](Self::state), as in RTKLIB-EX.
    pub fn clock(&self, satellite: Satellite, time: Time) -> Option<(f64, f64)> {
        match self.file_clock(satellite, time) {
            FileClock::Found { bias, variance } => Some((bias, variance)),
            FileClock::Zero | FileClock::NotFound => self
                .orbit(satellite, time)
                .filter(|orbit| orbit.clock != 0.0)
                .map(|orbit| (orbit.clock, orbit.clock_variance)),
        }
    }
}
