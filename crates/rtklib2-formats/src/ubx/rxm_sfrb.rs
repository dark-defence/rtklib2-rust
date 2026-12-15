// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! UBX-RXM-SFRB of u-blox 6 receivers: one subframe buffer of a GPS or SBAS satellite.
//!
//! The message is not in UBX-22008968 R01. The layout is the one that C reads
//! (`decode_rxmsfrb`, `src/rcv/ublox.c:1277-1312` at the reference commit). The id and the
//! name come from C (`ID_RXMSFRB`, `src/rcv/ublox.c:91`; comment `src/rcv/ublox.c:1276`).
//!
//! # Layout (C offsets, little-endian)
//!
//! `chn` U1 at 0 (C does not read it), `svid` U1 at 1 (the PRN), then 10 words `dwrd` U4
//! at 2, 6, ..., 38. The payload has 42 bytes.
//!
//! # Rules
//!
//! - A GPS satellite (PRN 1 to 32): each word holds 24 data bits in its low 24 bits, C
//!   keeps only these (`setbitu(buff,24*i,24,U4(p))`, `src/rcv/ublox.c:1298`).
//!   [`RxmSfrb::sfrbx`] gives the message as an [`Sfrbx`] with
//!   `(word & 0x00FF_FFFF) << 6`: the layout of an RXM-SFRBX word without its 6 parity
//!   bits. The one owner of the subframe rules is
//!   [`SfrbxDecoder`](super::sfrbx::SfrbxDecoder); this module has none.
//! - An SBAS satellite (PRN 120 and above, `src/rcv/ublox.c:1291`): C decodes the message
//!   (`sbsdecodemsg`, `src/rcv/ublox.c:1306-1309`); [`RxmSfrb::sbas_message`] gives it.
//! - A PRN with no satellite is an error in C (`src/rcv/ublox.c:1293-1296`).
//!   [`RxmSfrb::satellite`] gives `None`.
//!
//! # Known differences from C
//!
//! - KD-U6-2. A payload below 42 bytes is an error ([`Error::Ubx`]; the decoder counts it
//!   in `bad_messages`). C tests `raw->len<42` (`src/rcv/ublox.c:1286`), where `raw->len`
//!   is the payload plus 8, so it accepts a payload from 34 bytes and reads past it. A
//!   longer payload is accepted; the bytes after the words are ignored.
//!
//! ```
//! use rtklib2_formats::ubx::Message;
//! use rtklib2_formats::ubx::rxm_sfrb::RxmSfrb;
//!
//! // Channel 3, PRN 5, ten words.
//! let mut payload = vec![3, 5];
//! for word in 0..10u32 {
//!     payload.extend(word.to_le_bytes());
//! }
//! let message = RxmSfrb::from_payload(&payload).unwrap();
//! assert_eq!(message.satellite().unwrap().to_string(), "G05");
//! assert_eq!(message.sfrbx().words[9], 9 << 6);
//! ```

use rtklib2_core::sat::Satellite;

use super::Message;
use super::frame::Fields;
use super::rxm_raw::rxm_satellite;
use super::sfrbx::Sfrbx;
use crate::Error;
use crate::navmsg::sbas::{MESSAGE_WORDS, SbasMessage};
use rtklib2_core::time::Time;

/// Class of UBX-RXM (3.17).
const CLASS_RXM: u8 = 0x02;

/// Id of UBX-RXM-SFRB. C: `ID_RXMSFRB 0x0211`, `src/rcv/ublox.c:91`.
const ID_RXM_SFRB: u8 = 0x11;

/// Byte offset of `svid`: C `U1(p+1)` (`src/rcv/ublox.c:1290`).
const SVID_AT: usize = 1;

/// Byte offset of the first word: C `p+=2` (`src/rcv/ublox.c:1298`).
const WORDS_AT: usize = 2;

/// Size of one word (U4).
const WORD_LEN: usize = 4;

/// Number of words of a subframe: C `i<10` (`src/rcv/ublox.c:1298`).
const WORD_COUNT: usize = 10;

/// Size of the payload: `chn`, `svid` and 10 words.
const PAYLOAD_LEN: usize = WORDS_AT + WORD_COUNT * WORD_LEN;

/// Bits of a word that C keeps: `setbitu(buff,24*i,24,U4(p))`, `src/rcv/ublox.c:1298`.
const WORD_DATA_BITS: u32 = 24;

/// Parity bits at the low end of a word of RXM-SFRBX, which `GpsLnav::push` drops
/// (`src/rcv/ublox.c:892-924`; the words of an RXM-SFRB message have none).
const WORD_PARITY_BITS: u32 = 6;

/// UBX-RXM-SFRB: the PRN and the ten words of one subframe buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RxmSfrb {
    /// `svid`: the PRN as the receiver sends it.
    pub prn: u8,
    /// The words `dwrd`, as the receiver sends them (only the low 24 bits count for GPS).
    pub words: [u32; WORD_COUNT],
}

impl Message for RxmSfrb {
    const CLASS: u8 = CLASS_RXM;
    const ID: u8 = ID_RXM_SFRB;
    const NAME: &'static str = "RXM-SFRB";

    /// Reads the message. A payload below 42 bytes gives [`Error::Ubx`] (KD-U6-2).
    fn from_payload(payload: &[u8]) -> Result<RxmSfrb, Error> {
        let fields = Fields::new(CLASS_RXM, ID_RXM_SFRB, payload);
        fields.expect_min_len(PAYLOAD_LEN)?;
        let mut words = [0_u32; WORD_COUNT];
        for (n, word) in words.iter_mut().enumerate() {
            *word = fields.u4(WORDS_AT + n * WORD_LEN)?;
        }
        Ok(RxmSfrb {
            prn: fields.u1(SVID_AT)?,
            words,
        })
    }
}

impl RxmSfrb {
    /// The satellite of the PRN: SBAS from PRN 120, else GPS (`src/rcv/ublox.c:1291`).
    /// `None` when C finds no satellite number (`src/rcv/ublox.c:1293-1296`).
    pub fn satellite(&self) -> Option<Satellite> {
        rxm_satellite(self.prn)
    }

    /// The SBAS message of an SBAS PRN with the time of reception `time` (C `raw->time`):
    /// C `sbsdecodemsg(raw->time,prn,words,&raw->sbsmsg)` (`src/rcv/ublox.c:1307-1309`). C
    /// reads 10 words; the message uses the first 8 (`src/sbas.c:916-923`). `None` when
    /// the CRC does not match (C returns 0). The caller checks [`RxmSfrb::satellite`].
    pub fn sbas_message(&self, time: Time) -> Option<SbasMessage> {
        let words: &[u32; MESSAGE_WORDS] = self.words.first_chunk()?;
        SbasMessage::from_words(time, self.prn, words)
    }

    /// The message as an RXM-SFRBX message of a GPS satellite (`gnssId` 0, `sigId` 0): the
    /// words keep their low 24 bits, moved above 6 zero parity bits. C keeps the low 24
    /// bits of each word (`src/rcv/ublox.c:1298`). The result is meant for a GPS PRN; the
    /// caller checks [`RxmSfrb::satellite`].
    pub fn sfrbx(&self) -> Sfrbx {
        let data_mask = (1_u32 << WORD_DATA_BITS) - 1;
        Sfrbx {
            gnss_id: 0,
            sv_id: self.prn,
            sig_id: 0,
            freq_id: 0,
            chn: 0,
            version: 0,
            words: self
                .words
                .iter()
                .map(|word| (word & data_mask) << WORD_PARITY_BITS)
                .collect(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::Frame;
    use super::*;
    use rtklib2_core::sat::System;

    // Sources of the expected values: the C lines of `decode_rxmsfrb` that each test names
    // (`src/rcv/ublox.c:1277-1312` at the reference commit), worked by hand.

    pub(crate) fn payload(chn: u8, prn: u8, words: [u32; WORD_COUNT]) -> Vec<u8> {
        let mut bytes = vec![chn, prn];
        for word in words {
            bytes.extend(word.to_le_bytes());
        }
        bytes
    }

    const WORDS: [u32; WORD_COUNT] = [
        0x0000_0001,
        0x0000_0100,
        0x0001_0000,
        0x0100_0000,
        0xffff_ffff,
        0xff00_0000,
        0x00ff_ffff,
        0x1234_5678,
        0x0000_0000,
        0xabcd_ef01,
    ];

    /// Every field has its C offset (`src/rcv/ublox.c:1290`, `1298`): `chn` at 0 is not
    /// read, `svid` at 1, the words from 2. Bytes written one by one here.
    #[test]
    fn fields_are_read_at_the_c_offsets() {
        let mut bytes = vec![0x07, 0x1d]; // chn 7, svid 29
        for n in 0..10u8 {
            bytes.extend([n, 0x80, 0, n]); // word n = (n << 24) | 0x8000 | n
        }
        let message = RxmSfrb::from_payload(&bytes).unwrap();
        assert_eq!(message.prn, 29);
        for (n, word) in message.words.iter().enumerate() {
            let n = u32::try_from(n).unwrap();
            assert_eq!(*word, (n << 24) | 0x8000 | n);
        }
        let frame = Frame::new(RxmSfrb::CLASS, RxmSfrb::ID, bytes).unwrap();
        assert_eq!(frame.decode::<RxmSfrb>().unwrap().unwrap(), message);
        assert!(Frame::poll(0x02, 0x10).decode::<RxmSfrb>().is_none());
    }

    /// The words of the `Sfrbx` are `(w & 0x00FFFFFF) << 6` (`src/rcv/ublox.c:1298`: the
    /// low 24 bits). By hand, per word:
    ///   0x00000001 gives 0x00000040; 0x00000100 gives 0x00004000;
    ///   0x00010000 gives 0x00400000; 0x01000000 has no low bits, 0;
    ///   0xFFFFFFFF gives 0x00FFFFFF << 6 = 0x3FFFFFC0; 0xFF000000 gives 0;
    ///   0x00FFFFFF gives 0x3FFFFFC0; 0x12345678 gives 0x345678 << 6 = 0x0D159E00;
    ///   0 gives 0; 0xABCDEF01 gives 0xCDEF01 << 6 = 0x337BC040.
    #[test]
    fn sfrbx_words_keep_the_low_24_bits() {
        let message = RxmSfrb::from_payload(&payload(1, 7, WORDS)).unwrap();
        let sfrbx = message.sfrbx();
        assert_eq!(
            sfrbx,
            Sfrbx {
                gnss_id: 0,
                sv_id: 7,
                sig_id: 0,
                freq_id: 0,
                chn: 0,
                version: 0,
                words: vec![
                    0x0000_0040,
                    0x0000_4000,
                    0x0040_0000,
                    0,
                    0x3fff_ffc0,
                    0,
                    0x3fff_ffc0,
                    0x0d15_9e00,
                    0,
                    0x337b_c040,
                ],
            }
        );
    }

    /// The 10 words of the first SBAS frame of the public log `testdata/raw/ubx_20080526.ubx`
    /// (PRN 129); line 1 of the C log `testdata/reference/ubx_20080526.sbs` is its message.
    pub(crate) const SBAS_FRAME_WORDS: [u32; WORD_COUNT] = [
        0x5309_9FFD,
        0xFFDF_FDFF,
        0xC005_FFDF,
        0xFDFF_FFF5,
        0xFFDF_FC00,
        0x5FFF_FBB9,
        0xFBB9_BB9B,
        0x6ED5_5323,
        0x0000_022D,
        0x0010_1177,
    ];

    /// An SBAS frame gives the message (`src/rcv/ublox.c:1306-1309`). Source of the words:
    /// the first SBAS frame of the public log `testdata/raw/ubx_20080526.ubx` and line 1 of
    /// the C log `testdata/reference/ubx_20080526.sbs`: week 1481, time of week 107965,
    /// PRN 129, the bytes start with 0x53.
    #[test]
    fn sbas_words_give_the_message() {
        let words = SBAS_FRAME_WORDS;
        let message = RxmSfrb::from_payload(&payload(4, 129, words)).unwrap();
        let time = Time::from_gps_week(1481, 107_964.999).unwrap();
        let m = message.sbas_message(time).unwrap();
        assert_eq!((m.week, m.tow, m.prn, m.msg[0]), (1481, 107_965, 129, 0x53));
        let mut bad = words;
        bad[7] ^= 1;
        let message = RxmSfrb::from_payload(&payload(4, 129, bad)).unwrap();
        assert_eq!(message.sbas_message(time), None);
    }

    /// PRN rule of `src/rcv/ublox.c:1291-1296`: SBAS from 120 (PRN 120 to 158), else GPS
    /// (PRN 1 to 32); other PRNs have no satellite.
    #[test]
    fn satellite_of_the_prn() {
        let found = |prn: u8| {
            RxmSfrb::from_payload(&payload(0, prn, WORDS))
                .unwrap()
                .satellite()
                .map(|sat| (sat.system(), sat.prn()))
        };
        assert_eq!(found(1), Some((System::Gps, 1)));
        assert_eq!(found(32), Some((System::Gps, 32)));
        assert_eq!(found(0), None);
        assert_eq!(found(33), None);
        assert_eq!(found(119), None);
        assert_eq!(found(120), Some((System::Sbas, 120)));
        assert_eq!(found(158), Some((System::Sbas, 158)));
        assert_eq!(found(159), None);
    }

    /// KD-U6-2: below 42 bytes is an error; longer is accepted. By hand from
    /// `src/rcv/ublox.c:1286`: C accepts a payload from 34 bytes (`raw->len` is the
    /// payload plus 8).
    #[test]
    fn short_payload_is_an_error() {
        let full = payload(0, 5, WORDS);
        assert_eq!(full.len(), 42);
        assert!(RxmSfrb::from_payload(&[]).is_err());
        for cut in [1, 4, 8, 40] {
            assert!(RxmSfrb::from_payload(&full[..full.len() - cut]).is_err());
        }
        let mut longer = full;
        longer.extend([0xee; 3]);
        assert_eq!(RxmSfrb::from_payload(&longer).unwrap().words, WORDS);
    }

    #[test]
    fn id_and_name() {
        assert_eq!(
            (RxmSfrb::CLASS, RxmSfrb::ID, RxmSfrb::NAME),
            (0x02, 0x11, "RXM-SFRB")
        );
    }
}
