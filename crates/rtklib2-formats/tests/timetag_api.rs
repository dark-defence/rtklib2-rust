//! Public API of `rtklib2_formats::timetag` as another crate uses it. Expected bytes of
//! the header come from the layout of a time tag file in the RTKLIB-EX stream source
//! (read).

use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::timetag::{
    ENCODED_HEADER_LEN, FILE_TIME_HEADER_LEN, PositionSize, TagHeader, TagRecord, decode_file_time,
    decode_header, decode_record, encode_header, encode_record,
};

#[test]
fn header_built_with_new_round_trips() -> Result<(), Box<dyn std::error::Error>> {
    let start = Time::from_calendar(CalendarFields::from_raw([
        2023.0, 11.0, 14.0, 22.0, 13.0, 20.5,
    ]))?;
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

/// The error for a position that does not fit 4 bytes is known difference KD-T2 of
/// `rtklib2_formats::timetag`: RTKLIB-EX cuts the position to 4 bytes.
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

/// The errors of `decode_header` are known difference KD-T3 of
/// `rtklib2_formats::timetag`: RTKLIB-EX does not test the text of the header, takes any
/// fraction, and with fewer than 76 bytes sets the start tick to 0 and goes on.
#[test]
fn converter_file_time_and_replay_have_distinct_contracts() {
    // The file time reader of `convbin` (RTKLIB-EX source, read) takes 68 bytes and seven
    // prefix bytes, with no fraction. Replay reads all 76 bytes.
    let start = Time::from_calendar(CalendarFields::from_raw([
        2013.0, 1.0, 5.0, 23.0, 59.0, 59.75,
    ]))
    .unwrap();
    let mut bytes = encode_header(&TagHeader::new("test".into(), 0, start));
    let whole = Time::from_parts(start.secs(), 0.0).unwrap();
    assert_eq!(decode_file_time(&bytes).unwrap(), whole);
    assert_eq!(
        decode_file_time(&bytes[..FILE_TIME_HEADER_LEN]).unwrap(),
        whole
    );
    assert!(decode_header(&bytes[..FILE_TIME_HEADER_LEN]).is_err());
    bytes[7..14].copy_from_slice(b"xxxxxxx");
    bytes[68..].copy_from_slice(&f64::NAN.to_le_bytes());
    assert_eq!(decode_file_time(&bytes).unwrap(), whole);
    assert!(decode_header(&bytes).is_err());
    assert!(decode_file_time(&bytes[..67]).is_err());
    bytes[0] = b'X';
    assert!(decode_file_time(&bytes).is_err());
}
