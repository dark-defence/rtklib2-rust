// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The RTCM 3 frame: split a byte stream into frames and check the CRC-24Q, or give the
//! bytes of a frame with its CRC-24Q.
//!
//! The frame layout is the one of RTCM 3: the byte 0xD3, 6 reserved bits, a 10-bit
//! payload length, the payload and 3 bytes of CRC-24Q over all bytes before it. The
//! message number is the first 12 bits of the payload.
//!
//! The values of the constants of this module are RTKLIB-EX values, unless a doc says
//! otherwise.

use crate::Error;
use crate::navmsg::bits::{crc24q, get_bitu, set_bitu};

/// First byte of a frame.
pub(crate) const PREAMBLE: u8 = 0xD3;

/// Bytes before the payload: the preamble and the 2 bytes of the reserved bits and the
/// length.
pub(crate) const HEADER_LEN: usize = 3;

/// Bytes of the CRC-24Q after the payload.
pub(crate) const CRC_LEN: usize = 3;

/// Bits in a byte.
const BYTE_BITS: usize = 8;

/// Width of the CRC-24Q in bits.
const CRC_BITS: usize = 24;

/// Bit position of the payload length in the frame.
pub(crate) const LENGTH_POS: usize = 14;

/// Width of the payload length in bits.
pub(crate) const LENGTH_BITS: usize = 10;

/// Bit position of the message number in the frame.
pub(crate) const NUMBER_POS: usize = 24;

/// Width of the message number in bits.
pub(crate) const NUMBER_BITS: usize = 12;

/// Bit position of the first field after the message number.
pub(crate) const BODY_POS: usize = NUMBER_POS + NUMBER_BITS;

/// The reason of an error for a message that is too short or has a wrong size. The words
/// of the RTKLIB-EX trace message.
pub(super) const REASON_LENGTH: &str = "length error";

/// The length error of message `number`.
pub(super) fn length_error(number: u16) -> Error {
    Error::Rtcm3 {
        number,
        reason: REASON_LENGTH,
    }
}

/// Longest payload: the largest value of the 10-bit length.
pub(crate) const MAX_PAYLOAD: usize = 1023;

/// Shortest payload that holds a message number: 12 bits need 2 bytes.
const MIN_PAYLOAD: usize = 2;

/// One RTCM 3 message: the 3 header bytes and the payload, without the CRC.
///
/// A decoder reads fields at the bit positions of the whole frame (a payload field at
/// `24 + n`) and checks the length of the frame in bits.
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

    /// The message number: the first 12 bits of the payload.
    pub fn number(&self) -> u16 {
        self.number
    }

    /// The payload, with the message number in its first 12 bits.
    pub fn payload(&self) -> &[u8] {
        &self.buff[HEADER_LEN..]
    }

    /// The bytes of the frame as sent: the 3 header bytes, the payload and the 3 bytes of
    /// CRC-24Q over all bytes before it.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.buff.len() + CRC_LEN);
        bytes.extend_from_slice(&self.buff);
        bytes.resize(self.buff.len() + CRC_LEN, 0);
        // The 3 added bytes hold the 24 bits at the end of the frame.
        let _ = set_bitu(&mut bytes, self.bit_len(), CRC_BITS, crc24q(&self.buff));
        bytes
    }

    /// The size in bits of the header and the payload.
    pub(crate) fn bit_len(&self) -> usize {
        self.buff.len() * BYTE_BITS
    }

    /// The 3 header bytes and the payload.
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
    /// False starts: a 0xD3 whose frame has a wrong CRC. The search goes on from the
    /// next byte (KD-RC1).
    pub bad_crc: u64,
    /// Frames with a good CRC and a payload under 2 bytes that were dropped (KD-RC2).
    pub short_frames: u64,
    /// Bytes that are not part of a returned frame: other data, the 0xD3 of each false
    /// start and the bytes of the dropped short frames.
    pub skipped_bytes: u64,
}

/// Cuts RTCM 3 frames out of a byte stream.
///
/// Push bytes in pieces of any size with [`push`](Rtcm3Reader::push) and take frames with
/// [`next_frame`](Rtcm3Reader::next_frame) until it gives `None`. The result does not
/// depend on how the stream is split into pieces. The stream can hold other data: the
/// reader skips it and counts the bytes. No input is an error and no input makes a panic.
///
/// A frame starts at 0xD3. The length is the 10 bits at bit 14. The 6 reserved bits are
/// not read. A false start with a length holds the reader until that many bytes have
/// come, as in RTKLIB-EX.
///
/// Known differences from RTKLIB-EX:
///
/// - KD-RC1: after a wrong CRC the reader searches again from the byte after the 0xD3, as
///   the RTKLIB-EX file reader does when its rewind succeeds within the current input. A
///   candidate spanning files can request a seek before the current file; RTKLIB-EX does
///   not check that seek's return. Buffered recovery here makes no parity claim for that
///   case. The RTKLIB-EX stream reader drops the whole frame. A good frame inside the
///   bytes of a false start is not lost.
/// - KD-RC2: a frame with a good CRC and a payload under 2 bytes (for example the
///   keep-alive `D3 00 00 47 EA 4B`) is dropped, counted in `short_frames`, and its bytes
///   are counted in `skipped_bytes`. RTKLIB-EX takes the message number from bits that
///   run into the CRC and decodes no data. When those bits are the number of an
///   observation message 1001 to 1004 or 1009 to 1012, or an MSM number (1071 to 1137),
///   RTKLIB-EX also clears a finished epoch; the decoder keeps it until the next
///   observation message, whose header clears it the same way.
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
        self.next_frame_through(self.pending_len())
    }

    /// Bytes not retired by the parser, including a consumed incomplete prefix.
    pub(crate) fn pending_len(&self) -> usize {
        self.buf.len() - self.start
    }

    /// Drop only unread tail after a converter stop. Parser counters exclude these
    /// discarded bytes; the caller owns their accounting.
    pub(crate) fn retain_pending_prefix(&mut self, keep: usize) -> bool {
        if keep > self.pending_len() {
            return false;
        }
        self.buf.truncate(self.start + keep);
        true
    }

    /// Existing parser with a fixed visible endpoint. CRC rewind never moves this
    /// fence; the converter can stop within header, payload or CRC bytes.
    pub(crate) fn next_frame_through(&mut self, available: usize) -> Option<Rtcm3Frame> {
        let end = self.start + available.min(self.pending_len());
        loop {
            let pending = &self.buf[self.start..end];
            let Some(offset) = pending.iter().position(|&b| b == PREAMBLE) else {
                let all = pending.len();
                self.skip(all);
                return None;
            };
            self.skip(offset);
            let pending = &self.buf[self.start..end];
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
    //! Source of the expected rules: the RTKLIB-EX source (read), unless a test names
    //! another source.

    use super::*;

    /// Bounded visibility keeps the CRC rewind and the unread tail separate. The frame
    /// that is found inside the frame with the bad CRC is the recovery of the known
    /// difference KD-RC1 of the documentation of `Rtcm3Reader`. Source of the expected
    /// values: the comment of `Rtcm3Reader::next_frame_through` (a function of the
    /// crate, not of the public API).
    #[test]
    fn bounded_visibility_keeps_crc_rewind_and_unread_tail_separate() {
        let first = Rtcm3Frame::from_payload(&[0x3f, 0x50]).unwrap().to_bytes();
        let last = Rtcm3Frame::from_payload(&payload_of(19))
            .unwrap()
            .to_bytes();
        let mut outer = Rtcm3Frame::from_payload(&[first.clone(), last.clone()].concat())
            .unwrap()
            .to_bytes();
        *outer.last_mut().unwrap() ^= 1;
        let mut reader = Rtcm3Reader::new();
        reader.push(&outer);
        assert!(reader.next_frame_through(outer.len() - 1).is_none());
        assert_eq!(reader.stats().bad_crc, 0, "unseen CRC stays unread");
        assert_eq!(reader.next_frame().unwrap().number(), 1013);
        assert_eq!(reader.stats().bad_crc, 1);
        for visible in [1, 3, last.len() - 1] {
            let mut bounded = reader.clone();
            assert!(bounded.next_frame_through(visible).is_none());
            assert_eq!(bounded.stats().frames, 1, "no frame beyond fixed fence");
            let skipped = bounded.stats().skipped_bytes;
            assert!(bounded.retain_pending_prefix(visible));
            assert_eq!(bounded.pending_len(), visible);
            assert_eq!(bounded.stats().skipped_bytes, skipped);
            assert!(!bounded.retain_pending_prefix(visible + 1));
            bounded.push(&last[visible..]);
            assert_eq!(bounded.next_frame().unwrap().to_bytes(), last);
            assert_eq!(bounded.stats().frames, 2);
        }
        assert_eq!(
            reader.next_frame_through(last.len()).unwrap().to_bytes(),
            last
        );
        assert_eq!(reader.stats().frames, 2);
    }

    /// A made-up payload of `n` bytes that starts with the message number 1005 (0x3ED:
    /// bits 0011 1110 1101, then the 4 bits 0000 of the second byte).
    fn payload_of(n: usize) -> Vec<u8> {
        let mut payload = vec![0xA5; n];
        payload[0] = 0x3E;
        payload[1] = 0xD0;
        payload
    }

    /// `from_payload` writes the length at bits 14 to 23: the second byte keeps the 6
    /// reserved bits 0 and the 2 high bits of the length. Source of the expected values:
    /// the frame layout of RTCM 3, worked out by hand.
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

    /// 0, 1 and 1024 bytes give an error with number 0; 2 bytes are the shortest
    /// payload. Source of the expected values: the documentation of
    /// `Rtcm3Frame::from_payload`.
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

    /// Keep-alive frame: payload length 0, CRC good (literal made with a separate bit
    /// writer).
    const KEEP_ALIVE: [u8; 6] = [0xD3, 0x00, 0x00, 0x47, 0xEA, 0x4B];

    /// Frame of message 1005 with a 19-byte payload (literal made with a separate bit
    /// writer; the CRC-24Q of the first 22 bytes is 0x78A89E).
    const FRAME_1005: [u8; 25] = [
        0xD3, 0x00, 0x13, 0x3E, 0xD2, 0x63, 0x14, 0x36, 0xFD, 0xB8, 0x0D, 0xDE, 0x08, 0x00, 0x5B,
        0x2B, 0xC1, 0x08, 0xA7, 0xB9, 0x8D, 0x3D, 0x78, 0xA8, 0x9E,
    ];

    /// The same frame with the 6 reserved bits set to 1 (byte 1 = 0xFC). The reader does
    /// not read them. CRC 0xFA9BF4 (literal made with a separate bit writer).
    const FRAME_1005_RESERVED: [u8; 25] = [
        0xD3, 0xFC, 0x13, 0x3E, 0xD2, 0x63, 0x14, 0x36, 0xFD, 0xB8, 0x0D, 0xDE, 0x08, 0x00, 0x5B,
        0x2B, 0xC1, 0x08, 0xA7, 0xB9, 0x8D, 0x3D, 0xFA, 0x9B, 0xF4,
    ];

    /// All frames of a byte stream, pushed in pieces of `piece` bytes.
    fn read_all(bytes: &[u8], piece: usize) -> (Vec<Rtcm3Frame>, Rtcm3Reader) {
        let mut reader = Rtcm3Reader::new();
        let mut frames = Vec::new();
        for chunk in bytes.chunks(piece) {
            reader.push(chunk);
            while let Some(frame) = reader.next_frame() {
                frames.push(frame);
            }
        }
        (frames, reader)
    }

    /// Known difference KD-RC2 of the documentation of `Rtcm3Reader`: RTKLIB-EX decodes
    /// no data from the keep-alive frame `D3 00 00 47 EA 4B`; here it is dropped and
    /// counted. Expected values follow rtklib2's rule: 1 short frame, 6 skipped bytes,
    /// no frame.
    #[test]
    fn short_frame_is_dropped_and_counted() {
        let (frames, _) = read_all(&KEEP_ALIVE, 6);
        assert!(frames.is_empty());
        let mut reader = Rtcm3Reader::new();
        reader.push(&KEEP_ALIVE);
        assert!(reader.next_frame().is_none());
        let stats = reader.stats();
        assert_eq!(
            (stats.short_frames, stats.skipped_bytes, stats.frames),
            (1, 6, 0)
        );
    }

    /// A literal frame comes out whole and byte by byte; `to_bytes` gives the same bytes.
    #[test]
    fn literal_frame_is_read_in_any_split() {
        for piece in [25, 1, 7] {
            let (frames, reader) = read_all(&FRAME_1005, piece);
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].number(), 1005);
            assert_eq!(frames[0].payload(), &FRAME_1005[3..22]);
            assert_eq!(reader.stats().frames, 1);
        }
        assert_eq!(
            Rtcm3Frame::from_payload(&FRAME_1005[3..22])
                .unwrap()
                .to_bytes(),
            FRAME_1005
        );
    }

    /// Known difference KD-RC1 of the documentation of `Rtcm3Reader`: a false start
    /// `D3 00 05` fails the CRC and the good frame after it is found (the RTKLIB-EX
    /// stream reader drops the whole frame). Expected values follow rtklib2's rule.
    #[test]
    fn bad_crc_keeps_the_good_frame_inside() {
        let mut bytes = vec![0x00, 0xD3, 0x00, 0x05];
        bytes.extend_from_slice(&FRAME_1005);
        let (frames, reader) = read_all(&bytes, bytes.len());
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].number(), 1005);
        let stats = reader.stats();
        assert_eq!((stats.bad_crc, stats.frames), (1, 1));
        // skipped: 1 byte 0x00, the false 0xD3, and the 2 bytes 0x00 0x05 before the frame
        assert_eq!(stats.skipped_bytes, 4);
    }

    /// A frame without its last byte is not returned; the last byte completes it.
    #[test]
    fn cut_frame_waits_for_its_last_byte() {
        let mut reader = Rtcm3Reader::new();
        reader.push(&FRAME_1005[..24]);
        assert!(reader.next_frame().is_none());
        reader.push(&FRAME_1005[24..]);
        assert_eq!(reader.next_frame().map(|f| f.number()), Some(1005));
        assert!(reader.next_frame().is_none());
    }

    /// The reserved bits are not checked: the reader reads bits 14 to 23 only.
    #[test]
    fn reserved_bits_are_not_checked() {
        let (frames, _) = read_all(&FRAME_1005_RESERVED, 25);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].payload(), &FRAME_1005[3..22]);
    }

    /// The longest payload (1023 bytes) is a frame.
    #[test]
    fn longest_payload_is_a_frame() {
        let bytes = Rtcm3Frame::from_payload(&payload_of(MAX_PAYLOAD))
            .unwrap()
            .to_bytes();
        assert_eq!(bytes.len(), HEADER_LEN + MAX_PAYLOAD + CRC_LEN);
        let (frames, _) = read_all(&bytes, 100);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].payload().len(), MAX_PAYLOAD);
    }

    /// Skipped + returned + held bytes are the pushed bytes, and the split of the stream
    /// does not change the frames. The keep-alive frame gives 1 short frame (known
    /// difference KD-RC2 of the documentation of `Rtcm3Reader`), and the false start
    /// `D3 00 13 01` gives 1 bad CRC while the good frame inside it is found (known
    /// difference KD-RC1 of the same documentation); expected values follow rtklib2's
    /// rule for those two cases. The sum rule is the documentation of `ReaderStats`.
    #[test]
    fn stats_add_up_and_split_does_not_matter() {
        let mut bytes = b"junk".to_vec();
        bytes.extend_from_slice(&FRAME_1005);
        bytes.extend_from_slice(&KEEP_ALIVE);
        bytes.extend_from_slice(&[0xD3, 0x00, 0x13, 0x01]);
        bytes.extend_from_slice(
            &Rtcm3Frame::from_payload(&payload_of(40))
                .unwrap()
                .to_bytes(),
        );
        bytes.extend_from_slice(&FRAME_1005[..10]);
        let (whole, reader) = read_all(&bytes, bytes.len());
        for piece in [1, 3, 64] {
            let (frames, other) = read_all(&bytes, piece);
            assert_eq!(frames, whole);
            assert_eq!(other.stats(), reader.stats());
        }
        let stats = reader.stats();
        // the literal frame and the made frame; the false start `D3 00 13 01` fails the CRC
        assert_eq!(whole.len(), 2);
        assert_eq!((stats.bad_crc, stats.short_frames), (1, 1));
        let returned: usize = whole.iter().map(|f| f.buff().len() + CRC_LEN).sum();
        let held = reader.buf.len() - reader.start;
        assert_eq!(stats.skipped_bytes as usize + returned + held, bytes.len());
        assert_eq!(held, 10);
    }

    /// `to_bytes` adds the CRC-24Q: the literal frames were made with a separate writer.
    #[test]
    fn to_bytes_gives_the_literal_frames() {
        let frame = Rtcm3Frame::from_payload(&FRAME_1005[3..22]).unwrap();
        assert_eq!(frame.to_bytes(), FRAME_1005);
        // A frame without payload cannot come from `from_payload`; its 3 header bytes
        // are enough to check the CRC of the keep-alive frame.
        let keep_alive = Rtcm3Frame::from_buff(KEEP_ALIVE[..HEADER_LEN].to_vec());
        assert_eq!(keep_alive.to_bytes(), KEEP_ALIVE);
    }
}
