// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD
// 2-Clause license, see LICENSE.

//! The command `rnx2rtkp`: computes receiver positions from RINEX files, as the
//! program `rnx2rtkp` of RTKLIB-EX does.
//!
//! # Known differences from C
//!
//! - KD-RX1: an option value that RTKLIB-EX cuts, guesses or skips is an option
//!   error.
//! - KD-RX2: a wrong command line ends with exit code 2 before any file is opened,
//!   another error with exit code 1. RTKLIB-EX ends with exit code 0 after most
//!   errors.
//! - KD-RX3: `--help` and `-h` as the only argument print the help. `--version`
//!   prints `rtklib2 <version>`. The help names the options of this program only.
//!   An unknown option and an option with no value are option errors; RTKLIB-EX
//!   prints the help and exits 0. The trace option `-x` is not supported.
//! - KD-RX6: all input files are used. RTKLIB-EX drops the files after the 16th
//!   with no message.

mod args;
