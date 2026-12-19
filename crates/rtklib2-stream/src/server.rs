//! The stream server: one input, up to four outputs, logs and relay back.
//!
//! Port of the C stream server `strsvrinit`, `strsvrstart`, `strsvrthread`,
//! `strsvrstop` and `strsvrstat` (`src/streamsvr.c` lines 569, 642, 489, 736 and 764).
//! Server routes each positive input block to raw outputs or per-output converters,
//! then queues complete generated frames. Input log keeps raw bytes. Bytes read back
//! from outputs go unchanged to their logs and, for `relay_back`, to the input.
//! Receiver command files use [`crate::command`]. [`NmeaRequest`] sends fixed-position
//! GGA to the input after periodic commands. Per-output [`ServerConfig::conversions`]
//! re-encode UBX or RTCM 3 to RTCM 3, before queue admission. Reverse bytes, logs and
//! control bytes bypass conversion. Positive input reads alone run converter cycles.
//! Requests use one captured phase tick, with the C initial bias of 1000 ms, and
//! current UTC at send time. Blocked input or commands can postpone a request.
//! Replay can move UTC through the shared clock without moving its tick.
//! GGA UTC before 1970 uses floor division (K4 of
//! `rtklib2_core::time::Time::to_calendar`).
//!
//! # Known differences from C
//!
//! - KD-SV1: the start checks the paths before it opens any stream, and two file paths
//!   clash when they name one file, whatever their text. C checks and opens stream by
//!   stream (`strsvrstart`, `src/streamsvr.c` lines 675-696): it refuses only an
//!   output whose path text, without the scheme and cut at the first `::`, is the
//!   input text (lines 676-678), and it opens the logs with no check (lines 697-700).
//!   So C empties the input file when an output or the log of an output names it by
//!   another text (`./a`, a relative path, a link), lets two outputs or logs write one
//!   file, and has emptied the earlier outputs when a later output fails its check.
//!   The port refuses each of these before any open: [`Error::OutputPath`] for an
//!   output that names the input, [`Error::SameFile`] for two other streams or logs.
//!   A file path is compared by the name of its open: its time keywords take the
//!   time of the start, and in the outputs and logs of an input with `::T` the
//!   start time in the header of the time tag file of that input (C sets its time
//!   to it at the input open: `src/stream.c` lines 613, 653 and 733). The file
//!   `<name>.tag` is compared too: of an input with `::T`, which reads it, and of
//!   an output or log, which makes it with `::T` and removes it without (lines
//!   628-674). A removal clashes only with the files opened before it: a later
//!   stream or log that names the removed file makes it again, as in C.
//!   The port refuses such a clash on every system. Where the system lets a
//!   program remove a file that is open (POSIX systems such as Linux and
//!   macOS), C removes the file of the earlier stream or log at the open of the
//!   later one (line 672) while the earlier stream still writes or reads it,
//!   and the file is gone after the run. A removed `.tag` that is a link to a
//!   file of the run is refused too, although C removes only the link.
//!   The names of later swaps (`::S`) are not checked, as in C (`swapfile`,
//!   `src/stream.c` lines 752-775). When the new name of a swap is another file
//!   of the run, also the input, the swap empties that file and writes to it;
//!   the same holds for `<new name>.tag` with `::T`, and without `::T` the swap
//!   removes that file. The names of one start take one time: the clock read
//!   once before the check, or for the outputs and logs of an input with `::T`
//!   the start time in the time tag file of that input. C reads its clock at
//!   each open (line 733), so when a new second, minute or hour of a time
//!   keyword comes in the milliseconds between two opens, C names the later
//!   file by the new one. The check needs every name before the first open.
//!   The text compare of C stays, on typed paths: `serial://x` and `file://x` clash in
//!   C and not here, and two serial texts that give the same port and settings (one
//!   with the default rate, one with the rate written) clash here and not in C. Limits
//!   of the file compare: a path that names no regular file (a folder, a device such
//!   as `/dev/null`, a pipe), or that the system cannot look up, is left out, and its
//!   open decides. An existing file is known on Unix by its device and inode number,
//!   so every link is found; on other systems by its canonical path
//!   (`std::fs::canonicalize`), so symbolic links and letter case are found, and hard
//!   links and a file whose canonical path the system cannot give are not. One file
//!   that two file systems show (for example a network share of a local folder) is not
//!   found. A file that does not exist yet is known by the nearest folder above it
//!   that exists and the names below that folder, with `.` and `..` applied, and a
//!   symbolic link whose target does not exist yet by its target text: the open
//!   follows that link once an earlier open has made a folder on the way. Two names
//!   of one new file that differ only in letter case or Unicode form on a file system
//!   that ignores these are not found, and both streams write the one new file, or
//!   the later one removes it. A file that another program makes, moves or links
//!   between the check and the open is not seen.
//! - KD-SV2: a log for a file stream or for standard input or output, a log path
//!   that is not a file, and a log that cannot open are start errors. C opens no log
//!   for a file stream (`src/streamsvr.c` line 699), opens any log text as a file
//!   name and does not check that open (line 700).
//! - KD-SV3: each stream and each log has its own thread, and an output or a log gets
//!   its blocks through a queue of 64 blocks. When the input is a file or standard
//!   input (C opens both as a file, `src/stream.c` lines 608-610), the input thread
//!   waits while the queue of an output is full, so no input block is dropped for a
//!   full queue, as in C. For another input the thread does not wait: while the queue
//!   of an output or a log is full, a new block is dropped for that stream only and
//!   its length is added to `dropped`, so a stream that waits in `write` stops no
//!   other output and not the reads of the input. Bytes read back from an output go
//!   to its log and to the relay back through such a queue too: whatever the input, a
//!   full queue drops them and adds their length to `dropped` of that log or of the
//!   input. The input thread writes the relay back bytes itself, so a relay back write
//!   that waits delays the reads of the input, as in C. C reads and writes all streams
//!   in one thread (`src/streamsvr.c` lines 503-554), so a write that waits stops the
//!   input and every output, whatever the input.
//!   Command batches share the bounded output FIFO and complete before the input
//!   phase advances. A slow command output can therefore hold the input, as in C;
//!   ordinary data writes keep the isolation above. One input phase counter owns
//!   periodic scheduling, starting at zero (`src/streamsvr.c` lines 503 and 542).
//!   Queue-full protection does not prevent UDP send expiry: after dequeue, an
//!   entire packet may expire and count once in `dropped`, also with file input
//!   (KD-UDP3 of [`crate::udp`]). No block is requeued after its write.
//! - KD-SV4: at the stop, worker-owned stop commands run first. The input may take
//!   ordinary live-input reads during output-command completion and one poll after its
//!   own stop commands. A live input that opts in to serial stop reads and completes
//!   a stop batch successfully with wire bytes takes its final reads after output stop
//!   batches. These reads end at the first no-data result or after one existing 10 ms
//!   poll budget, clipped to the original stop deadline. Positive reads do not renew
//!   the budget; a read already in flight may take one more short poll. File/stdin
//!   backpressure still prevents speculative reads. There is no ACK wait or guarantee.
//!   Control enqueue gets timeout T (10 s for disabled timeout); completion gets T
//!   plus WAIT/BRATE pauses. Periodic waits cancel on stop. Native calls keep their
//!   stream limits. Then reads end; each output and log thread, and the input thread
//!   for relay back, writes queued blocks for at most the write-out time: timeout of
//!   the options (10 s for `None` or 0), counted from the call of `stop` or drop. The
//!   time is checked before each block, so its end cuts no block: each block goes to
//!   `write` whole or not at all, and the part that `write` does not take is added to
//!   `dropped`, as at any other time. The blocks that still wait at the end of that
//!   time are not written, and their length is added to `dropped`. A call that runs at
//!   the stop or at the end of that time ends with the time limit of its stream, so
//!   the stop can take longer: a TCP server `write` waits up to the timeout for each
//!   client that took a part of the block (KD-TC4 of [`crate::tcp`]), so up to 32
//!   times the timeout; a TCP or NTRIP client may first look up the host name, with no
//!   time limit, and connect, up to the timeout (KD-TC2 of [`crate::tcp`]); a serial
//!   port writes while the device takes bytes and gives up after 3 s in which it takes
//!   none (KD-S2 of [`crate::stream`]), so one block at a low rate can take far longer
//!   than 3 s; a file and standard output have no limit. Outside command phase, a
//!   block read after stop is not written: raw routes add its length to `dropped`,
//!   conversion routes to `discarded_input_bytes`. No output is read back after stop.
//!   C writes each block to every output and to the log before reading the next one
//!   (`src/streamsvr.c` lines 507-519), so no block waits at its stop. C writes no
//!   input block that it reads after stop (line 507), but still reads back from each
//!   output and writes those bytes at once (lines 527-539 do not check the stop). C
//!   waits for its one thread with no limit (`strsvrstop`, line 751); on Windows it
//!   waits at most 10 s and goes on (line 748). An in-flight UDP write keeps its
//!   original packet deadline. A queued block started before write-out expiry may use
//!   its full packet budget and end after that expiry; a block already expired gets no
//!   UDP write (KD-UDP3 of [`crate::udp`]).
//! - KD-SV5: byte counts and rates are `u64` and do not wrap. C keeps them in
//!   `uint32_t` (`src/rtklib.h` lines 1283-1284) and gives them as `int` (`strsum`,
//!   `src/stream.c` lines 3088-3096).
//! - KD-SV6: a cycle under 1 ms is raised to 1 ms, so that no thread turns without a
//!   wait. C takes any cycle (`strsvrstart`, `src/streamsvr.c` line 658) and waits the
//!   rest of it with `sleepms` (line 553): on Windows 1 ms when the rest is under 5 ms
//!   (`src/rtkcmn.c` line 2072), on other systems not at all when the rest is 0 ms or
//!   less (line 2075).
//! - KD-SV7: the time of a block of a replay at an output. An input file with `::T`
//!   sets the clock to the time of the record that limits each read, except at the end
//!   tick 4294967295 (`src/stream.c` lines 866-872), and an output with `::S` swaps by
//!   the time of the clock at its write. C writes each block to the outputs right
//!   after the read, in one thread (`src/streamsvr.c` lines 507-517). Here each output
//!   writes in its own thread, a little later: when the input has read the next block
//!   by then and so moved the clock, a block close to a swap time can go to the next
//!   file, and its tag record gets a later tick. With a live input the clock is the
//!   system clock, and the same holds.
//! - KD-SV8: the start of the threads. Before the threads start, each output whose
//!   path is a file or UDP client gets a write of 0 bytes, as in C (`src/streamsvr.c`
//!   lines 703-708; `str2str` gives every stream a command text,
//!   `app/consapp/str2str/str2str.c` lines 284 and 307, so C makes this write for each
//!   stream). It is the first write of the file: the swap check of `::S` starts with
//!   it, and a time tag file gets its first record, at position 0. UDP sends one empty
//!   datagram, with zero byte and drop counts. It may wait its packet budget and
//!   expire without failure (KD-UDP3 of [`crate::udp`]). After the input and after
//!   each output the server waits 100 ms, as C (`src/streamsvr.c` line 706), and once
//!   more at the end: `str2str` gives the C server one stream more than its outputs, a
//!   stream of no kind (`str2str.c` line 416, `src/streamsvr.c` lines 585-587), and C
//!   waits for it too; without `-out` the one output of `str2str` is the standard
//!   output (`str2str.c` lines 375-378). First read follows these waits and startup
//!   writes. A sleep or UDP startup write can delay it, so a replay (`::T`) may take
//!   more records in that first read. C also writes 0 bytes to the input and outputs
//!   of the remaining kinds, where the write at most starts a connection; here they
//!   get only the wait when no start action is configured. A stream with start
//!   actions gets one empty write, the same wait, then those actions; logs get no
//!   command I/O. With 4 outputs the stream of no kind of C lies past the end of
//!   the arrays of `str2str` (`str2str.c` lines 290-296): undefined; here it is only
//!   the wait.
//! - KD-NR1: active GGA requests require finite ECEF and geodetic positions and
//!   whole millisecond cycles in the signed C range. The CLI requires an explicit
//!   position for a positive cycle. C accepts unchecked values (`str2str.c` lines
//!   332-353, `src/streamsvr.c` lines 660-662). Request and command bytes have
//!   separate control counts; request short/zero writes count loss without failure.
//!   Native control errors stay visible and the CLI exits 1 after clean shutdown.
//!   C ignores the result (`src/stream.c` lines 3196-3197). Geoid-free GGA height
//!   has KD-R37-1 of [`rtklib2_formats::nmea`].

use crate::command::{self, Command, CommandFile, CommandReport};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rtklib2_core::coord::ecef_to_geodetic;
use rtklib2_core::spp::SolutionStatus;
use rtklib2_core::time::Time;
use rtklib2_formats::nmea::{GgaFix, gga, gga_quality};
use rtklib2_formats::rtcm3::{ConverterStats, Rtcm3ConvertConfig, Rtcm3Converter};

use crate::Error;
use crate::clock::Clock;
use crate::file::{FileId, file_id, open_name, tag_name};
use crate::file_replay::read_tag_header;
use crate::path::{Direction, StreamPath};
use crate::stream::{ByteStream, POLL_TIME, StreamOptions, StreamState, open_stream_at};

/// Server cycle, 10 ms (`opts[4]`, `app/consapp/str2str/str2str.c` line 295).
pub(crate) const DEFAULT_CYCLE: Duration = Duration::from_millis(10);

/// The wait after each stream at the start of the threads (C `sleepms(100)`,
/// `src/streamsvr.c` line 706; KD-SV8).
pub(crate) const START_WAIT: Duration = Duration::from_millis(100);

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

/// Fixed-position GGA requests to the input (C `src/streamsvr.c` lines 545-552).
#[derive(Clone, Debug, PartialEq)]
pub struct NmeaRequest {
    /// Fixed ECEF position in metres. Active positions and their geodetic result
    /// must be finite. Explicit `[0.0; 3]` is allowed.
    pub position_ecef: [f64; 3],
    /// Zero disables requests; positive values below 1 s become 1 s. Larger values
    /// must be whole milliseconds, at most `i32::MAX` ms (known difference KD-NR1
    /// of [`crate::server`]).
    pub cycle: Duration,
}

impl NmeaRequest {
    fn checked(&self) -> Result<Option<(i32, [f64; 3])>, Error> {
        if self.cycle.is_zero() {
            return Ok(None);
        }
        let cycle = self.cycle.max(NMEA_MIN_CYCLE);
        if !cycle.subsec_nanos().is_multiple_of(NANOS_PER_MILLISECOND)
            || cycle.as_millis() > i32::MAX as u128
        {
            return Err(Error::InvalidNmeaRequest {
                field: "cycle",
                reason: "needs whole milliseconds up to i32::MAX",
            });
        }
        let position = ecef_to_geodetic(&self.position_ecef);
        if !self
            .position_ecef
            .iter()
            .chain(&position)
            .all(|v| v.is_finite())
        {
            return Err(Error::InvalidNmeaRequest {
                field: "position",
                reason: "ECEF and geodetic values must be finite",
            });
        }
        Ok(Some((cycle.as_millis() as i32, position)))
    }
}

/// Least positive request cycle (C `src/streamsvr.c` line 660).
const NMEA_MIN_CYCLE: Duration = Duration::from_millis(1000);

/// Fixed metadata and C tick state; only the input thread uses this value.
struct NmeaState {
    cycle_ms: i32,
    position: [f64; 3],
    last_tick: u32,
    clock: Clock,
}

impl NmeaState {
    fn new(request: &NmeaRequest, clock: Clock) -> Result<Option<Self>, Error> {
        Ok(request.checked()?.map(|(cycle_ms, position)| Self {
            cycle_ms,
            position,
            last_tick: 0,
            clock,
        }))
    }

    fn start(&mut self) {
        // C `tick_nmea=svr->tick-1000`, `src/streamsvr.c` line 501.
        self.last_tick = self
            .clock
            .tick()
            .wrapping_sub(NMEA_MIN_CYCLE.as_millis() as u32);
    }

    fn sentence(&mut self, phase_tick: u32) -> Option<String> {
        // C signed wrapping comparison and one attempt, lines 545 and 551.
        if (phase_tick.wrapping_sub(self.last_tick) as i32) < self.cycle_ms {
            return None;
        }
        self.last_tick = phase_tick;
        let [latitude, longitude, height] = self.position;
        Some(gga(&GgaFix::new(
            self.clock.now().to_calendar(),
            latitude.to_degrees(),
            longitude.to_degrees(),
            height,
            gga_quality(SolutionStatus::Single),
            NMEA_SATELLITES,
        )))
    }
}

/// C request satellite count (`src/streamsvr.c` line 547).
const NMEA_SATELLITES: usize = 10;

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
    /// Their timeout (10 s when `None` or 0) is also the write-out time of the stop
    /// (KD-SV4).
    pub options: StreamOptions,
    /// The output (counted from 1, as option `-b` of `str2str`) whose read back bytes
    /// are written to the input.
    pub relay_back: Option<usize>,
    /// The server cycle: the wait of the input thread when there is no data, and the
    /// longest wait of an output or a log thread for a block. A value under 1 ms is
    /// raised to 1 ms (KD-SV6), except periodic work requires positive whole ms.
    pub cycle: Duration,
    /// Receiver command plans, input first. Empty vector means no commands.
    /// A nonempty vector has one entry for each stream. Logs have no plan.
    pub commands: Vec<Option<CommandFile>>,
    /// Optional fixed-position GGA requests to the input. Disabled by default.
    pub nmea: Option<NmeaRequest>,
    /// Per-output RTCM conversion. Empty means raw relay for every output. Otherwise
    /// exactly one entry per output: `None` relays bytes, `Some` converts independently.
    /// Runtimes start fresh before streams open or startup actions run.
    ///
    /// ```
    /// use rtklib2_formats::convert::options::InputFormat;
    /// use rtklib2_formats::rtcm3::{Rtcm3ConvertConfig, StationInfo};
    /// use rtklib2_stream::path::StreamPath;
    /// use rtklib2_stream::server::{ServerConfig, StreamSpec};
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let stream = || StreamSpec::new(StreamPath::Stdio);
    /// let mut config = ServerConfig::new(stream(), vec![stream(), stream()]);
    /// config.conversions = vec![Some(Rtcm3ConvertConfig::new(
    ///     InputFormat::Ubx, "1004,1019", None, "", StationInfo::default())?), None];
    /// config.check()?;
    /// # Ok(())
    /// # }
    /// ```
    pub conversions: Vec<Option<Rtcm3ConvertConfig>>,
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
            commands: Vec::new(),
            nmea: None,
            conversions: Vec::new(),
        }
    }
}

/// Forward conversion counts for one output. Data writes and drops use generated
/// serialized sizes; command, reverse and log bytes stay separate.
#[non_exhaustive]
#[derive(Clone, Debug, Default)]
pub struct ConversionStatus {
    /// Accepted input, generated frames/bytes, damage and encoding failures.
    pub stats: ConverterStats,
    /// Unaccepted bytes: post-stop reads, failed-route blocks and same-block suffix
    /// after an encoding error. After joined stop, these plus `stats.input_bytes`
    /// equal input bytes read, except when a worker panics.
    pub discarded_input_bytes: u64,
    /// First conversion error, with output number and fixed encoder reason only.
    pub error: Option<String>,
}

/// The status of one stream or log of the server.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct StreamStatus {
    /// Native stream state (C `strstat`, `src/stream.c` line 3002), or `Error` after
    /// a latched conversion failure even while valid prefix drains.
    pub state: StreamState,
    /// Bytes read from the stream (C `inb`; KD-SV5).
    pub bytes_read: u64,
    /// Data bytes taken in `write` (KD-SV5). C `outb` also includes control bytes;
    /// compare its total with `bytes_written + command_bytes_written`.
    pub bytes_written: u64,
    /// Bits per second: of the read bytes for the input, of the written bytes for an
    /// output and a log (C `strsvrstat`, `src/streamsvr.c` lines 773-778; KD-SV5).
    pub rate_bps: u64,
    /// Data bytes this stream did not take. Converted outputs count serialized
    /// generated frames; unaccepted input stays in
    /// `conversion.discarded_input_bytes`. Raw outputs and logs count original
    /// blocks. Includes blocks dropped while its queue was full (KD-SV3), the part of
    /// a block that its `write` did not take (the whole block when `write` gave
    /// `Err`), each block after an `Err` or a panic of its thread, raw blocks read
    /// after stop, and blocks that still waited in its queue at the end of the
    /// write-out time of the stop (KD-SV4). For the input: the same for the bytes of
    /// the relay back. A TCP server takes a block when one client takes it (C
    /// `writetcpsvr` gives the largest count, `src/stream.c` lines 1385 and 1389).
    pub dropped: u64,
    /// Command-file and generated control bytes taken, separate from data counts
    /// and rates. Includes GGA requests.
    pub command_bytes_written: u64,
    /// Intended control bytes not taken, counted once per batch or GGA attempt.
    pub command_bytes_dropped: u64,
    /// First control error; never contains command or GGA payload.
    pub command_error: Option<String>,
    /// Forward conversion status, or `None` for raw outputs, input and logs.
    pub conversion: Option<ConversionStatus>,
    /// Last status text of the stream.
    pub message: Option<String>,
}

/// The status of the server: every stream and every log.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ServerStatus {
    /// The streams, the input first.
    pub streams: Vec<StreamStatus>,
    /// The logs, one entry for each stream in the same order; `None` for a stream
    /// with no log.
    pub logs: Vec<Option<StreamStatus>>,
}

impl ServerStatus {
    /// Native status texts use C `strsvrstat` numbering (`src/streamsvr.c` line 780):
    /// `(<i>) <message> `, input 0, skipping empty messages. Also includes control
    /// errors/loss, conversion input/generated/written/drop/damage totals and first
    /// safe encoding error. Conversion failures remain visible after drain.
    #[must_use]
    pub fn message_text(&self) -> String {
        let mut text = String::new();
        for (index, stream) in self.streams.iter().enumerate() {
            if let Some(message) = stream.message.as_deref().filter(|m| !m.is_empty()) {
                text.push_str(&format!("({index}) {message} "));
            }
            if let Some(error) = &stream.command_error {
                text.push_str(&format!("({index}) {error} "));
            }
            if let Some(conversion) = &stream.conversion {
                let stats = conversion.stats;
                text.push_str(&format!(
                    "({index}) conversion: input {} discarded {} generated {} bytes {} frames written {} dropped {} bad {} frames {} messages errors {} ",
                    stats.input_bytes, conversion.discarded_input_bytes, stats.generated_bytes,
                    stats.generated_frames, stream.bytes_written, stream.dropped,
                    stats.bad_frames, stats.bad_messages, stats.encoding_failures
                ));
                if let Some(error) = &conversion.error {
                    text.push_str(&format!("({index}) {error} "));
                }
            }
            if stream.command_bytes_dropped > 0 {
                text.push_str(&format!(
                    "({index}) control bytes dropped: {} ",
                    stream.command_bytes_dropped
                ));
            }
        }
        text
    }
}

/// A stream or a log of the server, or its time tag file, in [`Error::SameFile`].
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileRole {
    /// A stream: 0 is the input, 1 to 4 the outputs.
    Stream(usize),
    /// The log of a stream: 0 is the input, 1 to 4 the outputs.
    Log(usize),
    /// The time tag file `<name>.tag` of a stream: 0 is the input, 1 to 4 the outputs.
    StreamTag(usize),
    /// The time tag file `<name>.tag` of the log of a stream: 0 is the input, 1 to 4
    /// the outputs.
    LogTag(usize),
}

impl fmt::Display for FileRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            FileRole::Stream(0) => write!(f, "input"),
            FileRole::Stream(number) => write!(f, "output {number}"),
            FileRole::Log(0) => write!(f, "input log"),
            FileRole::Log(number) => write!(f, "output {number} log"),
            FileRole::StreamTag(0) => write!(f, "time tag file of input"),
            FileRole::StreamTag(number) => write!(f, "time tag file of output {number}"),
            FileRole::LogTag(0) => write!(f, "time tag file of input log"),
            FileRole::LogTag(number) => write!(f, "time tag file of output {number} log"),
        }
    }
}

/// Most outputs of the server (C `MAXSTR` 5 streams with the input,
/// `app/consapp/str2str/str2str.c` lines 39 and 319).
const MAX_OUTPUTS: usize = 4;

/// Nanoseconds per whole millisecond.
const NANOS_PER_MILLISECOND: u32 = 1_000_000;

impl ServerConfig {
    /// Checks the configuration without opening a stream: the number of outputs, the
    /// relay back and the logs (KD-SV2 of [`crate::server`]). [`StreamServer::start`]
    /// and [`StreamServer::start_streams`] run it first. The file check of
    /// [`StreamServer::start`] comes after it, before any open (KD-SV1).
    ///
    /// # Errors
    ///
    /// [`Error::OutputCount`], [`Error::RelayBack`], [`Error::LogNotAllowed`] or
    /// [`Error::LogPath`], [`Error::ConversionCount`], command errors or
    /// [`Error::InvalidNmeaRequest`].
    pub fn check(&self) -> Result<(), Error> {
        if let Some(request) = &self.nmea {
            request.checked()?;
        }
        if !(1..=MAX_OUTPUTS).contains(&self.outputs.len()) {
            return Err(Error::OutputCount(self.outputs.len()));
        }
        if !self.conversions.is_empty() && self.conversions.len() != self.outputs.len() {
            return Err(Error::ConversionCount {
                expected: self.outputs.len(),
                given: self.conversions.len(),
            });
        }
        let outputs = 1..=self.outputs.len();
        if let Some(number) = self.relay_back.filter(|number| !outputs.contains(number)) {
            return Err(Error::RelayBack(number));
        }
        let specs = || {
            std::iter::once(&self.input)
                .chain(&self.outputs)
                .enumerate()
        };
        for (index, spec) in specs() {
            let file_or_stdio = matches!(spec.path, StreamPath::File(_) | StreamPath::Stdio);
            if spec.log.is_some() && file_or_stdio {
                return Err(Error::LogNotAllowed(index));
            }
        }
        for (index, spec) in specs() {
            if spec
                .log
                .as_ref()
                .is_some_and(|log| !matches!(log, StreamPath::File(_)))
            {
                return Err(Error::LogPath(index));
            }
        }
        if !self.commands.is_empty() && self.commands.len() != self.outputs.len() + 1 {
            return Err(Error::CommandCount {
                expected: self.outputs.len() + 1,
                given: self.commands.len(),
            });
        }
        let mut periodic = false;
        let limit = self.options.clone().checked().wait_limit();
        for plan in self.commands.iter().flatten() {
            command::validate(&plan.start)?;
            command::validate(&plan.stop)?;
            let actions: Vec<_> = plan
                .periodic
                .iter()
                .map(|(action, _)| action.clone())
                .collect();
            command::validate(&actions)?;
            periodic |= !actions.is_empty();
            for actions in [&plan.start, &plan.stop, &actions] {
                if !actions.is_empty() {
                    command_deadline(Instant::now(), limit, actions)?;
                }
            }
            for (_, period) in &plan.periodic {
                if period.is_zero() || !period.subsec_nanos().is_multiple_of(NANOS_PER_MILLISECOND)
                {
                    return Err(Error::CommandConfig(
                        "period must be positive whole milliseconds",
                    ));
                }
            }
        }
        if periodic
            && (self.cycle.is_zero()
                || !self
                    .cycle
                    .subsec_nanos()
                    .is_multiple_of(NANOS_PER_MILLISECOND))
        {
            return Err(Error::CommandConfig(
                "periodic cycle must be positive whole milliseconds",
            ));
        }
        Ok(())
    }
}

/// True when `output` is the input path (C `strsvrstart`, `src/streamsvr.c` lines
/// 674-684; KD-SV1). Standard input has an empty text, which C does not compare. Two
/// files are compared by their `path` only (C cuts the text at the first `::`); other
/// kinds by the whole typed path.
fn output_is_input(input: &StreamPath, output: &StreamPath) -> bool {
    match (input, output) {
        (StreamPath::Stdio, _) => false,
        (StreamPath::File(input), StreamPath::File(output)) => input.path == output.path,
        _ => input == output,
    }
}

/// The keyword time of the outputs and logs: the start time in the header of the time
/// tag file of an input with `::T` (C `openfile_` sets its time to it, `src/stream.c`
/// line 653, and the open of the outputs takes it, line 733); else `input_time`. The
/// open of the input reads the header with the same function, `read_header`, so it
/// fails for each header that gives `input_time` here, before any output or log opens
/// (KD-S11 of [`stream`](crate::stream)). Reads only the header.
fn outputs_time(input: &StreamPath, input_time: Time) -> Time {
    let StreamPath::File(file) = input else {
        return input_time;
    };
    if !file.time_tag {
        return input_time;
    }
    read_tag_header(&tag_name(&open_name(&file.path, input_time)))
        .map_or(input_time, |header| header.start)
}

/// The file check of the start (KD-SV1): an output that is the input path by the typed
/// compare of C, then every pair of files that the opens read, make, empty or remove. A
/// file path gives the name of its open (`open_name` with the time of its role), then
/// its `<name>.tag`: read for an input with `::T`, made for an output or log with
/// `::T`, removed for one without. The entries go in the order of the opens (input,
/// outputs, input log, output logs); the first entry that names a file of an earlier
/// entry gives the error, and a removed `.tag` is not compared with the entries after
/// it. The check reads, opens, makes and changes no file; the start reads only the
/// header of the time tag file of an input with `::T` before it, for the time of the
/// other names.
fn check_files(config: &ServerConfig, input_time: Time, output_time: Time) -> Result<(), Error> {
    for (index, spec) in config.outputs.iter().enumerate() {
        if output_is_input(&config.input.path, &spec.path) {
            return Err(Error::OutputPath(index + 1));
        }
    }
    let specs = || std::iter::once(&config.input).chain(&config.outputs);
    let streams = specs()
        .enumerate()
        .map(|(index, spec)| (FileRole::Stream(index), &spec.path));
    let logs = specs()
        .enumerate()
        .filter_map(|(index, spec)| Some((FileRole::Log(index), spec.log.as_ref()?)));
    let mut seen: Vec<(FileRole, FileId)> = Vec::new();
    for (role, path) in streams.chain(logs) {
        let StreamPath::File(file) = path else {
            continue;
        };
        let time = if role == FileRole::Stream(0) {
            input_time
        } else {
            output_time
        };
        let name = open_name(&file.path, time);
        // The time tag file: an input reads it only with `::T`; an output or log makes
        // it with `::T` and removes it without (`src/stream.c` lines 628-674). A removed
        // file is compared here and not kept: a later entry makes it again (C opens in
        // this order).
        let tag = match (role, file.time_tag) {
            (FileRole::Stream(0), false) => None,
            (role, time_tag) => Some((tag_role(role), tag_name(&name), time_tag)),
        };
        for (role, name, keep) in std::iter::once((role, name, true)).chain(tag) {
            let Some(id) = file_id(&name) else {
                continue;
            };
            if let Some((first, _)) = seen.iter().find(|(_, earlier)| *earlier == id) {
                return Err(match (*first, role) {
                    (FileRole::Stream(0), FileRole::Stream(number)) => Error::OutputPath(number),
                    (first, second) => Error::SameFile {
                        first,
                        second,
                        path: name,
                    },
                });
            }
            if keep {
                seen.push((role, id));
            }
        }
    }
    Ok(())
}

/// The role of the time tag file of a stream or a log.
fn tag_role(role: FileRole) -> FileRole {
    match role {
        FileRole::Stream(index) | FileRole::StreamTag(index) => FileRole::StreamTag(index),
        FileRole::Log(index) | FileRole::LogTag(index) => FileRole::LogTag(index),
    }
}

/// Byte counts and rates of one stream (C `stream_t` fields `inb`, `inr`, `outb`, `outr`
/// and their ticks; `strread` and `strwrite`, `src/stream.c` lines 2906-2997).
///
/// Each method takes the time as an argument, so a test needs no clock.
#[derive(Debug)]
pub(crate) struct StreamCounter {
    window_ms: u128,
    read_bytes: u64,
    read_rate: u64,
    read_tick: Instant,
    read_mark: u64,
    write_bytes: u64,
    write_rate: u64,
    write_tick: Instant,
    write_mark: u64,
}

impl StreamCounter {
    /// Starts the counts at `start`, the time the server takes the stream (C `stropen`
    /// sets both ticks, `src/stream.c` lines 2812-2814). `window` is the rate window.
    pub(crate) fn new(start: Instant, window: Duration) -> StreamCounter {
        StreamCounter {
            window_ms: window.as_millis(),
            read_bytes: 0,
            read_rate: 0,
            read_tick: start,
            read_mark: 0,
            write_bytes: 0,
            write_rate: 0,
            write_tick: start,
            write_mark: 0,
        }
    }

    /// Notes a `read` call at `now` that gave `count` bytes. The rate is updated when
    /// the time since its last update is at least the window (C line 2939, on every
    /// call, also for 0 bytes).
    pub(crate) fn read(&mut self, count: usize, now: Instant) {
        self.read_bytes += count as u64;
        let elapsed = now.saturating_duration_since(self.read_tick).as_millis();
        if elapsed >= self.window_ms {
            self.read_rate = rate(self.read_bytes - self.read_mark, elapsed);
            self.read_tick = now;
            self.read_mark = self.read_bytes;
        }
    }

    /// Notes a `write` call at `now` that took `count` bytes. The rate is updated when
    /// the time since its last update is more than the window (C line 2989).
    pub(crate) fn write(&mut self, count: usize, now: Instant) {
        self.write_bytes += count as u64;
        let elapsed = now.saturating_duration_since(self.write_tick).as_millis();
        if elapsed > self.window_ms {
            self.write_rate = rate(self.write_bytes - self.write_mark, elapsed);
            self.write_tick = now;
            self.write_mark = self.write_bytes;
        }
    }
}

/// Bits per second of `bytes` in `elapsed_ms`, cut to an integer (`src/stream.c` lines
/// 2940-2941 and 2990-2991: the byte count times 8 as `double`, over `tt*0.001`, cast
/// to `uint32_t`).
fn rate(bytes: u64, elapsed_ms: u128) -> u64 {
    ((bytes * 8) as f64 / (elapsed_ms as f64 * 0.001)) as u64
}

/// A block of bytes that goes to more than one queue.
type Block = Arc<[u8]>;

/// The status of a stream, shared between its worker and the server.
type SharedStatus = Arc<Mutex<StreamStatus>>;

/// Blocks in the queue of an output or a log (KD-SV3). Start value, not tested.
const QUEUE_BLOCKS: usize = 64;

/// Size of the buffer for the bytes read back from an output (C `buff[1024]`,
/// `src/streamsvr.c` line 495).
const READ_BACK_SIZE: usize = 1024;

/// The message of a stream whose thread panicked.
const PANIC_TEXT: &str = "thread panicked";

/// Locks a status. A worker that panicked leaves the numbers as they were.
fn lock(status: &SharedStatus) -> MutexGuard<'_, StreamStatus> {
    status.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Data and control share one bounded, ordered FIFO.
enum Work {
    Data(Block),
    Commands(Arc<CommandBatch>, SyncSender<Instant>),
}

struct CommandBatch {
    actions: Vec<Command>,
    end: Mutex<Instant>,
    cancelled: AtomicBool,
    stopping: bool,
}

/// Time and waits share one boundary for deterministic control tests.
trait ControlClock {
    fn now(&self) -> Instant;
    fn sleep(&mut self, duration: Duration);
}

struct SystemControlClock;
impl ControlClock for SystemControlClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn sleep(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

fn command_deadline(now: Instant, limit: Duration, actions: &[Command]) -> Result<Instant, Error> {
    command::wait_budget(actions)
        .and_then(|waits| limit.checked_add(waits))
        .and_then(|budget| now.checked_add(budget))
        .ok_or(Error::CommandConfig("command deadline overflow"))
}

fn control_remaining(now: Instant, end: Instant, cancelled: bool) -> Result<Duration, Error> {
    if cancelled {
        return Err(Error::CommandExecution("command cancelled"));
    }
    if now >= end {
        return Err(Error::CommandExecution("command deadline expired"));
    }
    Ok(end.duration_since(now))
}

fn control_wait(
    clock: &mut impl ControlClock,
    duration: Duration,
    end: Instant,
    mut cancelled: impl FnMut() -> bool,
) -> Result<(), Error> {
    let target = clock
        .now()
        .checked_add(duration)
        .ok_or(Error::CommandConfig("wait deadline overflow"))?;
    loop {
        let now = clock.now();
        let remaining = control_remaining(now, end, cancelled())?;
        if now >= target {
            return Ok(());
        }
        clock.sleep(remaining.min(target.duration_since(now)).min(DEFAULT_CYCLE));
    }
}

impl CommandBatch {
    fn wait(&self, duration: Duration, stop: &StopSignal) -> Result<(), Error> {
        let end = *self.end.lock().unwrap_or_else(PoisonError::into_inner);
        control_wait(&mut SystemControlClock, duration, end, || {
            self.cancelled.load(Ordering::Acquire) || (!self.stopping && stop.is_set())
        })
    }
}

fn record_command(status: &SharedStatus, report: &CommandReport) {
    let mut status = lock(status);
    status.command_bytes_written += report.bytes_written;
    status.command_bytes_dropped += report.bytes_dropped;
    if status.command_error.is_none() {
        status.command_error = report.error.as_ref().map(ToString::to_string);
    }
}

fn execute_local(worker: &mut Worker, actions: &[Command], stopping: bool) -> bool {
    if actions.is_empty() {
        return false;
    }
    let end = match command_deadline(Instant::now(), worker.command_limit, actions) {
        Ok(end) => end,
        Err(error) => {
            record_command(
                &worker.status,
                &CommandReport {
                    stream_failed: false,
                    bytes_written: 0,
                    bytes_dropped: command::wire_bytes(actions),
                    error: Some(error),
                },
            );
            return false;
        }
    };
    let stop = Arc::clone(&worker.stop);
    worker.command(actions, |duration| {
        control_wait(&mut SystemControlClock, duration, end, || {
            !stopping && stop.is_set()
        })
    })
}

fn due_commands(plan: &CommandFile, phase: u128, cycle: Duration) -> Vec<Command> {
    plan.periodic
        .iter()
        .filter(|(_, period)| command::due(phase, cycle.as_millis(), *period))
        .map(|(action, _)| action.clone())
        .collect()
}

/// One eligible command-phase poll. Positive reads use forward routing even after
/// stop, with the original output deadline; no added protocol frame or ACK delay.
fn command_read(
    worker: &mut Worker,
    outputs: &[Queue],
    log: &Option<Queue>,
    buffer: &mut [u8],
) -> usize {
    // File/stdin retain backpressure: no speculative read may enter a full FIFO
    // while this input worker waits for that output's command completion.
    if outputs.iter().any(|queue| queue.wait) {
        return 0;
    }
    let count = worker.read(buffer);
    if count > 0 {
        worker.forward(outputs, log, &buffer[..count], true);
    }
    count
}

/// Final serial input window. Positive traffic never extends either bound.
fn serial_stop_read(
    worker: &mut Worker,
    outputs: &[Queue],
    log: &Option<Queue>,
    buffer: &mut [u8],
    clock: &impl ControlClock,
) {
    if !worker.connected() {
        return;
    }
    let started = clock.now();
    let mut now = started;
    loop {
        if worker.stop.expired(now) || now.saturating_duration_since(started) >= POLL_TIME {
            break;
        }
        if command_read(worker, outputs, log, buffer) == 0 || !worker.connected() {
            break;
        }
        now = clock.now();
    }
}

impl Queue {
    fn commands(
        &self,
        actions: Vec<Command>,
        worker: &mut Worker,
        stopping: bool,
        mut service: impl FnMut(&mut Worker),
    ) {
        if actions.is_empty() {
            return;
        }
        self.commands_with(
            actions,
            worker,
            stopping,
            &mut service,
            &mut SystemControlClock,
        );
    }

    fn commands_with(
        &self,
        actions: Vec<Command>,
        worker: &mut Worker,
        stopping: bool,
        service: &mut impl FnMut(&mut Worker),
        clock: &mut impl ControlClock,
    ) {
        let result = self.submit_commands(&actions, worker, stopping, service, clock);
        if let Err((error, queued)) = result {
            record_command(
                &self.status,
                &CommandReport {
                    stream_failed: false,
                    bytes_written: 0,
                    bytes_dropped: if queued {
                        0
                    } else {
                        command::wire_bytes(&actions)
                    },
                    error: Some(error),
                },
            );
        }
    }

    fn submit_commands(
        &self,
        actions: &[Command],
        worker: &mut Worker,
        stopping: bool,
        service: &mut impl FnMut(&mut Worker),
        clock: &mut impl ControlClock,
    ) -> Result<(), (Error, bool)> {
        use std::sync::mpsc::{TryRecvError, TrySendError};
        let enqueue_end = clock
            .now()
            .checked_add(worker.command_limit)
            .ok_or((Error::CommandConfig("enqueue deadline overflow"), false))?;
        let deadline = command_deadline(clock.now(), worker.command_limit, actions)
            .map_err(|error| (error, false))?;
        let batch = Arc::new(CommandBatch {
            actions: actions.to_vec(),
            end: Mutex::new(deadline),
            cancelled: AtomicBool::new(false),
            stopping,
        });
        let (sender, receiver) = sync_channel(1);
        let mut work = Work::Commands(Arc::clone(&batch), sender);
        loop {
            control_remaining(clock.now(), enqueue_end, !stopping && worker.stopped())
                .map_err(|error| (error, false))?;
            *batch.end.lock().unwrap_or_else(PoisonError::into_inner) =
                command_deadline(clock.now(), worker.command_limit, actions)
                    .map_err(|error| (error, false))?;
            match self.sender.try_send(work) {
                Ok(()) => break,
                Err(TrySendError::Disconnected(_)) => {
                    return Err((Error::CommandExecution("worker disconnected"), false));
                }
                Err(TrySendError::Full(returned)) => work = returned,
            }
            service(worker);
            clock.sleep(DEFAULT_CYCLE.min(enqueue_end.saturating_duration_since(clock.now())));
        }
        let end = *batch.end.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            match receiver.try_recv() {
                Ok(completed) => {
                    if completed < end {
                        return Ok(());
                    }
                    batch.cancelled.store(true, Ordering::Release);
                    return Err((
                        Error::CommandExecution("command completed after deadline"),
                        true,
                    ));
                }
                Err(TryRecvError::Disconnected) => {
                    return Err((Error::CommandExecution("worker disconnected"), true));
                }
                Err(TryRecvError::Empty) => {}
            }
            if let Err(error) = control_remaining(clock.now(), end, !stopping && worker.stopped()) {
                batch.cancelled.store(true, Ordering::Release);
                return Err((error, true));
            }
            service(worker);
            clock.sleep(DEFAULT_CYCLE.min(end.saturating_duration_since(clock.now())));
        }
    }
}

/// The queue to the worker of one stream or log.
struct Queue {
    sender: SyncSender<Work>,
    status: SharedStatus,
    /// Wait for room in a full queue (a file or standard input), else drop (KD-SV3).
    wait: bool,
    plan: CommandFile,
}

impl Queue {
    /// Gives `block` to the thread. A full queue makes a waiting queue wait for room
    /// and a dropping queue drop the block for this stream only. A block that cannot
    /// be given (the queue is closed, or full and not waiting) adds its length to
    /// `dropped` (KD-SV3).
    fn push(&self, block: &Block) {
        let block_copy = Work::Data(Arc::clone(block));
        let given = if self.wait {
            self.sender.send(block_copy).is_ok()
        } else {
            self.sender.try_send(block_copy).is_ok()
        };
        if !given {
            self.count_dropped(block.len());
        }
    }

    /// Adds `len` bytes that this stream does not get to its `dropped`.
    fn count_dropped(&self, len: usize) {
        lock(&self.status).dropped += len as u64;
    }
}

/// Gives `bytes` to each queue when `stopped` is false. When `stopped` is true, gives
/// nothing, adds byte length to every queue's `dropped`, and returns false. Raw
/// output-return bytes use this path for logs and relay back. Forward input,
/// including eligible command-phase reads, uses its per-output routing owner. C
/// writes no input block that it reads after the stop (`src/streamsvr.c` line 507),
/// but it writes the bytes that it reads back in that last pass (lines 527-539); the
/// port does not (KD-SV4). Gives false when `stopped` is true.
fn hand_out<'a>(queues: impl IntoIterator<Item = &'a Queue>, bytes: &[u8], stopped: bool) -> bool {
    if stopped {
        for queue in queues {
            queue.count_dropped(bytes.len());
        }
        return false;
    }
    let block: Block = Arc::from(bytes);
    for queue in queues {
        queue.push(&block);
    }
    true
}

/// True when the input thread waits for room in the queue of an output: for a file or
/// standard input (C opens both as a file, `src/stream.c` lines 608-610). Such an input
/// loses nothing while it waits, and C writes each block to every output before it
/// reads the next (`src/streamsvr.c` lines 507-519). Another kind is live: data that
/// comes while its thread waits can be lost, so it never waits for an output.
fn waits_for_outputs(path: &StreamPath) -> bool {
    matches!(path, StreamPath::File(_) | StreamPath::Stdio)
}

/// The stop of the server, shared by its threads. It is unset while the server runs;
/// `stop` and drop set it once, to the end of the write-out time (KD-SV4).
#[derive(Debug, Default)]
struct StopSignal {
    /// The end of the write-out time; `None` inside: no end (the time is too large for
    /// an `Instant`).
    end: OnceLock<Option<Instant>>,
    /// Server-owned command phase before data draining. Direct worker tests keep
    /// the original immediate-drain behavior through the default false value.
    control: AtomicBool,
    drained: AtomicBool,
    commands: OnceLock<Vec<Vec<Command>>>,
}

impl StopSignal {
    /// Sets the stop at `now` with the write-out time `limit`. A later call changes
    /// nothing.
    fn set(&self, now: Instant, limit: Duration) {
        let _ = self.end.set(now.checked_add(limit));
    }

    /// True when the stop is set.
    fn is_set(&self) -> bool {
        self.end.get().is_some()
    }

    fn draining(&self) -> bool {
        self.is_set()
            && (!self.control.load(Ordering::Acquire) || self.drained.load(Ordering::Acquire))
    }

    /// True when the write-out time has ended at `now`: from its end on, no block is
    /// written.
    fn expired(&self, now: Instant) -> bool {
        matches!(self.end.get(), Some(Some(end)) if now >= *end)
    }
}

/// A stream with its counts and its shared status. One worker thread owns it.
struct Worker {
    stream: Box<dyn ByteStream>,
    status: SharedStatus,
    counter: StreamCounter,
    /// The text of the first `Err` of the stream; the worker makes no more calls.
    failed: Option<String>,
    stop: Arc<StopSignal>,
    /// The input gives its read rate, an output and a log their write rate.
    is_input: bool,
    /// SOURCE/caster outputs need request progress even without input data.
    poll_idle: bool,
    /// A disconnected SOURCE cannot reconnect during stop drain; caster may accept.
    source_only: bool,
    commands: CommandFile,
    command_limit: Duration,
    nmea: Option<NmeaState>,
    conversions: Vec<Option<Rtcm3Converter>>,
    clock: Clock,
}

impl Worker {
    fn new(
        stream: Box<dyn ByteStream>,
        window: Duration,
        stop: Arc<StopSignal>,
        is_input: bool,
    ) -> Worker {
        let status = StreamStatus {
            state: stream.state(),
            bytes_read: 0,
            bytes_written: 0,
            rate_bps: 0,
            dropped: 0,
            command_bytes_written: 0,
            command_bytes_dropped: 0,
            command_error: None,
            conversion: None,
            message: stream.message(),
        };
        Worker {
            stream,
            status: Arc::new(Mutex::new(status)),
            counter: StreamCounter::new(Instant::now(), window),
            failed: None,
            stop,
            is_input,
            poll_idle: false,
            source_only: false,
            commands: CommandFile::default(),
            command_limit: StreamOptions::default().wait_limit(),
            nmea: None,
            conversions: Vec::new(),
            clock: Clock::system(),
        }
    }

    /// Route accepted positive input before queue admission, one frame per block.
    fn forward(&mut self, outputs: &[Queue], log: &Option<Queue>, bytes: &[u8], accepted: bool) {
        let timing = (accepted && self.conversions.iter().any(Option::is_some))
            .then(|| (self.clock.now().utc_to_gps(), self.clock.tick()));
        let raw: Option<Block> = (accepted
            && (log.is_some()
                || self.conversions.len() < outputs.len()
                || self.conversions.iter().any(Option::is_none)))
        .then(|| Arc::from(bytes));
        for (index, queue) in outputs.iter().enumerate() {
            let Some(converter) = self.conversions.get_mut(index).and_then(Option::as_mut) else {
                if accepted {
                    if let Some(raw) = &raw {
                        queue.push(raw);
                    }
                } else {
                    queue.count_dropped(bytes.len());
                }
                continue;
            };
            let failed = lock(&queue.status)
                .conversion
                .as_ref()
                .is_some_and(|c| c.error.is_some());
            if !accepted || failed {
                if let Some(status) = &mut lock(&queue.status).conversion {
                    status.discarded_input_bytes += bytes.len() as u64;
                }
                continue;
            }
            let before = converter.stats().input_bytes;
            let mut frames = Vec::new();
            let Some((now, tick)) = timing else { continue };
            let result = converter.push(bytes, now, tick, &mut frames);
            let stats = converter.stats();
            {
                let mut status = lock(&queue.status);
                if let Some(conversion) = &mut status.conversion {
                    conversion.stats = stats;
                    conversion.discarded_input_bytes +=
                        bytes.len() as u64 - (stats.input_bytes - before);
                    if let Err(error) = result {
                        conversion.error.get_or_insert_with(|| {
                            Error::Conversion {
                                output: index + 1,
                                error,
                            }
                            .to_string()
                        });
                        status.state = StreamState::Error;
                    }
                }
            }
            for frame in frames {
                queue.push(&Arc::from(frame.to_bytes()));
            }
        }
        if let Some(log) = log {
            if let Some(raw) = &raw {
                log.push(raw);
            } else {
                log.count_dropped(bytes.len());
            }
        }
    }

    fn stopped(&self) -> bool {
        self.stop.is_set()
    }

    /// True when the stream is open and not failed: state `Connected` or `Active` (C
    /// `strstat(...)>=2`, `src/streamsvr.c` line 530).
    fn connected(&self) -> bool {
        self.failed.is_none()
            && matches!(
                self.stream.state(),
                StreamState::Connected | StreamState::Active
            )
    }

    /// Reads into `buffer` and gives the count; 0 after a failure.
    fn read(&mut self, buffer: &mut [u8]) -> usize {
        if self.failed.is_some() {
            return 0;
        }
        let now = Instant::now();
        let count = match self.stream.read(buffer) {
            Ok(count) => count.min(buffer.len()),
            Err(error) => {
                self.failed = Some(error.to_string());
                0
            }
        };
        self.counter.read(count, now);
        self.publish();
        count
    }

    /// Writes `bytes`. The part that the stream does not take, or all of it after a
    /// failure, is added to `dropped`.
    fn write(&mut self, bytes: &[u8]) {
        let mut taken = 0;
        if self.failed.is_none() {
            let now = Instant::now();
            match self.stream.write(bytes) {
                Ok(count) => taken = count.min(bytes.len()),
                Err(error) => self.failed = Some(error.to_string()),
            }
            self.counter.write(taken, now);
        }
        lock(&self.status).dropped += (bytes.len() - taken) as u64;
        self.publish();
    }

    /// The write of 0 bytes before the threads start (KD-SV8; C `src/streamsvr.c` line
    /// 705), for file and UDP client outputs. UDP uses its packet budget; expiry
    /// loses zero payload bytes. A panic gives the state `Error` and the message
    /// `thread panicked`, as in a thread.
    fn start_write(&mut self) {
        if catch_unwind(AssertUnwindSafe(|| self.write(&[]))).is_err() {
            self.panicked();
            self.publish();
        }
    }

    fn command(
        &mut self,
        commands: &[Command],
        control: impl FnMut(Duration) -> Result<(), Error>,
    ) -> bool {
        self.control(CommandReport::new(commands), |stream, report| {
            command::execute_into(stream, commands, control, report);
        })
    }

    fn control(
        &mut self,
        mut report: CommandReport,
        execute: impl FnOnce(&mut dyn ByteStream, &mut CommandReport),
    ) -> bool {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            if self.failed.is_some() {
                report.error = Some(Error::CommandExecution("stream failed"));
            } else if self.source_only && self.stopped() && !self.connected() {
                report.error = Some(Error::CommandExecution("source disconnected"));
            } else {
                execute(self.stream.as_mut(), &mut report);
            }
        }));
        if outcome.is_err() {
            self.panicked();
            report.error = Some(Error::CommandExecution("stream panicked"));
        }
        if report.stream_failed {
            self.failed = report.error.as_ref().map(ToString::to_string);
        }
        let sent = report.error.is_none() && report.bytes_dropped == 0 && report.bytes_written > 0;
        record_command(&self.status, &report);
        self.publish();
        sent
    }

    fn request(&mut self, phase_tick: Option<u32>) {
        if self.stopped() {
            return;
        }
        let Some(sentence) = self
            .nmea
            .as_mut()
            .zip(phase_tick)
            .and_then(|(request, tick)| request.sentence(tick))
        else {
            return;
        };
        let report = CommandReport {
            stream_failed: false,
            bytes_written: 0,
            bytes_dropped: sentence.len() as u64,
            error: None,
        };
        self.control(report, |stream, report| {
            if let Err(error) = command::write_bytes(stream, sentence.as_bytes(), report) {
                report.error = Some(error);
            }
        });
    }

    fn work(&mut self, work: Work) {
        match work {
            Work::Data(block) => self.deliver(&block),
            Work::Commands(batch, done) => {
                let stop = Arc::clone(&self.stop);
                self.command(&batch.actions, |duration| batch.wait(duration, &stop));
                let _ = done.try_send(Instant::now());
            }
        }
    }

    fn drop_work(&self, work: Work) {
        match work {
            Work::Data(block) => self.drop_block(&block),
            Work::Commands(batch, done) => {
                record_command(
                    &self.status,
                    &CommandReport {
                        stream_failed: false,
                        bytes_written: 0,
                        bytes_dropped: command::wire_bytes(&batch.actions),
                        error: Some(Error::CommandExecution("worker ended")),
                    },
                );
                let _ = done.try_send(Instant::now());
            }
        }
    }

    /// The stream panicked in a call: no more calls; state `Error`, message
    /// `thread panicked` (after the next `publish`).
    fn panicked(&mut self) {
        self.failed = Some(PANIC_TEXT.to_owned());
    }

    /// Writes `block`, or adds its length to `dropped` when the write-out time of the
    /// stop has ended (KD-SV4).
    fn deliver(&mut self, block: &Block) {
        if self.stop.expired(Instant::now())
            || (self.source_only && self.stopped() && !self.connected())
        {
            self.drop_block(block);
        } else {
            self.write(block);
        }
    }

    /// Adds the length of `block`, which is not written, to `dropped`.
    fn drop_block(&self, block: &Block) {
        lock(&self.status).dropped += block.len() as u64;
    }

    /// Copies the state, the message and the counts to the shared status. A failed
    /// stream keeps the state `Error` and the error text.
    ///
    /// The state and the message are taken before the lock, so that a stream that waits
    /// in `state` or `message` does not block `status`.
    fn publish(&self) {
        let (state, message) = match &self.failed {
            Some(text) => (StreamState::Error, Some(text.clone())),
            None => (self.stream.state(), self.stream.message()),
        };
        let mut status = lock(&self.status);
        status.state = if status
            .conversion
            .as_ref()
            .is_some_and(|c| c.error.is_some())
        {
            StreamState::Error
        } else {
            state
        };
        status.message = message;
        status.bytes_read = self.counter.read_bytes;
        status.bytes_written = self.counter.write_bytes;
        status.rate_bps = if self.is_input {
            self.counter.read_rate
        } else {
            self.counter.write_rate
        };
    }
}

/// Writes each block of `queue` until it has no sender left; after the end of the
/// write-out time each block is added to `dropped` (KD-SV4).
fn write_out(worker: &mut Worker, queue: &Receiver<Work>) {
    for block in queue.iter() {
        worker.work(block);
    }
}

/// Where the bytes read back from an output go (C `src/streamsvr.c` lines 527-539).
struct ReadBack {
    /// The log of the output.
    log: Option<Queue>,
    /// The input worker, when this output is the relay back.
    relay: Option<Queue>,
}

/// The loop of an output or a log; the thread keeps `queue` after it. A write pass
/// takes the first block, waiting at most one cycle, then each block that waits
/// already, at most [`QUEUE_BLOCKS`] in one pass; a block that is taken after the end
/// of the write-out time of the stop is not written but counted as dropped (KD-SV4).
/// For an output, one read back pass follows each write pass until the stop, also
/// after a pass with no block (C `src/streamsvr.c` lines 507-539: every block is
/// written before the read back). Waiting/refused SOURCE outputs get one nonwaiting
/// progress read per cycle (KD-NS4 of [`crate::ntrip`]); stop disables this polling.
fn sink_loop(worker: &mut Worker, queue: &Receiver<Work>, cycle: Duration, back: Option<ReadBack>) {
    let mut buffer = [0u8; READ_BACK_SIZE];
    while !worker.stop.draining() {
        match queue.recv_timeout(cycle) {
            Ok(first) => {
                let mut next = Some(first);
                let mut taken = 0;
                while let Some(block) = next.take() {
                    worker.work(block);
                    taken += 1;
                    if taken < QUEUE_BLOCKS {
                        next = queue.try_recv().ok();
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => worker.publish(),
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let Some(back) = &back else { continue };
        read_back(worker, back, &mut buffer);
    }
}

/// One paced output read pass. A zero result ends this cycle.
fn read_back(worker: &mut Worker, back: &ReadBack, buffer: &mut [u8]) {
    let mut reads = 0;
    while !worker.stopped()
        && worker.failed.is_none()
        && (worker.connected() || (worker.poll_idle && reads == 0))
        && (worker.commands.periodic.is_empty() || reads < QUEUE_BLOCKS)
    {
        reads += 1;
        let count = worker.read(buffer);
        if count == 0 {
            break;
        }
        let queues = back.log.iter().chain(&back.relay);
        if !hand_out(queues, &buffer[..count], worker.stopped()) {
            break;
        }
    }
}

/// The loop of the input; the thread keeps `relay` after it. Read blocks and give each
/// to every output and to the log (C `src/streamsvr.c` lines 507-522), write the read
/// back bytes to the input (lines 533-535), wait the rest of the cycle (line 553). The
/// stop is checked after the read, as C does (line 507): a block that is read after
/// the stop goes to no queue, and its length is added to `dropped` of each output and
/// of the log (KD-SV4), so each block that is read is in the counts of every output
/// and of the log. It is checked again after a block is given, so the thread reads no
/// more after a stop that came while it gave the block.
fn input_loop(
    worker: &mut Worker,
    relay: &Receiver<Work>,
    outputs: Vec<Queue>,
    log: Option<Queue>,
    buffer_size: usize,
    cycle: Duration,
) {
    let mut buffer = vec![0u8; buffer_size];
    let mut phase = 0u128;
    if let Some(request) = &mut worker.nmea {
        request.start();
    }
    while !worker.stopped() {
        let tick = Instant::now();
        let request_tick = worker.nmea.as_ref().map(|request| request.clock.tick());
        loop {
            let count = worker.read(&mut buffer);
            if count == 0 {
                break;
            }
            let accepted = !worker.stopped();
            worker.forward(&outputs, &log, &buffer[..count], accepted);
            if !accepted || worker.stopped() {
                break;
            }
        }
        while !worker.stopped() {
            let Ok(block) = relay.try_recv() else { break };
            worker.work(block);
        }
        if !worker.stopped() {
            let actions = due_commands(&worker.commands, phase, cycle);
            execute_local(worker, &actions, false);
            for queue in &outputs {
                if worker.stopped() {
                    break;
                }
                let actions = due_commands(&queue.plan, phase, cycle);
                queue.commands(actions, worker, false, |_| {});
            }
            phase = phase.wrapping_add(1);
        }
        worker.request(request_tick);
        std::thread::sleep(cycle.saturating_sub(tick.elapsed()));
    }
    finish_stop_commands(worker, &outputs, &log, &mut buffer, &SystemControlClock);
}

fn finish_stop_commands(
    worker: &mut Worker,
    outputs: &[Queue],
    log: &Option<Queue>,
    buffer: &mut [u8],
    clock: &impl ControlClock,
) {
    // Input worker remains sole stream owner. Stop commands precede final data
    // draining; its deadline still starts at the API request, never here.
    if worker.stop.control.load(Ordering::Acquire) {
        let stops = worker.stop.commands.get().cloned().unwrap_or_default();
        let own = stops.first().cloned().unwrap_or_default();
        let sent = execute_local(worker, &own, true);
        let serial = sent
            && !outputs.iter().any(|queue| queue.wait)
            && worker.stream.supports_serial_stop_read()
            && worker.connected();
        if !own.is_empty() && !serial {
            command_read(worker, outputs, log, buffer);
        }
        for (index, queue) in outputs.iter().enumerate() {
            let actions = stops.get(index + 1).cloned().unwrap_or_default();
            // Read only ordinary input while an output completes its stop batch.
            queue.commands(actions, worker, true, |worker| {
                command_read(worker, outputs, log, buffer);
            });
        }
        if serial {
            serial_stop_read(worker, outputs, log, buffer, clock);
        }
        worker.stop.drained.store(true, Ordering::Release);
    }
}

/// The thread of an output or a log: the loop, then the write-out of the blocks that
/// are left in the queue until it has no sender left (the input thread, or for the log
/// of an output that output thread; KD-SV4). A panic of the stream sets the state
/// `Error` and the message `thread panicked`, and each block left after it is counted
/// as dropped.
fn run_sink(mut worker: Worker, queue: Receiver<Work>, cycle: Duration, back: Option<ReadBack>) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        sink_loop(&mut worker, &queue, cycle, back);
        write_out(&mut worker, &queue);
    }));
    if outcome.is_err() {
        worker.panicked();
        worker.publish();
    }
    for block in queue.iter() {
        worker.drop_work(block);
    }
    publish_last(&mut worker);
}

/// The thread of the input: the loop, which drops the senders of the outputs and the
/// log when it ends, then the write-out of the relay back blocks that are left until
/// the relay back output has ended (KD-SV4). After a panic each of them is counted as
/// dropped.
fn run_input(
    mut worker: Worker,
    relay: Receiver<Work>,
    outputs: Vec<Queue>,
    log: Option<Queue>,
    buffer_size: usize,
    cycle: Duration,
) {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        input_loop(&mut worker, &relay, outputs, log, buffer_size, cycle);
        write_out(&mut worker, &relay);
    }));
    if outcome.is_err() {
        worker.panicked();
        worker.publish();
    }
    worker.stop.drained.store(true, Ordering::Release);
    for block in relay.iter() {
        worker.drop_work(block);
    }
    publish_last(&mut worker);
}

/// The last `publish` of a thread, after its loop. A panic of the stream in `state` or
/// `message` there sets the state `Error` and the message `thread panicked`, as a panic
/// in the loop does.
fn publish_last(worker: &mut Worker) {
    if catch_unwind(AssertUnwindSafe(|| worker.publish())).is_err() {
        worker.panicked();
        worker.publish();
    }
}

/// Least cycle of the server threads (KD-SV6).
const MIN_CYCLE: Duration = Duration::from_millis(1);

/// The cycle that the threads use for `cycle` of the configuration (KD-SV6).
fn thread_cycle(cycle: Duration) -> Duration {
    cycle.max(MIN_CYCLE)
}

/// A running stream server (KD-SV3, KD-SV4).
///
/// One thread reads the input; each output and each log has a thread of its own. Drop
/// and [`stop`](StreamServer::stop) end them all in the same way (KD-SV4): the reads
/// end, the queues are written for at most the write-out time, then each stream
/// closes.
#[must_use = "the server stops when it is dropped"]
pub struct StreamServer {
    stop: Arc<StopSignal>,
    /// The write-out time of the stop (KD-SV4).
    write_out_time: Duration,
    handles: Vec<JoinHandle<()>>,
    streams: Vec<SharedStatus>,
    logs: Vec<Option<SharedStatus>>,
    stop_commands: Option<Vec<Vec<Command>>>,
}

impl StreamServer {
    /// Checks `config`, prepares fresh per-output converters, compares files, then
    /// opens paths and starts workers. Converter ticks come from configured clock
    /// before any open, startup wait or start action.
    ///
    /// 1. [`ServerConfig::check`].
    /// 2. The file check (KD-SV1): an output whose path is the input path or names the
    ///    input file, and any two streams, logs or time tag files of them that name one
    ///    file, are refused (a removed time tag file only with the files opened before
    ///    it). Names take their time keywords as the opens do. Nothing is made, emptied
    ///    or removed before this check passes; it reads only the header of the time tag
    ///    file of an input with `::T`.
    /// 3. The opens: the input, then each output in order, then the logs (KD-SV2). The
    ///    input opens for [`Direction::Input`], an output and a log for
    ///    [`Direction::Output`]. A TCP client that cannot connect yet is no error: it
    ///    connects at its first read or write. A stream or a log that cannot open is an
    ///    error, and the streams opened before it are closed; a file of an output or log
    ///    opened before it, and its time tag file, is made or emptied already, and an
    ///    old `.tag` file of such a file without `::T` is removed, as in C
    ///    (`src/streamsvr.c` lines 691-695, `src/stream.c` lines 616-674).
    /// 4. Shared startup, also used by [`StreamServer::start_streams`]: first a write
    ///    of 0 bytes to each file or UDP client output, then the waits
    ///    of C: 100 ms after input, each output and once more (KD-SV8). UDP startup
    ///    write may also wait its packet budget (KD-UDP3 of [`crate::udp`]).
    ///
    /// # Errors
    ///
    /// The errors of [`ServerConfig::check`]; [`Error::OutputPath`] for an output that
    /// is the input path or names the input file; [`Error::SameFile`] for two other
    /// streams, logs or time tag files that name one file; the errors of
    /// [`open_stream`](crate::stream::open_stream), also for a log; [`Error::Io`] when
    /// a thread cannot start.
    pub fn start(config: ServerConfig) -> Result<StreamServer, Error> {
        config.check()?;
        let conversions = Self::converters(&config);
        let options = config.options.clone().checked();
        let input_time = options.clock.now().utc_to_gps();
        let output_time = outputs_time(&config.input.path, input_time);
        check_files(&config, input_time, output_time)?;
        let input = open_stream_at(&config.input.path, Direction::Input, &options, input_time)?;
        let mut outputs = Vec::new();
        for spec in &config.outputs {
            let output = open_stream_at(&spec.path, Direction::Output, &options, output_time)?;
            outputs.push(output);
        }
        let mut logs = Vec::new();
        for spec in std::iter::once(&config.input).chain(&config.outputs) {
            logs.push(match &spec.log {
                Some(log) => Some(open_stream_at(
                    log,
                    Direction::Output,
                    &options,
                    output_time,
                )?),
                None => None,
            });
        }
        Self::start_prepared(config, input, outputs, logs, conversions)
    }

    /// Starts a server on streams that the caller opened. The paths of `config` are
    /// not opened. `logs` has one entry for each stream, the input first; the `log`
    /// fields of `config` are only checked ([`ServerConfig::check`]). The kind of
    /// `config.input.path` sets what the input thread does when the queue of an
    /// output is full (KD-SV3): for a file or standard input it waits, for another
    /// kind it drops the block for that output. Fresh converter state captures
    /// configured clock tick before startup I/O; no converter is reset afterward.
    ///
    /// Configured start actions follow one empty write and the existing 100 ms wait,
    /// in input/output order. Without start actions, each file or UDP client output
    /// path in `config` gets a write of 0 bytes, as in C (KD-SV8): file swap check of
    /// `::S` starts with it, a time tag file gets its first record, and UDP sends one
    /// empty packet. UDP may wait its packet budget; expiry stays usable and loses
    /// zero payload bytes (KD-UDP3 of [`crate::udp`]). The call also waits 100 ms
    /// after the input, after each output and once more, as C, so it takes at least
    /// 100 ms times the number of outputs plus 2.
    ///
    /// When a stream panics in a call, its thread makes no more calls: the status of
    /// that stream or log gets the state [`StreamState::Error`] and the message
    /// `thread panicked`, and each later block for it is added to `dropped`. The block
    /// that the thread holds at the panic can be missing from `bytes_written` and
    /// `dropped` of the streams that it goes to. A panic of the input also ends the
    /// threads of the outputs and the logs once their queues are empty; after that no
    /// output is read back, and their status keeps its last values.
    ///
    /// # Errors
    ///
    /// The errors of [`ServerConfig::check`]; [`Error::StreamCount`] when `outputs` or
    /// `logs` has not the number of streams of `config`; [`Error::Io`] when a thread
    /// cannot start.
    pub fn start_streams(
        config: ServerConfig,
        input: Box<dyn ByteStream>,
        outputs: Vec<Box<dyn ByteStream>>,
        logs: Vec<Option<Box<dyn ByteStream>>>,
    ) -> Result<StreamServer, Error> {
        config.check()?;
        let conversions = Self::converters(&config);
        Self::start_prepared(config, input, outputs, logs, conversions)
    }

    fn converters(config: &ServerConfig) -> Vec<Option<Rtcm3Converter>> {
        let tick = config.options.clock.tick();
        config
            .conversions
            .iter()
            .map(|settings| {
                settings
                    .clone()
                    .map(|settings| Rtcm3Converter::new(settings, tick))
            })
            .collect()
    }

    fn start_prepared(
        config: ServerConfig,
        input: Box<dyn ByteStream>,
        outputs: Vec<Box<dyn ByteStream>>,
        logs: Vec<Option<Box<dyn ByteStream>>>,
        conversions: Vec<Option<Rtcm3Converter>>,
    ) -> Result<StreamServer, Error> {
        let count = config.outputs.len();
        if outputs.len() != count {
            return Err(Error::StreamCount {
                expected: count,
                given: outputs.len(),
            });
        }
        if logs.len() != count + 1 {
            return Err(Error::StreamCount {
                expected: count + 1,
                given: logs.len(),
            });
        }
        let options = config.options.checked();
        let cycle = thread_cycle(config.cycle);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        let worker = |stream, is_input| {
            Worker::new(stream, options.rate_window, Arc::clone(&stop), is_input)
        };
        let mut server = StreamServer {
            stop: Arc::clone(&stop),
            write_out_time: options.wait_limit(),
            handles: Vec::new(),
            streams: Vec::new(),
            logs: Vec::new(),
            stop_commands: Some(
                (0..count + 1)
                    .map(|index| {
                        config
                            .commands
                            .get(index)
                            .and_then(Option::as_ref)
                            .map_or_else(Vec::new, |plan| plan.stop.clone())
                    })
                    .collect(),
            ),
        };
        let mut input_worker = worker(input, true);
        input_worker.conversions = conversions;
        input_worker.clock = options.clock.clone();
        input_worker.nmea = config
            .nmea
            .as_ref()
            .map(|request| NmeaState::new(request, options.clock.clone()))
            .transpose()?
            .flatten();
        let mut output_workers: Vec<Worker> = outputs
            .into_iter()
            .map(|stream| worker(stream, false))
            .collect();
        for (worker, conversion) in output_workers.iter().zip(&input_worker.conversions) {
            if conversion.is_some() {
                lock(&worker.status).conversion = Some(ConversionStatus::default());
            }
        }
        let specs = std::iter::once(&config.input).chain(&config.outputs);
        for (index, (worker, spec)) in std::iter::once(&mut input_worker)
            .chain(output_workers.iter_mut())
            .zip(specs)
            .enumerate()
        {
            worker.source_only = index != 0 && matches!(spec.path, StreamPath::NtripServer(_));
            worker.poll_idle = index != 0
                && matches!(
                    spec.path,
                    StreamPath::NtripServer(_) | StreamPath::NtripCaster(_)
                );
            worker.command_limit = options.wait_limit();
            worker.commands = config
                .commands
                .get(index)
                .and_then(Option::as_ref)
                .cloned()
                .unwrap_or_default();
            let actions = worker.commands.start.clone();
            if !actions.is_empty()
                || (index != 0
                    && matches!(
                        spec.path,
                        StreamPath::File(_) | StreamPath::UdpClient { .. }
                    ))
            {
                worker.start_write();
            }
            std::thread::sleep(START_WAIT);
            execute_local(worker, &actions, true);
        }
        // Final dummy slot of C, without an extra stream (KD-SV8).
        std::thread::sleep(START_WAIT);
        server.streams.push(Arc::clone(&input_worker.status));
        server
            .streams
            .extend(output_workers.iter().map(|w| Arc::clone(&w.status)));
        let mut log_queues = Vec::new();
        for log in logs {
            let Some(stream) = log else {
                server.logs.push(None);
                log_queues.push(None);
                continue;
            };
            let log_worker = worker(stream, false);
            let (sender, receiver) = sync_channel(QUEUE_BLOCKS);
            server.logs.push(Some(Arc::clone(&log_worker.status)));
            log_queues.push(Some(Queue {
                sender,
                status: Arc::clone(&log_worker.status),
                wait: false,
                plan: CommandFile::default(),
            }));
            server.spawn(move || run_sink(log_worker, receiver, cycle, None))?;
        }
        let wait = waits_for_outputs(&config.input.path);
        let (relay_sender, relay_receiver) = sync_channel(QUEUE_BLOCKS);
        let mut output_queues = Vec::new();
        for (index, output_worker) in output_workers.into_iter().enumerate() {
            let (sender, receiver) = sync_channel(QUEUE_BLOCKS);
            output_queues.push(Queue {
                sender,
                status: Arc::clone(&output_worker.status),
                wait,
                plan: config
                    .commands
                    .get(index + 1)
                    .and_then(Option::as_ref)
                    .cloned()
                    .unwrap_or_default(),
            });
            let relay = (config.relay_back == Some(index + 1)).then(|| Queue {
                sender: relay_sender.clone(),
                status: Arc::clone(&input_worker.status),
                wait: false,
                plan: CommandFile::default(),
            });
            let back = ReadBack {
                log: log_queues[index + 1].take(),
                relay,
            };
            server.spawn(move || run_sink(output_worker, receiver, cycle, Some(back)))?;
        }
        drop(relay_sender);
        let input_log = log_queues[0].take();
        let buffer_size = options.buffer_size;
        server.spawn(move || {
            run_input(
                input_worker,
                relay_receiver,
                output_queues,
                input_log,
                buffer_size,
                cycle,
            );
        })?;
        Ok(server)
    }

    /// Starts a thread of the server. A server that fails to start a thread ends the
    /// threads it has (drop).
    fn spawn(&mut self, work: impl FnOnce() + Send + 'static) -> Result<(), Error> {
        let handle = std::thread::Builder::new().spawn(work)?;
        self.handles.push(handle);
        Ok(())
    }

    /// The status of every stream and log now.
    #[must_use]
    pub fn status(&self) -> ServerStatus {
        let copy = |status: &SharedStatus| lock(status).clone();
        ServerStatus {
            streams: self.streams.iter().map(copy).collect(),
            logs: self.logs.iter().map(|log| log.as_ref().map(copy)).collect(),
        }
    }

    /// Sends configured stop commands, ends reads, writes queued data, closes streams
    /// and logs, and gives last status. Commands use separate counters; they never
    /// enter the data conservation sums below.
    ///
    /// The write-out time is the timeout of the options (10 s when `None` or 0),
    /// counted from this call (KD-SV4). Each thread first ends the call that runs at
    /// the stop. Then the thread of each output and log, and the input thread for the
    /// relay back, writes the blocks of its queue in order; a block that comes after
    /// the end of the write-out time is not written, and its length is added to
    /// `dropped`. A write that starts before that end runs to the time limit of its
    /// stream, so `stop` can return later. Outside command phase, a block read after
    /// stop is not written; raw routes count its length in `dropped`, conversion
    /// routes in `discarded_input_bytes`. UDP keeps its original packet deadline,
    /// without renewal or a cut by queue grace (KD-UDP3 of [`crate::udp`]).
    ///
    /// For raw outputs and input logs, `bytes_written + dropped` equals input
    /// `bytes_read`. Converted outputs have `stats.generated_bytes = bytes_written +
    /// dropped`, and accepted plus discarded input equals input `bytes_read`.
    /// Return-log sums equal output `bytes_read`; input write/drop sums equal
    /// `bytes_read` of the relay back output (0 with no relay back).
    /// Only a panic of a stream can break these sums
    /// ([`StreamServer::start_streams`]).
    #[must_use]
    pub fn stop(mut self) -> ServerStatus {
        self.shutdown();
        self.status()
    }

    /// Stop with fresh stop actions, one list per stream. No configuration stops
    /// are used when this override is invalid. All workers still close.
    ///
    /// # Errors
    ///
    /// [`Error::CommandCount`], [`Error::CommandSyntax`] or [`Error::CommandConfig`]
    /// for an invalid override, after shutdown with empty stop lists.
    pub fn stop_with_commands(
        mut self,
        commands: Vec<Vec<Command>>,
    ) -> Result<ServerStatus, Error> {
        let result = (|| {
            if commands.len() != self.streams.len() {
                return Err(Error::CommandCount {
                    expected: self.streams.len(),
                    given: commands.len(),
                });
            }
            for actions in &commands {
                command::validate(actions)?;
                if !actions.is_empty() {
                    command_deadline(Instant::now(), self.write_out_time, actions)?;
                }
            }
            Ok(())
        })();
        self.stop_commands = Some(if result.is_ok() {
            commands
        } else {
            vec![Vec::new(); self.streams.len()]
        });
        self.shutdown();
        result?;
        Ok(self.status())
    }

    fn shutdown(&mut self) {
        if let Some(commands) = self.stop_commands.take() {
            let _ = self.stop.commands.set(commands);
        }
        self.stop.set(Instant::now(), self.write_out_time);
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

impl Drop for StreamServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
#[path = "../../rtklib2-formats/tests/common/mod.rs"]
mod conversion_test_data;

#[cfg(test)]
mod tests {
    use rtklib2_formats::timetag::ENCODED_HEADER_LEN;

    use super::*;

    fn status(message: Option<&str>) -> StreamStatus {
        StreamStatus {
            state: StreamState::Connected,
            bytes_read: 0,
            bytes_written: 0,
            rate_bps: 0,
            dropped: 0,
            command_bytes_written: 0,
            command_bytes_dropped: 0,
            command_error: None,
            conversion: None,
            message: message.map(str::to_owned),
        }
    }

    fn server_status(messages: &[Option<&str>]) -> ServerStatus {
        ServerStatus {
            streams: messages.iter().map(|m| status(*m)).collect(),
            logs: vec![None; messages.len()],
        }
    }

    fn conversion_settings(messages: &str) -> Rtcm3ConvertConfig {
        Rtcm3ConvertConfig::new(
            rtklib2_formats::convert::options::InputFormat::Ubx,
            messages,
            None,
            "",
            rtklib2_formats::rtcm3::StationInfo::default(),
        )
        .unwrap()
    }

    fn conversion_route(input: &mut Worker, queue: &Queue, messages: &str) {
        input.clock = nmea_clock(0);
        input.conversions = vec![Some(Rtcm3Converter::new(conversion_settings(messages), 0))];
        lock(&queue.status).conversion = Some(ConversionStatus::default());
    }

    fn conversion_data(receiver: &Receiver<Work>) -> Vec<Vec<u8>> {
        receiver
            .try_iter()
            .map(|item| match item {
                Work::Data(bytes) => bytes.to_vec(),
                Work::Commands(..) => panic!("data only"),
            })
            .collect()
    }

    const CONVERSION_INPUT: &[u8] = include_bytes!("../../../testdata/raw/ubx_20080526.ubx");
    const CONVERSION_EXPECTED: &[u8] =
        include_bytes!("../../../testdata/reference/str2str_convert_ubx.rtcm3");

    #[test]
    fn conversion_outputs_keep_raw_logs() {
        let (converted, received, mut input) = command_queue(512);
        let (raw, raw_received, _) = command_queue(512);
        let (log, logged, _) = command_queue(512);
        conversion_route(&mut input, &converted, "1004,1019");
        input.conversions.push(None);
        let outputs = [converted, raw];
        let log = Some(log);
        // Both whole-frame and split-frame source boundaries use same route owner.
        for block in CONVERSION_INPUT.chunks(32768) {
            let split = block.len().min(7);
            input.forward(&outputs, &log, &block[..split], true);
            input.forward(&outputs, &log, &block[split..], true);
        }
        assert_eq!(conversion_data(&received).concat(), CONVERSION_EXPECTED);
        assert_eq!(conversion_data(&raw_received).concat(), CONVERSION_INPUT);
        assert_eq!(conversion_data(&logged).concat(), CONVERSION_INPUT);
        let status = lock(&outputs[0].status);
        let stats = &status.conversion.as_ref().unwrap().stats;
        assert_eq!(stats.generated_bytes, CONVERSION_EXPECTED.len() as u64);
        assert_eq!(stats.input_bytes, CONVERSION_INPUT.len() as u64);
        assert_eq!(status.dropped, 0);
        assert!(lock(&outputs[1].status).conversion.is_none());
    }

    #[test]
    fn conversion_queue_drops_preserve_decoder_and_history() {
        let (queue, receiver, mut input) = command_queue(1);
        conversion_route(&mut input, &queue, "1004,1019");
        let mut complete = Vec::new();
        let mut reader = rtklib2_formats::rtcm3::Rtcm3Reader::new();
        reader.push(CONVERSION_EXPECTED);
        let mut expected = Vec::new();
        while let Some(frame) = reader.next_frame() {
            expected.push(frame.to_bytes());
        }
        let mut previous_drop = false;
        let mut after_drop = 0;
        for block in CONVERSION_INPUT.chunks(97) {
            let before = lock(&queue.status)
                .conversion
                .as_ref()
                .unwrap()
                .stats
                .generated_frames as usize;
            input.forward(std::slice::from_ref(&queue), &None, block, true);
            let kept = conversion_data(&receiver);
            if !kept.is_empty() {
                assert_eq!(
                    kept[0], expected[before],
                    "exact stored C history after queue refusal"
                );
                if previous_drop {
                    after_drop += 1;
                }
            }
            previous_drop |= lock(&queue.status).dropped > 0;
            complete.extend(kept);
        }
        assert!(
            after_drop > 0,
            "later exact C frames survive after pressure"
        );
        let status = lock(&queue.status);
        let stats = status.conversion.as_ref().unwrap().stats;
        // Full C sequence is generated even when same-block frames lose queue room.
        assert_eq!(stats.generated_bytes, CONVERSION_EXPECTED.len() as u64);
        assert_eq!(stats.generated_frames, 314);
        assert!(status.dropped > 0);
        let written: usize = complete.iter().map(Vec::len).sum();
        assert_eq!(written as u64 + status.dropped, stats.generated_bytes);
        drop(status);
        drop(receiver);
        input.forward(std::slice::from_ref(&queue), &None, CONVERSION_INPUT, true);
        let status = lock(&queue.status);
        assert_eq!(
            status.conversion.as_ref().unwrap().stats.input_bytes,
            (2 * CONVERSION_INPUT.len()) as u64
        );
        assert_eq!(
            status.conversion.as_ref().unwrap().stats.generated_bytes,
            written as u64 + status.dropped
        );
    }

    #[test]
    fn conversion_worker_short_zero_error_and_panic_accounting() {
        for outcome in 0..4 {
            let (queue, receiver, mut input) = command_queue(512);
            conversion_route(&mut input, &queue, "1004,1019");
            input.forward(std::slice::from_ref(&queue), &None, CONVERSION_INPUT, true);
            let (mut stream, probe) = test_stream();
            match outcome {
                0 => stream.take = Take::Half,
                1 => stream.take = Take::Nothing,
                2 => stream.fail_write = true,
                _ => stream.panic_from = Some(1),
            }
            let mut worker = Worker::new(boxed(stream), WINDOW, input.stop.clone(), false);
            worker.status = queue.status.clone();
            drop(queue);
            if outcome == 3 {
                run_sink(worker, receiver, DEFAULT_CYCLE, None);
                assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
            } else {
                write_out(&mut worker, &receiver);
                let status = lock(&worker.status);
                assert_eq!(
                    status.bytes_written + status.dropped,
                    CONVERSION_EXPECTED.len() as u64
                );
                assert_eq!(status.bytes_written, probe.written_len() as u64);
                assert_eq!(
                    probe.write_calls.load(Ordering::SeqCst),
                    if outcome == 2 { 1 } else { 314 }
                );
            }
        }
    }

    #[test]
    fn conversion_failure_keeps_prefix_suffix_and_other_outputs() {
        let (queue, receiver, mut input) = command_queue(512);
        let (raw, raw_receiver, _) = command_queue(512);
        conversion_route(&mut input, &queue, "1004,1019");
        input.conversions.push(None);
        // Defined RXM-RAW interface fields: valid record with legacy ambiguity
        // outside signed encoder range. Damaged input would be nonfatal instead.
        let bad = conversion_test_data::legacy_ambiguity_overflow_ubx();
        let mut block = CONVERSION_INPUT.to_vec();
        block.extend(&bad);
        block.extend([0; 17]);
        let outputs = [queue, raw];
        input.forward(&outputs, &None, &block, true);
        input.forward(&outputs, &None, &[0; 19], true);
        assert_eq!(conversion_data(&receiver).concat(), CONVERSION_EXPECTED);
        let mut expected_raw = block;
        expected_raw.extend([0; 19]);
        assert_eq!(conversion_data(&raw_receiver).concat(), expected_raw);
        let status = lock(&outputs[0].status);
        let conversion = status.conversion.as_ref().unwrap();
        assert_eq!(
            conversion.stats.input_bytes,
            (CONVERSION_INPUT.len() + bad.len()) as u64
        );
        assert_eq!(conversion.discarded_input_bytes, 36);
        assert_eq!(conversion.stats.encoding_failures, 1);
        assert_eq!(
            conversion.stats.generated_bytes,
            CONVERSION_EXPECTED.len() as u64
        );
        assert!(
            conversion
                .error
                .as_ref()
                .unwrap()
                .contains("output 1 conversion failed")
        );
        assert!(conversion.error.as_ref().unwrap().contains("1004"));
        drop(status);
        let (stream, _) = test_stream();
        let mut worker = Worker::new(boxed(stream), WINDOW, input.stop.clone(), false);
        worker.status = outputs[0].status.clone();
        worker.publish();
        assert_eq!(lock(&worker.status).state, StreamState::Error);
        assert!(
            lock(&worker.status)
                .conversion
                .as_ref()
                .unwrap()
                .error
                .is_some()
        );
    }

    #[test]
    fn conversion_idle_input_does_not_emit_cycles() {
        let (stream, probe) = test_stream();
        let (output, out_probe) = test_stream();
        let clock = nmea_clock(100);
        let mut settings = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        settings.options.clock = clock.clone();
        settings.conversions = vec![Some(conversion_settings("1005(1)"))];
        let server = start_plain(settings, stream, vec![output]);
        clock.advance(5000);
        let polls = probe.empty_reads.load(Ordering::SeqCst);
        wait_until("idle polls", || {
            probe.empty_reads.load(Ordering::SeqCst) > polls + 2
        });
        assert!(out_probe.written().is_empty());
        probe.give(&[0]);
        wait_until("positive padding triggers cycle", || {
            out_probe.written_len() == 25
        });
        clock.advance(5000);
        let polls = probe.empty_reads.load(Ordering::SeqCst);
        wait_until("EOF remains silent", || {
            probe.empty_reads.load(Ordering::SeqCst) > polls + 2
        });
        let status = server.stop();
        assert_eq!(out_probe.written_len(), 25);
        assert_eq!(
            status.streams[1]
                .conversion
                .as_ref()
                .unwrap()
                .stats
                .generated_frames,
            1
        );
    }

    #[test]
    fn conversion_initial_tick_precedes_startup_and_restart_is_fresh() {
        for _ in 0..2 {
            let (mut input, probe) = test_stream();
            let (output, out_probe) = test_stream();
            let clock = nmea_clock(500);
            let advancing = clock.clone();
            input.write_hook = Some(Box::new(move |_| advancing.advance(5000)));
            probe.give(&[0]);
            let mut settings = config(INPUT_TEXT, &[OUTPUT_TEXT]);
            settings.options.clock = clock;
            settings.commands = vec![
                Some(CommandFile {
                    start: vec![Command::Hex(vec![7])],
                    ..Default::default()
                }),
                None,
            ];
            settings.conversions = vec![Some(conversion_settings("1005(1)"))];
            let server = start_plain(settings, input, vec![output]);
            wait_until("startup tick already due", || out_probe.written_len() == 25);
            let status = server.stop();
            assert_eq!(
                status.streams[1]
                    .conversion
                    .as_ref()
                    .unwrap()
                    .stats
                    .generated_frames,
                1
            );
            assert_eq!(status.streams[0].command_bytes_written, 1);
        }
    }

    #[test]
    fn conversion_command_stop_reads_keep_original_deadline() {
        let (mut input, _, clock) =
            stop_read_input([vec![0], vec![0], vec![0]], [Duration::from_millis(6); 3]);
        let (queue, receiver, _) = command_queue(8);
        conversion_route(&mut input, &queue, "1005(0.0001)");
        let mut buffer = [0; 16];
        finish_stop_commands(
            &mut input,
            std::slice::from_ref(&queue),
            &None,
            &mut buffer,
            &clock,
        );
        let stats = lock(&queue.status).conversion.as_ref().unwrap().stats;
        assert_eq!(stats.input_bytes, 2, "nonrenewing 10 ms serial read budget");
        assert_eq!(stats.generated_frames, 2);
        let old_deadline = input.stop.end.get().unwrap().unwrap();
        assert_eq!(
            old_deadline,
            clock.now() - Duration::from_millis(12) + WRITE_OUT_ROOM
        );
        let (output, probe) = collect_stop_data(&queue, &receiver, &input.stop);
        assert_eq!(probe.written_len(), 50);
        assert_eq!(lock(&output.status).bytes_written, 50);
        input.forward(std::slice::from_ref(&queue), &None, &[0; 3], false);
        let status = lock(&queue.status);
        assert_eq!(status.conversion.as_ref().unwrap().discarded_input_bytes, 3);
        assert_eq!(
            status.conversion.as_ref().unwrap().stats.generated_frames,
            2
        );
        assert_eq!(status.dropped, 0);
    }

    #[test]
    fn conversion_invalid_caller_count_makes_no_stream_calls() {
        let (input, input_probe) = test_stream();
        let (output, output_probe) = test_stream();
        let mut settings = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        settings.conversions = vec![None, Some(conversion_settings("1004"))];
        assert!(matches!(
            StreamServer::start_streams(
                settings,
                boxed(input),
                vec![boxed(output)],
                vec![None, None]
            ),
            Err(Error::ConversionCount { .. })
        ));
        for probe in [input_probe, output_probe] {
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
            assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
            assert!(probe.dropped.load(Ordering::SeqCst));
        }
    }

    #[test]
    fn conversion_reverse_logs_and_controls_bypass_forward_route() {
        let (input, input_probe) = test_stream();
        let (output, output_probe) = test_stream();
        let (raw, raw_probe) = test_stream();
        let (in_log, in_log_probe) = test_stream();
        let (out_log, out_log_probe) = test_stream();
        output_probe.give(b"RETURN");
        input_probe.give(CONVERSION_INPUT);
        let mut settings = config("file://in", &[OUTPUT_TEXT, OUTPUT_TEXT]);
        // Bound read blocks below log FIFO capacity, independent of thread progress.
        assert!(
            CONVERSION_INPUT
                .len()
                .div_ceil(settings.options.buffer_size)
                < QUEUE_BLOCKS
        );
        settings.relay_back = Some(1);
        settings.commands = vec![
            Some(CommandFile {
                start: vec![Command::Hex(vec![7])],
                stop: vec![Command::Hex(vec![8])],
                ..Default::default()
            }),
            None,
            None,
        ];
        settings.conversions = vec![Some(conversion_settings("1004,1019")), None];
        let server = StreamServer::start_streams(
            settings,
            boxed(input),
            vec![boxed(output), boxed(raw)],
            vec![Some(boxed(in_log)), Some(boxed(out_log)), None],
        )
        .unwrap();
        wait_until("converted raw logs and feedback", || {
            output_probe.written_len() == CONVERSION_EXPECTED.len()
                && raw_probe.written_len() == CONVERSION_INPUT.len()
                && in_log_probe.written_len() == CONVERSION_INPUT.len()
                && out_log_probe.written() == b"RETURN"
                && input_probe.written() == b"\x07RETURN"
        });
        let status = server.stop();
        assert_eq!(output_probe.written(), CONVERSION_EXPECTED);
        assert_eq!(raw_probe.written(), CONVERSION_INPUT);
        assert_eq!(in_log_probe.written(), CONVERSION_INPUT);
        assert_eq!(out_log_probe.written(), b"RETURN");
        assert_eq!(input_probe.written(), b"\x07RETURN\x08");
        assert_eq!(status.streams[0].bytes_written, 6);
        assert_eq!(status.streams[0].command_bytes_written, 2);
        assert_eq!(
            status.streams[1]
                .conversion
                .as_ref()
                .unwrap()
                .stats
                .input_bytes,
            CONVERSION_INPUT.len() as u64
        );
    }

    #[test]
    fn conversion_ordinary_inflight_read_after_stop_is_discarded() {
        let (mut input, probe) = test_stream();
        let (output, out_probe) = test_stream();
        let gate = Gate::closed();
        input.read_gate = Some(gate.clone());
        probe.give(&[0]);
        let mut settings = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        settings.conversions = vec![Some(conversion_settings("1005(0.0001)"))];
        let server = start_plain(settings, input, vec![output]);
        wait_until("ordinary read in flight", || {
            probe.read_calls.load(Ordering::SeqCst) > 0
        });
        let stop = server.stop.clone();
        let joining = std::thread::spawn(move || server.stop());
        wait_until("stop requested", || stop.is_set());
        gate.open();
        let status = joining.join().unwrap();
        let conversion = status.streams[1].conversion.as_ref().unwrap();
        assert_eq!(conversion.stats.input_bytes, 0);
        assert_eq!(conversion.discarded_input_bytes, 1);
        assert_eq!(conversion.stats.generated_bytes, 0);
        assert_eq!(status.streams[1].dropped, 0);
        assert_eq!(out_probe.written_len(), 0);
        assert_eq!(status.streams[0].bytes_read, 1);
    }

    #[test]
    fn conversion_expired_drain_counts_generated_size_once() {
        let (queue, receiver, mut input) = command_queue(8);
        conversion_route(&mut input, &queue, "1005(0.0001)");
        input.stop.set(
            Instant::now() - Duration::from_secs(2),
            Duration::from_secs(1),
        );
        input.forward(std::slice::from_ref(&queue), &None, &[0], true);
        let (output, probe) = collect_stop_data(&queue, &receiver, &input.stop);
        let status = lock(&output.status);
        assert_eq!(probe.written_len(), 0);
        assert_eq!(status.dropped, 25);
        assert_eq!(status.conversion.as_ref().unwrap().stats.input_bytes, 1);
        assert_eq!(
            status.conversion.as_ref().unwrap().stats.generated_bytes,
            25
        );
    }

    #[test]
    fn message_text_numbers_streams_from_zero_and_skips_empty() {
        // C `strsvrstat` prints "(%d) %s " for a non-empty message (line 780).
        let text = server_status(&[Some("a"), None, Some("b")]).message_text();
        assert_eq!(text, "(0) a (2) b ");
        let text = server_status(&[Some(""), Some("x")]).message_text();
        assert_eq!(text, "(1) x ");
    }

    const WINDOW: Duration = Duration::from_millis(2_000);

    fn ms(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    #[test]
    fn read_rate_updates_at_the_window_and_cuts() {
        // C `strread` uses `>=` (`src/stream.c` line 2939): 1000 bytes at 2000 ms are
        // 8000 bit / 2 s.
        let start = Instant::now();
        let mut counter = StreamCounter::new(start, WINDOW);
        counter.read(1000, ms(start, 1_999));
        assert_eq!(counter.read_rate, 0);
        counter.read(0, ms(start, 2_000));
        assert_eq!(counter.read_rate, 4_000);
        assert_eq!(counter.read_bytes, 1000);
        // 1 byte in the next 3000 ms: 8 / 3 = 2.67, cut to 2 (`src/stream.c` line 2941).
        counter.read(1, ms(start, 5_000));
        assert_eq!(counter.read_rate, 2);
    }

    #[test]
    fn write_rate_updates_above_the_window() {
        // C `strwrite` uses `>` (`src/stream.c` line 2989): no update at 2000 ms, one at
        // 2001 ms: 8000 / 2.001 = 3998.0.
        let start = Instant::now();
        let mut counter = StreamCounter::new(start, WINDOW);
        counter.write(1000, ms(start, 2_000));
        assert_eq!(counter.write_rate, 0);
        counter.write(0, ms(start, 2_001));
        assert_eq!(counter.write_rate, 3_998);
        assert_eq!(counter.write_bytes, 1000);
    }

    use crate::path::{Direction, parse_stream};

    fn path(text: &str) -> StreamPath {
        parse_stream(text, Direction::Input).expect("stream text").0
    }

    fn spec(text: &str) -> StreamSpec {
        StreamSpec::new(path(text))
    }

    fn config(input: &str, outputs: &[&str]) -> ServerConfig {
        ServerConfig::new(spec(input), outputs.iter().map(|o| spec(o)).collect())
    }

    #[test]
    fn nmea_config_cycle_and_finite_rules() {
        let mut config = config("tcpcli://127.0.0.1:2101", &["file://a"]);
        assert_eq!(config.nmea, None);
        for (cycle, expected) in [
            (Duration::ZERO, None),
            (Duration::from_nanos(1), Some(1000)),
            (Duration::from_millis(1), Some(1000)),
            (Duration::from_millis(500), Some(1000)),
            (Duration::from_millis(999), Some(1000)),
            (Duration::from_millis(1000), Some(1000)),
            (Duration::from_millis(10000), Some(10000)),
            (Duration::from_millis(i32::MAX as u64), Some(i32::MAX)),
        ] {
            let request = NmeaRequest {
                position_ecef: [0.0; 3],
                cycle,
            };
            assert_eq!(request.checked().unwrap().map(|(ms, _)| ms), expected);
            config.nmea = Some(request);
            config.check().unwrap();
        }
        for cycle in [
            Duration::from_secs(1) + Duration::from_nanos(1),
            Duration::from_millis(i32::MAX as u64 + 1),
            Duration::MAX,
        ] {
            config.nmea.as_mut().unwrap().cycle = cycle;
            assert!(matches!(
                config.check(),
                Err(Error::InvalidNmeaRequest { field: "cycle", .. })
            ));
        }
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX] {
            for slot in 0..3 {
                let mut position_ecef = [0.0; 3];
                position_ecef[slot] = value;
                config.nmea = Some(NmeaRequest {
                    position_ecef,
                    cycle: NMEA_MIN_CYCLE,
                });
                let error = config.check().unwrap_err();
                assert!(matches!(
                    error,
                    Error::InvalidNmeaRequest {
                        field: "position",
                        ..
                    }
                ));
                assert_eq!(
                    error.to_string(),
                    "NMEA request position: ECEF and geodetic values must be finite"
                );
                config.nmea.as_mut().unwrap().cycle = Duration::ZERO;
                config.check().unwrap();
            }
        }
    }

    #[test]
    fn check_gives_each_variant() {
        let tcp = "tcpcli://127.0.0.1:2101";
        assert!(config(tcp, &["file://a"]).check().is_ok());
        assert!(matches!(
            config(tcp, &[]).check(),
            Err(Error::OutputCount(0))
        ));
        let five = ["file://a"; 5];
        assert!(matches!(
            config(tcp, &five).check(),
            Err(Error::OutputCount(5))
        ));
        for (number, expected) in [(0, 0), (3, 3)] {
            let mut two = config(tcp, &["file://a", "file://b"]);
            two.relay_back = Some(number);
            assert!(matches!(two.check(), Err(Error::RelayBack(n)) if n == expected));
        }
        let mut with_log = config("file://in", &["file://a"]);
        with_log.input.log = Some(path("file://log"));
        assert!(matches!(with_log.check(), Err(Error::LogNotAllowed(0))));
        let mut stdio = config(tcp, &[""]);
        stdio.outputs[0].log = Some(path("file://log"));
        assert!(matches!(stdio.check(), Err(Error::LogNotAllowed(1))));
        let mut not_file = config(tcp, &["file://a"]);
        not_file.input.log = Some(path("tcpsvr://:2101"));
        assert!(matches!(not_file.check(), Err(Error::LogPath(0))));
    }

    #[test]
    fn output_path_check_follows_the_input_kind() {
        // Two files clash on the path alone, whatever the `::` options.
        assert!(output_is_input(&path("file://a"), &path("file://a::S=1")));
        assert!(!output_is_input(&path("file://a"), &path("file://b")));
        // Standard input: no check, also for standard output.
        assert!(!output_is_input(&path(""), &path("")));
        // Other kinds: the whole typed path.
        let tcp = path("tcpcli://127.0.0.1:2101");
        assert!(output_is_input(&tcp, &tcp.clone()));
        assert!(!output_is_input(&tcp, &path("tcpcli://127.0.0.1:2102")));
    }

    use crate::stream::test_support::{Temp, copy_replay_files, manual_start, stream_testdata};

    /// The text of `name` in the folder of `dir`.
    fn text(dir: &Temp, name: &str) -> String {
        dir.0.join(name).to_str().expect("path text").to_owned()
    }

    fn start_error(config: ServerConfig) -> Error {
        match StreamServer::start(config) {
            Ok(_) => panic!("start must fail"),
            Err(error) => error,
        }
    }

    #[test]
    fn check_makes_no_file() {
        let dir = Temp::new("check");
        std::fs::create_dir_all(&dir.0).expect("make the test folder");
        let mut config = config("tcpcli://127.0.0.1:2101", &["tcpcli://127.0.0.1:2102"]);
        config.outputs[0].log = Some(path(&text(&dir, "log")));
        config.check().expect("a valid configuration");
        config.input.log = Some(path("tcpsvr://:2101"));
        assert!(matches!(config.check(), Err(Error::LogPath(0))));
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[test]
    fn output_that_is_the_input_is_an_error_before_its_open() {
        let dir = Temp::new("same");
        std::fs::create_dir_all(&dir.0).expect("make the test folder");
        let input = text(&dir, "a");
        std::fs::write(&input, b"x").expect("make the input");
        let same = format!("{input}::S=1");
        assert!(matches!(
            start_error(config(&input, &[&same])),
            Error::OutputPath(1)
        ));
    }

    // C compares the text of each output with the input text (`src/streamsvr.c` lines
    // 676-678), also for paths that the file compare leaves out.
    #[test]
    fn output_with_the_input_text_is_refused_for_any_kind() {
        let tcp = "tcpcli://127.0.0.1:2101";
        assert!(matches!(
            start_error(config(tcp, &[tcp])),
            Error::OutputPath(1)
        ));
        #[cfg(unix)]
        assert!(matches!(
            start_error(config("/dev/null", &["/dev/null"])),
            Error::OutputPath(1)
        ));
    }

    // The input opens first (C `strsvrstart`, `src/streamsvr.c` lines 675 and 691-695),
    // so a missing input is an open error and no output is made.
    #[test]
    fn missing_input_is_an_open_error_before_any_output_open() {
        let dir = Temp::new("missing");
        std::fs::create_dir_all(&dir.0).expect("make the test folder");
        let input = text(&dir, "missing");
        let output = text(&dir, "out");
        assert!(matches!(
            start_error(config(&input, &[&output])),
            Error::Open { .. }
        ));
        assert!(!dir.0.join("out").exists());
    }

    #[test]
    fn log_that_cannot_open_is_an_open_error() {
        let dir = Temp::new("log");
        std::fs::create_dir_all(&dir.0).expect("make the test folder");
        let folder = text(&dir, "folder");
        std::fs::create_dir(&folder).expect("make the folder");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().expect("address").port();
        let mut config = config(&format!("tcpcli://127.0.0.1:{port}"), &[&text(&dir, "out")]);
        config.input.log = Some(path(&folder));
        assert!(matches!(start_error(config), Error::Open { .. }));
    }

    use crate::clock::Clock;

    const TCP_INPUT: &str = "tcpcli://127.0.0.1:2101";

    /// A test folder that exists and is empty.
    fn fresh(name: &str) -> Temp {
        let dir = Temp::new(name);
        let _ = std::fs::remove_dir_all(&dir.0);
        std::fs::create_dir_all(&dir.0).expect("make the test folder");
        dir
    }

    fn file_count(dir: &Temp) -> usize {
        std::fs::read_dir(&dir.0).expect("read the folder").count()
    }

    /// `config` with a manual clock at the UTC time `utc`.
    fn with_clock(mut config: ServerConfig, utc: Time) -> ServerConfig {
        config.options.clock = Clock::manual(utc, 0);
        config
    }

    /// Asserts that `error` is `SameFile` with these roles and, when given, this name.
    fn assert_same_file(error: Error, roles: (FileRole, FileRole), name: Option<&str>) {
        match error {
            Error::SameFile {
                first,
                second,
                path,
            } => {
                assert_eq!((first, second), roles);
                if let Some(name) = name {
                    assert_eq!(path, name);
                }
            }
            other => panic!("wrong error: {other}"),
        }
    }

    // C replaces the time keywords of each name at its open (`src/stream.c` lines 613
    // and 733). The names come out equal here: `%Y` is 2008 at GPS 2008-05-26 06:30.
    #[test]
    fn keyword_names_that_meet_are_refused() {
        let gps = Time::from_calendar([2008.0, 5.0, 26.0, 6.0, 30.0, 0.0]).expect("time");
        let dir = fresh("keyword-names");
        let (first, second) = (text(&dir, "o_%Y.ubx"), text(&dir, "o_2008.ubx"));
        let two = with_clock(config(TCP_INPUT, &[&first, &second]), gps.gps_to_utc());
        assert_same_file(
            start_error(two),
            (FileRole::Stream(1), FileRole::Stream(2)),
            Some(&second),
        );
        assert_eq!(file_count(&dir), 0);
        let input = text(&dir, "i_2008.ubx");
        std::fs::write(&input, [1, 2, 3]).expect("make the input");
        let replay = config(&text(&dir, "i_%Y.ubx"), &[&input]);
        let replay = with_clock(replay, gps.gps_to_utc());
        assert!(matches!(start_error(replay), Error::OutputPath(1)));
        assert_eq!(std::fs::read(&input).expect("input"), [1, 2, 3]);
    }

    // C takes the start time of the tag header of an input with `::T` for the outputs
    // (`src/stream.c` lines 653 and 733): the header of the stored file starts at GPST
    // 2008/05/26 05:59:24.599 (`testdata/reference/commands.txt`, section 21: the header
    // start, and run f2, whose first output is `swap_055924.ubx`). The clock time gives
    // other names.
    #[test]
    fn replay_header_time_names_the_outputs() {
        let utc = Time::from_calendar([2026.0, 12.0, 16.0, 0.0, 0.0, 0.0]).expect("time");
        let dir = fresh("header-time");
        let data = stream_testdata("ubx_20080526.ubx");
        let input = format!("{}::T", data.to_str().expect("path text"));
        let (first, second) = (text(&dir, "s_%h%M%S.ubx"), text(&dir, "s_055924.ubx"));
        let two = with_clock(config(&input, &[&first, &second]), utc);
        assert_same_file(
            start_error(two),
            (FileRole::Stream(1), FileRole::Stream(2)),
            None,
        );
        assert_eq!(file_count(&dir), 0);
    }

    // C makes `<name>.tag` of an output or log with `::T` and removes it without
    // (`src/stream.c` lines 628-674).
    #[test]
    fn tag_file_names_are_checked() {
        let dir = fresh("tag-names");
        let tag = |name: &str| text(&dir, name);
        let streams = (FileRole::StreamTag(1), FileRole::Stream(2));
        let error = start_error(config(
            TCP_INPUT,
            &[&format!("{}::T", tag("a.ubx")), &tag("a.ubx.tag")],
        ));
        assert_eq!(
            error.to_string(),
            format!(
                "same file for time tag file of output 1 and output 2: {}",
                tag("a.ubx.tag")
            )
        );
        assert_same_file(error, streams, Some(&tag("a.ubx.tag")));
        let error = start_error(config(
            TCP_INPUT,
            &[&tag("e.ubx.tag"), &format!("{}::T", tag("e.ubx"))],
        ));
        assert_same_file(error, (FileRole::Stream(1), FileRole::StreamTag(2)), None);
        assert_eq!(file_count(&dir), 0);
        copy_replay_files(&dir, "ubx_20080526.ubx", "in.ubx");
        let before = std::fs::read(tag("in.ubx.tag")).expect("tag file");
        let replay = format!("{}::T", tag("in.ubx"));
        let error = start_error(config(&replay, &[&tag("in.ubx.tag")]));
        assert_same_file(error, (FileRole::StreamTag(0), FileRole::Stream(1)), None);
        assert_eq!(std::fs::read(tag("in.ubx.tag")).expect("tag file"), before);
        let mut logged = config(TCP_INPUT, &[&tag("l.log.tag"), "tcpcli://127.0.0.1:2102"]);
        logged.outputs[1].log = Some(path(&tag("l.log")));
        let error = start_error(logged);
        assert_eq!(
            error.to_string(),
            format!(
                "same file for output 1 and time tag file of output 2 log: {}",
                tag("l.log.tag")
            )
        );
        assert_same_file(error, (FileRole::Stream(1), FileRole::LogTag(2)), None);
    }

    // The old `.tag` file of an output without `::T` is removed at its open, so it
    // clashes only with files opened before it (`src/stream.c` lines 619-621 and
    // 669-674; `src/streamsvr.c` lines 675-701).
    #[test]
    fn removal_clashes_only_with_files_opened_before() {
        let dir = fresh("removal");
        let name = |name: &str| text(&dir, name);
        std::fs::write(name("in.bin"), [1, 2, 3]).expect("make the input");
        let ok = config(&name("in.bin"), &[&name("b.ubx"), &name("b.ubx.tag")]);
        let server = StreamServer::start(ok).expect("start");
        let held = |file: &str| std::fs::read(name(file)).is_ok_and(|bytes| bytes.len() == 3);
        wait_until("both outputs hold the input", || {
            held("b.ubx") && held("b.ubx.tag")
        });
        let _ = server.stop();
        for file in ["b.ubx", "b.ubx.tag"] {
            assert_eq!(std::fs::read(name(file)).expect("output"), [1, 2, 3]);
        }
        let reverse = config(&name("in.bin"), &[&name("d.ubx.tag"), &name("d.ubx")]);
        let error = start_error(reverse);
        assert_same_file(error, (FileRole::Stream(1), FileRole::StreamTag(2)), None);
        assert!(!dir.0.join("d.ubx").exists() && !dir.0.join("d.ubx.tag").exists());
        std::fs::write(name("c.ubx.tag"), [1, 2, 3]).expect("make the input");
        let input_case = config(&name("c.ubx.tag"), &[&name("c.ubx")]);
        let error = start_error(input_case);
        assert_same_file(error, (FileRole::Stream(0), FileRole::StreamTag(1)), None);
        assert_eq!(std::fs::read(name("c.ubx.tag")).expect("input"), [1, 2, 3]);
        assert!(!dir.0.join("c.ubx").exists());
    }

    // The input takes the clock time for its own name (`src/stream.c` lines 613 and
    // 733), also with `::T`; a log takes the header time of an input with `::T` as the
    // outputs do (lines 653 and 733). Names as in the replay test above.
    #[test]
    fn each_role_takes_its_time() {
        let utc = Time::from_calendar([2026.0, 12.0, 16.0, 0.0, 0.0, 0.0]).expect("time");
        let dir = fresh("role-times");
        copy_replay_files(&dir, "ubx_20080526.ubx", "r_2026.ubx");
        let before = std::fs::read(text(&dir, "r_2026.ubx")).expect("log");
        let input = format!("{}::T", text(&dir, "r_%Y.ubx"));
        let own = with_clock(config(&input, &[&text(&dir, "r_2026.ubx")]), utc);
        assert!(matches!(start_error(own), Error::OutputPath(1)));
        assert_eq!(
            std::fs::read(text(&dir, "r_2026.ubx")).expect("log"),
            before
        );
        let empty = fresh("role-times-log");
        let data = stream_testdata("ubx_20080526.ubx");
        let input = format!("{}::T", data.to_str().expect("path text"));
        let mut logged = config(
            &input,
            &["tcpcli://127.0.0.1:2102", &text(&empty, "l_055924.log")],
        );
        logged.outputs[0].log = Some(path(&text(&empty, "l_%h%M%S.log")));
        let error = start_error(with_clock(logged, utc));
        assert_same_file(error, (FileRole::Stream(2), FileRole::Log(1)), None);
        assert_eq!(file_count(&empty), 0);
    }

    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// Longest time a test waits for a state (start value, untested).
    const TIMEOUT: Duration = Duration::from_secs(10);

    /// Longest wait of a call at a closed gate: above every wait of a test before it
    /// opens the gate, also on a loaded runner that stops a test for seconds.
    const GATE_LIMIT: Duration = Duration::from_secs(30);

    /// Write-out time of a test that wants every queued block written: far above the
    /// time the test streams need, also on a loaded runner that stops a test for
    /// seconds.
    const WRITE_OUT_ROOM: Duration = Duration::from_secs(60);

    /// Waits until `condition` holds; fails after `TIMEOUT`.
    fn wait_until(what: &str, condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < TIMEOUT, "timeout: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// What a test stream saw and what it gives; shared with the test.
    #[derive(Default)]
    struct Probe {
        to_read: Mutex<VecDeque<Vec<u8>>>,
        written: Mutex<Vec<u8>>,
        write_calls: AtomicUsize,
        read_calls: AtomicUsize,
        read_sizes: Mutex<Vec<usize>>,
        dropped: AtomicBool,
        /// Reads that gave data, and reads that gave 0 bytes; both change under the
        /// lock of `to_read`.
        blocks_read: AtomicUsize,
        empty_reads: AtomicUsize,
        /// One letter for each call, in order: `w` at the entry of `write`, `r` at the
        /// entry of `read`.
        events: Mutex<String>,
        /// State that `state()` gives when it is set.
        state: Mutex<Option<StreamState>>,
        /// `message()` waits while this is set, and counts each wait in
        /// `message_waits`.
        message_hold: AtomicBool,
        message_waits: AtomicUsize,
        /// `state()` panics while this is set.
        panic_state: AtomicBool,
    }

    impl Probe {
        fn give(&self, bytes: &[u8]) {
            self.to_read.lock().unwrap().push_back(bytes.to_vec());
        }

        /// Gives all `blocks` under one lock, and gives the count of empty reads at
        /// that moment. The reading thread has taken them all when `empty_reads` is
        /// above it: it reads until 0 and gives each block on first.
        fn give_all(&self, blocks: impl IntoIterator<Item = Vec<u8>>) -> usize {
            let mut queue = self.to_read.lock().unwrap();
            queue.extend(blocks);
            self.empty_reads.load(Ordering::SeqCst)
        }

        fn events(&self) -> String {
            self.events.lock().unwrap().clone()
        }

        fn written(&self) -> Vec<u8> {
            self.written.lock().unwrap().clone()
        }

        fn written_len(&self) -> usize {
            self.written.lock().unwrap().len()
        }
    }

    /// How much of a block a test stream takes in `write`.
    #[derive(Clone, Copy)]
    enum Take {
        All,
        Nothing,
        Half,
    }

    type WriteHook = Box<dyn FnMut(&[u8]) + Send>;

    struct TestStream {
        probe: Arc<Probe>,
        state: StreamState,
        message: Option<String>,
        take: Take,
        takes: VecDeque<Take>,
        write_hook: Option<WriteHook>,
        fail_write: bool,
        /// `write` call number `k` and later panic.
        panic_from: Option<usize>,
        /// `write` call number `k` and later wait until the gate is open.
        gate: Option<(usize, Arc<Gate>)>,
        /// Each `read` waits until the gate is open.
        read_gate: Option<Arc<Gate>>,
        serial_stop_read: bool,
        read_clock: Option<(StopReadClock, VecDeque<Duration>)>,
        fail_read_from: Option<usize>,
        close_after_read: Option<usize>,
    }

    /// A gate that a test holds closed to make `write` wait.
    struct Gate {
        open: Mutex<bool>,
        changed: std::sync::Condvar,
    }

    impl Gate {
        fn closed() -> Arc<Gate> {
            Arc::new(Gate {
                open: Mutex::new(false),
                changed: std::sync::Condvar::new(),
            })
        }

        fn open(&self) {
            *self.open.lock().unwrap() = true;
            self.changed.notify_all();
        }

        /// Waits until the gate is open, at most `GATE_LIMIT`.
        fn pass(&self) {
            let mut open = self.open.lock().unwrap();
            let start = Instant::now();
            while !*open && start.elapsed() < GATE_LIMIT {
                open = self.changed.wait_timeout(open, GATE_LIMIT).unwrap().0;
            }
        }
    }

    impl Drop for TestStream {
        fn drop(&mut self) {
            self.probe.dropped.store(true, Ordering::SeqCst);
        }
    }

    impl ByteStream for TestStream {
        fn supports_serial_stop_read(&self) -> bool {
            self.serial_stop_read
        }

        fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
            let call = self.probe.read_calls.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some((clock, steps)) = &mut self.read_clock {
                clock.advance(steps.pop_front().unwrap_or_default());
            }
            if self.fail_read_from.is_some_and(|first| call >= first) {
                return Err(std::io::Error::other("test read failure").into());
            }
            if self.close_after_read.is_some_and(|last| call >= last) {
                *self.probe.state.lock().unwrap() = Some(StreamState::Closed);
            }
            self.probe.events.lock().unwrap().push('r');
            self.probe.read_sizes.lock().unwrap().push(buffer.len());
            if let Some(gate) = &self.read_gate {
                gate.pass();
            }
            let mut queue = self.probe.to_read.lock().unwrap();
            let Some(mut block) = queue.pop_front() else {
                self.probe.empty_reads.fetch_add(1, Ordering::SeqCst);
                return Ok(0);
            };
            self.probe.blocks_read.fetch_add(1, Ordering::SeqCst);
            let count = block.len().min(buffer.len());
            buffer[..count].copy_from_slice(&block[..count]);
            if count < block.len() {
                queue.push_front(block.split_off(count));
            }
            Ok(count)
        }

        fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
            let call = self.probe.write_calls.fetch_add(1, Ordering::SeqCst) + 1;
            self.probe.events.lock().unwrap().push('w');
            if let Some(hook) = &mut self.write_hook {
                hook(bytes);
            }
            if let Some((first, gate)) = &self.gate
                && call >= *first
            {
                gate.pass();
            }
            assert!(
                self.panic_from.is_none_or(|first| call < first),
                "test panic in write"
            );
            if self.fail_write {
                return Err(Error::Io(std::io::Error::other("test failure")));
            }
            let count = match self.takes.pop_front().unwrap_or(self.take) {
                Take::All => bytes.len(),
                Take::Nothing => 0,
                Take::Half => bytes.len() / 2,
            };
            self.probe.written.lock().unwrap().extend(&bytes[..count]);
            Ok(count)
        }

        fn state(&self) -> StreamState {
            assert!(
                !self.probe.panic_state.load(Ordering::SeqCst),
                "test panic in state"
            );
            (*self.probe.state.lock().unwrap()).unwrap_or(self.state)
        }

        fn message(&self) -> Option<String> {
            let probe = &self.probe;
            if probe.message_hold.load(Ordering::SeqCst) {
                probe.message_waits.fetch_add(1, Ordering::SeqCst);
                let start = Instant::now();
                while probe.message_hold.load(Ordering::SeqCst) && start.elapsed() < TIMEOUT {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            self.message.clone()
        }
    }

    /// A test stream that takes all bytes, in state `Connected`, and its probe.
    fn test_stream() -> (TestStream, Arc<Probe>) {
        let probe = Arc::new(Probe::default());
        let stream = TestStream {
            probe: Arc::clone(&probe),
            state: StreamState::Connected,
            message: None,
            take: Take::All,
            takes: VecDeque::new(),
            write_hook: None,
            fail_write: false,
            panic_from: None,
            gate: None,
            read_gate: None,
            serial_stop_read: false,
            read_clock: None,
            fail_read_from: None,
            close_after_read: None,
        };
        (stream, probe)
    }

    fn boxed(stream: TestStream) -> Box<dyn ByteStream> {
        Box::new(stream)
    }

    fn nmea_settings(cycle: Duration) -> NmeaRequest {
        NmeaRequest {
            position_ecef: [rtklib2_core::consts::RE_WGS84, 0.0, 0.0],
            cycle,
        }
    }

    fn nmea_clock(tick: u32) -> Clock {
        Clock::manual(
            Time::from_calendar([2026.0, 12.0, 18.0, 12.0, 34.0, 56.0]).unwrap(),
            tick,
        )
    }

    fn set_nmea(worker: &mut Worker, clock: Clock, cycle: Duration) {
        worker.nmea = NmeaState::new(&nmea_settings(cycle), clock).unwrap();
        worker.nmea.as_mut().unwrap().start();
    }

    #[test]
    fn nmea_control_counts_short_zero_and_error() {
        // Made-up writer faults: each request owns one attempt, never a tail retry.
        for take in [Take::All, Take::Nothing, Take::Half] {
            let (mut stream, probe) = test_stream();
            stream.takes = [take, Take::All].into();
            let mut worker =
                Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
            let clock = nmea_clock(0);
            set_nmea(&mut worker, clock.clone(), NMEA_MIN_CYCLE);
            worker.request(Some(0));
            let length = gga(&GgaFix::new(
                clock.now().to_calendar(),
                0.0,
                0.0,
                0.0,
                1,
                10,
            ))
            .len() as u64;
            let written = probe.written_len() as u64;
            let status = lock(&worker.status).clone();
            assert_eq!(status.command_bytes_written, written);
            assert_eq!(
                status.command_bytes_written + status.command_bytes_dropped,
                length
            );
            assert_eq!(
                (status.bytes_written, status.dropped, status.rate_bps),
                (0, 0, 0)
            );
            assert!(worker.failed.is_none() && status.command_error.is_none());
            let text = ServerStatus {
                streams: vec![status],
                logs: vec![None],
            }
            .message_text();
            assert_eq!(text.contains("control bytes dropped:"), written != length);
            worker.request(Some(1));
            assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
            clock.advance(1000);
            worker.request(Some(1000));
            assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
            let status = lock(&worker.status);
            assert_eq!(status.command_bytes_written, written + length);
            assert_eq!(
                status.command_bytes_written + status.command_bytes_dropped,
                2 * length
            );
        }
        for panic in [false, true] {
            let (mut stream, probe) = test_stream();
            stream.fail_write = !panic;
            stream.panic_from = panic.then_some(1);
            let mut worker =
                Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
            let clock = nmea_clock(0);
            set_nmea(&mut worker, clock.clone(), NMEA_MIN_CYCLE);
            worker.request(Some(0));
            let first = worker.failed.clone();
            assert!(first.is_some());
            let length = lock(&worker.status).command_bytes_dropped;
            assert!(length > 0);
            worker.request(Some(1000));
            assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
            assert_eq!(worker.failed, first);
            assert_eq!(lock(&worker.status).command_bytes_dropped, 2 * length);
            assert!(lock(&worker.status).command_error.is_some());
        }
    }

    #[test]
    fn nmea_stops_without_an_extra_request() {
        let (input, probe) = test_stream();
        let stop = Arc::new(StopSignal::default());
        let mut worker = Worker::new(boxed(input), WINDOW, stop.clone(), true);
        set_nmea(&mut worker, nmea_clock(0), NMEA_MIN_CYCLE);
        stop.set(Instant::now(), WRITE_OUT_ROOM);
        let end = *stop.end.get().unwrap();
        worker.request(Some(0));
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
        assert_eq!(lock(&worker.status).command_bytes_dropped, 0);
        assert_eq!(
            worker.nmea.as_ref().unwrap().last_tick,
            0u32.wrapping_sub(1000)
        );
        assert_eq!(*stop.end.get().unwrap(), end);
    }

    #[test]
    fn nmea_follows_periodic_and_uses_send_time() {
        let clock = nmea_clock(0);
        let order = Arc::new(Mutex::new(Vec::new()));
        let (mut input, _) = test_stream();
        let (mut output, _) = test_stream();
        for (stream, advance) in [(&mut input, 0), (&mut output, 2500)] {
            let order = Arc::clone(&order);
            let clock = clock.clone();
            stream.write_hook = Some(Box::new(move |bytes| {
                order.lock().unwrap().push(bytes.to_vec());
                clock.advance(advance);
            }));
        }
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.nmea = Some(nmea_settings(NMEA_MIN_CYCLE));
        config.options.clock = clock;
        config.commands = ["I", "O"]
            .map(|text| {
                Some(CommandFile {
                    periodic: vec![(Command::Text(text.into()), NMEA_MIN_CYCLE)],
                    ..CommandFile::default()
                })
            })
            .into();
        let server = StreamServer::start_streams(
            config,
            boxed(input),
            vec![boxed(output)],
            vec![None, None],
        )
        .unwrap();
        wait_until("ordered request", || order.lock().unwrap().len() >= 3);
        let _ = server.stop();
        let order = order.lock().unwrap();
        assert_eq!(&order[..2], &[b"I\r\n".to_vec(), b"O\r\n".to_vec()]);
        assert!(order[2].starts_with(b"$GPGGA,123458.50,"));

        // Fake WAIT moves UTC during a batch, after phase tick capture.
        let (stream, probe) = test_stream();
        let mut worker = Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
        let clock = nmea_clock(0);
        set_nmea(&mut worker, clock.clone(), NMEA_MIN_CYCLE);
        let tick = clock.tick();
        assert!(worker.command(
            &[Command::Wait(Duration::from_secs(2)), Command::Hex(vec![7])],
            |wait| {
                clock.advance(wait.as_millis() as u64);
                Ok(())
            }
        ));
        worker.request(Some(tick));
        assert!(probe.written()[1..].starts_with(b"$GPGGA,123458.00,"));
        assert_eq!(worker.nmea.as_ref().unwrap().last_tick, tick);
    }

    #[test]
    fn nmea_schedule_follows_c_ticks() {
        // Made-up ticks; C initial bias and signed predicate, streamsvr.c:501,545.
        for (start, cycle, phases) in [
            (
                0,
                1000,
                vec![
                    (0, true),
                    (999, false),
                    (1000, true),
                    (1010, false),
                    (2033, true),
                    (7000, true),
                    (7001, false),
                ],
            ),
            (
                2000,
                10000,
                vec![
                    (2000, false),
                    (10999, false),
                    (11000, true),
                    (20999, false),
                    (21000, true),
                ],
            ),
            (
                u32::MAX - 499,
                1000,
                vec![
                    (u32::MAX - 499, true),
                    (499, false),
                    (500, true),
                    (499, false),
                    (500u32.wrapping_add(1 << 31), false),
                    (1500, true),
                ],
            ),
        ] {
            let mut request = NmeaState::new(
                &nmea_settings(Duration::from_millis(cycle)),
                nmea_clock(start),
            )
            .unwrap()
            .unwrap();
            request.start();
            for (tick, expected) in phases {
                assert_eq!(
                    request.sentence(tick).is_some(),
                    expected,
                    "start {start}, cycle {cycle}, tick {tick}"
                );
                if expected {
                    assert_eq!(request.last_tick, tick);
                }
            }
        }
        let clock = nmea_clock(0);
        let mut request = NmeaState::new(&nmea_settings(NMEA_MIN_CYCLE), clock.clone())
            .unwrap()
            .unwrap();
        request.start();
        assert!(request.sentence(0).is_some());
        clock.set(clock.now() + 3600.0);
        assert_eq!(clock.tick(), 0);
        assert!(request.sentence(clock.tick()).is_none());
        clock.advance(1000);
        let line = request.sentence(clock.tick()).unwrap();
        assert!(line.starts_with("$GPGGA,133457.00,"), "{line}");
    }

    #[test]
    fn nmea_request_has_c_fields_through_start_streams() {
        // Composition with the separately C-checked writer; no independent C vector.
        let clock = nmea_clock(42);
        let position = [-31.8f64.to_radians(), -130.4f64.to_radians(), 123.5];
        let ecef = rtklib2_core::coord::geodetic_to_ecef(&position);
        let (input, probe) = test_stream();
        let (output, out_probe) = test_stream();
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.options.clock = clock.clone();
        config.nmea = Some(NmeaRequest {
            position_ecef: ecef,
            cycle: NMEA_MIN_CYCLE,
        });
        let server = StreamServer::start_streams(
            config,
            boxed(input),
            vec![boxed(output)],
            vec![None, None],
        )
        .unwrap();
        let derived = ecef_to_geodetic(&ecef);
        let expected = gga(&GgaFix::new(
            clock.now().to_calendar(),
            derived[0].to_degrees(),
            derived[1].to_degrees(),
            derived[2],
            1,
            10,
        ));
        wait_until("first GGA", || probe.written_len() >= expected.len());
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
        assert_eq!(probe.written(), expected.as_bytes());
        assert!(expected.starts_with("$GPGGA,123456.00,"));
        assert!(
            expected.contains(",S,")
                && expected.contains(",W,1,10,1.0,123.500,M,0.000,M,0.0,0000*")
        );
        assert_eq!(expected.matches("\r\n").count(), 1);
        clock.advance(1000);
        wait_until("second GGA", || probe.written_len() > expected.len());
        let status = server.stop();
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
        assert!(
            probe
                .written()
                .windows(17)
                .any(|s| s == b"$GPGGA,123457.00,")
        );
        assert_eq!(
            status.streams[0].command_bytes_written,
            probe.written_len() as u64
        );
        assert_eq!(status.streams[0].bytes_written, 0);
        assert_eq!(status.streams[1].bytes_written, 0);
        assert!(out_probe.written().is_empty());
    }

    #[test]
    fn nmea_startup_bias_begins_after_start_actions() {
        let clock = nmea_clock(0);
        let (mut input, probe) = test_stream();
        let advanced = clock.clone();
        input.write_hook = Some(Box::new(move |bytes| {
            if bytes == b"START\r\n" {
                advanced.advance(5000);
            }
        }));
        let (output, _) = test_stream();
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.options.clock = clock.clone();
        config.nmea = Some(nmea_settings(Duration::from_secs(10)));
        config.commands = vec![
            Some(CommandFile {
                start: vec![Command::Text("START".into())],
                ..CommandFile::default()
            }),
            None,
        ];
        let server = StreamServer::start_streams(
            config,
            boxed(input),
            vec![boxed(output)],
            vec![None, None],
        )
        .unwrap();
        wait_until("first input phase", || {
            probe.empty_reads.load(Ordering::SeqCst) > 0
        });
        assert_eq!(clock.tick(), 5000);
        clock.advance(8999);
        let before = probe.empty_reads.load(Ordering::SeqCst);
        wait_until("phase before request boundary", || {
            probe.empty_reads.load(Ordering::SeqCst) > before
        });
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
        clock.advance(1);
        wait_until("biased request boundary", || {
            probe.write_calls.load(Ordering::SeqCst) == 3
        });
        let _ = server.stop();
        assert!(probe.written().starts_with(b"START\r\n$GPGGA,123510.00,"));
    }

    #[test]
    fn nmea_invalid_caller_config_makes_no_stream_calls() {
        let (input, probe) = test_stream();
        let (output, out_probe) = test_stream();
        probe.panic_state.store(true, Ordering::SeqCst);
        out_probe.panic_state.store(true, Ordering::SeqCst);
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.nmea = Some(NmeaRequest {
            position_ecef: [f64::NAN; 3],
            cycle: NMEA_MIN_CYCLE,
        });
        assert!(matches!(
            StreamServer::start_streams(
                config,
                boxed(input),
                vec![boxed(output)],
                vec![None, None]
            ),
            Err(Error::InvalidNmeaRequest { .. })
        ));
        for probe in [probe, out_probe] {
            assert!(probe.dropped.load(Ordering::SeqCst));
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
            assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn nmea_inflight_stop_keeps_deadline_and_sends_only_stop_afterward() {
        let (mut input, probe) = test_stream();
        let gate = Gate::closed();
        input.gate = Some((1, gate.clone()));
        let (output, _) = test_stream();
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.nmea = Some(nmea_settings(NMEA_MIN_CYCLE));
        config.options.clock = nmea_clock(0);
        config.commands = vec![
            Some(CommandFile {
                stop: vec![Command::Hex(vec![7])],
                ..CommandFile::default()
            }),
            None,
        ];
        let server = StreamServer::start_streams(
            config,
            boxed(input),
            vec![boxed(output)],
            vec![None, None],
        )
        .unwrap();
        wait_until("in-flight GGA", || {
            probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let stop = server.stop.clone();
        let stopped = std::thread::spawn(move || server.stop());
        wait_until("stop during GGA write", || stop.is_set());
        let end = *stop.end.get().unwrap();
        gate.open();
        let status = stopped.join().unwrap();
        assert_eq!(*stop.end.get().unwrap(), end);
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
        let written = probe.written();
        assert!(written.starts_with(b"$GPGGA,123456.00,") && written.ends_with(b"\r\n\x07"));
        assert_eq!(
            status.streams[0].command_bytes_written,
            written.len() as u64
        );
        assert_eq!(status.streams[0].command_bytes_dropped, 0);
    }

    const INPUT_TEXT: &str = "tcpcli://127.0.0.1:2101";
    const OUTPUT_TEXT: &str = "tcpcli://127.0.0.1:2102";

    #[test]
    fn logs_and_relay_back_follow_the_c_loop() {
        // C (`src/streamsvr.c`): input bytes go to the input log (line 519); bytes read
        // back from output 2 go to the log of output 2 (line 537) and, for relay back 2,
        // to the input (lines 533-534).
        let input_bytes: Vec<u8> = (0..3000u32).map(|i| i as u8).collect();
        let back_bytes = vec![7u8; 1500];
        for relay_back in [Some(2), Some(1)] {
            let (input, input_probe) = test_stream();
            let (input_log, input_log_probe) = test_stream();
            let (out1, _) = test_stream();
            let (out2, out2_probe) = test_stream();
            let (out2_log, out2_log_probe) = test_stream();
            input_probe.give(&input_bytes);
            out2_probe.give(&back_bytes);
            let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
            config.relay_back = relay_back;
            let logs = vec![Some(boxed(input_log)), None, Some(boxed(out2_log))];
            let server = StreamServer::start_streams(
                config,
                boxed(input),
                vec![boxed(out1), boxed(out2)],
                logs,
            )
            .expect("start");
            wait_until("input log", || input_log_probe.written() == input_bytes);
            wait_until("output 2 log", || out2_log_probe.written() == back_bytes);
            if relay_back == Some(2) {
                wait_until("relay back", || input_probe.written() == back_bytes);
            } else {
                // Two more input cycles: a relay block would have been written.
                let calls = input_probe.read_calls.load(Ordering::SeqCst);
                wait_until("input cycles", || {
                    input_probe.read_calls.load(Ordering::SeqCst) >= calls + 2
                });
                assert!(input_probe.written().is_empty());
            }
            let status = server.stop();
            assert_sums(&status, relay_back);
        }
    }

    #[test]
    fn only_file_and_standard_input_wait_for_outputs() {
        for (text, waits) in [
            ("file://a", true),
            ("", true),
            ("serial://ttyUSB0:9600", false),
            ("tcpsvr://:2101", false),
            ("tcpcli://127.0.0.1:2101", false),
        ] {
            assert_eq!(waits_for_outputs(&path(text)), waits, "{text}");
        }
    }

    #[test]
    fn cycle_floor_is_one_millisecond() {
        let one = Duration::from_millis(1);
        assert_eq!(thread_cycle(Duration::ZERO), one);
        assert_eq!(thread_cycle(Duration::from_micros(999)), one);
        assert_eq!(
            thread_cycle(Duration::from_millis(10)),
            Duration::from_millis(10)
        );
    }

    // The rule of the write-out time of `stop`; C has no such time. The instants are
    // handed in, so the result does not depend on the clock.
    #[test]
    fn stop_signal_ends_the_write_out_at_its_time() {
        let now = Instant::now();
        let limit = Duration::from_secs(10);
        let signal = StopSignal::default();
        assert!(!signal.is_set());
        assert!(!signal.expired(now + limit));
        signal.set(now, limit);
        assert!(signal.is_set());
        assert!(!signal.expired(now));
        assert!(!signal.expired(now + limit - Duration::from_nanos(1)));
        assert!(signal.expired(now + limit));
        signal.set(now, Duration::ZERO);
        assert!(!signal.expired(now));
        let endless = StopSignal::default();
        endless.set(now, Duration::MAX);
        assert!(endless.is_set());
        assert!(!endless.expired(now + Duration::from_secs(1_000_000_000)));
    }

    // The write-out time of the stop is the timeout of the checked options: 10 s for
    // `None` and 0, at least 1 s otherwise (C `strsetopt`, `src/stream.c` line 3117).
    #[test]
    fn write_out_time_is_the_timeout_of_the_options() {
        let second = Duration::from_secs(1);
        for (timeout, expected) in [
            (None, 10 * second),
            (Some(Duration::ZERO), 10 * second),
            (Some(second / 2), second),
            (Some(3 * second), 3 * second),
        ] {
            let (input, _) = test_stream();
            let (output, _) = test_stream();
            let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
            config.options.timeout = timeout;
            let server = start_plain(config, input, vec![output]);
            assert_eq!(server.write_out_time, expected, "{timeout:?}");
            let _ = server.stop();
        }
    }

    #[test]
    fn log_count_must_match_the_configuration() {
        let (input, _) = test_stream();
        let (out1, _) = test_stream();
        let (out2, _) = test_stream();
        let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
        let outputs = vec![boxed(out1), boxed(out2)];
        let error =
            match StreamServer::start_streams(config, boxed(input), outputs, vec![None, None]) {
                Ok(_) => panic!("start must fail"),
                Err(error) => error,
            };
        assert!(matches!(
            error,
            Error::StreamCount {
                expected: 3,
                given: 2
            }
        ));
    }

    #[test]
    fn stream_counts_must_match_the_configuration() {
        let (input, _) = test_stream();
        let (output, _) = test_stream();
        let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
        let error = match StreamServer::start_streams(
            config,
            boxed(input),
            vec![boxed(output)],
            vec![None, None, None],
        ) {
            Ok(_) => panic!("start must fail"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            Error::StreamCount {
                expected: 2,
                given: 1
            }
        ));
    }

    /// Starts a server with no logs on test streams.
    fn start_plain(
        config: ServerConfig,
        input: TestStream,
        outputs: Vec<TestStream>,
    ) -> StreamServer {
        let logs = (0..=outputs.len()).map(|_| None).collect();
        let outputs = outputs.into_iter().map(boxed).collect();
        StreamServer::start_streams(config, boxed(input), outputs, logs).expect("start")
    }

    #[test]
    fn bytes_that_a_stream_does_not_take_are_dropped() {
        // Three blocks of 1000 bytes. A stream that takes none drops 3000; one that
        // takes half of each block drops 1500. The other output gets every byte.
        for (take, dropped) in [(Take::Nothing, 3000), (Take::Half, 1500)] {
            let (input, input_probe) = test_stream();
            let (mut slow, _) = test_stream();
            slow.take = take;
            let (full, full_probe) = test_stream();
            for _ in 0..3 {
                input_probe.give(&[1u8; 1000]);
            }
            let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
            let server = start_plain(config, input, vec![slow, full]);
            wait_until("every byte", || full_probe.written_len() == 3000);
            wait_until("dropped", || server.status().streams[1].dropped == dropped);
            let status = server.stop();
            assert_eq!(status.streams[1].bytes_written, 3000 - dropped);
            assert_eq!(status.streams[2].dropped, 0);
            assert_eq!(status.streams[2].bytes_written, 3000);
            assert_sums(&status, None);
        }
    }

    #[test]
    fn failed_stream_is_not_called_again() {
        let (input, input_probe) = test_stream();
        let (mut failing, failing_probe) = test_stream();
        failing.fail_write = true;
        input_probe.give(&[1u8; 1000]);
        let server = start_plain(config(INPUT_TEXT, &[OUTPUT_TEXT]), input, vec![failing]);
        wait_until("state Error", || {
            server.status().streams[1].state == StreamState::Error
        });
        input_probe.give(&[2u8; 1000]);
        wait_until("dropped", || server.status().streams[1].dropped == 2000);
        let status = server.stop();
        let message = status.streams[1].message.clone().unwrap_or_default();
        assert!(message.contains("test failure"), "message: {message}");
        assert_eq!(failing_probe.write_calls.load(Ordering::SeqCst), 1);
        assert_sums(&status, None);
    }

    // With empty queues `stop` does not wait for the write-out time. The bound is a
    // third of that time: wide for a loaded runner, and a stop that waits fails it.
    #[test]
    fn stop_returns_and_drops_every_stream() {
        let (input, input_probe) = test_stream();
        let (output, output_probe) = test_stream();
        let (log, log_probe) = test_stream();
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.options.timeout = Some(WRITE_OUT_ROOM);
        let logs = vec![Some(boxed(log)), None];
        let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
            .expect("start");
        let start = Instant::now();
        let _ = server.stop();
        assert!(start.elapsed() < WRITE_OUT_ROOM / 3);
        for probe in [input_probe, output_probe, log_probe] {
            assert!(probe.dropped.load(Ordering::SeqCst));
        }
    }

    #[test]
    fn read_back_only_when_connected_and_in_blocks_of_1024() {
        // C reads an output back only when `strstat >= 2` (`src/streamsvr.c` line 530),
        // into `buff[1024]` (line 495).
        let (input, input_probe) = test_stream();
        let (mut waiting, waiting_probe) = test_stream();
        waiting.state = StreamState::Waiting;
        let (connected, connected_probe) = test_stream();
        let (waiting_log, waiting_log_probe) = test_stream();
        let (connected_log, connected_log_probe) = test_stream();
        waiting_probe.give(&[1u8; 500]);
        connected_probe.give(&[2u8; 3000]);
        let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
        let logs = vec![None, Some(boxed(waiting_log)), Some(boxed(connected_log))];
        let outputs = vec![boxed(waiting), boxed(connected)];
        let server =
            StreamServer::start_streams(config, boxed(input), outputs, logs).expect("start");
        // The second block is written after the first read back check of the worker.
        input_probe.give(&[3u8; 10]);
        wait_until("first block", || waiting_probe.written_len() == 10);
        input_probe.give(&[3u8; 10]);
        wait_until("second block", || waiting_probe.written_len() == 20);
        wait_until("read back", || connected_log_probe.written_len() == 3000);
        let status = server.stop();
        assert_sums(&status, None);
        assert_eq!(waiting_probe.read_calls.load(Ordering::SeqCst), 0);
        assert!(waiting_log_probe.written().is_empty());
        let sizes = connected_probe.read_sizes.lock().unwrap().clone();
        assert!(!sizes.is_empty() && sizes.iter().all(|size| *size == 1024));
    }

    #[test]
    fn input_buffer_is_at_least_4096_bytes() {
        // C `strsvrstart` (`src/streamsvr.c` line 659) and `strsetopt` (`src/stream.c`
        // line 3120).
        for (buffer_size, expected) in [(Some(100), 4096), (None, 32_768)] {
            let (input, input_probe) = test_stream();
            let (output, _) = test_stream();
            let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
            if let Some(size) = buffer_size {
                config.options.buffer_size = size;
            }
            let server = start_plain(config, input, vec![output]);
            wait_until("reads", || {
                input_probe.read_calls.load(Ordering::SeqCst) >= 2
            });
            let _ = server.stop();
            let sizes = input_probe.read_sizes.lock().unwrap().clone();
            assert!(sizes.iter().all(|size| *size == expected), "{sizes:?}");
        }
    }

    #[test]
    fn slow_output_stops_no_other_stream_but_delays_stop() {
        // Output 1 waits in `write` on a gate. Output 2 still gets every byte of 200
        // blocks, and output 1 drops the blocks that find its queue full. `stop` waits
        // for the call of output 1 and then writes the blocks of its queue.
        const BLOCKS: usize = 200;
        const BLOCK: usize = 100;
        const BATCH: usize = 32;
        let (input, input_probe) = test_stream();
        let (mut slow, slow_probe) = test_stream();
        let gate = Gate::closed();
        slow.gate = Some((1, Arc::clone(&gate)));
        let (fast, fast_probe) = test_stream();
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
        config.options.timeout = Some(WRITE_OUT_ROOM);
        let server = start_plain(config, input, vec![slow, fast]);
        // Batches that fit in a queue, so that output 2 never drops a block.
        for sent in (0..BLOCKS).step_by(BATCH) {
            let batch = BATCH.min(BLOCKS - sent);
            for _ in 0..batch {
                input_probe.give(&[9u8; BLOCK]);
            }
            wait_until("output 2", || {
                fast_probe.written_len() == (sent + batch) * BLOCK
            });
            // Output 1 holds the first block in its write, so its queue takes 64 more.
            wait_until("write 1 of output 1", || {
                slow_probe.write_calls.load(Ordering::SeqCst) == 1
            });
        }
        wait_until("drops of output 1", || {
            server.status().streams[1].dropped > 0
        });
        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let stop_flag = Arc::clone(&server.stop);
        let stopper = std::thread::spawn(move || {
            let status = server.stop();
            flag.store(true, Ordering::SeqCst);
            status
        });
        // `stop` waits for the write of output 1: wait for the flag, then open.
        wait_until("stop flag", || stop_flag.is_set());
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            !done.load(Ordering::SeqCst),
            "stop returned during the write"
        );
        gate.open();
        let status = stopper.join().expect("stop thread");
        for probe in [&input_probe, &slow_probe, &fast_probe] {
            assert!(probe.dropped.load(Ordering::SeqCst));
        }
        // Output 1 wrote the block of its first write and the blocks that its queue
        // held; every other block of it is counted as dropped, so the counts of each
        // output add up to the input.
        let read = status.streams[0].bytes_read;
        assert_eq!(read, (BLOCKS * BLOCK) as u64);
        let kept = (QUEUE_BLOCKS + 1) * BLOCK;
        assert_eq!(status.streams[1].bytes_written, kept as u64);
        assert_eq!(slow_probe.written(), vec![9u8; kept]);
        assert_sums(&status, None);
        assert_eq!(status.streams[2].dropped, 0);
    }

    /// Bytes in a test block.
    const TEST_BLOCK: usize = 10;

    /// The sums of the status that `stop` gives: `bytes_written + dropped` of each
    /// output and of the log of the input is `bytes_read` of the input, of the log of
    /// an output `bytes_read` of that output, of the input `bytes_read` of the relay
    /// back output (0 with no relay back).
    fn assert_sums(status: &ServerStatus, relay_back: Option<usize>) {
        let sum = |stream: &StreamStatus| stream.bytes_written + stream.dropped;
        let input = &status.streams[0];
        for (index, output) in status.streams.iter().enumerate().skip(1) {
            assert_eq!(sum(output), input.bytes_read, "output {index}");
        }
        for (index, log) in status.logs.iter().enumerate() {
            let Some(log) = log else { continue };
            assert_eq!(sum(log), status.streams[index].bytes_read, "log {index}");
        }
        let relayed = relay_back.map_or(0, |number| status.streams[number].bytes_read);
        assert_eq!(sum(input), relayed, "input");
    }

    /// A block of `TEST_BLOCK` bytes, each byte the index, so that the order shows.
    fn block(index: usize) -> Vec<u8> {
        vec![index as u8; TEST_BLOCK]
    }

    /// The blocks `first` to `last` (included) and the bytes of all of them.
    fn blocks(first: usize, last: usize) -> (Vec<Vec<u8>>, Vec<u8>) {
        let list: Vec<Vec<u8>> = (first..=last).map(block).collect();
        let bytes = list.concat();
        (list, bytes)
    }

    /// Waits until the thread that reads `probe` (the input, or the read back of an
    /// output) has taken every block given at `mark` (see `give_all`).
    fn wait_took_all(probe: &Probe, mark: usize) {
        wait_until("the thread took all blocks", || {
            probe.empty_reads.load(Ordering::SeqCst) > mark
        });
    }

    #[test]
    fn write_pass_comes_before_read_back_and_is_bounded() {
        // C writes every block before the read back (`src/streamsvr.c` lines 507-539).
        // The first read back call waits on the read gate, the second write waits on
        // the write gate; so one write pass holds `QUEUE_BLOCKS` blocks.
        let (input, input_probe) = test_stream();
        let (mut output, probe) = test_stream();
        let read_gate = Gate::closed();
        let write_gate = Gate::closed();
        output.read_gate = Some(Arc::clone(&read_gate));
        output.gate = Some((2, Arc::clone(&write_gate)));
        *probe.state.lock().unwrap() = Some(StreamState::Waiting);
        let config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        let server = start_plain(config, input, vec![output]);
        input_probe.give(&block(1));
        wait_until("write 1", || probe.write_calls.load(Ordering::SeqCst) == 1);
        *probe.state.lock().unwrap() = Some(StreamState::Connected);
        wait_until("read 1", || probe.read_calls.load(Ordering::SeqCst) == 1);
        let (list, _) = blocks(2, QUEUE_BLOCKS + 1);
        let mark = input_probe.give_all(list);
        wait_took_all(&input_probe, mark);
        read_gate.open();
        wait_until("write 2", || probe.write_calls.load(Ordering::SeqCst) == 2);
        let mark = input_probe.give_all([block(QUEUE_BLOCKS + 2)]);
        wait_took_all(&input_probe, mark);
        write_gate.open();
        let total = (QUEUE_BLOCKS + 2) * TEST_BLOCK;
        let events_len = QUEUE_BLOCKS + 5;
        wait_until("all blocks and reads", || {
            probe.written_len() == total && probe.events().len() >= events_len
        });
        let status = server.stop();
        let expected = format!("wr{}rwr", "w".repeat(QUEUE_BLOCKS));
        assert_eq!(&probe.events()[..events_len], expected);
        let (_, bytes) = blocks(1, QUEUE_BLOCKS + 2);
        assert_eq!(probe.written(), bytes);
        assert_eq!(status.streams[1].dropped, 0);
        assert_sums(&status, None);
    }

    #[test]
    fn file_input_waits_for_a_full_output_queue() {
        // Output 1 waits in its first write. The input fills its queue and then
        // waits for room: no block is dropped (C writes each block before the next
        // read, `src/streamsvr.c` lines 507-519).
        let count = QUEUE_BLOCKS + 8;
        let (input, input_probe) = test_stream();
        let (mut slow, slow_probe) = test_stream();
        let (fast, fast_probe) = test_stream();
        let gate = Gate::closed();
        slow.gate = Some((1, Arc::clone(&gate)));
        let config = config("file://in", &[OUTPUT_TEXT, OUTPUT_TEXT]);
        let server = start_plain(config, input, vec![slow, fast]);
        input_probe.give(&block(1));
        wait_until("write 1", || {
            slow_probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let (list, _) = blocks(2, count + 1);
        input_probe.give_all(list);
        let read_before_wait = QUEUE_BLOCKS + 2;
        wait_until("the queue is full", || {
            input_probe.blocks_read.load(Ordering::SeqCst) >= read_before_wait
        });
        assert_eq!(
            input_probe.blocks_read.load(Ordering::SeqCst),
            read_before_wait
        );
        assert_eq!(
            input_probe.to_read.lock().unwrap().len(),
            count - QUEUE_BLOCKS - 1
        );
        gate.open();
        let (_, bytes) = blocks(1, count + 1);
        wait_until("both outputs", || {
            slow_probe.written_len() == bytes.len() && fast_probe.written_len() == bytes.len()
        });
        let status = server.stop();
        assert_eq!(slow_probe.written(), bytes);
        assert_eq!(fast_probe.written(), bytes);
        assert_eq!(status.streams[1].dropped + status.streams[2].dropped, 0);
        assert_eq!(status.streams[0].bytes_read, bytes.len() as u64);
        assert_sums(&status, None);
    }

    #[test]
    fn live_input_drops_for_a_full_output_queue() {
        // A live input does not wait: the blocks after the full queue are dropped for
        // that output only, and the count is exact.
        let count = QUEUE_BLOCKS + 8;
        let (input, input_probe) = test_stream();
        let (mut slow, slow_probe) = test_stream();
        let gate = Gate::closed();
        slow.gate = Some((1, Arc::clone(&gate)));
        let server = start_plain(config(INPUT_TEXT, &[OUTPUT_TEXT]), input, vec![slow]);
        input_probe.give(&block(1));
        wait_until("write 1", || {
            slow_probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let (list, _) = blocks(2, count + 1);
        let mark = input_probe.give_all(list);
        wait_took_all(&input_probe, mark);
        let dropped = (count - QUEUE_BLOCKS) * TEST_BLOCK;
        assert_eq!(server.status().streams[1].dropped, dropped as u64);
        gate.open();
        let (_, kept) = blocks(1, QUEUE_BLOCKS + 1);
        wait_until("the queued blocks", || {
            slow_probe.written_len() == kept.len()
        });
        let status = server.stop();
        assert_eq!(slow_probe.written(), kept);
        let all = ((count + 1) * TEST_BLOCK) as u64;
        assert_eq!(status.streams[0].bytes_read, all);
        assert_sums(&status, None);
    }

    /// Gives `blocks` of 1000 bytes, each filled with its index, to the probe.
    fn give_big(probe: &Probe, first: usize, last: usize) -> usize {
        probe.give_all((first..=last).map(|index| vec![index as u8; 1000]))
    }

    #[test]
    fn relay_back_blocks_left_at_stop_are_written() {
        // The input waits in its first relay write. The stop flag is set, then the
        // gate opens: the two other relay blocks are written in the write-out of the
        // stop (C writes read back bytes to the input at once, `src/streamsvr.c` lines
        // 533-534).
        let (mut input, input_probe) = test_stream();
        let gate = Gate::closed();
        input.gate = Some((1, Arc::clone(&gate)));
        let (output1, _) = test_stream();
        let (output2, output2_probe) = test_stream();
        give_big(&output2_probe, 1, 3);
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
        config.relay_back = Some(2);
        config.options.timeout = Some(WRITE_OUT_ROOM);
        let server = start_plain(config, input, vec![output1, output2]);
        wait_until("read back", || {
            output2_probe.empty_reads.load(Ordering::SeqCst) >= 1
        });
        wait_until("relay write", || {
            input_probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let stop_flag = Arc::clone(&server.stop);
        let stopper = std::thread::spawn(move || server.stop());
        wait_until("stop flag", || stop_flag.is_set());
        gate.open();
        let status = stopper.join().expect("stop thread");
        assert_eq!(input_probe.write_calls.load(Ordering::SeqCst), 3);
        let relayed: Vec<u8> = (1..=3u8).flat_map(|index| vec![index; 1000]).collect();
        assert_eq!(input_probe.written(), relayed);
        assert_eq!(status.streams[0].bytes_written, 3000);
        assert_eq!(status.streams[0].dropped, 0);
        assert_eq!(status.streams[2].bytes_read, 3000);
        assert_sums(&status, Some(2));
    }

    #[test]
    fn log_state_follows_the_stream_with_no_data() {
        // A log thread that gets no block publishes its state at each cycle.
        let (input, _) = test_stream();
        let (output, _) = test_stream();
        let (log, log_probe) = test_stream();
        *log_probe.state.lock().unwrap() = Some(StreamState::Active);
        let logs = vec![Some(boxed(log)), None];
        let config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
            .expect("start");
        let log_state = || server.status().logs[0].as_ref().map(|log| log.state);
        wait_until("Active", || log_state() == Some(StreamState::Active));
        *log_probe.state.lock().unwrap() = Some(StreamState::Connected);
        wait_until("Connected", || log_state() == Some(StreamState::Connected));
        let _ = server.stop();
    }

    #[test]
    fn panic_in_write_ends_the_calls_of_that_stream_only() {
        let (input, input_probe) = test_stream();
        let (mut panicking, panicking_probe) = test_stream();
        panicking.panic_from = Some(1);
        let (fine, fine_probe) = test_stream();
        give_big(&input_probe, 1, 1);
        let config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
        let server = start_plain(config, input, vec![panicking, fine]);
        wait_until("panic status", || {
            let status = server.status();
            status.streams[1].state == StreamState::Error
                && status.streams[1].message.as_deref() == Some("thread panicked")
        });
        give_big(&input_probe, 2, 3);
        wait_until("later blocks", || {
            server.status().streams[1].dropped == 2000 && fine_probe.written_len() == 3000
        });
        let status = server.stop();
        for probe in [&input_probe, &panicking_probe, &fine_probe] {
            assert!(probe.dropped.load(Ordering::SeqCst));
        }
        // The block of the write that panicked is in no count.
        assert_eq!(status.streams[0].bytes_read, 3000);
        assert_eq!(
            status.streams[1].bytes_written + status.streams[1].dropped,
            2000
        );
        assert_eq!(
            status.streams[2].bytes_written + status.streams[2].dropped,
            3000
        );
    }

    // The write-out time ends while output 1 waits in its first write: the blocks that
    // still wait in its queue are not written, and their length is in `dropped`. The
    // least write-out time is 1 s (C `strsetopt`, `src/stream.c` line 3117).
    #[test]
    fn blocks_left_when_the_write_out_time_ends_are_dropped() {
        let (input, input_probe) = test_stream();
        let (mut slow, slow_probe) = test_stream();
        let gate = Gate::closed();
        slow.gate = Some((1, Arc::clone(&gate)));
        let limit = Duration::from_secs(1);
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.options.timeout = Some(limit);
        let server = start_plain(config, input, vec![slow]);
        input_probe.give(&block(1));
        wait_until("write 1", || {
            slow_probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let (list, _) = blocks(2, 9);
        let mark = input_probe.give_all(list);
        wait_took_all(&input_probe, mark);
        let signal = Arc::clone(&server.stop);
        let before = Instant::now();
        let stopper = std::thread::spawn(move || server.stop());
        wait_until("stop flag", || signal.is_set());
        let seen = Instant::now();
        let end = signal.end.get().copied().flatten().expect("an end");
        // `stop` sets its end between `before` and `seen`, one write-out time on.
        assert!(before + limit <= end && end <= seen + limit);
        // Sleep to the end: a sleep is never shorter, so the end has passed after it.
        while Instant::now() < end {
            std::thread::sleep(end.saturating_duration_since(Instant::now()));
        }
        gate.open();
        let status = stopper.join().expect("stop thread");
        assert_eq!(slow_probe.write_calls.load(Ordering::SeqCst), 1);
        assert_eq!(slow_probe.written(), block(1));
        assert_eq!(status.streams[1].bytes_written, TEST_BLOCK as u64);
        assert_eq!(status.streams[1].dropped, (8 * TEST_BLOCK) as u64);
        assert_sums(&status, None);
    }

    // C writes each block to the log at once (`src/streamsvr.c` lines 519 and 537), so
    // no block of a log waits at its stop: the write-out gives each log every block.
    #[test]
    fn logs_are_written_out_at_the_stop() {
        let gate = Gate::closed();
        let (input, input_probe) = test_stream();
        let (output, output_probe) = test_stream();
        let (mut input_log, input_log_probe) = test_stream();
        input_log.gate = Some((1, Arc::clone(&gate)));
        let (mut output_log, output_log_probe) = test_stream();
        output_log.gate = Some((1, Arc::clone(&gate)));
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.options.timeout = Some(WRITE_OUT_ROOM);
        let logs = vec![Some(boxed(input_log)), Some(boxed(output_log))];
        let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
            .expect("start");
        input_probe.give(&block(1));
        output_probe.give(&block(11));
        wait_until("first log writes", || {
            input_log_probe.write_calls.load(Ordering::SeqCst) == 1
                && output_log_probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let (list, _) = blocks(2, 5);
        let mark = input_probe.give_all(list);
        wait_took_all(&input_probe, mark);
        let (list, _) = blocks(12, 15);
        let mark = output_probe.give_all(list);
        wait_took_all(&output_probe, mark);
        let stop_flag = Arc::clone(&server.stop);
        let stopper = std::thread::spawn(move || server.stop());
        wait_until("stop flag", || stop_flag.is_set());
        gate.open();
        let status = stopper.join().expect("stop thread");
        assert_eq!(input_log_probe.written(), blocks(1, 5).1);
        assert_eq!(output_log_probe.written(), blocks(11, 15).1);
        for log in status.logs.iter().flatten() {
            assert_eq!(log.dropped, 0);
        }
        assert_sums(&status, None);
    }

    // A panic of a stream in the write-out sets the state `Error` and the message
    // `thread panicked`; the block of the write that panicked is in no count.
    #[test]
    fn panic_in_the_write_out_gives_the_panic_status() {
        let (input, input_probe) = test_stream();
        let (mut panicking, panicking_probe) = test_stream();
        let gate = Gate::closed();
        panicking.gate = Some((1, Arc::clone(&gate)));
        panicking.panic_from = Some(QUEUE_BLOCKS + 1);
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.options.timeout = Some(WRITE_OUT_ROOM);
        let server = start_plain(config, input, vec![panicking]);
        input_probe.give(&block(1));
        wait_until("write 1", || {
            panicking_probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let (list, _) = blocks(2, QUEUE_BLOCKS + 1);
        let mark = input_probe.give_all(list);
        wait_took_all(&input_probe, mark);
        let stop_flag = Arc::clone(&server.stop);
        let stopper = std::thread::spawn(move || server.stop());
        wait_until("stop flag", || stop_flag.is_set());
        gate.open();
        let status = stopper.join().expect("stop thread");
        // The pass writes 64 blocks (calls 1 to 64); call 65 is in the write-out.
        let output = &status.streams[1];
        assert_eq!(output.state, StreamState::Error);
        assert_eq!(output.message.as_deref(), Some("thread panicked"));
        assert_eq!(output.bytes_written, (QUEUE_BLOCKS * TEST_BLOCK) as u64);
        assert_eq!(output.dropped, 0);
        assert_eq!(
            status.streams[0].bytes_read,
            ((QUEUE_BLOCKS + 1) * TEST_BLOCK) as u64
        );
        assert!(panicking_probe.dropped.load(Ordering::SeqCst));
    }

    #[test]
    fn status_does_not_wait_for_a_stream_that_waits_in_message() {
        let (input, _) = test_stream();
        let (output, probe) = test_stream();
        let server = start_plain(config(INPUT_TEXT, &[OUTPUT_TEXT]), input, vec![output]);
        probe.message_hold.store(true, Ordering::SeqCst);
        wait_until("a wait in message", || {
            probe.message_waits.load(Ordering::SeqCst) >= 1
        });
        let done = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _ = server.status();
                done.store(true, Ordering::SeqCst);
            });
            wait_until("status", || done.load(Ordering::SeqCst));
        });
        probe.message_hold.store(false, Ordering::SeqCst);
        let _ = server.stop();
    }

    #[test]
    fn panic_in_state_after_the_stop_gives_the_panic_status() {
        // The input and output 1 wait in `message` while the stop flag is set. Then
        // `state` panics: in each thread the next `state` call is the last status call
        // after its loop, and the status still gets the state `Error` and the message
        // `thread panicked`.
        let (input, input_probe) = test_stream();
        let (output, output_probe) = test_stream();
        let server = start_plain(config(INPUT_TEXT, &[OUTPUT_TEXT]), input, vec![output]);
        for probe in [&input_probe, &output_probe] {
            probe.message_hold.store(true, Ordering::SeqCst);
        }
        wait_until("waits in message", || {
            input_probe.message_waits.load(Ordering::SeqCst) >= 1
                && output_probe.message_waits.load(Ordering::SeqCst) >= 1
        });
        let stop_flag = Arc::clone(&server.stop);
        let stopper = std::thread::spawn(move || server.stop());
        wait_until("stop flag", || stop_flag.is_set());
        for probe in [&input_probe, &output_probe] {
            probe.panic_state.store(true, Ordering::SeqCst);
            probe.message_hold.store(false, Ordering::SeqCst);
        }
        let status = stopper.join().expect("stop thread");
        for stream in &status.streams {
            assert_eq!(stream.state, StreamState::Error);
            assert_eq!(stream.message.as_deref(), Some("thread panicked"));
        }
    }

    #[test]
    fn blocks_read_at_the_stop_are_counted() {
        // The input and the read back of output 1 wait in `read` on one gate, each with
        // two blocks to give. The stop flag is set, then the gate opens: each read gives
        // a block after the stop, and no thread reads again. A block that a thread reads
        // after the stop is not written (KD-SV4), and it is in the counts of every
        // stream that it goes to. C does not write an input block that it reads after
        // the stop either (`src/streamsvr.c` line 507).
        let gate = Gate::closed();
        let (mut input, input_probe) = test_stream();
        input.read_gate = Some(Arc::clone(&gate));
        let (mut output, output_probe) = test_stream();
        output.read_gate = Some(Arc::clone(&gate));
        let (input_log, input_log_probe) = test_stream();
        let (output_log, output_log_probe) = test_stream();
        input_probe.give(&block(1));
        input_probe.give(&block(3));
        output_probe.give(&block(2));
        output_probe.give(&block(4));
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.relay_back = Some(1);
        let logs = vec![Some(boxed(input_log)), Some(boxed(output_log))];
        let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
            .expect("start");
        wait_until("reads at the gate", || {
            input_probe.read_calls.load(Ordering::SeqCst) == 1
                && output_probe.read_calls.load(Ordering::SeqCst) == 1
        });
        let stop_flag = Arc::clone(&server.stop);
        let stopper = std::thread::spawn(move || server.stop());
        wait_until("stop flag", || stop_flag.is_set());
        gate.open();
        let status = stopper.join().expect("stop thread");
        assert_eq!(status.streams[0].bytes_read, TEST_BLOCK as u64);
        assert_eq!(status.streams[1].bytes_read, TEST_BLOCK as u64);
        assert_eq!(input_probe.to_read.lock().unwrap().len(), 1);
        assert_eq!(output_probe.to_read.lock().unwrap().len(), 1);
        for probe in [
            &input_probe,
            &output_probe,
            &input_log_probe,
            &output_log_probe,
        ] {
            assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
        }
        assert_sums(&status, Some(1));
    }

    #[test]
    fn file_input_waiting_at_the_stop_writes_every_block() {
        // A file input waits for room in the full queue of output 1, whose first write
        // waits on the gate. The stop flag is set, then the gate opens: the input gives
        // the block that it holds and reads no more. Output 1 writes every block that
        // the input read, as C, which writes each block before it reads the next
        // (`src/streamsvr.c` lines 507-519).
        let (input, input_probe) = test_stream();
        let (mut slow, slow_probe) = test_stream();
        let gate = Gate::closed();
        slow.gate = Some((1, Arc::clone(&gate)));
        let mut config = config("file://in", &[OUTPUT_TEXT]);
        config.options.timeout = Some(WRITE_OUT_ROOM);
        let server = start_plain(config, input, vec![slow]);
        input_probe.give(&block(1));
        wait_until("write 1", || {
            slow_probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let (list, _) = blocks(2, QUEUE_BLOCKS + 3);
        input_probe.give_all(list);
        let read_before_wait = QUEUE_BLOCKS + 2;
        wait_until("the queue is full", || {
            input_probe.blocks_read.load(Ordering::SeqCst) >= read_before_wait
        });
        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let stop_flag = Arc::clone(&server.stop);
        let stopper = std::thread::spawn(move || {
            let status = server.stop();
            flag.store(true, Ordering::SeqCst);
            status
        });
        wait_until("stop flag", || stop_flag.is_set());
        gate.open();
        wait_until("stop returned", || done.load(Ordering::SeqCst));
        let status = stopper.join().expect("stop thread");
        assert_eq!(
            input_probe.blocks_read.load(Ordering::SeqCst),
            read_before_wait
        );
        assert_eq!(input_probe.to_read.lock().unwrap().len(), 1);
        assert_eq!(
            slow_probe.write_calls.load(Ordering::SeqCst),
            read_before_wait
        );
        assert_eq!(slow_probe.written(), blocks(1, read_before_wait).1);
        let read = (read_before_wait * TEST_BLOCK) as u64;
        assert_eq!(status.streams[0].bytes_read, read);
        assert_eq!(status.streams[1].bytes_written, read);
        assert_sums(&status, None);
    }

    #[test]
    fn read_back_drops_for_full_queues_whatever_the_input() {
        // A file input. The log of output 1 and the relay back write of the input wait
        // on gates in their first write. Output 1 then reads back 8 blocks more than a
        // queue holds: the queue of the log and the relay back queue each drop those 8
        // blocks, and the output thread does not wait. C writes read back bytes at
        // once (`src/streamsvr.c` lines 533-537).
        let (mut input, input_probe) = test_stream();
        let relay_gate = Gate::closed();
        input.gate = Some((1, Arc::clone(&relay_gate)));
        let (output, output_probe) = test_stream();
        let (mut log, log_probe) = test_stream();
        let log_gate = Gate::closed();
        log.gate = Some((1, Arc::clone(&log_gate)));
        let mut config = config("file://in", &[OUTPUT_TEXT]);
        config.relay_back = Some(1);
        let logs = vec![None, Some(boxed(log))];
        let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
            .expect("start");
        output_probe.give(&block(1));
        wait_until("first writes", || {
            log_probe.write_calls.load(Ordering::SeqCst) == 1
                && input_probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let extra = 8;
        let (list, _) = blocks(2, QUEUE_BLOCKS + extra + 1);
        let mark = output_probe.give_all(list);
        wait_took_all(&output_probe, mark);
        let dropped = (extra * TEST_BLOCK) as u64;
        let status = server.status();
        assert_eq!(
            status.logs[1].as_ref().map(|log| log.dropped),
            Some(dropped)
        );
        assert_eq!(status.streams[0].dropped, dropped);
        log_gate.open();
        relay_gate.open();
        let status = server.stop();
        assert_sums(&status, Some(1));
    }

    // C run f1 (`commands.txt` section 21; `src/streamsvr.c` lines 703-708): the write
    // of 0 bytes at the start is the first record of a time tag file, at position 0.
    // Then come the 8 reads of 32768 bytes of the log (the buffer of `str2str`): 9
    // records.
    #[test]
    fn start_write_gives_the_tag_records_of_c_run_f1() {
        use rtklib2_formats::timetag::{PositionSize, decode_record};
        let dir = fresh("start-write-f1");
        let log_path = stream_testdata("ubx_20080526.ubx");
        let log = std::fs::read(&log_path).expect("log");
        let input = log_path.to_str().expect("path text");
        let (out4, out8) = (text(&dir, "out4.ubx::T"), text(&dir, "out8.ubx::T::P=8"));
        let server = StreamServer::start(config(input, &[&out4, &out8])).expect("start");
        wait_until("the log is read and written", || {
            let status = server.status();
            status.streams[0].message.as_deref() == Some("end of file")
                && status.streams[1..]
                    .iter()
                    .all(|s| s.bytes_written == 262_144)
        });
        let _ = server.stop();
        let positions = [
            0, 32768, 65536, 98304, 131072, 163840, 196608, 229376, 262144,
        ];
        for (name, size, len) in [
            ("out4.ubx", PositionSize::Four, 148),
            ("out8.ubx", PositionSize::Eight, 184),
        ] {
            assert_eq!(std::fs::read(dir.0.join(name)).unwrap(), log, "{name}");
            let tag = std::fs::read(dir.0.join(format!("{name}.tag"))).unwrap();
            assert_eq!(tag.len(), len, "{name}");
            let found: Vec<u64> = tag[ENCODED_HEADER_LEN..]
                .chunks(size.record_len())
                .map(|bytes| decode_record(bytes, size).expect("record").position)
                .collect();
            assert_eq!(found, positions, "{name}");
        }
    }

    /// The public log with the option `::T`: the input of the replay tests.
    fn replay_input() -> String {
        let log = stream_testdata("ubx_20080526.ubx");
        format!("{}::T", log.to_str().expect("path text"))
    }

    // C takes the start time of the header of the time tag file for the names of the
    // outputs (`src/stream.c` lines 653 and 733): the run f2 opens `swap_055924.ubx`.
    // The clock time of the start gives another name.
    #[test]
    fn replay_start_names_the_output_by_the_header_time() {
        let utc = Time::from_calendar([2026.0, 12.0, 16.0, 0.0, 0.0, 0.0]).expect("time");
        let dir = fresh("replay-name");
        let output = text(&dir, "o_%h%M%S.ubx");
        let server = StreamServer::start(with_clock(config(&replay_input(), &[&output]), utc))
            .expect("start");
        assert!(dir.0.join("o_055924.ubx").exists());
        assert_eq!(file_count(&dir), 1);
        let _ = server.stop();
    }

    // C `readfile` through the server (`src/stream.c` lines 852-880): the first read of
    // the replay at the tick 0 gives the 992 bytes up to the first record. The wait
    // of the start does not move a manual tick. After 250 s the replay is at the end
    // of its time tag file and has given the whole log.
    #[test]
    fn replay_run_relays_the_log() {
        let dir = fresh("replay-run");
        let log = std::fs::read(stream_testdata("ubx_20080526.ubx")).expect("log");
        let clock = Clock::manual(manual_start(), 0);
        let mut config = config(&replay_input(), &[&text(&dir, "out.ubx")]);
        config.options.clock = clock.clone();
        let server = StreamServer::start(config).expect("start");
        let written = || server.status().streams[1].bytes_written;
        wait_until("the first 992 bytes are written", || written() >= 992);
        assert_eq!(written(), 992);
        clock.advance(250_000);
        wait_until("the log is written", || written() == 262_144);
        assert_eq!(
            server.status().streams[0].message.as_deref(),
            Some("end of file")
        );
        let _ = server.stop();
        assert_eq!(std::fs::read(dir.0.join("out.ubx")).expect("output"), log);
    }

    // A replay with a short or a bad header opens no output (KD-S11): the open of the
    // input fails first, with the name of the time tag file.
    #[test]
    fn bad_replay_header_opens_no_output() {
        let dir = fresh("replay-bad");
        copy_replay_files(&dir, "ubx_20080526.ubx", "r.ubx");
        let tag_path = dir.0.join("r.ubx.tag");
        let tag = std::fs::read(&tag_path).expect("tag file");
        let mut changed = tag.clone();
        changed[0] = b'X';
        for bad in [tag[..60].to_vec(), changed] {
            std::fs::write(&tag_path, bad).expect("write the tag file");
            let input = format!("{}::T", text(&dir, "r.ubx"));
            let error = start_error(config(&input, &[&text(&dir, "o_%Y.ubx")]));
            match error {
                Error::Open { path, .. } => assert_eq!(path, text(&dir, "r.ubx.tag")),
                other => panic!("unexpected {other:?}"),
            }
            assert_eq!(file_count(&dir), 2, "only the input and its tag file");
        }
    }

    // C waits 100 ms after each stream before its first read: `str2str` has outputs + 2
    // streams (`src/streamsvr.c` lines 585-587 and 703-708, `str2str.c` line 416). With
    // 2 outputs these are 4 waits of at least 100 ms, so at the speed 10 the target
    // tick of the first read is at least 4000, and the first record above it is (4650,
    // 4961). In run f3 of C the first read came 365 to 465 ms after the open. The
    // bounds are lower only: a sleep is never shorter than asked.
    #[test]
    fn replay_first_read_comes_after_the_start_waits() {
        use rtklib2_formats::timetag::{PositionSize, decode_record};
        let dir = fresh("replay-waits");
        let input = format!("{}::x10", replay_input());
        let (tagged, plain) = (text(&dir, "a.ubx::T"), text(&dir, "b.ubx"));
        let before = Instant::now();
        let server = StreamServer::start(config(&input, &[&tagged, &plain])).expect("start");
        assert!(before.elapsed() >= 4 * START_WAIT);
        let tag_path = dir.0.join("a.ubx.tag");
        let records = ENCODED_HEADER_LEN + 2 * PositionSize::Four.record_len();
        wait_until("two records", || {
            std::fs::metadata(&tag_path).is_ok_and(|meta| meta.len() >= records as u64)
        });
        let _ = server.stop();
        let tag = std::fs::read(&tag_path).expect("tag file");
        let position = |index: usize| {
            let start = ENCODED_HEADER_LEN + index * PositionSize::Four.record_len();
            decode_record(&tag[start..], PositionSize::Four)
                .expect("record")
                .position
        };
        assert_eq!(position(0), 0);
        assert!(position(1) >= 4961, "{}", position(1));
    }

    // C `src/streamsvr.c` lines 703-708 and `src/stream.c` lines 726, 904, 911-917 and
    // 924: the start write is the first write of the file, so the first data, 5 s later
    // and in the next step of 3.6 s, makes the swap: `s_0000.ubx` stays empty and
    // `s_0005.ubx` has the data.
    #[test]
    fn start_write_starts_the_swap_check() {
        let dir = fresh("start-write-swap");
        let start = Time::from_parts(1_211_781_600, 0.0).expect("time");
        let clock = Clock::manual(start.gps_to_utc(), 0);
        let options = StreamOptions {
            clock: clock.clone(),
            swap_margin: Duration::ZERO,
            ..StreamOptions::default()
        };
        let output_text = text(&dir, "s_%M%S.ubx::S=0.001");
        let (output_path, _) = parse_stream(&output_text, Direction::Output).expect("path");
        let output =
            crate::stream::open_stream(&output_path, Direction::Output, &options).expect("open");
        let (input, input_probe) = test_stream();
        let config = config(INPUT_TEXT, &[&output_text]);
        let server =
            StreamServer::start_streams(config, boxed(input), vec![output], vec![None, None])
                .expect("start");
        clock.advance(5000);
        input_probe.give(&[1, 2, 3]);
        wait_until("the data is written", || {
            server.status().streams[1].bytes_written == 3
        });
        let _ = server.stop();
        assert_eq!(std::fs::read(dir.0.join("s_0000.ubx")).unwrap(), b"");
        assert_eq!(std::fs::read(dir.0.join("s_0005.ubx")).unwrap(), [1, 2, 3]);
        assert_eq!(file_count(&dir), 2);
    }

    // C writes the start bytes to `svr->stream+i`, not to a log (`src/streamsvr.c` lines
    // 703-708). Port writes to file and UDP client outputs; TCP input/output and
    // logs get none (the log time tag file has no record).
    #[test]
    fn start_write_skips_logs_and_other_kinds() {
        let dir = fresh("start-write-skip");
        let log_text = text(&dir, "l.ubx::T");
        let (log_path, _) = parse_stream(&log_text, Direction::Output).expect("path");
        let log =
            crate::stream::open_stream(&log_path, Direction::Output, &StreamOptions::default())
                .expect("open the log");
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.outputs[0].log = Some(path(&log_text));
        let (input, input_probe) = test_stream();
        let (output, output_probe) = test_stream();
        let logs = vec![None, Some(log)];
        let server = StreamServer::start_streams(config, boxed(input), vec![boxed(output)], logs)
            .expect("start");
        let _ = server.stop();
        assert_eq!(output_probe.write_calls.load(Ordering::SeqCst), 0);
        assert_eq!(input_probe.write_calls.load(Ordering::SeqCst), 0);
        let tag = std::fs::read(dir.0.join("l.ubx.tag")).unwrap();
        assert_eq!(tag.len(), ENCODED_HEADER_LEN);
    }

    #[derive(Default)]
    struct UdpProbe {
        accepted: Mutex<Vec<Vec<u8>>>,
        attempts: AtomicUsize,
        budgets: AtomicUsize,
    }

    /// Scripted socket uses production UDP transaction; only clock and I/O differ.
    struct ScriptedUdp {
        output: crate::udp::test_support::Output,
        probe: Arc<UdpProbe>,
        expire: VecDeque<bool>,
        transient_error: fn() -> std::io::Error,
        stop_on_send: Option<Arc<StopSignal>>,
    }

    impl ByteStream for ScriptedUdp {
        fn read(&mut self, _buffer: &mut [u8]) -> Result<usize, Error> {
            Ok(0)
        }

        fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
            let expire = self.expire.pop_front().expect("extra UDP packet budget");
            self.probe.budgets.fetch_add(1, Ordering::SeqCst);
            let now = std::cell::Cell::new(Instant::now());
            let deadline = now.get() + Duration::from_millis(25);
            self.output.write_before(
                bytes,
                deadline,
                |payload| {
                    assert!(now.get() < deadline, "UDP attempt after original deadline");
                    assert_eq!(payload, bytes);
                    self.probe.attempts.fetch_add(1, Ordering::SeqCst);
                    if let Some(stop) = &self.stop_on_send {
                        stop.set(Instant::now(), Duration::ZERO);
                    }
                    if expire {
                        Err((self.transient_error)())
                    } else {
                        self.probe.accepted.lock().unwrap().push(payload.to_vec());
                        Ok(payload.len())
                    }
                },
                || now.get(),
                |pause| {
                    assert!(pause <= deadline.saturating_duration_since(now.get()));
                    now.set(now.get() + pause);
                },
            )
        }

        fn state(&self) -> StreamState {
            self.output.state()
        }
        fn message(&self) -> Option<String> {
            self.output.message()
        }
    }

    fn scripted_udp(expire: impl IntoIterator<Item = bool>) -> (ScriptedUdp, Arc<UdpProbe>) {
        let probe = Arc::new(UdpProbe::default());
        (
            ScriptedUdp {
                output: crate::udp::test_support::Output::default(),
                probe: Arc::clone(&probe),
                expire: expire.into_iter().collect(),
                transient_error: || std::io::ErrorKind::WouldBlock.into(),
                stop_on_send: None,
            },
            probe,
        )
    }

    // Packet expiry loses one whole block, including with a file-input queue.
    #[test]
    fn udp_timeout_worker_counts_once_and_continues() {
        check_udp_timeout_worker(|| std::io::ErrorKind::WouldBlock.into());
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn udp_apple_enobufs_worker_counts_once_and_continues() {
        check_udp_timeout_worker(|| {
            std::io::Error::from_raw_os_error(rustix::io::Errno::NOBUFS.raw_os_error())
        });
    }

    fn check_udp_timeout_worker(transient_error: fn() -> std::io::Error) {
        let a = b"lost A";
        let b = b"accepted second B";
        let (input, input_probe) = test_stream();
        let (mut output, probe) = scripted_udp([false, true, false]);
        output.transient_error = transient_error;
        let output_path = parse_stream("udpcli://127.0.0.1:9", Direction::Output)
            .unwrap()
            .0;
        let mut config =
            ServerConfig::new(spec("file://input"), vec![StreamSpec::new(output_path)]);
        config.options.timeout = Some(Duration::from_secs(1));
        let server = StreamServer::start_streams(
            config,
            boxed(input),
            vec![Box::new(output)],
            vec![None, None],
        )
        .unwrap();
        input_probe.give(a);
        wait_until("A accounted", || {
            let status = server.status();
            status.streams[1].bytes_written + status.streams[1].dropped == a.len() as u64
        });
        let after_a = server.status();
        assert_eq!(after_a.streams[1].bytes_written, 0);
        assert_eq!(after_a.streams[1].dropped, a.len() as u64);
        input_probe.give(b);
        wait_until("both blocks accounted", || {
            let status = server.status();
            status.streams[1].bytes_written + status.streams[1].dropped
                == (a.len() + b.len()) as u64
        });
        let status = server.stop();
        assert_eq!(status.streams[0].bytes_read, (a.len() + b.len()) as u64);
        assert_eq!(status.streams[1].bytes_written, b.len() as u64);
        assert_eq!(status.streams[1].dropped, a.len() as u64);
        assert_ne!(after_a.streams[1].state, StreamState::Error);
        assert_eq!(after_a.streams[1].message.as_deref(), Some("write timeout"));
        assert_ne!(status.streams[1].state, StreamState::Error);
        assert_eq!(status.streams[1].message, None);
        assert_eq!(*probe.accepted.lock().unwrap(), [Vec::new(), b.to_vec()]);
        assert_eq!(probe.budgets.load(Ordering::SeqCst), 3);
        assert_sums(&status, None);
    }

    #[test]
    fn udp_timeout_stop_transfer_counts_once() {
        let stop = Arc::new(StopSignal::default());
        let (mut output, probe) = scripted_udp([true]);
        output.stop_on_send = Some(Arc::clone(&stop));
        let mut worker = Worker::new(
            Box::new(output),
            Duration::from_secs(1),
            Arc::clone(&stop),
            false,
        );
        let a: Block = Arc::from(b"in flight".as_slice());
        let b: Block = Arc::from(b"queued later".as_slice());
        worker.deliver(&a);
        assert!(stop.is_set());
        assert!(worker.failed.is_none());
        assert_eq!(probe.attempts.load(Ordering::SeqCst), 3);
        assert_eq!(lock(&worker.status).dropped, a.len() as u64);
        worker.deliver(&b);
        assert_eq!(probe.budgets.load(Ordering::SeqCst), 1);
        assert_eq!(probe.attempts.load(Ordering::SeqCst), 3);
        assert_eq!(lock(&worker.status).bytes_written, 0);
        assert_eq!(lock(&worker.status).dropped, (a.len() + b.len()) as u64);
        assert!(probe.accepted.lock().unwrap().is_empty());
    }
    struct FakeControlClock {
        time: Instant,
        sleeps: Vec<Duration>,
        stop_after_sleep: Option<Arc<StopSignal>>,
    }
    impl FakeControlClock {
        fn new(time: Instant) -> Self {
            Self {
                time,
                sleeps: Vec::new(),
                stop_after_sleep: None,
            }
        }
    }
    impl ControlClock for FakeControlClock {
        fn now(&self) -> Instant {
            self.time
        }
        fn sleep(&mut self, duration: Duration) {
            self.time += duration;
            self.sleeps.push(duration);
            if let Some(stop) = &self.stop_after_sleep {
                stop.set(self.time, Duration::from_secs(10));
            }
        }
    }

    #[test]
    fn command_control_deadlines_and_poll_with_fake_time() {
        let now = Instant::now();
        for (timeout, limit) in [
            (None, 10000),
            (Some(Duration::ZERO), 10000),
            (Some(Duration::from_millis(500)), 1000),
            (Some(Duration::from_secs(3)), 3000),
        ] {
            let options = StreamOptions {
                timeout,
                ..StreamOptions::default()
            }
            .checked();
            let actions = [
                Command::Wait(Duration::MAX),
                Command::Baudrate(9600),
                Command::Text("X".into()),
            ];
            let end = command_deadline(now, options.wait_limit(), &actions).unwrap();
            assert_eq!(end.duration_since(now), Duration::from_millis(limit + 3500));
        }
        assert!(command_deadline(now, Duration::MAX, &[]).is_err());
        let mut clock = FakeControlClock::new(now);
        control_wait(&mut clock, Duration::from_millis(25), ms(now, 30), || false).unwrap();
        assert_eq!(
            clock.sleeps,
            [
                Duration::from_millis(10),
                Duration::from_millis(10),
                Duration::from_millis(5)
            ]
        );
        assert!(
            control_wait(&mut clock, Duration::from_millis(20), ms(now, 30), || false).is_err()
        );
        assert_eq!(clock.now(), ms(now, 30));
        assert!(control_remaining(now, ms(now, 30), true).is_err());
        assert!(control_remaining(ms(now, 30), ms(now, 30), false).is_err());
        let stop = Arc::new(StopSignal::default());
        let mut clock = FakeControlClock::new(now);
        clock.stop_after_sleep = Some(Arc::clone(&stop));
        assert!(
            control_wait(&mut clock, Duration::from_secs(3), ms(now, 4000), || stop
                .is_set())
            .is_err()
        );
        assert_eq!(clock.now(), ms(now, 10));
        assert!(!stop.expired(ms(now, 9999)));
        assert!(stop.expired(ms(now, 10010)));
    }

    fn command_queue(capacity: usize) -> (Queue, Receiver<Work>, Worker) {
        let (stream, _) = test_stream();
        let worker = Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
        let (sender, receiver) = sync_channel(capacity);
        let queue = Queue {
            sender,
            status: Arc::new(Mutex::new(status(None))),
            wait: false,
            plan: CommandFile::default(),
        };
        (queue, receiver, worker)
    }

    #[test]
    fn command_enqueue_expiry_and_disconnection_count_once() {
        for disconnected in [false, true] {
            let (queue, receiver, mut input) = command_queue(1);
            input.command_limit = Duration::from_millis(25);
            let receiver = if disconnected {
                drop(receiver);
                None
            } else {
                queue
                    .sender
                    .send(Work::Data(Arc::from(&b"DATA"[..])))
                    .unwrap_or_else(|_| panic!("queue"));
                Some(receiver)
            };
            let now = Instant::now();
            let mut clock = FakeControlClock::new(now);
            queue.commands_with(
                vec![Command::Text("STOP".into())],
                &mut input,
                true,
                &mut |_| {},
                &mut clock,
            );
            let status = lock(&queue.status);
            assert_eq!(status.command_bytes_dropped, 6);
            assert_eq!(status.dropped, 0);
            assert!(status.command_error.is_some());
            if !disconnected {
                assert_eq!(clock.now(), ms(now, 25));
            }
            drop(receiver);
        }
    }

    #[test]
    fn command_expired_queued_batch_never_runs_later() {
        let (queue, receiver, mut input) = command_queue(1);
        input.command_limit = Duration::from_millis(20);
        let now = Instant::now();
        queue.commands_with(
            vec![Command::Text("EXPIRED".into())],
            &mut input,
            true,
            &mut |_| {},
            &mut FakeControlClock::new(now),
        );
        let (output, probe) = test_stream();
        let mut output = Worker::new(
            boxed(output),
            WINDOW,
            Arc::new(StopSignal::default()),
            false,
        );
        output.status = Arc::clone(&queue.status);
        output.work(receiver.try_recv().unwrap());
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
        assert_eq!(lock(&queue.status).command_bytes_dropped, 9);
        assert_eq!(lock(&queue.status).command_bytes_written, 0);
    }

    #[test]
    fn command_pending_completion_cancelled_by_stop_without_new_budget() {
        let (queue, receiver, mut input) = command_queue(1);
        let now = Instant::now();
        let mut clock = FakeControlClock::new(now);
        clock.stop_after_sleep = Some(Arc::clone(&input.stop));
        queue.commands_with(
            vec![Command::Wait(Duration::from_secs(3)), Command::Hex(vec![7])],
            &mut input,
            false,
            &mut |_| {},
            &mut clock,
        );
        assert_eq!(clock.now(), ms(now, 10));
        let (output, probe) = test_stream();
        let mut output = Worker::new(boxed(output), WINDOW, Arc::clone(&input.stop), false);
        output.status = Arc::clone(&queue.status);
        output.work(receiver.try_recv().unwrap());
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
        assert_eq!(lock(&queue.status).command_bytes_dropped, 1);
    }

    #[test]
    fn command_failed_panicked_and_short_workers_complete_control() {
        for kind in ["failed", "panic", "short"] {
            let (queue, receiver, mut input) = command_queue(1);
            let (mut output, probe) = test_stream();
            output.fail_write = kind == "failed";
            output.panic_from = (kind == "panic").then_some(1);
            if kind == "short" {
                output.take = Take::Half;
            }
            let mut output = Worker::new(boxed(output), WINDOW, Arc::clone(&input.stop), false);
            output.status = Arc::clone(&queue.status);
            let mut service = |_: &mut Worker| {
                if let Ok(work) = receiver.try_recv() {
                    output.work(work);
                }
            };
            queue.commands_with(
                vec![Command::Text("AB".into()), Command::Text("CD".into())],
                &mut input,
                true,
                &mut service,
                &mut FakeControlClock::new(Instant::now()),
            );
            assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
            let status = lock(&queue.status);
            assert_eq!(
                status.command_bytes_written + status.command_bytes_dropped,
                8
            );
            assert!(status.command_error.is_some());
            assert_eq!(status.bytes_written, 0);
            assert_eq!(status.dropped, 0);
        }
    }

    #[test]
    fn command_configuration_preserves_no_command_extremes() {
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.options.timeout = Some(Duration::MAX);
        assert!(config.check().is_ok());
        config.commands = vec![None];
        assert!(matches!(config.check(), Err(Error::CommandCount { .. })));
        config.options.timeout = None;
        config.commands = vec![
            None,
            Some(command::parse_command_file("START\n@\nSTOP").unwrap()),
        ];
        config.cycle = Duration::from_micros(1);
        assert!(config.check().is_ok());
        config.commands[1]
            .as_mut()
            .unwrap()
            .periodic
            .push((Command::Hex(vec![1]), Duration::from_millis(15)));
        assert!(matches!(config.check(), Err(Error::CommandConfig(_))));
        config.cycle = Duration::from_millis(10);
        assert!(config.check().is_ok());
        assert_eq!(
            due_commands(config.commands[1].as_ref().unwrap(), 0, config.cycle),
            [Command::Hex(vec![1])]
        );
        assert!(due_commands(config.commands[1].as_ref().unwrap(), 1, config.cycle).is_empty());
    }

    #[test]
    fn command_start_stop_preserves_data_and_log_sums() {
        let (input, input_probe) = test_stream();
        let (output, output_probe) = test_stream();
        let (log, log_probe) = test_stream();
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.input.log = Some(path("file://log"));
        config.commands = vec![
            Some(command::parse_command_file("IN\n@\nENDIN").unwrap()),
            Some(command::parse_command_file("OUT\n@\nENDOUT").unwrap()),
        ];
        input_probe.give(b"DATA");
        let server = StreamServer::start_streams(
            config,
            boxed(input),
            vec![boxed(output)],
            vec![Some(boxed(log)), None],
        )
        .unwrap();
        wait_until("data and log", || {
            output_probe.written() == b"OUT\r\nDATA" && log_probe.written() == b"DATA"
        });
        let status = server.stop();
        assert_eq!(input_probe.written(), b"IN\r\nENDIN\r\n");
        assert_eq!(output_probe.written(), b"OUT\r\nDATAENDOUT\r\n");
        assert_eq!(log_probe.written(), b"DATA");
        assert_eq!(status.streams[0].command_bytes_written, 11);
        assert_eq!(status.streams[1].command_bytes_written, 13);
        assert_sums(&status, None);
        for probe in [&input_probe, &output_probe] {
            let events = probe.events.lock().unwrap();
            assert_eq!(&events[..2], "ww");
        }
    }

    #[test]
    fn command_full_fifo_preserves_data_before_stop_and_feedback() {
        let (input, input_probe) = test_stream();
        let (mut output, output_probe) = test_stream();
        let gate = Gate::closed();
        output.gate = Some((1, Arc::clone(&gate)));
        let mut config = config("file://in", &[OUTPUT_TEXT]);
        config.commands = vec![
            None,
            Some(command::parse_command_file("#\n@\nSTOP").unwrap()),
        ];
        let server = start_plain(config, input, vec![output]);
        input_probe.give_all(blocks(1, QUEUE_BLOCKS + 2).0);
        wait_until("full output", || {
            input_probe.blocks_read.load(Ordering::SeqCst) == QUEUE_BLOCKS + 2
        });
        let stop = Arc::clone(&server.stop);
        let handle = std::thread::spawn(move || server.stop());
        wait_until("stop requested", || stop.is_set());
        gate.open();
        let status = handle.join().unwrap();
        let mut expected = blocks(1, QUEUE_BLOCKS + 2).1;
        expected.extend_from_slice(b"STOP\r\n");
        assert_eq!(output_probe.written(), expected);
        assert_eq!(status.streams[1].command_bytes_written, 6);
        assert_sums(&status, None);
    }
    #[test]
    fn command_udp_expiry_counts_once_and_later_action_stays_usable() {
        let (output, probe) = scripted_udp([true, false]);
        let mut worker = Worker::new(
            Box::new(output),
            WINDOW,
            Arc::new(StopSignal::default()),
            false,
        );
        execute_local(&mut worker, &[Command::Hex(vec![1, 2, 3])], true);
        assert_eq!(lock(&worker.status).command_bytes_written, 0);
        assert_eq!(lock(&worker.status).command_bytes_dropped, 3);
        assert!(lock(&worker.status).command_error.is_some());
        assert!(worker.failed.is_none());
        execute_local(&mut worker, &[Command::Hex(vec![4, 5])], true);
        assert_eq!(probe.budgets.load(Ordering::SeqCst), 2);
        assert_eq!(*probe.accepted.lock().unwrap(), [vec![4, 5]]);
        let status = lock(&worker.status);
        assert_eq!(status.command_bytes_written, 2);
        assert_eq!(status.command_bytes_dropped, 3);
        assert_eq!(status.bytes_written, 0);
        assert_eq!(status.dropped, 0);
    }

    #[test]
    fn command_data_deadline_stays_at_stop_entry() {
        let (output, probe) = test_stream();
        let stop = Arc::new(StopSignal::default());
        let mut worker = Worker::new(boxed(output), WINDOW, Arc::clone(&stop), false);
        let now = Instant::now();
        stop.set(now, Duration::ZERO);
        execute_local(&mut worker, &[Command::Hex(vec![1])], true);
        worker.deliver(&Arc::from(&b"DATA"[..]));
        assert_eq!(probe.written(), [1]);
        assert_eq!(lock(&worker.status).dropped, 4);
        assert!(stop.expired(now));
    }
    #[test]
    fn command_service_preserves_file_backpressure_and_live_accounting() {
        for file in [true, false] {
            let (mut queue, receiver, mut input) = command_queue(1);
            queue.wait = file;
            queue
                .sender
                .send(Work::Data(Arc::from(&b"QUEUED"[..])))
                .unwrap_or_else(|_| panic!("queue"));
            let (stream, probe) = test_stream();
            probe.give(b"NEW");
            input.stream = boxed(stream);
            let mut buffer = [0; 16];
            command_read(&mut input, std::slice::from_ref(&queue), &None, &mut buffer);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), usize::from(!file));
            assert_eq!(input.counter.read_bytes, if file { 0 } else { 3 });
            assert_eq!(lock(&queue.status).dropped, if file { 0 } else { 3 });
            assert!(matches!(receiver.try_recv(),Ok(Work::Data(bytes)) if &*bytes==b"QUEUED"));
            if file {
                assert_eq!(probe.to_read.lock().unwrap().len(), 1);
            }
        }
    }

    #[test]
    fn command_late_completion_is_error_at_original_budget() {
        let (queue, receiver, mut input) = command_queue(1);
        input.command_limit = Duration::from_millis(20);
        let now = Instant::now();
        let mut service = |_: &mut Worker| {
            if let Ok(Work::Commands(batch, done)) = receiver.try_recv() {
                let end = *batch.end.lock().unwrap();
                done.try_send(end).unwrap();
            }
        };
        queue.commands_with(
            vec![Command::Hex(vec![7])],
            &mut input,
            true,
            &mut service,
            &mut FakeControlClock::new(now),
        );
        assert_eq!(
            lock(&queue.status).command_error.as_deref(),
            Some("command failed: command completed after deadline")
        );
        assert_eq!(lock(&queue.status).dropped, 0);
    }
    #[test]
    fn command_stop_cancels_periodic_wait_before_stop_batch() {
        let (input, _) = test_stream();
        let (output, probe) = test_stream();
        let mut plan = CommandFile::default();
        let period = Duration::from_secs(60);
        plan.periodic = vec![
            (Command::Text("BEFORE".into()), period),
            (Command::Wait(Duration::from_secs(3)), period),
            (Command::Text("LATE".into()), period),
        ];
        plan.stop = vec![Command::Text("STOP".into())];
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.commands = vec![None, Some(plan)];
        let server = start_plain(config, input, vec![output]);
        wait_until("periodic write before wait", || {
            probe.written() == b"BEFORE\r\n"
        });
        let status = server.stop();
        assert_eq!(probe.written(), b"BEFORE\r\nSTOP\r\n");
        assert_eq!(status.streams[1].command_bytes_written, 14);
        assert_eq!(status.streams[1].command_bytes_dropped, 6);
        assert_sums(&status, None);
    }

    #[test]
    fn command_stop_during_native_write_cancels_later_periodic_actions() {
        let (input, _) = test_stream();
        let (mut output, probe) = test_stream();
        let gate = Gate::closed();
        output.gate = Some((1, Arc::clone(&gate)));
        let mut plan = CommandFile::default();
        let period = Duration::from_secs(60);
        plan.periodic = vec![
            (Command::Text("INFLIGHT".into()), period),
            (Command::Text("LATE".into()), period),
        ];
        plan.stop = vec![Command::Text("STOP".into())];
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT]);
        config.commands = vec![None, Some(plan)];
        let server = start_plain(config, input, vec![output]);
        wait_until("periodic native write", || {
            probe.write_calls.load(Ordering::SeqCst) == 1
        });
        let stop = Arc::clone(&server.stop);
        let handle = std::thread::spawn(move || server.stop());
        wait_until("stop requested", || stop.is_set());
        gate.open();
        let status = handle.join().unwrap();
        assert_eq!(probe.written(), b"INFLIGHT\r\nSTOP\r\n");
        assert_eq!(status.streams[1].command_bytes_dropped, 6);
        assert_sums(&status, None);
    }

    #[test]
    fn command_stop_full_fifo_with_feedback_and_logs_keeps_data_sums() {
        let (input, input_probe) = test_stream();
        let (mut slow, slow_probe) = test_stream();
        let (fast, fast_probe) = test_stream();
        let (log, log_probe) = test_stream();
        let gate = Gate::closed();
        slow.gate = Some((1, Arc::clone(&gate)));
        let mut config = config(INPUT_TEXT, &[OUTPUT_TEXT, OUTPUT_TEXT]);
        config.relay_back = Some(2);
        config.outputs[1].log = Some(path("file://return-log"));
        let mut plan = CommandFile::default();
        plan.stop.push(Command::Hex(vec![7]));
        config.commands = vec![None, Some(plan.clone()), Some(plan)];
        let server = StreamServer::start_streams(
            config,
            boxed(input),
            vec![boxed(slow), boxed(fast)],
            vec![None, None, Some(boxed(log))],
        )
        .unwrap();
        fast_probe.give(b"RETURN");
        wait_until("feedback and log", || {
            input_probe.written() == b"RETURN" && log_probe.written() == b"RETURN"
        });
        input_probe.give_all(blocks(1, QUEUE_BLOCKS + 2).0);
        wait_until("full slow FIFO", || {
            input_probe.blocks_read.load(Ordering::SeqCst) == QUEUE_BLOCKS + 2
        });
        let stop = Arc::clone(&server.stop);
        let handle = std::thread::spawn(move || server.stop());
        wait_until("stop requested", || stop.is_set());
        gate.open();
        let status = handle.join().unwrap();
        assert!(slow_probe.written().ends_with(&[7]));
        assert!(fast_probe.written().ends_with(&[7]));
        assert_eq!(log_probe.written(), b"RETURN");
        assert_sums(&status, Some(2));
    }
    #[test]
    fn command_panic_keeps_completed_actions_and_stops_native_calls() {
        let (mut output, probe) = test_stream();
        output.panic_from = Some(2);
        let mut worker = Worker::new(
            boxed(output),
            WINDOW,
            Arc::new(StopSignal::default()),
            false,
        );
        execute_local(
            &mut worker,
            &[Command::Text("A".into()), Command::Text("B".into())],
            true,
        );
        assert_eq!(lock(&worker.status).command_bytes_written, 3);
        assert_eq!(lock(&worker.status).command_bytes_dropped, 3);
        execute_local(&mut worker, &[Command::Text("C".into())], true);
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
        assert_eq!(lock(&worker.status).command_bytes_dropped, 6);
    }
    #[derive(Clone)]
    struct StopReadClock(Arc<Mutex<Instant>>);
    impl StopReadClock {
        fn new(time: Instant) -> Self {
            Self(Arc::new(Mutex::new(time)))
        }
        fn advance(&self, duration: Duration) {
            *self.0.lock().unwrap() += duration;
        }
    }
    impl ControlClock for StopReadClock {
        fn now(&self) -> Instant {
            *self.0.lock().unwrap()
        }
        fn sleep(&mut self, _: Duration) {
            panic!("stop receive does not sleep");
        }
    }

    fn stop_read_input(
        chunks: impl IntoIterator<Item = Vec<u8>>,
        steps: impl IntoIterator<Item = Duration>,
    ) -> (Worker, Arc<Probe>, StopReadClock) {
        let (mut stream, probe) = test_stream();
        let clock = StopReadClock::new(Instant::now());
        stream.serial_stop_read = true;
        stream.read_clock = Some((clock.clone(), steps.into_iter().collect()));
        probe.give_all(chunks);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands
            .set(vec![vec![Command::Hex(vec![7])]])
            .unwrap();
        stop.set(clock.now(), WRITE_OUT_ROOM);
        (Worker::new(boxed(stream), WINDOW, stop, true), probe, clock)
    }

    fn collect_stop_data(
        queue: &Queue,
        receiver: &Receiver<Work>,
        stop: &Arc<StopSignal>,
    ) -> (Worker, Arc<Probe>) {
        let (stream, probe) = test_stream();
        let mut worker = Worker::new(boxed(stream), WINDOW, Arc::clone(stop), false);
        worker.status = Arc::clone(&queue.status);
        for item in receiver.try_iter() {
            worker.work(item);
        }
        (worker, probe)
    }

    #[test]
    fn serial_stop_read_captures_split_input_until_no_data() {
        // Opt-in policy: made-up ordinary chunks, split bytes, then no data.
        let (mut input, probe, clock) = stop_read_input(
            [b"other".to_vec(), b"la".to_vec(), b"ter".to_vec()],
            [Duration::from_millis(1); 4],
        );
        let (output, received, _) = command_queue(QUEUE_BLOCKS);
        let (log, logged, _) = command_queue(QUEUE_BLOCKS);
        let log = Some(log);
        let mut buffer = [0; 32];
        finish_stop_commands(
            &mut input,
            std::slice::from_ref(&output),
            &log,
            &mut buffer,
            &clock,
        );
        let (out, out_probe) = collect_stop_data(&output, &received, &input.stop);
        let (log_worker, log_probe) =
            collect_stop_data(log.as_ref().unwrap(), &logged, &input.stop);
        assert_eq!(out_probe.written(), b"otherlater");
        assert_eq!(log_probe.written(), b"otherlater");
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 4);
        assert_eq!(input.counter.read_bytes, 10);
        assert_eq!(lock(&out.status).bytes_written, 10);
        assert_eq!(lock(&log_worker.status).bytes_written, 10);
        assert_eq!(lock(&log_worker.status).command_bytes_written, 0);
        assert_eq!(lock(&input.status).command_bytes_written, 1);
        assert_eq!(lock(&input.status).command_bytes_dropped, 0);
        assert!(input.stop.draining());
        drop(out);
        drop(log_worker);
        drop(input);
        assert!(probe.dropped.load(Ordering::SeqCst));
        assert!(out_probe.dropped.load(Ordering::SeqCst));
        assert!(log_probe.dropped.load(Ordering::SeqCst));
    }

    #[test]
    fn serial_stop_read_budget_never_renews_and_zero_ends_it() {
        for (step, available, expected_reads) in [(POLL_TIME / 4, 32, 4), (Duration::ZERO, 0, 1)] {
            let (mut input, probe, clock) =
                stop_read_input(vec![vec![1]; available], vec![step; available + 1]);
            let start = clock.now();
            finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), expected_reads);
            assert_eq!(
                clock.now().duration_since(start),
                if available == 0 {
                    Duration::ZERO
                } else {
                    POLL_TIME
                }
            );
        }
        // Two legal short reads cross the window; a third may not begin.
        let (mut input, probe, clock) = stop_read_input(vec![vec![1]; 8], [POLL_TIME * 3 / 4; 8]);
        finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn serial_stop_read_uses_original_deadline_without_grace() {
        for (limit, expected_reads) in [(Duration::ZERO, 0), (POLL_TIME / 4, 3)] {
            let (mut input, probe, clock) =
                stop_read_input(vec![vec![1]; 32], [Duration::from_millis(1); 32]);
            let stop = Arc::new(StopSignal::default());
            stop.control.store(true, Ordering::Release);
            stop.commands
                .set(vec![vec![Command::Hex(vec![7])]])
                .unwrap();
            stop.set(clock.now(), limit);
            input.stop = stop;
            let end = *input.stop.end.get().unwrap();
            finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), expected_reads);
            assert_eq!(*input.stop.end.get().unwrap(), end);
        }
        let (mut input, probe, clock) = stop_read_input(vec![vec![1]; 4], [POLL_TIME; 4]);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands
            .set(vec![vec![Command::Hex(vec![7])]])
            .unwrap();
        stop.set(clock.now(), POLL_TIME / 2);
        input.stop = stop;
        finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn serial_stop_read_no_commands_no_wire_and_default_policy() {
        for (commands, expected_reads) in [
            (Vec::new(), 0),
            (vec![Command::Hex(Vec::new())], 1),
            (vec![Command::Wait(Duration::ZERO)], 1),
        ] {
            let (mut input, probe, clock) =
                stop_read_input(vec![vec![1]; 8], [Duration::from_millis(1); 8]);
            let stop = Arc::new(StopSignal::default());
            stop.control.store(true, Ordering::Release);
            stop.commands.set(vec![commands]).unwrap();
            stop.set(clock.now(), WRITE_OUT_ROOM);
            input.stop = stop;
            finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), expected_reads);
        }
        let (mut stream, probe) = test_stream();
        stream.serial_stop_read = false;
        probe.give_all(vec![vec![1]; 8]);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands
            .set(vec![vec![Command::Hex(vec![7])]])
            .unwrap();
        stop.set(Instant::now(), WRITE_OUT_ROOM);
        let mut input = Worker::new(boxed(stream), WINDOW, stop, true);
        finish_stop_commands(
            &mut input,
            &[],
            &None,
            &mut [0; 16],
            &StopReadClock::new(Instant::now()),
        );
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn serial_stop_read_fresh_success_ignores_latched_error() {
        let (mut input, probe, clock) =
            stop_read_input(vec![vec![1]; 3], [Duration::from_millis(1); 4]);
        assert!(
            !input.command(&[Command::Hex(vec![8])], |_| Err(Error::CommandExecution(
                "cancelled"
            )))
        );
        assert!(lock(&input.status).command_error.is_some());
        finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 4);
        assert_eq!(lock(&input.status).command_bytes_written, 1);
        assert_eq!(lock(&input.status).command_bytes_dropped, 1);
    }

    #[test]
    fn nmea_success_cannot_enable_serial_read_without_own_stop_success() {
        for (actions, expected_reads) in [
            (Vec::new(), 0),
            (vec![Command::Wait(Duration::ZERO)], 1),
            (vec![Command::Hex(vec![7])], 1),
        ] {
            let (mut stream, probe) = test_stream();
            stream.serial_stop_read = true;
            stream.takes = [Take::All, Take::Nothing].into();
            probe.give_all(vec![vec![1]; 4]);
            let stop = Arc::new(StopSignal::default());
            stop.control.store(true, Ordering::Release);
            stop.commands.set(vec![actions]).unwrap();
            let mut input = Worker::new(boxed(stream), WINDOW, stop.clone(), true);
            set_nmea(&mut input, nmea_clock(0), NMEA_MIN_CYCLE);
            input.request(Some(0));
            assert!(lock(&input.status).command_bytes_written > 0);
            stop.set(Instant::now(), WRITE_OUT_ROOM);
            finish_stop_commands(
                &mut input,
                &[],
                &None,
                &mut [0; 16],
                &StopReadClock::new(Instant::now()),
            );
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), expected_reads);
        }
    }

    #[test]
    fn nmea_loss_does_not_suppress_fresh_serial_stop_success() {
        let (mut stream, probe) = test_stream();
        stream.serial_stop_read = true;
        stream.takes = [Take::Nothing, Take::All].into();
        probe.give_all(vec![vec![1]; 3]);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands
            .set(vec![vec![Command::Hex(vec![7])]])
            .unwrap();
        let mut input = Worker::new(boxed(stream), WINDOW, stop.clone(), true);
        let clock = nmea_clock(0);
        set_nmea(&mut input, clock.clone(), NMEA_MIN_CYCLE);
        input.request(Some(0));
        let loss = lock(&input.status).command_bytes_dropped;
        assert!(loss > 0 && lock(&input.status).command_error.is_none());
        stop.set(Instant::now(), WRITE_OUT_ROOM);
        let end = *stop.end.get().unwrap();
        finish_stop_commands(
            &mut input,
            &[],
            &None,
            &mut [0; 16],
            &StopReadClock::new(Instant::now()),
        );
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 4);
        assert_eq!(lock(&input.status).command_bytes_written, 1);
        assert_eq!(lock(&input.status).command_bytes_dropped, loss);
        clock.advance(1000);
        input.request(Some(clock.tick()));
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 2);
        assert_eq!(*stop.end.get().unwrap(), end);
    }

    #[test]
    fn nmea_native_failure_prevents_stop_write_and_read() {
        let (mut stream, probe) = test_stream();
        stream.serial_stop_read = true;
        stream.fail_write = true;
        probe.give_all(vec![vec![1]; 3]);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands
            .set(vec![vec![Command::Hex(vec![7])]])
            .unwrap();
        let mut input = Worker::new(boxed(stream), WINDOW, stop.clone(), true);
        set_nmea(&mut input, nmea_clock(0), NMEA_MIN_CYCLE);
        input.request(Some(0));
        let first = input.failed.clone();
        assert!(first.is_some());
        stop.set(Instant::now(), WRITE_OUT_ROOM);
        finish_stop_commands(
            &mut input,
            &[],
            &None,
            &mut [0; 16],
            &StopReadClock::new(Instant::now()),
        );
        input.request(Some(1000));
        assert_eq!(input.failed, first);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn serial_stop_read_fresh_result_rejects_failed_batches() {
        for kind in [
            "short", "native", "panic", "cancel", "invalid", "wait", "baud", "empty",
        ] {
            let (mut stream, probe) = test_stream();
            if kind == "short" {
                stream.take = Take::Half;
            }
            stream.fail_write = kind == "native";
            stream.panic_from = (kind == "panic").then_some(1);
            let mut worker =
                Worker::new(boxed(stream), WINDOW, Arc::new(StopSignal::default()), true);
            let actions = match kind {
                "invalid" => vec![Command::Baudrate(1)],
                "wait" => vec![Command::Wait(Duration::ZERO)],
                "baud" => vec![Command::Baudrate(9600)],
                "empty" => vec![Command::Hex(Vec::new())],
                _ => vec![Command::Hex(vec![1, 2])],
            };
            let sent = worker.command(&actions, |_| {
                if kind == "cancel" {
                    Err(Error::CommandExecution("cancelled"))
                } else {
                    Ok(())
                }
            });
            assert!(!sent, "{kind}");
            if kind == "native" || kind == "panic" {
                assert_eq!(worker.read(&mut [0; 8]), 0);
                assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
            }
        }
    }

    #[test]
    fn serial_stop_read_failed_stop_keeps_only_the_old_poll() {
        for kind in ["short", "native", "panic", "invalid", "deadline", "closed"] {
            let (mut stream, probe) = test_stream();
            stream.serial_stop_read = true;
            if kind == "short" {
                stream.take = Take::Half;
            }
            stream.fail_write = kind == "native";
            stream.panic_from = (kind == "panic").then_some(1);
            if kind == "closed" {
                *probe.state.lock().unwrap() = Some(StreamState::Closed);
            }
            probe.give_all(vec![vec![1]; 8]);
            let mut actions = vec![Command::Hex(vec![7, 8])];
            if kind == "invalid" {
                actions.insert(0, Command::Baudrate(1));
            }
            let stop = Arc::new(StopSignal::default());
            stop.control.store(true, Ordering::Release);
            stop.commands.set(vec![actions]).unwrap();
            stop.set(Instant::now(), WRITE_OUT_ROOM);
            let mut input = Worker::new(boxed(stream), WINDOW, stop, true);
            if kind == "deadline" {
                input.command_limit = Duration::ZERO;
            }
            finish_stop_commands(
                &mut input,
                &[],
                &None,
                &mut [0; 16],
                &StopReadClock::new(Instant::now()),
            );
            let failed = kind == "native" || kind == "panic";
            assert_eq!(
                probe.read_calls.load(Ordering::SeqCst),
                usize::from(!failed)
            );
            let status = lock(&input.status);
            assert_eq!(
                status.command_bytes_written + status.command_bytes_dropped,
                2
            );
            assert_eq!(
                status.command_bytes_dropped,
                match kind {
                    "short" => 1,
                    "closed" => 0,
                    _ => 2,
                }
            );
        }
    }

    #[test]
    fn serial_stop_read_native_error_and_disconnect_end_window() {
        for failure in [true, false] {
            let (mut stream, probe) = test_stream();
            let clock = StopReadClock::new(Instant::now());
            stream.serial_stop_read = true;
            stream.read_clock = Some((clock.clone(), vec![Duration::from_millis(1); 8].into()));
            if failure {
                stream.fail_read_from = Some(2);
            } else {
                stream.close_after_read = Some(2);
            }
            probe.give_all(vec![vec![1]; 8]);
            let stop = Arc::new(StopSignal::default());
            stop.control.store(true, Ordering::Release);
            stop.commands
                .set(vec![vec![Command::Hex(vec![7])]])
                .unwrap();
            stop.set(clock.now(), WRITE_OUT_ROOM);
            let mut input = Worker::new(boxed(stream), WINDOW, stop, true);
            finish_stop_commands(&mut input, &[], &None, &mut [0; 16], &clock);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), 2);
            assert_eq!(input.failed.is_some(), failure);
        }
    }

    #[test]
    fn serial_stop_read_full_or_waiting_queues_preserve_flow_policy() {
        for waiting in [false, true] {
            let (mut input, probe, clock) =
                stop_read_input([b"new".to_vec()], [Duration::from_millis(1); 2]);
            let (mut queue, receiver, _) = command_queue(1);
            queue.wait = waiting;
            queue
                .sender
                .send(Work::Data(Arc::from(&b"old"[..])))
                .unwrap_or_else(|_| panic!("queue"));
            finish_stop_commands(
                &mut input,
                std::slice::from_ref(&queue),
                &None,
                &mut [0; 16],
                &clock,
            );
            assert_eq!(
                probe.read_calls.load(Ordering::SeqCst),
                if waiting { 0 } else { 2 }
            );
            assert_eq!(lock(&queue.status).dropped, if waiting { 0 } else { 3 });
            assert!(matches!(receiver.try_recv(),Ok(Work::Data(bytes)) if &*bytes==b"old"));
        }
    }

    #[test]
    fn serial_stop_read_waits_for_output_stops_despite_output_failure() {
        struct AfterStopsClock {
            clock: StopReadClock,
            order: Arc<Mutex<Vec<usize>>>,
            input: Arc<Probe>,
            supplied: AtomicBool,
        }
        impl ControlClock for AfterStopsClock {
            fn now(&self) -> Instant {
                assert_eq!(*self.order.lock().unwrap(), [0, 1]);
                if !self.supplied.swap(true, Ordering::SeqCst) {
                    self.input
                        .give_all([b"other".to_vec(), b"la".to_vec(), b"ter".to_vec()]);
                }
                self.clock.now()
            }
            fn sleep(&mut self, _: Duration) {
                panic!("stop receive does not sleep");
            }
        }
        let (mut input, probe, clock) = stop_read_input([], [Duration::from_millis(1); 64]);
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands
            .set(vec![
                vec![Command::Hex(vec![7])],
                vec![Command::Hex(vec![8])],
                vec![Command::Hex(vec![9])],
            ])
            .unwrap();
        stop.set(clock.now(), WRITE_OUT_ROOM);
        input.stop = Arc::clone(&stop);
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut outputs = Vec::new();
        let mut handles = Vec::new();
        for index in 0..2 {
            let (queue, receiver, _) = command_queue(QUEUE_BLOCKS);
            let (mut stream, out_probe) = test_stream();
            stream.fail_write = index == 0;
            let mut worker = Worker::new(boxed(stream), WINDOW, Arc::clone(&stop), false);
            worker.status = Arc::clone(&queue.status);
            let order = Arc::clone(&order);
            let input_probe = Arc::clone(&probe);
            handles.push(std::thread::spawn(move || {
                for work in receiver {
                    if matches!(work, Work::Commands(..)) {
                        assert_eq!(input_probe.written(), [7]);
                        order.lock().unwrap().push(index);
                    }
                    worker.work(work);
                }
                (worker, out_probe)
            }));
            outputs.push(queue);
        }
        let clock = AfterStopsClock {
            clock,
            order,
            input: Arc::clone(&probe),
            supplied: AtomicBool::new(false),
        };
        finish_stop_commands(&mut input, &outputs, &None, &mut [0; 32], &clock);
        assert_eq!(input.counter.read_bytes, 10);
        assert!(clock.supplied.load(Ordering::SeqCst));
        drop(outputs);
        for (index, handle) in handles.into_iter().enumerate() {
            let (worker, out_probe) = handle.join().unwrap();
            let status = lock(&worker.status);
            assert_eq!(status.bytes_written + status.dropped, 10);
            assert_eq!(
                status.command_bytes_written + status.command_bytes_dropped,
                1
            );
            if index == 0 {
                assert_eq!(status.dropped, 10);
                assert!(status.command_error.is_some());
            } else {
                assert_eq!(out_probe.written(), b"\x09otherlater");
                assert!(status.command_error.is_none());
            }
        }
    }

    #[test]
    fn serial_stop_read_full_and_disconnected_logs_count_each_byte_once() {
        for disconnected in [false, true] {
            let (mut input, _, clock) =
                stop_read_input([b"new".to_vec()], [Duration::from_millis(1); 2]);
            let (output, received, _) = command_queue(QUEUE_BLOCKS);
            let (log, logged, _) = command_queue(1);
            let logged = if disconnected {
                drop(logged);
                None
            } else {
                log.sender
                    .send(Work::Data(Arc::from(&b"old"[..])))
                    .unwrap_or_else(|_| panic!("queue"));
                Some(logged)
            };
            let log = Some(log);
            finish_stop_commands(
                &mut input,
                std::slice::from_ref(&output),
                &log,
                &mut [0; 16],
                &clock,
            );
            let (out, probe) = collect_stop_data(&output, &received, &input.stop);
            assert_eq!(probe.written(), b"new");
            assert_eq!(lock(&out.status).bytes_written, input.counter.read_bytes);
            assert_eq!(lock(&log.as_ref().unwrap().status).dropped, 3);
            assert_eq!(lock(&input.status).command_bytes_written, 1);
            if let Some(logged) = logged {
                assert!(matches!(logged.try_recv(),Ok(Work::Data(bytes)) if &*bytes==b"old"));
            }
        }
    }

    #[test]
    fn serial_stop_read_late_data_gets_no_new_write_out_grace() {
        let (mut input, probe, clock) = stop_read_input([b"late".to_vec()], [POLL_TIME]);
        // Put both fake receive bounds before real time, so delivery is expired.
        *clock.0.lock().unwrap() -= WRITE_OUT_ROOM;
        let stop = Arc::new(StopSignal::default());
        stop.control.store(true, Ordering::Release);
        stop.commands
            .set(vec![vec![Command::Hex(vec![7])]])
            .unwrap();
        stop.set(clock.now(), POLL_TIME / 2);
        input.stop = stop;
        let end = *input.stop.end.get().unwrap();
        let (output, received, _) = command_queue(QUEUE_BLOCKS);
        let (log, logged, _) = command_queue(QUEUE_BLOCKS);
        let log = Some(log);
        finish_stop_commands(
            &mut input,
            std::slice::from_ref(&output),
            &log,
            &mut [0; 16],
            &clock,
        );
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 1);
        assert_eq!(*input.stop.end.get().unwrap(), end);
        for (queue, receiver) in [(&output, &received), (log.as_ref().unwrap(), &logged)] {
            let (worker, sink) = collect_stop_data(queue, receiver, &input.stop);
            assert!(sink.written().is_empty());
            assert_eq!(lock(&worker.status).dropped, input.counter.read_bytes);
            assert_eq!(lock(&worker.status).bytes_written, 0);
            assert_eq!(lock(&worker.status).command_bytes_dropped, 0);
        }
    }

    #[test]
    fn ntrips_worker_counts_once_through_start_streams() {
        let (input, input_probe) = test_stream();
        let (source, script) = crate::ntrip::source_tests::scripted_source();
        let output = StreamSpec::new(
            parse_stream("ntrips://:pw@127.0.0.1:2102/MOUNT", Direction::Output)
                .unwrap()
                .0,
        );
        let config = ServerConfig::new(spec(INPUT_TEXT), vec![output]);
        let server =
            StreamServer::start_streams(config, boxed(input), vec![source], vec![None, None])
                .unwrap();
        input_probe.give(b"AAAA");
        wait_until("pre-OK drop", || server.status().streams[1].dropped == 4);
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"OK\r\n".to_vec());
        wait_until("source ready", || {
            matches!(
                server.status().streams[1].state,
                StreamState::Connected | StreamState::Active
            )
        });
        input_probe.give(b"BBB");
        wait_until("ready block", || {
            server.status().streams[1].bytes_written == 3
        });
        script.lock().unwrap().takes.push_back((2, true));
        input_probe.give(b"CCCCC");
        wait_until("prefix counted", || {
            let status = server.status();
            status.streams[1].bytes_written == 5 && status.streams[1].dropped == 7
        });
        {
            let mut s = script.lock().unwrap();
            s.now += Duration::from_millis(50);
            s.incoming.push_back(b"OK\r\n".to_vec());
        }
        wait_until("source recovered", || {
            matches!(
                server.status().streams[1].state,
                StreamState::Connected | StreamState::Active
            )
        });
        input_probe.give(b"DD");
        wait_until("recovered block", || {
            server.status().streams[1].bytes_written == 7
        });
        let status = server.stop();
        assert_eq!(status.streams[0].bytes_read, 14);
        assert_eq!(status.streams[1].bytes_written, 7);
        assert_eq!(status.streams[1].dropped, 7);
        assert_eq!(status.streams[1].command_bytes_written, 0);
        assert_eq!(status.streams[1].command_bytes_dropped, 0);
        assert!(status.streams[1].command_error.is_none());
        let s = script.lock().unwrap();
        assert_eq!(s.writes.len(), 5);
        assert_eq!(s.writes[0], s.writes[3]);
        assert_eq!(s.writes[1], b"BBB");
        assert_eq!(s.writes[2], b"CC");
        assert_eq!(s.writes[4], b"DD");
    }

    #[test]
    fn ntrips_idle_one_poll_per_cycle_and_no_getter_io() {
        let (mut output, probe) = test_stream();
        output.state = StreamState::Waiting;
        let mut worker = Worker::new(
            boxed(output),
            WINDOW,
            Arc::new(StopSignal::default()),
            false,
        );
        worker.poll_idle = true;
        worker.source_only = true;
        let back = ReadBack {
            log: None,
            relay: None,
        };
        worker.publish();
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
        for count in 1..=2 {
            read_back(&mut worker, &back, &mut [0; 8]);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), count);
        }
        worker.stop.set(Instant::now(), Duration::from_secs(10));
        read_back(&mut worker, &back, &mut [0; 8]);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 2);
        for failed in [false, true] {
            let (mut output, probe) = test_stream();
            output.state = StreamState::Error;
            let mut worker = Worker::new(
                boxed(output),
                WINDOW,
                Arc::new(StopSignal::default()),
                false,
            );
            worker.poll_idle = true;
            worker.source_only = true;
            if failed {
                worker.panicked();
            } else {
                worker.failed = Some("failed".into());
            }
            read_back(&mut worker, &back, &mut [0; 8]);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn ntrips_stop_disconnected_data_and_controls_do_not_connect() {
        for phase in [false, true] {
            let (source, script) = crate::ntrip::source_tests::scripted_source();
            let stop = Arc::new(StopSignal::default());
            stop.control.store(phase, Ordering::Release);
            let mut worker = Worker::new(source, WINDOW, Arc::clone(&stop), false);
            worker.poll_idle = true;
            worker.source_only = true;
            stop.set(Instant::now(), Duration::from_secs(10));
            worker.deliver(&Arc::from(b"DATA".as_slice()));
            worker.command(&[Command::Text("STOP".into())], |_| Ok(()));
            assert_eq!(script.lock().unwrap().attempts, 0);
            let status = lock(&worker.status);
            assert_eq!(status.dropped, 4);
            assert_eq!(status.command_bytes_written, 0);
            assert_eq!(status.command_bytes_dropped, 6);
            assert!(status.command_error.is_some());
        }
        let (source, script) = crate::ntrip::source_tests::scripted_source();
        script
            .lock()
            .unwrap()
            .incoming
            .push_back(b"OK\r\n".to_vec());
        let stop = Arc::new(StopSignal::default());
        let mut worker = Worker::new(source, WINDOW, Arc::clone(&stop), false);
        worker.poll_idle = true;
        worker.source_only = true;
        worker.read(&mut [0; 8]);
        assert!(worker.connected());
        stop.set(Instant::now(), Duration::ZERO);
        worker.deliver(&Arc::from(b"EXPIRED".as_slice()));
        assert_eq!(script.lock().unwrap().writes.len(), 1);
        assert_eq!(lock(&worker.status).dropped, 7);
    }
    #[test]
    fn ntripc_aggregate_accounting() {
        for reverse in [false, true] {
            let (input, input_probe) = test_stream();
            let (caster, harness) = crate::ntrip::caster_tests::scripted_caster();
            let output = StreamSpec::new(
                parse_stream("ntripc://user:pw@127.0.0.1:2101/MOUNT", Direction::Output)
                    .unwrap()
                    .0,
            );
            let config = ServerConfig::new(spec(INPUT_TEXT), vec![output]);
            let server =
                StreamServer::start_streams(config, boxed(input), vec![caster], vec![None, None])
                    .unwrap();
            input_probe.give(b"AAAA");
            wait_until("caster pre-join drop", || {
                server.status().streams[1].dropped == 4
            });
            let first = harness.lock().unwrap().add_client();
            wait_until("caster ready", || {
                server.status().streams[1].state == StreamState::Connected
            });
            input_probe.give(b"BBB");
            wait_until("caster first block", || {
                server.status().streams[1].bytes_written == 3
            });
            let second = harness.lock().unwrap().add_client();
            // Wait for second ICY before assigning application-send events.
            wait_until("second caster ready", || {
                second.lock().unwrap().written == b"ICY 200 OK\r\n"
            });
            for (client, prefix) in [
                (&first, if reverse { 5 } else { 3 }),
                (&second, if reverse { 3 } else { 5 }),
            ] {
                client.lock().unwrap().sends.extend([
                    (Duration::ZERO, Ok(prefix)),
                    (Duration::ZERO, Err(std::io::ErrorKind::BrokenPipe.into())),
                ]);
            }
            input_probe.give(b"CCCCCCCC");
            wait_until("caster largest prefix", || {
                let status = server.status();
                status.streams[1].bytes_written == 8 && status.streams[1].dropped == 7
            });
            harness.lock().unwrap().clear();
            let recovered = harness.lock().unwrap().add_client();
            wait_until("caster recovered", || {
                server.status().streams[1].state == StreamState::Connected
            });
            input_probe.give(b"DD");
            wait_until("caster new block only", || {
                server.status().streams[1].bytes_written == 10
            });
            assert_eq!(recovered.lock().unwrap().written, b"ICY 200 OK\r\nDD");
            harness.lock().unwrap().clear();
            let a = harness.lock().unwrap().add_client();
            let b = harness.lock().unwrap().add_client();
            wait_until("caster fanout ready", || {
                a.lock().unwrap().written == b"ICY 200 OK\r\n"
                    && b.lock().unwrap().written == b"ICY 200 OK\r\n"
            });
            let failed = if reverse { a } else { b };
            failed
                .lock()
                .unwrap()
                .sends
                .push_back((Duration::ZERO, Err(std::io::ErrorKind::BrokenPipe.into())));
            input_probe.give(b"EEEEEE");
            wait_until("caster full receiver counted once", || {
                server.status().streams[1].bytes_written == 16
            });
            let status = server.stop();
            assert_eq!(status.streams[0].bytes_read, 23);
            assert_eq!(status.streams[1].bytes_written, 16);
            assert_eq!(status.streams[1].dropped, 7);
            assert_eq!(status.streams[1].bytes_read, 0);
            assert_eq!(status.streams[1].command_bytes_written, 0);
            assert_eq!(status.streams[1].command_bytes_dropped, 0);
            assert_eq!(
                status.streams[1].bytes_written + status.streams[1].dropped,
                status.streams[0].bytes_read
            );
        }
    }

    #[test]
    fn ntripc_idle_one_pass_and_stopped_or_failed_no_io() {
        let back = ReadBack {
            log: None,
            relay: None,
        };
        let (mut output, probe) = test_stream();
        output.state = StreamState::Waiting;
        let mut worker = Worker::new(
            boxed(output),
            WINDOW,
            Arc::new(StopSignal::default()),
            false,
        );
        worker.poll_idle = true;
        worker.publish();
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
        for count in 1..=2 {
            read_back(&mut worker, &back, &mut [0; 8]);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), count);
        }
        worker.stop.set(Instant::now(), Duration::from_secs(10));
        read_back(&mut worker, &back, &mut [0; 8]);
        assert_eq!(probe.read_calls.load(Ordering::SeqCst), 2);
        for panic in [false, true] {
            let (mut output, probe) = test_stream();
            output.state = StreamState::Waiting;
            let mut worker = Worker::new(
                boxed(output),
                WINDOW,
                Arc::new(StopSignal::default()),
                false,
            );
            worker.poll_idle = true;
            if panic {
                worker.panicked();
            } else {
                worker.failed = Some("failed".into());
            }
            read_back(&mut worker, &back, &mut [0; 8]);
            assert_eq!(probe.read_calls.load(Ordering::SeqCst), 0);
        }
        // Already expired data has no write or request progress.
        let (output, probe) = test_stream();
        let stop = Arc::new(StopSignal::default());
        let mut worker = Worker::new(boxed(output), WINDOW, Arc::clone(&stop), false);
        worker.poll_idle = true;
        stop.set(Instant::now(), Duration::ZERO);
        worker.deliver(&Arc::from(b"OLD".as_slice()));
        assert_eq!(probe.write_calls.load(Ordering::SeqCst), 0);
        assert_eq!(lock(&worker.status).dropped, 3);
    }

    #[test]
    fn ntripc_queued_stop_write_can_accept_without_extra_idle_pass() {
        let (caster, harness) = crate::ntrip::caster_tests::scripted_caster();
        let peer = harness.lock().unwrap().add_client();
        let stop = Arc::new(StopSignal::default());
        let mut worker = Worker::new(caster, WINDOW, Arc::clone(&stop), false);
        worker.poll_idle = true;
        stop.set(Instant::now(), Duration::from_secs(10));
        assert!(!worker.connected());
        worker.deliver(&Arc::from(b"DATA".as_slice()));
        assert_eq!(peer.lock().unwrap().written, b"ICY 200 OK\r\nDATA");
        assert_eq!(lock(&worker.status).bytes_written, 4);
        assert_eq!(lock(&worker.status).dropped, 0);
        let back = ReadBack {
            log: None,
            relay: None,
        };
        read_back(&mut worker, &back, &mut [0; 8]);
        assert_eq!(peer.lock().unwrap().reads, 1);
    }
}
