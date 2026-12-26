//! The first look at a map file: the kind of its content, and the KML text of a KMZ file.
//! A KMZ file is a ZIP archive (PKWARE APPNOTE 6.3.11, the clauses named below) whose
//! first `.kml` entry is the KML text.
//!
//! Everything in the archive is a claim of the file. Places and sizes are checked against
//! the length of the file before they are used, and unpacked bytes are counted as they
//! come. No name of an entry goes into a text.

use std::io::{self, Read, Seek, SeekFrom};

use flate2::{Crc, read::DeflateDecoder};

use crate::job::Progress;
use crate::solution_file::{Failure, message, unreadable};

#[cfg(test)]
pub(crate) mod tests;

/// The first bytes of a file that [`content`] is given, at most.
pub(crate) const HEAD_BYTES: usize = 1_024;

/// The most bytes of KML text, also after unpacking (start value, `untested`).
pub(crate) const TEXT_BYTES_MAX: usize = 64_000_000;

/// The text for a KML text of more than [`TEXT_BYTES_MAX`] bytes.
pub(crate) const TOO_LARGE_TEXT: &str = "The KML text is larger than 64 MB.";

const DAMAGED_TEXT: &str = "The KMZ file is damaged.";
const NO_KML_TEXT: &str = "The KMZ file holds no KML file.";
const PASSWORD_TEXT: &str = "The KMZ file is protected with a password.";
const OTHER_PACKING_TEXT: &str = "The KMZ file is packed in a way that the program cannot read.";

/// The most bytes of the directory of an archive (start value, `untested`).
const DIRECTORY_BYTES_MAX: usize = 8_000_000;

/// The bytes that one step of unpacking asks for.
const BLOCK_BYTES: usize = 64 * 1024;

/// The first bytes of a local file header (4.3.7).
const LOCAL_SIGNATURE: &[u8] = b"PK\x03\x04";
/// The first bytes of a header of the central directory (4.3.12).
const DIRECTORY_SIGNATURE: &[u8] = b"PK\x01\x02";
/// The first bytes of the end of central directory record (4.3.16).
const END_SIGNATURE: &[u8] = b"PK\x05\x06";

/// The end of central directory record (4.3.16): its length without the comment and the
/// places of its fields.
mod end_record {
    pub(super) const BYTES: usize = 22;
    pub(super) const DISK: usize = 4;
    pub(super) const DIRECTORY_DISK: usize = 6;
    pub(super) const DISK_ENTRIES: usize = 8;
    pub(super) const ENTRIES: usize = 10;
    pub(super) const SIZE: usize = 12;
    pub(super) const PLACE: usize = 16;
    pub(super) const COMMENT_LENGTH: usize = 20;
}

/// A header of the central directory (4.3.12): its length without name, extra field and
/// comment, and the places of its fields.
mod directory_header {
    pub(super) const BYTES: usize = 46;
    pub(super) const FLAGS: usize = 8;
    pub(super) const METHOD: usize = 10;
    pub(super) const CRC: usize = 16;
    pub(super) const PACKED_SIZE: usize = 20;
    pub(super) const SIZE: usize = 24;
    pub(super) const NAME_LENGTH: usize = 28;
    pub(super) const EXTRA_LENGTH: usize = 30;
    pub(super) const COMMENT_LENGTH: usize = 32;
    pub(super) const DISK: usize = 34;
    pub(super) const PLACE: usize = 42;
}

/// A local file header (4.3.7): its length without name and extra field, and the places of
/// its two lengths. Its sizes are not used: they are 0 when a descriptor follows the data.
mod local_header {
    pub(super) const BYTES: usize = 30;
    pub(super) const NAME_LENGTH: usize = 26;
    pub(super) const EXTRA_LENGTH: usize = 28;
}

/// A 16-bit field with this value has its true value in a ZIP64 record (4.4.1.4).
const ZIP64_SHORT: u16 = u16::MAX;
/// A 32-bit field with this value has its true value in a ZIP64 record (4.4.1.4).
const ZIP64_LONG: u32 = u32::MAX;
/// The header ID of the ZIP64 block in an extra field (4.5.3).
const ZIP64_BLOCK: u16 = 0x0001;
/// The bytes of the header ID and of the size of a block in an extra field (4.5.1).
const BLOCK_HEADER_BYTES: usize = 4;
/// Flag bits of an encrypted entry and of masked header values (4.4.4).
const ENCRYPTED_FLAGS: u16 = 1 << 0 | 1 << 13;
/// Compression methods (4.4.5).
const STORED: u16 = 0;
const DEFLATED: u16 = 8;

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

/// The KML text of an archive.
pub(crate) struct Unpacked {
    pub(crate) text: Vec<u8>,
    /// The number of further `.kml` entries, which are not opened.
    pub(crate) more: usize,
}

/// The sizes only: the text is content of a file.
impl std::fmt::Debug for Unpacked {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            out,
            "Unpacked: {} bytes, {} more",
            self.text.len(),
            self.more
        )
    }
}

/// The first `.kml` entry of the archive `source`, at most `limit` bytes of it. Side files
/// of macOS do not count. `progress` shows the packed bytes of the entry.
pub(crate) fn main_file(
    source: &mut (impl Read + Seek),
    limit: usize,
    progress: &Progress,
) -> Result<Unpacked, Failure> {
    if progress.is_cancelled() {
        return Err(Failure::Cancelled);
    }
    let end = end_of_directory(source, progress)?;
    let directory = read_at(source, end.place, end.size, progress)?;
    let (entry, more) = first_kml(&directory, end.entries)?;
    let text = unpack(source, &entry, end.place, limit, progress)?;
    Ok(Unpacked { text, more })
}

fn damaged() -> Failure {
    message(DAMAGED_TEXT)
}

/// The 16-bit number at `at`, low byte first (4.4.1.1).
fn short(bytes: &[u8], at: usize) -> Result<u16, Failure> {
    let field = bytes.get(at..).and_then(<[u8]>::first_chunk);
    field.copied().map(u16::from_le_bytes).ok_or_else(damaged)
}

/// The 32-bit number at `at`, low byte first.
fn long(bytes: &[u8], at: usize) -> Result<u32, Failure> {
    let field = bytes.get(at..).and_then(<[u8]>::first_chunk);
    field.copied().map(u32::from_le_bytes).ok_or_else(damaged)
}

/// `bytes` bytes from `place` on. The caller has checked that the file is that long.
fn read_at(
    source: &mut (impl Read + Seek),
    place: u64,
    bytes: usize,
    progress: &Progress,
) -> Result<Vec<u8>, Failure> {
    let mut block = vec![0; bytes];
    source
        .seek(SeekFrom::Start(place))
        .and_then(|_| source.read_exact(&mut block))
        .map_err(|error| unreadable(&error, progress))?;
    Ok(block)
}

/// What the end record says about the directory.
struct End {
    entries: u16,
    size: usize,
    place: u64,
}

/// The last end record whose comment ends in the file.
fn end_of_directory(source: &mut (impl Read + Seek), progress: &Progress) -> Result<End, Failure> {
    let length = source
        .seek(SeekFrom::End(0))
        .map_err(|error| unreadable(&error, progress))?;
    // A comment is as long as a 16-bit field says at most.
    let tail_bytes = length.min((end_record::BYTES + usize::from(u16::MAX)) as u64);
    let start = length - tail_bytes;
    let tail = read_at(source, start, tail_bytes as usize, progress)?;
    let ends_in_file = |at: &usize| {
        let record = tail.get(*at..).unwrap_or_default();
        record.starts_with(END_SIGNATURE)
            && short(record, end_record::COMMENT_LENGTH)
                .is_ok_and(|comment| end_record::BYTES + usize::from(comment) <= record.len())
    };
    let at = (0..tail.len())
        .rev()
        .find(ends_in_file)
        .ok_or_else(damaged)?;
    let record = tail.get(at..).unwrap_or_default();

    let entries = short(record, end_record::ENTRIES)?;
    let size = long(record, end_record::SIZE)?;
    let place = long(record, end_record::PLACE)?;
    if short(record, end_record::DISK)? != 0
        || short(record, end_record::DIRECTORY_DISK)? != 0
        || short(record, end_record::DISK_ENTRIES)? != entries
        || entries == ZIP64_SHORT
        || size == ZIP64_LONG
        || place == ZIP64_LONG
    {
        return Err(message(OTHER_PACKING_TEXT));
    }
    // The directory lies whole before its end record.
    if size as usize > DIRECTORY_BYTES_MAX || u64::from(place) + u64::from(size) > start + at as u64
    {
        return Err(damaged());
    }
    Ok(End {
        entries,
        size: size as usize,
        place: u64::from(place),
    })
}

/// What the directory says about one entry.
struct Entry {
    flags: u16,
    method: u16,
    disk: u16,
    crc: u32,
    /// The two sizes and the place; `None` when a header marks the field and no ZIP64
    /// block gives it.
    packed_size: Option<u64>,
    size: Option<u64>,
    place: Option<u64>,
}

/// Whether the entry `name` is a KML file that counts: not a side file of macOS.
fn is_kml(name: &[u8]) -> bool {
    let mut parts = name.rsplit(|&byte| byte == b'/');
    let last = parts.next().unwrap_or_default();
    last.last_chunk()
        .is_some_and(|end: &[u8; 4]| end.eq_ignore_ascii_case(b".kml"))
        && !last.starts_with(b"._")
        && parts.all(|folder| folder != b"__MACOSX")
}

/// The first KML entry of the `entries` headers in `directory`, and how many follow it.
fn first_kml(directory: &[u8], entries: u16) -> Result<(Entry, usize), Failure> {
    use directory_header as field;
    let mut rest = directory;
    let mut found = None;
    let mut more = 0;
    for _ in 0..entries {
        if !rest.starts_with(DIRECTORY_SIGNATURE) {
            return Err(damaged());
        }
        let header = rest;
        let name_end = field::BYTES + usize::from(short(header, field::NAME_LENGTH)?);
        let next = name_end
            + usize::from(short(header, field::EXTRA_LENGTH)?)
            + usize::from(short(header, field::COMMENT_LENGTH)?);
        rest = header.get(next..).ok_or_else(damaged)?;
        let name = header.get(field::BYTES..name_end).ok_or_else(damaged)?;
        if !is_kml(name) {
            continue;
        }
        if found.is_some() {
            more += 1;
            continue;
        }
        let extra_end = name_end + usize::from(short(header, field::EXTRA_LENGTH)?);
        let extra = header.get(name_end..extra_end).ok_or_else(damaged)?;
        // The block holds only the marked fields, in the order of 4.5.3.
        let mut block = zip64_block(extra);
        let mut value = |at| {
            let field = long(header, at)?;
            if field != ZIP64_LONG {
                return Ok(Some(u64::from(field)));
            }
            let value = block.split_first_chunk().map(|(value, rest)| {
                block = rest;
                u64::from_le_bytes(*value)
            });
            Ok::<_, Failure>(value)
        };
        let size = value(field::SIZE)?;
        let packed_size = value(field::PACKED_SIZE)?;
        let place = value(field::PLACE)?;
        found = Some(Entry {
            flags: short(header, field::FLAGS)?,
            method: short(header, field::METHOD)?,
            disk: short(header, field::DISK)?,
            crc: long(header, field::CRC)?,
            packed_size,
            size,
            place,
        });
    }
    let first = found.ok_or_else(|| message(NO_KML_TEXT))?;
    Ok((first, more))
}

/// The data of the ZIP64 block in the extra field `extra` (4.5.1); empty without one.
fn zip64_block(mut extra: &[u8]) -> &[u8] {
    while let Some((header, rest)) = extra.split_first_chunk::<BLOCK_HEADER_BYTES>() {
        let [id_low, id_high, size_low, size_high] = *header;
        let size = usize::from(u16::from_le_bytes([size_low, size_high]));
        let Some((data, next)) = rest.split_at_checked(size) else {
            break;
        };
        if u16::from_le_bytes([id_low, id_high]) == ZIP64_BLOCK {
            return data;
        }
        extra = next;
    }
    &[]
}

/// The unpacked bytes of `entry`, whose data ends before `directory_place`.
fn unpack(
    source: &mut (impl Read + Seek),
    entry: &Entry,
    directory_place: u64,
    limit: usize,
    progress: &Progress,
) -> Result<Vec<u8>, Failure> {
    if entry.flags & ENCRYPTED_FLAGS != 0 {
        return Err(message(PASSWORD_TEXT));
    }
    let fields = (entry.packed_size, entry.size, entry.place);
    let (Some(packed_size), Some(size), Some(place)) = fields else {
        return Err(message(OTHER_PACKING_TEXT));
    };
    if ![STORED, DEFLATED].contains(&entry.method) || entry.disk != 0 {
        return Err(message(OTHER_PACKING_TEXT));
    }
    if size > limit as u64 {
        return Err(message(TOO_LARGE_TEXT));
    }
    let header_end = place
        .checked_add(local_header::BYTES as u64)
        .filter(|&end| end <= directory_place)
        .ok_or_else(damaged)?;
    if entry.method == STORED && packed_size != size {
        return Err(damaged());
    }
    let header = read_at(source, place, local_header::BYTES, progress)?;
    let data = header_end
        + u64::from(short(&header, local_header::NAME_LENGTH)?)
        + u64::from(short(&header, local_header::EXTRA_LENGTH)?);
    let data_end = data.checked_add(packed_size);
    if !header.starts_with(LOCAL_SIGNATURE) || data_end.is_none_or(|end| end > directory_place) {
        return Err(damaged());
    }
    source
        .seek(SeekFrom::Start(data))
        .map_err(|error| unreadable(&error, progress))?;
    progress.set_total(packed_size);
    let mut packed = Counted {
        source: source.take(packed_size),
        progress,
        failed: false,
    };
    let mut text = Vec::new();
    let read = if entry.method == STORED {
        gather(&mut packed, limit, &mut text, progress)
    } else {
        let mut unpacked = DeflateDecoder::new(&mut packed);
        gather(&mut unpacked, limit, &mut text, progress)
    };
    // An error that is not of the file system is a broken stream.
    read.map_err(|error| {
        if packed.failed || progress.is_cancelled() {
            unreadable(&error, progress)
        } else {
            damaged()
        }
    })?;
    let mut crc = Crc::new();
    crc.update(&text);
    if text.len() as u64 != size || crc.sum() != entry.crc {
        return Err(damaged());
    }
    Ok(text)
}

/// Appends `stream` to `into`, which grows by what comes and holds `limit + 1` bytes at
/// most: one byte more than allowed shows that the stream is too long.
fn gather(
    stream: &mut impl Read,
    limit: usize,
    into: &mut Vec<u8>,
    progress: &Progress,
) -> io::Result<()> {
    let mut stream = stream.take((limit as u64).saturating_add(1));
    let mut block = vec![0; BLOCK_BYTES];
    loop {
        if progress.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        match stream.read(&mut block) {
            Ok(0) => return Ok(()),
            Ok(count) => into.extend_from_slice(block.get(..count).unwrap_or_default()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Counts the packed bytes that are read, and keeps whether a read failed.
struct Counted<'a, R> {
    source: R,
    progress: &'a Progress,
    failed: bool,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.source.read(buffer);
        match &read {
            Ok(count) => self.progress.add_done(*count as u64),
            Err(error) => self.failed |= error.kind() != io::ErrorKind::Interrupted,
        }
        read
    }
}
