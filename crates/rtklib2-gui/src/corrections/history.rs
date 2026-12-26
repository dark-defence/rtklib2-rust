//! The history of one caster connection, for the two plots: the bytes of each second
//! and the arrival times of the messages.
//!
//! It reads no clock: every time is handed in.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use crate::history::HISTORY_WINDOW;
use crate::message::{RATE_WINDOW, STALE_LIMIT, is_stale};

/// Most message numbers with a row of their own in the timeline, the first ones that
/// come; the others are only counted (start value, `untested`). A message number has
/// 12 bits, so a caster can send 4096 of them.
pub(crate) const TIMELINE_ROWS: usize = 16;

/// Arrivals of one message number that are closer than this are one mark of the
/// timeline.
const ARRIVAL_STEP: Duration = Duration::from_millis(100);

/// The bytes and message arrivals of one connection.
#[allow(dead_code, reason = "used by the plots of the caster")]
pub(crate) struct StreamHistory {
    /// The time of the connect: seconds and steps count from here.
    start: Instant,
    /// The end of the connection: the plots stand still from here.
    stopped: Option<Instant>,
    /// Whole second since the connect and its bytes, for the seconds that had data,
    /// oldest first.
    seconds: VecDeque<(u64, u64)>,
    /// The steps of [`ARRIVAL_STEP`] since the connect that had a message, oldest
    /// first, for each message number with a row.
    rows: BTreeMap<u16, VecDeque<u64>>,
    /// The message numbers with no row.
    others: BTreeSet<u16>,
    last_data: Option<Instant>,
}

#[allow(dead_code, reason = "used by the plots of the caster")]
impl StreamHistory {
    /// An empty history of a connection that was made at `start`.
    pub(crate) fn new(start: Instant) -> StreamHistory {
        StreamHistory {
            start,
            stopped: None,
            seconds: VecDeque::new(),
            rows: BTreeMap::new(),
            others: BTreeSet::new(),
            last_data: None,
        }
    }

    /// Time from the connect to `at`; nothing moves after the end.
    fn since_start(&self, at: Instant) -> Duration {
        self.stopped
            .map_or(at, |stopped| at.min(stopped))
            .saturating_duration_since(self.start)
    }

    /// The connection ended at `at`.
    pub(crate) fn stop(&mut self, at: Instant) {
        self.stopped = Some(at);
    }

    /// Takes a read of `bytes` bytes that arrived at `at`, not before the last one.
    pub(crate) fn add_bytes(&mut self, at: Instant, bytes: usize) {
        let second = self.since_start(at).as_secs();
        self.last_data = Some(at);
        match self.seconds.back_mut() {
            Some((last, sum)) if *last == second => *sum += bytes as u64,
            _ => self.seconds.push_back((second, bytes as u64)),
        }
        // The first point of the longest plot still needs a whole rate window.
        let kept = (HISTORY_WINDOW + RATE_WINDOW).as_secs();
        while self
            .seconds
            .front()
            .is_some_and(|&(first, _)| first + kept < second)
        {
            self.seconds.pop_front();
        }
    }

    /// Takes a message of `number` that arrived at `at`, not before the last one.
    pub(crate) fn add_message(&mut self, at: Instant, number: u16) {
        let step = (self.since_start(at).as_millis() / ARRIVAL_STEP.as_millis()) as u64;
        if !self.rows.contains_key(&number) && self.rows.len() >= TIMELINE_ROWS {
            self.others.insert(number);
            return;
        }
        let row = self.rows.entry(number).or_default();
        if row.back() != Some(&step) {
            row.push_back(step);
        }
        let kept = (HISTORY_WINDOW.as_millis() / ARRIVAL_STEP.as_millis()) as u64;
        for row in self.rows.values_mut() {
            while row.front().is_some_and(|&first| first + kept < step) {
                row.pop_front();
            }
        }
    }

    /// True when the last data is older than [`STALE_LIMIT`] at `now`, or none came.
    pub(crate) fn is_stale(&self, now: Instant) -> bool {
        self.last_data
            .is_none_or(|at| is_stale(at, now, STALE_LIMIT))
    }

    /// The data rate over the last `range`: one point for each whole second since the
    /// connect, as `[time, bytes per second]`. The time is in seconds before `now` (not
    /// above 0), and the rate is that of the [`RATE_WINDOW`] that ends there.
    pub(crate) fn rate(&self, now: Instant, range: Duration) -> Vec<[f64; 2]> {
        let elapsed = self.since_start(now);
        let window = RATE_WINDOW.as_secs();
        let first = elapsed.saturating_sub(range).as_secs_f64().ceil() as u64;
        (first.max(1)..=elapsed.as_secs())
            .map(|end| {
                let from = end.saturating_sub(window);
                let start = self.seconds.partition_point(|&(second, _)| second < from);
                let bytes: u64 = self
                    .seconds
                    .iter()
                    .skip(start)
                    .take_while(|&&(second, _)| second < end)
                    .map(|&(_, bytes)| bytes)
                    .sum();
                [
                    end as f64 - elapsed.as_secs_f64(),
                    bytes as f64 / RATE_WINDOW.as_secs_f64(),
                ]
            })
            .collect()
    }

    /// The rows of the timeline over the last `range`, by message number: each number
    /// with the times of its arrivals, in seconds before `now` (not above 0).
    pub(crate) fn arrivals(&self, now: Instant, range: Duration) -> Vec<(u16, Vec<f64>)> {
        let elapsed = self.since_start(now);
        let first = elapsed.saturating_sub(range);
        self.rows
            .iter()
            .map(|(&number, steps)| {
                let times = steps
                    .iter()
                    .map(|&step| ARRIVAL_STEP.as_secs_f64() * step as f64)
                    .filter(|&time| time >= first.as_secs_f64())
                    .map(|time| time - elapsed.as_secs_f64())
                    .collect();
                (number, times)
            })
            .collect()
    }

    /// How many message numbers have no row.
    pub(crate) fn numbers_without_row(&self) -> usize {
        self.others.len()
    }
}
