//! The time bar under the views Map and Plots: the steps, the slider with its strip of
//! solution types, the button **Live** and the time of the moment. It moves the
//! [`TimeCursor`] of the program over the times of the layers that the caller gives.

use rtklib2_core::time::Time;

use crate::cursor::Epochs;
use crate::time_scale::TimeScale;

#[cfg(test)]
mod tests;

/// The scale of the slider for `layers`; `None` when they hold fewer than two moments.
pub(crate) fn range(layers: &[&dyn Epochs]) -> Option<TimeScale> {
    let spans: Vec<[Time; 2]> = layers.iter().filter_map(|layer| layer.span()).collect();
    TimeScale::new(&spans)
}

/// The whole text of a time, to 0.1 s.
pub(crate) fn full_text(time: Time) -> String {
    format!("{} GPST", time.format(1).replace('/', "-"))
}

/// Whether the layers lie on more than one day.
pub(crate) fn days(scale: &TimeScale) -> bool {
    let date = |time: Time| {
        let [year, month, day, ..] = time.to_calendar().into_array();
        [year, month, day]
    };
    match scale.pieces() {
        [first, .., last] => date(first.span[0]) != date(last.span[1]),
        [only] => date(only.span[0]) != date(only.span[1]),
        [] => false,
    }
}

/// The time of a moment, with its date when `days`, without the name of the time system.
pub(crate) fn short_text(time: Time, days: bool) -> String {
    let text = time.format(1).replace('/', "-");
    match text.split_once(' ') {
        Some((_, of_day)) if !days => of_day.to_owned(),
        _ => text,
    }
}
