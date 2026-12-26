//! The C rules of `convbin` for the observation file and for the GPS navigation file, the
//! parsers of its RINEX 2.11 observation and navigation files, the parser of its 3.04
//! navigation file for the Galileo, BeiDou, QZSS and SBAS records, the parser of its 3.04
//! observation file for every system (rules W1 to W8), and the inputs and the comparison of
//! the SPP run of `rnx2rtkp`. The C source is RTKLIB-EX at the reference commit
//! (commit 62d4677).
//!
//! The blocks "The stored C files and the run date", "The ionosphere lines of a 3.xx
//! navigation header" and "The default systems of convbin and the header line form" hold
//! the helpers of the RINEX writer tests and of the converter test. The functions
//! `obs_file_difference` and `nav_file_difference` compare a whole written file with a C
//! file, for pass 2 of the converter.
//!
//! The functions here are the oracle of the local tests `local_observations`,
//! `local_navigation`, `local_spp`, `local_glonass_records`, `local_galileo_records`,
//! `local_beidou_records`, `local_qzss_records` and `local_observations_304`. They
//! do not call the code under test for a rule:
//! `c_slot` does not call `sig_idx` of `src/ubx/rawx.rs`, and the file parser does not
//! use the RINEX readers of the library (the observation reader joins the types into
//! codes, so it loses which field is blank).
//!
//! The ids of the premises and checks of this module (for example P-S1) are printed by
//! the asserts of the test files that use it; search the id under `tests/` to find the
//! check. A layout, limit or code value of this module whose doc names no standard is a
//! value of RTKLIB-EX.
//!
//! The comparisons with stored C files have these exceptions, and each helper that
//! applies one says why: the run date of the program line differs by nature (it is the
//! time of the run); the line `APPROX POSITION XYZ`, which comes from a single point
//! solution, and the numbers of a navigation file are equal only on the host of the
//! stored output in a release build, else within one print step, because the last bits of
//! the math library differ; known differences KD-CW3 and KD-CW4 of
//! `rtklib2_formats::convert::write`.
//!
//! This module never prints anything. The types of this module derive no `Debug`, and
//! an error text names a rule id (V1 to V8 for the observation file, V1 and F2 to F5 for
//! the 2.11 navigation files, V1, F2, F3 and F6 to F8 for the 3.04 navigation file, V1 and
//! W1 to W8 for the 3.04 observation file), a line number and a fixed reason, never the
//! text of a line, so a failing local test cannot leak a value of a local file.
//!
//! # What the writer does that is not ported, and why it has no effect on run 1
//!
//! Run 1 of the local data set uses none of these, so the file has no such record or change:
//!
//! * the phase shift of a signal: convbin never sets the phase shift, so every shift is 0;
//! * `-sortsats` and `-halfc`: both are off, and run 1 does not give them;
//! * the station event and its slips: the local station number of the conversion pass
//!   starts at -1, so the test of the station number is true at the first epoch, where
//!   it only sets the number to 0 (for receiver data). C writes no event and sets no slip
//!   there only because the event needs a number of 0 or more, and the number is
//!   still -1 at that test. Later the number stays 0, so it never changes.
//!
//! The time mark records need an event flag of 5, which only a UBX-TIM-TM2 frame gives.
//! They are no epoch: `parse_obs_211` and `parse_obs_304` check their form (rules V8 and
//! W8), skip them and keep their places in `marks`. Their text is checked by
//! `obs_file_difference`.
//!
//! # The navigation file: what is not ported or differs
//!
//! * When the digits of a value round up to 10^n, C prints n+1 digits with the old
//!   exponent, so the text, and the value that C reads back, are 10 times too small.
//!   `c_nav_text` ports this and `parse_nav_value` reads it as written.
//!   `nav_value_matches` does not model it: such a value (it needs 12 leading nines for an
//!   ephemeris value) fails the check N2 or N3 loudly.
//! * The header lines of the time corrections and of the leap seconds of the navigation
//!   file are written only with `-ot` and `-ol`. Run 1 gives neither, and the parser skips
//!   every header line that is not an ION line or `END OF HEADER`.
//! * The label of an ION line follows the values and 10 blanks, so its column is 61 only
//!   when no value has more than 4 digits. The parser finds the label by the end of the
//!   line (`parse_nav_header`).

#![allow(dead_code, reason = "each test crate uses a part of this module")]

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use rtklib2_core::Error;
use rtklib2_core::atmos::Klobuchar;
use rtklib2_core::ephemeris::Navigation;
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris, GroupDelay, SbasEphemeris, ura_index};
use rtklib2_core::obs::{CodeSelection, ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::spp::{Solution, Spp, SppOptions};
use rtklib2_core::time::{CalendarFields, Time};
use rtklib2_formats::convert::obstypes::ObsKinds;
use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};
use rtklib2_formats::convert::scan::scan;
use rtklib2_formats::convert::write::{RinexOutputs, WriteCounts, write_rinex};
use rtklib2_formats::navmsg::NavEvent;
use rtklib2_formats::navmsg::sbas::SbasMessage;
use rtklib2_formats::rinex::NavFileKind;
use rtklib2_formats::ubx::nav_time::{NavSol, NavTimeGps};
use rtklib2_formats::ubx::rawx::{Rawx, RawxDecoder};
use rtklib2_formats::ubx::sfrbx::{Sfrbx, SfrbxDecoder};
use rtklib2_formats::ubx::{Frame, FrameReader};

use crate::common::{
    DEVIATION_BOUND, POSITION_BOUND, PosLine, STORED_OUTPUT_HOST, TIME_BOUND, compare_pos_line,
    testdata,
};

/// Number of frequency slots of a satellite in the C build: 4 (section 10 of
/// `testdata/reference/commands.txt`, "Build of convbin").
pub const NFREQ: usize = 4;

/// Number of extra slots in the C build: 3 (the same place).
pub const NEXOBS: usize = 3;

/// Number of slots of a satellite: `NFREQ+NEXOBS`, the size of each array of an
/// observation record of C.
pub const SLOTS: usize = NFREQ + NEXOBS;

/// The UBX slot rule uses slots `NFREQ` and `NFREQ+1` for the extra codes, so it needs 2 extra
/// slots; with `NEXOBS` below 2 the port would be wrong.
const _: () = assert!(NEXOBS >= 2);

/// Most satellites of one epoch (RTKLIB-EX value).
pub const MAXOBS: usize = 96;

/// Time tolerance of convbin in s (the default of `-tt`, RTKLIB-EX value).
pub const TTOL: f64 = 0.005;

/// The cycle slip bit of the LLI (bit 0; RTKLIB-EX value).
pub const LLI_SLIP: u8 = 0x01;

/// The bits of the LLI that the observation file keeps: cycle slip, half cycle and BOC
/// tracking (the bits 1, 2 and 4; RTKLIB-EX value).
pub const LLI_MASK: u8 = 0x07;

/// The RINEX version of run 1 (`-v 2.11`) as a number: the version times 100, which is
/// 211.
pub const RINEX_VERSION: u32 = 211;

/// The highest version number that the header type rule `rinex2_slot` treats as version 2
/// (RTKLIB-EX value).
const VERSION_2_LAST: u32 = 299;

/// The first version number of the RINEX 2.12 rules of the header type rule `rinex2_slot`
/// (RTKLIB-EX value).
const VERSION_2_12: u32 = 212;

/// The factor of the number rule for a printed value: `|x - p| <= 0.51 u`, where `u` is
/// the size of the last printed digit. 0.5 is the rounding of the print; 0.01 is the
/// margin for the few ulp between the Rust and the C value.
pub const PRINT_BOUND_FACTOR: f64 = 0.51;

/// The bound of a value that is printed with `decimals` decimals: `0.51 * 10^-decimals`.
/// The decimals of the formats are `VALUE_DECIMALS` and `SECOND_DECIMALS`.
///
/// The power of ten is made with `powi`: 10^3 and 10^7 are exact, so one division is the
/// only rounding and the bound has the same bits on every platform (`powf` may differ
/// between platforms).
pub fn print_bound(decimals: usize) -> f64 {
    PRINT_BOUND_FACTOR / 10f64.powi(decimals as i32)
}

// ---------------------------------------------------------------------------------
// The decoded log
// ---------------------------------------------------------------------------------

/// What the library decoders give for the log.
pub struct UbxLog {
    /// One epoch for each RAWX message that gives one, in log order.
    pub epochs: Vec<ObsEpoch>,
    /// The navigation events of the SFRBX messages, in log order.
    pub nav: Vec<NavEvent>,
    /// The number of the first events of `nav` that come from SFRBX frames before the
    /// first epoch. C decodes such a frame at once with the time of the decoder; in the
    /// conversion pass that is the start time of the stream, the time of the first message
    /// with time in the scan pass: without `-ts` the first epoch when no NAV-SOL, NAV-TIME
    /// or TRK message comes first. `decode_ubx_log` takes the time of the first epoch, or
    /// of a NAV-SOL or NAV-TIMEGPS frame before it. A system whose C path reads the time
    /// of the decoder (GLONASS, SBAS) needs a check that no event of it is among these.
    pub nav_before_first_epoch: usize,
}

impl UbxLog {
    /// The ephemerides of the satellites of one system, in log order.
    pub fn ephemerides_of(&self, system: System) -> Vec<&Ephemeris> {
        self.nav
            .iter()
            .filter_map(|event| match event {
                NavEvent::Ephemeris(eph) if eph.satellite.system() == system => Some(eph),
                _ => None,
            })
            .collect()
    }

    /// The SBAS messages of the log, in log order.
    pub fn sbas_messages(&self) -> Vec<&SbasMessage> {
        self.nav
            .iter()
            .filter_map(|event| match event {
                NavEvent::SbasMessage(message) => Some(message),
                _ => None,
            })
            .collect()
    }

    /// The GPS ephemerides of the log, in log order. Version 2.11 has no QZSS, so only GPS
    /// events pair with the records of the 2.11 navigation file (the k-th event with the
    /// k-th record).
    pub fn gps_ephemerides(&self) -> Vec<&Ephemeris> {
        self.ephemerides_of(System::Gps)
    }

    /// The GLONASS ephemerides of the log, in log order. Run 1 of the local data set writes
    /// them to a file of their own, in the order of the events, and the k-th event pairs
    /// with the k-th record of that file.
    pub fn glonass_ephemerides(&self) -> Vec<&GlonassEphemeris> {
        self.nav
            .iter()
            .filter_map(|event| match event {
                NavEvent::GlonassEphemeris(eph) => Some(eph),
                _ => None,
            })
            .collect()
    }

    /// The Galileo ephemerides of the log, in log order. Run 2 of the local data set writes
    /// every new Galileo record to the one 3.04 navigation file, in the order of the events,
    /// and the k-th event pairs with the k-th `E` record of that file.
    pub fn galileo_ephemerides(&self) -> Vec<&Ephemeris> {
        self.ephemerides_of(System::Galileo)
    }

    /// The last Klobuchar event of the log: the 2.11 navigation file holds the last GPS
    /// ION.
    pub fn last_klobuchar(&self) -> Option<&Klobuchar> {
        self.nav.iter().rev().find_map(|event| match event {
            NavEvent::Klobuchar(klobuchar) => Some(klobuchar),
            _ => None,
        })
    }
}

/// Decodes a UBX log the way convbin reads it: one `FrameReader`, RAWX to one
/// `RawxDecoder`, SFRBX to one `SfrbxDecoder` with the last time: of the last epoch that
/// the RAWX decoder gave (also an epoch with no satellite), or of a NAV-SOL or NAV-TIMEGPS
/// frame with the flags of C. SFRBX frames before the first time are kept and decoded, in
/// their order, with that time. A frame that does not decode and a decoder error are
/// skipped, as C skips a message with a negative return. Other messages are skipped.
pub fn decode_ubx_log(bytes: &[u8]) -> UbxLog {
    decode_ubx_log_with_state(bytes).0
}

/// The bits of `flags` of NAV-SOL that give a time when both are set: 0x0C (RTKLIB-EX
/// value).
const NAV_SOL_TIME_MASK: u8 = 0x0C;

/// The bits of `valid` of NAV-TIMEGPS that give a time when both are set: 0x03 (RTKLIB-EX
/// value).
const NAV_TIMEGPS_TIME_MASK: u8 = 0x03;

/// The time of a NAV-SOL or NAV-TIMEGPS frame whose flags pass the test of C: the GPS
/// week and the time of week `itow * 1e-3 + ftow * 1e-9`. The decoders of the library are
/// not called for the time or the mask.
fn c_nav_time(frame: &Frame) -> Option<Time> {
    let (itow, ftow, week, flags, mask) = if let Some(Ok(message)) = frame.decode::<NavSol>() {
        (
            message.itow,
            message.ftow,
            message.week,
            message.flags,
            NAV_SOL_TIME_MASK,
        )
    } else if let Some(Ok(message)) = frame.decode::<NavTimeGps>() {
        (
            message.itow,
            message.ftow,
            message.week,
            message.valid,
            NAV_TIMEGPS_TIME_MASK,
        )
    } else {
        return None;
    };
    if flags & mask != mask {
        return None;
    }
    let tow = f64::from(itow) * 1e-3 + f64::from(ftow) * 1e-9;
    Time::from_gps_week(i32::from(week), tow).ok()
}

/// Decodes the SFRBX frames that waited for the first time, in order, with `time`.
fn decode_waiting(
    log: &mut UbxLog,
    waiting: &mut Vec<Sfrbx>,
    sfrbx_decoder: &mut SfrbxDecoder,
    time: Time,
) {
    for sfrbx in waiting.drain(..) {
        if let Ok(Some(event)) = sfrbx_decoder.decode(&sfrbx, time) {
            log.nav.push(event);
        }
    }
}

/// The same as `decode_ubx_log`, and the `SfrbxDecoder` at the end of the log, for the
/// values that the decoder keeps as C keeps them (the Galileo ionosphere).
pub fn decode_ubx_log_with_state(bytes: &[u8]) -> (UbxLog, SfrbxDecoder) {
    let mut reader = FrameReader::new();
    reader.push(bytes);
    let mut rawx_decoder = RawxDecoder::new();
    let mut sfrbx_decoder = SfrbxDecoder::new();
    let mut log = UbxLog {
        epochs: Vec::new(),
        nav: Vec::new(),
        nav_before_first_epoch: 0,
    };
    let mut last_time: Option<Time> = None;
    let mut waiting: Vec<Sfrbx> = Vec::new();
    while let Some(frame) = reader.next_frame() {
        if let Some(Ok(rawx)) = frame.decode::<Rawx>() {
            if let Some(epoch) = rawx_decoder.decode(&rawx) {
                if last_time.is_none() {
                    decode_waiting(&mut log, &mut waiting, &mut sfrbx_decoder, epoch.time);
                }
                if log.epochs.is_empty() {
                    log.nav_before_first_epoch = log.nav.len();
                }
                last_time = Some(epoch.time);
                log.epochs.push(epoch);
            }
        } else if let Some(Ok(sfrbx)) = frame.decode::<Sfrbx>() {
            match last_time {
                Some(time) => {
                    if let Ok(Some(event)) = sfrbx_decoder.decode(&sfrbx, time) {
                        log.nav.push(event);
                    }
                }
                None => waiting.push(sfrbx),
            }
        } else if let Some(time) = c_nav_time(&frame) {
            if last_time.is_none() {
                decode_waiting(&mut log, &mut waiting, &mut sfrbx_decoder, time);
            }
            last_time = Some(time);
        }
    }
    if log.epochs.is_empty() {
        log.nav_before_first_epoch = log.nav.len();
    }
    (log, sfrbx_decoder)
}

/// The GNSS id of Galileo: 2 (UBX interface description).
const GNSS_ID_GALILEO: u8 = 2;

/// The GNSS id of BeiDou: 3 (UBX interface description).
const GNSS_ID_BEIDOU: u8 = 3;

/// The signal id of Galileo E5a (F/NAV): 3 (UBX interface description).
const SIG_ID_GALILEO_E5A: u8 = 3;

/// The signal id of BeiDou B1C and B2a, which C does not decode: 6 and 8 (RTKLIB-EX value).
const SIG_ID_BEIDOU_B1C: u8 = 6;
const SIG_ID_BEIDOU_B2A: u8 = 8;

/// The BeiDou satellites with a PRN up to this value and from this value are GEO
/// satellites: a PRN of 5 or below, or of 59 or above. The D1 test of RTKLIB-EX is its
/// complement.
const BEIDOU_GEO_LAST_LOW_PRN: u8 = 5;
const BEIDOU_GEO_FIRST_HIGH_PRN: u8 = 59;

/// The least number of words that the BeiDou subframe decoder of RTKLIB-EX reads: a frame
/// of 10 words.
const BEIDOU_MIN_WORDS: usize = 10;

/// The subframe id and the page number of the BeiDou UTC page: the subframe id 5 and the
/// page number 102. The decoder of RTKLIB-EX packs each word as the 30 bits of a
/// subframe: the id is the 3 bits at bit 15 of the first word, so bits 14 to 12 of the
/// `u32`, and the page number is the 7 bits at bit 43, which is bit 13 of the second
/// word, so bits 16 to 10 of the `u32`.
const BEIDOU_UTC_SUBFRAME_ID: u32 = 5;
const BEIDOU_UTC_PAGE: u32 = 102;
const BEIDOU_ID_SHIFT: u32 = 12;
const BEIDOU_ID_MASK: u32 = 0x7;
const BEIDOU_PAGE_SHIFT: u32 = 10;
const BEIDOU_PAGE_MASK: u32 = 0x7F;

/// The class and the id of UBX-TRK-SFRBX: 0x030F.
const CLASS_TRK: u8 = 0x03;
const ID_TRK_SFRBX: u8 = 0x0F;

/// The frames of the log that the decoders of the library do not decode or treat differently
/// from C (the premises E0B and E0C of the local test `local_galileo_records`, B0B and B0C of
/// `local_beidou_records`, J0B of `local_qzss_records`).
pub struct SfrbxPremises {
    /// The UBX-RXM-SFRBX frames of Galileo with signal id 3 (F/NAV pages): C decodes them
    /// with its F/NAV decoder, the library gives `Ok(None)` (known difference KE2 of
    /// `rtklib2_formats::navmsg::galileo_inav`).
    pub fnav_pages: usize,
    /// The UBX-TRK-SFRBX frames: C decodes GPS, QZSS, Galileo, BeiDou, GLONASS and SBAS
    /// data from them, the library has no decoder for the message.
    pub trk_sfrbx_frames: usize,
    /// The UBX-RXM-SFRBX frames of a BeiDou GEO satellite with the subframe 5 and the page
    /// 102 (the UTC page), on a signal that C decodes (not signal id 6 and 8), with at
    /// least 10 words: C writes them 38 bytes after the end of its row of the satellite,
    /// into the row of the next satellite number, which the library does not (known
    /// difference KB3 of `rtklib2_formats::navmsg::beidou`).
    pub beidou_geo_utc_pages: usize,
}

/// Whether the frame is a BeiDou GEO UTC page of the premises.
fn is_beidou_geo_utc_page(sfrbx: &Sfrbx) -> bool {
    sfrbx.gnss_id == GNSS_ID_BEIDOU
        && (sfrbx.sv_id <= BEIDOU_GEO_LAST_LOW_PRN || sfrbx.sv_id >= BEIDOU_GEO_FIRST_HIGH_PRN)
        && sfrbx.sig_id != SIG_ID_BEIDOU_B1C
        && sfrbx.sig_id != SIG_ID_BEIDOU_B2A
        && sfrbx.words.len() >= BEIDOU_MIN_WORDS
        && (sfrbx.words[0] >> BEIDOU_ID_SHIFT) & BEIDOU_ID_MASK == BEIDOU_UTC_SUBFRAME_ID
        && (sfrbx.words[1] >> BEIDOU_PAGE_SHIFT) & BEIDOU_PAGE_MASK == BEIDOU_UTC_PAGE
}

/// Counts the frames of the premises in one pass of a `FrameReader` over the bytes of the
/// log.
pub fn sfrbx_premises(bytes: &[u8]) -> SfrbxPremises {
    let mut reader = FrameReader::new();
    reader.push(bytes);
    let mut premises = SfrbxPremises {
        fnav_pages: 0,
        trk_sfrbx_frames: 0,
        beidou_geo_utc_pages: 0,
    };
    while let Some(frame) = reader.next_frame() {
        if frame.class() == CLASS_TRK && frame.id() == ID_TRK_SFRBX {
            premises.trk_sfrbx_frames += 1;
        } else if let Some(Ok(sfrbx)) = frame.decode::<Sfrbx>() {
            if sfrbx.gnss_id == GNSS_ID_GALILEO && sfrbx.sig_id == SIG_ID_GALILEO_E5A {
                premises.fnav_pages += 1;
            }
            if is_beidou_geo_utc_page(&sfrbx) {
                premises.beidou_geo_utc_pages += 1;
            }
        }
    }
    premises
}

// ---------------------------------------------------------------------------------
// The slots of a satellite
// ---------------------------------------------------------------------------------

/// The C slot of a decoded signal: the UBX slot rule of RTKLIB-EX, with
/// `Code::frequency_index` as the frequency index of a code. `None` is C -1 (the signal
/// is dropped). Do not call or copy `sig_idx` of `rawx.rs`: this function is the oracle
/// of the test, so the two implementations of one rule are on purpose.
pub fn c_slot(system: System, code: Code) -> Option<usize> {
    match (system, code) {
        // GPS L2 CM.
        (System::Gps, Code::L2S) => Some(NFREQ),
        // Galileo E1 B and E5b I.
        (System::Galileo, Code::L1B) => Some(NFREQ),
        (System::Galileo, Code::L7I) => Some(NFREQ + 1),
        // QZSS L2 CM and L1 S.
        (System::Qzss, Code::L2S) => Some(NFREQ),
        (System::Qzss, Code::L1Z) => Some(NFREQ + 1),
        // Any other code: its frequency index when it is below `NFREQ`, else no slot.
        _ => code.frequency_index(system).filter(|index| *index < NFREQ),
    }
}

/// For each slot, the index of the signal that C keeps there. A later signal of the same
/// slot takes the slot (C writes the slot again for each measurement). The `bool` is true
/// when a slot got two signals (known difference K1 of the module documentation of
/// `rtklib2_formats::ubx::rawx`).
pub fn c_slots(system: System, signals: &[SignalObs]) -> ([Option<usize>; SLOTS], bool) {
    let mut slots = [None; SLOTS];
    let mut shared = false;
    for (index, signal) in signals.iter().enumerate() {
        let Some(slot) = c_slot(system, signal.code) else {
            continue;
        };
        if slots[slot].is_some() {
            shared = true;
        }
        slots[slot] = Some(index);
    }
    (slots, shared)
}

/// The slot that a header type takes: the version 2 rule of RTKLIB-EX (with the 2.12
/// rules), without the mask (convbin sets every mask to `1`, so the mask never skips).
/// `codes` is the code of each slot. The first slot in slot order that fits wins. Panics
/// for a version above 299: the version 3 rule is `rinex3_slot`.
pub fn rinex2_slot(
    version: u32,
    system: System,
    codes: &[Option<Code>; SLOTS],
    rinex_type: &str,
) -> Option<usize> {
    assert!(
        version <= VERSION_2_LAST,
        "obsindex: only the version 2 branch is ported"
    );
    // The second character of the type: the band digit or the letter of the 2.12 rules.
    let band = rinex_type.as_bytes().get(1).copied();
    for (index, slot) in codes.iter().enumerate() {
        let Some(code) = *slot else {
            continue; // An empty slot is skipped.
        };
        let hit = if rinex_type == "C1"
            && matches!(
                system,
                System::Gps | System::Glonass | System::Qzss | System::Sbas | System::BeiDou
            ) {
            // `C1` takes L1 C only.
            code == Code::L1C
        } else if rinex_type == "P1" {
            // `P1` takes L1 P, W, Y and N.
            matches!(code, Code::L1P | Code::L1W | Code::L1Y | Code::L1N)
        } else if rinex_type == "C2" && matches!(system, System::Gps | System::Qzss) {
            // `C2` of GPS and QZSS.
            matches!(code, Code::L2S | Code::L2L | Code::L2X)
        } else if rinex_type == "C2" && system == System::Glonass {
            // `C2` of GLONASS.
            code == Code::L2C
        } else if rinex_type == "P2" {
            // `P2` for every system.
            matches!(
                code,
                Code::L2P | Code::L2W | Code::L2Y | Code::L2N | Code::L2D
            )
        } else if version >= VERSION_2_12 && band == Some(b'A') {
            // L1 C/A.
            code == Code::L1C
        } else if version >= VERSION_2_12 && band == Some(b'B') {
            // L1C.
            matches!(code, Code::L1S | Code::L1L | Code::L1X)
        } else if version >= VERSION_2_12 && band == Some(b'C') {
            // L2C.
            matches!(code, Code::L2S | Code::L2L | Code::L2X)
        } else if version >= VERSION_2_12 && band == Some(b'D') && system == System::Glonass {
            // GLONASS L2 C/A.
            code == Code::L2C
        } else if band == Some(b'2') && system == System::BeiDou {
            // BeiDou B1.
            matches!(code, Code::L2I | Code::L2Q | Code::L2X)
        } else {
            // The band digit of the code.
            code.rinex().as_bytes().first().copied() == band
        };
        if hit {
            return Some(index);
        }
    }
    None
}

// ---------------------------------------------------------------------------------
// The epochs that convbin writes
// ---------------------------------------------------------------------------------

/// A satellite of a written epoch: the signal of each slot.
pub struct WrittenSat {
    pub satellite: Satellite,
    pub slots: [Option<SignalObs>; SLOTS],
}

/// An epoch that convbin writes.
pub struct WrittenEpoch {
    pub time: Time,
    pub satellites: Vec<WrittenSat>,
}

/// The code of each slot.
pub fn slot_codes(slots: &[Option<SignalObs>; SLOTS]) -> [Option<Code>; SLOTS] {
    slots.clone().map(|slot| slot.map(|signal| signal.code))
}

/// Whether the file of version 2.11 has the system: convbin keeps GPS, GLONASS, SBAS and
/// Galileo.
pub fn in_version_211(system: System) -> bool {
    matches!(
        system,
        System::Gps | System::Glonass | System::Sbas | System::Galileo
    )
}

/// The slots of a decoded satellite (`c_slots`), as a written satellite.
fn written_sat(satellite: Satellite, signals: &[SignalObs]) -> (WrittenSat, bool) {
    let (indexes, shared) = c_slots(satellite.system(), signals);
    let slots = indexes.map(|index| index.and_then(|i| signals.get(i)).cloned());
    (WrittenSat { satellite, slots }, shared)
}

/// The epochs that convbin writes into the 2.11 observation file, and the number of
/// satellites with two signals in one slot (K1), counted over every given epoch. For
/// each decoded epoch, in order:
///
/// 1. no satellite: skip; nothing changes;
/// 2. a time more than `TTOL` before the time of the last epoch that passed this step:
///    skip; else this time becomes the last;
/// 3. the slip carry, over all satellites and all slots: first each slot whose signal has
///    the slip bit sets a flag of (satellite, slot); then each slot whose signal has a
///    phase that is not 0.0, and that has a flag, gets the slip bit, and the flag is
///    cleared;
/// 4. the satellite filter, in the order of the epoch, while fewer than `MAXOBS` are
///    kept. The filter of this function (version 2.11): the system is in the file
///    (`in_version_211`) and at least one header type gives a slot (`rinex2_slot`). The
///    filter of `written_epochs_304` (version 3.04): the list of the system of the
///    satellite has a type that gives a slot (`rinex3_slot`). Steps 1 to 3 and 5 and the
///    `MAXOBS` stop are the same, in `written_epochs_where`;
/// 5. no satellite kept: the epoch is not written; the flags of step 3 stay.
///
/// The time screen of RTKLIB-EX is true without `-ts`, `-te` and `-ti`, and the run uses
/// none of them.
pub fn written_epochs(epochs: &[ObsEpoch], types: &[String]) -> (Vec<WrittenEpoch>, usize) {
    written_epochs_where(epochs, |sat| {
        let codes = slot_codes(&sat.slots);
        in_version_211(sat.satellite.system())
            && types.iter().any(|rinex_type| {
                rinex2_slot(RINEX_VERSION, sat.satellite.system(), &codes, rinex_type).is_some()
            })
    })
}

/// Steps 1 to 3 and 5 of the list above and the `MAXOBS` stop of step 4, with the filter
/// of step 4 given by `keeps`. The one owner of these steps (see `written_epochs`).
fn written_epochs_where(
    epochs: &[ObsEpoch],
    keeps: impl Fn(&WrittenSat) -> bool,
) -> (Vec<WrittenEpoch>, usize) {
    let mut written = Vec::new();
    let mut shared_count = 0;
    let mut last_time: Option<Time> = None;
    let mut slips: BTreeSet<(Satellite, usize)> = BTreeSet::new();
    for epoch in epochs {
        if epoch.satellites.is_empty() {
            continue; // step 1
        }
        let mut satellites: Vec<WrittenSat> = Vec::new();
        for sat in &epoch.satellites {
            let (written_sat, shared) = written_sat(sat.satellite, &sat.signals);
            if shared {
                shared_count += 1;
            }
            satellites.push(written_sat);
        }
        if let Some(last) = last_time
            && epoch.time - last < -TTOL
        {
            continue; // step 2
        }
        last_time = Some(epoch.time);
        // Step 3, the slip flags are saved.
        for sat in &satellites {
            for (slot, signal) in sat.slots.iter().enumerate() {
                if signal.as_ref().is_some_and(|s| s.lli & LLI_SLIP != 0) {
                    slips.insert((sat.satellite, slot));
                }
            }
        }
        // Step 3, the saved slip flags are restored.
        for sat in &mut satellites {
            for (slot, signal) in sat.slots.iter_mut().enumerate() {
                let Some(signal) = signal else { continue };
                if signal.phase.is_some_and(|phase| phase != 0.0)
                    && slips.remove(&(sat.satellite, slot))
                {
                    signal.lli |= LLI_SLIP;
                }
            }
        }
        // Step 4.
        let mut kept: Vec<WrittenSat> = Vec::new();
        for sat in satellites {
            if kept.len() >= MAXOBS {
                break;
            }
            if keeps(&sat) {
                kept.push(sat);
            }
        }
        // Step 5.
        if !kept.is_empty() {
            written.push(WrittenEpoch {
                time: epoch.time,
                satellites: kept,
            });
        }
    }
    (written, shared_count)
}

// ---------------------------------------------------------------------------------
// The parser of the RINEX 2.11 observation file
// ---------------------------------------------------------------------------------

/// First column (counted from 0) of the label of a header line: column 61 (text in 60
/// columns, label in 20; RTKLIB-EX value).
pub const LABEL_AT: usize = 60;
/// Width of the count of the type list: 6 columns (RTKLIB-EX value).
const TYPES_COUNT_WIDTH: usize = 6;
/// Width of a type of the list: 6 columns (RTKLIB-EX value).
const TYPE_WIDTH: usize = 6;

/// Columns 1 to 60 of the first header line with the label `label` (columns 61 to 80,
/// trailing blanks ignored). `None` when no line has the label.
pub fn header_value<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    text.lines()
        .find(|line| line.get(LABEL_AT..).is_some_and(|l| l.trim_end() == label))
        .map(|line| &line[..LABEL_AT])
}

/// Width of an observation field: 14 value columns, the LLI and the deviation digit
/// (RTKLIB-EX value).
const FIELD_WIDTH: usize = 16;
/// Width of the value of a field: 14 columns.
const VALUE_WIDTH: usize = 14;
/// Fields on a data line: a new line starts before the types 1, 6, 11 and so on (RTKLIB-EX
/// value).
const FIELDS_PER_LINE: usize = 5;
/// Satellite codes on an epoch line: a new line after 12 codes (RTKLIB-EX value).
const CODES_PER_LINE: usize = 12;
/// Width of a satellite code: 3 columns.
const CODE_WIDTH: usize = 3;
/// Column (counted from 0) of the first satellite code, and the number of blanks that
/// start a continuation line: 32.
const CODES_AT: usize = 32;
/// Columns (counted from 0) that are blank in the epoch line (RTKLIB-EX value): the first
/// column, the 5 blanks between the date and time fields, and the 2 blanks after the
/// second.
const EPOCH_BLANK_AT: [usize; 8] = [0, 3, 6, 9, 12, 15, 26, 27];
/// Start column (counted from 0) of the fields year, month, day, hour and minute of the
/// epoch line, and their width (2 digits).
const EPOCH_PAIR_AT: [usize; 5] = [1, 4, 7, 10, 13];
const EPOCH_PAIR_WIDTH: usize = 2;
/// The columns (counted from 0) of the second (10 columns, 7 decimals), and of the event
/// flag.
const SECOND_AT: usize = 16;
const SECOND_END: usize = 26;
const FLAG_AT: usize = 28;
/// Decimals of the value of a field: 3.
pub const VALUE_DECIMALS: usize = 3;
/// Decimals of the second of the epoch: 7.
pub const SECOND_DECIMALS: usize = 7;
/// The first year that is 19yy, as RTKLIB-EX reads a 2-digit year: a year below 80 is
/// 20yy.
const YEAR_FIRST_1900S: f64 = 80.0;
/// Added to a 2-digit year below `YEAR_FIRST_1900S`.
const YEAR_2000: f64 = 2000.0;
/// Added to a 2-digit year from `YEAR_FIRST_1900S`.
const YEAR_1900: f64 = 1900.0;
/// The modulus of the 2-digit year of the printed time: 100.
const YEAR_MODULUS: i32 = 100;

/// The year of a 2-digit year as RTKLIB-EX reads it: below 80 it is 20yy, else 19yy. The
/// one owner of this rule.
fn year_of_two_digits(two_digits: f64) -> f64 {
    two_digits
        + if two_digits < YEAR_FIRST_1900S {
            YEAR_2000
        } else {
            YEAR_1900
        }
}

/// The text of one field of a data line.
pub struct FieldText {
    /// The value (3 decimals), `None` for 14 blanks.
    pub value: Option<f64>,
    /// The LLI digit, `None` for a blank.
    pub lli: Option<u8>,
    /// Whether the deviation column is blank.
    pub deviation_blank: bool,
}

/// One epoch of the file.
pub struct EpochText {
    /// Year, month, day, hour, minute, second (the year has 4 digits).
    pub calendar: [f64; 6],
    /// The satellites of the epoch line, in order.
    pub satellites: Vec<Satellite>,
    /// The fields of each satellite, one for each header type, in order.
    pub fields: Vec<Vec<FieldText>>,
}

/// The parsed file.
pub struct ObsText {
    /// The types of the header line `# / TYPES OF OBSERV`, in order.
    pub types: Vec<String>,
    pub epochs: Vec<EpochText>,
    /// The time mark records (rule V8, or W8 for 3.04): for each, in the order of the
    /// file, the number of epochs before it. They are checked and skipped; they are no
    /// epoch.
    pub marks: Vec<usize>,
}

/// An error text: the rule id, the line number, a fixed reason.
fn fail(rule: &str, line: usize, reason: &str) -> String {
    format!("{rule} line {line}: {reason}")
}

/// Whether the field is 1 or more ASCII digits and nothing else.
fn is_digits(field: &str) -> bool {
    !field.is_empty() && field.bytes().all(|b| b.is_ascii_digit())
}

/// A field of 1 or more ASCII digits and nothing else, as a number.
fn digits(field: &str) -> Option<usize> {
    if !is_digits(field) {
        return None;
    }
    field.parse().ok()
}

/// A count that C wrote as a number of a fixed width: leading blanks, then digits.
fn padded_count(field: &str) -> Option<usize> {
    digits(field.trim_start_matches(' '))
}

/// Rule V1: bytes and line ends. Returns the lines without their LF and without one CR
/// before the LF.
fn split_lines(text: &str) -> Result<Vec<&str>, String> {
    let bytes = text.as_bytes();
    let mut line = 1;
    for (index, byte) in bytes.iter().enumerate() {
        match byte {
            b'\n' => line += 1,
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => {}
            b' '..=b'~' => {}
            _ => return Err(fail("V1", line, "byte outside 0x20 to 0x7E, LF and CR LF")),
        }
    }
    if !text.ends_with('\n') {
        return Err(fail("V1", line, "the text does not end with LF"));
    }
    let mut lines: Vec<&str> = text.split('\n').collect();
    // The text ends with LF, so the last piece is empty and is no line.
    lines.pop();
    Ok(lines
        .into_iter()
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect())
}

/// Reads the types of the header lines `# / TYPES OF OBSERV` and finds `END OF HEADER`
/// (rules V2 and V3). Returns the types and the index of the first line after the
/// header.
fn parse_header(lines: &[&str]) -> Result<(Vec<String>, usize), String> {
    let mut wanted: Option<usize> = None;
    let mut types: Vec<String> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let number = index + 1;
        let label = line.get(LABEL_AT..).unwrap_or("");
        if label.starts_with("END OF HEADER") {
            let Some(count) = wanted else {
                return Err(fail(
                    "V2",
                    number,
                    "no type list before the end of the header",
                ));
            };
            if count == 0 || types.len() != count {
                return Err(fail(
                    "V2",
                    number,
                    "the type count is 0 or not the listed number",
                ));
            }
            return Ok((types, index + 1));
        }
        if !label.starts_with("# / TYPES OF OBSERV") {
            continue;
        }
        let body = &line[..line.len().min(LABEL_AT)];
        let (count_field, listed) = body.split_at(body.len().min(TYPES_COUNT_WIDTH));
        match wanted {
            None => match padded_count(count_field) {
                Some(count) => wanted = Some(count),
                None => return Err(fail("V2", number, "the type count is not a number")),
            },
            Some(_) => {
                if !count_field.bytes().all(|b| b == b' ') {
                    return Err(fail("V2", number, "a continuation line has a count"));
                }
            }
        }
        for chunk in listed.as_bytes().chunks(TYPE_WIDTH) {
            let name = std::str::from_utf8(chunk).unwrap_or_default().trim();
            if name.is_empty() {
                break;
            }
            if name.contains(' ') {
                return Err(fail("V2", number, "a type has a blank inside"));
            }
            types.push(name.to_string());
        }
        if wanted.is_some_and(|count| types.len() > count) {
            return Err(fail("V2", number, "more types than the count"));
        }
    }
    Err(fail("V3", lines.len(), "no END OF HEADER"))
}

/// The second of an epoch line: `dd.ddddddd` (10 columns, 7 decimals).
fn second_field(field: &str) -> Option<f64> {
    let (whole, fraction) = field.split_once('.')?;
    if whole.len() != 2 || fraction.len() != SECOND_DECIMALS {
        return None;
    }
    digits(whole)?;
    digits(fraction)?;
    field.parse().ok()
}

/// Whether the month, day, hour, minute and second make a calendar time (the rule V4
/// and the rule W4). The one owner of the ranges.
fn is_calendar_time(month: f64, day: f64, hour: f64, minute: f64, second: f64) -> bool {
    (1.0..=12.0).contains(&month)
        && (1.0..=31.0).contains(&day)
        && hour < 24.0
        && minute < 60.0
        && second < 60.0
}

/// The label of the comment line of a time mark that is not valid (RTKLIB-EX value).
const MARK_COMMENT_LABEL: &str = "COMMENT";
/// The text of that comment line (RTKLIB-EX value).
const MARK_COMMENT_TEXT: &str = " Time mark is not valid";
/// The event flag of a time mark record (event flag 5; RTKLIB-EX value).
const MARK_FLAG: u8 = b'5';
/// The most that a second of a time mark line may print: the conversion of the time to a
/// calendar has no carry, so the second can be 60.0000000.
const MARK_SECOND_MAX: f64 = 60.0;
/// Decimals of the second of a time mark line: 7 (11 columns).
const MARK_SECOND_DECIMALS: usize = 7;

/// The comment line of a time mark that is not valid, 80 columns: the text in 60 columns
/// and the label in 20. The one owner of its text in this module.
fn mark_comment_line() -> String {
    format!("{MARK_COMMENT_TEXT:<60.60}{MARK_COMMENT_LABEL:<20}")
}

/// The second of a time mark line: blanks, then 1 or 2 digits, a point and 7 digits (11
/// columns). The field is blank padded: a whole part of 2 digits does not start with 0.
fn mark_second(field: &str) -> Option<f64> {
    let (whole, fraction) = field.trim_start_matches(' ').split_once('.')?;
    if !(1..=2).contains(&whole.len())
        || whole.len() == 2 && whole.starts_with('0')
        || fraction.len() != MARK_SECOND_DECIMALS
    {
        return None;
    }
    digits(whole)?;
    digits(fraction)?;
    field.trim().parse().ok()
}

/// Whether the fields of a time mark line make a calendar time: the second may be 60
/// (`MARK_SECOND_MAX`), the other fields as `is_calendar_time`.
fn is_mark_time(month: f64, day: f64, hour: f64, minute: f64, second: f64) -> bool {
    is_calendar_time(month, day, hour, minute, 0.0) && (0.0..=MARK_SECOND_MAX).contains(&second)
}

/// The count of a time mark line: 0 for a valid time, 1 for a time that is not valid.
fn mark_count(field: &str) -> Option<usize> {
    padded_count(field).filter(|count| *count <= 1)
}

/// The values of an epoch line before the satellite codes.
struct EpochHead {
    calendar: [f64; 6],
    count: usize,
}

/// Rules V4 and V5: the epoch line (template (a) of section 10 of
/// `testdata/reference/commands.txt`) up to the count of satellites.
fn parse_epoch_head(line: &str, number: usize) -> Result<EpochHead, String> {
    let bytes = line.as_bytes();
    if bytes.len() < CODES_AT {
        return Err(fail("V4", number, "the epoch line is short"));
    }
    if EPOCH_BLANK_AT.iter().any(|&at| bytes[at] != b' ') {
        return Err(fail("V4", number, "a separator column is not blank"));
    }
    // Two digits each: year, month, day, hour, minute.
    let mut values = [0.0; 6];
    for (value, start) in values.iter_mut().zip(EPOCH_PAIR_AT) {
        let Some(parsed) = digits(&line[start..start + EPOCH_PAIR_WIDTH]) else {
            return Err(fail("V4", number, "a date or time field is not 2 digits"));
        };
        *value = parsed as f64;
    }
    let Some(second) = second_field(&line[SECOND_AT..SECOND_END]) else {
        return Err(fail("V4", number, "the second is not dd.ddddddd"));
    };
    values[5] = second;
    let [year, month, day, hour, minute, _] = values;
    if !is_calendar_time(month, day, hour, minute, second) {
        return Err(fail("V4", number, "the time is not a calendar time"));
    }
    values[0] = year_of_two_digits(year);
    // The event flag: the constant 0.
    if bytes[FLAG_AT] != b'0' {
        return Err(fail("V5", number, "the event flag is not 0"));
    }
    let Some(count) = padded_count(&line[FLAG_AT + 1..CODES_AT]) else {
        return Err(fail("V4", number, "the satellite count is not a number"));
    };
    Ok(EpochHead {
        calendar: values,
        count,
    })
}

/// The width of a time mark line of 2.11: 32 columns.
const MARK_211_WIDTH: usize = 32;
/// The width of that line with the comment line joined to it.
const MARK_211_JOINED_WIDTH: usize = MARK_211_WIDTH + 80;
/// The blank columns of the time mark line of 2.11: the first, the 4 blanks between the
/// date and time fields and the 2 blanks after the second.
const MARK_211_BLANK_AT: [usize; 7] = [0, 3, 6, 9, 12, 26, 27];
/// The columns (counted from 0) of the second and of the count of that line.
const MARK_211_SECOND: std::ops::Range<usize> = 15..26;
const MARK_211_COUNT: std::ops::Range<usize> = 29..32;

/// Rule V8: a time mark record of 2.11 at `index`: the mark line of 32 columns, or of 112
/// with the comment line joined (a count of 1 after the records of an epoch, then an
/// empty line follows), and the comment line of a count of 1. Returns the index of the
/// next line.
fn parse_time_mark_211(lines: &[&str], index: usize) -> Result<usize, String> {
    let number = index + 1;
    let line = lines[index];
    let bytes = line.as_bytes();
    let joined = bytes.len() == MARK_211_JOINED_WIDTH;
    if bytes.len() != MARK_211_WIDTH && !joined {
        return Err(fail(
            "V8",
            number,
            "the time mark line is not 32 or 112 columns",
        ));
    }
    if MARK_211_BLANK_AT.iter().any(|&at| bytes[at] != b' ') {
        return Err(fail("V8", number, "a separator column is not blank"));
    }
    let mut values = [0.0; 5];
    for (value, start) in values.iter_mut().zip(EPOCH_PAIR_AT) {
        let Some(parsed) = digits(&line[start..start + EPOCH_PAIR_WIDTH]) else {
            return Err(fail("V8", number, "a date or time field is not 2 digits"));
        };
        *value = parsed as f64;
    }
    let Some(second) = mark_second(&line[MARK_211_SECOND]) else {
        return Err(fail(
            "V8",
            number,
            "the second is not d.ddddddd or dd.ddddddd",
        ));
    };
    let [_, month, day, hour, minute] = values;
    if !is_mark_time(month, day, hour, minute, second) {
        return Err(fail("V8", number, "the time is not a calendar time"));
    }
    let Some(count) = mark_count(&line[MARK_211_COUNT]) else {
        return Err(fail("V8", number, "the count is not 0 or 1"));
    };
    match (count, joined) {
        (0, false) => Ok(index + 1),
        (1, false) if lines.get(index + 1).copied() == Some(mark_comment_line().as_str()) => {
            Ok(index + 2)
        }
        (1, false) => Err(fail(
            "V8",
            number,
            "the comment line of the mark is missing",
        )),
        (1, true) if line[MARK_211_WIDTH..] == mark_comment_line() => {
            if lines.get(index + 1).is_some_and(|next| next.is_empty()) {
                Ok(index + 2)
            } else {
                Err(fail(
                    "V8",
                    number,
                    "the empty line after the joined comment is missing",
                ))
            }
        }
        _ => Err(fail(
            "V8",
            number,
            "the comment of the mark does not fit its count",
        )),
    }
}

/// Rule V6: the satellite codes of an epoch: the codes of the first line (after `head`)
/// and of the continuation lines. Returns the satellites and the index of the next line.
fn parse_epoch_codes(
    lines: &[&str],
    first: usize,
    count: usize,
) -> Result<(Vec<Satellite>, usize), String> {
    if count == 0 {
        return Err(fail("V6", first + 1, "the satellite count is 0"));
    }
    let mut satellites = Vec::with_capacity(count);
    let mut index = first;
    while satellites.len() < count {
        let number = index + 1;
        let Some(line) = lines.get(index) else {
            return Err(fail(
                "V6",
                number,
                "the file ends inside the satellite codes",
            ));
        };
        if line.len() < CODES_AT {
            return Err(fail("V6", number, "a code line is short"));
        }
        if index > first && !line[..CODES_AT].bytes().all(|b| b == b' ') {
            return Err(fail(
                "V6",
                number,
                "a continuation line does not start with blanks",
            ));
        }
        let on_line = (count - satellites.len()).min(CODES_PER_LINE);
        let codes = &line[CODES_AT..];
        if codes.len() != on_line * CODE_WIDTH {
            return Err(fail(
                "V6",
                number,
                "a code line has another number of codes",
            ));
        }
        for chunk in codes.as_bytes().chunks(CODE_WIDTH) {
            let code = std::str::from_utf8(chunk).unwrap_or_default();
            let Some(satellite) = satellite_code(code) else {
                return Err(fail("V6", number, "a satellite code is not a satellite"));
            };
            satellites.push(satellite);
        }
        index += 1;
    }
    Ok((satellites, index))
}

/// The satellite of a code of 3 columns: a system letter and 2 digits. `FromStr` alone
/// also takes forms that C never writes.
fn satellite_code(code: &str) -> Option<Satellite> {
    let letter = code.chars().next()?;
    System::from_letter(letter)?;
    digits(code.get(1..)?)?;
    Satellite::from_str(code).ok()
}

/// Rule V7: one field of 16 columns (template (b)).
fn parse_field(chunk: &str) -> Option<FieldText> {
    let (value_part, rest) = chunk.split_at(VALUE_WIDTH);
    let value = if value_part.bytes().all(|b| b == b' ') {
        None
    } else {
        // A value of 14 columns: optional `-`, digits, `.`, exactly 3 decimals, right aligned.
        let text = value_part.trim_start_matches(' ');
        let unsigned = text.strip_prefix('-').unwrap_or(text);
        let (whole, fraction) = unsigned.split_once('.')?;
        digits(whole)?;
        digits(fraction)?;
        if fraction.len() != VALUE_DECIMALS {
            return None;
        }
        Some(text.parse::<f64>().ok()?)
    };
    let mut rest = rest.bytes();
    let lli = match rest.next()? {
        b' ' => None,
        digit @ b'1'..=b'7' => Some(digit - b'0'),
        _ => return None,
    };
    let deviation_blank = match rest.next()? {
        b' ' => true,
        b'1'..=b'9' => false,
        _ => return None,
    };
    Some(FieldText {
        value,
        lli,
        deviation_blank,
    })
}

/// Rule V7: the data lines of one satellite. Returns the fields and the index of the next
/// line.
fn parse_satellite_data(
    lines: &[&str],
    first: usize,
    types: usize,
) -> Result<(Vec<FieldText>, usize), String> {
    let mut fields = Vec::with_capacity(types);
    let mut index = first;
    while fields.len() < types {
        let number = index + 1;
        let Some(line) = lines.get(index) else {
            return Err(fail("V7", number, "the file ends inside the data lines"));
        };
        let on_line = (types - fields.len()).min(FIELDS_PER_LINE);
        if line.len() > on_line * FIELD_WIDTH {
            return Err(fail("V7", number, "a data line is too long"));
        }
        // A short line gives blank fields.
        let padded = format!("{line:<width$}", width = on_line * FIELD_WIDTH);
        for chunk in 0..on_line {
            let text = &padded[chunk * FIELD_WIDTH..(chunk + 1) * FIELD_WIDTH];
            let Some(field) = parse_field(text) else {
                return Err(fail(
                    "V7",
                    number,
                    "a field is not a value, an LLI and a deviation",
                ));
            };
            fields.push(field);
        }
        index += 1;
    }
    Ok((fields, index))
}

/// Parses a RINEX 2.11 observation file as convbin writes it (templates (a) and (b) of
/// section 10 of `testdata/reference/commands.txt`).
///
/// * V1 bytes and line ends; V2 the type list; V3 the end of the header;
/// * V4 the epoch line; V5 the event flag; V6 the satellite codes; V7 the data lines;
///   V8 a time mark record.
///
/// The error text starts with the rule id and names the line number.
pub fn parse_obs_211(text: &str) -> Result<ObsText, String> {
    let lines = split_lines(text)?;
    let (types, mut index) = parse_header(&lines)?;
    let mut epochs = Vec::new();
    let mut marks = Vec::new();
    while index < lines.len() {
        if lines[index].as_bytes().get(FLAG_AT) == Some(&MARK_FLAG) {
            index = parse_time_mark_211(&lines, index)?;
            marks.push(epochs.len());
            continue;
        }
        let head = parse_epoch_head(lines[index], index + 1)?;
        let (satellites, next) = parse_epoch_codes(&lines, index, head.count)?;
        index = next;
        let mut fields = Vec::with_capacity(satellites.len());
        for _ in &satellites {
            let (satellite_fields, next) = parse_satellite_data(&lines, index, types.len())?;
            fields.push(satellite_fields);
            index = next;
        }
        epochs.push(EpochText {
            calendar: head.calendar,
            satellites,
            fields,
        });
    }
    Ok(ObsText {
        types,
        epochs,
        marks,
    })
}

// ---------------------------------------------------------------------------------
// The GPS navigation file of version 2.11
// ---------------------------------------------------------------------------------

/// The letter before the exponent of a navigation value (RTKLIB-EX value).
const NAV_EXPONENT_LETTER: char = 'D';
/// Digits of the exponent of a navigation value: a sign and 2 digits.
const NAV_EXPONENT_DIGITS: usize = 2;
/// Significant digits of an ephemeris value: 12 (RTKLIB-EX value).
pub const NAV_DIGITS: i32 = 12;
/// Significant digits of an ION value: 4 (RTKLIB-EX value).
pub const ION_DIGITS: i32 = 4;
/// Decimals of the second of `toc` on line 1 of a record: 1 (RTKLIB-EX value).
pub const TOC_DECIMALS: usize = 1;
/// A value below this absolute value is printed as 0 (RTKLIB-EX value).
const NAV_ZERO_BELOW: f64 = 1e-99;
/// Seconds of a week: 604800.0.
pub const WEEK_SECONDS: f64 = 604_800.0;
/// Lines of a GPS record of version 2.11 (RTKLIB-EX value).
const NAV_RECORD_LINES: usize = 8;
/// Values on each line of such a record: 3 on line 1, 4 on lines 2 to 7, 2 on line 8.
const NAV_VALUES_PER_LINE: [usize; NAV_RECORD_LINES] = [3, 4, 4, 4, 4, 4, 4, 2];
/// Values of one record: the sum of `NAV_VALUES_PER_LINE`.
pub const NAV_RECORD_VALUES: usize = 29;
const _: () = {
    let mut sum = 0;
    let mut line = 0;
    while line < NAV_RECORD_LINES {
        sum += NAV_VALUES_PER_LINE[line];
        line += 1;
    }
    assert!(sum == NAV_RECORD_VALUES);
};
/// Values on an ION line of the 2.11 and 3.04 headers: 4.
pub const ION_VALUES_PER_LINE: usize = 4;
/// Blanks between the last ION value and the label: 10 (RTKLIB-EX value).
const ION_LABEL_GAP: usize = 10;
/// The label of the alpha line and of the beta line (RTKLIB-EX value).
pub const ION_ALPHA_LABEL: &str = "ION ALPHA";
pub const ION_BETA_LABEL: &str = "ION BETA";
/// Column (counted from 0) where the PRN field ends: 2 digits.
const NAV_PRN_END: usize = 2;
/// Columns (counted from 0) of the time of clock on line 1: columns 4 to 22
/// (template (f) of section 10 of `testdata/reference/commands.txt`).
const NAV_TOC_AT: usize = 3;
const NAV_TOC_END: usize = 22;
/// Fields of the time of clock: year, month, day, hour, minute, second.
const NAV_TOC_FIELDS: usize = 6;
/// Blank columns that start lines 2 to 8: 3 blanks.
const NAV_LINE_INDENT: usize = 3;
/// The highest PRN that the 2 columns of the PRN field can hold.
const NAV_PRN_MAX: usize = 99;

/// A value of the navigation file as the text gives it: `value` is the number that C
/// reads, `exponent` is the printed exponent `E` (the value is `0.ddd * 10^E`).
#[derive(Clone, Copy)]
pub struct NavValue {
    pub value: f64,
    pub exponent: i32,
}

/// Reads one value token `[-].<digits>D<sign><2 digits>`: the letter `D` is read as `E`
/// and the text is converted to `f64`, as C does (`D` or `d` becomes `E`, then the text
/// is converted to a number). Gives `None` for any other form.
pub fn parse_nav_value(token: &str) -> Option<NavValue> {
    let negative = token.starts_with('-');
    let unsigned = token.strip_prefix('-').unwrap_or(token);
    let (mantissa, exponent) = unsigned
        .strip_prefix('.')?
        .split_once(NAV_EXPONENT_LETTER)?;
    let sign = exponent.chars().next()?;
    let exponent_digits = exponent.get(1..)?;
    if !is_digits(mantissa)
        || !matches!(sign, '+' | '-')
        || exponent_digits.len() != NAV_EXPONENT_DIGITS
        || !is_digits(exponent_digits)
    {
        return None;
    }
    let power: i32 = exponent_digits.parse().ok()?;
    let text = format!("{}.{mantissa}E{exponent}", if negative { "-" } else { "" });
    Some(NavValue {
        value: text.parse().ok()?,
        exponent: if sign == '-' { -power } else { power },
    })
}

/// The text of `value` with `n` significant digits, as RTKLIB-EX prints it. `e` is 0 when
/// `|value| < 1e-99`, else `floor(log10(|value|)+1)`. The digits are `|value| / 10^(e-n)`
/// with 0 decimals and at least `n` digits; when they round up to 10^n the text has `n+1`
/// digits. The text is a blank, the sign (`-` or a blank), `.`, the digits, `D` and `e`
/// with a sign and 2 digits. `powf` gives the power as RTKLIB-EX computes it, and `{:.0}`
/// rounds an exact half to even as the print of RTKLIB-EX does; no test uses such a tie.
pub fn c_nav_text(value: f64, n: i32) -> String {
    let magnitude = value.abs();
    let e = if magnitude < NAV_ZERO_BELOW {
        0.0
    } else {
        (magnitude.log10() + 1.0).floor()
    };
    let digits = magnitude / 10f64.powf(e - f64::from(n));
    let sign = if value < 0.0 { '-' } else { ' ' };
    let width = usize::try_from(n).unwrap_or_default();
    format!(" {sign}.{digits:0width$.0}{NAV_EXPONENT_LETTER}{e:+03.0}")
}

/// The transmission time of a GPS record as RTKLIB-EX prints it: the time of week of
/// `ttr` plus (the week of `ttr` minus `week`) times 604800.
pub fn ttr_value(ttr: Time, week: i32) -> f64 {
    let (ttr_week, tow) = ttr.to_gps_week();
    tow + f64::from(ttr_week - week) * WEEK_SECONDS
}

/// The weeks from the GPS origin (1980-01-06) to the BeiDou origin (2006-01-01): 9492
/// days of 7 per week. Both origins are a Sunday 00:00, so the time of week is the same
/// in both counts.
const BDT_ORIGIN_GPS_WEEK: i32 = 1356;

/// BDT is this many seconds behind GPS time (RTKLIB-EX value).
const BDT_BEHIND_GPS_S: f64 = 14.0;

/// The transmission time of a BeiDou record as RTKLIB-EX prints it: of `ttr` in BDT take
/// the BDT week and the time of week; the value is the time of week plus (that week minus
/// `week`) times 604800, the formula of `ttr_value` (one formula in RTKLIB-EX). The BDT
/// week is the GPS week of the BDT time minus the 1356 weeks between the origins, and the
/// time of week is the same in both counts, so the BDT week of the record is shifted by
/// 1356 weeks.
pub fn bdt_ttr_value(ttr: Time, week: i32) -> f64 {
    ttr_value(ttr - BDT_BEHIND_GPS_S, week + BDT_ORIGIN_GPS_WEEK)
}

/// The `fit` of a QZSS record as RTKLIB-EX prints it in a 3.04 file: 1 when `fit` is
/// above 2, else 0.
pub fn qzss_fit_value(fit: f64) -> f64 {
    if fit > QZSS_FIT_PRINT_ABOVE_H {
        1.0
    } else {
        0.0
    }
}

/// The `fit` above which the file prints 1 for QZSS (RTKLIB-EX value).
const QZSS_FIT_PRINT_ABOVE_H: f64 = 2.0;

/// The last SISA index of each range of `sisa_value`, and the value of the first index of
/// the range and the step of the range (m): 0 to 49 in steps of 0.01 m, 50 to 74 from
/// 0.5 m in steps of 0.02 m, 75 to 99 from 1 m in steps of 0.04 m, 100 to 125 from 2 m in
/// steps of 0.16 m; the rest (126 to 254 spare, 255 no prediction) is -1.0 (RTKLIB-EX
/// values).
const SISA_LAST: [u8; 4] = [49, 74, 99, 125];
const SISA_FIRST_INDEX: [f64; 4] = [0.0, 50.0, 75.0, 100.0];
const SISA_FIRST_VALUE: [f64; 4] = [0.0, 0.5, 1.0, 2.0];
const SISA_STEP: [f64; 4] = [0.01, 0.02, 0.04, 0.16];
/// The value of an index that has no SISA value: `-1.0` (RTKLIB-EX value).
const SISA_UNKNOWN: f64 = -1.0;

/// The SISA value of a record as the 3.04 file prints it, from the SISA index. It does not
/// call the library (the local check compares the library with C), and it holds the same
/// expression as C in each range, so the doubles are equal.
pub fn sisa_value(sisa: u8) -> f64 {
    for range in 0..SISA_LAST.len() {
        if sisa <= SISA_LAST[range] {
            let index = f64::from(sisa);
            return if range == 0 {
                index * SISA_STEP[range]
            } else {
                SISA_FIRST_VALUE[range] + (index - SISA_FIRST_INDEX[range]) * SISA_STEP[range]
            };
        }
    }
    SISA_UNKNOWN
}

/// Whether the decoded value `x` meets the number rule for a printed value `p` with
/// `digits` significant digits: `|x - p| <= 0.51 * 10^(E-digits)`, where `E` is the
/// printed exponent (the last printed digit has the size `10^(E-digits)`).
///
/// A printed zero is the exception. C prints zero digits only when the value is below
/// 1e-99 in size; for any larger value the first digit is not 0. A printed zero has the
/// exponent 0, so the bound above would be 0.51e-12 (or 0.51e-4 for an ION value), wider
/// than the whole range of `af2` or of an ION alpha value, and every small value would
/// pass. So for a printed zero the decoded value must be below 1e-99 in size.
pub fn nav_value_matches(x: f64, p: &NavValue, digits: i32) -> bool {
    if p.value == 0.0 {
        return x.abs() < NAV_ZERO_BELOW;
    }
    (x - p.value).abs() <= PRINT_BOUND_FACTOR * 10f64.powi(p.exponent - digits)
}

/// Whether the run is a release build on the host of the stored output: the written text
/// must equal the C text byte for byte. Off that host or in a debug build the exception
/// for the last bits of the math library holds: values within one print step.
pub const EXACT: bool = STORED_OUTPUT_HOST && !cfg!(debug_assertions);

/// Text of a line with each navigation value replaced by `N`, and the values. Split at
/// single blanks, so the layout stays.
pub fn skeleton(line: &str) -> (String, Vec<NavValue>) {
    let mut values = Vec::new();
    let tokens: Vec<&str> = line
        .split(' ')
        .map(|token| match parse_nav_value(token) {
            Some(value) => {
                values.push(value);
                "N"
            }
            None => token,
        })
        .collect();
    (tokens.join(" "), values)
}

/// Whether the written line matches the C line: equal text in `EXACT` mode, else equal
/// layout and values within one print step of `digits` significant digits.
pub fn line_matches(written: &str, c_line: &str, digits: i32) -> bool {
    if EXACT {
        return written == c_line;
    }
    let (written_skeleton, written_values) = skeleton(written);
    let (c_skeleton, c_values) = skeleton(c_line);
    written_skeleton == c_skeleton
        && written_values.len() == c_values.len()
        && written_values
            .iter()
            .zip(&c_values)
            .all(|(w, p)| nav_value_matches(w.value, p, digits))
}

/// Digits of the numbers of a header line: ION lines have 4.
pub fn header_digits(line: &str) -> i32 {
    if line.contains(ION_LABEL) || line.contains(ION_ALPHA_LABEL) || line.contains(ION_BETA_LABEL) {
        ION_DIGITS
    } else {
        NAV_DIGITS
    }
}

/// Checks the 29 values of a GPS or QZSS record against the ephemeris (template (f) of
/// version 2 and template (h) of QZSS in version 3 have the same order): each value within
/// half a print step (`nav_value_matches`), the URA as an index (C prints the URA value
/// and reads it back as an index). `fit` is the value that the file holds for the fit
/// interval (GPS: `eph.fit`; QZSS: `qzss_fit_value(eph.fit)`). `tag` is the rule id of
/// the caller (XS3, N2, J2); the messages hold no data, so local tests may call it. Not
/// `#[track_caller]`: a failure names the line of the field here.
pub fn assert_gps_record(eph: &Ephemeris, values: &[NavValue], fit: f64, tag: &str) {
    let [
        f0,
        f1,
        f2,
        iode,
        crs,
        deln,
        m0,
        cuc,
        e,
        cus,
        sqrt_a,
        toes,
        cic,
        omg0,
        cis,
        i0,
        crc,
        omg,
        omgd,
        idot,
        code,
        week,
        flag,
        ura,
        svh,
        tgd,
        iodc,
        ttr,
        fit_text,
    ] = values
    else {
        panic!("{tag} the record has 29 values");
    };
    let GroupDelay::Tgd(tgd_value) = eph.group_delay else {
        panic!("{tag} the group delay is a TGD");
    };
    assert_record_value(eph.f0, f0, tag);
    assert_record_value(eph.f1, f1, tag);
    assert_record_value(eph.f2, f2, tag);
    assert_record_value(f64::from(eph.iode), iode, tag);
    assert_record_value(eph.crs, crs, tag);
    assert_record_value(eph.deln, deln, tag);
    assert_record_value(eph.m0, m0, tag);
    assert_record_value(eph.cuc, cuc, tag);
    assert_record_value(eph.e, e, tag);
    assert_record_value(eph.cus, cus, tag);
    assert_record_value(eph.a.sqrt(), sqrt_a, tag);
    assert_record_value(eph.toes, toes, tag);
    assert_record_value(eph.cic, cic, tag);
    assert_record_value(eph.omg0, omg0, tag);
    assert_record_value(eph.cis, cis, tag);
    assert_record_value(eph.i0, i0, tag);
    assert_record_value(eph.crc, crc, tag);
    assert_record_value(eph.omg, omg, tag);
    assert_record_value(eph.omgd, omgd, tag);
    assert_record_value(eph.idot, idot, tag);
    assert_record_value(f64::from(eph.code), code, tag);
    assert_record_value(f64::from(eph.week), week, tag);
    assert_record_value(f64::from(eph.flag), flag, tag);
    // The URA is printed as a value in m; C reads it back as an index.
    assert!(ura_index(ura.value) == eph.sva, "{tag} the URA index");
    assert_record_value(f64::from(eph.svh), svh, tag);
    assert_record_value(tgd_value, tgd, tag);
    assert_record_value(f64::from(eph.iodc), iodc, tag);
    assert_record_value(ttr_value(eph.ttr, eph.week), ttr, tag);
    assert_record_value(fit, fit_text, tag);
}

/// Checks the 15 values and the time of an SBAS record of the 3.04 file against the record:
/// each value within half a print step (`nav_value_matches`), the URA as an index (C
/// prints the URA value). The PRN of the record is the number in the code plus
/// `SBAS_CODE_OFFSET`. `tag` is the rule id of the caller; the messages hold no data, so
/// local tests may call it. Not `#[track_caller]`: a failure names the line of the field
/// here.
pub fn assert_sbas_record(record: &SbasEphemeris, text: &RecordText, tag: &str) {
    assert!(
        record.satellite.prn() == text.prn + SBAS_CODE_OFFSET,
        "{tag} the PRN"
    );
    let toc = Time::from_calendar(CalendarFields::from_raw(text.toc))
        .expect("the time of clock of an SBAS record");
    assert!(
        (record.t0 - toc).abs() <= print_bound(NAV_304_SECOND_DECIMALS),
        "{tag} the time of clock"
    );
    let [
        af0,
        af1,
        tof,
        pos_x,
        vel_x,
        acc_x,
        svh,
        pos_y,
        vel_y,
        acc_y,
        ura,
        pos_z,
        vel_z,
        acc_z,
        zero,
    ] = text.values.as_slice()
    else {
        panic!("{tag} the record has 15 values");
    };
    assert_record_value(record.af0, af0, tag);
    assert_record_value(record.af1, af1, tag);
    assert_record_value(record.tof.to_gps_week().1, tof, tag);
    assert_record_value(record.position.as_array()[0] / 1E3, pos_x, tag);
    assert_record_value(record.velocity[0] / 1E3, vel_x, tag);
    assert_record_value(record.acceleration[0] / 1E3, acc_x, tag);
    assert_record_value(f64::from(record.svh), svh, tag);
    assert_record_value(record.position.as_array()[1] / 1E3, pos_y, tag);
    assert_record_value(record.velocity[1] / 1E3, vel_y, tag);
    assert_record_value(record.acceleration[1] / 1E3, acc_y, tag);
    // The URA is printed as a value in m; C reads it back as an index.
    assert!(ura_index(ura.value) == record.sva, "{tag} the URA index");
    assert_record_value(record.position.as_array()[2] / 1E3, pos_z, tag);
    assert_record_value(record.velocity[2] / 1E3, vel_z, tag);
    assert_record_value(record.acceleration[2] / 1E3, acc_z, tag);
    assert_record_value(0.0, zero, tag);
}

/// One value of a record (`nav_value_matches`, `NAV_DIGITS`). `#[track_caller]`: a failure
/// names the line of the field in `assert_gps_record` or `assert_sbas_record`.
#[track_caller]
fn assert_record_value(x: f64, p: &NavValue, tag: &str) {
    assert!(
        nav_value_matches(x, p, NAV_DIGITS),
        "{tag} a value of the record"
    );
}

/// One record of a navigation file. GPS: 29 values (template (f)), `prn` the PRN, `toc`
/// the time of clock. GLONASS: 15 values (template (g)), `prn` the slot, `toc` the time of
/// ephemeris in UTC. Galileo of the 3.04 file: 29 values (template (h): f0 f1 f2, iode,
/// crs, deln, M0, cuc, e, cus, sqrt(A), toes, cic, OMG0, cis, i0, crc, omg, OMGd, idot,
/// code, week, 0, the SISA in m, svh, BGD E5a/E1, BGD E5b/E1, the transmission time, 0),
/// `prn` the PRN, `toc` the time of clock in GPS time. BeiDou and QZSS of the 3.04 file:
/// 29 values in the same positions (template (h)); BeiDou has the flag position 0, the
/// URA, svh, TGD1, TGD2, the transmission time in BDT and the AODC, `toc` in BDT; QZSS
/// has the flag, the URA, svh, TGD, the IODC, the transmission time and 1 or 0 for
/// `fit`; `prn` is the number in the code (the codes `C` and `J` count from 1).
pub struct RecordText {
    pub prn: u8,
    /// Year (4 digits), month, day, hour, minute, second of the time on line 1 (`toc` of
    /// GPS, Galileo and QZSS in GPS time, of BeiDou in BDT, the time of ephemeris in UTC for
    /// GLONASS).
    pub toc: [f64; 6],
    /// The values in the order of template (f) or (h) (29 values) or (g) (15 values).
    pub values: Vec<NavValue>,
}

/// The parsed 2.11 GPS navigation file.
pub struct NavText {
    /// Lines `ION ALPHA` and `ION BETA` of the header (N09 of the record).
    pub ion_alpha_lines: usize,
    pub ion_beta_lines: usize,
    /// The values of these lines: alpha 0 to 3, then beta 0 to 3.
    pub ion: Vec<NavValue>,
    /// The whole records of 8 lines.
    pub records: Vec<RecordText>,
    /// The body lines after the whole records: the number of body lines modulo 8.
    pub lines_left: usize,
}

/// The values of a text line, split at blanks. There must be `count` of them and each
/// must be a navigation value. The error is the rule, the line number and one of the two
/// fixed reasons: `reasons[0]` for the count, `reasons[1]` for a value.
fn parse_nav_tokens(
    text: &str,
    count: usize,
    rule: &str,
    number: usize,
    reasons: [&str; 2],
) -> Result<Vec<NavValue>, String> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.len() != count {
        return Err(fail(rule, number, reasons[0]));
    }
    tokens
        .into_iter()
        .map(|token| parse_nav_value(token).ok_or_else(|| fail(rule, number, reasons[1])))
        .collect()
}

/// Rule F2 and F3: the header. Returns the alpha values, the beta values, the numbers of
/// the two kinds of lines and the index of the first line after the header.
///
/// An ION line is 2 blanks, the 4 values, 10 blanks and the label (template (e)). So the
/// label is found by the end of the line, and the 4 values are what stands before the 10
/// blanks, split at blanks. The label starts at column 61 only when no value has more
/// than 4 digits. A GPS value never has 5: the 8-bit raw value times 2^-30, 2^-27, 2^-24,
/// 2^11, 2^14 or 2^16 never has 4 leading digits that round up to 10^4 (checked for every
/// raw value). If one did, the line would still parse, the value would be 10 times too
/// small (see the module doc), and the check N3 would fail at that value.
fn parse_nav_header(lines: &[&str]) -> Result<NavHeader, String> {
    let mut header = NavHeader {
        alpha: Vec::new(),
        beta: Vec::new(),
        alpha_lines: 0,
        beta_lines: 0,
        end: 0,
    };
    for (index, line) in lines.iter().enumerate() {
        let number = index + 1;
        if line
            .get(LABEL_AT..)
            .is_some_and(|label| label.starts_with("END OF HEADER"))
        {
            header.end = index + 1;
            return Ok(header);
        }
        let trimmed = line.trim_end();
        let (body, is_alpha) = if let Some(body) = trimmed.strip_suffix(ION_ALPHA_LABEL) {
            (body, true)
        } else if let Some(body) = trimmed.strip_suffix(ION_BETA_LABEL) {
            (body, false)
        } else {
            continue;
        };
        // Exactly the 10 blanks before the label.
        if body.trim_end().len() + ION_LABEL_GAP != body.len() {
            return Err(fail("F2", number, "an ION label does not follow 10 blanks"));
        }
        let values = parse_nav_tokens(
            body,
            ION_VALUES_PER_LINE,
            "F2",
            number,
            [
                "an ION line does not hold 4 values",
                "an ION value does not parse",
            ],
        )?;
        if is_alpha {
            header.alpha_lines += 1;
            header.alpha.extend(values);
        } else {
            header.beta_lines += 1;
            header.beta.extend(values);
        }
    }
    Err(fail("F3", lines.len(), "no END OF HEADER"))
}

/// What the header of a navigation file gives.
struct NavHeader {
    alpha: Vec<NavValue>,
    beta: Vec<NavValue>,
    alpha_lines: usize,
    beta_lines: usize,
    end: usize,
}

/// Rule F4: line 1 of a record (template (f)): the PRN in columns 1 and 2, a blank, the
/// time of clock in columns 4 to 22 split at blanks (a year below 80 is 20yy), then 3
/// values.
fn parse_record_line_1(
    line: &str,
    number: usize,
    value_count: usize,
) -> Result<RecordText, String> {
    if line.len() <= NAV_TOC_END {
        return Err(fail("F4", number, "the first line is short"));
    }
    let prn = padded_count(&line[..NAV_PRN_END])
        .filter(|prn| (1..=NAV_PRN_MAX).contains(prn))
        .and_then(|prn| u8::try_from(prn).ok());
    let Some(prn) = prn else {
        return Err(fail("F4", number, "the PRN is not a number from 1 to 99"));
    };
    if line.as_bytes()[NAV_PRN_END] != b' ' {
        return Err(fail("F4", number, "the column after the PRN is not blank"));
    }
    let fields: Vec<&str> = line[NAV_TOC_AT..NAV_TOC_END].split_whitespace().collect();
    if fields.len() != NAV_TOC_FIELDS {
        return Err(fail("F4", number, "the time of clock has not 6 fields"));
    }
    let mut toc = [0.0; NAV_TOC_FIELDS];
    for (value, field) in toc.iter_mut().zip(&fields[..NAV_TOC_FIELDS - 1]) {
        let number_field = digits(field).filter(|_| field.len() == EPOCH_PAIR_WIDTH);
        let Some(parsed) = number_field else {
            return Err(fail("F4", number, "a time field is not 2 digits"));
        };
        *value = parsed as f64;
    }
    // The second: `dd.d`.
    let second = fields[NAV_TOC_FIELDS - 1];
    let second_ok = second.split_once('.').is_some_and(|(whole, fraction)| {
        whole.len() == EPOCH_PAIR_WIDTH
            && fraction.len() == TOC_DECIMALS
            && is_digits(whole)
            && is_digits(fraction)
    });
    if !second_ok {
        return Err(fail("F4", number, "the second is not dd.d"));
    }
    toc[NAV_TOC_FIELDS - 1] = second.parse().unwrap_or_default();
    toc[0] = year_of_two_digits(toc[0]);
    let values = parse_nav_tokens(
        &line[NAV_TOC_END..],
        value_count,
        "F4",
        number,
        [
            "line 1 does not hold 3 values",
            "a value of line 1 does not parse",
        ],
    )?;
    Ok(RecordText { prn, toc, values })
}

/// The fixed texts of a value line of a navigation record: the reason for each of the three
/// checks (the indent, the number of values, a value that does not parse). The rule id comes
/// with them.
struct ValueLineRule {
    rule: &'static str,
    reasons: [&'static str; 3],
}

/// Rule F5: the value lines of a record of version 2.11 (template (f) and (g)).
const VALUE_LINE_211: ValueLineRule = ValueLineRule {
    rule: "F5",
    reasons: [
        "a value line does not start with 3 blanks",
        "a value line has another number of values",
        "a value does not parse",
    ],
};

/// Rule F8: the value lines of a record of version 3.04 (template (h)).
const VALUE_LINE_304: ValueLineRule = ValueLineRule {
    rule: "F8",
    reasons: [
        "a value line does not start with 4 blanks",
        "a value line has another number of values",
        "a value does not parse",
    ],
};

/// A value line of a record (lines 2 to 8, or 2 to 4 for GLONASS): `indent` blanks, then
/// `count` values. The one owner of this check for every version: the indent, the rule id
/// and the reason texts are data (`rule`).
fn parse_record_line(
    line: &str,
    number: usize,
    count: usize,
    indent: usize,
    rule: &ValueLineRule,
) -> Result<Vec<NavValue>, String> {
    if line.len() < indent || !line[..indent].bytes().all(|b| b == b' ') {
        return Err(fail(rule.rule, number, rule.reasons[0]));
    }
    parse_nav_tokens(
        &line[indent..],
        count,
        rule.rule,
        number,
        [rule.reasons[1], rule.reasons[2]],
    )
}

/// Parses a RINEX 2.11 GPS navigation file as convbin writes it (templates (e) and (f)
/// of section 10 of `testdata/reference/commands.txt`).
///
/// * V1 bytes and line ends (as for the observation file);
/// * F2 an ION line of the header; F3 the end of the header;
/// * F4 line 1 of a record; F5 lines 2 to 8 of a record.
///
/// After `END OF HEADER` only whole records of 8 lines are read; `lines_left` is the
/// number of the other lines. The error text starts with the rule id and names the line
/// number.
pub fn parse_nav_211(text: &str) -> Result<NavText, String> {
    let lines = split_lines(text)?;
    let header = parse_nav_header(&lines)?;
    let (records, lines_left) = parse_nav_records(&lines, header.end, &NAV_VALUES_PER_LINE)?;
    let mut ion = header.alpha;
    ion.extend(header.beta);
    Ok(NavText {
        ion_alpha_lines: header.alpha_lines,
        ion_beta_lines: header.beta_lines,
        ion,
        records,
        lines_left,
    })
}

/// Rules F4 and F5: the whole records of the body of a navigation file. A record has one
/// line for each entry of `values_per_line` (3 values on line 1, a PRN and a time of
/// clock before them). Returns the records and the number of body lines after the whole
/// records. `header_end` is the index of the first body line; the error text names the
/// line number.
fn parse_nav_records(
    lines: &[&str],
    header_end: usize,
    values_per_line: &[usize],
) -> Result<(Vec<RecordText>, usize), String> {
    let body = &lines[header_end..];
    let record_lines = values_per_line.len();
    let mut records = Vec::new();
    for (record_index, record) in body.chunks_exact(record_lines).enumerate() {
        let first_number = header_end + record_index * record_lines + 1;
        let mut parsed = parse_record_line_1(record[0], first_number, values_per_line[0])?;
        for (offset, line) in record.iter().enumerate().skip(1) {
            let values = parse_record_line(
                line,
                first_number + offset,
                values_per_line[offset],
                NAV_LINE_INDENT,
                &VALUE_LINE_211,
            )?;
            parsed.values.extend(values);
        }
        records.push(parsed);
    }
    Ok((records, body.len() % record_lines))
}

// ---------------------------------------------------------------------------------
// The GLONASS navigation file of version 2.11
// ---------------------------------------------------------------------------------

/// Lines of a GLONASS record of version 2.11: line 1 and three lines of values (the
/// fourth line of version 3.05 is not written for 2.11).
const GNAV_RECORD_LINES: usize = 4;
/// Values on each line of such a record: 3 on line 1 (`-taun`, `gamn`, `tof`) and 4 on
/// lines 2 to 4.
const GNAV_VALUES_PER_LINE: [usize; GNAV_RECORD_LINES] = [3, 4, 4, 4];
/// Values of one such record.
pub const GNAV_RECORD_VALUES: usize = 15;
const _: () = {
    let mut sum = 0;
    let mut line = 0;
    while line < GNAV_RECORD_LINES {
        sum += GNAV_VALUES_PER_LINE[line];
        line += 1;
    }
    assert!(sum == GNAV_RECORD_VALUES);
};
/// Seconds of a day: 86400.0.
pub const DAY_SECONDS: f64 = 86400.0;

/// The parsed 2.11 GLONASS navigation file.
pub struct GnavText {
    /// The whole records of 4 lines. `RecordText::toc` holds the time of ephemeris in
    /// UTC, `prn` the slot, `values` the 15 values in the order of template (g): `-taun`,
    /// `gamn`, `tof`; position, velocity and acceleration of x and `svh & 1`; the same of
    /// y and the frequency number (`channel`); the same of z and `age`.
    pub records: Vec<RecordText>,
    /// The body lines after the whole records: the number of body lines modulo 4.
    pub lines_left: usize,
}

/// The value of `tof` on line 1 of a version 2 record: the time of day in UTC (the
/// remainder of the time of week of the UTC time by 86400).
pub fn gnav_tof_value(tof: Time) -> f64 {
    tof.gps_to_utc().to_gps_week().1 % DAY_SECONDS
}

/// Parses a RINEX 2.11 GLONASS navigation file as convbin writes it (template (g) of
/// section 10 of `testdata/reference/commands.txt`), with the rules V1 and F2 to F5 of
/// `parse_nav_211` (F2 is an ION line, which this file does not have). The file has no
/// ION line, and the parser takes no other header line into account.
pub fn parse_gnav_211(text: &str) -> Result<GnavText, String> {
    let lines = split_lines(text)?;
    let header = parse_nav_header(&lines)?;
    let (records, lines_left) = parse_nav_records(&lines, header.end, &GNAV_VALUES_PER_LINE)?;
    Ok(GnavText {
        records,
        lines_left,
    })
}

// ---------------------------------------------------------------------------------
// The 3.04 navigation file
// ---------------------------------------------------------------------------------

/// The first letters of a record of the 3.04 file: G, R, E, S, J, C and I. The order is
/// the one of the counts of the record file.
pub const NAV_304_LETTERS: [char; 7] = ['G', 'R', 'E', 'S', 'J', 'C', 'I'];
/// The letters of a Galileo, a QZSS and a BeiDou record.
const GALILEO_LETTER: char = 'E';
const QZSS_LETTER: char = 'J';
const BEIDOU_LETTER: char = 'C';
/// The letter of an SBAS record.
const SBAS_LETTER: char = 'S';
/// The number that is subtracted from an SBAS PRN in the code: 100.
pub const SBAS_CODE_OFFSET: u8 = 100;
/// Lines of an SBAS record of the 3.04 file: line 1 with 3 values and 3 value lines with 4
/// values.
const SBAS_RECORD_LINES: usize = 4;
/// The number between the number in a QZSS code and the PRN: the first QZSS PRN is 193
/// and the code counts from 1, so the PRN is the number of the code plus 192.
pub const QZSS_RINEX_PRN_OFFSET: u8 = 192;
/// Lines of a record of E, C or J in the 3.04 file: the same as a GPS record of version
/// 2.11, with 4 blanks in place of 3 (template (h): one writer for GPS, Galileo, QZSS and
/// BeiDou).
const RECORD_LINES_304: usize = NAV_RECORD_LINES;
/// Blank columns that start lines 2 to 8 of a 3.04 record: 4 blanks.
const NAV_304_LINE_INDENT: usize = 4;
/// Columns (counted from 0) of the code (3 columns) and of the PRN in it.
const NAV_304_PRN_AT: usize = 1;
const NAV_304_CODE_END: usize = 3;
/// Columns (counted from 0) of the time of clock on line 1: columns 5 to 23 (template (h)).
const NAV_304_TOC_AT: usize = 4;
const NAV_304_TOC_END: usize = 23;
/// Width of the year: 4 digits.
const NAV_304_YEAR_WIDTH: usize = 4;
/// Decimals of the second of the time of clock on line 1: none. The 2.11 line has one
/// (`TOC_DECIMALS`).
pub const NAV_304_SECOND_DECIMALS: usize = 0;

/// The parsed 3.04 navigation file: only what the checks of Galileo, BeiDou, QZSS and SBAS
/// need.
pub struct Nav304Text {
    /// The first letter of every record, in file order (G R E S J C I).
    pub letters: Vec<char>,
    /// The `E` records, in file order, with their 29 values (template (h)).
    pub galileo: Vec<RecordText>,
    /// The `C` records (BeiDou), in file order, with their 29 values (template (h)).
    pub beidou: Vec<RecordText>,
    /// The `J` records (QZSS), in file order, with their 29 values (template (h)).
    pub qzss: Vec<RecordText>,
    /// The `S` records (SBAS), in file order, with their 15 values.
    pub sbas: Vec<RecordText>,
}

/// Rule F7: line 1 of a record of E, C or J (template (h)): the code (the letter is
/// checked by the caller) and a PRN of 2 digits in columns 1 to 3, a blank, the time of
/// clock in columns 5 to 23 split at blanks (the year of 4 digits, then 5 fields of 2
/// digits; no decimals), then 3 values.
fn parse_line_1_304(line: &str, number: usize) -> Result<RecordText, String> {
    if line.len() <= NAV_304_TOC_END {
        return Err(fail("F7", number, "the first line is short"));
    }
    let prn_text = &line[NAV_304_PRN_AT..NAV_304_CODE_END];
    let prn = digits(prn_text)
        .filter(|prn| (1..=NAV_PRN_MAX).contains(prn))
        .and_then(|prn| u8::try_from(prn).ok());
    let Some(prn) = prn else {
        return Err(fail("F7", number, "the PRN is not 2 digits from 1 to 99"));
    };
    if line.as_bytes()[NAV_304_CODE_END] != b' ' {
        return Err(fail("F7", number, "the column after the code is not blank"));
    }
    let fields: Vec<&str> = line[NAV_304_TOC_AT..NAV_304_TOC_END]
        .split_whitespace()
        .collect();
    if fields.len() != NAV_TOC_FIELDS {
        return Err(fail("F7", number, "the time of clock has not 6 fields"));
    }
    let mut toc = [0.0; NAV_TOC_FIELDS];
    for (index, (value, field)) in toc.iter_mut().zip(&fields).enumerate() {
        let (width, reason) = match index {
            0 => (NAV_304_YEAR_WIDTH, "the year is not 4 digits"),
            i if i + 1 == NAV_TOC_FIELDS => (EPOCH_PAIR_WIDTH, "the second is not 2 digits"),
            _ => (EPOCH_PAIR_WIDTH, "a time field is not 2 digits"),
        };
        let parsed = digits(field).filter(|_| field.len() == width);
        let Some(parsed) = parsed else {
            return Err(fail("F7", number, reason));
        };
        *value = parsed as f64;
    }
    let values = parse_nav_tokens(
        &line[NAV_304_TOC_END..],
        NAV_VALUES_PER_LINE[0],
        "F7",
        number,
        [
            "line 1 does not hold 3 values",
            "a value of line 1 does not parse",
        ],
    )?;
    Ok(RecordText { prn, toc, values })
}

/// Rules F6 to F8: the body of a 3.04 navigation file. A line that starts with a blank
/// continues the record above it; any other line starts a record with its first letter, one
/// of G R E S J C I (F6). An `E`, `C` or `J` record must have 8 lines and an `S` record 4
/// lines (F6); they are parsed (F7 line 1, F8 the value lines); the records of the other
/// letters are only counted. `header_end` is the index of the first body line.
fn parse_nav_304_body(lines: &[&str], header_end: usize) -> Result<Nav304Text, String> {
    let body = &lines[header_end..];
    let mut parsed = Nav304Text {
        letters: Vec::new(),
        galileo: Vec::new(),
        beidou: Vec::new(),
        qzss: Vec::new(),
        sbas: Vec::new(),
    };
    let mut start = 0;
    while start < body.len() {
        let number = header_end + start + 1;
        let first = body[start].chars().next();
        let Some(letter) = first.filter(|letter| NAV_304_LETTERS.contains(letter)) else {
            let reason = if first == Some(' ') {
                "a record starts with a blank line"
            } else {
                "the first letter of a record is not G R E S J C I"
            };
            return Err(fail("F6", number, reason));
        };
        let mut end = start + 1;
        while end < body.len() && body[end].starts_with(' ') {
            end += 1;
        }
        parsed.letters.push(letter);
        // The list of the parsed records of the letter, the number of lines of its record
        // and the text of the F6 error.
        let target = match letter {
            GALILEO_LETTER => Some((
                &mut parsed.galileo,
                RECORD_LINES_304,
                "an E record has not 8 lines",
            )),
            BEIDOU_LETTER => Some((
                &mut parsed.beidou,
                RECORD_LINES_304,
                "a C record has not 8 lines",
            )),
            QZSS_LETTER => Some((
                &mut parsed.qzss,
                RECORD_LINES_304,
                "a J record has not 8 lines",
            )),
            SBAS_LETTER => Some((
                &mut parsed.sbas,
                SBAS_RECORD_LINES,
                "an S record has not 4 lines",
            )),
            _ => None,
        };
        if let Some((list, lines_of_record, reason)) = target {
            if end - start != lines_of_record {
                return Err(fail("F6", number, reason));
            }
            let mut record = parse_line_1_304(body[start], number)?;
            for offset in 1..lines_of_record {
                let values = parse_record_line(
                    body[start + offset],
                    number + offset,
                    NAV_VALUES_PER_LINE[offset],
                    NAV_304_LINE_INDENT,
                    &VALUE_LINE_304,
                )?;
                record.values.extend(values);
            }
            list.push(record);
        }
        start = end;
    }
    Ok(parsed)
}

/// Parses a RINEX 3.04 navigation file as convbin writes it (template (h) of section 10 of
/// `testdata/reference/commands.txt`), for the Galileo, BeiDou, QZSS and SBAS records:
///
/// * V1 bytes and line ends; F2 an ION line of the 2.11 kind in the header (the 3.04 file
///   has none); F3 the end of the header;
/// * F6 the structure of the body (the first letter of a record, 8 lines for an `E`, a `C`
///   and a `J` record, 4 lines for an `S` record); F7 line 1 of such a record; F8 the value
///   lines of such a record.
///
/// The error text starts with the rule id and names the line number.
pub fn parse_nav_304(text: &str) -> Result<Nav304Text, String> {
    let lines = split_lines(text)?;
    let header = parse_nav_header(&lines)?;
    parse_nav_304_body(&lines, header.end)
}

// ---------------------------------------------------------------------------------
// Reading a local file
// ---------------------------------------------------------------------------------

/// Reads the bytes of a file. Panics with the path on an error. `#[track_caller]` gives
/// the location of the caller, so each reader has its own line.
#[track_caller]
fn read_bytes(path: &Path, what: &str) -> Vec<u8> {
    match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => panic!("cannot read {what} {}: {error}", path.display()),
    }
}

/// The text of the bytes. Panics when they are not ASCII (rule V1).
#[track_caller]
fn ascii_text(bytes: Vec<u8>, path: &Path, what: &str) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => panic!("{what} {}: V1 the bytes are not ASCII", path.display()),
    }
}

/// Panics with the path and the error text. Each caller line is its own location, so
/// the location that the hook of a local test prints names the rule.
#[track_caller]
fn rule_panic(what: &str, path: &Path, error: &str) -> ! {
    panic!("{what} {}: {error}", path.display())
}

/// Reads and parses a 2.11 observation file. Panics with a text that names the path
/// and the error text. Each rule id (V1 to V8) panics on a line of its own below, and a
/// read error and a byte error have lines of their own, so the location names the cause.
pub fn read_obs_211(path: &Path) -> ObsText {
    let bytes = read_bytes(path, "observation file");
    let text = ascii_text(bytes, path, "observation file");
    match parse_obs_211(&text) {
        Ok(parsed) => parsed,
        // The rule id is the first word of the error text.
        Err(error) => match error.split(' ').next().unwrap_or_default() {
            "V1" => rule_panic("observation file", path, &error),
            "V2" => rule_panic("observation file", path, &error),
            "V3" => rule_panic("observation file", path, &error),
            "V4" => rule_panic("observation file", path, &error),
            "V5" => rule_panic("observation file", path, &error),
            "V6" => rule_panic("observation file", path, &error),
            "V7" => rule_panic("observation file", path, &error),
            "V8" => rule_panic("observation file", path, &error),
            _ => rule_panic("observation file", path, &error),
        },
    }
}

/// Reads and parses a 2.11 GPS navigation file. Panics as `read_obs_211` does, with the
/// rule ids V1 and F2 to F5 on lines of their own.
pub fn read_nav_211(path: &Path) -> NavText {
    let bytes = read_bytes(path, "navigation file");
    let text = ascii_text(bytes, path, "navigation file");
    match parse_nav_211(&text) {
        Ok(parsed) => parsed,
        // The rule id is the first word of the error text.
        Err(error) => match error.split(' ').next().unwrap_or_default() {
            "V1" => rule_panic("navigation file", path, &error),
            "F2" => rule_panic("navigation file", path, &error),
            "F3" => rule_panic("navigation file", path, &error),
            "F4" => rule_panic("navigation file", path, &error),
            "F5" => rule_panic("navigation file", path, &error),
            _ => rule_panic("navigation file", path, &error),
        },
    }
}

/// Reads and parses a 2.11 GLONASS navigation file. Panics as `read_nav_211` does, with
/// the rule ids V1 and F2 to F5 on lines of their own.
pub fn read_gnav_211(path: &Path) -> GnavText {
    let bytes = read_bytes(path, "GLONASS navigation file");
    let text = ascii_text(bytes, path, "GLONASS navigation file");
    match parse_gnav_211(&text) {
        Ok(parsed) => parsed,
        // The rule id is the first word of the error text.
        Err(error) => match error.split(' ').next().unwrap_or_default() {
            "V1" => rule_panic("GLONASS navigation file", path, &error),
            "F2" => rule_panic("GLONASS navigation file", path, &error),
            "F3" => rule_panic("GLONASS navigation file", path, &error),
            "F4" => rule_panic("GLONASS navigation file", path, &error),
            "F5" => rule_panic("GLONASS navigation file", path, &error),
            _ => rule_panic("GLONASS navigation file", path, &error),
        },
    }
}

/// Reads and parses a 3.04 navigation file. Panics as `read_nav_211` does, with the rule ids
/// V1, F2, F3 and F6 to F8 on lines of their own.
pub fn read_nav_304(path: &Path) -> Nav304Text {
    let bytes = read_bytes(path, "3.04 navigation file");
    let text = ascii_text(bytes, path, "3.04 navigation file");
    match parse_nav_304(&text) {
        Ok(parsed) => parsed,
        // The rule id is the first word of the error text.
        Err(error) => match error.split(' ').next().unwrap_or_default() {
            "V1" => rule_panic("3.04 navigation file", path, &error),
            "F2" => rule_panic("3.04 navigation file", path, &error),
            "F3" => rule_panic("3.04 navigation file", path, &error),
            "F6" => rule_panic("3.04 navigation file", path, &error),
            "F7" => rule_panic("3.04 navigation file", path, &error),
            "F8" => rule_panic("3.04 navigation file", path, &error),
            _ => rule_panic("3.04 navigation file", path, &error),
        },
    }
}

// ---------------------------------------------------------------------------------
// The inputs of the SPP run
// ---------------------------------------------------------------------------------

/// The modulus of the printed value: 1e9.
pub const OBS_MODULUS: f64 = 1e9;

/// The tolerance of the time difference inside one epoch of `rnx2rtkp` in s: `DTTOL`
/// (the C build of section 2 of `testdata/reference/commands.txt` has no 100 Hz option).
/// A record with a difference of at most `DTTOL` in the epoch is kept.
pub const DTTOL: f64 = 0.025;

/// Seconds of a minute, for the whole seconds of a time.
const SECS_PER_MIN: i64 = 60;
/// The number of Q values of a solution (1 to 7): the length of `SppCounts::per_q`.
pub const Q_VALUES: usize = 7;

/// A calendar time as a file prints it and C reads it back: the seconds with `decimals`
/// decimals (7 in an observation file, 1 in a navigation file), the year as its last 2
/// digits, then the time of that text. `None` when the text or the calendar gives no
/// time.
fn read_back_calendar(calendar: [f64; 6], decimals: usize) -> Option<Time> {
    let seconds: f64 = format!("{:.*}", decimals, calendar[5]).parse().ok()?;
    let year = year_of_two_digits(f64::from(calendar[0] as i32 % YEAR_MODULUS));
    Time::from_calendar(CalendarFields::from_raw([
        year,
        calendar[1],
        calendar[2],
        calendar[3],
        calendar[4],
        seconds,
    ]))
    .ok()
}

/// The value that C reads back from the printed `value` with `n` significant digits:
/// `c_nav_text`, then the number that the text gives. For a finite value below 1e99 in
/// size the text always parses (every decoded GPS value is far inside this). For a larger
/// value (the exponent then has 3 digits) and for a value that is not finite the text
/// does not parse and the result is NaN; a record that an epoch selects then fails an SPP
/// rule.
pub fn c_round_nav(value: f64, n: i32) -> f64 {
    parse_nav_value(c_nav_text(value, n).trim()).map_or(f64::NAN, |parsed| parsed.value)
}

/// The time of an epoch as the 2.11 observation file prints it and C reads it back: the
/// calendar of the time with 7 decimals (when the distance of the seconds to the next
/// whole second is below half of the last printed digit the time moves to the next whole
/// second), the seconds in 10 columns with 7 decimals, then the time of that text. `None`
/// when the calendar does not give a time.
pub fn round_epoch_time(t: Time) -> Option<Time> {
    let mut calendar = t.to_calendar().into_array();
    let decimals = i32::try_from(SECOND_DECIMALS).ok()?;
    if 1.0 - t.frac() < 0.5 / 10f64.powi(decimals) {
        calendar[5] = t.secs().rem_euclid(SECS_PER_MIN) as f64 + 1.0;
    }
    read_back_calendar(calendar, SECOND_DECIMALS)
}

/// The value of an observation as the 2.11 file prints it and C reads it back: 3
/// decimals in 14 columns of the remainder of the value by 1e9 (Rust `%` on `f64`).
pub fn round_obs_value(value: f64) -> f64 {
    format!("{:.*}", VALUE_DECIMALS, value % OBS_MODULUS)
        .parse()
        .unwrap_or(f64::NAN)
}

/// The time of clock of a record as the 2.11 navigation file prints it and C reads it
/// back: the calendar of the time, the seconds with 1 decimal, then the time of that
/// text (`read_back_calendar`).
fn round_toc(toc: Time) -> Option<Time> {
    read_back_calendar(toc.to_calendar().into_array(), TOC_DECIMALS)
}

/// The GPS ephemeris as the 2.11 navigation file prints it and C reads it back. Each
/// value of the list goes through `c_round_nav` with 12 digits. `a` is the square of the
/// rounded `sqrt(a)`. `toc` has 1 decimal. `toe` and `ttr` come from the week and the
/// rounded time of week, then the week is set near the rounded `toc`. `iode`, `iodc`,
/// `week`, `code`, `flag`, `svh`, `fit` and `sva` stay: they are whole numbers
/// (`local_navigation` compares them). `None` for a group delay that is not a GPS TGD,
/// and when a time does not convert.
pub fn round_ephemeris(eph: &Ephemeris) -> Option<Ephemeris> {
    let round = |value: f64| c_round_nav(value, NAV_DIGITS);
    let GroupDelay::Tgd(tgd) = eph.group_delay else {
        return None;
    };
    let toc = round_toc(eph.toc)?;
    let toes = round(eph.toes);
    let root = round(eph.a.sqrt());
    let ttr_week = round(ttr_value(eph.ttr, eph.week));
    let mut out = eph.clone();
    out.f0 = round(eph.f0);
    out.f1 = round(eph.f1);
    out.f2 = round(eph.f2);
    out.crs = round(eph.crs);
    out.deln = round(eph.deln);
    out.m0 = round(eph.m0);
    out.cuc = round(eph.cuc);
    out.e = round(eph.e);
    out.cus = round(eph.cus);
    out.toes = toes;
    out.cic = round(eph.cic);
    out.omg0 = round(eph.omg0);
    out.cis = round(eph.cis);
    out.i0 = round(eph.i0);
    out.crc = round(eph.crc);
    out.omg = round(eph.omg);
    out.omgd = round(eph.omgd);
    out.idot = round(eph.idot);
    out.a = root * root;
    out.group_delay = GroupDelay::Tgd(round(tgd));
    out.toc = toc;
    out.toe = Time::from_gps_week(eph.week, toes).ok()?.adjust_week(toc);
    out.ttr = Time::from_gps_week(eph.week, ttr_week)
        .ok()?
        .adjust_week(toc);
    Some(out)
}

/// The Klobuchar values as the 2.11 header prints them (4 digits) and C reads them back.
pub fn round_klobuchar(klobuchar: &Klobuchar) -> Klobuchar {
    Klobuchar {
        alpha: klobuchar.alpha.map(|value| c_round_nav(value, ION_DIGITS)),
        beta: klobuchar.beta.map(|value| c_round_nav(value, ION_DIGITS)),
    }
}

/// The observation epoch that `rnx2rtkp` reads from the 2.11 file for a written epoch:
/// the time through `round_epoch_time`; all written satellites, sorted by `Satellite`;
/// the library filter `systems` is the system filter of `rnx2rtkp`. A value stays only
/// when a header type of its kind takes its slot (`rinex2_slot`; `C` and `P` give the
/// pseudorange, `L` the phase, `D` the Doppler, `S` the strength), goes through
/// `round_obs_value`, and is dropped when it is 0.0 before or after the rounding (the
/// file prints a blank for 0.0 and C reads 0.0 for a blank, which is no value). The LLI
/// stays as written, and `code_selection` is `None` for version 2.11. This uses the
/// per-satellite best-code rule. `None` when the time does not convert.
pub fn spp_epoch(epoch: &WrittenEpoch, types: &[String]) -> Option<ObsEpoch> {
    let mut satellites: Vec<SatObs> = Vec::new();
    for sat in &epoch.satellites {
        let codes = slot_codes(&sat.slots);
        let system = sat.satellite.system();
        let taken = |kinds: &[u8], index: usize| {
            types.iter().any(|rinex_type| {
                rinex_type
                    .as_bytes()
                    .first()
                    .is_some_and(|kind| kinds.contains(kind))
                    && rinex2_slot(RINEX_VERSION, system, &codes, rinex_type) == Some(index)
            })
        };
        let kept = |value: Option<f64>, take: bool| {
            value
                .filter(|value| take && *value != 0.0)
                .map(round_obs_value)
                .filter(|value| *value != 0.0)
        };
        let mut signals: Vec<SignalObs> = Vec::new();
        for (index, slot) in sat.slots.iter().enumerate() {
            let Some(signal) = slot else { continue };
            let kept_signal = SignalObs {
                source_slot: None,
                code: signal.code,
                pseudorange: kept(signal.pseudorange, taken(b"CP", index)),
                phase: kept(signal.phase, taken(b"L", index)),
                doppler: kept(signal.doppler, taken(b"D", index)),
                snr: kept(signal.snr, taken(b"S", index)),
                lli: signal.lli,
                ..SignalObs::new(signal.code)
            };
            if kept_signal.pseudorange.is_some()
                || kept_signal.phase.is_some()
                || kept_signal.doppler.is_some()
                || kept_signal.snr.is_some()
            {
                signals.push(kept_signal);
            }
        }
        satellites.push(SatObs {
            satellite: sat.satellite,
            signals,
        });
    }
    satellites.sort_by_key(|sat| sat.satellite);
    Some(ObsEpoch {
        time: round_epoch_time(epoch.time)?,
        satellites,
        code_selection: None,
    })
}

// ---------------------------------------------------------------------------------
// The premises of the SPP run
// ---------------------------------------------------------------------------------

/// Premise P-S1: each GPS satellite has at most one signal with the frequency index 0,
/// and its code is `L1C`. Then the pseudorange of index 0 is the value that C reads from
/// the type `C1` as `C1C` (the writer puts `L1C` into `C1`), and no other code competes
/// for it.
pub fn gps_index0_is_l1c(epoch: &ObsEpoch) -> bool {
    epoch
        .satellites
        .iter()
        .filter(|sat| sat.satellite.system() == System::Gps)
        .all(|sat| {
            let mut index0 = sat
                .signals
                .iter()
                .filter(|signal| signal.code.frequency_index(System::Gps) == Some(0));
            match (index0.next(), index0.next()) {
                (None, _) => true,
                (Some(signal), None) => signal.code == Code::L1C,
                (Some(_), Some(_)) => false,
            }
        })
}

/// Premise P-S2: each time is more than `DTTOL` after the time before it. Then `rnx2rtkp`
/// makes the same epochs in the same order: no merge (a record with a difference of
/// exactly `DTTOL` in the epoch is kept, so the rule is "greater than"), no new order and
/// no exact duplicate.
pub fn epochs_apart(epochs: &[ObsEpoch]) -> bool {
    epochs
        .windows(2)
        .all(|pair| pair[1].time - pair[0].time > DTTOL)
}

/// Premise P-S4: `rnx2rtkp` reads every epoch of a C observation file with time mark
/// records. After a time mark record C reads the next epoch, and reads one more over it
/// when its interval to the epoch before differs from the interval before by `DTTOL` or
/// more. The last time and interval start at 0 and follow each epoch that passes the time
/// screen (the rule holds for a run with no time limit and no interval), so a mark before
/// the first or the second epoch always drops one. A mark after the last epoch drops
/// nothing. `marks` as in `ObsText::marks`. The rule is read from the RTKLIB-EX source,
/// not run; two marks between the same two epochs give false here although C drops
/// nothing, so the premise can skip a set that C reads in full, never the other way. A
/// time that does not convert gives false. The reader of this library keeps every epoch
/// (point 4 of K8 in `rtklib2_formats::rinex::obs`).
pub fn reads_every_epoch(epochs: &[EpochText], marks: &[usize]) -> bool {
    let Some(times) = epochs
        .iter()
        .map(|epoch| Time::from_calendar(CalendarFields::from_raw(epoch.calendar)).ok())
        .collect::<Option<Vec<Time>>>()
    else {
        return false;
    };
    marks.iter().enumerate().all(|(index, &place)| {
        if place >= times.len() {
            return true;
        }
        if place < 2 || marks[..index].contains(&place) {
            return false;
        }
        let interval = times[place] - times[place - 1];
        let before = times[place - 1] - times[place - 2];
        (interval - before).abs() < DTTOL
    })
}

/// Premise P-S3: no two records have the same satellite and the same whole seconds of
/// `toe`. Then the store of C removes no record and no two records have equal sort keys,
/// so the store of C and the store of the library hold the same records in the same
/// order. It holds for the records of every Kepler system.
pub fn unique_gps_toe(records: &[Ephemeris]) -> bool {
    let mut seen: BTreeSet<(Satellite, i64)> = BTreeSet::new();
    records
        .iter()
        .all(|record| seen.insert((record.satellite, record.toe.secs())))
}

// ---------------------------------------------------------------------------------
// The comparison of an SPP run with the .pos file
// ---------------------------------------------------------------------------------

/// The counts that the run of `rnx2rtkp` has: from the record of the local data set, or,
/// in a CI test, from a public file. The type has no `Debug`.
pub struct SppCounts {
    /// The epochs of the file (`results.len()`).
    pub epochs: u64,
    /// The epochs with a solution: the lines of the `.pos` file.
    pub solutions: u64,
    /// The epochs without a solution.
    pub without_solution: u64,
    /// The solutions of each Q, for Q = 1 to 7.
    pub per_q: [u64; Q_VALUES],
}

/// The rule that failed first in `compare_spp_run`. The type has no `Debug` and no
/// `PartialEq`; a test names the variant with `matches!`.
#[derive(Clone, Copy)]
pub enum SppRule {
    /// S1: the number of results.
    Epochs,
    /// S1: the number of `.pos` lines.
    Lines,
    /// S1: the number of results with a solution.
    Solutions,
    /// S1: the number of results without a solution.
    WithoutSolution,
    /// S1: no solution at all, so the comparison would pass on nothing.
    Empty,
    /// S2: the time of a solution.
    Time,
    /// S2: the position.
    Position,
    /// S2: the Q.
    Q,
    /// S2: the number of satellites.
    Ns,
    /// S2: the six deviations.
    Deviation,
    /// S2: the age and the ratio.
    AgeRatio,
    /// S2: RAIM left a satellite out, which C did not.
    Raim,
    /// S3: the number of solutions of one Q.
    PerQ,
}

/// Whether the whole GPS time of the solution is the time of the line, within
/// `TIME_BOUND`. The week and the time of week of the line give one time, so the print of
/// the next week with the time of week 0.000 at the end of a week is the same time as the
/// last instant of the old week.
pub fn same_solution_time(time: Time, line: &PosLine) -> bool {
    Time::from_gps_week(line.week, line.tow)
        .is_ok_and(|printed| (time - printed).abs() <= TIME_BOUND)
}

/// Compares the results of one run with the lines of the `.pos` file of `rnx2rtkp`; the
/// first rule that fails is the result.
///
/// S1, the counts: `Epochs`, `Lines`, `Solutions`, `WithoutSolution`, `Empty`. S2, for
/// the k-th solution and the k-th line, in this order: `Time`, `Position` (each of the 3
/// values at most `POSITION_BOUND`), `Q`, `Ns`, `Deviation` (each of the 6 values at most
/// `DEVIATION_BOUND`), `AgeRatio`, `Raim` (`raim_excluded` is `None`). S3: `PerQ`.
///
/// Both lists are in time order and S1 gives them the same length, so the order pairs
/// them. A wrong pair goes unseen only when it passes both `Time` and `Position`.
pub fn compare_spp_run(
    results: &[Result<Solution, Error>],
    lines: &[PosLine],
    counts: &SppCounts,
) -> Result<(), SppRule> {
    let solutions: Vec<&Solution> = results
        .iter()
        .filter_map(|result| result.as_ref().ok())
        .collect();
    let count = |number: usize| u64::try_from(number).unwrap_or(u64::MAX);
    if count(results.len()) != counts.epochs {
        return Err(SppRule::Epochs);
    }
    if count(lines.len()) != counts.solutions {
        return Err(SppRule::Lines);
    }
    if count(solutions.len()) != counts.solutions {
        return Err(SppRule::Solutions);
    }
    if count(results.len() - solutions.len()) != counts.without_solution {
        return Err(SppRule::WithoutSolution);
    }
    if counts.solutions == 0 {
        return Err(SppRule::Empty);
    }
    for (solution, line) in solutions.iter().zip(lines) {
        let difference = compare_pos_line(solution, line);
        if !same_solution_time(solution.time, line) {
            return Err(SppRule::Time);
        }
        if !difference
            .position
            .iter()
            .all(|value| *value <= POSITION_BOUND)
        {
            return Err(SppRule::Position);
        }
        if !difference.same_q {
            return Err(SppRule::Q);
        }
        if !difference.same_satellites {
            return Err(SppRule::Ns);
        }
        if !difference
            .deviations
            .iter()
            .all(|value| *value <= DEVIATION_BOUND)
        {
            return Err(SppRule::Deviation);
        }
        if !difference.age_ratio_none {
            return Err(SppRule::AgeRatio);
        }
        if solution.raim_excluded.is_some() {
            return Err(SppRule::Raim);
        }
    }
    for (index, wanted) in counts.per_q.iter().enumerate() {
        let q = u8::try_from(index + 1).unwrap_or(u8::MAX);
        let found = solutions
            .iter()
            .filter(|solution| solution.status.q() == q)
            .count();
        if count(found) != *wanted {
            return Err(SppRule::PerQ);
        }
    }
    Ok(())
}

/// The options of the local SPP runs: the defaults of the library, which are the processing
/// defaults of RTKLIB-EX, with the system GPS only. RAIM is not set: run 3 used no RAIM (the
/// default is off). The one owner for `run_gps_spp` of `ubx_reference.rs` and for the live
/// session test.
pub fn gps_options() -> SppOptions {
    options_of(&[System::Gps])
}

/// One `Spp` over the epochs in order, one `solve` for each epoch (one run of `rnx2rtkp`
/// over the epochs). The one owner of this loop for the SPP tests.
pub fn run_spp(
    options: SppOptions,
    epochs: &[ObsEpoch],
    nav: &Navigation,
) -> Vec<Result<Solution, Error>> {
    let mut spp = Spp::new(options);
    epochs.iter().map(|epoch| spp.solve(epoch, nav)).collect()
}

/// The systems of run 4 of the local data set: `-sys G,R,E` (G is GPS, R is GLONASS, E is
/// Galileo).
pub const RUN_4_SYSTEMS: [System; 3] = [System::Gps, System::Glonass, System::Galileo];

/// The systems of run 5 of the local data set: `-sys G,R,E,J,C` (J is QZSS, C is BeiDou).
pub const RUN_5_SYSTEMS: [System; 5] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
];

/// The options of an SPP run with `systems` (`-sys`): the defaults of the library, which
/// are the processing defaults of RTKLIB-EX, with `systems` set. RAIM is off.
pub fn options_of(systems: &[System]) -> SppOptions {
    let mut options = SppOptions::default();
    options.systems = systems.to_vec();
    options
}

/// Premise: for each satellite of `systems`, the live choice of the code of index 0
/// (`pseudorange(0, None)`, the best code with a value) is the code and the value that
/// the reader of the 3.04 file gives (`pseudorange(0, Some(selection))`, the one code
/// that the header list picks: the highest priority; for Galileo the order is C A B X Z).
/// They differ for a satellite that has a value of a lower code and none of the selected
/// one (Galileo E1B without E1C). SPP reads only slot 0, so the local test needs this
/// premise to compare the live run with the file run.
pub fn same_code_choice(epoch: &ObsEpoch, selection: &CodeSelection, systems: &[System]) -> bool {
    epoch
        .satellites
        .iter()
        .filter(|obs| systems.contains(&obs.satellite.system()))
        .all(|obs| obs.pseudorange(0, None) == obs.pseudorange(0, Some(selection)))
}

/// The bits of the GLONASS `svh` that the health test of `rnx2rtkp` reads: a satellite is
/// out when `(svh & 9) != 0` or `(svh & 6) == 4` (RTKLIB-EX value).
const GLONASS_SVH_OUT_MASK: u32 = 9;

/// The mask of the second test of that health test.
const GLONASS_SVH_PAIR_MASK: u32 = 6;

/// The value of `svh & 6` that puts a GLONASS satellite out.
const GLONASS_SVH_PAIR_OUT: u32 = 4;

/// The part of `svh` that the writer keeps in line 2 of a GLONASS record: `svh & 1`, read
/// back as the health of the record.
const GLONASS_SVH_LINE_2_MASK: u32 = 1;

/// The mask of the extension that a 3.05 file writes in line 5: `(svh >> 1) & 7`.
const GLONASS_SVH_EXTENSION_MASK: u32 = 7;

/// The shift of the extension: the writer shifts right by one, the reader puts it back
/// with a shift left by one.
const GLONASS_SVH_EXTENSION_SHIFT: u32 = 1;

/// The GLONASS health that a navigation file of version `rnxver` keeps and that the C
/// reader gives back. Below 3.05 (2.11, 3.04) only `svh & 1`. From 3.05 also bits 1 to 3
/// (`(svh >> 1) & 7`, put back with a shift left by one), so `svh & 15`. The receiver
/// decoder sets the health from the flag ln of the GLONASS message (bit 3) and the first
/// bit of Bn (bit 0; bits 1 and 2 stay 0), so bit 3 is lost only in a file below 3.05.
/// This is the one owner of the rule for the tests of every file version.
pub fn glonass_file_svh(svh: u32, rnxver: u32) -> u32 {
    let line_2 = svh & GLONASS_SVH_LINE_2_MASK;
    if rnxver < RINEX_VERSION_305 {
        return line_2;
    }
    line_2
        | (((svh >> GLONASS_SVH_EXTENSION_SHIFT) & GLONASS_SVH_EXTENSION_MASK)
            << GLONASS_SVH_EXTENSION_SHIFT)
}

/// Whether C leaves a GLONASS satellite out for this `svh`.
fn c_glonass_out(svh: u32) -> bool {
    svh & GLONASS_SVH_OUT_MASK != 0 || svh & GLONASS_SVH_PAIR_MASK == GLONASS_SVH_PAIR_OUT
}

/// Premise: for each record, the health test gives the same answer for the `svh` of the
/// decoder and for the part that a file below version 3.05 keeps (`glonass_file_svh`;
/// runs 4 and 5 use 3.04 files). So a record with the flag ln set and the first bit of Bn
/// clear (`svh` 8) makes it false: the live path leaves the satellite out and the file
/// does not.
pub fn glonass_health_kept(records: &[&GlonassEphemeris]) -> bool {
    records.iter().all(|record| {
        c_glonass_out(record.svh) == c_glonass_out(glonass_file_svh(record.svh, RINEX_VERSION_304))
    })
}

/// Premise M0E: no two records have the same satellite and the same whole seconds of
/// `toe`. Then the GLONASS store of C removes none (it removes a record only when
/// satellite, `toe` and `svh` all equal the last kept record) and no two records have
/// equal sort keys (`tof`, `toe`, satellite), so the store of C and the store of the
/// library hold the same records in the same order.
pub fn unique_glonass_toe(records: &[GlonassEphemeris]) -> bool {
    let mut seen: BTreeSet<(Satellite, i64)> = BTreeSet::new();
    records
        .iter()
        .all(|record| seen.insert((record.satellite, record.toe.secs())))
}

// ---------------------------------------------------------------------------------
// The 3.04 observation file: the types that convbin writes
// ---------------------------------------------------------------------------------

/// The RINEX version of run 2 (`-v 3.04`): the version times 100.
pub const RINEX_VERSION_304: u32 = 304;

/// The RINEX version of run 6 (`-v 3.05`): the version times 100; the first version whose
/// GLONASS record has line 5.
pub const RINEX_VERSION_305: u32 = 305;

/// The first version number of RINEX 3 (the version times 100): the digit of the code
/// table is compared with the version number minus 300.
pub const VERSION_3_FIRST: u32 = 300;

/// The order of the systems in a 3.04 header and in the choice of the types.
const SYSCODES: &str = "GREJSCI";

/// The kinds of an observation type in the order of the bits of the scan.
pub const TYPE_KINDS: [char; 4] = ['C', 'L', 'D', 'S'];

/// The digit of the code table of RTKLIB-EX for a code that a decoder can give: the
/// lowest version number minus 300 at which convbin writes the code, or `None` for a code that
/// it never writes in version 3. It holds exactly the codes of the UBX decoder and the
/// GPS and GLONASS codes of the RTCM 3 messages 1002, 1004, 1010 and 1012 (the digits of
/// the columns 1P, 2C, 2D, 2X, 2P and 2W): another code gives `None` here.
pub fn version_3_digit(system: System, code: Code) -> Option<u32> {
    let listed = match system {
        // GPS: digit 0.
        System::Gps => (
            matches!(
                code,
                Code::L1C
                    | Code::L1P
                    | Code::L2L
                    | Code::L2S
                    | Code::L2X
                    | Code::L2P
                    | Code::L2W
                    | Code::L2D
                    | Code::L5I
                    | Code::L5Q
            ),
            0,
        ),
        // GLONASS: digit 0.
        System::Glonass => (
            matches!(code, Code::L1C | Code::L1P | Code::L2C | Code::L2P),
            0,
        ),
        // Galileo: digit 0.
        System::Galileo => (
            matches!(
                code,
                Code::L1C
                    | Code::L1B
                    | Code::L1X
                    | Code::L5I
                    | Code::L5Q
                    | Code::L7I
                    | Code::L7Q
                    | Code::L6B
                    | Code::L6C
                    | Code::L6A
            ),
            0,
        ),
        // QZSS: digit 2.
        System::Qzss => (
            matches!(
                code,
                Code::L1C | Code::L1Z | Code::L2S | Code::L2L | Code::L5I | Code::L5Q
            ),
            2,
        ),
        // SBAS: digit 0.
        System::Sbas => (matches!(code, Code::L1C), 0),
        // BeiDou: digit 1 for B1I, B2I and B3I, digit 4 for the others that the decoder
        // gives.
        System::BeiDou => match code {
            Code::L2I | Code::L7I | Code::L6I => (true, 1),
            Code::L1P | Code::L1D | Code::L5P | Code::L5D => (true, 4),
            _ => (false, 0),
        },
        // NavIC: L5 A has digit 3. L1 C has no digit (never written).
        System::Navic => (matches!(code, Code::L5A), 3),
        // The decoder gives no other system.
        _ => (false, 0),
    };
    listed.0.then_some(listed.1)
}

/// The first version number that is read with the table of RINEX 4 and not with the
/// table of RINEX 3: 400.
pub const VERSION_4_FIRST: u32 = 400;

/// Whether convbin takes the code for a RINEX version of 3.00 to 3.99: the digit of the
/// code table is at most `version - 300`. From 4.00 RTKLIB-EX reads another table; that
/// rule is not here, so a version of `VERSION_4_FIRST` or more panics and does not give a
/// wrong answer, as `rinex2_slot` does above 299.
pub fn version_3_takes(version: u32, system: System, code: Code) -> bool {
    assert!(
        version < VERSION_4_FIRST,
        "setopt_obstype: only the version 3 rule is ported"
    );
    let last = version.checked_sub(VERSION_3_FIRST);
    match (version_3_digit(system, code), last) {
        (Some(digit), Some(last)) => digit <= last,
        _ => false,
    }
}

/// The slot that a 3.04 header type takes: the version 3 rule of RTKLIB-EX, without the
/// mask (it never skips: convbin sets every mask to `1`). The first slot whose RINEX code
/// equals the type without its first letter wins; an empty slot is skipped.
pub fn rinex3_slot(codes: &[Option<Code>; SLOTS], rinex_type: &str) -> Option<usize> {
    let wanted = rinex_type.get(1..)?;
    codes
        .iter()
        .position(|slot| slot.is_some_and(|code| code.rinex() == wanted))
}

/// The value of one kind of a signal, as C holds it: `None` when the value is not there
/// or is 0.0, because C writes 0.0 for a missing value and treats it as none. The kind is
/// the first letter of a header type: `C` and `P` give the pseudorange, `L` the phase,
/// `D` the Doppler and `S` the signal strength; another letter gives `None`. The one
/// owner of this rule for the 2.11 and the 3.04 local tests.
pub fn signal_kind_value(signal: &SignalObs, kind: char) -> Option<f64> {
    let value = match kind {
        'C' | 'P' => signal.pseudorange,
        'L' => signal.phase,
        'D' => signal.doppler,
        'S' => signal.snr,
        _ => None,
    };
    value.filter(|value| *value != 0.0)
}

/// Whether a printed value is the value that C prints: the remainder of `x` by 1e9
/// differs from `p` by at most `print_bound(VALUE_DECIMALS)` (3 decimals in 14 columns).
/// The one owner of this compare, as `nav_value_matches` is for the navigation values.
pub fn printed_value_matches(value: f64, printed: f64) -> bool {
    (value % OBS_MODULUS - printed).abs() <= print_bound(VALUE_DECIMALS)
}

/// The LLI digit that C prints in a field: only a phase field (`L`) passes the LLI of its
/// signal, `lli & LLI_MASK`; `C`, `P`, `D` and `S` pass -1, so a blank; a value of 0 is a
/// blank too. `None` is a blank. The one owner of this rule.
pub fn printed_lli(signal: Option<&SignalObs>, kind: char) -> Option<u8> {
    signal
        .filter(|_| kind == 'L')
        .map(|signal| signal.lli & LLI_MASK)
        .filter(|lli| *lli != 0)
}

/// The observation types that the scan pass of convbin gives for each system, for the
/// version 3.04: the scan over every given epoch (the scan is its own pass, it does not
/// skip an epoch for its time), then the choice of the types.
///
/// A code is listed for a system the first time a satellite has it in a slot, and a kind
/// bit is set when the value of that kind is not 0.0. Then the code is skipped when it
/// has no frequency index (a code with a slot always has one) or `version_3_takes` is
/// false; each kind with its bit gives a type; a `C` type of a codeless code (`N`) is
/// skipped (no code of the decoder has it). The systems are in the order of `SYSCODES`,
/// and a system with no type is not in the result.
///
/// Not here, because not reachable: the limit of 32 codes, the limit of the number of
/// types, the frequency bit check and the sort of the types (it decides only the order of
/// the types, which the local test does not compare).
pub fn scanned_types_304(epochs: &[ObsEpoch]) -> Vec<(System, BTreeSet<String>)> {
    // For each system, the codes in the order of first sight with their kind bits.
    let mut seen: Vec<(System, Code, u8)> = Vec::new();
    for sat in epochs.iter().flat_map(|epoch| &epoch.satellites) {
        let system = sat.satellite.system();
        let (slots, _) = c_slots(system, &sat.signals);
        for signal in slots.into_iter().flatten().map(|index| &sat.signals[index]) {
            let position = match seen
                .iter()
                .position(|(s, code, _)| *s == system && *code == signal.code)
            {
                Some(position) => position,
                None => {
                    seen.push((system, signal.code, 0));
                    seen.len() - 1
                }
            };
            for (bit, kind) in TYPE_KINDS.into_iter().enumerate() {
                if signal_kind_value(signal, kind).is_some() {
                    seen[position].2 |= 1 << bit;
                }
            }
        }
    }
    let mut result = Vec::new();
    for system in SYSCODES.chars().filter_map(System::from_letter) {
        let mut types = BTreeSet::new();
        for (_, code, bits) in seen.iter().filter(|(s, _, _)| *s == system) {
            if code.frequency_index(system).is_none()
                || !version_3_takes(RINEX_VERSION_304, system, *code)
            {
                continue;
            }
            for (bit, kind) in TYPE_KINDS.into_iter().enumerate() {
                let codeless = kind == 'C' && code.rinex().as_bytes().get(1) == Some(&b'N');
                if bits & (1 << bit) != 0 && !codeless {
                    types.insert(format!("{kind}{}", code.rinex()));
                }
            }
        }
        if !types.is_empty() {
            result.push((system, types));
        }
    }
    result
}

/// The epochs that convbin writes into the 3.04 observation file, and the number of
/// satellites with two signals in one slot (K1), as `written_epochs`. The filter of step
/// 4: the list of the system of the satellite (`types` holds the header lists, each system
/// once) has a type that gives a slot (`rinex3_slot`). A system with no list keeps no
/// satellite.
pub fn written_epochs_304(
    epochs: &[ObsEpoch],
    types: &[(System, Vec<String>)],
) -> (Vec<WrittenEpoch>, usize) {
    written_epochs_where(epochs, |sat| {
        let codes = slot_codes(&sat.slots);
        types.iter().any(|(system, list)| {
            *system == sat.satellite.system()
                && list
                    .iter()
                    .any(|rinex_type| rinex3_slot(&codes, rinex_type).is_some())
        })
    })
}

/// Rules H2 to H5: the written epochs of `written_epochs_304` against the 3.04 observation
/// file `obs` of C. H2: the set of the header types of each system equals the set that the
/// scan `scanned` gives (the order of the types is not compared). H3: the same satellites in
/// the same order, and the time. H4: the value of each field. H5: the LLI digit and the blank
/// deviation. The one owner of this compare, for the local test of the UBX decoder and the
/// test of the RTCM 3 decoder; each assert message starts with its id, so search the id
/// in this function.
pub fn compare_observations_304(
    written: &[WrittenEpoch],
    obs: &Obs304Text,
    scanned: &[(System, BTreeSet<String>)],
) {
    // H2 types: the set of the header types of each system equals the set that the scan
    // of the decoder gives.
    let same_types = SYSCODES
        .chars()
        .filter_map(System::from_letter)
        .all(|system| {
            let header: BTreeSet<&str> = obs.types_of(system).iter().map(String::as_str).collect();
            let scan: BTreeSet<&str> = scanned
                .iter()
                .filter(|(listed, _)| *listed == system)
                .flat_map(|(_, set)| set.iter().map(String::as_str))
                .collect();
            header == scan
        });
    assert!(same_types, "H2A the types of each system");

    for (written_epoch, epoch_text) in written.iter().zip(&obs.epochs) {
        // H3 the same satellites in the same order, and the time.
        let same_satellites = written_epoch
            .satellites
            .iter()
            .map(|sat| sat.satellite)
            .eq(epoch_text.satellites.iter().copied());
        assert!(same_satellites, "H3A the satellites and their order");
        let text_time = Time::from_calendar(CalendarFields::from_raw(epoch_text.calendar));
        assert!(text_time.is_ok(), "H3B the time of the file is a time");
        let time_difference = written_epoch.time - text_time.unwrap_or(written_epoch.time);
        assert!(
            time_difference.abs() <= print_bound(SECOND_DECIMALS),
            "H3C the epoch time"
        );

        for (sat, fields) in written_epoch.satellites.iter().zip(&epoch_text.fields) {
            let codes = slot_codes(&sat.slots);
            let types = obs.types_of(sat.satellite.system());
            for (rinex_type, field) in types.iter().zip(fields) {
                // H4 the value of the field: the kind of the signal in the slot of the type.
                let kind = rinex_type.chars().next().unwrap_or('?');
                let slot = rinex3_slot(&codes, rinex_type);
                let signal = slot.and_then(|index| sat.slots[index].as_ref());
                let value = signal.and_then(|signal| signal_kind_value(signal, kind));
                assert!(
                    value.is_some() == field.value.is_some(),
                    "H4A the field is blank exactly when there is no value"
                );
                if let (Some(value), Some(printed)) = (value, field.value) {
                    assert!(
                        printed_value_matches(value, printed),
                        "H4B the value of the field"
                    );
                }

                // H5 the LLI digit of a phase field and the blank deviation.
                let expected_lli = printed_lli(signal, kind);
                assert!(field.lli == expected_lli, "H5A the LLI digit");
                assert!(field.deviation_blank, "H5B the deviation column is blank");
            }
        }
    }
}

// ---------------------------------------------------------------------------------
// The parser of the 3.04 observation file
// ---------------------------------------------------------------------------------

/// Width of the system letter and the blanks before the count of a type list: the letter,
/// 2 blanks, then the count in columns 4 to 6.
const SYSTEM_LETTER_END: usize = 3;
/// The end (counted from 0) of the count of a type list line, and the start of the first
/// type field: 6 columns.
const TYPE_LIST_START: usize = 6;
/// The width of one type of a list with its blank before: 4 columns.
const TYPE_FIELD_WIDTH: usize = 4;
/// Types on one line of a list: 13 (RTKLIB-EX value).
const TYPES_PER_LIST_LINE: usize = 13;
/// The text of the first 9 columns of the version line: 3.04 in a field of 9 columns.
const VERSION_TEXT_304: &str = "     3.04";
/// The label of the version line.
const VERSION_LABEL: &str = "RINEX VERSION / TYPE";
/// The label of a type list line.
const TYPE_LIST_LABEL: &str = "SYS / # / OBS TYPES";
/// The label of the end of the header.
pub const END_LABEL: &str = "END OF HEADER";
/// The width of the epoch line of a 3.04 file: 56 columns (35 of fields, then 21 blanks
/// after the count).
const EPOCH_304_WIDTH: usize = 56;
/// The columns (counted from 0) of the epoch line (template (c)) that are blank before
/// the count: the 5 blanks between the date and time fields, the one after `>` and the 2
/// blanks after the second.
const EPOCH_304_BLANK_AT: [usize; 8] = [1, 6, 9, 12, 15, 18, 29, 30];
/// The start column (counted from 0) of the year, month, day, hour and minute of the epoch
/// line, and their widths (4 for the year, 2 for the others).
const EPOCH_304_FIELDS_AT: [(usize, usize); 5] = [(2, 4), (7, 2), (10, 2), (13, 2), (16, 2)];
/// The columns (counted from 0) of the second (10 columns, 7 decimals), the event flag
/// and the count (3 columns) of the epoch line.
const EPOCH_304_SECOND: std::ops::Range<usize> = 19..29;
const EPOCH_304_FLAG_AT: usize = 31;
const EPOCH_304_COUNT: std::ops::Range<usize> = 32..35;
/// The columns (counted from 0) after the count: the 21 blanks.
const EPOCH_304_TAIL_AT: usize = 35;

/// The type lists of a 3.04 header: for each system with a list, its types.
pub type TypeLists = Vec<(System, Vec<String>)>;

/// The parsed 3.04 observation file.
pub struct Obs304Text {
    /// The type lists of the header lines `SYS / # / OBS TYPES`, in the order of the file.
    pub types: Vec<(System, Vec<String>)>,
    pub epochs: Vec<EpochText>,
    /// The time mark records (rule W8): for each, in the order of the file, the number of
    /// epochs before it. They are checked and skipped; they are no epoch.
    pub marks: Vec<usize>,
}

impl Obs304Text {
    /// The types of a system; empty when the system has no list.
    pub fn types_of(&self, system: System) -> &[String] {
        types_of(&self.types, system)
    }
}

/// The list of a system in a list of lists; empty when there is none.
fn types_of(lists: &[(System, Vec<String>)], system: System) -> &[String] {
    lists
        .iter()
        .find(|(listed, _)| *listed == system)
        .map_or(&[], |(_, types)| types.as_slice())
}

/// Rule W1: the version line.
fn parse_version_304(lines: &[&str]) -> Result<(), String> {
    let Some(line) = lines.first() else {
        return Err(fail("W1", 1, "the file has no line"));
    };
    if !line
        .get(LABEL_AT..)
        .is_some_and(|label| label.starts_with(VERSION_LABEL))
    {
        return Err(fail("W1", 1, "line 1 has no version label"));
    }
    if !line.starts_with(VERSION_TEXT_304) {
        return Err(fail("W1", 1, "the version is not 3.04"));
    }
    Ok(())
}

/// Rule W2: the types of one line of a list. The line has `expected` types, each in a
/// field of 4 columns with a blank before, then blanks up to the label.
fn parse_type_line(body: &str, expected: usize, number: usize) -> Result<Vec<String>, String> {
    let mut types = Vec::with_capacity(expected);
    for k in 0..expected {
        let at = TYPE_LIST_START + TYPE_FIELD_WIDTH * k;
        let Some(field) = body.get(at..at + TYPE_FIELD_WIDTH) else {
            return Err(fail(
                "W2",
                number,
                "the line has fewer types than it should",
            ));
        };
        if field.bytes().all(|byte| byte == b' ') {
            return Err(fail(
                "W2",
                number,
                "the line has fewer types than it should",
            ));
        }
        let Some(name) = field.strip_prefix(' ') else {
            return Err(fail("W2", number, "a type is not in its columns"));
        };
        let mut chars = name.chars();
        let valid = matches!(
            (chars.next(), chars.next(), chars.next()),
            (Some(kind), Some(digit), Some(letter))
                if TYPE_KINDS.contains(&kind) && digit.is_ascii_digit()
                    && letter.is_ascii_uppercase()
        );
        if !valid {
            return Err(fail(
                "W2",
                number,
                "a type is not a kind, a digit and an upper case letter",
            ));
        }
        types.push(name.to_string());
    }
    let end = TYPE_LIST_START + TYPE_FIELD_WIDTH * expected;
    if !body[end.min(body.len())..].bytes().all(|byte| byte == b' ') {
        return Err(fail("W2", number, "the line has more types than it should"));
    }
    Ok(types)
}

/// Rules W2 and W3: the type lists and the end of the header. Returns the lists and the
/// index of the first line after the header.
fn parse_header_304(lines: &[&str]) -> Result<(TypeLists, usize), String> {
    let mut lists: TypeLists = Vec::new();
    // The declared count of the last list.
    let mut declared = 0;
    for (index, line) in lines.iter().enumerate().skip(1) {
        let number = index + 1;
        let label = line.get(LABEL_AT..).unwrap_or("");
        let missing = declared - lists.last().map_or(declared, |(_, types)| types.len());
        if label.starts_with(END_LABEL) {
            if missing > 0 {
                return Err(fail(
                    "W3",
                    number,
                    "a type list is open at the end of the header",
                ));
            }
            if lists.is_empty() {
                return Err(fail(
                    "W3",
                    number,
                    "no type list before the end of the header",
                ));
            }
            return Ok((lists, index + 1));
        }
        if !label.starts_with(TYPE_LIST_LABEL) {
            continue;
        }
        let body = &line[..LABEL_AT];
        let continuation = body.starts_with(' ');
        if continuation {
            if missing == 0 {
                return Err(fail(
                    "W2",
                    number,
                    "a continuation line has no open type list",
                ));
            }
            if !body[..TYPE_LIST_START].bytes().all(|byte| byte == b' ') {
                return Err(fail(
                    "W2",
                    number,
                    "a continuation line does not start with 6 blanks",
                ));
            }
        } else {
            if missing > 0 {
                return Err(fail(
                    "W2",
                    number,
                    "a type list starts while another list is open",
                ));
            }
            let Some(system) = body
                .chars()
                .next()
                .filter(|letter| SYSCODES.contains(*letter))
                .and_then(System::from_letter)
            else {
                return Err(fail(
                    "W2",
                    number,
                    "the system letter is not one of the file",
                ));
            };
            if !body[1..SYSTEM_LETTER_END].bytes().all(|byte| byte == b' ') {
                return Err(fail(
                    "W2",
                    number,
                    "columns 2 and 3 of a list start are not blank",
                ));
            }
            let Some(count) =
                padded_count(&body[SYSTEM_LETTER_END..TYPE_LIST_START]).filter(|n| *n >= 1)
            else {
                return Err(fail(
                    "W2",
                    number,
                    "the type count is not a number of 1 or more",
                ));
            };
            if lists.iter().any(|(listed, _)| *listed == system) {
                return Err(fail("W2", number, "the system already has a type list"));
            }
            let order = |system: System| SYSCODES.find(system.letter());
            if lists
                .last()
                .is_some_and(|(last, _)| order(system) < order(*last))
            {
                return Err(fail(
                    "W2",
                    number,
                    "the system is out of the order of the lists",
                ));
            }
            lists.push((system, Vec::new()));
            declared = count;
        }
        let missing = declared - lists.last().map_or(0, |(_, types)| types.len());
        let on_line = missing.min(TYPES_PER_LIST_LINE);
        let types = parse_type_line(body, on_line, number)?;
        let Some((_, list)) = lists.last_mut() else {
            return Err(fail(
                "W2",
                number,
                "a continuation line has no open type list",
            ));
        };
        for name in types {
            if list.contains(&name) {
                return Err(fail("W2", number, "a type is listed twice"));
            }
            list.push(name);
        }
    }
    Err(fail("W3", lines.len(), "no END OF HEADER"))
}

/// Rules W4 and W5: the epoch line (template (c)) up to the count of the satellites.
fn parse_epoch_head_304(line: &str, number: usize) -> Result<EpochHead, String> {
    let bytes = line.as_bytes();
    if bytes.len() != EPOCH_304_WIDTH {
        return Err(fail("W4", number, "the epoch line is not 56 columns"));
    }
    if bytes[0] != b'>' {
        return Err(fail("W4", number, "the epoch line does not start with >"));
    }
    let blank = EPOCH_304_BLANK_AT
        .iter()
        .copied()
        .chain(EPOCH_304_TAIL_AT..EPOCH_304_WIDTH);
    if blank.into_iter().any(|at| bytes[at] != b' ') {
        return Err(fail("W4", number, "a separator column is not blank"));
    }
    let mut values = [0.0; 6];
    for (value, (start, width)) in values.iter_mut().zip(EPOCH_304_FIELDS_AT) {
        let Some(parsed) = digits(&line[start..start + width]) else {
            return Err(fail("W4", number, "a date or time field is not all digits"));
        };
        *value = parsed as f64;
    }
    let Some(second) = second_field(&line[EPOCH_304_SECOND]) else {
        return Err(fail("W4", number, "the second is not dd.ddddddd"));
    };
    values[5] = second;
    let [_, month, day, hour, minute, _] = values;
    if !is_calendar_time(month, day, hour, minute, second) {
        return Err(fail("W4", number, "the time is not a calendar time"));
    }
    if bytes[EPOCH_304_FLAG_AT] != b'0' {
        return Err(fail("W5", number, "the event flag is not 0"));
    }
    let Some(count) = padded_count(&line[EPOCH_304_COUNT]).filter(|count| *count >= 1) else {
        return Err(fail(
            "W4",
            number,
            "the satellite count is not a number of 1 or more",
        ));
    };
    Ok(EpochHead {
        calendar: values,
        count,
    })
}

/// The blank columns of the time mark line of 3.04: the one after `>`, the 3 blanks
/// between the date and time fields (the second has its own blank padding) and the 2
/// after the second.
const MARK_304_BLANK_AT: [usize; 7] = [1, 6, 9, 12, 15, 29, 30];
/// The columns (counted from 0) of the second of that line, and its width in all.
const MARK_304_SECOND: std::ops::Range<usize> = 18..29;
const MARK_304_WIDTH: usize = 35;

/// Rule W8: a time mark record of 3.04 at `index`: the mark line of 35 columns, then the
/// comment line for a count of 1. Returns the next line index.
fn parse_time_mark_304(lines: &[&str], index: usize) -> Result<usize, String> {
    let number = index + 1;
    let line = lines[index];
    let bytes = line.as_bytes();
    if bytes.len() != MARK_304_WIDTH {
        return Err(fail("W8", number, "the time mark line is not 35 columns"));
    }
    if MARK_304_BLANK_AT.iter().any(|&at| bytes[at] != b' ') {
        return Err(fail("W8", number, "a separator column is not blank"));
    }
    let mut values = [0.0; 5];
    for (value, (start, width)) in values.iter_mut().zip(EPOCH_304_FIELDS_AT) {
        let Some(parsed) = digits(&line[start..start + width]) else {
            return Err(fail("W8", number, "a date or time field is not all digits"));
        };
        *value = parsed as f64;
    }
    let Some(second) = mark_second(&line[MARK_304_SECOND]) else {
        return Err(fail(
            "W8",
            number,
            "the second is not d.ddddddd or dd.ddddddd",
        ));
    };
    let [_, month, day, hour, minute] = values;
    if !is_mark_time(month, day, hour, minute, second) {
        return Err(fail("W8", number, "the time is not a calendar time"));
    }
    match mark_count(&line[EPOCH_304_COUNT]) {
        Some(0) => Ok(index + 1),
        Some(_) if lines.get(index + 1).copied() == Some(mark_comment_line().as_str()) => {
            Ok(index + 2)
        }
        Some(_) => Err(fail(
            "W8",
            number,
            "the comment line of the mark is missing",
        )),
        None => Err(fail("W8", number, "the count is not 0 or 1")),
    }
}

/// Rules W6 and W7: the record lines of one epoch (template (d)). Returns the epoch and
/// the next line index.
fn parse_records_304(
    lines: &[&str],
    first: usize,
    head: EpochHead,
    lists: &[(System, Vec<String>)],
) -> Result<(EpochText, usize), String> {
    let count = head.count;
    let mut satellites = Vec::with_capacity(count);
    let mut fields = Vec::with_capacity(count);
    for index in first..first + count {
        let number = index + 1;
        let Some(line) = lines.get(index) else {
            return Err(fail("W6", number, "the file ends inside the record lines"));
        };
        let Some(satellite) = line.get(..CODE_WIDTH).and_then(satellite_code) else {
            return Err(fail(
                "W6",
                number,
                "a record line does not start with a satellite code",
            ));
        };
        let list = types_of(lists, satellite.system());
        if list.is_empty() {
            return Err(fail(
                "W6",
                number,
                "the system of a record line has no type list",
            ));
        }
        if line.len() != CODE_WIDTH + FIELD_WIDTH * list.len() {
            return Err(fail(
                "W6",
                number,
                "a record line has another number of columns",
            ));
        }
        let mut record = Vec::with_capacity(list.len());
        for chunk in 0..list.len() {
            let at = CODE_WIDTH + chunk * FIELD_WIDTH;
            let Some(field) = parse_field(&line[at..at + FIELD_WIDTH]) else {
                return Err(fail(
                    "W7",
                    number,
                    "a field is not a value, an LLI and a deviation",
                ));
            };
            record.push(field);
        }
        satellites.push(satellite);
        fields.push(record);
    }
    let epoch = EpochText {
        calendar: head.calendar,
        satellites,
        fields,
    };
    Ok((epoch, first + count))
}

/// Parses a 3.04 observation file as convbin writes it (templates (b), (c) and (d) of
/// section 10 of `testdata/reference/commands.txt`).
///
/// * V1 bytes and line ends (the same rule as `parse_obs_211`); W1 the version line;
///   W2 the type lists; W3 the end of the header;
/// * W4 the epoch line; W5 the event flag; W6 the record lines; W7 the fields; W8 a time
///   mark record.
///
/// The error text starts with the rule id and names the line number.
pub fn parse_obs_304(text: &str) -> Result<Obs304Text, String> {
    let lines = split_lines(text)?;
    parse_version_304(&lines)?;
    let (types, mut index) = parse_header_304(&lines)?;
    let mut epochs = Vec::new();
    let mut marks = Vec::new();
    while index < lines.len() {
        let bytes = lines[index].as_bytes();
        if bytes.first() == Some(&b'>') && bytes.get(EPOCH_304_FLAG_AT) == Some(&MARK_FLAG) {
            index = parse_time_mark_304(&lines, index)?;
            marks.push(epochs.len());
            continue;
        }
        let head = parse_epoch_head_304(lines[index], index + 1)?;
        let (epoch, next) = parse_records_304(&lines, index + 1, head, &types)?;
        index = next;
        epochs.push(epoch);
    }
    Ok(Obs304Text {
        types,
        epochs,
        marks,
    })
}

/// Reads and parses a 3.04 observation file. Panics as `read_obs_211` does, with the rule
/// ids V1 and W1 to W8 on lines of their own.
pub fn read_obs_304(path: &Path) -> Obs304Text {
    let bytes = read_bytes(path, "3.04 observation file");
    let text = ascii_text(bytes, path, "3.04 observation file");
    match parse_obs_304(&text) {
        Ok(parsed) => parsed,
        // The rule id is the first word of the error text.
        Err(error) => match error.split(' ').next().unwrap_or_default() {
            "V1" => rule_panic("3.04 observation file", path, &error),
            "W1" => rule_panic("3.04 observation file", path, &error),
            "W2" => rule_panic("3.04 observation file", path, &error),
            "W3" => rule_panic("3.04 observation file", path, &error),
            "W4" => rule_panic("3.04 observation file", path, &error),
            "W5" => rule_panic("3.04 observation file", path, &error),
            "W6" => rule_panic("3.04 observation file", path, &error),
            "W7" => rule_panic("3.04 observation file", path, &error),
            "W8" => rule_panic("3.04 observation file", path, &error),
            _ => rule_panic("3.04 observation file", path, &error),
        },
    }
}

// ---------------------------------------------------------------------------------
// The stored C files and the run date
// ---------------------------------------------------------------------------------

/// First column (0-based) of run date in line `PGM / RUN BY / DATE`: three fields of 20
/// columns.
pub const RUN_DATE_START: usize = 40;

/// Width of run date field: 20 columns.
pub const RUN_DATE_WIDTH: usize = 20;

/// Width of date text `yyyymmdd hhmmss UTC`.
pub const RUN_DATE_TEXT_WIDTH: usize = 19;

/// Label of program line.
pub const PROGRAM_LABEL: &str = "PGM / RUN BY / DATE";

/// Path of a stored C file under `testdata/reference`.
pub fn stored(name: &str) -> PathBuf {
    testdata("reference").join(name)
}

/// Text of a stored C file.
pub fn stored_text(name: &str) -> String {
    std::fs::read_to_string(stored(name)).expect("stored C file")
}

/// Replaces input COMMENT lines only; all other stored C header fields stay.
pub fn with_input_comments(stored: &str, inputs: &[&str]) -> String {
    let line = stored
        .lines()
        .find(|line| line.starts_with("log: "))
        .expect("input comment");
    let comments: String = inputs
        .iter()
        .map(|input| format!("{}\n", l80(&format!("log: {input}"), "COMMENT")))
        .collect();
    stored.replacen(&format!("{line}\n"), &comments, 1)
}

/// Aligned C u4 split oracle: whole observation records with retained C XYZ line,
/// whole navigation header with records 10-18. Source: "UBX file fragments and
/// rejected frames" in `testdata/reference/commands.txt`. Existing bounds apply.
pub fn ubx_u4_split_files() -> (String, String) {
    let obs = stored_text("ubx_20080526_u4.obs");
    let xyz = stored_text("ubx_20080526_u4_split_xyz.txt");
    assert_eq!(xyz.len(), 81, "C XYZ line includes LF");
    assert_eq!(xyz.lines().count(), 1, "single C XYZ line");
    let line = obs
        .lines()
        .find(|line| line.contains(APPROX_POSITION_LABEL))
        .unwrap();
    let obs = obs.replacen(&format!("{line}\n"), &xyz, 1);
    let nav = stored_text("ubx_20080526_u4.nav");
    let (header, records) = header_and_records(&nav).expect("C u4 navigation header");
    // C aligned split keeps last nine of whole u4's 18 eight-line GPS records.
    const WHOLE_RECORDS: usize = 18;
    const FIRST_SPLIT_RECORD: usize = 10;
    assert_eq!(records.len(), WHOLE_RECORDS * NAV_RECORD_LINES);
    let nav = header
        .into_iter()
        .chain(
            records
                .into_iter()
                .skip((FIRST_SPLIT_RECORD - 1) * NAV_RECORD_LINES),
        )
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    (obs, nav)
}

/// Public-log transformations of "UBX file fragments and rejected frames" in
/// `testdata/reference/commands.txt`. `selected` is complete-frame metadata only.
pub struct UbxFramingCase {
    pub name: &'static str,
    pub pieces: Vec<Vec<u8>>,
    pub selected: &'static [usize],
    pub intact: bool,
}

/// Exact contiguous cuts or listed controlled damage; no measurements are made here.
pub fn ubx_framing_cases(bytes: &[u8]) -> Vec<UbxFramingCase> {
    let cuts: &[(&str, &[usize], &[usize])] = &[
        ("whole", &[], &[0]),
        ("boundary", &[131072], &[0, 1]),
        ("split", &[130800], &[0, 1]),
        ("first", &[1], &[1]),
        ("first_100", &[100], &[1]),
        ("first_three", &[100, 175], &[2]),
        ("center_three", &[130800, 130825], &[0, 2]),
        ("complete_first", &[280], &[0, 1]),
        ("empty_middle", &[100, 100], &[2]),
    ];
    let mut cases: Vec<_> = cuts
        .iter()
        .map(|&(name, cuts, selected)| UbxFramingCase {
            name,
            pieces: ubx_fragments(bytes, cuts),
            selected,
            intact: true,
        })
        .collect();
    let mut checksum = bytes.to_vec();
    assert_eq!(checksum[130660], 0, "public false-candidate length byte");
    checksum[130660] = 1;
    cases.push(UbxFramingCase {
        name: "bad_checksum",
        pieces: vec![checksum],
        selected: &[0],
        intact: false,
    });
    cases.push(UbxFramingCase {
        name: "bad_length",
        pieces: vec![[&bytes[..130705], &[0xb5, 0x62, 1, 2], &bytes[130705..]].concat()],
        selected: &[0],
        intact: false,
    });
    cases
}

/// Contiguous pieces; repeated cuts keep empty intermediate sources.
pub fn ubx_fragments(bytes: &[u8], cuts: &[usize]) -> Vec<Vec<u8>> {
    let edges: Vec<_> = std::iter::once(0)
        .chain(cuts.iter().copied())
        .chain(std::iter::once(bytes.len()))
        .collect();
    edges
        .windows(2)
        .map(|w| bytes[w[0]..w[1]].to_vec())
        .collect()
}

/// Whether line is program line.
pub fn is_program_line(line: &str) -> bool {
    line.get(LABEL_AT..)
        .is_some_and(|label| label.starts_with(PROGRAM_LABEL))
}

/// Text with the 20 columns of run date removed from program line (section 10 of
/// `commands.txt`): the exception for the run date, which differs by nature (it is the
/// time of the run).
pub fn without_run_date(text: &str) -> Vec<String> {
    text.split('\n')
        .map(|line| {
            if is_program_line(line) {
                let mut kept = line.to_string();
                kept.replace_range(RUN_DATE_START..RUN_DATE_START + RUN_DATE_WIDTH, "");
                kept
            } else {
                line.to_string()
            }
        })
        .collect()
}

/// Asserts equal lines; first difference of public data is printed.
pub fn assert_same_text(name: &str, written: &str, stored: &str) {
    let left = without_run_date(written);
    let right = without_run_date(stored);
    for (index, (a, b)) in left.iter().zip(&right).enumerate() {
        assert_eq!(a, b, "{name}: line {} differs", index + 1);
    }
    assert_eq!(left.len(), right.len(), "{name}: number of lines");
}

// ---------------------------------------------------------------------------------
// The header of a converter file
// ---------------------------------------------------------------------------------

/// An input of the converter that is a file. `name` is the text that the header comment
/// `log: ...` shows (the path that the C run was given).
pub struct FileInput {
    pub name: String,
    pub path: PathBuf,
}

impl ConvertInput for FileInput {
    fn name(&self) -> &str {
        &self.name
    }

    fn open(&self) -> io::Result<Box<dyn Read + '_>> {
        Ok(Box::new(File::open(&self.path)?))
    }
}

/// The program text of the stored C files (program name, version and patch level).
pub const PROGRAM: &str = "CONVBIN EX 2.5.1";

/// A time of the public log, GPS time (`-ts` and `-te` are read as GPS time).
pub fn at(hour: f64, minute: f64, second: f64) -> Time {
    Time::from_calendar(CalendarFields::from_raw([
        2008.0, 5.0, 26.0, hour, minute, second,
    ]))
    .unwrap()
}

/// The options of every run: `-od -os -oi`, the program text of `convbin`.
pub fn run_options(version: u16) -> ConvertOptions {
    let mut options = ConvertOptions::default();
    options.version = version;
    options.program = PROGRAM.to_string();
    options.kinds = ObsKinds::new(true, true, true, true);
    options.ionosphere = true;
    options
}

/// What pass 2 wrote.
pub struct Written {
    pub observation: String,
    /// The text of each navigation output, in the order of the kinds.
    pub navigation: Vec<String>,
    /// The text of the SBAS message log; `None` when no log was given.
    pub log: Option<String>,
    pub counts: WriteCounts,
}

/// Pass 1 and pass 2 for the inputs, with one output for each navigation kind and the
/// SBAS message log when `with_log` is set.
pub fn written_files_of(
    inputs: &[&dyn ConvertInput],
    format: InputFormat,
    options: &ConvertOptions,
    kinds: &[NavFileKind],
    with_log: bool,
) -> Written {
    let result = scan(inputs, format, options).expect("scan");
    let mut obs = Vec::new();
    let mut navs: Vec<Vec<u8>> = kinds.iter().map(|_| Vec::new()).collect();
    let mut sbas_log = Vec::new();
    let mut outputs = RinexOutputs::new();
    outputs.observation = Some(&mut obs);
    for (kind, nav) in kinds.iter().zip(navs.iter_mut()) {
        outputs.navigation.push((*kind, nav));
    }
    if with_log {
        outputs.sbas_log = Some(&mut sbas_log);
    }
    let counts = write_rinex(inputs, &result, &mut outputs).expect("write");
    drop(outputs);
    let text = |bytes| String::from_utf8(bytes).expect("text");
    Written {
        observation: text(obs),
        navigation: navs.into_iter().map(text).collect(),
        log: with_log.then(|| text(sbas_log)),
        counts,
    }
}

/// The line of a text, from 1, for a failure message of public data.
pub fn line_of(text: &str, number: usize) -> &str {
    number
        .checked_sub(1)
        .and_then(|index| text.split('\n').nth(index))
        .unwrap_or("")
}

/// The number of the first line where two texts differ, from 1, or `None` when they are
/// equal line by line and in length (the SBAS message log has no run date, so it is equal
/// byte for byte). `Some(0)` when the lines are equal and the lengths differ.
pub fn log_difference(log: &str, c_log: &str) -> Option<usize> {
    let lines = log.lines().count().max(c_log.lines().count());
    (1..=lines)
        .find(|line| line_of(log, *line) != line_of(c_log, *line))
        .or_else(|| (log.len() != c_log.len()).then_some(0))
}

/// An input over bytes in memory.
pub struct Bytes(pub Vec<u8>);

impl ConvertInput for Bytes {
    fn name(&self) -> &str {
        "cut.ubx"
    }

    fn open(&self) -> io::Result<Box<dyn Read + '_>> {
        Ok(Box::new(self.0.as_slice()))
    }
}

/// Label of the line with the approximate position.
pub const APPROX_POSITION_LABEL: &str = "APPROX POSITION XYZ";

/// Width of one value of the line `APPROX POSITION XYZ`: 14 columns, 4 decimals.
const APPROX_VALUE_WIDTH: usize = 14;

/// Number of values of that line.
const APPROX_VALUES: usize = 3;

/// Slack of the check of a value of that line, for the print step: two values printed
/// with 4 decimals that differ by one step differ by a little more than the step in
/// binary.
const APPROX_PRINT_SLACK: f64 = 1e-9;

/// The header lines of a file up to and including `END OF HEADER`.
fn header_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    for line in text.split('\n') {
        lines.push(line);
        if line
            .get(LABEL_AT..)
            .is_some_and(|rest| rest.starts_with(END_LABEL))
        {
            break;
        }
    }
    lines
}

/// The header lines that the comparison uses: up to and including `END OF HEADER`, with
/// the run date left out (see `without_run_date`).
fn compared_header(text: &str) -> Vec<String> {
    without_run_date(&header_lines(text).join("\n"))
}

/// The three values of a line `APPROX POSITION XYZ`; `None` when a value is missing or
/// does not parse.
fn approx_values(line: &str) -> Option<[f64; APPROX_VALUES]> {
    let mut values = [0.0; APPROX_VALUES];
    for (index, value) in values.iter_mut().enumerate() {
        let start = index * APPROX_VALUE_WIDTH;
        *value = line
            .get(start..start + APPROX_VALUE_WIDTH)?
            .trim()
            .parse()
            .ok()?;
    }
    Some(values)
}

/// The first difference of a written header from the header of a stored C file: the
/// number of the line (from 1; 0 for the number of lines) and a fixed text, or `None`
/// when they are equal. The run date of the line `PGM / RUN BY / DATE` is left out (see
/// `without_run_date`). The line `APPROX POSITION XYZ` is exact on the host of the stored
/// output (macOS on ARM64) in a release build, as the solution lines of the RTK checks
/// are. On any other host or in a debug build each value must be within `POSITION_BOUND`
/// of the stored one, the bound of the single point checks, because the last bits of the
/// math library can differ. A stored zero triplet keeps its exact line on every host
/// and build: a failed single point solution keeps the position. Every other
/// line is exact everywhere. The result holds no text and no value of either file,
/// so a local test can assert on it.
pub fn header_difference(written: &str, stored: &str) -> Option<(usize, &'static str)> {
    header_difference_with_position(written, stored, EXACT)
}

fn header_difference_with_position(
    written: &str,
    stored: &str,
    exact_position: bool,
) -> Option<(usize, &'static str)> {
    let left = compared_header(written);
    let right = compared_header(stored);
    if left.len() != right.len() {
        return Some((0, "number of header lines"));
    }
    for (index, (a, b)) in left.iter().zip(&right).enumerate() {
        let line = index + 1;
        let is_position = a
            .get(LABEL_AT..)
            .is_some_and(|rest| rest.starts_with(APPROX_POSITION_LABEL));
        if !is_position || exact_position {
            if a != b {
                return Some((line, "line differs"));
            }
            continue;
        }
        if a.get(LABEL_AT..) != b.get(LABEL_AT..) {
            return Some((line, "label differs"));
        }
        let (Some(p), Some(q)) = (approx_values(a), approx_values(b)) else {
            return Some((line, "approximate position does not parse"));
        };
        if q == [0.0; APPROX_VALUES] && a != b {
            return Some((line, "line differs"));
        }
        let bound = POSITION_BOUND + APPROX_PRINT_SLACK;
        if !p.iter().zip(&q).all(|(x, y)| (x - y).abs() <= bound) {
            return Some((line, "approximate position differs"));
        }
    }
    None
}

/// The lines of a file after `END OF HEADER`, and the number of the header lines.
fn record_lines(lines: &[String]) -> (usize, &[String]) {
    let end = lines
        .iter()
        .position(|line| {
            line.get(LABEL_AT..)
                .is_some_and(|rest| rest.starts_with(END_LABEL))
        })
        .map_or(lines.len(), |index| index + 1);
    (end, &lines[end..])
}

/// The records of the lines after the header of a 3.04 observation file: each starts with
/// a line that begins with `>`, followed by as many lines as its count (columns 32 to 34;
/// the satellites of an epoch, the comment line of a time mark). A flag 5 at column 31
/// marks a time mark record. `None` for a line that is no record start or a count that is
/// not a number or runs past the end.
fn records_304<'a>(lines: &[&'a str]) -> Option<Vec<(bool, Vec<&'a str>)>> {
    let mut records = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let bytes = line.as_bytes();
        if bytes.first() != Some(&b'>') {
            return None;
        }
        let count = padded_count(line.get(EPOCH_304_COUNT)?)?;
        let record = lines.get(index..index + 1 + count)?;
        records.push((
            bytes.get(EPOCH_304_FLAG_AT) == Some(&MARK_FLAG),
            record.to_vec(),
        ));
        index += 1 + count;
    }
    Some(records)
}

/// Lines of RINEX text, without empty piece after last LF, split at header end:
/// header lines (with `END OF HEADER`) and rest.
pub fn observation_body(text: &str) -> Option<&str> {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        offset += line.len();
        if line
            .get(LABEL_AT..)
            .is_some_and(|rest| rest.starts_with(END_LABEL))
        {
            return text.get(offset..);
        }
    }
    None
}

fn header_and_records(text: &str) -> Option<(Vec<&str>, Vec<&str>)> {
    let body = observation_body(text)?;
    let mut lines: Vec<&str> = text.split('\n').collect();
    lines.pop();
    let end = lines.len().checked_sub(body.lines().count())?;
    let records = lines.split_off(end);
    Some((lines, records))
}

/// Strict length-framed C bodies. Keys are opaque selectors, never computed from port.
pub fn parse_rtcm_case_bodies(text: &str) -> Option<BTreeMap<&str, &str>> {
    let prefix = "body_sha256\tbytes\n";
    let mut cursor = text.strip_prefix(prefix).map(|_| prefix.len())?;
    let mut previous = "";
    let mut values = BTreeMap::new();
    while cursor < text.len() {
        let end = cursor.checked_add(text.get(cursor..)?.find('\n')?)?;
        let (key, count) = text.get(cursor..end)?.split_once('\t')?;
        if key.len() != 64
            || !key
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || key <= previous
            || count.is_empty()
            || !count.bytes().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        let count = count.parse::<usize>().ok()?;
        cursor = end.checked_add(1)?;
        let end = cursor.checked_add(count)?;
        let body = text.get(cursor..end)?;
        if count == 0 || !body.ends_with('\n') {
            return None;
        }
        values.insert(key, body);
        previous = key;
        cursor = end;
    }
    Some(values)
}

/// Exact C bytes selected by body_sha256 in converter time/input tables.
pub fn rtcm_case_body(key: &str) -> String {
    if key == "2ebfe13b0e2f4f81fcf1cfa0c5d533fa4d47bcd9383045e8fcced2d79966a0bb" {
        return observation_body(&stored_text("testglo_head_no1020_304.obs"))
            .unwrap()
            .to_owned();
    }
    let text = stored_text("rtcm3_case_bodies.txt");
    let values = parse_rtcm_case_bodies(&text).expect("strict C body artifact");
    assert_eq!(values.len(), 9, "stored body block count");
    values.get(key).expect("stored C body key").to_string()
}

/// C table rows by field name; keeps one parser for both library and command tests.
pub fn rtcm_case_rows(name: &str) -> Vec<BTreeMap<String, String>> {
    let text = stored_text(name);
    let mut lines = text.lines();
    let fields: Vec<_> = lines.next().unwrap().split('\t').collect();
    assert_eq!(fields.iter().collect::<BTreeSet<_>>().len(), fields.len());
    lines
        .map(|line| {
            let values: Vec<_> = line.split('\t').collect();
            assert_eq!(fields.len(), values.len(), "C table field count");
            fields
                .iter()
                .zip(values)
                .map(|(key, value)| (key.to_string(), value.to_owned()))
                .collect()
        })
        .collect()
}

/// GPST/UTC calendar field text of the C tables; scale comes from named column.
pub fn rtcm_case_time(text: &str) -> Time {
    let fields: Vec<f64> = text
        .split(['/', ' ', ':'])
        .filter(|v| !v.is_empty())
        .map(|v| v.parse().unwrap())
        .collect();
    Time::from_calendar(CalendarFields::from_raw(fields.try_into().unwrap())).unwrap()
}

/// Canonical C inventory entry for one reference path, including absence and counts.
pub fn rtcm_reference_entry(name: &str) -> BTreeMap<String, String> {
    let path = format!("testdata/reference/{name}");
    rtcm_case_rows("convert_rtcm3_manifest.tsv")
        .into_iter()
        .find(|row| row["path"] == path)
        .expect("reference inventory entry")
}

/// Byte recipes of stored C input-call table, using public legacy epoch unchanged.
pub fn rtcm_input_call_inputs(case: &str) -> Vec<(String, Vec<u8>)> {
    let bytes = crate::common::read_bytes("rtcm/testglo_head_no1020.rtcm3");
    let frames = crate::common::read_rtcm3_frames(&bytes, 4096).0;
    let first: Vec<_> = frames
        .iter()
        .filter(|frame| matches!(frame.number(), 1004 | 1012))
        .take(2)
        .map(|frame| frame.to_bytes())
        .collect();
    let epoch = first.concat();
    let unknown = rtklib2_formats::rtcm3::Rtcm3Frame::from_payload(&[0xff, 0xf0])
        .unwrap()
        .to_bytes();
    let mut payload = vec![0; 400];
    payload[9..9 + epoch.len()].copy_from_slice(&epoch);
    let mut outer = rtklib2_formats::rtcm3::Rtcm3Frame::from_payload(&payload)
        .unwrap()
        .to_bytes();
    *outer.last_mut().unwrap() ^= 1;
    let parts = match case {
        "unknown_short" => vec![unknown],
        "positive_before_budget" => vec![[unknown.repeat(10), epoch].concat()],
        "partial_header_budget" => vec![[vec![0; 4095], epoch].concat()],
        "partial_payload_budget" => vec![[vec![0; 4076], epoch].concat()],
        "partial_crc_budget" => vec![[vec![0; 4096 - first[0].len() + 1], epoch].concat()],
        "crc_rewind_budget" => vec![[vec![0; 3900], outer].concat()],
        "false_mask_prefix" => vec![epoch[..5].to_vec(), epoch[5..].to_vec()],
        "cross_file_bad_crc" => vec![outer[..32].to_vec(), outer[32..].to_vec()],
        _ => panic!("unknown stored input case"),
    };
    parts
        .into_iter()
        .enumerate()
        .map(|(index, bytes)| {
            (
                format!("part_{}.rtcm3", char::from(b'a' + index as u8)),
                bytes,
            )
        })
        .collect()
}

/// Controlled frame-field edit; frame owner rebuilds length and CRC.
fn fixture_bits(bytes: &mut [u8], first: usize, width: usize, value: u64) {
    assert!(width <= 64 && first + width <= bytes.len() * 8);
    for bit in 0..width {
        let at = first + bit;
        let mask = 1 << (7 - at % 8);
        bytes[at / 8] = (bytes[at / 8] & !mask) | (((value >> (width - 1 - bit)) as u8 & 1) * mask);
    }
}

fn patched_rtcm(
    frame: &rtklib2_formats::rtcm3::Rtcm3Frame,
    fields: &[(usize, usize, u64)],
) -> Vec<u8> {
    let mut payload = frame.payload().to_vec();
    for &(bit, width, value) in fields {
        fixture_bits(&mut payload, bit - 24, width, value);
    }
    rtklib2_formats::rtcm3::Rtcm3Frame::from_payload(&payload)
        .unwrap()
        .to_bytes()
}

/// Station edge recipes of `commands.txt`; copied measurements, explicit metadata edits.
pub fn rtcm_station_case(case: &str) -> Vec<u8> {
    let frames = crate::common::read_rtcm3_frames(
        &crate::common::read_bytes("rtcm/station_handover.rtcm3"),
        4096,
    )
    .0;
    let epochs: Vec<_> = frames
        .iter()
        .filter(|frame| matches!(frame.number(), 1004 | 1012))
        .collect();
    let stations: Vec<_> = frames
        .iter()
        .filter(|frame| frame.number() == 1005)
        .step_by(2)
        .collect();
    let equipment = crate::common::read_rtcm3_frames(
        &crate::common::read_bytes("rtcm/str2str_station_a.rtcm3"),
        4096,
    )
    .0
    .into_iter()
    .find(|frame| frame.number() == 1033)
    .unwrap();
    let bias = crate::common::read_rtcm3_frames(
        &crate::common::read_bytes("rtcm/station_in_b.rtcm3"),
        4096,
    )
    .0
    .into_iter()
    .find(|frame| frame.number() == 1230)
    .unwrap();
    let mut result = Vec::new();
    for index in 0..6 {
        let id = [1, 1, 2, 2, 1, 1][index];
        let first = index % 2 == 0;
        let mut metadata = Vec::new();
        if case == "bias" {
            metadata = patched_rtcm(&bias, &[(36, 12, id)]);
        } else if matches!(case, "equipment" | "equipment_zero") {
            let mut payload = stations[index / 2].payload().to_vec();
            if case == "equipment_zero" {
                for bit in [34, 74, 114] {
                    fixture_bits(&mut payload, bit, 38, 0);
                }
            }
            payload.resize(payload.len() + 2, 0);
            fixture_bits(&mut payload, 0, 12, 1006);
            fixture_bits(&mut payload, 152, 16, 12345);
            metadata = rtklib2_formats::rtcm3::Rtcm3Frame::from_payload(&payload)
                .unwrap()
                .to_bytes();
            metadata.extend(patched_rtcm(&equipment, &[(36, 12, id)]));
        } else {
            assert!(matches!(case, "empty" | "late"));
        }
        if first && case != "late" {
            if case == "empty" {
                result.extend(stations[index / 2].to_bytes());
            } else {
                result.extend(&metadata);
            }
        }
        for frame in &epochs[index * 2..index * 2 + 2] {
            if case == "empty" && index == 2 {
                let mut payload = frame.payload()[..8].to_vec();
                fixture_bits(
                    &mut payload,
                    if frame.number() == 1004 { 55 } else { 52 },
                    5,
                    0,
                );
                result.extend(
                    rtklib2_formats::rtcm3::Rtcm3Frame::from_payload(&payload)
                        .unwrap()
                        .to_bytes(),
                );
            } else {
                result.extend(frame.to_bytes());
            }
        }
        if case == "late" {
            if matches!(index, 0 | 2) {
                result.extend(patched_rtcm(&bias, &[(36, 12, id)]));
            }
            if matches!(index, 1 | 4) {
                result.extend(stations[index / 2].to_bytes());
            }
        } else if first {
            if case == "empty" {
                result.extend(stations[index / 2].to_bytes());
            } else {
                result.extend(&metadata);
            }
        }
    }
    result
}

/// Verbatim header field and site-event extracts, same selection as stored C recipe.
pub fn rtcm_station_extract(text: &str) -> String {
    let body = observation_body(text).unwrap();
    let header = &text[..text.len() - body.len()];
    let labels = [
        "MARKER NAME",
        "MARKER NUMBER",
        "MARKER TYPE",
        "OBSERVER / AGENCY",
        "REC # / TYPE / VERS",
        "ANT # / TYPE",
        "APPROX POSITION XYZ",
        "ANTENNA: DELTA H/E/N",
    ];
    let mut kept = String::new();
    for line in header.split_inclusive('\n') {
        if line
            .get(60..)
            .is_some_and(|label| labels.contains(&label.trim()))
        {
            kept.push_str(line);
        }
    }
    let lines: Vec<_> = body.split_inclusive('\n').collect();
    for (index, line) in lines.iter().enumerate() {
        if *line == "                               3  6\n" {
            for line in lines.get(index..index + 7).unwrap() {
                kept.push_str(line);
            }
        }
    }
    kept
}

/// The 3.04 text `epochs` with the time mark records of the 3.04 text `marks` in their
/// place: the header and the epoch records of `epochs`, and each time mark record of
/// `marks` (the mark line and its comment line, rule W8) before or after the same epoch as
/// in `marks`. `None` when the two texts do not have the same epoch lines in the same
/// order, or a text has no `END OF HEADER`. It is the expected text of a run with
/// `-sortsats`: C moves the mark with the first satellite at the sort, the library does
/// not (known difference KD-CW3 of `rtklib2_formats::convert::write`).
pub fn with_marks_of(epochs: &str, marks: &str) -> Option<String> {
    let (header, own) = header_and_records(epochs)?;
    let (_, other) = header_and_records(marks)?;
    let mut own = records_304(&own)?
        .into_iter()
        .filter(|(is_mark, _)| !is_mark);
    let mut text: Vec<&str> = header;
    for (is_mark, record) in records_304(&other)? {
        if is_mark {
            text.extend(record);
        } else {
            let (_, epoch) = own.next()?;
            if epoch.first() != record.first() {
                return None;
            }
            text.extend(epoch);
        }
    }
    if own.next().is_some() {
        return None;
    }
    let mut joined = text.join("\n");
    joined.push('\n');
    Some(joined)
}

// ---------------------------------------------------------------------------------
// The fields of known difference KD-CW4 of `rtklib2_formats::convert::write`
// ---------------------------------------------------------------------------------

/// The phase value that C adds to a signal with no phase: half a cycle, with either sign.
const HALF_CYCLE_TEXTS: [&str; 2] = ["0.500", "-0.500"];

/// The 3.04 text `with_option` (a C file of a run with `-halfc`) with each field that
/// holds only the half cycle where the file `base` (the same run without `-halfc`) has
/// a blank value set to blanks, and the count of these fields. It is the expected text
/// of the library: a signal with no phase keeps no phase, C writes 0.500 or -0.500
/// there (known difference KD-CW4 of `rtklib2_formats::convert::write`). A satellite
/// line is matched with the line of `base` that has the same epoch line and the same
/// satellite code. The digits of the LLI and the signal strength, the header and the
/// epoch lines stay. `None` when a satellite line has no partner or another length, or a
/// text has no `END OF HEADER`.
pub fn without_phantom_phases(with_option: &str, base: &str) -> Option<(String, usize)> {
    let (header, records) = header_and_records(with_option)?;
    let (_, base_records) = header_and_records(base)?;
    let mut partners = BTreeMap::new();
    let mut epoch = "";
    for line in &base_records {
        if line.starts_with('>') {
            epoch = line;
        } else {
            partners.insert((epoch, line.get(..CODE_WIDTH)?), *line);
        }
    }
    let mut text: Vec<String> = header.iter().map(|line| line.to_string()).collect();
    let mut blanked = 0;
    epoch = "";
    for line in records {
        if line.starts_with('>') {
            epoch = line;
            text.push(line.to_string());
            continue;
        }
        let partner = partners.get(&(epoch, line.get(..CODE_WIDTH)?))?;
        if partner.len() != line.len() {
            return None;
        }
        let mut fixed = line.to_string();
        for start in (CODE_WIDTH..line.len()).step_by(FIELD_WIDTH) {
            let value = start..start + VALUE_WIDTH;
            if HALF_CYCLE_TEXTS.contains(&line.get(value.clone())?.trim())
                && partner.get(value.clone())?.trim().is_empty()
            {
                fixed.replace_range(value.clone(), &" ".repeat(VALUE_WIDTH));
                blanked += 1;
            }
        }
        text.push(fixed);
    }
    let mut joined = text.join("\n");
    joined.push('\n');
    Some((joined, blanked))
}

/// The first difference of a written observation file from a stored C file: the number
/// of the line and a fixed text, or `None` when they are equal. The header goes by
/// [`header_difference`]; every line after `END OF HEADER` is equal, and the number of
/// lines is equal. The result holds no text and no value of either file, so a local
/// test can assert on it.
pub fn obs_file_difference(written: &str, stored: &str) -> Option<(usize, &'static str)> {
    obs_file_difference_with_position(written, stored, EXACT)
}

/// Public RTCM inputs from "Public RTCM 3 files and convbin runs" in `commands.txt`.
/// `testglo` copies the 1005 coordinates; GMSD inputs have no 1005/1006; the single point
/// solution is the fallback. Direct coordinates stay exact in every build. The fixture
/// name selects the source.
pub fn public_rtcm_obs_file_difference(
    fixture: &str,
    written: &str,
    stored: &str,
) -> Option<(usize, &'static str)> {
    let direct_position = match fixture {
        "testglo" => true,
        "GMSD7_20121014" | "GMSD7_20121014_bdt" => false,
        _ => panic!("unknown public RTCM input"),
    };
    obs_file_difference_with_position(written, stored, direct_position || EXACT)
}

fn obs_file_difference_with_position(
    written: &str,
    stored: &str,
    exact_position: bool,
) -> Option<(usize, &'static str)> {
    if let Some(difference) = header_difference_with_position(written, stored, exact_position) {
        return Some(difference);
    }
    let left = without_run_date(written);
    let right = without_run_date(stored);
    let (header, left_records) = record_lines(&left);
    let (_, right_records) = record_lines(&right);
    for (index, (a, b)) in left_records.iter().zip(right_records).enumerate() {
        if a != b {
            return Some((header + index + 1, "record line differs"));
        }
    }
    if left_records.len() != right_records.len() {
        return Some((0, "number of lines"));
    }
    None
}

/// The first difference of a written navigation file from the C text: the number of the
/// line and a fixed text, or `None` when they are equal. The run date is left out. Each
/// header line and each record line matches by [`line_matches`] (equal text in `EXACT`
/// mode, else equal layout and values within one print step; ION lines have 4 digits, the
/// others 12; this is the exception for the last bits of the math library off the host of
/// the stored output or in a debug build), and the number of lines is equal. The result
/// holds no text and no value of either file.
pub fn nav_file_difference(written: &str, c_text: &str) -> Option<(usize, &'static str)> {
    let left = without_run_date(written);
    let right = without_run_date(c_text);
    let (header, _) = record_lines(&right);
    for (index, (a, b)) in left.iter().zip(&right).enumerate() {
        let digits = if index < header {
            header_digits(b)
        } else {
            NAV_DIGITS
        };
        if !line_matches(a, b, digits) {
            return Some((index + 1, "line differs"));
        }
    }
    if left.len() != right.len() {
        return Some((0, "number of lines"));
    }
    None
}

/// Asserts that a written header equals the header of a stored C file, by
/// [`header_difference`]. Public data only: the message shows both lines of the first
/// difference. A local test calls [`header_difference`] and asserts with a fixed text.
#[track_caller]
pub fn assert_c_header(name: &str, written: &str, stored: &str) {
    let Some((line, what)) = header_difference(written, stored) else {
        return;
    };
    let left = compared_header(written);
    let right = compared_header(stored);
    let shown = |lines: &[String]| {
        line.checked_sub(1)
            .and_then(|index| lines.get(index))
            .cloned()
            .unwrap_or_default()
    };
    panic!(
        "{name}: {what}, line {line} ({} written, {} stored)\nwritten: {}\nstored:  {}",
        left.len(),
        right.len(),
        shown(&left),
        shown(&right)
    );
}

// ---------------------------------------------------------------------------------
// The ionosphere lines of a 3.xx navigation header
// ---------------------------------------------------------------------------------

/// The label of an ION line of a 3.04 file (template (e)).
pub const ION_LABEL: &str = "IONOSPHERIC CORR";

/// Values on the ION line of Galileo: 3.
const ION_GALILEO_VALUES: usize = 3;

/// The first token of the ION line of Galileo.
const ION_GALILEO_TAG: &str = "GAL";

/// One `IONOSPHERIC CORR` line: the first token (`GPSA`, `GPSB`, `GAL`, `QZSA`, `QZSB`,
/// `BDSA`, `BDSB`) and the values.
pub struct IonLine {
    pub system: String,
    pub values: Vec<NavValue>,
}

/// The ION lines of a 3.04 file. A line is split at blanks, not at columns, because a value
/// of 10 to the power n prints one digit more and moves the later columns (template (e)).
/// The values are 4, or 3 for the first token `GAL`. `None` when a line has a wrong count
/// of values or a value that does not parse.
pub fn ion_lines(text: &str) -> Option<Vec<IonLine>> {
    let mut lines = Vec::new();
    for (index, line) in text
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(ION_LABEL))
    {
        let body = &line[..line.find(ION_LABEL)?];
        let (system, rest) = body.trim_start().split_once(char::is_whitespace)?;
        let count = if system == ION_GALILEO_TAG {
            ION_GALILEO_VALUES
        } else {
            ION_VALUES_PER_LINE
        };
        let reasons = ["the count of values is wrong", "a value does not parse"];
        let values = parse_nav_tokens(rest, count, "ION", index + 1, reasons).ok()?;
        lines.push(IonLine {
            system: system.to_string(),
            values,
        });
    }
    Some(lines)
}

// ---------------------------------------------------------------------------------
// The default systems of convbin and the header line form
// ---------------------------------------------------------------------------------

/// The default systems of `convbin`, all seven, in that order. Tests use it as a set.
pub const ALL_SYSTEMS: [System; 7] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::Sbas,
    System::BeiDou,
    System::Navic,
];

/// Width of the label of a header line: 20 columns.
pub const LABEL_WIDTH: usize = 20;

/// Header line of the layout of convbin: content padded to 60, then label padded to 20.
pub fn l80(content: &str, label: &str) -> String {
    format!("{content:<LABEL_AT$}{label:<LABEL_WIDTH$}")
}

// Made-up UBX frames for the tests of this folder.

pub fn satellite(system: System, prn: u8) -> Satellite {
    Satellite::new(system, prn).expect("a valid made-up satellite")
}

/// Satellite with its signals.
pub fn sat_obs(system: System, prn: u8, signals: Vec<SignalObs>) -> SatObs {
    SatObs {
        satellite: satellite(system, prn),
        signals,
    }
}

/// A UBX frame of class 0x02 (RXM) with the given id and payload.
pub fn rxm_frame(id: u8, payload: Vec<u8>) -> Vec<u8> {
    rtklib2_formats::ubx::Frame::new(0x02, id, payload)
        .expect("a valid made-up frame")
        .to_bytes()
}

/// The 240 data bits of one GPS LNAV subframe, numbered as in IS-GPS-200: a field is
/// given by the word (1 to 10) and the first bit (1 to 24) inside the word.
struct SubframeBits([bool; 240]);

impl SubframeBits {
    /// A subframe with its handover word: the 17-bit truncated time of week count in
    /// bits 1 to 17 of word 2 and the subframe id in bits 20 to 22.
    fn new(tow_count: u32, id: u32) -> SubframeBits {
        let mut bits = SubframeBits([false; 240]);
        bits.put(2, 1, 17, tow_count);
        bits.put(2, 20, 3, id);
        bits
    }

    fn put(&mut self, word: usize, first: usize, width: usize, value: u32) {
        let start = (word - 1) * 24 + first - 1;
        for k in 0..width {
            self.0[start + k] = (value >> (width - 1 - k)) & 1 == 1;
        }
    }

    /// The 10 words of an SFRBX message: the 24 data bits in bits 6 to 29 and 6 parity
    /// bits of 0 (the decoder does not check them).
    fn words(&self) -> [u32; 10] {
        let mut words = [0; 10];
        for (n, word) in words.iter_mut().enumerate() {
            let data = self.0[n * 24..(n + 1) * 24]
                .iter()
                .fold(0_u32, |acc, bit| (acc << 1) | u32::from(*bit));
            *word = data << 6;
        }
        words
    }
}

/// The SFRBX frame of a GPS satellite (3.17.9.1 of UBX-22008968): GNSS id 0, the
/// satellite id, signal id 0, frequency id 0, 10 words, channel 7, version 2, one
/// reserved byte, then the words (little-endian).
fn sfrbx_gps_frame(sv_id: u8, words: [u32; 10]) -> Vec<u8> {
    let mut payload = vec![0, sv_id, 0, 0, 10, 7, 2, 0];
    for word in words {
        payload.extend(word.to_le_bytes());
    }
    rxm_frame(0x13, payload)
}

/// The three subframes of an ephemeris with the made-up integers that the test
/// `decode_ubx_log_decodes_gps_subframes_before_the_first_epoch` of `convbin_rules.rs`
/// lists: the time of week count 1000 (6000 s), the week bits 976, the IODC of
/// `iodc_high` in its two top bits and `iode` in its low byte, `toc` and `toe` raw 1000
/// (16000 s). All other fields are 0.
pub fn ephemeris_frames(sv_id: u8, iode: u32, iodc_high: u32) -> Vec<u8> {
    let mut sf1 = SubframeBits::new(1000, 1);
    sf1.put(3, 1, 10, 976);
    sf1.put(3, 23, 2, iodc_high);
    sf1.put(8, 1, 8, iode);
    sf1.put(8, 9, 16, 1000);
    let mut sf2 = SubframeBits::new(1001, 2);
    sf2.put(3, 1, 8, iode);
    sf2.put(10, 1, 16, 1000);
    let mut sf3 = SubframeBits::new(1002, 3);
    sf3.put(10, 1, 8, iode);
    let mut bytes = sfrbx_gps_frame(sv_id, sf1.words());
    bytes.extend(sfrbx_gps_frame(sv_id, sf2.words()));
    bytes.extend(sfrbx_gps_frame(sv_id, sf3.words()));
    bytes
}

/// The ionosphere page (subframe 4, page SV id 56, data id 2): alpha 0 is the raw
/// `alpha0` in bits 9 to 16 of word 3 and beta 0 is the raw `beta0` in bits 17 to 24 of
/// word 4.
pub fn ion_frame(sv_id: u8, alpha0: u32, beta0: u32) -> Vec<u8> {
    let mut page = SubframeBits::new(1003, 4);
    page.put(3, 1, 2, 2);
    page.put(3, 3, 6, 56);
    page.put(3, 9, 8, alpha0);
    page.put(4, 17, 8, beta0);
    sfrbx_gps_frame(sv_id, page.words())
}

/// The bytes of a UBX-RXM-SFRBX frame with the words: `gnss_id`, `sv_id`, `sig_id`, and the
/// words as the 4 bytes each, little-endian (3.17.9.1).
pub fn sfrbx_frame_with(gnss_id: u8, sv_id: u8, sig_id: u8, words: &[u32]) -> Vec<u8> {
    let mut payload = vec![gnss_id, sv_id, sig_id, 0, words.len() as u8, 0, 2, 0];
    for word in words {
        payload.extend_from_slice(&word.to_le_bytes());
    }
    rtklib2_formats::ubx::Frame::new(0x02, 0x13, payload)
        .expect("a frame")
        .to_bytes()
}
