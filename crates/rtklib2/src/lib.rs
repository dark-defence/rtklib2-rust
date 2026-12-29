//! This crate provides GNSS positioning, data formats and byte streams in Rust.
//! It is based on RTKLIB.
//!
//! Add `rtklib2` to use the library through one dependency. It re-exports all public
//! modules of `rtklib2-core` and `rtklib2-formats`, plus the whole `rtklib2-stream`
//! crate as [`stream`].
//!
//! # Differences from RTKLIB-EX
//!
//! In this crate "C" and "RTKLIB-EX" mean RTKLIB-EX 2.5.1 (commit 62d4677), the C
//! library that this library ports. A label such as `KD-RK12` (module documentation of
//! [`rtk`]) marks a known difference. The pages [differences](
//! https://github.com/dark-defence/rtklib2-rust/blob/main/guide/differences.md) and
//! [fixed C defects](
//! https://github.com/dark-defence/rtklib2-rust/blob/main/guide/fixed-c-defects.md)
//! list each label with its place in the C source.
//!
//! # Start here
//!
//! [`rinex::read_obs`] shows in-memory input. [`rtk`] demonstrates successful Single
//! and Float solves from public constructors. [`ubx`] and [`rtcm3`] decode typed events.
//! [`convert`] scans and writes repeatable input. [`stream::server`] demonstrates byte
//! flow, drain and stop. The file-based examples below need caller-supplied files.
//! This facade requires `std`. For `no_std` with `alloc`, use `rtklib2-core` directly
//! with `--no-default-features --features libm`.
//!
//! Use this crate's root item list to browse every re-export. Rustdoc's generated
//! All Items link inside [`stream`] may lack a nested page. Use the root list.
//! For complete local links, build core, formats, stream, then facade documentation.
//!
//! Inlined examples use their defining crate's imports. With only `rtklib2` as a
//! dependency, replace `rtklib2_core::` and `rtklib2_formats::` module prefixes with
//! `rtklib2::`. Replace `rtklib2_stream::` with `rtklib2::stream::`. Use [`CoreError`]
//! for `rtklib2_core::Error`, [`FormatsError`] for `rtklib2_formats::Error`, and
//! [`StreamError`] or [`stream::Error`] for `rtklib2_stream::Error`. Other names and
//! calls stay the same. `use rtklib2::CoreError as Error;` keeps an existing local
//! `Error` name. The same alias pattern applies to [`FormatsError`] and [`StreamError`].
//!
//! ```
//! use rtklib2::rinex::read_obs;
//! use rtklib2::sat::{Satellite, System};
//! use rtklib2::signal::Code;
//! use rtklib2::time::Time;
//!
//! let header = |text: &str, label: &str| format!("{text:<60}{label}\n");
//! let text = [
//!     header("     2.10           OBSERVATION DATA    G (GPS)", "RINEX VERSION / TYPE"),
//!     header("     1    C1", "# / TYPES OF OBSERV"),
//!     header("", "END OF HEADER"),
//!     " 05  4  2  0  0  0.0000000  0  1G 3\n".to_owned(),
//!     "  24767686.375  \n".to_owned(),
//! ].concat();
//! let observations = read_obs(text.as_bytes())?;
//! assert_eq!(observations.epochs.len(), 1);
//! let epoch = &observations.epochs[0];
//! assert_eq!(epoch.time, Time::from_gps_week(1316, 518_400.0)?);
//! assert_eq!(epoch.satellites.len(), 1);
//! let satellite = &epoch.satellites[0];
//! assert_eq!(satellite.satellite, Satellite::new(System::Gps, 3)?);
//! assert_eq!(satellite.signals[0].code, Code::L1C);
//! assert_eq!(satellite.signals[0].pseudorange, Some(24_767_686.375));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # What it can do now
//!
//! - Read RINEX 2 and RINEX 3 observation and navigation files
//!   ([`rinex::read_obs_file`], [`rinex::read_nav_file`]).
//! - Read an option file (`.conf`) of RTKLIB, change its values and write it again
//!   ([`options::read_options_file`], [`options::OptionSet`]). The set gives the
//!   options of the positioning engines and of the writer of solution files, and the
//!   list of its values that the library cannot do
//!   ([`options::OptionSet::post_options`], [`options::OptionSet::pos_options`]).
//! - Compute a single point position of each epoch with the pseudoranges of GPS,
//!   GLONASS, Galileo, BeiDou and QZSS, with an optional RAIM check, and the receiver
//!   velocity from the Doppler measurements ([`spp::Spp`]).
//! - Compute a relative (RTK) position of each rover epoch against a base receiver
//!   from the carrier phases and the pseudoranges ([`rtk::Rtk`]): static, kinematic
//!   or static start, with GPS, GLONASS, Galileo, BeiDou and QZSS on 1 to 3
//!   frequencies. An integer ambiguity search (on by default, as in RTKLIB-EX;
//!   continuous, instantaneous or fix-and-hold) gives fixed solutions, with BeiDou
//!   satellites left float unless switched on. Options: the ionosphere (off,
//!   estimated, or the ionosphere-free combination), the troposphere (model,
//!   estimated, with gradients), the slip checks, a known baseline length and the
//!   time interpolation of the base.
//! - Compute a precise point position (PPP) with one receiver from the carrier phases
//!   and the pseudoranges ([`ppp::Ppp`]): kinematic, static or a given position, with
//!   the ionosphere-free combination or an estimated or the broadcast ionosphere,
//!   broadcast or precise orbits and clocks, antenna and wind-up corrections and tides.
//!   The programs do not have it.
//! - Run the single point or the relative engine over all epochs of a rover and a base
//!   that are in memory ([`post::process`]): a relative run forward, backward or
//!   combined, a single point run always forward.
//! - Write the positions as a `.pos` file in the format of RTKLIB: latitude and longitude
//!   in degrees or in degrees, minutes and seconds, XYZ, or a baseline, with GPST, UTC or
//!   JST times, with the velocity columns and a limit of the standard deviation
//!   ([`pos::PosWriter`], [`pos::PosOptions`]).
//! - Read a `.pos` solution file record by record ([`pos::PosReader`]).
//! - Write the solution status file (`.stat`) of an RTK or single point run
//!   ([`status::StatusWriter`]).
//! - Find the position of a station by its name in a station position file or a SINEX
//!   file ([`station::find_station`]).
//! - Read Earth rotation files (ERP, [`erp::read_erp`]) and ocean tide loading files (BLQ,
//!   [`blq::find_ocean_loading`]), and compute the matrix from inertial to Earth-fixed
//!   axes and the positions of the sun and the moon ([`earth`]).
//! - Compute the solid earth tide, ocean loading and pole tide of a station
//!   ([`tides::TideOptions`]). The RTK engine applies them when its options say so; the
//!   single point engine applies none.
//! - Write RINEX 2 and RINEX 3 observation and navigation text
//!   ([`rinex::write_obs_header`], [`rinex::write_obs_epoch`],
//!   [`rinex::write_nav_header`], [`rinex::write_ephemeris`],
//!   [`rinex::write_glonass_ephemeris`]).
//!
//! - Decode u-blox UBX bytes into observations and navigation data
//!   ([`ubx::decoder::UbxDecoder`], [`raw::RawDecoder`]). Decode satellite navigation
//!   messages with [`navmsg`].
//! - Read and write RTCM 3 frames and messages
//!   ([`rtcm3::Rtcm3Decoder`], [`rtcm3::Rtcm3Encoder`]).
//! - Read state space corrections of RTCM 3 ([`rtcm3::SsrMessage`]) and keep them in a
//!   store ([`corrections::Corrections`]). The engines take the corrections of orbit and
//!   clock of a store in the navigation data
//!   ([`ephemeris::EphemerisSource::CorrectedAntenna`]).
//! - Write NMEA sentences RMC, GGA, GST, GSA and GSV ([`nmea`]), replace path keywords
//!   ([`keywords::replace_keywords`]) and read or write time-tag bytes ([`timetag`]).
//! - Build and parse NTRIP 1.0 protocol messages without I/O ([`ntrip`]). Use
//!   [`stream::ntrip`] for NTRIP connections.
//! - Convert raw receiver data to RINEX. Scan inputs for header values, then write
//!   records ([`convert::scan::scan`], [`convert::write::write_rinex`]).
//! - Read and write byte streams through [`stream::stream::ByteStream`]. Choose
//!   [`stream::serial`], [`stream::tcp`], [`stream::udp`], [`stream::file`] or
//!   [`stream::stdio`]. Parse stream paths with [`stream::path::parse_stream`].
//! - Run a stream server with raw relay or RTCM 3 conversion per output
//!   ([`stream::server::StreamServer`]). Send receiver commands with
//!   [`stream::command`] and share stream time with [`stream::clock::Clock`].
//! - Feed u-blox bytes into a live SPP session ([`stream::session::UbxSppSession`]).
//!   It uses bounded [`ephemeris::LiveNavigation`] and stops with a typed
//!   [`ephemeris::LiveNavigationError`] when the full answer cannot be kept. Read
//!   [`stream::session::UbxSppSession::stopped`] and start a fresh session to resume.
//! - Feed rover and base data into a live RTK session
//!   ([`stream::rtk_session::RtkSession`]): u-blox bytes of the rover and RTCM 3 bytes of
//!   the base give one result of the RTK engine for each rover epoch.
//!
//! The tests compare solutions epoch by epoch with the stored output of the C program
//! RTKLIB-EX. The single point tests use GPS data and one hour of station STR1 with
//! five systems. The RTK tests use the same GPS data with a base receiver and STR1
//! with the base station STR2. Each test names the values that it holds within a
//! tolerance and the values that it only prints. The stored C output was made on
//! macOS on ARM64. Where the covariance form of the RTK filter changes the output
//! (known difference KD-RK18 of [`rtk`]), the expected text is that of RTKLIB-EX with
//! this one function changed, and for the run with GLONASS auto calibration also with
//! one line, the channel step (KD-RK20). NavIC follows the rules of the C program,
//! but no stored data set checks it. The module [`rtk`] names the known differences
//! of the RTK engine from C. The RTK engine has no moving base. It applies the
//! antenna of a receiver when the options have one (module [`antex`]). For GLONASS
//! receivers of different types it estimates one bias between the channels for each
//! of the first two frequencies (auto calibration), or learns a channel bias of each
//! GLONASS and SBAS satellite at a hold of fixed integers (GLONASS mode
//! fix-and-hold). Seventeen stored runs with the integer search, one of them of a
//! moving receiver, are compared too: on macOS ARM64 in release all their 2086
//! solution lines must equal the C text, and on every target each search of thirteen
//! runs has the satellite pairs, integers and verdict of the C trace. Results can
//! differ in the last bits between targets and, on macOS and iOS, between a debug
//! and a release build. With default `std` math on macOS ARM64, release tests
//! require every solution line of all stored RTK float runs with broadcast ephemeris
//! but two to equal the whole stored C `.pos` text. This check excludes the headers. Two runs use
//! separate checks. In `multi_dop`, the changed choice of reference satellite can
//! alter deviation digits. In `gps_iflc`, the changed ionosphere-free variance and
//! bias units move positions and deviations. The position check for this run allows
//! 0.15 m per axis from C. Its deviations are only printed as information. See
//! [`rtk`] for the known differences and
//! `crates/rtklib2-formats/tests/rtk_reference.rs` for current checks and bounds.
//! These tests check how closely the port agrees with C. They do not measure position
//! accuracy. Matching-line counts in debug and on other targets are printed as
//! information. No whole-line assertion applies there. See the feature `std` of
//! `rtklib2-core` and the README for measured counts and dated platform comparisons.
//!
//! # Errors
//!
//! The RINEX readers can return an error where C skips a line or reads a field as 0.0
//! (known difference K7 of `rtklib2_formats::rinex`). Use `?` to pass it on.
//! [`CoreError`] is the error of the engines. [`FormatsError`] covers formats and
//! data conversion. [`StreamError`] covers stream paths, I/O and the server. It is
//! the same type as [`stream::Error`]. An epoch with no solution gives an `Err` from
//! [`spp::Spp::solve`] or [`rtk::Rtk::solve`]. Skip that epoch when writing the
//! `.pos` file and continue with the next epoch, as C does.
//!
//! # Example
//!
//! Read the two files, solve every epoch and write a `.pos` file:
//!
//! ```no_run
//! use rtklib2::pos::{PosHeader, PosWriter};
//! use rtklib2::rinex::{read_nav_file, read_obs_file};
//! use rtklib2::spp::{Spp, SppOptions};
//! use std::io::{BufWriter, Write};
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let obs = read_obs_file("rover.05o")?;
//!     let nav = read_nav_file("brdc.05n")?;
//!     let (Some(first), Some(last)) = (obs.epochs.first(), obs.epochs.last()) else {
//!         return Ok(()); // no epoch, nothing to write
//!     };
//!
//!     let header = PosHeader {
//!         program: "my program".to_string(),
//!         inputs: vec!["rover.05o".to_string(), "brdc.05n".to_string()],
//!         first_epoch: first.time,
//!         last_epoch: last.time,
//!     };
//!     let file = BufWriter::new(std::fs::File::create("solution.pos")?);
//!     let mut writer = PosWriter::new(file, &header)?;
//!
//!     // One solver for the whole run: it keeps the last position as the start of the
//!     // next epoch.
//!     let mut spp = Spp::new(SppOptions::default());
//!     for epoch in &obs.epochs {
//!         match spp.solve(epoch, &nav) {
//!             Ok(solution) => writer.write(&solution)?,
//!             Err(_) => {} // this epoch has no solution
//!         }
//!     }
//!     // Flush the buffer and return the error: a drop of the `BufWriter` would lose it.
//!     writer.into_inner().flush()?;
//!     Ok(())
//! }
//! ```
//!
//! # RTK example
//!
//! Solve each rover epoch against the base epoch of the same time, with the default
//! options: the integers are searched and held.
//!
//! ```no_run
//! use rtklib2::coord::EcefPosition;
//! use rtklib2::rinex::{read_nav_file, read_obs_file};
//! use rtklib2::rtk::{Rtk, RtkOptions};
//! use rtklib2::spp::SolutionStatus;
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let rover = read_obs_file("rover.05o")?;
//!     let base = read_obs_file("base.05o")?;
//!     let nav = read_nav_file("brdc.05n")?;
//!     // The ECEF position of the base antenna (m).
//!     let base_position = EcefPosition::from_raw([-3_978_242.4348, 3_382_841.1715, 3_649_902.7667]);
//!
//!     // One engine for the whole run: it keeps its states from epoch to epoch.
//!     // A fixed epoch is `Fix`, not `Float`: take both. To keep every solution float, set
//!     // `options.ambiguity.mode` to `AmbiguityMode::Off`.
//!     let mut rtk = Rtk::new(RtkOptions::default())?;
//!     for epoch in &rover.epochs {
//!         // The caller pairs the epochs: here the base epoch of the same time.
//!         // With these options C takes the closest base epoch (see `Rtk::solve`).
//!         let paired = base.epochs.iter().find(|b| b.time == epoch.time);
//!         let Some(base_epoch) = paired else {
//!             continue; // no base epoch at this time
//!         };
//!         let Ok(solution) = rtk.solve(epoch, base_epoch, &base_position, &nav) else {
//!             continue;
//!         };
//!         match solution.status {
//!             // fixed integers; the ratio test is no proof that they are right
//!             SolutionStatus::Fix => {
//!                 println!("fix {:?} {:?}", solution.ratio, solution.position);
//!             }
//!             status => println!("{status:?} {:?}", solution.position),
//!         }
//!     }
//!     Ok(())
//! }
//! ```

#![doc(html_root_url = "https://docs.rs/rtklib2/0.3.0")]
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

pub use rtklib2_core::Error as CoreError;
pub use rtklib2_core::{
    antenna, atmos, attitude, consts, coord, corrections, earth, ephemeris, geoid, geometry,
    lambda, obs, post, ppp, precise, rtk, sat, signal, spp, tides, time,
};
pub use rtklib2_formats::Error as FormatsError;
pub use rtklib2_formats::{
    antex, blq, convert, erp, keywords, navmsg, nmea, ntrip, options, pos, raw, rinex, rtcm3, sp3,
    station, status, timetag, ubx,
};
#[doc(inline)]
pub use rtklib2_stream as stream;
#[doc(no_inline)]
pub use rtklib2_stream::Error as StreamError;

#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct ReadmeExamples;
