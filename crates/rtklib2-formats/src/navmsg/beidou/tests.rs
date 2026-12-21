use super::*;
use crate::navmsg::bits::test_support::{
    C_P2_66_RCVRAW, c_scale, ephemeris, scaled, scaled_by, semicircles,
};

// The test frames are made by an encoder that is written from the layout of the RTKLIB-EX
// source (read), as a row, a bit position and a width for each part of each field, and
// from the packing of the ten words of 30 bits. It uses no constant of the decoder. Layout
// from the RTKLIB-EX source only: the BeiDou interface control document was not read (see
// the module documentation). The rules and formulas of the decoder (the checks of the
// rows, the buffers, when a record is new, `iode`, the group delay, the GEO rule by PRN)
// also come from the RTKLIB-EX source (read), unless a test names another source.
//
// The expected values of a record are the chosen integers times the decimal literal of
// the scale in RTKLIB-EX, times the pi of `SC2RAD` for a semi-circle, in the order of
// RTKLIB-EX; the group delays are the integer times 0.1 times 1E-9. The times are worked
// out by hand below.
//
// The integers of the record A are bit patterns (see `d1_raw` and `d2_raw`). Every
// signed field has its sign bit set, every unsigned field its top bit, every part of a
// split field is non-zero and parts of equal width have other values. The record B has
// the complement of every pattern: the sign and the top bit are clear and the parts have
// other values.

/// The weeks from the GPS origin (1980-01-06) to the BeiDou origin (2006-01-01): 9492 days
/// of 7 per week.
const GPS_WEEK_OF_BDT_ORIGIN: i32 = 1356;

/// BDT is 14 s behind GPS time (RTKLIB-EX value).
const GPS_MINUS_BDT_S: f64 = 14.0;

/// The time of a BDT week and time of week, by hand, as the GPS time of the record.
fn gps_time(bdt_week: i64, bdt_sow: f64) -> Time {
    Time::from_gps_week(
        i32::try_from(bdt_week).unwrap() + GPS_WEEK_OF_BDT_ORIGIN,
        bdt_sow + GPS_MINUS_BDT_S,
    )
    .unwrap()
}

/// Which of the two records.
#[derive(Clone, Copy, PartialEq)]
enum Variant {
    A,
    B,
}

/// The integer of a field of `width` bits: the pattern in the record A, its complement in
/// the record B; two's complement for a signed field.
fn pick(variant: Variant, width: u32, signed: bool, pattern: u64) -> i64 {
    let mask = (1_u64 << width) - 1;
    let bits = if variant == Variant::A {
        pattern
    } else {
        !pattern & mask
    };
    if signed && bits >> (width - 1) == 1 {
        bits as i64 - (1_i64 << width)
    } else {
        bits as i64
    }
}

/// One part of a field of the encoder: the row, the bit position in the row, the width.
type TestPart = (usize, usize, usize);

/// A field that the encoder wrote: the widths of its parts, its width and its integer.
struct Put {
    widths: Vec<usize>,
    width: usize,
    raw: i64,
}

/// The 10 rows of 300 bits (30 bits of 10 words). A bit that no field
/// covers (the parity bits too) holds junk.
struct Rows {
    bits: [[bool; 300]; 10],
    log: Vec<Put>,
}

impl Rows {
    fn new() -> Rows {
        let mut bits = [[false; 300]; 10];
        for (row, row_bits) in bits.iter_mut().enumerate() {
            for (index, bit) in row_bits.iter_mut().enumerate() {
                *bit = (row + index) % 3 == 0;
            }
        }
        Rows {
            bits,
            log: Vec::new(),
        }
    }

    /// Writes the low bits of `raw` (two's complement) over the parts, the most significant
    /// part first.
    fn write(&mut self, parts: &[TestPart], raw: i64) -> usize {
        let width: usize = parts.iter().map(|part| part.2).sum();
        assert!((-(1_i64 << width)..(1_i64 << width)).contains(&raw));
        let mut k = 0;
        for (row, pos, len) in parts {
            for bit in 0..*len {
                self.bits[*row][pos + bit] = (raw as u64 >> (width - 1 - k)) & 1 == 1;
                k += 1;
            }
        }
        width
    }

    /// A field of the record: it is also logged for the check of the design of the data.
    fn put(&mut self, parts: &[TestPart], raw: i64) {
        let width = self.write(parts, raw);
        let widths = parts.iter().map(|part| part.2).collect();
        self.log.push(Put { widths, width, raw });
    }

    /// A field that has a fixed value (a number or a time of week of a chain).
    fn put_fixed(&mut self, parts: &[TestPart], raw: i64) {
        self.write(parts, raw);
    }

    /// The ten words of a row as a receiver delivers them: the 30 bits and two junk bits
    /// on top.
    fn words(&self, row: usize) -> [u32; 10] {
        let mut words = [0_u32; 10];
        for (n, word) in words.iter_mut().enumerate() {
            let mut data = 0_u32;
            for k in 0..30 {
                data = (data << 1) | u32::from(self.bits[row][n * 30 + k]);
            }
            let top = if n % 2 == 0 { 0b11 } else { 0b10 };
            *word = (top << 30) | data;
        }
        words
    }
}

/// The part of a time of week (8 and 12 bits) of a row.
fn sow(row: usize) -> [TestPart; 2] {
    [(row, 18, 8), (row, 30, 12)]
}

/// The integers of a D1 message.
#[derive(Clone)]
struct D1Raw {
    sow1: i64,
    week: i64,
    svh: i64,
    aodc: i64,
    urai: i64,
    toc: i64,
    tgd1: i64,
    tgd2: i64,
    f2: i64,
    f0: i64,
    f1: i64,
    deln: i64,
    cuc: i64,
    m0: i64,
    e: i64,
    cus: i64,
    crc: i64,
    crs: i64,
    sqrt_a: i64,
    toe: i64,
    i0: i64,
    cic: i64,
    omgd: i64,
    cis: i64,
    idot: i64,
    omg0: i64,
    omg: i64,
}

/// The patterns of the record A of D1: `(width, signed, pattern)`.
fn d1_raw(v: Variant) -> D1Raw {
    let p = |width, signed, pattern| pick(v, width, signed, pattern);
    D1Raw {
        sow1: p(20, false, 0x8C4A5),
        week: p(13, false, 0x15A3),
        svh: p(1, false, 1),
        aodc: p(5, false, 0b10110),
        urai: p(4, false, 0b1010),
        toc: p(17, false, 0x12345),
        tgd1: p(10, true, 0x2B5),
        tgd2: p(10, true, 0x2D3),
        f2: p(11, true, 0x5A7),
        f0: p(24, true, 0x9A_3C5E),
        f1: p(22, true, 0x2B_4D79),
        deln: p(16, true, 0xA5C3),
        cuc: p(18, true, 0x2_B7E1),
        m0: p(32, true, 0xB2C4_5E19),
        e: p(32, false, 0x8C3A_71D5),
        cus: p(18, true, 0x2_C5A3),
        crc: p(18, true, 0x3_A5C7),
        crs: p(18, true, 0x2_E1B9),
        sqrt_a: p(32, false, 0xA1B2_C3D4),
        toe: p(17, false, 0x12345),
        i0: p(32, true, 0x9C3E_5A71),
        cic: p(18, true, 0x2_A4D1),
        omgd: p(24, true, 0xC5_A3E7),
        cis: p(18, true, 0x2_D6B5),
        idot: p(14, true, 0x2A55),
        omg0: p(32, true, 0xE3A5_91C7),
        omg: p(32, true, 0xD4B6_1F2A),
    }
}

/// The three D1 subframes of a record as rows 0 to 2 (the row, the bit position and the
/// width of every part).
fn d1_rows(raw: &D1Raw) -> Rows {
    let mut r = Rows::new();
    // The subframe numbers and the times of week.
    for (row, number) in [(0, 1), (1, 2), (2, 3)] {
        r.put_fixed(&[(row, 15, 3)], number);
    }
    r.put(&sow(0), raw.sow1);
    r.put_fixed(&sow(1), raw.sow1 + 6);
    r.put_fixed(&sow(2), raw.sow1 + 12);
    // Subframe 1.
    r.put(&[(0, 42, 1)], raw.svh);
    r.put(&[(0, 43, 5)], raw.aodc);
    r.put(&[(0, 48, 4)], raw.urai);
    r.put(&[(0, 60, 13)], raw.week);
    r.put(&[(0, 73, 9), (0, 90, 8)], raw.toc);
    r.put(&[(0, 98, 10)], raw.tgd1);
    r.put(&[(0, 108, 4), (0, 120, 6)], raw.tgd2);
    r.put(&[(0, 214, 11)], raw.f2);
    r.put(&[(0, 225, 7), (0, 240, 17)], raw.f0);
    r.put(&[(0, 257, 5), (0, 270, 17)], raw.f1);
    // Subframe 2; `toe` is the 2 high bits here and 15 low bits in subframe 3.
    r.put(&[(1, 42, 10), (1, 60, 6)], raw.deln);
    r.put(&[(1, 66, 16), (1, 90, 2)], raw.cuc);
    r.put(&[(1, 92, 20), (1, 120, 12)], raw.m0);
    r.put(&[(1, 132, 10), (1, 150, 22)], raw.e);
    r.put(&[(1, 180, 18)], raw.cus);
    r.put(&[(1, 198, 4), (1, 210, 14)], raw.crc);
    r.put(&[(1, 224, 8), (1, 240, 10)], raw.crs);
    r.put(&[(1, 250, 12), (1, 270, 20)], raw.sqrt_a);
    r.put(&[(1, 290, 2), (2, 42, 10), (2, 60, 5)], raw.toe);
    // Subframe 3.
    r.put(&[(2, 65, 17), (2, 90, 15)], raw.i0);
    r.put(&[(2, 105, 7), (2, 120, 11)], raw.cic);
    r.put(&[(2, 131, 11), (2, 150, 13)], raw.omgd);
    r.put(&[(2, 163, 9), (2, 180, 9)], raw.cis);
    r.put(&[(2, 189, 13), (2, 210, 1)], raw.idot);
    r.put(&[(2, 211, 21), (2, 240, 11)], raw.omg0);
    r.put(&[(2, 251, 11), (2, 270, 21)], raw.omg);
    r
}

/// The integers of a D2 message.
#[derive(Clone)]
struct D2Raw {
    sow1: i64,
    week: i64,
    svh: i64,
    aodc: i64,
    urai: i64,
    toc: i64,
    tgd1: i64,
    tgd2: i64,
    f0: i64,
    f1: i64,
    f2: i64,
    deln: i64,
    cuc: i64,
    m0: i64,
    cus: i64,
    e: i64,
    sqrt_a: i64,
    cic: i64,
    cis: i64,
    toe: i64,
    i0: i64,
    crc: i64,
    crs: i64,
    omgd: i64,
    omg0: i64,
    omg: i64,
    idot: i64,
}

fn d2_raw(v: Variant) -> D2Raw {
    let p = |width, signed, pattern| pick(v, width, signed, pattern);
    D2Raw {
        sow1: p(20, false, 0x8C4A5),
        week: p(13, false, 0x15A3),
        svh: p(1, false, 1),
        aodc: p(5, false, 0b10110),
        urai: p(4, false, 0b1010),
        toc: p(17, false, 0x12345),
        tgd1: p(10, true, 0x2B5),
        tgd2: p(10, true, 0x2D3),
        f0: p(24, true, 0x9A_3C5E),
        f1: p(22, true, 0x2B_4D79),
        f2: p(11, true, 0x5A7),
        deln: p(16, true, 0xA5C3),
        cuc: p(18, true, 0x2_B7E1),
        m0: p(32, true, 0xB2C4_5E19),
        cus: p(18, true, 0x2_C5A3),
        e: p(32, false, 0x8C3A_71D5),
        sqrt_a: p(32, false, 0xA1B2_C3D4),
        cic: p(18, true, 0x2_A4D1),
        cis: p(18, true, 0x2_D6B5),
        toe: p(17, false, 0x12345),
        i0: p(32, true, 0x9C3E_5A71),
        crc: p(18, true, 0x3_A5C7),
        crs: p(18, true, 0x2_E1B9),
        omgd: p(24, true, 0xC5_A3E7),
        omg0: p(32, true, 0xE3A5_91C7),
        omg: p(32, true, 0xD4B6_1F2A),
        idot: p(14, true, 0x2A55),
    }
}

/// The D2 pages of a record as rows 0 to 9. Every row has the subframe number 1 and its
/// page number; the page 2 (row 1) is not read and holds junk apart from these two.
fn d2_rows(raw: &D2Raw) -> Rows {
    let mut r = Rows::new();
    for row in 0..10 {
        r.put_fixed(&[(row, 15, 3)], 1);
        r.put_fixed(&[(row, 42, 4)], row as i64 + 1);
    }
    // Times of week: page 1, then page 3 at +6 s and each next page at +3 s.
    r.put(&sow(0), raw.sow1);
    for (row, step) in [
        (2, 6),
        (3, 9),
        (4, 12),
        (5, 15),
        (6, 18),
        (7, 21),
        (8, 24),
        (9, 27),
    ] {
        r.put_fixed(&sow(row), raw.sow1 + step);
    }
    // Page 1.
    r.put(&[(0, 46, 1)], raw.svh);
    r.put(&[(0, 47, 5)], raw.aodc);
    r.put(&[(0, 60, 4)], raw.urai);
    r.put(&[(0, 64, 13)], raw.week);
    r.put(&[(0, 77, 5), (0, 90, 12)], raw.toc);
    r.put(&[(0, 102, 10)], raw.tgd1);
    r.put(&[(0, 120, 10)], raw.tgd2);
    // Page 3, page 4, page 5.
    r.put(&[(2, 100, 12), (2, 120, 12)], raw.f0);
    r.put(&[(2, 132, 4), (3, 46, 6), (3, 60, 12)], raw.f1);
    r.put(&[(3, 72, 10), (3, 90, 1)], raw.f2);
    r.put(&[(3, 96, 16)], raw.deln);
    r.put(&[(3, 120, 14), (4, 46, 4)], raw.cuc);
    r.put(&[(4, 50, 2), (4, 60, 22), (4, 90, 8)], raw.m0);
    r.put(&[(4, 98, 14), (4, 120, 4)], raw.cus);
    // Page 5 high part and page 6: `e` over two pages.
    r.put(&[(4, 124, 10), (5, 46, 6), (5, 60, 16)], raw.e);
    r.put(&[(5, 76, 6), (5, 90, 22), (5, 120, 4)], raw.sqrt_a);
    // Page 6 high part and page 7.
    r.put(&[(5, 124, 10), (6, 46, 6), (6, 60, 2)], raw.cic);
    r.put(&[(6, 62, 18)], raw.cis);
    r.put(&[(6, 80, 2), (6, 90, 15)], raw.toe);
    // Page 7 high part and page 8.
    r.put(&[(6, 105, 7), (6, 120, 14), (7, 46, 6), (7, 60, 5)], raw.i0);
    r.put(&[(7, 65, 17), (7, 90, 1)], raw.crc);
    r.put(&[(7, 91, 18)], raw.crs);
    r.put(&[(7, 109, 3), (7, 120, 16), (8, 46, 5)], raw.omgd);
    // Page 9 and page 10.
    r.put(&[(8, 51, 1), (8, 60, 22), (8, 90, 9)], raw.omg0);
    r.put(&[(8, 99, 13), (8, 120, 14), (9, 46, 5)], raw.omg);
    r.put(&[(9, 51, 1), (9, 60, 13)], raw.idot);
    r
}

/// The words of the D1 subframes 1 to 3 of the record A, for the tests of the UBX dispatch.
pub(crate) fn d1_sample() -> [[u32; 10]; 3] {
    let rows = d1_rows(&d1_raw(Variant::A));
    [rows.words(0), rows.words(1), rows.words(2)]
}

/// The words of the D2 pages 1 to 10 of the record A, for the tests of the UBX dispatch.
pub(crate) fn d2_sample() -> [[u32; 10]; 10] {
    let rows = d2_rows(&d2_raw(Variant::A));
    core::array::from_fn(|row| rows.words(row))
}

fn sat(prn: u8) -> Satellite {
    Satellite::new(System::BeiDou, prn).unwrap()
}

/// Pushes the words and gives the event.
fn push(decoder: &mut BeidouNav, prn: u8, words: &[u32; 10]) -> Option<NavEvent> {
    decoder.push(sat(prn), words)
}

/// Pushes the three D1 subframes of the rows in order; the first two give nothing.
fn push_d1(decoder: &mut BeidouNav, prn: u8, rows: &Rows) -> Option<NavEvent> {
    assert!(push(decoder, prn, &rows.words(0)).is_none());
    assert!(push(decoder, prn, &rows.words(1)).is_none());
    push(decoder, prn, &rows.words(2))
}

/// Pushes the D2 pages 1 to 10 in order; the first nine give nothing (page 2 included).
fn push_d2(decoder: &mut BeidouNav, prn: u8, rows: &Rows) -> Option<NavEvent> {
    for row in 0..9 {
        assert!(
            push(decoder, prn, &rows.words(row)).is_none(),
            "page {}",
            row + 1
        );
    }
    push(decoder, prn, &rows.words(9))
}

/// The group delay: the integer times 0.1 times 1E-9.
fn tgd(raw: i64) -> f64 {
    raw as f64 * 0.1 * 1E-9
}

/// Checks the fields that D1 and D2 have in common against the integers. The times are
/// checked apart.
#[allow(
    clippy::too_many_arguments,
    reason = "the integers of the record, one by one"
)]
fn assert_common(
    eph: &Ephemeris,
    flag: i32,
    iodc_svh_sva_week: [i64; 4],
    tgds: [i64; 2],
    toe_raw: i64,
    sqrt_a: i64,
) {
    let [aodc, svh, urai, _week] = iodc_svh_sva_week;
    assert_eq!(eph.iodc, aodc as i32);
    assert_eq!(eph.svh, svh as u32);
    assert_eq!(eph.sva, urai as u8);
    assert_eq!(eph.code, 0);
    assert_eq!(eph.flag, flag);
    assert_eq!(eph.fit, 0.0);
    assert_eq!(
        eph.group_delay,
        GroupDelay::BeiDou {
            tgd1: tgd(tgds[0]),
            tgd2: tgd(tgds[1]),
        }
    );
    assert_eq!(eph.toes, (toe_raw * 8) as f64);
    let root = scaled(sqrt_a, -19);
    assert_eq!(eph.a, root * root);
}

/// The times of a record: `week` is the BDT week of the message and `shift` the change of
/// the week of `toe` (by hand). `ttr` is in the week of the message.
fn assert_times(eph: &Ephemeris, week: i64, sow1: i64, toe_raw: i64, shift: i64) {
    let toes = (toe_raw * 8) as f64;
    assert_eq!(eph.ttr, gps_time(week, sow1 as f64));
    assert_eq!(eph.toe, gps_time(week + shift, toes));
    assert_eq!(eph.toc, gps_time(week + shift, toes));
    assert_eq!(i64::from(eph.week), week + shift);
}

/// The `iode`: `toc` in s divided by 720 as an integer, modulo 240, by hand.
fn iode(toc_raw: i64) -> i32 {
    (toc_raw * 8 / 720 % 240) as i32
}

/// Checks every field of a D1 record against the integers.
fn assert_d1(eph: &Ephemeris, raw: &D1Raw, prn: u8) {
    assert_eq!(eph.satellite, sat(prn));
    assert_common(
        eph,
        1,
        [raw.aodc, raw.svh, raw.urai, raw.week],
        [raw.tgd1, raw.tgd2],
        raw.toe,
        raw.sqrt_a,
    );
    assert_times(eph, raw.week, raw.sow1, raw.toe, 0);
    assert_eq!(eph.iode, iode(raw.toc));
    assert_eq!(eph.f2, scaled_by(raw.f2, C_P2_66_RCVRAW));
    assert_eq!(eph.f0, scaled(raw.f0, -33));
    assert_eq!(eph.f1, scaled(raw.f1, -50));
    assert_eq!(eph.deln, semicircles(raw.deln, -43));
    assert_eq!(eph.cuc, scaled(raw.cuc, -31));
    assert_eq!(eph.m0, semicircles(raw.m0, -31));
    assert_eq!(eph.e, scaled(raw.e, -33));
    assert_eq!(eph.cus, scaled(raw.cus, -31));
    assert_eq!(eph.crc, scaled(raw.crc, -6));
    assert_eq!(eph.crs, scaled(raw.crs, -6));
    assert_eq!(eph.i0, semicircles(raw.i0, -31));
    assert_eq!(eph.cic, scaled(raw.cic, -31));
    assert_eq!(eph.omgd, semicircles(raw.omgd, -43));
    assert_eq!(eph.cis, scaled(raw.cis, -31));
    assert_eq!(eph.idot, semicircles(raw.idot, -43));
    assert_eq!(eph.omg0, semicircles(raw.omg0, -31));
    assert_eq!(eph.omg, semicircles(raw.omg, -31));
}

/// Checks every field of a D2 record against the integers.
fn assert_d2(eph: &Ephemeris, raw: &D2Raw, prn: u8) {
    assert_eq!(eph.satellite, sat(prn));
    assert_common(
        eph,
        2,
        [raw.aodc, raw.svh, raw.urai, raw.week],
        [raw.tgd1, raw.tgd2],
        raw.toe,
        raw.sqrt_a,
    );
    assert_times(eph, raw.week, raw.sow1, raw.toe, 0);
    assert_eq!(eph.iode, iode(raw.toc));
    assert_eq!(eph.f0, scaled(raw.f0, -33));
    assert_eq!(eph.f1, scaled(raw.f1, -50));
    assert_eq!(eph.f2, scaled_by(raw.f2, C_P2_66_RCVRAW));
    assert_eq!(eph.deln, semicircles(raw.deln, -43));
    assert_eq!(eph.cuc, scaled(raw.cuc, -31));
    assert_eq!(eph.m0, semicircles(raw.m0, -31));
    assert_eq!(eph.cus, scaled(raw.cus, -31));
    // KB2 of `crate::navmsg::beidou`: `e` is unsigned although RTKLIB-EX reads the high
    // part signed.
    assert_eq!(eph.e, scaled(raw.e, -33));
    assert_eq!(eph.cic, scaled(raw.cic, -31));
    assert_eq!(eph.cis, scaled(raw.cis, -31));
    assert_eq!(eph.i0, semicircles(raw.i0, -31));
    assert_eq!(eph.crc, scaled(raw.crc, -6));
    assert_eq!(eph.crs, scaled(raw.crs, -6));
    assert_eq!(eph.omgd, semicircles(raw.omgd, -43));
    assert_eq!(eph.omg0, semicircles(raw.omg0, -31));
    assert_eq!(eph.omg, semicircles(raw.omg, -31));
    assert_eq!(eph.idot, semicircles(raw.idot, -43));
}

/// The design of the data: the integers of the record A and B of a field have the same
/// parts; in A every part is non-zero, in A and B the parts of equal width differ, and the
/// sign bit (signed) or the top bit (unsigned) is set in A and clear in B.
fn assert_design(a: &[Put], b: &[Put]) {
    assert_eq!(a.len(), b.len());
    for (a, b) in a.iter().zip(b) {
        assert_eq!(a.widths, b.widths);
        for put in [a, b] {
            let bits = put.raw as u64 & ((1_u64 << put.width) - 1);
            let mut shift = put.width;
            let mut seen = Vec::new();
            for width in &put.widths {
                shift -= width;
                let part = (bits >> shift) & ((1_u64 << width) - 1);
                if core::ptr::eq(put, a) {
                    assert_ne!(part, 0, "a zero part in A");
                }
                assert!(!seen.contains(&(*width, part)), "equal parts");
                seen.push((*width, part));
            }
        }
        let top = |put: &Put| (put.raw as u64 >> (put.width - 1)) & 1;
        assert_eq!((top(a), top(b)), (1, 0));
    }
}

/// The patterns cover the sign and the top bit, and every part of every split field
/// (the design of the data, see the top of the module).
#[test]
fn the_two_records_have_the_designed_integers() {
    assert_design(
        &d1_rows(&d1_raw(Variant::A)).log,
        &d1_rows(&d1_raw(Variant::B)).log,
    );
    assert_design(
        &d2_rows(&d2_raw(Variant::A)).log,
        &d2_rows(&d2_raw(Variant::B)).log,
    );
}

/// Every part of every field lies in the data bits of one word: the bits 0 to 25 of word 1
/// and the bits 0 to 21 of words 2 to 10 (the other bits of a word are parity bits that hold
/// junk), so a decoder that reads parity bits fails the value checks.
#[test]
fn no_part_covers_a_parity_bit() {
    // A decoder result with the parity bits flipped must stay the same.
    for variant in [Variant::A, Variant::B] {
        let rows = d1_rows(&d1_raw(variant));
        let mut flipped = Rows {
            bits: rows.bits,
            log: Vec::new(),
        };
        for row in flipped.bits.iter_mut() {
            for (index, bit) in row.iter_mut().enumerate() {
                let in_word = index % 30;
                let data_bits = if index < 30 { 26 } else { 22 };
                if in_word >= data_bits {
                    *bit = !*bit;
                }
            }
        }
        let mut a = BeidouNav::new();
        let mut b = BeidouNav::new();
        let first = ephemeris(push_d1(&mut a, 8, &rows));
        let second = ephemeris(push_d1(&mut b, 8, &flipped));
        assert_eq!(first, second);
        let rows = d2_rows(&d2_raw(variant));
        let mut flipped = Rows {
            bits: rows.bits,
            log: Vec::new(),
        };
        for row in flipped.bits.iter_mut() {
            for (index, bit) in row.iter_mut().enumerate() {
                let data_bits = if index < 30 { 26 } else { 22 };
                if index % 30 >= data_bits {
                    *bit = !*bit;
                }
            }
        }
        let first = ephemeris(push_d2(&mut BeidouNav::new(), 3, &rows));
        let second = ephemeris(push_d2(&mut BeidouNav::new(), 3, &flipped));
        assert_eq!(first, second);
    }
}

/// Every field of D1 equals the integer times the scale, for the record A (signs and top
/// bits set) and the record B (the complement), with `assert_eq!` (both sides multiply the
/// integer by the same value and then by pi, in the same order).
#[test]
fn d1_fields_are_integers_times_scale() {
    for variant in [Variant::A, Variant::B] {
        let raw = d1_raw(variant);
        let eph = ephemeris(push_d1(&mut BeidouNav::new(), 8, &d1_rows(&raw)));
        assert_d1(&eph, &raw, 8);
    }
}

/// Every field of D2, over the pages 1 and 3 to 10; the joins over two pages have other
/// values in each part. `e` has its top bit set in the record A: the value is unsigned
/// (KB2; RTKLIB-EX reads the high part signed).
#[test]
fn d2_fields_are_integers_times_scale() {
    for variant in [Variant::A, Variant::B] {
        let raw = d2_raw(variant);
        let eph = ephemeris(push_d2(&mut BeidouNav::new(), 3, &d2_rows(&raw)));
        assert_d2(&eph, &raw, 3);
    }
    // the unsigned `e` of the record A is above 0.25 (the top bit of 32 bits is `2^31`
    // times `2^-33`)
    let eph = ephemeris(push_d2(
        &mut BeidouNav::new(),
        3,
        &d2_rows(&d2_raw(Variant::A)),
    ));
    assert!(eph.e > 0.25);
}

/// The BeiDou week of D1 or D2 with the toe, the time of transmission and `toc` of the
/// case; `toe` and `toc` are the same raw number. The expected values are by hand.
fn d1_case(week: i64, sow1: i64, toe_raw: i64) -> D1Raw {
    D1Raw {
        week,
        sow1,
        toe: toe_raw,
        toc: toe_raw,
        ..d1_raw(Variant::A)
    }
}

fn d2_case(week: i64, sow1: i64, toe_raw: i64) -> D2Raw {
    D2Raw {
        week,
        sow1,
        toe: toe_raw,
        toc: toe_raw,
        ..d2_raw(Variant::A)
    }
}

/// The week of `toe` (KB1 of `crate::navmsg::beidou`) and the times, for D1 and D2. The
/// week of the message is 40 (BDT). `ttr` is made from the week of the message before the
/// change, `toe` and `toc` from the new week.
///
/// Known difference KB1 of the module documentation of `beidou`: the second and the third
/// case differ from RTKLIB-EX; their expected values follow the rule of rtklib2. The
/// other cases are equal in both.
///
/// - `toes` 4000 s, `sow1` 5000 s: a little before: no change.
/// - `toes` 0, `sow1` 604000: `toes - sow1` is -604000, below -302400: the toe is 800 s
///   after the transmission, in the next week: week + 1 for `toe`, `toc` and `week`
///   (RTKLIB-EX gives week - 1, KB1).
/// - `toes` 604000 (raw 75500), `sow1` 100: `toes - sow1` above 302400: week - 1
///   (RTKLIB-EX gives week + 1, KB1).
/// - `toes` 306400 (raw 38300), `sow1` 4000: exactly +302400: no change.
/// - `toes` 4000 (raw 500), `sow1` 306400: exactly -302400: no change.
///
/// The expected times are `Time::from_gps_week(w + 1356, s + 14)` (the BDT origin is 1356
/// weeks after the GPS origin and BDT is 14 s behind GPS time).
#[test]
fn the_week_of_toe_follows_the_time() {
    const WEEK: i64 = 40;
    for (sow1, toe_raw, shift) in [
        (5000, 500, 0),
        (604_000, 0, 1),
        (100, 75_500, -1),
        (4000, 38_300, 0),
        (306_400, 500, 0),
    ] {
        let raw = d1_case(WEEK, sow1, toe_raw);
        let eph = ephemeris(push_d1(&mut BeidouNav::new(), 8, &d1_rows(&raw)));
        assert_times(&eph, WEEK, sow1, toe_raw, shift);
        assert_eq!(eph.toes, (toe_raw * 8) as f64);
        let raw = d2_case(WEEK, sow1, toe_raw);
        let eph = ephemeris(push_d2(&mut BeidouNav::new(), 3, &d2_rows(&raw)));
        assert_times(&eph, WEEK, sow1, toe_raw, shift);
    }
}

/// `iode` by hand (`toc` in s divided by 720 as an integer, modulo 240): `toc` 0 gives 0;
/// `toc` 7200 s (raw 900) gives 7200 / 720 = 10; `toc` 172800 s (raw 21600) gives 240 %
/// 240 = 0; the largest `toc` of 17 bits, raw 131071, is 1048568 s: 1048568 / 720 = 1456
/// (1456 * 720 = 1048320, the rest is 248), and 1456 % 240 = 1456 - 6 * 240 = 16.
#[test]
fn iode_is_the_toc_over_720_modulo_240() {
    for (toe_raw, expected) in [(0, 0), (900, 10), (21_600, 0), (131_071, 16)] {
        // `sow1` 1000000 is in the range of a 20-bit field and within half a week of the
        // largest toe, so the week stays.
        let sow1 = if toe_raw == 131_071 { 1_000_000 } else { 5000 };
        let raw = d1_case(40, sow1, toe_raw);
        let eph = ephemeris(push_d1(&mut BeidouNav::new(), 8, &d1_rows(&raw)));
        assert_eq!(eph.iode, expected);
        let raw = d2_case(40, sow1, toe_raw);
        let eph = ephemeris(push_d2(&mut BeidouNav::new(), 3, &d2_rows(&raw)));
        assert_eq!(eph.iode, expected);
    }
}

/// The buffer of the rows of the record A as the decoder keeps it, for the checks of the
/// decode functions.
fn buffer_of(rows: &Rows, count: usize) -> Buffer {
    let mut buffer = [0_u8; BUFFER_BYTES];
    for row in 0..count {
        let words = rows.words(row);
        let mut bits = [0_u8; ROW_BYTES];
        for (n, word) in words.iter().enumerate() {
            set_bitu(&mut bits, 30 * n, 30, *word).unwrap();
        }
        buffer[row * ROW_BYTES..(row + 1) * ROW_BYTES].copy_from_slice(&bits);
    }
    buffer
}

/// D1: each wrong subframe number, a time of week that is not 6 s after the
/// one before (twice), and `toc` that is not `toe` give `None` from the decoder; the good
/// rows give the record. Rows that came through `push` always have the number of their
/// subframe, so the decoder is called with a changed row.
#[test]
fn d1_checks_give_none() {
    let raw = d1_raw(Variant::A);
    let good = d1_rows(&raw);
    assert!(decode_d1(&buffer_of(&good, 3), sat(8)).is_some());
    for row in 0..3 {
        let mut rows = d1_rows(&raw);
        rows.put_fixed(&[(row, 15, 3)], 5);
        assert!(
            decode_d1(&buffer_of(&rows, 3), sat(8)).is_none(),
            "frn {row}"
        );
    }
    for (row, step) in [(1, 5), (1, 7), (2, 11), (2, 13)] {
        let mut rows = d1_rows(&raw);
        rows.put_fixed(&sow(row), raw.sow1 + step);
        assert!(
            decode_d1(&buffer_of(&rows, 3), sat(8)).is_none(),
            "sow {row} {step}"
        );
    }
    // sow3 is 6 s after sow2 but sow2 is not 6 s after sow1
    let mut rows = d1_rows(&raw);
    rows.put_fixed(&sow(1), raw.sow1 + 7);
    rows.put_fixed(&sow(2), raw.sow1 + 13);
    assert!(decode_d1(&buffer_of(&rows, 3), sat(8)).is_none());
    // toc is not toe: one count of 8 s
    let other = D1Raw {
        toc: raw.toe + 1,
        ..raw.clone()
    };
    assert!(decode_d1(&buffer_of(&d1_rows(&other), 3), sat(8)).is_none());
    // through push: a missing row has the number 0
    let mut decoder = BeidouNav::new();
    assert!(push(&mut decoder, 8, &good.words(2)).is_none());
    assert!(push(&mut decoder, 8, &good.words(0)).is_none());
    assert!(push(&mut decoder, 8, &good.words(2)).is_none());
    assert!(push(&mut decoder, 8, &good.words(1)).is_none());
    assert_d1(&ephemeris(push(&mut decoder, 8, &good.words(2))), &raw, 8);
}

/// D2: each wrong page number in a row, each break of the chain of the times of
/// week (the +6 and each +3) and `toc` that is not `toe` give `None`.
#[test]
fn d2_checks_give_none() {
    let raw = d2_raw(Variant::A);
    assert!(decode_d2(&buffer_of(&d2_rows(&raw), 10), sat(3)).is_some());
    for row in [0, 2, 3, 4, 5, 6, 7, 8, 9] {
        let mut rows = d2_rows(&raw);
        rows.put_fixed(&[(row, 42, 4)], 11);
        assert!(
            decode_d2(&buffer_of(&rows, 10), sat(3)).is_none(),
            "pgn {row}"
        );
        // the page number of another row
        let mut rows = d2_rows(&raw);
        rows.put_fixed(&[(row, 42, 4)], if row == 9 { 3 } else { 10 });
        assert!(
            decode_d2(&buffer_of(&rows, 10), sat(3)).is_none(),
            "pgn {row}"
        );
    }
    for (row, step) in [
        (2, 6),
        (3, 9),
        (4, 12),
        (5, 15),
        (6, 18),
        (7, 21),
        (8, 24),
        (9, 27),
    ] {
        for wrong in [step - 1, step + 1] {
            let mut rows = d2_rows(&raw);
            rows.put_fixed(&sow(row), raw.sow1 + wrong);
            assert!(
                decode_d2(&buffer_of(&rows, 10), sat(3)).is_none(),
                "sow {row} {wrong}"
            );
        }
    }
    let other = D2Raw {
        toc: raw.toe - 1,
        ..raw.clone()
    };
    assert!(decode_d2(&buffer_of(&d2_rows(&other), 10), sat(3)).is_none());
    // the page 2 is not read: its time of week and page content are junk, the record is
    // the same as with another junk row
    let mut rows = d2_rows(&raw);
    rows.put_fixed(&sow(1), 3);
    rows.put_fixed(&[(1, 100, 10)], 5);
    assert_d2(&decode_d2(&buffer_of(&rows, 10), sat(3)).unwrap(), &raw, 3);
    // through push: a page that came late and a missing page give None, then the record
    let rows = d2_rows(&raw);
    let mut decoder = BeidouNav::new();
    for row in [9, 0, 2, 3, 4, 5, 6, 7, 9] {
        assert!(push(&mut decoder, 3, &rows.words(row)).is_none());
    }
    assert!(push(&mut decoder, 3, &rows.words(8)).is_none());
    assert_d2(&ephemeris(push(&mut decoder, 3, &rows.words(9))), &raw, 3);
}

/// The words of a row with another subframe number or page number: the content of the
/// record B, so a decoder that stored the frame would change the record.
fn polluter_d1(number: i64) -> [u32; 10] {
    let mut rows = d1_rows(&d1_raw(Variant::B));
    rows.put_fixed(&[(1, 15, 3)], number);
    rows.words(1)
}

/// D1: subframes 1 to 3 give one event, at subframe 3 only; subframe 3 before
/// 1 and 2 gives `None` until the next subframe 3; ids 4 and 5 give `None` and change no
/// row; ids 0, 6 and 7 give `None` and change no row (the frames hold the content of the
/// record B in the place of subframe 2, so a stored frame would show).
///
/// Known difference KB4 of the module documentation of `beidou`: RTKLIB-EX returns an
/// error for a subframe id outside 1 to 5; the expected values follow the rule of
/// rtklib2: `None`. RTKLIB-EX stores the D1 subframes 4 and 5 (known difference KB3 of the
/// same documentation) in rows that the record does not read, so the asserts for the ids 4
/// and 5 are the same in both.
#[test]
fn d1_buffer_and_trigger() {
    let raw = d1_raw(Variant::A);
    let rows = d1_rows(&raw);
    let mut decoder = BeidouNav::new();
    assert_d1(&ephemeris(push_d1(&mut decoder, 8, &rows)), &raw, 8);

    // the subframe 3 first, then 1 and 2: nothing until the next subframe 3
    let mut decoder = BeidouNav::new();
    assert!(push(&mut decoder, 8, &rows.words(2)).is_none());
    assert!(push(&mut decoder, 8, &rows.words(0)).is_none());
    assert!(push(&mut decoder, 8, &rows.words(1)).is_none());
    assert_d1(&ephemeris(push(&mut decoder, 8, &rows.words(2))), &raw, 8);

    for number in [0, 4, 5, 6, 7] {
        let mut decoder = BeidouNav::new();
        assert!(push(&mut decoder, 8, &rows.words(0)).is_none());
        assert!(push(&mut decoder, 8, &rows.words(1)).is_none());
        assert!(
            push(&mut decoder, 8, &polluter_d1(number)).is_none(),
            "id {number}"
        );
        assert_d1(&ephemeris(push(&mut decoder, 8, &rows.words(2))), &raw, 8);
    }
    // a frame with the number 1 or 2 and the content of B does replace the row
    let mut decoder = BeidouNav::new();
    let other = d1_raw(Variant::B);
    let other_rows = d1_rows(&other);
    assert!(push(&mut decoder, 8, &rows.words(0)).is_none());
    assert!(push(&mut decoder, 8, &other_rows.words(1)).is_none());
    assert!(push(&mut decoder, 8, &rows.words(2)).is_none());
}

/// The page of the record B with another page number, for the tests of the page numbers.
fn polluter_d2(number: i64) -> [u32; 10] {
    let mut rows = d2_rows(&d2_raw(Variant::B));
    rows.put_fixed(&[(2, 42, 4)], number);
    rows.words(2)
}

/// D2: pages 1 and 3 to 9 give `None`, page 10 the event; page numbers 0
/// and 11 to 15 give `None` and change no row (the frames hold the page 3 of the record
/// B); a subframe 5 with the page 102 gives `None`, and the state of the next PRN is
/// unchanged (RTKLIB-EX writes it into the row of the next satellite number: KB3 of
/// `crate::navmsg::beidou`).
#[test]
fn d2_buffer_and_trigger() {
    let raw = d2_raw(Variant::A);
    let rows = d2_rows(&raw);
    assert_d2(
        &ephemeris(push_d2(&mut BeidouNav::new(), 3, &rows)),
        &raw,
        3,
    );

    for number in [0, 11, 12, 13, 14, 15] {
        let mut decoder = BeidouNav::new();
        for row in [0, 1, 2, 3, 4, 5] {
            assert!(push(&mut decoder, 3, &rows.words(row)).is_none());
        }
        assert!(
            push(&mut decoder, 3, &polluter_d2(number)).is_none(),
            "page {number}"
        );
        for row in [6, 7, 8] {
            assert!(push(&mut decoder, 3, &rows.words(row)).is_none());
        }
        assert_d2(&ephemeris(push(&mut decoder, 3, &rows.words(9))), &raw, 3);
    }

    // The subframe 5 page 102 of the PRN 3: subframe id 5 (3 bits at bit 15), page number
    // 102 (7 bits at bit 43), the other bits junk. The PRN 4 is the next satellite.
    let mut utc = d2_rows(&d2_raw(Variant::B));
    utc.put_fixed(&[(0, 15, 3)], 5);
    utc.put_fixed(&[(0, 43, 7)], 102);
    let mut decoder = BeidouNav::new();
    for row in 0..9 {
        assert!(push(&mut decoder, 4, &rows.words(row)).is_none());
    }
    assert!(push(&mut decoder, 3, &utc.words(0)).is_none());
    assert_d2(&ephemeris(push(&mut decoder, 4, &rows.words(9))), &raw, 4);
    // the PRN 3 got no record from it either
    assert!(push(&mut decoder, 3, &utc.words(0)).is_none());
}

/// Existing D1/D2 builders supply source-defined rows. No RF occurrence claim.
///
/// Source: the RTKLIB-EX source (read) with the receiver option `-EPHALL` for the flag; the
/// switch of the flag at run time is the documented behaviour of this crate. Known
/// difference KB4 of the module documentation of `beidou`: RTKLIB-EX returns an error for
/// the subframe id 0; the expected empty event list follows the rule of rtklib2.
#[test]
fn all_ephemerides_beidou() {
    use crate::raw::RawEvent;
    use crate::ubx::decoder::UbxDecoder;
    use crate::ubx::sfrbx::{Sfrbx, tests::payload};
    use crate::ubx::{Frame, Message};

    let send = |decoder: &mut UbxDecoder, prn, words: &[u32; 10]| {
        let frame = Frame::new(Sfrbx::CLASS, Sfrbx::ID, payload(3, prn, words)).unwrap();
        let mut events = Vec::new();
        decoder.push_frame(&frame, &mut events);
        events
    };
    for geo in [false, true] {
        let (prn, count) = if geo { (3, 10) } else { (8, 3) };
        let (rows, changed, newer, mut bad, f0, sow1) = if geo {
            let raw = d2_raw(Variant::A);
            let changed = D2Raw {
                f0: raw.f0 + 1,
                ..raw.clone()
            };
            let newer = D2Raw {
                toe: raw.toe + 1,
                toc: raw.toc + 1,
                ..changed.clone()
            };
            (
                d2_rows(&raw),
                d2_rows(&changed),
                d2_rows(&newer),
                d2_rows(&raw),
                changed.f0,
                raw.sow1,
            )
        } else {
            let raw = d1_raw(Variant::A);
            let changed = D1Raw {
                f0: raw.f0 + 1,
                ..raw.clone()
            };
            let newer = D1Raw {
                toe: raw.toe + 1,
                toc: raw.toc + 1,
                ..changed.clone()
            };
            (
                d1_rows(&raw),
                d1_rows(&changed),
                d1_rows(&newer),
                d1_rows(&raw),
                changed.f0,
                raw.sow1,
            )
        };
        let mut direct = BeidouNav::new();
        for row in 0..count - 1 {
            assert!(direct.push(sat(prn), &rows.words(row)).is_none());
        }
        assert!(direct.push(sat(prn), &rows.words(count - 1)).is_some());
        assert!(direct.push(sat(prn), &rows.words(count - 1)).is_none());
        for row in 0..count {
            assert!(direct.push(sat(prn), &changed.words(row)).is_none());
        }
        let mut decoder = UbxDecoder::new();
        decoder.set_time(gps_time(40, 5000.0));
        for row in 0..count - 1 {
            assert!(send(&mut decoder, prn, &rows.words(row)).is_empty());
        }
        let first = send(&mut decoder, prn, &rows.words(count - 1));
        assert_eq!(first.len(), 1);
        assert!(send(&mut decoder, prn, &rows.words(count - 1)).is_empty());
        decoder.set_all_ephemerides(true);
        for _ in 0..2 {
            assert_eq!(send(&mut decoder, prn, &rows.words(count - 1)), first);
        }
        for row in 0..count - 1 {
            assert!(send(&mut decoder, prn, &changed.words(row)).is_empty());
            assert!(
                direct
                    .push_with_all_ephemerides(sat(prn), &changed.words(row), true)
                    .is_none()
            );
        }
        let changed_event = send(&mut decoder, prn, &changed.words(count - 1));
        let [RawEvent::Navigation(NavEvent::Ephemeris(eph))] = changed_event.as_slice() else {
            panic!("equal toe with changed clock must emit");
        };
        assert_eq!(eph.f0, scaled(f0, -33));
        assert_ne!(changed_event, first);
        assert!(
            direct
                .push_with_all_ephemerides(sat(prn), &changed.words(count - 1), true)
                .is_some()
        );
        assert_eq!(
            direct.satellites[&prn].last.as_ref().unwrap().f0,
            scaled(f0, -33)
        );
        decoder.set_all_ephemerides(false);
        assert!(send(&mut decoder, prn, &changed.words(count - 1)).is_empty());

        decoder.set_all_ephemerides(true);
        for row in 0..count - 1 {
            assert!(send(&mut decoder, prn, &newer.words(row)).is_empty());
        }
        assert_eq!(send(&mut decoder, prn, &newer.words(count - 1)).len(), 1);
        decoder.set_all_ephemerides(false);
        assert!(send(&mut decoder, prn, &newer.words(count - 1)).is_empty());
        for row in 0..count - 1 {
            assert!(send(&mut decoder, prn, &rows.words(row)).is_empty());
            assert!(send(&mut decoder, prn + 1, &rows.words(row)).is_empty());
        }
        assert_eq!(send(&mut decoder, prn, &rows.words(count - 1)), first);
        assert_eq!(send(&mut decoder, prn + 1, &rows.words(count - 1)).len(), 1);

        decoder.set_all_ephemerides(true);
        bad.put_fixed(&sow(if geo { 2 } else { 1 }), sow1 + 7);
        for row in 0..count {
            assert!(send(&mut decoder, prn, &bad.words(row)).is_empty());
        }
        bad.put_fixed(&[(count - 1, 15, 3)], 0);
        assert!(send(&mut decoder, prn, &bad.words(count - 1)).is_empty());
        if geo {
            bad.put_fixed(&[(count - 1, 15, 3)], 1);
            for page in [0, 11] {
                bad.put_fixed(&[(count - 1, 42, 4)], page);
                assert!(send(&mut decoder, prn, &bad.words(count - 1)).is_empty());
            }
        }
    }
}

/// The same frames again give `None`; a new `toe` (and `toc`) gives an
/// event; a new `f0` with the same `toe` gives `None` (the rule of GPS uses more
/// values and would give an event). Two satellites keep their own buffer and last
/// record. A satellite of another system gives `None`.
#[test]
fn a_new_record_needs_a_new_toe() {
    let raw = d1_raw(Variant::A);
    let rows = d1_rows(&raw);
    let mut decoder = BeidouNav::new();
    assert_d1(&ephemeris(push_d1(&mut decoder, 8, &rows)), &raw, 8);
    assert!(push_d1(&mut decoder, 8, &rows).is_none());

    let newer = D1Raw {
        toe: raw.toe + 1,
        toc: raw.toc + 1,
        ..raw.clone()
    };
    assert_d1(
        &ephemeris(push_d1(&mut decoder, 8, &d1_rows(&newer))),
        &newer,
        8,
    );
    // the record A again has another toe than the last one: it is new
    assert_d1(&ephemeris(push_d1(&mut decoder, 8, &rows)), &raw, 8);

    // a new f0 with the same toe
    let changed = D1Raw {
        f0: raw.f0 + 1,
        ..raw.clone()
    };
    assert!(push_d1(&mut decoder, 8, &d1_rows(&changed)).is_none());

    // the same for D2
    let raw = d2_raw(Variant::A);
    let mut decoder = BeidouNav::new();
    assert_d2(
        &ephemeris(push_d2(&mut decoder, 3, &d2_rows(&raw))),
        &raw,
        3,
    );
    assert!(push_d2(&mut decoder, 3, &d2_rows(&raw)).is_none());
    let newer = D2Raw {
        toe: raw.toe + 1,
        toc: raw.toc + 1,
        ..raw.clone()
    };
    assert_d2(
        &ephemeris(push_d2(&mut decoder, 3, &d2_rows(&newer))),
        &newer,
        3,
    );
    let changed = D2Raw {
        f0: raw.f0 + 1,
        ..newer.clone()
    };
    assert!(push_d2(&mut decoder, 3, &d2_rows(&changed)).is_none());
}

/// Two satellites with the same record keep their own buffer and last record: the frames
/// are pushed in turn, and each satellite gives its event once.
#[test]
fn satellites_keep_their_own_state() {
    let raw = d1_raw(Variant::A);
    let rows = d1_rows(&raw);
    let mut decoder = BeidouNav::new();
    for row in [0, 1] {
        for prn in [8, 9] {
            assert!(push(&mut decoder, prn, &rows.words(row)).is_none());
        }
    }
    for prn in [8, 9] {
        assert_d1(
            &ephemeris(push(&mut decoder, prn, &rows.words(2))),
            &raw,
            prn,
        );
    }
    for prn in [8, 9] {
        assert!(push(&mut decoder, prn, &rows.words(2)).is_none());
    }
    // a satellite of another system gives None
    for system in [System::Gps, System::Galileo, System::Qzss] {
        let other = Satellite::new(system, if system == System::Qzss { 193 } else { 8 }).unwrap();
        for row in 0..3 {
            assert!(decoder.push(other, &rows.words(row)).is_none());
        }
    }
}

/// The PRN 5 with D2 pages gives the event and with D1 subframes `None`; the
/// PRN 6 with D1 subframes gives the event and with D2 pages `None`.
#[test]
fn the_prn_chooses_d1_or_d2() {
    let d1 = d1_raw(Variant::A);
    let d1_rows = d1_rows(&d1);
    let d2 = d2_raw(Variant::A);
    let d2_rows = d2_rows(&d2);
    assert_d2(
        &ephemeris(push_d2(&mut BeidouNav::new(), 5, &d2_rows)),
        &d2,
        5,
    );
    assert_d1(
        &ephemeris(push_d1(&mut BeidouNav::new(), 6, &d1_rows)),
        &d1,
        6,
    );
    let mut decoder = BeidouNav::new();
    for row in 0..3 {
        assert!(push(&mut decoder, 5, &d1_rows.words(row)).is_none());
    }
    let mut decoder = BeidouNav::new();
    for row in 0..10 {
        assert!(push(&mut decoder, 6, &d2_rows.words(row)).is_none());
    }
}

/// The integers of the eight D1 ionosphere values: alpha 0 to 3 and beta 0 to 3, each
/// with its sign bit set and a distinct value.
const ION_ALPHA_RAW: [i64; 4] = [-100, -55, -7, -127];
const ION_BETA_RAW: [i64; 4] = [-128, -90, -33, -21];

/// The subframe 1 row with the ionosphere fields written at their positions; `beta 0` and
/// `beta 3` are split.
fn d1_rows_with_ion() -> Rows {
    let mut rows = d1_rows(&d1_raw(Variant::A));
    for (pos, raw) in [126, 134, 150, 158].into_iter().zip(ION_ALPHA_RAW) {
        rows.put_fixed(&[(0, pos, 8)], raw);
    }
    rows.put_fixed(&[(0, 166, 6), (0, 180, 2)], ION_BETA_RAW[0]);
    rows.put_fixed(&[(0, 182, 8)], ION_BETA_RAW[1]);
    rows.put_fixed(&[(0, 190, 8)], ION_BETA_RAW[2]);
    rows.put_fixed(&[(0, 198, 4), (0, 210, 4)], ION_BETA_RAW[3]);
    rows
}

/// The words of a D1 subframe 5 with the page number `page` (bit 43, 7 bits).
fn d1_subframe5(page: i64) -> [u32; 10] {
    let mut rows = Rows::new();
    rows.put_fixed(&[(4, 15, 3)], 5);
    rows.put_fixed(&[(4, 43, 7)], page);
    rows.words(4)
}

/// A D1 subframe 5 with the page 10 gives the eight values of the stored subframe 1. The
/// expected values are the integers times the scales (`2^-30`, `2^-27`, `2^-24`, `2^-24`,
/// `2^11`, `2^14`, `2^16`, `2^16`). Other pages, subframe 4, a missing subframe 1 and a
/// GEO satellite give `None`.
///
/// Every asserted value is the same in RTKLIB-EX; it also stores the D1 subframes 4 and 5
/// and gives the UTC values (known difference KB3 of the module documentation of `beidou`),
/// which this test does not check.
#[test]
fn d1_subframe5_page_10_gives_the_ionosphere() {
    let rows = d1_rows_with_ion();
    let mut decoder = BeidouNav::new();
    assert!(push(&mut decoder, 8, &rows.words(0)).is_none());
    let event = push(&mut decoder, 8, &d1_subframe5(10));
    let Some(NavEvent::BeiDouKlobuchar(k)) = event else {
        panic!("expected BeiDouKlobuchar, got {event:?}");
    };
    let alpha_scale = [c_scale(-30), c_scale(-27), c_scale(-24), c_scale(-24)];
    let beta_scale = [c_scale(11), c_scale(14), c_scale(16), c_scale(16)];
    for n in 0..4 {
        assert_eq!(
            k.alpha[n],
            ION_ALPHA_RAW[n] as f64 * alpha_scale[n],
            "alpha {n}"
        );
        assert_eq!(
            k.beta[n],
            ION_BETA_RAW[n] as f64 * beta_scale[n],
            "beta {n}"
        );
    }
    // The same subframe 5 again gives the same values.
    assert!(matches!(
        push(&mut decoder, 8, &d1_subframe5(10)),
        Some(NavEvent::BeiDouKlobuchar(_))
    ));
    // Another page number gives nothing.
    for page in [0, 9, 11, 102] {
        assert!(
            push(&mut decoder, 8, &d1_subframe5(page)).is_none(),
            "page {page}"
        );
    }
    // Subframe 4 gives nothing.
    let mut four = Rows::new();
    four.put_fixed(&[(3, 15, 3)], 4);
    four.put_fixed(&[(3, 43, 7)], 10);
    assert!(push(&mut decoder, 8, &four.words(3)).is_none());
    // No stored subframe 1: nothing is given. A decoder with no state for the satellite,
    // and one with only a subframe 2 stored (row 0 has the id 0, so the guard of the id
    // decides).
    assert!(push(&mut BeidouNav::new(), 8, &d1_subframe5(10)).is_none());
    let mut only_two = BeidouNav::new();
    assert!(push(&mut only_two, 8, &rows.words(1)).is_none());
    assert!(push(&mut only_two, 8, &d1_subframe5(10)).is_none());
    // A GEO satellite: only page 102 of D2 is read, and it gives no ionosphere.
    let mut geo = BeidouNav::new();
    assert!(push(&mut geo, 3, &rows.words(0)).is_none());
    assert!(push(&mut geo, 3, &d1_subframe5(10)).is_none());
}

/// The GEO rule: PRN 5 or below, or PRN 59 or above; the complement (PRN 6 to 58) is the
/// D1 rule.
#[test]
fn beidou_geo_rule_by_prn() {
    // PRNs 5 and 59 yes, 6 and 58 no. The decoder cannot reach PRN 59 (the BeiDou PRN
    // range of the library stops at 50), so the rule is tested alone.
    assert!(is_geo(5));
    assert!(is_geo(59));
    assert!(is_geo(63));
    assert!(!is_geo(6));
    assert!(!is_geo(58));
    assert!(is_geo(1));
    assert!(is_geo(0));
}
