//! RINEX 2.11 and 3.04 observation tables: F14.3 values, 1e-7 s epoch time.
//! Four satellites exhaust present, absent, zero/blank and flag-only fields.
//! Every epoch has positive measurements. No discarded header field compared.

use super::{field_units, runner::check};
use rtklib2_core::obs::{ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use rtklib2_formats::rinex::{
    ObsHeader, ObsTypes, ObservationKind, ObservationType, read_obs, write_obs_epoch,
    write_obs_header,
};

const VALUE_STEP: f64 = 0.001;
const TIME_UNITS: f64 = 10_000_000.0;

#[test]
fn observation_files_keep_decimal_projection_and_missing_fields() {
    check(
        16,
        0x726e_786f,
        (1_i64..10_000, 1_i64..9_999_999, 0_u8..4),
        |(q, fraction, lli)| {
            for version in [211, 304] {
                for offset in [0.25, 0.75] {
                    let rounded = i64::from(offset > 0.5);
                    let at = |epoch| {
                        Time::from_gps_week(2400, 100_000.0 + f64::from(epoch)).unwrap()
                            + fraction as f64 / TIME_UNITS
                    };
                    let value = |units: i64| (units as f64 + offset) * VALUE_STEP;
                    let epochs: Vec<_> = (0..2)
                        .map(|epoch| ObsEpoch {
                            time: at(epoch),
                            code_selection: None,
                            satellites: (1_u8..=4)
                                .map(|id| {
                                    let signal = SignalObs {
                                        code: Code::L1C,
                                        source_slot: Some(0),
                                        pseudorange: match id {
                                            2 => None,
                                            3 => Some(0.0),
                                            _ => Some(value(24_000_000_000 + q)),
                                        },
                                        phase: match id {
                                            3 | 4 => Some(0.0),
                                            _ => Some(value(120_000_000 + q)),
                                        },
                                        doppler: if id == 2 {
                                            None
                                        } else {
                                            Some(value(-100_000 + q))
                                        },
                                        snr: if id == 2 {
                                            Some(0.0)
                                        } else {
                                            Some(value(40_000 + q))
                                        },
                                        lli: if id == 4 { 1 } else { lli },
                                        ..SignalObs::new(Code::L1C)
                                    };
                                    SatObs {
                                        satellite: Satellite::new(System::Gps, id).unwrap(),
                                        signals: vec![signal],
                                    }
                                })
                                .collect(),
                        })
                        .collect();
                    let mut types = ObsTypes::new();
                    if version == 211 {
                        types.set_version2(
                            ["C1", "L1", "D1", "S1"]
                                .map(|s| s.parse().unwrap())
                                .to_vec(),
                        );
                    } else {
                        types.set(
                            System::Gps,
                            [
                                ObservationKind::Pseudorange,
                                ObservationKind::Phase,
                                ObservationKind::Doppler,
                                ObservationKind::Strength,
                            ]
                            .map(|kind| ObservationType::new(kind, Code::L1C))
                            .to_vec(),
                        );
                    }
                    let mut header = ObsHeader::new(version, types, at(0), at(1));
                    header.systems = vec![System::Gps];
                    let mut text = String::new();
                    write_obs_header(&mut text, &header).unwrap();
                    for epoch in &epochs {
                        write_obs_epoch(&mut text, &header, epoch).unwrap();
                    }
                    let output = read_obs(text.as_bytes()).unwrap();
                    assert_eq!(output.version, f64::from(version) / 100.0);
                    assert_eq!(output.epochs.len(), 2);
                    for (i, epoch) in output.epochs.iter().enumerate() {
                        assert_eq!(
                            epoch.time.secs(),
                            Time::from_gps_week(2400, 100_000.0 + i as f64)
                                .unwrap()
                                .secs()
                        );
                        assert_eq!(field_units(epoch.time.frac(), 1.0 / TIME_UNITS), fraction);
                        assert_eq!(epoch.satellites.len(), 4);
                        for (j, record) in epoch.satellites.iter().enumerate() {
                            let id = (j + 1) as u8;
                            assert_eq!(record.satellite, epochs[i].satellites[j].satellite);
                            assert_eq!(record.signals.len(), 1);
                            let signal = &record.signals[0];
                            assert_eq!(signal.code, Code::L1C);
                            let units = |v: Option<f64>| v.map(|v| field_units(v, VALUE_STEP));
                            assert_eq!(
                                units(signal.pseudorange),
                                if matches!(id, 2 | 3) {
                                    None
                                } else {
                                    Some(24_000_000_000 + q + rounded)
                                }
                            );
                            assert_eq!(
                                units(signal.phase),
                                if matches!(id, 3 | 4) {
                                    None
                                } else {
                                    Some(120_000_000 + q + rounded)
                                }
                            );
                            assert_eq!(
                                units(signal.doppler),
                                if id == 2 {
                                    None
                                } else {
                                    Some(-100_000 + q + rounded)
                                }
                            );
                            assert_eq!(
                                units(signal.snr),
                                if id == 2 {
                                    None
                                } else {
                                    Some(40_000 + q + rounded)
                                }
                            );
                            assert_eq!(signal.lli, if id == 4 { 1 } else { lli });
                        }
                    }
                }
            }
            Ok(())
        },
    );
}
