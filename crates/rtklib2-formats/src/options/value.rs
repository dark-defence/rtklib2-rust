//! The value of a key from the bytes of an option file, and the text of a number.

use super::read::{before_comment, cut_end};
use super::table::{Kind, Row};
use super::{MAX_LINE_BYTES, OptionValue};
use rtklib2_core::sat::Satellite;
use std::collections::BTreeMap;

/// Levels of a signal strength mask: one for each 10 degrees of elevation.
const MASK_LEVELS: usize = 9;

/// Separator of the fields of a mask.
const MASK_SEPARATOR: u8 = b',';

/// Width of the name column of a written line; the name of each key fits.
pub(super) const NAME_WIDTH: usize = 18;

/// Longest value (bytes as UTF-8): what a written line with the longest key column
/// leaves of the longest line. A limit of this library.
pub(super) const MAX_VALUE_BYTES: usize = MAX_LINE_BYTES - NAME_WIDTH - " =".len();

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
    if String::from_utf8_lossy(text).len() > MAX_VALUE_BYTES {
        return Reading::Refused;
    }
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
    // Only what a line of a file cannot give back is refused.
    let bytes = text.as_bytes();
    if bytes.contains(&b'\n') {
        return Err("value holds a line end");
    }
    if before_comment(bytes).len() != bytes.len() {
        return Err("value holds '#' or a NUL byte");
    }
    if cut_end(bytes).len() != bytes.len() {
        return Err("value ends with a byte that a file loses");
    }
    let number_kind = matches!(row.kind, Kind::Integer(_) | Kind::Number(_));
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

/// The text of a number: the fewest digits that give the same value, plain or with an
/// exponent of two digits at least.
pub(super) fn number_text(number: f64) -> String {
    let scientific = format!("{number:e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    match exponent.parse::<i32>() {
        Ok(value) if !(PLAIN_FIRST_EXPONENT..PLAIN_END_EXPONENT).contains(&value) => {
            let sign = if value < 0 { '-' } else { '+' };
            format!("{mantissa}e{sign}{:02}", value.unsigned_abs())
        }
        _ => number.to_string(),
    }
}

/// The text that the store holds for a text value, and whether nothing was dropped or
/// guessed. `None` when the value cannot be used.
fn normal_text(name: &str, text: &[u8]) -> Option<(String, bool)> {
    if name == "pos1-exclsats" {
        Some(satellites(text))
    } else if name.starts_with("pos1-snrmask_") {
        mask(text)
    } else if name == "out-fieldsep" && text == b" " {
        Some((String::new(), true))
    } else {
        Some((String::from_utf8_lossy(text).into_owned(), true))
    }
}

/// A mask as nine levels with commas. Only the first nine fields count. `None` when a
/// field is a number that cannot be used.
fn mask(text: &[u8]) -> Option<(String, bool)> {
    let mut levels = [0.0; MASK_LEVELS];
    let fields = text.split(|byte| *byte == MASK_SEPARATOR);
    let mut plain = text.is_empty() || fields.clone().count() == MASK_LEVELS;
    let mut used = 0;
    for field in fields.filter(|field| !field.is_empty()) {
        let trimmed = field.trim_ascii_end();
        // A later field is no level, so it is not judged.
        if used < MASK_LEVELS {
            let (level, whole) = number(trimmed)?;
            plain &= whole;
            levels[used] = level;
            used += 1;
        }
    }
    plain &= text.is_empty() || used == MASK_LEVELS;
    let levels: Vec<String> = levels.iter().map(|level| number_text(*level)).collect();
    Some((levels.join(","), plain))
}

/// A satellite list in the order of the satellites, each once, `+` before an included
/// one. The last word of a satellite counts.
fn satellites(text: &[u8]) -> (String, bool) {
    let mut list = BTreeMap::new();
    let mut plain = true;
    for word in text
        .split(|byte| *byte == b' ')
        .filter(|word| !word.is_empty())
    {
        let (included, id) = match word.strip_prefix(b"+") {
            Some(id) => (true, id),
            None => (false, word),
        };
        match satellite(id) {
            Some((satellite, whole)) => {
                plain &= whole & list.insert(satellite, included).is_none();
            }
            None => plain = false,
        }
    }
    let list: Vec<String> = list
        .iter()
        .map(|(satellite, included)| {
            let sign = if *included { "+" } else { "" };
            format!("{sign}{satellite}")
        })
        .collect();
    (list.join(" "), plain)
}

/// The satellite at the start of a word, and whether it is the whole word: a PRN
/// number, or a system letter and a number.
fn satellite(word: &[u8]) -> Option<(Satellite, bool)> {
    let body = skip_spaces(word);
    let (letter, body) = match body.first() {
        Some(byte) if byte.is_ascii_digit() || matches!(byte, b'+' | b'-') => (None, body),
        _ => {
            let (letter, rest) = word.split_first()?;
            (Some(char::from(*letter)), skip_spaces(rest))
        }
    };
    let sign = sign_length(body);
    let count = digits(&body[sign..]);
    if count == 0 || body.first() == Some(&b'-') {
        return None;
    }
    let number = str::from_utf8(&body[sign..sign + count]).ok()?;
    let id = match letter {
        Some(letter) => format!("{letter}{number}"),
        None => number.to_owned(),
    };
    let satellite = id.parse().ok()?;
    Some((satellite, sign + count == body.len()))
}
