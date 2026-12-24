//! Tests of the first look at a file and of the KML text of a KMZ file. The tests build
//! each archive by themselves, record by record as PKWARE APPNOTE 6.3.11 lays it out.
//! Places of fields that a test changes are those of the clauses 4.3.7, 4.3.12 and 4.3.16.
//! The packed bytes of [`TEXT`] and its CRC-32 were made with `zlib` of Python.

use std::io::Cursor;

use super::*;

/// A KML file of one place, 139 bytes.
const TEXT: &[u8] = br#"<kml xmlns="http://www.opengis.net/kml/2.2"><Placemark><name>A</name><Point><coordinates>8.5,47.4,0</coordinates></Point></Placemark></kml>"#;
const TEXT_CRC: u32 = 0x017b_1f42;
/// [`TEXT`] packed with deflate, 109 bytes.
const PACKED: &str = "4d8d410a83400c45af525c4b52c4529134e00dbcc260830ece64c4094c8f5f2d5db87af079fc\
476b0cb74f0c9a5fd562b6f588a514489be8ec33a8181e0636d0544c63709344b7af4ceaa2f040f8238dc9ab314d29ed6f\
afce2473078fba7d425bdf09af3be15fc6cbdbd9e02f";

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
struct Part {
    name: &'static str,
    method: u16,
    flags: u16,
    data: Vec<u8>,
    crc: u32,
    size: u32,
    local_extra: usize,
    extra: usize,
}

fn stored(name: &'static str, text: &[u8]) -> Part {
    Part {
        name,
        method: 0,
        flags: 0,
        data: text.to_vec(),
        crc: crc(text),
        size: text.len() as u32,
        local_extra: 0,
        extra: 0,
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
fn archive(parts: &[Part], comment: &[u8]) -> Vec<u8> {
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
        put(&mut directory, &[name, part.extra as u16, 0, 0, 0]);
        put_long(&mut directory, &[0, place]);
        directory.extend(part.name.bytes());
        directory.extend(vec![0; part.extra]);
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

fn unpacked(bytes: &[u8]) -> Result<Unpacked, Failure> {
    let mut source = Cursor::new(bytes);
    main_file(&mut source, TEXT_BYTES_MAX, &Progress::default())
}

fn text_of(bytes: &[u8]) -> (Vec<u8>, usize) {
    let found = unpacked(bytes).expect("an archive with a KML file");
    (found.text, found.more)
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
        extra: 5,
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
