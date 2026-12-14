// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Pass 1 of the converter: one scan of the inputs that gives the values of the RINEX
//! headers.
//!
//! C: `scan_file` (`src/convrnx.c:756-869`) with the parts of `convrnx` and `convrnx_s`
//! that run before and after it (`src/convrnx.c:1287-1441`, `1465-1500`), `setopt_file`
//! (`src/convrnx.c:355-365`) and `setopt_apppos` (`src/convrnx.c:1243-1258`). C scans the
//! inputs, then converts them in a second pass that also writes the header again at the
//! end. The scan here gives the header values of that second pass: the observation
//! types, the first and the last time of the epochs that pass 2 writes, the interval, the
//! GLONASS slots, the comments, the ionosphere and the approximate position.
//!
//! The scan decodes the inputs as C does: one decoder, one message at a time, the time of
//! the last epoch as the time of the input. It skips the messages before the start time and
//! stops at the end time, with the time tolerance of the options.

use rtklib2_core::sat::System;

/// Systems of C `sys_GRS` that every RINEX version of the converter has: GPS, GLONASS and
/// SBAS (`src/convrnx.c:1470`).
const SYSTEMS_GRS: [System; 3] = [System::Gps, System::Glonass, System::Sbas];

/// The rows of the `if` chain of C that limits the systems by the version
/// (`src/convrnx.c:1479-1484`): the last version of the row and the systems that the row
/// adds to [`SYSTEMS_GRS`]. The first row with a last version at or above the version
/// holds. A version above the last row keeps every system.
const SYSTEMS_BY_VERSION: [(u16, &[System]); 6] = [
    (210, &[]),
    (211, &[System::Galileo]),
    (212, &[System::Galileo, System::BeiDou]),
    (300, &[System::Galileo]),
    (301, &[System::Galileo, System::BeiDou]),
    (302, &[System::Galileo, System::BeiDou, System::Qzss]),
];

/// Last version that has only two frequencies (`opt->rnxver<=210`,
/// `src/convrnx.c:1487`).
const VERSION_TWO_FREQUENCIES: u16 = 210;

/// Number of frequencies of that version (`freqtype&=0x3`, `src/convrnx.c:1487`).
const FREQUENCIES_TWO: u8 = 2;

/// The systems that the converter keeps for a RINEX version: the given systems that the
/// version allows. C: `convrnx`, `src/convrnx.c:1479-1484`.
fn systems_for_version(version: u16, systems: &[System]) -> Vec<System> {
    let allowed: Option<Vec<System>> = SYSTEMS_BY_VERSION
        .iter()
        .find(|(last, _)| version <= *last)
        .map(|(_, added)| SYSTEMS_GRS.iter().chain(added.iter()).copied().collect());
    systems
        .iter()
        .copied()
        .filter(|system| allowed.as_ref().is_none_or(|list| list.contains(system)))
        .collect()
}

/// The number of frequencies that the converter keeps for a RINEX version. C: `convrnx`,
/// `src/convrnx.c:1487`.
fn frequencies_for_version(version: u16, frequencies: u8) -> u8 {
    if version <= VERSION_TWO_FREQUENCIES {
        frequencies.min(FREQUENCIES_TWO)
    } else {
        frequencies
    }
}
