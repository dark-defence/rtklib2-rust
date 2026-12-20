// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! UBX-RXM-RAWX (3.17.6 of UBX-22008968 R01): the raw measurements of the receiver.
//!
//! [`Rawx`] holds the fields of the message as the receiver sends them. [`RawxDecoder`]
//! turns a [`Rawx`] into an [`ObsEpoch`] by the rules of the C function
//! `decode_rxmrawx` (`src/rcv/ublox.c:378-547` at the reference commit). The decoder
//! keeps state from epoch to epoch (lock time, half-cycle bit, a carried slip flag,
//! the GLONASS frequency channels), as C keeps it in `raw_t`.
//!
//! # What follows C, and with which receiver options
//!
//! The decoder follows C with none of the options `-TADJ`, `-RCVSTDS`, `-MAX_STD_CP` and
//! `-STD_SLIP`. The option `-MULTICODE` changes only the choice of the code
//! (`src/rcv/ublox.c:433`, `475-483`), and [`CodeChoice`] holds both ways. For a message
//! version of 1 or more, [`CodeChoice::Multicode`] gives [`ids::signal`] (C `ubx_sig`,
//! `src/rcv/ublox.c:178`) and [`CodeChoice::Combined`] gives the combined code of it
//! ([`ids::combined_code`]; C `ubx_sig_combined`, `src/rcv/ublox.c:231`). For version 0
//! both give one fixed code per system (`src/rcv/ublox.c:482`). [`RawxDecoder::new`]
//! takes `Multicode`; [`CodeChoice::from_options`] reads the receiver options as C does,
//! so a decoder made with it follows C without `-MULTICODE` too.
//!
//! The limits of C are `MAX_CPSTD_VALID_GEN8` 5 and `MAX_CPSTD_VALID_GEN9` 14
//! (`src/rcv/ublox.c:115-116`) and `CPSTD_SLIP` 15 (`src/rcv/ublox.c:117`).
//!
//! # The signals that C drops
//!
//! C drops a signal when `sig_idx` gives a negative index (`src/rcv/ublox.c:284-300`,
//! `src/rcv/ublox.c:485-488`). The decoder ports the rule as the private function
//! `sig_idx`. The reference build of `rnx2rtkp` (`testdata/reference/commands.txt`,
//! section 2, "Build command") and the one of `convbin` (section 10, "Build of convbin")
//! have `NFREQ=4` and `NEXOBS=3`, not the defaults 3 and 0 of `src/rtklib.h:159-164`.
//! With these values `sig_idx` keeps every code that [`ids::signal`] gives for a signal of
//! GPS, GLONASS, Galileo, QZSS, NavIC and SBAS, because the extra slots hold GPS and QZSS
//! L2 CM, Galileo E1 B and E5b I and QZSS L1S (`src/rcv/ublox.c:289-297`) and every other
//! code has a frequency index below 4 (`src/rtkcmn.c:611-706`, the last function is
//! `code2freq_IRN`). It drops one
//! case: BeiDou `1P` and `1D` (sigId 5 and 6), because the frequency index of BeiDou B1C
//! is 4 (`src/rtkcmn.c:690`). The decoder drops them too. It also drops a signal that
//! [`ids::signal`] does not list, as C does (`CODE_NONE` has no frequency index).
//!
//! - KS1. The decoder has the slots of the reference build (`NFREQ` 4, `NEXOBS` 3). A C
//!   program built with other values keeps other signals: with the header defaults
//!   `NFREQ` 3 and `NEXOBS` 0 (`src/rtklib.h:159`, `src/rtklib.h:164`) C drops GPS and
//!   QZSS `2S`, Galileo `1B` and `7I` and QZSS `1Z` (the guards `nex<1` and `nex<2`,
//!   `src/rcv/ublox.c:289-297`), and every code of frequency index 3 or more (Galileo
//!   E6, QZSS L6, BeiDou B3, `src/rcv/ublox.c:299`). This is on purpose: the reference
//!   build is the source of the expected values.
//!
//! # Known differences from C
//!
//! - K1. Default raw decoder keeps latest measurement of each distinct code. C keeps
//!   only final write of each slot (`src/rcv/ublox.c:534-541`). Both decoder modes use
//!   C state per satellite and actual slot (`src/rcv/ublox.c:503-516`). Overwritten raw
//!   records keep their values with no source slot; positioning reads final slot owner.
//!   Converter mode keeps only final records, in slot order. No source establishes
//!   whether a receiver sends two codes of one satellite sharing one slot per epoch.
//! - K2. C stops when `obs.data` holds `MAXOBS` satellite records (`n<MAXOBS`,
//!   `src/rtklib.h:253`, `src/rcv/ublox.c:443`; `n` grows at `src/rcv/ublox.c:532`). There
//!   is no limit here (the same as known difference K8 of
//!   `rtklib2_formats::rinex::read_obs`).
//! - K3. A time of week that is not finite or is outside +-1E9 s gives no epoch, and no
//!   state is changed, because [`Time::from_gps_week`] rejects it. C uses tow 0 for a
//!   value outside +-1E9, which covers +-infinity (`src/rtkcmn.c:1676`), still runs the
//!   loop and updates its state. A NaN passes the C test, and its conversion with `(int)`
//!   (`src/rtkcmn.c:1677`) is undefined in C.
//! - K4. A GLONASS frequency channel that does not fit [`i8`] after `freqId - 7` is not
//!   stored. The valid range of `freqId` is 0 to 13 (3.17.6).
//! - K5. A pseudorange, phase or Doppler that is not finite (NaN or infinity) is not there:
//!   `None`, and the rules of the BeiDou GEO shift and of the LLI see such a phase as 0.0
//!   (`src/rcv/ublox.c:495-497`, `509`, `516`, `542`). C keeps the value: a NaN phase
//!   passes the tests of line 457, gets `LLI_HALFC` when the half cycle is not valid,
//!   takes a waiting slip flag (lines 516 and 542, so the next valid phase has none),
//!   and `convbin` writes `nan` in the RINEX field (`outrnxobsf`, `src/rinex.c:2363`).
//!   It differs for a message with such a value, through the slip flag for the next valid
//!   phase of that slot, and, with half-cycle correction of the converter, at the
//!   other epochs of a span that such a phase or that slip flag changes (`update_halfc`,
//!   `src/convrnx.c:672`, `679-703`).
//!
//! In stream conversion, the source-slot, record-limit and finite-value differences
//! above can also change phase/lock history and later encoded frames. C copies complete
//! epochs (`src/streamsvr.c:138-148`); its encoder keeps slot-keyed phase and lock state
//! (`src/rtcm3e.c:2080-2112`).
//!
//! # Length of the payload
//!
//! 3.17.6 gives the length 16 + numMeas * 32, and the other decoders of this crate
//! require the exact length. [`Rawx::from_payload`] accepts a longer payload and
//! ignores the bytes after the last measurement, as C does (`src/rcv/ublox.c:399` tests
//! only for too few bytes). A shorter payload is an error.
//!
//! # Values that are not there
//!
//! C writes 0.0 for a value that is not there. This decoder gives `None`: for the
//! pseudorange, the phase, the Doppler and the C/N0 (`SNR`, `src/rtklib.h:597`), the
//! same rule as the RINEX reader (`src/rinex.c:914`). A measurement whose C/N0 is 0 has
//! no signal strength. A pseudorange, phase or Doppler that is not finite is `None` too
//! (K5). The LLI is always set.
//!
//! The satellites of the epoch are in the order of their first measurement in the
//! message, as in `obs.data` of C (`src/rcv/ublox.c:518-533`). C puts each signal into
//! a slot of the satellite that `sig_idx` chooses (`src/rcv/ublox.c:485`, `534-541`): a
//! later signal of a slot replaces the earlier one, code included. The default decoder
//! keeps the signals of a satellite in the order of their first measurement, one for
//! each code. The decoder of the converter follows C: one signal for each slot, the
//! last one, in the order of the slots.
//! Both modes emit [`CodeSelection::decoder_slots`]. Positioning reads final primary
//! slots only; extra and overwritten records remain raw values in default mode.

//!
//! ```
//! use rtklib2_formats::ubx::rawx::{Rawx, RawxDecoder, RawxMeasurement};
//! use rtklib2_formats::ubx::Message;
//! use rtklib2_core::obs::CodeSelection;
//!
//! // A message with no measurement: week 2000, time of week 100 s, version 1.
//! let mut payload = 100.0f64.to_le_bytes().to_vec();
//! payload.extend(2000u16.to_le_bytes());
//! payload.extend([18, 0, 0, 1, 0, 0]); // leapS, numMeas, recStat, version, reserved0
//! let mut rawx = Rawx::from_payload(&payload).unwrap();
//! let epoch = RawxDecoder::new().decode(&rawx).unwrap();
//! assert_eq!(epoch.time.to_gps_week(), (2000, 100.0));
//! assert!(epoch.satellites.is_empty());
//! assert_eq!(epoch.code_selection, Some(CodeSelection::decoder_slots()));
//!
//! // GPS L2S occupies extra slot 4; positioning has no primary range.
//! rawx.measurements.push(RawxMeasurement {
//!     pr_m: 2.0e7, cp_cycles: 1.0e8, do_hz: -1000.0,
//!     gnss_id: 0, sv_id: 5, sig_id: 4, freq_id: 7,
//!     locktime_ms: 1000, cno_dbhz: 45,
//!     pr_std_index: 0, cp_std_index: 1, do_std_index: 0,
//!     pr_valid: true, cp_valid: true,
//!     half_cycle_valid: true, half_cycle_subtracted: false,
//! });
//! let mut epoch = RawxDecoder::new().decode(&rawx).unwrap();
//! let satellite = &epoch.satellites[0];
//! assert_eq!(satellite.transmission_pseudorange(epoch.code_selection.as_ref()), None);
//! epoch.code_selection = None; // Explicit best available values.
//! assert_eq!(satellite.transmission_pseudorange(epoch.code_selection.as_ref()), Some(2.0e7));
//! assert_eq!(satellite.signals[0].source_slot, Some(4)); // Provenance stays.
//! ```

use alloc::collections::BTreeMap;

use rtklib2_core::obs::{CodeSelection, ObsEpoch, SatObs, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;

use super::Message;
use super::frame::Fields;
use super::ids;
use crate::Error;
use crate::navmsg::beidou::is_geo;

/// Class of UBX-RXM (3.17).
const CLASS_RXM: u8 = 0x02;

/// Id of UBX-RXM-RAWX (3.17.6).
const ID_RAWX: u8 = 0x15;

/// Size of the part before the measurements: 16 bytes (3.17.6).
const HEADER_LEN: usize = 16;

/// Size of one measurement: 32 bytes (3.17.6).
const MEASUREMENT_LEN: usize = 32;

// Offsets inside the header (3.17.6).
const RCV_TOW_AT: usize = 0;
const WEEK_AT: usize = 8;
const LEAP_S_AT: usize = 10;
const NUM_MEAS_AT: usize = 11;
const REC_STAT_AT: usize = 12;
const VERSION_AT: usize = 13;

// Offsets inside a measurement (3.17.6: "16 + n*32" and so on, minus 16).
const PR_MES_AT: usize = 0;
const CP_MES_AT: usize = 8;
const DO_MES_AT: usize = 16;
const GNSS_ID_AT: usize = 20;
const SV_ID_AT: usize = 21;
const SIG_ID_AT: usize = 22;
const FREQ_ID_AT: usize = 23;
const LOCKTIME_AT: usize = 24;
const CNO_AT: usize = 26;
const PR_STDEV_AT: usize = 27;
const CP_STDEV_AT: usize = 28;
const DO_STDEV_AT: usize = 29;
const TRK_STAT_AT: usize = 30;

// Bits of `recStat` (3.17.6).
const REC_LEAP_SEC: u8 = 1 << 0;
const REC_CLK_RESET: u8 = 1 << 1;

// Bits of `trkStat` (3.17.6). C: `tstat&1`, `tstat&2`, `tstat&4`, `tstat&8`,
// `src/rcv/ublox.c:456-457`, `501-502`.
const TRK_PR_VALID: u8 = 1 << 0;
const TRK_CP_VALID: u8 = 1 << 1;
const TRK_HALF_CYC: u8 = 1 << 2;
const TRK_SUB_HALF_CYC: u8 = 1 << 3;

/// Mask of the 4 bits of `prStdev`, `cpStdev` and `doStdev` (3.17.6). C: `&15`,
/// `src/rcv/ublox.c:453-454`.
const STDEV_MASK: u8 = 0x0f;

/// Largest `cpStdev` index for which the carrier phase is valid, before the decoder has
/// seen a signal of a generation 9 receiver. C: `MAX_CPSTD_VALID_GEN8`,
/// `src/rcv/ublox.c:115`.
const MAX_CP_STD_VALID_GEN8: u8 = 5;

/// Largest `cpStdev` index for which the carrier phase is valid, after the decoder has
/// seen a signal of a generation 9 receiver. C: `MAX_CPSTD_VALID_GEN9`,
/// `src/rcv/ublox.c:116`.
const MAX_CP_STD_VALID_GEN9: u8 = 14;

/// A `cpStdev` index from this value on is a cycle slip. C: `CPSTD_SLIP`,
/// `src/rcv/ublox.c:117`.
const CP_STD_SLIP: u8 = 15;

/// A `sigId` above this value marks a generation 9 receiver. C: `sigid>1`,
/// `src/rcv/ublox.c:458`.
const GEN9_SIG_ID_ABOVE: u8 = 1;

/// A carrier phase of exactly this value (cycles) is invalid. C: `L==-0.5`,
/// `src/rcv/ublox.c:457`.
const INVALID_PHASE_CYCLES: f64 = -0.5;

/// Shift of the phase of a BeiDou GEO satellite (cycles). C: `L+=0.5`,
/// `src/rcv/ublox.c:496`.
const BEIDOU_GEO_PHASE_SHIFT_CYCLES: f64 = 0.5;

/// For SBAS the half cycle is valid when the lock time is above this value (ms). C:
/// `lockt>8000`, `src/rcv/ublox.c:499`.
const SBAS_HALF_CYCLE_LOCKTIME_ABOVE_MS: u16 = 8000;

/// Number that is added to `freqId` to get the GLONASS frequency channel number
/// (3.17.6: "frequency slot + 7"). C: `frqid-7`, `src/rcv/ublox.c:473`.
const GLONASS_FREQ_ID_OFFSET: i16 = 7;

// Bits of the loss of lock indicator (`src/rtklib.h:528-532`).
/// C: `LLI_SLIP`, cycle slip (`src/rtklib.h:528`).
pub(crate) const LLI_SLIP: u8 = 0x01;
/// C: `LLI_HALFC`, half cycle not resolved (`src/rtklib.h:529`).
pub(crate) const LLI_HALFC: u8 = 0x02;
/// C: `LLI_HALFA`, half cycle added (`src/rtklib.h:531`).
pub(crate) const LLI_HALFA: u8 = 0x40;
/// C: `LLI_HALFS`, half cycle subtracted (`src/rtklib.h:532`).
pub(crate) const LLI_HALFS: u8 = 0x80;

/// One measurement of UBX-RXM-RAWX: one signal of one satellite (3.17.6).
///
/// The values are as the receiver sends them. Whether a value is valid is in the
/// four flags of `trkStat`; the rules that use them are in [`RawxDecoder`].
#[derive(Clone, Debug, PartialEq)]
pub struct RawxMeasurement {
    /// `prMes`: pseudorange (m).
    pub pr_m: f64,
    /// `cpMes`: carrier phase (cycles).
    pub cp_cycles: f64,
    /// `doMes`: Doppler (Hz), positive for an approaching satellite. R4 widened.
    pub do_hz: f64,
    /// `gnssId`: raw GNSS identifier (1.5.2).
    pub gnss_id: u8,
    /// `svId`: raw satellite identifier (1.5.3).
    pub sv_id: u8,
    /// `sigId`: raw signal identifier (1.5.4).
    pub sig_id: u8,
    /// `freqId`: GLONASS frequency slot + 7 (0 to 13); the receiver sets it for
    /// GLONASS only.
    pub freq_id: u8,
    /// `locktime`: carrier phase lock time (ms), at most 64500.
    pub locktime_ms: u16,
    /// `cno`: carrier-to-noise density ratio (dB-Hz). 0 means no value in C.
    pub cno_dbhz: u8,
    /// `prStdev`, bits 3 to 0: index n of the pseudorange standard deviation
    /// 0.01 * 2^n m.
    pub pr_std_index: u8,
    /// `cpStdev`, bits 3 to 0: index n of the carrier phase standard deviation
    /// 0.004 * n cycles. The value 15 means invalid (3.17.6).
    pub cp_std_index: u8,
    /// `doStdev`, bits 3 to 0: index n of the Doppler standard deviation 0.002 * 2^n Hz.
    pub do_std_index: u8,
    /// `trkStat` bit 0 `prValid`: the pseudorange is valid.
    pub pr_valid: bool,
    /// `trkStat` bit 1 `cpValid`: the carrier phase is valid.
    pub cp_valid: bool,
    /// `trkStat` bit 2 `halfCyc`: the half cycle is valid.
    pub half_cycle_valid: bool,
    /// `trkStat` bit 3 `subHalfCyc`: a half cycle is subtracted from the phase.
    pub half_cycle_subtracted: bool,
}

/// UBX-RXM-RAWX (3.17.6): the measurement time and the measurements of one epoch.
#[derive(Clone, Debug, PartialEq)]
pub struct Rawx {
    /// `rcvTow`: measurement time of week in the receiver time (s).
    pub rcv_tow_s: f64,
    /// `week`: GPS week number in the receiver time.
    pub week: u16,
    /// `leapS`: GPS leap seconds, GPS-UTC (s).
    pub leap_s: i8,
    /// `recStat` bit 0 `leapSec`: the leap seconds are determined.
    pub leap_sec_known: bool,
    /// `recStat` bit 1 `clkReset`: a clock reset was applied.
    pub clock_reset: bool,
    /// `version`: message version (1 for this layout; 0 for the older message).
    pub version: u8,
    /// The measurements, in the order of the message.
    pub measurements: Vec<RawxMeasurement>,
}

/// A measured value, or `None` when it is not there: 0.0 (C writes 0.0 for a value that is
/// not there, `src/rinex.c:2359-2360`) or a value that is not finite (K5).
pub(super) fn measured(value: f64) -> Option<f64> {
    (value != 0.0 && value.is_finite()).then_some(value)
}

fn measurement(fields: &Fields<'_>, n: usize) -> Result<RawxMeasurement, Error> {
    let base = HEADER_LEN + n * MEASUREMENT_LEN;
    let at = |offset: usize| base + offset;
    let track = fields.x1(at(TRK_STAT_AT))?;
    Ok(RawxMeasurement {
        pr_m: fields.r8(at(PR_MES_AT))?,
        cp_cycles: fields.r8(at(CP_MES_AT))?,
        do_hz: f64::from(fields.r4(at(DO_MES_AT))?),
        gnss_id: fields.u1(at(GNSS_ID_AT))?,
        sv_id: fields.u1(at(SV_ID_AT))?,
        sig_id: fields.u1(at(SIG_ID_AT))?,
        freq_id: fields.u1(at(FREQ_ID_AT))?,
        locktime_ms: fields.u2(at(LOCKTIME_AT))?,
        cno_dbhz: fields.u1(at(CNO_AT))?,
        pr_std_index: fields.x1(at(PR_STDEV_AT))? & STDEV_MASK,
        cp_std_index: fields.x1(at(CP_STDEV_AT))? & STDEV_MASK,
        do_std_index: fields.x1(at(DO_STDEV_AT))? & STDEV_MASK,
        pr_valid: track & TRK_PR_VALID != 0,
        cp_valid: track & TRK_CP_VALID != 0,
        half_cycle_valid: track & TRK_HALF_CYC != 0,
        half_cycle_subtracted: track & TRK_SUB_HALF_CYC != 0,
    })
}

impl Message for Rawx {
    const CLASS: u8 = CLASS_RXM;
    const ID: u8 = ID_RAWX;
    const NAME: &'static str = "RXM-RAWX";

    /// Reads the message. C: the length checks of `decode_rxmrawx`
    /// (`src/rcv/ublox.c:390` and `399`, where C counts 8 bytes of frame more than the
    /// payload): a payload shorter than 16 bytes, or shorter than 16 + 32 * numMeas,
    /// gives [`Error::Ubx`]. A longer payload is accepted (see "Length of the payload"
    /// in the module documentation).
    fn from_payload(payload: &[u8]) -> Result<Rawx, Error> {
        let fields = Fields::new(CLASS_RXM, ID_RAWX, payload);
        fields.expect_min_len(HEADER_LEN)?;
        let count = usize::from(fields.u1(NUM_MEAS_AT)?);
        fields.expect_min_len(HEADER_LEN + count * MEASUREMENT_LEN)?;
        let status = fields.x1(REC_STAT_AT)?;
        let measurements = (0..count)
            .map(|n| measurement(&fields, n))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Rawx {
            rcv_tow_s: fields.r8(RCV_TOW_AT)?,
            week: fields.u2(WEEK_AT)?,
            leap_s: fields.i1(LEAP_S_AT)?,
            leap_sec_known: status & REC_LEAP_SEC != 0,
            clock_reset: status & REC_CLK_RESET != 0,
            version: fields.u1(VERSION_AT)?,
            measurements,
        })
    }
}

/// State of one satellite and actual slot: `raw->lockt`, `raw->halfc` and
/// `raw->lockflag` (`src/rcv/ublox.c:503-516`).
#[derive(Clone, Copy, Debug, Default)]
struct SignalState {
    /// The lock time of the last epoch (ms). C keeps seconds (`lockt*1E-3`); the
    /// comparison of two such values gives the same result as one of the integers.
    locktime_ms: u16,
    /// `subHalfCyc` of the last epoch.
    half_cycle_subtracted: bool,
    /// A slip has happened and no valid phase has carried it yet (`lockflag`).
    slip_pending: bool,
}

/// The choice of the code of a signal of a message with a version of 1 or more. C: the
/// receiver option `-MULTICODE` (`src/rcv/ublox.c:433`, `475-479`).
///
/// [`Default`] gives [`CodeChoice::Multicode`], which keeps every code of the receiver;
/// `convbin` without `-MULTICODE` uses [`CodeChoice::Combined`] (see
/// [`CodeChoice::from_options`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CodeChoice {
    /// The code of the signal, as [`ids::signal`] gives it. C: with `-MULTICODE`.
    #[default]
    Multicode,
    /// The combined code of the signal, as [`ids::combined_code`] gives it: one code for
    /// the signals of a frequency, for example `L2X` for GPS `L2L` and `L2S`. A signal
    /// with no combined code is dropped. C: the default, without `-MULTICODE`.
    Combined,
}

impl CodeChoice {
    /// The choice that C makes from the text of the receiver options: `-MULTICODE`
    /// anywhere in the text gives [`CodeChoice::Multicode`] (`strstr`,
    /// `src/rcv/ublox.c:433`), else [`CodeChoice::Combined`].
    pub fn from_options(text: &str) -> CodeChoice {
        if text.contains(MULTICODE_OPTION) {
            CodeChoice::Multicode
        } else {
            CodeChoice::Combined
        }
    }
}

/// The receiver option that selects [`CodeChoice::Multicode`] (`src/rcv/ublox.c:433`).
pub(crate) const MULTICODE_OPTION: &str = "-MULTICODE";

/// The decoder of UBX-RXM-RAWX: the C function `decode_rxmrawx`
/// (`src/rcv/ublox.c:378-547`) with its state. See the module documentation for the
/// options of C that it follows and for the known differences.
///
/// One decoder is for one receiver: it must see the epochs in the order of the
/// receiver.
#[derive(Clone, Debug, Default)]
pub struct RawxDecoder {
    state: BTreeMap<(Satellite, usize), SignalState>,
    glonass_channels: BTreeMap<Satellite, i8>,
    /// The choice of the code of a message with a version of 1 or more.
    code_choice: CodeChoice,
    /// A signal with `sigId` above 1 has been seen (C: `raw->rcvtype=1`).
    generation_9: bool,
    /// The slot rule of C: one signal for each `sig_idx` slot, the last one, and the
    /// signals of a satellite in the order of the slots (`src/rcv/ublox.c:534-541`).
    slot_rule: bool,
}

/// The code of a signal when the message has version 0 (no `sigId`). C:
/// `code=(sys==SYS_CMP)?CODE_L2I:((sys==SYS_GAL)?CODE_L1X:CODE_L1C)`,
/// `src/rcv/ublox.c:482`.
fn version_0_code(system: System) -> Code {
    match system {
        System::BeiDou => Code::L2I,
        System::Galileo => Code::L1X,
        _ => Code::L1C,
    }
}

/// `NFREQ` of the reference build: the number of the ordinary frequency slots of C
/// (`src/rtklib.h:159`; the build value 4 is in `testdata/reference/commands.txt`,
/// section "Build of convbin"). The one owner of the value is the core item.
const NFREQ: usize = CodeSelection::FREQUENCY_INDEXES;

/// `NEXOBS` of the reference build: the number of the extra slots of C after the
/// ordinary ones (`src/rtklib.h:164`; the build value 3 is in
/// `testdata/reference/commands.txt`, section "Build of convbin").
const EXTRA_SLOTS: usize = 3;

// The guards `nex<1` and `nex<2` of `sig_idx` (`src/rcv/ublox.c:289-297`) cannot fire
// with `NEXOBS` 3. They are ported as this compile-time check, not testable at run time.
const _: () = assert!(EXTRA_SLOTS >= 2);

/// The frequency slot that C gives a signal, or `None` when C drops it. C: `sig_idx`,
/// `src/rcv/ublox.c:284-300`; the call that drops a signal with a negative index is
/// `src/rcv/ublox.c:485-488`. The special codes have an extra slot after the `NFREQ`
/// ordinary ones: GPS `2S` (`src/rcv/ublox.c:289`), QZSS `2S` (`src/rcv/ublox.c:296`),
/// Galileo `1B` (`src/rcv/ublox.c:292`), Galileo `7I` (`src/rcv/ublox.c:293`) and QZSS
/// `1Z` (`src/rcv/ublox.c:297`).
/// Every other code has its frequency index ([`Code::frequency_index`]) when that is
/// below `NFREQ` (`src/rcv/ublox.c:299`). Both modes retain actual source slots and
/// keep state per satellite and slot. Default mode also retains overwritten raw codes
/// without a source slot (K1).
pub(crate) fn sig_idx(system: System, code: Code) -> Option<usize> {
    match (system, code) {
        (System::Gps, Code::L2S) => Some(NFREQ),
        (System::Galileo, Code::L1B) => Some(NFREQ),
        (System::Galileo, Code::L7I) => Some(NFREQ + 1),
        (System::Qzss, Code::L2S) => Some(NFREQ),
        (System::Qzss, Code::L1Z) => Some(NFREQ + 1),
        _ => code.frequency_index(system).filter(|index| *index < NFREQ),
    }
}

impl RawxDecoder {
    /// A decoder with no state: no lock time, no half-cycle bit, no slip, no GLONASS
    /// channel, and the limit of a generation 8 receiver (as C at the start). It has the
    /// choice [`CodeChoice::Multicode`].
    pub fn new() -> RawxDecoder {
        RawxDecoder::default()
    }

    /// A decoder as [`RawxDecoder::new`] with the given choice of the code.
    pub fn with_code_choice(code_choice: CodeChoice) -> RawxDecoder {
        RawxDecoder {
            code_choice,
            ..RawxDecoder::default()
        }
    }

    /// A decoder as [`RawxDecoder::with_code_choice`] that keeps the signals as the obs
    /// data of C hold them: a later signal of a slot of `sig_idx` replaces the earlier one,
    /// code included (`src/rcv/ublox.c:534-541`), and the signals of a satellite are in the
    /// order of their slots, the order in which C reads them (`src/convrnx.c:788`). The
    /// lock state is kept for each satellite and slot, as C does (K1).
    pub(crate) fn with_slot_rule(code_choice: CodeChoice) -> RawxDecoder {
        RawxDecoder {
            code_choice,
            slot_rule: true,
            ..RawxDecoder::default()
        }
    }

    /// The GLONASS frequency channel number (-7 to 6) of a satellite, as `freqId - 7`
    /// of the first measurement of the satellite. C: `raw->nav.glo_fcn`, set once,
    /// `src/rcv/ublox.c:472-474`. Returns `None` when no measurement of the satellite
    /// has been decoded, and for a satellite that is not GLONASS.
    pub fn glonass_channel(&self, satellite: Satellite) -> Option<i8> {
        self.glonass_channels.get(&satellite).copied()
    }

    /// Decodes one message into an epoch. C: `decode_rxmrawx`, `src/rcv/ublox.c:378`.
    ///
    /// Returns `None` when the message gives no epoch: week 0 (`src/rcv/ublox.c:403`,
    /// the state is not changed) or a time of week that [`Time::from_gps_week`]
    /// rejects (known difference K3; C changes its state in this case, this decoder
    /// does not). A message with no usable measurement gives an
    /// epoch with no satellite, as C gives `obs.n=0` (`src/rcv/ublox.c:545`).
    pub fn decode(&mut self, rawx: &Rawx) -> Option<ObsEpoch> {
        if rawx.week == 0 {
            return None;
        }
        let time = Time::from_gps_week(i32::from(rawx.week), rawx.rcv_tow_s).ok()?;
        // The limit is chosen once for the message; a signal that marks a Gen 9
        // receiver changes it from the next message (`src/rcv/ublox.c:420-423`, `458`).
        let max_cp_std_valid = if self.generation_9 {
            MAX_CP_STD_VALID_GEN9
        } else {
            MAX_CP_STD_VALID_GEN8
        };
        let mut satellites: Vec<SatObs> = Vec::new();
        for m in &rawx.measurements {
            let mut pseudorange = m.pr_m;
            if !m.pr_valid {
                pseudorange = 0.0; // src/rcv/ublox.c:456
            }
            let mut phase = m.cp_cycles;
            if !m.cp_valid
                || phase == INVALID_PHASE_CYCLES
                || m.cp_std_index > max_cp_std_valid
                || !phase.is_finite()
            {
                phase = 0.0; // src/rcv/ublox.c:457; not finite: K5
            }
            if m.sig_id > GEN9_SIG_ID_ABOVE {
                self.generation_9 = true; // src/rcv/ublox.c:458
            }
            let Some(system) = ids::system(m.gnss_id) else {
                continue; // src/rcv/ublox.c:460-463
            };
            let Some(satellite) = ids::satellite(m.gnss_id, m.sv_id) else {
                continue; // src/rcv/ublox.c:465-471, GLONASS 255 included
            };
            if system == System::Glonass && !self.glonass_channels.contains_key(&satellite) {
                // src/rcv/ublox.c:472-474
                if let Ok(channel) = i8::try_from(i16::from(m.freq_id) - GLONASS_FREQ_ID_OFFSET) {
                    self.glonass_channels.insert(satellite, channel);
                }
            }
            let code = if rawx.version >= 1 {
                // src/rcv/ublox.c:475-479
                ids::signal(m.gnss_id, m.sig_id).and_then(|code| match self.code_choice {
                    CodeChoice::Multicode => Some(code),
                    CodeChoice::Combined => ids::combined_code(system, code),
                })
            } else {
                Some(version_0_code(system)) // src/rcv/ublox.c:481-483
            };
            let Some(code) = code else {
                continue; // CODE_NONE has no slot, src/rcv/ublox.c:485-488
            };
            let Some(slot) = sig_idx(system, code) else {
                continue; // src/rcv/ublox.c:485-488
            };
            if system == System::BeiDou && is_geo(satellite.prn()) && phase != 0.0 {
                phase += BEIDOU_GEO_PHASE_SHIFT_CYCLES; // src/rcv/ublox.c:495-497
            }
            let half_cycle_valid = if system == System::Sbas {
                m.locktime_ms > SBAS_HALF_CYCLE_LOCKTIME_ABOVE_MS // src/rcv/ublox.c:499
            } else {
                m.half_cycle_valid // src/rcv/ublox.c:501
            };
            let half_cycle_subtracted = m.half_cycle_subtracted; // src/rcv/ublox.c:502

            let state = self.state.entry((satellite, slot)).or_default();
            // src/rcv/ublox.c:503-506
            let mut slip = m.locktime_ms == 0
                || m.locktime_ms < state.locktime_ms
                || half_cycle_subtracted != state.half_cycle_subtracted;
            if m.cp_std_index >= CP_STD_SLIP {
                slip = true; // src/rcv/ublox.c:505
            }
            if slip {
                state.slip_pending = true;
            }
            state.locktime_ms = m.locktime_ms; // src/rcv/ublox.c:507
            let mut lli = 0;
            if !half_cycle_valid && phase != 0.0 {
                lli |= LLI_HALFC; // src/rcv/ublox.c:509
            }
            if half_cycle_subtracted {
                lli |= LLI_HALFA; // src/rcv/ublox.c:511
            }
            if half_cycle_subtracted != state.half_cycle_subtracted {
                lli |= LLI_SLIP; // src/rcv/ublox.c:513
            }
            state.half_cycle_subtracted = half_cycle_subtracted; // src/rcv/ublox.c:514
            if phase != 0.0 && state.slip_pending {
                lli |= LLI_SLIP; // src/rcv/ublox.c:516
            }
            if phase != 0.0 {
                state.slip_pending = false; // src/rcv/ublox.c:542
            }

            let signal = SignalObs {
                source_slot: Some(slot),
                code,
                pseudorange: measured(pseudorange),
                phase: measured(phase),
                doppler: measured(m.do_hz),
                snr: measured(f64::from(m.cno_dbhz)),
                lli,
            };
            // src/rcv/ublox.c:518-541: one record for each satellite. With the slot rule a
            // later measurement of the same slot replaces every field and the code
            // (`src/rcv/ublox.c:534-541`); without it, a later measurement of the same code
            // replaces the earlier one.
            let index = match satellites.iter().position(|s| s.satellite == satellite) {
                Some(index) => index,
                None => {
                    satellites.push(SatObs {
                        satellite,
                        signals: Vec::new(),
                    });
                    satellites.len() - 1
                }
            };
            let signals = &mut satellites[index].signals;
            let existing = signals.iter().position(|signal| {
                if self.slot_rule {
                    signal.source_slot == Some(slot)
                } else {
                    signal.code == code
                }
            });
            // Final write owns this slot, even in A/B/A order with A stored first.
            for previous in signals.iter_mut().filter(|s| s.source_slot == Some(slot)) {
                previous.source_slot = None;
            }
            match existing {
                Some(index) => signals[index] = signal,
                None => signals.push(signal),
            }
        }
        if self.slot_rule {
            // C reads slots in order (`src/convrnx.c:788`).
            for satellite in &mut satellites {
                satellite.signals.sort_by_key(|signal| signal.source_slot);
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
pub(crate) mod tests;
