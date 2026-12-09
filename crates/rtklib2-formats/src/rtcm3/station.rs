// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! The station data of RTCM 3: the types 1005, 1006, 1007, 1008, 1033 and 1230.
//!
//! The decoders port `decode_type1005` (`src/rtcm3.c:460-496`), `decode_type1006`
//! (498-535), `decode_type1007` (537-568), `decode_type1008` (570-605), `decode_type1033`
//! (1065-1120) and `decode_type1230` (2617-2648). They write the data into the station of
//! the decoder as C writes `rtcm->sta` (`sta_t`, `src/rtklib.h:900-919`).

/// How [`StationInfo::delta`] is given: C `deltype` (`src/rtklib.h:913`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeltaType {
    /// East, north and up in m (C 0). Message 1005 sets this (`src/rtcm3.c:488`).
    #[default]
    Enu,
    /// X, Y and Z in m (C 1). Message 1006 sets this (`src/rtcm3.c:527`).
    Xyz,
}

/// The data of a reference station: C `sta_t` (`src/rtklib.h:900-919`) as far as the
/// station messages fill it.
///
/// The type can get new fields in a later version. Make a value with
/// [`StationInfo::default`] and set the fields (empty texts, position and delta 0, setup id
/// 0).
///
/// Exception to the rule "no value means `None`": `position` 0 means that the station has
/// no position, as every C reader takes it (`src/convrnx.c:578`, `src/rtksvr.c:298`), and a
/// GLONASS code-phase bias is 0 when the message says "invalid" (-32768), as C does
/// (`src/rtcm3.c:2643`).
///
/// Known differences from C:
///
/// - KD-RC3: a text byte that is not UTF-8 becomes U+FFFD. C keeps the byte.
/// - KD-RC4: a text count of 64 or more gives the same text as a count from 31 to 63. C
///   writes the end mark past the 64 bytes of the field (`antdes[n]`, `src/rtklib.h:291`,
///   `906-910`).
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StationInfo {
    /// Station id, C `name` as `%04d`. `None` before the first station message.
    pub station_id: Option<u16>,
    /// ITRF realization year, C `itrf`.
    pub itrf: u8,
    /// Position of the reference point, ECEF in m (0 = none).
    pub position: [f64; 3],
    /// How `delta` is given.
    pub delta_type: DeltaType,
    /// Antenna delta in m, C `del` (the station messages set it to 0).
    pub delta: [f64; 3],
    /// Antenna height in m, C `hgt` (message 1006).
    pub antenna_height: f64,
    /// Antenna descriptor, C `antdes`.
    pub antenna_descriptor: String,
    /// Antenna setup id, C `antsetup`.
    pub antenna_setup: u8,
    /// Antenna serial number, C `antsno`.
    pub antenna_serial: String,
    /// Receiver type, C `rectype`.
    pub receiver_type: String,
    /// Receiver firmware version, C `recver`.
    pub receiver_version: String,
    /// Receiver serial number, C `recsno`.
    pub receiver_serial: String,
    /// GLONASS code-phase alignment, C `glo_cp_align` (message 1230).
    pub glonass_code_phase_align: bool,
    /// GLONASS code-phase biases in m for {L1 C/A, L1 P, L2 C/A, L2 P}, C `glo_cp_bias`.
    pub glonass_code_phase_bias: [f64; 4],
}
