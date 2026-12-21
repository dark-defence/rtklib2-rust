// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Decoder of the Galileo I/NAV pages.
//!
//! [`GalileoInav`] keeps the word types 0 to 6 of every Galileo satellite. [`GalileoInav::push`]
//! takes the eight data words of one page (the even and the odd part) as a receiver
//! delivers them and gives a [`NavEvent::Ephemeris`] when the word type 5 completes a new
//! ephemeris. It also keeps the ionosphere values of the word type 5 for the decoder, not
//! as an event ([`GalileoInav::ionosphere`], KE3). The pages of E1-B and of E5b-I are the
//! same data, and the decoder does not ask which signal a page came from.
//!
//! The decoder works in these steps:
//!
//! - the eight words go, most significant bit first, into a buffer of 32 bytes, so the even
//!   part is the bits 0 to 127 and the odd part the bits 128 to 255;
//! - the first bit of the even part must be 0 and the first bit of the odd part 1;
//! - an alert page (the page type bit 1 of a part) is dropped;
//! - the CRC-24Q is made over 4 zero bits, the first 114 bits of the even part and the
//!   first 82 bits of the odd part and must equal the 24 bits that follow these 82 bits;
//! - the word type (6 bits at bit 2) must be at most 6;
//! - the 128 bits of the word (112 bits of the even part from bit 2 and 16 bits of the odd
//!   part from bit 130) go to the slot of the word type;
//! - only a word of type 5 starts the ephemeris decoder, with the fields of the words 1 to
//!   5 and the times;
//! - the satellite of the record must be the satellite of the message;
//! - a record whose `iode`, `toe` and `toc` equal those of the last record of the satellite
//!   is not new (RTKLIB-EX without the receiver option `-EPHALL`).
//!
//! The buffer of the words and the last record are kept for each satellite and not for each
//! signal, as in RTKLIB-EX: the pages of E1-B and of E5b-I of one satellite mix in one
//! buffer.
//!
//! The words of the buffer that no page replaced stay in it. This is the memory of earlier
//! messages, and the decoder keeps it: a record can take the word 6, and the words 1 to 4,
//! from an older time and from the other signal. The test of the IODnav covers only the
//! words 1 to 4. The word 6 is needed once: a record starts only when the type field of the
//! slot of the word 6 is 6.
//!
//! # Sources of the layout
//!
//! The Galileo OS SIS ICD, issue 2.1 (November 2023,
//! <https://www.gsc-europa.eu/sites/default/files/sites/all/files/Galileo_OS_SIS_ICD_v2.1.pdf>),
//! agrees with the layout of this decoder. The test encoder was written from the tables of that
//! document (see the test module for the tables and pages that were read). The u-blox document
//! UBX-22008968 R01 (3.17.9) does not describe the layout of the words of a Galileo page: for
//! the packing of the eight words (even part at bit 0, odd part at bit 128) the RTKLIB-EX
//! source is the only source.
//!
//! # Differences from C
//!
//! - KE1: a page with wrong even/odd bits, a page with a wrong CRC and a record whose SVID is
//!   not the satellite of the message give `None` here. C returns -1, an error
//!   (`src/rcv/ublox.c:948-951`, `957-960` and `975-978`). `convbin` skips such a message
//!   too, so no record differs. (A word count below 8 is an error in both: see
//!   [`SfrbxDecoder`](crate::ubx::sfrbx::SfrbxDecoder).)
//! - KE2: F/NAV (E5a, `sigId` 3) is not decoded: `SfrbxDecoder` gives `Ok(None)` for it (C
//!   `decode_fnav`, `src/rcv/ublox.c:996-1045`, called at `src/rcv/ublox.c:1225-1228`).
//!   Effect on ionosphere: C also stores ai0 to ai2 and flags of F/NAV page type 1
//!   (`decode_gal_fnav_ion`, `src/rcvraw.c:490-503`) in `raw->nav.ion_gal`
//!   (`src/rcv/ublox.c:1032`), when page type 4 gives record of the satellite
//!   (`src/rcv/ublox.c:1019-1027`). So with E5a pages C can hold later values than
//!   [`GalileoInav::ionosphere`].
//! - KE3: the GST-UTC values (`src/rcvraw.c:356-373`, `adj_utcweek` at `src/rcv/ublox.c:981`)
//!   are read past: no type of the library holds them. The record still needs a word of
//!   type 6 that was stored once, as in C. The ionosphere values ai0 to ai2 and the flags
//!   (`src/rcvraw.c:341-354`) are kept as C keeps them, in one value for the decoder (C
//!   `raw->nav.ion_gal`, `src/rcv/ublox.c:982`), not as an event: see
//!   [`GalileoInav::ionosphere`].
//! - KE4: Galileo selection options are not ported. C `-GALFNAV` skips I/NAV
//!   (`src/rcv/ublox.c:928`); `-GALINAV` skips F/NAV (`src/rcv/ublox.c:998`).
//! - KE6: `iodc` is 0, as the rustdoc of the core type says and as the RINEX reader gives
//!   for Galileo. C sets it to IODnav (`src/rcvraw.c:327`).
//!
//! Not a difference: `code` is 513 (the bits 0 and 9) also for a page of E5b-I, because the
//! bit 0 is set for every I/NAV page, as RTKLIB-EX does; and the 12-bit GST week is not
//! resolved for the rollover of 4096 weeks, as in RTKLIB-EX.
//!
//! Public [`GalileoInav::push`] suppresses unchanged records. UBX callers can emit every
//! completed I/NAV record with [all ephemerides][all].
//!
//! [all]: crate::ubx::decoder::UbxDecoder::set_all_ephemerides
//!
//! # Time
//!
//! The decoder needs no receiver time: the times of a record come from the GST week and the
//! time of week of the word 5. The Galileo system time starts at 1999-08-22 00:00:00, the
//! start of the GPS week 1024, and runs with GPS time, so the GPS week is the GST week plus
//! 1024 and `toe`, `toc` and `ttr` are GPS times.
//!
//! # Example
//!
//! ```
//! use rtklib2_core::sat::{Satellite, System};
//! use rtklib2_formats::navmsg::galileo_inav::{GalileoInav, WORDS_PER_PAGE};
//!
//! let mut decoder = GalileoInav::new();
//! let sat = Satellite::new(System::Galileo, 5)?;
//! // Eight words that are all zero: the first bit of the odd part is 0 and not 1, so the
//! // page is dropped.
//! assert!(decoder.push(sat, &[0; WORDS_PER_PAGE]).is_none());
//! # Ok::<(), rtklib2_core::Error>(())
//! ```

use alloc::collections::BTreeMap;

use rtklib2_core::ephemeris::{Ephemeris, GroupDelay};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use super::bits::{
    Cursor, P2_5, P2_8, P2_15, P2_19, P2_29, P2_31, P2_32, P2_33, P2_34, P2_43, P2_46, P2_59,
    SC2RAD, crc24q, get_bitu, set_bitu, week_of_toe,
};
use super::{GalileoIonosphere, NavEvent};

// Sizes, bit positions and values of the constants below are RTKLIB-EX values, unless a
// doc cites an interface document.

/// Number of words of a page.
pub const WORDS_PER_PAGE: usize = 8;

/// Number of bits of a word of the message.
const WORD_BITS: usize = 32;

/// Number of bits of the page buffer: the even part and the odd part of 128 bits each.
const PAGE_BITS: usize = WORDS_PER_PAGE * WORD_BITS;

/// Number of bytes of the page buffer.
const PAGE_BYTES: usize = PAGE_BITS / 8;

/// Bit position of the odd part in the page buffer.
const ODD_PART_AT: usize = PAGE_BITS / 2;

/// Bit position of the even/odd bit of the even part, and its value 0.
const EVEN_FLAG_AT: usize = 0;

/// Position of the page type bit in a part.
const PAGE_TYPE_OFFSET: usize = 1;

/// Number of bytes of the CRC buffer.
const CRC_BUFFER_BYTES: usize = 26;

/// Number of zero bits at the start of the CRC buffer.
const CRC_PAD_BITS: usize = 4;

/// Number of bytes of the even part that go to the CRC buffer. The bits 118 to 123 of the
/// buffer (the page bits 114 to 119) are overwritten by the next copy.
const CRC_EVEN_BYTES: usize = 15;

/// Bit position in the CRC buffer where the copy of the odd part starts, and the number of
/// bytes that it copies.
const CRC_ODD_AT: usize = 118;
const CRC_ODD_BYTES: usize = 11;

/// Number of bytes of the CRC buffer that the CRC reads: 4 + 114 + 82 bits.
const CRC_INPUT_BYTES: usize = 25;

/// Bit position of the 24 CRC bits in the page buffer: 128 + 82, and their number.
const CRC_AT: usize = ODD_PART_AT + 82;
const CRC_BITS: usize = 24;

/// Bit position and width of the word type.
const WORD_TYPE_AT: usize = 2;
const WORD_TYPE_BITS: usize = 6;

/// The largest word type that is kept.
const MAX_WORD_TYPE: u32 = 6;

/// The word type that slot 6 must hold when a record is made: the GST-UTC conversion word.
const UTC_WORD_TYPE: u32 = 6;

/// The word type that completes an ephemeris.
const EPHEMERIS_WORD_TYPE: u32 = 5;

/// Number of bytes of the slot of one word type in the buffer of a satellite: 128 bits.
const SLOT_BYTES: usize = 16;

/// Number of bits of a slot.
const SLOT_BITS: usize = SLOT_BYTES * 8;

/// Number of slots that are kept: the word types 0 to 6.
const SLOT_COUNT: usize = MAX_WORD_TYPE as usize + 1;

/// Size of the word buffer of a satellite in bytes.
const BUFFER_BYTES: usize = SLOT_COUNT * SLOT_BYTES;

/// Number of bytes of the word that come from the even part, from the bit 2, and the bit
/// position of the first one.
const EVEN_DATA_BYTES: usize = 14;
const EVEN_DATA_AT: usize = 2;

/// Bit position of the 16 bits of the word that come from the odd part, and their number
/// of bytes.
const ODD_DATA_AT: usize = ODD_PART_AT + 2;
const ODD_DATA_BYTES: usize = SLOT_BYTES - EVEN_DATA_BYTES;

/// Number of bits of a byte.
const BYTE_BITS: usize = 8;

/// The GPS week is the GST week plus 1024 (the start of GST is the start of the GPS week
/// 1024).
pub(crate) const GST_WEEK_OFFSET: i32 = 1024;

/// Unit of `toe` and `toc` (s): ICD issue 2.1, Tables 65 and 68.
const TOE_TOC_UNIT_S: f64 = 60.0;

/// The bit of `code` for the clock of I/NAV (E5b/E1).
const CODE_INAV_CLOCK: i32 = 1 << 9;

/// The bit of `code` for the data source E1.
const CODE_SOURCE_E1: i32 = 1 << 0;

/// The `iodc` of a record: 0 (KE6).
const IODC_NOT_USED: i32 = 0;

/// The health of an I/NAV record: `(e5b_hs << 7) | (e5b_dvs << 6) | (e1b_hs << 1) | e1b_dvs`.
/// The RTCM 3 message 1046 has the same rule.
pub(crate) fn inav_health(e5b_hs: u32, e5b_dvs: u32, e1b_hs: u32, e1b_dvs: u32) -> u32 {
    (e5b_hs << 7) | (e5b_dvs << 6) | (e1b_hs << 1) | e1b_dvs
}

/// The words of a satellite: 7 slots of 16 bytes.
type Words = [u8; BUFFER_BYTES];

/// Reads the words 1 to 5 of the buffer and makes the ephemeris.
///
/// The type of the word 6 is tested too (KE3: its values are not read). Gives `None` for
/// a word type that is not the number of its slot, IODnav values that are not equal, an
/// SVID that is no Galileo satellite.
fn decode_ephemeris(words: &Words) -> Option<Ephemeris> {
    // Word type 1.
    let mut c = Cursor::at(words, SLOT_BITS);
    let type1 = c.unsigned(6)?;
    let iod_nav1 = c.unsigned(10)?;
    let toes = f64::from(c.unsigned(14)?) * TOE_TOC_UNIT_S;
    let m0 = f64::from(c.signed(32)?) * P2_31 * SC2RAD;
    let e = f64::from(c.unsigned(32)?) * P2_33;
    let sqrt_a = f64::from(c.unsigned(32)?) * P2_19;

    // Word type 2.
    let mut c = Cursor::at(words, 2 * SLOT_BITS);
    let type2 = c.unsigned(6)?;
    let iod_nav2 = c.unsigned(10)?;
    let omg0 = f64::from(c.signed(32)?) * P2_31 * SC2RAD;
    let i0 = f64::from(c.signed(32)?) * P2_31 * SC2RAD;
    let omg = f64::from(c.signed(32)?) * P2_31 * SC2RAD;
    let idot = f64::from(c.signed(14)?) * P2_43 * SC2RAD;

    // Word type 3.
    let mut c = Cursor::at(words, 3 * SLOT_BITS);
    let type3 = c.unsigned(6)?;
    let iod_nav3 = c.unsigned(10)?;
    let omgd = f64::from(c.signed(24)?) * P2_43 * SC2RAD;
    let deln = f64::from(c.signed(16)?) * P2_43 * SC2RAD;
    let cuc = f64::from(c.signed(16)?) * P2_29;
    let cus = f64::from(c.signed(16)?) * P2_29;
    let crc = f64::from(c.signed(16)?) * P2_5;
    let crs = f64::from(c.signed(16)?) * P2_5;
    let sva = c.unsigned(8)?;

    // Word type 4.
    let mut c = Cursor::at(words, 4 * SLOT_BITS);
    let type4 = c.unsigned(6)?;
    let iod_nav4 = c.unsigned(10)?;
    let svid = c.unsigned(6)?;
    let cic = f64::from(c.signed(16)?) * P2_29;
    let cis = f64::from(c.signed(16)?) * P2_29;
    let toc = f64::from(c.unsigned(14)?) * TOE_TOC_UNIT_S;
    let f0 = f64::from(c.signed(31)?) * P2_34;
    let f1 = f64::from(c.signed(21)?) * P2_46;
    let f2 = f64::from(c.signed(6)?) * P2_59;

    // Word type 5: the type, the ionosphere values (11 + 11 + 14 bits) and the 5 storm
    // flags are skipped.
    let mut c = Cursor::at(words, 5 * SLOT_BITS);
    let type5 = c.unsigned(6)?;
    c.skip(11 + 11 + 14 + 5);
    let bgd_e5a = f64::from(c.signed(10)?) * P2_32;
    let bgd_e5b = f64::from(c.signed(10)?) * P2_32;
    let e5b_hs = c.unsigned(2)?;
    let e1b_hs = c.unsigned(2)?;
    let e5b_dvs = c.unsigned(1)?;
    let e1b_dvs = c.unsigned(1)?;
    let gst_week = c.unsigned(12)?;
    let tow = f64::from(c.unsigned(20)?);

    // The test of the word types, of the IODnav values and of the SVID.
    if (type1, type2, type3, type4, type5) != (1, 2, 3, 4, 5) {
        return None;
    }
    if iod_nav1 != iod_nav2 || iod_nav1 != iod_nav3 || iod_nav1 != iod_nav4 {
        return None;
    }
    let satellite = Satellite::new(System::Galileo, u8::try_from(svid).ok()?).ok()?;

    // The word 6 must have been stored once.
    if get_bitu(words, 6 * SLOT_BITS, WORD_TYPE_BITS)? != UTC_WORD_TYPE {
        return None;
    }

    // Times: the week of `toe` follows the rule of `week_of_toe`.
    let gps_week = i64::from(gst_week) + i64::from(GST_WEEK_OFFSET);
    let ttr = Time::from_gps_week(i32::try_from(gps_week).ok()?, tow).ok()?;
    let week = i32::try_from(week_of_toe(gps_week, tow, toes)).ok()?;
    let toe = Time::from_gps_week(week, toes).ok()?;
    let toc = Time::from_gps_week(week, toc).ok()?;

    Some(Ephemeris {
        satellite,
        iode: i32::try_from(iod_nav1).ok()?,
        iodc: IODC_NOT_USED,
        sva: u8::try_from(sva).ok()?,
        svh: inav_health(e5b_hs, e5b_dvs, e1b_hs, e1b_dvs),
        week,
        code: CODE_INAV_CLOCK | CODE_SOURCE_E1,
        flag: 0,
        toe,
        toc,
        ttr,
        a: sqrt_a * sqrt_a,
        e,
        i0,
        omg0,
        omg,
        m0,
        deln,
        omgd,
        idot,
        crc,
        crs,
        cuc,
        cus,
        cic,
        cis,
        toes,
        fit: 0.0,
        f0,
        f1,
        f2,
        group_delay: GroupDelay::Galileo {
            e1_e5a: bgd_e5a,
            e1_e5b: bgd_e5b,
        },
    })
}

/// Bit position of the word type 5 in the buffer.
const ION_WORD_AT: usize = 5 * SLOT_BITS;

/// Word type of the ionosphere values.
const ION_WORD_TYPE: u32 = 5;

/// Widths of the ionosphere fields.
const ION_AI0_BITS: usize = 11;
const ION_AI1_BITS: usize = 11;
const ION_AI2_BITS: usize = 14;
const ION_FLAG_BITS: usize = 5;

/// Scale of `ai0`: 0.25, that is `2^-2`.
const AI0_SCALE: f64 = 0.25;

/// Reads the ionosphere values of the word type 5 of the buffer.
///
/// The type field of the slot must be 5, else `None`.
fn decode_ionosphere(words: &Words) -> Option<GalileoIonosphere> {
    let mut c = Cursor::at(words, ION_WORD_AT);
    if c.unsigned(WORD_TYPE_BITS)? != ION_WORD_TYPE {
        return None;
    }
    let ai0 = f64::from(c.unsigned(ION_AI0_BITS)?) * AI0_SCALE;
    let ai1 = f64::from(c.signed(ION_AI1_BITS)?) * P2_8;
    let ai2 = f64::from(c.signed(ION_AI2_BITS)?) * P2_15;
    let flags = u8::try_from(c.unsigned(ION_FLAG_BITS)?).ok()?;
    Some(GalileoIonosphere {
        ai: [ai0, ai1, ai2],
        flags,
    })
}

/// The state of one satellite: the word buffer and the last record (`None` before the
/// first record).
#[derive(Clone, Debug)]
struct SatelliteState {
    words: Words,
    last: Option<Ephemeris>,
}

impl SatelliteState {
    fn new() -> SatelliteState {
        SatelliteState {
            words: [0; BUFFER_BYTES],
            last: None,
        }
    }
}

/// Decoder state of the Galileo I/NAV message: the words and the last ephemeris of every
/// satellite.
#[derive(Clone, Debug, Default)]
pub struct GalileoInav {
    /// Indexed by the PRN.
    satellites: BTreeMap<u8, SatelliteState>,
    /// The last ionosphere values of any satellite.
    ionosphere: Option<GalileoIonosphere>,
}

impl GalileoInav {
    /// A decoder with no data.
    pub fn new() -> GalileoInav {
        GalileoInav::default()
    }

    /// The last ionosphere values that a word of type 5 gave, of any satellite.
    ///
    /// The decoder keeps one set, as RTKLIB-EX does, and stores it each time the words 1
    /// to 6 of a satellite make a record whose SVID is the satellite of the message,
    /// before the test for a record equal to the last one. So it changes also when `push`
    /// gives `None` for an old record. The RINEX header takes `ai` only.
    ///
    /// I/NAV only (KE2): RTKLIB-EX also stores F/NAV values here.
    pub fn ionosphere(&self) -> Option<GalileoIonosphere> {
        self.ionosphere
    }

    /// Takes the eight words of one page of `satellite`.
    ///
    /// Each word is a 32-bit value as UBX-RXM-SFRBX delivers it: the first word holds the
    /// first 32 bits of the even part. The steps, in this order:
    ///
    /// - the even/odd bits must be 0 and 1, else `None` (KE1);
    /// - a page with the page type bit 1 in the even or in the odd part is an alert page and
    ///   gives `None`;
    /// - a wrong CRC gives `None` (KE1);
    /// - a word type above 6 gives `None`, and the buffer stays as it is; a word of type 0
    ///   to 6 replaces the slot of its type;
    /// - only a word of type 5 can give a result: the result is a [`NavEvent::Ephemeris`]
    ///   when the words 1 to 5 are consistent (their types, equal IODnav values in the words
    ///   1 to 4, a valid SVID), a word of type 6 was stored once, the SVID is the one of
    ///   `satellite` (else `None`, KE1) and the record differs from the last one of the
    ///   satellite in the IODnav, `toe` or `toc`. The ionosphere values of the word 5 are
    ///   stored before that last test (see [`GalileoInav::ionosphere`]).
    ///
    /// `None` also for a satellite of another system.
    pub fn push(
        &mut self,
        satellite: Satellite,
        words: &[u32; WORDS_PER_PAGE],
    ) -> Option<NavEvent> {
        self.push_with_all_ephemerides(satellite, words, false)
    }

    pub(crate) fn push_with_all_ephemerides(
        &mut self,
        satellite: Satellite,
        words: &[u32; WORDS_PER_PAGE],
        all_ephemerides: bool,
    ) -> Option<NavEvent> {
        if satellite.system() != System::Galileo {
            return None;
        }
        let mut page = [0_u8; PAGE_BYTES];
        for (index, word) in words.iter().enumerate() {
            set_bitu(&mut page, WORD_BITS * index, WORD_BITS, *word)?;
        }
        // The even/odd bits and the alert page.
        if get_bitu(&page, EVEN_FLAG_AT, 1)? != 0 || get_bitu(&page, ODD_PART_AT, 1)? != 1 {
            return None;
        }
        if get_bitu(&page, PAGE_TYPE_OFFSET, 1)? == 1
            || get_bitu(&page, ODD_PART_AT + PAGE_TYPE_OFFSET, 1)? == 1
        {
            return None;
        }
        // The CRC: both copies go into the buffer; the second one overwrites the bits 118 to
        // 123 of the first one.
        let mut crc_buff = [0_u8; CRC_BUFFER_BYTES];
        for index in 0..CRC_EVEN_BYTES {
            let byte = get_bitu(&page, index * BYTE_BITS, BYTE_BITS)?;
            set_bitu(
                &mut crc_buff,
                CRC_PAD_BITS + index * BYTE_BITS,
                BYTE_BITS,
                byte,
            )?;
        }
        for index in 0..CRC_ODD_BYTES {
            let byte = get_bitu(&page, ODD_PART_AT + index * BYTE_BITS, BYTE_BITS)?;
            set_bitu(
                &mut crc_buff,
                CRC_ODD_AT + index * BYTE_BITS,
                BYTE_BITS,
                byte,
            )?;
        }
        if crc24q(&crc_buff[..CRC_INPUT_BYTES]) != get_bitu(&page, CRC_AT, CRC_BITS)? {
            return None;
        }
        // The word type and the slot.
        let word_type = get_bitu(&page, WORD_TYPE_AT, WORD_TYPE_BITS)?;
        if word_type > MAX_WORD_TYPE {
            return None;
        }
        let state = self
            .satellites
            .entry(satellite.prn())
            .or_insert_with(SatelliteState::new);
        let slot = usize::try_from(word_type).ok()? * SLOT_BYTES;
        for index in 0..EVEN_DATA_BYTES {
            state.words[slot + index] = u8::try_from(get_bitu(
                &page,
                EVEN_DATA_AT + index * BYTE_BITS,
                BYTE_BITS,
            )?)
            .ok()?;
        }
        for index in 0..ODD_DATA_BYTES {
            state.words[slot + EVEN_DATA_BYTES + index] =
                u8::try_from(get_bitu(&page, ODD_DATA_AT + index * BYTE_BITS, BYTE_BITS)?).ok()?;
        }
        if word_type != EPHEMERIS_WORD_TYPE {
            return None;
        }
        // The record.
        let eph = decode_ephemeris(&state.words)?;
        if eph.satellite != satellite {
            return None;
        }
        // The values are stored here, before the test of the last record.
        if let Some(ionosphere) = decode_ionosphere(&state.words) {
            self.ionosphere = Some(ionosphere);
        }
        if let Some(last) = &state.last
            && !all_ephemerides
            && eph.iode == last.iode
            && eph.toe - last.toe == 0.0
            && eph.toc - last.toc == 0.0
        {
            return None;
        }
        state.last = Some(eph.clone());
        Some(NavEvent::Ephemeris(eph))
    }
}

#[cfg(test)]
pub(crate) mod tests;
