//! The history of the live data: the samples that the dashboard plots, kept for a time
//! window. It has no drawing code, so tests drive it with fixed times. The differences
//! of the live solution stay when its method changes during a run, and a mark keeps
//! the time of the change. A start of the switch removes both.
//!
//! The history of a recording keeps the samples of the whole log, and its windows end
//! at the view time.

use rtklib2_core::coord::{Geodetic, geodetic_to_ecef};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::compare::Difference;
use crate::live_spp::Method;
use crate::message::LiveData;

/// How long a sample is kept (start value, `untested`): 10 minutes.
pub(crate) const HISTORY_WINDOW: Duration = Duration::from_secs(600);

/// The shortest period of the measurements that the receiver allows: the minimum of
/// `CFG-RATE-MEAS` is 25 ms, with `CFG-RATE-NAV` 1 (UBX-22008968 R01, 6.9.18). So at
/// most 40 navigation solutions come in each second.
pub(crate) const SHORTEST_MEASUREMENT_PERIOD: Duration = Duration::from_millis(25);

/// The most samples of one series. This is a memory bound, not a start value: the
/// window divided by the shortest measurement period. The window is inclusive (a sample
/// that is exactly the window old stays), so at the fastest rate it can hold one sample
/// more than this bound; then the bound drops the oldest one.
pub(crate) const MAX_SAMPLES: usize =
    (HISTORY_WINDOW.as_millis() / SHORTEST_MEASUREMENT_PERIOD.as_millis()) as usize;

/// The most samples of one series of a recording (start value, `untested`): more than
/// a day at 10 solutions a second.
pub(crate) const WHOLE_SAMPLES_MAX: usize = 1_000_000;

/// Which samples a series keeps.
#[derive(Clone, Copy, Debug, Default)]
enum Keep {
    /// Live data: the samples of the window before the newest one, at most
    /// [`MAX_SAMPLES`].
    #[default]
    Live,
    /// A recording: every sample, the newest ones up to this many. A window ends at
    /// the view time, because samples after it are there.
    Whole(usize),
}

/// Samples in the order of their arrival. Which of them stay says [`Keep`].
#[derive(Clone, Debug)]
struct Series<T> {
    samples: VecDeque<(Instant, T)>,
    keep: Keep,
}

impl<T> Default for Series<T> {
    fn default() -> Series<T> {
        Series {
            samples: VecDeque::new(),
            keep: Keep::Live,
        }
    }
}

impl<T> Series<T> {
    /// A series of a recording with at most `limit` samples.
    fn whole(limit: usize) -> Series<T> {
        Series {
            keep: Keep::Whole(limit),
            ..Series::default()
        }
    }

    /// Adds a sample that arrived at `at`. For live data first every sample that is
    /// older than the window at `at` leaves (a sample that is exactly the window
    /// old stays, as in `is_stale`). Then the oldest ones leave while the series is
    /// too long.
    fn push(&mut self, at: Instant, value: T) {
        self.samples.push_back((at, value));
        let limit = match self.keep {
            Keep::Live => {
                while let Some(&(first, _)) = self.samples.front() {
                    if at.saturating_duration_since(first) > HISTORY_WINDOW {
                        self.samples.pop_front();
                    } else {
                        break;
                    }
                }
                MAX_SAMPLES
            }
            Keep::Whole(limit) => limit,
        };
        while self.samples.len() > limit {
            self.samples.pop_front();
        }
    }

    /// The samples that are inside the window at `view_time`, oldest first.
    fn window(&self, view_time: Instant) -> impl Iterator<Item = &(Instant, T)> {
        let inside = move |at: Instant| view_time.saturating_duration_since(at) <= HISTORY_WINDOW;
        // A recording can hold very many samples, so its ends are searched.
        let (first, end) = match self.keep {
            Keep::Live => (0, self.samples.len()),
            Keep::Whole(_) => (
                self.samples.partition_point(|&(at, _)| !inside(at)),
                self.samples.partition_point(|&(at, _)| at <= view_time),
            ),
        };
        self.samples
            .range(first.min(end)..end)
            .filter(move |(at, _)| inside(*at))
    }
}

/// One navigation epoch from UBX-NAV-PVT.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct EpochSample {
    /// Number of satellites used (`numSV`, 3.15.13).
    pub(crate) num_sv: u8,
    /// Horizontal accuracy in m (`hAcc`); only when `gnssFixOK` is set.
    pub(crate) h_acc_m: Option<f64>,
    /// Vertical accuracy in m (`vAcc`); only when `gnssFixOK` is set.
    pub(crate) v_acc_m: Option<f64>,
    /// Position DOP (`pDOP`); only when `gnssFixOK` is set.
    pub(crate) pdop: Option<f64>,
}

/// A geodetic position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GeoPoint {
    /// Latitude in degrees.
    pub(crate) lat_deg: f64,
    /// Longitude in degrees.
    pub(crate) lon_deg: f64,
    /// Height above the ellipsoid in m.
    pub(crate) height_m: f64,
}

impl GeoPoint {
    /// The input of `rtklib2_core::coord`: latitude and longitude in radians, height in
    /// m.
    pub(crate) fn geodetic(&self) -> Geodetic {
        Geodetic::from_raw([
            self.lat_deg.to_radians(),
            self.lon_deg.to_radians(),
            self.height_m,
        ])
    }

    /// The ECEF position in m.
    pub(crate) fn ecef(&self) -> [f64; 3] {
        geodetic_to_ecef(&self.geodetic()).into_array()
    }
}

/// A change of the method of rtklib2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RunMark {
    /// When the method changed.
    pub(crate) at: Instant,
    /// The method of the samples before the mark.
    pub(crate) before: Method,
    /// The new method.
    pub(crate) now: Method,
}

/// The series of the dashboard.
#[derive(Clone, Debug, Default)]
pub(crate) struct History {
    epochs: Series<EpochSample>,
    strengths: Series<f64>,
    positions: Series<GeoPoint>,
    /// The differences of the rtklib2 solution to the receiver.
    differences: Series<Difference>,
    /// The changes of the method between the difference samples, oldest first. A mark
    /// has a sample before it, and a sample stands between two marks, so there are
    /// never more marks than samples.
    run_marks: VecDeque<RunMark>,
    /// The time of the newest change of the method. It stays when its mark goes.
    run_changed_at: Option<Instant>,
    /// The `iTOW` of the last sample of each series: a message gives one sample.
    last_epoch_itow: Option<u32>,
    last_strength_itow: Option<u32>,
    last_position_itow: Option<u32>,
    first_position: Option<GeoPoint>,
}

impl History {
    /// The history of a recording: it keeps the samples of the whole log.
    pub(crate) fn whole() -> History {
        History::with_limit(WHOLE_SAMPLES_MAX)
    }

    /// The history of a recording with at most `limit` samples in each series.
    fn with_limit(limit: usize) -> History {
        History {
            epochs: Series::whole(limit),
            strengths: Series::whole(limit),
            positions: Series::whole(limit),
            differences: Series::whole(limit),
            ..History::default()
        }
    }

    /// Takes the samples that the newest messages of `live` give. Call it after each
    /// message that `LiveData::take` kept; a second call for the same `iTOW` adds
    /// nothing. Returns the position sample that this call added.
    pub(crate) fn observe(&mut self, live: &LiveData) -> Option<GeoPoint> {
        if let Some(pvt) = &live.pvt
            && self.last_epoch_itow != Some(pvt.value.itow_ms)
        {
            self.last_epoch_itow = Some(pvt.value.itow_ms);
            // Without a valid fix the accuracy and the DOP are not values of a fix, and
            // their large values would hide the scale.
            let fix = pvt.value.gnss_fix_ok;
            self.epochs.push(
                pvt.at,
                EpochSample {
                    num_sv: pvt.value.num_sv,
                    h_acc_m: fix.then_some(pvt.value.h_acc_m),
                    v_acc_m: fix.then_some(pvt.value.v_acc_m),
                    pdop: fix.then_some(pvt.value.pdop),
                },
            );
        }
        if let Some(sig) = &live.sig
            && self.last_strength_itow != Some(sig.value.itow_ms)
        {
            self.last_strength_itow = Some(sig.value.itow_ms);
            let used: Vec<f64> = sig
                .value
                .signals
                .iter()
                .filter(|s| s.pr_used)
                .map(|s| f64::from(s.cno_dbhz))
                .collect();
            // No used signal: no sample, never a 0 value.
            if !used.is_empty() {
                self.strengths
                    .push(sig.at, used.iter().sum::<f64>() / used.len() as f64);
            }
        }
        // The join of NAV-PVT and NAV-HPPOSLLH: the same `iTOW`, so the same epoch. The
        // order of the two messages does not matter.
        if let (Some(pvt), Some(hp)) = (&live.pvt, &live.hp_pos)
            && pvt.value.itow_ms == hp.value.itow_ms
            && pvt.value.gnss_fix_ok
            && self.last_position_itow != Some(hp.value.itow_ms)
            && let Some(position) = hp.value.position
        {
            self.last_position_itow = Some(hp.value.itow_ms);
            let point = GeoPoint {
                lat_deg: position.lat_deg,
                lon_deg: position.lon_deg,
                height_m: position.height_m,
            };
            self.positions.push(pvt.at.max(hp.at), point);
            self.first_position.get_or_insert(point);
            return Some(point);
        }
        None
    }

    /// The epoch samples inside the window at `view_time`.
    pub(crate) fn epochs(
        &self,
        view_time: Instant,
    ) -> impl Iterator<Item = &(Instant, EpochSample)> {
        self.epochs.window(view_time)
    }

    /// The mean C/N0 samples inside the window at `view_time`.
    pub(crate) fn strengths(&self, view_time: Instant) -> impl Iterator<Item = &(Instant, f64)> {
        self.strengths.window(view_time)
    }

    /// The position samples inside the window at `view_time`.
    pub(crate) fn positions(
        &self,
        view_time: Instant,
    ) -> impl Iterator<Item = &(Instant, GeoPoint)> {
        self.positions.window(view_time)
    }

    /// Adds a difference sample that arrived at `at`.
    pub(crate) fn push_difference(&mut self, at: Instant, difference: Difference) {
        self.differences.push(at, difference);
        // A mark goes with the last sample before it.
        if let Some(&(first, _)) = self.differences.samples.front() {
            while self.run_marks.front().is_some_and(|mark| mark.at < first) {
                self.run_marks.pop_front();
            }
        }
    }

    /// Notes that the method changed at `at` from `before` to `now`. Without a
    /// difference sample there is nothing to separate. Without a sample since the last
    /// mark no value was computed in the state between, so that mark goes; a new one
    /// comes only when the method differs from the one before that mark.
    pub(crate) fn mark_run(&mut self, at: Instant, before: Method, now: Method) {
        let Some(&(newest, _)) = self.differences.samples.back() else {
            return;
        };
        self.run_changed_at = Some(at);
        match self.run_marks.pop_back_if(|mark| newest <= mark.at) {
            Some(empty) if empty.before == now => {}
            empty => {
                let before = empty.map_or(before, |mark| mark.before);
                self.run_marks.push_back(RunMark { at, before, now });
            }
        }
    }

    /// The marks whose last sample before them is inside the window at `view_time`,
    /// oldest first.
    pub(crate) fn run_marks(&self, view_time: Instant) -> impl Iterator<Item = &RunMark> {
        let first = self.differences.window(view_time).next().map(|s| s.0);
        let whole = matches!(self.differences.keep, Keep::Whole(_));
        self.run_marks.iter().filter(move |mark| {
            first.is_some_and(|first| first <= mark.at) && (!whole || mark.at <= view_time)
        })
    }

    /// The time of the newest change of the method: a sample at or before it belongs to
    /// an earlier run.
    pub(crate) fn run_changed_at(&self) -> Option<Instant> {
        self.run_changed_at
    }

    /// Removes the difference samples and the marks of the method: a new start of the
    /// live solution begins with an empty plot. The series of the receiver stay.
    pub(crate) fn clear_differences(&mut self) {
        self.differences.samples.clear();
        self.run_marks.clear();
        self.run_changed_at = None;
    }

    /// The difference samples inside the window at `view_time`.
    pub(crate) fn differences(
        &self,
        view_time: Instant,
    ) -> impl Iterator<Item = &(Instant, Difference)> {
        self.differences.window(view_time)
    }

    /// The first position sample after the connection. It stays when the sample leaves
    /// the window.
    pub(crate) fn first_position(&self) -> Option<GeoPoint> {
        self.first_position
    }
}

#[cfg(test)]
impl History {
    /// The values of every sample that is held, of each series, without the instants.
    pub(crate) fn every_sample(&self) -> String {
        fn values<T: std::fmt::Debug>(series: &Series<T>) -> Vec<&T> {
            series.samples.iter().map(|sample| &sample.1).collect()
        }
        format!(
            "{:?}\n{:?}\n{:?}\n{:?}",
            values(&self.epochs),
            values(&self.strengths),
            values(&self.positions),
            values(&self.differences)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Latest;
    use rtklib2_formats::ubx::Message;
    use rtklib2_formats::ubx::nav::{HpPosition, NavHpPosLlh, NavPvt, Position};
    use rtklib2_formats::ubx::nav_sat::NavSig;

    fn at(base: Instant, s: u64) -> Instant {
        base + Duration::from_secs(s)
    }

    #[test]
    fn the_series_bound_follows_the_window_and_the_shortest_period() {
        // 600 s / 25 ms (6.9.18) = 24000.
        assert_eq!(MAX_SAMPLES, 24_000);
    }

    // A sample at 0 s leaves when the sample at 601 s comes (601 s > 600 s); the one at
    // 300 s stays.
    #[test]
    fn old_samples_leave_and_the_order_stays() {
        let base = Instant::now();
        let mut series = Series::default();
        series.push(at(base, 0), 0);
        series.push(at(base, 300), 300);
        series.push(at(base, 601), 601);
        let kept: Vec<i32> = series.samples.iter().map(|s| s.1).collect();
        assert_eq!(kept, [300, 601]);
    }

    #[test]
    fn a_sample_exactly_the_window_old_stays() {
        let base = Instant::now();
        let mut series = Series::default();
        series.push(at(base, 0), 0);
        series.push(at(base, 600), 600);
        assert_eq!(series.samples.len(), 2);
        series.push(at(base, 600) + Duration::from_millis(1), 1);
        assert_eq!(
            series.samples.len(),
            2,
            "the sample at 0 s is 600.001 s old"
        );
    }

    // The memory bound: one more sample than the bound, all inside the window.
    #[test]
    fn the_series_cannot_grow_past_the_bound() {
        let base = Instant::now();
        let mut series = Series::default();
        for i in 0..=MAX_SAMPLES {
            series.push(base + Duration::from_millis(i as u64), i);
        }
        assert_eq!(series.samples.len(), MAX_SAMPLES);
        assert_eq!(series.samples.front().map(|s| s.1), Some(1));
        assert_eq!(series.samples.back().map(|s| s.1), Some(MAX_SAMPLES));
    }

    #[test]
    fn reading_leaves_out_what_is_older_than_the_window_at_the_view_time() {
        let base = Instant::now();
        let mut series = Series::default();
        series.push(at(base, 0), 0);
        series.push(at(base, 100), 100);
        let values =
            |view: u64| -> Vec<i32> { series.window(at(base, view)).map(|s| s.1).collect() };
        assert_eq!(values(600), [0, 100]);
        assert_eq!(values(601), [100]);
        assert_eq!(values(700), [100]);
        assert_eq!(values(701), Vec::<i32>::new());
    }

    // Source of the sizes: UBX-22008968 R01, 3.15.13 (NAV-PVT 92 bytes), 3.15.7
    // (NAV-HPPOSLLH 36 bytes), 3.15.18 (NAV-SIG 8 bytes and 16 bytes for each signal).
    fn pvt(itow: u32, fix_ok: bool, num_sv: u8, lat: f64) -> NavPvt {
        let mut pvt = NavPvt::from_payload(&[0u8; 92]).unwrap();
        pvt.itow_ms = itow;
        pvt.gnss_fix_ok = fix_ok;
        pvt.num_sv = num_sv;
        pvt.h_acc_m = 1.5;
        pvt.v_acc_m = 2.5;
        pvt.pdop = 1.25;
        pvt.position = Some(Position {
            lon_deg: 8.0,
            lat_deg: lat,
            height_m: 100.0,
            hmsl_m: 50.0,
        });
        pvt
    }

    fn hp(itow: u32, position: Option<HpPosition>) -> NavHpPosLlh {
        let mut hp = NavHpPosLlh::from_payload(&[0u8; 36]).unwrap();
        hp.itow_ms = itow;
        hp.position = position;
        hp
    }

    fn hp_position(lat: f64) -> HpPosition {
        HpPosition {
            lon_deg: 8.5,
            lat_deg: lat,
            height_m: 120.0,
            hmsl_m: 70.0,
        }
    }

    /// A NAV-SIG with one signal for each entry: (`cno`, `prUsed`, `crUsed`).
    fn sig(itow: u32, signals: &[(u8, bool, bool)]) -> NavSig {
        let mut payload = vec![0u8; 8 + 16 * signals.len()];
        payload[5] = signals.len() as u8; // numSigs
        let mut sig = NavSig::from_payload(&payload).unwrap();
        sig.itow_ms = itow;
        for (info, &(cno, pr, cr)) in sig.signals.iter_mut().zip(signals) {
            info.cno_dbhz = cno;
            info.pr_used = pr;
            info.cr_used = cr;
        }
        sig
    }

    fn live_with(
        pvt: Option<(NavPvt, Instant)>,
        hp: Option<(NavHpPosLlh, Instant)>,
        sig: Option<(NavSig, Instant)>,
    ) -> LiveData {
        LiveData {
            pvt: pvt.map(|(value, at)| Latest { value, at }),
            hp_pos: hp.map(|(value, at)| Latest { value, at }),
            sig: sig.map(|(value, at)| Latest { value, at }),
            ..LiveData::default()
        }
    }

    fn epoch_values(history: &History, view: Instant) -> Vec<EpochSample> {
        history.epochs(view).map(|s| s.1).collect()
    }

    #[test]
    fn one_message_gives_one_epoch_sample() {
        let base = Instant::now();
        let live = live_with(Some((pvt(1000, true, 12, 47.0), base)), None, None);
        let mut history = History::default();
        history.observe(&live);
        history.observe(&live);
        assert_eq!(
            epoch_values(&history, base),
            [EpochSample {
                num_sv: 12,
                h_acc_m: Some(1.5),
                v_acc_m: Some(2.5),
                pdop: Some(1.25),
            }]
        );
    }

    #[test]
    fn without_a_fix_only_the_satellite_count_is_a_value() {
        let base = Instant::now();
        let live = live_with(Some((pvt(1000, false, 7, 47.0), base)), None, None);
        let mut history = History::default();
        history.observe(&live);
        assert_eq!(
            epoch_values(&history, base),
            [EpochSample {
                num_sv: 7,
                h_acc_m: None,
                v_acc_m: None,
                pdop: None,
            }]
        );
    }

    // C/N0 40 (used), 30 (not used), 44 (used): mean (40 + 44) / 2 = 42.
    #[test]
    fn the_mean_strength_counts_only_signals_with_pr_used() {
        let base = Instant::now();
        let signals = [(40, true, false), (30, false, false), (44, true, true)];
        let live = live_with(None, None, Some((sig(5, &signals), base)));
        let mut history = History::default();
        history.observe(&live);
        history.observe(&live);
        let got: Vec<f64> = history.strengths(base).map(|s| s.1).collect();
        assert_eq!(got, [42.0]);
    }

    #[test]
    fn a_signal_with_only_cr_used_does_not_count() {
        let base = Instant::now();
        let signals = [(40, true, false), (50, false, true)];
        let live = live_with(None, None, Some((sig(5, &signals), base)));
        let mut history = History::default();
        history.observe(&live);
        let got: Vec<f64> = history.strengths(base).map(|s| s.1).collect();
        assert_eq!(got, [40.0]);
    }

    #[test]
    fn no_used_signal_gives_no_sample() {
        let base = Instant::now();
        let signals = [(40, false, false), (50, false, true)];
        let live = live_with(None, None, Some((sig(5, &signals), base)));
        let mut history = History::default();
        history.observe(&live);
        assert_eq!(history.strengths(base).count(), 0);
        let empty = live_with(None, None, Some((sig(6, &[]), base)));
        history.observe(&empty);
        assert_eq!(history.strengths(base).count(), 0);
    }

    fn positions_of(history: &History, view: Instant) -> Vec<(Instant, GeoPoint)> {
        history.positions(view).copied().collect()
    }

    // The sample takes the position of NAV-HPPOSLLH (latitude 47.25), not the one of
    // NAV-PVT (47.0); its time is the later arrival. The order of the messages does not
    // matter.
    #[test]
    fn the_position_joins_pvt_and_hp_pos_in_either_order() {
        let base = Instant::now();
        let (early, late) = (at(base, 10), at(base, 11));
        let expected = vec![(
            late,
            GeoPoint {
                lat_deg: 47.25,
                lon_deg: 8.5,
                height_m: 120.0,
            },
        )];
        let mut pvt_first = History::default();
        let added = pvt_first.observe(&live_with(Some((pvt(7, true, 9, 47.0), early)), None, None));
        assert_eq!(added, None);
        assert!(positions_of(&pvt_first, late).is_empty());
        let both = live_with(
            Some((pvt(7, true, 9, 47.0), early)),
            Some((hp(7, Some(hp_position(47.25))), late)),
            None,
        );
        assert_eq!(pvt_first.observe(&both), Some(expected[0].1));
        assert_eq!(pvt_first.observe(&both), None, "the same iTOW again");
        assert_eq!(positions_of(&pvt_first, late), expected);
        let mut hp_first = History::default();
        let added = hp_first.observe(&live_with(
            None,
            Some((hp(7, Some(hp_position(47.25))), early)),
            None,
        ));
        assert_eq!(added, None);
        let added = hp_first.observe(&live_with(
            Some((pvt(7, true, 9, 47.0), late)),
            Some((hp(7, Some(hp_position(47.25))), early)),
            None,
        ));
        assert_eq!(added, Some(expected[0].1));
        assert_eq!(positions_of(&hp_first, late), expected);
    }

    #[test]
    fn no_position_sample_for_another_itow_no_fix_or_an_invalid_position() {
        let base = Instant::now();
        let cases = [
            (pvt(7, true, 9, 47.0), hp(8, Some(hp_position(47.25)))),
            (pvt(7, false, 9, 47.0), hp(7, Some(hp_position(47.25)))),
            (pvt(7, true, 9, 47.0), hp(7, None)),
        ];
        for (pvt, hp) in cases {
            let mut history = History::default();
            let added = history.observe(&live_with(Some((pvt, base)), Some((hp, base)), None));
            assert_eq!(added, None);
            assert_eq!(history.positions(base).count(), 0);
            assert_eq!(history.first_position(), None);
        }
    }

    #[test]
    fn the_first_position_stays_after_it_leaves_the_window() {
        let base = Instant::now();
        let mut history = History::default();
        for (i, (itow, lat)) in [(1u32, 47.0), (2, 47.5)].into_iter().enumerate() {
            let t = at(base, 700 * i as u64);
            history.observe(&live_with(
                Some((pvt(itow, true, 9, 0.0), t)),
                Some((hp(itow, Some(hp_position(lat))), t)),
                None,
            ));
        }
        let view = at(base, 700);
        let lats: Vec<f64> = history.positions(view).map(|s| s.1.lat_deg).collect();
        assert_eq!(lats, [47.5], "the first sample is older than the window");
        assert_eq!(history.first_position().map(|p| p.lat_deg), Some(47.0));
    }

    #[test]
    fn difference_samples_follow_the_window() {
        let base = Instant::now();
        let mut history = History::default();
        let zero = Difference {
            east: 0.0,
            north: 1.0,
            up: 0.0,
        };
        history.push_difference(at(base, 0), zero);
        history.push_difference(at(base, 601), zero);
        assert_eq!(history.differences(at(base, 601)).count(), 1);
    }

    /// Adds a zero difference at each of these seconds.
    fn samples(history: &mut History, base: Instant, seconds: &[u64]) {
        let zero = Difference {
            east: 0.0,
            north: 0.0,
            up: 0.0,
        };
        for &s in seconds {
            history.push_difference(at(base, s), zero);
        }
    }

    /// The method of the single point solution with the weight `on`.
    fn single(on: bool) -> Method {
        Method::Single { weighted: on }
    }

    /// Marks that the weight is now `on`.
    fn weight(history: &mut History, at: Instant, on: bool) {
        history.mark_run(at, single(!on), single(on));
    }

    /// The times and new states of the marks of the weight.
    fn marks(history: &History, view: Instant) -> Vec<(Instant, bool)> {
        history
            .run_marks(view)
            .map(|mark| (mark.at, mark.now == single(true)))
            .collect()
    }

    #[test]
    fn a_change_of_the_weight_keeps_the_samples_and_leaves_a_mark() {
        let base = Instant::now();
        let mut history = History::default();
        samples(&mut history, base, &[0, 1]);
        weight(&mut history, at(base, 2), false);
        samples(&mut history, base, &[3]);
        weight(&mut history, at(base, 4), true);
        samples(&mut history, base, &[5]);
        let view = at(base, 5);
        assert_eq!(history.differences(view).count(), 4);
        let expected = [(at(base, 2), false), (at(base, 4), true)];
        assert_eq!(marks(&history, view), expected);
        assert_eq!(history.run_changed_at(), Some(at(base, 4)));
    }

    #[test]
    fn two_marks_with_no_sample_between_cancel_each_other() {
        let base = Instant::now();
        let mut history = History::default();
        samples(&mut history, base, &[0]);
        weight(&mut history, at(base, 1), false);
        weight(&mut history, at(base, 2), true);
        assert_eq!(marks(&history, at(base, 2)), []);
        // The values of the run that now starts are not there yet.
        assert_eq!(history.run_changed_at(), Some(at(base, 2)));
        samples(&mut history, base, &[3]);
        weight(&mut history, at(base, 4), false);
        assert_eq!(marks(&history, at(base, 4)), [(at(base, 4), false)]);
    }

    #[test]
    fn a_method_that_gave_no_sample_leaves_no_mark_of_its_own() {
        let base = Instant::now();
        let mut history = History::default();
        samples(&mut history, base, &[0]);
        history.mark_run(at(base, 1), single(true), single(false));
        history.mark_run(at(base, 2), single(false), Method::Rtk);
        let mark = |at, before, now| RunMark { at, before, now };
        let seen: Vec<RunMark> = history.run_marks(at(base, 2)).copied().collect();
        assert_eq!(seen, [mark(at(base, 2), single(true), Method::Rtk)]);
        history.mark_run(at(base, 3), Method::Rtk, single(true));
        assert_eq!(history.run_marks(at(base, 3)).count(), 0);
        assert_eq!(history.run_changed_at(), Some(at(base, 3)));
    }

    #[test]
    fn a_change_without_a_sample_leaves_no_mark() {
        let base = Instant::now();
        let mut history = History::default();
        weight(&mut history, at(base, 1), false);
        samples(&mut history, base, &[2]);
        assert_eq!(marks(&history, at(base, 2)), []);
        assert_eq!(history.run_changed_at(), None);
    }

    // The sample of 0 s is 601 s old at 601 s: it leaves, and the mark of 1 s with it.
    #[test]
    fn a_mark_goes_with_the_last_sample_before_it() {
        let base = Instant::now();
        let mut history = History::default();
        samples(&mut history, base, &[0]);
        weight(&mut history, at(base, 1), false);
        samples(&mut history, base, &[2]);
        assert_eq!(marks(&history, at(base, 600)).len(), 1);
        assert_eq!(marks(&history, at(base, 601)), [], "no sample before it");
        samples(&mut history, base, &[601]);
        assert_eq!(history.differences(at(base, 601)).count(), 2);
        assert_eq!(marks(&history, at(base, 601)), []);
        assert!(history.run_marks.is_empty());
    }

    #[test]
    fn clear_differences_removes_the_samples_and_the_marks() {
        let base = Instant::now();
        let mut history = History::default();
        samples(&mut history, base, &[0]);
        weight(&mut history, at(base, 1), false);
        history.clear_differences();
        assert_eq!(history.differences(at(base, 1)).count(), 0);
        assert!(history.run_marks.is_empty());
        assert_eq!(history.run_changed_at(), None);
    }

    #[test]
    fn a_window_of_a_recording_ends_at_the_view_time() {
        let base = Instant::now();
        let mut history = History::whole();
        samples(&mut history, base, &[99, 100, 700]);
        weight(&mut history, at(base, 750), false);
        samples(&mut history, base, &[800]);
        let times = |view: u64| -> Vec<Instant> {
            history.differences(at(base, view)).map(|s| s.0).collect()
        };
        // The window of 700 s is 100 s to 700 s, with both ends.
        assert_eq!(times(700), [at(base, 100), at(base, 700)]);
        assert_eq!(times(699), [at(base, 99), at(base, 100)]);
        assert_eq!(times(0), Vec::<Instant>::new());
        assert_eq!(times(2000), Vec::<Instant>::new());
        assert_eq!(marks(&history, at(base, 749)), []);
        assert_eq!(marks(&history, at(base, 750)), [(at(base, 750), false)]);
    }

    #[test]
    fn a_series_of_a_recording_keeps_the_newest_samples_up_to_its_limit() {
        let base = Instant::now();
        let mut history = History::with_limit(1000);
        let seconds: Vec<u64> = (0..3000).collect();
        samples(&mut history, base, &seconds);
        let kept = &history.differences.samples;
        assert_eq!(kept.len(), 1000);
        assert_eq!(kept.front().map(|s| s.0), Some(at(base, 2000)));
        assert_eq!(kept.back().map(|s| s.0), Some(at(base, 2999)));
        let whole = History::whole();
        assert!(matches!(whole.epochs.keep, Keep::Whole(1_000_000)));
        assert!(matches!(whole.strengths.keep, Keep::Whole(1_000_000)));
        assert!(matches!(whole.positions.keep, Keep::Whole(1_000_000)));
    }

    #[test]
    fn a_recording_keeps_old_samples_after_clear_differences() {
        let base = Instant::now();
        let mut history = History::whole();
        samples(&mut history, base, &[0]);
        history.clear_differences();
        samples(&mut history, base, &[0, 700]);
        let times = |view: u64| -> Vec<Instant> {
            history.differences(at(base, view)).map(|s| s.0).collect()
        };
        assert_eq!(times(0), [at(base, 0)]);
        assert_eq!(times(700), [at(base, 700)]);
    }

    #[test]
    fn a_live_window_shows_a_sample_after_the_view_time() {
        let base = Instant::now();
        let mut history = History::default();
        samples(&mut history, base, &[0]);
        weight(&mut history, at(base, 10), false);
        samples(&mut history, base, &[20]);
        assert_eq!(history.differences(at(base, 5)).count(), 2);
        assert_eq!(marks(&history, at(base, 5)), [(at(base, 10), false)]);
    }
}
