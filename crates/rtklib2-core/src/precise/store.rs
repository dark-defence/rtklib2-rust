// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Values of satellites over a list of times.

use crate::sat::Satellite;
use crate::time::Time;
use alloc::vec::Vec;
use core::cmp::Ordering;

/// Two times that differ by less than this are one time (s).
const SAME_TIME_S: f64 = 1e-9;

/// The values of one epoch of an input, in the order of the input.
pub(super) type InputEpoch<V> = (Time, Vec<(Satellite, V)>);

/// Times in ascending order and, for each satellite, one value for each time. A satellite
/// with no record at a time has the default value there.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Store<V> {
    times: Vec<Time>,
    /// Sorted.
    satellites: Vec<Satellite>,
    /// One run over all times for each satellite, in the order of `satellites`.
    values: Vec<Vec<V>>,
}

/// Where an epoch of the merged list comes from.
#[derive(Clone, Copy)]
enum Source {
    Held(usize),
    Input(usize),
}

impl<V: Copy + Default> Store<V> {
    pub(super) fn times(&self) -> &[Time] {
        &self.times
    }

    /// Adds epochs. Epochs of one time become one epoch: the held one first, then those
    /// of the input in their order. A value of a later one takes the place of the
    /// earlier value only when `replaces` says so.
    pub(super) fn add(&mut self, mut epochs: Vec<InputEpoch<V>>, replaces: impl Fn(&V) -> bool) {
        epochs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));

        let mut satellites = self.satellites.clone();
        satellites.extend(epochs.iter().flat_map(|(_, v)| v.iter().map(|&(s, _)| s)));
        satellites.sort_unstable();
        satellites.dedup();

        let mut order = Vec::with_capacity(self.times.len() + epochs.len());
        let (mut held, mut input) = (0, 0);
        loop {
            let next_held = self.times.get(held);
            let next_input = epochs.get(input).map(|(time, _)| time);
            match (next_held, next_input) {
                (Some(&a), Some(&b)) if a - b < SAME_TIME_S => {
                    order.push((a, Source::Held(held)));
                    held += 1;
                }
                (_, Some(&b)) => {
                    order.push((b, Source::Input(input)));
                    input += 1;
                }
                (Some(&a), None) => {
                    order.push((a, Source::Held(held)));
                    held += 1;
                }
                (None, None) => break,
            }
        }

        let mut times: Vec<Time> = Vec::with_capacity(order.len());
        let mut values: Vec<Vec<V>> = satellites
            .iter()
            .map(|_| Vec::with_capacity(order.len()))
            .collect();
        for (time, source) in order {
            let first = times
                .last()
                .is_none_or(|&last| (time - last).abs() >= SAME_TIME_S);
            if first {
                times.push(time);
                values.iter_mut().for_each(|run| run.push(V::default()));
            }
            let mut put = |satellite: Satellite, value: V| {
                if (first || replaces(&value))
                    && let Ok(column) = satellites.binary_search(&satellite)
                    && let Some(last) = values.get_mut(column).and_then(|run| run.last_mut())
                {
                    *last = value;
                }
            };
            match source {
                Source::Held(k) => {
                    for (&satellite, run) in self.satellites.iter().zip(&self.values) {
                        if let Some(&value) = run.get(k) {
                            put(satellite, value);
                        }
                    }
                }
                Source::Input(k) => {
                    for &(satellite, value) in epochs.get(k).map_or(&[][..], |(_, v)| v) {
                        put(satellite, value);
                    }
                }
            }
        }
        self.times = times;
        self.satellites = satellites;
        self.values = values;
    }

    /// Gives the times and the values of each satellite to `change`.
    pub(super) fn for_each_run(&mut self, mut change: impl FnMut(&[Time], &mut [V])) {
        for run in &mut self.values {
            change(&self.times, run);
        }
    }

    /// The values of a satellite, one for each time. `None` for a satellite that no
    /// epoch names.
    #[cfg(test)]
    pub(super) fn values(&self, satellite: Satellite) -> Option<&[V]> {
        let column = self.satellites.binary_search(&satellite).ok()?;
        self.values.get(column).map(Vec::as_slice)
    }
}
