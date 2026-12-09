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
}
