//! Serial ports and other streams of the Rust rewrite of RTKLIB.
//!
//! This crate has the serial port ([`serial::SerialPort`]). The settings are typed
//! values. The stream texts of the C program `str2str` (`serial://port:brate:...`,
//! `tcpcli://...`, `ntrip://...`, files and the format after `#`) are parsed into
//! typed values by [`path::parse_stream`].
//!
//! Every stream kind has one interface, [`stream::ByteStream`]: read bytes, write
//! bytes, state. [`stream::open_stream`] opens a parsed path as a file, standard input
//! or output, a serial port, a TCP server/client, an NTRIP client/source/caster or UDP.
//! [`ntrip`] has NTRIP 1.0 GET clients, SOURCE upload and GET caster streams. [`tcp`] has
//! TCP server and client streams. [`udp`] has IPv4 datagram input and output.
//! [`server`] has stream server: one input, up to four outputs, logs and relay back.
//! [`command`] parses and sends receiver command files at start, stop and periodic
//! phases. Server sends fixed-position GGA requests to its input and converts UBX
//! or RTCM 3 to RTCM 3 per output, with raw relay routes alongside.
//!
//! [`rinex_files`] writes the RINEX files and the SBAS message log of a conversion.
//!
//! [`clock`] has the clock of the streams: the time in UTC with an offset, and a
//! tick in milliseconds.
//!
//! [`patterns`] lists the files of a name with `*`.
//!
//! [`product_files`] reads the files that an option names with a path, such as the Earth
//! orientation files of the tides.
//!
//! [`post_files`] runs a post-processing run over files: from the names of RINEX files
//! to a `.pos` file and a status file.
//!
//! It also has the live session of a u-blox byte stream
//! ([`session::UbxSppSession`]): it cuts the frames, decodes them and gives the result of
//! the SPP engine for each observation epoch. Its navigation history is bounded. Missing
//! history or full storage gives a typed terminal event; start a new session to resume.
//! Ordinary solve errors stay separate. It does no input or output itself.
//!
//! The live RTK session ([`rtk_session::RtkSession`]) takes a u-blox rover and an RTCM 3
//! base in the same way and gives the result of the RTK engine for each rover epoch.
//!
//! # Differences from RTKLIB-EX
//!
//! In this crate "C" and "RTKLIB-EX" mean RTKLIB-EX 2.5.1 (commit 62d4677), the C
//! library that this crate ports. A label such as `KD-S1` (module documentation of
//! [`stream`]) marks a known difference. The pages [differences](
//! https://github.com/dark-defence/rtklib2-rust/blob/main/guide/differences.md) and
//! [fixed C defects](
//! https://github.com/dark-defence/rtklib2-rust/blob/main/guide/fixed-c-defects.md)
//! list each label with its place in the C source.

//! # Start here
//!
//! [`server`] demonstrates in-memory relay, drain and stop. For external I/O, parse
//! [`path`] values and call [`stream::open_stream`]. [`stdio`] also accepts readers and
//! writers supplied by the caller. [`session`] accepts bytes without opening a device,
//! and [`rtk_session`] does the same for a rover and a base. This crate requires `std`.
//! [`serial`] documents OS-specific port limits. Protocol support does not imply hardware
//! validation. No TLS transport is supplied. For local cross-crate navigation, build core
//! and formats docs before this crate.
//!
#![doc(html_root_url = "https://docs.rs/rtklib2-stream/0.3.0")]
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

mod error;
mod file_replay;
mod file_write;
mod read_result;

mod rover_input;

pub mod rtk_session;

pub mod serial;
pub mod session;

pub mod path;

pub mod file;
pub mod stdio;
pub mod stream;

pub mod ntrip;

pub mod tcp;

pub mod server;

pub mod clock;

pub mod udp;

pub mod command;

pub mod patterns;
pub mod post_files;
pub mod product_files;
pub mod rinex_files;

pub use error::Error;
