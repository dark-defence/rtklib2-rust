// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Shared RTCM 3 observation constants, decoder state and its helpers.
//!
//! The decoders of the observation messages share the state that C keeps in `rtcm_t`: the
//! epoch under construction (`rtcm->obs`), the carrier-phase rollover state (`rtcm->cp`),
//! the lock time state (`rtcm->lock`) and the GLONASS channel table (`rtcm->nav.glo_fcn`).
//! The helpers port `adjweek`, `adjday_glot`, `adjcp`, `lossoflock`, `snratio` and
//! `obsindex` (`src/rtcm3.c:198-275`).

use super::decoder::{Rtcm3Decoder, time_error};
use crate::Error;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use rtklib2_core::obs::{CodeSelection, ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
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

/// A phase rollover step in cycles (`src/rtcm3.c:238-239`; `src/rtcm3e.c:241`).
pub(super) const PHASE_ROLLOVER: f64 = 1500.0;

/// Half a phase rollover in cycles (`src/rtcm3.c:238-239`; `src/rtcm3e.c:241`).
pub(super) const HALF_PHASE_ROLLOVER: f64 = 750.0;

/// Smallest signal to noise ratio that is dropped, in dB-Hz (`100.0`, `src/rtcm3.c:253`).
const SNR_LIMIT: f64 = 100.0;

/// A day in s (`86400.0`, `src/rtcm3.c:228`; `src/rtcm3e.c:351,2145`).
pub(super) const DAY: f64 = 86_400.0;

/// Half a day in s (`43200.0`, `src/rtcm3.c:229-230`).
const HALF_DAY: f64 = 43_200.0;

/// GLONASS time is UTC plus 3 hours, in s (`src/rtcm3.c:226,232`; `src/rtcm3e.c:350`).
pub(super) const GLONASS_TIME_OFFSET: f64 = 10_800.0;

/// One record of the epoch under construction: C `obsd_t` (`src/rtklib.h:588-603`), with
/// the slots as arrays. A value of 0 means "no value".
#[derive(Clone, Debug)]
pub(super) struct ObsRecord {
    pub(super) time: Time,
    pub(super) satellite: Satellite,
    /// C `P`.
    pub(super) pseudorange: [f64; SLOTS],
    /// C `L`.
    pub(super) phase: [f64; SLOTS],
    /// C `D`: the Doppler in Hz, a `float` in C (`src/rtklib.h:596`). Only the MSM
    /// messages write it (`src/rtcm3.c:2263-2266`).
    pub(super) doppler: [f64; SLOTS],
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
    /// C `adjweek` (`src/rtcm3.c:198-209`): completes the time of week `tow` with the week of
    /// the time of the decoder, moves it by one week when it is more than half a week away,
    /// and sets the time of the decoder. The rule of `Time::adjust_week` is the same
    /// (`src/rinex.c:161-167`: a time difference, strict, 302400 s). Without a time C takes
    /// the clock of the computer (`src/rtcm3.c:204`); here it is an error.
    pub(super) fn adjweek(&mut self, tow: f64, number: u16) -> Result<Time, Error> {
        let reference = self.time_for(number)?;
        let (week, _) = reference.to_gps_week();
        let time = Time::from_gps_week(week, tow).map_err(|_| time_error(number))?;
        let time = time.adjust_week(reference);
        self.set_time(time);
        Ok(time)
    }

    /// C `adjday_glot` (`src/rtcm3.c:219-233`): completes the GLONASS time of day `tod` (s,
    /// Moscow time) with the day of the time of the decoder, sets the time of the decoder
    /// and returns it. It works in GLONASS time, UTC + 3 h, so the day changes at 21:00
    /// UTC. A time of day more than half a day away moves by one day (`229-230`).
    pub(super) fn adjday_glot(&mut self, tod: f64, number: u16) -> Result<Time, Error> {
        let reference = self.time_for(number)?;
        let glonass_time = reference.gps_to_utc() + GLONASS_TIME_OFFSET;
        let (week, tow) = glonass_time.to_gps_week();
        let tod_p = tow % DAY;
        let tow = tow - tod_p;
        let tod = if tod < tod_p - HALF_DAY {
            tod + DAY
        } else if tod > tod_p + HALF_DAY {
            tod - DAY
        } else {
            tod
        };
        let time = Time::from_gps_week(week, tow + tod).map_err(|_| time_error(number))?;
        let time = (time - GLONASS_TIME_OFFSET).utc_to_gps();
        self.set_time(time);
        Ok(time)
    }

    /// C `adjcp` (`src/rtcm3.c:235-242`): moves the phase `cp` (cycles) by 1500 cycles when
    /// it is more than 750 cycles from the last phase of the satellite and slot, and stores
    /// it. A stored 0 means no earlier phase.
    pub(super) fn adjcp(&mut self, satellite: Satellite, slot: usize, cp: f64) -> f64 {
        let state = self.obs.states.entry(satellite).or_default();
        let last = &mut state.cp[slot];
        let cp = if *last == 0.0 {
            cp
        } else if cp < *last - HALF_PHASE_ROLLOVER {
            cp + PHASE_ROLLOVER
        } else if cp > *last + HALF_PHASE_ROLLOVER {
            cp - PHASE_ROLLOVER
        } else {
            cp
        };
        *last = cp;
        cp
    }

    /// C `lossoflock` (`src/rtcm3.c:244-249`): the loss of lock indicator, 1 when the lock
    /// time is 0 twice in a row or smaller than the last one; stores the lock time.
    pub(super) fn lossoflock(&mut self, satellite: Satellite, slot: usize, lock: u16) -> u8 {
        let state = self.obs.states.entry(satellite).or_default();
        let last = &mut state.lock[slot];
        let lli = (lock == 0 && *last == 0) || lock < *last;
        *last = lock;
        u8::from(lli)
    }

    /// C `snratio` (`src/rtcm3.c:251-254`): 0 for a value of 0 or less and of 100 or more.
    pub(super) fn snratio(snr: f64) -> f64 {
        if snr <= 0.0 || SNR_LIMIT <= snr {
            0.0
        } else {
            snr
        }
    }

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
            doppler: [0.0; SLOTS],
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
    /// `nav.glo_fcn[prn-1]=fcn-7+8` (`src/rtcm3.c:670-672`, `725-727`). `channel` is the
    /// channel number (`fcn-7`).
    pub(super) fn store_glonass_channel(&mut self, prn: u8, channel: i32) {
        let Some(entry) = usize::from(prn)
            .checked_sub(1)
            .and_then(|index| self.obs.glo_fcn.get_mut(index))
        else {
            return;
        };
        // A 5-bit field gives the channels -7 to 24, so the stored value is 1 to 32.
        let Ok(stored) = u8::try_from(channel + GLO_FCN_OFFSET) else {
            return;
        };
        if *entry == 0 {
            *entry = stored;
        }
    }

    /// Scan-only user table, before observations (`src/convrnx.c:1327-1330`).
    pub(crate) fn set_glonass_channels(&mut self, entries: &[(u8, i32)]) {
        for &(prn, channel) in entries {
            let Some(place) = usize::from(prn)
                .checked_sub(1)
                .and_then(|i| self.obs.glo_fcn.get_mut(i))
            else {
                continue;
            };
            if let Some(value) = channel
                .checked_add(GLO_FCN_OFFSET)
                .and_then(|v| u8::try_from(v).ok())
            {
                *place = value;
            }
        }
    }

    /// The channel number of a GLONASS satellite that an observation message gave, or
    /// `None` when none gave it and for a satellite that is not GLONASS. The first value
    /// stays: C keeps it in `nav.glo_fcn` (`src/rtklib.h:890`; `src/rtcm3.c:670-672`,
    /// `725-727`). A 1010 or 1012 message gives -7 to 24 (its 5-bit field less 7).
    pub fn glonass_channel(&self, satellite: Satellite) -> Option<i32> {
        if satellite.system() != System::Glonass {
            return None;
        }
        let index = usize::from(satellite.prn()).checked_sub(1)?;
        match self.obs.glo_fcn.get(index) {
            Some(&stored) if stored != 0 => Some(i32::from(stored) - GLO_FCN_OFFSET),
            _ => None,
        }
    }

    /// The epoch under construction as an [`ObsEpoch`]: C `rtcm->obs`. A value of 0 is
    /// `None`; a slot with no code is left out. Actual slot indexes stay on emitted signals,
    /// including holes and equal codes in different slots. Selection uses decoder slots.
    /// Time comes from the first record, or decoder time for an empty epoch (C can hold
    /// an earlier epoch time).
    pub(super) fn obs_epoch(&mut self, number: u16) -> Result<ObsEpoch, Error> {
        let time = match self.obs.records.first() {
            Some(record) => record.time,
            None => self.time_for(number)?,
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
                            source_slot: Some(slot),
                            code: record.code[slot]?,
                            pseudorange: value(record.pseudorange[slot]),
                            phase: value(record.phase[slot]),
                            doppler: value(record.doppler[slot]),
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
            code_selection: Some(CodeSelection::decoder_slots()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::time::CalendarFields;

    #[test]
    fn raw_channel_getter_keeps_the_legacy_field_range() {
        // Five bits less 7: -7 through 24 (src/rtcm3.c:670-672).
        let mut decoder = Rtcm3Decoder::new();
        for (prn, channel) in [(1, -7), (2, 6), (3, 24)] {
            decoder.store_glonass_channel(prn, channel);
            assert_eq!(
                crate::raw::RawDecoder::glonass_channel(&decoder, glonass(prn)),
                Some(channel)
            );
        }
    }

    fn glonass(prn: u8) -> Satellite {
        Satellite::new(System::Glonass, prn).unwrap()
    }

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
        record.doppler[1] = -1.5;
        let epoch = decoder.obs_epoch(1004).unwrap();
        assert_eq!(epoch.time, time());
        let signals = &epoch.satellites[0].signals;
        assert_eq!(signals.len(), 1);
        assert_eq!(signals[0].code, Code::L2W);
        assert_eq!(signals[0].pseudorange, Some(2.0e7));
        assert_eq!((signals[0].phase, signals[0].snr), (None, None));
        assert_eq!(signals[0].lli, 1);
        assert_eq!(signals[0].doppler, Some(-1.5));
    }

    /// The channel table keeps the first channel (`src/rtcm3.c:670-672`); it holds the
    /// channel + 8, so channel -7 is 1 and 0 is "none". Slots 0 and 33 (outside the table),
    /// a channel below -7 and a satellite that is not GLONASS give no value.
    #[test]
    fn glonass_channel_keeps_the_first_value() {
        let mut decoder = Rtcm3Decoder::new();
        assert_eq!(decoder.glonass_channel(glonass(3)), None);
        decoder.store_glonass_channel(3, -7);
        decoder.store_glonass_channel(3, 3);
        assert_eq!(decoder.glonass_channel(glonass(3)), Some(-7));
        decoder.store_glonass_channel(4, 24);
        assert_eq!(decoder.glonass_channel(glonass(4)), Some(24));
        decoder.store_glonass_channel(0, 1);
        decoder.store_glonass_channel(33, 1);
        decoder.store_glonass_channel(5, -9);
        assert_eq!(decoder.glonass_channel(glonass(1)), None);
        assert_eq!(decoder.glonass_channel(glonass(5)), None);
        assert_eq!(decoder.glonass_channel(gps(4)), None);
    }

    /// A decoder with the time of a GPS week and time of week.
    fn decoder_at(week: i32, tow: f64) -> Rtcm3Decoder {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(week, tow).unwrap());
        decoder
    }

    /// `adjweek` (`src/rtcm3.c:206-207`): the time of week moves by a week when it is more
    /// than 302400 s from the time of the decoder (strict). Values by hand: the time of
    /// week 515220 of week 1562 with 1000 s is 514220 s away, so it is next week
    /// (1563, 1000); 200000 s is 315220 s away, so (1563, 200000); 212820 s is exactly
    /// 302400 s away and stays. From (1563, 10000) the value 600000 is 590000 s away, so
    /// it is the week before.
    #[test]
    fn adjweek_moves_by_one_week_when_far() {
        let cases = [
            (1562, 515_220.0, 1000.0, (1563, 1000.0)),
            (1562, 515_220.0, 200_000.0, (1563, 200_000.0)),
            (1562, 515_220.0, 212_820.0, (1562, 212_820.0)),
            (1562, 515_220.0, 300_000.0, (1562, 300_000.0)),
            (1563, 10_000.0, 600_000.0, (1562, 600_000.0)),
        ];
        for (week, tow, message_tow, expected) in cases {
            let mut decoder = decoder_at(week, tow);
            decoder.adjweek(message_tow, 1004).unwrap();
            assert_eq!(decoder.time().unwrap().to_gps_week(), expected);
        }
    }

    /// Without a time the message is an error (C takes the clock, `src/rtcm3.c:204`).
    #[test]
    fn time_helpers_need_the_time_of_the_decoder() {
        let mut decoder = Rtcm3Decoder::new();
        assert!(matches!(
            decoder.adjweek(1.0, 1004),
            Err(Error::Rtcm3 { number: 1004, .. })
        ));
        assert!(matches!(
            decoder.adjday_glot(1.0, 1012),
            Err(Error::Rtcm3 { number: 1012, .. })
        ));
        assert!(decoder.time().is_none());
    }

    /// `adjday_glot` (`src/rtcm3.c:219-233`). In 2009 GPS time is UTC + 15 s, and GLONASS
    /// time is UTC + 3 h. Values by hand: GPS 2009-12-18 23:07:00 is GLONASS 2009-12-19
    /// 02:06:45, the time of day 7605 s, so 7600 s gives GLONASS 02:06:40 and GPS 23:06:55.
    /// GPS 20:59:55 is GLONASS 23:59:40 (86380 s), so 10 s is on the next day: GLONASS
    /// 00:00:10 on 12-19, UTC 21:00:10 and GPS 21:00:25 on 12-18. GPS 23:07:00 with 86390 s
    /// is on the day before: GLONASS 23:59:50 on 12-18, UTC 20:59:50 and GPS 21:00:05.
    #[test]
    fn adjday_glot_completes_the_glonass_day() {
        let cases = [
            ([2009.0, 12.0, 18.0, 23.0, 7.0, 0.0], 7600.0),
            ([2009.0, 12.0, 18.0, 20.0, 59.0, 55.0], 10.0),
            ([2009.0, 12.0, 18.0, 23.0, 7.0, 0.0], 86_390.0),
        ];
        let expected = [
            [2009.0, 12.0, 18.0, 23.0, 6.0, 55.0],
            [2009.0, 12.0, 18.0, 21.0, 0.0, 25.0],
            [2009.0, 12.0, 18.0, 21.0, 0.0, 5.0],
        ];
        for ((start, tod), expected) in cases.into_iter().zip(expected) {
            let mut decoder = Rtcm3Decoder::new();
            decoder.set_time(Time::from_calendar(CalendarFields::from_raw(start)).unwrap());
            decoder.adjday_glot(tod, 1012).unwrap();
            assert_eq!(decoder.time().unwrap().to_calendar().into_array(), expected);
        }
    }

    /// `adjcp` (`src/rtcm3.c:235-242`): a stored 0 means no earlier phase; a step of more
    /// than 750 cycles moves by 1500 (strict); the phase is stored per satellite and slot.
    #[test]
    fn adjcp_moves_by_the_rollover_and_stores() {
        let mut decoder = Rtcm3Decoder::new();
        assert_eq!(decoder.adjcp(gps(5), 0, 700.0), 700.0);
        assert_eq!(decoder.adjcp(gps(5), 0, -60.0), 1440.0);
        // the other slot and the other satellite have no earlier phase
        assert_eq!(decoder.adjcp(gps(5), 1, -60.0), -60.0);
        assert_eq!(decoder.adjcp(gps(6), 0, -60.0), -60.0);
        // exactly 750 above the stored 1440 stays; above it, the phase moves down
        assert_eq!(decoder.adjcp(gps(5), 0, 2190.0), 2190.0);
        assert_eq!(decoder.adjcp(gps(5), 0, 2940.5), 1440.5);
        // exactly 750 below the stored 1440.5 stays
        assert_eq!(decoder.adjcp(gps(5), 0, 690.5), 690.5);
    }

    /// `lossoflock` (`src/rtcm3.c:244-249`): 1 for lock 0 after 0 and for a lock time that
    /// fell (also to 0); 0 for a rise and for an equal time.
    #[test]
    fn lossoflock_flags_zero_pairs_and_falls() {
        let mut decoder = Rtcm3Decoder::new();
        let lli: Vec<u8> = [0, 0, 5, 5, 9, 3, 0, 0]
            .into_iter()
            .map(|lock| decoder.lossoflock(gps(5), 0, lock))
            .collect();
        assert_eq!(lli, [1, 1, 0, 0, 0, 1, 1, 1]);
        // the first value of another slot has no earlier time
        assert_eq!(decoder.lossoflock(gps(5), 1, 4), 0);
    }

    /// `snratio` (`src/rtcm3.c:251-254`): 0 for 0 or less and for 100 or more.
    #[test]
    fn snratio_drops_values_outside_the_range() {
        assert_eq!(Rtcm3Decoder::snratio(0.0), 0.0);
        assert_eq!(Rtcm3Decoder::snratio(-1.0), 0.0);
        assert_eq!(Rtcm3Decoder::snratio(0.25), 0.25);
        assert_eq!(Rtcm3Decoder::snratio(99.75), 99.75);
        assert_eq!(Rtcm3Decoder::snratio(100.0), 0.0);
        assert_eq!(Rtcm3Decoder::snratio(255.0 * 0.25), 63.75);
    }

    // Source-derived final store: rtcm3.c:256-275,2248-2270. Equal codes in different
    // slots stay separate; flattening must retain actual indexes and holes.
    #[test]
    fn source_slots_keep_all_indexes_and_holes() {
        let mut decoder = Rtcm3Decoder::new();
        let index = decoder.obsindex(time(), gps(5)).unwrap();
        let record = decoder.obs_record(index);
        for (slot, code) in record.code.iter_mut().enumerate() {
            *code = Some(Code::L1C);
            record.pseudorange[slot] = 20.0e6 + slot as f64;
        }
        record.code[2] = None;
        record.lli[0] = 3;
        record.pseudorange[0] = 0.0;
        let epoch = decoder.obs_epoch(1077).unwrap();
        assert_eq!(epoch.code_selection, Some(CodeSelection::decoder_slots()));
        let satellite = &epoch.satellites[0];
        assert_eq!(
            satellite
                .signals
                .iter()
                .map(|signal| signal.source_slot)
                .collect::<Vec<_>>(),
            [Some(0), Some(1), Some(3), Some(4), Some(5), Some(6)]
        );
        assert_eq!(satellite.source_signal(2), None);
        assert_eq!(
            satellite.pseudorange(0, epoch.code_selection.as_ref()),
            None
        );
        assert_eq!(satellite.lli(0, epoch.code_selection.as_ref()), 3);
        assert_eq!(
            satellite.source_signal(6).unwrap().pseudorange,
            Some(20.0e6 + 6.0)
        );
    }
}
