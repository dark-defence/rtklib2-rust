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
//! of an epoch (flag "more messages follow" 0) gives [`Rtcm3Output::Epoch`].
//!
//! The messages MSM1 to MSM3 (1071 to 1073 and the same in the other systems) have a
//! decoder that reads the header only, as C does ("not supported", `src/rtcm3.c:2792-2840`):
//! they add no record and end the epoch when the flag says so. The C option `-INVPRR`
//! (`src/rtcm3.c:2582`, `2607`) is not ported. The time of the message is completed with the
//! time of the decoder ([`Rtcm3Decoder::set_time`]); a decoder with no time gives an error,
//! as for the other observation messages.
//!
//! BeiDou time is BDT: the decoder adds 14 s to the time of week (`src/rtcm3.c:2300`) and
//! then completes it as GPS time, as C does. A record of another time than the earlier ones
//! of the epoch starts a new epoch (`src/rtcm3.c:2223-2226`), so messages of two systems
//! that carry different times, for example GPS time and BDT time, do not make one epoch.
//!
//! A GLONASS satellite id above 32 with extended information reads and writes outside the
//! channel table in C (`glo_fcn[prn-1]`, `src/rtcm3.c:2237-2238`); the port ignores such an
//! id.

use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;

/// Number of frequency slots that hold the signals of the first priority (`NFREQ`,
/// `src/rtklib.h:158-160`; the reference build sets 4, as `SLOTS` of `obs.rs`).
const NFREQ: usize = 4;

/// Signal ids of a message: the width of the signal mask (`src/rtcm3.c:2318-2321`).
const SIGNAL_IDS: usize = 32;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
