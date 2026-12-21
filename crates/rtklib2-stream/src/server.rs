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
//! # In-memory relay and a failed output
//!
//! Two outputs receive one byte source. One collects bytes. The other returns an I/O
//! error. Poll input progress, then stop and join so queued writes finish in order.
//! A deadline bounds the wait. Successful writes confirm local acceptance. Remote
//! peer acknowledgement depends on the transport protocol.
//!
//! ```
//! use std::io::{self, Cursor, Read, Write};
//! use std::sync::{Arc, Mutex};
//! use std::time::{Duration, Instant};
//! use rtklib2_stream::path::StreamPath;
//! use rtklib2_stream::server::{ServerConfig, StreamServer, StreamSpec};
//! use rtklib2_stream::stdio::{StdinStream, StdoutStream};
//! use rtklib2_stream::stream::StreamState;
//!
//! struct Capture(Arc<Mutex<Vec<u8>>>);
//! impl Write for Capture {
//!     fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
//!         self.0.lock().map_err(|_| io::Error::other("capture lock"))?
//!             .extend_from_slice(bytes);
//!         Ok(bytes.len())
//!     }
//!     fn flush(&mut self) -> io::Result<()> { Ok(()) }
//! }
//! struct ClosedSink;
//! impl Write for ClosedSink {
//!     fn write(&mut self, _: &[u8]) -> io::Result<usize> {
//!         Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed sink"))
//!     }
//!     fn flush(&mut self) -> io::Result<()> { Ok(()) }
//! }
//! let bytes = b"first\nsecond\n";
//! let input = Cursor::new(b"first\n".to_vec()).chain(Cursor::new(b"second\n".to_vec()));
//! let captured = Arc::new(Mutex::new(Vec::new()));
//! let spec = || StreamSpec::new(StreamPath::Stdio);
//! let config = ServerConfig::new(spec(), vec![spec(), spec()]);
//! let server = StreamServer::start_streams(
//!     config,
//!     Box::new(StdinStream::from_reader(input)?),
//!     vec![Box::new(StdoutStream::from_writer(Capture(Arc::clone(&captured)))),
//!          Box::new(StdoutStream::from_writer(ClosedSink))],
//!     vec![None, None, None],
//! )?;
//! let deadline = Instant::now() + Duration::from_secs(30);
//! while server.status().streams[0].bytes_read < bytes.len() as u64
//!     && Instant::now() < deadline {
//!     std::thread::yield_now();
//! }
//! // Always stop, including when the bounded wait did not observe the input.
//! let final_status = server.stop();
//! assert_eq!(final_status.streams[0].bytes_read, bytes.len() as u64);
//! assert_eq!(final_status.streams[1].bytes_written, bytes.len() as u64);
//! assert_eq!(final_status.streams[1].dropped, 0);
//! assert_eq!(final_status.streams[2].state, StreamState::Error);
//! assert_eq!(final_status.streams[2].bytes_written, 0);
//! assert_eq!(final_status.streams[2].dropped, bytes.len() as u64);
//! assert_eq!(*captured.lock().map_err(|_| io::Error::other("capture lock"))?, bytes);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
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
use rtklib2_core::coord::EcefPosition;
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
///
/// Checked ECEF input stays typed through request setup:
///
/// ```
/// use core::time::Duration;
/// use rtklib2_core::{consts::RE_WGS84, coord::EcefPosition};
/// use rtklib2_stream::server::NmeaRequest;
///
/// let request = NmeaRequest {
///     position_ecef: EcefPosition::try_new(RE_WGS84, 0.0, 0.0)?,
///     cycle: Duration::from_secs(1),
/// };
/// assert_eq!(request.position_ecef.x_m(), RE_WGS84);
/// # Ok::<(), rtklib2_core::Error>(())
/// ```
///
/// Geodetic fields cannot stand in for ECEF coordinates:
///
/// ```compile_fail,E0308
/// use core::time::Duration;
/// use rtklib2_core::coord::Geodetic;
/// use rtklib2_stream::server::NmeaRequest;
///
/// let request = NmeaRequest {
///     position_ecef: Geodetic::from_raw([0.0; 3]),
///     cycle: Duration::ZERO,
/// };
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct NmeaRequest {
    /// Fixed ECEF position (m), in caller's source frame and epoch convention.
    /// Active components and their geodetic result must be finite. Raw origin allowed.
    pub position_ecef: EcefPosition,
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
        let position = ecef_to_geodetic(&self.position_ecef).into_array();
        if !self
            .position_ecef
            .as_array()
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

/// Input loop routes accepted positive blocks from ordinary reads to outputs and
/// the raw input log (C `src/streamsvr.c:507-522`). It writes relay-back bytes
/// (533-535), then waits for the rest of the cycle (553). Stop is checked after
/// the read, as C does (507). Rejected blocks enter no queue. Raw outputs and the
/// input log count rejected bytes in `dropped`. Converted outputs use
/// `discarded_input_bytes` (KD-SV4). A check after routing prevents another read
/// when stop came during routing.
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
mod tests;
