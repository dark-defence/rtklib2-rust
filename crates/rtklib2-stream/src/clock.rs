//! The system clock as a [`Time`] in UTC, as C `timeget` (`src/rtkcmn.c` lines
//! 1785-1814) without the time offset that C `timeset` sets.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rtklib2_core::time::Time;

/// The time of the system clock in UTC, with the fraction of the second.
///
/// A clock before 1970-01-01 or out of the range of [`Time`] gives the time 0
/// (1970-01-01 00:00:00), as C `timeget` gives when the clock read fails (a zero
/// epoch, `src/rtkcmn.c` lines 1787 and 1808).
///
/// Known difference KD-CK1: C gives the time 0 also for a year after 2099
/// (`epoch2time`, `src/rtkcmn.c` line 1626) and reads the clock in microseconds, on
/// Windows in milliseconds (lines 1804 and 1793). This function gives each time that
/// [`Time`] can take, with the resolution of the system clock.
#[must_use]
pub fn system_time() -> Time {
    time_from_unix(SystemTime::now().duration_since(UNIX_EPOCH).ok())
}

/// The time of `since_unix`, the time since 1970-01-01 00:00:00 UTC, or time 0 for
/// `None` or a value that [`Time`] cannot take.
fn time_from_unix(since_unix: Option<Duration>) -> Time {
    let zero = Time::from_parts(0, 0.0).unwrap_or_else(|_| unreachable!("zero is valid"));
    let Some(duration) = since_unix else {
        return zero;
    };
    let Ok(secs) = i64::try_from(duration.as_secs()) else {
        return zero;
    };
    Time::from_parts(secs, f64::from(duration.subsec_nanos()) / NANOS_PER_SECOND).unwrap_or(zero)
}

/// Nanoseconds in one second.
const NANOS_PER_SECOND: f64 = 1e9;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fraction_rounds_in_the_text() {
        // 1700000000 is 2023-11-14 22:13:20 UTC; `format(0)` rounds 20.75 up.
        let time = time_from_unix(Some(Duration::new(1_700_000_000, 750_000_000)));
        assert_eq!(time.format(0), "2023/11/14 22:13:21");
    }

    #[test]
    fn no_clock_is_time_zero() {
        assert_eq!(time_from_unix(None).format(0), "1970/01/01 00:00:00");
    }

    #[test]
    fn system_time_is_after_2023() {
        assert!(system_time().secs() > 1_700_000_000);
    }
}
