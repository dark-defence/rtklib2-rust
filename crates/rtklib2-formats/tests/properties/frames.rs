use super::runner::check;
use proptest::prelude::*;
use rtklib2_formats::rtcm3::{Rtcm3Frame, Rtcm3Reader};
use rtklib2_formats::ubx::{Frame, FrameReader, MAX_PAYLOAD};

// UBX-22008968 R01 sections 3.2 and 3.4: class, ID, U2 length, payload, checksum.
#[test]
fn ubx_envelope_keeps_payload_across_chunks() {
    check(
        64,
        0x7562_7820,
        (
            any::<u8>(),
            any::<u8>(),
            prop::collection::vec(any::<u8>(), 0..65),
            prop::collection::vec(1_usize..33, 1..17),
        ),
        |(class, id, small, chunks)| {
            for payload in [Vec::new(), small.clone(), vec![class; MAX_PAYLOAD]] {
                let frame = Frame::new(class, id, payload.clone()).unwrap();
                let bytes = frame.to_bytes();
                assert_eq!(&bytes[..4], &[0xb5, 0x62, class, id]);
                assert_eq!(
                    usize::from(u16::from_le_bytes([bytes[4], bytes[5]])),
                    payload.len()
                );
                assert_eq!(&bytes[6..bytes.len() - 2], payload);
                let mut reader = FrameReader::new();
                let mut decoded = Vec::new();
                let mut at = 0;
                for size in chunks.iter().cycle() {
                    let end = (at + size).min(bytes.len());
                    reader.push(&bytes[at..end]);
                    while let Some(frame) = reader.next_frame() {
                        decoded.push(frame);
                    }
                    at = end;
                    if at == bytes.len() {
                        break;
                    }
                }
                assert_eq!(decoded.len(), 1);
                assert_eq!((decoded[0].class(), decoded[0].id()), (class, id));
                assert_eq!(decoded[0].payload(), payload);
                assert_eq!(decoded[0].to_bytes().len(), bytes.len());
                assert!(reader.next_frame().is_none());
                assert_eq!(reader.stats().frames, 1);
                assert_eq!(reader.stats().bad_checksums, 0);
                assert_eq!(reader.stats().too_long, 0);
                assert_eq!(reader.stats().skipped_bytes, 0);
            }
            Ok(())
        },
    );
}

// RTCM 10403.3 framing: 10-bit length, 12-bit message number, CRC-24Q.
#[test]
fn rtcm_envelope_keeps_number_and_payload_across_chunks() {
    check(
        64,
        0x7274_636d,
        (
            0_u16..=4095,
            prop::collection::vec(any::<u8>(), 2..65),
            1_usize..65,
        ),
        |(number, small, chunk)| {
            for mut payload in [vec![0; 2], small, vec![0x5a; 1023]] {
                payload[0] = (number >> 4) as u8;
                payload[1] = (payload[1] & 15) | ((number & 15) as u8) << 4;
                let frame = Rtcm3Frame::from_payload(&payload).unwrap();
                let bytes = frame.to_bytes();
                assert_eq!(bytes[0], 0xd3);
                assert_eq!(
                    (usize::from(bytes[1] & 3) << 8) | usize::from(bytes[2]),
                    payload.len()
                );
                let mut reader = Rtcm3Reader::new();
                let mut decoded = Vec::new();
                for piece in bytes.chunks(chunk) {
                    reader.push(piece);
                    while let Some(frame) = reader.next_frame() {
                        decoded.push(frame);
                    }
                }
                assert_eq!(decoded.len(), 1);
                assert_eq!(decoded[0].number(), number);
                assert_eq!(decoded[0].payload(), payload);
                assert_eq!(decoded[0].to_bytes().len(), bytes.len());
                assert!(reader.next_frame().is_none());
                assert_eq!(reader.stats().frames, 1);
                assert_eq!(reader.stats().bad_crc, 0);
                assert_eq!(reader.stats().short_frames, 0);
                assert_eq!(reader.stats().skipped_bytes, 0);
                assert_eq!(super::transmitted(frame).payload(), payload);
            }
            Ok(())
        },
    );
}
