//! Option files (`.conf`) of RTKLIB.
mod read;
mod table;
mod value;

pub use read::{OptionNote, OptionNoteKind, read_options, read_options_file};

use crate::Error;
use std::fmt;
use table::{Kind, TABLE};

/// Longest line that the reader takes (bytes, without the line end). A limit of this
/// library.
pub(crate) const MAX_LINE_BYTES: usize = 65_536;

/// Value of one option.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum OptionValue {
    /// A whole number.
    Integer(i32),
    /// A number.
    Number(f64),
    /// A text.
    Text(String),
    /// A word of the list of the key.
    Choice {
        /// Number of the word in the list.
        number: i32,
        /// The word.
        name: &'static str,
    },
}

impl fmt::Display for OptionValue {
    /// The text that an option file holds. A number has the fewest digits that give the
    /// same value, with an exponent below 1e-4 and from 1e15 on.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OptionValue::Integer(number) => write!(f, "{number}"),
            OptionValue::Number(number) => f.write_str(&value::number_text(*number)),
            OptionValue::Text(text) => f.write_str(text),
            OptionValue::Choice { name, .. } => f.write_str(name),
        }
    }
}

/// All 128 options of an RTKLIB option file, under their RTKLIB names.
///
/// [`Default`] gives the defaults of an option file: the values of a key that the file
/// does not hold.
#[derive(Clone, Debug, PartialEq)]
pub struct OptionSet {
    /// One value for each row of the table; the value of a row that shares its slot
    /// with another row is not used.
    values: Vec<OptionValue>,
}

impl Default for OptionSet {
    fn default() -> OptionSet {
        OptionSet {
            values: TABLE.iter().map(value::default_value).collect(),
        }
    }
}

impl OptionSet {
    /// The value of a key. `key` is the whole name (`pos1-elmask`); `None` for any
    /// other text. `pos2-rejionno` and `pos2-rejphase` are two names of one value.
    pub fn get(&self, key: &str) -> Option<&OptionValue> {
        row_of(key).map(|row| &self.values[slot(row)])
    }

    /// The keys and values, in the order of an option file.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &OptionValue)> {
        TABLE
            .iter()
            .enumerate()
            .map(|(row, entry)| (entry.name, &self.values[slot(row)]))
    }

    /// Sets the value of a key from its text in an option file.
    ///
    /// This is stricter than reading a file. The key is the whole name. A number has
    /// nothing after it and is finite. A word is a whole word of the list or its number.
    /// A text is one that a file gives back unchanged: it holds no `#` and no control
    /// character but a tab, it does not end with a blank, its satellites are all
    /// readable and given once, and its mask levels are nine. One blank is the
    /// default separator of `out-fieldsep`.
    ///
    /// # Errors
    ///
    /// [`Error::OptionFile`] when the key or the value is not valid. The set does not
    /// change then.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), Error> {
        let error = |reason| Error::OptionFile {
            key: key.to_owned(),
            reason,
        };
        let row = row_of(key).ok_or_else(|| error("unknown key"))?;
        let text = match (TABLE[row].name, value) {
            ("out-fieldsep", " ") => "",
            _ => value,
        };
        let parsed = value::strict_value(&TABLE[row], text).map_err(error)?;
        self.values[slot(row)] = parsed;
        Ok(())
    }
}

/// Row of the table that has exactly this name.
fn row_of(key: &str) -> Option<usize> {
    TABLE.iter().position(|row| row.name == key)
}

/// Row whose value a row uses: `pos2-rejphase` follows `pos2-rejionno` in the table
/// and shares its value.
fn slot(row: usize) -> usize {
    match TABLE[row].name {
        "pos2-rejphase" => row - 1,
        _ => row,
    }
}

/// Whether the kind of a row is a text.
fn is_text(row: usize) -> bool {
    matches!(TABLE[row].kind, Kind::Text)
}
