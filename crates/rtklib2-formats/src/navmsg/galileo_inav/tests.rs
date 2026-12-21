use super::*;
use crate::navmsg::bits::test_support::{PI_IS, c_scale, two};

// The test pages are made by an encoder with the layout of the Galileo OS SIS ICD, issue
// 2.1 (November 2023). These places of the PDF were read (the text of the pages, and
// page 37 also as an image; the copy at the address of the module doc carries a
// "Superseded" mark on the pages that were viewed as an image) and were compared with
// the lists below, and every entry is equal:
//
// - section 4.3.2 and Table 36 (pages 37 and 38): a page part has 120 bits; the even part
//   is the even/odd bit 0, the page type bit, 112 bits of the data (1/2) and 6 tail bits;
//   the odd part is the even/odd bit 1, the page type bit, 16 bits of the data (2/2), 64
//   bits (E1-B: OSNMA 40, SAR 22, spare 2; E5b-I: Reserved 1), the 24 CRC bits, 8 bits (E1-B:
//   SSP; E5b-I: Reserved 2, not covered by the CRC) and 6 tail bits; the CRC covers the
//   even/odd bits, the page types, the data and the 64 bits, not the tail, SSP and
//   Reserved 2;
// - Tables 40 to 45 (pages 43 to 45): the fields of the word types 1 to 6, each of 128
//   bits (the word types of this encoder: the order and the width of every field);
// - Table 65 (page 54): the widths, signs and scale factors of the ephemeris values;
//   Table 66 (page 55): the value of pi; Table 67 (page 56): the GST week of 12 bits and
//   the time of week of 20 bits, and the GST start; Table 68 (page 57): the clock values;
//   Table 70 (page 59): the two BGD values; Table 72 (page 59): the ionosphere values;
// - Tables 75 to 82 (pages 63 to 65): the SVID of 6 bits with the values 1 to 36 defined,
//   the IODnav of 10 bits, the validity bits and the health bits;
// - section 5.1.9.4 (page 65), Eq. 24 and 25: the CRC. The encoder divides by G(X) bit by
//   bit, over the 196 bits that the CRC covers (no pad bits and not `crc24q`).
//
// Of the layout, only the packing of the page into the 8 words of UBX-RXM-SFRBX (the
// even part at the bit 0 and the odd part at the bit 128, most significant bit first, 8
// pad bits after each part) comes from the RTKLIB-EX source (read), because
// UBX-22008968 R01 (3.17.9) does not describe the Galileo words. The expected values of
// a record are the chosen integers times the scale of the tables as its decimal literal
// in RTKLIB-EX gives it (a few ulp from the power for 2^-32, 2^-33, 2^-34, 2^-43, 2^-46
// and 2^-59) and, for a semi-circle, times the pi of Table 66, in the order of
// RTKLIB-EX; no constant of the decoder is used. The rules of the checks and of the
// stores of the decoder (what a page must hold to be stored, when a record is new), the
// packing of `svh` and the week rule of `toe` come from the RTKLIB-EX source (read),
// unless a test names another source.

// ----- The layout of the encoder (ICD Tables 35, 36 and 40 to 45) -----

/// Bits of a word of the ICD (Tables 40 to 45).
const WORD_BITS_ICD: usize = 128;
/// Bits of the data (1/2) in the even part and of the data (2/2) in the odd part.
const DATA_EVEN_BITS: usize = 112;
/// The positions in the 256 bits of the page (the even part from 0, the odd part from 128).
const EVEN_DATA_FROM: usize = 2;
const EVEN_TAIL_FROM: usize = 114;
const EVEN_PAD_FROM: usize = 120;
const ODD_FROM: usize = 128;
const ODD_DATA_FROM: usize = 130;
const ODD_FILL_FROM: usize = 146;
const ODD_CRC_FROM: usize = 210;
const ODD_SSP_FROM: usize = 234;
const ODD_TAIL_FROM: usize = 242;
const ODD_PAD_FROM: usize = 248;
const PAGE_BITS_ICD: usize = 256;

/// A word of 128 bits made field by field, most significant bit first.
struct WordBits(Vec<bool>);

impl WordBits {
    fn new() -> WordBits {
        WordBits(Vec::new())
    }

    fn bits(&mut self, width: usize, pattern: u64) -> &mut WordBits {
        for shift in (0..width).rev() {
            self.0.push(pattern >> shift & 1 == 1);
        }
        self
    }

    fn unsigned(&mut self, width: usize, value: u64) -> &mut WordBits {
        assert!(value < 1 << width, "a field value is too wide");
        self.bits(width, value)
    }

    fn signed(&mut self, width: usize, value: i64) -> &mut WordBits {
        let limit = 1_i64 << (width - 1);
        assert!(
            -limit <= value && value < limit,
            "a field value is too wide"
        );
        self.bits(width, value as u64 & ((1 << width) - 1))
    }

    /// The reserved and spare bits: all ones, so that a decoder that reads them shows it.
    fn spare(&mut self, width: usize) -> &mut WordBits {
        self.0.extend(core::iter::repeat_n(true, width));
        self
    }

    fn done(&self) -> Vec<bool> {
        assert_eq!(self.0.len(), WORD_BITS_ICD);
        self.0.clone()
    }
}

/// The raw integers of the fields of the words 1 to 6.
#[derive(Clone, Copy)]
struct Raw {
    iod: u64,
    toe: u64,
    m0: i64,
    e: u64,
    sqrt_a: u64,
    omg0: i64,
    i0: i64,
    omg: i64,
    idot: i64,
    omgd: i64,
    deln: i64,
    cuc: i64,
    cus: i64,
    crc: i64,
    crs: i64,
    sisa: u64,
    svid: u64,
    cic: i64,
    cis: i64,
    toc: u64,
    f0: i64,
    f1: i64,
    f2: i64,
    /// `ai0` unsigned, `ai1` and `ai2` signed (ICD Table 72).
    ion: (u64, i64, i64),
    storm: u64,
    bgd_e5a: i64,
    bgd_e5b: i64,
    e5b_hs: u64,
    e1b_hs: u64,
    e5b_dvs: u64,
    e1b_dvs: u64,
    wn: u64,
    tow: u64,
    utc: [u64; 8],
}

/// The widths of the GST-UTC fields of the word 6 (Table 45): A0, A1, dtLS, tot, WN0t,
/// WNLSF, DN, dtLSF.
const UTC_WIDTHS: [usize; 8] = [32, 24, 8, 8, 8, 8, 3, 8];

/// Record A: every signed field is negative, every unsigned field has its top bit set, and
/// the fields of one unit have different values.
fn raw_a() -> Raw {
    Raw {
        iod: 1 << 9 | 5,
        toe: 1 << 13 | 11,
        m0: -(1 << 28) - 7,
        e: 1 << 31 | 9,
        sqrt_a: 1 << 31 | 21,
        omg0: -(1 << 27) - 5,
        i0: -(1 << 29) - 13,
        omg: -(1 << 26) - 17,
        idot: -(1 << 12) - 19,
        omgd: -(1 << 22) - 23,
        deln: -(1 << 14) - 29,
        cuc: -(1 << 13) - 31,
        cus: -(1 << 12) - 37,
        crc: -(1 << 14) - 41,
        crs: -(1 << 13) - 43,
        sisa: 1 << 7 | 3,
        svid: 1 << 5 | 1,
        cic: -(1 << 12) - 47,
        cis: -(1 << 11) - 53,
        toc: 1 << 13 | 17,
        f0: -(1 << 29) - 59,
        f1: -(1 << 19) - 61,
        f2: -(1 << 4) - 3,
        ion: (1 << 10 | 9, -(1 << 10) + 3, -(1 << 13) + 5),
        storm: 0b1_0101,
        bgd_e5a: -(1 << 8) - 5,
        bgd_e5b: -(1 << 7) - 9,
        e5b_hs: 1,
        e1b_hs: 2,
        e5b_dvs: 1,
        e1b_dvs: 0,
        wn: 1 << 11 | 3,
        tow: 1 << 19 | 17,
        utc: [
            1 << 31 | 1,
            1 << 23 | 3,
            1 << 7 | 5,
            1 << 7 | 7,
            1 << 7 | 9,
            1 << 7 | 11,
            5,
            1 << 7 | 13,
        ],
    }
}

/// Record B: every signed field is positive, and the values differ from those of A.
fn raw_b() -> Raw {
    Raw {
        iod: 7,
        toe: 90,
        m0: (1 << 27) + 4,
        e: 1 << 20 | 6,
        sqrt_a: (1 << 30) + 8,
        omg0: (1 << 26) + 6,
        i0: (1 << 28) + 14,
        omg: (1 << 25) + 18,
        idot: (1 << 11) + 20,
        omgd: (1 << 21) + 24,
        deln: (1 << 13) + 30,
        cuc: (1 << 12) + 32,
        cus: (1 << 11) + 38,
        crc: (1 << 13) + 42,
        crs: (1 << 12) + 44,
        sisa: 12,
        svid: 5,
        cic: (1 << 11) + 48,
        cis: (1 << 10) + 54,
        toc: 80,
        f0: (1 << 28) + 60,
        f1: (1 << 18) + 62,
        f2: (1 << 3) + 2,
        ion: (4, 5, 6),
        storm: 0b0_1010,
        bgd_e5a: (1 << 7) + 6,
        bgd_e5b: (1 << 6) + 10,
        e5b_hs: 2,
        e1b_hs: 1,
        e5b_dvs: 0,
        e1b_dvs: 1,
        wn: 100,
        tow: 1 << 12 | 1 << 9,
        utc: [3, 4, 5, 6, 7, 8, 1, 9],
    }
}

/// The word types 1 to 6 of `raw`, in the layout of Tables 40 to 45.
fn word(kind: usize, raw: &Raw) -> Vec<bool> {
    let mut w = WordBits::new();
    match kind {
        1 => {
            w.unsigned(6, 1)
                .unsigned(10, raw.iod)
                .unsigned(14, raw.toe)
                .signed(32, raw.m0)
                .unsigned(32, raw.e)
                .unsigned(32, raw.sqrt_a)
                .spare(2);
        }
        2 => {
            w.unsigned(6, 2)
                .unsigned(10, raw.iod)
                .signed(32, raw.omg0)
                .signed(32, raw.i0)
                .signed(32, raw.omg)
                .signed(14, raw.idot)
                .spare(2);
        }
        3 => {
            w.unsigned(6, 3)
                .unsigned(10, raw.iod)
                .signed(24, raw.omgd)
                .signed(16, raw.deln)
                .signed(16, raw.cuc)
                .signed(16, raw.cus)
                .signed(16, raw.crc)
                .signed(16, raw.crs)
                .unsigned(8, raw.sisa);
        }
        4 => {
            w.unsigned(6, 4)
                .unsigned(10, raw.iod)
                .unsigned(6, raw.svid)
                .signed(16, raw.cic)
                .signed(16, raw.cis)
                .unsigned(14, raw.toc)
                .signed(31, raw.f0)
                .signed(21, raw.f1)
                .signed(6, raw.f2)
                .spare(2);
        }
        5 => {
            w.unsigned(6, 5)
                .unsigned(11, raw.ion.0)
                .signed(11, raw.ion.1)
                .signed(14, raw.ion.2)
                .unsigned(5, raw.storm)
                .signed(10, raw.bgd_e5a)
                .signed(10, raw.bgd_e5b)
                .unsigned(2, raw.e5b_hs)
                .unsigned(2, raw.e1b_hs)
                .unsigned(1, raw.e5b_dvs)
                .unsigned(1, raw.e1b_dvs)
                .unsigned(12, raw.wn)
                .unsigned(20, raw.tow)
                .spare(23);
        }
        6 => {
            w.unsigned(6, 6);
            for (width, value) in UTC_WIDTHS.iter().zip(raw.utc) {
                w.unsigned(*width, value);
            }
            w.unsigned(20, raw.tow).spare(3);
        }
        _ => panic!("no such word type"),
    }
    w.done()
}

/// A word of another type than 1 to 6: the type, then ones.
fn other_word(kind: u64) -> Vec<bool> {
    WordBits::new().unsigned(6, kind).spare(122).done()
}

/// The bits of the page that a variant changes before the CRC is made.
#[derive(Clone, Copy, Default)]
struct Variant {
    /// The even/odd bit of the even part is 1.
    even_flag: bool,
    /// The even/odd bit of the odd part is 0.
    odd_flag: bool,
    /// The page type bit of the even part is 1 (alert page).
    alert_even: bool,
    /// The page type bit of the odd part is 1 (alert page).
    alert_odd: bool,
}

/// The CRC of the ICD (5.1.9.4, Eq. 24 and 25): the remainder of m(X) X^24 divided by
/// G(X) = (1+X)P(X), bit by bit; the 24 bits are p1 (the coefficient of X^23) first.
fn icd_crc(message: &[bool]) -> u32 {
    // P(X) of Eq. 25 and G(X) of Eq. 24.
    let p = [23_u32, 17, 13, 12, 11, 9, 8, 7, 5, 3, 0]
        .iter()
        .fold(0_u32, |sum, exponent| sum | 1 << exponent);
    let generator = p ^ (p << 1);
    let mut remainder = 0_u32;
    for bit in message {
        let feedback = (remainder >> 23 & 1) ^ u32::from(*bit);
        remainder = remainder << 1 & 0xFF_FFFF;
        if feedback == 1 {
            remainder ^= generator & 0xFF_FFFF;
        }
    }
    remainder
}

/// The 256 bits of a page made from the word of 128 bits (Tables 35 and 36), with the CRC.
fn page_bits(word: &[bool], variant: Variant) -> Vec<bool> {
    assert_eq!(word.len(), WORD_BITS_ICD);
    let mut page = vec![false; PAGE_BITS_ICD];
    page[0] = variant.even_flag;
    page[1] = variant.alert_even;
    page[EVEN_DATA_FROM..EVEN_TAIL_FROM].copy_from_slice(&word[..DATA_EVEN_BITS]);
    // The tail bits are 0 (4.3.2.2); the pad bits of the packing are 1.
    page[EVEN_PAD_FROM..ODD_FROM].fill(true);
    page[ODD_FROM] = !variant.odd_flag;
    page[ODD_FROM + 1] = variant.alert_odd;
    page[ODD_DATA_FROM..ODD_FILL_FROM].copy_from_slice(&word[DATA_EVEN_BITS..]);
    // OSNMA, SAR and spare (E1-B) or Reserved 1 (E5b-I): 64 bits, covered by the CRC.
    for (index, bit) in page[ODD_FILL_FROM..ODD_CRC_FROM].iter_mut().enumerate() {
        *bit = index % 3 == 0;
    }
    // SSP (E1-B) or Reserved 2 (E5b-I): 8 bits, not covered by the CRC.
    page[ODD_SSP_FROM..ODD_TAIL_FROM].fill(true);
    page[ODD_PAD_FROM..].fill(true);
    let mut covered = page[..EVEN_TAIL_FROM].to_vec();
    covered.extend_from_slice(&page[ODD_FROM..ODD_CRC_FROM]);
    assert_eq!(covered.len(), 114 + 82);
    let crc = icd_crc(&covered);
    for (index, bit) in page[ODD_CRC_FROM..ODD_SSP_FROM].iter_mut().enumerate() {
        *bit = crc >> (23 - index) & 1 == 1;
    }
    page
}

/// The 8 words of UBX-RXM-SFRBX of a page (32 bits each, most significant bit first).
fn words_of(page: &[bool]) -> [u32; WORDS_PER_PAGE] {
    let mut words = [0_u32; WORDS_PER_PAGE];
    for (index, word) in words.iter_mut().enumerate() {
        *word = page[index * 32..(index + 1) * 32]
            .iter()
            .fold(0, |sum, bit| sum << 1 | u32::from(*bit));
    }
    words
}

/// The page of a word, nominal.
fn page(word: &[bool]) -> [u32; WORDS_PER_PAGE] {
    words_of(&page_bits(word, Variant::default()))
}

/// The pages of the words 1 to 6 of `raw`, in the order 1, 2, 3, 4, 6, 5 (the order of
/// the broadcast that completes a record at the word 5).
pub(crate) fn pages_in_order(raw_kind: char, svid: u64) -> [[u32; WORDS_PER_PAGE]; 6] {
    let mut raw = if raw_kind == 'a' { raw_a() } else { raw_b() };
    raw.svid = svid;
    let w = |kind| page(&word(kind, &raw));
    [w(1), w(2), w(3), w(4), w(6), w(5)]
}

/// The satellite of the tests.
fn galileo(prn: u8) -> Satellite {
    Satellite::new(System::Galileo, prn).unwrap()
}

/// The record that the pages of `raw` give, from the chosen integers. `shift` is the
/// change of the week of `toe` and `toc`.
fn expected(raw: &Raw, shift: i32) -> Ephemeris {
    let week = i32::try_from(raw.wn).unwrap() + 1024;
    let time = |w: i32, s: f64| Time::from_gps_week(w, s).unwrap();
    let sqrt_a = raw.sqrt_a as f64 * c_scale(-19);
    Ephemeris {
        satellite: galileo(u8::try_from(raw.svid).unwrap()),
        iode: i32::try_from(raw.iod).unwrap(),
        // KE6 of `crate::navmsg::galileo_inav`: 0 here, the IODnav in RTKLIB-EX.
        iodc: 0,
        sva: u8::try_from(raw.sisa).unwrap(),
        svh: u32::try_from(raw.e5b_hs << 7 | raw.e5b_dvs << 6 | raw.e1b_hs << 1 | raw.e1b_dvs)
            .unwrap(),
        week: week + shift,
        code: 513,
        flag: 0,
        toe: time(week + shift, raw.toe as f64 * 60.0),
        toc: time(week + shift, raw.toc as f64 * 60.0),
        ttr: time(week, raw.tow as f64),
        a: sqrt_a * sqrt_a,
        e: raw.e as f64 * c_scale(-33),
        i0: raw.i0 as f64 * c_scale(-31) * PI_IS,
        omg0: raw.omg0 as f64 * c_scale(-31) * PI_IS,
        omg: raw.omg as f64 * c_scale(-31) * PI_IS,
        m0: raw.m0 as f64 * c_scale(-31) * PI_IS,
        deln: raw.deln as f64 * c_scale(-43) * PI_IS,
        omgd: raw.omgd as f64 * c_scale(-43) * PI_IS,
        idot: raw.idot as f64 * c_scale(-43) * PI_IS,
        crc: raw.crc as f64 * c_scale(-5),
        crs: raw.crs as f64 * c_scale(-5),
        cuc: raw.cuc as f64 * c_scale(-29),
        cus: raw.cus as f64 * c_scale(-29),
        cic: raw.cic as f64 * c_scale(-29),
        cis: raw.cis as f64 * c_scale(-29),
        toes: raw.toe as f64 * 60.0,
        fit: 0.0,
        f0: raw.f0 as f64 * c_scale(-34),
        f1: raw.f1 as f64 * c_scale(-46),
        f2: raw.f2 as f64 * c_scale(-59),
        group_delay: GroupDelay::Galileo {
            e1_e5a: raw.bgd_e5a as f64 * c_scale(-32),
            e1_e5b: raw.bgd_e5b as f64 * c_scale(-32),
        },
    }
}

/// Pushes the pages in order and gives the results.
fn feed(
    decoder: &mut GalileoInav,
    satellite: Satellite,
    pages: &[[u32; WORDS_PER_PAGE]],
) -> Vec<Option<NavEvent>> {
    pages
        .iter()
        .map(|words| decoder.push(satellite, words))
        .collect()
}

/// The event of the pages, which must be the last result and the only one.
fn only_last(results: Vec<Option<NavEvent>>) -> Ephemeris {
    let (last, before) = results.split_last().unwrap();
    assert!(
        before.iter().all(Option::is_none),
        "an event before the word 5"
    );
    match last {
        Some(NavEvent::Ephemeris(eph)) => eph.clone(),
        _ => panic!("no event at the word 5"),
    }
}

// ----- The fields -----

/// Every field of the record, from the words of record A (negative signed values, unsigned
/// values with the top bit set) and of record B (positive values). Source: ICD Tables 40 to
/// 45, 65, 68, 70 (the bits and the scale factors); the comparison is exact
/// (`assert_eq!`), as both sides multiply by the same literals in the same order. The
/// ionosphere fields and the fields of the word 6 are not zero and must not reach a field.
///
/// Known difference KE6 of the module documentation of `galileo_inav`: the expected
/// `iodc` is 0; RTKLIB-EX sets it to the IODnav.
#[test]
fn every_field_is_decoded() {
    for (raw_kind, raw) in [('a', raw_a()), ('b', raw_b())] {
        let mut decoder = GalileoInav::new();
        let pages = pages_in_order(raw_kind, raw.svid);
        let eph = only_last(feed(
            &mut decoder,
            galileo(u8::try_from(raw.svid).unwrap()),
            &pages,
        ));
        assert_eq!(eph, expected(&raw, 0), "record {raw_kind}");
    }
}

// ----- The health -----

/// `svh` is `(e5b_hs << 7) | (e5b_dvs << 6) | (e1b_hs << 1) | e1b_dvs`, the packing of
/// RTKLIB-EX; the fields are those of ICD Tables 78, 81 and 82. One field at a time,
/// worked by hand.
#[test]
fn health_bits_are_placed_by_the_c_formula() {
    // (e5b_hs, e1b_hs, e5b_dvs, e1b_dvs, svh)
    let cases = [
        (1, 0, 0, 0, 128),
        (2, 0, 0, 0, 256),
        (3, 0, 0, 0, 384),
        (0, 1, 0, 0, 2),
        (0, 2, 0, 0, 4),
        (0, 3, 0, 0, 6),
        (0, 0, 1, 0, 64),
        (0, 0, 0, 1, 1),
        (0, 0, 0, 0, 0),
    ];
    for (e5b_hs, e1b_hs, e5b_dvs, e1b_dvs, svh) in cases {
        let mut raw = raw_b();
        (raw.e5b_hs, raw.e1b_hs, raw.e5b_dvs, raw.e1b_dvs) = (e5b_hs, e1b_hs, e5b_dvs, e1b_dvs);
        let w = |kind| page(&word(kind, &raw));
        let pages = [w(1), w(2), w(3), w(4), w(6), w(5)];
        let eph = only_last(feed(&mut GalileoInav::new(), galileo(5), &pages));
        assert_eq!(eph.svh, svh, "health {e5b_hs} {e1b_hs} {e5b_dvs} {e1b_dvs}");
    }
}

// ----- The times -----

/// The week of `toe` and `toc` (ICD Table 67 and 5.1.2: the GST week plus 1024 is the GPS
/// week). The expected times are written by hand as
/// `Time::from_gps_week(GST week + 1024, s)`.
#[test]
fn toe_week_follows_the_half_week_rule() {
    // The limit of half a week by hand: 84 hours of 3600 s, so the raw `toe` of the
    // limit is 84 * 60 and the time of week of the limit is 84 * 3600.
    let half_week_toe: u64 = 84 * 60;
    let half_week_tow: u64 = 84 * 3600;
    // (toe, tow, toc, change of the week); `toe - tow` in the comments, in s.
    let cases: [(u64, u64, u64, i32); 7] = [
        // `toe` a little after the time of week: the same week
        (90, 1 << 12, 80, 0),
        // below -302400: `toe`, `toc` and `week` are in the next week
        (90, 3 << 17, 80, 1),
        // above 302400: the week before
        (1 << 13, 1 << 17, 70, -1),
        // exactly 302400: no change (the test is `>`)
        (half_week_toe, 0, 70, 0),
        // exactly -302400: no change (the test is `<`)
        (0, half_week_tow, 70, 0),
        // one second beyond the limit, both ways
        (half_week_toe + 1, 0, 70, -1),
        (0, half_week_tow + 60, 70, 1),
    ];
    for (toe, tow, toc, shift) in cases {
        let mut raw = raw_b();
        (raw.toe, raw.tow, raw.toc) = (toe, tow, toc);
        let w = |kind| page(&word(kind, &raw));
        let pages = [w(1), w(2), w(3), w(4), w(6), w(5)];
        let eph = only_last(feed(&mut GalileoInav::new(), galileo(5), &pages));
        let gps_week = i32::try_from(raw.wn).unwrap() + 1024;
        let hand = |week: i32, seconds: u64| Time::from_gps_week(week, seconds as f64).unwrap();
        assert_eq!(eph.week, gps_week + shift, "toe {toe} tow {tow}");
        assert_eq!(
            eph.toe,
            hand(gps_week + shift, toe * 60),
            "toe {toe} tow {tow}"
        );
        assert_eq!(
            eph.toc,
            hand(gps_week + shift, toc * 60),
            "toc {toe} tow {tow}"
        );
        // `ttr` stays in the week of the message
        assert_eq!(eph.ttr, hand(gps_week, tow), "ttr {toe} tow {tow}");
        assert_ne!(eph.toe, eph.toc);
    }
}

// ----- Records and buffer -----

/// A new decoder with the record of `raw_b` already given; returns the decoder, the pages
/// and the satellite.
fn decoder_with_record() -> (GalileoInav, [[u32; WORDS_PER_PAGE]; 6], Satellite) {
    let mut decoder = GalileoInav::new();
    let pages = pages_in_order('b', 5);
    let eph = only_last(feed(&mut decoder, galileo(5), &pages));
    assert_eq!(eph, expected(&raw_b(), 0));
    (decoder, pages, galileo(5))
}

/// The words 1, 2, 3, 4, 6 and 5 give one event, at the word 5; words 1 to 5 without a
/// word 6 give nothing at the word 5, the word 6 gives nothing, and the next word 5 gives
/// the event; without the word 2 the word 5 gives nothing.
#[test]
fn the_word_5_gives_the_event_when_the_words_1_to_4_and_6_are_there() {
    let pages = pages_in_order('b', 5);
    let results = feed(&mut GalileoInav::new(), galileo(5), &pages);
    assert!(results[..5].iter().all(Option::is_none));
    assert!(results[5].is_some());

    let mut decoder = GalileoInav::new();
    let w = |kind| page(&word(kind, &raw_b()));
    let sat = galileo(5);
    for kind in [1, 2, 3, 4, 5] {
        assert!(decoder.push(sat, &w(kind)).is_none(), "word {kind}");
    }
    assert!(decoder.push(sat, &w(6)).is_none());
    let eph = match decoder.push(sat, &w(5)) {
        Some(NavEvent::Ephemeris(eph)) => eph,
        _ => panic!("no event"),
    };
    assert_eq!(eph, expected(&raw_b(), 0));

    let mut decoder = GalileoInav::new();
    for kind in [1, 3, 4, 6, 5] {
        assert!(decoder.push(sat, &w(kind)).is_none(), "word {kind}");
    }
    // the missing word arrives: the next word 5 gives the event
    assert!(decoder.push(sat, &w(2)).is_none());
    assert!(decoder.push(sat, &w(5)).is_some());
}

/// The word types 7, 10, 16 and 63 give nothing and change no slot: their data are all
/// ones, so a slot that they changed would change the record.
#[test]
fn word_types_above_6_change_nothing() {
    let w = |kind| page(&word(kind, &raw_b()));
    let mut decoder = GalileoInav::new();
    let sat = galileo(5);
    for kind in [1, 2, 3, 4, 6] {
        assert!(decoder.push(sat, &w(kind)).is_none());
    }
    for kind in [7, 10, 16, 63] {
        assert!(
            decoder.push(sat, &page(&other_word(kind))).is_none(),
            "type {kind}"
        );
    }
    let eph = match decoder.push(sat, &w(5)) {
        Some(NavEvent::Ephemeris(eph)) => eph,
        _ => panic!("no event"),
    };
    assert_eq!(eph, expected(&raw_b(), 0));
}

/// The same record again gives nothing; a new `toc` (a new word 4), a new `toe` (a new
/// word 1) and a new IODnav in the words 1 to 4 each give an event.
#[test]
fn a_record_is_new_by_toc_toe_or_iodnav() {
    // the same pages again
    let (mut decoder, pages, sat) = decoder_with_record();
    assert!(feed(&mut decoder, sat, &pages).iter().all(Option::is_none));

    // only a new toc
    let mut raw = raw_b();
    raw.toc = 81;
    let w = |kind| page(&word(kind, &raw));
    assert!(decoder.push(sat, &w(4)).is_none());
    let eph = match decoder.push(sat, &w(5)) {
        Some(NavEvent::Ephemeris(eph)) => eph,
        _ => panic!("no event for a new toc"),
    };
    assert_eq!(eph, expected(&raw, 0));
    // and nothing more for the same data
    assert!(decoder.push(sat, &w(5)).is_none());

    // only a new toe, in the same decoder (the last record has the new toc)
    raw.toe = 91;
    let w = |kind| page(&word(kind, &raw));
    assert!(decoder.push(sat, &w(1)).is_none());
    let eph = match decoder.push(sat, &w(5)) {
        Some(NavEvent::Ephemeris(eph)) => eph,
        _ => panic!("no event for a new toe"),
    };
    assert_eq!(eph, expected(&raw, 0));

    // a new IODnav in the words 1 to 4: the same toe and toc
    raw.iod = 8;
    let w = |kind| page(&word(kind, &raw));
    for kind in [1, 2, 3, 4] {
        assert!(decoder.push(sat, &w(kind)).is_none());
    }
    let eph = match decoder.push(sat, &w(5)) {
        Some(NavEvent::Ephemeris(eph)) => eph,
        _ => panic!("no event for a new IODnav"),
    };
    assert_eq!(eph, expected(&raw, 0));
}

/// ICD builders above supply valid pages. The flag for all ephemerides keeps validation,
/// type-5 trigger and ionosphere store.
///
/// Source: the RTKLIB-EX source (read) with the receiver option `-EPHALL` for the flag; the
/// switch of the flag at run time is the documented behaviour of this crate. Known difference
/// KE1 of the module documentation of `galileo_inav`: RTKLIB-EX returns an error for the page
/// with a wrong CRC, for the pages with wrong even/odd bits and for the word 5 that makes a
/// record with the SVID 6 for the satellite 5; the expected empty event lists follow the rule
/// of rtklib2.
#[test]
fn all_ephemerides_galileo() {
    use crate::raw::RawEvent;
    use crate::ubx::decoder::UbxDecoder;
    use crate::ubx::sfrbx::{Sfrbx, tests::payload};
    use crate::ubx::{Frame, Message};

    let send = |decoder: &mut UbxDecoder, sv: u8, words: &[u32; WORDS_PER_PAGE], sig| {
        let mut bytes = payload(2, sv, words);
        bytes[2] = sig;
        let frame = Frame::new(Sfrbx::CLASS, Sfrbx::ID, bytes).unwrap();
        let mut events = Vec::new();
        decoder.push_frame(&frame, &mut events);
        events
    };
    let pages = pages_in_order('b', 5);
    let mut direct = GalileoInav::new();
    assert_eq!(
        only_last(feed(&mut direct, galileo(5), &pages)),
        expected(&raw_b(), 0)
    );
    assert!(
        feed(&mut direct, galileo(5), &pages)
            .iter()
            .all(Option::is_none)
    );
    let mut decoder = UbxDecoder::new();
    decoder.set_time(crate::navmsg::gps_lnav::tests::now());
    for words in &pages[..5] {
        assert!(send(&mut decoder, 5, words, 1).is_empty());
    }
    let first = vec![RawEvent::Navigation(NavEvent::Ephemeris(expected(
        &raw_b(),
        0,
    )))];
    assert_eq!(send(&mut decoder, 5, &pages[5], 1), first);
    assert!(send(&mut decoder, 5, &pages[5], 1).is_empty());
    decoder.set_all_ephemerides(true);
    for _ in 0..2 {
        assert_eq!(send(&mut decoder, 5, &pages[5], 5), first);
    }
    for words in &pages[..5] {
        assert!(send(&mut decoder, 5, words, 1).is_empty());
    }

    let changed = Raw {
        toc: raw_b().toc + 1,
        ..raw_b()
    };
    assert!(send(&mut decoder, 5, &page(&word(4, &changed)), 1).is_empty());
    let changed_event = vec![RawEvent::Navigation(NavEvent::Ephemeris(expected(
        &changed, 0,
    )))];
    assert_eq!(send(&mut decoder, 5, &pages[5], 1), changed_event);
    decoder.set_all_ephemerides(false);
    assert!(send(&mut decoder, 5, &pages[5], 1).is_empty());
    assert!(send(&mut decoder, 5, &pages[3], 1).is_empty());
    assert_eq!(send(&mut decoder, 5, &pages[5], 1), first);

    // The ionosphere values are stored before duplicate suppression.
    let ion = Raw {
        ion: (1, 2, 3),
        storm: 0,
        ..raw_b()
    };
    let ion_page = page(&word(5, &ion));
    assert!(send(&mut decoder, 5, &ion_page, 1).is_empty());
    assert_eq!(
        decoder.galileo_ionosphere(),
        Some(expected_ionosphere(&ion))
    );
    decoder.set_all_ephemerides(true);
    assert_eq!(send(&mut decoder, 5, &ion_page, 1), first);

    let mut broken = page_bits(&word(5, &raw_b()), Variant::default());
    broken[EVEN_DATA_FROM] = !broken[EVEN_DATA_FROM];
    assert!(send(&mut decoder, 5, &words_of(&broken), 1).is_empty());
    for variant in [
        Variant {
            even_flag: true,
            ..Variant::default()
        },
        Variant {
            odd_flag: true,
            ..Variant::default()
        },
        Variant {
            alert_even: true,
            ..Variant::default()
        },
        Variant {
            alert_odd: true,
            ..Variant::default()
        },
    ] {
        let invalid = words_of(&page_bits(&word(5, &raw_b()), variant));
        assert!(send(&mut decoder, 5, &invalid, 1).is_empty());
    }
    let inconsistent = Raw {
        iod: raw_b().iod + 1,
        ..raw_b()
    };
    assert!(send(&mut decoder, 5, &page(&word(2, &inconsistent)), 1).is_empty());
    assert!(send(&mut decoder, 5, &pages[5], 1).is_empty());
    assert!(send(&mut decoder, 5, &pages[1], 1).is_empty());
    assert_eq!(send(&mut decoder, 5, &pages[5], 1), first);
    // F/NAV remains skipped; neither signal selection option added.
    assert!(send(&mut decoder, 5, &pages[5], 3).is_empty());

    let other = pages_in_order('b', 6);
    assert!(send(&mut decoder, 5, &other[3], 1).is_empty());
    assert!(send(&mut decoder, 5, &other[5], 1).is_empty());
    for words in &other[..5] {
        assert!(send(&mut decoder, 6, words, 1).is_empty());
    }
    assert_eq!(send(&mut decoder, 6, &other[5], 1).len(), 1);
    decoder.set_all_ephemerides(false);
    assert!(send(&mut decoder, 6, &other[5], 1).is_empty());

    let mut fresh = UbxDecoder::new();
    fresh.set_time(crate::navmsg::gps_lnav::tests::now());
    fresh.set_all_ephemerides(true);
    for words in &pages[..4] {
        assert!(send(&mut fresh, 5, words, 1).is_empty());
    }
    assert!(send(&mut fresh, 5, &pages[5], 1).is_empty());
    assert!(fresh.galileo_ionosphere().is_none());
    assert!(send(&mut fresh, 5, &pages[4], 1).is_empty());
    assert_eq!(send(&mut fresh, 5, &pages[5], 1), first);
}

/// An IODnav of one of the words 1 to 4 that differs from the others gives nothing, for
/// each of the four words; then a good word and the word 5 give the event.
#[test]
fn a_different_iodnav_in_one_word_gives_nothing() {
    let good = raw_b();
    let mut bad = raw_b();
    bad.iod = 6;
    for wrong in [1_usize, 2, 3, 4] {
        let mut decoder = GalileoInav::new();
        let sat = galileo(5);
        for kind in [1, 2, 3, 4] {
            let source = if kind == wrong { &bad } else { &good };
            assert!(decoder.push(sat, &page(&word(kind, source))).is_none());
        }
        assert!(decoder.push(sat, &page(&word(6, &good))).is_none());
        assert!(
            decoder.push(sat, &page(&word(5, &good))).is_none(),
            "word {wrong}"
        );
        // a good word again and the word 5
        assert!(decoder.push(sat, &page(&word(wrong, &good))).is_none());
        let eph = match decoder.push(sat, &page(&word(5, &good))) {
            Some(NavEvent::Ephemeris(eph)) => eph,
            _ => panic!("no event after the good word {wrong}"),
        };
        assert_eq!(eph, expected(&good, 0));
    }
}

/// Two satellites keep their own buffer and their own last record; a satellite of another
/// system gives nothing.
#[test]
fn satellites_keep_their_own_state() {
    let a = pages_in_order('a', 33);
    let b = pages_in_order('b', 5);
    let (sat_a, sat_b) = (galileo(33), galileo(5));
    let mut decoder = GalileoInav::new();
    // the words of the satellites are mixed; a buffer shared by both would break a record
    for index in 0..4 {
        assert!(decoder.push(sat_a, &a[index]).is_none());
        assert!(decoder.push(sat_b, &b[index]).is_none());
    }
    assert!(decoder.push(sat_a, &a[4]).is_none());
    assert!(decoder.push(sat_b, &b[4]).is_none());
    let eph_b = match decoder.push(sat_b, &b[5]) {
        Some(NavEvent::Ephemeris(eph)) => eph,
        _ => panic!("no event for E05"),
    };
    let eph_a = match decoder.push(sat_a, &a[5]) {
        Some(NavEvent::Ephemeris(eph)) => eph,
        _ => panic!("no event for E33"),
    };
    assert_eq!(eph_a, expected(&raw_a(), 0));
    assert_eq!(eph_b, expected(&raw_b(), 0));
    // each satellite has its own last record: both repeat without an event
    assert!(decoder.push(sat_a, &a[5]).is_none());
    assert!(decoder.push(sat_b, &b[5]).is_none());
    // a GPS satellite gives nothing
    let gps = Satellite::new(System::Gps, 5).unwrap();
    assert!(feed(&mut decoder, gps, &b).iter().all(Option::is_none));
}

// ----- The page checks -----

/// Whether a page is stored. The decoder has the record of A; the page under test is a
/// word 4 with a new `toc`; the word 5 that follows gives an event only when that page
/// was stored.
fn stores_word4(page: &[u32; WORDS_PER_PAGE]) -> bool {
    let raw = raw_a();
    let pages = pages_in_order('a', raw.svid);
    let sat = galileo(u8::try_from(raw.svid).unwrap());
    let mut decoder = GalileoInav::new();
    assert!(feed(&mut decoder, sat, &pages)[5].is_some());
    assert!(decoder.push(sat, page).is_none());
    decoder.push(sat, &pages[5]).is_some()
}

/// The same for a word 6, whose fields no record uses (KE3 of
/// `crate::navmsg::galileo_inav`): a flipped bit that is not found by a check cannot
/// change anything else. The decoder has the words 1 to 5; the word 5 after the page
/// under test gives an event only when that word 6 was stored.
fn stores_word6(page: &[u32; WORDS_PER_PAGE]) -> bool {
    let raw = raw_b();
    let sat = galileo(5);
    let mut decoder = GalileoInav::new();
    for kind in [1, 2, 3, 4, 5] {
        assert!(decoder.push(sat, &self::page(&word(kind, &raw))).is_none());
    }
    assert!(decoder.push(sat, page).is_none());
    decoder.push(sat, &self::page(&word(5, &raw))).is_some()
}

/// The word 4 of A with a new `toc`.
fn word4_new_toc() -> Vec<bool> {
    let mut raw = raw_a();
    raw.toc = 1 << 13 | 19;
    word(4, &raw)
}

fn with_flip(mut bits: Vec<bool>, position: usize) -> [u32; WORDS_PER_PAGE] {
    bits[position] = !bits[position];
    words_of(&bits)
}

/// The even/odd bits: a 1 in the even part and a 0 in the odd part, each with a correct
/// CRC. The control page is stored.
///
/// Known difference KE1 of the module documentation of `galileo_inav`: RTKLIB-EX returns
/// an error here; the expected values follow the rule of rtklib2: `None`.
#[test]
fn wrong_even_odd_bits_are_rejected() {
    let word = word4_new_toc();
    assert!(stores_word4(&words_of(&page_bits(
        &word,
        Variant::default()
    ))));
    for variant in [
        Variant {
            even_flag: true,
            ..Variant::default()
        },
        Variant {
            odd_flag: true,
            ..Variant::default()
        },
    ] {
        assert!(!stores_word4(&words_of(&page_bits(&word, variant))));
    }
}

/// An alert page: the page type bit in the even part or in the odd part, with a correct
/// CRC, is not stored.
#[test]
fn alert_pages_are_rejected() {
    let word = word4_new_toc();
    for variant in [
        Variant {
            alert_even: true,
            ..Variant::default()
        },
        Variant {
            alert_odd: true,
            ..Variant::default()
        },
    ] {
        assert!(!stores_word4(&words_of(&page_bits(&word, variant))));
    }
}

/// One flipped bit in each part that the CRC covers (ICD 4.3.2.3 and 5.1.9.4) is
/// rejected: the data of the even part, the data of the odd part, the 64 bits between the
/// data and the CRC, and the CRC field itself, at the first and the last bit of the part
/// where the word 4 allows it (the bits before 24 are the type, the IODnav and the SVID,
/// and a flip there changes the word); the word 6, whose fields are read past, gives the
/// bits from 8.
///
/// Known difference KE1 of the module documentation of `galileo_inav`: RTKLIB-EX returns
/// an error here; the expected values follow the rule of rtklib2: `None`.
#[test]
fn a_flipped_covered_bit_is_rejected() {
    let word4 = page_bits(&word4_new_toc(), Variant::default());
    assert!(stores_word4(&words_of(&word4)));
    for position in [24, 42, 113, 130, 145, 146, 177, 209, 210, 221, 233] {
        assert!(
            !stores_word4(&with_flip(word4.clone(), position)),
            "bit {position}"
        );
    }
    let word6 = page_bits(&word(6, &raw_b()), Variant::default());
    assert!(stores_word6(&words_of(&word6)));
    for position in [8, 9, 20, 113, 130, 145, 209, 210, 233] {
        assert!(
            !stores_word6(&with_flip(word6.clone(), position)),
            "bit {position}"
        );
    }
}

/// One flipped bit in each part that the CRC does not cover (even tail, even pad, odd SSP
/// or Reserved 2, odd tail, odd pad) is accepted: the page is stored.
#[test]
fn a_flipped_uncovered_bit_is_accepted() {
    let word4 = page_bits(&word4_new_toc(), Variant::default());
    for position in [114, 117, 119, 120, 127, 234, 238, 241, 242, 247, 248, 255] {
        assert!(
            stores_word4(&with_flip(word4.clone(), position)),
            "bit {position}"
        );
    }
    let word6 = page_bits(&word(6, &raw_b()), Variant::default());
    for position in [114, 119, 120, 127, 234, 241, 242, 247, 248, 255] {
        assert!(
            stores_word6(&with_flip(word6.clone(), position)),
            "bit {position}"
        );
    }
}

// ----- The satellite -----

/// An SVID that is no Galileo satellite (0, 37 and 63; ICD Table 75: 1 to 36 are
/// defined) gives nothing. An SVID of another satellite gives nothing and does not change
/// the state: the pages with the right SVID then give the event.
///
/// Known difference KE1 of the module documentation of `galileo_inav`, for the SVID 7 in the
/// message of the satellite 5: RTKLIB-EX returns an error at the word 5; the expected `None`
/// follows the rule of rtklib2. The SVIDs 0, 37 and 63 give no record and no error in both.
#[test]
fn the_svid_must_be_the_satellite_of_the_message() {
    for svid in [0, 37, 63] {
        let pages = pages_in_order('b', svid);
        let results = feed(&mut GalileoInav::new(), galileo(5), &pages);
        assert!(results.iter().all(Option::is_none), "SVID {svid}");
    }
    let mut decoder = GalileoInav::new();
    let sat = galileo(5);
    let wrong = pages_in_order('b', 7);
    assert!(feed(&mut decoder, sat, &wrong).iter().all(Option::is_none));
    let right = pages_in_order('b', 5);
    assert!(decoder.push(sat, &right[3]).is_none());
    let eph = match decoder.push(sat, &right[5]) {
        Some(NavEvent::Ephemeris(eph)) => eph,
        _ => panic!("no event for the right SVID"),
    };
    assert_eq!(eph, expected(&raw_b(), 0));
}

// ----- Ionosphere values -----

/// The values for the chosen integers: `ai0` unsigned 11 bits times 0.25, `ai1` signed 11
/// bits times `2^-8`, `ai2` signed 14 bits times `2^-15`, the flags unsigned 5 bits.
fn expected_ionosphere(raw: &Raw) -> GalileoIonosphere {
    GalileoIonosphere {
        ai: [
            raw.ion.0 as f64 * 0.25,
            raw.ion.1 as f64 * two(-8),
            raw.ion.2 as f64 * two(-15),
        ],
        flags: u8::try_from(raw.storm).unwrap(),
    }
}

/// The words 1 to 6 of a record give the ionosphere values of the word 5. Record A has
/// the sign bit set in `ai1` and `ai2`; record B has them clear. No value before the word
/// 5.
#[test]
fn the_word_5_gives_the_ionosphere_values() {
    for (raw_kind, raw) in [('a', raw_a()), ('b', raw_b())] {
        let mut decoder = GalileoInav::new();
        assert!(decoder.ionosphere().is_none());
        let sat = galileo(u8::try_from(raw.svid).unwrap());
        let pages = pages_in_order(raw_kind, raw.svid);
        for words in &pages[..5] {
            assert!(decoder.push(sat, words).is_none());
            assert!(decoder.ionosphere().is_none(), "before the word 5");
        }
        assert!(decoder.push(sat, &pages[5]).is_some());
        assert_eq!(
            decoder.ionosphere(),
            Some(expected_ionosphere(&raw)),
            "record {raw_kind}"
        );
    }
    // The signs of record A (negative `ai1` and `ai2`) are real, not zero.
    let a = expected_ionosphere(&raw_a());
    assert!(a.ai[1] < 0.0 && a.ai[2] < 0.0);
}

/// The values are stored before the test of the last record: the same record with other
/// ionosphere values gives no event and changes the values. The values are one set for all
/// satellites.
#[test]
fn the_values_change_when_the_record_is_old() {
    let raw = raw_a();
    let sat = galileo(u8::try_from(raw.svid).unwrap());
    let mut decoder = GalileoInav::new();
    feed(&mut decoder, sat, &pages_in_order('a', raw.svid));
    let mut other = raw;
    other.ion = (5, 6, 7);
    other.storm = 3;
    let word5 = page(&word(5, &other));
    assert!(decoder.push(sat, &word5).is_none(), "old record");
    assert_eq!(decoder.ionosphere(), Some(expected_ionosphere(&other)));
    assert_ne!(expected_ionosphere(&other), expected_ionosphere(&raw));
}

/// When the SVID of the record is not the satellite, or the word 6 is missing, nothing is
/// stored: the values stay as they were.
///
/// RTKLIB-EX stores nothing in both cases too (the sources named at the top of the file). For
/// the first case it also returns an error (known difference KE1 of the module documentation
/// of `galileo_inav`), which this test does not check.
#[test]
fn no_values_without_a_record_for_the_satellite() {
    let raw = raw_a();
    // The pages say satellite `svid`; they come as satellite 7.
    let mut decoder = GalileoInav::new();
    feed(&mut decoder, galileo(7), &pages_in_order('a', raw.svid));
    assert!(decoder.ionosphere().is_none());
    // No word 6.
    let w = |kind| page(&word(kind, &raw));
    let mut decoder = GalileoInav::new();
    let sat = galileo(u8::try_from(raw.svid).unwrap());
    feed(&mut decoder, sat, &[w(1), w(2), w(3), w(4), w(5)]);
    assert!(decoder.ionosphere().is_none());
}

/// One set of values is kept for the decoder, so the later word 5 of another satellite
/// sets the value. The values are those of the formulas applied to the chosen integers.
#[test]
fn a_later_word_5_of_another_satellite_sets_the_ionosphere() {
    let mut decoder = GalileoInav::new();
    feed(&mut decoder, galileo(5), &pages_in_order('a', 5));
    assert_eq!(decoder.ionosphere(), Some(expected_ionosphere(&raw_a())));
    feed(&mut decoder, galileo(7), &pages_in_order('b', 7));
    assert_eq!(decoder.ionosphere(), Some(expected_ionosphere(&raw_b())));
    assert_ne!(expected_ionosphere(&raw_a()), expected_ionosphere(&raw_b()));
}
