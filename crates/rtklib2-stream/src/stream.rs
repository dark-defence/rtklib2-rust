//! The byte stream interface and the stream kinds file, standard input and output,
//! serial port, TCP server, TCP client, NTRIP client/source/caster and UDP.
//!
//! [`ByteStream`] is the one interface of every stream kind: read bytes, write bytes,
//! state. [`open_stream`] opens a parsed [`StreamPath`]. It is the port of the C
//! functions `stropen`, `strread`, `strwrite`, `strstat` and `strsetopt`
//! (`src/stream.c` lines 2805, 2906, 2956, 3004 and 3112).
//!
//! # Known differences from C
//!
//! - KD-S1: a serial read error. C gives 0 bytes and the state stays 2
//!   (`readserial` line 532, `stateserial` line 570). The port gives `Err` from
//!   `read`, the state `Error` and the error text in `message()`.
//! - KD-S2: a serial write. C writes what the device takes, and a failure sets the
//!   state -1 (`writeserial` lines 555-561, `stateserial` line 570). The port writes
//!   all bytes or gives `Err` (at once on a device error, else after the 3 s timeout
//!   of [`SerialPort::write_all`](crate::serial::SerialPort::write_all)), and the state
//!   is `Error`.
//! - KD-S3: standard input. C on Windows reads nothing (`readfile` lines 837-838). The
//!   port reads it on every platform. At the end of input the port state is `Closed`
//!   and `message()` is `end of input`; C keeps the state 2 (`statefile` line 788) and
//!   reads 0 bytes.
//! - KD-S4: the end of a plain file. C sets the message `end` (`readfile` line 882);
//!   the port message is `end of file`. C sets it in the read that gives the last
//!   bytes when they are fewer than asked; the port sets it in the first read that
//!   gives 0 bytes. In both the message stays and no byte that is added to the file
//!   later is read. C reads with `fread` (line 879) and never clears the end-of-file
//!   indicator: no `clearerr`, no new open; the `fseek` of lines 859-861 runs only with
//!   a time tag file. By the C standard (C11 7.21.7.1, 7.21.8.1) and the macOS page
//!   `getc(3)` a read with the indicator set gives no byte. Not checked by a run of C:
//!   a C library that does not keep the indicator reads the added bytes.
//! - KD-S5: the length of the message. C cuts it at 1023 bytes (`MAXSTRMSG` 1024,
//!   `rtklib.h` line 284; `strstat` line 3012). The port keeps the whole text.
//! - KD-S6: a long serial port text. C copies the text before the first `:` into
//!   `port[128]` with no length check (`openserial` lines 387, 390) and on Unix opens
//!   `/dev/` and at most 122 bytes of it (line 460). The port opens `/dev/` and the
//!   whole text.
//! - KD-S7: after a failure of a serial port each later `read` and `write` gives `Err`
//!   of the same kind and text and does not use the device; the state stays `Error`
//!   and `message()` is the error text. C keeps the state -1 after a write failure
//!   (`writeserial` line 561, `stateserial` line 570) but uses the device again in each
//!   call; after a read failure its state stays 2 (line 532). The C message stays the
//!   device name (line 486; Windows line 458).
//! - KD-S8: a failed read of standard input. C gives 0 bytes and the state stays 2
//!   (`readfile` line 835, `statefile` line 788). The port gives `Err`, the state
//!   `Error` and the error text in `message()`, and each later `read` gives `Err`
//!   again.
//! - KD-S9: a failed read or write of a file, or a failed write of standard output. C
//!   gives the count of `fread` or `fwrite`, maybe 0 or a part, and the state stays 2
//!   (`readfile` line 879, `writefile` line 921, `statefile` line 788). The port gives
//!   `Err`, the state `Error` and the error text in `message()`; each later `read` and
//!   `write` gives `Err` of the same kind and text. A part of the bytes may be written
//!   before the `Err`. C does not check its writes to a time tag file (lines 660-662,
//!   933-941) or, in the margin of a swap, to the old file and its time tag file (lines
//!   927 and 945-953), and adds the record of a short write. The port gives `Err` when
//!   such a write fails, also after the data were written, and a failed write of the
//!   tag header is an open error with the name of the tag file. In a replay (`::T`) C
//!   takes a failed read of the time tag file as its end (lines 854-857) and does not
//!   check the size of the data file that it then takes (lines 858-861); the port gives
//!   `Err` for both, as for a failed read.
//! - KD-S10: the limits of a replay (`::T`). C casts the target tick, `(tick - tick of
//!   the open) * speed + start * 1000`, from `double` to `uint32_t` (`src/stream.c`
//!   line 848): undefined for a value of -1 or less, as with a negative speed `::x`,
//!   and for a value of 4294967296 or more (C11 6.3.1.4). The port cuts it to 0 or to
//!   4294967295, as the conversion instruction of ARM64 does (read, not run). For a
//!   record position before the read position C reads no byte, but it converts that
//!   difference from `long` to `int` (lines 874-875): more than 2 GiB before the read
//!   position the result depends on the compiler, and for a position of 8 bytes of 2^63
//!   or a little more, negative in C (KD-S13), the difference can overflow, which is
//!   undefined. The port reads no byte for every such position.
//! - KD-S11: a bad time tag file of a replay (`::T`): a header that cannot be read,
//!   that is shorter than 76 bytes, that does not start with `TIMETAG RTKLIB`, or whose
//!   fraction of a second is not finite or not in 0 to 1 (KD-T3 of
//!   `rtklib2_formats::timetag`). The open gives [`Error::Open`] with the name of the
//!   time tag file. C reads such a header and goes on (`src/stream.c` lines 641-651);
//!   after a short header or a failed read it keeps the time of the clock and gives all
//!   bytes of the data file at once.
//! - KD-S12: a failed open at a swap of an output file (`::S`): its data file, its time
//!   tag file or its folder cannot be made. When the data file cannot be made, C writes
//!   nothing at that write and at each later write (`src/stream.c` line 919) until a
//!   write after the margin of the old file gives a swap name other than the failed one
//!   (lines 760-768 and 911-917). With `::T` the old time tag file stays the current
//!   one after that failed open (line 624 returns before line 632) and closes with the
//!   old file after the margin (line 782); the later swap takes it as its old file
//!   (line 771) and closes it a second time in the same write (lines 915-916):
//!   undefined. When the time tag file cannot be made, C closes the new data file but
//!   keeps its pointer (line 635), and the writes from then on use it (undefined). The
//!   port gives `Err` at that write, the state `Error` and the error text in
//!   `message()`, and each later `write` gives `Err`, as for KD-S9.
//! - KD-S13: file positions past 2 GiB. C keeps the position of a file in a `long`
//!   (`ftell`, `src/stream.c` line 922). Where `long` has 32 bits (Windows, 32-bit
//!   Linux, 32-bit Android) `ftell` fails past 2 GiB: each later tag record gets the
//!   position -1, all bits set in its 4 or 8 bytes (lines 934-941), and a replay reads
//!   no byte past 2 GiB (lines 864 and 874). On 32-bit Linux a C build without large
//!   file support cannot write the data file past 2 GiB at all, and the C makefile of
//!   `str2str` asks for none (it sets no `_FILE_OFFSET_BITS=64`). On every system the
//!   port writes and reads data past 2 GiB, with the positions that C has where `long`
//!   has 64 bits: the true position, cut to its low 32 bits in a record of 4 bytes
//!   (line 935). A replay takes the position of a record as such a `long` (line 864): a
//!   position of 8 bytes of 2^63 or more is negative, as the position -1 of 8 bytes
//!   that C writes where `long` has 32 bits, and its record gives no byte (lines
//!   874-878); a position of 4 bytes stays positive, so -1 of 4 bytes is the limit
//!   4294967295, and the replay reads up to the end of the data file. In a data file of
//!   more than 4 GiB it stops at the position 4294967295 until a later record or the
//!   end of the time tag file gives a new limit, as C does where `long` has 64 bits.
//! - KD-S14: the end of a replay (`::T`). After the end of its time tag file a replay
//!   reads no record that is added to that file later. The end tick is 4294967295
//!   (`src/stream.c` line 857), and the compare of line 852 holds for it while the
//!   target tick is below 2147483648 or is 4294967295: at such a read the replay takes
//!   the size of the data file again as its limit, so it reads the bytes that are added
//!   to the data file (lines 857-861); at a target tick from 2147483648 to 4294967294
//!   it keeps its limit. A read of the data file that ends before the position of its
//!   record gives the bytes up to that end and the message `end of file`, and no more
//!   byte is read until the end of the time tag file (lines 879-883). C reads both
//!   files with `fread` and keeps their end-of-file indicators: by the C standard (C11
//!   7.21.7.1, 7.21.8.1) a read with the indicator set gives no byte, and only the
//!   `fseek` of lines 859-861 clears it for the data file (7.21.9.2). Not checked by a
//!   run of C: a C library that does not keep the indicator reads the added records and
//!   bytes.
//!

use std::io;
use std::net::SocketAddrV4;
use std::time::{Duration, Instant};

use rtklib2_core::time::Time;

use crate::Error;
use crate::clock::Clock;
use crate::file::FileStream;
use crate::ntrip::{NtripCasterStream, NtripClientStream, NtripServerStream};
use crate::path::{Direction, StreamPath, caster_host, without_user_part};
use crate::serial::{SerialPort, SerialSettings};
use crate::stdio::{StdinStream, StdoutStream};
use crate::tcp::{TcpClientStream, TcpServerStream, server_address};
use crate::udp::{UdpClientStream, UdpServerStream};

/// A stream is active this long after data moved (`TINTACT`, `src/stream.c` line 101).
const ACTIVE_WINDOW: Duration = Duration::from_millis(200);

/// How long a `read` waits for data at most. Start value, not tested on a receiver: the
/// C cycle of `str2str` is 10 ms (`opts[4]`, `str2str.c` line 295, `streamsvr.c` line
/// 658).
pub(crate) const POLL_TIME: Duration = Duration::from_millis(10);

/// Default timeout, 10 s (`opts[0]`, `str2str.c` line 295; `streamsvr.c` line 655).
pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_millis(10_000);
/// Default reconnect interval, 10 s (`opts[1]`, `str2str.c` line 295).
const DEFAULT_RECONNECT: Duration = Duration::from_millis(10_000);
/// Default window of the data rate, 2 s (`opts[2]`, `str2str.c` line 295).
const DEFAULT_RATE_WINDOW: Duration = Duration::from_millis(2_000);
/// Default buffer size, 32768 bytes (`opts[3]`, `str2str.c` line 295).
const DEFAULT_BUFFER_SIZE: usize = 32_768;
/// Default file swap margin, 30 s (`opts[6]`, `str2str.c` line 295; it goes to
/// `stropt[4]` at `streamsvr.c` line 656).
const DEFAULT_SWAP_MARGIN: Duration = Duration::from_secs(30);

/// Least timeout above 0 (`strsetopt`, `src/stream.c` line 3117).
const MIN_TIMEOUT: Duration = Duration::from_millis(1_000);
/// Least reconnect interval (`strsetopt`, `src/stream.c` line 3118).
const MIN_RECONNECT: Duration = Duration::from_millis(1_000);
/// Least window of the data rate (`strsetopt`, `src/stream.c` line 3119).
const MIN_RATE_WINDOW: Duration = Duration::from_millis(100);
/// Least buffer size (`strsetopt`, `src/stream.c` line 3120).
const MIN_BUFFER_SIZE: usize = 4_096;

/// Unix device folder of a serial port (`openserial`, `src/stream.c` line 460:
/// `sprintf(dev,"/dev/%.*s",...)`).
#[cfg(unix)]
const DEVICE_PREFIX: &str = "/dev/";

/// State of a stream (`strstat`, `src/stream.c` lines 3002-3037).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamState {
    /// Failed (C -1).
    Error,
    /// Closed (C 0).
    Closed,
    /// Waiting for a connection (C 1).
    Waiting,
    /// Open, no data in the last 200 ms (C 2).
    Connected,
    /// Open, data moved in the last 200 ms (C 3).
    Active,
}

/// A byte stream: one interface for every stream kind.
///
/// # Read contract
///
/// - `Ok(n)` with `n > 0` is data.
/// - `Ok(0)` is "no data in this call" (a read timeout, an empty buffer, an
///   interruption). The caller reads again.
/// - An end of stream never shows only as `Ok(0)`: the kind changes [`state`] and
///   [`message`] in the same call, or `read` gives `Err`. A timeout and an end of
///   stream never look the same.
/// - Exception, as C `readfile` (`src/stream.c` lines 817-886): a plain file at its
///   end gives `Ok(0)` and stays [`StreamState::Connected`] (`Active` within 200 ms of
///   data); [`message`] is `end of file` from then on, and bytes that are added to the
///   file later are not read (KD-S4).
/// - UDP has no EOF: a zero-length datagram also gives `Ok(0)` without a state
///   change. Each read takes at most one packet; see [`udp`](crate::udp).
///
/// A stream opened for output gives `Ok(0)` from `read`, and a stream opened for input
/// gives `Ok(0)` from `write`, with no change of the state (C `strread` line 2914 and
/// `strwrite` line 2964). Standard input and output are such streams: C opens them as a
/// file with an empty path (`src/stream.c` lines 608-610). A serial port and the
/// TCP kinds work both ways, whatever the direction: C `strsvrstart` opens every kind
/// but a file for read and write (`src/streamsvr.c` lines 685-690).
///
/// [`state`]: ByteStream::state
/// [`message`]: ByteStream::message
pub trait ByteStream: Send {
    /// Reads bytes into `buffer` and gives how many were read.
    ///
    /// Ordinary data reads use short poll time (10 ms). Network setup can also
    /// send bounded protocol replies; see [`ntrip`](crate::ntrip).
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the read fails. After an `Err` the stream has failed: the
    /// state is `Error`, `message()` is the error text, and each later `read` or
    /// `write` that the direction allows gives `Err` of the same kind and text (KD-S7
    /// to KD-S9).
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error>;

    /// Writes `bytes` and gives how many were taken.
    /// UDP takes the whole packet or gives 0 on send-budget expiry without failure;
    /// the caller owns the unsent bytes (KD-UDP3 of [`udp`](crate::udp)). SOURCE
    /// returns its accepted prefix after transport failure and retries the connection;
    /// it never replays application data (KD-NS3 of [`ntrip`](crate::ntrip)).
    /// Caster returns largest accepted prefix across clients, without replay
    /// (KD-CAS3 of [`ntrip`](crate::ntrip)).
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the write fails; a part of `bytes` may be written. After an
    /// `Err` the stream has failed, as for `read`.
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error>;

    /// Change host baud rate. Nonserial streams do nothing; the command sender
    /// still applies its BRATE wait (KD-CM3 of [`crate::command`]).
    ///
    /// # Errors
    ///
    /// Serial configuration errors follow the permanent stream failure contract.
    fn set_baud_rate(&mut self, _baud_rate: u32) -> Result<(), Error> {
        Ok(())
    }

    /// Opt in to bounded serial input reads after a successful wire stop command.
    /// Default false; this is a policy capability, not a transport type test.
    /// Wrappers may opt in when each `read` honors the existing short read bound.
    /// See KD-SV4 of [`crate::server`] for receive limits and flow control.
    fn supports_serial_stop_read(&self) -> bool {
        false
    }

    /// State of the stream. [`StreamState::Active`] when data moved in the last 200
    /// ms.
    fn state(&self) -> StreamState;

    /// Last status text, `None` when there is none.
    fn message(&self) -> Option<String> {
        None
    }
}

/// Options of the streams (C `strsetopt`, `src/stream.c` lines 3099-3122).
///
/// Build with `StreamOptions::default()` and set the fields. [`checked`] raises a value
/// that is under its limit. The file kinds use `clock` and `swap_margin`; the TCP kinds
/// use `timeout` and `reconnect`, not `buffer_size` (KD-TC1 of [`tcp`](crate::tcp)).
/// UDP output uses `timeout` and, on Apple, raises its system send buffer to
/// `buffer_size` when smaller (KD-UDP1 of [`udp`](crate::udp)).
///
/// [`checked`]: StreamOptions::checked
#[non_exhaustive]
#[derive(Clone, PartialEq)]
pub struct StreamOptions {
    /// Inactive timeout. `None` or `Some(0)`: no timeout (C 0). The TCP kinds also use
    /// it as the longest wait of a connect and of the rest of a block, 10 s when
    /// `None` or 0 (KD-TC2 and KD-TC4 of [`tcp`](crate::tcp)). The stream server writes
    /// its queues this long at most at the stop (KD-SV4 of [`server`](crate::server)).
    /// UDP output uses the same bounded wait per whole packet, also when the
    /// inactivity timeout is disabled (KD-UDP3 of [`udp`](crate::udp)).
    pub timeout: Option<Duration>,
    /// Interval to reconnect.
    pub reconnect: Duration,
    /// Averaging time of the data rate.
    pub rate_window: Duration,
    /// Receive and send buffer size in bytes.
    /// On Apple, UDP output raises its system send buffer to this value when
    /// smaller; it never lowers it. Direct 0 keeps the current buffer. Other UDP
    /// system buffers keep defaults (KD-UDP1 of [`udp`](crate::udp)).
    pub buffer_size: usize,
    /// File swap margin: an output file with `::S` opens its next file this long before
    /// the time of the swap and closes the old one this long after it, and each write
    /// in between goes to both files (C `fswapmargin`, `src/stream.c` line 279;
    /// `writefile`, lines 904-930). C keeps one value in whole seconds for all streams
    /// (`strsetopt`, line 3121); each options value here has its own, and a part of a
    /// second counts.
    pub swap_margin: Duration,
    /// Clock of the streams that share this value: clones share it. File streams take
    /// the time of file names, time tag files and file swaps from it; a replay of a
    /// file with a time tag file moves it to the time of the replayed record. C has one
    /// clock for the program (KD-CK3 of [`clock`](crate::clock)). Two values are equal
    /// only when they share one clock.
    pub clock: Clock,
    /// TCP proxy for NTRIP client/source as `addr:port`; `None` or empty text: no
    /// proxy (the test of `*proxyaddr`, `src/stream.c` line 1795). C has one value for
    /// every stream (`proxyaddr`, `strsetproxy`, lines 3163-3168); here each options
    /// value has its own (KD-NC4 of [`ntrip`](crate::ntrip)). The text is read as a TCP
    /// client text of [`path`](crate::path): no user, no password. The `Debug` text
    /// shows only the part after the last `@`. GET includes the caster URL; SOURCE
    /// changes only its TCP destination.
    pub proxy: Option<String>,
}

impl std::fmt::Debug for StreamOptions {
    // The proxy text shows only the part after the last `@`: a user and a password
    // stand before it.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamOptions")
            .field("timeout", &self.timeout)
            .field("reconnect", &self.reconnect)
            .field("rate_window", &self.rate_window)
            .field("buffer_size", &self.buffer_size)
            .field("swap_margin", &self.swap_margin)
            .field("clock", &self.clock)
            .field("proxy", &self.proxy.as_deref().map(without_user_part))
            .finish()
    }
}

impl Default for StreamOptions {
    /// The values that `str2str` gives to `strsetopt`: timeout 10 s, reconnect 10 s,
    /// rate window 2 s, buffer 32768 bytes, swap margin 30 s (`str2str.c` line 295).
    fn default() -> Self {
        StreamOptions {
            timeout: Some(DEFAULT_TIMEOUT),
            reconnect: DEFAULT_RECONNECT,
            rate_window: DEFAULT_RATE_WINDOW,
            buffer_size: DEFAULT_BUFFER_SIZE,
            swap_margin: DEFAULT_SWAP_MARGIN,
            clock: Clock::system(),
            proxy: None,
        }
    }
}

impl StreamOptions {
    /// Raises each value that is under its limit, as C `strsetopt` does
    /// (`src/stream.c` lines 3117-3121).
    ///
    /// - `timeout`: `Some(0)` becomes `None` (C 0: no timeout); a value above 0 and
    ///   under 1 s becomes 1 s.
    /// - `reconnect`: at least 1 s.
    /// - `rate_window`: at least 100 ms.
    /// - `buffer_size`: at least 4096 bytes.
    /// - `swap_margin`: no limit (C raises a negative value to 0; a `Duration` has
    ///   none).
    #[must_use]
    pub fn checked(mut self) -> Self {
        self.timeout = self
            .nonzero_timeout()
            .map(|timeout| timeout.max(MIN_TIMEOUT));
        self.reconnect = self.reconnect.max(MIN_RECONNECT);
        self.rate_window = self.rate_window.max(MIN_RATE_WINDOW);
        self.buffer_size = self.buffer_size.max(MIN_BUFFER_SIZE);
        self
    }

    /// The timeout with the C rule for 0: `Some(0)` gives `None`, no timeout (C
    /// `toinact>0`, `src/stream.c` lines 1505 and 3117). [`checked`](Self::checked)
    /// and the TCP kinds read the timeout through it.
    pub(crate) fn nonzero_timeout(&self) -> Option<Duration> {
        self.timeout.filter(|timeout| !timeout.is_zero())
    }

    /// The longest wait that the timeout sets: the timeout, or 10 s when it is `None`
    /// or 0. The TCP kinds wait this long at most for a connect and for the rest of a
    /// block (KD-TC2 and KD-TC4 of [`tcp`](crate::tcp)), and the stream server writes
    /// its queues this long at most at the stop (KD-SV4 of [`server`](crate::server)).
    /// UDP output waits this long per packet (KD-UDP3 of [`udp`](crate::udp)).
    pub(crate) fn wait_limit(&self) -> Duration {
        self.nonzero_timeout().unwrap_or(DEFAULT_TIMEOUT)
    }
}

/// Opens the stream of `path`.
///
/// A file opens read only for [`Direction::Input`] and write only for
/// [`Direction::Output`] (the folder of an output file is made). [`StreamPath::Stdio`]
/// is standard input or output. A serial port opens both ways; its read timeout is the
/// poll time. [`StreamPath::TcpServer`] listens on every IPv4 address of the host and
/// [`StreamPath::TcpClient`] connects at its first read or write (module
/// [`tcp`](crate::tcp)); both work both ways and take the timeout and the reconnect
/// interval of `options`. [`StreamPath::NtripClient`] is an [`NtripClientStream`] on a
/// TCP client; it also uses `options.proxy`. [`StreamPath::NtripServer`] is an output
/// [`NtripServerStream`] with the same options and default port 80.
/// [`StreamPath::NtripCaster`] is an output [`NtripCasterStream`], default port 2101;
/// optional numeric IPv4 host selects bind address, omitted host means all IPv4
/// interfaces. Use `127.0.0.1` for local clients (KD-P8 of [`crate::path`]).
/// SOURCE sends password in plain text, with no TLS. A file takes time of keywords and
/// the time and ticks of its time tag file from `options.clock`, and the margin of its
/// swap from `options.swap_margin`. An input file with `::T` is a replay: it gives the
/// bytes of the file at the pace of the records of its time tag file, from the start
/// offset `::+` and at the speed `::x`, and it sets `options.clock` to the start time
/// of the time tag file at the open and to the time of the record that limits each
/// read. It sets no time at the end tick 4294967295: at the end of the time tag file
/// and at a record with that tick (C `readfile` and `timeset`, `src/stream.c` lines 653
/// and 841-883). The serial kind uses no option.
/// [`StreamPath::UdpServer`] binds its typed IPv4 input address; omitted URL host
/// means every IPv4 interface (KD-P8 of [`path`](crate::path)).
/// [`StreamPath::UdpClient`] resolves an IPv4 output now and sends one datagram per
/// write (module [`udp`](crate::udp)).
///
/// # Errors
///
/// - [`Error::Open`]: an input file is missing; the time tag file of a replay is
///   missing or cannot be read, or its header is short or bad (KD-S11); a folder, a
///   file or a time tag file cannot be made; the serial port cannot be opened; or the
///   TCP/UDP address cannot be bound, or UDP lookup/socket setup fails.
/// - [`Error::Io`]: the reader thread of standard input cannot start, or the timeout
///   of `options` is too large for a TCP or UDP stream.
/// - [`Error::DirectionNotAllowed`]: UDP server output, UDP client input or SOURCE
///   input, or caster input.
/// - [`Error::InvalidSerialSetting`]: a serial setting is outside the C values.
/// - [`Error::InvalidPathPart`], [`Error::InvalidPort`] and [`Error::NtripRequest`]: the
///   NTRIP client/source has a bad proxy text or a bad text in its request.
/// - [`Error::InvalidPathPart`]: invalid caster host, mountpoint or table text.
///
/// # Example
///
/// ```
/// use rtklib2_stream::path::{parse_stream, Direction};
/// use rtklib2_stream::stream::{open_stream, StreamOptions, StreamState};
///
/// # fn main() -> Result<(), rtklib2_stream::Error> {
/// let (path, _format) = parse_stream("tcpcli://127.0.0.1:5000", Direction::Input)?;
/// let stream = open_stream(&path, Direction::Input, &StreamOptions::default())?;
/// // The client connects in its first read or write.
/// assert_eq!(stream.state(), StreamState::Waiting);
/// # Ok(())
/// # }
/// ```
pub fn open_stream(
    path: &StreamPath,
    direction: Direction,
    options: &StreamOptions,
) -> Result<Box<dyn ByteStream>, Error> {
    // C replaces the time keywords of a file path with the time of the open (`reppath`,
    // `src/stream.c` lines 613 and 733), in GPS time.
    open_stream_at(path, direction, options, options.clock.now().utc_to_gps())
}

/// [`open_stream`] with the time that the keywords of a file path take.
pub(crate) fn open_stream_at(
    path: &StreamPath,
    direction: Direction,
    options: &StreamOptions,
    keyword_time: Time,
) -> Result<Box<dyn ByteStream>, Error> {
    match path {
        StreamPath::File(file) => Ok(Box::new(FileStream::open_with(
            file,
            direction,
            options,
            keyword_time,
        )?)),
        StreamPath::Stdio => match direction {
            Direction::Input => Ok(Box::new(StdinStream::new()?)),
            Direction::Output => Ok(Box::new(StdoutStream::new())),
        },
        StreamPath::Serial { port, settings } => Ok(Box::new(SerialStream::open(port, settings)?)),
        StreamPath::TcpServer { port } => Ok(Box::new(TcpServerStream::bind(
            server_address(*port),
            options,
        )?)),
        StreamPath::TcpClient { host, port } => {
            Ok(Box::new(TcpClientStream::new(host, *port, options)?))
        }
        StreamPath::NtripClient(path) => Ok(Box::new(NtripClientStream::new(path, options)?)),
        StreamPath::NtripServer(path) => match direction {
            Direction::Output => Ok(Box::new(NtripServerStream::new(path, options)?)),
            Direction::Input => Err(Error::DirectionNotAllowed {
                scheme: "ntrips",
                direction,
            }),
        },
        StreamPath::NtripCaster(path) => match direction {
            Direction::Input => Err(Error::DirectionNotAllowed {
                scheme: "ntripc",
                direction,
            }),
            Direction::Output => Ok(Box::new(NtripCasterStream::bind(
                caster_address(path)?.into(),
                path,
                options,
            )?)),
        },
        StreamPath::UdpServer { address, port } => match direction {
            Direction::Input => Ok(Box::new(UdpServerStream::bind(SocketAddrV4::new(
                *address, *port,
            ))?)),
            Direction::Output => Err(Error::DirectionNotAllowed {
                scheme: "udpsvr",
                direction,
            }),
        },
        StreamPath::UdpClient { host, port } => match direction {
            Direction::Output => Ok(Box::new(UdpClientStream::new(host, *port, options)?)),
            Direction::Input => Err(Error::DirectionNotAllowed {
                scheme: "udpcli",
                direction,
            }),
        },
    }
}

/// Pure URL endpoint selection; never binds while checking defaults.
fn caster_address(path: &crate::path::NtripPath) -> Result<SocketAddrV4, Error> {
    Ok(SocketAddrV4::new(
        caster_host(&path.host)?,
        path.port
            .unwrap_or(rtklib2_formats::ntrip::DEFAULT_CLIENT_PORT),
    ))
}

/// The state of a stream that is open, with the rule of C `strstat` (`src/stream.c`
/// line 3035): `Connected` is `Active` when data moved at most 200 ms before `now`.
///
/// `last_data` is when a read gave bytes or a write took bytes (C lines 2934-2936 and
/// 2984-2986). Another state stays as it is.
pub(crate) fn active_state(
    state: StreamState,
    last_data: Option<Instant>,
    now: Instant,
) -> StreamState {
    match last_data {
        Some(last) if state == StreamState::Connected => {
            if now.saturating_duration_since(last) <= ACTIVE_WINDOW {
                StreamState::Active
            } else {
                StreamState::Connected
            }
        }
        _ => state,
    }
}

/// When data moved last. Kinds keep one and call [`active_state`].
#[derive(Debug, Default)]
pub(crate) struct Activity {
    last_data: Option<Instant>,
}

impl Activity {
    /// Notes that `count` bytes moved (nothing for 0).
    pub(crate) fn moved(&mut self, count: usize) {
        if count > 0 {
            self.last_data = Some(Instant::now());
        }
    }

    /// `base` with the active rule applied.
    pub(crate) fn state(&self, base: StreamState) -> StreamState {
        active_state(base, self.last_data, Instant::now())
    }
}

/// The device name of a serial port text. Unix: `/dev/` and the port text (C line 460).
/// Windows: the port text as it is, because `serial2` adds the `\\.\` of C line 406.
fn device_name(port: &str) -> String {
    #[cfg(unix)]
    {
        format!("{DEVICE_PREFIX}{port}")
    }
    #[cfg(not(unix))]
    {
        port.to_owned()
    }
}

/// A failure that a stream keeps: each later call gives it again (KD-S7 to KD-S9).
///
/// Keeps the kind and the text of the `io::Error`, so a later error has the same kind
/// and the same text.
#[derive(Debug, Default)]
pub(crate) struct Failure {
    kept: Option<(io::ErrorKind, String)>,
}

impl Failure {
    /// `Err` with the kept kind and text when a failure is kept, else `Ok`.
    pub(crate) fn check(&self) -> Result<(), Error> {
        match &self.kept {
            Some((kind, text)) => Err(Error::Io(io::Error::new(*kind, text.clone()))),
            None => Ok(()),
        }
    }

    /// Keeps the first failure and gives `error` back. An `Error::Io` keeps its kind and
    /// its text without the prefix of the `Error` display; another variant keeps the
    /// kind `Other` and its display text.
    pub(crate) fn keep(&mut self, error: Error) -> Error {
        if self.kept.is_none() {
            self.kept = Some(match &error {
                Error::Io(io_error) => (io_error.kind(), io_error.to_string()),
                other => (io::ErrorKind::Other, other.to_string()),
            });
        }
        error
    }

    /// True when a failure is kept.
    pub(crate) fn is_set(&self) -> bool {
        self.kept.is_some()
    }

    /// The text of the kept failure.
    pub(crate) fn text(&self) -> Option<&str> {
        self.kept.as_ref().map(|(_, text)| text.as_str())
    }
}

/// A serial port as a byte stream. Works both ways.
///
/// Known differences: KD-S1, KD-S2, KD-S6 and KD-S7 in the [module documentation](self).
#[derive(Debug)]
pub struct SerialStream {
    port: SerialPort,
    activity: Activity,
    failure: Failure,
}

impl SerialStream {
    /// Opens the serial port named `port` (for example `ttyACM0`, as in the C stream
    /// text; on Unix the device is `/dev/` and the text, on Windows `COM3`). The read
    /// timeout of `settings` is replaced by the poll time of 10 ms.
    /// C reads without a wait (`O_NONBLOCK`, `src/stream.c` line 466; Windows line 358),
    /// and its server loop waits its cycle of 10 ms (`src/streamsvr.c` line 658).
    /// [`SerialPort::open`] keeps the read timeout of `settings`.
    ///
    /// Discards the bytes that the port has received and not read yet and the bytes
    /// not sent yet (C `tcflush` with `TCIOFLUSH`, `src/stream.c` line 485; Windows
    /// `PurgeComm`, line 438); as in C, a failed discard is no error.
    /// [`SerialPort::open`] discards nothing. `message()` is the device name (C lines
    /// 486 and 458) until a failure.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] with the device name when the port cannot be opened, and
    /// [`Error::InvalidSerialSetting`] as for [`SerialPort::open`].
    pub fn open(port: &str, settings: &SerialSettings) -> Result<SerialStream, Error> {
        let mut settings = settings.clone();
        settings.read_timeout = POLL_TIME;
        let device = device_name(port);
        let port = match SerialPort::open(&device, &settings) {
            Ok(port) => port,
            Err(Error::Io(error)) => {
                return Err(Error::Open {
                    path: device,
                    error,
                });
            }
            Err(other) => return Err(other),
        };
        // C ignores the result of `tcflush` and `PurgeComm`.
        let _ = port.discard_buffers();
        Ok(SerialStream {
            port,
            activity: Activity::default(),
            failure: Failure::default(),
        })
    }
}

impl ByteStream for SerialStream {
    fn supports_serial_stop_read(&self) -> bool {
        true
    }

    fn set_baud_rate(&mut self, baud_rate: u32) -> Result<(), Error> {
        self.failure.check()?;
        self.port
            .set_baud_rate(baud_rate)
            .map_err(|error| self.failure.keep(error))
    }

    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        self.failure.check()?;
        match self.port.read(buffer) {
            Ok(count) => {
                self.activity.moved(count);
                Ok(count)
            }
            Err(error) => Err(self.failure.keep(error)),
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.failure.check()?;
        match self.port.write_all(bytes) {
            Ok(()) => {
                self.activity.moved(bytes.len());
                Ok(bytes.len())
            }
            Err(error) => Err(self.failure.keep(error)),
        }
    }

    fn state(&self) -> StreamState {
        if self.failure.is_set() {
            StreamState::Error
        } else {
            self.activity.state(StreamState::Connected)
        }
    }

    fn message(&self) -> Option<String> {
        match self.failure.text() {
            Some(text) => Some(text.to_owned()),
            None => Some(self.port.path().to_owned()),
        }
    }
}

/// Helpers of the tests of the stream modules.
#[cfg(test)]
pub(crate) mod test_support {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use rtklib2_core::time::Time;

    use super::{ACTIVE_WINDOW, StreamState};

    /// Asserts `state` of a stream whose last data moved after `before`. Read `state`
    /// before the call. See [`assert_active_after`].
    pub(crate) fn assert_active_since(state: StreamState, before: Instant) {
        assert_active_after(state, before.elapsed());
    }

    /// Asserts `state` of a stream whose last data moved at most `took` ago. Up to
    /// 200 ms it is surely `Active` (C `strstat`, `src/stream.c` line 3035), and that is
    /// asserted. Later, on a runner that stalled, `Active` and `Connected` are both
    /// right. The rule itself is held by `active_state_rule` with set times.
    pub(crate) fn assert_active_after(state: StreamState, took: Duration) {
        if took <= ACTIVE_WINDOW {
            assert_eq!(state, StreamState::Active, "after {took:?}");
        } else {
            assert!(
                matches!(state, StreamState::Active | StreamState::Connected),
                "{state:?} after {took:?}"
            );
        }
    }

    /// A unique path in the temp folder; a file or a folder under it is removed on
    /// drop, also when the test fails.
    pub(crate) struct Temp(pub(crate) PathBuf);

    impl Temp {
        pub(crate) fn new(name: &str) -> Temp {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            Temp(std::env::temp_dir().join(format!(
                "rtklib2-stream-{}-{unique}-{name}",
                std::process::id()
            )))
        }

        pub(crate) fn text(&self) -> &str {
            self.0.to_str().expect("path text")
        }
    }

    /// The path of the file `name` of `testdata/stream`.
    pub(crate) fn stream_testdata(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/stream")
            .join(name)
    }

    /// The GPS start time of the made-up time tag file of the public log,
    /// `testdata/stream/ubx_20080526.ubx.tag`: 2008/05/26 05:59:24.599
    /// (`testdata/reference/commands.txt`, section 21).
    pub(crate) fn log_tag_start() -> Time {
        Time::from_parts(1_211_781_564, 0.599).expect("time")
    }

    /// The time of a manual clock in tests: a fixed time with no meaning of its own.
    pub(crate) fn manual_start() -> Time {
        Time::from_parts(1_700_000_000, 0.0).expect("time")
    }

    /// Copies a log of `testdata/stream` and its `.tag` file to `name` and `name.tag`
    /// in the folder `dir`, which must exist.
    pub(crate) fn copy_replay_files(dir: &Temp, source: &str, name: &str) {
        std::fs::copy(stream_testdata(source), dir.0.join(name)).expect("copy the log");
        std::fs::copy(
            stream_testdata(&format!("{source}.tag")),
            dir.0.join(format!("{name}.tag")),
        )
        .expect("copy the tag file");
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtklib2_core::time::CalendarFields;

    // Expected values: the limits and defaults printed from `src/stream.c` lines
    // 3117-3121 and `str2str.c` line 295 (hand values from the C source).
    #[test]
    fn debug_text_shows_only_the_proxy_after_its_user_part() {
        // A made-up secret, put together so that no whole secret stands in the source.
        let secret = ["sec", "ret", "-pw"].concat();
        let options = StreamOptions {
            proxy: Some(format!("user:{secret}@proxy.example:3128")),
            ..StreamOptions::default()
        };
        for text in [format!("{options:?}"), format!("{options:#?}")] {
            assert!(!text.contains(&secret), "{text}");
            assert!(text.contains("proxy.example:3128"), "{text}");
        }
    }

    #[test]
    fn default_options_are_the_str2str_values() {
        let options = StreamOptions::default();
        assert_eq!(options.timeout, Some(Duration::from_millis(10_000)));
        assert_eq!(options.reconnect, Duration::from_millis(10_000));
        assert_eq!(options.rate_window, Duration::from_millis(2_000));
        assert_eq!(options.buffer_size, 32_768);
        assert_eq!(options.swap_margin, Duration::from_secs(30));
        assert_eq!(options.proxy, None);
        // The defaults are over every limit: `checked` changes nothing.
        assert_eq!(options.clone().checked(), options);
    }

    #[test]
    fn default_options_have_a_system_clock() {
        let options = StreamOptions::default();
        let near = (options.clock.now() - crate::clock::system_time()).abs();
        assert!(near < 1.0, "{near}");
        // Each default value has its own clock; a clone shares it.
        assert_ne!(options, StreamOptions::default());
        assert_eq!(options, options.clone());
    }

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    // C line 3117: `0<opt[0]&&opt[0]<1000?1000:opt[0]`.
    #[test]
    fn checked_timeout() {
        let make = |timeout| StreamOptions {
            timeout,
            ..StreamOptions::default()
        };
        assert_eq!(make(Some(ms(1))).checked().timeout, Some(ms(1_000)));
        assert_eq!(make(Some(ms(999))).checked().timeout, Some(ms(1_000)));
        assert_eq!(make(Some(ms(1_000))).checked().timeout, Some(ms(1_000)));
        assert_eq!(make(Some(ms(1_001))).checked().timeout, Some(ms(1_001)));
        // 0 is "no timeout" in C and stays so.
        assert_eq!(make(Some(Duration::ZERO)).checked().timeout, None);
        assert_eq!(make(None).checked().timeout, None);
        // The other fields stay.
        let checked = make(Some(ms(5))).checked();
        assert_eq!(checked.reconnect, StreamOptions::default().reconnect);
        assert_eq!(checked.buffer_size, 32_768);
    }

    // C line 3118: `opt[1]<1000?1000:opt[1]`.
    #[test]
    fn checked_reconnect() {
        let make = |reconnect| StreamOptions {
            reconnect,
            ..StreamOptions::default()
        };
        assert_eq!(make(Duration::ZERO).checked().reconnect, ms(1_000));
        assert_eq!(make(ms(999)).checked().reconnect, ms(1_000));
        assert_eq!(make(ms(1_000)).checked().reconnect, ms(1_000));
        assert_eq!(make(ms(1_001)).checked().reconnect, ms(1_001));
        assert_eq!(
            make(ms(5)).checked().timeout,
            StreamOptions::default().timeout
        );
    }

    // C line 3119: `opt[2]<100 ?100 :opt[2]`.
    #[test]
    fn checked_rate_window() {
        let make = |rate_window| StreamOptions {
            rate_window,
            ..StreamOptions::default()
        };
        assert_eq!(make(Duration::ZERO).checked().rate_window, ms(100));
        assert_eq!(make(ms(99)).checked().rate_window, ms(100));
        assert_eq!(make(ms(100)).checked().rate_window, ms(100));
        assert_eq!(make(ms(101)).checked().rate_window, ms(101));
        assert_eq!(
            make(ms(5)).checked().reconnect,
            StreamOptions::default().reconnect
        );
    }

    // C line 3120: `opt[3]<4096?4096:opt[3]`.
    #[test]
    fn checked_buffer_size() {
        let make = |buffer_size| StreamOptions {
            buffer_size,
            ..StreamOptions::default()
        };
        assert_eq!(make(0).checked().buffer_size, 4_096);
        assert_eq!(make(4_095).checked().buffer_size, 4_096);
        assert_eq!(make(4_096).checked().buffer_size, 4_096);
        assert_eq!(make(4_097).checked().buffer_size, 4_097);
        assert_eq!(
            make(1).checked().rate_window,
            StreamOptions::default().rate_window
        );
    }

    // C line 3121: `opt[4]<0?0:opt[4]`. A `Duration` is never negative: no change.
    #[test]
    fn checked_keeps_swap_margin() {
        for margin in [Duration::ZERO, ms(1), Duration::from_secs(30)] {
            let options = StreamOptions {
                swap_margin: margin,
                ..StreamOptions::default()
            };
            assert_eq!(options.checked().swap_margin, margin);
        }
    }

    // C line 3035: `state==2&&(int)(tickget()-stream->tact)<=TINTACT` gives 3.
    #[test]
    fn active_state_rule() {
        let start = Instant::now();
        let later = |millis| start + ms(millis);
        let connected = StreamState::Connected;
        // No data yet.
        assert_eq!(active_state(connected, None, later(0)), connected);
        // At 200 ms: still active (`<=`). At 201 ms: no.
        assert_eq!(
            active_state(connected, Some(start), later(0)),
            StreamState::Active
        );
        assert_eq!(
            active_state(connected, Some(start), later(200)),
            StreamState::Active
        );
        assert_eq!(active_state(connected, Some(start), later(201)), connected);
        // Only state 2 changes.
        for other in [
            StreamState::Error,
            StreamState::Closed,
            StreamState::Waiting,
        ] {
            assert_eq!(active_state(other, Some(start), later(0)), other);
        }
    }

    // C lines 2934-2936: only n > 0 counts as data.
    #[test]
    fn activity_counts_only_bytes() {
        let mut activity = Activity::default();
        activity.moved(0);
        assert_eq!(
            activity.state(StreamState::Connected),
            StreamState::Connected
        );
        let before = Instant::now();
        activity.moved(1);
        test_support::assert_active_since(activity.state(StreamState::Connected), before);
    }

    // The test helper asserts `Active` while it is sure (at most 200 ms after the data,
    // C line 3035) and takes both open states later, no other state.
    #[test]
    #[should_panic(expected = "after 0ns")]
    fn assert_active_after_wants_active_at_once() {
        test_support::assert_active_after(StreamState::Connected, Duration::ZERO);
    }

    #[test]
    #[should_panic(expected = "after 200ms")]
    fn assert_active_after_wants_active_at_200_ms() {
        test_support::assert_active_after(StreamState::Connected, ms(200));
    }

    #[test]
    fn assert_active_after_takes_both_open_states_later() {
        test_support::assert_active_after(StreamState::Active, ms(201));
        test_support::assert_active_after(StreamState::Connected, ms(201));
    }

    #[test]
    #[should_panic(expected = "Waiting after 201ms")]
    fn assert_active_after_wants_an_open_state_later() {
        test_support::assert_active_after(StreamState::Waiting, ms(201));
    }

    // C line 460 (unix) and line 406 (Windows, `serial2` adds the prefix).
    #[test]
    fn device_name_rule() {
        #[cfg(unix)]
        assert_eq!(device_name("ttyACM0"), "/dev/ttyACM0");
        #[cfg(not(unix))]
        assert_eq!(device_name("COM3"), "COM3");
    }

    #[test]
    fn ntripc_default_and_selected_ipv4_address() {
        for (text, host, port) in [
            ("ntripc:///MOUNT", "0.0.0.0", 2101),
            ("ntripc://:24101/MOUNT", "0.0.0.0", 24101),
            ("ntripc://127.0.0.1/MOUNT", "127.0.0.1", 2101),
            ("ntripc://127.0.0.1:24101/MOUNT", "127.0.0.1", 24101),
        ] {
            let (StreamPath::NtripCaster(path), _) =
                crate::path::parse_stream(text, Direction::Output).unwrap()
            else {
                panic!("caster path")
            };
            let address = caster_address(&path).unwrap();
            assert_eq!(address.ip().to_string(), host);
            assert_eq!(address.port(), port);
        }
        for host in [
            "localhost",
            "127.0.0.999",
            "[::1]",
            "::1",
            "127.00.0.1",
            " 127.0.0.1",
        ] {
            let text = format!("ntripc://{host}/MOUNT");
            assert!(crate::path::parse_stream(&text, Direction::Output).is_err());
        }
    }

    // The file options of an output through `open_stream` (C `openfile_`,
    // `src/stream.c` lines 628-674; `writefile` lines 921-942): with `::T` a write of 0
    // bytes adds the record (tick 0, position 0) to a tag file of 76 + 8 bytes; with
    // `::T::P=8` a write of 2 bytes adds a record of 12 bytes with the position 2.
    // `::+` and `::x` act only in the replay of an input (lines 841 and 848): such an
    // output is a plain file.
    #[test]
    fn file_options_of_an_output_open() {
        use rtklib2_formats::timetag::{ENCODED_HEADER_LEN, PositionSize, decode_record};
        use test_support::Temp;
        // The tag file: position size, file length, position of the record.
        type TagFile = Option<(PositionSize, usize, u64)>;
        let folder = Temp::new("output-options");
        let base = folder.text().to_owned();
        let utc = Time::from_calendar(CalendarFields::from_raw([
            2008.0, 5.0, 26.0, 5.0, 59.0, 10.0,
        ]))
        .expect("time");
        let options = StreamOptions {
            clock: Clock::manual(utc, 0),
            ..StreamOptions::default()
        };
        let cases: [(&str, &[u8], TagFile); 5] = [
            ("t4.ubx::T", &[], Some((PositionSize::Four, 84, 0))),
            (
                "t8.ubx::T::P=8",
                &[1, 2],
                Some((PositionSize::Eight, 88, 2)),
            ),
            ("s.ubx::+5", &[1, 2], None),
            ("x.ubx::x2", &[1, 2], None),
            // `::S`: an output with a swap interval opens and writes to its file.
            ("w.ubx::S=1", &[1, 2], None),
        ];
        for (name, data, tag) in cases {
            let text = format!("{base}/{name}");
            let (path, _) = crate::path::parse_stream(&text, Direction::Output).expect(&text);
            let mut stream = open_stream(&path, Direction::Output, &options).expect(&text);
            assert_eq!(stream.write(data).unwrap(), data.len(), "{text}");
            let file = name.split("::").next().unwrap();
            assert_eq!(std::fs::read(folder.0.join(file)).unwrap(), data, "{text}");
            let tag_file = folder.0.join(format!("{file}.tag"));
            match tag {
                Some((size, len, position)) => {
                    let bytes = std::fs::read(&tag_file).unwrap();
                    assert_eq!(bytes.len(), len, "{text}");
                    let record = decode_record(&bytes[ENCODED_HEADER_LEN..], size).unwrap();
                    assert_eq!((record.tick, record.position), (0, position), "{text}");
                }
                None => assert!(!tag_file.exists(), "{text}"),
            }
        }
    }

    // `::+`, `::x` and `::P` of an input act only with its time tag file (C `readfile`,
    // `src/stream.c` lines 841, 848 and 855): without `::T` the file reads as a plain
    // file. C uses `::S` only in `writefile` (line 904).
    #[test]
    fn file_options_of_an_input_without_tag_open() {
        use test_support::Temp;
        let folder = Temp::new("input-options");
        std::fs::create_dir_all(&folder.0).unwrap();
        std::fs::write(folder.0.join("in.ubx"), [9u8, 8, 7]).unwrap();
        let base = folder.text().to_owned();
        for option in ["::+5", "::x2", "::P=8", "::S=1"] {
            let text = format!("{base}/in.ubx{option}");
            let (path, _) = crate::path::parse_stream(&text, Direction::Input).expect(&text);
            let mut stream =
                open_stream(&path, Direction::Input, &StreamOptions::default()).expect(&text);
            let mut buffer = [0u8; 8];
            assert_eq!(stream.read(&mut buffer).unwrap(), 3, "{text}");
            assert_eq!(buffer[..3], [9, 8, 7], "{text}");
        }
    }

    // KD-S12 (C lines 919 and 621-624): the swap at the third second needs the file
    // `k_0004.ubx`, but a folder has that name. The write gives `Error::Open`, the state
    // is `Error`, each later write gives `Err`, and the old file keeps its bytes.
    #[test]
    fn failed_swap_open_fails_the_stream() {
        use test_support::Temp;
        let folder = Temp::new("failed-swap");
        std::fs::create_dir_all(folder.0.join("k_0004.ubx")).unwrap();
        let start = Time::from_parts(1_211_781_600, 0.0).expect("time");
        let clock = Clock::manual(start.gps_to_utc(), 0);
        let options = StreamOptions {
            clock: clock.clone(),
            swap_margin: Duration::from_secs(1),
            ..StreamOptions::default()
        };
        let text = format!("{}/k_%M%S.ubx::S=0.001", folder.text());
        let (path, _) = crate::path::parse_stream(&text, Direction::Output).expect(&text);
        let mut stream = open_stream(&path, Direction::Output, &options).expect(&text);
        clock.advance(100);
        assert_eq!(stream.write(&[1]).unwrap(), 1);
        clock.set((start + 3.0).gps_to_utc());
        match stream.write(&[2]) {
            Err(Error::Open { path, .. }) => assert!(path.ends_with("k_0004.ubx"), "{path}"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(stream.state(), StreamState::Error);
        assert!(stream.message().unwrap().contains("k_0004.ubx"));
        assert!(stream.write(&[3]).is_err());
        assert_eq!(std::fs::read(folder.0.join("k_0000.ubx")).unwrap(), [1]);
    }

    // KD-S7 to KD-S9: the kept failure gives the kind and the text of the first
    // error each time, and the display of a later error equals the display of the
    // first one.
    #[test]
    fn failure_keeps_kind_and_text() {
        let mut failure = Failure::default();
        assert!(failure.check().is_ok());
        assert!(!failure.is_set());
        assert_eq!(failure.text(), None);
        let first = failure.keep(Error::Io(io::Error::from(io::ErrorKind::BrokenPipe)));
        // A second failure does not replace the first.
        failure.keep(Error::Io(io::Error::from(io::ErrorKind::NotFound)));
        assert!(failure.is_set());
        for _ in 0..2 {
            match failure.check() {
                Err(Error::Io(error)) => {
                    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
                    assert_eq!(Error::Io(error).to_string(), first.to_string());
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(failure.text(), Some("broken pipe"));
        // Another variant keeps the kind `Other` and its display text.
        let mut other = Failure::default();
        other.keep(Error::Unsupported("x"));
        match other.check() {
            Err(Error::Io(error)) => assert_eq!(error.kind(), io::ErrorKind::Other),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(other.text(), Some("stream not supported yet: x"));
    }

    // A time keyword in a file path takes the time of the clock at the open (C
    // `reppath`, `src/stream.c` line 613; the open time is GPS time, line 733). `%r` is
    // no time keyword: C leaves it as it is (`src/rtkcmn.c` lines 3520-3521). Expected
    // name: the GPS time 2008/05/26 05:59:24 written out by hand.
    #[test]
    fn file_path_with_time_keyword_opens() {
        use test_support::Temp;
        let folder = Temp::new("keywords");
        let gps = Time::from_calendar(CalendarFields::from_raw([
            2008.0, 5.0, 26.0, 5.0, 59.0, 24.0,
        ]))
        .expect("time");
        let options = StreamOptions {
            clock: Clock::manual(gps.gps_to_utc(), 0),
            ..StreamOptions::default()
        };
        let base = folder.text().to_owned();
        let text = format!("{base}/a_%Y%m%d_%h%M%S.bin");
        let (path, _) = crate::path::parse_stream(&text, Direction::Output).expect(&text);
        let mut stream = open_stream(&path, Direction::Output, &options).expect("open");
        stream.write(&[1, 2]).unwrap();
        let name = folder.0.join("a_20080526_055924.bin");
        assert_eq!(std::fs::read(&name).unwrap(), [1, 2]);
        let (path, _) = crate::path::parse_stream(&text, Direction::Input).expect(&text);
        let mut stream = open_stream(&path, Direction::Input, &options).expect("open");
        let mut buffer = [0u8; 4];
        assert_eq!(stream.read(&mut buffer).unwrap(), 2);
        assert_eq!(buffer[..2], [1, 2]);
        let text = format!("{base}/b_%r.bin");
        let (path, _) = crate::path::parse_stream(&text, Direction::Output).expect(&text);
        let mut stream = open_stream(&path, Direction::Output, &options).expect("open");
        stream.write(&[1, 2]).unwrap();
        assert_eq!(std::fs::read(folder.0.join("b_%r.bin")).unwrap(), [1, 2]);
    }

    // A missing input file through `open_stream`: the error holds the path that the
    // caller gave.
    #[test]
    fn missing_input_file_gives_open_error_with_path() {
        use test_support::Temp;
        let folder = Temp::new("missing-api");
        let text = folder.0.join("none.bin").to_str().unwrap().to_owned();
        let (path, _) = crate::path::parse_stream(&text, Direction::Input).expect(&text);
        match open_stream(&path, Direction::Input, &StreamOptions::default()) {
            Err(error @ Error::Open { .. }) => {
                assert!(error.to_string().contains(&text), "{error}");
                match error {
                    Error::Open { path, error } => {
                        assert_eq!(path, text);
                        assert_eq!(error.kind(), io::ErrorKind::NotFound);
                    }
                    _ => unreachable!(),
                }
            }
            Err(other) => panic!("unexpected {other:?}"),
            Ok(_) => panic!("opened"),
        }
    }

    // A serial port that does not exist: `Error::Open` with the device name (C line
    // 467 `<device> open error`).
    #[cfg(unix)]
    #[test]
    fn missing_serial_port_gives_open_error_with_device() {
        match SerialStream::open("rtklib2-no-such-port", &SerialSettings::default()) {
            Err(Error::Open { path, error }) => {
                assert_eq!(path, "/dev/rtklib2-no-such-port");
                assert_eq!(error.kind(), io::ErrorKind::NotFound);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    // Serial through `open_stream` on a pseudo terminal. Linux only (serial2 sets the
    // speed of a pseudo terminal with an ioctl that macOS refuses).
    #[cfg(target_os = "linux")]
    mod pty {
        use std::thread;

        use super::*;
        use crate::serial::pty_pair;

        /// How long a pty test waits for data or for the error. Wide: a loaded runner
        /// can stop a test for seconds, and a wait ends as soon as the thing comes.
        const DEADLINE: Duration = Duration::from_secs(10);

        // The pair `a`, `b`, our stream opened on the device of `b`, and that device.
        fn open_pair() -> (
            serial2::SerialPort,
            serial2::SerialPort,
            Box<dyn ByteStream>,
            String,
        ) {
            let (a, b, device) = pty_pair();
            let port = device.strip_prefix(DEVICE_PREFIX).expect("port text");
            assert!(port.starts_with("pts/"), "{port}");
            let path = StreamPath::Serial {
                port: port.to_owned(),
                settings: SerialSettings::default(),
            };
            let ours = open_stream(&path, Direction::Input, &StreamOptions::default())
                .expect("open of the pty");
            (a, b, ours, device)
        }

        #[test]
        fn serial_bytes_arrive_in_order() {
            let (a, _b, mut ours, _device) = open_pair();
            assert!(ours.supports_serial_stop_read());
            assert_eq!(ours.state(), StreamState::Connected);
            let sent: Vec<u8> = (0..=255).collect();
            a.write_all(&sent).unwrap();
            let mut received = Vec::new();
            let mut buffer = [0u8; 64];
            let start = Instant::now();
            while received.len() < sent.len() {
                assert!(start.elapsed() < DEADLINE, "data is missing");
                let count = ours.read(&mut buffer).unwrap();
                received.extend_from_slice(&buffer[..count]);
            }
            assert_eq!(received, sent);
            test_support::assert_active_since(ours.state(), start);
            // Write: the bytes arrive on the other end.
            assert_eq!(ours.write(&sent).unwrap(), sent.len());
            let mut received = Vec::new();
            let start = Instant::now();
            while received.len() < sent.len() {
                assert!(start.elapsed() < DEADLINE, "data is missing");
                match a.read(&mut buffer) {
                    Ok(count) => received.extend_from_slice(&buffer[..count]),
                    Err(error) if error.kind() == io::ErrorKind::TimedOut => (),
                    Err(error) => panic!("read failed: {error}"),
                }
            }
            assert_eq!(received, sent);
        }

        // C sets the message to the device name at open (`src/stream.c` line 486) and
        // nothing clears it.
        #[test]
        fn serial_message_is_the_device_name() {
            let (_a, _b, ours, device) = open_pair();
            assert_eq!(ours.message(), Some(device));
        }

        // C discards the received bytes at open (`tcflush` with `TCIOFLUSH`,
        // `src/stream.c` line 485). Bytes written before the open are gone.
        #[test]
        fn serial_open_discards_old_bytes() {
            let (a, b, device) = pty_pair();
            a.write_all(&[1, 2, 3]).unwrap();
            thread::sleep(Duration::from_millis(200));
            let port = device.strip_prefix(DEVICE_PREFIX).expect("port text");
            let path = StreamPath::Serial {
                port: port.to_owned(),
                settings: SerialSettings::default(),
            };
            let mut ours = open_stream(&path, Direction::Input, &StreamOptions::default())
                .expect("open of the pty");
            a.write_all(&[4, 5]).unwrap();
            let mut received = Vec::new();
            let mut buffer = [0u8; 16];
            let start = Instant::now();
            while received.len() < 2 {
                assert!(start.elapsed() < DEADLINE, "data is missing");
                let count = ours.read(&mut buffer).unwrap();
                received.extend_from_slice(&buffer[..count]);
            }
            // No more bytes come.
            for _ in 0..5 {
                let count = ours.read(&mut buffer).unwrap();
                received.extend_from_slice(&buffer[..count]);
            }
            assert_eq!(received, [4, 5]);
            drop(b);
        }

        // KD-S1, KD-S7: a hang-up gives `Err`, the state `Error` and a message
        // that is the error text and no more the device name. Each later `read`
        // and `write` gives an error of the same kind and display.
        #[test]
        fn serial_hang_up_gives_error_state() {
            let (a, b, mut ours, device) = open_pair();
            drop(a);
            drop(b);
            let mut buffer = [0u8; 16];
            let start = Instant::now();
            let first = loop {
                match ours.read(&mut buffer) {
                    Err(Error::Io(error)) => break error,
                    Ok(0) => assert!(start.elapsed() < DEADLINE, "no error after hang-up"),
                    other => panic!("unexpected {other:?}"),
                }
            };
            assert_eq!(ours.state(), StreamState::Error);
            let message = ours.message().expect("message");
            assert_ne!(message, device);
            assert_eq!(message, first.to_string());
            let later = [ours.read(&mut buffer), ours.write(&[1])];
            for result in later {
                match result {
                    Err(Error::Io(error)) => {
                        assert_eq!(error.kind(), first.kind());
                        assert_eq!(error.to_string(), first.to_string());
                    }
                    other => panic!("unexpected {other:?}"),
                }
            }
        }
    }
}
