// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The writer of an option file.

use super::table::TABLE;
use super::value::NAME_WIDTH;
use super::{MAX_LINE_BYTES, OptionSet};
use crate::Error;
use std::io::Write;

/// Column (bytes) at which the comment of a key starts when the key and the value are
/// shorter. RTKLIB-EX value.
const COMMENT_COLUMN: usize = 30;

impl OptionSet {
    /// Writes all keys as an option file: the line `# <comment>`, an empty line, then
    /// one line for each of the 128 keys, with the unit or the words of the key as a
    /// comment. Lines end with a line feed.
    ///
    /// A line feed or a carriage return in `comment` becomes a blank, and a comment
    /// that does not fit into a line of 65,536 bytes is cut. A number is written with
    /// the fewest digits that give the same value. [`read_options`](super::read_options)
    /// reads the file back into an equal set, with no note.
    ///
    /// RTKLIB-EX reads such a file within its own limits. It reads at most 2047 bytes
    /// of a line, and it has room for a text of 63 bytes (`out-fieldsep`, antenna
    /// types), 255 bytes (`misc-rnxopt1`, `misc-rnxopt2`, `misc-pppopt`) or 1023
    /// bytes (other texts). A longer text is safe only for this library.
    ///
    /// ```
    /// use rtklib2_formats::options::{OptionSet, read_options};
    ///
    /// let mut set = OptionSet::default();
    /// set.set("pos1-elmask", "10")?;
    /// let mut file = Vec::new();
    /// set.write(&mut file, "my program")?;
    /// let start = b"# my program\n\npos1-posmode       =kinematic  # (0:";
    /// assert!(file.starts_with(start));
    ///
    /// let (read, notes) = read_options(&file[..])?;
    /// assert!(notes.is_empty());
    /// assert_eq!(read, set);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when `out` cannot be written or flushed.
    pub fn write<W: Write>(&self, mut out: W, comment: &str) -> Result<(), Error> {
        let mut head = format!("# {}", comment.replace(['\n', '\r'], " "));
        let mut end = head.len().min(MAX_LINE_BYTES);
        while !head.is_char_boundary(end) {
            end -= 1;
        }
        head.truncate(end);
        writeln!(out, "{}\n", head.trim_end())?;
        for ((key, value), row) in self.iter().zip(&TABLE) {
            let line = format!("{key:<NAME_WIDTH$} ={value}");
            if row.comment.is_empty() {
                writeln!(out, "{line}")?;
            } else {
                // Each value of a key with a comment is ASCII: characters are bytes.
                writeln!(out, "{line:<COMMENT_COLUMN$} # ({})", row.comment)?;
            }
        }
        out.flush()?;
        Ok(())
    }
}
