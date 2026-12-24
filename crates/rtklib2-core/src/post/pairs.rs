// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The base epoch of each rover epoch of a pass (the rules are in the documentation of
//! [`crate::post`]).

use crate::obs::ObsEpoch;
use crate::time::Time;

/// Tolerance of a time difference (s), RTKLIB-EX value. The slip detection of the RTK engine
/// has the same value.
pub(super) const DTTOL: f64 = 0.025;

/// The search for the base epoch of each rover epoch. It keeps its place in the base list
/// from call to call. The place counts from the first base epoch of the pass: in a backward
/// pass from the end of the list.
pub(super) struct Pairing<'a> {
    base: &'a [ObsEpoch],
    interpolate: bool,
    backward: bool,
    place: usize,
}

impl<'a> Pairing<'a> {
    pub(super) fn new(base: &'a [ObsEpoch], interpolate: bool, backward: bool) -> Pairing<'a> {
        Pairing {
            base,
            interpolate,
            backward,
            place: 0,
        }
    }

    fn at(&self, place: usize) -> Option<&'a ObsEpoch> {
        let index = if self.backward {
            self.base.len().checked_sub(place.checked_add(1)?)?
        } else {
            place
        };
        self.base.get(index)
    }

    /// The base epoch for the rover epoch at `time`, the next one of the pass. `None` when
    /// there is no base epoch, or, with interpolation, none is left.
    pub(super) fn next_base(&mut self, time: Time) -> Option<&'a ObsEpoch> {
        if self.interpolate {
            // Times before the rover time are negative in the direction of the pass.
            let sign = if self.backward { -1.0 } else { 1.0 };
            while self
                .at(self.place)
                .is_some_and(|epoch| sign * (epoch.time - time) <= -DTTOL)
            {
                self.place += 1;
            }
        } else if let Some(first) = self.at(self.place) {
            let mut best = (first.time - time).abs();
            let mut next = self.place + 1;
            while let Some(epoch) = self.at(next) {
                let distance = (epoch.time - time).abs();
                if distance > best {
                    break;
                }
                best = distance;
                self.place = next;
                next += 1;
            }
        }
        self.at(self.place)
    }
}
