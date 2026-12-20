// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The multiple signal messages (MSM) of RTCM 3: 1071 to 1077 (GPS), 1081 to 1087
//! (GLONASS), 1091 to 1097 (Galileo), 1101 to 1107 (SBAS), 1111 to 1117 (QZSS), 1121 to
//! 1127 (BeiDou) and 1131 to 1137 (NavIC).
//!
//! The decoders port `decode_msm_head` (`src/rtcm3.c:2277-2356`), `decode_msm0` (2358-2365),
//! `decode_msm4` (2367-2419), `decode_msm5` (2421-2487), `decode_msm6` (2489-2541),
//! `decode_msm7` (2543-2615), `save_msm_obs` (2164-2275) and `sigindex` (2126-2162), and
//! the dispatch of `decode_rtcm3` (2792-2840). A message adds its records to the epoch of
//! the decoder, the same epoch that the legacy messages 1001 to 1012 use; the last message
//! of an epoch (flag "more messages follow" 0) gives [`Rtcm3Output::Epoch`]. The Doppler
//! of a signal is in its record, as C `D` (`src/rtcm3.c:2263-2266`), so a legacy message
//! that ends the epoch gives it too.
//!
//! The messages MSM1 to MSM3 (1071 to 1073 and the same in the other systems) have a
//! decoder that reads the header only, as C does ("not supported", `src/rtcm3.c:2792-2840`):
//! they add no record and end the epoch when the flag says so. The time of the message is
//! completed with the time of the decoder ([`Rtcm3Decoder::set_time`]); a decoder with no
//! time gives an error, as for the other observation messages.
//!
//! The receiver options of [`Rtcm3Options`](super::Rtcm3Options) change two steps.
//! `invert_phase_range_rate` (C `-INVPRR`, `src/rtcm3.c:2582`, `2607`) changes the sign of
//! the rate of a satellite and of the fine rate of a cell in MSM7 when they are valid, so
//! the Doppler changes its sign; MSM5 is not changed. `codes` (C `-GLss` and the like,
//! `getcodepri`, `src/rtkcmn.c:814-840`) chooses the code of a band that takes the slot of
//! the band in `sigindex`.
//!
//! BeiDou time is BDT: the decoder adds 14 s to the time of week (`src/rtcm3.c:2300`) and
//! then completes it as GPS time, as C does. A record of another time than the earlier ones
//! of the epoch starts a new epoch (`src/rtcm3.c:2223-2226`), so messages of two systems
//! that carry different times, for example GPS time and BDT time, do not make one epoch.
//!
//! Known differences from C:
//!
//! - KD-RM1: a GLONASS satellite id above 32 (the mask allows 1 to 64) reads, and with
//!   extended information of 13 or less writes, outside the channel table in C
//!   (`glo_fcn[prn-1]`, `src/rtcm3.c:2237-2238`, `2244-2245`); the port ignores such an id.
//!   C uses no value of such a satellite (`satno` gives 0, `2222`), so no output changes.

use super::decoder::{Rtcm3Decoder, Rtcm3Output};
use super::frame::{BODY_POS, Rtcm3Frame, length_error};
use super::obs::SLOTS;
use super::station::STATION_ID_BITS;
use crate::Error;
use crate::navmsg::bits::{Cursor, P2_10, P2_24, P2_29, P2_31};
use alloc::vec::Vec;
use rtklib2_core::consts::CLIGHT;
use rtklib2_core::obs::CodeSelection;
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::{Code, CodeOptions};

/// Number of frequency slots that hold the signals of the first priority (`NFREQ`,
/// `src/rtklib.h:158-160`; the reference build sets 4). The one owner of the value is the
/// core item.
const NFREQ: usize = CodeSelection::FREQUENCY_INDEXES;

/// Number of extended slots after the first `NFREQ` (`NEXOBS`, `src/rtklib.h:162-164`; the
/// reference build sets 3, so `NFREQ + NEXOBS` is `SLOTS` of `obs.rs`).
const NEXOBS: usize = SLOTS - NFREQ;

/// Signal ids of a message: the width of the signal mask (`src/rtcm3.c:2318-2321`).
pub(super) const SIGNAL_IDS: usize = 32;

/// The signal ids of each system: the text of the RINEX code of each id from 1 to 32, `""` for
/// an id that has no signal. C: `msm_sig_gps` (`src/rtcm3.c:83-88`), `msm_sig_glo` (89-95),
/// `msm_sig_gal` (96-101), `msm_sig_qzs` (102-108), `msm_sig_sbs` (109-113), `msm_sig_bds`
/// (114-119) and `msm_sig_irn` (120-126).
type SignalTable = [&'static str; SIGNAL_IDS];

/// GPS, RTCM 10403.3 table 3.5-91.
const SIGNALS_GPS: SignalTable = [
    "", "1C", "1P", "1W", "", "", "", "2C", "2P", "2W", "", "", "", "", "2S", "2L", "2X", "", "",
    "", "", "5I", "5Q", "5X", "", "", "", "", "", "1S", "1L", "1X",
];

/// GLONASS, table 3.5-96; the ids 14 to 16, 18 to 20 and 22 to 24 are tentative in C (a
/// comment says that they come from an extension of a receiver library).
const SIGNALS_GLONASS: SignalTable = [
    "", "1C", "1P", "", "", "", "", "2C", "2P", "", "", "", "", "3I", "3Q", "3X", "", "4A", "4B",
    "4X", "", "6A", "6B", "6X", "", "", "", "", "", "", "", "",
];

/// Galileo, table 3.5-99.
const SIGNALS_GALILEO: SignalTable = [
    "", "1C", "1A", "1B", "1X", "1Z", "", "6C", "6A", "6B", "6X", "6Z", "", "7I", "7Q", "7X", "",
    "8I", "8Q", "8X", "", "5I", "5Q", "5X", "", "", "", "", "", "", "", "",
];

/// QZSS, table 3.5-105.
const SIGNALS_QZSS: SignalTable = [
    "", "1C", "1E", "", "1E", "1Z", "1B", "", "6S", "6L", "6X", "6E", "6Z", "", "2S", "2L", "2X",
    "", "", "", "", "5I", "5Q", "5X", "5D", "5P", "5Z", "", "", "1S", "1L", "1X",
];

/// SBAS, table 3.5-102.
const SIGNALS_SBAS: SignalTable = [
    "", "1C", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "", "5I",
    "5Q", "5X", "", "", "", "", "", "", "", "",
];

/// BeiDou, table 3.5-108.
const SIGNALS_BEIDOU: SignalTable = [
    "", "2I", "2Q", "2X", "1S", "1L", "1Z", "6I", "6Q", "6X", "6D", "6P", "6Z", "7I", "7Q", "7X",
    "", "8D", "8P", "8X", "", "5D", "5P", "5X", "7D", "7P", "7Z", "", "", "1D", "1P", "1X",
];

/// NavIC, table 3.5-108.3.
const SIGNALS_NAVIC: SignalTable = [
    "", "1D", "1P", "1X", "", "", "", "9A", "9B", "9C", "9X", "", "", "", "", "", "", "", "", "",
    "", "5A", "5B", "5C", "5X", "", "", "", "", "", "", "",
];

/// A system that has no MSM table: no id has a signal.
const NO_SIGNALS: SignalTable = [""; SIGNAL_IDS];

/// The table of the signal ids of a system.
pub(crate) fn signal_table(system: System) -> &'static SignalTable {
    match system {
        System::Gps => &SIGNALS_GPS,
        System::Glonass => &SIGNALS_GLONASS,
        System::Galileo => &SIGNALS_GALILEO,
        System::Qzss => &SIGNALS_QZSS,
        System::Sbas => &SIGNALS_SBAS,
        System::BeiDou => &SIGNALS_BEIDOU,
        System::Navic => &SIGNALS_NAVIC,
        // C `default: sig[i]=""` (`src/rtcm3.c:2196`)
        _ => &NO_SIGNALS,
    }
}

/// The code of the signal `id` (1 to 32) of a system: C `obs2code(msm_sig_*[id-1])`
/// (`src/rtcm3.c:2181-2192`). `None` is `CODE_NONE`: an id with no signal, or an id out of
/// range.
pub(crate) fn signal_code(system: System, id: u8) -> Option<Code> {
    let index = usize::from(id).checked_sub(1)?;
    Code::from_rinex(signal_table(system).get(index)?)
}

/// The slot of each signal of a message in the record of a satellite: C `sigindex`
/// (`src/rtcm3.c:2126-2162`). `codes` are the codes of the signal ids of the message
/// ([`signal_code`]); the result has one entry per signal, `None` for no slot.
///
/// The signal of the highest priority of each frequency index takes the slot of the index
/// (0 to `NFREQ-1`). Every other signal, and every signal of an index from `NFREQ` on, takes
/// the next extended slot (`NFREQ` and up) in the order of the message; with no extended
/// slot left it has no slot (`src/rtcm3.c:2154-2157`). A signal with no code has no slot.
/// C `getcodepri` gives 0 for a code that is not in its table, so such a code never wins.
/// A code with no frequency index (C reads `pri_h[-1]` there) has no slot; the signal
/// tables hold no such code. The priority takes the code options `options` of the decoder
/// ([`Code::priority_with`]): a chosen code of a band wins it, and the other codes of the
/// band have the priority 0.
pub(crate) fn signal_index(
    system: System,
    codes: &[Option<Code>],
    options: &CodeOptions,
) -> Vec<Option<usize>> {
    let mut slots: Vec<Option<usize>> = codes
        .iter()
        .map(|code| code.and_then(|code| code.frequency_index(system)))
        .collect();
    let mut priority = [0_u8; NFREQ];
    // The best signal of an index, as its position plus 1; 0 = none (C `index[8]`).
    let mut best = [0_usize; NFREQ];
    let mut extended = alloc::vec![false; codes.len()];
    for (i, code) in codes.iter().enumerate() {
        let (Some(code), Some(frequency)) = (code, slots[i]) else {
            continue;
        };
        if frequency >= NFREQ {
            extended[i] = true;
            continue;
        }
        let code_priority = code.priority_with(system, options).unwrap_or(0);
        if code_priority > priority[frequency] {
            if best[frequency] != 0 {
                extended[best[frequency] - 1] = true;
            }
            priority[frequency] = code_priority;
            best[frequency] = i + 1;
        } else {
            extended[i] = true;
        }
    }
    let mut used = 0;
    for (slot, &is_extended) in slots.iter_mut().zip(&extended) {
        if !is_extended {
            continue;
        }
        *slot = if used < NEXOBS {
            used += 1;
            Some(NFREQ + used - 1)
        } else {
            None
        };
    }
    slots
}

/// Width of the GLONASS day of the week, which the decoder does not use (`src/rtcm3.c:2294`).
const DAY_OF_WEEK_BITS: usize = 3;

/// Width of the GLONASS time of day (`src/rtcm3.c:2295`).
const TIME_OF_DAY_BITS: usize = 27;

/// Width of the time of week of the other systems (`src/rtcm3.c:2299`, `2304`).
pub(super) const TIME_OF_WEEK_BITS: usize = 30;

/// Step of the time fields in s (`*0.001`, `src/rtcm3.c:2295`, `2299`, `2304`).
const TIME_STEP: f64 = 0.001;

/// The time of BeiDou is 14 s behind GPS time (`tow+=14.0`, `src/rtcm3.c:2300`).
const BDT_TO_GPST: f64 = 14.0;

/// Issue of data station width (`src/rtcm3e.c:2160`).
pub(super) const ISSUE_BITS: usize = 3;

/// Width of the fields between the flag "more messages follow" and the masks: IOD station
/// (3), time steered (7), clock steering (2), external clock (2), smoothing (1) and
/// smoothing interval (3) (`src/rtcm3.c:2308-2313`).
pub(super) const SKIPPED_FIELD_BITS: usize = 3 + 7 + 2 + 2 + 1 + 3;

/// Number of satellite ids and of signal ids of the masks (`src/rtcm3.c:2314-2321`).
pub(super) const SATELLITE_IDS: usize = 64;

/// The most cells (satellite and signal pairs) of a message (`h->nsat*h->nsig>64`,
/// `src/rtcm3.c:2330`).
pub(super) const MAX_CELLS: usize = 64;

/// Size of the header in bits from the start of the station id, 157 (`i+157`,
/// `src/rtcm3.c:2290`).
const HEAD_BITS: usize =
    STATION_ID_BITS + TIME_OF_WEEK_BITS + 1 + SKIPPED_FIELD_BITS + SATELLITE_IDS + SIGNAL_IDS;

/// The reason of an error for a message with more than 64 cells.
const REASON_CELLS: &str = "too many satellites and signals";

/// The header of an MSM message: C `msm_h_t` with the flag of `decode_msm_head`.
#[derive(Debug)]
struct MsmHead {
    /// The flag "more messages of the epoch follow" (C `sync`).
    sync: bool,
    /// The ids of the satellites in the mask, 1 to 64 (C `sats`).
    satellites: Vec<u8>,
    /// The ids of the signals in the mask, 1 to 32 (C `sigs`).
    signals: Vec<u8>,
    /// The cell mask: satellite `i`, signal `k` is at `i * signals.len() + k` (C `cellmask`).
    cells: Vec<bool>,
    /// The number of cells in the mask (C `ncell`).
    cell_count: usize,
    /// The bit position after the header, the start of the satellite data (C `hsize`).
    end: usize,
}

impl Rtcm3Decoder {
    /// C `decode_msm_head` (`src/rtcm3.c:2277-2356`) for `system`: the header of an MSM
    /// message. A finished epoch is cleared first (`2285`). The time of the message moves the
    /// time of the decoder (`adjday_glot` for GLONASS, `adjweek` for the others, BeiDou 14 s
    /// later) before the station id is tested, as in C, so a message of another station
    /// still moves the time.
    fn decode_msm_head(&mut self, frame: &Rtcm3Frame, system: System) -> Result<MsmHead, Error> {
        let number = frame.number();
        if self.obs_complete {
            self.clear_obs();
        }
        if BODY_POS + HEAD_BITS > frame.bit_len() {
            return Err(length_error(number));
        }
        let missing = || length_error(number);
        let mut cursor = Cursor::at(frame.buff(), BODY_POS);
        let station = cursor.unsigned(STATION_ID_BITS).ok_or_else(missing)?;
        if system == System::Glonass {
            cursor.skip(DAY_OF_WEEK_BITS);
            let tod = cursor.unsigned(TIME_OF_DAY_BITS).ok_or_else(missing)?;
            self.adjday_glot(f64::from(tod) * TIME_STEP, number)?;
        } else {
            let tow = cursor.unsigned(TIME_OF_WEEK_BITS).ok_or_else(missing)?;
            let tow = f64::from(tow) * TIME_STEP;
            let tow = if system == System::BeiDou {
                tow + BDT_TO_GPST
            } else {
                tow
            };
            self.adjweek(tow, number)?;
        }
        let sync = cursor.unsigned(1).ok_or_else(missing)? == 1;
        cursor.skip(SKIPPED_FIELD_BITS);
        let mut read_mask = |ids: usize| -> Result<Vec<u8>, Error> {
            let mut present = Vec::new();
            for id in 1..=ids {
                if cursor.unsigned(1).ok_or_else(missing)? == 1 {
                    // at most 64, so the id fits a byte
                    present.push(id as u8);
                }
            }
            Ok(present)
        };
        let satellites = read_mask(SATELLITE_IDS)?;
        let signals = read_mask(SIGNAL_IDS)?;
        // 12 bits, so the id fits a u16
        self.check_station(station as u16, number)?;
        let cell_total = satellites.len() * signals.len();
        if cell_total > MAX_CELLS {
            return Err(Error::Rtcm3 {
                number,
                reason: REASON_CELLS,
            });
        }
        let start = BODY_POS + HEAD_BITS;
        if start + cell_total > frame.bit_len() {
            return Err(length_error(number));
        }
        let mut cursor = Cursor::at(frame.buff(), start);
        let mut cells = Vec::with_capacity(cell_total);
        for _ in 0..cell_total {
            cells.push(cursor.unsigned(1).ok_or_else(missing)? == 1);
        }
        Ok(MsmHead {
            sync,
            satellites,
            signals,
            cell_count: cells.iter().filter(|&&cell| cell).count(),
            cells,
            end: start + cell_total,
        })
    }
}

/// The number added to the satellite id of QZSS to get the PRN: `MINPRNQZS-1`
/// (`src/rtcm3.c:2219`).
pub(super) const QZSS_PRN_OFFSET: u16 = 192;

/// The number added to the satellite id of SBAS to get the PRN: `MINPRNSBS-1`
/// (`src/rtcm3.c:2220`).
const SBAS_PRN_OFFSET: u16 = 119;

/// The channel that stands for "no channel known" (`fcn=-8`, `src/rtcm3.c:2234`).
const NO_CHANNEL: i32 = -8;

/// Offset of the extended information of a GLONASS satellite to its channel: the field holds
/// the channel plus 7 (`fcn=ex[i]-7`, `src/rtcm3.c:2236`).
pub(super) const CHANNEL_OFFSET: i32 = 7;

/// The largest extended information that is a channel: 14 and 15 mean "not known"
/// (`ex[i]<=13`, `src/rtcm3.c:2235`).
const MAX_CHANNEL_FIELD: u32 = 13;

/// The lowest channel for which C takes a frequency: a lower value gives 0 (`fcn<-7`,
/// `src/rtcm3.c:2252`).
const MIN_CHANNEL: i32 = -7;

/// Two times of an epoch are the same when they differ by at most this (s) (`fabs(tt)>1E-9`,
/// `src/rtcm3.c:2224`).
const SAME_TIME: f64 = 1e-9;

/// The value of the flag "half-cycle ambiguity" in the LLI (`half[j]?2:0`, `src/rtcm3.c:2268`).
const HALF_CYCLE_LLI: u8 = 2;

/// The values of the satellites and the cells of one message, as the arrays of C
/// `decode_msm4` to `decode_msm7`. A value that the message marks as invalid is `None` (C
/// `-1E16`); the range of a satellite is 0 when it is invalid.
#[derive(Debug)]
struct MsmValues {
    /// Range of each satellite in m (C `r`).
    range: Vec<f64>,
    /// The phase range rate of each satellite and of each cell: MSM5 and MSM7 only.
    rates: Option<Rates>,
    /// The extended information of each satellite (C `ex`): MSM5 and MSM7 only.
    extended: Option<Vec<u32>>,
    /// Pseudorange of each cell in m, before the range of the satellite is added (C `pr`).
    pseudorange: Vec<Option<f64>>,
    /// Phase range of each cell in m (C `cp`).
    phase: Vec<Option<f64>>,
    /// Signal to noise ratio of each cell (C `cnr`).
    cnr: Vec<f64>,
    /// Lock time indicator of each cell (C `lock`).
    lock: Vec<u16>,
    /// Half-cycle ambiguity flag of each cell (C `half`).
    half: Vec<bool>,
}

/// The phase range rates of MSM5 and MSM7 (C `rr` and `rrf`).
#[derive(Debug)]
struct Rates {
    /// The rate of each satellite in m/s; 0 when invalid (C `rr`).
    satellite: Vec<f64>,
    /// The fine rate of each cell in m/s (C `rrf`).
    cell: Vec<Option<f64>>,
}

/// The satellite of the id of a mask: C `prn=h->sats[i]`, plus the offset of QZSS and SBAS,
/// then `satno` (`src/rtcm3.c:2218-2222`). `None` when C `satno` gives 0.
fn satellite_of(system: System, id: u8) -> Option<Satellite> {
    let offset = match system {
        System::Qzss => QZSS_PRN_OFFSET,
        System::Sbas => SBAS_PRN_OFFSET,
        _ => 0,
    };
    let prn = u8::try_from(u16::from(id) + offset).ok()?;
    Satellite::new(system, prn).ok()
}

impl Rtcm3Decoder {
    /// The channel number of the GLONASS satellite with the mask id `id` (C `fcn`,
    /// `src/rtcm3.c:2232-2247`). First the extended information of the message: a value of 13
    /// or less is the channel plus 7, and it is stored when the table has none. Else the
    /// channel of the stored GLONASS ephemeris, else the stored channel. -8 when none is
    /// known. The ephemeris and the stored channel need a satellite with a number.
    fn glonass_slot_channel(
        &mut self,
        id: u8,
        satellite: Option<Satellite>,
        extended: Option<u32>,
    ) -> i32 {
        if let Some(field) = extended.filter(|&field| field <= MAX_CHANNEL_FIELD) {
            // at most 13, so it fits an i32
            let channel = field as i32 - CHANNEL_OFFSET;
            self.store_glonass_channel(id, channel);
            return channel;
        }
        let Some(satellite) = satellite else {
            return NO_CHANNEL;
        };
        if let Some(ephemeris) = self.glonass_ephemeris(id) {
            return ephemeris.channel;
        }
        self.glonass_channel(satellite).unwrap_or(NO_CHANNEL)
    }

    /// C `save_msm_obs` (`src/rtcm3.c:2164-2275`): adds the values of a message to the records
    /// of the epoch under construction. A satellite that has no number is skipped; so is a
    /// cell with no code, no slot or no record (the epoch holds 96 records). A new time
    /// starts a new epoch (`2223-2226`).
    fn save_msm_obs(
        &mut self,
        number: u16,
        system: System,
        head: &MsmHead,
        values: &MsmValues,
    ) -> Result<(), Error> {
        let codes: Vec<Option<Code>> = head
            .signals
            .iter()
            .map(|&id| signal_code(system, id))
            .collect();
        let slots = signal_index(system, &codes, &self.options.codes);
        let mut cell = 0;
        for (i, &id) in head.satellites.iter().enumerate() {
            let satellite = satellite_of(system, id);
            let mut index = None;
            if let Some(satellite) = satellite {
                let time = self.time_for(number)?;
                let same = self
                    .first_obs_time()
                    .is_some_and(|first| (first - time).abs() <= SAME_TIME);
                if self.obs_complete || !same {
                    self.clear_obs();
                }
                index = self.obsindex(time, satellite);
            }
            let channel = if system == System::Glonass {
                let extended = values.extended.as_ref().map(|extended| extended[i]);
                self.glonass_slot_channel(id, satellite, extended)
            } else {
                0
            };
            for k in 0..head.signals.len() {
                if !head.cells[k + i * head.signals.len()] {
                    continue;
                }
                if let (Some(satellite), Some(index), Some(slot), Some(code)) =
                    (satellite, index, slots[k], codes[k])
                {
                    self.save_cell(satellite, index, slot, code, channel, i, cell, values);
                }
                cell += 1;
            }
        }
        Ok(())
    }

    /// The values of one cell in the record `index` (C `src/rtcm3.c:2251-2271`).
    #[allow(
        clippy::too_many_arguments,
        reason = "the variables of one C loop body"
    )]
    fn save_cell(
        &mut self,
        satellite: Satellite,
        index: usize,
        slot: usize,
        code: Code,
        channel: i32,
        i: usize,
        j: usize,
        values: &MsmValues,
    ) {
        let system = satellite.system();
        let frequency = if channel < MIN_CHANNEL {
            None
        } else if system == System::Glonass {
            code.glonass_frequency(channel)
        } else {
            code.frequency(system)
        }
        .unwrap_or(0.0);
        let range = values.range[i];
        let mut lli = self.lossoflock(satellite, slot, values.lock[j]);
        if values.half[j] {
            lli += HALF_CYCLE_LLI;
        }
        let record = self.obs_record(index);
        if let (true, Some(pseudorange)) = (range != 0.0, values.pseudorange[j]) {
            record.pseudorange[slot] = range + pseudorange;
        }
        if let (true, Some(phase)) = (range != 0.0, values.phase[j]) {
            record.phase[slot] = (range + phase) * frequency / CLIGHT;
        }
        record.lli[slot] = lli;
        record.snr[slot] = values.cnr[j];
        record.code[slot] = Some(code);
        if let Some(rates) = &values.rates
            && let Some(fine) = rates.cell[j]
        {
            // a float in C (`D` is `float`)
            record.doppler[slot] =
                f64::from((-(rates.satellite[i] + fine) * frequency / CLIGHT) as f32);
        }
    }
}

/// The first and the last message number of the MSM messages (`src/rtcm3.c:2792-2840`).
pub(super) const TYPE_MSM_FIRST: u16 = 1071;
pub(super) const TYPE_MSM_LAST: u16 = 1137;

/// The first number of the messages of each system, in steps of 10: 1071 GPS, 1081 GLONASS,
/// 1091 Galileo, 1101 SBAS, 1111 QZSS, 1121 BeiDou, 1131 NavIC (`src/rtcm3.c:2792-2840`).
pub(super) const SYSTEM_STEP: u16 = 10;

/// The systems of the message groups, in the order of the numbers.
pub(super) const MSM_SYSTEMS: [System; 7] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Sbas,
    System::Qzss,
    System::BeiDou,
    System::Navic,
];

/// Range of a satellite in 1 ms of light: `RANGE_MS` (`src/rtcm3.c:57`).
pub(super) const RANGE_MS: f64 = CLIGHT * 0.001;

/// The range field that stands for "invalid" (`rng!=255`, `src/rtcm3.c:2390`).
pub(super) const RANGE_INVALID: u32 = 255;

/// Widths of the fields (`src/rtcm3.c:2386-2417`, `2443-2485`): the rough range, the extended
/// information, the fine range, the rate of the satellite, the fine rate of a cell and the
/// half-cycle flag.
pub(super) const RANGE_BITS: usize = 8;
pub(super) const EXTENDED_BITS: usize = 4;
pub(super) const RANGE_FINE_BITS: usize = 10;
pub(super) const RATE_BITS: usize = 14;
pub(super) const FINE_RATE_BITS: usize = 15;
pub(super) const HALF_BITS: usize = 1;

/// Unit of the fine range: 2^-10 of `RANGE_MS` (`P2_10`, `src/rtcm3.c:59`).
const RANGE_FINE_STEP: f64 = P2_10;

/// Unit of the rate of a satellite, m/s (`rate*1.0`, `src/rtcm3.c:2458`, `2581`).
const RATE_STEP: f64 = 1.0;

/// Unit of the fine rate of a cell, m/s (`rrv*0.0001`, `src/rtcm3.c:2480`, `2606`).
pub(super) const FINE_RATE_STEP: f64 = 0.0001;

/// The field widths and units of one of the messages MSM4 to MSM7 (the four C decoders differ
/// only in these).
pub(super) struct Layout {
    /// Width of the pseudorange field of a cell and its unit (times `RANGE_MS`).
    pub(super) pseudorange_bits: usize,
    pub(super) pseudorange_step: f64,
    /// Width of the phase range field of a cell and its unit (times `RANGE_MS`).
    pub(super) phase_bits: usize,
    pub(super) phase_step: f64,
    /// Width of the lock time field.
    pub(super) lock_bits: usize,
    /// Width of the signal to noise field and its unit.
    pub(super) cnr_bits: usize,
    pub(super) cnr_step: f64,
    /// The message has the extended information and the phase range rates (MSM5, MSM7).
    pub(super) rates: bool,
    /// The option `-INVPRR` changes the sign of the rates: MSM7 only (C `src/rtcm3.c:2582`,
    /// `2607`; `decode_msm5` has no such test).
    invertible_rates: bool,
}

/// MSM4: `decode_msm4` (`src/rtcm3.c:2367-2419`).
pub(super) const MSM4: Layout = Layout {
    pseudorange_bits: 15,
    pseudorange_step: P2_24,
    phase_bits: 22,
    phase_step: P2_29,
    lock_bits: 4,
    cnr_bits: 6,
    cnr_step: 1.0,
    rates: false,
    invertible_rates: false,
};

/// Compact layouts, C `encode_msm1` to `encode_msm3` (`src/rtcm3e.c:2428-2497`).
/// Zero width means no field. All use rough modulo only.
pub(super) const MSM1: Layout = Layout {
    phase_bits: 0,
    lock_bits: 0,
    cnr_bits: 0,
    ..MSM4
};
pub(super) const MSM2: Layout = Layout {
    pseudorange_bits: 0,
    cnr_bits: 0,
    ..MSM4
};
pub(super) const MSM3: Layout = Layout {
    cnr_bits: 0,
    ..MSM4
};

/// MSM5: `decode_msm5` (`src/rtcm3.c:2421-2487`).
pub(super) const MSM5: Layout = Layout {
    rates: true,
    ..MSM4
};

/// MSM6: `decode_msm6` (`src/rtcm3.c:2489-2541`).
pub(super) const MSM6: Layout = Layout {
    pseudorange_bits: 20,
    pseudorange_step: P2_29,
    phase_bits: 24,
    phase_step: P2_31,
    lock_bits: 10,
    cnr_bits: 10,
    cnr_step: 0.0625,
    rates: false,
    invertible_rates: false,
};

/// MSM7: `decode_msm7` (`src/rtcm3.c:2543-2615`).
pub(super) const MSM7: Layout = Layout {
    rates: true,
    invertible_rates: true,
    ..MSM6
};

impl Layout {
    /// Bits of the data of one satellite: 18 for MSM4 and MSM6, 36 for MSM5 and MSM7 (the
    /// size checks `nsat*18`, `nsat*36`, `src/rtcm3.c:2378`, `2433`, `2500`, `2555`).
    fn satellite_bits(&self) -> usize {
        let rates = if self.rates {
            EXTENDED_BITS + RATE_BITS
        } else {
            0
        };
        RANGE_BITS + RANGE_FINE_BITS + rates
    }

    /// Bits of the data of one cell: 48, 63, 65 and 80 (`ncell*48`, `63`, `65`, `80`).
    fn cell_bits(&self) -> usize {
        let rate = if self.rates { FINE_RATE_BITS } else { 0 };
        self.pseudorange_bits + self.phase_bits + self.lock_bits + HALF_BITS + self.cnr_bits + rate
    }
}

/// The value of a signed field that means "invalid": the most negative one (`-16384` for 15
/// bits, `-2097152` for 22, `-8192` for 14, `-524288` for 20, `-8388608` for 24).
pub(super) fn invalid_field(bits: usize) -> i32 {
    -(1 << (bits - 1))
}

/// Reads the fields of a message; a field that is not inside the message is a length error.
struct Reader<'a> {
    cursor: Cursor<'a>,
    number: u16,
}

impl Reader<'_> {
    fn unsigned(&mut self, bits: usize) -> Result<u32, Error> {
        self.cursor
            .unsigned(bits)
            .ok_or_else(|| length_error(self.number))
    }

    fn signed(&mut self, bits: usize) -> Result<i32, Error> {
        self.cursor
            .signed(bits)
            .ok_or_else(|| length_error(self.number))
    }

    /// A signed field of a cell: its value times `step` times `RANGE_MS`, or `None` for the
    /// invalid value.
    fn range_field(&mut self, bits: usize, step: f64) -> Result<Option<f64>, Error> {
        let value = self.signed(bits)?;
        Ok((value != invalid_field(bits)).then(|| f64::from(value) * step * RANGE_MS))
    }
}

impl Rtcm3Decoder {
    /// The end of a message: the flag of a complete epoch is `!sync` and the result is the
    /// epoch when it is set (C `rtcm->obsflag=!sync; return sync?0:1;`).
    fn finish_msm(&mut self, number: u16, sync: bool) -> Result<Rtcm3Output, Error> {
        self.obs_complete = !sync;
        if sync {
            Ok(Rtcm3Output::NoData)
        } else {
            Ok(Rtcm3Output::Epoch(self.obs_epoch(number)?))
        }
    }

    /// The values of the satellites and the cells of an MSM4 to MSM7 message that follow the
    /// header (C `src/rtcm3.c:2386-2417` and the same in the other three decoders).
    fn read_msm_values(
        frame: &Rtcm3Frame,
        head: &MsmHead,
        layout: &Layout,
        invert_rates: bool,
    ) -> Result<MsmValues, Error> {
        let mut reader = Reader {
            cursor: Cursor::at(frame.buff(), head.end),
            number: frame.number(),
        };
        let satellites = head.satellites.len();
        let cells = head.cell_count;
        let mut range = Vec::with_capacity(satellites);
        for _ in 0..satellites {
            let rough = reader.unsigned(RANGE_BITS)?;
            range.push(if rough == RANGE_INVALID {
                0.0
            } else {
                f64::from(rough) * RANGE_MS
            });
        }
        let mut extended = Vec::new();
        if layout.rates {
            for _ in 0..satellites {
                extended.push(reader.unsigned(EXTENDED_BITS)?);
            }
        }
        for value in &mut range {
            let fine = reader.unsigned(RANGE_FINE_BITS)?;
            if *value != 0.0 {
                *value += f64::from(fine) * RANGE_FINE_STEP * RANGE_MS;
            }
        }
        let mut rate = Vec::new();
        if layout.rates {
            for _ in 0..satellites {
                let field = reader.signed(RATE_BITS)?;
                rate.push(if field == invalid_field(RATE_BITS) {
                    0.0
                } else if invert_rates {
                    -(f64::from(field) * RATE_STEP)
                } else {
                    f64::from(field) * RATE_STEP
                });
            }
        }
        let mut pseudorange = Vec::with_capacity(cells);
        for _ in 0..cells {
            pseudorange.push(reader.range_field(layout.pseudorange_bits, layout.pseudorange_step)?);
        }
        let mut phase = Vec::with_capacity(cells);
        for _ in 0..cells {
            phase.push(reader.range_field(layout.phase_bits, layout.phase_step)?);
        }
        let mut lock = Vec::with_capacity(cells);
        for _ in 0..cells {
            // at most 10 bits
            lock.push(reader.unsigned(layout.lock_bits)? as u16);
        }
        let mut half = Vec::with_capacity(cells);
        for _ in 0..cells {
            half.push(reader.unsigned(HALF_BITS)? == 1);
        }
        let mut cnr = Vec::with_capacity(cells);
        for _ in 0..cells {
            cnr.push(f64::from(reader.unsigned(layout.cnr_bits)?) * layout.cnr_step);
        }
        let mut fine_rate = Vec::new();
        if layout.rates {
            for _ in 0..cells {
                let field = reader.signed(FINE_RATE_BITS)?;
                fine_rate.push((field != invalid_field(FINE_RATE_BITS)).then(|| {
                    let fine = f64::from(field) * FINE_RATE_STEP;
                    if invert_rates { -fine } else { fine }
                }));
            }
        }
        Ok(MsmValues {
            range,
            rates: layout.rates.then_some(Rates {
                satellite: rate,
                cell: fine_rate,
            }),
            extended: layout.rates.then_some(extended),
            pseudorange,
            phase,
            cnr,
            lock,
            half,
        })
    }

    /// The common part of C `decode_msm4`, `decode_msm5`, `decode_msm6` and `decode_msm7`: the
    /// header, the size check, the values and the records. A message that is too short for its
    /// cells is not an error: it adds no record and gives the flag of the header
    /// (`src/rtcm3.c:2378-2384`).
    fn decode_msm_layout(
        &mut self,
        frame: &Rtcm3Frame,
        system: System,
        layout: &Layout,
    ) -> Result<Rtcm3Output, Error> {
        let number = frame.number();
        let head = self.decode_msm_head(frame, system)?;
        let size = head.end
            + head.satellites.len() * layout.satellite_bits()
            + head.cell_count * layout.cell_bits();
        if size > frame.bit_len() {
            return self.finish_msm(number, head.sync);
        }
        let invert_rates = layout.invertible_rates && self.options.invert_phase_range_rate;
        let values = Self::read_msm_values(frame, &head, layout, invert_rates)?;
        self.save_msm_obs(number, system, &head, &values)?;
        self.finish_msm(number, head.sync)
    }

    /// C `decode_msm0` (`src/rtcm3.c:2358-2365`): MSM1 to MSM3, header only.
    fn decode_msm0(&mut self, frame: &Rtcm3Frame, system: System) -> Result<Rtcm3Output, Error> {
        let head = self.decode_msm_head(frame, system)?;
        self.finish_msm(frame.number(), head.sync)
    }

    /// C `decode_msm4`: full pseudorange and phase range plus signal to noise ratio.
    fn decode_msm4(&mut self, frame: &Rtcm3Frame, system: System) -> Result<Rtcm3Output, Error> {
        self.decode_msm_layout(frame, system, &MSM4)
    }

    /// C `decode_msm5`: MSM4 plus the phase range rate and the extended information.
    fn decode_msm5(&mut self, frame: &Rtcm3Frame, system: System) -> Result<Rtcm3Output, Error> {
        self.decode_msm_layout(frame, system, &MSM5)
    }

    /// C `decode_msm6`: MSM4 with a finer pseudorange, phase range and signal to noise ratio.
    fn decode_msm6(&mut self, frame: &Rtcm3Frame, system: System) -> Result<Rtcm3Output, Error> {
        self.decode_msm_layout(frame, system, &MSM6)
    }

    /// C `decode_msm7`: MSM6 plus the phase range rate and the extended information.
    fn decode_msm7(&mut self, frame: &Rtcm3Frame, system: System) -> Result<Rtcm3Output, Error> {
        self.decode_msm_layout(frame, system, &MSM7)
    }

    /// Decodes a message 1071 to 1137 (`src/rtcm3.c:2792-2840`). The result is
    /// [`Rtcm3Output::Epoch`] when C returns 1 (the epoch is complete) and
    /// [`Rtcm3Output::NoData`] when it returns 0 (more messages follow). A number of the range
    /// that C has no case for (for example 1078) gives `NoData`.
    pub(super) fn decode_msm(&mut self, frame: &Rtcm3Frame) -> Result<Rtcm3Output, Error> {
        let offset = frame.number() - TYPE_MSM_FIRST;
        let Some(&system) = MSM_SYSTEMS.get(usize::from(offset / SYSTEM_STEP)) else {
            return Ok(Rtcm3Output::NoData);
        };
        match offset % SYSTEM_STEP {
            0..=2 => self.decode_msm0(frame, system),
            3 => self.decode_msm4(frame, system),
            4 => self.decode_msm5(frame, system),
            5 => self.decode_msm6(frame, system),
            6 => self.decode_msm7(frame, system),
            _ => Ok(Rtcm3Output::NoData),
        }
    }
}

#[cfg(test)]
mod tests;
