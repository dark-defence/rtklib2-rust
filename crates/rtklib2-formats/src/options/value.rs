//! The value of a key from the bytes of an option file, and the text of a number.

use super::table::{Kind, Row};
use super::{MAX_LINE_BYTES, OptionValue};
use rtklib2_core::sat::Satellite;
use std::collections::BTreeMap;

/// Levels of a signal strength mask: one for each 10 degrees of elevation.
const MASK_LEVELS: usize = 9;

/// Separator of the fields of a mask.
const MASK_SEPARATOR: u8 = b',';

/// Width of the name column of a written line; the name of each key fits.
const NAME_WIDTH: usize = 18;

/// Smallest decimal exponent that a number is written without an exponent.
const PLAIN_FIRST_EXPONENT: i32 = -4;

/// Smallest decimal exponent that is written with an exponent again.
const PLAIN_END_EXPONENT: i32 = 15;

/// What the reader makes of a value.
pub(super) enum Reading {
    /// The value that the text says.
    Plain(OptionValue),
    /// A value that the reader guessed from the text, or a part of it.
    Guessed(OptionValue),
    /// No value: the text cannot be used.
    Refused,
}

impl Reading {
    fn new(value: OptionValue, plain: bool) -> Reading {
        if plain {
            Reading::Plain(value)
        } else {
            Reading::Guessed(value)
        }
    }
}

/// The default value of a row.
pub(super) fn default_value(row: &Row) -> OptionValue {
    match row.kind {
        Kind::Integer(number) => OptionValue::Integer(number),
        Kind::Number(number) => OptionValue::Number(number),
        Kind::Text => {
            let (text, _) = normal_text(row.name, b"").unwrap_or_default();
            OptionValue::Text(text)
        }
        Kind::Choice(number) => {
            let name = words(row.comment)
                .find(|(entry, _)| *entry == number)
                .map_or("", |(_, name)| name);
            OptionValue::Choice { number, name }
        }
    }
}

/// The value of a row from the bytes after `=`, with no byte at the end that the
/// reader cuts.
pub(super) fn read_value(row: &Row, text: &[u8]) -> Reading {
    match row.kind {
        Kind::Integer(_) => {
            // Many files hold `off` as the sum of tide corrections.
            let off = row.name == "pos1-tidecorr" && text == b"off";
            match integer(text) {
                Some((number, whole)) => Reading::new(OptionValue::Integer(number), whole || off),
                None => Reading::Refused,
            }
        }
        Kind::Number(_) => match number(text) {
            Some((number, whole)) => Reading::new(OptionValue::Number(number), whole),
            None => Reading::Refused,
        },
        Kind::Text => match normal_text(row.name, text) {
            Some((value, plain)) => Reading::new(OptionValue::Text(value), plain),
            None => Reading::Refused,
        },
        Kind::Choice(_) => choice(row.comment, text),
    }
}

/// The value of a row from a text that [`super::OptionSet::set`] takes, or the reason
/// why it does not.
pub(super) fn strict_value(row: &Row, text: &str) -> Result<OptionValue, &'static str> {
    if text.contains('#') {
        return Err("value holds '#'");
    }
    if text.chars().any(|c| c.is_control() && c != '\t') {
        return Err("value holds a control character");
    }
    if text.ends_with([' ', '\t']) {
        return Err("value ends with a blank");
    }
    if row.name.len().max(NAME_WIDTH) + " =".len() + text.len() > MAX_LINE_BYTES {
        return Err("value is too long");
    }
    let number_kind = matches!(row.kind, Kind::Integer(_) | Kind::Number(_));
    if number_kind && text.starts_with([' ', '\t']) {
        return Err("value starts with a blank");
    }
    match read_value(row, text.as_bytes()) {
        // `off` is a guess for a number that `set` does not take.
        Reading::Plain(_) if number_kind && text.parse::<f64>().is_err() => {
            Err("value is not a number")
        }
        Reading::Plain(value) => Ok(value),
        Reading::Guessed(_) => Err("value is not exact"),
        Reading::Refused => Err("value cannot be used"),
    }
}

/// The words of a list `number:word,number:word`.
fn words(list: &'static str) -> impl Iterator<Item = (i32, &'static str)> {
    list.split(',').filter_map(|entry| {
        let (number, word) = entry.split_once(':')?;
        Some((number.parse().ok()?, word))
    })
}

/// A word, the beginning of a word, or the number of a word.
fn choice(list: &'static str, text: &[u8]) -> Reading {
    // Such a text runs over the entries of the list.
    if text.contains(&b',') || text.contains(&b':') {
        return Reading::Refused;
    }
    let by_word = words(list).find(|(_, word)| word.as_bytes().starts_with(text));
    let found =
        by_word.or_else(|| words(list).find(|(number, _)| number.to_string().as_bytes() == text));
    let Some((number, name)) = found else {
        return Reading::Refused;
    };
    let plain = text == name.as_bytes() || text == number.to_string().as_bytes();
    Reading::new(OptionValue::Choice { number, name }, plain)
}

/// White space of the "C" locale.
fn is_space(byte: u8) -> bool {
    byte == b' ' || (b'\t'..=b'\r').contains(&byte)
}

fn skip_spaces(text: &[u8]) -> &[u8] {
    let count = text.iter().take_while(|byte| is_space(**byte)).count();
    &text[count..]
}

/// Length of the sign at the start of a text.
fn sign_length(text: &[u8]) -> usize {
    usize::from(matches!(text.first(), Some(b'+' | b'-')))
}

/// Length of the run of digits at the start of a text.
fn digits(text: &[u8]) -> usize {
    text.iter().take_while(|byte| byte.is_ascii_digit()).count()
}

/// A whole number at the start of a text, and whether it is the whole text. No digit
/// gives 0. `None` when the number is out of range.
fn integer(text: &[u8]) -> Option<(i32, bool)> {
    let body = skip_spaces(text);
    let sign = sign_length(body);
    let count = digits(&body[sign..]);
    if count == 0 {
        return Some((0, false));
    }
    let number = str::from_utf8(&body[..sign + count]).ok()?.parse().ok()?;
    Some((number, sign + count == body.len()))
}

/// A decimal number at the start of a text, and whether it is the whole text. No digit
/// gives 0. `None` for `nan`, infinite and hexadecimal numbers and a number that is too
/// large.
fn number(text: &[u8]) -> Option<(f64, bool)> {
    let body = skip_spaces(text);
    let sign = sign_length(body);
    let after = &body[sign..];
    let starts = |word: &[u8]| {
        after
            .get(..word.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(word))
    };
    let hexadecimal = starts(b"0x")
        && after
            .get(2)
            .is_some_and(|byte| byte.is_ascii_hexdigit() || *byte == b'.');
    if starts(b"nan") || starts(b"inf") || hexadecimal {
        return None;
    }
    let whole_part = digits(after);
    let mut length = whole_part;
    let mut count = whole_part;
    if after.get(length) == Some(&b'.') {
        let fraction = digits(&after[length + 1..]);
        length += 1 + fraction;
        count += fraction;
    }
    if count == 0 {
        return Some((0.0, false));
    }
    if matches!(after.get(length), Some(b'e' | b'E')) {
        let exponent = &after[length + 1..];
        let exponent_sign = sign_length(exponent);
        let exponent_digits = digits(&exponent[exponent_sign..]);
        if exponent_digits > 0 {
            length += 1 + exponent_sign + exponent_digits;
        }
    }
    let number: f64 = str::from_utf8(&body[..sign + length]).ok()?.parse().ok()?;
    number
        .is_finite()
        .then_some((number, sign + length == body.len()))
}

