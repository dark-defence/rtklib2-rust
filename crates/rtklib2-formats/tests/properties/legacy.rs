//! RTCM 10403.3 legacy observations: 0.02 m code, 0.0005 m phase,
//! 0.25 dB-Hz CNR. GPS ambiguity is 1 ms; GLONASS ambiguity is 2 ms.
//! Phase residual stays below 10 m, far from 1500-cycle ambiguity rollover.
//! Odd message numbers decode headers only; independent wire reads still check data.

use super::{field_units, rtcm3_encoding::legacy_fields, runner::check, transmitted};
use rtklib2_core::consts::CLIGHT;
use rtklib2_core::obs::{ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Encoder, Rtcm3Output};

const CODE_STEP: f64 = 0.02;
const PHASE_STEP: f64 = 0.0005;
const CNR_STEP: f64 = 0.25;
const LIGHT_MILLISECOND: f64 = 299_792.458;
const NUMBERS: [u16; 8] = [1001, 1002, 1003, 1004, 1009, 1010, 1011, 1012];

#[test]
fn every_legacy_message_keeps_header_and_representable_data() {
    check(
        16,
        0x6c65_6761,
        (
            0_u16..=4095,
            200_000_i32..300_000,
            1_i32..20_000,
            -1000_i32..1001,
            80_i32..220,
            0_i32..4,
        ),
        |(station, code, phase, difference, cnr, quarter)| {
            for number in NUMBERS {
                let glonass = number >= 1009;
                let dual = matches!(number, 1003 | 1004 | 1011 | 1012);
                let full = number % 2 == 0;
                let system = if glonass {
                    System::Glonass
                } else {
                    System::Gps
                };
                let ambiguity_unit = LIGHT_MILLISECOND * if glonass { 2.0 } else { 1.0 };
                let frequencies = if glonass {
                    [1_602_000_000.0, 1_246_000_000.0]
                } else {
                    [1_575_420_000.0, 1_227_600_000.0]
                };
                let codes = [Code::L1C, if glonass { Code::L2C } else { Code::L2W }];
                let time = Time::from_gps_week(2400, 100_000.0 + f64::from(quarter) / 4.0).unwrap();
                let satellites: Vec<_> = (1_u8..=2)
                    .map(|prn| {
                        let p =
                            50.0 * ambiguity_unit + f64::from(code + i32::from(prn)) * CODE_STEP;
                        SatObs {
                            satellite: Satellite::new(system, prn).unwrap(),
                            signals: codes
                                .iter()
                                .enumerate()
                                .map(|(slot, &code)| SignalObs {
                                    code,
                                    source_slot: Some(slot),
                                    pseudorange: Some(
                                        p + if slot == 1 {
                                            f64::from(difference) * CODE_STEP
                                        } else {
                                            0.0
                                        },
                                    ),
                                    phase: Some(
                                        (p + f64::from(phase) * PHASE_STEP) * frequencies[slot]
                                            / CLIGHT,
                                    ),
                                    doppler: None,
                                    snr: Some(f64::from(cnr) * CNR_STEP),
                                    lli: 0,
                                    ..SignalObs::new(code)
                                })
                                .collect(),
                        }
                    })
                    .collect();
                let mut encoder = Rtcm3Encoder::new();
                encoder.set_station_id(station).unwrap();
                if glonass {
                    for satellite in &satellites {
                        encoder.set_glonass_channel(satellite.satellite, 0).unwrap();
                    }
                }
                let mut decoder = Rtcm3Decoder::new();
                decoder.set_time(time);
                for pass in 0..=1 {
                    let time = time + f64::from(pass);
                    encoder
                        .set_observations(ObsEpoch {
                            time,
                            satellites: satellites.clone(),
                            code_selection: None,
                        })
                        .unwrap();
                    let frame = transmitted(encoder.encode(number, false).unwrap());
                    let wire = legacy_fields(&frame);
                    assert_eq!(
                        (wire.number, wire.station, wire.sync),
                        (number, u32::from(station), false)
                    );
                    let expected_time = if glonass { 24_382_000 } else { 100_000_000 }
                        + quarter as u32 * 250
                        + pass * 1000;
                    assert_eq!(wire.time, expected_time);
                    assert_eq!((wire.smoothing, wire.interval), (0, 0));
                    assert_eq!(wire.records.len(), 2);
                    for (i, record) in wire.records.iter().enumerate() {
                        assert_eq!(record.prn, i as u32 + 1);
                        assert_eq!(record.code, 0);
                        assert_eq!(record.fcn, glonass.then_some(7));
                        assert_eq!(record.pseudorange, (code + i as i32 + 1) as u32);
                        assert_eq!(record.phase, phase);
                        assert_eq!(record.lock, pass);
                        assert_eq!(record.ambiguity, full.then_some(50));
                        assert_eq!(record.cnr, full.then_some(cnr as u32));
                        assert_eq!(record.l2.is_some(), dual);
                        if let Some(l2) = &record.l2 {
                            assert_eq!(l2.code, if glonass { 0 } else { 3 });
                            assert_eq!(
                                (l2.difference, l2.phase, l2.lock),
                                (difference, phase, pass)
                            );
                            assert_eq!(l2.cnr, full.then_some(cnr as u32));
                        }
                    }
                    let Rtcm3Output::Epoch(output) = decoder.decode_frame(&frame).unwrap() else {
                        panic!("legacy epoch for {number}");
                    };
                    assert_eq!(output.time, time);
                    assert_eq!(decoder.time(), Some(time));
                    assert_eq!(decoder.station_id(), station);
                    assert_eq!(output.satellites.len(), if full { 2 } else { 0 });
                    for (i, record) in output.satellites.iter().enumerate() {
                        assert_eq!(record.satellite, satellites[i].satellite);
                        assert_eq!(record.signals.len(), if dual { 2 } else { 1 });
                        let p = 50.0 * ambiguity_unit + f64::from(code + i as i32 + 1) * CODE_STEP;
                        for (slot, signal) in record.signals.iter().enumerate() {
                            assert_eq!(signal.code, codes[slot]);
                            let expected = if slot == 0 { 0 } else { difference };
                            assert_eq!(
                                field_units(signal.pseudorange.unwrap() - p, CODE_STEP),
                                i64::from(expected)
                            );
                            let phase_m = signal.phase.unwrap() * CLIGHT / frequencies[slot] - p;
                            assert_eq!(field_units(phase_m, PHASE_STEP), i64::from(phase));
                            assert_eq!(signal.snr, Some(f64::from(cnr) * CNR_STEP));
                            assert_eq!(signal.doppler, None);
                            assert_eq!(signal.lli, u8::from(pass == 0));
                        }
                        if glonass {
                            assert_eq!(decoder.glonass_channel(record.satellite), Some(0));
                        }
                    }
                }
            }
            Ok(())
        },
    );
}
