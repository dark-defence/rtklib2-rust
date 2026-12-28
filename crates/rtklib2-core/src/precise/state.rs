// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Orbit and clock of a satellite at a time.

use super::{ClockValue, OrbitValue, PreciseProducts};
use crate::consts::{CLIGHT, OMGE};
use crate::coord::norm;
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

/// Orbit and clock of an orbit file at a time.
#[allow(
    dead_code,
    reason = "the position and its variance are read by the satellite state"
)]
pub(super) struct Orbit {
    /// Position of the centre of mass (m).
    position: [f64; 3],
    /// Variance of the position (m^2).
    position_variance: f64,
    /// Clock bias (s), 0 when the file has none.
    clock: f64,
    /// Variance of the clock (m^2); the one of the position when the clock is missing.
    clock_variance: f64,
}

/// The clock of the clock files at a time.
enum FileClock {
    Found {
        bias: f64,
        variance: f64,
    },
    /// The record next to the time has no value. RTKLIB-EX then writes a clock of 0 over
    /// the one of the orbit file.
    #[allow(dead_code, reason = "read by the satellite state")]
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

    /// Clock bias (s) of a satellite at a time and its variance (m^2): from the clock
    /// files, else from the orbit files. The bias has no relativity term and no group
    /// delay.
    ///
    /// A clock of the clock files is linear between two records and constant up to 900 s
    /// outside them, with no test of gaps inside. The one of an orbit file needs the
    /// orbit of the satellite at the time, as the satellite position does.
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
