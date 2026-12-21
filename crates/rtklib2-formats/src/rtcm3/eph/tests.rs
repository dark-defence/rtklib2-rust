//! Test frames are made by a bit writer of the tests. Expected values are written by
//! hand from the field scales of the module documentation, and the rules follow the
//! RTKLIB-EX source (read), unless a test names another source.

use super::super::decoder::REASON_NO_TIME;
use super::super::frame::{NUMBER_BITS, REASON_LENGTH};
use super::super::options::Rtcm3Options;
use super::*;
use crate::navmsg::bits::set_bitu;
use crate::navmsg::bits::test_support::{C_P2_66_RTCM3, scaled, scaled_by, semicircles};

/// The time of the decoder of the tests: GPS week 2000, time of week 100000 s.
fn decoder_time() -> Time {
    Time::from_gps_week(2000, 100_000.0).unwrap()
}

/// A decoder with the time of the tests.
fn decoder() -> Rtcm3Decoder {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(decoder_time());
    decoder
}

/// A frame of message `number` whose fields `(width, value)` follow the number. A value
/// is cut to its width (two's complement for a negative one). The payload holds
/// `body_bits` bits after the number, so a field list that is shorter is padded with 0.
fn frame(number: u16, fields: &[(usize, i64)], body_bits: usize) -> Rtcm3Frame {
    let mut payload = vec![0_u8; (NUMBER_BITS + body_bits).div_ceil(8)];
    set_bitu(&mut payload, 0, NUMBER_BITS, u32::from(number)).unwrap();
    let mut pos = NUMBER_BITS;
    for &(width, value) in fields {
        let mask = (1_i64 << width) - 1;
        set_bitu(&mut payload, pos, width, (value & mask) as u32).unwrap();
        pos += width;
    }
    Rtcm3Frame::from_payload(&payload).unwrap()
}

/// The ephemeris of an output that must be one.
fn kepler(output: Result<Rtcm3Output, Error>) -> Ephemeris {
    match output {
        Ok(Rtcm3Output::Navigation(NavEvent::Ephemeris(eph))) => eph,
        other => panic!("expected an ephemeris, got {other:?}"),
    }
}

/// The fields of a 1019 message with the widths and the values of the tests; `iode` and
/// `prn` are the arguments.
fn fields_1019(prn: i64, iode: i64) -> Vec<(usize, i64)> {
    vec![
        (6, prn),
        (10, 976),
        (4, 3),
        (2, 1),
        (14, -1234),
        (8, iode),
        (16, 6251),
        (8, -5),
        (16, -300),
        (22, -100_000),
        (10, 333),
        (16, -2000),
        (16, 1500),
        (32, -123_456_789),
        (16, 700),
        (32, 2_271_560_481),
        (16, -800),
        (32, 2_684_354_560),
        (16, 6250),
        (16, -900),
        (32, 987_654_321),
        (16, 1100),
        (32, 1_000_000_000),
        (16, -3000),
        (32, -2_000_000_000),
        (24, -4000),
        (8, -13),
        (6, 9),
        (1, 1),
        (1, 1),
    ]
}

/// 1019: every field at its bit position, scale and rule. The week 976 of the message is
/// week 2000 with the time of the decoder. `week`, `toe` and `toc` follow the known
/// difference KD-RE1 of the module documentation of `crate::rtcm3::eph`: the week is
/// completed from the time of the decoder, where RTKLIB-EX takes the clock of the
/// computer; with a computer clock from 2018-04-29 to 2037-12-12 RTKLIB-EX gives the
/// same values. The other expected values are the raw integers times the scale constants
/// of RTKLIB-EX (source, read).
#[test]
fn decodes_1019_with_the_c_scales() {
    let mut decoder = decoder();
    let eph = kepler(decoder.decode_frame(&frame(1019, &fields_1019(5, 77), BODY_1019_BITS)));
    let toe = Time::from_gps_week(2000, 100_000.0).unwrap();
    let toc = Time::from_gps_week(2000, 100_016.0).unwrap();
    let expected = Ephemeris {
        iode: 77,
        iodc: 333,
        sva: 3,
        svh: 9,
        week: 2000,
        code: 1,
        flag: 1,
        a: 5120.0 * 5120.0,
        e: scaled(2_271_560_481, -33),
        i0: semicircles(1_000_000_000, -31),
        omg0: semicircles(987_654_321, -31),
        omg: semicircles(-2_000_000_000, -31),
        m0: semicircles(-123_456_789, -31),
        deln: semicircles(1500, -43),
        omgd: semicircles(-4000, -43),
        idot: semicircles(-1234, -43),
        crc: scaled(-3000, -5),
        crs: scaled(-2000, -5),
        cuc: scaled(700, -29),
        cus: scaled(-800, -29),
        cic: scaled(-900, -29),
        cis: scaled(1100, -29),
        toes: 100_000.0,
        fit: 6.0,
        f0: scaled(-100_000, -31),
        f1: scaled(-300, -43),
        f2: scaled(-5, -55),
        ..blank(
            satellite(System::Gps, 5, 1019).unwrap(),
            [toe, toc, decoder_time()],
            GroupDelay::Tgd(scaled(-13, -31)),
        )
    };
    assert_eq!(eph, expected);
}

/// A record with the IODE of the stored one is not new; a new IODE is.
#[test]
fn unchanged_1019_gives_no_data() {
    let mut decoder = decoder();
    let first = frame(1019, &fields_1019(5, 77), BODY_1019_BITS);
    kepler(decoder.decode_frame(&first));
    assert!(matches!(
        decoder.decode_frame(&first),
        Ok(Rtcm3Output::NoData)
    ));
    // another satellite with the same IODE is new
    kepler(decoder.decode_frame(&frame(1019, &fields_1019(6, 77), BODY_1019_BITS)));
    let eph = kepler(decoder.decode_frame(&frame(1019, &fields_1019(5, 78), BODY_1019_BITS)));
    assert_eq!(eph.iode, 78);
}

/// The table starts with the IODE and IODC -1, so a first record with the IODE 0 is new;
/// the same frame again gives no data.
#[test]
fn first_record_with_iode_zero_is_new() {
    let mut decoder = decoder();
    let mut fnav = fields_galileo(7, 0);
    fnav.extend([(2, 0), (1, 0), (7, 0)]);
    let mut inav = fields_galileo(7, 0);
    inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
    let frames = [
        frame(1019, &fields_1019(5, 0), BODY_1019_BITS),
        frame(1044, &fields_1044(1, 0, 0), BODY_1044_BITS),
        frame(1045, &fnav, BODY_1045_BITS),
        frame(1046, &inav, BODY_1046_BITS),
    ];
    for first in &frames {
        assert_eq!(kepler(decoder.decode_frame(first)).iode, 0);
        assert!(matches!(
            decoder.decode_frame(first),
            Ok(Rtcm3Output::NoData)
        ));
    }
}

/// A PRN of 40 or more is an SBAS satellite with the PRN plus 80; a GPS PRN above 32 and
/// below 40 does not exist.
#[test]
fn prn_of_1019_picks_the_system() {
    let mut decoder = decoder();
    let sbas = kepler(decoder.decode_frame(&frame(1019, &fields_1019(40, 1), BODY_1019_BITS)));
    assert_eq!(sbas.satellite, satellite(System::Sbas, 120, 1019).unwrap());
    let bad = decoder.decode_frame(&frame(1019, &fields_1019(33, 1), BODY_1019_BITS));
    assert!(matches!(
        bad,
        Err(Error::Rtcm3 {
            number: 1019,
            reason: REASON_SATELLITE
        })
    ));
}

/// A frame with fewer than 476 bits after the number is a length error. Known difference
/// KD-RC5 of the documentation of `Rtcm3Decoder`: a decoder with no time gives an error,
/// where RTKLIB-EX takes the clock of the computer. Expected values follow rtklib2's
/// rule.
#[test]
fn short_frame_and_missing_time_are_errors() {
    let mut decoder = decoder();
    let full = frame(1019, &fields_1019(5, 77), BODY_1019_BITS);
    let payload = full.payload();
    let short = Rtcm3Frame::from_payload(&payload[..payload.len() - 1]).unwrap();
    assert!(matches!(
        decoder.decode_frame(&short),
        Err(Error::Rtcm3 {
            reason: REASON_LENGTH,
            ..
        })
    ));
    assert!(matches!(
        Rtcm3Decoder::new().decode_frame(&full),
        Err(Error::Rtcm3 {
            reason: REASON_NO_TIME,
            ..
        })
    ));
}

/// Known difference KD-RE1 of the module documentation of `crate::rtcm3::eph`: the week
/// of 1019 is completed from the time of the decoder, not from the clock of the
/// computer. The week moves by one when `toe` is more than half a week from the time:
/// the time of the decoder is just after the week start, `toe` is at the end of the week
/// before it. With a computer clock from 2018-04-29 to 2037-12-12 RTKLIB-EX gives the
/// same values.
#[test]
fn week_of_1019_follows_the_time() {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_gps_week(2000, 1000.0).unwrap());
    let mut fields = fields_1019(5, 77);
    // toes raw 37000 * 16 = 592000 s
    fields[18].1 = 37_000;
    let eph = kepler(decoder.decode_frame(&frame(1019, &fields, BODY_1019_BITS)));
    assert_eq!(eph.week, 1999);
    assert_eq!(eph.toe, Time::from_gps_week(1999, 592_000.0).unwrap());
}

/// `tt` of minus half a week and of 302399.5 s keeps the week; -302400.5 s adds one week
/// and half a week takes one off.
#[test]
fn moved_week_has_its_bounds_at_the_c_values() {
    assert_eq!(moved_week(2000, -302_400.5), 2001);
    assert_eq!(moved_week(2000, -302_400.0), 2000);
    assert_eq!(moved_week(2000, 302_399.5), 2000);
    assert_eq!(moved_week(2000, 302_400.0), 1999);
}

/// The L2 P data flag and the fit flag of 1019 are two fields: the flag 1 with the fit
/// flag 0 gives the flag 1 and the fit 4 h.
#[test]
fn flag_and_fit_of_1019_are_two_fields() {
    let mut fields = fields_1019(5, 77);
    fields[29].1 = 0;
    let eph = kepler(decoder().decode_frame(&frame(1019, &fields, BODY_1019_BITS)));
    assert_eq!((eph.flag, eph.fit), (1, 4.0));
}

/// The fields of a 1044 message; `prn` is the number after the offset 192.
fn fields_1044(prn: i64, iode: i64, iodc: i64) -> Vec<(usize, i64)> {
    vec![
        (4, prn),
        (16, 6251),
        (8, -5),
        (16, -300),
        (22, -100_000),
        (8, iode),
        (16, -2000),
        (16, 1500),
        (32, -123_456_789),
        (16, 700),
        (32, 2_271_560_481),
        (16, -800),
        (32, 2_684_354_560),
        (16, 6250),
        (16, -900),
        (32, 987_654_321),
        (16, 1100),
        (32, 1_000_000_000),
        (16, -3000),
        (32, -2_000_000_000),
        (24, -4000),
        (14, -1234),
        (2, 2),
        (10, 976),
        (4, 3),
        (6, 9),
        (8, -13),
        (10, iodc),
        (1, 1),
    ]
}

/// 1044: the same values as the 1019 test, in the order of 1044, the flag fixed to 1 and
/// the fit of 4 h for the fit flag 1. `week`, `toe` and `toc` follow the known
/// difference KD-RE3 of the module documentation of `crate::rtcm3::eph`: the week is
/// completed from the time of the decoder, where RTKLIB-EX takes the clock of the
/// computer; with a computer clock from 2018-04-29 to 2037-12-12 RTKLIB-EX gives the
/// same values. The other expected values follow the field scales of RTKLIB-EX.
#[test]
fn decodes_1044_with_the_c_scales() {
    let mut decoder = decoder();
    let eph = kepler(decoder.decode_frame(&frame(1044, &fields_1044(1, 77, 333), BODY_1044_BITS)));
    let toe = Time::from_gps_week(2000, 100_000.0).unwrap();
    let toc = Time::from_gps_week(2000, 100_016.0).unwrap();
    let expected = Ephemeris {
        iode: 77,
        iodc: 333,
        sva: 3,
        svh: 9,
        week: 2000,
        code: 2,
        flag: 1,
        a: 5120.0 * 5120.0,
        e: scaled(2_271_560_481, -33),
        i0: semicircles(1_000_000_000, -31),
        omg0: semicircles(987_654_321, -31),
        omg: semicircles(-2_000_000_000, -31),
        m0: semicircles(-123_456_789, -31),
        deln: semicircles(1500, -43),
        omgd: semicircles(-4000, -43),
        idot: semicircles(-1234, -43),
        crc: scaled(-3000, -5),
        crs: scaled(-2000, -5),
        cuc: scaled(700, -29),
        cus: scaled(-800, -29),
        cic: scaled(-900, -29),
        cis: scaled(1100, -29),
        toes: 100_000.0,
        fit: 4.0,
        f0: scaled(-100_000, -31),
        f1: scaled(-300, -43),
        f2: scaled(-5, -55),
        ..blank(
            satellite(System::Qzss, 193, 1044).unwrap(),
            [toe, toc, decoder_time()],
            GroupDelay::Tgd(scaled(-13, -31)),
        )
    };
    assert_eq!(eph, expected);
}

/// 1044 is unchanged only when IODE and IODC are both equal; the PRN 0 of the message is
/// the number 192, which is no QZSS satellite.
#[test]
fn unchanged_1044_compares_iode_and_iodc() {
    let mut decoder = decoder();
    let first = frame(1044, &fields_1044(1, 77, 333), BODY_1044_BITS);
    kepler(decoder.decode_frame(&first));
    assert!(matches!(
        decoder.decode_frame(&first),
        Ok(Rtcm3Output::NoData)
    ));
    let other_iodc = frame(1044, &fields_1044(1, 77, 334), BODY_1044_BITS);
    assert_eq!(kepler(decoder.decode_frame(&other_iodc)).iodc, 334);
    let zero = frame(1044, &fields_1044(0, 77, 333), BODY_1044_BITS);
    assert!(matches!(
        decoder.decode_frame(&zero),
        Err(Error::Rtcm3 {
            reason: REASON_SATELLITE,
            ..
        })
    ));
}

/// Known difference KD-RE3 of the module documentation of `crate::rtcm3::eph`: the week
/// of 1044 moves as the one of 1019, from the time of the decoder: the time of the
/// decoder is GPS week 2000, 1000 s, and `toes` 37000 * 16 = 592000 s of week 2000 is
/// half a week or more after it, so the week is 1999. `toc` is 37001 * 16 = 592016 s.
/// Both 16-bit fields have the top bit set and no sign. With a computer clock from
/// 2018-04-29 to 2037-12-12 RTKLIB-EX gives the same values.
#[test]
fn week_of_1044_follows_the_time() {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_gps_week(2000, 1000.0).unwrap());
    let mut fields = fields_1044(1, 77, 333);
    fields[1].1 = 37_001;
    fields[13].1 = 37_000;
    let eph = kepler(decoder.decode_frame(&frame(1044, &fields, BODY_1044_BITS)));
    assert_eq!(eph.week, 1999);
    assert_eq!(eph.toe, Time::from_gps_week(1999, 592_000.0).unwrap());
    assert_eq!(eph.toc, Time::from_gps_week(1999, 592_016.0).unwrap());
}

/// The fit flag 0 of 1044 gives 2 h.
#[test]
fn fit_flag_0_of_1044_gives_2_hours() {
    let mut fields = fields_1044(1, 77, 333);
    fields[28].1 = 0;
    let eph = kepler(decoder().decode_frame(&frame(1044, &fields, BODY_1044_BITS)));
    assert_eq!(eph.fit, 2.0);
}

/// The fields of 1045 and 1046 up to the group delay E5a/E1.
fn fields_galileo(prn: i64, iode: i64) -> Vec<(usize, i64)> {
    vec![
        (6, prn),
        (12, 976),
        (10, iode),
        (8, 100),
        (14, -1234),
        (14, 1667),
        (6, -5),
        (21, -300),
        (31, -100_000),
        (16, -2000),
        (16, 1500),
        (32, -123_456_789),
        (16, 700),
        (32, 2_271_560_481),
        (16, -800),
        (32, 2_684_354_560),
        (14, 1666),
        (16, -900),
        (32, 987_654_321),
        (16, 1100),
        (32, 1_000_000_000),
        (16, -3000),
        (32, -2_000_000_000),
        (24, -4000),
        (10, -123),
    ]
}

/// The record that the Galileo fields of the tests give, without the data source, the
/// health and the group delay: the integers times the scale constants of RTKLIB-EX
/// (source, read). `toes` is 1666 times 60 s and `toc` 1667 times 60 s.
fn galileo_expected(group_delay: GroupDelay) -> Ephemeris {
    let toe = Time::from_gps_week(2000, 99_960.0).unwrap();
    let toc = Time::from_gps_week(2000, 100_020.0).unwrap();
    Ephemeris {
        iode: 513,
        iodc: 513,
        sva: 100,
        week: 2000,
        a: 5120.0 * 5120.0,
        e: scaled(2_271_560_481, -33),
        i0: semicircles(1_000_000_000, -31),
        omg0: semicircles(987_654_321, -31),
        omg: semicircles(-2_000_000_000, -31),
        m0: semicircles(-123_456_789, -31),
        deln: semicircles(1500, -43),
        omgd: semicircles(-4000, -43),
        idot: semicircles(-1234, -43),
        crc: scaled(-3000, -5),
        crs: scaled(-2000, -5),
        cuc: scaled(700, -29),
        cus: scaled(-800, -29),
        cic: scaled(-900, -29),
        cis: scaled(1100, -29),
        toes: 99_960.0,
        f0: scaled(-100_000, -34),
        f1: scaled(-300, -46),
        f2: scaled(-5, -59),
        ..blank(
            satellite(System::Galileo, 7, 1045).unwrap(),
            [toe, toc, decoder_time()],
            group_delay,
        )
    }
}

/// 1045 (F/NAV): the health is `(hs<<4)+(dvs<<3)` and the data source bits 1 and 8; the
/// group delay E5b/E1 is 0.
#[test]
fn decodes_1045_with_the_c_scales() {
    let mut decoder = decoder();
    let mut fields = fields_galileo(7, 513);
    fields.extend([(2, 1), (1, 1), (7, 0x55)]);
    let eph = kepler(decoder.decode_frame(&frame(1045, &fields, BODY_1045_BITS)));
    let expected = Ephemeris {
        svh: (1 << 4) + (1 << 3),
        code: (1 << 1) + (1 << 8),
        ..galileo_expected(GroupDelay::Galileo {
            e1_e5a: scaled(-123, -32),
            e1_e5b: 0.0,
        })
    };
    assert_eq!(eph, expected);
}

/// 1046 (I/NAV): the health is `(e5b_hs<<7)+(e5b_dvs<<6)+(e1_hs<<1)+e1_dvs` and the data
/// source bits 0, 2 and 9.
#[test]
fn decodes_1046_with_the_c_scales() {
    let mut decoder = decoder();
    let mut fields = fields_galileo(7, 513);
    fields.extend([(10, 77), (2, 2), (1, 1), (2, 3), (1, 1)]);
    let eph = kepler(decoder.decode_frame(&frame(1046, &fields, BODY_1046_BITS)));
    let expected = Ephemeris {
        svh: (2 << 7) + (1 << 6) + (3 << 1) + 1,
        code: (1 << 0) + (1 << 2) + (1 << 9),
        ..galileo_expected(GroupDelay::Galileo {
            e1_e5a: scaled(-123, -32),
            e1_e5b: scaled(77, -32),
        })
    };
    assert_eq!(eph, expected);
}

/// A 1045 and a 1046 record of one satellite do not replace each other: they are kept in
/// two tables.
#[test]
fn fnav_and_inav_records_are_kept_apart() {
    let mut decoder = decoder();
    let mut fnav = fields_galileo(7, 513);
    fnav.extend([(2, 0), (1, 0), (7, 0)]);
    let mut inav = fields_galileo(7, 513);
    inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
    let fnav = frame(1045, &fnav, BODY_1045_BITS);
    let inav = frame(1046, &inav, BODY_1046_BITS);
    kepler(decoder.decode_frame(&fnav));
    kepler(decoder.decode_frame(&inav));
    assert!(matches!(
        decoder.decode_frame(&fnav),
        Ok(Rtcm3Output::NoData)
    ));
    assert!(matches!(
        decoder.decode_frame(&inav),
        Ok(Rtcm3Output::NoData)
    ));
}

/// The two tables are read by their own record: an I/NAV record with the IODE 513 does
/// not make an F/NAV record with 513 old, and an F/NAV 513 stays old when an I/NAV
/// record with 514 came between.
#[test]
fn unchanged_test_reads_the_table_of_its_own_message() {
    let mut decoder = decoder();
    let mut fnav = fields_galileo(7, 513);
    fnav.extend([(2, 0), (1, 0), (7, 0)]);
    let mut inav = fields_galileo(7, 513);
    inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
    let mut inav_514 = fields_galileo(7, 514);
    inav_514.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
    let fnav = frame(1045, &fnav, BODY_1045_BITS);
    let inav = frame(1046, &inav, BODY_1046_BITS);
    let inav_514 = frame(1046, &inav_514, BODY_1046_BITS);
    kepler(decoder.decode_frame(&inav));
    assert_eq!(kepler(decoder.decode_frame(&fnav)).iode, 513);
    kepler(decoder.decode_frame(&inav_514));
    assert!(matches!(
        decoder.decode_frame(&fnav),
        Ok(Rtcm3Output::NoData)
    ));
}

/// The week of a Galileo record moves as the one of 1019: the week 976 of the message is
/// GPS week 2000 (`week+1024`), and `toes` 9000 * 60 = 540000 s is half a week or more
/// after the time of the decoder (GPS week 2000, 1000 s), so the week is 1999. `toc` is
/// 9001 * 60 = 540060 s. Both 14-bit fields have the top bit set and no sign.
#[test]
fn week_of_galileo_follows_the_time() {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_gps_week(2000, 1000.0).unwrap());
    let mut fields = fields_galileo(7, 513);
    fields[5].1 = 9001;
    fields[16].1 = 9000;
    fields.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
    let eph = kepler(decoder.decode_frame(&frame(1046, &fields, BODY_1046_BITS)));
    assert_eq!(eph.week, 1999);
    assert_eq!(eph.toe, Time::from_gps_week(1999, 540_000.0).unwrap());
    assert_eq!(eph.toc, Time::from_gps_week(1999, 540_060.0).unwrap());
}

/// 1045 with the health 2 and the data validity 0 has the health `(2<<4)+(0<<3)` = 32;
/// the two fields the other way round give 16.
#[test]
fn health_of_1045_takes_its_c_bits() {
    let mut fields = fields_galileo(7, 513);
    fields.extend([(2, 2), (1, 0), (7, 0)]);
    let eph = kepler(decoder().decode_frame(&frame(1045, &fields, BODY_1045_BITS)));
    assert_eq!(eph.svh, 32);
}

/// 1046 with the E5b health 1, the E5b data validity 0, the E1 health 2 and the E1 data
/// validity 1 has the health `(1<<7)+(0<<6)+(2<<1)+1` = 133.
#[test]
fn health_of_1046_takes_its_c_bits() {
    let mut fields = fields_galileo(7, 513);
    fields.extend([(10, 0), (2, 1), (1, 0), (2, 2), (1, 1)]);
    let eph = kepler(decoder().decode_frame(&frame(1046, &fields, BODY_1046_BITS)));
    assert_eq!(eph.svh, 133);
}

/// The fields of a 1042 message.
fn fields_1042(prn: i64, iode_seed: i64, iodc: i64) -> Vec<(usize, i64)> {
    vec![
        (6, prn),
        (13, 644),
        (4, 3),
        (14, -1234),
        (5, iode_seed),
        (17, 12600),
        (11, -5),
        (22, -300),
        (24, -100_000),
        (5, iodc),
        (18, -2000),
        (16, 1500),
        (32, -123_456_789),
        (18, 700),
        (32, 2_271_560_481),
        (18, -800),
        (32, 2_684_354_560),
        (17, 12500),
        (18, -900),
        (32, 987_654_321),
        (18, 1100),
        (32, 1_000_000_000),
        (18, -3000),
        (32, -2_000_000_000),
        (24, -4000),
        (10, -123),
        (10, 77),
        (1, 1),
    ]
}

/// 1042: the time of the decoder is BeiDou week 644, time of week 99986 s; `toe` 12500 *
/// 8 s = 100000 s of the BeiDou week is GPS time of week 100014 s of week 2000. The IODE
/// is `(toc/720)%240` with `toc` 12600 * 8 = 100800: 140, where `toes` would give 138
/// (the 5 bits of AODE are skipped, the IODC is the AODC). `week`, `toe` and `toc`
/// follow the known difference KD-RE2 of the module documentation of
/// `crate::rtcm3::eph`: the week is completed from the time of the decoder, where
/// RTKLIB-EX takes the clock of the computer; with a computer clock before 2096-11-11
/// RTKLIB-EX gives the same values.
#[test]
fn decodes_1042_with_the_c_scales() {
    let mut decoder = decoder();
    let eph = kepler(decoder.decode_frame(&frame(1042, &fields_1042(3, 9, 17), BODY_1042_BITS)));
    let toe = Time::from_gps_week(2000, 100_014.0).unwrap();
    let toc = Time::from_gps_week(2000, 100_814.0).unwrap();
    let expected = Ephemeris {
        iode: 140,
        iodc: 17,
        sva: 3,
        svh: 1,
        week: 644,
        a: 5120.0 * 5120.0,
        e: scaled(2_271_560_481, -33),
        i0: semicircles(1_000_000_000, -31),
        omg0: semicircles(987_654_321, -31),
        omg: semicircles(-2_000_000_000, -31),
        m0: semicircles(-123_456_789, -31),
        deln: semicircles(1500, -43),
        omgd: semicircles(-4000, -43),
        idot: semicircles(-1234, -43),
        crc: scaled(-3000, -6),
        crs: scaled(-2000, -6),
        cuc: scaled(700, -31),
        cus: scaled(-800, -31),
        cic: scaled(-900, -31),
        cis: scaled(1100, -31),
        toes: 100_000.0,
        f0: scaled(-100_000, -33),
        f1: scaled(-300, -50),
        f2: scaled_by(-5, C_P2_66_RTCM3),
        ..blank(
            satellite(System::BeiDou, 3, 1042).unwrap(),
            [toe, toc, decoder_time()],
            GroupDelay::BeiDou {
                tgd1: -123.0 * 1e-10,
                tgd2: 77.0 * 1e-10,
            },
        )
    };
    assert_eq!(eph, expected);
}

/// 1042 is unchanged only when `toe` (within 1 s), IODE and IODC are equal; the AODE is
/// not part of the record.
#[test]
fn unchanged_1042_compares_toe_iode_and_iodc() {
    let mut decoder = decoder();
    let first = frame(1042, &fields_1042(3, 9, 17), BODY_1042_BITS);
    kepler(decoder.decode_frame(&first));
    let other_aode = frame(1042, &fields_1042(3, 10, 17), BODY_1042_BITS);
    assert!(matches!(
        decoder.decode_frame(&other_aode),
        Ok(Rtcm3Output::NoData)
    ));
    let other_iodc = frame(1042, &fields_1042(3, 9, 18), BODY_1042_BITS);
    assert_eq!(kepler(decoder.decode_frame(&other_iodc)).iodc, 18);
}

/// Known difference KD-RE2 of the module documentation of `crate::rtcm3::eph`: the
/// BeiDou week completion from the time of the decoder: the 13-bit week 808 with a time
/// in the BeiDou week 9000 is the week 9000 (808 + 8192); a time before the BeiDou
/// origin counts as week 1.
#[test]
fn beidou_week_is_completed_from_the_time() {
    let late = Time::from_bdt_week(9000, 1000.0).unwrap().bdt_to_gps();
    assert_eq!(
        Rtcm3Decoder::full_beidou_week(808, late, 1042).unwrap(),
        9000
    );
    let early = Time::from_gps_week(1000, 0.0).unwrap();
    assert_eq!(Rtcm3Decoder::full_beidou_week(5, early, 1042).unwrap(), 5);
}

/// Known difference KD-RE2 of the module documentation of `crate::rtcm3::eph`, bounds of
/// the completion for the 13-bit week 808 and the time of the decoder in the BeiDou week
/// `w`: `808 + (w - 808 + 4095) / 8192 * 8192` with the division toward zero. `w - 808`
/// of 1000 gives 5095 / 8192 = 0, so 808; 4096 gives 8191 / 8192 = 0, so 808; 4097 gives
/// 8192 / 8192 = 1, so 9000 (the bound); 4100 is on the same side.
#[test]
fn beidou_week_has_its_bounds_at_the_c_values() {
    let week_of = |w: i32, tow: f64| {
        let time = Time::from_bdt_week(w, tow).unwrap().bdt_to_gps();
        Rtcm3Decoder::full_beidou_week(808, time, 1042).unwrap()
    };
    assert_eq!(week_of(1808, 0.0), 808);
    assert_eq!(week_of(4904, 0.0), 808);
    assert_eq!(week_of(4905, 0.0), 9000);
    assert_eq!(week_of(4908, 0.0), 9000);
    // A negative `w - week + 4095` is cut toward zero: week 5000 with `w` 1 is
    // (1 - 5000 + 4095) / 8192 = 0, so 5000.
    let early = Time::from_bdt_week(1, 0.0).unwrap().bdt_to_gps();
    assert_eq!(
        Rtcm3Decoder::full_beidou_week(5000, early, 1042).unwrap(),
        5000
    );
}

/// Known difference KD-RE2 of the module documentation of `crate::rtcm3::eph`: the
/// BeiDou week of the time of the decoder is made from BeiDou time: the time is 10 s
/// before the end of BeiDou week 4904, which is 4 s into the next week when read as GPS
/// time (+14 s). So the week is 4904; week 4905 would give 9000 for the week 808.
#[test]
fn beidou_week_of_the_time_uses_beidou_time() {
    let time = Time::from_bdt_week(4904, 604_790.0).unwrap().bdt_to_gps();
    assert_eq!(
        Rtcm3Decoder::full_beidou_week(808, time, 1042).unwrap(),
        808
    );
}

/// Known difference KD-RE2 of the module documentation of `crate::rtcm3::eph`: the
/// BeiDou week is at least 1: a time 3000 GPS weeks before the GPS origin has BeiDou
/// week about -4356; the week 8191 would give (-4356 - 8191 + 4095) / 8192 = -1, so -1;
/// with the week 1 it is (1 - 8191 + 4095) / 8192 = 0, so 8191.
#[test]
fn beidou_week_of_a_very_early_time_counts_as_week_1() {
    let time = Time::from_gps_week(-3000, 0.0).unwrap();
    assert_eq!(
        Rtcm3Decoder::full_beidou_week(8191, time, 1042).unwrap(),
        8191
    );
}

/// 1042 is a new record when only `toe` differs by 8 s: `toes` 12501 instead of 12500,
/// the same IODE and IODC.
#[test]
fn changed_toe_of_1042_gives_a_new_record() {
    let mut decoder = decoder();
    let first = fields_1042(3, 9, 17);
    kepler(decoder.decode_frame(&frame(1042, &first, BODY_1042_BITS)));
    let mut later = first;
    later[17] = (17, 12501);
    let eph = kepler(decoder.decode_frame(&frame(1042, &later, BODY_1042_BITS)));
    assert_eq!(eph.toes, 100_008.0);
}

/// Known difference KD-RE2 of the module documentation of `crate::rtcm3::eph`: the week
/// of 1042 moves by the same rule in BeiDou time, from the time of the decoder: the time
/// of the decoder is GPS week 2000, 1014 s, which is BeiDou week 644, 1000 s, and `toes`
/// 70000 * 8 = 560000 s of BeiDou week 644 is half a week or more after it, so the week
/// is 643 and `toe` is GPS week 1999, 560014 s. `toc` 70002 * 8 = 560016 s is GPS time
/// of week 560030 s. Both 17-bit fields have the top bit set and no sign. With a
/// computer clock before 2096-11-11 RTKLIB-EX gives the same values.
#[test]
fn week_of_1042_follows_the_time() {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_gps_week(2000, 1014.0).unwrap());
    let mut fields = fields_1042(3, 9, 17);
    fields[5].1 = 70_002;
    fields[17].1 = 70_000;
    let eph = kepler(decoder.decode_frame(&frame(1042, &fields, BODY_1042_BITS)));
    assert_eq!(eph.week, 643);
    assert_eq!(eph.toe, Time::from_gps_week(1999, 560_014.0).unwrap());
    assert_eq!(eph.toc, Time::from_gps_week(1999, 560_030.0).unwrap());
}

/// The health of 1042 is its last bit: 0 gives 0.
#[test]
fn health_0_of_1042_gives_0() {
    let mut fields = fields_1042(3, 9, 17);
    fields[27].1 = 0;
    let eph = kepler(decoder().decode_frame(&frame(1042, &fields, BODY_1042_BITS)));
    assert_eq!(eph.svh, 0);
}

/// The draft number 63 is decoded as a 1042: the payload of a 1042 gives the same
/// record. The test compares two decodes of this crate and asserts no value of
/// RTKLIB-EX.
#[test]
fn draft_number_63_decodes_as_1042() {
    let fields = fields_1042(3, 9, 17);
    let standard = kepler(decoder().decode_frame(&frame(1042, &fields, BODY_1042_BITS)));
    let draft = kepler(decoder().decode_frame(&frame(63, &fields, BODY_1042_BITS)));
    assert_eq!(draft, standard);
}

/// A sign-magnitude field of `width` bits: the first bit is the sign, the rest is the size.
fn sign_magnitude(width: usize, value: i64) -> (usize, i64) {
    let sign = if value < 0 { 1_i64 << (width - 1) } else { 0 };
    (width, sign | value.abs())
}

/// The fields of a 1020 message; `tb` is the time of ephemeris in units of 15 minutes.
fn fields_1020(prn: i64, tb: i64, bn: i64) -> Vec<(usize, i64)> {
    vec![
        (6, prn),
        (5, 12),
        (1, 1),
        (1, 0),
        (2, 2),
        (5, 6),
        (6, 46),
        (1, 1),
        (1, bn),
        (1, 1),
        (7, tb),
        sign_magnitude(24, -1_000_000),
        sign_magnitude(27, 12_345_678),
        sign_magnitude(5, -3),
        sign_magnitude(24, 777),
        sign_magnitude(27, -2_345_678),
        sign_magnitude(5, 15),
        sign_magnitude(24, 555_555),
        sign_magnitude(27, 3_000_000),
        sign_magnitude(5, -15),
        (1, 1),
        sign_magnitude(11, -300),
        (2, 3),
        (1, 1),
        sign_magnitude(22, -123_456),
        sign_magnitude(5, 7),
        (5, 9),
        (1, 1),
        (4, 6),
        // NT, then M
        (11, 1400),
        (2, 2),
    ]
}

/// The record of a 1020 test frame.
fn glonass(output: Result<Rtcm3Output, Error>) -> GlonassEphemeris {
    match output {
        Ok(Rtcm3Output::Navigation(NavEvent::GlonassEphemeris(eph))) => eph,
        other => panic!("expected a GLONASS ephemeris, got {other:?}"),
    }
}

/// 1020: the layout and the rules of the message. The time of the decoder is GPS week
/// 2000, time of week 100000 s, which is UTC time of week 99982 s (18 leap seconds), the
/// UTC day starts at 86400 s and the time of day is 13582 s. `tk` 6:46:30 GLONASS time
/// is 13590 s of the UTC day, so `tof` is GPS time of week 86400 + 13590 + 18 = 100008
/// s. `tb` 27 is 24300 s, UTC 13500 s of the day, GPS time of week 99918 s. `M` comes
/// after the 11 bits `NT`, not right after `FT`: the known difference KD-RE6 of the
/// module documentation of `crate::rtcm3::eph` (RTKLIB-EX reads `M` from the top bits of
/// `NT`). Expected values by hand from the field scales; the `M` rule follows rtklib2's
/// rule. Here `M` 2 equals the top bits of `NT`, so RTKLIB-EX gives the same flags;
/// `m_of_1020_comes_from_its_own_field` shows the difference.
#[test]
fn decodes_1020_with_the_c_scales() {
    let mut decoder = decoder();
    let eph = glonass(decoder.decode_frame(&frame(1020, &fields_1020(8, 27, 1), BODY_1020_BITS)));
    let expected = GlonassEphemeris {
        satellite: satellite(System::Glonass, 8, 1020).unwrap(),
        iode: 27,
        channel: 5,
        svh: 8 + 2 + 1,
        sva: Some(6),
        age: 9,
        flags: Some((2 << 7) + (1 << 6) + (1 << 5) + (1 << 4) + (2 << 2) + 3),
        toe: Time::from_gps_week(2000, 99_918.0).unwrap(),
        tof: Time::from_gps_week(2000, 100_008.0).unwrap(),
        position: EcefPosition::from_raw([
            scaled(12_345_678, -11) * 1e3,
            scaled(-2_345_678, -11) * 1e3,
            scaled(3_000_000, -11) * 1e3,
        ]),
        velocity: [
            scaled(-1_000_000, -20) * 1e3,
            scaled(777, -20) * 1e3,
            scaled(555_555, -20) * 1e3,
        ],
        acceleration: [
            scaled(-3, -30) * 1e3,
            scaled(15, -30) * 1e3,
            scaled(-15, -30) * 1e3,
        ],
        taun: scaled(-123_456, -30),
        gamn: scaled(-300, -40),
        dtaun: Some(scaled(7, -30)),
    };
    assert_eq!(eph, expected);
}

/// A `tb` that is more than half a day after the time of day moves back one day: `tb`
/// 127 is 114300 s, 103500 s in UTC, which is 17100 s of the next day.
#[test]
fn time_of_ephemeris_of_1020_moves_by_a_day() {
    let mut decoder = decoder();
    let eph = glonass(decoder.decode_frame(&frame(1020, &fields_1020(8, 127, 1), BODY_1020_BITS)));
    assert_eq!(eph.toe, Time::from_gps_week(2000, 103_518.0).unwrap());
}

/// 1020 is unchanged when `toe` is within 1 s and the health is equal; the table is by
/// slot.
#[test]
fn unchanged_1020_compares_toe_and_health() {
    let mut decoder = decoder();
    let first = frame(1020, &fields_1020(8, 27, 1), BODY_1020_BITS);
    glonass(decoder.decode_frame(&first));
    assert!(matches!(
        decoder.decode_frame(&first),
        Ok(Rtcm3Output::NoData)
    ));
    let other_health = frame(1020, &fields_1020(8, 27, 0), BODY_1020_BITS);
    assert_eq!(glonass(decoder.decode_frame(&other_health)).svh, 10);
    let other_toe = frame(1020, &fields_1020(8, 28, 0), BODY_1020_BITS);
    assert_eq!(glonass(decoder.decode_frame(&other_toe)).iode, 28);
    assert_eq!(decoder.glonass_ephemeris(8).map(|eph| eph.iode), Some(28));
    assert!(decoder.glonass_ephemeris(9).is_none());
    let slot_28 = frame(1020, &fields_1020(28, 27, 0), BODY_1020_BITS);
    assert!(decoder.decode_frame(&slot_28).is_err());
}

/// UTC and GPS time lie on different days: GPS time of week 36009 s is UTC 35991 s. `tb`
/// 100 is 90000 s, 79200 s of the UTC day. That is 79200 - 35991 = 43209 s after the
/// decoder, more than half a day, so it moves back one day to -7200 s UTC, GPS time of
/// week -7182 s (week 1999, 597618 s). With GPS time in place of UTC the time would be
/// 79200 s, which is 43191 s after, no move. The IODE is `tb & 0x7F`, so 100.
#[test]
fn time_of_ephemeris_of_1020_uses_utc_of_the_decoder() {
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_gps_week(2000, 36_009.0).unwrap());
    let eph = glonass(decoder.decode_frame(&frame(1020, &fields_1020(8, 100, 1), BODY_1020_BITS)));
    assert_eq!(eph.toe, Time::from_gps_week(1999, 597_618.0).unwrap());
    assert_eq!(eph.iode, 100);
}

/// The health and the status flags of 1020 take the bits of the fields, and `tk` hours
/// of 16 or more have no sign. The first frame: `ln` 0, `Cn_a` 1, `Cn` 1 and `Bn` 0 give
/// the health 6; `M` 1, `P4` 0, `P3` 1, `P2` 0, `P1` 1 and `P` 0 give the flags 164;
/// `tk` 16:46:00 of Moscow time is 49560 s of the UTC day, GPS time of week 86400 +
/// 49560 + 18 = 135978 s. The second frame: `Bn` 1 alone gives the health 1; `M` 0, `P4`
/// 1, `P3` 0, `P2` 0, `P1` 3 and `P` 1 give the flags 77; `tk` 6:46:00 gives 99978 s. In
/// both frames `M` comes from its own field (known difference KD-RE6 of the module
/// documentation of `crate::rtcm3::eph`); RTKLIB-EX reads 2, the top bits of `NT` 1400,
/// and gives the flags 292 and 333.
#[test]
fn health_and_flags_of_1020_take_their_c_bits() {
    let mut b = fields_1020(8, 27, 0);
    for (index, value) in [
        (3, 1),
        (4, 1),
        (5, 16),
        (7, 0),
        (9, 0),
        (22, 0),
        (23, 0),
        (27, 0),
        (30, 1),
    ] {
        b[index].1 = value;
    }
    let mut c = fields_1020(8, 27, 1);
    for (index, value) in [
        (2, 0),
        (4, 3),
        (7, 0),
        (9, 0),
        (20, 0),
        (22, 1),
        (23, 0),
        (30, 0),
    ] {
        c[index].1 = value;
    }
    let tof = |tow: f64| Time::from_gps_week(2000, tow).unwrap();
    for (fields, svh, flags, tow) in [(b, 6, 164, 135_978.0), (c, 1, 77, 99_978.0)] {
        let eph = glonass(decoder().decode_frame(&frame(1020, &fields, BODY_1020_BITS)));
        assert_eq!((eph.svh, eph.flags, eph.tof), (svh, Some(flags), tof(tow)));
    }
}

/// Known difference KD-RE6 of the module documentation of `crate::rtcm3::eph`: `M` of
/// 1020 comes from its own field after the 11 bits `NT`. `NT` 1400 has the top 2 bits 2
/// (1400 >> 9), and `M` 1 gives the flags bits 7 and 8 equal to 1; RTKLIB-EX reads 2.
/// `NT` 100 has the top bits 0, and `M` 3 gives 3; RTKLIB-EX reads 0.
#[test]
fn m_of_1020_comes_from_its_own_field() {
    for (nt, m) in [(1400, 1), (100, 3)] {
        let mut fields = fields_1020(8, 27, 1);
        fields[29].1 = nt;
        fields[30].1 = m;
        let eph = glonass(decoder().decode_frame(&frame(1020, &fields, BODY_1020_BITS)));
        assert_eq!((eph.flags.unwrap() >> 7) & 3, m as i32);
    }
}

/// A decoder with the time of the tests and the given options.
fn decoder_with(options: Rtcm3Options) -> Rtcm3Decoder {
    let mut decoder = decoder();
    decoder.set_options(options);
    decoder
}

/// The frame without the last payload byte.
fn one_byte_short(full: &Rtcm3Frame) -> Rtcm3Frame {
    let payload = full.payload();
    Rtcm3Frame::from_payload(&payload[..payload.len() - 1]).unwrap()
}

/// With `-EPHALL` the same frame gives its record again, for every message type; the
/// frame without the option gives no data the second time.
#[test]
fn all_ephemerides_gives_a_repeated_record() {
    let mut fnav = fields_galileo(7, 513);
    fnav.extend([(2, 0), (1, 0), (7, 0)]);
    let mut inav = fields_galileo(7, 513);
    inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
    let frames = [
        frame(1019, &fields_1019(5, 77), BODY_1019_BITS),
        frame(1020, &fields_1020(8, 27, 1), BODY_1020_BITS),
        frame(1042, &fields_1042(3, 9, 17), BODY_1042_BITS),
        frame(1044, &fields_1044(1, 77, 333), BODY_1044_BITS),
        frame(1045, &fnav, BODY_1045_BITS),
        frame(1046, &inav, BODY_1046_BITS),
    ];
    let all = Rtcm3Options {
        all_ephemerides: true,
        ..Rtcm3Options::default()
    };
    for frame in &frames {
        let mut decoder = decoder_with(all);
        let first = decoder.decode_frame(frame).unwrap();
        assert!(
            matches!(first, Rtcm3Output::Navigation(_)),
            "{}",
            frame.number()
        );
        assert_eq!(
            decoder.decode_frame(frame).unwrap(),
            first,
            "{}",
            frame.number()
        );
        let mut plain = self::decoder();
        plain.decode_frame(frame).unwrap();
        assert_eq!(plain.decode_frame(frame).unwrap(), Rtcm3Output::NoData);
    }
}

/// `-GALINAV` gives no data for 1045 before the length check, nothing is stored, and
/// 1046 still decodes. `-GALFNAV` is the mirror.
#[test]
fn galileo_options_drop_one_message_type() {
    let mut fnav = fields_galileo(7, 513);
    fnav.extend([(2, 0), (1, 0), (7, 0)]);
    let mut inav = fields_galileo(7, 513);
    inav.extend([(10, 0), (2, 0), (1, 0), (2, 0), (1, 0)]);
    let full_1045 = frame(1045, &fnav, BODY_1045_BITS);
    let short_1045 = one_byte_short(&full_1045);
    let full_1046 = frame(1046, &inav, BODY_1046_BITS);
    let short_1046 = one_byte_short(&full_1046);
    // the short frames are errors without an option
    assert!(self::decoder().decode_frame(&short_1045).is_err());
    assert!(self::decoder().decode_frame(&short_1046).is_err());
    let inav_only = Rtcm3Options {
        galileo_inav_only: true,
        ..Rtcm3Options::default()
    };
    let mut decoder = decoder_with(inav_only);
    for dropped in [&full_1045, &short_1045] {
        assert_eq!(decoder.decode_frame(dropped).unwrap(), Rtcm3Output::NoData);
    }
    kepler(decoder.decode_frame(&full_1046));
    // nothing was stored by 1045: with default options the frame is new
    decoder.set_options(Rtcm3Options::default());
    kepler(decoder.decode_frame(&full_1045));
    let fnav_only = Rtcm3Options {
        galileo_fnav_only: true,
        ..Rtcm3Options::default()
    };
    let mut decoder = decoder_with(fnav_only);
    for dropped in [&full_1046, &short_1046] {
        assert_eq!(decoder.decode_frame(dropped).unwrap(), Rtcm3Output::NoData);
    }
    kepler(decoder.decode_frame(&full_1045));
    decoder.set_options(Rtcm3Options::default());
    kepler(decoder.decode_frame(&full_1046));
    // both options: no Galileo record
    let both = Rtcm3Options {
        galileo_inav_only: true,
        galileo_fnav_only: true,
        ..Rtcm3Options::default()
    };
    let mut decoder = decoder_with(both);
    for dropped in [&full_1045, &full_1046] {
        assert_eq!(decoder.decode_frame(dropped).unwrap(), Rtcm3Output::NoData);
    }
}
