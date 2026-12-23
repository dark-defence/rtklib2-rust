//! RTCM 10403.3 tables 3.5-78 to 3.5-108: MSM masks and field units.
//! Rough range is 1/1024 ms; fine code is 2^-24 or 2^-29 ms;
//! phase is 2^-29 or 2^-31 ms; rate is 0.0001 m/s; CNR is 1 or 1/16 dB-Hz.
//! Nonzero fine phase stays below 1 m, so fresh phase offset is zero.
//! MSM1-3 decode headers only. Independent wire fields check their measurements.

use super::{
    ephemeris::seed_channels, field_units, rtcm3_encoding::fields, runner::check, transmitted,
};
use proptest::prelude::*;
use rtklib2_core::consts::CLIGHT;
use rtklib2_core::obs::{ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use rtklib2_formats::rtcm3::{Rtcm3Decoder, Rtcm3Encoder, Rtcm3Frame, Rtcm3Output};

const LIGHT_MS: f64 = 299_792.458;
const CODE_STEP: f64 = LIGHT_MS / (1_u64 << 24) as f64;
const PHASE_STEP: f64 = LIGHT_MS / (1_u64 << 29) as f64;
const HIGH_CODE_STEP: f64 = LIGHT_MS / (1_u64 << 29) as f64;
const HIGH_PHASE_STEP: f64 = LIGHT_MS / (1_u64 << 31) as f64;
const RATE_STEP: f64 = 0.0001;

struct Family {
    base: u16,
    system: System,
    signals: &'static [(Code, u8, f64)],
}

// Signal IDs and frequencies from those tables; no production signal lookup.
const FAMILIES: [Family; 5] = [
    Family {
        base: 1070,
        system: System::Gps,
        signals: &[
            (Code::L1C, 2, 1_575_420_000.0),
            (Code::L2W, 10, 1_227_600_000.0),
        ],
    },
    Family {
        base: 1080,
        system: System::Glonass,
        signals: &[
            (Code::L1C, 2, 1_602_000_000.0),
            (Code::L2C, 8, 1_246_000_000.0),
        ],
    },
    Family {
        base: 1090,
        system: System::Galileo,
        signals: &[
            (Code::L1C, 2, 1_575_420_000.0),
            (Code::L5Q, 23, 1_176_450_000.0),
        ],
    },
    Family {
        base: 1110,
        system: System::Qzss,
        signals: &[
            (Code::L1C, 2, 1_575_420_000.0),
            (Code::L2S, 15, 1_227_600_000.0),
        ],
    },
    Family {
        base: 1120,
        system: System::BeiDou,
        signals: &[
            (Code::L2I, 2, 1_561_098_000.0),
            (Code::L7I, 14, 1_207_140_000.0),
        ],
    },
];

#[derive(Clone, Copy)]
struct Domain {
    station: u16,
    issue: u8,
    modulo: i32,
    p: i32,
    phase: i32,
    rate: i32,
    cnr: i32,
    half: bool,
    quarter: i32,
    missing: bool,
}

fn rough(domain: &Domain, id: u8) -> f64 {
    (70.0 + f64::from((domain.modulo + i32::from(id) - 1) % 1024) / 1024.0) * LIGHT_MS
}

fn input(family: &Family, domain: &Domain, count: u8, kind: u16) -> ObsEpoch {
    let high = kind >= 6;
    // One fine unit keeps high-resolution values off the coarser grid.
    let p = f64::from(domain.p) * CODE_STEP + if high { HIGH_CODE_STEP } else { 0.0 };
    let phase = f64::from(domain.phase) * PHASE_STEP + if high { HIGH_PHASE_STEP } else { 0.0 };
    let cnr = f64::from(domain.cnr) + if high { 1.0 / 16.0 } else { 0.0 };
    ObsEpoch {
        time: Time::from_gps_week(2400, 100_000.0 + f64::from(domain.quarter) / 4.0).unwrap(),
        code_selection: None,
        satellites: (1..=count)
            .map(|id| SatObs {
                satellite: Satellite::new(
                    family.system,
                    if family.system == System::Qzss {
                        id + 192
                    } else {
                        id
                    },
                )
                .unwrap(),
                signals: family
                    .signals
                    .iter()
                    .enumerate()
                    .map(|(slot, &(code, _, frequency))| {
                        let present = !(domain.missing && id == 1 && slot == 0);
                        SignalObs {
                            code,
                            source_slot: Some(slot),
                            pseudorange: present.then(|| rough(domain, id) + p),
                            phase: present
                                .then(|| (rough(domain, id) + phase) * frequency / CLIGHT),
                            doppler: present.then(|| {
                                -(10.0 + f64::from(domain.rate) * RATE_STEP) * frequency / CLIGHT
                            }),
                            snr: present.then_some(cnr),
                            lli: if domain.half { 2 } else { 0 },
                            ..SignalObs::new(code)
                        }
                    })
                    .collect(),
            })
            .collect(),
    }
}

fn assert_wire(
    frame: &Rtcm3Frame,
    number: u16,
    family: &Family,
    d: &Domain,
    ids: &[u8],
    sync: bool,
) {
    assert_eq!(frame.number(), number);
    let wire = fields(frame);
    let kind = number % 10;
    let rates = matches!(kind, 5 | 7);
    let high = kind >= 6;
    assert_eq!(
        (wire.number, wire.station, wire.issue, wire.sync, wire.flags),
        (number, u32::from(d.station), u32::from(d.issue), sync, 0)
    );
    let quarter_ms = d.quarter as u32 * 250;
    let expected_time = match family.system {
        System::Glonass => (1 << 27) | (24_382_000 + quarter_ms),
        System::BeiDou => 99_986_000 + quarter_ms,
        _ => 100_000_000 + quarter_ms,
    };
    assert_eq!(wire.time, expected_time);
    assert_eq!(wire.satellites.keys().copied().collect::<Vec<_>>(), ids);
    let mut signal_ids: Vec<_> = family.signals.iter().map(|s| s.1).collect();
    signal_ids.sort_unstable();
    assert_eq!(wire.signals, signal_ids);
    assert_eq!(wire.cells.len(), ids.len() * family.signals.len());
    for (&id, values) in &wire.satellites {
        assert_eq!(
            values,
            &[
                (kind >= 4).then_some(70),
                rates.then_some(if family.system == System::Glonass {
                    7
                } else {
                    0
                }),
                Some((d.modulo + i32::from(id) - 1) % 1024),
                rates.then_some(10),
            ]
        );
    }
    for (&(id, signal), values) in &wire.cells {
        let missing = d.missing && id == 1 && signal == family.signals[0].1;
        let has_phase = kind != 1;
        let has_code = kind != 2;
        assert_eq!(
            values,
            &[
                has_code.then_some(if missing {
                    if high { -524288 } else { -16384 }
                } else if high {
                    d.p * 32 + 1
                } else {
                    d.p
                }),
                has_phase.then_some(if missing {
                    if high { -8388608 } else { -2097152 }
                } else if high {
                    d.phase * 4 + 1
                } else {
                    d.phase
                }),
                has_phase.then_some(0),
                has_phase.then_some(i32::from(d.half)),
                (kind >= 4).then_some(if missing {
                    0
                } else if high {
                    d.cnr * 16 + 1
                } else {
                    d.cnr
                }),
                rates.then_some(if missing { -16384 } else { d.rate }),
            ]
        );
    }
}

fn assert_epoch(output: &ObsEpoch, family: &Family, d: &Domain, count: u8, kind: u16) {
    assert_eq!(
        output.time,
        Time::from_gps_week(2400, 100_000.0 + f64::from(d.quarter) / 4.0).unwrap()
    );
    assert_eq!(
        output.satellites.len(),
        if kind >= 4 { usize::from(count) } else { 0 }
    );
    for (i, satellite) in output.satellites.iter().enumerate() {
        let id = (i + 1) as u8;
        assert_eq!(
            satellite.satellite,
            Satellite::new(
                family.system,
                if family.system == System::Qzss {
                    id + 192
                } else {
                    id
                }
            )
            .unwrap()
        );
        assert_eq!(satellite.signals.len(), family.signals.len());
        for &(code, _, frequency) in family.signals {
            let signal = satellite
                .signals
                .iter()
                .find(|s| s.code == code)
                .expect("canonical code");
            let missing = d.missing && id == 1 && code == family.signals[0].0;
            if missing {
                assert_eq!(
                    (signal.pseudorange, signal.phase, signal.snr, signal.doppler),
                    (None, None, None, None)
                );
            } else {
                assert_eq!(
                    field_units(signal.pseudorange.unwrap() - rough(d, id), CODE_STEP),
                    i64::from(d.p)
                );
                assert_eq!(
                    field_units(
                        signal.phase.unwrap() * CLIGHT / frequency - rough(d, id),
                        PHASE_STEP
                    ),
                    i64::from(d.phase)
                );
                if kind >= 6 {
                    assert_eq!(
                        field_units(signal.pseudorange.unwrap() - rough(d, id), HIGH_CODE_STEP),
                        i64::from(d.p * 32 + 1)
                    );
                    assert_eq!(
                        field_units(
                            signal.phase.unwrap() * CLIGHT / frequency - rough(d, id),
                            HIGH_PHASE_STEP
                        ),
                        i64::from(d.phase * 4 + 1)
                    );
                }
                assert_eq!(
                    signal.snr,
                    Some(f64::from(d.cnr) + if kind >= 6 { 1.0 / 16.0 } else { 0.0 })
                );
                let expected_rate = if matches!(kind, 5 | 7) {
                    Some(f64::from(
                        (-(10.0 + f64::from(d.rate) * RATE_STEP) * frequency / CLIGHT) as f32,
                    ))
                } else {
                    None
                };
                assert_eq!(signal.doppler, expected_rate);
            }
            assert_eq!(signal.lli, 1 | if d.half { 2 } else { 0 });
        }
    }
}

#[test]
fn all_thirty_five_msm_numbers_keep_their_field_projection() {
    let strategy = (
        0_u16..=4095,
        0_u8..8,
        0_i32..1024,
        1_i32..1000,
        1_i32..1000,
        1_i32..1000,
        20_i32..60,
        any::<bool>(),
        0_i32..4,
    );
    check(
        16,
        0x6d73_6d20,
        strategy,
        |(station, issue, modulo, p, phase, rate, cnr, half, quarter)| {
            for family in &FAMILIES {
                for kind in 1..=7 {
                    for missing in [false, true] {
                        let d = Domain {
                            station,
                            issue,
                            modulo,
                            p,
                            phase,
                            rate,
                            cnr,
                            half,
                            quarter,
                            missing,
                        };
                        let epoch = input(family, &d, 2, kind);
                        let mut encoder = Rtcm3Encoder::new();
                        encoder.set_station_id(station).unwrap();
                        encoder.set_issue_of_data_station(issue);
                        let mut decoder = Rtcm3Decoder::new();
                        decoder.set_time(epoch.time);
                        if family.system == System::Glonass {
                            let satellites: Vec<_> =
                                epoch.satellites.iter().map(|s| s.satellite).collect();
                            for &satellite in &satellites {
                                encoder.set_glonass_channel(satellite, 0).unwrap();
                            }
                            seed_channels(&mut decoder, &satellites, 0);
                        }
                        encoder.set_observations(epoch).unwrap();
                        let number = family.base + kind;
                        let frame = transmitted(encoder.encode(number, false).unwrap());
                        assert_wire(&frame, number, family, &d, &[1, 2], false);
                        let Rtcm3Output::Epoch(output) = decoder.decode_frame(&frame).unwrap()
                        else {
                            panic!("MSM epoch");
                        };
                        assert_epoch(&output, family, &d, 2, kind);
                        assert_eq!(decoder.station_id(), station);
                        assert_eq!(decoder.time(), Some(output.time));
                    }
                }
            }
            Ok(())
        },
    );
}

#[test]
fn public_msm_split_assembles_nonempty_source_rectangle() {
    let family = Family {
        base: 1070,
        system: System::Gps,
        signals: &[
            (Code::L1C, 2, 1_575_420_000.0),
            (Code::L2W, 10, 1_227_600_000.0),
            (Code::L5Q, 23, 1_176_450_000.0),
            (Code::L1P, 3, 1_575_420_000.0),
        ],
    };
    check(16, 0x7370_6c69, (1_i32..1000, 1_i32..1000), |(p, phase)| {
        let d = Domain {
            station: 7,
            issue: 3,
            modulo: 200,
            p,
            phase,
            rate: 100,
            cnr: 45,
            half: false,
            quarter: 0,
            missing: false,
        };
        let epoch = input(&family, &d, 17, 7);
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_station_id(d.station).unwrap();
        encoder.set_issue_of_data_station(d.issue);
        encoder.set_observations(epoch.clone()).unwrap();
        let frames = encoder.encode_msm(1077, false).unwrap();
        assert_eq!(frames.len(), 2);
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(epoch.time);
        for (i, frame) in frames.into_iter().enumerate() {
            let frame = transmitted(frame);
            let ids: Vec<_> = if i == 0 { (1..=16).collect() } else { vec![17] };
            assert_wire(&frame, 1077, &family, &d, &ids, i == 0);
            let result = decoder.decode_frame(&frame).unwrap();
            if i == 0 {
                assert_eq!(result, Rtcm3Output::NoData);
            } else {
                let Rtcm3Output::Epoch(output) = result else {
                    panic!("assembled epoch");
                };
                assert_epoch(&output, &family, &d, 17, 7);
            }
        }
        Ok(())
    });
}
