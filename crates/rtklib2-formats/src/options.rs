// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Option files (`.conf`) of RTKLIB.
//!
//! An option file holds lines of the form `key =value`. Text from the first `#` of a
//! line is a comment. [`read_options`] and [`read_options_file`] read such a file into
//! an [`OptionSet`], which holds the value of each of the 128 keys under its RTKLIB
//! name, also of a key that this library does not use. [`OptionSet::get`] gives a
//! value, [`OptionSet::set`] changes it, [`OptionSet::write`] writes all keys as a
//! file again. A value keeps the unit of the file: an angle is in degrees, while the
//! elevation masks of the engine options are in radians.
//!
//! [`OptionSet::post_options`] gives the options of a run over whole files,
//! [`OptionSet::rtk_options`] and [`OptionSet::spp_options`] those of one engine, and
//! [`OptionSet::base_position`] the position of the base. [`OptionSet::pos_options`]
//! gives the options of the writer of the solution file, and
//! [`OptionSet::writes_header`] whether the file has a header. Each method that gives
//! options also gives a list of [`UnsupportedOption`]: the values that this library
//! cannot do.
//!
//! The way back is [`OptionSet::set_rtk_options`], [`OptionSet::set_spp_options`] and
//! [`OptionSet::set_base_position`].
//!
//! The reader takes a value as RTKLIB-EX takes it. Where RTKLIB-EX guesses or ignores
//! something with no word, it returns an [`OptionNote`] with the line number. The
//! value of an unknown key and the text of a line with no `=` are never in a note: an
//! option file can hold passwords.
//!
//! ```
//! use rtklib2_formats::options::{OptionNoteKind, OptionValue, read_options};
//!
//! let file = b"pos1-elmask =10 # (deg)\npos1-navsys =gps\npos9-new =1\n";
//! let (mut set, notes) = read_options(&file[..])?;
//! assert_eq!(set.get("pos1-elmask"), Some(&OptionValue::Number(10.0)));
//! assert_eq!(notes.len(), 2);
//! assert!(matches!(notes[1].kind, OptionNoteKind::UnknownKey { .. }));
//! assert_eq!(notes[1].to_string(), "line 3: unknown key \"pos9-new\"");
//!
//! set.set("pos1-posmode", "static")?;
//! assert!(set.set("pos1-posmode", "stat").is_err());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Behaviour of RTKLIB-EX that is kept
//!
//! Each of these gives a note.
//!
//! - A part of a key is enough: the first key of the table that holds it is taken.
//! - An empty word is the first word of the list of the key, and the beginning of a
//!   word is that word.
//! - Text with no digit for a whole number or for a number is 0 (no note for `off`
//!   as `pos1-tidecorr`, which many files hold).
//! - Text after a number is ignored: `17,5` is 17.
//! - An empty field of a signal strength mask (`pos1-snrmask_L1`) falls out, and the
//!   later levels move one step down in elevation.
//! - In `pos1-exclsats` only a blank separates: the text after a satellite number,
//!   also a comma, is ignored.
//!
//! # Differences from RTKLIB-EX
//!
//! - KD-OF1: a text value has up to 65,516 bytes. RTKLIB-EX copies it into a buffer of
//!   fixed size with no check, so a long value writes over other data or ends the
//!   program.
//! - KD-OF2: each read starts from the defaults. RTKLIB-EX keeps the mask levels and
//!   four `file-` texts of the file that it read before.
//! - KD-OF3: a line with an empty key is ignored. RTKLIB-EX sets the first key,
//!   `pos1-posmode`.
//! - KD-OF4: a long line is read whole: a line has up to 65,536 bytes, and a longer
//!   line is skipped. A value of more than 65,516 bytes, counted as UTF-8, is not used.
//!   RTKLIB-EX reads a line above 2047 bytes as two lines.
//! - KD-OF5: a mask level is written with all its digits. RTKLIB-EX writes it as a
//!   whole number (38.5 as 38).
//! - KD-OF6: a byte above 127 at the end of a key or a value stays, so a key or a word
//!   with a no-break space after it is not used. RTKLIB-EX cuts such a byte.
//! - KD-OF7: `nan`, an infinite or hexadecimal number (also in one of the nine levels of
//!   a mask; the whole mask is not used then), a whole number out of range and a word
//!   that runs over the list of words are not used: the earlier value stays. RTKLIB-EX
//!   takes them.
//! - KD-OF8: a number is written with the fewest digits that give the same value.
//!   RTKLIB-EX writes 15 digits, so a value with 16 or 17 digits changes in its last
//!   place. Up to 15 digits the text is the same.

mod engine;
mod read;
mod table;
mod value;
mod write;

#[cfg(test)]
mod tests;

pub use engine::UnsupportedOption;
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
    /// This is stricter than reading a file. The key is the whole name. A number is
    /// finite and has nothing before or after it. A word is a whole word of the list or
    /// its number. Satellites are all readable and given once, and a mask has nine
    /// levels or is empty.
    ///
    /// Each other text is taken when a line of a file gives it back unchanged. Refused
    /// are a `#`, a NUL byte, a line feed, a blank or control byte at the end (0x01 to
    /// 0x20 and 0x7f) and a value of more than 65,516 bytes. One blank is the default
    /// separator of `out-fieldsep`.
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
