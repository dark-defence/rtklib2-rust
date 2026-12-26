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

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_MINUTES: Duration = Duration::from_secs(120);
    const TEN_MINUTES: Duration = Duration::from_secs(600);

    fn ms(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    /// 500 bytes and a message 1004, 0.2 s after each of the first 120 whole seconds
    /// but those of `missing`.
    fn each_second(missing: std::ops::Range<u64>) -> (Instant, StreamHistory) {
        let start = Instant::now();
        let mut history = StreamHistory::new(start);
        for second in (0..120).filter(|second| !missing.contains(second)) {
            history.add_bytes(ms(start, second * 1000 + 200), 500);
            history.add_message(ms(start, second * 1000 + 200), 1004);
        }
        (start, history)
    }

    fn lowest_after_the_ramp(points: &[[f64; 2]]) -> f64 {
        // The first 4 points have less than 5 s behind them.
        points.iter().skip(4).map(|p| p[1]).fold(f64::MAX, f64::min)
    }

    // 500 bytes each second are 500 bytes/s over 5 s. With n arrivals missing, the
    // window holds 5 - n arrivals at the lowest point, and none for n of 5 or more.
    #[test]
    fn the_rate_is_that_of_the_last_five_seconds() {
        let (start, history) = each_second(0..0);
        for range in [TWO_MINUTES, TEN_MINUTES] {
            let points = history.rate(ms(start, 120_000), range);
            assert_eq!(points.len(), 120);
            assert_eq!(points[0], [-119.0, 100.0]);
            assert_eq!(points[4], [-115.0, 500.0]);
            assert_eq!(points[119], [0.0, 500.0]);
            assert_eq!(lowest_after_the_ramp(&points), 500.0);
        }
        for (missing, lowest) in [(60..64, 100.0), (60..66, 0.0)] {
            let (start, history) = each_second(missing);
            let points = history.rate(ms(start, 120_000), TWO_MINUTES);
            assert_eq!(lowest_after_the_ramp(&points), lowest);
        }
    }

    #[test]
    fn a_range_shows_only_its_last_seconds() {
        let (start, history) = each_second(0..0);
        let points = history.rate(ms(start, 300_500), TWO_MINUTES);
        // The whole seconds 181 to 300 since the connect.
        assert_eq!(points.len(), 120);
        assert_eq!(points[0], [-119.5, 0.0]);
        assert_eq!(points[119], [-0.5, 0.0]);
        assert_eq!(history.rate(ms(start, 300_500), TEN_MINUTES).len(), 300);
        assert!(
            history.arrivals(ms(start, 300_500), TWO_MINUTES)[0]
                .1
                .is_empty()
        );
        assert_eq!(
            history.arrivals(ms(start, 300_500), TEN_MINUTES)[0].1.len(),
            120
        );
    }

    // The last data came at 119.2 s; the limit of stale data is 3 s.
    #[test]
    fn old_data_is_stale_and_the_plots_stand_after_the_end() {
        let (start, mut history) = each_second(0..0);
        assert!(!history.is_stale(ms(start, 122_200)));
        assert!(history.is_stale(ms(start, 123_200)));
        history.stop(ms(start, 121_000));
        for range in [TWO_MINUTES, TEN_MINUTES] {
            let at_end = history.rate(ms(start, 121_000), range);
            assert_eq!(history.rate(ms(start, 181_000), range), at_end);
            let at_end = history.arrivals(ms(start, 121_000), range);
            assert_eq!(history.arrivals(ms(start, 181_000), range), at_end);
        }
        assert!(history.is_stale(ms(start, 181_000)));
        assert!(StreamHistory::new(start).is_stale(start));
    }

    // Arrivals at n + 0.2 s without n = 60, seen at 120 s: the marks stand at
    // n + 0.2 - 120 s before now.
    #[test]
    fn a_missing_arrival_leaves_a_hole() {
        let (start, history) = each_second(60..61);
        let rows = history.arrivals(ms(start, 120_000), TWO_MINUTES);
        let [(1004, times)] = rows.as_slice() else {
            panic!("one row");
        };
        assert_eq!(times.len(), 119);
        let holes: Vec<usize> = (1..times.len())
            .filter(|&i| times[i] - times[i - 1] > 1.5)
            .collect();
        assert_eq!(holes, [60]);
        assert!((times[59] - (59.2 - 120.0)).abs() < 1e-9);
        assert!((times[60] - (61.2 - 120.0)).abs() < 1e-9);
    }

    // 4096 message numbers, then one of them each 0.05 s for 700 s: 600 s hold 6,001
    // steps of 0.1 s with both ends.
    #[test]
    fn the_history_stays_bounded() {
        let start = Instant::now();
        let mut history = StreamHistory::new(start);
        for number in 0..4096 {
            history.add_message(start, number);
        }
        for i in 0..=14_000u64 {
            history.add_message(ms(start, i * 50), 0);
            history.add_bytes(ms(start, i * 50), 1);
        }
        assert_eq!(history.rows.len(), TIMELINE_ROWS);
        assert_eq!(history.numbers_without_row(), 4096 - TIMELINE_ROWS);
        assert_eq!(history.rows[&0].len(), 6001);
        assert!(history.rows.values().all(|row| row.len() <= 6001));
        assert!(history.seconds.len() <= 606);
        let rows = history.arrivals(ms(start, 700_000), TEN_MINUTES);
        assert_eq!(rows.len(), TIMELINE_ROWS);
        assert_eq!(rows[0].1.len(), 6001);
    }
}
