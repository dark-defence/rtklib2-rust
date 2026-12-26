// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! Keywords in file paths: date, time, rover and base station names.
//!
//! The stream server (file swap), the converter (output names) and the post-processing
//! runs (input and output names) use this module. It needs only `core` and `alloc`: no
//! clock, no file access.
//!
//! Keywords. Time is GPS time.
//!
//! | Keyword | Text | Range |
//! | --- | --- | --- |
//! | `%Y` | year, 4 digits | 1900-2099 |
//! | `%y` | year, 2 digits | 00-99 |
//! | `%m` | month | 01-12 |
//! | `%d` | day of month | 01-31 |
//! | `%h` | hour | 00-23 |
//! | `%M` | minute | 00-59 |
//! | `%S` | second | 00-59 |
//! | `%n` | day of year | 001-366 |
//! | `%W` | GPS week (K4, below) | 0001-9999 |
//! | `%D` | day of GPS week (K4, below) | 0-6 |
//! | `%H` | hour code `a` to `x` | a=0, b=1, ... |
//! | `%ha` | hour in 3 hour steps | 00, 03, ..., 21 |
//! | `%hb` | hour in 6 hour steps | 00, 06, 12, 18 |
//! | `%hc` | hour in 12 hour steps | 00, 12 |
//! | `%t` | minute in 15 minute steps | 00, 15, 30, 45 |
//! | `%r` | rover name | text of the caller |
//! | `%b` | base station name | text of the caller |
//!
//! Known difference KD-KW1: C builds the result in a buffer of 1024 bytes and overflows
//! it for a long path. The port has no such limit.
//!
//! Known difference K4 (of `rtklib2-core`, [`Time::to_gps_week`]): C divides the week
//! toward zero, the port floors. So `%W` and `%D` of a time before 1980-01-06 differ
//! from C. C: week toward zero, negative day of week. Port: negative week, day 0 to 6.
//!
//! Known difference KD-KW2: C returns a status (1 keyword replaced, 0 none, -1 no time).
//! The port returns the text, and the error [`Error::PathKeyword`] for -1. The
//! post-processing runs compare the output names instead of reading the status.
//!
//! Known difference KD-KW3: C prints the whole part of the calendar second for `%S`, so
//! a time whose calendar second is 60.0 (a fraction of 1.0 at second 59, or one so near
//! 1.0 that the sum rounds to 60.0) gives `%S` 60. The port takes the next whole second
//! for all keywords of such a time: `%S` is 00 of the next minute, and the other
//! keywords are those of that second.
//!
//! Known difference KD-KW4: `%D` and `%n` are the day of the whole second of the time
//! (after the carry of KD-KW3), the day that `%Y`, `%m`, `%d` and `%h` also show. C
//! takes them from floating point sums: the time of week and the seconds since
//! January 1. A fraction so near 1 that such a sum rounds up to the next whole second
//! (at most about 6e-11 s for the time of week and about 2e-9 s for the seconds of the
//! year; the band can be smaller at an earlier day end) gives the next day in C at the
//! end of a day: `%D` 7 at the end of a GPS week, `%n` 366 at the end of a year that is
//! not a leap year, 367 at the end of a leap year. The first step of
//! [`replace_keywords_span`] comes from the whole seconds of the start in the same way.
//! C rounds the time of week of the start, so a start in that band begins at the next
//! step, and a span inside the step gives no path.
//!
//! ```
//! use rtklib2_core::time::{CalendarFields, Time};
//! use rtklib2_formats::keywords::{KeywordValues, replace_keywords};
//!
//! let mut values = KeywordValues::default();
//! values.time = Some(Time::from_calendar(CalendarFields::from_raw([2010.0, 12.0, 31.0, 23.0, 59.0, 59.0]))?);
//! values.rover = "ROV".to_string();
//! let name = replace_keywords("%r_%Y%m%d_%h%M.obs", &values)?;
//! assert_eq!(name, "ROV_20101231_2359.obs");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use rtklib2_core::time::{CalendarFields, Time};

use crate::Error;

/// Values for the keywords of a path.
///
/// `Default`: no time, rover and base empty. C reads these as "not replaced": a rover or
/// a base name that is empty keeps `%r` or `%b`. Build it with `default()` and set the
/// fields.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeywordValues {
    /// Time (GPS time). `None`: time keywords are an error.
    pub time: Option<Time>,
    /// Rover name for `%r`. Empty: `%r` stays.
    pub rover: String,
    /// Base station name for `%b`. Empty: `%b` stays.
    pub base: String,
}

/// Seconds of one day (24 times 3600).
const SECS_PER_DAY: i64 = 86_400;
/// Hours of a 3 hour step of `%ha` (RTKLIB-EX value).
const STEP_HA: u32 = 3;
/// Hours of a 6 hour step of `%hb` (RTKLIB-EX value).
const STEP_HB: u32 = 6;
/// Hours of a 12 hour step of `%hc` (RTKLIB-EX value).
const STEP_HC: u32 = 12;
/// Minutes of a step of `%t` (RTKLIB-EX value).
const STEP_T_MIN: u32 = 15;
/// Years of the two digit year `%y`: the year modulo 100 (RTKLIB-EX value).
const YEAR_MOD: i64 = 100;
/// Step (s) of the span list when the path has `%S`, `%M` or `%t` (RTKLIB-EX value).
const STEP_SPAN_FINE: i64 = 900;
/// Step (s) of the span list when the path has `%h` or `%H` (RTKLIB-EX value).
const STEP_SPAN_HOUR: i64 = 3600;
/// Default step (s) of the span list, one day (RTKLIB-EX value).
const STEP_SPAN_DAY: i64 = SECS_PER_DAY;
/// Calendar second whose whole part is 60 (KD-KW3, module doc).
const SECOND_SIXTY: f64 = 60.0;
/// Keywords that need a time, in the order of RTKLIB-EX.
const TIME_KEYWORDS: [&str; 15] = [
    "%ha", "%hb", "%hc", "%Y", "%y", "%m", "%d", "%h", "%M", "%S", "%n", "%W", "%D", "%H", "%t",
];

/// Error text when a time keyword has no time (text of this crate).
const REASON_NO_TIME: &str = "time keyword and no time";
/// Error text when a time is out of the range of the GPS week.
const REASON_TIME_RANGE: &str = "time out of range";

/// True when the path has a keyword that needs a time (`%Y`, `%h`, `%ha`, ...).
///
/// ```
/// use rtklib2_formats::keywords::has_time_keyword;
///
/// assert!(has_time_keyword("a_%Y.obs"));
/// assert!(!has_time_keyword("%r_%b.obs"));
/// ```
pub fn has_time_keyword(path: &str) -> bool {
    TIME_KEYWORDS.iter().any(|keyword| path.contains(keyword))
}

/// Replaces keywords in a file path with date, time, rover and base station name.
///
/// The order of the replacements matters: `%r` and `%b` come first, then `%ha`, `%hb`,
/// `%hc` before `%h` (`%h` would eat the start of `%ha`), and the other time keywords. A
/// text that a replacement brings in is searched by the later replacements.
///
/// A path with no `%` comes back unchanged. A time keyword with `values.time` `None` is
/// [`Error::PathKeyword`]. A keyword that is not in the table stays in the text.
///
/// Known differences: KD-KW1, KD-KW2, KD-KW3 and KD-KW4 (module doc).
/// `%W`, `%D`: known difference K4, module doc.
pub fn replace_keywords(path: &str, values: &KeywordValues) -> Result<String, Error> {
    let mut text = path.to_string();
    if !text.contains('%') {
        return Ok(text);
    }
    if !values.rover.is_empty() {
        text = text.replace("%r", &values.rover);
    }
    if !values.base.is_empty() {
        text = text.replace("%b", &values.base);
    }
    match values.time {
        Some(time) => {
            for (keyword, replacement) in time_replacements(time) {
                text = text.replace(keyword, &replacement);
            }
        }
        None if has_time_keyword(&text) => {
            return Err(Error::PathKeyword {
                reason: REASON_NO_TIME,
            });
        }
        None => {}
    }
    Ok(text)
}

/// The time that the keywords show: a time whose calendar second is 60.0 takes the next
/// whole second (KD-KW3, module doc).
fn keyword_time(time: Time) -> Time {
    if time.to_calendar().second() >= SECOND_SIXTY {
        // `from_parts` fails only for a fraction outside 0 to 1.
        Time::from_parts(time.secs().saturating_add(1), 0.0).unwrap_or(time)
    } else {
        time
    }
}

/// Pairs of keyword and text for a time, in the order of C.
fn time_replacements(time: Time) -> [(&'static str, String); 15] {
    let time = keyword_time(time);
    let ep = time.to_calendar();
    // All calendar fields are whole numbers; `ep.second()` has a fraction and the text
    // takes its whole part, so the cast (toward zero, value >= 0) is equal.
    let year = ep.year() as i64;
    let hour = ep.hour() as u32;
    let minute = ep.minute() as u32;
    let (week, _) = time.to_gps_week();
    // `%D` and `%n` come from the whole second (KD-KW4, module doc). `from_parts` fails
    // only for a fraction outside 0 to 1.
    let whole = Time::from_parts(time.secs(), 0.0).unwrap_or(time);
    // Day of the week: the time of week of a whole second is a whole number >= 0, so the
    // integer division is the floor.
    let dow = whole.to_gps_week().1 as i64 / SECS_PER_DAY;
    // Day of the year: the whole days since January 1, plus 1, from whole seconds. For a
    // year outside 1970 to 2099 C takes time 0 as the start of the year.
    let year_start = Time::from_calendar(CalendarFields::from_raw([
        ep.year(),
        1.0,
        1.0,
        0.0,
        0.0,
        0.0,
    ]))
    .map_or(0, Time::secs);
    let doy = (whole.secs() - year_start).div_euclid(SECS_PER_DAY) + 1;
    let hour_code = char::from(b'a' + hour as u8);
    [
        ("%ha", format!("{:02}", hour / STEP_HA * STEP_HA)),
        ("%hb", format!("{:02}", hour / STEP_HB * STEP_HB)),
        ("%hc", format!("{:02}", hour / STEP_HC * STEP_HC)),
        ("%Y", format!("{year:04}")),
        ("%y", format!("{:02}", year % YEAR_MOD)),
        ("%m", format!("{:02}", ep.month() as u32)),
        ("%d", format!("{:02}", ep.day() as u32)),
        ("%h", format!("{hour:02}")),
        ("%M", format!("{minute:02}")),
        ("%S", format!("{:02}", ep.second() as u32)),
        ("%n", format!("{doy:03}")),
        ("%W", format!("{week:04}")),
        ("%D", format!("{dow}")),
        ("%H", hour_code.to_string()),
        ("%t", format!("{:02}", minute / STEP_T_MIN * STEP_T_MIN)),
    ]
}

/// Makes the list of paths for a time span.
///
/// The step is 900 s when the path has `%S`, `%M` or `%t`, else 3600 s when it has `%h`
/// or `%H`, else one day. The first time is the start rounded down to the step in the
/// GPS week. Each path comes from [`replace_keywords`]; a path equal to the one before
/// is dropped. The list has at most `max_paths` paths. `start` after `end` gives an
/// empty list.
///
/// `%W`, `%D`: known difference K4, module doc. The first time: known difference KD-KW4,
/// module doc.
///
/// C also returns 0 when `start` or `end` is time 0; the port has no such "no time"
/// value, so the caller checks its `Option<Time>` first.
pub fn replace_keywords_span(
    path: &str,
    start: Time,
    end: Time,
    rover: &str,
    base: &str,
    max_paths: usize,
) -> Result<Vec<String>, Error> {
    let mut paths: Vec<String> = Vec::new();
    if start - end > 0.0 {
        return Ok(paths);
    }
    let step = if ["%S", "%M", "%t"].iter().any(|k| path.contains(k)) {
        STEP_SPAN_FINE
    } else if ["%h", "%H"].iter().any(|k| path.contains(k)) {
        STEP_SPAN_HOUR
    } else {
        STEP_SPAN_DAY
    };
    let (week, tow) = Time::from_parts(keyword_time(start).secs(), 0.0)
        .unwrap_or(start)
        .to_gps_week();
    // floor(tow/step)*step of the whole second of the start, after the carry of KD-KW3
    // (KD-KW4, module doc); tow >= 0 and step is a whole number of seconds.
    let first = tow as i64 / step * step;
    // Cannot fire: `first` is below 604800 (the time of week of a whole second) and
    // finite; the range of `from_gps_week` is 1E9. Kept so that no `unwrap` hides a later
    // change of that range.
    let mut time = Time::from_gps_week(week, first as f64).map_err(|_| Error::PathKeyword {
        reason: REASON_TIME_RANGE,
    })?;
    let mut values = KeywordValues {
        time: None,
        rover: rover.to_string(),
        base: base.to_string(),
    };
    while time - end <= 0.0 && paths.len() < max_paths {
        values.time = Some(time);
        let text = replace_keywords(path, &values)?;
        if paths.last() != Some(&text) {
            paths.push(text);
        }
        time = time + step as f64;
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected strings come from the upstream test `t_misc.c` (`utest2`, `utest3`) or
    // are worked out by hand from the RTKLIB-EX source (read). None comes from this
    // code. A test of a known difference says so and follows the rule of the library.

    fn time(ep: [f64; 6]) -> Time {
        Time::from_calendar(CalendarFields::from_raw(ep)).expect("valid calendar time")
    }

    fn with_time(t: Time) -> KeywordValues {
        KeywordValues {
            time: Some(t),
            ..KeywordValues::default()
        }
    }

    /// Path with one keyword at the time of `ep`.
    fn one(path: &str, ep: [f64; 6]) -> String {
        replace_keywords(path, &with_time(time(ep))).expect("time given")
    }

    #[test]
    fn utest2_reppath() {
        let t1 = time([1990.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
        let t2 = time([2010.0, 12.0, 31.0, 23.0, 59.0, 59.99999]);
        let path0 = "01234567890123456789";
        let path1 = "abcde_%Y/%m/%d_%h:%M:%S_%Y%m%d%h%M%S";
        let path2 = "abcde_%y%n_%W%D%H_%ha%hb%hc";
        let path3 = "rover %r %r base %b %b";
        let path4 = "%a %b %c";
        let mut values = KeywordValues {
            rover: "RRRRRRRR".to_string(),
            base: "BBBBBBBB".to_string(),
            ..KeywordValues::default()
        };
        let no_names = with_time(t1);

        // time, rover and base empty, no keyword
        assert_eq!(replace_keywords(path0, &no_names).unwrap(), path0);
        // no time, rover and base given, no keyword
        assert_eq!(replace_keywords(path0, &values).unwrap(), path0);
        // time, rover and base given, no keyword
        values.time = Some(t1);
        assert_eq!(replace_keywords(path0, &values).unwrap(), path0);
        // time, no rover and no base
        assert_eq!(
            replace_keywords(path1, &no_names).unwrap(),
            "abcde_1990/01/01_00:00:00_19900101000000"
        );
        // time, rover and base given; keywords `%y`, `%n`, `%W`, `%D`, `%H`, `%ha`, `%hb`,
        // `%hc`
        values.time = Some(t2);
        assert_eq!(
            replace_keywords(path2, &values).unwrap(),
            "abcde_10365_16165x_211812"
        );
        // no time, rover and base replaced
        values.time = None;
        assert_eq!(
            replace_keywords(path3, &values).unwrap(),
            "rover RRRRRRRR RRRRRRRR base BBBBBBBB BBBBBBBB"
        );
        // base empty so `%b` stays; `%a` and `%c` are no keywords
        values.time = Some(t1);
        values.base.clear();
        assert_eq!(replace_keywords(path4, &values).unwrap(), "%a %b %c");
    }

    #[test]
    fn utest3_reppaths() {
        let t1 = time([2010.0, 7.0, 31.0, 21.0, 36.0, 50.0]);
        let t2 = time([2010.0, 8.0, 1.0, 4.0, 0.0, 0.0]);
        let t3 = time([2010.0, 8.0, 31.0, 0.0, 0.0, 0.0]);
        let t4 = time([2012.0, 1.0, 31.0, 0.0, 0.0, 0.0]);
        let path0 = "01234567890123456789";
        let path1 = "abcde_%Y/%m/%d_%h:%M:%S_%Y%m%d%h%M%S";
        let path2 = "%r_%b_%r_%b_%y%n_%W%D%H_%ha%hb%hc";
        let path4 = "YEAR=%Y GPSWEEK=%W";
        let span = |path, ts, te, max| replace_keywords_span(path, ts, te, "ROV", "BASE", max);

        // The upstream test also passes time 0 ("no time") as start or end. The port has
        // no such value (`Time` is always valid), so these two asserts are not ported.
        // `max_paths` 0
        assert_eq!(span(path1, t1, t2, 0).unwrap().len(), 0);
        // start after end
        assert!(span(path1, t2, t1, 10).unwrap().is_empty());
        // no keyword gives one path
        assert_eq!(span(path0, t1, t2, 10).unwrap(), [path0]);
        // step 900 s, from 21:30 to 04:00
        let paths = span(path1, t1, t2, 100).unwrap();
        assert_eq!(paths.len(), 27);
        assert_eq!(paths[0], "abcde_2010/07/31_21:30:00_20100731213000");
        assert_eq!(paths[26], "abcde_2010/08/01_04:00:00_20100801040000");
        // step 3600 s, cut at 100 paths
        let paths = span(path2, t1, t3, 100).unwrap();
        assert_eq!(paths.len(), 100);
        assert_eq!(paths[0], "ROV_BASE_ROV_BASE_10212_15946v_211812");
        assert_eq!(paths[99], "ROV_BASE_ROV_BASE_10217_15954a_000000");
        // step one day, equal paths of one week are dropped (81 weeks)
        let paths = span(path4, t1, t4, 100).unwrap();
        assert_eq!(paths.len(), 81);
        assert_eq!(paths[0], "YEAR=2010 GPSWEEK=1594");
        assert_eq!(paths[80], "YEAR=2012 GPSWEEK=1673");
    }

    // One test per keyword. Time A is 2004-03-05 07:48:37.5, hand worked from the
    // RTKLIB-EX source. Day of year: 31 + 29 (2004 is a leap year) + 5 = 65. GPS week:
    // days from the GPS origin 1980-01-06 to 2004-03-05 are 24*365 + 6 leap days + 59 =
    // 8825; 8825 = 1260*7 + 5.
    const TIME_A: [f64; 6] = [2004.0, 3.0, 5.0, 7.0, 48.0, 37.5];
    // Time B is 2004-03-05 11:15:00: it tells the step keywords from the plain ones.
    const TIME_B: [f64; 6] = [2004.0, 3.0, 5.0, 11.0, 15.0, 0.0];

    #[test]
    fn keyword_year_4_digits() {
        // four digits
        assert_eq!(one("%Y", TIME_A), "2004");
    }

    #[test]
    fn keyword_year_2_digits() {
        // two digits of the year modulo 100: 2004 gives "04", not "4"
        assert_eq!(one("%y", TIME_A), "04");
    }

    #[test]
    fn keyword_month() {
        // two digits
        assert_eq!(one("%m", TIME_A), "03");
    }

    #[test]
    fn keyword_day_of_month() {
        // two digits
        assert_eq!(one("%d", TIME_A), "05");
    }

    #[test]
    fn keyword_hour() {
        // two digits
        assert_eq!(one("%h", TIME_A), "07");
    }

    #[test]
    fn keyword_minute() {
        // two digits
        assert_eq!(one("%M", TIME_A), "48");
    }

    #[test]
    fn keyword_second_floor() {
        // the whole part of the second: 37.5 gives "37"
        assert_eq!(one("%S", TIME_A), "37");
    }

    /// Known difference KD-KW4 (module doc): the end of a day with a fraction of 1 -
    /// 2^-40 s (exact in binary), where C rounds the sums of `%D` and `%n` up to the
    /// next day; each case differs from C, and the expected values follow the rule of
    /// this crate. Values by hand: the day of week is whole seconds since the Sunday
    /// 00:00:00 div 86400; the day of year is whole seconds since January 1 div 86400,
    /// plus 1. 2010-12-25 is a Saturday (day 6, day of year 359), 2010-12-31 a Friday
    /// (5, 365), 2012-12-31 a Monday of a leap year (1, 366), 2010-12-22 a Wednesday (3,
    /// 356). C gives `%D` and `%n` 7 and 360, 6 and 366, 2 and 367, 4 and 357 for the
    /// same times.
    #[test]
    fn day_keywords_come_from_the_whole_second() {
        let fraction = 1.0 - 2.0_f64.powi(-40);
        let path = "%Y%m%d%h%M%S_%W%D_%n";
        let cases = [
            ([2010.0, 12.0, 25.0], "20101225235959_16156_359"),
            ([2010.0, 12.0, 31.0], "20101231235959_16165_365"),
            ([2012.0, 12.0, 31.0], "20121231235959_17211_366"),
            ([2010.0, 12.0, 22.0], "20101222235959_16153_356"),
        ];
        for (day, expected) in cases {
            let whole = time([day[0], day[1], day[2], 23.0, 59.0, 59.0]);
            let near_end = Time::from_parts(whole.secs(), fraction).unwrap();
            let text = replace_keywords(path, &with_time(near_end)).unwrap();
            assert_eq!(text, expected);
        }
    }

    /// Known difference KD-KW4 (module doc): a span that starts and ends in the last
    /// 2^-40 s before the end of a day; the expected value follows the rule of this
    /// crate. By hand: the time is in the day 2010-12-22, step one day, so the first
    /// time is 2010-12-22 00:00:00 and the list is that day. C rounds the time of week
    /// of the start up to the next day, so its first time is after the end and its list
    /// is empty (KD-KW4).
    #[test]
    fn a_span_inside_the_band_keeps_the_step_of_its_start() {
        let fraction = 1.0 - 2.0_f64.powi(-40);
        let whole = time([2010.0, 12.0, 22.0, 23.0, 59.0, 59.0]);
        let t = Time::from_parts(whole.secs(), fraction).unwrap();
        let paths = replace_keywords_span("%Y%m%d", t, t, "", "", 10).unwrap();
        assert_eq!(paths, ["20101222"]);
    }

    /// Day of year outside the years 1970 to 2099 that C handles: C counts from time 0.
    /// By hand: 2100-01-01 is 47482 days after 1970-01-01 (130 years of 365 days and 32
    /// leap days, 1972 to 2096), so its 12:00 gives floor(47482.5) + 1, 47483. The time
    /// 1969-12-31 12:00 is half a day before time 0 (C gives the year 1970 there), so
    /// floor(-0.5) + 1 = 0.
    #[test]
    fn day_of_year_outside_the_c_years_counts_from_time_0() {
        let noon_2100 = Time::from_parts(4_102_488_000, 0.0).unwrap();
        assert_eq!(
            replace_keywords("%n", &with_time(noon_2100)).unwrap(),
            "47483"
        );
        let noon_1969 = Time::from_parts(-43_200, 0.0).unwrap();
        assert_eq!(
            replace_keywords("%n", &with_time(noon_1969)).unwrap(),
            "000"
        );
    }

    /// A span whose start has the fraction 1.0 at 2010-12-22 23:59:59, the whole second
    /// 2010-12-23 00:00:00 (KD-KW3). By hand: the first time is 2010-12-23 00:00:00,
    /// equal to the end, so the list is that day only. C gives the same: the time of
    /// week of the start is 345599 + 1.0, exactly 345600. This is a case of KD-KW3 where
    /// the result is that of C.
    #[test]
    fn a_span_start_with_the_fraction_1_begins_at_the_next_second() {
        let whole = time([2010.0, 12.0, 22.0, 23.0, 59.0, 59.0]);
        let t = Time::from_parts(whole.secs(), 1.0).unwrap();
        let paths = replace_keywords_span("%Y%m%d", t, t, "", "", 10).unwrap();
        assert_eq!(paths, ["20101223"]);
    }

    #[test]
    fn keyword_second_60_takes_the_next_second() {
        // Known difference KD-KW3 (module doc): fraction 1.0 at 23:59:59 is calendar
        // second 60.0 (the precondition assert, as C); C prints "60" for `%S`, so the
        // assert of the text `20110101000000_001_16166` differs from C. Expected: by hand,
        // by the rule of this library. Fraction 0.5 keeps 59, as C. The assert of `16160`
        // differs from C too (see the week end below).
        //
        // Week end: 2010-12-25 23:59:59 plus 1.0 is 2010-12-26, day 0 of GPS week 1616.
        // Without the carry the text would be `16157` (time of week 604800.0).
        let base = time([2010.0, 12.0, 31.0, 23.0, 59.0, 59.0]);
        let t = Time::from_parts(base.secs(), 1.0).unwrap();
        assert_eq!(t.to_calendar().into_array()[5], 60.0);
        assert_eq!(
            replace_keywords("%Y%m%d%h%M%S_%n_%W%D", &with_time(t)).unwrap(),
            "20110101000000_001_16166"
        );
        assert_eq!(
            one("%Y%m%d%h%M%S", [2010.0, 12.0, 31.0, 23.0, 59.0, 59.5]),
            "20101231235959"
        );
        let s = Time::from_parts(time([2010.0, 12.0, 25.0, 23.0, 59.0, 59.0]).secs(), 1.0).unwrap();
        assert_eq!(replace_keywords("%W%D", &with_time(s)).unwrap(), "16160");
    }

    #[test]
    fn keyword_day_of_year() {
        // three digits
        assert_eq!(one("%n", TIME_A), "065");
    }

    #[test]
    fn keyword_gps_week() {
        // four digits
        assert_eq!(one("%W", TIME_A), "1260");
    }

    #[test]
    fn keyword_day_of_gps_week() {
        // the day of the GPS week: 2004-03-05 is day 5
        assert_eq!(one("%D", TIME_A), "5");
    }

    #[test]
    fn keyword_hour_code() {
        // the letter `a` plus the hour: hour 7 gives 'h'
        assert_eq!(one("%H", TIME_A), "h");
    }

    #[test]
    fn keyword_hour_3_steps() {
        // the hour rounded down to a multiple of 3: 7 gives 06, 11 gives 09
        assert_eq!(one("%ha", TIME_A), "06");
        assert_eq!(one("%ha", TIME_B), "09");
    }

    #[test]
    fn keyword_hour_6_steps() {
        // the hour rounded down to a multiple of 6: 7 gives 06, 11 gives 06
        assert_eq!(one("%hb", TIME_A), "06");
        assert_eq!(one("%hb", TIME_B), "06");
    }

    #[test]
    fn keyword_hour_12_steps() {
        // the hour rounded down to a multiple of 12: 7 gives 00, 11 gives 00, 13 gives
        // 12
        assert_eq!(one("%hc", TIME_A), "00");
        assert_eq!(one("%hc", TIME_B), "00");
        let late = [2004.0, 3.0, 5.0, 13.0, 0.0, 0.0];
        assert_eq!(one("%hc", late), "12");
    }

    #[test]
    fn keyword_minute_15_steps() {
        // the minute rounded down to a multiple of 15: 48 gives 45, 15 gives 15
        assert_eq!(one("%t", TIME_A), "45");
        assert_eq!(one("%t", TIME_B), "15");
    }

    #[test]
    fn keyword_rover_and_base() {
        // every `%r` and `%b` is replaced
        let mut values = KeywordValues {
            rover: "ROV".to_string(),
            base: "BS".to_string(),
            ..KeywordValues::default()
        };
        assert_eq!(
            replace_keywords("%r-%b-%r-%b", &values).unwrap(),
            "ROV-BS-ROV-BS"
        );
        // empty name: the keyword stays
        values.rover.clear();
        assert_eq!(replace_keywords("%r-%b", &values).unwrap(), "%r-BS");
    }

    #[test]
    fn hour_keywords_keep_c_order() {
        // `%ha` is replaced before `%h`: "%ha%h" at hour 7 is "06" then "07". With the
        // other order `%h` would give "07a07".
        assert_eq!(one("%ha%h", TIME_A), "0607");
    }

    #[test]
    fn rover_text_is_searched_by_time_keywords() {
        // `%r` is replaced before the time keywords, so a `%d` that the rover text
        // carries is replaced too.
        let values = KeywordValues {
            rover: "r%d".to_string(),
            ..with_time(time(TIME_A))
        };
        assert_eq!(replace_keywords("%r", &values).unwrap(), "r05");
    }

    /// Known difference KD-KW2 (module doc): a time keyword and no time is an error here;
    /// C gives the status -1. The `has_time_keyword` asserts have no result of RTKLIB-EX:
    /// C has no such function.
    #[test]
    fn time_keyword_without_time_is_error() {
        // a time keyword and no time: an error
        let values = KeywordValues::default();
        // The 15 keywords of C, written out here, not taken from the code under test.
        let c_keywords = [
            "%ha", "%hb", "%hc", "%Y", "%y", "%m", "%d", "%h", "%M", "%S", "%n", "%W", "%D", "%H",
            "%t",
        ];
        for keyword in c_keywords {
            let result = replace_keywords(keyword, &values);
            assert!(
                matches!(result, Err(Error::PathKeyword { .. })),
                "{keyword}"
            );
            assert!(has_time_keyword(keyword), "{keyword}");
        }
        // a rover text with a time keyword also counts: the test runs after the rover
        // step
        let values = KeywordValues {
            rover: "%Y".to_string(),
            ..KeywordValues::default()
        };
        assert!(replace_keywords("%r", &values).is_err());
    }

    #[test]
    fn replacement_text_holds_its_pattern() {
        // The search goes on after the match in the source, so a rover text `%r` is not
        // searched again: "x_%r" stays "x_%r".
        let values = KeywordValues {
            rover: "%r".to_string(),
            ..KeywordValues::default()
        };
        assert_eq!(replace_keywords("x_%r", &values).unwrap(), "x_%r");
    }

    #[test]
    fn span_step_by_keyword() {
        // By hand from the RTKLIB-EX source (read): `%M` or `%t` gives step 900 s, `%h`
        // or `%H` gives 3600 s. The text of `%H` is the letter `a` plus the hour (10 is
        // `k`). A step of one day would give one path in each case.
        let span = |path, from: [f64; 6], to: [f64; 6]| {
            replace_keywords_span(path, time(from), time(to), "", "", 100).unwrap()
        };
        let a = [2004.0, 3.0, 5.0, 10.0, 0.0, 0.0];
        let b = [2004.0, 3.0, 5.0, 10.0, 30.0, 0.0];
        let c = [2004.0, 3.0, 5.0, 12.0, 0.0, 0.0];
        assert_eq!(span("%t", a, b), ["00", "15", "30"]);
        assert_eq!(span("%M", a, b), ["00", "15", "30"]);
        assert_eq!(span("%h", a, c), ["10", "11", "12"]);
        assert_eq!(span("%H", a, c), ["k", "l", "m"]);
    }

    #[test]
    fn path_without_time_keyword_is_unchanged() {
        // no `%`, or only `%r`, `%b` and unknown ones
        let values = KeywordValues::default();
        assert_eq!(replace_keywords("plain.obs", &values).unwrap(), "plain.obs");
        assert_eq!(
            replace_keywords("%r_%b_%a_%%", &values).unwrap(),
            "%r_%b_%a_%%"
        );
        assert!(!has_time_keyword("%r_%b_%a_%%"));
    }
}
