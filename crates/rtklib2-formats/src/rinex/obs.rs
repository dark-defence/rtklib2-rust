// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Reader of RINEX 2 and RINEX 3 observation files.
//!
//! Column positions are the ones of the RINEX 2.11 and 3.04 documents.

use super::obs_select::{ObsReadOptions, SlipHold, keep_engine_signals, time_order};
use super::obs_type::{ObservationKind, ObservationType};
use super::{
    EPOCH_TIME_WIDTH, FIRST_VERSION, FIRST_VERSION_3, LABEL_COLUMN, Line, Lines, field, field_text,
    header_label, label_has, parse_number, parse_satellite, parse_time, parse_version_line_up_to,
    system_letter,
};
use crate::Error;
use rtklib2_core::coord::{EcefPosition, EnuVector};
use rtklib2_core::obs::{CodeSelection, ObsEpoch, SatObs, SignalObs, TimeMark};
#[cfg(doc)]
use rtklib2_core::sat::Satellite;
use rtklib2_core::sat::System;
use rtklib2_core::signal::Code;
use rtklib2_core::time::Time;
use std::io::BufRead;
use std::path::Path;

// Versions and file type letter down to `OBSERVATION_FILE_TYPE`: the RINEX standard (2.12
// type names, 3.02 BeiDou band names, file type `O`). The last version read is a limit of
// this reader; the tolerance is an RTKLIB-EX value.

/// First version with the RINEX 2.12 type names.
const VERSION_2_12: f64 = 2.12;

/// Last RINEX version that the reader accepts. Versions above it (RINEX 4 and later)
/// give [`Error::UnsupportedVersion`] (known difference D9: RTKLIB-EX reads them
/// with the version 3 rules).
const LAST_OBS_VERSION: f64 = 3.05;

/// The version whose BeiDou band `1` is band `2`.
const BEIDOU_B1_VERSION: f64 = 3.02;

/// Tolerance of the compare with [`BEIDOU_B1_VERSION`].
const BEIDOU_B1_TOLERANCE: f64 = 1e-3;

/// File type letter of an observation file.
const OBSERVATION_FILE_TYPE: u8 = b'O';

// Columns and widths down to `RECORD_3_FIRST_FIELD_COLUMN`: header and epoch line formats of
// the RINEX standard.

/// Column and width of the time system of `TIME OF FIRST OBS`.
const TIME_SYSTEM_COLUMN: usize = 48;
const TIME_SYSTEM_WIDTH: usize = 3;

/// Column and width of the number of observation types.
const TYPES_COUNT_COLUMN: usize = 0;
const TYPES_COUNT_WIDTH: usize = 6;

/// Column of the first observation type name.
const FIRST_TYPE_COLUMN: usize = 10;

/// Last column where a type name starts on a line; a name behind it is on the next
/// line.
const LAST_TYPE_COLUMN: usize = 58;

/// Distance of two type names (RINEX 2.11: 6 columns each).
const TYPE_STEP: usize = 6;

/// Width of a type name.
const TYPE_NAME_WIDTH: usize = 2;

/// Column of the system letter of a `SYS / # / OBS TYPES` line.
const SYSTEM_TYPES_LETTER_COLUMN: usize = 0;

/// Column and width of the count of observation types of a `SYS / # / OBS TYPES` line.
const SYSTEM_TYPES_COUNT_COLUMN: usize = 3;
const SYSTEM_TYPES_COUNT_WIDTH: usize = 3;

/// Column of the first type name of a `SYS / # / OBS TYPES` line.
const SYSTEM_FIRST_TYPE_COLUMN: usize = 7;

/// Last column where a type name starts; a name behind it is on the next line.
const SYSTEM_LAST_TYPE_COLUMN: usize = 58;

/// Distance of two type names of a `SYS / # / OBS TYPES` line (4 columns each).
const SYSTEM_TYPE_STEP: usize = 4;

/// Width of a type name of RINEX 3 (kind letter, band digit, attribute letter).
const SYSTEM_TYPE_NAME_WIDTH: usize = 3;

/// The epoch line of RINEX 3 starts with this mark.
const EPOCH_MARK: u8 = b'>';

/// Column and width of the epoch time of a RINEX 3 epoch line.
const EPOCH_3_TIME_COLUMN: usize = 1;
const EPOCH_3_TIME_WIDTH: usize = 28;

/// Column of the epoch flag of a RINEX 3 epoch line.
const EPOCH_3_FLAG_COLUMN: usize = 31;

/// Column of the count of records of a RINEX 3 epoch line (width [`COUNT_WIDTH`]).
const EPOCH_3_COUNT_COLUMN: usize = 32;

/// Column of the first observation field of a RINEX 3 data line (after the satellite
/// id).
const RECORD_3_FIRST_FIELD_COLUMN: usize = 3;

/// Maximum number of observation types of RTKLIB-EX, with one place for the end mark. The
/// converter takes up to this many types.
pub(crate) const MAX_OBS_TYPES: usize = 64;

// Columns, widths and counts down to `FIELDS_PER_LINE`: epoch line and observation line
// formats and epoch flags of the RINEX standard.

/// Column of the epoch flag.
const FLAG_COLUMN: usize = 28;

/// Column and width of the count of satellites (or of special lines).
const COUNT_COLUMN: usize = 29;
const COUNT_WIDTH: usize = 3;

/// Column of the first satellite id of an epoch line.
const FIRST_SAT_COLUMN: usize = 32;

/// Width of a satellite id.
const SAT_WIDTH: usize = 3;

/// Satellite ids on one line: (68 - 32) / 3.
const SATS_PER_LINE: usize = 12;

/// The epoch flags 2 (moving antenna), 3 (new site), 4 (header information) and 5
/// (external event) have special records after the epoch line; their count is the
/// number of these records (RINEX 2.11 document, epoch record). Known difference K8:
/// RTKLIB-EX reads the records of flag 2 as observation data.
const FLAG_MOVING_ANTENNA: u8 = 2;
const FLAG_EVENT: u8 = 5;

/// Epoch flags whose records are observation data: 0 (ok), 1 (power failure), 6 (cycle
/// slip). RTKLIB-EX reads flag 2 here too, see K8.
const DATA_FLAGS: [u8; 3] = [0, 1, 6];

/// Kept epochs that a file needs before a late mark goes to the last of them (RTKLIB-EX
/// value).
const LATE_MARK_EPOCHS: usize = 2;

/// Width of one observation field of a data line (value, LLI, strength).
const FIELD_WIDTH: usize = 16;

/// Width of the value of an observation field (F14.3).
const VALUE_WIDTH: usize = 14;

/// Position of the LLI inside an observation field.
const LLI_OFFSET: usize = 14;

/// Position of the deviation digit inside an observation field. RINEX names this column
/// the signal strength indicator.
const DEVIATION_OFFSET: usize = 15;

/// Scale (m) of the pseudorange deviation of a digit: scale * 2^(digit + exponent)
/// (RTKLIB-EX value).
const PSEUDORANGE_STD_SCALE: f64 = 0.01;

/// Added to the digit in the exponent of the pseudorange deviation (RTKLIB-EX value).
const PSEUDORANGE_STD_EXPONENT: u8 = 5;

/// Carrier phase deviation (cycles) of one step of the digit (RTKLIB-EX value).
const PHASE_STD_STEP: f64 = 0.004;

/// Observation fields on one data line: 80 columns of 16.
const FIELDS_PER_LINE: usize = 5;

/// Up to this version RTKLIB-EX uses the old rule: the slot of a type is its index and the
/// first of two pseudoranges of one code wins. A later version (also one between 2.11
/// and 2.12, such as 2.115) uses the code selection and the last value wins.
const OLD_RULE_UP_TO: f64 = 2.11;

/// The smallest count of types or of satellites that RTKLIB-EX reads.
const MIN_COUNT: f64 = 1.0;

/// The largest value of a one-column digit field (LLI or flag).
const MAX_DIGIT: f64 = 9.0;

/// The LLI bits that RTKLIB-EX keeps. The reader stores the whole digit of the file; the
/// mask only decides when a field is empty.
const LLI_C_MASK: u8 = 3;

/// Column and width of the antenna type of `ANT # / TYPE` (RINEX 2.11 and 3.04).
const ANTENNA_TYPE_COLUMN: usize = 20;
const ANTENNA_TYPE_WIDTH: usize = 20;

/// Width of each number of `ANTENNA: DELTA H/E/N` and `APPROX POSITION XYZ` (RINEX 2.11
/// and 3.04).
const HEADER_NUMBER_WIDTH: usize = 14;

/// The satellite systems whose RINEX 2 type names are converted (RTKLIB-EX has no case
/// for NavIC).
const CONVERTED_SYSTEMS: [System; 6] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::Sbas,
    System::BeiDou,
];

/// Station data of an observation file header.
///
/// The header lines can come again in the data, after an epoch flag 2, 3 or 4. The last
/// line of the file then holds for the whole file.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ObsStation {
    /// Antenna type and radome (`ANT # / TYPE`, 20 columns), trailing blanks cut. Empty:
    /// not given. A byte that is not UTF-8 is U+FFFD.
    pub antenna_type: String,
    /// Vector from the station mark to the antenna reference point (m), from
    /// `ANTENNA: DELTA H/E/N`. Zeros: no such line, or a line of zeros. A number that is
    /// blank or does not parse reads as 0. `ANTENNA: DELTA X/Y/Z` is not read.
    pub antenna_delta: EnuVector,
    /// Marker name (`MARKER NAME`, 60 columns), trailing blanks cut. Empty: not given. A
    /// byte that is not UTF-8 is U+FFFD.
    pub marker_name: String,
    /// Approximate position of the marker (ECEF, m) from `APPROX POSITION XYZ`. `None`:
    /// not given, all zero, or a coordinate is blank or not a finite number. RTKLIB-EX
    /// reads such a coordinate as 0 and keeps the position; no real file with such a line
    /// was found.
    pub position: Option<EcefPosition>,
}

impl Default for ObsStation {
    fn default() -> Self {
        Self {
            antenna_type: String::new(),
            antenna_delta: EnuVector::from_raw([0.0; 3]),
            marker_name: String::new(),
            position: None,
        }
    }
}

/// The observations of a RINEX 2 or RINEX 3 observation file.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct RinexObs {
    /// The RINEX version of the file, for example 2.10 or 3.04.
    pub version: f64,
    /// The epochs, sorted by time.
    pub epochs: Vec<ObsEpoch>,
    /// The number of records that were skipped because the satellite id has no
    /// satellite: the id is not valid or its PRN is outside the range of its system (for
    /// example `C56`, `C57` or `R28`). Only records of epochs with the flag 0, 1 or 6 are
    /// counted.
    pub skipped_records: usize,
    /// The number of observation values that were not read because the reader does not
    /// know the type of their column for the system of the satellite: a type letter
    /// other than `C`, `P`, `L`, `D` or `S` (known difference K8, point 1), a code that is
    /// not a RINEX 3.04 code, or a RINEX 2 name that RTKLIB-EX does not convert for the
    /// system (no RINEX 2 name of NavIC). A value counts when its field holds a number
    /// that is not 0 (0 is no value). Only records of a known satellite in epochs with the
    /// flag 0, 1 or 6 count. A record of a system with no type list in a RINEX 3 header has
    /// no column and does not count.
    pub unread_values: usize,
    /// The station data of the header.
    pub station: ObsStation,
    /// The time marks of the file (epoch flag 5), in the order of the file. See "Time
    /// marks" of [`read_obs`].
    pub marks: Vec<TimeMark>,
}

/// Reads a RINEX 2 or RINEX 3 observation file.
///
/// Versions 2.00 to 2.99 and 3.00 to 3.05 are read; a later version (RINEX 4) gives
/// [`Error::UnsupportedVersion`] (known difference D9). A file type other than `O`
/// gives [`Error::WrongFileType`]. A missing `# / TYPES OF OBSERV` (RINEX 2) or
/// `SYS / # / OBS TYPES` (RINEX 3) or `END OF HEADER` gives [`Error::Header`]. The
/// header lines `INTERVAL`, `TIME OF LAST OBS` and `GLONASS SLOT / FRQ #` are not
/// needed and not stored.
///
/// # Time systems
///
/// The time system comes from the system letter of `RINEX VERSION / TYPE` and from
/// `TIME OF FIRST OBS`. GPS, Galileo and QZSS times are read as GPS time. GLONASS time
/// (UTC, the letter `R` or `GLO`) is converted with
/// [`rtklib2_core::time::Time::utc_to_gps`] for every epoch. BeiDou time and NavIC time
/// give [`Error::Header`] (known difference D4: RTKLIB-EX keeps these times without a
/// conversion, so a BeiDou-time file is read 14 s off).
///
/// # Result
///
/// Each epoch record of the file with flag 0, 1 or 6 is one [`ObsEpoch`]. For the
/// flags 2 to 5 the count of the epoch line is the number of special records that
/// follow (RINEX 2.11 and 3.04 documents); the records of the flags 2, 3 and 4 are
/// header lines, which the reader applies (new observation types count for the next
/// epochs; a `SYS / # / OBS TYPES` line changes the types of its system only), and the
/// records of flag 5 (an external event) are skipped, and the time of its epoch line is a
/// time mark (see "Time marks"). The time of an epoch line of flag 2 to 5 may be blank.
/// Every other flag gives no epoch and its records are skipped. Epochs are
/// sorted by time (stable). Satellites of an epoch are sorted by
/// [`Satellite`](rtklib2_core::sat::Satellite). Of two records of one satellite in one
/// epoch record, the first in the file stays (known difference K19). Epochs with no
/// satellite record are dropped.
///
/// A record whose satellite id has no satellite is skipped and counted in
/// [`RinexObs::skipped_records`]. This is the case for `C56` (the BeiDou numbers are 1 to
/// 50), `C57` or `R28`. The next record is read as usual. A record of a system without a
/// type list in the header stays and has no signal. NavIC records are kept: the choice
/// of systems belongs to the user of the data, who makes it after the reader. A file
/// that ends inside an epoch gives the epochs before it; the last, incomplete epoch is
/// dropped.
///
/// A type that the reader does not know gives no error and moves no column: its values
/// are not read and are counted in [`RinexObs::unread_values`].
///
/// Each satellite has one [`SignalObs`] per observation code, in the order in which
/// the codes first have a non-empty field in the record. The reader keeps every code.
/// Which code a user takes for a frequency index is decided by [`ObsEpoch::code_selection`]
/// (see "Code selection"). The names of RINEX 2 are converted to RINEX 3 codes for the
/// system of the satellite (for example `C1` is `1C` and `P2` is `2W` for GPS). A
/// pseudorange, phase, Doppler and strength of one code are in one signal. When two types
/// of one kind give the same code (for example `C2` and `P2` of a version 2.12 file, both
/// `2W`), the last non-empty value wins; for a pseudorange in a file of version 2.11 or
/// lower the first non-empty value wins, the value of the primary slot of RTKLIB-EX. A
/// value that is blank or 0.0 is `None`, so the choice of [`SatObs::best_pseudorange`]
/// never takes a 0.0. A field that starts after the end of a short line is blank. The
/// LLI is the digit of the file, not only its low two bits (known difference K20). A
/// field with a blank value and an LLI digit whose low two bits are 0 is empty.
///
/// The digit after a pseudorange or phase value gives [`SignalObs::pseudorange_std`] or
/// [`SignalObs::phase_std`] by the rule of RTKLIB-EX: 1 to 9 give a deviation, and 0, a
/// blank or another character give `None`, never an error. It comes with the value that
/// is kept. RINEX names this column the signal strength indicator, so in an ordinary
/// file the number is no measured deviation. The digit after a Doppler or a signal
/// strength value is not read.
///
/// # Time marks
///
/// The time of an epoch line with flag 5 is a mark, in [`RinexObs::marks`] in the order of
/// the file, also when the count of that line is 0. It is converted to GPS time as the
/// epochs are. A blank time, or one that does not parse, gives no mark. [`TimeMark::epoch`]
/// is the next epoch after the place of the mark, and the number of epochs when none
/// follows. One case is different: a mark whose time is before the last epoch that was
/// kept goes to that epoch, when at least two epochs were kept before the mark. A mark
/// outside the span of [`ObsReadOptions`] is left out; the step leaves out no mark.
///
/// # Code selection
///
/// For a file of a version later than 2.11, each epoch has `code_selection` `Some`: for
/// each system and frequency index, the one code that RTKLIB-EX puts into the slot, made
/// by [`CodeSelection::select`] from the codes of all types (pseudorange, phase, Doppler
/// and strength, in list order) of the type list of that system. The list is the one
/// that is valid for the epoch: a special record (flag 3 or 4) that changes a list counts
/// from the next epoch on. For the RINEX 2 types the codes are the ones after the
/// conversion of the names, and for BeiDou in a file of version 3.02 after the change of
/// band `1` to `2`. [`SatObs::transmission_pseudorange`] and [`SatObs::pseudorange`] with
/// this selection give the values of the RTKLIB-EX slots. For a file of version 2.11 or
/// earlier the field is `None`: RTKLIB-EX takes the better of two codes of one index for
/// each satellite, which is [`SatObs::best_pseudorange`].
///
/// # Known differences from C
///
/// - D4: BeiDou time and NavIC time give an error (see "Time systems"); RTKLIB-EX reads
///   them without a conversion.
/// - D7: in a mixed RINEX 2 file, a special record (flag 4) with `# / TYPES OF OBSERV`
///   changes the types of every system. RTKLIB-EX ends the new list only for GPS, so the
///   other systems keep the tail of their old list.
/// - D9: a RINEX 4 file, a version above 2.99 and below 3.00 (for example 2.995) and a
///   version below 2.00 give [`Error::UnsupportedVersion`]; RTKLIB-EX reads the first
///   two with the RINEX 3 rules and a version below 2.00 with the RINEX 2 rules.
/// - KD-PP6: RTKLIB-EX loses a mark when the epoch after it is left out by the step or the
///   span, when a second mark follows it, and when no epoch follows it. This reader keeps
///   each mark.
/// - KD-PP7: RTKLIB-EX does not convert the time of a mark in a file with GLONASS time to
///   GPS time. This reader does.
/// - KD-PP17: RTKLIB-EX keeps the last epoch of a file that ends inside the record of its
///   last satellite, and takes the start of a cut number as the number. This reader drops
///   that epoch: the last line has no line end and stops inside the satellite id or inside
///   a value.
/// - K3: records that are less than 0.025 s apart are not merged into one epoch. Each
///   epoch record of the file is one epoch, also when two records have the same time
///   (RTKLIB-EX merges them when it groups the sorted records). Merging would need a time
///   per satellite.
/// - K7: an epoch line (also a RINEX 3 one that does not start with `>`) or a number
///   field that does not parse gives [`Error::Record`] (or [`Error::Header`] in the
///   header, also for the count of a `SYS / # / OBS TYPES` line) with the line number.
///   RTKLIB-EX skips the line or reads the field as 0.0. A valid file gives the same
///   data. A blank count of satellites, or a count of 0 or less, skips the line. A header
///   with no observation type list, a RINEX 2 type count of 0 or less, or a type count so
///   large that the file ends inside the header gives [`Error::Header`]. RTKLIB-EX reads
///   on with no observation types in the first two cases; in the third it reads the later
///   lines as types and gives no data. The antenna delta of [`RinexObs::station`] is
///   the exception: a number that is blank or does not parse reads as 0. RTKLIB-EX reads
///   the start of such a text as far as it is a number.
/// - K19: two records of one satellite in one epoch record: the first in the file stays,
///   and the later one is dropped. The RINEX reader of RTKLIB-EX keeps both; its
///   programs sort all records by time, receiver and satellite after reading and keep one
///   of each equal triple. Its sort does not keep the order of equal records, so which of
///   the two stays is not defined. The RTK engine of `rtklib2-core`, given two such
///   records, keeps the first. The single point engine drops both when they stand side by
///   side, as RTKLIB-EX does. The records of two epoch records with the same time stay one
///   in each epoch (K3). The solution of a file with such records can differ from
///   RTKLIB-EX where the two records differ.
/// - K20: the LLI of a phase value is the whole digit of the file (0 to 9). RTKLIB-EX
///   keeps only its low two bits. The engines of `rtklib2-core` read only the bits 0 and
///   1 (known difference D14 of the module documentation of `rtklib2_core::rtk`), so a
///   position does not change; a caller that reads [`SignalObs::lli`] sees the other
///   bits. No program of this repository reads a RINEX observation file into a result.
/// - K8: where the RINEX 2.11 and 3.04 documents and RTKLIB-EX differ, this reader follows
///   the documents; and it does not copy some limits of RTKLIB-EX. It holds for RINEX 3
///   too. Points:
///   1. A type name whose first letter is not `C`, `P`, `L`, `D` or `S` gives no data.
///      RTKLIB-EX reads such a type as a pseudorange. Its values count in
///      [`RinexObs::unread_values`].
///   2. The count of an epoch record with flag 2, 3, 4 or 5 is the number of special
///      records that follow. Flags 2, 3 and 4 read them as header lines. RTKLIB-EX reads
///      the records of flag 2 as observation data.
///   3. Flag 5 takes the time of its line as a mark and skips its event lines. RTKLIB-EX
///      returns at once and reads them as epoch lines.
///   4. After a flag 5 record RTKLIB-EX can drop the next epoch: when its interval to the
///      last epoch differs from the last interval by 0.025 s or more, it reads one more
///      epoch over it. This reader keeps it.
///   5. The continuation lines of a special record count as lines of the record.
///      RTKLIB-EX counts only the outer lines and reads one line too many for each
///      continuation line.
///   6. The epoch time of a record with flag 2 to 5 may be blank. RTKLIB-EX agrees for
///      flags 3 to 5 and skips the line for flag 2.
///   7. The Doppler and the signal strength are kept as `f64`; RTKLIB-EX stores a
///      single-precision number. So the last printed digit of a velocity from the Doppler can
///      differ.
///   8. An epoch has no limit of satellites. RTKLIB-EX reads at most 96 and drops the
///      rest.
///   9. For version 2.11 or lower, two pseudorange types of one code in the frequency
///      slots 0 to 2 (`C5` and `P5`, `C7` and `P7`) give two values in RTKLIB-EX: the
///      first in the primary slot and the second in an extra slot. This reader keeps the
///      first value only. Positioning in RTKLIB-EX uses the first value.
///  10. For version 2.11 or lower, two pseudorange types of one code outside the slots
///      0 to 2 (`C6` and `P6`, frequency index 3 for Galileo, QZSS and BeiDou; `C8`
///      and `P8`, index 4 for Galileo) are not handled by the priority rule of
///      RTKLIB-EX, so it keeps the last value. This reader keeps the first value. The
///      reference build of RTKLIB-EX has room for these indexes. A build with fewer
///      frequency slots writes outside its array for the indexes 3 and 4.
///  11. A type list label of the other main version is read over: `# / TYPES OF OBSERV`
///      in a RINEX 3 file (RTKLIB-EX reads it and ends the GPS list) and
///      `SYS / # / OBS TYPES` in a RINEX 2 file (RTKLIB-EX reads it). The RINEX 2.11 and
///      3.04 documents name each label for one version only.
///  12. A blank type name inside a `SYS / # / OBS TYPES` list does not end the list.
///      RTKLIB-EX counts the blank name and stops the list at the first empty name, so it
///      loses the later types of a malformed header. This reader reads them.
///  13. Two types of one code (for example `C2` and `P2` of RINEX 2.12, both `2W`) where
///      the second has a blank value and an LLI digit with one of its two low bits set:
///      RTKLIB-EX writes 0.0 over the first value. This reader keeps the first value.
///
/// A pseudorange or Doppler field with a blank value and LLI bits gives no value;
/// RTKLIB-EX stores 0.0, which every user reads as no value. This is not a difference.
///
/// ```
/// use rtklib2_formats::rinex::read_obs;
///
/// let header = |content: &str, label: &str| format!("{content:<60}{label}\n");
/// let text = [
///     header("     2.10           OBSERVATION DATA    G (GPS)", "RINEX VERSION / TYPE"),
///     header("     1    C1", "# / TYPES OF OBSERV"),
///     header("", "END OF HEADER"),
///     " 05  4  2  0  0  0.0000000  0  1G 3\n".to_string(),
///     "  24767686.375  \n".to_string(),
/// ]
/// .concat();
/// let obs = read_obs(text.as_bytes())?;
/// assert_eq!(obs.epochs.len(), 1);
/// assert_eq!(obs.epochs[0].time.format(3), "2005/04/02 00:00:00.000");
/// assert_eq!(obs.epochs[0].satellites[0].transmission_pseudorange(None), Some(24767686.375));
/// # Ok::<(), rtklib2_formats::Error>(())
/// ```
pub fn read_obs<R: BufRead>(reader: R) -> Result<RinexObs, Error> {
    read_obs_with(reader, &ObsReadOptions::default())
}

/// Reads a RINEX 2 or RINEX 3 observation file and keeps what `options` say: a time span, a
/// step, the signals of the engines. The other rules are those of [`read_obs`], which is
/// this function with the default options.
///
/// Epochs that are left out are not held in memory.
///
/// # Slip flags
///
/// A cycle slip flag (bit 0 of the loss of lock indicator) of an epoch that is left out
/// goes to the next kept record of the same satellite and code that has a phase. The half
/// cycle bit is not carried.
///
/// # Known differences from C
///
/// - KD-PP5: RTKLIB-EX gives the flag of a slip in a left out epoch to the first kept record
///   of the satellite, also when it has no phase, and then loses it. This reader keeps it
///   until the satellite has a phase again.
///
/// ```
/// use rtklib2_formats::rinex::{ObsReadOptions, read_obs_with};
///
/// let header = |content: &str, label: &str| format!("{content:<60}{label}\n");
/// let epoch = |second: u32| format!(" 05  4  2  0  0 {second:>2}.0000000  0  1G 3\n  24767686.375\n");
/// let text = [
///     header("     2.10           OBSERVATION DATA    G (GPS)", "RINEX VERSION / TYPE"),
///     header("     1    C1", "# / TYPES OF OBSERV"),
///     header("", "END OF HEADER"),
///     epoch(0),
///     epoch(1),
/// ]
/// .concat();
/// let mut options = ObsReadOptions::default();
/// options.interval = Some(2.0);
/// assert_eq!(read_obs_with(text.as_bytes(), &options)?.epochs.len(), 1);
/// # Ok::<(), rtklib2_formats::Error>(())
/// ```
pub fn read_obs_with<R: BufRead>(reader: R, options: &ObsReadOptions) -> Result<RinexObs, Error> {
    let mut decoder = Decoder::new(reader, options.clone());
    decoder.read_header()?;
    decoder.read_body()?;
    Ok(decoder.finish())
}

/// Reads a RINEX 2 or RINEX 3 observation file from a path. See [`read_obs`] for the rules.
///
/// ```no_run
/// use rtklib2_formats::rinex::read_obs_file;
///
/// let obs = read_obs_file("07590920.05o")?;
/// println!("{} epochs", obs.epochs.len());
/// # Ok::<(), rtklib2_formats::Error>(())
/// ```
pub fn read_obs_file<P: AsRef<Path>>(path: P) -> Result<RinexObs, Error> {
    let file = std::fs::File::open(path)?;
    read_obs(std::io::BufReader::new(file))
}

/// Why a read stops.
enum Fail {
    /// The file ends. In the header this is an error; in the body the incomplete
    /// epoch is dropped.
    Eof,
    Error(Error),
}

impl From<Error> for Fail {
    fn from(error: Error) -> Fail {
        Fail::Error(error)
    }
}

impl From<std::io::Error> for Fail {
    fn from(error: std::io::Error) -> Fail {
        Fail::Error(Error::Io(error))
    }
}

fn header_error(line: usize, reason: &'static str) -> Fail {
    Fail::Error(Error::Header { line, reason })
}

fn record_error(line: usize, reason: &'static str) -> Fail {
    Fail::Error(Error::Record { line, reason })
}

/// Reads the next line of the file, or stops with `Fail::Eof`.
fn take_line<R: BufRead>(lines: &mut Lines<R>) -> Result<Line, Fail> {
    lines.next_line()?.ok_or(Fail::Eof)
}

/// True for a last line without a line end that stops inside the satellite id or inside a
/// value: the file was cut there. The fields of a record start at `first_column`. A line
/// that stops at the end of a value, or behind it, is taken as whole.
fn is_cut(line: &Line, first_column: usize) -> bool {
    if line.ended {
        return false;
    }
    let bytes = line.bytes.strip_suffix(b"\r").unwrap_or(&line.bytes);
    bytes
        .len()
        .checked_sub(first_column)
        .is_none_or(|length| (1..VALUE_WIDTH).contains(&(length % FIELD_WIDTH)))
}

/// Reads a one-column digit field. A blank is 0.
fn parse_digit(column: &[u8]) -> Result<u8, ()> {
    match parse_number(column) {
        Ok(None) => Ok(0),
        // One column holds at most a digit, so the value is 0 to 9.
        Ok(Some(value)) if (0.0..=MAX_DIGIT).contains(&value) => Ok(value as u8),
        _ => Err(()),
    }
}

/// The RINEX 3 code of a RINEX 2 observation type for one system, or `None`. Returns the
/// kind letter and the code text (band digit and attribute letter).
fn convert_type(
    version: f64,
    system: System,
    name: [u8; TYPE_NAME_WIDTH],
) -> Option<(u8, [u8; 2])> {
    use System::{BeiDou, Galileo, Glonass, Gps, Qzss, Sbas};
    let [kind, band] = name;
    let late = version >= VERSION_2_12;
    let code: &[u8; 2] = match &name {
        b"P1" => match system {
            Gps => b"1W",
            Glonass => b"1P",
            _ => return None,
        },
        b"P2" => match system {
            Gps => b"2W",
            Glonass => b"2P",
            _ => return None,
        },
        b"C1" => match system {
            _ if late => return None,
            Gps | Glonass | Qzss | Sbas => b"1C",
            Galileo => b"1X",
            _ => return None,
        },
        b"C2" => match system {
            Gps if late => b"2W",
            Gps | Qzss | BeiDou => b"2X",
            Glonass => b"2C",
            _ => return None,
        },
        _ if late && band == b'A' => match system {
            Gps | Glonass | Qzss | Sbas => b"1C",
            _ => return None,
        },
        _ if late && band == b'B' => match system {
            Gps | Qzss => b"1X",
            _ => return None,
        },
        _ if late && band == b'C' => match system {
            Gps | Qzss => b"2X",
            _ => return None,
        },
        _ if late && band == b'D' => match system {
            Glonass => b"2C",
            _ => return None,
        },
        _ if late && band == b'1' => match system {
            Gps => b"1W",
            Glonass => b"1P",
            Galileo => b"1X",
            BeiDou => b"2X",
            _ => return None,
        },
        _ if !late && band == b'1' => match system {
            Gps | Glonass | Qzss | Sbas => b"1C",
            Galileo => b"1X",
            _ => return None,
        },
        _ if band == b'2' => match system {
            Gps => b"2W",
            Glonass => b"2P",
            Qzss | BeiDou => b"2X",
            _ => return None,
        },
        _ if band == b'5' => match system {
            Gps | Galileo | Qzss | Sbas => b"5X",
            _ => return None,
        },
        _ if band == b'6' => match system {
            Galileo | Qzss | BeiDou => b"6X",
            _ => return None,
        },
        _ if band == b'7' => match system {
            Galileo | BeiDou => b"7X",
            _ => return None,
        },
        _ if band == b'8' => match system {
            Galileo => b"8X",
            _ => return None,
        },
        _ => return None,
    };
    // The explicit names P1, P2, C1 and C2 give a pseudorange; the others keep the
    // letter of the file.
    let kind = if matches!(&name, b"P1" | b"P2" | b"C1" | b"C2") {
        b'C'
    } else {
        kind
    };
    Some((kind, *code))
}

/// The columns of the data lines for one system: one entry per header type.
fn build_columns(
    version: f64,
    system: System,
    names: &[[u8; TYPE_NAME_WIDTH]],
) -> Vec<Option<ObservationType>> {
    names
        .iter()
        .map(|name| {
            let (letter, code) = convert_type(version, system, *name)?;
            let kind = ObservationKind::from_letter(letter)?;
            let code = Code::from_rinex(std::str::from_utf8(&code).ok()?)?;
            Some(ObservationType::new(kind, code))
        })
        .collect()
}

/// The codes of all types of a RINEX 2 list for one system, in list order (the code of
/// every type, whatever its kind).
fn listed_codes_2(version: f64, system: System, names: &[[u8; TYPE_NAME_WIDTH]]) -> Vec<Code> {
    names
        .iter()
        .filter_map(|name| {
            let (_, code) = convert_type(version, system, *name)?;
            Code::from_rinex(std::str::from_utf8(&code).ok()?)
        })
        .collect()
}

/// The codes of all types of a RINEX 3 list, in list order.
fn listed_codes_3(names: &[[u8; SYSTEM_TYPE_NAME_WIDTH]]) -> Vec<Code> {
    names
        .iter()
        .filter_map(|name| Code::from_rinex(std::str::from_utf8(name.get(1..)?).ok()?))
        .collect()
}

/// The digit 1 to 9 of a deviation column, or `None` for any other content.
fn parse_deviation_digit(column: &[u8]) -> Option<u8> {
    match column.first() {
        Some(&digit @ b'1'..=b'9') => Some(digit - b'0'),
        _ => None,
    }
}

/// The pseudorange deviation (m) of a digit 1 to 9.
fn pseudorange_std_of(digit: u8) -> f64 {
    PSEUDORANGE_STD_SCALE * f64::from(1_u32 << (digit + PSEUDORANGE_STD_EXPONENT))
}

/// Reads the fields of one data line into `signals`. `columns` are the types of the
/// line, `first_column` is the column of the first field. A value that is not 0 in a
/// column with no type adds 1 to `unread`.
fn decode_line(
    current: &Line,
    columns: &[Option<ObservationType>],
    first_column: usize,
    first_pseudorange_wins: bool,
    signals: &mut Vec<SignalObs>,
    unread: &mut usize,
) -> Result<(), Fail> {
    for (slot, column) in columns.iter().enumerate() {
        let begin = first_column.saturating_add(slot.saturating_mul(FIELD_WIDTH));
        let Some(column) = column else {
            // A text that is no number is not counted and gives no error.
            let value = parse_number(field(&current.bytes, begin, VALUE_WIDTH));
            if matches!(value, Ok(Some(value)) if value != 0.0) {
                *unread = unread.saturating_add(1);
            }
            continue;
        };
        // A value of 0.0 is missing.
        let value = parse_number(field(&current.bytes, begin, VALUE_WIDTH))
            .map_err(|_| record_error(current.number, "observation value does not parse"))?
            .filter(|value| *value != 0.0);
        let lli = if column.kind() == ObservationKind::Phase {
            parse_digit(field(&current.bytes, begin.saturating_add(LLI_OFFSET), 1)).map_err(
                |()| record_error(current.number, "loss of lock indicator does not parse"),
            )?
        } else {
            0
        };
        if value.is_none() && lli & LLI_C_MASK == 0 {
            continue;
        }
        let index = match signals.iter().position(|s| s.code == column.code()) {
            Some(index) => index,
            None => {
                signals.push(SignalObs::new(column.code()));
                signals.len() - 1
            }
        };
        let Some(target) = signals.get_mut(index) else {
            continue;
        };
        let digit = parse_deviation_digit(field(
            &current.bytes,
            begin.saturating_add(DEVIATION_OFFSET),
            1,
        ));
        // Two types of one kind and one code: the last non-empty value wins. Up to
        // version 2.11 the first pseudorange wins.
        match column.kind() {
            ObservationKind::Pseudorange
                if first_pseudorange_wins && target.pseudorange.is_some() => {}
            ObservationKind::Pseudorange => {
                target.pseudorange = value;
                target.pseudorange_std = digit.map(pseudorange_std_of);
            }
            ObservationKind::Phase => {
                target.phase = value;
                target.lli = lli;
                target.phase_std = digit.map(|digit| f64::from(digit) * PHASE_STD_STEP);
            }
            ObservationKind::Doppler => target.doppler = value,
            ObservationKind::Strength => target.snr = value,
        }
    }
    Ok(())
}

/// Reads one RINEX 2 satellite record: the first line and, for more than 5 types, the
/// following lines.
///
/// With `decode` false (an unknown satellite, or an epoch whose flag has no data) the
/// lines are read and dropped. The number of lines depends on the number of header
/// types only.
fn read_record<R: BufRead>(
    lines: &mut Lines<R>,
    type_count: usize,
    columns: &[Option<ObservationType>],
    first: Line,
    decode: bool,
    first_pseudorange_wins: bool,
    unread: &mut usize,
) -> Result<Vec<SignalObs>, Fail> {
    let line_count = type_count.div_ceil(FIELDS_PER_LINE).max(1);
    let mut signals: Vec<SignalObs> = Vec::new();
    let mut current = first;
    for line_index in 0..line_count {
        if line_index > 0 {
            current = take_line(lines)?;
        }
        if is_cut(&current, 0) {
            return Err(Fail::Eof);
        }
        if !decode {
            continue;
        }
        let chunk = columns.chunks(FIELDS_PER_LINE).nth(line_index);
        decode_line(
            &current,
            chunk.unwrap_or_default(),
            0,
            first_pseudorange_wins,
            &mut signals,
            unread,
        )?;
    }
    Ok(signals)
}

/// The time system of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimeSystem {
    /// GPS time. Galileo and QZSS times are kept as they are; only UTC is converted.
    Gps,
    /// GLONASS time (UTC): converted to GPS time.
    Utc,
    /// BeiDou time: an error (known difference D4).
    BeiDou,
    /// NavIC time: an error (known difference D4).
    Navic,
}

/// The satellite system of a `SYS / # / OBS TYPES` line, from the letters `GREJSCI`.
fn system_of_letter(letter: u8) -> Option<System> {
    match letter {
        b'G' | b'R' | b'E' | b'J' | b'S' | b'C' | b'I' => System::from_letter(char::from(letter)),
        _ => None,
    }
}

/// The columns of a `SYS / # / OBS TYPES` line: a type is a kind letter and a RINEX 3
/// code. A type with an unknown kind letter or code gives no data (known difference K8,
/// point 1: RTKLIB-EX reads a pseudorange for an unknown letter, and drops a type with an
/// unknown code).
fn build_columns_3(names: &[[u8; SYSTEM_TYPE_NAME_WIDTH]]) -> Vec<Option<ObservationType>> {
    names
        .iter()
        .map(|name| {
            let kind = ObservationKind::from_letter(name[0])?;
            let code = Code::from_rinex(std::str::from_utf8(name.get(1..)?).ok()?)?;
            Some(ObservationType::new(kind, code))
        })
        .collect()
}

/// The number `index` of a header line with numbers in 14 columns each. `None` for a
/// field that is blank, not a number or not finite.
fn header_number(line: &[u8], index: usize) -> Option<f64> {
    let text = field(line, index * HEADER_NUMBER_WIDTH, HEADER_NUMBER_WIDTH);
    parse_number(text).ok().flatten()
}

/// Three numbers of a header line. A field that [`header_number`] does not read is 0.
fn header_triple(line: &[u8]) -> [f64; 3] {
    std::array::from_fn(|index| header_number(line, index).unwrap_or(0.0))
}

/// The position of an `APPROX POSITION XYZ` line, see [`ObsStation::position`].
fn header_position(line: &[u8]) -> Option<EcefPosition> {
    let xyz = [
        header_number(line, 0)?,
        header_number(line, 1)?,
        header_number(line, 2)?,
    ];
    (xyz != [0.0; 3]).then(|| EcefPosition::from_raw(xyz))
}

/// The state of the reader.
struct Decoder<R> {
    lines: Lines<R>,
    version: f64,
    version_seen: bool,
    /// The type names of the header (`# / TYPES OF OBSERV`, RINEX 2), 2 bytes each.
    names: Vec<[u8; TYPE_NAME_WIDTH]>,
    /// The columns of the data lines, for each system.
    columns: Vec<(System, Vec<Option<ObservationType>>)>,
    /// The time system of the epochs.
    time_system: TimeSystem,
    /// The number of records with an id that has no satellite.
    skipped: usize,
    /// The number of values in a column of an unknown type.
    unread: usize,
    /// The codes of all types of each system, in list order.
    listed: Vec<(System, Vec<Code>)>,
    /// The code selection of the epochs now: `None` up to version 2.11.
    selection: Option<CodeSelection>,
    epochs: Vec<ObsEpoch>,
    marks: Vec<TimeMark>,
    station: ObsStation,
    /// What to keep.
    options: ObsReadOptions,
    /// The slip flags of the epochs that are left out.
    slips: SlipHold,
}

impl<R: BufRead> Decoder<R> {
    fn new(reader: R, options: ObsReadOptions) -> Decoder<R> {
        Decoder {
            lines: Lines::new(reader),
            version: FIRST_VERSION,
            version_seen: false,
            names: Vec::new(),
            columns: Vec::new(),
            time_system: TimeSystem::Gps,
            skipped: 0,
            unread: 0,
            listed: Vec::new(),
            selection: None,
            epochs: Vec::new(),
            marks: Vec::new(),
            station: ObsStation::default(),
            options,
            slips: SlipHold::default(),
        }
    }

    fn next_line(&mut self) -> Result<Line, Fail> {
        take_line(&mut self.lines)
    }

    /// True for a RINEX 3 file.
    fn is_version_3(&self) -> bool {
        self.version >= FIRST_VERSION_3
    }

    /// Reads the header up to `END OF HEADER`.
    fn read_header(&mut self) -> Result<(), Error> {
        match self.header_loop() {
            Ok(()) => Ok(()),
            Err(Fail::Error(error)) => Err(error),
            Err(Fail::Eof) => Err(Error::Header {
                line: self.lines.number().max(1),
                reason: "the file ends before END OF HEADER",
            }),
        }
    }

    fn header_loop(&mut self) -> Result<(), Fail> {
        loop {
            let line = self.next_line()?;
            let label = header_label(&line.bytes);
            if label_has(label, "RINEX VERSION / TYPE") {
                self.apply_version(&line)?;
            } else if label_has(label, "PGM / RUN BY / DATE") || label_has(label, "COMMENT") {
                // No data of these lines is used.
            } else if !self.version_seen {
                // While the file type is blank, a line is ignored.
                if label_has(label, "END OF HEADER") {
                    return Err(header_error(line.number, "RINEX VERSION / TYPE is missing"));
                }
            } else {
                self.apply_header_line(&line)?;
                if label_has(label, "END OF HEADER") {
                    if self.columns.is_empty() {
                        return Err(header_error(
                            line.number,
                            if self.is_version_3() {
                                "SYS / # / OBS TYPES is missing"
                            } else {
                                "# / TYPES OF OBSERV is missing"
                            },
                        ));
                    }
                    self.check_time_system(line.number)?;
                    return Ok(());
                }
            }
        }
    }

    /// An error for a time system that the reader does not convert (known difference
    /// D4). `line` is the number of the line that reports it.
    fn check_time_system(&self, line: usize) -> Result<(), Fail> {
        match self.time_system {
            TimeSystem::Gps | TimeSystem::Utc => Ok(()),
            TimeSystem::BeiDou => Err(header_error(line, "BeiDou time is not supported")),
            TimeSystem::Navic => Err(header_error(line, "NavIC time is not supported")),
        }
    }

    /// Makes the code selection of the epochs from the lists now. Up to version 2.11
    /// RTKLIB-EX uses the rule of each satellite and there is no selection.
    fn update_selection(&mut self) {
        self.selection = (self.version > OLD_RULE_UP_TO).then(|| {
            let mut selection = CodeSelection::default();
            for (system, codes) in &self.listed {
                selection.select(*system, codes);
            }
            selection
        });
    }

    /// Sets the list of codes of one system.
    fn set_listed(&mut self, system: System, codes: Vec<Code>) {
        match self.listed.iter_mut().find(|(listed, _)| *listed == system) {
            Some((_, old)) => *old = codes,
            None => self.listed.push((system, codes)),
        }
        self.update_selection();
    }

    /// The line `RINEX VERSION / TYPE`.
    fn apply_version(&mut self, line: &Line) -> Result<(), Fail> {
        let version = parse_version_line_up_to(line, OBSERVATION_FILE_TYPE, LAST_OBS_VERSION)?;
        self.version = version;
        self.version_seen = true;
        // The system letter sets the default time system. Galileo and QZSS times are
        // kept as they are, so they are read as GPS time.
        match system_letter(&line.bytes) {
            b' ' | b'G' | b'S' | b'M' | b'E' | b'J' => self.time_system = TimeSystem::Gps,
            b'R' => self.time_system = TimeSystem::Utc,
            b'C' => self.time_system = TimeSystem::BeiDou,
            b'I' => self.time_system = TimeSystem::Navic,
            _ => {}
        }
        Ok(())
    }

    /// A header line of an observation file, in the header or after epoch flag 3 or 4.
    /// Returns the number of continuation lines that the function read.
    fn apply_header_line(&mut self, line: &Line) -> Result<usize, Fail> {
        let label = header_label(&line.bytes);
        if label_has(label, "SYS / # / OBS TYPES") {
            return self.apply_system_types(line);
        }
        if label_has(label, "# / TYPES OF OBSERV") {
            return self.apply_types(line);
        }
        if label_has(label, "MARKER NAME") {
            self.station.marker_name = field_text(field(&line.bytes, 0, LABEL_COLUMN));
        }
        if label_has(label, "APPROX POSITION XYZ") {
            self.station.position = header_position(&line.bytes);
        }
        if label_has(label, "ANT # / TYPE") {
            self.station.antenna_type =
                field_text(field(&line.bytes, ANTENNA_TYPE_COLUMN, ANTENNA_TYPE_WIDTH));
        }
        if label_has(label, "ANTENNA: DELTA H/E/N") {
            let [height, east, north] = header_triple(&line.bytes);
            self.station.antenna_delta = EnuVector::from_raw([east, north, height]);
        }
        if label_has(label, "TIME OF FIRST OBS") {
            // An unknown or blank text keeps the time system.
            match field(&line.bytes, TIME_SYSTEM_COLUMN, TIME_SYSTEM_WIDTH) {
                b"GPS" | b"GAL" | b"QZS" => self.time_system = TimeSystem::Gps,
                b"GLO" => self.time_system = TimeSystem::Utc,
                b"BDT" => self.time_system = TimeSystem::BeiDou,
                b"IRN" => self.time_system = TimeSystem::Navic,
                _ => {}
            }
        }
        Ok(0)
    }

    /// The line `SYS / # / OBS TYPES` with its continuation lines (RINEX 3). A RINEX 2 file
    /// ignores it (RTKLIB-EX reads it too, and a RINEX 2 file has none). A system letter
    /// that is not known ignores the line.
    fn apply_system_types(&mut self, line: &Line) -> Result<usize, Fail> {
        if !self.is_version_3() {
            return Ok(0);
        }
        let letter = field(&line.bytes, SYSTEM_TYPES_LETTER_COLUMN, 1)
            .first()
            .copied()
            .unwrap_or(b' ');
        let Some(system) = system_of_letter(letter) else {
            return Ok(0);
        };
        // A blank or non-positive count gives an empty list.
        let count = parse_number(field(
            &line.bytes,
            SYSTEM_TYPES_COUNT_COLUMN,
            SYSTEM_TYPES_COUNT_WIDTH,
        ))
        .map_err(|_| {
            header_error(
                line.number,
                "the number of observation types does not parse",
            )
        })?
        .filter(|count| *count >= MIN_COUNT)
        .map_or(0, |count| count as usize);
        let mut names: Vec<[u8; SYSTEM_TYPE_NAME_WIDTH]> = Vec::new();
        let mut current = line.bytes.clone();
        let mut column = SYSTEM_FIRST_TYPE_COLUMN;
        let mut extra_lines = 0usize;
        for _ in 0..count {
            if column > SYSTEM_LAST_TYPE_COLUMN {
                current = self.next_line()?.bytes;
                extra_lines = extra_lines.saturating_add(1);
                column = SYSTEM_FIRST_TYPE_COLUMN;
            }
            if names.len() < MAX_OBS_TYPES - 1 {
                let mut name = [b' '; SYSTEM_TYPE_NAME_WIDTH];
                for (target, source) in
                    name.iter_mut()
                        .zip(field(&current, column, SYSTEM_TYPE_NAME_WIDTH))
                {
                    *target = *source;
                }
                names.push(name);
            }
            column += SYSTEM_TYPE_STEP;
        }
        // BeiDou of version 3.02: band 1 is band 2.
        if system == System::BeiDou
            && (self.version - BEIDOU_B1_VERSION).abs() < BEIDOU_B1_TOLERANCE
        {
            for name in &mut names {
                if let Some(band) = name.get_mut(1).filter(|band| **band == b'1') {
                    *band = b'2';
                }
            }
        }
        self.set_listed(system, listed_codes_3(&names));
        let columns = build_columns_3(&names);
        match self
            .columns
            .iter_mut()
            .find(|(listed, _)| *listed == system)
        {
            Some((_, old)) => *old = columns,
            None => self.columns.push((system, columns)),
        }
        Ok(extra_lines)
    }

    /// The line `# / TYPES OF OBSERV` with its continuation lines.
    fn apply_types(&mut self, line: &Line) -> Result<usize, Fail> {
        if self.is_version_3() {
            // RTKLIB-EX reads the count, but converts no type for a RINEX 3 file (known
            // difference K8, point 11).
            return Ok(0);
        }
        let count = parse_number(field(&line.bytes, TYPES_COUNT_COLUMN, TYPES_COUNT_WIDTH))
            .map_err(|_| {
                header_error(
                    line.number,
                    "the number of observation types does not parse",
                )
            })?
            .filter(|count| *count >= MIN_COUNT)
            .ok_or_else(|| header_error(line.number, "there is no observation type"))?;
        // The conversion truncates and saturates; the loop ends with the file.
        let count = count as usize;
        let mut names = Vec::new();
        let mut current = line.bytes.clone();
        let mut column = FIRST_TYPE_COLUMN;
        let mut extra_lines = 0usize;
        for _ in 0..count {
            if column > LAST_TYPE_COLUMN {
                current = self.next_line()?.bytes;
                extra_lines = extra_lines.saturating_add(1);
                column = FIRST_TYPE_COLUMN;
            }
            if names.len() < MAX_OBS_TYPES - 1 {
                let mut name = [b' '; TYPE_NAME_WIDTH];
                for (target, source) in
                    name.iter_mut()
                        .zip(field(&current, column, TYPE_NAME_WIDTH))
                {
                    *target = *source;
                }
                names.push(name);
            }
            column += TYPE_STEP;
        }
        self.names = names;
        for system in CONVERTED_SYSTEMS {
            let codes = listed_codes_2(self.version, system, &self.names);
            self.set_listed(system, codes);
        }
        self.columns = CONVERTED_SYSTEMS
            .iter()
            .map(|system| (*system, build_columns(self.version, *system, &self.names)))
            .collect();
        // RTKLIB-EX converts no RINEX 2 name of NavIC: its columns are all unknown, so its
        // values count as unread.
        self.columns
            .push((System::Navic, vec![None; self.names.len()]));
        Ok(extra_lines)
    }

    /// Reads all epochs up to the end of the file.
    fn read_body(&mut self) -> Result<(), Error> {
        while let Some(line) = self.lines.next_line()? {
            match self.read_epoch(&line) {
                Ok(()) => {}
                // A file that ends inside an epoch: that epoch is dropped.
                Err(Fail::Eof) => break,
                Err(Fail::Error(error)) => return Err(error),
            }
        }
        Ok(())
    }

    /// One epoch record.
    fn read_epoch(&mut self, head: &Line) -> Result<(), Fail> {
        let version_3 = self.is_version_3();
        let flag_column = if version_3 {
            EPOCH_3_FLAG_COLUMN
        } else {
            FLAG_COLUMN
        };
        let count_column = if version_3 {
            EPOCH_3_COUNT_COLUMN
        } else {
            COUNT_COLUMN
        };
        let flag = parse_digit(field(&head.bytes, flag_column, 1))
            .map_err(|()| record_error(head.number, "epoch flag does not parse"))?;
        let count = parse_number(field(&head.bytes, count_column, COUNT_WIDTH))
            .map_err(|_| record_error(head.number, "satellite count does not parse"))?;
        // A mark has no records of its own, so it counts with a count of 0 too.
        if flag == FLAG_EVENT {
            self.add_mark(head);
        }
        // A count of 0 or less skips the line.
        let Some(count) = count.filter(|count| *count >= MIN_COUNT) else {
            return Ok(());
        };
        // The conversion truncates and saturates; reading stops at the end of the file.
        let count = count as usize;
        // The time of these records may be blank, so it is not read (K8).
        if (FLAG_MOVING_ANTENNA..=FLAG_EVENT).contains(&flag) {
            return self.read_special_lines(flag, count);
        }
        let keep = DATA_FLAGS.contains(&flag);
        let (time, records) = if version_3 {
            if head.bytes.first() != Some(&EPOCH_MARK) {
                return Err(record_error(
                    head.number,
                    "epoch line does not start with >",
                ));
            }
            let time = parse_time(field(&head.bytes, EPOCH_3_TIME_COLUMN, EPOCH_3_TIME_WIDTH))
                .map_err(|reason| record_error(head.number, reason))?;
            (time, self.read_records_3(count, keep)?)
        } else {
            let time = parse_time(field(&head.bytes, 0, EPOCH_TIME_WIDTH))
                .map_err(|reason| record_error(head.number, reason))?;
            (time, self.read_records_2(head, count, keep)?)
        };
        if keep && !records.is_empty() {
            self.add_epoch(self.to_gpst(time), records);
        }
        Ok(())
    }

    /// A time of the file in GPST. Only UTC is converted.
    fn to_gpst(&self, time: Time) -> Time {
        if self.time_system == TimeSystem::Utc {
            time.utc_to_gps()
        } else {
            time
        }
    }

    /// The time mark of an epoch line with flag 5, see "Time marks" of [`read_obs`].
    fn add_mark(&mut self, head: &Line) {
        let (column, width) = if self.is_version_3() {
            (EPOCH_3_TIME_COLUMN, EPOCH_3_TIME_WIDTH)
        } else {
            (0, EPOCH_TIME_WIDTH)
        };
        let Ok(time) = parse_time(field(&head.bytes, column, width)) else {
            return;
        };
        let time = self.to_gpst(time);
        if !self.options.in_span(time) {
            return;
        }
        let mut epoch = self.epochs.len();
        if epoch >= LATE_MARK_EPOCHS
            && self
                .epochs
                .last()
                .is_some_and(|last| time - last.time < 0.0)
        {
            epoch -= 1;
        }
        self.marks.push(TimeMark { time, epoch });
    }

    /// Adds an epoch, or keeps only its slip flags when the options leave it out.
    fn add_epoch(&mut self, time: Time, mut satellites: Vec<SatObs>) {
        if !self.options.keeps(time) {
            self.slips.hold(&satellites);
            return;
        }
        self.slips.restore(&mut satellites);
        let mut epoch = ObsEpoch {
            time,
            satellites,
            code_selection: self.selection,
        };
        if self.options.engine_signals_only {
            keep_engine_signals(&mut epoch);
        }
        self.epochs.push(epoch);
    }

    /// The satellite records of a RINEX 2 epoch: the ids on the epoch line (and the
    /// lines after it), then the data lines.
    fn read_records_2(
        &mut self,
        head: &Line,
        count: usize,
        keep: bool,
    ) -> Result<Vec<SatObs>, Fail> {
        let mut satellites = Vec::new();
        let mut current = head.bytes.clone();
        for index in 0..count {
            let slot = index % SATS_PER_LINE;
            if slot == 0 && index > 0 {
                current = self.next_line()?.bytes;
            }
            let start = FIRST_SAT_COLUMN + slot * SAT_WIDTH;
            satellites.push(parse_satellite(field(&current, start, SAT_WIDTH)));
        }
        let mut records = Vec::new();
        for satellite in satellites {
            let first = self.next_line()?;
            let decode = keep && satellite.is_some();
            if keep && satellite.is_none() {
                self.skipped = self.skipped.saturating_add(1);
            }
            let columns = satellite
                .and_then(|sat| {
                    self.columns
                        .iter()
                        .find(|(system, _)| *system == sat.system())
                })
                .map_or(&[][..], |(_, columns)| columns.as_slice());
            let signals = read_record(
                &mut self.lines,
                self.names.len(),
                columns,
                first,
                decode,
                self.version <= OLD_RULE_UP_TO,
                &mut self.unread,
            )?;
            if let (true, Some(satellite)) = (decode, satellite) {
                records.push(SatObs { satellite, signals });
            }
        }
        Ok(records)
    }

    /// The satellite records of a RINEX 3 epoch: one line each, with the satellite id
    /// in the first three columns.
    fn read_records_3(&mut self, count: usize, keep: bool) -> Result<Vec<SatObs>, Fail> {
        let mut records = Vec::new();
        for _ in 0..count {
            let line = self.next_line()?;
            if is_cut(&line, RECORD_3_FIRST_FIELD_COLUMN) {
                return Err(Fail::Eof);
            }
            if !keep {
                continue;
            }
            let Some(satellite) = parse_satellite(field(&line.bytes, 0, SAT_WIDTH)) else {
                self.skipped = self.skipped.saturating_add(1);
                continue;
            };
            let columns = self
                .columns
                .iter()
                .find(|(system, _)| *system == satellite.system())
                .map_or(&[][..], |(_, columns)| columns.as_slice());
            let mut signals = Vec::new();
            decode_line(
                &line,
                columns,
                RECORD_3_FIRST_FIELD_COLUMN,
                false,
                &mut signals,
                &mut self.unread,
            )?;
            records.push(SatObs { satellite, signals });
        }
        Ok(records)
    }

    /// The special records after epoch flag 2, 3, 4 or 5. Flags 2, 3 and 4 give header
    /// lines, which are applied; flag 5 gives event lines, which are skipped. The count
    /// of the epoch line is the number of these lines, and the continuation lines of
    /// `# / TYPES OF OBSERV` are lines of the count (known difference K8).
    fn read_special_lines(&mut self, flag: u8, count: usize) -> Result<(), Fail> {
        let mut remaining = count;
        while remaining > 0 {
            let line = self.next_line()?;
            remaining -= 1;
            if flag != FLAG_EVENT {
                let used = self.apply_header_line(&line)?;
                remaining = remaining.saturating_sub(used);
                self.check_time_system(line.number)?;
            }
        }
        Ok(())
    }

    /// Sorts the epochs and their satellites, and drops a later record of the same
    /// satellite in one epoch.
    fn finish(self) -> RinexObs {
        let mut marks = self.marks;
        let (mut epochs, places) = sort_epochs(self.epochs);
        for mark in &mut marks {
            // A mark behind the last epoch stays there.
            if let Some(&place) = places.get(mark.epoch) {
                mark.epoch = place;
            }
        }
        for epoch in &mut epochs {
            // The sort is stable, so the first record of a satellite stays.
            epoch.satellites.sort_by_key(|sat| sat.satellite);
            epoch.satellites.dedup_by_key(|sat| sat.satellite);
        }
        RinexObs {
            version: self.version,
            epochs,
            skipped_records: self.skipped,
            unread_values: self.unread,
            station: self.station,
            marks,
        }
    }
}

/// Sorts the epochs by time (stable). Also gives the new place of each old place.
pub(super) fn sort_epochs(epochs: Vec<ObsEpoch>) -> (Vec<ObsEpoch>, Vec<usize>) {
    let mut numbered: Vec<(usize, ObsEpoch)> = epochs.into_iter().enumerate().collect();
    numbered.sort_by(|a, b| time_order(a.1.time, b.1.time));
    let mut places = vec![0; numbered.len()];
    for (new, (old, _)) in numbered.iter().enumerate() {
        if let Some(place) = places.get_mut(*old) {
            *place = new;
        }
    }
    (
        numbered.into_iter().map(|(_, epoch)| epoch).collect(),
        places,
    )
}
