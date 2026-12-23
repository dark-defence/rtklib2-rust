//! The view Plots: its time axis.

use egui_plot::GridMark;

#[cfg(test)]
mod tests;

/// The steps of the time axis, in s: seconds, minutes, hours and days. Longer steps are
/// the last one doubled.
const STEPS_S: [f64; 20] = [
    1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1_800.0, 3_600.0, 7_200.0,
    10_800.0, 21_600.0, 43_200.0, 86_400.0, 172_800.0, 432_000.0,
];

const MINUTE_S: f64 = 60.0;
const HOUR_S: f64 = 3_600.0;
const DAY_S: f64 = 86_400.0;

/// The shortest step of the list that is at least `least` seconds.
fn step_for(least: f64) -> f64 {
    let mut step = STEPS_S[STEPS_S.len() - 1];
    if let Some(&found) = STEPS_S.iter().find(|&&step| step >= least) {
        return found;
    }
    while step < least {
        step *= 2.0;
    }
    step
}

/// The marks of the time axis at the multiples of `step` in `bounds`, in s.
fn time_marks(bounds: (f64, f64), step: f64) -> Vec<GridMark> {
    let first = (bounds.0 / step).ceil() as i64;
    let last = (bounds.1 / step).floor() as i64;
    (first..=last)
        .map(|k| GridMark {
            value: k as f64 * step,
            step_size: step,
        })
        .collect()
}

/// The label of `seconds` after midnight of the first day on an axis with marks `step`
/// apart: `HH:MM`, or `HH:MM:SS` for steps under a minute; `days` puts the number of the
/// day before it, 1 for the first day.
fn time_label(seconds: f64, step: f64, days: bool) -> String {
    let of_day = seconds.rem_euclid(DAY_S).round() % DAY_S;
    let hours = (of_day / HOUR_S).floor();
    let minutes = ((of_day % HOUR_S) / MINUTE_S).floor();
    let mut label = format!("{hours:02.0}:{minutes:02.0}");
    if step < MINUTE_S {
        label = format!("{label}:{:02.0}", of_day % MINUTE_S);
    }
    if days {
        let day = (seconds / DAY_S).floor() + 1.0;
        label = format!("{day:.0} {label}");
    }
    label
}
