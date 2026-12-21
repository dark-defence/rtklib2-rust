//! RTCM 10403.3 broadcast ephemerides. Integer representatives in field units:
//! angle 2^-31 semicircle, eccentricity 2^-33, sqrt(A) 2^-19 sqrt(m).
//! Kepler inputs vary `crc`, orbit, clock, issue, health and group delay.

use super::{field_units, runner::check, transmitted};
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris, GroupDelay};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Encoder, Rtcm3Output};
use std::f64::consts::PI;

pub(super) fn kepler(number: u16, q: i32, issue: i32, prn: u8, health: u32) -> Ephemeris {
    let (system, clock_power) = match number {
        1019 => (System::Gps, -31),
        1044 => (System::Qzss, -31),
        1042 => (System::BeiDou, -33),
        1045 | 1046 => (System::Galileo, -34),
        _ => unreachable!(),
    };
    let satellite = Satellite::new(
        system,
        if system == System::Qzss {
            193 + prn % 7
        } else {
            prn
        },
    )
    .unwrap();
    let week = if system == System::BeiDou { 1000 } else { 2400 };
    // Multiples of 720 s fit GPS/QZSS 16 s, Galileo 60 s and BeiDou 8 s.
    let toc_seconds = f64::from(issue * 720);
    let toes = toc_seconds + 720.0;
    let at = |s| {
        if system == System::BeiDou {
            Time::from_bdt_week(week, s).unwrap().bdt_to_gps()
        } else {
            Time::from_gps_week(week, s).unwrap()
        }
    };
    let delay = f64::from(q) * 2_f64.powi(-31);
    let group_delay = match system {
        System::Galileo => GroupDelay::Galileo {
            e1_e5a: f64::from(q) * 2_f64.powi(-32),
            e1_e5b: -f64::from(q) * 2_f64.powi(-32),
        },
        System::BeiDou => GroupDelay::BeiDou {
            tgd1: f64::from(q) * 1e-10,
            tgd2: -f64::from(q) * 1e-10,
        },
        _ => GroupDelay::Tgd(delay),
    };
    let sqrt_a = 5153.0 + f64::from(q) * 2_f64.powi(-19);
    Ephemeris {
        satellite,
        iode: issue,
        iodc: issue,
        sva: (issue % 15) as u8,
        svh: match number {
            1045 => (health & 7) << 3,
            1046 => (health & 7) | ((health & 7) << 6),
            1042 => health & 1,
            _ => health & 63,
        },
        week,
        code: match number {
            1045 => 258,
            1046 => 517,
            1042 => 0,
            _ => 1,
        },
        flag: if number == 1044 {
            1
        } else if number == 1019 {
            (health & 1) as i32
        } else {
            0
        },
        toe: at(toes),
        toc: at(toc_seconds),
        ttr: at(toes),
        a: sqrt_a * sqrt_a,
        e: f64::from(q.unsigned_abs()) * 2_f64.powi(-33),
        i0: f64::from(q) * 2_f64.powi(-31) * PI,
        omg0: 0.0,
        omg: 0.0,
        m0: -f64::from(q) * 2_f64.powi(-31) * PI,
        deln: 0.0,
        omgd: 0.0,
        idot: 0.0,
        crc: f64::from(q) * 2_f64.powi(if number == 1042 { -6 } else { -5 }),
        crs: 0.0,
        cuc: 0.0,
        cus: 0.0,
        cic: 0.0,
        cis: 0.0,
        toes,
        fit: if number == 1044 { 2.0 } else { 4.0 },
        f0: f64::from(q) * 2_f64.powi(clock_power),
        f1: 0.0,
        f2: 0.0,
        group_delay,
    }
}

fn assert_kepler_projection(q: i32, issue: i32, prn: u8, health: u32) {
    for number in [1019, 1042, 1044, 1045, 1046] {
        let input = kepler(number, q, issue, prn, health);
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_ephemeris(input.clone());
        let frame = transmitted(encoder.encode(number, false).unwrap());
        assert_eq!(frame.number(), number);
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(input.ttr);
        let Rtcm3Output::Navigation(NavEvent::Ephemeris(output)) =
            decoder.decode_frame(&frame).unwrap()
        else {
            panic!("Kepler output for {number}");
        };
        assert_eq!(output.satellite, input.satellite);
        assert_eq!(
            (output.iode, output.iodc, output.week),
            (issue, issue, input.week)
        );
        assert_eq!(
            (output.toe, output.toc, output.ttr),
            (input.toe, input.toc, input.ttr)
        );
        assert_eq!(
            (output.sva, output.svh, output.code, output.flag),
            (input.sva, input.svh, input.code, input.flag)
        );
        assert_eq!((output.a, output.toes), (input.a, input.toes));
        let clock_step = 2_f64.powi(match number {
            1042 => -33,
            1045 | 1046 => -34,
            _ => -31,
        });
        let radius_step = 2_f64.powi(if number == 1042 { -6 } else { -5 });
        assert_eq!(
            field_units(output.e, 2_f64.powi(-33)),
            i64::from(q.unsigned_abs())
        );
        assert_eq!(field_units(output.i0, PI * 2_f64.powi(-31)), i64::from(q));
        assert_eq!(field_units(output.m0, PI * 2_f64.powi(-31)), -i64::from(q));
        assert_eq!(field_units(output.crc, radius_step), i64::from(q));
        assert_eq!(field_units(output.f0, clock_step), i64::from(q));
        assert_eq!(
            [
                output.omg0,
                output.omg,
                output.deln,
                output.omgd,
                output.idot,
                output.crs,
                output.cuc,
                output.cus,
                output.cic,
                output.cis,
                output.f1,
                output.f2
            ],
            [0.0; 12]
        );
        match (number, output.group_delay) {
            (1019 | 1044, GroupDelay::Tgd(delay)) => {
                assert_eq!(field_units(delay, 2_f64.powi(-31)), i64::from(q))
            }
            (1045 | 1046, GroupDelay::Galileo { e1_e5a, e1_e5b }) => {
                assert_eq!(field_units(e1_e5a, 2_f64.powi(-32)), i64::from(q));
                assert_eq!(
                    field_units(e1_e5b, 2_f64.powi(-32)),
                    if number == 1046 { -i64::from(q) } else { 0 }
                );
            }
            (1042, GroupDelay::BeiDou { tgd1, tgd2 }) => {
                assert_eq!(field_units(tgd1, 1e-10), i64::from(q));
                assert_eq!(field_units(tgd2, 1e-10), -i64::from(q));
            }
            _ => panic!("group delay variant for {number}"),
        }
        if matches!(number, 1019 | 1044) {
            assert_eq!(output.fit, input.fit);
        }
    }
}

#[test]
fn kepler_messages_keep_representable_projection() {
    check(
        16,
        0x6570_6865,
        (-31_i32..=31, 1_i32..32, 1_u8..21, 0_u32..64),
        |(q, issue, prn, health)| {
            assert_kepler_projection(q, issue, prn, health);
            Ok(())
        },
    );
}

#[test]
fn signed_unit_ephemeris_fields_survive_decimal_scales() {
    assert_kepler_projection(-1, 1, 1, 0);
}

// GLONASS ICD fields: 2^-11 km, 2^-20 km/s, 2^-30 km/s^2;
// clock 2^-30 s, drift 2^-40. UTC+3 h epoch 12:00 has Tb = 48.
pub(super) fn glonass(prn: u8, channel: i32, q: i32, health: u32, flags: i32) -> GlonassEphemeris {
    let toe = Time::from_calendar(CalendarFields::from_raw([2024.0, 6.0, 1.0, 9.0, 0.0, 0.0]))
        .unwrap()
        .utc_to_gps();
    GlonassEphemeris {
        satellite: Satellite::new(System::Glonass, prn).unwrap(),
        iode: 48,
        channel,
        svh: health,
        sva: Some(5),
        age: 7,
        flags: Some(flags),
        toe,
        tof: toe + 30.0,
        position: EcefPosition::from_raw(
            [q, -q, q + 1].map(|u| f64::from(u) * 1000.0 * 2_f64.powi(-11)),
        ),
        velocity: [q, -q, q + 1].map(|u| f64::from(u) * 1000.0 * 2_f64.powi(-20)),
        acceleration: [1, -1, 0].map(|u| f64::from(u) * 1000.0 * 2_f64.powi(-30)),
        taun: f64::from(q) * 2_f64.powi(-30),
        gamn: f64::from(q % 1000) * 2_f64.powi(-40),
        dtaun: Some(2_f64.powi(-30)),
    }
}

fn assert_glonass_projection(prn: u8, channel: i32, q: i32, health: u32, flags: i32) {
    let input = glonass(prn, channel, q, health, flags);
    let mut encoder = Rtcm3Encoder::new();
    encoder.set_glonass_ephemeris(input.clone());
    let frame = transmitted(encoder.encode(1020, false).unwrap());
    assert_eq!(frame.number(), 1020);
    let mut decoder = Rtcm3Decoder::new();
    decoder.set_time(input.tof);
    let Rtcm3Output::Navigation(NavEvent::GlonassEphemeris(output)) =
        decoder.decode_frame(&frame).unwrap()
    else {
        panic!("GLONASS output");
    };
    assert_eq!(
        (output.satellite, output.iode, output.channel, output.svh),
        (input.satellite, 48, channel, health)
    );
    assert_eq!(
        (output.sva, output.age, output.flags),
        (Some(5), 7, Some(flags))
    );
    assert_eq!((output.toe, output.tof), (input.toe, input.tof));
    for (values, power, expected) in [
        (output.position.into_array(), -11, [q, -q, q + 1]),
        (output.velocity, -20, [q, -q, q + 1]),
        (output.acceleration, -30, [1, -1, 0]),
    ] {
        assert_eq!(
            values.map(|v| field_units(v, 1000.0 * 2_f64.powi(power))),
            expected.map(i64::from)
        );
    }
    assert_eq!(field_units(output.taun, 2_f64.powi(-30)), i64::from(q));
    assert_eq!(
        field_units(output.gamn, 2_f64.powi(-40)),
        i64::from(q % 1000)
    );
    assert_eq!(field_units(output.dtaun.unwrap(), 2_f64.powi(-30)), 1);
}

#[test]
fn glonass_message_keeps_sign_magnitude_and_flags() {
    check(
        16,
        0x676c_6f6e,
        (1_u8..25, -7_i32..7, -1000_i32..1000, 0_u32..16, 0_i32..512),
        |(prn, channel, q, health, flags)| {
            assert_glonass_projection(prn, channel, q, health, flags);
            Ok(())
        },
    );
}

#[test]
fn glonass_unit_clock_survives_decimal_scale() {
    assert_glonass_projection(1, 0, 1, 0, 0);
}

pub(super) fn seed_channels(decoder: &mut Rtcm3Decoder, satellites: &[Satellite], channel: i32) {
    for satellite in satellites {
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_glonass_ephemeris(glonass(satellite.prn(), channel, 1, 0, 0));
        assert!(matches!(
            decoder
                .decode_frame(&transmitted(encoder.encode(1020, false).unwrap()))
                .unwrap(),
            Rtcm3Output::Navigation(_)
        ));
    }
}
