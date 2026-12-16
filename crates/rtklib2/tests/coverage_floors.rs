//! Line coverage floors. The file `testdata/coverage/floors.tsv` has one row per Rust
//! source file of the library crates and of the CLI: the path, a floor in percent (an
//! integer from 0 to 100, or `none`) and a note. Fields are separated by a tab.
//!
//! Without the variable `RTKLIB2_COVERAGE_LCOV` the test checks the form of the file and
//! its file set only, so it runs in every check job. With the variable (one or more
//! lcov files made by cargo-llvm-cov, split like a path list) it also checks the measured
//! lines. Each hit prints as `floors.tsv:<line>: <tag> <text>`. The rules:
//!
//! * C1: the first line is the header `path`, `floor`, `note`.
//! * C2: each row has 3 fields; rows are sorted by path (byte order); no path twice.
//! * C3: the floor is an integer from 0 to 100 or `none`; a `none` row has a note.
//! * C4: the row paths are exactly the `.rs` files below `crates/<crate>/src/` of the
//!   crates `rtklib2`, `rtklib2-cli`, `rtklib2-core`, `rtklib2-formats` and
//!   `rtklib2-stream`, without the files that cargo-llvm-cov leaves out by default (a
//!   folder named `tests` in the path; a file `tests.rs`, `*_tests.rs` or `*-tests.rs`).
//! * C5 (lcov given): a row with a number has a record in each lcov file (its `SF:` path
//!   ends with `/` and the row path) with `LF:` above 0.
//! * C6 (lcov given): the measured value (100 x LH / LF, the lowest over the lcov files)
//!   is at least the floor.
//!
//! The test prints the number of rows, the rows with a number, the measured value of each
//! row with lines and each row that is more than `STALE_GAP` points above its floor.
//!
//! Update mode: with `RTKLIB2_UPDATE_COVERAGE_FLOORS=1` the test first rewrites the file
//! (sorted). A new source file gets `none` and the note `new`; a gone file loses its
//! row. With lcov files: a spread (highest minus lowest measured value over the files)
//! above the slack of the crate gives `none` and the note `timing` (a row that had a
//! number keeps it and a line is printed); no record or no lines gives `none` and the
//! note `no lines`; else the new floor is the lowest measured value minus the slack,
//! rounded down, at least 0, and never lower than the old number. Then the rules run on
//! the new file.
//!
//! A floor says that a line ran under some test, not that a test checked its result.
//! The percent of a file counts the lines of its own unit tests too. Only Linux on
//! x86-64, a debug build and the default features are measured; code for other systems
//! and the build without `std` is not. A refactor can lower a percent with no loss of
//! tests; then a floor is lowered by hand. Timing code of `rtklib2-stream` moves between
//! runs, so that crate has a larger slack and `timing` rows have no floor.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

mod common;

use common::{CRATES_DIR, is_rust_source, root, walk};

/// The floors file, from the workspace root.
const FLOORS_FILE: &str = "testdata/coverage/floors.tsv";

/// Name of the floors file in a hit.
const FLOORS_NAME: &str = "floors.tsv";

/// The first line of the floors file.
const HEADER: &str = "path\tfloor\tnote";

/// Number of fields of a row.
const FIELD_COUNT: usize = 3;

/// The crates whose sources have rows.
const CRATES: [&str; 5] = [
    "rtklib2",
    "rtklib2-cli",
    "rtklib2-core",
    "rtklib2-formats",
    "rtklib2-stream",
];

/// Folder of the sources inside a crate folder.
const SRC_DIR: &str = "src";

/// Variable with the lcov files, split like a path list.
const LCOV_VARIABLE: &str = "RTKLIB2_COVERAGE_LCOV";

/// Variable that switches the update mode on, with the value `1`.
const UPDATE_VARIABLE: &str = "RTKLIB2_UPDATE_COVERAGE_FLOORS";

/// Value of the update variable.
const UPDATE_ON: &str = "1";

/// The value of a row without a floor.
const NONE: &str = "none";

/// Note of a row for a file that is new.
const NOTE_NEW: &str = "new";

/// Note of a row whose measured value moves between runs.
const NOTE_TIMING: &str = "timing";

/// Note of a row for a file with no measured lines.
const NOTE_NO_LINES: &str = "no lines";

/// Note of a row that has a floor made by the update mode.
const NOTE_MEASURED: &str = "measured";

/// Allowed spread and distance of the floor, in points of percent.
const SLACK: f64 = 1.0;

/// The same for the crate with threads, sockets and timers.
const STREAM_SLACK: f64 = 5.0;

/// Folder of the crate that gets `STREAM_SLACK`, with the slash.
const STREAM_PREFIX: &str = "crates/rtklib2-stream/";

/// A measured value this many points above its floor is printed as stale.
const STALE_GAP: f64 = 10.0;

/// Highest floor.
const MAX_FLOOR: u32 = 100;
