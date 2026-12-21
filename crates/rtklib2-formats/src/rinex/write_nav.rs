// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! RINEX navigation writer: header and records, in the text form of RTKLIB-EX.
//!
//! Text goes into `core::fmt::Write`; no file, no clock. Versions 2.10, 2.11, 2.12, 3.00
//! to 3.05.
//!
//! Files: version 2 has GPS ([`NavFileKind::Mixed`]), GLONASS, SBAS ([`NavFileKind::Sbas`]),
//! Galileo from 2.12; QZSS, BeiDou, NavIC files stay empty (`Ok(false)`, nothing written).
//! Version 3 has the mixed file and one file for each system. [`NavFileKind::Mixed`] with
//! `systems` GPS only gives the separate GPS file of version 3 of RTKLIB-EX: same text,
//! same ionosphere lines, same records. Routing of records to files belongs to the
//! converter.
//!
//! Return value `Ok(true)`: text written. `Ok(false)`: nothing written (system not in
//! `systems`, version gate of a record or of a header). [`Error::TextWrite`]: sink failed;
//! text written before failure stays in `out`.
//!
//! The number text uses a base-10 logarithm and a power function. Exception to the core and
//! alloc rule of this crate: `nav_number` calls std `f64::log10`, `f64::powf` and
//! `f64::floor`, the ionosphere norm and the square root of the semi-major axis call
//! `f64::sqrt`; scope is this writer module only. `floor` and `sqrt` are exact (IEEE
//! 754). On a platform whose math library `log10` or `pow` differs from std, text can
//! differ from the RTKLIB-EX text. A token of 12 digits read back gives a quotient near an
//! integer, so a small `log10` or `pow` error cannot change its rounding. Near a power of
//! ten `e` can differ by one: one too large gives a leading 0 and one digit less; one too
//! small is the case of KD-NW4.
//!
//! # Known differences from C
//!
//! * KD-NW1: version outside 2.10 to 2.12 and 3.00 to 3.05 gives
//!   [`Error::UnsupportedVersion`]. RTKLIB-EX writes any number.
//! * KD-NW2: record whose system does not fit `kind` gives [`Error::NavFileKind`].
//!   Version 2: [`NavFileKind::Mixed`] takes GPS only, other kinds take their own system.
//!   Version 3: [`NavFileKind::Mixed`] takes GPS, Galileo, QZSS, BeiDou and NavIC, other
//!   kinds their own. RTKLIB-EX writes the record into the open file. An [`Ephemeris`] of
//!   GLONASS or SBAS gives the error in every kind; RTKLIB-EX writes nothing. An
//!   [`SbasEphemeris`] goes into [`NavFileKind::Sbas`], and into [`NavFileKind::Mixed`]
//!   from version 3.00; one whose satellite is not SBAS gives the error in every kind,
//!   RTKLIB-EX writes nothing.
//! * KD-NW3: value that is not finite: the text is not the RTKLIB-EX text (that text comes
//!   from the C library); no panic.
//! * KD-NW4: when the digits of a value round up to the next power of ten (12 digits; 4 in
//!   the ionosphere lines), RTKLIB-EX prints one digit more with the old exponent, so the
//!   field is one column too wide and reads back wrong; rtklib2 prints `.100000000000`
//!   (`.1000`) with the next exponent. The text reads back as the rounded value. Only
//!   values at most 5 parts in 10^13 (5 in 10^5) below a power of ten change.
//! * Time text: a record time whose second prints as 60 (two digits in version 3 form,
//!   one decimal in version 2 form) goes to the next minute; RTKLIB-EX prints `60` or
//!   `60.0` (known difference KD-TX1 of [`Time::to_calendar_for_text`]).
//! * KD-O1, KD-O7 apply through `header_text` (see the module doc of `write_obs`).
//! * K4: `Time::to_calendar` and `Time::to_gps_week` floor, RTKLIB-EX divides toward zero;
//!   differ before 1970 (calendar), before 1980-01-06 (GPS week of `ttr`, frame time of
//!   GLONASS, time of message of SBAS) and before 2006 (BeiDou week).

use core::fmt::Write;

use rtklib2_core::atmos::Klobuchar;
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris, SbasEphemeris, sisa_value};
use rtklib2_core::sat::System;
use rtklib2_core::time::Time;

use super::GLONASS_UNKNOWN_DELAY;
use super::header_text::{
    VERSION_2_12, VERSION_2_LAST, VERSION_3_FIRST, check_version, write_comment_lines,
    write_end_of_header, write_label, write_program_line, write_version_line,
};
use super::write_obs::rinex_satellite_id;
use crate::Error;

// Source of the constants down to `TYPE_GNSS`: the RINEX standard (the versions that add a
// system or a line, the file type texts).

/// Last version with ionosphere lines of GPS without system tag.
const VERSION_2_11: u16 = 211;

/// First version with QZSS and BeiDou.
const VERSION_3_02: u16 = 302;

/// First version with NavIC.
const VERSION_3_03: u16 = 303;

/// First version with the GLONASS line of flags, `dtaun`, accuracy and extended health.
const VERSION_3_05: u16 = 305;

/// Text of file type in a version 2 GPS file.
const TYPE_GPS_V2: &str = "N: GPS NAV DATA";

/// Text of file type in a version 2 GLONASS file.
const TYPE_GLONASS_V2: &str = "GLONASS NAV DATA";

/// File type of the SBAS file of version 2.
const TYPE_SBAS_V2: &str = "H: GEO NAV MSG DATA";

/// Text of file type of a file with a system text.
const TYPE_GNSS: &str = "N: GNSS NAV DATA";

/// Texts of system on the version line of version 3 (RTKLIB-EX values).
const TEXT_GPS: &str = "G: GPS";
const TEXT_GLONASS: &str = "R: GLONASS";
const TEXT_GALILEO: &str = "E: Galileo";
const TEXT_QZSS: &str = "J: QZSS";
const TEXT_BEIDOU: &str = "C: BeiDou";
const TEXT_NAVIC: &str = "I: IRNSS";
const TEXT_SBAS: &str = "S: SBAS Payload";
const TEXT_MIXED: &str = "M: Mixed";

// Source of the constants down to `NAV_EXPONENT_LETTER`: the RINEX standard (record values
// of 12 digits, ionosphere values of 4 digits, exponent letter `D`). The zero limit is an
// RTKLIB-EX value.

/// Significant digits of a record value.
const NAV_DIGITS: u8 = 12;

/// Half a unit of the last printed digit: the print rounds half to even, so a quotient at
/// or above 10^digits minus this prints as 10^digits.
const HALF_UNIT: f64 = 0.5;

/// Significant digits of an ionosphere value.
const ION_DIGITS: u8 = 4;

/// A value below this size is printed with exponent 0.
const NAV_ZERO_BELOW: f64 = 1e-99;

/// Letter before the exponent.
const NAV_EXPONENT_LETTER: char = 'D';

/// Seconds of a week.
const WEEK_SECONDS: f64 = 604_800.0;

/// Seconds of a day.
const DAY_SECONDS: f64 = 86_400.0;

// Source of the constants down to `QZSS_FIT_LIMIT`: RTKLIB-EX values, except `KILO` (km to
// m).

/// URA nominal values (m).
const URA_NOMINAL: [f64; 16] = [
    2.0, 2.8, 4.0, 5.7, 8.0, 11.3, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0, 1024.0, 2048.0, 4096.0,
    8192.0,
];

/// URA value for an index outside 0 to 14.
const URA_UNKNOWN: f64 = 8192.0;

/// Largest URA index with a table value.
const URA_LAST_INDEX: i32 = 14;

/// Value of SISA index outside the ranges.
const SISA_UNKNOWN: f64 = -1.0;

/// Km to m.
const KILO: f64 = 1e3;

/// Number taken from the PRN of an SBAS satellite in the version 2 record.
const SBAS_V2_PRN_OFFSET: u8 = 100;

/// Mask of bit 0 of GLONASS health.
const GLONASS_HEALTH_MASK: u32 = 1;

/// Mask of extended health after the shift.
const GLONASS_EXTENDED_MASK: u32 = 7;

/// Fit value above which QZSS writes 1.
const QZSS_FIT_LIMIT: f64 = 2.0;

/// Kind of RINEX navigation file.
///
/// RTKLIB-EX writes one file per system when separate files are chosen (RINEX 2 always,
/// RTKCONV for RINEX 3) and one mixed file otherwise. `Mixed` is the mixed file of
/// version 3 and the GPS file of version 2; it is also the GPS file of version 3 when
/// [`NavHeader::systems`] holds GPS only.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavFileKind {
    /// Mixed file (3.xx) or GPS file (2.xx).
    Mixed,
    /// GLONASS file.
    Glonass,
    /// Galileo file, from version 2.12.
    Galileo,
    /// QZSS file, from version 3.02.
    Qzss,
    /// BeiDou file, from version 3.02.
    BeiDou,
    /// NavIC file, from version 3.03.
    NavIc,
    /// SBAS file (GEO navigation messages), `H: GEO NAV MSG DATA` in version 2.
    Sbas,
}

/// Ionosphere values of a navigation header.
///
/// Caller gives `None` where the lines are not written (no `-oi` option of RTKLIB-EX).
/// `Some` with all values 0 writes no line.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavIonosphere {
    /// GPS Klobuchar values.
    pub gps: Option<Klobuchar>,
    /// Galileo `ai0`, `ai1`, `ai2` in sfu, sfu/degree, sfu/degree^2.
    pub galileo: Option<[f64; 3]>,
    /// QZSS Klobuchar values.
    pub qzss: Option<Klobuchar>,
    /// BeiDou Klobuchar values.
    pub beidou: Option<Klobuchar>,
    /// NavIC Klobuchar values. No decoder of the library gives them.
    pub navic: Option<Klobuchar>,
}

/// Values of a RINEX navigation header.
///
/// Build it with [`NavHeader::new`] and set other fields by assignment. Text is cut to
/// width of its field (KD-O1).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct NavHeader {
    /// Version number: 210, 211, 212 or 300 to 305.
    pub version: u16,
    /// Kind of file.
    pub kind: NavFileKind,
    /// Program name, 20 chars.
    pub program: String,
    /// Run by, 20 chars.
    pub run_by: String,
    /// Date text, 20 chars; [`run_date_text`](super::run_date_text) gives the text of
    /// RTKLIB-EX.
    pub date: String,
    /// Comments, cut to 60 chars (KD-O1); empty one is not written; no limit of 100
    /// comments (KD-O7).
    pub comments: Vec<String>,
    /// Systems of file. Version 3 mixed file with one system gives its name on
    /// the version line, else `Mixed`. A record of another system is not written.
    pub systems: Vec<System>,
    /// Ionosphere values.
    pub ionosphere: NavIonosphere,
}

impl NavHeader {
    /// Header with every text empty, no comments, no systems and no ionosphere. Caller
    /// sets other fields by assignment.
    pub fn new(version: u16, kind: NavFileKind) -> NavHeader {
        NavHeader {
            version,
            kind,
            program: String::new(),
            run_by: String::new(),
            date: String::new(),
            comments: Vec::new(),
            systems: Vec::new(),
            ionosphere: NavIonosphere::default(),
        }
    }

    /// Whether the system is in the systems of the file.
    fn has_system(&self, system: System) -> bool {
        self.systems.contains(&system)
    }
}

/// System of a file kind that has one system.
fn kind_system(kind: NavFileKind) -> Option<System> {
    match kind {
        NavFileKind::Glonass => Some(System::Glonass),
        NavFileKind::Galileo => Some(System::Galileo),
        NavFileKind::Qzss => Some(System::Qzss),
        NavFileKind::BeiDou => Some(System::BeiDou),
        NavFileKind::NavIc => Some(System::Navic),
        NavFileKind::Sbas => Some(System::Sbas),
        _ => None,
    }
}

/// Text of the system on the version line of the mixed file of version 3: one system gives
/// its text, else `Mixed`.
fn mixed_system_text(systems: &[System]) -> &'static str {
    let first = systems.first().copied();
    match first.filter(|first| systems.iter().all(|system| system == first)) {
        Some(System::Gps) => TEXT_GPS,
        Some(System::Glonass) => TEXT_GLONASS,
        Some(System::Galileo) => TEXT_GALILEO,
        Some(System::Qzss) => TEXT_QZSS,
        Some(System::BeiDou) => TEXT_BEIDOU,
        Some(System::Navic) => TEXT_NAVIC,
        Some(System::Sbas) => TEXT_SBAS,
        _ => TEXT_MIXED,
    }
}

/// Whether the header of this kind and version is written.
fn header_is_written(kind: NavFileKind, version: u16) -> bool {
    match kind {
        NavFileKind::Galileo => version >= VERSION_2_12,
        NavFileKind::Qzss | NavFileKind::BeiDou => version >= VERSION_3_02,
        NavFileKind::NavIc => version >= VERSION_3_03,
        _ => true,
    }
}

/// Writes a number: blank, sign, point, `digits` digits, `D`, exponent.
///
/// Digits are `|value| / 10^(e-digits)` rounded to a whole number, half to even. When
/// they round up to 10^digits the text takes the next exponent and the digits `1` then
/// zeros (KD-NW4 of the module doc). Uses std `log10` and `powf` (exception in the module
/// doc).
fn nav_number(out: &mut impl Write, value: f64, digits: u8) -> core::fmt::Result {
    let size = value.abs();
    let exponent = if size < NAV_ZERO_BELOW {
        0.0
    } else {
        (size.log10() + 1.0).floor()
    };
    let scaled = size / 10f64.powf(exponent - f64::from(digits));
    let sign = if value < 0.0 { "-" } else { " " };
    let width = usize::from(digits);
    // The print rounds half to even: a tie at 10^digits - 0.5 gives 10^digits.
    if scaled >= 10f64.powi(i32::from(digits)) - HALF_UNIT {
        return write!(
            out,
            " {sign}.{:0<width$}{NAV_EXPONENT_LETTER}{:+03.0}",
            "1",
            exponent + 1.0
        );
    }
    write!(
        out,
        " {sign}.{scaled:0width$.0}{NAV_EXPONENT_LETTER}{exponent:+03.0}"
    )
}

/// `nav_number` with 12 digits.
fn nav_value(out: &mut impl Write, value: f64) -> core::fmt::Result {
    nav_number(out, value, NAV_DIGITS)
}

/// Writes ionosphere lines of one system. `tag` is empty for GPS up to 2.11. No line when
/// the norm is 0.
fn write_ion_system(out: &mut impl Write, tag: &str, values: &[f64]) -> core::fmt::Result {
    // RINEX standard: the labels and the field layout of the ionosphere lines.
    const LABEL_ALPHA_BETA: [&str; 2] = ["ION ALPHA", "ION BETA"];
    const LABEL_CORRECTION: &str = "IONOSPHERIC CORR";
    const VALUES_PER_LINE: usize = 4;
    const TAG_WIDTH: usize = 4;
    const TAG_WIDTH_EMPTY: usize = 1;
    const GAP_EMPTY: usize = 10;
    const GAP_BASE: usize = 7;
    const GAP_PER_VALUE: usize = 12;

    let norm = values.iter().map(|value| value * value).sum::<f64>().sqrt();
    if norm <= 0.0 {
        return Ok(());
    }
    for (index, line) in values.chunks(VALUES_PER_LINE).enumerate() {
        let suffix = if tag.is_empty() || values.len() < VALUES_PER_LINE {
            ' '
        } else {
            char::from(b'A'.saturating_add(u8::try_from(index).unwrap_or(0)))
        };
        let width = if tag.is_empty() {
            TAG_WIDTH_EMPTY
        } else {
            TAG_WIDTH
        };
        write!(out, "{:<width$} ", format!("{tag}{suffix}"))?;
        for value in line {
            write!(out, " ")?;
            nav_number(out, *value, ION_DIGITS)?;
        }
        let (gap, label) = if tag.is_empty() {
            (
                GAP_EMPTY,
                LABEL_ALPHA_BETA.get(index).copied().unwrap_or_default(),
            )
        } else {
            (
                GAP_BASE + GAP_PER_VALUE * (VALUES_PER_LINE - line.len()),
                LABEL_CORRECTION,
            )
        };
        write!(out, "{:gap$}", "")?;
        write_label(out, label)?;
    }
    Ok(())
}

/// Values of a Klobuchar set: alpha then beta.
fn klobuchar_values(klobuchar: &Klobuchar) -> [f64; 8] {
    let [a0, a1, a2, a3] = klobuchar.alpha;
    let [b0, b1, b2, b3] = klobuchar.beta;
    [a0, a1, a2, a3, b0, b1, b2, b3]
}

/// Writes ionosphere lines of the systems of the file: all systems for the mixed file and
/// the system of the file for the others.
fn write_ionosphere(out: &mut impl Write, header: &NavHeader) -> core::fmt::Result {
    let version = header.version;
    let ion = &header.ionosphere;
    let mixed = header.kind == NavFileKind::Mixed;
    let wanted = |system: System| {
        header.has_system(system) && (mixed || kind_system(header.kind) == Some(system))
    };
    if wanted(System::Gps)
        && let Some(klobuchar) = &ion.gps
    {
        let tag = if version <= VERSION_2_11 { "" } else { "GPS" };
        write_ion_system(out, tag, &klobuchar_values(klobuchar))?;
    }
    if wanted(System::Galileo)
        && version >= VERSION_2_12
        && let Some(values) = &ion.galileo
    {
        write_ion_system(out, "GAL", values)?;
    }
    if wanted(System::Qzss)
        && version >= VERSION_3_02
        && let Some(klobuchar) = &ion.qzss
    {
        write_ion_system(out, "QZS", &klobuchar_values(klobuchar))?;
    }
    if wanted(System::BeiDou)
        && version >= VERSION_3_02
        && let Some(klobuchar) = &ion.beidou
    {
        write_ion_system(out, "BDS", &klobuchar_values(klobuchar))?;
    }
    if wanted(System::Navic)
        && version >= VERSION_3_03
        && let Some(klobuchar) = &ion.navic
    {
        write_ion_system(out, "IRN", &klobuchar_values(klobuchar))?;
    }
    Ok(())
}

/// Writes header of RINEX navigation file.
///
/// Lines in order: version, program, comments, ionosphere (not for GLONASS and SBAS), end.
/// Time system correction lines (`TIME SYSTEM CORR`, or `DELTA-UTC: A0,A1,T,W` for GPS up
/// to version 2.11) and `LEAP SECONDS` are not written; the header has no values for
/// them.
///
/// Gates, `Ok(false)` and nothing written: Galileo kind below 2.12, QZSS and BeiDou kinds
/// below 3.02, NavIC kind below 3.03. Version not 2.10 to 2.12 or 3.00 to 3.05 (4.00
/// too): [`Error::UnsupportedVersion`] (KD-NW1). Known differences: module doc.
pub fn write_nav_header(out: &mut impl Write, header: &NavHeader) -> Result<bool, Error> {
    check_version(header.version)?;
    if !header_is_written(header.kind, header.version) {
        return Ok(false);
    }
    let is_v2 = header.version <= VERSION_2_LAST;
    let (file_type, system) = match (header.kind, is_v2) {
        (NavFileKind::Mixed, true) => (TYPE_GPS_V2, ""),
        (NavFileKind::Mixed, false) => (TYPE_GNSS, mixed_system_text(&header.systems)),
        (NavFileKind::Glonass, true) => (TYPE_GLONASS_V2, ""),
        (NavFileKind::Glonass, false) => (TYPE_GNSS, TEXT_GLONASS),
        (NavFileKind::Galileo, _) => (TYPE_GNSS, TEXT_GALILEO),
        (NavFileKind::Qzss, _) => (TYPE_GNSS, TEXT_QZSS),
        (NavFileKind::BeiDou, _) => (TYPE_GNSS, TEXT_BEIDOU),
        (NavFileKind::NavIc, _) => (TYPE_GNSS, TEXT_NAVIC),
        (NavFileKind::Sbas, true) => (TYPE_SBAS_V2, ""),
        (NavFileKind::Sbas, false) => (TYPE_GNSS, TEXT_SBAS),
    };
    write_version_line(out, header.version, file_type, system)?;
    write_program_line(out, &header.program, &header.run_by, &header.date)?;
    write_comment_lines(out, &header.comments)?;
    // The GLONASS and SBAS headers have no ionosphere lines.
    if !matches!(header.kind, NavFileKind::Glonass | NavFileKind::Sbas) {
        write_ionosphere(out, header)?;
    }
    write_end_of_header(out)?;
    Ok(true)
}

/// Error of a record whose system does not fit the file kind. KD-NW2.
fn kind_error(reason: &'static str) -> Error {
    Error::NavFileKind { reason }
}

/// Checks that a Kepler record fits the kind of file. KD-NW2.
fn check_record_kind(header: &NavHeader, system: System) -> Result<(), Error> {
    if matches!(system, System::Glonass | System::Sbas) {
        return Err(kind_error("system has no Kepler record"));
    }
    match kind_system(header.kind) {
        None if header.version <= VERSION_2_LAST && system != System::Gps => {
            Err(kind_error("version 2 mixed file takes GPS records only"))
        }
        Some(own) if own != system => {
            Err(kind_error("record system is not the system of the file"))
        }
        _ => Ok(()),
    }
}

/// URA index to nominal value (m).
fn ura_value(sva: i32) -> f64 {
    usize::try_from(sva)
        .ok()
        .filter(|_| sva <= URA_LAST_INDEX)
        .and_then(|index| URA_NOMINAL.get(index).copied())
        .unwrap_or(URA_UNKNOWN)
}

/// Writes line start of a record: satellite and time of clock. Gives the separator of the
/// next lines. RTKLIB-EX prints the second with no carry, so `60` or `60.0` can occur. Here
/// it goes to the next minute (KD-TX1 of [`Time::to_calendar_for_text`]). Version 2 form:
/// the PRN, less 100 for SBAS.
fn write_record_start(
    out: &mut impl Write,
    is_v3_form: bool,
    satellite: rtklib2_core::sat::Satellite,
    time: Time,
) -> Result<&'static str, Error> {
    // RINEX standard: the layout of the time of a record in the version 3 form and in the
    // version 2 form (separator, two-digit year, decimals of the second).
    const SEPARATOR_V3: &str = "    ";
    const SEPARATOR_V2: &str = "   ";
    const YEAR_MODULUS: i64 = 100;
    // Decimals of the second in the version 3 form and in the version 2 form.
    const SECOND_DECIMALS_V3: usize = 0;
    const SECOND_DECIMALS_V2: usize = 1;
    if is_v3_form {
        let epoch = time.to_calendar_for_text(SECOND_DECIMALS_V3);
        write!(
            out,
            "{:<3} {:04.0} {:02.0} {:02.0} {:02.0} {:02.0} {:02.SECOND_DECIMALS_V3$}",
            rinex_satellite_id(satellite),
            epoch.year(),
            epoch.month(),
            epoch.day(),
            epoch.hour(),
            epoch.minute(),
            epoch.second()
        )?;
        Ok(SEPARATOR_V3)
    } else {
        let epoch = time.to_calendar_for_text(SECOND_DECIMALS_V2);
        let number = if satellite.system() == System::Sbas {
            satellite.prn() - SBAS_V2_PRN_OFFSET
        } else {
            satellite.prn()
        };
        write!(
            out,
            "{:2} {:02} {:02.0} {:02.0} {:02.0} {:02.0} {:04.SECOND_DECIMALS_V2$}",
            number,
            (epoch.year() as i64) % YEAR_MODULUS,
            epoch.month(),
            epoch.day(),
            epoch.hour(),
            epoch.minute(),
            epoch.second()
        )?;
        Ok(SEPARATOR_V2)
    }
}

/// Writes values, then line end and `sep`, for each group; no separator after the last.
fn write_lines(out: &mut impl Write, sep: &str, lines: &[&[f64]]) -> Result<(), Error> {
    for (index, line) in lines.iter().enumerate() {
        for value in *line {
            nav_value(out, *value)?;
        }
        if index + 1 < lines.len() {
            write!(out, "\n{sep}")?;
        }
    }
    Ok(())
}

/// Writes one Kepler record: GPS, Galileo, QZSS, BeiDou or NavIC.
///
/// Check order: version (KD-NW1), kind (KD-NW2), then the gates, each `Ok(false)` with
/// nothing written: system not in [`NavHeader::systems`]; version gates: Galileo from
/// 2.12, QZSS and BeiDou from 3.02, NavIC from 3.03, GPS in version 2 form up to 2.99 and
/// in version 3 form from 3.00.
///
/// Known difference K4: `Time::to_calendar` and `Time::to_gps_week` floor, RTKLIB-EX
/// divides toward zero; they differ only before 1970 (calendar), before 1980-01-06 (GPS
/// week of `ttr`) and before 2006 (BeiDou week).
pub fn write_ephemeris(
    out: &mut impl Write,
    header: &NavHeader,
    eph: &Ephemeris,
) -> Result<bool, Error> {
    check_version(header.version)?;
    let satellite = eph.satellite;
    let system = satellite.system();
    check_record_kind(header, system)?;
    if !header.has_system(system) {
        return Ok(false);
    }
    let version = header.version;
    let is_v3_form = (version >= VERSION_3_FIRST && system == System::Gps)
        || (version >= VERSION_2_12 && system == System::Galileo)
        || (version >= VERSION_3_02 && matches!(system, System::Qzss | System::BeiDou))
        || (version >= VERSION_3_03 && system == System::Navic);
    let is_written = is_v3_form || (version <= VERSION_2_LAST && system == System::Gps);
    if !is_written {
        return Ok(false);
    }
    let is_beidou = system == System::BeiDou;
    // The BeiDou time of clock is written in BeiDou time.
    let toc = if is_beidou {
        eph.toc.gps_to_bdt()
    } else {
        eph.toc
    };
    let sep = write_record_start(out, is_v3_form, satellite, toc)?;
    let [tgd0, tgd1] = eph.group_delay.to_tgd();
    let has_flag = matches!(system, System::Gps | System::Qzss);
    // Spare values are 0.0.
    let flag = if has_flag { f64::from(eph.flag) } else { 0.0 };
    let accuracy = if system == System::Galileo {
        sisa_value(eph.sva).unwrap_or(SISA_UNKNOWN)
    } else {
        ura_value(i32::from(eph.sva))
    };
    let delay2 = match system {
        System::Galileo | System::BeiDou => tgd1,
        System::Gps | System::Qzss => f64::from(eph.iodc),
        _ => 0.0,
    };
    // `ttr` in GPS time, or in BeiDou time for BeiDou.
    let (week, tow) = if is_beidou {
        eph.ttr.gps_to_bdt().to_bdt_week()
    } else {
        eph.ttr.to_gps_week()
    };
    let ttr = tow + (i64::from(week) - i64::from(eph.week)) as f64 * WEEK_SECONDS;
    let last = match system {
        System::Gps => eph.fit,
        System::Qzss => f64::from(u8::from(eph.fit > QZSS_FIT_LIMIT)),
        System::BeiDou => f64::from(eph.iodc),
        _ => 0.0,
    };
    write_lines(
        out,
        sep,
        &[
            &[eph.f0, eph.f1, eph.f2],
            &[f64::from(eph.iode), eph.crs, eph.deln, eph.m0],
            &[eph.cuc, eph.e, eph.cus, eph.a.sqrt()],
            &[eph.toes, eph.cic, eph.omg0, eph.cis],
            &[eph.i0, eph.crc, eph.omg, eph.omgd],
            &[eph.idot, f64::from(eph.code), f64::from(eph.week), flag],
            &[accuracy, f64::from(eph.svh), tgd0, delay2],
            &[ttr, last],
        ],
    )?;
    writeln!(out)?;
    Ok(true)
}

/// Writes one GLONASS record.
///
/// Check order: version (KD-NW1), kind (KD-NW2: version 2 takes the GLONASS kind only,
/// version 3 the mixed and the GLONASS kind), then `Ok(false)` with nothing written when
/// GLONASS is not in [`NavHeader::systems`]. Time of ephemeris and of frame are written in
/// UTC; version 2 writes the frame time of the day. From 3.05 a fifth line has flags,
/// `dtaun`, accuracy and extended health. Absent flags and accuracy stay 0. Absent
/// `dtaun` uses standard unknown marker `.999999999999D+09` (known difference KD-GL1 of
/// [`super::read_nav`]). Known zero stays zero. Older readers, including RTKLIB-EX 2.5.1
/// at commit 62d4677, can treat this marker as seconds and spoil single-frequency
/// positioning.
///
/// Known difference K4: `Time::to_calendar` and `Time::to_gps_week` floor, RTKLIB-EX
/// divides toward zero; they differ only before 1970 (calendar) and before 1980-01-06
/// (week of the frame time).
pub fn write_glonass_ephemeris(
    out: &mut impl Write,
    header: &NavHeader,
    eph: &GlonassEphemeris,
) -> Result<bool, Error> {
    check_version(header.version)?;
    let is_v2 = header.version <= VERSION_2_LAST;
    if eph.satellite.system() != System::Glonass {
        return Err(kind_error("record system is not GLONASS"));
    }
    let fits = match header.kind {
        NavFileKind::Glonass => true,
        NavFileKind::Mixed => !is_v2,
        _ => false,
    };
    if !fits {
        return Err(kind_error("record system is not the system of the file"));
    }
    if !header.has_system(System::Glonass) {
        return Ok(false);
    }
    // Version 3: time of week in UTC. Version 2: time of day in UTC.
    let (_, utc_tow) = eph.tof.gps_to_utc().to_gps_week();
    let tof = if is_v2 {
        utc_tow % DAY_SECONDS
    } else {
        utc_tow
    };
    let toe = eph.toe.gps_to_utc();
    let sep = write_record_start(out, !is_v2, eph.satellite, toe)?;
    let [px, py, pz] = eph.position.into_array().map(|value| value / KILO);
    let [vx, vy, vz] = eph.velocity.map(|value| value / KILO);
    let [ax, ay, az] = eph.acceleration.map(|value| value / KILO);
    let health = f64::from(eph.svh & GLONASS_HEALTH_MASK);
    let mut lines: Vec<Vec<f64>> = vec![
        vec![-eph.taun, eph.gamn, tof],
        vec![px, vx, ax, health],
        vec![py, vy, ay, f64::from(eph.channel)],
        vec![pz, vz, az, f64::from(eph.age)],
    ];
    if header.version >= VERSION_3_05 {
        lines.push(vec![
            f64::from(eph.flags.unwrap_or(0)),
            eph.dtaun.unwrap_or(GLONASS_UNKNOWN_DELAY),
            f64::from(eph.sva.unwrap_or(0)),
            f64::from((eph.svh >> 1) & GLONASS_EXTENDED_MASK),
        ]);
    }
    let lines: Vec<&[f64]> = lines.iter().map(Vec::as_slice).collect();
    write_lines(out, sep, &lines)?;
    writeln!(out)?;
    Ok(true)
}

/// Writes one SBAS record (GEO navigation message).
///
/// Check order: version (KD-NW1), satellite (KD-NW2: a satellite that is not SBAS is an
/// error), kind (KD-NW2: [`NavFileKind::Sbas`] in every version, [`NavFileKind::Mixed`]
/// from version 3.00), then `Ok(false)` with nothing written when SBAS is not in
/// [`NavHeader::systems`]. Line 1: `t0` in GPS time, `af0`, `af1` and `tof` as the second
/// of the GPS week; the version 2 form has the PRN less 100. Lines 2 to 4: position (km),
/// velocity (km/s) and acceleration (km/s^2) of x, y and z, then the health, the URA in m
/// and 0.
///
/// Known difference K4: `Time::to_calendar` and `Time::to_gps_week` floor, RTKLIB-EX
/// divides toward zero; they differ only before 1970 (calendar) and before 1980-01-06
/// (`tof`).
pub fn write_sbas_ephemeris(
    out: &mut impl Write,
    header: &NavHeader,
    eph: &SbasEphemeris,
) -> Result<bool, Error> {
    check_version(header.version)?;
    let is_v2 = header.version <= VERSION_2_LAST;
    if eph.satellite.system() != System::Sbas {
        return Err(kind_error("record system is not SBAS"));
    }
    let fits = match header.kind {
        NavFileKind::Sbas => true,
        NavFileKind::Mixed => !is_v2,
        _ => false,
    };
    if !fits {
        return Err(kind_error("record system is not the system of the file"));
    }
    if !header.has_system(System::Sbas) {
        return Ok(false);
    }
    let sep = write_record_start(out, !is_v2, eph.satellite, eph.t0)?;
    let (_, tof) = eph.tof.to_gps_week();
    let [px, py, pz] = eph.position.into_array().map(|value| value / KILO);
    let [vx, vy, vz] = eph.velocity.map(|value| value / KILO);
    let [ax, ay, az] = eph.acceleration.map(|value| value / KILO);
    write_lines(
        out,
        sep,
        &[
            &[eph.af0, eph.af1, tof],
            &[px, vx, ax, f64::from(eph.svh)],
            &[py, vy, ay, ura_value(i32::from(eph.sva))],
            &[pz, vz, az, 0.0],
        ],
    )?;
    writeln!(out)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(value: f64, digits: u8) -> String {
        let mut out = String::new();
        nav_number(&mut out, value, digits).unwrap();
        out
    }

    // Source: hand calculation of the number rule of the RTKLIB-EX source (read):
    // `e = floor(log10(|v|)+1)`, digits `|v| / 10^(e-n)` with no decimals, text ` `, sign,
    // `.`, digits, `D`, the signed exponent `e` with at least 2 digits.
    #[test]
    fn number_text_of_outnavf_n() {
        // 0: below 1E-99, e = 0, digits 0.
        assert_eq!(number(0.0, 12), "  .000000000000D+00");
        // 1E-100 is below 1E-99: e = 0, digits 1E-100 * 1E12 = 1E-88, printed 0.
        assert_eq!(number(1e-100, 12), "  .000000000000D+00");
        // -0.5: sign, e = 0, digits 5E11.
        assert_eq!(number(-0.5, 12), " -.500000000000D+00");
        // 1.5E100: e = floor(100.18+1) = 101, digits 1.5E100 / 10^89 = 1.5E11; the
        // exponent has 3 digits.
        assert_eq!(number(1.5e100, 12), "  .150000000000D+101");
        // 2.5E-50: e = floor(-49.60+1) = -49, digits 2.5E-50 / 10^-61 = 2.5E11.
        assert_eq!(number(2.5e-50, 12), "  .250000000000D-49");
        // ION values have 4 digits: 0.5 gives 5000, -1 gives e = 1 and 1000.
        assert_eq!(number(0.5, 4), "  .5000D+00");
        assert_eq!(number(-1.0, 4), " -.1000D+01");
    }

    // Digits that round up to 10^n take the next exponent (KD-NW4). Expected text by hand
    // from the field definition (RINEX 3.05, navigation data records D19.12 and header
    // `IONOSPHERIC CORR` D12.4): a mantissa of n digits from 0.1 up to below 1 times 10^e,
    // so 10^e is `.1` and zeros with exponent e + 1. Ties round half to even.
    #[test]
    fn mantissa_that_rounds_up_takes_next_exponent() {
        assert_eq!(number(0.9999999999999, 12), "  .100000000000D+01");
        assert_eq!(number(-0.9999999999999, 12), " -.100000000000D+01");
        assert_eq!(number(1.0 - f64::EPSILON, 12), "  .100000000000D+01");
        // Tie 10^12 - 0.5 rounds to the even 10^12; below it and the even tie below stay.
        assert_eq!(number(999_999_999_999.5, 12), "  .100000000000D+13");
        assert_eq!(number(999_999_999_999.25, 12), "  .999999999999D+12");
        assert_eq!(number(999_999_999_998.5, 12), "  .999999999998D+12");
        assert_eq!(number(9.9999999999996e-06, 12), "  .100000000000D-04");
        assert_eq!(number(9.9999999999949e-06, 12), "  .999999999999D-05");
        // Ionosphere lines: 4 digits.
        assert_eq!(number(9999.5, 4), "  .1000D+05");
        assert_eq!(number(9999.25, 4), "  .9999D+04");
        assert_eq!(number(9998.5, 4), "  .9998D+04");
        assert_eq!(number(9.9997e-09, 4), "  .1000D-07");
    }

    // Every value near a power of ten gives a field of the fixed width, a first digit from
    // 1 to 9, and reads back within half a unit of the last digit (at most 5 parts in 10^n
    // of the value, as the mantissa is 0.1 or more).
    #[test]
    fn values_near_a_power_of_ten_keep_width_and_value() {
        let cases: [(u8, usize, f64, [f64; 8]); 2] = [
            (
                12,
                19,
                5e-12,
                [0.0, 1e-16, 2.3e-16, 1e-14, 4.9e-13, 5e-13, 5.1e-13, 1e-12],
            ),
            (
                4,
                11,
                5e-4,
                [0.0, 1e-16, 2.3e-16, 1e-6, 4.9e-5, 5e-5, 5.1e-5, 1e-4],
            ),
        ];
        for (digits, width, tolerance, gaps) in cases {
            for exponent in -30..=30 {
                for gap in gaps {
                    for sign in [1.0, -1.0] {
                        let value = sign * 10f64.powi(exponent) * (1.0 - gap);
                        let text = number(value, digits);
                        assert_eq!(text.len(), width, "{value:e} {text}");
                        let first = text.as_bytes()[3];
                        assert!((b'1'..=b'9').contains(&first), "{value:e} {text}");
                        let read: f64 = text.replace('D', "E").trim().parse().unwrap();
                        assert!(
                            (read - value).abs() <= tolerance * value.abs(),
                            "{value:e} {text}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn ura_nominal_values_of_c() {
        // Source: the table of nominal URA values of the RTKLIB-EX source (read).
        let table = [
            2.0, 2.8, 4.0, 5.7, 8.0, 11.3, 16.0, 32.0, 64.0, 128.0, 256.0, 512.0, 1024.0, 2048.0,
            4096.0,
        ];
        for (index, value) in table.iter().enumerate() {
            assert_eq!(ura_value(index as i32), *value, "{index}");
        }
        // An index from 0 to 14 has a table value, else 8192.0: index 15 is outside.
        assert_eq!(ura_value(15), 8192.0);
        assert_eq!(ura_value(-1), 8192.0);
        assert_eq!(ura_value(255), 8192.0);
    }
}
