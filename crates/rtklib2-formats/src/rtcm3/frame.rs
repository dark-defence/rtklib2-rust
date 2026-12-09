// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The RTCM 3 frame: split a byte stream into frames and check the CRC-24Q.
//!
//! The frame layout is the one of C `input_rtcm3` (`src/rtcm.c:278-307`): the byte 0xD3, 6
//! reserved bits, a 10-bit payload length, the payload and 3 bytes of CRC-24Q over all
//! bytes before it. The message number is the first 12 bits of the payload.

use crate::Error;
use crate::navmsg::bits::{crc24q, get_bitu, set_bitu};

/// First byte of a frame (`RTCM3PREAMB`, `src/rtcm.c:58`).
pub(crate) const PREAMBLE: u8 = 0xD3;

/// Bytes before the payload: the preamble and the 2 bytes of the reserved bits and the
/// length (C reads the length when `nbyte==3`, `src/rtcm.c:290-291`).
pub(crate) const HEADER_LEN: usize = 3;

/// Bits in a byte (`len*8`, `src/rtcm.c:300`).
const BYTE_BITS: usize = 8;

/// Bytes of the CRC-24Q after the payload (`getbitu(buff,len*8,24)`, `src/rtcm.c:300`).
const CRC_LEN: usize = 3;

/// Width of the CRC-24Q in bits (`src/rtcm.c:300`).
const CRC_BITS: usize = 24;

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

/// Counters of an [`Rtcm3Reader`].
///
/// The sum of `skipped_bytes`, the bytes of the returned frames (header, payload and CRC)
/// and the bytes that the reader still holds is the number of bytes that were pushed.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReaderStats {
    /// Frames with a good CRC that were returned.
    pub frames: u64,
    /// Frames that were dropped because the CRC was wrong.
    pub bad_crc: u64,
    /// Frames with a good CRC and a payload under 2 bytes that were dropped (KD-RC2).
    pub short_frames: u64,
    /// Bytes that are not part of a returned frame: other data, the bytes of the false
    /// starts and the dropped short frames.
    pub skipped_bytes: u64,
}

/// Cuts RTCM 3 frames out of a byte stream.
///
/// Push bytes in pieces of any size with [`push`](Rtcm3Reader::push) and take frames with
/// [`next_frame`](Rtcm3Reader::next_frame) until it gives `None`. The result does not
/// depend on how the stream is split into pieces. The stream can hold other data: the
/// reader skips it and counts the bytes. No input is an error and no input makes a panic.
///
/// A frame starts at 0xD3. The length is the 10 bits at bit 14 (`src/rtcm.c:291`). The 6
/// reserved bits are not read: C does not read them either. A false start with a length
/// holds the reader until that many bytes have come, as in C.
///
/// Known differences from C:
///
/// - KD-RC1: after a wrong CRC the reader searches again from the byte after the 0xD3, as
///   the C file reader does (`input_rtcm3f`, `src/rtcm.c:343-347`). The C stream reader
///   drops the whole frame (`src/rtcm.c:296-302`). A good frame inside the bytes of a false
///   start is not lost.
/// - KD-RC2: a frame with a good CRC and a payload under 2 bytes (for example the
///   keep-alive `D3 00 00 47 EA 4B`) is dropped, counted in `short_frames`, and its bytes
///   are counted in `skipped_bytes`. C reads the message number from the CRC bits
///   (`src/rtcm3.c:2729`) and decodes no data.
///
/// The reader drops the bytes that it has used.
#[derive(Clone, Debug, Default)]
pub struct Rtcm3Reader {
    buf: Vec<u8>,
    /// Index of the first byte of `buf` that is not used yet.
    start: usize,
    stats: ReaderStats,
}

impl Rtcm3Reader {
    /// Makes a reader with no data.
    pub fn new() -> Rtcm3Reader {
        Rtcm3Reader::default()
    }

    /// Adds bytes of the stream. An empty slice is allowed.
    pub fn push(&mut self, bytes: &[u8]) {
        if self.start > 0 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        self.buf.extend_from_slice(bytes);
    }

    /// The next frame with a good CRC, or `None` when the bytes pushed so far hold no
    /// complete frame.
    pub fn next_frame(&mut self) -> Option<Rtcm3Frame> {
        loop {
            let pending = &self.buf[self.start..];
            let Some(offset) = pending.iter().position(|&b| b == PREAMBLE) else {
                let all = pending.len();
                self.skip(all);
                return None;
            };
            self.skip(offset);
            let pending = &self.buf[self.start..];
            if pending.len() < HEADER_LEN {
                return None;
            }
            let length = get_bitu(pending, LENGTH_POS, LENGTH_BITS)? as usize;
            let covered = HEADER_LEN + length;
            let total = covered + CRC_LEN;
            if pending.len() < total {
                return None;
            }
            let crc = get_bitu(pending, covered * BYTE_BITS, CRC_BITS)?;
            if crc24q(&pending[..covered]) != crc {
                self.stats.bad_crc += 1;
                self.skip(1);
                continue;
            }
            if length < MIN_PAYLOAD {
                self.stats.short_frames += 1;
                self.skip(total);
                continue;
            }
            let frame = Rtcm3Frame::from_buff(pending[..covered].to_vec());
            self.start += total;
            self.stats.frames += 1;
            return Some(frame);
        }
    }

    /// The counters of the reader.
    pub fn stats(&self) -> ReaderStats {
        self.stats
    }

    /// Drops `count` bytes that are not part of a frame.
    fn skip(&mut self, count: usize) {
        self.start += count;
        self.stats.skipped_bytes += count as u64;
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
