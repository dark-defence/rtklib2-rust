//! The RTCM 3 ephemeris decoders against the C program `convbin` at the reference commit,
//! on the two public files of `testdata/rtcm/`.
//!
//! Each file runs through the frame reader and the decoder in file order. The decoder gets
//! the time of the option `-tr` of the C run. The GPS records (message 1019) equal the
//! records of the stored 2.11 navigation file in count and in order, and the GLONASS records
//! (message 1020) equal the records of the stored 2.11 GLONASS navigation file. The runs, the
//! files and the line formats are in `testdata/reference/commands.txt` (public RTCM 3 files
//! and `convbin` runs). The third case is the file of `testglo` with the option `-EPHALL`;
//! the Galileo options have their own test (check E8). Each assert message starts with the
//! id of its check; search the id in this file to find the check.
//!
//! The 2.11 files do not print every value. No C check for: the GPS `sva` beyond its URA
//! index (the file has the URA in m, which maps back to the index) and `toe` as a time (the
//! file has `toes` and the week); for GLONASS the accuracy index, the status flags, `dtaun`,
//! `iode`, the satellite health bits 1 to 3 (the 2.11 file has `svh & 1`), the position,
//! velocity and acceleration beyond the 12 printed digits, the day of `tof` (the file has the
//! time of day) and `toe` beyond the tenth of a second of the first line. Some values are the
//! same in every record of both files, so they have no C check either: GPS `f2` (0), `flag`
//! (0), `code` (1) and the fit flag (0); GLONASS `age` (0) and the health bit 0 (0). No
//! record has the IODE 0, a GPS `toe` half a week or more from the time of the decoder, or a
//! GLONASS time that moves back one day. The files have no message 1042, 1044, 1045 or 1046.
//! Check E7 decodes the stored output of the C encoder program `rnx2rtcm` (all six types) and
//! checks each field whose C scale literal is not the exact power of two against the integer
//! of the frame times that literal; those values are worked out from the C source, so E7 is no
//! check of the decoders against C output.
//! E9 checks first raw GLONASS position bits and their use at `toe` in PZ-90.

mod common;
mod convbin;

use convbin::{NavValue, RINEX_VERSION, assert_gps_record, glonass_file_svh, print_bound};
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris, GroupDelay};
use rtklib2_core::sat::System;
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Options, Rtcm3Output, Rtcm3Reader};
use std::collections::BTreeMap;
use std::path::Path;

/// Metres in a kilometre: the GLONASS file holds km, km/s and km/s^2 (`src/rinex.c:2967-2987`).
const KM: f64 = 1e3;

/// One public file with its C output.
struct Case {
    /// File under `testdata/`.
    file: &'static str,
    /// Stored 2.11 GPS navigation file of the C run (t2 or g2).
    nav: &'static str,
    /// Stored 2.11 GLONASS navigation file of the same run.
    gnav: &'static str,
    /// The time of the option `-tr` of the run: year, month, day, hour, minute, second.
    time: [f64; 6],
    /// The receiver option text of the run (`-ro`).
    options: &'static str,
}

const CASES: [Case; 3] = [
    Case {
        file: "rtcm/testglo.rtcm3",
        nav: "reference/testglo_211.nav",
        gnav: "reference/testglo_211.gnav",
        time: [2009.0, 12.0, 18.0, 23.0, 7.0, 0.0],
        options: "",
    },
    Case {
        file: "rtcm/GMSD7_20121014.rtcm3",
        nav: "reference/GMSD7_20121014_211.nav",
        gnav: "reference/GMSD7_20121014_211.gnav",
        time: [2012.0, 10.0, 13.0, 23.0, 59.0, 44.0],
        options: "",
    },
    // Run o1: every 1019 and 1020 frame gives a record (19 and 19 against 15 and 12).
    Case {
        file: "rtcm/testglo.rtcm3",
        nav: "reference/testglo_211_ephall.nav",
        gnav: "reference/testglo_211_ephall.gnav",
        time: [2009.0, 12.0, 18.0, 23.0, 7.0, 0.0],
        options: "-EPHALL",
    },
];

/// The records of a file: the GPS and the GLONASS ephemerides in file order, and the numbers
/// of the ephemeris frames that gave an error.
struct Decoded {
    gps: Vec<Ephemeris>,
    glonass: Vec<GlonassEphemeris>,
    errors: Vec<u16>,
}

/// Decodes every frame of a case with a decoder that has the time of the C run.
fn decode(case: &Case) -> Decoded {
    let bytes = std::fs::read(common::testdata(case.file)).expect("test file");
    let mut reader = Rtcm3Reader::new();
    reader.push(&bytes);
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(CalendarFields::from_raw(case.time)).expect("time"));
    decoder.set_options(Rtcm3Options::from_options(case.options).expect("options"));
    let mut decoded = Decoded {
        gps: Vec::new(),
        glonass: Vec::new(),
        errors: Vec::new(),
    };
    while let Some(frame) = reader.next_frame() {
        let before = decoder.time();
        let result = decoder.decode_frame(&frame);
        if matches!(frame.number(), 1019 | 1020 | 1042 | 1044 | 1045 | 1046 | 63) {
            assert!(
                decoder.time() == before,
                "E6 an ephemeris frame changed the time of the decoder"
            );
        }
        match result {
            Ok(Rtcm3Output::Navigation(NavEvent::Ephemeris(eph))) => {
                assert!(Some(eph.ttr) == before, "E6 ttr is the time of the decoder");
                decoded.gps.push(eph);
            }
            Ok(Rtcm3Output::Navigation(NavEvent::GlonassEphemeris(eph))) => {
                decoded.glonass.push(eph);
            }
            Ok(_) => {}
            Err(_) if matches!(frame.number(), 1019 | 1020) => decoded.errors.push(frame.number()),
            Err(_) => {}
        }
    }
    decoded
}

/// The time of the first line of a record, with its print bound (one decimal of a second).
fn same_time(time: Time, printed: [f64; 6]) -> bool {
    Time::from_calendar(CalendarFields::from_raw(printed))
        .is_ok_and(|printed| (time - printed).abs() <= print_bound(1))
}

/// One value of a GLONASS record: within half a print step of the 12 digits.
#[track_caller]
fn same_glonass_value(x: f64, p: &NavValue) {
    assert!(
        convbin::nav_value_matches(x, p, convbin::NAV_DIGITS),
        "E4 a value of the GLONASS record"
    );
}

/// E1 no ephemeris frame gives an error; E2 the number of GPS records equals the number of
/// records of the C file; E3 the satellite, the time of clock and the 29 values of each GPS
/// record equal the C record in the same place (`assert_gps_record`, template (f)); E6
/// `ttr` is the time of the decoder just before the frame, and an ephemeris frame leaves
/// that time as it was (`src/rtcm3.c:873`).
#[test]
fn gps_records_equal_c_navigation_file() {
    for case in &CASES {
        let decoded = decode(case);
        assert!(decoded.errors.is_empty(), "E1 an ephemeris frame failed");
        let nav = convbin::read_nav_211(Path::new(&common::testdata(case.nav)));
        assert!(!nav.records.is_empty(), "E2 the C file has no GPS record");
        assert!(
            decoded.gps.len() == nav.records.len(),
            "E2 the number of GPS records"
        );
        for (eph, record) in decoded.gps.iter().zip(&nav.records) {
            assert!(eph.satellite.prn() == record.prn, "E3 the satellite");
            assert!(same_time(eph.toc, record.toc), "E3 the time of clock");
            assert_gps_record(eph, &record.values, eph.fit, "E3");
        }
    }
}

/// E5 the number of GLONASS records equals the number of records of the C file; E4 the slot,
/// the time of ephemeris and the 15 values of each record equal the C record in the same
/// place (template (g): `-taun`, `gamn`, `tof`, then position, velocity, acceleration and
/// one more value for each axis).
#[test]
fn glonass_records_equal_c_navigation_file() {
    for case in &CASES {
        let decoded = decode(case);
        let gnav = convbin::read_gnav_211(Path::new(&common::testdata(case.gnav)));
        assert!(!gnav.records.is_empty(), "E5 the C file has no record");
        assert!(
            decoded.glonass.len() == gnav.records.len(),
            "E5 the number of GLONASS records"
        );
        for (eph, record) in decoded.glonass.iter().zip(&gnav.records) {
            assert!(eph.satellite.prn() == record.prn, "E4 the slot");
            // The time of ephemeris of the first line is UTC (`src/rinex.c:2953-2958`).
            assert!(same_time(eph.toe.gps_to_utc(), record.toc), "E4 the toe");
            let [
                minus_taun,
                gamn,
                tof,
                pos_x,
                vel_x,
                acc_x,
                health,
                pos_y,
                vel_y,
                acc_y,
                channel,
                pos_z,
                vel_z,
                acc_z,
                age,
            ] = record.values.as_slice()
            else {
                panic!("E4 the record has 15 values");
            };
            same_glonass_value(-eph.taun, minus_taun);
            same_glonass_value(eph.gamn, gamn);
            same_glonass_value(convbin::gnav_tof_value(eph.tof), tof);
            same_glonass_value(eph.position.as_array()[0] / KM, pos_x);
            same_glonass_value(eph.velocity[0] / KM, vel_x);
            same_glonass_value(eph.acceleration[0] / KM, acc_x);
            same_glonass_value(f64::from(glonass_file_svh(eph.svh, RINEX_VERSION)), health);
            same_glonass_value(eph.position.as_array()[1] / KM, pos_y);
            same_glonass_value(eph.velocity[1] / KM, vel_y);
            same_glonass_value(eph.acceleration[1] / KM, acc_y);
            same_glonass_value(f64::from(eph.channel), channel);
            same_glonass_value(eph.position.as_array()[2] / KM, pos_z);
            same_glonass_value(eph.velocity[2] / KM, vel_z);
            same_glonass_value(eph.acceleration[2] / KM, acc_z);
            same_glonass_value(f64::from(eph.age), age);
        }
    }
}

/// E9 first `testglo` 1020 record (slot 8) keeps PZ-90 position bits at `toe`.
///
/// Signed-magnitude counts at frame bits 96, 152, 208: -28515605, -28245418,
/// 33441232. C `decode_type1020` scales by 2^-11 km then 1000 m/km
/// (`src/rtcm3.c:907`, `910`, `913`; `src/rtklib.h:536`). First record of
/// `testdata/reference/testglo_211.gnav` confirms counts at coded step; decimal
/// text is rounded. At `toe`, C `geph2pos` copies position without orbit step
/// (`src/ephemeris.c:372-380`).
#[test]
fn glonass_position_bits_at_toe() {
    const SLOT: u8 = 8;
    const POSITION_BITS: [u64; 3] = [
        0xc16a_8ea6_6820_0000,
        0xc16a_4e3b_8040_0000,
        0x416f_2502_d200_0000,
    ];
    let decoded = decode(&CASES[0]);
    let eph = decoded.glonass.first().expect("E9 first GLONASS record");
    assert_eq!(eph.satellite.prn(), SLOT, "E9 GLONASS slot");
    assert_eq!(
        eph.position.into_array().map(f64::to_bits),
        POSITION_BITS,
        "E9 raw PZ-90 position bits"
    );
    assert_eq!(
        eph.position(eph.toe)
            .position
            .into_array()
            .map(f64::to_bits),
        POSITION_BITS,
        "E9 PZ-90 position bits at toe"
    );
}

/// The stored output of the C program `rnx2rtcm` with every ephemeris message type (run e1
/// of the section of `rnx2rtcm` in `testdata/reference/commands.txt`).
const RNX2RTCM_FILE: &str = "reference/rnx2rtcm_eph.rtcm3";
/// A time of the decoder on the day of the RINEX input of that run.
const RNX2RTCM_TIME: [f64; 6] = [2026.0, 10.0, 27.0, 0.0, 0.0, 0.0];
/// The frames of each message number of that file, as the C run prints them (same section).
const RNX2RTCM_FRAMES: [(u16, usize); 6] = [
    (1019, 185),
    (1020, 450),
    (1042, 458),
    (1044, 132),
    (1045, 1059),
    (1046, 1164),
];
/// The text of C `SC2RAD` (`src/rtklib.h:90`).
const SC2RAD_TEXT: &str = "3.1415926535898";

/// The C texts of the scales that the six decoders use (`src/rtklib.h:548-557`,
/// `src/rtcm3.c:61-65`).
const C_P2_32: (&str, i32) = ("2.328306436538696E-10", -32);
const C_P2_33: (&str, i32) = ("1.164153218269348E-10", -33);
const C_P2_34: (&str, i32) = ("5.820766091346740E-11", -34);
const C_P2_40: (&str, i32) = ("9.094947017729280E-13", -40);
const C_P2_43: (&str, i32) = ("1.136868377216160E-13", -43);
const C_P2_46: (&str, i32) = ("1.421085471520200E-14", -46);
const C_P2_55: (&str, i32) = ("2.775557561562891E-17", -55);
const C_P2_59: (&str, i32) = ("1.734723475976810E-18", -59);
const C_P2_66: (&str, i32) = ("1.355252715606880E-20", -66);

/// The C readers of a field: `getbitu`, `getbits` (`src/rtkcmn.c:848`, `855`) and `getbitg`
/// (`src/rtcm3.c:192-196`).
enum Reader {
    Unsigned,
    Signed,
    SignMagnitude,
}

/// A scaled field: the C index `i` in the frame (the 24 bits of the header count, as in
/// `rtcm->buff`), the width, the reader, the C text of the scale and the power of two of that
/// text, whether C then multiplies by `SC2RAD`, and the value in the record.
struct Field {
    at: usize,
    bits: usize,
    reader: Reader,
    scale: (&'static str, i32),
    semicircle: bool,
    get: fn(&NavEvent) -> f64,
}

fn kepler(event: &NavEvent) -> &Ephemeris {
    match event {
        NavEvent::Ephemeris(eph) => eph,
        _ => panic!("E7 not a Kepler record"),
    }
}

fn galileo_delay(event: &NavEvent, second: bool) -> f64 {
    match kepler(event).group_delay {
        GroupDelay::Galileo { e1_e5a, e1_e5b } => {
            if second {
                e1_e5b
            } else {
                e1_e5a
            }
        }
        _ => panic!("E7 not a Galileo group delay"),
    }
}

/// A field with the reader `Signed` and a scale in semi-circles.
fn rad(at: usize, bits: usize, get: fn(&NavEvent) -> f64) -> Field {
    Field {
        at,
        bits,
        reader: Reader::Signed,
        scale: C_P2_43,
        semicircle: true,
        get,
    }
}

/// A field with the reader `Signed` and no semi-circle.
fn signed(at: usize, bits: usize, scale: (&'static str, i32), get: fn(&NavEvent) -> f64) -> Field {
    Field {
        at,
        bits,
        reader: Reader::Signed,
        scale,
        semicircle: false,
        get,
    }
}

/// The eccentricity: 32 unsigned bits, scale `P2_33`.
fn eccentricity(at: usize) -> Field {
    Field {
        at,
        bits: 32,
        reader: Reader::Unsigned,
        scale: C_P2_33,
        semicircle: false,
        get: |e| kepler(e).e,
    }
}

/// The fields of a message number whose C scale literal is not the exact power of two, with
/// the C index of each (`src/rtcm3.c:820-841`, `916`, `1237-1256`, `1315-1335`, `1394-1415`,
/// `1472-1493`).
fn fields_of(number: u16) -> Vec<Field> {
    let idot: fn(&NavEvent) -> f64 = |e| kepler(e).idot;
    let deln: fn(&NavEvent) -> f64 = |e| kepler(e).deln;
    let omgd: fn(&NavEvent) -> f64 = |e| kepler(e).omgd;
    let galileo = |idot_at, f2_at, f1_at, f0_at, deln_at, e_at, omgd_at| {
        vec![
            rad(idot_at, 14, idot),
            signed(f2_at, 6, C_P2_59, |e| kepler(e).f2),
            signed(f1_at, 21, C_P2_46, |e| kepler(e).f1),
            signed(f0_at, 31, C_P2_34, |e| kepler(e).f0),
            rad(deln_at, 16, deln),
            eccentricity(e_at),
            rad(omgd_at, 24, omgd),
        ]
    };
    match number {
        1019 => vec![
            rad(58, 14, idot),
            signed(96, 8, C_P2_55, |e| kepler(e).f2),
            signed(104, 16, C_P2_43, |e| kepler(e).f1),
            rad(168, 16, deln),
            eccentricity(232),
            rad(472, 24, omgd),
        ],
        1044 => vec![
            signed(56, 8, C_P2_55, |e| kepler(e).f2),
            signed(64, 16, C_P2_43, |e| kepler(e).f1),
            rad(126, 16, deln),
            eccentricity(190),
            rad(430, 24, omgd),
            rad(454, 14, idot),
        ],
        1045 | 1046 => {
            let mut fields = galileo(72, 100, 106, 127, 174, 238, 476);
            fields.push(signed(500, 10, C_P2_32, |e| galileo_delay(e, false)));
            if number == 1046 {
                fields.push(signed(510, 10, C_P2_32, |e| galileo_delay(e, true)));
            }
            fields
        }
        1042 => vec![
            rad(59, 14, idot),
            signed(95, 11, C_P2_66, |e| kepler(e).f2),
            signed(128, 24, C_P2_33, |e| kepler(e).f0),
            rad(175, 16, deln),
            eccentricity(241),
            rad(490, 24, omgd),
        ],
        1020 => vec![Field {
            at: 241,
            bits: 11,
            reader: Reader::SignMagnitude,
            scale: C_P2_40,
            semicircle: false,
            get: |e| match e {
                NavEvent::GlonassEphemeris(eph) => eph.gamn,
                _ => panic!("E7 not a GLONASS record"),
            },
        }],
        _ => panic!("E7 frame {number} is not an ephemeris message"),
    }
}

/// The integer of a field as C reads it, as `f64`.
fn raw_of(bytes: &[u8], field: &Field) -> f64 {
    let bit = |k: usize| u64::from(common::bit_of(bytes, field.at + k));
    let value = |from: usize| (from..field.bits).fold(0_u64, |acc, k| (acc << 1) | bit(k));
    match field.reader {
        Reader::Unsigned => value(0) as f64,
        Reader::Signed => {
            let low = value(0) as f64;
            if bit(0) == 1 {
                low - 2.0_f64.powi(field.bits as i32)
            } else {
                low
            }
        }
        Reader::SignMagnitude => {
            let magnitude = value(1) as f64;
            if bit(0) == 1 { -magnitude } else { magnitude }
        }
    }
}

/// E7 each field of every ephemeris frame of the stored `rnx2rtcm` output whose C scale
/// literal is not the exact power of two (`P2_32`, `P2_33`, `P2_34`, `P2_40`, `P2_43`,
/// `P2_46`, `P2_55`, `P2_59`, `P2_66`) equals the integer of the frame times the value of that
/// literal, and for a semi-circle times `SC2RAD`, in the order of C (`src/rtcm3.c:820-841`,
/// `916`, `1237-1256`, `1315-1335`, `1394-1415`, `1472-1493`), bit for bit; the fields with an
/// exact literal are not read. The expected value is worked out from the C source (the C
/// texts of the scales), not printed by a C run. A new decoder for each frame gives each frame
/// its record (the decoder keeps no older record). The counts of fields that the exact power
/// of two changes show that the file tells the two apart; `f2` of 1019, 1044 and 1042 is 0 in
/// every frame, so the unit tests of `rtcm3::eph` check `P2_55` and `P2_66`.
#[test]
fn scale_fields_have_the_bits_of_the_c_literals() {
    let bytes = common::read_bytes(RNX2RTCM_FILE);
    let (frames, _) = common::read_rtcm3_frames(&bytes, bytes.len());
    let sc2rad: f64 = SC2RAD_TEXT.parse().unwrap();
    let mut counts: BTreeMap<u16, (usize, usize)> = BTreeMap::new();
    for frame in &frames {
        let number = frame.number();
        let mut decoder = Rtcm3Decoder::new();
        decoder
            .set_time(Time::from_calendar(CalendarFields::from_raw(RNX2RTCM_TIME)).expect("time"));
        let event = match decoder.decode_frame(frame) {
            Ok(Rtcm3Output::Navigation(event)) => event,
            _ => panic!("E7 frame {number} gave no record"),
        };
        let frame_bytes = frame.to_bytes();
        let entry = counts.entry(number).or_default();
        entry.0 += 1;
        for field in fields_of(number) {
            let raw = raw_of(&frame_bytes, &field);
            let (text, power) = field.scale;
            let mut expected = raw * text.parse::<f64>().unwrap();
            let mut exact_power = raw * 2.0_f64.powi(power);
            if field.semicircle {
                expected *= sc2rad;
                exact_power *= sc2rad;
            }
            let got = (field.get)(&event);
            assert!(
                got.to_bits() == expected.to_bits(),
                "E7 message {number}, field at {}",
                field.at
            );
            if exact_power.to_bits() != expected.to_bits() {
                entry.1 += 1;
            }
        }
    }
    let frames_of: Vec<(u16, usize)> = counts.iter().map(|(n, c)| (*n, c.0)).collect();
    assert!(
        frames_of == RNX2RTCM_FRAMES,
        "E7 the frames of each message"
    );
    let changed: Vec<(u16, usize)> = counts.iter().map(|(n, c)| (*n, c.1)).collect();
    assert!(
        changed
            == [
                (1019, 860),
                (1020, 282),
                (1042, 2217),
                (1044, 477),
                (1045, 7435),
                (1046, 9312)
            ],
        "E7 the file tells the literal from the power"
    );
}

/// The stored list of the Galileo records of the C run with `-EPHALL -GALINAV` (o2): one
/// record per line, see `testdata/reference/commands.txt`.
const INAV_LIST: &str = "reference/rnx2rtcm_eph_inav_e.txt";
/// The same for the run with `-GALFNAV` (o3).
const FNAV_LIST: &str = "reference/rnx2rtcm_eph_fnav_e.txt";

/// A line of a Galileo list: the satellite text, the time of clock and two numbers that the
/// C file prints in the D19.12 format.
struct ListedRecord {
    satellite: String,
    toc: [f64; 6],
    iodnav: i32,
    source: i32,
}

/// The value of a D19.12 text (`.330000000000D+02`), a whole number here.
fn whole_number(text: &str) -> i32 {
    let value: f64 = text
        .trim()
        .replace('D', "E")
        .parse()
        .expect("D format number");
    assert!(value.fract() == 0.0, "E8 a number of the list is whole");
    value as i32
}

/// The lines of a list: 61 characters each (columns 1 to 3 satellite, 5 to 23 the time of
/// clock, 24 to 42 the IODnav, 43 to 61 the data source).
fn read_list(file: &str) -> Vec<ListedRecord> {
    let bytes = common::read_bytes(file);
    let text = String::from_utf8(bytes).expect("ASCII list");
    text.lines()
        .map(|line| {
            assert!(line.len() == 61, "E8 a list line has 61 characters");
            let mut toc = [0.0; 6];
            for (value, field) in toc.iter_mut().zip(line[4..23].split_whitespace()) {
                *value = field.parse().expect("time field");
            }
            ListedRecord {
                satellite: line[..3].to_owned(),
                toc,
                iodnav: whole_number(&line[23..42]),
                source: whole_number(&line[42..61]),
            }
        })
        .collect()
}

/// The Galileo records of the file of `rnx2rtcm` for the receiver options `options`.
fn galileo_records(options: &str) -> Vec<Ephemeris> {
    let bytes = common::read_bytes(RNX2RTCM_FILE);
    let (frames, _) = common::read_rtcm3_frames(&bytes, bytes.len());
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(Time::from_calendar(CalendarFields::from_raw(RNX2RTCM_TIME)).expect("time"));
    decoder.set_options(Rtcm3Options::from_options(options).expect("options"));
    let mut records = Vec::new();
    for frame in &frames {
        if let Ok(Rtcm3Output::Navigation(NavEvent::Ephemeris(eph))) = decoder.decode_frame(frame)
            && eph.satellite.system() == System::Galileo
        {
            records.push(eph);
        }
    }
    records
}

/// E8 the Galileo records of the decoder with `-EPHALL -GALINAV` (only 1046, every frame)
/// and with `-GALFNAV` (only 1045) equal the records of the C runs o2 and o3: the same
/// count (the lists are not empty), and for each record in the same place the satellite, the
/// time of clock to the second, the IODnav and the data source (`code`; 517 for I/NAV, 258
/// for F/NAV, `src/rtcm3.c` lines 1369 and 1450).
#[test]
fn galileo_options_equal_c_records() {
    for (options, list) in [("-EPHALL -GALINAV", INAV_LIST), ("-GALFNAV", FNAV_LIST)] {
        let listed = read_list(list);
        assert!(!listed.is_empty(), "E8 the C list of {options} is empty");
        let records = galileo_records(options);
        assert!(
            records.len() == listed.len(),
            "E8 the number of Galileo records of {options}"
        );
        for (eph, line) in records.iter().zip(&listed) {
            assert!(
                eph.satellite.to_string() == line.satellite,
                "E8 the satellite"
            );
            assert!(same_time(eph.toc, line.toc), "E8 the time of clock");
            assert!(eph.iode == line.iodnav, "E8 the IODnav");
            assert!(eph.code == line.source, "E8 the data source");
        }
    }
}
