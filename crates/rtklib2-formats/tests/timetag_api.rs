//! Public API of `rtklib2_formats::timetag` as another crate uses it (rule E12 of RR-82).
//! Expected bytes come from the C layout of `openfile_` (`src/stream.c:656-662`).

use rtklib2_core::time::Time;
use rtklib2_formats::timetag::{
    ENCODED_HEADER_LEN, PositionSize, TagHeader, TagRecord, decode_header, decode_record,
    encode_header, encode_record,
};

#[test]
fn header_built_with_new_round_trips() -> Result<(), Box<dyn std::error::Error>> {
    let start = Time::from_calendar([2023.0, 11.0, 14.0, 22.0, 13.0, 20.5])?;
    let mut header = TagHeader::new(String::from("rtklib2 0.1.0"), 5, start);
    // The caller sets a field by assignment.
    header.start_tick = 0x0102_0304;
    let bytes = encode_header(&header);
    assert_eq!(bytes.len(), ENCODED_HEADER_LEN);
    assert_eq!(&bytes[..28], b"TIMETAG RTKLIB rtklib2 0.1.0");
    assert_eq!(&bytes[60..64], &[0x04, 0x03, 0x02, 0x01]);
    assert_eq!(decode_header(&bytes)?, header);
    Ok(())
}

#[test]
fn records_round_trip() -> Result<(), Box<dyn std::error::Error>> {
    let record = TagRecord {
        tick: 250,
        position: 1 << 33,
    };
    let mut out = Vec::new();
    encode_record(record, PositionSize::Eight, &mut out)?;
    assert_eq!(decode_record(&out, PositionSize::Eight)?, record);
    assert!(encode_record(record, PositionSize::Four, &mut out).is_err());
    Ok(())
}
