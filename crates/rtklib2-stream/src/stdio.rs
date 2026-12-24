// Derived from RTKLIB-EX (commit 62d4677), Copyright (c) 2007-2020, T. Takasu.
// BSD 2-Clause license, see LICENSE.

//! Standard input and output as byte streams.
//!
//! The stdin and stdout use of the file stream of RTKLIB-EX (an empty file path), with
//! its plain read and its plain write. Known differences KD-S3, KD-S8 and KD-S9 are in
//! the [module documentation of `stream`](crate::stream).
//!
//! A read of standard input blocks, so a reader thread does it and sends the blocks
//! through a bounded channel. `read` waits for the channel for the poll time at most.
//! When the stream is dropped, the thread ends before its next read. A thread that
//! waits inside a blocking read ends only when that read returns (a blocking read
//! cannot be stopped), and the bytes of that read are lost. So after a drop the next
//! block of the standard input of the process can go to that thread and be lost; a
//! new `StdinStream` gets the bytes after it.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::thread;

use crate::Error;
use crate::read_result::map_read_result;
use crate::stream::{Activity, ByteStream, Failure, POLL_TIME, StreamState};

/// Blocks that the channel of standard input holds before the reader thread waits.
/// Start value, not tested.
const CHANNEL_BLOCKS: usize = 64;

/// Size of a block that the reader thread reads. Start value, not tested.
const BLOCK_SIZE: usize = 4096;

/// Message at the end of input (KD-S3).
const END_TEXT: &str = "end of input";

/// Name of the reader thread.
const THREAD_NAME: &str = "rtklib2-stdin";

/// What the reader thread sends.
enum Item {
    /// A block of bytes.
    Data(Vec<u8>),
    /// The end of input.
    End,
    /// A failed read.
    Failed(io::Error),
}

/// Standard input (or any reader) as a byte stream. Input only.
///
/// At the end of input `read` gives `Ok(0)`, the state is `Closed` and the message is
/// `end of input` (KD-S3). A failed read gives `Err`, the state `Error` and the error
/// text as message; each later read gives `Err` again (KD-S8).
pub struct StdinStream {
    receiver: Receiver<Item>,
    stop: Arc<AtomicBool>,
    pending: VecDeque<u8>,
    activity: Activity,
    closed: bool,
    failure: Failure,
}

impl std::fmt::Debug for StdinStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StdinStream")
            .field("closed", &self.closed)
            .field("failure", &self.failure)
            .finish_non_exhaustive()
    }
}

impl StdinStream {
    /// Reads the standard input of the process.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the operating system cannot start the reader thread.
    pub fn new() -> Result<StdinStream, Error> {
        StdinStream::from_reader(io::stdin())
    }

    /// Reads `reader` in a thread of its own.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when the operating system cannot start the thread.
    pub fn from_reader<R: Read + Send + 'static>(mut reader: R) -> Result<StdinStream, Error> {
        let (sender, receiver) = sync_channel(CHANNEL_BLOCKS);
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                let mut buffer = vec![0u8; BLOCK_SIZE];
                // The stream is dropped: end the thread before the next read.
                while !thread_stop.load(Ordering::Relaxed) {
                    let item =
                        match map_read_result(buffer.len(), reader.read(&mut buffer), END_TEXT) {
                            // A timeout, would-block or interruption: wait, then read
                            // again. A reader in non-blocking mode would spin a CPU core
                            // without the wait.
                            Ok(0) => {
                                thread::sleep(POLL_TIME);
                                continue;
                            }
                            Ok(count) => Item::Data(buffer[..count].to_vec()),
                            Err(Error::Io(error))
                                if error.kind() == io::ErrorKind::UnexpectedEof =>
                            {
                                Item::End
                            }
                            Err(Error::Io(error)) => Item::Failed(error),
                            Err(_) => unreachable!("map_read_result gives only Error::Io"),
                        };
                    let last = !matches!(item, Item::Data(_));
                    if sender.send(item).is_err() || last {
                        return;
                    }
                }
            })?;
        Ok(StdinStream {
            receiver,
            stop,
            pending: VecDeque::new(),
            activity: Activity::default(),
            closed: false,
            failure: Failure::default(),
        })
    }

    /// Takes one item from the channel, waiting for the poll time at most.
    fn receive(&mut self) {
        match self.receiver.recv_timeout(POLL_TIME) {
            Ok(Item::Data(block)) => self.pending.extend(block),
            Ok(Item::End) | Err(RecvTimeoutError::Disconnected) => self.closed = true,
            Ok(Item::Failed(error)) => {
                self.failure.keep(Error::Io(error));
            }
            Err(RecvTimeoutError::Timeout) => (),
        }
    }
}

impl Drop for StdinStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl ByteStream for StdinStream {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Error> {
        if self.pending.is_empty() {
            self.failure.check()?;
            if !self.closed {
                self.receive();
                self.failure.check()?;
            }
        }
        if !self.pending.is_empty() {
            let count = buffer.len().min(self.pending.len());
            for (slot, byte) in buffer.iter_mut().zip(self.pending.drain(..count)) {
                *slot = byte;
            }
            self.activity.moved(count);
            return Ok(count);
        }
        Ok(0)
    }

    fn write(&mut self, _bytes: &[u8]) -> Result<usize, Error> {
        Ok(0)
    }

    fn state(&self) -> StreamState {
        if self.failure.is_set() {
            StreamState::Error
        } else if self.closed && self.pending.is_empty() {
            StreamState::Closed
        } else {
            self.activity.state(StreamState::Connected)
        }
    }

    fn message(&self) -> Option<String> {
        if let Some(text) = self.failure.text() {
            Some(text.to_owned())
        } else if self.closed && self.pending.is_empty() {
            Some(END_TEXT.to_owned())
        } else {
            None
        }
    }
}

/// Standard output (or any writer) as a byte stream. Output only.
///
/// Every block is written and flushed, so no bytes stay in a buffer of the program. A
/// failed write gives `Err`, the state `Error` and the error text as message; each
/// later write gives `Err` again (KD-S9).
pub struct StdoutStream {
    writer: Box<dyn Write + Send>,
    activity: Activity,
    failure: Failure,
}

impl std::fmt::Debug for StdoutStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StdoutStream").finish_non_exhaustive()
    }
}

impl StdoutStream {
    /// Writes to the standard output of the process.
    pub fn new() -> StdoutStream {
        StdoutStream::from_writer(io::stdout())
    }

    /// Writes to `writer`.
    pub fn from_writer<W: Write + Send + 'static>(writer: W) -> StdoutStream {
        StdoutStream {
            writer: Box::new(writer),
            activity: Activity::default(),
            failure: Failure::default(),
        }
    }
}

impl Default for StdoutStream {
    fn default() -> Self {
        StdoutStream::new()
    }
}

impl ByteStream for StdoutStream {
    fn read(&mut self, _buffer: &mut [u8]) -> Result<usize, Error> {
        Ok(0)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<usize, Error> {
        self.failure.check()?;
        let result = self
            .writer
            .write_all(bytes)
            .and_then(|()| self.writer.flush());
        match result {
            Ok(()) => {
                self.activity.moved(bytes.len());
                Ok(bytes.len())
            }
            Err(error) => Err(self.failure.keep(Error::Io(error))),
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
        self.failure.text().map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::stream::test_support::assert_active_since;

    /// How long a test waits for data or an end. Wide: a loaded runner can stop a test
    /// for seconds, and a wait ends as soon as the thing comes.
    const DEADLINE: Duration = Duration::from_secs(10);

    // A reader on 10 bytes: the bytes, then `Ok(0)`, `Closed`, `end of input`. The
    // state `Closed` and the message `end of input` are known difference KD-S3 of the
    // module documentation of `crate::stream`: rule of rtklib2.
    #[test]
    fn stdin_end_of_input_is_closed() {
        let data: Vec<u8> = (100..110).collect();
        let mut stream = StdinStream::from_reader(Cursor::new(data.clone())).unwrap();
        let mut received = Vec::new();
        let mut buffer = [0u8; 4];
        let start = Instant::now();
        while stream.state() != StreamState::Closed {
            assert!(start.elapsed() < DEADLINE, "no end of input");
            let count = stream.read(&mut buffer).unwrap();
            received.extend_from_slice(&buffer[..count]);
        }
        assert_eq!(received, data);
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        assert_eq!(stream.state(), StreamState::Closed);
        assert_eq!(stream.message().as_deref(), Some("end of input"));
    }

    // A pipe with no bytes and its writer open: `Ok(0)` and `Connected`; the read
    // gives the bytes that come later; the end shows when the writer closes.
    // The state `Closed` and the message `end of input` at the end are known
    // difference KD-S3 of the module documentation of `crate::stream`: rule of
    // rtklib2. The other values are those of RTKLIB-EX.
    #[test]
    fn stdin_pipe_without_data_is_not_an_end() {
        let (reader, mut writer) = io::pipe().unwrap();
        let mut stream = StdinStream::from_reader(reader).unwrap();
        let mut buffer = [0u8; 8];
        for _ in 0..3 {
            assert_eq!(stream.read(&mut buffer).unwrap(), 0);
            assert_eq!(stream.state(), StreamState::Connected);
            assert_eq!(stream.message(), None);
        }
        writer.write_all(&[1, 2, 3]).unwrap();
        let start = Instant::now();
        let mut received = Vec::new();
        while received.len() < 3 {
            assert!(start.elapsed() < DEADLINE, "data is missing");
            let count = stream.read(&mut buffer).unwrap();
            received.extend_from_slice(&buffer[..count]);
        }
        assert_eq!(received, [1, 2, 3]);
        assert_active_since(stream.state(), start);
        drop(writer);
        let start = Instant::now();
        while stream.state() != StreamState::Closed {
            assert!(start.elapsed() < DEADLINE, "no end of input");
            assert_eq!(stream.read(&mut buffer).unwrap(), 0);
        }
        assert_eq!(stream.message().as_deref(), Some("end of input"));
    }

    // A block bigger than the caller's buffer is kept for the next reads, in order.
    #[test]
    fn stdin_small_buffer_keeps_order() {
        let data: Vec<u8> = (0..=255).cycle().take(9000).collect();
        let mut stream = StdinStream::from_reader(Cursor::new(data.clone())).unwrap();
        let mut received = Vec::new();
        let mut buffer = [0u8; 7];
        let start = Instant::now();
        while stream.state() != StreamState::Closed {
            assert!(start.elapsed() < DEADLINE, "no end of input");
            let count = stream.read(&mut buffer).unwrap();
            received.extend_from_slice(&buffer[..count]);
        }
        assert_eq!(received, data);
    }

    // A failed read gives `Err` and the state `Error`.
    // Checks known difference KD-S8 of `crate::stream`: RTKLIB-EX gives 0 bytes and the
    // state 2 after a failed read; this is the rule of rtklib2.
    #[test]
    fn stdin_failed_read_is_an_error() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }
        }
        let mut stream = StdinStream::from_reader(Broken).unwrap();
        let mut buffer = [0u8; 4];
        let start = Instant::now();
        let first = loop {
            match stream.read(&mut buffer) {
                Err(Error::Io(error)) => break error,
                Ok(0) => assert!(start.elapsed() < DEADLINE, "no error"),
                other => panic!("unexpected {other:?}"),
            }
        };
        assert_eq!(first.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(stream.state(), StreamState::Error);
        assert_eq!(stream.message(), Some(first.to_string()));
        // KD-S8: each later read gives the same error again.
        for _ in 0..2 {
            match stream.read(&mut buffer) {
                Err(Error::Io(error)) => {
                    assert_eq!(error.kind(), first.kind());
                    assert_eq!(error.to_string(), first.to_string());
                }
                other => panic!("unexpected {other:?}"),
            }
        }
    }

    // A reader that times out or is interrupted is read again, not an end.
    #[test]
    fn stdin_interrupted_read_is_retried() {
        struct Flaky(u8);
        impl Read for Flaky {
            fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
                self.0 += 1;
                match self.0 {
                    1 => Err(io::Error::from(io::ErrorKind::Interrupted)),
                    2 => Err(io::Error::from(io::ErrorKind::TimedOut)),
                    3 => {
                        buffer[0] = 42;
                        Ok(1)
                    }
                    _ => Ok(0),
                }
            }
        }
        let mut stream = StdinStream::from_reader(Flaky(0)).unwrap();
        let mut buffer = [0u8; 4];
        let start = Instant::now();
        let mut received = Vec::new();
        while stream.state() != StreamState::Closed {
            assert!(start.elapsed() < DEADLINE, "no end of input");
            let count = stream.read(&mut buffer).unwrap();
            received.extend_from_slice(&buffer[..count]);
        }
        assert_eq!(received, [42]);
    }

    /// A reader that never has data (non-blocking mode). Counts its calls and sets a
    /// flag when it is dropped (the thread ended and let it go).
    struct IdleReader {
        calls: Arc<AtomicUsize>,
        dropped: Arc<AtomicBool>,
    }

    impl Read for IdleReader {
        fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            Err(io::Error::from(io::ErrorKind::WouldBlock))
        }
    }

    impl Drop for IdleReader {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::Relaxed);
        }
    }

    fn idle_stream() -> (StdinStream, Arc<AtomicUsize>, Arc<AtomicBool>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        let reader = IdleReader {
            calls: calls.clone(),
            dropped: dropped.clone(),
        };
        (StdinStream::from_reader(reader).unwrap(), calls, dropped)
    }

    /// Waits until `condition` is true or `DEADLINE` ends; panics with `what`.
    fn wait_for(what: &str, condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < DEADLINE, "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    // A reader that never has data is not read in a tight loop: the thread waits 10 ms
    // (`POLL_TIME`) after each empty read; a spinning thread makes thousands of reads
    // in 200 ms. Limit: fewer reads than one per 2 ms of the measured time, so a sleep
    // that wakes late makes the limit larger, not the test fail. The lower limit is not
    // tested: a slow runner may be late.
    #[test]
    fn stdin_reader_waits_between_empty_reads() {
        /// Shortest mean time between two reads that the test takes.
        const SHORTEST_GAP: Duration = Duration::from_millis(2);
        let (stream, calls, dropped) = idle_stream();
        wait_for("no first read", || calls.load(Ordering::Relaxed) > 0);
        let start = Instant::now();
        let first = calls.load(Ordering::Relaxed);
        thread::sleep(Duration::from_millis(200));
        let delta = calls.load(Ordering::Relaxed) - first;
        let window = start.elapsed();
        let limit = window.as_millis() / SHORTEST_GAP.as_millis();
        assert!((delta as u128) < limit, "{delta} reads in {window:?}");
        drop(stream);
        wait_for("thread did not end", || dropped.load(Ordering::Relaxed));
    }

    // The thread ends after the drop although the reader never gives data.
    #[test]
    fn stdin_thread_ends_after_drop() {
        let (stream, _calls, dropped) = idle_stream();
        assert!(!dropped.load(Ordering::Relaxed));
        drop(stream);
        wait_for("thread did not end", || dropped.load(Ordering::Relaxed));
    }

    #[test]
    fn stdin_write_gives_zero() {
        let mut stream = StdinStream::from_reader(Cursor::new(vec![1u8])).unwrap();
        assert_eq!(stream.write(&[1, 2]).unwrap(), 0);
    }

    /// A writer that records which bytes were flushed.
    #[derive(Clone, Default)]
    struct Recorder {
        written: Arc<Mutex<Vec<u8>>>,
        flushed: Arc<Mutex<Vec<u8>>>,
    }

    impl Write for Recorder {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.written.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            let written = self.written.lock().unwrap().clone();
            *self.flushed.lock().unwrap() = written;
            Ok(())
        }
    }

    // Output: all bytes are flushed when `write` returns; read gives `Ok(0)`.
    #[test]
    fn stdout_flushes_each_block() {
        let recorder = Recorder::default();
        let mut stream = StdoutStream::from_writer(recorder.clone());
        assert_eq!(stream.state(), StreamState::Connected);
        let before = Instant::now();
        assert_eq!(stream.write(&[1, 2, 3]).unwrap(), 3);
        assert_eq!(*recorder.flushed.lock().unwrap(), [1, 2, 3]);
        assert_eq!(stream.write(&[4]).unwrap(), 1);
        assert_eq!(*recorder.flushed.lock().unwrap(), [1, 2, 3, 4]);
        assert_active_since(stream.state(), before);
        let mut buffer = [0u8; 4];
        assert_eq!(stream.read(&mut buffer).unwrap(), 0);
    }

    // KD-S9: a failed write of standard output: `Err`, `Error`, the text, and the same
    // error on each later write.
    #[test]
    fn stdout_failed_write_is_an_error() {
        // Fails once, then works: a later `Err` must come from the kept failure.
        struct FailsOnce(bool);
        impl Write for FailsOnce {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.0 {
                    return Ok(bytes.len());
                }
                self.0 = true;
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut stream = StdoutStream::from_writer(FailsOnce(false));
        let first = match stream.write(&[1, 2]) {
            Err(Error::Io(error)) => error,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(first.kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(stream.state(), StreamState::Error);
        assert_eq!(stream.message(), Some(first.to_string()));
        match stream.write(&[3]) {
            Err(Error::Io(error)) => {
                assert_eq!(error.kind(), first.kind());
                assert_eq!(error.to_string(), first.to_string());
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
