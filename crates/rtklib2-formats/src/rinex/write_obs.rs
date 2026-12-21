// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! RINEX observation writer: header and epoch records, text of C.
//!
//! Port of `outrnxobsh` (header, `src/rinex.c:2280-2355`) and `outrnxobsb` (epoch,
//! `src/rinex.c:2472-2594`) with their helpers. Text goes into `core::fmt::Write`; no
//! file, no clock. Versions 2.10, 2.11, 2.12, 3.00 to 3.05.
//!
//! Version 2 mask rule (`src/rinex.c:2497-2501`, `2529-2531`): satellite filter uses GPS
//! mask and GPS type list for every system; field write uses mask of satellite system.
//!
//! [`Error::TextWrite`]: sink failed. Text written before failure stays in `out`.
//!
//! # Known differences from C
//!
//! * KD-O1: text field cut and padded by chars; C counts bytes (`%-20.20s`). Same for
//!   ASCII.
//! * KD-O2: version outside 2.10 to 2.12 and 3.00 to 3.05 gives
//!   [`Error::UnsupportedVersion`]. C writes any number.
//! * KD-O3: type lists that do not fit the version give [`Error::ObsTypes`]: a version 3
//!   list in a header of version 2, a version 2 list in a header of version 3, or a
//!   version 2 name with second char `A` to `D` in a header before 2.12. C writes one list
//!   for version 2 (`src/rinex.c:2099-2104`) and any text; a name `A` to `D` fits no
//!   signal before 2.12 (`rnxver>=212`, `src/rinex.c:2407-2420`), so C writes its column
//!   blank. A type is an [`ObservationType`] or [`ObservationTypeV2`] value; a text that
//!   is no such type gives [`Error::ObservationType`] when it is parsed. C writes any
//!   text, and for a kind letter other than `C`, `P`, `L`, `D`, `S` it writes no field
//!   (`src/rinex.c:2553-2570`), so the later fields of the line move.
//! * KD-O4: phase shift of every type is 0 (header has no field for it). C takes
//!   `opt->shift`; `convbin` never sets `phshift`, so `setopt_phshift` does not run
//!   (`src/convrnx.c:851-853`). Record shift `dL` is 0 too (`src/rinex.c:2550`).
//! * KD-O5: strength digit always blank. C writes it from `Pstd` and `Lstd`
//!   (`src/rinex.c:2557-2565`); [`SignalObs`] has no deviation field.
//! * KD-O7: no limit of 100 comments (`MAXCOMMENT`, `src/rtklib.h:282`), none of 64 chars
//!   per comment before cut to 60.
//! * KD-O8: NaN value prints `NaN`; C `printf` prints `nan` (or `-nan` on some systems).
//!   Same rule as `.pos` writer (`crate::pos`). An infinite observation value prints
//!   `NaN` too. Infinite
//!   GLONASS bias (`%8.3f`, `src/rinex.c:2219`): `inf` or `-inf` in both. C path has no
//!   NaN test: RXM-RAWX takes `prMes`, `cpMes`, `doMes` as sent
//!   (`src/rcv/ublox.c:444-446`); sets `prMes` to 0 only by `trkStat`, `cpMes` only by
//!   `trkStat`, `cpMes` -0.5 and `cpStdev` (`src/rcv/ublox.c:456-457`); `convobs` passes
//!   them on (`src/convrnx.c:1038-1098`); `outrnxobsb` writes them (`src/rinex.c:2559`,
//!   `src/rinex.c:2565`, `src/rinex.c:2568`).
//! * KD-O9: a value whose remainder by 1e9 lies above -1e9 and at most -999999999.9995
//!   prints as `-1000000000.000` in RTKLIB-EX: 15 columns, so its flag digits and every
//!   later field of the line start one column late. rtklib2 prints a value from -1e9 to
//!   -999999999.9995 as `-999999999.999`, the most negative F14.3 value (RINEX 3.05
//!   section 6.7: phase values that overflow F14.3 are clipped into the valid interval).
//!   The text reads back within 0.001 of the value. The flags stay as given: section 6.7
//!   also asks for bit 0 of the loss of lock flag, but this clip moves the value by less
//!   than one cycle. Values below -1e9: KD-O10.
//! * KD-O10: RTKLIB-EX writes the remainder of every value by 1e9 and sets no loss of
//!   lock mark. rtklib2 writes a value that fits F14.3 as it is, the bound for one unit
//!   past it, and a phase further out (below -1e9 or from 1e10) as its remainder by 1e9,
//!   from 0.001 to 1000000000.000 and never `0.000`, with bit 0 of the loss of lock
//!   indicator set in that epoch; any other kind further out is written as missing
//!   (RINEX 3.05 section 6.7).
//! * Time text: a second that prints as 60 goes to the next minute, in the epoch line, in
//!   the time mark line and in the lines `TIME OF FIRST OBS` and `TIME OF LAST OBS`; C
//!   prints `60.0000000` (known difference KD-TX1 of [`Time::to_calendar_for_text`]).
//! * K4: [`Time::to_calendar`] floors, C divides toward zero; differ only before 1970.

use core::fmt::Write;

use rtklib2_core::coord::EcefPosition;
use rtklib2_core::obs::{ObsEpoch, SignalObs};
use rtklib2_core::sat::{Satellite, System};
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;

use super::header_text::{
    LABEL_COMMENT, VERSION_2_12, VERSION_2_LAST, VERSION_3_FIRST, check_version,
    write_comment_lines, write_content_line, write_end_of_header, write_label, write_program_line,
    write_text_field, write_version_line,
};
use super::obs_type::{ObservationKind, ObservationType, ObservationTypeV2};
use crate::Error;
use crate::raw::TimeMark;

// Module `obs` is private to `rinex`; the converter reads the cap through this path.
pub(crate) use super::obs::MAX_OBS_TYPES;

/// Number of systems of RINEX tables. C: `RNX_NUMSYS`, `src/rtklib.h:148`.
pub(crate) const RNX_NUMSYS: usize = 7;

/// Systems in order of C tables `RNX_SYS_*` (`src/rtklib.h:141-147`, `navsys` at
/// `src/rinex.c:133-135` and `src/convrnx.c:91-93`). Letters of `System::letter` are C
/// `syscodes` (`src/rinex.c:137`).
pub(crate) const RNX_SYSTEMS: [System; RNX_NUMSYS] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::Sbas,
    System::BeiDou,
    System::Navic,
];

/// Index of GPS in `RNX_SYSTEMS`. C: `RNX_SYS_GPS`, `src/rtklib.h:141`. Version 2 has one
/// type list, GPS list (`src/rinex.c:2099`, `2497`).
const RNX_SYS_GPS: usize = 0;

/// Most satellites of epoch that writer takes. C: `MAXOBS`, `src/rtklib.h:253`, loop
/// `src/rinex.c:2483`.
const MAXOBS: usize = 96;

/// First version with `SYS / PHASE SHIFT`. C: `opt->rnxver>=301`, `src/rinex.c:2347`.
const VERSION_PHASE_SHIFT: u16 = 301;

/// First version with `GLONASS SLOT / FRQ #` and `GLONASS COD/PHS/BIS`, and version that
/// names BeiDou B2 types as B1. C: `opt->rnxver>=302`, `src/rinex.c:2350`; `==302`,
/// `src/rinex.c:2133`.
const VERSION_GLONASS_LINES: u16 = 302;

/// Types of version 2 list on one line. C: `i%9==8`, `src/rinex.c:2106`.
const V2_TYPES_PER_LINE: usize = 9;

/// Width of version 2 type. C: `%6s`, `src/rinex.c:2104`.
const V2_TYPE_WIDTH: usize = 6;

/// Types of version 3 list on one line. C: `j%13==12`, `src/rinex.c:2137`.
const V3_TYPES_PER_LINE: usize = 13;

/// Width of version 3 type with its blank. C: `" %3s"`, `src/rinex.c:2135`.
const V3_TYPE_WIDTH: usize = 4;

/// Blanks before continuation of version 3 type list. C: `"      "`, `src/rinex.c:2127`.
const V3_CONTINUATION: &str = "      ";

/// Blanks before continuation of version 2 type list. C: `"      "`, `src/rinex.c:2102`.
const V2_CONTINUATION: &str = "      ";

/// GLONASS slots on one line. C: `(n-1)/8+1`, `k<8`, `src/rinex.c:2204-2206`.
const GLONASS_SLOTS_PER_LINE: usize = 8;

/// Width of one slot of line `GLONASS SLOT / FRQ #`. C: `" R%02d %2d"`,
/// `src/rinex.c:2207`.
const GLONASS_SLOT_WIDTH: usize = 7;

/// Code names of line `GLONASS COD/PHS/BIS`. C: `tobs`, `src/rinex.c:2216`.
const GLONASS_BIAS_CODES: [&str; 4] = ["C1C", "C1P", "C2C", "C2P"];

/// Width of blank text of line `GLONASS COD/PHS/BIS` without GLONASS. C: `%*s` with 60,
/// `src/rinex.c:2225`.
const GLONASS_NO_BIAS_WIDTH: usize = 60;

/// Width of blank before phase shift value of reference code. C: `%54s`,
/// `src/rinex.c:2173`.
const PHASE_SHIFT_REFERENCE_BLANK: usize = 54;

/// Width of blank after phase shift value. C: `%46s`, `src/rinex.c:2176`.
const PHASE_SHIFT_VALUE_BLANK: usize = 46;

/// Phase shift of type (cycles). `convbin` never sets it (`src/convrnx.c:851`), so it is
/// 0 (KD-O4).
const PHASE_SHIFT_NONE: f64 = 0.0;

/// Position or delta of this size or more is written as 0. C: `fabs(...)<1E8`,
/// `src/rinex.c:2322-2323`.
const COORDINATE_LIMIT: f64 = 1e8;

/// System text of time lines. C: `tsys="GPS"`, `src/rinex.c:2283`.
const TIME_SYSTEM: &str = "GPS";

/// Fractional digits of epoch time in epoch line. C: `time2epoch_n(...,7)`,
/// `src/rinex.c:2481`.
const EPOCH_DECIMALS: usize = 7;

/// Decimals of the second of the time lines. C: `%010.7f`, `src/rinex.c:2340`, `2344`.
const TIME_LINE_DECIMALS: usize = 7;

/// Satellites on epoch line of version 2. C: `i%12==0`, `src/rinex.c:2516`.
const V2_SATELLITES_PER_LINE: usize = 12;

/// Fields on one line of record of version 2. C: `j%5==0`, `src/rinex.c:2541`.
const V2_FIELDS_PER_LINE: usize = 5;

/// Blanks before satellites of continuation line of version 2 epoch line. C: `%32s`,
/// `src/rinex.c:2516`.
const V2_EPOCH_CONTINUATION: usize = 32;

/// Blanks at end of epoch line of version 3. C: `%21s`, `src/rinex.c:2522`.
const V3_EPOCH_TAIL: usize = 21;

/// Epoch flag of normal epoch. C: `0` in format, `src/rinex.c:2514`, `2522`.
const EPOCH_FLAG_OK: u8 = 0;

/// Epoch flag of a time mark record. C: `5` in format, `src/rinex.c:2454`, `2458`.
const EPOCH_FLAG_EVENT: u8 = 5;

/// A time mark further than this from the epoch time (s) writes no record. C:
/// `fabs(epdiff)>60`, `src/rinex.c:2445`.
const MARK_LIMIT_S: f64 = 60.0;

/// Width of the second in the time mark line. C: `%11.7f`, `src/rinex.c:2454`, `2458`.
const MARK_SECOND_WIDTH: usize = 11;

/// Text of the comment line of a mark that is not valid. C: `src/rinex.c:2461`.
const MARK_NOT_VALID: &str = " Time mark is not valid";

/// Width of satellite id. C: `%-3s`, `src/rinex.c:2517`, `2534`.
const SATELLITE_ID_WIDTH: usize = 3;

/// Width of observation value. C: `%14.3f`, `src/rinex.c:2363`.
const FIELD_WIDTH: usize = 14;

/// Step of the reduction of a phase that overflows the field: 1e9 cycles (RINEX 3.05
/// section 6.7: "add or subtract 10**9").
const OVERFLOW_STEP: f64 = 1e9;

/// Most negative value of the field: 14 columns, 3 decimals (RINEX 3.05 section 6.7). A
/// value from [`CLIP_LOW`] up to it is printed as it (KD-O9 of the module doc).
const FIELD_MIN: f64 = -999_999_999.999;

/// Largest value of the field: 14 columns, 3 decimals (RINEX 3.05 section 6.7). A value
/// above it and below [`CLIP_HIGH`] is printed as it (KD-O10 of the module doc).
const FIELD_MAX: f64 = 9_999_999_999.999;

/// A value below this overflows the field by more than one unit (KD-O10 of the module
/// doc); from it up to [`FIELD_MIN`] the value is printed as [`FIELD_MIN`].
const CLIP_LOW: f64 = -1e9;

/// A value of this size or more overflows the field by more than one unit (KD-O10 of the
/// module doc); below it and above [`FIELD_MAX`] the value is printed as [`FIELD_MAX`].
const CLIP_HIGH: f64 = 1e10;

/// Half of the last printed unit: a reduced phase below it would print as zero, which a
/// reader takes as missing (RINEX 3.05 section 6.7: zero is missing).
const HALF_UNIT: f64 = 0.0005;

/// Bit 0 of the loss of lock indicator: lost lock between the previous and the current
/// observation (RINEX 3.05 section 6.7.1).
const LLI_LOSS_OF_LOCK: u8 = 0x01;

/// Bits of loss of lock indicator that writer prints. C: `LLI_SLIP|LLI_HALFC|LLI_BOCTRK`
/// = 0x01, 0x02, 0x04 (`src/rtklib.h:528-530`), `src/rinex.c:2365`.
const LLI_PRINTED: u8 = 0x01 | 0x02 | 0x04;

/// Longest antenna name in `igsanttype`. C: `j<15`, `src/rinex.c:2246`.
const ANTENNA_NAME_WIDTH: usize = 15;

/// Column where radome name starts in `igsanttype`. C: `j=16`, `src/rinex.c:2262`.
const RADOME_COLUMN: usize = 16;

/// Width of antenna type buffer of `igsanttype`. C: `buff[21]`, `src/rinex.c:2234`.
const ANTENNA_TYPE_WIDTH: usize = 20;

/// Number taken from PRN of SBAS satellite. C: `prn-100`, `src/rinex.c:195`.
const SBAS_ID_OFFSET: u8 = 100;

// Header labels. C: `src/rinex.c:2308-2345` (`MARKER NAME` to `TIME OF LAST OBS`), `2094`
// (`# / TYPES OF OBSERV`), `2115` (`SYS / # / OBS TYPES`), `2157` (`SYS / PHASE SHIFT`),
// `2185` (`GLONASS SLOT / FRQ #`), `2215` (`GLONASS COD/PHS/BIS`).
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

/// File type text of version line. C: `src/rinex.c:2300`.
const FILE_TYPE: &str = "OBSERVATION DATA";

/// Width of first text of `MARKER NUMBER`, `MARKER TYPE` and `OBSERVER / AGENCY` and of
/// each text of receiver and antenna lines. C: `%-20.20s`, `src/rinex.c:2309`, `2312`,
/// `2314`, `2316`.
const SHORT_FIELD_WIDTH: usize = 20;

/// Width of second text of `MARKER NUMBER`, `MARKER TYPE` and `OBSERVER / AGENCY`. C:
/// `%-40.40s`, `src/rinex.c:2309`, `2312`, `2314`.
const LONG_FIELD_WIDTH: usize = 40;

/// Reference signals of phase shift table, per system in order of `RNX_SYSTEMS`. C:
/// `ref_code`, `src/rinex.c:2148-2156` (table A23).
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

/// Observation types of header, as values of C table `tobs`.
///
/// Version 3 has one list for each system ([`ObsTypes::set`]); version 2 has one list
/// ([`ObsTypes::set_version2`]). Writer gives [`Error::ObsTypes`] when lists do not fit
/// version of header (KD-O3). A type is an [`ObservationType`] for version 3 (`C1C`) and
/// an [`ObservationTypeV2`] for version 2 (`C1`).
///
/// ```
/// use rtklib2_core::sat::System;
/// use rtklib2_formats::rinex::ObsTypes;
///
/// let mut types = ObsTypes::new();
/// types.set(System::Gps, Vec::from(["C1C".parse()?, "L1C".parse()?]));
/// # Ok::<(), rtklib2_formats::Error>(())
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObsTypes {
    /// One list of version 2.
    version2: Vec<ObservationTypeV2>,
    /// Lists of version 3, in order of `RNX_SYSTEMS`.
    by_system: [Vec<ObservationType>; RNX_NUMSYS],
}

impl ObsTypes {
    /// Empty lists.
    pub fn new() -> ObsTypes {
        ObsTypes::default()
    }

    /// Sets list of system for header of version 3. Old list of system is replaced.
    pub fn set(&mut self, system: System, types: Vec<ObservationType>) {
        if let Some(index) = rnx_index(system)
            && let Some(slot) = self.by_system.get_mut(index)
        {
            *slot = types;
        }
    }

    /// Sets one list of header of version 2. Old list is replaced.
    pub fn set_version2(&mut self, types: Vec<ObservationTypeV2>) {
        self.version2 = types;
    }

    /// List of system of version 3.
    fn list3(&self, index: usize) -> &[ObservationType] {
        self.by_system.get(index).map_or(&[], Vec::as_slice)
    }

    /// List that version uses for table position `index`: version 2 list for every system
    /// of version 2 (C `m=RNX_SYS_GPS`, `src/rinex.c:2497`, `2530`).
    fn list(&self, version: u16, index: usize) -> impl Iterator<Item = HeaderType> + '_ {
        let is_v2 = version <= VERSION_2_LAST;
        let list_2: &[ObservationTypeV2] = if is_v2 { &self.version2 } else { &[] };
        let list_3: &[ObservationType] = if is_v2 { &[] } else { self.list3(index) };
        list_2
            .iter()
            .map(|&tobs| HeaderType::V2(tobs))
            .chain(list_3.iter().map(|&tobs| HeaderType::V3(tobs)))
    }
}

/// One type of a header list, of the version of the header.
#[derive(Clone, Copy)]
enum HeaderType {
    V2(ObservationTypeV2),
    V3(ObservationType),
}

impl HeaderType {
    /// What the type measures.
    fn kind(self) -> ObservationKind {
        match self {
            HeaderType::V2(tobs) => tobs.kind(),
            HeaderType::V3(tobs) => tobs.kind(),
        }
    }

    /// Whether signal fills the type. C: `obsindex`, `src/rinex.c:2387-2432`. Version 3:
    /// code text equal (`2430-2432`).
    fn matches(self, version: u16, system: System, code: Code) -> bool {
        match self {
            HeaderType::V2(tobs) => matches_version_2(version, system, code, tobs),
            HeaderType::V3(tobs) => code == tobs.code(),
        }
    }
}

/// Values of RINEX observation header. C: fields of `rnxopt_t` that `outrnxobsh` and
/// `outrnxobsb` read.
///
/// Build it with [`ObsHeader::new`] and set other fields by assignment. Text is cut to
/// width of its field (KD-O1).
///
/// Geodetic fields cannot replace the approximate ECEF position.
///
/// ```compile_fail,E0308
/// use rtklib2_core::coord::Geodetic;
/// use rtklib2_formats::rinex::ObsHeader;
/// fn replace(header: &mut ObsHeader, geodetic: Geodetic) {
///     header.approx_position = geodetic;
/// }
/// ```
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ObsHeader {
    /// Version number: 210, 211, 212 or 300 to 305 (`rnxver`).
    pub version: u16,
    /// Program name, 20 chars (`prog`).
    pub program: String,
    /// Run by, 20 chars (`runby`).
    pub run_by: String,
    /// Date text, 20 chars; [`run_date_text`](super::run_date_text) gives C text.
    pub date: String,
    /// Comments, 60 chars each; empty one is not written (`comment`).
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
    /// Antenna number and antenna type (`ant[0]`, `ant[1]`); type goes through
    /// `igsanttype`.
    pub antenna: [String; 2],
    /// Approximate position, ECEF (m); 1E8 or more is written as 0 (`apppos`).
    pub approx_position: EcefPosition,
    /// Antenna delta, height, east, north (m); 1E8 or more is written as 0 (`antdel`).
    pub antenna_delta: [f64; 3],
    /// Systems of file (`navsys`). One system gives its name on version line, else
    /// `Mixed`. Satellite of another system is not written.
    pub systems: Vec<System>,
    /// Observation types (`nobs`, `tobs`).
    pub types: ObsTypes,
    /// Codes switched off (`mask` with `0`); empty = C default, all on. Version 2: filter
    /// of satellite uses GPS mask, field uses mask of satellite system (module doc).
    pub masked: Vec<(System, Code)>,
    /// Interval (s); written when above 0 (`tint`).
    pub interval: Option<f64>,
    /// Time of first observation in GPST (`tstart`).
    pub first: Time,
    /// Time of last observation in GPST (`tend`).
    pub last: Time,
    /// GLONASS slots with their channel numbers (`prn`, `fcn` of `outrnx_glo_fcn`),
    /// written in order of slot number.
    pub glonass_slots: Vec<(u8, i32)>,
    /// GLONASS code phase biases in m for C1C, C1P, C2C, C2P (`glo_cp_bias`).
    pub glonass_biases: [f64; 4],
    /// Satellites that are not written (`exsats`).
    pub excluded: Vec<Satellite>,
}

impl ObsHeader {
    /// Header with every text empty, every number 0, no comments, no systems, no mask, no
    /// interval and no slot. Caller sets other fields by assignment.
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
            approx_position: EcefPosition::from_raw([0.0; 3]),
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

    /// Whether code of system is switched off. C: `mask[c-1]=='0'`, `src/rinex.c:2385`.
    fn is_masked(&self, system: System, code: Code) -> bool {
        self.masked.contains(&(system, code))
    }
}

/// Position of system in C tables. C: `RNX_SYS_*`.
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

/// Checks version and lists of types. KD-O2, KD-O3. A name of RINEX 2.12 in an older
/// header fits no signal, so its column would always be blank.
fn check_header(header: &ObsHeader) -> Result<(), Error> {
    let version = header.version;
    check_version(version)?;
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
    if version < VERSION_2_12 && header.types.version2.iter().any(|tobs| tobs.is_2_12_name()) {
        return Err(Error::ObsTypes {
            reason: "a RINEX 2.12 type name (A to D) in a header before version 2.12",
        });
    }
    Ok(())
}

/// System text of version line. C: `src/rinex.c:2290-2297`.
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

/// Antenna type in IGS form: name of 15 chars, radome of 4 chars from column 17, 20 chars
/// in all. C: `igsanttype`, `src/rinex.c:2234-2271` (the `trace` calls are not ported).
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

/// Type text of header line: BeiDou B2 is named B1 in version 3.02. C:
/// `src/rinex.c:2132-2134`, `2169-2171`.
fn printed_type(version: u16, index: usize, tobs: ObservationType) -> String {
    let is_beidou = RNX_SYSTEMS.get(index) == Some(&System::BeiDou);
    let code = tobs.code().rinex();
    if is_beidou && version == VERSION_GLONASS_LINES && code.starts_with('2') {
        format!(
            "{}1{}",
            tobs.kind().letter(),
            code.get(1..).unwrap_or_default()
        )
    } else {
        tobs.to_string()
    }
}

/// Version 2 type list. C: `outobstype_ver2`, `src/rinex.c:2092-2111`.
fn write_types_2(out: &mut impl Write, types: &[ObservationTypeV2]) -> Result<(), Error> {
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
        for (j, &tobs) in types.iter().enumerate() {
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
        for &tobs in types
            .iter()
            .filter(|tobs| tobs.kind() == ObservationKind::Phase)
        {
            let is_reference = PHASE_SHIFT_REFERENCE
                .get(index)
                .is_some_and(|list| list.contains(&tobs.code()));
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

/// Position or delta line: three `%14.4f` values, 18 blanks. C: `src/rinex.c:2322-2327`.
fn write_vector_line(
    out: &mut impl Write,
    values: [f64; 3],
    label: &str,
    header: bool,
) -> Result<(), Error> {
    for value in values {
        let kept = if !header || value.abs() < COORDINATE_LIMIT {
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

/// Shared equipment fields; only ordinary header normalizes antenna descriptor.
fn write_equipment(out: &mut impl Write, header: &ObsHeader, normalize: bool) -> Result<(), Error> {
    for text in &header.receiver {
        write_text_field(out, text, SHORT_FIELD_WIDTH)?;
    }
    write_label(out, LABEL_RECEIVER)?;
    write_text_field(out, &header.antenna[0], SHORT_FIELD_WIDTH)?;
    let antenna = if normalize {
        igs_antenna_type(&header.antenna[1])
    } else {
        header.antenna[1].clone()
    };
    write_text_field(out, &antenna, SHORT_FIELD_WIDTH)?;
    write_text_field(out, "", SHORT_FIELD_WIDTH)?;
    write_label(out, LABEL_ANTENNA)?;
    Ok(())
}

/// New-site event (`src/convrnx.c:948-989`): blank epoch time, flag 3 and six
/// declared lines. Missing segment keeps C's short two-line body.
pub(crate) fn write_obs_station_event(
    out: &mut impl Write,
    version: u16,
    header: Option<&ObsHeader>,
    id: u16,
) -> Result<(), Error> {
    const FLAG: u8 = 3;
    const LINES: usize = 6;
    const WIDTH_3: usize = 31;
    const WIDTH_2: usize = 28;
    let width = if version >= VERSION_3_FIRST {
        WIDTH_3
    } else {
        WIDTH_2
    };
    writeln!(out, "{:width$}{FLAG}{LINES:3}", "")?;
    write_content_line(out, "EVENT: NEW SITE OCCUPATION", LABEL_COMMENT)?;
    let Some(header) = header else {
        write_content_line(out, &format!("{id:04}"), LABEL_MARKER_NAME)?;
        return Ok(());
    };
    write_content_line(out, &header.marker_name, LABEL_MARKER_NAME)?;
    write_equipment(out, header, false)?;
    write_vector_line(
        out,
        header.approx_position.into_array(),
        LABEL_POSITION,
        false,
    )?;
    write_vector_line(out, header.antenna_delta, LABEL_DELTA, false)?;
    Ok(())
}

/// Time line: `TIME OF FIRST OBS` or `TIME OF LAST OBS`. C: `src/rinex.c:2339-2345`. No
/// carry test, as `time2epoch`, but a second that prints as `60.0000000` goes to the next
/// minute (known difference KD-TX1 of [`Time::to_calendar_for_text`]).
fn write_time_line(out: &mut impl Write, time: Time, label: &str) -> Result<(), Error> {
    let ep = time.to_calendar_for_text(TIME_LINE_DECIMALS).into_array();
    write!(
        out,
        "  {:04.0}    {:02.0}    {:02.0}    {:02.0}    {:02.0}   {:010.TIME_LINE_DECIMALS$}     {TIME_SYSTEM:<12}",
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
/// [`Error::TextWrite`]: sink failed; text before failure stays in `out`. Known
/// differences: module doc (KD-O1 to KD-O10).
///
/// Known difference K4: [`Time::to_calendar`] floors, C divides toward zero; differ only
/// before 1970 (two time lines).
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
    write_equipment(out, header, true)?;
    write_vector_line(
        out,
        header.approx_position.into_array(),
        LABEL_POSITION,
        true,
    )?;
    write_vector_line(out, header.antenna_delta, LABEL_DELTA, true)?;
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

/// Whether signal fills version 2 type `tobs`. C: version 2 branch of `obsindex`,
/// `src/rinex.c:2387-2429`; chain of `else if` keeps its order.
fn matches_version_2(version: u16, system: System, code: Code, tobs: ObservationTypeV2) -> bool {
    let tobs = tobs.as_str();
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

/// Signal of satellite that fills type `tobs`: first one in list that is not masked and
/// matches. C: `obsindex`, `src/rinex.c:2374-2436`. Signals are in order of C slots.
fn obs_index<'a>(
    header: &ObsHeader,
    system: System,
    mask_system: System,
    signals: &'a [SignalObs],
    tobs: HeaderType,
) -> Option<&'a SignalObs> {
    signals.iter().find(|signal| {
        if header.is_masked(mask_system, signal.code) {
            return false;
        }
        tobs.matches(header.version, system, signal.code)
    })
}

/// One observation field: value, LLI digit, strength digit (always blank, KD-O5). C:
/// `outrnxobsf`, `src/rinex.c:2357-2372`. `lli` is `None` for type that has no LLI (C
/// passes -1); a field with an LLI is a phase. A value that fits F14.3 prints as it is;
/// from -1e9 up to [`FIELD_MIN`] it prints as [`FIELD_MIN`] (KD-O9 of the module doc),
/// and one unit past [`FIELD_MAX`] as [`FIELD_MAX`]. Further out, a phase prints as its
/// remainder by 1e9 with bit 0 of the LLI set and any other kind is missing (KD-O10 of
/// the module doc). NaN and infinity print `NaN` (KD-O8).
fn write_field(out: &mut impl Write, value: Option<f64>, lli: Option<u8>) -> Result<(), Error> {
    let mut digit = lli.map_or(0, |lli| lli & LLI_PRINTED);
    match value.filter(|&value| value != 0.0) {
        None => write!(out, "{:FIELD_WIDTH$}", "")?,
        // Not finite first: every compare below is false for NaN, and infinity must not
        // reach the reduction.
        Some(value) if !value.is_finite() => write!(out, "{:FIELD_WIDTH$.3}", f64::NAN)?,
        Some(value) if (FIELD_MIN..=FIELD_MAX).contains(&value) => {
            write!(out, "{value:FIELD_WIDTH$.3}")?;
        }
        Some(value) if (CLIP_LOW..FIELD_MIN).contains(&value) => {
            write!(out, "{FIELD_MIN:FIELD_WIDTH$.3}")?;
        }
        Some(value) if value > FIELD_MAX && value < CLIP_HIGH => {
            write!(out, "{FIELD_MAX:FIELD_WIDTH$.3}")?;
        }
        Some(value) => {
            // Overflow: below -1e9 or from 1e10.
            if lli.is_some() {
                let mut reduced = value.rem_euclid(OVERFLOW_STEP);
                if reduced < HALF_UNIT {
                    reduced += OVERFLOW_STEP;
                }
                digit |= LLI_LOSS_OF_LOCK;
                write!(out, "{reduced:FIELD_WIDTH$.3}")?;
            } else {
                write!(out, "{:FIELD_WIDTH$}", "")?;
            }
        }
    }
    if digit == 0 {
        write!(out, " ")?;
    } else {
        write!(out, "{digit}")?;
    }
    write!(out, " ")?;
    Ok(())
}

/// Observation selected for epoch: index of signals and table position.
struct Selected<'a> {
    id: String,
    system: System,
    table: usize,
    signals: &'a [SignalObs],
}

/// Writes one epoch of RINEX observation file: epoch line, then record of each satellite.
/// Flag 0; [`write_obs_epoch_with_mark`] also writes a time mark record.
///
/// C: `outrnxobsb`, `src/rinex.c:2472-2594`, with `obsindex` and `outrnxobsf`. Satellite
/// is written when its system is in [`ObsHeader::systems`], it is not in
/// [`ObsHeader::excluded`], and one header type matches one of its signals; at most 96
/// satellites. Version 2: filter uses GPS mask and GPS type list for every system
/// (`src/rinex.c:2497-2501`); field uses mask of satellite system (`2529-2531`). Order of
/// epoch kept. Signal chosen by order of [`SignalObs`] in satellite (C: slot order).
/// Epoch with no written satellite writes nothing. Epoch time rounded to 7 decimals as
/// `time2epoch_n` (text of [`Time::format`]). Errors: those of [`write_obs_header`], also
/// [`Error::TextWrite`] (text before failure stays in `out`).
///
/// Known difference K4: [`Time::to_calendar`] floors, C divides toward zero; differ only
/// before 1970. Other known differences: module doc.
pub fn write_obs_epoch(
    out: &mut impl Write,
    header: &ObsHeader,
    epoch: &ObsEpoch,
) -> Result<(), Error> {
    write_obs_epoch_with_mark(out, header, epoch, None)
}

/// Writes one epoch as [`write_obs_epoch`] and the record of a time mark (epoch flag 5).
///
/// C: `outrnxobsb` with flag 5 and `outrinexevent` (`src/rinex.c:2438-2462`,
/// `2505-2511`, `2588-2590`). An epoch with no written satellite writes nothing, also
/// no mark (`2505`). A mark with no falling edge, or more than 60 s from the epoch time
/// (`2445`), writes no record. The record stands before the epoch line when the epoch is
/// not before the mark (`2509`), else after the records of the epoch (`2588`). Version
/// 3: `>`, the time of the mark, `  5` and 0 for a valid time, 1 for a time that is not
/// valid (`2450`, `2458`); version 2: the same with a year of two digits and no `>`
/// (`2454`). The second is blank padded to 11 characters (`%11.7f`); the epoch line
/// pads it with zeros. A mark that is not valid adds the line ` Time mark is not valid`
/// with the label `COMMENT` (`2461`); in version 2 after the records it joins the mark
/// line, and the empty line that ends the epoch follows (`2453`, `2593`).
///
/// Known differences: those of [`write_obs_epoch`].
pub fn write_obs_epoch_with_mark(
    out: &mut impl Write,
    header: &ObsHeader,
    epoch: &ObsEpoch,
    mark: Option<&TimeMark>,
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
        // C: version 2 filter takes GPS mask and GPS list (`src/rinex.c:2497-2501`).
        let filter_system = if is_v2 {
            RNX_SYSTEMS[RNX_SYS_GPS]
        } else {
            system
        };
        let found = header
            .types
            .list(version, table)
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
    // C: the time mark record comes first when the epoch is not before the mark.
    let mark_at = mark.and_then(|m| m.falling_edge.map(|t| (m.time_valid, t)));
    let diff = mark_at.map(|(_, t)| epoch.time - t);
    if let (Some((valid, t)), Some(diff)) = (mark_at, diff)
        && diff >= 0.0
    {
        write_time_mark(out, version, valid, t, diff)?;
    }
    write_epoch_line(out, version, epoch.time, &selected)?;
    for item in &selected {
        // C: field uses mask of satellite system, both versions
        // (`src/rinex.c:2529-2536`).
        let list = header.types.list(version, item.table);
        if !is_v2 {
            write!(out, "{:<SATELLITE_ID_WIDTH$}", item.id)?;
        }
        for (j, tobs) in list.enumerate() {
            if is_v2 && j % V2_FIELDS_PER_LINE == 0 {
                writeln!(out)?;
            }
            let Some(signal) = obs_index(header, item.system, item.system, item.signals, tobs)
            else {
                write_field(out, None, None)?;
                continue;
            };
            match tobs.kind() {
                ObservationKind::Pseudorange => write_field(out, signal.pseudorange, None)?,
                ObservationKind::Phase => write_field(out, signal.phase, Some(signal.lli))?,
                ObservationKind::Doppler => write_field(out, signal.doppler, None)?,
                ObservationKind::Strength => write_field(out, signal.snr, None)?,
            }
        }
        if !is_v2 {
            writeln!(out)?;
        }
    }
    if let (Some((valid, t)), Some(diff)) = (mark_at, diff)
        && diff < 0.0
    {
        write_time_mark(out, version, valid, t, diff)?;
    }
    if is_v2 {
        writeln!(out)?;
    }
    Ok(())
}

/// Time mark record. C: `outrinexevent`, `src/rinex.c:2438-2462`; `diff` is the epoch
/// time less the mark time (`epdiff`). The calendar fields carry a second that prints as
/// 60 (known difference KD-TX1 of [`Time::to_calendar_for_text`]; C `time2epoch` does
/// not).
fn write_time_mark(
    out: &mut impl Write,
    version: u16,
    valid: bool,
    time: Time,
    diff: f64,
) -> Result<(), Error> {
    if diff.abs() > MARK_LIMIT_S {
        return Ok(());
    }
    let [year, month, day, hour, minute, second] =
        time.to_calendar_for_text(EPOCH_DECIMALS).into_array();
    let count = u8::from(!valid);
    if version <= VERSION_2_LAST {
        if diff < 0.0 {
            writeln!(out)?;
        }
        // C: `(int)epe[0]%100`: last two digits of year.
        let short_year = year as i64 % 100;
        write!(
            out,
            " {short_year:02} {month:02.0} {day:02.0} {hour:02.0} {minute:02.0}\
             {second:MARK_SECOND_WIDTH$.EPOCH_DECIMALS$}  {EPOCH_FLAG_EVENT}{count:3}"
        )?;
        if diff >= 0.0 {
            writeln!(out)?;
        }
    } else {
        writeln!(
            out,
            "> {year:04.0} {month:02.0} {day:02.0} {hour:02.0} {minute:02.0}\
             {second:MARK_SECOND_WIDTH$.EPOCH_DECIMALS$}  {EPOCH_FLAG_EVENT}{count:3}"
        )?;
    }
    if count != 0 {
        write_content_line(out, MARK_NOT_VALID, LABEL_COMMENT)?;
    }
    Ok(())
}

/// Epoch line. C: `src/rinex.c:2481`, `2512-2523`. Calendar fields come from text of
/// `Time::format(7)`, which rounds as `time2epoch_n` (`src/rtkcmn.c:1660-1665`) but never
/// prints second 60 (known difference KD-TX1 of [`Time::to_calendar_for_text`]).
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
        // C: `(int)ep[0]%100`: last two digits of year.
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
    use rtklib2_core::time::CalendarFields;

    #[test]
    fn missing_station_segment_keeps_c_short_event_form() {
        // Source rule only: src/convrnx.c:952-956. No stored C input reaches
        // missing segment; declared count remains six with two body lines.
        for (version, width) in [(211, 28), (304, 31)] {
            let mut text = String::new();
            write_obs_station_event(&mut text, version, None, 7).unwrap();
            assert_eq!(
                text,
                format!(
                    "{:width$}3  6\n{:<60}{:<20}\n0007{:56}{:<20}\n",
                    "", "EVENT: NEW SITE OCCUPATION", "COMMENT", "", "MARKER NAME"
                )
            );
        }
    }

    /// By hand from `src/rinex.c:192-198` (`sat2code`) with `MINPRNQZS` 193
    /// (`src/rtklib.h:195`) and SBAS offset 100 (`src/rinex.c:195`). Row: system, C PRN,
    /// id that format of its line gives.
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

    /// KD-O9: a remainder that rounds below the most negative F14.3 value prints as
    /// that value, 14 columns. Source: RINEX 3.05 section 6.7 and Table A3 (F14.3, a
    /// phase value that overflows the field is clipped into the valid interval; the
    /// standard also asks for the loss of lock bit, which KD-O9 does not set); texts by
    /// hand from the F14.3 format.
    #[test]
    fn value_below_field_edge_prints_as_edge() {
        for value in [-999999999.9995, -999999999.9999, -1e9] {
            let mut text = String::new();
            write_field(&mut text, Some(value), None).unwrap();
            assert_eq!(text, "-999999999.999  ", "value {value}");
        }
    }

    /// KD-O9: values next to the window keep their text.
    #[test]
    fn value_next_to_field_edge_keeps_text() {
        let rows = [
            (-999999999.9994, "-999999999.999"),
            (-999_999_999.999, "-999999999.999"),
            (-999_999_999.998, "-999999999.998"),
            (999999999.9996, "1000000000.000"),
            (f64::NAN, "           NaN"),
        ];
        for (value, expected) in rows {
            let mut text = String::new();
            write_field(&mut text, Some(value), None).unwrap();
            assert_eq!(text, format!("{expected}  "), "value {value}");
        }
    }

    /// KD-O10: a value below -1e9 is a phase with a lock mark or, with no LLI, missing.
    /// Source: RINEX 3.05 section 6.7 (F14.3, clip by 10**9, bit 0 of LLI, phase only);
    /// -1999999999.9996 plus 2e9 is 0.0004, which would print `0.000`, so 1e9 is added.
    #[test]
    fn value_below_minus_1e9_is_marked_phase_or_missing() {
        let mut text = String::new();
        write_field(&mut text, Some(-1999999999.9996), Some(0)).unwrap();
        assert_eq!(text, "1000000000.0001 ");
        let mut text = String::new();
        write_field(&mut text, Some(-1999999999.9996), None).unwrap();
        assert_eq!(text, " ".repeat(16));
    }

    /// KD-O9: the loss of lock digit stays as given; the field has 16 columns.
    #[test]
    fn clipped_value_keeps_flag_digit() {
        let mut text = String::new();
        write_field(&mut text, Some(-999999999.9996), Some(1)).unwrap();
        assert_eq!(text, "-999999999.9991 ");
        assert_eq!(text.len(), 16);
    }

    /// Rule KD-TX1 (module doc): a mark at 05:59:59.99999996 prints as 06:00:00 with the
    /// second 0; C would print `05 59 60.0000000` (`time2epoch` with no carry,
    /// `src/rinex.c:2449`). The rest of the line is the C format `src/rinex.c:2458`: blank
    /// padded second, `  5`, count 0.
    #[test]
    fn mark_second_that_prints_as_60_goes_to_the_next_minute() {
        let mark = Time::from_calendar(CalendarFields::from_raw([
            2008.0,
            5.0,
            26.0,
            5.0,
            59.0,
            59.999_999_96,
        ]))
        .unwrap();
        let mut text = String::new();
        write_time_mark(&mut text, 304, true, mark, 0.5).unwrap();
        assert_eq!(text, "> 2008 05 26 06 00  0.0000000  5  0\n");
    }
}
