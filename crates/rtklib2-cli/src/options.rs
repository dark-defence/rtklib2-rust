//! Helpers of the options of the commands: the error type, the value of an option
//! and a whole number.

use std::fmt;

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
/// a text is an option error (KD-CL1 of `str2str.rs`, KD-CB1 of `convbin/mod.rs`).
pub(crate) fn number<T: std::str::FromStr>(name: &str, text: &str) -> Result<T, OptionError> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    match text.parse::<T>() {
        Ok(number) if digits => Ok(number),
        _ => Err(OptionError(format!(
            "value of {name} is not a whole number: {text}"
        ))),
    }
}
