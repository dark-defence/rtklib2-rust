//! The reader of an option file and its notes.

use super::table::TABLE;
use super::value::{Reading, read_value};
use super::{MAX_LINE_BYTES, OptionSet, is_text, slot};
use crate::Error;
use std::fmt;
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

/// A line of an option file that was read in a doubtful way or not used.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionNote {
    /// Line number in the file, from 1.
    pub line: usize,
    /// What the reader did.
    pub kind: OptionNoteKind,
}

/// What the reader did with a line. A line can give more than one note; they are in the
/// order of this list. A text of the file that is not UTF-8 has `U+FFFD` in a note.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionNoteKind {
    /// The line has no `=`; it is not used. The note does not hold its text.
    NoEqualSign,
    /// The line is longer than 65,536 bytes; it is not used.
    LineTooLong,
    /// The line has no key before `=`; it is not used.
    EmptyKey,
    /// The key is not known; the line is not used. The note does not hold the value.
    UnknownKey {
        /// The key as given.
        name: String,
    },
    /// A part of a key was given and read as a whole key.
    PartOfKey {
        /// The text as given.
        name: String,
        /// The key that it is read as.
        key: &'static str,
    },
    /// The key was given on an earlier line. For `pos2-rejionno` and `pos2-rejphase`,
    /// two names of one value, also the other name when it changes the value.
    Repeated {
        /// The key.
        key: &'static str,
    },
    /// The value cannot be used; an earlier value or the default stays.
    ValueNotUsed {
        /// The key.
        key: &'static str,
        /// The value as given.
        value: String,
    },
    /// The value was read with a guess, or a part of it was dropped.
    ValueReadAs {
        /// The key.
        key: &'static str,
        /// The value as given.
        written: String,
        /// The value that is used.
        used: String,
    },
    /// A text value is not UTF-8; other bytes are replaced.
    NotUtf8 {
        /// The key.
        key: &'static str,
    },
}

impl fmt::Display for OptionNote {
    /// The note as one line of text, with the line number. Texts of the file are quoted
    /// with escapes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: ", self.line)?;
        match &self.kind {
            OptionNoteKind::NoEqualSign => f.write_str("no '=', line not used"),
            OptionNoteKind::LineTooLong => {
                write!(f, "longer than {MAX_LINE_BYTES} bytes, line not used")
            }
            OptionNoteKind::EmptyKey => f.write_str("no key before '=', line not used"),
            OptionNoteKind::UnknownKey { name } => write!(f, "unknown key {name:?}"),
            OptionNoteKind::PartOfKey { name, key } => {
                write!(f, "{name:?} is read as key {key}")
            }
            OptionNoteKind::Repeated { key } => write!(f, "{key}: key is given again"),
            OptionNoteKind::ValueNotUsed { key, value } => {
                write!(f, "{key}: value {value:?} is not used")
            }
            OptionNoteKind::ValueReadAs { key, written, used } => {
                write!(f, "{key}: value {written:?} is read as {used:?}")
            }
            OptionNoteKind::NotUtf8 { key } => write!(f, "{key}: value is not UTF-8"),
        }
    }
}

