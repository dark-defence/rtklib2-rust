//! The clock of the streams: a port of C `timeget`, `timeset` and `tickget`
//! (`src/rtkcmn.c` lines 1785-1826 and 2041-2062), and the system clock as a
//! [`Time`] in UTC.
//!
//! A [`Clock`] gives the time in UTC (`timeget`: the system time plus an offset),
//! moves that time to a given time (`timeset`) and gives a tick in milliseconds
//! (`tickget`). Each [`StreamOptions`](crate::stream::StreamOptions) value carries a
//! clock; its clones share it.
//!
//! Known difference KD-CK2: the source of [`Clock::tick`]. C on macOS reads the tick
//! from `gettimeofday` (`src/rtkcmn.c` lines 2059-2060), as the define of
//! `_POSIX_C_SOURCE` (line 146) hides `CLOCK_MONOTONIC_RAW` there. The define
//! `_DARWIN_C_SOURCE` of `src/rtklib.h` comes only after `src/rtkcmn.c` includes
//! `<time.h>` (line 152), so it does not show the name. The tick is the whole UTC
//! milliseconds since 1970 of the system clock, cut to 32 bits. The tick here is the
//! same on Apple systems. Elsewhere C reads `CLOCK_MONOTONIC_RAW`, the time since
//! boot (lines 2051-2052; Linux), or `timeGetTime`, the time since the start of the
//! system (line 2044; Windows). There the tick here is the whole UTC milliseconds
//! since 1970 at the creation of the clock plus the monotonic time of the Rust
//! standard library since then, cut to 32 bits, so the start tick in the header of a
//! written time tag file has another value. The ticks of the records are differences
//! of ticks, as in C: on Linux both clocks skip a suspend of the system (the
//! monotonic clock of the Rust standard library is `CLOCK_MONOTONIC` on Linux in the
//! Rust versions 1.89 to 1.100; the standard library does not promise it for later
//! versions); on Windows the clock here counts a sleep of the system, and Microsoft
//! does not say whether `timeGetTime` counts it. A replay of a file with a time tag
//! file paces its reads by differences of this tick (`src/stream.c` line 848), so on
//! Windows a sleep of the system counts as replay time here.
//!
//! Known difference KD-CK3: C has one time offset for the whole program, and the
//! close of each file stream resets it (`timereset` in `closefile_`, `src/stream.c`
//! line 689; the close of an old swap file, `swapclose`, lines 777-784, does not).
//! Here each [`Clock`] value has its own offset, clones share it, and no close
//! resets it. The clock ends with its last clone.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rtklib2_core::time::Time;

/// A clock with a time offset and a tick: C `timeget`, `timeset` and `tickget`.
///
/// Clones share one clock: `set` on a clone moves `now` of every clone. Two values
/// are equal only when they share one clock. See the module doc for the known
/// differences KD-CK2 and KD-CK3.
#[derive(Clone)]
pub struct Clock {
    inner: Arc<ClockInner>,
}

struct ClockInner {
    source: Source,
    /// The time offset in seconds as `f64` bits (C `timeoffset_`, `src/rtkcmn.c`
    /// line 1783).
    offset_bits: AtomicU64,
}

enum Source {
    System {
        start: Instant,
        /// Whole UTC milliseconds since 1970 at the creation of the clock.
        origin_ms: u64,
    },
    /// Time and tick move only when a test says so.
    #[cfg(test)]
    Manual {
        utc: Time,
        tick: u32,
        elapsed_ms: AtomicU64,
    },
}

impl Clock {
    /// A clock that follows the system clock, with the offset 0.
    #[must_use]
    pub fn system() -> Clock {
        Clock::from_source(Source::System {
            start: Instant::now(),
            origin_ms: unix_ms(since_unix_epoch()),
        })
    }

    fn from_source(source: Source) -> Clock {
        Clock {
            inner: Arc::new(ClockInner {
                source,
                offset_bits: AtomicU64::new(0.0_f64.to_bits()),
            }),
        }
    }

    /// The time in UTC: the source time plus the offset (C `timeget`,
    /// `src/rtkcmn.c` line 1813).
    #[must_use]
    pub fn now(&self) -> Time {
        self.source_now() + self.offset()
    }

    /// Moves the time of this clock to `time`: the offset grows by `time - now()` (C
    /// `timeset`, `src/rtkcmn.c` line 1825). When two threads set the clock at the
    /// same time, it ends at the time of one of them; C keeps the offset in one
    /// global value with no lock, and C `str2str` never sets it from two threads at
    /// once.
    pub fn set(&self, time: Time) {
        let mut bits = self.inner.offset_bits.load(Ordering::Relaxed);
        loop {
            let offset = f64::from_bits(bits);
            // C `timeoffset_+=timediff(t,timeget())`, with the offset of this pass.
            let next = (offset + (time - (self.source_now() + offset))).to_bits();
            match self.inner.offset_bits.compare_exchange_weak(
                bits,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(seen) => bits = seen,
            }
        }
    }

    /// The tick in milliseconds. It wraps at 32 bits (C `tickget`, `src/rtkcmn.c`
    /// line 2052). Its source is not the one of C on every system: see KD-CK2 of the
    /// module doc.
    #[must_use]
    pub fn tick(&self) -> u32 {
        match &self.inner.source {
            Source::System { start, origin_ms } => system_tick(
                cfg!(target_vendor = "apple"),
                *origin_ms,
                start.elapsed(),
                since_unix_epoch(),
            ),
            #[cfg(test)]
            Source::Manual {
                tick, elapsed_ms, ..
            } => tick.wrapping_add(elapsed_ms.load(Ordering::Relaxed) as u32),
        }
    }

    /// A clock whose time and tick move only by [`Clock::advance`].
    #[cfg(test)]
    pub(crate) fn manual(utc: Time, tick: u32) -> Clock {
        Clock::from_source(Source::Manual {
            utc,
            tick,
            elapsed_ms: AtomicU64::new(0),
        })
    }

    /// Moves a manual clock by `ms` milliseconds; no effect on a system clock.
    #[cfg(test)]
    pub(crate) fn advance(&self, ms: u64) {
        if let Source::Manual { elapsed_ms, .. } = &self.inner.source {
            elapsed_ms.fetch_add(ms, Ordering::Relaxed);
        }
    }

    fn offset(&self) -> f64 {
        f64::from_bits(self.inner.offset_bits.load(Ordering::Relaxed))
    }

    fn source_now(&self) -> Time {
        match &self.inner.source {
            Source::System { .. } => system_time(),
            #[cfg(test)]
            Source::Manual {
                utc, elapsed_ms, ..
            } => *utc + Duration::from_millis(elapsed_ms.load(Ordering::Relaxed)).as_secs_f64(),
        }
    }
}

impl std::fmt::Debug for Clock {
    /// The kind of the source and the offset in seconds.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let source = match &self.inner.source {
            Source::System { .. } => "system",
            #[cfg(test)]
            Source::Manual { .. } => "manual",
        };
        f.debug_struct("Clock")
            .field("source", &source)
            .field("offset", &self.offset())
            .finish()
    }
}

impl Default for Clock {
    /// The same as [`Clock::system`].
    fn default() -> Self {
        Clock::system()
    }
}

impl PartialEq for Clock {
    /// Equal when both values share one clock.
    fn eq(&self, other: &Clock) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

/// The time of the system clock since 1970-01-01 00:00:00 UTC; `None` before 1970.
fn since_unix_epoch() -> Option<Duration> {
    SystemTime::now().duration_since(UNIX_EPOCH).ok()
}

/// The whole milliseconds of `since_unix`, a time since 1970 (C
/// `tv.tv_sec*1000u+tv.tv_usec/1000u`, `src/rtkcmn.c` line 2060, before the cut to
/// 32 bits), or 0 for `None`. The only place that makes the origin of a tick
/// (KD-CK2). A system clock before 1970 gives 0 here: on Apple systems the tick then
/// stays 0, where C on macOS gives the negative milliseconds cut to 32 bits;
/// elsewhere the tick counts from 0.
fn unix_ms(since_unix: Option<Duration>) -> u64 {
    since_unix.map_or(0, |duration| {
        u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
    })
}

/// The tick of a system clock (KD-CK2), cut to 32 bits as the `uint32_t` of C
/// `tickget`: on Apple systems the whole milliseconds of `since_unix`, as C reads
/// `gettimeofday` there; elsewhere `origin_ms` plus the whole milliseconds of
/// `elapsed`.
fn system_tick(
    apple: bool,
    origin_ms: u64,
    elapsed: Duration,
    since_unix: Option<Duration>,
) -> u32 {
    let ms = if apple {
        unix_ms(since_unix)
    } else {
        origin_ms.wrapping_add(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
    };
    // Cut to 32 bits on purpose: a tick wraps as in C.
    ms as u32
}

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
    time_from_unix(since_unix_epoch())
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

    /// A fixed UTC time for the manual clocks.
    fn t0() -> Time {
        Time::from_parts(1_211_781_550, 0.25).unwrap()
    }

    #[test]
    fn manual_clock_now_and_tick() {
        let clock = Clock::manual(t0(), 1000);
        clock.advance(1500);
        assert!((clock.now() - t0() - 1.5).abs() < 1e-9);
        assert_eq!(clock.tick(), 2500);
    }

    // C `timeset` (`src/rtkcmn.c` line 1825): the offset grows by `t - timeget()`.
    #[test]
    fn set_moves_now_to_the_time() {
        let clock = Clock::manual(t0(), 0);
        let t1 = Time::from_parts(1_300_000_000, 0.5).unwrap();
        clock.set(t1);
        assert!((clock.now() - t1).abs() < 1e-9);
        clock.advance(250);
        assert!((clock.now() - t1 - 0.25).abs() < 1e-9);
    }

    // C `timeset` (`src/rtkcmn.c` line 1825) adds to the offset: a second set starts
    // from the offset of the first one.
    #[test]
    fn second_set_grows_the_offset() {
        let clock = Clock::manual(t0(), 0);
        clock.set(Time::from_parts(1_300_000_000, 0.5).unwrap());
        clock.advance(250);
        let t2 = Time::from_parts(1_100_000_000, 0.75).unwrap();
        clock.set(t2);
        assert!((clock.now() - t2).abs() < 1e-9);
        clock.advance(1000);
        assert!((clock.now() - t2 - 1.0).abs() < 1e-9);
    }

    // Two threads set one clock at once: it ends at the time of one of them.
    #[test]
    fn sets_from_two_threads_end_at_one_time() {
        let clock = Clock::manual(t0(), 0);
        let ta = Time::from_parts(1_300_000_000, 0.5).unwrap();
        let tb = Time::from_parts(1_100_000_000, 0.75).unwrap();
        std::thread::scope(|scope| {
            for time in [ta, tb] {
                let clock = clock.clone();
                scope.spawn(move || {
                    for _ in 0..1000 {
                        clock.set(time);
                    }
                });
            }
        });
        let now = clock.now();
        assert!(
            (now - ta).abs() < 1e-9 || (now - tb).abs() < 1e-9,
            "{}",
            now.format(3)
        );
    }

    // C `tickget` (line 2052) is a `uint32_t`: the sum wraps.
    #[test]
    fn tick_wraps_at_32_bits() {
        let clock = Clock::manual(t0(), u32::MAX - 5);
        clock.advance(10);
        assert_eq!(clock.tick(), 4);
    }

    // The origin of a tick: whole milliseconds since 1970, cut down as C
    // `tv_usec/1000u` (`src/rtkcmn.c` line 2060).
    #[test]
    fn unix_ms_is_whole_milliseconds() {
        let since_unix = Duration::new(1_700_000_000, 750_999_999);
        assert_eq!(unix_ms(Some(since_unix)), 1_700_000_000_750);
        assert_eq!(unix_ms(None), 0);
    }

    // C `tickget` gives a `uint32_t` (`src/rtkcmn.c` line 2052): 1700000001000 ms is
    // 3487919080 after the cut to 32 bits.
    #[test]
    fn system_tick_is_cut_to_32_bits() {
        // Not Apple: the origin plus the whole milliseconds of the monotonic time.
        let tick = system_tick(false, 1_700_000_000_750, Duration::from_millis(250), None);
        assert_eq!(tick, 3_487_919_080);
        let max = u64::from(u32::MAX);
        assert_eq!(
            system_tick(false, max - 5, Duration::from_millis(10), None),
            4
        );
        assert_eq!(system_tick(false, 0, Duration::from_micros(1_999), None), 1);
        // Apple: the system clock alone, as C `gettimeofday` (lines 2059-2060).
        let at = Some(Duration::new(1_700_000_001, 0));
        assert_eq!(
            system_tick(true, 5, Duration::from_secs(9), at),
            3_487_919_080
        );
        assert_eq!(system_tick(true, 5, Duration::from_secs(9), None), 0);
    }

    #[test]
    fn clones_share_one_clock() {
        let clock = Clock::manual(t0(), 0);
        let clone = clock.clone();
        let t1 = Time::from_parts(1_300_000_000, 0.0).unwrap();
        clone.set(t1);
        assert!((clock.now() - t1).abs() < 1e-9);
        assert_eq!(clock, clone);
        assert_ne!(Clock::system(), Clock::system());
    }

    #[test]
    fn debug_shows_the_source_and_the_offset() {
        let clock = Clock::manual(t0(), 0);
        clock.set(Time::from_parts(1_300_000_000, 0.5).unwrap());
        let text = format!("{clock:?}");
        assert_eq!(text, r#"Clock { source: "manual", offset: 88218450.25 }"#);
    }

    #[test]
    fn system_clock_is_near_system_time() {
        let clock = Clock::system();
        assert!((clock.now() - system_time()).abs() < 1.0);
    }
}
