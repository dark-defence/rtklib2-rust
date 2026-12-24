//! RINEX 2.11 and 3.05 navigation tables: 12 significant decimal digits;
//! ionosphere headers have four. Binary fractions here have short exact decimal
//! forms. Integer sqrt(A) squares exactly. GLONASS data use exact km units.
//! Version 2 omits GLONASS extended health, flags, accuracy and L2 delay.

use super::{
    ephemeris::{glonass, kepler},
    runner::check,
};
use rtklib2_core::atmos::Klobuchar;
use rtklib2_core::coord::EcefPosition;
use rtklib2_core::ephemeris::{Ephemeris, GroupDelay, SbasEphemeris};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::time::Time;
use rtklib2_formats::rinex::{
    NavFileKind, NavHeader, read_nav, write_ephemeris, write_glonass_ephemeris, write_nav_header,
    write_sbas_ephemeris,
};

fn assert_kepler(input: &Ephemeris, output: &Ephemeris, q: i32) {
    assert_eq!(
        (
            output.satellite,
            output.iode,
            output.week,
            output.sva,
            output.svh
        ),
        (
            input.satellite,
            input.iode,
            input.week,
            input.sva,
            input.svh
        )
    );
    assert_eq!(
        (output.toe, output.toc, output.ttr),
        (input.toe, input.toc, input.ttr)
    );
    assert_eq!(
        [
            output.a,
            output.e,
            output.i0,
            output.m0,
            output.crc,
            output.toes,
            output.f0,
            output.f1,
            output.f2
        ],
        [
            input.a, input.e, input.i0, input.m0, input.crc, input.toes, input.f0, input.f1,
            input.f2
        ]
    );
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
            output.cis
        ],
        [0.0; 10]
    );
    assert_eq!(output.code, input.code);
    match (input.satellite.system(), output.group_delay) {
        (System::Gps | System::Qzss, GroupDelay::Tgd(tgd)) => {
            assert_eq!(tgd, f64::from(q) / 128.0);
            assert_eq!(
                (output.iodc, output.flag, output.fit),
                (input.iodc, input.flag, input.fit)
            );
        }
        (System::Galileo, GroupDelay::Galileo { e1_e5a, e1_e5b }) => {
            assert_eq!(
                (e1_e5a, e1_e5b),
                (f64::from(q) / 128.0, -f64::from(q) / 256.0)
            );
            assert_eq!(output.iodc, 0);
        }
        (System::BeiDou, GroupDelay::BeiDou { tgd1, tgd2 }) => {
            assert_eq!((tgd1, tgd2), (f64::from(q) / 128.0, -f64::from(q) / 256.0));
            assert_eq!(output.iodc, input.iodc);
        }
        (System::Navic, GroupDelay::Tgd(tgd)) => {
            assert_eq!(tgd, f64::from(q) / 128.0);
            assert_eq!((output.iodc, output.flag), (0, 0));
        }
        _ => panic!("navigation group delay"),
    }
}

#[test]
fn kepler_navigation_files_keep_exact_decimal_subset() {
    check(
        16,
        0x726e_786e,
        (1_i32..32, 1_i32..32, 1_u8..21),
        |(q, issue, prn)| {
            for version in [211, 305] {
                let numbers: &[u16] = if version == 211 {
                    &[1019]
                } else {
                    &[1019, 1044, 1042, 1045, 1046]
                };
                let mut records: Vec<_> = numbers
                    .iter()
                    .map(|&number| {
                        let mut record = kepler(number, q, issue, prn, q as u32);
                        record.a = f64::from((5000 + q).pow(2));
                        record.e = f64::from(q) / 1024.0;
                        record.i0 = f64::from(q) / 8.0;
                        record.m0 = -f64::from(q) / 8.0;
                        record.crc = f64::from(q) / 4.0;
                        record.f0 = f64::from(q) / 128.0;
                        record.f1 = -f64::from(q) / 256.0;
                        record.f2 = f64::from(q) / 512.0;
                        record.group_delay = match record.satellite.system() {
                            System::Galileo => GroupDelay::Galileo {
                                e1_e5a: f64::from(q) / 128.0,
                                e1_e5b: -f64::from(q) / 256.0,
                            },
                            System::BeiDou => GroupDelay::BeiDou {
                                tgd1: f64::from(q) / 128.0,
                                tgd2: -f64::from(q) / 256.0,
                            },
                            _ => GroupDelay::Tgd(f64::from(q) / 128.0),
                        };
                        record
                    })
                    .collect();
                if version == 305 {
                    let mut navic = records[0].clone();
                    navic.satellite = Satellite::new(System::Navic, 1 + prn % 7).unwrap();
                    navic.iodc = 0;
                    navic.code = 0;
                    navic.flag = 0;
                    navic.fit = 0.0;
                    records.push(navic);
                }
                let ionosphere = Klobuchar {
                    alpha: [f64::from(q) / 4.0, -f64::from(q) / 4.0, 0.5, -0.5],
                    beta: [f64::from(q) * 1000.0, 10_000.0, 20_000.0, 0.0],
                };
                let mut header = NavHeader::new(version, NavFileKind::Mixed);
                header.systems = records.iter().map(|e| e.satellite.system()).collect();
                header.ionosphere.gps = Some(ionosphere);
                let qzss = Klobuchar {
                    alpha: ionosphere.beta,
                    beta: ionosphere.alpha,
                };
                header.ionosphere.qzss = Some(qzss);
                let mut text = String::new();
                assert!(write_nav_header(&mut text, &header).unwrap());
                for record in &records {
                    assert!(write_ephemeris(&mut text, &header, record).unwrap());
                }
                let output = read_nav(text.as_bytes()).unwrap();
                assert_eq!(output.ephemerides().len(), records.len());
                assert_eq!(output.klobuchar(), Some(&ionosphere));
                // The lines of QZSS exist from RINEX 3.02 on.
                let written = (version == 305).then_some(&qzss);
                assert_eq!(output.qzss_klobuchar(), written);
                for input in &records {
                    let record = output
                        .ephemerides()
                        .iter()
                        .find(|e| e.satellite == input.satellite && e.code == input.code)
                        .unwrap();
                    assert_kepler(input, record, q);
                }
            }
            Ok(())
        },
    );
}

#[test]
fn glonass_and_sbas_navigation_keep_versioned_projection() {
    check(
        16,
        0x6765_6f6e,
        (1_i32..32, -7_i32..7, 0_u32..16),
        |(q, channel, health)| {
            for version in [211, 305] {
                let mut input = glonass(7, channel, q, health, q);
                input.position =
                    EcefPosition::from_raw([q * 1000, -q * 2000, q * 500].map(f64::from));
                input.velocity = [q * 1000, -q * 500, q * 250].map(|v| f64::from(v) / 8.0);
                input.acceleration = [q * 1000, -q * 500, 0].map(|v| f64::from(v) / 16.0);
                input.taun = f64::from(q) / 128.0;
                input.gamn = -f64::from(q) / 256.0;
                input.dtaun = Some(f64::from(q) / 512.0);
                let mut header = NavHeader::new(version, NavFileKind::Glonass);
                header.systems = vec![System::Glonass];
                let mut text = String::new();
                assert!(write_nav_header(&mut text, &header).unwrap());
                assert!(write_glonass_ephemeris(&mut text, &header, &input).unwrap());
                let output = read_nav(text.as_bytes()).unwrap();
                assert_eq!(output.glonass_ephemerides().len(), 1);
                let record = &output.glonass_ephemerides()[0];
                assert_eq!(
                    (record.satellite, record.iode, record.channel, record.age),
                    (input.satellite, 48, channel, input.age)
                );
                assert_eq!((record.toe, record.tof), (input.toe, input.tof));
                assert_eq!(
                    (record.position, record.velocity, record.acceleration),
                    (input.position, input.velocity, input.acceleration)
                );
                assert_eq!((record.taun, record.gamn), (input.taun, input.gamn));
                assert_eq!(record.svh, if version == 211 { health & 1 } else { health });
                assert_eq!(
                    (record.flags, record.sva, record.dtaun),
                    if version == 211 {
                        (None, None, None)
                    } else {
                        (Some(q), Some(5), input.dtaun)
                    }
                );

                let t0 = Time::from_gps_week(2400, 100_000.0).unwrap();
                let sbas = SbasEphemeris {
                    satellite: Satellite::new(System::Sbas, 120).unwrap(),
                    t0,
                    tof: t0 + 30.0,
                    sva: (q % 15) as u8,
                    svh: health,
                    position: input.position,
                    velocity: input.velocity,
                    acceleration: input.acceleration,
                    af0: f64::from(q) / 128.0,
                    af1: -f64::from(q) / 256.0,
                };
                let mut header = NavHeader::new(version, NavFileKind::Sbas);
                header.systems = vec![System::Sbas];
                let mut text = String::new();
                assert!(write_nav_header(&mut text, &header).unwrap());
                assert!(write_sbas_ephemeris(&mut text, &header, &sbas).unwrap());
                let output = read_nav(text.as_bytes()).unwrap();
                assert_eq!(output.sbas_ephemerides().len(), 1);
                let record = &output.sbas_ephemerides()[0];
                assert_eq!(
                    (
                        record.satellite,
                        record.t0,
                        record.tof,
                        record.sva,
                        record.svh
                    ),
                    (sbas.satellite, t0, t0 + 30.0, sbas.sva, health)
                );
                assert_eq!(
                    (record.position, record.velocity, record.acceleration),
                    (sbas.position, sbas.velocity, sbas.acceleration)
                );
                assert_eq!((record.af0, record.af1), (sbas.af0, sbas.af1));
            }
            Ok(())
        },
    );
}
