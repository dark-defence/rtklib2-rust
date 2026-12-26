//! The expected lists and times are worked out by hand from the rules of the module.
//! Each assert message starts with the id of its check; search the id in this file to
//! find the check.

use super::*;
use crate::satellites::Satellites;
use crate::satellites::tests::{at_clock, nav_sat};

fn start() -> Time {
    at_clock(10, 0, 0.0)
}

/// A message of one satellite; its signal tells the messages apart.
fn message(signal: u8) -> NavSat {
    nav_sat(&[(0, 5, signal, true)])
}

/// Messages at these seconds after [`start`], each with its second as signal.
fn fed(seconds: &[u32]) -> Past {
    let mut past = Past::new();
    for &second in seconds {
        let signal = u8::try_from(second % 200).expect("small");
        past.add(start() + f64::from(second), &message(signal + 1));
    }
    past
}

/// The first and the last time of each list, in seconds after [`start`].
fn lists(past: &Past) -> Vec<(f64, f64)> {
    let lists = past.lists.iter();
    lists
        .map(|list| (list.time - start(), list.last - start()))
        .collect()
}

/// A message each second from 0 to 25, then one at 60.
fn with_gap() -> Past {
    let mut seconds: Vec<u32> = (0..=25).collect();
    seconds.push(60);
    fed(&seconds)
}

#[test]
fn p1_a_list_starts_every_ten_seconds() {
    let past = with_gap();
    let expected = [(0.0, 9.0), (10.0, 19.0), (20.0, 25.0), (60.0, 60.0)];
    assert_eq!(lists(&past), expected, "P1");
    let signals = past.lists.iter().map(|list| list.entries[0].cno_dbhz);
    assert!(signals.eq([1, 11, 21, 61]), "P1 the message of the list");
}

/// The signal, the time of the places and the age at the moment `second`.
fn asked(past: &Past, second: f64) -> Option<(u8, f64, bool)> {
    let satellites = Satellites::new();
    let at = Some(start() + second);
    let found = SkyAt::of(past, &satellites, None, at, false, Instant::now())?;
    let time = found.time.expect("a time") - start();
    Some((found.entries[0].cno_dbhz, time, found.stale))
}

#[test]
fn p2_a_moment_has_the_list_before_it_and_stands_still_in_a_gap() {
    let past = with_gap();
    assert_eq!(asked(&past, -1.0), None, "P2 before the first");
    for (at, signal, time, stale) in [
        (0.0, 1, 0.0, false),
        (9.0, 1, 9.0, false),
        (10.0, 11, 10.0, false),
        (25.0, 21, 25.0, false),
        (28.0, 21, 28.0, false),
        (29.0, 21, 28.0, true),
        (59.0, 21, 28.0, true),
        (60.0, 61, 60.0, false),
    ] {
        assert_eq!(asked(&past, at), Some((signal, time, stale)), "P2 {at}");
    }
}

#[test]
fn p3_a_list_a_little_after_the_moment_is_that_of_the_moment() {
    let past = with_gap();
    let signal = |at| asked(&past, at).map(|found| found.0);
    assert_eq!(signal(9.995), Some(11), "P3 5 ms before");
    assert_eq!(signal(9.98), Some(1), "P3 20 ms before");
}

#[test]
fn p4_after_a_step_back_the_later_lists_go() {
    let mut past = with_gap();
    past.add(start() + 40.0, &message(9));
    let expected = [(0.0, 9.0), (10.0, 19.0), (20.0, 25.0), (40.0, 40.0)];
    assert_eq!(lists(&past), expected, "P4 back to 40");
    let mut past = fed(&(0..=25).collect::<Vec<_>>());
    past.add(start() + 18.0, &message(9));
    assert_eq!(lists(&past), [(0.0, 9.0), (10.0, 18.0)], "P4 back to 18");
}

#[test]
fn p5_a_day_of_lists_stays_small() {
    let many: Vec<(u8, u8, u8, bool)> = (1..=40).map(|sv| (0, sv, 40, true)).collect();
    let sat = nav_sat(&many);
    let mut past = Past::new();
    let mut time = start();
    for _ in 0..25 * 360 {
        past.add(time, &sat);
        time = time + LIST_STEP_S;
    }
    let newest = past.lists.back().expect("lists").time;
    let oldest = past.lists.front().expect("lists").time;
    assert!(newest - oldest <= PAST_MAX_S, "P5 age");
    let day_less_a_minute_s = 23.0 * 3600.0 + 59.0 * 60.0;
    assert!(newest - oldest >= day_less_a_minute_s, "P5 a day stays");
    assert!(past.lists.len() <= 8_641, "P5 count {}", past.lists.len());
    let bytes: usize = past
        .lists
        .iter()
        .map(|list| size_of::<List>() + size_of_val(&*list.entries))
        .sum();
    assert_eq!(sat.satellites.len(), 40, "P5 bench");
    assert!(bytes < 6_000_000, "P5 bytes {bytes}");
    println!("P5 bytes of a day: {bytes}");
}

#[test]
fn p6_the_time_of_week_goes_on_over_the_end_of_the_week() {
    let near = Time::from_gps_week(2440, 604_799.0).expect("a time");
    let week_end = crate::recording_clock::time_of_week(604_799_000, near).expect("a time");
    let next = crate::recording_clock::time_of_week(0, week_end).expect("a time");
    assert!(
        (next - week_end - 1.0).abs() < 1e-9,
        "P6 {}",
        next - week_end
    );
}

#[test]
fn p23_a_store_that_keeps_nothing_stays_empty() {
    let mut past = Past::none();
    past.add(start(), &message(9));
    assert!(
        past.lists.is_empty() && past.emptied().lists.is_empty(),
        "P23"
    );
    let mut again = past.emptied();
    again.add(start(), &message(9));
    assert!(again.lists.is_empty(), "P23 emptied keeps nothing");
}
