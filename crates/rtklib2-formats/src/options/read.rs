// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The reader of an option file and its notes.

use super::table::TABLE;
use super::value::{Reading, read_value};
use super::{MAX_LINE_BYTES, OptionSet, is_text, slot};
use crate::Error;
use crate::ntrip::find;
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

/// Reads an option file. Each read starts from [`OptionSet::default`], so a key that the
/// file does not hold has its default value.
///
/// The notes are in the order of the lines. Their number has no limit, and a file of
/// short odd lines needs many times its size in memory: limit the reader of a file from
/// an unknown source, for example with [`std::io::Read::take`].
///
/// # Errors
///
/// [`Error::Io`] only: a line that cannot be used gives a note.
pub fn read_options<R: BufRead>(mut reader: R) -> Result<(OptionSet, Vec<OptionNote>), Error> {
    let mut state = State {
        set: OptionSet::default(),
        seen: [false; TABLE.len()],
        notes: Vec::new(),
        line: 0,
    };
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        // One byte more than the limit: the line end, or the proof of a long line.
        let limit = MAX_LINE_BYTES as u64 + 1;
        if reader.by_ref().take(limit).read_until(b'\n', &mut buffer)? == 0 {
            break;
        }
        state.line += 1;
        if buffer.last() == Some(&b'\n') {
            buffer.pop();
        } else if buffer.len() > MAX_LINE_BYTES {
            reader.skip_until(b'\n')?;
            state.note(OptionNoteKind::LineTooLong);
            continue;
        }
        state.apply(&buffer);
    }
    Ok((state.set, state.notes))
}

/// Reads the option file at `path`, as [`read_options`].
///
/// # Errors
///
/// [`Error::Io`] when the file cannot be opened or read.
pub fn read_options_file<P: AsRef<Path>>(path: P) -> Result<(OptionSet, Vec<OptionNote>), Error> {
    read_options(BufReader::new(File::open(path)?))
}

/// The part of a line before its end: a NUL byte ends a line, and `#` starts a
/// comment.
pub(super) fn before_comment(line: &[u8]) -> &[u8] {
    let end = line.iter().position(|byte| matches!(byte, 0 | b'#'));
    &line[..end.unwrap_or(line.len())]
}

/// Cuts the bytes at the end that are blanks or control characters.
pub(super) fn cut_end(mut text: &[u8]) -> &[u8] {
    while let [head @ .., byte] = text {
        if !(*byte <= b' ' || *byte == 0x7f) {
            break;
        }
        text = head;
    }
    text
}

fn lossy(text: &[u8]) -> String {
    String::from_utf8_lossy(text).into_owned()
}

/// The reader between two lines.
struct State {
    set: OptionSet,
    /// Rows of the table whose key stood on an earlier line.
    seen: [bool; TABLE.len()],
    notes: Vec<OptionNote>,
    /// Number of the current line.
    line: usize,
}

impl State {
    fn note(&mut self, kind: OptionNoteKind) {
        self.notes.push(OptionNote {
            line: self.line,
            kind,
        });
    }

    /// Takes one line without its line end.
    fn apply(&mut self, line: &[u8]) {
        let line = cut_end(before_comment(line));
        if line.is_empty() {
            return;
        }
        let Some(equal) = line.iter().position(|byte| *byte == b'=') else {
            return self.note(OptionNoteKind::NoEqualSign);
        };
        let name = cut_end(&line[..equal]);
        if name.is_empty() {
            return self.note(OptionNoteKind::EmptyKey);
        }
        let holds = |key: &str| find(key.as_bytes(), name).is_some();
        let Some(row) = TABLE.iter().position(|entry| holds(entry.name)) else {
            return self.note(OptionNoteKind::UnknownKey { name: lossy(name) });
        };
        let key = TABLE[row].name;
        if key.as_bytes() != name {
            self.note(OptionNoteKind::PartOfKey {
                name: lossy(name),
                key,
            });
        }
        self.value(row, &line[equal + 1..]);
    }

    /// Takes the value of the key of a row.
    fn value(&mut self, row: usize, text: &[u8]) {
        let key = TABLE[row].name;
        let reading = read_value(&TABLE[row], text);
        let used = match &reading {
            Reading::Plain(value) | Reading::Guessed(value) => Some(value),
            Reading::Refused => None,
        };
        // A row that shares its slot and the row that it shares with.
        let twin = (0..TABLE.len()).find(|&other| other != row && slot(other) == slot(row));
        let changes_twin = twin.is_some_and(|other| {
            self.seen[other] && used.is_some_and(|value| *value != self.set.values[slot(row)])
        });
        if self.seen[row] || changes_twin {
            self.note(OptionNoteKind::Repeated { key });
        }
        self.seen[row] = true;
        match &reading {
            Reading::Plain(_) => {}
            Reading::Guessed(value) => self.note(OptionNoteKind::ValueReadAs {
                key,
                written: lossy(text),
                used: value.to_string(),
            }),
            Reading::Refused => self.note(OptionNoteKind::ValueNotUsed {
                key,
                value: lossy(text),
            }),
        }
        if is_text(row) && str::from_utf8(text).is_err() {
            self.note(OptionNoteKind::NotUtf8 { key });
        }
        if let Reading::Plain(value) | Reading::Guessed(value) = reading {
            self.set.values[slot(row)] = value;
        }
    }
}
