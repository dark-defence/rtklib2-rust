// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Converter of raw receiver data to RINEX (path of the C program `convbin`).
//!
//! Parts, one module each:
//!
//! * [`obstypes`]: the observation types of the RINEX header (C `src/convrnx.c`,
//!   `sort_obstype`, `setopt_obstype`, `convcode`; options of `convbin`).
//! * [`options`]: the options of the converter, the input trait and the comment list of
//!   the header (C `rnxopt_t`, `rnxcomment`).
//! * [`scan`]: pass 1, which scans the inputs and gives the values of the headers (C
//!   `scan_file`, `setopt_file`, `setopt_apppos`).
//! * [`mod@write`]: pass 2, which writes the observation and navigation records and the
//!   SBAS message log (C `convrnx_s`, `convobs`, `convnav`, `convsbs`).
//!
//! The time rules of the passes, the decoder of the input and the half-cycle correction
//! are private modules of this one.

mod halfc;
mod input;
pub mod obstypes;
pub mod options;
mod sbas;
pub mod scan;
mod screen;

pub mod write;
