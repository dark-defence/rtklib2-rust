//! Tests of the axes. The expected steps and labels are written by hand: the
//! shortest step of the list that gives one label its room on screen.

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

// The least step: the range of the values times 18 points over the height of
// the plot.
#[test]
fn a_value_step_is_one_two_or_five_times_a_power_of_ten() {
    for (least, step) in [
        (0.000_036, 0.000_05),
        (0.000_2, 0.000_2),
        (0.001, 0.001),
        (0.001_01, 0.002),
        (0.31, 0.5),
        (0.6, 1.0),
        (3.4, 5.0),
        (5.1, 10.0),
        (180_000.0, 200_000.0),
        (1_800_000.0, 2_000_000.0),
    ] {
        let got = value_step(least);
        assert!((got - step).abs() <= step * 1e-12, "{least}: {got}");
    }
}

#[test]
fn a_value_label_has_the_decimals_of_its_step_and_no_minus_zero() {
    for (value, step, label) in [
        (0.0, 1.0, "0"),
        (-0.0, 0.5, "0.0"),
        (-1e-12, 0.02, "0.00"),
        (-1.5, 0.5, "-1.5"),
        (0.25, 0.05, "0.25"),
        (7.0, 1.0, "7"),
        (40.0, 10.0, "40"),
        // A range without 0, and one of 2 mm.
        (12_345.678, 0.000_5, "12345.6780"),
        (12.002, 0.001, "12.002"),
        (-0.001, 0.000_5, "-0.0010"),
        (-1_000_000.0, 200_000.0, "-1000000"),
    ] {
        assert_eq!(tick_label(value, step), label, "{value} {step}");
    }
}

// Digits of 8 points and marks of 18 points at 0.001 m: labels as
// "-2.000" are 48 points wide and 8 points apart, so they need 56
// points, 0.0031 m: the step 0.005 m. Labels as "-2000000" (64 and 8
// points) at 1e5 m for 18 points need 4e5 m: the step 5e5 m.
#[test]
fn a_step_of_a_square_plot_holds_the_widest_label() {
    assert_eq!(square_step(0.001, 2.0, 8.0), 0.005);
    assert_eq!(square_step(1e5, 2e6, 8.0), 5e5);
}

#[test]
fn one_point_outside_a_ground_plot_is_said_in_the_singular() {
    assert_eq!(scatter::outside_text(1), "1 point outside");
    assert_eq!(scatter::outside_text(2), "2 points outside");
}
