//! Tests of the first look at a file.

use super::*;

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
