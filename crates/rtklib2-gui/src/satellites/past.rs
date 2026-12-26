//! The satellites that a live receiver saw during the last day: one list each 10
//! seconds, so that the view Map can show those of a moment. Between two lists only
//! the time of the newest message is kept, so that a loss of data is known.
//!
//! Privacy rule. The satellites and their angles give away roughly where the receiver
//! is: nothing here prints or logs them, and no type here has a `Debug` text of them.

use std::collections::VecDeque;
use std::time::Instant;

use rtklib2_core::time::Time;
use rtklib2_formats::ubx::nav_sat::NavSat;

use super::{Entry, entries};
use crate::cursor::same_time_s;
use crate::message::{Latest, STALE_LIMIT};

#[cfg(test)]
mod tests;

/// The time between the first messages of two lists (s).
const LIST_STEP_S: f64 = 10.0;

/// How long a list is kept before the newest one (s): one day.
pub(crate) const PAST_MAX_S: f64 = 86_400.0;

/// A list whose time is at most this long after a moment is that of the moment (s): the
/// times of the measurements and of the messages of one epoch differ by the clock error
/// of the receiver (start value, `untested`).
const SAME_EPOCH_S: f64 = 0.01;

/// The satellites of one message, and how long messages followed.
#[derive(Clone)]
struct List {
    /// The time of the message of the list.
    time: Time,
    /// The time of the newest message before the next list.
    last: Time,
    entries: Box<[Entry]>,
}

/// The lists of one connection, in rising order of their times.
#[derive(Clone)]
pub(crate) struct Past {
    lists: VecDeque<List>,
    /// A recording keeps no list: it reads its moments again.
    keeps: bool,
}

impl Past {
    pub(crate) fn new() -> Past {
        Past {
            lists: VecDeque::new(),
            keeps: true,
        }
    }

    /// One that keeps nothing.
    pub(crate) fn none() -> Past {
        Past {
            keeps: false,
            ..Past::new()
        }
    }

    /// One with no list, which keeps or not as this one.
    pub(crate) fn emptied(&self) -> Past {
        Past {
            keeps: self.keeps,
            ..Past::new()
        }
    }

    /// How many lists there are.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.lists.len()
    }

    /// Takes the satellites of a message of the time `time`. After a step back of the
    /// time the lists from there on go.
    pub(crate) fn add(&mut self, time: Time, sat: &NavSat) {
        if !self.keeps {
            return;
        }
        if self.lists.back().is_some_and(|list| time - list.last < 0.0) {
            while self
                .lists
                .back()
                .is_some_and(|list| list.time - time >= 0.0)
            {
                self.lists.pop_back();
            }
            if let Some(list) = self.lists.back_mut()
                && list.last - time > 0.0
            {
                list.last = time;
            }
        }
        let step = LIST_STEP_S - same_time_s();
        match self.lists.back_mut() {
            Some(list) if time - list.time < step => list.last = time,
            _ => self.lists.push_back(List {
                time,
                last: time,
                entries: entries(sat).into_boxed_slice(),
            }),
        }
        while self
            .lists
            .front()
            .is_some_and(|list| time - list.time > PAST_MAX_S)
        {
            self.lists.pop_front();
        }
    }

    /// The list of the moment `at`: the last one whose time is not after it.
    fn list(&self, at: Time) -> Option<&List> {
        let after = |list: &List| list.time - at <= SAME_EPOCH_S;
        let index = self.lists.partition_point(after).checked_sub(1)?;
        self.lists.get(index)
    }
}

/// The satellites that stand at the moment of a view.
pub(crate) struct SkyAt {
    pub(crate) entries: Vec<Entry>,
    /// The time of their places.
    pub(crate) time: Option<Time>,
    /// They are old: they are grey.
    pub(crate) stale: bool,
}

impl SkyAt {
    /// Without a moment, and for a `recording`, whose model holds the newest message of
    /// its moment: the satellites of `sat`, with places that stand still when
    /// [`STALE_LIMIT`] passed. For a live receiver at `moment`: its list of then, with
    /// places of the moment, but at most that long after its last message. `None` for no
    /// message and before the first list.
    pub(crate) fn of(
        past: &Past,
        satellites: &super::Satellites,
        sat: Option<&Latest<NavSat>>,
        moment: Option<Time>,
        recording: bool,
        now: Instant,
    ) -> Option<SkyAt> {
        let Some(at) = moment.filter(|_| !recording) else {
            let sat = sat?;
            return Some(SkyAt {
                entries: entries(&sat.value),
                time: satellites.time_until(now, sat.at + STALE_LIMIT),
                stale: sat.is_stale(now),
            });
        };
        let list = past.list(at)?;
        let limit = STALE_LIMIT.as_secs_f64();
        let stale = at - list.last > limit;
        let time = if stale { list.last + limit } else { at };
        Some(SkyAt {
            entries: list.entries.to_vec(),
            time: Some(time),
            stale,
        })
    }
}
