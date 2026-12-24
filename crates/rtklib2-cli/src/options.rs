//! Helpers of the options of the commands: the error type, the values of an option,
//! numbers and a date with a time of day.

use std::fmt;

use rtklib2_core::time::{CalendarFields, Time};

/// Index of the hour in a date of six fields.
const TIME_FIELD: usize = 3;

/// An error of the options. Holds the message.
#[derive(Debug, PartialEq)]
pub(crate) struct OptionError(pub(crate) String);

impl OptionError {
    /// An option with no value.
    pub(crate) fn missing_value(name: &str) -> Self {
        Self(format!("option needs a value: {name}"))
    }
}

impl fmt::Display for OptionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The value of the option at `args[*index]`; moves `index` to the value.
pub(crate) fn value<'a>(args: &'a [String], index: &mut usize) -> Result<&'a str, OptionError> {
    match args.get(*index + 1) {
        Some(text) => {
            *index += 1;
            Ok(text)
        }
        None => Err(OptionError::missing_value(&args[*index])),
    }
}

/// A whole number of ASCII digits. RTKLIB-EX reads these options by their leading
/// digits and also takes a sign, blanks before the number and text after it; here such
/// a text is an option error (KD-CL1 of `str2str.rs`, KD-CB1 of `convbin/mod.rs`,
/// KD-RX1 of `rnx2rtkp/mod.rs`).
pub(crate) fn number<T: std::str::FromStr>(name: &str, text: &str) -> Result<T, OptionError> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match text.parse::<T>() {
        Ok(number) if digits => Ok(number),
        _ => Err(OptionError(format!(
            "value of {name} is not a whole number: {text}"
        ))),
    }
}

/// The number that `text` holds, for the option `name`.
pub(crate) fn real(name: &str, text: &str) -> Result<f64, OptionError> {
    match text.parse::<f64>() {
        Ok(number) if number.is_finite() => Ok(number),
        _ => Err(OptionError(format!(
            "value of {name} is not a number: {text}"
        ))),
    }
}

/// Reads the numbers of `text`, split at `separator`, into `fields` from its start;
/// the other fields keep their value.
fn fill_numbers(
    name: &str,
    text: &str,
    separator: char,
    fields: &mut [f64],
) -> Result<(), OptionError> {
    let mut texts = text.split(separator);
    for (field, piece) in fields.iter_mut().zip(&mut texts) {
        *field = real(name, piece)?;
    }
    Ok(())
}

/// The `N` values of the option at `args[*index]` (`N` more arguments are needed);
/// moves `index` to the last value.
pub(crate) fn values<'a, const N: usize>(
    args: &'a [String],
    index: &mut usize,
) -> Result<[&'a str; N], OptionError> {
    let Some(texts) = args.get(*index + 1..*index + 1 + N) else {
        return Err(OptionError::missing_value(&args[*index]));
    };
    *index += N;
    Ok(std::array::from_fn(|field| texts[field].as_str()))
}

/// The time of the two values of `-ts` or `-te`: the date `y/m/d` and the time of day
/// `h:m:s`. A field that the texts leave out keeps its value in `date`.
pub(crate) fn read_time(
    name: &str,
    date_text: &str,
    time_text: &str,
    date: &mut [f64; 6],
) -> Result<Time, OptionError> {
    let error = || {
        OptionError(format!(
            "value of {name} is not a time: {date_text} {time_text}"
        ))
    };
    let (day, hour) = date.split_at_mut(TIME_FIELD);
    fill_numbers(name, date_text, '/', day).map_err(|_| error())?;
    fill_numbers(name, time_text, ':', hour).map_err(|_| error())?;
    if date_text.split('/').count() > day.len() || time_text.split(':').count() > hour.len() {
        return Err(error());
    }
    Time::from_calendar(CalendarFields::from_raw(*date)).map_err(|_| error())
}
