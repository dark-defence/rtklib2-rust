//! The first look at a map file: the kind of its content, and the KML text of a KMZ file.
//! A KMZ file is a ZIP archive (PKWARE APPNOTE 6.3.11, the clauses named below) whose
//! first `.kml` entry is the KML text.
//!
//! Everything in the archive is a claim of the file. Places and sizes are checked against
//! the length of the file before they are used, and unpacked bytes are counted as they
//! come. No name of an entry goes into a text.

#[cfg(test)]
mod tests;

/// The first bytes of a file that [`content`] is given, at most.
pub(crate) const HEAD_BYTES: usize = 1_024;

/// The first bytes of a local file header (4.3.7).
const LOCAL_SIGNATURE: &[u8] = b"PK\x03\x04";
/// The first bytes of the end of central directory record (4.3.16).
const END_SIGNATURE: &[u8] = b"PK\x05\x06";

/// The bytes that a UTF-8 text may start with, and the two UTF-16 marks.
const UTF8_MARK: &[u8] = b"\xEF\xBB\xBF";
const UTF16_MARKS: [&[u8]; 2] = [b"\xFF\xFE", b"\xFE\xFF"];

/// What a file holds, by its first bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Content {
    /// A ZIP archive.
    Zip,
    /// Text of XML: `<` comes first, or a UTF-16 mark.
    Xml,
    Other,
}

/// The kind of the file that starts with `head`, its first bytes up to [`HEAD_BYTES`].
pub(crate) fn content(head: &[u8]) -> Content {
    if head.starts_with(LOCAL_SIGNATURE) || head.starts_with(END_SIGNATURE) {
        return Content::Zip;
    }
    let text = head.strip_prefix(UTF8_MARK).unwrap_or(head);
    let first = text.iter().find(|byte| !b" \t\r\n".contains(byte));
    if UTF16_MARKS.iter().any(|mark| head.starts_with(mark)) || first == Some(&b'<') {
        Content::Xml
    } else {
        Content::Other
    }
}
