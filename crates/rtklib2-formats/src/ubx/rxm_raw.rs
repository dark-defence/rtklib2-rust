// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! UBX-RXM-RAW of u-blox 6 receivers: the raw measurements of one epoch.
//!
//! The message is not in UBX-22008968 R01. The layout is the one that C reads
//! (`decode_rxmraw`, `src/rcv/ublox.c:302-376` at the reference commit). The id and the
//! name come from C (`ID_RXMRAW`, `src/rcv/ublox.c:90`; comment `src/rcv/ublox.c:301`).
//! [`RxmRaw`] holds the fields that C reads. [`RxmRaw::epoch`] makes an [`ObsEpoch`] from
//! them. The state of C (`raw->time`, `raw->lockt`) is not kept here, see KD-U6-3.
//!
//! The options `-TADJ` (`src/rcv/ublox.c:316-318`, `333-337`) and `-INVCP`
//! (`src/rcv/ublox.c:351-353`) of C are not ported.
//!
//! # Layout (C offsets, little-endian)
//!
//! Header: `iTOW` U4 in ms at 0 (C reads it as unsigned), `week` U2 at 4, `numSV` U1 at 6,
//! one reserved byte at 7. Then `numSV` records of 24 bytes: `cpMes` R8 (phase, cycles) at
//! 0, `prMes` R8 (pseudorange, m) at 8, `doMes` R4 (Doppler, Hz) at 16, `sv` U1 (PRN) at
//! 20, `mesQI` U1 at 21 (C does not read it), `cno` I1 (SNR, dB-Hz) at 22, `lli` U1 at 23.
//!
//! Epochs use [`CodeSelection::decoder_slots`]; each emitted signal claims slot 0.
//!
//! # Rules of the epoch
//!
//! - The time is `Time::from_gps_week(week, iTOW * 0.001)` (`src/rcv/ublox.c:326`). Week 0
//!   gives no epoch (`src/rcv/ublox.c:328-331`).
//! - Every record has the code `L1C` (`src/rcv/ublox.c:348`), the LLI byte as the receiver
//!   sends it (`src/rcv/ublox.c:347`) and the SNR of `cno` as an integer
//!   (`src/rcv/ublox.c:346`).
//! - PRN 120 and above is SBAS, else GPS (`MINPRNSBS`, `src/rtklib.h:244`;
//!   `src/rcv/ublox.c:354`). A PRN with no satellite skips the record
//!   (`src/rcv/ublox.c:354-357`).
//! - A value of 0.0 is `None`, the same rule as [`RawxDecoder`](super::rawx::RawxDecoder)
//!   (C writes 0.0 as blank, `src/rinex.c:2359-2360`). A pseudorange, phase or Doppler that
//!   is not finite is `None` too (KD-U6-6).
//! - Two records of one PRN in one message give one satellite: the later record replaces
//!   the earlier one, as for one code in RXM-RAWX (KD-U6-5).
//!
//! # Known differences from C
//!
//! - KD-U6-1. A payload below `8 + 24 * numSV` bytes is an error ([`Error::Ubx`]; the
//!   decoder counts it in `bad_messages`). C tests `raw->len<12+24*nsat`
//!   (`src/rcv/ublox.c:320`), where `raw->len` is the payload plus 8, so it accepts a
//!   payload 4 bytes short and reads past it.
//! - KD-U6-3. The lock time of RXM-RAW is not kept. C writes `raw->lockt` here
//!   (`src/rcv/ublox.c:360-362`) and passes it to a later RXM-RAWX message of the same
//!   satellite (`src/rcv/ublox.c:503`, `507`). The results are the same for a log with
//!   only one of the two messages.
//! - KD-U6-4. Every record of a message is read. C reads at most `MAXOBS` 96 records
//!   (`i<nsat&&i<MAXOBS`, `src/rcv/ublox.c:340`; `src/rtklib.h:253`). Same as K2 of
//!   [`rawx`](super::rawx). It differs only for a message with more than 96 records and,
//!   with the half-cycle correction of the converter, at the other epochs of a span that
//!   a record after the 96th changes here (`update_halfc`, `src/convrnx.c:667-705`).
//!   Stream conversion can carry changed records into later encoder phase/lock history.
//! - KD-U6-5. Two records of one PRN in one message give one satellite, with the values of
//!   the later record. C keeps both records (`src/rcv/ublox.c:340-371`): `convbin` writes
//!   the satellite twice in the epoch (`src/convrnx.c:1087`; `outrnxobsb`,
//!   `src/rinex.c:2483-2504`); `rtksvr` keeps one through `sortobs` (`src/rtksvr.c:175`,
//!   `src/rtkcmn.c:3118-3128`), and `qsort` decides which one. It differs only for a
//!   message that repeats a PRN and, with the half-cycle correction of the converter, at
//!   the other epochs of a span that the earlier record changes in C (`update_halfc`,
//!   `src/convrnx.c:667-705`).
//!   Stream conversion can also carry changed slots into later encoder phase/lock history.
//! - KD-U6-6. A pseudorange, phase or Doppler that is not finite (NaN or infinity) is `None`.
//!   C keeps the value (`src/rcv/ublox.c:342-344`), and `convbin` writes `nan` in the RINEX
//!   field (`outrnxobsf`, `src/rinex.c:2363`). It differs only for a message with such a
//!   value and, with the half-cycle correction of the converter, at the other epochs of a
//!   span that such a phase changes in C (`update_halfc` takes it as a phase,
//!   `src/convrnx.c:672`).
//!   Stream conversion can carry changed phase/LLI into later encoder phase/lock history
//!   (`src/streamsvr.c:138-148`; `src/rtcm3e.c:2080-2112`). These later frames are also
//!   within the three scopes above.
//!
//! ```
//! use rtklib2_formats::ubx::Message;
//! use rtklib2_formats::ubx::rxm_raw::RxmRaw;
//!
//! // Week 1481, iTOW 100000 ms, no record.
//! let payload = [0xa0, 0x86, 0x01, 0x00, 0xc9, 0x05, 0, 0];
//! let message = RxmRaw::from_payload(&payload).unwrap();
//! let epoch = message.epoch().unwrap();
//! assert_eq!(epoch.time.to_gps_week().0, 1481);
//! assert!(epoch.satellites.is_empty());
//! ```

use alloc::vec::Vec;

use rtklib2_core::obs::{CodeSelection, ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;

use super::Message;
use super::frame::Fields;
use super::rawx::measured;
use crate::Error;

/// Class of UBX-RXM (3.17).
const CLASS_RXM: u8 = 0x02;

/// Id of UBX-RXM-RAW. C: `ID_RXMRAW 0x0210`, `src/rcv/ublox.c:90`.
const ID_RXM_RAW: u8 = 0x10;

/// Size of the part before the records: 8 bytes. C: `p+=8` (`src/rcv/ublox.c:340`). The
/// length test of C counts only 4 of them (`src/rcv/ublox.c:320`, KD-U6-1).
const HEADER_LEN: usize = 8;

/// Size of one record: 24 bytes (`p+=24`, `src/rcv/ublox.c:340`).
const RECORD_LEN: usize = 24;

// Offsets inside the header (`src/rcv/ublox.c:319`, `324-325`).
const ITOW_AT: usize = 0;
const WEEK_AT: usize = 4;
const NUM_SV_AT: usize = 6;

// Offsets inside a record (`src/rcv/ublox.c:342-347`, relative to the record).
const CP_MES_AT: usize = 0;
const PR_MES_AT: usize = 8;
const DO_MES_AT: usize = 16;
const SV_AT: usize = 20;
const CNO_AT: usize = 22;
const LLI_AT: usize = 23;

/// Seconds in one millisecond: C `tow*0.001` (`src/rcv/ublox.c:326`).
const SECONDS_PER_MS: f64 = 0.001;

/// The smallest PRN of an SBAS satellite. C: `MINPRNSBS`, `src/rtklib.h:244`.
const MIN_PRN_SBAS: u8 = 120;

/// The satellite of a PRN of RXM-RAW or RXM-SFRB: SBAS from PRN 120, else GPS. C:
/// `satno(MINPRNSBS<=prn?SYS_SBS:SYS_GPS,prn)` (`src/rcv/ublox.c:354`); the same rule in
/// `src/rcv/ublox.c:1291-1293`. `None` when `satno` gives 0 (a PRN outside the range of
/// its system).
pub(crate) fn rxm_satellite(prn: u8) -> Option<Satellite> {
    let system = if prn >= MIN_PRN_SBAS {
        System::Sbas
    } else {
        System::Gps
    };
    Satellite::new(system, prn).ok()
}

/// One record of UBX-RXM-RAW: the measurement of one satellite (the fields that C reads).
#[derive(Clone, Debug, PartialEq)]
pub struct RxmRawRecord {
    /// `cpMes`: carrier phase (cycles).
    pub phase_cycles: f64,
    /// `prMes`: pseudorange (m).
    pub pseudorange_m: f64,
    /// `doMes`: Doppler (Hz). R4 widened.
    pub doppler_hz: f64,
    /// `sv`: the PRN as the receiver sends it.
    pub prn: u8,
    /// `cno`: signal strength (dB-Hz). C reads it as I1 (`src/rcv/ublox.c:346`).
    pub snr_dbhz: i8,
    /// `lli`: loss of lock indicator, as the receiver sends it.
    pub lli: u8,
}

/// UBX-RXM-RAW: the time and the records of one epoch.
#[derive(Clone, Debug, PartialEq)]
pub struct RxmRaw {
    /// `iTOW`: time of week (ms).
    pub itow_ms: u32,
    /// `week`: GPS week number.
    pub week: u16,
    /// The records, in the order of the message.
    pub records: Vec<RxmRawRecord>,
}

fn record(fields: &Fields<'_>, n: usize) -> Result<RxmRawRecord, Error> {
    let at = |offset: usize| HEADER_LEN + n * RECORD_LEN + offset;
    Ok(RxmRawRecord {
        phase_cycles: fields.r8(at(CP_MES_AT))?,
        pseudorange_m: fields.r8(at(PR_MES_AT))?,
        doppler_hz: f64::from(fields.r4(at(DO_MES_AT))?),
        prn: fields.u1(at(SV_AT))?,
        snr_dbhz: fields.i1(at(CNO_AT))?,
        lli: fields.u1(at(LLI_AT))?,
    })
}

impl Message for RxmRaw {
    const CLASS: u8 = CLASS_RXM;
    const ID: u8 = ID_RXM_RAW;
    const NAME: &'static str = "RXM-RAW";

    /// Reads the message. A payload below `8 + 24 * numSV` bytes gives [`Error::Ubx`]
    /// (KD-U6-1). A longer payload is accepted; the bytes after the last record are
    /// ignored, as C does.
    fn from_payload(payload: &[u8]) -> Result<RxmRaw, Error> {
        let fields = Fields::new(CLASS_RXM, ID_RXM_RAW, payload);
        fields.expect_min_len(HEADER_LEN)?;
        let count = usize::from(fields.u1(NUM_SV_AT)?);
        fields.expect_min_len(HEADER_LEN + count * RECORD_LEN)?;
        let records = (0..count)
            .map(|n| record(&fields, n))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RxmRaw {
            itow_ms: fields.u4(ITOW_AT)?,
            week: fields.u2(WEEK_AT)?,
            records,
        })
    }
}

impl RxmRaw {
    /// The epoch of the message. C: `decode_rxmraw`, `src/rcv/ublox.c:302-376`.
    ///
    /// Returns `None` when the message gives no epoch: week 0 (`src/rcv/ublox.c:328-331`)
    /// or a time that [`Time::from_gps_week`] rejects. A message with no usable record
    /// gives an epoch with no satellite, as C gives `obs.n=0` (`src/rcv/ublox.c:374`).
    pub fn epoch(&self) -> Option<ObsEpoch> {
        if self.week == 0 {
            return None;
        }
        let time = Time::from_gps_week(
            i32::from(self.week),
            f64::from(self.itow_ms) * SECONDS_PER_MS,
        )
        .ok()?;
        let mut satellites: Vec<SatObs> = Vec::new();
        for record in &self.records {
            let Some(satellite) = rxm_satellite(record.prn) else {
                continue; // src/rcv/ublox.c:354-357
            };
            let signal = SignalObs {
                source_slot: Some(0),
                code: Code::L1C, // src/rcv/ublox.c:348
                pseudorange: measured(record.pseudorange_m),
                phase: measured(record.phase_cycles),
                doppler: measured(record.doppler_hz),
                snr: measured(f64::from(record.snr_dbhz)),
                lli: record.lli,
            };
            let signals = alloc::vec![signal];
            match satellites.iter_mut().find(|s| s.satellite == satellite) {
                Some(existing) => existing.signals = signals,
                None => satellites.push(SatObs { satellite, signals }),
            }
        }
        Some(ObsEpoch {
            time,
            satellites,
            code_selection: Some(CodeSelection::decoder_slots()),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::Frame;
    use super::super::frame::PayloadWriter;
    use super::*;

    // Sources of the expected values: the C lines of `decode_rxmraw` that each test names
    // (`src/rcv/ublox.c:302-376` at the reference commit), worked by hand. Every payload
    // is written byte by byte by `PayloadWriter` from the offsets of the module
    // documentation. No expected value comes from the decoder.

    /// iTOW 345600500 ms (96 h 0 min 0.5 s of the week), week 1481.
    const ITOW_MS: u32 = 345_600_500;
    const WEEK: u16 = 1481;

    /// One record as the receiver writes it: 24 bytes (`src/rcv/ublox.c:342-347`).
    fn put_record(w: &mut PayloadWriter, record: &RxmRawRecord) {
        w.put_r8(record.phase_cycles)
            .put_r8(record.pseudorange_m)
            .put_r4(record.doppler_hz as f32)
            .put_u1(record.prn)
            .put_u1(9) // mesQI, not read
            .put_i1(record.snr_dbhz)
            .put_u1(record.lli);
    }

    /// The payload of a message: header (`src/rcv/ublox.c:319`, `324-325`), then records.
    pub(crate) fn payload(itow_ms: u32, week: u16, records: &[RxmRawRecord]) -> Vec<u8> {
        let mut w = PayloadWriter::new();
        w.put_u4(itow_ms)
            .put_u2(week)
            .put_u1(u8::try_from(records.len()).unwrap())
            .put_u1(0);
        for record in records {
            put_record(&mut w, record);
        }
        w.finish()
    }

    pub(crate) fn rec(prn: u8) -> RxmRawRecord {
        RxmRawRecord {
            phase_cycles: 107_061_767.5,
            pseudorange_m: 20_373_182.25,
            doppler_hz: -242.5,
            prn,
            snr_dbhz: 49,
            lli: 0,
        }
    }

    fn message(records: &[RxmRawRecord]) -> RxmRaw {
        RxmRaw::from_payload(&payload(ITOW_MS, WEEK, records)).unwrap()
    }

    /// Every field has its C offset: the bytes are written one by one here, in the order
    /// of the offsets of the module documentation (header 8 bytes, record 24 bytes).
    #[test]
    fn fields_are_read_at_the_c_offsets() {
        let mut bytes = vec![
            0xf4, 0x71, 0x99, 0x14, // iTOW 345600500 = 0x149971F4 (little-endian)
            0xc9, 0x05, // week 1481 = 0x05C9
            2, 0, // numSV, reserved
        ];
        // Record 1: cpMes 2.0, prMes 3.0, doMes -1.5, sv 18, mesQI 5, cno -3, lli 0x41.
        bytes.extend(2.0f64.to_le_bytes());
        bytes.extend(3.0f64.to_le_bytes());
        bytes.extend((-1.5f32).to_le_bytes());
        bytes.extend([18, 5, 0xfd, 0x41]);
        // Record 2: cpMes -4.0, prMes 5.0, doMes 6.0, sv 129, mesQI 0, cno 44, lli 1.
        bytes.extend((-4.0f64).to_le_bytes());
        bytes.extend(5.0f64.to_le_bytes());
        bytes.extend(6.0f32.to_le_bytes());
        bytes.extend([129, 0, 44, 1]);
        let message = RxmRaw::from_payload(&bytes).unwrap();
        assert_eq!((message.itow_ms, message.week), (ITOW_MS, WEEK));
        assert_eq!(
            message.records,
            vec![
                RxmRawRecord {
                    phase_cycles: 2.0,
                    pseudorange_m: 3.0,
                    doppler_hz: -1.5,
                    prn: 18,
                    snr_dbhz: -3,
                    lli: 0x41,
                },
                RxmRawRecord {
                    phase_cycles: -4.0,
                    pseudorange_m: 5.0,
                    doppler_hz: 6.0,
                    prn: 129,
                    snr_dbhz: 44,
                    lli: 1,
                },
            ]
        );
        // through a frame: class 0x02, id 0x10
        let frame = Frame::new(RxmRaw::CLASS, RxmRaw::ID, bytes).unwrap();
        assert_eq!(frame.decode::<RxmRaw>().unwrap().unwrap(), message);
        assert!(Frame::poll(0x02, 0x11).decode::<RxmRaw>().is_none());
    }

    /// The time is `week` and `iTOW * 0.001` (`src/rcv/ublox.c:326`): 345600500 ms are
    /// 345600.5 s, by hand from that line. K4: the week and the second come from
    /// `Time::to_gps_week`.
    #[test]
    fn epoch_time_and_values() {
        let epoch = message(&[rec(18)]).epoch().unwrap();
        let (week, tow) = epoch.time.to_gps_week();
        assert_eq!(week, 1481);
        assert_eq!(tow, f64::from(345_600_500_u32) * 0.001);
        assert_eq!(epoch.satellites.len(), 1);
        let sat = &epoch.satellites[0];
        assert_eq!(sat.satellite.to_string(), "G18");
        assert_eq!(
            sat.signals,
            vec![SignalObs {
                source_slot: Some(0),
                code: Code::L1C,
                pseudorange: Some(20_373_182.25),
                phase: Some(107_061_767.5),
                doppler: Some(-242.5),
                snr: Some(49.0),
                lli: 0,
            }]
        );
    }

    /// The LLI byte is kept whole (`src/rcv/ublox.c:347`).
    #[test]
    fn lli_byte_is_kept() {
        let mut record = rec(5);
        record.lli = 0xa5;
        let epoch = message(&[record]).epoch().unwrap();
        assert_eq!(epoch.satellites[0].signals[0].lli, 0xa5);
    }

    /// A value of 0.0 is `None` (`src/rinex.c:2359-2360`: C writes it as blank).
    #[test]
    fn zero_values_are_none() {
        let mut record = rec(5);
        record.phase_cycles = 0.0;
        record.pseudorange_m = 0.0;
        record.doppler_hz = 0.0;
        record.snr_dbhz = 0;
        let epoch = message(&[record]).epoch().unwrap();
        let signal = &epoch.satellites[0].signals[0];
        assert_eq!(
            (signal.pseudorange, signal.phase, signal.doppler, signal.snr),
            (None, None, None, None)
        );
    }

    /// Week 0 gives no epoch (`src/rcv/ublox.c:328-331`).
    #[test]
    fn week_zero_gives_no_epoch() {
        let message = RxmRaw::from_payload(&payload(ITOW_MS, 0, &[rec(5)])).unwrap();
        assert!(message.epoch().is_none());
    }

    /// PRN 120 and above is SBAS, else GPS; a PRN with no satellite skips the record
    /// (`src/rcv/ublox.c:354-357`, `MINPRNSBS` 120, GPS PRN 1 to 32, SBAS PRN 120 to 158
    /// of `src/rtklib.h:167-168`, `244-245`).
    #[test]
    fn prn_rule() {
        let records: Vec<RxmRawRecord> = [0, 1, 32, 33, 119, 120, 129, 158, 159, 255]
            .into_iter()
            .map(rec)
            .collect();
        let epoch = message(&records).epoch().unwrap();
        let found: Vec<(System, u8)> = epoch
            .satellites
            .iter()
            .map(|sat| (sat.satellite.system(), sat.satellite.prn()))
            .collect();
        assert_eq!(
            found,
            [
                (System::Gps, 1),
                (System::Gps, 32),
                (System::Sbas, 120),
                (System::Sbas, 129),
                (System::Sbas, 158),
            ]
        );
    }

    /// KD-U6-5: two records of one PRN give one satellite; the later record wins.
    #[test]
    fn later_record_of_one_prn_wins() {
        let mut later = rec(7);
        later.pseudorange_m = 1.0;
        let epoch = message(&[rec(7), rec(9), later]).epoch().unwrap();
        assert_eq!(epoch.satellites.len(), 2);
        assert_eq!(epoch.satellites[0].satellite.prn(), 7);
        assert_eq!(epoch.satellites[0].signals[0].pseudorange, Some(1.0));
    }

    /// KD-U6-6: a phase, pseudorange or Doppler that is not finite is `None`; the other
    /// values are those of the record.
    #[test]
    fn values_that_are_not_finite_are_none() {
        let good = message(&[rec(7)]).epoch().unwrap().satellites[0].signals[0].clone();
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut phase = rec(7);
            phase.phase_cycles = bad;
            let mut pseudorange = rec(7);
            pseudorange.pseudorange_m = bad;
            let mut doppler = rec(7);
            doppler.doppler_hz = bad;
            for (record, expected) in [
                (
                    phase,
                    SignalObs {
                        source_slot: Some(0),
                        phase: None,
                        ..good.clone()
                    },
                ),
                (
                    pseudorange,
                    SignalObs {
                        source_slot: Some(0),
                        pseudorange: None,
                        ..good.clone()
                    },
                ),
                (
                    doppler,
                    SignalObs {
                        source_slot: Some(0),
                        doppler: None,
                        ..good.clone()
                    },
                ),
            ] {
                let epoch = message(&[record]).epoch().unwrap();
                assert_eq!(epoch.satellites[0].signals[0], expected);
            }
        }
        assert_eq!(good.phase, Some(107_061_767.5));
        assert_eq!(good.doppler, Some(-242.5));
    }

    /// KD-U6-4: no cap at 96 records (C `i<MAXOBS`, `src/rcv/ublox.c:340`). 97 records:
    /// PRN 1 to 32 three times, then SBAS PRN 120 as record 97. All 97 are read and the
    /// epoch holds 33 satellites; with the cap of C, PRN 120 is not in it.
    #[test]
    fn more_than_96_records_are_read() {
        let mut records: Vec<RxmRawRecord> = (0..96u8).map(|n| rec(1 + n % 32)).collect();
        records.push(rec(120));
        let message = message(&records);
        assert_eq!(message.records.len(), 97);
        assert_eq!(message.epoch().unwrap().satellites.len(), 33);
    }

    /// The length rule: payload below `8 + 24 * numSV` is an error (KD-U6-1); a longer
    /// payload is accepted. By hand from `src/rcv/ublox.c:320`: C accepts a payload that
    /// is 4 bytes short (`raw->len` is the payload plus 8).
    #[test]
    fn short_payload_is_an_error() {
        assert!(RxmRaw::from_payload(&[]).is_err());
        assert!(RxmRaw::from_payload(&[0; 7]).is_err());
        assert_eq!(RxmRaw::from_payload(&[0; 8]).unwrap().records.len(), 0);
        let full = payload(ITOW_MS, WEEK, &[rec(1), rec(2)]);
        assert_eq!(full.len(), 8 + 2 * 24);
        for cut in [1, 4, 24] {
            assert!(RxmRaw::from_payload(&full[..full.len() - cut]).is_err());
        }
        // numSV says 3, the payload holds 2 records
        let mut bytes = full.clone();
        bytes[6] = 3;
        assert!(RxmRaw::from_payload(&bytes).is_err());
        // bytes after the last record are ignored
        let mut bytes = full;
        bytes.extend([0xee; 5]);
        assert_eq!(RxmRaw::from_payload(&bytes).unwrap().records.len(), 2);
    }

    #[test]
    fn id_and_name() {
        assert_eq!(
            (RxmRaw::CLASS, RxmRaw::ID, RxmRaw::NAME),
            (0x02, 0x10, "RXM-RAW")
        );
    }
}
