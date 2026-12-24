//! A look at XML text before the XML reader gets it. The reader keeps a node for each
//! element and the lists of namespaces and attributes, and compares the attributes of one
//! element with each other. Text that would cost too much memory or time is refused here.
//!
//! One pass counts the bytes `<` and `=`, for which the reader reserves memory before it
//! parses. A second pass walks the markup, without memory of its own.

use crate::job::Progress;
use crate::solution_file::{Failure, message};

#[cfg(test)]
mod tests;

/// The deepest nesting of elements (start value, `untested`).
const DEPTH_MAX: usize = 64;
/// The most bytes `<` and `=` together, wherever they stand (start value, `untested`).
const MARKS_MAX: usize = 4_000_000;
/// The most namespace declarations of a text (start value, `untested`).
const NAMESPACES_MAX: usize = 1_000;
/// The most bytes of one namespace address. The XML reader compares whole addresses for
/// each pair of attributes, so a long address makes a small text run for minutes (start
/// value, `untested`).
const NAMESPACE_BYTES_MAX: usize = 200;
/// The most namespace declarations times bytes `<` and `=`. The XML reader searches the
/// declarations in scope for each element (start value, `untested`).
const NAMESPACE_SEARCH_MAX: usize = 400_000_000;
/// The most attributes of one element, namespace declarations included (start value,
/// `untested`).
const ATTRIBUTES_MAX: usize = 100;
/// The bytes after which the flag to stop is looked at.
const LOOK_EVERY_BYTES: usize = 1_000_000;

const DEPTH_TEXT: &str = "The KML file is nested deeper than 64 levels.";
const TOO_MANY_TEXT: &str = "The KML file has too many elements.";
const LONG_ADDRESS_TEXT: &str = "The KML file has a namespace address that is too long.";
const DTD_TEXT: &str = "The KML file has a document type (DTD), which the program does not read.";

/// What a walk has seen so far.
#[derive(Default)]
struct Seen {
    depth: usize,
    namespaces: usize,
    /// The bytes `<` and `=` of the whole text.
    marks: usize,
}

/// Refuses text that the XML reader would answer with too much memory or time. Text that
/// is not well formed passes: the XML reader names its fault.
pub(crate) fn check(text: &str, progress: &Progress) -> Result<(), Failure> {
    let bytes = text.as_bytes();
    let mut marks = 0;
    for block in bytes.chunks(LOOK_EVERY_BYTES) {
        if progress.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        marks += block
            .iter()
            .filter(|&&byte| byte == b'<' || byte == b'=')
            .count();
        if marks > MARKS_MAX {
            return Err(message(TOO_MANY_TEXT));
        }
    }
    walk(bytes, marks, progress)
}

/// The place behind the first `end` at or behind `from`.
fn behind(bytes: &[u8], from: usize, end: &[u8]) -> Option<usize> {
    let rest = bytes.get(from..)?;
    let at = rest.windows(end.len()).position(|part| part == end)?;
    Some(from + at + end.len())
}

/// Markup that the XML reader does not read as elements: how it starts and ends.
const SKIPPED: [(&[u8], &[u8]); 3] = [(b"<!--", b"-->"), (b"<![CDATA[", b"]]>"), (b"<?", b"?>")];

fn walk(bytes: &[u8], marks: usize, progress: &Progress) -> Result<(), Failure> {
    let mut seen = Seen {
        marks,
        ..Seen::default()
    };
    let mut at = 0;
    let mut look = 0;
    loop {
        let rest = bytes.get(at..).unwrap_or_default();
        let Some(offset) = rest.iter().position(|&byte| byte == b'<') else {
            return Ok(());
        };
        let open = at + offset;
        if open >= look {
            if progress.is_cancelled() {
                return Err(Failure::Cancelled);
            }
            look = open + LOOK_EVERY_BYTES;
        }
        let markup = rest.get(offset..).unwrap_or_default();
        let next = if let Some((start, end)) =
            SKIPPED.iter().find(|(start, _)| markup.starts_with(start))
        {
            behind(bytes, open + start.len(), end)
        } else if markup.starts_with(b"<!") {
            return Err(message(DTD_TEXT));
        } else if markup.starts_with(b"</") {
            seen.depth = seen.depth.saturating_sub(1);
            behind(bytes, open, b">")
        } else {
            element(bytes, open + 1, &mut seen)?
        };
        // Text that ends inside markup: nothing more to count.
        let Some(next) = next else {
            return Ok(());
        };
        at = next;
    }
}

/// Walks the start tag whose name begins at `from`. The place behind it, or `None` when
/// the text ends first.
fn element(bytes: &[u8], from: usize, seen: &mut Seen) -> Result<Option<usize>, Failure> {
    if seen.depth >= DEPTH_MAX {
        return Err(message(DEPTH_TEXT));
    }
    let mut at = from;
    let mut attributes = 0;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            // A quoted value may hold `>` and `/>`.
            b'"' | b'\'' => {
                let Some(next) = behind(bytes, at + 1, &[byte]) else {
                    return Ok(None);
                };
                at = next;
                continue;
            }
            b'>' => {
                let empty = bytes.get(at - 1) == Some(&b'/');
                seen.depth += usize::from(!empty);
                return Ok(Some(at + 1));
            }
            b'=' => {
                attributes += 1;
                let declares = declares_namespace(bytes.get(..at));
                seen.namespaces += usize::from(declares);
                if declares && value_bytes(bytes, at + 1) > NAMESPACE_BYTES_MAX {
                    return Err(message(LONG_ADDRESS_TEXT));
                }
                let searched = seen.namespaces.saturating_mul(seen.marks);
                if attributes > ATTRIBUTES_MAX
                    || seen.namespaces > NAMESPACES_MAX
                    || searched > NAMESPACE_SEARCH_MAX
                {
                    return Err(message(TOO_MANY_TEXT));
                }
            }
            _ => {}
        }
        at += 1;
    }
    Ok(None)
}

/// The bytes of the quoted value at `from`, blanks before it aside; 0 when no whole
/// value stands there.
fn value_bytes(bytes: &[u8], from: usize) -> usize {
    let value = bytes.get(from..).unwrap_or_default().trim_ascii_start();
    let Some((&quote @ (b'"' | b'\''), rest)) = value.split_first() else {
        return 0;
    };
    rest.iter().position(|&byte| byte == quote).unwrap_or(0)
}

/// Whether the name that `before` ends with, blanks aside, is `xmlns` or `xmlns:...`.
/// The search back ends at a `=` too, so a tag costs no more than its length.
fn declares_namespace(before: Option<&[u8]>) -> bool {
    let before = before.unwrap_or_default().trim_ascii_end();
    let name = before
        .rsplit(|byte| byte.is_ascii_whitespace() || b"\"'<=".contains(byte))
        .next()
        .unwrap_or_default();
    name == b"xmlns" || name.starts_with(b"xmlns:")
}
