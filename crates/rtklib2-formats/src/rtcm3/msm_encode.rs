// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! MSM masks, fields and complete caller split. All kinds update shared slot history.
//!
//! The values of the constants of this module are RTKLIB-EX values, unless a doc says
//! otherwise.

use super::encoder::Rtcm3Encoder;
use super::frame::{NUMBER_BITS, Rtcm3Frame};
use super::msm::{self, Layout};
use super::obs::{DAY, GLONASS_TIME_OFFSET, SLOTS};
use super::obs_encode::{History, float_value, round_c, value};
use super::station::STATION_ID_BITS;
use crate::Error;
use crate::navmsg::bits::{BitWriter, P2_10};
use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;
use rtklib2_core::consts::CLIGHT;
use rtklib2_core::obs::{ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;

/// Most source records of one caller call.
const MAX_OBSERVATIONS: usize = 96;
/// Guards of fine pseudorange, phase and rate.
const MAX_FINE_P: f64 = 292.7;
const MAX_FINE_PHASE: f64 = 1171.0;
/// Rate guard in m/s; a rate that rounds to the field edge is clamped (`KD-RW12` of
/// `Rtcm3Encoder`).
const MAX_FINE_RATE: f64 = 1.6384;
/// Time field milliseconds.
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

fn error(number: u16, reason: &'static str) -> Error {
    Error::Rtcm3 { number, reason }
}

/// Supported dispatch arms.
pub(super) fn message(number: u16) -> Option<(System, u8, &'static Layout)> {
    let offset = number.checked_sub(msm::TYPE_MSM_FIRST)?;
    let &system = msm::MSM_SYSTEMS.get(usize::from(offset / msm::SYSTEM_STEP))?;
    if !matches!(
        system,
        System::Gps | System::Glonass | System::Galileo | System::Qzss | System::BeiDou
    ) {
        return None;
    }
    let kind = (offset % msm::SYSTEM_STEP + 1) as u8;
    let layout = match kind {
        1 => &msm::MSM1,
        2 => &msm::MSM2,
        3 => &msm::MSM3,
        4 => &msm::MSM4,
        5 => &msm::MSM5,
        6 => &msm::MSM6,
        7 => &msm::MSM7,
        _ => return None,
    };
    Some((system, kind, layout))
}

/// The satellite id of the MSM mask.
fn satellite_id(system: System, satellite: Satellite) -> Option<u8> {
    (system == satellite.system()).then(|| {
        if system == System::Qzss {
            (u16::from(satellite.prn()) - msm::QZSS_PRN_OFFSET) as u8
        } else {
            satellite.prn()
        }
    })
}

/// The signal id of the MSM mask. First table match wins.
fn signal_id(system: System, code: Code) -> Option<u8> {
    let code = match (system, code) {
        (System::Gps, Code::L1Y | Code::L1M | Code::L1N) => Code::L1P,
        (System::Gps, Code::L2D | Code::L2Y | Code::L2M | Code::L2N) => Code::L2P,
        _ => code,
    };
    msm::signal_table(system)
        .iter()
        .position(|&s| s == code.rinex())
        .map(|i| (i + 1) as u8)
}

fn slots(satellite: &SatObs) -> impl Iterator<Item = (usize, &SignalObs)> {
    (0..SLOTS).filter_map(|j| satellite.source_signal(j).map(|signal| (j, signal)))
}

struct Index {
    satellites: Vec<u8>,
    signals: Vec<u8>,
    cells: Vec<usize>,
    count: usize,
}

impl Index {
    /// The mask index, with rectangle check before writes.
    fn new(number: u16, system: System, records: &[&SatObs]) -> Result<Self, Error> {
        let mut satellites = BTreeSet::new();
        let mut signals = BTreeSet::new();
        let mut pairs = BTreeSet::new();
        for record in records {
            let Some(sat) = satellite_id(system, record.satellite) else {
                continue;
            };
            for (_, signal) in slots(record) {
                if let Some(sig) = signal_id(system, signal.code) {
                    satellites.insert(sat);
                    signals.insert(sig);
                    pairs.insert((sat, sig));
                }
            }
        }
        if satellites.len() * signals.len() > msm::MAX_CELLS {
            return Err(error(number, "too many satellites and signals"));
        }
        let mut cells = Vec::new();
        let mut count = 0;
        for &sat in &satellites {
            for &sig in &signals {
                cells.push(if pairs.contains(&(sat, sig)) {
                    count += 1;
                    count
                } else {
                    0
                });
            }
        }
        Ok(Self {
            satellites: satellites.into_iter().collect(),
            signals: signals.into_iter().collect(),
            cells,
            count,
        })
    }

    fn positions(
        &self,
        system: System,
        record: &SatObs,
        signal: &SignalObs,
    ) -> Option<(usize, usize)> {
        let sat = self
            .satellites
            .binary_search(&satellite_id(system, record.satellite)?)
            .ok()?;
        let sig = self
            .signals
            .binary_search(&signal_id(system, signal.code)?)
            .ok()?;
        Some((sat, self.cells[sat * self.signals.len() + sig] - 1))
    }
}

#[derive(Clone, Default)]
struct SatelliteValues {
    range: f64,
    rate: f64,
    info: u32,
}
#[derive(Clone, Default)]
struct CellValues {
    pseudorange: f64,
    phase: f64,
    rate: f64,
    lock: f64,
    half: u32,
    cnr: f64,
}

fn frequency(system: System, signal: &SignalObs, fcn: i64) -> f64 {
    if system == System::Glonass {
        i32::try_from(fcn - i64::from(msm::CHANNEL_OFFSET))
            .ok()
            .and_then(|channel| signal.code.glonass_frequency(channel))
    } else {
        signal.code.frequency(system)
    }
    .unwrap_or(0.0)
}

/// The satellite values. Rounded zero permits a later slot.
fn satellite_values(
    encoder: &Rtcm3Encoder,
    system: System,
    records: &[&SatObs],
    index: &Index,
) -> Vec<SatelliteValues> {
    let mut values = vec![SatelliteValues::default(); index.satellites.len()];
    for record in records {
        let fcn = encoder.fcn_glo(record.satellite);
        for (_, signal) in slots(record) {
            let Some((sat, _)) = index.positions(system, record, signal) else {
                continue;
            };
            let value = &mut values[sat];
            let p = self::value(signal.pseudorange);
            let d = float_value(signal.doppler);
            let frequency = frequency(system, signal, fcn);
            if value.range == 0.0 && p != 0.0 {
                value.range = round_c(p / msm::RANGE_MS / P2_10)
                    .map_or(0.0, |v| f64::from(v) * msm::RANGE_MS * P2_10);
            }
            if value.rate == 0.0 && d != 0.0 && frequency > 0.0 {
                value.rate = round_c(-d * CLIGHT / frequency).map_or(0.0, f64::from);
            }
            value.info = if system != System::Glonass {
                0
            } else if fcn < 0 {
                15
            } else {
                fcn as u32
            };
        }
    }
    values
}

/// The cell values. Every kind updates original slot history.
fn cell_values(
    encoder: &Rtcm3Encoder,
    epoch: &ObsEpoch,
    system: System,
    records: &[&SatObs],
    index: &Index,
    satellites: &[SatelliteValues],
    history: &mut History,
) -> Vec<CellValues> {
    let mut values = vec![CellValues::default(); index.count];
    for record in records {
        let fcn = encoder.fcn_glo(record.satellite);
        for (slot, signal) in slots(record) {
            let Some((sat, cell)) = index.positions(system, record, signal) else {
                continue;
            };
            let frequency = frequency(system, signal, fcn);
            let lambda = if frequency == 0.0 {
                0.0
            } else {
                CLIGHT / frequency
            };
            let p = value(signal.pseudorange);
            let l = value(signal.phase);
            let phase_present = l != 0.0 && lambda > 0.0;
            let d = float_value(signal.doppler);
            let p = if p == 0.0 {
                0.0
            } else {
                p - satellites[sat].range
            };
            let mut l = if phase_present {
                l * lambda - satellites[sat].range
            } else {
                0.0
            };
            let d = if d == 0.0 || lambda <= 0.0 {
                0.0
            } else {
                -d * lambda - satellites[sat].rate
            };
            let state = history.entry((record.satellite, slot)).or_default();
            let mut slip = signal.lli & 1 != 0;
            if slip || (l - state.phase_offset).abs() > MAX_FINE_PHASE {
                let cycles = (lambda > 0.0).then(|| round_c(l / lambda)).flatten();
                state.phase_offset = cycles.map_or(0.0, |cycles| f64::from(cycles) * lambda);
                if cycles.is_none() {
                    l = 0.0;
                }
                slip = true;
            }
            l -= state.phase_offset;
            let cell = &mut values[cell];
            // Alias collisions retain earlier nonzero fields, as in RTKLIB-EX.
            if p != 0.0 {
                cell.pseudorange = p;
            }
            if phase_present && l != 0.0 {
                cell.phase = l;
            }
            if d != 0.0 {
                cell.rate = d;
            }
            cell.lock = state.lock_elapsed(epoch.time, slip);
            cell.half = u32::from(signal.lli & 2 != 0);
            cell.cnr = float_value(signal.snr);
        }
    }
    values
}

/// The lock time indicator of a lock time in s. `COMPACT` (the thresholds of the compact
/// indicator) and `EXTENDED` (end, offset and divisor of each band of the extended
/// indicator) are RTKLIB-EX values.
fn lock_indicator(lock: f64, extended: bool) -> u32 {
    const COMPACT: [f64; 15] = [
        0.032, 0.064, 0.128, 0.256, 0.512, 1.024, 2.048, 4.096, 8.192, 16.384, 32.768, 65.536,
        131.072, 262.144, 524.288,
    ];
    const EXTENDED: [(f64, i64, i64); 21] = [
        (0.064, 0, 1),
        (0.128, 64, 2),
        (0.256, 256, 4),
        (0.512, 768, 8),
        (1.024, 2048, 16),
        (2.048, 5120, 32),
        (4.096, 12288, 64),
        (8.192, 28672, 128),
        (16.384, 65536, 256),
        (32.768, 147456, 512),
        (65.536, 327680, 1024),
        (131.072, 720896, 2048),
        (262.144, 1572864, 4096),
        (524.288, 3407872, 8192),
        (1048.576, 7340032, 16384),
        (2097.152, 15728640, 32768),
        (4194.304, 33554432, 65536),
        (8388.608, 71303168, 131072),
        (16777.216, 150994944, 262144),
        (33554.432, 318767104, 524288),
        (67108.864, 671088640, 1048576),
    ];
    if !extended {
        return COMPACT
            .iter()
            .position(|&end| lock < end)
            .unwrap_or(COMPACT.len()) as u32;
    }
    if lock < 0.0 {
        return 0;
    }
    for (end, add, divisor) in EXTENDED {
        if lock < end {
            return (((lock * MILLISECONDS_PER_SECOND) as i64 + add) / divisor) as u32;
        }
    }
    704
}

/// Fine pseudorange and phase sentinels, signed fields.
fn fine_range(value: f64, bits: usize, step: f64, bound: f64) -> i32 {
    if value == 0.0 || value.abs() > bound {
        return msm::invalid_field(bits);
    }
    round_c(value / msm::RANGE_MS / step).unwrap_or_else(|| msm::invalid_field(bits))
}

/// Satellite field writers, array order, not record order.
fn write_satellites(
    writer: &mut BitWriter,
    kind: u8,
    layout: &Layout,
    satellites: &[SatelliteValues],
) {
    let rough = |range: f64| round_c(range / msm::RANGE_MS / P2_10).unwrap_or(0) as u32;
    if kind >= 4 {
        for value in satellites {
            let int = if value.range <= 0.0
                || value.range > msm::RANGE_MS * f64::from(msm::RANGE_INVALID)
            {
                msm::RANGE_INVALID
            } else {
                rough(value.range) >> msm::RANGE_FINE_BITS
            };
            writer.unsigned(msm::RANGE_BITS, int);
        }
    }
    if layout.rates {
        for value in satellites {
            writer.unsigned(msm::EXTENDED_BITS, value.info);
        }
    }
    for value in satellites {
        let modulo =
            if value.range <= 0.0 || value.range > msm::RANGE_MS * f64::from(msm::RANGE_INVALID) {
                0
            } else {
                rough(value.range)
            };
        writer.unsigned(msm::RANGE_FINE_BITS, modulo);
    }
    if layout.rates {
        for value in satellites {
            let rate = if value.rate.abs() > f64::from(-msm::invalid_field(msm::RATE_BITS) - 1) {
                msm::invalid_field(msm::RATE_BITS)
            } else {
                round_c(value.rate).unwrap_or(msm::invalid_field(msm::RATE_BITS))
            };
            writer.signed(msm::RATE_BITS, rate);
        }
    }
}

/// Cell writers, each field over all active cells.
fn write_cells(writer: &mut BitWriter, layout: &Layout, cells: &[CellValues]) {
    if layout.pseudorange_bits > 0 {
        for cell in cells {
            writer.signed(
                layout.pseudorange_bits,
                fine_range(
                    cell.pseudorange,
                    layout.pseudorange_bits,
                    layout.pseudorange_step,
                    MAX_FINE_P,
                ),
            );
        }
    }
    if layout.phase_bits > 0 {
        for cell in cells {
            writer.signed(
                layout.phase_bits,
                fine_range(
                    cell.phase,
                    layout.phase_bits,
                    layout.phase_step,
                    MAX_FINE_PHASE,
                ),
            );
        }
        for cell in cells {
            writer.unsigned(
                layout.lock_bits,
                lock_indicator(cell.lock, layout.lock_bits == msm::MSM6.lock_bits),
            );
        }
        for cell in cells {
            writer.unsigned(msm::HALF_BITS, cell.half);
        }
    }
    if layout.cnr_bits > 0 {
        // A value above the field is written as its largest value, one below zero as 0
        // (`KD-RW13` of `Rtcm3Encoder`); a rounding outside `i32` stays 0.
        let largest = (1_i32 << layout.cnr_bits) - 1;
        for cell in cells {
            writer.unsigned(
                layout.cnr_bits,
                round_c(cell.cnr / layout.cnr_step).map_or(0, |units| units.clamp(0, largest))
                    as u32,
            );
        }
    }
    if layout.rates {
        for cell in cells {
            let invalid = msm::invalid_field(msm::FINE_RATE_BITS);
            // Largest value of the field; the invalid mark takes the lowest.
            let limit = -invalid - 1;
            let rate = if cell.rate == 0.0 || cell.rate.abs() > MAX_FINE_RATE {
                invalid
            } else {
                // A rate that rounds to the invalid mark or past the top is clamped
                // (`KD-RW12` of `Rtcm3Encoder`).
                round_c(cell.rate / msm::FINE_RATE_STEP)
                    .map_or(invalid, |units| units.clamp(-limit, limit))
            };
            writer.signed(msm::FINE_RATE_BITS, rate);
        }
    }
}

/// The MSM header and the kind layouts.
fn frame(
    encoder: &Rtcm3Encoder,
    number: u16,
    sync: bool,
    records: &[&SatObs],
    history: &mut History,
) -> Result<Rtcm3Frame, Error> {
    let (system, kind, layout) =
        message(number).ok_or_else(|| error(number, "no encoder for this MSM number"))?;
    let epoch = encoder
        .observations
        .epoch
        .as_ref()
        .ok_or_else(|| error(number, "no current observation input"))?;
    let index = Index::new(number, system, records)?;
    let header_time = encoder.observations.header_time.unwrap_or(epoch.time);
    let time = match system {
        System::Glonass => header_time.gps_to_utc() + GLONASS_TIME_OFFSET,
        System::BeiDou => header_time.gps_to_bdt(),
        _ => header_time,
    };
    let tow = time.to_gps_week().1;
    let epoch_ms = if system == System::Glonass {
        ((tow / DAY) as u32) << 27
            | round_c(tow % DAY * MILLISECONDS_PER_SECOND)
                .ok_or_else(|| error(number, "invalid observation time"))? as u32
    } else {
        round_c(tow * MILLISECONDS_PER_SECOND)
            .ok_or_else(|| error(number, "invalid observation time"))? as u32
    };
    let mut writer = BitWriter::new();
    writer.unsigned(NUMBER_BITS, u32::from(number));
    writer.unsigned(STATION_ID_BITS, u32::from(encoder.station_id));
    writer.unsigned(msm::TIME_OF_WEEK_BITS, epoch_ms);
    writer.unsigned(1, u32::from(sync));
    writer.unsigned(msm::ISSUE_BITS, u32::from(encoder.observations.issue));
    writer.unsigned(msm::SKIPPED_FIELD_BITS - msm::ISSUE_BITS, 0);
    for id in 1..=msm::SATELLITE_IDS {
        writer.unsigned(1, u32::from(index.satellites.contains(&(id as u8))));
    }
    for id in 1..=msm::SIGNAL_IDS {
        writer.unsigned(1, u32::from(index.signals.contains(&(id as u8))));
    }
    for &cell in &index.cells {
        writer.unsigned(1, u32::from(cell != 0));
    }
    let satellites = satellite_values(encoder, system, records, &index);
    let cells = cell_values(
        encoder,
        epoch,
        system,
        records,
        &index,
        &satellites,
        history,
    );
    write_satellites(&mut writer, kind, layout, &satellites);
    write_cells(&mut writer, layout, &cells);
    Rtcm3Frame::from_payload(&writer.into_bytes())
}

impl Rtcm3Encoder {
    /// One MSM frame, with atomic history commit only after the frame is complete.
    pub(super) fn encode_msm_single(
        &mut self,
        number: u16,
        sync: bool,
    ) -> Result<Rtcm3Frame, Error> {
        let epoch = self
            .observations
            .epoch
            .as_ref()
            .ok_or_else(|| error(number, "no current observation input"))?;
        let records = epoch.satellites.iter().collect::<Vec<_>>();
        let mut history = self.observations.history.clone();
        let frame = frame(self, number, sync, &records, &mut history)?;
        self.observations.history = history;
        Ok(frame)
    }

    /// Encodes complete MSM epoch for GPS, GLONASS, Galileo, QZSS or BeiDou, kinds 1–7.
    ///
    /// The split is the one of the RTKLIB-EX stream server: it counts source satellite
    /// records and distinct original codes. Source order stays; each piece builds its
    /// own masks. All nonfinal pieces have sync true. Last piece uses `sync`: true
    /// means another requested message follows. Empty system writes one empty header
    /// message.
    ///
    /// Gives [`Error::Rtcm3`] for unsupported number, absent input, more than 96 source
    /// records or impossible split. Returns complete frames or error; history unchanged
    /// on error. Use [`Self::encode`] for one frame with rectangle width at most 64.
    pub fn encode_msm(&mut self, number: u16, sync: bool) -> Result<Vec<Rtcm3Frame>, Error> {
        let (system, _, _) =
            message(number).ok_or_else(|| error(number, "no encoder for this MSM number"))?;
        let epoch = self
            .observations
            .epoch
            .as_ref()
            .ok_or_else(|| error(number, "no current observation input"))?;
        if epoch.satellites.len() > MAX_OBSERVATIONS {
            return Err(error(
                number,
                "MSM split supports at most 96 source records",
            ));
        }
        let records: Vec<_> = epoch
            .satellites
            .iter()
            .filter(|record| record.satellite.system() == system)
            .collect();
        let codes: BTreeSet<_> = records
            .iter()
            .flat_map(|record| slots(record).map(|(_, signal)| signal.code))
            .collect();
        if codes.len() > msm::MAX_CELLS {
            return Err(error(
                number,
                "too many original signal codes for MSM split",
            ));
        }
        let mut history = self.observations.history.clone();
        let mut frames = Vec::new();
        if codes.is_empty() || records.is_empty() {
            frames.push(frame(self, number, sync, &[], &mut history)?);
        } else {
            let size = msm::MAX_CELLS / codes.len();
            let total = records.len().div_ceil(size);
            for (i, piece) in records.chunks(size).enumerate() {
                frames.push(frame(
                    self,
                    number,
                    i + 1 < total || sync,
                    piece,
                    &mut history,
                )?);
            }
        }
        self.observations.history = history;
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    //! Source of the expected rules: the RTKLIB-EX source (read), unless a test names
    //! another source.

    use super::*;
    use crate::navmsg::bits::{P2_24, P2_29, P2_31};

    /// Thresholds and truncation.
    #[test]
    fn lock_thresholds_keep_strict_comparisons_and_truncation() {
        let compact = [
            0.032, 0.064, 0.128, 0.256, 0.512, 1.024, 2.048, 4.096, 8.192, 16.384, 32.768, 65.536,
            131.072, 262.144, 524.288,
        ];
        for (i, threshold) in compact.into_iter().enumerate() {
            assert_eq!(lock_indicator(threshold - 0.000_001, false), i as u32);
            assert_eq!(lock_indicator(threshold, false), i as u32 + 1);
        }
        for (seconds, expected) in [
            (0.0, 0),
            (0.0639, 63),
            (0.064, 64),
            (0.1279, 95),
            (0.128, 96),
            (30.0, 346),
            (60.0, 378),
            (67108.864, 704),
            (-1.0, 0),
        ] {
            assert_eq!(lock_indicator(seconds, true), expected);
        }
    }

    /// Sentinel and guard endpoints. Negative halves use floor(x+0.5).
    /// Integer-domain/nonfinite guards apply before casts. A NaN value and a rounded
    /// value outside the 32-bit integer are missing: known difference KD-RW10 of the
    /// documentation of `Rtcm3Encoder`, where the casts of RTKLIB-EX are undefined.
    /// Expected values follow the rule of rtklib2 for those cases.
    #[test]
    fn fine_fields_keep_c_zero_endpoints_and_negative_half() {
        for (bits, step, bound) in [
            (15, P2_24, MAX_FINE_P),
            (20, P2_29, MAX_FINE_P),
            (22, P2_29, MAX_FINE_PHASE),
            (24, P2_31, MAX_FINE_PHASE),
        ] {
            assert_eq!(fine_range(0.0, bits, step, bound), msm::invalid_field(bits));
            assert_ne!(
                fine_range(bound, bits, step, bound),
                msm::invalid_field(bits)
            );
            assert_eq!(
                fine_range(bound + 0.000_001, bits, step, bound),
                msm::invalid_field(bits)
            );
            assert_eq!(
                fine_range(-bound - 0.000_001, bits, step, bound),
                msm::invalid_field(bits)
            );
            assert_eq!(
                fine_range(f64::NAN, bits, step, bound),
                msm::invalid_field(bits)
            );
        }
        assert_eq!(
            fine_range(-msm::RANGE_MS * P2_29 / 2.0, 22, P2_29, MAX_FINE_PHASE),
            0
        );
        assert_eq!(round_c(f64::INFINITY), None);
        assert_eq!(round_c(f64::from(i32::MAX) + 1.0), None);
    }

    /// Field is 15 bit two's complement, -16384 is the invalid mark, as the MSM decoder
    /// of this crate and RTKLIB-EX read it. Expected low bits by hand: 16383 is 0x3FFF;
    /// -16383 is 32768 - 16383 = 16385; -16384 is 0x4000 = 16384. Rate 1.6384 is 16384
    /// units, 1.63838 rounds to 16384, 1.63834 rounds to 16383.
    #[test]
    fn fine_rate_edges_clamp_to_field_range() {
        use crate::navmsg::bits::get_bitu;
        const RATE_AT: usize = 15 + 22 + 4 + 1 + 6;
        for (rate, expected) in [
            (1.6384, 16383),
            (1.63838, 16383),
            (1.63834, 16383),
            (1.6383, 16383),
            (1.63841, 16384),
            (-1.6384, 16385),
            (-1.63838, 16385),
            (-1.63834, 16385),
            (-1.6383, 16385),
            (-1.63841, 16384),
            (0.0, 16384),
        ] {
            let mut writer = BitWriter::new();
            let cell = CellValues {
                rate,
                ..CellValues::default()
            };
            write_cells(&mut writer, &msm::MSM5, &[cell]);
            assert_eq!(
                get_bitu(&writer.into_bytes(), RATE_AT, 15),
                Some(expected),
                "rate {rate}"
            );
        }
    }
}
