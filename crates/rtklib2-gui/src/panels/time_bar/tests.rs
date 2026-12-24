//! Tests of the texts, the range and the strip of the time bar, on made-up times.

use super::*;
use crate::cursor::FileEpochs;

fn midnight() -> Time {
    Time::from_gps_week(1316, 518_400.0).expect("a time")
}

fn file(times: &[f64]) -> FileEpochs<'_> {
    FileEpochs {
        midnight: midnight(),
        times,
        step_s: Some(1.0),
    }
}

#[test]
fn there_is_a_range_from_two_moments_on() {
    assert!(range(&[]).is_none());
    assert!(range(&[&file(&[5.0])]).is_none());
    assert!(range(&[&file(&[5.0]), &file(&[5.0])]).is_none());
    assert!(range(&[&file(&[5.0]), &file(&[9.0])]).is_some());
    assert!(range(&[&file(&[0.0, 1.0])]).is_some());
}

// 1316 weeks and 518,400 s after the start of GPS time is 2005-04-02 00:00:00.
#[test]
fn the_text_of_a_time_has_its_date_over_more_than_one_day() {
    let time = midnight() + 43_452.0;
    assert_eq!(full_text(time), "2005-04-02 12:04:12.0 GPST");
    assert_eq!(short_text(time, false), "12:04:12.0");
    assert_eq!(short_text(time, true), "2005-04-02 12:04:12.0");
    let one_day = range(&[&file(&[0.0, 100.0])]).expect("a range");
    assert!(!days(&one_day));
    let over = range(&[&file(&[0.0, 100.0]), &file(&[90_000.0])]).expect("a range");
    assert!(days(&over));
}
