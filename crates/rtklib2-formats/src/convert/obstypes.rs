// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Observation types of the converter header, as `convbin` chooses them.
//!
//! C: `sort_obstype`, `setopt_obstype` and `convcode` (`src/convrnx.c:126-163`,
//! `378-456`), and the options `-f`, `-mask`, `-nomask`, `-od` and `-os` of
//! `app/consapp/convbin/convbin.c`. Pass 1 of the converter (C `scan_file`,
//! [`crate::convert::scan`]) scans the data and gives the codes seen; [`select_obs_types`]
//! turns them into [`ObsTypes`] of the header: a code with no frequency, a code of a
//! frequency not asked for (`-f`), a masked code and, for version 3, a code that the
//! version lacks are left out; the rest is sorted by frequency and priority, and each
//! kind (code, phase, Doppler, strength) that was seen and is asked for becomes one type,
//! except the code type of a codeless code (`C?N`, `src/convrnx.c:436`) and a version 2
//! name that the list has already (`444-446`).
//!
//! Known differences from C (other input gives the C result):
//!
//! * KD-OT1: a token of `-mask` or `-nomask` that C skips (`convbin.c:329`, `337`, `339`)
//!   gives [`Error::SignalMask`]. An empty piece between commas is skipped, as C does
//!   (`strtok_r`, `convbin.c:328`).
//! * KD-OT2: `-f` outside 1 to 7 gives [`Error::ObsTypes`]. C takes 0 as no frequency and
//!   a value above 7 as 7 (`convbin.c:606-612`).
//! * KD-OT3: version 400 or above (RINEX 4) gives [`Error::UnsupportedVersion`]. C checks
//!   the codes against table `ver4code` (`src/convrnx.c:415-421`); the RINEX writers of
//!   this crate take only versions 2.10 to 2.12 and 3.00 to 3.05.

use alloc::collections::BTreeSet;

use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;

use crate::Error;
use crate::rinex::header_text::{
    VERSION_2_12, VERSION_2_LAST, VERSION_3_FIRST, unsupported_version,
};
use crate::rinex::write_obs::{MAX_OBS_TYPES, RNX_NUMSYS, RNX_SYSTEMS};
use crate::rinex::{ObsTypes, ObservationKind, ObservationType, ObservationTypeV2};

/// First version number of RINEX 4 (`rnxver>=400`, `src/convrnx.c:415`). Not ported
/// (KD-OT3).
const VERSION_4_FIRST: u16 = 400;

/// Greatest value of `-f`; 7 gives all 6 frequency bits, as 6 does (`nf>=7`,
/// `app/consapp/convbin/convbin.c:606-612`, `FREQTYPE_ALL` 0x3F, `src/rtklib.h:309-315`).
const FREQUENCY_OPTION_MAX: u8 = 7;

/// Number of frequency bits of `freqtype` (`FREQTYPE_L1` to `FREQTYPE_L6`,
/// `src/rtklib.h:309-314`).
const FREQUENCY_BITS: u8 = 6;

/// Minimum length of a mask token (`strlen(p)<4`, `app/consapp/convbin/convbin.c:329`).
const MASK_TOKEN_MIN_LEN: usize = 4;

/// Byte of a mask token that must be `L` (`p[1]!='L'`,
/// `app/consapp/convbin/convbin.c:329`).
const MASK_TOKEN_L_INDEX: usize = 1;

/// Version 3 table `ver3code`, one row per system in the order of `RNX_SYSTEMS`. C:
/// `src/convrnx.c:101-107`. A column holds the digit of the minor version that first has
/// the code, `.` when version 3 never has it.
const VER3_ROWS: [&str; RNX_NUMSYS] = [
    "00000000...0.0000000000000............................................",
    "00...........0....0..........44.4..........222...................444..",
    "0........0000..........0000000000...000...............................",
    "2.....22...22..222.....222......2422....................4444..........",
    "0......................000............................................",
    ".4...455.4.45....1.......41114..15....41111............444..44444...55",
    ".........................3......................3333333...............",
];

/// Band digit of each column of `VER3_ROWS`. C: comment `src/convrnx.c:99`.
const VER3_BANDS: &str = "1111111111111222222222255577766666668882266333115559999155567778844466";

/// Attribute letter of each column of `VER3_ROWS`. C: comment `src/convrnx.c:100`. Band
/// and attribute give the RINEX code of the column (`Code::rinex`).
const VER3_ATTRIBUTES: &str =
    "CPWYMNSLEABXZCDSLXPWYMNIQXIQXABCXZSLIQXIQIQIQXIQABCABCXDDPZEDPZDPABXDP";

/// Kinds of one observation code: which values were seen, or which are asked for. C: bit
/// `j` of `types[i]` (`src/convrnx.c:798-803`) and of `opt->obstype` (`OBSTYPE_PR`,
/// `OBSTYPE_CP`, `OBSTYPE_DOP`, `OBSTYPE_SNR`, `src/rtklib.h:303-306`).
///
/// The default has no kind. The C default of the options is code and phase
/// (`app/consapp/convbin/convbin.c:434`); `-od` adds Doppler and `-os` adds strength
/// (`527-532`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObsKinds {
    /// Pseudorange, type letter `C`.
    pub code: bool,
    /// Carrier phase, type letter `L`.
    pub phase: bool,
    /// Doppler, type letter `D`.
    pub doppler: bool,
    /// Signal strength, type letter `S`.
    pub strength: bool,
}

impl ObsKinds {
    /// Kinds with the given flags.
    pub fn new(code: bool, phase: bool, doppler: bool, strength: bool) -> ObsKinds {
        ObsKinds {
            code,
            phase,
            doppler,
            strength,
        }
    }

    /// Whether the kind is set.
    fn has(self, kind: ObservationKind) -> bool {
        match kind {
            ObservationKind::Pseudorange => self.code,
            ObservationKind::Phase => self.phase,
            ObservationKind::Doppler => self.doppler,
            ObservationKind::Strength => self.strength,
        }
    }
}

/// Mask of signals: which code of which system the header may have. C: `opt->mask`, set
/// by `-mask` and `-nomask` (`setmask`, `app/consapp/convbin/convbin.c:321-343`).
///
/// A new mask allows every signal (C `convbin.c:438-441`). [`SignalMask::only`] allows
/// only the listed signals; [`SignalMask::remove`] switches the listed signals off.
///
/// A token is `<system letter>L<code>`, for example `GL1C` (GPS, `1C`). System letters:
/// `G R E J S C I`. Tokens are separated by commas.
///
/// ```
/// use rtklib2_core::sat::System;
/// use rtklib2_core::signal::Code;
/// use rtklib2_formats::convert::obstypes::SignalMask;
///
/// let mask = SignalMask::only("GL1C,EL1X")?;
/// assert!(mask.allows(System::Gps, Code::L1C));
/// assert!(!mask.allows(System::Gps, Code::L2W));
/// # Ok::<(), rtklib2_formats::Error>(())
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SignalMask {
    /// State of a signal that is not in `exceptions`.
    default_on: bool,
    /// Signals that are in the other state than `default_on`. A set: masks of the same
    /// signals are equal whatever the order of the tokens.
    exceptions: BTreeSet<(System, Code)>,
}

impl Default for SignalMask {
    fn default() -> SignalMask {
        SignalMask::new()
    }
}

impl SignalMask {
    /// Mask that allows every signal.
    pub fn new() -> SignalMask {
        SignalMask {
            default_on: true,
            exceptions: BTreeSet::new(),
        }
    }

    /// Mask that allows only the listed signals (`-mask`, C `convbin.c:551-557`: all off,
    /// then the listed ones on). A token that C skips gives [`Error::SignalMask`]
    /// (KD-OT1).
    pub fn only(text: &str) -> Result<SignalMask, Error> {
        Ok(SignalMask {
            default_on: false,
            exceptions: parse_mask_tokens(text)?.into_iter().collect(),
        })
    }

    /// Switches the listed signals off (`-nomask`, C `convbin.c:558-560`); other signals
    /// keep their state. A token that C skips gives [`Error::SignalMask`] (KD-OT1) and
    /// the mask stays as it was.
    pub fn remove(&mut self, text: &str) -> Result<(), Error> {
        let signals = parse_mask_tokens(text)?;
        for signal in signals {
            if self.default_on {
                self.exceptions.insert(signal);
            } else {
                self.exceptions.remove(&signal);
            }
        }
        Ok(())
    }

    /// Whether the signal is allowed. C: `opt->mask[sys][code-1]!='0'`,
    /// `src/convrnx.c:412-414`.
    pub fn allows(&self, system: System, code: Code) -> bool {
        self.default_on != self.exceptions.contains(&(system, code))
    }
}

/// The signals of a mask text. C: the loop of `setmask`,
/// `app/consapp/convbin/convbin.c:328-342`.
fn parse_mask_tokens(text: &str) -> Result<Vec<(System, Code)>, Error> {
    let mut signals = Vec::new();
    for token in text.split(',').filter(|token| !token.is_empty()) {
        let bytes = token.as_bytes();
        let shape_ok =
            bytes.len() >= MASK_TOKEN_MIN_LEN && bytes.get(MASK_TOKEN_L_INDEX) == Some(&b'L');
        let system = bytes
            .first()
            .and_then(|&letter| System::from_letter(char::from(letter)));
        let code = token.get(2..).and_then(Code::from_rinex);
        let signal = system.zip(code).filter(|_| shape_ok);
        match signal {
            Some(signal) => signals.push(signal),
            None => {
                return Err(Error::SignalMask {
                    token: token.to_string(),
                });
            }
        }
    }
    Ok(signals)
}

/// Whether the frequency of the code is asked for by `-f`. C: bit `idx` of `freqtype`
/// (`src/convrnx.c:412`), set for `idx < nf` (`app/consapp/convbin/convbin.c:606-612`).
///
/// `frequencies` is the value of `-f`; 7 acts as 6. A code with no frequency index in the
/// system is never allowed.
pub fn frequency_allowed(frequencies: u8, system: System, code: Code) -> bool {
    let count = usize::from(frequencies.min(FREQUENCY_BITS));
    code.frequency_index(system)
        .is_some_and(|index| index < count)
}

/// Whether the RINEX version has the code of the system. C: `ver3code`,
/// `src/convrnx.c:422-428`: the digit of the table must be a digit and not above the
/// minor version. Version 2 has no table and takes every code.
fn version_has_code(version: u16, system_index: usize, code: Code) -> bool {
    if version < VERSION_3_FIRST {
        return true;
    }
    let text = code.rinex().as_bytes();
    let column = VER3_BANDS
        .bytes()
        .zip(VER3_ATTRIBUTES.bytes())
        .position(|(band, attribute)| {
            Some(&band) == text.first() && Some(&attribute) == text.get(1)
        });
    let digit = column
        .zip(VER3_ROWS.get(system_index))
        .and_then(|(column, row)| row.as_bytes().get(column).copied());
    let minor = version - VERSION_3_FIRST;
    digit.is_some_and(|digit| digit >= b'0' && u16::from(digit) <= u16::from(b'0') + minor)
}

/// The type name of version 2. C: `convcode`, `src/convrnx.c:126-163`.
///
/// `type3` is the type of version 3, for example `C1C`. From version 2.12, the code `1C`
/// of GPS, QZSS and SBAS gives the second char `A` (`CA`), `1S`, `1L`, `1X` of GPS and
/// QZSS give `B`, `2S`, `2L`, `2X` of GPS and QZSS give `C`, and `1C` and `2C` of GLONASS
/// give `A` and `D`. BeiDou `2I`, `2Q`, `2X` give `2` (all versions). `C1P`, `C1W`,
/// `C1Y`, `C1N` give `P1`; `C2P`, `C2W`, `C2Y`, `C2N`, `C2D` give `P2`. Every other type
/// is cut to 2 chars.
pub fn version2_type(version: u16, system: System, type3: ObservationType) -> ObservationTypeV2 {
    let kind = type3.kind();
    let code = type3.code();
    let rest = code.rinex();
    let new_rest = if version >= VERSION_2_12
        && matches!(system, System::Gps | System::Qzss | System::Sbas)
        && rest == "1C"
    {
        Some(b'A') // L1C/A, C `src/convrnx.c:128`
    } else if version >= VERSION_2_12
        && matches!(system, System::Gps | System::Qzss)
        && matches!(rest, "1S" | "1L" | "1X")
    {
        Some(b'B') // L1C
    } else if version >= VERSION_2_12
        && matches!(system, System::Gps | System::Qzss)
        && matches!(rest, "2S" | "2L" | "2X")
    {
        Some(b'C') // L2C
    } else if version >= VERSION_2_12 && system == System::Glonass && rest == "1C" {
        Some(b'A') // L1C/A
    } else if version >= VERSION_2_12 && system == System::Glonass && rest == "2C" {
        Some(b'D') // L2C/A
    } else if system == System::BeiDou && matches!(rest, "2I" | "2Q" | "2X") {
        Some(b'2') // B1_2
    } else {
        None
    };
    let letter = kind.letter() as u8;
    if let Some(second) = new_rest {
        return ObservationTypeV2::from_valid(kind, [letter, second]);
    }
    let is_pseudorange = kind == ObservationKind::Pseudorange;
    let band = rest.as_bytes().first().copied().unwrap_or(b'1');
    match (is_pseudorange, rest) {
        (true, "1P" | "1W" | "1Y" | "1N") => ObservationTypeV2::from_valid(kind, *b"P1"), // L1P, P(Y)
        (true, "2P" | "2W" | "2Y" | "2N" | "2D") => ObservationTypeV2::from_valid(kind, *b"P2"), // L2P, P(Y)
        _ => ObservationTypeV2::from_valid(kind, [letter, band]),
    }
}

/// Orders the codes of one system. C: `sort_obstype`, `src/convrnx.c:378-392`. The loop
/// is the exchange loop of C as it is, not a stable sort: for equal keys the result is
/// the one of C. Key: frequency index (no index is -1), then priority (none is 0).
fn sort_obstype(system: System, entries: &mut [(Code, ObsKinds)]) {
    let key = |code: Code| {
        (
            code.frequency_index(system),
            code.priority(system).unwrap_or(0),
        )
    };
    for i in 0..entries.len().saturating_sub(1) {
        for j in i + 1..entries.len() {
            let (first, second) = (key(entries[i].0), key(entries[j].0));
            // `idx1<idx2||(idx1==idx2&&pri1>=pri2)` keeps the pair, C
            // `src/convrnx.c:388`.
            if first.0 < second.0 || (first.0 == second.0 && first.1 >= second.1) {
                continue;
            }
            entries.swap(i, j);
        }
    }
}

/// The observation types of the header. C: `sort_obstype` and `setopt_obstype` for each
/// system (`src/convrnx.c:839-841`, `394-456`).
///
/// * `version`: RINEX version number, 210 to 212 or 300 to 305 (`rnxver`; C takes every
///   number up to 299 as version 2).
/// * `seen`: for each system and code seen in the data, the kinds seen, one entry for
///   each pair, in the order that C collects them (`scan_file`, `src/convrnx.c:779-804`).
/// * `systems`: systems of the file (`navsys`); other systems get no type.
/// * `frequencies`: value of `-f`, 1 to 7 (KD-OT2).
/// * `mask`: signal mask; `kinds`: kinds asked for (`-od`, `-os`).
///
/// Version 3 gives one list for each system ([`ObsTypes::set`]). Version 2 gives one list
/// for all systems, in the order G R E J S C I (C `navsys`, `src/convrnx.c:91-93`), with
/// the names of [`version2_type`] and no duplicate ([`ObsTypes::set_version2`]). A list
/// has at most 64 types (`MAXOBSTYPE`).
///
/// # Errors
///
/// [`Error::ObsTypes`] for `frequencies` outside 1 to 7 (KD-OT2).
/// [`Error::UnsupportedVersion`] for version 400 and above (KD-OT3).
pub fn select_obs_types(
    version: u16,
    seen: &[(System, Code, ObsKinds)],
    systems: &[System],
    frequencies: u8,
    mask: &SignalMask,
    kinds: ObsKinds,
) -> Result<ObsTypes, Error> {
    if !(1..=FREQUENCY_OPTION_MAX).contains(&frequencies) {
        return Err(Error::ObsTypes {
            reason: "-f is outside 1 to 7",
        });
    }
    if version >= VERSION_4_FIRST {
        return Err(unsupported_version(version));
    }
    let is_version_2 = version <= VERSION_2_LAST;
    let mut types = ObsTypes::new();
    let mut list_2: Vec<ObservationTypeV2> = Vec::new();
    for (index, &system) in RNX_SYSTEMS.iter().enumerate() {
        if !systems.contains(&system) {
            continue;
        }
        let mut entries: Vec<(Code, ObsKinds)> = seen
            .iter()
            .filter(|(seen_system, ..)| *seen_system == system)
            .map(|&(_, code, seen_kinds)| (code, seen_kinds))
            .collect();
        sort_obstype(system, &mut entries);
        let mut list_3: Vec<ObservationType> = Vec::new();
        for (code, seen_kinds) in entries {
            if code.frequency_index(system).is_none()
                || !frequency_allowed(frequencies, system, code)
                || !mask.allows(system, code)
                || !version_has_code(version, index, code)
            {
                continue;
            }
            for kind in ObservationKind::ALL {
                if !kinds.has(kind) || !seen_kinds.has(kind) {
                    continue;
                }
                let name = ObservationType::new(kind, code);
                if kind == ObservationKind::Pseudorange && code.rinex().ends_with('N') {
                    continue; // codeless, C `src/convrnx.c:436`
                }
                if is_version_2 {
                    let name = version2_type(version, system, name);
                    if !list_2.contains(&name) && list_2.len() < MAX_OBS_TYPES {
                        list_2.push(name);
                    }
                } else if list_3.len() < MAX_OBS_TYPES {
                    list_3.push(name);
                }
            }
        }
        if !is_version_2 {
            types.set(system, list_3);
        }
    }
    if is_version_2 {
        types.set_version2(list_2);
    }
    Ok(types)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kinds from letters of C `type_str` (`CLDS`).
    fn kinds(letters: &str) -> ObsKinds {
        ObsKinds::new(
            letters.contains('C'),
            letters.contains('L'),
            letters.contains('D'),
            letters.contains('S'),
        )
    }

    /// Types of version 3 from texts.
    fn list_3(list: &[&str]) -> Vec<ObservationType> {
        list.iter()
            .map(|text| text.parse().expect("a type of version 3"))
            .collect()
    }

    /// Expected `ObsTypes` of version 3 with one system list.
    fn types_3(system: System, list: &[&str]) -> ObsTypes {
        let mut types = ObsTypes::new();
        types.set(system, list_3(list));
        types
    }

    /// Expected `ObsTypes` of version 2.
    fn types_2(list: &[&str]) -> ObsTypes {
        let mut types = ObsTypes::new();
        let names = list
            .iter()
            .map(|text| text.parse().expect("a name of version 2"));
        types.set_version2(names.collect());
        types
    }

    /// Property: for every version, system, kind and code of the table, the name of
    /// `version2_type` parses back to itself and has the kind of the input. The codes
    /// are the 70 of `VER3_BANDS` and `VER3_ATTRIBUTES` (C `obscodes` order).
    #[test]
    fn version2_type_gives_a_valid_name_for_every_type() {
        let codes: Vec<Code> = VER3_BANDS
            .chars()
            .zip(VER3_ATTRIBUTES.chars())
            .map(|(band, attribute)| Code::from_rinex(&format!("{band}{attribute}")).unwrap())
            .collect();
        assert_eq!(codes.len(), 70);
        for version in [210, 211, 212] {
            for system in RNX_SYSTEMS {
                for kind in ObservationKind::ALL {
                    for &code in &codes {
                        let name = version2_type(version, system, ObservationType::new(kind, code));
                        assert_eq!(
                            name.as_str().parse::<ObservationTypeV2>().ok(),
                            Some(name),
                            "{version} {system:?} {kind:?} {code:?}"
                        );
                        assert_eq!(name.kind(), kind);
                        assert!(version >= VERSION_2_12 || !name.is_2_12_name());
                    }
                }
            }
        }
    }

    /// One row for each branch of `convcode`, versions 2.11 and 2.12. By hand from
    /// `src/convrnx.c:126-163`: rows are (version, system, type 3, type 2).
    #[test]
    fn convcode_branches() {
        use System::{BeiDou as Bds, Galileo as Gal, Glonass as Glo, Gps, Qzss, Sbas};
        let rows = [
            // Lines 128-131: L1C/A of GPS, QZSS, SBAS from 2.12, second char `A`.
            (212, Gps, "C1C", "CA"),
            (212, Qzss, "L1C", "LA"),
            (212, Sbas, "S1C", "SA"),
            (211, Gps, "C1C", "C1"),
            (211, Sbas, "L1C", "L1"),
            (212, Gal, "C1C", "C1"),
            // Lines 132-136: L1C of GPS and QZSS from 2.12, `B`; SBAS has no such branch.
            (212, Gps, "C1S", "CB"),
            (212, Qzss, "L1L", "LB"),
            (212, Gps, "D1X", "DB"),
            (211, Gps, "C1S", "C1"),
            (212, Sbas, "C1S", "C1"),
            // Lines 137-141: L2C of GPS and QZSS from 2.12, `C`.
            (212, Gps, "C2S", "CC"),
            (212, Qzss, "L2L", "LC"),
            (212, Gps, "S2X", "SC"),
            (211, Gps, "L2X", "L2"),
            (212, Gps, "C2C", "C2"),
            // Lines 142-147: GLONASS L1C/A is `A`, L2C/A is `D`, from 2.12.
            (212, Glo, "C1C", "CA"),
            (212, Glo, "L2C", "LD"),
            (211, Glo, "C1C", "C1"),
            (211, Glo, "L2C", "L2"),
            // Lines 148-151: BeiDou 2I, 2Q, 2X give `2`, every version.
            (211, Bds, "C2I", "C2"),
            (212, Bds, "L2Q", "L2"),
            (212, Bds, "S2X", "S2"),
            // Lines 152-155: C1P, C1W, C1Y, C1N give P1, any system and version.
            (211, Gps, "C1P", "P1"),
            (212, Glo, "C1P", "P1"),
            (211, Gal, "C1W", "P1"),
            (212, Gps, "C1Y", "P1"),
            (211, Gps, "C1N", "P1"),
            // Lines 156-159: C2P, C2W, C2Y, C2N, C2D give P2.
            (211, Gps, "C2P", "P2"),
            (212, Gps, "C2W", "P2"),
            (211, Gps, "C2Y", "P2"),
            (212, Glo, "C2N", "P2"),
            (211, Gps, "C2D", "P2"),
            // Lines 160-162: cut to 2 chars; the phase, Doppler and strength of P1 stay.
            (212, Gps, "L1P", "L1"),
            (211, Gps, "D2W", "D2"),
            (212, Gal, "C5Q", "C5"),
            (211, Glo, "C2C", "C2"),
        ];
        for (version, system, type3, expected) in rows {
            let type3 = type3.parse().expect("a type of version 3");
            assert_eq!(
                version2_type(version, system, type3).as_str(),
                expected,
                "{version} {system:?} {type3}"
            );
        }
    }

    /// Rows of C `ver3code`, typed from `src/convrnx.c:101-107`, in the order GPS, GLO,
    /// GAL, QZS, SBS, BDS, IRN.
    const C_VER3_ROWS: [&str; 7] = [
        "00000000...0.0000000000000............................................",
        "00...........0....0..........44.4..........222...................444..",
        "0........0000..........0000000000...000...............................",
        "2.....22...22..222.....222......2422....................4444..........",
        "0......................000............................................",
        ".4...455.4.45....1.......41114..15....41111............444..44444...55",
        ".........................3......................3333333...............",
    ];

    /// The two rows of codes of C `src/convrnx.c:99-100`: band digits, then attributes.
    const C_VER3_CODES: [&str; 2] = [
        "1111111111111222222222255577766666668882266333115559999155567778844466",
        "CPWYMNSLEABXZCDSLXPWYMNIQXIQXABCXZSLIQXIQIQIQXIQABCABCXDDPZEDPZDPABXDP",
    ];

    /// Every system, code and version 3.00 to 3.05 follows the rule of
    /// `src/convrnx.c:422-428` on the C table: the digit must be `0` or above and not
    /// above `0` plus the minor version. Version 2 takes every code.
    #[test]
    fn ver3code_rule_for_every_code() {
        let [bands, attributes] = C_VER3_CODES;
        assert_eq!(bands.len(), 70);
        assert_eq!(attributes.len(), 70);
        for (system_index, row) in C_VER3_ROWS.iter().enumerate() {
            assert_eq!(row.len(), 70);
            for column in 0..70 {
                let text = format!(
                    "{}{}",
                    &bands[column..=column],
                    &attributes[column..=column]
                );
                let code = Code::from_rinex(&text).expect("column is a code");
                let digit = row.as_bytes()[column];
                for minor in 0..=5u16 {
                    let expected = digit >= b'0' && u16::from(digit) <= u16::from(b'0') + minor;
                    assert_eq!(
                        version_has_code(300 + minor, system_index, code),
                        expected,
                        "system {system_index} code {text} version 3.0{minor}"
                    );
                }
                assert!(version_has_code(211, system_index, code));
            }
        }
    }

    /// Some digits of the C table, by hand from `src/convrnx.c:101-107`: QZSS `1C` is `2`
    /// (3.02), BeiDou `2I` is `1` (3.01), BeiDou `1P` is `4` (3.04), GPS `1Z` is `.`
    /// (never).
    #[test]
    fn ver3code_known_digits() {
        let qzss = 3;
        let bds = 5;
        assert!(!version_has_code(301, qzss, Code::L1C));
        assert!(version_has_code(302, qzss, Code::L1C));
        assert!(!version_has_code(300, bds, Code::L2I));
        assert!(version_has_code(301, bds, Code::L2I));
        assert!(!version_has_code(303, bds, Code::L1P));
        assert!(version_has_code(304, bds, Code::L1P));
        assert!(!version_has_code(305, 0, Code::L1Z));
    }

    /// `-mask GL1C,EL1X`, by hand from `app/consapp/convbin/convbin.c` lines 321-343 and
    /// 551-557: only the listed signals stay.
    #[test]
    fn mask_only_listed() {
        let mask = SignalMask::only("GL1C,EL1X").unwrap();
        assert!(mask.allows(System::Gps, Code::L1C));
        assert!(mask.allows(System::Galileo, Code::L1X));
        assert!(!mask.allows(System::Gps, Code::L1W));
        assert!(!mask.allows(System::Galileo, Code::L1C));
        assert!(!mask.allows(System::Glonass, Code::L1C));
        // Same code, other system: the mask is per system.
        assert!(!mask.allows(System::Galileo, Code::L2W));
        assert_eq!(
            SignalMask::only("GL1C,GL1C").unwrap(),
            SignalMask::only("GL1C").unwrap()
        );
    }

    /// `-nomask GL2X`, `convbin.c:558-560`: only the listed signals go; a second
    /// `-nomask` and a `-nomask` after `-mask` work on the state that is there.
    #[test]
    fn mask_remove_listed() {
        let mut mask = SignalMask::new();
        assert!(mask.allows(System::Gps, Code::L2X));
        mask.remove("GL2X").unwrap();
        assert!(!mask.allows(System::Gps, Code::L2X));
        assert!(mask.allows(System::Gps, Code::L2W));
        assert!(mask.allows(System::Qzss, Code::L2X));
        mask.remove("GL2X,GL2W").unwrap();
        assert!(!mask.allows(System::Gps, Code::L2W));
        // `-mask GL1C,GL2X` then `-nomask GL2X`: only GL1C stays.
        let mut mask = SignalMask::only("GL1C,GL2X").unwrap();
        mask.remove("GL2X").unwrap();
        assert_eq!(mask, SignalMask::only("GL1C").unwrap());
        assert!(!mask.allows(System::Gps, Code::L2X));
        assert!(mask.allows(System::Gps, Code::L1C));
    }

    /// Property (source 5, no C result): the order of the tokens does not change the
    /// mask. Equal signals give equal masks, for `only` and for `remove`.
    #[test]
    fn mask_equality_ignores_token_order() {
        assert_eq!(
            SignalMask::only("GL1C,EL1X").unwrap(),
            SignalMask::only("EL1X,GL1C").unwrap()
        );
        let mut first = SignalMask::new();
        first.remove("GL2X,EL7Q").unwrap();
        let mut second = SignalMask::new();
        second.remove("EL7Q,GL2X").unwrap();
        assert_eq!(first, second);
        let mut third = SignalMask::new();
        third.remove("EL7Q").unwrap();
        third.remove("GL2X").unwrap();
        assert_eq!(first, third);
        assert_ne!(first, SignalMask::new());
    }

    /// Letters of the systems of C `setmask` (`convbin.c:330-337`): G R E J S C I.
    #[test]
    fn mask_system_letters() {
        let rows = [
            ('G', System::Gps),
            ('R', System::Glonass),
            ('E', System::Galileo),
            ('J', System::Qzss),
            ('S', System::Sbas),
            ('C', System::BeiDou),
            ('I', System::Navic),
        ];
        for (letter, system) in rows {
            let mask = SignalMask::only(&format!("{letter}L1C")).unwrap();
            assert!(mask.allows(system, Code::L1C), "{letter}");
            for (_, other) in rows.iter().filter(|(have, _)| *have != letter) {
                assert!(!mask.allows(*other, Code::L1C), "{letter}");
            }
        }
    }

    /// KD-OT1: each token that C skips gives an error with the token. Empty pieces are
    /// skipped as C does (`strtok_r`, `convbin.c:328`). By hand from `convbin.c:329`,
    /// `337`, `339`.
    #[test]
    fn mask_bad_tokens_and_empty_pieces() {
        let bad = [
            "GL1",   // shorter than 4 chars, line 329
            "G1C",   // short, no `L`
            "GX1C",  // `p[1]` is not `L`, line 329
            "gL1C",  // letter is not a system letter, line 337
            "LL1C",  // C letter `L` is no system here, line 337
            "GL1CC", // `obs2code("1CC")` is none, line 339
            "GL9Z",  // `obs2code("9Z")` is none
            "GL",    // short
            " GL1C", // blank before the letter
        ];
        for token in bad {
            let text = format!("EL1X,{token},JL1C");
            let Err(Error::SignalMask { token: got }) = SignalMask::only(&text) else {
                panic!("{token} must be an error");
            };
            assert_eq!(got, token);
        }
        // A bad token leaves the mask as it was.
        let mut mask = SignalMask::only("GL1C").unwrap();
        let before = mask.clone();
        assert!(mask.remove("GL1C,XL1C").is_err());
        assert_eq!(mask, before);
        // Empty pieces: no error, as C.
        let mask = SignalMask::only("GL1C,,EL1X,").unwrap();
        assert_eq!(mask, SignalMask::only("GL1C,EL1X").unwrap());
        assert_eq!(
            SignalMask::only("").unwrap(),
            SignalMask::only(",,").unwrap()
        );
        assert!(!SignalMask::only("").unwrap().allows(System::Gps, Code::L1C));
    }

    /// `-f 1` to `-f 7`. By hand from `app/consapp/convbin/convbin.c:606-612`: bit
    /// `idx` is set when `idx < nf`; 7 sets the same 6 bits as 6. Frequency indices
    /// from the table of `Code::frequency_index` (`src/rtkcmn.c:611-706`): GPS 1C 0, 2W
    /// 1, 5Q 2; Galileo 6C 3; BeiDou 1P 4 (B1C), 8X 5 (B2ab).
    #[test]
    fn frequencies_option() {
        let rows = [
            (System::Gps, Code::L1C, 0usize),
            (System::Gps, Code::L2W, 1),
            (System::Gps, Code::L5Q, 2),
            (System::Galileo, Code::L6C, 3),
            (System::BeiDou, Code::L1P, 4),
            (System::BeiDou, Code::L8X, 5),
        ];
        for (system, code, index) in rows {
            for frequencies in 1..=7u8 {
                let expected = index < usize::from(frequencies.min(6));
                assert_eq!(
                    frequency_allowed(frequencies, system, code),
                    expected,
                    "{system:?} {code} -f {frequencies}"
                );
            }
        }
        // No frequency index: GPS has no band 7.
        for frequencies in 1..=7u8 {
            assert!(!frequency_allowed(frequencies, System::Gps, Code::L7Q));
        }
        // `-f 0`: no bit, C `app/consapp/convbin/convbin.c:606`.
        assert!(!frequency_allowed(0, System::Gps, Code::L1C));
    }

    /// `sort_obstype` (`src/convrnx.c:378-392`), by hand. Priorities of GPS (`codepris`,
    /// `src/rtkcmn.c:271`, `getcodepri` `814-839`): L1 `CPYWMNSLX` gives C 14 and W 11;
    /// L2 `CPYWMNDLSX` gives W 11 and L 7; L5 `IQX`.
    #[test]
    fn sort_by_frequency_then_priority() {
        let gps = System::Gps;
        let mut entries: Vec<(Code, ObsKinds)> =
            [Code::L2W, Code::L1C, Code::L5Q, Code::L1W, Code::L2L]
                .iter()
                .map(|code| (*code, kinds("C")))
                .collect();
        sort_obstype(gps, &mut entries);
        let order: Vec<Code> = entries.iter().map(|(code, _)| *code).collect();
        assert_eq!(
            order,
            [Code::L1C, Code::L1W, Code::L2W, Code::L2L, Code::L5Q]
        );
    }

    /// A code with no frequency index has index -1 and goes first (`src/convrnx.c:388`,
    /// `idx1<idx2` is false for the pair `(L1C, L7Q)` and the codes swap). Kinds travel
    /// with the code.
    #[test]
    fn sort_no_index_first_and_kinds_follow() {
        let mut entries = vec![(Code::L1C, kinds("L")), (Code::L7Q, kinds("D"))];
        sort_obstype(System::Gps, &mut entries);
        assert_eq!(entries, [(Code::L7Q, kinds("D")), (Code::L1C, kinds("L"))]);
    }

    /// The exchange loop of C is not stable. GPS `L1Z`, `L1E` have no letter in
    /// `CPYWMNSLX` (priority 0, `src/rtkcmn.c:839`), `L1C` has 14. By hand, loop of
    /// `src/convrnx.c:383-391` on `[Z, E, C]`: pair (0,1) equal keys, kept; pair (0,2)
    /// `0>=14` false, swap gives `[C, E, Z]`; pair (1,2) equal keys, kept. A stable sort
    /// gives `[C, Z, E]`.
    #[test]
    fn sort_is_the_exchange_loop_of_c() {
        let mut entries: Vec<(Code, ObsKinds)> = [Code::L1Z, Code::L1E, Code::L1C]
            .iter()
            .map(|code| (*code, kinds("C")))
            .collect();
        sort_obstype(System::Gps, &mut entries);
        let order: Vec<Code> = entries.iter().map(|(code, _)| *code).collect();
        assert_eq!(order, [Code::L1C, Code::L1E, Code::L1Z]);
    }

    fn select_all(version: u16, seen: &[(System, Code, ObsKinds)], systems: &[System]) -> ObsTypes {
        select_obs_types(version, seen, systems, 6, &SignalMask::new(), kinds("CLDS")).unwrap()
    }

    /// Version 3.04, GPS: order, kinds seen, codeless `C1N`, code with no frequency. By
    /// hand from `src/convrnx.c:394-456`.
    #[test]
    fn select_version_3_gps() {
        let seen = [
            (System::Gps, Code::L2W, kinds("CLS")),
            (System::Gps, Code::L1C, kinds("CLDS")),
            (System::Gps, Code::L5Q, kinds("LS")),
            (System::Gps, Code::L1N, kinds("CL")),
            (System::Gps, Code::L7Q, kinds("CLDS")),
        ];
        let types = select_all(304, &seen, &RNX_SYSTEMS);
        // L1C and L1N (priority 14 and 9), L2W, L5Q; `C1N` is codeless (line 436); L7Q
        // has no frequency (lines 409-411).
        let expected = types_3(
            System::Gps,
            &[
                "C1C", "L1C", "D1C", "S1C", "L1N", "C2W", "L2W", "S2W", "L5Q", "S5Q",
            ],
        );
        assert_eq!(types, expected);
        // Kinds asked for: code and phase only (C default, `convbin.c:434`).
        let types =
            select_obs_types(304, &seen, &RNX_SYSTEMS, 6, &SignalMask::new(), kinds("CL")).unwrap();
        let expected = types_3(System::Gps, &["C1C", "L1C", "L1N", "C2W", "L2W", "L5Q"]);
        assert_eq!(types, expected);
        // No kind asked for: no type.
        let types =
            select_obs_types(304, &seen, &RNX_SYSTEMS, 6, &SignalMask::new(), kinds("")).unwrap();
        assert_eq!(types, ObsTypes::new());
    }

    /// Version rule on BeiDou: `2I` and `7I` are `1` (3.01), `1P` is `4` (3.04), C table
    /// row `src/convrnx.c:106`. Sort: B1I 0, B2b 1, B1C 4.
    #[test]
    fn select_version_3_by_minor_version() {
        let seen = [
            (System::BeiDou, Code::L1P, kinds("CL")),
            (System::BeiDou, Code::L7I, kinds("CL")),
            (System::BeiDou, Code::L2I, kinds("CL")),
        ];
        let systems = [System::BeiDou];
        assert_eq!(select_all(300, &seen, &systems), ObsTypes::new());
        let two = ["C2I", "L2I", "C7I", "L7I"];
        assert_eq!(
            select_all(301, &seen, &systems),
            types_3(System::BeiDou, &two)
        );
        assert_eq!(
            select_all(303, &seen, &systems),
            types_3(System::BeiDou, &two)
        );
        let three = ["C2I", "L2I", "C7I", "L7I", "C1P", "L1P"];
        assert_eq!(
            select_all(304, &seen, &systems),
            types_3(System::BeiDou, &three)
        );
        assert_eq!(
            select_all(305, &seen, &systems),
            types_3(System::BeiDou, &three)
        );
        // Version 2 has no table: the same codes, names of version 2 (`C1P` gives `P1`).
        assert_eq!(
            select_all(211, &seen, &systems),
            types_2(&["C2", "L2", "C7", "L7", "P1", "L1"])
        );
    }

    /// Version 2: one list for all systems in the order GPS, GLONASS, no duplicate. By
    /// hand from `src/convrnx.c:438-449`: 2.11 keeps `C1`, 2.12 gives `CA` and `P1`.
    #[test]
    fn select_version_2_one_list() {
        let seen = [
            // Seen order GLONASS first: the list still has GPS first (system loop order).
            (System::Glonass, Code::L1C, kinds("CL")),
            (System::Glonass, Code::L2C, kinds("CL")),
            (System::Gps, Code::L1C, kinds("CL")),
            (System::Gps, Code::L1W, kinds("CL")),
            (System::Gps, Code::L2W, kinds("CL")),
        ];
        let systems = [System::Gps, System::Glonass];
        // 2.11: GPS C1 L1; then P1 (C1W), L1 is a duplicate; then P2 (C2W) L2; GLONASS C1
        // and L1 are duplicates, C2 is new, L2 is a duplicate.
        assert_eq!(
            select_all(211, &seen, &systems),
            types_2(&["C1", "L1", "P1", "P2", "L2", "C2"])
        );
        // 2.12: GPS CA LA | P1 L1 | P2 L2 | GLONASS CA, LA duplicates; CD LD new.
        assert_eq!(
            select_all(212, &seen, &systems),
            types_2(&["CA", "LA", "P1", "L1", "P2", "L2", "CD", "LD"])
        );
        // Only GLONASS in `navsys`: GPS codes are not used.
        assert_eq!(
            select_all(211, &seen, &[System::Glonass]),
            types_2(&["C1", "L1", "C2", "L2"])
        );
    }

    /// `systems` gates the lists of version 3, and the mask and `-f` filter the codes. By
    /// hand from `src/convrnx.c:406`, `412-414`.
    #[test]
    fn select_systems_mask_and_frequencies() {
        let seen = [
            (System::Gps, Code::L1C, kinds("CL")),
            (System::Gps, Code::L2W, kinds("CL")),
            (System::Gps, Code::L5Q, kinds("CL")),
            (System::Galileo, Code::L1X, kinds("CL")),
            (System::Galileo, Code::L7Q, kinds("CL")),
        ];
        let both = [System::Gps, System::Galileo];
        let mut expected = ObsTypes::new();
        expected.set(System::Gps, list_3(&["C1C", "L1C"]));
        // `-f 1`: only index 0.
        let one = select_obs_types(
            304,
            &seen,
            &[System::Gps],
            1,
            &SignalMask::new(),
            kinds("CL"),
        );
        assert_eq!(one.unwrap(), expected);
        // `-f 2`: GPS L1C, L2W and Galileo L1X, L7Q (E5b has index 1).
        let mut expected = ObsTypes::new();
        expected.set(System::Gps, list_3(&["C1C", "L1C", "C2W", "L2W"]));
        expected.set(System::Galileo, list_3(&["C1X", "L1X", "C7Q", "L7Q"]));
        let two = select_obs_types(304, &seen, &both, 2, &SignalMask::new(), kinds("CL"));
        assert_eq!(two.unwrap(), expected);
        // `-f 7` equals `-f 6`.
        let six = select_obs_types(304, &seen, &both, 6, &SignalMask::new(), kinds("CL"));
        let seven = select_obs_types(304, &seen, &both, 7, &SignalMask::new(), kinds("CL"));
        assert_eq!(six.unwrap(), seven.unwrap());
        // `-mask GL1C,EL7Q`: GPS L1C and Galileo E5b Q only.
        let mask = SignalMask::only("GL1C,EL7Q").unwrap();
        let masked = select_obs_types(304, &seen, &both, 6, &mask, kinds("CL")).unwrap();
        let mut expected = ObsTypes::new();
        expected.set(System::Gps, list_3(&["C1C", "L1C"]));
        expected.set(System::Galileo, list_3(&["C7Q", "L7Q"]));
        assert_eq!(masked, expected);
        // `-nomask GL2W,EL1X` on the default mask.
        let mut mask = SignalMask::new();
        mask.remove("GL2W,EL1X").unwrap();
        let removed = select_obs_types(304, &seen, &both, 6, &mask, kinds("CL")).unwrap();
        let mut expected = ObsTypes::new();
        expected.set(System::Gps, list_3(&["C1C", "L1C", "C5Q", "L5Q"]));
        expected.set(System::Galileo, list_3(&["C7Q", "L7Q"]));
        assert_eq!(removed, expected);
    }

    /// KD-OT2 and KD-OT3.
    #[test]
    fn select_input_errors() {
        let mask = SignalMask::new();
        for frequencies in [0, 8, 255] {
            let result = select_obs_types(304, &[], &RNX_SYSTEMS, frequencies, &mask, kinds("CL"));
            assert!(
                matches!(result, Err(Error::ObsTypes { .. })),
                "-f {frequencies}"
            );
        }
        for frequencies in 1..=7 {
            assert!(
                select_obs_types(304, &[], &RNX_SYSTEMS, frequencies, &mask, kinds("CL")).is_ok()
            );
        }
        // The value is as C prints it, `opt->rnxver/100.0` (`src/rinex.c:2299`).
        let result = select_obs_types(400, &[], &RNX_SYSTEMS, 6, &mask, kinds("CL"));
        assert!(matches!(result, Err(Error::UnsupportedVersion { version }) if version == 4.0));
    }

    /// At most 64 types in a list (`nobs<MAXOBSTYPE`, `src/convrnx.c:447`, `451`). GPS
    /// 3.05 has 22 codes in the table `ver3code` (`src/convrnx.c:101`): 88 types with 4
    /// kinds, 86 when the codeless `C1N` and `C2N` are left out. The sort order is by
    /// frequency and by priority (`codepris` GPS L1 `CPYWMNSLX`, L2 `CPYWMNDLSX`,
    /// `src/rtkcmn.c:271`); the types of the first codes in that order: 1C 1P 1Y 1W 1M (4
    /// each), 1N (3), 1S 1L 1X (4 each) = 35; 2C 2P 2Y 2W 2M (4 each) = 55; 2N (3) = 58;
    /// 2D (4) = 62; 2L gives 2 of 4, to 64.
    #[test]
    fn select_cap_of_64() {
        let order = [
            "1C", "1P", "1Y", "1W", "1M", "1N", "1S", "1L", "1X", "2C", "2P", "2Y", "2W", "2M",
            "2N", "2D", "2L", "2S", "2X", "5I", "5Q", "5X",
        ];
        // Seen in reverse order, so the sort has work to do.
        let seen: Vec<(System, Code, ObsKinds)> = order
            .iter()
            .rev()
            .map(|text| (System::Gps, Code::from_rinex(text).unwrap(), kinds("CLDS")))
            .collect();
        let mut expected: Vec<String> = Vec::new();
        for text in order {
            for letter in ["C", "L", "D", "S"] {
                if letter != "C" || !text.ends_with('N') {
                    expected.push(format!("{letter}{text}"));
                }
            }
        }
        assert_eq!(expected.len(), 86);
        expected.truncate(64);
        assert_eq!(expected.last().map(String::as_str), Some("L2L"));
        let types = select_all(305, &seen, &[System::Gps]);
        assert_eq!(
            types,
            types_3(
                System::Gps,
                &expected.iter().map(String::as_str).collect::<Vec<_>>()
            )
        );
    }
}
