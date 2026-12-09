// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The observation state of the RTCM 3 decoder and its helpers.
//!
//! The decoders of the observation messages share the state that C keeps in `rtcm_t`: the
//! epoch under construction (`rtcm->obs`), the carrier-phase rollover state (`rtcm->cp`),
//! the lock time state (`rtcm->lock`) and the GLONASS channel table (`rtcm->nav.glo_fcn`).
//! The helpers port `adjweek`, `adjday_glot`, `adjcp`, `lossoflock`, `snratio` and
//! `obsindex` (`src/rtcm3.c:198-275`).

use super::decoder::Rtcm3Decoder;
use crate::Error;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use rtklib2_core::obs::{ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::Satellite;
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;

/// Slots of a satellite: `NFREQ+NEXOBS` of the reference build, 4 + 3
/// (`testdata/reference/commands.txt`, build command of `convbin`; `src/rtklib.h:159-164`).
pub(super) const SLOTS: usize = 7;

/// Most records in an epoch (`MAXOBS`, `src/rtklib.h:253`).
const MAX_OBS: usize = 96;

/// Size of the table of GLONASS channels (`glo_fcn[32]`, `src/rtklib.h:890`).
const GLO_FCN_SIZE: usize = 32;

/// Offset of a stored GLONASS channel: the table holds `fcn+8`, 0 = not known
/// (`src/rtcm3.c:670-672`, `src/rtklib.h:890`).
const GLO_FCN_OFFSET: i32 = 8;

/// The reason of an error when the time of the decoder is not set.
const REASON_NO_TIME: &str = "time of the decoder is not set";

/// One record of the epoch under construction: C `obsd_t` (`src/rtklib.h:597`), with the
/// slots as arrays. A value of 0 means "no value".
#[derive(Clone, Debug)]
pub(super) struct ObsRecord {
    pub(super) time: Time,
    pub(super) satellite: Satellite,
    /// C `P`.
    pub(super) pseudorange: [f64; SLOTS],
    /// C `L`.
    pub(super) phase: [f64; SLOTS],
    /// C `SNR`.
    pub(super) snr: [f64; SLOTS],
    /// C `LLI`.
    pub(super) lli: [u8; SLOTS],
    /// C `code`; `None` = `CODE_NONE`.
    pub(super) code: [Option<Code>; SLOTS],
}

/// The state of one satellite: C `rtcm->lock` and `rtcm->cp`.
#[derive(Clone, Copy, Debug, Default)]
struct SatState {
    lock: [u16; SLOTS],
    cp: [f64; SLOTS],
}

/// The observation state of the decoder.
#[derive(Clone, Debug, Default)]
pub(super) struct ObsState {
    /// C `rtcm->obs`: the records in order of arrival.
    records: Vec<ObsRecord>,
    /// C `rtcm->lock` and `rtcm->cp`, per satellite.
    states: BTreeMap<Satellite, SatState>,
    /// C `rtcm->nav.glo_fcn`: channel + 8 per slot number - 1, 0 = not known.
    glo_fcn: [u8; GLO_FCN_SIZE],
}

/// The error of a message that needs the time when the decoder has none (the C clock is
/// not used).
fn no_time(number: u16) -> Error {
    Error::Rtcm3 {
        number,
        reason: REASON_NO_TIME,
    }
}

impl Rtcm3Decoder {
    /// C `obsindex` (`src/rtcm3.c:256-275`): the index of the record of `satellite` in the
    /// epoch under construction. A new record is added with all values 0; `None` when the
    /// epoch holds `MAXOBS` records already.
    pub(super) fn obsindex(&mut self, time: Time, satellite: Satellite) -> Option<usize> {
        let records = &mut self.obs.records;
        if let Some(index) = records.iter().position(|r| r.satellite == satellite) {
            return Some(index);
        }
        if records.len() >= MAX_OBS {
            return None;
        }
        records.push(ObsRecord {
            time,
            satellite,
            pseudorange: [0.0; SLOTS],
            phase: [0.0; SLOTS],
            snr: [0.0; SLOTS],
            lli: [0; SLOTS],
            code: [None; SLOTS],
        });
        Some(records.len() - 1)
    }

    /// The record `index` of the epoch under construction.
    pub(super) fn obs_record(&mut self, index: usize) -> &mut ObsRecord {
        &mut self.obs.records[index]
    }

    /// Time of the first record of the epoch under construction, `None` when it is empty
    /// (C `rtcm->obs.data[0].time`, `src/rtcm3.c:369`).
    pub(super) fn first_obs_time(&self) -> Option<Time> {
        self.obs.records.first().map(|record| record.time)
    }

    /// Empties the epoch under construction and clears the flag of a complete epoch: C
    /// `rtcm->obs.n=rtcm->obsflag=0` (`src/rtcm3.c:307`, `370`).
    pub(super) fn clear_obs(&mut self) {
        self.obs.records.clear();
        self.obs_complete = false;
    }

    /// Stores the channel of a GLONASS satellite when none is stored: C
    /// `nav.glo_fcn[prn-1]=fcn-7+8` (`src/rtcm3.c:670-672`, `725-727`). `fcn_plus_7` is the
    /// 5-bit field of the message.
    pub(super) fn store_glonass_channel(&mut self, prn: u8, fcn_plus_7: u32) {
        let Some(entry) = usize::from(prn)
            .checked_sub(1)
            .and_then(|index| self.obs.glo_fcn.get_mut(index))
        else {
            return;
        };
        if *entry == 0 {
            // 5 bits give 0 to 31, so the stored value is 1 to 32.
            *entry = (fcn_plus_7 as i32 - 7 + GLO_FCN_OFFSET) as u8;
        }
    }

    /// The channel number of a GLONASS slot (-7 to 24) that a message 1010 or 1012 gave, or
    /// `None` when none was seen. C keeps it in `nav.glo_fcn` (`src/rtklib.h:890`).
    pub fn glonass_channel(&self, prn: u8) -> Option<i32> {
        let index = usize::from(prn).checked_sub(1)?;
        match self.obs.glo_fcn.get(index) {
            Some(&stored) if stored != 0 => Some(i32::from(stored) - GLO_FCN_OFFSET),
            _ => None,
        }
    }

    /// The epoch under construction as an [`ObsEpoch`]: C `rtcm->obs`. A value of 0 is
    /// `None`; a slot with no code is left out. The time is the time of the first record,
    /// or the time of the decoder for an empty epoch (C has the time of an earlier epoch).
    pub(super) fn obs_epoch(&self, number: u16) -> Result<ObsEpoch, Error> {
        let time = match self.obs.records.first() {
            Some(record) => record.time,
            None => self.time().ok_or_else(|| no_time(number))?,
        };
        let value = |x: f64| (x != 0.0).then_some(x);
        let satellites = self
            .obs
            .records
            .iter()
            .map(|record| SatObs {
                satellite: record.satellite,
                signals: (0..SLOTS)
                    .filter_map(|slot| {
                        Some(SignalObs {
                            code: record.code[slot]?,
                            pseudorange: value(record.pseudorange[slot]),
                            phase: value(record.phase[slot]),
                            doppler: None,
                            snr: value(record.snr[slot]),
                            lli: record.lli[slot],
                        })
                    })
                    .collect(),
            })
            .collect();
        Ok(ObsEpoch {
            time,
            satellites,
            code_selection: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::sat::System;

    fn gps(prn: u8) -> Satellite {
        Satellite::new(System::Gps, prn).unwrap()
    }

    fn time() -> Time {
        Time::from_gps_week(1562, 515_220.0).unwrap()
    }

    /// `obsindex` (`src/rtcm3.c:256-275`): a known satellite gives its index, a new one
    /// is added with zeros, and the 97th record is refused (`MAXOBS` 96, `:263`).
    #[test]
    fn obsindex_finds_adds_and_limits() {
        let mut decoder = Rtcm3Decoder::new();
        assert_eq!(decoder.obsindex(time(), gps(5)), Some(0));
        assert_eq!(decoder.obsindex(time(), gps(7)), Some(1));
        assert_eq!(decoder.obsindex(time(), gps(5)), Some(0));
        let record = decoder.obs_record(1);
        assert_eq!(record.pseudorange, [0.0; SLOTS]);
        assert_eq!(record.code, [None; SLOTS]);
        // 32 GPS and 64 more satellites fill the epoch; the next one is refused.
        let mut decoder = Rtcm3Decoder::new();
        let sbas = (120..=158).map(|p| Satellite::new(System::Sbas, p).unwrap());
        let others = (1..=27).map(|p| Satellite::new(System::Glonass, p).unwrap());
        let all: Vec<Satellite> = (1..=32).map(gps).chain(sbas).chain(others).collect();
        for (n, satellite) in all.iter().take(MAX_OBS).enumerate() {
            assert_eq!(decoder.obsindex(time(), *satellite), Some(n));
        }
        assert_eq!(decoder.obsindex(time(), all[MAX_OBS]), None);
        assert_eq!(decoder.obsindex(time(), all[0]), Some(0));
    }

    /// A value of 0 is `None`, and a slot with no code is left out.
    #[test]
    fn epoch_leaves_out_zero_values_and_empty_slots() {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(time());
        let index = decoder.obsindex(time(), gps(5)).unwrap();
        let record = decoder.obs_record(index);
        record.code[1] = Some(Code::L2W);
        record.pseudorange[1] = 2.0e7;
        record.lli[1] = 1;
        let epoch = decoder.obs_epoch(1004).unwrap();
        assert_eq!(epoch.time, time());
        let signals = &epoch.satellites[0].signals;
        assert_eq!(signals.len(), 1);
        assert_eq!(signals[0].code, Code::L2W);
        assert_eq!(signals[0].pseudorange, Some(2.0e7));
        assert_eq!((signals[0].phase, signals[0].snr), (None, None));
        assert_eq!(signals[0].lli, 1);
    }

    /// The channel table keeps the first channel (`src/rtcm3.c:670-672`): the field is
    /// `fcn+7` and the table `fcn+8`, so a field of 0 is channel -7.
    #[test]
    fn glonass_channel_keeps_the_first_value() {
        let mut decoder = Rtcm3Decoder::new();
        assert_eq!(decoder.glonass_channel(3), None);
        decoder.store_glonass_channel(3, 0);
        decoder.store_glonass_channel(3, 10);
        assert_eq!(decoder.glonass_channel(3), Some(-7));
        decoder.store_glonass_channel(4, 31);
        assert_eq!(decoder.glonass_channel(4), Some(24));
        assert_eq!(decoder.glonass_channel(0), None);
        assert_eq!(decoder.glonass_channel(33), None);
    }
}
