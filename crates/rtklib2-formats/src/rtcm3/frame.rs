// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The RTCM 3 frame: split a byte stream into frames and check the CRC-24Q.
//!
//! The frame layout is the one of C `input_rtcm3` (`src/rtcm.c:278-307`): the byte 0xD3, 6
//! reserved bits, a 10-bit payload length, the payload and 3 bytes of CRC-24Q over all
//! bytes before it. The message number is the first 12 bits of the payload.

use crate::Error;
use crate::navmsg::bits::{get_bitu, set_bitu};

/// First byte of a frame (`RTCM3PREAMB`, `src/rtcm.c:58`).
pub(crate) const PREAMBLE: u8 = 0xD3;

/// Bytes before the payload: the preamble and the 2 bytes of the reserved bits and the
/// length (C reads the length when `nbyte==3`, `src/rtcm.c:290-291`).
pub(crate) const HEADER_LEN: usize = 3;

/// Bits in a byte (`len*8`, `src/rtcm.c:300`).
const BYTE_BITS: usize = 8;

/// Bit position of the payload length in the frame (`getbitu(buff,14,10)`,
/// `src/rtcm.c:291`).
pub(crate) const LENGTH_POS: usize = 14;

/// Width of the payload length in bits (`src/rtcm.c:291`).
pub(crate) const LENGTH_BITS: usize = 10;

/// Bit position of the message number in the frame (`getbitu(buff,24,12)`,
/// `src/rtcm3.c:2729`).
pub(crate) const NUMBER_POS: usize = 24;

/// Width of the message number in bits (`src/rtcm3.c:2729`).
pub(crate) const NUMBER_BITS: usize = 12;

/// Longest payload: the largest value of the 10-bit length (`src/rtcm.c:291`).
pub(crate) const MAX_PAYLOAD: usize = 1023;

/// Shortest payload that holds a message number: 12 bits need 2 bytes.
const MIN_PAYLOAD: usize = 2;

/// One RTCM 3 message: the 3 header bytes and the payload, without the CRC.
///
/// This is the content of the C buffer `rtcm->buff[0..len]` (`len` of `src/rtcm.c:291`), so
/// a decoder reads fields at the C bit positions (a payload field at `24 + n`) and checks
/// the C length `len*8`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rtcm3Frame {
    number: u16,
    buff: Vec<u8>,
}

impl Rtcm3Frame {
    /// Makes a frame from a payload: adds the header with the length. The message number
    /// is the first 12 bits of the payload.
    ///
    /// Gives [`Error::Rtcm3`] with number 0 when the payload has less than 2 bytes or more
    /// than 1023 bytes.
    ///
    /// ```
    /// use rtklib2_formats::rtcm3::Rtcm3Frame;
    ///
    /// let frame = Rtcm3Frame::from_payload(&[0x3e, 0xd0]).unwrap();
    /// assert_eq!(frame.number(), 1005);
    /// assert_eq!(frame.payload(), [0x3e, 0xd0]);
    /// ```
    pub fn from_payload(payload: &[u8]) -> Result<Rtcm3Frame, Error> {
        if payload.len() < MIN_PAYLOAD {
            return Err(Error::Rtcm3 {
                number: 0,
                reason: "payload is shorter than 2 bytes",
            });
        }
        if payload.len() > MAX_PAYLOAD {
            return Err(Error::Rtcm3 {
                number: 0,
                reason: "payload is longer than 1023 bytes",
            });
        }
        let mut buff = vec![0_u8; HEADER_LEN];
        buff[0] = PREAMBLE;
        // The length is at most 1023 here, so it fits in 10 bits and in a u32.
        let length = payload.len() as u32;
        // The buffer has 3 bytes, so the 10 bits at position 14 are inside it.
        let _ = set_bitu(&mut buff, LENGTH_POS, LENGTH_BITS, length);
        buff.extend_from_slice(payload);
        Ok(Rtcm3Frame::from_buff(buff))
    }

    /// Makes a frame from header and payload bytes. The caller has checked that the
    /// payload has at least 2 bytes.
    fn from_buff(buff: Vec<u8>) -> Rtcm3Frame {
        let number = get_bitu(&buff, NUMBER_POS, NUMBER_BITS).unwrap_or(0);
        Rtcm3Frame {
            number: number as u16,
            buff,
        }
    }

    /// The message number: the first 12 bits of the payload (`src/rtcm3.c:2729`).
    pub fn number(&self) -> u16 {
        self.number
    }

    /// The payload, with the message number in its first 12 bits.
    pub fn payload(&self) -> &[u8] {
        &self.buff[HEADER_LEN..]
    }

    /// The size of C `rtcm->len*8`: the bits of the header and the payload.
    pub(crate) fn bit_len(&self) -> usize {
        self.buff.len() * BYTE_BITS
    }

    /// The bytes of C `rtcm->buff[0..len]`: 3 header bytes and the payload.
    pub(crate) fn buff(&self) -> &[u8] {
        &self.buff
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up payload of `n` bytes that starts with the message number 1005 (0x3ED:
    /// bits 0011 1110 1101, then the 4 bits 0000 of the second byte).
    fn payload_of(n: usize) -> Vec<u8> {
        let mut payload = vec![0xA5; n];
        payload[0] = 0x3E;
        payload[1] = 0xD0;
        payload
    }

    /// `from_payload` writes the length at bits 14 to 23 (`src/rtcm.c:291`): the second
    /// byte keeps the 6 reserved bits 0 and the 2 high bits of the length.
    #[test]
    fn from_payload_writes_header_and_number() {
        // 19 bytes: 0000 0000 | 0001 0011 in the 10 bits after the 6 reserved bits.
        let frame = Rtcm3Frame::from_payload(&payload_of(19)).unwrap();
        assert_eq!(frame.buff()[..HEADER_LEN], [0xD3, 0x00, 0x13]);
        assert_eq!(frame.number(), 1005);
        assert_eq!(frame.payload().len(), 19);
        // 1023 bytes: all 10 length bits are 1: byte 1 = 0000 0011, byte 2 = 1111 1111.
        let frame = Rtcm3Frame::from_payload(&payload_of(1023)).unwrap();
        assert_eq!(frame.buff()[..HEADER_LEN], [0xD3, 0x03, 0xFF]);
        assert_eq!(frame.payload().len(), 1023);
        // 258 bytes = 0x102: byte 1 = 0000 0001, byte 2 = 0000 0010.
        let frame = Rtcm3Frame::from_payload(&payload_of(258)).unwrap();
        assert_eq!(frame.buff()[..HEADER_LEN], [0xD3, 0x01, 0x02]);
    }

    /// 0, 1 and 1024 bytes give an error with number 0; 2 bytes are the shortest payload.
    #[test]
    fn from_payload_rejects_a_payload_of_wrong_size() {
        for payload in [vec![], vec![0x3E], payload_of(1024)] {
            match Rtcm3Frame::from_payload(&payload) {
                Err(Error::Rtcm3 { number: 0, .. }) => {}
                other => panic!("size {}: {other:?}", payload.len()),
            }
        }
        assert!(Rtcm3Frame::from_payload(&payload_of(2)).is_ok());
    }
}
