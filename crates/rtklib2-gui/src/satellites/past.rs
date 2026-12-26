//! The satellites that a live receiver saw during the last day: one list each 10
//! seconds, so that the view Map can show those of a moment. Between two lists only
//! the time of the newest message is kept, so that a loss of data is known.
//!
//! Privacy rule. The satellites and their angles give away roughly where the receiver
//! is: nothing here prints or logs them, and no type here has a `Debug` text of them.

use std::collections::VecDeque;

use rtklib2_core::time::Time;
use rtklib2_formats::ubx::nav_sat::NavSat;

use super::{Entry, entries};
use crate::cursor::same_time_s;

#[cfg(test)]
mod tests;

/// The time between the first messages of two lists (s).
const LIST_STEP_S: f64 = 10.0;

/// How long a list is kept before the newest one (s): one day.
pub(crate) const PAST_MAX_S: f64 = 86_400.0;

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
}
