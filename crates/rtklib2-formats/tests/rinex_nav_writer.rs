//! Tests of RINEX navigation writer (`rtklib2_formats::rinex::write_nav`).
//!
//! Sources of expected values:
//! - the 4 stored C navigation files of `convbin`
//!   (`testdata/reference/ubx_20080526_*.nav`, section 19 of
//!   `testdata/reference/commands.txt`): test `round_trip_c_files`;
//! - the local C navigation files of runs 1, 2 and 6 (section 10): ignored test
//!   `local_rinex_nav_writer_roundtrip`; it prints no value and no text, only ids;
//! - C format strings of `src/rinex.c` at reference commit 62d4677, worked out by hand:
//!   each such value says "By hand from <C lines>". These tests check branches that the
//!   stored files do not reach; they are no check against C output.
//!
//! Header values of round trip are written here from the C header text. Records are
//! paired by key (satellite and time of clock, first 23 chars of line 1 for version 3, 22
//! for version 2), because the reader of the library sorts the records and C writes them
//! in its own order. A C record of SBAS is dropped (the reader does not keep it, D10;
//! RR-177).
//!
//! Number text depends on `log10` and `pow` of the math library (epic rule E14). On the
//! host of the stored output, in a release build, the written text equals the C text.
//! Elsewhere each number token is within one print step of `%0*.0f` (`src/rinex.c:2600`),
//! and every other byte is equal.

mod common;
mod convbin;
mod local_record;

use convbin::{
    ION_DIGITS, IonLine, NAV_DIGITS, assert_same_text, ion_lines, nav_value_matches,
    parse_nav_value, stored, stored_text, without_run_date,
};
use local_record::{
    LOCAL_FOLDER_PREFIX, LOCAL_RECORD, ZEDF9P_20261205, ZEDF9P_20261205_COUNTS, local_file,
    quiet_panics, read_local_record, rinex2_gnav_relative, rinex2_nav_relative,
    rinex3_nav_relative, rinex305_nav_relative,
};
use rtklib2_core::atmos::Klobuchar;
use rtklib2_core::ephemeris::{Ephemeris, GlonassEphemeris, GroupDelay, Navigation};
use rtklib2_core::sat::System;
use rtklib2_core::time::Time;
use rtklib2_formats::Error;
use rtklib2_formats::rinex::{
    NavFileKind, NavHeader, NavIonosphere, read_nav_file, write_ephemeris, write_glonass_ephemeris,
    write_nav_header,
};

/// Column (0-based) where the label of a header line starts. C: `%-60.60s%-20s`,
/// `src/rinex.c:2306`.
const LABEL_AT: usize = 60;

/// Label of the last header line.
const END_LABEL: &str = "END OF HEADER";

/// Label of a comment line.
const COMMENT_LABEL: &str = "COMMENT";

/// Blanks that start a continuation line of a record (`sep` is 3 or 4 blanks;
/// `src/rinex.c:2805`, `2810`, `2959`, `2965`).
const CONTINUATION: &str = "   ";

/// Width of the key of a record in a version 3 file: `%-3s %04.0f` and 5 times ` %02.0f`
/// (`src/rinex.c:2803`).
const KEY_WIDTH_V3: usize = 23;

/// Width of the key of a record in a version 2 file: `%2d %02d` and 4 times ` %02.0f`,
/// then ` %04.1f` (`src/rinex.c:2808`, `2957`).
const KEY_WIDTH_V2: usize = 22;

/// First version of RINEX 3 as a number.
const FIRST_VERSION_3: f64 = 3.0;

/// First letter of an SBAS record (C `sat2code`, `src/rinex.c:195`).
const SBAS_LETTER: char = 'S';

/// Systems of C default of `convbin` (C `navsys`), all seven.
const ALL_SYSTEMS: [System; 7] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
    System::Navic,
    System::Sbas,
];

/// Systems of run u4 (`-y S`: SBAS off).
const NO_SBAS_SYSTEMS: [System; 6] = [
    System::Gps,
    System::Glonass,
    System::Galileo,
    System::Qzss,
    System::BeiDou,
    System::Navic,
];

// --------------------------------------------------------------------------------- Round
// trip: split of C text and comparison
// ---------------------------------------------------------------------------------

/// Whether the run is a release build on the host of the stored output: the written text
/// must equal the C text byte for byte (epic rule E14).
const EXACT: bool = common::STORED_OUTPUT_HOST && !cfg!(debug_assertions);

