// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Time rules of the converter: which messages pass 1 skips, where a pass stops, which
//! epochs and navigation records pass 2 writes and how a hand-over between two input files
//! is guarded.
//!
//! C: `scan_file` (`src/convrnx.c:775-776`), `convrnx_s` (`src/convrnx.c:1408`),
//! `screent_ttol` (`src/convrnx.c:1022-1030`), `screent` (`src/rtkcmn.c:3145-3150`) and
//! the first lines of `convobs` (`src/convrnx.c:1050-1052`). Pass 1 and pass 2 use the
//! same functions, so the first and the last time of the header are the times of the
//! epochs that pass 2 writes.

use rtklib2_core::time::Time;

/// Tolerance of a time difference when the option is 0 or less: `DTTOL` of the build
/// without `OBS_100HZ` (`src/rtklib.h:260`). `screent_ttol` replaces the option with it
/// (`src/convrnx.c:1025`).
const DEFAULT_TOLERANCE_S: f64 = 0.025;

/// Whether a message is skipped because the time of the input is before the start time
/// (`opt->ts.time&&timediff(str->time,opt->ts)<-opt->ttol`, `src/convrnx.c:775`). No
/// start time skips nothing. A time that is not known yet (C: time 0) is before any
/// start time.
pub(crate) fn before_start(time: Option<Time>, start: Option<Time>, tolerance: f64) -> bool {
    start.is_some_and(|start| time.is_none_or(|time| time - start < -tolerance))
}

/// Whether a pass stops because the time of the input reached the end time
/// (`opt->te.time&&timediff(str->time,opt->te)>-opt->ttol`, `src/convrnx.c:776` and
/// `1408`). The end time itself stops it, and so does a time less than the tolerance
/// before it. No end time or no time of the input never stops.
pub(crate) fn reached_end(time: Option<Time>, end: Option<Time>, tolerance: f64) -> bool {
    end.is_some_and(|end| time.is_some_and(|time| time - end > -tolerance))
}

/// Whether an epoch is dropped as a duplicate of a hand-over between two input files: its
/// time is earlier than the time of the last epoch by more than the tolerance
/// (`tend->time&&timediff(time,*tend)<-opt->ttol`, `src/convrnx.c:1050-1052`). `last` is
/// the time of the last epoch that was not dropped here, also one that the screen
/// refused (C sets `*tend` before it screens, `src/convrnx.c:1052`).
pub(crate) fn is_handover_duplicate(time: Time, last: Option<Time>, tolerance: f64) -> bool {
    last.is_some_and(|last| time - last < -tolerance)
}

/// Whether pass 2 writes the epoch. C: `screent_ttol`, `src/convrnx.c:1022-1030`.
///
/// * `interval`: `-ti`; no value or a value of 0 or less keeps every epoch. Else the
///   second of the GPS week plus the tolerance must be at most twice the tolerance above
///   a multiple of the interval (`fmod`).
/// * `start`, `end`: the epoch is kept from `start` minus the tolerance up to, but not
///   including, `end` plus the tolerance.
/// * `tolerance`: 0 or less gives the default of 0.025 s.
pub(crate) fn screen_time(
    time: Time,
    start: Option<Time>,
    end: Option<Time>,
    interval: Option<f64>,
    tolerance: f64,
) -> bool {
    let tolerance = if tolerance <= 0.0 {
        DEFAULT_TOLERANCE_S
    } else {
        tolerance
    };
    let (_, seconds_of_week) = time.to_gps_week();
    interval.is_none_or(|interval| {
        interval <= 0.0 || (seconds_of_week + tolerance) % interval <= tolerance * 2.0
    }) && start.is_none_or(|start| time - start >= -tolerance)
        && end.is_none_or(|end| time - end < tolerance)
}

/// Whether a time passes the screen of the library function `screent`. C: `screent`,
/// `src/rtkcmn.c:3145-3150`: the same test as [`screen_time`] with the default
/// tolerance of 0.025 s (`DTTOL`, `src/rtklib.h:260`); no option tolerance applies.
/// `convnav` uses it for navigation records (`src/convrnx.c:1124`).
pub(crate) fn screent(
    time: Time,
    start: Option<Time>,
    end: Option<Time>,
    interval: Option<f64>,
) -> bool {
    screen_time(time, start, end, interval, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A time of the GPS week 1481 (2008-05-26), `seconds` after the start of the week.
    fn at(seconds: f64) -> Time {
        Time::from_gps_week(1481, seconds).unwrap()
    }

    // Expected values below are worked by hand from the C lines of the module doc.

    #[test]
    fn before_start_uses_the_tolerance_and_needs_a_start() {
        let start = at(1000.0);
        // `timediff(time,ts)<-ttol` (`src/convrnx.c:775`), ttol 0.005.
        assert!(!before_start(Some(at(999.996)), Some(start), 0.005));
        assert!(before_start(Some(at(999.994)), Some(start), 0.005));
        assert!(!before_start(Some(at(1000.0)), Some(start), 0.005));
        // No start time: nothing is skipped.
        assert!(!before_start(Some(at(1.0)), None, 0.005));
        assert!(!before_start(None, None, 0.005));
        // Time 0 of C is before any start time.
        assert!(before_start(None, Some(start), 0.005));
        // A wider tolerance keeps the time that the narrow one skips.
        assert!(!before_start(Some(at(999.994)), Some(start), 0.01));
    }

    #[test]
    fn reached_end_stops_before_the_end_time_by_the_tolerance() {
        let end = at(2000.0);
        // `timediff(time,te)>-ttol` (`src/convrnx.c:776`), ttol 0.005.
        assert!(reached_end(Some(at(2000.0)), Some(end), 0.005));
        assert!(reached_end(Some(at(1999.996)), Some(end), 0.005));
        assert!(!reached_end(Some(at(1999.994)), Some(end), 0.005));
        assert!(reached_end(Some(at(2500.0)), Some(end), 0.005));
        // No end time, or no time of the input yet: never stops.
        assert!(!reached_end(Some(at(2500.0)), None, 0.005));
        assert!(!reached_end(None, Some(end), 0.005));
    }

    #[test]
    fn handover_drops_an_epoch_earlier_than_the_last_one_by_more_than_the_tolerance() {
        let last = at(3000.0);
        // `timediff(time,*tend)<-ttol` (`src/convrnx.c:1051`), ttol 0.005.
        assert!(!is_handover_duplicate(at(2999.996), Some(last), 0.005));
        assert!(is_handover_duplicate(at(2999.994), Some(last), 0.005));
        assert!(!is_handover_duplicate(at(3000.0), Some(last), 0.005));
        assert!(!is_handover_duplicate(at(3001.0), Some(last), 0.005));
        // The first epoch has nothing before it.
        assert!(!is_handover_duplicate(at(1.0), None, 0.005));
    }

    #[test]
    fn screen_keeps_the_epochs_from_start_up_to_end() {
        let (start, end) = (Some(at(100.0)), Some(at(200.0)));
        // `timediff(time,ts)>=-ttol` and `timediff(time,te)<ttol` (`src/convrnx.c:1029`).
        let kept = |seconds: f64| screen_time(at(seconds), start, end, None, 0.005);
        assert!(kept(99.996)); // the tolerance before the start
        assert!(!kept(99.994));
        assert!(kept(100.0));
        assert!(kept(199.0));
        assert!(kept(200.004)); // up to the tolerance after the end
        assert!(!kept(200.006));
        // No start and no end: every time is kept.
        assert!(screen_time(at(1.0), None, None, None, 0.005));
        assert!(screen_time(at(1.0e5), None, None, None, 0.005));
    }

    #[test]
    fn screen_keeps_the_epochs_on_the_interval() {
        // `fmod(gpst+ttol,tint)<=ttol*2` (`src/convrnx.c:1028`): with tint 2 and ttol 0.005,
        // 100.005 gives 0.005, 99.999 gives 100.004 - 100 = 0.004 and 101.0 gives 1.005.
        let kept = |seconds: f64, interval: Option<f64>, tolerance: f64| {
            screen_time(at(seconds), None, None, interval, tolerance)
        };
        assert!(kept(100.0, Some(2.0), 0.005));
        assert!(kept(99.999, Some(2.0), 0.005));
        assert!(kept(100.005, Some(2.0), 0.005));
        assert!(!kept(101.0, Some(2.0), 0.005));
        assert!(!kept(100.999, Some(2.0), 0.005));
        // The tolerance is twice in the test: 100.4 + 0.5 = 100.9 gives 0.9 <= 1.0,
        // 100.6 + 0.5 = 101.1 gives 1.1 > 1.0.
        assert!(kept(100.4, Some(2.0), 0.5));
        assert!(!kept(100.6, Some(2.0), 0.5));
        // No interval, or an interval of 0 or less: every epoch is kept.
        assert!(kept(101.0, None, 0.005));
        assert!(kept(101.0, Some(0.0), 0.005));
        assert!(kept(101.0, Some(-2.0), 0.005));
    }

    #[test]
    fn screen_uses_the_default_tolerance_for_a_tolerance_of_zero_or_less() {
        let start = Some(at(100.0));
        // `ttol<=0.0` gives `DTTOL`, 0.025 (`src/convrnx.c:1025`).
        assert!(screen_time(at(99.98), start, None, None, 0.0));
        assert!(!screen_time(at(99.97), start, None, None, 0.0));
        assert!(screen_time(at(99.98), start, None, None, -1.0));
        // The tolerance of 0.005 keeps neither.
        assert!(!screen_time(at(99.98), start, None, None, 0.005));
    }

    #[test]
    fn screent_keeps_the_c_bounds() {
        // `src/rtkcmn.c:3147-3149`, `DTTOL` 0.025; no value sits on an exact bound
        let start = Some(at(100.0));
        let end = Some(at(200.0));
        assert!(screent(at(99.976), start, None, None));
        assert!(!screent(at(99.974), start, None, None));
        assert!(screent(at(200.024), None, end, None));
        assert!(!screent(at(200.026), None, end, None));
        // interval 30: (30.02 + 0.025) % 30 = 0.045 <= 0.05, (30.03 + 0.025) % 30 = 0.055
        assert!(screent(at(30.02), None, None, Some(30.0)));
        assert!(!screent(at(30.03), None, None, Some(30.0)));
        assert!(screent(at(1.0), None, None, None));
    }
}
