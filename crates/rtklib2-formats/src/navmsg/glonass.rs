// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// Copyright (C) 2014 by T.SUZUKI. BSD 2-Clause license, see LICENSE.

//! Decoder of the GLONASS navigation strings.
//!
//! [`GlonassNav`] keeps the strings 1 to 4 of every GLONASS satellite.
//! [`GlonassNav::push`] takes the four data words of one string as a receiver delivers
//! them and gives a [`NavEvent::GlonassEphemeris`] when the string 4 completes a new
//! ephemeris.
//!
//! The decoder works in these steps:
//!
//! - the four words go big-endian into a 16-byte buffer;
//! - a string with a wrong Hamming code is dropped;
//! - the string number (4 bits) must be 1 to 15;
//! - a change of the frame id, the two bytes 12 and 13 of the buffer, clears the strings
//!   1 to 4 of the satellite;
//! - the first 10 bytes of the string are stored;
//! - the string 4 starts the ephemeris decoder, with the fields of the strings 1 to 4 and
//!   the times;
//! - a record whose `iode` equals the `iode` of the last record of the satellite is not
//!   new (RTKLIB-EX without the receiver option `-EPHALL`).
//!
//! The bit positions, scale factors and time rules are those of the RTKLIB-EX source. The
//! GLONASS interface control document, edition 5.1 (2008), Table 4.5 (scale factors),
//! Table 4.6 (the bits of the strings) and Table 4.13 (the Hamming code), agrees with it
//! for every field; the layout of the test encoder was compared with the pages of the PDF
//! (see the test module). The u-blox document UBX-22008968 R01 (3.17.9.1) does not
//! describe the layout of the words or the frame id: the RTKLIB-EX source is the only
//! source for them.
//!
//! # Bit positions
//!
//! The words of a string are put into a buffer of 16 bytes. The position p of a bit of
//! the buffer (0 is the most significant bit of byte 0) is the bit 85 - p of the string
//! in the interface document. The positions 0 to 84 hold the 85 bits of the string; the
//! position 0 is the idle bit 85. The decoder keeps the first 10 bytes of each string
//! (positions 0 to 79, so without the five Hamming check bits beta1 to beta5 of the
//! string, which are only needed for the check). Bytes 12 and 13 are the frame id.
//!
//! # Differences from C
//!
//! - KG2: a string with a wrong Hamming code or a string number outside 1 to 15 gives
//!   `None` here. RTKLIB-EX returns an error. The other reasons that give no record (the
//!   string numbers 1 to 4 are not all there, the slot is not a GLONASS satellite or not
//!   the satellite of the message, an `iode` that is not new) are no difference:
//!   RTKLIB-EX returns no error there, and this decoder gives `None`.
//! - KG3: RTKLIB-EX reads the UTC parameters of the string 5; this decoder does not read
//!   them: no type of the library holds them. Effect: no GLONASS UTC parameters from UBX.
//! - KG4: a time before 1980 follows the floor division of `Time::to_gps_week` of
//!   `rtklib2-core`. RTKLIB-EX truncates toward zero there.
//!
//! Public [`GlonassNav::push`] suppresses records with unchanged `iode`. UBX callers can
//! emit every completed record with [all ephemerides][all].
//!
//! [all]: crate::ubx::decoder::UbxDecoder::set_all_ephemerides
//!
//! The receiver time comes from the caller: the day of the times of a record is the UTC
//! day of `time`.
//!
//! # Example
//!
//! ```
//! use rtklib2_core::sat::{Satellite, System};
//! use rtklib2_core::time::{CalendarFields, Time};
//! use rtklib2_formats::navmsg::glonass::{GlonassNav, WORDS_PER_STRING};
//!
//! let mut decoder = GlonassNav::new();
//! let sat = Satellite::new(System::Glonass, 5)?;
//! let time = Time::from_calendar(CalendarFields::from_raw([2026.0, 12.0, 5.0, 0.0, 0.0, 0.0]))?;
//! // Four words that are all zero: the string number is 0, so nothing is made.
//! assert!(decoder.push(sat, &[0; WORDS_PER_STRING], 0, time).is_none());
//! # Ok::<(), rtklib2_core::Error>(())
//! ```

use alloc::collections::BTreeMap;

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::GlonassEphemeris;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;

use super::NavEvent;
use super::bits::{Cursor, P2_11, P2_20, P2_30, P2_40, get_bitu};

// Sizes, bit positions and values of the constants below are RTKLIB-EX values, unless a
// doc cites an interface document.

/// Number of words of a string (4 words of 4 bytes).
pub const WORDS_PER_STRING: usize = 4;

/// Number of bytes of a word.
const WORD_BYTES: usize = 4;

/// Size of the buffer of one string in bytes: the 16 bytes of the four words.
const STRING_BYTES: usize = WORDS_PER_STRING * WORD_BYTES;

/// Number of bytes of a string that are stored.
const STORED_BYTES: usize = 10;

/// Number of strings that make an ephemeris (the strings 1 to 4).
const EPH_STRINGS: usize = 4;

/// Size of the stored strings 1 to 4 in bytes.
const STORED_STRINGS_BYTES: usize = EPH_STRINGS * STORED_BYTES;

/// Byte offset of the frame id in the buffer of a string.
const FRAME_ID_AT: usize = 12;

/// Number of bytes of the frame id.
const FRAME_ID_BYTES: usize = 2;

/// The decoder of the fields starts at the bit position 1, after the idle bit 85 of the
/// string.
const FIRST_BIT: usize = 1;

/// Bit position of the string number.
const STRING_NO_AT: usize = 1;

/// Width of the string number.
const STRING_NO_BITS: usize = 4;

/// The string that completes an ephemeris.
const LAST_EPH_STRING: usize = 4;

/// The largest string number.
const MAX_STRING_NO: usize = 15;

/// Number of bytes of the string that the Hamming check reads.
const HAMMING_BYTES: usize = 11;

/// Number of sums of the Hamming check: the seven check sums C1 to C7 and the sum of all
/// bits.
const HAMMING_SUMS: usize = 8;

/// Number of sums that are 1 when one check bit beta1 to beta7 is wrong: the sum of the
/// bit and the sum of all bits.
const HAMMING_ONE_CHECK_BIT_SUMS: usize = 2;

/// The masks of the Hamming code: the bits of the string that go into each sum. The last
/// row is the sum of all bits.
const MASK_HAMMING: [[u8; HAMMING_BYTES]; HAMMING_SUMS] = [
    [
        0x55, 0x55, 0x5A, 0xAA, 0xAA, 0xAA, 0xB5, 0x55, 0x6A, 0xD8, 0x08,
    ],
    [
        0x66, 0x66, 0x6C, 0xCC, 0xCC, 0xCC, 0xD9, 0x99, 0xB3, 0x68, 0x10,
    ],
    [
        0x87, 0x87, 0x8F, 0x0F, 0x0F, 0x0F, 0x1E, 0x1E, 0x3C, 0x70, 0x20,
    ],
    [
        0x07, 0xF8, 0x0F, 0xF0, 0x0F, 0xF0, 0x1F, 0xE0, 0x3F, 0x80, 0x40,
    ],
    [
        0xF8, 0x00, 0x0F, 0xFF, 0xF0, 0x00, 0x1F, 0xFF, 0xC0, 0x00, 0x80,
    ],
    [
        0x00, 0x00, 0x0F, 0xFF, 0xFF, 0xFF, 0xE0, 0x00, 0x00, 0x01, 0x00,
    ],
    [
        0xFF, 0xFF, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00,
    ],
    [
        0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xF8,
    ],
];

/// Scale of a position: `P2_11`.
const SCALE_POS: f64 = P2_11;
/// Scale of a velocity: `P2_20`.
const SCALE_VEL: f64 = P2_20;
/// Scale of an acceleration, of `taun` and of `dtaun`: `P2_30`.
const SCALE_ACC: f64 = P2_30;
/// Scale of `gamn`: `P2_40`.
const SCALE_GAMN: f64 = P2_40;

/// Factor from km to m of a position, velocity or acceleration.
const KM_TO_M: f64 = 1E3;

/// Seconds of a day.
const DAY_SECS: f64 = 86400.0;

/// Half a day, the window around the receiver time.
const HALF_DAY_SECS: f64 = 43200.0;

/// Seconds of the Moscow time before UTC.
const MOSCOW_SECS: f64 = 10800.0;

/// Seconds of an hour.
const HOUR_SECS: f64 = 3600.0;

/// Seconds of a minute.
const MINUTE_SECS: f64 = 60.0;

/// Seconds of the 30-second bit of `tk`.
const HALF_MINUTE_SECS: f64 = 30.0;

/// Seconds of one step of `tb`.
const TB_STEP_SECS: f64 = 900.0;

/// The state of one satellite: the stored strings, the frame id and the last `iode`.
#[derive(Clone, Debug)]
struct SatelliteState {
    /// The strings 1 to 4, 10 bytes each.
    strings: [u8; STORED_STRINGS_BYTES],
    /// The frame id of the stored strings; starts as 0, 0.
    frame_id: [u8; FRAME_ID_BYTES],
    /// The `iode` of the last record; `None` before the first record.
    iode: Option<i32>,
}

impl SatelliteState {
    fn new() -> SatelliteState {
        SatelliteState {
            strings: [0; STORED_STRINGS_BYTES],
            frame_id: [0; FRAME_ID_BYTES],
            iode: None,
        }
    }
}

/// Decoder of the GLONASS strings. It keeps the state that the strings of one
/// satellite need over time. The strings of the two signals (L1OF and L2OF) of one
/// satellite share the state.
#[derive(Clone, Debug, Default)]
pub struct GlonassNav {
    /// The state of each satellite, by slot number.
    states: BTreeMap<u8, SatelliteState>,
}

impl GlonassNav {
    /// A decoder with no data.
    pub fn new() -> GlonassNav {
        GlonassNav::default()
    }

    /// Takes the four words of one string of `satellite`. `channel` is the frequency
    /// channel number (-7 to 6). `time` is the receiver time (GPS time, for example from
    /// UBX-RXM-RAWX); the times of the record get the UTC day of `time`, see the module
    /// documentation.
    ///
    /// Gives `Some` when the string 4 completes a record that differs in `iode` from the
    /// last record of the satellite. Gives `None` for every other string and for every
    /// string that is not accepted (module documentation, KG2).
    pub fn push(
        &mut self,
        satellite: Satellite,
        words: &[u32; WORDS_PER_STRING],
        channel: i32,
        time: Time,
    ) -> Option<NavEvent> {
        self.push_with_all_ephemerides(satellite, words, channel, time, false)
    }

    pub(crate) fn push_with_all_ephemerides(
        &mut self,
        satellite: Satellite,
        words: &[u32; WORDS_PER_STRING],
        channel: i32,
        time: Time,
        all_ephemerides: bool,
    ) -> Option<NavEvent> {
        let mut buff = [0_u8; STRING_BYTES];
        for (bytes, word) in buff.as_chunks_mut::<WORD_BYTES>().0.iter_mut().zip(words) {
            *bytes = word.to_be_bytes();
        }
        if !test_glostr(&buff) {
            return None;
        }
        let number = get_bitu(&buff, STRING_NO_AT, STRING_NO_BITS)? as usize;
        if !(1..=MAX_STRING_NO).contains(&number) {
            return None;
        }
        let state = self
            .states
            .entry(satellite.prn())
            .or_insert_with(SatelliteState::new);
        let frame_id = &buff[FRAME_ID_AT..FRAME_ID_AT + FRAME_ID_BYTES];
        if state.frame_id != frame_id {
            state.strings = [0; STORED_STRINGS_BYTES];
            state.frame_id.copy_from_slice(frame_id);
        }
        // The strings 5 to 15 are not kept here (KG3).
        if number > LAST_EPH_STRING {
            return None;
        }
        let at = (number - 1) * STORED_BYTES;
        state.strings[at..at + STORED_BYTES].copy_from_slice(&buff[..STORED_BYTES]);
        if number != LAST_EPH_STRING {
            return None;
        }
        let mut ephemeris = decode_ephemeris(&state.strings, time)?;
        if ephemeris.satellite != satellite {
            return None;
        }
        ephemeris.channel = channel;
        if !all_ephemerides && state.iode == Some(ephemeris.iode) {
            return None;
        }
        state.iode = Some(ephemeris.iode);
        Some(NavEvent::GlonassEphemeris(ephemeris))
    }
}

/// Checks the Hamming code of a string.
///
/// Each of the 8 sums is the parity of the bits that its mask selects. The string is
/// accepted when no sum is 1, or when exactly two sums are 1 and the last one (all bits)
/// is one of them: this is a string with one wrong check bit beta1 to beta7. No bit is
/// corrected; a wrong data bit sets three or more sums and the string is rejected.
fn test_glostr(buff: &[u8; STRING_BYTES]) -> bool {
    let mut ones = 0;
    let mut last = false;
    for mask in &MASK_HAMMING {
        let parity = buff
            .iter()
            .zip(mask)
            .map(|(byte, mask)| (byte & mask).count_ones())
            .sum::<u32>()
            % 2;
        last = parity == 1;
        if last {
            ones += 1;
        }
    }
    ones == 0 || (ones == HAMMING_ONE_CHECK_BIT_SUMS && last)
}

/// The time of a time of day `secs` (UTC, from the day start `tow` of the week `week`),
/// moved by a day so that it lies within half a day of the receiver time of day `tod`.
///
/// The result is in GPS time.
fn day_time(week: i32, tow: f64, tod: f64, secs: f64) -> Option<Time> {
    let mut secs = secs;
    if secs < tod - HALF_DAY_SECS {
        secs += DAY_SECS;
    } else if secs > tod + HALF_DAY_SECS {
        secs -= DAY_SECS;
    }
    Some(Time::from_gps_week(week, tow + secs).ok()?.utc_to_gps())
}

/// Decodes the ephemeris of the strings 1 to 4 and sets the times from `time`.
///
/// Gives `None` when the string numbers are not 1, 2, 3, 4 or the slot is not a GLONASS
/// satellite. `channel` is 0; the caller sets it.
fn decode_ephemeris(strings: &[u8; STORED_STRINGS_BYTES], time: Time) -> Option<GlonassEphemeris> {
    let mut c = Cursor::at(strings, FIRST_BIT);
    // String 1.
    let frn1 = c.unsigned(4)?;
    c.skip(2);
    let p1 = c.unsigned(2)?;
    let tk_h = c.unsigned(5)?;
    let tk_m = c.unsigned(6)?;
    let tk_s = c.unsigned(1)?;
    let vel_x = c.sign_magnitude(24)? * SCALE_VEL * KM_TO_M;
    let acc_x = c.sign_magnitude(5)? * SCALE_ACC * KM_TO_M;
    let pos_x = c.sign_magnitude(27)? * SCALE_POS * KM_TO_M;
    c.skip(4);
    // String 2. Of the three bits of Bn only the first is read.
    let frn2 = c.unsigned(4)?;
    let bn = c.unsigned(1)?;
    c.skip(2);
    let p2 = c.unsigned(1)?;
    let tb = c.unsigned(7)?;
    c.skip(5);
    let vel_y = c.sign_magnitude(24)? * SCALE_VEL * KM_TO_M;
    let acc_y = c.sign_magnitude(5)? * SCALE_ACC * KM_TO_M;
    let pos_y = c.sign_magnitude(27)? * SCALE_POS * KM_TO_M;
    c.skip(4);
    // String 3.
    let frn3 = c.unsigned(4)?;
    let p3 = c.unsigned(1)?;
    let gamn = c.sign_magnitude(11)? * SCALE_GAMN;
    c.skip(1);
    let p = c.unsigned(2)?;
    let ln = c.unsigned(1)?;
    let vel_z = c.sign_magnitude(24)? * SCALE_VEL * KM_TO_M;
    let acc_z = c.sign_magnitude(5)? * SCALE_ACC * KM_TO_M;
    let pos_z = c.sign_magnitude(27)? * SCALE_POS * KM_TO_M;
    c.skip(4);
    // String 4. The day number NT (11 bits) is skipped.
    let frn4 = c.unsigned(4)?;
    let taun = c.sign_magnitude(22)? * SCALE_ACC;
    let dtaun = c.sign_magnitude(5)? * SCALE_ACC;
    let age = c.unsigned(5)?;
    c.skip(14);
    let p4 = c.unsigned(1)?;
    let sva = c.unsigned(4)?;
    // 3 bits skipped, then the 11 bits of NT.
    c.skip(3 + 11);
    let slot = c.unsigned(5)?;
    let m = c.unsigned(2)?;
    if frn1 != 1 || frn2 != 2 || frn3 != 3 || frn4 != 4 {
        return None;
    }
    let satellite = Satellite::new(System::Glonass, u8::try_from(slot).ok()?).ok()?;
    // Times.
    let (week, utc_tow) = time.gps_to_utc().to_gps_week();
    let tod = utc_tow % DAY_SECS;
    let tow = utc_tow - tod;
    let tof_secs = f64::from(tk_h) * HOUR_SECS
        + f64::from(tk_m) * MINUTE_SECS
        + f64::from(tk_s) * HALF_MINUTE_SECS
        - MOSCOW_SECS;
    let toe_secs = f64::from(tb) * TB_STEP_SECS - MOSCOW_SECS;
    Some(GlonassEphemeris {
        satellite,
        iode: i32::try_from(tb).ok()?,
        channel: 0,
        svh: (ln << 3) | bn,
        sva: Some(i32::try_from(sva).ok()?),
        age: i32::try_from(age).ok()?,
        flags: Some(
            i32::try_from((m << 7) | (p4 << 6) | (p3 << 5) | (p2 << 4) | (p1 << 2) | p).ok()?,
        ),
        toe: day_time(week, tow, tod, toe_secs)?,
        tof: day_time(week, tow, tod, tof_secs)?,
        position: EcefPosition::from_raw([pos_x, pos_y, pos_z]),
        velocity: [vel_x, vel_y, vel_z],
        acceleration: [acc_x, acc_y, acc_z],
        taun,
        gamn,
        dtaun: Some(dtaun),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::navmsg::bits::test_support::c_scale;
    use rtklib2_core::time::CalendarFields;
    // The receiver time of most tests: 2026-12-05 12:00:00 GPS time.
    use crate::navmsg::gps_lnav::tests::now;

    // The test strings are made by an encoder with the layout of the GLONASS interface
    // control document, edition 5.1 (2008). The index lists and the bit ranges below were
    // first written down from memory, then compared one by one with the document (the
    // PDF, read as page images), and every entry is equal: Table 4.5 on pages 33 and 34
    // of the PDF, Table 4.6 on page 35, Table 4.13 on pages 42 and 43. The encoder does not
    // use the bit positions or the mask table of the decoder:
    //
    // - Table 4.6 gives the bits of each field of the strings 1 to 4 (bit 85 is the
    //   first bit of a string, bit 1 the last one);
    // - Table 4.5 gives the sign-magnitude fields and their scale factors (the
    //   expected value is the raw integer times the scale, and times 1E3 for km; for
    //   `gamn` the scale is the decimal literal of RTKLIB-EX, 2 ulp below 2^-40; one
    //   rounding after each product);
    // - Table 4.13 gives the Hamming code: the data bits of the sums C1 to C7 and the
    //   check bits beta1 to beta8 (bit k of the string is the bit number k).
    //
    // The encoder keeps the string as 85 bits indexed by the bit number of the
    // document and makes the 16-byte buffer only at the end: the bit number k goes
    // to the position 85 - k (the bit 85 is the first bit of the buffer).
    //
    // The other rules of the decoder (frame id, string numbers, which strings are stored,
    // when a record is new, the slot number, the flags, which Hamming sums pass, the
    // times) come from the RTKLIB-EX source (read), unless a test names another source.

    /// Sign-magnitude value: the sign (true is minus) and the size.
    type Sm = (bool, u32);

    /// The data bits of the sums C1 to C4 (Table 4.13).
    const C1: [usize; 41] = [
        9, 10, 12, 13, 15, 17, 19, 20, 22, 24, 26, 28, 30, 32, 34, 35, 37, 39, 41, 43, 45, 47, 49,
        51, 53, 55, 57, 59, 61, 63, 65, 66, 68, 70, 72, 74, 76, 78, 80, 82, 84,
    ];
    const C2: [usize; 41] = [
        9, 11, 12, 14, 15, 18, 19, 21, 22, 25, 26, 29, 30, 33, 34, 36, 37, 40, 41, 44, 45, 48, 49,
        52, 53, 56, 57, 60, 61, 64, 65, 67, 68, 71, 72, 75, 76, 79, 80, 83, 84,
    ];
    const C3: [usize; 40] = [
        10, 11, 12, 16, 17, 18, 19, 23, 24, 25, 26, 31, 32, 33, 34, 38, 39, 40, 41, 46, 47, 48, 49,
        54, 55, 56, 57, 62, 63, 64, 65, 69, 70, 71, 72, 77, 78, 79, 80, 85,
    ];
    const C4: [usize; 39] = [
        13, 14, 15, 16, 17, 18, 19, 27, 28, 29, 30, 31, 32, 33, 34, 42, 43, 44, 45, 46, 47, 48, 49,
        58, 59, 60, 61, 62, 63, 64, 65, 73, 74, 75, 76, 77, 78, 79, 80,
    ];

    /// The data bits of the sums C5 to C7 are ranges (Table 4.13).
    fn c5(bit: usize) -> bool {
        (20..=34).contains(&bit) || (50..=65).contains(&bit) || (81..=85).contains(&bit)
    }
    fn c6(bit: usize) -> bool {
        (35..=65).contains(&bit)
    }
    fn c7(bit: usize) -> bool {
        (66..=85).contains(&bit)
    }

    /// The bits of one string: `bits[k]` is the bit number k of the document (1 to 85).
    #[derive(Clone)]
    struct Str {
        bits: [bool; 86],
    }

    impl Str {
        fn new() -> Str {
            Str { bits: [false; 86] }
        }

        /// Puts `value` in the field of `width` bits whose first (most significant) bit
        /// has the bit number `first`.
        fn put(&mut self, first: usize, width: usize, value: u32) {
            for k in 0..width {
                self.bits[first - k] = (value >> (width - 1 - k)) & 1 == 1;
            }
        }

        /// Puts a sign-magnitude value: the sign in the first bit, the size after it.
        fn put_sm(&mut self, first: usize, width: usize, (negative, size): Sm) {
            assert!(u64::from(size) < 1 << (width - 1));
            self.bits[first] = negative;
            self.put(first - 1, width - 1, size);
        }

        /// Makes the check bits beta1 to beta8 (Table 4.13): beta_i is the sum of the
        /// data bits of the list C_i for i = 1 to 7, so that C_i is 0; beta8 is the sum
        /// of the other 84 bits, so that the sum of all bits is 0.
        fn hamming(&mut self) {
            let sum = |bits: &[bool; 86], list: &dyn Fn(usize) -> bool| {
                (9..=85)
                    .filter(|&k| list(k))
                    .fold(false, |s, k| s ^ bits[k])
            };
            let lists: [&dyn Fn(usize) -> bool; 7] = [
                &|k| C1.contains(&k),
                &|k| C2.contains(&k),
                &|k| C3.contains(&k),
                &|k| C4.contains(&k),
                &c5,
                &c6,
                &c7,
            ];
            for (n, list) in lists.iter().enumerate() {
                self.bits[n + 1] = sum(&self.bits, list);
            }
            self.bits[8] = false;
            self.bits[8] = (1..=85).fold(false, |s, k| s ^ self.bits[k]);
        }

        /// Flips the bit with the number `k` (a bit of the document, 1 to 85).
        fn flip(&mut self, k: usize) {
            self.bits[k] = !self.bits[k];
        }

        /// The 16-byte buffer: the bit 85 is the first bit, the frame id is in
        /// bytes 12 and 13, the idle bits after the bit 1 and the bytes 11, 14 and 15 are
        /// `junk`.
        fn buffer(&self, frame_id: [u8; 2], junk: u8) -> [u8; 16] {
            let mut buff = [junk; 16];
            for (k, bit) in self.bits.iter().enumerate().skip(1) {
                let pos = 85 - k;
                let mask = 0x80_u8 >> (pos % 8);
                if *bit {
                    buff[pos / 8] |= mask;
                } else {
                    buff[pos / 8] &= !mask;
                }
            }
            buff[12] = frame_id[0];
            buff[13] = frame_id[1];
            buff
        }
    }

    /// The four words of a 16-byte buffer, as the receiver delivers them.
    fn words(buff: &[u8; 16]) -> [u32; 4] {
        let mut words = [0_u32; 4];
        for (word, bytes) in words.iter_mut().zip(buff.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        words
    }

    /// The chosen raw values of the four strings of an ephemeris.
    #[derive(Clone)]
    struct Raw {
        p1: u32,
        tk_h: u32,
        tk_m: u32,
        tk_s: u32,
        vel: [Sm; 3],
        acc: [Sm; 3],
        pos: [Sm; 3],
        bn: u32,
        p2: u32,
        tb: u32,
        p3: u32,
        gamn: Sm,
        p: u32,
        ln: u32,
        taun: Sm,
        dtaun: Sm,
        age: u32,
        p4: u32,
        ft: u32,
        nt: u32,
        slot: u32,
        m: u32,
    }

    /// Time of the first test record (case B): the unsigned fields are small and the
    /// signed fields are positive.
    fn raw_b() -> Raw {
        Raw {
            p1: 2,
            tk_h: 9,
            tk_m: 14,
            tk_s: 0,
            vel: [(false, 1 << 22 | 5), (false, 1 << 10 | 3), (false, 17)],
            acc: [(false, 1 << 3 | 1), (false, 6), (false, 0)],
            pos: [(false, 1 << 25 | 7), (false, 1 << 12 | 9), (false, 33)],
            bn: 0,
            p2: 0,
            tb: 13,
            p3: 0,
            gamn: (false, 1 << 9 | 11),
            p: 1,
            ln: 0,
            taun: (false, 1 << 20 | 1 << 8 | 13),
            dtaun: (false, 1 << 3 | 2),
            age: 5,
            p4: 1,
            ft: 7,
            nt: 1 << 6 | 4,
            slot: 5,
            m: 1,
        }
    }

    /// The other test record (case A): every signed field is negative and every unsigned
    /// field has its top bit set (the 7-bit `tb`, the 5-bit hours and so on). The two
    /// low bits of Bn are set; the decoder must not read them.
    fn raw_a() -> Raw {
        Raw {
            p1: 3,
            tk_h: 1 << 4 | 7,
            tk_m: 1 << 5 | 15,
            tk_s: 1,
            vel: [
                (true, 1 << 22 | 1),
                (true, 1 << 20 | 4),
                (true, 1 << 21 | 2),
            ],
            acc: [(true, 1 << 3 | 2), (true, 1 << 3), (true, 1 << 3 | 7)],
            pos: [
                (true, 1 << 25 | 3),
                (true, 1 << 24 | 1),
                (true, 1 << 25 | 2),
            ],
            bn: 0b111,
            p2: 1,
            tb: 1 << 6 | 12,
            p3: 1,
            gamn: (true, 1 << 9 | 3),
            p: 3,
            ln: 1,
            taun: (true, 1 << 20 | 7),
            dtaun: (true, 1 << 3 | 1),
            age: 1 << 4 | 9,
            p4: 1,
            ft: 1 << 3 | 3,
            nt: 1 << 10 | 9,
            slot: 1 << 4 | 1,
            m: 3,
        }
    }

    /// The four strings of a record (Table 4.6), with the Hamming bits. `number` of
    /// each string is 1 to 4.
    fn strings(raw: &Raw) -> [Str; 4] {
        // String 1: m 84-81, P1 78-77, tk 76-65 (hours 76-72, minutes 71-66, 30 s 65),
        // velocity 64-41, acceleration 40-36, position 35-9.
        let mut s1 = Str::new();
        s1.put(84, 4, 1);
        s1.put(78, 2, raw.p1);
        s1.put(76, 5, raw.tk_h);
        s1.put(71, 6, raw.tk_m);
        s1.put(65, 1, raw.tk_s);
        s1.put_sm(64, 24, raw.vel[0]);
        s1.put_sm(40, 5, raw.acc[0]);
        s1.put_sm(35, 27, raw.pos[0]);
        // String 2: m 84-81, Bn 80-78, P2 77, tb 76-70, velocity, acceleration, position.
        let mut s2 = Str::new();
        s2.put(84, 4, 2);
        s2.put(80, 3, raw.bn);
        s2.put(77, 1, raw.p2);
        s2.put(76, 7, raw.tb);
        s2.put_sm(64, 24, raw.vel[1]);
        s2.put_sm(40, 5, raw.acc[1]);
        s2.put_sm(35, 27, raw.pos[1]);
        // String 3: m, P3 80, gamn 79-69, P 67-66, ln 65, velocity, acceleration,
        // position.
        let mut s3 = Str::new();
        s3.put(84, 4, 3);
        s3.put(80, 1, raw.p3);
        s3.put_sm(79, 11, raw.gamn);
        s3.put(67, 2, raw.p);
        s3.put(65, 1, raw.ln);
        s3.put_sm(64, 24, raw.vel[2]);
        s3.put_sm(40, 5, raw.acc[2]);
        s3.put_sm(35, 27, raw.pos[2]);
        // String 4: m, taun 80-59, dtaun 58-54, En 53-49, P4 34, FT 33-30, NT 26-16,
        // n 15-11, M 10-9.
        let mut s4 = Str::new();
        s4.put(84, 4, 4);
        s4.put_sm(80, 22, raw.taun);
        s4.put_sm(58, 5, raw.dtaun);
        s4.put(53, 5, raw.age);
        s4.put(34, 1, raw.p4);
        s4.put(33, 4, raw.ft);
        s4.put(26, 11, raw.nt);
        s4.put(15, 5, raw.slot);
        s4.put(10, 2, raw.m);
        let mut all = [s1, s2, s3, s4];
        for s in &mut all {
            s.hamming();
        }
        all
    }

    const FRAME: [u8; 2] = [0x5A, 0xC3];
    const OTHER_FRAME: [u8; 2] = [0xA5, 0x3C];

    fn sat(slot: u8) -> Satellite {
        Satellite::new(System::Glonass, slot).unwrap()
    }

    /// Pushes the words of the strings in order and gives the results.
    fn push_all(
        nav: &mut GlonassNav,
        satellite: Satellite,
        strings: &[Str],
        frame: [u8; 2],
        time: Time,
    ) -> Vec<Option<NavEvent>> {
        strings
            .iter()
            .map(|s| nav.push(satellite, &words(&s.buffer(frame, 0)), -3, time))
            .collect()
    }

    /// The only event of a run of four strings.
    fn event_of(results: Vec<Option<NavEvent>>) -> GlonassEphemeris {
        let [a, b, c, d] = <[Option<NavEvent>; 4]>::try_from(results).unwrap();
        assert!(a.is_none() && b.is_none() && c.is_none());
        match d {
            Some(NavEvent::GlonassEphemeris(eph)) => eph,
            other => panic!("expected an ephemeris, got {other:?}"),
        }
    }

    /// The value of an `Sm` field with the scale `2^-n`, as the document says: sign,
    /// size, scale; km become m with `1E3` after the product.
    fn sm(value: Sm, n: u32) -> f64 {
        let size = f64::from(value.1);
        let signed = if value.0 { -size } else { size };
        signed * f64::from(1_u32 << n).recip()
    }

    /// The scale of `gamn`: the value of the decimal literal of 2^-40, from its text.
    fn sm40(value: Sm) -> f64 {
        sm(value, 0) * c_scale(-40)
    }

    fn assert_fields(eph: &GlonassEphemeris, raw: &Raw, channel: i32) {
        // Tables 4.5 and 4.6: velocity 2^-20 km/s, acceleration 2^-30 km/s2, position
        // 2^-11 km, gamn 2^-40, taun and dtaun 2^-30 s.
        for k in 0..3 {
            assert_eq!(eph.velocity[k], sm(raw.vel[k], 20) * 1E3, "vel {k}");
            assert_eq!(eph.acceleration[k], sm(raw.acc[k], 30) * 1E3, "acc {k}");
            assert_eq!(
                eph.position.as_array()[k],
                sm(raw.pos[k], 11) * 1E3,
                "pos {k}"
            );
        }
        assert_eq!(eph.gamn, sm40(raw.gamn));
        assert_eq!(eph.taun, sm(raw.taun, 30));
        assert_eq!(eph.dtaun, Some(sm(raw.dtaun, 30)));
        assert_eq!(eph.iode, raw.tb as i32);
        // ln is the bit 3 of the health, the first bit of Bn is the bit 0; the two other
        // bits of Bn are not read.
        assert_eq!(eph.svh, raw.ln << 3 | (raw.bn >> 2));
        assert_eq!(eph.sva, Some(raw.ft as i32));
        assert_eq!(eph.age, raw.age as i32);
        assert_eq!(
            eph.flags,
            Some(
                (raw.m << 7 | raw.p4 << 6 | raw.p3 << 5 | raw.p2 << 4 | raw.p1 << 2 | raw.p) as i32
            )
        );
        assert_eq!(eph.channel, channel);
        assert_eq!(eph.satellite, sat(raw.slot as u8));
    }

    /// The words of the four strings of the case-B record of `slot` (for the tests of
    /// `SfrbxDecoder`), with the frame id `FRAME`.
    pub(crate) fn sample_words(slot: u32) -> [[u32; 4]; 4] {
        strings(&Raw { slot, ..raw_b() }).map(|s| words(&s.buffer(FRAME, 0)))
    }

    // ---- Fields, case A and case B -----------------------------------------------

    #[test]
    fn case_b_fields_with_positive_values() {
        let raw = raw_b();
        let mut nav = GlonassNav::new();
        let eph = event_of(push_all(&mut nav, sat(5), &strings(&raw), FRAME, now()));
        assert_fields(&eph, &raw, -3);
        assert_eq!(eph.svh, 0);
        assert_eq!(eph.flags, Some(1 << 7 | 1 << 6 | 2 << 2 | 1));
    }

    #[test]
    fn case_a_fields_with_negative_values_and_top_bits_set() {
        let raw = raw_a();
        let mut nav = GlonassNav::new();
        let eph = event_of(push_all(&mut nav, sat(17), &strings(&raw), FRAME, now()));
        assert_fields(&eph, &raw, -3);
        // Bn = 0b111: only its first bit reaches the health; ln = 1 is the bit 3.
        assert_eq!(eph.svh, 0b1001);
        assert_eq!(eph.flags, Some(0b1_1111_1111));
        assert_eq!(eph.iode, 76);
        assert!(eph.velocity.iter().all(|v| *v < 0.0));
        assert!(eph.acceleration.iter().all(|v| *v < 0.0));
        assert!(eph.position.as_array().iter().all(|v| *v < 0.0));
        assert!(eph.gamn < 0.0 && eph.taun < 0.0 && eph.dtaun.unwrap() < 0.0);
    }

    /// Each flag of `flags` alone: M is at bit 7, P4 at bit 6, P3 at bit 5, P2 at bit 4, P1
    /// from bit 2 and P from bit 0.
    #[test]
    fn every_flag_is_set_alone() {
        let zero = Raw {
            p1: 0,
            p2: 0,
            p3: 0,
            p4: 0,
            p: 0,
            m: 0,
            ..raw_b()
        };
        let cases: [(&str, Raw, i32); 6] = [
            (
                "p",
                Raw {
                    p: 3,
                    ..zero.clone()
                },
                3,
            ),
            (
                "p1",
                Raw {
                    p1: 3,
                    ..zero.clone()
                },
                3 << 2,
            ),
            (
                "p2",
                Raw {
                    p2: 1,
                    ..zero.clone()
                },
                1 << 4,
            ),
            (
                "p3",
                Raw {
                    p3: 1,
                    ..zero.clone()
                },
                1 << 5,
            ),
            (
                "p4",
                Raw {
                    p4: 1,
                    ..zero.clone()
                },
                1 << 6,
            ),
            (
                "m",
                Raw {
                    m: 3,
                    ..zero.clone()
                },
                3 << 7,
            ),
        ];
        for (name, raw, flags) in cases {
            let mut nav = GlonassNav::new();
            let eph = event_of(push_all(&mut nav, sat(5), &strings(&raw), FRAME, now()));
            assert_eq!(eph.flags, Some(flags), "{name}");
        }
        let mut nav = GlonassNav::new();
        let eph = event_of(push_all(&mut nav, sat(5), &strings(&zero), FRAME, now()));
        assert_eq!(eph.flags, Some(0));
    }

    /// The health: ln alone and Bn alone (the first bit of Bn).
    #[test]
    fn health_is_ln_and_the_first_bit_of_bn() {
        for (ln, bn, svh) in [(0, 0b100, 1), (1, 0, 8), (0, 0b011, 0), (1, 0b100, 9)] {
            let raw = Raw { ln, bn, ..raw_b() };
            let mut nav = GlonassNav::new();
            let eph = event_of(push_all(&mut nav, sat(5), &strings(&raw), FRAME, now()));
            assert_eq!(eph.svh, svh, "ln {ln} bn {bn}");
        }
    }

    // ---- Sign and size 0 ------------------------------------------------------------

    #[test]
    fn sign_one_with_size_zero_is_minus_zero() {
        // The sign 1 with the size 0 is -0.0 (RTKLIB-EX source, read), and the product
        // with a positive scale stays -0.0.
        let raw = Raw {
            vel: [(true, 0), (false, 0), (false, 1)],
            acc: [(true, 0), (false, 0), (false, 1)],
            pos: [(true, 0), (false, 0), (false, 1)],
            gamn: (true, 0),
            taun: (true, 0),
            dtaun: (false, 0),
            ..raw_b()
        };
        let mut nav = GlonassNav::new();
        let eph = event_of(push_all(&mut nav, sat(5), &strings(&raw), FRAME, now()));
        for value in [
            eph.velocity[0],
            eph.acceleration[0],
            eph.position.as_array()[0],
            eph.gamn,
            eph.taun,
        ] {
            assert_eq!(value, 0.0);
            assert!(value.is_sign_negative());
        }
        for value in [
            eph.velocity[1],
            eph.acceleration[1],
            eph.position.as_array()[1],
            eph.dtaun.unwrap(),
        ] {
            assert_eq!(value, 0.0);
            assert!(value.is_sign_positive());
        }
    }

    // ---- Times -----------------------------------------------------------------------

    /// The GPS time of a UTC calendar time of the leap second era: 18 s are added
    /// (the leap second table: 2017-01-01, -18 s), worked out by hand.
    fn gpst(cal: [f64; 6]) -> Time {
        Time::from_calendar(CalendarFields::from_raw([
            cal[0],
            cal[1],
            cal[2],
            cal[3],
            cal[4],
            cal[5] + 18.0,
        ]))
        .unwrap()
    }

    fn time_case(receiver: [f64; 6], tk: (u32, u32, u32), tb: u32) -> GlonassEphemeris {
        let raw = Raw {
            tk_h: tk.0,
            tk_m: tk.1,
            tk_s: tk.2,
            tb,
            ..raw_b()
        };
        let time = Time::from_calendar(CalendarFields::from_raw(receiver)).unwrap();
        let mut nav = GlonassNav::new();
        event_of(push_all(&mut nav, sat(5), &strings(&raw), FRAME, time))
    }

    /// Receiver 2026-12-05 12:00:00 GPS time (11:59:42 UTC), tk 14:30:00 Moscow time is
    /// 11:30:00 UTC, tb 59 is 59 * 900 s = 14:45:00 Moscow time is 11:45:00 UTC.
    #[test]
    fn times_on_the_day_of_the_receiver() {
        let eph = time_case([2026.0, 12.0, 5.0, 12.0, 0.0, 0.0], (14, 30, 0), 59);
        assert_eq!(eph.tof, gpst([2026.0, 12.0, 5.0, 11.0, 30.0, 0.0]));
        assert_eq!(eph.toe, gpst([2026.0, 12.0, 5.0, 11.0, 45.0, 0.0]));
    }

    /// Receiver 2026-12-05 23:50:18 GPS time (23:50:00 UTC). tk 03:05:30 Moscow time is
    /// 00:05:30 UTC of the next day, tb 13 is 03:15:00 Moscow time is 00:15:00 UTC of
    /// the next day: one day is added, and the time is in the next GPS week.
    #[test]
    fn times_one_day_after_the_receiver_day() {
        let eph = time_case([2026.0, 12.0, 5.0, 23.0, 50.0, 18.0], (3, 5, 1), 13);
        // the 30 s bit is 1, so tk is 03:05:30
        assert_eq!(eph.tof, gpst([2026.0, 12.0, 6.0, 0.0, 5.0, 30.0]));
        assert_eq!(eph.toe, gpst([2026.0, 12.0, 6.0, 0.0, 15.0, 0.0]));
    }

    /// Receiver 2026-12-06 00:10:18 GPS time (00:10:00 UTC). tk 23:50:00 Moscow time is
    /// 20:50:00 UTC of the day before: one day is taken off. tb 2 is 00:30:00 Moscow
    /// time is 21:30:00 UTC of the day before (a negative second of the day, no change).
    #[test]
    fn times_one_day_before_the_receiver_day() {
        let eph = time_case([2026.0, 12.0, 6.0, 0.0, 10.0, 18.0], (23, 50, 0), 2);
        assert_eq!(eph.tof, gpst([2026.0, 12.0, 5.0, 20.0, 50.0, 0.0]));
        assert_eq!(eph.toe, gpst([2026.0, 12.0, 5.0, 21.0, 30.0, 0.0]));
    }

    // ---- Hamming code ----------------------------------------------------------------

    /// The four strings of case B, with `change` applied to the string `at` (0 to 3).
    fn run_with(at: usize, change: impl Fn(&mut Str)) -> Vec<Option<NavEvent>> {
        let mut all = strings(&raw_b());
        change(&mut all[at]);
        push_all(&mut GlonassNav::new(), sat(5), &all, FRAME, now())
    }

    fn gives_event(results: &[Option<NavEvent>]) -> bool {
        matches!(results[3], Some(NavEvent::GlonassEphemeris(_)))
    }

    /// A string with no error is accepted, and so is a string with one wrong check bit
    /// beta1 to beta7 (two sums are 1 and the sum of all bits is one of them).
    #[test]
    fn hamming_accepts_a_clean_string_and_one_wrong_check_bit() {
        assert!(gives_event(&run_with(1, |_| {})));
        for beta in 1..=7 {
            assert!(gives_event(&run_with(1, |s| s.flip(beta))), "beta{beta}");
        }
    }

    /// Only beta8 wrong: one sum (all bits) is 1, so n is 1 and the string is rejected.
    ///
    /// RTKLIB-EX makes no record either; the error that it returns for the rejected string
    /// (known difference KG2 of the module documentation of `glonass`) is not checked here.
    #[test]
    fn hamming_rejects_a_wrong_beta8() {
        assert!(!gives_event(&run_with(1, |s| s.flip(8))));
    }

    /// A wrong data bit 9 to 85 sets three or more sums, so the string is rejected and the
    /// record is not made.
    ///
    /// RTKLIB-EX makes no record either; the error that it returns for the rejected string
    /// (known difference KG2 of the module documentation of `glonass`) is not checked here.
    #[test]
    fn hamming_rejects_each_wrong_data_bit() {
        for bit in 9..=85 {
            assert!(!gives_event(&run_with(1, |s| s.flip(bit))), "bit {bit}");
        }
    }

    /// Two wrong bits leave the sum of all bits at 0, so the string is rejected.
    ///
    /// RTKLIB-EX makes no record either; the error that it returns for the rejected string
    /// (known difference KG2 of the module documentation of `glonass`) is not checked here.
    #[test]
    fn hamming_rejects_two_wrong_bits() {
        for (a, b) in [(1, 2), (6, 7), (1, 8), (3, 40), (9, 10), (30, 85), (7, 50)] {
            assert!(
                !gives_event(&run_with(1, |s| {
                    s.flip(a);
                    s.flip(b);
                })),
                "bits {a} {b}"
            );
        }
    }

    /// The bits after the bit 1 of the string and the bytes 11, 14 and 15 are not read.
    #[test]
    fn junk_in_the_padding_is_accepted() {
        let all = strings(&raw_b());
        let mut results = Vec::new();
        let mut nav = GlonassNav::new();
        for s in &all {
            let mut buff = s.buffer(FRAME, 0xFF);
            // the bits 85 to 87 of the 88 bits of the bytes 0 to 10 are the last 3 bits of
            // byte 10
            buff[10] |= 0b111;
            results.push(nav.push(sat(5), &words(&buff), 0, now()));
        }
        assert!(gives_event(&results));
        let mut results = Vec::new();
        let mut nav = GlonassNav::new();
        for s in &all {
            let mut buff = s.buffer(FRAME, 0);
            buff[10] &= !0b111;
            results.push(nav.push(sat(5), &words(&buff), 0, now()));
        }
        assert!(gives_event(&results));
    }

    // ---- Records ---------------------------------------------------------------------

    /// ICD builders above supply valid strings. The flag for all ephemerides bypasses IODE
    /// suppression only.
    ///
    /// Source: the RTKLIB-EX source (read) with the receiver option `-EPHALL` for the flag;
    /// the switch of the flag at run time is the documented behaviour of this crate. Known
    /// differences of the module documentation of `glonass`: RTKLIB-EX returns an error for
    /// the string with a wrong Hamming code and for the string number 0 (KG2), and it reads
    /// the UTC parameters of the string 5 (KG3); the expected empty event lists for these
    /// strings follow the rule of rtklib2.
    #[test]
    fn all_ephemerides_glonass() {
        use crate::raw::RawEvent;
        use crate::ubx::decoder::UbxDecoder;
        use crate::ubx::sfrbx::{Sfrbx, tests::payload};
        use crate::ubx::{Frame, Message};

        let send = |decoder: &mut UbxDecoder, slot, string: &Str, frame_id| {
            let mut bytes = payload(6, slot, &words(&string.buffer(frame_id, 0)));
            bytes[3] = 4; // freqId 4 gives channel -3 (UBX 3.17.9.1).
            let frame = Frame::new(Sfrbx::CLASS, Sfrbx::ID, bytes).unwrap();
            let mut events = Vec::new();
            decoder.push_frame(&frame, &mut events);
            events
        };
        let all = strings(&raw_b());
        let mut direct = GlonassNav::new();
        let first = event_of(push_all(&mut direct, sat(5), &all, FRAME, now()));
        assert_fields(&first, &raw_b(), -3);
        assert!(
            push_all(&mut direct, sat(5), &all, FRAME, now())
                .iter()
                .all(Option::is_none)
        );
        let mut decoder = UbxDecoder::new();
        decoder.set_time(now());
        for string in &all[..3] {
            assert!(send(&mut decoder, 5, string, FRAME).is_empty());
        }
        let first = vec![RawEvent::Navigation(NavEvent::GlonassEphemeris(first))];
        assert_eq!(send(&mut decoder, 5, &all[3], FRAME), first);
        assert!(send(&mut decoder, 5, &all[3], FRAME).is_empty());
        decoder.set_all_ephemerides(true);
        for _ in 0..2 {
            assert_eq!(send(&mut decoder, 5, &all[3], FRAME), first);
        }
        let changed = Raw {
            taun: (false, raw_b().taun.1 + 1),
            ..raw_b()
        };
        let changed_strings = strings(&changed);
        decoder.set_all_ephemerides(false);
        assert!(send(&mut decoder, 5, &changed_strings[3], FRAME).is_empty());
        assert!(
            push_all(&mut direct, sat(5), &changed_strings, FRAME, now())
                .iter()
                .all(Option::is_none)
        );
        decoder.set_all_ephemerides(true);
        let changed_event = send(&mut decoder, 5, &changed_strings[3], FRAME);
        let [RawEvent::Navigation(NavEvent::GlonassEphemeris(eph))] = changed_event.as_slice()
        else {
            panic!("equal IODE with changed clock must emit");
        };
        assert_fields(eph, &changed, -3);
        assert_ne!(changed_event, first);

        let zero = strings(&Raw { tb: 0, ..raw_b() });
        let fresh = event_of(push_all(
            &mut GlonassNav::new(),
            sat(5),
            &zero,
            FRAME,
            now(),
        ));
        assert_eq!(fresh.iode, 0);
        for string in &zero[..3] {
            assert!(send(&mut decoder, 5, string, FRAME).is_empty());
        }
        assert_eq!(send(&mut decoder, 5, &zero[3], FRAME).len(), 1);
        decoder.set_all_ephemerides(false);
        assert!(send(&mut decoder, 5, &zero[3], FRAME).is_empty());
        for string in &all[..3] {
            assert!(send(&mut decoder, 5, string, FRAME).is_empty());
        }
        assert_eq!(send(&mut decoder, 5, &all[3], FRAME), first);

        decoder.set_all_ephemerides(true);
        assert!(send(&mut decoder, 5, &all[3], OTHER_FRAME).is_empty());
        decoder.set_all_ephemerides(false);
        for string in &all[..3] {
            assert!(send(&mut decoder, 5, string, OTHER_FRAME).is_empty());
        }
        assert!(send(&mut decoder, 5, &all[3], OTHER_FRAME).is_empty());
        decoder.set_all_ephemerides(true);
        assert_eq!(send(&mut decoder, 5, &all[3], OTHER_FRAME), first);
        let mut broken = all[3].clone();
        broken.flip(20);
        assert!(send(&mut decoder, 5, &broken, FRAME).is_empty());
        for number in [0, 5] {
            let mut string = all[3].clone();
            string.put(84, 4, number);
            string.hamming();
            assert!(send(&mut decoder, 5, &string, OTHER_FRAME).is_empty());
        }
        let other = strings(&Raw { slot: 6, ..raw_b() });
        for string in &other {
            assert!(send(&mut decoder, 5, string, OTHER_FRAME).is_empty());
        }
        for string in &other[..3] {
            assert!(send(&mut decoder, 6, string, FRAME).is_empty());
        }
        assert_eq!(send(&mut decoder, 6, &other[3], FRAME).len(), 1);
        decoder.set_all_ephemerides(false);
        assert!(send(&mut decoder, 6, &other[3], FRAME).is_empty());
    }

    #[test]
    fn a_record_is_made_at_string_4_and_only_when_new() {
        let all = strings(&raw_b());
        let mut nav = GlonassNav::new();
        let first = push_all(&mut nav, sat(5), &all, FRAME, now());
        assert!(gives_event(&first));
        assert!(first[..3].iter().all(Option::is_none));
        // the same four strings again: the same iode, no record
        let again = push_all(&mut nav, sat(5), &all, FRAME, now());
        assert!(again.iter().all(Option::is_none));
        // a new tb: a record
        let next = Raw { tb: 14, ..raw_b() };
        let results = push_all(&mut nav, sat(5), &strings(&next), FRAME, now());
        assert!(gives_event(&results));
        // the old tb again differs from the last record: a record
        let results = push_all(&mut nav, sat(5), &all, FRAME, now());
        assert!(gives_event(&results));
    }

    /// A new slot has no last `iode`: the record with `tb` 0 is new.
    #[test]
    fn tb_zero_is_a_new_record_for_a_new_slot() {
        let raw = Raw { tb: 0, ..raw_b() };
        let mut nav = GlonassNav::new();
        let results = push_all(&mut nav, sat(5), &strings(&raw), FRAME, now());
        assert!(gives_event(&results));
        let results = push_all(&mut nav, sat(5), &strings(&raw), FRAME, now());
        assert!(results.iter().all(Option::is_none));
    }

    #[test]
    fn each_slot_keeps_its_own_iode() {
        let raw_5 = raw_b();
        let raw_6 = Raw { slot: 6, ..raw_b() };
        let mut nav = GlonassNav::new();
        assert!(gives_event(&push_all(
            &mut nav,
            sat(5),
            &strings(&raw_5),
            FRAME,
            now()
        )));
        assert!(gives_event(&push_all(
            &mut nav,
            sat(6),
            &strings(&raw_6),
            FRAME,
            now()
        )));
        assert!(!gives_event(&push_all(
            &mut nav,
            sat(5),
            &strings(&raw_5),
            FRAME,
            now()
        )));
        assert!(!gives_event(&push_all(
            &mut nav,
            sat(6),
            &strings(&raw_6),
            FRAME,
            now()
        )));
    }

    // ---- Frame id --------------------------------------------------------------------

    /// A change of the frame id between the strings 2 and 3 clears the strings 1 and 2: the
    /// string 4 finds no string 1 and no string 2.
    #[test]
    fn a_new_frame_id_clears_the_stored_strings() {
        let all = strings(&raw_b());
        let mut nav = GlonassNav::new();
        let frames = [FRAME, FRAME, OTHER_FRAME, OTHER_FRAME];
        let results: Vec<_> = all
            .iter()
            .zip(frames)
            .map(|(s, f)| nav.push(sat(5), &words(&s.buffer(f, 0)), 0, now()))
            .collect();
        assert!(results.iter().all(Option::is_none));
    }

    /// A string 5 with a new frame id clears the strings as well (the frame id is checked
    /// for the strings 1 to 15): the strings 1 and 2 of one frame, then a string 5 of
    /// another frame, then the strings 3 and 4 of the first frame give no record. Without
    /// the clear by the string 5, the string 3 would find the id of the first frame
    /// unchanged and the string 4 would make the record.
    ///
    /// Known difference KG3 of the module documentation of `glonass`: RTKLIB-EX reads the
    /// UTC parameters of the string 5; here the string 5 gives `None`, and the expected
    /// `None` for the string 5 follows the rule of rtklib2.
    #[test]
    fn a_string_5_with_a_new_frame_id_clears_the_stored_strings() {
        let all = strings(&raw_b());
        let mut s5 = Str::new();
        s5.put(84, 4, 5);
        s5.hamming();
        let mut nav = GlonassNav::new();
        assert_eq!(
            nav.push(sat(5), &words(&all[0].buffer(FRAME, 0)), 0, now()),
            None
        );
        assert_eq!(
            nav.push(sat(5), &words(&all[1].buffer(FRAME, 0)), 0, now()),
            None
        );
        assert_eq!(
            nav.push(sat(5), &words(&s5.buffer(OTHER_FRAME, 0)), 0, now()),
            None
        );
        assert_eq!(
            nav.push(sat(5), &words(&all[2].buffer(FRAME, 0)), 0, now()),
            None
        );
        assert_eq!(
            nav.push(sat(5), &words(&all[3].buffer(FRAME, 0)), 0, now()),
            None
        );
        // without the string 5 the same strings give the record
        let results = push_all(&mut GlonassNav::new(), sat(5), &all, FRAME, now());
        assert!(gives_event(&results));
    }

    /// A string that fails the Hamming check or has the number 0 changes nothing, also
    /// when its frame id is new.
    ///
    /// Known difference KG2 of the module documentation of `glonass`: RTKLIB-EX returns
    /// an error for a string that fails the Hamming check or has the number 0; the
    /// expected `None` follows the rule of rtklib2.
    #[test]
    fn a_rejected_string_does_not_change_the_frame_id() {
        let all = strings(&raw_b());
        let mut bad = all[3].clone();
        bad.flip(20);
        let mut zero = Str::new();
        zero.hamming();
        for rejected in [bad, zero] {
            let mut nav = GlonassNav::new();
            for s in &all[..3] {
                assert_eq!(
                    nav.push(sat(5), &words(&s.buffer(FRAME, 0)), 0, now()),
                    None
                );
            }
            assert_eq!(
                nav.push(sat(5), &words(&rejected.buffer(OTHER_FRAME, 0)), 0, now()),
                None
            );
            let last = nav.push(sat(5), &words(&all[3].buffer(FRAME, 0)), 0, now());
            assert!(matches!(last, Some(NavEvent::GlonassEphemeris(_))));
        }
    }

    /// Strings of two frames that both have the frame id 0, 0 are mixed (the stored id
    /// starts as 0, 0 and no change is seen).
    #[test]
    fn strings_with_the_frame_id_zero_mix() {
        let a = strings(&raw_b());
        let b = strings(&Raw {
            pos: [(false, 1), (false, 2), (true, 3)],
            taun: (true, 4),
            ..raw_b()
        });
        let mut nav = GlonassNav::new();
        let mixed = [a[0].clone(), a[1].clone(), b[2].clone(), b[3].clone()];
        let eph = event_of(push_all(&mut nav, sat(5), &mixed, [0, 0], now()));
        assert_eq!(eph.position.as_array()[0], sm(raw_b().pos[0], 11) * 1E3);
        assert_eq!(eph.position.as_array()[1], sm(raw_b().pos[1], 11) * 1E3);
        assert_eq!(
            eph.position.as_array()[2],
            -3.0 * f64::from(1_u32 << 11).recip() * 1E3
        );
        assert_eq!(eph.taun, -4.0 * f64::from(1_u32 << 30).recip());
    }

    // ---- String number -----------------------------------------------------------------

    /// The string number 0 gives `None` and stores nothing: a string that has the content
    /// of the string 1 of another record and the number 0 does not replace the string 1.
    ///
    /// Known difference KG2 of the module documentation of `glonass`: RTKLIB-EX returns
    /// an error here; the expected values follow the rule of rtklib2: `None`.
    #[test]
    fn string_number_zero_stores_nothing() {
        let all = strings(&raw_b());
        let other = strings(&Raw {
            pos: [(true, 99), (true, 98), (true, 97)],
            ..raw_b()
        });
        let mut zero = other[0].clone();
        zero.put(84, 4, 0);
        zero.hamming();
        let mut nav = GlonassNav::new();
        assert_eq!(
            nav.push(sat(5), &words(&all[0].buffer(FRAME, 0)), 0, now()),
            None
        );
        assert_eq!(
            nav.push(sat(5), &words(&zero.buffer(FRAME, 0)), 0, now()),
            None
        );
        for s in &all[1..3] {
            assert_eq!(
                nav.push(sat(5), &words(&s.buffer(FRAME, 0)), 0, now()),
                None
            );
        }
        let last = nav.push(sat(5), &words(&all[3].buffer(FRAME, 0)), 0, now());
        let Some(NavEvent::GlonassEphemeris(eph)) = last else {
            panic!("expected an ephemeris");
        };
        assert_eq!(eph.position.as_array()[0], sm(raw_b().pos[0], 11) * 1E3);
    }

    /// The numbers 5 to 15 are accepted: they give `None`, they check the frame id, and
    /// they do not clear the strings 1 to 4 of the same frame. (a) The strings 1 to 3, a
    /// string 15 of another frame, then the string 4 of the first frame: the accepted
    /// string 15 cleared the strings and the string 4 gives `None`. With the largest
    /// number 14 the string 15 would be dropped before the check and the string 4 would
    /// give the event. (b) The strings 1 to 3, the strings 5 to 15 of the same frame,
    /// then the string 4: the event.
    ///
    /// Known difference KG3 of the module documentation of `glonass`: RTKLIB-EX reads the
    /// UTC parameters of the string 5; here the string 5 gives `None`, and the expected
    /// `None` for the string 5 follows the rule of rtklib2.
    #[test]
    fn string_numbers_5_to_15_are_accepted() {
        let all = strings(&raw_b());
        let numbered = |number| {
            let mut s = Str::new();
            s.put(84, 4, number);
            s.hamming();
            s
        };
        let push = |nav: &mut GlonassNav, s: &Str, frame| {
            nav.push(sat(5), &words(&s.buffer(frame, 0)), 0, now())
        };
        let mut nav = GlonassNav::new();
        for s in &all[..3] {
            assert_eq!(push(&mut nav, s, FRAME), None);
        }
        assert_eq!(push(&mut nav, &numbered(15), OTHER_FRAME), None);
        assert_eq!(push(&mut nav, &all[3], FRAME), None);
        // (b)
        let mut nav = GlonassNav::new();
        for s in &all[..3] {
            assert_eq!(push(&mut nav, s, FRAME), None);
        }
        for number in 5..=15 {
            assert_eq!(push(&mut nav, &numbered(number), FRAME), None);
        }
        let last = push(&mut nav, &all[3], FRAME);
        assert!(matches!(last, Some(NavEvent::GlonassEphemeris(_))));
    }

    // ---- Slot --------------------------------------------------------------------------

    #[test]
    fn a_slot_that_is_not_a_satellite_or_not_the_called_one_gives_none() {
        // slot 0 and slot 28 are not GLONASS satellites
        for slot in [0, 28, 31] {
            let raw = Raw { slot, ..raw_b() };
            let results = push_all(&mut GlonassNav::new(), sat(5), &strings(&raw), FRAME, now());
            assert!(results.iter().all(Option::is_none), "slot {slot}");
        }
        // slot 6 in the message of the satellite 5
        let other = Raw { slot: 6, ..raw_b() };
        let mut nav = GlonassNav::new();
        let results = push_all(&mut nav, sat(5), &strings(&other), FRAME, now());
        assert!(results.iter().all(Option::is_none));
        // the right slot then gives the record, the failures did not set the iode
        let results = push_all(&mut nav, sat(5), &strings(&raw_b()), FRAME, now());
        assert!(gives_event(&results));
    }
}
