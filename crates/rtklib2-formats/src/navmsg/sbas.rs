// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! SBAS messages and the GEO navigation message (message type 9).
//!
//! [`SbasMessage`] is the C type `sbsmsg_t` (`src/rtklib.h:774-778`) without the field
//! `rcv`, which only the C real-time server sets (`src/rtksvr.c:228`).
//! [`SbasMessage::from_words`] ports `sbsdecodemsg` (`src/sbas.c:903-924`): a message of 8
//! words of a receiver, with the CRC test. The UBX decoder of RXM-SFRBX makes the message
//! with the rule of C `decode_snav` (`src/rcv/ublox.c:1168-1187`, in `ubx::sfrbx`).
//! [`SbasNav`] ports the type 9 arm of `sbsupdatecorr` (`src/sbas.c:426-453`) and
//! `decode_sbstype9` (`src/sbas.c:226-268`), with the records that C keeps in `nav->seph`
//! of the decoder (`src/rcvraw.c:1347-1360`). The other message types (the corrections)
//! give nothing. The module uses only `core` and `alloc` items.

use super::bits;
use rtklib2_core::time::Time;

/// Bytes of an SBAS message (`msg[29]`, `src/rtklib.h:774-778`).
pub const MESSAGE_BYTES: usize = 29;

/// Words of a receiver that make an SBAS message (`src/sbas.c:916-923`).
pub const MESSAGE_WORDS: usize = 8;

/// Bytes of a 32 bit word.
const WORD_BYTES: usize = 4;

/// Tolerance that is added to the time of week before it is cut to whole seconds. C:
/// `DTTOL`, `src/rtklib.h:260`.
const DTTOL: f64 = 0.025;

/// Mask of the CRC in the last word (`src/sbas.c:923`).
const CRC_MASK: u32 = 0xFF_FFFF;

/// Shift of the last word that gives the last byte of the message (`src/sbas.c:919`).
const LAST_WORD_SHIFT: u32 = 18;

/// Mask of the last byte of the message: only its 2 high bits are data (`src/sbas.c:919`,
/// `src/rcv/ublox.c:1185`).
const LAST_BYTE_MASK: u8 = 0xC0;

/// The CRC covers the message shifted by 6 bits: 24 bits of preamble and header and so
/// on, then the data (`src/sbas.c:920-921`).
const CRC_SHIFT: u32 = 6;

/// Shift of the second byte that gives the message type (`src/sbas.c:595`).
const TYPE_SHIFT: u32 = 2;

/// An SBAS message of 250 bits.
///
/// This is the C type `sbsmsg_t` (`src/rtklib.h:774-778`) without the field `rcv`, which
/// only the C real-time server sets (`src/rtksvr.c:228`). The week and the time of week
/// are those of the time of reception.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SbasMessage {
    /// GPS week of the reception.
    pub week: i32,
    /// Time of week of the reception (s, whole seconds).
    pub tow: i32,
    /// PRN of the satellite, 120 to 158.
    pub prn: u8,
    /// The message: 250 bits, most significant bit first, the low 6 bits of the last byte
    /// are 0.
    pub msg: [u8; MESSAGE_BYTES],
}

impl SbasMessage {
    /// Makes the message from the 8 words of a receiver that hold it, with the time of
    /// reception `time`.
    ///
    /// C: `sbsdecodemsg`, `src/sbas.c:903-924`. The words hold the first 28 bytes of the
    /// message, most significant byte first, and in the last word the 2 last data bits
    /// (bits 24 and 25) and the CRC-24Q (the low 24 bits). Gives `None` when the CRC does
    /// not match (C returns 0). C also returns 0 for a time 0; here the caller gives a time.
    pub fn from_words(time: Time, prn: u8, words: &[u32; MESSAGE_WORDS]) -> Option<SbasMessage> {
        let (week, tow) = time.to_gps_week();
        let mut msg = [0_u8; MESSAGE_BYTES];
        for (bytes, word) in msg
            .chunks_exact_mut(WORD_BYTES)
            .zip(&words[..MESSAGE_WORDS - 1])
        {
            bytes.copy_from_slice(&word.to_be_bytes()); // src/sbas.c:916-918
        }
        let last = words[MESSAGE_WORDS - 1];
        msg[MESSAGE_BYTES - 1] = (last >> LAST_WORD_SHIFT) as u8 & LAST_BYTE_MASK; // src/sbas.c:919
        let mut f = [0_u8; MESSAGE_BYTES];
        f[0] = msg[0] >> CRC_SHIFT;
        for (out, pair) in f[1..].iter_mut().zip(msg.windows(2)) {
            *out = (pair[1] >> CRC_SHIFT) | (pair[0] << (u8::BITS - CRC_SHIFT)); // src/sbas.c:920
        }
        (bits::crc24q(&f) == last & CRC_MASK).then_some(SbasMessage {
            week,
            tow: (tow + DTTOL) as i32, // src/sbas.c:914
            prn,
            msg,
        })
    }

    /// The message type, 0 to 63: the bits 8 to 13 of the message (C `sbsoutmsg`,
    /// `src/sbas.c:595`; the same bits as `getbitu(msg,8,6)` in `src/sbas.c:428`).
    pub fn message_type(&self) -> u8 {
        self.msg[1] >> TYPE_SHIFT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Source: the first SBAS frame of the public log `testdata/raw/ubx_20080526.ubx` and
    // line 1 of the C log `testdata/reference/ubx_20080526.sbs` (made by `convbin -s`).
    // C line 1: `1481 107965 129  2 : 53099FFD...BB9B80`. The values are worked by hand
    // from `src/sbas.c:903-924`.
    const WORDS: [u32; MESSAGE_WORDS] = [
        0x5309_9FFD,
        0xFFDF_FDFF,
        0xC005_FFDF,
        0xFDFF_FFF5,
        0xFFDF_FC00,
        0x5FFF_FBB9,
        0xFBB9_BB9B,
        0x6ED5_5323,
    ];
    const C_LINE_HEX: &str = "53099FFDFFDFFDFFC005FFDFFDFFFFF5FFDFFC005FFFFBB9FBB9BB9B80";

    fn bytes_of(hex: &str) -> [u8; MESSAGE_BYTES] {
        let mut out = [0_u8; MESSAGE_BYTES];
        for (byte, pair) in out.iter_mut().zip(hex.as_bytes().chunks(2)) {
            *byte = u8::from_str_radix(core::str::from_utf8(pair).unwrap(), 16).unwrap();
        }
        out
    }

    fn time(tow: f64) -> Time {
        Time::from_gps_week(1481, tow).unwrap()
    }

    /// The words of the first frame of the public log give the bytes of C log line 1.
    #[test]
    fn words_of_the_c_log_give_the_message() {
        let m = SbasMessage::from_words(time(107_964.999), 129, &WORDS).unwrap();
        assert_eq!((m.week, m.tow, m.prn), (1481, 107_965, 129));
        assert_eq!(m.msg, bytes_of(C_LINE_HEX));
        assert_eq!(m.message_type(), 2);
    }

    /// The CRC test (`src/sbas.c:923`): a changed CRC bit gives `None`.
    #[test]
    fn crc_failure_gives_none() {
        let mut words = WORDS;
        words[MESSAGE_WORDS - 1] = 0x6ED5_5322;
        assert_eq!(
            SbasMessage::from_words(time(107_964.999), 129, &words),
            None
        );
    }

    /// `(int)(tow+DTTOL)` (`src/sbas.c:914`): 99.98 + 0.025 gives 100, 99.97 + 0.025 gives
    /// 99.
    #[test]
    fn tow_takes_dttol() {
        let tow = |t| SbasMessage::from_words(time(t), 129, &WORDS).unwrap().tow;
        assert_eq!(tow(99.98), 100);
        assert_eq!(tow(99.97), 99);
    }
}
