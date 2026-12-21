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
//!
//! # Convert and read back
//!
//! A made-up RTCM 1002 packet holds GPS G03 at time of week 0. Its L1 C/A range is
//! 19986302.228 m, phase-minus-range is 1 m and CNR is 45 dB-Hz. Fields follow
//! `decode_type1002` in C `src/rtcm3.c`. Range is `(10000000 * 20 + 66 * 299792458)`
//! mm. Bytes include CRC-24Q. The week comes from explicit GPST. Both passes reopen the
//! same byte slice.
//!
//! ```
//! use std::io::{self, Cursor, Read};
//! use rtklib2_core::sat::{Satellite, System};
//! use rtklib2_core::signal::Code;
//! use rtklib2_core::time::Time;
//! use rtklib2_formats::convert::options::{ConvertInput, ConvertOptions, InputFormat};
//! use rtklib2_formats::convert::scan::scan;
//! use rtklib2_formats::convert::write::{RinexOutputs, write_rinex};
//! use rtklib2_formats::rinex::read_obs;
//!
//! struct Bytes(Vec<u8>);
//! impl ConvertInput for Bytes {
//!     fn name(&self) -> &str { "memory.rtcm3" }
//!     fn open(&self) -> io::Result<Box<dyn Read + '_>> {
//!         Ok(Box::new(Cursor::new(&self.0)))
//!     }
//! }
//! let input = Bytes(vec![
//!     0xd3, 0x00, 0x12, 0x3e, 0xa0, 0x07, 0x00, 0x00, 0x00, 0x00, 0x10, 0x0d,
//!     0x31, 0x2d, 0x00, 0x00, 0xfa, 0x01, 0x50, 0xad, 0x00, 0x8a, 0xb5, 0x42,
//! ]);
//! let time = Time::from_gps_week(2300, 0.0)?;
//! let mut options = ConvertOptions::default();
//! options.rtcm_time = Some(time);
//! let inputs: [&dyn ConvertInput; 1] = [&input];
//! let header = scan(&inputs, InputFormat::Rtcm3, &options)?;
//! let mut text = Vec::new();
//! let mut outputs = RinexOutputs::new();
//! outputs.observation = Some(&mut text);
//! let counts = write_rinex(&inputs, &header, &mut outputs)?;
//! assert_eq!(counts.observation, 1);
//! drop(outputs);
//! assert!(!text.is_empty());
//! let result = read_obs(Cursor::new(text))?;
//! assert_eq!(result.epochs.len(), 1);
//! let epoch = &result.epochs[0];
//! assert_eq!(epoch.time, time);
//! assert_eq!(epoch.satellites.len(), 1);
//! let satellite = &epoch.satellites[0];
//! assert_eq!(satellite.satellite, Satellite::new(System::Gps, 3)?);
//! assert_eq!(satellite.signals.len(), 1);
//! let signal = &satellite.signals[0];
//! assert_eq!(signal.code, Code::L1C);
//! assert_eq!(signal.pseudorange, Some(19_986_302.228));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! - KD-CI2: UBX inputs are read in given order. Natural EOF retains incomplete
//!   framing; both replays include required fragment bytes, also from inputs with no
//!   complete frame. Exact contiguous pieces retain original stream frames, subject
//!   to converter screens, per-file time seeding and other named differences.
//!   C `input_ubxf` does not resume a short header/body read at old offset
//!   (`src/rcv/ublox.c:1473-1489`); it can lose cut frame and later data. Explicit
//!   end-time stop drops unread bytes. Source comments keep scan's complete-frame
//!   file selection; fragment dependency alone adds no COMMENT line.
//!   Time-screened replay state, approximate position and navigation follow selected
//!   input history; they can differ from one whole-file run, as in aligned C inputs.

mod halfc;
mod input;
pub mod obstypes;
pub mod options;
mod sbas;
pub mod scan;
mod screen;
mod stations;

pub mod write;
