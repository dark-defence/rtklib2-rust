// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! RINEX observation writer: header and epoch records, text of C.
//!
//! Port of `outrnxobsh` (header, `src/rinex.c:2280-2355`) and `outrnxobsb` (epoch,
//! `src/rinex.c:2472-2594`) with their helpers. Text goes into `core::fmt::Write`; no
//! file, no clock (epic D3, D9). Versions 2.10, 2.11, 2.12, 3.00 to 3.05.
//!
//! Version 2 mask rule (`src/rinex.c:2497-2501`, `2529-2531`): satellite filter uses GPS
//! mask and GPS type list for every system; field write uses mask of satellite system.
//!
//! [`Error::TextWrite`]: sink failed. Text written before the failure stays in `out`.
//!
//! # Known differences from C
//!
//! * KD-O1: text field cut and padded by chars; C counts bytes (`%-20.20s`). Same for
//!   ASCII.
//! * KD-O2: version outside 2.10 to 2.12 and 3.00 to 3.05 gives
//!   [`Error::UnsupportedVersion`]. C writes any number (epic D8).
//! * KD-O3: type list that does not fit the version, or type text that is not 2 or 3
//!   ASCII chars, gives [`Error::ObsTypes`]. C has one list for version 2, takes text as
//!   is.
//! * KD-O4: phase shift of every type is 0 (header has no field for it). C takes
//!   `opt->shift`; `convbin` never sets `phshift`, so `setopt_phshift` does not run
//!   (`src/convrnx.c:851-853`). Record shift `dL` is 0 too (`src/rinex.c:2550`).
//! * KD-O5: strength digit always blank. C writes it from `Pstd` and `Lstd`
//!   (`src/rinex.c:2557-2565`); [`SignalObs`] has no deviation field.
//! * KD-O6: epoch flag 5 (event record, `outrinexevent`, `src/rinex.c:2508-2510`,
//!   `2588-2589`) not written. RR-111 adds it. [`write_obs_epoch`] writes flag 0.
//! * KD-O7: no limit of 100 comments (`MAXCOMMENT`, `src/rtklib.h:282`), none of 64 chars
//!   per comment before the cut to 60.
//! * KD-O8: NaN value prints `NaN`; C `printf` prints `nan` (or `-nan` on some systems).
//!   Same rule as `.pos` writer (`crate::pos`). Infinite observation value is NaN after
//!   modulo (C `fmod(obs,1e9)`, `src/rinex.c:2363`), so prints `NaN` too. Infinite
//!   GLONASS bias (`%8.3f`, `src/rinex.c:2219`): `inf` or `-inf` in both. C path has no
//!   filter: RXM-RAWX takes `prMes`, `cpMes`, `doMes` as sent (`src/rcv/ublox.c:444-446`;
//!   only `trkStat` sets 0, `:456-457`), `convobs` passes them on
//!   (`src/convrnx.c:1038-1098`), `outrnxobsb` writes them (`src/rinex.c:2559`, `2565`,
//!   `2568`).
//! * K4: [`Time::to_calendar`] floors, C divides toward zero; differ only before 1970.

use core::fmt::Write;

use rtklib2_core::obs::{ObsEpoch, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;

use super::header_text::{
    write_comment_lines, write_content_line, write_end_of_header, write_label, write_program_line,
    write_text_field, write_version_line,
};
use crate::Error;

/// Number of systems of the RINEX tables. C: `RNX_NUMSYS`, `src/rtklib.h:148`.
const RNX_NUMSYS: usize = 7;

/// The systems in the order of the C tables `RNX_SYS_*` (`src/rtklib.h:141-147`,
/// `navsys` at `src/rinex.c:133-135`). The letters of `System::letter` are the C
/// `syscodes` (`src/rinex.c:137`).
const RNX_SYSTEMS: [System; RNX_NUMSYS] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::Sbas,
    System::BeiDou,
    System::Navic,
];

/// Index of GPS in `RNX_SYSTEMS`. C: `RNX_SYS_GPS`, `src/rtklib.h:141`. Version 2 has one
/// type list, the one of GPS (`src/rinex.c:2099`, `2497`).
const RNX_SYS_GPS: usize = 0;

/// Most satellites of an epoch that the writer takes. C: `MAXOBS`, `src/rtklib.h:253`,
/// loop `src/rinex.c:2483`.
const MAXOBS: usize = 96;

/// Last version of the RINEX 2 layout. C: `opt->rnxver<=299`, `src/rinex.c:2329`.
const VERSION_2_LAST: u16 = 299;

/// First version of the RINEX 3 layout. C: `opt->rnxver>=300`, `src/rinex.c:2311`.
const VERSION_3_FIRST: u16 = 300;

/// First version with `SYS / PHASE SHIFT`. C: `opt->rnxver>=301`, `src/rinex.c:2347`.
const VERSION_PHASE_SHIFT: u16 = 301;

/// First version with `GLONASS SLOT / FRQ #` and `GLONASS COD/PHS/BIS`, and the version
/// that names BeiDou B2 types as B1. C: `opt->rnxver>=302`, `src/rinex.c:2350`; `==302`,
/// `src/rinex.c:2133`.
const VERSION_GLONASS_LINES: u16 = 302;

/// First version that has the version 2 type codes of RINEX 2.12. C: `rnxver>=212`,
/// `src/rinex.c:2407`.
const VERSION_2_12: u16 = 212;

/// The versions that the writer takes: 2.10 to 2.12 and 3.00 to 3.05 (epic D8).
const VERSIONS_2: core::ops::RangeInclusive<u16> = 210..=VERSION_2_12;

/// See [`VERSIONS_2`].
const VERSIONS_3: core::ops::RangeInclusive<u16> = VERSION_3_FIRST..=305;

/// Types of the version 2 list on one line. C: `i%9==8`, `src/rinex.c:2106`.
const V2_TYPES_PER_LINE: usize = 9;

/// Width of a version 2 type. C: `%6s`, `src/rinex.c:2104`.
const V2_TYPE_WIDTH: usize = 6;

/// Types of a version 3 list on one line. C: `j%13==12`, `src/rinex.c:2137`.
const V3_TYPES_PER_LINE: usize = 13;

/// Width of a version 3 type with its blank. C: `" %3s"`, `src/rinex.c:2135`.
const V3_TYPE_WIDTH: usize = 4;

/// Blanks before the continuation of a version 3 type list. C: `"      "`,
/// `src/rinex.c:2127`.
const V3_CONTINUATION: &str = "      ";

/// Blanks before the continuation of a version 2 type list. C: `"      "`,
/// `src/rinex.c:2102`.
const V2_CONTINUATION: &str = "      ";

/// GLONASS slots on one line. C: `(n-1)/8+1`, `k<8`, `src/rinex.c:2204-2206`.
const GLONASS_SLOTS_PER_LINE: usize = 8;

/// Width of one slot of the line `GLONASS SLOT / FRQ #`. C: `" R%02d %2d"`,
/// `src/rinex.c:2207`.
const GLONASS_SLOT_WIDTH: usize = 7;

/// The code names of the line `GLONASS COD/PHS/BIS`. C: `tobs`, `src/rinex.c:2216`.
const GLONASS_BIAS_CODES: [&str; 4] = ["C1C", "C1P", "C2C", "C2P"];

/// Width of the blank text of the line `GLONASS COD/PHS/BIS` without GLONASS. C:
/// `%*s` with 60, `src/rinex.c:2225`.
const GLONASS_NO_BIAS_WIDTH: usize = 60;

/// Width of the blank before the phase shift value of a reference code. C: `%54s`,
/// `src/rinex.c:2173`.
const PHASE_SHIFT_REFERENCE_BLANK: usize = 54;

/// Width of the blank after a phase shift value. C: `%46s`, `src/rinex.c:2176`.
const PHASE_SHIFT_VALUE_BLANK: usize = 46;

/// Phase shift of a type (cycles). `convbin` never sets it (`src/convrnx.c:851`), so
/// it is 0 (KD-O4).
const PHASE_SHIFT_NONE: f64 = 0.0;

/// Position or delta of this size or more is written as 0. C: `fabs(...)<1E8`,
/// `src/rinex.c:2322-2323`.
const COORDINATE_LIMIT: f64 = 1e8;

/// The system text of the time lines. C: `tsys="GPS"`, `src/rinex.c:2283`.
const TIME_SYSTEM: &str = "GPS";

/// Fractional digits of the epoch time in the epoch line. C: `time2epoch_n(...,7)`,
/// `src/rinex.c:2481`.
const EPOCH_DECIMALS: usize = 7;

/// Satellites on the epoch line of version 2. C: `i%12==0`, `src/rinex.c:2516`.
const V2_SATELLITES_PER_LINE: usize = 12;

/// Fields on one line of a record of version 2. C: `j%5==0`, `src/rinex.c:2541`.
const V2_FIELDS_PER_LINE: usize = 5;

/// Blanks before the satellites of a continuation line of the version 2 epoch line. C:
/// `%32s`, `src/rinex.c:2516`.
const V2_EPOCH_CONTINUATION: usize = 32;

/// Blanks at the end of the epoch line of version 3. C: `%21s`, `src/rinex.c:2522`.
const V3_EPOCH_TAIL: usize = 21;

/// Epoch flag of a normal epoch. C: `0` in the format, `src/rinex.c:2514`, `2522`.
const EPOCH_FLAG_OK: u8 = 0;

/// Width of a satellite id. C: `%-3s`, `src/rinex.c:2517`, `2534`.
const SATELLITE_ID_WIDTH: usize = 3;

/// Width of an observation value. C: `%14.3f`, `src/rinex.c:2363`.
const FIELD_WIDTH: usize = 14;

/// A value of this size or more is written modulo it. C: `fmod(obs,1e9)`,
/// `src/rinex.c:2363`.
const FIELD_MODULUS: f64 = 1e9;

/// Bits of the loss of lock indicator that the writer prints. C: `LLI_SLIP|LLI_HALFC|
/// LLI_BOCTRK` = 0x01, 0x02, 0x04 (`src/rtklib.h:528-530`), `src/rinex.c:2365`.
const LLI_PRINTED: u8 = 0x01 | 0x02 | 0x04;

/// Longest antenna name in `igsanttype`. C: `j<15`, `src/rinex.c:2246`.
const ANTENNA_NAME_WIDTH: usize = 15;

/// Column where the radome name starts in `igsanttype`. C: `j=16`, `src/rinex.c:2262`.
const RADOME_COLUMN: usize = 16;

/// Width of the antenna type buffer of `igsanttype`. C: `buff[21]`, `src/rinex.c:2234`.
const ANTENNA_TYPE_WIDTH: usize = 20;

/// Fewest and most chars of an observation type text. C: `tobs[4]` of `rnxopt_t`,
/// `src/rtklib.h:1186`; code part read at `tobs[1]` (`src/rinex.c:2427`, `2432`).
const TYPE_TEXT_LENGTHS: core::ops::RangeInclusive<usize> = 2..=3;

/// Number taken from the PRN of an SBAS satellite. C: `prn-100`, `src/rinex.c:195`.
const SBAS_ID_OFFSET: u8 = 100;

// Header labels. C: `src/rinex.c:2308-2345` (`MARKER NAME` to `TIME OF LAST OBS`),
// `2094` (`# / TYPES OF OBSERV`), `2115` (`SYS / # / OBS TYPES`), `2157`
// (`SYS / PHASE SHIFT`), `2185` (`GLONASS SLOT / FRQ #`), `2215` (`GLONASS COD/PHS/BIS`).
const LABEL_MARKER_NAME: &str = "MARKER NAME";
const LABEL_MARKER_NUMBER: &str = "MARKER NUMBER";
const LABEL_MARKER_TYPE: &str = "MARKER TYPE";
const LABEL_OBSERVER: &str = "OBSERVER / AGENCY";
const LABEL_RECEIVER: &str = "REC # / TYPE / VERS";
const LABEL_ANTENNA: &str = "ANT # / TYPE";
const LABEL_POSITION: &str = "APPROX POSITION XYZ";
const LABEL_DELTA: &str = "ANTENNA: DELTA H/E/N";
const LABEL_WAVELENGTH: &str = "WAVELENGTH FACT L1/2";
const LABEL_TYPES_2: &str = "# / TYPES OF OBSERV";
const LABEL_TYPES_3: &str = "SYS / # / OBS TYPES";
const LABEL_INTERVAL: &str = "INTERVAL";
const LABEL_FIRST: &str = "TIME OF FIRST OBS";
const LABEL_LAST: &str = "TIME OF LAST OBS";
const LABEL_PHASE_SHIFT: &str = "SYS / PHASE SHIFT";
const LABEL_GLONASS_SLOTS: &str = "GLONASS SLOT / FRQ #";
const LABEL_GLONASS_BIAS: &str = "GLONASS COD/PHS/BIS";

/// The file type text of the version line. C: `src/rinex.c:2300`.
const FILE_TYPE: &str = "OBSERVATION DATA";

/// Width of the first text of `MARKER NUMBER`, `MARKER TYPE` and `OBSERVER / AGENCY`
/// and of each text of the receiver and antenna lines. C: `%-20.20s`, `src/rinex.c:2309`,
/// `2312`, `2314`, `2316`.
const SHORT_FIELD_WIDTH: usize = 20;

/// Width of the second text of `MARKER NUMBER`, `MARKER TYPE` and `OBSERVER / AGENCY`.
/// C: `%-40.40s`, `src/rinex.c:2309`, `2312`, `2314`.
const LONG_FIELD_WIDTH: usize = 40;

/// Reference signals of the phase shift table, per system in the order of
/// `RNX_SYSTEMS`. C: `ref_code`, `src/rinex.c:2148-2156` (table A23).
const PHASE_SHIFT_REFERENCE: [&[Code]; RNX_NUMSYS] = [
    &[Code::L1C, Code::L2P, Code::L5I],
    &[Code::L1C, Code::L4A, Code::L2C, Code::L6A, Code::L3I],
    &[Code::L1B, Code::L5I, Code::L7I, Code::L8I, Code::L6B],
    &[Code::L1C, Code::L2S, Code::L5I, Code::L5D, Code::L6S],
    &[Code::L1C, Code::L5I],
    &[
        Code::L2I,
        Code::L1D,
        Code::L5D,
        Code::L7I,
        Code::L7D,
        Code::L8D,
        Code::L6I,
    ],
    &[Code::L5A, Code::L9A],
];

/// The observation types of a header, as the texts of the C table `tobs`.
///
/// Version 3 has one list for each system ([`ObsTypes::set`]); version 2 has one list
/// ([`ObsTypes::set_version2`]). The writer gives [`Error::ObsTypes`] when the lists do
/// not fit the version of the header (KD-O3). A type text is 3 chars for version 3 (`C1C`)
/// and 2 chars for version 2 (`C1`).
///
/// ```
/// use rtklib2_core::sat::System;
/// use rtklib2_formats::rinex::ObsTypes;
///
/// let mut types = ObsTypes::new();
/// types.set(System::Gps, vec!["C1C".to_string(), "L1C".to_string()]);
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObsTypes {
    /// The one list of version 2.
    version2: Vec<String>,
    /// The lists of version 3, in the order of `RNX_SYSTEMS`.
    by_system: [Vec<String>; RNX_NUMSYS],
}

impl ObsTypes {
    /// Empty lists.
    pub fn new() -> ObsTypes {
        ObsTypes::default()
    }

    /// Sets the list of a system for a header of version 3. The old list of the system is
    /// replaced.
    pub fn set(&mut self, system: System, types: Vec<String>) {
        if let Some(index) = rnx_index(system)
            && let Some(slot) = self.by_system.get_mut(index)
        {
            *slot = types;
        }
    }

    /// Sets the one list of a header of version 2. The old list is replaced.
    pub fn set_version2(&mut self, types: Vec<String>) {
        self.version2 = types;
    }

    /// The list of a system of version 3.
    fn list3(&self, index: usize) -> &[String] {
        self.by_system.get(index).map_or(&[], Vec::as_slice)
    }

    /// The list that the version uses for the table position `index`: the version 2 list
    /// for every system of version 2 (C `m=RNX_SYS_GPS`, `src/rinex.c:2497`, `2530`).
    fn list(&self, version: u16, index: usize) -> &[String] {
        if version <= VERSION_2_LAST {
            &self.version2
        } else {
            self.list3(index)
        }
    }
}

/// The values of a RINEX observation header. C: the fields of `rnxopt_t` that
/// `outrnxobsh` and `outrnxobsb` read.
///
/// Build it with [`ObsHeader::new`] and set the other fields by assignment. A text is
/// cut to the width of its field (KD-O1).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ObsHeader {
    /// Version number: 210, 211, 212 or 300 to 305 (`rnxver`).
    pub version: u16,
    /// Program name, 20 chars (`prog`).
    pub program: String,
    /// Run by, 20 chars (`runby`).
    pub run_by: String,
    /// Date text, 20 chars; [`run_date_text`](super::run_date_text) gives the C text.
    pub date: String,
    /// Comments, 60 chars each; an empty one is not written (`comment`).
    pub comments: Vec<String>,
    /// Marker name, 60 chars (`marker`).
    pub marker_name: String,
    /// Marker number, 20 chars (`markerno`).
    pub marker_number: String,
    /// Marker type, 20 chars; written from version 3 (`markertype`).
    pub marker_type: String,
    /// Observer, 20 chars (`name[0]`).
    pub observer: String,
    /// Agency, 40 chars (`name[1]`).
    pub agency: String,
    /// Receiver number, type, version, 20 chars each (`rec`).
    pub receiver: [String; 3],
    /// Antenna number and antenna type (`ant[0]`, `ant[1]`); the type goes through
    /// `igsanttype`.
    pub antenna: [String; 2],
    /// Approximate position, ECEF (m); 1E8 or more is written as 0 (`apppos`).
    pub approx_position: [f64; 3],
    /// Antenna delta, height, east, north (m); 1E8 or more is written as 0 (`antdel`).
    pub antenna_delta: [f64; 3],
    /// The systems of the file (`navsys`). One system gives its name on the version line,
    /// else `Mixed`. A satellite of another system is not written.
    pub systems: Vec<System>,
    /// The observation types (`nobs`, `tobs`).
    pub types: ObsTypes,
    /// Codes switched off (`mask` with `0`); empty = C default, all on. Version 2: filter
    /// of satellite uses GPS mask, field uses mask of satellite system (module doc).
    pub masked: Vec<(System, Code)>,
    /// Interval (s); written when above 0 (`tint`).
    pub interval: Option<f64>,
    /// Time of the first observation (`tstart`).
    pub first: Time,
    /// Time of the last observation (`tend`).
    pub last: Time,
    /// GLONASS slots with their channel numbers (`prn`, `fcn` of `outrnx_glo_fcn`),
    /// written in the order of the slot number.
    pub glonass_slots: Vec<(u8, i32)>,
    /// GLONASS code phase biases for C1C, C1P, C2C, C2P (`glo_cp_bias`).
    pub glonass_biases: [f64; 4],
    /// Satellites that are not written (`exsats`).
    pub excluded: Vec<Satellite>,
}

impl ObsHeader {
    /// A header with every text empty, every number 0, no comments, no systems, no mask,
    /// no interval and no slot. The caller sets the other fields by assignment.
    pub fn new(version: u16, types: ObsTypes, first: Time, last: Time) -> ObsHeader {
        ObsHeader {
            version,
            program: String::new(),
            run_by: String::new(),
            date: String::new(),
            comments: Vec::new(),
            marker_name: String::new(),
            marker_number: String::new(),
            marker_type: String::new(),
            observer: String::new(),
            agency: String::new(),
            receiver: Default::default(),
            antenna: Default::default(),
            approx_position: [0.0; 3],
            antenna_delta: [0.0; 3],
            systems: Vec::new(),
            types,
            masked: Vec::new(),
            interval: None,
            first,
            last,
            glonass_slots: Vec::new(),
            glonass_biases: [0.0; 4],
            excluded: Vec::new(),
        }
    }

    /// Whether the code of the system is switched off. C: `mask[c-1]=='0'`,
    /// `src/rinex.c:2385`.
    fn is_masked(&self, system: System, code: Code) -> bool {
        self.masked.contains(&(system, code))
    }
}

/// The position of a system in the C tables. C: `RNX_SYS_*`.
fn rnx_index(system: System) -> Option<usize> {
    RNX_SYSTEMS
        .iter()
        .position(|&candidate| candidate == system)
}

/// Id of satellite in RINEX record. C: `sat2code`, `src/rinex.c:188-202`. Same text as
/// [`Satellite`] `Display` (C `satno2id`, `src/rtkcmn.c:508-522`), except SBAS: `S` and
/// PRN minus 100 (`src/rinex.c:195`).
pub(crate) fn rinex_satellite_id(satellite: Satellite) -> String {
    if satellite.system() == System::Sbas {
        format!("S{:02}", satellite.prn() - SBAS_ID_OFFSET)
    } else {
        satellite.to_string()
    }
}

/// Checks the version, the lists of types and their texts. KD-O2, KD-O3.
fn check_header(header: &ObsHeader) -> Result<(), Error> {
    let version = header.version;
    if !VERSIONS_2.contains(&version) && !VERSIONS_3.contains(&version) {
        return Err(Error::UnsupportedVersion {
            version: f64::from(version) / 100.0,
        });
    }
    let is_v2 = version <= VERSION_2_LAST;
    let lists_3_used = header.types.by_system.iter().any(|list| !list.is_empty());
    if is_v2 && lists_3_used {
        return Err(Error::ObsTypes {
            reason: "version 3 lists in a header of version 2",
        });
    }
    if !is_v2 && !header.types.version2.is_empty() {
        return Err(Error::ObsTypes {
            reason: "version 2 list in a header of version 3",
        });
    }
    let all = header
        .types
        .version2
        .iter()
        .chain(header.types.by_system.iter().flatten());
    for text in all {
        if !text.is_ascii() || !TYPE_TEXT_LENGTHS.contains(&text.len()) {
            return Err(Error::ObsTypes {
                reason: "an observation type is not 2 or 3 ASCII chars",
            });
        }
    }
    Ok(())
}

/// The system text of the version line. C: `src/rinex.c:2290-2297`.
fn system_text(systems: &[System]) -> &'static str {
    let first = systems.first().copied();
    let single = first.filter(|first| systems.iter().all(|system| system == first));
    match single {
        Some(System::Gps) => "G: GPS",
        Some(System::Glonass) => "R: GLONASS",
        Some(System::Galileo) => "E: Galileo",
        Some(System::Qzss) => "J: QZSS",
        Some(System::BeiDou) => "C: BeiDou",
        Some(System::Navic) => "I: IRNSS",
        Some(System::Sbas) => "S: SBAS Payload",
        _ => "M: Mixed",
    }
}

/// The antenna type in the IGS form: name of 15 chars, radome of 4 chars from column 17,
/// 20 chars in all. C: `igsanttype`, `src/rinex.c:2234-2271` (the `trace` calls are not
/// ported).
fn igs_antenna_type(anttype: &str) -> String {
    let source: Vec<char> = anttype.chars().collect();
    let at = |index: usize| source.get(index).copied().unwrap_or('\0');
    let is_end = |ch: char| ch == '\0' || ch == ' ';
    let mut buffer = [' '; ANTENNA_TYPE_WIDTH];
    let mut i = 0;
    while at(i) == ' ' {
        i += 1;
    }
    if at(i) == '\0' {
        return buffer.iter().collect();
    }
    let mut j = 0;
    while j < ANTENNA_NAME_WIDTH {
        if is_end(at(i)) {
            break;
        }
        buffer[j] = at(i);
        j += 1;
        i += 1;
    }
    if j == ANTENNA_NAME_WIDTH {
        while !is_end(at(i)) {
            i += 1;
        }
    }
    while at(i) == ' ' {
        i += 1;
    }
    if at(i) == '\0' {
        return buffer.iter().collect();
    }
    j = RADOME_COLUMN;
    while j < ANTENNA_TYPE_WIDTH {
        if is_end(at(i)) {
            break;
        }
        buffer[j] = at(i);
        j += 1;
        i += 1;
    }
    buffer.iter().collect()
}

/// The type text of the header line: BeiDou B2 is named B1 in version 3.02. C:
/// `src/rinex.c:2132-2134`, `2169-2171`.
fn printed_type(version: u16, index: usize, tobs: &str) -> String {
    let is_beidou = RNX_SYSTEMS.get(index) == Some(&System::BeiDou);
    if is_beidou && version == VERSION_GLONASS_LINES && tobs.as_bytes().get(1) == Some(&b'2') {
        let mut text = tobs.to_string();
        text.replace_range(1..2, "1");
        text
    } else {
        tobs.to_string()
    }
}

/// Version 2 type list. C: `outobstype_ver2`, `src/rinex.c:2092-2111`.
fn write_types_2(out: &mut impl Write, types: &[String]) -> Result<(), Error> {
    write!(out, "{:6}", types.len())?;
    for (i, tobs) in types.iter().enumerate() {
        if i > 0 && i % V2_TYPES_PER_LINE == 0 {
            out.write_str(V2_CONTINUATION)?;
        }
        write!(out, "{tobs:>V2_TYPE_WIDTH$}")?;
        if i % V2_TYPES_PER_LINE == V2_TYPES_PER_LINE - 1 {
            write_label(out, LABEL_TYPES_2)?;
        }
    }
    let rest = types.len() % V2_TYPES_PER_LINE;
    if types.is_empty() || rest != 0 {
        let blank = (V2_TYPES_PER_LINE - rest) * V2_TYPE_WIDTH;
        write!(out, "{:blank$}", "")?;
        write_label(out, LABEL_TYPES_2)?;
    }
    Ok(())
}

/// Version 3 type lists. C: `outobstype_ver3`, `src/rinex.c:2113-2143`.
fn write_types_3(out: &mut impl Write, header: &ObsHeader) -> Result<(), Error> {
    for (index, &system) in RNX_SYSTEMS.iter().enumerate() {
        let types = header.types.list3(index);
        if !header.systems.contains(&system) || types.is_empty() {
            continue;
        }
        write!(out, "{}  {:3}", system.letter(), types.len())?;
        for (j, tobs) in types.iter().enumerate() {
            if j > 0 && j % V3_TYPES_PER_LINE == 0 {
                out.write_str(V3_CONTINUATION)?;
            }
            write!(out, " {:>3}", printed_type(header.version, index, tobs))?;
            if j % V3_TYPES_PER_LINE == V3_TYPES_PER_LINE - 1 {
                write!(out, "  ")?;
                write_label(out, LABEL_TYPES_3)?;
            }
        }
        let rest = types.len() % V3_TYPES_PER_LINE;
        if rest > 0 {
            let blank = (V3_TYPES_PER_LINE - rest) * V3_TYPE_WIDTH;
            write!(out, "{:blank$}  ", "")?;
            write_label(out, LABEL_TYPES_3)?;
        }
    }
    Ok(())
}

/// Lines `SYS / PHASE SHIFT`. C: `outrnx_phase_shift`, `src/rinex.c:2145-2181`.
fn write_phase_shift(out: &mut impl Write, header: &ObsHeader) -> Result<(), Error> {
    for (index, &system) in RNX_SYSTEMS.iter().enumerate() {
        let types = header.types.list3(index);
        if !header.systems.contains(&system) || types.is_empty() {
            continue;
        }
        for tobs in types.iter().filter(|tobs| tobs.starts_with('L')) {
            let code = tobs.get(1..).and_then(Code::from_rinex);
            let is_reference = code.is_some_and(|code| {
                PHASE_SHIFT_REFERENCE
                    .get(index)
                    .is_some_and(|list| list.contains(&code))
            });
            let printed = printed_type(header.version, index, tobs);
            write!(out, "{} {:>3} ", system.letter(), printed)?;
            if is_reference {
                write!(out, "{:PHASE_SHIFT_REFERENCE_BLANK$}", "")?;
            } else {
                write!(out, "{PHASE_SHIFT_NONE:8.5}{:PHASE_SHIFT_VALUE_BLANK$}", "")?;
            }
            write_label(out, LABEL_PHASE_SHIFT)?;
        }
    }
    Ok(())
}

/// Lines `GLONASS SLOT / FRQ #`. C: `outrnx_glo_fcn`, `src/rinex.c:2183-2211`.
fn write_glonass_slots(out: &mut impl Write, header: &ObsHeader) -> Result<(), Error> {
    let mut slots = if header.systems.contains(&System::Glonass) {
        header.glonass_slots.clone()
    } else {
        Vec::new()
    };
    slots.sort_by_key(|&(prn, _)| prn);
    let count = slots.len();
    let lines = if count == 0 {
        1
    } else {
        (count - 1) / GLONASS_SLOTS_PER_LINE + 1
    };
    let mut chunks = slots.chunks(GLONASS_SLOTS_PER_LINE);
    for line in 0..lines {
        if line == 0 {
            write!(out, "{count:3}")?;
        } else {
            write!(out, "   ")?;
        }
        let chunk = chunks.next().unwrap_or_default();
        for &(prn, fcn) in chunk {
            write!(out, " R{prn:02} {fcn:2}")?;
        }
        let blank = (GLONASS_SLOTS_PER_LINE - chunk.len()) * GLONASS_SLOT_WIDTH;
        write!(out, "{:blank$} ", "")?;
        write_label(out, LABEL_GLONASS_SLOTS)?;
    }
    Ok(())
}

/// Line `GLONASS COD/PHS/BIS`. C: `outrnx_glo_bias`, `src/rinex.c:2213-2227`.
fn write_glonass_bias(out: &mut impl Write, header: &ObsHeader) -> Result<(), Error> {
    if header.systems.contains(&System::Glonass) {
        for (code, bias) in GLONASS_BIAS_CODES.iter().zip(header.glonass_biases) {
            write!(out, " {code} {bias:8.3}")?;
        }
        write!(out, "{:8}", "")?;
    } else {
        write!(out, "{:GLONASS_NO_BIAS_WIDTH$}", "")?;
    }
    write_label(out, LABEL_GLONASS_BIAS)?;
    Ok(())
}

/// A position or a delta line: three `%14.4f` values, 18 blanks. C: `src/rinex.c:2322-2327`.
fn write_vector_line(out: &mut impl Write, values: [f64; 3], label: &str) -> Result<(), Error> {
    for value in values {
        let kept = if value.abs() < COORDINATE_LIMIT {
            value
        } else {
            0.0
        };
        write!(out, "{kept:14.4}")?;
    }
    write!(out, "{:18}", "")?;
    write_label(out, label)?;
    Ok(())
}

/// A time line: `TIME OF FIRST OBS` or `TIME OF LAST OBS`. C: `src/rinex.c:2339-2345`.
/// No rounding, as `time2epoch`.
fn write_time_line(out: &mut impl Write, time: Time, label: &str) -> Result<(), Error> {
    let ep = time.to_calendar();
    write!(
        out,
        "  {:04.0}    {:02.0}    {:02.0}    {:02.0}    {:02.0}   {:010.7}     {TIME_SYSTEM:<12}",
        ep[0], ep[1], ep[2], ep[3], ep[4], ep[5]
    )?;
    write_label(out, label)?;
    Ok(())
}

/// Writes header of RINEX observation file.
///
/// C: `outrnxobsh`, `src/rinex.c:2280-2355`. Lines in C order. Version gates:
/// `MARKER TYPE` from 3.00, `SYS / PHASE SHIFT` from 3.01, two GLONASS lines from 3.02.
/// Version not 2.10 to 2.12 or 3.00 to 3.05 (4.00 too): [`Error::UnsupportedVersion`].
/// Type lists that do not fit version: [`Error::ObsTypes`]. Both write nothing.
/// [`Error::TextWrite`]: sink failed; text before the failure stays in `out`. Known
/// differences: module doc (KD-O1 to KD-O8).
///
/// Known difference K4: [`Time::to_calendar`] floors, C divides toward zero; differ only
/// before 1970 (the two time lines).
pub fn write_obs_header(out: &mut impl Write, header: &ObsHeader) -> Result<(), Error> {
    check_header(header)?;
    let version = header.version;
    write_version_line(out, version, FILE_TYPE, system_text(&header.systems))?;
    write_program_line(out, &header.program, &header.run_by, &header.date)?;
    write_comment_lines(out, &header.comments)?;
    write_content_line(out, &header.marker_name, LABEL_MARKER_NAME)?;
    write_text_field(out, &header.marker_number, SHORT_FIELD_WIDTH)?;
    write!(out, "{:LONG_FIELD_WIDTH$}", "")?;
    write_label(out, LABEL_MARKER_NUMBER)?;
    if version >= VERSION_3_FIRST {
        write_text_field(out, &header.marker_type, SHORT_FIELD_WIDTH)?;
        write!(out, "{:LONG_FIELD_WIDTH$}", "")?;
        write_label(out, LABEL_MARKER_TYPE)?;
    }
    write_text_field(out, &header.observer, SHORT_FIELD_WIDTH)?;
    write_text_field(out, &header.agency, LONG_FIELD_WIDTH)?;
    write_label(out, LABEL_OBSERVER)?;
    for text in &header.receiver {
        write_text_field(out, text, SHORT_FIELD_WIDTH)?;
    }
    write_label(out, LABEL_RECEIVER)?;
    write_text_field(out, &header.antenna[0], SHORT_FIELD_WIDTH)?;
    write_text_field(
        out,
        &igs_antenna_type(&header.antenna[1]),
        SHORT_FIELD_WIDTH,
    )?;
    write_text_field(out, "", SHORT_FIELD_WIDTH)?;
    write_label(out, LABEL_ANTENNA)?;
    write_vector_line(out, header.approx_position, LABEL_POSITION)?;
    write_vector_line(out, header.antenna_delta, LABEL_DELTA)?;
    if version <= VERSION_2_LAST {
        write!(out, "{:6}{:6}{:48}", 1, 1, "")?;
        write_label(out, LABEL_WAVELENGTH)?;
        write_types_2(out, &header.types.version2)?;
    } else {
        write_types_3(out, header)?;
    }
    if let Some(interval) = header.interval.filter(|&interval| interval > 0.0) {
        write!(out, "{interval:10.3}{:50}", "")?;
        write_label(out, LABEL_INTERVAL)?;
    }
    write_time_line(out, header.first, LABEL_FIRST)?;
    write_time_line(out, header.last, LABEL_LAST)?;
    if version >= VERSION_PHASE_SHIFT {
        write_phase_shift(out, header)?;
    }
    if version >= VERSION_GLONASS_LINES {
        write_glonass_slots(out, header)?;
        write_glonass_bias(out, header)?;
    }
    write_end_of_header(out)?;
    Ok(())
}

/// Whether the signal fills the version 2 type `tobs`. C: the version 2 branch of
/// `obsindex`, `src/rinex.c:2387-2429`; the chain of `else if` keeps its order.
fn matches_version_2(version: u16, system: System, code: Code, tobs: &str) -> bool {
    let second = tobs.as_bytes().get(1).copied().unwrap_or(0);
    let is_2_12 = version >= VERSION_2_12;
    if tobs == "C1"
        && matches!(
            system,
            System::Gps | System::Glonass | System::Qzss | System::Sbas | System::BeiDou
        )
    {
        code == Code::L1C
    } else if tobs == "P1" {
        matches!(code, Code::L1P | Code::L1W | Code::L1Y | Code::L1N)
    } else if tobs == "C2" && matches!(system, System::Gps | System::Qzss) {
        matches!(code, Code::L2S | Code::L2L | Code::L2X)
    } else if tobs == "C2" && system == System::Glonass {
        code == Code::L2C
    } else if tobs == "P2" {
        matches!(
            code,
            Code::L2P | Code::L2W | Code::L2Y | Code::L2N | Code::L2D
        )
    } else if is_2_12 && second == b'A' {
        code == Code::L1C
    } else if is_2_12 && second == b'B' {
        matches!(code, Code::L1S | Code::L1L | Code::L1X)
    } else if is_2_12 && second == b'C' {
        matches!(code, Code::L2S | Code::L2L | Code::L2X)
    } else if is_2_12 && second == b'D' && system == System::Glonass {
        code == Code::L2C
    } else if second == b'2' && system == System::BeiDou {
        matches!(code, Code::L2I | Code::L2Q | Code::L2X)
    } else {
        code.rinex().as_bytes().first() == Some(&second)
    }
}

/// The signal of a satellite that fills the type `tobs`: the first one in the list that
/// is not masked and matches. C: `obsindex`, `src/rinex.c:2374-2436`. The signals are in
/// the order of the C slots.
fn obs_index<'a>(
    header: &ObsHeader,
    system: System,
    mask_system: System,
    signals: &'a [SignalObs],
    tobs: &str,
) -> Option<&'a SignalObs> {
    signals.iter().find(|signal| {
        if header.is_masked(mask_system, signal.code) {
            return false;
        }
        if header.version <= VERSION_2_LAST {
            matches_version_2(header.version, system, signal.code, tobs)
        } else {
            tobs.get(1..) == Some(signal.code.rinex())
        }
    })
}

/// One observation field: the value, the LLI digit, the strength digit (always blank,
/// KD-O5). C: `outrnxobsf`, `src/rinex.c:2357-2372`. `lli` is `None` for a type that has
/// no LLI (C passes -1).
fn write_field(out: &mut impl Write, value: Option<f64>, lli: Option<u8>) -> Result<(), Error> {
    match value.filter(|&value| value != 0.0) {
        None => write!(out, "{:FIELD_WIDTH$}", "")?,
        Some(value) => write!(out, "{:FIELD_WIDTH$.3}", value % FIELD_MODULUS)?,
    }
    let digit = lli.map_or(0, |lli| lli & LLI_PRINTED);
    if digit == 0 {
        write!(out, " ")?;
    } else {
        write!(out, "{digit}")?;
    }
    write!(out, " ")?;
    Ok(())
}

/// An observation selected for the epoch: the index of the signals and the table position.
struct Selected<'a> {
    id: String,
    system: System,
    table: usize,
    signals: &'a [SignalObs],
}

/// Writes one epoch of RINEX observation file: epoch line, then record of each satellite.
/// Flag 0 only (KD-O6).
///
/// C: `outrnxobsb`, `src/rinex.c:2472-2594`, with `obsindex` and `outrnxobsf`. Satellite
/// is written when its system is in [`ObsHeader::systems`], it is not in
/// [`ObsHeader::excluded`], and one header type matches one of its signals; at most 96
/// satellites. Version 2: filter uses GPS mask and GPS type list for every system
/// (`src/rinex.c:2497-2501`); field uses mask of satellite system (`2529-2531`). Order of
/// epoch kept. Signal chosen by order of [`SignalObs`] in satellite (C: slot order).
/// Epoch with no written satellite writes nothing. Epoch time rounded to 7 decimals as
/// `time2epoch_n` (text of [`Time::format`]). Errors: those of [`write_obs_header`],
/// also [`Error::TextWrite`] (text before the failure stays in `out`).
///
/// Known difference K4: [`Time::to_calendar`] floors, C divides toward zero; differ only
/// before 1970. Other known differences: module doc.
pub fn write_obs_epoch(
    out: &mut impl Write,
    header: &ObsHeader,
    epoch: &ObsEpoch,
) -> Result<(), Error> {
    check_header(header)?;
    let version = header.version;
    let is_v2 = version <= VERSION_2_LAST;
    let mut selected: Vec<Selected<'_>> = Vec::new();
    for sat in &epoch.satellites {
        if selected.len() >= MAXOBS {
            break;
        }
        let system = sat.satellite.system();
        let Some(table) = rnx_index(system) else {
            continue;
        };
        if !header.systems.contains(&system) || header.excluded.contains(&sat.satellite) {
            continue;
        }
        let list = header.types.list(version, table);
        // C: version 2 filter takes the GPS mask and the GPS list (`src/rinex.c:2497-2501`).
        let filter_system = if is_v2 {
            RNX_SYSTEMS[RNX_SYS_GPS]
        } else {
            system
        };
        let found = list
            .iter()
            .any(|tobs| obs_index(header, system, filter_system, &sat.signals, tobs).is_some());
        if !found {
            continue;
        }
        selected.push(Selected {
            id: rinex_satellite_id(sat.satellite),
            system,
            table,
            signals: &sat.signals,
        });
    }
    if selected.is_empty() {
        return Ok(());
    }
    write_epoch_line(out, version, epoch.time, &selected)?;
    for item in &selected {
        // C: version 2 field mask is the one of the satellite system, version 3 the same
        // (`src/rinex.c:2529-2536`).
        let list = header.types.list(version, item.table);
        if !is_v2 {
            write!(out, "{:<SATELLITE_ID_WIDTH$}", item.id)?;
        }
        for (j, tobs) in list.iter().enumerate() {
            if is_v2 && j % V2_FIELDS_PER_LINE == 0 {
                writeln!(out)?;
            }
            let Some(signal) = obs_index(header, item.system, item.system, item.signals, tobs)
            else {
                write_field(out, None, None)?;
                continue;
            };
            match tobs.as_bytes().first() {
                Some(b'C' | b'P') => write_field(out, signal.pseudorange, None)?,
                Some(b'L') => write_field(out, signal.phase, Some(signal.lli))?,
                Some(b'D') => write_field(out, signal.doppler, None)?,
                Some(b'S') => write_field(out, signal.snr, None)?,
                _ => {}
            }
        }
        if !is_v2 {
            writeln!(out)?;
        }
    }
    if is_v2 {
        writeln!(out)?;
    }
    Ok(())
}

/// The epoch line. C: `src/rinex.c:2481`, `2512-2523`. The calendar fields come from the
/// text of `Time::format(7)`, which rounds as `time2epoch_n` (`src/rtkcmn.c:1660-1665`).
fn write_epoch_line(
    out: &mut impl Write,
    version: u16,
    time: Time,
    selected: &[Selected<'_>],
) -> Result<(), Error> {
    let text = time.format(EPOCH_DECIMALS);
    let mut fields = text.split(['/', ' ', ':']);
    let mut next = || fields.next().unwrap_or_default();
    let (year, month, day, hour, minute, second) = (next(), next(), next(), next(), next(), next());
    let count = selected.len();
    if version <= VERSION_2_LAST {
        // C: `(int)ep[0]%100`: the last two digits of the year.
        let short_year = year.get(year.len().saturating_sub(2)..).unwrap_or(year);
        write!(
            out,
            " {short_year} {month} {day} {hour} {minute} {second}  {EPOCH_FLAG_OK}{count:3}"
        )?;
        for (i, item) in selected.iter().enumerate() {
            if i > 0 && i % V2_SATELLITES_PER_LINE == 0 {
                write!(out, "\n{:V2_EPOCH_CONTINUATION$}", "")?;
            }
            write!(out, "{:<SATELLITE_ID_WIDTH$}", item.id)?;
        }
    } else {
        writeln!(
            out,
            "> {year} {month} {day} {hour} {minute} {second}  {EPOCH_FLAG_OK}{count:3}{:V3_EPOCH_TAIL$}",
            ""
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// By hand from `src/rinex.c:192-198` (`sat2code`) with `MINPRNQZS` 193
    /// (`src/rtklib.h:195`) and SBAS offset 100 (`src/rinex.c:195`). Row: system, C PRN,
    /// id that the format of its line gives.
    #[test]
    fn satellite_id_by_c_format() {
        let rows = [
            (System::Gps, 1, "G01"),
            (System::Gps, 32, "G32"),
            (System::Glonass, 5, "R05"),
            (System::Galileo, 36, "E36"),
            (System::Qzss, 193, "J01"),
            (System::Qzss, 202, "J10"),
            (System::BeiDou, 12, "C12"),
            (System::Navic, 7, "I07"),
            (System::Sbas, 120, "S20"),
            (System::Sbas, 158, "S58"),
        ];
        for (system, prn, expected) in rows {
            let satellite = Satellite::new(system, prn).unwrap();
            assert_eq!(rinex_satellite_id(satellite), expected);
        }
    }

    /// KD-O8: NaN and infinite value print `NaN`, no panic. Source: KD-O8 (Rust
    /// `std::fmt` text; C text differs by C library, so no C value).
    #[test]
    fn non_finite_value_prints_nan() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut text = String::new();
            write_field(&mut text, Some(value), Some(0)).unwrap();
            assert_eq!(text, "           NaN  ");
        }
    }
}
