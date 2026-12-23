// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! Legacy observation fields and one packer; history belongs to the shared encoder.
//!
//! The values of the constants of this module are RTKLIB-EX values, unless a doc says
//! otherwise.

use super::encoder::{Rtcm3Encoder, floor_i64};
use super::frame::{NUMBER_BITS, Rtcm3Frame};
use super::legacy::{self, Layout};
use super::obs::{DAY, GLONASS_TIME_OFFSET, HALF_PHASE_ROLLOVER, PHASE_ROLLOVER};
use super::obs_encode::{History, float_value, round_c, value};
use crate::Error;
use crate::navmsg::bits::BitWriter;
use alloc::vec::Vec;
use rtklib2_core::consts::{CLIGHT, DFRQ1_GLO, DFRQ2_GLO, FREQ1_GLO, FREQ2_GLO, FREQL1, FREQL2};
use rtklib2_core::obs::{SatObs, SignalObs};
use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;

/// Most satellites of a message, matching the header count.
const MAX_SATELLITES: usize = (1 << legacy::COUNT_BITS) - 1;
/// Inclusive valid L2 difference in metres.
const MAX_DIFFERENCE: f64 = 163.82;
/// Lock bands: end, numerator offset, divisor.
const LOCK_BANDS: [(i32, i32, i32); 6] = [
    (24, 0, 1),
    (72, 24, 2),
    (168, 120, 4),
    (360, 408, 8),
    (744, 1176, 16),
    (937, 3096, 32),
];
/// Saturated lock indicator and zero smoothing fields.
const MAX_LOCK: u32 = (1 << legacy::LOCK_BITS) - 1;
const SMOOTHING_BITS: usize = 4;

pub(super) struct Message {
    layout: &'static Layout,
    extended: bool,
    dual: bool,
}

/// Eight dispatch arms; member differences are data.
pub(super) fn message(number: u16) -> Option<Message> {
    let (layout, extended, dual) = match number {
        legacy::TYPE_1001 => (&legacy::GPS, false, false),
        legacy::TYPE_1002 => (&legacy::GPS, true, false),
        legacy::TYPE_1003 => (&legacy::GPS, false, true),
        legacy::TYPE_1004 => (&legacy::GPS, true, true),
        legacy::TYPE_1009 => (&legacy::GLONASS, false, false),
        legacy::TYPE_1010 => (&legacy::GLONASS, true, false),
        legacy::TYPE_1011 => (&legacy::GLONASS, false, true),
        legacy::TYPE_1012 => (&legacy::GLONASS, true, true),
        _ => return None,
    };
    Some(Message {
        layout,
        extended,
        dual,
    })
}

fn error(number: u16) -> Error {
    Error::Rtcm3 {
        number,
        reason: "legacy observation value is outside C int",
    }
}

fn rounded(number: u16, value: f64) -> Result<i32, Error> {
    round_c(value).ok_or_else(|| error(number))
}

/// One exact source slot. Unclaimed fields stay zero; no band or code search.
#[derive(Clone, Copy, Default)]
struct Slot {
    code: Option<Code>,
    p: f64,
    l: f64,
    snr: f64,
    lli: u8,
}

impl Slot {
    fn new(signal: Option<&SignalObs>) -> Self {
        signal.map_or_else(Self::default, |signal| Self {
            code: Some(signal.code),
            p: value(signal.pseudorange),
            l: value(signal.phase),
            snr: float_value(signal.snr),
            lli: signal.lli,
        })
    }
}

/// Four code tables, including defaults.
fn code_flags(code: [Option<Code>; 2], glonass: bool) -> [u32; 2] {
    if glonass {
        [
            u32::from(code[0] == Some(Code::L1P)),
            u32::from(code[1] == Some(Code::L2P)),
        ]
    } else {
        [
            u32::from(matches!(
                code[0],
                Some(Code::L1P | Code::L1W | Code::L1Y | Code::L1N)
            )),
            match code[1] {
                Some(Code::L2P | Code::L2Y) => 1,
                Some(Code::L2D) => 2,
                Some(Code::L2W | Code::L2N) => 3,
                _ => 0,
            },
        ]
    }
}

/// Strict lock bands. Input already truncated to seconds.
fn to_lock(seconds: i32) -> u32 {
    if seconds < 0 {
        return 0;
    }
    for (end, offset, divisor) in LOCK_BANDS {
        if seconds < end {
            return ((seconds + offset) / divisor) as u32;
        }
    }
    MAX_LOCK
}

/// Signed remainder, not Euclidean remainder.
fn cp_pr(phase: f64, range_cycles: f64) -> f64 {
    (phase - range_cycles + HALF_PHASE_ROLLOVER) % PHASE_ROLLOVER - HALF_PHASE_ROLLOVER
}

struct Values {
    code: [u32; 2],
    p: i32,
    phase: [i32; 2],
    lock: [u32; 2],
    ambiguity: i32,
    cnr: [i32; 2],
    difference: i32,
}

/// GPS/SBAS and GLONASS field generators. Only requested fields cast; both lock slots
/// always advance. Legacy neither reads nor writes MSM phase offsets.
fn values(
    message: &Message,
    number: u16,
    record: &SatObs,
    slots: [Slot; 2],
    fcn: i64,
    time: Time,
    history: &mut History,
) -> Result<Values, Error> {
    let layout = message.layout;
    let frequencies = if layout.glonass {
        let channel = (fcn - i64::from(legacy::FCN_OFFSET)) as f64;
        [
            FREQ1_GLO + DFRQ1_GLO * channel,
            FREQ2_GLO + DFRQ2_GLO * channel,
        ]
    } else {
        [FREQL1, FREQL2]
    };
    let mut fields = Values {
        code: code_flags([slots[0].code, slots[1].code], layout.glonass),
        p: 0,
        phase: [legacy::PHASE_INVALID; 2],
        lock: [0; 2],
        ambiguity: 0,
        cnr: [0; 2],
        difference: legacy::PR_DIFF_INVALID,
    };
    let mut p0c = 0.0;
    if slots[0].p != 0.0 && (layout.glonass || slots[0].code.is_some()) {
        fields.ambiguity = floor_i64(slots[0].p / layout.pr_unit)
            .and_then(|v| i32::try_from(v).ok())
            .ok_or_else(|| error(number))?;
        fields.p = rounded(
            number,
            (slots[0].p - f64::from(fields.ambiguity) * layout.pr_unit) / legacy::PR_STEP,
        )?;
        p0c = f64::from(fields.p) * legacy::PR_STEP + f64::from(fields.ambiguity) * layout.pr_unit;
    }
    for (slot, signal) in slots.iter().enumerate() {
        let state = history.entry((record.satellite, slot)).or_default();
        let elapsed = state
            .lock_seconds(time, signal.lli & 1 != 0)
            .ok_or_else(|| error(number))?;
        fields.lock[slot] = to_lock(elapsed);
        if slot != 0 && !message.dual {
            continue;
        }
        if slots[0].p != 0.0 && signal.l != 0.0 && slots[0].code.is_some() && signal.code.is_some()
        {
            let lambda = CLIGHT / frequencies[slot];
            let folded = cp_pr(signal.l, p0c / lambda);
            let mut field = rounded(number, folded * lambda / legacy::PHASE_STEP)?;
            if field <= legacy::PHASE_INVALID {
                // The field would be the invalid mark or leave the 20-bit range. One
                // more rollover brings it back (`KD-RW14` of `Rtcm3Encoder`).
                field = rounded(
                    number,
                    (folded + PHASE_ROLLOVER) * lambda / legacy::PHASE_STEP,
                )?;
            }
            fields.phase[slot] = field;
        }
        if message.extended {
            // A value above the field is written as its largest value, one below zero
            // as 0 (`KD-RW13` of `Rtcm3Encoder`).
            fields.cnr[slot] =
                rounded(number, signal.snr / legacy::CNR_STEP)?.clamp(0, legacy::CNR_MAX);
        }
    }
    if message.dual
        && slots[0].p != 0.0
        && slots[1].p != 0.0
        && slots.iter().all(|slot| slot.code.is_some())
        && (slots[1].p - p0c).abs() <= MAX_DIFFERENCE
    {
        fields.difference = rounded(number, (slots[1].p - p0c) / legacy::PR_STEP)?;
    }
    Ok(fields)
}

fn write_satellite(
    writer: &mut BitWriter,
    message: &Message,
    record: &SatObs,
    fcn: i64,
    v: &Values,
) {
    let layout = message.layout;
    let prn = if record.satellite.system() == System::Sbas {
        record.satellite.prn() - legacy::SBAS_PRN_OFFSET
    } else {
        record.satellite.prn()
    };
    writer.unsigned(legacy::PRN_BITS, u32::from(prn));
    writer.unsigned(legacy::CODE_BITS, v.code[0]);
    writer.unsigned(layout.fcn_bits, fcn as u32);
    writer.unsigned(layout.pr_bits, v.p as u32);
    writer.signed(legacy::PHASE_BITS, v.phase[0]);
    writer.unsigned(legacy::LOCK_BITS, v.lock[0]);
    if message.extended {
        writer.unsigned(layout.amb_bits, v.ambiguity as u32);
        writer.unsigned(legacy::CNR_BITS, v.cnr[0] as u32);
    }
    if message.dual {
        writer.unsigned(legacy::CODE2_BITS, v.code[1]);
        writer.signed(legacy::PR_DIFF_BITS, v.difference);
        writer.signed(legacy::PHASE_BITS, v.phase[1]);
        writer.unsigned(legacy::LOCK_BITS, v.lock[1]);
        if message.extended {
            writer.unsigned(legacy::CNR_BITS, v.cnr[1] as u32);
        }
    }
}

impl Rtcm3Encoder {
    /// One source-order legacy frame. Commit history only after header, fields,
    /// padding and frame construction all succeed.
    pub(super) fn encode_legacy(&mut self, number: u16, sync: bool) -> Result<Rtcm3Frame, Error> {
        let message = message(number).ok_or(Error::Rtcm3 {
            number,
            reason: "no legacy encoder for this message",
        })?;
        let epoch = self.observations.epoch.as_ref().ok_or(Error::Rtcm3 {
            number,
            reason: "no current observation input",
        })?;
        let records: Vec<_> = epoch
            .satellites
            .iter()
            .filter_map(|record| {
                if message.layout.glonass {
                    let fcn = self.fcn_glo(record.satellite);
                    (record.satellite.system() == System::Glonass && fcn >= 0)
                        .then_some((record, fcn))
                } else {
                    matches!(record.satellite.system(), System::Gps | System::Sbas)
                        .then_some((record, 0))
                }
            })
            .take(MAX_SATELLITES)
            .collect();
        let header_time = self.observations.header_time.unwrap_or(epoch.time);
        let time = if message.layout.glonass {
            header_time.gps_to_utc() + GLONASS_TIME_OFFSET
        } else {
            header_time
        };
        let tow = time.to_gps_week().1;
        let time = if message.layout.glonass {
            tow % DAY
        } else {
            tow
        };
        let milliseconds = rounded(number, time / legacy::TIME_STEP)?;
        let mut writer = BitWriter::new();
        writer.unsigned(NUMBER_BITS, u32::from(number));
        writer.unsigned(legacy::STATION_ID_BITS, u32::from(self.station_id));
        writer.unsigned(message.layout.time_bits, milliseconds as u32);
        writer.unsigned(legacy::SYNC_BITS, u32::from(sync));
        writer.unsigned(legacy::COUNT_BITS, records.len() as u32);
        // The smoothing indicator and interval are zero.
        writer.unsigned(SMOOTHING_BITS, 0);
        let mut history = self.observations.history.clone();
        for (record, fcn) in records {
            let slots = [
                Slot::new(record.source_signal(0)),
                Slot::new(record.source_signal(1)),
            ];
            let fields = values(
                &message,
                number,
                record,
                slots,
                fcn,
                epoch.time,
                &mut history,
            )?;
            write_satellite(&mut writer, &message, record, fcn, &fields);
        }
        let frame = Rtcm3Frame::from_payload(&writer.into_bytes())?;
        self.observations.history = history;
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    //! Source of the expected rules: the RTKLIB-EX source (read), unless a test names
    //! another source.

    use super::*;
    use crate::rtcm3::obs_encode::SlotHistory;
    use rtklib2_core::obs::{CodeSelection, ObsEpoch};
    use rtklib2_core::sat::Satellite;

    fn generated(number: u16, slots: [Slot; 2]) -> Values {
        generated_with_fcn(number, slots, 7)
    }

    fn generated_with_fcn(number: u16, slots: [Slot; 2], fcn: i64) -> Values {
        let record = SatObs {
            satellite: Satellite::new(System::Gps, 1).unwrap(),
            signals: Vec::new(),
        };
        values(
            &message(number).unwrap(),
            number,
            &record,
            slots,
            fcn,
            Time::from_gps_week(2400, 1000.0).unwrap(),
            &mut History::new(),
        )
        .unwrap()
    }

    /// Hand-chosen code table rules of RTKLIB-EX (source, read), not received data.
    #[test]
    fn code_tables_keep_all_nonzero_classes_and_defaults() {
        for (code, gps, glonass) in [
            (Code::L1C, [0, 0], [0, 0]),
            (Code::L1P, [1, 0], [1, 0]),
            (Code::L1W, [1, 0], [0, 0]),
            (Code::L1Y, [1, 0], [0, 0]),
            (Code::L1N, [1, 0], [0, 0]),
            (Code::L1M, [0, 0], [0, 0]),
            (Code::L2C, [0, 0], [0, 0]),
            (Code::L2S, [0, 0], [0, 0]),
            (Code::L2L, [0, 0], [0, 0]),
            (Code::L2X, [0, 0], [0, 0]),
            (Code::L2P, [0, 1], [0, 1]),
            (Code::L2Y, [0, 1], [0, 0]),
            (Code::L2D, [0, 2], [0, 0]),
            (Code::L2W, [0, 3], [0, 0]),
            (Code::L2N, [0, 3], [0, 0]),
            (Code::L5Q, [0, 0], [0, 0]),
        ] {
            assert_eq!(code_flags([Some(code); 2], false), gps);
            assert_eq!(code_flags([Some(code); 2], true), glonass);
        }
        assert_eq!(code_flags([None; 2], false), [0, 0]);
    }

    /// Strict bands and casts toward zero. An elapsed time of `i32::MAX + 1` or more,
    /// or of `i32::MIN - 1` or less, gives `None` (a lock time that cannot be
    /// written, so the message is an error): known difference KD-RW10 of the
    /// documentation of `Rtcm3Encoder`, where the cast of RTKLIB-EX is undefined.
    /// Expected values follow the rule of rtklib2 for those two cases only.
    #[test]
    fn lock_bands_fractional_truncation_and_cast_domain() {
        for (seconds, expected) in [
            (-1, 0),
            (0, 0),
            (23, 23),
            (24, 24),
            (25, 24),
            (71, 47),
            (72, 48),
            (73, 48),
            (167, 71),
            (168, 72),
            (169, 72),
            (359, 95),
            (360, 96),
            (361, 96),
            (743, 119),
            (744, 120),
            (745, 120),
            (936, 126),
            (937, 127),
            (i32::MAX, 127),
        ] {
            assert_eq!(to_lock(seconds), expected);
        }
        let start = Time::from_gps_week(2400, 1000.0).unwrap();
        let mut history = SlotHistory::default();
        assert_eq!(history.lock_seconds(start, false), Some(0));
        for (elapsed, expected) in [
            (0.75, Some(0)),
            (1.75, Some(1)),
            (-1.75, Some(-1)),
            (f64::from(i32::MAX) + 0.75, Some(i32::MAX)),
            (f64::from(i32::MAX) + 1.0, None),
            (f64::from(i32::MIN) - 0.75, Some(i32::MIN)),
            (f64::from(i32::MIN) - 1.0, None),
        ] {
            assert_eq!(history.lock_seconds(start + elapsed, false), expected);
        }
        assert_eq!(history.lock_seconds(start + 10.0, true), Some(0));
        assert_eq!(history.lock_seconds(start + 12.0, false), Some(2));
    }

    /// Remainder signs and floor(x+.5), including binary half ties.
    #[test]
    fn phase_folds_and_signed_rounding_keep_c_rules() {
        for (phase, expected) in [
            (750.0, -750.0),
            (-750.0, -750.0),
            (751.0, -749.0),
            (-1000.0, -1000.0),
            (-2251.0, -751.0),
        ] {
            assert_eq!(cp_pr(phase, 0.0), expected);
        }
        for (input, expected) in [(-1.5, -1), (-0.5, 0), (0.5, 1), (1.5, 2)] {
            assert_eq!(rounded(1004, input).unwrap(), expected);
        }
    }

    /// Phase field of one band for a phase minus range of `x` cycles. P0 = 0.001 m
    /// rounds to 0, so the reconstructed range is 0 and the difference is the phase.
    fn phase_field(number: u16, band: usize, x: f64, fcn: i64) -> i32 {
        let (code0, code1) = if number >= 1009 {
            (Code::L1C, Code::L2P)
        } else {
            (Code::L1C, Code::L2W)
        };
        let mut slots = [
            Slot {
                code: Some(code0),
                p: 0.001,
                ..Slot::default()
            },
            Slot {
                code: Some(code1),
                ..Slot::default()
            },
        ];
        slots[band].l = x;
        generated_with_fcn(number, slots, fcn).phase[band]
    }

    /// Hand values: field = floor(c * units + 0.5), units per cycle 380.58734559673
    /// (GPS L1), 488.42042684914 (GPS L2), 374.27273158552 (GLONASS G1) and
    /// 481.20779775281 (GLONASS G2, channel 0). Here c is the fold, plus 1500 when
    /// the field would be at or below the invalid mark. `KD-RW14` of `Rtcm3Encoder`.
    #[test]
    fn phase_below_the_field_gets_one_rollover() {
        for (number, band, x, expected) in [
            (1004, 0, 750.0, -285_441),
            (1004, 0, -750.0, -285_441),
            (1004, 0, -1000.0, -380_587),
            (1004, 0, -1377.574, -524_287),
            (1004, 0, -1377.576, 46_593),
            (1004, 0, -1700.0, -76_117),
            (1004, 0, -2249.5, -285_250),
            (1004, 0, -2251.0, -285_821),
            (1004, 0, -100_000_000.25, -380_682),
            (1004, 0, -100_000_750.25, -95_242),
            (1004, 1, -1200.0, 146_526),
            (1012, 1, -1200.0, 144_362),
            (1012, 0, -1200.0, -449_127),
        ] {
            assert_eq!(phase_field(number, band, x, 7), expected, "{number} {x}");
        }
    }

    /// Properties: the field always fits, equals the unchanged value when that
    /// fits, and differs from the input by whole 1500-cycle steps within rounding.
    #[test]
    fn phase_field_fits_and_keeps_whole_rollovers() {
        let inputs = (0..=16_200)
            .map(|i| -3000.0 + f64::from(i) * 0.37)
            .chain([-100_000_000.25, -100_000_750.25]);
        let channels = [-7_i64, 0, 6];
        for x in inputs {
            for (number, band, fcn, lambda) in
                [(1004, 0, 7, CLIGHT / FREQL1), (1004, 1, 7, CLIGHT / FREQL2)]
                    .into_iter()
                    .chain(channels.iter().flat_map(|&ch| {
                        let fcn = ch + i64::from(legacy::FCN_OFFSET);
                        let c = ch as f64;
                        [
                            (1012, 0, fcn, CLIGHT / (FREQ1_GLO + DFRQ1_GLO * c)),
                            (1012, 1, fcn, CLIGHT / (FREQ2_GLO + DFRQ2_GLO * c)),
                        ]
                    }))
            {
                let field = phase_field(number, band, x, fcn);
                let limit = -legacy::PHASE_INVALID;
                assert!((-limit + 1..limit).contains(&field), "{x} {field}");
                let folded = (x + 750.0) % 1500.0 - 750.0;
                let unchanged = (folded * lambda / legacy::PHASE_STEP + 0.5).floor() as i32;
                if unchanged > legacy::PHASE_INVALID {
                    assert_eq!(field, unchanged, "{x} {band} {fcn}");
                }
                let shift = f64::from(field) * legacy::PHASE_STEP / lambda - x;
                assert!((shift / 1500.0).round().mul_add(1500.0, -shift).abs() <= 0.0014);
            }
        }
    }

    /// The quantized pseudorange is .02 for P0=.01. With phase 1 cycle,
    /// round((lambda - .02) / .0005) = 341, not 361 from unquantized P0. Rule values,
    /// not output of a C run.
    #[test]
    fn reconstructed_range_and_inclusive_difference_threshold() {
        let p0 = Slot {
            code: Some(Code::L1C),
            p: 0.01,
            l: 1.0,
            ..Slot::default()
        };
        let actual = generated(1004, [p0, Slot::default()]);
        assert_eq!(actual.p, 1);
        assert_eq!(actual.phase[0], 341);
        // P0=.001 rounds to zero while original P0 stays nonzero. P0c=0 makes the
        // exact binary representation of the decimal 163.82 the compared endpoint.
        let p0 = Slot { p: 0.001, ..p0 };
        for (p1, expected) in [
            (163.82, 8191),
            (-163.82, -8191),
            (163.820_001, -8192),
            (-163.820_001, -8192),
        ] {
            let p1 = Slot {
                code: Some(Code::L2W),
                p: p1,
                ..Slot::default()
            };
            assert_eq!(generated(1004, [p0, p1]).difference, expected);
        }
    }

    /// The GLO P0 guard does not require code; phases/difference do. CNR casts run
    /// only for requested fields. Known difference KD-RW10 of the documentation of
    /// `Rtcm3Encoder`, where the casts of RTKLIB-EX are undefined: the message 1002
    /// with a signal to noise ratio of 1e10 (outside the 32-bit integer) is an error,
    /// and a signal whose values are NaN or infinite is missing. Expected values
    /// follow the rule of rtklib2 for those two cases only.
    #[test]
    fn missing_code_glonass_range_and_unused_fields() {
        let slot = Slot {
            p: 10.0,
            snr: 1e10,
            ..Slot::default()
        };
        assert_eq!(generated(1001, [slot, slot]).p, 0);
        assert_eq!(generated(1009, [slot, slot]).p, 500);
        let record = SatObs {
            satellite: Satellite::new(System::Gps, 1).unwrap(),
            signals: Vec::new(),
        };
        assert!(
            values(
                &message(1002).unwrap(),
                1002,
                &record,
                [slot; 2],
                7,
                Time::from_gps_week(2400, 1000.0).unwrap(),
                &mut History::new()
            )
            .is_err()
        );
        let slot = Slot {
            code: Some(Code::L1C),
            snr: 42.125,
            ..Slot::default()
        };
        assert_eq!(generated(1002, [slot, Slot::default()]).cnr[0], 169);
        let signal = SignalObs {
            code: Code::L1C,
            source_slot: Some(0),
            pseudorange: Some(f64::NAN),
            phase: Some(f64::INFINITY),
            doppler: Some(f64::NEG_INFINITY),
            snr: Some(f64::NAN),
            lli: 0,
            ..SignalObs::new(Code::L1C)
        };
        let actual = generated(1004, [Slot::new(Some(&signal)); 2]);
        assert_eq!(actual.p, 0);
        assert_eq!(actual.phase, [legacy::PHASE_INVALID; 2]);
        assert_eq!(actual.difference, legacy::PR_DIFF_INVALID);
        assert_eq!(actual.cnr, [0; 2]);
    }

    /// Encoding keeps the full observation store and the selection. Source of the
    /// expected values: the documentation of `Rtcm3Encoder::set_observations` (raw
    /// records and selection stay intact).
    #[test]
    fn encoding_preserves_full_observation_store_and_selection() {
        let signal = SignalObs {
            code: Code::L1C,
            source_slot: Some(0),
            pseudorange: Some(21_000_000.0),
            phase: Some(110_000_000.0),
            doppler: Some(-100.0),
            snr: Some(42.0),
            lli: 2,
            ..SignalObs::new(Code::L1C)
        };
        let mut extra = signal.clone();
        extra.code = Code::L5Q;
        extra.source_slot = Some(4);
        let mut raw = signal.clone();
        raw.code = Code::L1W;
        raw.source_slot = None;
        let epoch = ObsEpoch {
            time: Time::from_gps_week(2400, 1000.0).unwrap(),
            satellites: vec![SatObs {
                satellite: Satellite::new(System::Gps, 1).unwrap(),
                signals: vec![signal, extra, raw],
            }],
            code_selection: Some(CodeSelection::default()),
        };
        let mut encoder = Rtcm3Encoder::new();
        encoder.set_observations(epoch.clone()).unwrap();
        for number in [1001, 1002, 1003, 1004, 1009, 1010, 1011, 1012, 1077] {
            encoder.encode(number, false).unwrap();
            assert_eq!(encoder.observations.epoch, Some(epoch.clone()));
        }
    }
}
