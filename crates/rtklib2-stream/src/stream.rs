//! The byte stream interface and the stream kinds file, standard input and output,
//! and serial port.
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
//!   `read`, the state `Error` and the error text in `message()` (rule E13 of epic
//!   RR-82).
//! - KD-S2: a serial write. C writes what the device takes, and a failure sets the
//!   state -1 (`writeserial` lines 555-561, `stateserial` line 570). The port writes
//!   all bytes or gives `Err` after the 3 s timeout of
//!   [`SerialPort::write_all`](crate::serial::SerialPort::write_all), and the state is
//!   `Error`.
//! - KD-S3: standard input. C on Windows reads nothing (`readfile` lines 837-838). The
//!   port reads it on every platform. At the end of input the port state is `Closed`
//!   and `message()` is `end of input`; C keeps the state 2 (`statefile` line 788) and
//!   reads 0 bytes.
//! - KD-S4: the end of a plain file. C sets the message `end` and it stays
//!   (`readfile` line 882). The port message is `end of file`, and it is `None` again
//!   after new data come.
//! - KD-S5: the length of the message. C cuts it at 1023 bytes (`MAXSTRMSG` 1024,
//!   `rtklib.h` line 284; `strstat` line 3012). The port keeps the whole text.
//! - KD-S6: a long serial port text. C copies the text before the first `:` into
//!   `port[128]` with no length check (`openserial` lines 387, 390) and on Unix opens
//!   `/dev/` and at most 122 bytes of it (line 460). The port opens `/dev/` and the
//!   whole text.
//! - KD-S7: after a failure of a serial port each later `read` and `write` gives `Err`
//!   with the same text and does not use the device; the state stays `Error`. C keeps
//!   the state -1 after a write failure (`writeserial` line 561, `stateserial` line
//!   570) but uses the device again in each call; after a read failure its state stays
//!   2 (line 532).
//! - KD-S8: a failed read of standard input. C gives 0 bytes and the state stays 2
//!   (`readfile` line 835, `statefile` line 788). The port gives `Err`, the state
//!   `Error` and the error text in `message()`, and each later `read` gives `Err` again
//!   (rule E13 of epic RR-82).
//!
//! The kinds that are not here give [`Error::Unsupported`] from [`open_stream`]:
//! TCP, NTRIP, UDP and the file options `::T`, `::+`, `::x`, `::S`, `::P`.

use std::io;
use std::time::{Duration, Instant};

use crate::Error;
use crate::file::FileStream;
use crate::path::{Direction, StreamPath, parse_file_path};
use crate::serial::{SerialPort, SerialSettings};
use crate::stdio::{StdinStream, StdoutStream};

/// A stream is active this long after data moved (`TINTACT`, `src/stream.c` line 101).
const ACTIVE_WINDOW: Duration = Duration::from_millis(200);

/// How long a `read` waits for data at most. Start value, not tested on a receiver: the
/// C cycle of `str2str` is 10 ms (`opts[4]`, `str2str.c` line 295, `streamsvr.c` line
/// 658).
pub(crate) const POLL_TIME: Duration = Duration::from_millis(10);

/// Default timeout, 10 s (`opts[0]`, `str2str.c` line 295; `streamsvr.c` line 655).
const DEFAULT_TIMEOUT: Duration = Duration::from_millis(10_000);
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
///   end gives `Ok(0)` and stays [`StreamState::Connected`]; [`message`] is
///   `end of file` until new data come (the file may grow).
///
/// A stream opened for output gives `Ok(0)` from `read`, and a stream opened for input
/// gives `Ok(0)` from `write`, with no change of the state (C `strread` line 2914 and
/// `strwrite` line 2964). Standard input and output are such streams: C opens them as a
/// file with an empty path (`src/stream.c` lines 608-610). A serial port works both
/// ways, whatever the direction: C `strsvrstart` opens every kind but a file for read
/// and write (`src/streamsvr.c` lines 685-690).
///
/// [`state`]: ByteStream::state
/// [`message`]: ByteStream::message
pub trait ByteStream: Send {
    /// Reads bytes into `buffer` and gives how many were read.
    ///
    /// Waits for data for at most a short poll time (10 ms).
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the read fails. After an error of a serial port the stream
    /// is gone.
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error>;

    /// Writes `bytes` and gives how many were taken.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the write fails.
    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error>;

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
/// that is under its limit. The file kinds of this crate version use no option yet; the
/// network kinds use them.
///
/// [`checked`]: StreamOptions::checked
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct StreamOptions {
    /// Inactive timeout. `None`: no timeout (C 0).
    pub timeout: Option<Duration>,
    /// Interval to reconnect.
    pub reconnect: Duration,
    /// Averaging time of the data rate.
    pub rate_window: Duration,
    /// Receive and send buffer size in bytes.
    pub buffer_size: usize,
    /// File swap margin.
    pub swap_margin: Duration,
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
        self.timeout = match self.timeout {
            Some(timeout) if timeout.is_zero() => None,
            Some(timeout) => Some(timeout.max(MIN_TIMEOUT)),
            None => None,
        };
        self.reconnect = self.reconnect.max(MIN_RECONNECT);
        self.rate_window = self.rate_window.max(MIN_RATE_WINDOW);
        self.buffer_size = self.buffer_size.max(MIN_BUFFER_SIZE);
        self
    }
}

/// Opens the stream of `path`.
///
/// A file opens read only for [`Direction::Input`] and write only for
/// [`Direction::Output`] (the folder of an output file is made). [`StreamPath::Stdio`]
/// is standard input or output. A serial port opens both ways; its read timeout is the
/// poll time. `options` are for the kinds that come later.
///
/// # Errors
///
/// - [`Error::Unsupported`]: the kind is TCP, NTRIP or UDP, or a file has an option
///   other than its default (`::T`, `::+`, `::x`, `::S`, `::P`).
/// - [`Error::Io`]: an input file is missing, a folder or file cannot be made, or the
///   serial port cannot be opened.
/// - [`Error::InvalidSerialSetting`]: a serial setting is outside the C values.
///
/// # Example
///
/// ```
/// use rtklib2_stream::path::{parse_stream, Direction};
/// use rtklib2_stream::stream::{open_stream, StreamOptions};
///
/// # fn main() -> Result<(), rtklib2_stream::Error> {
/// let (path, _format) = parse_stream("tcpcli://host:5000", Direction::Input)?;
/// let result = open_stream(&path, Direction::Input, &StreamOptions::default());
/// assert!(result.is_err()); // TCP is not supported yet
/// # Ok(())
/// # }
/// ```
pub fn open_stream(
    path: &StreamPath,
    direction: Direction,
    _options: &StreamOptions,
) -> Result<Box<dyn ByteStream>, Error> {
    match path {
        StreamPath::File(file) => {
            // `file.path` holds no `::` (the parser cuts the text at the first `::`, as
            // C `openfile` line 719), so `parse_file_path` of it gives the defaults. A
            // field off its default is a file option (RR-90).
            if *file != parse_file_path(&file.path)? {
                return Err(Error::Unsupported("file options"));
            }
            Ok(Box::new(FileStream::open(&file.path, direction)?))
        }
        StreamPath::Stdio => match direction {
            Direction::Input => Ok(Box::new(StdinStream::new())),
            Direction::Output => Ok(Box::new(StdoutStream::new())),
        },
        StreamPath::Serial { port, settings } => Ok(Box::new(SerialStream::open(port, settings)?)),
        StreamPath::TcpServer { .. } => Err(Error::Unsupported("tcpsvr")),
        StreamPath::TcpClient { .. } => Err(Error::Unsupported("tcpcli")),
        StreamPath::NtripClient(_) => Err(Error::Unsupported("ntrip")),
        StreamPath::NtripServer(_) => Err(Error::Unsupported("ntrips")),
        StreamPath::NtripCaster(_) => Err(Error::Unsupported("ntripc")),
        StreamPath::UdpServer { .. } => Err(Error::Unsupported("udpsvr")),
        StreamPath::UdpClient { .. } => Err(Error::Unsupported("udpcli")),
    }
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

/// A serial port as a byte stream. Works both ways.
///
/// Known differences: KD-S1 and KD-S2 in the [module documentation](self).
#[derive(Debug)]
pub struct SerialStream {
    port: SerialPort,
    activity: Activity,
    failure: Option<String>,
}

impl SerialStream {
    /// Opens the serial port named `port` (for example `ttyACM0`, as in the C stream
    /// text; on Unix the device is `/dev/` and the text, on Windows `COM3`). The read
    /// timeout of `settings` is replaced by the poll time of 10 ms.
    /// C reads without a wait (`O_NONBLOCK`, `src/stream.c` line 466; Windows line 358),
    /// and its server loop waits its cycle of 10 ms (`src/streamsvr.c` line 658).
    /// [`SerialPort::open`] keeps the read timeout of `settings`.
    ///
    /// # Errors
    ///
    /// As [`SerialPort::open`].
    pub fn open(port: &str, settings: &SerialSettings) -> Result<SerialStream, Error> {
        let mut settings = settings.clone();
        settings.read_timeout = POLL_TIME;
        Ok(SerialStream {
            port: SerialPort::open(&device_name(port), &settings)?,
            activity: Activity::default(),
            failure: None,
        })
    }

    /// Keeps the text of a failure: the state is `Error` from now on.
    fn fail(&mut self, error: &Error) {
        self.failure = Some(error.to_string());
    }

    /// The error that a call after a failure gives.
    fn failed_error(&self) -> Option<Error> {
        self.failure
            .as_ref()
            .map(|text| Error::Io(io::Error::other(text.clone())))
    }
}

impl ByteStream for SerialStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if let Some(error) = self.failed_error() {
            return Err(error);
        }
        match self.port.read(buffer) {
            Ok(count) => {
                self.activity.moved(count);
                Ok(count)
            }
            Err(error) => {
                self.fail(&error);
                Err(error)
            }
        }
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        if let Some(error) = self.failed_error() {
            return Err(error);
        }
        match self.port.write_all(bytes) {
            Ok(()) => {
                self.activity.moved(bytes.len());
                Ok(bytes.len())
            }
            Err(error) => {
                self.fail(&error);
                Err(error)
            }
        }
    }

    fn state(&self) -> StreamState {
        if self.failure.is_some() {
            StreamState::Error
        } else {
            self.activity.state(StreamState::Connected)
        }
    }

    fn message(&self) -> Option<String> {
        self.failure.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values: the limits and defaults printed from `src/stream.c` lines
    // 3117-3121 and `str2str.c` line 295 (hand values from the C source).
    #[test]
    fn default_options_are_the_str2str_values() {
        let options = StreamOptions::default();
        assert_eq!(options.timeout, Some(Duration::from_millis(10_000)));
        assert_eq!(options.reconnect, Duration::from_millis(10_000));
        assert_eq!(options.rate_window, Duration::from_millis(2_000));
        assert_eq!(options.buffer_size, 32_768);
        assert_eq!(options.swap_margin, Duration::from_secs(30));
        // The defaults are over every limit: `checked` changes nothing.
        assert_eq!(options.clone().checked(), options);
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
        activity.moved(1);
        assert_eq!(activity.state(StreamState::Connected), StreamState::Active);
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
    fn unsupported_kinds() {
        let options = StreamOptions::default();
        let cases = [
            ("tcpsvr://:5000", Direction::Input, "tcpsvr"),
            ("tcpcli://host:5000", Direction::Input, "tcpcli"),
            ("ntrip://host/MNT", Direction::Input, "ntrip"),
            ("ntrips://:pw@host/MNT", Direction::Output, "ntrips"),
            ("ntripc://:2101/MNT", Direction::Output, "ntripc"),
            ("udpsvr://:5000", Direction::Input, "udpsvr"),
            ("udpcli://host:5000", Direction::Output, "udpcli"),
            ("file://a::T", Direction::Input, "file options"),
            ("file://a::S=1", Direction::Output, "file options"),
            ("a::+5", Direction::Input, "file options"),
            ("a::x2", Direction::Input, "file options"),
            ("a::P=8", Direction::Input, "file options"),
        ];
        for (text, direction, name) in cases {
            let (path, _) = crate::path::parse_stream(text, direction).expect(text);
            match open_stream(&path, direction, &options) {
                Err(Error::Unsupported(found)) => assert_eq!(found, name, "{text}"),
                Err(other) => panic!("{text}: unexpected {other:?}"),
                Ok(_) => panic!("{text}: opened"),
            }
        }
    }

    // Port map rule 13: serial through `open_stream` on a pseudo terminal. Linux only
    // (serial2 sets the speed of a pseudo terminal with an ioctl that macOS refuses).
    #[cfg(target_os = "linux")]
    mod pty {
        use std::os::unix::io::AsRawFd;

        use super::*;

        const DEADLINE: Duration = Duration::from_secs(2);

        // Pair of pseudo terminals; the port text of the second end is its device path
        // without `/dev/`.
        fn open_pair() -> (
            serial2::SerialPort,
            serial2::SerialPort,
            Box<dyn ByteStream>,
        ) {
            let (mut a, b) = serial2::SerialPort::pair().expect("pair");
            a.set_read_timeout(Duration::from_millis(50))
                .expect("timeout");
            let device = std::fs::read_link(format!("/proc/self/fd/{}", b.as_raw_fd()))
                .expect("device path");
            let port = device
                .to_str()
                .and_then(|text| text.strip_prefix(DEVICE_PREFIX))
                .expect("port text")
                .to_owned();
            assert!(port.starts_with("pts/"), "{port}");
            let path = StreamPath::Serial {
                port,
                settings: SerialSettings::default(),
            };
            let ours = open_stream(&path, Direction::Input, &StreamOptions::default())
                .expect("open of the pty");
            (a, b, ours)
        }

        #[test]
        fn serial_bytes_arrive_in_order() {
            let (a, _b, mut ours) = open_pair();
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
            assert_eq!(ours.state(), StreamState::Active);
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

        // KD-S1: a hang-up gives `Err`, the state `Error` and a message.
        #[test]
        fn serial_hang_up_gives_error_state() {
            let (a, b, mut ours) = open_pair();
            drop(a);
            drop(b);
            let mut buffer = [0u8; 16];
            let start = Instant::now();
            loop {
                match ours.read(&mut buffer) {
                    Err(Error::Io(_)) => break,
                    Ok(0) => assert!(start.elapsed() < DEADLINE, "no error after hang-up"),
                    other => panic!("unexpected {other:?}"),
                }
            }
            assert_eq!(ours.state(), StreamState::Error);
            assert!(ours.message().is_some());
            // The stream stays failed.
            assert!(ours.read(&mut buffer).is_err());
        }
    }
}
