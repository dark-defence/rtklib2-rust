//! File formats of the Rust rewrite of RTKLIB.
//!
//! This crate reads and writes GNSS data files. It has the RINEX 2 and RINEX 3 observation
//! reader ([`rinex::read_obs`]), the RINEX 2 and RINEX 3 navigation reader
//! ([`rinex::read_nav`]) and the writer of the `.pos` solution file ([`pos::PosWriter`]).
//! The module [`pos`] also reads that file record by record ([`pos::PosReader`]).
//! The module [`antex`] reads antenna calibration files (ANTEX and NGS).
//! The module [`ubx`] has the frame codec of the u-blox UBX protocol.
//! The module [`navmsg`] decodes the navigation messages of the satellites (GPS and QZSS
//! LNAV, GLONASS, Galileo I/NAV, BeiDou D1/D2 and SBAS); all receiver formats share it.
//! The module [`nmea`] writes the NMEA sentences GGA, RMC, GST, GSA and GSV.
//! The module [`rtcm3`] reads RTCM 3 frames and decodes the messages that its doc lists.
//! The module [`timetag`] reads and writes the time-tag file (`.tag`) of RTKLIB as bytes.
//! The module [`keywords`] replaces date, time and station keywords in file paths.
//! The module [`ntrip`] builds and judges the NTRIP 1.0 texts and base64, with no I/O.
//! The module [`options`] reads and writes the option files (`.conf`) of RTKLIB.
//! The module [`status`] writes the status file (`.stat`) of RTK and single point runs.
//! The module [`station`] finds the position of a station in a station list or SINEX file.
//! The module [`erp`] reads Earth rotation files (ERP), the module [`blq`] ocean tide
//! loading files (BLQ). The module [`sp3`] reads precise orbit files (SP3).
//! Module [`rinex`] also writes RINEX 2 and RINEX 3 observation and navigation text
//! ([`rinex::write_obs_header`], [`rinex::write_obs_epoch`], [`rinex::write_nav_header`],
//! [`rinex::write_ephemeris`], [`rinex::write_glonass_ephemeris`],
//! [`rinex::write_sbas_ephemeris`]); no file, no clock. Module [`rtcm3`] also writes the
//! frames of RTCM 3 ([`rtcm3::Rtcm3Frame::to_bytes`]) and encodes the station and
//! ephemeris messages, legacy observations 1001 to 1004 and 1009 to 1012, and MSM1
//! to MSM7 of GPS, GLONASS, Galileo, QZSS and BeiDou ([`rtcm3::Rtcm3Encoder`]).
//! [`rtcm3::Rtcm3Converter`] converts UBX or RTCM 3 byte blocks to ordered RTCM frames
//! with caller-supplied GPST and ticks, without I/O.
//!
//! # Differences from RTKLIB-EX
//!
//! In this crate "C" and "RTKLIB-EX" mean RTKLIB-EX 2.5.1 (commit 62d4677), the C
//! library that this crate ports. A label such as `KD-N5` (module documentation of
//! [`ntrip`]) marks a known difference. The pages [differences](
//! https://github.com/dark-defence/rtklib2-rust/blob/main/guide/differences.md) and
//! [fixed C defects](
//! https://github.com/dark-defence/rtklib2-rust/blob/main/guide/fixed-c-defects.md)
//! list each label with its place in the C source.
//!
//! # Start here
//!
//! Read in-memory RINEX with [`rinex::read_obs`] and [`rinex::read_nav`]. Decode bytes
//! with [`ubx`] or [`rtcm3`]. [`convert`] demonstrates a repeatable two-pass conversion
//! to RINEX and reads the result back. [`pos`] writes and reads solution files.
//! Modules above form the public map. Each lists accepted formats, units and errors.
//! This crate requires `std`. Byte codecs take slices. File helpers do I/O.
//! For local cross-crate navigation, build core docs before this crate's docs.
//!
#![doc(html_root_url = "https://docs.rs/rtklib2-formats/0.3.0")]
#![forbid(unsafe_code)]
#![warn(missing_docs)]
// Library code outside tests does not call unwrap, expect, panic! or a print macro:
// callers give it bytes from outside.
#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr
    )
)]

// For the modules that use only core and alloc.
extern crate alloc;

/// Tolerance of a time difference (s). RTKLIB-EX value of its default build (not the
/// build for 100 Hz observations).
pub(crate) const DTTOL: f64 = 0.025;

mod angle;
mod error;

pub mod antex;

pub mod pos;

pub mod rtcm3;

pub mod rinex;

pub mod ubx;

pub mod navmsg;

pub mod nmea;

pub mod timetag;

pub mod keywords;

pub mod ntrip;

pub mod options;

pub mod raw;

pub mod convert;

pub mod status;

pub mod station;

pub mod erp;

pub mod blq;

pub mod sp3;

mod time_system;

pub use error::Error;
