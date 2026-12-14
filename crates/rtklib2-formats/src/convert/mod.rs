// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu. BSD 2-Clause license, see LICENSE.

//! Converter of raw receiver data to RINEX (path of the C program `convbin`).
//!
//! Parts, one module each:
//!
//! * [`obstypes`]: the observation types of the RINEX header (C `src/convrnx.c`,
//!   `sort_obstype`, `setopt_obstype`, `convcode`; options of `convbin`).

mod input;
pub mod obstypes;
pub mod options;
mod scan;
mod screen;
