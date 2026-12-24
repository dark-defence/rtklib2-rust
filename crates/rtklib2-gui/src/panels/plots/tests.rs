//! Tests of the time axis. The expected labels are written by hand from the list of
//! steps: the shortest step that gives one label at least 96 points of the width.

use super::*;

/// The labels of an axis from 0 to `span` seconds on `width` points.
fn labels(span: f64, width: f64, days: bool) -> Vec<String> {
    let base = span / width * 8.0;
    let step = step_for(base * 96.0 / 8.0);
    time_marks((0.0, span), step)
        .iter()
        .map(|mark| time_label(mark.value, step, days))
        .collect()
}

#[test]
fn the_labels_of_the_time_axis() {
    let seconds: Vec<String> = (0..=10).map(|s| format!("00:00:{s:02}")).collect();
    assert_eq!(labels(10.0, 960.0, false), seconds);
    let half_minutes: Vec<String> = (0..=10)
        .map(|k| format!("00:{:02}:{:02}", k / 2, k % 2 * 30))
        .collect();
    assert_eq!(labels(300.0, 960.0, false), half_minutes);
    assert_eq!(
        labels(10_800.0, 960.0, false),
        [
            "00:00", "00:30", "01:00", "01:30", "02:00", "02:30", "03:00"
        ]
    );
    let two_hours: Vec<String> = (0..=10).map(|k| format!("{:02}:00", 2 * k)).collect();
    assert_eq!(labels(72_000.0, 960.0, false), two_hours);
    assert_eq!(
        labels(259_200.0, 960.0, true),
        [
            "1 00:00", "1 12:00", "2 00:00", "2 12:00", "3 00:00", "3 12:00", "4 00:00"
        ]
    );
}

#[test]
fn a_step_past_the_list_is_the_last_one_doubled() {
    assert_eq!(step_for(0.001), 1.0);
    assert_eq!(step_for(15.0), 15.0);
    assert_eq!(step_for(15.5), 30.0);
    assert_eq!(step_for(432_001.0), 864_000.0);
    assert_eq!(step_for(2_000_000.0), 3_456_000.0);
}

#[test]
fn marks_and_labels_before_the_first_midnight() {
    let marks: Vec<f64> = time_marks((-7_000.0, 1.0), 3_600.0)
        .iter()
        .map(|mark| mark.value)
        .collect();
    assert_eq!(marks, [-3_600.0, 0.0]);
    assert_eq!(time_label(-3_600.0, 3_600.0, true), "0 23:00");
}
