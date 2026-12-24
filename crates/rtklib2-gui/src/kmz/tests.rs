//! Tests of the first look at a file and of the KML text of a KMZ file. The tests build
//! each archive by themselves, record by record as PKWARE APPNOTE 6.3.11 lays it out.
//! Places of fields that a test changes are those of the clauses 4.3.7, 4.3.12 and 4.3.16.
//! The packed bytes of [`TEXT`] and its CRC-32 were made with `zlib` of Python.

use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};

use flate2::{Compression, write::DeflateEncoder};

use super::*;

/// A KML file of one place, 139 bytes.
const TEXT: &[u8] = br#"<kml xmlns="http://www.opengis.net/kml/2.2"><Placemark><name>A</name><Point><coordinates>8.5,47.4,0</coordinates></Point></Placemark></kml>"#;
const TEXT_CRC: u32 = 0x017b_1f42;
/// [`TEXT`] packed with deflate, 109 bytes.
const PACKED: &str = "4d8d410a83400c45af525c4b52c4529134e00dbcc260830ece64c4094c8f5f2d5db87af079fc\
476b0cb74f0c9a5fd562b6f588a514489be8ec33a8181e0636d0544c63709344b7af4ceaa2f040f8238dc9ab314d29ed6f\
afce2473078fba7d425bdf09af3be15fc6cbdbd9e02f";

/// Where the data of the one entry `doc.kml` begins: 30 bytes of header and 7 of name.
const DATA: usize = 37;
/// Where the directory of the archive of [`TEXT`] stored begins, and where its end record
/// begins.
const DIRECTORY: usize = 176;
const END: usize = 229;

fn packed_text() -> Vec<u8> {
    let digit = |at| u8::from_str_radix(&PACKED[at..at + 2], 16).expect("a hexadecimal digit");
    (0..PACKED.len()).step_by(2).map(digit).collect()
}

fn crc(bytes: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.update(bytes);
    crc.sum()
}

/// What one entry of a built archive says and holds.
#[derive(Clone)]
pub(crate) struct Part {
    pub(crate) name: &'static str,
    pub(crate) method: u16,
    pub(crate) flags: u16,
    pub(crate) data: Vec<u8>,
    pub(crate) crc: u32,
    pub(crate) size: u32,
    pub(crate) local_extra: usize,
    /// The extra field of the header of the directory.
    pub(crate) extra: Vec<u8>,
}

pub(crate) fn stored(name: &'static str, text: &[u8]) -> Part {
    Part {
        name,
        method: 0,
        flags: 0,
        data: text.to_vec(),
        crc: crc(text),
        size: text.len() as u32,
        local_extra: 0,
        extra: Vec::new(),
    }
}

fn deflated() -> Part {
    Part {
        method: 8,
        data: packed_text(),
        ..stored("doc.kml", TEXT)
    }
}

fn put(out: &mut Vec<u8>, shorts: &[u16]) {
    shorts.iter().for_each(|n| out.extend(n.to_le_bytes()));
}

fn put_long(out: &mut Vec<u8>, longs: &[u32]) {
    longs.iter().for_each(|n| out.extend(n.to_le_bytes()));
}

/// An archive of `parts`. With flag bit 3 the local header holds no CRC and no sizes, and
/// a descriptor (4.3.9) follows the data.
pub(crate) fn archive(parts: &[Part], comment: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for part in parts {
        let place = out.len() as u32;
        let sizes = [part.crc, part.data.len() as u32, part.size];
        let described = part.flags & 8 != 0;
        let name = part.name.len() as u16;
        put_long(&mut out, &[0x0403_4b50]);
        put(&mut out, &[20, part.flags, part.method, 0, 0x21]);
        put_long(&mut out, &if described { [0; 3] } else { sizes });
        put(&mut out, &[name, part.local_extra as u16]);
        out.extend(part.name.bytes());
        out.extend(vec![0; part.local_extra]);
        out.extend(&part.data);
        if described {
            put_long(&mut out, &[0x0807_4b50]);
            put_long(&mut out, &sizes);
        }
        put_long(&mut directory, &[0x0201_4b50]);
        put(&mut directory, &[20, 20, part.flags, part.method, 0, 0x21]);
        put_long(&mut directory, &sizes);
        put(&mut directory, &[name, part.extra.len() as u16, 0, 0, 0]);
        put_long(&mut directory, &[0, place]);
        directory.extend(part.name.bytes());
        directory.extend(&part.extra);
    }
    let place = out.len() as u32;
    let size = directory.len() as u32;
    out.extend(directory);
    out.extend(end_of(parts.len() as u16, size, place, comment));
    out
}

fn end_of(entries: u16, size: u32, place: u32, comment: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    put_long(&mut out, &[0x0605_4b50]);
    put(&mut out, &[0, 0, entries, entries]);
    put_long(&mut out, &[size, place]);
    put(&mut out, &[comment.len() as u16]);
    out.extend(comment);
    out
}

/// The archive of [`TEXT`] stored, with `bytes` written over it at `at`.
fn changed(at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut out = archive(&[stored("doc.kml", TEXT)], b"");
    out[at..at + bytes.len()].copy_from_slice(bytes);
    out
}

fn unpacked(bytes: &[u8]) -> Result<Unpacked, Failure> {
    let mut source = Cursor::new(bytes);
    main_file(&mut source, TEXT_BYTES_MAX, &Progress::default())
}

fn refusal(result: Result<Unpacked, Failure>) -> String {
    match result {
        Err(Failure::Message(text)) => text,
        other => panic!("not refused: {other:?}"),
    }
}

fn refused(bytes: &[u8]) -> String {
    refusal(unpacked(bytes))
}

fn text_of(bytes: &[u8]) -> (Vec<u8>, usize) {
    let found = unpacked(bytes).expect("an archive with a KML file");
    (found.text, found.more)
}

/// A source that counts the bytes read, can fail at a place, and can tell the work to stop
/// at its first read after the progress shows unpacked data: the second block.
struct Watched<'a> {
    inner: Cursor<Vec<u8>>,
    bytes_read: u64,
    cancel: Option<&'a Progress>,
    fails_at: Option<u64>,
}

fn watched(bytes: Vec<u8>) -> Watched<'static> {
    Watched {
        inner: Cursor::new(bytes),
        bytes_read: 0,
        cancel: None,
        fails_at: None,
    }
}

impl Read for Watched<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let place = self.inner.position();
        if self.fails_at == Some(place) {
            return Err(io::Error::other("made-up fault"));
        }
        let count = self.inner.read(buffer)?;
        self.bytes_read += count as u64;
        if let Some(progress) = self.cancel.filter(|progress| progress.done() > 0) {
            progress.cancel();
        }
        Ok(count)
    }
}

impl Seek for Watched<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.inner.seek(to)
    }
}

#[test]
fn a_stored_and_a_deflated_entry_give_the_text_and_the_progress() {
    let whole = archive(&[stored("doc.kml", TEXT)], b"");
    // 30 + 7 + 139 bytes of the local part, 46 + 7 of the directory, 22 of the end.
    assert_eq!((whole.len(), crc(TEXT)), (251, TEXT_CRC));
    for (part, packed_bytes) in [(stored("doc.kml", TEXT), 139), (deflated(), 109)] {
        let progress = Progress::default();
        let mut source = Cursor::new(archive(&[part], b""));
        let found = main_file(&mut source, TEXT_BYTES_MAX, &progress).expect("a KML file");
        assert_eq!((found.text.as_slice(), found.more), (TEXT, 0));
        assert_eq!(
            (progress.done(), progress.total()),
            (packed_bytes, packed_bytes)
        );
        assert_eq!(format!("{found:?}"), "Unpacked: 139 bytes, 0 more");
    }
}

#[test]
fn sizes_come_from_the_directory_when_a_descriptor_follows_the_data() {
    for part in [stored("doc.kml", TEXT), deflated()] {
        let part = Part { flags: 8, ..part };
        assert_eq!(text_of(&archive(&[part], b"")), (TEXT.to_vec(), 0));
    }
}

#[test]
fn the_first_kml_entry_counts_and_further_ones_are_counted() {
    let parts = [
        stored("files/a.png", b"picture"),
        stored("__MACOSX/._doc.kml", b"side"),
        stored("sub/Plan.KML", b"plan"),
        stored("doc.kml", TEXT),
    ];
    assert_eq!(text_of(&archive(&parts, b"")), (b"plan".to_vec(), 1));
}

/// Each rule about side files of macOS, alone.
#[test]
fn side_files_of_macos_are_not_kml_files() {
    for side in [
        "._doc.kml",
        "a/._doc.kml",
        "__MACOSX/doc.kml",
        "a/__MACOSX/doc.kml",
    ] {
        let parts = [stored(side, b"side"), stored("doc.kml", TEXT)];
        assert_eq!(text_of(&archive(&parts, b"")), (TEXT.to_vec(), 0), "{side}");
    }
    for counts in ["a._doc.kml", "__MACOSXa/doc.kml", "__MACOSX.kml", ".KmL"] {
        let parts = [stored(counts, b"first"), stored("doc.kml", TEXT)];
        assert_eq!(
            text_of(&archive(&parts, b"")),
            (b"first".to_vec(), 1),
            "{counts}"
        );
    }
}

#[test]
fn extra_fields_and_comments_do_not_move_the_text() {
    let part = Part {
        local_extra: 9,
        extra: vec![0; 5],
        ..stored("doc.kml", TEXT)
    };
    let mut fake = b"PK\x05\x06".to_vec();
    // A comment length that goes past the end of the file.
    fake.extend([b'x'; 18]);
    let longest = vec![b'c'; usize::from(u16::MAX)];
    for comment in [&[][..], &longest, b"PK\x05\x06", &fake] {
        let whole = archive(std::slice::from_ref(&part), comment);
        assert_eq!(text_of(&whole), (TEXT.to_vec(), 0), "{}", comment.len());
    }
    // Bytes behind the comment do not hide the end record.
    let mut trailing = archive(&[part], b"");
    trailing.extend(b"junk");
    assert_eq!(text_of(&trailing), (TEXT.to_vec(), 0));
}

#[test]
fn an_archive_without_a_readable_kml_file_says_why() {
    let other = archive(&[stored("a.txt", b"text")], b"");
    let empty = end_of(0, 0, 0, b"");
    for whole in [other, empty] {
        assert_eq!(refused(&whole), "The KMZ file holds no KML file.");
    }
    for flags in [1_u16, 1 << 13] {
        let whole = changed(DIRECTORY + 8, &flags.to_le_bytes());
        assert_eq!(
            refused(&whole),
            "The KMZ file is protected with a password."
        );
    }
    let short = u16::MAX.to_le_bytes();
    let long = u32::MAX.to_le_bytes();
    let one = 1_u16.to_le_bytes();
    let cases: [(usize, &[u8]); 12] = [
        (DIRECTORY + 10, &[9, 0]),
        (DIRECTORY + 10, &[12, 0]),
        (DIRECTORY + 20, &long),
        (DIRECTORY + 24, &long),
        (DIRECTORY + 34, &one),
        (DIRECTORY + 42, &long),
        (END + 4, &one),
        (END + 6, &one),
        (END + 8, &[2, 0]),
        (END + 12, &long),
        (END + 16, &long),
        (END + 8, &[short[0], short[1], short[0], short[1]]),
    ];
    for (at, bytes) in cases {
        assert_eq!(
            refused(&changed(at, bytes)),
            "The KMZ file is packed in a way that the program cannot read.",
            "at {at}"
        );
    }
}

#[test]
fn a_broken_archive_is_damaged() {
    let damaged = "The KMZ file is damaged.";
    let number = |n: u32| n.to_le_bytes();
    let cases: [(usize, [u8; 4]); 9] = [
        // CRC off by one bit; size one up and one down.
        (DIRECTORY + 16, number(TEXT_CRC ^ 1)),
        (DIRECTORY + 24, number(140)),
        (DIRECTORY + 24, number(138)),
        // Data one byte short, and into the directory.
        (DIRECTORY + 20, number(138)),
        (DIRECTORY + 20, number(140)),
        // The entry past the end; the directory longer than the file.
        (DIRECTORY + 42, number(10_000)),
        (END + 12, number(10_000)),
        // The first bytes of the two headers.
        (DIRECTORY, *b"PK\x01\x03"),
        (0, *b"PK\x03\x05"),
    ];
    for (at, bytes) in cases {
        assert_eq!(refused(&changed(at, &bytes)), damaged, "at {at}");
    }
    // Two entries said, one there.
    assert_eq!(refused(&changed(END + 8, &[2, 0, 2, 0])), damaged);
    for size in [138, 140] {
        let part = Part { size, ..deflated() };
        assert_eq!(refused(&archive(&[part], b"")), damaged, "size {size}");
    }
    let mut cut = deflated();
    cut.data.pop();
    assert_eq!(refused(&archive(&[cut], b"")), damaged);
}

#[test]
fn a_directory_over_the_limit_is_damaged() {
    for (size, text) in [
        (8_000_000, "The KMZ file holds no KML file."),
        (8_000_001, "The KMZ file is damaged."),
    ] {
        let mut whole = vec![0; size];
        whole.extend(end_of(0, size as u32, 0, b""));
        assert_eq!(refused(&whole), text);
    }
}

#[test]
fn a_declared_size_over_the_limit_is_refused_before_the_data_is_read() {
    let part = Part {
        size: 64_000_001,
        ..stored("doc.kml", &[0; 200_000])
    };
    let mut source = watched(archive(&[part], b""));
    let result = main_file(&mut source, TEXT_BYTES_MAX, &Progress::default());
    assert_eq!(refusal(result), "The KML text is larger than 64 MB.");
    // The tail that may hold the end record, and the directory of one entry.
    assert_eq!(source.bytes_read, 22 + 65_535 + 53);
    for (limit, fits) in [(139, true), (138, false)] {
        let mut source = Cursor::new(archive(&[deflated()], b""));
        let result = main_file(&mut source, limit, &Progress::default());
        assert_eq!(result.is_ok(), fits, "limit {limit}");
    }
}

#[test]
fn unpacking_stops_one_byte_past_the_limit() {
    let mut packer = DeflateEncoder::new(Vec::new(), Compression::best());
    packer
        .write_all(&[b' '; 5_000])
        .expect("a vector takes all");
    let data = packer.finish().expect("a vector takes all");
    let part = Part {
        method: 8,
        data: data.clone(),
        size: 900,
        ..stored("doc.kml", &[b' '; 900])
    };
    let mut source = Cursor::new(archive(&[part], b""));
    let result = main_file(&mut source, 1_000, &Progress::default());
    assert_eq!(refusal(result), "The KMZ file is damaged.");
    let mut text = Vec::new();
    let mut stream = DeflateDecoder::new(data.as_slice());
    gather(&mut stream, 1_000, &mut text, &Progress::default()).expect("a whole stream");
    assert_eq!(text.len(), 1_001);
}

#[test]
fn work_that_is_told_to_stop_is_cancelled() {
    let whole = archive(&[stored("doc.kml", &[b' '; 300_000])], b"");
    let progress = Progress::default();
    progress.cancel();
    let mut source = watched(whole.clone());
    let result = main_file(&mut source, TEXT_BYTES_MAX, &progress);
    assert_eq!(result.err(), Some(Failure::Cancelled));
    assert_eq!(source.bytes_read, 0);

    // Stopped by the source while it gives the second block.
    let progress = Progress::default();
    let mut source = watched(whole);
    source.cancel = Some(&progress);
    let result = main_file(&mut source, TEXT_BYTES_MAX, &progress);
    assert_eq!(result.err(), Some(Failure::Cancelled));
    assert_eq!(progress.done(), 2 * 65_536);
}

#[test]
fn a_failed_read_gives_the_error_of_the_file() {
    for part in [stored("doc.kml", TEXT), deflated()] {
        let whole = archive(&[part], b"");
        // The tail of a short file, which starts at 0, and the data.
        for place in [0, DATA] {
            let mut source = watched(whole.clone());
            source.fails_at = Some(place as u64);
            let result = main_file(&mut source, TEXT_BYTES_MAX, &Progress::default());
            assert_eq!(refusal(result), "Cannot read the file: made-up fault");
        }
    }
}

#[test]
fn a_cut_archive_is_never_read() {
    let whole = archive(&[deflated()], b"");
    for length in 0..whole.len() {
        assert!(unpacked(&whole[..length]).is_err(), "{length} bytes");
    }
}

/// A small maker of numbers (xorshift), with a fixed start, so each run has the same ones.
pub(crate) struct Numbers(pub(crate) u64);

impl Numbers {
    pub(crate) fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

#[test]
fn an_archive_with_changed_bytes_gives_only_a_text_of_an_entry() {
    let texts: [&[u8]; 4] = [TEXT, b"picture", b"side", b"plan"];
    let four = archive(
        &[
            stored("files/a.png", b"picture"),
            stored("__MACOSX/._doc.kml", b"side"),
            stored("sub/Plan.KML", b"plan"),
            stored("doc.kml", TEXT),
        ],
        b"",
    );
    let wholes = [archive(&[deflated()], b""), four];
    let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15);
    for copy in 0..2_000 {
        let mut bytes = wholes[copy % 2].clone();
        for _ in 0..1 + numbers.below(4) {
            let at = numbers.below(bytes.len());
            bytes[at] ^= 1 + numbers.below(255) as u8;
        }
        if let Ok(found) = unpacked(&bytes) {
            assert!(texts.contains(&found.text.as_slice()), "copy {copy}");
        }
    }
}

#[test]
fn the_first_bytes_say_what_a_file_holds() {
    let line = include_bytes!("../../../../testdata/reference/pos_form_llh.pos");
    for (head, kind) in [
        (&b"PK\x03\x04rest"[..], Content::Zip),
        (b"PK\x05\x06", Content::Zip),
        (b"<?xml version=\"1.0\"?>", Content::Xml),
        (b"\xEF\xBB\xBF \t\r\n<kml>", Content::Xml),
        (b"\xFF\xFE<\0", Content::Xml),
        (b"\xFE\xFF\0<", Content::Xml),
        (&line[..line.len().min(HEAD_BYTES)], Content::Other),
        (b"PK\x01\x02", Content::Other),
        (b" \r\n", Content::Other),
        (b"", Content::Other),
    ] {
        assert_eq!(content(head), kind, "{head:?}");
    }
}

/// The extra block of ZIP64 (4.5.3) and its header ID, 1.
fn zip64(fields: &[u64]) -> Vec<u8> {
    let mut block = Vec::new();
    put(&mut block, &[1, 8 * fields.len() as u16]);
    fields.iter().for_each(|n| block.extend(n.to_le_bytes()));
    block
}

/// The places of the size, the packed size and the place in the archive of one entry.
const MARKED_SIZE: usize = DIRECTORY + 24;
const MARKED_PACKED: usize = DIRECTORY + 20;
const MARKED_PLACE: usize = DIRECTORY + 42;

/// The archive of [`TEXT`] stored, with `extra` and the fields at `marked` marked.
fn marked(extra: Vec<u8>, marked: &[usize]) -> Vec<u8> {
    let part = Part {
        extra,
        ..stored("doc.kml", TEXT)
    };
    let mut out = archive(&[part], b"");
    for &at in marked {
        out[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    }
    out
}

#[test]
fn marked_fields_have_their_values_in_the_extra_field() {
    let size = TEXT.len() as u64;
    // A block of another kind (`UT`, 0x5455) with 3 bytes.
    let other = vec![0x55, 0x54, 3, 0, 1, 2, 3];
    let both = [other, zip64(&[size, size])].concat();
    for (extra, fields) in [
        (zip64(&[size, size]), &[MARKED_SIZE, MARKED_PACKED][..]),
        (both, &[MARKED_SIZE, MARKED_PACKED]),
        (zip64(&[size]), &[MARKED_PACKED]),
        (zip64(&[0]), &[MARKED_PLACE]),
        (
            zip64(&[size, size, 0]),
            &[MARKED_SIZE, MARKED_PACKED, MARKED_PLACE],
        ),
    ] {
        assert_eq!(
            text_of(&marked(extra, fields)),
            (TEXT.to_vec(), 0),
            "{fields:?}"
        );
    }
}

#[test]
fn a_marked_field_without_its_value_is_another_packing() {
    let packing = "The KMZ file is packed in a way that the program cannot read.";
    let fields = [MARKED_SIZE, MARKED_PACKED];
    let size = TEXT.len() as u64;
    let mut short = zip64(&[size, size]);
    short.truncate(16);
    short[2] = 12;
    // A block that says more than the field holds.
    let cut = zip64(&[size, size])[..12].to_vec();
    for extra in [Vec::new(), short, cut, zip64(&[size])] {
        assert_eq!(
            refused(&marked(extra.clone(), &fields)),
            packing,
            "{extra:?}"
        );
    }
}

#[test]
fn a_size_from_the_extra_field_is_checked_like_any_other() {
    let too_large = marked(zip64(&[64_000_001]), &[MARKED_SIZE]);
    let mut source = watched(too_large.clone());
    let result = main_file(&mut source, TEXT_BYTES_MAX, &Progress::default());
    assert_eq!(refusal(result), "The KML text is larger than 64 MB.");
    // The tail, which is the whole short file, and the directory: no data.
    assert_eq!(source.bytes_read, too_large.len() as u64 + 53 + 12);
    for (extra, field) in [
        (zip64(&[u64::MAX]), MARKED_PACKED),
        (zip64(&[u64::MAX]), MARKED_PLACE),
        (zip64(&[1_000]), MARKED_PLACE),
    ] {
        let damaged = "The KMZ file is damaged.";
        assert_eq!(refused(&marked(extra, &[field])), damaged, "{field}");
    }
    let data = packed_text();
    let part = Part {
        extra: zip64(&[u64::MAX]),
        data,
        ..deflated()
    };
    let mut whole = archive(&[part], b"");
    // The directory begins behind the data, 109 bytes from `DATA` on.
    let at = DATA + 109 + 20;
    whole[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(refused(&whole), "The KMZ file is damaged.");
}
