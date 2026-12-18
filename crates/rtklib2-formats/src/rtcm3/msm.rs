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
mod tests {
    use super::super::options::Rtcm3Options;
    use super::*;
    use crate::navmsg::bits::set_bitu;
    use rtklib2_core::obs::{ObsEpoch, SignalObs};
    use rtklib2_core::sat::Satellite;
    use rtklib2_core::time::Time;

    // Source of the expected values: the tables `msm_sig_*` of
    // `reference/RTKLIB-EX/src/rtcm3.c:83-126`; the id is the position in the table plus 1.

    /// The GPS ids: 2 is L1 C, 3 is L1 P, 10 is L2 W, 23 is L5 Q, 32 is L1 X; ids 1, 5 and 25
    /// have an empty text and no code.
    #[test]
    fn gps_ids_give_the_c_codes() {
        let g = |id| signal_code(System::Gps, id);
        assert_eq!(g(2), Some(Code::L1C));
        assert_eq!(g(3), Some(Code::L1P));
        assert_eq!(g(10), Some(Code::L2W));
        assert_eq!(g(23), Some(Code::L5Q));
        assert_eq!(g(32), Some(Code::L1X));
        assert_eq!(g(1), None);
        assert_eq!(g(5), None);
        assert_eq!(g(25), None);
    }

    /// An id of 0 or above 32 has no code.
    #[test]
    fn ids_out_of_range_have_no_code() {
        for system in [System::Gps, System::BeiDou, System::Navic] {
            assert_eq!(signal_code(system, 0), None);
            assert_eq!(signal_code(system, 33), None);
        }
    }

    /// The other systems at some listed ids (C tables, lines 89-126).
    #[test]
    fn other_systems_give_the_c_codes() {
        assert_eq!(signal_code(System::Glonass, 8), Some(Code::L2C));
        assert_eq!(signal_code(System::Glonass, 24), Some(Code::L6X));
        assert_eq!(signal_code(System::Galileo, 3), Some(Code::L1A));
        assert_eq!(signal_code(System::Galileo, 24), Some(Code::L5X));
        assert_eq!(signal_code(System::Qzss, 5), Some(Code::L1E));
        assert_eq!(signal_code(System::Qzss, 32), Some(Code::L1X));
        assert_eq!(signal_code(System::Sbas, 2), Some(Code::L1C));
        assert_eq!(signal_code(System::Sbas, 24), Some(Code::L5X));
        assert_eq!(signal_code(System::BeiDou, 2), Some(Code::L2I));
        assert_eq!(signal_code(System::BeiDou, 26), Some(Code::L7P));
        assert_eq!(signal_code(System::Navic, 8), Some(Code::L9A));
        assert_eq!(signal_code(System::Navic, 25), Some(Code::L5X));
    }

    /// The codes of the ids of a system, as the decoder reads them.
    fn codes(system: System, ids: &[u8]) -> Vec<Option<Code>> {
        ids.iter().map(|&id| signal_code(system, id)).collect()
    }

    /// One signal on each of three frequencies takes the slots 0, 1 and 2 (`src/rtcm3.c:2133`
    /// to `2150`; the frequency indexes of GPS L1, L2 and L5 are 0, 1 and 2).
    #[test]
    fn one_signal_per_frequency_takes_its_index() {
        // ids 2 (1C), 10 (2W) and 23 (5Q)
        let slots = signal_index(
            System::Gps,
            &codes(System::Gps, &[2, 10, 23]),
            &CodeOptions::default(),
        );
        assert_eq!(slots, [Some(0), Some(1), Some(2)]);
    }

    /// Two signals of one frequency: the one of the higher priority takes the index and the
    /// other takes the first extended slot. GPS L1 priority is "CPYWMNSLX", so C is better
    /// than P: 14 and 13 (`getcodepri`, `src/rtkcmn.c:839`). The order in the message does not
    /// change that: with P first, the later C replaces it (`src/rtcm3.c:2145-2147`).
    #[test]
    fn the_better_signal_of_a_frequency_takes_the_index() {
        // ids 2 (1C) and 3 (1P)
        let slots = signal_index(
            System::Gps,
            &codes(System::Gps, &[2, 3]),
            &CodeOptions::default(),
        );
        assert_eq!(slots, [Some(0), Some(NFREQ)]);
        let slots = signal_index(
            System::Gps,
            &codes(System::Gps, &[3, 2]),
            &CodeOptions::default(),
        );
        assert_eq!(slots, [Some(NFREQ), Some(0)]);
    }

    /// Five signals of GPS L1 (ids 2, 3, 4, 30 and 31: C, P, W, S and L): C wins. The other
    /// four are extended in the order of the message; only `NEXOBS` = 3 fit, the fourth has
    /// no slot (`src/rtcm3.c:2154-2157`).
    #[test]
    fn extended_slots_run_out_after_three() {
        let slots = signal_index(
            System::Gps,
            &codes(System::Gps, &[2, 3, 4, 30, 31]),
            &CodeOptions::default(),
        );
        assert_eq!(slots, [Some(0), Some(4), Some(5), Some(6), None]);
    }

    /// A frequency index from `NFREQ` on is extended at once (`src/rtcm3.c:2137-2140`):
    /// BeiDou ids 5 (1S, index 4) and 24 (5X, index 2). The 1S slot is the first extended one.
    #[test]
    fn a_high_frequency_index_is_extended() {
        let slots = signal_index(
            System::BeiDou,
            &codes(System::BeiDou, &[5, 24, 2]),
            &CodeOptions::default(),
        );
        // 5X takes index 2, 2I index 0 (BeiDou B1I is index 0)
        assert_eq!(slots, [Some(NFREQ), Some(2), Some(0)]);
    }

    /// An id with no code has no slot and takes no part (`src/rtcm3.c:2134`).
    #[test]
    fn an_id_with_no_code_has_no_slot() {
        let slots = signal_index(
            System::Gps,
            &codes(System::Gps, &[1, 2]),
            &CodeOptions::default(),
        );
        assert_eq!(slots, [None, Some(0)]);
    }

    /// Writes the fields of a payload in order, most significant bit first (the payload
    /// starts with the message number).
    struct Payload {
        bytes: Vec<u8>,
        pos: usize,
    }

    impl Payload {
        fn new(size: usize, number: u16) -> Payload {
            let mut payload = Payload {
                bytes: alloc::vec![0; size],
                pos: 0,
            };
            payload.put(12, u32::from(number));
            payload
        }

        fn put(&mut self, len: usize, value: u32) {
            while self.bytes.len() * 8 < self.pos + len {
                self.bytes.push(0);
            }
            set_bitu(&mut self.bytes, self.pos, len, value).unwrap();
            self.pos += len;
        }

        /// A signed field, in two's complement.
        fn put_signed(&mut self, len: usize, value: i32) {
            self.put(len, value as u32 & (u32::MAX >> (32 - len)));
        }

        fn frame(&self) -> Rtcm3Frame {
            Rtcm3Frame::from_payload(&self.bytes).unwrap()
        }
    }

    /// The header of an MSM message for `time_field` (30 bits; GLONASS: day 0 and 27 bits),
    /// satellite ids `sats`, signal ids `sigs` and the cell mask `cells` (one 0/1 per cell).
    fn header(size: usize, number: u16, glonass: bool, time_field: u32, sync: u32) -> Payload {
        let mut payload = Payload::new(size, number);
        payload.put(12, 611);
        if glonass {
            payload.put(3, 0);
            payload.put(27, time_field);
        } else {
            payload.put(30, time_field);
        }
        payload.put(1, sync);
        payload.put(18, 0);
        payload
    }

    /// Writes the masks and the cell mask after `header`.
    fn masks(payload: &mut Payload, sats: &[u8], sigs: &[u8], cells: &[u32]) {
        for id in 1..=64 {
            payload.put(1, u32::from(sats.contains(&id)));
        }
        for id in 1..=32 {
            payload.put(1, u32::from(sigs.contains(&id)));
        }
        for &cell in cells {
            payload.put(1, cell);
        }
    }

    fn gps_decoder() -> Rtcm3Decoder {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_gps_week(1562, 515_220.0).unwrap());
        decoder
    }

    /// 36 + 157 bits of header and a 6-cell mask: 3 satellites, 2 signals: 193 + 6 = 199 bits,
    /// 25 bytes with the 3 header bytes, so 22 payload bytes.
    const HEAD_SIZE: usize = 22;

    /// The fields of the header: the ids of the masks, the cell mask with its count (the
    /// cell mask `1 0 1 1 1 0` has 4 cells), the flag, and the end of the header (36 + 157 +
    /// 6 = 199).
    #[test]
    fn head_gives_the_masks_and_the_cells() {
        let mut payload = header(HEAD_SIZE, 1077, false, 515_221_000, 1);
        masks(&mut payload, &[3, 7, 64], &[2, 32], &[1, 0, 1, 1, 1, 0]);
        let mut decoder = gps_decoder();
        let head = decoder
            .decode_msm_head(&payload.frame(), System::Gps)
            .unwrap();
        assert!(head.sync);
        assert_eq!(head.satellites, [3, 7, 64]);
        assert_eq!(head.signals, [2, 32]);
        assert_eq!(head.cells, [true, false, true, true, true, false]);
        assert_eq!(head.cell_count, 4);
        assert_eq!(head.end, 199);
        assert_eq!(decoder.time().unwrap().to_gps_week(), (1562, 515_221.0));
    }

    /// BeiDou adds 14 s to the time of week before the week is completed (`src/rtcm3.c:2300`):
    /// 515220000 ms is 515220 s, so the time is 515234 s.
    #[test]
    fn beidou_time_is_14_seconds_later() {
        let mut payload = header(HEAD_SIZE, 1127, false, 515_220_000, 0);
        masks(&mut payload, &[1, 2, 3], &[2, 3], &[1, 1, 1, 1, 1, 1]);
        let mut decoder = gps_decoder();
        decoder
            .decode_msm_head(&payload.frame(), System::BeiDou)
            .unwrap();
        assert_eq!(decoder.time().unwrap().to_gps_week(), (1562, 515_234.0));
    }

    /// The GLONASS time of day 7600000 ms is 7600 s of GLONASS time: with the decoder at GPS
    /// 2009-12-18 23:07:00 the time is GPS 23:06:55 (the hand values of `adjday_glot`).
    #[test]
    fn glonass_time_of_day_is_completed_from_the_decoder() {
        let mut payload = header(HEAD_SIZE, 1087, true, 7_600_000, 0);
        masks(&mut payload, &[1, 2, 3], &[2, 3], &[1, 1, 1, 1, 1, 1]);
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_calendar([2009.0, 12.0, 18.0, 23.0, 7.0, 0.0]).unwrap());
        decoder
            .decode_msm_head(&payload.frame(), System::Glonass)
            .unwrap();
        assert_eq!(
            decoder.time().unwrap().to_calendar(),
            [2009.0, 12.0, 18.0, 23.0, 6.0, 55.0]
        );
    }

    /// The size check `i+157<=len*8` (`src/rtcm3.c:2290`) counts the 3 header bytes, so the
    /// header needs 36 + 157 = 193 bits, 22 payload bytes (21 give 192 bits). The check of
    /// the cell mask (`2335`) needs 9 more bits for 3 satellites and 3 signals: 202 bits, 23
    /// payload bytes. A finished epoch is cleared before both checks (`2285`).
    #[test]
    fn short_message_is_a_length_error() {
        let mut decoder = gps_decoder();
        let satellite = Satellite::new(System::Gps, 5).unwrap();
        decoder.obsindex(decoder.time().unwrap(), satellite);
        decoder.obs_complete = true;
        let short = header(21, 1077, false, 515_221_000, 0).frame();
        let result = decoder.decode_msm_head(&short, System::Gps);
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
        assert!(!decoder.obs_complete);
        assert!(decoder.first_obs_time().is_none());
        // the masks fit 22 bytes, the 9 cells do not
        let mut payload = header(22, 1077, false, 515_221_000, 0);
        masks(&mut payload, &[1, 2, 3], &[2, 3, 4], &[]);
        let result = decoder.decode_msm_head(&payload.frame(), System::Gps);
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
        // with 23 bytes the same message is good
        let mut payload = header(23, 1077, false, 515_221_000, 0);
        masks(&mut payload, &[1, 2, 3], &[2, 3, 4], &[1; 9]);
        assert!(
            decoder
                .decode_msm_head(&payload.frame(), System::Gps)
                .is_ok()
        );
    }

    /// 9 satellites and 8 signals are 72 cells: more than 64 is an error (`src/rtcm3.c:2330`).
    /// 8 satellites and 8 signals are 64 cells and pass.
    #[test]
    fn more_than_64_cells_is_an_error() {
        let sats: Vec<u8> = (1..=9).collect();
        let sigs: Vec<u8> = (2..=9).collect();
        let mut payload = header(30, 1077, false, 515_221_000, 0);
        masks(&mut payload, &sats, &sigs, &[]);
        let result = gps_decoder().decode_msm_head(&payload.frame(), System::Gps);
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
        let mut payload = header(30, 1077, false, 515_221_000, 0);
        masks(&mut payload, &sats[..8], &sigs, &[1; 64]);
        let head = gps_decoder().decode_msm_head(&payload.frame(), System::Gps);
        assert_eq!(head.unwrap().cell_count, 64);
    }

    /// A station id that differs from the stored one is an error (`src/rtcm3.c:2328`), but the
    /// time of the message has moved the time of the decoder before (`2305`).
    #[test]
    fn other_station_is_an_error_after_the_time_moved() {
        let mut payload = header(HEAD_SIZE, 1077, false, 515_221_000, 0);
        masks(&mut payload, &[1, 2, 3], &[2, 3], &[1; 6]);
        let mut decoder = gps_decoder();
        decoder.station_id = 612;
        let result = decoder.decode_msm_head(&payload.frame(), System::Gps);
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
        assert_eq!(decoder.time().unwrap().to_gps_week(), (1562, 515_221.0));
    }

    /// A decoder with no time gives an error for a message that needs it.
    #[test]
    fn no_time_is_an_error() {
        let mut payload = header(HEAD_SIZE, 1077, false, 515_221_000, 0);
        masks(&mut payload, &[1, 2, 3], &[2, 3], &[1; 6]);
        let result = Rtcm3Decoder::new().decode_msm_head(&payload.frame(), System::Gps);
        assert!(matches!(result, Err(Error::Rtcm3 { number: 1077, .. })));
    }

    /// The raw fields of one satellite of an MSM5 or MSM7 message (MSM4 and MSM6 use the
    /// rough range and the fine range only).
    #[derive(Clone, Copy)]
    struct SatFields {
        rough: u32,
        extended: u32,
        fine: u32,
        rate: i32,
    }

    /// The raw fields of one cell.
    #[derive(Clone, Copy)]
    struct CellFields {
        pseudorange: i32,
        phase: i32,
        lock: u32,
        half: u32,
        cnr: u32,
        rate: i32,
    }

    /// The widths of the cell fields of MSM4 to MSM7, from RTCM 10403.3 tables 3.5-78 to
    /// 3.5-84: pseudorange, phase range, lock time, signal to noise ratio; and whether the
    /// message has the rates.
    fn widths(kind: u8) -> (usize, usize, usize, usize, bool) {
        match kind {
            4 => (15, 22, 4, 6, false),
            5 => (15, 22, 4, 6, true),
            6 => (20, 24, 10, 10, false),
            _ => (20, 24, 10, 10, true),
        }
    }

    /// An MSM4 to MSM7 message `number` of `kind` 4 to 7: header, masks and the data of the
    /// satellites and cells in the order of the standard (all fields of one kind together).
    #[allow(clippy::too_many_arguments, reason = "the fields of one message")]
    fn message(
        number: u16,
        kind: u8,
        glonass: bool,
        time_field: u32,
        sync: u32,
        sats: &[(u8, SatFields)],
        sigs: &[u8],
        mask: &[u32],
        cells: &[CellFields],
    ) -> Payload {
        let mut payload = header(0, number, glonass, time_field, sync);
        let ids: Vec<u8> = sats.iter().map(|(id, _)| *id).collect();
        masks(&mut payload, &ids, sigs, mask);
        let (pr_bits, cp_bits, lock_bits, cnr_bits, rates) = widths(kind);
        for (_, sat) in sats {
            payload.put(8, sat.rough);
        }
        if rates {
            for (_, sat) in sats {
                payload.put(4, sat.extended);
            }
        }
        for (_, sat) in sats {
            payload.put(10, sat.fine);
        }
        if rates {
            for (_, sat) in sats {
                payload.put_signed(14, sat.rate);
            }
        }
        for cell in cells {
            payload.put_signed(pr_bits, cell.pseudorange);
        }
        for cell in cells {
            payload.put_signed(cp_bits, cell.phase);
        }
        for cell in cells {
            payload.put(lock_bits, cell.lock);
        }
        for cell in cells {
            payload.put(1, cell.half);
        }
        for cell in cells {
            payload.put(cnr_bits, cell.cnr);
        }
        if rates {
            for cell in cells {
                payload.put_signed(15, cell.rate);
            }
        }
        payload
    }

    /// Satellite 5, signal 1C: rough range 70 (70 ms of light, 20985472.06 m), fine range 512
    /// (0.5 ms, 149896.229 m), so the range is 21135368.289 m; rate 100 m/s.
    const SAT5: SatFields = SatFields {
        rough: 70,
        extended: 15,
        fine: 512,
        rate: 100,
    };

    /// MSM7 cell: pseudorange 2^18 * 2^-29 ms = 146.3830361 m, phase range 2^22 * 2^-31 ms
    /// = 585.5321445 m, lock 100, half-cycle flag 1, 720 * 0.0625 = 45 dB-Hz, fine rate
    /// 5000 * 0.0001 = 0.5 m/s.
    const CELL7: CellFields = CellFields {
        pseudorange: 262_144,
        phase: 4_194_304,
        lock: 100,
        half: 1,
        cnr: 720,
        rate: 5000,
    };

    /// The epoch of a frame: the decoder output must be an epoch.
    fn epoch_of(decoder: &mut Rtcm3Decoder, payload: &Payload) -> ObsEpoch {
        match decoder.decode_frame(&payload.frame()) {
            Ok(Rtcm3Output::Epoch(epoch)) => epoch,
            other => panic!("no epoch: {other:?}"),
        }
    }

    /// MSM7 of GPS (1077), one satellite, one signal (id 2, L1 C). The values, by hand in
    /// double arithmetic (outside this code): pseudorange 21135368.289 + 146.3830361 =
    /// 21135514.672036 m; phase (21135368.289 + 585.5321445) * 1575.42e6 / 299792458 =
    /// 111070186.992187 cycles; Doppler -(100 + 0.5) * 1575.42e6 / 299792458 = -528.1310646 Hz,
    /// rounded to a float (C `D` is a float): -528.1310424804688. LLI: lock 100 is not below
    /// the stored 0, no slip, plus 2 for the half-cycle flag.
    #[test]
    fn msm7_gives_the_values_of_the_cell() {
        let payload = message(
            1077,
            7,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[2],
            &[1],
            &[CELL7],
        );
        let epoch = epoch_of(&mut gps_decoder(), &payload);
        assert_eq!(epoch.time.to_gps_week(), (1562, 515_221.0));
        assert_eq!(epoch.satellites.len(), 1);
        let sat = &epoch.satellites[0];
        assert_eq!(sat.satellite, Satellite::new(System::Gps, 5).unwrap());
        assert_eq!(sat.signals.len(), 1);
        let signal = &sat.signals[0];
        assert_eq!(signal.code, Code::L1C);
        assert!((signal.pseudorange.unwrap() - 21_135_514.672_036).abs() < 1e-5);
        assert!((signal.phase.unwrap() - 111_070_186.992_187).abs() < 1e-5);
        assert_eq!(signal.doppler, Some(-528.131_042_480_468_8));
        assert_eq!(signal.snr, Some(45.0));
        assert_eq!(signal.lli, 2);
    }

    /// The cell of MSM4, MSM5, MSM6 and MSM7 with the same values: pseudorange 146.3830361 m
    /// (2^13 * 2^-24 ms for 15 bits, 2^18 * 2^-29 for 20 bits), phase range 585.5321445 m
    /// (2^20 * 2^-29 ms for 22 bits, 2^22 * 2^-31 for 24 bits) and 40 dB-Hz (40 for 6 bits,
    /// 640 * 0.0625 for 10 bits). With the satellite of `SAT5` all four give the pseudorange
    /// and the phase of `msm7_gives_the_values_of_the_cell`.
    fn same_cell(kind: u8) -> CellFields {
        let low = kind < 6;
        CellFields {
            pseudorange: if low { 8192 } else { 262_144 },
            phase: if low { 1_048_576 } else { 4_194_304 },
            lock: 5,
            half: 0,
            cnr: if low { 40 } else { 640 },
            rate: 5000,
        }
    }

    /// MSM4 to MSM7 give the same values from their own field widths and units. Only MSM5 and
    /// MSM7 give the Doppler (-528.1310425 Hz as above). The lock time 5 is no slip and the
    /// half-cycle flag is 0, so the LLI is 0.
    #[test]
    fn the_four_layouts_give_the_same_values() {
        for kind in 4..=7_u8 {
            let number = 1070 + u16::from(kind);
            let cell = same_cell(kind);
            let payload = message(
                number,
                kind,
                false,
                515_221_000,
                0,
                &[(5, SAT5)],
                &[2],
                &[1],
                &[cell],
            );
            let epoch = epoch_of(&mut gps_decoder(), &payload);
            let signal = &epoch.satellites[0].signals[0];
            assert!((signal.pseudorange.unwrap() - 21_135_514.672_036).abs() < 1e-5);
            assert!((signal.phase.unwrap() - 111_070_186.992_187).abs() < 1e-5);
            assert_eq!(signal.snr, Some(40.0));
            assert_eq!(signal.lli, 0);
            let rates = kind == 5 || kind == 7;
            assert_eq!(signal.doppler.is_some(), rates);
            if rates {
                assert_eq!(signal.doppler, Some(-528.131_042_480_468_8));
            }
        }
    }

    /// The invalid markers (`src/rtcm3.c:2390`, `2397-2415`): the rough range 255 gives range
    /// 0, so no pseudorange and no phase even when their fields are valid; the other markers
    /// of MSM7 are -524288 (pseudorange), -8388608 (phase) and -16384 (fine rate). A value
    /// that is not marked is kept: the phase here, with the pseudorange marked.
    #[test]
    fn invalid_fields_give_no_value() {
        let no_range = SatFields { rough: 255, ..SAT5 };
        let payload = message(
            1077,
            7,
            false,
            515_221_000,
            0,
            &[(5, no_range)],
            &[2],
            &[1],
            &[CELL7],
        );
        let epoch = epoch_of(&mut gps_decoder(), &payload);
        let signal = &epoch.satellites[0].signals[0];
        assert_eq!((signal.pseudorange, signal.phase), (None, None));
        // the Doppler needs only the fine rate: the rate of the satellite is read as is
        assert!(signal.doppler.is_some());
        let marked = CellFields {
            pseudorange: -524_288,
            rate: -16_384,
            ..CELL7
        };
        let payload = message(
            1077,
            7,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[2],
            &[1],
            &[marked],
        );
        let epoch = epoch_of(&mut gps_decoder(), &payload);
        let signal = &epoch.satellites[0].signals[0];
        assert_eq!(signal.pseudorange, None);
        assert!((signal.phase.unwrap() - 111_070_186.992_187).abs() < 1e-5);
        assert_eq!(signal.doppler, None);
        let marked = CellFields {
            phase: -8_388_608,
            ..CELL7
        };
        let payload = message(
            1077,
            7,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[2],
            &[1],
            &[marked],
        );
        let epoch = epoch_of(&mut gps_decoder(), &payload);
        let signal = &epoch.satellites[0].signals[0];
        assert_eq!(signal.phase, None);
        assert!(signal.pseudorange.is_some());
    }

    /// A one-cell MSM7 message of GPS satellite `id` at the time of week `ms` with the flag
    /// `sync`.
    fn gps_msm7(id: u8, ms: u32, sync: u32) -> Payload {
        message(
            1077,
            7,
            false,
            ms,
            sync,
            &[(id, SAT5)],
            &[2],
            &[1],
            &[CELL7],
        )
    }

    /// The prns of an epoch.
    fn prns(epoch: &ObsEpoch) -> Vec<u8> {
        epoch.satellites.iter().map(|s| s.satellite.prn()).collect()
    }

    /// The flag "more messages follow" 1 gives no data and keeps the records; the message with
    /// 0 gives the epoch with the satellites of both (`return sync?0:1`, `src/rtcm3.c:2418`).
    #[test]
    fn the_epoch_ends_with_the_message_that_has_flag_0() {
        let mut decoder = gps_decoder();
        let first = gps_msm7(5, 515_221_000, 1);
        assert_eq!(
            decoder.decode_frame(&first.frame()).unwrap(),
            Rtcm3Output::NoData
        );
        assert!(!decoder.obs_complete);
        let epoch = epoch_of(&mut decoder, &gps_msm7(7, 515_221_000, 0));
        assert_eq!(prns(&epoch), [5, 7]);
        assert!(decoder.obs_complete);
    }

    /// A message of another time starts a new epoch (`src/rtcm3.c:2223-2226`), and a finished
    /// epoch is cleared by the next header (`2285`).
    #[test]
    fn a_new_time_or_a_finished_epoch_starts_a_new_epoch() {
        let mut decoder = gps_decoder();
        decoder
            .decode_frame(&gps_msm7(5, 515_221_000, 1).frame())
            .unwrap();
        let epoch = epoch_of(&mut decoder, &gps_msm7(7, 515_222_000, 0));
        assert_eq!(prns(&epoch), [7]);
        assert_eq!(epoch.time.to_gps_week(), (1562, 515_222.0));
        // the epoch is finished: the next message of the same time starts again
        let epoch = epoch_of(&mut decoder, &gps_msm7(9, 515_222_000, 0));
        assert_eq!(prns(&epoch), [9]);
    }

    /// BeiDou time is 14 s behind: the same raw time is a later time than GPS, so it does not
    /// join the GPS epoch and the epoch holds only BeiDou (the reason that C writes only the
    /// BeiDou records of a stream that sends GPS time in all messages).
    #[test]
    fn beidou_does_not_join_a_gps_epoch_of_the_same_raw_time() {
        let mut decoder = gps_decoder();
        decoder
            .decode_frame(&gps_msm7(5, 515_221_000, 1).frame())
            .unwrap();
        let beidou = message(
            1127,
            7,
            false,
            515_221_000,
            0,
            &[(3, SAT5)],
            &[2],
            &[1],
            &[CELL7],
        );
        let epoch = epoch_of(&mut decoder, &beidou);
        assert_eq!(epoch.satellites.len(), 1);
        assert_eq!(epoch.satellites[0].satellite.system(), System::BeiDou);
        assert_eq!(epoch.time.to_gps_week(), (1562, 515_235.0));
    }

    /// The cell mask has holes: the cells run satellite by satellite over the signals that the
    /// mask keeps (`src/rtcm3.c:2248-2272`). Satellites 5 and 7 and signals 2 and 3 with the
    /// mask `1 0 0 1`: cell 0 is satellite 5 with 1C, cell 1 is satellite 7 with 1P (its
    /// pseudorange 2^17 * 2^-29 ms = 73.19151807 m, so 21135368.289 + 73.191518 =
    /// 21135441.480518 m). Satellite 40 has no GPS number and its cell is skipped.
    #[test]
    fn the_cells_follow_the_mask() {
        let second = CellFields {
            pseudorange: 131_072,
            ..CELL7
        };
        let sats = [(5, SAT5), (7, SAT5), (40, SAT5)];
        let mask = [1, 0, 0, 1, 1, 0];
        let cells = [CELL7, second, CELL7];
        let payload = message(
            1077,
            7,
            false,
            515_221_000,
            0,
            &sats,
            &[2, 3],
            &mask,
            &cells,
        );
        let epoch = epoch_of(&mut gps_decoder(), &payload);
        assert_eq!(prns(&epoch), [5, 7]);
        let first = &epoch.satellites[0].signals;
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].code, Code::L1C);
        assert!((first[0].pseudorange.unwrap() - 21_135_514.672_036).abs() < 1e-5);
        let signal = &epoch.satellites[1].signals[0];
        assert_eq!(signal.code, Code::L1P);
        assert!((signal.pseudorange.unwrap() - 21_135_441.480_518).abs() < 1e-5);
    }

    /// Two signals of GPS L1 (1C and 1P): C takes slot 0 and P the first extended slot, so the
    /// signals come in the order of the slots (C, then P), each with its own cell.
    #[test]
    fn signals_take_their_slots() {
        let second = CellFields {
            pseudorange: 131_072,
            ..CELL7
        };
        let cells = [CELL7, second];
        let payload = message(
            1077,
            7,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[2, 3],
            &[1, 1],
            &cells,
        );
        let epoch = epoch_of(&mut gps_decoder(), &payload);
        let signals = &epoch.satellites[0].signals;
        let codes: Vec<Code> = signals.iter().map(|s| s.code).collect();
        assert_eq!(codes, [Code::L1C, Code::L1P]);
        assert!((signals[0].pseudorange.unwrap() - 21_135_514.672_036).abs() < 1e-5);
        assert!((signals[1].pseudorange.unwrap() - 21_135_441.480_518).abs() < 1e-5);
    }

    /// A lock time that is smaller than the last one is a slip (`lossoflock`,
    /// `src/rtcm3.c:244-249`): 10 then 5 gives LLI 0 then 1; no half-cycle flag here.
    #[test]
    fn a_smaller_lock_time_is_a_slip() {
        let mut decoder = gps_decoder();
        let cell = |lock| CellFields {
            lock,
            half: 0,
            ..CELL7
        };
        let first = message(
            1077,
            7,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[2],
            &[1],
            &[cell(10)],
        );
        assert_eq!(
            epoch_of(&mut decoder, &first).satellites[0].signals[0].lli,
            0
        );
        let second = message(
            1077,
            7,
            false,
            515_222_000,
            0,
            &[(5, SAT5)],
            &[2],
            &[1],
            &[cell(5)],
        );
        assert_eq!(
            epoch_of(&mut decoder, &second).satellites[0].signals[0].lli,
            1
        );
    }

    /// The decoder of the GLONASS tests: GPS 2009-12-18 23:07:00, as the time of day test.
    fn glonass_decoder() -> Rtcm3Decoder {
        let mut decoder = Rtcm3Decoder::new();
        decoder.set_time(Time::from_calendar([2009.0, 12.0, 18.0, 23.0, 7.0, 0.0]).unwrap());
        decoder
    }

    /// An MSM5 message of GLONASS satellite `id` with extended information `extended`: one
    /// signal (id 2, L1 C) and the cell of `same_cell`.
    fn glonass_msm5(id: u8, extended: u32) -> Payload {
        let sat = SatFields { extended, ..SAT5 };
        message(
            1085,
            5,
            true,
            7_600_000,
            0,
            &[(id, sat)],
            &[2],
            &[1],
            &[same_cell(5)],
        )
    }

    /// The first signal of the first satellite of the epoch of a message.
    fn first_signal(decoder: &mut Rtcm3Decoder, payload: &Payload) -> SignalObs {
        epoch_of(decoder, payload).satellites[0].signals[0].clone()
    }

    /// The extended information 10 is the channel 3 (10 - 7, `src/rtcm3.c:2236`): the G1
    /// frequency is 1602 MHz + 3 * 0.5625 MHz = 1603.6875 MHz, so the phase is
    /// (21135368.289 + 585.5321445) * 1603.6875e6 / 299792458 = 113063100.952148 cycles and
    /// the Doppler -(100 + 0.5) * 1603.6875e6 / 299792458 = -537.607238 Hz (a float). The
    /// channel is stored: a later message with 15 ("not known") and 14 take it.
    #[test]
    fn glonass_channel_comes_from_the_extended_information_and_is_kept() {
        let mut decoder = glonass_decoder();
        let signal = first_signal(&mut decoder, &glonass_msm5(3, 10));
        assert!((signal.phase.unwrap() - 113_063_100.952_148).abs() < 1e-4);
        assert_eq!(signal.doppler, Some(-537.607_238_769_531_2));
        let satellite = Satellite::new(System::Glonass, 3).unwrap();
        assert_eq!(decoder.glonass_channel(satellite), Some(3));
        for extended in [15, 14] {
            let signal = first_signal(&mut decoder, &glonass_msm5(3, extended));
            assert!((signal.phase.unwrap() - 113_063_100.952_148).abs() < 1e-4);
        }
    }

    /// A satellite with no channel known has the frequency 0 (`fcn=-8`, `src/rtcm3.c:2234`,
    /// `2252`): the pseudorange is kept, the phase and the Doppler are 0, so `None`.
    #[test]
    fn glonass_without_a_channel_has_no_phase() {
        let signal = first_signal(&mut glonass_decoder(), &glonass_msm5(3, 15));
        assert!(signal.pseudorange.is_some());
        assert_eq!((signal.phase, signal.doppler), (None, None));
    }

    /// A message 1020 with the channel field 12 (channel 5) for slot 5.
    fn glonass_ephemeris_1020(prn: u32) -> Payload {
        // 12 bits of number and 348 of body: 45 bytes; the fields after the channel are 0.
        let mut payload = Payload::new(45, 1020);
        payload.put(6, prn);
        payload.put(5, 12);
        payload
    }

    /// The order of the channel sources (`src/rtcm3.c:2235-2246`): the extended information
    /// first, then the stored ephemeris, then the stored channel. Slot 5 has channel 5 in its
    /// ephemeris (frequency 1602 MHz + 5 * 0.5625 MHz: phase 113142415.649414 cycles). With
    /// the information 15 the ephemeris gives it, also when an earlier message stored channel
    /// 3 in the channel table; the information 10 wins over the ephemeris.
    #[test]
    fn glonass_channel_order_is_information_then_ephemeris_then_table() {
        let mut decoder = glonass_decoder();
        // the table holds channel 3 for slot 5
        first_signal(&mut decoder, &glonass_msm5(5, 10));
        let output = decoder.decode_frame(&glonass_ephemeris_1020(5).frame());
        assert!(matches!(output, Ok(Rtcm3Output::Navigation(_))));
        let signal = first_signal(&mut decoder, &glonass_msm5(5, 15));
        assert!((signal.phase.unwrap() - 113_142_415.649_414).abs() < 1e-4);
        let signal = first_signal(&mut decoder, &glonass_msm5(5, 10));
        assert!((signal.phase.unwrap() - 113_063_100.952_148).abs() < 1e-4);
        // the ephemeris does not change the table
        let satellite = Satellite::new(System::Glonass, 5).unwrap();
        assert_eq!(decoder.glonass_channel(satellite), Some(3));
    }

    /// MSM1 to MSM3 (1071 to 1073) read the header only (`decode_msm0`, `src/rtcm3.c:2358`):
    /// no record is added, and the flag ends the epoch that the earlier messages built.
    #[test]
    fn msm1_to_msm3_end_the_epoch_without_records() {
        let mut decoder = gps_decoder();
        decoder
            .decode_frame(&gps_msm7(5, 515_221_000, 1).frame())
            .unwrap();
        let mut payload = header(HEAD_SIZE, 1073, false, 515_221_000, 1);
        masks(&mut payload, &[5], &[2], &[1]);
        assert_eq!(
            decoder.decode_frame(&payload.frame()).unwrap(),
            Rtcm3Output::NoData
        );
        let mut payload = header(HEAD_SIZE, 1071, false, 515_221_000, 0);
        masks(&mut payload, &[7], &[2], &[1]);
        let epoch = epoch_of(&mut decoder, &payload);
        assert_eq!(prns(&epoch), [5]);
    }

    /// A message that holds the header but not the data of its cells is no error: it adds no
    /// record and returns the flag (`src/rtcm3.c:2378-2384`). The payload of the MSM7 message
    /// of one cell has 12 + 157 + 1 = 170 bits up to the data and 36 + 80 = 116 bits of data
    /// (8 + 4 + 10 + 14 for the satellite, 20 + 24 + 10 + 1 + 10 + 15 for the cell): 286
    /// bits. 35 bytes hold 280 bits and 36 bytes hold 288 bits.
    #[test]
    fn a_message_with_missing_data_adds_nothing() {
        let full = gps_msm7(5, 515_221_000, 0);
        assert_eq!(full.bytes.len(), 36);
        let short = Rtcm3Frame::from_payload(&full.bytes[..35]).unwrap();
        let mut decoder = gps_decoder();
        let Ok(Rtcm3Output::Epoch(epoch)) = decoder.decode_frame(&short) else {
            panic!("no epoch");
        };
        assert!(epoch.satellites.is_empty());
        let more = gps_msm7(5, 515_221_000, 1);
        let short = Rtcm3Frame::from_payload(&more.bytes[..35]).unwrap();
        assert_eq!(decoder.decode_frame(&short).unwrap(), Rtcm3Output::NoData);
        assert!(!decoder.obs_complete);
    }

    /// The numbers: 1078 to 1080 and the other gaps of the groups have no decoder; 1137 is
    /// NavIC MSM7 (satellite 3, signal 2 is 1D, `src/rtcm3.c:2840`), 1117 QZSS (id 1 is PRN 193)
    /// and 1107 SBAS (id 1 is PRN 120, signal 2 is 1C).
    #[test]
    fn the_numbers_of_the_systems() {
        let mut decoder = gps_decoder();
        for number in [1078, 1080, 1088, 1138] {
            let payload = header(HEAD_SIZE, number, false, 515_221_000, 0);
            assert_eq!(
                decoder.decode_frame(&payload.frame()).unwrap(),
                Rtcm3Output::NoData
            );
        }
        for (number, id, system, prn) in [
            (1137, 3, System::Navic, 3),
            (1117, 1, System::Qzss, 193),
            (1107, 1, System::Sbas, 120),
        ] {
            let sats = [(id, SAT5)];
            let payload = message(
                number,
                7,
                false,
                515_221_000,
                0,
                &sats,
                &[2],
                &[1],
                &[CELL7],
            );
            let epoch = epoch_of(&mut decoder, &payload);
            assert_eq!(epoch.satellites.len(), 1);
            assert_eq!(epoch.satellites[0].satellite.system(), system);
            assert_eq!(epoch.satellites[0].satellite.prn(), prn);
            assert!(epoch.satellites[0].signals[0].pseudorange.is_some());
        }
    }

    /// The Doppler of an earlier epoch does not stay: a satellite that comes back in the next
    /// epoch with a message that has no rates (MSM4) has no Doppler.
    #[test]
    fn a_doppler_does_not_stay_in_the_next_epoch() {
        let mut decoder = gps_decoder();
        let signal = first_signal(&mut decoder, &gps_msm7(5, 515_221_000, 0));
        assert!(signal.doppler.is_some());
        let next = message(
            1074,
            4,
            false,
            515_222_000,
            0,
            &[(5, SAT5)],
            &[2],
            &[1],
            &[same_cell(4)],
        );
        assert_eq!(first_signal(&mut decoder, &next).doppler, None);
    }

    /// A message 1004 of the time of week `ms` with the flag `sync` and the GPS satellites
    /// `prns`: the header of C `decode_head1001` (`src/rtcm3.c:301-316`: station 611,
    /// smoothing 0, interval 0) and per satellite the fields of `decode_type1004`
    /// (`404-415`), all 0. Such a satellite has a record with codes and no value.
    fn gps_1004(ms: u32, sync: u32, prns: &[u8]) -> Payload {
        let mut payload = Payload::new(0, 1004);
        payload.put(12, 611);
        payload.put(30, ms);
        payload.put(1, sync);
        payload.put(5, prns.len() as u32);
        payload.put(1, 0);
        payload.put(3, 0);
        for &prn in prns {
            payload.put(6, u32::from(prn));
            for width in [1, 24, 20, 7, 8, 8, 2, 14, 20, 7, 8] {
                payload.put(width, 0);
            }
        }
        payload
    }

    /// A legacy message that ends the epoch gives the Doppler of the MSM records: C keeps
    /// `D` in the record (`src/rtcm3.c:2263-2266`); 1004 does not clear the unfinished
    /// epoch (`307`) and does not write `D` (`394-453`). Value as in
    /// `msm7_gives_the_values_of_the_cell`.
    #[test]
    fn a_legacy_message_that_ends_the_epoch_keeps_the_msm_doppler() {
        let mut decoder = gps_decoder();
        let first = decoder.decode_frame(&gps_msm7(5, 515_221_000, 1).frame());
        assert_eq!(first.unwrap(), Rtcm3Output::NoData);
        let epoch = epoch_of(&mut decoder, &gps_1004(515_221_000, 0, &[]));
        assert_eq!(prns(&epoch), [5]);
        let doppler = epoch.satellites[0].signals[0].doppler;
        assert_eq!(doppler, Some(-528.131_042_480_468_8));
    }

    /// A record made after a legacy header cleared the epoch has no old Doppler: 1077 with
    /// flag 0 ends the epoch; 1004 of the same time with flag 1 clears it (`307`) and adds
    /// G07; 1077 of the same time with the fine rate marked invalid (-16384) adds G05 as a
    /// new record, `D` 0 (`270`), and writes no `D` (`2263`).
    #[test]
    fn a_new_record_after_a_legacy_clear_has_no_old_doppler() {
        let mut decoder = gps_decoder();
        let signal = first_signal(&mut decoder, &gps_msm7(5, 515_221_000, 0));
        assert!(signal.doppler.is_some());
        let header = decoder.decode_frame(&gps_1004(515_221_000, 1, &[7]).frame());
        assert_eq!(header.unwrap(), Rtcm3Output::NoData);
        let marked = CellFields {
            rate: -16_384,
            ..CELL7
        };
        let again = message(
            1077,
            7,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[2],
            &[1],
            &[marked],
        );
        let epoch = epoch_of(&mut decoder, &again);
        assert_eq!(prns(&epoch), [7, 5]);
        let signal = &epoch.satellites[1].signals[0];
        assert_eq!(signal.code, Code::L1C);
        assert!(signal.pseudorange.is_some());
        assert_eq!(signal.doppler, None);
    }

    /// A frame with a good CRC and a payload of 1 byte whose number, read from the bits that
    /// run into the CRC as C does (`src/rtcm3.c:2729`), is 1077: the payload byte is 0x43 and
    /// the CRC starts with the nibble 0x5, so the 12 bits are 0x435. The 6 reserved bits are
    /// 010001, which C does not read; with them the CRC is 0x5774D1 (CRC-24Q of
    /// `D3 44 01 43`, computed outside this code).
    const SHORT_1077: [u8; 7] = [0xD3, 0x44, 0x01, 0x43, 0x57, 0x74, 0xD1];

    /// The decoder output of a byte stream.
    fn outputs(bytes: &[u8]) -> Vec<Rtcm3Output> {
        let mut reader = crate::rtcm3::Rtcm3Reader::new();
        let mut decoder = gps_decoder();
        reader.push(bytes);
        let mut out = Vec::new();
        while let Some(frame) = reader.next_frame() {
            out.push(decoder.decode_frame(&frame).unwrap());
        }
        out
    }

    /// A short frame that C reads as 1077 clears a finished epoch before its length check
    /// (`src/rtcm3.c:2285`). The reader drops the frame, so the decoder keeps the finished
    /// epoch until the next MSM header, which clears it the same way: the outputs equal
    /// those of the stream without the short frame.
    #[test]
    fn short_frame_with_an_msm_number_changes_no_output() {
        let epoch1 = gps_msm7(5, 515_221_000, 0).frame();
        let epoch2 = gps_msm7(7, 515_222_000, 0).frame();
        let mut plain = epoch1.to_bytes();
        plain.extend(epoch2.to_bytes());
        let mut with_short = epoch1.to_bytes();
        with_short.extend(SHORT_1077);
        with_short.extend(epoch2.to_bytes());
        let expected = outputs(&plain);
        assert_eq!(expected.len(), 2);
        assert!(matches!(expected[0], Rtcm3Output::Epoch(_)));
        assert_eq!(outputs(&with_short), expected);
        let mut reader = crate::rtcm3::Rtcm3Reader::new();
        reader.push(&SHORT_1077);
        assert!(reader.next_frame().is_none());
        assert_eq!(reader.stats().short_frames, 1);
    }

    /// Slots of the codes of `ids` in `system` with the given code options.
    fn slots_with(system: System, ids: &[u8], chosen: &[(System, Code)]) -> Vec<Option<usize>> {
        let mut options = CodeOptions::default();
        for &(system, code) in chosen {
            assert!(options.choose(system, code));
        }
        signal_index(system, &codes(system, ids), &options)
    }

    /// Code options change the choice of `sigindex` (`src/rtcm3.c:2140`, `getcodepri`
    /// `src/rtkcmn.c:836`). GPS 2W (id 10) and 2X (id 17): by the table 2W wins (priority
    /// 11 against 5); with `L2X` chosen 2X has 15 and 2W has 0, so 2W is extended (slot
    /// `NFREQ`) and 2X takes slot 1. GPS 1C (id 2) and 1W (id 4): 1C wins by the table; with
    /// `L1W` chosen, 1W takes slot 0. GLONASS 1C (id 2) and 1P (id 3): with `L1P` chosen, 1P
    /// takes slot 0.
    #[test]
    fn code_options_choose_the_slot() {
        assert_eq!(
            slots_with(System::Gps, &[10, 17], &[]),
            [Some(1), Some(NFREQ)]
        );
        assert_eq!(
            slots_with(System::Gps, &[10, 17], &[(System::Gps, Code::L2X)]),
            [Some(NFREQ), Some(1)]
        );
        assert_eq!(
            slots_with(System::Gps, &[2, 4], &[(System::Gps, Code::L1W)]),
            [Some(NFREQ), Some(0)]
        );
        assert_eq!(
            slots_with(System::Glonass, &[2, 3], &[(System::Glonass, Code::L1P)]),
            [Some(NFREQ), Some(0)]
        );
        // an option of another system changes nothing
        assert_eq!(
            slots_with(System::Gps, &[10, 17], &[(System::Qzss, Code::L2X)]),
            [Some(1), Some(NFREQ)]
        );
    }

    /// The decoder with `-INVPRR`.
    fn inverting_decoder() -> Rtcm3Decoder {
        let mut decoder = gps_decoder();
        decoder.set_options(Rtcm3Options {
            invert_phase_range_rate: true,
            ..Rtcm3Options::default()
        });
        decoder
    }

    /// A message with the satellite rate and the fine rate of the cell given.
    fn rate_message(kind: u8, rate: i32, fine: i32) -> Payload {
        let number = 1070 + u16::from(kind);
        let sat = SatFields { rate, ..SAT5 };
        let cell = CellFields {
            rate: fine,
            ..same_cell(kind)
        };
        message(
            number,
            kind,
            false,
            515_221_000,
            0,
            &[(5, sat)],
            &[2],
            &[1],
            &[cell],
        )
    }

    /// `-INVPRR` negates the rate and the fine rate of MSM7 (`src/rtcm3.c:2582`, `2607`), so
    /// the Doppler of `msm7_gives_the_values_of_the_cell` (-(100 + 0.5) * f / c) has the
    /// other sign: 528.1310424804688 (the negation is exact).
    #[test]
    fn invprr_negates_the_msm7_doppler() {
        let signal = first_signal(&mut inverting_decoder(), &rate_message(7, 100, 5000));
        assert_eq!(signal.doppler, Some(528.131_042_480_468_8));
    }

    /// MSM5 has no such test (`src/rtcm3.c:2456-2481`): the Doppler stays.
    #[test]
    fn invprr_does_not_change_msm5() {
        let signal = first_signal(&mut inverting_decoder(), &rate_message(5, 100, 5000));
        assert_eq!(signal.doppler, Some(-528.131_042_480_468_8));
    }

    /// An invalid fine rate (-16384) gives no Doppler, with the option or without
    /// (`src/rtcm3.c:2263`). An invalid satellite rate (-8192) stays 0 and is not negated
    /// (`2580-2583`), so only the fine rate counts: without the option -(0 + 0.5) * f / c =
    /// -2.6275177001953125 (a float), with it the other sign.
    #[test]
    fn invprr_keeps_the_invalid_values_of_msm7() {
        let invalid_fine = rate_message(7, 100, -16_384);
        assert_eq!(
            first_signal(&mut inverting_decoder(), &invalid_fine).doppler,
            None
        );
        assert_eq!(
            first_signal(&mut gps_decoder(), &invalid_fine).doppler,
            None
        );
        let invalid_rate = rate_message(7, -8192, 5000);
        let plain = first_signal(&mut gps_decoder(), &invalid_rate);
        assert_eq!(plain.doppler, Some(-2.627_517_700_195_312_5));
        let inverted = first_signal(&mut inverting_decoder(), &invalid_rate);
        assert_eq!(inverted.doppler, Some(2.627_517_700_195_312_5));
    }

    // Source-derived: sigindex considers all mask signals before cell presence, and
    // save_msm_obs writes only present cells (rtcm3.c:2126-2162,2214,2248-2270).
    #[test]
    fn source_slots_preserve_missing_preferred_cells_and_priority_zero() {
        for kind in 4..=7 {
            let mut decoder = gps_decoder();
            let payload = message(
                1070 + u16::from(kind),
                kind,
                false,
                515_221_000,
                0,
                &[(5, SAT5)],
                &[2, 3],
                &[0, 1],
                &[same_cell(kind)],
            );
            let epoch = epoch_of(&mut decoder, &payload);
            let satellite = &epoch.satellites[0];
            assert_eq!(satellite.source_signal(0), None);
            assert_eq!(satellite.source_signal(4).unwrap().code, Code::L1P);
            assert_eq!(
                satellite.pseudorange(0, epoch.code_selection.as_ref()),
                None
            );
            let mut decoder = gps_decoder();
            decoder.set_options(super::super::Rtcm3Options::from_options("-GL1W").unwrap());
            let payload = message(
                1070 + u16::from(kind),
                kind,
                false,
                515_221_000,
                0,
                &[(5, SAT5)],
                &[2],
                &[1],
                &[same_cell(kind)],
            );
            let epoch = epoch_of(&mut decoder, &payload);
            assert_eq!(epoch.satellites[0].source_signal(0), None);
            assert_eq!(
                epoch.satellites[0].source_signal(4).unwrap().code,
                Code::L1C
            );
        }
    }

    #[test]
    fn source_slots_keep_late_preferred_signal_and_mixed_equal_codes() {
        let mut decoder = gps_decoder();
        decoder.set_options(super::super::Rtcm3Options::from_options("-GL2X").unwrap());
        let payload = message(
            1077,
            7,
            false,
            515_221_000,
            0,
            &[(5, SAT5)],
            &[10, 17],
            &[1, 1],
            &[CELL7, CELL7],
        );
        let epoch = epoch_of(&mut decoder, &payload);
        assert_eq!(
            epoch.satellites[0].source_signal(1).unwrap().code,
            Code::L2X
        );
        assert_eq!(
            epoch.satellites[0].source_signal(4).unwrap().code,
            Code::L2W
        );
        let mut decoder = gps_decoder();
        decoder.set_options(super::super::Rtcm3Options::from_options("-GL1P").unwrap());
        let payload = message(
            1077,
            7,
            false,
            515_221_000,
            1,
            &[(5, SAT5)],
            &[2, 3],
            &[1, 1],
            &[CELL7, CELL7],
        );
        decoder.decode_frame(&payload.frame()).unwrap();
        let epoch = epoch_of(&mut decoder, &gps_1004(515_221_000, 0, &[5]));
        let satellite = &epoch.satellites[0];
        assert_eq!(satellite.source_signal(0).unwrap().code, Code::L1C);
        assert_eq!(satellite.source_signal(4).unwrap().code, Code::L1C);
        assert_eq!(satellite.source_signal(0).unwrap().pseudorange, None);
        assert!(satellite.source_signal(4).unwrap().pseudorange.is_some());
        assert_eq!(
            satellite.pseudorange(0, epoch.code_selection.as_ref()),
            None
        );
    }
}
