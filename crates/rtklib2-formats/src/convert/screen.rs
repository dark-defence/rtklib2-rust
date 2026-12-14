// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Time rules of the converter: which messages pass 1 skips, where a pass stops, which
//! epochs pass 2 writes and how a hand-over between two input files is guarded.
//!
//! C: `scan_file` (`src/convrnx.c:775-776`), `convrnx_s` (`src/convrnx.c:1408`),
//! `screent_ttol` (`src/convrnx.c:1022-1030`) and the first lines of `convobs`
//! (`src/convrnx.c:1050-1052`). Pass 1 and pass 2 use the same functions, so the first and
//! the last time of the header are the times of the epochs that pass 2 writes.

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
/// refused (C sets `*tend` before it screens, `src/convrnx.c:1053`).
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
