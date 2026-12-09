//! The stream server: one input, up to four outputs, logs and relay back.
//!
//! Port of the C stream server `strsvrinit`, `strsvrstart`, `strsvrthread`,
//! `strsvrstop` and `strsvrstat` (`src/streamsvr.c` lines 569, 642, 489, 736 and 764).
//! The server reads the input, writes every block to each output and to the log of
//! the input, reads back from each connected output into the log of that output, and
//! writes the read back bytes to the input for the output named by `relay_back`.
//! Conversion, periodic and start or stop commands, and the NMEA request of C are not
//! ported.
//!
//! # Known differences from C
//!
//! - KD-SV1: the output path check compares typed paths. C compares the path texts
//!   without the scheme, cut at the first `::` (`strsvrstart`, `src/streamsvr.c` lines
//!   676-678). So `serial://x` and `file://x` clash in C and not here, and two serial
//!   texts that give the same port and settings (one with the default rate, one with
//!   the rate written) clash here and not in C.
//! - KD-SV2: a log for a file stream or for standard input or output, a log path
//!   that is not a file, and a log that cannot open are start errors. C opens no log
//!   for a file stream (`src/streamsvr.c` line 699), opens any log text as a file
//!   name and does not check that open (line 700).
//! - KD-SV3: each stream and each log has its own thread, and an output or a log gets
//!   its blocks through a queue of 64 blocks. A stream that waits in `write` stops no
//!   other stream: while its queue is full, a new block is dropped for that stream
//!   only and its length is added to `dropped`. C reads and writes all streams in one
//!   thread (`src/streamsvr.c` lines 503-554), so a write that waits stops the input
//!   and every output.
//! - KD-SV4: `stop` waits until each thread has ended its current call. The stream
//!   sets the time limit of a call: a TCP server `write` waits up to the timeout for
//!   each client that took a part of the block (KD-TC4 of [`crate::tcp`]), so up to
//!   32 times the timeout. C waits for its one thread with no limit (`strsvrstop`,
//!   `src/streamsvr.c` line 751); on Windows it waits at most 10 s and goes on (line
//!   748).
//! - KD-SV5: byte counts and rates are `u64` and do not wrap. C keeps them in
//!   `uint32_t` (`src/rtklib.h` lines 1283-1284) and gives them as `int` (`strsum`,
//!   `src/stream.c` lines 3088-3096).

use std::time::Duration;

use crate::path::StreamPath;
use crate::stream::StreamOptions;

/// Server cycle, 10 ms (`opts[4]`, `app/consapp/str2str/str2str.c` line 295).
const DEFAULT_CYCLE: Duration = Duration::from_millis(10);

/// One stream of the server: its path and the path of its log.
///
/// Build it with [`StreamSpec::new`] and set `log` by assignment.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct StreamSpec {
    /// The path of the stream.
    pub path: StreamPath,
    /// The log of the stream, a file path. For the input the log gets the input
    /// bytes; for an output it gets the bytes that are read back from that output.
    pub log: Option<StreamPath>,
}

impl StreamSpec {
    /// A stream with no log.
    #[must_use]
    pub fn new(path: StreamPath) -> StreamSpec {
        StreamSpec { path, log: None }
    }
}

/// The configuration of a [`StreamServer`].
///
/// Build it with [`ServerConfig::new`] and set the other fields by assignment.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ServerConfig {
    /// The input stream.
    pub input: StreamSpec,
    /// The output streams, 1 to 4.
    pub outputs: Vec<StreamSpec>,
    /// The options of the streams. The server uses [`StreamOptions::checked`] of them.
    pub options: StreamOptions,
    /// The output (counted from 1, as option `-b` of `str2str`) whose read back bytes
    /// are written to the input.
    pub relay_back: Option<usize>,
    /// The server cycle: the wait of the input worker when there is no data.
    pub cycle: Duration,
}

impl ServerConfig {
    /// A configuration with the default options, no relay back and the cycle of
    /// `str2str`, 10 ms (C `strsvrinit` sets zero; `str2str` gives the values,
    /// `app/consapp/str2str/str2str.c` line 295).
    #[must_use]
    pub fn new(input: StreamSpec, outputs: Vec<StreamSpec>) -> ServerConfig {
        ServerConfig {
            input,
            outputs,
            options: StreamOptions::default(),
            relay_back: None,
            cycle: DEFAULT_CYCLE,
        }
    }
}
